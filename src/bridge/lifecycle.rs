//! Consume only gameplay lifecycle records. Never persist raw platform logs.
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, PartialEq, Clone, Copy)]
enum Signal {
    Startup,
    Lobby,
    Transition,
    Load(Option<u8>),
    Enter,
    Leave,
    Exit,
    Seed(u32),
}

fn parse(line: &[u8]) -> Option<Signal> {
    let line = std::str::from_utf8(line).ok()?.trim_end();
    let (time, msg) = line.split_once(" INFO     | ")?;
    if time.len() != 8
        || !time
            .split('-')
            .all(|v| v.len() == 2 && v.parse::<u8>().is_ok())
    {
        return None;
    }
    Some(match msg {
        // Resume can skip hero selection and go straight to level loading.
        s if s.starts_with("Build version: ") => Signal::Startup,
        "LevelGs::StateLoadingResource - Loading level Baba_Yaga_Map_Update3.level.ot" => {
            Signal::Load(Some(3))
        }
        "LevelGs::StateSpawnUiIn" => Signal::Transition,
        "LevelGs::StateInGame" => Signal::Enter,
        "LevelGs::_Unload" | "LevelGs::StateSpawnUiTransition" => Signal::Leave,
        "LevelGs::StateSpawnUiOut" => Signal::Exit,
        s if s.starts_with("Lobby | Host: ")
            && (s.ends_with("| Enter | StateHeroSelection")
                || s.ends_with("| Enter | StateInGame | In Game")) =>
        {
            Signal::Lobby
        }
        s if s.starts_with("Seed : ") => Signal::Seed(s[7..].parse().ok()?),
        s => {
            let name = s
                .strip_prefix("LevelGs::StateLoadingResource - Loading level Map_")?
                .strip_suffix(".level.ot")?;
            Signal::Load(match name.split("_LiveOps").next()? {
                "Dark_Hills" => Some(0),
                "Storm_Island" => Some(1),
                "Avalon" => Some(2),
                _ => None,
            })
        }
    })
}

#[derive(Default, Debug)]
pub(super) struct Phase {
    pub run: u64,
    pub chapter: Option<u8>,
    pub seed: Option<u32>,
    pub playing: bool,
    pub exited: bool,
    pub opening: bool,
    pub generation: u64,
    pub loading: bool,
    new_run: bool,
    lobby: bool,
}

impl Phase {
    pub fn in_lobby(&self) -> bool {
        self.lobby
    }
    fn apply(&mut self, signal: Signal) {
        match signal {
            Signal::Startup if self.generation == 0 => self.lobby = true,
            Signal::Lobby => {
                self.lobby = true;
                self.playing = false;
                self.loading = false;
                self.new_run = true;
            }
            Signal::Transition if !self.playing => {
                // The chapter name arrives later. Do not start a recording yet.
                self.lobby = false;
                self.exited = false;
            }
            Signal::Load(chapter) => {
                self.lobby = false;
                self.exited = false;
                self.opening = self.run == 0
                    || self.new_run
                    || matches!((self.chapter, chapter), (Some(old), Some(new)) if new <= old);
                if self.opening {
                    self.run += 1;
                }
                self.generation += 1;
                self.new_run = false;
                self.loading = true;
                self.playing = false;
                self.chapter = chapter;
                self.seed = None;
            }
            Signal::Enter if self.loading => {
                self.playing = true;
                self.loading = false;
            }
            Signal::Exit => {
                self.exited = true;
                self.new_run = true;
                self.playing = false;
                self.loading = false;
            }
            Signal::Leave => {
                self.playing = false;
                self.loading = false;
            }
            Signal::Seed(seed) if self.playing => self.seed = Some(seed),
            _ => {}
        }
    }
}

// Starting a recording consumes the single-use continuation marker.
// Give a loading controller a bounded chance to supply its inventory.
#[derive(Default)]
pub(super) struct Opening(u8);
impl Opening {
    pub fn wait(&mut self, row: &crate::coach::Row) -> bool {
        if self.0 >= 4
            || row.get("play_ms") != Some(&0.into())
            || row.get("game_session_size") != Some(&1.into())
            || row.get("hero_count") != Some(&1.into())
            || crate::coach::party(row)
        {
            return false;
        }
        if [
            "hero_name",
            "item_stacks",
            "talent_tiers",
            "damage",
            "rerolls",
        ]
        .iter()
        .all(|k| row.contains_key(*k))
        {
            return false;
        }
        self.0 += 1;
        true
    }
}
#[test]
fn incomplete_resume_waits_only_before_game_time_advances() {
    let mut opening = Opening::default();
    let mut row = serde_json::json!({"hero_count":1,"game_session_size":1,"play_ms":0});
    assert!(opening.wait(row.as_object().unwrap()));
    row["game_session_size"] = 2.into();
    assert!(!opening.wait(row.as_object().unwrap()));
    row["game_session_size"] = 1.into();
    for _ in 0..3 {
        assert!(opening.wait(row.as_object().unwrap()));
    }
    assert!(!opening.wait(row.as_object().unwrap()));
    row["play_ms"] = 1.into();
    assert!(!Opening::default().wait(row.as_object().unwrap()));
}

// An exit also occurs after Save & Quit. Require uninterrupted solo death
// with an advancing game clock and no possible feather revival before exit.
#[derive(Default)]
pub(super) struct Ending {
    zero: Option<(u64, u64)>,
    finale: crate::combat::AdventureFinish,
    sequence: bool,
    loss_sequence: bool,
    wipe: crate::party::Wipe,
    party: bool,
}
impl Ending {
    pub fn observe(&mut self, row: &crate::coach::Row) {
        self.party |= crate::coach::party(row);
        self.observe_finish(row);
        self.wipe.observe(row);
        self.loss_sequence = false;
        let n = |key: &str| row.get(key).and_then(|v| v.as_u64());
        let Some(now) = n("play_ms").filter(|_| {
            !self.party
                && n("hero_count") == Some(1)
                && n("game_session_size") == Some(1)
                && n("revives") == Some(0)
                && n("victory_sequence") == Some(0)
                && row.get("hp").and_then(|v| v.as_f64()) == Some(0.)
        }) else {
            self.zero = None;
            return;
        };
        self.loss_sequence = n("defeat_sequence") == Some(1);
        let since = self
            .zero
            .filter(|&(_, last)| now >= last && now - last <= 1000)
            .map_or(now, |(start, _)| start);
        self.zero = Some((since, now));
    }
    fn observe_finish(&mut self, row: &crate::coach::Row) {
        let n = |key: &str| row.get(key).and_then(|v| v.as_u64());
        let solo = !self.party
            && n("defeat_sequence") != Some(1)
            && n("hero_count") == Some(1)
            && n("game_session_size") == Some(1)
            && row
                .get("hp")
                .and_then(|v| v.as_f64())
                .is_some_and(|v| v > 0.);
        let adventure_end = n("chapter") == Some(2) && n("game_difficulty") == Some(0);
        self.sequence =
            solo && (adventure_end || n("chapter") == Some(3)) && n("victory_sequence") == Some(1);
        if solo && adventure_end {
            self.finale.observe(row);
        } else {
            self.finale = Default::default();
        }
    }

    pub fn victory_source(&self) -> Option<&'static str> {
        if self.sequence {
            Some("victory_sequence")
        } else {
            self.finale.confirmed().then_some("solo_boss_exit")
        }
    }

    pub fn defeat_source(&self) -> Option<&'static str> {
        if self.party {
            return self.wipe.source();
        }
        if self.loss_sequence {
            Some("defeat_sequence")
        } else {
            self.zero
                .is_some_and(|(start, end)| end - start >= 3000)
                .then_some("solo_exit")
        }
    }
}

pub(super) struct Journal {
    dir: PathBuf,
    since: SystemTime,
    path: Option<PathBuf>,
    offset: u64,
    pending: Vec<u8>,
    pub phase: Phase,
}

impl Journal {
    pub fn new(game: &Path, since: SystemTime) -> Self {
        Self {
            dir: game.join("_Logs"),
            since,
            path: None,
            offset: 0,
            pending: Vec::new(),
            phase: Phase::default(),
        }
    }

    fn ingest(&mut self, data: &[u8]) -> usize {
        let mut used = 0;
        for chunk in data.split_inclusive(|&c| c == b'\n') {
            used += chunk.len();
            if self.pending.len() < 512 {
                self.pending
                    .extend_from_slice(&chunk[..chunk.len().min(512 - self.pending.len())]);
            }
            if chunk.ends_with(b"\n") {
                if self.pending.len() < 512
                    && let Some(s) = parse(&self.pending)
                {
                    let emit_exit = s == Signal::Exit && !self.phase.exited && self.phase.run > 0;
                    self.phase.apply(s);
                    if emit_exit {
                        // Publish the ending before consuming a buffered lobby or new run.
                        self.pending.clear();
                        return used;
                    }
                }
                self.pending.clear();
            }
        }
        used
    }

    pub fn poll(&mut self) -> io::Result<()> {
        if self.path.is_none() {
            self.path = fs::read_dir(&self.dir)?
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name();
                    let name = name.to_str()?;
                    if !name.starts_with("logs_")
                        || !name.ends_with(".txt")
                        || !e.file_type().ok()?.is_file()
                    {
                        return None;
                    }
                    let modified = e.metadata().ok()?.modified().ok()?;
                    (modified >= self.since).then_some((modified, e.path()))
                })
                .max()
                .map(|(_, p)| p);
        }
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        let mut file = File::open(path)?;
        if file.metadata()?.len() < self.offset {
            self.offset = 0;
            self.pending.clear();
            self.phase.apply(Signal::Lobby);
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut block = [0; 8192];
        for _ in 0..64 {
            let n = file.read(&mut block)?;
            if n == 0 {
                break;
            }
            let exited = self.phase.exited;
            let used = self.ingest(&block[..n]);
            self.offset += used as u64;
            if used < n || (!exited && self.phase.exited) {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn follows_partial_lines_handoff_and_restarts_without_replaying_old_logs() {
        let home = crate::library::tests::Temp::new();
        let logs = home.0.join("_Logs");
        fs::create_dir(&logs).unwrap();
        let mut f = File::create(logs.join("logs_1.txt")).unwrap();
        let mut reader = Journal::new(&home.0, SystemTime::UNIX_EPOCH);
        for (area, run, chapter) in [
            ("Dark_Hills", 1, Some(0)),
            ("Storm_Island", 1, Some(1)),
            ("Avalon", 1, Some(2)),
            ("Dark_Hills", 2, Some(0)),
            ("Unknown", 2, None),
        ] {
            writeln!(f,"00-00-05 INFO     | LevelGs::StateLoadingResource - Loading level Map_{area}_LiveOps_Update5.level.ot").unwrap();
            write!(f, "00-00-06 INFO     | LevelGs::StateIn").unwrap();
            reader.poll().unwrap();
            assert!(!reader.phase.playing);
            write!(f, "Game\r\n00-00-06 INFO     | Seed : 42\r\n").unwrap();
            reader.poll().unwrap();
            reader.poll().unwrap();
            assert!(reader.phase.playing);
            assert_eq!(
                (reader.phase.chapter, reader.phase.run, reader.phase.seed),
                (chapter, run, Some(42))
            );
            writeln!(f, "00-00-08 INFO     | LevelGs::_Unload").unwrap();
            reader.poll().unwrap();
            assert!(!reader.phase.playing);
        }
        let mut future = Journal::new(
            &home.0,
            SystemTime::now() + std::time::Duration::from_secs(60),
        );
        future.poll().unwrap();
        assert_eq!(future.phase.generation, 0);
    }
    #[test]
    fn buffered_lobby_does_not_swallow_solo_exit() {
        let home = crate::library::tests::Temp::new();
        let logs = home.0.join("_Logs");
        fs::create_dir(&logs).unwrap();
        fs::write(logs.join("logs_1.txt"),concat!(
            "00-00-11 INFO     | LevelGs::StateLoadingResource - Loading level Map_Avalon_LiveOps_Update5.level.ot\r\n",
            "00-00-13 INFO     | LevelGs::StateInGame\n",
            "00-37-43 INFO     | LevelGs::StateSpawnUiOut\n",
            "00-37-43 INFO     | LevelGs::_Unload\n",
            "00-38-18 INFO     | Lobby | Host: true | Enter | StateHeroSelection\n")).unwrap();
        let mut j = Journal::new(&home.0, SystemTime::UNIX_EPOCH);
        j.poll().unwrap();
        assert!(j.phase.exited && !j.phase.in_lobby());
        j.poll().unwrap();
        assert!(j.phase.in_lobby());
        assert_eq!(j.phase.run, 1);
    }

    #[test]
    fn ignores_chat_and_overlong_lines() {
        let mut j = Journal::new(Path::new("."), SystemTime::UNIX_EPOCH);
        j.ingest(&[b'x'; 5000]);
        j.ingest(b"00-00-06 INFO     | LevelGs::_Unload\n00-00-08 INFO     | EOS: LevelGs::StateInGame\n");
        assert_eq!(j.phase.generation, 0);
        assert!(j.pending.is_empty());
    }
}

#[cfg(test)]
#[test]
fn exit_and_direct_transition_have_different_boundaries() {
    let mut phase = Phase::default();
    phase.apply(Signal::Load(Some(0)));
    phase.apply(Signal::Enter);
    phase.apply(Signal::Leave);
    phase.apply(Signal::Load(Some(1)));
    assert_eq!(phase.run, 1);
    assert!(!phase.opening && !phase.exited);
    phase.apply(Signal::Enter);
    phase.apply(Signal::Exit);
    phase.apply(Signal::Leave);
    assert!(phase.exited && !phase.playing && !phase.in_lobby());
    phase.apply(Signal::Lobby);
    assert!(phase.in_lobby());
    phase.apply(Signal::Load(Some(2)));
    assert_eq!(phase.run, 2);
    assert!(phase.opening && !phase.exited);
}

#[test]
fn solo_exit_needs_sustained_zero_health_without_revives() {
    use serde_json::json;
    for (field, value, expected) in [
        ("hp", 0, true),
        ("revives", 1, false),
        ("hp", 1, false),
        ("victory_sequence", 1, false),
        ("game_session_size", 2, false),
    ] {
        let mut ending = Ending::default();
        for ms in (0..=3500).step_by(250) {
            let mut row = json!({"hero_count":1,"game_session_size":1,"play_ms":ms,"hp":0,"revives":0,"victory_sequence":0});
            if ms == 1500 {
                row[field] = json!(value);
            }
            ending.observe(row.as_object().unwrap());
        }
        assert_eq!(
            ending.defeat_source().is_some(),
            expected,
            "{field}={value}"
        );
    }
}

#[test]
fn adventure_victory_requires_immediate_solo_finish() {
    use serde_json::json;
    let before = json!({"chapter":2,"game_difficulty":0,"hero_count":1,"game_session_size":1,
        "paused":0,"play_ms":972711,"hp":751.9,"xp":5405,"damage":427869.1875,"victory_sequence":0});
    let mut after = before.clone();
    after["play_ms"] = json!(972945);
    after["xp"] = json!(23029);
    after["damage"] = json!(428527.34375);
    for (key, value) in [
        ("chapter", 1),
        ("game_difficulty", 2),
        ("hp", 0),
        ("game_session_size", 2),
        ("xp", 6000),
        ("damage", 400000),
        ("play_ms", 980000),
        ("paused", 1),
    ] {
        let mut end = Ending::default();
        end.observe(before.as_object().unwrap());
        let mut other = after.clone();
        other[key] = json!(value);
        end.observe(other.as_object().unwrap());
        assert_eq!(end.victory_source(), None, "{key}");
    }
    let mut end = Ending::default();
    end.observe(before.as_object().unwrap());
    assert_eq!(end.victory_source(), None);
    end.observe(after.as_object().unwrap());
    assert_eq!(end.victory_source(), Some("solo_boss_exit"));
    // A temporary crit buff expired while the victory animation froze play time.
    after["crit_chance"] = json!(0.28);
    end.observe(after.as_object().unwrap());
    assert_eq!(end.victory_source(), Some("solo_boss_exit"));
    for ms in [973700, 974500] {
        after["play_ms"] = json!(ms);
        end.observe(after.as_object().unwrap());
    }
    assert_eq!(end.victory_source(), None);
    after["chapter"] = json!(3);
    after["victory_sequence"] = json!(1);
    end.observe(after.as_object().unwrap());
    assert_eq!(end.victory_source(), Some("victory_sequence"));
}

#[test]
fn explicit_loss_needs_solo_zero_health_and_no_revive() {
    let mut end = Ending::default();
    let mut row = serde_json::json!({"hero_count":1,"game_session_size":1,"play_ms":1200,"hp":0,"revives":0,"victory_sequence":0,"defeat_sequence":1});
    end.observe(row.as_object().unwrap());
    assert_eq!(end.defeat_source(), Some("defeat_sequence"));
    for key in ["revives", "hp", "victory_sequence", "game_session_size"] {
        row[key] = 2.into();
        end.observe(row.as_object().unwrap());
        assert_eq!(end.defeat_source(), None);
        row[key] = 0.into();
    }
}

#[test]
fn transition_hides_lobby_before_chapter_is_known() {
    let mut phase = Phase::default();
    for line in [
        "00-01-13 INFO     | Lobby | Host: true | Enter | StateInGame | In Game",
        "00-01-13 INFO     | LevelGs::StateSpawnUiIn",
    ] {
        phase.apply(parse(line.as_bytes()).unwrap());
    }
    assert!(!phase.in_lobby() && !phase.playing && !phase.exited);
    assert_eq!(phase.generation, 0);
    phase.apply(Signal::Load(Some(1)));
    phase.apply(Signal::Enter);
    assert!(phase.opening && phase.playing);
    assert_eq!(phase.run, 1);
}

// A hint can expire without claiming that the game reported an interaction.
#[derive(Default)]
pub(super) struct Hourglass {
    started: Option<std::time::Instant>,
    shards: Option<f64>,
    dismissed: bool,
}

impl Hourglass {
    pub fn observe(&mut self, row: &mut crate::coach::Row, now: std::time::Instant) {
        if row.get("paused") == Some(&0.into()) {
            self.started.get_or_insert(now);
        }
        if self.started.is_none() {
            return;
        }
        if self.shards.is_none() && row.get("resume_chapter") == row.get("chapter") {
            self.shards = row.get("resume_shards").and_then(|v| v.as_f64());
        }
        let gained = row
            .get("shards")
            .and_then(|v| v.as_f64())
            .is_some_and(|n| self.shards.replace(n).is_some_and(|prev| n > prev));
        self.dismissed |= gained
            || row.get("is_in_safe_zone") == Some(&0.into())
            || row.contains_key("stock_probe")
            || self
                .started
                .is_some_and(|start| now.duration_since(start).as_secs() >= 12);
        if self.dismissed {
            row.insert("recording_hide_hourglass".into(), true.into());
        }
    }
}

#[test]
fn hourglass_expires_even_when_the_chapter_clock_is_frozen() {
    use serde_json::json;
    let start = std::time::Instant::now();
    for (reward, delay) in [
        (json!({"shards":220}), 6),
        (json!({"stock_probe":"Armor_Per_Object"}), 7),
        (json!({}), 12),
    ] {
        let mut hint = Hourglass::default();
        let mut sample = |seconds, extra: serde_json::Value| {
            let mut row = json!({"shards":216,"paused":0,"is_in_safe_zone":1,"play_ms":0})
                .as_object()
                .unwrap()
                .clone();
            row.extend(extra.as_object().unwrap().clone());
            hint.observe(&mut row, start + std::time::Duration::from_secs(seconds));
            row.contains_key("recording_hide_hourglass")
        };
        assert!(!sample(0, json!({"paused":1})));
        assert!(!sample(20, json!({})));
        assert!(!sample(20 + delay - 1, json!({"shop":1})));
        assert!(sample(20 + delay, reward));
        assert!(sample(21 + delay, json!({})));
    }
}

#[derive(Default)]
pub(super) struct Startup {
    loading: Option<std::time::Instant>,
    entered: Option<std::time::Instant>,
}
impl Startup {
    pub fn load(&mut self, now: std::time::Instant) {
        *self = Self {
            loading: Some(now),
            entered: None,
        };
    }
    pub fn enter(&mut self, now: std::time::Instant) -> bool {
        if self.entered.is_some() {
            return false;
        }
        self.entered = Some(now);
        true
    }
    pub fn delay(
        &self,
        now: std::time::Instant,
        loading: bool,
        playing: bool,
    ) -> Option<std::time::Duration> {
        use std::time::Duration;
        if loading
            && self
                .loading
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(20))
        {
            Some(Duration::from_millis(75))
        } else if playing
            && self
                .entered
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(6))
        {
            Some(Duration::from_millis(12))
        } else {
            None
        }
    }
}
#[test]
fn discovery_bursts_are_bounded_and_reset_per_load() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let mut startup = Startup::default();
    startup.load(now);
    let at = |n| now + Duration::from_secs(n);
    assert_eq!(
        startup.delay(now, true, false),
        Some(Duration::from_millis(75))
    );
    assert_eq!(startup.delay(at(20), true, false), None);
    assert!(startup.enter(at(21)));
    assert!(!startup.enter(at(22)));
    assert_eq!(
        startup.delay(at(22), false, true),
        Some(Duration::from_millis(12))
    );
    assert_eq!(startup.delay(at(22), false, false), None);
    assert_eq!(startup.delay(at(27), false, true), None);
    startup.load(at(50));
    assert!(startup.enter(at(51)));
}

#[test]
fn opening_shards_hide_hint_even_if_collected_before_first_frame() {
    let mut hint = Hourglass::default();
    let mut row = serde_json::json!({"chapter":2,"resume_chapter":2,"resume_shards":133,"shards":279,"play_ms":0,"paused":0});
    hint.observe(row.as_object_mut().unwrap(), std::time::Instant::now());
    assert_eq!(row["recording_hide_hourglass"], true);
    assert!(row.get("hourglass_used").is_none());
}

#[test]
fn startup_banner_clears_on_direct_resume_and_never_resets_a_live_run() {
    let mut journal = Journal::new(Path::new("."), SystemTime::UNIX_EPOCH);
    let version = b"00-00-00 INFO     | Build version: 1.06.02.03.27532 2026/11/23 #faedd199ce\r\n";
    journal.ingest(version);
    assert!(journal.phase.in_lobby());
    assert_eq!(journal.phase.run, 0);
    journal.ingest(b"00-01-00 INFO     | LevelGs::StateSpawnUiIn\r\n");
    assert!(!journal.phase.in_lobby());
    journal.ingest(b"00-01-03 INFO     | LevelGs::StateLoadingResource - Loading level Map_Avalon_LiveOps_Update5.level.ot\n00-01-17 INFO     | LevelGs::StateInGame\n");
    journal.ingest(version);
    assert!(!journal.phase.in_lobby());
    assert!(journal.phase.playing && journal.phase.opening);
    assert_eq!(journal.phase.chapter, Some(2));
    assert_eq!(journal.phase.run, 1);
}

#[test]
fn co_op_wipe_requires_the_game_signal_and_every_ally() {
    use serde_json::json;
    let row = json!({"hero_count":2,"game_session_size":2,"bridge_provider":"native","game_build":"verified",
        "local_confirmed":true,"hp":0,"revives":0,"victory_sequence":0,"defeat_sequence":1,
        "party_rows":[{},{"observed_health":true,"slot":1,"hp":0}]});
    let mut end = Ending::default();
    let mut replay = crate::combat::RecordedFinish::default();
    let ready = json!({"buddy_status":"ready"});
    for (field, val) in [
        ("defeat_sequence", json!(0)),
        ("revives", json!(1)),
        ("local_confirmed", json!(false)),
        (
            "party_rows",
            json!([{},{"observed_health":true,"slot":1,"hp":160}]),
        ),
        ("party_rows", json!([{}, {}])),
        ("game_session_size", json!(3)),
        ("victory_sequence", json!(1)),
    ] {
        end.observe(row.as_object().unwrap());
        replay.observe(row.as_object().unwrap());
        assert_eq!(end.defeat_source(), Some("defeat_sequence"));
        assert!(replay.recovered_defeat(ready.as_object().unwrap()));
        assert!(
            !replay.recovered_defeat(
                json!({"buddy_status":"ready","recording_save":"saved"})
                    .as_object()
                    .unwrap()
            )
        );
        let mut other = row.clone();
        other[field] = val;
        end.observe(other.as_object().unwrap());
        replay.observe(other.as_object().unwrap());
        assert_eq!(end.defeat_source(), None);
        assert!(!replay.recovered_defeat(ready.as_object().unwrap()));
    }
}

#[test]
fn co_op_exit_after_deaths_door_needs_continuous_full_party_evidence() {
    use serde_json::json;
    let mut row = json!({"hero_count":2,"game_session_size":2,"bridge_provider":"native","game_build":"verified",
        "local_confirmed":true,"hp":0,"revives":0,"victory_sequence":0,"defeat_sequence":0,
        "party_rows":[{},{"observed_health":true,"slot":1,"hp":0}]});
    let ready = json!({"buddy_status":"ready"});
    for (door, gap, expected) in [(1, 1001, true), (0, 1001, false), (1, 1500, false)] {
        let mut end = Ending::default();
        let mut replay = crate::combat::RecordedFinish::default();
        for (ms, d) in [
            (0, door),
            (750, 0),
            (750 + gap, 0),
            (1750 + gap, 0),
            (2750 + gap, 0),
        ] {
            assert_eq!(end.defeat_source(), None);
            row["play_ms"] = ms.into();
            row["deathdoor_hero_count"] = d.into();
            end.observe(row.as_object().unwrap());
            replay.observe(row.as_object().unwrap());
        }
        assert_eq!(end.defeat_source(), expected.then_some("party_exit"));
        assert_eq!(
            replay.recovered_defeat(ready.as_object().unwrap()),
            expected
        );
        replay.gap();
        assert!(!replay.recovered_defeat(ready.as_object().unwrap()));
        row["hp"] = 1.into();
        end.observe(row.as_object().unwrap());
        assert_eq!(end.defeat_source(), None);
        row["hp"] = 0.into();
    }
}
