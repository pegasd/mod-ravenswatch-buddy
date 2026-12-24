// Reconstruct transactions only from confirmed local observations.
use crate::{coach::Row, items};

#[derive(Debug, PartialEq)]
pub(crate) enum Transaction {
    Upgrade(String),
    Other(String),
}

impl Transaction {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Upgrade(label) | Self::Other(label) => label,
        }
    }
}

#[derive(Default)]
pub(crate) struct Interactions {
    shop: Option<Stock>,
    party_shop: Option<(u64, u64, u64)>,
    camp: Option<Row>,
    party_corpse: Option<Row>,
}
struct Stock {
    serial: u64,
    chapter: u64,
    hero: String,
    slots: String,
    tiers: Option<String>,
    shards: u32,
    free: bool,
}

impl Stock {
    fn read(row: &Row) -> Option<Self> {
        items::shop_offers(row)?;
        Some(Self {
            serial: row.get("selection_serial")?.as_u64()?,
            chapter: row.get("chapter")?.as_u64()?,
            hero: row.get("hero_name")?.as_str()?.to_owned(),
            slots: row.get("shop_slots")?.as_str()?.to_owned(),
            tiers: row
                .get("talent_tiers")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            shards: items::balance(row)?,
            free: row.get("reduce_sandman_dream_shard_prices")?.as_f64()? == 0.,
        })
    }

    fn upgrade(&self, next: &Self, row: &Row) -> Option<String> {
        let before = self.tiers.as_deref()?;
        let after = next.tiers.as_deref()?;
        let mut old = before.split('|');
        let mut changed = None;
        for entry in after.split('|') {
            let (id, tier) = entry.trim().rsplit_once('=')?;
            let (prev, rank) = old.next()?.trim().rsplit_once('=')?;
            if prev != id {
                return None;
            }
            if tier != rank {
                let new = tier.parse::<u8>().ok()?;
                if changed.is_some() || new > 3 || new.checked_sub(1)? != rank.parse::<u8>().ok()? {
                    return None;
                }
                changed = Some((id, new));
            }
        }
        if old.next().is_some() {
            return None;
        }
        let (id, tier) = changed?;
        let name = crate::heroes::display(row, id)?;
        let rarity = ["Common", "Rare", "Epic", "Legendary"][tier as usize];
        Some(format!("{name} · {rarity}"))
    }

    fn purchase(&self, next: &Self, row: &Row) -> Option<Transaction> {
        if self.serial != next.serial || self.chapter != next.chapter || self.hero != next.hero {
            return None;
        }
        let mut bought = None;
        for ((id, sold), (other, now)) in items::slots(&self.slots)?
            .into_iter()
            .zip(items::slots(&next.slots)?)
        {
            if id != other || (sold && !now) {
                return None;
            }
            if !sold && now && bought.replace(id).is_some() {
                return None;
            }
        }

        let price = match self.shards.checked_sub(next.shards)? {
            0 if self.free && !next.free => "Free".into(),
            n if n > 0 && !self.free => format!("{n} shards"),
            _ => return None,
        };
        Some(match bought {
            Some(id) => Transaction::Other(format!("Sandman · {} · {price}", items::name(id))),
            None => {
                Transaction::Upgrade(format!("Sandman · {} · {price}", self.upgrade(next, row)?))
            }
        })
    }
}
impl Interactions {
    // A party pause may hide the offer while the play clock is stopped.
    // Only credit a matching local gain in an otherwise quiet interval.
    fn corpse(&mut self, row: &Row) -> Option<String> {
        let prior = self.party_corpse.take();
        if !crate::party::confirmed_local(row)
            || row.get("bridge_provider")? != "native"
            || row.get("game_build")? != "verified"
            || row.get("skill_menu")?.as_u64()? != 0
            || row.get("item_menu")?.as_u64()? != 0
            || row.get("selection_blocked").is_some_and(|v| v == true)
        {
            return None;
        }
        if row.contains_key("selection_screen") {
            if crate::party::local_menu(row)
                && row.get("selection_kind")? == "refugee"
                && row.get("selection_screen")? == "SelectionMenu"
                && super::corpse::Corpse::parse(row.get("selection_context")?.as_str()?).is_some()
            {
                self.party_corpse = Some(row.clone());
            }
            return None;
        }
        let before = prior?;
        for key in [
            "combat_run",
            "chapter",
            "hero_name",
            "hero_count",
            "damage",
            "xp",
            "hp",
            "held_talents",
            "item_stacks",
        ] {
            if before.get(key)? != row.get(key)? {
                return None;
            }
        }
        let elapsed = row
            .get("play_ms")?
            .as_u64()?
            .checked_sub(before.get("play_ms")?.as_u64()?)?;
        let offer = super::corpse::Corpse::parse(before.get("selection_context")?.as_str()?)?;
        if elapsed > 2000 {
            return None;
        }
        if let Some(effect) = offer.outcome(&before, row) {
            // A temporary combat buff can also raise armor.
            return match offer.reward {
                "Armor" => (row.get("armor")?.as_f64()? - before.get("armor")?.as_f64()? == 10.)
                    .then_some(effect),
                "Star of Fate" | "Vitality" if elapsed <= 500 => Some(effect),
                _ => None,
            };
        }
        self.party_corpse = Some(before);
        None
    }

    pub(crate) fn observe(&mut self, row: &Row) -> Option<Transaction> {
        if crate::coach::party(row) {
            self.camp = None;
            let old = self.shop.take();
            let previous = self.party_shop.take();
            if row.get("shop") == Some(&0.into()) {
                return self.corpse(row).map(Transaction::Other);
            }
            self.party_corpse = None;
            if !crate::party::local_menu(row) || row.get("shop") != Some(&1.into()) {
                return None;
            }
            let key = (
                row.get("combat_run")?.as_u64()?,
                row.get("hero_count")?.as_u64()?,
                row.get("play_ms")?.as_u64()?,
            );
            self.shop = Stock::read(row);
            self.party_shop = Some(key);
            let (run, count, time) = previous?;
            if run != key.0 || count != key.1 || key.2.checked_sub(time)? > 1250 {
                return None;
            }
            return old?.purchase(self.shop.as_ref()?, row);
        }
        self.party_corpse = None;
        if self.party_shop.take().is_some() {
            self.shop = None;
        }
        if row
            .get("bridge_provider")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            != "native"
            || row.get("hero_count").and_then(|v| v.as_u64()) != Some(1)
            || row.get("game_session_size").and_then(|v| v.as_u64()) != Some(1)
            || row.contains_key("hero_binding_lost")
            || row.contains_key("transformed_hero")
        {
            *self = Self::default();
            return None;
        }
        if row.get("shop") != Some(&1.into()) {
            self.shop = None;
            if row.get("selection_kind").is_some_and(|v| v == "refugee") {
                self.camp = Some(row.clone());
            } else if row.get("paused") == Some(&0.into()) || row.contains_key("selection_screen") {
                let before = self.camp.take()?;
                return camp_effect(&before, row).map(Transaction::Other);
            }
            return None;
        }
        self.camp = None;
        // The intermediate frame often has the new balance but no verified stock.
        if !row.contains_key("shop_slots") {
            return None;
        }
        let old = self.shop.take();
        self.shop = Stock::read(row);
        old?.purchase(self.shop.as_ref()?, row)
    }
}

#[test]
fn one_sale_needs_correlated_stock_and_balance() {
    let stock = |serial, sold, shards, free| Stock {
        serial,
        chapter: 1,
        hero: "Pied Piper".into(),
        slots: format!("Damage_Attack={sold}|Damage_Power=0|a=0|b=0|c=0|d=0"),
        tiers: None,
        shards,
        free,
    };
    let row = Row::new();
    let before = stock(1, 0, 970, false);
    let after = stock(1, 1, 822, false);
    assert_eq!(
        before.purchase(&after, &row).unwrap().label(),
        "Sandman · Ace of Spades Card · 148 shards"
    );
    assert_eq!(
        stock(1, 0, 822, true)
            .purchase(&after, &row)
            .unwrap()
            .label(),
        "Sandman · Ace of Spades Card · Free"
    );
    for invalid in [
        stock(1, 1, 970, false),
        stock(1, 0, 800, false),
        stock(2, 1, 822, false),
    ] {
        assert_eq!(before.purchase(&invalid, &row), None);
    }
    assert_eq!(after.purchase(&before, &row), None);
}

#[test]
fn ambiguous_tier_deltas_are_not_individual_purchases() {
    let row = serde_json::json!({"hero_name":"Melusine"});
    let stock = |shards, tiers: &str| Stock {
        serial: 48,
        chapter: 0,
        hero: "Melusine".into(),
        slots: "a=0|b=0|c=0|d=0|e=0|f=0".into(),
        tiers: Some(tiers.into()),
        shards,
        free: false,
    };
    let before = stock(200, "PowerChill=1|AttackShield=2");
    for after in [
        stock(200, "PowerChill=2|AttackShield=2"),
        stock(103, "PowerChill=2|AttackShield=3"),
        stock(103, "PowerChill=3|AttackShield=2"),
        stock(103, "PowerChill=2"),
        stock(103, "AttackShield=2|PowerChill=2"),
        stock(103, "PowerChill=1|AttackShield=2"),
    ] {
        assert_eq!(before.purchase(&after, row.as_object().unwrap()), None);
    }
}

// A conversation alone is not evidence that a player took a deal.
fn camp_effect(before: &Row, after: &Row) -> Option<String> {
    if before.get("combat_run") != after.get("combat_run")
        || before.get("chapter")? != after.get("chapter")?
        || before.get("hero_name")? != after.get("hero_name")?
        || after.contains_key("selection_screen")
        || after
            .get("play_ms")?
            .as_u64()?
            .checked_sub(before.get("play_ms")?.as_u64()?)?
            > 500
    {
        return None;
    }
    let id = before.get("selection_context")?.as_str()?;
    if let Some(offer) = super::corpse::Corpse::parse(id) {
        return offer.outcome(before, after);
    }
    let name = super::scenario_name(id)?;
    let delta = |k: &str| Some(after.get(k)?.as_f64()? - before.get(k)?.as_f64()?);
    let mut effects = vec![];
    for (field, unit, scale) in [
        ("shards", "shards", 1.),
        ("armor", "armor", 1.),
        ("attack_power", "% damage", 100.),
        ("rerolls", "Stars of Fate", 1.),
        ("revives", "feathers", 1.),
    ] {
        if let Some(value) = delta(field).map(|d| (d * scale).round())
            && value != 0.
        {
            let space = if unit.starts_with('%') { "" } else { " " };
            let label = match (unit, value.abs() == 1.) {
                ("Stars of Fate", true) => "Star of Fate",
                ("feathers", true) => "feather",
                _ => unit,
            };
            effects.push(format!("{value:+.0}{space}{label}"));
        }
    }
    // Crit and Vitality are fractions. Restrict changes to known contracts
    // so temporary buffs expiring after a conversation cannot look like trades.
    let points = |field| delta(field).map(|d| (d * 100.).round() as i32);
    let vitality = points("vitality");
    let crit = points("crit_chance");
    match name {
        "Victor"
            if matches!(
                (vitality, crit),
                (Some(-10), Some(10)) | (Some(-30), Some(20))
            ) =>
        {
            effects.push(format!("{} Vitality", vitality?));
            effects.push(format!("+{}% crit chance", crit?));
        }
        "Afiong" => {
            if let Some(n @ (2 | 10)) = crit {
                effects.push(format!("+{n}% crit chance"));
            }
            if let Some(n @ (6 | 15)) = points("crit_damage") {
                effects.push(format!("+{n}% crit damage"));
            }
        }
        "Elaine" if !effects.is_empty() && delta("max_hp") == Some(0.) => {
            let cost = before
                .get("max_hp")
                .and_then(|v| v.as_f64())
                .unwrap_or_default()
                * 0.25;
            if cost > 0. && delta("hp").is_some_and(|d| (d + cost).abs() <= 1.) {
                effects.push(format!("-{cost:.0} HP"));
            }
        }
        _ => {
            if let Some(n) = vitality
                && matches!(
                    (name, n),
                    ("Fedelma", 15) | ("Matchstick", 5) | ("Lise", 1 | 5) | ("Wayland", 20)
                )
            {
                effects.push(format!("+{n} Vitality"));
            }
        }
    }
    if before
        .get("inventory_status")
        .is_some_and(|v| v == "reconciled")
        && after.get("inventory_status") == before.get("inventory_status")
        && let (Some(a), Some(b)) = (
            before.get("item_stacks").and_then(|v| v.as_object()),
            after.get("item_stacks").and_then(|v| v.as_object()),
        )
    {
        for key in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
            let change = b
                .get(key)
                .map_or(Some(0), |v| v.as_i64())?
                .checked_sub(a.get(key).map_or(Some(0), |v| v.as_i64())?)?;
            if change != 0 && items::catalog_item(key).is_some() {
                effects.push(format!("{change:+} {}", items::name(key)));
            }
        }
    }
    (!effects.is_empty() && effects.len() <= 4).then(|| format!("{name} · {}", effects.join(" · ")))
}

#[test]
fn corpse_only_attributes_the_matching_effect_once_on_close() {
    let open = serde_json::json!({"hero_name":"Melusine","game_session_size":1,"hero_count":1,
        "bridge_provider":"native","chapter":1,"paused":1,"selection_kind":"refugee",
        "selection_screen":"SelectionMenu","selection_context":"Refugee_Scenario_Corpse_Reward_Rand_Reroll_Lose_Health",
        "play_ms":30600,"rerolls":3,"hp":386,"max_hp":386});
    for (stars, hp, ms, label) in [
        (4, 386, 30784, Some("Corpse · +1 Star of Fate")),
        (3, 251, 30784, Some("Corpse · -135 HP")),
        (3, 386, 30784, None),
        (3, 379, 30784, None),
        (4, 251, 30784, None),
        (4, 386, 31500, None),
    ] {
        let closed = serde_json::json!({"hero_name":"Melusine","game_session_size":1,"hero_count":1,
            "bridge_provider":"native","chapter":1,"paused":0,"play_ms":ms,
            "rerolls":stars,"hp":hp,"max_hp":386});
        let mut history = Interactions::default();
        assert_eq!(history.observe(open.as_object().unwrap()), None);
        let event = history.observe(closed.as_object().unwrap());
        assert_eq!(event.as_ref().map(Transaction::label), label);
        assert_eq!(history.observe(closed.as_object().unwrap()), None);
    }
}

#[test]
fn camp_history_requires_a_local_change_on_close() {
    let mut observations = Interactions::default();
    let mut row = serde_json::json!({"hero_name":"Pied Piper","game_session_size":1,"hero_count":1,"bridge_provider":"native","chapter":2,"paused":1,"selection_kind":"refugee","selection_context":"Refugee_Scenario_Man_4","play_ms":714310,"shards":1524,"armor":108});
    assert_eq!(observations.observe(row.as_object().unwrap()), None);
    row.as_object_mut().unwrap().remove("selection_kind");
    assert_eq!(observations.observe(row.as_object().unwrap()), None);
    row["paused"] = 0.into();
    row["play_ms"] = 714427.into();
    row["shards"] = 1724.into();
    row["armor"] = 98.into();
    assert_eq!(
        observations
            .observe(row.as_object().unwrap())
            .as_ref()
            .map(Transaction::label),
        Some("King’s Man · +200 shards · -10 armor")
    );
    assert_eq!(observations.observe(row.as_object().unwrap()), None);
    let before = row.clone();
    assert_eq!(
        camp_effect(before.as_object().unwrap(), row.as_object().unwrap()),
        None
    );
    row["play_ms"] = 720000.into();
    row["shards"] = 2000.into();
    assert_eq!(
        camp_effect(before.as_object().unwrap(), row.as_object().unwrap()),
        None
    );
}

#[test]
fn melusine_victor_trade_needs_both_sides_of_the_exchange() {
    let before = serde_json::json!({"chapter":0,"hero_name":"Melusine","play_ms":2151985,
        "selection_context":"Refugee_Scenario_Man_3","vitality":0.30000001,"crit_chance":0.04});
    let mut after = serde_json::json!({"chapter":0,"hero_name":"Melusine","play_ms":2152018,
        "vitality":-0.00000001,"crit_chance":0.24});
    let event =
        |v: &serde_json::Value| camp_effect(before.as_object().unwrap(), v.as_object().unwrap());
    assert_eq!(
        event(&after).as_deref(),
        Some("Victor · -30 Vitality · +20% crit chance")
    );
    after["crit_chance"] = 0.04.into();
    assert_eq!(event(&after), None);
}

#[test]
fn party_upgrade_requires_two_verified_local_shop_frames() {
    use serde_json::json;
    let before = json!({"bridge_provider":"native","game_build":"verified","hero_count":2,"game_session_size":2,
        "local_confirmed":true,"local_menu":true,"combat_run":1,"play_ms":232715,
        "shop":1,"selection_screen":"SandmanMenu","selection_kind":"shop",
        "selection_serial":4,"shop_slots_status":"sampled","shop_slots_matched":6,
        "hero_name":"Scarlet","hp":133,"chapter":0,"shards":74,"reduce_sandman_dream_shard_prices":1,
        "talent_tiers":"Skill Controller Defensive Human Quest=0",
        "shop_slots":"Power_Up_Sandman_Minor_Shield=0|Power_Up_Sandman_Minor_Strength=0|Power_Up_Sandman_Medium_Duplicate_Common_Object=0|Power_Up_Sandman_Medium_Upgrade_2_Talent=0|Power_Up_Sandman_Major_Upgrade_Talent_To_Legendary=0|Temp_Dmg_Per_Health_Globe=0"});
    let mut after = before.clone();
    after["talent_tiers"] = json!("Skill Controller Defensive Human Quest=1");
    after["shards"] = json!(4);
    for (field, value, ok) in [
        ("play_ms", json!(232965), true),
        ("local_menu", json!(false), false),
        ("combat_run", json!(2), false),
        ("play_ms", json!(235000), false),
        ("selection_serial", json!(5), false),
    ] {
        let mut history = Interactions::default();
        assert_eq!(history.observe(before.as_object().unwrap()), None);
        let mut sample = after.clone();
        sample[field] = value;
        let result = history.observe(sample.as_object().unwrap());
        assert_eq!(result.is_some_and(|t| t.label().contains("70 shards")), ok);
        assert_eq!(history.observe(sample.as_object().unwrap()), None);
    }
}

#[test]
fn party_corpse_uses_game_clock_and_ignores_temporary_armor() {
    use serde_json::json;
    let before = json!({"bridge_provider":"native","game_build":"verified","hero_count":2,"game_session_size":2,
        "local_confirmed":true,"local_menu":true,"combat_run":1,"play_ms":271173,
        "shop":0,"skill_menu":0,"item_menu":0,"selection_screen":"SelectionMenu","selection_kind":"refugee",
        "selection_context":"Refugee_Scenario_Corpse_Reward_Rand_Armor_Vulnerable",
        "hero_name":"Scarlet","hp":133,"chapter":0,"damage":6388,"xp":29,"armor":0,"held_talents":"a","item_stacks":{}});
    for (field, val, ok) in [
        ("armor", json!(10), true),
        ("armor", json!(50), false),
        ("damage", json!(6530), false),
        ("play_ms", json!(274000), false),
        ("local_confirmed", json!(false), false),
    ] {
        let mut history = Interactions::default();
        let mut row = before.as_object().unwrap().clone();
        assert_eq!(history.observe(&row), None);
        for k in [
            "selection_screen",
            "selection_kind",
            "local_menu",
            "selection_context",
        ] {
            row.remove(k);
        }
        row.insert("paused".into(), json!(1));
        row.insert("play_ms".into(), json!(271390));
        assert_eq!(history.observe(&row), None);
        row.insert("paused".into(), json!(0));
        row.insert("play_ms".into(), json!(272923));
        row.insert("armor".into(), json!(10));
        row.insert(field.into(), val);
        assert_eq!(
            history.observe(&row).as_ref().map(Transaction::label),
            ok.then_some("Corpse · +10 Armor")
        );
        assert_eq!(history.observe(&row), None);
    }
}
