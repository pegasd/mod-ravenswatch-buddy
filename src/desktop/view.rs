mod bridge;
mod build;
mod challenges;
mod commands;
mod header;
pub(super) use header::Help;
mod stats;
use super::{
    App, Connection, Request, Tab,
    input::Input,
    review::{self, Kind, Run, clock, hero, num, text},
    source::{ALL_DEVICES, Source},
};
use crate::{coach::Row, combat, items};
use eframe::egui::{Frame, *};
use serde_json::Value;
use std::{sync::Arc, time::Instant};

const SECTION_SIZE: f32 = 20.;
const BG: Color32 = Color32::from_rgb(19, 19, 25);
const INK: Color32 = Color32::from_rgb(29, 28, 34);
const PANEL: Color32 = Color32::from_rgb(37, 34, 37);
const EDGE: Color32 = Color32::from_rgb(82, 68, 55);
const GOLD: Color32 = Color32::from_rgb(234, 187, 110);
const PAPER: Color32 = Color32::from_rgb(248, 231, 198);
const DUST: Color32 = Color32::from_rgb(182, 170, 155);
const MINT: Color32 = Color32::from_rgb(117, 205, 177);
const RED: Color32 = Color32::from_rgb(239, 131, 109);
const ICE: Color32 = Color32::from_rgb(126, 199, 232);
const VIOLET: Color32 = Color32::from_rgb(200, 158, 228);

fn chapter_label(chapter: u64) -> String {
    if chapter == 3 {
        "Epilogue".into()
    } else {
        format!("Chapter {}", chapter.saturating_add(1))
    }
}

fn face(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Chronicle".into()))
}
fn title(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).font(face(size)).color(PAPER)
}
fn small(s: impl Into<String>) -> RichText {
    RichText::new(s).size(12.).color(DUST)
}
fn input_box(ui: &mut Ui, value: &mut String, hint: &str, reserve: f32) -> Response {
    ui.add_sized(
        [ui.available_width() - reserve, 26.],
        TextEdit::singleline(value)
            .hint_text(hint)
            .vertical_align(Align::Center)
            .margin(Margin::symmetric(7, 2)),
    )
}

fn compact(ctx: &Context) -> bool {
    ctx.content_rect().height() < 840.
}

fn paper(ctx: &Context) -> Frame {
    Frame::new()
        .fill(PANEL)
        .inner_margin(Margin::symmetric(14, if compact(ctx) { 8 } else { 14 }))
        .stroke(Stroke::new(1_f32, EDGE))
        .corner_radius(3)
}
fn color(tier: &str) -> Color32 {
    match tier {
        "Rare" => ICE,
        "Epic" => VIOLET,
        "Legendary" | "Ultimate" => GOLD,
        "Cursed" => RED,
        _ => PAPER,
    }
}
fn pin(k: Kind) -> Color32 {
    match k {
        Kind::Chapter | Kind::Result => GOLD,
        Kind::Level | Kind::Boss => PAPER,
        Kind::Item => MINT,
        Kind::Choice => VIOLET,
        Kind::Loss => RED,
        Kind::Gap => DUST,
        Kind::Talent => ICE,
    }
}
fn diamond(p: &Painter, c: Pos2, r: f32, fill: Color32, border: Color32) {
    p.add(Shape::convex_polygon(
        vec![
            c - vec2(0., r),
            c + vec2(r, 0.),
            c + vec2(0., r),
            c - vec2(r, 0.),
        ],
        fill,
        Stroke::new(1_f32, border),
    ));
}
fn crest(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(48., 42.), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    for sign in [-1., 1.] {
        for i in 0..3 {
            let d = i as f32 * 5.;
            p.add(Shape::convex_polygon(
                vec![
                    c + vec2(sign * 4., d),
                    c + vec2(sign * (23. - d * 0.55), d - 14.),
                    c + vec2(sign * (17. - d * 0.55), d - 5.),
                ],
                GOLD,
                Stroke::NONE,
            ));
        }
    }
    diamond(p, c, 11., BG, GOLD);
    diamond(p, c, 5., GOLD, GOLD);
}
fn section(ui: &mut Ui, name: &str, count: Option<usize>) {
    ui.horizontal(|ui| {
        ui.label(title(name, SECTION_SIZE).color(GOLD));
        if let Some(n) = count {
            ui.label(small(n.to_string()));
        }
        let (r, _) =
            ui.allocate_exact_size(vec2(ui.available_width().max(0.), 10.), Sense::hover());
        if r.width() > 10. {
            ui.painter()
                .hline(r.x_range(), r.center().y, Stroke::new(1_f32, EDGE));
            diamond(
                ui.painter(),
                r.right_center() - vec2(4., 0.),
                3.,
                EDGE,
                GOLD,
            );
        }
    });
    ui.add_space(5.);
}
pub fn style(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Germania".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../data/germania-one/GermaniaOne-Regular.ttf"
        ))),
    );
    let mut family = vec!["Germania".into()];
    family.extend(fonts.families[&FontFamily::Proportional].clone());
    fonts
        .families
        .insert(FontFamily::Name("Chronicle".into()), family);
    ctx.set_fonts(fonts);
    let mut v = Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = INK;
    v.override_text_color = Some(PAPER);
    v.selection.bg_fill = EDGE;
    v.selection.stroke = Stroke::new(1_f32, GOLD);
    v.extreme_bg_color = BG;
    v.widgets.inactive.weak_bg_fill = PANEL;
    v.widgets.hovered.weak_bg_fill = EDGE;
    v.widgets.active.weak_bg_fill = EDGE;
    v.widgets.hovered.bg_stroke = Stroke::new(1_f32, GOLD);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(9., 7.);
        s.spacing.button_padding = vec2(11., 6.);
        s.animation_time = 0.1;
    });
}

fn recovery_badge(p: &Painter, c: Pos2, tint: Color32) {
    diamond(p, c, 19., BG, tint);
    let arc = (0..=32)
        .map(|step| c + Vec2::angled((-135.0 + 285.0 * step as f32 / 32.0).to_radians()) * 8.)
        .collect();
    p.add(Shape::line(arc, Stroke::new(2_f32, tint)));
    p.add(Shape::convex_polygon(
        vec![c + vec2(-9., -2.), c + vec2(-8., -10.), c + vec2(-1., -3.)],
        tint,
        Stroke::NONE,
    ));
}

fn badge(ui: &Ui, c: Pos2, name: &str, tint: Color32) {
    let p = ui.painter();
    diamond(p, c, 19., BG, tint);
    let initials: String = name
        .split_whitespace()
        .filter(|s| *s != "The")
        .take(2)
        .filter_map(|s| s.chars().next())
        .collect();
    p.text(c, Align2::CENTER_CENTER, initials, face(15.), tint);
}
fn result_color(s: &str) -> Color32 {
    match s {
        "Victory" | "Saved" => MINT,
        "Defeat" => RED,
        "Recovery" => VIOLET,
        _ => DUST,
    }
}
fn outcome(r: &Run) -> &str {
    if r.result == "Recovery" && !r.last().contains_key("hero_name") {
        "Previous profile"
    } else {
        hero(r.last())
    }
}

impl App {
    fn tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.selected = None;
            self.search.clear();
            self.starred = false;
            self.setting = 0;
            if tab == Tab::Options && self.src.configurable() && !self.editor.busy {
                self.editor = Default::default();
                self.request(Request::Bridge(None));
            }
        }
    }
    fn favorite(&mut self, run: &Run) {
        if run.favorite(&self.settings) {
            for id in &run.parts {
                self.settings.favorites.remove(id);
            }
        } else {
            self.settings.favorites.insert(run.id.clone());
        }
        self.request(Request::Favorites(self.settings.clone()));
    }
    fn list(&mut self, ctx: &Context, input: &Input) -> Option<Arc<Run>> {
        let mut pick = None;
        let w = if compact(ctx) {
            232.
        } else {
            (ctx.content_rect().width() * 0.209).clamp(232., 284.)
        };
        SidePanel::left("library")
            .resizable(false)
            .exact_width(w)
            .frame(Frame::new().fill(INK).inner_margin(11))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let hint = if self.src.all_devices {
                        "Hero, device or date"
                    } else {
                        "Search heroes or dates"
                    };
                    let r = input_box(ui, &mut self.search, hint, 42.);
                    if input.back {
                        r.surrender_focus();
                    }
                    if ui
                        .selectable_label(self.starred, RichText::new("★").color(GOLD))
                        .on_hover_text("Favorites only")
                        .clicked()
                    {
                        self.starred = !self.starred;
                    }
                });
                let term = self.search.to_lowercase();
                let list: Vec<_> = self
                    .records
                    .iter()
                    .filter(|r| {
                        r.save.is_some() == (self.tab == Tab::Saves)
                            && (!self.starred || r.favorite(&self.settings))
                            && (term.is_empty()
                                || (self.src.all_devices
                                    && r.devices().to_lowercase().contains(&term))
                                || format!(
                                    "{} {} {}",
                                    outcome(r),
                                    r.result,
                                    r.when.format("%Y-%m-%d")
                                )
                                .to_lowercase()
                                .contains(&term))
                    })
                    .cloned()
                    .collect();
                ui.label(small(format!("{}  /  NEWEST FIRST", list.len())));
                if list.is_empty() {
                    return;
                }
                let current = list
                    .iter()
                    .position(|r| self.matches(r))
                    .unwrap_or_default();
                let index = current
                    .saturating_add_signed(input.row as isize)
                    .min(list.len() - 1);
                if !self.matches(&list[index]) {
                    self.select(&list[index]);
                }
                if self.tab == Tab::Runs && (input.action || input.row != 0) {
                    self.challenge_focus = Some(Instant::now() + std::time::Duration::from_secs(4));
                } else if input.back
                    || input.step != 0
                    || input.accept
                    || input.inspect != [0, 0]
                    || self.controls.device == super::input::Device::Mouse
                {
                    self.challenge_focus = None;
                }
                pick = Some(list[index].clone());
                ScrollArea::vertical()
                    .id_salt(("entries", self.tab == Tab::Runs))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for r in &list {
                            let chosen = self.matches(r);
                            let (rect, response) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 76.),
                                Sense::click(),
                            );
                            if chosen && self.scroll {
                                response.scroll_to_me(Some(Align::Center));
                                self.scroll = false;
                            }
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let star = r.favorite(&self.settings);
                            let p = ui.painter();
                            let bg = if chosen {
                                Color32::from_rgb(63, 49, 39)
                            } else if response.hovered() {
                                PANEL
                            } else {
                                INK
                            };
                            p.rect_filled(rect, 3., bg);
                            if chosen {
                                p.rect_stroke(
                                    rect,
                                    3.,
                                    Stroke::new(1_f32, EDGE),
                                    StrokeKind::Inside,
                                );
                                p.vline(rect.left() + 1., rect.y_range(), Stroke::new(3_f32, GOLD));
                            }
                            let center = rect.left_center() + vec2(27., 0.);
                            let key = self.texture(ui, outcome(r), "@Portrait");
                            if r.result == "Recovery" && !r.last().contains_key("hero_name") {
                                recovery_badge(p, center, if chosen { GOLD } else { VIOLET });
                            } else if let Some(texture) = self.textures.get(&key) {
                                let area = Rect::from_center_size(center, Vec2::splat(44.));
                                p.image(
                                    texture.id(),
                                    area,
                                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                    Color32::WHITE,
                                );
                            } else {
                                badge(
                                    ui,
                                    rect.left_center() + vec2(27., 0.),
                                    outcome(r),
                                    if chosen { GOLD } else { DUST },
                                );
                            }
                            if star {
                                p.text(
                                    rect.right_top() + vec2(-5., 8.),
                                    Align2::RIGHT_TOP,
                                    "★",
                                    FontId::proportional(14.),
                                    GOLD,
                                );
                            }
                            let label = if r.save.is_none() {
                                format!("{}   ·   {}", r.result, clock(r.end()))
                            } else if r.result == "Recovery"
                                && let Some(ch) = num(r.last(), "chapter")
                            {
                                if ch == 3 {
                                    "Previous profile · Epilogue".into()
                                } else {
                                    format!("Previous profile · Ch. {}", ch.saturating_add(1))
                                }
                            } else if let Some(ch) = num(r.last(), "chapter") {
                                format!(
                                    "{}   ·   Level {}",
                                    chapter_label(ch),
                                    num(r.last(), "level").unwrap_or(1)
                                )
                            } else {
                                "Recovery".to_string()
                            };
                            challenges::row_text(p, rect, r, star, chosen, label);
                            if r.save.is_none() {
                                self.run_badges(ui, &response, &r.challenges, chosen);
                            }
                            if response.clicked() {
                                self.select(r);
                                pick = Some(r.clone());
                            }
                        }
                    });
            });
        pick
    }
    fn timeline(&mut self, ui: &mut Ui, r: &Run, input: &Input) -> bool {
        let mut jump = input.accept;
        let end = r.end().max(1);
        if input.accept {
            self.follow = true;
        }
        if self.follow {
            self.cursor = r.end();
        }
        self.cursor = self.cursor.min(r.end());
        if input.step != 0 {
            self.cursor = if input.step < 0 {
                r.marks
                    .iter()
                    .rev()
                    .find(|m| m.ms < self.cursor)
                    .map_or(0, |m| m.ms)
            } else {
                r.marks
                    .iter()
                    .find(|m| m.ms > self.cursor)
                    .map_or(r.end(), |m| m.ms)
            };
            self.follow = false;
        }
        ui.horizontal(|ui| {
            ui.label(title(clock(self.cursor), 22.).color(GOLD));
            let reason = match r.timing {
                review::Timing::Game => "Based on game clock samples.",
                review::Timing::Estimated => {
                    "Estimated from recorded pauses and chapter transitions."
                }
                review::Timing::Recorded => "Game time unavailable. Includes idle time.",
            };
            ui.label(small(format!("/  {}", clock(r.end()))))
                .on_hover_text(format!("{reason} Recording length {}", clock(r.wall_ms)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.available_width() > 130. {
                    ui.label(small(format!("{} events", r.marks.len())));
                }
            });
        });
        let (rect, resp) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                if compact(ui.ctx()) { 40. } else { 51. },
            ),
            Sense::click_and_drag(),
        );
        let bar = rect.shrink2(vec2(7., 0.));
        let x = |ms| bar.left() + bar.width() * (ms as f32 / end as f32);
        let y = bar.center().y + 6.;
        let p = ui.painter();
        p.hline(bar.x_range(), y, Stroke::new(3_f32, EDGE));
        p.hline(bar.left()..=x(self.cursor), y, Stroke::new(3_f32, GOLD));
        for w in r.frames.windows(2).filter(|w| w[0].gap) {
            p.hline(
                x(w[0].ms)..=x(w[1].ms),
                y,
                Stroke::new(5_f32, Color32::from_gray(75)),
            );
        }
        let mut label_end = f32::NEG_INFINITY;
        let mut chapter_hover = None;
        for m in &r.marks {
            let pos = pos2(x(m.ms), y);
            if matches!(
                m.kind,
                Kind::Level | Kind::Boss | Kind::Chapter | Kind::Result | Kind::Loss
            ) {
                diamond(p, pos, 5., pin(m.kind), BG);
            } else {
                p.circle_filled(pos, 3., pin(m.kind));
            }
            if m.kind == Kind::Chapter && pos.x > label_end + 8. {
                let galley = p.layout_no_wrap(m.label.clone(), face(14.), GOLD);
                let label = Rect::from_min_size(pos2(pos.x, bar.top()), galley.size());
                if label.right() > bar.right() {
                    continue;
                }
                p.galley(label.min, galley, GOLD);
                if resp
                    .hover_pos()
                    .is_some_and(|pt| label.expand(2.).contains(pt))
                {
                    chapter_hover = Some(m);
                }
                label_end = label.right();
            }
        }
        if let Some(pos) = resp.interact_pointer_pos().or_else(|| resp.hover_pos()) {
            let ms =
                (((pos.x - bar.left()) / bar.width()).clamp(0., 1.) * end as f32).round() as u64;
            let nearby = chapter_hover.or_else(|| {
                r.marks
                    .iter()
                    .min_by_key(|m| m.ms.abs_diff(ms))
                    .filter(|m| (x(m.ms) - pos.x).abs() < 6.)
            });
            let latest = pos.distance(pos2(bar.right(), y)) <= 10.;
            if resp.clicked() && latest {
                jump = true;
                self.follow = true;
                self.cursor = r.end();
            } else if resp.clicked() || resp.dragged() {
                self.cursor = if resp.clicked() {
                    nearby.map_or(ms, |m| m.ms)
                } else {
                    ms
                };
                self.follow = false;
            }
            if latest {
                resp.on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Jump to latest event");
            } else {
                resp.on_hover_text_at_pointer(
                    nearby.map_or_else(|| clock(ms), |m| format!("{}   {}", clock(m.ms), m.label)),
                );
            }
        }
        p.circle(
            pos2(bar.right(), y),
            6.,
            if self.follow { GOLD } else { INK },
            Stroke::new(2_f32, GOLD),
        );
        p.vline(x(self.cursor), bar.y_range(), Stroke::new(1.5_f32, PAPER));
        diamond(p, pos2(x(self.cursor), y), 7., GOLD, PAPER);
        jump
    }
}

impl App {
    fn texture(&mut self, ui: &Ui, hero: &str, name: &str) -> String {
        let key = format!("{hero}/{name}");
        if !self.textures.contains_key(&key)
            && let Some((img, _)) = self.icons.get(hero, name)
        {
            let mut tinted;
            let img = if matches!(name, "@Dash" | "@Other") {
                tinted = img.clone();
                crate::hud::damage::tint_symbol(&mut tinted, name);
                &tinted
            } else {
                img
            };
            let pixels = ColorImage::from_rgba_unmultiplied(
                [img.width() as usize, img.height() as usize],
                img.as_raw(),
            );
            let options = if hero == "@Challenge" {
                TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear))
            } else {
                TextureOptions::LINEAR
            };
            let texture = ui.ctx().load_texture(&key, pixels, options);
            self.textures.insert(key.clone(), texture);
        }
        key
    }
    fn detail(&mut self, ui: &mut Ui, r: &Arc<Run>, input: &Input) {
        let saved = r.save.is_some();
        let star = r.favorite(&self.settings);
        let can_restore = self.ready && self.pending == 0;
        let mut restore = input.action && saved && can_restore;
        let mut stamp = format!(
            "{}   /   {}",
            r.when.format("%d %b %Y   %H:%M"),
            if r.result == "Recovery" {
                "PREVIOUS PROFILE".into()
            } else {
                r.result.to_uppercase()
            }
        );
        if self.src.all_devices {
            stamp = format!("{}   ·   {stamp}", r.devices());
        }
        let compact = ui.available_width() < if self.src.all_devices { 860. } else { 620. };
        ui.horizontal(|ui| {
            ui.label(title(outcome(r), if compact { 24. } else { 30. }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let favorite = Button::new(
                    RichText::new(if star { "★" } else { "☆" })
                        .size(18.)
                        .color(GOLD),
                )
                .min_size(vec2(34., 32.));
                if ui
                    .add(favorite)
                    .on_hover_text(if self.src.all_devices {
                        "Viewer favorite for All Devices"
                    } else {
                        "Favorite · protected from cleanup"
                    })
                    .clicked()
                    || input.star
                {
                    self.favorite(r);
                }
                if saved && self.src.can_restore() {
                    restore |= ui
                        .add_enabled(can_restore, Button::new("Restore").min_size(vec2(88., 32.)))
                        .on_disabled_hover_text("Close Ravenswatch and use a single local profile")
                        .clicked();
                }
                if !compact {
                    ui.add(Label::new(small(&stamp)).truncate());
                }
            });
        });
        if compact {
            ui.add(Label::new(small(&stamp)).truncate());
        }
        if restore {
            self.confirm = Some(r.clone());
        }
        ui.add_space(5.);
        let jump = !saved
            && paper(ui.ctx())
                .show(ui, |ui| self.timeline(ui, r, input))
                .inner;
        let frame = r.at(self.cursor);
        let local = &frame.party[0];
        let mut selected = frame.selected(self.player.as_ref());
        if let Some(size) = crate::party::size(local)
            .or_else(|| (frame.party.len() > 1).then_some(frame.party.len()))
        {
            if input.player {
                selected = (selected + 1) % frame.party.len();
            }
            ui.horizontal_wrapped(|ui| {
                let height =
                    ui.fonts_mut(|f| f.row_height(&face(16.))) + 2. * ui.spacing().button_padding.y;
                ui.set_row_height(height.max(ui.spacing().interact_size.y));
                ui.label(title(format!("Party of {size}"), 16.).color(GOLD));
                if frame.party.len() > 1 {
                    for (i, p) in frame.party.iter().enumerate() {
                        let label = if i == 0 {
                            format!("You · {}", hero(p))
                        } else {
                            hero(p).to_owned()
                        };
                        ui.selectable_value(&mut selected, i, title(label, 16.));
                    }
                    ui.label(small(format!("{} · switch", self.controls.device.select())));
                }
                if let Some(picks) = crate::party::picks(local)
                    && (1..size).any(|i| crate::party::matched_pick(local, i).is_none())
                {
                    ui.label(small(format!("Lobby picks · {}", picks.join(" / "))));
                }
                if let Some(down @ 1..) = crate::party::down(local) {
                    ui.label(small(format!("Death’s Door · {down}")).color(RED));
                }
            });
        }
        self.player = frame.member(selected);
        let row = &frame.party[selected];
        let scroll_id = (&r.id, r.offset, selected);
        let area = ui.available_rect_before_wrap();
        let sidebar = chronicle_rect(area, saved);
        let side = sidebar.is_some();
        let mut left = area;
        if let Some(right) = sidebar {
            left.max.x = right.left() - 10.;
            ui.scope_builder(UiBuilder::new().max_rect(right), |ui| {
                self.events(ui, r, input, true, jump)
            });
        }
        let mut offer = (selected == 0 && !saved && !frame.offers.is_empty())
            .then(|| OfferCard::new(ui, left.width(), &frame.offers, &frame.advice));
        if let Some(card) = &offer
            && let Some(dock) = offer_rect(left, card.height(ui))
        {
            left.max.y = dock.top() - ui.spacing().item_spacing.y.max(8.);
            ui.scope_builder(UiBuilder::new().max_rect(dock), |ui| card.show(ui));
            offer = None;
        }
        ui.scope_builder(UiBuilder::new().id_salt("build").max_rect(left), |ui| {
            let details = |ui: &mut Ui| {
                    if !side && input.scroll != 0. {
                        ui.scroll_with_delta(vec2(0., input.scroll));
                    }
                    if input.back || input.accept || jump || (side && input.step != 0) {
                        ui.scroll_to_cursor(Some(Align::TOP));
                    }
                    if r.result == "Recovered" {
                        ui.label(small(match r.timing {
                            review::Timing::Estimated => "Partial history from logs · Known breaks excluded · Other idle time may remain",
                            review::Timing::Recorded => "Partial history from logs · Last known build · Elapsed time includes breaks",
                            review::Timing::Game => "Partial history from logs · Game clock",
                        }));
                    }
                    if saved && self.src.can_restore() {
                        ui.label(small("Whole profile restore · Buddy backs up your current ranks and unlocks under Previous profile before switching."));
                        ui.add_space(5.);
                    }
                    if r.result == "Recovery" && !row.contains_key("level") {
                        ui.label("Safety copy of your profile before a restore. No saved chapter.");
                        return;
                    }
                    if selected != 0 && row.get("observed_health").and_then(|v| v.as_bool()) == Some(true) {
                        stats::show(ui, row);
                        if !row.contains_key("damage") {
                            ui.label(small("Ally damage unavailable on this device"));
                        }
                    } else if selected != 0 && row.contains_key("peer_partial") {
                        ui.horizontal_wrapped(|ui|{
                            ui.label(small("Observed locally"));
                            if let Some(hits) = num(row,"enemy_hits") {
                                ui.label(title(format!("{hits} hits"),16.).color(ICE));
                            }
                            if let Some(kills) = num(row,"enemy_kills") {
                                ui.label(title(format!("{kills} kills"),16.).color(MINT));
                            }
                        });
                        if combat::damage_totals(row).observed < 1. {
                            ui.label(small("No confirmed enemy damage yet"));
                        }
                    } else {
                        stats::show(ui, row);
                    }
                    self.damage(ui, row);
                    if !row.contains_key("peer_partial") {
                        self.build(ui, row, input);
                    }
                    if let Some(card) = offer {
                        card.show(ui);
                    }
                    if !side && !saved { self.events(ui, r, input, false, false); }
            };
            ScrollArea::vertical()
                .id_salt(scroll_id)
                .auto_shrink([false, false])
                .show(ui, details);
        });
    }

    fn events(&mut self, ui: &mut Ui, r: &Run, input: &Input, sidebar: bool, jump: bool) {
        paper(ui.ctx()).show(ui, |ui| {
            section(
                ui,
                if self.player.is_some() {
                    "Your Chronicle"
                } else {
                    "Chronicle"
                },
                Some(r.marks.len()),
            );
            let index = r.marks.partition_point(|m| m.ms <= self.cursor);
            let id = ui.id().with(("chronicle", &r.id, r.offset));
            let selection = (index, sidebar, ui.available_height().round() as i32);
            let changed = ui.data_mut(|d| {
                let old = d.get_temp::<(usize, bool, i32)>(id);
                d.insert_temp(id, selection);
                old != Some(selection)
            });
            let follow = if sidebar {
                changed || jump
            } else {
                input.step != 0
            };
            let mut rows = |ui: &mut Ui| {
                if sidebar && input.scroll != 0. {
                    ui.scroll_with_delta(vec2(0., input.scroll));
                }
                ui.spacing_mut().item_spacing.y = 0.;
                for (i, m) in r.marks.iter().enumerate() {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
                    let p = ui.painter();
                    if input.scroll == 0. && follow && i + 1 == index.max(1) {
                        response.scroll_to_me(Some(Align::Center));
                    }
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    if response.hovered() || i + 1 == index {
                        p.rect_filled(rect, 2., EDGE);
                    }
                    let c = rect.left_center() + vec2(6., 0.);
                    p.vline(c.x, rect.y_range(), Stroke::new(1_f32, EDGE));
                    diamond(p, c, 4., pin(m.kind), pin(m.kind));
                    p.text(
                        c + vec2(10., 0.),
                        Align2::LEFT_CENTER,
                        clock(m.ms),
                        FontId::monospace(11.),
                        DUST,
                    );
                    let mut job = text::LayoutJob::simple_singleline(
                        m.label.clone(),
                        FontId::proportional(12.),
                        if i >= index { DUST } else { PAPER },
                    );
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    job.wrap.max_width = (rect.width() - 66.).max(20.);
                    let galley = p.layout_job(job);
                    p.galley(
                        rect.left_center() + vec2(63., -galley.size().y / 2.),
                        galley,
                        PAPER,
                    );
                    if response.clicked() {
                        self.cursor = m.ms;
                        self.follow = false;
                    }
                }
            };
            if sidebar {
                ScrollArea::vertical()
                    .id_salt(id)
                    .auto_shrink([false, false])
                    .show(ui, rows);
            } else {
                rows(ui);
            }
        });
    }
}

struct OfferCard {
    choices: Arc<Galley>,
    advice: Option<Arc<Galley>>,
}

impl OfferCard {
    const GAP: f32 = 4.;

    fn new(ui: &Ui, width: f32, offers: &str, advice: &str) -> Self {
        let width = width - paper(ui.ctx()).total_margin().sum().x;
        let mut job = text::LayoutJob::default();
        job.wrap.max_width = width;
        job.append("Offered", 0., TextFormat::simple(face(SECTION_SIZE), GOLD));
        let mut body = TextFormat::simple(TextStyle::Body.resolve(ui.style()), PAPER);
        body.valign = Align::Center;
        job.append(offers, 10., body);
        let choices = ui.painter().layout_job(job);
        let advice = (!advice.is_empty()).then(|| {
            ui.painter().layout(
                format!("Current advice · {advice}"),
                FontId::proportional(12.),
                DUST,
                width,
            )
        });
        Self { choices, advice }
    }

    fn height(&self, ui: &Ui) -> f32 {
        paper(ui.ctx()).total_margin().sum().y
            + self.choices.size().y
            + self
                .advice
                .as_ref()
                .map_or(0., |text| Self::GAP + text.size().y)
    }

    fn show(&self, ui: &mut Ui) {
        paper(ui.ctx()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = Self::GAP;
            ui.label(self.choices.clone());
            if let Some(advice) = &self.advice {
                ui.label(advice.clone());
            }
        });
    }
}

fn offer_rect(area: Rect, height: f32) -> Option<Rect> {
    // Let unusually long offers scroll with the build on short screens.
    (height <= area.height() / 2.).then(|| {
        Rect::from_min_max(
            pos2(area.left(), area.bottom() - height),
            area.right_bottom(),
        )
    })
}

#[test]
fn docked_offers_leave_the_build_origin_and_width_unchanged() {
    let area = Rect::from_min_size(pos2(24., 100.), vec2(475., 300.));
    for height in [50., 85., 140.] {
        let dock = offer_rect(area, height).unwrap();
        assert_eq!(dock.x_range(), area.x_range());
        assert_eq!(dock.bottom(), area.bottom());
        assert_eq!(dock.height(), height);
    }
    assert!(offer_rect(area, 160.).is_none());
}

fn chronicle_rect(area: Rect, saved: bool) -> Option<Rect> {
    if saved || area.width() < 675. {
        return None;
    }
    // Keep four damage sources per row when both panels fit.
    let width = (area.width() - 634.).clamp(293., 448.);
    Some(Rect::from_min_max(
        area.right_top() - vec2(width, 0.),
        area.right_bottom(),
    ))
}

#[test]
fn chronicle_stops_growing_on_wide_windows() {
    let area = |w| Rect::from_min_size(pos2(24., 100.), vec2(w, 500.));
    assert!(chronicle_rect(area(674.), false).is_none());
    assert!(chronicle_rect(area(1600.), true).is_none());
    let deck = area(947.);
    let side = chronicle_rect(deck, false).unwrap();
    assert!(side.left() - deck.left() - 10. >= 4. * 144. + 30.);
    for w in [675., 900., 1100., 2400.] {
        let rect = chronicle_rect(area(w), false).unwrap();
        assert_eq!(rect.right_bottom(), area(w).right_bottom());
        assert_eq!(rect.height(), 500.);
        assert!((293. ..=448.).contains(&rect.width()));
        assert_eq!(rect.width() == 448., w >= 1100.);
    }
}

fn server_row(
    ui: &mut Ui,
    host: &str,
    active: bool,
    selected: bool,
    forget_key: Option<&str>,
) -> (Response, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::hover());
    let action = Rect::from_center_size(rect.right_center() - vec2(72., 0.), vec2(128., 26.));
    let mut name = rect;
    if forget_key.is_some() && !active {
        name.max.x = action.left() - 4.;
    }
    let row = ui
        .interact(name, ui.id().with(("server", host)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(host);
    let highlighted = selected || row.hovered();
    let border = if highlighted { GOLD } else { EDGE };
    let p = ui.painter();
    p.rect(
        rect,
        3.,
        if highlighted {
            Color32::from_rgb(59, 46, 37)
        } else {
            INK
        },
        Stroke::new(1_f32, border),
        StrokeKind::Inside,
    );
    diamond(
        p,
        rect.left_center() + vec2(18., 0.),
        5.,
        if active { GOLD } else { INK },
        border,
    );
    let label = Rect::from_min_max(
        rect.left_top() + vec2(34., 0.),
        action.left_bottom() + vec2(-8., 7.),
    );
    let mut job = text::LayoutJob::simple_singleline(
        host.into(),
        FontId::proportional(15.),
        if active || highlighted { GOLD } else { PAPER },
    );
    job.wrap.max_rows = 1;
    job.wrap.max_width = label.width().max(1.);
    job.wrap.break_anywhere = true;
    let galley = p.layout_job(job);
    p.galley(
        label.left_center() - vec2(0., galley.size().y / 2.),
        galley,
        PAPER,
    );
    let remove = if active {
        p.text(
            action.center(),
            Align2::CENTER_CENTER,
            "Current",
            FontId::proportional(13.),
            GOLD,
        );
        false
    } else if let Some(key) = forget_key {
        ui.place(
            action,
            Button::new(if selected { format!("{key} · Forget") } else { "Forget".into() }).stroke(Stroke::new(1_f32, EDGE)),
        )
        .on_hover_text("Forget this server and delete its local cache and favorites. Remote files are untouched.")
        .clicked()
    } else {
        false
    };
    (row, remove)
}

fn setting_index(current: usize, last: usize, input: &Input) -> usize {
    if input.step != 0 {
        (current as i32 + input.step).rem_euclid(last as i32 + 1) as usize
    } else {
        current.saturating_add_signed(input.row as isize).min(last)
    }
}

// Keep device row indices stable when a running Bridge disables Launch.
fn skip_running_launch(index: usize, launch: usize, direction: i32) -> usize {
    if index != launch {
        index
    } else if direction < 0 {
        launch.saturating_sub(1)
    } else {
        launch + 1
    }
}

#[test]
fn controller_skips_running_bridge_in_both_directions() {
    assert_eq!(skip_running_launch(4, 4, 1), 5);
    assert_eq!(skip_running_launch(4, 4, -1), 3);
    assert_eq!(skip_running_launch(6, 4, -1), 6);
}

#[test]
fn settings_cards_share_one_column_at_handheld_and_wide_sizes() {
    use eframe::egui;
    let tmp = crate::library::tests::Temp::new();
    let ctx = egui::Context::default();
    let mut app = App::new(
        &ctx,
        false,
        Source {
            root: tmp.0.clone(),
            host: None,
            local: true,
            all_devices: false,
        },
        None,
        super::input::Controls::default(),
        Default::default(),
    );
    app.src.local = false;
    app.src.host = Some("deck".into());
    app.editor.devices = true;
    for width in [480., 580., 725., 726., 760., 900., 1280., 1600., 2560.] {
        app.src.host = Some(if width == 480. || width == 760. {
            "steamdeck-".repeat(12)
        } else {
            "deck".into()
        });
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1700.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.options(ui, &Input::default()));
            },
        );
        let cards: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == PANEL && r.rect.height() > 90. => Some(r.rect),
                _ => None,
            })
            .collect();
        let data = cards.last().unwrap();
        assert!((cards[0].left() - data.left()).abs() < 1., "{cards:?}");
        assert!(
            (cards.iter().map(|r| r.right()).fold(0., f32::max) - data.right()).abs() < 1.,
            "{cards:?}"
        );
        assert!(
            data.width() <= 1041. && (data.center().x - width / 2.).abs() < 1.,
            "{cards:?}"
        );
    }
}

#[test]
fn settings_controller_reaches_libraries_and_confirms_only_inactive_removal() {
    use eframe::egui;
    let tmp = crate::library::tests::Temp::new();
    let ctx = egui::Context::default();
    let mut app = App::new(
        &ctx,
        false,
        Source {
            root: tmp.0.clone(),
            host: None,
            local: true,
            all_devices: false,
        },
        None,
        super::input::Controls::default(),
        Default::default(),
    );
    app.src.local = false;
    app.src.host = Some("deck".into());
    app.controls.device = super::input::Device::Xbox;
    app.servers.0 = vec!["deck".into(), "other".into()];
    let (send, requests) = std::sync::mpsc::channel();
    app.send = send;
    let frame = |app: &mut App, row, accept, star, back| {
        let input = Input {
            row,
            accept,
            star,
            back,
            ..Default::default()
        };
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            if app.confirm_forget.is_some() {
                app.modal(ctx, &input);
            } else {
                egui::CentralPanel::default().show(ctx, |ui| app.options(ui, &input));
            }
        });
    };
    app.setting = 10;
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            app.options(
                ui,
                &Input {
                    step: 1,
                    ..Default::default()
                },
            )
        });
    });
    assert_eq!(app.setting, 5);
    app.setting = 0;
    for i in 1..=5 {
        frame(&mut app, 1, false, false, false);
        assert_eq!(app.setting, i);
    }
    frame(&mut app, 0, true, false, false);
    assert!(app.editor.devices);
    frame(&mut app, 1, false, false, false);
    frame(&mut app, 0, true, false, false);
    assert!(ctx.wants_keyboard_input());
    for i in 7..=9 {
        frame(&mut app, 1, false, false, false);
        assert_eq!(app.setting, i);
    }
    frame(&mut app, 0, false, true, false);
    assert!(app.confirm_forget.is_none());
    frame(&mut app, 1, false, false, false);
    frame(&mut app, 0, false, true, false);
    assert_eq!(app.confirm_forget.as_deref(), Some("other"));
    frame(&mut app, 0, false, false, true);
    assert!(app.confirm_forget.is_none());
    assert!(requests.try_recv().is_err());
    frame(&mut app, 0, false, true, false);
    frame(&mut app, 0, true, false, false);
    assert!(matches!(requests.try_recv(),Ok(Request::Forget(_,host)) if host=="other"));
    assert!(requests.try_recv().is_err());
}

#[test]
fn settings_mouse_only_changes_values_at_the_arrows() {
    use eframe::egui;
    let tmp = crate::library::tests::Temp::new();
    let ctx = egui::Context::default();
    let mut app = App::new(
        &ctx,
        false,
        Source {
            root: tmp.0.clone(),
            host: None,
            local: true,
            all_devices: false,
        },
        None,
        super::input::Controls::default(),
        Default::default(),
    );
    app.src.local = false;
    app.src.host = Some("deck".into());
    app.editor.busy = true;
    let before = app.editor.draft;
    let pending = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            app.options(
                ui,
                &Input {
                    step: 1,
                    action: true,
                    ..Default::default()
                },
            );
        });
    });
    let visible = |name: &str| {
        pending
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text()==name))
    };
    assert!(visible("Screenshot copies") && visible("Saved games") && visible("…"));
    assert!(!visible("Unlimited"));
    assert_eq!(before, app.editor.draft);
    app.editor.saved = Some(Default::default());
    app.editor.busy = false;
    let mut frame = |events| {
        let mut row = Rect::NOTHING;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.options(ui, &Input::default());
                    ui.ctx().graphics(|g| {
                        for shape in g.get(ui.layer_id()).unwrap().all_entries() {
                            if let eframe::egui::Shape::Text(t) = &shape.shape
                                && t.galley.text() == "Screenshot copies"
                                && t.pos.x < 500.
                            {
                                row = t.visual_bounding_rect();
                            }
                        }
                    });
                });
            },
        );
        (row, app.setting, app.editor.draft)
    };
    let (label, _, _) = frame(vec![]);
    let mut click = |pos| {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![egui::Event::PointerMoved(pos), button(true)]);
        frame(vec![button(false)])
    };
    let at = label.center();
    for x in [at.x, 260., 460.] {
        let (_, index, draft) = click(pos2(x, at.y));
        assert_eq!(index, 1);
        assert_eq!(draft, crate::bridge::preferences::Preferences::default());
    }
    assert_eq!(click(pos2(547., at.y)).2.screenshots, Some(true));
    assert_eq!(click(pos2(387., at.y)).2.screenshots, None);
}

#[test]
fn screenshot_copies_require_explicit_device_apply() {
    use eframe::egui;
    let tmp = crate::library::tests::Temp::new();
    let ctx = egui::Context::default();
    let mut app = App::new(
        &ctx,
        false,
        Source {
            root: tmp.0.clone(),
            host: None,
            local: true,
            all_devices: false,
        },
        None,
        super::input::Controls::default(),
        Default::default(),
    );
    let (send, requests) = std::sync::mpsc::channel();
    app.send = send;
    app.src.local = false;
    app.src.host = Some("deck".into());
    app.editor.saved = Some(Default::default());
    app.editor.busy = false;
    let mut frame = |row, step, action| {
        let mut input = Input {
            row,
            step,
            action,
            ..Default::default()
        };
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760., 520.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.options(ui, &input));
                input = Input::default();
            },
        );
    };
    frame(0, 0, false);
    frame(1, 0, false);
    frame(0, -1, false);
    for _ in 0..4 {
        frame(1, 0, false);
    }
    assert!(requests.try_recv().is_err());
    frame(0, 0, true);
    let Ok(Request::Bridge(Some(settings))) = requests.try_recv() else {
        panic!("missing Apply")
    };
    assert_eq!(app.setting, app.bridge_rows());
    assert!(app.textures.contains_key("@settings/overlay"));
    assert_eq!(settings.screenshots, Some(false));
    assert!(!settings.backup_saves);
    assert!(requests.try_recv().is_err());
}

#[test]
fn settings_move_between_the_address_and_all_libraries() {
    let down = Input {
        row: 1,
        ..Default::default()
    };
    let left = Input {
        step: -1,
        ..Default::default()
    };
    assert_eq!(setting_index(0, 1, &down), 1);
    assert_eq!(setting_index(0, 3, &left), 3);
    assert_eq!(setting_index(3, 3, &down), 3);
    assert_eq!(setting_index(3, 3, &left), 2);
}

impl App {
    fn library_notice(&self) -> bool {
        self.library_warning.is_some() || matches!(self.connection, Connection::Partial(_))
    }

    fn options(&mut self, ui: &mut Ui, input: &Input) {
        let width = ui.available_width().min(1040.);
        ui.horizontal_top(|ui| {
            ui.add_space(((ui.available_width() - width) / 2.).max(0.));
            ui.vertical(|ui| {
                ui.set_width(width);
                self.settings_content(ui, input);
            });
        });
    }

    fn settings_content(&mut self, ui: &mut Ui, input: &Input) {
        let local = if cfg!(target_os = "macos") {
            "This Mac"
        } else {
            "This device"
        };
        let libraries = [
            (local, "", self.src.local),
            ("All Devices", ALL_DEVICES, self.src.all_devices),
        ];
        let fields = self.bridge_rows();
        let rows = fields + usize::from(cfg!(windows) && self.src.local);
        let address = rows + usize::from(rows > 0);
        let last = if rows > 0 && !self.editor.devices {
            rows
        } else {
            address + libraries.len() + self.servers.0.len()
        };
        let moving = input.step != 0 || input.row != 0;
        // The device list can collapse while a controller direction is held.
        self.setting = self.setting.min(last);
        if self.setting >= address && input.step != 0 {
            self.setting = address + setting_index(self.setting - address, last - address, input);
        } else if input.step == 0 {
            self.setting = setting_index(self.setting, last, input);
        }
        let became_disabled =
            rows > fields && self.editor.runtime.active && self.setting == fields && input.row == 0;
        if rows > fields && self.editor.runtime.active {
            self.setting = skip_running_launch(self.setting, fields, input.row);
        }
        self.bridge_panel(ui, input, fields);
        #[cfg(windows)]
        if self.src.local {
            let selected = self.setting == fields;
            let runtime = &self.editor.runtime;
            let name = if runtime.active {
                "Bridge running"
            } else if runtime.game {
                "Start Buddy Bridge"
            } else {
                "Launch Ravenswatch"
            };
            let response = ui.add_enabled(
                !runtime.active,
                eframe::egui::Button::new(title(name, 17.).color(if selected {
                    GOLD
                } else {
                    DUST
                })),
            );
            if selected && moving {
                response.scroll_to_me(None);
            }
            if !runtime.active && (response.clicked() || (selected && input.accept)) {
                self.editor.checked = None;
                match super::bridge_settings::start() {
                    Ok(()) => self.tell("Starting Buddy Bridge…"),
                    Err(e) => self.tell(e.to_string()),
                }
            }
        }
        ui.add_space(8.);
        if rows > 0 {
            let selected = self.setting == rows;
            let name = if self.editor.devices {
                "Hide devices"
            } else {
                "Manage devices"
            };
            let button = ui.button(title(name, 17.).color(if selected { GOLD } else { DUST }));
            if selected && (moving || input.back) {
                button.scroll_to_me(None);
            }
            if button.clicked() || (selected && input.accept && !became_disabled) {
                self.editor.devices = !self.editor.devices;
                if self.editor.devices {
                    button.scroll_to_me(Some(Align::Min));
                }
                self.setting = rows;
                self.focus_address = false;
            }
            if !self.editor.devices {
                return;
            }
        }
        if self.library_notice() {
            paper(ui.ctx()).show(ui, |ui| {
                section(ui, "Library details", None);
                if let Connection::Partial(reason) = &self.connection {
                    ui.add(Label::new(format!("Partial sync · {reason}")).wrap());
                }
                if let Some(warning) = &self.library_warning {
                    ui.add(Label::new(warning).wrap().selectable(true));
                }
            });
            ui.add_space(10.);
        }
        let mut connect = false;
        paper(ui.ctx()).show(ui, |ui| {
            section(ui, "Data source", None);
            let device = self.controls.device;
            if device.pad() {
                let accept = device.labels()[0];
                if self.setting == address && ui.ctx().wants_keyboard_input() {
                    ui.label(format!("Enter an address with a keyboard and press {accept} to connect."));
                } else {
                    ui.label(format!(
                        "Use the D-pad or left stick to choose a source. Press {accept} to select it or edit the address."
                    ));
                }
            } else {
                ui.label(
                    "Enter an SSH alias, user@host or a local folder. Leave blank for the local library.",
                );
            }
            ui.horizontal(|ui| {
                ui.set_min_height(32.);
                let r = input_box(ui, &mut self.address, "SSH alias or user@host", 114.);
                if r.clicked() {
                    self.setting = address;
                }
                let selected = self.setting == address;
                let edit = selected && input.accept && !r.has_focus();
                if std::mem::take(&mut self.focus_address) || edit {
                    r.scroll_to_me(Some(Align::Center));
                    r.request_focus();
                } else if !selected {
                    r.surrender_focus();
                }
                if selected && moving {
                    r.scroll_to_me(Some(Align::Center));
                }
                if selected && device.pad() {
                    ui.painter().rect_stroke(
                        r.rect.expand(2.),
                        3.,
                        Stroke::new(1.5_f32, GOLD),
                        StrokeKind::Outside,
                    );
                }
                let label = title("Connect", 17.).color(if selected { GOLD } else { PAPER });
                connect = ui.button(label).clicked()
                    || (selected && input.accept && !edit)
                    || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
            });
            if let Some(error) = self.connection.error() {
                ui.colored_label(RED, error);
            }
            ui.add_space(8.);
            let mut forget = None;
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                section(ui, "Libraries", None);
                let servers = self.servers.0.iter().map(|host| {
                    (host.as_str(), host.as_str(), self.src.host.as_ref() == Some(host))
                });
                let choices = libraries.into_iter().chain(servers);
                for (idx, (label, value, active)) in choices.enumerate() {
                    let server = idx.checked_sub(libraries.len());
                    let selected = self.setting == address + idx + 1;
                    let (row, remove) = server_row(ui, label, active, selected, server.map(|_|device.labels()[3]));
                    if selected && moving {
                        row.scroll_to_me(None);
                    }
                    if row.clicked() || (selected && input.accept) {
                        self.address = if server.is_some() {
                            format!("ssh://{value}")
                        } else {
                            value.to_string()
                        };
                        connect = true;
                    }
                    if remove || (selected && input.star && !active && server.is_some()) {
                        connect = false;
                        forget = server;
                    }
                }
            });
            if let Some(idx) = forget && !self.forgetting {
                self.confirm_forget = Some(self.servers.0[idx].clone());
            }
            ui.add_space(5.);
            ui.label(small(self.src.root.display().to_string()));
            if self.src.all_devices {
                ui.label(small("Local and cached runs. Open each server to refresh its recordings. Favorites here apply only to this view."));
            } else if self.src.host.is_some() {
                ui.label(small(if self.connection.error().is_some() {
                    "Offline · retrying every minute · use Refresh to try now"
                } else {
                    "Cached runs · local favorites · refreshes every 30 seconds"
                }));
            }
        });
        if connect {
            match Source::new(Some(self.address.trim())) {
                Ok(src) => self.switch(src),
                Err(e) => self.tell(e.to_string()),
            }
        }
    }

    fn modal(&mut self, ctx: &Context, input: &Input) {
        let mut accept = false;
        let mut cancel = input.back;
        let device = self.controls.device;
        if let Some(host) = self.confirm_forget.clone() {
            Modal::new(Id::new("forget_device")).frame(paper(ctx).inner_margin(24)).show(ctx, |ui| {
                ui.set_width(400.);
                ui.spacing_mut().item_spacing.y = 10.;
                ui.label(title("Forget this device?", 26.));
                ui.label(title(&host, 19.).color(GOLD));
                ui.label("Remove this device’s cached data and favorites from this computer. Files on the remote device stay intact.");
                let sheet = self.texture(ui, "", device.sheet());
                let texture = self.textures.get(&sheet).map(|t|t.id());
                let [back, ok] = commands::confirm_buttons(ui, device, texture);
                cancel |= back;
                accept = ok || input.accept;
            });
            if cancel || accept {
                self.confirm_forget = None;
                if !cancel
                    && !self.forgetting
                    && self.src.host.as_ref() != Some(&host)
                    && self.servers.0.contains(&host)
                {
                    self.request(Request::Forget(self.servers.clone(), host));
                }
            }
            return;
        }
        let Some(r) = self.confirm.clone() else {
            return;
        };
        Modal::new(Id::new("confirm")).frame(paper(ctx).inner_margin(26)).show(ctx, |ui| {
            ui.set_width(430.);
            ui.spacing_mut().item_spacing.y=10.;
            ui.label(title("Restore this profile?", 26.));
            let chapter=num(r.last(),"chapter").map(|n|format!("   ·   {}",chapter_label(n))).unwrap_or_default();
            ui.label(format!("{}{chapter}   ·   {}", outcome(&r), r.when.format("%d %b %Y  %H:%M")));
            ui.label(title("Your current profile will be backed up",19.).color(GOLD));
            ui.label("Buddy verifies a recovery copy before switching profiles. If the backup fails, nothing changes.");
            ui.label("You’ll play with the ranks and unlocks from this save. To switch back, restore Previous profile in Saved Games. Progress from the two profiles stays separate.");
            ui.label(small("Keep the game closed until restoration completes."));
            ui.add_space(6.);
            let sheet=self.texture(ui,"",device.sheet());
            let texture=self.textures.get(&sheet).map(|t|t.id());
            let [back, ok] = commands::confirm_buttons(ui, device, texture);
            cancel |= back;
            accept = ok || input.accept;
        });
        if cancel {
            self.confirm = None;
        } else if accept {
            let run = self.confirm.take().unwrap();
            self.request(Request::Restore(
                run.file.clone(),
                run.save.clone().unwrap(),
            ));
        }
    }
    pub(super) fn show(&mut self, ctx: &Context) {
        let mut raw = self.controls.read(ctx, self.tab == Tab::Options);
        let modal = self.confirm.is_some() || self.confirm_forget.is_some();
        if modal {
            ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        }
        let help_button = self.header(ctx);
        let visible = self.help.update(&help_button, &mut raw, modal);
        if raw.tab != 0 {
            ctx.memory_mut(|m| m.stop_text_input());
        }
        let input = if modal { &Input::default() } else { &raw };
        if input.tab != 0 {
            let tabs = [Tab::Runs, Tab::Saves, Tab::Options];
            let idx = tabs.iter().position(|&t| t == self.tab).unwrap();
            self.tab(tabs[(idx as i32 + input.tab).rem_euclid(3) as usize]);
        }
        if input.back && self.tab != Tab::Runs {
            if self.tab == Tab::Options && ctx.wants_keyboard_input() {
                ctx.memory_mut(|m| m.stop_text_input());
            } else if self.tab == Tab::Options && self.editor.devices && self.bridge_rows() > 0 {
                self.editor.devices = false;
                self.setting = self.bridge_rows() + usize::from(cfg!(windows) && self.src.local);
            } else {
                self.tab(Tab::Runs);
            }
        }

        let pick = if self.tab == Tab::Options {
            None
        } else {
            self.list(ctx, input)
        };
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(if compact(ctx) { 10 } else { 18 }),
            )
            .show(ctx, |ui| {
                if compact(ctx) {
                    ui.spacing_mut().item_spacing.y = 4.;
                }
                if self.tab == Tab::Options {
                    ScrollArea::vertical().show(ui, |ui| {
                        if input.scroll != 0. {
                            ui.scroll_with_delta(vec2(0., input.scroll));
                        }
                        self.options(ui, input)
                    });
                } else if let Some(r) = &pick {
                    self.detail(ui, r, input);
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.32);
                        crest(ui);
                        let (heading, reason) = if self.connection.error().is_some()
                            && self.records.is_empty()
                        {
                            (
                                "Offline",
                                "No cached library yet. Buddy will try again every minute.",
                            )
                        } else if self.pending != 0 && self.connection.error().is_none() {
                            (
                                "Opening the archives…",
                                "Reading the library in the background.",
                            )
                        } else if self.starred || !self.search.is_empty() {
                            ("No matches", "Clear the search or favorites filter.")
                        } else if self.tab == Tab::Saves && self.src.all_devices {
                            (
                                "Choose a device",
                                "Open a device in Settings to view its saved chapters.",
                            )
                        } else if self.tab == Tab::Saves {
                            (
                                "No saved chapters",
                                "Open Settings on a gaming device to enable Save & Quit backups.",
                            )
                        } else {
                            (
                                "Your story begins here",
                                "Play a run with Buddy or connect to a library in Settings.",
                            )
                        };
                        ui.label(title(heading, 30.));
                        ui.label(small(reason));
                    });
                }
            });
        if modal {
            self.modal(ctx, &raw);
        } else if visible && self.confirm.is_none() {
            let party = pick
                .as_ref()
                .is_some_and(|r| r.at(self.cursor).party.len() > 1);
            self.help_panel(ctx, &help_button, party);
        }
        if let Some((note, until)) = &self.toast
            && Instant::now() < *until
        {
            Area::new(Id::new("toast"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, [0., -50.])
                .show(ctx, |ui| {
                    paper(ui.ctx()).show(ui, |ui| {
                        ui.set_max_width(500.);
                        ui.label(note);
                    });
                });
        }
    }
}
