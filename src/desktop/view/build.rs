use super::*;
impl App {
    pub(super) fn damage(&mut self, ui: &mut Ui, row: &Row) {
        let totals = combat::damage_totals(row);
        let saved = row
            .get("saved_damage")
            .and_then(Value::as_object)
            .or(totals.saved.filter(|_| totals.verified.is_some()));
        let mut values: Vec<_> = combat::KINDS
            .iter()
            .zip(totals.amounts)
            .map(|(key, n)| {
                (
                    *key,
                    n + saved
                        .and_then(|m| m.get(*key)?.as_f64())
                        .unwrap_or_default(),
                )
            })
            .filter(|(_, n)| *n > 0.)
            .collect();
        if values.is_empty() {
            return;
        }
        values.sort_by(|a, b| b.1.total_cmp(&a.1));
        let total = values.iter().map(|(_, n)| *n).sum::<f64>();
        let reported = row
            .get("damage")
            .and_then(Value::as_f64)
            .and_then(|raw| combat::game_total(raw, total))
            .unwrap_or(total);
        paper(ui.ctx()).show(ui, |ui| {
            ui.horizontal(|ui| {
                let label = if row.contains_key("peer_partial")
                    && row.contains_key("epoch")
                    && text(row, "bridge_provider") != "native"
                {
                    "Chapter damage"
                } else if saved.is_none()
                    && text(row, "grant_history") == "resumed"
                    && text(row, "bridge_provider") != "native"
                {
                    "Since resume"
                } else {
                    "Damage"
                };
                ui.label(title(label, SECTION_SIZE).color(GOLD));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(title(number(reported), 22.));
                });
            });
            let colors = [
                GOLD,
                ICE,
                MINT,
                VIOLET,
                RED,
                DUST,
                PAPER,
                Color32::LIGHT_BLUE,
            ];
            let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.), Sense::hover());
            let mut x = bar.left();
            for (i, (_, n)) in values.iter().enumerate() {
                let width = bar.width() * (n / total) as f32;
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(x, bar.top()), vec2((width - 1.).max(0.), 8.)),
                    1.,
                    colors[i],
                );
                x += width;
            }
            ui.add_space(6.);
            let cols = ((ui.available_width() / 144.).floor() as usize).clamp(1, values.len());
            for (line, chunk) in values.chunks(cols).enumerate() {
                ui.columns(cols, |cells| {
                    for (j, (cell, (kind, n))) in cells.iter_mut().zip(chunk).enumerate() {
                        let name = format!("{}{}", kind[..1].to_uppercase(), &kind[1..]);
                        let key = self.texture(cell, hero(row), &source_icon(row, &name));
                        let (r, _) = cell
                            .allocate_exact_size(vec2(cell.available_width(), 40.), Sense::hover());
                        let icon = Rect::from_min_size(r.min, Vec2::splat(33.));
                        let p = cell.painter();
                        if let Some(t) = self.textures.get(&key) {
                            p.image(
                                t.id(),
                                icon,
                                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                Color32::WHITE,
                            );
                            p.rect_stroke(icon, 2., Stroke::new(1_f32, GOLD), StrokeKind::Inside);
                        } else {
                            badge(cell, icon.center(), &name, GOLD);
                        }
                        let at = r.min + vec2(39., 0.);
                        p.text(at, Align2::LEFT_TOP, name, FontId::proportional(14.), PAPER);
                        p.text(
                            at + vec2(0., 18.),
                            Align2::LEFT_TOP,
                            number(*n),
                            FontId::proportional(12.),
                            DUST,
                        );
                        p.text(
                            r.right_top() + vec2(-2., 18.),
                            Align2::RIGHT_TOP,
                            format!("{}%", (100. * n / total) as u32),
                            FontId::proportional(12.),
                            colors[line * cols + j],
                        );
                    }
                });
            }
        });
    }
    pub(super) fn build(&mut self, ui: &mut Ui, row: &Row, input: &Input) {
        let talents: Vec<_> = review::talents(row)
            .into_iter()
            .map(|(name, tier)| Entry {
                name,
                tier,
                count: 1,
                id: None,
            })
            .collect();
        let items: Vec<_> = review::stacks(row)
            .into_iter()
            .filter(|(_, count)| *count > 0)
            .map(|(id, count)| Entry {
                name: items::name(&id).into(),
                tier: items::catalog_item(&id).map_or_else(String::new, |it| it.rarity.clone()),
                count,
                id: Some(id),
            })
            .collect();
        let groups = [talents, items];
        let lengths = groups.each_ref().map(Vec::len);
        let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2. - 30.;
        let columns = grid_columns(width);
        let id = ui.id().with(("inspect", &self.player));
        let mut focus = ui.data(|d| d.get_temp::<(usize, usize)>(id));
        if input.inspect != [0, 0] {
            focus = navigate(focus, lengths, columns, input.inspect);
        } else if matches!(self.controls.device, super::super::input::Device::Mouse)
            || input.back
            || input.step != 0
            || input.row != 0
        {
            focus = None;
        }
        if let Some(pos) = focus {
            ui.data_mut(|d| d.insert_temp(id, pos));
        } else {
            ui.data_mut(|d| d.remove::<(usize, usize)>(id));
        }
        ui.columns(2, |cells| {
            for (group, entries) in groups.iter().enumerate() {
                paper(cells[group].ctx()).show(&mut cells[group], |ui| {
                    section(
                        ui,
                        if group == 0 {
                            "Talents"
                        } else if ui.available_width() < 165. {
                            "Objects"
                        } else {
                            "Magical Objects"
                        },
                        Some(entries.iter().map(|e| e.count as usize).sum()),
                    );
                    if group == 1
                        && let Some(warning) = crate::grants::catalog_warning(row).or_else(|| {
                            (text(row, "game_build") == "unverified")
                                .then_some("Game build unverified")
                        })
                    {
                        ui.label(small(warning));
                    }
                    if entries.is_empty() {
                        ui.label(small(if group == 1 {
                            if matches!(text(row, "inventory_status"), "reconciled" | "saved") {
                                "No magical objects yet"
                            } else {
                                "No magical objects recorded"
                            }
                        } else if row.contains_key("held_talents") {
                            "No talents yet"
                        } else {
                            "No talent data recorded"
                        }));
                    }
                    let stride = ui.available_width() / columns as f32;
                    let side = (stride - 9.).clamp(32., 48.);
                    for (line, chunk) in entries.chunks(columns).enumerate() {
                        let (strip, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), side + 8.),
                            Sense::hover(),
                        );
                        for (col, e) in chunk.iter().enumerate() {
                            let index = line * columns + col;
                            let center =
                                strip.left_center() + vec2(stride * (col as f32 + 0.5), 0.);
                            let r = Rect::from_center_size(center, Vec2::splat(side));
                            let response = ui.interact(r, id.with((group, index)), Sense::hover());
                            let selected = focus == Some((group, index));
                            let key = self.texture(ui, hero(row), &e.name);
                            let p = ui.painter();
                            if let Some(t) = self.textures.get(&key) {
                                p.image(
                                    t.id(),
                                    r,
                                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                    Color32::WHITE,
                                );
                            } else {
                                badge(ui, center, &e.name, color(&e.tier));
                            }
                            p.rect_stroke(
                                r,
                                2.,
                                Stroke::new(1.5_f32, color(&e.tier)),
                                StrokeKind::Inside,
                            );
                            if e.count > 1 {
                                let tag = Rect::from_center_size(
                                    r.right_bottom() - vec2(7., 4.),
                                    vec2(23., 17.),
                                );
                                p.rect_filled(tag, 2., BG);
                                p.text(
                                    tag.center(),
                                    Align2::CENTER_CENTER,
                                    format!("×{}", e.count),
                                    face(14.),
                                    PAPER,
                                );
                            }
                            if selected && input.inspect != [0, 0] {
                                response.scroll_to_me(None);
                            }
                            if (selected || (!self.controls.device.pad() && response.hovered()))
                                && ui.is_rect_visible(r)
                            {
                                p.rect_stroke(
                                    r.expand(3.),
                                    3.,
                                    Stroke::new(2_f32, GOLD),
                                    StrokeKind::Outside,
                                );
                                Tooltip::for_widget(&response).show(|ui| e.tooltip(ui, row));
                            }
                        }
                    }
                });
            }
        });
    }
}
// Keep the grid stable when an offer appears or more items are acquired.
fn grid_columns(width: f32) -> usize {
    (width / 54.).floor().max(1.) as usize
}

fn source_icon(row: &Row, name: &str) -> String {
    if name == "Ultimate" {
        if let Some((skill, _)) = review::talents(row)
            .into_iter()
            .find(|(_, tier)| tier == "Ultimate")
        {
            return skill;
        }
        if let Some(skill) = crate::heroes::identify(row).and_then(|h| h.held_ultimate(row)) {
            return skill.to_owned();
        }
    }
    format!("@{name}")
}
fn number(n: f64) -> String {
    let s = (n as u64).to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
fn navigate(
    focus: Option<(usize, usize)>,
    lengths: [usize; 2],
    cols: usize,
    [dx, dy]: [i32; 2],
) -> Option<(usize, usize)> {
    let Some((g, i)) = focus.filter(|&(g, i)| i < lengths[g]) else {
        return lengths.iter().position(|&n| n > 0).map(|g| (g, 0));
    };
    let col = i % cols;
    let row = i / cols;
    let x = col as i32 + dx;
    if x < 0 || x >= cols as i32 || (dx > 0 && i + 1 == lengths[g]) {
        if (g == 0 && dx > 0 || g == 1 && dx < 0) && lengths[1 - g] > 0 {
            let target = row * cols + if dx > 0 { 0 } else { cols - 1 };
            return Some((1 - g, target.min(lengths[1 - g] - 1)));
        }
        return focus;
    }
    let y = row
        .saturating_add_signed(dy as isize)
        .min((lengths[g] - 1) / cols);
    Some((g, (y * cols + x as usize).min(lengths[g] - 1)))
}
struct Entry {
    name: String,
    tier: String,
    count: u64,
    id: Option<String>,
}
impl Entry {
    fn tooltip(&self, ui: &mut Ui, row: &Row) {
        ui.set_max_width(320.);
        ui.label(title(&self.name, 21.));
        ui.label(
            small(if self.count > 1 {
                format!("{} ×{}", self.tier, self.count)
            } else {
                self.tier.clone()
            })
            .color(color(&self.tier)),
        );
        let description = if self.id.is_some() {
            crate::descriptions::item(&self.name)
        } else {
            crate::descriptions::talent(hero(row), &self.name)
        };
        if let Some(lines) = description {
            let tier = if lines.len() == 1 {
                Some(0)
            } else {
                ["Common", "Rare", "Epic", "Legendary"]
                    .iter()
                    .position(|t| *t == self.tier)
            };
            if let Some(desc) = tier.and_then(|i| lines.get(i)) {
                if let Some(effect) = stack_effect(&self.name, self.count) {
                    ui.label(effect);
                    ui.label(small(format!("Per copy · {desc}")));
                } else {
                    ui.label(desc);
                    if self.count > 1 {
                        ui.label(small("Effect shown per copy"));
                    }
                }
            } else {
                ui.label(small("Rarity not recorded"));
            }
        }
        if let Some(id) = &self.id
            && let Some(n) = items::set_size(
                &self.tier,
                crate::melodies::Melody::LuckyHans.completed(row),
            )
            && let Some(bonus) = items::collection_bonus(id)
        {
            ui.separator();
            ui.label(
                small(format!("{} / {n}   ·   {bonus}", self.count)).color(if self.count >= n {
                    MINT
                } else {
                    GOLD
                }),
            );
        }
    }
}
fn stack_effect(name: &str, n: u64) -> Option<String> {
    if !(2..=1000).contains(&n) {
        return None;
    }
    let reduction = |factor: f64| {
        let percent = 100. * (1. - factor.powi(n as i32));
        if percent >= 99.95 {
            ">99.9%".to_string()
        } else {
            format!("{percent:.1}%")
        }
    };
    Some(match name {
        "Raven Beak" | "Raven Claw" | "Raven Skull" | "Raven Eye" | "Raven Wing" => {
            let ability = match name {
                "Raven Beak" => "SPECIAL",
                "Raven Claw" => "POWER",
                "Raven Skull" => "DEFENSE",
                "Raven Eye" => "ULTIMATE",
                _ => "DASH",
            };
            format!("{ability} cooldown reduced by {}", reduction(0.75))
        }
        "Dreamcatcher" => format!("Dream Shard prices reduced by {}", reduction(0.90)),
        "Dragon Hide" => format!(
            "+{n}/+{}/+{}/+{} ARMOR per Common, Rare, Epic or Legendary Talent",
            2 * n,
            3 * n,
            4 * n
        ),
        "Goldilocks' Porridge" => format!("Healing Orbs grant {} SHIELD", 5 * n),
        "Green Armor" => format!("+{} ARMOR per Common Magical Object", 2 * n),
        "Moonstone" => format!(
            "+{} DMG per other object or talent referring to DEFENSE",
            2 * n
        ),
        "Ogre Blood" => format!("+{n} DMG per 10 VITALITY"),
        "King of Clubs Card" => format!("POWER deals +{}% damage", 20 * n),
        "Jack of Diamonds Card" => format!("SPECIAL deals +{}% damage", 20 * n),
        "Ace of Spades Card" => format!("ATTACK deals +{}% damage", 20 * n),
        "Queen of Hearts Card" => format!("Heal {}% Max Health every 5 seconds", n),
        "Voodoo Doll" => format!("+{}% damage to bosses", 15 * n),
        "Eternal Rose" => format!("+{}% Crit Chance for 2 seconds after DASH", 10 * n),
        "Mermaid Tears" => format!("+{}% healing provided or received", 25 * n),
        "Leprechaun Coin" => format!("+{} Dream Shards per Star of Fate spent", 25 * n),
        "Golden Egg" => format!("+{n} DMG per 150 Dream Shards spent"),
        "Flaming Pearl" => format!("+{n} POWER charges"),
        "Thunderstone" => format!("+{n} SPECIAL charges"),
        "Charmstone" => format!("+{n} DASH charges"),
        "Adder Stone" => format!("+{n} DEFENSE charges"),
        "Vajra" => format!("DASH deals {} damage to enemies passed", 40 * n),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_uses_full_size_icons_in_standard_build_panels() {
        for width in [228., 320., 640.] {
            let stride = width / grid_columns(width) as f32;
            assert!(stride >= 54.);
        }
        assert_eq!(grid_columns(228.), 4);
        assert_eq!(grid_columns(155.), 2);
    }

    #[test]
    fn inspect_crosses_grids_and_handles_missing_entries() {
        assert_eq!(navigate(None, [0, 3], 5, [1, 0]), Some((1, 0)));
        assert_eq!(navigate(Some((0, 4)), [6, 3], 5, [1, 0]), Some((1, 0)));
        assert_eq!(navigate(Some((1, 0)), [6, 3], 5, [-1, 0]), Some((0, 4)));
        assert_eq!(navigate(Some((0, 4)), [6, 3], 5, [0, 1]), Some((0, 5)));
        assert_eq!(navigate(Some((0, 5)), [0, 0], 5, [1, 0]), None);
    }
    #[test]
    fn ultimate_art_follows_the_frame() {
        let mut row = Row::new();
        for name in ["Wild Waltz", "Monkey Clones"] {
            row.insert(
                "saved_talents".into(),
                serde_json::json!([{"name":name,"tier":4}]),
            );
            assert_eq!(source_icon(&row, "Ultimate"), name);
            assert_eq!(source_icon(&row, "Power"), "@Power");
        }
    }
    #[test]
    fn tooltip_values_are_tier_and_stack_specific() {
        assert!(
            crate::descriptions::talent("Juliet", "Volcanic Shots").unwrap()[0].contains("3 times")
        );
        assert_ne!(
            crate::descriptions::talent("Juliet", "Volcanic Shots").unwrap()[0],
            crate::descriptions::talent("Juliet", "Volcanic Shots").unwrap()[2]
        );
        assert_eq!(
            stack_effect("King of Clubs Card", 4).as_deref(),
            Some("POWER deals +80% damage")
        );
        assert_eq!(
            stack_effect("Raven Wing", 4).as_deref(),
            Some("DASH cooldown reduced by 68.4%")
        );
        assert_eq!(
            stack_effect("Dreamcatcher", 2).as_deref(),
            Some("Dream Shard prices reduced by 19.0%")
        );
        assert_eq!(
            stack_effect("Raven Beak", 3).as_deref(),
            Some("SPECIAL cooldown reduced by 57.8%")
        );
        assert_eq!(stack_effect("Raven Wing", 1), None);
        assert_eq!(stack_effect("Raven Wing", u64::MAX), None);
        assert_eq!(stack_effect("Unknown", 4), None);
    }
}
