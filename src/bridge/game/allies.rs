//! Remote heroes share the local session but need not have a score record.
use super::{CHARACTER, ENTITY, HERO, Image, Region, health, name, resource, valid};
use crate::coach::Row;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const SCORE_CLASS: u64 = 0xf07e68;
pub(super) const SESSION: u64 = 0xf21518;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Peer {
    controller: u64,
    entity: u64,
    character: u64,
    hero: &'static str,
}

fn identify(game: &impl Image, controller: u64, session: u64) -> Option<Peer> {
    if !valid(controller)
        || !game.typed(controller, HERO)
        || game.bytes::<1>(controller + 0x1dc8)? != [0]
        || game.ptr(controller + 0x1dd0)? != session
    {
        return None;
    }
    let entity = game.ptr(controller + 8)?;
    let character = game.ptr(controller + 0x2f8)?;
    if !game.typed(entity, ENTITY)
        || !game.typed(character, CHARACTER)
        || game.ptr(character + 8)? != entity
    {
        return None;
    }
    let hero = name(&resource(game, entity)?)?;
    Some(Peer {
        controller,
        entity,
        character,
        hero,
    })
}

#[derive(Default)]
pub(super) struct Tracker {
    context: Option<(u64, u64, usize)>,
    peers: Vec<Peer>,
    ranges: Vec<Region>,
    buffer: Vec<u8>,
    retry: Option<Instant>,
    epoch: u64,
}

impl Tracker {
    fn reset(&mut self) {
        self.context = None;
        self.clear_peers();
    }

    fn clear_peers(&mut self) {
        self.peers.clear();
        self.ranges.clear();
        self.retry = None;
        self.epoch += 1;
    }

    pub(super) fn observe(&mut self, game: &impl Image, local: u64, row: &mut Row) {
        let Some(count @ 2..=4) = row.get("game_session_size").and_then(Value::as_u64) else {
            if self.context.is_some() {
                self.reset()
            }
            return;
        };
        let count = count as usize;
        let Some(session) = game.ptr(local + 0x1dd0).filter(|s| game.typed(*s, SESSION)) else {
            self.reset();
            return;
        };
        let Some(owner) = super::binding(game, local) else {
            self.reset();
            return;
        };
        let key = (local, session, count);
        if self.context == Some(key) && crate::party::reduced_session(row) {
            // The session keeps its original size after a peer leaves.
            // Preserve only local menu access, never the lost roster.
            if !self.peers.is_empty() || !self.ranges.is_empty() || self.retry.is_some() {
                self.clear_peers();
            }
            row.insert("local_menu_bound".into(), true.into());
            return;
        }
        if row.get("hero_count").and_then(Value::as_u64) != Some(count as u64)
            || !crate::party::compatible(row, count)
        {
            self.reset();
            return;
        }
        if self.context != Some(key) {
            self.reset();
            self.context = Some(key);
        }
        row.insert("local_confirmed".into(), true.into());
        row.insert("ally_meter".into(), false.into());
        if self.peers.len() < count - 1 {
            // Menus and local recommendations take priority over teammate discovery.
            if ["item_menu", "skill_menu", "shop"]
                .iter()
                .any(|k| row.get(*k) == Some(&Value::from(1)))
            {
                return;
            }
            self.discover(game, local, session, count - 1, owner.entity);
            return;
        }
        let mut rows = vec![json!({})];
        // Usually absent for remote heroes. Never substitute the local record or
        // read a shared score as two independent players.
        let scores: Vec<_> = self
            .peers
            .iter()
            .map(|p| game.ptr(p.controller + 0x1df0))
            .collect();
        for (i, p) in self.peers.iter().enumerate() {
            let hp = health(game, p.entity, p.character);
            if identify(game, p.controller, session) != Some(*p) || p.entity == owner.entity {
                self.reset();
                return;
            }
            let Some((hp, max_hp)) = hp else {
                self.reset();
                return;
            };
            let mut peer = json!({"hero_name":p.hero,"slot":i+1,"epoch":self.epoch,
                "hp":hp,"max_hp":max_hp,"peer_partial":true,"observed_health":true});
            if let Some(record) = scores[i]
                && record != owner.score
                && scores.iter().filter(|&&s| s == Some(record)).count() == 1
                && game.typed(record, SCORE_CLASS)
                && let Some((total, parts)) = super::score(game, record)
                && total > 0.
                && game.ptr(p.controller + 0x1df0) == Some(record)
            {
                peer["damage"] = total.into();
                peer["bridge_provider"] = "native".into();
                for (kind, amount) in super::SCORE_KINDS.into_iter().zip(parts) {
                    peer[format!("dealt_{kind}")] = amount.into();
                }
            }
            rows.push(peer);
        }
        if game.ptr(local + 0x1dd0) == Some(session) && super::binding(game, local) == Some(owner) {
            if rows[1..].iter().all(|p| p.get("damage").is_some()) {
                row.insert("ally_meter".into(), true.into());
            }
            row.insert("party_rows".into(), rows.into());
        }
    }

    fn discover(&mut self, game: &impl Image, local: u64, session: u64, needed: usize, owner: u64) {
        if self.retry.is_some_and(|t| Instant::now() < t) {
            return;
        }
        if self.ranges.is_empty() {
            self.ranges = super::menus::search_order(game.regions(), Some(local));
        }
        let needle = (game.base() + HERO).to_le_bytes();
        let find = memchr::memmem::Finder::new(&needle);
        self.buffer.resize(256 * 1024, 0);
        let start = Instant::now();
        // At most 8 MiB per poll. Stop scanning once the whole party is accounted for.
        for _ in 0..32 {
            if start.elapsed() >= Duration::from_millis(3) {
                break;
            }
            let Some(range) = self.ranges.last_mut() else {
                self.retry = Some(Instant::now() + Duration::from_secs(10));
                self.peers.clear();
                break;
            };
            let addr = range.start;
            let len = self.buffer.len().min((range.end - addr) as usize);
            range.start += len as u64;
            if range.is_empty() {
                self.ranges.pop();
            }
            if !game.copy(addr, &mut self.buffer[..len]) {
                continue;
            }
            for offset in find.find_iter(&self.buffer[..len]) {
                let addr = addr + offset as u64;
                if addr == local {
                    continue;
                }
                if let Some(p) = identify(game, addr, session)
                    && p.entity != owner
                    && !self.peers.iter().any(|other| other.entity == p.entity)
                    && health(game, p.entity, p.character).is_some()
                {
                    self.peers.push(p);
                    if self.peers.len() == needed {
                        self.ranges.clear();
                        return;
                    }
                }
            }
        }
    }
}
