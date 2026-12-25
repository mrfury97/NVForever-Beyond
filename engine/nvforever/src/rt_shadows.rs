//! Ray-traced lamp shadows in interiors (#3009 "RT look", docs/design/rt-shadows.md) [design]:
//! an engineering choice of NVForever's, not the original game's, which casts no shadow from
//! placed lights. Behind the developer aid `NVF_PLAY_DEBUG_RT_SHADOWS` (which wins where it is set)
//! or the settings (rt_settings.rs, off in every preset, read at the start): the Ray-traced lamp
//! shadows row is the hard arm, and the Bounce light look's contact rays the same arm with its mode
//! off ([`start_mode`]: the structure and the pass for the contact rays alone, no lamp shadow).
//! Without either this module adds no system, resource, binding, pipeline def, recipe, pass or
//! buffer ([`add`]), and the NIF shader composes to the very text it did before (nvf-shader-tests
//! `rt_spike`).
//!
//! What S1a has, each part tested where it is pure:
//! - **The room** the bounce light's live updates keep in the render world
//!   (rtgi_volume/entry/live/render.rs publishes it in [`RoomShare`], a weak handle that never
//!   keeps it), read through `nvf_rtgi_live::Room::view`, and bound with its four tables in an
//!   effects bind group of a compute pass of the render world: once a binding, one probe ray from
//!   the eye along the view, read back without waiting, said in one line ([`render`]).
//! - **Lamp slots** ([`choose`]): up to [`choose::K`] lamps a view, chosen in the main world each
//!   frame from the room's lamps as the bounce light sees them (rtgi_collect's `Lighting::seen`,
//!   so the Pip-Boy light, photo lights, muzzle flashes and lights on actors are none of them;
//!   the flashlight keeps its own map) that reach the view's frustum, by an estimate of their light
//!   on screen, a lamp keeping its slot against one not [`choose::KEEP`] times better. Carried
//!   through extraction as render-world entities and resolved against **this frame's**
//!   `entity_to_index` of bevy_pbr's clustered lights, into a per-view uniform (binding 59).
//! - **Admission** ([`admit`]): the fullest pipeline's fragment stage with the RT bindings counted
//!   for storage buffers, acceleration structures, uniforms and the combined buffers and
//!   structures limit; the effects' compute stage as the bounce kernel's.
//! - **Capability fallback**: no ray queries, a limit short, or the room refused: RT off for the
//!   view with one reason line a change, the player's ALC and cube choices acting as without it.
//! - **The pipeline-cache spike** (aid arm `spike`): the real NIF main-pass pipelines, through
//!   Bevy's cache, with `NVF_RT_SPIKE` (nvf-assets nif_material.rs) trace a one-triangle structure
//!   bound at binding 58 and draw green for a hit and magenta for a miss by 64-pixel squares; a
//!   screenshot a few seconds after the screen lifts counts both ([`spike`]).
//! - **Persisted recipes**: bevy_render's pipeline list holds recipes that need ray queries at
//!   load and builds them ahead only once the device admitted the RT effects (render.rs tells it,
//!   `PipelineManifest::admit_ray_queries`); one line says what became of them.
//!
//! **Slice S1b, the aid's `hard` arm**: hard shadows of the view's slotted lamps. A visibility pass
//! after the depth prepass (pass.rs: half the main pass's resolution, its own view distances, one ray
//! a slotted lamp a texel, alpha-tested candidates held against their cutoff), read by bevy_pbr's lamp
//! loop's hook (pbr_functions.wesl under `NVF_LIGHTS_RT_SHADOWS`, which lights.rs sets for this arm; only NIF surfaces' main passes, `NVF_RT_SHADOWS`), upsampled by depth
//! with fully lit fallbacks (no pass at this size, no agreeing texel); a slotted lamp counts as
//! shadowed for the ambient occlusion's lamp factor (not darkened twice); ALC draws no maps for
//! slotted lamps (light_shadows.rs, [`RtSlottedLamps`]). F6 (a developer's key) cycles hard, the
//! slots' debug view and off at once ([`Mode`]); the top-left debug line of the bounce light says the
//! mode, the slots and the rays a frame.
//!
//! **Slice S2, the same arm**: the effects trace a structure of their own (effects.rs), the bounce
//! light's left as it is: the room taken apart on the entry's worker (split.rs) into a static copy,
//! the light fixtures (under a mask shadow rays skip) and each shape that may move (doors, other rigs,
//! clutter physics moves, items), placed where its entity is now and built again when one moves.
//! Aids for measuring it and a door check ([`S2Aids`]).

use bevy::prelude::*;
use std::sync::OnceLock;

pub(crate) mod admit;
pub(crate) mod choose;
mod effects;
mod pass;
mod render;
mod spike;
pub(crate) mod split;

pub(crate) use render::RoomShare;
pub(crate) use render::{set_hook_state as set_shadows_hook_state, HookState as ShadowsHookState};

/// The developer aid: `1` (or `plumb`) the plumbing alone, nothing traced in a view; `spike` the
/// pipeline-cache spike; `hard` the hard shadows of slice S1b. The plumbing and the shadows need the
/// bounce light's room (`NVF_PLAY_DEBUG_RTGI_ENTRY=1`, live updates on); the spike does not.
pub(crate) const AID: &str = "NVF_PLAY_DEBUG_RT_SHADOWS";
/// Test aid: `rays`, `limit` or `room`: the capability refused as if the device had no ray
/// queries, a limit were short, or the room were refused, for the fallback's reason lines.
pub(crate) const REFUSE_AID: &str = "NVF_PLAY_DEBUG_RT_SHADOWS_REFUSE";

/// Slice S2's aids (the hard arm's): `NVF_PLAY_DEBUG_RT_SHADOWS_SCENE=room` traces the bounce
/// light's structure as S1b did (no structure of the effects' own: the comparison's arm);
/// `NVF_PLAY_DEBUG_RT_SHADOWS_INSTANCES=N` places exactly N movables' instances (the first N, or copies
/// of them in turn past their number; 0 none), `NVF_PLAY_DEBUG_RT_SHADOWS_TLAS=every` builds the top
/// level structure again every frame (both for measuring its build); `NVF_PLAY_DEBUG_RT_SHADOWS_OPEN_DOORS=S`
/// opens every closed door that opens in place S seconds after the effects' structure is built, and
/// checks by rays that no door is left where it was captured (render.rs `DoorCheck`).
pub(crate) const SCENE_AID: &str = "NVF_PLAY_DEBUG_RT_SHADOWS_SCENE";
pub(crate) const INSTANCES_AID: &str = "NVF_PLAY_DEBUG_RT_SHADOWS_INSTANCES";
pub(crate) const TLAS_AID: &str = "NVF_PLAY_DEBUG_RT_SHADOWS_TLAS";
pub(crate) const DOORS_AID: &str = "NVF_PLAY_DEBUG_RT_SHADOWS_OPEN_DOORS";

/// What slice S2's aids ask.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct S2Aids {
    pub(crate) room_only: bool,
    pub(crate) count: Option<usize>,
    pub(crate) every: bool,
    /// Seconds after the structure is built that the doors open.
    pub(crate) doors: Option<f32>,
}

/// The aids of their texts (scene, instances, tlas, doors); an unknown text is an error.
pub(crate) fn s2_aids_of(scene: Option<&str>, instances: Option<&str>, tlas: Option<&str>, doors: Option<&str>) -> Result<S2Aids, String> {
    let room_only = match scene.map(str::trim) {
        None | Some("") => false,
        Some("room") => true,
        Some(other) => return Err(format!("{SCENE_AID}={other:?} is not room")),
    };
    let count = match instances.map(str::trim).filter(|t| !t.is_empty()) {
        None => None,
        Some(t) => Some(t.parse::<usize>().ok().filter(|n| *n <= split::MOST_MOVABLES).ok_or_else(|| format!("{INSTANCES_AID}={t:?} is no number of instances up to {}", split::MOST_MOVABLES))?),
    };
    let every = match tlas.map(str::trim) {
        None | Some("") => false,
        Some("every") => true,
        Some(other) => return Err(format!("{TLAS_AID}={other:?} is not every")),
    };
    let doors = match doors.map(str::trim).filter(|t| !t.is_empty()) {
        None => None,
        Some(t) => Some(t.parse::<f32>().ok().filter(|s| s.is_finite() && *s >= 0.0).ok_or_else(|| format!("{DOORS_AID}={t:?} is no number of seconds"))?),
    };
    Ok(S2Aids { room_only, count, every, doors })
}

/// The run's S2 aids, read once (any refused: none of them).
pub(crate) fn s2_aids() -> S2Aids {
    static AIDS: OnceLock<S2Aids> = OnceLock::new();
    *AIDS.get_or_init(|| {
        let var = crate::dev_aids::var;
        s2_aids_of(var(SCENE_AID).as_deref(), var(INSTANCES_AID).as_deref(), var(TLAS_AID).as_deref(), var(DOORS_AID).as_deref()).unwrap_or_else(|why| {
            warn!("rt shadows: {why}; slice S2's aids off");
            S2Aids::default()
        })
    })
}

/// Slice S2's part of the hard arm's first line.
pub(crate) fn s2_line(a: &S2Aids) -> String {
    let mut out = if a.room_only { format!("the bounce light's structure traced as captured ({SCENE_AID}=room)") } else { "the effects' own structure, movables placed where they are".to_string() };
    if let Some(n) = a.count {
        out += &format!(", test aid {INSTANCES_AID}={n}");
    }
    if a.every {
        out += &format!(", test aid {TLAS_AID}=every");
    }
    if let Some(s) = a.doors {
        out += &format!(", test aid {DOORS_AID}={s}");
    }
    out
}

/// Whether the entry's worker takes the room apart for the effects' own structure (slice S2): the
/// hard arm, unless its scene aid asks for the bounce light's structure.
pub(crate) fn wants_parts() -> bool {
    arm() == Arm::Hard && !s2_aids().room_only
}

/// The aid's arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arm {
    Off,
    /// The room bound, the slots resolved and bound, the view's bindings made; nothing traced in
    /// a view (the "on without a trace" arm of the cost comparison).
    Plumb,
    /// The pipeline-cache spike: the NIF main pass traces the one-triangle structure.
    Spike,
    /// Hard shadows of the view's slotted lamps (slice S1b).
    Hard,
}

/// The arm of the aid's text; an unknown text is an error (and the aid off).
pub(crate) fn arm_of(text: Option<&str>) -> Result<Arm, String> {
    match text.map(str::trim) {
        None | Some("" | "0") => Ok(Arm::Off),
        Some("1" | "plumb") => Ok(Arm::Plumb),
        Some("spike") => Ok(Arm::Spike),
        Some("hard") => Ok(Arm::Hard),
        Some(other) => Err(format!("{AID}={other:?} is none of 0, 1, plumb, spike, hard")),
    }
}

/// The run's arm, read once: the aid's where it is set; else the settings' (rt_settings.rs): the
/// hard arm where the lamp shadows row or a look's contact rays want the effects and the bounce
/// light keeps its rooms for them to trace, off otherwise (no hook, nothing added).
pub(crate) fn arm() -> Arm {
    static ARM: OnceLock<Arm> = OnceLock::new();
    *ARM.get_or_init(|| match crate::dev_aids::var(AID) {
        Some(text) => arm_of(Some(&text)).unwrap_or_else(|why| {
            warn!("rt shadows: {why}; off");
            Arm::Off
        }),
        None if crate::rt_settings::effects_wanted() && crate::rtgi_volume::entry::keeps_rooms() => Arm::Hard,
        None => Arm::Off,
    })
}

/// The hard arm's mode at the start: hard where the aid asked for the arm or the lamp shadows row
/// is on; else off, the effects' structure and pass there for a look's contact rays alone (the
/// lamp loop takes nothing of the visibility, no direct ray is traced, ALC keeps its lamps).
pub(crate) fn start_mode() -> Mode {
    start_mode_of(crate::dev_aids::var(AID).is_some(), crate::rt_settings::choice().lamp_shadows)
}

pub(crate) fn start_mode_of(aid: bool, lamp_shadows: bool) -> Mode {
    if aid || lamp_shadows { Mode::Hard } else { Mode::Off }
}

/// A refusal asked for by [`REFUSE_AID`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refuse {
    Rays,
    Limit,
    Room,
}

pub(crate) fn refuse_of(text: Option<&str>) -> Option<Refuse> {
    match text.map(str::trim) {
        Some("rays") => Some(Refuse::Rays),
        Some("limit") => Some(Refuse::Limit),
        Some("room") => Some(Refuse::Room),
        _ => None,
    }
}

/// Whether the world view has the RT bindings in this frame: set by the render world's
/// extraction, read by the spike's check, which counts colours only once they are bound.
#[derive(Resource, Clone, Default)]
pub(crate) struct ViewBound(pub(crate) std::sync::Arc<std::sync::atomic::AtomicBool>);

/// The selected view's main-pass and output sizes as the render world last prepared them (the
/// upscaler's override is the render world's), and how many times they changed: what the spike's
/// check scales its squares by, and how it knows a frame between its asking and its picture had
/// other sizes (a change and its reverse count twice).
#[derive(Resource, Clone, Default)]
pub(crate) struct FrameSizes(pub(crate) std::sync::Arc<std::sync::Mutex<(Option<[UVec2; 2]>, u64)>>);

/// The hard arm's mode, cycled by [`KEY`] at once (no pipeline is made anew: the main pass reads it
/// from the view's uniform).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Mode {
    /// The faithful look: the main pass takes nothing of the visibility, no pass runs, ALC as chosen.
    Off = 0,
    /// Hard ray-traced shadows of the slotted lamps.
    #[default]
    Hard = 1,
    /// The slots' debug view: each slot's visibility as a colour (rt_shadows.wesl).
    Debug = 2,
}

impl Mode {
    /// [`KEY`]'s order: hard, the debug view, off, hard again.
    pub(crate) fn next(self) -> Mode {
        match self {
            Mode::Hard => Mode::Debug,
            Mode::Debug => Mode::Off,
            Mode::Off => Mode::Hard,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Hard => "hard",
            Mode::Debug => "slots' debug view",
        }
    }

    fn of(v: u8) -> Mode {
        match v {
            0 => Mode::Off,
            2 => Mode::Debug,
            _ => Mode::Hard,
        }
    }
}

/// The developer key that cycles [`Mode`] with the hard arm on (a free key in play: F5 is the quick
/// save, F7 the Pip-Boy bounce, F8 the bounce light's modes, F9 the quick load, F10 the developer
/// menu, F12 the screenshot; F6 is bound in the pause menu alone).
pub(crate) const KEY: KeyCode = KeyCode::F6;

/// The mode both worlds read.
#[derive(Resource, Clone)]
pub(crate) struct RtMode(pub(crate) std::sync::Arc<std::sync::atomic::AtomicU8>);

impl Default for RtMode {
    fn default() -> Self {
        RtMode(std::sync::Arc::new(std::sync::atomic::AtomicU8::new(Mode::Hard as u8)))
    }
}

impl RtMode {
    pub(crate) fn get(&self) -> Mode {
        Mode::of(self.0.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn set(&self, m: Mode) {
        self.0.store(m as u8, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether the hard arm's visibility pass is available: it dispatched within the last frames, the
/// shadows act and its pipeline did not fail (render.rs). Only then does ALC leave the slotted lamps.
#[derive(Resource, Clone, Default)]
pub(crate) struct RtActive(pub(crate) std::sync::Arc<std::sync::atomic::AtomicBool>);

/// The interior the last travel asked for (nvf_play `Travel`), for the travel watch's line.
#[derive(Resource, Clone, Default)]
pub(crate) struct AskedCell(pub(crate) std::sync::Arc<std::sync::Mutex<Option<u32>>>);

/// The visit whose effects' structure is built (slice S2; render.rs writes it), for the door aid.
#[derive(Resource, Clone, Default)]
pub(crate) struct ScenePlace(pub(crate) std::sync::Arc<std::sync::Mutex<Option<crate::rtgi_volume::Place>>>);

/// The visit in which the door aid opened its doors and their references (the main world writes
/// them), for the door check.
#[derive(Resource, Clone, Default)]
pub(crate) struct DoorsOpened(pub(crate) std::sync::Arc<std::sync::Mutex<Option<Opened>>>);

/// A visit and the doors the aid opened in it (their references).
pub(crate) type Opened = (crate::rtgi_volume::Place, Vec<u32>);

/// What the two worlds share.
#[derive(Clone, Default)]
pub(crate) struct Shared {
    pub(crate) bound: ViewBound,
    pub(crate) sizes: FrameSizes,
    pub(crate) mode: RtMode,
    pub(crate) active: RtActive,
    pub(crate) asked: AskedCell,
    pub(crate) s2: S2Aids,
    pub(crate) scene_place: ScenePlace,
    pub(crate) opened: DoorsOpened,
}

/// Main world: the interior each travel asks for: every way of travelling (the console's `coc`, the
/// travel aids, doors and load doors, scripts) sends nvf_play's `TravelRequest`, which the loading
/// screen turns into a `Travel` once it is up; the later of the two in a frame wins.
pub(crate) fn asked_cell(mut requests: MessageReader<nvf_play::loading::TravelRequest>, mut travels: MessageReader<nvf_play::Travel>, asked: Res<AskedCell>) {
    let request = requests.read().last().map(|r| r.0.interior);
    let travel = travels.read().last().map(|t| t.interior);
    if let Some(interior) = travel.or(request) {
        *asked.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = interior;
    }
}

/// Main world: the lamps in the view's slots while the hard shadows act on the view (the hard arm,
/// the mode not off, the visibility pass available, [`RtActive`]): ALC draws no map for them
/// (light_shadows.rs); a pass that stops or fails gives them back.
#[derive(Resource, Default, Debug)]
pub(crate) struct RtSlottedLamps(pub(crate) Vec<Entity>);

impl RtSlottedLamps {
    pub(crate) fn contains(&self, e: Entity) -> bool {
        self.0.contains(&e)
    }
}

/// The top-left debug line's words of the RT shadows (render.rs writes them; none outside the hard
/// arm).
static DEBUG_WORDS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub(crate) fn set_debug_words(words: String) {
    let mut w = DEBUG_WORDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if *w != words {
        *w = words;
    }
}

/// The words for the debug line (rtgi_volume/entry.rs `debug_line`); empty outside the hard arm.
pub(crate) fn debug_words() -> String {
    DEBUG_WORDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

/// rt_shadows.wesl, imported by the patched lamp loop as `nvforever::rt_shadows`.
const SHADER: Handle<bevy::shader::Shader> = bevy::asset::uuid_handle!("6d2f4b3e-0a1c-4e57-9b8d-3c5a7e9f1b24");

/// [`KEY`]: the next mode, at once, one line a press.
fn cycle(keys: Option<Res<ButtonInput<KeyCode>>>, mode: Res<RtMode>) {
    if !keys.is_some_and(|k| k.just_pressed(KEY)) {
        return;
    }
    let next = mode.get().next();
    mode.set(next);
    info!("rt shadows: F6: {}", next.name());
}

/// Main world: the slotted lamps ALC leaves alone, from the view's slots while the pass is available
/// (before ALC chooses its lamps, light_shadows.rs `ChooseLamps`).
pub(crate) fn slots_acting(mode: Mode, available: bool) -> bool {
    mode != Mode::Off && available
}

/// Main world, the door aid ([`DOORS_AID`]): its seconds after the visit's effects' structure is
/// built, every drawn door of a DOOR record that opens in place and is closed is opened (nvf_play
/// `Doors::set_open`; a container's or terminal's rig is no door), once a visit; one line says how
/// many, and the visit is told to the door check.
#[allow(clippy::too_many_arguments)]
fn open_doors(
    time: Res<Time<Real>>,
    (scene, opened): (Res<ScenePlace>, Res<DoorsOpened>),
    streamer: Option<Res<crate::world::Streamer>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    world: Option<Res<crate::world::WorldData>>,
    rigs: Query<&crate::doors::DoorRig>,
    doors: Option<ResMut<nvf_play::doors::Doors>>,
    mut waited: Local<Option<(crate::rtgi_volume::Place, f32, bool)>>,
) {
    let Some(after) = s2_aids().doors else { return };
    let here = crate::rtgi_volume::place(streamer.as_deref(), script.as_deref());
    let built = *scene.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(p) = here.filter(|h| built == Some(*h)) else { return };
    let w = waited.get_or_insert((p, 0.0, false));
    if w.0 != p {
        *w = (p, 0.0, false);
    }
    if w.2 {
        return;
    }
    w.1 += time.delta_secs();
    if w.1 < after {
        return;
    }
    w.2 = true;
    let (Some(mut doors), Some(world)) = (doors, world) else { return info!("rt shadows: test aid {DOORS_AID}: no doors' clock or records; nothing opened") };
    let is_door = |r: u32| world.index.placement(world.lo, world.schema, r).and_then(|p| p.base).and_then(|b| fnv_world::placed::base_object(world.lo, world.schema, b)).is_some_and(|b| &b.sig == b"DOOR");
    let (mut ids, mut open, mut others) = (Vec::new(), 0, 0);
    for rig in &rigs {
        if !is_door(rig.form_id) {
            others += 1;
            continue;
        }
        match doors.get(rig.form_id).map(|d| d.motion.closed()) {
            Some(true) if doors.set_open(rig.form_id, true) => ids.push(rig.form_id),
            Some(false) => open += 1,
            _ => {}
        }
    }
    let count = ids.len();
    *opened.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((p, ids));
    info!("rt shadows: test aid {DOORS_AID}: {:08X} visit {}: {count} closed doors opened {after} s after the effects' structure was built ({open} already open; {others} containers' or terminals' rigs left alone)", p.cell, p.travels);
}

fn slotted(mode: Res<RtMode>, active: Res<RtActive>, cams: Query<&choose::RtSlots, crate::fly::WorldCamera>, mut lamps: ResMut<RtSlottedLamps>) {
    let acts = slots_acting(mode.get(), active.0.load(std::sync::atomic::Ordering::Relaxed));
    let now: Vec<Entity> = cams.single().ok().filter(|_| acts).map_or_else(Vec::new, |s| s.0.iter().flatten().copied().collect());
    {
        use crate::lamp_probe::{add, K};
        add(K::SlotRebuilds, 1);
        add(K::SlotChanges, (lamps.0 != now) as u64);
        add(K::SlotLamps, now.len() as u64);
    }
    if lamps.0 != now {
        lamps.0 = now;
    }
}

/// The aid's parts where it is on; nothing at all otherwise. The plumbing and the shadows without
/// the bounce light's kept rooms say why and add nothing.
pub(crate) fn add(app: &mut App) {
    let arm = arm();
    if arm == Arm::Off {
        return;
    }
    if matches!(arm, Arm::Plumb | Arm::Hard) && !crate::rtgi_volume::entry::keeps_rooms() {
        return warn!("rt shadows: off: the plumbing traces the bounce light's room, kept only with the bounce light on (its row, or NVF_PLAY_DEBUG_RTGI_ENTRY=1) and live updates on");
    }
    let refuse = refuse_of(crate::dev_aids::var(REFUSE_AID).as_deref());
    let refused = refuse.map_or(String::new(), |r| format!("; test aid {REFUSE_AID}: refused as {r:?}"));
    let start = start_mode();
    // The developer key (F6) only in a build with the aids.
    let keys = if crate::dev_aids::ON { "; F6 cycles hard, the slots' debug view and off" } else { "" };
    match arm {
        Arm::Hard if crate::dev_aids::var(AID).is_some() => info!("rt shadows: on ({AID}=hard), slice S1b: hard shadows of the view's {} slotted lamps{keys}{refused}; slice S2: {}", choose::K, s2_line(&s2_aids())),
        Arm::Hard if start == Mode::Hard => info!("rt shadows: on (the Ray-traced lamp shadows row), slice S1b: hard shadows of the view's {} slotted lamps{keys}{refused}; slice S2: {}", choose::K, s2_line(&s2_aids())),
        Arm::Hard => info!("rt shadows: on for the bounce light look's contact rays alone (the hard arm, its mode off: no lamp shadows){keys}{refused}; slice S2: {}", s2_line(&s2_aids())),
        Arm::Spike => info!("rt shadows: on ({AID}=spike), slice S1a: the NIF main pass traces a one-triangle structure{refused}"),
        _ => info!("rt shadows: on ({AID}=plumb), slice S1a: the room and the lamp slots bound, nothing traced{refused}"),
    }
    let shared = Shared { s2: if arm == Arm::Hard { s2_aids() } else { S2Aids::default() }, ..Shared::default() };
    shared.mode.set(start);
    app.insert_resource(shared.asked.clone()).add_systems(Update, asked_cell);
    app.insert_resource(shared.bound.clone()).insert_resource(shared.sizes.clone()).add_systems(PostUpdate, choose::slots.after(TransformSystems::Propagate).after(bevy::camera::visibility::VisibilitySystems::UpdateFrusta));
    if arm == Arm::Spike {
        spike::add(app);
    }
    // The hard arm reads the whole module; the spike reads only binding 58's declaration from
    // it (nvf_assets nif_material.wesl imports `nvf_contact_scene`), so it is registered for both:
    // without it the spike's NIF pipelines do not compile ("module not found") and nothing is drawn.
    if matches!(arm, Arm::Hard | Arm::Spike) {
        bevy::asset::load_internal_asset!(app, SHADER, "rt_shadows.wesl", |s, _| bevy::shader::Shader::from_wesl(s, "embedded://nvforever/rt_shadows.wesl"));
    }
    if arm == Arm::Hard {
        app.insert_resource(shared.mode.clone())
            .insert_resource(shared.active.clone())
            .init_resource::<RtSlottedLamps>()
            .insert_resource(shared.scene_place.clone())
            .insert_resource(shared.opened.clone())
            .add_systems(Update, open_doors)
            .add_systems(PostUpdate, slotted.after(choose::slots).before(crate::light_shadows::ChooseLamps));
        // F6, a developer's key: only in a build with the aids.
        if crate::dev_aids::ON {
            app.add_systems(Update, cycle);
        }
    }
    if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
        render::add(render_app, arm, refuse, shared);
    }
}

#[cfg(test)]
mod tests;
