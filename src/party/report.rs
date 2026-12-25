// Safe to compare between clients: only counters, fixed labels and catalog heroes.
use super::{matched_pick, n, picks, size};
use crate::{Result, Snapshot, coach::Row, player_events};
use serde_json::Value;
use std::io::{BufRead, Write};

fn role(row: &Row) -> &'static str {
    match n(row, "is_session_host") {
        Some(1) => "host",
        Some(0) => "guest",
        _ => "unknown role",
    }
}

pub(crate) fn status(row: &Row) -> Option<String> {
    let count = match size(row) {
        Some(n) if super::reduced_session(row) => {
            format!("{} of {n} heroes present", row["hero_count"])
        }
        Some(n) => format!("{n} players"),
        None if crate::coach::party(row) => "party size unknown".into(),
        None => return None,
    };
    let meter = match row.get("ally_meter").and_then(Value::as_bool) {
        Some(true) => "armed",
        Some(false) => "limited",
        None => "unknown",
    };
    if let Some(rows) = row.get("party_rows").and_then(Value::as_array)
        && super::compatible(row, rows.len())
        && Some(rows.len()) == size(row)
        && rows
            .iter()
            .skip(1)
            .all(|p| p.get("observed_health") == Some(&Value::Bool(true)))
    {
        let names = rows
            .iter()
            .skip(1)
            .filter_map(|p| {
                p.get("hero_name")?
                    .as_str()
                    .filter(|n| crate::heroes::known(n))
            })
            .collect::<Vec<_>>();
        if names.len() + 1 == rows.len() {
            return Some(format!(
                "{} · {count} · observed {} · ally meter {meter}",
                role(row),
                names.join(", ")
            ));
        }
    }
    let observed = (1..=3)
        .filter(|i| row.contains_key(&format!("party_{i}_label")))
        .count();
    let matched = (1..=3).filter(|&i| matched_pick(row, i).is_some()).count();
    let roster = row
        .get("roster_status")
        .and_then(Value::as_str)
        .filter(|s| {
            matches!(
                *s,
                "lobby" | "matched" | "ambiguous" | "uncertain" | "incomplete" | "unavailable"
            )
        })
        .unwrap_or("unknown");
    let allies = picks(row).map_or(String::new(), |v| format!(" ({})", v.join(", ")));
    Some(format!(
        "{} · {count} · roster {roster}{allies} · ally meter {meter} · {observed} observed, {matched} matched",
        role(row)
    ))
}

pub(crate) fn run(input: impl BufRead, mut out: impl Write) -> Result<()> {
    let mut previous = None;
    let mut samples = 0;
    let mut confirmed = 0;
    let mut with_hits = 0;
    let mut with_choices = 0;
    for event in player_events(input) {
        let event = event?;
        let Snapshot::Fresh(row) = event.snapshot else {
            continue;
        };
        if row.contains_key("buddy_status") {
            previous = None;
            continue;
        }
        let Some(state) = status(&row) else { continue };
        samples += 1;
        confirmed += usize::from(row.get("local_confirmed") == Some(&Value::Bool(true)));
        with_hits += usize::from(
            (1..=3).any(|i| n(&row, &format!("party_{i}_enemy_hits")).is_some_and(|x| x > 0)),
        );
        with_choices += usize::from(
            crate::item_coach::verified_ids(&row).is_some()
                || ["offer_count", "candidate_count"]
                    .iter()
                    .any(|k| n(&row, k).is_some_and(|v| v > 0)),
        );
        let chapter = n(&row, "chapter")
            .filter(|c| *c < 4)
            .map_or("?".into(), |c| (c + 1).to_string());
        let mut line = format!("Chapter {chapter} · {state}");
        for (k, label) in [
            ("deathdoor_hero_count", "down"),
            ("perma_death_hero_count", "out"),
            ("revives", "feathers"),
        ] {
            if let Some(value) = n(&row, k) {
                let label = if k == "revives" && value == 1 {
                    "feather"
                } else {
                    label
                };
                line.push_str(&format!(" · {value} {label}"));
            }
        }
        if previous.as_ref() != Some(&line) {
            let sec = event.elapsed_ms / 1000;
            writeln!(out, "{:02}:{:02}  {line}", sec / 60, sec % 60)?;
            previous = Some(line);
        }
    }
    if samples == 0 {
        writeln!(out, "No co-op signals in this recording.")?;
    } else {
        writeln!(
            out,
            "Co-op samples {samples} · local controller confirmed {confirmed} · ally enemy hits visible {with_hits} · choice data visible {with_choices}"
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn report_omits_raw_labels_and_collapses_unchanged_states() {
        let mut log = String::new();
        for (ms, down) in [(0, 0), (500, 0), (1000, 1)] {
            let data = json!({"is_session_host":0,"hero_count":2,"chapter":0,"party_1_label":"sensitive",
                "recorder_name":"sensitive","lobby_ally_1_name":"sensitive",
                "revives":1,"roster_status":"sensitive","lobby_allies":"sensitive","deathdoor_hero_count":down});
            let event =
                json!({"version":1,"elapsed_ms":ms,"snapshot":{"status":"fresh","data":data}});
            log.push_str(&format!("{event}\n"));
        }
        let mut out = vec![];
        run(log.as_bytes(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.matches("guest").count(), 2);
        assert_eq!(text.matches("1 feather\n").count(), 2);
        assert!(text.contains("1 down") && !text.contains("sensitive"));
    }
}
