use super::{Build, catalog_item, complete, estimated_price, grimoire, name, shop_price};
use crate::coach::{Advice, AdviceKind, Row};
use std::cmp::Reverse;

// A lost hero binding can leave a plausible zero or a stale fractional balance.
pub(crate) fn balance(row: &Row) -> Option<u32> {
    let n = row.get("shards")?.as_f64()?;
    if !(0.0..=u32::MAX as f64).contains(&n)
        || row.get("hero_name")?.as_str()?.is_empty()
        || crate::heroes::identify(row).is_none()
        || row.get("hp")?.as_f64()? <= 0.
        || !crate::party::personal_menu(row)
        || row.contains_key("transformed_hero")
        || row.contains_key("hero_binding_lost")
    {
        return None;
    }
    Some(n.floor() as u32)
}

pub(crate) fn slots(raw: &str) -> Option<[(&str, bool); 6]> {
    let mut entries = raw.split('|');
    let mut slots = [("", false); 6];
    for slot in &mut slots {
        let (id, sold) = entries.next()?.split_once('=')?;
        if id.is_empty() || !matches!(sold, "0" | "1") {
            return None;
        }
        *slot = (id, sold == "1");
    }
    entries.next().is_none().then_some(slots)
}

// Only the six stable viewers represent what's on screen. Sold flags belong
// to slots, not IDs: a restock can put the same object back on sale.
pub(crate) fn shop_offers(row: &Row) -> Option<Vec<&'static str>> {
    let text = |k| row.get(k).and_then(|v| v.as_str());
    let n = |k| row.get(k).and_then(|v| v.as_u64());
    if text("selection_screen") != Some("SandmanMenu")
        || text("selection_kind") != Some("shop")
        || n("shop") != Some(1)
        || n("skill_menu") == Some(1)
        || n("item_menu") == Some(1)
        || row.get("selection_blocked").is_some_and(|v| v == true)
        || text("shop_slots_status") != Some("sampled")
        || n("shop_slots_matched") != Some(6)
    {
        return None;
    }
    let mut offers = Vec::new();
    for (id, sold) in slots(text("shop_slots")?)? {
        let id = catalog_item(id)?.id.as_str();
        shop_price(id)?;
        if !sold && !offers.contains(&id) {
            offers.push(id);
        }
    }
    Some(offers)
}

impl Build<'_> {
    fn wish_cost(&self) -> Option<u32> {
        if !self.skills.contains(&"Dream Wish") {
            return None;
        }
        if !self.skills.contains(&"Infinite Wishes") {
            return Some(150);
        }
        let mut tiers = self
            .row
            .get("talent_tiers")?
            .as_str()?
            .split('|')
            .filter_map(|s| {
                let (id, tier) = s.rsplit_once('=')?;
                (crate::heroes::display(self.row, id.trim()) == Some("Infinite Wishes"))
                    .then_some(tier.trim())
            });
        let tier = tiers.next()?.parse::<u32>().ok()?;
        (tiers.next().is_none() && tier <= 3).then(|| 120 - 15 * tier)
    }

    pub(super) fn shard_value(&self, id: &str) -> Option<(u8, String)> {
        if id == "AP_For_Dream_Shards_Stack" {
            // A lower bound only. A resumed run can have earlier spending.
            let dmg = self.row.get("observed_shop_spent")?.as_u64()? / 150;
            if dmg > 0
                && self.row.get("hero_count")?.as_u64()? == 1
                && !crate::coach::party(self.row)
            {
                let score = if self.late { 72 } else { 66 };
                return Some((
                    score + 3 * dmg.min(6) as u8,
                    format!("At least +{dmg} DMG from shop spending"),
                ));
            }
        }
        if !id.starts_with("Power_Up_Grimoire_Dream_Shard_") {
            return None;
        }
        let cash = balance(self.row)?;
        let (_, amount, _) = grimoire(id)?;
        // Devil's Pocket diverts income until full. Its progress is unknown.
        if self.has("Curse_Stack_Shard_Quest")
            || self.has("Double_Shard")
            || self.set("AP_For_Dream_Shards_Stack")
            || self.skills.contains(&"Fiery Golden Eyes")
            || self.row.get("inventory_status").and_then(|v| v.as_str()) != Some("reconciled")
        {
            return None;
        }
        let total = cash.checked_add(u32::from(amount))?;
        if let Some(cost) = self.wish_cost()
            && cash < cost
            && cost <= total
        {
            return Some((89, format!("Covers Dream Wish ({cost})")));
        }
        // Give scarce cash more weight when it opens a higher price band.
        let mut score = 61;
        for (price, points) in [(100, 68), (150, 73), (200, 76), (250, 79)] {
            let price = u32::from(estimated_price(self.row, price)?);
            if cash < price && price <= total {
                score = points;
            }
        }
        if self.has("AP_For_Dream_Shards_Stack") || self.skills.contains(&"Raijin Axe") {
            score += 4;
        }
        Some((score, format!("{total} total before bonuses")))
    }
}

pub(crate) fn sandman(row: &Row) -> Option<Advice> {
    let cash = balance(row)?;
    let offers = shop_offers(row)?;
    let build = Build::from(row);
    let stacks = build.stacks?;
    if row.get("inventory_status")?.as_str()? != "reconciled" {
        return None;
    }
    // A free purchase may already have been used. Don't guess its price.
    let possible_free = complete(row, "Reduce_All_DS_Price")
        || (build.uncertain_set_size
            && stacks.get("Reduce_All_DS_Price").and_then(|v| v.as_u64()) == Some(4));
    let mut picks: Vec<_> = offers
        .into_iter()
        .filter_map(|id| build.score(id))
        .filter(|pick| pick.score >= 50)
        .collect();
    build.compare_cards(&mut picks);
    let native = row.get("bridge_provider").and_then(|v| v.as_str()) == Some("native");
    if native
        && complete(row, "Reduce_All_DS_Price")
        && row.get("reduce_sandman_dream_shard_prices")?.as_f64()? == 0.
    {
        super::global_price_factor(row)?;
        // Spend the free purchase on the costlier of similarly useful offers.
        let top = picks.iter().map(|p| p.score).max()?;
        let pick = picks
            .iter()
            .filter(|p| p.score + 5 >= top && (top < 90 || p.score >= 90))
            .max_by_key(|p| (shop_price(p.id), p.score))?;
        return Some(Advice {
            kind: AdviceKind::Suggested,
            title: format!("Sandman · {}", name(pick.id)),
            detail: format!("Free · {}", pick.reason),
            pair: None,
        });
    }
    let mut priced = Vec::new();
    for pick in picks {
        let cost = u32::from(estimated_price(row, shop_price(pick.id)?)?);
        priced.push((pick, cost));
    }
    if possible_free && !native {
        // Only suggest purchases affordable even without the free purchase.
        let (pick, _) = priced
            .iter()
            .filter(|(_, cost)| *cost <= cash)
            .max_by_key(|(pick, cost)| (pick.score, Reverse(*cost)))?;
        return Some(Advice {
            kind: AdviceKind::Suggested,
            title: format!("Sandman · {}", name(pick.id)),
            detail: format!("Check price · {}", pick.reason),
            pair: None,
        });
    }
    // Close scores favor keeping one Wish or a second useful purchase in reach.
    // Never trade away critical healing or a strong set completion for savings.
    let wish = build.wish_cost().filter(|&n| n <= cash);
    let mut best = priced.iter().max_by_key(|(pick, cost)| {
        let left = cash.checked_sub(*cost);
        let keeps_option = left.is_some_and(|n| {
            wish.is_some_and(|w| w <= n)
                || priced
                    .iter()
                    .any(|(other, price)| other.id != pick.id && *price <= n && other.score >= 70)
        });
        let score = if keeps_option && pick.score < 90 {
            (pick.score + 5).min(89)
        } else {
            pick.score
        };
        (left.is_some(), score, Reverse(*cost))
    })?;
    let mut discount_first = None;
    if !build.fragile
        && !build.late
        && matches!(row.get("chapter").and_then(|v| v.as_u64()), Some(0 | 1))
    {
        // A temporary buff can put a near-affordable set or upgrade out of reach.
        if best.1 <= cash
            && best.0.score < 80
            && let Some(target) = priced
                .iter()
                .filter(|(p, cost)| {
                    p.score >= 94 && *cost > cash && *cost - cash <= 40.min(*cost / 5)
                })
                .max_by_key(|(p, cost)| (p.score, Reverse(*cost)))
        {
            best = target;
        }
        // Reorder only the best affordable pair, at current prices and
        // without changing a Shaping pool or using a reserved Wish.
        let discount = |p: &super::Pick| p.copy.unwrap_or(p.id) == "Reduce_All_DS_Price";
        if (70..90).contains(&best.0.score)
            && !discount(&best.0)
            && !best.0.id.contains("Duplicate")
            && row
                .get("reduce_sandman_dream_shard_prices")
                .and_then(|v| v.as_f64())
                == Some(1.)
            && let Some(second) = priced
                .iter()
                .filter(|(p, cost)| {
                    p.id != best.0.id
                        && p.score >= 70
                        && best.1 + *cost + wish.unwrap_or_default() <= cash
                })
                .max_by_key(|(p, cost)| (p.score, Reverse(*cost)))
            && discount(&second.0)
        {
            discount_first = Some(format!("Dreamcatcher discounts {}", name(best.0.id)));
            best = second;
        }
    }
    let (pick, cost) = best;
    let cost = *cost;
    let (kind, tag, detail) = if cost > cash {
        (
            AdviceKind::Info,
            "Save for",
            format!(
                "~{cost} shards · {} more needed · {}",
                cost - cash,
                pick.reason
            ),
        )
    } else {
        let left = cash - cost;
        let reason = if let Some(reason) = discount_first.as_deref() {
            reason
        } else if wish.is_some_and(|n| left < n) {
            "Uses Dream Wish funds"
        } else if pick.id == "Power_Up_Sandman_Minor_Reroll" && build.has("Reroll_To_Dream_Shards")
        {
            "Coin pays on Star spend"
        } else {
            &pick.reason
        };
        (
            AdviceKind::Suggested,
            "Sandman",
            format!("~{cost} shards · {left} left · {reason}"),
        )
    };
    Some(Advice {
        kind,
        title: format!("{tag} · {}", name(pick.id)),
        detail,
        pair: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Snapshot, hud};
    use serde_json::{Value, json};

    fn shop() -> Value {
        json!({"shop":1,"selection_screen":"SandmanMenu","selection_kind":"shop",
            "selection_serial":24,"shop_slots_status":"sampled","shop_slots_matched":6,
            "hero_name":"Pied Piper","hero_count":1,"hp":152.2,"max_hp":160,"chapter":1,
            "inventory_status":"reconciled","item_stacks":{"Reroll_To_Dream_Shards":1,"Damage_Power":2},
            "shards":55,"rerolls":2,"dream_shard_costs_modifier":1,
            "reduce_all_dream_shard_prices":1,"reduce_sandman_dream_shard_prices":1,
            "stock_probe":"Extra_MO_Choice;Power_Up_Sandman_Minor_Reroll",
            "shop_slots":concat!("Power_Up_Sandman_Minor_Reroll=0|Power_Up_Sandman_Minor_Heal=0|",
                "Power_Up_Sandman_Medium_Duplicate_Rare_Object=0|Reduce_All_DS_Price=0|",
                "Power_Up_Sandman_Major_Duplicate_Epic_Object=0|Dash_Gain_Charge=0")})
    }

    fn advice(row: &Value) -> Option<(String, String)> {
        hud::advice(&Snapshot::Fresh(row.as_object().unwrap().clone()))
    }

    #[test]
    fn piper_can_buy_a_star_then_sees_the_new_shortfall() {
        let mut row = shop();
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Sandman · Star Fragment");
        assert!(detail.starts_with("~50 shards · 5 left"));
        row["shards"] = json!(5);
        row["shop_slots_status"] = json!("pending");
        assert!(advice(&row).is_none());
        row["shop_slots_status"] = json!("sampled");
        row["shop_slots"] = json!(
            row["shop_slots"]
                .as_str()
                .unwrap()
                .replace("Minor_Reroll", "Minor_Strength")
        );
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Save for · Dream of Power");
        assert!(detail.contains("70 more needed"));
    }

    #[test]
    fn sold_and_duplicate_slots_are_independent_and_price_uses_whole_shards() {
        let mut row = shop();
        row["shop_slots"] = json!(concat!(
            "Power_Up_Sandman_Minor_Reroll=1|Power_Up_Sandman_Minor_Reroll=0|",
            "Damage_Power=1|Damage_Attack=1|Damage_Special=1|Dash_Gain_Charge=1"
        ));
        row["shop_bought_ids"] = json!("Power_Up_Sandman_Minor_Reroll");
        row["reduce_all_dream_shard_prices"] = json!(0.9);
        row["shards"] = json!(44.99);
        assert!(advice(&row).unwrap().0.starts_with("Save for"));
        row["shards"] = json!(45.01);
        assert!(advice(&row).unwrap().1.starts_with("~45 shards · 0 left"));
        row["shop_slots"] = json!(row["shop_slots"].as_str().unwrap().replace("=0", "=1"));
        assert!(advice(&row).is_none());
    }

    #[test]
    fn no_budget_guess_for_unverified_stock_balance_or_prices() {
        for (k, v) in [
            ("hero_name", json!(null)),
            ("hp", json!(null)),
            ("hero_count", json!(2)),
            ("hero_count", json!(0)),
            ("game_session_size", json!(2)),
            ("shards", json!(-1)),
            ("shards", json!(null)),
            ("shop_slots_matched", json!(5)),
            ("shop_slots", json!("Damage_Attack=0")),
            ("shop_slots_status", json!("pending")),
            ("selection_blocked", json!(true)),
            ("inventory_status", json!("partial")),
            ("dream_shard_costs_modifier", json!(1.5)),
            ("reduce_all_dream_shard_prices", json!(null)),
        ] {
            let mut row = shop();
            row[k] = v;
            assert!(advice(&row).is_none(), "{k}");
        }
    }

    #[test]
    fn native_dreamcatcher_consumes_one_free_purchase() {
        let mut row = shop();
        row["bridge_provider"] = json!("native");
        row["shards"] = json!(0);
        row["item_stacks"] = json!({"Reduce_All_DS_Price":5,"Damage_Power":2});
        row["reduce_all_dream_shard_prices"] = json!(0.59049);
        row["reduce_sandman_dream_shard_prices"] = json!(0.);
        row["shop_slots"] = json!(
            "Power_Up_Sandman_Minor_Reroll=0|Power_Up_Sandman_Minor_Shield=0|Dash_Deal_Damage=0|Power_Up_Sandman_Medium_Duplicate_Object=0|Reduce_Primary_CD=0|Power_Up_Sandman_Major_Duplicate_Epic_Object=0"
        );
        let (title, detail) = advice(&row).unwrap();
        assert!(detail.starts_with("Free · "));
        row["item_stacks"]["Reduce_All_DS_Price"] = json!(3);
        assert!(advice(&row).is_none());
        row["item_stacks"]["Reduce_All_DS_Price"] = json!(5);
        row["reduce_sandman_dream_shard_prices"] = json!(1.);
        row["shards"] = json!(970);
        let (_, detail) = advice(&row).unwrap();
        assert!(
            detail.contains("left") && !detail.contains("Free"),
            "{title} {detail}"
        );
    }

    #[test]
    fn dreamcatcher_uncertainty_hides_prices_but_keeps_affordable_advice() {
        let mut row = shop();
        row["melody_seen"] = json!(true);
        row["reduce_all_dream_shard_prices"] = json!(0.6561);
        row["shop_slots"] = json!(concat!(
            "Power_Up_Sandman_Minor_Heal=0|Power_Up_Sandman_Minor_Shield=0|",
            "Power_Up_Sandman_Medium_Duplicate_Object=1|Power_Up_Sandman_Medium_Upgrade_2_Talent=0|",
            "Power_Up_Sandman_Major_Duplicate_Epic_Object=0|Power_Up_Sandman_Major_Upgrade_Talent_To_Legendary=0"
        ));
        for n in [4, 5] {
            row["item_stacks"] = json!({"Reduce_All_DS_Price":n});
            row["shards"] = json!(425);
            let (_, detail) = advice(&row).unwrap();
            assert!(detail.starts_with("Check price") && !detail.contains("left"));
            row["shards"] = json!(0);
            assert!(advice(&row).is_none());
        }
    }

    #[test]
    fn close_scores_can_leave_room_for_another_purchase() {
        let mut row = shop();
        row["shop_slots"] = json!(concat!(
            "Power_Up_Sandman_Minor_Strength=0|Reroll_To_Dream_Shards=0|",
            "Power_Up_Sandman_Medium_Upgrade_2_Talent=0|Damage_Power=1|Damage_Attack=1|Damage_Special=1"
        ));
        row["talent_count"] = json!(2);
        row["talent_tiers"] = json!("PrimaryWideSpread=0 | DefenseSpawnPets=2");
        row["shards"] = json!(200);
        assert_eq!(advice(&row).unwrap().0, "Sandman · Dream of Power");
        row["shards"] = json!(300);
        assert_eq!(advice(&row).unwrap().0, "Sandman · Sand of Knowledge");
    }

    #[test]
    fn dreamcatcher_precedes_the_best_affordable_second_purchase() {
        let mut row = shop();
        row["shop_slots"] = json!(concat!(
            "Power_Up_Sandman_Minor_Strength=0|Reduce_All_DS_Price=0|",
            "Power_Up_Sandman_Medium_Upgrade_2_Talent=0|Damage_Power=1|Damage_Attack=1|Damage_Special=1"
        ));
        row["talent_count"] = json!(2);
        row["talent_tiers"] = json!("PrimaryWideSpread=0 | DefenseSpawnPets=2");
        row["shards"] = json!(200);
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Sandman · Dreamcatcher");
        assert!(detail.ends_with("Dream of Power"));
        // Knowledge and Power now fit together and both outrank the discount.
        row["shards"] = json!(300);
        assert_eq!(advice(&row).unwrap().0, "Sandman · Sand of Knowledge");
    }

    #[test]
    fn critical_heal_wins_and_shaping_needs_an_eligible_target() {
        let mut row = shop();
        row["hp"] = json!(20);
        row["shards"] = json!(320);
        assert_eq!(advice(&row).unwrap().0, "Sandman · Gingerbread Man");
        row["hp"] = json!(160);
        row["item_stacks"] = json!({"Reduce_Primary_CD":2});
        assert_eq!(advice(&row).unwrap().0, "Sandman · Grandiose Shaping");
        row["item_stacks"] = json!({});
        assert_ne!(advice(&row).unwrap().0, "Sandman · Grandiose Shaping");
    }

    #[test]
    fn only_a_single_eligible_object_is_named_for_shaping() {
        let mut row = shop();
        row["shards"] = json!(300);
        row["item_stacks"] = json!({"Reduce_Primary_CD":2,"Damage_Attack":1});
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Sandman · Grandiose Shaping");
        assert!(detail.contains("Raven Claw") && detail.contains("+40% Power"));
        row["item_stacks"]["Reduce_Dash_CD"] = json!(1);
        let (_, detail) = advice(&row).unwrap();
        assert!(!detail.contains("Raven Claw"));
    }

    #[test]
    fn two_epics_can_outperform_one_legendary_upgrade() {
        let mut row = shop();
        row["shop_slots"] = json!(concat!(
            "Power_Up_Sandman_Medium_Upgrade_2_Talent=0|Power_Up_Sandman_Major_Upgrade_Talent_To_Legendary=0|",
            "Damage_Power=1|Damage_Attack=1|Damage_Special=1|Dash_Gain_Charge=1"
        ));
        row["shards"] = json!(300);
        row["talent_count"] = json!(4);
        row["talent_tiers"] =
            json!("AttackMoveSpeed=2|PrimaryWideSpread=2|DashTrap=3|UltimatePower1=4");
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Sandman · Sand of Knowledge");
        assert!(detail.contains("two Epics"));
        row["item_stacks"]["Damage_Per_Legendary_Skill"] = json!(1);
        assert!(advice(&row).unwrap().1.contains("+20 DMG"));
        row["talent_tiers"] =
            json!("AttackMoveSpeed=0|PrimaryWideSpread=2|DashTrap=3|UltimatePower1=4");
        assert_eq!(advice(&row).unwrap().0, "Sandman · Sand of Enlightenment");
        row["talent_tiers"] =
            json!("AttackMoveSpeed=3|PrimaryWideSpread=3|DashTrap=3|UltimatePower1=4");
        assert!(advice(&row).is_none());
    }

    #[test]
    fn short_saving_window_preserves_set_completion_but_never_delays_healing() {
        let mut row = shop();
        row["shop_slots"] = json!(concat!(
            "Power_Up_Sandman_Minor_Heal=0|Power_Up_Sandman_Minor_Strength=0|",
            "Power_Up_Sandman_Major_Duplicate_Epic_Object=0|Damage_Power=1|Damage_Attack=1|Damage_Special=1"
        ));
        row["item_stacks"] = json!({"Reduce_Primary_CD":2});
        row["shards"] = json!(230);
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Save for · Grandiose Shaping");
        assert!(detail.contains("20 more needed") && detail.contains("Raven Claw"));
        row["run_modifiers"] = json!("OneChapter");
        assert_eq!(advice(&row).unwrap().0, "Sandman · Dream of Power");
        row.as_object_mut().unwrap().remove("run_modifiers");
        row["hp"] = json!(20);
        assert_eq!(advice(&row).unwrap().0, "Sandman · Gingerbread Man");
        row["hp"] = json!(160);
        row["shards"] = json!(180);
        assert_eq!(advice(&row).unwrap().0, "Sandman · Dream of Power");
        row["shards"] = json!(230);
        row["chapter"] = json!(2);
        assert_eq!(advice(&row).unwrap().0, "Sandman · Dream of Power");
    }

    #[test]
    fn buy_dreamcatcher_first_only_if_both_purchases_fit_before_the_discount() {
        let mut row = shop();
        row["shop_slots"] = json!(concat!(
            "Power_Up_Sandman_Medium_Upgrade_2_Talent=0|Reduce_All_DS_Price=0|",
            "Damage_Power=1|Damage_Attack=1|Damage_Special=1|Dash_Gain_Charge=1"
        ));
        row["talent_count"] = json!(2);
        row["talent_tiers"] = json!("AttackMoveSpeed=0|DashTrap=2");
        row["shards"] = json!(300);
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Sandman · Dreamcatcher");
        assert!(detail.contains("Dreamcatcher discounts Sand of Knowledge"));
        row["shards"] = json!(299);
        assert_eq!(advice(&row).unwrap().0, "Sandman · Sand of Knowledge");
        row["shards"] = json!(300);
        row["shop_slots"] = json!(
            row["shop_slots"]
                .as_str()
                .unwrap()
                .replace("Price=0", "Price=1")
        );
        assert_eq!(advice(&row).unwrap().0, "Sandman · Sand of Knowledge");
    }

    #[test]
    fn minor_shaping_can_buy_the_discount_before_a_temporary_buff() {
        let mut row = shop();
        row["shop_slots"] = json!(concat!(
            "Power_Up_Sandman_Minor_Strength=0|Power_Up_Sandman_Medium_Duplicate_Common_Object=0|",
            "Power_Up_Sandman_Medium_Upgrade_2_Talent=0|Damage_Power=1|Damage_Attack=1|Damage_Special=1"
        ));
        row["item_stacks"] = json!({"Reduce_All_DS_Price":1,"Damage_Attack":1});
        row["reduce_all_dream_shard_prices"] = json!(0.9);
        row["talent_count"] = json!(2);
        row["talent_tiers"] = json!("AttackMoveSpeed=0|DashTrap=0");
        row["shards"] = json!(212);
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Sandman · Minor Shaping");
        assert!(detail.contains("Dreamcatcher discounts Dream of Power"));
        row["item_stacks"]["Reroll_To_Dream_Shards"] = json!(1);
        assert!(!advice(&row).unwrap().1.contains("Dreamcatcher"));
    }

    #[test]
    fn inflation_needs_matching_modifier_and_price_telemetry() {
        let mut row = shop();
        row["run_modifiers"] = json!("DayOnly|HigherPrices");
        assert!(advice(&row).is_none());
        row["dream_shard_costs_modifier"] = json!(2);
        row["reduce_all_dream_shard_prices"] = json!(0.9);
        assert!(advice(&row).unwrap().1.contains("~90 shards"));
        row["shards"] = json!(180);
        let (title, detail) = advice(&row).unwrap();
        assert_eq!(title, "Sandman · Dreamcatcher");
        assert!(detail.contains("~180 shards") && detail.contains("inflated"));
        row["run_modifiers"] = json!("DayOnly");
        assert!(advice(&row).is_none());
    }

    #[test]
    fn grimoire_weights_buying_power_without_promising_diverted_income() {
        let mut row = shop();
        let reward = |r: &Value| {
            Build::from(r.as_object().unwrap())
                .score("Power_Up_Grimoire_Dream_Shard_High")
                .unwrap()
        };
        let low = reward(&row);
        assert!(low.reason.contains("295 total"));
        row["shards"] = json!(325);
        assert!(low.score > reward(&row).score);
        row["item_stacks"] = json!({"Curse_Stack_Shard_Quest":1});
        assert!(!reward(&row).contextual);
    }

    #[test]
    fn dream_wish_breakpoint_tracks_the_upgrade_tier() {
        let mut row = shop();
        row["hero_name"] = json!("Aladdin");
        row["held_talents"] = json!("UltimatePower1|Ultimate1MoreWish");
        row["talent_tiers"] = json!("UltimatePower1=4 | Ultimate1MoreWish=2");
        row["shards"] = json!(100);
        let b = Build::from(row.as_object().unwrap());
        assert_eq!(b.wish_cost(), Some(90));
        assert!(advice(&row).unwrap().1.contains("Dream Wish funds"));
        row["shards"] = json!(0);
        let b = Build::from(row.as_object().unwrap());
        assert!(
            b.score("Power_Up_Grimoire_Dream_Shard_Low")
                .unwrap()
                .reason
                .contains("Covers Dream Wish")
        );
    }

    #[test]
    fn eggs_count_only_observed_spend_not_cash_on_hand() {
        let mut row = shop();
        let egg = |r: &Value| {
            Build::from(r.as_object().unwrap())
                .score("AP_For_Dream_Shards_Stack")
                .unwrap()
        };
        row["shards"] = json!(900);
        let base = egg(&row);
        row["observed_shop_spent"] = json!(149);
        assert_eq!(egg(&row).score, base.score);
        row["observed_shop_spent"] = json!(300);
        row["shards"] = json!(0);
        assert!(egg(&row).score > base.score);
        assert!(egg(&row).reason.contains("At least +2 DMG"));

        for field in ["game_session_size", "reported_players"] {
            let mut party = row.clone();
            party[field] = json!(2);
            let observed = egg(&party);
            party.as_object_mut().unwrap().remove("observed_shop_spent");
            assert_eq!(observed.score, egg(&party).score);
            assert!(!observed.reason.contains("shop spending"));
        }
    }
}
