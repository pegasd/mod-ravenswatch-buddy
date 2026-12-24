use crate::{
    Result,
    coach::{self, AdviceKind, Row},
    telemetry::Snapshot,
};
use image::{Rgba, RgbaImage};
use std::path::Path;
use typography::Fonts;

mod cards;
pub(crate) mod damage;
pub(crate) mod icons;
mod parchment;
mod placement;
pub(crate) mod regression;
pub mod shots;
mod typography;
#[cfg(windows)]
pub mod windows;
#[cfg(target_os = "linux")]
mod x11;
pub(crate) use icons::check as check_icons;

#[derive(Debug, Default, PartialEq)]
struct Panel {
    kind: AdviceKind,
    banner: bool,
    damage: Option<damage::Breakdown>,
    rarities: Vec<(&'static str, &'static str)>,
    bonuses: Vec<(String, String)>,
    pair: Option<[coach::Card; 2]>,
    hero: String,
    rank: Option<u64>,
    chapter: Option<u64>,
    title: String,
    detail: String,
    highlight: bool,
}

// Only show ability-specific modifiers. Global stats are already in the game UI.
fn bonuses(row: &Row) -> Vec<(String, String)> {
    crate::combat::ability_bonuses(row, 2)
}

#[test]
fn attack_speed_tracks_permanent_bonuses_and_piper_note_frequency() {
    let mut row = serde_json::json!({"hero_name":"Pied Piper","held_talents":"Skill Controller Attack Move Speed","talent_tiers":"Skill Controller Attack Move Speed=3","item_stacks":{"Damage_Attack":3}});
    let rate = |r: &serde_json::Value| bonuses(r.as_object().unwrap());
    assert_eq!(rate(&row), [("Attack speed".into(), "+25%".into())]);
    row["held_talents"] =
        "Skill Controller Attack Move Speed|Skill Controller Basic Big Shots".into();
    assert_eq!(rate(&row)[1], ("Est. note rate".into(), "-25%".into()));
    row["item_stacks"]["Damage_Attack"] = 4.into();
    assert_eq!(rate(&row)[0].1, "+40%");
    assert_eq!(rate(&row)[1].1, "-16%");
    row["talent_tiers"] = "".into();
    assert!(rate(&row).is_empty());
    row["hero_name"] = "Geppetto".into();
    assert_eq!(rate(&row)[0].1, "+15%");
    row["transformed_hero"] = "Pied Piper".into();
    assert!(rate(&row).is_empty());
}

fn item_rarity(id: &str) -> Option<(&'static str, &'static str)> {
    let item = crate::items::catalog_item(id)?;
    Some((item.name.as_deref()?, item.rarity.as_str()))
}

fn rarities(row: &Row) -> Vec<(&'static str, &'static str)> {
    if let Some(offers) = crate::items::shop_offers(row) {
        return offers.into_iter().filter_map(item_rarity).collect();
    }
    if row.get("skill_menu").and_then(|v| v.as_u64()) == Some(1) {
        let prefix = if row.contains_key("offer_count") {
            "offer"
        } else {
            "candidate"
        };
        let n = row
            .get(&format!("{prefix}_count"))
            .and_then(|v| v.as_u64())
            .unwrap_or_default()
            .min(6);
        return (1..=n)
            .filter_map(|i| {
                let raw = row.get(&format!("{prefix}_{i}"))?.as_str()?;
                Some((
                    crate::heroes::display(row, raw)?,
                    crate::choices::talent_tier(row, prefix, i)?,
                ))
            })
            .collect();
    }
    crate::item_coach::verified_ids(row)
        .unwrap_or_default()
        .iter()
        .filter_map(|id| item_rarity(id))
        .collect()
}

struct Wording<'a> {
    heading: String,
    accent: Color,
    name: &'a str,
    reason: &'a str,
}

// Opening reminders are HUD-only. They never enter pick or purchase history.
fn hourglass_prompt(row: &Row) -> Option<&'static str> {
    let n = |k: &str| row.get(k).and_then(|v| v.as_u64());
    if !matches!(n("chapter"), Some(1..=3))
        || n("is_in_boss_fighting") == Some(1)
        || row.contains_key("selection_screen")
        || row.contains_key("selection_kind")
        || ["skill_menu", "item_menu", "shop"]
            .iter()
            .any(|k| n(k) == Some(1))
        || crate::modifiers::Modifiers::read(row).explorer
        || !matches!(
            crate::screens::classify(row),
            crate::screens::Screen::Normal
        )
    {
        return None;
    }
    if row.get("bridge_provider").and_then(|v| v.as_str()) == Some("native")
        && !row.contains_key("recording_hide_hourglass")
        && !row.contains_key("hourglass_used")
        && row
            .get("last_map_hourglass_time_ratio")
            .is_none_or(|v| v.as_f64().is_some_and(|x| x > 0. && x <= 1.))
        && n("is_in_overtime") != Some(1)
        && !row.contains_key("previous_hourglass_time")
        && n("is_in_safe_zone") != Some(0)
        && n("paused") == Some(0)
        && n("play_ms")? < 12_000
    {
        return Some("Check near Sandman");
    }
    if row.get("hourglass_used")?.as_bool()? || n("is_in_safe_zone") != Some(1) {
        return None;
    }
    match row.get("last_map_hourglass_time_ratio") {
        Some(value) => value
            .as_f64()
            .is_some_and(|ratio| ratio > 0. && ratio <= 1.),
        None => row
            .get("previous_hourglass_time")
            .and_then(|v| v.as_f64())
            .is_some_and(|t| t > 0.),
    }
    .then_some("Use it near Sandman")
}

impl Panel {
    // Keep diagnostic titles in recordings. Both HUD layouts use the same wording.
    fn wording(&self) -> Wording<'_> {
        let (tag, mut name) = self
            .title
            .split_once('·')
            .map_or(("", self.title.as_str()), |(a, b)| (a.trim(), b.trim()));
        let mut reason = self.detail.as_str();
        let heading = match self.kind {
            AdviceKind::Suggested => "Suggested".into(),
            AdviceKind::Slot(slot) => format!("Suggested · Slot {slot}"),
            AdviceKind::Equal if self.pair.is_none() => {
                name = "Equal picks";
                String::new()
            }
            AdviceKind::Equal => "Equal picks".into(),
            AdviceKind::OfferedTalent | AdviceKind::Available => {
                if self.kind == AdviceKind::OfferedTalent && self.pair.is_none() {
                    name = reason;
                    reason = "";
                }
                "Available".into()
            }
            AdviceKind::Unlocked => {
                if reason.contains(" / ") {
                    name = "Ultimates";
                } else {
                    name = reason;
                    reason = "";
                }
                "Unlocked".into()
            }
            AdviceKind::Preview => "Preview".into(),
            AdviceKind::Reminder if self.detail == "Check near Sandman" => "Reminder".into(),
            AdviceKind::Reminder => "Collect rewards".into(),
            AdviceKind::Reroll | AdviceKind::Action | AdviceKind::Info => tag.into(),
        };
        Wording {
            heading: heading.to_uppercase(),
            accent: match self.kind {
                AdviceKind::Reminder | AdviceKind::Reroll => RARE,
                AdviceKind::Info if !self.highlight => MINT,
                _ => GOLD,
            },
            name,
            reason,
        }
    }

    fn from(snapshot: &Snapshot) -> Option<Self> {
        let Snapshot::Fresh(row) = snapshot else {
            return None;
        };
        if let Some(status) = row.get("buddy_status") {
            let (title, detail) = match status.as_str()? {
                "victory" => ("Victory", "Reverie is safe. Well played!"),
                "defeat" => ("Defeat", "The Ravenswatch will rise again."),
                "finished" => ("Run complete", ""),
                "ready" => ("Ravenswatch Buddy", "Ready for your next run."),
                _ => return None,
            };
            return Some(Self {
                banner: true,
                title: title.into(),
                detail: detail.into(),
                ..Self::default()
            });
        }
        let mut panel = Self::content(snapshot)?;
        if panel.title.is_empty()
            && let Some(prompt) = hourglass_prompt(row)
        {
            panel.kind = AdviceKind::Reminder;
            panel.title = "Hourglass of Dreams".into();
            panel.detail = prompt.into();
            panel.highlight = true;
        }
        panel.damage = damage::Breakdown::read(row);
        if let Some(line) = crate::party::line(row) {
            panel.bonuses.insert(0, line);
        }
        Some(panel)
    }
    fn content(snapshot: &Snapshot) -> Option<Self> {
        let Snapshot::Fresh(row) = snapshot else {
            return None;
        };
        Self::for_row(row)
    }

    fn for_row(row: &Row) -> Option<Self> {
        let skills = coach::owned(row);
        let hero = crate::heroes::identify(row)
            .map(|h| h.name.clone())
            .unwrap_or_else(|| {
                if skills.contains(&"Virtuoso") {
                    "Pied Piper".into()
                } else {
                    "Ravenswatch Buddy".into()
                }
            });
        let rank = row
            .get("hero_rank")
            .and_then(|v| v.as_u64())
            .filter(|n| *n > 0);
        let chapter = row
            .get("chapter")
            .and_then(|v| v.as_u64())
            .and_then(|n| n.checked_add(1));
        let screen = crate::screens::classify(row);
        let blocked = matches!(screen, crate::screens::Screen::Blocked);
        let recommendation = match screen {
            crate::screens::Screen::Hint(a) => Some(a),
            crate::screens::Screen::Blocked | crate::screens::Screen::UnrankedItems => None,
            crate::screens::Screen::Normal => {
                coach::recommend(row).or_else(|| crate::item_coach::recommend(row))
            }
        };
        if let Some(advice) = recommendation {
            return Some(Self {
                rarities: rarities(row),
                banner: false,
                damage: None,
                bonuses: bonuses(row),
                pair: advice.pair,
                hero,
                rank,
                chapter,
                kind: advice.kind,
                title: advice.title,
                detail: advice.detail,
                highlight: true,
            });
        }
        let talent = !blocked
            && (row.get("skill_menu").and_then(|v| v.as_u64()) == Some(1)
                || row.get("selection_kind").and_then(|v| v.as_str()) == Some("talent"));
        if skills.contains(&"Virtuoso") && talent {
            let rank = coach::hero_rank(row, "PIPER");
            let mut targets: Vec<_> = coach::TARGETS
                .into_iter()
                .filter(|n| coach::eligible(n, &skills, rank))
                .collect();
            targets.sort_by_key(|n| std::cmp::Reverse(coach::priority(n, &skills).0));
            if !targets.is_empty() {
                return Some(Self {
                    rarities: Vec::new(),
                    banner: false,
                    damage: None,
                    bonuses: bonuses(row),
                    pair: None,
                    hero,
                    rank,
                    chapter,
                    kind: AdviceKind::Info,
                    title: "Virtuoso  ·  Look for".into(),
                    detail: targets[..targets.len().min(3)].join("  /  "),
                    highlight: true,
                });
            }
        }
        if talent && let Some(pair) = crate::heroes::tied_pair(row) {
            let detail = format!("{}  /  {}", pair[0].name, pair[1].name);
            return Some(Self {
                rarities: rarities(row),
                banner: false,
                damage: None,
                bonuses: bonuses(row),
                pair: Some(pair),
                hero,
                rank,
                chapter,
                kind: AdviceKind::Equal,
                title: "Equal picks".into(),
                detail,
                highlight: false,
            });
        }
        if !blocked
            && !talent
            && let Some(rarities) = crate::item_coach::available_items(row)
        {
            let detail = rarities
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(" / ");
            return Some(Self {
                rarities,
                banner: false,
                damage: None,
                bonuses: bonuses(row),
                pair: None,
                hero,
                rank,
                chapter,
                kind: AdviceKind::Available,
                title: "Items".into(),
                detail,
                highlight: false,
            });
        }
        let (title, detail) = if talent {
            ("No suggestion · Talent selection".into(), String::new())
        } else if !blocked && row.get("shop").and_then(|v| v.as_u64()) == Some(1) {
            ("Sandman’s shop".into(), String::new())
        } else {
            (String::new(), String::new())
        };
        Some(Self {
            rarities: Vec::new(),
            banner: false,
            damage: None,
            bonuses: bonuses(row),
            pair: None,
            hero,
            rank,
            chapter,
            kind: AdviceKind::Info,
            title,
            detail,
            highlight: false,
        })
    }
}

pub(crate) fn advice(snapshot: &Snapshot) -> Option<(String, String)> {
    let panel = Panel::content(snapshot)?;
    (panel.highlight || panel.kind == AdviceKind::Equal).then_some((panel.title, panel.detail))
}

pub struct Renderer {
    icons: icons::Icons,
    fonts: Fonts,
    scale: f32,
}

type Color = [u8; 3];
const WHITE: Color = [255, 244, 217];
const MUTED: Color = [232, 217, 188];
const RARE: Color = [114, 204, 248];
const GOLD: Color = [255, 222, 159];
const MINT: Color = [116, 230, 193];
const BACKGROUND_ALPHA: u8 = 204; // 80% opacity.

impl Renderer {
    pub fn new(width: u16, font: Option<&Path>) -> Result<Self> {
        Ok(Self {
            icons: Default::default(),
            fonts: Fonts::load(font)?,
            scale: (width as f32 / 1920.).clamp(0.85, 2.5),
        })
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn settings_example(icons: &mut icons::Icons) -> Result<RgbaImage> {
        let mut renderer = Self {
            icons: Default::default(),
            fonts: Fonts::preview()?,
            scale: 2.,
        };
        std::mem::swap(&mut renderer.icons, icons);
        let image = renderer.draw(&Panel {
            kind: AdviceKind::Suggested,
            hero: "Pied Piper".into(),
            chapter: Some(2),
            rank: Some(9),
            title: "Grand Finale".into(),
            detail: "Explode when Special ends".into(),
            highlight: true,
            ..Default::default()
        });
        std::mem::swap(&mut renderer.icons, icons);
        Ok(image)
    }

    pub fn with_game(mut self, game: Option<&Path>) -> Self {
        if let Some(game) = game {
            self.icons = icons::Icons::load(game).unwrap_or_default();
        }
        self
    }

    fn layout(&mut self, width: u16, height: u16) -> placement::Placement {
        self.scale = placement::Placement::fit_scale(width, height, self.scale);
        placement::Placement::new(
            width,
            height,
            self.dimensions().0 as u16,
            self.px(cards::INFO_HEIGHT),
            self.px(18),
        )
    }

    fn dimensions(&self) -> (u32, u32) {
        (self.px(cards::MAX_SIZE.0), self.px(cards::MAX_SIZE.1))
    }

    fn px(&self, n: u32) -> u32 {
        (n as f32 * self.scale).round() as u32
    }

    fn body(&self) -> typography::Face<'_> {
        self.fonts.body(self.scale)
    }
    fn heading(&self) -> typography::Face<'_> {
        self.fonts.heading(self.scale)
    }

    fn divider(&self, img: &mut RgbaImage, y: u32) {
        let inset = self.px(cards::INSET);
        for x in inset..img.width() - inset {
            img.put_pixel(x, self.px(y), Rgba([166, 139, 92, 255]));
        }
    }

    fn detail_face(&self, highlight: bool) -> typography::Face<'_> {
        if highlight {
            self.body()
        } else {
            self.heading()
        }
    }

    fn frame(&mut self, panel: &Panel, width: u32, body: u32) -> RgbaImage {
        let mut img = self.background(width, panel.info_height() + body);
        if body > 0 {
            self.divider(&mut img, panel.info_height());
        }
        self.info(&mut img, panel, width);
        if let Some(damage) = &panel.damage {
            self.draw_damage(&mut img, panel, damage, width);
        }
        img
    }

    fn draw(&mut self, panel: &Panel) -> RgbaImage {
        self.draw_with_lift(panel).0
    }

    fn draw_with_lift(&mut self, panel: &Panel) -> (RgbaImage, u16) {
        if panel.banner {
            let font = self.heading();
            let width = font
                .measure(&panel.title, 21.)
                .max(font.measure(&panel.detail, 13.))
                .ceil() as u32
                + 2 * cards::INSET;
            let width = width.max(self.info_width(panel));
            let mut img = self.background(width, panel.info_height());
            font.centered(&mut img, (width / 2, 28), 21., GOLD, &panel.title);
            if !panel.detail.is_empty() {
                font.centered(&mut img, (width / 2, 49), 13., WHITE, &panel.detail);
            }
            if let Some(damage) = &panel.damage {
                self.draw_damage(&mut img, panel, damage, width);
            }
            return (img, 0);
        }
        let wording = panel.wording();
        if let Some(cards) = self.cards(panel, &wording) {
            return (cards, 0);
        }
        if panel.title.is_empty() {
            return (self.frame(panel, self.info_width(panel), 0), 0);
        }
        let Wording {
            accent,
            heading: caption,
            name: title,
            reason,
        } = wording;
        let show_tag = !caption.is_empty();
        let top = panel.info_height();
        let offset = if show_tag { cards::HEADER } else { 0 };
        let x = cards::INSET;
        let detail = self.detail_face(panel.highlight);
        let mut content = self
            .heading()
            .measure(title, 18.)
            .max(self.heading().measure(&caption, 13.));
        let single = panel.highlight && panel.kind != AdviceKind::Equal && !reason.contains(" / ");
        if !single {
            content = content.max(detail.measure(reason, 13.));
        }
        let outer = self
            .info_width(panel)
            .max((content.ceil() as u32).clamp(192, 304) + 2 * x);
        let width = outer - 2 * x;
        let wrap = detail.split_hint(reason, width);
        let extra = if wrap.is_some() { 16 } else { 0 };
        let mut img = self.frame(panel, outer, 56 + offset + extra);
        let lift = img.height() - self.px(top + 56 + offset);
        if show_tag {
            self.heading()
                .centered(&mut img, (outer / 2, top + 19), 13., accent, &caption);
        }
        let y = top + offset;
        let baseline = if reason.is_empty() { y + 34 } else { y + 23 };
        let center = outer / 2;
        self.heading().centered_in(
            &mut img,
            (center, baseline),
            width,
            18.,
            if panel.highlight && !show_tag {
                accent
            } else {
                WHITE
            },
            title,
        );
        let detail = self.detail_face(panel.highlight);
        let (first, second) = wrap.map_or((reason, None), |(a, b)| (a, Some(b)));
        detail.centered_in(&mut img, (center, y + 44), width, 13., MUTED, first);
        if let Some(line) = second {
            detail.centered_in(&mut img, (center, y + 60), width, 13., MUTED, line);
        }
        (img, lift as u16)
    }

    pub fn preview(&mut self, snapshot: &Snapshot, path: &Path, choices: &[String]) -> Result<()> {
        let mut panel = Panel::from(snapshot).ok_or("Preview requires a fresh snapshot")?;
        if !choices.is_empty()
            && let Snapshot::Fresh(row) = snapshot
        {
            let picks = crate::items::rank(row, choices)?;
            panel.kind = AdviceKind::Preview;
            panel.highlight = true;
            panel.rarities = picks.iter().filter_map(|p| item_rarity(p.id)).collect();
            panel.pair = crate::item_coach::tied_cards(crate::items::top_choices(&picks));
            if let Some(best) = crate::items::winner(&picks) {
                panel.title = format!("Preview  ·  {}", crate::items::name(best.id));
                panel.detail =
                    crate::items::reward_amount(best.id).unwrap_or_else(|| best.reason.clone());
            } else {
                panel.title = "Preview  ·  Top choices tied".into();
                panel.detail = "No clear preference for this build".into();
            }
        }
        let mut out = std::fs::File::create_new(path)?;
        self.draw(&panel)
            .write_to(&mut out, image::ImageFormat::Png)?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub(crate) use x11::{independent, run};

#[cfg(any(target_os = "linux", windows))]
fn surface_pixels(image: &RgbaImage, transparent: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(image.len());
    for p in image.pixels() {
        let [r, g, b, a] = p.0;
        // X11 ARGB surfaces and Windows layered windows use premultiplied BGRA.
        let alpha = if transparent { a } else { 255 };
        let scale = |v: u8| ((u16::from(v) * u16::from(alpha) + 127) / 255) as u8;
        bytes.extend_from_slice(&[scale(b), scale(g), scale(r), alpha]);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_hourglass_prompt_only_during_opening_without_menu() {
        let base = serde_json::json!({"chapter":2,"bridge_provider":"native","play_ms":0,"paused":0,"shop":0});
        let prompt = |v: &serde_json::Value| hourglass_prompt(v.as_object().unwrap());
        assert_eq!(prompt(&base), Some("Check near Sandman"));
        let mut earned = base.clone();
        earned["last_map_hourglass_time_ratio"] = 0.2323.into();
        assert_eq!(prompt(&earned), Some("Check near Sandman"));
        earned["is_in_safe_zone"] = 0.into();
        assert_eq!(prompt(&earned), None);
        for (k, v) in [
            ("chapter", 0.into()),
            ("shop", 1.into()),
            ("play_ms", 12000.into()),
            ("recording_hide_hourglass", true.into()),
            ("hourglass_used", true.into()),
            ("last_map_hourglass_time_ratio", 0.into()),
            ("paused", 1.into()),
        ] {
            let mut r = base.clone();
            r[k] = v;
            assert_eq!(prompt(&r), None, "{k}");
        }
    }

    #[test]
    fn hourglass_reminder_is_only_for_an_unclaimed_timed_start() {
        use serde_json::json;
        let base = json!({"chapter":1, "is_in_safe_zone":1, "hourglass_used":false,
            "current_hourglass_time":1080});
        let snapshot = |extra: serde_json::Value| {
            let mut row = base.as_object().unwrap().clone();
            row.extend(extra.as_object().unwrap().clone());
            Snapshot::Fresh(row)
        };
        let reminder = |s: &Snapshot| Panel::from(s).unwrap().title == "Hourglass of Dreams";
        assert!(!reminder(&snapshot(json!({}))));
        let resumed = snapshot(json!({"last_map_hourglass_time_ratio":0.12}));
        assert!(reminder(&resumed));
        let panel = Panel::from(&resumed).unwrap();
        assert_eq!(panel.wording().accent, RARE);
        assert_eq!(panel.wording().heading, "COLLECT REWARDS");
        assert_eq!(
            icons::catalog()["Hourglass of Dreams"],
            "BookMenu/Tuto/UI_TutoPic_Hourglass_01"
        );
        assert!(advice(&resumed).is_none());
        for chapter in 1..=3 {
            assert!(reminder(&snapshot(
                json!({"chapter":chapter, "previous_hourglass_time":89.4})
            )));
        }
        for mut extra in [
            json!({"chapter":0}),
            json!({"is_in_safe_zone":0}),
            json!({"is_in_boss_fighting":1}),
            json!({"hourglass_used":true}),
            json!({"run_modifiers":"NoBossTimer"}),
            json!({"selection_blocked":true}),
            json!({"selection_screen":"InventoryMenu"}),
            json!({"skill_menu":1}),
            json!({"shop":1}),
            json!({"item_menu":1}),
            json!({"buddy_status":"victory"}),
            json!({"last_map_hourglass_time_ratio":0}),
            json!({"last_map_hourglass_time_ratio":1.1}),
        ] {
            extra["previous_hourglass_time"] = json!(135);
            assert!(!reminder(&snapshot(extra.clone())), "{extra}");
        }
    }

    #[test]
    fn single_hints_grow_upward_without_moving_the_bottom_edge() {
        let font = Path::new("data/germania-one/GermaniaOne-Regular.ttf");
        for (width, height) in [(1280, 800), (1920, 1080), (3840, 2160)] {
            let mut r = Renderer::new(width, Some(font)).unwrap();
            let mut layout = r.layout(width, height);
            let mut panel = Panel {
                kind: AdviceKind::Info,
                title: "Rosina".into(),
                hero: "Pied Piper".into(),
                chapter: Some(1),
                detail: "Take Shield".into(),
                highlight: true,
                ..Default::default()
            };
            let (short, lift) = r.draw_with_lift(&panel);
            assert_eq!(lift, 0);
            let anchor = layout.default;
            let (left, top) = layout.visible(anchor, short.height() as u16);
            panel.detail = "Red grants Strength for 90s · Blue grants Shield".into();
            assert_eq!(
                r.body().split_hint(&panel.detail, 192),
                Some(("Red grants Strength for 90s", "Blue grants Shield"))
            );
            let (long, lift) = r.draw_with_lift(&panel);
            layout.lift = lift;
            let (x, y) = layout.visible(anchor, long.height() as u16);
            assert_eq!((x, long.width()), (left, short.width()));
            assert!(y < top);
            assert_eq!(top + short.height() as i32, y + long.height() as i32);
            assert_eq!(layout.visible((x, 0), long.height() as u16).1, 0);
        }
    }

    #[test]
    fn iconless_suggestions_center_name_and_each_wrapped_line() {
        let font = Path::new("data/germania-one/GermaniaOne-Regular.ttf");
        for width in [1280, 1920, 3840] {
            let mut r = Renderer::new(width, Some(font)).unwrap();
            let panel = Panel {
                kind: AdviceKind::Suggested,
                title: "Virtuoso".into(),
                detail: "Keep a spare Dash charge and gain extra movement speed after attacking"
                    .into(),
                highlight: true,
                ..Panel::default()
            };
            let img = r.draw(&panel);
            let y = panel.info_height() + cards::HEADER;
            // Sample the body of each line, clear of adjacent descenders.
            for (top, bottom) in [(10, 23), (34, 44), (50, 60)] {
                let rows = r.px(y + top)..r.px(y + bottom);
                let xs = img
                    .enumerate_pixels()
                    .filter(|(_, row, p)| rows.contains(row) && p.0[0] > 190 && p.0[2] > 140)
                    .map(|(x, _, _)| x);
                let left = xs.clone().min().unwrap();
                let right = xs.max().unwrap();
                assert!(
                    (left + right).abs_diff(img.width()) <= r.px(7),
                    "{width} {top} {left} {right} img {}",
                    img.width()
                );
            }
        }
    }

    #[test]
    fn rerolls_keep_their_action_color_and_fallback_card_without_art() {
        let font =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("data/germania-one/GermaniaOne-Regular.ttf");
        for (tag, expected) in [("Reroll", "REROLL"), ("Reroll if free", "REROLL IF FREE")] {
            let panel = Panel {
                kind: AdviceKind::Reroll,
                title: format!("{tag} · Or keep Stick Twirl"),
                highlight: true,
                ..Panel::default()
            };
            let wording = panel.wording();
            assert_eq!(wording.heading, expected);
            assert_eq!(wording.accent, RARE);
            assert_eq!(icons::icon_name(wording.name), "Stick Twirl");
            let mut r = Renderer::new(1920, Some(&font)).unwrap();
            let img = r.draw(&panel);
            assert!(img.pixels().any(|pixel| pixel.0[..3] == RARE));
        }
    }

    #[test]
    fn equal_picks_fit_content_and_share_divider_margins() {
        let row = serde_json::json!({"hero_name":"Sun Wukong","hero_rank":4,"chapter":0,"dealt_power":1176});
        let mut panel = Panel::from(&Snapshot::Fresh(row.as_object().unwrap().clone())).unwrap();
        panel.kind = AdviceKind::Equal;
        panel.title = "Equal picks".into();
        panel.pair = Some([
            coach::Card::new("Airbender", "Power talent"),
            coach::Card::new("Ringing Beads", "Attack talent"),
        ]);
        let font =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("data/germania-one/GermaniaOne-Regular.ttf");
        for width in [1280, 1920, 3840] {
            let mut r = Renderer::new(width, Some(&font)).unwrap();
            let img = r.draw(&panel);
            assert!(img.width() < r.px(cards::MAX_SIZE.0));
            let inset = r.px(cards::INSET);
            for y in [panel.base_height(), panel.info_height()] {
                let line = img.rows().nth(r.px(y) as usize).unwrap();
                let opaque: Vec<_> = line
                    .enumerate()
                    .filter_map(|(i, p)| (p[3] == 255).then_some(i as u32))
                    .collect();
                assert_eq!(opaque, (inset..img.width() - inset).collect::<Vec<_>>());
            }
            assert!(
                img.rows()
                    .take(r.px(8) as usize)
                    .flatten()
                    .all(|p| p[3] <= BACKGROUND_ALPHA)
            );
        }
    }

    #[test]
    fn only_rank_verified_open_chests() {
        let mut row = serde_json::json!({
            "selection_screen":"SelectionMenu","item_menu":1,"selection_kind":"item_or_reward",
            "stock_sources":"owner_resource|owner_resource|owner_resource","rerolls":2,
        });
        let title = |v: &serde_json::Value| {
            Panel::from(&Snapshot::Fresh(v.as_object().unwrap().clone()))
                .unwrap()
                .title
        };
        for (ids, expected) in [
            (
                "Defense_To_Damage|Increase_Damage_To_Boss_And_Ignore_Resistance|Healing_Effect",
                "Pick 2  ·  Voodoo Doll",
            ),
            (
                "Gain_Shield_From_Orbs|Increase_Shield|Spawn_Consumables",
                "Pick 2  ·  Fairy Dust",
            ),
            (
                "Reduce_All_DS_Price|Damage_Per_Vitality|Dash_Crit_Chance",
                "Pick 1  ·  Dreamcatcher",
            ),
            (
                "Healing_Effect|Armor_Per_Object|Collection_To_Damage",
                "Pick 3  ·  Cryptic Prophecy",
            ),
        ] {
            row["stock_probe"] = serde_json::json!(ids);
            assert_eq!(title(&row), expected);
        }
        for (key, value) in [
            (
                "stock_sources",
                serde_json::json!("owner_resource|unknown|owner_resource"),
            ),
            (
                "stock_probe",
                serde_json::json!("Healing_Effect|?|Armor_Per_Object"),
            ),
            (
                "stock_probe",
                serde_json::json!("Healing_Effect|Healing_Effect|Armor_Per_Object"),
            ),
            ("selection_blocked", serde_json::json!(true)),
            ("shop", serde_json::json!(1)),
            ("item_menu", serde_json::json!(0)),
            ("selection_screen", serde_json::json!("SandmanMenu")),
        ] {
            let mut other = row.clone();
            other[key] = value;
            assert!(!title(&other).starts_with("Pick "), "{key}");
        }
    }

    #[test]
    fn recognized_chest_without_a_complete_ranking() {
        let row = serde_json::json!({"selection_screen":"SelectionMenu","item_menu":1,
            "selection_kind":"item_or_reward","stock_sources":"owner_resource|owner_resource|owner_resource",
            "stock_probe":"AP_For_Dream_Shards_Stack|Copy_Card|Reduce_CD_And_Buff_Ultimate"});
        let panel = Panel::from(&Snapshot::Fresh(row.as_object().unwrap().clone())).unwrap();
        assert!(!panel.highlight);
        assert_eq!(panel.wording().heading, "AVAILABLE");
        assert_eq!(panel.detail, "Golden Egg / Joker Card / Raven Eye");
    }

    #[test]
    fn tied_talents_show_names_without_a_pick() {
        let mut row = serde_json::json!({"hero_name":"Juliet","skill_menu":1,"talent_stage":"level_up",
            "held_talents":"Skill Controller Attack Controller Burst","offer_count":2,
            "offer_1":"Skill Controller Passive More Ammo","offer_2":"Skill Controller Defense Ricochet",
            "offer_tier_1":0,"offer_tier_2":0});
        let panel = |r: &serde_json::Value| {
            Panel::from(&Snapshot::Fresh(r.as_object().unwrap().clone())).unwrap()
        };
        let burst = panel(&row);
        assert_eq!(burst.wording().heading, "SUGGESTED");
        assert!(burst.highlight && burst.title.contains("Large Chambers"));
        row["held_talents"] = serde_json::json!("");
        let tie = panel(&row);
        assert_eq!(tie.wording().heading, "EQUAL PICKS");
        assert_eq!(tie.detail, "Large Chambers  /  Bullet Ballet");
        assert!(!tie.highlight);
        assert_eq!(
            advice(&Snapshot::Fresh(row.as_object().unwrap().clone())),
            Some((tie.title.clone(), tie.detail.clone()))
        );
        let [first, second] = tie.pair.unwrap();
        assert_eq!(first.name, "Large Chambers");
        assert_eq!(second.name, "Bullet Ballet");
        assert!(
            !first.reason.contains("Higher rarity") && !second.reason.contains("Higher rarity")
        );
        row["offer_2"] = serde_json::json!("Unknown");
        assert!(panel(&row).title.contains("No suggestion"));
    }

    #[test]
    fn choice_headers_keep_actions_and_slots_without_artwork() {
        for (ids, stars, heading, name) in [
            (
                "Power_Up_Astral_Reroll_Medium|Power_Up_Astral_Upgrade_Talents_Medium",
                2,
                "SUGGESTED",
                "Vision of Enlightenment",
            ),
            (
                "Power_Up_Grimoire_Armor_Medium|Power_Up_Grimoire_Damage_Medium",
                2,
                "SUGGESTED",
                "Chapter on Protection",
            ),
            (
                "Damage_Per_Vitality|Reduce_All_DS_Price",
                2,
                "SUGGESTED · SLOT 2",
                "Dreamcatcher",
            ),
            ("Curse_Lose_Life_Gain_Damage", 0, "SKIP", "Mad Hat"),
            (
                "Curse_Lose_Life_Gain_Damage",
                1,
                "CONSIDER A REROLL",
                "Mad Hat",
            ),
        ] {
            let row = serde_json::json!({"selection_screen":"SelectionMenu","item_menu":1,
                "selection_kind":"item_or_reward","rerolls":stars,"revives":0,
                "hp":90,"max_hp":100,"stock_probe":ids,
                "stock_sources":vec!["owner_resource";ids.split('|').count()].join("|")});
            let panel = Panel::from(&Snapshot::Fresh(row.as_object().unwrap().clone())).unwrap();
            let text = panel.wording();
            assert_eq!(text.heading, heading, "{ids}");
            assert_eq!(
                text.accent,
                if heading.contains("REROLL") {
                    RARE
                } else {
                    GOLD
                }
            );
            assert_eq!(text.name, name);
            let font = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("data/germania-one/GermaniaOne-Regular.ttf");
            let mut renderer = Renderer::new(1280, Some(&font)).unwrap();
            assert!(renderer.cards(&panel, &text).is_none());
            assert!(renderer.draw(&panel).width() <= renderer.dimensions().0);
        }
    }

    #[test]
    fn variable_chests_and_room_rewards() {
        use serde_json::json;
        let title = |ids: &str| {
            let count = ids.split('|').count();
            let row = json!({
                "selection_screen":"SelectionMenu","item_menu":1,"selection_kind":"item_or_reward",
                "stock_sources":vec!["owner_resource";count].join("|"),"stock_probe":ids,
                "hp":90,"max_hp":100,"rerolls":2,
            });
            Panel::from(&Snapshot::Fresh(row.as_object().unwrap().clone()))
                .unwrap()
                .title
        };
        assert_eq!(
            title("Damage_Per_Vitality|Reduce_All_DS_Price"),
            "Pick 2  ·  Dreamcatcher"
        );
        assert_eq!(
            title("Damage_Per_Vitality|Dash_Crit_Chance|Healing_Effect|Reduce_All_DS_Price"),
            "Pick 4  ·  Dreamcatcher"
        );
        assert_eq!(
            title("Power_Up_Grimoire_Armor_Medium|Power_Up_Grimoire_Damage_Medium"),
            "Grimoire · Chapter on War"
        );
        assert_eq!(
            title("Power_Up_Astral_Reroll_Medium|Power_Up_Astral_Upgrade_Talents_Medium"),
            "Astral · Vision of Enlightenment"
        );
        for ids in [
            "Power_Up_Grimoire_Armor_Medium|Power_Up_Grimoire_Damage_Low",
            "Power_Up_Astral_Reroll_Medium|Power_Up_Grimoire_Damage_Medium",
            "Power_Up_Astral_Reroll_Medium|Reduce_All_DS_Price",
            "Healing_Effect|Armor_Per_Object;Reduce_All_DS_Price",
        ] {
            let heading = title(ids);
            assert!(
                ![
                    "Pick ",
                    "Grimoire · Chapter",
                    "Astral · Vision",
                    "Item targets"
                ]
                .iter()
                .any(|label| heading.starts_with(label)),
                "{heading}"
            );
        }
    }

    #[test]
    fn situational_stats_are_bounded_and_do_not_replace_choices() {
        let mut row = serde_json::json!({"hero_name":"Juliet","hero_rank":4,"level":7,"hp":70,"armor":22,
            "crit_chance":0.2,"crit_chance_secondary":0.0,"power_cooldown_multiplier":1.0,
            "cooldown_reduction_dash":0.0,"crit_chance_primary":0.0001});
        let panel = |r: &serde_json::Value| {
            Panel::from(&Snapshot::Fresh(r.as_object().unwrap().clone())).unwrap()
        };
        let idle = panel(&row);
        assert_eq!(idle.rank, Some(4));
        assert_eq!(idle.chapter, None);
        row["chapter"] = 0.into();
        assert_eq!(panel(&row).chapter, Some(1));
        row["chapter"] = 1.into();
        assert_eq!(panel(&row).chapter, Some(2));
        assert!(idle.title.is_empty() && idle.detail.is_empty() && idle.bonuses.is_empty());
        row["crit_chance_secondary"] = serde_json::json!(0.4);
        row["special_cooldown_multiplier"] = serde_json::json!(0.75);
        row["cooldown_reduction_dash"] = serde_json::json!(0.9);
        let active = panel(&row);
        assert_eq!(
            active.bonuses[0],
            ("Special crit chance".into(), "+40%".into())
        );
        assert_eq!(
            active.bonuses[1],
            ("Special cooldown".into(), "-25%".into())
        );
        assert_eq!(active.bonuses.len(), 2);
        row["skill_menu"] = 1.into();
        let selection = panel(&row);
        assert!(selection.title.contains("Talent selection"));
        assert_eq!(selection.chapter, Some(2));
        assert_eq!(selection.info_height(), active.info_height());
    }

    #[test]
    fn virtuoso_targets_never_replace_a_level_ten_upgrade() {
        let mut row = serde_json::json!({"hero_name":"Pied Piper","hero_rank":9,"level":10,
            "skill_menu":1,"talent_stage":"level_up","talent_count":9,
            "held_talents":"Skill Controller Attack Move Speed | Skill Controller Ultimate Power 2",
            "offer_count":2,"offer_source":"tier_inference",
            "offer_1":"Skill Controller Ultimate 2 Explosion","offer_tier_1":0,
            "offer_2":"Skill Controller Ultimate 2 Upgrade 2","offer_tier_2":0});
        let read = |r: &serde_json::Value| Panel::for_row(r.as_object().unwrap()).unwrap();
        let panel = read(&row);
        assert_eq!(panel.wording().heading, "AVAILABLE");
        assert_eq!(
            panel.pair.unwrap().map(|c| c.name),
            ["Vermin Massacre", "Rat King"]
        );
        for (field, invalid) in [
            ("offer_2", serde_json::json!("Ultimate2Upgrade1")),
            ("offer_2", serde_json::json!("Ultimate1Upgrade2")),
            ("offer_2", serde_json::json!("Unknown")),
            ("offer_count", 1.into()),
            ("hero_rank", serde_json::Value::Null),
            (
                "held_talents",
                serde_json::json!("AttackMoveSpeed|UltimatePower2|UltimatePower1"),
            ),
        ] {
            let original = row[field].take();
            row[field] = invalid;
            let panel = read(&row);
            assert!(panel.pair.is_none());
            assert_eq!(panel.title, "Ultimate upgrade");
            row[field] = original;
        }
    }

    #[test]
    fn ultimate_cards_follow_offer_order_and_rank_without_ranking() {
        let mut row = serde_json::json!({"hero_name":"Juliet","hero_rank":6,"level":5,
            "skill_menu":1,"talent_stage":"ultimate","offer_count":2,
            "offer_1":"Skill Controller Ultimate Power 2","offer_tier_1":4,
            "offer_2":"Skill Controller Ultimate Power 1","offer_tier_2":4});
        let read = |r: &serde_json::Value| {
            Panel::from(&Snapshot::Fresh(r.as_object().unwrap().clone())).unwrap()
        };
        let panel = read(&row);
        assert_eq!(panel.wording().heading, "AVAILABLE");
        let [first, second] = panel.pair.unwrap();
        assert_eq!(first.name, "Poison Flask");
        assert_eq!(second.name, "Wild Waltz");
        assert!(first.reason.is_empty() && second.reason.is_empty());
        row["hero_rank"] = 5.into();
        let single = read(&row);
        assert!(single.pair.is_none());
        let text = single.wording();
        assert_eq!(text.heading, "AVAILABLE");
        assert_eq!(text.name, "Wild Waltz");
        assert!(text.reason.is_empty());
        let rank_only = read(&serde_json::json!({"hero_name":"Juliet","hero_rank":5,
            "level":5,"talent_count":4,"skill_menu":1}));
        assert_eq!(rank_only.wording().heading, "UNLOCKED");
        assert_eq!(rank_only.wording().name, "Wild Waltz");
        assert!(rank_only.wording().reason.is_empty());
    }

    #[test]
    fn labels_follow_the_current_offer_including_rerolls() {
        let mut row = serde_json::json!({"skill_menu":1,"hero_name":"Pied Piper","offer_count":2,
            "offer_1":"SecondaryDOT","offer_tier_1":1,"offer_2":"TraitBigPets","offer_tier_2":0});
        let read = |r: &serde_json::Value| rarities(r.as_object().unwrap());
        assert_eq!(
            read(&row),
            [("Acoustic Pulses", "Rare"), ("Giant Rats", "Common")]
        );
        row["offer_1"] = "SecondaryExplosiveZone".into();
        row["offer_tier_1"] = 3.into();
        row["offer_tier_2"] = 99.into();
        assert_eq!(read(&row), [("Grand Finale", "Legendary")]);
        row["skill_menu"] = 0.into();
        assert!(read(&row).is_empty());
        assert_eq!(
            item_rarity("Damage_Special"),
            Some(("Jack of Diamonds Card", "Rare"))
        );
    }

    #[test]
    fn piper_tie_keeps_reasons_in_offer_order_until_reroll() {
        let mut row = serde_json::json!({"skill_menu":1,"held_talents":"AttackMoveSpeed",
            "offer_count":2,"offer_1":"SecondaryDOT","offer_2":"TraitBigPets","offer_tier_1":0,"offer_tier_2":0});
        let panel = |r: &serde_json::Value| {
            Panel::from(&Snapshot::Fresh(r.as_object().unwrap().clone())).unwrap()
        };
        assert_eq!(panel(&row).wording().heading, "EQUAL PICKS");
        let [left, right] = panel(&row).pair.unwrap();
        assert_eq!(left.name, "Acoustic Pulses");
        assert!(left.reason.contains("Special"));
        assert_eq!(right.name, "Giant Rats");
        assert!(right.reason.contains("rats"));
        row["offer_count"] = 3.into();
        row["offer_3"] = "DefenseSpawnPets".into();
        row["offer_tier_3"] = 2.into();
        let three = panel(&row);
        assert!(three.pair.is_none());
        assert_eq!(
            three.detail,
            "Acoustic Pulses  /  Giant Rats  /  Invasive Blast"
        );
        row["offer_count"] = 2.into();
        row["offer_2"] = "SecondaryExplosiveZone".into();
        let pick = panel(&row);
        assert!(pick.pair.is_none());
        assert!(pick.title.contains("Grand Finale"));
        row["skill_menu"] = 0.into();
        assert!(panel(&row).title.is_empty());
    }

    #[test]
    fn result_banners_replace_run_data_without_becoming_advice() {
        for (status, title) in [
            ("victory", "Victory"),
            ("defeat", "Defeat"),
            ("finished", "Run complete"),
            ("ready", "Ravenswatch Buddy"),
        ] {
            let row = serde_json::json!({"buddy_status":status,"chapter":2,"dealt_power":9000,"hero_name":"Merlin"});
            let snap = Snapshot::Fresh(row.as_object().unwrap().clone());
            let panel = Panel::from(&snap).unwrap();
            assert!(panel.banner && panel.chapter.is_none() && panel.damage.is_none());
            assert_eq!(panel.title, title);
            assert!(advice(&snap).is_none());
        }
    }

    #[test]
    fn hide_inactive_and_stale() {
        for s in [
            Snapshot::Stale,
            Snapshot::Inactive,
            Snapshot::Missing,
            Snapshot::Invalid,
            Snapshot::Future,
        ] {
            assert!(Panel::from(&s).is_none());
        }
    }
}
