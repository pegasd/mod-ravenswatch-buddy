use super::*;

// Compare the visible offer with unlocked alternatives at Common. This is a
// build-fit threshold, not a probability model for the next roll.
pub(super) fn late(
    hero: &Hero,
    row: &Row,
    best: &str,
    points: u64,
    score: impl Fn(&Talent) -> Option<u64>,
) -> Option<Advice> {
    let n = |k: &str| row.get(k)?.as_u64();
    let count = n("talent_count")?;
    let stars = n("rerolls")?;
    // A replacement index is local to this menu. A reopened choice may already
    // have used Rain of Stars. Never promise a free roll or trust roll_cost_probe.
    let check_free = crate::modifiers::Modifiers::read(row).rain
        && n("roll_index") == Some(1)
        && row.get("selection_kind").and_then(|v| v.as_str()) == Some("talent")
        && !row.contains_key("candidates_cached")
        && !row.contains_key("roll_stars_before");
    // Use the pending slot even if several levels are queued. Level 10
    // upgrades, starting talents and Ultimates have different pools.
    if !(6..=8).contains(&count)
        || n("level")? <= count
        || (!check_free && stars < 9 - count)
        || row.get("talent_stage")?.as_str()? != "level_up"
        || n("skill_menu") != Some(1)
        || n("item_menu") == Some(1)
        || n("shop") == Some(1)
        || !crate::party::personal_menu(row)
        || row.contains_key("transformed_hero")
        || row.contains_key("hero_binding_lost")
        || row.get("selection_blocked").is_some_and(|v| v == true)
    {
        return None;
    }
    let rank = hero.rank(row)?;
    let held = hero.held(row).collect::<Vec<_>>();
    let mut excluded = held.iter().map(|t| t.name.as_str()).collect::<HashSet<_>>();
    if excluded.len() as u64 != count
        || words(row, "held_talents").count() != held.len()
        || held.iter().filter(|t| t.stage == 0).count() != 1
        || held.iter().filter(|t| t.stage == 2).count() != 1
        || held
            .iter()
            .any(|t| t.stage == 3 || t.rank > rank || t.partner.is_some())
    {
        return None;
    }
    let slots = n("offer_count")?;
    if !(2..=6).contains(&slots) {
        return None;
    }
    for i in 1..=slots {
        let t = hero.lookup(row.get(&format!("offer_{i}"))?.as_str()?)?;
        if t.stage != 1
            || t.partner.is_some()
            || t.rank > rank
            || n(&format!("offer_tier_{i}"))? > 1
            || !excluded.insert(&t.name)
        {
            return None;
        }
    }
    let pool = hero.talents.iter().filter(|t| {
        t.stage == 1 && t.partner.is_none() && t.rank <= rank && !excluded.contains(t.name.as_str())
    });
    let mut total = 0;
    let mut better = 0;
    // A paid roll needs a tier plus a secondary match. Protect the last Star.
    let margin = if check_free {
        7
    } else if stars == 1 {
        21
    } else {
        11
    };
    for talent in pool {
        total += 1;
        if score(talent).is_some_and(|s| s >= points + margin) {
            better += 1;
        }
    }
    if better < 2 || better * 4 < total {
        return None;
    }
    if check_free {
        return Some(Advice {
            kind: AdviceKind::Reroll,
            pair: None,
            title: format!("Reroll if free · Or keep {best}"),
            detail: format!("Rain of Stars · {better} stronger talents unlocked"),
        });
    }
    Some(Advice {
        kind: AdviceKind::Reroll,
        pair: None,
        title: format!("Reroll · Or keep {best}"),
        detail: format!(
            "{better} stronger talents unlocked · {stars} {} left",
            if stars == 1 { "Star" } else { "Stars" }
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn juliet() -> Value {
        json!({"skill_menu":1,"hero_name":"Juliet","hero_rank":5,"level":9,"talent_count":8,
            "held_talents":"AttackCloseCombat|AttackControllerBurst|AttackControllerIgnite|DefenseReload|DefenseRicochet|PowerAttackBackstep|SpecialHeal|UltimatePower1",
            "talent_stage":"level_up","offer_source":"tier_inference","rerolls":2,
            "offer_count":2,"offer_1":"PowerMoreRange","offer_2":"SpecialProjectile","offer_tier_1":0,"offer_tier_2":0})
    }

    fn action(v: &Value) -> Option<Advice> {
        coach::recommend(v.as_object()?).filter(|a| a.kind == AdviceKind::Reroll)
    }

    #[test]
    fn multiplayer_rerolls_require_a_verified_local_hand() {
        let mut row = juliet();
        row.as_object_mut().unwrap().extend(json!({"hero_count":2,"game_session_size":2,
            "bridge_provider":"native","game_build":"verified","selection_kind":"talent","local_confirmed":true}).as_object().unwrap().clone());
        assert!(action(&row).is_none());
        row["local_menu"] = json!(true);
        assert!(action(&row).is_some());
        row["game_session_size"] = json!(3);
        assert!(action(&row).is_none());
    }

    #[test]
    fn rain_only_suggests_checking_a_first_roll_and_keeps_the_fallback() {
        let mut row = juliet();
        row["run_modifiers"] = json!("OneFreeReroll");
        row["selection_kind"] = json!("talent");
        row["rerolls"] = json!(0);
        assert!(action(&row).is_none());
        row["roll_index"] = json!(1);
        assert_eq!(
            action(&row).unwrap().title,
            "Reroll if free · Or keep Longshot"
        );
        row["candidates_cached"] = json!(true);
        assert!(action(&row).is_none());
        row.as_object_mut().unwrap().remove("candidates_cached");
        row["roll_index"] = json!(2);
        assert!(action(&row).is_none());
        row["rerolls"] = json!(2);
        assert!(action(&row).unwrap().detail.contains("2 Stars left"));
    }

    #[test]
    fn keeps_an_offered_fallback_and_rechecks_after_reroll() {
        let mut row = juliet();
        let advice = action(&row).unwrap();
        assert_eq!(advice.title, "Reroll · Or keep Longshot");
        assert!(advice.detail.starts_with("2 stronger"));
        row["offer_1"] = json!("PassiveMoreAmmo");
        assert!(action(&row).is_none());
        assert_eq!(
            coach::recommend(row.as_object().unwrap()).unwrap().title,
            "Suggested · Large Chambers"
        );
    }

    #[test]
    fn uncertain_or_protected_choices_never_spend_a_star() {
        for (k, v) in [
            ("hero_rank", json!(null)),
            ("game_session_size", json!(2)),
            ("offer_tier_1", json!(2)),
            ("offer_2", json!("Ultimate1Upgrade1")),
            ("offer_1", json!("PowerQuestExplode")),
            ("held_talents", json!("AttackBurst")),
            ("talent_count", json!(9)),
            ("talent_stage", json!("ultimate")),
            ("talent_stage", json!("starting")),
            ("rerolls", json!(0)),
            ("rerolls", Value::Null),
            ("hero_binding_lost", json!(true)),
        ] {
            let mut row = juliet();
            row[k] = v;
            row["roll_cost_probe"] = json!(0);
            row["run_modifiers"] = json!("OneFreeReroll");
            assert!(action(&row).is_none(), "{k}");
        }
    }

    #[test]
    fn only_unlocked_regular_alternatives_count_and_last_star_needs_a_larger_gap() {
        let mut v = juliet();
        let evaluate = |v: &Value| {
            let row = v.as_object().unwrap();
            late(identify(row).unwrap(), row, "Longshot", 10, |t| {
                assert_eq!(t.stage, 1);
                assert!(t.partner.is_none() && t.rank <= 5);
                assert!(!matches!(
                    t.name.as_str(),
                    "Longshot" | "Love Sparks" | "Hot Shots"
                ));
                Some(24)
            })
        };
        assert!(evaluate(&v).is_some());
        v["rerolls"] = json!(1);
        assert!(evaluate(&v).is_none());
    }

    #[test]
    fn virtuoso_reserves_stars_by_pending_slot_even_with_queued_levels() {
        let mut row = json!({"skill_menu":1,"hero_name":"Pied Piper","hero_rank":9,"level":10,"talent_count":7,
            "held_talents":"AttackMoveSpeed|BasicPrimaryLongShots|DefenseSpawnPets|PrimaryWideSpread|SpecialImplosive|SpecialSendsAttacks|UltimatePower2",
            "talent_stage":"level_up","offer_source":"tier_inference","rerolls":2,
            "offer_count":2,"offer_1":"TraitExplosivePets","offer_2":"TraitPetsHeal","offer_tier_1":0,"offer_tier_2":0});
        assert!(action(&row).unwrap().title.ends_with("Explosive Rats"));
        row["rerolls"] = json!(1);
        assert!(action(&row).is_none());
    }
}
