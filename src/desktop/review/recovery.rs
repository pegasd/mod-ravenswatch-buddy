use super::*;

// Display-only evidence from a confirmed solo hero. Never feed estimated
// stacks into scoring, checkpoint verification or the live inventory.
#[derive(Default)]
pub(super) struct Build {
    known: Row,
    serial: u64,
}

impl Build {
    pub fn update(&mut self, row: &mut Row) {
        let lost = row.get("hero_binding_lost") == Some(&Value::Bool(true));
        if !lost {
            self.known.clear();
            self.serial = 0;
            if num(row, "hero_count") != Some(1)
                || num(row, "game_session_size") != Some(1)
                || !row.contains_key("hero_name")
                || !row.contains_key("hp")
            {
                return;
            }
            for key in [
                "hero_name",
                "held_talents",
                "talent_tiers",
                "checkpoint_damage",
                "checkpoint_play_ms",
                "grant_totals",
            ] {
                if let Some(value) = row.get(key) {
                    self.known.insert(key.into(), value.clone());
                }
            }
            if text(row, "inventory_status") == "reconciled"
                && let Some(v) = row.get("item_stacks")
            {
                self.known.insert("item_stacks".into(), v.clone());
            }
        } else if self.known.is_empty() || self.known.get("hero_name") != row.get("hero_name") {
            return;
        }
        if lost
            && (row.get("grant_totals") != self.known.get("grant_totals")
                || matches!(text(row, "grant_history"), "removal" | "unresolved"))
        {
            self.known.remove("item_stacks");
        }
        // The rolling event buffer repeats entries. Only count confirmations
        // after the last good sample, never a proposal or a guessed duplicate.
        for i in 1..=12 {
            let Some(serial) = num(row, &format!("choice_{i}_serial")) else {
                continue;
            };
            if serial <= self.serial {
                continue;
            }
            self.serial = serial;
            if !lost {
                continue;
            }
            let field = |key| text(row, &format!("choice_{i}_{key}"));
            match field("event") {
                "skill_selected" => self.learn(row, field("skill_name"), field("skill_rarity")),
                "object_selected" => self.pick(field("object_name")),
                "sandman_buy" => self.pick(field("article_name")),
                "gameplay:RESET_SKILLS" => {
                    self.known.remove("held_talents");
                    self.known.remove("talent_tiers");
                }
                event if event.starts_with("gameplay:REMOVE_") && event.contains("OBJECT") => {
                    self.known.remove("item_stacks");
                }
                _ => {}
            }
        }
        if lost {
            for (key, value) in &self.known {
                if key != "grant_totals" {
                    row.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
        }
    }

    fn learn(&mut self, row: &Row, id: &str, rarity: &str) {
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
        if held.is_empty()
            || held
                .split('|')
                .any(|s| heroes::display(row, s.trim()) == Some(name))
        {
            return;
        }
        self.known
            .insert("held_talents".into(), format!("{held} | {id}").into());
        let tiers = text(&self.known, "talent_tiers");
        self.known.insert(
            "talent_tiers".into(),
            format!("{tiers} | {id}={tier}").into(),
        );
    }

    fn pick(&mut self, id: &str) {
        let Some(item) = items::catalog_item(id).filter(|m| m.rarity != "Powerups") else {
            return;
        };
        let Some(stacks) = self
            .known
            .get_mut("item_stacks")
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        let n = num(stacks, &item.id).unwrap_or_default();
        if n == 0 || !matches!(item.rarity.as_str(), "Legendary" | "Cursed") {
            stacks.insert(item.id.clone(), n.saturating_add(1).into());
        }
    }
}
