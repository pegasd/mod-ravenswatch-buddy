use super::*;

// Display-only evidence from a confirmed solo hero. Never feed estimated
// stacks into scoring, checkpoint verification or the live inventory.
#[derive(Default)]
pub(super) struct Build {
    pub(super) interactions: crate::history::interactions::Interactions,
    known: Row,
    serial: u64,
    pickups: pickups::Pickups,
    order: Vec<String>,
    stale_form: Option<(u64, u64, String)>,
}

impl Build {
    pub fn update(&mut self, row: &mut Row) {
        if num(row, "hero_count") != Some(1)
            || num(row, "game_session_size") != Some(1)
            || crate::coach::party(row)
            || row.contains_key("hero_unresolved")
        {
            // The local transaction tracker verifies party ownership separately.
            *self = Self {
                interactions: std::mem::take(&mut self.interactions),
                ..Default::default()
            };
            return;
        }
        let returned = self.returned(row);
        if returned {
            row.remove("transformed_hero");
            // Older collectors copied the unchanged owner roster onto the
            // spent actor. Only later selections and upgrades are evidence.
            for key in [
                "held_talents",
                "talent_tiers",
                "hp",
                "max_hp",
                "rerolls",
                "shards",
            ] {
                row.remove(key);
            }
        }
        let lost = returned || row.get("hero_binding_lost") == Some(&Value::Bool(true));
        // A chapter can start several samples before its first controller scan.
        let opening = !row.contains_key("hero_name")
            && num(row, "combat_run")
                .is_some_and(|run| run > 0 && Some(run) == num(&self.known, "combat_run"))
            && num(&self.known, "chapter")
                .is_some_and(|ch| ch.checked_add(1) == num(row, "chapter"));
        if opening {
            for key in ["hero_name", "hero_rank", "held_talents", "talent_tiers"] {
                if let Some(value) = self.known.get(key) {
                    row.insert(key.into(), value.clone());
                }
            }
        } else if !lost {
            if !row.contains_key("hero_name") {
                return;
            }
            if !row.contains_key("hp") {
                // A missing health mirror does not change established slot order.
                if hero(&self.known) == hero(row)
                    && num(row, "combat_run")
                        .is_some_and(|id| Some(id) == num(&self.known, "combat_run"))
                {
                    self.sort(row);
                }
                return;
            }
            self.known.clear();
            for key in [
                "chapter",
                "combat_run",
                "hero_name",
                "hero_rank",
                "held_talents",
                "talent_tiers",
                "checkpoint_damage",
                "checkpoint_play_ms",
            ] {
                if let Some(value) = row.get(key) {
                    self.known.insert(key.into(), value.clone());
                }
            }
        } else if self.known.is_empty() || self.known.get("hero_name") != row.get("hero_name") {
            return;
        }
        for event in crate::telemetry::choices(row) {
            let serial = event.serial;
            if serial <= self.serial {
                continue;
            }
            self.serial = serial;
            let field = |key| event.fields.text(key).unwrap_or_default();
            match event.event {
                "skill_selected" => {
                    let id = field("skill_name");
                    if let Some(name) = heroes::display(row, id)
                        && !self.order.iter().any(|n| n == name)
                    {
                        self.order.push(name.to_owned());
                    }
                    if lost {
                        let rarity = if event.fields.number("skill_tier") == Some(2) {
                            "Ultimate"
                        } else {
                            field("skill_rarity")
                        };
                        self.talent(row, id, rarity, true);
                    }
                }
                "object_selected" => self.pickups.choice(row, &event, field("object_name")),
                "sandman_buy" => {
                    let id = field("article_name");
                    if lost && id.starts_with("SkillController") {
                        self.talent(row, id, field("article_rarity"), false);
                    } else {
                        self.pickups.choice(row, &event, id);
                    }
                }
                "event_end" if field("type") == "refugee" && field("status") == "success" => {
                    self.pickups.trade(
                        row,
                        event.fields.number("screen_serial"),
                        field("event_name"),
                    )
                }
                "gameplay:RESET_SKILLS" => {
                    self.order.truncate(1);
                    if lost {
                        self.known.remove("held_talents");
                        self.known.remove("talent_tiers");
                    }
                }
                event if event.starts_with("gameplay:REMOVE_") && event.contains("OBJECT") => {
                    self.pickups.removal();
                }
                _ => {}
            }
        }
        if lost {
            for key in [
                "held_talents",
                "talent_tiers",
                "checkpoint_damage",
                "checkpoint_play_ms",
            ] {
                if let Some(value) = self.known.get(key) {
                    row.entry(key).or_insert_with(|| value.clone());
                }
            }
        }
        self.pickups.update(row);
        // Scans are alphabetized. Preserve the order of an unknown opening
        // group and append newly seen talents when no selection was recorded.
        let mut added = Vec::new();
        for (name, _) in talents(row) {
            if !self.order.contains(&name) {
                added.push(name);
            }
        }
        self.order.extend(added);
        self.sort(row);
    }

    fn sort(&self, row: &mut Row) {
        reorder(row, |name| {
            self.order
                .iter()
                .position(|n| n == name)
                .unwrap_or(usize::MAX)
        });
    }

    fn returned(&mut self, row: &Row) -> bool {
        let previous = self.stale_form.take();
        if hero(row) != "Sun Wukong"
            || row.contains_key("wukong_form")
            || row.contains_key("item_registrations")
            || !row.contains_key("transformed_hero")
            || hero(&self.known) != hero(row)
        {
            return false;
        }
        let (Some(run), Some(ch)) = (num(row, "combat_run"), num(row, "chapter")) else {
            return false;
        };
        if run == 0
            || num(&self.known, "combat_run") != Some(run)
            || num(&self.known, "chapter") != Some(ch)
        {
            return false;
        }
        let form = text(row, "transformed_hero");
        if previous
            .is_some_and(|(id, chapter, name)| (id, chapter, name.as_str()) == (run, ch, form))
            || crate::telemetry::choices(row).any(|event| {
                event.serial > self.serial && event.event == "gameplay:UPDATE_OBJECT_UI"
            })
        {
            self.stale_form = Some((run, ch, form.to_owned()));
            return true;
        }
        false
    }

    fn talent(&mut self, row: &Row, id: &str, rarity: &str, selected: bool) {
        let Some(name) = heroes::display(row, id) else {
            return;
        };
        let Some(tier) = ["Common", "Rare", "Epic", "Legendary", "Ultimate"]
            .iter()
            .position(|&v| v == rarity)
        else {
            return;
        };
        let held = text(&self.known, "held_talents");
        // Sandman may use a numbered alias for an equipped controller.
        let key = if let Some(key) = held
            .split('|')
            .map(str::trim)
            .find(|s| heroes::display(row, s) == Some(name))
        {
            if selected {
                return;
            }
            key
        } else if selected {
            let next = if held.is_empty() {
                id.to_owned()
            } else {
                format!("{held} | {id}")
            };
            self.known.insert("held_talents".into(), next.into());
            id
        } else {
            return;
        };
        let mut tiers: Vec<_> = text(&self.known, "talent_tiers")
            .split('|')
            .map(str::trim)
            .filter(|s| s.split_once('=').is_some_and(|(k, _)| k != key))
            .collect();
        let upgraded = format!("{key}={tier}");
        tiers.push(&upgraded);
        self.known
            .insert("talent_tiers".into(), tiers.join(" | ").into());
    }
}

pub(super) fn resume_order(row: &mut Row, prior: &[(String, String)]) {
    reorder(row, |name| {
        prior
            .iter()
            .position(|(n, _)| n == name)
            .unwrap_or(usize::MAX)
    });
}

fn reorder(row: &mut Row, rank: impl Fn(&str) -> usize) {
    let held = text(row, "held_talents");
    if !held.contains('|') {
        return;
    }
    let mut ids: Vec<_> = held.split('|').map(str::trim).collect();
    ids.sort_by_cached_key(|id| rank(heroes::display(row, id).unwrap_or(id)));
    row.insert("held_talents".into(), ids.join(" | ").into());
}
