use crate::{Result, Snapshot, coach::Row, events};
use std::io::{BufRead, Write};

pub(crate) const KINDS: [&str; 8] = [
    "attack", "power", "special", "defense", "trait", "ultimate", "dash", "other",
];

// Bridge reports bonuses on top of these hero-wide base values.
pub(crate) const BASE_CRIT_CHANCE: f64 = 0.05;
pub(crate) const BASE_CRIT_DAMAGE: f64 = 0.50;

const WINDOW: u64 = 100;
const MIN_HITS: u64 = 40;
const MIN_DAMAGE: f64 = 1000.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Focus {
    pub ability: &'static str,
    pub percent: u8,
    pub sustained_attacks: bool,
}

impl Focus {
    pub fn reason(self) -> String {
        format!(
            "{} · {}% of recent enemy damage",
            self.ability, self.percent
        )
    }

    pub fn points(self) -> u8 {
        match self.percent {
            60.. => 10,
            50.. => 8,
            _ => 5,
        }
    }
}

fn number(row: &Row, key: &str) -> Option<f64> {
    let n = row.get(key).map_or(Some(0.), |v| v.as_f64())?;
    (n.is_finite() && n >= 0.).then_some(n)
}

// Legacy actor swaps can expose an uninitialized score word.
const INVALID_COUNTER: f64 = 0xcccc_cccc_u32 as f64;

pub(crate) fn missing_counter(row: &Row) -> bool {
    row.get("damage").and_then(|v| v.as_f64()) == Some(INVALID_COUNTER)
}

// Some SDK builds read the game's float counter as a u32. Only accept that
// interpretation when the independently accumulated hit amounts agree.
pub(crate) fn game_total(raw: f64, observed: f64) -> Option<f64> {
    if raw == INVALID_COUNTER {
        return None;
    }
    let matches =
        |n: f64| n.is_finite() && n >= 0. && (n - observed).abs() <= 1.0_f64.max(observed * 0.02);
    if matches(raw) {
        return Some(raw);
    }
    if raw.fract() != 0. || !(1_000_000_000.0..=u32::MAX as f64).contains(&raw) {
        return None;
    }
    let decoded = f64::from(f32::from_bits(raw as u32));
    matches(decoded).then_some(decoded)
}

struct Sample {
    total: f64,
    hits: u64,
    recent: f64,
    recent_hits: u64,
    burst: f64,
}

impl Sample {
    // Recent damage counts twice as much as whole-run damage.
    fn weight(&self, recent: f64, total: f64) -> f64 {
        (2. * self.recent / recent + self.total / total) / 3.
    }

    fn read(row: &Row, kind: &str) -> Option<Self> {
        let hits = |prefix: &str| {
            row.get(&format!("{prefix}_hits_{kind}"))
                .map_or(Some(0), |v| v.as_u64())
        };
        let s = Self {
            total: number(row, &format!("enemy_damage_{kind}"))?,
            hits: hits("enemy")?,
            recent: number(row, &format!("recent_damage_{kind}"))?,
            recent_hits: hits("recent")?,
            burst: number(row, &format!("recent_burst_{kind}"))?,
        };
        if s.recent_hits > s.hits
            || s.recent_hits > WINDOW
            || s.recent > s.total + 0.01
            || (s.hits == 0) != (s.total == 0.)
            || (s.recent_hits == 0) != (s.recent == 0.)
            || s.burst > s.recent + 0.01
            || s.burst * s.recent_hits as f64 + 0.01 < s.recent
        {
            return None;
        }
        Some(s)
    }
}

pub(crate) struct Evidence {
    samples: Vec<(&'static str, Sample)>,
    recent: f64,
    total: f64,
    recent_hits: u64,
}

pub(crate) fn evidence(row: &Row) -> Option<Evidence> {
    row.get("combat_run")?.as_u64().filter(|id| *id > 0)?;
    let mut samples = Vec::new();
    let (mut total, mut recent, mut observed) = (0., 0., 0.);
    let (mut hits, mut recent_hits) = (0u64, 0u64);
    for kind in KINDS {
        let s = Sample::read(row, kind)?;
        let all = number(row, &format!("dealt_{kind}"))?;
        if all + 0.01 < s.total {
            return None;
        }
        observed += all;
        total += s.total;
        recent += s.recent;
        hits = hits.checked_add(s.hits)?;
        recent_hits += s.recent_hits;
        samples.push((kind, s));
    }
    let unknown = number(row, "unknown_target_damage")?;
    let scenery = number(row, "scenery_damage")?;
    if recent_hits != hits.min(WINDOW)
        || recent_hits < MIN_HITS
        || recent < MIN_DAMAGE
        || !observed.is_finite()
        || unknown > total * 0.25
        || (observed - total - scenery - unknown).abs() > 1.0_f64.max(observed * 0.001)
    {
        return None;
    }
    samples.sort_by(|a, b| {
        b.1.weight(recent, total)
            .total_cmp(&a.1.weight(recent, total))
    });
    Some(Evidence {
        samples,
        recent,
        total,
        recent_hits,
    })
}

impl Evidence {
    pub fn share(&self, source: &str) -> f64 {
        self.samples
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(source))
            .map_or(0., |(_, s)| s.recent / self.recent)
    }

    // A close split between abilities can still support comparing two talents
    // for the same source. Avoid extrapolating from a single large hit.
    pub fn reliable(&self, source: &str) -> bool {
        self.samples.iter().any(|(k, s)| {
            k.eq_ignore_ascii_case(source)
                && s.recent_hits >= 8
                && s.burst < s.recent * 0.5
                && s.recent >= self.recent * 0.2
                && s.total >= self.total * 0.1
        })
    }

    pub fn focus(&self, row: &Row) -> Option<Focus> {
        let samples = &self.samples;
        let (recent, total, recent_hits) = (self.recent, self.total, self.recent_hits);

        let (kind, leader) = &samples[0];
        if leader.recent_hits < 8
            || leader.burst >= leader.recent * 0.5
            || leader.recent < recent * 0.4
            || samples[1..].iter().any(|(_, s)| s.recent >= leader.recent)
            || leader.weight(recent, total) - samples[1].1.weight(recent, total) < 0.10
        {
            return None;
        }
        let ability = match *kind {
            "attack" => "Attack",
            "power" => "Power",
            "special" => "Special",
            "defense" => "Defense",
            "trait" => "Trait",
            "ultimate" => "Ultimate",
            "dash" => "Dash",
            _ => return None,
        };
        Some(Focus {
            ability,
            sustained_attacks: ability == "Attack"
                && sustained_attacks(row, leader.recent_hits, recent_hits),
            percent: (leader.recent / recent * 100.).round() as u8,
        })
    }
}

// One matching ability per offer. Shares include unclassified enemy damage.
pub(crate) fn focus(row: &Row) -> Option<Focus> {
    evidence(row)?.focus(row)
}

// Count seconds with enemy damage, excluding travel and menus. A multi-target
// hit contributes only one second of coverage, regardless of victim count.
fn sustained_attacks(row: &Row, hits: u64, total: u64) -> bool {
    let count = |key| row.get(key).and_then(|v| v.as_u64()).unwrap_or_default();
    let active = count("recent_enemy_seconds");
    let attacking = count("recent_attack_seconds");
    (8..=total).contains(&active)
        && (6..=active).contains(&attacking)
        && attacking <= hits
        && attacking * 3 >= active * 2
        && hits * 2 >= total
}

pub(crate) struct DamageTotals<'a> {
    pub amounts: [f64; KINDS.len()],
    pub observed: f64,
    pub saved: Option<&'a Row>,
    prior: f64,
    pub combined: f64,
    pub verified: Option<f64>,
}

pub(crate) fn damage_totals(row: &Row) -> DamageTotals<'_> {
    let n = |key: &str| number(row, key).unwrap_or_default();
    // Older recordings without target classification have only raw counts.
    let classified = row.contains_key("scenery_damage")
        || row.contains_key("unknown_target_damage")
        || KINDS
            .iter()
            .any(|k| row.contains_key(&format!("enemy_damage_{k}")));
    let prefix = if classified { "enemy_damage" } else { "dealt" };
    let amounts = KINDS.map(|kind| n(&format!("{prefix}_{kind}")));
    let observed: f64 = amounts.iter().sum();
    // The native score array and its total already share the same run scope.
    let saved = row
        .get("checkpoint_damage")
        .filter(|_| row.get("bridge_provider").is_none_or(|v| v != "native"))
        .and_then(|v| v.as_object())
        .filter(|_| row.get("grant_history").and_then(|v| v.as_str()) == Some("resumed"));
    let prior = saved.and_then(|s| number(s, "total")).unwrap_or_default();
    let combined = observed + prior;
    let verified = row
        .get("damage")
        .and_then(|v| v.as_f64())
        .and_then(|raw| game_total(raw, combined));
    DamageTotals {
        amounts,
        observed,
        saved,
        prior,
        combined,
        verified,
    }
}

pub(crate) fn ability_bonuses(row: &Row, limit: usize) -> Vec<(String, String)> {
    let slots = [
        ("secondary", "Special"),
        ("primary", "Power"),
        ("basic", "Attack"),
        ("defensive", "Defense"),
        ("trait", "Trait"),
        ("ultimate", "Ultimate"),
        ("dash", "Dash"),
    ];
    let mut lines = Vec::new();
    for family in ["crit_chance", "cooldown_reduction"] {
        for (slot, name) in slots {
            let key = match (family, slot) {
                ("cooldown_reduction", "primary") => "power_cooldown_multiplier".into(),
                ("cooldown_reduction", "secondary") => "special_cooldown_multiplier".into(),
                _ => format!("{family}_{slot}"),
            };
            let Some(v) = row.get(&key).and_then(|v| v.as_f64()) else {
                continue;
            };
            let (delta, label) = if family == "crit_chance" {
                (v, "crit chance")
            } else if v > 0. {
                (v - 1., "cooldown")
            } else {
                continue;
            };
            let percent = (delta * 100.).round();
            if percent != 0. {
                lines.push((format!("{name} {label}"), format!("{percent:+.0}%")));
                if lines.len() == limit {
                    break;
                }
            }
        }
        if lines.len() == limit {
            break;
        }
    }
    if let Some((speed, notes)) = crate::heroes::identify(row).and_then(|h| h.attack_rate(row)) {
        if speed > 0 {
            lines.push(("Attack speed".into(), format!("{speed:+}%")));
        }
        if let Some(rate) = notes {
            lines.push(("Est. note rate".into(), format!("{rate:+}%")));
        }
    }
    lines
}

fn report(run: u64, row: &Row, out: &mut impl Write) -> Result<()> {
    let n = |key: &str| row.get(key).and_then(|v| v.as_f64()).unwrap_or_default();
    let enemy = |kind: &str| n(&format!("enemy_damage_{kind}"));
    let total: f64 = KINDS.iter().map(|kind| enemy(kind)).sum();

    let DamageTotals {
        amounts,
        saved,
        prior,
        combined,
        verified,
        ..
    } = damage_totals(row);
    if row.get("bridge_provider").is_some_and(|v| v == "native") {
        let label = if verified.is_some() {
            "game"
        } else {
            "recorded"
        };
        writeln!(
            out,
            "Run {run} · {:.0} {label} damage",
            verified.unwrap_or(combined).trunc()
        )?;
        for (kind, amount) in KINDS.into_iter().zip(amounts) {
            if amount > 0. {
                writeln!(
                    out,
                    "{kind:<12} {:>8.0}  {:>5.1}%",
                    amount.trunc(),
                    100. * amount / combined
                )?;
            }
        }
        if !crate::coach::party(row) && !row.contains_key("transformed_hero") {
            for (name, value) in ability_bonuses(row, usize::MAX) {
                writeln!(out, "{name} · {value}")?;
            }
        }
        return Ok(());
    }
    writeln!(out, "Run {run} · {total:.0} confirmed enemy damage")?;
    if let (Some(s), Some(value)) = (saved, verified) {
        writeln!(
            out,
            "Full run · {:.0} damage including {prior:.0} before resume",
            value.trunc()
        )?;
        for (kind, session) in KINDS.into_iter().zip(amounts).chain([("unclassified", 0.)]) {
            let amount = number(s, kind).unwrap_or_default() + session;
            if amount > 0. {
                writeln!(
                    out,
                    "{kind:<12} {:>8.0}  {:>5.1}%",
                    amount.trunc(),
                    100. * amount / combined
                )?;
            }
        }
        writeln!(out, "Since resume")?;
    }
    let raw: f64 = KINDS.iter().map(|k| n(&format!("dealt_{k}"))).sum();
    write!(out, "Recorded {raw:.0}")?;
    if missing_counter(row) {
        write!(out, " · Game total unavailable")?;
    } else if let Some(game) = row.get("damage").and_then(|v| v.as_f64()) {
        if let Some(value) = verified {
            write!(out, " · Game total {value:.0}")?;
            if game != value {
                write!(out, " (decoded from raw bits)")?;
            }
        } else {
            write!(out, " · Game total unverified (raw {game})")?;
        }
    }
    writeln!(out)?;
    if let Some(best) =
        number(row, "engine_best_hit").filter(|&n| n > 0. && n <= raw + prior + 0.01)
    {
        writeln!(out, "Best hit · {best:.2} (last game sample)")?;
    }
    for (hits, damage, label) in [
        ("hits_taken", "damage_taken", "Taken"),
        ("discarded_hits", "discarded_damage", "Discarded"),
    ] {
        if let Some(count) = row.get(hits).and_then(|v| v.as_u64()).filter(|&v| v > 0)
            && let Some(amount) = number(row, damage).filter(|&v| v > 0.)
        {
            let unit = if count == 1 { "hit" } else { "hits" };
            writeln!(out, "{label} · {amount:.2} damage · {count} {unit}")?;
        }
    }
    if let Some(f) = focus(row) {
        writeln!(out, "Recent focus · {}", f.reason())?;
    }
    if let (Some(a), Some(t)) = (
        row.get("recent_attack_seconds"),
        row.get("recent_enemy_seconds"),
    ) {
        writeln!(
            out,
            "Attack landed in {a} of {t} recent seconds with enemy hits"
        )?;
    }
    let kills = KINDS
        .iter()
        .any(|k| row.contains_key(&format!("enemy_kills_{k}")));
    let header = if kills { "    Kills" } else { "" };
    writeln!(
        out,
        "Ability       All    Enemy    Share    Enemy hits{header}"
    )?;
    for kind in KINDS {
        let all = n(&format!("dealt_{kind}"));
        if all <= 0. {
            continue;
        }
        let amount = enemy(kind);
        let share = if total > 0. {
            format!("{:.1}%", 100. * amount / total)
        } else {
            "—".into()
        };
        let hits = n(&format!("enemy_hits_{kind}"));
        write!(
            out,
            "{kind:<9} {all:>7.0} {amount:>8.0} {share:>8} {hits:>13.0}"
        )?;
        if kills {
            let count = row
                .get(&format!("enemy_kills_{kind}"))
                .and_then(|v| v.as_u64())
                .filter(|&v| v as f64 <= hits)
                .map_or_else(|| "—".into(), |v| v.to_string());
            write!(out, "{count:>9}")?;
        }
        writeln!(out)?;
    }
    writeln!(
        out,
        "Scenery {:.0} · Unknown target {:.0}",
        n("scenery_damage"),
        n("unknown_target_damage")
    )?;
    Ok(())
}

#[test]
fn native_report_uses_run_scores_without_inventing_enemy_counters() {
    for (damage, label) in [(100.3, "game"), (900., "recorded")] {
        let row = serde_json::json!({"bridge_provider":"native","dealt_attack":75.2,"dealt_power":25.1,"damage":damage,"grant_history":"resumed","checkpoint_damage":{"total":500}});
        let mut out = vec![];
        report(1, row.as_object().unwrap(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains(&format!("100 {label} damage")));
        assert!(text.contains("attack") && text.contains("75.0%"));
        assert!(!text.contains("enemy"));
    }
}

#[test]
fn report_includes_modifiers_beyond_hud_limit() {
    let mut row = serde_json::json!({"bridge_provider":"native","crit_chance_basic":0.2,"crit_chance_primary":0.1,"power_cooldown_multiplier":1.125});
    assert_eq!(ability_bonuses(row.as_object().unwrap(), 2).len(), 2);
    for count in [1, 2] {
        row["hero_count"] = count.into();
        let mut out = vec![];
        report(1, row.as_object().unwrap(), &mut out).unwrap();
        assert_eq!(
            String::from_utf8(out)
                .unwrap()
                .contains("Power cooldown · +13%"),
            count == 1
        );
    }
}

fn check_counters(run: u64, before: &Row, after: &Row, out: &mut impl Write) -> Result<()> {
    for (key, value) in before {
        if key.starts_with("dealt_")
            || key.starts_with("enemy_damage_")
            || key.starts_with("enemy_hits_")
            || key.starts_with("enemy_kills_")
            || matches!(
                key.as_str(),
                "hits_taken" | "damage_taken" | "discarded_hits" | "discarded_damage"
            )
        {
            let prev = value.as_f64().unwrap_or_default();
            let next = number(after, key).unwrap_or_default();
            if next < prev {
                writeln!(
                    out,
                    "Run {run} · Counter decreased · {key} {prev:.0} → {next:.0}"
                )?;
            }
        }
    }
    let chapter = |r: &Row| r.get("chapter")?.as_u64()?.checked_add(1);
    if let (Some(a), Some(b)) = (chapter(before), chapter(after))
        && a != b
    {
        let damage = |r: &Row| {
            r.iter()
                .filter(|(k, _)| k.starts_with("enemy_damage_"))
                .filter_map(|(_, n)| n.as_f64())
                .sum::<f64>()
        };
        writeln!(
            out,
            "Run {run} · Chapter {a} → {b} · Enemy damage {:.0} → {:.0}",
            damage(before),
            damage(after)
        )?;
    }
    Ok(())
}

// Adventure can unload Avalon before the victory flag arrives.
#[derive(Default)]
pub(crate) struct AdventureFinish {
    previous: Option<(u64, u64, f64, bool)>,
    award: Option<(u64, bool)>,
}

impl AdventureFinish {
    pub(crate) fn observe(&mut self, row: &Row) {
        let n = |key| row.get(key).and_then(|v| v.as_u64());
        let previous = self.previous.take();
        let award = self.award.take();
        let (Some(now), Some(xp), Some(damage), Some(0)) = (
            n("play_ms"),
            n("xp"),
            row.get("damage").and_then(|v| v.as_f64()),
            n("paused"),
        ) else {
            return;
        };
        self.previous = Some((now, xp, damage, n("is_in_boss_fighting") == Some(1)));
        let Some((last, old_xp, old_damage, fighting)) = previous else {
            return;
        };
        if now < last || now - last > 1000 || xp < old_xp || damage < old_damage {
            return;
        }
        if now > last && xp - old_xp >= 10_000 && damage > old_damage {
            self.award = Some((now, fighting && n("is_in_boss_fighting") == Some(0)));
        } else if now > last || (xp == old_xp && damage == old_damage) {
            // Frozen score transitions may still emit changes to unrelated stats.
            self.award =
                award.filter(|(t, _)| now - *t <= 1500 && n("is_in_boss_fighting") != Some(1));
        }
    }

    #[cfg(any(test, windows, target_os = "linux"))]
    pub(crate) fn confirmed(&self) -> bool {
        self.award.is_some()
    }
}

#[derive(Default)]
pub(crate) struct RecordedFinish {
    party_defeat: crate::party::Wipe,
    finale: AdventureFinish,
    party_seen: bool,
}

impl RecordedFinish {
    pub(crate) fn gap(&mut self) {
        self.finale = Default::default();
        self.party_defeat = Default::default();
    }

    pub(crate) fn observe(&mut self, row: &Row) {
        let num = |key| row.get(key).and_then(|v| v.as_u64());
        self.party_defeat.observe(row);
        self.party_seen |= crate::coach::party(row);
        if !self.party_seen
            && num("chapter") == Some(2)
            && num("game_difficulty") == Some(0)
            && row.get("bridge_provider").and_then(|v| v.as_str()) == Some("native")
            && num("is_in_boss_fighting").is_some()
            && num("hero_count") == Some(1)
            && num("game_session_size") == Some(1)
            && num("defeat_sequence") == Some(0)
            && row
                .get("hp")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|hp| hp > 0.)
        {
            self.finale.observe(row);
        } else {
            self.finale = Default::default();
        }
    }

    pub(crate) fn recovered_defeat(&self, marker: &Row) -> bool {
        self.party_defeat.source().is_some()
            && marker.get("buddy_status").and_then(|v| v.as_str()) == Some("ready")
            && !marker.contains_key("recording_save")
            && !marker.contains_key("run_outcome")
    }

    pub(crate) fn recovered_victory(&self, marker: &Row) -> bool {
        matches!(self.finale.award, Some((_, true)))
            && marker.get("buddy_status").and_then(|v| v.as_str()) == Some("ready")
            && !marker.contains_key("recording_save")
            && !marker.contains_key("run_outcome")
    }
}

// MainMenu can briefly appear behind the epilogue's score book.
pub(crate) const RESULT_GRACE: std::time::Duration = std::time::Duration::from_secs(15);

pub(crate) fn provisional_menu(last: &Row, marker: &Row) -> bool {
    last.get("chapter").and_then(|v| v.as_u64()) == Some(3)
        && last
            .get("combat_run")
            .and_then(|v| v.as_u64())
            .is_some_and(|id| id > 0)
        && marker.get("buddy_status").and_then(|v| v.as_str()) == Some("ready")
        && !marker.contains_key("run_outcome")
}

// End markers are cumulative. Older markers lack the matching dealt totals,
// so leave their last complete gameplay sample intact.
// Final chapter reports include pre-resume damage. Only use the rounded
// total if the independently counted sources explain it.
pub(crate) fn confirm_result(last: &mut Row, marker: &Row) {
    if let Some(run) = last.get("combat_run").and_then(|v| v.as_u64())
        && run > 0
        && marker.get("final_run").and_then(|v| v.as_u64()) == Some(run)
        && !crate::coach::party(last)
        && !crate::coach::party(marker)
        && let Some(total) = marker
            .get("chapter_report_damage_dealt")
            .and_then(|v| v.as_u64())
        && total > 0
        && (total as f64 - damage_totals(last).combined).abs() <= 1.
    {
        last.insert("damage".into(), total.into());
    }
}

pub(crate) fn apply_final(last: &mut Row, marker: &Row) {
    let Some(run) = last.get("combat_run").and_then(|v| v.as_u64()) else {
        return;
    };
    if marker.get("final_run").and_then(|v| v.as_u64()) != Some(run) {
        return;
    }
    for key in [
        "hits_taken",
        "damage_taken",
        "discarded_hits",
        "discarded_damage",
        "scenery_damage",
        "unknown_target_damage",
    ] {
        if let Some(value) = marker.get(&format!("final_{key}"))
            && value
                .as_f64()
                .is_some_and(|v| v >= number(last, key).unwrap_or_default())
        {
            last.insert(key.to_owned(), value.clone());
        }
    }
    for kind in KINDS {
        let (Some(all), Some(enemy)) = (
            marker.get(&format!("final_dealt_{kind}")),
            marker.get(&format!("final_damage_{kind}")),
        ) else {
            continue;
        };
        let key = format!("dealt_{kind}");
        let enemies = format!("enemy_damage_{kind}");
        let (Some(total), Some(amount), Some(old), Some(before)) = (
            all.as_f64(),
            enemy.as_f64(),
            number(last, &key),
            number(last, &enemies),
        ) else {
            continue;
        };
        if total < old
            || amount < before
            || amount > total + 0.01
            || amount - before > total - old + 0.01
        {
            continue;
        }
        if total != old || amount != before {
            // The engine sample and rolling window predate the final hit.
            last.remove("damage");
            last.retain(|key, _| !key.starts_with("recent_"));
        }
        last.insert(key, all.clone());
        last.insert(enemies, enemy.clone());
        for field in ["enemy_hits", "enemy_kills"] {
            let key = format!("{field}_{kind}");
            if let Some(value) = marker.get(&format!("final_{key}"))
                && value.as_u64().is_some_and(|v| {
                    v >= last.get(&key).and_then(|n| n.as_u64()).unwrap_or_default()
                })
            {
                last.insert(key, value.clone());
            }
        }
    }
    confirm_result(last, marker);
}

pub fn run(
    input: impl BufRead,
    mut out: impl Write,
    checkpoint: Option<&crate::inventory::Checkpoint>,
) -> Result<()> {
    let mut matched = false;
    // Snapshots are cumulative across chapters, including repeated menu frames.
    let mut last = None;
    for event in events(input) {
        let Snapshot::Fresh(mut row) = event?.snapshot else {
            continue;
        };
        let Some(run) = row.get("combat_run").and_then(|v| v.as_u64()) else {
            if let Some((_, previous)) = &mut last {
                apply_final(previous, &row);
            }
            continue;
        };
        if let Some(save) = checkpoint {
            matched |= save.attach(&mut row) && row.contains_key("checkpoint_damage");
        }
        if let Some((id, previous)) = &last {
            if *id != run {
                report(*id, previous, &mut out)?;
            } else {
                check_counters(run, previous, &row, &mut out)?;
            }
        }
        last = Some((run, row));
    }
    if checkpoint.is_some() && !matched {
        return Err("No matching resumed run with saved damage".into());
    }
    if let Some((id, row)) = last {
        report(id, &row, &mut out)?;
    } else {
        writeln!(out, "No ability damage telemetry in this recording.")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{coach, items};
    use serde_json::json;

    fn sample(kinds: &[(&str, u64, u64)]) -> Row {
        let mut row = Row::new();
        row.insert("combat_run".into(), json!(1));
        for &(kind, hits, damage) in kinds {
            for field in ["dealt", "enemy_damage", "recent_damage"] {
                row.insert(format!("{field}_{kind}"), json!(damage));
            }
            for field in ["enemy_hits", "recent_hits"] {
                row.insert(format!("{field}_{kind}"), json!(hits));
            }
            row.insert(format!("recent_burst_{kind}"), json!(damage.div_ceil(hits)));
        }
        row
    }

    #[test]
    fn raw_game_total_requires_independent_confirmation() {
        assert_eq!(game_total(2100., 2102.), Some(2100.));
        assert_eq!(game_total(1110704128., 45.), Some(45.));
        assert_eq!(game_total(1110704128., 200.), None);
        assert_eq!(game_total(100., 3000.), None);
    }

    #[test]
    fn sparse_or_ambiguous_evidence_is_neutral() {
        assert!(focus(&Row::new()).is_none());
        for row in [
            sample(&[("power", 39, 2000)]),
            sample(&[("power", 40, 999)]),
            sample(&[("power", 25, 1200), ("special", 25, 1190)]),
            sample(&[("attack", 50, 1200), ("ultimate", 1, 5000)]),
            sample(&[("other", 50, 2000)]),
        ] {
            assert_eq!(focus(&row), None);
        }
        let mut row = sample(&[("power", 40, 1000)]);
        assert_eq!(focus(&row).unwrap().ability, "Power");
        for (key, value) in [
            ("recent_hits_power", json!(43)),
            ("recent_burst_power", json!(750)),
            ("recent_damage_power", json!(-1)),
            ("enemy_damage_power", json!(null)),
            ("dealt_power", json!(400)),
            ("combat_run", json!(0)),
        ] {
            let mut bad = row.clone();
            bad.insert(key.into(), value);
            assert!(focus(&bad).is_none(), "{key}");
        }
        row.insert("dealt_attack".into(), json!(4000));
        row.insert("scenery_damage".into(), json!(4000));
        assert_eq!(focus(&row).unwrap().percent, 100);
        row.remove("scenery_damage");
        row.insert("unknown_target_damage".into(), json!(4000));
        assert!(focus(&row).is_none());
    }

    #[test]
    fn old_leader_cannot_override_newer_damage() {
        let mut row = sample(&[("attack", 45, 4500), ("power", 55, 5500)]);
        row.insert("enemy_damage_attack".into(), json!(94500));
        row.insert("dealt_attack".into(), json!(94500));
        row.insert("enemy_hits_attack".into(), json!(945));
        assert!(focus(&row).is_none());
    }

    #[test]
    fn recent_play_can_overtake_a_cumulative_lead() {
        let mut row = sample(&[("attack", 20, 2000), ("power", 80, 8000)]);
        for key in ["dealt_attack", "enemy_damage_attack"] {
            row.insert(key.into(), json!(32000));
        }
        row.insert("enemy_hits_attack".into(), json!(320));
        assert_eq!(
            focus(&row),
            Some(Focus {
                ability: "Power",
                sustained_attacks: false,
                percent: 80
            })
        );
    }

    #[test]
    fn power_majority_can_outweigh_attack_starter_without_losing_survival_or_set_advice() {
        let mut row = json!({"hero_name":"Juliet","held_talents":"AttackBurst","hero_rank":6})
            .as_object()
            .unwrap()
            .clone();
        let best = |r: &Row, other: &str| {
            let picks = items::rank(r, &[other.into(), "Damage_Power".into()]).unwrap();
            let winner = items::winner(&picks).unwrap();
            (winner.id, winner.reason.clone())
        };
        assert_eq!(best(&row, "Damage_Attack").0, "Damage_Attack");
        row.extend(sample(&[
            ("attack", 21, 2100),
            ("power", 57, 5700),
            ("special", 22, 2200),
        ]));
        let (id, why) = best(&row, "Damage_Attack");
        assert_eq!(id, "Damage_Power");
        assert!(why.contains("57%"));
        row.insert("revives".into(), json!(1));
        assert_eq!(best(&row, "Increase_Shield").0, "Damage_Power");
        row.insert("hp".into(), json!(20));
        row.insert("max_hp".into(), json!(100));
        assert_eq!(best(&row, "Increase_Shield").0, "Increase_Shield");
        row.insert("hp".into(), json!(100));
        row.remove("revives");
        row.insert("item_stacks".into(), json!({"Damage_Attack":3}));
        assert!(best(&row, "Damage_Attack").1.contains("Set 4/4"));
    }

    #[test]
    fn talent_bonus_applies_to_offered_tags_in_both_scorers() {
        let mut row = json!({"hero_name":"Juliet","hero_rank":6,"skill_menu":1,
            "talent_stage":"level_up","offer_count":2,"offer_1":"PowerDoubleShot",
            "offer_2":"DefenseReload","offer_tier_1":0,"offer_tier_2":0})
        .as_object()
        .unwrap()
        .clone();
        assert!(coach::recommend(&row).is_none());
        row.extend(sample(&[("power", 40, 2100)]));
        let pick = coach::recommend(&row).unwrap();
        assert!(pick.title.contains("Double Tap") && pick.detail.contains("100%"));
        row.insert("hero_rank".into(), json!(1));
        assert!(coach::recommend(&row).is_none());
        row.extend(
            json!({"hero_name":"Pied Piper","hero_rank":9,"held_talents":"AttackMoveSpeed",
            "offer_1":"SecondaryDOT","offer_2":"TraitBigPets"})
            .as_object()
            .unwrap()
            .clone(),
        );
        assert!(coach::recommend(&row).unwrap().pair.is_some());
        row.retain(|key, _| !key.ends_with("_power"));
        row.extend(sample(&[("special", 45, 3000)]));
        let pick = coach::recommend(&row).unwrap();
        assert!(pick.title.contains("Acoustic Pulses") && pick.detail.contains("100%"));
    }

    #[test]
    fn report_checks_chapter_transitions_and_ignores_window_evictions() {
        let before = sample(&[("attack", 40, 1000)]);
        let mut a = before.clone();
        a.insert("chapter".into(), json!(0));
        let mut b = before;
        b.insert("chapter".into(), json!(1));
        b.insert("recent_damage_attack".into(), json!(900));
        let mut out = Vec::new();
        check_counters(1, &a, &b, &mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap().trim(),
            "Run 1 · Chapter 1 → 2 · Enemy damage 1000 → 1000"
        );
        let mut out = Vec::new();
        b.remove("enemy_hits_attack");
        check_counters(1, &a, &b, &mut out).unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("Counter decreased · enemy_hits_attack")
        );
    }

    #[test]
    fn resume_keeps_enemy_shares_separate_and_requires_game_confirmation() {
        let mut row =
            json!({"grant_history":"resumed","checkpoint_damage":{"total":900.,"power":900.},
            "dealt_attack":100,"enemy_damage_attack":100,"damage":1000f32.to_bits()})
            .as_object()
            .unwrap()
            .clone();
        for (total, ok) in [(1000f32.to_bits(), true), (100, false)] {
            row.insert("damage".into(), json!(total));
            let mut out = Vec::new();
            report(1, &row, &mut out).unwrap();
            let text = String::from_utf8(out).unwrap();
            assert_eq!(text.contains("Full run · 1000"), ok);
            assert_eq!(text.contains("90.0%"), ok);
            assert!(text.contains("100.0%"));
        }
    }

    #[test]
    fn final_hit_is_counted_once_and_peer_or_discarded_hits_stay_out() {
        let start = json!({"combat_run":1, "dealt_attack":40, "enemy_damage_attack":40,
            "enemy_hits_attack":1, "enemy_kills_attack":0, "engine_best_hit":40, "damage":40,
            "party_1_dealt_attack":700, "hits_taken":1, "damage_taken":1.5});
        let end = json!({"final_run":1, "final_dealt_attack":60, "final_damage_attack":60,
            "final_enemy_hits_attack":2, "final_enemy_kills_attack":1,
            "final_hits_taken":2, "final_damage_taken":3,
            "final_discarded_hits":2, "final_discarded_damage":10});
        let mut input = String::new();
        for (elapsed, row) in [
            start,
            end.clone(),
            end,
            json!({"final_run":1, "final_dealt_attack":40, "final_damage_attack":40,
                "final_hits_taken":1, "final_damage_taken":1.5}),
            json!({"final_run":2,"final_damage_taken":99}),
        ]
        .into_iter()
        .enumerate()
        {
            let event =
                json!({"version":1,"elapsed_ms":elapsed, "snapshot":{"status":"fresh","data":row}});
            input.push_str(&format!("{event}\n"));
        }
        let mut out = Vec::new();
        run(input.as_bytes(), &mut out, None).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.matches("60 confirmed enemy damage").count(), 1);
        assert!(!text.contains("Game total"));
        assert!(text.contains("Best hit · 40.00"));
        assert!(text.contains("Taken · 3.00 damage · 2 hits"));
        assert!(text.contains("Discarded · 10.00 damage · 2 hits"));
        assert!(
            text.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("attack 60 60 100.0% 2 1")
        );
    }

    #[test]
    fn historical_frames_do_not_imply_zero_or_trust_impossible_best_hits() {
        let mut row = sample(&[("power", 40, 1000)]);
        row.insert("engine_best_hit".into(), json!(9999999));
        let old_marker = json!({"final_run":1, "final_damage_power":9999});
        apply_final(&mut row, old_marker.as_object().unwrap());
        assert_eq!(row["enemy_damage_power"], 1000);
        let mut out = Vec::new();
        report(1, &row, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        for label in ["Taken", "Discarded", "Kills", "Best hit"] {
            assert!(!text.contains(label));
        }
    }

    #[test]
    fn cumulative_frames_and_props_do_not_inflate_shares() {
        let mut input = String::new();
        for (i, id) in [1, 1, 2].into_iter().enumerate() {
            let frame = serde_json::json!({"version":1,"elapsed_ms":i,"snapshot":{"status":"fresh","data":{
                "combat_run":id,"dealt_power":85,"enemy_damage_power":75,"enemy_hits_power":3,
                "dealt_attack":25,"enemy_damage_attack":25,"scenery_damage":10}}});
            input.push_str(&format!("{frame}\n"));
        }
        let mut output = Vec::new();
        run(input.as_bytes(), &mut output, None).unwrap();
        let text = String::from_utf8(output).unwrap();
        assert_eq!(text.matches("100 confirmed enemy damage").count(), 2);
        assert_eq!(text.matches("75.0%").count(), 2);
    }
}
