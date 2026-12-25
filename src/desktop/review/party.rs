use super::*;

// Never carry a selection by damage rank or across a controller reset.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(crate) struct Member {
    chapter: Option<u64>,
    epoch: Option<u64>,
    slot: Option<u64>,
    identity: String,
}

impl Frame {
    pub(crate) fn member(&self, index: usize) -> Option<Member> {
        if index == 0 {
            return None;
        }
        let p = self.row(index)?;
        let slot = num(p, "slot");
        Some(Member {
            chapter: num(&self.party[0], "chapter"),
            epoch: num(p, "epoch"),
            slot,
            identity: if slot.is_some() {
                String::new()
            } else {
                hero(p).to_owned()
            },
        })
    }

    pub(crate) fn selected(&self, selected: Option<&Member>) -> usize {
        let Some(key) = selected else { return 0 };
        let mut matches = (1..self.party.len()).filter(|&i| self.member(i).as_ref() == Some(key));
        match (matches.next(), matches.next()) {
            (Some(i), None) => i,
            _ => 0,
        }
    }
}

pub(super) fn observations(rows: &mut Vec<Row>) {
    if !rows[0].contains_key("party_1_label") {
        return;
    }
    for i in 1..=3 {
        let prefix = format!("party_{i}_");
        let mut peer: Row = rows[0]
            .iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(&prefix)?.to_owned(), v.clone())))
            .collect();
        if peer.remove("label").is_none() {
            continue;
        }
        // Older files stored the SDK's guessed player label here.
        let name = crate::party::matched_pick(&rows[0], i)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Ally {i}"));
        peer.insert("hero_name".into(), name.into());
        peer.insert("peer_partial".into(), true.into());
        rows.push(peer);
    }
}

// A teammate's first hit can fall between the last sample and the score page.
// Slots are valid only within one map. Never join these rows by damage rank.
pub(super) fn finish(rows: &mut Arc<[Row]>, result: &Row) {
    let local = &rows[0];
    let Some(run) = num(local, "combat_run").filter(|&n| n > 0) else {
        return;
    };
    let Some(epoch) =
        num(local, "party_epoch").or_else(|| rows.get(1).and_then(|p| num(p, "epoch")))
    else {
        return;
    };
    if num(result, "final_run") != Some(run)
        || (result.contains_key("final_party_epoch")
            && num(result, "final_party_epoch") != Some(epoch))
        || rows[1..].iter().any(|p| {
            p.get("peer_partial") != Some(&Value::Bool(true)) || num(p, "epoch") != Some(epoch)
        })
    {
        return;
    }
    let limit = crate::party::size(local).unwrap_or(rows.len());
    for i in 1..=3 {
        let prefix = format!("final_party_{i}_");
        let Some(slot) = num(result, &format!("{prefix}slot")).filter(|s| (1..=4).contains(s))
        else {
            continue;
        };
        if num(result, &format!("{prefix}epoch")) != Some(epoch)
            || (1..=3)
                .any(|j| i != j && num(result, &format!("final_party_{j}_slot")) == Some(slot))
        {
            continue;
        }
        let mut matches = (1..rows.len()).filter(|&j| num(&rows[j], "slot") == Some(slot));
        let existing = matches.next();
        if matches.next().is_some() || (existing.is_none() && rows.len() >= limit) {
            continue;
        }
        let mut fresh = Row::new();
        let p = match existing {
            Some(j) => &mut Arc::make_mut(rows)[j],
            None => &mut fresh,
        };
        let mut marker = Row::new();
        marker.insert("final_run".into(), result["final_run"].clone());
        p.insert("combat_run".into(), result["final_run"].clone());
        for (k, v) in result {
            if let Some(key) = k.strip_prefix(&prefix) {
                let key = key
                    .strip_prefix("enemy_")
                    .filter(|k| k.starts_with("damage_"))
                    .unwrap_or(key);
                marker.insert(format!("final_{key}"), v.clone());
            }
        }
        combat::apply_final(p, &marker);
        for key in ["enemy_hits", "enemy_kills"] {
            if let Some(n) = num(&marker, &format!("final_{key}"))
                && n >= num(p, key).unwrap_or_default()
            {
                p.insert(key.into(), n.into());
            }
        }

        if existing.is_none()
            && combat::KINDS.iter().any(|kind| {
                fresh
                    .get(&format!("enemy_damage_{kind}"))
                    .and_then(Value::as_f64)
                    .is_some_and(|v| v > 0.)
            })
        {
            fresh.insert("peer_partial".into(), true.into());
            fresh.insert("hero_name".into(), format!("Ally {}", rows.len()).into());
            fresh.insert("epoch".into(), epoch.into());
            fresh.insert("slot".into(), slot.into());
            let mut players = rows.to_vec();
            players.push(fresh);
            *rows = players.into();
        }
    }
}

// The final actor can disappear one sample before the result page.
// Recover only the displayed hero, never lobby names or gameplay state.
pub(super) fn ending_identity(last: &mut Frame, prev: &Frame, result: &Row) {
    let local = &last.party[0];
    let prior = &prev.party[0];
    let Some(run) = num(local, "combat_run").filter(|n| *n > 0) else {
        return;
    };
    if prev.gap
        || last.ms.saturating_sub(prev.ms) > 1500
        || num(result, "final_run") != Some(run)
        || num(prior, "combat_run") != Some(run)
        || text(local, "roster_status") != "uncertain"
        || local.contains_key("lobby_allies")
        || local.get("local_confirmed") != Some(&Value::Bool(true))
        || num(local, "is_connected_to_session") != Some(1)
        || hero(local) != hero(prior)
        || num(local, "chapter").is_none()
        || num(local, "game_session_size") != num(prior, "game_session_size")
    {
        return;
    }
    for i in 1..last.party.len() {
        let Some(member) = last.member(i) else {
            continue;
        };
        let (Some(slot), Some(epoch)) = (member.slot, member.epoch) else {
            continue;
        };
        let j = prev.selected(Some(&member));
        if j == 0
            || last.selected(Some(&member)) != i
            || num(result, "final_party_epoch") != Some(epoch)
            || num(&last.party[0], "party_epoch") != Some(epoch)
            || last.party[0].contains_key(&format!("party_{i}_pick"))
            || !last.party[i].contains_key("peer_partial")
            || (1..=3)
                .filter(|n| num(result, &format!("final_party_{n}_slot")) == Some(slot))
                .count()
                != 1
        {
            continue;
        }
        if let Some(name) = crate::party::matched_pick(prior, j) {
            Arc::make_mut(&mut last.party)[i].insert("hero_name".into(), name.into());
        }
    }
}

// Combat summaries alone cannot establish pickups or talent upgrades.
pub(super) fn build_changes(prev: &Frame, current: &Frame, changes: &mut Vec<(Kind, String)>) {
    if prev.gap || current.gap {
        return;
    }
    for (i, p) in current.party.iter().enumerate().skip(1) {
        if p.contains_key("peer_partial") || !heroes::known(hero(p)) {
            continue;
        }
        let Some(key) = current.member(i) else {
            continue;
        };
        let j = prev.selected(Some(&key));
        if j == 0 || current.selected(Some(&key)) != i {
            continue;
        }
        let old = &prev.party[j];
        if hero(old) != hero(p)
            || [p, old].iter().any(|r| {
                r.contains_key("peer_partial")
                    || r.contains_key("transformed_hero")
                    || r.contains_key("hero_binding_lost")
                    || r.contains_key("hero_unresolved")
                    || r.contains_key("review_reload")
            })
        {
            continue;
        }
        if [p, old].iter().all(|r| {
            text(r, "inventory_status") == "reconciled"
                && r.get("item_stacks").is_some_and(Value::is_object)
        }) && p.get("item_stacks") != old.get("item_stacks")
        {
            let before = stacks(old);
            for (id, n) in stacks(p) {
                if n > before.get(&id).copied().unwrap_or_default()
                    && items::catalog_item(&id).is_some_and(|it| it.rarity != "Powerups")
                {
                    changes.push((
                        Kind::Item,
                        format!("{} · {} ×{n}", hero(p), items::name(&id)),
                    ));
                }
            }
        }
        if p.get("talent_tiers") != old.get("talent_tiers") {
            let before = talents(old);
            for (name, tier) in talents(p) {
                if !tier.is_empty()
                    && before
                        .iter()
                        .any(|(t, v)| t == &name && !v.is_empty() && v != &tier)
                {
                    changes.push((Kind::Talent, format!("{} · {name} · {tier}", hero(p))));
                }
            }
        }
    }
}

// A single change in a duo can only belong to the partner if the local
// hero stayed standing. With three players the shared count is ambiguous.
pub(super) fn standing_partner<'a>(prev: &Frame, current: &'a Frame) -> Option<&'a str> {
    if prev.gap
        || current.gap
        || current.ms.saturating_sub(prev.ms) > 1500
        || prev.member(1)? != current.member(1)?
    {
        return None;
    }
    let a = &prev.party[0];
    let b = &current.party[0];
    for row in [a, b] {
        if num(row, "game_session_size")? != 2
            || num(row, "is_connected_to_session")? != 1
            || row.get("hp")?.as_f64()? <= 0.
            || num(row, "party_1_epoch")? != num(row, "party_epoch")?
        {
            return None;
        }
    }
    let partner = crate::party::matched_pick(b, 1)?;
    (num(a, "combat_run")? == num(b, "combat_run")?
        && num(a, "chapter")? == num(b, "chapter")?
        && hero(a) == hero(b)
        && partner == crate::party::matched_pick(a, 1)?
        && matches!(
            (crate::party::down(a)?, crate::party::down(b)?),
            (0, 1) | (1, 0)
        ))
    .then_some(partner)
}

// Death's Door can expire without a revival. Only name a single corresponding
// health transition. A shared feather debit says nothing about who stood up.
pub(super) fn health_transition<'a>(prev: &Frame, current: &'a Frame) -> Option<&'a str> {
    let a = &prev.party[0];
    let b = &current.party[0];
    let before = crate::party::down(a)?;
    let after = crate::party::down(b)?;
    let size = current.party.len();
    if before.abs_diff(after) != 1
        || prev.gap
        || current.gap
        || current.ms.checked_sub(prev.ms)? > 1500
        || prev.party.len() != size
        || num(a, "chapter")? != num(b, "chapter")?
        || num(a, "combat_run")? != num(b, "combat_run")?
        || [a, b].iter().any(|r| {
            !crate::party::confirmed_local(r)
                || num(r, "hero_count") != Some(size as u64)
                || text(r, "bridge_provider") != "native"
                || text(r, "game_build") != "verified"
        })
    {
        return None;
    }
    let mut changed = None;
    for (i, (old, new)) in prev.party.iter().zip(current.party.iter()).enumerate() {
        if hero(old) != hero(new) || hero(new) == "Unknown hero" {
            return None;
        }
        if i > 0
            && (num(old, "epoch")? != num(new, "epoch")?
                || [old, new].iter().any(|r| {
                    num(r, "slot") != Some(i as u64)
                        || r.get("observed_health") != Some(&Value::Bool(true))
                }))
        {
            return None;
        }
        let hp = |r: &Row| r.get("hp")?.as_f64().filter(|v| *v >= 0.);
        let was_up = hp(old)? > 0.;
        let up = hp(new)? > 0.;
        if up != was_up {
            if changed.is_some() || up != (after < before) {
                return None;
            }
            changed = Some(hero(new));
        }
    }
    changed.filter(|name| current.party.iter().filter(|r| hero(r) == *name).count() == 1)
}
