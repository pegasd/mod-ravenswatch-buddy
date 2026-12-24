use super::{Row, cards, heroes, item_coach, items, number, text};

// A menu is not a pick. Require one matching grant on the first frame back.
pub(super) fn pick(before: &Row, after: &Row) -> Option<String> {
    let party = crate::coach::party(before) || crate::coach::party(after);
    if party
        && (!crate::party::local_menu(before)
            || !crate::party::confirmed_local(after)
            || text(after, "game_build") != Some("verified")
            || number(before, "game_session_size") != number(after, "game_session_size")
            || !matches!(number(before, "paused"), Some(0 | 1))
            || ["skill_menu", "item_menu", "shop"]
                .iter()
                .any(|key| number(after, key) != Some(0)))
    {
        return None;
    }
    if (!party && number(before, "paused") != Some(1))
        || number(after, "paused") != Some(0)
        || after.contains_key("selection_serial")
        || before.get("selection_blocked").is_some_and(|v| v == true)
        || number(after, "play_ms")?.checked_sub(number(before, "play_ms")?)? > 500
        || ["chapter", "hero_name", "combat_run"]
            .iter()
            .any(|key| !before.contains_key(*key) || before.get(*key) != after.get(*key))
        || [before, after].iter().any(|r| {
            text(r, "bridge_provider") != Some("native")
                || (!party
                    && (number(r, "hero_count") != Some(1)
                        || number(r, "game_session_size") != Some(1)))
                || r.contains_key("hero_binding_lost")
                || r.contains_key("transformed_hero")
        })
    {
        return None;
    }
    match text(before, "selection_kind")? {
        "talent" => {
            let old = text(before, "held_talents").unwrap_or("");
            let count = number(before, "talent_count")?;
            let held = text(after, "held_talents")?;
            let added = if count == 0 && old.is_empty() {
                held
            } else {
                held.strip_prefix(old)?.strip_prefix('|')?
            };
            if added.contains('|') || number(after, "talent_count")? != count.checked_add(1)? {
                return None;
            }
            let name = heroes::display(after, added.trim())?;
            cards(before)
                .iter()
                .any(|offer| offer == name)
                .then(|| name.to_owned())
        }
        "item_or_reward" => {
            if [before, after]
                .iter()
                .any(|r| text(r, "inventory_status") != Some("reconciled"))
                || text(before, "stock_probe_status") != Some("sampled")
            {
                return None;
            }
            let old = before.get("item_stacks")?.as_object()?;
            let new = after.get("item_stacks")?.as_object()?;
            if old.keys().any(|id| !new.contains_key(id)) {
                return None;
            }
            let mut changed = new.iter().filter(|(id, v)| old.get(*id) != Some(*v));
            let (id, value) = changed.next()?;
            let delta = value
                .as_u64()?
                .checked_sub(old.get(id).map_or(Some(0), |n| n.as_u64())?)?;
            if changed.next().is_some()
                || !matches!(delta, 1 | 2)
                || !item_coach::verified_ids(before)?.contains(id)
            {
                return None;
            }
            Some(items::name(id).to_owned())
        }
        _ => None,
    }
}
