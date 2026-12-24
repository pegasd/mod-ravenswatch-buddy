//! Ravenswatch 1.06.02.03.27532 only. Layouts are relative to the verified image.
//! Validate entity membership, local ownership and health before accepting a frame.
mod allies;
mod loadout;
mod menus;
mod scene;
mod stats;
use serde::Serialize;
use std::ops::Range;

pub(super) type Region = Range<u64>;
const HERO: u64 = 0xf37518;
const ENTITY: u64 = 0xf76108;
const CHARACTER: u64 = 0xf3a450;
const HIT_POINT: u64 = 0xf29fa8;
const LEVEL: u64 = 0xf24888;
const REPORT: u64 = 0x143dd28;

fn valid(p: u64) -> bool {
    (0x10000..0x7fff_ffff_0000).contains(&p) && p.is_multiple_of(8)
}
pub(super) trait Image {
    fn base(&self) -> u64;
    fn copy(&self, address: u64, buffer: &mut [u8]) -> bool;
    fn regions(&self) -> Vec<Region>;
    fn bytes<const N: usize>(&self, address: u64) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        self.copy(address, &mut bytes).then_some(bytes)
    }
    fn word(&self, p: u64) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(p)?))
    }
    fn float(&self, p: u64) -> Option<f32> {
        let value = f32::from_le_bytes(self.bytes(p)?);
        value.is_finite().then_some(value)
    }
    fn ptr(&self, p: u64) -> Option<u64> {
        let value = u64::from_le_bytes(self.bytes(p)?);
        valid(value).then_some(value)
    }
    fn label(&self, field: u64) -> Option<String> {
        let p = u64::from_le_bytes(self.bytes(field)?);
        if !(0x10000..0x7fff_ffff_0000).contains(&p) {
            return None;
        }
        let b = self.bytes::<200>(p)?;
        let n = b.iter().position(|&x| x == 0)?;
        std::str::from_utf8(&b[..n]).ok().map(String::from)
    }
    fn typed(&self, p: u64, class: u64) -> bool {
        self.ptr(p) == Some(self.base() + class)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct Hero {
    pub level: u32,
    pub xp: u32,
    pub hp: f32,
    pub max_hp: f32,
    pub shards: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hero_name: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub damage: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    engine_best_hit: Option<f32>,
    #[serde(flatten)]
    pub stats: Option<Stats>,
    #[serde(flatten)]
    talents: Option<loadout::Talents>,
    #[serde(flatten)]
    objects: Option<loadout::Objects>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rerolls: Option<u16>,
    #[serde(flatten)]
    sources: std::collections::BTreeMap<String, f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct Stats {
    vitality: f32,
    attack_power: f32,
    armor: f32,
}

fn report(game: &impl Image) -> Option<Stats> {
    let root = game.ptr(game.base() + REPORT)?;
    let owner = game.ptr(root + 0x20)?;
    let bytes = game.bytes::<12>(owner + 0x304)?;
    let [vitality, attack_power, armor] = bytes
        .as_chunks::<4>()
        .0
        .first_chunk::<3>()?
        .map(f32::from_le_bytes);
    ((-1.0..=1000.).contains(&vitality)
        && (-1.0..=1000.).contains(&attack_power)
        && (-10000.0..=10000.).contains(&armor))
    .then_some(Stats {
        vitality,
        attack_power,
        armor,
    })
}

fn resource(game: &impl Image, entity: u64) -> Option<String> {
    let template = game.ptr(entity + 0x28)?;
    let path = game.label(template + 8)?;
    let leaf = path.rsplit(['/', '\\']).next()?;
    let leaf = leaf.strip_suffix(".entity.ot").unwrap_or(leaf);
    leaf.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        .then(|| leaf.to_owned())
}

fn name(key: &str) -> Option<&'static str> {
    let id = key.strip_prefix("Hero_")?;
    if id == "Snow_Queen" || id.starts_with("Snow_Queen_") {
        return Some("The Snow Queen");
    }
    Some(match id.split('_').next()? {
        "Red" | "Scarlet" => "Scarlet",
        "Piper" | "PiedPiper" => "Pied Piper",
        "SnowQueen" | "IceQueen" => "The Snow Queen",
        "SunWukong" | "Wukong" => "Sun Wukong",
        "Melusine" => "Melusine",
        "Merlin" => "Merlin",
        "Beowulf" => "Beowulf",
        "Geppetto" => "Geppetto",
        "Aladdin" => "Aladdin",
        "Juliet" => "Juliet",
        "Romeo" => "Romeo",
        "Kintaro" => "Kintaro",
        "Carmilla" => "Carmilla",
        _ => return None,
    })
}

// Group scaling has its own entity, shared by every party member. Menu
// templates have no usable XP curve and must never supply a player level.
fn progress(game: &impl Image, group: u64) -> Option<(u32, u32)> {
    if !game.typed(group, LEVEL) {
        return None;
    }
    let cfg = game.ptr(group + 0x10)?;
    let curve = game.bytes::<1>(cfg + 0x1d0) == Some([1])
        && game
            .word(cfg + 0x1e0)
            .is_some_and(|count| (1..4096).contains(&count))
        && game.ptr(cfg + 0x1d8).is_some();
    if !curve && game.ptr(group + 0x70).is_none() {
        return None;
    }
    let data = game.ptr(group + 0x108)?;
    let bytes = game.bytes::<8>(data)?;
    let [level, xp] = bytes
        .as_chunks::<4>()
        .0
        .first_chunk::<2>()?
        .map(u32::from_le_bytes);
    ((1..=32).contains(&level) && xp < 10_000_000).then_some((level, xp))
}

#[derive(PartialEq)]
struct Owner {
    entity: u64,
    cc: u64,
    stars: u64,
    score: u64,
}

fn owner(game: &impl Image, hero: u64) -> Option<u64> {
    Some(binding(game, hero)?.entity)
}

fn binding(game: &impl Image, hero: u64) -> Option<Owner> {
    if !game.typed(hero, HERO) || game.bytes::<1>(hero + 0x1dc8)? != [1] {
        return None;
    }
    let stars = game.ptr(hero + 0x1dc0)?;
    let score = game.ptr(hero + 0x1df0)?;
    let entity = game.ptr(hero + 8)?;
    let cc = game.ptr(hero + 0x2f8)?;
    if !game.typed(entity, ENTITY) || !game.typed(cc, CHARACTER) || game.ptr(cc + 8) != Some(entity)
    {
        return None;
    }
    Some(Owner {
        entity,
        cc,
        stars,
        score,
    })
}

const SCORE_KINDS: [&str; 8] = [
    "dash", "trait", "attack", "power", "special", "defense", "ultimate", "other",
];

// Per-ability totals immediately follow the score total. Reject torn updates.
fn score(game: &impl Image, source: u64) -> Option<(f32, [f32; 8])> {
    let addr = source + 0xa8;
    let data = game.bytes::<36>(addr)?;
    let mut values = [0.; 9];
    for (v, bytes) in values.iter_mut().zip(data.as_chunks::<4>().0) {
        *v = f32::from_le_bytes(*bytes);
        if !(0.0..=1e10).contains(v) {
            return None;
        }
    }
    let [total, rest @ ..] = values;
    let diff = (rest.iter().sum::<f32>() - total).abs();
    (diff <= 0.01f32.max(total * 0.0001)).then_some((total, rest))
}

fn health(game: &impl Image, entity: u64, cc: u64) -> Option<(f32, f32)> {
    let hp_obj = game.ptr(cc + 0x78)?;
    if !game.typed(hp_obj, HIT_POINT) || game.ptr(hp_obj + 8) != Some(entity) {
        return None;
    }
    let bytes = game.bytes::<8>(hp_obj + 0xe8)?;
    let [hp, max_hp] = bytes
        .as_chunks::<4>()
        .0
        .first_chunk::<2>()?
        .map(f32::from_le_bytes);
    ((1.0..=1_000_000.).contains(&max_hp) && (0.0..=max_hp).contains(&hp)).then_some((hp, max_hp))
}

fn sample(game: &impl Image, hero: u64, group: u64) -> Option<Hero> {
    let bound = binding(game, hero)?;
    let entity = bound.entity;
    let (hp, max_hp) = health(game, entity, bound.cc)?;
    let shards = game.float(hero + 0x15e8)?;
    if !(0.0..=1_000_000.).contains(&shards) {
        return None;
    }
    let (level, xp) = progress(game, group)?;
    let hero_name = resource(game, entity).as_deref().and_then(name);
    let score = score(game, bound.score);
    let sources = score
        .map(|(_, values)| {
            SCORE_KINDS
                .into_iter()
                .zip(values)
                .map(|(key, n)| (format!("dealt_{key}"), n))
                .collect()
        })
        .unwrap_or_default();
    let rerolls = game
        .bytes(bound.stars + 0x16)
        .map(u16::from_le_bytes)
        .filter(|n| *n <= 999);
    let frame = Hero {
        level,
        xp,
        hp,
        max_hp,
        shards,
        hero_name,
        damage: score.map(|(total, _)| total),
        engine_best_hit: score.and_then(|(total, _)| {
            game.float(bound.score + 0xcc)
                .filter(|n| *n > 0. && *n <= total)
        }),
        sources,
        rerolls,
        talents: loadout::talents(game, hero, entity),
        objects: loadout::objects(game, hero),
        stats: report(game),
    };
    (binding(game, hero) == Some(bound)).then_some(frame)
}

// No game calls. Search only for the local controller's exact class, in bounded
// increments at chapter entry. Keep only a validated controller between polls.
#[derive(Default)]
pub(super) struct Reader {
    scene: Option<scene::Scene>,
    chapter: Option<u8>,
    flags: [Option<u64>; 4],
    menus: menus::Menus,
    loading_pages: Option<Vec<Region>>,
    loading_block: Vec<u8>,
    loading_bytes: usize,
    allies: allies::Tracker,
    local: Option<u64>,
    group: Option<u64>,
    ranges: Vec<Region>,
    retry: u8,
}

impl Reader {
    pub fn chapter(chapter: Option<u8>) -> Self {
        Self {
            chapter,
            ..Default::default()
        }
    }

    // Only keep candidates during loading. Revalidate on the first playable frame.
    pub fn prepare(&mut self, game: &impl Image) {
        if self.scene.is_none() || self.local.is_none() || self.group.is_none() {
            let _ = self.poll(game);
            return;
        }
        // Spend a bounded part of spare loading ticks on locating UI components.
        // Retain only hints. Menus verifies ownership and reads cards on opening.
        const LIMIT: usize = 512 << 20;
        if self.loading_bytes >= LIMIT {
            return;
        }
        let pages = self
            .loading_pages
            .get_or_insert_with(|| menus::search_order(game.regions(), self.local));
        if pages.is_empty() {
            return;
        }
        let start = std::time::Instant::now();
        self.loading_block.resize(256 * 1024, 0);
        let ui = (game.base() + menus::SELECTION).to_le_bytes();
        let shop = (game.base() + menus::SANDMAN).to_le_bytes();
        let find_ui = memchr::memmem::Finder::new(&ui);
        let find_shop = memchr::memmem::Finder::new(&shop);
        // Always scan one block, even if allocation or scheduling used the budget.
        for block_index in 0..32 {
            if self.loading_bytes >= LIMIT
                || (block_index > 0 && start.elapsed() >= std::time::Duration::from_millis(3))
            {
                break;
            }
            let Some(range) = pages.last_mut() else {
                break;
            };
            let addr = range.start;
            let n = self
                .loading_block
                .len()
                .min((range.end - addr) as usize)
                .min(LIMIT - self.loading_bytes);
            range.start += n as u64;
            if range.is_empty() {
                pages.pop();
            }
            self.loading_bytes += n;
            let block = &mut self.loading_block[..n];
            if game.copy(addr, block) {
                for off in find_shop.find_iter(block).chain(find_ui.find_iter(block)) {
                    self.menus.prime(game, addr + off as u64);
                }
            }
        }
    }

    pub fn enter(&mut self, game: &impl Image) {
        self.loading_pages = None;
        self.loading_block = Vec::new();
        self.retry = 0;
        if self
            .scene
            .as_ref()
            .is_some_and(|s| !self.accept_scene(game, s))
        {
            self.scene = None;
        }
    }

    fn accept_scene(&self, game: &impl Image, scene: &scene::Scene) -> bool {
        let mut row = crate::coach::Row::new();
        if let Some(chapter) = self.chapter {
            row.insert("chapter".into(), chapter.into());
        }
        scene.read(game, &mut row)
            && ["hero_count", "game_session_size"].iter().all(|&k| {
                row.get(k)
                    .and_then(|v| v.as_u64())
                    .is_some_and(|n| (1..=4).contains(&n))
            })
    }

    pub fn menu_changed(&self, game: &impl Image) -> bool {
        self.scene
            .as_ref()
            .is_some_and(|scene| scene.menu_changed(game, self.flags) || self.menus.changed(game))
    }

    pub fn enrich(&mut self, game: &impl Image, row: &mut crate::coach::Row) {
        if let Some(scene) = &self.scene
            && !scene.read(game, row)
        {
            self.scene = None;
            self.retry = 4;
        }
        self.flags = scene::Scene::flags(row);
        if let Some(hero) = self.local {
            stats::observe(game, hero, row);
            if let Some(ids) = loadout::melodies(game, hero) {
                row.insert("completed_melodies".into(), ids.into());
            }
            if let Some((id, current, required)) = loadout::progress(game, hero)
                && !row
                    .get("completed_melodies")
                    .and_then(|v| v.as_str())
                    .is_some_and(|ids| ids.split('|').any(|other| other == id))
            {
                row.insert("pending_melody".into(), id.into());
                row.insert("melody_notes".into(), current.into());
                row.insert("melody_required".into(), required.into());
            }
            self.allies.observe(game, hero, row);
            self.menus.observe(game, hero, row);
            if self.menus.needs_roster()
                && row.get("skill_menu") == Some(&1.into())
                && row.get("item_menu") == Some(&0.into())
                && row.get("level") == Some(&1.into())
                && row.get("talent_count") == Some(&0.into())
                && let Some(roster) = loadout::roster(game, hero)
            {
                row.insert("selection_screen".into(), "SelectionMenu".into());
                row.insert("selection_flow".into(), "talent".into());
                row.insert("hero_controllers".into(), roster.into());
            }
        }
    }

    pub fn poll(&mut self, game: &impl Image) -> Option<Hero> {
        let current = if let (Some(hero), Some(group)) = (self.local, self.group) {
            if let Some(result) = sample(game, hero, group) {
                if self.scene.is_some() {
                    return Some(result);
                }
                Some(result)
            } else {
                *self = Self::chapter(self.chapter);
                None
            }
        } else {
            None
        };
        if self.retry > 0 {
            self.retry -= 1;
            return current;
        }
        if self.ranges.is_empty() {
            self.ranges = game.regions();
            self.ranges.reverse();
        }
        let needle = (game.base() + HERO).to_le_bytes();
        let find = memchr::memmem::Finder::new(&needle);
        let xp_needle = (game.base() + LEVEL).to_le_bytes();
        let xp_find = memchr::memmem::Finder::new(&xp_needle);
        let ui_needle = (game.base() + menus::SELECTION).to_le_bytes();
        let ui_find = memchr::memmem::Finder::new(&ui_needle);
        let shop_needle = (game.base() + menus::SANDMAN).to_le_bytes();
        let shop_find = memchr::memmem::Finder::new(&shop_needle);
        let scene_needle = (game.base() + scene::CLASS).to_le_bytes();
        let scene_find = memchr::memmem::Finder::new(&scene_needle);
        let mut block = vec![0; 256 * 1024];
        let mut budget: usize = 96 << 20;
        let start_poll = std::time::Instant::now();
        while budget > 0 && start_poll.elapsed() < std::time::Duration::from_millis(32) {
            let Some(range) = self.ranges.last_mut() else {
                if current.is_some() {
                    self.retry = 40;
                    return current;
                }
                self.local = None;
                self.group = None;
                self.retry = 8;
                return None;
            };
            let start = range.start;
            let n = block.len().min((range.end - start) as usize);
            range.start += n as u64;
            if range.is_empty() {
                self.ranges.pop();
            }
            budget = budget.saturating_sub(n);
            if !game.copy(start, &mut block[..n]) {
                continue;
            }
            for offset in shop_find
                .find_iter(&block[..n])
                .chain(ui_find.find_iter(&block[..n]))
            {
                self.menus.prime(game, start + offset as u64);
            }
            for offset in scene_find.find_iter(&block[..n]) {
                if let Some(scene) = scene::Scene::find(game, start + offset as u64)
                    && self.accept_scene(game, &scene)
                {
                    self.scene = Some(scene);
                    if current.is_some() {
                        self.ranges.clear();
                        return current;
                    }
                }
            }
            if current.is_some() {
                continue;
            }
            for offset in xp_find.find_iter(&block[..n]) {
                let addr = start + offset as u64;
                if progress(game, addr).is_some() {
                    self.group = Some(addr);
                }
            }
            for offset in find.find_iter(&block[..n]) {
                let addr = start + offset as u64;
                if offset % 8 != 0 {
                    continue;
                }
                // Character selection also creates a local hero with valid HP.
                // Only a playable hero owns a live run score and HUD mirror.
                if binding(game, addr)
                    .and_then(|b| score(game, b.score))
                    .is_some()
                {
                    self.local = Some(addr);
                }
            }
            if let (Some(hero), Some(group)) = (self.local, self.group)
                && let Some(frame) = sample(game, hero, group)
            {
                if std::env::var_os("RW_BUDDY_DIAGNOSTICS").is_some() {
                    eprintln!(
                        "Bridge: frame verified. Known hero: {}, named template: {}, stats: {}, score: {}",
                        frame.hero_name.is_some(),
                        owner(game, hero).and_then(|e| resource(game, e)).is_some(),
                        frame.stats.is_some(),
                        frame.damage.is_some()
                    );
                }
                if self.scene.is_some() {
                    self.ranges.clear();
                }
                return Some(frame);
            }
        }
        current
    }
}

#[cfg(test)]
mod tests;
