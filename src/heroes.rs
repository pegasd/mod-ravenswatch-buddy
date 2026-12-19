mod pairs;
pub(crate) mod projection;
mod solo;
mod transfiguration;
pub(crate) use solo::Solo;
pub(crate) use transfiguration::Transfiguration;
// Talent names and ability tags from buildmaker.ravenswatch.com.
// Stages and unlocks checked against each hero's /Talents page on ravenswatch.wiki.gg.
use crate::coach::{self, Advice, AdviceKind, Row};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    sync::LazyLock,
};

#[derive(Deserialize)]
struct Talent {
    key: String,
    name: String,
    stage: u8,
    rank: u64,
    partner: Option<String>,
    tags: Vec<String>,
    // Abilities used to trigger a talent can differ from what deals the damage.
    // Missing lists inherit the general tags. An explicit [] excludes all bonuses.
    damage: Option<Vec<String>>,
    casts: Option<Vec<String>>,
    #[serde(default)]
    applies: Vec<String>,
}

impl Talent {
    // Merlin's first input selects the school. The second selects a spell.
    // https://steamcommunity.com/app/2071280/discussions/0/682992000386057645/
    fn damage(&self) -> &[String] {
        self.damage.as_deref().unwrap_or(&self.tags)
    }
    fn casts(&self) -> &[String] {
        self.casts.as_deref().unwrap_or(&self.tags)
    }
    fn scales(&self, ability: &str) -> bool {
        self.damage().iter().any(|a| a == ability)
    }
    fn uses(&self, ability: &str) -> bool {
        self.casts().iter().any(|a| a == ability)
    }
}

#[derive(Default)]
pub(super) struct Affinities<'a> {
    pub damage: HashSet<&'a str>,
    pub casts: HashSet<&'a str>,
    pub statuses: HashSet<&'a str>,
    pub crit: bool,
    pub names: Vec<&'a str>,
    pub defense_count: usize,
    pub speed_talent: bool,
}

pub struct Hero {
    pub name: String,
    talents: Vec<Talent>,
}

static HEROES: LazyLock<Vec<Hero>> = LazyLock::new(|| {
    let catalog: BTreeMap<String, Vec<Talent>> =
        serde_json::from_str(include_str!("../data/talents.json")).expect("hero talent catalog");
    catalog
        .into_iter()
        .map(|(name, mut talents)| {
            for t in &mut talents {
                t.key = key(&t.key);
            }
            Hero { name, talents }
        })
        .collect()
});

fn key(raw: &str) -> String {
    let raw = raw.strip_prefix("Skill_").unwrap_or(raw);
    let compact: String = raw.chars().filter(char::is_ascii_alphanumeric).collect();
    let raw = compact.strip_prefix("SkillController").unwrap_or(&compact);
    // Juliet’s live controller is singular, while the asset name is plural.
    if raw.eq_ignore_ascii_case("DefenseMoreShot") {
        return "defensemoreshots".into();
    }
    for (prefix, ability) in [
        ("Primary", "Power"),
        ("Secondary", "Special"),
        ("Defensive", "Defense"),
        ("Basic", "Attack"),
        ("AttackController", "Attack"),
    ] {
        if let Some(tail) = raw.strip_prefix(prefix) {
            return format!("{ability}{tail}").to_ascii_lowercase();
        }
    }
    raw.to_ascii_lowercase()
}

fn words<'a>(row: &'a Row, field: &str) -> impl Iterator<Item = &'a str> {
    row.get(field)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn piper_talent(name: &str) -> Option<&'static Talent> {
    HEROES
        .iter()
        .find(|h| h.name == "Pied Piper")
        .and_then(|h| h.talents.iter().find(|t| t.name == name))
}
pub(crate) fn piper_combo(held: &str, offered: &str) -> Option<&'static str> {
    pairs::find("Pied Piper", held, offered)
}

pub(crate) fn piper_matches(name: &str, ability: &str) -> bool {
    piper_talent(name).is_some_and(|t| t.scales(ability))
}

// https://ravenswatch.wiki.gg/wiki/Attack_Speed
// These can increase cadence. Most require a trigger during combat.
fn grants_attack_speed(name: &str) -> bool {
    matches!(
        name,
        "Virtuoso"
            | "Blademaster"
            | "Adrenaline"
            | "Air Dash"
            | "Wisp Surge"
            | "Family Meeting"
            | "Panache"
            | "Frenzy"
    )
}

impl Hero {
    fn lookup(&self, raw: &str) -> Option<&Talent> {
        if self.name == "Pied Piper"
            && let Some(name) = coach::talent(raw)
        {
            return self.talents.iter().find(|t| t.name == name);
        }
        let k = key(raw);
        // Numbered controllers use unlock order within each ultimate branch.
        let upgrade = match k.as_str() {
            "ultimate1upgrade1" => Some(("ultimate1", 1)),
            "ultimate1upgrade2" => Some(("ultimate1", 9)),
            "ultimate2upgrade1" => Some(("ultimate2", 6)),
            "ultimate2upgrade2" => Some(("ultimate2", 9)),
            _ => None,
        };
        let mut matches = self.talents.iter().filter(|t| match upgrade {
            Some((branch, rank)) => t.stage == 3 && t.key.starts_with(branch) && t.rank == rank,
            None => t.key == k,
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    fn rank(&self, row: &Row) -> Option<u64> {
        let key = if self.name == "Pied Piper" {
            "PIPER".into()
        } else {
            self.name.to_uppercase().replace(' ', "_")
        };
        coach::hero_rank(row, &key)
    }

    fn held<'a>(&'a self, row: &Row) -> impl Iterator<Item = &'a Talent> {
        words(row, "held_talents").filter_map(|s| self.lookup(s))
    }

    pub fn held_ultimate(&self, row: &Row) -> Option<&str> {
        self.held(row)
            .find(|t| t.stage == 2)
            .map(|t| t.name.as_str())
    }

    // https://ravenswatch.wiki.gg/wiki/Juliet/Talents
    pub fn volcanic_shots(&self, row: &Row) -> Option<u8> {
        if self.name != "Juliet" || !self.held(row).any(|t| t.name == "Volcanic Shots") {
            return None;
        }
        let mut tiers = words(row, "talent_tiers").filter_map(|entry| {
            let (id, tier) = entry.rsplit_once('=')?;
            (self.lookup(id)?.name == "Volcanic Shots").then_some(tier.trim())
        });
        let tier = tiers.next()?.parse::<u8>().ok()?;
        (tiers.next().is_none() && tier <= 3).then(|| 3 + tier)
    }
}

// Older recordings can have Piper controller names without a hero field.
// In that case accept only the legacy aliases, never another hero's roster.
pub(super) fn affinities(row: &Row, hero: Option<&'static Hero>) -> Affinities<'static> {
    let mut result = Affinities::default();
    let mut add = |t: &'static Talent| {
        if result.names.contains(&t.name.as_str()) {
            return;
        }
        result.names.push(&t.name);
        result.damage.extend(t.damage().iter().map(String::as_str));
        result.casts.extend(t.casts().iter().map(String::as_str));
        result.statuses.extend(t.applies.iter().map(String::as_str));
        result.crit |= t.tags.iter().any(|tag| tag == "Crit");
        result.defense_count += usize::from(t.tags.iter().any(|tag| tag == "Defense"));
        result.speed_talent |= grants_attack_speed(&t.name);
    };
    if let Some(h) = hero {
        h.held(row).for_each(add);
    } else if !row.contains_key("hero_name") && !row.contains_key("hero_unresolved") {
        for name in words(row, "held_talents").filter_map(coach::talent) {
            if let Some(t) = piper_talent(name) {
                add(t);
            }
        }
    }
    if coach::item(row, "Dash_Apply_Vulnerable") {
        result.statuses.insert("Vulnerable");
    }
    result
}

pub fn attack_lifesteal(row: &Row) -> bool {
    coach::item(row, "Curse_Life_On_Hit")
        || row
            .get("life_on_hit_basic")
            .and_then(|v| v.as_f64())
            .is_some_and(|v| v > 0.)
}

// Use the whole roster when available. The same controller key can occur on
// multiple heroes, so never break a tie by catalog order.
pub fn identify(row: &Row) -> Option<&'static Hero> {
    if row.get("hero_unresolved").and_then(|v| v.as_bool()) == Some(true) {
        return None;
    }
    if let Some(name) = row.get("hero_name").and_then(|v| v.as_str()) {
        return HEROES.iter().find(|h| h.name.eq_ignore_ascii_case(name));
    }
    let roster: HashSet<_> = words(row, "hero_controllers").map(key).collect();
    if !roster.is_empty() {
        let mut matches: Vec<_> = HEROES
            .iter()
            .map(|h| {
                let hits = h
                    .talents
                    .iter()
                    .filter(|t| t.stage != 2 && roster.contains(&t.key))
                    .count();
                (hits, h)
            })
            .collect();
        matches.sort_by_key(|(hits, _)| std::cmp::Reverse(*hits));
        let (hits, best) = matches[0];
        return (hits >= 5 && hits >= matches[1].0 + 3 && hits * 2 >= roster.len()).then_some(best);
    }
    let starters: HashSet<_> = (1..=4)
        .filter_map(|i| row.get(&format!("candidate_{i}"))?.as_str())
        .collect();
    let full = starters.len() == 4
        && !row.contains_key("offer_count")
        && row
            .get("talent_stage")
            .and_then(|v| v.as_str())
            .is_none_or(|s| s == "starting");
    let mut candidates = HEROES.iter().filter(|h| {
        if full {
            return starters
                .iter()
                .all(|s| h.lookup(s).is_some_and(|t| t.stage == 0));
        }
        h.held(row).any(|t| t.stage == 0)
    });
    let best = candidates.next()?;
    candidates.next().is_none().then_some(best)
}

pub fn unlock_rank(name: &str) -> Option<u64> {
    HEROES
        .iter()
        .filter(|h| matches!(h.name.as_str(), "Pied Piper" | "Romeo"))
        .flat_map(|h| &h.talents)
        .find(|t| t.name == name)
        .map(|t| t.rank)
}

pub fn attach_rank(row: &mut Row, ranks: &crate::inventory::Ranks) {
    if let Some(h) = identify(row)
        && let Some(rank) = h
            .rank(row)
            .or_else(|| ranks.get(&h.name).copied().map(u64::from))
    {
        row.insert("hero_rank".into(), rank.into());
    }
}

pub fn restriction(row: &Row, id: &str) -> Option<String> {
    let hero = identify(row)?;
    let talent = hero.lookup(id)?;
    if hero.rank(row).is_some_and(|rank| rank < talent.rank) {
        return Some(format!("unlocks at rank {}", talent.rank));
    }
    // Current telemetry cannot confirm a partner's identity.
    if let Some(partner) = &talent.partner {
        return Some(format!("requires {partner} in co-op"));
    }
    None
}

pub fn display(row: &Row, id: &str) -> Option<&'static str> {
    if let Some(h) = identify(row) {
        return h.lookup(id).map(|t| t.name.as_str());
    }
    if row.contains_key("hero_unresolved") {
        return None;
    }
    coach::talent(id)
}

pub fn annotate(row: &mut Row) {
    if let Some(h) = identify(row) {
        row.insert("hero_name".into(), h.name.clone().into());
        infer_starters(h, row);
    } else if row.contains_key("hero_controllers") {
        row.insert("hero_unresolved".into(), true.into());
    }
    row.remove("hero_controllers");
}

// Only the opening pool is fixed. Controller order and tiers are not card evidence.
fn infer_starters(hero: &Hero, row: &mut Row) {
    let number = |k: &str| row.get(k).and_then(|v| v.as_u64());
    let text = |k: &str| row.get(k).and_then(|v| v.as_str());
    if number("level") != Some(1)
        || number("chapter") != Some(0)
        || number("talent_count") != Some(0)
        || text("held_talents") != Some("")
        || number("skill_menu") != Some(1)
        || number("item_menu") != Some(0)
        || text("selection_screen") != Some("SelectionMenu")
        || text("selection_flow") != Some("talent")
        || row.contains_key("selection_blocked")
        || row.contains_key("talent_stage")
        || row
            .keys()
            .any(|k| k.starts_with("candidate_") || k.starts_with("offer_"))
    {
        return;
    }
    let starters: BTreeMap<_, _> = words(row, "hero_controllers")
        .filter_map(|id| {
            let talent = hero.lookup(id)?;
            (talent.stage == 0).then(|| (talent.name.as_str(), id.to_owned()))
        })
        .collect();
    if starters.len() != 4 {
        return;
    }
    row.insert("talent_stage".into(), "starting".into());
    row.insert("candidate_source".into(), "starter_roster".into());
    row.insert("candidate_count".into(), 4.into());
    for (i, id) in starters.into_values().enumerate() {
        row.insert(format!("candidate_{}", i + 1), id.into());
    }
}

fn starter(hero: &Hero, row: &Row) -> Option<Advice> {
    let mut offered = HashSet::new();
    if row
        .get("candidate_count")
        .and_then(|v| v.as_u64())
        .is_some_and(|n| n != 4)
    {
        return None;
    }
    for i in 1..=4 {
        let t = hero.lookup(row.get(&format!("candidate_{i}"))?.as_str()?)?;
        if t.stage != 0 || !offered.insert(t.name.as_str()) {
            return None;
        }
    }
    let rank = hero.rank(row).unwrap_or(1);
    let (pick, why) = match hero.name.as_str() {
        "Pied Piper" if rank >= 5 => ("Virtuoso", "Move while attacking and build around Power"),
        "Pied Piper" => ("Horde", "Build around a larger swarm of rats"),
        "Scarlet" => ("Devourer", "Finish enemies with Werewolf Power to gain DMG"),
        "Juliet" => ("Volcanic Shots", "Attack right after Dash for a burst"),
        "Romeo" => (
            "Kiss the Bride",
            "Land Special hits to build critical chance",
        ),
        "Beowulf" => ("Explosive Fire", "Spread Ignite by killing burning enemies"),
        "Aladdin" => (
            "Jinniya's Gift",
            "Extra wish and better talent quality odds",
        ),
        "Carmilla" => ("Life Essence", "Finish with Special bites to gain Vitality"),
        "Geppetto" => ("Dummyball", "Use Special to create another dummy"),
        "Kintaro" => ("Hearty Aura", "Ride Kuma for a movement speed boost"),
        "Melusine" => ("Deep Beat", "Chain Attack hits to trigger area damage"),
        "Merlin" => ("Astrology", "Extra rerolls and better talent quality odds"),
        "Sun Wukong" => ("Stone Monkey", "Use Defense successfully to build Armor"),
        "The Snow Queen" => ("Rupture", "Shatter two enemies together to gain DMG"),
        _ => return None,
    };
    if !offered.contains(pick)
        || !hero
            .talents
            .iter()
            .any(|t| t.name == pick && t.partner.is_none() && t.rank <= rank)
    {
        return None;
    }
    Some(Advice {
        kind: AdviceKind::Suggested,
        pair: None,
        title: format!("Suggested · {pick}"),
        detail: why.into(),
    })
}

// A rank-based list is not proof of which cards were displayed.
const ULTIMATE_CANDIDATES: &str = "Ultimate candidates";

const UNLOCKED_UPGRADES: &str = "Unlocked upgrades";

pub fn upgrade_selection(row: &Row) -> bool {
    row.get("level").and_then(|v| v.as_u64()) == Some(10)
        && row.get("talent_count").and_then(|v| v.as_u64()) == Some(9)
}

pub fn ultimate(row: &Row) -> Option<Advice> {
    let h = identify(row)?;
    let rank = h.rank(row);
    let known = |t: &&Talent| rank.is_none_or(|r| t.rank <= r);
    let stage = row.get("talent_stage").and_then(|v| v.as_str());
    let count = row.get("offer_count").and_then(|v| v.as_u64());
    let num = |k: &str| row.get(k).and_then(|v| v.as_u64());
    let (kind, label, names) = if stage == Some("ultimate") || (stage.is_none() && count.is_some())
    {
        let n = count.filter(|n| (1..=2).contains(n))?;
        let mut cards = Vec::new();
        for i in 1..=n {
            let t = h.lookup(row.get(&format!("offer_{i}"))?.as_str()?)?;
            if t.stage != 2 || cards.contains(&t.name.as_str()) {
                return None;
            }
            cards.push(t.name.as_str());
        }
        cards.retain(|name| h.talents.iter().filter(known).any(|t| t.name == *name));
        (AdviceKind::OfferedTalent, ULTIMATE_CANDIDATES, cards)
    } else if num("skill_menu") == Some(1)
        && num("talent_count") == Some(4)
        && num("level")? >= 5
        && stage.is_none()
        && count.is_none()
        && !row.contains_key("candidate_count")
        && !h.held(row).any(|t| t.stage == 2)
    {
        rank?;
        let names = ["UltimatePower1", "UltimatePower2"]
            .into_iter()
            .filter_map(|id| h.lookup(id))
            .filter(known)
            .map(|t| t.name.as_str())
            .collect();
        (AdviceKind::Unlocked, "Unlocked ultimates", names)
    } else if stage == Some("level_up") && upgrade_selection(row) && count == Some(2) {
        rank?;
        let mut held = h.held(row).filter(|t| t.stage == 2);
        let ult = held.next()?;
        let branch = ult.key.strip_prefix("ultimatepower")?;
        let prefix = format!("ultimate{branch}");
        // A single menu can mix named and numbered upgrade controllers.
        let cards = [
            h.lookup(row.get("offer_1")?.as_str()?)?,
            h.lookup(row.get("offer_2")?.as_str()?)?,
        ];
        if held.next().is_some()
            || cards[0].key == cards[1].key
            || cards
                .iter()
                .any(|t| t.stage != 3 || !t.key.starts_with(&prefix))
        {
            return None;
        }
        let names = cards
            .into_iter()
            .filter(known)
            .map(|t| t.name.as_str())
            .collect();
        (AdviceKind::OfferedTalent, UNLOCKED_UPGRADES, names)
    } else {
        return None;
    };
    if names.is_empty() {
        return None;
    }
    Some(Advice {
        kind,
        pair: match names.as_slice() {
            [left, right] if count.is_some() => {
                Some([coach::Card::new(left, ""), coach::Card::new(right, "")])
            }
            _ => None,
        },
        title: format!("{} · {label}", h.name),
        detail: names.join("  /  "),
    })
}

pub fn recommend(hero: &Hero, row: &Row) -> Option<Advice> {
    let stage = row.get("talent_stage").and_then(|v| v.as_str());
    if stage == Some("starting")
        || (stage.is_none() && row.contains_key("candidate_1") && !row.contains_key("offer_count"))
    {
        return starter(hero, row);
    }
    if matches!(stage, Some("ultimate" | "unverified")) {
        return None;
    }
    let cards = ranked_offers(hero, row)?;
    if cards[0].0 == cards[1].0 {
        return None;
    }
    let (_, best, detail) = cards.into_iter().next()?;
    Some(Advice {
        kind: AdviceKind::Suggested,
        pair: None,
        title: format!("Suggested · {}", best.name),
        detail,
    })
}

pub fn tied_pair(row: &Row) -> Option<[coach::Card; 2]> {
    if row.get("skill_menu")?.as_u64()? != 1 || row.get("talent_stage")?.as_str()? != "level_up" {
        return None;
    }
    let hero = identify(row)?;
    let cards = ranked_offers(hero, row)?;
    if cards[0].0 != cards[1].0 || cards.get(2).is_some_and(|c| c.0 == cards[0].0) {
        return None;
    }
    Some([&cards[0], &cards[1]].map(|(_, talent, reason)| {
        let reason = reason
            .strip_prefix(&format!("{} · ", hero.name))
            .unwrap_or(reason);
        let reason = if reason == "Higher rarity" {
            talent.tags.first().map_or_else(
                || "Equal build score".to_owned(),
                |tag| format!("{tag} talent"),
            )
        } else {
            reason.into()
        };
        coach::Card::new(&talent.name, &reason)
    }))
}

// A Heal tag can also mean health costs or internal damage.
pub(crate) fn heals_heroes(name: &str) -> bool {
    matches!(
        name,
        "Adrenaline"
            | "Perfect Harmony"
            | "Leeching Charm"
            | "Healing Blades"
            | "Soothing Presence"
            | "Divine Palm"
            | "Angel and Demon"
            | "Healing Rose"
            | "Overflowing Passion"
            | "Life Seed"
            | "Natural Harmony"
            | "Spring Water"
    )
}

// Only the strongest matching item contributes here. Cooldown and combat evidence
// remain independent of a card or conversion effect.
fn inventory_bonus(row: &Row, hero: &str, talent: &Talent) -> Option<(u64, &'static str)> {
    let has = |id| coach::item(row, id);
    let tag = |name| talent.tags.iter().any(|t| t == name);
    Some(match (hero, talent.name.as_str()) {
        ("Geppetto", "Flux Capacitor")
            if has("Gain_Shield_From_Orbs") || has("Increase_Shield") =>
        {
            (14, "Shields let Power reach all nearby dummies")
        }
        ("Geppetto", "Heart Ties") if has("Increase_Vitality_Reduce_Crit_Chance") => {
            (12, "Share Cauldron Vitality with your dummies")
        }
        ("Kintaro", "Hardened Skin")
            if crate::items::complete(row, "Gain_Armor_From_Talents_Rarity") =>
        {
            (16, "Dragon Hide turns extra armor into DMG")
        }
        (_, _) if tag("Defense") && has("Defense_To_Damage") => {
            (10, "Another Defense talent fuels Moonstone")
        }
        (_, _) if tag("Shield") && crate::items::complete(row, "Gain_Shield_From_Orbs") => {
            (12, "Keep Porridge’s +30 DMG active with shields")
        }
        (_, _) if talent.scales("Power") && has("Curse_Increase_Power_Damage_And_Cooldown") => {
            (9, "Build around Nightmare Thorn’s Power burst")
        }
        (_, _) if talent.scales("Special") && has("Curse_Increase_Special_Damage_And_Cooldown") => {
            (9, "Nightmare Ichor adds +100% Special damage")
        }
        (_, _) if talent.scales("Special") && has("Damage_Special") => {
            (6, "Special with Jack of Diamonds")
        }
        (_, _) if talent.scales("Power") && has("Damage_Power") => (6, "Power with King of Clubs"),
        (_, _) if talent.uses("Defense") && has("Reduce_Defensive_CD") => {
            (6, "Raven Skull shortens Defense cooldown")
        }
        (_, _) if talent.uses("Dash") && has("Clear_Dash_Cooldown_On_Defense") => {
            (7, "Seven-league Boots reset Dash")
        }
        (_, _) if heals_heroes(&talent.name) && has("Healing_Effect") => {
            (6, "Mermaid Tears boosts healing")
        }
        _ => return None,
    })
}

fn ranked_offers<'a>(hero: &'a Hero, row: &Row) -> Option<Vec<(u64, &'a Talent, String)>> {
    let n = row.get("offer_count")?.as_u64()?;
    if !(2..=6).contains(&n) {
        return None;
    }
    let mut held_names = HashSet::new();
    let held: Vec<_> = hero
        .held(row)
        .filter(|t| held_names.insert(&t.name))
        .collect();
    let evidence = crate::combat::evidence(row);
    let focus = evidence.as_ref().and_then(|e| e.focus(row));
    let comparison = projection::Comparison::new(row, &hero.name, evidence.as_ref());
    let lifesteal = attack_lifesteal(row);
    let healing_burst = lifesteal && hero.volcanic_shots(row).is_some();
    let rank = hero.rank(row);
    let mut statuses: HashSet<_> = held
        .iter()
        .flat_map(|t| t.applies.iter().map(String::as_str))
        .collect();
    if coach::item(row, "Dash_Apply_Vulnerable") {
        statuses.insert("Vulnerable");
    }
    let pearl = crate::items::complete(row, "Primary_Gain_Charge");
    let mut seen = HashSet::new();
    let mut cards = Vec::new();
    for i in 1..=n {
        let t = hero.lookup(row.get(&format!("offer_{i}"))?.as_str()?)?;
        let tier = row.get(&format!("offer_tier_{i}"))?.as_u64()?;
        if tier > 3
            || !matches!(t.stage, 1 | 3)
            || t.partner.is_some()
            || rank.is_some_and(|r| t.rank > r)
            || !seen.insert(&t.name)
            || held_names.contains(&t.name)
        {
            return None;
        }
        let mut points = tier * 7;
        let mut reason = String::new();
        // Count each supporting talent once, giving the starting choice extra weight.
        for other in &held {
            let common = t
                .tags
                .iter()
                .find(|tag| other.tags.contains(tag))
                .or_else(|| t.casts().iter().find(|tag| other.uses(tag)));
            if let Some(tag) = common {
                points += if other.stage == 0 { 16 } else { 8 };
                if reason.is_empty() || other.stage == 0 {
                    reason = format!("{} · {} with {}", hero.name, tag, other.name);
                }
            }
        }
        if let Some((bonus, why)) = inventory_bonus(row, &hero.name, t) {
            points += bonus;
            reason = why.into();
        }
        if pearl && let Some(status) = t.applies.iter().find(|s| !statuses.contains(s.as_str())) {
            points += 10;
            reason = format!("{status} can add 15% Power DMG via Flaming Pearl");
        }
        for (tag, id) in [
            ("Power", "Reduce_Primary_CD"),
            ("Special", "Reduce_Secondary_CD"),
            ("Dash", "Reduce_Dash_CD"),
            ("Attack", "Damage_Attack"),
        ] {
            let helps = if tag == "Attack" {
                t.scales(tag)
            } else {
                t.uses(tag)
            };
            if helps && coach::item(row, id) {
                points += 6;
                if reason.is_empty() {
                    reason = format!("{tag} with {}", crate::items::name(id));
                }
            }
        }
        for (tag, stat) in [
            ("Power", "power_cooldown_multiplier"),
            ("Special", "special_cooldown_multiplier"),
        ] {
            if t.uses(tag)
                && row
                    .get(stat)
                    .and_then(|v| v.as_f64())
                    .is_some_and(|m| m > 0. && m < 1.)
            {
                points += 4;
                if reason.is_empty() {
                    reason = format!("Shorter {tag} cooldown");
                }
            }
        }
        if let Some((bonus, why)) = comparison.bonus(
            &t.name,
            focus.filter(|f| t.stage == 1 && t.scales(f.ability)),
        ) {
            points += u64::from(bonus);
            reason = why;
        }
        let mut combos = held
            .iter()
            .filter_map(|other| pairs::find(&hero.name, &other.name, &t.name));
        if let Some(combo) = combos.next() {
            // A second interaction can break a tie, but is worth less than one rarity tier.
            points += if combos.next().is_some() { 22 } else { 18 };
            reason = combo.into();
        }
        // The extra attacks can delay the explosion when clearing early camps.
        if hero.name == "Melusine"
            && row.get("chapter").and_then(|v| v.as_u64()) == Some(0)
            && held.iter().any(|other| {
                matches!(
                    (other.name.as_str(), t.name.as_str()),
                    ("Enduring Wisp", "Final Burst") | ("Final Burst", "Enduring Wisp")
                )
            })
        {
            points = points.saturating_sub(6);
            reason = "Automatic attacks can delay Final Burst".into();
        }
        if lifesteal && grants_attack_speed(&t.name) {
            points += 6;
            reason = "Faster attacks can sustain lifesteal".into();
        }
        if healing_burst && matches!(t.name.as_str(), "Defensive Reload" | "Large Chambers") {
            points += 6;
            reason = if t.name == "Defensive Reload" {
                "Defense reloads your next lifesteal burst"
            } else {
                "More ammo for Volcanic Shots lifesteal"
            }
            .into();
        }
        if reason.is_empty() {
            reason = format!("{} · Higher rarity", hero.name);
        }
        cards.push((points, t, reason));
    }
    cards.sort_by_key(|c| std::cmp::Reverse(c.0));
    Some(cards)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn restricted_sdk_recovers_fixed_starters_without_guessing_tiers() {
        let open = json!({"skill_menu":1,"item_menu":0,"level":1,"chapter":0,
            "selection_screen":"SelectionMenu","selection_flow":"talent","selection_kind":"talent",
            "talent_count":0,"held_talents":"","hero_rank":9,
            "hero_controllers":"Skill Controller Attack Move Speed|Skill Controller Defensive Armor Quest|Skill Controller Secondary Chill|Skill Controller Trait More Controllable Pets|Skill Controller Attack Ghost Notes|Skill Controller Basic Big Shots|Skill Controller Primary Evasion|Skill Controller Dash Trap"});
        let mut row = open.as_object().unwrap().clone();
        annotate(&mut row);
        assert_eq!(row["candidate_source"], "starter_roster");
        assert!(!row.contains_key("candidate_tier_1") && !row.contains_key("offer_count"));
        assert_eq!(
            coach::recommend(&row).unwrap().title,
            "Suggested · Virtuoso"
        );
        row.insert("hero_rank".into(), 2.into());
        assert_eq!(coach::recommend(&row).unwrap().title, "Suggested · Horde");

        for change in [
            json!({"selection_flow":"chest"}),
            json!({"selection_blocked":true}),
            json!({"level":2}),
            json!({"talent_count":1}),
            json!({"skill_menu":0}),
            json!({"candidate_count":2}),
            json!({"offer_count":2}),
            json!({"hero_controllers":"AttackMoveSpeed|DefensiveArmorQuest|SecondaryChill|SecondaryChill","hero_name":"Pied Piper"}),
        ] {
            let mut row = open.as_object().unwrap().clone();
            row.extend(change.as_object().unwrap().clone());
            annotate(&mut row);
            assert!(!row.contains_key("candidate_source"), "{change}");
        }
    }

    #[test]
    fn catalog_matches_profiles_and_starter_sets() {
        let profiles: BTreeMap<String, String> =
            serde_json::from_str(include_str!("../data/heroes.json")).unwrap();
        assert_eq!(HEROES.len(), 13);
        for h in HEROES.iter() {
            assert!(profiles.values().any(|name| name == &h.name));
            assert_eq!(h.talents.len(), 28);
            for t in &h.talents {
                assert_eq!(
                    h.lookup(&format!("SkillController{}", t.key))
                        .map(|x| &x.name),
                    Some(&t.name),
                    "{} {}",
                    h.name,
                    t.name
                );
                assert!((1..=10).contains(&t.rank));
            }
            let starters: Vec<_> = h.talents.iter().filter(|t| t.stage == 0).collect();
            assert_eq!(starters.len(), 4);
            let mut row = json!({"skill_menu":1,"candidate_count":4,"talent_stage":"starting","talent_count":0});
            for (i, t) in starters.iter().rev().enumerate() {
                row[format!("candidate_{}", i + 1)] = json!(format!("SkillController{}", t.key));
            }
            assert_eq!(
                identify(row.as_object().unwrap()).map(|x| &x.name),
                Some(&h.name)
            );
            for rank in [1, 2, 5, 9] {
                row["hero_rank"] = json!(rank);
                let pick = coach::recommend(row.as_object().unwrap()).unwrap();
                assert!(
                    starters
                        .iter()
                        .any(|t| t.rank <= rank && pick.title.ends_with(&t.name)),
                    "{}",
                    pick.title
                );
            }
            row["hero_controllers"] = json!(
                h.talents
                    .iter()
                    .map(|t| t.key.as_str())
                    .collect::<Vec<_>>()
                    .join("|")
            );
            annotate(row.as_object_mut().unwrap());
            assert_eq!(row["hero_name"], h.name);
            assert!(row.get("hero_controllers").is_none());
        }
    }

    #[test]
    fn same_controller_different_heroes() {
        let id = "Skill Controller Special Quest Dream Shard";
        let mut row = json!({"held_talents":id});
        assert!(identify(row.as_object().unwrap()).is_none());
        assert!(display(row.as_object().unwrap(), id).is_none());
        for (hero, name) in [("Romeo", "Kiss the Bride"), ("Juliet", "Kiss the Groom")] {
            row["hero_name"] = json!(hero);
            assert_eq!(display(row.as_object().unwrap(), id), Some(name));
        }
    }

    #[test]
    fn juliet_rank_seven_unlocks_match_live_controllers() {
        let mut row = json!({"hero_name":"Juliet","hero_rank":6,"offer_count":2,
            "offer_1":"Skill Controller Defense More Shot","offer_tier_1":0,
            "offer_2":"Skill Controller Trait AOE","offer_tier_2":0});
        let hero = identify(row.as_object().unwrap()).unwrap();
        assert!(ranked_offers(hero, row.as_object().unwrap()).is_none());
        row["hero_rank"] = json!(7);
        let cards = ranked_offers(hero, row.as_object().unwrap()).unwrap();
        assert_eq!(cards[0].1.name, "Blind Shots");
        assert_eq!(cards[1].1.name, "Heartbeat");
        assert_eq!(hero.lookup("DefenseMoreShots").unwrap().name, "Blind Shots");
        row["offer_2"] = json!("Skill Controller Power Cone Damage");
        assert!(ranked_offers(hero, row.as_object().unwrap()).is_none());
    }

    #[test]
    fn juliet_burst_build_and_closed_menu() {
        let mut row = json!({"held_talents":"Skill Controller Attack Controller Burst","skill_menu":1,
            "offer_count":2,"offer_1":"Skill Controller Passive More Ammo","offer_tier_1":0,
            "offer_2":"Skill Controller Defense Reload","offer_tier_2":1});
        let read = |r: &serde_json::Value| coach::recommend(r.as_object().unwrap());
        assert_eq!(identify(row.as_object().unwrap()).unwrap().name, "Juliet");
        assert!(read(&row).unwrap().title.contains("Defensive Reload"));
        row["skill_menu"] = json!(0);
        assert!(read(&row).is_none());
        row["skill_menu"] = json!(1);
        row["offer_2"] = json!("Skill Controller Unknown");
        assert!(read(&row).is_none());
    }

    #[test]
    fn scarlet_start_changes_the_same_two_cards() {
        let mut row = json!({"hero_name":"Scarlet","skill_menu":1,"offer_count":2,"offer_1":"Skill Controller Primary Extra Combo Points",
            "offer_2":"SkillControllerSecondaryIgnite","offer_tier_1":1,"offer_tier_2":1});
        for (id, pick) in [
            ("PowerWolfQuest", "Energy"),
            ("SpecialCanHold", "Pyromania"),
        ] {
            row["held_talents"] = json!(id);
            assert!(
                coach::recommend(row.as_object().unwrap())
                    .unwrap()
                    .title
                    .contains(pick)
            );
        }
        row["offer_1"] = json!("SpecialIgnite");
        assert!(coach::recommend(row.as_object().unwrap()).is_none());
    }
    #[test]
    fn ambiguous_controller_sets_remain_unresolved_after_recording() {
        let mut row = json!({"hero_controllers":"PowerQuest|TraitQuest|SpecialIgnite|DefenseQuest|SpecialQuestDreamShard",
            "held_talents":"AttackMoveSpeed", "skill_menu":1});
        annotate(row.as_object_mut().unwrap());
        assert!(identify(row.as_object().unwrap()).is_none());
        assert!(coach::owned(row.as_object().unwrap()).is_empty());
        assert!(row.get("hero_controllers").is_none());
    }

    #[test]
    fn only_the_identified_hero_rank_is_published() {
        let ranks = crate::inventory::Ranks::from([("Scarlet".into(), 9), ("Romeo".into(), 2)]);
        let mut row = json!({"hero_name":"Romeo","level":10});
        attach_rank(row.as_object_mut().unwrap(), &ranks);
        assert_eq!(row["hero_rank"], 2);
        let row = row.as_object().unwrap();
        assert_eq!(
            restriction(row, "PowerChilled").as_deref(),
            Some("unlocks at rank 5")
        );
        assert_eq!(restriction(row, "DefenseQuest"), None);
    }

    #[test]
    fn cooldown_breaks_tie_and_locked_card_abstains() {
        let mut row = json!({"hero_name":"Scarlet","skill_menu":1,"offer_count":2,"offer_1":"PowerExtraComboPoints",
            "offer_2":"SpecialIgnite","offer_tier_1":0,"offer_tier_2":0,"hero_rank":1});
        let read = |r: &serde_json::Value| coach::recommend(r.as_object().unwrap());
        assert!(read(&row).is_none());
        row["special_cooldown_multiplier"] = json!(0.75);
        assert!(read(&row).unwrap().title.contains("Pyromania"));
        row["offer_1"] = json!("PassiveComboChain");
        assert!(read(&row).is_none());
    }

    #[test]
    fn item_advice_tracks_selected_starter() {
        let cards = ["Damage_Power".to_owned(), "Damage_Special".to_owned()];
        for (starter, index) in [("PowerWolfQuest", 0), ("SpecialCanHold", 1)] {
            let row = json!({"hero_name":"Scarlet","held_talents":starter});
            let picks = crate::items::rank(row.as_object().unwrap(), &cards).unwrap();
            assert_eq!(crate::items::winner(&picks).unwrap().id, cards[index]);
        }
    }

    #[test]
    fn rank_guidance_is_separate_from_offer_evidence() {
        let mut r =
            json!({"hero_name":"Juliet","skill_menu":1,"hero_rank":5,"level":5,"talent_count":4});
        let hint = |r: &serde_json::Value| ultimate(r.as_object().unwrap());
        assert_eq!(hint(&r).unwrap().detail, "Wild Waltz");
        r["hero_rank"] = json!(6);
        assert!(hint(&r).unwrap().detail.contains("Poison Flask"));
        r["hero_rank"] = json!(null);
        assert!(hint(&r).is_none());
        r["offer_count"] = json!(1);
        r["offer_1"] = json!("Skill Controller Ultimate Power 1");
        assert_eq!(hint(&r).unwrap().detail, "Wild Waltz");
    }

    #[test]
    fn numbered_upgrades_resolve_to_distinct_hero_icons() {
        let icons: BTreeMap<String, String> =
            serde_json::from_str(include_str!("../data/icons.json")).unwrap();
        for hero in HEROES.iter() {
            let mut found = HashSet::new();
            for branch in [1, 2] {
                for slot in [1, 2] {
                    let id = format!("Skill Controller Ultimate {branch} Upgrade {slot}");
                    let talent = hero.lookup(&id).unwrap();
                    assert!(found.insert(&talent.name));
                    assert!(icons.contains_key(&format!("{}/{}", hero.name, talent.name)));
                }
            }
            assert!(hero.lookup("Ultimate1Upgrade3").is_none());
        }
    }

    #[test]
    fn upgrade_offers_resolve_aliases_in_screen_order_for_every_hero() {
        for hero in HEROES.iter() {
            for branch in [1, 2] {
                let first = format!("Ultimate{branch}Upgrade1");
                let second = format!("Ultimate{branch}Upgrade2");
                let a = hero.lookup(&first).unwrap();
                let b = hero.lookup(&second).unwrap();
                for left in [&first, &a.key] {
                    for right in [&second, &b.key] {
                        for (one, two, expected) in [(left, right, [a, b]), (right, left, [b, a])] {
                            let mut row = json!({"hero_name":hero.name,"hero_rank":9,
                                "level":10,"talent_count":9,"talent_stage":"level_up",
                                "held_talents":format!("UltimatePower{branch}"),
                                "offer_count":2,"offer_1":one,"offer_2":two});
                            let read =
                                |r: &serde_json::Value| ultimate(r.as_object().unwrap()).unwrap();
                            let pair = read(&row).pair.unwrap();
                            assert_eq!(pair.each_ref().map(|c| &c.name), expected.map(|t| &t.name));
                            row["hero_rank"] = a.rank.into();
                            let single = read(&row);
                            assert!(single.pair.is_none());
                            assert_eq!(single.detail, a.name);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wild_waltz_upgrades_respect_hero_rank() {
        let mut row = json!({"hero_name":"Juliet","hero_rank":6,"level":10,"talent_count":9,
            "held_talents":"Skill Controller Ultimate Power 1","talent_stage":"level_up",
            "offer_count":2,"offer_1":"SkillControllerUltimate1Upgrade1","offer_2":"SkillControllerUltimate1Upgrade2"});
        let single = ultimate(row.as_object().unwrap()).unwrap();
        assert_eq!(single.detail, "Passion Dance");
        assert!(single.pair.is_none());
        row["hero_rank"] = json!(9);
        let pair = ultimate(row.as_object().unwrap()).unwrap().pair.unwrap();
        assert_eq!(pair.map(|c| c.name), ["Passion Dance", "Flashy Ending"]);
    }

    #[test]
    fn upgrade_names_require_the_held_ultimate_and_a_complete_pair() {
        let mut r = json!({"hero_name":"Juliet","hero_rank":6,"level":10,"talent_count":9,
            "held_talents":"Skill Controller Ultimate Power 2","talent_stage":"level_up",
            "offer_count":2,"offer_1":"SkillControllerUltimate2Upgrade1","offer_2":"SkillControllerUltimate2Upgrade2"});
        assert_eq!(
            ultimate(r.as_object().unwrap()).unwrap().detail,
            "Plague Flask"
        );
        r["hero_rank"] = json!(9);
        assert!(
            ultimate(r.as_object().unwrap())
                .unwrap()
                .detail
                .contains("Unstable Concoction")
        );
        r["held_talents"] = json!("Skill Controller Ultimate Power 1");
        assert!(ultimate(r.as_object().unwrap()).is_none());
    }

    #[test]
    fn ultimate_names_require_hero_and_distinct_cards() {
        let mut row =
            json!({"offer_count":2,"offer_1":"UltimatePower1","offer_2":"UltimatePower2"});
        assert!(ultimate(row.as_object().unwrap()).is_none());
        row["hero_name"] = json!("Juliet");
        let text = ultimate(row.as_object().unwrap()).unwrap().detail;
        assert!(text.contains("Wild Waltz") && text.contains("Poison Flask"));
        row["offer_2"] = json!("UltimatePower1");
        assert!(ultimate(row.as_object().unwrap()).is_none());
    }

    #[test]
    fn lotus_breaks_ammo_tie_only_with_an_active_burst() {
        let mut r = json!({"hero_name":"Juliet","held_talents":"AttackBurst","talent_tiers":"AttackBurst=2",
            "skill_menu":1,"offer_count":2,"offer_1":"PassiveMoreAmmo","offer_tier_1":0,
            "offer_2":"AttackIgnite","offer_tier_2":0});
        let cards = |v: &serde_json::Value| {
            let row = v.as_object().unwrap();
            ranked_offers(identify(row).unwrap(), row).unwrap()
        };
        let before = cards(&r);
        assert_eq!(before[0].0, before[1].0);
        r["active_items"] = json!("Curse_Life_On_Hit");
        let after = cards(&r);
        assert!(after[0].0 > after[1].0);
        assert_eq!(after[0].1.name, "Large Chambers");
        assert!(after[0].2.contains("lifesteal"));
        r["offer_1"] = json!("DefenseReload");
        assert!(cards(&r)[0].2.contains("lifesteal"));
    }
}

#[test]
fn all_hero_descriptions_resolve_including_runtime_aliases() {
    for h in HEROES.iter() {
        for t in &h.talents {
            let texts = crate::descriptions::talent(&h.name, &t.name)
                .unwrap_or_else(|| panic!("{} / {}", h.name, t.name));
            assert_eq!(texts.len(), if t.stage == 2 { 1 } else { 4 });
            assert!(texts.iter().all(|text| !text.trim().is_empty()));
        }
    }
}
