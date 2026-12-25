pub(crate) mod report;
use crate::{coach::Row, combat, heroes};
use serde_json::Value;

fn n(row: &Row, key: &str) -> Option<usize> {
    row.get(key)?.as_u64()?.try_into().ok()
}

fn session(row: &Row) -> Option<usize> {
    ["game_session_size", "reported_players"]
        .into_iter()
        .filter_map(|k| n(row, k))
        .chain(
            row.get("party_rows")
                .and_then(Value::as_array)
                .map(Vec::len),
        )
        .find(|count| (2..=4).contains(count))
}

const LABELS: [&str; 3] = ["party_1_label", "party_2_label", "party_3_label"];

fn observed_size(row: &Row) -> Option<usize> {
    LABELS
        .iter()
        .rposition(|k| row.contains_key(*k))
        .map(|i| i + 2)
}

// Conflicting counts still rule out solo assumptions, but cannot confirm a partner.
pub(crate) fn size(row: &Row) -> Option<usize> {
    session(row)
        .or_else(|| n(row, "hero_count").filter(|n| (2..=4).contains(n)))
        .or_else(|| observed_size(row))
}

// Preserve co-op across gaps in old recordings. A transient extra actor
// (for example during Transfiguration) alone cannot establish a session.
pub(crate) fn track_run(active: &mut Option<u64>, row: &mut Row) {
    if row.contains_key("buddy_status") {
        *active = None;
    } else if let Some(run) = row.get("combat_run").and_then(Value::as_u64) {
        if *active == Some(run)
            || session(row).is_some()
            || observed_size(row).is_some()
            || row.get("party_run") == Some(&Value::Bool(true))
        {
            *active = Some(run);
            row.insert("party_run".into(), true.into());
        } else {
            *active = None;
        }
    }
}

fn consistent_counts(row: &Row, count: usize) -> bool {
    (2..=4).contains(&count)
        && n(row, "is_connected_to_session") != Some(0)
        && ["game_session_size", "hero_count", "reported_players"]
            .iter()
            .all(|k| !row.contains_key(*k) || n(row, k) == Some(count))
        && row
            .get("party_rows")
            .is_none_or(|v| v.as_array().is_some_and(|p| p.len() == count))
        && observed_size(row).is_none_or(|n| n <= count)
}

pub(crate) fn compatible(row: &Row, count: usize) -> bool {
    consistent_counts(row, count)
        && !row.contains_key("hero_binding_lost")
        && !row.contains_key("transformed_hero")
        && !row.contains_key("hero_unresolved")
}

pub(crate) fn confirmed_local(row: &Row) -> bool {
    n(row, "game_session_size").is_some_and(|count| {
        n(row, "hero_count") == Some(count)
            && compatible(row, count)
            && row.get("local_confirmed") == Some(&Value::Bool(true))
    })
}

pub(crate) fn reduced_session(row: &Row) -> bool {
    matches!((n(row,"hero_count"),n(row,"game_session_size")), (Some(h),Some(s @ 2..=4)) if h>0 && h<s)
        && row.get("bridge_provider").is_some_and(|v| v == "native")
        && row.get("game_build").is_some_and(|v| v == "verified")
        && n(row, "is_connected_to_session") != Some(0)
        && observed_size(row).is_none()
        && ![
            "party_rows",
            "reported_players",
            "hero_binding_lost",
            "transformed_hero",
            "hero_unresolved",
        ]
        .iter()
        .any(|k| row.contains_key(*k))
}

pub(crate) fn menu_owner(row: &Row) -> bool {
    confirmed_local(row)
        || (row.get("local_menu_bound") == Some(&Value::Bool(true)) && reduced_session(row))
}

fn all_down(row: &Row) -> bool {
    let zero = |hp: Option<&Value>| hp.and_then(Value::as_f64) == Some(0.);
    confirmed_local(row)
        && row.get("bridge_provider").and_then(Value::as_str) == Some("native")
        && row.get("game_build").and_then(Value::as_str) == Some("verified")
        && n(row, "victory_sequence") == Some(0)
        && n(row, "revives") == Some(0)
        && zero(row.get("hp"))
        && row
            .get("party_rows")
            .and_then(Value::as_array)
            .is_some_and(|players| {
                players.iter().enumerate().skip(1).all(|(i, p)| {
                    p.get("slot").and_then(Value::as_u64) == Some(i as u64)
                        && p.get("observed_health") == Some(&Value::Bool(true))
                        && zero(p.get("hp"))
                })
            })
}

// The exit may land between polls of the short defeat sequence.
#[derive(Default)]
pub(crate) struct Wipe {
    sequence: bool,
    window: Option<(u64, u64, usize)>,
    resolved: bool,
}

impl Wipe {
    pub(crate) fn observe(&mut self, row: &Row) {
        if !all_down(row) {
            *self = Self::default();
            return;
        }
        self.sequence = n(row, "defeat_sequence") == Some(1);
        let Some(now) = row.get("play_ms").and_then(Value::as_u64) else {
            self.window = None;
            return;
        };
        let count = n(row, "hero_count").unwrap_or_default();
        let doors = n(row, "deathdoor_hero_count");
        if n(row, "defeat_sequence") != Some(0) || !matches!(doors, Some(d) if d <= count) {
            self.window = None;
            return;
        }
        let prior = self
            .window
            .filter(|&(_, last, size)| size == count && now >= last && now - last <= 1250);
        if doors == Some(0) {
            // Require an observed Death's Door transition before starting the timer.
            self.window =
                prior.map(|(start, _, _)| (if self.resolved { start } else { now }, now, count));
            self.resolved = true;
        } else {
            self.window = Some((now, now, count));
            self.resolved = false;
        }
    }

    pub(crate) fn source(&self) -> Option<&'static str> {
        if self.sequence {
            Some("defeat_sequence")
        } else {
            (self.resolved
                && self
                    .window
                    .is_some_and(|(start, last, _)| last - start >= 3000))
            .then_some("party_exit")
        }
    }
}

// Only the native reader marks a confirmed menu. Legacy room events are shared.
pub(crate) fn local_menu(row: &Row) -> bool {
    menu_owner(row)
        && row.get("bridge_provider").and_then(Value::as_str) == Some("native")
        && row.get("game_build").and_then(Value::as_str) == Some("verified")
        && row.get("local_menu") == Some(&Value::Bool(true))
        && row.get("selection_blocked") != Some(&Value::Bool(true))
}

pub(crate) fn personal_menu(row: &Row) -> bool {
    if crate::coach::party(row) {
        local_menu(row)
    } else {
        ["hero_count", "game_session_size"]
            .iter()
            .all(|k| !row.contains_key(*k) || n(row, k) == Some(1))
    }
}

// These are lobby picks. They do not prove which controller dealt a hit.
pub(crate) fn picks(row: &Row) -> Option<Vec<&str>> {
    let count = size(row)?;
    if !compatible(row, count)
        || !row.get("local_confirmed")?.as_bool()?
        || !matches!(row.get("roster_status")?.as_str()?, "matched" | "lobby")
        || heroes::identify(row)?.name != row.get("lobby_self")?.as_str()?
    {
        return None;
    }
    let picks: Vec<_> = row
        .get("lobby_allies")?
        .as_str()?
        .split('|')
        .take(4)
        .collect();
    (picks.len() == count - 1 && picks.iter().all(|p| heroes::known(p))).then_some(picks)
}

pub(crate) fn matched_pick(row: &Row, index: usize) -> Option<&str> {
    if row.get("roster_status")?.as_str()? != "matched" {
        return None;
    }
    let picks = picks(row)?;
    let prefix = format!("party_{index}_");
    let slot = n(row, &format!("{prefix}slot"))?;
    let pick = row.get(&format!("{prefix}pick"))?.as_str()?;
    if !(1..=4).contains(&slot) || !(1..=picks.len()).contains(&index) {
        return None;
    }
    let mut available = picks;
    // A pick cannot identify more slots than there are players on that hero.
    for i in 1..=3 {
        if i != index && n(row, &format!("party_{i}_slot")) == Some(slot) {
            return None;
        }
        if let Some(other) = row.get(&format!("party_{i}_pick")) {
            let at = available.iter().position(|&p| Some(p) == other.as_str())?;
            available.swap_remove(at);
        }
    }
    // Older recordings have no separate lobby-to-slot table.
    let mut bindings = (1..=3)
        .filter(|i| row.contains_key(&format!("lobby_ally_{i}_slot")))
        .peekable();
    if bindings.peek().is_some() {
        let mut owners = bindings.filter(|i| n(row, &format!("lobby_ally_{i}_slot")) == Some(slot));
        let i = owners.next()?;
        if owners.next().is_some() || row.get(&format!("lobby_ally_{i}_pick"))?.as_str()? != pick {
            return None;
        }
    }
    Some(pick)
}

pub(crate) fn down(row: &Row) -> Option<usize> {
    let count = size(row)?;
    let down = n(row, "deathdoor_hero_count")?;
    (down <= count && n(row, "hero_count") == Some(count) && consistent_counts(row, count))
        .then_some(down)
}

pub(crate) fn line(row: &Row) -> Option<(String, String)> {
    let count = size(row)?;
    if n(row, "is_connected_to_session") == Some(0) {
        return None;
    }
    if let Some(down @ 1..) = down(row) {
        return Some(("Death’s Door".into(), format!("{down} of {count}")));
    }
    if row.get("map_open") != Some(&Value::Bool(true)) {
        return None;
    }
    let observed: f64 = (1..count)
        .flat_map(|i| {
            combat::KINDS.map(|kind| {
                row.get(&format!("party_{i}_enemy_damage_{kind}"))
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.)
                    .unwrap_or_default()
            })
        })
        .sum();
    if (1.0..1e12).contains(&observed) {
        let who = if count == 2 {
            matched_pick(row, 1).unwrap_or("Ally")
        } else {
            "Allies"
        };
        return Some((
            format!("{who} · Ch. damage"),
            format!("{}", observed as u64),
        ));
    }
    if count == 2
        && let Some(p) = picks(row)
    {
        return Some(("Lobby pick".into(), p[0].into()));
    }
    Some(("Co-op".into(), format!("{count} heroes")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_matched_slot_labels_damage() {
        let mut r = json!({"map_open":true,"hero_name":"Juliet","local_confirmed":true,"hero_count":2,
            "lobby_self":"Juliet","lobby_allies":"Romeo","roster_status":"lobby",
            "party_1_slot":2,"party_1_pick":"Romeo","party_1_dealt_attack":200,
            "party_1_unknown_target_damage":200});
        let read = |r: &Value| line(r.as_object().unwrap()).unwrap();
        assert_eq!(read(&r).1, "Romeo");
        r["party_1_enemy_damage_attack"] = json!(30);
        assert_eq!(read(&r), ("Ally · Ch. damage".into(), "30".into()));
        r["roster_status"] = json!("matched");
        assert_eq!(read(&r).0, "Romeo · Ch. damage");
        r["transformed_hero"] = json!("Juliet");
        assert_eq!(read(&r).0, "Ally · Ch. damage");
        r["deathdoor_hero_count"] = json!(1);
        assert_eq!(read(&r), ("Death’s Door".into(), "1 of 2".into()));
    }

    #[test]
    fn party_details_follow_the_map_but_down_alerts_survive_closing_it() {
        let mut r = json!({"hero_count":3,"selection_blocked":true,
            "party_1_enemy_damage_attack":30,"party_2_enemy_damage_power":5});
        let read = |r: &Value| line(r.as_object().unwrap());
        assert_eq!(read(&r), None);
        r["map_open"] = json!(true);
        assert_eq!(read(&r).unwrap().1, "35");
        r["map_open"] = json!(false);
        assert_eq!(read(&r), None);
        r["deathdoor_hero_count"] = json!(2);
        assert_eq!(read(&r).unwrap().1, "2 of 3");
        r["is_connected_to_session"] = json!(0);
        assert_eq!(read(&r), None);
    }

    #[test]
    fn conflicting_party_evidence_does_not_unlock_partners_or_claim_a_down() {
        let mut r = json!({"hero_count":3,"game_session_size":3,"local_confirmed":true,
            "hero_name":"Juliet","lobby_self":"Juliet","roster_status":"matched",
            "lobby_allies":"Merlin|Romeo","party_1_slot":3,"party_1_pick":"Romeo",
            "party_2_slot":1,"party_2_pick":"Romeo","deathdoor_hero_count":1});
        let pick = |r: &Value| matched_pick(r.as_object().unwrap(), 1) == Some("Romeo");
        assert!(!pick(&r));
        r["party_2_pick"] = json!("Merlin");
        assert!(pick(&r));
        r["lobby_ally_1_slot"] = json!(3);
        r["lobby_ally_1_pick"] = json!("Merlin");
        assert!(!pick(&r));
        r["lobby_ally_1_pick"] = json!("Romeo");
        assert!(pick(&r));
        r["game_session_size"] = json!(2);
        assert!(down(r.as_object().unwrap()).is_none());
        assert_eq!(
            size(
                json!({"party_1_label":"A","party_2_label":"B"})
                    .as_object()
                    .unwrap()
            ),
            Some(3)
        );
    }

    #[test]
    fn sizes_and_partial_data_do_not_turn_into_named_partners() {
        for v in [
            json!({"reported_players":3}),
            json!({"party_1_label":"Romeo"}),
            json!({"hero_count":1,"game_session_size":2,"lobby_allies":"Romeo"}),
        ] {
            let r = v.as_object().unwrap();
            assert!(size(r).is_some());
            assert!(picks(r).is_none());
        }
        assert!(
            line(
                json!({"hero_count":1,"reported_players":1})
                    .as_object()
                    .unwrap()
            )
            .is_none()
        );
    }
}
