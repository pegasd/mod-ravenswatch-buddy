mod files;
mod markers;
mod native;
mod signals;
use super::Panel;
use crate::{
    Result, Snapshot,
    coach::{AdviceKind, Row},
    combat, events, heroes, item_coach, items, library,
};
pub(crate) use files::run;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::BufRead,
};

#[derive(Default, Serialize)]
struct Report {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    marker_events: BTreeMap<&'static str, usize>,
    frames: usize,
    fresh: usize,
    signals: BTreeSet<&'static str>,
    advice_frames: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    menus: Vec<MenuRead>,
    star_spends: usize,
    selections: usize,
    inventory_picks: usize,
    inventory_compared: usize,
    inventory_followed: usize,
    compared: usize,
    picked_suggestion: usize,
    absent_at_confirmation: usize,
    unchanged_after_spend: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    first_inventory_gap: BTreeMap<String, signals::InventoryGap>,
    inventory_frames: BTreeMap<String, usize>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    inventory_probe_frames: BTreeMap<&'static str, usize>,
    runs: Vec<Run>,
    failures: BTreeSet<String>,
    warnings: BTreeSet<String>,
}

#[derive(Serialize)]
struct Run {
    outcome: &'static str,
    damage: Option<f64>,
    since_resume: bool,
    verified_total: Option<f64>,
}

fn text<'a>(row: &'a Row, key: &str) -> Option<&'a str> {
    row.get(key)?.as_str()
}

fn number(row: &Row, key: &str) -> Option<u64> {
    row.get(key)?.as_u64()
}

fn cards(row: &Row) -> Vec<String> {
    if let Some(offers) = items::shop_offers(row) {
        return offers
            .into_iter()
            .map(|id| items::name(id).to_owned())
            .collect();
    }
    if number(row, "skill_menu") == Some(1) {
        let (prefix, count) = if let Some(count) = number(row, "offer_count") {
            ("offer", count)
        } else {
            ("candidate", number(row, "candidate_count").unwrap_or(4))
        };
        if !(1..=6).contains(&count) {
            return vec![];
        }
        (1..=count)
            .map(|i| {
                text(row, &format!("{prefix}_{i}"))
                    .and_then(|id| heroes::display(row, id))
                    .map(str::to_owned)
            })
            .collect::<Option<_>>()
            .unwrap_or_default()
    } else {
        item_coach::verified_ids(row)
            .unwrap_or_default()
            .iter()
            .map(|id| items::name(id).to_owned())
            .collect()
    }
}

// Use the same names that reach the HUD. A build target or an unlock is not a pick.
fn suggestions(panel: &Panel, offered: &[String]) -> Vec<String> {
    let name = panel.wording().name;
    match panel.kind {
        AdviceKind::Slot(slot) => {
            if slot == 0 || offered.get(slot - 1).map(String::as_str) != Some(name) {
                return vec![format!("invalid slot {slot} ({name})")];
            }
            vec![name.into()]
        }
        AdviceKind::Suggested => vec![name.into()],
        AdviceKind::Action | AdviceKind::Reroll => vec![name.trim_start_matches("Or keep ").into()],
        AdviceKind::Equal => {
            if let Some(pair) = &panel.pair {
                return pair.iter().map(|card| card.name.clone()).collect();
            }
            if let Some(slots) = panel.detail.strip_prefix("Slots ") {
                return slots
                    .split(", ")
                    .map(|slot| {
                        slot.parse::<usize>()
                            .ok()
                            .and_then(|n| n.checked_sub(1))
                            .and_then(|i| offered.get(i))
                            .cloned()
                            .unwrap_or_else(|| format!("invalid slot {slot}"))
                    })
                    .collect();
            }
            panel.detail.split("  /  ").map(str::to_owned).collect()
        }
        AdviceKind::Info
        | AdviceKind::Reminder
        | AdviceKind::Unlocked
        | AdviceKind::OfferedTalent
        | AdviceKind::Available
        | AdviceKind::Preview => Vec::new(),
    }
}

#[derive(Default)]
struct Menu {
    stars: Option<u64>,
    waiting: bool,
    repeated_advice: bool,
    offers: Vec<String>,
    advice: Vec<String>,
    proposals: Vec<String>,
    expected: Option<u64>,
    selected: Option<String>,
    finished: bool,
    gap: bool,
}

impl Menu {
    fn sample(
        &mut self,
        row: &Row,
        offered: Vec<String>,
        advice: Vec<String>,
        report: &mut Report,
    ) {
        if self.finished || row.get("selection_blocked") == Some(&Value::Bool(true)) {
            return;
        }
        if let Some(current) = number(row, "rerolls") {
            if self.stars.is_some_and(|prev| current < prev) {
                report.star_spends += 1;
                self.waiting = true;
            }
            self.stars = Some(current);
        }
        if !offered.is_empty() && offered != self.offers {
            self.waiting = false;
            self.offers = offered;
        }
        if self.waiting && !advice.is_empty() && !self.repeated_advice {
            self.repeated_advice = true;
            report.unchanged_after_spend += 1;
        }
        self.advice = advice;
    }

    fn compare(self, serial: u64, report: &mut Report) {
        let complete = !self.gap
            && !self.advice.is_empty()
            && self
                .expected
                .is_none_or(|n| n == self.proposals.len() as u64)
            && self
                .selected
                .as_ref()
                .is_some_and(|pick| self.proposals.contains(pick));
        // A repeated roll can be legitimate. Prefer the actual confirmation when available.
        if self.repeated_advice && !(complete && self.waiting) {
            report.warnings.insert(format!(
                "menu {serial} advice shown on unchanged cards after Star spend"
            ));
        }
        if !complete {
            return;
        }
        // Preserve stale-card warnings but exclude impossible picks from agreement rates.
        let absent = self
            .advice
            .iter()
            .any(|name| !self.proposals.contains(name));
        if absent {
            report.absent_at_confirmation += 1;
        } else {
            report.compared += 1;
            if self
                .selected
                .is_some_and(|pick| self.advice.contains(&pick))
            {
                report.picked_suggestion += 1;
            }
        }
        for name in &self.advice {
            if !self.proposals.contains(name) {
                let reason = if self.waiting {
                    "unchanged cards after Star spend, "
                } else {
                    ""
                };
                report.warnings.insert(format!(
                    "menu {serial} {reason}last suggestion {name} absent at confirmation ({})",
                    self.proposals.join(" / ")
                ));
            }
        }
    }
}

#[derive(Default)]
struct Replay {
    finale: combat::RecordedFinish,
    report: Report,
    menus: BTreeMap<u64, Menu>,
    last_event: u64,
    previous: Option<Row>,
    legacy_reload: u64,
}

impl Replay {
    fn flush(&mut self) {
        for (serial, menu) in std::mem::take(&mut self.menus) {
            menu.compare(serial, &mut self.report);
        }
    }

    fn finish(&mut self, status: &str) {
        self.flush();
        self.finale = Default::default();
        self.legacy_reload = 0;
        let Some(row) = self.previous.take() else {
            return;
        };
        let outcome = match status {
            "defeat" => "defeat",
            "victory" => "victory",
            "finished" => "finished",
            _ => "unknown",
        };
        let total = combat::damage_totals(&row);
        let damage = row.contains_key("combat_run").then_some(total.combined);
        // An inventory removal changes grant_history but leaves resume_chapter intact.
        let since_resume = damage.is_some()
            && text(&row, "bridge_provider") != Some("native")
            && total.saved.is_none()
            && (text(&row, "grant_history") == Some("resumed")
                || number(&row, "resume_chapter").is_some());
        let verified_total = damage.and(total.verified).filter(|_| !since_resume);
        if damage.is_some()
            && row.contains_key("damage")
            && !combat::missing_counter(&row)
            && verified_total.is_none()
            && !since_resume
        {
            self.report.warnings.insert(format!(
                "run {} game damage disagrees with tracked total",
                self.report.runs.len() + 1
            ));
        }
        self.report.runs.push(Run {
            outcome,
            damage,
            since_resume,
            verified_total,
        });
    }

    fn observe_inventory_pick(&mut self, row: &Row) {
        let Some(prev) = &self.previous else { return };
        let Some(menu) = number(prev, "selection_serial").and_then(|id| self.menus.get_mut(&id))
        else {
            return;
        };
        if menu.finished || menu.gap || menu.waiting {
            return;
        }
        if let Some(name) = native::pick(prev, row) {
            menu.finished = true;
            self.report.inventory_picks += 1;
            if !menu.advice.is_empty() {
                self.report.inventory_compared += 1;
                self.report.inventory_followed += usize::from(menu.advice.contains(&name));
            }
        }
    }

    fn observe_choices(&mut self, row: &Row) {
        let latest = crate::telemetry::slots(row)
            .filter_map(|s| s.number("serial"))
            .max();
        if latest.is_some_and(|n| n < self.last_event) {
            self.flush();
            self.last_event = 0;
        }
        for choice in crate::telemetry::choices(row) {
            let serial = choice.serial;
            let event = choice.event;
            let choice = choice.fields;
            if serial <= self.last_event {
                continue;
            }
            if self.last_event != 0 && serial - self.last_event > 1 {
                for menu in self.menus.values_mut().filter(|m| m.selected.is_none()) {
                    menu.gap = true;
                }
            }
            self.last_event = serial;
            // Bus confirmations lack a player ID. A local menu serial is not ownership.
            if crate::coach::party(row) && event != "ui:close" {
                continue;
            }
            let selected = matches!(event, "skill_selected" | "object_selected");
            if selected {
                self.report.selections += 1;
            }
            if !matches!(
                event,
                "skill_proposed"
                    | "skill_selected"
                    | "object_proposed"
                    | "object_selected"
                    | "ui:close"
            ) {
                continue;
            }
            let Some(owner) = choice.number("screen_serial") else {
                continue;
            };
            let menu = self.menus.entry(owner).or_default();
            let name = match event {
                "skill_proposed" | "skill_selected" => {
                    menu.expected = choice.number("skill_count").or(menu.expected);
                    choice
                        .text("skill_name")
                        .and_then(|id| heroes::display(row, id))
                }
                "object_proposed" | "object_selected" => {
                    choice.text("object_name").map(items::name)
                }
                "ui:close" if choice.text("class") == Some("SelectionMenu") => {
                    menu.finished = true;
                    continue;
                }
                _ => continue,
            };
            // Analytics arrive during confirmation. Never score a post-click sample.
            menu.finished = true;
            let Some(name) = name else {
                menu.gap = true;
                continue;
            };
            if selected {
                menu.selected = Some(name.into());
            } else {
                menu.proposals.push(name.into());
            }
        }
    }

    // Recognize older chapter reloads for diagnostics only. Never restore inventory here.
    fn legacy_chapter_reload(&mut self, row: &Row) -> bool {
        if row.contains_key("chapter_registrations")
            || text(row, "grant_history") != Some("first_chapter")
            || number(row, "item_registrations_unknown") != Some(0)
        {
            return false;
        }
        let Some(grants) = text(row, "grant_totals").filter(|s| !s.is_empty()) else {
            return false;
        };
        let count = grants.split('|').try_fold(0_u64, |sum, pair| {
            sum.checked_add(pair.split_once('=')?.1.parse().ok()?)
        });
        let (Some(count), Some(calls), Some(flagged)) = (
            count,
            number(row, "item_registrations"),
            number(row, "item_registrations_flagged"),
        ) else {
            return false;
        };
        let types = grants.split('|').count() as u64;
        if let Some(prev) = &self.previous {
            let change = |key| number(row, key)?.checked_sub(number(prev, key)?);
            if change("chapter") == Some(1)
                && text(prev, "grant_totals") == Some(grants)
                && number(prev, "item_registrations_unknown") == Some(0)
                && number(prev, "item_registrations") == count.checked_add(self.legacy_reload)
                && change("item_registrations") == Some(types)
                && change("item_registrations_flagged") == Some(types)
            {
                self.legacy_reload += types;
            }
        }
        self.legacy_reload > 0
            && calls.checked_sub(self.legacy_reload) == Some(count)
            && flagged >= self.legacy_reload
            && flagged <= calls
    }

    fn check(&mut self, row: &Row, elapsed: u64) {
        if let Some(probe) = crate::inventory::probe::read(row) {
            *self
                .report
                .inventory_probe_frames
                .entry(probe.compare(row))
                .or_default() += 1;
        }
        if let Some(status) = text(row, "inventory_status") {
            let recovered = signals::recovered_partial(row);
            let status = if recovered {
                "recovered_partial"
            } else if status == "registration_mismatch" && self.legacy_chapter_reload(row) {
                "legacy_chapter_reload"
            } else {
                status
            };
            let report = &mut self.report;
            *report
                .inventory_frames
                .entry(status.to_owned())
                .or_default() += 1;
            if matches!(
                status,
                "owner_unavailable" | "registration_mismatch" | "invalid"
            ) && !report.first_inventory_gap.contains_key(status)
            {
                report
                    .first_inventory_gap
                    .insert(status.into(), signals::InventoryGap::new(row, elapsed));
            }
            if status == "owner_unavailable" {
                report
                    .warnings
                    .insert("Inventory counters unavailable during Transfiguration".into());
            }
            if matches!(status, "invalid" | "registration_mismatch") {
                let context = if status == "registration_mismatch"
                    && heroes::identify(row).and_then(|hero| hero.held_ultimate(row))
                        == Some("Transfiguration")
                {
                    " with Transfiguration equipped"
                } else {
                    ""
                };
                report
                    .warnings
                    .insert(format!("inventory {status}{context}"));
            }
            if status != "reconciled"
                && !recovered
                && (text(row, "active_items").is_some_and(|s| !s.is_empty())
                    || row
                        .get("item_stacks")
                        .and_then(Value::as_object)
                        .is_some_and(|m| !m.is_empty()))
            {
                if row.contains_key("grant_totals") {
                    report
                        .failures
                        .insert(format!("inventory exposed while {status}"));
                } else {
                    report
                        .warnings
                        .insert(format!("legacy inventory exposed while {status}"));
                }
            }
        }
        let report = &mut self.report;
        let Some(panel) = Panel::for_row(row) else {
            return;
        };
        let serial = number(row, "selection_serial");
        let offered = cards(row);
        let advice = suggestions(&panel, &offered);
        if !advice.is_empty() {
            report.advice_frames += 1;
            for name in &advice {
                if !offered.contains(name)
                    || text(row, "stock_probe_status") == Some("awaiting_reroll")
                    || row.get("selection_blocked") == Some(&Value::Bool(true))
                {
                    report
                        .failures
                        .insert(format!("{elapsed}ms unsupported suggestion {name}"));
                }
            }
        }
        if let Some(id) = serial {
            self.menus
                .entry(id)
                .or_default()
                .sample(row, offered, advice, report);
        }
    }
}

#[derive(Serialize)]
struct MenuRead {
    kind: &'static str,
    opened_ms: u64,
    confirmed_ms: Option<u64>,
    last_wait: Option<String>,
}

fn menu_read(
    row: &Row,
    elapsed: u64,
    active: &mut Option<(&'static str, Option<u64>)>,
    reads: &mut Vec<MenuRead>,
) {
    let (kind, ready) = if text(row, "bridge_provider") != Some("native") {
        *active = None;
        return;
    } else if text(row, "selection_kind") == Some("refugee") {
        ("dialogue", row.contains_key("selection_context"))
    } else if number(row, "shop") == Some(1) {
        ("shop", row.contains_key("shop_slots"))
    } else if number(row, "skill_menu") == Some(1) {
        (
            "talent",
            row.contains_key("offer_count")
                || (row.contains_key("candidate_count")
                    && text(row, "candidate_source") != Some("starter_roster")),
        )
    } else if number(row, "item_menu") == Some(1) {
        ("item", row.contains_key("stock_probe"))
    } else {
        *active = None;
        return;
    };
    // Count missing local reads too. This measures availability, never ownership of a grant.
    let ready = ready
        && row.get("selection_blocked") != Some(&true.into())
        && (!crate::coach::party(row)
            || crate::party::local_menu(row)
            || (kind == "talent"
                && row.contains_key("offer_count")
                && !row.contains_key("local_menu")));
    let key = Some((kind, number(row, "selection_serial")));
    if *active != key {
        reads.push(MenuRead {
            kind,
            opened_ms: elapsed,
            confirmed_ms: None,
            last_wait: None,
        });
        *active = key;
    }
    if let Some(read) = reads.last_mut()
        && read.confirmed_ms.is_none()
    {
        if ready {
            // The first recorded frame already includes time spent scanning.
            if let Some(discovery) = number(row, "menu_discovery_ms") {
                read.opened_ms = read.opened_ms.min(elapsed.saturating_sub(discovery));
            }
            read.confirmed_ms = elapsed.checked_sub(read.opened_ms);
        } else {
            read.last_wait = text(row, "menu_wait").map(str::to_owned);
        }
    }
}

#[test]
fn menu_confirmation_uses_recording_time_and_resets_on_reopen() {
    let mut reads = Vec::new();
    let mut active = None;
    for (time, serial, ready) in [
        (12, 1, false),
        (62, 1, true),
        (70, 1, true),
        (100, 2, false),
    ] {
        let mut r = serde_json::json!({"bridge_provider":"native","shop":1,"selection_serial":serial,"menu_wait":"confirming"});
        if ready {
            r["shop_slots"] = "sample".into();
        }
        menu_read(r.as_object().unwrap(), time, &mut active, &mut reads);
    }
    assert_eq!(reads.len(), 2);
    assert_eq!(reads[0].confirmed_ms, Some(50));
    assert_eq!(reads[1].confirmed_ms, None);
    assert_eq!(reads[1].last_wait.as_deref(), Some("confirming"));
}

#[test]
fn menu_timing_includes_the_first_scan_only_once() {
    let mut reads = Vec::new();
    let mut active = None;
    for elapsed in [518731, 518932, 519182] {
        let mut row =
            serde_json::json!({"bridge_provider":"native","item_menu":1,"selection_serial":7});
        if elapsed > 518731 {
            row["stock_probe"] = "confirmed".into();
            row["menu_discovery_ms"] = 220.into();
        }
        menu_read(row.as_object().unwrap(), elapsed, &mut active, &mut reads);
    }
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].opened_ms, 518712);
    assert_eq!(reads[0].confirmed_ms, Some(220));
}

#[test]
fn party_timing_counts_misses_and_waits_for_the_actual_hand() {
    let mut reads = Vec::new();
    let mut active = None;
    let mut r = serde_json::json!({"bridge_provider":"native","game_build":"verified","hero_count":2,"game_session_size":2,"local_confirmed":true,
        "skill_menu":1,"selection_serial":1,"candidate_source":"starter_roster","candidate_count":4});
    menu_read(r.as_object().unwrap(), 0, &mut active, &mut reads);
    r.as_object_mut().unwrap().remove("candidate_source");
    r["local_menu"] = true.into();
    menu_read(r.as_object().unwrap(), 26, &mut active, &mut reads);
    r["selection_serial"] = 2.into();
    r["skill_menu"] = 0.into();
    r["item_menu"] = 1.into();
    r["local_menu"] = false.into();
    r["stock_probe"] = "stale".into();
    menu_read(r.as_object().unwrap(), 200, &mut active, &mut reads);
    assert_eq!(reads.len(), 2);
    assert_eq!(reads[0].confirmed_ms, Some(26));
    assert_eq!(reads[1].confirmed_ms, None);
}

fn audit(input: impl BufRead) -> Result<Report> {
    let mut markers = markers::Markers::default();
    let mut active_menu = None;
    let mut replay = Replay::default();
    let mut player = heroes::Player::default();
    for event in events(input) {
        let event = event?;
        replay.report.frames += 1;
        let Snapshot::Fresh(mut row) = event.snapshot else {
            active_menu = None;
            player.gap(&event.snapshot);
            replay.finale.gap();
            replay.flush();
            continue;
        };
        replay.report.fresh += 1;
        if text(&row, "bridge_provider") == Some("native")
            && replay
                .previous
                .as_ref()
                .is_some_and(|prev| number(prev, "chapter") != number(&row, "chapter"))
        {
            replay.flush();
            active_menu = None;
        }
        menu_read(
            &row,
            event.elapsed_ms,
            &mut active_menu,
            &mut replay.report.menus,
        );
        player.observe(&mut row);
        markers.observe(&row, &mut replay.report.marker_events);
        signals::observe(&row, &mut replay.report.signals);
        if combat::missing_counter(&row) {
            replay.report.signals.insert("unavailable_damage_counter");
        }
        if let Some(status) = text(&row, "buddy_status") {
            replay.finish(if replay.finale.recovered_defeat(&row) {
                "defeat"
            } else if replay.finale.recovered_victory(&row) {
                "victory"
            } else if status == "ready" {
                text(&row, "run_outcome").unwrap_or("")
            } else {
                status
            });
            continue;
        }
        if let Some(prev) = &replay.previous {
            if library::restarted(prev, &row) {
                replay.finish("");
            } else if row.contains_key("combat_run") {
                for (key, value) in prev {
                    if (key.starts_with("dealt_")
                        || key.starts_with("enemy_damage_")
                        || key.starts_with("enemy_hits_"))
                        && let (Some(a), Some(b)) =
                            (value.as_f64(), row.get(key).and_then(Value::as_f64))
                        && a > b
                    {
                        replay
                            .report
                            .warnings
                            .insert(format!("{}ms {key} fell from {a} to {b}", event.elapsed_ms));
                    }
                }
            }
        }
        player.reconcile(&mut row);
        replay.finale.observe(&row);
        replay.observe_inventory_pick(&row);
        replay.observe_choices(&row);
        replay.check(&row, event.elapsed_ms);
        replay.previous = Some(row);
    }
    replay.finish("");
    if replay.report.frames == 0 {
        return Err("empty recording".into());
    }
    Ok(replay.report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(rows: &[Value]) -> Report {
        let input = rows
            .iter()
            .enumerate()
            .map(|(i, data)| {
                let snapshot = if data.is_null() {
                    json!({"status":"inactive"})
                } else {
                    json!({"status":"fresh","data":data})
                };
                json!({"elapsed_ms":i,"version":1,"snapshot":snapshot}).to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        audit(input.as_bytes()).unwrap()
    }

    #[test]
    fn inventory_probe_compares_against_verified_copies_without_repairing_gaps() {
        let mut frame = json!({"hero_count":1,"game_session_size":1,
            "hero_name":"Pied Piper","level":9,"chapter":2,"grant_history":"resumed",
            "grant_observer":true,"checkpoint_items":{"Reduce_Primary_CD":2,"Damage_Power":3},
            "grant_totals":"Reduce_All_DS_Price=1","item_registrations":1,
            "inventory_probe_status":"sampled"});
        for (probe, expected) in [
            (
                "Damage_Power=3|Reduce_All_DS_Price=1|Reduce_Primary_CD=2",
                "matches_stacks",
            ),
            (
                "Damage_Power=1|Reduce_All_DS_Price=0|Reduce_Primary_CD=2",
                "different_values",
            ),
            (
                "Damage_Power=?|Reduce_All_DS_Price=1|Reduce_Primary_CD=2",
                "missing_values",
            ),
            ("Damage_Power=3|Reduce_All_DS_Price=1", "different_objects"),
            ("Damage_Power=3|Damage_Power=1", "invalid"),
            ("Damage_Power=999", "invalid"),
            ("Unknown=1", "invalid"),
        ] {
            frame["inventory_probe"] = json!(probe);
            let report = check(&[frame.clone()]);
            assert_eq!(report.inventory_probe_frames[expected], 1);
            assert_eq!(report.inventory_frames["reconciled"], 1);
            assert!(report.failures.is_empty() && report.warnings.is_empty());
        }
        let mut resumed = frame.clone();
        resumed["item_registrations"] = json!(16);
        resumed["inventory_probe"] =
            json!("Damage_Power=3|Reduce_All_DS_Price=1|Reduce_Primary_CD=2");
        let report = check(&[resumed.clone()]);
        assert_eq!(report.inventory_probe_frames["matches_resumed_grants"], 1);
        assert_eq!(report.inventory_frames["registration_mismatch"], 1);
        assert!(report.failures.is_empty());
        resumed["inventory_probe"] = json!("Damage_Power=3");
        assert_eq!(
            check(&[resumed.clone()]).inventory_probe_frames["differs_from_resumed_grants"],
            1
        );
        resumed["party_run"] = json!(true);
        let party = check(&[resumed]);
        assert_eq!(party.inventory_probe_frames["no_reference"], 1);
        assert_eq!(party.inventory_frames["partial"], 1);
        frame["inventory_probe"] = json!("Reduce_All_DS_Price=1");
        frame["grant_history"] = json!("first_chapter");
        assert_eq!(
            check(&[frame.clone()]).inventory_probe_frames["matches_singletons"],
            1
        );
        frame["grant_history"] = json!("removal");
        let report = check(&[frame]);
        assert_eq!(report.inventory_probe_frames["no_reference"], 1);
        assert_eq!(report.inventory_frames["removal"], 1);
        assert!(report.failures.is_empty());
    }

    #[test]
    fn coverage_requires_observations_and_ignores_duplicate_samples() {
        let shop = json!({"selection_screen":"SandmanMenu", "shop_slots_status":"sampled","shop_slots":"a=0|b=1|c=0|d=0|e=0|f=0"});
        let roll = json!({"selection_screen":"SelectionMenu","roll_index":2,"roll_stars_before":2,"roll_stars_after":2,"roll_cost_probe":1});
        let empty = json!({"hero_count":0,"shield_amount":0,"roll_index":2,"roll_cost_probe":1,"selection_screen":"SelectionMenu"});
        let report = check(&[
            empty,
            shop.clone(),
            shop,
            roll,
            json!({"buddy_status":"defeat","chapter_reports":1}),
        ]);
        assert_eq!(
            report.signals,
            BTreeSet::from([
                "six_shop_slots",
                "sold_shop_slot",
                "replacement_same_stars",
                "chapter_reports"
            ])
        );
    }

    fn chest(stars: u64, item: &str) -> Value {
        json!({"selection_kind":"item_or_reward","selection_serial":4,
          "selection_screen":"SelectionMenu","item_menu":1,
          "stock_sources":"owner_resource","stock_probe":item,"rerolls":stars})
    }

    #[test]
    fn native_picks_require_one_prompt_matching_inventory_change() {
        let mut open = chest(5, "Dash_Apply_Vulnerable");
        open.as_object_mut().unwrap().extend(json!({"hero_name":"Melusine","bridge_provider":"native",
            "hero_count":1,"game_session_size":1,"combat_run":1,"chapter":2,"paused":1,"play_ms":531638,
            "inventory_status":"reconciled","item_stacks":{"Copy_Card":4},"stock_probe_status":"sampled"}).as_object().unwrap().clone());
        let mut close = open.clone();
        let data = close.as_object_mut().unwrap();
        for key in [
            "selection_screen",
            "selection_kind",
            "selection_serial",
            "stock_probe",
            "stock_sources",
        ] {
            data.remove(key);
        }
        close["paused"] = json!(0);
        close["item_menu"] = json!(0);
        close["play_ms"] = json!(531838);
        close["item_stacks"]["Dash_Apply_Vulnerable"] = json!(1);
        let report = check(&[open.clone(), close.clone(), close.clone()]);
        assert_eq!((report.inventory_picks, report.selections), (1, 0));
        let mut team_open = open.clone();
        let mut team_close = close.clone();
        for row in [&mut team_open, &mut team_close] {
            row.as_object_mut().unwrap().extend(
                json!({"hero_count":2,"game_session_size":2,"local_confirmed":true,
                "game_build":"verified","skill_menu":0,"shop":0,"paused":0})
                .as_object()
                .unwrap()
                .clone(),
            );
        }
        assert_eq!(
            check(&[team_open.clone(), team_close.clone()]).inventory_picks,
            0
        );
        team_open["local_menu"] = json!(true);
        assert_eq!(
            check(&[team_open.clone(), team_close.clone()]).inventory_picks,
            1
        );
        for (key, value) in [
            ("local_confirmed", json!(false)),
            ("item_menu", json!(1)),
            ("game_session_size", json!(3)),
            ("game_build", json!("unknown")),
        ] {
            let mut lost = team_close.clone();
            lost[key] = value;
            assert_eq!(check(&[team_open.clone(), lost]).inventory_picks, 0);
        }
        for (k, v) in [
            ("chapter", json!(1)),
            ("play_ms", json!(532639)),
            ("game_session_size", json!(2)),
            ("item_stacks", json!({"Copy_Card":4})),
            (
                "item_stacks",
                json!({"Copy_Card":5,"Dash_Apply_Vulnerable":1}),
            ),
        ] {
            let mut bad = close.clone();
            bad[k] = v;
            assert_eq!(check(&[open.clone(), bad]).inventory_picks, 0, "{k}");
        }
        assert_eq!(check(&[open, Value::Null, close]).inventory_picks, 0);
    }

    #[test]
    fn missing_solo_actor_is_not_a_confirmed_star_spend() {
        let mut lost = chest(0, "Damage_Attack");
        lost.as_object_mut().unwrap().extend(
            json!({"hero_count":1,"game_session_size":1,"level":7,"chapter":1,"combat_run":1})
                .as_object()
                .unwrap()
                .clone(),
        );
        let mut good = lost.clone();
        good["hero_name"] = json!("Pied Piper");
        good["hp"] = json!(80);
        good["rerolls"] = json!(2);
        let report = check(&[good.clone(), lost]);
        assert_eq!(report.star_spends, 0);
        assert_eq!(report.advice_frames, 1);
        let mut spent = good.clone();
        spent["rerolls"] = json!(0);
        assert_eq!(check(&[good, spent]).star_spends, 1);
    }

    #[test]
    fn compares_only_the_last_pre_click_roll_and_deduplicates_events() {
        let open = chest(2, "Damage_Attack");
        let roll = chest(1, "Reduce_Primary_CD");
        let mut confirm = chest(1, "Damage_Attack");
        confirm.as_object_mut().unwrap().extend(
            json!({
              "choice_1_event":"object_proposed","choice_1_serial":5,"choice_1_screen_serial":4,
              "choice_1_object_name":"Reduce_Primary_CD",
              "choice_2_event":"object_selected","choice_2_serial":6,"choice_2_screen_serial":4,
              "choice_2_object_name":"Reduce_Primary_CD"
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        let r = check(&[open.clone(), roll, confirm.clone(), confirm.clone()]);
        assert_eq!(
            (r.star_spends, r.selections, r.compared, r.picked_suggestion),
            (1, 1, 1, 1)
        );
        assert!(r.failures.is_empty() && r.warnings.is_empty());
        assert_eq!(
            check(&[open.clone(), confirm.clone()]).absent_at_confirmation,
            1
        );
        assert_eq!(check(&[confirm.clone()]).compared, 0);
        let mut party = confirm.clone();
        party["game_session_size"] = json!(2);
        let report = check(&[open.clone(), party]);
        assert_eq!(
            (
                report.selections,
                report.compared,
                report.absent_at_confirmation
            ),
            (0, 0, 0)
        );
        confirm["choice_2_serial"] = json!(7);
        assert_eq!(check(&[open, confirm]).compared, 0);
    }

    #[test]
    fn waiting_and_unchanged_rolls_are_separate_from_targets() {
        let mut pending = chest(1, "Damage_Attack");
        pending["stock_probe_status"] = json!("awaiting_reroll");
        let targets = json!({"hero_name":"Pied Piper","skill_menu":1,"hero_rank":8,
            "held_talents":"AttackMoveSpeed","selection_kind":"talent"});
        let r = check(&[targets, pending]);
        assert_eq!(r.advice_frames, 0);
        assert!(r.failures.is_empty() && r.warnings.is_empty());
        let r = check(&[chest(2, "Damage_Attack"), chest(1, "Damage_Attack")]);
        assert_eq!(r.warnings.len(), 1);
    }

    #[test]
    fn checks_unchanged_roll_against_final_proposals() {
        let confirm = |item: &str| {
            json!({
                "choice_1_event":"object_proposed","choice_1_serial":5,"choice_1_screen_serial":4,
                "choice_1_object_name":item,
                "choice_2_event":"object_selected","choice_2_serial":6,"choice_2_screen_serial":4,
                "choice_2_object_name":item
            })
        };
        let roll = |item| {
            check(&[
                chest(2, "Damage_Attack"),
                chest(1, "Damage_Attack"),
                confirm(item),
            ])
        };
        let repeated = roll("Damage_Attack");
        assert_eq!((repeated.unchanged_after_spend, repeated.compared), (1, 1));
        assert!(repeated.warnings.is_empty());
        let stale = roll("Damage_Power");
        assert_eq!(stale.compared, 0);
        assert_eq!((stale.absent_at_confirmation, stale.warnings.len()), (1, 1));
    }

    #[test]
    fn native_resume_has_cumulative_damage() {
        let report = check(&[
            json!({"combat_run":1,"grant_history":"resumed","bridge_provider":"native",
            "damage":100,"enemy_damage_attack":100}),
        ]);
        assert!(!report.runs[0].since_resume);
        assert_eq!(report.runs[0].verified_total, Some(100.));
    }

    #[test]
    fn removal_after_resume_does_not_make_damage_comparable() {
        let report = check(&[
            json!({"combat_run":1,"grant_history":"removal","resume_chapter":1,
            "damage":100,"enemy_damage_attack":15}),
        ]);
        assert!(report.runs[0].since_resume && report.warnings.is_empty());
        assert_eq!(report.runs[0].damage, Some(15.));
        assert_eq!(report.runs[0].verified_total, None);
    }

    #[test]
    fn classifies_only_matching_chapter_registration_jumps() {
        let chapter = |n, calls| {
            json!({"chapter":n,"grant_history":"first_chapter",
            "grant_observer":true,"grant_totals":"Damage_Attack=2|Damage_Power=1",
            "item_registrations":calls,"item_registrations_flagged":calls,
            "item_registrations_unknown":0})
        };
        let report = check(&[chapter(0, 3), chapter(1, 5), chapter(1, 5), chapter(2, 7)]);
        assert_eq!(report.inventory_frames["legacy_chapter_reload"], 3);
        assert!(report.warnings.is_empty());
        for after in [chapter(0, 5), chapter(1, 6)] {
            let report = check(&[chapter(0, 3), after]);
            assert_eq!(report.inventory_frames["registration_mismatch"], 1);
            assert_eq!(report.warnings.len(), 1);
        }
    }

    #[test]
    fn conflicting_talent_candidates_and_stale_slots_fail() {
        let row = json!({"hero_name":"Pied Piper","hero_rank":8,"talent_stage":"starting",
            "skill_menu":1,"candidate_count":4,"candidate_1":"AttackMoveSpeed",
            "candidate_2":"TraitMoreControllablePets","candidate_3":"SecondaryChill",
            "candidate_4":"DefensiveArmorQuest","offer_count":1,"offer_1":"SecondaryChill"});
        assert_eq!(check(&[row]).failures.len(), 1);
        let panel = Panel {
            kind: AdviceKind::Slot(2),
            title: "Pick 2 · A".into(),
            ..Panel::default()
        };
        assert!(suggestions(&panel, &["A".into(), "B".into()])[0].starts_with("invalid slot"));
    }

    #[test]
    fn recover_native_victory_only_on_uninterrupted_exit() {
        let a = json!({"bridge_provider":"native","chapter":2,"game_difficulty":0,
            "game_session_size":1,"hero_count":1,"hp":100,"defeat_sequence":0,
            "paused":0,"is_in_boss_fighting":1,"play_ms":100,"xp":100,"damage":100});
        let mut b = a.clone();
        b["play_ms"] = json!(200);
        b["xp"] = json!(15000);
        b["damage"] = json!(200);
        b["is_in_boss_fighting"] = json!(0);
        let end = json!({"buddy_status":"ready"});
        assert_eq!(
            check(&[a.clone(), b.clone(), end.clone()]).runs[0].outcome,
            "victory"
        );
        assert_eq!(check(&[a, b, Value::Null, end]).runs[0].outcome, "unknown");
    }

    #[test]
    fn first_counter_gap_preserves_the_original_disagreement() {
        let mut row = json!({"chapter":0,"hero_name":"Pied Piper","grant_history":"first_chapter","grant_observer":true,
            "grant_totals":"Damage_Attack=2|Damage_Power=1","item_registrations":3,"item_registrations_flagged":3});
        let first = row.clone();
        row["item_registrations"] = json!(4);
        let gap = row.clone();
        row["item_registrations"] = json!(5);
        let r = check(&[first, gap, row]);
        let evidence = json!(r.first_inventory_gap);
        let sample = &evidence["registration_mismatch"];
        assert_eq!(sample["elapsed_ms"], 1);
        assert_eq!(sample["grants"], 3);
        assert_eq!(sample["registrations"], 4);
        assert_eq!(sample["flagged"], 3);
        assert_eq!(r.inventory_frames["registration_mismatch"], 2);
    }

    #[test]
    fn reconstructed_stacks_are_partial_and_cannot_exempt_live_inventory() {
        let mut row = json!({"inventory_status":"partial","recovered_event":"Selected","recovered_kind":"item","item_stacks":{"Damage_Attack":1}});
        let r = check(&[row.clone()]);
        assert_eq!(r.inventory_frames["recovered_partial"], 1);
        assert!(r.warnings.is_empty());
        row["active_items"] = json!("Damage_Attack");
        assert_eq!(check(&[row.clone()]).warnings.len(), 1);
        row.as_object_mut().unwrap().remove("active_items");
        row["item_stacks"]["Damage_Attack"] = json!(0);
        assert_eq!(check(&[row]).warnings.len(), 1);
    }

    #[test]
    fn uninitialized_score_is_missing_evidence_and_never_a_verified_total() {
        let r = check(&[json!({"combat_run":1,"enemy_damage_power":37,"damage":3435973836_u64})]);
        assert!(r.signals.contains("unavailable_damage_counter"));
        assert_eq!(r.runs[0].verified_total, None);
        assert_eq!(r.runs[0].damage, Some(37.));
        assert!(r.warnings.is_empty());
        assert_eq!(combat::game_total(3435973836., 3435973836.), None);
    }

    #[test]
    fn detects_damage_and_inventory_problems_across_result_gaps() {
        let report = check(&[
            json!({"combat_run":1,"enemy_damage_power":20,"grant_totals":"invalid"}),
            json!({"combat_run":1,"enemy_damage_power":10,"damage":10}),
            Value::Null,
            json!({"buddy_status":"ready","run_outcome":"defeat"}),
            json!({"combat_run":2,"dealt_attack":5,"damage":100}),
        ]);
        assert_eq!(report.runs.len(), 2);
        assert_eq!(report.runs[0].outcome, "defeat");
        assert_eq!(report.runs[0].verified_total, Some(10.));
        assert_eq!(report.runs[1].outcome, "unknown");
        assert_eq!(report.inventory_frames["invalid"], 1);
        assert_eq!(report.warnings.len(), 3);
        assert!(audit("".as_bytes()).is_err());
    }
}
