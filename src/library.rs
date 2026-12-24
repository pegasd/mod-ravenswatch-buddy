pub(crate) mod continuity;
use crate::{Event, LiveProfile, Result, Snapshot, coach::Row, combat, vault};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub fn root() -> Result<PathBuf> {
    Ok(crate::paths::current()?.library())
}

pub fn reader(path: &Path) -> Result<Box<dyn BufRead>> {
    let file = File::open(path)?;
    if path.extension().is_some_and(|e| e == "zst") {
        let mut decoder = zstd::Decoder::new(file)?;
        decoder.window_log_max(26)?;
        Ok(Box::new(BufReader::new(decoder)))
    } else {
        Ok(Box::new(BufReader::new(file)))
    }
}

pub fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S-%6f").to_string()
}

pub fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_file_name(format!(".buddy-{}-{}", std::process::id(), stamp()));
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(&tmp)?;
    let result = (|| -> Result<()> {
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        File::open(path.parent().ok_or("Missing directory")?)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Favorites {
    pub favorites: BTreeSet<String>,
}
impl Favorites {
    pub fn read(root: &Path) -> Result<Self> {
        // Older viewers stored stars alongside desktop retention settings.
        for file in ["favorites.json", "library.json"] {
            match fs::read(root.join(file)) {
                Ok(b) => return Ok(serde_json::from_slice(&b)?),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(Self::default())
    }
    #[cfg(feature = "desktop")]
    pub fn write(&self, root: &Path) -> Result<()> {
        fs::create_dir_all(root)?;
        atomic(
            &root.join("favorites.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
}

pub enum Archive {
    Runs,
    Saves,
}

pub fn trim(root: &Path, archive: Archive, row: &Row) -> Result<()> {
    let (folder, key) = match archive {
        Archive::Runs => ("recordings", "keep_runs"),
        Archive::Saves => ("checkpoints", "keep_saves"),
    };
    let Some(limit @ (5 | 20 | 50)) = row.get(key).and_then(|n| n.as_u64()) else {
        return Ok(());
    };
    let dir = root.join(folder);
    if !dir.is_dir() {
        return Ok(());
    }
    let settings = Favorites::read(root)?;
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let ty = e.file_type()?;
        let name = e.file_name().to_string_lossy().to_string();
        let id = name.strip_suffix(".jsonl.zst").unwrap_or(&name);
        let run = folder == "recordings"
            && ty.is_file()
            && continuity::id(&e.path()).is_some()
            && name.ends_with(".jsonl.zst");
        let checkpoint = folder == "checkpoints"
            && ty.is_dir()
            && name.starts_with("save-")
            && vault::managed(&e.path());
        if run || (checkpoint && !settings.favorites.contains(id)) {
            entries.push(e.path());
        }
    }
    entries.sort();
    if folder == "recordings" {
        let groups = continuity::groups(entries)?;
        let unstarred = groups.into_iter().rev().filter(|group| {
            !group
                .iter()
                .any(|path| continuity::id(path).is_some_and(|id| settings.favorites.contains(id)))
        });
        for group in unstarred.skip(limit as usize) {
            for path in group {
                fs::remove_file(path)?;
            }
        }
    } else {
        for path in entries.into_iter().rev().skip(limit as usize) {
            vault::remove(&path)?;
        }
    }
    Ok(())
}

fn compress(path: &Path) -> Result<()> {
    let output = path.with_extension("jsonl.zst");
    let tmp = path.with_extension("partial");
    let mut z = zstd::Encoder::new(File::create_new(&tmp)?, 6)?;
    z.include_checksum(true)?;
    let n = io::copy(&mut File::open(path)?, &mut z)?;
    z.finish()?.sync_all()?;
    if io::copy(&mut zstd::Decoder::new(File::open(&tmp)?)?, &mut io::sink())? != n {
        return Err("Compressed recording failed verification".into());
    }
    fs::hard_link(&tmp, &output)?;
    fs::remove_file(tmp)?;
    fs::remove_file(path)?;
    Ok(())
}

struct Session {
    path: PathBuf,
    file: File,
    start: Instant,
    last: Row,
    previous: Option<Snapshot>,
    last_write_ms: u64,
    pending_ms: Option<u64>,
}

impl Session {
    fn new(root: &Path) -> Result<Self> {
        let path = root
            .join("recordings")
            .join(format!("run-{}.jsonl", stamp()));
        let file = File::create_new(&path)?;
        Ok(Self {
            path,
            file,
            start: Instant::now(),
            last: Row::new(),
            previous: None,
            last_write_ms: 0,
            pending_ms: None,
        })
    }

    fn expired(&self, elapsed: Duration) -> bool {
        // The post-boss choice has no time limit. Menu, exit and new-run
        // signals still close the recording independently of this timeout.
        if continuity::boss(&self.last).is_some() {
            return false;
        }
        let epilogue = self.last.get("chapter").and_then(|v| v.as_u64()) == Some(3);
        elapsed > Duration::from_secs(if epilogue { 300 } else { 90 })
    }

    fn awaiting_result(&self, event: &Event) -> bool {
        matches!(&event.snapshot, Snapshot::Fresh(row) if combat::provisional_menu(&self.last, row))
            && self
                .start
                .elapsed()
                .saturating_sub(Duration::from_millis(event.elapsed_ms))
                < combat::RESULT_GRACE
    }

    fn late_result(&self, event: &mut Event, row: &Row) {
        if self.awaiting_result(event)
            && matches!(
                row.get("buddy_status").and_then(|v| v.as_str()),
                Some("victory" | "defeat")
            )
            && row.get("final_run") == self.last.get("combat_run")
        {
            event.snapshot = Snapshot::Fresh(row.clone());
            event.elapsed_ms = self.start.elapsed().as_millis() as u64;
        }
    }

    // Keep clock anchors at least once per second and immediately before
    // a change. The live overlay and the save watcher still get every poll.
    fn record(&mut self, mut event: Event) -> Result<()> {
        let clock_only = matches!((&self.previous, &event.snapshot),
            (Some(Snapshot::Fresh(prev)),Snapshot::Fresh(next)) if party_clock_tick(prev,next));
        if clock_only && event.elapsed_ms.saturating_sub(self.last_write_ms) < 1000 {
            self.pending_ms = Some(event.elapsed_ms);
        } else {
            if !clock_only {
                self.flush_tick()?;
            }
            event.write(&mut self.file)?;
            self.pending_ms = None;
            self.last_write_ms = event.elapsed_ms;
        }
        if let Snapshot::Fresh(row) = &mut event.snapshot {
            row.retain(|key, _| !key.starts_with("recording_"));
        }
        self.previous = Some(event.snapshot);
        Ok(())
    }

    fn flush_tick(&mut self) -> Result<()> {
        if let Some(elapsed_ms) = self.pending_ms.take() {
            let snapshot = self.previous.take().expect("pending clock sample");
            Event {
                version: 1,
                elapsed_ms,
                snapshot,
            }
            .write(&mut self.file)?;
        }
        Ok(())
    }

    fn close(&mut self, mut event: Event, watcher: &vault::Watcher) -> Result<()> {
        if let Snapshot::Fresh(row) = &mut event.snapshot
            && let Some(hash) = watcher.saved(continuity::id(&self.path).unwrap())
        {
            row.insert("recording_save".into(), hash.into());
        }
        self.flush_tick()?;
        event.write(&mut self.file)?;
        Ok(())
    }

    fn finish(mut self, root: &Path) -> Result<()> {
        self.flush_tick()?;
        self.file.sync_all()?;
        drop(self.file);
        compress(&self.path)?;
        trim(root, Archive::Runs, &self.last)
    }
}

fn party_clock_tick(prev: &Row, next: &Row) -> bool {
    let ms = |r: &Row| r.get("play_ms").and_then(|v| v.as_u64());
    next.get("bridge_provider").is_some_and(|v| v == "native")
        && crate::coach::party(next)
        && matches!((ms(prev),ms(next)),(Some(a),Some(b)) if b>a && b-a<=1000)
        && prev.len() == next.len()
        && prev
            .iter()
            .all(|(k,v)| {
                if k=="play_ms" || next.get(k)==Some(v) { return true; }
                let limit=match k.as_str(){
                    "current_hourglass_time"=>1.05,
                    "current_hourglass_time_ratio"=>0.002,
                    _=>return false,
                };
                matches!((v.as_f64(),next.get(k).and_then(|n|n.as_f64())),(Some(a),Some(b)) if b>0. && a>b && a-b<=limit)
            })
}

pub(crate) fn restarted(old: &Row, row: &Row) -> bool {
    let number = |r: &Row, key: &str| r.get(key).and_then(|v| v.as_u64());
    if ["hero_name", "combat_run"]
        .iter()
        .any(|key| matches!((old.get(*key), row.get(*key)), (Some(a), Some(b)) if a != b))
        || matches!((number(old, "chapter"), number(row, "chapter")), (Some(a), Some(b)) if a > b)
    {
        return true;
    }
    if !matches!((number(old, "level"), number(row, "level")), (Some(a), Some(b)) if a > b) {
        return false;
    }
    // A resumed chapter may correct its opening level before the first hit.
    let corrected = (number(old, "chapter") == Some(3)
        || (number(old, "resume_level") == Some(32)
            && number(old, "resume_chapter").is_some()
            && number(old, "resume_chapter") == number(old, "chapter")))
        && number(row, "chapter") == number(old, "chapter")
        && number(old, "level") == Some(32)
        && number(old, "combat_run")
            .is_some_and(|id| id > 0 && Some(id) == number(row, "combat_run"))
        && matches!((number(old, "play_ms"), number(row, "play_ms")), (Some(a), Some(b)) if b >= a);
    !corrected
}

pub fn capture(state: &Path) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        signal_hook::flag::register(signal, stop.clone())?;
    }
    capture_until(
        state,
        &stop,
        LiveProfile::default(),
        |_| {},
        claim_capture()?,
    )
}

// Briefly poll faster during menu discovery. A missing or unsupported menu
// must never keep the recorder at its fast rate indefinitely.
fn awaiting_choices(sample: Option<&Snapshot>) -> bool {
    matches!(sample,Some(Snapshot::Fresh(row)) if row.get("bridge_provider").is_some_and(|s|s=="native") && match row.get("selection_kind").and_then(|v|v.as_str()){
        Some("shop")=>!row.contains_key("shop_slots"),
        Some("item_or_reward")=>!row.contains_key("stock_probe"),
        Some("talent")=>!row.contains_key("offer_count") && (!row.contains_key("candidate_count") || row.get("candidate_source").is_some_and(|v| v=="starter_roster")),
        _=>false,
    })
}
#[derive(Default)]
struct Discovery {
    serial: Option<u64>,
    attempts: u8,
}

fn menu_interval(sample: Option<&Snapshot>, state: &mut Discovery) -> Duration {
    let serial = match sample {
        Some(Snapshot::Fresh(row)) => row.get("selection_serial").and_then(|v| v.as_u64()),
        _ => None,
    };
    if state.serial != serial {
        state.serial = serial;
        state.attempts = 0;
    }
    let attempts = &mut state.attempts;
    if let Some(Snapshot::Fresh(row)) = sample
        && row.get("bridge_provider").is_some_and(|s| s == "native")
        && let Some(probe) = row.get("recording_dialogue_probe").and_then(|v| v.as_str())
    {
        // A map or pause screen can also start a search. Limit the burst on handhelds.
        return match probe {
            // The local selection frame is stronger evidence than a pause.
            "foreground" if *attempts < 64 => {
                *attempts += 1;
                Duration::from_millis(12)
            }
            "foreground_confirm" if *attempts < 66 => {
                *attempts += 1;
                Duration::from_millis(25)
            }
            "search" if *attempts < 24 => {
                *attempts += 1;
                Duration::from_millis(12)
            }
            "confirm" if *attempts < 26 => {
                *attempts += 1;
                Duration::from_millis(25)
            }
            _ => Duration::from_millis(250),
        };
    }
    if !awaiting_choices(sample) {
        *attempts = 0;
    } else if let Some(Snapshot::Fresh(row)) = sample {
        // Cold searches can outlast the first burst. Reserve a short confirmation
        // even after backing off, without spinning on a permanently invalid menu.
        let wait = row.get("menu_wait").and_then(|v| v.as_str());
        let limit = match wait {
            Some("searching") => 64,
            Some("confirming") => 66,
            _ => 32,
        };
        if *attempts < limit {
            *attempts += 1;
            return Duration::from_millis(if wait == Some("searching") { 12 } else { 25 });
        }
    }
    Duration::from_millis(250)
}

pub(crate) struct Claim {
    root: PathBuf,
    _lease: File,
}

pub(crate) fn lease(path: &Path) -> Result<File> {
    let file = File::options()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err("Buddy is already running a recording session.".into())
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

pub(crate) fn claim_capture() -> Result<Claim> {
    crate::paths::current()?.prepare()?;
    let root = root()?;
    fs::create_dir_all(root.join("recordings"))?;
    Ok(Claim {
        _lease: lease(&root.join("capture.lock"))?,
        root,
    })
}

#[test]
fn lease_releases_when_owner_exits() {
    let tmp = tests::Temp::new();
    let path = tmp.0.join("capture.lock");
    let owner = lease(&path).unwrap();
    assert!(lease(&path).is_err());
    drop(owner);
    assert!(lease(&path).is_ok());
}

pub(crate) fn capture_until(
    state: &Path,
    stop: &AtomicBool,
    mut profile: LiveProfile,
    mut publish: impl FnMut(&Snapshot),
    claim: Claim,
) -> Result<()> {
    let Claim { root, _lease } = claim;
    eprintln!("Automatic run recording ready");
    let mut active: Option<Session> = None;
    let mut closing: Option<(Session, Event)> = None;
    let mut heartbeat = crate::bridge::runtime::Heartbeat::new(&root);
    let mut discovery = Discovery::default();
    let mut watcher = vault::Watcher::new(state);
    let mut last_seen = None;
    let (tx, rx) = std::sync::mpsc::channel::<Session>();
    let dest = root.clone();
    let worker = std::thread::spawn(move || {
        for session in rx {
            if let Err(e) = session.finish(&dest) {
                eprintln!("Archive: {e}");
            }
        }
    });
    loop {
        let done = stop.load(Ordering::Relaxed);
        let mut sample = profile.sample_recording(state, true)?;

        let interval = menu_interval(sample.as_ref(), &mut discovery);
        #[cfg(any(windows, target_os = "linux"))]
        let interval = profile.startup_delay().unwrap_or(interval);
        #[cfg(any(windows, target_os = "linux"))]
        let watch =
            matches!(&sample, Some(Snapshot::Fresh(row)) if row.contains_key("bridge_provider"));
        if let Some(snapshot) = &sample {
            publish(snapshot);
        }
        let mut fresh = match &mut sample {
            Some(Snapshot::Fresh(r)) => Some(r),
            _ => None,
        };
        if let Some(row) = fresh.as_deref_mut() {
            row.retain(|key, _| !key.starts_with("recording_"));
        }
        let status = fresh
            .as_ref()
            .is_some_and(|r| r.contains_key("buddy_status"));
        if let Some(row) = fresh
            .as_deref_mut()
            .filter(|r| r.contains_key("level") && !status)
        {
            if active.as_ref().is_some_and(|a| restarted(&a.last, row)) {
                tx.send(active.take().unwrap())?;
            }
            if active.is_none() {
                let session = Session::new(&root)?;
                eprintln!("Recording {}", session.path.display());
                let parent = watcher
                    .begin(&root, continuity::id(&session.path).unwrap(), row)
                    .unwrap_or_else(|e| {
                        eprintln!("Run continuity: {e}");
                        String::new()
                    });
                row.insert("recording_parent".into(), parent.into());
                active = Some(session);
            }
            active.as_mut().unwrap().last = row.clone();
            last_seen = Some(Instant::now());
        }
        if let Some(row) = fresh {
            if status
                && active.is_none()
                && let Some((session, event)) = &mut closing
            {
                session.late_result(event, row);
            }
            if status
                && let Some(session) = &mut active
                && let Some(limit) = row.get("keep_runs")
            {
                session.last.insert("keep_runs".into(), limit.clone());
            }
            watcher.observe(row);
        }
        heartbeat.update(
            sample.as_ref(),
            active.is_some() && !status,
            profile.wait_reason(),
        );
        if let Some(a) = &mut active
            && let Some(ev) = Event::changed(a.start, &a.previous, sample)
        {
            if status {
                // Save & Quit can finish writing the profile after the menu appears.
                if let Some((mut prior, event)) = closing.replace((active.take().unwrap(), ev)) {
                    prior.close(event, &watcher)?;
                    tx.send(prior)?;
                }
            } else {
                a.record(ev)?;
            }
        }
        if let Err(e) = watcher.poll(&root, done) {
            eprintln!("Checkpoint: {e}");
        }
        if let Some((session, event)) = &closing
            && (done
                || (!watcher.waiting(continuity::id(&session.path).unwrap())
                    && (active.is_some() || !session.awaiting_result(event))))
        {
            let (mut session, event) = closing.take().unwrap();
            session.close(event, &watcher)?;
            tx.send(session)?;
        }
        // The epilogue cutscene can outlast the normal inactivity timeout.
        if let Some(session) = &active
            && (done || status || last_seen.is_some_and(|t| session.expired(t.elapsed())))
        {
            tx.send(active.take().unwrap())?;
        }
        if done {
            break;
        }
        #[cfg(any(windows, target_os = "linux"))]
        if watch {
            wait_for_menu(interval, stop, || profile.menu_changed());
            continue;
        }
        std::thread::sleep(interval);
    }
    drop(tx);
    worker.join().map_err(|_| "Archive worker failed")?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub struct Temp(pub PathBuf);
    impl Temp {
        #[cfg(feature = "desktop")]
        pub fn recordings(&self) -> PathBuf {
            let path = self.0.join("recordings");
            fs::create_dir_all(&path).unwrap();
            path
        }

        pub fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "buddy-{}-{}-{}",
                std::process::id(),
                stamp(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn epilogue_level_correction_requires_continuous_combat() {
        use serde_json::json;
        let old =
            json!({"chapter":3,"combat_run":3,"play_ms":14200,"level":32,"hero_name":"Merlin"});
        let mut next = old.clone();
        next["level"] = json!(12);
        next["play_ms"] = json!(14700);
        let split = |a: &serde_json::Value, b: &serde_json::Value| {
            restarted(a.as_object().unwrap(), b.as_object().unwrap())
        };
        assert!(!split(&old, &next));
        for (key, value) in [
            ("chapter", json!(0)),
            ("combat_run", json!(4)),
            ("hero_name", json!("Juliet")),
            ("play_ms", json!(0)),
            ("combat_run", json!(null)),
        ] {
            let mut other = next.clone();
            other[key] = value;
            assert!(split(&old, &other));
        }
        let mut regular = old;
        regular["level"] = json!(13);
        assert!(split(&regular, &next));
    }

    #[test]
    fn continued_chapter_survives_a_long_post_boss_pause() {
        use serde_json::json;
        let tmp = Temp::new();
        fs::create_dir(tmp.0.join("recordings")).unwrap();
        let mut session = Session::new(&tmp.0).unwrap();
        session.last = json!({"chapter":1,"combat_run":2,"level":32,"resume_chapter":1,"resume_level":32,"play_ms":0}).as_object().unwrap().clone();
        let mut corrected = session.last.clone();
        corrected.insert("level".into(), 5.into());
        assert!(!restarted(&session.last, &corrected));
        assert!(session.expired(Duration::from_secs(142)));
        session.last.extend(
            json!({"choice_1_event":"gameplay:BOSS_DEFEATED","choice_1_serial":518})
                .as_object()
                .unwrap()
                .clone(),
        );
        assert!(!session.expired(Duration::from_secs(142)));
        corrected.insert("combat_run".into(), 3.into());
        assert!(restarted(&session.last, &corrected));
    }

    #[test]
    fn retain_timer_expiry_resets_and_jumps() {
        let row = |ms: u64, time: f64| {
            serde_json::json!({"hero_count":2,"bridge_provider":"native","play_ms":ms,"current_hourglass_time":time}).as_object().unwrap().clone()
        };
        assert!(party_clock_tick(&row(500, 2.), &row(750, 1.75)));
        for time in [0., 0.1, 1080.] {
            assert!(!party_clock_tick(&row(500, 2.), &row(750, time)));
        }
        assert!(!party_clock_tick(&row(500, 2.), &row(0, 1.75)));
    }

    #[test]
    fn party_clock_thinning_preserves_edges_health_and_final_sample() {
        let tmp = Temp::new();
        fs::create_dir(tmp.0.join("recordings")).unwrap();
        let mut session = Session::new(&tmp.0).unwrap();
        for t in (0..=2250).step_by(250) {
            let row = serde_json::json!({"bridge_provider":"native","hero_count":2,"play_ms":t,
                "party_rows":[{},{"hp":if t<1750 {100} else {40}}]});
            session
                .record(Event {
                    version: 1,
                    elapsed_ms: t,
                    snapshot: Snapshot::Fresh(row.as_object().unwrap().clone()),
                })
                .unwrap();
        }
        session.flush_tick().unwrap();
        let times = fs::read_to_string(session.path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Event>(l).unwrap().elapsed_ms)
            .collect::<Vec<_>>();
        assert_eq!(times, [0, 1000, 1500, 1750, 2250]);
    }

    #[test]
    fn provisional_epilogue_menu_accepts_one_matching_result_before_timeout() {
        use serde_json::json;
        let tmp = Temp::new();
        fs::create_dir(tmp.0.join("recordings")).unwrap();
        let mut session = Session::new(&tmp.0).unwrap();
        session.last = json!({"combat_run":3,"chapter":3})
            .as_object()
            .unwrap()
            .clone();
        let menu = || Event {
            version: 1,
            elapsed_ms: 0,
            snapshot: Snapshot::Fresh(json!({"buddy_status":"ready"}).as_object().unwrap().clone()),
        };
        let mut event = menu();
        let win = json!({"buddy_status":"victory","final_run":3});
        let other = json!({"buddy_status":"defeat","final_run":4});
        session.late_result(&mut event, other.as_object().unwrap());
        assert!(session.awaiting_result(&event));
        session.late_result(&mut event, win.as_object().unwrap());
        assert!(!session.awaiting_result(&event));
        assert_eq!(
            event.snapshot,
            Snapshot::Fresh(win.as_object().unwrap().clone())
        );
        session.start -= combat::RESULT_GRACE;
        let mut expired = menu();
        session.late_result(&mut expired, win.as_object().unwrap());
        assert_eq!(expired.snapshot, menu().snapshot);
    }

    #[test]
    fn portable_folder_follows_the_executable() {
        let tmp = Temp::new();
        let app = tmp.0.join("Desktop Buddy");
        fs::create_dir(&app).unwrap();
        assert_eq!(crate::paths::portable_folder(&app).unwrap(), None);
        fs::write(app.join("Buddy.portable.txt"), []).unwrap();
        let data = crate::paths::portable_folder(&app).unwrap().unwrap();
        fs::create_dir(&data).unwrap();
        fs::write(data.join("desktop-source"), "all://").unwrap();
        let moved = tmp.0.join("Другой диск");
        fs::rename(app, &moved).unwrap();
        let saved = crate::paths::portable_folder(&moved)
            .unwrap()
            .unwrap()
            .join("desktop-source");
        assert_eq!(fs::read_to_string(saved).unwrap(), "all://");
    }

    #[test]
    fn late_save_pair_closes_the_correct_recording_without_a_backup() {
        let tmp = Temp::new();
        let root = &tmp.0;
        fs::create_dir(root.join("recordings")).unwrap();
        let mut session = Session::new(root).unwrap();
        let id = continuity::id(&session.path).unwrap();
        let state = root.join("game/_Logs/Buddy/native");
        let path = root.join("game/_Save/Profile_1.ob");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut watcher = vault::Watcher::new(&state);
        let bytes = crate::inventory::test_profile();
        let cp = crate::inventory::Checkpoint::parse(&bytes).unwrap();
        let mut row = cp.summary();
        row.insert("chapter".into(), 0.into());
        row.insert("backup_enabled".into(), false.into());
        watcher.begin(root, id, &mut row).unwrap();
        watcher.observe(&row);
        fs::write(&path, &bytes).unwrap();
        let menu = serde_json::json!({"buddy_status":"ready"})
            .as_object()
            .unwrap()
            .clone();
        watcher.observe(&menu);
        watcher.poll(root, false).unwrap();
        assert!(watcher.waiting(id));

        let mut next = cp.summary();
        cp.mark_resume(&mut next);
        watcher.begin(root, "next", &mut next).unwrap();
        watcher.observe(&next);
        fs::write(vault::companion(&path).unwrap(), &bytes).unwrap();
        watcher.poll(root, true).unwrap();
        assert!(!watcher.waiting(id));
        assert!(!root.join("checkpoints").exists() && !root.join("continuation").exists());
        session
            .close(
                Event {
                    version: 1,
                    elapsed_ms: 123,
                    snapshot: Snapshot::Fresh(menu),
                },
                &watcher,
            )
            .unwrap();
        let archive = session.path.with_extension("jsonl.zst");
        session.finish(root).unwrap();
        let event: Event = serde_json::from_reader(reader(&archive).unwrap()).unwrap();
        let Snapshot::Fresh(status) = event.snapshot else {
            panic!()
        };
        assert_eq!(status["recording_save"], next["recording_resume"]);
        assert_eq!(event.elapsed_ms, 123);
    }

    #[test]
    fn archive_reopens_and_keeps_unfinished_input_on_failure() {
        let tmp = Temp::new();
        let p = tmp.0.join("recording.jsonl");
        let body = "example recording\n".repeat(300);
        fs::write(&p, &body).unwrap();
        compress(&p).unwrap();
        assert!(!p.exists());
        let z = p.with_extension("jsonl.zst");
        assert_eq!(reader(&z).unwrap().lines().count(), 300);
        fs::write(&p, "another run").unwrap();
        assert!(compress(&p).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "another run");
    }

    #[test]
    fn retention_protects_manual_files_active_runs_and_favorites() {
        let tmp = Temp::new();
        let dir = tmp.0.join("recordings");
        fs::create_dir(&dir).unwrap();
        let id = |i| format!("run-20261217-120000-{i:06}");
        for i in 0..12 {
            let path = dir.join(format!("{}.jsonl", id(i)));
            fs::write(&path, "").unwrap();
            compress(&path).unwrap();
        }
        for f in ["run-manual.jsonl.zst", "run-20251001-120000-000000.jsonl"] {
            fs::write(dir.join(f), "").unwrap();
        }
        trim(&tmp.0, Archive::Runs, &Row::new()).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 14);
        let legacy = serde_json::json!({"runs":10, "saves":10, "favorites":[id(0)]});
        atomic(
            &tmp.0.join("library.json"),
            &serde_json::to_vec(&legacy).unwrap(),
        )
        .unwrap();
        let mut row = Row::new();
        row.insert("keep_saves".into(), 5.into());
        for n in [0, 1, 10, 100, 500] {
            row.insert("keep_runs".into(), n.into());
            trim(&tmp.0, Archive::Runs, &row).unwrap();
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 14);
        row.insert("keep_runs".into(), 5.into());
        trim(&tmp.0, Archive::Runs, &row).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 8);
        assert!(!dir.join(format!("{}.jsonl.zst", id(1))).exists());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn favoriting_does_not_edit_legacy_retention_settings() {
        let tmp = Temp::new();
        let path = tmp.0.join("library.json");
        let legacy = br#"{"runs":10,"saves":50,"favorites":["a"]}"#;
        fs::write(&path, legacy).unwrap();
        let mut stars = Favorites::read(&tmp.0).unwrap();
        assert!(stars.favorites.remove("a"));
        stars.favorites.insert("b".into());
        stars.write(&tmp.0).unwrap();
        assert_eq!(fs::read(path).unwrap(), legacy);
        assert_eq!(
            Favorites::read(&tmp.0).unwrap().favorites,
            BTreeSet::from(["b".into()])
        );
    }
}

#[test]
fn discovery_polling_is_bounded_and_only_for_unresolved_native_menus() {
    let mut discovery = Discovery::default();
    let mut row = crate::coach::Row::new();
    row.insert("selection_kind".into(), "shop".into());
    let mut delay = |row: &crate::coach::Row| {
        menu_interval(Some(&Snapshot::Fresh(row.clone())), &mut discovery).as_millis()
    };
    assert_eq!(delay(&row), 250);
    row.insert("bridge_provider".into(), "native".into());
    for _ in 0..32 {
        assert_eq!(delay(&row), 25);
    }
    assert_eq!(delay(&row), 250);
    row.insert("shop_slots".into(), "confirmed".into());
    assert_eq!(delay(&row), 250);
    row.remove("shop_slots");
    assert_eq!(delay(&row), 25);
}

#[test]
fn dialogue_search_is_bounded_and_reserves_a_quick_confirmation() {
    let mut discovery = Discovery::default();
    let mut delay = |probe: &str| {
        let row = serde_json::json!({"bridge_provider":"native","recording_dialogue_probe":probe});
        menu_interval(
            Some(&Snapshot::Fresh(row.as_object().unwrap().clone())),
            &mut discovery,
        )
        .as_millis()
    };
    for _ in 0..24 {
        assert_eq!(delay("search"), 12);
    }
    assert_eq!(delay("search"), 250);
    assert_eq!(delay("confirm"), 25);
    assert_eq!(delay("confirm"), 25);
    assert_eq!(delay("confirm"), 250);
    for _ in 26..64 {
        assert_eq!(delay("foreground"), 12);
    }
    assert_eq!(delay("foreground"), 250);
    assert_eq!(delay("foreground_confirm"), 25);
    assert_eq!(delay("foreground_confirm"), 25);
    assert_eq!(delay("foreground_confirm"), 250);
    assert_eq!(menu_interval(None, &mut discovery).as_millis(), 250);
    assert_eq!(discovery.attempts, 0);
}

#[test]
fn cold_reward_has_its_own_budget_and_a_fast_final_confirmation() {
    let mut discovery = Discovery::default();
    let mut delay = |serial, reason| {
        let row = serde_json::json!({"bridge_provider":"native","selection_kind":"item_or_reward",
            "selection_serial":serial,"menu_wait":reason});
        menu_interval(
            Some(&Snapshot::Fresh(row.as_object().unwrap().clone())),
            &mut discovery,
        )
        .as_millis()
    };
    for _ in 0..64 {
        assert_eq!(delay(2, "searching"), 12);
    }
    assert_eq!(delay(2, "searching"), 250);
    assert_eq!(delay(2, "confirming"), 25);
    assert_eq!(delay(2, "confirming"), 25);
    assert_eq!(delay(2, "confirming"), 250);
    assert_eq!(delay(3, "searching"), 12);
}

#[cfg(any(test, windows, target_os = "linux"))]
fn wait_for_menu(interval: Duration, stop: &AtomicBool, changed: impl Fn() -> bool) {
    let end = Instant::now() + interval;
    let tick = Duration::from_millis(25);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        std::thread::sleep(left.min(tick));
        if left <= tick || stop.load(Ordering::Relaxed) || changed() {
            break;
        }
    }
}

#[test]
fn menu_watch_interrupts_idle_wait_but_does_not_duplicate_fast_polls() {
    let stop = AtomicBool::new(false);
    let polls = std::cell::Cell::new(0);
    let changed = || {
        polls.set(polls.get() + 1);
        true
    };
    wait_for_menu(Duration::from_millis(250), &stop, changed);
    assert_eq!(polls.get(), 1);
    wait_for_menu(Duration::from_millis(25), &stop, changed);
    assert_eq!(polls.get(), 1);
}

#[test]
fn starter_roster_does_not_slow_hand_confirmation() {
    let mut discovery = Discovery::default();
    let mut row = serde_json::json!({"selection_kind":"talent","bridge_provider":"native","candidate_source":"starter_roster","candidate_count":4,"menu_wait":"confirming"});
    let mut interval = |r: &serde_json::Value| {
        menu_interval(
            Some(&Snapshot::Fresh(r.as_object().unwrap().clone())),
            &mut discovery,
        )
        .as_millis()
    };
    assert_eq!(interval(&row), 25);
    row.as_object_mut().unwrap().remove("candidate_source");
    assert_eq!(interval(&row), 250);
}
