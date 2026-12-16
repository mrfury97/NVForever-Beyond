//! Encounter zones on screen (`fnv_game::zones`, docs/spec-notes/encounter-zones.md §5):
//! the drawn actors read their leveled lists at the level the game gives each reference,
//! so the actor drawn is the one the game's rules (factions, packages, carried items)
//! speak of.
//!
//! The game's level of every placed actor is copied into `ActorWorld::levels` whenever it
//! can have changed: a zone was entered, references were fixed at a level (a cell
//! loaded), or the player's level changed. A reference whose level is not fixed yet gets
//! the level its cell's load will fix it at, so an actor drawn just before the game hears
//! of its cell is drawn as it will stay.

use crate::actors::ActorWorld;
use bevy::prelude::*;
use nvf_play::script::ScriptState;
use std::collections::HashMap;

pub struct ZonesPlugin;

impl Plugin for ZonesPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (sync_levels, sync_actor_lists).after(nvf_play::PlaySet::Activation));
    }
}

/// ActorForms is the renderer's independent record view. Copy only changed list
/// definitions, including removal on load; unchanged frames allocate nothing.
#[derive(Default)]
struct ActorListSync {
    saved: std::collections::BTreeMap<fnv_sim::FormId, Vec<(u16, fnv_sim::FormId)>>,
    session: HashMap<fnv_sim::FormId, fnv_game::nvse_leveled::LevList>,
}

impl ActorListSync {
    fn accept(&mut self, g: &fnv_game::Game<'_>, actors: &mut fnv_actor::records::ActorForms) {
        if self.saved == g.forms.actor_list_additions && self.session == g.other.lev_actors {
            return;
        }
        let keys: std::collections::BTreeSet<_> = self.saved.keys().chain(self.session.keys()).chain(g.forms.actor_list_additions.keys()).chain(g.other.lev_actors.keys()).copied().collect();
        for id in keys {
            let Some(list) = g.lev_list(id) else { continue };
            let list = fnv_actor::records::LeveledNpc {
                chance_none: list.chance_none,
                all_levels: list.flags & 1 != 0,
                entries: list.entries.iter().map(|e| (e.0, e.1)).collect(),
            };
            match g.data.sig(id).as_ref() {
                Some(b"LVLN") => { actors.leveled.insert(id, list); }
                Some(b"LVLC") => { actors.leveled_creatures.insert(id, list); }
                _ => {}
            }
        }
        self.saved.clone_from(&g.forms.actor_list_additions);
        self.session.clone_from(&g.other.lev_actors);
    }
}

fn sync_actor_lists(script: Option<Res<ScriptState>>, actor_world: Option<ResMut<ActorWorld>>, mut last: Local<ActorListSync>) {
    let Some(g) = script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game) else { return };
    let Some(mut aw) = actor_world else { return };
    last.accept(g, &mut aw.actors);
}

type LevelMap = std::collections::BTreeMap<fnv_sim::FormId, fnv_sim::zones::LevelAt>;

/// What the copy of the levels was made from. A reference not fixed reads its zone's level
/// or the player's (`World::level_at_with_zone_lock`), changed by its level modifier, so
/// between full passes only the references whose fixed level changed, and those of the
/// zones whose level changed, can read another level.
#[derive(Default)]
struct LevelSync {
    /// The player's level, whether zone levels are locked, the run-time settings' state and
    /// which reference and form tables the world reads: any change asks every actor again.
    key: Option<(u16, bool, u64, usize, usize)>,
    /// The session's zone overrides the zones below were found with (a change: full pass).
    overrides: fnv_sim::world::ZoneSession,
    zones: std::collections::BTreeMap<fnv_sim::FormId, u16>,
    fixed: LevelMap,
    /// The placed actors by the zone governing each (`World::zone_of`), at the last full pass.
    by_zone: HashMap<fnv_sim::FormId, Vec<fnv_sim::FormId>>,
}

/// How the copy changes: made anew, or some references read again (`None`: back to the
/// display level, so left out of the copy).
enum LevelUpdate {
    Full(HashMap<u32, fnv_sim::zones::LevelAt>),
    Some(Vec<(u32, Option<fnv_sim::zones::LevelAt>)>),
}

/// The references whose fixed level was added, changed or removed between `old` and `new`.
fn fixed_changes<'a>(old: &'a LevelMap, new: &'a LevelMap) -> impl Iterator<Item = fnv_sim::FormId> + 'a {
    new.iter().filter(|(r, l)| old.get(r) != Some(l)).map(|(r, _)| *r)
        .chain(old.keys().filter(|r| !new.contains_key(r)).copied())
}

/// The zones whose level was set, changed or forgotten between `old` and `new`.
fn zone_changes<'a>(old: &'a std::collections::BTreeMap<fnv_sim::FormId, u16>, new: &'a std::collections::BTreeMap<fnv_sim::FormId, u16>) -> impl Iterator<Item = fnv_sim::FormId> + 'a {
    new.iter().filter(|(z, l)| old.get(z) != Some(l)).map(|(z, _)| *z)
        .chain(old.keys().filter(|z| !new.contains_key(z)).copied())
}

/// Every placed actor's level as the game gives it, those above the display level only:
/// what the copy holds.
fn full_levels(w: &fnv_sim::World<'_>, player: u16, lock: bool) -> HashMap<u32, fnv_sim::zones::LevelAt> {
    let display = fnv_sim::zones::LevelAt::plain(fnv_actor::resolve::DISPLAY_LEVEL);
    w.placed.refs.iter()
        .filter(|(_, p)| matches!(&p.sig, b"ACHR" | b"ACRE"))
        .map(|(&r, _)| (r.0, w.level_at_with_zone_lock(r, player, lock)))
        .filter(|(_, l)| *l != display)
        .collect()
}

impl LevelSync {
    /// What changed in the copy since the last call, `None` when nothing did. `player` and
    /// `lock` are those `SimState::leveled_at` reads the levels with.
    fn sync(&mut self, w: &fnv_sim::World<'_>, player: u16, lock: bool) -> Option<LevelUpdate> {
        let key = (player, lock, w.settings_generation(), std::ptr::from_ref(w.placed) as usize, std::ptr::from_ref(w.forms) as usize);
        let display = fnv_sim::zones::LevelAt::plain(fnv_actor::resolve::DISPLAY_LEVEL);
        let is_actor = |r: fnv_sim::FormId| w.placed.get(r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
        if self.key == Some(key) && w.zone_overrides() == &self.overrides {
            // [design] #2956 follow-up and #2866: every placed actor of the game again at
            // each cell load, and at each zone entered, was 9-10 ms of the frame
            // [observed 2026-11-19, `profile hitch`; #2866: 10.2-10.8 ms].
            let zones_same = w.zone_levels() == &self.zones;
            let fixed_same = w.fixed_levels() == &self.fixed;
            if zones_same && fixed_same { return None; }
            let mut again: std::collections::BTreeSet<fnv_sim::FormId> = fixed_changes(&self.fixed, w.fixed_levels()).filter(|r| is_actor(*r)).collect();
            for z in zone_changes(&self.zones, w.zone_levels()) {
                again.extend(self.by_zone.get(&z).into_iter().flatten().copied());
            }
            self.zones.clone_from(w.zone_levels());
            self.fixed.clone_from(w.fixed_levels());
            let changed = again.into_iter().map(|r| {
                let at = w.level_at_with_zone_lock(r, player, lock);
                (r.0, (at != display).then_some(at))
            }).collect();
            return Some(LevelUpdate::Some(changed));
        }
        self.key = Some(key);
        self.overrides.clone_from(w.zone_overrides());
        self.zones.clone_from(w.zone_levels());
        self.fixed.clone_from(w.fixed_levels());
        self.by_zone.clear();
        for (&r, p) in w.placed.refs.iter() {
            if !matches!(&p.sig, b"ACHR" | b"ACRE") { continue; }
            if let Some(z) = w.zone_of(r) { self.by_zone.entry(z).or_default().push(r); }
        }
        Some(LevelUpdate::Full(full_levels(w, player, lock)))
    }
}

impl LevelUpdate {
    fn apply(self, levels: &mut HashMap<u32, fnv_sim::zones::LevelAt>) {
        match self {
            LevelUpdate::Full(all) => {
                debug!("zones: {} actor reference(s) read leveled lists above the display level", all.len());
                *levels = all;
            }
            LevelUpdate::Some(changed) => for (r, at) in changed {
                match at { Some(at) => { levels.insert(r, at); } None => { levels.remove(&r); } }
            },
        }
    }
}

fn sync_levels(script: Option<Res<ScriptState>>, sim: Option<Res<nvf_play::sim::SimState>>, actor_world: Option<Res<ActorWorld>>, mut last: Local<LevelSync>) {
    let Some(script) = script else { return };
    let Some(rt) = script.rt.as_ref() else { return };
    let (Some(aw), Some(sim)) = (actor_world, sim) else { return };
    let g = &rt.game;
    // The world played is the simulation's: outside a game turn `g.world` is an empty
    // stand-in (`nvf_play::script::with_world`) with no fixed levels. The level and lock
    // are those `SimState::leveled_at` reads with.
    let w = &sim.world;
    let player = g.player.level.map_or(w.config().player_level, |l| l.clamp(1, i32::from(u16::MAX)) as u16);
    let Some(update) = last.sync(w, player, !g.tweaks.no_lock_encounter_zone_levels) else { return };
    if let Ok(mut l) = aw.levels.lock() {
        update.apply(&mut l);
    };
}

#[cfg(test)]
mod actor_list_tests;

#[cfg(test)]
mod level_sync_tests;
