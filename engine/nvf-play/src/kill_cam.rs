//! Kill cameras (docs/design/vats-mode.md §19): when a started marked shot of a
//! VATS-mode run kills its actor, the original's camera shots (CAMS) chosen by its camera
//! paths (CPTH) play, as VATS playback's kill cameras do [documented: GECK wiki CameraShot,
//! "cameras for VATS playback"; the paths and shots are the masters' own].
//!
//! - **When** [design: VATS mode fires its marks in one run (§9)]: from the frame a mark's
//!   attack starts (with pre-shot liveness recorded in `vats_mode` before `combat` runs)
//!   until [`WATCH_AFTER`] game seconds after the mode is off, each started mark's actor is
//!   watched; `update` runs after `dismember::resolve` so same-frame kills and their
//!   dismemberment outcome start the kill camera on that frame, including early-mark kills
//!   whose remaining marks are dropped. While a VATS kill camera plays, VATS mode stays in
//!   `Phase::Firing` until the camera finishes. An actor already dead when its mark starts
//!   is not watched.
//! - **Which** (`fnv_game::camera_paths`): the masters' path tree, its conditions run on
//!   the player with GetVATSValue answering about the last shot, known to be fatal
//!   (`Game::kill_outcome`), and the VATS area functions on [`CameraRoom`] measured here
//!   by rays ([`measure_room`]). The shots the path starts on the hit play in turn
//!   (`camera_paths::hit_shots`).
//! - **A shot**: plays for its Max Time in real seconds, no less than [`SHOT_LEAST`]
//!   [hypothesis: "the max time the camera will playback before switching to the next
//!   camera", GECK wiki CameraShot; with nothing to cut to sooner, the most]; the world's
//!   clock runs at its Global time multiplier, the player's body/weapon/VATS queue scale by
//!   its Player multiplier ([`KillCam::player_scale`]), the target actor's animations scale
//!   by its Target multiplier ([`KillCam::target_scale`]), its `NiCamera` child transform
//!   and horizontal field of view (`CameraModel::camera`, `CameraModel::fov_x`) apply while
//!   it plays, `NO_TRACER` suppresses bullet tracers ([`KillCam::no_tracer`]), and its image
//!   space modifier (MNAM) plays on kill cameras.
//! - **Where the camera is** [hypothesis: the shot models hold no reference frame; this is
//!   the frame in which their cameras stand where the shot names say, a front shot in
//!   front of the target and so on; observed on `simplefronthitl03.nif`, at (−59, −226,
//!   18) for a front hit, and `snipercamhit01.nif`]: the model's sampled camera
//!   (`CameraModel::sample`, composing the animated root with the child `NiCamera` chain,
//!   starting at `0.0` when `START_AT_TIME_ZERO` is set else controller `start_time`), in a
//!   frame centred on the actor the shot is held by (its Location: the target or the
//!   attacker; a projectile counts as the attacker) at its middle (the aim point), with +Y
//!   the level direction from the attacker to the target and +Z up. With Position Follows
//!   Location the frame follows the actor, else it stays where it was when the shot began.
//!   The camera looks at its Target actor's middle, moved Target % Between Actors of the
//!   way to the other actor, followed while Rotation Follows Target is set, else as at the
//!   start; the model's own rotation is added as a sway (its turn since its first key).
//!   With Don't Follow Bone set, the bone-specific hit-location focus offset (`focus`) is
//!   dropped so the camera anchors on the actor's center while still honoring Position
//!   Follows Location and Rotation Follows Target. A First Person Camera shot
//!   leaves the view where it is. The camera is kept in front of what lies between the look
//!   point and it: the world, not the actors ([`ray_filter`]; the rays took the actors' own
//!   capsules for walls until 2026-11-10, the player's too, so a camera behind the attacker
//!   was pulled to just in front of them: a view of the weapon and nothing of the attacker
//!   [observed: the fork owner's playtest, "close up of the weapons and not of the target and
//!   the player"], and the room measured about them was their capsule's width).
//! - **The player's and target's own speed** [documented: GECK wiki CameraShot, "Player
//!   Multiplier: how fast the player moves in comparison to the modified global time";
//!   observed: the masters' shooting shots slow the world to about an eighth and give the
//!   player 8 to 10 times that, so the attacker moves at about its own speed in a world that
//!   crawls]: while a shot plays the player's body, its weapon's cycle and VATS mode's
//!   marks go at the shot's Player multiplier times the world's clock
//!   ([`KillCam::player_scale`], no faster than [`PLAYER_FASTEST`] of real time), and the
//!   target actor's animations go at its Target multiplier times the world's clock
//!   ([`KillCam::target_scale`], when `time_target > 0.0`).
//! - While it plays the view counts as a third-person one (`PlayerControl::cinematic`):
//!   the player's body is drawn and the first-person arms are not.
//! - It ends early when the player dies, a menu opens or the game is not playing.
//! - **Only the last enemy** [owner's playtest request #1035; design: the original plays
//!   one on any killing VATS shot, hypothesis; combat is not a parity target]: with the
//!   settings page's Kill camera at Last enemy (the default, [`KillCamSetting`]), a kill
//!   that leaves another living actor in combat with the player ([`enemies_in_combat`],
//!   the player's IsInCombat rule: an actor in a combat state, Alert, Combat or Lost, with
//!   the player on its target or alert list) shows none, and the view stays the player's.
//!   Every kill shows one whoever is left; Off never shows one (#1037).
//! - **While it plays** (#1034, #1036) [design]: the HUD, the crosshair and the corner
//!   and quest notices are hidden (`hud::gather`, `reticle::draw`, the tile HUD,
//!   `corner_messages`, `quest_messages`; the notices wait, as under a message box), and
//!   the gameplay controls are held: the keys and buttons read through
//!   `bindings::ControlInput` other than Menu Mode, Wait, Quick Save and Quick Load (so
//!   the game can still be paused or a menu opened, which ends the camera), the mouse and
//!   stick look (`player::mouse_look`, the look test aid), the weapon wheel, and what the
//!   frame asked of the character: moving, jumping, the trigger, aiming, reload and ammo
//!   swap ([`hold_input`], which the test aids that stand in for the keys go through). A
//!   fire button held when it starts must be pressed again after it (the trigger needs a
//!   fresh press, `control::read_controls`).
//!
//! - **The classic style's attack cameras** (docs/design/vats-classic.md §8): while the
//!   classic style plays its queue, each attack asks for the path's shots started by Shoot
//!   and, but for the last attack (whose kill is this module's own camera), by Hit after
//!   ([`VatsMode::camera_ask`]). They play as a kill camera's do, for [`attack_length`]
//!   each. The attack leaves a moment into its Shoot camera and is seen in it: the last
//!   Shoot shot stays until the attack is out whole (`VatsMode::attack_out`: a burst's
//!   rounds, a throw's wind-up) and [`SHOOT_AFTER`] more, no longer than
//!   [`SHOOT_PATIENCE`]; the next attack waits for the cameras
//!   (`vats_mode::classic_cameras`). Their lines start `vats camera:`.
//! - **Where an attack's camera stands** [design: #6909]: when the chosen path provides a
//!   `CAMS` shot with a loadable NIF model (and without `FIRST_PERSON_CAMERA`), the attack
//!   plays that `CAMS` NIF model (`show.angle = None`), using the shot's own camera chain
//!   and field of view while keeping image space modifiers off for attacks (they would start
//!   again with every attack). `FIRST_PERSON_CAMERA` shots keep the eye's own view. When a
//!   path names no Shoot shot ([`own_shot`]) or a shot's model fails to load, the camera
//!   falls back cleanly to one of the three fallback angles ([`Angle::CYCLE`], [`angle_spot`]),
//!   cycling after [`ANGLE_DWELL`] real seconds on the roomier side. Between two attacks'
//!   cameras the last view (either the last placed `CAMS` camera transform/FOV or the
//!   fallback angle) lingers briefly ([`ANGLE_LINGER`]) so first-person arms do not flash
//!   in between shots. The kill camera keeps the masters' shots and their models.
//!
//! Log lines: `kill camera: <name> <ref> killed by the last mark: path <EDID> (<FormID>),
//! shots <EDID>, …` when it starts (or `kill camera: <ref> killed by the last mark: no
//! camera path chosen`), `kill camera: skipped, <n> enemies still in combat (…)` or `kill
//! camera: off in the settings` for a kill that shows none, `kill camera: shot <k> of <n>
//! <EDID>: …` for each shot, and `kill camera: done (…), input held <n> frames` when it
//! ends; at exit `kill camera summary: <n> shown, <n> skipped, <n> off`.

use crate::control::PlayerControl;
use crate::player::MoveIntent;
use crate::phys::PhysState;
use crate::player::Player;
use crate::script::ScriptState;
use crate::vats_mode::{CamStage, Phase, VatsMode};
use crate::{space, PlayState, PlayerCamera};
use bevy::prelude::*;
use fnv_game::camera_paths::{self, CameraShotDef, ShotAction, ShotActor, DONT_FOLLOW_BONE, FIRST_PERSON_CAMERA, NO_TRACER, POSITION_FOLLOWS_LOCATION, ROTATION_FOLLOWS_TARGET, START_AT_TIME_ZERO};
use fnv_game::vats::{CameraRoom, VatsShot, VATS_ACTION_KILL_CAM};
use fnv_sim::FormId;
use nvf_assets::camera_shot::CameraModel;
use nvf_assets::model::ModelCtx;
use std::sync::Arc;

/// Game seconds after VATS mode is off that started marks' actors are still watched (a
/// shot still in flight) [design].
pub const WATCH_AFTER: f32 = 2.0;
/// The least real seconds a shot plays [design].
pub const SHOT_LEAST: f32 = 0.5;
/// The most real seconds a shot plays [design: no shot of the masters asks for more than
/// 10].
pub const SHOT_MOST: f32 = 10.0;
/// How far the room about the actors is measured, units [design: past the largest
/// distance the masters' paths compare with, 320, observed].
pub const ROOM_REACH: f32 = fnv_game::vats::AREA_REACH;
/// The camera keeps this far in front of what it would go into, units [design].
pub const WALL_MARGIN: f32 = 8.0;
/// The slowest the world's clock is taken [design].
pub const SLOWEST: f32 = 0.02;

/// A shot playing.
struct Playing {
    def: CameraShotDef,
    model: Option<Arc<CameraModel>>,
    /// Real seconds it has played, and for how long it plays.
    real: f32,
    length: f32,
    /// Real seconds since the attack it shows was out whole (an attack's Shoot shot).
    out_for: f32,
    /// The frame's origin and +Y when it began (game space), the look point then, and the
    /// model's first turn.
    origin: Vec3,
    forward: Vec3,
    look: Vec3,
    first_turn: Quat,
    /// The image space modifier it applied.
    imod: Option<FormId>,
}

/// What a show is: a kill's camera, or one stage of a classic attack's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Kill,
    Attack(CamStage),
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Kill => "kill camera",
            Kind::Attack(_) => "vats camera",
        }
    }
}

/// The most real seconds a shot of an attack's camera plays before the attack leaves
/// (Shoot) and after it (Hit) [design: the original cuts on the attack's own events, which
/// the shots' Min and Max Time only bound; these keep a queue of several attacks moving].
pub const ATTACK_SHOOT_MOST: f32 = 1.2;
pub const ATTACK_HIT_MOST: f32 = 1.8;
/// An attack's last Shoot shot stays this many real seconds after the attack has left
/// whole, and no shot of it longer than [`SHOOT_PATIENCE`] in all [design].
pub const SHOOT_AFTER: f32 = 0.45;
pub const SHOOT_PATIENCE: f32 = 8.0;
/// The player is no faster than this share of real time under a shot's Player time
/// multiplier [design: the masters' shots come to 0.5 to 1.1 but for a few].
pub const PLAYER_FASTEST: f32 = 1.1;

/// Safe horizontal field of view bounds (degrees) applied when a `CAMS` NIF model specifies
/// `CameraModel::fov_x` [design: #6909].
pub const SHOT_FOV_X_MIN: f32 = 15.0;
pub const SHOT_FOV_X_MAX: f32 = 120.0;

/// The classic style's hit cameras and the kill camera (both styles, the owner's wish)
/// hold their last shot this many real seconds longer [design: the fork owner
/// 2026-11-10, "increase duration of the vats shooting/kill slowmo camera by 2 seconds",
/// and for Dead Eye "port all the fixes we put in vats into deadeye also"].
pub const CLASSIC_HOLD: f32 = 2.0;
/// The kill camera holds its last shot this many real seconds longer still [design: the
/// fork owner 2026-11-10, "extend the vats kill/slowmo camera by 1 second"].
pub const KILL_HOLD: f32 = 1.0;

/// Convert a `CAMS` NIF horizontal field of view (degrees across 4:3, clamped to
/// [`SHOT_FOV_X_MIN`]..=[`SHOT_FOV_X_MAX`]) to Bevy's vertical field of view (radians)
/// using the game's 4:3 Hor+ convention (`free_cam::vertical_fov`).
pub fn shot_vertical_fov(fov_x_deg: f32) -> f32 {
    crate::free_cam::vertical_fov(fov_x_deg.clamp(SHOT_FOV_X_MIN, SHOT_FOV_X_MAX))
}

/// Where an attack's camera stands (the module's notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Angle {
    /// Behind the attacker's shoulder: the attacker and the target both in the frame.
    Both,
    /// The eye's own view.
    FirstPerson,
    /// By the target, on the attacker's side of it: the target alone.
    Target,
}

impl Angle {
    /// The order the angles come in. Each shows the target, so a kill is always seen.
    pub const CYCLE: [Angle; 3] = [Angle::Both, Angle::Target, Angle::FirstPerson];

    fn name(self) -> &'static str {
        match self {
            Angle::Both => "both in the frame",
            Angle::FirstPerson => "first person",
            Angle::Target => "the target alone",
        }
    }
}

/// An angle stays for this many real seconds of camera within one stay's attacks before
/// the next takes over, and holds the view this long between two attacks' cameras
/// [design].
pub const ANGLE_DWELL: f32 = 6.0;
pub const ANGLE_LINGER: f32 = 0.25;

/// Where the camera of `angle` stands and where it looks (game space), on `side` of the
/// line from the attacker to the target (1 its right, -1 its left); `None` for the eye's
/// own view. `attacker` and `target` are the actors' middles, `chest` the attacker's look
/// point. Units: a person stands some 128 high [design, by eye]:
/// - both: 105 behind the attacker's middle, 42 to the side and 32 up, looking a fifth of
///   the way from the target back to the attacker;
/// - the target alone: on the attacker's side of the target, 35 degrees off the line (70
///   with the two nearer than 180, where there is no room between them), a little over
///   half their distance away, no nearer than 110 and no further than 240, 18 up.
pub fn angle_spot(angle: Angle, side: f32, attacker: Vec3, chest: Vec3, target: Vec3) -> Option<(Vec3, Vec3)> {
    let forward = level_forward(attacker, target);
    let right = forward.cross(Vec3::Z);
    match angle {
        Angle::FirstPerson => None,
        Angle::Both => Some((attacker - forward * 105.0 + right * side * 42.0 + Vec3::Z * 32.0, target + (chest - target) * 0.2)),
        Angle::Target => {
            let apart = Vec3::new(target.x - attacker.x, target.y - attacker.y, 0.0).length();
            let off = if apart < 180.0 { 70.0_f32 } else { 35.0_f32 }.to_radians();
            let away = (apart * 0.55).clamp(110.0, 240.0);
            Some((target + (right * side * off.sin() - forward * off.cos()) * away + Vec3::Z * 18.0, target))
        }
    }
}

/// The side with more room for `angle`'s camera: the left only where the right is cut
/// shorter by what stands in the way.
fn roomier_side(phys: &mut PhysState, angle: Angle, attacker: Vec3, chest: Vec3, target: Vec3) -> f32 {
    let mut kept = |side: f32| match angle_spot(angle, side, attacker, chest, target) {
        Some((want, look)) => (clear(phys, look, want) - look).length() / (want - look).length().max(1e-3),
        None => 1.0,
    };
    let (right, left) = (kept(1.0), kept(-1.0));
    if left > right + 0.05 {
        -1.0
    } else {
        1.0
    }
}

/// NVForever's own shot for an attack whose path names none: the clocks and the length
/// of the masters' common shooting shots [observed: `CamDefaultShoot…`, the world at about
/// an eighth, the player eight times that, 0.4 to 1.5 s].
pub fn own_shot() -> CameraShotDef {
    CameraShotDef {
        model: None,
        action: ShotAction::Shoot,
        location: ShotActor::Attacker,
        target: ShotActor::Target,
        flags: POSITION_FOLLOWS_LOCATION | ROTATION_FOLLOWS_TARGET,
        time_player: 8.0,
        time_target: 1.0,
        time_global: 0.12,
        max_time: 1.5,
        min_time: 0.6,
        target_pct: 0.0,
        imod: None,
    }
}

/// What holds the camera view between two attacks' cameras.
#[derive(Debug, Clone, Copy)]
enum LingerView {
    Angle { angle: Angle, side: f32, target: FormId },
    Placed { transform: Transform, fov: Option<f32> },
}

/// The view that holds the camera between two attacks' cameras.
#[derive(Debug, Clone, Copy)]
struct Linger {
    view: LingerView,
    left: f32,
}

impl Linger {
    fn is_cinematic(self) -> bool {
        match self.view {
            LingerView::Angle { angle, .. } => angle != Angle::FirstPerson,
            LingerView::Placed { .. } => true,
        }
    }
}

/// How long a shot of an attack's camera plays, real seconds: its Min Time when it has
/// one (bounded above by Max Time when both are set), else its Max Time, within
/// [`SHOT_LEAST`] and the stage's most; `Fly` shots use [`shot_length`] (bounded by
/// `max_time`) and cut early once the tracked projectile impacts.
pub fn attack_length(def: &CameraShotDef, stage: CamStage) -> f32 {
    let most = match stage {
        CamStage::Shoot => ATTACK_SHOOT_MOST,
        CamStage::Fly => return shot_length(def),
        CamStage::Hit => ATTACK_HIT_MOST,
    };
    let min = def.min_time.max(0.0);
    let max = def.max_time.max(0.0);
    let asked = match (min > 0.0, max > 0.0) {
        (true, true) => min.min(max),
        (true, false) => min,
        (false, true) => max,
        (false, false) => SHOT_LEAST,
    };
    asked.clamp(SHOT_LEAST, most)
}

/// A camera's place for its target closes this share of the way to where the target is
/// in each of these real seconds (1 - 1/e), and goes there at once when that is further
/// than [`FOLLOW_JUMP`] units (a target put somewhere else) [design].
pub const FOLLOW_SECONDS: f32 = 0.1;
pub const FOLLOW_JUMP: f32 = 200.0;

/// A kill camera under way.
struct Show {
    kind: Kind,
    target: FormId,
    shots: Vec<FormId>,
    next: usize,
    playing: Option<Playing>,
    real: f32,
    /// Frames in which [`hold_input`] struck something the player asked for.
    held: u32,
    /// An attack's camera: its angle and side ([`angle_spot`]).
    angle: Option<(Angle, f32)>,
    /// The shot played when the path names none ([`own_shot`]).
    fallback: Option<CameraShotDef>,
    /// Where its target is for the camera: [`middle`], followed smoothly
    /// ([`FOLLOW_SECONDS`]). The camera stays about that place when the target cannot
    /// be found, not about the attacker.
    seen: Option<Vec3>,
    /// Up (+) or down from the actor's middle the camera looks, game units: the part a
    /// kill struck under the player's Focus on the Hit Location tweak ([`part_rise`]).
    focus: f32,
    /// How the target's drawn place moved while it played (the log, [`TargetMoved`]).
    moved: TargetMoved,
    /// Whether this attack show is the first mark's Shoot stage (for fallback angle cycling
    /// when no `CAMS` model loads).
    first_attack: bool,
    /// Last placed camera transform and active `CAMS` `fov_x` (degrees) for a model-driven
    /// shot, carried into [`LingerView::Placed`] when an attack camera ends.
    last_placed: Option<(Transform, Option<f32>)>,
    /// Combat projectile id tracked for `ShotActor::Projectile` and `CamStage::Fly`.
    projectile: Option<u64>,
    /// Last known `(position, forward_unit_dir)` of `projectile` (game space), kept after
    /// impact so `ShotActor::Projectile` shots stay near the impact instead of snapping.
    last_projectile: Option<(Vec3, Vec3)>,
}

/// How far above (+) or below the actor's middle the part with condition `code` is, game
/// units [design: a person's head, chest and legs from the aim point].
pub fn part_rise(code: Option<u16>) -> f32 {
    match code {
        Some(25 | 31) => 22.0,
        Some(29 | 30) => -38.0,
        _ => 0.0,
    }
}

/// A kill camera's target counts as moving at this speed of its ragdoll's heaviest body,
/// game units a second (`TargetMoved::still`) [design: well over a resting corpse's creep].
const STILL_SPEED: f32 = 5.0;

/// How a kill camera's target was drawn while it played, frame by frame (the `kill
/// camera:` lines at its end and in the frame after it): whether the slowed corpse moved
/// all along, never stood still while its ragdoll was awake, and never jumped.
#[derive(Debug, Clone, Copy, Default)]
struct TargetMoved {
    /// Its drawn place last frame.
    last: Option<Vec3>,
    /// Units along its drawn path, the most in one frame, frames counted.
    path: f32,
    most: f32,
    frames: u32,
    /// Frames its drawn place did not move while its ragdoll's heaviest body went at
    /// [`STILL_SPEED`] or faster: a body that should move but stood (a freeze).
    still: u32,
    /// The world's steps when it was first seen.
    steps_at: u64,
}

impl TargetMoved {
    /// This frame's drawn place; `moving`: its ragdoll is in the world, awake, and its
    /// heaviest body goes at [`STILL_SPEED`] or faster.
    fn frame(&mut self, at: Vec3, moving: bool, steps: u64) {
        match self.last {
            Some(was) => {
                let d = was.distance(at);
                self.path += d;
                self.most = self.most.max(d);
                self.frames += 1;
                self.still += u32::from(moving && d == 0.0);
            }
            None => self.steps_at = steps,
        }
        self.last = Some(at);
    }
}

/// A started mark's actor being watched.
struct Watch {
    serial: u64,
    shot: VatsShot,
    /// Game seconds since VATS mode went off (while it is on, 0).
    since_off: f32,
}

#[derive(Resource, Default)]
pub struct KillCam {
    watches: Vec<Watch>,
    /// Highest `VatsMode` watch serial already registered, so a mark whose target dies on
    /// the same frame it starts is consumed once and never re-registered.
    watched_serial: u64,
    show: Option<Show>,
    /// Kill cameras shown, and kills that showed none (others in combat; the setting
    /// off), for the exit report.
    shown: u32,
    skipped: u32,
    off: u32,
    /// The last attack-camera request seen (`VatsMode::camera_ask`'s serial), the
    /// `(serial, path)` chosen at `Shoot` for reuse across `Fly`/`Hit`, and the attack
    /// cameras shown.
    asked: u64,
    last_attack_path: Option<(u64, FormId)>,
    attacks: u32,
    /// The attacks' angle now (its place in [`Angle::CYCLE`]) and side, the real seconds
    /// of camera it has had in this stay, and what holds the view between two cameras.
    angle: Option<usize>,
    angle_side: f32,
    angle_for: f32,
    linger: Option<Linger>,
    /// Game seconds before a kill outside VATS mode may play a camera again (the
    /// player's Kill Camera Outside V.A.T.S. tweak).
    outside_wait: f32,
    /// A kill camera's target just after it ended, and its drawn place in the camera's last
    /// frame: the next frame logs how far it moved as the clock came back.
    after: Option<(FormId, Vec3)>,
    /// The vertical field of view (radians) on `PlayerCamera` underneath a `CAMS` shot's
    /// `fov_x` override, and the vertical field of view this module last wrote (paired like
    /// `DialogueZoom` so `aim_zoom`, `dialogue_zoom` and `free_cam` read [`Self::underlying`]).
    saved_fov: Option<f32>,
    applied_fov: Option<f32>,
}

/// When kill cameras play: the settings page's Kill camera (`kill-camera` in
/// NVForever.ini) [owner's playtest requests #1035, #1037].
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KillCamSetting {
    /// Only for a kill that leaves no other actor in combat with the player.
    #[default]
    LastEnemy,
    /// For every VATS kill.
    EveryKill,
    /// Never.
    Off,
}

impl KillCamSetting {
    pub const ALL: [KillCamSetting; 3] = [KillCamSetting::LastEnemy, KillCamSetting::EveryKill, KillCamSetting::Off];

    pub fn name(self) -> &'static str {
        match self {
            KillCamSetting::LastEnemy => "Last enemy",
            KillCamSetting::EveryKill => "Every kill",
            KillCamSetting::Off => "Off",
        }
    }

    /// The setting of this name, any case.
    pub fn by_name(name: &str) -> Option<KillCamSetting> {
        KillCamSetting::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }
}

fn setting_pick(w: &mut World, name: &str) -> bool {
    match KillCamSetting::by_name(name) {
        Some(s) => {
            *w.resource_mut::<KillCamSetting>() = s;
            true
        }
        None => false,
    }
}

/// The living actors other than `killed` in combat with the player: in a combat state
/// (Alert, Combat, Lost) with the player on their target or alert list, as the player's
/// IsInCombat counts them (`fnv_game::awareness::is_in_combat`).
pub fn enemies_in_combat(g: &fnv_game::Game, killed: FormId) -> Vec<FormId> {
    let player = FormId::PLAYER_REF;
    g.awareness
        .actors
        .iter()
        .filter(|(id, a)| **id != killed && **id != player && a.state.in_combat() && (a.targets.contains_key(&player) || a.alarms.iter().any(|x| x.owner == player)))
        .map(|(id, _)| *id)
        .filter(|id| !g.is_dead(*id))
        .collect()
}

impl KillCam {
    /// A kill camera has the view.
    pub fn active(&self) -> bool {
        self.show.is_some()
    }

    /// The newest attack-camera request seen: `vats_mode` waits until its own is.
    pub fn handled(&self) -> u64 {
        self.asked
    }

    /// A kill camera (not a classic VATS attack camera) is playing.
    pub fn kill_playing(&self) -> bool {
        self.show.as_ref().is_some_and(|s| matches!(s.kind, Kind::Kill))
    }

    /// An attack's camera is playing.
    pub fn attack_playing(&self) -> bool {
        self.show.as_ref().is_some_and(|s| matches!(s.kind, Kind::Attack(_)))
    }

    /// The `(serial, path)` chosen for the most recent classic attack `Shoot` stage so
    /// `vats_mode::classic_cameras` can reuse the same `CPTH` path for `Fly` and `Hit`.
    pub fn last_attack_path(&self) -> Option<(u64, FormId)> {
        self.last_attack_path
    }

    #[cfg(test)]
    pub(crate) fn set_test_attack_path(&mut self, serial: u64, path: FormId) {
        self.last_attack_path = Some((serial, path));
    }

    #[cfg(test)]
    pub(crate) fn set_test_handled(&mut self, serial: u64) {
        self.asked = serial;
    }

    #[cfg(test)]
    pub(crate) fn test_with_kill_show() -> Self {
        Self {
            show: Some(Show {
                kind: Kind::Kill,
                target: FormId(0x1234),
                shots: Vec::new(),
                next: 0,
                playing: None,
                real: 0.0,
                held: 0,
                angle: None,
                fallback: None,
                seen: None,
                focus: 0.0,
                moved: TargetMoved::default(),
                first_attack: false,
                last_placed: None,
                projectile: None,
                last_projectile: None,
            }),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn clear_test_show(&mut self) {
        self.show = None;
    }

    #[cfg(test)]
    pub(crate) fn test_with_attack_show() -> Self {
        Self {
            show: Some(Show {
                kind: Kind::Attack(CamStage::Shoot),
                target: FormId(0x1234),
                shots: Vec::new(),
                next: 0,
                playing: None,
                real: 0.0,
                held: 0,
                angle: None,
                fallback: None,
                seen: None,
                focus: 0.0,
                moved: TargetMoved::default(),
                first_attack: false,
                last_placed: None,
                projectile: None,
                last_projectile: None,
            }),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn test_with_player_scale(kill: bool, time_global: f32, time_player: f32) -> Self {
        let mut def = own_shot();
        def.time_global = time_global;
        def.time_player = time_player;
        Self {
            show: Some(Show {
                kind: if kill { Kind::Kill } else { Kind::Attack(CamStage::Shoot) },
                target: FormId(0x1234),
                shots: Vec::new(),
                next: 0,
                playing: Some(Playing {
                    def,
                    model: None,
                    real: 0.0,
                    length: 1.0,
                    out_for: 0.0,
                    origin: Vec3::ZERO,
                    forward: Vec3::Y,
                    look: Vec3::Y,
                    first_turn: Quat::IDENTITY,
                    imod: None,
                }),
                real: 0.0,
                held: 0,
                angle: None,
                fallback: None,
                seen: None,
                focus: 0.0,
                moved: TargetMoved::default(),
                first_attack: false,
                last_placed: None,
                projectile: None,
                last_projectile: None,
            }),
            ..Self::default()
        }
    }

    /// The vertical field of view underneath `fov` (radians): `fov` itself unless this
    /// module wrote a `CAMS` shot's `fov_x` over it. `aim_zoom`, `dialogue_zoom` and
    /// `free_cam` go by this so a shot's FOV never replaces the player's base FOV.
    pub fn underlying(&self, fov: f32) -> f32 {
        match (self.applied_fov, self.saved_fov) {
            (Some(a), Some(b)) if a == fov => b,
            _ => fov,
        }
    }

    /// Whether the currently playing `CAMS` shot suppresses bullet tracers (`NO_TRACER`).
    pub fn no_tracer(&self) -> bool {
        self.show.as_ref().and_then(|s| s.playing.as_ref()).is_some_and(|p| p.def.has(NO_TRACER))
    }

    /// The world clock's speed it asks for (`script::time_multiplier`): the playing
    /// shot's Global time multiplier, else 1.
    pub fn time_scale(&self) -> Option<f32> {
        let p = self.show.as_ref()?.playing.as_ref()?;
        Some(if p.def.time_global > 0.0 { p.def.time_global.clamp(SLOWEST, 1.0) } else { 1.0 })
    }

    /// How much faster than the world's clock the player goes while the playing shot
    /// plays (the module's notes): its Player time multiplier, held to [`PLAYER_FASTEST`]
    /// of real time.
    pub fn player_scale(&self) -> Option<f32> {
        let world = self.time_scale()?;
        let p = self.show.as_ref()?.playing.as_ref()?;
        Some(player_scale_of(p.def.time_player, world))
    }

    /// The playing shot's target actor and its animation speed relative to the world's
    /// slowed clock (`CAMS` `time_target`), held to [`PLAYER_FASTEST`] of real time like
    /// [`Self::player_scale`]; `None` when no shot plays or `time_target <= 0.0`.
    pub fn target_scale(&self) -> Option<(FormId, f32)> {
        let world = self.time_scale()?;
        let show = self.show.as_ref()?;
        let p = show.playing.as_ref()?;
        if p.def.time_target <= 0.0 {
            return None;
        }
        Some((show.target, player_scale_of(p.def.time_target, world)))
    }
}

/// The player's speed against a world slowed to `world` under a shot's Player time
/// multiplier `asked` (absent or 0: the world's own).
pub fn player_scale_of(asked: f32, world: f32) -> f32 {
    let asked = if asked > 0.0 { asked } else { 1.0 };
    asked.min(PLAYER_FASTEST / world.max(SLOWEST)).max(0.01)
}

/// How long a shot plays, real seconds.
pub fn shot_length(def: &CameraShotDef) -> f32 {
    def.max_time.max(def.min_time).clamp(SHOT_LEAST, SHOT_MOST)
}

/// The level unit direction from `from` to `to` (game space); +Y when they stand one
/// over the other.
pub fn level_forward(from: Vec3, to: Vec3) -> Vec3 {
    let d = Vec3::new(to.x - from.x, to.y - from.y, 0.0);
    if d.length_squared() < 1e-6 {
        Vec3::Y
    } else {
        d.normalize()
    }
}

/// A point of the shot's frame (+Y `forward`, +Z up, about `origin`) in game space.
pub fn in_frame(origin: Vec3, forward: Vec3, p: Vec3) -> Vec3 {
    let right = forward.cross(Vec3::Z);
    origin + right * p.x + forward * p.y + Vec3::Z * p.z
}

/// The four sides of the line from the attacker to the target, level: right, left, back,
/// front (the order of [`CameraRoom`]).
pub fn sides(forward: Vec3) -> [Vec3; 4] {
    let right = forward.cross(Vec3::Z);
    [right, -right, -forward, forward]
}

/// What the camera's rays see: the world. No actor's capsule, hit volume or ragdoll (the
/// module's notes), nothing that moves, no trigger or zone.
fn ray_filter() -> fnv_phys::Filter {
    fnv_phys::Filter {
        exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()),
        no_dynamic: true,
        no_actors: true,
        ..Default::default()
    }
}

/// How far the way is free from `from` along `dir`, up to [`ROOM_REACH`].
fn free(phys: &mut PhysState, from: Vec3, dir: Vec3) -> f32 {
    phys.ray(from.to_array(), dir.to_array(), ROOM_REACH, ray_filter()).map_or(ROOM_REACH, |h| h.distance)
}

/// The room about the attacker and the target for the VATS area functions.
fn measure_room(phys: &mut PhysState, attacker: Vec3, target: Vec3) -> CameraRoom {
    let s = sides(level_forward(attacker, target));
    CameraRoom { area_free: s.map(|d| free(phys, attacker, d)), target_visible: s.map(|d| free(phys, target, d)) }
}

/// `want`, or short of it in front of what lies between `from` and it (game space).
fn clear(phys: &mut PhysState, from: Vec3, want: Vec3) -> Vec3 {
    let d = want - from;
    let len = d.length();
    if len < 1e-3 {
        return want;
    }
    match phys.ray(from.to_array(), (d / len).to_array(), len + WALL_MARGIN, ray_filter()) {
        Some(h) => from + d / len * (h.distance - WALL_MARGIN).clamp(0.0, len),
        None => want,
    }
}

/// The player's middle (game space): halfway from the feet to the eye.
fn player_middle(p: &Player) -> Vec3 {
    (Vec3::from_array(p.feet) + Vec3::from_array(p.eye())) * 0.5
}

/// Where a camera that looks at the player looks: this share of the way from the feet to
/// the eye, the upper chest [design: the masters' shots that look at the attacker stand at
/// about the height of its face (`playerfacecam01.nif`, `snipercamshoot02.nif`, 38 to 50
/// units above the middle) [observed]; aimed at the middle they showed the body from the
/// neck down, the fork owner's playtest build 2026-11-10].
pub const PLAYER_LOOK_HEIGHT: f32 = 0.85;

fn player_look(p: &Player) -> Vec3 {
    let (feet, eye) = (Vec3::from_array(p.feet), Vec3::from_array(p.eye()));
    feet + (eye - feet) * PLAYER_LOOK_HEIGHT
}

/// An actor's middle (game space), the player's for the player: its hit volume's aim
/// point, and for a corpse, which has none once its ragdoll is in the world
/// (`crate::hitvol`), its ragdoll's centre. Without the second a kill camera lost its
/// target a frame after the kill and stood about the attacker instead, the room about
/// the two measured as none [observed: the fork owner's playtest 2026-11-10, "the kill
/// camera still shows/rotates around the player character and not the target/killed
/// NPC"; the run's log, `room right/left/back/front 0/0/0/0`].
fn middle(phys: &PhysState, player: &Player, actor: FormId) -> Option<Vec3> {
    if actor.0 == 0 {
        return None;
    }
    if actor == FormId::PLAYER_REF {
        return Some(player_middle(player));
    }
    // The corpse as drawn between the last two physics steps (`fnv_phys::drawn`): under
    // the slowed clock a step comes every few frames, and the view would follow the
    // stepped centre in jumps [hypothesis: not compared in play].
    phys.world
        .actor_aim_point(actor.0)
        .or_else(|| phys.world.drawn_ragdoll_center(actor.0, phys.draw_alpha()))
        .or_else(|| phys.world.ref_collision_middle(actor.0))
        .map(Vec3::from_array)
}

/// Resolve the tracked projectile's `(position, forward_unit_dir)` in game space,
/// caching the latest pose while in flight and falling back to it after impact.
fn projectile_pose(show: &mut Show, combat: Option<&crate::combat::Combat>) -> Option<(Vec3, Vec3)> {
    let id = show.projectile?;
    if let Some((pos, dir)) = combat.and_then(|c| c.projectile_pose(id)) {
        let p = Vec3::from_array(pos);
        let d = Vec3::from_array(dir);
        let d = if d.length_squared() > 1e-6 { d.normalize() } else { Vec3::Y };
        if p.is_finite() && d.is_finite() {
            show.last_projectile = Some((p, d));
            return Some((p, d));
        }
    }
    show.last_projectile
}

/// Watch started VATS marks, start and run the kill camera.
#[allow(clippy::too_many_arguments)]
fn update(
    (real, virt): (Res<Time<Real>>, Res<Time<Virtual>>),
    state: Res<State<PlayState>>,
    (vats, combat): (Res<VatsMode>, Option<Res<crate::combat::Combat>>),
    mut cam: ResMut<KillCam>,
    (mut script, mut sim): (Option<ResMut<ScriptState>>, Option<ResMut<crate::sim::SimState>>),
    mut phys: ResMut<PhysState>,
    player: Res<Player>,
    mut control: ResMut<PlayerControl>,
    mut models: ModelCtx,
    setting: Option<Res<KillCamSetting>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    (tweaks, place): (Option<Res<crate::tweaks::TweakSettings>>, crate::script::ScriptPlace),
) {
    let setting = setting.map_or_else(KillCamSetting::default, |s| *s);
    // The player's tweak: a right click ends the camera [design: docs/design/tweaks.md;
    // the plugin also uses Tab, which opens the Pip-Boy here].
    let skip_key = tweaks.as_ref().is_some_and(|t| t.kill_cam_exit_key) && mouse.is_some_and(|m| m.just_pressed(MouseButton::Right));
    let cam = &mut *cam;
    let itr_before = itr_playing_target(cam);
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let playing = *state.get() == PlayState::Playing;
    let player_dead = rt.game.is_dead(FormId::PLAYER_REF);
    // The frame after a kill camera: how far its target's drawn place moved as the clock
    // came back (`TargetMoved`; a jump would show here).
    if let Some((target, was)) = cam.after.take() {
        if let Some(at) = middle(&phys, &player, target) {
            info!("kill camera: in the frame after it the target's drawn place moved {:.1} units (the clock at {:.2})", was.distance(at), virt.relative_speed());
        }
    }
    // No kill camera has the view: none, or an attack's, which a kill's takes over. (The
    // last attack leaves a moment into its own camera, so a near target dies while that
    // still plays; waiting for it to end, the target was dead before it was watched and
    // no kill camera came [observed: a run of 2026-11-10, a dog killed by the last of two
    // marks 0.07 s after the shot, no `kill camera:` line].)
    let free = !matches!(cam.show.as_ref().map(|s| s.kind), Some(Kind::Kill));
    // Register every started mark whose target was alive before `combat` ran (so early
    // marks whose remaining marks get dropped, and same-frame kills resolved before this
    // system runs, both trigger deterministically).
    if vats.phase == Phase::Marking {
        cam.watches.clear();
    } else {
        for (serial, shot) in vats.watched_shots(&player) {
            if serial > cam.watched_serial {
                cam.watched_serial = serial;
                if let Some(w) = cam.watches.iter_mut().find(|w| w.shot.target == shot.target) {
                    w.serial = serial;
                    w.shot = shot;
                    w.since_off = 0.0;
                } else {
                    cam.watches.push(Watch { serial, shot, since_off: 0.0 });
                }
            } else if let Some(w) = cam.watches.iter_mut().find(|w| w.serial == serial) {
                w.shot = shot;
                w.since_off = 0.0;
            }
        }
        if vats.phase == Phase::Off {
            let dt = virt.delta_secs();
            for w in &mut cam.watches {
                w.since_off += dt;
            }
            cam.watches.retain(|w| w.since_off <= WATCH_AFTER);
        }
    }
    // The player's kills outside VATS mode: one may have its own kill camera under the
    // player's tweak, choosing `*KC` paths (`GetVATSValue(6, 18)`) and waiting
    // `fKillCameraCooldown` after each camera that actually plays
    // [observed: FalloutNV.esm fKillCameraCooldown 20; design: docs/design/tweaks.md, #6910].
    let outside: Vec<(FormId, FormId, Option<u16>)> = crate::combat::PLAYER_KILLS.lock().map(|mut k| std::mem::take(&mut *k)).unwrap_or_default();
    cam.outside_wait = (cam.outside_wait - virt.delta_secs()).max(0.0);
    let outside_shot = tweaks.as_ref().filter(|t| t.kill_cam_outside_vats).and_then(|_| {
        if vats.phase != Phase::Off || !cam.watches.is_empty() || !free || cam.outside_wait > 0.0 || !playing || player_dead {
            return None;
        }
        let &(target, weapon, condition) = outside.last()?;
        let at = middle(&phys, &player, target)?;
        let eye = player_middle(&player);
        Some(VatsShot { weapon, target, distance: f64::from(eye.distance(at)), condition, success: true, height: f64::from(at.z - player.feet[2]), action: VATS_ACTION_KILL_CAM })
    });
    // A kill: drain dead watched targets; whether the setting and the fight leave room for
    // a camera. Any extra watched kill that dies on the same frame or while a kill camera
    // is already playing is counted as skipped so exit summaries do not undercount.
    let mut dead_shots: Vec<VatsShot> = Vec::new();
    cam.watches.retain(|w| {
        if rt.game.is_dead(w.shot.target) {
            dead_shots.push(w.shot);
            false
        } else {
            true
        }
    });
    let (mut killed, is_outside) = if free {
        let picked = dead_shots.pop();
        if !dead_shots.is_empty() {
            cam.skipped += dead_shots.len() as u32;
            info!("kill camera: skipped {} additional kill(s), another kill took the camera", dead_shots.len());
        }
        let is_outside = picked.is_none() && outside_shot.is_some();
        (picked.or(outside_shot), is_outside)
    } else {
        if !dead_shots.is_empty() {
            cam.skipped += dead_shots.len() as u32;
            info!("kill camera: skipped {} kill(s), a kill camera is already playing", dead_shots.len());
        }
        (None, false)
    };
    if let Some(shot) = killed {
        let others = enemies_in_combat(&rt.game, shot.target);
        let skip = match setting {
            KillCamSetting::Off => {
                info!("kill camera: off in the settings");
                cam.off += 1;
                true
            }
            KillCamSetting::LastEnemy if !others.is_empty() => {
                let names: Vec<String> = others.iter().map(|o| format!("{} {o}", rt.game.data.name(*o))).collect();
                info!("kill camera: skipped, {} enemies still in combat ({})", others.len(), names.join(", "));
                cam.skipped += 1;
                true
            }
            _ => false,
        };
        // The player's tweak plays the camera only by chance [design: docs/design/tweaks.md].
        let chance = tweaks.as_ref().map_or(1.0, |t| t.kill_cam_chance);
        let skip = skip || (chance < 1.0 && {
            use rand_core::RngCore;
            (rt.game.rng.next_u32() as f32 / u32::MAX as f32) >= chance
        });
        if skip {
            killed = None;
        }
    }
    // Choose the path.
    if let Some(shot) = killed {
        let name = rt.game.data.name(shot.target);
        let attacker = player_middle(&player);
        let room = match middle(&phys, &player, shot.target) {
            Some(t) => measure_room(&mut phys, attacker, t),
            None => CameraRoom::default(),
        };
        let outcome = rt.game.kill_outcome(shot.target);
        let path = pick_camera_path(rt, sim.as_deref_mut(), VatsShot { success: true, ..shot }, outcome, room);
        let shots = path.and_then(|p| rt.game.data.camera_paths.get(&p)).map(|p| camera_paths::hit_shots(p, &rt.game.data.camera_shots)).unwrap_or_default();
        match path.filter(|_| !shots.is_empty()) {
            Some(p) => {
                if is_outside {
                    cam.outside_wait = sim.as_deref().map_or(&rt.game.world, |s| &s.world).setting_f32("fKillCameraCooldown").unwrap_or(20.0).max(0.0);
                    // The path and its parents up to its root: which branch VATS Action 18 took.
                    let chain: Vec<String> = std::iter::successors(Some(p), |q| rt.game.data.camera_paths.get(q).and_then(|d| d.parent)).take(8).map(|q| rt.game.data.name(q)).collect();
                    info!("kill camera: a kill outside VATS mode (tweak), VATS Action 18: path {}; the next waits {:.0} s (fKillCameraCooldown)", chain.join(" < "), cam.outside_wait);
                }
                let names: Vec<String> = shots.iter().map(|s| rt.game.data.name(*s)).collect();
                info!(
                    "kill camera: {name} {} killed by the last mark: path {} ({p}), shots {}; room right/left/back/front {:.0}/{:.0}/{:.0}/{:.0}, target seen {:.0}/{:.0}/{:.0}/{:.0}{}",
                    shot.target,
                    rt.game.data.name(p),
                    names.join(", "),
                    room.area_free[0],
                    room.area_free[1],
                    room.area_free[2],
                    room.area_free[3],
                    room.target_visible[0],
                    room.target_visible[1],
                    room.target_visible[2],
                    room.target_visible[3],
                    if outcome.dismember || outcome.explode { ", a part is gone" } else { "" }
                );
                // An attack's camera still playing gives way to it.
                if let Some(m) = cam.show.take().and_then(|s| s.playing).and_then(|p| p.imod) {
                    rt.game.remove_image_modifier(m);
                }
                cam.linger = None;
                // The player's Focus on the Hit Location tweak [design: docs/design/tweaks.md].
                let focus = if tweaks.as_ref().is_some_and(|t| t.kill_cam_hit_location) { part_rise(shot.condition) } else { 0.0 };
                cam.show = Some(Show { kind: Kind::Kill, target: shot.target, shots, next: 0, playing: None, real: 0.0, held: 0, angle: None, fallback: None, seen: None, focus, moved: TargetMoved::default(), first_attack: false, last_placed: None, projectile: vats.active_projectile(), last_projectile: None });
                cam.shown += 1;
            }
            None => info!("kill camera: {} killed by the last mark: no camera path chosen", shot.target),
        }
    }
    // A classic attack's camera (module notes): asked once per stage by its serial.
    if let Some((serial, ask)) = vats.camera_ask().filter(|(serial, _)| *serial != cam.asked) {
        cam.asked = serial;
        if ask.stage == CamStage::Shoot {
            cam.last_attack_path = None;
        }
        if cam.show.is_none() && playing && !player_dead {
            let attacker = player_middle(&player);
            let world_target = middle(&phys, &player, ask.shot.target);
            let target_pos = world_target.or_else(|| vats.mark_point(ask.mark).map(Vec3::from_array));
            let room = match target_pos {
                Some(t) => measure_room(&mut phys, attacker, t),
                None => CameraRoom::default(),
            };
            let action = match ask.stage {
                CamStage::Shoot => ShotAction::Shoot,
                CamStage::Fly => ShotAction::Fly,
                CamStage::Hit => ShotAction::Hit,
            };
            let path = match ask.path {
                Some(p) => Some(p),
                None => {
                    let required = (!ask.outcome.stranger).then_some(action);
                    pick_camera_path_for_action(rt, sim.as_deref_mut(), ask.shot, ask.outcome, room, required)
                }
            };
            if ask.stage == CamStage::Shoot && !ask.outcome.stranger {
                cam.last_attack_path = path.map(|p| (serial, p));
            }
            let shots = if ask.stage == CamStage::Fly && ask.projectile.is_none() {
                Vec::new()
            } else if ask.outcome.stranger {
                let by_action = path
                    .and_then(|pid| rt.game.data.camera_paths.get(&pid))
                    .map(|p| camera_paths::action_shots(p, &rt.game.data.camera_shots, action))
                    .unwrap_or_default();
                if !by_action.is_empty() {
                    by_action
                } else if let Some(pid) = path {
                    let same_without_stranger = pick_camera_path(
                        rt,
                        sim.as_deref_mut(),
                        ask.shot,
                        fnv_game::vats::VatsOutcome { stranger: false, ..ask.outcome },
                        room,
                    ) == Some(pid);
                    if same_without_stranger {
                        debug!(
                            "vats camera: stranger on {}: path {} ({pid}) is not stranger-specific; playing no shot",
                            ask.shot.target,
                            rt.game.data.name(pid)
                        );
                        Vec::new()
                    } else {
                        rt.game
                            .data
                            .camera_paths
                            .get(&pid)
                            .map(|p| p.shots.iter().copied().filter(|id| rt.game.data.camera_shots.contains_key(id)).collect())
                            .unwrap_or_default()
                    }
                } else {
                    Vec::new()
                }
            } else {
                path.and_then(|p| rt.game.data.camera_paths.get(&p))
                    .map(|p| camera_paths::action_shots(p, &rt.game.data.camera_shots, action))
                    .unwrap_or_default()
            };
            // An attack is always shown as it leaves; Fly, Hit, and Stranger cameras play
            // only where the path has a shot for that.
            let fallback = (shots.is_empty() && ask.stage == CamStage::Shoot && !ask.outcome.stranger).then(own_shot);
            if shots.is_empty() && fallback.is_none() {
                debug!("vats camera: attack {} on {}, {:?}: no path with such a shot", ask.mark + 1, ask.shot.target, ask.stage);
            } else {
                let first_attack = ask.mark == 0 && ask.stage == CamStage::Shoot;
                let names: Vec<String> = shots.iter().map(|s| rt.game.data.name(*s)).collect();
                let first_def = shots.first().and_then(|s| fnv_extender::nvse_jg5::camera_shot(&rt.game, *s));
                let first_fp = first_def.is_some_and(|d| d.has(FIRST_PERSON_CAMERA));
                let first_has_model = !first_fp
                    && first_def
                        .and_then(|d| d.model.as_deref())
                        .filter(|m| !m.is_empty())
                        .and_then(|m| models.camera_model(&format!("meshes\\{m}")))
                        .is_some();
                let pre_angle = if !first_fp && !first_has_model {
                    let target = target_pos.unwrap_or(attacker);
                    if first_attack || cam.angle.is_none() || (ask.stage == CamStage::Shoot && cam.angle_for >= ANGLE_DWELL) {
                        let at = cam.angle.map_or(0, |i| (i + 1) % Angle::CYCLE.len());
                        (cam.angle, cam.angle_for) = (Some(at), 0.0);
                        cam.angle_side = roomier_side(&mut phys, Angle::CYCLE[at], attacker, player_look(&player), target);
                    }
                    Some((Angle::CYCLE[cam.angle.unwrap_or(0)], cam.angle_side))
                } else {
                    None
                };
                let angle_label = match pre_angle {
                    Some((angle, side)) => format!(
                        "{}{}",
                        angle.name(),
                        match (angle, side < 0.0) {
                            (Angle::FirstPerson, _) => "",
                            (_, true) => ", from the left",
                            (_, false) => ", from the right",
                        }
                    ),
                    None if first_fp => "first person".to_string(),
                    None => "camera model".to_string(),
                };
                info!(
                    "vats camera: attack {} on {} {}, {:?}: angle {angle_label}; {}",
                    ask.mark + 1,
                    rt.game.data.name(ask.shot.target),
                    ask.shot.target,
                    ask.stage,
                    match path.filter(|_| !shots.is_empty()) {
                        Some(p) => format!("path {} ({p}), shots {}", rt.game.data.name(p), names.join(", ")),
                        None => "no path with such a shot, NVForever's own clocks".to_string(),
                    }
                );
                cam.show = Some(Show {
                    kind: Kind::Attack(ask.stage),
                    target: ask.shot.target,
                    shots,
                    next: 0,
                    playing: None,
                    real: 0.0,
                    held: 0,
                    angle: pre_angle,
                    fallback,
                    seen: if world_target.is_none() { target_pos } else { None },
                    focus: 0.0,
                    moved: TargetMoved::default(),
                    first_attack: first_attack && pre_angle.is_none(),
                    last_placed: None,
                    projectile: ask.projectile.or_else(|| vats.active_projectile()),
                    last_projectile: None,
                });
                if ask.stage == CamStage::Shoot {
                    cam.attacks += 1;
                }
            }
        }
    }
    // Between two attacks' cameras the last view holds the camera.
    if cam.show.is_some() {
        cam.linger = None;
    } else if let Some(l) = cam.linger.as_mut() {
        l.left -= real.delta_secs();
        if l.left <= 0.0 || vats.phase != Phase::Firing || !playing {
            cam.linger = None;
        }
    }
    let Some(show) = cam.show.as_mut() else {
        control.cinematic = cam.linger.is_some_and(Linger::is_cinematic);
        return;
    };
    // The place the camera is held about and looks at follows the target smoothly: a
    // corpse's place is its ragdoll's, which moves a physics step at a time while the
    // picture is drawn every frame, and a camera hung on it shook with every step
    // [observed: the fork owner's playtest 2026-11-10, "the kill camera jitters a lot"].
    // The player's tweak: once the target is dead the camera stops following it, held
    // where it last saw it alive [design: docs/design/tweaks.md].
    let frozen = show.seen.is_some()
        && tweaks.as_ref().is_some_and(|t| t.vats_stop_following_dead)
        && rt.game.is_dead(show.target);
    if let Some(at) = middle(&phys, &player, show.target).filter(|_| !frozen) {
        if show.kind == Kind::Kill {
            let id = show.target.0;
            let moving = !phys.world.ragdoll_asleep(id) && phys.world.ragdoll_center_speed(id).is_some_and(|v| v >= STILL_SPEED);
            show.moved.frame(at, moving, phys.world.steps());
        }
        show.seen = Some(match show.seen {
            Some(was) if was.distance(at) <= FOLLOW_JUMP => was.lerp(at, 1.0 - (-real.delta_secs().min(0.25) / FOLLOW_SECONDS).exp()),
            _ => at,
        });
    }
    // Keep tracked projectile pose fresh while in flight so ShotActor::Projectile stays
    // anchored on it and retains its impact position once it lands.
    if matches!(show.kind, Kind::Attack(_)) && show.projectile.is_none() {
        show.projectile = vats.active_projectile();
    }
    let proj_in_flight = show.projectile.is_some_and(|id| combat.as_deref().and_then(|c| c.projectile_pose(id)).is_some());
    let _ = projectile_pose(show, combat.as_deref());
    // Cut short.
    let stop = if player_dead {
        Some("the player died")
    } else if !playing {
        Some("a menu opened")
    } else if skip_key {
        Some("the player skipped it")
    } else if matches!(show.kind, Kind::Attack(_)) && vats.phase != Phase::Firing {
        Some("the attacks stopped")
    } else {
        None
    };
    let label = show.kind.label();
    let dt = if virt.is_paused() { 0.0 } else { real.delta_secs() };
    show.real += dt;
    if show.angle.is_some() {
        cam.angle_for += dt;
    }
    // An attack's last Shoot shot shows the attack: it stays until that is out.
    let shows_attack = show.kind == Kind::Attack(CamStage::Shoot) && show.next >= show.shots.len();
    let shows_fly = show.kind == Kind::Attack(CamStage::Fly);
    let finished = match (&mut show.playing, stop) {
        (_, Some(_)) => true,
        (Some(p), None) if shows_attack => {
            p.real += dt;
            if vats.attack_out() {
                p.out_for += dt;
            }
            (p.real >= p.length && p.out_for >= SHOOT_AFTER) || p.real >= SHOOT_PATIENCE
        }
        (Some(p), None) if shows_fly => {
            p.real += dt;
            let floor = p.def.min_time.clamp(0.0, 0.25);
            (!proj_in_flight && p.real >= floor) || p.real >= p.length
        }
        (Some(p), None) => {
            p.real += dt;
            p.real >= p.length
        }
        (None, None) => true,
    };
    if finished {
        if let Some(p) = show.playing.take() {
            if let Some(m) = p.imod {
                rt.game.remove_image_modifier(m);
            }
        }
        let next = show.shots.get(show.next).copied().filter(|_| stop.is_none() && !(shows_fly && show.next > 0 && !proj_in_flight));
        // A shot a script changed (SetCameraShot…, `nvse_jg5`) plays as changed.
        let next = next.and_then(|s| fnv_extender::nvse_jg5::camera_shot(&rt.game, s).map(|d| (Some(s), d.clone()))).or_else(|| show.fallback.take().filter(|_| stop.is_none()).map(|d| (None, d)));
        match next {
            Some((s, def)) => {
                show.next += 1;
                show.last_placed = None;
                let attacker = player_middle(&player);
                let target_center = show.seen.or_else(|| middle(&phys, &player, show.target)).unwrap_or(attacker);
                let target = target_point(target_center, show.focus, &def);
                let first_person = def.has(FIRST_PERSON_CAMERA);
                // Play the shot's CAMS NIF model for both kill cameras and classic VATS
                // attacks whenever the shot is not FIRST_PERSON_CAMERA and has a loadable
                // model; fall back to Angle::CYCLE only for attacks with no loaded model.
                let model = if first_person {
                    None
                } else {
                    def.model.as_deref().filter(|m| !m.is_empty()).and_then(|m| models.camera_model(&format!("meshes\\{m}")))
                };
                show.angle = match show.kind {
                    Kind::Attack(stage) if !first_person && model.is_none() => {
                        if let Some(existing) = show.angle {
                            Some(existing)
                        } else {
                            let advance = show.first_attack || cam.angle.is_none() || (stage == CamStage::Shoot && cam.angle_for >= ANGLE_DWELL);
                            show.first_attack = false;
                            if advance {
                                let at = cam.angle.map_or(0, |i| (i + 1) % Angle::CYCLE.len());
                                (cam.angle, cam.angle_for) = (Some(at), 0.0);
                                cam.angle_side = roomier_side(&mut phys, Angle::CYCLE[at], attacker, player_look(&player), target_center);
                            }
                            Some((Angle::CYCLE[cam.angle.unwrap_or(0)], cam.angle_side))
                        }
                    }
                    _ => None,
                };
                let proj = projectile_pose(show, combat.as_deref());
                let proj_pos = proj.map(|(p, _)| p);
                let forward = match (def.location, proj) {
                    (ShotActor::Projectile, Some((_, dir))) => {
                        let flat = Vec3::new(dir.x, dir.y, 0.0);
                        if flat.length_squared() > 1e-6 { flat.normalize() } else { level_forward(attacker, target) }
                    }
                    _ => level_forward(attacker, target),
                };
                let origin = match def.location {
                    ShotActor::Target => target,
                    ShotActor::Projectile => proj_pos.unwrap_or(attacker),
                    ShotActor::Attacker => attacker,
                };
                let look = look_point(&def, player_look(&player), target, proj_pos);
                let start_at_zero = def.has(START_AT_TIME_ZERO);
                let (from, first_turn) = model.as_ref().map_or((Vec3::ZERO, Quat::IDENTITY), |m| m.sample(0.0, start_at_zero));
                let imod = def.imod.filter(|_| show.kind == Kind::Kill);
                if let Some(m) = imod {
                    rt.game.apply_image_modifier(m);
                }
                let length = match show.kind {
                    Kind::Kill => shot_length(&def),
                    Kind::Attack(stage) => attack_length(&def, stage),
                };
                // The classic style holds the last shot of a hit's camera and of the kill
                // camera longer ([`CLASSIC_HOLD`]), the kill camera's longer still
                // ([`KILL_HOLD`]).
                let last = show.next >= show.shots.len();
                let length = match show.kind {
                    Kind::Kill if last => length + CLASSIC_HOLD + KILL_HOLD,
                    Kind::Attack(CamStage::Hit) if last => length + CLASSIC_HOLD,
                    _ => length,
                };
                let world = if def.time_global > 0.0 { def.time_global.clamp(SLOWEST, 1.0) } else { 1.0 };
                info!(
                    "{label}: shot {} of {} {}: {}, held by the {:?} from {:.0}/{:.0}/{:.0} (right/ahead/up), looking at the {:?}, {length:.1} s at world speed {world:.2}, the player at {:.2} of real time{}",
                    show.next,
                    show.shots.len().max(1),
                    s.map_or_else(|| "NVForever's own".to_string(), |s| rt.game.data.name(s)),
                    match (&model, first_person, show.angle) {
                        (_, _, Some((angle, _))) => format!("angle {}", angle.name()),
                        (_, true, _) => "first person".to_string(),
                        (Some(_), _, _) => def.model.clone().unwrap_or_default(),
                        (None, _, _) => format!("{} not loaded, the view stays", def.model.clone().unwrap_or_default()),
                    },
                    def.location,
                    from.x,
                    from.y,
                    from.z,
                    def.target,
                    world * player_scale_of(def.time_player, world),
                    imod.map_or_else(String::new, |m| format!(", image space modifier {}", rt.game.data.name(m))),
                );
                show.playing = Some(Playing { def, model, real: 0.0, length, out_for: 0.0, origin, forward, look, first_turn, imod });
            }
            None => {
                info!("{label}: done ({:.1} s{}), input held {} frames", show.real, stop.map_or_else(String::new, |w| format!("; {w}")), show.held);
                if show.kind == Kind::Kill {
                    let m = show.moved;
                    info!(
                        "kill camera: the target's drawn place moved {:.0} units over {} frames and {} physics steps, at most {:.1} units in a frame; {} frames it stood still while its body went at {STILL_SPEED:.0} units/s or more",
                        m.path,
                        m.frames,
                        phys.world.steps().saturating_sub(m.steps_at),
                        m.most,
                        m.still
                    );
                    cam.after = m.last.map(|at| (show.target, at));
                }
                let linger = if stop.is_none() && matches!(show.kind, Kind::Attack(_)) {
                    match show.angle {
                        Some((angle, side)) => Some(Linger { view: LingerView::Angle { angle, side, target: show.target }, left: ANGLE_LINGER }),
                        None => show.last_placed.map(|(transform, fov)| Linger { view: LingerView::Placed { transform, fov }, left: ANGLE_LINGER }),
                    }
                } else {
                    None
                };
                cam.show = None;
                cam.linger = linger;
            }
        }
    }
    control.cinematic = match cam.show.as_ref() {
        Some(s) => s.playing.as_ref().is_some_and(|p| match s.angle {
            Some((angle, _)) => angle != Angle::FirstPerson,
            None => p.model.is_some(),
        }),
        None => cam.linger.is_some_and(Linger::is_cinematic),
    };
    if let Some(sim) = sim.as_deref_mut() {
        tell_itr_killcam(rt, sim, place.reach(&mut phys), itr_before, itr_playing_target(cam));
    }
}

/// Choose a camera path against the simulation's live world when available (`with_world`),
/// so world-reading CPTH conditions (`GetDistance`, `IsInInterior`, `GetVATSValue`
/// `TargetIs`/`TargetInList` on dynamic refs) see real positions, cells and bases.
fn pick_camera_path(
    rt: &mut crate::script::Runtime,
    sim: Option<&mut crate::sim::SimState>,
    shot: VatsShot,
    outcome: fnv_game::vats::VatsOutcome,
    room: CameraRoom,
) -> Option<FormId> {
    pick_camera_path_for_action(rt, sim, shot, outcome, room, None)
}

fn pick_camera_path_for_action(
    rt: &mut crate::script::Runtime,
    sim: Option<&mut crate::sim::SimState>,
    shot: VatsShot,
    outcome: fnv_game::vats::VatsOutcome,
    room: CameraRoom,
    required: Option<ShotAction>,
) -> Option<FormId> {
    match sim {
        Some(sim) => crate::script::with_world(rt, sim, |rt| rt.game.pick_camera_path_for_action(shot, outcome, room, required)),
        None => rt.game.pick_camera_path_for_action(shot, outcome, room, required),
    }
}

fn itr_playing_target(cam: &KillCam) -> Option<FormId> {
    cam.show.as_ref().filter(|show| show.kind == Kind::Kill && show.playing.is_some()).map(|show| show.target)
}

fn tell_itr_killcam(
    rt: &mut crate::script::Runtime,
    sim: &mut crate::sim::SimState,
    reach: Option<crate::script::WorldReach<'_>>,
    before: Option<FormId>,
    after: Option<FormId>,
) {
    let Some((key, event)) = camera_paths::itr_killcam_event(before, after) else { return };
    if !rt.game.handled(key) {
        return;
    }
    let args = after.map_or_else(Vec::new, |target| vec![fnv_script::vm::XVal::Ref(target.0)]);
    crate::script::with_script_world(rt, sim, reach, |rt| rt.game.dispatch_event(event, args, None));
}

#[cfg(test)]
#[path = "kill_cam/itr_killcam_tests.rs"]
mod itr_killcam_tests;

/// The target's point for a shot (game space): actor center plus the hit-location bone
/// focus rise (`focus`), or actor center alone when `DONT_FOLLOW_BONE` is set.
fn target_point(base: Vec3, focus: f32, def: &CameraShotDef) -> Vec3 {
    if def.has(DONT_FOLLOW_BONE) {
        base
    } else {
        base + Vec3::new(0.0, 0.0, focus)
    }
}

/// Where a shot looks (game space): its Target actor's point (`attacker`, `target`, or
/// `projectile`, falling back to `attacker` when no projectile pose is available), moved
/// Target % Between Actors of the way to the other actor's.
pub fn look_point(def: &CameraShotDef, attacker: Vec3, target: Vec3, projectile: Option<Vec3>) -> Vec3 {
    let (base, other) = match def.target {
        ShotActor::Target => (target, attacker),
        ShotActor::Projectile => (projectile.unwrap_or(attacker), target),
        ShotActor::Attacker => (attacker, target),
    };
    base + (other - base) * (def.target_pct / 100.0).clamp(0.0, 1.0)
}

/// Apply the active `CAMS` shot's horizontal FOV onto `proj`, or restore the saved
/// underlying FOV once the shot (and any placed linger) ends or switches to an angle or
/// first-person shot.
fn apply_shot_fov(cam: &mut KillCam, mut proj: Mut<Projection>, want_fov_x: Option<f32>) {
    let Projection::Perspective(p) = &*proj else { return };
    let current = p.fov;
    match want_fov_x {
        Some(fov_x) => {
            if cam.applied_fov != Some(current) {
                cam.saved_fov = Some(current);
            }
            let want = shot_vertical_fov(fov_x);
            if cam.applied_fov != Some(want) {
                info!("camera shot: the model's field of view, {fov_x:.0} degrees across (held to {:.0}; {:.1} high)", fov_x.clamp(SHOT_FOV_X_MIN, SHOT_FOV_X_MAX), want.to_degrees());
            }
            if current != want {
                if let Projection::Perspective(p) = &mut *proj {
                    p.fov = want;
                }
            }
            cam.applied_fov = Some(want);
        }
        None => {
            if let Some(applied) = cam.applied_fov.take() {
                if let Some(saved) = cam.saved_fov.take() {
                    if current == applied && current != saved {
                        if let Projection::Perspective(p) = &mut *proj {
                            p.fov = saved;
                        }
                    }
                }
            } else {
                cam.saved_fov = None;
            }
        }
    }
}

/// Put the camera where the playing shot holds it, and apply/restore any `CAMS` `fov_x`.
fn place(
    mut cam: ResMut<KillCam>,
    player: Res<Player>,
    mut phys: ResMut<PhysState>,
    combat: Option<Res<crate::combat::Combat>>,
    mut cams: Query<(&mut Transform, Option<&mut Projection>), With<PlayerCamera>>,
) {
    let Ok((mut t, proj)) = cams.single_mut() else { return };
    let cam = &mut *cam;
    let want_fov_x = match cam.show.as_ref() {
        Some(s) => s
            .angle
            .is_none()
            .then_some(s)
            .and_then(|s| s.playing.as_ref())
            .and_then(|p| p.model.as_ref())
            .and_then(|m| m.fov_x)
            .filter(|f| f.is_finite()),
        None => match cam.linger.map(|l| l.view) {
            Some(LingerView::Placed { fov, .. }) => fov.filter(|f| f.is_finite()),
            _ => None,
        },
    };
    if let Some(proj) = proj {
        apply_shot_fov(cam, proj, want_fov_x);
    }
    let attacker = player_middle(&player);
    // An attack's fallback camera at its angle, or the view that holds between two attacks.
    let angled = match cam.show.as_ref() {
        Some(show) => show.angle.filter(|_| show.playing.is_some()).map(|(angle, side)| (angle, side, show.target, show.seen)),
        None => match cam.linger.map(|l| l.view) {
            Some(LingerView::Angle { angle, side, target }) => Some((angle, side, target, None)),
            Some(LingerView::Placed { transform, .. }) => {
                if transform.translation.is_finite() && transform.rotation.is_finite() {
                    *t = transform;
                }
                return;
            }
            None => None,
        },
    };
    if let Some((angle, side, who, seen)) = angled {
        let target = seen.or_else(|| middle(&phys, &player, who)).unwrap_or(attacker);
        let Some((want, look)) = angle_spot(angle, side, attacker, player_look(&player), target) else { return };
        let eye = clear(&mut phys, look, want);
        let (from, to) = (space::to_bevy(eye.to_array()), space::to_bevy(look.to_array()));
        if (to - from).length_squared() > 1e-4 && from.is_finite() && to.is_finite() {
            *t = Transform::from_translation(from).looking_at(to, Vec3::Y);
        }
        return;
    }
    let Some(show) = cam.show.as_mut() else { return };
    let proj = projectile_pose(show, combat.as_deref());
    let proj_pos = proj.map(|(p, _)| p);
    let Some(p) = show.playing.as_ref() else { return };
    let Some(model) = p.model.as_ref() else { return };
    let target_center = show.seen.or_else(|| middle(&phys, &player, show.target)).unwrap_or(attacker);
    // `POSITION_FOLLOWS_LOCATION` and `ROTATION_FOLLOWS_TARGET` control position/look
    // tracking as normal; `DONT_FOLLOW_BONE` drops only the hit-location bone focus rise
    // so the camera anchors on actor center instead of the struck bone offset.
    let target = target_point(target_center, show.focus, &p.def);
    let (origin, forward) = if p.def.has(POSITION_FOLLOWS_LOCATION) {
        match p.def.location {
            ShotActor::Target => (target, p.forward),
            ShotActor::Projectile => {
                let o = proj_pos.unwrap_or(attacker);
                let f = proj
                    .map(|(_, dir)| Vec3::new(dir.x, dir.y, 0.0))
                    .filter(|v| v.length_squared() > 1e-6)
                    .map_or(p.forward, Vec3::normalize);
                (o, f)
            }
            ShotActor::Attacker => (attacker, p.forward),
        }
    } else {
        (p.origin, p.forward)
    };
    let look = if p.def.has(ROTATION_FOLLOWS_TARGET) { look_point(&p.def, player_look(&player), target, proj_pos) } else { p.look };
    let (at, turn) = model.sample(p.real, p.def.has(START_AT_TIME_ZERO));
    let want = in_frame(origin, forward, at);
    let eye = clear(&mut phys, look, want);
    // The model's sway: its turn since its first key, about the frame's axes.
    let sway = turn * p.first_turn.inverse();
    let (axis, angle) = sway.to_axis_angle();
    let frame_axis = in_frame(Vec3::ZERO, forward, axis);
    let sway_bevy = if angle.abs() > 1e-5 && frame_axis.length_squared() > 1e-8 { Quat::from_axis_angle(space::to_bevy(frame_axis.to_array()).normalize(), angle) } else { Quat::IDENTITY };
    let from = space::to_bevy(eye.to_array());
    let to = space::to_bevy(look.to_array());
    if (to - from).length_squared() < 1e-4 {
        return;
    }
    let base = Transform::from_translation(from).looking_at(to, Vec3::Y);
    let out = Transform { translation: from, rotation: (sway_bevy * base.rotation).normalize(), scale: Vec3::ONE };
    if out.translation.is_finite() && out.rotation.is_finite() {
        *t = out;
        show.last_placed = Some((out, want_fov_x));
    }
}

/// The player's tweak: walking and running stay the player's while the camera plays
/// [design: docs/design/tweaks.md].
static MOVE_DURING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set by the Tweaks tab.
pub fn set_move_during(on: bool) {
    MOVE_DURING.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Walking and running are left to the player while the camera plays (the tweak).
pub fn move_during() -> bool {
    MOVE_DURING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Strike from what the frame asked of the character (the keys, held already by
/// `bindings::ControlInput`, and the test aids that stand in for them) what a playing
/// kill camera holds (module notes): moving, jumping, the trigger, aiming, reload and
/// ammo swap. After `control::enforce_locks`, before `vats_mode::VatsReadKeys` and
/// anything else acts on it.
pub fn hold_input(mut cam: ResMut<KillCam>, mut intent: ResMut<MoveIntent>, mut control: ResMut<PlayerControl>) {
    let Some(show) = cam.show.as_mut() else { return };
    let (mut i, mut c) = (*intent, *control);
    if move_during() {
        i.jump = false;
    } else {
        (i.forward, i.right, i.jump) = (0.0, 0.0, false);
    }
    // The trigger is held back, not let go: a Use still held when the camera ends fires
    // (#9034).
    c.suspend_trigger();
    (c.aiming, c.reload, c.ammo_swap, c.ready_held) = (false, false, false, None);
    if (i, c) != (*intent, *control) {
        show.held += 1;
    }
    intent.set_if_neq(i);
    control.set_if_neq(c);
}

fn report(mut exit: MessageReader<AppExit>, cam: Res<KillCam>) {
    if exit.read().last().is_none() {
        return;
    }
    info!("kill camera summary: {} shown, {} skipped, {} off", cam.shown, cam.skipped, cam.off);
    if cam.attacks > 0 {
        info!("vats camera summary: {} attack cameras shown", cam.attacks);
    }
}

impl KillCam {
    #[cfg(test)]
    pub(crate) fn set_test_attack(&mut self) {
        self.show = Some(Show {
            kind: Kind::Attack(CamStage::Shoot),
            target: FormId(0x1234),
            shots: Vec::new(),
            next: 0,
            playing: None,
            real: 0.0,
            held: 0,
            angle: None,
            fallback: None,
            seen: None,
            focus: 0.0,
            moved: TargetMoved::default(),
            first_attack: false,
            last_placed: None,
            projectile: None,
            last_projectile: None,
        });
    }

    #[cfg(test)]
    pub(crate) fn test_held(&self) -> Option<u32> {
        self.show.as_ref().map(|s| s.held)
    }
}

/// System set for [`place`] in `PostUpdate`, so downstream camera projection modifiers
/// (such as split-screen `put_on`) run after `CAMS` `fov_x` is applied or restored.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct KillCamPlace;

pub struct KillCamPlugin;

impl Plugin for KillCamPlugin {
    fn build(&self, app: &mut App) {
        crate::player::MoveStep::KillCamHold.configure(app);
        app.init_resource::<KillCam>()
            .init_resource::<KillCamSetting>()
            .add_systems(
                Update,
                update
                    .in_set(crate::PlaySet::Activation)
                    .after(crate::vats_mode::VatsUpdate)
                    .after(crate::dismember::resolve)
                    // After every kill of the frame: combat's, a fall's, a blast's (#7899).
                    .after(crate::combat::CombatSteps)
                    .after(crate::falls::hurt)
                    .after(crate::pickpocket::blasts)
                    .run_if(resource_exists::<PhysState>),
            )
            .add_systems(Update, hold_input.in_set(crate::player::MoveStep::KillCamHold).after(crate::control::enforce_locks).before(crate::vats_mode::VatsReadKeys))
            .add_systems(
                PostUpdate,
                place
                    .in_set(KillCamPlace)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .before(bevy::camera::CameraUpdateSystems)
                    .run_if(resource_exists::<PhysState>),
            )
            .add_systems(Last, report);
        crate::settings::add_choice_list(
            app,
            crate::settings::Setting {
                key: "kill-camera",
                group: crate::pause::GROUP_MENUS,
                label: "Kill camera",
                note: "When a VATS shot kills its last mark, a camera shows the kill. Last enemy: only when no other enemy still fights you. Every kill: always. Off: never.",
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            crate::settings::ChoiceList {
                names: |_| KillCamSetting::ALL.iter().map(|s| s.name().to_string()).collect(),
                chosen: |w| w.resource::<KillCamSetting>().name().to_string(),
                pick: setting_pick,
                save: |w| w.resource::<KillCamSetting>().name().to_string(),
                load: setting_pick,
                ask_keep: false,
            },
        );
    }
}

#[cfg(test)]
mod angle_tests {
    use super::*;

    #[test]
    fn the_angles_stand_where_they_show_whom_they_name() {
        // The attacker at the origin, the target 600 ahead (+Y), their middles 60 up.
        let (a, chest, t) = (Vec3::new(0.0, 0.0, 60.0), Vec3::new(0.0, 0.0, 100.0), Vec3::new(0.0, 600.0, 60.0));
        assert_eq!(angle_spot(Angle::FirstPerson, 1.0, a, chest, t), None, "the eye's own view");
        // Both: behind the attacker and to its right, looking on toward the target.
        let (at, look) = angle_spot(Angle::Both, 1.0, a, chest, t).unwrap();
        assert!(at.y < a.y && at.x > 0.0 && look.y > 400.0, "{at:?} {look:?}");
        assert_eq!(angle_spot(Angle::Both, -1.0, a, chest, t).unwrap().0.x, -at.x, "the left side is its mirror");
        // The target alone: between the two, nearer the target; the attacker is behind it.
        let (at, look) = angle_spot(Angle::Target, 1.0, a, chest, t).unwrap();
        assert_eq!(look, t);
        assert!(at.y > 300.0 && at.y < t.y, "{at:?}");
        // A target at arm's length leaves no room between the two: from beside them.
        let (at, _) = angle_spot(Angle::Target, 1.0, a, chest, Vec3::new(0.0, 100.0, 60.0)).unwrap();
        assert!(at.x > 90.0, "{at:?}");
    }

    #[test]
    fn every_angle_has_its_turn() {
        for angle in [Angle::Both, Angle::FirstPerson, Angle::Target] {
            assert!(Angle::CYCLE.contains(&angle), "{}", angle.name());
        }
        assert_eq!(own_shot().action, ShotAction::Shoot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_game::camera_paths::ShotAction;
    use fnv_game::vats::VATS_ACTION_ATTACK;

    fn def(location: ShotActor, target: ShotActor, pct: f32) -> CameraShotDef {
        CameraShotDef {
            model: None,
            action: ShotAction::Hit,
            location,
            target,
            flags: 7,
            time_player: 4.0,
            time_target: 3.0,
            time_global: 0.25,
            max_time: 3.0,
            min_time: 1.0,
            target_pct: pct,
            imod: None,
        }
    }

    #[test]
    fn the_frame_faces_from_the_attacker_to_the_target() {
        let (a, t) = (Vec3::new(0.0, 0.0, 60.0), Vec3::new(1000.0, 0.0, 70.0));
        let f = level_forward(a, t);
        assert!((f - Vec3::X).length() < 1e-6, "{f}");
        // A front shot's camera (−59, −226, 18) about the target stands between it and
        // the attacker, a little to the left of the line.
        let cam = in_frame(t, f, Vec3::new(-59.0, -226.0, 18.0));
        assert!((cam - Vec3::new(774.0, 59.0, 88.0)).length() < 1e-3, "{cam}");
        let [right, left, back, front] = sides(f);
        assert!((right - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-6 && (left + right).length() < 1e-6);
        assert!((back + Vec3::X).length() < 1e-6 && (front - Vec3::X).length() < 1e-6);
        // Standing one over the other: +Y.
        assert_eq!(level_forward(a, a + Vec3::Z * 5.0), Vec3::Y);
    }

    #[test]
    fn the_look_point_moves_towards_the_other_actor() {
        let (a, t) = (Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0));
        let p = Vec3::new(40.0, 20.0, 10.0);
        assert_eq!(look_point(&def(ShotActor::Target, ShotActor::Target, 0.0), a, t, None), t);
        assert_eq!(look_point(&def(ShotActor::Target, ShotActor::Target, 50.0), a, t, None), Vec3::new(50.0, 0.0, 0.0));
        assert_eq!(look_point(&def(ShotActor::Attacker, ShotActor::Attacker, 0.0), a, t, None), a);
        assert_eq!(look_point(&def(ShotActor::Projectile, ShotActor::Projectile, 0.0), a, t, Some(p)), p);
        assert_eq!(look_point(&def(ShotActor::Projectile, ShotActor::Projectile, 0.0), a, t, None), a);
    }

    #[test]
    fn kill_camera_settings_are_known_by_their_names() {
        assert_eq!(KillCamSetting::default(), KillCamSetting::LastEnemy);
        for s in KillCamSetting::ALL {
            assert_eq!(KillCamSetting::by_name(s.name()), Some(s));
        }
        assert_eq!(KillCamSetting::by_name(" every KILL "), Some(KillCamSetting::EveryKill));
        assert_eq!(KillCamSetting::by_name("On"), None);
    }

    /// #9034: a Use held through a kill camera fires when the camera ends, without a new
    /// press; while it plays, nothing fires.
    #[test]
    fn a_trigger_held_through_a_kill_camera_fires_when_it_ends() {
        use crate::{bindings::{Bindings, Control, InputDevice}, pad::device::tests::{control_button, playing_app}};
        for device in [InputDevice::KeyboardMouse, InputDevice::Controller] {
            let (mut app, pad) = playing_app(device);
            app.world_mut().resource_mut::<Bindings>().automatic_input_switching = false;
            app.init_resource::<KillCam>().init_resource::<MoveIntent>().add_systems(Update, hold_input.after(crate::control::read_controls));
            app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
            control_button(&mut app, pad, device, Control::Use, true);
            app.update();
            assert!(app.world().resource::<PlayerControl>().trigger, "{device:?}: held, it fires");
            app.world_mut().resource_mut::<KillCam>().show = Some(Show { kind: Kind::Kill, target: FormId(0x1234), shots: Vec::new(), next: 0, playing: None, real: 0.0, held: 0, angle: None, fallback: None, seen: None, focus: 0.0, moved: TargetMoved::default(), first_attack: false, last_placed: None, projectile: None, last_projectile: None });
            for _ in 0..3 {
                app.update();
                assert!(!app.world().resource::<PlayerControl>().trigger, "{device:?}: the camera holds it");
            }
            app.world_mut().resource_mut::<KillCam>().show = None;
            app.update();
            assert!(app.world().resource::<PlayerControl>().trigger, "{device:?}: still held, it fires again");
        }
    }

    #[test]
    fn a_playing_kill_camera_holds_the_frame_s_requests() {
        let mut app = App::new();
        app.init_resource::<KillCam>().init_resource::<MoveIntent>().init_resource::<PlayerControl>().add_systems(Update, hold_input);
        let ask = |app: &mut App| {
            *app.world_mut().resource_mut::<MoveIntent>() = MoveIntent { forward: 1.0, right: -1.0, jump: true, ..Default::default() };
            let mut c = app.world_mut().resource_mut::<PlayerControl>();
            (c.weapon_out, c.trigger, c.aiming, c.reload) = (true, true, true, true);
        };
        // No camera: nothing struck.
        ask(&mut app);
        app.update();
        assert_eq!(app.world().resource::<MoveIntent>().forward, 1.0);
        assert!(app.world().resource::<PlayerControl>().trigger);
        app.world_mut().resource_mut::<KillCam>().show = Some(Show { kind: Kind::Kill, target: FormId(0x1234), shots: Vec::new(), next: 0, playing: None, real: 0.0, held: 0, angle: None, fallback: None, seen: None, focus: 0.0, moved: TargetMoved::default(), first_attack: false, last_placed: None, projectile: None, last_projectile: None });
        ask(&mut app);
        app.update();
        let (i, c) = (*app.world().resource::<MoveIntent>(), *app.world().resource::<PlayerControl>());
        assert_eq!((i.forward, i.right, i.jump), (0.0, 0.0, false));
        assert!(!c.trigger && !c.aiming && !c.reload && c.weapon_out, "the weapon stays out");
        // A frame that asks nothing is not counted.
        app.update();
        assert_eq!(app.world().resource::<KillCam>().show.as_ref().map(|s| s.held), Some(1));
    }

    #[test]
    fn a_shot_plays_its_max_time_within_bounds() {
        assert_eq!(shot_length(&def(ShotActor::Target, ShotActor::Target, 0.0)), 3.0);
        let mut d = def(ShotActor::Target, ShotActor::Target, 0.0);
        d.max_time = 0.01;
        d.min_time = 0.0;
        assert_eq!(shot_length(&d), SHOT_LEAST);
        d.max_time = 60.0;
        assert_eq!(shot_length(&d), SHOT_MOST);
    }

    #[test]
    fn pick_camera_path_reads_live_sim_world() {
        use fnv_game::camera_paths::CameraPathDef;
        use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
        use fnv_game::vats::VatsOutcome;

        const SHOT: FormId = FormId(0x800);
        const SKY: FormId = FormId(0x700);
        const INDOOR: FormId = FormId(0x701);
        const INT_CELL: FormId = FormId(0x200);
        const IS_IN_INTERIOR: u16 = 300;

        let mut script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT, def(ShotActor::Target, ShotActor::Target, 0.0));
            data.camera_paths.insert(
                SKY,
                CameraPathDef {
                    parent: None,
                    previous: None,
                    zoom: 0,
                    shots: vec![SHOT],
                    conditions: vec![Condition { cmp: Cmp::Ne, or: false, run_on: RunOn::Subject, function: IS_IN_INTERIOR, params: Vec::new(), rhs: Operand::Value(1.0) }],
                },
            );
            data.camera_paths.insert(INDOOR, CameraPathDef { parent: None, previous: Some(SKY), zoom: 0, shots: vec![SHOT], conditions: Vec::new() });
        });
        let rt = script.rt.as_mut().unwrap();
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let mut sim = crate::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        // Put the player in an interior cell in the live simulation world while rt.game.world
        // stays the empty stand-in (player cell None).
        sim.world.get(FormId::PLAYER_REF).unwrap().cell = Some(INT_CELL);
        let shot = VatsShot { weapon: FormId(0x600), target: FormId::PLAYER_REF, distance: 300.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK };
        let fatal = VatsOutcome { fatal: true, ..Default::default() };
        // Without sim (against the stand-in world), IsInInterior reads 0 so SKY matches.
        assert_eq!(pick_camera_path(rt, None, shot, fatal, CameraRoom::default()), Some(SKY));
        // With sim swapped in via with_world, IsInInterior reads 1 so SKY is skipped for INDOOR.
        assert_eq!(pick_camera_path(rt, Some(&mut sim), shot, fatal, CameraRoom::default()), Some(INDOOR));
        // The live world was swapped back into sim.
        assert_eq!(sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell), Some(INT_CELL));
        assert_eq!(rt.game.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell), None);
    }

    struct KillCamTestGuard {
        dir: std::path::PathBuf,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl AsRef<std::path::Path> for KillCamTestGuard {
        fn as_ref(&self) -> &std::path::Path {
            &self.dir
        }
    }

    fn kill_cam_test_app(script: ScriptState, vats: VatsMode) -> (App, KillCamTestGuard) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static KILL_CAM_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        static NEXT_DIR: AtomicU64 = AtomicU64::new(0);
        let lock = KILL_CAM_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::combat::PLAYER_KILLS.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let dir = std::env::temp_dir().join(format!("nvf-killcam-test-{}-{}", std::process::id(), NEXT_DIR.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data = nvf_assets::GameData::new(Arc::new(fnv_vfs::Vfs::open(&dir, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let mut app = App::new();
        app.add_plugins(KillCamPlugin)
            .configure_sets(Update, (crate::PlaySet::Input, crate::PlaySet::Physics, crate::PlaySet::Activation).chain())
            .add_message::<AppExit>()
            .init_resource::<Time<Real>>()
            .init_resource::<Time<Virtual>>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(vats)
            .insert_resource(script)
            .insert_resource(crate::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) })
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .init_resource::<PlayerControl>()
            .init_resource::<MoveIntent>()
            .init_resource::<nvf_assets::ModelCache>()
            .init_resource::<nvf_assets::TextureCache>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<nvf_assets::NifMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .insert_resource(data);
        (app, KillCamTestGuard { dir, _lock: lock })
    }

    #[test]
    fn early_mark_kill_in_multi_shot_queue_triggers_kill_camera() {
        use fnv_game::camera_paths::CameraPathDef;

        const SHOT: FormId = FormId(0x800);
        const PATH: FormId = FormId(0x700);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);

        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT, def(ShotActor::Target, ShotActor::Target, 0.0));
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOT], conditions: Vec::new() });
        });
        // Two marks queued on TARGET: mark 1 started while TARGET was alive, mark 2 never
        // starts (dropped once TARGET dies).
        let mut vats = VatsMode::default();
        vats.push_test_watched_mark(WEAPON, TARGET, [200.0, 0.0, 60.0], true, true);
        vats.push_test_watched_mark(WEAPON, TARGET, [200.0, 0.0, 60.0], false, true);

        let (mut app, dir) = kill_cam_test_app(script, vats);
        // Frame 1: TARGET still alive, mark 1 is registered as watched.
        app.update();
        assert!(!app.world().resource::<KillCam>().kill_playing());
        assert_eq!(app.world().resource::<KillCam>().shown, 0);

        // Frame 2: TARGET dies after mark 1 (mark 2 never starts) -> kill camera triggers.
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(TARGET).or_default().dead = true;
        app.update();
        let cam = app.world().resource::<KillCam>();
        assert!(cam.kill_playing(), "early-mark kill must trigger the kill camera");
        assert_eq!((cam.shown, cam.skipped), (1, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_frame_kill_after_vats_update_and_dismember_triggers_kill_camera() {
        use crate::combat::Combat;
        use crate::dismember::{self, Check, Dismembered, Dismemberment};
        use crate::hitvol::{ActorParts, PosedParts};
        use fnv_combat::data::{BodyPart, BodyPartData};
        use fnv_combat::dismember::{Fate, OnHit};
        use fnv_game::camera_paths::CameraPathDef;
        use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
        use fnv_script::vm::ArgValue;

        const SHOT: FormId = FormId(0x800);
        const DISMEMBER_PATH: FormId = FormId(0x700);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);
        const ALREADY_DEAD: FormId = FormId(0x501);
        const BPTD: FormId = FormId(0x900);
        const GET_VATS_VALUE: u16 = 0x198;

        // Path requires GetVATSValue Dismember Part == 1 so it only matches if
        // `kill_cam::update` runs AFTER `dismember::resolve` on the kill frame.
        let mut script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT, def(ShotActor::Target, ShotActor::Target, 0.0));
            data.camera_paths.insert(
                DISMEMBER_PATH,
                CameraPathDef {
                    parent: None,
                    previous: None,
                    zoom: 0,
                    shots: vec![SHOT],
                    conditions: vec![Condition {
                        cmp: Cmp::Eq,
                        or: false,
                        run_on: RunOn::Subject,
                        function: GET_VATS_VALUE,
                        params: vec![ArgValue::Enum(13)],
                        rhs: Operand::Value(1.0),
                    }],
                },
            );
        });
        script.rt.as_mut().unwrap().game.extra.entry(ALREADY_DEAD).or_default().dead = true;

        let (mut app, dir) = kill_cam_test_app(script, VatsMode::default());
        let mut combat_forms = fnv_combat::CombatForms::default();
        combat_forms.body_parts.insert(
            BPTD,
            BodyPartData {
                edid: None,
                model: None,
                parts: vec![BodyPart { part_type: Some("Head 1".into()), flags: vec!["Severable".into()], ..BodyPart::default() }],
                ragdoll: None,
            },
        );
        let mut parts = ActorParts::default();
        parts.by_ref.insert(TARGET.0, PosedParts { data: BPTD, segments: Vec::new(), weapon: None });
        app.insert_resource(Combat::from_forms(combat_forms))
            .insert_resource(Dismemberment::default())
            .insert_resource(parts)
            .add_message::<Dismembered>()
            // Simulate `vats_mode::update` starting a mark on TARGET (alive) and ALREADY_DEAD (dead).
            .add_systems(
                Update,
                (|mut vats: ResMut<VatsMode>, script: Res<ScriptState>| {
                    let rt = script.rt.as_ref().unwrap();
                    vats.push_test_watched_mark(WEAPON, ALREADY_DEAD, [150.0, 0.0, 60.0], true, !rt.game.is_dead(ALREADY_DEAD));
                    vats.push_test_watched_mark(WEAPON, TARGET, [200.0, 0.0, 60.0], true, !rt.game.is_dead(TARGET));
                })
                .in_set(crate::PlaySet::Activation)
                .in_set(crate::vats_mode::VatsUpdate),
            )
            // Simulate `combat::fire`/`fly` killing TARGET and queueing a dismemberment check
            // on the exact same frame before `dismember::resolve`.
            .add_systems(
                Update,
                (|mut script: ResMut<ScriptState>, mut dm: ResMut<Dismemberment>| {
                    script.rt.as_mut().unwrap().game.extra.entry(TARGET).or_default().dead = true;
                    dm.checks.push(Check {
                        target: TARGET,
                        part: 0,
                        on_hit: OnHit::Normal,
                        crippled: true,
                        corpse: false,
                        overkill: 20.0,
                        max_health: 10.0,
                        by: Some(FormId::PLAYER_REF),
                        point: [200.0, 0.0, 60.0],
                        dir: [1.0, 0.0, 0.0],
                        scripted: Some(Fate::Sever),
                        roll: None,
                        dressing: false,
                    });
                })
                .in_set(crate::PlaySet::Activation)
                .after(crate::vats_mode::VatsUpdate)
                .before(dismember::resolve),
            )
            .add_systems(Update, dismember::resolve.in_set(crate::PlaySet::Activation).after(crate::vats_mode::VatsUpdate));

        // Single frame: mark starts -> same-frame kill -> dismember::resolve -> kill_cam::update.
        app.update();
        let cam = app.world().resource::<KillCam>();
        assert!(cam.kill_playing(), "same-frame kill must trigger the kill camera with dismemberment resolved");
        assert_eq!(cam.show.as_ref().map(|s| s.target), Some(TARGET), "already-dead target must not trigger");
        assert_eq!((cam.shown, cam.skipped), (1, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn last_enemy_skips_first_kill_while_second_fights_then_shows_final_kill() {
        use fnv_game::camera_paths::CameraPathDef;

        const SHOT: FormId = FormId(0x800);
        const PATH: FormId = FormId(0x700);
        const WEAPON: FormId = FormId(0x600);
        const ENEMY_A: FormId = FormId(0x500);
        const ENEMY_B: FormId = FormId(0x501);

        let mut script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT, def(ShotActor::Target, ShotActor::Target, 0.0));
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOT], conditions: Vec::new() });
        });
        {
            let game = &mut script.rt.as_mut().unwrap().game;
            game.start_combat(ENEMY_A, FormId::PLAYER_REF);
            game.start_combat(ENEMY_B, FormId::PLAYER_REF);
        }

        let mut vats = VatsMode::default();
        vats.push_test_watched_mark(WEAPON, ENEMY_A, [200.0, 0.0, 60.0], true, true);
        let (mut app, dir) = kill_cam_test_app(script, vats);

        // Frame 1: mark 1 kills ENEMY_A while ENEMY_B is still in combat -> skipped under LastEnemy.
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(ENEMY_A).or_default().dead = true;
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert!(!cam.kill_playing());
            assert_eq!((cam.shown, cam.skipped), (0, 1));
        }

        // Frame 2: mark 2 starts on ENEMY_B and kills it -> no other enemy in combat -> shown.
        app.world_mut().resource_mut::<VatsMode>().push_test_watched_mark(WEAPON, ENEMY_B, [250.0, 0.0, 60.0], true, true);
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(ENEMY_B).or_default().dead = true;
        app.update();
        let cam = app.world().resource::<KillCam>();
        assert!(cam.kill_playing());
        assert_eq!(cam.show.as_ref().map(|s| s.target), Some(ENEMY_B));
        assert_eq!((cam.shown, cam.skipped), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn test_camera_model(root_pos: [f32; 3], camera: bevy::math::Affine3A, fov_x: Option<f32>) -> CameraModel {
        CameraModel {
            root: fnv_nif::scene::Transform { translation: root_pos, ..fnv_nif::scene::Transform::IDENTITY },
            track: None,
            camera,
            fov_x,
        }
    }

    #[test]
    fn classic_attack_plays_cams_nif_and_falls_back_to_angle_only_without_model() {
        use fnv_game::camera_paths::CameraPathDef;

        const SHOT_MODEL: FormId = FormId(0x810);
        const SHOT_FP: FormId = FormId(0x811);
        const SHOT_MISSING: FormId = FormId(0x812);
        const PATH: FormId = FormId(0x710);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);

        let vats_shot = VatsShot { weapon: WEAPON, target: TARGET, distance: 300.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK };

        // Case 1: Classic Shoot shot with a loadable CAMS NIF plays the NIF model (`show.angle == None`).
        let mut shoot_def = def(ShotActor::Attacker, ShotActor::Target, 0.0);
        shoot_def.action = ShotAction::Shoot;
        shoot_def.model = Some("vatscameras\\test_shoot.nif".into());
        shoot_def.flags = POSITION_FOLLOWS_LOCATION | ROTATION_FOLLOWS_TARGET;
        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT_MODEL, shoot_def.clone());
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOT_MODEL], conditions: Vec::new() });
        });
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask(0, CamStage::Shoot, vats_shot);
        let (mut app, dir) = kill_cam_test_app(script, vats);
        app.world_mut()
            .resource_mut::<nvf_assets::ModelCache>()
            .insert_camera_model("meshes\\vatscameras\\test_shoot.nif", Some(Arc::new(test_camera_model([0.0, -120.0, 20.0], bevy::math::Affine3A::IDENTITY, Some(60.0)))));
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            let show = cam.show.as_ref().expect("classic attack show started");
            assert!(cam.attack_playing());
            assert!(show.angle.is_none(), "CAMS NIF shot must not fall back to Angle");
            assert!(show.playing.as_ref().and_then(|p| p.model.as_ref()).is_some(), "CAMS NIF model must be loaded");
            assert!(app.world().resource::<PlayerControl>().cinematic);
        }
        let _ = std::fs::remove_dir_all(&dir);
        drop(app);
        drop(dir);

        // Case 2: FIRST_PERSON_CAMERA keeps first-person view (`angle == None`, `model == None`, `cinematic == false`).
        let mut fp_def = shoot_def.clone();
        fp_def.flags |= FIRST_PERSON_CAMERA;
        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT_FP, fp_def);
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOT_FP], conditions: Vec::new() });
        });
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask(0, CamStage::Shoot, vats_shot);
        let (mut app, dir) = kill_cam_test_app(script, vats);
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            let show = cam.show.as_ref().expect("first-person attack show started");
            assert!(show.angle.is_none());
            assert!(show.playing.as_ref().and_then(|p| p.model.as_ref()).is_none());
            assert!(!app.world().resource::<PlayerControl>().cinematic);
        }
        let _ = std::fs::remove_dir_all(&dir);
        drop(app);
        drop(dir);

        // Case 3: Missing/unloadable NIF falls back gracefully to Angle::CYCLE.
        let mut missing_def = shoot_def;
        missing_def.model = Some("vatscameras\\missing_shot.nif".into());
        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT_MISSING, missing_def);
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOT_MISSING], conditions: Vec::new() });
        });
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask(0, CamStage::Shoot, vats_shot);
        let (mut app, dir) = kill_cam_test_app(script, vats);
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            let show = cam.show.as_ref().expect("fallback attack show started");
            assert!(show.angle.is_some(), "missing NIF must fall back to Angle");
            assert!(show.playing.as_ref().and_then(|p| p.model.as_ref()).is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn place_applies_child_camera_transform_and_fov_x_and_restores_without_corrupting_aim_zoom() {
        use crate::aim_zoom::{AimZoom, Scope, Scope3d};
        use crate::combat::WeaponAnim;
        use crate::dialogue_zoom::DialogueZoom;

        let base_fov = crate::free_cam::vertical_fov(75.0);
        let aspect = 16.0 / 9.0;
        let child_offset = Vec3::new(15.0, -40.0, 10.0);
        let model = Arc::new(test_camera_model([0.0, -100.0, 20.0], bevy::math::Affine3A::from_translation(child_offset), Some(50.0)));
        let mut shot_def = def(ShotActor::Attacker, ShotActor::Target, 0.0);
        shot_def.flags = POSITION_FOLLOWS_LOCATION | ROTATION_FOLLOWS_TARGET;

        let mut app = App::new();
        app.init_resource::<KillCam>()
            .configure_sets(Update, (crate::PlaySet::Input, crate::PlaySet::Physics, crate::PlaySet::Activation, crate::PlaySet::Sync).chain())
            .init_resource::<Time<Real>>()
            .init_resource::<Time<Virtual>>()
            .insert_resource(State::new(PlayState::Playing))
            .init_resource::<VatsMode>()
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { cinematic: true, ..default() })
            .init_resource::<WeaponAnim>()
            .init_resource::<AimZoom>()
            .init_resource::<Scope>()
            .init_resource::<Scope3d>()
            .init_resource::<DialogueZoom>()
            .add_systems(Update, (crate::aim_zoom::zoom, crate::dialogue_zoom::apply).chain().in_set(crate::PlaySet::Sync))
            .add_systems(PostUpdate, place);

        let cam_entity = app
            .world_mut()
            .spawn((PlayerCamera, Transform::default(), Projection::Perspective(PerspectiveProjection { fov: base_fov, aspect_ratio: aspect, ..default() })))
            .id();

        let target_pos = Vec3::new(0.0, 400.0, 56.0);
        let origin = Vec3::new(0.0, 0.0, 56.0);
        app.world_mut().resource_mut::<KillCam>().show = Some(Show {
            kind: Kind::Kill,
            target: FormId(0x500),
            shots: Vec::new(),
            next: 1,
            playing: Some(Playing {
                def: shot_def,
                model: Some(model),
                real: 0.0,
                length: 2.0,
                out_for: 0.0,
                origin,
                forward: Vec3::Y,
                look: target_pos,
                first_turn: Quat::IDENTITY,
                imod: None,
            }),
            real: 0.0,
            held: 0,
            angle: None,
            fallback: None,
            seen: Some(target_pos),
            focus: 0.0,
            moved: TargetMoved::default(),
            first_attack: false,
            last_placed: None,
            projectile: None,
            last_projectile: None,
        });

        // Frame 1: place applies root + child NiCamera offset and converts fov_x (50°) using 4:3 Hor+ vertical_fov.
        app.update();
        let expected_game_pos = in_frame(origin, Vec3::Y, Vec3::new(15.0, -140.0, 30.0));
        let expected_bevy_pos = space::to_bevy(expected_game_pos.to_array());
        let expected_vfov = crate::free_cam::vertical_fov(50.0);
        {
            let t = app.world().get::<Transform>(cam_entity).unwrap();
            assert!((t.translation - expected_bevy_pos).length() < 1e-3, "got {:?}, want {:?}", t.translation, expected_bevy_pos);
            let Projection::Perspective(p) = app.world().get::<Projection>(cam_entity).unwrap() else { panic!() };
            assert!((p.fov - expected_vfov).abs() < 1e-6, "got {}, want {}", p.fov, expected_vfov);
            assert!((app.world().resource::<KillCam>().underlying(p.fov) - base_fov).abs() < 1e-6);
        }

        // Frame 2: aim_zoom and dialogue_zoom run while CAMS fov_x is on the camera; AimZoom::base stays base_fov.
        app.update();
        {
            assert_eq!(app.world().resource::<AimZoom>().base(), Some(base_fov), "AimZoom::base must not be overwritten by CAMS fov_x");
            let Projection::Perspective(p) = app.world().get::<Projection>(cam_entity).unwrap() else { panic!() };
            assert!((p.fov - expected_vfov).abs() < 1e-6);
        }

        // Frame 3: KillCam ends -> pre-camera FOV is cleanly restored on PlayerCamera.
        app.world_mut().resource_mut::<KillCam>().show = None;
        app.update();
        let Projection::Perspective(p) = app.world().get::<Projection>(cam_entity).unwrap() else { panic!() };
        assert!((p.fov - base_fov).abs() < 1e-6, "FOV must restore to {base_fov}, got {}", p.fov);
        assert_eq!(app.world().resource::<AimZoom>().base(), Some(base_fov));
    }

    #[test]
    fn shot_vertical_fov_uses_hor_plus_and_safe_bounds() {
        // Matches free_cam::vertical_fov (4:3 Hor+ convention) so 75° CAMS matches default 75° FOV.
        assert!((shot_vertical_fov(75.0) - crate::free_cam::vertical_fov(75.0)).abs() < 1e-6);
        assert!((shot_vertical_fov(50.0) - crate::free_cam::vertical_fov(50.0)).abs() < 1e-6);
        // Clamped to [SHOT_FOV_X_MIN, SHOT_FOV_X_MAX].
        assert_eq!(shot_vertical_fov(2.0), crate::free_cam::vertical_fov(SHOT_FOV_X_MIN));
        assert_eq!(shot_vertical_fov(175.0), crate::free_cam::vertical_fov(SHOT_FOV_X_MAX));
    }

    #[test]
    fn dont_follow_bone_drops_hit_location_focus_while_following_actor() {
        let model = Arc::new(test_camera_model([0.0, -100.0, 20.0], bevy::math::Affine3A::IDENTITY, None));
        let focus = part_rise(Some(25)); // Head hit-location rise (+22.0 game Z)
        assert!(focus > 10.0);

        let run = |location: ShotActor, flags: u32| -> (Transform, Transform) {
            let mut app = App::new();
            app.init_resource::<KillCam>()
                .insert_resource(PhysState::default())
                .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .add_systems(PostUpdate, place);
            let cam_entity = app.world_mut().spawn((PlayerCamera, Transform::default())).id();
            let mut shot_def = def(location, ShotActor::Target, 0.0);
            shot_def.flags = flags;
            let attacker = Vec3::new(0.0, 0.0, 56.0);
            let target = Vec3::new(0.0, 400.0, 56.0);
            let target_pt = target_point(target, focus, &shot_def);
            let origin = match location {
                ShotActor::Target => target_pt,
                ShotActor::Attacker | ShotActor::Projectile => attacker,
            };
            app.world_mut().resource_mut::<KillCam>().show = Some(Show {
                kind: Kind::Kill,
                target: FormId(0x500),
                shots: Vec::new(),
                next: 1,
                playing: Some(Playing {
                    def: shot_def,
                    model: Some(model.clone()),
                    real: 0.0,
                    length: 2.0,
                    out_for: 0.0,
                    origin,
                    forward: Vec3::Y,
                    look: target_pt,
                    first_turn: Quat::IDENTITY,
                    imod: None,
                }),
                real: 0.0,
                held: 0,
                angle: None,
                fallback: None,
                seen: Some(target),
                focus,
                moved: TargetMoved::default(),
                first_attack: false,
                last_placed: None,
                projectile: None,
                last_projectile: None,
            });
            app.update();
            let first = *app.world().get::<Transform>(cam_entity).unwrap();

            // Move both attacker and target substantially.
            app.world_mut().resource_mut::<Player>().feet = [120.0, 80.0, 0.0];
            app.world_mut().resource_mut::<KillCam>().show.as_mut().unwrap().seen = Some(Vec3::new(200.0, 500.0, 120.0));
            app.update();
            let second = *app.world().get::<Transform>(cam_entity).unwrap();
            (first, second)
        };

        let follow_flags = POSITION_FOLLOWS_LOCATION | ROTATION_FOLLOWS_TARGET;

        // Target-anchored shot: DONT_FOLLOW_BONE still follows the moving target, but anchors on
        // actor center rather than shifting up by the hit-location focus offset.
        let (no_bone_0, no_bone_1) = run(ShotActor::Target, follow_flags | DONT_FOLLOW_BONE);
        let (with_bone_0, with_bone_1) = run(ShotActor::Target, follow_flags);
        assert!((no_bone_1.translation - no_bone_0.translation).length() > 100.0, "POSITION_FOLLOWS_LOCATION must still follow moving actor with DONT_FOLLOW_BONE");
        assert!(((with_bone_0.translation.y - no_bone_0.translation.y) - focus).abs() < 1e-3, "DONT_FOLLOW_BONE must suppress hit-location focus offset on frame 1");
        assert!(((with_bone_1.translation.y - no_bone_1.translation.y) - focus).abs() < 1e-3, "DONT_FOLLOW_BONE must suppress hit-location focus offset while following");

        // Attacker-anchored shot: DONT_FOLLOW_BONE still follows attacker position and rotates
        // toward the moving target, but aims at actor center instead of the raised focus point.
        let (att_no_bone_0, att_no_bone_1) = run(ShotActor::Attacker, follow_flags | DONT_FOLLOW_BONE);
        let (att_with_bone_0, _) = run(ShotActor::Attacker, follow_flags);
        assert!((att_no_bone_1.translation - att_no_bone_0.translation).length() > 100.0, "attacker-held shot must still follow attacker");
        assert!(att_no_bone_0.rotation.angle_between(att_no_bone_1.rotation) > 0.05, "ROTATION_FOLLOWS_TARGET must still rotate toward moving target");
        assert!(att_with_bone_0.forward().y > att_no_bone_0.forward().y + 0.01, "without DONT_FOLLOW_BONE camera should aim higher at hit-location focus");
    }

    #[test]
    fn model_driven_attack_enters_placed_linger_and_restores_fov_on_expiry() {
        use fnv_game::camera_paths::CameraPathDef;

        const SHOT: FormId = FormId(0x830);
        const PATH: FormId = FormId(0x730);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);

        let base_fov = crate::free_cam::vertical_fov(75.0);
        let shot_fov_x = 50.0;
        let expected_shot_vfov = shot_vertical_fov(shot_fov_x);

        let mut hit_def = def(ShotActor::Attacker, ShotActor::Target, 0.0);
        hit_def.action = ShotAction::Hit;
        hit_def.model = Some("vatscameras\\test_linger.nif".into());
        hit_def.min_time = 0.5;
        hit_def.max_time = 0.5;
        hit_def.flags = POSITION_FOLLOWS_LOCATION | ROTATION_FOLLOWS_TARGET;
        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT, hit_def);
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOT], conditions: Vec::new() });
        });
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask(0, CamStage::Hit, VatsShot { weapon: WEAPON, target: TARGET, distance: 300.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK });

        let (mut app, dir) = kill_cam_test_app(script, vats);
        app.world_mut()
            .resource_mut::<nvf_assets::ModelCache>()
            .insert_camera_model("meshes\\vatscameras\\test_linger.nif", Some(Arc::new(test_camera_model([0.0, -120.0, 20.0], bevy::math::Affine3A::IDENTITY, Some(shot_fov_x)))));
        let cam_entity = app
            .world_mut()
            .spawn((PlayerCamera, Transform::default(), Projection::Perspective(PerspectiveProjection { fov: base_fov, ..default() })))
            .id();

        // Frame 1: model-driven attack starts, places camera and applies shot FOV.
        app.update();
        let placed = *app.world().get::<Transform>(cam_entity).unwrap();
        assert_ne!(placed.translation, Vec3::ZERO);
        {
            let cam = app.world().resource::<KillCam>();
            assert!(cam.attack_playing());
            assert!(cam.show.as_ref().is_some_and(|s| s.angle.is_none() && s.last_placed.is_some()));
            assert!(app.world().resource::<PlayerControl>().cinematic);
            let Projection::Perspective(p) = app.world().get::<Projection>(cam_entity).unwrap() else { panic!() };
            assert!((p.fov - expected_shot_vfov).abs() < 1e-6);
        }

        // Frame 2: shot finishes -> enters LingerView::Placed, keeps cinematic=true, holds transform and shot FOV.
        *app.world_mut().get_mut::<Transform>(cam_entity).unwrap() = Transform::IDENTITY;
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(0.5 + CLASSIC_HOLD + 0.1));
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert!(cam.show.is_none());
            assert!(matches!(cam.linger.map(|l| l.view), Some(LingerView::Placed { .. })), "model-driven attack must enter LingerView::Placed");
            assert!(app.world().resource::<PlayerControl>().cinematic, "cinematic must stay true during placed linger");
            assert_eq!(*app.world().get::<Transform>(cam_entity).unwrap(), placed, "linger must hold the last placed transform");
            let Projection::Perspective(p) = app.world().get::<Projection>(cam_entity).unwrap() else { panic!() };
            assert!((p.fov - expected_shot_vfov).abs() < 1e-6, "linger must keep shot FOV");
        }

        // Frame 3: still within ANGLE_LINGER -> stays lingering.
        *app.world_mut().get_mut::<Transform>(cam_entity).unwrap() = Transform::IDENTITY;
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(ANGLE_LINGER * 0.5));
        app.update();
        {
            assert!(app.world().resource::<KillCam>().linger.is_some());
            assert!(app.world().resource::<PlayerControl>().cinematic);
            assert_eq!(*app.world().get::<Transform>(cam_entity).unwrap(), placed);
        }

        // Frame 4: linger expires -> cinematic drops to false and pre-camera FOV is restored.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(ANGLE_LINGER));
        app.update();
        {
            assert!(app.world().resource::<KillCam>().linger.is_none());
            assert!(!app.world().resource::<PlayerControl>().cinematic);
            let Projection::Perspective(p) = app.world().get::<Projection>(cam_entity).unwrap() else { panic!() };
            assert!((p.fov - base_fov).abs() < 1e-6, "FOV must restore to {base_fov} after linger expires, got {}", p.fov);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_at_time_zero_no_tracer_and_target_scale() {
        use fnv_nif::anim::{Channel, Key, KeyKind, Keys, TransformTrack};

        // NO_TRACER and target_scale()
        let mut cam = KillCam::default();
        assert!(!cam.no_tracer());
        assert_eq!(cam.target_scale(), None);

        let mut shot_def = def(ShotActor::Attacker, ShotActor::Target, 0.0);
        shot_def.flags = NO_TRACER;
        shot_def.time_global = 0.25;
        shot_def.time_target = 3.0;
        let playing_of = |d: CameraShotDef, m: Option<Arc<CameraModel>>| Playing {
            def: d,
            model: m,
            real: 0.0,
            length: 2.0,
            out_for: 0.0,
            origin: Vec3::new(0.0, 0.0, 56.0),
            forward: Vec3::Y,
            look: Vec3::new(0.0, 400.0, 56.0),
            first_turn: Quat::IDENTITY,
            imod: None,
        };
        cam.show = Some(Show {
            kind: Kind::Kill,
            target: FormId(0x555),
            shots: Vec::new(),
            next: 1,
            playing: Some(playing_of(shot_def.clone(), None)),
            real: 0.0,
            held: 0,
            angle: None,
            fallback: None,
            seen: None,
            focus: 0.0,
            moved: TargetMoved::default(),
            first_attack: false,
            last_placed: None,
            projectile: None,
            last_projectile: None,
        });
        assert!(cam.no_tracer());
        assert_eq!(cam.target_scale(), Some((FormId(0x555), 3.0)));
        // Capped at PLAYER_FASTEST / world (1.1 / 0.25 = 4.4).
        cam.show.as_mut().unwrap().playing.as_mut().unwrap().def.time_target = 20.0;
        let (_, capped) = cam.target_scale().unwrap();
        assert!((capped - PLAYER_FASTEST / 0.25).abs() < 1e-4, "{capped}");
        // Absent/zero time_target -> None.
        cam.show.as_mut().unwrap().playing.as_mut().unwrap().def.time_target = 0.0;
        assert_eq!(cam.target_scale(), None);
        // Without NO_TRACER -> false.
        cam.show.as_mut().unwrap().playing.as_mut().unwrap().def.flags = 0;
        assert!(!cam.no_tracer());

        // START_AT_TIME_ZERO in place(): controller starts at t = 2.0, keys at 0.0 and 2.0 differ.
        let keys = Keys {
            kind: KeyKind::Linear,
            keys: vec![
                Key { time: 0.0, value: [0.0, -50.0, 20.0], forward: [0.0; 3], backward: [0.0; 3], tbc: [0.0; 3] },
                Key { time: 2.0, value: [0.0, -200.0, 20.0], forward: [0.0; 3], backward: [0.0; 3], tbc: [0.0; 3] },
            ],
        };
        let track = TransformTrack { translation: Channel::Keys(keys), rotation: Channel::Static(None), euler: None, scale: Channel::Static(None), per_cycle: None };
        let model = Arc::new(CameraModel { root: fnv_nif::scene::Transform::IDENTITY, track: Some((Arc::new(track), 2.0, 6.0)), camera: bevy::math::Affine3A::IDENTITY, fov_x: None });
        let sample_place = |flags: u32| -> Vec3 {
            let mut app = App::new();
            app.init_resource::<KillCam>()
                .insert_resource(PhysState::default())
                .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .add_systems(PostUpdate, place);
            let e = app.world_mut().spawn((PlayerCamera, Transform::default())).id();
            let mut d = def(ShotActor::Attacker, ShotActor::Target, 0.0);
            d.flags = flags;
            app.world_mut().resource_mut::<KillCam>().show = Some(Show {
                kind: Kind::Kill,
                target: FormId(0x555),
                shots: Vec::new(),
                next: 1,
                playing: Some(playing_of(d, Some(model.clone()))),
                real: 0.0,
                held: 0,
                angle: None,
                fallback: None,
                seen: Some(Vec3::new(0.0, 400.0, 56.0)),
                focus: 0.0,
                moved: TargetMoved::default(),
                first_attack: false,
                last_placed: None,
                projectile: None,
                last_projectile: None,
            });
            app.update();
            app.world().get::<Transform>(e).unwrap().translation
        };
        let at_zero = sample_place(START_AT_TIME_ZERO);
        let at_start = sample_place(0);
        assert!((at_zero - space::to_bevy([0.0, -50.0, 76.0])).length() < 1e-3, "{at_zero:?}");
        assert!((at_start - space::to_bevy([0.0, -200.0, 76.0])).length() < 1e-3, "{at_start:?}");
    }

    #[test]
    fn attack_and_kill_durations_respect_min_max_and_holds() {
        use fnv_game::camera_paths::CameraPathDef;

        let mut d = def(ShotActor::Target, ShotActor::Target, 0.0);
        d.min_time = 0.8;
        d.max_time = 1.5;
        assert_eq!(attack_length(&d, CamStage::Shoot), 0.8);
        assert_eq!(attack_length(&d, CamStage::Hit), 0.8);
        d.min_time = 0.0;
        assert_eq!(attack_length(&d, CamStage::Hit), 1.5);
        d.min_time = 2.0;
        d.max_time = 1.0;
        assert_eq!(attack_length(&d, CamStage::Hit), 1.0, "max_time caps min_time when both are set");
        d.min_time = 0.0;
        d.max_time = 0.0;
        assert_eq!(attack_length(&d, CamStage::Shoot), SHOT_LEAST);
        d.max_time = 10.0;
        assert_eq!(attack_length(&d, CamStage::Shoot), ATTACK_SHOOT_MOST);
        assert_eq!(attack_length(&d, CamStage::Hit), ATTACK_HIT_MOST);

        // Classic Hit last shot adds CLASSIC_HOLD (2.0 s) on top of attack_length (0.8 s -> 2.8 s).
        const SHOT: FormId = FormId(0x820);
        const PATH: FormId = FormId(0x720);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);
        let mut hit_def = def(ShotActor::Target, ShotActor::Target, 0.0);
        hit_def.action = ShotAction::Hit;
        hit_def.min_time = 0.8;
        hit_def.max_time = 1.5;
        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT, hit_def);
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOT], conditions: Vec::new() });
        });
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask(0, CamStage::Hit, VatsShot { weapon: WEAPON, target: TARGET, distance: 300.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK });
        let (mut app, dir) = kill_cam_test_app(script, vats);
        app.update();
        let len = app.world().resource::<KillCam>().show.as_ref().and_then(|s| s.playing.as_ref()).map(|p| p.length);
        assert_eq!(len, Some(0.8 + CLASSIC_HOLD), "Classic Hit last shot must add CLASSIC_HOLD");
        let _ = std::fs::remove_dir_all(&dir);
        drop(app);
        drop(dir);

        // Kill camera's last shot adds CLASSIC_HOLD + KILL_HOLD (3.0 s) on top of shot_length (max_time 2.0 -> 5.0 s).
        let mut kill_def = def(ShotActor::Target, ShotActor::Target, 0.0);
        kill_def.max_time = 2.0;
        kill_def.min_time = 1.0;
        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOT, kill_def);
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOT], conditions: Vec::new() });
        });
        let mut vats = VatsMode::default();
        vats.push_test_watched_mark(WEAPON, TARGET, [200.0, 0.0, 60.0], true, true);
        let (mut app, dir) = kill_cam_test_app(script, vats);
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(TARGET).or_default().dead = true;
        app.update();
        let len = app.world().resource::<KillCam>().show.as_ref().and_then(|s| s.playing.as_ref()).map(|p| p.length);
        assert_eq!(len, Some(2.0 + CLASSIC_HOLD + KILL_HOLD));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn projectile_actor_tracks_moving_projectile_and_retains_impact_pose() {
        use crate::combat::Combat;

        let model = Arc::new(test_camera_model([0.0, -50.0, 10.0], bevy::math::Affine3A::IDENTITY, None));
        let mut shot_def = def(ShotActor::Projectile, ShotActor::Projectile, 0.0);
        shot_def.action = ShotAction::Fly;
        shot_def.flags = POSITION_FOLLOWS_LOCATION | ROTATION_FOLLOWS_TARGET;

        let mut combat = Combat::from_forms(fnv_combat::CombatForms::default());
        combat.insert_test_flying(42, [100.0, 200.0, 80.0], [0.0, 500.0, 0.0]);

        let mut app = App::new();
        app.init_resource::<KillCam>()
            .insert_resource(PhysState::default())
            .insert_resource(combat)
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_systems(PostUpdate, place);
        let cam_entity = app.world_mut().spawn((PlayerCamera, Transform::default())).id();

        app.world_mut().resource_mut::<KillCam>().show = Some(Show {
            kind: Kind::Attack(CamStage::Fly),
            target: FormId(0x500),
            shots: Vec::new(),
            next: 1,
            playing: Some(Playing {
                def: shot_def,
                model: Some(model),
                real: 0.0,
                length: 3.0,
                out_for: 0.0,
                origin: Vec3::new(100.0, 200.0, 80.0),
                forward: Vec3::Y,
                look: Vec3::new(100.0, 200.0, 80.0),
                first_turn: Quat::IDENTITY,
                imod: None,
            }),
            real: 0.0,
            held: 0,
            angle: None,
            fallback: None,
            seen: Some(Vec3::new(100.0, 600.0, 80.0)),
            focus: 0.0,
            moved: TargetMoved::default(),
            first_attack: false,
            last_placed: None,
            projectile: Some(42),
            last_projectile: None,
        });

        // Frame 1: camera tracks projectile at (100, 200, 80) -> offset (0, -50, 10) = (100, 150, 90).
        app.update();
        let at_1 = app.world().get::<Transform>(cam_entity).unwrap().translation;
        let want_1 = space::to_bevy([100.0, 150.0, 90.0]);
        assert!((at_1 - want_1).length() < 1e-3, "got {at_1:?}, want {want_1:?}");

        // Frame 2: projectile moves to (100, 400, 80) -> camera follows to (100, 350, 90).
        app.world_mut().resource_mut::<Combat>().move_test_flying(42, [100.0, 400.0, 80.0], [0.0, 500.0, 0.0]);
        app.update();
        let at_2 = app.world().get::<Transform>(cam_entity).unwrap().translation;
        let want_2 = space::to_bevy([100.0, 350.0, 90.0]);
        assert!((at_2 - want_2).length() < 1e-3, "got {at_2:?}, want {want_2:?}");

        // Frame 3: projectile impacts and is removed -> camera holds last projectile pose instead of snapping to attacker.
        app.world_mut().resource_mut::<Combat>().remove_test_flying(42);
        app.update();
        let at_3 = app.world().get::<Transform>(cam_entity).unwrap().translation;
        assert!((at_3 - want_2).length() < 1e-3, "must hold last projectile pose after impact: got {at_3:?}, want {want_2:?}");
    }

    #[test]
    fn fly_stage_ends_cleanly_on_projectile_impact_and_requires_projectile() {
        use crate::combat::Combat;
        use crate::vats_mode::CameraAsk;
        use fnv_game::camera_paths::CameraPathDef;
        use fnv_game::vats::VatsOutcome;
        use std::time::Duration;

        const FLY_SHOT: FormId = FormId(0x840);
        const PATH: FormId = FormId(0x740);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);

        let mut fly_def = def(ShotActor::Projectile, ShotActor::Target, 0.0);
        fly_def.action = ShotAction::Fly;
        fly_def.min_time = 0.2;
        fly_def.max_time = 5.0;
        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(FLY_SHOT, fly_def);
            data.camera_paths.insert(PATH, CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![FLY_SHOT], conditions: Vec::new() });
        });

        let vats_shot = VatsShot { weapon: WEAPON, target: TARGET, distance: 400.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK };
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask_full(CameraAsk {
            mark: 0,
            stage: CamStage::Fly,
            shot: vats_shot,
            outcome: VatsOutcome::default(),
            path: Some(PATH),
            projectile: None,
        });

        let (mut app, dir) = kill_cam_test_app(script, vats);
        let mut combat = Combat::from_forms(fnv_combat::CombatForms::default());
        combat.insert_test_flying(77, [0.0, 120.0, 60.0], [0.0, 400.0, 0.0]);
        app.insert_resource(combat);

        // Without a projectile id, Fly does not start.
        app.update();
        assert_eq!(app.world().resource::<KillCam>().handled(), 1);
        assert!(!app.world().resource::<KillCam>().attack_playing(), "Fly without projectile must not start");

        // With projectile 77 in flight, Fly starts and stays active while flying.
        app.world_mut().resource_mut::<VatsMode>().set_test_camera_ask_full(CameraAsk {
            mark: 0,
            stage: CamStage::Fly,
            shot: vats_shot,
            outcome: VatsOutcome::default(),
            path: Some(PATH),
            projectile: Some(77),
        });
        app.update();
        assert!(app.world().resource::<KillCam>().attack_playing());
        assert_eq!(app.world().resource::<KillCam>().show.as_ref().and_then(|s| s.playing.as_ref()).map(|p| p.length), Some(5.0));

        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(300));
        app.update();
        assert!(app.world().resource::<KillCam>().attack_playing(), "Fly must stay active while projectile is still flying");

        // Projectile impacts (removed from Combat) -> Fly ends cleanly well before max_time (5.0 s).
        app.world_mut().resource_mut::<Combat>().remove_test_flying(77);
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(50));
        app.update();
        assert!(!app.world().resource::<KillCam>().attack_playing(), "Fly must end cleanly once projectile impacts");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preroll_outcome_picks_path_reused_across_shoot_fly_hit_sequence() {
        use crate::combat::Combat;
        use crate::vats_mode::CameraAsk;
        use fnv_game::camera_paths::CameraPathDef;
        use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
        use fnv_game::vats::VatsOutcome;
        use fnv_script::vm::ArgValue;

        const SHOOT_SHOT: FormId = FormId(0x850);
        const FLY_SHOT: FormId = FormId(0x851);
        const HIT_SHOT: FormId = FormId(0x852);
        const PLAIN_SHOOT: FormId = FormId(0x853);
        const CRIT_PATH: FormId = FormId(0x750);
        const PLAIN_PATH: FormId = FormId(0x751);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);
        const GET_VATS_VALUE: u16 = 0x198;

        let mut shoot_def = def(ShotActor::Attacker, ShotActor::Target, 0.0);
        shoot_def.action = ShotAction::Shoot;
        let mut fly_def = def(ShotActor::Projectile, ShotActor::Target, 0.0);
        fly_def.action = ShotAction::Fly;
        let mut hit_def = def(ShotActor::Target, ShotActor::Target, 0.0);
        hit_def.action = ShotAction::Hit;

        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOOT_SHOT, shoot_def.clone());
            data.camera_shots.insert(FLY_SHOT, fly_def);
            data.camera_shots.insert(HIT_SHOT, hit_def);
            data.camera_shots.insert(PLAIN_SHOOT, shoot_def);
            data.camera_paths.insert(
                CRIT_PATH,
                CameraPathDef {
                    parent: None,
                    previous: None,
                    zoom: 0,
                    shots: vec![SHOOT_SHOT, FLY_SHOT, HIT_SHOT],
                    conditions: vec![Condition {
                        cmp: Cmp::Eq,
                        or: false,
                        run_on: RunOn::Subject,
                        function: GET_VATS_VALUE,
                        params: vec![ArgValue::Enum(8)], // Is Critical
                        rhs: Operand::Value(1.0),
                    }],
                },
            );
            data.camera_paths.insert(
                PLAIN_PATH,
                CameraPathDef { parent: None, previous: Some(CRIT_PATH), zoom: 0, shots: vec![PLAIN_SHOOT], conditions: Vec::new() },
            );
        });

        let vats_shot = VatsShot { weapon: WEAPON, target: TARGET, distance: 350.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK };
        let crit_outcome = VatsOutcome { critical: true, ..Default::default() };
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask_full(CameraAsk {
            mark: 0,
            stage: CamStage::Shoot,
            shot: vats_shot,
            outcome: crit_outcome,
            path: None,
            projectile: None,
        });

        let (mut app, dir) = kill_cam_test_app(script, vats);
        let mut combat = Combat::from_forms(fnv_combat::CombatForms::default());
        combat.insert_test_flying(99, [0.0, 150.0, 60.0], [0.0, 500.0, 0.0]);
        app.insert_resource(combat);

        // 1. Shoot picks CRIT_PATH via pre-rolled outcome.critical == true and records last_attack_path.
        app.update();
        let chosen = {
            let cam = app.world().resource::<KillCam>();
            assert_eq!(cam.last_attack_path(), Some((1, CRIT_PATH)));
            assert_eq!(cam.show.as_ref().map(|s| s.shots.as_slice()), Some(&[SHOOT_SHOT][..]));
            assert_eq!(cam.attacks, 1);
            cam.last_attack_path().unwrap().1
        };

        // 2. Fly reuses CRIT_PATH and plays its ShotAction::Fly shot without incrementing cam.attacks.
        app.world_mut().resource_mut::<KillCam>().clear_test_show();
        app.world_mut().resource_mut::<VatsMode>().set_test_camera_ask_full(CameraAsk {
            mark: 0,
            stage: CamStage::Fly,
            shot: vats_shot,
            outcome: VatsOutcome::default(),
            path: Some(chosen),
            projectile: Some(99),
        });
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert_eq!(cam.show.as_ref().map(|s| s.shots.as_slice()), Some(&[FLY_SHOT][..]));
            assert_eq!(cam.show.as_ref().and_then(|s| s.projectile), Some(99));
            assert_eq!(cam.attacks, 1);
        }

        // 3. Hit reuses CRIT_PATH and plays its ShotAction::Hit shot.
        app.world_mut().resource_mut::<KillCam>().clear_test_show();
        app.world_mut().resource_mut::<VatsMode>().set_test_camera_ask_full(CameraAsk {
            mark: 0,
            stage: CamStage::Hit,
            shot: vats_shot,
            outcome: VatsOutcome::default(),
            path: Some(chosen),
            projectile: Some(99),
        });
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert_eq!(cam.show.as_ref().map(|s| s.shots.as_slice()), Some(&[HIT_SHOT][..]));
            assert_eq!(cam.attacks, 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stranger_camera_skips_generic_path_fallback_and_plays_distinct_stranger_path() {
        use crate::vats_mode::CameraAsk;
        use fnv_game::camera_paths::CameraPathDef;
        use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
        use fnv_game::vats::VatsOutcome;
        use fnv_script::vm::ArgValue;

        const GENERIC_SHOT: FormId = FormId(0x860);
        const STRANGER_SHOT: FormId = FormId(0x861);
        const GENERIC_PATH: FormId = FormId(0x760);
        const STRANGER_PATH: FormId = FormId(0x761);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);
        const GET_VATS_VALUE: u16 = 0x198;

        let mut shoot_only = def(ShotActor::Attacker, ShotActor::Target, 0.0);
        shoot_only.action = ShotAction::Shoot;
        let vats_shot = VatsShot { weapon: WEAPON, target: TARGET, distance: 350.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK };

        // Case 1: only a generic path exists (no stranger-specific path), with Shoot shots only.
        // Asking for CamStage::Hit with stranger: true must NOT fall back to playing its Shoot shots.
        let script_generic = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(GENERIC_SHOT, shoot_only.clone());
            data.camera_paths.insert(
                GENERIC_PATH,
                CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![GENERIC_SHOT], conditions: Vec::new() },
            );
        });
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask_full(CameraAsk {
            mark: 0,
            stage: CamStage::Hit,
            shot: vats_shot,
            outcome: VatsOutcome { stranger: true, ..Default::default() },
            path: None,
            projectile: None,
        });
        let (mut app, dir) = kill_cam_test_app(script_generic, vats);
        app.update();
        assert!(!app.world().resource::<KillCam>().attack_playing(), "must not fall back to generic path's unrelated shots");
        let _ = std::fs::remove_dir_all(&dir);
        drop(app);
        drop(dir);

        // Case 2: a distinct stranger-specific path (GetVATSValue(16) == 1) with non-Hit shots DOES play.
        let script_stranger = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(GENERIC_SHOT, shoot_only.clone());
            data.camera_shots.insert(STRANGER_SHOT, shoot_only);
            data.camera_paths.insert(
                STRANGER_PATH,
                CameraPathDef {
                    parent: None,
                    previous: None,
                    zoom: 0,
                    shots: vec![STRANGER_SHOT],
                    conditions: vec![Condition {
                        cmp: Cmp::Eq,
                        or: false,
                        run_on: RunOn::Subject,
                        function: GET_VATS_VALUE,
                        params: vec![ArgValue::Enum(16)], // Is Mysterious Stranger
                        rhs: Operand::Value(1.0),
                    }],
                },
            );
            data.camera_paths.insert(
                GENERIC_PATH,
                CameraPathDef { parent: None, previous: Some(STRANGER_PATH), zoom: 0, shots: vec![GENERIC_SHOT], conditions: Vec::new() },
            );
        });
        let mut vats2 = VatsMode::default();
        vats2.set_test_camera_ask_full(CameraAsk {
            mark: 0,
            stage: CamStage::Hit,
            shot: vats_shot,
            outcome: VatsOutcome { stranger: true, ..Default::default() },
            path: None,
            projectile: None,
        });
        let (mut app2, dir2) = kill_cam_test_app(script_stranger, vats2);
        app2.update();
        let cam2 = app2.world().resource::<KillCam>();
        assert_eq!(cam2.show.as_ref().map(|s| s.shots.as_slice()), Some(&[STRANGER_SHOT][..]));
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn skipped_shoot_ask_clears_stale_last_attack_path() {
        use crate::vats_mode::CameraAsk;
        use fnv_game::vats::VatsOutcome;

        const STALE_PATH: FormId = FormId(0x770);
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);

        let script = ScriptState::over_no_plugins();
        let vats_shot = VatsShot { weapon: WEAPON, target: TARGET, distance: 350.0, condition: None, success: true, height: 0.0, action: VATS_ACTION_ATTACK };
        let mut vats = VatsMode::default();
        vats.set_test_camera_ask_full(CameraAsk {
            mark: 0,
            stage: CamStage::Shoot,
            shot: vats_shot,
            outcome: VatsOutcome::default(),
            path: None,
            projectile: None,
        });
        let (mut app, dir) = kill_cam_test_app(script, vats);
        // Simulate an already-playing camera and a stale last_attack_path from a previous mark/stay.
        {
            let mut cam = app.world_mut().resource_mut::<KillCam>();
            cam.set_test_attack();
            cam.set_test_attack_path(99, STALE_PATH);
        }
        app.update();
        let cam = app.world().resource::<KillCam>();
        assert_eq!(cam.handled(), 1, "Shoot ask must still be marked handled");
        assert_eq!(cam.last_attack_path(), None, "skipped Shoot ask must clear stale last_attack_path");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outside_vats_kill_uses_action_18_respects_setting_and_cooldown() {
        use fnv_game::camera_paths::CameraPathDef;
        use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
        use fnv_script::vm::{ArgValue, Value};
        use std::time::Duration;

        const VATS_SHOT: FormId = FormId(0x880);
        const KC_SHOT: FormId = FormId(0x881);
        const VATS_PATH: FormId = FormId(0x780);
        const KC_PATH: FormId = FormId(0x781);
        const WEAPON: FormId = FormId(0x600);
        const ENEMY_A: FormId = FormId(0x500);
        const ENEMY_B: FormId = FormId(0x501);
        const ENEMY_C: FormId = FormId(0x502);
        const GET_VATS_VALUE: u16 = 0x198;

        // VATS_PATH (GetVATSValue(6, 0) == 1) precedes KC_PATH (GetVATSValue(6, 18) == 1),
        // so an outside-VATS kill can only pick KC_PATH if `outside_shot.action == 18`.
        let mut script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(VATS_SHOT, def(ShotActor::Target, ShotActor::Target, 0.0));
            data.camera_shots.insert(KC_SHOT, def(ShotActor::Target, ShotActor::Target, 0.0));
            data.camera_paths.insert(
                VATS_PATH,
                CameraPathDef {
                    parent: None,
                    previous: None,
                    zoom: 0,
                    shots: vec![VATS_SHOT],
                    conditions: vec![Condition {
                        cmp: Cmp::Eq,
                        or: false,
                        run_on: RunOn::Subject,
                        function: GET_VATS_VALUE,
                        params: vec![ArgValue::Enum(6), ArgValue::Value(Value::Num(0.0))],
                        rhs: Operand::Value(1.0),
                    }],
                },
            );
            data.camera_paths.insert(
                KC_PATH,
                CameraPathDef {
                    parent: None,
                    previous: Some(VATS_PATH),
                    zoom: 0,
                    shots: vec![KC_SHOT],
                    conditions: vec![Condition {
                        cmp: Cmp::Eq,
                        or: false,
                        run_on: RunOn::Subject,
                        function: GET_VATS_VALUE,
                        params: vec![ArgValue::Enum(6), ArgValue::Value(Value::Num(18.0))],
                        rhs: Operand::Value(1.0),
                    }],
                },
            );
        });
        {
            let game = &mut script.rt.as_mut().unwrap().game;
            game.start_combat(ENEMY_A, FormId::PLAYER_REF);
            game.start_combat(ENEMY_B, FormId::PLAYER_REF);
        }

        let (mut app, dir) = kill_cam_test_app(script, VatsMode::default());
        app.insert_resource(crate::tweaks::TweakSettings { kill_cam_outside_vats: true, ..Default::default() });
        app.world_mut().resource_mut::<Time<Virtual>>().set_max_delta(Duration::from_secs(60));
        {
            let mut phys = app.world_mut().resource_mut::<PhysState>();
            phys.world.set_actor_volume(ENEMY_A.0, fnv_phys::HitVolume { feet: [0.0, 200.0, 0.0], radius: 20.0, height: 120.0, dead: true });
            phys.world.set_actor_volume(ENEMY_B.0, fnv_phys::HitVolume { feet: [50.0, 220.0, 0.0], radius: 20.0, height: 120.0, dead: true });
            phys.world.set_actor_volume(ENEMY_C.0, fnv_phys::HitVolume { feet: [-50.0, 240.0, 0.0], radius: 20.0, height: 120.0, dead: true });
        }
        let push_kill = |target: FormId| {
            let mut kills = crate::combat::PLAYER_KILLS.lock().unwrap();
            kills.clear();
            kills.push((target, WEAPON, Some(25)));
        };

        // 1. Skipped by KillCamSetting::LastEnemy while ENEMY_B still fights -> cooldown NOT burned.
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(ENEMY_A).or_default().dead = true;
        push_kill(ENEMY_A);
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert!(!cam.kill_playing());
            assert_eq!((cam.shown, cam.skipped, cam.off), (0, 1, 0));
            assert_eq!(cam.outside_wait, 0.0, "skipped LastEnemy kill must not burn cooldown");
        }

        // 2. Skipped by KillCamSetting::Off -> cooldown NOT burned.
        *app.world_mut().resource_mut::<KillCamSetting>() = KillCamSetting::Off;
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(ENEMY_B).or_default().dead = true;
        push_kill(ENEMY_B);
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert!(!cam.kill_playing());
            assert_eq!((cam.shown, cam.skipped, cam.off), (0, 1, 1));
            assert_eq!(cam.outside_wait, 0.0, "KillCamSetting::Off must not burn cooldown");
        }

        // 3. Re-enable LastEnemy (no enemies left fighting): real-time kill plays KC_PATH (action 18),
        //    NOT VATS_PATH (action 0), and starts fKillCameraCooldown (20 s).
        *app.world_mut().resource_mut::<KillCamSetting>() = KillCamSetting::LastEnemy;
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(ENEMY_C).or_default().dead = true;
        push_kill(ENEMY_C);
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert!(cam.kill_playing(), "real-time kill camera must start");
            assert_eq!(cam.show.as_ref().map(|s| s.shots.as_slice()), Some(&[KC_SHOT][..]), "must route via GetVATSValue(6, 18) *KC path");
            assert_eq!(cam.shown, 1);
            assert!((cam.outside_wait - 20.0).abs() < 1e-4, "expected 20.0 s cooldown, got {}", cam.outside_wait);
        }

        // 4. Camera finishes; 10 s later (still in cooldown) another kill is blocked.
        app.world_mut().resource_mut::<KillCam>().clear_test_show();
        app.world_mut().resource_mut::<Time<Virtual>>().advance_by(Duration::from_secs_f32(10.0));
        push_kill(ENEMY_A);
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert!(!cam.kill_playing(), "kill during fKillCameraCooldown must not trigger camera");
            assert_eq!(cam.shown, 1);
            assert!((cam.outside_wait - 10.0).abs() < 1e-4, "expected 10.0 s left, got {}", cam.outside_wait);
        }

        // 5. After 11 more virtual seconds (past 20 s cooldown), another real-time kill plays again.
        app.world_mut().resource_mut::<Time<Virtual>>().advance_by(Duration::from_secs_f32(11.0));
        push_kill(ENEMY_B);
        app.update();
        {
            let cam = app.world().resource::<KillCam>();
            assert!(cam.kill_playing(), "real-time kill after cooldown must trigger camera again");
            assert_eq!(cam.show.as_ref().map(|s| s.shots.as_slice()), Some(&[KC_SHOT][..]));
            assert_eq!(cam.shown, 2);
            assert!((cam.outside_wait - 20.0).abs() < 1e-4, "cooldown must reset to 20.0 s, got {}", cam.outside_wait);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
