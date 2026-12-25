//! The marks on the HUD's compass and the discovery of map markers
//! (docs/spec-notes/hud.md §11; owner's playtest list 5, items 12 and 57).
//!
//! - **Actors**: every living NPC and creature of the loaded cells within the player's
//!   Perception × [`ACTOR_RANGE_PER_PERCEPTION`] gets a tick on the compass at its
//!   bearing: amber (the HUD's colour) for the others, red (the crime colour) for those
//!   hostile to the player — fighting the player or ready to attack it, as the enemy
//!   health bar decides (`crate::hud_target`) [observed: the owner's screenshots in
//!   C:\fnv-private\Creature Markers, a red tick over a gecko, an amber one over an NCR
//!   trooper; the pictures are the HUD file's `compass_npc_icon`, `glow_hud_tick_mark.dds`].
//!   An actor that sneaks (as IsSneaking reads it) gets none (`fnv_game::Game::compass_shows`)
//!   [observed: the owner, 2026-10-23].
//! - **Map markers**: every map marker of the worldspace within the game setting
//!   `iMapMarkerVisibleDistance` ([`marker_range`]; 10000 without it, the executable's
//!   default [documented: GECK wiki "Complete List of GameSettings"]), found or not and
//!   whatever the Perception, while the player is outdoors [hypothesis: that this setting
//!   is the compass's cut-off: its name, and Oblivion's setting of the same name; observer
//!   check 227, #2348]: a hollow triangle until the player has been there, a filled one
//!   after [observed: the owner's screenshots in C:\fnv-private\Map Markers; the pictures
//!   `glow_hud_compass_landmark` and `…_landmark_discovered.dds`]. The owner's playtest
//!   list 5 item 12 asked for a range by Perception (Perception × 2048 until #2348); the
//!   fixed range follows the original instead (docs/owner-review.md).
//! - **Discovery**: the Pip-Boy's DATA page notes the markers the player comes within the
//!   radius of (`crate::pipboy::data`); each new one shows "You have discovered" over its
//!   name where quests are announced (`crate::quest_messages`), and gives the player
//!   `iXPRewardDiscoverMapMarker` experience [observed: 10 in FalloutNV.esm, and "+10 XP"
//!   on the owner's screenshot]. A save keeps the markers found.
//! - **Quest targets**: the active quest's marked targets (the Pip-Boy's, whose
//!   conditions pass: `crate::pipboy::data::refresh_quest_targets`) at any distance, as
//!   `glow_hud_compass_objective_marker.dds` drawn over the others [documented:
//!   `menus/prefabs/hudtemplates.xml`, `template_compass_icon_quest`: that picture,
//!   40 × 50 at y 5 as the map marker's, depth 5 over the map marker's 3]. A target in
//!   another place (an interior, or another worldspace) is marked at the door of the
//!   player's place that starts the way to it through the fewest load doors, avoiding
//!   locked ones unless the target ignores locks (`fnv_game::quest_targets::DoorGraph`)
//!   [hypothesis: the shortest way; the GECK wiki says the marker "will attempt to avoid
//!   locked doors if possible"] (docs/spec-notes/hud.md §11), on the door as it is drawn
//!   where its reference's origin lies off the doorway ([`door_stand`], #9314). The original's compass
//!   shows no distance: its icon file sets `_Distance` and nothing reads it [documented:
//!   `menus/prefabs/compassicon.xml`].
//! - **The player's marker**: the custom map marker (Place Marker, SetCustomMapMarker;
//!   `fnv_game::Game::custom_map_marker`) while it is in the player's interior or
//!   worldspace, as `glow_hud_compass_pc_marker.dds` [documented: the HUD file's
//!   `compass_icon` kinds, hud.md §2, and `template_compass_icon_player`], laid out and
//!   held at the band's ends as a quest target is, drawn over the quest marks
//!   [hypothesis: as the Pip-Boy's maps draw it over theirs, pipboy.md §5.3; a marker in
//!   another place has no mark, no door is followed to it].
//! - **Above or below** (the player's Quest and Player Marker Height Indicator tweaks):
//!   a quest mark or the player's marker more than [`HEIGHT_STEP`] above or below the
//!   player's feet gets a short bar over or under its picture on the hand-built HUD
//!   [design: docs/design/tweaks.md; NVForever's own sign, the tile-drawn HUD shows none].
//! - The actors' range is a guess: no game setting for it is in the masters [hypothesis].
//! - Who and what is near is looked at ten times a second ([`gather`], [`CompassNear`]);
//!   where each mark stands on the compass is worked out every frame from the camera's
//!   heading, the player's place and the actors' moving bodies ([`place`]), unrounded,
//!   so the marks move as smoothly as the strip (T12d) [design: at ten places a second,
//!   and in whole units, they stepped while the player turned or the actors walked,
//!   where the original's glide, the owner's play of 2026-10-29].

use fnv_extender::traits::*;
use crate::hud::{CompassMarks, CompassTicks, COMPASS_HEADING, STRIP};
use fnv_game::quest_targets::{DoorGraph, Place as QuestPlace};
use crate::interface::{amber, at, bc_supported, texture, u};
use crate::phys::PhysState;
use crate::pipboy::data::DataState;
use crate::player::Player;
use crate::quest_messages::QuestMessages;
use crate::reticle::crime_colour;
use crate::save::SaveHook;
use crate::script::{with_world, ScriptState};
use crate::script_events::QuestNotice;
use crate::sim::SimState;
use crate::{Location, PlaySet, PlayState};
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_assets::GameData;
use std::collections::BTreeSet;

/// Game units of range per point of Perception for actors [hypothesis: Perception 5
/// shows actors within about 21 m (1 unit ≈ 1.43 cm); the owner asks for actors "in a
/// close proximity"].
pub const ACTOR_RANGE_PER_PERCEPTION: f32 = 300.0;
/// How far the compass shows map markers without the game setting
/// `iMapMarkerVisibleDistance`: the executable's default, 10000 [documented: GECK wiki
/// "Complete List of GameSettings"]. The setting is not in FalloutNV.esm, and
/// `FormStore::setting_f32` knows only the plugins' records.
pub const MARKER_RANGE: f32 = 10000.0;
/// The experience for finding a marker without the game setting [observed: its value].
const DISCOVER_XP: f64 = 10.0;

/// Seconds between looks at who is near [design].
const POLL: f32 = 0.1;

/// How far (units) a quest target marked as itself moves before its place is logged
/// again [design: a walker is not logged every step].
const PLACE_LOG_STEP: f32 = 512.0;

// ---- the pictures and where they stand [observed: fitted to the owner's screenshots] ----

const TICK: &str = "textures\\interface\\hud\\glow_hud_tick_mark.dds";
const LANDMARK: &str = "textures\\interface\\hud\\glow_hud_compass_landmark.dds";
const LANDMARK_FOUND: &str = "textures\\interface\\hud\\glow_hud_compass_landmark_discovered.dds";
const QUEST: &str = "textures\\interface\\hud\\glow_hud_compass_objective_marker.dds";
const PLAYER_MARKER: &str = "textures\\interface\\hud\\glow_hud_compass_pc_marker.dds";
/// A door's mark under the Show Doors on Compass tweak: the local map's door picture
/// (`crate::pipboy::data`'s) [design: the HUD file has no door icon].
const DOOR: &str = "textures\\interface\\icons\\local map\\icon_local_door.dds";
/// How far above or below the feet a mark is for the height tweaks' bar (game units, a
/// storey) [design].
pub const HEIGHT_STEP: f32 = 256.0;
/// The bar: its size, and its gap from the picture's box [design].
const RISE_BAR: Vec2 = Vec2::new(12.0, 3.0);
const RISE_GAP: f32 = 2.0;
/// The tick's bar is at texel 9 of its 32-texel picture [observed: hud.md §14.5]; its
/// middle stands on the bearing.
const TICK_MIDDLE: f32 = 9.0 / 32.0;
/// The original's actor ticks in the compass window: their group at y 10 [observed: hud.md
/// §14.4, read from the original], each tick at y -10 in it, 32 x 32 [documented:
/// `menus\prefabs\hudtemplates.xml`, `compass_npc_icon`]. Drawn in that box, a texel a
/// unit: the bar's width and end agree with a frame of the original (hud.md §11).
const NPC_GROUP_Y: f32 = 10.0;
const NPC_ICON_Y: f32 = -10.0;
const TICK_SIZE: f32 = 32.0;
const TICK_TOP: f32 = NPC_GROUP_Y + NPC_ICON_Y;
/// The bar is whole to the end of texel row 26 and weaker by half or more from there
/// [observed: `glow_hud_tick_mark.dds` from `Fallout - Textures2.bsa`, decoded; hud.md
/// §11], so its end reads 27 rows down.
const TICK_BAR_ROWS: f32 = 27.0;
/// The triangle (a 64-texel picture, the triangle's middle at texel 19, 15) drawn this
/// size, its middle this far down the window.
const LANDMARK_SIZE: f32 = 38.0;
const LANDMARK_MIDDLE: Vec2 = Vec2::new(19.0 / 64.0, 15.0 / 64.0);
const LANDMARK_Y: f32 = 46.7;

/// A mark's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    /// An actor not hostile to the player.
    Actor,
    Hostile,
    /// A companion, under the player's Companion Pip Colour tweak [design: docs/design/tweaks.md].
    Companion,
    /// A door leading elsewhere, under the player's Show Doors on Compass tweak [design:
    /// docs/design/tweaks.md].
    Door,
    /// A map marker the player has not been to, and one it has.
    Place,
    Found,
    /// A target of the active quest (drawn over the others but the player's marker).
    Quest,
    /// The player's custom map marker (drawn last).
    Player,
}

/// Compass units right of the heading point at which a thing at `to` stands for a
/// player at `from` facing `heading` (degrees, 0 north, 90 east): the bearing's
/// difference, wrapped to −180…180, at the strip's 1024 units to 360 degrees
/// [observed: hud.md §14.5].
pub fn offset(heading: f32, from: [f32; 2], to: [f32; 2]) -> f32 {
    let bearing = (to[0] - from[0]).atan2(to[1] - from[1]).to_degrees();
    let d = (bearing - heading + 540.0).rem_euclid(360.0) - 180.0;
    d * STRIP.x / 360.0
}

/// One of eight directions (0 front, 1 front right … 4 back … 7 front left) for a mark
/// `x` compass units right of the heading point (GetNearestCompassHostileDirection,
/// `fnv_extender::nvse_jg9`) [hypothesis: eight equal sectors about the heading].
pub fn direction_of(x: f32) -> u8 {
    let degrees = x * 360.0 / STRIP.x;
    ((degrees / 45.0).round() as i32).rem_euclid(8) as u8
}

/// The visible distance either side of the heading point
/// [observed: hud.md §14.5 for actor ticks and one place mark;
/// hypothesis: the same for quest marks].
const COMPASS_VISIBLE: f32 = 139.0;

/// Whether a mark at `x` from the heading point is in the visible band
/// [observed: hud.md §14.5 for actor ticks and one place mark;
/// hypothesis: the same for quest marks].
pub fn on_compass(x: f32) -> bool {
    x.abs() <= COMPASS_VISIBLE
}

/// Where a quest target's mark stands for a target `x` right of the heading point: there
/// inside the visible band, else at the band's end on its side [observed: hud_compare
/// hud-bars-partial, hud-ammo-label, perk-meltdown-anatomy and xp-meter at 1280 x 720, the
/// original's objective marker held under the line's left end, its middle at x 53.5-54
/// pixels (the band's end, its `_Heading` 0 with the icon's 40-unit box), where the
/// in-band one stands at its bearing (needs_limbs, at SE); hypothesis: the right end for a
/// target to the right, all four were at the left]. Until T12e a target off the band had
/// no mark [hypothesis: the band of actor ticks and places, hud.md §14.5].
pub fn pinned(x: f32) -> f32 {
    x.clamp(-COMPASS_VISIBLE, COMPASS_VISIBLE)
}

/// The marks drawn: kind and place across in compass units right of the heading point,
/// unrounded (T12d), worked out every frame by [`place`].
#[derive(Resource, Default, Debug, PartialEq, Clone)]
pub struct CompassView(pub Vec<(Mark, f32)>);

/// A mark the last look found ([`gather`]): its kind, where it stood (game x, y) and the
/// actor whose moving body ([`PhysState::npcs`]) it follows between looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Near {
    pub mark: Mark,
    pub at: [f32; 2],
    pub body: Option<u32>,
    /// Above (1) or below (-1) the player by more than [`HEIGHT_STEP`] under a height
    /// tweak, else 0.
    pub rise: i8,
}

/// Whether a mark `dz` above the player's feet (negative: below) shows as above or below.
pub fn rise_of(dz: f32) -> i8 {
    if dz > HEIGHT_STEP {
        1
    } else if dz < -HEIGHT_STEP {
        -1
    } else {
        0
    }
}

/// Each mark's [`Near::rise`] in [`CompassView`]'s order.
#[derive(Resource, Default, Debug, PartialEq, Clone)]
pub struct CompassRise(pub Vec<i8>);

/// The marks in range at the last look, whatever their bearing.
#[derive(Resource, Default, Debug, Clone)]
pub struct CompassNear(pub Vec<Near>);

/// The marks of `near` on the compass for a player at `here` facing `heading`
/// (degrees), each actor at its body's feet in `bodies` when it has one, sorted by kind
/// then place [design]. A quest target outside the visible band stays on the compass,
/// pinned at the band's end on its side ([`pinned`]).
pub fn marks(near: &[Near], heading: f32, here: [f32; 2], bodies: &dyn Fn(u32) -> Option<[f32; 2]>) -> Vec<(Mark, f32)> {
    marks_far(near, heading, here, bodies).into_iter().map(|(m, x, _, _)| (m, x)).collect()
}

/// [`marks`] with each mark's distance from the player (game units) and its rise.
pub fn marks_far(near: &[Near], heading: f32, here: [f32; 2], bodies: &dyn Fn(u32) -> Option<[f32; 2]>) -> Vec<(Mark, f32, f32, i8)> {
    let mut out: Vec<(Mark, f32, f32, i8)> = near
        .iter()
        .filter_map(|n| {
            let at = n.body.and_then(bodies).unwrap_or(n.at);
            let x = offset(heading, here, at);
            let d = (at[0] - here[0]).hypot(at[1] - here[1]);
            match n.mark {
                Mark::Quest | Mark::Player => Some((n.mark, pinned(x), d, n.rise)),
                _ => on_compass(x).then_some((n.mark, x, d, n.rise)),
            }
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    out
}

/// Each mark's strength in [`CompassView`]'s order: 1, or under the player's
/// Fade Pips by Distance tweak an actor's less the further it is within the sneak
/// range [design: docs/design/tweaks.md].
#[derive(Resource, Default, Debug, PartialEq, Clone)]
pub struct CompassAlpha(pub Vec<f32>);

/// The newly dead the compass has seen: since when, and whether the crosshair has been
/// on them (the Recently Dead tweak) [design: docs/design/tweaks.md].
type DeadSeen = std::collections::HashMap<u32, (f32, bool)>;

/// How faint an actor's pip at the sneak range's end gets (the tweak) [design].
const FARTHEST_PIP: f32 = 0.25;

/// The reach places show on the compass at the last look (game units, as `f32` bits),
/// for the Fade Places by Distance tweak [design: docs/design/tweaks.md].
static PLACE_RANGE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The reach doors show at under the Show Doors on Compass tweak at the last look (game
/// units, as `f32` bits), for its fade.
static DOOR_RANGE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The doors leading elsewhere (placed references with a teleport) of the player's place:
/// the interior's, or the worldspace's cells and its persistent cell; less those hidden
/// from the local map. FormID and place. Seamless doors weigh the same doors
/// (`crate::seamless::stage`, #5771).
pub(crate) fn doors_of(refs: &fnv_sim::refs::RefTable, loc: &Location) -> Vec<(u32, [f32; 3])> {
    let mut cells: Vec<FormId> = match loc.interior {
        Some(c) => vec![FormId(c)],
        None => refs.cell_world.iter().filter(|(_, w)| w.0 == loc.world).map(|(c, _)| *c).chain(refs.world_persistent.get(&FormId(loc.world)).copied()).collect(),
    };
    cells.sort();
    cells.dedup();
    cells
        .iter()
        .flat_map(|c| refs.by_cell.get(c).into_iter().flatten())
        .filter_map(|id| {
            let r = refs.get(*id)?;
            r.teleport.as_ref()?;
            (r.flags & crate::pipboy::data::read::HIDDEN_FROM_LOCAL_MAP == 0).then_some((id.0, r.pos))
        })
        .collect()
}

/// What the log last said of the map marker range: the range and the Perception (as `f32`
/// bits), the markers in range and those on the compass (#2348).
type RangeLogged = Option<(u32, u32, usize, usize)>;

/// The doors of the place the compass last looked in ([`doors_of`]), by its space.
type DoorCache = Option<(u32, Vec<(u32, [f32; 3])>)>;

/// The reach places showed on the compass at the last look (game units; 0 before one).
pub fn place_range() -> f32 {
    f32::from_bits(PLACE_RANGE.load(std::sync::atomic::Ordering::Relaxed))
}

pub struct CompassPlugin;

impl Plugin for CompassPlugin {
    fn build(&self, app: &mut App) {
        // The marks are placed after the player and the camera move and before the tile
        // HUD's writes (`crate::tiles`), so both drawings put them with this frame's strip.
        app.init_resource::<CompassView>()
            .init_resource::<CompassAlpha>()
            .init_resource::<CompassRise>()
            .init_resource::<CompassNear>()
            .add_systems(Update, place.after(PlaySet::Physics).before(PlaySet::Activation))
            .add_systems(Update, (discover, crate::challenges::notices, crate::game_start::notice, gather, draw).chain().in_set(PlaySet::Ui).after(crate::hud::HudSet))
            .add_systems(Update, crate::pipboy::data::refresh_quest_targets.in_set(PlaySet::Ui));
        crate::save::add_save_hook(app, SAVE_HOOK);
    }
}

pub(crate) const SAVE_HOOK: SaveHook = SaveHook {
    key: "map_markers_found",
    save: |w| serde_json::to_value(w.get_resource::<DataState>()?.discovered()).ok(),
    load: |w, v| {
        let found: BTreeSet<u32> = serde_json::from_value(v.clone()).unwrap_or_default();
        DataState::restore_discovered(w, found);
    },
    // Marker references by FormID (numbers): moved to the current load order, those of
    // plugins no longer loaded dropped.
    remap: Some(|v, r| {
        if let Some(a) = v.as_array_mut() {
            *a = a.iter().filter_map(|x| x.as_u64().and_then(|n| r.map(n as u32)).map(serde_json::Value::from)).collect();
        }
    }),
};

/// Markers found since the last frame: the message, the experience, the log.
#[allow(clippy::too_many_arguments)]
pub(crate) fn discover(state: Option<ResMut<DataState>>, mut script: Option<ResMut<ScriptState>>, mut sim: ResMut<SimState>, messages: Option<ResMut<QuestMessages>>, loading_save: Option<Res<crate::save::PendingEngine>>, mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>, tweaks: Option<Res<crate::tweaks::TweakSettings>>, (player, location): (Option<Res<Player>>, Option<Res<Location>>)) {
    let in_corner = tweaks.is_some_and(|t| t.discovered_in_corner);
    let Some(mut state) = state else { return };
    // Found before the game runs (the first frames): kept until it does, for the XP.
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    // A save is loading: its found markers are not back yet and drop from the queue
    // what the save already holds (`DataState::restore_discovered`; #1571).
    if loading_save.is_some() {
        return;
    }
    // The player's tweak marks the map markers near the player on the map [design: docs/design/tweaks.md].
    let reach = rt.game.tweaks.mark_nearby_places;
    if let (true, Some(p), Some(loc)) = (reach > 0.0, player.as_deref(), location.as_deref()) {
        if loc.interior.is_none() {
            for (form, pos, _) in state.markers_of(loc.world) {
                // Not a marker out of the world now (#3123), as discovery skips it.
                let near = (pos[0] - p.feet[0]).hypot(pos[1] - p.feet[1]) <= reach && sim.present(form);
                if near && rt.game.player.map_markers.insert(FormId(form)) {
                    info!("compass: {} marked on the map, within {reach:.0} units (tweak)", FormId(form));
                }
            }
        }
    }
    // The rules hear which markers are found (GetMapMarkerVisible), also after a load.
    if rt.game.player.found_markers.len() != state.discovered().len() {
        rt.game.set_found_markers(state.discovered().iter().map(|&f| FormId(f)));
    }
    let found = state.take_newly_found(Some(&rt.game));
    if found.is_empty() {
        return;
    }
    // A co-op guest keeps what it found for its own save (coop-shared-progress.md §2),
    // with joint progress on or off: the live found set is the host's (#6221).
    if rt.game.coop_guest {
        rt.game.player.claims.markers.extend(found.iter().map(|(f, _)| FormId(*f)));
    }
    let mut messages = messages;
    let xp = sim.forms.setting_f32("iXPRewardDiscoverMapMarker").map_or(DISCOVER_XP, |v| v as f64);
    for (form, name) in found {
        let gained = fnv_game::experience::award(&mut rt.game, fnv_game::experience::Source::Discovery, xp);
        // Discovery challenges and Locations Discovered ones (`fnv_game::challenges`), and
        // JIP's location-discover event, whose handlers see the world.
        with_world(rt, &mut sim, |rt| rt.game.challenge_marker_found(FormId(form)));
        info!("compass: discovered {name} ({}), +{gained} XP", FormId(form));
        // The player's tweak puts it in the corner instead of the banner [design: docs/design/tweaks.md].
        if in_corner && !name.trim().is_empty() {
            if let Some(c) = corner.as_deref_mut() {
                c.push(fnv_util::words::trf("Discovered: {name}", &[("name", &name)]).into());
            }
        } else if let (Some(m), false) = (messages.as_deref_mut(), name.trim().is_empty()) {
            m.push(QuestNotice::Discovered(name));
        }
    }
}

/// The NPCs and creatures of the loaded cells (and those a script moved in), and every
/// actor with a moving body (`PhysState::npcs`), with their feet: the body's or the
/// reference's place.
pub(crate) fn actors_near(g: &fnv_game::Game, bodies: &std::collections::HashMap<u32, [f32; 3]>) -> Vec<(FormId, [f32; 3])> {
    let placed = g.world.placed;
    let is_actor = |r: &FormId| placed.get(*r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
    let listed = g.loaded_cells.iter().filter_map(|c| placed.by_cell.get(c)).flatten().copied().chain(g.moved.iter().copied()).filter(is_actor);
    let walking = bodies.keys().map(|&id| FormId(id));
    chosen(listed, walking, |r| g.cell_of(r).is_some_and(|c| g.loaded_cells.contains(&c)))
        .into_iter()
        .filter_map(|r| {
            let feet = bodies.get(&r.0).copied().or_else(|| g.world.peek(r).map(|s| s.pos)).or_else(|| placed.get(r).map(|p| p.pos))?;
            Some((r, feet))
        })
        .collect()
}

/// The actors [`actors_near`] looks at: those `listed` (the loaded cells' and the moved)
/// whose cell is loaded now, and every one `walking` (with a moving body), wherever its
/// cell is. A body is made only for an actor the world runs near the player, so its cell
/// says nothing more (#3467: two Old World Blues lobotomites chased the player in from
/// 3,000 units and fought it at 550 without a mark; their cells did not pass the test).
fn chosen(listed: impl Iterator<Item = FormId>, walking: impl Iterator<Item = FormId>, in_loaded: impl Fn(FormId) -> bool) -> BTreeSet<FormId> {
    let mut ids: BTreeSet<FormId> = listed.filter(|r| in_loaded(*r)).collect();
    ids.extend(walking);
    ids
}

/// How far the compass shows actors: the player's Perception × [`ACTOR_RANGE_PER_PERCEPTION`],
/// or its most, Perception 10's, with Enhanced Sensors (entry point 69 Has Improved
/// Detection, "Max compass range" [documented: GECK wiki Perk entry points];
/// perk-entry-points.md §13).
pub(crate) fn actor_range(g: &mut fnv_game::Game) -> f32 {
    let perception = fnv_game::functions::actor_value_capped(g, FormId::PLAYER_REF, fnv_game::actor_values::PERCEPTION) as f32;
    let sensors = g.player_has_entry(fnv_game::perks::HAS_IMPROVED_DETECTION);
    let p = if sensors { MAX_PERCEPTION } else { perception.max(1.0) };
    p * ACTOR_RANGE_PER_PERCEPTION
}

/// The most a SPECIAL reaches [documented: GECK wiki Actor Value Indices, 1 to 10].
const MAX_PERCEPTION: f32 = 10.0;

/// How far the compass shows map markers: the load order's `iMapMarkerVisibleDistance`,
/// else [`MARKER_RANGE`]; the player's Perception plays no part (see the module notes;
/// [hypothesis: that this setting is the cut-off], #2348).
pub(crate) fn marker_range(forms: &fnv_sim::FormStore) -> f32 {
    forms.setting_f32("iMapMarkerVisibleDistance").unwrap_or(MARKER_RANGE)
}

/// The map markers of `markers` (form, place, found) within `range` of a player at
/// `here`, measured across the ground, that `present` lets through (not disabled):
/// hollow ([`Mark::Place`]) or filled ([`Mark::Found`]), whatever their bearing [design].
pub(crate) fn markers_near(markers: &[(u32, [f32; 3], bool)], here: [f32; 2], range: f32, present: &dyn Fn(u32) -> bool) -> Vec<Near> {
    markers
        .iter()
        .filter(|&&(form, pos, _)| present(form) && (pos[0] - here[0]).hypot(pos[1] - here[1]) <= range)
        .map(|&(_, pos, found)| Near { mark: if found { Mark::Found } else { Mark::Place }, at: [pos[0], pos[1]], body: None, rise: 0 })
        .collect()
}

/// Who and what is near, ten times a second.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // a Bevy system: its parameters
fn gather(
    time: Res<Time>,
    state: Res<State<PlayState>>,
    player: Option<Res<Player>>,
    control: Option<Res<crate::control::PlayerControl>>,
    location: Option<Res<Location>>,
    phys: Option<Res<PhysState>>,
    markers: Option<Res<DataState>>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: ResMut<SimState>,
    (mut poll, mut bodies): (Local<f32>, Local<std::collections::HashMap<u32, [f32; 3]>>),
    mut near: ResMut<CompassNear>,
    mut logged: Local<[usize; 6]>,
    mut graph: Local<Option<DoorGraph>>,
    mut logged_quest: Local<Option<(usize, usize)>>,
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    (mut dead_seen, target, mut door_cache, mut logged_places, mut logged_range, mut quest_door_cache, p2c1, p2c): (Local<DeadSeen>, Option<Res<crate::activate::Target>>, Local<DoorCache>, Local<PlacesLogged>, Local<RangeLogged>, Local<QuestDoorCache>, Option<Res<crate::codemod_p2c1::Phase2c1Bridge>>, Option<Res<crate::codemod_p2c::Phase2cBridge>>),
) {
    let _probe = bevy::log::info_span!("upd::ui_compass_gather").entered();
    // The player's tweak leaves hostile actors off the compass [design: docs/design/tweaks.md].
    let hide_foes = tweaks.as_ref().is_some_and(|t| t.hide_enemy_markers);
    let quest_reach = tweaks.as_ref().map_or(0.0, |t| t.quest_marker_reach);
    let pips_in_danger_only = tweaks.as_ref().is_some_and(|t| t.compass_pips_in_danger_only);
    let neutral_foes = tweaks.as_ref().is_some_and(|t| t.neutral_foes_on_compass);
    let companion_pips = tweaks.as_ref().is_some_and(|t| t.companion_pip > 0);
    let nearest_unfound = tweaks.as_ref().is_some_and(|t| t.nearest_unfound_on_compass);
    // The player's tweaks: above or below for quest marks and the player's marker.
    let (quest_height, marker_height) = tweaks.as_ref().map_or((false, false), |t| (t.compass_quest_height, t.compass_marker_height));
    // The player's tweak keeps the newly dead on the compass for a while, until the
    // crosshair has been on them [design: docs/design/tweaks.md].
    let dead_secs = tweaks.as_ref().map_or(0.0, |t| t.recent_dead_secs);
    let now = time.elapsed_secs();
    let looked = target.as_ref().and_then(|t| t.0.as_ref()).map(|t| t.form_id);
    *poll += time.delta_secs();
    if *poll < POLL || *state.get() != PlayState::Playing {
        return;
    }
    *poll = 0.0;
    let (Some(player), Some(phys)) = (player, phys) else { return };
    // Marks stand at their bearing from the camera's heading point, shared with the
    // strip [observed: hud.md §14.5].
    let heading = control.as_deref().map_or(player.heading, |c| c.view_heading(player.heading)).to_degrees();
    let feet = player.feet;
    let here = [feet[0], feet[1]];
    bodies.clear();
    bodies.extend(phys.npcs.iter().map(|(&id, b)| (id, b.ch.feet)));
    // Every mark in range, and the kinds of those in the compass's window now (the log).
    let mut found_near: Vec<Near> = Vec::new();
    let mut marks: Vec<Mark> = Vec::new();
    let mut perception = 5.0;
    // Actors in range and in the window left off because they sneak.
    let mut sneakers = 0;
    // Living actors with a mark in range, in the window or not (the log, #3467).
    let mut in_range = 0;
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        let found = with_world(rt, &mut sim, |rt| {
            let g = &mut rt.game;
            perception = fnv_game::functions::actor_value_capped(g, FormId::PLAYER_REF, fnv_game::actor_values::PERCEPTION) as f32;
            let range = actor_range(g);
            let mut out = Vec::new();
            // The nearest hostile mark's distance and offset, of all and of those not
            // invisible (Invisibility or Chameleon).
            let mut nearest: [Option<(f32, f32)>; 2] = [None; 2];
            for (r, at) in actors_near(g, &bodies) {
                let d = ((at[0] - feet[0]).powi(2) + (at[1] - feet[1]).powi(2) + (at[2] - feet[2]).powi(2)).sqrt();
                if d > range || !g.present(r) {
                    continue;
                }
                if g.is_dead(r) {
                    if dead_secs > 0.0 {
                        let (since, seen) = dead_seen.entry(r.0).or_insert((now, false));
                        *seen |= looked == Some(r.0);
                        if !*seen && now - *since < dead_secs {
                            let shown = on_compass(offset(heading, here, [at[0], at[1]]));
                            out.push((Near { mark: Mark::Actor, at: [at[0], at[1]], body: None, rise: 0 }, shown));
                        }
                    }
                    continue;
                }
                let shown = on_compass(offset(heading, here, [at[0], at[1]]));
                if !g.compass_shows(r) {
                    sneakers += usize::from(shown);
                    continue;
                }
                let fighting = g.awareness.get(r).and_then(|a| a.combat_target()).is_some_and(|(t, _)| t == FormId::PLAYER_REF);
                // On a co-op guest, the host's verdict (`Game::would_attack_player_in_view`).
                let hostile = fighting || g.would_attack_player_in_view(r);
                if hostile {
                    let x = offset(heading, here, [at[0], at[1]]);
                    let unseen = ["Invisibility", "Chameleon"].iter().filter_map(|n| fnv_game::functions::av_by_name(n)).any(|c| fnv_game::functions::actor_value_capped(g, r, c) > 0.0);
                    for k in [0, 1] {
                        if (k == 0 || !unseen) && nearest[k].is_none_or(|(nd, _)| d < nd) {
                            nearest[k] = Some((d, x));
                        }
                    }
                }
                if hostile && hide_foes {
                    continue;
                }
                // The player's tweaks: no pips unless in danger, and foes in the usual colour [design: docs/design/tweaks.md].
                if pips_in_danger_only && crate::hud::sneak_now(g) != crate::hud::Sneak::Danger {
                    continue;
                }
                let mark = if hostile && !neutral_foes {
                    Mark::Hostile
                } else if companion_pips && g.is_teammate(r) {
                    Mark::Companion
                } else {
                    Mark::Actor
                };
                out.push((Near { mark, at: [at[0], at[1]], body: bodies.contains_key(&r.0).then_some(r.0), rise: 0 }, shown));
            }
            g.other.jg9.compass_hostile = nearest.map(|n| n.map(|(_, x)| direction_of(x)));
            out
        });
        for (n, shown) in found {
            if shown {
                marks.push(n.mark);
            }
            in_range += usize::from(matches!(n.mark, Mark::Actor | Mark::Hostile | Mark::Companion));
            found_near.push(n);
        }
    }
    if let (Some(loc), Some(st)) = (location.as_deref(), markers.as_deref()) {
        if loc.interior.is_none() {
            let range = marker_range(sim.forms);
            PLACE_RANGE.store(range.to_bits(), std::sync::atomic::Ordering::Relaxed);
            // The player's tweak: a place not found yet shows only when the map shows it
            // [design: docs/design/tweaks.md].
            let unmapped = if tweaks.as_ref().is_some_and(|t| t.hide_unmapped_places) {
                st.unmapped_of(loc.world, script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game))
            } else {
                Default::default()
            };
            let listed: Vec<_> = st.markers_of(loc.world).into_iter().filter(|(form, _, _)| !unmapped.contains(form)).collect();
            let cm_base = fnv_codemod::phase2c1::CODEMOD_MARKER_FORM_BASE;
            let cm_end = fnv_codemod::phase2c1::CODEMOD_MARKER_FORM_END;
            let in_reach = markers_near(&listed, here, range, &|f| (f >= cm_base && f < cm_end) || sim.present(f));
            let in_range = in_reach.len();
            let mut shown = 0;
            for n in in_reach {
                if on_compass(offset(heading, here, n.at)) {
                    marks.push(n.mark);
                    shown += 1;
                }
                found_near.push(n);
            }
            // The range and the markers in it, beside the Perception they do not depend on
            // (#2348), whenever one of them changes.
            let now = (range.to_bits(), perception.to_bits(), in_range, shown);
            if *logged_range != Some(now) {
                info!("compass: map markers within {range:.0} units (Perception {perception}): {in_range} in range, {shown} on the compass");
                *logged_range = Some(now);
            }
            // The player's tweak: the nearest place not yet found shows at any distance
            // [design: docs/design/tweaks.md].
            if nearest_unfound {
                let away = |pos: [f32; 3]| (pos[0] - feet[0]).hypot(pos[1] - feet[1]);
                let nearest = listed.iter().copied().filter(|(form, _, found)| !found && sim.present(*form)).min_by(|a, b| away(a.1).total_cmp(&away(b.1)));
                if let Some((_, pos, _)) = nearest.filter(|n| away(n.1) > range) {
                    if on_compass(offset(heading, here, [pos[0], pos[1]])) {
                        marks.push(Mark::Place);
                    }
                    found_near.push(Near { mark: Mark::Place, at: [pos[0], pos[1]], body: None, rise: 0 });
                }
            }
        }
    }
    // The player's tweak: the doors of the player's place within its reach [design:
    // docs/design/tweaks.md].
    match (location.as_deref(), tweaks.as_deref().filter(|t| t.compass_doors)) {
        (Some(loc), Some(t)) => {
            let space = loc.interior.unwrap_or(loc.world);
            let reach = if loc.interior.is_some() { t.compass_doors_interior } else { t.compass_doors_exterior };
            DOOR_RANGE.store(if t.compass_doors_fade { reach } else { 0.0 }.to_bits(), std::sync::atomic::Ordering::Relaxed);
            if door_cache.as_ref().is_none_or(|(s, _)| *s != space) {
                let doors = doors_of(sim.refs, loc);
                info!("compass: {} doors in {:08X} (Show Doors on Compass)", doors.len(), space);
                *door_cache = Some((space, doors));
            }
            for &(form, pos) in door_cache.as_ref().map_or(&[][..], |(_, d)| d.as_slice()) {
                if !sim.present(form) || (pos[0] - feet[0]).hypot(pos[1] - feet[1]) > reach {
                    continue;
                }
                if on_compass(offset(heading, here, [pos[0], pos[1]])) {
                    marks.push(Mark::Door);
                }
                found_near.push(Near { mark: Mark::Door, at: [pos[0], pos[1]], body: None, rise: 0 });
            }
        }
        _ => *door_cache = None,
    }
    // The active quest's targets: how many have a place (themselves or a door), and how
    // many of those are in the compass's window now.
    let (mut placed, mut shown) = (0, 0);
    if let (Some(loc), Some(st)) = (location.as_deref(), markers.as_deref()) {
        // The doors that were destroyed (`SetDestroyed`): no way leads through them, and a
        // door destroyed or restored moves the marker (the cache forgets its routes).
        let destroyed = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| rt.game.destroyed_refs()).unwrap_or_default();
        // The models' bounds, by base form: a mark through a door stands on what is drawn.
        let bounds = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game.data.object_bounds);
        quest_door_cache.sync_serial((sim.world.lock_serial(), sim.world.presence_serial(), destroyed_stamp(&destroyed)));
        for c in st.marked_targets() {
            let graph = graph.get_or_insert_with(|| DoorGraph::build(sim.refs));
            let Some((pos, door)) = quest_mark_at(&sim, bounds, &destroyed, loc, graph, &mut quest_door_cache.routes, c.target, c.at, c.ignores_locks) else { continue };
            let itself = door.is_none();
            // The player's tweak: quest targets past this far are left off [design: docs/design/tweaks.md].
            if quest_reach > 0.0 && (pos[0] - feet[0]).hypot(pos[1] - feet[1]) > quest_reach {
                continue;
            }
            placed += 1;
            // Where each target is marked (itself or a door), logged when the door
            // changes or the place moves [`PLACE_LOG_STEP`] (#2464, #2458): with the body
            // the mark follows when it is the target itself.
            if place_moved(&mut logged_places, (c.quest.0, c.objective, c.index), door, pos) {
                let how = match door {
                    Some(d) => format!("at door {d}, the first of the way there"),
                    None => match bodies.get(&c.target.0) {
                        Some(b) => format!("itself, its body at ({:.0}, {:.0}, {:.0}), {:.0} units off", b[0], b[1], b[2], (b[0] - pos[0]).hypot(b[1] - pos[1])),
                        None => "itself, no body near the player".to_string(),
                    },
                };
                info!("compass: quest target {} placed at ({:.0}, {:.0}, {:.0}) {how}", c.target, pos[0], pos[1], pos[2]);
            }
            if on_compass(offset(heading, here, [pos[0], pos[1]])) {
                marks.push(Mark::Quest);
                shown += 1;
            }
            // A target that walks is followed by its body; a door stays.
            let body = (itself && c.at.is_none() && bodies.contains_key(&c.target.0)).then_some(c.target.0);
            let rise = if quest_height { rise_of(pos[2] - feet[2]) } else { 0 };
            found_near.push(Near { mark: Mark::Quest, at: [pos[0], pos[1]], body, rise });
        }
        // Phase 2C.1: active Zero-ESP codemod quest objective markers on the HUD compass.
        if let (Some(b2c1), Some(active_q)) = (p2c1.as_deref(), st.active_quest(None)) {
            if let Some(cq) = b2c1.quest_by_form(active_q) {
                for o in cq.objectives.values() {
                    if o.state != fnv_codemod::phase2c1::ObjectiveState::Active {
                        continue;
                    }
                    let pos_opt = match o.target {
                        fnv_codemod::phase2c1::ObjectiveTarget::None => None,
                        fnv_codemod::phase2c1::ObjectiveTarget::WorldPos { worldspace, position } => {
                            (loc.interior.is_none() && loc.world == worldspace).then_some((position, None))
                        }
                        fnv_codemod::phase2c1::ObjectiveTarget::RefTarget(raw_ref) => {
                            let resolved = p2c.as_deref().map(|b| b.resolve_world_ref(raw_ref)).unwrap_or(raw_ref);
                            let graph = graph.get_or_insert_with(|| DoorGraph::build(sim.refs));
                            quest_mark_at(&sim, bounds, &destroyed, loc, graph, &mut quest_door_cache.routes, FormId(resolved), None, false)
                                .map(|(p, door)| (p, door.is_none().then_some(resolved).filter(|id| bodies.contains_key(id))))
                        }
                    };
                    if let Some((pos, body)) = pos_opt {
                        if quest_reach > 0.0 && (pos[0] - feet[0]).hypot(pos[1] - feet[1]) > quest_reach {
                            continue;
                        }
                        placed += 1;
                        if on_compass(offset(heading, here, [pos[0], pos[1]])) {
                            marks.push(Mark::Quest);
                            shown += 1;
                        }
                        let rise = if quest_height { rise_of(pos[2] - feet[2]) } else { 0 };
                        found_near.push(Near { mark: Mark::Quest, at: [pos[0], pos[1]], body, rise });
                    }
                }
            }
        }
    }
    // The player's custom map marker, in the player's own place (module notes).
    let custom = script.as_deref().and_then(|s| s.rt.as_ref()).and_then(|rt| rt.game.custom_map_marker());
    if let (Some((space, pos)), Some(loc)) = (custom, location.as_deref()) {
        if space.0 == loc.interior.unwrap_or(loc.world) {
            let pos = pos.map(|v| v as f32);
            if on_compass(offset(heading, here, [pos[0], pos[1]])) {
                marks.push(Mark::Player);
            }
            let rise = if marker_height { rise_of(pos[2] - feet[2]) } else { 0 };
            found_near.push(Near { mark: Mark::Player, at: [pos[0], pos[1]], body: None, rise });
        }
    }
    if *logged_quest != Some((placed, shown)) {
        // The others are held at the compass's ends ([`pinned`]).
        info!("compass: {placed} quest target(s) placed, {shown} on the compass, {} held at an end", placed - shown);
        *logged_quest = Some((placed, shown));
    }
    let count = |k: &[Mark]| marks.iter().filter(|m| k.contains(m)).count();
    let counts = [count(&[Mark::Actor, Mark::Hostile, Mark::Companion]), count(&[Mark::Hostile]), count(&[Mark::Place, Mark::Found]), count(&[Mark::Found]), sneakers, in_range];
    if counts != *logged {
        let [actors, hostile, markers, found, sneakers, in_range] = counts;
        info!("compass: {actors} actors ({hostile} hostile), {markers} map markers ({found} found) on the compass, Perception {perception}, {sneakers} sneaking left off; {in_range} actors in range");
        *logged = counts;
    }
    near.0 = found_near;
}

/// Where the marks stand this frame (see the module notes): from the last look's
/// marks, the camera's heading (shared with the strip [observed: hud.md §14.5]) and the
/// player's and the actors' places now.
#[allow(clippy::type_complexity)]
pub(crate) fn place(
    state: Res<State<PlayState>>,
    player: Option<Res<Player>>,
    control: Option<Res<crate::control::PlayerControl>>,
    phys: Option<Res<PhysState>>,
    near: Res<CompassNear>,
    mut view: ResMut<CompassView>,
    (mut alpha, sim, tweaks, mut rise): (ResMut<CompassAlpha>, Option<Res<SimState>>, Option<Res<crate::tweaks::TweakSettings>>, ResMut<CompassRise>),
) {
    if *state.get() != PlayState::Playing {
        return;
    }
    let Some(player) = player else { return };
    let heading = control.as_deref().map_or(player.heading, |c| c.view_heading(player.heading)).to_degrees();
    let here = [player.feet[0], player.feet[1]];
    let body = |id: u32| phys.as_deref().and_then(|p| p.npcs.get(&id)).map(|b| [b.ch.feet[0], b.ch.feet[1]]);
    let far = marks_far(&near.0, heading, here, &body);
    view.set_if_neq(CompassView(far.iter().map(|&(m, x, _, _)| (m, x)).collect()));
    rise.set_if_neq(CompassRise(far.iter().map(|m| m.3).collect()));
    // The player's tweak: the sneak range, fSneakMaxDistance (times
    // fSneakExteriorDistanceMult outdoors), fades actors' pips [design: docs/design/tweaks.md].
    let fade = tweaks.as_ref().is_some_and(|t| t.compass_pips_fade);
    let range = if fade {
        let d = fnv_game::detection::Settings::default();
        let setting = |name: &str, or: f64| sim.as_deref().and_then(|s| s.forms.setting_f32(name)).unwrap_or(or as f32);
        let outdoors = phys.as_deref().is_some_and(|p| p.space == crate::phys::cells::Space::Exterior);
        setting("fSneakMaxDistance", d.max_distance) * if outdoors { setting("fSneakExteriorDistanceMult", d.exterior_distance_mult) } else { 1.0 }
    } else {
        0.0
    };
    // And its other tweak fades places over the reach they show at.
    let places = if tweaks.as_ref().is_some_and(|t| t.compass_places_fade) { f32::from_bits(PLACE_RANGE.load(std::sync::atomic::Ordering::Relaxed)) } else { 0.0 };
    let doors = f32::from_bits(DOOR_RANGE.load(std::sync::atomic::Ordering::Relaxed));
    let shade = |&(m, _, d, _): &(Mark, f32, f32, i8)| match m {
        Mark::Actor | Mark::Hostile | Mark::Companion if range > 0.0 => (1.0 - d / range).clamp(FARTHEST_PIP, 1.0),
        Mark::Place | Mark::Found if places > 0.0 => (1.0 - d / places).clamp(FARTHEST_PIP, 1.0),
        Mark::Door if doors > 0.0 => (1.0 - d / doors).clamp(FARTHEST_PIP, 1.0),
        _ => 1.0,
    };
    alpha.set_if_neq(CompassAlpha(far.iter().map(shade).collect()));
}

/// Each target check's (quest, objective, place in its list) last logged mark place: the
/// door, or `None` for the target itself, and where. Keyed by the check, not by the
/// target: two objectives may mark one reference, one ignoring locks and one not, at
/// two doors.
type PlacesLogged = std::collections::HashMap<(u32, i32, usize), (Option<FormId>, [f32; 3])>;

/// Whether target check `key`'s mark place is new: never logged, at another door, or
/// moved more than [`PLACE_LOG_STEP`]; then it is noted as logged.
fn place_moved(logged: &mut PlacesLogged, key: (u32, i32, usize), door: Option<FormId>, pos: [f32; 3]) -> bool {
    let moved = logged.get(&key).is_none_or(|(d, at)| *d != door || (at[0] - pos[0]).hypot(at[1] - pos[1]) > PLACE_LOG_STEP);
    if moved {
        logged.insert(key, (door, pos));
    }
    moved
}

/// Cached `DoorGraph::first_door` routes invalidated strictly by `World::lock_serial`,
/// `World::presence_serial` and the set of destroyed references ([`destroyed_stamp`]) so 10 Hz `compass::gather` polls in interiors do not re-run
/// whole-world door BFS every 100 ms when no door lock or presence changed [design].
#[derive(Default)]
struct QuestDoorCache {
    serial: (u64, u64, u64),
    routes: std::collections::HashMap<(QuestPlace, QuestPlace, bool), Option<FormId>>,
}

impl QuestDoorCache {
    fn sync_serial(&mut self, serial: (u64, u64, u64)) {
        if self.serial != serial {
            self.serial = serial;
            self.routes.clear();
        }
    }
}

/// A number that changes when the set of destroyed references does (their count and an
/// order-free mix of their numbers).
fn destroyed_stamp(destroyed: &std::collections::HashSet<FormId>) -> u64 {
    destroyed.iter().fold(destroyed.len() as u64, |acc, r| acc ^ u64::from(r.0).wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

/// Where the compass marks quest target `target` for a player at `loc` (see the module
/// notes): the target itself in the player's cell or worldspace, else the door of the
/// player's place that starts the way to it (`fnv_game::quest_targets::DoorGraph`);
/// `None` when no way through doors is known. With the door, or `None` for the target
/// itself. The door's mark stands where [`door_stand`] says.
#[allow(clippy::too_many_arguments)]
fn quest_mark_at(
    sim: &SimState,
    bounds: Option<&std::collections::HashMap<FormId, [i16; 6]>>,
    destroyed: &std::collections::HashSet<FormId>,
    loc: &Location,
    graph: &DoorGraph,
    routes: &mut std::collections::HashMap<(QuestPlace, QuestPlace, bool), Option<FormId>>,
    target: FormId,
    at: Option<(FormId, [f32; 3])>,
    ignores_locks: bool,
) -> Option<([f32; 3], Option<FormId>)> {
    let refs = sim.refs;
    let (cell, pos) = at.or_else(|| match sim.world.peek(target) {
        Some(s) => Some((s.cell?, s.pos)),
        None => refs.get(target).and_then(|p| Some((p.cell?, p.pos))),
    })?;
    let here = match loc.interior {
        Some(c) => QuestPlace::Interior(FormId(c)),
        None => QuestPlace::World(FormId(loc.world)),
    };
    let there = QuestPlace::of_cell(refs, cell);
    if here == there {
        return Some((pos, None));
    }
    let door = (*routes
        .entry((here, there, ignores_locks))
        .or_insert_with(|| graph.first_door(&sim.world, destroyed, here, there, ignores_locks)))?;
    Some((door_stand(sim, bounds, door)?, Some(door)))
}

/// Where door `door` is marked now, moved, turned and scaled as the world has it: the
/// compass's and the Pip-Boy maps' quest marks alike. On the middle of its bounds
/// ([`door_mark`]) when that is nearer the spot the way back through it sets the player
/// down on than its reference's origin is, else at the origin, also when no door leads back
/// [design; hypothesis: that this spot tells best which of the two is the doorway]. The
/// origin of some doors lies far off the door drawn (#9314), and the middle of others'
/// bounds as far off the doorway: one leaf of a double gate, an opening animation's reach,
/// an invisible door. Judged as the door was placed, which the spot belongs to, so a door
/// a script moves keeps the answer.
pub(crate) fn door_stand(sim: &SimState, bounds: Option<&std::collections::HashMap<FormId, [i16; 6]>>, door: FormId) -> Option<[f32; 3]> {
    let (now, placed) = (sim.world.peek(door), sim.refs.get(door));
    let (base, pos, rot) = now.map(|s| (s.base, s.pos, s.rot)).or_else(|| placed.map(|d| (d.base, d.pos, d.rot)))?;
    let scale = now.and_then(|s| s.scale).or_else(|| placed.and_then(|d| d.scale)).unwrap_or(1.0);
    let b = bounds.and_then(|b| b.get(&base));
    let on_bounds = placed.is_some_and(|d| {
        let back = d.teleport.and_then(|t| sim.refs.get(t.door)).and_then(|p| p.teleport).filter(|t| t.door == door);
        back.is_some_and(|spot| {
            let off = |at: [f32; 3]| (at[0] - spot.pos[0]).hypot(at[1] - spot.pos[1]);
            off(door_mark(d.pos, d.rot, d.scale.unwrap_or(1.0), b)) < off(d.pos)
        })
    });
    Some(if on_bounds { door_mark(pos, rot, scale, b) } else { pos })
}

/// A quest mark on a door's bounds ([`door_stand`]): across the ground on the middle of the
/// bounds (OBND) as placed, turned and scaled, at the height of their lowest point; at the
/// reference's own place without bounds [design; hypothesis: that the original marks the
/// door that is seen and not its origin]. The lowest point is where an
/// upright door's origin is, so the height tweak sees what it saw.
fn door_mark(pos: [f32; 3], rot: [f32; 3], scale: f32, bounds: Option<&[i16; 6]>) -> [f32; 3] {
    let Some(b) = bounds.filter(|b| (0..3).all(|i| b[i] <= b[i + 3]) && **b != [0; 6]) else { return pos };
    let place = crate::moved::ref_affine(pos, rot, scale);
    let b = b.map(f32::from);
    let middle = place.transform_point3(Vec3::new(b[0] + b[3], b[1] + b[4], b[2] + b[5]) * 0.5);
    let lowest = (0..8)
        .map(|k| place.transform_point3(Vec3::from_array([0, 1, 2].map(|i| b[i + 3 * (k >> i & 1)]))).z)
        .fold(f32::INFINITY, f32::min);
    [middle.x, middle.y, lowest]
}

struct Art {
    door: Option<Handle<Image>>,
    tick: Option<Handle<Image>>,
    landmark: Option<Handle<Image>>,
    found: Option<Handle<Image>>,
    quest: Option<Handle<Image>>,
    player: Option<Handle<Image>>,
}

/// The Compass Fade Left Side tweak's shade of a mark `x` right of the heading point:
/// whole from the middle rightwards, down to a fifth at the left end (ours) [design: docs/design/tweaks.md].
fn left_fade(x: f32) -> f32 {
    if x >= 0.0 {
        1.0
    } else {
        (1.0 + x / COMPASS_VISIBLE).clamp(0.2, 1.0)
    }
}

/// A mark's picture's box in the compass window, its left edge at `left`: `(left, top,
/// width, height)`. The actor ticks (also hostile and companion) stand by the original's
/// tick box (#3310); the other marks in the map marker's box [hypothesis: the quest and
/// player pictures laid out as the landmark's, the same 40 x 50 at y 5 in the HUD file].
fn mark_box(mark: Mark, left: f32, sharp: bool) -> (f32, f32, f32, f32) {
    match mark {
        Mark::Actor | Mark::Hostile | Mark::Companion => (left, TICK_TOP, TICK_SIZE, TICK_SIZE),
        Mark::Place | Mark::Found | Mark::Quest | Mark::Player | Mark::Door => (left, landmark_top(mark, sharp), LANDMARK_SIZE, LANDMARK_SIZE),
    }
}

/// The vector shape of a mark's picture while Sharp (`crate::vector_hud`).
fn vector_shape(mark: Mark) -> crate::vector_hud::Decoration {
    use crate::vector_hud::Decoration as D;
    match mark {
        Mark::Actor | Mark::Hostile | Mark::Companion => D::ActorTick,
        Mark::Quest => D::QuestMark,
        Mark::Place => D::PlaceMark,
        Mark::Found => D::FoundMark,
        Mark::Player => D::PlayerMark,
        Mark::Door => D::DoorMark,
    }
}

/// A map, quest, player or door mark's box's top in the window: while Sharp its shape's top
/// a line's width under the letters' baseline (`crate::vector_hud::MARK_TOP`) [design: the
/// review of the vector HUD, "only location/quest markers should be on the bottom"].
fn landmark_top(mark: Mark, sharp: bool) -> f32 {
    if sharp {
        crate::vector_hud::MARK_TOP - crate::vector_hud::mark_anchor(vector_shape(mark)).y
    } else {
        LANDMARK_Y - LANDMARK_MIDDLE.y * LANDMARK_SIZE
    }
}

/// How far right of its box's left a mark's picture's middle stands (on the bearing).
fn mark_middle(mark: Mark, sharp: bool) -> f32 {
    match (mark, sharp) {
        (_, true) => crate::vector_hud::mark_anchor(vector_shape(mark)).x,
        (Mark::Actor | Mark::Hostile | Mark::Companion, false) => TICK_MIDDLE * TICK_SIZE,
        _ => LANDMARK_MIDDLE.x * LANDMARK_SIZE,
    }
}

/// A mark's node's left edge in the compass window for a mark `x` right of the heading
/// point: the tick's bar's middle, the triangle's middle on the bearing; without the
/// game's pictures a 4-unit block's middle.
fn mark_left(mark: Mark, x: f32, picture: bool, sharp: bool) -> f32 {
    let x = COMPASS_HEADING + x;
    if picture {
        x - mark_middle(mark, sharp)
    } else {
        x - 2.0
    }
}

/// The marks' nodes as spawned: each mark's kind and node, and its above-or-below bar
/// with the rise it shows, in [`CompassView`]'s order.
#[derive(Default)]
struct Spawned(Vec<(Mark, Entity, Option<RiseBar>)>);

/// A drawn above-or-below bar: the rise it shows and its node.
type RiseBar = (i8, Entity);

/// The above-or-below bar of a mark whose picture's box has its left edge at `left`:
/// its left and top in the compass window.
fn rise_bar_at(left: f32, rise: i8, mark: Mark, sharp: bool) -> (f32, f32) {
    let top = landmark_top(mark, sharp);
    let x = left + mark_middle(mark, sharp) - RISE_BAR.x / 2.0;
    let y = if rise > 0 { top - RISE_GAP - RISE_BAR.y } else { top + LANDMARK_SIZE + RISE_GAP };
    (x, y)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    mut commands: Commands,
    view: Res<CompassView>,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    layers: Query<Entity, With<CompassMarks>>,
    under: Query<Entity, With<CompassTicks>>,
    added: Query<(), Added<CompassMarks>>,
    mut nodes: Query<&mut Node>,
    mut art: Local<Option<Art>>,
    mut spawned: Local<Spawned>,
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    (alpha, rise, mut was_sharp): (Option<Res<CompassAlpha>>, Option<Res<CompassRise>>, Local<Option<bool>>),
    mut rebuild: crate::interface::HudRebuild,
    mut ticks_logged: Local<[bool; 3]>,
) {
    let _probe = bevy::log::info_span!("upd::ui_compass_draw").entered();
    // The HUD made again (`crate::hud`): its new layer gets the marks from the next frame.
    if rebuild.stale() {
        spawned.0.clear();
        return;
    }
    let rise_of_mark = |k: usize| rise.as_ref().and_then(|r| r.0.get(k)).copied().unwrap_or(0);
    let companion = crate::tweaks::companion_colour(tweaks.as_deref());
    // The HUD's lengths at the UI scale (`crate::interface::hud_units`, #1631).
    let _hud = crate::interface::hud_units();
    let (Ok(layer), Ok(under)) = (layers.single(), under.single()) else { return };
    // Drawn again when the Menu Font switch changes: the vector marks stand by their own
    // shapes (`crate::vector_hud::mark_anchor`).
    let sharp = crate::vector_font::sharp();
    let switched = was_sharp.replace(sharp).is_some_and(|w| w != sharp);
    let fresh = added.get(layer).is_ok() || switched;
    let alpha_changed = alpha.as_ref().is_some_and(|a| a.is_changed()) || rise.as_ref().is_some_and(|r| r.is_changed());
    if !view.is_changed() && !fresh && !alpha_changed {
        return;
    }
    let art = art.get_or_insert_with(|| {
        let bc = bc_supported(formats.as_deref());
        let mut read = |p: &str| data.as_deref().and_then(|d| texture(p, d, &mut images, bc)).map(|t| t.0);
        Art { tick: read(TICK), landmark: read(LANDMARK), found: read(LANDMARK_FOUND), quest: read(QUEST), player: read(PLAYER_MARKER), door: read(DOOR) }
    });
    let image_of = |mark: Mark| match mark {
        Mark::Actor | Mark::Hostile | Mark::Companion => &art.tick,
        Mark::Found => &art.found,
        Mark::Quest => &art.quest,
        Mark::Player => &art.player,
        Mark::Place => &art.landmark,
        Mark::Door => &art.door,
    };
    // The same kinds in the same order: the nodes move, every frame while the player
    // turns, without being spawned again (T12d) [design].
    // The player's tweak: marks fade toward the compass's left end; drawn again each
    // frame for their shade [design: docs/design/tweaks.md].
    let fade_left = tweaks.as_ref().is_some_and(|t| t.compass_fade_left);
    if !fade_left && !alpha_changed && !fresh && spawned.0.len() == view.0.len() && spawned.0.iter().zip(&view.0).all(|(a, b)| a.0 == b.0) {
        for (&(mark, entity, bar), &(_, x)) in spawned.0.iter().zip(&view.0) {
            let picture = image_of(mark).is_some();
            let left = mark_left(mark, x, picture, sharp);
            let want_left = u(left);
            if let Ok(mut node) = nodes.get_mut(entity) {
                if node.left != want_left {
                    node.left = want_left;
                }
            }
            if let Some((r, bar)) = bar {
                let want_bar_left = u(rise_bar_at(left, r, mark, sharp && picture).0);
                if let Ok(mut node) = nodes.get_mut(bar) {
                    if node.left != want_bar_left {
                        node.left = want_bar_left;
                    }
                }
            }
        }
        return;
    }
    let mut out = Vec::with_capacity(view.0.len());
    commands.entity(layer).despawn_related::<Children>();
    commands.entity(under).despawn_related::<Children>();
    for (k, &(mark, x)) in view.0.iter().enumerate() {
        let image = image_of(mark);
        let layer = if matches!(mark, Mark::Actor | Mark::Hostile | Mark::Companion) { under } else { layer };
        commands.entity(layer).with_children(|p| {
            let left = mark_left(mark, x, image.is_some(), sharp);
            let (bx, by, bw, bh) = mark_box(mark, left, sharp && image.is_some());
            let node = at(bx, by, bw, bh);
            let colour = match mark {
                Mark::Hostile => crime_colour(),
                Mark::Companion => companion.unwrap_or_else(|| amber(255.0)),
                _ => amber(255.0),
            };
            let colour = if fade_left && !matches!(mark, Mark::Quest | Mark::Player) { colour.with_alpha(left_fade(x)) } else { colour };
            // The Fade Pips by Distance tweak (`CompassAlpha`).
            let colour = match alpha.as_ref().and_then(|a| a.0.get(k)).copied().filter(|a| *a < 1.0) {
                Some(a) => colour.with_alpha(colour.alpha() * a),
                None => colour,
            };
            // Where a tick kind is first drawn, once each (#3310, smoke `compass-tick-place`).
            let kind = match mark {
                Mark::Actor => Some(0),
                Mark::Hostile => Some(1),
                Mark::Companion => Some(2),
                _ => None,
            };
            if let (Some(k), Some(_)) = (kind, image) {
                if !std::mem::replace(&mut ticks_logged[k], true) {
                    info!("compass: {mark:?} tick drawn {bw} x {bh} at y {by:.3} of the window, its bar ending at {end:.1}", end = by + TICK_BAR_ROWS / 32.0 * bh);
                }
            }
            let id = match image {
                Some(image) => {
                    let mut e = p.spawn((node, ImageNode { color: colour, image_mode: NodeImageMode::Stretch, ..ImageNode::new(image.clone()) }));
                    // In vector while Sharp (`crate::vector_hud`): the actors' ticks and the
                    // quest, place, player and door marks.
                    e.insert(crate::vector_hud::Decor::new(vector_shape(mark)));
                    e.id()
                }
                // Without the game's pictures: a small block.
                None => p.spawn((at(left, if matches!(mark, Mark::Actor | Mark::Hostile | Mark::Companion) { 10.0 } else { 40.0 }, 4.0, 12.0), BackgroundColor(colour))).id(),
            };
            // The height tweaks' bar over or under the picture.
            let r = rise_of_mark(k);
            let bar = (r != 0).then(|| {
                let (bx, by) = rise_bar_at(left, r, mark, sharp && image.is_some());
                (r, p.spawn((at(bx, by, RISE_BAR.x, RISE_BAR.y), BackgroundColor(colour))).id())
            });
            out.push((mark, id, bar));
        });
    }
    spawned.0 = out;
}

#[cfg(test)]
pub(crate) mod tests {
    /// #3467: an actor with a moving body is looked at whatever its cell; one without a
    /// body only when its cell is loaded.
    #[test]
    fn an_actor_with_a_body_is_looked_at_whatever_its_cell() {
        use super::chosen;
        use fnv_sim::FormId;
        let loaded = |r: FormId| r.0 < 10;
        // 1 placed in a loaded cell; 20 listed, its cell not loaded, no body; 30 walked in
        // from a cell not loaded, with a body; 2 listed and with a body.
        let ids = chosen([FormId(1), FormId(20), FormId(2)].into_iter(), [FormId(30), FormId(2)].into_iter(), loaded);
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), [FormId(1), FormId(2), FormId(30)]);
    }

    use super::*;

    /// Two objectives marking one reference at two doors (one ignores locks) each keep
    /// their own logged place: logged once each, not again every look while nothing
    /// moves; a move past the step is logged again (Sol review of #2461/#2464).
    #[test]
    fn two_objectives_on_one_target_log_their_places_once() {
        let mut logged = PlacesLogged::new();
        let (a, b) = ((0x1234, 10, 0), (0x1234, 20, 0));
        let (door_a, door_b) = (Some(FormId(0x501)), Some(FormId(0x502)));
        for first in [true, false, false] {
            assert_eq!(place_moved(&mut logged, a, door_a, [0.0, 0.0, 0.0]), first);
            assert_eq!(place_moved(&mut logged, b, door_b, [100.0, 0.0, 0.0]), first);
        }
        assert!(!place_moved(&mut logged, a, door_a, [PLACE_LOG_STEP - 1.0, 0.0, 0.0]));
        assert!(place_moved(&mut logged, a, None, [0.0, 0.0, 0.0]), "another door, or the target itself");
        assert!(place_moved(&mut logged, b, door_b, [100.0 + PLACE_LOG_STEP + 1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_mark_stands_at_its_bearing_from_the_heading() {
        // North of a player facing north: at the heading point; east: a quarter strip
        // right [observed: hud.md §14.5].
        assert_eq!(offset(0.0, [0.0, 0.0], [0.0, 100.0]), 0.0);
        assert!((offset(0.0, [0.0, 0.0], [100.0, 0.0]) - 256.0).abs() < 1e-3);
        // Facing east, a thing to the north is a quarter strip left.
        assert!((offset(90.0, [0.0, 0.0], [0.0, 100.0]) + 256.0).abs() < 1e-3);
        // The difference wraps: facing 350, a thing at 10 is 20 degrees right.
        let ten = [10f32.to_radians().sin(), 10f32.to_radians().cos()];
        assert!((offset(350.0, [0.0, 0.0], ten) - 20.0 * 1024.0 / 360.0).abs() < 1e-2);
        // Behind the player: off the compass.
        assert!(!on_compass(offset(0.0, [0.0, 0.0], [0.0, -100.0])));
        assert!(on_compass(offset(0.0, [0.0, 0.0], [30.0, 100.0])));
    }

    /// T12d: the marks keep their place to a fraction of a unit, move with the heading
    /// every frame, and an actor's mark follows its body between looks.
    #[test]
    fn the_marks_move_smoothly_with_the_heading_and_the_bodies() {
        let near = [
            Near { mark: Mark::Actor, at: [0.0, 100.0], body: Some(7), rise: 0 },
            Near { mark: Mark::Place, at: [0.0, 100.0], body: None, rise: 0 },
            Near { mark: Mark::Quest, at: [0.0, -100.0], body: None, rise: 0 },
        ];
        let none = |_: u32| None;
        // Turning a tenth of a degree moves the marks 1024 / 3600 units, not 0 or 1.
        let a = marks(&near, 0.0, [0.0, 0.0], &none);
        let b = marks(&near, 0.1, [0.0, 0.0], &none);
        assert_eq!(a.iter().map(|m| m.0).collect::<Vec<_>>(), [Mark::Actor, Mark::Place, Mark::Quest]);
        // (The quest target straight behind is held at an end, the left at 180 degrees off
        // and the right just under: not compared.)
        for (a, b) in a.iter().zip(&b).take(2) {
            assert!((a.1 - b.1 - 1024.0 / 3600.0).abs() < 1e-3, "{a:?} {b:?}");
        }
        // The actor's body has walked east: its mark with it, the place's stays.
        let walked = |id: u32| (id == 7).then_some([10.0, 100.0]);
        let c = marks(&near, 0.0, [0.0, 0.0], &walked);
        assert!((c[0].1 - offset(0.0, [0.0, 0.0], [10.0, 100.0])).abs() < 1e-4 && c[0].1 > 1.0);
        // An actor behind the player has none.
        let behind = [Near { mark: Mark::Actor, at: [0.0, -100.0], body: None, rise: 0 }];
        assert!(marks(&behind, 0.0, [0.0, 0.0], &none).is_empty());
        assert_eq!(c[1].1, a[1].1);
        // The quest target behind the player is held at the band's left end (T12e).
        assert!(c.contains(&(Mark::Quest, -COMPASS_VISIBLE)));
        // A mark's node keeps the fraction.
        assert_eq!(mark_left(Mark::Place, 0.25, false, false), COMPASS_HEADING + 0.25 - 2.0);
    }

    /// T12e: a quest target off the band is held at the end on its side; inside, at its
    /// bearing.
    #[test]
    fn a_quest_target_off_the_compass_is_held_at_its_end() {
        let none = |_: u32| None;
        let at = |to: [f32; 2]| marks(&[Near { mark: Mark::Quest, at: to, body: None, rise: 0 }], 0.0, [0.0, 0.0], &none);
        // Due east (256 right) and due west: held at the right and the left end.
        assert_eq!(at([100.0, 0.0]), [(Mark::Quest, COMPASS_VISIBLE)]);
        assert_eq!(at([-100.0, 0.0]), [(Mark::Quest, -COMPASS_VISIBLE)]);
        // 30 degrees right: at its bearing.
        let thirty = [30f32.to_radians().sin(), 30f32.to_radians().cos()];
        assert!((at(thirty)[0].1 - 30.0 * 1024.0 / 360.0).abs() < 1e-2);
        assert_eq!(pinned(-140.0), -139.0);
        assert_eq!(pinned(12.5), 12.5);
    }

    /// #2348: map markers show within `iMapMarkerVisibleDistance` (10000 without it, as
    /// the masters lack it), found or not; the range takes no Perception.
    #[test]
    fn map_markers_show_within_the_game_setting_whatever_the_perception() {
        use fnv_sim::settings::Setting;
        let mut forms = fnv_sim::FormStore::default();
        assert_eq!(marker_range(&forms), MARKER_RANGE);
        assert_eq!(MARKER_RANGE, 10000.0);
        // Unfound 9,000 units north of the player, found 11,000 south, and a disabled one
        // 500 east: only the first is in range.
        let markers = [(1, [0.0, 9000.0, 50.0], false), (2, [0.0, -11000.0, 0.0], true), (3, [500.0, 0.0, 0.0], true)];
        let present = |f: u32| f != 3;
        let near = markers_near(&markers, [0.0, 0.0], marker_range(&forms), &present);
        assert_eq!(near, [Near { mark: Mark::Place, at: [0.0, 9000.0], body: None, rise: 0 }]);
        // A found marker in range is filled.
        let found = [(4, [6000.0, 7900.0, 0.0], true)];
        assert_eq!(markers_near(&found, [0.0, 0.0], MARKER_RANGE, &|_| true), [Near { mark: Mark::Found, at: [6000.0, 7900.0], body: None, rise: 0 }]);
        // A plugin's setting wins over the default, farther or nearer.
        forms.settings.insert("imapmarkervisibledistance".into(), Setting::Int(12000));
        assert_eq!(marker_range(&forms), 12000.0);
        assert_eq!(markers_near(&markers, [0.0, 0.0], marker_range(&forms), &present).len(), 2);
        forms.settings.insert("imapmarkervisibledistance".into(), Setting::Int(3000));
        assert!(markers_near(&markers, [0.0, 0.0], marker_range(&forms), &present).is_empty());
    }

    #[test]
    fn the_players_marker_is_held_at_an_end_and_keeps_its_rise() {
        let none = |_: u32| None;
        let near = [Near { mark: Mark::Player, at: [100.0, 0.0], body: None, rise: 1 }, Near { mark: Mark::Quest, at: [0.0, 100.0], body: None, rise: -1 }];
        let far = marks_far(&near, 0.0, [0.0, 0.0], &none);
        // Sorted by kind: the quest mark first, the player's marker drawn over it.
        assert_eq!(far.iter().map(|m| (m.0, m.3)).collect::<Vec<_>>(), [(Mark::Quest, -1), (Mark::Player, 1)]);
        assert_eq!(far[1].1, COMPASS_VISIBLE);
        assert_eq!((rise_of(HEIGHT_STEP + 1.0), rise_of(-HEIGHT_STEP - 1.0), rise_of(HEIGHT_STEP)), (1, -1, 0));
        // The bar stands over the picture for above, under it for below, on its middle.
        let (x, above) = rise_bar_at(100.0, 1, Mark::Quest, false);
        let (_, below) = rise_bar_at(100.0, -1, Mark::Quest, false);
        assert!(above < LANDMARK_Y && below > LANDMARK_Y);
        assert!((x + RISE_BAR.x / 2.0 - (100.0 + LANDMARK_MIDDLE.x * LANDMARK_SIZE)).abs() < 1e-4);
    }

    /// While Sharp the place, quest, player and door marks stand with their shapes' tops a
    /// line's width under the letters' baseline and their middles on the bearing; the
    /// actors' ticks keep their box's top (`crate::vector_hud::mark_anchor`).
    #[test]
    fn the_vector_marks_stand_under_the_letters_on_their_bearing() {
        let baseline = crate::vector_hud::LETTER_BASE;
        for mark in [Mark::Place, Mark::Found, Mark::Quest, Mark::Player, Mark::Door] {
            let left = mark_left(mark, 12.5, true, true);
            let (x, top, _, _) = mark_box(mark, left, true);
            let anchor = crate::vector_hud::mark_anchor(vector_shape(mark));
            assert!((top + anchor.y - (baseline + 3.0 / crate::vector_hud::GRID)).abs() < 1e-4, "{mark:?}");
            assert!((x + anchor.x - (COMPASS_HEADING + 12.5)).abs() < 1e-4, "{mark:?}");
        }
        let (_, top, _, _) = mark_box(Mark::Hostile, 0.0, true);
        assert_eq!(top, TICK_TOP);
        let (x, above) = rise_bar_at(100.0, 1, Mark::Quest, true);
        assert!(above < crate::vector_hud::MARK_TOP && (x + RISE_BAR.x / 2.0 - (100.0 + 13.0 / crate::vector_hud::GRID)).abs() < 1e-4);
    }

    /// #3310: an actor's tick (neutral, hostile, companion) is drawn in the box the file
    /// and the original give it, a texel a unit, so its bar ends 27 units down the window
    /// (30.9 before #3310, on the strip's line; 26.1 after its first change, the bar too
    /// high and too thin), at any HUD scale; the map marker's box is unchanged.
    #[test]
    fn an_actor_tick_stands_where_the_originals_box_puts_its_bar() {
        use crate::interface::units_at;
        for mark in [Mark::Actor, Mark::Hostile, Mark::Companion] {
            let left = mark_left(mark, 12.5, true, false);
            let (x, top, w, h) = mark_box(mark, left, false);
            // The group's y 10 and the tick's -10; 32 x 32.
            assert_eq!((top, w, h), (0.0, 32.0, 32.0), "{mark:?}");
            let bar_end = top + TICK_BAR_ROWS / 32.0 * h;
            assert!((bar_end - 27.0).abs() < 1e-4, "{mark:?}: the bar ends at {bar_end}");
            // The bar's middle stays on the bearing.
            assert!((x + TICK_MIDDLE * w - (COMPASS_HEADING + 12.5)).abs() < 1e-4);
        }
        // The control: the map marker's box as before.
        let place = mark_box(Mark::Place, 100.0, false);
        assert_eq!(place, (100.0, LANDMARK_Y - LANDMARK_MIDDLE.y * LANDMARK_SIZE, LANDMARK_SIZE, LANDMARK_SIZE));
        assert_eq!(mark_box(Mark::Quest, 100.0, false), place);
        // At two HUD scales the tick keeps its place in the window: its node's top and the
        // window's height scale together.
        for scale in [1.0, 1.5] {
            let _units = units_at(scale);
            let window = at(0.0, 0.0, crate::hud::COMPASS.x, crate::hud::COMPASS.y);
            let (x, y, w, h) = mark_box(Mark::Hostile, 40.0, false);
            let tick = at(x, y, w, h);
            let (Val::Vh(top), Val::Vh(height), Val::Vh(room)) = (tick.top, tick.height, window.height) else {
                panic!("the HUD's nodes are in view heights");
            };
            assert!((top / room - TICK_TOP / crate::hud::COMPASS.y).abs() < 1e-6, "at {scale}");
            assert!(((top + height * TICK_BAR_ROWS / 32.0) / room - 27.0 / crate::hud::COMPASS.y).abs() < 1e-6, "at {scale}");
        }
    }

    #[test]
    fn due_north_of_a_player_facing_north_stands_at_148() {
        assert_eq!(COMPASS_HEADING + offset(0.0, [0.0, 0.0], [0.0, 100.0]), 148.0);
    }

    #[test]
    fn a_mark_shows_in_the_visible_band() {
        // The sweep showed the tick at ±45 degrees and hid it at ±50
        // [observed: hud.md §14.5].
        for bearing in [-45.0, 45.0] {
            assert!(on_compass(offset(-bearing, [0.0, 0.0], [0.0, 100.0])));
        }
        for bearing in [-50.0, 50.0] {
            assert!(!on_compass(offset(-bearing, [0.0, 0.0], [0.0, 100.0])));
        }
        for x in [-139.0, 139.0] {
            assert!(on_compass(x));
            assert!(!on_compass(x.signum() * 140.0));
        }
    }

    /// A simulation of one worldspace and an interior behind load door 0x10 of it, placed at
    /// `pos`, turned `rot` and scaled `scale`; the target 0x30 stands in the interior.
    pub(crate) fn sim_with_a_door(pos: [f32; 3], rot: [f32; 3], scale: Option<f32>, landing: [f32; 3]) -> SimState {
        use fnv_sim::refs::Teleport;
        use fnv_sim::{refs::PlacedRef, FormStore, RefTable, SimConfig, World};
        let (outside, inside) = (FormId(0x20), FormId(0x21));
        let placed = |id: u32, cell: FormId, to: Option<u32>| PlacedRef {
            id: FormId(id), sig: *b"REFR", edid: None, base: FormId(0x100), cell: Some(cell), stored_in: Some(cell),
            plugin: 0, flags: 0, in_persistent_group: false, pos: [0.0; 3], rot: [0.0; 3], scale: None, count: None, ammo: None,
            health: None, owner: None, lock: None,
            teleport: to.map(|d| Teleport { door: FormId(d), pos: [0.0; 3], rot: [0.0; 3], no_alarm: false }),
            enable_parent: None, linked: None, patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
            open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false, prompt: None, radiation: None,
            radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
        };
        let mut table = RefTable::default();
        table.cell_world.insert(outside, FormId(0x40));
        for r in [PlacedRef { pos, rot, scale, ..placed(0x10, outside, Some(0x11)) }, PlacedRef { teleport: Some(Teleport { door: FormId(0x10), pos: landing, rot: [0.0; 3], no_alarm: false }), ..placed(0x11, inside, None) }, placed(0x30, inside, None)] {
            table.refs.insert(r.id, r);
        }
        let forms: &'static FormStore = Box::leak(Box::default());
        let refs: &'static RefTable = Box::leak(Box::new(table));
        SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) }
    }

    /// The mark of the target behind that door, whose model's bounds are `bounds`.
    fn mark_through_the_door(sim: &SimState, bounds: Option<[i16; 6]>) -> [f32; 3] {
        let bounds: std::collections::HashMap<_, _> = bounds.map(|b| (FormId(0x100), b)).into_iter().collect();
        let loc = Location { world: 0x40, interior: None };
        let (pos, door) = quest_mark_at(sim, Some(&bounds), &Default::default(), &loc, &DoorGraph::build(sim.refs), &mut Default::default(), FormId(0x30), None, false).unwrap();
        assert_eq!(door, Some(FormId(0x10)));
        pos
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 0.01)
    }

    /// #9314: a door whose model lies away from its reference's origin is marked where it is
    /// drawn, its placement's turn and scale included, and where a script put it since.
    #[test]
    fn a_mark_through_a_door_stands_on_the_door_drawn() {
        use std::f32::consts::FRAC_PI_2;
        // The model's middle is 800 units along its own +y.
        let offset = Some([-100, 780, 0, 100, 820, 250]);
        let at = [1000.0, 4000.0, 64.0];
        // The way back sets the player down before the door drawn.
        let mark = |rot, scale, landing| mark_through_the_door(&sim_with_a_door(at, rot, scale, landing), offset);
        assert!(close(mark([0.0; 3], None, [1000.0, 4700.0, 64.0]), [1000.0, 4800.0, 64.0]));
        // A placement's turn is clockwise seen from above: +y goes to +x.
        assert!(close(mark([0.0, 0.0, FRAC_PI_2], None, [1700.0, 4000.0, 64.0]), [1800.0, 4000.0, 64.0]));
        assert!(close(mark([0.0, 0.0, FRAC_PI_2], Some(0.5), [1300.0, 4000.0, 64.0]), [1400.0, 4000.0, 64.0]));
        // Moved and scaled by a script.
        let mut sim = sim_with_a_door(at, [0.0; 3], Some(0.5), [1000.0, 4300.0, 64.0]);
        {
            let s = sim.world.get(FormId(0x10)).unwrap();
            (s.pos, s.scale) = ([0.0, 0.0, 10.0], Some(2.0));
        }
        assert!(close(mark_through_the_door(&sim, offset), [0.0, 1600.0, 10.0]));
    }

    /// #9314: a door whose bounds' middle is further from where the way back sets the player
    /// down than its origin is (a gate's opening reach) keeps its mark at the origin, as does
    /// one no door leads back to.
    #[test]
    fn a_door_whose_bounds_reach_away_from_the_doorway_is_marked_at_its_origin() {
        let (at, reach) = ([1000.0, 4000.0, 64.0], Some([-100, 780, 0, 100, 820, 250]));
        let landing = [1000.0, 3850.0, 64.0];
        assert_eq!(mark_through_the_door(&sim_with_a_door(at, [0.0; 3], None, landing), reach), at);
        // Moved by a script to beside the spot: still judged as it was placed.
        let mut sim = sim_with_a_door(at, [0.0; 3], None, landing);
        sim.world.get(FormId(0x10)).unwrap().pos = [1000.0, 3050.0, 64.0];
        assert_eq!(mark_through_the_door(&sim, reach), [1000.0, 3050.0, 64.0]);
        // No way back: 0x30 leads nowhere.
        let bounds: std::collections::HashMap<_, _> = reach.map(|b| (FormId(0x100), b)).into_iter().collect();
        assert_eq!(door_stand(&sim, Some(&bounds), FormId(0x30)), Some([0.0; 3]));
    }

    /// An ordinary door's mark moves by half its width at most and keeps its height, and a
    /// door without bounds (none, or all zero) is marked at its reference as before.
    #[test]
    fn an_ordinary_doors_mark_barely_moves() {
        let at = [1000.0, 4000.0, 64.0];
        let spot = crate::moved::ref_affine(at, [0.0, 0.0, 1.0], 1.0).transform_point3(Vec3::new(48.0, 80.0, 0.0)).to_array();
        let sim = sim_with_a_door(at, [0.0, 0.0, 1.0], None, spot);
        let hinged = mark_through_the_door(&sim, Some([0, -6, 0, 96, 6, 160]));
        assert!(((hinged[0] - at[0]).hypot(hinged[1] - at[1]) - 48.0).abs() < 0.01, "{hinged:?}");
        assert!((hinged[2] - at[2]).abs() < 0.01);
        assert!(close(mark_through_the_door(&sim, Some([-48, -6, 0, 48, 6, 160])), at));
        assert_eq!(mark_through_the_door(&sim, None), at);
        assert_eq!(mark_through_the_door(&sim, Some([0; 6])), at);
    }

    #[test]
    fn quest_door_cache_preserves_routes_within_serial_and_clears_on_lock_or_presence_change() {
        let mut cache = QuestDoorCache::default();
        let key = (QuestPlace::Interior(FormId(0x10)), QuestPlace::World(FormId(0x20)), false);
        cache.sync_serial((1, 1, 0));
        cache.routes.insert(key, Some(FormId(0x30)));
        cache.sync_serial((1, 1, 0));
        assert_eq!(cache.routes.get(&key), Some(&Some(FormId(0x30))));
        // Lock serial bump clears cached routes.
        cache.sync_serial((2, 1, 0));
        assert!(cache.routes.is_empty());
        cache.routes.insert(key, None);
        // Presence serial bump clears cached routes too.
        cache.sync_serial((2, 2, 0));
        assert!(cache.routes.is_empty());
        // A door destroyed or restored clears them as well.
        cache.routes.insert(key, Some(FormId(0x30)));
        let one: std::collections::HashSet<FormId> = [FormId(0x133881)].into_iter().collect();
        cache.sync_serial((2, 2, destroyed_stamp(&one)));
        assert!(cache.routes.is_empty());
        cache.routes.insert(key, Some(FormId(0x30)));
        cache.sync_serial((2, 2, destroyed_stamp(&one)));
        assert_eq!(cache.routes.len(), 1);
        cache.sync_serial((2, 2, destroyed_stamp(&Default::default())));
        assert!(cache.routes.is_empty());
    }
}
