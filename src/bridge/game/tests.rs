use super::*;
use serde_json::json;
const LOCAL: u64 = 0x11000;
const BODY: u64 = 0x14000;
const CC: u64 = 0x15000;
const HP: u64 = 0x16000;
const GROUP: u64 = 0x17000;
const SCORE: u64 = 0x19000;

struct Fixture(Vec<u8>);
impl Image for Fixture {
    fn base(&self) -> u64 {
        0x140000000
    }
    fn copy(&self, address: u64, dst: &mut [u8]) -> bool {
        let Some(src) = self
            .0
            .get(address as usize..)
            .and_then(|b| b.get(..dst.len()))
        else {
            return false;
        };
        dst.copy_from_slice(src);
        true
    }
    fn regions(&self) -> Vec<Region> {
        std::iter::once(0x10000..self.0.len() as u64).collect()
    }
}
impl Fixture {
    fn put(&mut self, addr: u64, data: &[u8]) {
        self.0[addr as usize..][..data.len()].copy_from_slice(data)
    }
    fn q(&mut self, addr: u64, n: u64) {
        self.put(addr, &n.to_le_bytes())
    }
    fn f(&mut self, addr: u64, n: f32) {
        self.put(addr, &n.to_le_bytes())
    }
    fn new() -> Self {
        let mut g = Self(vec![0; 0x30000]);
        for (addr, kind) in [
            (LOCAL, HERO),
            (BODY, ENTITY),
            (CC, CHARACTER),
            (HP, HIT_POINT),
            (GROUP, LEVEL),
        ] {
            g.q(addr, g.base() + kind);
        }
        for (at, value) in [
            (LOCAL + 8, BODY),
            (LOCAL + 0x1dc8, 1),
            (LOCAL + 0x2f8, CC),
            (LOCAL + 0x1dc0, 0x1a000),
            (LOCAL + 0x1df0, SCORE),
            (CC + 8, BODY),
            (HP + 8, BODY),
            (CC + 0x78, HP),
            (GROUP + 0x10, 0x18000),
            (GROUP + 0x70, 0x18000),
            (GROUP + 0x108, 0x18500),
            (0x18500, 3 + (65 << 32)),
            (BODY + 0x28, 0x1b000),
            (0x1b008, 0x1c001),
        ] {
            g.q(at, value)
        }
        g.put(0x1c001, b"Heroes/Hero_Piper.entity.ot\0");
        g.f(HP + 0xe8, 72.);
        g.f(HP + 0xec, 80.);
        g.f(LOCAL + 0x15e8, 500.);
        g.f(SCORE + 0xa8, 30.);
        g.f(SCORE + 0xb4, 20.);
        g.f(SCORE + 0xb8, 10.);
        g.f(SCORE + 0xcc, 15.);
        g
    }
}

#[test]
fn hero_overrides_mask_defaults_even_when_invalid() {
    let mut g = Fixture::new();
    for (p, n) in [
        (CC + 0x4c8, 0x20000),
        (0x20080, 0x21000),
        (0x21030, 0x22000),
        (0x21038, 0x23000),
        (0x21048, 31),
        (0x200c0, 0x24000),
        (0x200c8, 2),
        (0x24000, 0x188671a6),
        (0x24010, 4),
        (0x24038, 0x15b45d84),
        (0x24048, 4),
        (0x23000, 0x15b45d84),
        (0x23008, 0x25000),
        (0x25050, 4),
        (0x23010, 0x18827f5c),
        (0x23018, 0x26000),
        (0x26050, 4),
    ] {
        g.q(p, n);
    }
    g.f(0x24018, 3.);
    g.f(0x24050, 0.75);
    g.f(0x25058, 1.);
    g.f(0x26058, 0.25);
    let read = |g: &Fixture| {
        let mut row = crate::coach::Row::new();
        stats::observe(g, LOCAL, &mut row);
        row
    };
    assert_eq!(read(&g)["power_cooldown_multiplier"], 0.75);
    assert_eq!(read(&g)["damage_to_boss_bonus"], 0.25);
    g.f(0x24050, f32::NAN);
    assert!(!read(&g).contains_key("power_cooldown_multiplier"));
    g.q(0x200c8, 1);
    assert_eq!(read(&g)["power_cooldown_multiplier"], 1.);
    g.q(0x200c8, 513);
    assert!(read(&g).is_empty());
}

#[test]
fn local_frame_is_revalidated_and_inconsistent_totals_are_omitted() {
    let mut g = Fixture::new();
    let mut reader = Reader::default();
    let hero = reader.poll(&g).unwrap();
    assert_eq!(
        (hero.hero_name, hero.level, hero.xp),
        (Some("Pied Piper"), 3, 65)
    );
    let mut row = serde_json::to_value(hero).unwrap();
    reader.enrich(&g, row.as_object_mut().unwrap());
    assert_eq!(row["dealt_power"], 10.);
    assert_eq!(row["engine_best_hit"], 15.);
    assert_eq!(row["dealt_attack"], 20.);
    assert_eq!(row["item_stacks"], json!({}));
    g.f(SCORE + 0xb4, 15.);
    assert_eq!(reader.poll(&g).unwrap().damage, None);
    g.q(LOCAL + 0x1dc8, 0);
    assert!(reader.poll(&g).is_none());
}
#[test]
fn ignore_menu_heroes_foreign_components_invalid_health_and_missing_progress() {
    for field in [
        LOCAL + 0x1df0,
        LOCAL + 0x1dc0,
        CC + 8,
        HP + 8,
        GROUP + 0x70,
        0x18500,
    ] {
        let mut g = Fixture::new();
        g.q(field, 0);
        assert!(Reader::default().poll(&g).is_none());
    }
    for value in [f32::NAN, -1., 81., f32::INFINITY] {
        let mut g = Fixture::new();
        g.f(HP + 0xe8, value);
        assert!(sample(&g, LOCAL, GROUP).is_none());
    }
}
#[test]
fn shaping_changes_the_existing_stack_without_a_second_controller() {
    let mut g = Fixture::new();
    g.q(LOCAL + 0xdb0, 0x20000);
    g.q(LOCAL + 0xdb8, 1 + (2 << 32));
    g.q(0x20000, 0x21000);
    g.q(0x21000, g.base() + 0xf0c638);
    g.q(0x21008, 0x22000);
    g.q(0x22000, g.base() + ENTITY);
    g.q(0x22028, 0x23000);
    g.q(0x23008, 0x24000);
    g.put(0x24000, b"Items/Primary_Gain_Charge.entity.ot\0");
    g.q(0x212a8, 0x25000);
    for n in [1, 2, 1] {
        g.q(0x25050, n);
        let row = json!(sample(&g, LOCAL, GROUP).unwrap());
        assert_eq!(row["item_stacks"], json!({"Primary_Gain_Charge":n}));
        assert_eq!(row["active_items"], "Primary_Gain_Charge");
    }
    let swapped = CountReads {
        image: g,
        calls: Default::default(),
        replace: Some(0x20000),
        seen: Default::default(),
    };
    assert!(loadout::objects(&swapped, LOCAL).is_none());
    let mut g = swapped.image;
    g.q(LOCAL + 0xdb8, 2 + (2 << 32));
    g.q(0x20008, 0x21000);
    assert!(loadout::objects(&g, LOCAL).is_none());
    g.q(LOCAL + 0xdb8, 1 + (2 << 32));
    g.q(0x25050, 0);
    assert!(loadout::objects(&g, LOCAL).is_none());
}

#[test]
fn accept_only_owned_talents_and_preserve_tier_changes() {
    let mut g = Fixture::new();
    g.q(LOCAL + 0x1020, 0x21000);
    g.q(0x21008, BODY);
    g.q(0x21078, LOCAL);
    g.q(0x21068, 0x22000);
    g.q(0x21010, 0x23000);
    g.q(0x230e8, 0x24000);
    g.put(0x24000, b"Skill Controller Defensive Armor Quest\0");
    for tier in [1, 2] {
        g.q(0x22000, tier);
        let row = json!(loadout::talents(&g, LOCAL, BODY).unwrap());
        assert_eq!(row["talent_count"], 1);
        assert_eq!(
            row["talent_tiers"],
            format!("Skill Controller Defensive Armor Quest={tier}")
        );
    }
    g.q(0x21078, LOCAL + 8);
    assert!(loadout::talents(&g, LOCAL, BODY).is_none());
}

#[test]
fn all_hero_templates_match_the_catalog() {
    let names: std::collections::BTreeMap<String, String> =
        serde_json::from_str(include_str!("../../../data/heroes.json")).unwrap();
    let mut keys = std::collections::BTreeSet::new();
    for hero in [
        "Aladdin",
        "Beowulf",
        "Carmilla",
        "Geppetto",
        "Juliet",
        "Kintaro",
        "Melusine",
        "Merlin",
        "Piper",
        "Red",
        "Romeo",
        "Snow_Queen",
        "SunWukong",
    ] {
        keys.insert(name(&format!("Hero_{hero}_Update6")).unwrap());
    }
    assert_eq!(keys, names.values().map(String::as_str).collect());
}

#[test]
fn scene_values_require_matching_chapter_type_and_stable_table() {
    let mut g = scene_fixture();

    let scene = scene::Scene::find(&g, 0x20000).unwrap();
    let mut row = crate::coach::Row::new();
    assert!(scene.read(&g, &mut row));
    assert_eq!(row["play_ms"], 1250);
    assert_eq!(row["last_map_hourglass_time_ratio"], 0.25);
    assert_eq!(row["current_hourglass_time"], 1080.);
    assert_eq!(row["is_in_safe_zone"], 1);
    assert!(!row.contains_key("current_hourglass_time_ratio"));
    assert_eq!(row["dream_shard_costs_modifier"], 1);
    assert_eq!(row["run_modifiers"], "DashLowCooldown");
    row.insert("chapter".into(), 0.into());
    assert!(!scene.read(&g, &mut row));
    g.q(0x23040, 7);
    assert!(!scene.read(&g, &mut crate::coach::Row::new()));
    g.q(0x23040, 4);
    g.q(0x22000, 0x23500);
    assert!(!scene.read(&g, &mut crate::coach::Row::new()));
    g.q(0x22000, 0x23000);
    g.q(0x200a0, 0x26000);
    assert!(!scene.read(&g, &mut crate::coach::Row::new()));
}
#[test]
fn native_damage_never_adds_prior_score_twice() {
    let row = json!({"bridge_provider":"native","grant_history":"resumed","checkpoint_damage":{"total":100,"attack":100},"dealt_power":20,"dealt_attack":100,"damage":120});
    let totals = crate::combat::damage_totals(row.as_object().unwrap());
    assert_eq!(totals.combined, 120.);
    assert!(totals.saved.is_none());
}

const MENU: u64 = 0x20000;
impl Fixture {
    fn member(&mut self, c: u64, class: u64, e: u64) {
        self.q(c, self.base() + class);
        self.q(c + 8, e);
        self.q(e, self.base() + ENTITY);
        self.q(e + 0x190, e + 0x200);
        self.q(e + 0x198, 1);
        self.q(e + 0x200, c);
    }
    fn offer_item(&mut self, p: u64, id: &str) {
        self.member(p, 0xf0c638, p + 0x300);
        self.q(p + 0x328, p + 0x600);
        self.q(p + 0x608, p + 0x700);
        self.put(p + 0x700, format!("{id}.entity.ot\0").as_bytes());
    }
}
fn selection(g: &Fixture, menus: &mut menus::Menus, flags: [u8; 3]) -> crate::coach::Row {
    let mut row = json!({"hero_name":"Pied Piper","hero_count":1,"game_session_size":1,"level":2,"talent_count":1,"held_talents":"Skill Controller Attack Move Speed","rerolls":2,"skill_menu":flags[0],"item_menu":flags[1],"shop":flags[2]});
    menus.observe(g, LOCAL, row.as_object_mut().unwrap());
    row.as_object().unwrap().clone()
}

#[test]
fn native_level_up_requires_the_live_owned_hand() {
    let mut g = Fixture::new();
    g.member(MENU, 0xf24af0, 0x20800);
    g.q(LOCAL + 0x1008, MENU);
    g.q(MENU + 0x148, LOCAL);
    g.q(MENU + 0x88, 3);
    g.q(LOCAL + 0x1380, 0x21000);
    g.q(LOCAL + 0x1388, 3);
    for (i, key) in (0..).zip([
        "Basic Primary Long Shots",
        "Primary Evasion",
        "Primary Wide Spread",
    ]) {
        let c = 0x22000 + i * 0x500;
        g.q(0x21000 + i * 8, c);
        g.q(c + 8, BODY);
        g.q(c + 0x78, LOCAL);
        g.q(c + 0x68, c + 0x100);
        g.q(c + 0x100, i);
        g.q(c + 0x10, c + 0x200);
        g.q(c + 0x2e8, c + 0x300);
        g.put(c + 0x300, format!("Skill Controller {key}\0").as_bytes());
    }
    {
        let mut menus = menus::Menus::default();
        let mut coop = |game: &Fixture, skill, item, shop| {
            let mut r = json!({"hero_name":"Pied Piper","hero_count":2,"game_session_size":2,
                "level":2,"talent_count":1,"held_talents":"Skill Controller Attack Move Speed",
                "skill_menu":skill,"item_menu":item,"shop":shop,"paused":1});
            menus.observe(game, LOCAL, r.as_object_mut().unwrap());
            r
        };
        assert!(coop(&g, 1, 0, 0).get("offer_count").is_none());
        let confirmed = coop(&g, 1, 0, 0);
        assert_eq!(confirmed["offer_count"], 3);
        assert!(crate::coach::recommend(confirmed.as_object().unwrap()).is_some());
        g.q(MENU + 0x148, BODY);
        for _ in 0..2 {
            assert!(coop(&g, 1, 0, 0).get("offer_count").is_none());
        }
        g.q(MENU + 0x148, LOCAL);
        for (skill, item, shop) in [(0, 1, 0), (0, 0, 1), (0, 0, 0)] {
            assert!(
                coop(&g, skill, item, shop)
                    .get("selection_screen")
                    .is_none()
            );
        }
    }
    let mut menus = menus::Menus::default();
    let mut hand = |g: &Fixture| selection(g, &mut menus, [1, 0, 0]);
    assert!(!hand(&g).contains_key("offer_count"));
    let r = hand(&g);
    assert_eq!(r["offer_count"], 3);
    assert_eq!(r["offer_tier_3"], 2);
    assert!(crate::coach::recommend(&r).is_some());
    g.q(0x22078, LOCAL + 8);
    assert!(!hand(&g).contains_key("offer_count"));
    g.q(0x22078, LOCAL);
    assert!(!hand(&g).contains_key("offer_count"));
    g.q(MENU + 0x148, BODY);
    assert!(!hand(&g).contains_key("offer_count"));
}

fn reward_menu(count: u64) -> Fixture {
    let mut g = Fixture::new();
    g.member(MENU, 0xf24af0, 0x20800);
    g.q(MENU + 0x148, 0x21000);
    g.q(MENU + 0x158, g.base() + 0x2f0ec0);
    g.q(MENU + 0x88, count);
    g.q(0x21000, g.base() + 0xf1c890);
    g.q(0x21270, MENU);
    g.q(0x21230, 0x22000);
    g.q(0x21238, count);
    g
}

#[test]
fn native_grimoire_reaches_hud_while_paused() {
    let mut g = reward_menu(3);
    for (i, key) in (0..).zip(["Armor", "Crit_Damage", "Damage"]) {
        let p = 0x23000 + i * 0x1000;
        g.q(0x22000 + i * 8, p);
        g.offer_item(p, &format!("Power_Up_Grimoire_{key}_Medium"));
    }
    let mut menus = menus::Menus::default();
    let mut sample = || {
        let mut row = json!({"hero_name":"Pied Piper","level":5,"hero_count":1,"game_session_size":1,"skill_menu":0,"item_menu":1,"shop":0,"paused":1,"armor":16,"attack_power":0.15,"crit_chance":0.04,"crit_damage":0.0});
        menus.observe(&g, LOCAL, row.as_object_mut().unwrap());
        crate::hud::advice(&crate::Snapshot::Fresh(row.as_object().unwrap().clone()))
    };
    assert!(sample().is_none());
    let (title, detail) = sample().expect("confirmed Grimoire cards should reach the HUD");
    assert!(format!("{title} {detail}").contains("Chapter"));
    bind_client(&mut g);
    let mut menus = menus::Menus::default();
    g.q(0x21238, 0);
    assert!(!party_menu(&g, &mut menus, 2, [0, 1, 0]).contains_key("stock_probe"));
    g.q(0x21238, 3);
    assert_eq!(
        party_menu(&g, &mut menus, 2, [0, 1, 0])["menu_wait"],
        "confirming"
    );
    let row = party_menu(&g, &mut menus, 2, [0, 1, 0]);
    assert!(crate::hud::advice(&crate::Snapshot::Fresh(row)).is_some());
}

#[test]
fn native_chest_invalidates_on_free_reroll_and_close() {
    let mut g = reward_menu(2);
    g.q(0x22000, 0x23000);
    g.q(0x22008, 0x24000);
    g.offer_item(0x23000, "Reduce_All_DS_Price");
    g.offer_item(0x24000, "Dash_Gain_Charge");
    g.offer_item(0x25000, "Reduce_Dash_CD");
    let mut menus = menus::Menus::default();
    let mut hand = |g: &Fixture, flag| selection(g, &mut menus, [0, flag, 0]);
    assert!(!hand(&g, 1).contains_key("stock_probe"));
    let r = hand(&g, 1);
    assert_eq!(crate::item_coach::verified_ids(&r).unwrap().len(), 2);
    g.q(0x22000, 0x25000);
    assert!(!hand(&g, 1).contains_key("stock_probe"));
    let replacement = hand(&g, 1);
    assert_eq!(
        replacement["stock_probe"],
        "Reduce_Dash_CD|Dash_Gain_Charge"
    );
    assert_eq!(replacement["roll_index"], 2);
    assert_eq!(replacement["roll_stars_before"], 2);
    assert_eq!(replacement["roll_stars_after"], 2);
    hand(&g, 0);
    assert!(!hand(&g, 1).contains_key("stock_probe"));
    assert_ne!(hand(&g, 1)["selection_serial"], r["selection_serial"]);
    assert_eq!(hand(&g, 1)["roll_index"], 1);
    g.q(0x21270, MENU + 8);
    assert!(!hand(&g, 1).contains_key("stock_probe"));
}

#[test]
fn native_sandman_uses_only_bound_viewers_and_agreeing_sold_flags() {
    let mut g = Fixture::new();
    g.0.resize(0x50000, 0);
    g.member(MENU, 0xf34000, 0x20800);
    for (i, id) in (0..).zip([
        "Power_Up_Sandman_Minor_Reroll",
        "Power_Up_Sandman_Minor_Heal",
        "Power_Up_Sandman_Medium_Duplicate_Rare_Object",
        "Reduce_All_DS_Price",
        "Power_Up_Sandman_Major_Duplicate_Epic_Object",
        "Dash_Gain_Charge",
        "Reduce_Dash_CD",
    ]) {
        let d = 0x22000 + i * 0x2000;
        let item = d + 0x400;
        g.offer_item(item, id);
        g.q(MENU + 0x138 + 8 * i, d);
        g.q(d, g.base() + 0xf1c890);
        for off in [0x230, 0x250] {
            g.q(d + off, d + 0x300);
            g.q(d + off + 8, 1);
        }
        g.q(d + 0x300, item);
        if i < 6 {
            let v = d + 0x1000;
            g.q(MENU + 0x180 + i * 0x20, v);
            g.q(v, g.base() + 0xf27358);
            g.q(v + 0xf0, item);
        }
    }
    let mut menus = menus::Menus::default();
    let mut shop = |g: &Fixture| selection(g, &mut menus, [0, 0, 1]);
    assert!(!shop(&g).contains_key("shop_slots"));
    let row = shop(&g);
    let slots = row["shop_slots"].as_str().unwrap();
    assert!(!slots.contains("Reduce_Dash_CD"));
    let mut priced = row.clone();
    priced.extend(json!({"shards":568,"inventory_status":"reconciled","item_stacks":{"Reduce_All_DS_Price":2},"hero_name":"Pied Piper","hp":90,"max_hp":100,"chapter":1,"dream_shard_costs_modifier":1,"reduce_all_dream_shard_prices":0.81,"reduce_sandman_dream_shard_prices":1}).as_object().unwrap().clone());
    assert!(crate::items::sandman(&priced).is_some());
    bind_client(&mut g);
    let mut team = menus::Menus::default();
    let mut coop = |g: &Fixture| party_menu(g, &mut team, 2, [0, 0, 1]);
    assert!(!coop(&g).contains_key("shop_slots"));
    let mut local = coop(&g);
    assert_eq!(local["shop_slots"], slots);
    for k in [
        "shards",
        "chapter",
        "item_stacks",
        "dream_shard_costs_modifier",
        "reduce_all_dream_shard_prices",
        "reduce_sandman_dream_shard_prices",
    ] {
        local.insert(k.into(), priced[k].clone());
    }
    assert!(crate::items::sandman(&local).is_some());
    for k in [
        "local_menu",
        "local_confirmed",
        "game_build",
        "bridge_provider",
    ] {
        let mut stale = local.clone();
        stale.remove(k);
        assert!(crate::items::sandman(&stale).is_none());
    }
    g.put(MENU + 0x170, &[1]);
    assert!(!coop(&g).contains_key("shop_slots"));
    assert!(!shop(&g).contains_key("shop_slots"));
    g.put(0x235e1, &[1]);
    assert!(!shop(&g).contains_key("shop_slots"));
    assert!(
        shop(&g)["shop_slots"]
            .as_str()
            .unwrap()
            .starts_with("Power_Up_Sandman_Minor_Reroll=1|")
    );
}

#[test]
fn native_camp_requires_a_live_dialogue_and_known_scenario() {
    let mut g = Fixture::new();
    let mut menus = menus::Menus::default();
    let mut observe = |g: &Fixture, paused, party| {
        let mut row = json!({"hero_count":party,"game_session_size":party,"skill_menu":0,"item_menu":0,"shop":0,"paused":paused});
        menus.observe(g, LOCAL, row.as_object_mut().unwrap());
        row.as_object().unwrap().clone()
    };
    assert!(!observe(&g, 1, 1).contains_key("selection_screen"));
    observe(&g, 0, 1);
    add_refugee(&mut g);
    let first = observe(&g, 1, 1);
    assert!(!first.contains_key("selection_screen"));
    assert_eq!(first["recording_dialogue_probe"], "confirm");
    let row = observe(&g, 1, 1);
    assert!(!row.contains_key("recording_dialogue_probe"));
    assert_eq!(row["selection_context"], "Refugee_Scenario_Old_Man_4");
    let crate::screens::Screen::Hint(advice) = crate::screens::classify(&row) else {
        panic!("missing camp hint")
    };
    assert!(advice.detail.contains("Duplicate"));
    g.q(MENU + 0x88, 1);
    g.put(
        0x25000,
        b"Refugee_Scenario_Corpse_Reward_Rand_Reroll_Lose_Health.entity.ot\0",
    );
    assert!(!observe(&g, 1, 1).contains_key("selection_screen"));
    let mut row = observe(&g, 1, 1);
    let crate::screens::Screen::Hint(advice) = crate::screens::classify(&row) else {
        panic!("missing corpse hint")
    };
    assert_eq!(advice.title, "Corpse · Star of Fate");
    assert!(advice.detail.contains("health"));
    row.insert("revives".into(), 0.into());
    assert!(
        matches!(crate::screens::classify(&row), crate::screens::Screen::Hint(a) if a.detail.contains("Skip"))
    );
    g.put(
        0x25000,
        b"Refugee_Scenario_Corpse_Reward_Rand_Unknown_Lose_Health.entity.ot\0",
    );
    assert!(!observe(&g, 1, 1).contains_key("unrecognized_scenario"));
    let unknown = observe(&g, 1, 1);
    assert!(
        !unknown.contains_key("selection_screen") && !unknown.contains_key("selection_context")
    );
    assert_eq!(
        unknown["unrecognized_scenario"],
        "Refugee_Scenario_Corpse_Reward_Rand_Unknown_Lose_Health"
    );
    g.put(
        0x25000,
        b"Refugee_Scenario_Corpse_Reward_Rand_Armor_Vulnerable.entity.ot\0",
    );
    observe(&g, 1, 1);
    assert!(
        matches!(crate::screens::classify(&observe(&g, 1, 1)), crate::screens::Screen::Hint(a) if a.detail.contains("Vulnerable"))
    );
    g.q(MENU + 0x158, 0);
    assert!(!observe(&g, 1, 1).contains_key("selection_screen"));
    g.q(MENU + 0x158, g.base() + 0x2f11b0);
    assert!(!observe(&g, 1, 2).contains_key("selection_screen"));
    assert!(!observe(&g, 0, 1).contains_key("selection_screen"));
}

#[test]
fn only_owned_displayed_melodies_count() {
    let mut g = Fixture::new();
    let base = LOCAL + 0x13c0;
    for (p, n) in [
        (base, 0x21000),
        (base + 8, 1 + (8 << 32)),
        (base + 16, 0x21100),
        (base + 24, 2 + (8 << 32)),
        (0x21000, 0x21200),
        (0x21200, g.base() + 0xf2ff68),
        (0x21268, 0x21500),
        (0x21100, 0x21500),
        (0x21108, 0x21600),
        (0x21500, g.base() + 0xed8f10),
        (0x21508, 0x21a00),
        (0x21568, 2),
        (0x21570, LOCAL),
        (0x21a00, g.base() + ENTITY),
        (0x21a28, 0x21b00),
        (0x21b08, 0x21c00),
    ] {
        g.q(p, n);
    }
    for &(_, name, id) in crate::melodies::RESOURCES {
        g.put(0x21c00, format!("{name}\0").as_bytes());
        assert_eq!(loadout::melodies(&g, LOCAL).as_deref(), Some(id));
        assert!(crate::melodies::Melody::parse(id).is_some());
        // A second displayed slot is still loading and has no linked effect.
        g.q(base + 8, 2 + (8 << 32));
        g.q(base + 24, 1 + (8 << 32));
        assert_eq!(loadout::melodies(&g, LOCAL).as_deref(), Some(id));
        g.q(base + 8, 1 + (8 << 32));
        g.q(base + 24, 2 + (8 << 32));
    }
    for (p, n) in [
        (0x21570, BODY),
        (0x21568, 1),
        (base + 8, 4),
        (0x21100, 0),
        (0x21268, 0),
    ] {
        let old = g.bytes::<8>(p).unwrap();
        g.q(p, n);
        assert!(loadout::melodies(&g, LOCAL).is_none());
        g.put(p, &old);
    }
}

#[test]
fn notes_are_local_and_never_award_an_effect() {
    let mut g = Fixture::new();
    for (p, n) in [
        (LOCAL + 0x13d0, 0x21100),
        (LOCAL + 0x13d8, 1 + (8 << 32)),
        (0x21100, 0x21500),
        (0x21500, g.base() + 0xed8f10),
        (0x21508, 0x21a00),
        (0x21568, 1),
        (0x21570, LOCAL),
        (0x21a00, g.base() + ENTITY),
        (0x21a28, 0x21b00),
        (0x21b08, 0x21c00),
        (0x21668, 0x22000),
        (0x22320, 6),
        (LOCAL + 0x1dc0, 0x23000),
        (0x23048, 0x24000),
        (0x23050, 1 + (4 << 32)),
        (0x24008, 0xc978d974 + (2 << 32)),
    ] {
        g.q(p, n);
    }
    g.put(0x21c00, b"Reveal_Map\0");
    assert_eq!(
        loadout::progress(&g, LOCAL),
        Some(("Long_John_Silver_Melody", 2, 6))
    );
    g.q(0x24008, 0xc978d974 + (6 << 32));
    assert!(loadout::melodies(&g, LOCAL).is_none());
    for (p, n) in [
        (0x21570, BODY),
        (0x21568, 2),
        (0x24008, 0xc978d974 + (7 << 32)),
        (0x22320, 0),
        (0x23050, 129),
        (0x24008, 0),
    ] {
        let old = g.bytes::<8>(p).unwrap();
        g.q(p, n);
        assert!(loadout::progress(&g, LOCAL).is_none());
        g.put(p, &old);
    }
}

struct CountReads {
    image: Fixture,
    calls: std::cell::Cell<usize>,
    replace: Option<u64>,
    seen: std::cell::Cell<bool>,
}

impl Image for CountReads {
    fn base(&self) -> u64 {
        self.image.base()
    }
    fn regions(&self) -> Vec<Region> {
        self.image.regions()
    }
    fn copy(&self, address: u64, buffer: &mut [u8]) -> bool {
        self.calls.set(self.calls.get() + 1);
        if self.replace == Some(address) && self.seen.replace(true) {
            buffer.copy_from_slice(&0x27000u64.to_le_bytes());
            return true;
        }
        self.image.copy(address, buffer)
    }
}
#[test]
fn sample_read_budget() {
    let g = CountReads {
        image: Fixture::new(),
        calls: Default::default(),
        replace: None,
        seen: Default::default(),
    };
    sample(&g, LOCAL, GROUP).unwrap();
    assert!(g.calls.get() <= 40);
    for offset in [0x1dc0, 0x1df0] {
        let changed = CountReads {
            replace: Some(LOCAL + offset),
            image: Fixture::new(),
            calls: Default::default(),
            seen: Default::default(),
        };
        assert!(sample(&changed, LOCAL, GROUP).is_none());
    }
}

#[test]
fn primed_reward_rechecks_owner_and_waits_for_confirmation() {
    let mut g = reward_menu(1);
    g.q(0x22000, 0x23000);
    g.offer_item(0x23000, "Armor_Per_Object");
    let mut menus = menus::Menus::default();
    menus.prime(&g, MENU);
    assert!(!selection(&g, &mut menus, [0, 0, 0]).contains_key("stock_probe"));
    let first = selection(&g, &mut menus, [0, 1, 0]);
    assert_eq!(first["menu_wait"], "confirming");
    assert!(!first.contains_key("menu_discovery_ms"));
    let hand = selection(&g, &mut menus, [0, 1, 0]);
    assert_eq!(hand["stock_probe"], "Armor_Per_Object");
    assert!(hand["menu_discovery_ms"].is_u64());
    assert_eq!(
        selection(&g, &mut menus, [0, 1, 0])["menu_discovery_ms"],
        hand["menu_discovery_ms"]
    );
    selection(&g, &mut menus, [0, 0, 0]);
    g.q(MENU + 8, 0);
    for _ in 0..2 {
        assert!(!selection(&g, &mut menus, [0, 1, 0]).contains_key("stock_probe"));
    }
}

#[test]
fn reward_location_survives_closing_but_stock_is_read_again() {
    let mut g = reward_menu(1);
    g.q(0x22000, 0x23000);
    g.offer_item(0x23000, "Armor_Per_Object");
    let mut reader = Reader {
        scene: scene::Scene::find(&scene_fixture(), 0x20000),
        local: Some(LOCAL),
        group: Some(GROUP),
        ..Default::default()
    };
    assert!(reader.scene.is_some());
    reader.prepare(&g);
    assert!(reader.loading_bytes > 0);
    let mut menus = reader.menus;
    struct Cached(Fixture);
    impl Image for Cached {
        fn base(&self) -> u64 {
            self.0.base()
        }
        fn copy(&self, address: u64, dst: &mut [u8]) -> bool {
            self.0.copy(address, dst)
        }
        fn regions(&self) -> Vec<Region> {
            panic!("should reuse the verified address")
        }
    }
    let mut g = Cached(g);
    let mut row =
        json!({"hero_count":1,"game_session_size":1,"skill_menu":0,"item_menu":1,"shop":0});
    for _ in 0..2 {
        menus.observe(&g, LOCAL, row.as_object_mut().unwrap());
    }
    assert_eq!(row["stock_probe"], "Armor_Per_Object");
    let mut closed =
        json!({"hero_count":1,"game_session_size":1,"skill_menu":0,"item_menu":0,"shop":0});
    menus.observe(&g, LOCAL, closed.as_object_mut().unwrap());
    g.0.offer_item(0x23000, "Reduce_Dash_CD");
    let mut row =
        json!({"hero_count":1,"game_session_size":1,"skill_menu":0,"item_menu":1,"shop":0});
    menus.observe(&g, LOCAL, row.as_object_mut().unwrap());
    assert_eq!(row["menu_wait"], "confirming");
    menus.observe(&g, LOCAL, row.as_object_mut().unwrap());
    assert_eq!(row["stock_probe"], "Reduce_Dash_CD");
}

fn scene_fixture() -> Fixture {
    let mut g = Fixture::new();
    g.q(0x20000, g.base() + scene::CLASS);
    g.q(0x20098, 0x21000);
    g.q(0x200a0, 0x22000);
    g.q(0x200b0, 31);
    g.q(0x25000, g.base() + 0xf128d0);
    for (i, key, n) in [
        (0, 0x181d17fd, 1.),
        (1, 0x189e4b06, 1.25),
        (2, 0x2bc7662e, 1.),
        (3, 0x187310ec, 1.),
        (4, 0x25c606ac, 0.25),
        (5, 0x1e533557, 1080.),
        (6, 0x1e5c3007, 1.1),
        (7, 0x18ab57ca, 1.),
        (8, 0x1e408ac5, 0.),
        (9, 0x162b18c8, 0.),
        (10, 0x1b4aab3e, 0.),
        (11, 0xd53e08e5, 0.),
    ] {
        let entry = 0x23000 + i * 256;
        g.q(0x22000 + i * 8, entry);
        g.q(entry, key);
        g.q(entry + 8, 0x25000);
        g.q(entry + 0x40, 4);
        g.f(entry + 0x48, n);
    }

    g
}

#[test]
fn watch_only_reads_validated_menu_flags_and_detects_both_edges() {
    let mut g = CountReads {
        image: scene_fixture(),
        calls: Default::default(),
        replace: None,
        seen: Default::default(),
    };
    let mut reader = Reader {
        scene: scene::Scene::find(&g, 0x20000),
        ..Default::default()
    };
    reader.enrich(&g, &mut crate::coach::Row::new());
    g.calls.set(0);
    assert!(!reader.menu_changed(&g));
    assert!(g.calls.get() <= 14);
    for n in 8..12 {
        let field = 0x23048 + n * 256;
        g.image.f(field, 1.);
        assert!(reader.menu_changed(&g));
        reader.enrich(&g, &mut crate::coach::Row::new());
        assert!(!reader.menu_changed(&g));
        g.image.f(field, 0.);
        assert!(reader.menu_changed(&g));
        reader.enrich(&g, &mut crate::coach::Row::new());
        g.image.f(field, 2.);
        assert!(!reader.menu_changed(&g));
        g.image.f(field, 0.);
    }
    g.image.f(0x23848, 1.);
    g.image.q(0x22040, 0);
    assert!(!reader.menu_changed(&g));
}

fn add_refugee(g: &mut Fixture) {
    g.member(MENU, 0xf24af0, 0x20800);
    g.q(MENU + 0x148, 0x21000);
    g.q(MENU + 0x88, 2);
    g.q(MENU + 0x158, g.base() + 0x2f11b0);
    g.q(0x21000, g.base() + 0xf1e4b0);
    g.q(0x210f8, MENU);
    g.q(0x21080, 0x22000);
    g.member(0x22000, 0xf0e918, 0x23000);
    g.q(0x23028, 0x24000);
    g.q(0x24008, 0x25000);
    g.put(0x25000, b"Refugee_Scenario_Old_Man_4.entity.ot\0");
}

#[test]
fn primed_dialogue_needs_no_search_and_clears_on_close() {
    struct NoSearch(Fixture);
    impl Image for NoSearch {
        fn base(&self) -> u64 {
            self.0.base()
        }
        fn copy(&self, address: u64, dst: &mut [u8]) -> bool {
            self.0.copy(address, dst)
        }
        fn regions(&self) -> Vec<Region> {
            panic!("primed dialogue should not rescan")
        }
    }
    let mut g = NoSearch(Fixture::new());
    add_refugee(&mut g.0);
    let mut menus = menus::Menus::default();
    menus.prime(&g, MENU);
    let mut frame = |paused| {
        let mut row = json!({"paused":paused,"hero_count":1,"game_session_size":1,"skill_menu":0,"item_menu":0,"shop":0});
        menus.observe(&g, LOCAL, row.as_object_mut().unwrap());
        row
    };
    for _ in 0..2 {
        assert!(frame(0).get("selection_context").is_none());
        let pending = frame(1);
        assert!(pending.get("selection_context").is_none());
        assert_eq!(pending["recording_dialogue_probe"], "confirm");
        assert_eq!(frame(1)["selection_context"], "Refugee_Scenario_Old_Man_4");
    }
}

#[test]
fn menu_probe_validates_indirect_values_and_rejects_bad_types() {
    let mut g = scene_fixture();
    let mut reader = Reader {
        scene: scene::Scene::find(&g, 0x20000),
        ..Default::default()
    };
    reader.enrich(&g, &mut crate::coach::Row::new());
    g.q(0x23840, 0x27001);
    g.q(0x27000, 1);
    for kind in [1, 2] {
        g.q(0x23850, kind);
        assert!(reader.menu_changed(&g));
    }
    g.q(0x23850, 3);
    assert!(!reader.menu_changed(&g));
    g.q(0x23850, 2);
    g.q(0x27000, 2);
    assert!(!reader.menu_changed(&g));
    g.q(0x23850, 0);
    g.f(0x27000, f32::NAN);
    assert!(!reader.menu_changed(&g));
    g.f(0x27000, 1.);
    assert!(reader.menu_changed(&g));
    g.q(0x23808, 0);
    assert!(!reader.menu_changed(&g));
}

#[test]
fn startup_prepares_the_right_chapter_and_rechecks_after_loading() {
    let mut g = scene_fixture();
    for (i, key) in [(12, 0x1599ae4c), (13, 0x186c0ec3)] {
        let entry = 0x23000 + i * 256;
        g.q(0x22000 + i * 8, entry);
        g.q(entry, key);
        g.q(entry + 8, 0x25000);
        g.q(entry + 0x40, 4);
        g.f(entry + 0x48, 1.);
    }
    let mut wrong = Reader::chapter(Some(2));
    wrong.prepare(&g);
    assert!(wrong.scene.is_none());
    let mut reader = Reader::chapter(Some(1));
    reader.prepare(&g);
    assert!(reader.scene.is_some());
    reader.enter(&g);
    assert!(reader.scene.is_some());
    assert_eq!(reader.poll(&g).unwrap().hero_name, Some("Pied Piper"));
    g.f(0x23c48, 0.);
    reader.enter(&g);
    assert!(reader.scene.is_none());
}
fn coop_fixture() -> Fixture {
    let mut g = Fixture::new();
    g.q(LOCAL + 0x1dd0, 0x1d000);
    g.q(0x1d000, g.base() + 0xf21518);
    for (at, value) in [
        (0x20000, g.base() + HERO),
        (0x20008, 0x23000),
        (0x202f8, 0x24000),
        (0x21dd0, 0x1d000),
        (0x23000, g.base() + ENTITY),
        (0x23028, 0x26000),
        (0x24000, g.base() + CHARACTER),
        (0x24008, 0x23000),
        (0x24078, 0x25000),
        (0x25000, g.base() + HIT_POINT),
        (0x25008, 0x23000),
        (0x26008, 0x27000),
    ] {
        g.q(at, value);
    }
    g.put(0x27000, b"Hero_Beowulf_Default\0");
    g.f(0x250e8, 154.354);
    g.f(0x250ec, 336.864);
    g
}

#[test]
fn ally_health_does_not_require_a_score_or_borrow_local_damage() {
    let mut g = coop_fixture();
    let mut tracker = allies::Tracker::default();
    let mut sample = |g: &Fixture| {
        let mut row = json!({"game_session_size":2,"hero_count":2,"damage":30});
        tracker.observe(g, LOCAL, row.as_object_mut().unwrap());
        row
    };
    assert!(sample(&g).get("party_rows").is_none());
    let row = sample(&g);
    let ally = &row["party_rows"][1];
    assert_eq!(ally["hero_name"], "Beowulf");
    assert_eq!(ally["hp"].as_f64().unwrap().round(), 154.);
    assert_eq!(row["damage"], 30);
    assert_eq!(row["ally_meter"], false);
    assert!(ally.get("damage").is_none());
    g.f(0x250e8, 0.);
    assert_eq!(sample(&g)["party_rows"][1]["hp"], 0.);
    g.q(0x25008, BODY);
    assert!(sample(&g).get("party_rows").is_none());
    g.q(0x25008, 0x23000);
    sample(&g);
    assert_ne!(sample(&g)["party_rows"][1]["epoch"], ally["epoch"]);
}

#[test]
fn ally_discovery_rejects_unrelated_or_ambiguous_heroes() {
    for (field, value) in [
        (0x21dc8, 1),
        (0x21dd0, 0x18000),
        (0x24008, BODY),
        (0x25008, BODY),
        (0x1d000, 0),
    ] {
        let mut g = coop_fixture();
        g.q(field, value);
        let mut tracker = allies::Tracker::default();
        for _ in 0..3 {
            let mut row = json!({"game_session_size":2,"hero_count":2});
            tracker.observe(&g, LOCAL, row.as_object_mut().unwrap());
            assert!(row.get("party_rows").is_none());
        }
    }
}

#[test]
fn separate_ally_scores_must_be_distinct_positive_and_consistent() {
    let mut g = coop_fixture();
    let mut tracker = allies::Tracker::default();
    let mut frame = |g: &Fixture| {
        let mut row = json!({"game_session_size":2,"hero_count":2,"damage":30});
        tracker.observe(g, LOCAL, row.as_object_mut().unwrap());
        assert_eq!(
            row["ally_meter"],
            row["party_rows"][1].get("damage").is_some()
        );
        row["party_rows"][1].clone()
    };
    frame(&g);
    g.q(SCORE, g.base() + 0xf07e68);
    g.q(0x21df0, SCORE);
    assert!(frame(&g).get("damage").is_none());
    g.q(0x21df0, 0x28000);
    g.q(0x28000, g.base() + 0xf07e68);
    assert!(frame(&g).get("damage").is_none());
    g.f(0x280a8, 73.);
    assert!(frame(&g).get("damage").is_none());
    g.f(0x280b8, 73.);
    let ally = frame(&g);
    assert_eq!(ally["damage"], 73.);
    assert_eq!(ally["dealt_power"], 73.);
    assert_eq!(ally["dealt_attack"], 0.);
    g.q(0x28000, 0);
    assert!(frame(&g).get("damage").is_none());
}

fn bind_client(g: &mut Fixture) {
    g.0.resize(0x50000, 0);
    const SESSION: u64 = 0x4a000;
    const SCENE: u64 = 0x4b000;
    const UI: u64 = 0x4c000;
    let entity = g.ptr(MENU + 8).unwrap();
    g.q(LOCAL + 0x1dd0, SESSION);
    g.q(SESSION, g.base() + allies::SESSION);
    g.q(SESSION + 0x10, SCENE);
    g.q(SCENE, g.base() + 0xf009c8);
    g.q(SCENE + 0x230, SESSION);
    g.q(BODY + 0x30, SCENE);
    g.q(entity + 0x30, SCENE);
    g.q(entity + 0x198, 2);
    g.q(entity + 0x208, UI);
    g.q(MENU + 0x100, UI);
    g.q(UI, g.base() + 0xed7c98);
    g.q(UI + 8, entity);
    g.q(UI + 0x78, entity);
    g.q(UI + 0x88, 0x4d000);
    g.q(0x4d000, g.base() + 0xf54958);
    g.q(SCENE + 0x240, 0x4e000);
    g.q(0x4e000, g.base() + 0xf04ea0);
    g.q(0x4e010, SCENE);
    g.q(0x4e028, g.base() + 0xf44938);
    g.q(0x4e028 + 0x290, 0x4f000);
    g.q(0x4f000, g.base() + 0xf52ca8);
    g.q(0x4d290, 0x4f000);
    g.q(0x4d298, 0x4e800);
    g.q(0x4e800, g.base() + 0xf53720);
    g.q(0x4ea90, 0x4f000);
    g.q(0x4eab0, 0x4d000);
}

fn party_menu(
    g: &Fixture,
    menus: &mut menus::Menus,
    count: u8,
    flags: [u8; 3],
) -> crate::coach::Row {
    let mut row = json!({"hero_name":"Scarlet","level":3,"hp":70,"max_hp":133,
        "hero_count":count,"game_session_size":count,"local_confirmed":true,
        "bridge_provider":"native","game_build":"verified","inventory_status":"reconciled",
        "item_stacks":{},"held_talents":"Skill Controller Defensive Human Quest",
        "rerolls":5,"skill_menu":flags[0],"item_menu":flags[1],"shop":flags[2],"paused":0});
    menus.observe(g, LOCAL, row.as_object_mut().unwrap());
    row.as_object().unwrap().clone()
}

#[test]
fn coop_requires_a_current_client_window_and_two_matching_hands() {
    let mut g = reward_menu(2);
    g.q(0x22000, 0x23000);
    g.q(0x22008, 0x24000);
    g.offer_item(0x23000, "Reduce_All_DS_Price");
    g.offer_item(0x24000, "Dash_Gain_Charge");
    g.offer_item(0x25000, "Reduce_Dash_CD");
    bind_client(&mut g);
    for count in 2..=4 {
        let mut menus = menus::Menus::default();
        let mut hand = |g: &Fixture| party_menu(g, &mut menus, count, [0, 1, 0]);
        g.q(0x22000, 0x23000);
        assert!(!hand(&g).contains_key("stock_probe"));
        let row = hand(&g);
        assert!(crate::party::local_menu(&row));
        assert_eq!(row["stock_probe"], "Reduce_All_DS_Price|Dash_Gain_Charge");
        assert!(crate::hud::advice(&crate::Snapshot::Fresh(row)).is_some());
        g.q(0x22000, 0x25000);
        assert!(!hand(&g).contains_key("stock_probe"));
        assert_eq!(hand(&g)["roll_index"], 2);
        for at in [
            0x20830,
            0x4a010,
            0x4b230,
            0x4c078,
            0x4c088,
            0x4d290,
            0x4d298,
            0x4eab0,
            LOCAL + 0x1dc8,
            0x21270,
        ] {
            let prev = g.bytes::<8>(at).unwrap();
            g.q(at, 0);
            for _ in 0..2 {
                assert!(!hand(&g).contains_key("stock_probe"));
            }
            g.put(at, &prev);
            assert!(!hand(&g).contains_key("stock_probe"));
            assert!(hand(&g).contains_key("stock_probe"));
        }
    }
}

#[test]
fn coop_dialogue_needs_the_local_window_even_without_a_pause() {
    let mut g = Fixture::new();
    add_refugee(&mut g);
    bind_client(&mut g);
    let mut menus = menus::Menus::default();
    let mut read = |g: &Fixture, flag| party_menu(g, &mut menus, 2, [0, flag, 0]);
    for _ in 0..2 {
        let row = read(&g, 0);
        assert!(!row.contains_key("recording_dialogue_probe"));
        assert!(!row.contains_key("selection_context"));
    }
    g.q(0x4e028 + 0x348, 14);
    g.q(0x4e028 + 0x340, 0x48000);
    g.q(0x48000 + 5 * 8, 0x4e800);
    g.q(0x4ea80, 0x48200);
    g.put(0x48200, b"InGame menus\0");
    g.q(0x4d280, 0x48400);
    g.put(0x48400, b"Main_Frame\0");
    g.q(0x4d288, 10);
    for flag in [0, 1] {
        assert!(!read(&g, flag).contains_key("selection_context"));
        let row = read(&g, flag);
        assert!(crate::party::local_menu(&row));
        assert_eq!(
            crate::screens::context(&row),
            Some("Refugee_Scenario_Old_Man_4")
        );
        let (_, detail) = crate::hud::advice(&crate::Snapshot::Fresh(row)).unwrap();
        assert!(detail.contains("Duplicate"));
    }
    g.put(
        0x25000,
        b"Refugee_Scenario_Corpse_Reward_Rand_Reroll_Lose_Health.entity.ot\0",
    );
    read(&g, 0);
    let mut row = read(&g, 0);
    assert_eq!(
        crate::hud::advice(&crate::Snapshot::Fresh(row.clone()))
            .unwrap()
            .0,
        "Corpse · Star of Fate"
    );
    row.remove("local_menu");
    assert_eq!(crate::screens::context(&row), None);
    assert!(!menus.changed(&g));
    g.q(0x4eab0, 0);
    assert!(menus.changed(&g));
    assert!(!party_menu(&g, &mut menus, 2, [0, 0, 0]).contains_key("selection_context"));
    assert!(!menus.changed(&g));
    g.q(0x4eab0, 0x4d000);
    assert!(menus.changed(&g));
}

#[test]
fn coop_visible_rewards_include_single_consumables_and_three_card_chests() {
    for ids in [
        &["Defensive_Gain_Charge", "Damage_Attack", "Dash_Gain_Charge"][..],
        &["Power_Up_Vitality"],
        &["Power_Up_Heal", "Power_Up_Damage", "Power_Up_Armor"],
        &["Power_Up_Heal"],
    ] {
        let mut g = reward_menu(ids.len() as u64);
        bind_client(&mut g);
        for (i, id) in (0..).zip(ids) {
            let item = 0x23000 + i * 0x1000;
            g.q(0x22000 + i * 8, item);
            g.offer_item(item, id);
        }
        let mut menus = menus::Menus::default();
        party_menu(&g, &mut menus, 2, [0, 1, 0]);
        let mut row = party_menu(&g, &mut menus, 2, [0, 1, 0]);
        assert_eq!(row["stock_probe"], ids.join("|"));
        let advice = crate::item_coach::recommend(&row).unwrap();
        assert!(crate::hud::advice(&crate::Snapshot::Fresh(row.clone())).is_some());
        if ids.len() == 1 {
            assert!(advice.title.starts_with("Take"));
            if ids[0] == "Power_Up_Heal" {
                row.insert("hp".into(), 133.into());
                let full = crate::item_coach::recommend(&row).unwrap();
                assert_eq!(full.detail, "Already at full health");
                assert!(!full.title.starts_with("Take"));
            }
        }
    }
}

#[test]
fn departed_peer_invalidates_health_but_preserves_the_local_reward_window() {
    let mut g = reward_menu(2);
    g.q(0x22000, 0x23000);
    g.q(0x22008, 0x24000);
    g.offer_item(0x23000, "Reduce_All_DS_Price");
    g.offer_item(0x24000, "Dash_Gain_Charge");
    bind_client(&mut g);
    let mut tracker = allies::Tracker::default();
    let mut menus = menus::Menus::default();
    let mut sample = |g: &Fixture, heroes| {
        let mut row = json!({"game_session_size":2,"hero_count":heroes,"game_build":"verified",
            "bridge_provider":"native","hero_name":"Scarlet","item_menu":1,"skill_menu":0,"shop":0,
            "paused":0,"hp":70,"max_hp":133,"level":3,"rerolls":2,"deathdoor_hero_count":1});
        let r = row.as_object_mut().unwrap();
        tracker.observe(g, LOCAL, r);
        menus.observe(g, LOCAL, r);
        r.clone()
    };
    assert!(!crate::party::menu_owner(&sample(&g, 1)));
    assert!(crate::party::confirmed_local(&sample(&g, 2)));
    let row = sample(&g, 1);
    assert!(crate::party::local_menu(&row));
    assert!(!crate::party::confirmed_local(&row));
    assert_eq!(crate::party::down(&row), None);
    assert!(crate::hud::advice(&crate::Snapshot::Fresh(row)).is_some());
    g.q(LOCAL + 0x1dd0, 0);
    assert!(!crate::party::menu_owner(&sample(&g, 1)));
}

#[test]
fn returning_peer_starts_a_new_health_epoch() {
    let g = coop_fixture();
    let mut tracker = allies::Tracker::default();
    let mut sample = |count| {
        let mut row = json!({"game_session_size":2,"hero_count":count,"game_build":"verified","bridge_provider":"native"});
        tracker.observe(&g, LOCAL, row.as_object_mut().unwrap());
        row
    };
    sample(2);
    let first = sample(2);
    assert!(first["party_rows"][1]["epoch"].is_number());
    assert!(sample(1).get("party_rows").is_none());
    assert!(sample(2).get("party_rows").is_none());
    let last = sample(2);
    assert!(last["party_rows"][1]["epoch"].is_number());
    assert_ne!(
        first["party_rows"][1]["epoch"],
        last["party_rows"][1]["epoch"]
    );
}
