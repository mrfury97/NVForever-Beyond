//! Fast travel from the World Map (docs/spec-notes/fast-travel.md).
//!
//! - A click on a marker of the World Map, or the controller's A on one (or the test
//!   aid's `travel=`) is a [`FastTravelAsk`]; [`answer`] tries the refusals (§2,
//!   [`refusal`]) and puts up the
//!   question box ([`Popup`]): "Do you want to travel to …?" with Yes and No, or the
//!   refusal's text with OK. The DATA page draws the box over the map and takes its keys
//!   and clicks (`super::take_input`); Yes is a [`FastTravelConfirmed`].
//! - [`go`] puts the Pip-Boy away and keeps the trip; once the game runs again
//!   ([`depart`]) the trip goes out as a door's does (`crate::loading::TravelRequest`),
//!   the clock moves on by the travel time ([`travel_hours`], the straight distance to the spot;
//!   a trip into an interior or another worldspace has no distance and moves it by none [design];
//!   none in a co-op game, [`trip_hours`], and so none for a trip to a player either)
//!   and the player's teammates
//!   come along (`fnv_game::Game::bring_teammates`).

use fnv_extender::traits::*;
use super::{read, DataState};
use crate::hitvol::HitVolumes;
use crate::loading::TravelRequest;
use crate::menu::model::Command;
use crate::menu::MenuInput;
use crate::music::MusicCues;
use crate::phys::PhysState;
use crate::script::ScriptState;
use crate::sim::SimState;
use crate::wait::HourPassed;
use crate::{Location, PlayState, PlayWorld, Travel};
use bevy::prelude::*;
use fnv_sim::settings::Setting;
use fnv_sim::FormId;

/// A click on a map marker of the World Map, or the controller's A on one (or the test
/// aid's `travel=`): ask to go there.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct FastTravelAsk(pub u32);

/// The player answered Yes to the world map's travel question.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct FastTravelConfirmed(pub u32);

/// A confirmed trip cleared the pre-travel callbacks and may now start.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct FastTravelGo(pub u32);

/// Why the player cannot travel now (fast-travel.md §2), in the order they are tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Undiscovered,
    /// A co-op player's head on the map: that player is down or has lost its connection,
    /// so there is nobody to travel to.
    PlayerAway,
    /// A co-op player's head: that player is in a fight or somewhere fast travel to them is
    /// turned off (`nvf_coop::net::more_flag`).
    PlayerBusy,
    Script,
    Place,
    InAir,
    Combat,
    HostilesNear,
    Encumbered,
    /// The player's No Travel on a Crippled Leg tweak [design: docs/design/tweaks.md].
    CrippledLeg,
    /// The player's Fast Travel Costs a Bottle tweak, with no bottle carried [design: docs/design/tweaks.md].
    NoBottle,
}

impl Refusal {
    pub const ALL: [Refusal; 11] = [Refusal::Undiscovered, Refusal::PlayerAway, Refusal::PlayerBusy, Refusal::Script, Refusal::Place, Refusal::InAir, Refusal::Combat, Refusal::HostilesNear, Refusal::Encumbered, Refusal::CrippledLeg, Refusal::NoBottle];

    /// The game setting holding the refusal's text [documented: GECK wiki, game settings
    /// list].
    pub fn setting(self) -> &'static str {
        match self {
            Refusal::Undiscovered => "sNoFastTravelUndiscovered",
            // No game setting holds this: NVForever's words only.
            Refusal::PlayerAway | Refusal::PlayerBusy => "",
            Refusal::Script => "sNoFastTravelScriptBlock",
            Refusal::Place => "sNoFastTravelCell",
            Refusal::InAir => "sNoFastTravelInAir",
            Refusal::Combat => "sNoFastTravelCombat",
            Refusal::HostilesNear => "sNoFastTravelHostileActorsNear",
            Refusal::Encumbered => "sNoFastTravelOverencumbered",
            // No game setting holds these: NVForever's words only.
            Refusal::CrippledLeg | Refusal::NoBottle => "",
        }
    }

    /// NVForever's own text where no plugin sets the setting [design: our own words,
    /// #2984]; the script one stands in for `sNoFastTravelScriptBlock`, which FalloutNV.esm sets [observed].
    /// The place one is the original's, seen on a click on a World Map marker from inside
    /// the Goodsprings store [observed: screen-strings-observed.md, o40k_travel.050] (the
    /// original shows it as a HUD notice, not a box).
    fn own_text(self) -> &'static str {
        match self {
            Refusal::Undiscovered => "That place has not been found yet.",
            Refusal::PlayerAway => fnv_util::words::tr("That player cannot be reached right now."),
            Refusal::PlayerBusy => fnv_util::words::tr("That player is busy: try again in a moment."),
            Refusal::Script => "Fast travel is blocked here for now.",
            Refusal::Place => "You cannot fast travel from this location.",
            Refusal::InAir => "Fast travel needs ground under your feet.",
            Refusal::Combat => "Fast travel waits until the fight is over.",
            Refusal::HostilesNear => "Fast travel cannot start with enemies close by.",
            Refusal::Encumbered => "Too much weight to fast travel.",
            Refusal::CrippledLeg => "Fast travel is not possible on a crippled leg.",
            // Shown only when the load order has none of the bottles' records; otherwise
            // [`bottle_refusal`] names them.
            Refusal::NoBottle => "Fast travel needs a bottle for the trip.",
        }
    }
}

/// What the place and the player are like when a travel is asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Checks {
    /// The marker is a travel target (found, its Can Travel To flag, ShowMap's or
    /// ShowAllMapMarkers' canTravel).
    pub target: bool,
    /// A co-op player's head: that player is down or out of touch.
    pub player_away: bool,
    pub player_busy: bool,
    /// EnableFastTravel 0 holds.
    pub script_block: bool,
    /// The place forbids it: an interior, or a worldspace flagged against it
    /// (`fnv_game::fast_travel::place_forbids`).
    pub place: bool,
    pub in_air: bool,
    pub combat: bool,
    pub hostiles_near: bool,
    pub encumbered: bool,
    /// A leg is crippled and the tweak refuses travel then.
    pub crippled_leg: bool,
    /// The bottle tweak is on and the player carries none of its bottles.
    pub no_bottle: bool,
}

/// The player's fast-travel tweaks [design: docs/design/tweaks.md], by the rule
/// GetPCCanFastTravel shares (`fnv_game::fast_travel::Tweakable::apply`): No Fast Travel
/// refuses as a script's block does; the others drop their refusal.
pub fn tweak_checks(c: &mut Checks, t: &crate::tweaks::TweakSettings) {
    let mut k = fnv_game::fast_travel::Tweakable { script_block: c.script_block, place: c.place, in_air: c.in_air, hostiles_near: c.hostiles_near, encumbered: c.encumbered };
    k.apply(&t.game);
    (c.script_block, c.place, c.in_air, c.hostiles_near, c.encumbered) = (k.script_block, k.place, k.in_air, k.hostiles_near, k.encumbered);
}

/// The first refusal that applies, if any.
pub fn refusal(c: &Checks) -> Option<Refusal> {
    let applies = |r: Refusal| match r {
        Refusal::Undiscovered => !c.target,
        Refusal::PlayerAway => c.player_away,
        Refusal::PlayerBusy => c.player_busy,
        Refusal::Script => c.script_block,
        Refusal::Place => c.place,
        Refusal::InAir => c.in_air,
        Refusal::Combat => c.combat,
        Refusal::HostilesNear => c.hostiles_near,
        Refusal::Encumbered => c.encumbered,
        Refusal::CrippledLeg => c.crippled_leg,
        Refusal::NoBottle => c.no_bottle,
    };
    Refusal::ALL.into_iter().find(|&r| applies(r))
}

/// The bottles the Fast Travel Costs a Bottle tweak takes, by editor ID (`ALCH 000284F9`,
/// `000E2F6D` and `000E2F6C`) [observed:
/// FalloutNV.esm, read from its ALCH records' EDID by the scan of every official master
/// reported in #9264; no DLC master adds another]
/// [design: docs/design/tweaks.md].
const TRAVEL_BOTTLES: [&str; 3] = ["MS05NukaColaQtm", "NVNukaColaQuartz", "NVNukaColaVictory"];

/// The no-bottle refusal: our words around the names the load order's own records give
/// the bottles (their FULL), so no name of the game's is written here [design: LEGAL.md,
/// #9668]. `None` when no record of [`TRAVEL_BOTTLES`] has a name.
pub fn bottle_refusal(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(format!("Fast travel needs a {one}.")),
        [rest @ .., last] => Some(format!("Fast travel needs one of these: {} or {last}.", rest.join(", "))),
    }
}

/// The names of the [`TRAVEL_BOTTLES`] the load order holds, in that order.
fn travel_bottle_names(sim: &mut SimState) -> Vec<String> {
    let bottles: Vec<FormId> = TRAVEL_BOTTLES.iter().filter_map(|e| sim.forms.by_edid(e)).collect();
    bottles.into_iter().filter_map(|b| sim.name(b).map(|n| n.into_owned())).filter(|n| !n.is_empty()).collect()
}

/// One of [`TRAVEL_BOTTLES`] the player carries.
fn travel_bottle(sim: &mut SimState) -> Option<FormId> {
    let bottles: Vec<FormId> = TRAVEL_BOTTLES.iter().filter_map(|e| sim.forms.by_edid(e)).collect();
    bottles.into_iter().find(|&b| sim.world.item_count(FormId::PLAYER_REF, b).is_ok_and(|n| n > 0))
}

/// The question, the original's as a click on a World Map marker showed it ("Do you want
/// to travel to Goodsprings Cemetery?" over Yes and No) [observed: screen-strings-observed.md,
/// o40n_travel_out.041]; a plugin's `sTravelQuestion` with `%s` takes the name there, one
/// without it is followed by the name [design].
pub const OWN_QUESTION: &str = "Do you want to travel to %s?";

pub fn question(template: &str, name: &str) -> String {
    if template.contains("%s") {
        template.replacen("%s", name, 1)
    } else {
        format!("{} {name}?", template.trim_end().trim_end_matches('?'))
    }
}

/// The trip's game hours: the straight line walked at `walk` units a second at
/// `time_scale` game seconds a real second [hypothesis, fast-travel.md §4]; none within
/// a cell's width [design].
pub fn travel_hours(distance: f32, walk: f32, time_scale: f64) -> f64 {
    if distance <= super::model::CELL || walk <= 0.0 {
        return 0.0;
    }
    distance as f64 / walk as f64 * time_scale / 3600.0
}

/// The game hours a fast travel takes on the clock: [`travel_hours`], but none when the
/// player's tweak says so, and none in a co-op game (host or guest) [design: one shared
/// clock for every player, so one player's trip never moves the others' day on; waits and
/// sleep still do].
pub fn trip_hours(no_travel_time: bool, co_op: bool, distance: f32, walk: f32, time_scale: f64) -> f64 {
    if no_travel_time || co_op {
        0.0
    } else {
        travel_hours(distance, walk, time_scale)
    }
}

/// The game's TimeScale when the plugins lack the global [documented: GECK wiki
/// TimeScale, default 30].
const OWN_TIME_SCALE: f64 = 30.0;

/// What the question box asks.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// "Do you want to travel to …?": the marker.
    Travel(u32),
    /// A refusal: OK only.
    Refused,
    /// Place Marker's question (`super::marker`, #1954).
    Marker(super::marker::MarkerAsk),
}

/// The question box over the map: fast travel's on the World Map, Place Marker's on
/// either map.
#[derive(Debug, Clone, PartialEq)]
pub struct Popup {
    pub ask: Ask,
    pub text: String,
    pub buttons: Vec<String>,
    pub selected: usize,
}

impl Popup {
    pub fn travel(marker: u32, text: String) -> Popup {
        Popup { ask: Ask::Travel(marker), text, buttons: vec!["Yes".into(), "No".into()], selected: 0 }
    }

    pub fn refused(text: String) -> Popup {
        Popup { ask: Ask::Refused, text, buttons: vec!["OK".into()], selected: 0 }
    }

    /// Place Marker's question (`super::marker::Words`), the first answer chosen.
    pub fn marker(ask: super::marker::MarkerAsk, text: String, buttons: Vec<String>) -> Popup {
        Popup { ask: Ask::Marker(ask), text, buttons, selected: 0 }
    }

    /// Move the choice, stopping at the ends.
    pub fn step(&mut self, by: i32) {
        self.selected = (self.selected as i32 + by).clamp(0, self.buttons.len() as i32 - 1) as usize;
    }

    /// The answer `i` was taken: the marker to travel to, if it was Yes.
    pub fn take(&self, i: usize) -> Option<u32> {
        match self.ask {
            Ask::Travel(m) if i == 0 => Some(m),
            _ => None,
        }
    }
}

fn setting_str(sim: &SimState, name: &str) -> Option<String> {
    match sim.forms.settings.get(&name.to_ascii_lowercase()) {
        Some(Setting::Str(s)) if !s.trim().is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// Whether the player may travel to `m` by the scripts' and the markers' word: found,
/// flagged Can Travel To, or made a target by ShowMap or ShowAllMapMarkers.
fn travel_target(st: &DataState, script: Option<&ScriptState>, m: &read::Marker) -> bool {
    if super::is_codemod_marker(m.form) {
        return st.discovered.contains(&m.form) && (m.flags & fnv_extender::nvse_lu2::MARKER_TRAVEL != 0);
    }
    if let Some(rt) = script.and_then(|s| s.rt.as_ref()) {
        let id = FormId(m.form);
        if rt.game.marker_flags(id).is_some() {
            if rt.game.marker_flag_override(id, fnv_extender::nvse_lu2::MARKER_TRAVEL) == Some(false) {
                return false;
            }
            return st.discovered.contains(&m.form) || rt.game.marker_travel(id);
        }
    }
    st.discovered.contains(&m.form) || (m.flags & 3 == 3)
}

/// What the refusals look at: the player's body, where they are, the actors near, the
/// music's battle test and the plugins.
type Around<'w> = (Res<'w, PhysState>, Res<'w, Location>, Res<'w, HitVolumes>, Option<Res<'w, MusicCues>>, Res<'w, PlayWorld>);

/// Answer the asks: put up the question, or the refusal.
#[allow(clippy::too_many_arguments)]
pub fn answer(
    mut asks: MessageReader<FastTravelAsk>,
    state: Option<ResMut<DataState>>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    (phys, location, actors, cues, world): Around,
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    limbs: Option<Res<crate::combat::PlayerLimbs>>,
    mates: Option<Res<crate::coop_mates::SocialMates>>,
) {
    let Some(&FastTravelAsk(marker)) = asks.read().last() else { return };
    let Some(mut st) = state else { return };
    // The World Map reads the markers when first drawn; an ask from the test aid can come
    // before the map ever was.
    if st.markers.is_none() {
        st.markers = Some(read::markers(world.lo, world.schema, sim.refs));
    }
    // A co-op player's head on the map (`crate::coop_mates`): the question is about them.
    let mate = mates.as_deref().and_then(|m| m.mates.iter().find(|x| x.reference == marker)).cloned();
    let (name, target, player_away, player_busy) = match &mate {
        Some(x) => (x.name.clone(), true, x.lost || x.down || x.loading, x.combat || x.no_travel),
        None => {
            let Some(m) = st.find_marker(marker).cloned() else {
                warn!("fast travel: {} is not a named map marker", FormId(marker));
                return;
            };
            let target = travel_target(&st, script.as_deref(), &m);
            (m.name, target, false, false)
        }
    };
    let indoors = location.interior.is_some();
    let player = phys.player.as_ref();
    let feet = player.map(|c| c.feet);
    let outdoors = (!indoors).then_some(location.world);
    let cell = location.interior.or_else(|| sim.refs.world_cell_at(FormId(location.world), feet?).map(|c| c.0));
    let place = match script.as_ref().and_then(|s| s.rt.as_ref()) {
        // As the scripts left the flags (SetCellFlag, SetWorldspaceFlag).
        Some(rt) => rt.game.place_forbids_travel(cell.map(FormId), outdoors.map(FormId)),
        None => fnv_game::fast_travel::place_forbids(
            cell.and_then(|c| world.index.cells.get(&c)).map_or(0, |c| c.data_flags.into()),
            outdoors.map(|w| read::world_flags(world.lo, world.schema, w).into()),
        ),
    };
    let distance = fnv_game::rest::hostile_distance(&sim.world, indoors);
    let script_block = script.as_ref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.player.fast_travel.travel_disabled);
    let mut hostile = None;
    if let (Some(rt), Some(feet)) = (script.as_mut().and_then(|s| s.rt.as_mut()), feet) {
        let near = crate::wait::actors_within(&actors.living, feet, distance);
        hostile = crate::script::with_world(rt, &mut sim, |rt| {
            near.iter().copied().find(|&a| fnv_game::rest::hostile_to_player(&mut rt.game, FormId(a))).map(|a| rt.game.data.name(FormId(a)))
        });
    }
    // Long Haul's Has Fast Travel Always: over-encumbered does not stop it
    // (docs/spec-notes/perk-entry-points.md §7).
    let over = sim.world.encumbrance(FormId::PLAYER_REF).is_ok_and(|e| e.over) && !crate::combat::god_mode();
    let long_haul = over
        && script.as_mut().and_then(|s| s.rt.as_mut()).is_some_and(|rt| crate::script::with_world(rt, &mut sim, |rt| rt.game.player_has_entry(fnv_game::perks::HAS_FAST_TRAVEL_ALWAYS)));
    if long_haul {
        info!("fast travel: over-encumbered, but Has Fast Travel Always (Long Haul) lets the player travel");
    }
    let encumbered = over && !long_haul;
    let tw = tweaks.as_deref().cloned().unwrap_or_default();
    let mut checks = Checks {
        target,
        player_away,
        player_busy,
        script_block,
        place,
        // In water the player is not falling [hypothesis].
        in_air: player.is_some_and(|c| !c.grounded && !c.swimming),
        combat: cues.is_some_and(|c| c.combat),
        hostiles_near: hostile.is_some(),
        encumbered,
        crippled_leg: tw.no_travel_crippled_leg && limbs.as_ref().is_some_and(|l| l.limping()),
        no_bottle: tw.game.travel_costs_bottle && travel_bottle(&mut sim).is_none(),
    };
    tweak_checks(&mut checks, &tw);
    // The player's tweak: an undiscovered marker refuses quietly [design: docs/design/tweaks.md].
    if tw.quiet_undiscovered && refusal(&checks) == Some(Refusal::Undiscovered) {
        info!("fast travel: to {} refused quietly (undiscovered, tweak)", FormId(marker));
        return;
    }
    st.popup = Some(match refusal(&checks) {
        Some(r) => {
            let named = if r == Refusal::NoBottle { bottle_refusal(&travel_bottle_names(&mut sim)) } else { None };
            let text = named.or_else(|| setting_str(&sim, r.setting())).unwrap_or_else(|| r.own_text().to_string());
            let why = match (r, &hostile) {
                (Refusal::HostilesNear, Some(n)) => format!("{n} is hostile and within {distance:.0} units"),
                _ => format!("{r:?}"),
            };
            info!("fast travel: to {name} ({}) refused ({why}); the box says {text:?}", FormId(marker));
            Popup::refused(text)
        }
        None => {
            let text = question(&setting_str(&sim, "sTravelQuestion").unwrap_or_else(|| OWN_QUESTION.to_string()), &name);
            info!("fast travel: asks {text:?} ({})", FormId(marker));
            Popup::travel(marker, text)
        }
    });
}

/// Where a trip to a co-op player lands: beside it, this far to its right (game units).
pub const BESIDE: f32 = 64.0;

/// The spot [`BESIDE`] units to the right of a player standing at `feet` facing `yaw`
/// (radians, clockwise from north, as the game's rotation z).
pub fn landing_beside(feet: [f32; 3], yaw: f32) -> [f32; 3] {
    [feet[0] + yaw.cos() * BESIDE, feet[1] - yaw.sin() * BESIDE, feet[2]]
}

/// A trip waiting for the Pip-Boy to go away.
#[derive(Resource, Default)]
pub struct Pending(Option<Trip>);

/// A short fast travel under the player's Improved Weather tweak: the sky keeps its weather
/// through the next change it would make (nvforever `sky`), then clears this.
#[derive(Resource, Default, Debug)]
pub struct WeatherHold(pub bool);

#[derive(Debug, Clone, Copy)]
struct Trip {
    travel: Travel,
    /// How far the trip goes, units (the player's Improved Weather tweak).
    distance: f32,
    /// The destination reference (the marker's linked one, or the marker) and its cell.
    to: u32,
    cell: Option<u32>,
    rot: [f32; 3],
    hours: f64,
}

pub(in crate::pipboy) fn systems() -> bevy::ecs::schedule::ScheduleConfigs<bevy::ecs::system::ScheduleSystem> {
    (answer, approve_confirmed, go, depart).chain()
}

/// Resolve the linked arrival before offering the confirmed trip to ITR.
///
/// [design] A trip to a co-op player's head deliberately bypasses
/// `itr_pre_fast_travel_allows`: its reference is that player's moving stand-in, not a
/// placed map marker or linked arrival to pass to the hook, so a mod's pre-fast-travel
/// handler cannot veto a trip to a teammate. Ordinary map markers still invoke the hook,
/// and [`go`] rechecks teammate eligibility on confirmation before departing.
#[allow(clippy::too_many_arguments)]
fn approve_confirmed(
    mut confirmed: MessageReader<FastTravelConfirmed>,
    state: Option<Res<DataState>>,
    mut sim: ResMut<SimState>,
    phys: Res<PhysState>,
    location: Res<Location>,
    mut script: Option<ResMut<ScriptState>>,
    mut approved: MessageWriter<FastTravelGo>,
    mates: Option<Res<crate::coop_mates::SocialMates>>,
) {
    let Some(&FastTravelConfirmed(marker)) = confirmed.read().last() else { return };
    if mates.as_deref().is_some_and(|m| m.mates.iter().any(|x| x.reference == marker)) {
        approved.write(FastTravelGo(marker));
        return;
    }
    let Some(st) = state.as_deref() else { return };
    let Some(m) = st.find_marker(marker) else {
        return;
    };
    let (world, pos) = if super::is_codemod_marker(marker) {
        (Some(FormId(m.world)), m.pos)
    } else {
        let Some(dest) = destination(&mut sim, script.as_deref_mut(), marker) else {
            warn!("fast travel: {} has no placed reference", FormId(marker));
            return;
        };
        (dest.cell.and_then(|c| sim.refs.world_of(c)), dest.pos)
    };
    if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
        let distance = distance_to(st, &phys, &location, world.map(|w| w.0), pos);
        if !crate::script::with_world(rt, &mut sim, |rt| rt.game.itr_pre_fast_travel_allows(FormId(marker), world, distance)) {
            return;
        }
    }
    approved.write(FastTravelGo(marker));
}

fn destination(sim: &mut SimState, script: Option<&mut ScriptState>, marker: u32) -> Option<&'static fnv_sim::refs::PlacedRef> {
    let refs: &'static fnv_sim::RefTable = sim.refs;
    let placed = refs.get(FormId(marker))?;
    // The marker's linked reference is where the player arrives [documented: GECK wiki
    // SetOnFastTravelEventHandler], else the marker [hypothesis]. SetLinkedReference's
    // link comes first, as `fnv_game::Game::fast_travel` and GetLinkedRef read it, so the
    // player and the teammates brought beside them land where the scripts said (#7058).
    let linked = match script.and_then(|s| s.rt.as_mut()) {
        Some(rt) => crate::script::with_world(rt, sim, |rt| rt.game.linked_ref(FormId(marker))),
        None => placed.linked,
    };
    Some(linked.and_then(|l| refs.get(l)).unwrap_or(placed))
}

fn distance_to(state: &DataState, phys: &PhysState, location: &Location, world: Option<u32>, pos: [f32; 3]) -> f32 {
    // Outdoors start at the player's feet. Indoors use their last outdoor position
    // in the destination worldspace [design].
    let from = match location.interior {
        None => phys.player.as_ref().map(|c| c.feet),
        Some(_) => state.outdoors.filter(|o| Some(o.0) == world).map(|o| o.1),
    };
    from.map_or(0.0, |f| (pos[0] - f[0]).hypot(pos[1] - f[1]))
}

/// Work out where the player arrives and how long it takes, then put the Pip-Boy away.
#[allow(clippy::too_many_arguments)]
pub fn go(
    mut goes: MessageReader<FastTravelGo>,
    state: Option<Res<DataState>>,
    mut sim: ResMut<SimState>,
    phys: Res<PhysState>,
    location: Res<Location>,
    mut script: Option<ResMut<ScriptState>>,
    mut pending: ResMut<Pending>,
    mut menu: MessageWriter<MenuInput>,
    (tweaks, coop): (Option<Res<crate::tweaks::TweakSettings>>, Option<Res<crate::coop_progress::CoopProgress>>),
    mates: Option<Res<crate::coop_mates::SocialMates>>,
) {
    let Some(&FastTravelGo(marker)) = goes.read().last() else { return };
    // A co-op player's head: the trip ends beside that player, where it stands now.
    if let Some(x) = mates.as_deref().and_then(|m| m.mates.iter().find(|x| x.reference == marker)) {
        let feet = landing_beside(x.feet, x.yaw);
        let world = x.interior.is_none().then_some(x.world);
        let cell = x.interior.or_else(|| sim.refs.world_cell_at(FormId(x.world), feet).map(|c| c.0));
        // The walk is counted only within one worldspace outdoors: coordinates of another place are
        // another frame.
        let same_world = location.interior.is_none() && x.interior.is_none() && x.world == location.world;
        // Gone, down or loading since the question was asked: no trip to where it was.
        if x.lost || x.down || x.loading {
            info!("fast travel: {} cannot be reached now: no trip", x.name);
            return;
        }
        // In a fight, or travel to it turned off, since the question was asked.
        if x.combat || x.no_travel {
            info!("fast travel: {} is busy now: no trip", x.name);
            return;
        }
        // Into an interior or another worldspace there is no distance to walk [design].
        let from = if same_world { phys.player.as_ref().map(|c| c.feet) } else { None };
        let distance = from.map_or(0.0, |f| (feet[0] - f[0]).hypot(feet[1] - f[1]));
        let scale = sim.world.time_scale().unwrap_or(OWN_TIME_SCALE);
        // A trip to a player is a co-op trip: no time passes, as for any co-op fast travel (`trip_hours`).
        let co_op = coop.as_ref().is_some_and(|c| c.role != crate::coop_progress::Role::Solo);
        let hours = trip_hours(tweaks.as_ref().is_some_and(|t| t.no_travel_time), co_op, distance, crate::player::MoveSpeeds::OBSERVED.walk, scale);
        info!("fast travel: to player {} ({}): arrive beside it at {feet:?} ({}), {distance:.0} units away, {hours:.2} hours on the clock", x.name, FormId(marker), x.interior.map_or("outdoors", |_| "into its interior"));
        let travel = Travel { world, interior: x.interior, feet, heading_deg: x.yaw.to_degrees().rem_euclid(360.0), pitch_deg: None };
        pending.0 = Some(Trip { travel, distance, to: marker, cell, rot: [0.0, 0.0, x.yaw], hours });
        menu.write(MenuInput(Command::Close));
        return;
    }
    let Some(st) = state.as_deref() else { return };
    let Some(m) = st.find_marker(marker) else { return };
    let (world, interior, dest_pos, dest_rot, dest_id, dest_cell) = if super::is_codemod_marker(marker) {
        let cell = sim.refs.world_cell_at(FormId(m.world), m.pos).map(|c| c.0);
        (Some(m.world), None, m.pos, [0.0; 3], marker, cell)
    } else {
        let Some(dest) = destination(&mut sim, script.as_deref_mut(), marker) else { return };
        let world = dest.cell.and_then(|c| sim.refs.world_of(c)).map(|w| w.0);
        let interior = if world.is_some() { None } else { dest.cell.map(|c| c.0) };
        (world, interior, dest.pos, dest.rot, dest.id.0, dest.cell.map(|c| c.0))
    };
    let distance = distance_to(st, &phys, &location, world, dest_pos);
    let scale = sim.world.time_scale().unwrap_or(OWN_TIME_SCALE);
    // The player's tweak: no time passes on the trip (and so no needs) [design: docs/design/tweaks.md].
    // In a co-op game no time passes either: the clock is every player's (host or guest).
    let co_op = coop.as_ref().is_some_and(|c| c.role != crate::coop_progress::Role::Solo);
    let hours = trip_hours(tweaks.as_ref().is_some_and(|t| t.no_travel_time), co_op, distance, crate::player::MoveSpeeds::OBSERVED.walk, scale);
    let travel = Travel { world, interior, feet: dest_pos, heading_deg: crate::activate::outcome::heading_deg(dest_rot), pitch_deg: None };
    info!(
        "fast travel: to {} ({}): arrive at {} {:?}, {:.0} units away, {hours:.2} hours on the clock",
        m.name,
        FormId(marker),
        if dest_id == marker { "the marker".to_string() } else { format!("its linked reference {}", FormId(dest_id)) },
        dest_pos,
        distance
    );
    // The player's tweak: the trip takes a bottle [design: docs/design/tweaks.md].
    if tweaks.as_ref().is_some_and(|t| t.game.travel_costs_bottle) {
        if let Some(b) = travel_bottle(&mut sim) {
            let _ = sim.world.remove_item(FormId::PLAYER_REF, b, 1);
            info!("fast travel: one {} taken for the trip (tweak)", sim.name(b).as_deref().unwrap_or("bottle"));
        }
    }
    pending.0 = Some(Trip { travel, distance, to: dest_id, cell: dest_cell, rot: dest_rot, hours });
    menu.write(MenuInput(Command::Close));
}

#[cfg(test)]
mod itr_pre_fast_travel_tests;

/// Once the game runs again: the trip goes out behind the loading screen, the clock moves
/// on and the teammates come along.
#[allow(clippy::too_many_arguments)]
pub fn depart(
    state: Res<State<PlayState>>,
    mut pending: ResMut<Pending>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    mut travel: MessageWriter<TravelRequest>,
    mut passed: MessageWriter<HourPassed>,
    landing: Option<ResMut<crate::save::FastTravelLanding>>,
    screen: Option<ResMut<crate::loading::Loading>>,
    (tweaks, hold): (Option<Res<crate::tweaks::TweakSettings>>, Option<ResMut<WeatherHold>>),
) {
    if *state.get() != PlayState::Playing {
        return;
    }
    let Some(t) = pending.0.take() else { return };
    // The player's own trip (`Loading::arriving`): the destination's actors are put at
    // their package's place behind the screen.
    if let Some(mut s) = screen {
        s.arriving = true;
    }
    travel.write(TravelRequest(t.travel));
    // The player's Improved Weather tweak: a short trip keeps the weather [design:
    // docs/design/tweaks.md].
    if tweaks.as_ref().is_some_and(|tw| tw.improved_weather && t.distance < tw.weather_trip_distance) {
        info!("fast travel: {:.0} units, short: the weather stays (tweak)", t.distance);
        if let Some(mut h) = hold {
            h.0 = true;
        }
    }
    if let Some(mut l) = landing {
        l.0 = true;
    }
    if t.hours > 0.0 {
        match sim.world.advance_hours(t.hours) {
            Ok(c) => info!("fast travel: {:.2} hours passed (GameHour {:.3}, GameDaysPassed {:.3})", t.hours, c.hour, c.days_passed),
            Err(e) => warn!("fast travel: the game clock cannot advance: {e}"),
        }
        for _ in 0..t.hours.floor() as u32 {
            passed.write(HourPassed { sleep: false });
        }
    }
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    crate::script::with_world(rt, &mut sim, |rt| {
        let g = &mut rt.game;
        if t.hours > 0.0 {
            g.pass_hours(t.hours, false);
        }
        // The player's reference is where the trip ends, so that the teammates are put
        // beside them there (as a load door does).
        let cell = t.cell.map(|c| {
            let c = FormId(c);
            g.world.placed.exterior_cell_at(c, t.travel.feet).unwrap_or(c)
        });
        let from = g.world.peek(FormId::PLAYER_REF).map(|p| (p.cell, p.pos));
        if let Ok(p) = g.world.get(FormId::PLAYER_REF) {
            (p.cell, p.pos, p.rot) = (cell, t.travel.feet, [0.0, 0.0, t.rot[2]]);
        }
        g.player_entered(cell);
        // GetPCFastTravelled (`fnv_extender::nvse_jip12`).
        g.note_fast_travel();
        let brought = g.bring_teammates(from);
        info!("fast travel: under way to {}; {} teammate(s) or follower(s) come along", FormId(t.to), brought.len());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What [`approve_confirmed`] passes on for a Yes to `marker`, with `mates` in the game.
    fn approved_for(marker: u32, mates: Option<crate::coop_mates::SocialMates>) -> Vec<u32> {
        #[derive(Resource, Default)]
        struct Went(Vec<u32>);
        let mut app = App::new();
        app.add_message::<FastTravelConfirmed>()
            .add_message::<FastTravelGo>()
            .init_resource::<Went>()
            .insert_resource(SimState::over_placed([]))
            .init_resource::<PhysState>()
            .insert_resource(Location { world: 0xDA726, interior: None })
            .add_systems(Update, (approve_confirmed, |mut goes: MessageReader<FastTravelGo>, mut went: ResMut<Went>| went.0.extend(goes.read().map(|g| g.0))).chain());
        if let Some(m) = mates {
            app.insert_resource(m);
        }
        app.world_mut().write_message(FastTravelConfirmed(marker));
        app.update();
        std::mem::take(&mut app.world_mut().resource_mut::<Went>().0)
    }

    #[test]
    fn a_confirmed_trip_to_a_players_head_goes_on() {
        use crate::coop_mates::{Mate, SocialMates};
        // The stand-in's reference is no map marker (no Pip-Boy data is even open here).
        let mate = 0xFE00_C001;
        let mates = SocialMates { me: Some(0), interior: false, mates: vec![Mate { id: 1, name: "Two".into(), reference: mate, ..Default::default() }] };
        assert_eq!(approved_for(mate, Some(mates.clone())), vec![mate]);
        // Any other reference that is no marker still stops here, in co-op or not.
        assert_eq!(approved_for(0x1234, Some(mates)), Vec::<u32>::new());
        assert_eq!(approved_for(mate, None), Vec::<u32>::new());
    }

    #[test]
    fn a_confirmed_trip_to_a_players_head_bypasses_itr_pre_fast_travel_veto() {
        use crate::coop_mates::{Mate, SocialMates};
        #[derive(Resource, Default)]
        struct Went(Vec<u32>);
        let mate = 0xFE00_C001;
        let mates = SocialMates { me: Some(0), interior: false, mates: vec![Mate { id: 1, name: "Two".into(), reference: mate, ..Default::default() }] };
        let mut script = ScriptState::over_no_plugins();
        script
            .rt
            .as_mut()
            .unwrap()
            .game
            .run_source(
                r#"SetEventHandler "ITR:OnPreFastTravel" (begin function {ref rPlayer, ref rMarker, ref rWorld, float fDistance}
PrintC "veto"
SetFunctionValue 0
end)"#,
                Default::default(),
            )
            .unwrap();
        let mut app = App::new();
        app.add_message::<FastTravelConfirmed>()
            .add_message::<FastTravelGo>()
            .init_resource::<Went>()
            .insert_resource(SimState::over_placed([]))
            .init_resource::<PhysState>()
            .insert_resource(Location { world: 0xDA726, interior: None })
            .insert_resource(script)
            .insert_resource(mates)
            .add_systems(Update, (approve_confirmed, |mut goes: MessageReader<FastTravelGo>, mut went: ResMut<Went>| went.0.extend(goes.read().map(|g| g.0))).chain());
        app.world_mut().write_message(FastTravelConfirmed(mate));
        app.update();
        assert_eq!(app.world().resource::<Went>().0, vec![mate]);
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.console_out.is_empty(), "teammate stand-in trip deliberately bypasses ITR:OnPreFastTravel");
    }

    #[test]
    fn a_trip_to_a_player_lands_to_its_right() {
        // Facing north (+Y): right is +X.
        let a = landing_beside([100.0, 200.0, 5.0], 0.0);
        assert!((a[0] - 164.0).abs() < 1e-3 && (a[1] - 200.0).abs() < 1e-3 && a[2] == 5.0);
        // Facing east (+X, yaw 90 degrees): right is -Y.
        let b = landing_beside([0.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2);
        assert!(b[0].abs() < 1e-3 && (b[1] + 64.0).abs() < 1e-3);
    }

    #[test]
    fn a_player_out_of_touch_refuses_the_trip_with_its_own_words() {
        let c = Checks { target: true, player_away: true, ..Checks::default() };
        assert_eq!(refusal(&c), Some(Refusal::PlayerAway));
        assert_eq!(Refusal::PlayerAway.setting(), "");
        let c = Checks { target: true, player_busy: true, ..Checks::default() };
        assert_eq!(refusal(&c), Some(Refusal::PlayerBusy), "in a fight, or travel to it is off");
        let c = Checks { target: true, ..Checks::default() };
        assert_eq!(refusal(&c), None);
    }

    #[test]
    fn the_tweaks_drop_or_add_refusals() {
        let all = Checks { target: true, in_air: true, combat: true, hostiles_near: true, encumbered: true, ..Checks::default() };
        let mut c = all;
        tweak_checks(&mut c, &crate::tweaks::TweakSettings::default());
        assert_eq!(c, all, "no tweak changes nothing");
        let lifts = fnv_game::tweaks::Tweaks { midair_fast_travel: true, fast_travel_enemies_nearby: true, fast_travel_overencumbered: true, ..Default::default() };
        let t = crate::tweaks::TweakSettings { game: lifts, ..Default::default() };
        tweak_checks(&mut c, &t);
        assert_eq!(refusal(&c), Some(Refusal::Combat), "combat itself still refuses");
        let mut indoors = Checks { target: true, place: true, ..Checks::default() };
        tweak_checks(&mut indoors, &t);
        assert_eq!(refusal(&indoors), Some(Refusal::Place));
        let anywhere = fnv_game::tweaks::Tweaks { unsafe_fast_travel: true, ..Default::default() };
        tweak_checks(&mut indoors, &crate::tweaks::TweakSettings { game: anywhere, ..Default::default() });
        assert_eq!(refusal(&indoors), None, "Fast Travel From Anywhere");
        let mut open = Checks { target: true, ..Checks::default() };
        let none = fnv_game::tweaks::Tweaks { disable_fast_travel: true, ..Default::default() };
        tweak_checks(&mut open, &crate::tweaks::TweakSettings { game: none, ..Default::default() });
        assert_eq!(refusal(&open), Some(Refusal::Script));
    }

    #[test]
    fn the_refusals_go_in_order() {
        let open = Checks { target: true, ..Checks::default() };
        assert_eq!(refusal(&open), None);
        assert_eq!(refusal(&Checks::default()), Some(Refusal::Undiscovered));
        let all = Checks { target: true, script_block: true, place: true, in_air: true, combat: true, hostiles_near: true, encumbered: true, crippled_leg: true, no_bottle: true, player_away: false, player_busy: false };
        assert_eq!(refusal(&all), Some(Refusal::Script));
        assert_eq!(refusal(&Checks { script_block: false, place: false, ..all }), Some(Refusal::InAir));
        assert_eq!(refusal(&Checks { target: true, hostiles_near: true, ..Checks::default() }), Some(Refusal::HostilesNear));
        assert_eq!(refusal(&Checks { target: true, crippled_leg: true, ..Checks::default() }), Some(Refusal::CrippledLeg), "the tweak's refusal, last");
    }

    #[test]
    fn the_question_names_the_marker() {
        assert_eq!(question(OWN_QUESTION, "Goodsprings Cemetery"), "Do you want to travel to Goodsprings Cemetery?");
        assert_eq!(question("Travel to", "Primm"), "Travel to Primm?");
    }

    #[test]
    fn travel_time_is_the_walk_at_timescale() {
        // 86.8 units a second for 3600 real seconds is one game hour at TimeScale 1.
        assert!((travel_hours(86.8 * 3600.0, 86.8, 1.0) - 1.0).abs() < 1e-5);
        // Co-op (host or guest) and the player's tweak: none; single player: as walked.
        assert_eq!(trip_hours(false, true, 86.8 * 3600.0, 86.8, 1.0), 0.0);
        assert_eq!(trip_hours(true, false, 86.8 * 3600.0, 86.8, 1.0), 0.0);
        assert!((trip_hours(false, false, 86.8 * 3600.0, 86.8, 1.0) - 1.0).abs() < 1e-5);
        assert!((travel_hours(86.8 * 120.0, 86.8, 30.0) - 1.0).abs() < 1e-5);
        assert_eq!(travel_hours(1000.0, 86.8, 30.0), 0.0);
    }

    #[test]
    fn a_trip_to_a_player_moves_no_clock() {
        // The same far trip: co-op (host or guest) passes none, single player as walked.
        let far = 86.8 * 3600.0;
        assert_eq!(trip_hours(false, true, far, 86.8, 1.0), 0.0);
        assert_eq!(trip_hours(true, false, far, 86.8, 1.0), 0.0);
        assert!((trip_hours(false, false, far, 86.8, 1.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_box_answers() {
        let mut p = Popup::travel(7, "Travel to X?".into());
        assert_eq!(p.take(p.selected), Some(7));
        p.step(1);
        p.step(1);
        assert_eq!(p.selected, 1);
        assert_eq!(p.take(p.selected), None);
        let r = Popup::refused("No.".into());
        assert_eq!((r.buttons.len(), r.take(0)), (1, None));
    }

    /// The refusal is our words around whatever names the records give [design: LEGAL.md].
    #[test]
    fn the_bottle_refusal_names_the_records_it_is_given() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(bottle_refusal(&[]), None);
        assert_eq!(bottle_refusal(&n(&["Fizz"])).as_deref(), Some("Fast travel needs a Fizz."));
        assert_eq!(bottle_refusal(&n(&["Fizz", "Pop"])).as_deref(), Some("Fast travel needs one of these: Fizz or Pop."));
        assert_eq!(bottle_refusal(&n(&["Fizz", "Pop", "Zing"])).as_deref(), Some("Fast travel needs one of these: Fizz, Pop or Zing."));
    }

    /// A game whose one item, `BOTTLE`, has `edid` for its editor ID.
    fn bottle_game(edid: &str) -> SimState {
        let mut forms = fnv_sim::FormStore::default();
        let base_sim = crate::sim::test_world::sim(vec![crate::sim::test_world::item_base(BOTTLE)], Vec::new());
        forms.bases.clone_from(&base_sim.forms.bases);
        forms.edids.insert(edid.to_ascii_lowercase(), FormId(BOTTLE));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(forms));
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::default());
        SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) }
    }

    const BOTTLE: u32 = 0xB07;

    /// #9264: each of the three bottles, under the editor ID FalloutNV.esm gives it, is one
    /// the tweak finds on the player; the IDs once used here (`NukaColaQuantum`, ...) name no
    /// record and found nothing.
    #[test]
    fn each_travel_bottle_is_found_by_its_esm_editor_id() {
        for edid in ["MS05NukaColaQtm", "NVNukaColaQuartz", "NVNukaColaVictory"] {
            let mut sim = bottle_game(edid);
            assert_eq!(travel_bottle(&mut sim), None, "{edid}: none carried");
            sim.world.add_item(FormId::PLAYER_REF, FormId(BOTTLE), 1).unwrap();
            assert_eq!(travel_bottle(&mut sim), Some(FormId(BOTTLE)), "{edid}");
        }
        let mut sim = bottle_game("NukaColaQuantum");
        sim.world.add_item(FormId::PLAYER_REF, FormId(BOTTLE), 1).unwrap();
        assert_eq!(travel_bottle(&mut sim), None, "an editor ID no record has");
    }
}
