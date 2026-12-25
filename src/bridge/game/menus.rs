//! Locally owned menus in the verified game image. Never treat a possible drop pool as visible stock.
use super::{ENTITY, Image, Region, loadout::OBJECT, resource};
use crate::coach::Row;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const SELECTION: u64 = 0xf24af0;
pub(super) const SANDMAN: u64 = 0xf34000;
const DROP: u64 = 0xf1c890;
const ITEM_VIEW: u64 = 0xf27358;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Talent,
    Item,
    Shop,
    Dialogue,
}

impl Kind {
    fn active(row: &Row) -> Option<Self> {
        let n = |k: &str| row.get(k).and_then(|v| v.as_u64());
        // The local hand also works while party discovery is incomplete.
        if matches!(n("game_session_size"), Some(2..=4))
            && n("hero_count") == n("game_session_size")
            && (n("skill_menu"), n("item_menu"), n("shop")) == (Some(1), Some(0), Some(0))
            && crate::party::compatible(row, n("hero_count")? as usize)
        {
            return Some(Self::Talent);
        }
        if !crate::party::confirmed_local(row)
            && (n("hero_count") != Some(1)
                || n("game_session_size") != Some(1)
                || crate::coach::party(row))
        {
            return None;
        }
        match (n("skill_menu")?, n("item_menu")?, n("shop")?) {
            (1, 0, 0) => Some(Self::Talent),
            (0, 1, 0) => Some(Self::Item),
            (0, 0, 1) => Some(Self::Shop),
            (0, 0, 0) if n("paused") == Some(1) => Some(Self::Dialogue),
            _ => None,
        }
    }
    fn class(self) -> u64 {
        if self == Self::Shop {
            SANDMAN
        } else {
            SELECTION
        }
    }
}

fn members(g: &impl Image, entity: u64) -> Option<Vec<u64>> {
    if !g.typed(entity, ENTITY) {
        return None;
    }
    let count = g.word(entity + 0x198)?;
    if !(1..=256).contains(&count) {
        return None;
    }
    let list = g.ptr(entity + 0x190)?;
    let mut bytes = vec![0; count as usize * 8];
    if !g.copy(list, &mut bytes) {
        return None;
    }
    Some(
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .copied()
            .map(u64::from_le_bytes)
            .collect(),
    )
}
// Closed controllers can survive in the heap. Require the current client UI,
// its live scene, and the same session as the local hero.
fn client_scene(g: &impl Image, hero: u64) -> Option<u64> {
    let owner = super::owner(g, hero)?;
    let session = g.ptr(hero + 0x1dd0)?;
    let scene = g.ptr(owner + 0x30)?;
    (g.typed(session, super::allies::SESSION)
        && g.typed(scene, 0xf009c8)
        && g.ptr(session + 0x10)? == scene
        && g.ptr(scene + 0x230)? == session)
        .then_some(scene)
}

fn desktop(g: &impl Image, scene: u64) -> Option<u64> {
    let context = g.ptr(scene + 0x240)?;
    let main = context + 0x28;
    let root = g.ptr(main + 0x290)?;
    (g.typed(context, 0xf04ea0)
        && g.ptr(context + 0x10)? == scene
        && g.typed(main, 0xf44938)
        && g.typed(root, 0xf52ca8))
    .then_some(root)
}

// Co-op keeps ticking during conversations. Check the foreground selection
// layer before starting any search for a dialogue controller.
fn selection_layer(g: &impl Image, scene: u64) -> Option<u64> {
    let main = g.ptr(scene + 0x240)? + 0x28;
    if !(6..=32).contains(&g.word(main + 0x348)?) {
        return None;
    }
    g.ptr(g.ptr(main + 0x340)? + 5 * 8)
}

fn selection_frame(g: &impl Image, scene: u64) -> Option<u64> {
    let layer = selection_layer(g, scene)?;
    let frame = g.ptr(layer + 0x2b0)?;
    (g.typed(frame, 0xf54958)
        && g.word(frame + 0x288)? == 10
        && g.label(frame + 0x280)? == "Main_Frame"
        && g.ptr(frame + 0x298)? == layer
        && g.label(layer + 0x280)? == "InGame menus")
        .then_some(frame)
}

fn client_ui(
    g: &impl Image,
    menu: u64,
    entity: u64,
    scene: u64,
    components: &[u64],
) -> Option<u64> {
    let ui = g.ptr(menu + 0x100)?;
    let frame = g.ptr(ui + 0x88)?;
    let root = desktop(g, scene)?;
    let layer = g.ptr(frame + 0x298)?;
    (g.ptr(entity + 0x30)? == scene
        && components.contains(&ui)
        && g.typed(ui, 0xed7c98)
        && g.ptr(ui + 8)? == entity
        && g.ptr(ui + 0x78)? == entity
        && g.typed(frame, 0xf54958)
        && g.ptr(frame + 0x290)? == root
        && g.typed(layer, 0xf53720)
        && g.ptr(layer + 0x290)? == root
        && g.ptr(layer + 0x2b0)? == frame)
        .then_some(frame)
}

fn object(g: &impl Image, p: u64) -> Option<String> {
    if !g.typed(p, OBJECT) {
        return None;
    }
    let owner = g.ptr(p + 8)?;
    if !members(g, owner)?.contains(&p) {
        return None;
    }
    let id = resource(g, owner)?;
    if crate::items::reward_name(&id).is_some() {
        return Some(id);
    }
    crate::items::catalog_item(&id)
        .or_else(|| {
            crate::inventory::CATALOG
                .values()
                .find(|it| it.id.eq_ignore_ascii_case(&id))
        })
        .map(|it| it.id.clone())
}

fn shop(g: &impl Image, m: u64) -> Option<Row> {
    let mut bound = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for i in 0..7 {
        let drop = g.ptr(m + 0x138 + 8 * i)?;
        if !g.typed(drop, DROP) || !seen.insert(drop) {
            return None;
        }
        let n = g.word(drop + 0x238)?;
        if !(1..=4).contains(&n) || g.word(drop + 0x258)? != n {
            return None;
        }
        let defs = g.ptr(drop + 0x230)?;
        let items = g.ptr(drop + 0x250)?;
        for j in 0..u64::from(n) {
            let id = object(g, g.ptr(defs + 8 * j)?)?;
            let instance = g.ptr(items + 8 * j)?;
            if bound
                .insert(instance, id.clone())
                .is_some_and(|prev| prev != id)
            {
                return None;
            }
        }
    }
    let mut slots = vec![];
    for i in 0..6 {
        let slot = m + 0x170 + i * 0x20;
        let sold = g.bytes::<1>(slot)?[0];
        let view = g.ptr(slot + 0x10)?;
        if sold > 1
            || !g.typed(view, ITEM_VIEW)
            || !seen.insert(view)
            || g.bytes::<1>(view + 0x5e1)? != [sold]
        {
            return None;
        }
        let item = g.ptr(view + 0xf0)?;
        let id = bound.get(&item)?;
        if object(g, item)?.as_str() != id {
            return None;
        }
        slots.push(format!("{id}={sold}"));
    }
    let mut r = Row::new();
    r.insert("shop_slots".into(), slots.join("|").into());
    r.insert("shop_slots_matched".into(), 6.into());
    r.insert("shop_slots_status".into(), "sampled".into());
    Some(r)
}

// A pause alone does not establish a dialogue. The selector must still own
// this menu and the active scenario must resolve to a known camp resource.
fn refugee(g: &impl Image, m: u64) -> Option<Row> {
    let selector = g.ptr(m + 0x148)?;
    if !g.typed(selector, 0xf1e4b0)
        || g.ptr(selector + 0xf8)? != m
        || g.ptr(m + 0x158)? != g.base() + 0x2f11b0
        || g.word(m + 0x138)? != 0
    {
        return None;
    }
    let scenario = g.ptr(selector + 0x80)?;
    if !g.typed(scenario, 0xf0e918) || !(1..=6).contains(&g.word(m + 0x88)?) {
        return None;
    }
    let entity = g.ptr(scenario + 8)?;
    if !members(g, entity)?.contains(&scenario) {
        return None;
    }
    let id = resource(g, entity)?;
    if !id.starts_with("Refugee_Scenario_")
        || id.len() > 100
        || g.ptr(m + 0x148)? != selector
        || g.ptr(selector + 0x80)? != scenario
        || g.ptr(scenario + 8)? != entity
        || g.ptr(selector + 0xf8)? != m
    {
        return None;
    }
    let mut r = Row::new();
    let field = if crate::history::scenario_name(&id).is_some()
        || crate::history::corpse::Corpse::parse(&id).is_some()
    {
        "selection_context"
    } else {
        "unrecognized_scenario"
    };
    r.insert(field.into(), id.into());
    Some(r)
}

fn chest(g: &impl Image, m: u64) -> Option<Row> {
    // The selection callback owns the drop. The drop links back to this UI.
    let drop = g.ptr(m + 0x148)?;
    let count = g.word(m + 0x88)?;
    if !g.typed(drop, DROP)
        || g.ptr(m + 0x158)? != g.base() + 0x2f0ec0
        || g.ptr(drop + 0x270)? != m
        || !(1..=6).contains(&count)
        || g.word(drop + 0x238)? != count
    {
        return None;
    }
    let defs = g.ptr(drop + 0x230)?;
    let ids = (0..u64::from(count))
        .map(|j| object(g, g.ptr(defs + 8 * j)?))
        .collect::<Option<Vec<_>>>()?;
    let mut r = Row::new();
    r.insert("stock_probe".into(), ids.join("|").into());
    r.insert(
        "stock_sources".into(),
        vec!["owner_resource"; ids.len()].join("|").into(),
    );
    r.insert("stock_probe_status".into(), "sampled".into());
    Some(r)
}

// The local hero owns the ordered hand, separate from the talent roster.
fn talents(g: &impl Image, m: u64, hero: u64, row: &Row) -> Option<Row> {
    let entity = super::owner(g, hero)?;
    let count = g.word(hero + 0x1388)?;
    if !(1..=6).contains(&count) || g.ptr(m + 0x148)? != hero || g.word(m + 0x88)? != count {
        return None;
    }
    let list = g.ptr(hero + 0x1380)?;
    let mut cards = Vec::new();
    let mut seen = BTreeSet::new();
    for i in 0..u64::from(count) {
        let c = g.ptr(list + 8 * i)?;
        if g.ptr(c + 8)? != entity || g.ptr(c + 0x78)? != hero {
            return None;
        }
        let name = g.label(g.ptr(c + 0x10)? + 0xe8)?;
        let tier = g.word(g.ptr(c + 0x68)?)?;
        if tier > 4
            || !name.starts_with("Skill Controller ")
            || !seen.insert(crate::heroes::display(row, &name)?)
            || row
                .get("held_talents")?
                .as_str()?
                .split('|')
                .any(|v| v == name)
        {
            return None;
        }
        cards.push((name, tier));
    }
    if g.ptr(hero + 0x1380)? != list
        || g.word(hero + 0x1388)? != count
        || g.ptr(hero + 0x1008)? != m
        || g.ptr(m + 0x148)? != hero
        || super::owner(g, hero)? != entity
    {
        return None;
    }
    let starting = row.get("talent_count")?.as_u64()? == 0;
    let stage = if starting {
        "starting"
    } else if cards.iter().all(|(name, _)| {
        name.replace(' ', "")
            .starts_with("SkillControllerUltimatePower")
    }) {
        "ultimate"
    } else {
        "level_up"
    };
    let prefix = if starting { "candidate" } else { "offer" };
    let mut r = Row::new();
    r.insert("talent_stage".into(), stage.into());
    r.insert(format!("{prefix}_count"), count.into());
    for (i, (name, tier)) in (1..).zip(cards) {
        r.insert(format!("{prefix}_{i}"), name.into());
        r.insert(format!("{prefix}_tier_{i}"), tier.into());
    }
    Some(r)
}

// Start near the last validated UI without trusting a previous menu pointer.
// Keep both sides of the containing allocation in the search.
pub(super) fn search_order(mut ranges: Vec<Region>, hint: Option<u64>) -> Vec<Region> {
    if let Some(ui) = hint {
        if let Some(range) = ranges.iter_mut().find(|r| r.contains(&ui)) {
            let start = range.start;
            let block = start + ((ui - start) / (256 * 1024)) * (256 * 1024);
            if block > start {
                range.start = block;
                ranges.push(start..block);
            }
        }
        // A single large allocation may span both sides of the last UI.
        // Visit nearby pages on both sides before walking the distant tail.
        for distance in [2, 16, 64, 256].map(|mib| mib << 20) {
            for boundary in [ui.saturating_sub(distance), ui.saturating_add(distance)] {
                let split = boundary & !((256 * 1024) - 1);
                if let Some(range) = ranges.iter_mut().find(|r| r.start < split && split < r.end) {
                    let end = range.end;
                    range.end = split;
                    ranges.push(split..end);
                }
            }
        }
        ranges.sort_by_key(|r| {
            if r.contains(&ui) {
                0
            } else {
                r.start.abs_diff(ui).min((r.end - 1).abs_diff(ui))
            }
        });
    }
    ranges.reverse();
    ranges
}

#[test]
fn start_near_previous_ui_without_losing_earlier_pages() {
    let mut ranges = search_order(vec![0..900000, 950000..970000], Some(810000));
    assert!(ranges.last().unwrap().contains(&810000));
    ranges.sort_by_key(|r| r.start);
    assert_eq!(ranges, [0..786432, 786432..900000, 950000..970000]);
}

#[test]
fn distant_tail_does_not_hide_nearby_lower_pages() {
    let ui = 64 << 20;
    let mut ranges = search_order(std::iter::once(0..(512 << 20)).collect(), Some(ui));
    let order = |addr| ranges.iter().rev().position(|r| r.contains(&addr)).unwrap();
    assert!(order(ui - 8) < order(ui + (16 << 20)));
    ranges.sort_by_key(|r| r.start);
    assert_eq!(ranges[0].start, 0);
    assert_eq!(ranges.last().unwrap().end, 512 << 20);
    assert!(ranges.windows(2).all(|p| p[0].end == p[1].start));
}

#[derive(Default)]
pub(super) struct Menus {
    kind: Option<Kind>,
    watch: Option<(u64, Option<u64>)>,
    foreground: Option<u64>,
    scene: Option<u64>,
    serial: u64,
    ranges: Vec<Region>,
    located: Option<u64>,
    loading: Option<(u64, u8)>,
    pending: Option<(Row, Option<u64>, Option<u64>)>,
    roll: Roll,
    cooldown: u8,
    exhausted: bool,
    // UI components tend to share the same heap across encounters.
    last_ui: Option<u64>,
    candidates: Vec<u64>,
    discovery: Option<std::time::Instant>,
    discovery_ms: Option<u64>,
    block: Vec<u8>,
}

impl Menus {
    // Give the ordered, tiered hand a chance to settle first. Only use
    // the fixed roster if the starting menu stays unreadable.
    pub(super) fn needs_roster(&self) -> bool {
        self.kind == Some(Kind::Talent)
            && self.pending.is_none()
            && self
                .discovery
                .is_some_and(|start| start.elapsed() >= std::time::Duration::from_millis(250))
    }

    const MAX_HINTS: usize = 12;

    // Reuse blocks already read for chapter discovery. A candidate is never a hand.
    pub(super) fn prime(&mut self, g: &impl Image, address: u64) {
        if self.candidates.len() < Self::MAX_HINTS
            && super::valid(address)
            && !self.candidates.contains(&address)
            && g.ptr(address + 8)
                .and_then(|owner| members(g, owner))
                .is_some_and(|list| list.contains(&address))
        {
            self.candidates.push(address);
        }
    }

    // Keep locations across intervening menus, never the offers themselves.
    fn remember(&mut self, menu: u64) {
        self.last_ui = Some(menu);
        self.candidates.retain(|&m| m != menu);
        if self.candidates.len() == Self::MAX_HINTS {
            self.candidates.remove(0);
        }
        self.candidates.push(menu);
    }

    fn warm_menu(&mut self, g: &impl Image, hero: u64, row: &Row) {
        // The hero's talent UI is a useful locality hint even before the first level-up.
        if self.last_ui.is_none()
            && let Some(m) = g.ptr(hero + 0x1008)
            && g.typed(m, SELECTION)
            && g.ptr(m + 0x148) == Some(hero)
        {
            self.last_ui = Some(m);
        }
        let mut valid = self
            .candidates
            .iter()
            .copied()
            .chain(self.last_ui.filter(|m| !self.candidates.contains(m)))
            .filter(|&m| self.sample(g, m, hero, row).is_some());
        let found = valid.next().filter(|_| valid.next().is_none());
        if let Some(m) = found {
            self.located = Some(m);
            self.last_ui = Some(m);
        }
    }

    fn sample(&self, g: &impl Image, m: u64, hero: u64, row: &Row) -> Option<Row> {
        self.probe(g, m, hero, row, &mut None)
    }

    fn probe(
        &self,
        g: &impl Image,
        m: u64,
        hero: u64,
        row: &Row,
        loading: &mut Option<(u64, u8)>,
    ) -> Option<Row> {
        let kind = self.kind?;
        let entity = g.ptr(m + 8)?;
        let components = members(g, entity)?;
        if !g.typed(m, kind.class()) || !components.contains(&m) {
            return None;
        }
        let window = match self.scene {
            Some(scene) => {
                let frame = client_ui(g, m, entity, scene, &components)?;
                if kind == Kind::Dialogue && selection_frame(g, scene)? != frame {
                    return None;
                }
                Some(frame)
            }
            None => None,
        };
        // The local window can exist before its cards. Retry its address
        // during the next few polls, never bypassing full ownership checks.
        if window.is_some() {
            *loading = Some((m, 8));
        }
        let result = match kind {
            Kind::Shop => shop(g, m),
            Kind::Talent => talents(g, m, hero, row),
            Kind::Item if self.scene.is_some() && g.ptr(m + 0x158) == Some(g.base() + 0x2f11b0) => {
                refugee(g, m)
            }
            Kind::Item => chest(g, m),
            Kind::Dialogue => refugee(g, m),
        }?;
        if let Some(scene) = self.scene
            && (client_scene(g, hero)? != scene
                || g.ptr(m + 8)? != entity
                || Some(client_ui(g, m, entity, scene, &components)?) != window)
        {
            return None;
        }
        g.typed(m, kind.class()).then_some(result)
    }

    fn found(&mut self, menu: u64) {
        self.loading = None;
        self.located = Some(menu);
        self.remember(menu);
        self.cooldown = 3;
        self.ranges.clear();
        self.exhausted = false;
    }

    fn find(&mut self, g: &impl Image, hero: u64, row: &Row) -> Option<Row> {
        if self.kind == Some(Kind::Talent) {
            let menu = g.ptr(hero + 0x1008)?;
            let result = self.sample(g, menu, hero, row)?;
            self.last_ui = Some(menu);
            return Some(result);
        }
        if let Some(m) = self.located {
            let data = self.sample(g, m, hero, row);
            if data.is_some() || self.cooldown > 0 {
                self.cooldown = if data.is_some() { 3 } else { self.cooldown - 1 };
                return data;
            }
            self.located = None;
        }
        if let Some((m, remaining)) = self.loading.take() {
            if let Some(data) = self.sample(g, m, hero, row) {
                self.found(m);
                return Some(data);
            }
            if remaining > 1 {
                self.loading = Some((m, remaining - 1));
            }
        }
        if self.exhausted {
            return None;
        }
        if self.cooldown > 0 {
            self.cooldown -= 1;
            return None;
        }
        if self.ranges.is_empty() {
            self.ranges = search_order(g.regions(), self.last_ui);
        }
        let needle = (g.base() + self.kind?.class()).to_le_bytes();
        let find = memchr::memmem::Finder::new(&needle);
        self.block.resize(256 * 1024, 0);
        let started = std::time::Instant::now();
        for _ in 0..256 {
            if started.elapsed() >= std::time::Duration::from_millis(16) {
                break;
            }
            let Some(range) = self.ranges.last_mut() else {
                self.exhausted = self.kind == Some(Kind::Dialogue);
                self.cooldown = 8;
                break;
            };
            let start = range.start;
            let n = self.block.len().min((range.end - start) as usize);
            range.start += n as u64;
            if range.is_empty() {
                self.ranges.pop();
            }
            if !g.copy(start, &mut self.block[..n]) {
                continue;
            }
            for off in find.find_iter(&self.block[..n]) {
                let m = start + off as u64;
                if !super::valid(m) {
                    continue;
                }
                let mut loading = self.loading;
                let data = self.probe(g, m, hero, row, &mut loading);
                self.loading = loading;
                if let Some(data) = data {
                    self.found(m);
                    return Some(data);
                }
            }
        }
        None
    }

    // A changed layer only wakes the reader. sample() still verifies ownership.
    pub(super) fn changed(&self, g: &impl Image) -> bool {
        self.watch
            .is_some_and(|(address, previous)| g.ptr(address) != previous)
    }

    pub(super) fn observe(&mut self, g: &impl Image, hero: u64, row: &mut Row) {
        let mut active = Kind::active(row);
        let mut scene = None;
        let mut foreground = None;
        self.watch = None;
        if active.is_none()
            && crate::party::confirmed_local(row)
            && ["skill_menu", "item_menu", "shop", "paused"]
                .iter()
                .all(|&k| row.get(k).and_then(|v| v.as_u64()) == Some(0))
            && let Some(current) = client_scene(g, hero)
            && let Some(layer) = selection_layer(g, current)
        {
            self.watch = Some((layer + 0x2b0, g.ptr(layer + 0x2b0)));
            foreground = selection_frame(g, current);
            if foreground.is_some() {
                scene = Some(current);
                active = Some(Kind::Dialogue);
            }
        } else if active.is_some_and(|kind| kind != Kind::Talent) && crate::coach::party(row) {
            scene = client_scene(g, hero);
            if scene.is_none() {
                active = None;
            }
        }
        if active != self.kind || self.scene != scene || self.foreground != foreground {
            *self = Self {
                kind: active,
                foreground,
                watch: self.watch,
                scene,
                last_ui: self.last_ui,
                candidates: std::mem::take(&mut self.candidates),
                discovery: active.map(|_| std::time::Instant::now()),
                block: std::mem::take(&mut self.block),
                serial: self.serial + u64::from(active.is_some()),
                ..Self::default()
            };
            if matches!(active, Some(Kind::Item | Kind::Dialogue | Kind::Shop)) {
                self.warm_menu(g, hero, row);
            }
        }
        let Some(kind) = active else { return };
        let (screen, tag) = match kind {
            Kind::Shop => ("SandmanMenu", "shop"),
            Kind::Talent => ("SelectionMenu", "talent"),
            Kind::Item => ("SelectionMenu", "item_or_reward"),
            Kind::Dialogue => ("SelectionMenu", "refugee"),
        };
        let serial = self.serial;
        let publish_menu = |row: &mut Row| {
            row.insert("selection_screen".into(), screen.into());
            row.insert("selection_kind".into(), tag.into());
            row.insert("selection_serial".into(), serial.into());
            if kind == Kind::Talent {
                row.insert("selection_flow".into(), "talent".into());
            }
        };
        if kind != Kind::Dialogue {
            publish_menu(row);
        }
        let Some(sample) = self.find(g, hero, row) else {
            if kind != Kind::Dialogue {
                let reason = if self.located.is_some() || kind == Kind::Talent {
                    "unverified"
                } else if self.cooldown > 0 {
                    "retry"
                } else {
                    "searching"
                };
                row.insert("menu_wait".into(), reason.into());
            }
            // Pausing alone is ambiguous. Request a brief faster scan without publishing a choice.
            if kind == Kind::Dialogue
                && (!self.exhausted || self.loading.is_some())
                && self.located.is_none()
            {
                let probe = if self.foreground.is_some() {
                    "foreground"
                } else {
                    "search"
                };
                row.insert("recording_dialogue_probe".into(), probe.into());
            }
            self.pending = None;
            return;
        };
        // A free reroll can change the cards without changing the balance.
        let stars = row.get("rerolls").and_then(|v| v.as_u64());
        let menu = self.located.or(self.last_ui);
        if !self
            .pending
            .as_ref()
            .is_some_and(|(prev, n, id)| prev == &sample && *n == stars && *id == menu)
        {
            if kind != Kind::Dialogue {
                row.insert("menu_wait".into(), "confirming".into());
            } else {
                let probe = if self.foreground.is_some() {
                    "foreground_confirm"
                } else {
                    "confirm"
                };
                row.insert("recording_dialogue_probe".into(), probe.into());
            }
            self.pending = Some((sample, stars, menu));
            return;
        }
        let dialogue = kind == Kind::Dialogue
            || sample.contains_key("selection_context")
            || sample.contains_key("unrecognized_scenario");
        if dialogue {
            if sample.contains_key("unrecognized_scenario") {
                row.extend(sample);
                return;
            }
            publish_menu(row);
            row.insert("selection_kind".into(), "refugee".into());
        } else if matches!(kind, Kind::Talent | Kind::Item) {
            let context = (
                self.located.or(self.last_ui),
                row.get("talent_count").and_then(|v| v.as_u64()),
            );
            if self.roll.context.is_some_and(|c| c != context) {
                self.serial += 1;
                row.insert("selection_serial".into(), self.serial.into());
                self.roll = Roll::default();
            }
            self.roll.context = Some(context);
            if !self.roll.publish(&sample, stars, row) {
                row.insert("menu_wait".into(), "awaiting_reroll".into());
                row.insert("selection_blocked".into(), true.into());
                return;
            }
        }
        if crate::party::confirmed_local(row) {
            row.insert("local_menu".into(), true.into());
        }
        if let Some(start) = self.discovery.take() {
            self.discovery_ms = Some(start.elapsed().as_millis() as u64);
        }
        if let Some(ms) = self.discovery_ms {
            row.insert("menu_discovery_ms".into(), ms.into());
        }
        row.extend(sample);
    }
}

// A replacement is a change of confirmed contents, never just a Star debit.
#[derive(Default)]
struct Roll {
    context: Option<(Option<u64>, Option<u64>)>,
    hand: Option<Row>,
    index: u64,
    stars: Option<u64>,
    change: Option<(u64, u64)>,
}

impl Roll {
    fn publish(&mut self, hand: &Row, stars: Option<u64>, row: &mut Row) -> bool {
        if self.hand.as_ref() == Some(hand) {
            if matches!((self.stars,stars),(Some(before),Some(after)) if after<before) {
                return false;
            }
        } else {
            self.change = self.stars.zip(stars);
            self.index += 1;
            self.hand = Some(hand.clone());
            self.stars = stars;
        }
        row.insert("roll_index".into(), self.index.into());
        if let Some((before, after)) = self.change {
            row.insert("roll_stars_before".into(), before.into());
            row.insert("roll_stars_after".into(), after.into());
        }
        true
    }
}

#[test]
fn a_debit_blocks_old_cards_until_a_replacement_is_confirmed() {
    let mut roll = Roll::default();
    let mut hand = Row::new();
    hand.insert("offer_1".into(), "A".into());
    let mut row = Row::new();
    assert!(roll.publish(&hand, Some(3), &mut row));
    assert_eq!(row["roll_index"], 1);
    assert!(!roll.publish(&hand, Some(1), &mut Row::new()));
    hand.insert("offer_1".into(), "B".into());
    for _ in 0..2 {
        let mut row = Row::new();
        assert!(roll.publish(&hand, Some(1), &mut row));
        assert_eq!(row["roll_index"], 2);
        assert_eq!(row["roll_stars_before"], 3);
        assert_eq!(row["roll_stars_after"], 1);
    }
}

#[test]
fn only_fall_back_for_a_persistently_missing_starting_hand() {
    let mut menus = Menus {
        kind: Some(Kind::Talent),
        discovery: Some(std::time::Instant::now()),
        ..Default::default()
    };
    assert!(!menus.needs_roster());
    menus.discovery = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
    assert!(menus.needs_roster());
    menus.pending = Some((Row::new(), Some(3), Some(0x20000)));
    assert!(!menus.needs_roster());
}
