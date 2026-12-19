mod chapters;
mod recovery;
mod timing;
use crate::{Event, Result, Snapshot, coach::Row, heroes, items, library, vault};
use chrono::{DateTime, Local};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    io::BufRead,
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
    if let Some(items) = r.get("item_stacks").and_then(Value::as_object) {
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
    pub party: Vec<Row>,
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
    pub fn at(&self, ms: u64) -> &Frame {
        &self.frames[self
            .frames
            .partition_point(|f| f.ms <= ms)
            .saturating_sub(1)]
    }
    pub fn last(&self) -> &Row {
        &self.frames.last().unwrap().party[0]
    }
    fn mark(&mut self, ms: u64, kind: Kind, label: String) {
        self.marks.push(Mark { ms, kind, label });
    }
    fn observe(&mut self, frame: Frame) {
        let ms = frame.ms;
        let r = &frame.party[0];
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
            for (field, label) in [
                (
                    "deathdoor_hero_count",
                    if num(r, "hero_count") == Some(1) {
                        "Entered Death’s Door"
                    } else {
                        "Party member entered Death’s Door"
                    },
                ),
                ("hero_deaths", "Hero death"),
                ("hero_revives", "Hero revived"),
                ("altar_revives", "Altar revival"),
            ] {
                if let (Some(a), Some(b)) = (num(prev, field), num(r, field))
                    && b > a
                {
                    changes.push((Kind::Loss, label.into()));
                }
            }
            if let Some(lvl) = num(r, "level")
                && num(prev, "level").is_some_and(|l| l < lvl)
            {
                changes.push((Kind::Level, format!("Reached level {lvl}")));
            }
            if let (Some(a), Some(b)) = (num(prev, "token_revives"), num(r, "token_revives"))
                && b > a
            {
                changes.push((Kind::Loss, "Feather revival".into()));
            } else if let Some(n) = num(r, "revives")
                && num(prev, "revives").is_some_and(|old| n < old)
            {
                changes.push((Kind::Loss, format!("Feathers remaining · {n}")));
            }
            if text(r, "held_talents") != text(prev, "held_talents")
                || text(r, "talent_tiers") != text(prev, "talent_tiers")
            {
                let before = talents(prev);
                for (name, tier) in talents(r) {
                    match before.iter().find(|t| t.0 == name) {
                        Some(t) if t.1 != tier => {
                            changes.push((Kind::Talent, format!("{name} · {tier}")))
                        }
                        None => changes.push((Kind::Talent, format!("Learned {name}"))),
                        _ => (),
                    }
                }
            }
            // Confirming a form can restore saved stacks without a new grant.
            let restored = r.contains_key("transformed_hero")
                && text(r, "inventory_status") == "reconciled"
                && text(prev, "inventory_status") == "registration_mismatch";
            if r.get("grant_totals") != prev.get("grant_totals")
                || (!restored && r.get("item_stacks") != prev.get("item_stacks"))
            {
                let before = stacks(prev);
                for (id, n) in stacks(r) {
                    let was = before.get(&id).copied().unwrap_or_default();
                    if n > was {
                        changes.push((Kind::Item, format!("{} ×{n}", items::name(&id))));
                    }
                }
            }
        }
        if !frame.offers.is_empty() && last.is_none_or(|f| f.offers != frame.offers) {
            changes.push((Kind::Choice, format!("Choice · {}", frame.offers)));
        }
        if frame.gap && last.is_none_or(|f| !f.gap) {
            changes.push((Kind::Gap, "Recording paused".into()));
        }
        for (kind, label) in changes {
            self.mark(ms, kind, label);
        }
        self.frames.push(frame);
    }
}

fn snapshot(mut row: Row, ms: u64) -> Frame {
    if !row.contains_key("hero_name") {
        heroes::annotate(&mut row);
    }
    let others = row.remove("party_rows");
    let offers = if let Some(shop) = items::shop_offers(&row) {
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
    } else {
        String::new()
    };
    let advice = if offers.is_empty() {
        String::new()
    } else {
        crate::hud::advice(&Snapshot::Fresh(row.clone()))
            .map(|(name, detail)| format!("{name}   {detail}"))
            .unwrap_or_default()
    };
    // Keep only review fields after computing advice. The recording retains the full sample.
    row.retain(|k, _| {
        matches!(
            k.as_str(),
            "chapter"
                | "game_difficulty"
                | "run_modifiers"
                | "level"
                | "hero_rank"
                | "hp"
                | "max_hp"
                | "armor"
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
                | "inventory_status"
                | "active_items"
                | "grant_totals"
                | "grant_history"
                | "saved_damage"
                | "checkpoint_play_ms"
                | "checkpoint_damage"
                | "damage"
                | "unknown_target_damage"
                | "scenery_damage"
        ) || ["party_", "dealt_", "enemy_damage_"]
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
        for i in 1..=3 {
            let prefix = format!("party_{i}_");
            let mut peer: Row = party[0]
                .iter()
                .filter_map(|(k, v)| Some((k.strip_prefix(&prefix)?.to_owned(), v.clone())))
                .collect();
            if let Some(Value::String(label)) = peer.remove("label") {
                peer.insert("hero_name".into(), label.into());
                peer.insert("peer_partial".into(), true.into());
                party.push(peer);
            }
        }
    }
    Frame {
        ms,
        party,
        gap: false,
        offers,
        advice,
    }
}

fn load(path: &Path, modified: SystemTime) -> Result<Vec<Arc<Run>>> {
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
        let row = vault::describe(path)?;
        run.result = if id.starts_with("undo-") {
            "Recovery"
        } else {
            "Saved"
        }
        .into();
        run.save = Some(blake3::hash(&std::fs::read(path)?).to_hex().to_string());
        run.frames.push(snapshot(row, 0));
        return Ok(vec![Arc::new(run)]);
    }
    let mut runs = Vec::new();
    let mut current: Option<Run> = None;
    let mut timer = timing::Clock::default();
    let mut forms = heroes::Transfiguration::default();
    let mut solo = heroes::Solo::default();
    let mut recovery = recovery::Build::default();
    let mut end = 0;
    let mut last_boss = None;
    let mut size = 0;
    for line in library::reader(path)?.lines() {
        let line = line?;
        size += line.len();
        if size > 512 << 20 {
            return Err("Recording exceeds 512 MiB".into());
        }
        let Ok(ev) = serde_json::from_str::<Event>(&line) else {
            continue;
        };
        if ev.version != 1 || ev.elapsed_ms < end {
            continue;
        }
        end = ev.elapsed_ms;
        let Snapshot::Fresh(mut row) = ev.snapshot else {
            if let Some(run) = &mut current
                && let Some(last) = run.frames.last()
                && !last.gap
            {
                run.observe(Frame {
                    ms: end - run.offset,
                    party: last.party.clone(),
                    gap: true,
                    offers: String::new(),
                    advice: String::new(),
                });
            }
            continue;
        };
        if row.contains_key("hero_controllers") {
            heroes::annotate(&mut row);
        }
        forms.observe(&mut row);
        solo.observe(&mut row);
        if let Some(serial) = library::continuity::boss(&row) {
            let chapter = num(&row, "chapter");
            if last_boss.is_none_or(|(seen, _)| seen != serial) {
                last_boss = Some((serial, chapter));
            }
            if last_boss == Some((serial, chapter)) {
                row.insert("chapter_boss".into(), true.into());
            }
        }
        let status = text(&row, "buddy_status");
        if !status.is_empty() {
            if let Some(mut run) = current.take() {
                // Stop at the last gameplay sample, before the loading screen.
                if run.frames.last().is_some_and(|f| f.gap) {
                    run.frames.pop();
                    run.marks.pop_if(|m| m.kind == Kind::Gap);
                }
                if status == "ready"
                    && let Some(hash) = row.get("recording_save")
                {
                    run.frames.last_mut().unwrap().party[0]
                        .insert("recording_save".into(), hash.clone());
                }
                let chapter = num(run.last(), "chapter");
                run.result = match status {
                    "ready" if text(&row, "run_outcome") == "defeat" => "Defeat",
                    "ready" if text(&row, "run_outcome") == "finished" => "Finished",
                    "ready"
                        if matches!(chapter, Some(2 | 3))
                            && text(&row, "run_outcome") == "victory" =>
                    {
                        "Victory"
                    }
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
                std::mem::take(&mut timer).finish(&mut run);
                run.wall_ms = end - run.offset;
                runs.push(run);
            }
            continue;
        }
        if !row.contains_key("level") && !row.contains_key("hp") {
            continue;
        }
        if current
            .as_ref()
            .is_some_and(|r| library::restarted(r.last(), &row))
        {
            let mut run = current.take().unwrap();
            std::mem::take(&mut timer).finish(&mut run);
            runs.push(run);
        }
        let run = current.get_or_insert_with(|| base(end));
        timer.record(end - run.offset, &row);
        if !row.contains_key("item_stacks") {
            forms.reconcile(&mut row);
        } else if hero(&row) == "Sun Wukong" {
            // Validate future carry-over independently of recorded stacks.
            forms.reconcile(&mut row.clone());
        }
        recovery.update(&mut row);
        run.observe(snapshot(row, end - run.offset));
    }
    if let Some(mut run) = current {
        timer.finish(&mut run);
        runs.push(run);
    }
    let start = modified
        .checked_sub(std::time::Duration::from_millis(end))
        .unwrap_or(modified);
    Ok(runs
        .into_iter()
        .map(|mut run| {
            run.when = start
                .checked_add(std::time::Duration::from_millis(run.offset))
                .unwrap_or(modified)
                .into();
            Arc::new(run)
        })
        .collect())
}

type FileStamp = (SystemTime, u64);
type Cached = (FileStamp, [Option<FileStamp>; 2], Vec<Arc<Run>>);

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

    pub fn scan(&mut self, root: &Path) -> Result<Vec<Arc<Run>>> {
        let mut paths = Vec::new();
        if self.all_devices {
            super::source::recordings(root, &mut paths);
            self.aliases.prune(&mut paths);
        } else {
            super::source::collect(root, 4, &mut paths)?;
        }
        let count = self.files.len();
        self.files.retain(|p, _| paths.contains(p));
        if self.files.len() != count {
            self.grouped = None;
        }
        for p in paths {
            let Ok(m) = p.metadata() else { continue };
            let time = m.modified()?;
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
            match load(&p, time) {
                Ok(mut records) => {
                    if self.all_devices {
                        // Hosts can use the same filename for unrelated sessions.
                        let folder = p.strip_prefix(root)?.parent().unwrap().display();
                        #[cfg(windows)]
                        let folder = folder.to_string().replace('\\', "/");
                        for run in &mut records {
                            let run = Arc::make_mut(run);
                            run.id = format!("{folder}/{}", run.id);
                            run.parts[0].clone_from(&run.id);
                        }
                    }
                    self.files.insert(p, (stamp, deps, records));
                }
                Err(_) => {
                    self.files.remove(&p);
                }
            }
        }
        if let Some(list) = &self.grouped {
            return Ok(list.clone());
        }
        let list = self
            .files
            .values()
            .flat_map(|v| v.2.iter().cloned())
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
        std::fs::write(tmp.0.join("clock.jsonl"), body).unwrap();
        Index::default().scan(&tmp.0).unwrap().remove(0)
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
        let frame = snapshot(row.as_object().unwrap().clone(), 0);
        assert_eq!(frame.offers, "Star Fragment");
        assert!(frame.advice.contains("~45 shards · 3 left"));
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
        std::fs::write(tmp.0.join("menu.jsonl"), body).unwrap();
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
        let p = tmp.0.join("recovered-test.jsonl");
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
        let path = tmp.0.join("recovered.jsonl");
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
        let path = tmp.0.join("test.jsonl");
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
        let ally = r.at(2000).row(1).unwrap();
        assert_eq!(ally["enemy_damage_power"], 77);
        assert!(stacks(ally).is_empty());
        assert!(r.marks.iter().any(|m| m.kind == Kind::Level));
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
