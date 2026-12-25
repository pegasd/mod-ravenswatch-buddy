mod chapters;
mod legacy;
mod pages;
mod party;
pub(super) use party::Member;
mod pickups;
mod recovery;
mod timing;
use crate::{Event, Result, Snapshot, coach::Row, combat, heroes, items, library, vault};
use chrono::{DateTime, Local};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    io::{BufRead, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};
pub use timing::Timing;

pub fn text<'a>(r: &'a Row, k: &str) -> &'a str {
    r.get(k).and_then(Value::as_str).unwrap_or("")
}
pub fn num(r: &Row, k: &str) -> Option<u64> {
    r.get(k)?.as_u64()
}
pub fn hero(r: &Row) -> &str {
    r.get("hero_name")
        .and_then(Value::as_str)
        .unwrap_or("Unknown hero")
}
pub fn clock(ms: u64) -> String {
    format!("{:02}:{:02}", ms / 60000, ms / 1000 % 60)
}

pub fn talents(r: &Row) -> Vec<(String, String)> {
    if let Some(list) = r.get("saved_talents").and_then(Value::as_array) {
        return list
            .iter()
            .filter_map(|v| {
                Some((
                    v["name"].as_str()?.to_owned(),
                    tier(v["tier"].as_u64()?).to_string(),
                ))
            })
            .collect();
    }
    let levels: BTreeMap<_, _> = text(r, "talent_tiers")
        .split('|')
        .filter_map(|s| s.trim().split_once('='))
        .collect();
    text(r, "held_talents")
        .split('|')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| {
            let name = heroes::display(r, id).unwrap_or(id.trim_start_matches("Skill Controller "));
            let rank = levels
                .get(id)
                .and_then(|v| v.parse().ok())
                .map(tier)
                .unwrap_or("");
            (name.to_owned(), rank.to_owned())
        })
        .collect()
}
fn tier(n: u64) -> &'static str {
    match n {
        0 => "Common",
        1 => "Rare",
        2 => "Epic",
        3 => "Legendary",
        4 => "Ultimate",
        _ => "",
    }
}

pub fn stacks(r: &Row) -> BTreeMap<String, u64> {
    if let Some(items) = r
        .get("review_stacks")
        .or_else(|| r.get("item_stacks"))
        .and_then(Value::as_object)
    {
        return items
            .iter()
            .filter_map(|(id, v)| Some((id.clone(), v.as_u64()?)))
            .collect();
    }
    let mut list = BTreeMap::new();
    for grant in text(r, "grant_totals").split('|') {
        if let Some((id, n)) = grant.split_once('=')
            && items::catalog_item(id).is_some_and(|it| it.rarity != "Powerups")
            && let Ok(count) = n.parse()
        {
            list.insert(id.to_owned(), count);
        }
    }
    if list.is_empty() {
        for id in text(r, "active_items")
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            *list.entry(id.to_string()).or_default() += 1;
        }
    }
    list
}

#[derive(Clone)]
pub struct Frame {
    pub ms: u64,
    pub party: Arc<[Row]>,
    page: Option<pages::Entry>,
    pub gap: bool,
    pub offers: String,
    pub advice: String,
}
impl Frame {
    pub fn row(&self, player: usize) -> Option<&Row> {
        self.party.get(player)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Chapter,
    Talent,
    Item,
    Choice,
    Loss,
    Gap,
    Result,
    Level,
    Boss,
}
#[derive(Clone)]
pub struct Mark {
    pub ms: u64,
    pub kind: Kind,
    pub label: String,
}
#[derive(Clone)]
pub struct Run {
    pub challenges: super::challenges::Challenges,
    pub id: String,
    pub parts: Vec<String>,
    pub file: PathBuf,
    pub when: DateTime<Local>,
    pub result: String,
    pub frames: Vec<Frame>,
    pub marks: Vec<Mark>,
    pub save: Option<String>,
    pub offset: u64,
    pub timing: Timing,
    pub wall_ms: u64,
}
impl Run {
    pub fn end(&self) -> u64 {
        self.frames.last().map_or(0, |f| f.ms)
    }
    pub fn at(&self, ms: u64) -> std::borrow::Cow<'_, Frame> {
        self.frames[self
            .frames
            .partition_point(|f| f.ms <= ms)
            .saturating_sub(1)]
        .expanded()
    }
    pub fn last(&self) -> &Row {
        &self.frames.last().unwrap().party[0]
    }
    fn trim_tail_gap(&mut self) {
        if self.frames.last().is_some_and(|f| f.gap) {
            self.frames.pop();
            self.marks.pop_if(|m| m.kind == Kind::Gap);
        }
    }

    fn mark(&mut self, ms: u64, kind: Kind, label: String) {
        self.marks.push(Mark { ms, kind, label });
    }
    fn new_offers(&self, frame: &Frame) -> bool {
        if frame.offers.is_empty() {
            return false;
        }
        let row = &frame.party[0];
        let serial = num(row, "selection_serial");
        let previous = if serial.is_some() {
            // A covered menu or a pending probe can hide the same roll for several frames.
            self.frames.iter().rev().find(|f| !f.offers.is_empty())
        } else {
            self.frames.last()
        };
        let Some(prev) = previous else { return true };
        let old = &prev.party[0];
        if serial.is_some()
            && (serial != num(old, "selection_serial")
                || num(row, "chapter") != num(old, "chapter"))
        {
            return true;
        }
        if frame.offers == prev.offers {
            return false;
        }
        // Removing a sold slot doesn't constitute a new shop roll.
        !(serial.is_some()
            && num(row, "shop_revision").is_some_and(|n| n > 0)
            && old.contains_key("shop_revision")
            && frame
                .offers
                .split(" / ")
                .all(|name| prev.offers.split(" / ").any(|s| s == name)))
    }

    fn observe(&mut self, mut frame: Frame) {
        // Keep each timestamp and offer, sharing only identical player data.
        if let Some(last) = self.frames.last()
            && last.party == frame.party
        {
            frame.party = last.party.clone();
        }
        let ms = frame.ms;
        let r = &frame.party[0];
        if frame.gap {
            self.mark(ms, Kind::Gap, "Recording paused".into());
            self.frames.push(frame);
            return;
        }
        self.challenges.observe(r);
        let last = self.frames.last();
        let old = last.map(|f| &f.party[0]);
        let mut changes = Vec::new();
        if let Some(ch) = num(r, "chapter")
            && old.and_then(|o| num(o, "chapter")) != Some(ch)
        {
            let title = if ch == 3 {
                "Epilogue · House of Nightmares".into()
            } else {
                format!("Chapter {}", ch.saturating_add(1))
            };
            changes.push((Kind::Chapter, title));
        }
        if r.get("completed_melodies") != old.and_then(|p| p.get("completed_melodies")) {
            for melody in crate::melodies::completed(r) {
                let label = format!("Melody · {}", melody.info().name);
                if !self.marks.iter().any(|m| m.label == label)
                    && !changes.iter().any(|(_, s)| s == &label)
                {
                    changes.push((Kind::Item, label));
                }
            }
        }
        if let Some(label) = r.get("recovered_event").and_then(Value::as_str) {
            self.result = "Recovered".into();
            let kind = match text(r, "recovered_kind") {
                "item" => Kind::Item,
                "talent" => Kind::Talent,
                "level" => Kind::Level,
                "boss" => Kind::Result,
                _ => Kind::Choice,
            };
            changes.push((kind, label.to_owned()));
        } else if let Some(prev) = old {
            let form = text(r, "transformed_hero");
            if !form.is_empty() && form != text(prev, "transformed_hero") {
                changes.push((Kind::Talent, format!("Transfiguration · {form}")));
            }
            let increased =
                |field| matches!((num(prev, field), num(r, field)), (Some(a), Some(b)) if b > a);
            let down = increased("deathdoor_hero_count");
            let multiplayer = frame.party.len() > 1 || crate::coach::party(r);
            let solo = num(r, "hero_count") == Some(1)
                && !multiplayer
                && num(r, "game_session_size").is_none_or(|n| n == 1);
            let partner = || party::standing_partner(last?, &frame);
            let transition = last.and_then(|f| party::health_transition(f, &frame));
            if down && let Some(name) = transition.or_else(partner) {
                changes.push((Kind::Loss, format!("{name} entered Death’s Door")));
            } else if down {
                changes.push((
                    Kind::Loss,
                    if solo {
                        "Entered Death’s Door"
                    } else {
                        "Party member entered Death’s Door"
                    }
                    .into(),
                ));
            }
            if increased("hero_deaths") && !(down && (solo || multiplayer)) {
                let label = if multiplayer {
                    "Party member died"
                } else {
                    "Hero death"
                };
                changes.push((Kind::Loss, label.into()));
            }
            let token = increased("token_revives");
            let altar = increased("altar_revives");
            if !token
                && !altar
                && !down
                && let Some(name) =
                    transition.or_else(|| increased("hero_revives").then(partner).flatten())
            {
                changes.push((Kind::Loss, format!("{name} revived")));
            } else if increased("hero_revives") && !token && !altar {
                let label = if multiplayer {
                    "Party member revived"
                } else {
                    "Hero revived"
                };
                changes.push((Kind::Loss, label.into()));
            }
            if altar {
                changes.push((Kind::Loss, "Altar revival".into()));
            }
            if let Some(lvl) = num(r, "level")
                && num(prev, "level").is_some_and(|l| l < lvl)
            {
                changes.push((Kind::Level, format!("Reached level {lvl}")));
            }
            if token {
                changes.push((Kind::Loss, "Feather revival".into()));
            } else if let Some(n) = num(r, "revives")
                && num(prev, "revives").is_some_and(|old| n < old)
            {
                let label = if multiplayer {
                    "Shared feathers"
                } else {
                    "Feathers remaining"
                };
                changes.push((Kind::Loss, format!("{label} · {n}")));
            }
            if let Some(label) = r.get("review_upgrade").and_then(Value::as_str) {
                changes.push((Kind::Talent, label.into()));
            } else if text(r, "held_talents") != text(prev, "held_talents")
                || text(r, "talent_tiers") != text(prev, "talent_tiers")
            {
                let before = talents(prev);
                for (name, tier) in talents(r) {
                    if !tier.is_empty()
                        && before
                            .iter()
                            .any(|t| t.0 == name && !t.1.is_empty() && t.1 != tier)
                    {
                        changes.push((Kind::Talent, format!("{name} · {tier}")));
                    }
                }
            }
            // Confirming a form can restore saved stacks without a new grant.
            let restored = r.contains_key("transformed_hero")
                && text(r, "inventory_status") == "reconciled"
                && text(prev, "inventory_status") == "registration_mismatch";
            if !r.contains_key("review_reload")
                && (r.get("grant_totals") != prev.get("grant_totals")
                    || (!restored
                        && (r.get("item_stacks") != prev.get("item_stacks")
                            || r.get("review_stacks") != prev.get("review_stacks"))))
            {
                let before = stacks(prev);
                // The checkpoint may arrive after the first frame of a linked
                // chapter. Only copies beyond its baseline are new pickups.
                let saved = r
                    .get("checkpoint_items")
                    .and_then(Value::as_object)
                    .filter(|_| {
                        !multiplayer
                            && text(r, "grant_history") == "resumed"
                            && num(r, "chapter") == num(r, "resume_chapter")
                            && (num(prev, "chapter") != num(r, "chapter")
                                || !prev.contains_key("checkpoint_items"))
                    });
                for (id, n) in stacks(r) {
                    let was = before.get(&id).copied().unwrap_or_default();
                    let carried = saved.and_then(|items| num(items, &id)).unwrap_or_default();
                    if n > was.max(carried) {
                        changes.push((Kind::Item, format!("{} ×{n}", items::name(&id))));
                    }
                }
            }
        }
        if let Some(label) = r.get("review_transaction").and_then(Value::as_str) {
            changes.push((Kind::Item, label.into()));
        }
        if frame.party.len() > 1
            && let Some(previous) = last
        {
            party::build_changes(previous, &frame, &mut changes);
        }
        if let Some(duration) = num(r, "review_boss_ms") {
            changes.push((Kind::Boss, format!("Boss fight · {}", clock(duration))));
        }
        if self.new_offers(&frame) {
            changes.push((Kind::Choice, format!("Choice · {}", frame.offers)));
        }
        for (kind, label) in changes {
            self.mark(ms, kind, label);
        }
        self.frames.push(frame);
    }
}

fn snapshot(mut row: Row, ms: u64, recovery: &mut recovery::Build) -> Frame {
    if !row.contains_key("hero_name") {
        heroes::annotate(&mut row);
    }
    let offers = if text(&row, "candidate_source") == "starter_roster"
        && text(&row, "menu_wait") == "confirming"
    {
        String::new()
    } else if let Some(shop) = items::shop_offers(&row) {
        shop.into_iter()
            .map(items::name)
            .collect::<Vec<_>>()
            .join(" / ")
    } else if row.contains_key("offer_count") || row.contains_key("candidate_count") {
        crate::choices::talent_cards(&row)
    } else if num(&row, "shop") != Some(1)
        && let Some(ids) = crate::item_coach::verified_ids(&row)
    {
        ids.iter()
            .map(|s| items::name(s))
            .collect::<Vec<_>>()
            .join(" / ")
    } else if text(&row, "selection_kind") == "refugee"
        && text(&row, "selection_screen") == "SelectionMenu"
        && (!crate::coach::party(&row) || crate::party::local_menu(&row))
        && row.get("selection_blocked") != Some(&Value::Bool(true))
        && !row.contains_key("hero_binding_lost")
        && let Some(offer) = crate::history::corpse::Corpse::parse(text(&row, "selection_context"))
    {
        let risk = if offer.health_cost {
            "HP loss"
        } else {
            "Vulnerable"
        };
        format!("Corpse · {} or {risk}", offer.reward)
    } else {
        String::new()
    };
    let advice = if offers.is_empty() {
        String::new()
    } else {
        crate::hud::advice(&Snapshot::Fresh(row.clone()))
            .map(
                |(name, detail)| match (name.is_empty(), detail.is_empty()) {
                    (true, _) => detail,
                    (_, true) => name,
                    _ => format!("{name} · {detail}"),
                },
            )
            .unwrap_or_default()
    };
    recovery.update(&mut row);
    row.remove("review_transaction");
    row.remove("review_upgrade");
    if let Some(transaction) = recovery.interactions.observe(&row) {
        use crate::history::interactions::Transaction;
        let (field, label) = match transaction {
            Transaction::Upgrade(label) => ("review_upgrade", label),
            Transaction::Other(label) => ("review_transaction", label),
        };
        row.insert(field.into(), label.into());
    }
    if row.get("bridge_provider").is_some_and(|v| v == "native")
        && let Some(slots) = row
            .get("shop_slots")
            .and_then(Value::as_str)
            .and_then(items::slots)
    {
        row.insert(
            "shop_revision".into(),
            slots.iter().filter(|s| s.1).count().into(),
        );
    }
    if row
        .get("party_rows")
        .and_then(Value::as_array)
        .is_some_and(|p| p.len() > 1)
    {
        row.insert("party_run".into(), true.into());
    }
    let others = row.remove("party_rows");
    // Older files use the purchase count as the stock revision.
    if let Some(count) = row.remove("shop_purchases") {
        row.entry("shop_revision").or_insert(count);
    }
    // Keep only review fields after computing advice. The recording retains the full sample.
    row.retain(|k, _| {
        matches!(
            k.as_str(),
            "chapter"
                | "selection_serial"
                | "shop_revision"
                | "review_transaction"
                | "review_upgrade"
                | "game_session_size"
                | "reported_players"
                | "local_confirmed"
                | "is_session_host"
                | "is_connected_to_session"
                | "roster_status"
                | "lobby_self"
                | "lobby_allies"
                | "game_difficulty"
                | "run_modifiers"
                | "level"
                | "hero_rank"
                | "hp"
                | "max_hp"
                | "armor"
                | "attack_power"
                | "crit_chance"
                | "crit_damage"
                | "shards"
                | "rerolls"
                | "revives"
                | "hero_deaths"
                | "hero_revives"
                | "token_revives"
                | "altar_revives"
                | "hero_count"
                | "deathdoor_hero_count"
                | "recovered_event"
                | "recovered_kind"
                | "hero_name"
                | "transformed_hero"
                | "hero_unresolved"
                | "hero_binding_lost"
                | "bridge_provider"
                | "combat_run"
                | "recording_parent"
                | "recording_resume"
                | "recording_fork"
                | "resume_level"
                | "resume_chapter"
                | "resume_shards"
                | "chapter_boss"
                | "saved_talents"
                | "talent_tiers"
                | "held_talents"
                | "item_stacks"
                | "review_stacks"
                | "review_reload"
                | "review_trades"
                | "review_includes_save"
                | "game_build"
                | "inventory_status"
                | "active_items"
                | "grant_totals"
                | "grant_history"
                | "saved_damage"
                | "checkpoint_play_ms"
                | "completed_melodies"
                | "checkpoint_items"
                | "checkpoint_damage"
                | "damage"
                | "unknown_target_damage"
                | "scenery_damage"
        ) || (k.starts_with("lobby_ally_") && (k.ends_with("_slot") || k.ends_with("_pick")))
            || ["party_", "dealt_", "enemy_damage_"]
                .iter()
                .any(|prefix| k.starts_with(prefix))
    });
    let mut party = vec![row];
    if let Some(Value::Array(rows)) = others {
        for other in rows.into_iter().skip(1).take(3) {
            if let Value::Object(mut peer) = other {
                heroes::annotate(&mut peer);
                party.push(peer);
            }
        }
    }
    if party.len() == 1 {
        party::observations(&mut party);
    }
    Frame {
        ms,
        party: party.into(),
        page: None,
        gap: false,
        offers,
        advice,
    }
}

const MAX_RECORDING_BYTES: u64 = 512 << 20;
const MAX_RECORDING_LINE_BYTES: u64 = 8 << 20;

fn read_recording_line(
    input: &mut impl BufRead,
    line: &mut String,
    remaining: &mut u64,
    line_limit: u64,
) -> Result<bool> {
    line.clear();
    let read = input
        .take((*remaining).min(line_limit) + 1)
        .read_line(line)? as u64;
    if read > *remaining {
        return Err("Recording exceeds 512 MiB".into());
    }
    if read > line_limit {
        return Err("Recording contains a line longer than 8 MiB".into());
    }
    *remaining -= read;
    Ok(read != 0)
}

// Validate before publishing a completed transfer. Live JSONL can end mid-row.
pub(super) fn validate_archive(bytes: &[u8], raw: &Path) -> Result<()> {
    let mut decoder = zstd::Decoder::new(bytes)?;
    decoder.window_log_max(26)?;
    let mut input = std::io::BufReader::new(decoder);
    let mut line = String::new();
    let mut remaining = MAX_RECORDING_BYTES;
    let mut last = 0;
    while read_recording_line(
        &mut input,
        &mut line,
        &mut remaining,
        MAX_RECORDING_LINE_BYTES,
    )? {
        if !line.ends_with('\n') {
            return Err("Incomplete recording line".into());
        }
        last = Event::parse(&line, last)?.elapsed_ms;
    }
    let decoded = MAX_RECORDING_BYTES - remaining;
    if decoded == 0
        || raw
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() > decoded)
    {
        return Err("Missing recording data".into());
    }
    Ok(())
}

#[cfg(test)]
fn load(path: &Path, modified: SystemTime) -> Result<Vec<Arc<Run>>> {
    load_file(path, modified, &mut None, &mut None, false)
}
enum Notice {
    ProfileOnly,
    Recording(String),
}

fn load_file(
    path: &Path,
    modified: SystemTime,
    warning: &mut Option<Notice>,
    resume: &mut Option<Box<Tail>>,
    track: bool,
) -> Result<Vec<Arc<Run>>> {
    let name = path.file_name().unwrap().to_string_lossy();
    let saved = name.ends_with(".ob");
    let id = if saved {
        path.parent()
            .unwrap()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    } else {
        name.trim_end_matches(".zst")
            .trim_end_matches(".jsonl")
            .to_string()
    };
    let base = |offset| Run {
        challenges: Default::default(),
        id: id.clone(),
        parts: vec![id.clone()],
        file: path.to_owned(),
        when: DateTime::from(modified),
        offset,
        timing: Timing::Recorded,
        wall_ms: 0,
        result: "Recorded".into(),
        frames: vec![],
        marks: vec![],
        save: None,
    };
    if saved {
        let mut run = base(0);
        let Some(row) = vault::describe(path)? else {
            *warning = Some(Notice::ProfileOnly);
            return Ok(Vec::new());
        };
        run.result = if id.starts_with("undo-") {
            "Recovery"
        } else {
            "Saved"
        }
        .into();
        run.save = Some(blake3::hash(&std::fs::read(path)?).to_hex().to_string());
        run.frames.push(snapshot(row, 0, &mut Default::default()));
        return Ok(vec![Arc::new(run)]);
    }
    let live = name.ends_with(".jsonl");
    let mut input = library::reader(path)?;
    let mut hash = blake3::Hasher::new();
    let mut state = Progress::default();
    let mut remaining = MAX_RECORDING_BYTES;
    // A remote cache refresh replaces the file. Verify the previously parsed
    // bytes before reusing player identity, roll evidence or the game clock.
    if let Some(old) = resume.take() {
        let read = std::io::copy(&mut input.by_ref().take(old.bytes), &mut hash)?;
        if read == old.bytes && hash.finalize() == old.hash {
            remaining -= read;
            state = old.state;
        } else {
            hash.reset();
            input = library::reader(path)?;
        }
    }
    let track = track && live;
    let mut line = String::new();
    let mut complete = true;
    while read_recording_line(
        &mut input,
        &mut line,
        &mut remaining,
        MAX_RECORDING_LINE_BYTES,
    )? {
        complete = line.ends_with('\n');
        if track {
            hash.update(line.as_bytes());
        }
        state.number += 1;
        match Event::parse(&line, state.end) {
            Ok(ev) => state.ingest(ev, &base),
            Err(err)
                if live
                    && !complete
                    && err
                        .downcast_ref::<serde_json::Error>()
                        .is_some_and(|e| e.is_eof()) =>
            {
                break;
            }
            Err(e) => {
                warning.get_or_insert_with(|| {
                    Notice::Recording(format!("line {}: {e}", state.number))
                });
            }
        }
    }
    if !live && state.number == 0 {
        *warning = Some(Notice::Recording("Empty recording".into()));
    }
    if track && complete && warning.is_none() && state.current.is_some() && state.runs.is_empty() {
        let result = state.preview(modified);
        *resume = Some(Box::new(Tail {
            bytes: MAX_RECORDING_BYTES - remaining,
            hash: hash.finalize(),
            state,
        }));
        Ok(result)
    } else {
        Ok(state.finish(modified, true))
    }
}

struct Tail {
    bytes: u64,
    hash: blake3::Hash,
    state: Progress,
}

#[derive(Default)]
struct Progress {
    runs: Vec<Run>,
    current: Option<Run>,
    player: heroes::Player,
    legacy: legacy::Session,
    roll: crate::choices::RecordedRoll,
    timer: timing::Clock,
    fight: timing::BossSpan,
    recovery: recovery::Build,
    last_boss: Option<(u64, Option<u64>)>,
    finale: combat::RecordedFinish,
    end: u64,
    number: u64,
}

impl Progress {
    fn ingest(&mut self, ev: Event, base: &impl Fn(u64) -> Run) {
        self.end = ev.elapsed_ms;
        let Snapshot::Fresh(mut row) = ev.snapshot else {
            self.fight = Default::default();
            self.finale.gap();
            self.recovery.interactions = Default::default();
            self.player.gap(&ev.snapshot);
            if matches!(ev.snapshot, Snapshot::Inactive) {
                self.roll = Default::default();
                self.legacy.inactive = true;
            }
            if let Some(run) = &mut self.current
                && let Some(last) = run.frames.last()
                && !last.gap
            {
                run.observe(Frame {
                    ms: self.end - run.offset,
                    party: last.party.clone(),
                    page: None,
                    gap: true,
                    offers: String::new(),
                    advice: String::new(),
                });
            }
            return;
        };
        self.player.observe(&mut row);
        self.roll.observe(&mut row);
        if let Some(serial) = library::continuity::boss(&row) {
            let chapter = num(&row, "chapter");
            if self.last_boss.is_none_or(|(seen, _)| seen != serial) {
                self.last_boss = Some((serial, chapter));
            }
            if self.last_boss == Some((serial, chapter)) {
                row.insert("chapter_boss".into(), true.into());
            }
        }
        let status = text(&row, "buddy_status");
        if !status.is_empty() {
            if let Some(mut run) = self.current.take() {
                // Stop at the last gameplay sample, before the loading screen.
                run.trim_tail_gap();
                if matches!(status, "victory" | "defeat") && row.contains_key("final_run") {
                    let (last_frame, previous) = run.frames.split_last_mut().unwrap();
                    if let Some(prev) = previous.last() {
                        party::ending_identity(last_frame, prev, &row);
                    }
                    let players = &mut last_frame.party;
                    party::finish(players, &row);
                    let last = &mut Arc::make_mut(players)[0];
                    // A late hit invalidates the engine total, not the verified chapter baseline.
                    let totals = combat::damage_totals(last);
                    let baseline = totals.saved.filter(|_| totals.verified.is_some()).cloned();
                    combat::apply_final(last, &row);
                    if !last.contains_key("damage")
                        && let Some(saved) = baseline
                    {
                        last.entry("saved_damage").or_insert(Value::Object(saved));
                    }
                }
                if status == "ready"
                    && let Some(hash) = row.get("recording_save")
                {
                    Arc::make_mut(&mut run.frames.last_mut().unwrap().party)[0]
                        .insert("recording_save".into(), hash.clone());
                }
                let chapter = num(run.last(), "chapter");
                run.result = match status {
                    "ready" if row.contains_key("recording_save") => "Recorded",
                    "ready" if text(&row, "run_outcome") == "defeat" => "Defeat",
                    "ready" if text(&row, "run_outcome") == "finished" => "Finished",
                    "ready"
                        if matches!(chapter, Some(2 | 3))
                            && text(&row, "run_outcome") == "victory" =>
                    {
                        "Victory"
                    }
                    "ready" if self.finale.recovered_defeat(&row) => "Defeat",
                    // Earlier Bridge builds lost the win when the game clock froze.
                    "ready" if self.finale.recovered_victory(&row) => "Victory",
                    // Legacy recordings predate difficulty telemetry. Avalon can lead to the epilogue.
                    "ready"
                        if chapter == Some(2)
                            && !run.last().contains_key("game_difficulty")
                            && run.last().get("chapter_boss") == Some(&true.into()) =>
                    {
                        "Victory"
                    }
                    "victory" => "Victory",
                    "defeat" => "Defeat",
                    "finished" => "Finished",
                    _ => "Recorded",
                }
                .into();
                run.mark(run.end(), Kind::Result, run.result.clone());
                std::mem::take(&mut self.legacy).finish(&mut run);
                std::mem::take(&mut self.timer).finish(&mut run);
                run.wall_ms = self.end - run.offset;
                self.runs.push(run);
            }
            return;
        }
        if !row.contains_key("level") && !row.contains_key("hp") {
            return;
        }
        if self
            .current
            .as_ref()
            .is_some_and(|r| library::restarted(r.last(), &row) || self.legacy.restarted(&row))
        {
            let mut run = self.current.take().unwrap();
            run.trim_tail_gap();
            self.last_boss = None;
            std::mem::take(&mut self.legacy).finish(&mut run);
            std::mem::take(&mut self.timer).finish(&mut run);
            self.runs.push(run);
        }
        let run = self.current.get_or_insert_with(|| {
            self.fight = Default::default();
            self.recovery = Default::default();
            self.finale = Default::default();
            base(self.end)
        });
        self.finale.observe(&row);
        self.legacy.observe(&row);
        self.timer.record(self.end - run.offset, &row);
        if !row.contains_key("item_stacks") {
            self.player.reconcile(&mut row);
        } else if hero(&row) == "Sun Wukong"
            || (text(&row, "grant_history") == "resumed"
                && row.get("chapter") == row.get("resume_chapter"))
        {
            // Validate future carry-over independently of recorded stacks.
            let mut checked = row.clone();
            self.player.reconcile(&mut checked);
            if text(&checked, "inventory_status") == "owner_unavailable" {
                row = checked;
            }
        }
        let duration = self.fight.observe(&row);
        let mut frame = snapshot(row, self.end - run.offset, &mut self.recovery);
        if let Some(duration) = duration {
            Arc::make_mut(&mut frame.party)[0].insert("review_boss_ms".into(), duration.into());
        }
        run.observe(frame);
    }
    // Finalization remaps timestamps and can infer legacy identity. Keep
    // the live accumulator in wall-clock time until the next sample.
    fn preview(&self, modified: SystemTime) -> Vec<Arc<Run>> {
        Self {
            current: self.current.clone(),
            legacy: self.legacy.clone(),
            timer: self.timer.clone(),
            end: self.end,
            ..Self::default()
        }
        .finish(modified, false)
    }
    fn finish(self, modified: SystemTime, compact: bool) -> Vec<Arc<Run>> {
        let Self {
            current,
            legacy,
            timer,
            end,
            mut runs,
            ..
        } = self;
        if let Some(mut run) = current {
            legacy.finish(&mut run);
            timer.finish(&mut run);
            runs.push(run);
        }
        let start = modified
            .checked_sub(std::time::Duration::from_millis(end))
            .unwrap_or(modified);
        runs.into_iter()
            .map(|mut run| {
                run.when = start
                    .checked_add(std::time::Duration::from_millis(run.offset))
                    .unwrap_or(modified)
                    .into();
                if compact {
                    run.compact();
                }
                Arc::new(run)
            })
            .collect()
    }
}

type FileStamp = (SystemTime, u64);
type Loaded = std::result::Result<Vec<Arc<Run>>, String>;
type Cached = (FileStamp, [Option<FileStamp>; 2], Loaded, Option<Notice>);

struct Pending {
    path: PathBuf,
    stamp: FileStamp,
    deps: [Option<FileStamp>; 2],
    records: Loaded,
    warning: Option<Notice>,
    resume: Option<Box<Tail>>,
    track: bool,
}

fn read_changes(files: &mut [Pending]) {
    let read = |file: &mut Pending| {
        file.records = load_file(
            &file.path,
            file.stamp.0,
            &mut file.warning,
            &mut file.resume,
            file.track,
        )
        .map_err(|error| error.to_string());
    };
    if files.len() < 2 {
        files.iter_mut().for_each(read);
        return;
    }
    // Leave capacity for the game. A single growing recording needs no extra thread.
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get().saturating_sub(1).clamp(1, 3))
        .min(files.len());
    let mut queue: Vec<_> = files.iter_mut().collect();
    queue.sort_unstable_by_key(|file| file.stamp.1);
    let queue = std::sync::Mutex::new(queue);
    std::thread::scope(|scope| {
        let drain = || loop {
            let Some(file) = queue.lock().unwrap().pop() else {
                break;
            };
            read(file);
        };
        for _ in 1..workers {
            // The scanner drains any remaining work if a thread cannot start.
            if std::thread::Builder::new()
                .spawn_scoped(scope, drain)
                .is_err()
            {
                break;
            }
        }
        drain();
    });
}

fn dependencies(path: &Path) -> [Option<FileStamp>; 2] {
    let stamp = |p: PathBuf| {
        let m = p.metadata().ok()?;
        Some((m.modified().ok()?, m.len()))
    };
    if path.extension().is_some_and(|ext| ext == "ob") {
        [
            vault::companion(path).ok().and_then(stamp),
            stamp(path.with_file_name("summary.json")),
        ]
    } else {
        [timing::pause_path(path).and_then(stamp), None]
    }
}
#[derive(Default)]
pub struct Index {
    files: HashMap<PathBuf, Cached>,
    tails: HashMap<PathBuf, Box<Tail>>,
    grouped: Option<Vec<Arc<Run>>>,
    aliases: chapters::devices::Aliases,
    all_devices: bool,
}
impl Index {
    pub fn new(all_devices: bool) -> Self {
        Self {
            all_devices,
            ..Default::default()
        }
    }

    pub fn verified(&self, path: &Path) -> bool {
        self.files
            .get(path)
            .is_some_and(|(stamp, _, data, warning)| {
                warning.is_none()
                    && data.as_ref().is_ok_and(|runs| !runs.is_empty())
                    && path
                        .metadata()
                        .is_ok_and(|m| m.len() == stamp.1 && m.modified().ok() == Some(stamp.0))
            })
    }

    pub fn warning(&self) -> Option<String> {
        let mut errors = Vec::new();
        let mut profiles = Vec::new();
        for (path, (_, _, result, notice)) in &self.files {
            match (result, notice) {
                (Err(reason), _) | (_, Some(Notice::Recording(reason))) => {
                    errors.push(format!("{} — {reason}", path.display()));
                }
                (_, Some(Notice::ProfileOnly)) => profiles.push(path.display().to_string()),
                _ => {}
            }
        }
        let mut sections = Vec::new();
        for (heading, mut entries) in [
            ("Files Buddy could not fully read", errors),
            ("Skipped profiles without a playable chapter", profiles),
        ] {
            if entries.is_empty() {
                continue;
            }
            entries.sort_unstable();
            let count = entries.len();
            entries.truncate(3);
            if count > entries.len() {
                entries.push(format!("… and {} more", count - entries.len()));
            }
            sections.push(format!("{heading} ({count})\n{}", entries.join("\n")));
        }
        (!sections.is_empty()).then(|| sections.join("\n\n"))
    }

    pub fn scan(&mut self, root: &Path) -> Result<Vec<Arc<Run>>> {
        let mut paths = super::source::review_files(root, self.all_devices)?;
        if self.all_devices {
            self.aliases.prune(&mut paths);
        }
        let count = self.files.len();
        let present: std::collections::HashSet<_> = paths.iter().collect();
        self.files.retain(|p, _| present.contains(p));
        self.tails.retain(|p, _| present.contains(p));
        if self.files.len() != count {
            self.grouped = None;
        }
        let mut pending = Vec::new();
        for p in paths {
            let Ok(m) = p.metadata() else { continue };
            let Ok(time) = m.modified() else { continue };
            let stamp = (time, m.len());
            let deps = dependencies(&p);
            if self
                .files
                .get(&p)
                .is_some_and(|v| v.0 == stamp && v.1 == deps)
            {
                continue;
            }
            self.grouped = None;
            let resume = self.tails.remove(&p).filter(|old| {
                stamp.1 > old.bytes && self.files.get(&p).is_some_and(|prev| prev.1 == deps)
            });
            pending.push(Pending {
                resume,
                path: p,
                stamp,
                deps,
                records: Ok(Vec::new()),
                track: false,
                warning: None,
            });
        }
        // Keep parser state only for the newest live stream per device.
        let mut latest = HashMap::new();
        for (i, file) in pending.iter().enumerate() {
            if file.path.extension().is_some_and(|s| s == "jsonl")
                && file.stamp.0.elapsed().is_ok_and(|d| d.as_secs() < 3600)
            {
                let key = file.path.parent().map(Path::to_path_buf);
                let choice = latest.entry(key).or_insert(i);
                if file.stamp.0 > pending[*choice].stamp.0 {
                    *choice = i;
                }
            }
        }
        for (dir, index) in latest {
            self.tails.retain(|p, _| p.parent() != dir.as_deref());
            pending[index].track = true;
        }
        read_changes(&mut pending);
        for Pending {
            path: p,
            stamp,
            deps,
            mut records,
            warning,
            resume,
            ..
        } in pending
        {
            if self.all_devices
                && let Ok(records) = &mut records
            {
                // Hosts can use the same filename for unrelated sessions.
                // Keep the logical IDs used by existing All Devices favorites.
                let folder = p.strip_prefix(root)?.parent().unwrap();
                let folder = if let Ok(local) = folder.strip_prefix("library") {
                    local.to_owned()
                } else {
                    PathBuf::from("remote").join(folder.strip_prefix("devices")?)
                };
                let folder = folder.display();
                #[cfg(windows)]
                let folder = folder.to_string().replace('\\', "/");
                for run in records {
                    let run = Arc::make_mut(run);
                    run.id = format!("{folder}/{}", run.id);
                    run.parts[0].clone_from(&run.id);
                }
            }
            if let Some(tail) = resume {
                self.tails.insert(p.clone(), tail);
            }
            self.files.insert(p, (stamp, deps, records, warning));
        }
        if let Some(list) = &self.grouped {
            return Ok(list.clone());
        }
        let list = self
            .files
            .iter()
            .filter_map(|(path, v)| {
                let runs = v.2.as_ref().ok()?;
                if path.extension().is_some_and(|s| s == "jsonl")
                    && self.verified(&path.with_extension("jsonl.zst"))
                {
                    return None;
                }
                if path.extension().is_some_and(|s| s == "zst")
                    && v.3.is_some()
                    && self.verified(&path.with_extension(""))
                {
                    return None;
                }
                Some(runs)
            })
            .flat_map(|runs| runs.iter().cloned())
            .collect::<Vec<_>>();
        let list = if self.all_devices {
            chapters::devices::group(list)
        } else {
            chapters::group(list)
        };
        self.grouped = Some(list.clone());
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scarlet_primary_bleed_uses_evisceration_art_in_recorded_builds() {
        let row = json!({"hero_name":"Scarlet","held_talents":"Skill Controller Primary Bleed",
            "talent_tiers":"Skill Controller Primary Bleed=0"});
        let build = talents(row.as_object().unwrap());
        assert_eq!(build[0].0, "Evisceration");
        assert!(crate::hud::icons::catalog().contains_key(&format!("Scarlet/{}", build[0].0)));
    }

    #[test]
    fn recording_line_reads_are_bounded_before_allocation() {
        let mut input = std::io::Cursor::new(b"1234567890\n");
        let mut line = String::new();
        let mut remaining = 20;
        assert!(read_recording_line(&mut input, &mut line, &mut remaining, 4).is_err());
        assert_eq!(input.position(), 5);
    }

    #[test]
    fn recording_budget_counts_line_endings_and_allows_exact_eof() {
        let mut line = String::new();
        for bytes in [b"ab\r\ncd".as_slice(), b"ab\r\ncd\n"] {
            let mut input = std::io::Cursor::new(bytes);
            let mut remaining = 6;
            assert!(read_recording_line(&mut input, &mut line, &mut remaining, 6).unwrap());
            assert_eq!(remaining, 2);
            let next = read_recording_line(&mut input, &mut line, &mut remaining, 6);
            if bytes.len() == 6 {
                assert!(next.unwrap());
                assert_eq!(line, "cd");
                assert!(!read_recording_line(&mut input, &mut line, &mut remaining, 6).unwrap());
            } else {
                assert!(next.is_err());
            }
        }
    }
    #[test]
    fn history_drops_outdated_advice_after_spending_a_star() {
        let open = json!({"selection_kind":"item_or_reward","selection_serial":4,
            "selection_screen":"SelectionMenu","item_menu":1,"stock_sources":"owner_resource|owner_resource",
            "stock_probe":"Damage_Attack|Damage_Power","rerolls":3});
        let mut stale = open.clone();
        stale["rerolls"] = json!(2);
        let mut fresh = stale.clone();
        fresh["stock_probe"] = json!("Damage_Special|Damage_Power");
        let run = timed(&[(0, open), (1000, stale), (2000, fresh)]);
        assert!(run.frames[0].offers.contains("Ace of Spades"));
        assert!(!run.frames[0].advice.is_empty());
        assert!(run.frames[1].offers.is_empty() && run.frames[1].advice.is_empty());
        assert!(run.frames[2].offers.contains("Jack of Diamonds"));
        assert!(!run.frames[2].advice.is_empty());
    }

    fn timed(samples: &[(u64, Value)]) -> Arc<Run> {
        let tmp = library::tests::Temp::new();
        let body = samples
            .iter()
            .map(|(ms, extra)| {
                let mut data = json!({"level":1,"chapter":0});
                data.as_object_mut()
                    .unwrap()
                    .extend(extra.as_object().unwrap().clone());
                json!({"version":1,"elapsed_ms":ms,"snapshot":{"status":"fresh","data":data}})
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(tmp.recordings().join("clock.jsonl"), body).unwrap();
        Index::default().scan(&tmp.0).unwrap().remove(0)
    }

    #[test]
    fn sandman_direct_upgrades_replace_tier_marks_without_double_charging_dreams() {
        let sample = |shards, heal, chill, sold| {
            json!({
                "hero_count":1,"game_session_size":1,"hero_name":"Melusine","hp":319,
                "bridge_provider":"native","shop":1,"selection_kind":"shop","selection_screen":"SandmanMenu",
                "selection_serial":48,"shop_slots_status":"sampled","shop_slots_matched":6,
                "reduce_sandman_dream_shard_prices":1,"shards":shards,
                "shop_slots":format!("Power_Up_Sandman_Minor_Strength=0|Power_Up_Sandman_Minor_Heal=0|Power_Up_Sandman_Medium_Upgrade_2_Talent={sold}|Power_Up_Sandman_Medium_Duplicate_Rare_Object=1|Reduce_Dash_CD=0|Power_Up_Sandman_Major_Upgrade_Talent_To_Legendary=1"),
                "held_talents":"Skill Controller Passive Heal In Combat|Skill Controller Power Chill",
                "talent_tiers":format!("Skill Controller Passive Heal In Combat={heal}|Skill Controller Power Chill={chill}")
            })
        };
        let run = timed(&[
            (0, sample(1117, 0, 1, 0)),
            (100, sample(1060, 1, 1, 0)),
            (200, sample(963, 2, 1, 0)),
            (300, sample(963, 2, 1, 0)),
            (400, sample(801, 3, 2, 1)),
        ]);
        let labels: Vec<_> = run
            .marks
            .iter()
            .filter(|m| matches!(m.kind, Kind::Talent | Kind::Item))
            .map(|m| m.label.as_str())
            .collect();
        assert_eq!(
            labels,
            [
                "Sandman · Soothing Presence · Rare · 57 shards",
                "Sandman · Soothing Presence · Epic · 97 shards",
                "Soothing Presence · Legendary",
                "Freezing Splash · Epic",
                "Sandman · Sand of Knowledge · 162 shards",
            ]
        );
    }

    #[test]
    fn party_exit_requires_a_confirmed_wipe() {
        let row = json!({"hero_name":"Scarlet","chapter":0,"level":3,"combat_run":1,"bridge_provider":"native","game_build":"verified",
            "local_confirmed":true,"hero_count":2,"game_session_size":2,"hp":0,"revives":0,"victory_sequence":0,"defeat_sequence":1,
            "party_rows":[{},{"observed_health":true,"slot":1,"hero_name":"Beowulf","hp":0}]});
        let end = |r| {
            timed(&[(0, r), (251, json!({"buddy_status":"ready"}))])
                .result
                .clone()
        };
        assert_eq!(end(row.clone()), "Defeat");
        let mut alive = row;
        alive["party_rows"][1]["hp"] = json!(160);
        assert_eq!(end(alive), "Recorded");
    }

    #[test]
    fn recover_only_a_verified_solo_adventure_boss_exit() {
        let start = json!({"hero_name":"Melusine","bridge_provider":"native","chapter":2,
            "hero_count":1,"game_session_size":1,"game_difficulty":0,"hp":1596,"paused":0,
            "is_in_boss_fighting":1,"play_ms":1062400,"xp":27630,"damage":578342.5,"defeat_sequence":0});
        let mut hit = start.clone();
        hit["play_ms"] = json!(1062534);
        hit["xp"] = json!(45254);
        hit["damage"] = json!(579139.125);
        hit["is_in_boss_fighting"] = json!(0);
        let ready = json!({"buddy_status":"ready"});
        let result = |first: Value, last: Value, marker: Value| {
            let mut frozen = last.clone();
            frozen["crit_chance"] = json!(0.28);
            timed(&[(0, first), (251, last), (501, frozen), (12017, marker)])
                .result
                .clone()
        };
        assert_eq!(result(start.clone(), hit.clone(), ready.clone()), "Victory");
        assert_eq!(
            result(
                start.clone(),
                hit.clone(),
                json!({"buddy_status":"ready","recording_save":"save"})
            ),
            "Recorded"
        );
        for (key, value) in [
            ("game_session_size", 2),
            ("game_difficulty", 1),
            ("is_in_boss_fighting", 0),
            ("xp", 45254),
        ] {
            let mut first = start.clone();
            first[key] = json!(value);
            assert_ne!(
                result(first, hit.clone(), ready.clone()),
                "Victory",
                "{key}"
            );
        }
    }

    #[test]
    fn terminal_hit_updates_only_the_last_frame_and_preserves_verified_resume_damage() {
        let frame = json!({"combat_run":4, "dealt_attack":40, "enemy_damage_attack":40,
            "damage":140, "grant_history":"resumed","checkpoint_damage":{"total":100,"power":100}});
        let result = json!({"buddy_status":"victory","final_run":4,
            "final_dealt_attack":60,"final_damage_attack":60});
        let run = timed(&[
            (0, frame.clone()),
            (500, frame),
            (900, result.clone()),
            (1000, result),
        ]);
        assert_eq!(run.frames.len(), 2);
        assert_eq!(run.frames[0].party[0]["enemy_damage_attack"], 40);
        assert_eq!(run.last()["enemy_damage_attack"], 60);
        assert_eq!(run.last()["saved_damage"]["power"], 100);
        assert!(!run.last().contains_key("damage"));
        assert_eq!(
            run.marks.iter().filter(|m| m.kind == Kind::Result).count(),
            1
        );
    }

    #[test]
    fn unpaired_stale_or_mismatched_results_keep_the_last_sample() {
        let frame = json!({"combat_run":4,"dealt_attack":40,"enemy_damage_attack":40,"damage":40});
        for result in [
            json!({"buddy_status":"defeat","final_run":4,"final_damage_attack":60}),
            json!({"buddy_status":"defeat","final_run":5,"final_dealt_attack":60,"final_damage_attack":60}),
            json!({"buddy_status":"defeat","final_run":4,"final_dealt_attack":30,"final_damage_attack":30}),
            json!({"buddy_status":"defeat","final_run":4,"final_dealt_attack":60,"final_damage_attack":80}),
            json!({"buddy_status":"ready","final_run":4,"final_dealt_attack":60,"final_damage_attack":60}),
        ] {
            let run = timed(&[(0, frame.clone()), (500, result)]);
            assert_eq!(run.last()["enemy_damage_attack"], 40);
            assert_eq!(run.last()["damage"], 40);
        }
    }

    #[test]
    fn melodies_survive_review_without_duplicate_or_pending_marks() {
        let run = timed(&[
            (0, json!({"pending_melody":"Turtle_Melody"})),
            (
                500,
                json!({"completed_melodies":"Turtle_Melody|Tortoise_Melody"}),
            ),
            (750, json!({"hp":55})),
            (
                1000,
                json!({"chapter":1,"completed_melodies":"Tortoise_Melody|Long_John_Silver_Melody|Unknown_Melody"}),
            ),
        ]);
        assert_eq!(
            run.marks
                .iter()
                .filter(|m| m.label.starts_with("Melody ·"))
                .map(|m| (m.ms, m.label.as_str()))
                .collect::<Vec<_>>(),
            [
                (500, "Melody · Tortoise"),
                (1000, "Melody · Long John Silver")
            ]
        );
        assert!(crate::melodies::Melody::LongJohnSilver.completed(run.last()));
    }

    #[test]
    fn unchanged_players_share_storage_without_collapsing_frames() {
        let run = timed(&[
            (0, json!({"hp":55})),
            (500, json!({"hp":55})),
            (1000, json!({"hp":45})),
        ]);
        assert_eq!(run.frames.len(), 3);
        let first = &run.frames[0].party;
        assert!(Arc::ptr_eq(first, &run.frames[1].party));
        assert_eq!(run.frames[1].ms, 500);
        assert_eq!(first[0]["hp"], 55);
        assert_eq!(run.last()["hp"], 45);
    }

    #[test]
    fn combat_stats_follow_the_selected_frame_and_player() {
        let run = timed(&[
            (
                0,
                json!({"attack_power":0.0,"crit_chance":0.0,"crit_damage":0.0}),
            ),
            (
                1000,
                json!({"attack_power":2.15,"crit_chance":0.26,"crit_damage":0.35,
                "party_rows":[{},{"attack_power":0.5,"crit_chance":0.1}]}),
            ),
            (2000, json!({"attack_power":2.15})),
        ]);
        assert_eq!(run.at(500).party[0]["attack_power"], 0.);
        let frame = run.at(1000);
        assert_eq!(frame.party[0]["attack_power"], 2.15);
        assert_eq!(frame.party[0]["crit_chance"], 0.26);
        assert_eq!(frame.party[0]["crit_damage"], 0.35);
        assert_eq!(frame.party[1]["crit_chance"], 0.1);
        assert!(!run.last().contains_key("crit_chance"));
    }

    #[test]
    fn replay_uses_recorded_inventory_to_witness_a_reload_without_repeating_pickups() {
        let saved = json!({"hero_name":"Geppetto","combat_run":2,"chapter":1,"level":7,
            "hero_count":1,"game_session_size":1,"grant_history":"resumed","grant_observer":true,
            "checkpoint_items":{"Damage_Attack":1},"resume_chapter":1,"resume_level":5,
            "resume_shards":80,"grant_unresolved":0,"grant_totals":"Damage_Attack=1",
            "item_registrations":1,"item_registrations_flagged":1,"item_registrations_unknown":0,
            "inventory_status":"reconciled","item_stacks":{"Damage_Attack":2}});
        let mut next = saved.clone();
        next.as_object_mut().unwrap().remove("item_stacks");
        next["inventory_status"] = "registration_mismatch".into();
        next["chapter"] = 2.into();
        next["item_registrations"] = 3.into();
        next["item_registrations_flagged"] = 3.into();
        next["inventory_probe_status"] = "sampled".into();
        next["inventory_probe"] = "Damage_Attack=2".into();
        let run = timed(&[(0, saved), (1000, next)]);
        assert_eq!(run.last()["item_stacks"]["Damage_Attack"], 2);
        assert!(run.marks.iter().all(|m| m.ms == 0 || m.kind != Kind::Item));
    }

    #[test]
    fn opening_inventory_bridges_missed_grants_without_creating_pickups() {
        let opening = json!({"hero_name":"Sun Wukong","hero_count":1,"game_session_size":1,"hp":70,"level":9,
            "game_build":"verified","combat_run":2,"chapter":2,"resume_chapter":1,"play_ms":0,
            "grant_history":"resumed","grant_observer":true,"grant_unresolved":0,"grant_calls":1,
            "grant_totals":"Damage_Attack=1","item_registrations":6,"item_registrations_flagged":6,
            "item_registrations_unknown":0,"inventory_probe_status":"pending"});
        let mut sampled = opening.clone();
        sampled["inventory_probe_status"] = json!("sampled");
        sampled["inventory_probe"] = json!("Damage_Attack=3|Damage_Power=2");
        let mut pickup = sampled.clone();
        pickup["play_ms"] = json!(1000);
        pickup["choice_1_event"] = json!("object_selected");
        pickup["choice_1_serial"] = json!(12);
        pickup["choice_1_object_name"] = json!("Damage_Attack");
        let run = timed(&[(0, opening.clone()), (500, sampled.clone()), (1500, pickup)]);
        assert_eq!(stacks(run.last())["Damage_Attack"], 4);
        assert_eq!(stacks(run.last())["Damage_Power"], 2);
        assert!(!run.last().contains_key("item_stacks"));
        assert_eq!(run.marks.iter().filter(|m| m.kind == Kind::Item).count(), 1);
        for (k, v) in [
            ("inventory_probe", json!("Damage_Attack=1|Damage_Power=3")),
            ("inventory_probe", json!("Damage_Special=2|Damage_Power=3")),
            ("inventory_probe", json!("Damage_Attack=?|Damage_Power=3")),
            ("item_registrations_unknown", json!(1)),
            ("play_ms", json!(500)),
            ("hero_count", json!(2)),
            ("game_session_size", json!(2)),
        ] {
            let mut bad = sampled.clone();
            bad[k] = v;
            let run = timed(&[(0, opening.clone()), (500, bad)]);
            assert!(!stacks(run.last()).contains_key("Damage_Power"), "{k}");
        }
    }

    #[test]
    fn lost_solo_binding_retains_verified_build_and_counts_each_confirmation_once() {
        let good = json!({"hero_name":"Pied Piper","hero_count":1,"game_session_size":1,
            "combat_run":1,"hp":70,"level":7,"held_talents":"Skill Controller Attack Move Speed",
            "inventory_status":"reconciled","item_stacks":{"Damage_Attack":2},
            "choice_1_serial":5,"choice_1_event":"object_selected","choice_1_object_name":"Damage_Attack"});
        let lost = json!({"hero_count":1,"game_session_size":1,"combat_run":1,"level":8,
            "held_talents":"","shards":0.001,"rerolls":0,
            "choice_1_serial":5,"choice_1_event":"object_selected","choice_1_object_name":"Damage_Attack",
            "choice_2_serial":6,"choice_2_event":"skill_selected","choice_2_skill_name":"SkillControllerBasicBigShots","choice_2_skill_rarity":"Rare",
            "choice_3_serial":7,"choice_3_event":"object_selected","choice_3_object_name":"Damage_Attack",
            "choice_4_serial":8,"choice_4_event":"sandman_buy","choice_4_article_name":"Damage_Power"});
        let run = timed(&[(0, good), (1000, lost.clone()), (2000, lost)]);
        let row = run.last();
        assert_eq!(hero(row), "Pied Piper");
        assert_eq!(row["level"], 8);
        assert!(
            !row.contains_key("rerolls") && !row.contains_key("shards") && !row.contains_key("hp")
        );
        assert_eq!(talents(row)[1], ("Low Notes".into(), "Rare".into()));
        assert_eq!(stacks(row)["Damage_Attack"], 3);
        assert_eq!(stacks(row)["Damage_Power"], 1);
        assert_eq!(stacks(&run.frames[0].party[0])["Damage_Attack"], 2);
    }

    #[test]
    fn keyed_chest_needs_matching_menu_pick_and_cost_and_counts_grants_once() {
        let open = json!({"hero_count":1,"game_session_size":1,"hero_name":"Pied Piper","hp":70,
            "selection_screen":"SelectionMenu","selection_kind":"item_or_reward","item_menu":1,
            "selection_flow":"chest","selection_serial":4,"roll_cost_probe":2,"keyed_chest_inferred":true,
            "stock_probe":"Damage_Attack|Reduce_Dash_CD|Reduce_Primary_CD","stock_probe_status":"sampled",
            "stock_sources":"owner_resource|owner_resource|owner_resource"});
        let picked = json!({"hero_count":1,"game_session_size":1,"hero_name":"Pied Piper","hp":70,
            "choice_1_event":"object_selected","choice_1_serial":5,"choice_1_screen_serial":4,
            "choice_1_object_name":"Damage_Attack",
            "choice_2_event":"open_chest","choice_2_serial":6,"choice_2_screen_serial":4,
            "choice_2_locked":0});
        let mut grant = picked.clone();
        grant.as_object_mut().unwrap().extend(
            json!({"grant_1_serial":7,
                "grant_1_resource":"Damage_Attack","grant_1_screen_serial":4,"grant_1_count":2
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        let run = timed(&[(0, open.clone()), (100, picked.clone()), (200, grant)]);
        assert!(stacks(&run.frames[0].party[0]).is_empty());
        assert_eq!(stacks(&run.frames[1].party[0])["Damage_Attack"], 2);
        assert_eq!(stacks(run.last())["Damage_Attack"], 2);
        for (k, v) in [
            ("selection_serial", json!(3)),
            ("keyed_chest_inferred", json!(false)),
            ("roll_cost_probe", json!(1)),
            ("stock_probe_status", json!("awaiting_reroll")),
            (
                "stock_probe",
                json!("Damage_Power|Reduce_Dash_CD|Reduce_Primary_CD"),
            ),
        ] {
            let mut other = open.clone();
            other[k] = v;
            let run = timed(&[(0, other), (100, picked.clone())]);
            assert_eq!(stacks(run.last())["Damage_Attack"], 1, "{k}");
        }
        let mut other = picked;
        other["choice_2_screen_serial"] = json!(3);
        let run = timed(&[(0, open), (100, other)]);
        assert_eq!(stacks(run.last())["Damage_Attack"], 1);
    }

    #[test]
    fn solo_picks_survive_chapter_scans_without_duplicate_grants() {
        let owner = json!({"hero_name":"Pied Piper","combat_run":4,"hero_count":1,
            "game_session_size":1,"hp":70,"level":7,"inventory_status":"unresolved"});
        let mut pick = owner.clone();
        pick.as_object_mut().unwrap().extend(json!({
            "choice_1_event":"object_selected","choice_1_serial":5,"choice_1_screen_serial":4,
            "choice_1_object_name":"Damage_Attack",
            "choice_2_event":"object_proposed","choice_2_serial":6,"choice_2_object_name":"Damage_Power",
            "choice_3_event":"sandman_buy","choice_3_serial":7,
            "choice_3_article_name":"Power_Up_Sandman_Minor_Reroll",
            "choice_4_event":"sandman_buy","choice_4_serial":8,"choice_4_screen_serial":7,
            "choice_4_article_name":"Reduce_Secondary_CD"
        }).as_object().unwrap().clone());
        let mut later = pick.clone();
        later.as_object_mut().unwrap().extend(json!({
            "grant_totals":"Damage_Attack=1|Reduce_Secondary_CD=2",
            "grant_1_serial":10,"grant_1_screen_serial":4,"grant_1_resource":"Damage_Attack","grant_1_count":1,
            "grant_2_serial":11,"grant_2_screen_serial":7,"grant_2_resource":"Reduce_Secondary_CD","grant_2_count":1,
            "grant_3_serial":12,"grant_3_screen_serial":7,"grant_3_resource":"Reduce_Secondary_CD","grant_3_count":1,
            "grant_4_serial":13,"grant_4_screen_serial":9,"grant_4_resource":"Damage_Attack","grant_4_count":1
        }).as_object().unwrap().clone());
        let mut confirmed = later.clone();
        confirmed.as_object_mut().unwrap().extend(json!({
            "choice_5_serial":10,"choice_5_event":"object_selected","choice_5_object_name":"Damage_Attack","choice_5_screen_serial":9,
            "choice_6_serial":12,"choice_6_event":"object_selected","choice_6_object_name":"Damage_Attack","choice_6_screen_serial":11
        }).as_object().unwrap().clone());
        let opening = json!({"hero_count":1,"game_session_size":1,"combat_run":4,"chapter":1,"level":7,"hp":80,
            "grant_totals":"Damage_Attack=2|Reduce_Secondary_CD=2"});
        let mut resumed = owner.clone();
        resumed["chapter"] = json!(1);
        let mut verified = resumed.clone();
        verified["item_stacks"] = json!({"Damage_Attack":1});
        let run = timed(&[
            (0, owner),
            (100, pick),
            (200, later),
            (300, confirmed.clone()),
            (400, confirmed),
            (500, opening),
            (600, resumed),
            (700, verified),
        ]);
        let counts = |i: usize| stacks(&run.frames[i].party[0]);
        assert_eq!(counts(1).len(), 2);
        assert_eq!(counts(1)["Damage_Attack"], 1);
        assert_eq!(counts(2)["Damage_Attack"], 2);
        assert_eq!(counts(2)["Reduce_Secondary_CD"], 2);
        assert_eq!(counts(3)["Damage_Attack"], 3);
        assert_eq!(counts(3), counts(4));
        assert_eq!(counts(4), counts(5));
        assert_eq!(counts(5), counts(6));
        assert_eq!(counts(7), BTreeMap::from([("Damage_Attack".into(), 1)]));
        assert!(!run.frames[3].party[0].contains_key("item_stacks"));
        assert!(
            !run.marks
                .iter()
                .any(|m| m.ms >= 400 && m.kind == Kind::Item)
        );
    }

    #[test]
    fn old_form_refresh_stops_repeating_the_stale_roster() {
        let good = json!({"hero_count":1,"game_session_size":1,"hero_name":"Sun Wukong","hp":90,"combat_run":2,
            "held_talents":"Skill Controller Ultimate Power 2","talent_tiers":"Skill Controller Ultimate Power 2=4",
            "transformed_hero":"Kintaro","wukong_form":true});
        let mut stale = good.clone();
        stale.as_object_mut().unwrap().remove("wukong_form");
        stale["choice_1_event"] = json!("gameplay:UPDATE_OBJECT_UI");
        stale["choice_1_serial"] = json!(381);
        let mut picked = stale.clone();
        picked["choice_2_event"] = json!("skill_selected");
        picked["choice_2_serial"] = json!(390);
        picked["choice_2_skill_name"] = json!("SkillControllerDashSprint");
        picked["choice_2_skill_rarity"] = json!("Common");
        let run = timed(&[
            (0, good),
            (100, stale),
            (200, picked.clone()),
            (300, picked),
        ]);
        assert!(!run.last().contains_key("transformed_hero"));
        assert_eq!(
            talents(run.last()),
            [
                ("Transfiguration".into(), "Ultimate".into()),
                ("Sprint".into(), "Common".into())
            ]
        );
    }

    #[test]
    fn talent_picks_keep_controller_aliases_in_slot_order_across_upgrades() {
        let owner = json!({"hero_count":1,"game_session_size":1,"hero_name":"Pied Piper","hp":70,"combat_run":3,
            "held_talents":"Skill Controller Attack Move Speed | Skill Controller Basic Big Shots",
            "talent_tiers":"Skill Controller Attack Move Speed=0 | Skill Controller Basic Big Shots=1",
            "choice_1_serial":1,"choice_1_event":"skill_selected","choice_1_skill_name":"SkillControllerAttackMoveSpeed",
            "choice_2_serial":2,"choice_2_event":"skill_selected","choice_2_skill_name":"SkillControllerBasicBigShots"});
        let lost = json!({"hero_count":1,"game_session_size":1,"combat_run":3,
            "choice_1_serial":3,"choice_1_event":"skill_selected","choice_1_skill_name":"SkillControllerUltimatePower1",
            "choice_1_skill_rarity":"None","choice_1_skill_tier":2,
            "choice_2_serial":4,"choice_2_event":"skill_selected","choice_2_skill_name":"SkillControllerUltimate1Upgrade1",
            "choice_2_skill_rarity":"Common",
            "choice_3_serial":5,"choice_3_event":"sandman_buy","choice_3_article_name":"SkillControllerBasicBigShots",
            "choice_3_article_rarity":"Epic"});
        let scan = json!({"hero_count":1,"game_session_size":1,"hero_name":"Pied Piper","hp":70,"combat_run":3,
            "held_talents":"Skill Controller Attack Move Speed | Skill Controller Basic Big Shots | Skill Controller Ultimate 1 Dash | Skill Controller Ultimate Power 1",
            "talent_tiers":"Skill Controller Attack Move Speed=0 | Skill Controller Basic Big Shots=2 | Skill Controller Ultimate 1 Dash=0 | Skill Controller Ultimate Power 1=4"});
        let mut end = scan.clone();
        end.as_object_mut().unwrap().remove("hp");
        let run = timed(&[(0, owner), (100, lost), (200, scan), (300, end)]);
        assert_eq!(talents(&run.frames[1].party[0]), talents(run.last()));
        assert_eq!(
            talents(run.last()),
            [
                ("Virtuoso".into(), "Common".into()),
                ("Low Notes".into(), "Epic".into()),
                ("Unchained Melody".into(), "Ultimate".into()),
                ("Jig".into(), "Common".into())
            ]
        );
        let changes: Vec<_> = run
            .marks
            .iter()
            .filter(|m| m.kind == Kind::Talent)
            .map(|m| m.label.as_str())
            .collect();
        assert_eq!(changes, ["Low Notes · Epic"]);
    }

    #[test]
    fn dodger_requires_a_matching_menu_and_two_independent_signals() {
        let owner = json!({"hero_name":"The Snow Queen","combat_run":2,"game_session_size":1,"hero_count":1,
            "hp":90,"shards":271,"play_ms":680031,"inventory_probe_status":"sampled",
            "inventory_probe":"Damage_Special=2","attack_power_secondary":0.4,
            "grant_totals":"Damage_Special=2"});
        let mut open = owner.clone();
        open.as_object_mut().unwrap().extend(
            json!({"selection_screen":"SelectionMenu",
            "selection_kind":"other","selection_serial":617,"item_stacks":{"Damage_Special":2}})
            .as_object()
            .unwrap()
            .clone(),
        );
        let mut trade = owner.clone();
        trade.as_object_mut().unwrap().extend(
            json!({"choice_1_event":"event_end","choice_1_status":"success",
            "choice_1_type":"refugee","choice_1_event_name":"Refugee_Scenario_Child_2",
            "choice_1_serial":618,"choice_1_screen_serial":617,"grant_history":"unresolved",
            "inventory_probe_status":"pending"})
            .as_object()
            .unwrap()
            .clone(),
        );
        let mut after = owner.clone();
        after["inventory_probe"] = json!("Damage_Special=1");
        after["attack_power_secondary"] = json!(0.2);
        after["play_ms"] = json!(682747);
        for (key, value) in [
            ("attack_power_secondary", json!(0.4)),
            ("inventory_probe", json!("Damage_Special=2")),
            ("play_ms", json!(699999)),
            ("transformed_hero", json!("Merlin")),
            ("chapter", json!(1)),
        ] {
            let mut other = after.clone();
            other[key] = value;
            let run = timed(&[(0, open.clone()), (100, trade.clone()), (200, other)]);
            assert_eq!(stacks(run.last())["Damage_Special"], 2, "{key}");
        }
        let mut wrong = trade.clone();
        wrong["choice_1_screen_serial"] = json!(616);
        let run = timed(&[(0, open.clone()), (100, wrong), (200, after.clone())]);
        assert_eq!(stacks(run.last())["Damage_Special"], 2);
        let mut resumed = owner;
        resumed["grant_history"] = json!("resumed");
        resumed["grant_totals"] = json!("");
        resumed["chapter"] = json!(1);
        resumed["item_stacks"] = json!({"Damage_Special":2,"Copy_Card":1});
        let run = timed(&[(0, open), (100, trade), (200, after), (500, resumed)]);
        assert_eq!(stacks(run.last())["Damage_Special"], 1);
        assert_eq!(stacks(run.last())["Copy_Card"], 1);
    }

    #[test]
    fn only_a_matching_epic_sale_can_remove_a_raven_copy() {
        let open = json!({"hero_name":"Pied Piper","combat_run":1,"hero_count":1,"game_session_size":1,
            "hp":80,"selection_screen":"SelectionMenu","selection_kind":"other","selection_serial":6,
            "item_stacks":{"Reduce_Secondary_CD":1},"grant_history":"first_chapter",
            "grant_totals":"Reduce_Secondary_CD=1","shards":100,"special_cooldown_multiplier":0.75,
            "power_cooldown_multiplier":0.75});
        let sale = json!({"hero_name":"Pied Piper","combat_run":1,"hero_count":1,"game_session_size":1,
            "hp":80,"choice_1_event":"event_end","choice_1_status":"success","choice_1_type":"refugee",
            "choice_1_serial":7,"choice_1_screen_serial":6,"choice_1_event_name":"Refugee_Scenario_Old_Man_2",
            "grant_history":"unresolved","grant_totals":"Reduce_Secondary_CD=1",
            "shards":550,"special_cooldown_multiplier":1,"power_cooldown_multiplier":0.75});
        for (k, v) in [
            ("choice_1_status", json!("failed")),
            ("choice_1_screen_serial", json!(5)),
            ("shards", json!(400)),
            ("special_cooldown_multiplier", json!(0.75)),
            ("power_cooldown_multiplier", json!(1)),
        ] {
            let mut other = sale.clone();
            other[k] = v;
            let run = timed(&[(0, open.clone()), (100, other)]);
            assert_eq!(stacks(run.last())["Reduce_Secondary_CD"], 1, "{k}");
        }
        let mut next = sale.clone();
        next["choice_2_event"] = json!("object_selected");
        next["choice_2_object_name"] = json!("Reduce_Secondary_CD");
        next["choice_2_serial"] = json!(9);
        let run = timed(&[(0, open), (100, sale.clone()), (200, sale), (300, next)]);
        assert!(stacks(&run.frames[1].party[0]).is_empty());
        assert_eq!(stacks(run.last())["Reduce_Secondary_CD"], 1);
    }

    #[test]
    fn solo_picks_are_ignored_in_a_party_and_invalidated_on_removal() {
        let owner = json!({"hero_count":1,"game_session_size":1,"hero_name":"Pied Piper","hp":70,"combat_run":3});
        let mut pick = owner.clone();
        pick["choice_1_event"] = json!("object_selected");
        pick["choice_1_serial"] = json!(5);
        pick["choice_1_object_name"] = json!("Damage_Attack");
        let mut party = pick.clone();
        party["party_rows"] = json!([{}, {"hero_name":"Merlin"}]);
        let run = timed(&[(0, party)]);
        assert!(stacks(run.last()).is_empty());
        let mut remove = owner.clone();
        remove["choice_1_event"] = json!("gameplay:REMOVE_MAGICAL_OBJECT_FROM_ID");
        remove["choice_1_serial"] = json!(6);
        let run = timed(&[(0, pick), (100, remove), (200, owner)]);
        assert_eq!(stacks(&run.frames[0].party[0])["Damage_Attack"], 1);
        assert!(stacks(run.last()).is_empty());
    }

    #[test]
    fn run_badges_keep_observed_settings_across_partial_samples() {
        let old = timed(&[
            (0, json!({"game_difficulty":-1, "free_reroll":1})),
            (1000, json!({"game_difficulty":4,"run_modifiers":"unknown"})),
        ]);
        assert!(old.challenges.difficulty.is_none() && old.challenges.modifiers.is_empty());
        let run = timed(&[
            (
                0,
                json!({"game_difficulty":0.0, "run_modifiers":"OneFreeReroll|NoMinimap"}),
            ),
            (1000, json!({"run_modifiers":"NoMinimap|DayOnly|Unknown"})),
            (2000, json!({})),
        ]);
        assert_eq!(run.challenges.difficulty, Some("Adventure"));
        assert_eq!(
            run.challenges
                .modifiers
                .iter()
                .map(|m| m.name)
                .collect::<Vec<_>>(),
            ["Rain of Stars", "Shadowy Fog", "Eternal Sun"]
        );
    }

    #[test]
    fn shop_review_excludes_sold_and_hidden_items() {
        let row = json!({"shop":1,"selection_screen":"SandmanMenu","selection_kind":"shop",
            "hero_name":"Pied Piper","hero_count":1,"hp":100,"max_hp":100,"shards":48,
            "shop_slots_status":"sampled","shop_slots_matched":6,"stock_probe":"Extra_MO_Choice",
            "shop_slots":concat!("Damage_Attack=1|Power_Up_Sandman_Minor_Reroll=0|Damage_Power=1|",
                "Reduce_All_DS_Price=1|Damage_Special=1|Dash_Gain_Charge=1"),
            "inventory_status":"reconciled","item_stacks":{},"dream_shard_costs_modifier":1,
            "reduce_all_dream_shard_prices":0.9,"reduce_sandman_dream_shard_prices":1});
        let frame = snapshot(row.as_object().unwrap().clone(), 0, &mut Default::default());
        assert_eq!(frame.offers, "Star Fragment");
        assert!(frame.advice.contains("~45 shards · 3 left"));
    }

    #[test]
    fn one_choice_per_roll_even_after_missing_samples() {
        let open = json!({"selection_kind":"item_or_reward","selection_serial":4,
            "selection_screen":"SelectionMenu","item_menu":1,"stock_sources":"owner_resource|owner_resource",
            "stock_probe":"Damage_Attack|Damage_Power","rerolls":3});
        let mut next = open.clone();
        next["stock_probe"] = json!("Damage_Special|Damage_Power");
        let mut other = next.clone();
        other["selection_serial"] = json!(9);
        let run = timed(&[
            (0, open.clone()),
            (100, json!({})),
            (200, open),
            (300, next),
            (400, other),
        ]);
        assert_eq!(
            run.marks
                .iter()
                .filter(|m| m.kind == Kind::Choice)
                .map(|m| m.ms)
                .collect::<Vec<_>>(),
            [0, 300, 400]
        );
        assert!(run.at(100).offers.is_empty());
    }

    #[test]
    fn native_duo_revival_requires_health_and_keeps_feathers_separate() {
        let sample = |hp, ally, doors, feathers| {
            json!({
            "hero_name":"Scarlet","combat_run":1,"hero_count":2,"game_session_size":2,
            "bridge_provider":"native","game_build":"verified","local_confirmed":true,
            "deathdoor_hero_count":doors,"revives":feathers,"hp":hp,"max_hp":200,
            "party_rows":[{},{"hero_name":"Beowulf","slot":1,"epoch":1,"hp":ally,
            "max_hp":150,"observed_health":true,"peer_partial":true}]})
        };
        let run = timed(&[
            (0, sample(50, 90, 0, 2)),
            (250, sample(50, 0, 1, 2)),
            (500, sample(50, 80, 0, 2)),
            (750, sample(50, 0, 1, 2)),
            (1000, sample(0, 0, 2, 2)),
            (1250, sample(0, 0, 2, 1)),
            (1500, sample(110, 0, 1, 1)),
            (1750, sample(110, 0, 0, 1)),
            (2000, sample(110, 50, 0, 1)),
            (4500, sample(110, 0, 1, 1)),
        ]);
        assert_eq!(
            run.marks
                .iter()
                .filter(|m| m.kind == Kind::Loss)
                .map(|m| m.label.as_str())
                .collect::<Vec<_>>(),
            [
                "Beowulf entered Death’s Door",
                "Beowulf revived",
                "Beowulf entered Death’s Door",
                "Scarlet entered Death’s Door",
                "Shared feathers · 1",
                "Scarlet revived",
                "Party member entered Death’s Door"
            ]
        );
    }

    #[test]
    fn simultaneous_signals_describe_a_single_down_and_revival() {
        let sample = |d, r, f| {
            json!({"hero_count":1,"hero_deaths":d,"deathdoor_hero_count":d,
            "hero_revives":r,"token_revives":f})
        };
        let run = timed(&[
            (0, sample(0, 0, 0)),
            (100, sample(1, 0, 0)),
            (200, sample(0, 1, 1)),
            (300, sample(0, 2, 1)),
        ]);
        assert_eq!(
            run.marks
                .iter()
                .filter(|m| m.kind == Kind::Loss)
                .map(|m| m.label.as_str())
                .collect::<Vec<_>>(),
            ["Entered Death’s Door", "Feather revival", "Hero revived"]
        );
    }

    #[test]
    fn native_health_is_selectable_without_borrowing_local_damage() {
        let sample = |hp, epoch| {
            json!({"hero_name":"Aladdin","game_session_size":2,"hero_count":2,
            "damage":5878,"dealt_attack":5878,"local_confirmed":true,"ally_meter":false,
            "party_rows":[{},{"hero_name":"Beowulf","slot":1,"epoch":epoch,"hp":hp,"max_hp":337,
                "peer_partial":true,"observed_health":true}]})
        };
        let first = sample(292, 1);
        let report = crate::party::report::status(first.as_object().unwrap()).unwrap();
        assert!(report.contains("observed Beowulf"));
        let run = timed(&[(0, first), (500, sample(154, 1)), (1000, sample(80, 2))]);
        let key = run.at(0).member(1).unwrap();
        let mid = run.at(500);
        assert_eq!(mid.selected(Some(&key)), 1);
        assert_eq!(hero(&mid.party[1]), "Beowulf");
        assert_eq!(mid.party[1]["hp"], 154);
        assert!(!mid.party[1].contains_key("damage"));
        assert_eq!(mid.party[0]["damage"], 5878);
        assert_eq!(run.at(1000).selected(Some(&key)), 0);
    }

    #[test]
    fn only_confirmed_ally_stacks_enter_the_timeline() {
        let sample = |n, status: &str| {
            json!({"hero_name":"Juliet","party_rows":[{},{
            "hero_name":"Romeo","slot":2,"epoch":1,"inventory_status":status,
            "item_stacks":{"Damage_Power":n}}]})
        };
        let run = timed(&[
            (0, sample(1, "reconciled")),
            (500, sample(2, "reconciled")),
            (900, sample(0, "partial")),
            (1100, sample(2, "reconciled")),
        ]);
        let items: Vec<_> = run.marks.iter().filter(|m| m.kind == Kind::Item).collect();
        assert_eq!(items.len(), 1);
        assert!(items[0].label.starts_with("Romeo · "));
        assert!(items[0].label.ends_with("×2"));
    }

    #[test]
    fn only_a_standing_local_duo_can_identify_a_downed_partner() {
        let sample = |hp, down, revives| {
            json!({"hero_name":"Pied Piper","combat_run":2,
            "hero_count":2,"game_session_size":2,"is_connected_to_session":1,"hp":hp,
            "deathdoor_hero_count":down,"hero_revives":revives,"local_confirmed":true,
            "roster_status":"matched","lobby_self":"Pied Piper","lobby_allies":"Scarlet",
            "party_1_pick":"Scarlet","party_1_label":"Ally 1","party_1_slot":2,
            "party_epoch":1,"party_1_epoch":1})
        };
        let run = timed(&[
            (0, sample(10, 0, 0)),
            (100, sample(10, 1, 0)),
            (200, sample(10, 0, 1)),
            (300, sample(0, 1, 1)),
        ]);
        let losses: Vec<_> = run
            .marks
            .iter()
            .filter(|m| m.kind == Kind::Loss)
            .map(|m| m.label.as_str())
            .collect();
        assert_eq!(
            losses,
            [
                "Scarlet entered Death’s Door",
                "Scarlet revived",
                "Party member entered Death’s Door"
            ]
        );
    }

    #[test]
    fn scarlet_keeps_ability_art_only_across_a_verified_result_boundary() {
        let prior = json!({"combat_run":2,"hero_name":"Pied Piper","hero_count":2,
            "game_session_size":2,"local_confirmed":true,"roster_status":"matched",
            "lobby_self":"Pied Piper","lobby_allies":"Scarlet","party_1_pick":"Scarlet",
            "party_1_label":"Ally 1","party_1_slot":2,"party_1_epoch":1});
        let last = json!({"combat_run":2,"hero_name":"Pied Piper","hero_count":1,
            "game_session_size":2,"local_confirmed":true,"is_connected_to_session":1,
            "roster_status":"uncertain","party_epoch":1,"party_1_slot":2,"party_1_epoch":1,
            "party_1_label":"Ally 1","party_1_enemy_hits":378});
        let result = json!({"buddy_status":"defeat","final_run":2,"final_party_epoch":1,
            "final_party_1_slot":2,"final_party_1_epoch":1});
        let replay = |row: Value| timed(&[(0, prior.clone()), (500, row), (900, result.clone())]);
        let run = replay(last.clone());
        assert_eq!(hero(&run.at(500).party[1]), "Scarlet");
        assert_eq!(run.at(500).party[1]["enemy_hits"], 378);
        for (k, v) in [
            ("party_1_slot", json!(3)),
            ("party_1_epoch", json!(2)),
            ("is_connected_to_session", json!(0)),
            ("party_1_pick", json!("Romeo")),
        ] {
            let mut changed = last.clone();
            changed[k] = v;
            assert_eq!(hero(&replay(changed).at(500).party[1]), "Ally 1");
        }
    }

    #[test]
    fn party_slots_follow_hits_not_names_and_reset_on_new_maps() {
        let start = json!({"combat_run":2,"hero_name":"Juliet","hero_count":2,
            "game_session_size":2,"local_confirmed":true,"roster_status":"matched",
            "lobby_self":"Juliet","lobby_allies":"Romeo","party_1_pick":"Romeo",
            "party_1_label":"Private account","party_1_slot":3,"party_1_epoch":1,
            "party_1_enemy_damage_power":60,"party_1_dealt_power":70,
            "enemy_damage_power":500,"item_stacks":{"egg":2}});
        let mut next = start.clone();
        next["party_1_epoch"] = json!(2);
        next["party_1_enemy_damage_power"] = json!(9);
        next["party_1_dealt_power"] = json!(9);
        next["roster_status"] = json!("uncertain");
        let result = json!({"buddy_status":"defeat","final_run":2,"final_party_1_slot":3,
            "final_party_1_epoch":2,"final_party_1_enemy_damage_power":15,"final_party_1_dealt_power":15});
        let run = timed(&[(0, start), (200, next.clone()), (400, next), (600, result)]);
        let first = run.at(0);
        let selected = first.member(1).unwrap();
        assert_eq!(hero(&first.party[1]), "Romeo");
        assert_eq!(first.party[1]["enemy_damage_power"], 60);
        let last = run.at(400);
        assert_eq!(last.selected(Some(&selected)), 0);
        assert_eq!(hero(&last.party[1]), "Ally 1");
        assert_eq!(last.party[1]["enemy_damage_power"], 15);
        assert_eq!(run.at(200).party[1]["enemy_damage_power"], 9);
        assert_eq!(last.party[0]["enemy_damage_power"], 500);
        assert!(stacks(&last.party[1]).is_empty());
    }

    #[test]
    fn score_page_reorders_slots_without_swapping_damage() {
        let start = json!({"combat_run":2,"hero_name":"Juliet","hero_count":3,
            "party_1_label":"Ally 1","party_1_slot":4,"party_1_epoch":1,
            "party_2_label":"Ally 2","party_2_slot":1,"party_2_epoch":1});
        let result = json!({"buddy_status":"victory","final_run":2,
            "final_party_1_slot":1,"final_party_1_epoch":1,"final_party_1_dealt_attack":30,"final_party_1_enemy_damage_attack":30,
            "final_party_2_slot":4,"final_party_2_epoch":1,"final_party_2_dealt_attack":70,"final_party_2_enemy_damage_attack":70});
        let run = timed(&[(0, start), (100, result)]);
        let last = run.at(0);
        assert_eq!(last.party[1]["enemy_damage_attack"], 70);
        assert_eq!(last.party[2]["enemy_damage_attack"], 30);
    }

    #[test]
    fn first_ally_hit_on_score_page_needs_the_same_run_and_map() {
        let frame = json!({"combat_run":2,"hero_name":"Juliet","hero_count":2,
            "party_epoch":3,"enemy_damage_attack":123});
        let result = json!({"buddy_status":"victory","final_run":2,"final_party_epoch":3,
            "final_party_1_slot":4,"final_party_1_epoch":3,"final_party_1_label":"Private",
            "final_party_1_enemy_hits":1,"final_party_1_enemy_kills":1,
            "final_party_1_dealt_attack":40,"final_party_1_enemy_damage_attack":40});
        let parse = |r| timed(&[(0, frame.clone()), (200, frame.clone()), (400, r)]);
        let run = parse(result.clone());
        assert_eq!(run.at(0).party.len(), 1);
        let last = &run.at(200).party;
        assert_eq!(last[0]["enemy_damage_attack"], 123);
        assert_eq!(hero(&last[1]), "Ally 1");
        assert_eq!(last[1]["enemy_damage_attack"], 40);
        assert_eq!(last[1]["enemy_kills"], 1);
        for (k, v) in [
            ("final_run", 3),
            ("final_party_epoch", 4),
            ("final_party_1_epoch", 4),
            ("final_party_2_slot", 4),
            ("final_party_1_enemy_damage_attack", 70),
        ] {
            let mut bad = result.clone();
            bad[k] = json!(v);
            assert_eq!(parse(bad).at(200).party.len(), 1, "{k}");
        }
    }

    #[test]
    fn duo_preserves_local_totals_across_chapters_and_final_hits() {
        for (host, me, ally, status, result) in [
            (1, "Merlin", "Scarlet", "victory", "Victory"),
            (0, "Scarlet", "Merlin", "defeat", "Defeat"),
        ] {
            let frame = |chapter, damage, other| {
                json!({
                    "combat_run":3, "chapter":chapter, "hero_count":2, "game_session_size":2,
                    "is_session_host":host, "hero_name":me, "lobby_self":me, "lobby_allies":ally,
                    "local_confirmed":true, "roster_status":"matched", "party_1_pick":ally,
                    "party_1_label":"Ally 1", "party_1_slot":2, "party_1_epoch":chapter,
                    "party_1_dealt_attack":other, "party_1_enemy_damage_attack":other,
                    "dealt_attack":damage, "enemy_damage_attack":damage
                })
            };
            let end = json!({"buddy_status":status,"final_run":3,
                "final_dealt_attack":220,"final_damage_attack":220,
                "final_party_1_slot":2,"final_party_1_epoch":2,
                "final_party_1_dealt_attack":26,"final_party_1_enemy_damage_attack":26});
            let run = timed(&[
                (0, frame(0, 100, 90)),
                (1000, frame(1, 150, 50)),
                (2000, frame(2, 200, 20)),
                (2500, end.clone()),
                (3000, end),
            ]);
            assert_eq!(run.result, result);
            assert_eq!(
                run.marks.iter().filter(|m| m.kind == Kind::Result).count(),
                1
            );
            assert_eq!(
                run.marks.iter().filter(|m| m.kind == Kind::Chapter).count(),
                3
            );
            assert_eq!(run.frames.len(), 3);
            for (f, (own, peer)) in run.frames.iter().zip([(100, 90), (150, 50), (220, 26)]) {
                assert_eq!(hero(&f.party[0]), me);
                assert_eq!(hero(&f.party[1]), ally);
                assert_eq!(f.party[0]["enemy_damage_attack"], own);
                assert_eq!(f.party[1]["enemy_damage_attack"], peer);
            }
        }
    }

    #[test]
    fn recorded_names_are_not_party_labels_or_review_fields() {
        let data = json!({"hero_name":"Merlin","hero_count":2,"local_confirmed":true,
            "recorder_name":"Álex","lobby_ally_1_name":"Other","party_1_label":"Ally 1"});
        let run = timed(&[(0, data)]);
        let frame = run.at(0);
        assert_eq!(hero(&frame.party[0]), "Merlin");
        assert_eq!(hero(&frame.party[1]), "Ally 1");
        assert!(!frame.party[0].contains_key("recorder_name"));
        assert!(!frame.party[0].contains_key("lobby_ally_1_name"));
    }

    #[test]
    fn switching_players_survives_reordered_snapshots_but_not_a_departure() {
        let frame = |a, b| json!({"hero_name":"Merlin","party_rows":[{},a,b]});
        let a = json!({"slot":3,"hero_name":"Geppetto","item_stacks":{"egg":1}});
        let b = json!({"slot":2,"hero_name":"Carmilla","hp":90});
        let run = timed(&[
            (0, frame(&a, &b)),
            (500, frame(&b, &a)),
            (1000, json!({"hero_name":"Merlin"})),
        ]);
        let key = run.at(0).member(1).unwrap();
        let later = run.at(500);
        assert_eq!(later.selected(Some(&key)), 2);
        assert_eq!(stacks(&later.party[2])["egg"], 1);
        assert_eq!(run.at(1000).selected(Some(&key)), 0);
    }

    #[test]
    fn party_revive_is_not_a_feather_and_a_shared_loss_is_not_a_local_death() {
        let frame = |downs, deaths, revivals, feathers| {
            json!({"reported_players":2,"hero_count":2,
            "hero_deaths":deaths,"hero_revives":revivals,"deathdoor_hero_count":downs,"revives":feathers})
        };
        let run = timed(&[
            (0, frame(0, 0, 0, 4)),
            (150, frame(1, 1, 0, 4)),
            (300, frame(0, 1, 1, 4)),
            (500, frame(0, 1, 1, 3)),
        ]);
        let losses: Vec<_> = run
            .marks
            .iter()
            .filter(|m| m.kind == Kind::Loss)
            .map(|m| m.label.as_str())
            .collect();
        assert_eq!(
            losses,
            [
                "Party member entered Death’s Door",
                "Party member revived",
                "Shared feathers · 3"
            ]
        );
    }

    #[test]
    fn party_down_is_not_attributed_to_the_local_hero() {
        let run = timed(&[
            (0, json!({"hero_count":2,"deathdoor_hero_count":0})),
            (1000, json!({"hero_count":2,"deathdoor_hero_count":1})),
        ]);
        assert_eq!(
            run.marks.last().unwrap().label,
            "Party member entered Death’s Door"
        );
    }

    #[test]
    fn multiplayer_menu_keeps_advancing_without_a_game_clock() {
        let run = timed(&[
            (0, json!({"reported_players":2,"paused":1})),
            (5000, json!({"paused":0})),
        ]);
        assert_eq!(run.end(), 5000);
    }

    #[test]
    fn local_party_transaction_survives_solo_build_reset() {
        let base = json!({"bridge_provider":"native","game_build":"verified","hero_count":2,"game_session_size":2,
            "local_confirmed":true,"combat_run":1,"play_ms":100,"level":3,
            "shop":0,"skill_menu":0,"item_menu":0,"hero_name":"Scarlet","hp":133,"chapter":0,
            "damage":6388,"xp":29,"armor":0,"held_talents":"a","item_stacks":{}});
        let mut open = base.clone();
        open["selection_kind"] = json!("refugee");
        open["selection_screen"] = json!("SelectionMenu");
        open["selection_context"] = json!("Refugee_Scenario_Corpse_Reward_Rand_Armor_Vulnerable");
        open["local_menu"] = json!(true);
        let mut gain = base.clone();
        gain["play_ms"] = json!(1850);
        gain["armor"] = json!(10);
        let run = timed(&[(0, open), (100, base), (1850, gain.clone()), (1950, gain)]);
        assert_eq!(
            run.marks
                .iter()
                .filter(|m| m.label == "Corpse · +10 Armor")
                .count(),
            1
        );
    }

    #[test]
    fn corpse_offer_is_distinct_from_a_confirmed_outcome() {
        let open = json!({"hero_name":"Melusine","bridge_provider":"native","hero_count":1,"game_session_size":1,
            "selection_screen":"SelectionMenu","selection_kind":"refugee","selection_serial":2,
            "selection_context":"Refugee_Scenario_Corpse_Reward_Rand_PowerUp_Vulnerable","paused":1,"play_ms":100});
        let run = timed(&[
            (0, open.clone()),
            (500, open),
            (1000, json!({"paused":0,"play_ms":200})),
        ]);
        assert_eq!(
            run.marks
                .iter()
                .filter(|m| m.label.contains("Corpse"))
                .count(),
            1
        );
        assert!(run.frames[0].offers.contains("Consumable or Vulnerable"));
        assert!(!run.marks.iter().any(|m| m.kind == Kind::Item));
    }

    #[test]
    fn boss_timing_needs_both_edges_and_a_continuous_chapter() {
        let sample = |ms, fighting| json!({"combat_run":2,"bridge_provider":"native","play_ms":ms,"is_in_boss_fighting":fighting});
        let run = timed(&[
            (0, sample(0, 0)),
            (100, sample(100, 1)),
            (15200, sample(15200, 1)),
            (15400, sample(15400, 0)),
            (15500, sample(15500, 0)),
        ]);
        assert_eq!(
            run.marks
                .iter()
                .filter(|m| m.label == "Boss fight · 00:15")
                .count(),
            1
        );
        for gap in [
            json!({}),
            sample(50, 1),
            json!({"combat_run":2,"chapter":1,"is_in_boss_fighting":1,"play_ms":500}),
        ] {
            let run = timed(&[
                (0, sample(0, 0)),
                (100, sample(100, 1)),
                (200, gap),
                (15400, sample(15400, 0)),
            ]);
            assert!(!run.marks.iter().any(|m| m.label.starts_with("Boss fight")));
        }
    }

    #[test]
    fn independent_clock_excludes_safe_zone_menus_and_map_loading() {
        let run = timed(&[
            (0, json!({"bridge_provider":"native","play_ms":0})),
            (
                11000,
                json!({"bridge_provider":"native","play_ms":0,"shards":400}),
            ),
            (
                89000,
                json!({"bridge_provider":"native","play_ms":0,"shards":250}),
            ),
        ]);
        assert_eq!((run.end(), run.timing), (2, Timing::Game));
        let run = timed(&[
            (0, json!({"bridge_provider":"native","play_ms":0})),
            (10000, json!({"bridge_provider":"native","play_ms":8500})),
            (
                40000,
                json!({"bridge_provider":"native","play_ms":0,"chapter":1}),
            ),
            (
                45000,
                json!({"bridge_provider":"native","play_ms":3500,"chapter":1}),
            ),
        ]);
        assert_eq!((run.end(), run.timing), (12000, Timing::Game));
    }

    #[test]
    fn game_clock_advances_across_pauses_and_chapter_resets() {
        let run = timed(&[
            (0, json!({"play_ms":8000})),
            (1000, json!({"play_ms":9000})),
            (121000, json!({"play_ms":9000,"level":2})),
            (122000, json!({"play_ms":10000,"level":2})),
        ]);
        assert_eq!(run.timing, Timing::Game);
        assert_eq!(run.wall_ms, 122000);
        assert_eq!(run.end(), 2001);
        assert!(
            run.marks
                .iter()
                .any(|m| m.kind == Kind::Level && m.ms == 1001)
        );
        let run = timed(&[
            (0, json!({"play_ms":10000})),
            (1000, json!({"play_ms":11000})),
            (2000, json!({"chapter":1,"play_ms":0})),
            (3000, json!({"chapter":1})),
            (4000, json!({"chapter":1,"play_ms":1000})),
        ]);
        assert_eq!((run.end(), run.timing), (4000, Timing::Estimated));
        let run = timed(&[(0, json!({"play_ms":0})), (32000, json!({"play_ms":0}))]);
        assert_eq!((run.end(), run.timing), (32000, Timing::Recorded));
    }

    #[test]
    fn epilogue_requires_a_terminal_result() {
        let avalon = json!({"chapter":2,"game_difficulty":2,"choice_1_event":"gameplay:BOSS_DEFEATED","choice_1_serial":55});
        assert_eq!(
            timed(&[(0, avalon.clone()), (500, json!({"buddy_status":"ready"}))]).result,
            "Recorded"
        );
        for (outcome, expected) in [
            ("", "Recorded"),
            ("victory", "Victory"),
            ("defeat", "Defeat"),
        ] {
            let run = timed(&[
                (0, avalon.clone()),
                (
                    500,
                    json!({"chapter":3,"choice_1_event":"gameplay:BABAYAGA_HOUSE_DEFEATED","choice_1_serial":56}),
                ),
                (1000, json!({"buddy_status":"ready","run_outcome":outcome})),
            ]);
            assert_eq!(run.result, expected);
            assert_eq!(
                run.marks.iter().filter(|m| m.kind == Kind::Chapter).count(),
                2
            );
            assert!(
                run.marks
                    .iter()
                    .any(|m| m.label.contains("House of Nightmares"))
            );
        }
    }

    #[test]
    fn previous_boss_in_the_event_buffer_does_not_win_the_final_chapter() {
        let run = timed(&[
            (
                0,
                json!({"chapter":1,"choice_1_event":"gameplay:BOSS_DEFEATED","choice_1_serial":55}),
            ),
            (
                500,
                json!({"chapter":2,"choice_1_event":"gameplay:BOSS_DEFEATED","choice_1_serial":55}),
            ),
            (1000, json!({"buddy_status":"ready"})),
        ]);
        assert_eq!(run.result, "Recorded");
    }

    #[test]
    fn unchanged_open_inventory_excludes_idle_time_before_close() {
        let open = json!({"choice_1_class":"InventoryMenu","choice_1_event":"ui:open",
                          "choice_1_serial":111,"choice_1_time":40,"hp":123});
        let mut rows = [
            (0, json!({})),
            (12000, open.clone()),
            (3637000, open.clone()),
        ];
        let run = timed(&rows);
        assert_eq!(
            (run.end(), run.wall_ms, run.timing),
            (12001, 3637000, Timing::Estimated)
        );
        rows[2].1["hp"] = json!(100);
        assert_eq!(timed(&rows).end(), 3637000);
        rows[2].1 = open;
        rows[0].1 = json!({"hero_count":2});
        assert_eq!(timed(&rows).end(), 3637000);
    }

    #[test]
    fn stale_menu_replay_keeps_gap_and_close_in_order() {
        let tmp = library::tests::Temp::new();
        let menu = |event, serial, time| {
            json!({"status":"fresh","data":{"level":1,
            "choice_1_class":"InventoryMenu","choice_1_event":event,
            "choice_1_serial":serial,"choice_1_time":time}})
        };
        let open = menu("ui:open", 1, 10);
        let rows = [
            (0, json!({"status":"fresh","data":{"level":1}})),
            (10000, open.clone()),
            (70000, json!({"status":"stale"})),
            (70500, open),
            (80000, menu("ui:close", 2, 80)),
            (81000, json!({"status":"fresh","data":{"level":2}})),
        ];
        let body = rows
            .into_iter()
            .map(|(ms, snapshot)| {
                json!({"version":1,"elapsed_ms":ms,"snapshot":snapshot}).to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(tmp.recordings().join("menu.jsonl"), body).unwrap();
        let run = Index::default().scan(&tmp.0).unwrap().remove(0);
        assert_eq!(run.end(), 11002);
        assert!(
            run.marks
                .iter()
                .any(|m| m.kind == Kind::Gap && m.ms == 10000)
        );
        assert!(run.frames.windows(2).all(|p| p[0].ms <= p[1].ms));
    }

    #[test]
    fn nested_solo_pauses_are_counted_once() {
        let event = |serial, time, event, class| json!({"choice_1_serial":serial,"choice_1_time":time,"choice_1_event":event,"choice_1_class":class});
        let mut rows = [
            (0, json!({})),
            (1000, event(1, 1, "ui:open", "EscapeGameMenu")),
            (2000, event(2, 2, "ui:open", "SelectionMenu")),
            (4000, event(3, 4, "ui:close", "SelectionMenu")),
            (61000, event(4, 61, "ui:close", "EscapeGameMenu")),
            (62000, json!({})),
        ];
        let run = timed(&rows);
        assert_eq!((run.end(), run.timing), (2003, Timing::Estimated));
        assert_eq!(timed(&rows[..2]).end(), 1000);
        rows[0].1 = json!({"hero_count":2});
        assert_eq!(timed(&rows).end(), 62000);
    }

    #[test]
    fn wild_waltz_upgrade_keeps_its_recorded_tier() {
        let row = json!({"hero_name":"Juliet","hero_rank":6,
            "held_talents":"Skill Controller Ultimate 1 Upgrade 1 | Skill Controller Ultimate Power 1",
            "talent_tiers":"Skill Controller Ultimate 1 Upgrade 1=2 | Skill Controller Ultimate Power 1=4"});
        assert_eq!(
            talents(row.as_object().unwrap()),
            [
                ("Passion Dance".into(), "Epic".into()),
                ("Wild Waltz".into(), "Ultimate".into())
            ]
        );
    }

    #[test]
    fn recovered_time_uses_evidence_and_updates_after_sync() {
        let tmp = library::tests::Temp::new();
        let body=[(0,"Chapter opened"),(12000,"Chapter closed"),(72000,"Chapter opened"),(90000,"Result screen")].into_iter().map(|(ms,event)|json!({"version":1,"elapsed_ms":ms,"snapshot":{"status":"fresh","data":{"level":5,"recovered_event":event}}}).to_string()).collect::<Vec<_>>().join("\n");
        let p = tmp.recordings().join("recovered-test.jsonl");
        std::fs::write(&p, body).unwrap();
        let mut index = Index::default();
        let first = index.scan(&tmp.0).unwrap().remove(0);
        assert_eq!(first.end(), 30001);
        let side = timing::pause_path(&p).unwrap();
        std::fs::write(
            &side,
            r#"{"wall_ms":90000,"pauses":[[1000,6000],[2000,3000],[15000,60000]]}"#,
        )
        .unwrap();
        let updated = index.scan(&tmp.0).unwrap().remove(0);
        assert_eq!(
            (updated.end(), updated.wall_ms, updated.timing),
            (25001, 90000, Timing::Estimated)
        );
        assert_eq!(updated.marks[2].ms, 7001);
        assert_eq!(updated.when, first.when);
        std::fs::write(&side, r#"{"wall_ms":91000,"pauses":[[0,90000]]}"#).unwrap();
        assert_eq!(
            super::load(&p, p.metadata().unwrap().modified().unwrap()).unwrap()[0].end(),
            30001
        );
    }

    #[test]
    fn delayed_checkpoint_only_marks_gains_above_the_saved_stacks() {
        let start =
            json!({"chapter":1,"grant_history":"resumed","resume_chapter":1,"grant_totals":""});
        let mut saved = start.clone();
        saved["checkpoint_items"] = json!({"Damage_Attack":2,"Damage_Power":1});
        saved["item_stacks"] = json!({"Damage_Attack":2,"Damage_Power":2});
        let mut later = saved.clone();
        later["item_stacks"]["Damage_Attack"] = 3.into();
        let run = timed(&[(0, start), (500, saved), (1200, later)]);
        let items: Vec<_> = run
            .marks
            .iter()
            .filter(|m| m.kind == Kind::Item)
            .map(|m| m.label.as_str())
            .collect();
        assert_eq!(items, ["King of Clubs Card ×2", "Ace of Spades Card ×3"]);
        assert_eq!(stacks(run.last())["Damage_Attack"], 3);
    }

    #[test]
    fn lost_transfiguration_counters_do_not_erase_a_later_pick() {
        let owner = json!({"chapter":1,"combat_run":1,"hero_name":"Sun Wukong",
            "hp":100,"hero_count":1,"game_session_size":1,"level":6,
            "held_talents":"Skill Controller Ultimate Power 2","grant_observer":true,
            "grant_history":"resumed","grant_totals":"","checkpoint_items":{"Damage_Attack":2},
            "inventory_status":"reconciled","item_stacks":{"Damage_Attack":2}});
        let mut stale = owner.clone();
        stale["transformed_hero"] = "Kintaro".into();
        stale["choice_1_event"] = "object_selected".into();
        stale["choice_1_serial"] = 7.into();
        stale["choice_1_object_name"] = "Damage_Power".into();
        let run = timed(&[(0, owner), (500, stale.clone()), (1000, stale)]);
        assert_eq!(stacks(run.last())["Damage_Attack"], 2);
        assert_eq!(stacks(run.last())["Damage_Power"], 1);
        assert!(!run.last().contains_key("item_stacks"));
    }

    #[test]
    fn identifying_a_resumed_form_does_not_award_saved_items_twice() {
        let frame = |calls| {
            json!({"chapter":1,"combat_run":1,"hero_name":"Sun Wukong",
            "held_talents":"Skill Controller Ultimate Power 2","grant_observer":true,
            "grant_history":"resumed","grant_totals":"Damage_Power=1",
            "checkpoint_items":{"Damage_Attack":3},"item_registrations":calls,
            "item_registrations_flagged":calls,"item_registrations_unknown":0})
        };
        let mut owner = frame(1);
        owner["item_stacks"] = json!({"Damage_Attack":3,"Damage_Power":1});
        let mut merlin = frame(4);
        merlin["transformed_hero"] = "Merlin".into();
        let run = timed(&[(0, owner), (500, frame(4)), (1000, merlin)]);
        assert_eq!(stacks(run.last())["Damage_Attack"], 3);
        assert!(!run.marks.iter().any(|m| m.kind == Kind::Item));
    }

    #[test]
    fn recovered_entries_preserve_events_without_inventing_pickups() {
        let tmp = library::tests::Temp::new();
        let path = tmp.recordings().join("recovered.jsonl");
        let body = ["Started", "Result screen"]
            .into_iter()
            .enumerate()
            .map(|(i, event)| {
                json!({"version":1,"elapsed_ms":1000*i,"snapshot":{"status":"fresh","data":{
                "level":1,"hero_name":"Sun Wukong","item_stacks":{"Damage_Power":4*i},
                "recovered_event":event,"recovered_kind":"boss"}}})
                .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, body).unwrap();
        let records = Index::default().scan(&tmp.0).unwrap();
        let r = &records[0];
        assert_eq!(r.result, "Recovered");
        assert_eq!(r.marks.len(), 2);
        assert_eq!(r.marks[1].label, "Result screen");
    }

    #[test]
    fn timeline_never_shows_future_items_or_another_players_build() {
        let tmp = library::tests::Temp::new();
        let path = tmp.recordings().join("test.jsonl");
        let frames = [
            json!({"status":"fresh","data":{"hero_name":"Merlin","level":1,"chapter":0}}),
            json!({"status":"stale"}),
            json!({"status":"fresh","data":{"hero_name":"Merlin","level":2,"chapter":0,"item_stacks":{"egg":1},"party_1_label":"Ally","party_1_enemy_damage_power":77}}),
            json!({"status":"fresh","data":{"buddy_status":"victory"}}),
            json!({"status":"fresh","data":{"hero_name":"Juliet","level":1,"chapter":0}}),
        ];
        let lines = frames
            .into_iter()
            .enumerate()
            .map(|(i, f)| json!({"version":1,"elapsed_ms":1000*i,"snapshot":f}).to_string())
            .collect::<Vec<_>>();
        let mut index = Index::default();
        std::fs::write(&path, &lines[0]).unwrap();
        assert_eq!(index.scan(&tmp.0).unwrap().len(), 1);
        std::fs::write(&path, lines.join("\n")).unwrap();
        let records = index.scan(&tmp.0).unwrap();
        assert_eq!(records.len(), 2);
        let r = &records[1];
        assert_eq!(r.result, "Victory");
        assert!(r.at(1999).gap);
        assert_eq!(r.at(1999).party.len(), 1);
        assert!(stacks(r.at(1999).row(0).unwrap()).is_empty());
        assert_eq!(stacks(r.at(2000).row(0).unwrap())["egg"], 1);
        let frame = r.at(2000);
        let ally = frame.row(1).unwrap();
        assert_eq!(ally["enemy_damage_power"], 77);
        assert!(stacks(ally).is_empty());
        assert!(r.marks.iter().any(|m| m.kind == Kind::Level));
    }

    #[test]
    fn concurrent_reads_preserve_file_identity_and_reuse_unchanged_runs() {
        let temp = library::tests::Temp::new();
        let write = |name: &str, level: u8| {
            let frame = json!({"version":1,"elapsed_ms":0,"snapshot":{
                "status":"fresh","data":{"level":level,"chapter":0}}});
            std::fs::write(temp.recordings().join(name), frame.to_string()).unwrap();
        };
        write("first.jsonl", 1);
        write("next.jsonl", 2);
        std::fs::write(temp.recordings().join("broken.jsonl.zst"), b"incomplete").unwrap();
        let mut index = Index::default();
        let before = index.scan(&temp.0).unwrap();
        assert_eq!(before.len(), 2);
        let first = before.iter().find(|r| r.id == "first").unwrap();
        assert_eq!(first.last()["level"], 1);
        write("next.jsonl", 10);
        let after = index.scan(&temp.0).unwrap();
        assert_eq!(after.len(), 2);
        assert!(after.iter().any(|r| Arc::ptr_eq(r, first)));
        assert!(
            after
                .iter()
                .any(|r| r.id == "next" && r.last()["level"] == 10)
        );
    }

    #[test]
    fn growing_history_matches_a_clean_read_after_append_rewrite_and_truncation() {
        use std::{fs, io::Write};
        let tmp = library::tests::Temp::new();
        let file = tmp.recordings().join("live.jsonl");
        let line = |i, hp| {
            format!(
                "{}\n",
                json!({"version":1,"elapsed_ms":500*i,"snapshot":{"status":"fresh","data":{"hero_name":"Juliet","level":4,"chapter":0,"hp":hp,"play_ms":i*400}}})
            )
        };
        let body = (0..128).map(|i| line(i, i)).collect::<String>();
        fs::write(&file, &body).unwrap();
        let mut index = Index::default();
        let runs = index.scan(&tmp.0).unwrap();
        assert_eq!(index.tails[&file].state.number, 128);
        assert!(runs[0].frames.iter().all(|f| f.page.is_none()));
        let mut writer = fs::OpenOptions::new().append(true).open(&file).unwrap();
        writer.write_all(line(128, 128).as_bytes()).unwrap();
        let after = index.scan(&tmp.0).unwrap();
        assert_eq!(after[0].frames.len(), 129);
        assert_eq!(runs[0].frames.len(), 128);
        let fresh = Index::default().scan(&tmp.0).unwrap();
        assert_eq!(after[0].end(), fresh[0].end());
        for (i, f) in after[0].frames.iter().enumerate() {
            assert_eq!(f.ms, fresh[0].frames[i].ms);
            assert_eq!(after[0].at(f.ms).party[0]["hp"], i);
        }
        let tail = line(129, 99);
        writer.write_all(&tail.as_bytes()[..10]).unwrap();
        assert_eq!(index.scan(&tmp.0).unwrap()[0].frames.len(), 129);
        assert!(index.warning().is_none());
        writer.write_all(&tail.as_bytes()[10..]).unwrap();
        assert_eq!(index.scan(&tmp.0).unwrap()[0].frames.len(), 130);
        drop(writer);
        fs::write(
            &file,
            (0..135).map(|i| line(i, 800 + i)).collect::<String>(),
        )
        .unwrap();
        assert_eq!(index.scan(&tmp.0).unwrap()[0].at(0).party[0]["hp"], 800);
        fs::write(&file, line(0, 42)).unwrap();
        assert_eq!(index.scan(&tmp.0).unwrap()[0].last()["hp"], 42);
    }

    #[test]
    fn compressed_frames_preserve_selection_and_joined_chapter_context() {
        let tmp = library::tests::Temp::new();
        let mut runs = Vec::new();
        for chapter in 0..2 {
            let body=(0..128).map(|i|{
                let mut row=json!({"level":4,"chapter":chapter,"hp":i,"play_ms":i*500,"hero_name":"Juliet","grant_totals":""});
                if chapter==1 && i==67 {row["checkpoint_play_ms"]=json!(64000);}
                if i==0 {row.as_object_mut().unwrap().remove("hero_name");}
                format!("{}\n",json!({"version":1,"elapsed_ms":i*500,"snapshot":{"status":"fresh","data":row}}))
            }).collect::<String>();
            let path = tmp.0.join(format!("{chapter}.jsonl.zst"));
            std::fs::write(&path, zstd::encode_all(body.as_bytes(), 1).unwrap()).unwrap();
            let run = load(&path, SystemTime::now()).unwrap().remove(0);
            assert!(run.frames.iter().any(|f| f.page.is_some()));
            for (i, f) in run.frames.iter().enumerate() {
                assert_eq!(run.at(f.ms).party[0]["hp"], i);
            }
            runs.push(run);
        }
        let mut combined = (*runs[0]).clone();
        combined.append(&runs[1], &[]);
        combined.compact();
        for (i, f) in combined.frames.iter().enumerate() {
            let frame = combined.at(f.ms);
            assert_eq!(frame.party[0]["hp"], i % 128);
            if i >= 128 {
                assert!(frame.party[0].contains_key("saved_damage"));
            }
        }
    }

    #[test]
    fn empty_profiles_are_distinct_from_damaged_files_and_never_restorable() {
        let temp = library::tests::Temp::new();
        let dir = temp.0.join("checkpoints/legacy");
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("Profile_1.ob");
        let bad = dir.join("broken.ob");
        let start = 0xaabb1111u32;
        let end = 0xaabb2222u32;
        let mut bytes = vec![0; 16];
        bytes.extend([start, 3].into_iter().flat_map(u32::to_le_bytes));
        for name in [
            "HeroScoreData",
            "oCDtCurrentRunProfileData",
            "oCEntityPersistentDataContainer",
        ] {
            bytes.extend((name.len() as u32).to_le_bytes());
            bytes.extend(name.as_bytes());
            bytes.extend([0; 16]);
        }
        bytes.extend(
            [
                start, 1, start, 2, 0, end, start, 2, 0, end, start, 0, 5, end, end,
            ]
            .into_iter()
            .flat_map(u32::to_le_bytes),
        );
        std::fs::write(&profile, &bytes).unwrap();
        let mut index = Index::default();
        assert!(index.scan(&temp.0).unwrap().is_empty());
        assert!(!index.verified(&profile));
        let notice = index.warning().unwrap();
        assert!(notice.contains("without a playable chapter (1)"));
        assert!(!notice.contains("could not fully read"));

        // A nonempty container with missing level data is still an error.
        let offset = bytes.len() - 11 * 4;
        bytes[offset] = 1;
        std::fs::write(&bad, bytes).unwrap();
        assert!(index.scan(&temp.0).unwrap().is_empty());
        let mixed = index.warning().unwrap();
        assert!(mixed.contains("could not fully read (1)"));
        assert!(mixed.contains("broken.ob"));
        assert!(mixed.ends_with(&notice));
        std::fs::write(dir.join("summary.json"), "{}").unwrap();
        index.scan(&temp.0).unwrap();
        assert!(
            index
                .warning()
                .unwrap()
                .contains("could not fully read (2)")
        );
    }

    #[test]
    fn unreadable_archive_never_hides_a_healthy_raw_recording() {
        let tmp = library::tests::Temp::new();
        let raw = tmp.recordings().join("game.jsonl");
        let archive = raw.with_extension("jsonl.zst");
        let frame =
            br#"{"version":1,"elapsed_ms":1,"snapshot":{"status":"fresh","data":{"level":2}}}"#;
        std::fs::write(&raw, frame).unwrap();
        let mut index = Index::default();
        for bad in [
            vec![0, 1, 2],
            zstd::encode_all(&b"bad json\n"[..], 1).unwrap(),
            zstd::encode_all([frame.as_slice(), b"\n{}\n"].concat().as_slice(), 1).unwrap(),
        ] {
            std::fs::write(&archive, bad).unwrap();
            let runs = index.scan(&tmp.0).unwrap();
            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].file, raw);
            assert!(index.warning().is_some());
            assert!(!index.verified(&archive));
        }
        std::fs::write(&archive, zstd::encode_all(frame.as_slice(), 1).unwrap()).unwrap();
        let runs = index.scan(&tmp.0).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].file, archive);
        assert!(index.warning().is_none());
    }
    #[test]
    fn unreadable_recording_is_reported_and_retried_only_when_it_changes() {
        let temp = library::tests::Temp::new();
        let path = temp.recordings().join("broken.jsonl.zst");
        std::fs::write(&path, "incomplete").unwrap();
        let mut index = Index::default();
        assert!(index.scan(&temp.0).unwrap().is_empty());
        assert!(index.warning().unwrap().contains("broken.jsonl.zst"));
        index.files.get_mut(&path).unwrap().2 = Err("cached error".into());
        assert!(index.scan(&temp.0).unwrap().is_empty());
        assert!(index.warning().unwrap().ends_with("cached error"));

        let frame =
            br#"{"version":1,"elapsed_ms":0,"snapshot":{"status":"fresh","data":{"level":1}}}"#;
        std::fs::write(&path, zstd::encode_all(frame.as_slice(), 1).unwrap()).unwrap();
        assert_eq!(index.scan(&temp.0).unwrap().len(), 1);
        assert!(index.warning().is_none());
    }

    #[test]
    fn index_retries_partial_checkpoint_and_tracks_companion_and_summary() {
        use std::fs;
        let temp = library::tests::Temp::new();
        let dir = temp.0.join("checkpoints/save-test");
        fs::create_dir_all(&dir).unwrap();
        let bytes = crate::inventory::test_profile();
        let profile = dir.join("Profile_1.ob");
        let companion = vault::companion(&profile).unwrap();
        let meta = dir.join("summary.json");
        let summary = json!({"version":1,"profile":"Profile_1.ob","hash":blake3::hash(&bytes).to_hex().as_str(),"row":{}});
        fs::write(profile, &bytes).unwrap();
        fs::write(&meta, summary.to_string()).unwrap();
        let mut index = Index::default();
        assert!(index.scan(&temp.0).unwrap().is_empty());
        fs::write(&companion, &bytes).unwrap();
        assert_eq!(index.scan(&temp.0).unwrap().len(), 1);
        fs::write(&companion, b"incomplete").unwrap();
        assert!(index.scan(&temp.0).unwrap().is_empty());
        fs::write(&companion, &bytes).unwrap();
        assert_eq!(index.scan(&temp.0).unwrap().len(), 1);
        fs::write(meta, b"{}").unwrap();
        assert!(index.scan(&temp.0).unwrap().is_empty());
    }
}
