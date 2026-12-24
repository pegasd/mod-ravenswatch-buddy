use crate::{Result, Snapshot, coach, events, items};
use serde_json::Value;
use std::io::{BufRead, Write};

pub(crate) fn talent_tier(row: &coach::Row, prefix: &str, i: u64) -> Option<&'static str> {
    Some(
        match row
            .get(&format!("{prefix}_tier_{i}"))
            .and_then(Value::as_u64)
        {
            Some(0) => "Common",
            Some(1) => "Rare",
            Some(2) => "Epic",
            Some(3) => "Legendary",
            Some(4) if row.get("talent_stage").and_then(Value::as_str) == Some("ultimate") => {
                "Ultimate"
            }
            _ => return None,
        },
    )
}

pub(crate) fn talent_cards(row: &coach::Row) -> String {
    let candidate = row.contains_key("candidate_count");
    let (prefix, count) = if candidate {
        ("candidate", "candidate_count")
    } else {
        ("offer", "offer_count")
    };
    let n = row.get(count).and_then(Value::as_u64).unwrap_or(0).min(6);
    let mut names = Vec::new();
    for i in 1..=n {
        let id = row
            .get(&format!("{prefix}_{i}"))
            .and_then(Value::as_str)
            .unwrap_or("?");
        let name =
            crate::heroes::display(row, id).unwrap_or(id.trim_start_matches("Skill Controller "));
        if let Some(reason) = crate::heroes::restriction(row, id) {
            names.push(format!("{name} ({reason})"));
            continue;
        }
        if let Some(tier) = talent_tier(row, prefix, i) {
            names.push(format!("{name} ({tier})"));
        } else {
            names.push(name.to_owned());
        }
    }
    names.join(" / ")
}

// Older collectors only recorded UI transitions and menu flags.
fn legacy_menu(row: &coach::Row) -> Option<(u64, &'static str)> {
    let flag = |k| row.get(k).and_then(Value::as_u64) == Some(1);
    let kind = match (flag("skill_menu"), flag("item_menu"), flag("shop")) {
        (true, false, false) => "talent",
        (false, true, false) => "item_or_reward",
        (false, false, true) => "shop",
        _ => return None,
    };
    for slot in crate::telemetry::slots(row).rev() {
        match slot.text("event") {
            Some("ui:open") => {
                let class = slot.text("class")?;
                if class
                    != if kind == "shop" {
                        "SandmanMenu"
                    } else {
                        "SelectionMenu"
                    }
                {
                    return None;
                }
                return Some((slot.number("serial")?, kind));
            }
            Some("ui:close") => return None,
            _ => (),
        }
    }
    None
}

fn sandman_slots(raw: &str) -> Option<String> {
    let names = items::slots(raw)?.map(|(id, sold)| {
        let name = items::name(id);
        if sold {
            format!("{name} (sold)")
        } else {
            name.to_owned()
        }
    });
    Some(names.join(" / "))
}

fn describe(row: &coach::Row) -> Option<String> {
    let text = |key| row.get(key).and_then(Value::as_str);
    let number = |key| row.get(key).and_then(Value::as_u64);
    if row.get("selection_blocked") == Some(&Value::Bool(true))
        || (text("bridge_provider") == Some("native")
            && matches!(
                text("menu_wait"),
                Some("searching" | "confirming" | "retry")
            ))
    {
        return None;
    }
    let (serial, kind) = match (number("selection_serial"), text("selection_kind")) {
        (Some(serial), Some(kind)) => (serial, kind),
        (None, None) => legacy_menu(row)?,
        _ => return None,
    };
    let mut parts = vec![format!("#{serial} {kind}")];
    if let Some(hero) = crate::heroes::identify(row) {
        parts.push(hero.name.clone());
    }
    if let Some(context) = crate::screens::context(row) {
        parts.push(context.to_owned());
    }
    for (field, label) in [
        ("interaction_request", "request"),
        ("interaction_local", "local"),
        ("interaction_success", "success"),
        ("menu_references", "menu IDs"),
    ] {
        if let Some(value) = text(field).filter(|v| !matches!(*v, "unresolved" | "no_known_ids")) {
            parts.push(format!("{label}  {value}"));
        }
    }
    if kind == "shop"
        && !coach::party(row)
        && let Some(bought) = text("shop_bought_ids")
    {
        let names = bought
            .split('|')
            .map(items::name)
            .collect::<Vec<_>>()
            .join(" / ");
        parts.push(format!("previously bought  {names}"));
    }
    if matches!(kind, "shop" | "mirror" | "item_or_reward")
        && let Some(n) = items::balance(row)
    {
        parts.push(format!("balance {n} shards"));
    }
    if let Some(n) = number("rerolls") {
        parts.push(format!("stars {n}"));
    }
    if matches!(kind, "talent" | "item_or_reward") {
        if let Some(index) = number("roll_index").filter(|&n| n > 1) {
            let mut change = format!("replacement {}", index - 1);
            if let (Some(before), Some(after)) =
                (number("roll_stars_before"), number("roll_stars_after"))
            {
                if before == after {
                    change.push_str(" (Stars unchanged)");
                } else {
                    change.push_str(&format!(" (Stars {before} -> {after})"));
                }
            }
            parts.push(change);
        }
        if let Some(cost) = number("roll_cost_probe").filter(|&n| n <= 2) {
            parts.push(format!("reroll cost probe {cost}"));
        }
    }
    if let Some(names) = text("completed_melodies") {
        parts.push(format!("completed melodies  {names}"));
    }
    if let Some(name) = text("pending_melody") {
        let progress = match (number("melody_notes"), number("melody_required")) {
            (Some(current), Some(required)) if required > 0 && current <= required => {
                format!("  {current}/{required}")
            }
            _ => String::new(),
        };
        parts.push(format!("melody in progress  {name}{progress}"));
    }
    let modifiers: &[&str] = match kind {
        "talent" => &["extra_skill_choice", "free_reroll"],
        "item_or_reward" => &["extra_mo_choice", "free_reroll"],
        "shop" | "mirror" => &[
            "reduce_all_dream_shard_prices",
            "reduce_sandman_dream_shard_prices",
            "dream_shard_costs_modifier",
        ],
        _ => &[],
    };
    for key in modifiers {
        if let Some(value) = row.get(*key).and_then(Value::as_f64).filter(|n| *n != 0.0) {
            parts.push(format!("{key}={value}"));
        }
    }
    if kind == "talent" {
        if row.get("candidates_cached").and_then(Value::as_bool) == Some(true) {
            parts.push("cached".into());
        }
        let cards = talent_cards(row);
        if !cards.is_empty() {
            parts.push(format!(
                "{} candidates  {cards}",
                text("talent_stage").unwrap_or("talent")
            ));
        }
    } else {
        if let Some(probe) = text("stock_probe") {
            let cards = probe
                .split(';')
                .map(|group| {
                    group
                        .split('|')
                        .map(|id| {
                            let name = items::name(id);
                            if kind == "shop"
                                && let Some(price) = items::shop_price(id)
                            {
                                if let Some(cost) =
                                    items::estimated_price(row, price).filter(|&v| v != price)
                                {
                                    return format!("{name} (~{cost}, {price} base)");
                                }
                                return format!("{name} ({price} base)");
                            }
                            match items::reward_amount(id) {
                                Some(amount) => format!("{name} ({amount})"),
                                None => name.to_owned(),
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" / ")
                })
                .collect::<Vec<_>>()
                .join(" + ");
            let label = if matches!(kind, "shop" | "mirror") {
                "pool"
            } else {
                "probe"
            };
            parts.push(format!("{label}  {cards}"));
        } else if let Some(status) = text("stock_probe_status") {
            parts.push(status.to_owned());
        }
        if kind == "shop"
            && let Some(status) = text("shop_slots_status")
        {
            if status == "sampled" {
                if let Some(names) = text("shop_slots").and_then(sandman_slots) {
                    parts.push(format!("slot probe  {names}"));
                    if let Some(n) = number("shop_slots_matched").filter(|&n| n <= 6) {
                        parts.push(format!("{n}/6 instance IDs confirmed"));
                    }
                }
            } else {
                parts.push(format!("slot probe  {status}"));
            }
        }
        if let Some(refs) = text("shop_owner_refs") {
            parts.push(format!("owner references  {refs}"));
        }
        if let Some(refs) = text("merchant_refs") {
            parts.push(format!("references  {refs}"));
        }
        if !coach::party(row)
            && let Some(article) = text("shop_last_article")
        {
            parts.push(format!(
                "purchase {}  {}",
                number("shop_purchases").unwrap_or(1),
                items::name(article)
            ));
            if let Some(price) = number("shop_last_price") {
                parts.push(format!("{price} shards"));
            }
        }
    }
    Some(parts.join("  "))
}

// Older collectors sometimes published the previous cards after charging Stars.
#[derive(Default)]
pub(crate) struct RecordedRoll {
    serial: Option<u64>,
    stars: Option<u64>,
    cards: Vec<String>,
    waiting: bool,
}

impl RecordedRoll {
    pub(crate) fn observe(&mut self, row: &mut coach::Row) {
        // A map or pause menu can cover an unpaid or still refreshing hand.
        if row.get("selection_blocked") == Some(&Value::Bool(true)) {
            return;
        }
        let serial = row.get("selection_serial").and_then(Value::as_u64);
        if serial.is_none() || !crate::item_coach::item_menu(row) {
            *self = Self::default();
            return;
        }
        if self.serial != serial {
            *self = Self {
                serial,
                ..Self::default()
            };
        }
        if let Some(stars) = row.get("rerolls").and_then(Value::as_u64) {
            self.waiting |= !self.cards.is_empty() && self.stars.is_some_and(|n| stars < n);
            self.stars = Some(stars);
        }
        let pending =
            row.get("stock_probe_status").and_then(Value::as_str) == Some("awaiting_reroll");
        if !pending
            && let Some(cards) = crate::item_coach::verified_ids(row)
            && (!self.waiting || (cards.len() == self.cards.len() && cards != self.cards))
        {
            self.cards = cards;
            self.waiting = false;
        }
        if pending || self.waiting {
            for key in [
                "stock_probe",
                "stock_labels",
                "stock_sources",
                "stock_runtime",
            ] {
                row.remove(key);
            }
            row.insert("stock_probe_status".into(), "awaiting_reroll".into());
        }
    }
}

pub fn run(
    input: impl BufRead,
    mut out: impl Write,
    advice: bool,
    checkpoint: Option<&crate::inventory::Checkpoint>,
) -> Result<()> {
    let mut previous = None;
    let mut start = None;
    let mut matched = false;
    let mut player = crate::heroes::Player::default();
    let mut roll = RecordedRoll::default();
    for event in events(input) {
        let mut event = event?;
        if let Snapshot::Fresh(row) = &mut event.snapshot {
            player.observe(row);
            roll.observe(row);
            if let Some(saved) = checkpoint {
                if row.get("grant_history").and_then(Value::as_str) == Some("partial") {
                    let matches = *start.get_or_insert_with(|| saved.matches_opening(row));
                    if matches {
                        saved.mark_resume(row);
                    }
                } else {
                    start = None;
                }
                matched |= saved.attach(row);
            }
            if advice {
                player.reconcile(row);
            }
        } else {
            player.gap(&event.snapshot);
            if matches!(event.snapshot, Snapshot::Inactive) {
                start = None;
                roll = RecordedRoll::default();
            }
        }
        let current = match &event.snapshot {
            Snapshot::Fresh(row) => describe(row).map(|mut line| {
                if advice {
                    line.push_str("  |  current advice  ");
                    match crate::hud::advice(&event.snapshot) {
                        Some((title, detail)) => line.push_str(&format!("{title}  {detail}")),
                        None => line.push_str("none"),
                    }
                }
                line
            }),
            Snapshot::Inactive => None,
            _ => continue,
        };
        if current != previous
            && let Some(line) = &current
        {
            let sec = event.elapsed_ms / 1000;
            writeln!(out, "{:02}:{:02}  {line}", sec / 60, sec % 60)?;
        }
        if current.is_some() || matches!(event.snapshot, Snapshot::Inactive) {
            previous = current;
        }
    }
    if checkpoint.is_some() && !matched {
        return Err("No matching resumed run for this checkpoint".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paid_roll_waits_for_a_complete_replacement_in_the_same_menu() {
        let mut roll = RecordedRoll::default();
        let mut sample = |stars: u64, probe: &str, sources: &str, serial: u64| {
            let mut row = json!({"selection_kind":"item_or_reward","selection_serial":serial,
                "selection_screen":"SelectionMenu","item_menu":1,"stock_sources":sources,
                "stock_probe":probe,"stock_labels":"1|2","rerolls":stars});
            roll.observe(row.as_object_mut().unwrap());
            row
        };
        let pair = "owner_resource|owner_resource";
        assert_eq!(sample(3, "a|b", pair, 4)["stock_probe"], "a|b");
        let stale = sample(1, "a|b", pair, 4);
        assert!(stale.get("stock_probe").is_none() && stale.get("stock_labels").is_none());
        assert_eq!(stale["stock_probe_status"], "awaiting_reroll");
        assert!(
            sample(1, "c", "owner_resource", 4)
                .get("stock_probe")
                .is_none()
        );
        assert!(sample(1, "a|b", pair, 4).get("stock_probe").is_none());
        assert_eq!(sample(1, "c|d", pair, 4)["stock_probe"], "c|d");
        assert_eq!(sample(1, "e|f", pair, 4)["stock_probe"], "e|f");
        assert_eq!(sample(0, "g|h", pair, 4)["stock_probe"], "g|h");
        assert_eq!(sample(2, "g|h", pair, 5)["stock_probe"], "g|h");
        assert!(sample(1, "g|h", pair, 5).get("stock_probe").is_none());
        assert_eq!(sample(1, "g|h", pair, 6)["stock_probe"], "g|h");
    }

    #[test]
    fn covering_a_chest_does_not_restore_stale_cards_during_a_reroll() {
        let mut roll = RecordedRoll::default();
        let mut row = json!({"selection_kind":"item_or_reward","selection_serial":4,
            "selection_screen":"SelectionMenu","item_menu":1,"stock_sources":"owner_resource|owner_resource",
            "stock_probe":"a|b","rerolls":2});
        roll.observe(row.as_object_mut().unwrap());
        roll.observe(
            json!({"selection_blocked":true,"map_open":true})
                .as_object_mut()
                .unwrap(),
        );
        row["rerolls"] = json!(1);
        roll.observe(row.as_object_mut().unwrap());
        assert_eq!(row["stock_probe_status"], "awaiting_reroll");
        assert!(!row.as_object().unwrap().contains_key("stock_probe"));
    }

    #[test]
    fn juliet_starter_restrictions() {
        let mut row = serde_json::json!({"hero_name":"Juliet","hero_rank":4,"candidate_count":4,
            "candidate_1":"SpecialQuestDreamShard","candidate_2":"AttackBurst",
            "candidate_3":"PowerQuestExplode","candidate_4":"PassiveBonusObject"});
        let cards = talent_cards(row.as_object().unwrap());
        assert!(cards.contains("Guns & Roses (requires Romeo in co-op)"));
        assert!(cards.contains("Wedding Gifts (unlocks at rank 5)"));
        row["hero_rank"] = json!(6);
        assert!(
            talent_cards(row.as_object().unwrap())
                .contains("Wedding Gifts (requires Romeo in co-op)")
        );
    }

    #[test]
    fn legacy_flags_require_a_matching_open_menu() {
        let mut row = json!({"item_menu":1,"choice_1_event":"ui:open","choice_1_class":"SelectionMenu","choice_1_serial":9});
        let read = |r: &Value| describe(r.as_object().unwrap());
        assert_eq!(read(&row).as_deref(), Some("#9 item_or_reward"));
        row["skill_menu"] = json!(1);
        assert!(read(&row).is_none());
        row["skill_menu"] = json!(0);
        row["choice_2_event"] = json!("ui:open");
        row["choice_2_class"] = json!("InventoryMenu");
        row["choice_2_serial"] = json!(10);
        assert!(read(&row).is_none());
        row["choice_2_event"] = json!("ui:close");
        assert!(read(&row).is_none());
    }

    #[test]
    fn replay_advice_changes_without_reordering_the_offer() {
        let mut row = json!({"selection_screen":"SelectionMenu","selection_serial":74,"selection_kind":"item_or_reward",
            "item_menu":1,"talent_count":1,"rerolls":3,
            "stock_probe":"Power_Up_Astral_Relearn_Talents_High|Power_Up_Astral_Upgrade_Talents_High|Power_Up_Astral_Reroll_High",
            "stock_sources":"owner_resource|owner_resource|owner_resource"});
        let line = |r: &Value| json!({"elapsed_ms":7000,"version":1,"snapshot":{"status":"fresh","data":r}});
        let first = line(&row);
        row["talent_count"] = json!(5);
        let later = line(&row);
        let input = format!("{first}\n{first}\n{later}");
        let mut out = vec![];
        run(input.as_bytes(), &mut out, true, None).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("current advice  Astral · Vision of Fate"));
        assert!(lines[1].contains("current advice  Astral · Vision of Enlightenment"));
        let mut plain = vec![];
        run(input.as_bytes(), &mut plain, false, None).unwrap();
        assert_eq!(String::from_utf8(plain).unwrap().lines().count(), 1);
    }

    #[test]
    fn report_stable_sandman_slots_in_order_including_duplicates_and_sold_stock() {
        let mut row = json!({"selection_serial":9, "selection_kind":"shop",
            "stock_probe":"Healing_Effect;Reduce_All_DS_Price", "shop_slots_status":"sampled",
            "shop_slots_matched":4, "shop_slots":concat!("Reduce_All_DS_Price=1|Healing_Effect=0|",
                "Healing_Effect=1|Healing_Effect=0|Healing_Effect=0|Healing_Effect=0")});
        let text = describe(row.as_object().unwrap()).unwrap();
        assert!(
            text.contains("slot probe  Dreamcatcher (sold) / Mermaid Tears / Mermaid Tears (sold)")
        );
        assert!(text.contains("4/6 instance IDs confirmed"));
        assert!(text.contains("pool  Mermaid Tears"));
        row["shop_slots_status"] = json!("pending");
        let text = describe(row.as_object().unwrap()).unwrap();
        assert!(text.contains("slot probe  pending") && !text.contains("(sold)"));
        assert!(sandman_slots("Healing_Effect=1").is_none());
        assert!(sandman_slots("a=1|b=1|c=1|d=1|e=1|f=9").is_none());
    }

    #[test]
    fn separate_merchant_pool_from_purchases() {
        let row = json!({"selection_serial":9, "selection_kind":"shop",
            "stock_probe":"Healing_Effect;Reduce_All_DS_Price", "shop_last_article":"Healing_Effect",
            "shop_last_price":84,"shop_purchases":2,"reduce_sandman_dream_shard_prices":0.2});
        let text = describe(row.as_object().unwrap()).unwrap();
        assert!(text.contains("pool  Mermaid Tears (100 base) + Dreamcatcher (100 base)"));
        assert!(text.contains("purchase 2  Mermaid Tears  84 shards"));
        assert!(text.contains("reduce_sandman_dream_shard_prices=0.2"));
        let mut party = row;
        party["party_run"] = json!(true);
        party["shop_bought_ids"] = json!("Healing_Effect");
        let text = describe(party.as_object().unwrap()).unwrap();
        assert!(!text.contains("purchase") && !text.contains("84 shards"));
    }

    #[test]
    fn report_observed_star_changes_separately_from_cost_probes() {
        let mut row = json!({"selection_serial":7, "selection_kind":"talent", "roll_index":2,
            "roll_stars_before":3, "roll_stars_after":3, "roll_cost_probe":1});
        let read = |r: &Value| describe(r.as_object().unwrap()).unwrap();
        assert_eq!(
            read(&row),
            "#7 talent  replacement 1 (Stars unchanged)  reroll cost probe 1"
        );
        row["selection_kind"] = json!("item_or_reward");
        row["roll_index"] = json!(3);
        row["roll_stars_after"] = json!(1);
        row["roll_cost_probe"] = json!(0);
        assert_eq!(
            read(&row),
            "#7 item_or_reward  replacement 2 (Stars 3 -> 1)  reroll cost probe 0"
        );
        row["roll_stars_before"] = Value::Null;
        row["roll_cost_probe"] = Value::Null;
        assert_eq!(read(&row), "#7 item_or_reward  replacement 2");
    }

    #[test]
    fn lost_hero_does_not_report_a_star_spend_or_score_the_menu() {
        let data = json!({"hero_count":1,"game_session_size":1,"level":7,"chapter":1,"combat_run":1,
            "selection_kind":"item_or_reward","selection_serial":7,"item_menu":1,
            "selection_screen":"SelectionMenu","stock_sources":"owner_resource","stock_probe":"Damage_Power"});
        let mut good = data.clone();
        good["hero_name"] = json!("Pied Piper");
        good["hp"] = json!(50);
        good["rerolls"] = json!(2);
        let mut gap = data;
        gap["rerolls"] = json!(0);
        gap["roll_index"] = json!(2);
        gap["roll_stars_before"] = json!(2);
        gap["roll_stars_after"] = json!(0);
        let mut zero = good.clone();
        zero["rerolls"] = json!(0);
        let input = [good, gap, zero]
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                json!({"version":1,"elapsed_ms":i*1000,"snapshot":{"status":"fresh","data":row}})
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        for advice in [true, false] {
            let mut out = Vec::new();
            run(input.as_bytes(), &mut out, advice, None).unwrap();
            let text = String::from_utf8(out).unwrap();
            let lines = text.lines().collect::<Vec<_>>();
            assert_eq!(lines.len(), 3);
            assert!(lines[0].contains("stars 2"));
            assert!(lines[1].contains("Pied Piper") && lines[1].contains("King of Clubs Card"));
            assert!(!lines[1].to_lowercase().contains("stars"));
            assert!(lines[2].contains("stars 0"));
            if advice {
                assert!(lines[1].ends_with("current advice  none"));
            }
        }
    }

    #[test]
    fn report_same_balance_changes_and_skip_blocked_menus() {
        let mut row = json!({"selection_serial":7,"selection_kind":"item_or_reward","rerolls":2,
            "stock_probe":"Healing_Effect|Reduce_All_DS_Price"});
        let line = |r: &Value| {
            json!({"elapsed_ms":7000,"version":1,"snapshot":{"status":"fresh","data":r}})
                .to_string()
        };
        let first = line(&row);
        row["stock_probe"] = json!("Damage_Per_Vitality|Armor_Per_Object");
        let roll = line(&row);
        row["selection_blocked"] = json!(true);
        let mut out = Vec::new();
        run(
            format!("{first}\n{first}\n{roll}\n{}\n{roll}", line(&row)).as_bytes(),
            &mut out,
            false,
            None,
        )
        .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(
            text.contains("Mermaid Tears / Dreamcatcher")
                && text.contains("Ogre Blood / Green Armor")
        );
    }
}
