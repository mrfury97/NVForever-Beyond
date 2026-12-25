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
        app.add_systems(Update, ingest_drawn_picks.before(nvf_play::PlaySet::Scripts));
        app.add_systems(
            Update,
            (sync_levels, sync_actor_lists, sync_actor_picks)
                .after(nvf_play::PlaySet::Scripts)
                .before(crate::residents::drive),
        );
    }
}

/// Hand `ActorWorld`'s picks over to the session `epoch` names, if they belong to another
/// (a save was restored since): the previous session's renderer pins are replaced by this
/// session's (`Game::pinned_actor_picks`) and the picks drawn under them are dropped.
/// Returns whether it handed them over.
///
/// `ActorWorld::picks_epoch` is the one marker of whose picks `ActorWorld` holds, and
/// whichever of [`ingest_drawn_picks`] (before the scripts) and [`sync_actor_picks`]
/// (after them) first sees a new epoch does the whole hand-over, so the other finding the
/// marker already moved is right, whichever order the load and the two systems come in
/// [design]. A body drawn between the load and the hand-over drew from the previous
/// session's pins; its picks are dropped here, never fed into the new session. A body
/// drawn after it draws from this session's pins, and its picks are kept (#8384).
fn adopt_session_picks(epoch: u64, g: &fnv_game::Game<'_>, aw: &ActorWorld) -> bool {
    if aw.picks_epoch.swap(epoch, std::sync::atomic::Ordering::AcqRel) == epoch {
        return false;
    }
    if let Ok(mut drawn) = aw.drawn_picks.lock() {
        drawn.clear();
    }
    if let Ok(mut pinned) = aw.pinned_picks.lock() {
        pinned.clone_from(g.pinned_actor_picks());
    }
    true
}

/// Merge leveled picks recorded during actual body spawns into `Game::pinned_actor_picks`
/// before scripts run; when `session_epoch` advanced, hand `ActorWorld` over to the new
/// session first, dropping the picks drawn under the previous one
/// ([`adopt_session_picks`]).
fn ingest_drawn_picks_for(epoch: u64, g: &mut fnv_game::Game<'_>, aw: &ActorWorld) {
    if adopt_session_picks(epoch, g, aw) {
        return;
    }
    let drained = match aw.drawn_picks.lock() {
        Ok(mut m) if !m.is_empty() => std::mem::take(&mut *m),
        _ => return,
    };
    for (seed, picks) in drained {
        g.pin_drawn_actor_picks(seed, picks);
    }
}

fn ingest_drawn_picks(script: Option<ResMut<ScriptState>>, actor_world: Option<Res<ActorWorld>>) {
    let Some(mut script) = script else { return };
    let Some(rt) = script.rt.as_mut() else { return };
    let Some(aw) = actor_world else { return };
    let epoch = rt.session_epoch();
    ingest_drawn_picks_for(epoch, &mut rt.game, &aw);
}

/// Sync `Game::pinned_actor_picks` into `ActorWorld::pinned_picks` only when the session
/// epoch or pin generation changes (zero clones or allocations on quiet frames).
#[derive(Default)]
struct ActorPicksSync {
    last: Option<(u64, u64)>,
}

impl ActorPicksSync {
    fn accept(&mut self, epoch: u64, g: &fnv_game::Game<'_>, aw: &ActorWorld) {
        let key = (epoch, g.actor_picks_gen());
        if self.last == Some(key) {
            return;
        }
        self.last = Some(key);
        // A new session: the hand-over set this session's pins and dropped the old drawn picks.
        if adopt_session_picks(epoch, g, aw) {
            return;
        }
        // Same session (or `ingest_drawn_picks` handed it over already this frame): the
        // picks still waiting in `drawn_picks` were drawn under this session's pins, so
        // they stay until `ingest_drawn_picks` pins them in `Game`.
        let extra_drawn = aw.drawn_picks.lock().ok().and_then(|d| (!d.is_empty()).then(|| d.clone()));
        if let Ok(mut pinned) = aw.pinned_picks.lock() {
            pinned.clone_from(g.pinned_actor_picks());
            for (seed, picks) in extra_drawn.into_iter().flatten() {
                let entry = pinned.entry(seed).or_default();
                for (list, pick) in picks {
                    entry.entry(list).or_insert(pick);
                }
            }
        }
    }
}

fn sync_actor_picks(script: Option<Res<ScriptState>>, actor_world: Option<Res<ActorWorld>>, mut last: Local<ActorPicksSync>) {
    let Some(rt) = script.as_ref().and_then(|s| s.rt.as_ref()) else { return };
    let Some(aw) = actor_world else { return };
    last.accept(rt.session_epoch(), &rt.game, &aw);
}

/// ActorForms is the renderer's independent record view. Copy only changed list
/// definitions, including removal on load; unchanged frames allocate nothing.
#[derive(Default)]
struct ActorListSync {
    saved: std::collections::BTreeMap<fnv_sim::FormId, Vec<(u16, fnv_sim::FormId)>>,
    session: HashMap<fnv_sim::FormId, fnv_extender::nvse_leveled::LevList>,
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
    /// The player's level, whether zone levels are locked and the reference and form tables.
    key: Option<(u16, bool, usize, usize)>,
    /// Only the multipliers read by `fnv_sim::zones::modified_by` can change an actor's
    /// level through a game setting. Compare bits so even a stored NaN compares stably.
    multipliers: [Option<u32>; fnv_sim::zones::LEVEL_MULT_SETTINGS.len()],
    settings_generation: u64,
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
        let key = (player, lock, std::ptr::from_ref(w.placed) as usize, std::ptr::from_ref(w.forms) as usize);
        // [design] Every successful setting write advances the generation. Use it to
        // skip lookups on quiet frames, not to rebuild both actor tables on every write.
        let multipliers = if self.key == Some(key) && self.settings_generation == w.settings_generation() {
            self.multipliers
        } else {
            fnv_sim::zones::LEVEL_MULT_SETTINGS.map(|(name, _)| w.setting_f32(name).map(f32::to_bits))
        };
        self.settings_generation = w.settings_generation();
        let display = fnv_sim::zones::LevelAt::plain(fnv_actor::resolve::DISPLAY_LEVEL);
        let is_actor = |r: fnv_sim::FormId| w.placed.get(r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
        if self.key == Some(key) && self.multipliers == multipliers && w.zone_overrides() == &self.overrides {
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
        self.multipliers = multipliers;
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
