mod advisor;
mod audit;
mod choices;
mod coach;
mod combat;
mod coverage;
mod descriptions;
#[cfg(feature = "desktop")]
mod desktop;
mod grants;
mod heroes;
mod history;
mod hud;
mod inventory;
mod item_coach;
mod items;
mod library;
mod melodies;
mod screens;
mod steam;
mod telemetry;
mod vault;
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, BufRead, Write},
    path::PathBuf,
    thread,
    time::{Duration, Instant, SystemTime},
};
use steam::state_path;
use telemetry::{Snapshot, inspect};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(version, about = "Browse runs and inspect Ravenswatch Buddy telemetry")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[cfg(feature = "desktop")]
#[derive(Parser)]
#[command(
    version,
    about = "Browse recorded runs and saved chapters in Desktop Buddy"
)]
struct DesktopArgs {
    /// Library directory, ssh://user@host or all:// for local and cached recordings
    #[arg(long)]
    source: Option<String>,
    #[arg(long)]
    check: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Record every run in the current game session.
    Capture {
        #[arg(long)]
        state: Option<PathBuf>,
    },
    #[cfg(feature = "desktop")]
    /// Browse recorded runs and saved chapters.
    Desktop(DesktopArgs),
    /// Render a passive HUD over the game.
    #[cfg(any(target_os = "linux", windows))]
    Overlay {
        #[arg(long)]
        state: Option<PathBuf>,
        #[arg(long)]
        font: Option<PathBuf>,
        #[cfg(target_os = "linux")]
        #[arg(long)]
        gamescope: bool,
        #[cfg(windows)]
        #[arg(long)]
        game: PathBuf,
        /// Automatically archive runs until the game exits.
        #[cfg(windows)]
        #[arg(long)]
        record: bool,
    },
    /// Verify local game textures without exporting them.
    IconCheck { game: PathBuf },
    /// Add Buddy to a saved screenshot using a matching JSON snapshot.
    Screenshot {
        image: PathBuf,
        snapshot: PathBuf,
        output: PathBuf,
        /// Override the panel's top-left corner in image pixels.
        #[arg(long, num_args=2, value_names=["X","Y"])]
        at: Vec<u16>,
        #[arg(long)]
        font: Option<PathBuf>,
    },
    /// Render a JSON snapshot to a new PNG offline.
    Preview {
        input: PathBuf,
        output: PathBuf,
        #[arg(long)]
        font: Option<PathBuf>,
        /// Preview a supplied item list independently of live detection.
        #[arg(long,num_args=2..=6)]
        items: Vec<String>,
        #[arg(long, default_value_t = 1920)]
        width: u16,
    },
    /// Read saved item stacks and registered power-ups from a profile.
    Inventory { profile: PathBuf },
    /// Read persistent hero ranks from a saved profile.
    Ranks { profile: PathBuf },
    /// Recognize Virtuoso talents in a 16:9 Gamescope PNG.
    Advise { frame: PathBuf },
    /// Rank a pair of talents or suggest build targets offline.
    Rank {
        #[arg(long, required = true, value_delimiter = ',')]
        owned: Vec<String>,
        #[arg(long, num_args = 2)]
        choices: Option<Vec<String>>,
    },
    /// Report offline scoring coverage by rarity.
    ItemCoverage,
    /// Explain rarity-specific talent scenarios in a fresh snapshot.
    Project { snapshot: PathBuf },
    /// Compare known items against a fresh snapshot, offline.
    RankItems {
        snapshot: PathBuf,
        #[arg(required=true,num_args=2..=6)]
        choices: Vec<String>,
    },
    /// Count captured menu openings and separate early evidence from outcomes.
    Coverage { input: PathBuf },
    /// Summarize local damage by ability for each observed run.
    Damage {
        input: PathBuf,
        /// Match a resumed recording to a saved profile.
        #[arg(long)]
        checkpoint: Option<PathBuf>,
    },
    /// Compare offers and estimated shop prices with recorded outcomes.
    Audit { input: PathBuf },
    /// Audit local recording files or directories, emitting one JSON report per file.
    ///
    /// An unreadable recording or a suggestion unsupported by its snapshot fails the audit.
    /// Confirmation comparisons use only the last advice before the player picked.
    Regression {
        /// Also fail on ambiguous evidence such as a late reroll or a counter drop.
        #[arg(long)]
        strict: bool,
        /// Combine reports and count recordings with each signal, skipping duplicate copies.
        #[arg(long)]
        summary: bool,
        /// Files or directories. Defaults to local recordings and downloaded caches.
        inputs: Vec<PathBuf>,
    },
    /// Print the current telemetry status and any fresh hero data.
    Inspect {
        /// Explain SDK observer availability instead of printing the JSON snapshot.
        #[arg(long)]
        diagnostics: bool,
        #[arg(long)]
        state: Option<PathBuf>,
    },
    /// Save changes until interrupted or the time limit expires.
    Record {
        output: PathBuf,
        #[arg(long)]
        state: Option<PathBuf>,
        #[arg(long,value_parser=clap::value_parser!(u64).range(1..))]
        seconds: Option<u64>,
    },
    /// List observed choices and rerolls, including discarded offers.
    Choices {
        input: PathBuf,
        /// Recalculate HUD advice for each recorded snapshot.
        #[arg(long)]
        advice: bool,
        /// Match a saved profile to a resumed run in an older recording.
        #[arg(long, requires = "advice")]
        checkpoint: Option<PathBuf>,
    },
    /// List recorded picks, purchases, encounters and map events.
    History { input: PathBuf },
    /// Print recorded events using their original timing.
    Replay {
        input: PathBuf,
        #[arg(long)]
        instant: bool,
    },
}

#[derive(Serialize, Deserialize)]
struct Event {
    version: u8,
    elapsed_ms: u64,
    snapshot: Snapshot,
}

#[derive(Default)]
struct LiveProfile {
    solo: heroes::Solo,
    forms: heroes::Transfiguration,
    ranks: Option<inventory::Ranks>,
    checkpoint: std::cell::OnceCell<Option<inventory::Checkpoint>>,
}

impl LiveProfile {
    fn sample(&mut self, path: &std::path::Path) -> Result<Snapshot> {
        let mut snapshot = inspect(
            path,
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_secs_f64(),
        )?;
        if let Snapshot::Fresh(row) = &mut snapshot {
            heroes::annotate(row);
            heroes::attach_rank(
                row,
                self.ranks
                    .get_or_insert_with(|| inventory::local_ranks(path)),
            );
            self.forms.observe(row);
            self.solo.observe(row);
            if row.get("grant_history").and_then(|v| v.as_str()) == Some("resumed") {
                if let Some(checkpoint) = self
                    .checkpoint
                    .get_or_init(|| inventory::Checkpoint::local(path))
                {
                    checkpoint.attach(row);
                }
            } else {
                self.checkpoint.take();
            }
            self.forms.reconcile(row);
        } else {
            self.solo = Default::default();
            self.ranks = None;
            self.checkpoint.take();
        }
        Ok(snapshot)
    }
}

fn record(path: PathBuf, output: PathBuf, seconds: Option<u64>) -> Result<()> {
    let mut file = File::create_new(&output)
        .map_err(|e| format!("Cannot create {}: {e}", output.display()))?;
    let start = Instant::now();
    let mut previous = None;
    let mut profile = LiveProfile::default();
    loop {
        let snapshot = profile.sample(&path)?;
        if previous.as_ref() != Some(&snapshot) {
            let event = Event {
                version: 1,
                elapsed_ms: start.elapsed().as_millis() as u64,
                snapshot,
            };
            writeln!(file, "{}", serde_json::to_string(&event)?)?;
            previous = Some(event.snapshot);
        }
        thread::sleep(Duration::from_millis(250));
        if seconds.is_some_and(|s| start.elapsed().as_secs() >= s) {
            return Ok(());
        }
    }
}

fn events(input: impl BufRead) -> impl Iterator<Item = Result<Event>> {
    let mut last = 0;
    input
        .lines()
        .enumerate()
        .map(move |(index, line)| -> Result<Event> {
            let n = index + 1;
            let event: Event =
                serde_json::from_str(&line?).map_err(|e| format!("line {n}: {e}"))?;
            if event.version != 1 {
                return Err(format!("line {n}: unsupported version {}", event.version).into());
            }
            if event.elapsed_ms < last {
                return Err(format!("line {n}: timestamp moved backwards").into());
            }
            last = event.elapsed_ms;
            Ok(event)
        })
}

fn replay(input: impl BufRead, instant: bool, mut output: impl Write) -> Result<()> {
    let start = Instant::now();
    for event in events(input) {
        let event = event?;
        let last = event.elapsed_ms;
        if !instant {
            thread::sleep(Duration::from_millis(last).saturating_sub(start.elapsed()));
        }
        writeln!(output, "{}", serde_json::to_string(&event)?)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    match run() {
        Err(err)
            if err
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) =>
        {
            Ok(())
        }
        result => result,
    }
}

fn run() -> Result<()> {
    #[cfg(all(feature = "desktop", windows))]
    if library::init_portable()? {
        let args = DesktopArgs::parse();
        std::fs::create_dir_all(library::root()?.join("recordings"))?;
        return desktop::open(args.source, args.check);
    }
    #[cfg(feature = "desktop")]
    if std::env::args_os().len() == 1 {
        return desktop::open(None, false);
    }
    match Cli::parse().command {
        Command::Capture { state } => library::capture(&state_path(state)?)?,
        #[cfg(feature = "desktop")]
        Command::Desktop(args) => desktop::open(args.source, args.check)?,
        #[cfg(target_os = "linux")]
        Command::Overlay {
            state,
            font,
            gamescope,
        } => hud::run(&state_path(state)?, font.as_deref(), gamescope)?,
        #[cfg(windows)]
        Command::Overlay {
            state,
            font,
            game,
            record,
        } => {
            let state = state.unwrap_or_else(|| game.join("mods/RavenswatchOverlay/.rsmm_state"));
            hud::windows::run(&game, &state, font.as_deref(), record)?;
        }
        Command::IconCheck { game } => hud::check_icons(&game)?,
        Command::Screenshot {
            image,
            at,
            snapshot,
            output,
            font,
        } => {
            let mut snapshot = serde_json::from_reader(File::open(snapshot)?)?;
            if let Snapshot::Fresh(row) = &mut snapshot {
                grants::annotate(row);
            }
            hud::shots::render(
                &image,
                &snapshot,
                &output,
                font.as_deref(),
                at.as_slice().try_into().ok(),
            )?;
        }
        Command::Preview {
            input,
            output,
            font,
            width,
            items,
        } => {
            let mut snapshot = serde_json::from_reader(File::open(input)?)?;
            if let Snapshot::Fresh(row) = &mut snapshot {
                grants::annotate(row);
            }
            hud::Renderer::new(width, font.as_deref())?
                .with_game(
                    std::env::var_os("RW_BUDDY_GAME_DIR")
                        .as_deref()
                        .map(std::path::Path::new),
                )
                .preview(&snapshot, &output, &items)?;
        }
        Command::Coverage { input } => {
            coverage::run(library::reader(&input)?, io::stdout().lock())?
        }
        Command::Damage { input, checkpoint } => combat::run(
            library::reader(&input)?,
            io::stdout().lock(),
            checkpoint
                .as_deref()
                .map(inventory::Checkpoint::read)
                .transpose()?
                .as_ref(),
        )?,
        Command::Audit { input } => audit::run(library::reader(&input)?, io::stdout().lock())?,
        Command::Regression {
            inputs,
            strict,
            summary,
        } => hud::regression::run(&inputs, strict, summary, io::stdout().lock())?,
        Command::ItemCoverage => items::coverage(),
        Command::Project { snapshot } => {
            let Snapshot::Fresh(row) = serde_json::from_reader(File::open(snapshot)?)? else {
                return Err("Expected a fresh snapshot".into());
            };
            println!("{}", heroes::projection::report(&row)?);
        }
        Command::RankItems { snapshot, choices } => {
            let Snapshot::Fresh(mut row) = serde_json::from_reader(File::open(snapshot)?)? else {
                return Err("Expected a fresh snapshot".into());
            };
            grants::annotate(&mut row);
            let picks = items::rank(&row, &choices)?;
            if items::winner(&picks).is_none() {
                println!("Top choices tied")
            }
            for p in picks {
                if let Some(amount) = items::reward_amount(p.id) {
                    println!("{}  ·  {amount}  ·  {}", items::name(p.id), p.reason)
                } else {
                    println!("{}  ·  {}", items::name(p.id), p.reason)
                }
            }
        }
        Command::Ranks { profile } => println!(
            "{}",
            serde_json::to_string_pretty(&inventory::ranks(&profile)?)?
        ),
        Command::Inventory { profile } => inventory::inspect(&profile)?,
        Command::Rank { owned, choices } => advisor::rank(
            &owned.iter().map(String::as_str).collect::<Vec<_>>(),
            choices.as_ref().map(|v| [v[0].as_str(), v[1].as_str()]),
        )?,
        Command::Advise { frame } => advisor::advise(&frame)?,
        Command::Inspect { state, diagnostics } => {
            let path = state_path(state)?;
            if diagnostics {
                let now = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)?
                    .as_secs_f64();
                println!("{}", telemetry::diagnostics(&path, now)?);
            } else {
                println!(
                    "{}",
                    serde_json::to_string(&LiveProfile::default().sample(&path)?)?
                );
            }
        }
        Command::Record {
            state,
            output,
            seconds,
        } => record(state_path(state)?, output, seconds)?,
        Command::Choices {
            input,
            advice,
            checkpoint,
        } => choices::run(
            library::reader(&input)?,
            io::stdout().lock(),
            advice,
            checkpoint
                .as_deref()
                .map(inventory::Checkpoint::read)
                .transpose()?
                .as_ref(),
        )?,
        Command::History { input } => history::run(library::reader(&input)?, io::stdout().lock())?,
        Command::Replay { input, instant } => {
            replay(library::reader(&input)?, instant, io::stdout().lock())?
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "desktop")]
    #[test]
    fn portable_accepts_viewer_options_only() {
        let args = DesktopArgs::try_parse_from(["buddy", "--source", "all://", "--check"]).unwrap();
        assert_eq!(args.source.as_deref(), Some("all://"));
        assert!(args.check);
        for action in ["overlay", "capture", "restore"] {
            assert!(DesktopArgs::try_parse_from(["buddy", action]).is_err());
        }
        assert!(Cli::try_parse_from(["buddy", "desktop", "--check"]).is_ok());
    }

    #[test]
    fn replay_checks_format_and_order() {
        let event = r#"{"version":1,"elapsed_ms":5,"snapshot":{"status":"inactive"}}"#;
        let mut out = Vec::new();
        replay(event.as_bytes(), true, &mut out).unwrap();
        assert_eq!(out, format!("{event}\n").as_bytes());
        for bad in [
            event.replace(":1", ":2"),
            format!("{event}\n{}", event.replace(":5", ":4")),
            "{".into(),
        ] {
            assert!(replay(bad.as_bytes(), true, io::sink()).is_err());
        }
    }
}
