use crate::coach::{Advice, AdviceKind, Row};
use crate::melodies::Melody;
use serde_json::Value;

pub enum Screen {
    Normal,
    Blocked,
    Hint(Advice),
}

fn hint(title: &str, detail: &str) -> Screen {
    Screen::Hint(Advice {
        kind: AdviceKind::Info,
        pair: None,
        title: title.into(),
        detail: detail.into(),
    })
}

// Older collectors also retain UI transitions in a rolling event buffer.
pub fn classify(row: &Row) -> Screen {
    let text = |k: &str| row.get(k).and_then(Value::as_str);
    let flag = |k: &str| row.get(k).and_then(Value::as_u64) == Some(1);
    if row.get("selection_blocked") == Some(&Value::Bool(true))
        || row.get("hero_binding_lost") == Some(&Value::Bool(true))
    {
        return Screen::Blocked;
    }
    let mut class = text("selection_screen");
    for i in (1..=12).rev() {
        let event = text(&format!("choice_{i}_event"));
        if !matches!(event, Some("ui:open" | "ui:close")) {
            continue;
        }
        let ui = text(&format!("choice_{i}_class"));
        if event == Some("ui:open") {
            match ui {
                Some(
                    "InventoryMenu" | "EscapeGameMenu" | "SocialOptionsMenu" | "Modal"
                    | "LoadingScreen",
                ) => return Screen::Blocked,
                Some("MagicMirrorMenu" | "SelectionMenu" | "SandmanMenu") => class = class.or(ui),
                _ => (),
            }
        }
        break;
    }
    let low = match (
        row.get("hp").and_then(Value::as_f64),
        row.get("max_hp").and_then(Value::as_f64),
    ) {
        (Some(h), Some(m)) if m > 0. => h / m < 0.45,
        _ => false,
    };
    let risky = low
        || row
            .get("revives")
            .and_then(Value::as_u64)
            .is_some_and(|v| v <= 1);
    let no_rolls = row.get("rerolls").and_then(Value::as_u64) == Some(0);
    if class == Some("MagicMirrorMenu") {
        return hint(
            "Magic Mirror · Duplicate",
            if risky {
                "Favor defensive copies if offered"
            } else if Melody::LuckyHans.completed(row) {
                "Lucky Hans · Sets need 4 Common, 3 Rare or 2 Epic copies"
            } else {
                "Compare the next set bonus with the shard cost"
            },
        );
    }
    if class == Some("SandmanMenu") || flag("shop") {
        if let Some(advice) = crate::items::sandman(row) {
            return Screen::Hint(advice);
        }
        if Melody::Sheherazad.completed(row) {
            return hint("Sandman · Sheherazad", Melody::Sheherazad.info().effect);
        }
        return Screen::Normal;
    }
    if flag("skill_menu")
        || text("selection_kind") == Some("talent")
        || text("selection_flow") == Some("talent")
    {
        if let Some(advice) = crate::heroes::ultimate(row) {
            return Screen::Hint(advice);
        }
        if crate::heroes::upgrade_selection(row) {
            return hint("Ultimate upgrade", "");
        }
        if text("talent_stage") == Some("ultimate") {
            return hint("Ultimate selection", "Check the ability and its cooldown");
        }
        if (row.get("talent_count").and_then(Value::as_u64) == Some(0)
            || text("talent_stage") == Some("starting"))
            && flag("skill_menu")
        {
            if let Some(advice) = crate::coach::recommend(row) {
                return Screen::Hint(advice);
            }
            return hint(
                "Starting talent",
                "Choose the playstyle you want for this run",
            );
        }
        return Screen::Normal;
    }
    if class != Some("SelectionMenu") && !flag("item_menu") {
        if class.is_none()
            && text("selection_kind").is_none()
            && let Some(melody) = text("melody_notice")
                .and_then(Melody::parse)
                .filter(|m| m.completed(row))
        {
            let info = melody.info();
            return hint(info.name, info.effect);
        }
        return Screen::Normal;
    }
    if text("stock_probe_status") == Some("awaiting_reroll") {
        return Screen::Blocked;
    }
    let source = text("selection_context")
        .or_else(|| text("interaction_source"))
        .unwrap_or_default();
    let context = source.to_ascii_lowercase();
    let trade = if risky {
        "Avoid health costs. Protect your core talents"
    } else if no_rolls {
        "Favor rerolls or upgrades over a full reset"
    } else {
        "Weigh the reward against lost items or abilities"
    };
    if context.contains("corpse") || context.contains("altar") {
        return Screen::Blocked;
    }
    if context.contains("refugee") {
        return hint("Refugees’ Camp", trade);
    }
    if let Some(pick) = crate::item_coach::room_pick(row) {
        return Screen::Hint(pick);
    }
    if context.contains("grimoire") {
        return hint(
            "Grimoire · Reward",
            if risky {
                "Favor armor or vitality if offered"
            } else {
                "Look for damage or critical chance"
            },
        );
    }
    if context.contains("astral") {
        return hint(
            "Astral Shrine",
            if no_rolls {
                "Look for rerolls"
            } else {
                "Favor an upgrade if your build is working"
            },
        );
    }
    if context.contains("wishing_well") || context.starts_with("well_") {
        if let Some(pick) = crate::item_coach::reward_pick(row) {
            return Screen::Hint(pick);
        }
        if crate::item_coach::reward_names(row).is_some() {
            return Screen::Normal;
        }
        return hint("No suggestion · Wishing Well", "");
    }
    if context.contains("melody") || context == "harpe" {
        // A recent harp event can linger when the next item menu opens.
        if crate::item_coach::verified_ids(row).is_some() {
            return Screen::Normal;
        }
        if let Some(melody) = text("melody_notice")
            .and_then(Melody::parse)
            .or_else(|| Melody::parse(source))
            .filter(|m| m.completed(row))
        {
            let info = melody.info();
            return hint(info.name, info.effect);
        }
        // A newly started melody may still be hidden in the game.
        return hint(
            "Melody",
            if crate::melodies::at_limit(row) {
                "Three melodies complete · Extra notes grant XP"
            } else {
                "Collect notes to complete the melody"
            },
        );
    }
    if context.contains("hourglass") {
        return hint(
            "Hourglass of Dreams",
            if Melody::Otohime.completed(row) {
                "Otohime · The hourglass empties 25% slower"
            } else if Melody::Hansel.completed(row) {
                "Awakening grants +8 DMG every 20s but costs rewards"
            } else {
                "Check the rewards saved from the previous chapter"
            },
        );
    }
    if context.contains("fountain") || context.contains("sacrificial_idol") {
        if Melody::Lady.completed(row)
            && (context.contains("health_fountain")
                || context.contains("healing_fountain")
                || context.contains("sacrificial_idol"))
        {
            return hint(
                "Lady of the Lake",
                if context.contains("idol") {
                    "Double DMG reward · Check the health cost"
                } else {
                    "Double Vitality from this fountain"
                },
            );
        }
        if !risky
            && Melody::Galahad.completed(row)
            && (context.contains("health_fountain") || context.contains("healing_fountain"))
        {
            return hint(
                "Galahad",
                "Full heal at dawn and dusk · Save the fountain if safe",
            );
        }
        return hint("Fountain", trade);
    }
    if context.contains("quest") {
        if let Some(pick) = crate::item_coach::reward_pick(row) {
            return Screen::Hint(pick);
        }
        if crate::item_coach::reward_names(row).is_some() {
            return Screen::Normal;
        }
        return hint(
            "Quest reward",
            if risky {
                "Prioritize survival if offered"
            } else {
                "Look for a bonus that fits your main ability"
            },
        );
    }
    if class == Some("SelectionMenu")
        && !flag("item_menu")
        && text("selection_flow") != Some("chest")
    {
        return hint("Interaction · Check the cost", trade);
    }
    Screen::Normal
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_completed_melodies_change_contextual_hints() {
        for (context, melody, effect) in [
            ("Hourglass_Of_Dreams", "Otohime_Melody", "25% slower"),
            ("sacrificial_idol", "Lady_Of_The_Lake_Melody", "Double DMG"),
            (
                "healing_fountain",
                "Lady_Of_The_Lake_Melody",
                "Double Vitality",
            ),
            ("mirror", "Lucky_Hans_Melody", "2 Epic"),
        ] {
            let mut row = json!({"selection_screen":if context=="mirror" {"MagicMirrorMenu"}else{"SelectionMenu"},
                "selection_context":context,"pending_melody":melody});
            let detail = |r: &Value| match classify(r.as_object().unwrap()) {
                Screen::Hint(a) => a.detail,
                _ => panic!("missing hint"),
            };
            assert!(!detail(&row).contains(effect));
            row["completed_melodies"] = json!(melody);
            assert!(detail(&row).contains(effect));
        }
    }

    #[test]
    fn well_ranks_verified_rewards_only() {
        let mut r = json!({"selection_screen":"SelectionMenu","item_menu":1,
            "selection_kind":"item_or_reward","selection_context":"wishing_well","rerolls":0,
            "stock_probe":"Power_Up_Critical_Damage|Power_Up_Damage|Power_Up_Sandman_Minor_Reroll",
            "stock_sources":"owner_resource|owner_resource|owner_resource"});
        let title = |v: &Value| match classify(v.as_object().unwrap()) {
            Screen::Hint(a) => a.title,
            _ => panic!("missing Well advice"),
        };
        assert!(title(&r).contains("Star Fragment"));
        r["selection_context"] = json!("well_easy");
        r["stock_probe"] = json!("Healing_Effect|Defense_To_Damage|Reduce_All_DS_Price");
        assert!(title(&r).starts_with("Pick "));
        r["stock_sources"] = json!("owner_resource|owner_resource|unknown");
        assert_eq!(title(&r), "No suggestion · Wishing Well");
    }

    #[test]
    fn quest_items_take_priority_over_generic_advice() {
        let mut r = json!({"selection_screen":"SelectionMenu","item_menu":1,
            "selection_kind":"item_or_reward","selection_context":"story_quest",
            "level":8,"revives":4,"rerolls":2,"hp":268,"max_hp":268,
            "stock_probe":"Upgrade_All_Talents_Once|Dash_Apply_Vulnerable|Avoid_Death_Once_Per_Chapter",
            "stock_sources":"owner_resource|owner_resource|owner_resource"});
        let screen = |v: &Value| classify(v.as_object().unwrap());
        assert!(matches!(screen(&r), Screen::Hint(a) if a.title.contains("Sun Crown")));
        r["stock_sources"] = json!("owner_resource|owner_resource|unknown");
        assert!(matches!(screen(&r), Screen::Hint(a) if a.title=="Quest reward"));
        r["stock_probe_status"] = json!("awaiting_reroll");
        assert!(matches!(screen(&r), Screen::Blocked));
    }

    #[test]
    fn screen_precedence_and_close() {
        let mut r = json!({"selection_screen":"MagicMirrorMenu","item_menu":1});
        let title = |v: &Value| match classify(v.as_object().unwrap()) {
            Screen::Hint(a) => a.title,
            Screen::Blocked => "blocked".into(),
            _ => "normal".into(),
        };
        assert!(title(&r).contains("Mirror"));
        r["selection_blocked"] = json!(true);
        assert_eq!(title(&r), "blocked");
        r["selection_blocked"] = json!(false);
        r["selection_screen"] = json!("SelectionMenu");
        for (context, expected) in [
            ("grimoire_easy", "Grimoire"),
            ("Refugee_Scenario_Corpse_Reward_Rand_Dmg", "blocked"),
            ("Altar_Of_Heroes", "blocked"),
            ("Hourglass_Of_Dreams", "Hourglass"),
            ("Refugee_Scenario_Old_Man_3", "Refugees"),
            ("astral_medium", "Astral"),
            ("wishing_well", "Wishing"),
            ("The_Tailor_Melody", "Melody"),
        ] {
            r["selection_context"] = json!(context);
            assert!(title(&r).contains(expected));
        }
        r["skill_menu"] = json!(1);
        assert_eq!(title(&r), "normal");
        let mut old = json!({"choice_1_event":"ui:open","choice_1_class":"MagicMirrorMenu"});
        assert!(title(&old).contains("Mirror"));
        old["choice_2_event"] = json!("ui:close");
        old["choice_2_class"] = json!("MagicMirrorMenu");
        assert_eq!(title(&old), "normal");
    }

    #[test]
    fn melody_completion_hints_are_exact_and_do_not_displace_offers() {
        for (id, name, notes) in [
            ("Fairy_Godmother", "Fairy Godmother", 4),
            ("Galahad", "Galahad", 4),
            ("Lady_Of_The_Lake", "Lady of the Lake", 4),
            ("Turtle", "Tortoise", 4),
            ("Hansel_&_Gretel", "Hansel and Gretel", 5),
            ("Merry_Men", "Merry Men", 5),
            ("The_Goose_Girl", "The Goose Girl", 5),
            ("The_Tailor", "The Little Tailor", 5),
            ("Long_John_Silver", "Long John Silver", 6),
            ("Lucky_Hans", "Lucky Hans", 6),
            ("Otohime", "Otohime", 6),
            ("Sherazade", "Sheherazad", 6),
        ] {
            let id = format!("{id}_Melody");
            let mut r = json!({"selection_screen":"SelectionMenu","selection_context":id,"pending_melody":id});
            let screen = |v: &Value| classify(v.as_object().unwrap());
            assert!(matches!(screen(&r),Screen::Hint(a) if a.title=="Melody"));
            r["completed_melodies"] = json!(id);
            assert_eq!(Melody::parse(&id).unwrap().info().notes, notes);
            assert!(matches!(screen(&r),Screen::Hint(a) if a.title==name));
            r["item_menu"] = json!(1);
            r["selection_kind"] = json!("item_or_reward");
            r["stock_sources"] = json!("owner_resource|owner_resource");
            r["stock_probe"] = json!("Damage_Attack|Damage_Power");
            assert!(matches!(screen(&r), Screen::Normal));
        }
    }

    #[test]
    fn completion_notice_survives_the_next_start_but_yields_to_choices() {
        let mut r = json!({"melody_notice":"Merry_Men_Melody","completed_melodies":"Merry_Men_Melody",
            "pending_melody":"Sherazade_Melody"});
        let screen = |v: &Value| classify(v.as_object().unwrap());
        assert!(matches!(screen(&r), Screen::Hint(a) if a.title=="Merry Men"));
        r["skill_menu"] = json!(1);
        assert!(matches!(screen(&r), Screen::Normal));
        r["skill_menu"] = json!(0);
        r["completed_melodies"] = json!("Unknown_Melody");
        assert!(matches!(screen(&r), Screen::Normal));
    }

    #[test]
    fn distinct_melodies_only_and_no_hidden_shop_inventory() {
        let mut r = json!({"selection_screen":"SelectionMenu","selection_context":"harpe",
            "completed_melodies":"Turtle_Melody|Tortoise_Melody|Unknown_Melody|Otohime_Melody"});
        let screen = |v: &Value| classify(v.as_object().unwrap());
        assert!(matches!(screen(&r),Screen::Hint(a) if !a.detail.contains("XP")));
        r["completed_melodies"] = json!("Turtle_Melody|Otohime_Melody|Sherazade_Melody");
        assert!(matches!(screen(&r),Screen::Hint(a) if a.detail.contains("XP")));
        r["selection_screen"] = json!("SandmanMenu");
        assert!(
            matches!(screen(&r),Screen::Hint(a) if a.detail=="Sandman Dreams restock once after purchase")
        );
        r["selection_blocked"] = json!(true);
        assert!(matches!(screen(&r), Screen::Blocked));
    }

    #[test]
    fn goose_girl_can_flip_a_close_grimoire_pick_but_preserves_amount_and_safety() {
        let mut r = json!({"selection_screen":"SelectionMenu","selection_kind":"item_or_reward","item_menu":1,
            "stock_probe":"Power_Up_Grimoire_Crit_Chance_Low|Power_Up_Grimoire_Damage_Low|Power_Up_Grimoire_Armor_Low",
            "stock_sources":"owner_resource|owner_resource|owner_resource","pending_melody":"Goose_Girl_Melody"});
        let advice = |v: &Value| crate::item_coach::room_pick(v.as_object().unwrap()).unwrap();
        assert!(advice(&r).title.contains("Luck"));
        r["completed_melodies"] = json!("Goose_Girl_Melody");
        assert!(advice(&r).title.contains("War"));
        assert_eq!(advice(&r).detail, "+6 DMG · Also boosts Goose Girl wind");
        r["revives"] = json!(0);
        assert!(advice(&r).title.contains("Protection"));
    }
}
