use crate::coach::{Advice, AdviceKind, Row};
use crate::melodies::Melody;
use serde_json::Value;

pub enum Screen {
    Normal,
    Blocked,
    UnrankedItems,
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

fn paid_trade(row: &Row, name: &str) -> Option<String> {
    let (base, offer, alternative) = match name {
        "Arjan" => (100, "Duplicate a random object", "Consumable costs 5 Armor"),
        "Lise" => (40, "+5 Vitality", "+1 Vitality free"),
        "Afiong" => (100, "Crit chance and crit damage", "Choose one for free"),
        "Fedelma" => (100, "Full heal and +15 Vitality", "Half heal free"),
        "Finn" => (100, "Random talent upgrade", "Free Strength"),
        _ => return None,
    };
    // Truncate each complete price. Arjan charged 89 at 0.899999976.
    let price = |base: u32| {
        crate::items::global_price_factor(row)
            .map(|factor| (f64::from(base) * factor).floor() as u32)
            .filter(|&n| n > 0)
    };
    let Some(cost) = price(base) else {
        return Some(format!("{offer} · {alternative}"));
    };
    let balance = crate::items::balance(row);
    if balance.is_some_and(|n| n < cost) {
        return Some(match name {
            "Arjan" => format!("Copy costs {cost} shards · {alternative}"),
            "Afiong" => "Take free crit chance or crit damage".into(),
            _ => format!("Costs {cost} shards · {alternative}"),
        });
    }
    Some(match name {
        "Finn" => match price(200) {
            Some(two) if balance.is_none_or(|n| n >= two) => {
                format!("Random talents · 1 for {cost} shards · 2 for {two}")
            }
            _ => format!("{cost} shards · {offer}"),
        },
        "Lise" => format!("{cost} shards for 5 Vitality · {alternative}"),
        _ => format!("{cost} shards · {offer}"),
    })
}

pub(crate) fn context(row: &Row) -> Option<&str> {
    // Room events may belong to a different player. Use the confirmed local interaction.
    if (!crate::coach::party(row)
        || (crate::party::local_menu(row)
            && row.get("selection_kind").and_then(Value::as_str) == Some("refugee")))
        && let Some(s) = row.get("selection_context").and_then(Value::as_str)
    {
        return Some(s);
    }
    row.get("interaction_source").and_then(Value::as_str)
}

// Older collectors also retain UI transitions in a rolling event buffer.
pub fn classify(row: &Row) -> Screen {
    let text = |k: &str| row.get(k).and_then(Value::as_str);
    let flag = |k: &str| row.get(k).and_then(Value::as_u64) == Some(1);
    if row.get("selection_blocked") == Some(&Value::Bool(true)) {
        return Screen::Blocked;
    }
    let mut class = text("selection_screen");
    for slot in crate::telemetry::slots(row).rev() {
        let event = slot.text("event");
        if !matches!(event, Some("ui:open" | "ui:close")) {
            continue;
        }
        let ui = slot.text("class");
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
    // Stock belongs to the open menu. Losing the actor invalidates scoring,
    // but independently verified cards are still safe to display in order.
    if row.get("hero_binding_lost") == Some(&Value::Bool(true)) {
        return if crate::item_coach::item_menu(row)
            && text("stock_probe_status") != Some("awaiting_reroll")
        {
            Screen::UnrankedItems
        } else {
            Screen::Blocked
        };
    }
    if let Some(warning) = crate::grants::catalog_warning(row)
        && (matches!(class, Some("SandmanMenu" | "MagicMirrorMenu"))
            || flag("shop")
            || (crate::item_coach::item_menu(row)
                && text("stock_probe_status") != Some("awaiting_reroll")))
    {
        return hint(warning, "Buddy could not identify an item");
    }
    let low = match (
        row.get("hp").and_then(Value::as_f64),
        row.get("max_hp").and_then(Value::as_f64),
    ) {
        (Some(h), Some(m)) if m > 0. => h / m < 0.45,
        _ => false,
    };
    let rules = crate::modifiers::Modifiers::read(row);
    let risky = rules.no_feathers
        || low
        || row
            .get("revives")
            .and_then(Value::as_u64)
            .is_some_and(|v| v <= 1);
    let no_rolls = !rules.rain && row.get("rerolls").and_then(Value::as_u64) == Some(0);
    if class == Some("MagicMirrorMenu") {
        return hint(
            "Magic Mirror · Duplicate",
            if risky {
                "Prioritize defensive copies"
            } else if Melody::LuckyHans.completed(row) {
                "Lucky Hans · Sets need 4 Common, 3 Rare or 2 Epic copies"
            } else {
                "Check the set bonus before spending shards"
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
        return Screen::Normal;
    }
    if text("stock_probe_status") == Some("awaiting_reroll") {
        return Screen::Blocked;
    }
    let source = context(row).unwrap_or_default();
    let context = source.to_ascii_lowercase();
    let trade = if risky {
        "Avoid health costs and protect your core talents"
    } else {
        "Weigh the reward against lost items or abilities"
    };
    if let Some(offer) = crate::history::corpse::Corpse::parse(source)
        && (!crate::coach::party(row) || crate::party::local_menu(row))
        && text("selection_kind") == Some("refugee")
        && text("selection_context") == Some(source)
    {
        let detail = match (offer.health_cost, risky) {
            (true, true) => "Low reserves · Skip the health gamble",
            (true, false) => "50% chance · Risk losing health",
            (false, true) => "Skip if you can’t risk Vulnerable",
            (false, false) => "50% chance · Risk becoming Vulnerable",
        };
        return hint(&format!("Corpse · {}", offer.reward), detail);
    }
    if context.contains("corpse") || context.contains("altar") {
        return Screen::Blocked;
    }
    if context.contains("refugee") {
        if crate::item_coach::verified_ids(row).is_some() {
            return Screen::Normal;
        }
        let resident = crate::history::scenario_name(source);
        let stars = row.get("rerolls").and_then(Value::as_u64);
        if let Some(name) = resident
            && let Some(detail) = paid_trade(row, name)
        {
            return hint(name, &detail);
        }
        let cost = match resident {
            Some("Shylock") => "Rare → 300 shards · Epic → 450 · Check sets first",
            Some("Maria") => "Swap within a rarity or keep your set and take a consumable",
            Some("Dodger") => "Keep your object for a Star or trade for a random one",
            Some("Wayland") => "Take 20 Vitality to avoid a random ability curse",
            Some("Wandering Crone") if risky => "Take Shield to avoid a random ability curse",
            Some("Wandering Crone") => "+15 Damage costs a random ability for 90s",
            Some("Johann") => "Sacrifice your least-used ability for 90s",
            Some("Victor") if risky => "Protect Vitality · Skip the larger crit trade",
            Some("Victor") => "10 or 30 Vitality for 10% or 20% crit chance",
            Some("Elaine") if low => "Skip · Both choices cost 25% of max HP",
            Some("Elaine") => "25% of max HP for Damage or Armor",
            Some("Shoe Lady") if stars == Some(0) => "Out of Stars · Take the palm for one",
            Some("Shoe Lady") => "Fist · 100 shards · Palm · 1 Star",
            Some("Matchstick") => "Hug for Vitality or trade 5 Armor for 100 shards",
            Some("King’s Man") => "200 shards cost 6 Damage or 10 Armor",
            Some("Hua") if low || stars == Some(0) => "Take the free heal and save your Stars",
            Some("Hua") => "1 Star reveals 3 locations · Healing is free",
            Some("Cowherd") if stars == Some(0) => "Requires at least 1 Star",
            Some("Cowherd") => "1 Star for 160 shards · 2 for 3 consumables",
            Some("Rosina") if risky => "Blue potion · Take 50 Shield",
            Some("Rosina") => "Red · Strength for 90s · Blue · Shield",
            _ => trade,
        };
        return hint(resident.unwrap_or("Refugees’ Camp"), cost);
    }
    if let Some(pick) = crate::item_coach::room_pick(row) {
        return Screen::Hint(pick);
    }
    if context.contains("grimoire") {
        return hint(
            "Grimoire · Reward",
            if risky {
                "Prioritize Armor or Vitality"
            } else {
                "Prioritize DMG or crit chance"
            },
        );
    }
    if context.contains("astral") {
        return hint(
            "Astral Shrine",
            if no_rolls {
                "Prioritize Stars of Fate"
            } else {
                "Favor an upgrade if your build is working"
            },
        );
    }
    if context.contains("wishing_well") || context.starts_with("well_") {
        if let Some(pick) = crate::item_coach::reward_pick(row) {
            return Screen::Hint(pick);
        }
        if crate::item_coach::available_items(row).is_some() {
            return Screen::Normal;
        }
        return hint("No suggestion · Wishing Well", "");
    }
    if context.contains("melody") || context == "harpe" {
        // A recent harp event can linger when the next item menu opens.
        if crate::item_coach::verified_ids(row).is_some() {
            return Screen::Normal;
        }
        if Melody::parse(source).is_some_and(|m| m.completed(row))
            || text("melody_notice").is_some()
        {
            return Screen::Normal;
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
            } else if rules.explorer {
                "Explorer · No boss wake-up timer"
            } else if Melody::Hansel.completed(row) {
                "Awakening grants +8 DMG every 20s but costs rewards"
            } else {
                "Collect your rewards near Sandman"
            },
        );
    }
    if context.contains("fountain") || context.contains("sacrificial_idol") {
        if rules.dry_fountains
            && (context.contains("health_fountain") || context.contains("healing_fountain"))
        {
            return hint("Dried-up Fountains", "No healing from this fountain");
        }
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
            && !rules.day
            && !rules.night
            && !rules.disease
            && !rules.bloodlust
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
        if crate::item_coach::available_items(row).is_some() {
            return Screen::Normal;
        }
        return hint(
            "Quest reward",
            if risky {
                "Prioritize survival"
            } else {
                "Favor your most-used ability"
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
    fn unknown_catalog_item_warns_in_the_shop_and_respects_blocked_menus() {
        let mut row = json!({"grant_totals":"UnlistedObject=1","selection_screen":"SandmanMenu"});
        let row = row.as_object_mut().unwrap();
        crate::grants::annotate(row);
        assert!(
            matches!(classify(row), Screen::Hint(advice) if advice.title == "Item catalog may be out of date")
        );
        row.insert("selection_blocked".into(), json!(true));
        assert!(matches!(classify(row), Screen::Blocked));
        row.remove("selection_blocked");
        row.remove("selection_screen");
        assert!(matches!(classify(row), Screen::Normal));
    }

    #[test]
    fn run_rules_override_fountain_and_melody_hints() {
        let mut r = json!({"selection_screen":"SelectionMenu","selection_context":"healing_fountain",
            "completed_melodies":"Lady_Of_The_Lake_Melody|Galahad_Melody","run_modifiers":"NoFountains"});
        let hint = |v: &Value| match classify(v.as_object().unwrap()) {
            Screen::Hint(a) => a,
            _ => panic!("missing context"),
        };
        assert_eq!(hint(&r).title, "Dried-up Fountains");
        r["selection_context"] = json!("sacrificial_idol");
        assert!(hint(&r).detail.contains("Double DMG"));
        r["selection_context"] = json!("Galahad_Melody");
        r["run_modifiers"] = json!("NoFeathers|NightOnly");
        assert!(matches!(classify(r.as_object().unwrap()), Screen::Normal));
        let text = Melody::Galahad.for_run(r.as_object().unwrap()).effect;
        assert!(!text.contains("+1") && !text.contains("dawn"));
    }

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
    fn generic_interactions_do_not_promise_resets_or_replace_item_offers() {
        let mut r =
            json!({"selection_screen":"SelectionMenu","selection_kind":"other","rerolls":0});
        let read = |r: &Value| classify(r.as_object().unwrap());
        assert!(matches!(read(&r), Screen::Hint(a) if !a.detail.contains("reset")));
        r["interaction_source"] = json!("Refugee_Scenario_Old_Man_2");
        assert!(
            matches!(read(&r), Screen::Hint(a) if a.detail.contains("Rare") && a.detail.contains("Epic"))
        );
        r["item_menu"] = json!(1);
        r["selection_kind"] = json!("item_or_reward");
        r["stock_probe"] = json!("Damage_Attack|Damage_Power");
        r["stock_sources"] = json!("owner_resource|owner_resource");
        assert!(matches!(read(&r), Screen::Normal));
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
            ("Refugee_Scenario_Old_Man_3", "Finn"),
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
            assert_eq!(Melody::parse(&id).unwrap().info().name, name);
            assert!(matches!(screen(&r), Screen::Normal));
            r["item_menu"] = json!(1);
            r["selection_kind"] = json!("item_or_reward");
            r["stock_sources"] = json!("owner_resource|owner_resource");
            r["stock_probe"] = json!("Damage_Attack|Damage_Power");
            assert!(matches!(screen(&r), Screen::Normal));
        }
    }

    #[test]
    fn legacy_completion_notice_stays_silent() {
        let mut r = json!({"melody_notice":"Merry_Men_Melody","completed_melodies":"Merry_Men_Melody",
            "pending_melody":"Sherazade_Melody"});
        let screen = |v: &Value| classify(v.as_object().unwrap());
        assert!(matches!(screen(&r), Screen::Normal));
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

#[test]
fn camp_hints_follow_the_confirmed_deal_and_balance() {
    for (id, name, detail) in [
        ("Old_Woman_4", "Hua", "free heal"),
        ("Old_Man_4", "Arjan", "5 Armor"),
        ("Man_3", "Victor", "Vitality"),
        ("Old_Woman_1", "Shoe Lady", "palm"),
        ("Woman_2", "Elaine", "Skip"),
        ("Child_3", "Lise", "1 Vitality"),
    ] {
        let row = serde_json::json!({"hero_name":"Melusine","hero_count":1,"game_session_size":1,"selection_screen":"SelectionMenu",
            "selection_kind":"refugee","selection_context":format!("Refugee_Scenario_{id}"),
            "rerolls":0,"shards":20,"hp":20,"max_hp":100});
        let Screen::Hint(h) = classify(row.as_object().unwrap()) else {
            panic!("{id}")
        };
        assert_eq!(h.title, name);
        assert!(h.detail.contains(detail), "{name}: {}", h.detail);
    }
}

#[test]
fn arjan_uses_the_global_discount_for_price_and_affordability() {
    let mut row = serde_json::json!({"hero_name":"Pied Piper","hp":90,"hero_count":1,"game_session_size":1,
        "selection_screen":"SelectionMenu","selection_kind":"refugee","selection_context":"Refugee_Scenario_Old_Man_4",
        "shards":89,"dream_shard_costs_modifier":1,"reduce_all_dream_shard_prices":0.8999999761581421,
        "reduce_sandman_dream_shard_prices":0.5});
    let detail = |r: &Value| match classify(r.as_object().unwrap()) {
        Screen::Hint(h) => h.detail,
        _ => panic!("missing Arjan"),
    };
    assert_eq!(detail(&row), "89 shards · Duplicate a random object");
    row["shards"] = 88.into();
    assert_eq!(
        detail(&row),
        "Copy costs 89 shards · Consumable costs 5 Armor"
    );
    row["reduce_all_dream_shard_prices"] = Value::Null;
    assert!(!detail(&row).contains("shards"));
}

#[test]
fn camp_discounts_apply_to_prices_and_balances_but_not_payouts() {
    let mut row = serde_json::json!({"hero_name":"Pied Piper","hp":90,"hero_count":1,"game_session_size":1,
        "selection_screen":"SelectionMenu","selection_kind":"refugee",
        "dream_shard_costs_modifier":1,"reduce_all_dream_shard_prices":0.6561000347137451,
        "reduce_sandman_dream_shard_prices":0.5});
    let detail = |r: &Value| match classify(r.as_object().unwrap()) {
        Screen::Hint(h) => h.detail,
        _ => panic!("missing camp hint"),
    };
    for (id, price, free) in [
        ("Child_3", 26, "+1 Vitality free"),
        ("Woman_1", 65, "Half heal free"),
        ("Woman_3", 65, "Take free crit"),
        ("Old_Man_3", 65, "Free Strength"),
    ] {
        row["selection_context"] = format!("Refugee_Scenario_{id}").into();
        row["shards"] = price.into();
        assert!(detail(&row).starts_with(&format!("{price} shards")));
        row["shards"] = (price - 1).into();
        assert!(detail(&row).contains(free));
    }
    row["shards"] = 130.into();
    assert!(!detail(&row).contains("2 for"));
    row["shards"] = 131.into();
    assert!(detail(&row).contains("1 for 65 shards · 2 for 131"));
    row["selection_context"] = "Refugee_Scenario_Old_Woman_1".into();
    assert!(detail(&row).contains("100 shards"));
}

#[test]
fn lise_requires_reliable_global_prices_and_ignores_shop_discounts() {
    let mut row = serde_json::json!({"dream_shard_costs_modifier":1,
        "reduce_all_dream_shard_prices":1,"reduce_sandman_dream_shard_prices":0.5});
    let detail = |r: &Value| paid_trade(r.as_object().unwrap(), "Lise").unwrap();
    assert!(detail(&row).starts_with("40 shards"));
    row["run_modifiers"] = "HigherPrices".into();
    assert!(!detail(&row).contains("shards"));
    row["dream_shard_costs_modifier"] = 2.into();
    assert!(detail(&row).starts_with("80 shards"));
    row["reduce_all_dream_shard_prices"] = Value::Null;
    assert!(!detail(&row).contains("shards"));
}
