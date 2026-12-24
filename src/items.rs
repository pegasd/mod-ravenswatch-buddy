mod cards;
mod economy;
mod modifiers;
mod synergy;
use crate::inventory::Item;
use crate::melodies::Melody;
use crate::{Result, coach::Row};
#[cfg(feature = "desktop")]
pub(crate) use cards::source as card_source;
pub(crate) use economy::{balance, sandman, shop_offers, slots};
use std::collections::HashSet;
use std::sync::LazyLock;

static CATALOG: LazyLock<Vec<&Item>> = LazyLock::new(|| {
    let mut items: Vec<_> = crate::inventory::CATALOG.values().collect();
    items.sort_by(|a, b| a.id.cmp(&b.id));
    items
});

// Base rewards by difficulty, https://ravenswatch.wiki.gg/wiki/Grimoire
fn grimoire(id: &str) -> Option<(&'static str, u8, &'static str)> {
    let (kind, tier) = id.strip_prefix("Power_Up_Grimoire_")?.rsplit_once('_')?;
    let units = match tier {
        "Low" => 2,
        "Medium" => 3,
        "High" => 4,
        _ => return None,
    };
    Some(match kind {
        "Armor" => ("Chapter on Protection", units * 8, " Armor"),
        "Vitality" => ("Chapter on Health", units * 8, " Vitality"),
        "Damage" => ("Chapter on War", units * 3, " DMG"),
        "Dream_Shard" => ("Chapter of Dreams", units * 60, " Dream Shards"),
        "Crit_Chance" => ("Chapter on Luck", units * 3, "% Crit Chance"),
        "Crit_Damage" => ("Chapter on Anatomy", units * 10, "% Crit Damage"),
        "Reroll" => ("Chapter on Astronomy", units, " Stars of Fate"),
        _ => return None,
    })
}

// https://ravenswatch.wiki.gg/wiki/Astral_Shrine
fn shrine_upgrades(id: &str) -> Option<u8> {
    match id.rsplit_once('_')?.1 {
        "Low" => Some(1),
        "Medium" => Some(2),
        "High" => Some(3),
        _ => None,
    }
}

pub fn reward_amount(id: &str) -> Option<String> {
    if let Some(card) = id.strip_prefix("Power_Up_Astral_") {
        let n = shrine_upgrades(id)?;
        return Some(match card.rsplit_once('_')?.0 {
            "Reroll" => format!("+{} Stars of Fate", n + 1),
            "Upgrade_Talents" if n == 1 => "Upgrade 1 random talent".into(),
            "Upgrade_Talents" => format!("Upgrade {n} random talents"),
            "Relearn_Talents" if n == 1 => "Relearn at same quality".into(),
            "Relearn_Talents" => format!("Relearn · {}% chance of higher quality", 25 * (n - 1)),
            _ => return None,
        });
    }
    let (_, amount, unit) = grimoire(id)?;
    Some(format!("+{amount}{unit}"))
}

pub fn reward_name(id: &str) -> Option<&'static str> {
    if let Some((title, _, _)) = grimoire(id) {
        return Some(title);
    }
    let (kind, tier) = id.rsplit_once('_')?;
    if !matches!(tier, "Low" | "Medium" | "High") {
        return None;
    }
    Some(match kind {
        "Power_Up_Astral_Reroll" => "Vision of Fate",
        "Power_Up_Astral_Relearn_Talents" => "Vision of Renewal",
        "Power_Up_Astral_Upgrade_Talents" => "Vision of Enlightenment",
        _ => return None,
    })
}

pub fn catalog_item(id: &str) -> Option<&'static Item> {
    CATALOG
        .binary_search_by_key(&id, |item| item.id.as_str())
        .ok()
        .map(|index| CATALOG[index])
}

pub fn name(id: &str) -> &str {
    if let Some(title) = reward_name(id) {
        return title;
    }
    catalog_item(id)
        .and_then(|x| x.name.as_deref())
        .unwrap_or(id)
}

// Base prices only. Shop pools may contain hidden entries.
// https://ravenswatch.wiki.gg/wiki/Sandman
pub fn shop_price(id: &str) -> Option<u16> {
    if let Some(kind) = id.strip_prefix("Power_Up_Sandman_") {
        return Some(match kind {
            "Minor_Reroll" | "Minor_Heal" => 50,
            "Minor_Shield" | "Minor_Strength" => 75,
            "Medium_Duplicate_Common_Object" => 100,
            "Medium_Duplicate_Object" => 150,
            "Medium_Upgrade_2_Talent" | "Medium_Duplicate_Rare_Object" => 200,
            "Major_Upgrade_Talent_To_Legendary" | "Major_Duplicate_Epic_Object" => 250,
            _ => return None,
        });
    }
    match catalog_item(id)?.rarity.as_str() {
        "Common" => Some(100),
        "Rare" => Some(150),
        "Epic" => Some(250),
        "Legendary" | "Cursed" => Some(350),
        _ => None,
    }
}

pub(crate) fn global_price_factor(row: &Row) -> Option<f64> {
    // Older collectors reported zero. The scene reports one at normal prices.
    let scene = row.get("dream_shard_costs_modifier")?.as_f64()?;
    let all = row.get("reduce_all_dream_shard_prices")?.as_f64()?;
    if crate::modifiers::Modifiers::read(row).inflation {
        // Require independent agreement before applying doubled prices.
        return (scene == 2. && all > 0. && all <= 1.).then_some(2. * all);
    }
    ((scene == 0. || scene == 1.) && all > 0. && all <= 1.).then_some(all)
}

// Limit estimates to a single observed multiplier until stacking is verified.
pub fn estimated_price(row: &Row, base: u16) -> Option<u16> {
    let all = global_price_factor(row)?;
    let shop = row.get("reduce_sandman_dream_shard_prices")?.as_f64()?;
    if shop <= 0.
        || shop > 1.
        || (shop != 1.0 && (all != 1.0 || row.get("dream_shard_costs_modifier")?.as_f64()? == 2.))
    {
        return None;
    }
    let cost = (f64::from(base) * all * shop).round() as u16;
    (cost > 0).then_some(cost)
}

pub fn purchase_base(id: &str, quality: Option<&str>) -> Option<u16> {
    if !id.starts_with("SkillController") {
        return shop_price(id);
    }
    // Sandman records the resulting quality.
    match quality? {
        "Rare" => Some(70),
        "Epic" => Some(120),
        "Legendary" => Some(160),
        _ => None,
    }
}

fn resolve(label: &str) -> Option<&'static str> {
    let s = label.trim().replace('’', "'");
    CATALOG
        .iter()
        .find(|x| {
            x.id.eq_ignore_ascii_case(&s)
                || x.name
                    .as_ref()
                    .is_some_and(|n| n.replace('’', "'").eq_ignore_ascii_case(&s))
        })
        .map(|x| x.id.as_str())
}

#[derive(Debug)]
pub struct Pick {
    pub id: &'static str,
    pub reason: String,
    pub contextual: bool,
    copy: Option<&'static str>,
    score: u8,
}

pub(crate) fn set_size(rarity: &str, lucky: bool) -> Option<u64> {
    let count = match rarity {
        "Common" => 5,
        "Rare" => 4,
        "Epic" => 3,
        _ => return None,
    };
    Some(count - u64::from(lucky))
}

// Collection effects from buildmaker.ravenswatch.com.
pub(crate) fn collection_bonus(id: &str) -> Option<&'static str> {
    Some(match id {
        "Copy_Card" => "+25% crit DMG per other card type",
        "Damage_Per_Vitality" => "+20% crit chance",
        "Reduce_Primary_CD" => "+40% Power damage",
        "Reduce_Dash_CD" => "+15% move speed",
        "Gain_Armor_From_Talents_Rarity" => "Gain 40% of armor as DMG",
        "Gain_Shield_From_Orbs" => "+30 DMG while shielded",
        "Primary_Gain_Charge" => "+15% Power DMG per enemy debuff",
        "Defensive_Gain_Charge" => "Defense gives fading +40% speed",
        "Secondary_Gain_Charge" => "Special shocks up to 3 nearby foes",
        "Dash_Deal_Damage" => "Lightning strikes at Dash start",
        "Defense_To_Damage" => "+50% Defense damage",
        "Damage_Special" => "+40% Special crit chance",
        "Dash_Crit_Chance" => "+50% crit damage",
        "Collection_To_Damage" => "Epic sets also grant DMG",
        "Reduce_Defensive_CD" => "+40 armor",
        "Damage_Power" => "+40% Power crit chance",
        "Gain_Regeneration_On_Low_Life" => "+50 DMG while regenerating",
        "Reroll_To_Dream_Shards" => "First reroll is free",
        "Spawn_Consumables" => "+10 DMG, +20 Vitality, +20 armor",
        "Armor_Per_Object" => "Rare items also grant armor",
        "Reduce_CD_And_Buff_Ultimate" => "+40% Ultimate damage",
        "Reduce_All_DS_Price" => "Free Sandman purchase each chapter",
        "Increase_Shield" => "+50% shields given and received",
        "Increase_Damage_To_Boss_And_Ignore_Resistance" => "30% of damage bypasses armor",
        "AP_For_Dream_Shards_Stack" => "+30% Dream Shard gains",
        "Dash_Gain_Charge" => "Dash gives 10 shield for 6s",
        "Damage_Attack" => "+15% Attack speed",
        "Healing_Effect" => "+30 Vitality",
        "Gain_Passive_Heal" => "+30 DMG at full health",
        "Reduce_Secondary_CD" => "+40% Special damage",
        _ => return None,
    })
}

pub(crate) fn complete(row: &Row, id: &str) -> bool {
    let count = row
        .get("item_stacks")
        .and_then(|s| s.get(id))
        .and_then(|v| v.as_u64());
    catalog_item(id)
        .and_then(|i| set_size(&i.rarity, Melody::LuckyHans.completed(row)))
        .is_some_and(|needed| count.is_some_and(|n| n >= needed))
}

struct Build<'a> {
    rules: crate::modifiers::Modifiers,
    skills: Vec<&'static str>,
    defense_count: usize,
    row: &'a Row,
    stacks: Option<&'a Row>,
    doubled: Vec<String>,
    uncertain_set_size: bool,
    lucky: bool,
    wind: bool,
    fast: bool,
    upcoming_consumable: bool,
    focus: Option<crate::combat::Focus>,
    evidence: Option<crate::combat::Evidence>,
    early: bool,
    late: bool,
    balance: Option<i64>,
    extra_charges: bool,
    legendary_talents: Option<usize>,
    other_cards: Option<usize>,
    attack: bool,
    volcanic_shots: Option<u8>,
    speed_talent: bool,
    healing_talent: bool,
    healing_burst: bool,
    dash: bool,
    power: bool,
    special: bool,
    power_damage: bool,
    special_damage: bool,
    statuses: HashSet<&'static str>,
    piper_field_only: bool,
    risk: f64,
    fragile: bool,
    stars: Option<u64>,
    power_reduced: bool,
    special_reduced: bool,
    defense: bool,
    crit: bool,
    talents: Option<u64>,
    upgradeable: Option<u64>,
    epic_talents: Option<u64>,
}
pub(crate) fn keyed_offers(row: &Row, fewer_choices: bool) -> Vec<String> {
    if row.get("keyed_chest_inferred").and_then(|v| v.as_bool()) != Some(true)
        || crate::coach::party(row)
        || row.get("hero_count").and_then(|v| v.as_f64()) != Some(1.)
        || row
            .get("game_session_size")
            .is_some_and(|v| v.as_u64() != Some(1))
        || row.get("stock_probe_status").and_then(|v| v.as_str()) != Some("sampled")
    {
        return Vec::new();
    }
    let minimum_choices = if fewer_choices { 2 } else { 3 };
    crate::item_coach::verified_ids(row)
        .filter(|ids| {
            ids.len() >= minimum_choices
                && ids.iter().all(|id| {
                    catalog_item(id).is_some_and(|item| set_size(&item.rarity, false).is_some())
                })
        })
        .unwrap_or_default()
}

impl<'a> Build<'a> {
    fn from(row: &'a Row) -> Self {
        let hero = crate::heroes::identify(row);
        let volcanic_shots = hero.and_then(|hero| hero.volcanic_shots(row));
        let affinity = crate::heroes::affinities(row, hero);
        let rules = crate::modifiers::Modifiers::read(row);
        let n = |s: &str| row.get(s).and_then(|v| v.as_f64());
        // Interpolate between healthy and emergency scores from 65% to 20% HP.
        // Shared feathers can be replaced by teammate revivals.
        let health = n("hp")
            .zip(n("max_hp"))
            .filter(|(h, m)| *h >= 0. && *m > 0.)
            .map(|(h, m)| h / m);
        let danger = health.map_or(0., |fraction| ((0.65 - fraction) / 0.45).clamp(0., 1.));
        let reserve = if rules.no_feathers || n("revives") == Some(0.) {
            if health.is_none() { 1. } else { 0.5 }
        } else if n("revives") == Some(1.) {
            0.25
        } else {
            0.
        };
        let reserve = if crate::coach::party(row) {
            reserve * 0.35
        } else {
            reserve
        };
        let risk = danger + (1. - danger) * reserve;
        let talents = row
            .get("talent_count")
            .and_then(|v| v.as_u64())
            .or_else(|| {
                row.get("held_talents")?
                    .as_str()
                    .map(|names| names.split('|').filter(|s| !s.trim().is_empty()).count() as u64)
            });
        let tiers = row
            .get("talent_tiers")
            .and_then(|v| v.as_str())
            .and_then(|raw| {
                let tiers = raw
                    .split('|')
                    .map(|pair| {
                        pair.rsplit_once('=')?
                            .1
                            .trim()
                            .parse::<u8>()
                            .ok()
                            .filter(|n| *n <= 4)
                    })
                    .collect::<Option<Vec<_>>>()?;
                (Some(tiers.len() as u64) == talents).then_some(tiers)
            });
        let lucky = Melody::LuckyHans.completed(row);
        let evidence = crate::combat::evidence(row);
        let focus = evidence.as_ref().and_then(|e| e.focus(row));
        let doubled = keyed_offers(row, rules.fewer_choices);
        Self {
            rules,
            piper_field_only: !focus.is_some_and(|f| f.ability == "Special")
                && hero.is_some_and(|h| h.name == "Pied Piper")
                && !affinity.damage.contains("Special")
                && talents == Some(affinity.names.len() as u64)
                && !affinity.names.is_empty(),
            skills: affinity.names,
            defense_count: affinity.defense_count,
            lucky,
            wind: Melody::GooseGirl.completed(row),
            fast: Melody::Tortoise.completed(row),
            upcoming_consumable: Melody::Tailor.completed(row)
                && matches!(row.get("level").and_then(|v| v.as_u64()), Some(6..=9)),
            focus,
            evidence,
            row,
            stacks: row.get("item_stacks").and_then(|v| v.as_object()),
            doubled,
            uncertain_set_size: !lucky && row.contains_key("melody_seen"),
            talents,
            upgradeable: tiers
                .as_ref()
                .map(|ts| ts.iter().filter(|&&t| t < 3).count() as u64),
            epic_talents: tiers
                .as_ref()
                .map(|ts| ts.iter().filter(|&&t| t == 2).count() as u64),
            legendary_talents: tiers
                .as_ref()
                .map(|ts| ts.iter().filter(|&&t| t == 3).count()),
            early: !rules.single_chapter && n("chapter") == Some(0.0),
            late: rules.single_chapter || n("chapter").is_some_and(|c| c >= 2.),
            balance: row.get("active_items").and_then(|v| v.as_str()).map(|ids| {
                ids.split('|')
                    .filter_map(catalog_item)
                    .map(|i| match i.rarity.as_str() {
                        "Legendary" => -1,
                        "Cursed" => 1,
                        _ => 0,
                    })
                    .sum()
            }),
            extra_charges: rules.hyperactive
                || [
                    "Primary_Gain_Charge",
                    "Secondary_Gain_Charge",
                    "All_Abilities_Gain_Charge",
                ]
                .iter()
                .any(|id| crate::coach::item(row, id)),
            other_cards: row
                .get("active_items")
                .and_then(serde_json::Value::as_str)
                .map(|_| {
                    [
                        "Damage_Attack",
                        "Damage_Power",
                        "Damage_Special",
                        "Gain_Passive_Heal",
                    ]
                    .iter()
                    .filter(|id| crate::coach::item(row, id))
                    .count()
                }),
            volcanic_shots,
            speed_talent: affinity.speed_talent,
            healing_talent: affinity.healing_talent,
            healing_burst: volcanic_shots.is_some() && crate::heroes::attack_lifesteal(row),
            attack: affinity.damage.contains("Attack"),
            dash: affinity.casts.contains("Dash"),
            power: affinity.casts.contains("Power"),
            special: affinity.casts.contains("Special"),
            power_damage: affinity.damage.contains("Power"),
            special_damage: affinity.damage.contains("Special"),
            statuses: affinity.statuses,
            risk,
            fragile: risk >= 0.8,
            power_reduced: n("power_cooldown_multiplier").is_some_and(|v| v > 0. && v < 1.),
            special_reduced: n("special_cooldown_multiplier").is_some_and(|v| v > 0. && v < 1.),
            defense: affinity.casts.contains("Defense"),
            crit: affinity.crit || n("crit_chance").is_some_and(|v| v > 0.25),
            stars: row.get("rerolls").and_then(|v| v.as_u64()),
        }
    }

    fn lotus(&self) -> Option<(u8, String)> {
        let row = self.row;
        let ace_set = row
            .get("item_stacks")
            .and_then(|v| v.get("Damage_Attack"))
            .and_then(|v| v.as_u64())
            .is_some_and(|copies| copies >= if self.lucky { 3 } else { 4 });
        if let Some(shots) = self.volcanic_shots {
            let dash = row
                .get("cooldown_reduction_dash")
                .and_then(|v| v.as_f64())
                .is_some_and(|m| m > 0. && m <= 0.75)
                || crate::coach::item(row, "Dash_Gain_Charge");
            let score = 86 + 3 * (shots - 3) + 2 * u8::from(ace_set) + 2 * u8::from(dash);
            Some((
                score.min(96),
                format!("{shots} shots · 5% lifesteal, no orb healing"),
            ))
        } else if let Some(f) = self.focus.filter(|f| f.ability == "Attack") {
            let score = 80
                + f.points()
                + 4 * u8::from(f.sustained_attacks)
                + 2 * u8::from(self.speed_talent || ace_set);
            Some((
                score,
                format!("{}% Attack DMG · Lifesteal replaces orb healing", f.percent),
            ))
        } else if self.focus.is_none() && (self.speed_talent || ace_set) {
            Some((84, "Faster attacks · Lifesteal replaces orb healing".into()))
        } else {
            None
        }
    }

    fn base_score(&self, id: &'static str) -> Option<(u8, &'static str)> {
        let survival = |normal: u8, emergency: u8| {
            (f64::from(normal) * (1. - self.risk) + f64::from(emergency) * self.risk).round() as u8
        };
        Some(match id {
            "Extra_MO_Choice" => (
                if self.early || self.stars == Some(0) {
                    94
                } else {
                    72
                },
                "+2 Stars and an extra item choice",
            ),
            "Dash_Apply_Vulnerable" => (
                if self.dash { 91 } else { 73 },
                "Dash through enemies to apply Vulnerable",
            ),
            "Damage_Per_Cursed_Over_Legendary" => (
                survival(
                    match self.balance {
                        Some(n) if n < 0 => 19,
                        Some(2..) => 95,
                        Some(1) => 80,
                        _ => 41,
                    },
                    19,
                ),
                "+15 DMG per Cursed, -10 armor per Legendary",
            ),
            "Avoid_Death_Once_Per_Chapter" => (survival(81, 99), "Prevent death once per chapter"),
            "Vitality_Per_Health_Globe" => (
                if self.early { 84 } else { 53 },
                "Healing Orbs build permanent Vitality",
            ),
            "Clamp_High_Damage" => (survival(78, 97), "Cap burst damage at half your max HP"),
            "Reduce_All_Abilities_CD" => (
                if self.power || self.special || self.defense {
                    93
                } else {
                    82
                },
                "Cut Power, Special and Defense cooldowns",
            ),
            "Temp_Dmg_Per_Health_Globe" => (survival(75, 54), "Orbs add DMG until Death’s Door"),
            "Dash_Heal_For_Damage_Taken" => (
                if self.dash { 95 } else { survival(79, 95) },
                "Dash after hits to recover half the damage",
            ),
            "All_Abilities_Gain_Charge" => (
                if self.power || self.special { 90 } else { 71 },
                "Extra Power and Special charges",
            ),
            "Kill_Low_Life_Enemies" => (
                if self.early { 82 } else { 68 },
                "Finish low-health enemies and elites",
            ),
            "Defense_Heal" => (
                survival(if self.defense { 88 } else { 65 }, 88)
                    + if crate::coach::party(self.row) { 7 } else { 0 },
                "Defense heals nearby heroes in combat",
            ),
            "Curse_Increase_Power_Damage_And_Cooldown" => (
                if self.power_damage { 83 } else { 36 },
                "+100% Power damage, +50% cooldown",
            ),
            "Curse_Increase_Special_Damage_And_Cooldown" => (
                if self.special_damage { 83 } else { 36 },
                "+100% Special damage, +50% cooldown",
            ),
            "Charge_To_Damage" => (
                if self.extra_charges { 78 } else { 32 },
                "Trade extra Power/Special charges for DMG",
            ),
            "Curse_Stack_Shard_Quest" => (
                if self.early { 66 } else { 22 },
                "Divert 400 shards for +50% crit chance",
            ),
            "Curse_Lose_Life_Gain_Damage" => {
                (survival(38, 5), "+70 DMG, lose half max HP each minute")
            }
            "Curse_Life_On_Hit" => (
                if self.attack { 80 } else { 20 },
                "Attack lifesteal replaces orb healing",
            ),
            "Damage_Per_Legendary_Skill" => (
                match self.legendary_talents {
                    Some(3..) => 92,
                    Some(2) => 78,
                    Some(0) => 32,
                    _ => 55,
                },
                "+10 DMG per Legendary talent",
            ),
            "Increase_Vitality_Reduce_Crit_Chance" => {
                (survival(57, 73), "+60 Vitality, 25% less healing")
            }
            "Convert_Vitality_Into_AP" => {
                (survival(55, 17), "Vitality adds DMG but grants half the HP")
            }
            "Destroy_Legendary_To_Damage" => (15, "Sacrifice all current and future Legendaries"),
            "Double_Shard" => (
                survival(if self.early { 79 } else { 45 }, 16),
                "+50% shards, lose all at Death’s Door",
            ),
            "Dash_Intangible" => (
                if self.dash { survival(76, 31) } else { 31 },
                "Intangible Dash, take 15% more damage",
            ),
            "Power_Up_Heal" | "Power_Up_Sandman_Minor_Heal" => {
                let hp = self.row.get("hp")?.as_f64()?;
                let max = self.row.get("max_hp")?.as_f64()?;
                if max <= 0. || hp <= 0. {
                    return None;
                }
                if hp >= max {
                    (0, "Already at full health")
                } else if hp / max < 0.4 {
                    (100, "Recover from critical health")
                } else if hp / max < 0.7 {
                    (82, "Recover missing health")
                } else {
                    (32, "Little health missing")
                }
            }
            "Power_Up_Sandman_Minor_Shield" => (survival(60, 98), "Shield for 25% of max HP"),
            "Power_Up_Sandman_Minor_Strength" => (79, "Strength for five minutes"),
            "Power_Up_Sandman_Major_Upgrade_Talent_To_Legendary"
            | "Power_Up_Sandman_Medium_Upgrade_2_Talent" => {
                let n = self.upgradeable?;
                if n == 0 {
                    (0, "No upgradeable talents")
                } else if id.ends_with("Legendary") {
                    if self.epic_talents == Some(n) {
                        (76, "Raise one Epic to Legendary")
                    } else {
                        (87, "Raise a talent to Legendary")
                    }
                } else if n == 1 {
                    (53, "Only one talent can improve")
                } else if self.epic_talents == Some(n) {
                    if self.has("Damage_Per_Legendary_Skill") {
                        (98, "Two Legendaries · +20 DMG via Excalibur")
                    } else {
                        (91, "Raise two Epics to Legendary")
                    }
                } else {
                    (84, "Upgrade two random talents")
                }
            }

            "Power_Up_Armor" => (survival(61, 95), "Increase armor"),
            "Ultimate_Gain_Charge" => (76, "Save an extra Ultimate charge"),
            "Clear_Dash_Cooldown_On_Defense" => (
                if self.dash { 96 } else { 72 },
                "Reset Dash with Power, Special or Defense",
            ),
            "Upgrade_All_Talents_Once" => (
                if self.upgradeable == Some(0) && self.talents == Some(10) {
                    0
                } else {
                    92
                },
                "Upgrade current and future talents",
            ),
            "Copy_Card" => (
                match self.other_cards? {
                    0 => 20,
                    1 => 72,
                    _ => 96,
                },
                "Copy your other card types",
            ),
            "Damage_Attack" if self.healing_burst => {
                (96, "Stronger bursts heal more with lifesteal")
            }
            "Damage_Attack" if self.attack => (94, "Boost Attack damage for your build"),
            "Damage_Attack" => (64, "Increase Attack damage"),
            "Damage_Power" => (
                if self.power_damage { 92 } else { 62 },
                "Strengthen Power hits",
            ),
            "Damage_Special" => (
                if self.special_damage { 90 } else { 60 },
                "Strengthen Special hits",
            ),
            "Reduce_Primary_CD" => (
                if self.power_reduced {
                    69
                } else if self.power {
                    95
                } else {
                    70
                },
                "Use Power more often",
            ),
            "Primary_Gain_Charge" => (
                if self.power { 89 } else { 68 },
                "Store an extra Power charge",
            ),
            "Reduce_Secondary_CD" => (
                if self.special_reduced {
                    67
                } else if self.special {
                    90
                } else {
                    68
                },
                "Use Special more often",
            ),
            "Secondary_Gain_Charge" => (
                if self.special { 88 } else { 65 },
                "Store an extra Special charge",
            ),
            "Reduce_Dash_CD" | "Dash_Gain_Charge" if self.healing_burst => {
                (94, "Dash more often for lifesteal bursts")
            }
            "Reduce_Dash_CD" => (if self.dash { 90 } else { 62 }, "Dash more frequently"),
            "Dash_Gain_Charge" => (if self.dash { 91 } else { 65 }, "Keep a spare Dash charge"),
            "Dash_Crit_Chance" => (
                if self.dash { 86 } else { 59 },
                "Boost critical chance after Dash",
            ),
            "Dash_Deal_Damage" => (
                if self.dash { 74 } else { 48 },
                "Deal damage while dashing through enemies",
            ),
            "Defensive_Gain_Charge" => (survival(65, 94), "Store an extra Defense charge"),
            "Reduce_Defensive_CD" => (survival(61, 93), "Use Defense more often"),
            "Increase_Shield" => (survival(56, 99), "Gain a shield when hit"),
            "Gain_Passive_Heal" => (survival(58, 98), "Recover health over time"),
            "Gain_Armor_From_Talents_Rarity" => (survival(60, 96), "Gain armor from your talents"),
            "Gain_Shield_From_Orbs" => (survival(49, 89), "Gain shields from healing orbs"),
            "Healing_Effect" => (survival(52, 88), "Improve healing received"),
            "Gain_Regeneration_On_Low_Life" => (survival(47, 87), "Regenerate at critical health"),
            "Reroll_To_Dream_Shards" => (
                match (self.late, self.stars) {
                    (_, None | Some(0)) => 35,
                    (true, Some(1)) => 42,
                    (true, Some(2)) => 52,
                    (true, Some(3..=4)) => 62,
                    (true, Some(_)) => 70,
                    (false, Some(1)) if !self.early => 60,
                    (false, Some(2)) if !self.early => 72,
                    _ => 80,
                },
                "+25 shards per Star spent",
            ),
            "Reduce_All_DS_Price" => (70, "Lower Dream Shard prices"),
            "AP_For_Dream_Shards_Stack" => (
                if self.late { 72 } else { 66 },
                "+1 DMG per 150 shards already spent",
            ),
            "Collection_To_Damage" => (77, "Gain a reroll and benefit from completed sets"),
            "Increase_Damage_To_Boss_And_Ignore_Resistance" => (68, "Increase boss damage"),
            "Spawn_Consumables" if self.upcoming_consumable && !self.fragile => {
                (35, "Little Tailor gives a consumable next level")
            }
            "Spawn_Consumables" => (survival(40, 57), "Get consumables immediately"),
            "Armor_Per_Object" => (survival(47, 78), "Gain armor for Common items"),
            "Damage_Per_Vitality" => (57, "Gain damage from Vitality"),
            "Reduce_CD_And_Buff_Ultimate" => (62, "Use Ultimate more often"),
            "Defense_To_Damage" => (
                if self.defense { 79 } else { 45 },
                "Gain damage from Defense synergies",
            ),
            "Move_Speed_Reduced_Armor" if self.fast && !self.fragile => {
                (46, "Trade armor for speed on top of Tortoise’s +20%")
            }
            "Move_Speed_Reduced_Armor" => (survival(54, 18), "Trade armor for movement speed"),
            "Power_Up_Critical_Chance" => (78, "Increase critical chance"),
            "Power_Up_Critical_Damage" => {
                (if self.crit { 86 } else { 58 }, "Increase critical damage")
            }
            "Power_Up_Vitality" => (survival(60, 98), "Increase Vitality"),

            "Power_Up_Sandman_Minor_Reroll" => (
                if self.stars.unwrap_or(0) > 0 { 62 } else { 92 },
                "Gain a reroll",
            ),
            _ if id.starts_with("Power_Up_Astral_Relearn_Talents_") => (
                match self.talents {
                    Some(0 | 1) => 0,
                    Some(4..) => 20,
                    _ => 54,
                },
                "Rebuild around your starting talent",
            ),
            _ if id.starts_with("Power_Up_Astral_Upgrade_Talents_") => {
                let upgrades = u64::from(shrine_upgrades(id)?);
                let available = self.upgradeable.or(self.talents);
                match available {
                    Some(0) => (0, "No upgradeable talents"),
                    Some(n) if n < upgrades => (45, "Pick talents before upgrading"),
                    _ if self.talents.is_some_and(|n| n >= 4) => (88, "Upgrade existing talents"),
                    _ => (71, "Upgrade existing talents"),
                }
            }
            _ if id.starts_with("Power_Up_Astral_Reroll_") => {
                if self.stars == Some(0) {
                    (93, "Replenish rerolls")
                } else if self.talents.is_some_and(|n| n < 4) {
                    (85, "Find core talents")
                } else {
                    (65, "Save rerolls for later choices")
                }
            }
            _ if id.starts_with("Power_Up_Grimoire_Reroll_") => {
                let (_, gain, _) = grimoire(id)?;
                let score = match self.stars {
                    Some(0) => 93,
                    Some(1) if gain >= 3 => 80,
                    Some(1) => 72,
                    _ => 65,
                };
                (score, "Replenish rerolls")
            }
            _ if id.starts_with("Power_Up_Grimoire_Armor_") => {
                (survival(65, 97), "Reduce incoming damage")
            }
            _ if id.starts_with("Power_Up_Grimoire_Vitality_") => {
                (survival(63, 96), "Increase Vitality")
            }
            _ if id.starts_with("Power_Up_Grimoire_Crit_Chance_") => {
                (78, "Increase critical chance")
            }
            _ if id.starts_with("Power_Up_Grimoire_Crit_Damage_") => {
                (if self.crit { 86 } else { 58 }, "Increase critical damage")
            }
            _ if id == "Power_Up_Damage" || id.starts_with("Power_Up_Grimoire_Damage_") => {
                if self.wind {
                    (81, "Also boosts Goose Girl wind")
                } else {
                    (76, "Increase damage")
                }
            }
            _ if id.starts_with("Power_Up_Grimoire_Dream_Shard_") => {
                (61, "Gain shards for purchases")
            }
            _ => return None,
        })
    }

    fn score(&self, id: &'static str) -> Option<Pick> {
        if id.starts_with("Power_Up_Sandman_") && id.contains("Duplicate") {
            return self.shaping(id);
        }
        let (score, reason) = self.base_score(id)?;
        let mut points: u8 = score;
        let mut explanation = reason.to_owned();
        if id == "Curse_Life_On_Hit"
            && let Some(lotus) = self.lotus()
        {
            (points, explanation) = lotus;
        }
        if let Some(focus) = self.focus {
            let ability = match id {
                "Damage_Attack" => "Attack",
                "Damage_Power" | "Reduce_Primary_CD" | "Primary_Gain_Charge" => "Power",
                "Damage_Special" | "Reduce_Secondary_CD" | "Secondary_Gain_Charge" => "Special",
                "Reduce_Defensive_CD" | "Defensive_Gain_Charge" => "Defense",
                "Reduce_Dash_CD" | "Dash_Gain_Charge" => "Dash",
                "Reduce_CD_And_Buff_Ultimate" => "Ultimate",
                _ => "",
            };
            if focus.ability == ability {
                // A sustained majority can establish card affinity without a matching starter.
                let base = points;
                if focus.percent >= 55
                    && matches!(id, "Damage_Attack" | "Damage_Power" | "Damage_Special")
                {
                    points = points.max(87);
                }
                let boosted = (points + focus.points()).min(96).max(base);
                points = base + (f64::from(boosted - base) * (1. - self.risk)).round() as u8;
                if points > base {
                    explanation = focus.reason();
                }
            }
        }
        let mut contextual = false;
        if let Some((score, why)) = self.shard_value(id) {
            points = score;
            explanation = why;
            contextual = true;
        }
        if let Some((score, why)) = self.damage_reward(id) {
            points = score;
            explanation = why;
            contextual = true;
        }
        if let Some((floor, why)) = self.synergy(id)
            && floor >= points
        {
            contextual = true;
            points = floor;
            explanation = why;
        }
        if let Some((score, why)) = self.modifier_fit(id, points) {
            points = score;
            explanation = why.into();
            contextual = true;
        }
        let conflict = self.conflict(id);
        if let Some((limit, why)) = conflict {
            points = points.min(limit);
            explanation = why.into();
        }
        let doubled = self.doubled.iter().any(|offer| offer == id);
        let copies = if doubled { 2 } else { 1 };
        if let Some(count) = self
            .stacks
            .and_then(|s| s.get(id).map_or(Some(0), |v| v.as_u64()))
            && let Some(item) = catalog_item(id)
            && let Some(needed) = set_size(&item.rarity, self.lucky)
            && count < needed
            && let Some(effect) = collection_bonus(id)
        {
            // An unknown melody may have reduced the threshold by one.
            if needed - count <= copies && (!self.uncertain_set_size || count < needed - 1) {
                if self.coin_overlap(id) {
                    explanation = "Rain of Stars already covers the first reroll".into();
                } else {
                    points = (points + 24).min(99);
                    explanation = if self.uncertain_set_size {
                        format!("Set complete · {effect}")
                    } else {
                        format!("Set {needed}/{needed} · {effect}")
                    };
                }
            } else if id == "AP_For_Dream_Shards_Stack" && needed - count == copies + 1 {
                points += 5;
                explanation = format!("{} Eggs · DMG from past spending", count + copies);
            }
        }
        if let Some((_, why)) = conflict
            && explanation != why
        {
            explanation.push_str(" · ");
            explanation.push_str(why);
        }
        if doubled {
            explanation = format!("Likely ×2 · {explanation}");
        }
        Some(Pick {
            id,
            score: points,
            reason: explanation,
            copy: None,
            contextual,
        })
    }
}

pub fn single(row: &Row, id: &str) -> Option<(&'static str, String)> {
    let item = catalog_item(id)?;
    let build = Build::from(row);
    let pick = build.score(&item.id)?;
    // A standalone consumable has no competing card or proven reroll.
    if item.rarity == "Powerups" {
        return Some((if pick.score >= 50 { "Take" } else { "" }, pick.reason));
    }
    let action = if pick.score >= 50 {
        "Take"
    } else if build.stars.is_some_and(|stars| stars > 0) {
        "Consider a reroll"
    } else if item.rarity == "Cursed" {
        "Skip"
    } else {
        "Take"
    };
    Some((action, pick.reason))
}

pub fn coverage() {
    let empty = Row::new();
    let base = Build::from(&empty);
    let example = serde_json::json!({"active_items":"Damage_Attack","item_stacks":{"Damage_Attack":1},
        "hp":50,"max_hp":100,"talent_count":1,"talent_tiers":"AttackBurst=0"});
    let known = Build::from(example.as_object().unwrap());
    for rarity in ["Common", "Rare", "Epic", "Legendary", "Cursed", "Powerups"] {
        let mut missing = vec![];
        let mut conditional = vec![];
        let mut total = 0;
        for item in CATALOG.iter().filter(|x| x.rarity == rarity) {
            total += 1;
            if known.score(&item.id).is_none() {
                missing.push(item.id.as_str());
            } else if base.score(&item.id).is_none() {
                conditional.push(name(&item.id));
            }
        }
        println!("{rarity}: {}/{total} rules", total - missing.len());
        if !conditional.is_empty() {
            conditional.sort_unstable();
            conditional.dedup();
            println!("  Requires run data: {}", conditional.join(", "));
        }
        if !missing.is_empty() {
            println!("  Unranked: {}", missing.join(", "));
        }
    }
}

pub fn top_choices(ranked: &[Pick]) -> &[Pick] {
    let Some(first) = ranked.first() else {
        return ranked;
    };
    &ranked[..ranked.iter().take_while(|p| p.score == first.score).count()]
}

pub fn unranked<'a>(row: &Row, ids: &'a [String]) -> Vec<&'a str> {
    let build = Build::from(row);
    ids.iter()
        .map(String::as_str)
        .filter(|id| resolve(id).and_then(|id| build.score(id)).is_none())
        .collect()
}

pub fn rank(row: &Row, choices: &[String]) -> Result<Vec<Pick>> {
    if !(2..=6).contains(&choices.len()) {
        return Err("Expected two to six choices".into());
    }
    let build = Build::from(row);
    let mut seen = HashSet::new();
    let mut picks = Vec::new();
    for label in choices {
        let id = resolve(label).ok_or_else(|| format!("Unknown item: {label}"))?;
        if !seen.insert(id) {
            return Err(format!("Duplicate item: {label}").into());
        }
        picks.push(
            build
                .score(id)
                .ok_or_else(|| format!("No rule for {}", name(id)))?,
        );
    }
    build.compare_cards(&mut picks);
    picks.sort_by_key(|p| std::cmp::Reverse(p.score));
    build.dash_tie(&mut picks);
    Ok(picks)
}

pub fn winner(picks: &[Pick]) -> Option<&Pick> {
    let best = picks.first()?;
    (picks.get(1)?.score < best.score).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn catalog_has_rules_for_every_object() {
        let row = json!({"active_items":""});
        let build = Build::from(row.as_object().unwrap());
        let objects: Vec<_> = CATALOG
            .iter()
            .filter(|item| item.rarity != "Powerups")
            .collect();
        assert_eq!(objects.len(), 58);
        for item in objects {
            assert!(build.score(&item.id).is_some(), "{}", item.id);
        }
    }

    #[test]
    fn a_completed_set_keeps_the_build_conflict_visible() {
        let row = json!({"item_stacks":{"Damage_Special":3}});
        let mut build = Build::from(row.as_object().unwrap());
        build.piper_field_only = true;
        let pick = build.score("Damage_Special").unwrap();
        assert_eq!(pick.score, 42);
        assert!(pick.reason.starts_with("Set 4/4"));
        assert!(
            pick.reason
                .contains("No direct Special damage in this build")
        );
    }

    #[test]
    fn all_collection_reasons_match_their_rarity() {
        for item in CATALOG.iter() {
            for lucky in [false, true] {
                let Some(size) = set_size(&item.rarity, lucky) else {
                    continue;
                };
                let mut row = json!({"item_stacks":{(item.id.clone()):size-1},"active_items":""});
                if lucky {
                    row["completed_melodies"] = json!("Lucky_Hans_Melody");
                }
                let pick = Build::from(row.as_object().unwrap())
                    .score(&item.id)
                    .unwrap();
                assert!(
                    pick.reason.starts_with(&format!("Set {size}/{size} · ")),
                    "{}",
                    item.id
                );
            }
        }
    }

    #[test]
    fn lucky_hans_only_changes_thresholds_after_completion() {
        for (id, needed) in [
            ("Reduce_All_DS_Price", 4),
            ("Damage_Attack", 3),
            ("Reduce_Dash_CD", 2),
        ] {
            let mut row = json!({"pending_melody":"Lucky_Hans_Melody","completed_melodies":"Otohime_Melody","item_stacks":{(id):needed-1}});
            let pick =
                |r: &serde_json::Value| Build::from(r.as_object().unwrap()).score(id).unwrap();
            let normal = pick(&row);
            assert!(!normal.reason.starts_with("Set "));
            row["completed_melodies"] = json!("Otohime_Melody|Lucky_Hans_Melody");
            let final_copy = pick(&row);
            assert!(final_copy.score > normal.score);
            assert!(
                final_copy
                    .reason
                    .starts_with(&format!("Set {needed}/{needed} · "))
            );
            row["item_stacks"][id] = json!(needed);
            assert_eq!(pick(&row).score, normal.score);
            row["completed_melodies"] = json!("Otohime_Melody");
            assert!(pick(&row).reason.starts_with("Set "));
            row["melody_seen"] = json!(true);
            assert_eq!(pick(&row).score, normal.score);
        }
    }

    #[test]
    fn only_the_last_copy_gets_a_collection_bonus() {
        for (id, needed) in [
            ("Reduce_All_DS_Price", 5),
            ("Damage_Attack", 4),
            ("Reduce_Primary_CD", 3),
        ] {
            let score = |copies, melody| {
                let mut row = json!({"item_stacks":{(id):copies}});
                if melody {
                    row["melody_seen"] = json!(true);
                }
                Build::from(row.as_object().unwrap())
                    .score(id)
                    .unwrap()
                    .score
            };
            let base = score(needed - 2, false);
            assert!(score(needed - 1, false) > base);
            assert_eq!(score(needed, false), base);
            assert_eq!(score(needed - 1, true), base);
        }
    }

    #[test]
    fn ultimate_does_not_hide_legendary_talents_or_count_as_one() {
        let row = json!({"talent_count":4,"talent_tiers":"A=3 | B=3 | C=1 | Ultimate=4"});
        let build = Build::from(row.as_object().unwrap());
        assert_eq!(build.legendary_talents, Some(2));
        assert_eq!(build.upgradeable, Some(1));
    }

    #[test]
    fn joker_requires_inventory_and_counts_distinct_card_types() {
        let mut r = json!({});
        let cards = [
            "Copy_Card".to_owned(),
            "AP_For_Dream_Shards_Stack".to_owned(),
        ];
        let compare = |v: &serde_json::Value| rank(v.as_object().unwrap(), &cards);
        assert!(compare(&r).is_err());
        r["active_items"] = json!("Copy_Card");
        assert_eq!(compare(&r).unwrap()[0].id, "AP_For_Dream_Shards_Stack");
        r["active_items"] = json!("Damage_Power|Damage_Power");
        let one = compare(&r).unwrap()[0].score;
        r["active_items"] = json!("Damage_Power|Damage_Special");
        assert!(compare(&r).unwrap()[0].score > one);
    }

    #[test]
    fn price_estimates_require_known_modifiers() {
        let mut r = json!({"reduce_all_dream_shard_prices":0.729,
            "reduce_sandman_dream_shard_prices":1,"dream_shard_costs_modifier":0});
        for (base, actual) in [
            (50, 36),
            (70, 51),
            (100, 73),
            (120, 87),
            (150, 109),
            (160, 117),
            (250, 182),
        ] {
            assert_eq!(estimated_price(r.as_object().unwrap(), base), Some(actual));
        }
        r["reduce_sandman_dream_shard_prices"] = json!(0.9);
        assert!(estimated_price(r.as_object().unwrap(), 150).is_none());
        r["reduce_all_dream_shard_prices"] = json!(1);
        assert_eq!(estimated_price(r.as_object().unwrap(), 150), Some(135));
        r["dream_shard_costs_modifier"] = json!(1);
        assert_eq!(estimated_price(r.as_object().unwrap(), 250), Some(225));
        r["dream_shard_costs_modifier"] = json!(1.25);
        assert!(estimated_price(r.as_object().unwrap(), 150).is_none());
        assert!(estimated_price(&Row::new(), 150).is_none());
    }

    #[test]
    fn prices_cover_the_shop_catalog_only() {
        for item in CATALOG.iter() {
            assert_eq!(
                shop_price(&item.id).is_some(),
                item.rarity != "Powerups" || item.id.starts_with("Power_Up_Sandman_"),
                "{}",
                item.id
            );
        }
        for (label, cost) in [
            ("Power_Up_Sandman_Minor_Heal", 50),
            ("Dream of Invulnerability", 75),
            ("Major Shaping", 200),
            ("Golden Egg", 150),
            ("Grandiose Shaping", 250),
            ("Sand of Enlightenment", 250),
        ] {
            assert_eq!(shop_price(resolve(label).unwrap()), Some(cost));
        }
        assert_eq!(shop_price("Power_Up_Heal"), None);
        assert_eq!(shop_price("?"), None);
    }

    #[test]
    fn shrine_tiers_and_build_stage() {
        for (tier, n) in [("Low", 1), ("Medium", 2), ("High", 3)] {
            let cards = ["Relearn_Talents", "Upgrade_Talents", "Reroll"]
                .map(|kind| format!("Power_Up_Astral_{kind}_{tier}"));
            assert!(
                reward_amount(&cards[0])
                    .unwrap()
                    .contains(["same quality", "25%", "50%"][n - 1])
            );
            assert!(reward_amount(&cards[1]).unwrap().contains(&n.to_string()));
            assert_eq!(
                reward_amount(&cards[2]).unwrap(),
                format!("+{} Stars of Fate", n + 1)
            );
            for (count, tiers, stars, expected) in [
                (1, "A=0", 3, 2),
                (4, "A=0 | B=1 | C=2 | D=3", 3, 1),
                (4, "A=3 | B=3 | C=3 | D=3", 3, 2),
                (5, "", 0, 2),
            ] {
                let row = json!({"talent_count":count,"talent_tiers":tiers,"rerolls":stars});
                let picks = rank(row.as_object().unwrap(), &cards).unwrap();
                assert_eq!(winner(&picks).unwrap().id, cards[expected]);
            }
        }
        assert!(reward_amount("Power_Up_Astral_Reroll_Unknown").is_none());
    }

    #[test]
    fn grimoire_amounts_and_low_star_priority() {
        for (tier, gain) in [("Low", 2), ("Medium", 3), ("High", 4)] {
            let cards = ["Damage", "Reroll", "Armor"]
                .map(|kind| format!("Power_Up_Grimoire_{kind}_{tier}"));
            assert_eq!(
                reward_amount(&cards[1]).unwrap(),
                format!("+{gain} Stars of Fate")
            );
            for (stars, winner_slot) in [(0, 1), (1, usize::from(gain >= 3)), (3, 0)] {
                let row = json!({"rerolls":stars,"hp":99,"max_hp":99,"revives":6});
                let picks = rank(row.as_object().unwrap(), &cards).unwrap();
                assert_eq!(winner(&picks).unwrap().id, cards[winner_slot]);
            }
        }
        assert_eq!(
            reward_amount("Power_Up_Grimoire_Dream_Shard_High").unwrap(),
            "+240 Dream Shards"
        );
        assert!(reward_amount("Power_Up_Grimoire_Reroll_Unknown").is_none());
    }

    #[test]
    fn rewards_change_with_survival_and_rerolls() {
        let mut r = json!({"hp":90,"max_hp":100,"rerolls":2});
        let rank_ids = |v: &serde_json::Value, ids: [&str; 2]| {
            let picks = rank(v.as_object().unwrap(), &ids.map(String::from)).unwrap();
            winner(&picks).unwrap().id
        };
        let books = [
            "Power_Up_Grimoire_Armor_Medium",
            "Power_Up_Grimoire_Damage_Medium",
        ];
        assert_eq!(rank_ids(&r, books), books[1]);
        r["hp"] = json!(15);
        assert_eq!(rank_ids(&r, books), books[0]);
        let shrine = [
            "Power_Up_Astral_Reroll_Medium",
            "Power_Up_Astral_Upgrade_Talents_Medium",
        ];
        assert_eq!(rank_ids(&r, shrine), shrine[1]);
        r["rerolls"] = json!(0);
        assert_eq!(rank_ids(&r, shrine), shrine[0]);
    }

    #[test]
    fn survival_weight_is_continuous_and_shared_feathers_matter_less() {
        let shield = |hp, revives, size| {
            let row = json!({"hp":hp,"max_hp":100,"revives":revives,"game_session_size":size});
            Build::from(row.as_object().unwrap())
                .score("Increase_Shield")
                .unwrap()
                .score
        };
        assert!(shield(39, 2, 1).abs_diff(shield(40, 2, 1)) <= 2);
        assert!(shield(100, 0, 1) > shield(100, 1, 1));
        assert!(shield(100, 1, 1) > shield(100, 1, 2));
        assert!(shield(100, 1, 1) < shield(35, 2, 1));
        assert_eq!(shield(10, 3, 2), 99);
    }
    #[test]
    fn priorities_and_validation() {
        let mut r = json!({"held_talents":"Skill Controller Attack Move Speed","rerolls":3});
        let top = |r: &serde_json::Value, pair: &[&str]| {
            let v = pair.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            rank(r.as_object().unwrap(), &v)
                .ok()
                .and_then(|p| winner(&p).map(|w| w.id))
        };
        assert_eq!(
            top(
                &r,
                &["Horn of Plenty", "Goldilocks’ Porridge", "Leprechaun Coin"]
            ),
            Some("Reroll_To_Dream_Shards")
        );
        let chest = ["Raven Skull", "Raven Claw", "Charmstone"];
        assert_eq!(top(&r, &chest), Some("Reduce_Primary_CD"));
        assert_eq!(
            top(&r, &["Raven Claw", "Fairy Dust"]),
            Some("Reduce_Primary_CD")
        );
        r["revives"] = json!(0);
        assert_eq!(
            top(&r, &["Raven Claw", "Fairy Dust"]),
            Some("Increase_Shield")
        );
        assert_eq!(top(&r, &["Raven Claw", "Reduce_Primary_CD"]), None);
        assert_eq!(top(&r, &["Raven Claw", "?"]), None);
        assert_eq!(top(&r, &["Raven Claw", "Joker Card"]), None);
    }

    #[test]
    fn supplemental_speed_and_upcoming_consumables_have_limited_weight() {
        let mut r = json!({"completed_melodies":"Turtle_Melody|The_Tailor_Melody","level":5});
        let score = |v: &serde_json::Value, id| {
            Build::from(v.as_object().unwrap()).score(id).unwrap().score
        };
        assert!(score(&r, "Move_Speed_Reduced_Armor") < 50);
        let baseline = score(&r, "Spawn_Consumables");
        for level in [6, 9] {
            r["level"] = json!(level);
            assert!(score(&r, "Spawn_Consumables") < baseline);
        }
        r["level"] = json!(10);
        assert_eq!(score(&r, "Spawn_Consumables"), baseline);
        r["level"] = json!(8);
        r["hp"] = json!(10);
        r["max_hp"] = json!(100);
        assert!(score(&r, "Spawn_Consumables") > baseline);
    }

    #[test]
    fn solo_keyed_chest_can_complete_a_set_across_a_checkpoint() {
        let mut r = json!({"hero_count":1,"item_menu":1,"selection_screen":"SelectionMenu",
            "selection_kind":"item_or_reward","keyed_chest_inferred":true,
            "stock_probe":"Gain_Regeneration_On_Low_Life|Dash_Deal_Damage|Reduce_Dash_CD",
            "stock_sources":"owner_resource|owner_resource|owner_resource","stock_probe_status":"sampled",
            "item_stacks":{"Reduce_Dash_CD":1},"melody_seen":true});
        let wing = |v: &serde_json::Value| {
            Build::from(v.as_object().unwrap())
                .score("Reduce_Dash_CD")
                .unwrap()
        };
        assert_eq!(
            wing(&r).reason,
            "Likely ×2 · Set complete · +15% move speed"
        );
        for (key, value) in [
            ("hero_count", json!(2)),
            ("hero_count", json!(null)),
            ("game_session_size", json!(2)),
            ("keyed_chest_inferred", json!(false)),
            ("stock_probe_status", json!("awaiting_reroll")),
            (
                "stock_sources",
                json!("unknown|owner_resource|owner_resource"),
            ),
            (
                "stock_probe",
                json!("Damage_Attack|Damage_Power|Damage_Special"),
            ),
        ] {
            let mut other = r.clone();
            other[key] = value;
            assert_eq!(wing(&other).score + 24, wing(&r).score);
            assert!(!wing(&other).reason.contains("×2"));
        }
        r["stock_probe"] = json!("Dash_Deal_Damage|Reduce_Dash_CD");
        r["stock_sources"] = json!("owner_resource|owner_resource");
        assert!(!wing(&r).reason.contains("×2"));
        r["run_modifiers"] = json!("LessChoices");
        assert!(wing(&r).reason.contains("×2"));
        r["item_stacks"]["Reduce_Dash_CD"] = json!(2);
        assert!(!wing(&r).reason.contains("Set"));
        r.as_object_mut().unwrap().remove("melody_seen");
        assert!(wing(&r).reason.contains("Set 3/3"));
        r["item_stacks"]["Reduce_Dash_CD"] = json!(3);
        assert!(!wing(&r).reason.contains("Set"));
        r["completed_melodies"] = json!("Lucky_Hans_Melody");
        r["item_stacks"] = json!({});
        assert!(wing(&r).reason.contains("Set 2/2"));
    }

    #[test]
    fn lotus_values_confirmed_volcanic_shots_tiers_only() {
        let mut r =
            json!({"hero_name":"Juliet","held_talents":"Skill Controller Attack Controller Burst"});
        let pick =
            |r: &serde_json::Value, id| Build::from(r.as_object().unwrap()).score(id).unwrap();
        let lotus = |r: &serde_json::Value| pick(r, "Curse_Life_On_Hit");
        let generic = lotus(&r).score;
        let mut previous = generic;
        for tier in 0..=3 {
            r["talent_tiers"] = json!(format!("Skill Controller Attack Controller Burst={tier}"));
            let card = lotus(&r);
            assert!(card.score > previous);
            assert_eq!(
                card.reason,
                format!("{} shots · 5% lifesteal, no orb healing", tier + 3)
            );
            previous = card.score;
        }
        let dash = pick(&r, "Reduce_Dash_CD").score;
        r["life_on_hit_basic"] = json!(0.05);
        assert!(pick(&r, "Reduce_Dash_CD").score > dash);
        assert!(pick(&r, "Damage_Attack").reason.contains("lifesteal"));
        for tiers in [
            "AttackBurst=4",
            "AttackBurst=1|AttackBurst=2",
            "PowerDoubleShot=2",
        ] {
            r["talent_tiers"] = json!(tiers);
            assert_eq!(lotus(&r).score, generic);
            assert_eq!(pick(&r, "Reduce_Dash_CD").score, dash);
        }
        r["talent_tiers"] = json!("AttackBurst=2");
        r["held_talents"] = json!("PowerDoubleShot");
        assert!(!lotus(&r).reason.contains("shots"));
    }

    #[test]
    fn lotus_recognizes_attack_speed_across_heroes_and_extra_dashes_on_juliet() {
        let score = |r: &serde_json::Value| {
            Build::from(r.as_object().unwrap())
                .score("Curse_Life_On_Hit")
                .unwrap()
                .score
        };
        for (hero, talent) in [
            ("Pied Piper", "AttackMoveSpeed"),
            ("Aladdin", "DefenseDash"),
            ("Beowulf", "AttackSpeed"),
            ("Melusine", "AttackSpeed"),
            ("Romeo", "AttackPanache"),
            ("Scarlet", "PassiveComboUseBonus"),
            ("Geppetto", "AttackGroupSpeed"),
            ("Kintaro", "AttackChainSpeed"),
        ] {
            assert_eq!(
                score(&json!({"hero_name":hero,"held_talents":talent})),
                84,
                "{hero}"
            );
        }
        let mut r = json!({"hero_name":"Juliet","held_talents":"AttackBurst","talent_tiers":"AttackBurst=2"});
        let base = score(&r);
        r["item_stacks"] = json!({"Damage_Attack":4});
        assert!(score(&r) > base);
        let set = score(&r);
        r["cooldown_reduction_dash"] = json!(0.3164);
        assert!(score(&r) > set);
        r["cooldown_reduction_dash"] = json!(1.0);
        r["active_items"] = json!("Dash_Gain_Charge");
        assert!(score(&r) > set);
    }

    #[test]
    fn lotus_rewards_consistent_attack_damage_on_any_hero() {
        let mut r = json!({"hero_name":"Merlin","combat_run":1,
            "enemy_hits_attack":60,"recent_hits_attack":60,"dealt_attack":3600,
            "enemy_damage_attack":3600,"recent_damage_attack":3600,"recent_burst_attack":600,
            "recent_enemy_seconds":12,"recent_attack_seconds":10});
        let score = |r: &serde_json::Value| {
            Build::from(r.as_object().unwrap())
                .score("Curse_Life_On_Hit")
                .unwrap()
                .score
        };
        let sustained = score(&r);
        r["recent_attack_seconds"] = json!(4);
        assert!(score(&r) < sustained);
        r["recent_burst_attack"] = json!(3600);
        assert_eq!(score(&r), 20);
    }

    #[test]
    fn coin_value_depends_on_chapter_stars_and_set_completion() {
        let egg = "AP_For_Dream_Shards_Stack";
        let coin = "Reroll_To_Dream_Shards";
        let ids = [coin, egg, "Spawn_Consumables"].map(str::to_owned);
        let mut r =
            json!({"chapter":2,"level":9,"rerolls":2,"item_stacks":{(egg):2},"melody_seen":true});
        let picks = |r: &serde_json::Value| rank(r.as_object().unwrap(), &ids).unwrap();
        let late = picks(&r);
        assert_eq!(winner(&late).unwrap().id, egg);
        assert!(late[0].reason.starts_with("3 Eggs"));
        r.as_object_mut().unwrap().remove("melody_seen");
        r["item_stacks"][coin] = json!(4);
        r["item_stacks"][egg] = json!(0);
        assert_eq!(winner(&picks(&r)).unwrap().id, coin);
        r["item_stacks"] = json!({});
        r["chapter"] = json!(0);
        assert_eq!(winner(&picks(&r)).unwrap().id, coin);
        r["rerolls"] = json!(0);
        assert_eq!(winner(&picks(&r)).unwrap().id, egg);
    }
}
