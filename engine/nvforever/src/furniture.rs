//! Furniture in use (docs/spec-notes/furniture.md): actors and the player get onto
//! chairs, stools, benches and beds, stay there, and get off again.
//!
//! `fnv_actor::furniture` decides everything that does not need the engine: the entry
//! point (a marker of the furniture's model that the base's marker flags enable), the
//! clips (the ones the game's IDLE tree names for the marker, the actor's sex and the
//! phase), and where the actor's root stands in each phase (`UseFrames`). Here the clips
//! are played and the roots moved:
//!
//! - An actor with a [`SitOn`] walks the last steps to the entry point, plays the
//!   getting-on clip, then the loop on the furniture; [`GetUp`] makes it play the
//!   getting-off clip, after which it is back at the entry point with its back to the
//!   furniture and both components are gone. `--npc-sit ACTOR=FURNITURE[:SECONDS]`
//!   sends a travelling NPC (`nav.rs`) to a piece of furniture and sits it down.
//! - The player uses furniture by activating it (`nvf_play::furniture`) and gets up by
//!   pressing a movement control or activating it again. Its third-person body plays the
//!   clips ([`BodyOverride`], read by `player_body.rs`); in first person the view is that
//!   body's eye and the body is not drawn [design]. With Lie Down in Beds on, beds are
//!   used the same way [owner request 2026-10-10]; off (the default), a bed opens the
//!   Sleep menu at once (#7423).
//!
//! While a clip plays, `GetSitting` / `GetSleeping` and the other furniture functions of
//! the script runtime answer for the user (`nvf_play::furniture::set_use`).
//!
//! Getting off plays in a frame placed so that the getting-off clip's first `Bip01`
//! position is where the getting-on clip left the body: the plain exits start where their
//! enter clips stop (furniture.md §4), so for them nothing changes; Doc Mitchell's
//! `SpecialIdle_NVDocChairFrontExit` (sequence `SpecialIdle_DocSitLeftExit`) starts its
//! `Bip01` at (−52.2, 0.1) instead of the seat's (0, 54.3) [observed: the KF], and the
//! body jumped 75 units to the side before walking off (owner's playtest list 5 item 40)
//! [hypothesis: the game plays every exit from where the body sits].
//!
//! A refused actor is told why: [`SitRefused`], which the resident's seat acts on once
//! (`residents.rs`; the rules, `fnv_actor::furniture_retry`). Identical refusals in a row
//! are logged once.
//!
//! Fidgets while on furniture (state 3 of the IDLE tree) are `idles.rs`'s: they play over
//! the loop and fade out when getting off starts (furniture.md §8).
//!
//! Work spots (marker ID 22: bars, stoves, workbenches, terminals) the IDLE tree gives no
//! getting-on clip are got onto by their loop, or, with none, stepped onto: the last steps
//! to the entry point and on at once in the standing pose, no clip at all
//! (`fnv_actor::furniture::get_on_by`, furniture.md §7, #5550). Scripts read GetSitting 4
//! there (`fnv_game`'s `shown_state`).
//!
//! Not done: checking the entry point against the navmesh, and sandboxing actors choosing furniture themselves (residents
//! use the furniture their package names, a bed for Sleep and a seat for Eat packages:
//! `residents.rs`).

use crate::actors::ActorWorld;
use crate::limbs::ActorRig;
use crate::locomotion::Locomotion;
use crate::nav::NavState;
use crate::world::WorldData;
use bevy::prelude::*;
use fnv_actor::furniture::{self as furn, state, BodyAt, ClipEnds, EntryPoint, Frame, Furniture, GetOn, Marker, Phase, Use, UseEvent, UseFrames, UseIdles, User};
use fnv_actor::furniture_facts::{missing_body_nodes, AssetFacts};
use fnv_actor::furniture_retry::{worth_logging, Refusal};
use fnv_actor::idle::Idles;
use fnv_actor::locomotion::yaw_of;
use fnv_game::Game;
use fnv_sim::FormId;
use nvf_assets::actor::{bind_clip, ActorCtx, ActorParts};
use nvf_assets::anim_play::{BoundClip, Clip};
use nvf_assets::data::GameData;
use nvf_assets::model::ModelCtx;
use nvf_play::furniture::{PlayerSeat, UseFurniture};
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use nvf_play::RefVisual;
use std::collections::HashMap;
use std::sync::Arc;

/// Speed of the last steps to the entry point, game units per second (the travellers'
/// walking speed, `nav::WALK_SPEED`).
const APPROACH_SPEED: f32 = crate::nav::WALK_SPEED;
/// The longest way an actor is moved to an entry point without a path, game units
/// [design: an actor sent to furniture arrives next to it].
const APPROACH_MAX: f32 = 400.0;
/// Shorter last steps than this are a shuffle in place: the actor keeps its heading
/// instead of turning to face the way and back [design].
const STEP_MIN: f32 = 16.0;

/// Whether an actor `d` units from its entry point is put on the furniture at once
/// rather than stepping there and playing the getting-on clip: on a cross (marker ID 10,
/// `fnv_ai::furniture::CRUCIFIX_MARKER`) standing within a shuffle ([`STEP_MIN`]) of it.
/// A crucified actor's package holds it at its cross from the start (Anders 0x001413C3
/// is placed 8 units from his), and a sidestep there played the walk clips (with a
/// crippled leg, the limping ones) and then the climb onto the cross in sight of the
/// player [observed: issue #2471's log, smoke anders-cross-head-limit]. Found on it
/// instead [design; whether the original shows the climb is observer check 174].
/// One walked to a cross from further away still climbs on.
pub fn found_on_cross(marker_id: u8, d: f32) -> bool {
    marker_id == fnv_ai::furniture::CRUCIFIX_MARKER && d < STEP_MIN
}

/// An actor is to use this furniture reference (put on the actor's root entity).
#[derive(Component, Debug, Clone, Copy)]
pub struct SitOn {
    pub furniture: u32,
    /// Get up by itself after this many seconds on it.
    pub stay: Option<f32>,
    /// Already on it: no walk to the entry point and no getting-on clip. For an actor
    /// that was on this furniture when its cell was left and is drawn again
    /// (`residents.rs`) [design: coming back finds it as it was].
    pub at_once: bool,
}

/// The actor is to get off the furniture it is on.
#[derive(Component, Debug, Clone, Copy)]
pub struct GetUp;

/// The last [`SitOn`] was refused. On the actor's root until a use starts or its owner
/// wants something else, so that the same refusal again is not logged again.
#[derive(Component, Debug, Clone, Copy)]
pub struct SitRefused {
    pub furniture: u32,
    pub refusal: Refusal,
    /// Not acted on yet: its owner clears this, so each refusal is acted on once.
    pub unread: bool,
}

/// Why a use cannot begin: the kind, which decides what happens next, and the words for
/// the log and the player's message.
#[derive(Debug, Clone)]
struct PlanError {
    refusal: Refusal,
    detail: String,
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

fn refused(refusal: Refusal, detail: impl Into<String>) -> PlanError {
    PlanError { refusal, detail: detail.into() }
}

/// Who uses the furniture, as the IDLE conditions need it.
#[derive(Debug, Clone, Copy)]
struct Who {
    reference: u32,
    base: u32,
    female: bool,
}

/// What a use needs, decided once.
struct Plan {
    furniture: u32,
    base: u32,
    entry: EntryPoint,
    /// The clip that gets the actor on; `None` for a work spot stepped onto
    /// (`furn::GetOn::Step`): no clip, the standing pose.
    get_on: Option<Arc<Clip>>,
    /// Its VFS path.
    get_on_path: Option<String>,
    /// The loop on the furniture, when the IDLE tree names one, and its VFS path.
    stay: Option<Arc<Clip>>,
    stay_path: Option<String>,
    /// The IDLE records the getting-on clip and the loop come from: an animated object
    /// (ANIO) of one is held while it plays (`anim_objects.rs`, #8303).
    idles: PlanIdles,
    frames: UseFrames,
    /// How far the getting-on clip moves the root (`Bip01`), in the actor's space.
    travel: Vec3,
    /// The body's turn in a standing actor (the getting-on clip's first).
    standing_yaw: f32,
}

impl Plan {
    /// The getting-on clip's name for the log.
    fn get_on_name(&self) -> &str {
        self.get_on.as_ref().map_or("none (steps on)", |c| c.name.as_str())
    }

    /// Where the getting-on clip starts and stops the body: at the entry point, standing,
    /// for a work spot stepped onto.
    fn get_on_ends(&self) -> ClipEnds {
        self.get_on.as_deref().map(clip_ends).unwrap_or_default()
    }

    fn seated_frame(&self) -> Frame {
        if self.stay.is_some() {
            self.frames.on
        } else {
            Frame { pos: self.frames.clip.point(self.travel.to_array()), heading: self.frames.clip.heading }
        }
    }
}

/// The IDLE records of a plan's getting-on clip and loop (`None`: no clip, or a test's).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct PlanIdles {
    get_on: Option<u32>,
    stay: Option<u32>,
}

/// `--npc-sit`: a traveller to sit down when it arrives.
struct Order {
    /// Index of its trip in `NavState::travellers`.
    traveller: usize,
    furniture: u32,
    stay: Option<f32>,
    asked: bool,
}

/// Counts for the run summary.
#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub sat: u32,
    pub stood: u32,
    /// Refusals logged; `repeated` were the same as the one before and were not.
    pub failed: u32,
    pub repeated: u32,
    pub player_sat: u32,
    pub player_stood: u32,
}

/// The furniture records and who is on what.
#[derive(Resource)]
pub struct Furnishings {
    bases: HashMap<u32, Furniture>,
    tree: UseIdles,
    /// Markers by model path.
    markers: HashMap<String, Arc<Vec<Marker>>>,
    orders: Vec<Order>,
    /// Per furniture reference: the marker index and the reference of each user.
    users: HashMap<u32, Vec<(usize, u32)>>,
    pub stats: Stats,
    startup: Vec<String>,
}

impl Furnishings {
    /// The references of the actors on a piece of furniture now (getting on, on it or
    /// getting off).
    pub fn users_now(&self) -> impl Iterator<Item = u32> + '_ {
        self.users.values().flatten().map(|&(_, user)| user)
    }
}

/// Why a clip does not fit the actor's skeleton (`missing_body_nodes`), if it does not.
fn misfit(rig: &ActorRig, path: &str, clip: &Clip) -> Option<String> {
    let tracks = clip.tracks.iter().map(|(n, _)| n.as_str());
    let missing = missing_body_nodes(&rig.skeleton, path, tracks, |n| rig.skel.by_name.contains_key(n));
    missing.first().map(|first| format!("clip {path} does not fit skeleton {}: {} body tracks have no node, first {first}", rig.skeleton, missing.len()))
}

fn clip_body(clip: &Clip, t: f32) -> BodyAt {
    let track = |n: &str| clip.tracks.iter().find(|(name, _)| name == n).map(|(_, t)| t);
    let yaw = |n: &str| track(n).and_then(|tt| tt.rotation_at(t)).map_or(0.0, yaw_of);
    BodyAt { bip01: track("Bip01").and_then(|tt| tt.translation.sample(t)).unwrap_or([0.0; 3]), yaw: yaw("Bip01") + yaw("Bip01 NonAccum") }
}

/// The frame a getting-off clip `off` plays in so that its first `Bip01` position is
/// where the getting-on clip `on`, played in `clip`, left it.
fn exit_frame(clip: Frame, on: &ClipEnds, off: &ClipEnds) -> Frame {
    let (e, s) = (on.stop.bip01, off.start.bip01);
    let seat = Frame { pos: clip.point([e[0], e[1], 0.0]), heading: clip.heading };
    Frame { pos: seat.point([-s[0], -s[1], 0.0]), heading: clip.heading }
}

fn clip_ends(clip: &Clip) -> ClipEnds {
    ClipEnds { start: clip_body(clip, clip.start), stop: clip_body(clip, clip.stop) }
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok()
}

impl Furnishings {
    /// Read the furniture records and the furniture part of the IDLE tree, and turn the
    /// `--npc-sit ACTOR=FURNITURE[:SECONDS]` requests into trips for `NavState` (returned;
    /// they follow the `first_trip` trips already asked for). Each trip ends at the entry
    /// point nearest the actor's placed position, not at the furniture's origin: walked to
    /// the origin, the actor stood in the chair and was then slid backwards out of it to
    /// the entry point (owner 2026-10-16: Easy Pete "moonwalks" before sitting).
    pub fn build(world: &WorldData, data: &GameData, sit: &[String], first_trip: usize) -> Result<(Furnishings, Vec<String>), String> {
        let t0 = std::time::Instant::now();
        let mut issues = fnv_sim::extract::Issues::default();
        let bases: HashMap<u32, Furniture> = furn::furniture(world.lo, world.schema, &mut issues).into_iter().map(|f| (f.id.0, f)).collect();
        let tree = UseIdles::build(&Idles::build(world.lo, world.schema), world.lo);
        let startup =
            vec![format!("furniture: {} bases, {} idles for using them, read in {:.2}s", bases.len(), tree.len(), t0.elapsed().as_secs_f64())];
        let mut f = Furnishings { bases, tree, markers: HashMap::new(), orders: Vec::new(), users: HashMap::new(), stats: Stats::default(), startup };
        let mut trips = Vec::new();
        let refs = (!sit.is_empty()).then(|| fnv_sim::RefTable::from_index(world.lo, world.schema, world.index));
        for spec in sit {
            let bad = || format!("--npc-sit {spec}: expected ACTOR=FURNITURE[:SECONDS], the furniture as a reference FormID");
            let (who, rest) = spec.split_once('=').ok_or_else(bad)?;
            let (target, stay) = match rest.split_once(':') {
                Some((t, s)) => (t, Some(s.trim().parse::<f32>().map_err(|_| bad())?)),
                None => (rest, None),
            };
            let furniture = hex(target).ok_or_else(bad)?;
            let placed = world.index.placement(world.lo, world.schema, furniture).ok_or_else(|| format!("--npc-sit {spec}: no placed reference {furniture:08X}"))?;
            let base = placed.base.filter(|b| f.bases.contains_key(b)).ok_or_else(|| format!("--npc-sit {spec}: {furniture:08X} is not furniture"))?;
            let record = f.bases[&base].clone();
            // Where the actor starts, to pick the entry point it will come up to.
            let from = refs.as_ref().and_then(|refs| {
                let who = who.trim();
                let id = refs.by_edid(who).or_else(|| who.trim_start_matches("0x").parse::<FormId>().ok())?;
                refs.get(id).map(|r| r.pos)
            });
            let markers = record.model.as_deref().map(|m| f.markers(data, m)).unwrap_or_default();
            let points = furn::entry_points(&markers, placed.position, placed.rotation[2], placed.scale);
            let entry = from.and_then(|from| furn::nearest_entry(&points, from, |p| record.marker_enabled(p.index)));
            let to = match entry {
                Some(e) => format!("{},{},{}@{furniture:08X}", e.pos[0], e.pos[1], e.pos[2]),
                None => format!("{furniture:08X}"),
            };
            f.startup.push(format!(
                "furniture: {} is to use {furniture:08X} ({}){}",
                who.trim(),
                record.edid.as_deref().unwrap_or("?"),
                entry.map_or(String::new(), |e| format!(", walking to marker {} (ID {})", e.index, e.marker_id))
            ));
            f.orders.push(Order { traveller: first_trip + trips.len(), furniture, stay, asked: false });
            trips.push(format!("{}={to}", who.trim()));
        }
        Ok((f, trips))
    }

    fn markers(&mut self, data: &GameData, model: &str) -> Arc<Vec<Marker>> {
        if let Some(m) = self.markers.get(model) {
            return m.clone();
        }
        let read = || {
            let bytes = data.read(model)?;
            let file = fnv_nif::file::NifFile::parse(&bytes, Some(&data.schema)).ok()?;
            let dec = fnv_nif::scene::Decoded::new(&file, &bytes, &data.schema);
            Some(furn::markers(&file, &dec))
        };
        // A panic reading a broken file counts as no markers (logged once: cached).
        let m = nvf_assets::guard::guarded(|| Ok(read().unwrap_or_default())).unwrap_or_else(|e| {
            bevy::log::warn!("{model}: furniture markers not read: {e}");
            Vec::new()
        });
        let m = Arc::new(m);
        self.markers.insert(model.to_string(), m.clone());
        m
    }

    /// What the assets say about who can use which furniture, for the AI's choices
    /// (`fnv_ai::furniture`). Reads every furniture model once.
    pub fn asset_facts(&mut self, data: &GameData) -> AssetFacts {
        let t0 = std::time::Instant::now();
        let paths = data.vfs.paths(|p| p.ends_with(".nif"));
        let facts = AssetFacts::build(paths.iter().map(String::as_str), &self.tree, self.bases.values(), |p| data.read(p), &data.schema);
        let (bases, read, folders) = facts.summary();
        self.startup.push(format!("furniture: eligibility facts: {bases} bases, markers read of {read}, tree clips in {folders} skeleton folders, in {:.2}s", t0.elapsed().as_secs_f64()));
        facts
    }

    fn user(plan_entry: &EntryPoint, furniture: u32, base: u32, who: Who, state: u8) -> User {
        User {
            state,
            marker_id: plan_entry.marker_id,
            furniture_ref: FormId(furniture),
            furniture_base: FormId(base),
            actor_base: FormId(who.base),
            // The third-person body plays the clips for the player too (module notes).
            first_person: false,
            female: who.female,
            child: false,
            alerted: false,
            attacked: false,
            random_percent: 99,
        }
    }

    /// Decide how `who`, standing at `from` (game space), uses `furniture`. `game`
    /// answers the idle conditions that are about the game's state ([`game_value`]).
    #[allow(clippy::too_many_arguments)]
    fn plan(&mut self, world: &WorldData, sim: Option<&nvf_play::sim::SimState>, ctx: &mut ActorCtx, furniture: u32, from: [f32; 3], who: Who, game: furn::World) -> Result<Plan, PlanError> {
        let missing = |what: &str| refused(Refusal::MissingContent, what);
        let placed = placed_at(world, sim, furniture).ok_or_else(|| missing("no such reference"))?;
        let base = placed.base.ok_or_else(|| missing("no base"))?;
        let record = self.bases.get(&base).ok_or_else(|| missing("not furniture"))?.clone();
        let model = record.model.clone().ok_or_else(|| missing("the furniture has no model"))?;
        let markers = self.markers(&ctx.models.data, &model);
        if markers.is_empty() {
            return Err(missing(&format!("{model} has no furniture markers")));
        }
        let points = furn::entry_points(&markers, placed.position, placed.rotation[2], placed.scale);
        // One user per reference, except where every marker is a seat of its own
        // (benches, stools around a table), or a bed's, where each sleeper needs a
        // sleeping place of its own: a queen bed's two halves, not a twin bed's two
        // sides (#9016) [design, furniture.md §5].
        let ids: Vec<u8> = points.iter().map(|p| p.marker_id).collect();
        // Its own earlier use does not count (an actor drawn again).
        let taken: Vec<usize> = self.users.get(&furniture).into_iter().flatten().filter(|(_, u)| *u != who.reference).map(|(i, _)| *i).collect();
        if !furn::one_per_marker(&ids) && !taken.is_empty() {
            return Err(refused(Refusal::Busy, "in use"));
        }
        let is_taken = |p: &EntryPoint| furn::place_taken(&points, &taken, p);
        let entry = furn::nearest_entry(&points, from, |p| record.marker_enabled(p.index) && !is_taken(p)).ok_or_else(|| {
            // Someone may yet leave an enabled entry point; none enabled stays so.
            if points.iter().any(|p| record.marker_enabled(p.index) && is_taken(p)) {
                refused(Refusal::Busy, "no free entry point")
            } else {
                refused(Refusal::NoEnabledEntry, "no enabled entry point")
            }
        })?;
        let pick = |tree: &UseIdles, s: u8| tree.pick_in(&Self::user(&entry, furniture, base, who, s), game);
        let stay_pick = pick(&self.tree, state::LOOP);
        // A work spot with no getting-on clip: its loop gets it on, or it steps on (#5550).
        let by = furn::get_on_by(entry.marker_id, pick(&self.tree, state::GETTING_ON), stay_pick.as_ref())
            .ok_or_else(|| refused(Refusal::NoClip, format!("no clip for getting onto marker {}", entry.marker_id)))?;
        let get_on_idle = match &by {
            GetOn::Clip(on) => Some(on.idle.0),
            GetOn::Step => None,
        };
        let (get_on, get_on_path) = match by {
            GetOn::Clip(on) => (Some(ctx.clip(&on.clip).ok_or_else(|| missing(&format!("{} does not load", on.clip)))?), Some(on.clip)),
            GetOn::Step => (None, None),
        };
        let stay_idle = stay_pick.as_ref().map(|p| p.idle.0);
        let (stay, stay_path) = stay_pick.and_then(|p| Some((ctx.clip(&p.clip)?, p.clip))).unzip();
        let idles = PlanIdles { get_on: get_on_idle, stay: stay.as_ref().and(stay_idle) };
        let ends = get_on.as_deref().map(clip_ends).unwrap_or_default();
        let standing_yaw = ends.start.yaw;
        let loop_yaw = stay.as_ref().map_or(standing_yaw, |c| clip_body(c, c.start).yaw);
        let frames = UseFrames::new(&entry, &ends, loop_yaw);
        let travel = Vec3::from_array(ends.stop.bip01) - Vec3::from_array(ends.start.bip01);
        Ok(Plan { furniture, base, entry, get_on, get_on_path, stay, stay_path, idles, frames, travel: Vec3::new(travel.x, travel.y, 0.0), standing_yaw })
    }

    /// With Lie Down in Beds off, what activating `furniture` does for `who`: `None` when
    /// it is no bed by its base's marker flags (bit 31, "sleep": furniture.md §1), so the
    /// plan decides; else `free_bed`'s answer.
    fn sleep_menu_bed(&self, world: &WorldData, sim: Option<&nvf_play::sim::SimState>, furniture: u32, who: u32) -> Option<Result<(), PlanError>> {
        let base = placed_at(world, sim, furniture)?.base?;
        self.bases.get(&base).is_some_and(Furniture::sleep).then(|| self.free_bed(furniture, who))
    }

    /// A bed nobody but `who` is in: the Sleep menu opens. Anyone else in any of its
    /// sleeping places refuses it as in use, a queen bed's free half too: the plan would
    /// let `who` lie down there, which only Lie Down in Beds does (#7423, #9016) [design].
    fn free_bed(&self, furniture: u32, who: u32) -> Result<(), PlanError> {
        if self.users.get(&furniture).is_none_or(|us| us.iter().all(|(_, u)| *u == who)) {
            Ok(())
        } else {
            Err(refused(Refusal::Busy, "in use"))
        }
    }

    /// The clip that gets `who` off again, and its VFS path.
    fn get_off(&self, ctx: &mut ActorCtx, plan: &Plan, who: Who, game: furn::World) -> Option<(String, Arc<Clip>)> {
        let pick = self.tree.pick_in(&Self::user(&plan.entry, plan.furniture, plan.base, who, state::GETTING_OFF), game)?;
        let clip = ctx.clip(&pick.clip)?;
        Some((pick.clip, clip))
    }

    fn take(&mut self, plan: &Plan, user: u32) {
        self.release(plan.furniture, user);
        self.users.entry(plan.furniture).or_default().push((plan.entry.index, user));
    }

    /// Uses whose actor is gone: its visual was taken away while on the furniture (its
    /// cell was left) or the use ended without getting off. `live` are the actors on
    /// furniture now. Returns (furniture, user) of each use let go of.
    fn forget_gone(&mut self, live: &std::collections::HashSet<u32>) -> Vec<(u32, u32)> {
        let player = FormId::PLAYER_REF.0;
        let gone: Vec<(u32, u32)> =
            self.users.iter().flat_map(|(f, us)| us.iter().map(move |(_, u)| (*f, *u))).filter(|(_, u)| *u != player && !live.contains(u)).collect();
        for (f, u) in &gone {
            self.release(*f, *u);
        }
        gone
    }

    fn release(&mut self, furniture: u32, user: u32) {
        if let Some(u) = self.users.get_mut(&furniture) {
            u.retain(|(_, who)| *who != user);
            if u.is_empty() {
                self.users.remove(&furniture);
            }
        }
    }
}

/// Where `furniture` stands: its placement in the plugins, else, for a reference the game
/// made at run time (the arm-wrestling table's chairs, `nvf_play::armwrestle`), the
/// simulation's own pose and base [design: created furniture is used as placed].
fn placed_at(world: &WorldData, sim: Option<&nvf_play::sim::SimState>, furniture: u32) -> Option<fnv_world::placed::Placement> {
    if let Some(p) = world.index.placement(world.lo, world.schema, furniture) {
        return Some(p);
    }
    let s = sim?.world.peek(FormId(furniture))?;
    Some(fnv_world::placed::Placement {
        form_id: furniture,
        sig: *b"REFR",
        flags: 0,
        base: Some(s.base.0),
        position: s.pos,
        rotation: s.rot,
        scale: s.scale.unwrap_or(1.0),
        enable_parent: None,
        open_by_default: false,
        teleport: false,
        emittance: None,
        imposter: false,
        primitive: false,
    })
}

pub fn log_startup(mut f: ResMut<Furnishings>) {
    for line in std::mem::take(&mut f.startup) {
        info!("{line}");
    }
}

fn rotation(heading: f32) -> Quat {
    Quat::from_rotation_z(-heading)
}

/// Bevy space (the world root's rotation, `nav.rs`) back to game space.
fn to_game(p: Vec3) -> Vec3 {
    Vec3::new(p.x, -p.z, p.y)
}

/// Where an actor at `local` under `parent` (the place's root) stands in game space now.
///
/// Not read from the actor's own `GlobalTransform`: that is last frame's until transforms
/// are propagated, after this module has run. An actor put somewhere else in the frame it
/// is told to sit (a co-op guest's, put where the host has it as it is first heard; one put
/// at its package's place on arrival) then had last frame's place taken with this frame's
/// transform, and the difference was kept as its parent's place: it was drawn as far off
/// its seat as it had just been moved, while the game had it on the seat (#9599).
fn game_place(parent: Option<&GlobalTransform>, local: Vec3) -> Vec3 {
    to_game(parent.map_or(local, |p| p.transform_point(local)))
}

/// The compass heading a root transform faces.
fn heading_of(t: &Transform) -> f32 {
    let f = t.rotation * Vec3::Y;
    f.x.atan2(f.y)
}

/// The shorter way round from heading `a` to `b`, at share `k`.
fn lerp_heading(a: f32, b: f32, k: f32) -> f32 {
    let d = (b - a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    a + d * k
}

/// What the game being played answers for an idle condition that is not about the
/// furniture as the picker sees it: a quest's stage (`GetStage`), and of `actor` itself
/// whether it is in a faction (`GetInFaction`, Honest Hearts' cross-legged sit) and what
/// it is doing (`GetCurrentAIProcedure`, The Pitt's work-spot loop) (#5844). The actor's
/// two are the game's own condition functions, evaluated as any condition list is
/// ([`Game::eval_conditions`]), so the furniture reads what dialogue and packages read.
/// `None` without a game, or for any other function: the idle is then not chosen.
fn game_value(script: &mut Option<ResMut<ScriptState>>, actor: u32, function: u16, param: Option<FormId>) -> Option<f32> {
    use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
    use fnv_script::vm::{ArgValue, Value};
    match function {
        furn::func::GET_STAGE => {
            let game = &script.as_deref()?.rt.as_ref()?.game;
            Some(game.quests.get(&param?).map_or(0, |q| q.stage()) as f32)
        }
        furn::func::GET_IN_FACTION | furn::func::GET_CURRENT_AI_PROCEDURE => {
            let game = &mut script.as_deref_mut()?.rt.as_mut()?.game;
            let params = param.map(|p| ArgValue::Value(Value::Ref(p.0))).into_iter().collect();
            let c = Condition { cmp: Cmp::Eq, or: false, run_on: RunOn::Subject, function, params, rhs: Operand::Value(0.0) };
            game.eval_conditions(&[c], Some(FormId(actor)), None, "furniture idle").first().map(|r| r.value as f32)
        }
        _ => None,
    }
}

/// [`game_value`] for `actor` as the picker's `furn::World`, which is a `Fn`: the game is
/// borrowed through a cell, as reading an actor's state can update it.
struct GameAnswers<'a, 'w> {
    script: std::cell::RefCell<&'a mut Option<ResMut<'w, ScriptState>>>,
    actor: u32,
}

impl<'a, 'w> GameAnswers<'a, 'w> {
    fn new(script: &'a mut Option<ResMut<'w, ScriptState>>, actor: u32) -> Self {
        GameAnswers { script: std::cell::RefCell::new(script), actor }
    }

    fn value(&self, function: u16, param: Option<FormId>) -> Option<f32> {
        game_value(&mut self.script.borrow_mut(), self.actor, function, param)
    }
}

fn tell_scripts(script: &mut Option<ResMut<ScriptState>>, user: u32, using: Option<(&Plan, u8)>) {
    if let Some(s) = script.as_deref_mut() {
        nvf_play::furniture::set_use(s, user, using.map(|(p, state)| (p.furniture, p.entry.marker_id, state)));
    }
}

// ---- actors -----------------------------------------------------------------------

/// The last steps from where an actor stopped to the entry point, as a person takes them:
/// it turns to face the way on the spot, walks there forwards, and turns on the spot to
/// the entry heading [design; the owner's playtest 2026-10-16: slid there in one
/// straight move while turning, Easy Pete walked backwards out of his chair with the
/// walk clip going forwards].
struct Approach {
    from: Frame,
    to: Frame,
    /// The heading it walks with.
    way: f32,
    /// Seconds turning to `way`, walking, turning to the entry heading.
    turn_in: f32,
    walk: f32,
    turn_out: f32,
    t: f32,
}

/// Where an approaching actor is, and its root's velocity (in its own space, X right,
/// Y forward; game units per second) and turn rate (radians per second, positive left).
struct Step {
    at: Frame,
    velocity: [f32; 2],
    turn: f32,
}

impl Approach {
    fn new(from: Frame, to: Frame) -> Approach {
        let d = [to.pos[0] - from.pos[0], to.pos[1] - from.pos[1]];
        let len = d[0].hypot(d[1]);
        let way = if len >= STEP_MIN { d[0].atan2(d[1]).rem_euclid(std::f32::consts::TAU) } else { from.heading };
        let turn = |a: f32, b: f32| fnv_nav::follow::heading_delta(a, b).abs() / fnv_nav::follow::SPOT_TURN_RATE;
        Approach { from, to, way, turn_in: turn(from.heading, way), walk: len / APPROACH_SPEED, turn_out: turn(way, to.heading), t: 0.0 }
    }

    fn len(&self) -> f32 {
        self.turn_in + self.walk + self.turn_out
    }

    /// The step `t` seconds in.
    fn at(&self, t: f32) -> Step {
        let turning = |a: f32, b: f32, k: f32| {
            let turn = -fnv_nav::follow::heading_delta(a, b).signum() * fnv_nav::follow::SPOT_TURN_RATE;
            (lerp_heading(a, b, k.clamp(0.0, 1.0)), if k < 1.0 { turn } else { 0.0 })
        };
        let pos = |k: f32| Vec3::from_array(self.from.pos).lerp(Vec3::from_array(self.to.pos), k.clamp(0.0, 1.0)).to_array();
        if t < self.turn_in {
            let (heading, turn) = turning(self.from.heading, self.way, t / self.turn_in);
            return Step { at: Frame { pos: self.from.pos, heading }, velocity: [0.0; 2], turn };
        }
        let t = t - self.turn_in;
        if t < self.walk {
            // The way in its own space: forwards, or (a shuffle) whichever way it steps.
            let d = Vec3::from_array(self.to.pos) - Vec3::from_array(self.from.pos);
            let v = Vec2::new(d.x, d.y) / self.walk;
            let (sn, cs) = self.way.sin_cos();
            let velocity = [v.x * cs - v.y * sn, v.x * sn + v.y * cs];
            return Step { at: Frame { pos: pos(t / self.walk), heading: self.way }, velocity, turn: 0.0 };
        }
        let k = if self.turn_out > 0.0 { (t - self.walk) / self.turn_out } else { 1.0 };
        let (heading, turn) = turning(self.way, self.to.heading, k);
        Step { at: Frame { pos: self.to.pos, heading }, velocity: [0.0; 2], turn }
    }
}

impl OnFurniture {
    /// The furniture reference used.
    pub fn furniture(&self) -> u32 {
        self.plan.furniture
    }

    /// On it (getting on, staying or getting off), not walking up to it.
    pub fn seated(&self) -> bool {
        matches!(self.stage, Stage::Using(_))
    }

    /// On it, neither getting on nor getting off.
    pub fn on(&self) -> bool {
        matches!(&self.stage, Stage::Using(u) if u.state() == state::ON)
    }

    /// Getting off it (its getting-off clip playing).
    pub fn getting_off(&self) -> bool {
        matches!(&self.stage, Stage::Using(u) if u.state() == state::GETTING_OFF)
    }

    /// Getting off it, or asked to while still getting on.
    pub fn leaving(&self) -> bool {
        matches!(&self.stage, Stage::Using(u) if u.phase == Phase::GettingOff || u.leave_wanted)
    }
}

enum Stage {
    /// The last steps to the entry point: turn to face the way, walk there, turn to the
    /// entry heading (`Approach::at`).
    Approach(Approach),
    Using(Use),
}

/// An actor walking up to, on, or getting off furniture.
#[derive(Component)]
pub struct OnFurniture {
    plan: Plan,
    who: Who,
    stage: Stage,
    /// What the skeleton plays now and where in it (0–1); read by `locomotion::drive`.
    /// `None` while the actor still walks, and on a work spot it stepped onto (its
    /// standing pose, #5550).
    pub pose: Option<(Arc<BoundClip>, f32)>,
    /// `None`: a work spot stepped onto ([`Plan::get_on`]).
    get_on: Option<Arc<BoundClip>>,
    stay: Option<Arc<BoundClip>>,
    get_off: Option<(Arc<BoundClip>, ClipEnds)>,
    /// The frame the getting-off clip plays in: placed so that its first `Bip01`
    /// position is where the getting-on clip left the body (module notes).
    exit_frame: Option<Frame>,
    /// The actor's parent's place in game space (its own transform is relative to it).
    origin: Vec3,
    stay_left: Option<f32>,
    /// Where the getting-on clip and the stay loop start (`fnv_actor::furniture::loop_start`).
    start: furn::LoopStart,
}

/// Drawn actors not yet told to sit.
type Unseated = (With<ActorRig>, Without<SitOn>);

/// `--npc-sit`: once a traveller has arrived and is drawn, it is told to sit.
pub fn seat_orders(mut commands: Commands, mut f: ResMut<Furnishings>, nav: Option<Res<NavState>>, actors: Query<(Entity, &RefVisual), Unseated>) {
    let Some(nav) = nav else { return };
    for o in f.orders.iter_mut().filter(|o| !o.asked) {
        let Some(tr) = nav.travellers.get(o.traveller) else { continue };
        if tr.failed.is_some() {
            o.asked = true;
            warn!("furniture: {} did not get to {:08X}", tr.label, o.furniture);
            continue;
        }
        if tr.arrived.is_none() {
            continue;
        }
        if let Some((e, _)) = actors.iter().find(|(_, v)| v.0 == tr.reference) {
            commands.entity(e).insert(SitOn { furniture: o.furniture, stay: o.stay, at_once: false });
            o.asked = true;
        }
    }
}

/// The actor is off its furniture at once, without the getting-off clip: a script moved it
/// (MoveTo, #9249), or game time passed in the Wait menu and its package has it elsewhere
/// (`residents.rs`), which is where its owner puts it.
#[derive(Component)]
pub struct LeaveNow;

/// What [`drive_actors`] reads and writes of an actor about to begin a use.
type Starting = (Entity, &'static ActorRig, &'static mut Transform, Option<&'static ChildOf>, &'static SitOn, Option<&'static SitRefused>);

/// What [`drive_actors`] reads and writes of an actor on furniture.
type Seated = (Entity, &'static ActorRig, &'static mut Transform, &'static mut OnFurniture, Option<&'static mut Locomotion>, Has<GetUp>, Has<LeaveNow>);

/// An actor shown dead, or knocked out until it has got up (`deaths.rs`,
/// `knockouts.rs`): off its furniture at once, without the getting-off clip, and no use
/// begins for it (#7043). The engine's side of `Game::lets_go_of_furniture`: an actor
/// only SetUnconscious holds gets none of these, so a scheduled sleeper stays in bed
/// (docs/spec-notes/unconscious.md §5.1-§5.2) [hypothesis, from those scripts].
pub(crate) type Fallen = Or<(With<crate::locomotion::Dying>, With<crate::ragdoll::Corpse>, With<crate::knockouts::KnockedOut>)>;

/// Whether the furniture pose needs publishing in the active simulation world.
fn actor_place_changed(game: &Game<'_>, world: &fnv_sim::World<'_>, actor: FormId, frame: Frame) -> bool {
    // A guest's poses come from the host. Leave any pending scripted move for the AI.
    if game.coop_guest || game.teleported.contains(&actor) {
        return false;
    }
    let differs = |pos, heading| pos != frame.pos || heading != frame.heading;
    match world.peek(actor) {
        Some(s) => differs(s.pos, s.rot[2]),
        None => world.placed.get(actor).is_some_and(|p| differs(p.pos, p.rot[2])),
    }
}

fn set_actor_place(game: &mut Game<'_>, actor: FormId, frame: Frame) {
    let _ = game.set_actor_place(actor, game.cell_of(actor), frame.pos, frame.heading);
}

/// Start, advance and end the actors' uses; place their roots.
#[allow(clippy::too_many_arguments)]
pub fn drive_actors(
    mut commands: Commands,
    time: Res<Time>,
    mut f: ResMut<Furnishings>,
    world: Res<WorldData>,
    actor_world: Option<Res<ActorWorld>>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    mut starting: Query<Starting, Without<OnFurniture>>,
    mut using: Query<Seated>,
    mut script: Option<ResMut<ScriptState>>,
    mut nav: Option<ResMut<NavState>>,
    (mut sim, mut residents): (Option<ResMut<SimState>>, Option<ResMut<crate::residents::Residents>>),
    (fallen, parents): (Query<(), Fallen>, Query<&GlobalTransform>),
) {
    let dt = time.delta_secs().min(0.1);
    let place_actor = |script: &mut Option<ResMut<ScriptState>>, sim: &mut Option<ResMut<SimState>>, residents: &mut Option<ResMut<crate::residents::Residents>>, reference, t: &mut Mut<Transform>, origin: Vec3, frame: Frame| {
        let translation = Vec3::from_array(frame.pos) - origin;
        let rotation = rotation(frame.heading);
        if t.translation != translation || t.rotation != rotation {
            t.translation = translation;
            t.rotation = rotation;
        }
        let actor = FormId(reference);
        if let Some(residents) = residents.as_mut().filter(|r| r.own_game_ref().is_some()) {
            if residents.own_game_ref().is_some_and(|game| actor_place_changed(game, &game.world, actor, frame)) {
                set_actor_place(residents.own_game().expect("resident game"), actor, frame);
            }
        } else if let (Some(script), Some(sim)) = (script.as_mut(), sim.as_mut()) {
            if script.rt.as_ref().is_some_and(|rt| actor_place_changed(&rt.game, &sim.world, actor, frame)) {
                let rt = script.rt.as_mut().expect("script runtime");
                nvf_play::script::with_world(rt, sim, |rt| set_actor_place(&mut rt.game, actor, frame));
            }
        }
    };
    // Actors no longer drawn leave their furniture free: drawn again, they are put back
    // on it (`SitOn::at_once`) or go elsewhere [fix of the owner's playtest 2026-10-11:
    // the stool stayed "in use" by its own sitter, who then stood in it].
    let live: std::collections::HashSet<u32> = using.iter().map(|(_, _, _, on, ..)| on.who.reference).collect();
    for (furniture, user) in f.forget_gone(&live) {
        info!("furniture: {user:08X} is off {furniture:08X} unseen (no longer drawn)");
        tell_scripts(&mut script, user, None);
    }
    let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
    for (e, rig, mut t, child_of, sit, before) in &mut starting {
        // Dead or knocked out: no use begins, and the order goes, so that one given before
        // it fell does not seat it once it is up again (#7043).
        if fallen.contains(e) {
            commands.entity(e).remove::<(SitOn, GetUp)>();
            continue;
        }
        let at = game_place(child_of.and_then(|c| parents.get(c.parent()).ok()), t.translation);
        let female = actor_world.as_deref().and_then(|w| w.actors.npcs.get(&FormId(rig.base))).is_some_and(|n| n.female);
        let who = Who { reference: rig.reference, base: rig.base, female };
        let game = GameAnswers::new(&mut script, who.reference);
        let plan = f.plan(&world, sim.as_deref(), &mut ctx, sit.furniture, at.to_array(), who, &|func, p| game.value(func, p)).and_then(|p| {
            // A clip that does not fit is refused here rather than posed wrongly, before
            // the furniture is taken: anything that gets past the AI's choice
            // (`fnv_ai::furniture`), and `--npc-sit`.
            let stay = p.stay.as_deref().zip(p.stay_path.as_deref());
            let get_on = p.get_on.as_deref().zip(p.get_on_path.as_deref());
            if let Some(why) = get_on.and_then(|(c, path)| misfit(rig, path, c)).or_else(|| stay.and_then(|(c, path)| misfit(rig, path, c))) {
                return Err(refused(Refusal::IncompatibleClip, why));
            }
            let d = Vec3::from_array(p.entry.pos).distance(at);
            if d > APPROACH_MAX && !sit.at_once { Err(refused(Refusal::TooFar, format!("{d:.0} units from its entry point"))) } else { Ok((p, d)) }
        });
        match plan {
            Ok((plan, d)) => {
                // Already at a cross: held on it at once (#2471).
                let found_on = !sit.at_once && found_on_cross(plan.entry.marker_id, d);
                let at_once = sit.at_once || found_on;
                info!(
                    "furniture: {:08X} {} {:08X} by marker {} (ID {}), {d:.0} units away; clips {} / {}",
                    rig.reference,
                    if sit.at_once {
                        "is back on"
                    } else if found_on {
                        "is put on (a cross it stands at: no steps, no getting-on clip)"
                    } else {
                        "goes to"
                    },
                    plan.furniture,
                    plan.entry.index,
                    plan.entry.marker_id,
                    plan.get_on_name(),
                    plan.stay.as_ref().map_or("none", |c| c.name.as_str())
                );
                f.take(&plan, rig.reference);
                let get_on = plan.get_on.clone().map(|c| Arc::new(bind_clip(&rig.skel, c)));
                let stay = plan.stay.clone().map(|c| Arc::new(bind_clip(&rig.skel, c)));
                let from = Frame { pos: at.to_array(), heading: heading_of(&t) };
                let origin = at - t.translation;
                // Back on it at once: a use whose getting-on takes no time, so the next
                // update has the actor on, in the loop (scripts are told as for any use).
                let (stage, pose) = if at_once {
                    tell_scripts(&mut script, rig.reference, Some((&plan, state::GETTING_ON)));
                    place_actor(&mut script, &mut sim, &mut residents, rig.reference, &mut t, origin, plan.seated_frame());
                    (Stage::Using(Use::begin(FormId(plan.furniture), FormId(plan.base), plan.entry, 0.0)), get_on.clone().map(|c| (c, 0.999)))
                } else {
                    (Stage::Approach(Approach::new(from, Frame { pos: plan.entry.pos, heading: plan.entry.heading })), None)
                };
                // The loop's first pass starts at the actor's own place, so two actors
                // drawn on like furniture together do not lean in step (#7148): put on at
                // once, the stay loop; walked up to a getting-on clip that is the loop
                // itself, that clip.
                let get_on_is_loop = plan.stay.as_ref().zip(plan.get_on.as_ref()).is_some_and(|(s, c)| s.name.eq_ignore_ascii_case(&c.name));
                let start = furn::loop_start(rig.reference, at_once, get_on_is_loop);
                if let Some(c) = &plan.stay {
                    if at_once {
                        info!("furniture: {:08X} starts its {} loop {:.0}% in (on at once)", rig.reference, c.name, start.stay_offset * 100.0);
                    } else if get_on_is_loop {
                        info!("furniture: {:08X} starts its {} loop {:.0}% in (the loop gets it on)", rig.reference, c.name, start.get_on_from * 100.0);
                    }
                }
                // Its body is the furniture's now: a conversation turns only its head. A
                // `GetUp` left from a use that ended without getting off (dead or knocked
                // out while its owner asked it up) is not for this one (#7043).
                commands.entity(e).remove::<(SitRefused, GetUp)>().insert(crate::dialogue_look::BodyHeld).insert(OnFurniture {
                    plan,
                    who,
                    stage,
                    pose,
                    get_on,
                    stay,
                    get_off: None,
                    exit_frame: None,
                    origin,
                    stay_left: sit.stay,
                    start,
                });
            }
            Err(why) => {
                if worth_logging(before.map(|b| (b.furniture, b.refusal)), sit.furniture, why.refusal) {
                    warn!("furniture: {:08X} cannot use {:08X}: {why}", rig.reference, sit.furniture);
                    f.stats.failed += 1;
                } else {
                    f.stats.repeated += 1;
                }
                commands.entity(e).remove::<(SitOn, GetUp)>().insert(SitRefused { furniture: sit.furniture, refusal: why.refusal, unread: true });
            }
        }
    }

    for (e, rig, mut t, mut on, mut lo, get_up, leave_now) in &mut using {
        let on = &mut *on;
        // Dead or knocked out on it: off at once, as for the wait menu, and the body is no
        // longer placed on the seat, so the ragdoll or death pose takes it from where it
        // sat. Before, a corpse or a knocked-out actor kept its seat, scripts read it
        // sitting, and the seat was in use for everyone else (#7043).
        let down = fallen.contains(e);
        if leave_now || down {
            if let Some(lo) = lo.as_deref_mut() {
                lo.velocity = [0.0; 2];
                lo.turn = 0.0;
            }
            f.release(on.plan.furniture, on.who.reference);
            if down {
                info!("furniture: {:08X} is off {:08X} at once (dead or knocked out)", on.who.reference, on.plan.furniture);
            } else {
                f.stats.stood += 1;
                info!("furniture: {:08X} is off {:08X} at once (moved by a script, or hours passed)", on.who.reference, on.plan.furniture);
            }
            tell_scripts(&mut script, on.who.reference, None);
            commands.entity(e).remove::<(OnFurniture, SitOn, GetUp, LeaveNow, crate::dialogue_look::BodyHeld)>();
            continue;
        }
        let scale = t.scale.x.max(1e-3);
        let mut placed = None;
        let mut place = |frame: Frame| placed = Some(frame);
        let clip_frame = on.plan.frames.clip;
        match &mut on.stage {
            Stage::Approach(a) => {
                a.t += dt;
                let step = a.at(a.t);
                place(step.at);
                if let Some(lo) = lo.as_deref_mut() {
                    // Its own scale: the clips are chosen for the unscaled speed.
                    lo.velocity = step.velocity.map(|v| v / scale);
                    lo.turn = step.turn;
                }
                if a.t >= a.len() {
                    // From the actor's place in it when the clip is the loop (`loop_start`).
                    let from = on.start.get_on_from;
                    let len = on.get_on.as_ref().map_or(0.0, |c| c.clip.length() * (1.0 - from));
                    on.stage = Stage::Using(Use::begin(FormId(on.plan.furniture), FormId(on.plan.base), on.plan.entry, len));
                    on.pose = on.get_on.clone().map(|c| (c, from));
                    if on.get_on.is_none() {
                        // Stepped onto a work spot: it stands there, still (#5550).
                        if let Some(lo) = lo.as_deref_mut() {
                            lo.velocity = [0.0; 2];
                            lo.turn = 0.0;
                        }
                    }
                    place(clip_frame);
                    tell_scripts(&mut script, on.who.reference, Some((&on.plan, state::GETTING_ON)));
                }
            }
            Stage::Using(usage) => {
                if get_up {
                    usage.leave_wanted = true;
                }
                let ev = usage.advance(dt);
                if ev == Some(UseEvent::GotOn) {
                    f.stats.sat += 1;
                    info!("furniture: {:08X} is on {:08X}", on.who.reference, on.plan.furniture);
                    tell_scripts(&mut script, on.who.reference, Some((&on.plan, state::ON)));
                }
                if usage.phase == Phase::On {
                    if let Some(left) = on.stay_left.as_mut() {
                        *left -= dt;
                        if *left <= 0.0 {
                            usage.leave_wanted = true;
                            on.stay_left = None;
                        }
                    }
                    if usage.leave_wanted && usage.leave() {
                        // An exit clip that does not fit is not played: the actor is off on
                        // the next update, at the entry point, by the way of a seat with no
                        // exit clip.
                        let game = GameAnswers::new(&mut script, on.who.reference);
                        let clip = f.get_off(&mut ctx, &on.plan, on.who, &|func, p| game.value(func, p)).and_then(|(path, c)| match misfit(rig, &path, &c) {
                            Some(why) => {
                                warn!("furniture: {:08X} gets off {:08X} without a clip: {why}", on.who.reference, on.plan.furniture);
                                None
                            }
                            // The furniture's own loop picked as its exit clip (a dealer
                            // marker's one idle, SpecialIdle_NVBlackJack_DealerCycle) is not
                            // played as one: a whole deal round would pass before the actor
                            // stood. It is off at once, as from a seat with no exit clip
                            // [observed: observer check 7147-wrangler-dealers-stand-at-marker,
                            // run o38: the Atomic Wrangler's blackjack dealer stands, walks
                            // about 35 units and sits again within a few seconds; #7147].
                            None if on.plan.stay.as_ref().is_some_and(|s| s.name.eq_ignore_ascii_case(&c.name)) => {
                                info!("furniture: {:08X}: its exit clip {} is the loop: off without it", on.who.reference, c.name);
                                None
                            }
                            None => Some(c),
                        });
                        info!("furniture: {:08X} gets off {:08X} by clip {}", on.who.reference, on.plan.furniture, clip.as_ref().map_or("none", |c| c.name.as_str()));
                        let bound = clip.map(|c| (clip_ends(&c), Arc::new(bind_clip(&rig.skel, c))));
                        usage.begin_leaving(bound.as_ref().map_or(0.0, |(_, b)| b.clip.length()));
                        // Played from where the body sits: the plain exits start where
                        // their enter clips stop, a special one (Doc Mitchell's
                        // SpecialIdle_NVDocChairFrontExit, whose Bip01 starts 52 units to
                        // the side) would otherwise jump there first.
                        let on_ends = on.plan.get_on_ends();
                        let on_stop = on_ends.stop.bip01;
                        if let Some((ends, b)) = &bound {
                            let off = (ends.start.bip01[0] - on_stop[0]).hypot(ends.start.bip01[1] - on_stop[1]);
                            if off > 10.0 {
                                info!("furniture: {:08X}: {} starts {off:.0} units from where the body sits: played from the seat", on.who.reference, b.clip.name);
                            }
                        }
                        on.exit_frame = bound.as_ref().map(|(ends, _)| exit_frame(clip_frame, &on_ends, ends));
                        on.get_off = bound.map(|(ends, b)| (b, ends));
                        tell_scripts(&mut script, on.who.reference, Some((&on.plan, state::GETTING_OFF)));
                    }
                }
                let phase = if usage.clip_len > 0.0 { (usage.t / usage.clip_len).min(0.999) } else { 0.999 };
                match usage.phase {
                    Phase::GettingOn => {
                        let from = on.start.get_on_from;
                        on.pose = on.get_on.clone().map(|c| (c, from + (1.0 - from) * phase));
                        place(Frame { pos: clip_frame.point((on.plan.travel * phase).to_array()), heading: clip_frame.heading });
                    }
                    Phase::On => {
                        on.pose = match &on.stay {
                            Some(stay) => Some((stay.clone(), furn::stay_phase(usage.t, stay.clip.length(), on.start.stay_offset))),
                            // No loop for this furniture: the getting-on clip's last pose;
                            // stepped onto a work spot, the standing pose (no clip).
                            None => on.get_on.clone().map(|c| (c, 0.999)),
                        };
                        place(on.plan.seated_frame());
                    }
                    Phase::GettingOff if ev != Some(UseEvent::GotOff) => {
                        if let Some((clip, ends)) = &on.get_off {
                            let travel = Vec3::from_array(ends.stop.bip01) - Vec3::from_array(ends.start.bip01);
                            on.pose = Some((clip.clone(), phase));
                            let frame = on.exit_frame.unwrap_or(clip_frame);
                            place(Frame { pos: frame.point([travel.x * phase, travel.y * phase, 0.0]), heading: frame.heading });
                        }
                    }
                    Phase::GettingOff => {
                        // Back on its feet: at the entry point, turned as the clip left it.
                        let end = match &on.get_off {
                            Some((_, ends)) => UseFrames { clip: on.exit_frame.unwrap_or(clip_frame), on: on.plan.frames.on }.after(ends, on.plan.standing_yaw),
                            None => Frame { pos: on.plan.entry.pos, heading: on.plan.entry.heading },
                        };
                        place(end);
                        // The walker resumes here in game space; the visual below is
                        // placed relative to its parent origin.
                        if let Some(residents) = residents.as_deref_mut() {
                            residents.put_walker(FormId(on.who.reference), end.pos, end.heading);
                        }
                        if let Some(tr) = nav.as_deref_mut().and_then(|n| n.travellers.iter_mut().find(|tr| tr.reference == on.who.reference)) {
                            tr.walker.feet = end.pos;
                            tr.walker.heading = end.heading;
                        }
                        if let Some(lo) = lo.as_deref_mut() {
                            lo.velocity = [0.0; 2];
                            lo.turn = 0.0;
                        }
                        f.stats.stood += 1;
                        f.release(on.plan.furniture, on.who.reference);
                        info!("furniture: {:08X} got off {:08X}", on.who.reference, on.plan.furniture);
                        tell_scripts(&mut script, on.who.reference, None);
                        commands.entity(e).remove::<(OnFurniture, SitOn, GetUp, crate::dialogue_look::BodyHeld)>();
                    }
                }
            }
        }
        if let Some(frame) = placed {
            place_actor(&mut script, &mut sim, &mut residents, on.who.reference, &mut t, on.origin, frame);
        }
    }
}

// ---- the player -------------------------------------------------------------------

/// A clip the player's third-person body plays instead of its own, with the body's
/// place (`player_body.rs`).
#[derive(Clone)]
pub struct BodyClip {
    pub clip: Arc<Clip>,
    pub looped: bool,
    /// Changes when the clip does: the body starts it from its beginning.
    pub serial: u32,
    pub pos: [f32; 3],
    pub heading: f32,
    /// The furniture is a bed: the body lies down, and the first-person view lies down
    /// with it (`player_body.rs`).
    pub lying: bool,
    /// A clip played once over it, above its priority (the fillet table's stabs,
    /// `fillet_stage.rs`); a new serial starts it again.
    pub over: Option<(Arc<Clip>, u32)>,
    /// A clip under it for the bones it does not key (an emote over the standing idle,
    /// `emote_play.rs`): the clip then takes every bone it keys outright.
    pub under: Option<Arc<Clip>>,
}

#[derive(Resource, Default)]
pub struct BodyOverride(pub Option<BodyClip>);

struct PlayerUsing {
    plan: Plan,
    /// [`Plan::get_on`], which the player always has.
    get_on: Arc<Clip>,
    usage: Use,
    get_off: Option<(Arc<Clip>, ClipEnds)>,
}

/// The player's use of furniture.
#[derive(Resource, Default)]
pub struct PlayerUse {
    using: Option<PlayerUsing>,
    serial: u32,
}

impl PlayerUse {
    /// Whether the player is on furniture (getting on, on it, or getting off).
    pub fn in_use(&self) -> bool {
        self.using.is_some()
    }

    /// The IDLE whose clip the player's body plays on the furniture now, with the clip,
    /// the time into it and a key that changes when another clip starts: the getting-on
    /// clip while getting on, the loop while on it; nothing while getting off (its clip
    /// comes from no IDLE kept here) [design, #8303: an animated object (ANIO) of that
    /// IDLE is held while it plays, `anim_objects.rs`].
    pub fn playing_idle(&self) -> Option<PlayerFurnitureIdle<'_>> {
        let u = self.using.as_ref()?;
        let (idle, clip, phase) = match u.usage.phase {
            furn::Phase::GettingOn => (u.plan.idles.get_on?, &u.get_on, 0),
            furn::Phase::On => (u.plan.idles.stay?, u.plan.stay.as_ref()?, 1),
            furn::Phase::GettingOff => return None,
        };
        let len = clip.length();
        let t = if phase == 1 && len > 0.0 { u.usage.t.rem_euclid(len) } else { u.usage.t.min(len) };
        Some(PlayerFurnitureIdle { idle, clip, time: clip.start + t, key: self.serial.wrapping_mul(2).wrapping_add(phase) })
    }
}

/// [`PlayerUse::playing_idle`].
pub struct PlayerFurnitureIdle<'a> {
    pub idle: u32,
    pub clip: &'a Arc<Clip>,
    pub time: f32,
    pub key: u32,
}

/// Where a getting-on or getting-off clip has the root at `t` seconds into it: the
/// player's body holds `Bip01` still (`nvf_assets::anim_blend`), so the root follows its
/// track.
fn root_at(frame: &Frame, clip: &Clip, t: f32) -> [f32; 3] {
    let p = clip_body(clip, clip.start + t.clamp(0.0, clip.length())).bip01;
    frame.point([p[0], p[1], 0.0])
}

/// The player's use of furniture: start it on activation, advance it, end it.
#[allow(clippy::too_many_arguments)]
pub fn drive_player(
    time: Res<Time>,
    f: Option<ResMut<Furnishings>>,
    world: Res<WorldData>,
    mut asked: MessageReader<UseFurniture>,
    mut seat: ResMut<PlayerSeat>,
    mut state_: ResMut<PlayerUse>,
    mut body: ResMut<BodyOverride>,
    player: Res<nvf_play::player::Player>,
    mut control: ResMut<nvf_play::control::PlayerControl>,
    mut phys: ResMut<nvf_play::phys::PhysState>,
    body_state: Res<crate::player_body::PlayerBody>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    mut script: Option<ResMut<ScriptState>>,
    (mut hud, mut rest, lie_down): (ResMut<nvf_play::activate::HudMessage>, MessageWriter<nvf_play::wait::OpenWait>, Res<nvf_play::furniture::LieDownInBeds>),
    sim: Option<Res<nvf_play::sim::SimState>>,
) {
    let Some(mut f) = f else { return };
    let dt = time.delta_secs().min(0.1);
    let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
    let who = Who { reference: FormId::PLAYER_REF.0, base: FormId::PLAYER_BASE.0, female: body_state.female().unwrap_or(false) };
    let st = &mut *state_;
    for UseFurniture { reference } in asked.read().copied() {
        let game = GameAnswers::new(&mut script, who.reference);
        let bed = if lie_down.0 || st.using.is_some() { None } else { f.sleep_menu_bed(&world, sim.as_deref(), reference, who.reference) };
        match &mut st.using {
            // Activating the furniture one is on: get up (not under the player's Activate
            // Doesn't Stand Up tweak, docs/design/tweaks.md).
            Some(u) if u.plan.furniture == reference => seat.leave |= !nvf_play::tweaks::SEAT_KEEPS_ON_ACTIVATE.load(std::sync::atomic::Ordering::Relaxed),
            Some(_) => {}
            // Lie Down in Beds off: the Sleep menu opens at once (#7423), or a bed someone
            // else is in is refused as in use, whichever half they lie in (#9016).
            None if bed.is_some() => match bed.expect("a bed") {
                Ok(()) => {
                    info!("furniture: the player activated the bed {reference:08X}; the Sleep menu opens without lying down (Lie Down in Beds off)");
                    rest.write(nvf_play::wait::OpenWait { bed: Some(reference), ..Default::default() });
                }
                Err(why) => {
                    info!("furniture: the player cannot use {reference:08X}: {why}");
                    hud.show(format!("You cannot use this ({why})."));
                }
            },
            // A work spot with no clip is not the player's: its body plays furniture through
            // clips only (`BodyClip`) [design, #5550].
            None => match f.plan(&world, sim.as_deref(), &mut ctx, reference, player.feet, who, &|func, p| game.value(func, p)).and_then(|p| match p.get_on.clone() {
                Some(c) => Ok((p, c)),
                None => Err(refused(Refusal::NoClip, format!("no clip for getting onto marker {}", p.entry.marker_id))),
            }) {
                // Beds as seats: the player lies down as a sleeping actor does [owner
                // request 2026-10-10], and once lying the Sleep menu opens (below).
                Ok((plan, get_on)) => {
                    info!(
                        "furniture: the player {} {reference:08X} by marker {} (ID {}); clips {} / {}",
                        if furn::is_bed(plan.entry.marker_id) { "lies down on" } else { "uses" },
                        plan.entry.index,
                        plan.entry.marker_id,
                        get_on.name,
                        plan.stay.as_ref().map_or("none", |c| c.name.as_str())
                    );
                    f.take(&plan, who.reference);
                    // Sitting puts the weapon away [design].
                    control.weapon_out = false;
                    let usage = Use::begin(FormId(plan.furniture), FormId(plan.base), plan.entry, get_on.length());
                    tell_scripts(&mut script, who.reference, Some((&plan, state::GETTING_ON)));
                    st.serial += 1;
                    st.using = Some(PlayerUsing { plan, get_on, usage, get_off: None });
                    seat.leave = false;
                }
                Err(why) => {
                    info!("furniture: the player cannot use {reference:08X}: {why}");
                    hud.show(format!("You cannot use this ({why})."));
                }
            },
        }
    }
    // The game moved the player away while on the furniture (a travel): the use is over
    // at once, with no getting-off clip and the player left where the travel put them
    // [design: the body cannot be on a seat in the place it left; the original's own
    // handling is not captured] (#5325: the Anchorage simulation pod's MoveTo left the
    // player pinned to the pod's position in the simulation's worldspace, still sitting).
    if std::mem::take(&mut seat.moved_away) {
        if let Some(u) = st.using.take() {
            seat.hold = None;
            seat.bed = false;
            seat.on = None;
            seat.seated = false;
            seat.getting_off = false;
            seat.leave = false;
            body.0 = None;
            st.serial += 1;
            f.stats.player_stood += 1;
            f.release(u.plan.furniture, who.reference);
            info!("furniture: the player was moved away from {:08X}; the use ends without getting off", u.plan.furniture);
            tell_scripts(&mut script, who.reference, None);
            return;
        }
    }
    let Some(u) = st.using.as_mut() else {
        seat.leave = false;
        return;
    };
    if std::mem::take(&mut seat.leave) {
        u.usage.leave_wanted = true;
    }
    let ev = u.usage.advance(dt);
    if ev == Some(UseEvent::GotOn) {
        f.stats.player_sat += 1;
        st.serial += 1;
        info!("furniture: the player is on {:08X}", u.plan.furniture);
        tell_scripts(&mut script, who.reference, Some((&u.plan, state::ON)));
        // Lying on a bed: the Sleep menu comes up by itself (wait-menu.md §8).
        if u.usage.is_bed() {
            seat.bed = true;
            seat.on = Some(u.plan.furniture);
            rest.write(nvf_play::wait::OpenWait::default());
        }
    }
    if u.usage.phase == Phase::On && u.usage.leave_wanted && u.usage.leave() {
        let game = GameAnswers::new(&mut script, who.reference);
        let clip = f.get_off(&mut ctx, &u.plan, who, &|func, p| game.value(func, p)).map(|(_, c)| c);
        u.usage.begin_leaving(clip.as_ref().map_or(0.0, |c| c.length()));
        u.get_off = clip.map(|c| (c.clone(), clip_ends(&c)));
        st.serial += 1;
        tell_scripts(&mut script, who.reference, Some((&u.plan, state::GETTING_OFF)));
    }
    let frames = u.plan.frames;
    let lying = u.usage.is_bed();
    let shown = match u.usage.phase {
        Phase::GettingOn => Some(BodyClip {
            clip: u.get_on.clone(),
            looped: false,
            serial: st.serial,
            pos: root_at(&frames.clip, &u.get_on, u.usage.t),
            heading: frames.clip.heading,
            lying,
            over: None,
            under: None,
        }),
        Phase::On => Some(match &u.plan.stay {
            Some(stay) => BodyClip { clip: stay.clone(), looped: true, serial: st.serial, pos: frames.on.pos, heading: frames.on.heading, lying, over: None, under: None },
            None => BodyClip {
                clip: u.get_on.clone(),
                looped: false,
                serial: st.serial,
                pos: root_at(&frames.clip, &u.get_on, f32::MAX),
                heading: frames.clip.heading,
                lying,
                over: None,
            under: None,
            },
        }),
        Phase::GettingOff if ev != Some(UseEvent::GotOff) => u.get_off.as_ref().map(|(c, _)| BodyClip {
            clip: c.clone(),
            looped: false,
            serial: st.serial,
            pos: root_at(&frames.clip, c, u.usage.t),
            heading: frames.clip.heading,
            lying,
            over: None,
            under: None,
        }),
        Phase::GettingOff => None,
    };
    match shown {
        Some(b) => {
            seat.hold = Some(b.pos);
            seat.bed = lying && u.usage.phase != Phase::GettingOff;
            seat.on = Some(u.plan.furniture);
            seat.seated = u.usage.phase == Phase::On;
            // Getting off is sent to the co-op players as off (`coop.rs`).
            seat.getting_off = u.usage.phase == Phase::GettingOff;
            body.0 = Some(b);
        }
        None => {
            // Off: the character stands at the entry point again.
            let end = match &u.get_off {
                Some((_, ends)) => frames.after(ends, u.plan.standing_yaw),
                None => Frame { pos: u.plan.entry.pos, heading: u.plan.entry.heading },
            };
            phys.place_player(end.pos, 60.0, 200.0);
            seat.hold = None;
            seat.bed = false;
            seat.on = None;
            seat.seated = false;
            body.0 = None;
            f.stats.player_stood += 1;
            f.release(u.plan.furniture, who.reference);
            info!("furniture: the player got off {:08X}", u.plan.furniture);
            tell_scripts(&mut script, who.reference, None);
            st.using = None;
        }
    }
}

/// The furniture line of the run summary.
pub fn report(mut exit: MessageReader<AppExit>, f: Res<Furnishings>) {
    if exit.read().next().is_none() {
        return;
    }
    let s = f.stats;
    info!(
        "furniture summary: {} of {} actors sat down, {} got up again, {} could not; the player sat down {} times and got up {}",
        s.sat,
        f.orders.len(),
        s.stood,
        s.failed,
        s.player_sat,
        s.player_stood
    );
    if s.failed + s.repeated > 0 {
        info!("furniture refusals: {} logged, {} identical repeats not logged", s.failed, s.repeated);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI, TAU};

    /// The idle picker asks the game about the actor itself (#5844): its factions and its
    /// procedure come from the game's own condition functions; without a game nothing is
    /// answered, so the idle is not chosen.
    #[test]
    fn the_game_answers_the_actors_faction_and_procedure() {
        use bevy::ecs::system::RunSystemOnce;
        const ACTOR: u32 = 0x401;
        const FACTION: FormId = FormId(0x0200_F675);
        let mut app = App::new();
        app.world_mut()
            .run_system_once(|mut script: Option<ResMut<ScriptState>>| {
                assert_eq!(game_value(&mut script, ACTOR, furn::func::GET_IN_FACTION, Some(FACTION)), None);
                assert_eq!(game_value(&mut script, ACTOR, furn::func::GET_CURRENT_AI_PROCEDURE, None), None);
            })
            .unwrap();
        app.insert_resource(ScriptState::over_plugins(&[]));
        let answers = app
            .world_mut()
            .run_system_once(|mut script: Option<ResMut<ScriptState>>| {
                let ask = |script: &mut Option<ResMut<ScriptState>>| {
                    (game_value(script, ACTOR, furn::func::GET_IN_FACTION, Some(FACTION)), game_value(script, ACTOR, furn::func::GET_CURRENT_AI_PROCEDURE, None))
                };
                let before = ask(&mut script);
                let game = &mut script.as_deref_mut().unwrap().rt.as_mut().unwrap().game;
                let ctx = fnv_game::functions::Ctx { unit: "test".into(), opcode: 0x117F, on: Some(FormId(ACTOR)), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
                game.call_function(&ctx, &[fnv_script::vm::ArgValue::Value(fnv_script::vm::Value::Ref(FACTION.0))]);
                let answers = GameAnswers::new(&mut script, ACTOR);
                (before, (answers.value(furn::func::GET_IN_FACTION, Some(FACTION)), answers.value(furn::func::GET_IN_FACTION, Some(FormId(0x0200_0001)))))
            })
            .unwrap();
        // Not in the faction, and no package: procedure 0 (never 50, which keeps The
        // Pitt's work loop out).
        assert_eq!(answers.0, (Some(0.0), Some(0.0)));
        // AddToFaction: in it now; another faction still not.
        assert_eq!(answers.1, (Some(1.0), Some(0.0)));
    }

    mod actor_world_pose {
        use super::*;
        use bevy::ecs::system::RunSystemOnce;

        const ACTOR: FormId = FormId(0x401);
        const CELL: FormId = FormId(0x402);
        const WORLDSPACE: FormId = FormId(0x403);
        const START: [f32; 3] = [70.0, 180.0, 30.0];
        const ENTRY: EntryPoint = EntryPoint { index: 0, marker_id: 14, pos: [100.0, 200.0, 30.0], heading: 0.5 };
        const SEAT: Frame = Frame { pos: [150.0, 260.0, 60.0], heading: 1.0 };
        const ORIGIN: Vec3 = Vec3::new(40.0, 100.0, 10.0);
        const SKELETON: &str = "meshes/skeleton.nif";
        const CLIP: &str = "meshes/mtidle.kf";

        #[test]
        fn the_seat_and_exit_frames_are_published_without_dirtying_a_stationary_sitter() {
            let (mut app, _files) = crate::outfits::tests::asset_fixture();
            let script = ScriptState::over_plugins(&[]);
            let forms = script.rt.as_ref().unwrap().game.world.forms;
            let mut refs = fnv_sim::RefTable::default();
            let mut actor = crate::outfits::tests::placed_ref(ACTOR.0, *b"ACHR");
            actor.cell = Some(CELL);
            actor.pos = START;
            refs.refs.insert(ACTOR, actor);
            refs.cell_world.insert(CELL, WORLDSPACE);
            let refs = Box::leak(Box::new(refs));
            let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
            let world = crate::outfits::tests::empty_world_data();
            let resident_game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
            let residents = crate::residents::tests::with_test_walker(&world, &resident_game, ACTOR);
            assert_eq!(residents.walker_of(ACTOR.0).unwrap().1, START);
            app.insert_resource(sim)
                .insert_resource(script)
                .insert_resource(residents)
                .init_resource::<Time>()
                .insert_resource(world)
                .insert_resource(Furnishings {
                    bases: HashMap::new(), tree: UseIdles::default(), markers: HashMap::new(), orders: Vec::new(),
                    users: HashMap::new(), stats: Stats::default(), startup: Vec::new(),
                });

            let (rig, clip) = app.world_mut().run_system_once(|mut cache: ResMut<ActorParts>, mut models: ModelCtx| {
                let mut ctx = ActorCtx { cache: &mut cache, models: &mut models };
                let skel = ctx.skeleton(SKELETON).expect("authored furniture test skeleton");
                let clip = ctx.clip(CLIP).expect("authored furniture test clip");
                (ActorRig { reference: ACTOR.0, base: 0x404, body: 0x404, skeleton: SKELETON.into(), skel, nodes: Vec::new(), base_scale: 1.0 }, clip)
            }).unwrap();
            let bound = Arc::new(bind_clip(&rig.skel, clip.clone()));
            let plan = Plan {
                furniture: 0x405, base: 0x406, entry: ENTRY, get_on: Some(clip.clone()), get_on_path: Some(CLIP.into()),
                stay: Some(clip), stay_path: Some(CLIP.into()), idles: PlanIdles::default(),
                frames: UseFrames { clip: Frame { pos: ENTRY.pos, heading: ENTRY.heading }, on: SEAT },
                travel: Vec3::ZERO, standing_yaw: 0.0,
            };
            // The zero-length getting-on state used by at_once, before the next update.
            let usage = Use::begin(FormId(plan.furniture), FormId(plan.base), ENTRY, 0.0);
            let on = OnFurniture {
                plan, who: Who { reference: ACTOR.0, base: rig.base, female: false }, stage: Stage::Using(usage),
                pose: None, get_on: Some(bound.clone()), stay: Some(bound), get_off: None, exit_frame: None, origin: ORIGIN, stay_left: None, start: furn::loop_start(ACTOR.0, true, true),
            };
            let parent = app.world_mut().spawn(Transform::from_translation(ORIGIN)).id();
            let entity = app.world_mut().spawn((rig, Transform::default(), ChildOf(parent), on)).id();
            app.world_mut().run_system_once(drive_actors).unwrap();
            assert_pose(&app, entity, SEAT);
            let touched = app.world_mut().resource_mut::<SimState>().world.take_touched_refs();
            assert_eq!(touched, [ACTOR].into());

            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
            app.world_mut().clear_trackers();
            app.world_mut().run_system_once(drive_actors).unwrap();
            assert_pose(&app, entity, SEAT);
            let world = app.world();
            assert!(!world.entity(entity).get_ref::<Transform>().unwrap().is_changed());
            assert!(!world.get_resource_ref::<SimState>().unwrap().is_changed());
            assert!(!world.get_resource_ref::<ScriptState>().unwrap().is_changed());
            assert!(!world.get_resource_ref::<crate::residents::Residents>().unwrap().is_changed());
            assert!(app.world_mut().resource_mut::<SimState>().world.take_touched_refs().is_empty());

            // The no-clip exit ends in the same update path as a completed exit clip.
            app.world_mut().entity_mut(entity).insert(GetUp);
            app.world_mut().run_system_once(drive_actors).unwrap();
            app.world_mut().run_system_once(drive_actors).unwrap();
            assert!(app.world().get::<OnFurniture>(entity).is_none());
            assert_pose(&app, entity, Frame { pos: ENTRY.pos, heading: ENTRY.heading });
            let (_, feet, heading) = app.world().resource::<crate::residents::Residents>().walker_of(ACTOR.0).unwrap();
            assert_eq!((feet, heading), (ENTRY.pos, ENTRY.heading));
            assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.teleported.is_empty());
        }

        /// Shown dead (`Dying`) or lying as a ragdoll (`Corpse`) on its seat: off it at
        /// once, the seat free, scripts told it no longer sits, and its body not put on
        /// the seat again (#7043).
        #[test]
        fn a_sitter_shown_dead_or_knocked_out_is_off_its_seat_at_once() {
            for corpse in [false, true] {
                let (mut app, _files) = crate::outfits::tests::asset_fixture();
                let mut script = ScriptState::over_plugins(&[]);
                let seat = fnv_game::game::FurnitureUse { reference: FormId(0x405), marker_id: ENTRY.marker_id, state: 3 };
                script.rt.as_mut().unwrap().game.set_furniture_use(ACTOR, Some(seat));
                app.insert_resource(script).init_resource::<Time>().insert_resource(crate::outfits::tests::empty_world_data()).insert_resource(Furnishings {
                    bases: HashMap::new(), tree: UseIdles::default(), markers: HashMap::new(), orders: Vec::new(),
                    users: HashMap::from([(0x405, vec![(ENTRY.index, ACTOR.0)])]), stats: Stats::default(), startup: Vec::new(),
                });
                let (rig, clip) = app.world_mut().run_system_once(|mut cache: ResMut<ActorParts>, mut models: ModelCtx| {
                    let mut ctx = ActorCtx { cache: &mut cache, models: &mut models };
                    let skel = ctx.skeleton(SKELETON).expect("authored furniture test skeleton");
                    let clip = ctx.clip(CLIP).expect("authored furniture test clip");
                    (ActorRig { reference: ACTOR.0, base: 0x404, body: 0x404, skeleton: SKELETON.into(), skel, nodes: Vec::new(), base_scale: 1.0 }, clip)
                }).unwrap();
                let bound = Arc::new(bind_clip(&rig.skel, clip.clone()));
                let plan = Plan {
                    furniture: 0x405, base: 0x406, entry: ENTRY, get_on: Some(clip.clone()), get_on_path: Some(CLIP.into()),
                    stay: Some(clip), stay_path: Some(CLIP.into()), idles: PlanIdles::default(),
                    frames: UseFrames { clip: Frame { pos: ENTRY.pos, heading: ENTRY.heading }, on: SEAT },
                    travel: Vec3::ZERO, standing_yaw: 0.0,
                };
                let usage = Use::begin(FormId(plan.furniture), FormId(plan.base), ENTRY, 0.0);
                let on = OnFurniture {
                    plan, who: Who { reference: ACTOR.0, base: rig.base, female: false }, stage: Stage::Using(usage),
                    pose: None, get_on: Some(bound.clone()), stay: Some(bound), get_off: None, exit_frame: None, origin: ORIGIN, stay_left: None, start: furn::loop_start(ACTOR.0, true, true),
                };
                let entity = app.world_mut().spawn((rig, Transform::default(), on, crate::dialogue_look::BodyHeld)).id();
                if corpse {
                    app.world_mut().entity_mut(entity).insert(crate::ragdoll::Corpse::default());
                } else {
                    app.world_mut().entity_mut(entity).insert(crate::locomotion::Dying { clip: None, t: 0.0 });
                }
                app.world_mut().run_system_once(drive_actors).unwrap();
                let world = app.world();
                assert!(world.get::<OnFurniture>(entity).is_none(), "corpse {corpse}");
                assert!(world.get::<crate::dialogue_look::BodyHeld>(entity).is_none(), "corpse {corpse}");
                assert!(world.resource::<Furnishings>().users.is_empty(), "corpse {corpse}");
                assert_eq!(*world.get::<Transform>(entity).unwrap(), Transform::default(), "not put on the seat: corpse {corpse}");
                assert_eq!(world.resource::<ScriptState>().rt.as_ref().unwrap().game.furniture_use(ACTOR), None, "corpse {corpse}");
            }
        }

        /// A work spot (marker 22) with no clip at all (#5550): the actor steps on, is on
        /// with no clip (its standing pose), scripts read it getting on, then on, and it is
        /// off at once, at the entry point, with no clip either.
        #[test]
        fn a_work_spot_with_no_clip_is_stepped_onto_and_off() {
            const SPOT: EntryPoint = EntryPoint { index: 0, marker_id: 22, pos: [100.0, 200.0, 30.0], heading: 0.5 };
            let (mut app, _files) = crate::outfits::tests::asset_fixture();
            app.insert_resource(ScriptState::over_plugins(&[])).init_resource::<Time>().insert_resource(crate::outfits::tests::empty_world_data()).insert_resource(Furnishings {
                bases: HashMap::new(), tree: UseIdles::default(), markers: HashMap::new(), orders: Vec::new(),
                users: HashMap::from([(0x405, vec![(SPOT.index, ACTOR.0)])]), stats: Stats::default(), startup: Vec::new(),
            });
            let rig = app.world_mut().run_system_once(|mut cache: ResMut<ActorParts>, mut models: ModelCtx| {
                let mut ctx = ActorCtx { cache: &mut cache, models: &mut models };
                let skel = ctx.skeleton(SKELETON).expect("authored furniture test skeleton");
                ActorRig { reference: ACTOR.0, base: 0x404, body: 0x404, skeleton: SKELETON.into(), skel, nodes: Vec::new(), base_scale: 1.0 }
            }).unwrap();
            let at_spot = Frame { pos: SPOT.pos, heading: SPOT.heading };
            let plan = Plan {
                furniture: 0x405, base: 0x406, entry: SPOT, get_on: None, get_on_path: None, stay: None, stay_path: None,
                idles: PlanIdles::default(),
                frames: UseFrames::new(&SPOT, &ClipEnds::default(), 0.0), travel: Vec3::ZERO, standing_yaw: 0.0,
            };
            assert_eq!(plan.seated_frame(), at_spot);
            assert_eq!(plan.get_on_name(), "none (steps on)");
            let on = OnFurniture {
                plan, who: Who { reference: ACTOR.0, base: rig.base, female: false }, stage: Stage::Approach(Approach::new(at_spot, at_spot)),
                pose: None, get_on: None, stay: None, get_off: None, exit_frame: None, origin: ORIGIN, stay_left: None, start: furn::loop_start(ACTOR.0, false, false),
            };
            let entity = app.world_mut().spawn((rig, Transform::default(), on)).id();
            let seen = |app: &App| {
                let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
                game.furniture_use(ACTOR).map(|u| (u.marker_id, u.state))
            };
            let pose = |app: &App| app.world().get::<OnFurniture>(entity).map(|o| o.pose.is_some());
            let stands_at_spot = |app: &App| {
                let t = app.world().get::<Transform>(entity).unwrap();
                assert_eq!(t.translation + ORIGIN, Vec3::from_array(SPOT.pos));
                assert!((heading_of(t) - SPOT.heading).abs() < 1e-5);
            };
            // At the entry point: getting on, with no clip.
            app.world_mut().run_system_once(drive_actors).unwrap();
            assert_eq!(seen(&app), Some((22, state::GETTING_ON)));
            assert_eq!(pose(&app), Some(false));
            stands_at_spot(&app);
            // On at once, still no clip: the standing pose, at the spot.
            app.world_mut().run_system_once(drive_actors).unwrap();
            assert_eq!(seen(&app), Some((22, state::ON)));
            assert!(app.world().get::<OnFurniture>(entity).unwrap().on());
            assert_eq!(pose(&app), Some(false));
            stands_at_spot(&app);
            assert_eq!(app.world().resource::<Furnishings>().stats.sat, 1);
            // Asked up: no getting-off clip, off at the entry point.
            app.world_mut().entity_mut(entity).insert(GetUp);
            app.world_mut().run_system_once(drive_actors).unwrap();
            assert_eq!(seen(&app), Some((22, state::GETTING_OFF)));
            app.world_mut().run_system_once(drive_actors).unwrap();
            assert!(app.world().get::<OnFurniture>(entity).is_none());
            assert_eq!(seen(&app), None);
            assert!(app.world().resource::<Furnishings>().users.is_empty());
            stands_at_spot(&app);
        }

        /// Put on its seat at once in the frame it was moved (a co-op guest's actor put where
        /// the host has it, #9599): its `GlobalTransform` is still last frame's, 700 units
        /// away, and it is drawn on the seat all the same, under a root that is not at the
        /// game's origin too.
        #[test]
        fn an_actor_moved_in_the_frame_it_is_seated_is_drawn_on_its_seat() {
            const CHAIR: FormId = FormId(0x405);
            const CHAIR_BASE: FormId = FormId(0x406);
            const MODEL: &str = "meshes/spot.nif";
            let seat = [900.0, 300.0, 20.0];
            for (origin, moved_to) in [(Vec3::ZERO, seat), (ORIGIN, seat), (Vec3::ZERO, [890.0, 310.0, 20.0])] {
                let (mut app, _files) = crate::outfits::tests::asset_fixture();
                let script = ScriptState::over_plugins(&[]);
                let forms = script.rt.as_ref().unwrap().game.world.forms;
                let mut refs = fnv_sim::RefTable::default();
                let mut actor = crate::outfits::tests::placed_ref(ACTOR.0, *b"ACHR");
                (actor.cell, actor.pos) = (Some(CELL), START);
                refs.refs.insert(ACTOR, actor);
                let mut chair = crate::outfits::tests::placed_ref(CHAIR.0, *b"REFR");
                (chair.base, chair.cell, chair.pos) = (CHAIR_BASE, Some(CELL), seat);
                refs.refs.insert(CHAIR, chair);
                refs.cell_world.insert(CELL, WORLDSPACE);
                let refs = Box::leak(Box::new(refs));
                let mut world = fnv_sim::World::new(forms, refs, Default::default());
                world.get(CHAIR).unwrap();
                // A work spot: stepped onto, so no clip is needed.
                let record = Furniture { id: CHAIR_BASE, edid: None, name: None, model: Some(MODEL.into()), marker_flags: None, has_script: false };
                let marker = Marker { offset: [0.0; 3], orientation: 0, ref_1: 22, ref_2: 22 };
                app.insert_resource(SimState { forms, refs, world })
                    .insert_resource(script)
                    .init_resource::<Time>()
                    .insert_resource(crate::outfits::tests::empty_world_data())
                    .insert_resource(Furnishings {
                        bases: HashMap::from([(CHAIR_BASE.0, record)]), tree: UseIdles::default(), markers: HashMap::from([(MODEL.into(), Arc::new(vec![marker]))]),
                        orders: Vec::new(), users: HashMap::new(), stats: Stats::default(), startup: Vec::new(),
                    });
                let rig = app.world_mut().run_system_once(|mut cache: ResMut<ActorParts>, mut models: ModelCtx| {
                    let mut ctx = ActorCtx { cache: &mut cache, models: &mut models };
                    let skel = ctx.skeleton(SKELETON).expect("authored furniture test skeleton");
                    ActorRig { reference: ACTOR.0, base: 0x404, body: 0x404, skeleton: SKELETON.into(), skel, nodes: Vec::new(), base_scale: 1.0 }
                }).unwrap();
                // The place's root, as the game's: turned from game space to the engine's.
                let turn = Quat::from_rotation_x(-FRAC_PI_2);
                let root = Transform { translation: turn * origin, rotation: turn, ..default() };
                let root_global = GlobalTransform::from(root);
                let root = app.world_mut().spawn((root, root_global)).id();
                let was = Transform::from_xyz(200.0, 250.0, 20.0);
                let entity = app.world_mut().spawn((rig, was, root_global * was, ChildOf(root), SitOn { furniture: CHAIR.0, stay: None, at_once: true })).id();
                // Moved this frame, its global transform not brought up to date yet.
                app.world_mut().get_mut::<Transform>(entity).unwrap().translation = Vec3::from_array(moved_to) - origin;
                app.world_mut().run_system_once(drive_actors).unwrap();
                for frame in 0..3 {
                    let drawn = root_global.transform_point(app.world().get::<Transform>(entity).unwrap().translation);
                    let off = to_game(drawn).distance(Vec3::from_array(seat));
                    assert!(off < 0.1, "drawn {off} units from its seat in frame {frame}, root at {origin}");
                    app.world_mut().run_system_once(drive_actors).unwrap();
                }
                assert!(app.world().get::<OnFurniture>(entity).unwrap().on());
            }
        }

        fn assert_pose(app: &App, entity: Entity, expected: Frame) {
            let sim = app.world().resource::<SimState>();
            let state = sim.world.peek(ACTOR).unwrap();
            assert_eq!((state.pos, state.rot[2], state.cell), (expected.pos, expected.heading, Some(CELL)));
            assert_eq!(sim.world.worldspace_of(ACTOR), Some(WORLDSPACE));
            let visible = app.world().get::<Transform>(entity).unwrap();
            assert_eq!(visible.translation + ORIGIN, Vec3::from_array(expected.pos));
            assert!((heading_of(visible) - expected.heading).abs() < 1e-5);
        }
    }

    /// The numbers of `chair_forwardenter`, `chair_forwardexit` and Doc Mitchell's
    /// `SpecialIdle_NVDocChairFrontExit` (furniture.md §4; Bip01 from the KF's B-spline).
    #[test]
    fn exits_start_where_the_body_sits() {
        let at = |x: f32, y: f32| BodyAt { bip01: [x, y, 0.0], yaw: 0.0 };
        let on = ClipEnds { start: at(0.0, -1.1), stop: at(0.0, 54.3) };
        let plain = ClipEnds { start: at(0.0, 54.3), stop: at(0.0, -1.1) };
        let doc = ClipEnds { start: at(-52.2, 0.1), stop: at(-17.5, -14.1) };
        let clip = Frame { pos: [100.0, 200.0, 0.0], heading: FRAC_PI_2 };
        let same = exit_frame(clip, &on, &plain);
        assert!((same.pos[0] - 100.0).abs() < 1e-3 && (same.pos[1] - 200.0).abs() < 1e-3 && same.heading == clip.heading);
        // The special exit's first body position is the seat, not 52 units beside it.
        let seat = clip.point([0.0, 54.3, 0.0]);
        let f = exit_frame(clip, &on, &doc);
        let first = f.point([-52.2, 0.1, 0.0]);
        assert!((first[0] - seat[0]).abs() < 1e-3 && (first[1] - seat[1]).abs() < 1e-3, "{first:?} {seat:?}");
    }

    /// Easy Pete stopped in his chair, facing it (north), with the front entry point 54
    /// units south of him facing north too: he turns round, walks south forwards, turns
    /// round again; before, he slid south facing north with the walk clip going forwards.
    #[test]
    fn approach_walks_forwards_then_turns() {
        let a = Approach::new(Frame { pos: [0.0, 0.0, 0.0], heading: 0.0 }, Frame { pos: [0.0, -54.0, 0.0], heading: 0.0 });
        assert!((a.way - PI).abs() < 1e-3, "{}", a.way);
        assert!((a.turn_in - PI / fnv_nav::follow::SPOT_TURN_RATE).abs() < 1e-3 && (a.turn_out - a.turn_in).abs() < 1e-3);
        let walking = a.at(a.turn_in + a.walk / 2.0);
        assert!(walking.velocity[1] > 0.0 && walking.velocity[0].abs() < 1e-3, "{:?}", walking.velocity);
        assert!((walking.at.pos[1] + 27.0).abs() < 0.5 && walking.turn == 0.0);
        let turning = a.at(a.turn_in / 2.0);
        assert!(turning.at.pos == [0.0; 3] && turning.velocity == [0.0; 2] && turning.turn != 0.0);
        let end = a.at(a.len());
        assert!((end.at.pos[1] + 54.0).abs() < 1e-3 && fnv_nav::follow::heading_delta(end.at.heading, 0.0).abs() < 1e-3 && end.turn == 0.0);
        // A few units: a shuffle, no turning round.
        let short = Approach::new(Frame { pos: [0.0; 3], heading: 0.0 }, Frame { pos: [0.0, -5.0, 0.0], heading: 0.0 });
        assert!(short.turn_in == 0.0 && short.turn_out == 0.0 && short.at(short.walk / 2.0).velocity[1] < 0.0);
    }

    #[test]
    fn uses_of_actors_no_longer_drawn_are_let_go() {
        let mut f = Furnishings { bases: HashMap::new(), tree: UseIdles::default(), markers: HashMap::new(), orders: Vec::new(), users: HashMap::new(), stats: Stats::default(), startup: Vec::new() };
        let player = FormId::PLAYER_REF.0;
        f.users.insert(0x0010_6192, vec![(0, 0x0010_4F08)]);
        f.users.insert(0x0010_634A, vec![(2, 0x0010_4C80)]);
        f.users.insert(0x0017_6ACE, vec![(0, player)]);
        // Easy Pete is still on his chair; the settler's visual went away; the player's
        // use is the player's module's.
        let live = std::collections::HashSet::from([0x0010_4C80]);
        assert_eq!(f.forget_gone(&live), vec![(0x0010_6192, 0x0010_4F08)]);
        assert!(!f.users.contains_key(&0x0010_6192));
        assert_eq!(f.users[&0x0010_634A], vec![(2, 0x0010_4C80)]);
        assert_eq!(f.users[&0x0017_6ACE], vec![(0, player)]);
        assert!(f.forget_gone(&live).is_empty());
    }

    /// Lie Down in Beds off: a two-sided bed one sleeper is in is refused to the player,
    /// though the other sleeping place is free (#9016); empty, or the player's own, it
    /// opens the Sleep menu.
    #[test]
    fn a_bed_anyone_else_sleeps_in_is_refused_without_lying_down() {
        let mut f = Furnishings { bases: HashMap::new(), tree: UseIdles::default(), markers: HashMap::new(), orders: Vec::new(), users: HashMap::new(), stats: Stats::default(), startup: Vec::new() };
        let (bed, sleeper, player) = (0x0000_0B01, 0x0000_0A01, FormId::PLAYER_REF.0);
        assert!(f.free_bed(bed, player).is_ok());
        f.users.insert(bed, vec![(0, player)]);
        assert!(f.free_bed(bed, player).is_ok());
        f.users.insert(bed, vec![(1, sleeper)]);
        assert!(matches!(f.free_bed(bed, player), Err(PlanError { refusal: Refusal::Busy, .. })));
    }

    #[test]
    fn furniture_references_are_hex_form_ids() {
        assert_eq!(hex("0010634A"), Some(0x0010_634A));
        assert_eq!(hex(" 0x10634a "), Some(0x0010_634A));
        assert_eq!(hex("EasyPeteChairRef"), None);
    }

    #[test]
    fn headings_turn_the_short_way() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(close(lerp_heading(0.0, FRAC_PI_2, 0.5), FRAC_PI_2 / 2.0));
        // From just west of north to just east of it: through north, not round the south.
        assert!(close(lerp_heading(TAU - 0.2, 0.2, 0.5).rem_euclid(TAU), 0.0) || close(lerp_heading(TAU - 0.2, 0.2, 0.5), TAU));
        assert!(close(lerp_heading(0.3, 0.3 + PI - 0.01, 1.0), 0.3 + PI - 0.01));
    }

    #[test]
    fn a_crucified_actor_at_its_cross_is_found_on_it() {
        // Anders stands 8 units from his cross's marker: put on it, no steps.
        assert!(found_on_cross(fnv_ai::furniture::CRUCIFIX_MARKER, 8.0));
        // Walked there from further away, or any other furniture: the steps and the clip.
        assert!(!found_on_cross(fnv_ai::furniture::CRUCIFIX_MARKER, STEP_MIN + 1.0));
        assert!(!found_on_cross(14, 8.0));
    }

    #[test]
    fn a_root_transform_faces_its_heading() {
        for h in [0.0, 0.7, FRAC_PI_2, 2.5] {
            let t = Transform::from_rotation(rotation(h));
            assert!((heading_of(&t) - h).abs() < 1e-4, "{h}");
        }
        // Game space and the world root's space.
        assert_eq!(to_game(Vec3::new(1.0, 3.0, -2.0)), Vec3::new(1.0, 2.0, 3.0));
    }
}
