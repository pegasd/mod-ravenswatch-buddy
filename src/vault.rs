use crate::{
    Result,
    coach::Row,
    inventory::{Checkpoint, single_profile},
    library::{self, atomic, stamp},
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub(crate) fn companion(p: &Path) -> Result<PathBuf> {
    let stem = p
        .file_stem()
        .and_then(|v| v.to_str())
        .ok_or("Missing profile filename")?;
    stem.strip_prefix("Profile_")
        .ok_or("Invalid profile")?
        .parse::<u32>()?;
    Ok(p.with_file_name(format!("{stem}_Temp.ob")))
}

fn read_profile(p: &Path) -> Result<Vec<u8>> {
    let m = p.symlink_metadata()?;
    if !m.is_file() || m.len() > 16 * 1024 * 1024 {
        return Err("Expected a regular profile".into());
    }
    let bytes = fs::read(p)?;
    if !bytes.ends_with(&0xaabb2222u32.to_le_bytes()) {
        return Err("Incomplete profile".into());
    }
    Ok(bytes)
}

fn pair(p: &Path) -> Result<Vec<u8>> {
    let data = read_profile(p)?;
    if data != read_profile(&companion(p)?)? {
        return Err("Profile files differ. Wait for saving to finish.".into());
    }
    Ok(data)
}

fn save(root: &Path, source: &Path, data: &[u8], summary: &Row, prefix: &str) -> Result<PathBuf> {
    let parent = root.join("checkpoints");
    fs::create_dir_all(&parent)?;
    let id = format!("{prefix}-{}", stamp());
    let tmp = parent.join(format!(".{id}"));
    fs::create_dir(&tmp)?;
    let name = source.file_name().ok_or("Missing profile")?;
    let target = tmp.join(name);
    atomic(&target, data)?;
    atomic(&companion(&target)?, data)?;
    let meta = json!({"version":1,"hash":blake3::hash(data).to_hex().as_str(),"row":summary,"profile":name.to_str()});
    atomic(&tmp.join("summary.json"), &serde_json::to_vec(&meta)?)?;
    if pair(&target)? != data {
        return Err("Backup verification failed".into());
    }
    fs::rename(&tmp, parent.join(&id))?;
    #[cfg(unix)]
    fs::File::open(&parent)?.sync_all()?;
    Ok(parent.join(id).join(name))
}

pub fn managed(dir: &Path) -> bool {
    let Ok(data) = fs::read(dir.join("summary.json")) else {
        return false;
    };
    let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&data) else {
        return false;
    };
    let Some(name) = meta["profile"].as_str() else {
        return false;
    };
    if meta["version"] != 1 || !name.starts_with("Profile_") || name.contains('/') {
        return false;
    }
    pair(&dir.join(name)).is_ok_and(|bytes| meta["hash"] == blake3::hash(&bytes).to_hex().as_str())
}

pub fn remove(dir: &Path) -> Result<()> {
    if !managed(dir) {
        return Err("Unrecognized checkpoint".into());
    }
    let meta: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("summary.json"))?)?;
    let p = dir.join(meta["profile"].as_str().ok_or("Missing profile")?);
    fs::remove_file(companion(&p)?)?;
    fs::remove_file(p)?;
    fs::remove_file(dir.join("summary.json"))?;
    fs::remove_dir(dir)?;
    Ok(())
}

pub struct Watcher {
    state: PathBuf,
    path: Option<PathBuf>,
    seen: Option<SystemTime>,
    pending: Option<(Row, Instant)>,
    last: Option<Row>,
    recording: Option<String>,
    outgoing: Option<(String, String)>,
}

impl Watcher {
    pub fn new(state: &Path) -> Self {
        let path = single_profile(state);
        let seen = path
            .as_ref()
            .and_then(|p| p.metadata().ok()?.modified().ok());
        Self {
            state: state.to_owned(),
            path,
            seen,
            pending: None,
            last: None,
            recording: None,
            outgoing: None,
        }
    }
    pub fn begin(&mut self, root: &Path, id: &str, row: &mut Row) -> Result<String> {
        self.recording = Some(id.to_owned());
        let consume = |name| -> Result<String> {
            let marker = root.join(name);
            match fs::read_to_string(&marker) {
                Ok(value) => {
                    fs::remove_file(marker)?;
                    Ok(value)
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
                Err(e) => Err(e.into()),
            }
        };
        let value = consume("continuation")?;
        let restored = consume("restored-save")?;
        if row.get("grant_history").and_then(|v| v.as_str()) == Some("resumed")
            && let Some(path) = single_profile(&self.state)
            && let Ok(bytes) = read_profile(&path)
        {
            let hash = blake3::hash(&bytes).to_hex();
            if Checkpoint::parse(&bytes).is_some_and(|cp| cp.matches_resume(row)) {
                row.insert("recording_resume".into(), hash.to_string().into());
            }
            if restored == hash.as_str() {
                row.insert("recording_fork".into(), true.into());
            } else if let Some((parent, expected)) = value.split_once(' ')
                && expected == hash.as_str()
            {
                return Ok(parent.to_owned());
            }
        }
        Ok(String::new())
    }

    pub fn saved(&self, id: &str) -> Option<&str> {
        self.outgoing
            .as_ref()
            .filter(|(run, _)| run == id)
            .map(|(_, hash)| hash.as_str())
    }

    pub fn waiting(&self, id: &str) -> bool {
        self.pending.as_ref().is_some_and(|(row, _)| {
            row.get("recording_id").and_then(|v| v.as_str()) == Some(id)
                && matches!(row.get("chapter").and_then(|v| v.as_u64()), Some(0 | 1))
        }) && self.saved(id).is_none()
    }

    pub fn observe(&mut self, row: &Row) {
        if let Some(status) = row.get("buddy_status") {
            if status == "ready" {
                if let Some(mut last) = self.last.take()
                    && (last.contains_key("recording_id")
                        || row.get("backup_enabled").and_then(|v| v.as_bool()) != Some(false))
                {
                    if let Some(limit) = row.get("keep_saves") {
                        last.insert("keep_saves".into(), limit.clone());
                    }
                    if row.get("backup_enabled") == Some(&false.into()) {
                        last.insert("backup_enabled".into(), false.into());
                    }
                    self.pending = Some((last, Instant::now()));
                }
            } else {
                self.last = None;
            }
        } else if row.contains_key("level") {
            self.last = (self.recording.is_some()
                || row.get("backup_enabled") == Some(&true.into()))
            .then(|| {
                let mut last = row.clone();
                if let Some(id) = &self.recording {
                    last.insert("recording_id".into(), id.clone().into());
                }
                last
            });
        }
    }
    pub fn poll(&mut self, root: &Path, done: bool) -> Result<()> {
        let Some((row, started)) = &self.pending else {
            return Ok(());
        };
        if started.elapsed() > Duration::from_secs(30) {
            self.pending = None;
            return Ok(());
        }
        if self.path.is_none() {
            self.path = single_profile(&self.state);
        }
        let Some(p) = &self.path else {
            return Ok(());
        };
        if single_profile(&self.state).as_ref() != Some(p) {
            return Ok(());
        }
        let time = p.metadata()?.modified()?;
        if self.seen == Some(time) {
            return Ok(());
        }
        // A complete matching pair may disappear as soon as play resumes.
        let bytes = match pair(p) {
            Ok(bytes) => bytes,
            Err(_) if !done && started.elapsed() < Duration::from_secs(1) => return Ok(()),
            Err(e) => return Err(e),
        };
        let Some(checkpoint) = Checkpoint::parse(&bytes) else {
            self.seen = Some(time);
            return Ok(());
        };
        let mut summary = checkpoint.summary();
        let current = row.get("chapter").and_then(|v| v.as_u64());
        let saved = summary["chapter"].as_u64();
        if row.get("hero_name") != summary.get("hero_name")
            || row.get("level") != summary.get("level")
            || !matches!((current,saved),(Some(a),Some(b)) if a.checked_add(1)==Some(b) || a==b)
        {
            eprintln!(
                "Save & Quit skipped: checkpoint does not match the recorded hero, level or chapter"
            );
            self.seen = Some(time);
            return Ok(());
        }
        if let Some(id) = row.get("recording_id").and_then(|v| v.as_str())
            && current.and_then(|n| n.checked_add(1)) == saved
        {
            let hash = blake3::hash(&bytes).to_hex();
            self.outgoing = Some((id.into(), hash.to_string()));
            let marker = format!("{id} {hash}");
            if self.recording.as_deref() == Some(id)
                && let Err(e) = atomic(&root.join("continuation"), marker.as_bytes())
            {
                eprintln!("Run continuity: {e}");
            }
        }
        if row.get("backup_enabled") != Some(&true.into()) {
            self.seen = Some(time);
            self.pending = None;
            return Ok(());
        }
        for k in [
            "held_talents",
            "talent_tiers",
            "talent_count",
            "hero_rank",
            "revives",
            "rerolls",
        ] {
            if let Some(v) = row.get(k) {
                summary.insert(k.into(), v.clone());
            }
        }
        let target = save(root, p, &bytes, &summary, "save")?;
        self.seen = Some(time);
        let result = library::trim(root, library::Archive::Saves, row);
        self.pending = None;
        eprintln!("Saved checkpoint {}", target.display());
        result
    }
}

#[cfg(feature = "desktop")]
pub fn describe(path: &Path) -> Result<Row> {
    let bytes = read_profile(path)?;
    let parent = path.parent().ok_or("No save directory")?;
    let meta = parent.join("summary.json");
    let mut row = if meta.exists() {
        if !managed(parent) {
            return Err("Backup integrity check failed".into());
        }
        let info: serde_json::Value = serde_json::from_slice(&fs::read(meta)?)?;
        if info["profile"].as_str() != path.file_name().and_then(|n| n.to_str()) {
            return Err("Profile mismatch".into());
        }
        info["row"]
            .as_object()
            .ok_or("Malformed checkpoint details")?
            .clone()
    } else {
        Row::new()
    };
    if let Some(cp) = Checkpoint::parse(&bytes) {
        row.extend(cp.summary());
    } else if !parent
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("undo-"))
        || !managed(parent)
    {
        return Err("Not a playable chapter".into());
    }
    if let Some((held, _)) = crate::inventory::saved_skills(&bytes) {
        row.insert("saved_talents".into(), held.into());
    }
    Ok(row)
}

#[cfg(feature = "desktop")]
pub fn running(root: &Path) -> Result<bool> {
    if !cfg!(target_os = "linux") {
        return Ok(true);
    }
    if let Ok(lock) = fs::File::open(root.join("capture.lock"))
        && lock.try_lock().is_err()
    {
        return Ok(true);
    }
    game_open(Path::new("/proc"))
}

#[cfg(feature = "desktop")]
fn game_open(processes: &Path) -> Result<bool> {
    for entry in fs::read_dir(processes)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().parse::<u32>().is_err() {
            continue;
        }
        let p = entry.path();
        if let Ok(name) = fs::read_to_string(p.join("comm"))
            && name.to_ascii_lowercase().starts_with("ravenswatch.exe")
        {
            return Ok(true);
        }
        if let Ok(cmd) = fs::read(p.join("cmdline"))
            && cmd
                .split(|c| *c == 0)
                .any(|s| s.to_ascii_lowercase().ends_with(b"ravenswatch.exe"))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(feature = "desktop")]
#[derive(serde::Serialize, serde::Deserialize)]
struct RestoreJournal {
    target: PathBuf,
    recovery: PathBuf,
    before: String,
    after: String,
}

#[cfg(feature = "desktop")]
impl RestoreJournal {
    fn path(root: &Path) -> PathBuf {
        root.join("restore-pending.json")
    }

    fn begin(root: &Path, target: &Path, recovery: PathBuf, old: &[u8], new: &[u8]) -> Result<()> {
        let journal = Self {
            target: target.canonicalize()?,
            recovery,
            before: blake3::hash(old).to_hex().to_string(),
            after: blake3::hash(new).to_hex().to_string(),
        };
        atomic(&Self::path(root), &serde_json::to_vec(&journal)?)
    }

    fn clear(root: &Path) -> Result<()> {
        fs::remove_file(Self::path(root))?;
        #[cfg(unix)]
        fs::File::open(root)?.sync_all()?;
        Ok(())
    }

    // Only repair a split pair whose two versions belong to this transaction.
    fn finish(root: &Path, target: &Path) -> Result<()> {
        let path = Self::path(root);
        if !path.try_exists()? {
            return Ok(());
        }
        let journal: Self = serde_json::from_slice(&fs::read(path)?)?;
        let backup = &journal.recovery;
        let dir = backup.parent().ok_or("Missing recovery directory")?;
        if target.canonicalize()? != journal.target
            || backup.file_name() != target.file_name()
            || !dir
                .canonicalize()?
                .starts_with(root.join("checkpoints").canonicalize()?)
            || !managed(dir)
        {
            return Err("Cannot verify interrupted restore. Profile unchanged.".into());
        }
        let old = pair(backup)?;
        if blake3::hash(&old).to_hex().as_str() != journal.before {
            return Err("Recovery copy changed".into());
        }
        let temp = companion(target)?;
        let main = read_profile(target)?;
        let other = read_profile(&temp)?;
        if main != other {
            let changed = if main == old {
                &other
            } else if other == old {
                &main
            } else {
                return Err("Unrecognized profile changes. Recovery stopped.".into());
            };
            if blake3::hash(changed).to_hex().as_str() != journal.after {
                return Err("Unexpected profile version. Recovery stopped.".into());
            }
            atomic(if main == old { &temp } else { target }, &old)?;
            if pair(target)? != old {
                return Err("Recovery verification failed".into());
            }
        }
        Self::clear(root)
    }
}

#[cfg(feature = "desktop")]
pub fn recover(root: &Path, state: &Path) -> Result<bool> {
    if !cfg!(target_os = "linux") || !RestoreJournal::path(root).try_exists()? || running(root)? {
        return Ok(false);
    }
    let lock = fs::File::create(root.join("capture.lock"))?;
    lock.try_lock().map_err(|_| "Recorder is active")?;
    let target = single_profile(state).ok_or("Expected one local profile")?;
    if game_open(Path::new("/proc"))? {
        return Ok(false);
    }
    RestoreJournal::finish(root, &target)?;
    Ok(true)
}

#[cfg(feature = "desktop")]
pub fn restore(root: &Path, state: &Path, backup: &Path, expected: &str) -> Result<PathBuf> {
    if running(root)? {
        return Err("Close Ravenswatch before restoring".into());
    }
    restore_closed(root, state, backup, expected, Path::new("/proc"))
}

#[cfg(feature = "desktop")]
fn restore_closed(
    root: &Path,
    state: &Path,
    backup: &Path,
    expected: &str,
    processes: &Path,
) -> Result<PathBuf> {
    let lock = fs::File::create(root.join("capture.lock"))?;
    lock.try_lock().map_err(|_| "Recorder is active")?;
    let target = single_profile(state).ok_or("Expected one local profile")?;
    if game_open(processes)? {
        return Err("Close Ravenswatch before restoring".into());
    }
    RestoreJournal::finish(root, &target)?;
    if backup.file_name() != target.file_name()
        || !backup
            .canonicalize()?
            .starts_with(root.join("checkpoints").canonicalize()?)
    {
        return Err("Wrong save slot or library".into());
    }
    describe(backup)?;
    let data = pair(backup)?;
    if blake3::hash(&data).to_hex().as_str() != expected {
        return Err("Selected backup changed. Refresh first.".into());
    }
    let old = pair(&target)?;
    let recovery = save(root, &target, &old, &Row::new(), "undo")?;
    if pair(&target)? != old {
        return Err("Active save changed during restore".into());
    }
    if game_open(processes)? {
        return Err("Ravenswatch opened during restore. Profile unchanged.".into());
    }
    // A replay of an archived save starts a new history entry.
    if let Err(e) = fs::remove_file(root.join("continuation"))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(e.into());
    }
    // Persist before the switch so a crash after the write cannot link a replay.
    atomic(&root.join("restored-save"), expected.as_bytes())?;
    RestoreJournal::begin(root, &target, recovery.clone(), &old, &data)?;
    let temp = companion(&target)?;
    let write = |bytes: &[u8]| -> Result<()> {
        atomic(&temp, bytes)?;
        atomic(&target, bytes)?;
        if pair(&target)? != bytes {
            return Err("Restore verification failed".into());
        }
        Ok(())
    };
    if let Err(e) = write(&data) {
        if write(&old).is_err() {
            return Err(format!("Rollback failed. Recovery: {}", recovery.display()).into());
        }
        RestoreJournal::clear(root)?;
        return Err(e);
    }
    RestoreJournal::clear(root)?;
    Ok(recovery)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{inventory::test_profile, library::tests::Temp};

    fn fixture(root: &Path) -> (PathBuf, PathBuf) {
        let state = root.join("game/mods/Buddy/.rsmm_state");
        let path = root.join("game/_Save/Profile_1.ob");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        for p in [&path, &companion(&path).unwrap()] {
            fs::write(p, 0xaabb2222u32.to_le_bytes()).unwrap();
            fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(10000))
                .unwrap();
        }
        (state, path)
    }

    #[test]
    fn only_a_matching_opted_in_save_at_menu_is_archived_once() {
        let tmp = Temp::new();
        let root = &tmp.0;
        let (state, path) = fixture(root);
        let mut watcher = Watcher::new(&state);
        let bytes = test_profile();
        let mut row = Checkpoint::parse(&bytes).unwrap().summary();
        let menu = json!({"buddy_status":"ready"}).as_object().unwrap().clone();
        watcher.observe(&row);
        fs::write(&path, &bytes).unwrap();
        watcher.observe(&menu);
        watcher.poll(root, true).unwrap();
        row.insert("backup_enabled".into(), true.into());
        watcher.observe(&row);
        watcher.poll(root, true).unwrap();
        assert!(!root.join("checkpoints").exists());
        watcher.observe(&menu);
        watcher.poll(root, false).unwrap();
        assert!(watcher.poll(root, true).is_err());
        fs::write(companion(&path).unwrap(), &bytes).unwrap();
        let mut other = row.clone();
        other.insert("hero_name".into(), "Juliet".into());
        watcher.observe(&other);
        watcher.observe(&menu);
        watcher.poll(root, true).unwrap();
        assert!(!root.join("checkpoints").exists());
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(20000))
            .unwrap();
        watcher.observe(&row);
        watcher.observe(&menu);
        watcher.poll(root, true).unwrap();
        watcher.poll(root, true).unwrap();
        let mut entries = fs::read_dir(root.join("checkpoints")).unwrap();
        let dir = entries.next().unwrap().unwrap().path();
        assert!(entries.next().is_none());
        assert!(managed(&dir));
        let p = dir.join("Profile_1.ob");
        assert_eq!(pair(&p).unwrap(), bytes);
        fs::write(&p, b"corrupt").unwrap();
        assert!(!managed(&dir));
        assert!(remove(&dir).is_err());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn restore_only_verified_checkpoint_then_recover_previous_profile() {
        let tmp = Temp::new();
        let root = &tmp.0;
        let (state, path) = fixture(root);
        let original = pair(&path).unwrap();
        let bytes = test_profile();
        let backup = save(root, &path, &bytes, &Row::new(), "save").unwrap();
        let hash = blake3::hash(&bytes).to_hex();
        let processes = root.join("proc");
        let game = processes.join("123");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("comm"), "Ravenswatch.exe\n").unwrap();
        assert!(restore_closed(root, &state, &backup, &hash, &processes).is_err());
        fs::write(game.join("comm"), "wine").unwrap();
        fs::write(
            game.join("cmdline"),
            b"wine\0Z:\\Ravenswatch\\RAVENSWATCH.EXE\0",
        )
        .unwrap();
        assert!(restore_closed(root, &state, &backup, &hash, &processes).is_err());
        assert_eq!(pair(&path).unwrap(), original);
        fs::write(game.join("cmdline"), b"unrelated\0").unwrap();
        let lock = fs::File::create(root.join("capture.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(restore_closed(root, &state, &backup, &hash, &processes).is_err());
        drop(lock);
        assert!(restore_closed(root, &state, &backup, "wrong", &processes).is_err());
        assert_eq!(pair(&path).unwrap(), original);
        assert_eq!(fs::read_dir(root.join("checkpoints")).unwrap().count(), 1);
        fs::write(root.join("continuation"), "old run").unwrap();
        let undo = restore_closed(root, &state, &backup, &hash, &processes).unwrap();
        assert!(!root.join("continuation").exists());
        let cp = Checkpoint::parse(&bytes).unwrap();
        let mut row = cp.summary();
        cp.mark_resume(&mut row);
        assert_eq!(
            Watcher::new(&state).begin(root, "fork", &mut row).unwrap(),
            ""
        );
        assert_eq!(row["recording_resume"], hash.as_str());
        assert_eq!(row["recording_fork"], true);
        assert_eq!(pair(&path).unwrap(), bytes);
        assert_eq!(pair(&undo).unwrap(), original);
        assert!(managed(undo.parent().unwrap()));
        assert!(describe(&undo).is_ok());
        assert!(
            undo.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("undo-")
        );
        restore_closed(
            root,
            &state,
            &undo,
            &blake3::hash(&original).to_hex(),
            &processes,
        )
        .unwrap();
        assert_eq!(pair(&path).unwrap(), original);
    }

    #[test]
    fn matching_checkpoint_survives_loss_of_solo_binding_before_save() {
        let tmp = Temp::new();
        let root = &tmp.0;
        let (state, path) = fixture(root);
        let mut watcher = Watcher::new(&state);
        let bytes = test_profile();
        let mut row = Checkpoint::parse(&bytes).unwrap().summary();
        let mut solo = crate::heroes::Solo::default();
        row.extend(json!({"hero_count":1,"game_session_size":1,"combat_run":1,"chapter":0,"hp":44,"backup_enabled":true}).as_object().unwrap().clone());
        solo.observe(&mut row);
        watcher.begin(root, "first", &mut row).unwrap();
        watcher.observe(&row);
        row.remove("hero_name");
        row.remove("hp");
        solo.observe(&mut row);
        assert_eq!(row["hero_binding_lost"], true);
        watcher.observe(&row);
        fs::write(&path, &bytes).unwrap();
        fs::write(companion(&path).unwrap(), &bytes).unwrap();
        watcher.observe(json!({"buddy_status":"ready"}).as_object().unwrap());
        watcher.poll(root, true).unwrap();
        assert!(watcher.saved("first").is_some());
        assert_eq!(fs::read_dir(root.join("checkpoints")).unwrap().count(), 1);
    }

    #[test]
    fn continuation_is_single_use_and_independent_of_backups() {
        for (backup, changed) in [(false, false), (true, false), (true, true)] {
            let tmp = Temp::new();
            let root = &tmp.0;
            let (state, path) = fixture(root);
            let mut watcher = Watcher::new(&state);
            let bytes = test_profile();
            let mut row = Checkpoint::parse(&bytes).unwrap().summary();
            row.insert("chapter".into(), 0.into());
            row.insert("backup_enabled".into(), backup.into());
            assert_eq!(watcher.begin(root, "chapter1", &mut row).unwrap(), "");
            watcher.observe(&row);
            fs::write(&path, &bytes).unwrap();
            fs::write(companion(&path).unwrap(), &bytes).unwrap();
            watcher.observe(json!({"buddy_status":"ready"}).as_object().unwrap());
            assert!(watcher.waiting("chapter1"));
            watcher.poll(root, true).unwrap();
            let hash = blake3::hash(&bytes).to_hex();
            assert_eq!(watcher.saved("chapter1"), Some(hash.as_str()));
            assert!(!watcher.waiting("chapter1"));
            assert_eq!(root.join("checkpoints").exists(), backup);
            if changed {
                fs::write(&path, 0xaabb2222u32.to_le_bytes()).unwrap();
            }
            let mut watcher = Watcher::new(&state);
            let cp = Checkpoint::parse(&bytes).unwrap();
            let mut row = cp.summary();
            cp.mark_resume(&mut row);
            assert_eq!(
                watcher.begin(root, "chapter2", &mut row).unwrap(),
                if changed { "" } else { "chapter1" }
            );
            assert_eq!(row.contains_key("recording_resume"), !changed);
            row.remove("recording_resume");
            assert_eq!(watcher.begin(root, "remote", &mut row).unwrap(), "");
            assert_eq!(
                row.get("recording_resume").and_then(|v| v.as_str()),
                (!changed).then_some(hash.as_str())
            );
        }
    }

    #[test]
    fn pending_backup_survives_resume_while_companion_finishes() {
        let tmp = Temp::new();
        let root = &tmp.0;
        let (state, path) = fixture(root);
        let mut watcher = Watcher::new(&state);
        let bytes = test_profile();
        let mut row = Checkpoint::parse(&bytes).unwrap().summary();
        row.insert("backup_enabled".into(), true.into());
        watcher.observe(&row);
        fs::write(&path, &bytes).unwrap();
        watcher.observe(json!({"buddy_status":"ready"}).as_object().unwrap());
        watcher.poll(root, false).unwrap();
        assert!(!root.join("checkpoints").exists());
        row.insert("level".into(), 99.into());
        watcher.observe(&row);
        fs::write(companion(&path).unwrap(), &bytes).unwrap();
        watcher.poll(root, false).unwrap();
        watcher.poll(root, true).unwrap();
        let mut entries = fs::read_dir(root.join("checkpoints")).unwrap();
        let backup = entries.next().unwrap().unwrap().path();
        assert!(entries.next().is_none());
        assert_eq!(pair(&backup.join("Profile_1.ob")).unwrap(), bytes);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn interrupted_restore_repairs_only_known_split_versions() {
        let tmp = Temp::new();
        let root = &tmp.0;
        let (_, path) = fixture(root);
        let temp = companion(&path).unwrap();
        let old = pair(&path).unwrap();
        let new = test_profile();
        let undo = save(root, &path, &old, &Row::new(), "undo").unwrap();
        RestoreJournal::begin(root, &path, undo.clone(), &old, &new).unwrap();
        let mut unknown = vec![42];
        unknown.extend(&old);
        atomic(&temp, &unknown).unwrap();
        assert!(RestoreJournal::finish(root, &path).is_err());
        assert_eq!(read_profile(&temp).unwrap(), unknown);
        assert!(RestoreJournal::path(root).exists());
        atomic(&temp, &new).unwrap();
        RestoreJournal::finish(root, &path).unwrap();
        assert_eq!(pair(&path).unwrap(), old);
        assert!(!RestoreJournal::path(root).exists());
        RestoreJournal::begin(root, &path, undo, &old, &new).unwrap();
        atomic(&temp, &new).unwrap();
        atomic(&path, &new).unwrap();
        RestoreJournal::finish(root, &path).unwrap();
        assert_eq!(pair(&path).unwrap(), new);
        assert!(!RestoreJournal::path(root).exists());
    }

    #[test]
    fn save_limit_only_prunes_unstarred_automatic_backups() {
        let tmp = Temp::new();
        let root = &tmp.0;
        let (_, path) = fixture(root);
        let bytes = test_profile();
        let mut saves = (0..22)
            .map(|_| save(root, &path, &bytes, &Row::new(), "save").unwrap())
            .collect::<Vec<_>>();
        saves.sort();
        let undo = save(root, &path, &bytes, &Row::new(), "undo").unwrap();
        let manual = save(root, &path, &bytes, &Row::new(), "manual").unwrap();
        let id = saves[0]
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        fs::write(
            root.join("favorites.json"),
            json!({"favorites":[id]}).to_string(),
        )
        .unwrap();
        let mut row = Row::new();
        row.insert("keep_runs".into(), 5.into());
        library::trim(root, library::Archive::Saves, &row).unwrap();
        assert!(saves.iter().all(|p| p.exists()));
        row.insert("keep_saves".into(), 20.into());
        library::trim(root, library::Archive::Saves, &row).unwrap();
        assert!(saves[0].exists() && manual.exists() && undo.exists());
        assert!(!saves[1].exists());
        assert!(saves[2..].iter().all(|p| p.exists()));
    }
}
