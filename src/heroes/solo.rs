use super::{Row, identify};
use serde_json::Value;

#[derive(Default)]
pub(crate) struct Solo {
    owner: Option<Row>,
}

impl Solo {
    // When the SDK switches away from the player, the scene still has the run
    // and group level. Never identify an actor from a zero health/balance value.
    pub fn observe(&mut self, row: &mut Row) {
        let n = |k| row.get(k).and_then(Value::as_u64);
        if n("hero_count") != Some(1)
            || n("game_session_size") != Some(1)
            || n("combat_run").unwrap_or(0) == 0
            || n("chapter").is_none()
            || n("level").is_none()
            || row.contains_key("buddy_status")
            || row.contains_key("party_rows")
            || row.contains_key("transformed_hero")
            || row.contains_key("hero_unresolved")
        {
            self.owner = None;
            return;
        }
        let recovered = row.get("hero_binding_lost") == Some(&Value::Bool(true));
        if !recovered && row.contains_key("hero_name") {
            self.owner = identify(row)
                .filter(|h| h.name != "Sun Wukong" && row.contains_key("hp"))
                .map(|_| {
                    [
                        "hero_name",
                        "hero_rank",
                        "level",
                        "chapter",
                        "combat_run",
                        "current_map_id",
                        "random_seed",
                        "resume_chapter",
                        "resume_level",
                        "resume_shards",
                    ]
                    .into_iter()
                    .filter_map(|k| Some((k.into(), row.get(k)?.clone())))
                    .collect()
                });
            return;
        }
        let Some(owner) = &mut self.owner else { return };
        if crate::library::restarted(owner, row)
            || [
                "chapter",
                "current_map_id",
                "random_seed",
                "resume_chapter",
                "resume_level",
                "resume_shards",
            ]
            .iter()
            .any(|&k| owner.get(k) != row.get(k))
            || ["hero_template", "hp", "max_hp", "talent_count"]
                .iter()
                .any(|&k| row.contains_key(k))
            || row
                .get("held_talents")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        {
            self.owner = None;
            return;
        }
        owner.insert("level".into(), row["level"].clone());
        for key in ["hero_name", "hero_rank"] {
            if let Some(value) = owner.get(key) {
                row.insert(key.into(), value.clone());
            }
        }
        row.insert("hero_binding_lost".into(), true.into());
        for key in ["shards", "rerolls", "armor", "held_talents", "talent_tiers"] {
            row.remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Row {
        json!({"hero_count":1,"game_session_size":1,"combat_run":2,"chapter":1,"level":7,"shards":0,"rerolls":0}).as_object().unwrap().clone()
    }

    #[test]
    fn only_a_matching_solo_scene_can_keep_its_owner() {
        for delta in [
            json!({"hero_count":2}),
            json!({"game_session_size":2}),
            json!({"hero_unresolved":true}),
            json!({"chapter":2}),
            json!({"level":6}),
            json!({"combat_run":3}),
            json!({"buddy_status":"ready"}),
            json!({"hero_template":"Hero_Piper"}),
            json!({"transformed_hero":"Merlin"}),
            json!({"hp":0}),
        ] {
            let mut state = Solo::default();
            let mut owner = sample();
            owner.extend(
                json!({"hero_name":"Pied Piper","hp":12})
                    .as_object()
                    .unwrap()
                    .clone(),
            );
            state.observe(&mut owner);
            assert_eq!(owner["shards"], 0);
            let mut row = sample();
            row.extend(delta.as_object().unwrap().clone());
            state.observe(&mut row);
            assert!(!row.contains_key("hero_binding_lost"));
            let mut later = sample();
            state.observe(&mut later);
            assert!(!later.contains_key("hero_name"));
        }
    }
}
