//! Kinematic capsule character controller (player and NPC movement), over rapier's
//! `KinematicCharacterController` with Z up.
//!
//! The character is a vertical capsule standing on its feet point. Each fixed step the
//! caller gives a horizontal velocity and whether jump is pressed; the controller
//! applies gravity to its own vertical speed, sweeps the capsule through the world
//! (sliding along walls, climbing steps up to `step_height`, refusing slopes steeper than
//! `max_slope_deg`, snapping down to the ground on descents) and moves its kinematic body
//! so dynamic bodies collide with it. Every value of [`CharacterParams`] is an unknown of
//! the original game [hypothesis]; physics.md §6 lists what to capture.

use crate::air;
use crate::convert::{arr3, vec3};
use crate::world::{Key, Owner, PhysWorld, TERRAIN_SHELL};
use rapier3d::control::{CharacterAutostep, CharacterCollision, CharacterLength, KinematicCharacterController};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::query::{DefaultQueryDispatcher, PersistentQueryDispatcher, ShapeCastOptions};
use rapier3d::prelude::*;
use std::cell::RefCell;

#[derive(Default)]
struct ContactScratch {
    collisions: Vec<CharacterCollision>,
    step_hits: Vec<CharacterCollision>,
    touched: Vec<ColliderHandle>,
    walls: Vec<[f32; 2]>,
    manifolds: Vec<ContactManifold>,
}

thread_local! {
    // Plans never return borrows into this scratch. Each worker retains its own
    // ordered contact buffers across the characters it plans.
    static CONTACT_SCRATCH: RefCell<ContactScratch> = const { RefCell::new(ContactScratch {
        collisions: Vec::new(),
        step_hits: Vec::new(),
        touched: Vec::new(),
        walls: Vec::new(),
        manifolds: Vec::new(),
    }) };
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct CharacterParams {
    /// Capsule radius, game units [hypothesis].
    pub radius: f32,
    /// Total height, feet to top of head, game units ([`HEIGHT`]).
    pub height: f32,
    /// Shape of the bottom: 0 for a capsule's hemisphere; else a cone with its apex at
    /// the feet rising this many units per unit of horizontal distance to the full
    /// `radius` (physics.md §6.4.1: on an edge the game's player rests 1.46 units lower
    /// per unit it stands off the edge, which no rounded bottom allows).
    pub bottom_slope: f32,
    /// Radius of the flat tip of a cone bottom (0 for a point), game units.
    pub bottom_flat: f32,
    /// Highest ledge climbed without jumping [hypothesis].
    pub step_height: f32,
    /// How much of a step's top the character needs ahead of it to step up, game units
    /// (rapier's autostep `min_width`).
    pub step_width: f32,
    /// Highest riser climbed during a stair climb, game units: a riser above `step_height`
    /// and up to this is climbed only within [`STAIR_RUN`] of a step the character just
    /// went up, onto a walkable top deep enough to stand on ([`step_up_move`]'s tall
    /// step). The neoclassical free stairs' top riser is 32 (issue #5797, physics.md
    /// §6.9.6); 0 or `step_height` turns this off. [hypothesis: player reports that the
    /// original climbs those stairs without a jump; its limit is not measured.]
    pub stair_step_height: f32,
    /// Steepest walkable slope, degrees from horizontal; steeper slopes are slid down
    /// [hypothesis].
    pub max_slope_deg: f32,
    /// Apex height of a standing jump above the take-off point [observed: 61.6 above the
    /// standing feet, capture mv_trial, physics.md §6.3].
    pub jump_height: f32,
    /// Gap kept between the capsule and the world (numerical skin; not a game value).
    pub skin: f32,
    /// Fastest fall speed, units/s; `None` for no limit [hypothesis].
    pub max_fall_speed: Option<f32>,
    /// Mass used to push dynamic bodies; 0 disables pushing [hypothesis].
    pub push_mass: f32,
    /// Depth of the feet below a water surface at which a character that is not on the
    /// ground starts to swim [observed: a fall into Lake Mead stopped between 94.5 and
    /// 100.2 below the surface; physics.md §6.6].
    pub swim_depth: f32,
    /// Depth of the feet below a water surface at which a character on the ground starts
    /// to swim (walking into deep water), and below which a swimmer that reaches the
    /// ground keeps swimming. The game's player swims when it wades in deep enough
    /// [observed: the owner's play of the game, 2026-10-18], although no capture saw it
    /// (`sw_trial`, `sw_walkin`: the scripted player walked the bed to 308-355 below the
    /// surface; physics.md §6.6); the depth is [hypothesis]: deeper than the floating
    /// heights seen (102.5-107.4), so a swimmer that meets a bank walks out as the
    /// captures show and does not start swimming again; the eye is then just above the
    /// surface (about 123 above the feet, §6.3).
    pub wade_depth: f32,
    /// Depth of the feet below the surface where a swimming character floats; swimming up
    /// moves it only from this height or deeper [observed: 102.52; swimming up at 45° the
    /// feet rose one loop's step past it and sank back to it, physics.md §6.6].
    pub float_depth: f32,
    /// Speed at which a swimming character above its floating height sinks to it, units/s
    /// [observed: 12.0-12.5, physics.md §6.6].
    pub swim_sink_speed: f32,
    /// A jump out of the water rises this many times `jump_height` [observed: apex 124.2
    /// against 61.6 on land; `fJumpSwimmingMult` reads 2; physics.md §6.6].
    pub swim_jump_mult: f32,
    /// Horizontal motion in the air and after landings follows the game's rules
    /// ([`crate::air`]: the velocity approaches the keys' velocity in the air, a fixed
    /// speed profile after a landing) [observed, physics.md §6.4.1]; off, the keys'
    /// velocity applies at once everywhere.
    pub air_control: bool,
}

/// The player's height, feet to the top of the head [observed: capture pc_head, standing
/// jumps in Doc Mitchell's house stopped by a level beam (head 130.5 above the feet with
/// the beam's 0.7 shell) and by a ceiling sloping 20° (130.0 at the axis); with the cone
/// top this height puts all five apexes within 0.9 units, the beam's 0.9 high and the
/// slope's 0.8 low (physics.md §6, capsule height); the editor documentation says 128
/// (level-design.md)]. Crouching keeps it (sneaking
/// jumped as high; a crouched height is not captured).
pub const HEIGHT: f32 = 128.9;

/// Crouched capsule height share when the optional `sneak-bounding-box` setting (#3845)
/// is active [design: shrinks standing height 128.9 to ~79.9 game units, clearing low
/// openings while keeping cone ends and crouched eye height well inside the collider].
pub const CROUCH_HEIGHT_SCALE: f32 = 0.62;

/// Steepest slope walked by actors [design, #2511]: 56 degrees leaves about 1.7
/// degrees below the default cone face (atan(1.58), physics.md §6.4.1/§6.9), so a thin
/// wall's edge cannot be climbed along that face beyond `step_height`. It still admits
/// the 46–49-degree paths cited in docs/design/navmesh.md §5. Shared with the engine's
/// `npc_params` and the synthetic controller tests; not a measured original-game limit.
pub const ACTOR_MAX_SLOPE_DEG: f32 = 56.0;

/// Steepest slope the player walks up, the default for [`CharacterParams`]
/// [hypothesis, inside an observed range]: the original's player walked up banks of
/// 45.1-45.4 degrees and stood below 49.3 and 58.3 (physics.md §6.6, leaving the water),
/// so its limit lies between 45.4 and 49.3; 47 is the middle. 45 stopped the player on
/// Lonesome Road's false stair, whose treads are 45.5 degrees (#6041, physics.md §6.9.3).
pub const PLAYER_MAX_SLOPE_DEG: f32 = 47.0;

/// A dynamic body heavier than this (its Havok mass, as the model stores it) is not
/// pushed by a character walking into it: the character stops at it as at a wall
/// [design: the cars (MSTT `Car01`–`Car03`, Havok mass 600–1000) and the motorcycles
/// (600) do not move when the game's player runs into them, owner's playtest lists 5
/// item 59 and 7 item 37; what the game's character does to a heavy body is not captured;
/// the clutter the `pc_push` capture pushed weighs a few units; physics.md §6.10].
/// Shots, explosions and grabs still move such a body.
pub const PUSH_MAX_MASS: f32 = 250.0;

/// The collision and solver group of the characters' kinematic bodies: bodies heavier
/// than [`PUSH_MAX_MASS`] leave it out of their filters (`PhysWorld::insert_ref`).
pub(crate) const CHARACTER_SOLVER: Group = Group::GROUP_32;

impl Default for CharacterParams {
    /// Placeholders sized for a human at 70 units per metre (physics.md §6), except the
    /// jump height, measured in game (§6.3).
    fn default() -> Self {
        CharacterParams {
            radius: 22.0,
            height: HEIGHT,
            bottom_slope: 1.58,
            bottom_flat: 3.2,
            step_height: 24.0,
            step_width: 22.0,
            stair_step_height: 34.0,
            max_slope_deg: PLAYER_MAX_SLOPE_DEG,
            jump_height: 61.6,
            skin: 0.5,
            max_fall_speed: None,
            push_mass: 80.0,
            swim_depth: 100.0,
            wade_depth: 115.0,
            float_depth: 102.5,
            swim_sink_speed: 12.1,
            swim_jump_mult: 2.0,
            air_control: true,
        }
    }
}

impl CharacterParams {
    /// Gap the capsule keeps from a support whose contact shell is `shell` (game units):
    /// the shell, never less than the numerical `skin`. The one rule for where a
    /// character rests, used by the walking controller and by the arrival after a
    /// teleport (physics.md §6.2) [observed: rest heights above terrain and statics; that
    /// the excess is a shell is [hypothesis]].
    pub fn rest_gap(&self, shell: f32) -> f32 {
        if shell.is_finite() {
            shell.max(self.skin)
        } else {
            self.skin
        }
    }
}

/// Per-step input.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CharacterInput {
    /// Desired horizontal velocity (x, y), units/s.
    pub velocity: [f32; 2],
    /// Per-axis horizontal velocity override (x, y), units/s (`None` uses normal movement
    /// rules). Replaces the computed horizontal velocity on that axis for this step rather
    /// than adding to movement keys (e.g. script `SetActorVelocity`) [design].
    pub override_velocity: [Option<f32>; 2],
    /// Vertical velocity override while swimming, units/s (positive up): replaces
    /// [`swim_vertical`]'s speed for this step, which otherwise replaces any speed set on
    /// the character before it. Not read out of the water, where the caller sets
    /// [`Character::vertical_speed`] once and gravity takes it from there. What the game
    /// does with a script's `SetActorVelocity` on a swimmer is not known [design].
    pub override_vertical: Option<f32>,
    pub jump: bool,
    /// Desired vertical velocity while swimming, units/s (positive up), e.g. the forward
    /// speed times the sine of the view pitch: the game swims along the view [observed,
    /// physics.md §6.6]. Ignored on land.
    pub vertical: f32,
    /// Horizontal view direction (x, y), when known: after a landing a key pointing behind
    /// it plays the backward landing profile ([`crate::air`]); `None` plays the forward one.
    pub view: Option<[f32; 2]>,
}

/// What one step did.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CharacterStep {
    /// Feet position after the step.
    pub feet: [f32; 3],
    pub grounded: bool,
    pub sliding: bool,
    /// Downward speed at touchdown, when this step landed: where the fall met the ground,
    /// not at the step's end, so the same at every physics rate.
    pub landed_speed: Option<f32>,
    /// This step applied an upward jump impulse.
    #[serde(skip)]
    pub jump_started: bool,
    /// Gap kept from the support this step ([`CharacterParams::rest_gap`]).
    pub gap: f32,
    /// Swimming after the step.
    pub swimming: bool,
    /// Entities touched during the step, sorted.
    pub touched: Vec<Owner>,
}

#[derive(Debug, Clone)]
pub struct Character {
    pub id: u32,
    pub params: CharacterParams,
    body: RigidBodyHandle,
    pub(crate) shape: SharedShape,
    /// Feet position (bottom of the capsule).
    pub feet: [f32; 3],
    /// Vertical speed, units/s (positive up).
    pub vertical_speed: f32,
    pub grounded: bool,
    /// Reference colliders on these layers do not block the character; default
    /// [`crate::layers::character_ignores`] [hypothesis].
    pub ignore_layers: crate::layers::LayerSet,
    /// Gap kept from the support (the controller's offset), from the last support found
    /// ([`CharacterParams::rest_gap`]).
    pub gap: f32,
    /// Swimming (physics.md §6.6): no gravity, the input's vertical velocity applies.
    /// Kept by [`PhysWorld::place_character`], as the game keeps it across `SetPos`
    /// [observed].
    pub swimming: bool,
    /// Horizontal velocity of the last step, units/s (what the air rules start from).
    pub velocity: [f32; 2],
    /// A movement key was held when the character left the ground: in the air it
    /// approaches the keys' full velocity, not the small air control ([`crate::air`]).
    pub air_full: bool,
    /// Seconds since the last landing while on the ground, for the landing speed profile;
    /// `None` once it is over, or when the character never landed.
    pub since_landing: Option<f32>,
    /// Seconds since the character left the ground (0 on the ground).
    pub air_time: f32,
    /// Feet height where the character walked off the ground (left it without jumping,
    /// e.g. running down a hill or over a small edge); `None` on the ground, after a jump
    /// and after a placement. While the ground below is within `step_height` of this
    /// height the character is put on it, as a step down (see [`move_character`]).
    ///
    /// [`move_character`]: PhysWorld::move_character
    pub walked_off_z: Option<f32>,
    /// Highest feet height since the character left the ground (`None` on the ground):
    /// a landing starts the landing speed profile only after a drop of more than
    /// `step_height` from it (see [`landing_profile`]).
    pub air_top_z: Option<f32>,
    /// How far the feet were above the nearest support below at the start of the last
    /// step (beyond the gap kept from it), game units; `None` when nothing was within the
    /// support search (`step_height` and the terrain shell twice, plus the step's fall).
    /// For the animations: a character this close to the ground is not falling.
    pub ground_gap: Option<f32>,
    /// Other characters do not block this one: its caller keeps characters apart by
    /// other means. (Off, the controller also carries a character along with any
    /// kinematic body that comes within its contact distance, another character's
    /// included, as with a moving platform [observed: an actor walking past the standing
    /// player took it along at its own speed from 3.5 units away, rapier 0.36.0].)
    pub passes_characters: bool,
    /// Steps climbed by [`step_up_move`] (a count for reports).
    pub stepped: u32,
    /// The height a run of [`step_up_move`]'s steps started from ([`crest_base`]), kept
    /// while the steps perch the cone on edges: [`on_crest`] climbs edges up to
    /// `step_height` above it, not above feet that earlier steps of the run raised. `None`
    /// outside such a run: cleared when a step starts on walkable ground, in the air or
    /// with a jump, and by a placement.
    perch_base: Option<f32>,
    /// The stair climb's state (issue #5797, [`StairClimb`]).
    stair: StairClimb,
    /// Hold this character where it is while it is stuck ([`Held`]): a step whose sweep
    /// ran out of the controller's sweeps without moving it is not swept again until
    /// [`STUCK_RETRY_SECS`] have passed. Off by default (the player, the tools' probes);
    /// the game turns it on for the actors it walks.
    pub hold_when_stuck: bool,
    /// Direction-sensitive stuck hold for player-controlled characters: holds only while
    /// the same horizontal movement direction keeps being pushed into an impassable corner
    /// or crease, breaking out immediately on any direction change, stop, jump, or after
    /// [`PLAYER_STUCK_RETRY_SECS`] [design].
    pub hold_when_stuck_same_input: bool,
    /// Idle hold for stationary grounded NPCs on fixed support colliders: skips repeated
    /// zero-velocity sweeps for [`IDLE_STATIC_RETRY_SECS`] and breaks out immediately on
    /// any movement input, jump, feet change, or support removal [design].
    pub hold_when_idle_static: bool,
    held: Option<Held>,
    /// Steps held so far ([`Self::hold_when_stuck`], a count for reports).
    pub held_steps: u32,
    /// Put this character on the nearest free spot when it is pinned by the feet
    /// ([`PhysWorld::move_character`], [`PINNED_SECS`]): on the ground, asked to move or
    /// jump, it neither moves nor has room to rise because an edge overhangs its bottom
    /// cone (issue #6935). Off by default; the game turns it on for the player.
    pub free_when_pinned: bool,
    /// Seconds the character has been pinned by the feet so far.
    pinned_for: f32,
    /// The head is tucked by [`HEAD_GIVE`] (issue #6053): a step-up took the character
    /// under a ceiling its whole height does not fit under, and the controller moves the
    /// shorter shape until the whole character fits again ([`PhysWorld::plan_move`]). The
    /// body's own collider keeps the whole height.
    tucked: bool,
    /// The last time it was freed ([`Self::free_when_pinned`]), for the caller to report
    /// and take: where it was pinned and where it was put.
    pub freed: Option<Freed>,
    /// Layered owner-keyed movement modifiers (gravity, air control, speed) [design: Code Mods 0.2 Phase 2B].
    pub modifiers: crate::movement_mod::CharacterModifiers,
    /// Ground support and blocking-wall contact snapshot from the last step.
    pub ground_info: crate::movement_mod::GroundInfo,
    /// When `true` (or when Phase 2B modifiers/tethers are active), compute `ground_info`
    /// slope/material/wall contacts during `plan_sweeps`; `false` skips extra lookups for
    /// unmodded characters so vanilla NPCs pay zero extra cost per substep [design].
    pub track_ground_info: bool,
    /// Active owner-keyed pendulum/spring tether solved inside `plan_sweeps`.
    pub tether: Option<crate::movement_mod::TetherState>,
    /// Explicit velocity override consumed on the next fixed substep without walking intent erasing it.
    pending_velocity: Option<[f32; 3]>,
    /// Accumulated explicit velocity impulse consumed on the next fixed substep.
    pending_impulse: Option<[f32; 3]>,
}

/// A character freed from a pin by the feet ([`Character::free_when_pinned`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Freed {
    /// Where its feet were pinned.
    pub from: [f32; 3],
    /// Where they were put.
    pub to: [f32; 3],
    /// How far above the feet the edge that held it down was met, game units.
    pub overhang: f32,
}

/// How long a character asked to move stays pinned by the feet before it is put on the
/// nearest free spot ([`Character::free_when_pinned`]), seconds [design, #6935: long enough
/// that a step against a wall under a ledge does not count, short of the player giving up].
pub const PINNED_SECS: f32 = 0.5;
/// A step that moves the feet less than this, game units, makes no headway [design].
const PINNED_HEADWAY: f32 = 0.25;
/// The rings searched for a free spot around a pinned character, game units: every
/// [`FREE_RING`] out to [`FREE_REACH`] [design, #6935: a few body widths; the boulder
/// hollow's way out lies a ring or two away].
const FREE_RING: f32 = 8.0;
const FREE_REACH: f32 = 96.0;
/// Directions tried on each ring.
const FREE_DIRECTIONS: usize = 16;

/// A character held where it got stuck ([`Character::hold_when_stuck`]): rapier's
/// controller sweeps the shape at most [`CONTROLLER_SWEEPS`] times a move, sliding along
/// each surface it meets; pressed into a crease between two meshes every slide meets the
/// other surface and the controller's normal nudge keeps the motion left over above its
/// stop threshold, so each step used all of them, with the autostep's casts and a contact
/// pass for the ground after each, and went nowhere [observed: rapier 0.36.0 source
/// `move_shape`; in the 50-a-side battle an actor between terrain and a canyon rock's
/// mesh took 3 ms a step, one between two yuccas' meshes 22 ms, against about 0.1 ms,
/// 20 sweeps every step and the feet not moved, issue #1797]. The step that finds it so
/// holds it: the steps after it return the same standing result without sweeping, and
/// the step [`STUCK_RETRY_SECS`] after the one that held it is a full move again, which
/// moves it on when the way is free (or holds it again).
#[derive(Debug, Clone)]
struct Held {
    /// Where it stands; moved elsewhere (placed, or its feet set), it is not held.
    feet: [f32; 3],
    /// Seconds held since the move that found it stuck (the steps' `dt` summed).
    secs: f32,
    touched: Vec<Owner>,
    /// Normalized horizontal velocity direction that triggered a direction-sensitive hold
    /// (`None` for unconditional `hold_when_stuck`).
    dir: Option<[f32; 2]>,
    retry_secs: f32,
    /// True when holding a stationary grounded NPC on a fixed support collider (breaks
    /// immediately on any movement input, jump, feet change, or support removal) [design].
    idle_static: bool,
    /// Fixed support collider handle for `idle_static` holds, checked O(1) each substep.
    support: Option<ColliderHandle>,
}

/// Retry interval for [`Character::hold_when_stuck_same_input`] (seconds): re-probes 10x/s
/// while the same direction is held, and breaks out immediately on any turn/stop/jump [design].
const PLAYER_STUCK_RETRY_SECS: f32 = 0.1;
/// Retry interval for stationary grounded NPCs on fixed support colliders (seconds):
/// re-probes 4x/s while stationary and breaks out immediately on any input or support removal [design].
const IDLE_STATIC_RETRY_SECS: f32 = 0.25;

fn horizontal_dir(v: [f32; 2]) -> Option<[f32; 2]> {
    let l = v[0].hypot(v[1]);
    (l > 1e-3).then(|| [v[0] / l, v[1] / l])
}

/// The sweeps rapier's character controller makes at most in one move [documented:
/// rapier3d 0.36.0 `KinematicCharacterController::move_shape`, `max_iters = 20`]; a move
/// that met something on each of them used them all.
const CONTROLLER_SWEEPS: usize = 20;

/// A held character's full move comes this long after the move that held it, seconds: a
/// third of a second, which was 20 steps at 60 a second [engineering choice: the residents'
/// own stuck rule moves an actor on along its path after a second; a stuck actor's move
/// was 3-22 ms, issue #1797]. In seconds, so a held character waits as long at any step
/// rate (`PhysParams::dt`: 40 steps at 120 a second).
pub const STUCK_RETRY_SECS: f32 = 1.0 / 3.0;

/// Whether `elapsed` seconds, summed from steps of `dt`, have reached `secs`: true from the
/// step that brings the sum within half a step of it, so the sum's rounding never adds or
/// drops a step (20 steps of 1/60 s reach a third of a second however the sum rounds).
pub fn secs_reached(elapsed: f32, secs: f32, dt: f32) -> bool {
    elapsed + dt * 0.5 >= secs
}


impl Character {
    /// This character's key, for query filters (e.g. to keep its own activation ray from
    /// hitting its capsule).
    pub fn key(&self) -> Key {
        Key::Character(self.id)
    }

    /// Current 3D velocity in game units/s (`[vx, vy, vz]`), bounded to `MAX_CHAR_SPEED`.
    pub fn get_velocity(&self) -> [f32; 3] {
        let base = self.pending_velocity.unwrap_or([self.velocity[0], self.velocity[1], self.vertical_speed]);
        let imp = self.pending_impulse.unwrap_or([0.0; 3]);
        let sum = [
            (f64::from(base[0]) + f64::from(imp[0])) as f32,
            (f64::from(base[1]) + f64::from(imp[1])) as f32,
            (f64::from(base[2]) + f64::from(imp[2])) as f32,
        ];
        crate::movement_mod::clamp_vec3_length(sum, crate::movement_mod::MAX_CHAR_SPEED).unwrap_or([0.0; 3])
    }

    /// Set the character's 3D velocity in game units/s (clamped to `MAX_CHAR_SPEED`),
    /// preserved across the next fixed substep so walking intent cannot overwrite it.
    /// Rejects non-finite vectors.
    pub fn set_velocity(&mut self, vel: [f32; 3]) -> bool {
        let Some(clamped) = crate::movement_mod::clamp_vec3_length(vel, crate::movement_mod::MAX_CHAR_SPEED) else {
            return false;
        };
        self.velocity = [clamped[0], clamped[1]];
        self.vertical_speed = clamped[2];
        self.pending_velocity = Some(clamped);
        self.pending_impulse = None;
        self.held = None;
        true
    }

    /// Add a 3D velocity impulse in game units/s to be applied on the next fixed substep.
    /// Both the incoming impulse and accumulated `pending_impulse` are clamped to
    /// `MAX_CHAR_SPEED` so repeated huge finite calls can never overflow to `Inf`.
    /// Rejects non-finite vectors.
    pub fn add_impulse(&mut self, impulse: [f32; 3]) -> bool {
        let Some(imp) = crate::movement_mod::clamp_vec3_length(impulse, crate::movement_mod::MAX_CHAR_SPEED) else {
            return false;
        };
        let prev = self.pending_impulse.unwrap_or([0.0; 3]);
        let summed = [
            (f64::from(prev[0]) + f64::from(imp[0])) as f32,
            (f64::from(prev[1]) + f64::from(imp[1])) as f32,
            (f64::from(prev[2]) + f64::from(imp[2])) as f32,
        ];
        let Some(clamped) = crate::movement_mod::clamp_vec3_length(summed, crate::movement_mod::MAX_CHAR_SPEED) else {
            return false;
        };
        self.pending_impulse = Some(clamped);
        self.held = None;
        true
    }

    /// Enable or disable per-substep `ground_info` material/wall tracking on this character.
    pub fn set_track_ground_info(&mut self, enabled: bool) {
        self.track_ground_info = enabled;
    }

    /// Surface slope, material, ground distance, and blocking-wall contact from the last step.
    pub fn ground_info(&self) -> crate::movement_mod::GroundInfo {
        self.ground_info
    }

    /// Attach or replace an owner-keyed pendulum/spring tether on this character.
    pub fn attach_tether(&mut self, spec: crate::movement_mod::TetherSpec) -> Result<(), crate::movement_mod::TetherError> {
        spec.validate()?;
        self.tether = Some(crate::movement_mod::TetherState::new(spec, self.feet));
        self.held = None;
        Ok(())
    }

    /// Update an existing tether owned by `owner`. Returns `Ok(false)` when no matching tether is attached.
    pub fn update_tether(
        &mut self,
        owner: &str,
        anchor_pos: [f32; 3],
        rest_length: f32,
        stiffness: f32,
        damping: f32,
        mode: crate::movement_mod::TetherMode,
    ) -> Result<bool, crate::movement_mod::TetherError> {
        let Some(existing) = self.tether.as_mut().filter(|t| t.spec.owner == owner) else {
            return Ok(false);
        };
        let mut next = existing.spec.clone();
        next.anchor_pos = anchor_pos;
        next.rest_length = rest_length;
        next.stiffness = stiffness;
        next.damping = damping;
        next.mode = mode;
        next.validate()?;
        existing.spec = next;
        existing.publish(self.feet);
        self.held = None;
        Ok(true)
    }

    /// Detach any active tether. Returns `true` if a tether was present.
    pub fn detach_tether(&mut self) -> bool {
        self.tether.take().is_some()
    }

    /// Detach the active tether only if it belongs to `owner`.
    pub fn detach_tether_for_owner(&mut self, owner: &str) -> bool {
        if self.tether.as_ref().is_some_and(|t| t.spec.owner == owner) {
            self.tether = None;
            true
        } else {
            false
        }
    }

    /// Inspect the active tether state (including committed anchor & actor attach positions).
    pub fn tether_state(&self) -> Option<&crate::movement_mod::TetherState> {
        self.tether.as_ref()
    }

    /// Retire every movement modifier layer and tether owned by `owner`.
    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let mut removed = self.modifiers.retire_owner(owner);
        if self.detach_tether_for_owner(owner) {
            removed += 1;
        }
        removed
    }

    /// Capsule centre in rapier's units (`k` per game unit).
    fn center(&self, k: f32) -> Vector {
        (vec3(self.feet) + Vector::Z * (self.params.height / 2.0)) * k
    }

    /// Whether the head can be tucked by [`HEAD_GIVE`]: the shorter shape keeps both ends.
    fn can_tuck(&self) -> bool {
        self.params.height - HEAD_GIVE > 2.0 * self.params.radius
    }

    /// Give the character the shape with the head tucked by [`HEAD_GIVE`], the feet where
    /// they are; returns the whole height and shape for [`Self::untuck`].
    fn tuck(&mut self, k: f32) -> (f32, SharedShape) {
        let full = (self.params.height, self.shape.clone());
        self.params.height -= HEAD_GIVE;
        self.shape = capsule(&self.params, k);
        full
    }

    fn untuck(&mut self, (height, shape): (f32, SharedShape)) {
        self.params.height = height;
        self.shape = shape;
    }

    fn controller(&self, k: f32) -> KinematicCharacterController {
        let p = &self.params;
        KinematicCharacterController {
            up: Vector::Z,
            // Walls and anything swept against keep a static shell's gap; the support's own
            // (larger on terrain) is kept by `move_character`'s settling on the support.
            offset: CharacterLength::Absolute(self.gap.min(WALL_GAP).max(p.skin) * k),
            slide: true,
            autostep: (p.step_height > 0.0).then_some(CharacterAutostep {
                max_height: CharacterLength::Absolute(p.step_height * k),
                min_width: CharacterLength::Absolute(p.step_width * k),
                include_dynamic_bodies: false,
            }),
            max_slope_climb_angle: p.max_slope_deg.to_radians(),
            min_slope_slide_angle: p.max_slope_deg.to_radians(),
            // Snapping down onto the ground is `move_character`'s (with each support's gap).
            snap_to_ground: None,
            ..Default::default()
        }
    }
}

/// How far above and below a place [`PhysWorld::character_spot`] looks for what stands
/// under it, game units [design: up as far as `PhysState::add_npc`'s ray in the game,
/// down far less than its 400, to stay on the level asked for: navmesh heights follow the
/// collision only roughly].
const SPOT_UP: f32 = 48.0;
const SPOT_DOWN: f32 = 96.0;
/// Rays down a place, each from just under the nearest surface the last one met [design:
/// one ray meets a collider once, so a second finds another floor of the same mesh; a
/// third for a mesh with three in reach, more than a window this short holds].
const SPOT_RAYS: usize = 3;
/// The heights over its support a body is tried at, in shares of `step_height` [design:
/// a ray finds the support under the feet's middle; a cone that wide standing on a stair
/// rests on the next step's edge, higher than that, as it does walking there].
const SPOT_LIFTS: [f32; 3] = [0.0, 0.5, 1.0];
/// A ray up from the landscape meets a skin laid on it at its top within this, game units
/// ([`PhysWorld::character_spot`]) [design, #4826: the same triangle met from below].
const SKIN_SAME: f32 = 0.5;

/// Why [`PhysWorld::character_spot`] found no place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpotRefused {
    /// Nothing to stand on near the height asked for.
    NoSupport,
    /// There is ground, but the body does not fit over it.
    NoRoom,
}

/// The character's shape around its centre (half the height above the feet): a vertical
/// capsule, or with `bottom_slope` a cylinder with a cone at each end (convex hull of
/// rings of [`RING_POINTS`] points circumscribing the radius). The top mirrors the bottom
/// [hypothesis: capture pc_head (physics.md §6, capsule height) does not separate the top's
/// shape; a flat top at this height stopped 5-8 units low under the sloping ceiling, the
/// cone 0.8].
fn capsule(p: &CharacterParams, k: f32) -> SharedShape {
    let half = p.height / 2.0;
    let flat = p.bottom_flat.clamp(0.0, p.radius);
    let cone = p.bottom_slope * (p.radius - flat);
    if p.bottom_slope > 0.0 && 2.0 * cone < p.height {
        if let Some(shape) = crate::tapered_cylinder::TaperedCylinder::new(p.radius, flat, half, cone, k, RING_POINTS) {
            return SharedShape(std::sync::Arc::new(crate::hull::Hull::tapered(shape)));
        }
    }
    let half = (half - p.radius).max(0.0) * k;
    SharedShape::capsule(Vector::Z * -half, Vector::Z * half, p.radius * k)
}

/// Points per ring of a cone-bottomed character shape [engineering choice: the polygon
/// circumscribes the circle, so the radius is reached between points and exceeded by
/// under 0.3% at them].
const RING_POINTS: usize = 48;

/// The most of its height the two cones of a [`PhysWorld::body_spot`] body may take
/// together [design: a low wide body keeps an upright side].
const BODY_CONES: f32 = 0.9;

impl PhysWorld {
    /// Add a character standing with its feet at `feet`.
    pub fn add_character(&mut self, id: u32, params: CharacterParams, feet: [f32; 3]) -> Character {
        let shape = capsule(&params, self.k);
        let owner = Owner::Character { id };
        let mut c = Character {
            id,
            params,
            body: RigidBodyHandle::invalid(),
            shape,
            feet,
            vertical_speed: 0.0,
            grounded: false,
            ignore_layers: crate::layers::character_ignores(),
            gap: params.skin,
            swimming: false,
            velocity: [0.0, 0.0],
            air_full: false,
            since_landing: None,
            air_time: 0.0,
            walked_off_z: None,
            air_top_z: None,
            ground_gap: None,
            passes_characters: false,
            stepped: 0,
            perch_base: None,
            stair: StairClimb::default(),
            hold_when_stuck: false,
            hold_when_stuck_same_input: false,
            hold_when_idle_static: false,
            held: None,
            held_steps: 0,
            free_when_pinned: false,
            pinned_for: 0.0,
            tucked: false,
            freed: None,
            modifiers: crate::movement_mod::CharacterModifiers::default(),
            ground_info: crate::movement_mod::GroundInfo::default(),
            track_ground_info: false,
            tether: None,
            pending_velocity: None,
            pending_impulse: None,
        };
        let body =
            self.insert_body(RigidBodyBuilder::kinematic_position_based().translation(c.center(self.k)).user_data(owner.encode()));
        let groups = InteractionGroups::new(CHARACTER_SOLVER, Group::ALL, InteractionTestMode::And);
        self.w.insert_collider(ColliderBuilder::new(c.shape.clone()).user_data(owner.encode()).collision_groups(groups).solver_groups(groups), Some(body));
        c.body = body;
        self.mark_dirty(crate::world::DirtyBy::Bodies);
        c
    }

    /// Visit the solid surfaces at the controller's skin gap and corpse volumes
    /// within one additional capsule radius. The latter is a proximity channel
    /// and does not make corpses block the controller.
    pub fn visit_character_contacts(
        &self,
        c: &Character,
        interested: impl Fn(Owner) -> bool,
        mut visit: impl FnMut(crate::contacts::ContactSide, bool),
    ) {
        let pos = Pose::from_translation(c.center(self.k));
        let touch = (c.gap.max(c.params.skin) + 0.0625) * self.k;
        let near_corpse = touch + c.params.radius * self.k;
        let bounds = c.shape.compute_aabb(&pos).loosened(near_corpse);
        let filter = QueryFilter::default().exclude_sensors().exclude_rigid_body(c.body);
        let query = self.w.query_pipeline_with_filter(filter);
        let mut manifolds: Vec<ContactManifold> = Vec::new();
        for (handle, collider) in query.intersect_aabb_conservative(bounds) {
            let Some(owner) = Owner::decode(collider.user_data) else { continue };
            if !interested(owner) {
                continue;
            }
            let corpse = matches!(owner, Owner::Actor { layer: crate::layers::DEAD_BIP, .. });
            if !corpse && !solid_owner(Some(owner), c.ignore_layers, c.passes_characters) {
                continue;
            }
            let distance = if corpse { near_corpse } else { touch };
            manifolds.clear();
            let _ = DefaultQueryDispatcher.contact_manifolds(
                &pos.inv_mul(collider.position()), c.shape.as_ref(), collider.shape(),
                distance, &mut manifolds, &mut None,
            );
            if manifolds.iter().any(|m| m.points.iter().any(|p| p.dist <= distance)) {
                visit(self.contact_side(handle, owner, collider), corpse);
            }
        }
    }

    pub fn remove_character(&mut self, c: Character) {
        self.remove_body(c.body);
    }

    /// Hand character `c` over from world `from` to this one (a seamless door's crossing,
    /// #5771): its body is taken out of `from` and one with the same parameters put in here,
    /// its feet at `feet`, moving at `velocity` (horizontal, then vertical, units/s, in this
    /// world's frame: the caller maps it through the doorway). The rest of its state goes
    /// with it as it was: on the ground or in the air (the air rules', the landing
    /// profile's and swimming's state), its switches and counts; the heights it keeps (where
    /// it walked off, its highest point in the air, a step-up run's base) move with the
    /// feet. It is no longer held where it got stuck ([`Held`]): it was moved [design,
    /// #5771].
    pub fn move_character_to(&mut self, from: &mut PhysWorld, c: Character, feet: [f32; 3], velocity: [f32; 3]) -> Character {
        from.remove_body(c.body);
        let rise = feet[2] - c.feet[2];
        let moved = |z: Option<f32>| z.map(|z| z + rise);
        let added = self.add_character(c.id, c.params, feet);
        Character {
            body: added.body,
            shape: added.shape,
            feet,
            velocity: [velocity[0], velocity[1]],
            vertical_speed: velocity[2],
            walked_off_z: moved(c.walked_off_z),
            air_top_z: moved(c.air_top_z),
            perch_base: moved(c.perch_base),
            held: None,
            tucked: false,
            ..c
        }
    }

    /// Resize `c`'s capsule height (keeping `c.feet` fixed), for the optional
    /// `sneak-bounding-box` setting (#3845). When growing taller (standing up), verifies
    /// headroom above `c.feet` and returns `false` without resizing if overhead geometry
    /// blocks it [design: `docs/spec-notes/sneak-bounding-box.md`].
    pub fn set_character_height(&mut self, c: &mut Character, height: f32) -> bool {
        if !height.is_finite() || height <= 2.0 * c.params.radius {
            return false;
        }
        if (c.params.height - height).abs() < 1e-3 {
            return true;
        }
        let mut next_params = c.params;
        next_params.height = height;
        let next_shape = capsule(&next_params, self.k);
        if height > c.params.height {
            let mut probe = c.clone();
            probe.params = next_params;
            probe.shape = next_shape.clone();
            let lift = c.params.skin.max(0.5);
            let test_feet = [c.feet[0], c.feet[1], c.feet[2] + lift];
            if !self.queries().character_overlap(&probe, test_feet).is_empty() {
                return false;
            }
        }
        c.params.height = height;
        c.shape = next_shape;
        let colliders: Vec<ColliderHandle> = self.w.bodies[c.body].colliders().to_vec();
        for col in colliders {
            self.w.colliders[col].set_shape(c.shape.clone());
        }
        let center = c.center(self.k);
        self.w.bodies[c.body].set_translation(center, true);
        self.body_placed(c.body);
        self.mark_dirty(crate::world::DirtyBy::Bodies);
        true
    }

    /// Move a character teleport-style (no sweep), e.g. on a door transition.
    pub fn place_character(&mut self, c: &mut Character, feet: [f32; 3]) {
        c.feet = feet;
        c.vertical_speed = 0.0;
        c.grounded = false;
        c.velocity = [0.0, 0.0];
        c.since_landing = None;
        c.walked_off_z = None;
        c.air_top_z = None;
        c.held = None;
        c.perch_base = None;
        c.stair = StairClimb::default();
        c.pinned_for = 0.0;
        c.tucked = false;
        c.pending_velocity = None;
        c.pending_impulse = None;
        c.ground_info = crate::movement_mod::GroundInfo::default();
        if let Some(tether) = c.tether.as_mut() {
            tether.publish(feet);
        }
        let center = c.center(self.k);
        self.w.bodies[c.body].set_translation(center, true);
        // A body that had gone to sleep (a character not moved for a while) stayed where
        // it was put while the character walked on [observed: test
        // `a_placed_character_takes_its_body_along`, rapier 0.36.0; the query before the
        // next step consumed its wake-up, as for a sleeping body that is struck].
        self.body_placed(c.body);
    }

    /// Feet where `c` could be put down near `at`, without the way there counting (for
    /// moving it past what blocks it): a walkable support on the level of `at` (of the
    /// surfaces found from [`SPOT_UP`] above to [`SPOT_DOWN`] below, the one nearest its
    /// height; never an actor or a dynamic body) and room for `c`'s own shape over it,
    /// at the gap a character rests at or, on uneven ground, up to a step above that.
    /// [`Queries::character_overlap`] says what counts as in the way.
    ///
    /// [`Queries::character_overlap`]: crate::world::Queries::character_overlap
    pub fn character_spot(&mut self, c: &Character, at: [f32; 3]) -> Result<[f32; 3], SpotRefused> {
        self.character_spot_but(c, at, &|_| false)
    }

    /// [`PhysWorld::character_spot`], with what `passes` names not taking up room.
    fn character_spot_but(&mut self, c: &Character, at: [f32; 3], passes: &dyn Fn(&crate::world::Owner) -> bool) -> Result<[f32; 3], SpotRefused> {
        if !at.iter().all(|v| v.is_finite()) {
            return Err(SpotRefused::NoSupport);
        }
        let p = &c.params;
        let filter = crate::world::Filter { exclude_layers: c.ignore_layers, no_dynamic: true, no_actors: true, ..Default::default() };
        let q = self.queries();
        let (mut top, bottom) = (at[2] + SPOT_UP, at[2] - SPOT_DOWN);
        // Walkable surfaces met: (rest height, distance from `at`, the hit).
        let mut supports: Vec<(f32, f32, crate::world::RayHit)> = Vec::new();
        for _ in 0..SPOT_RAYS {
            let hits = q.ray_all([at[0], at[1], top], [0.0, 0.0, -1.0], top - bottom, &filter);
            for hit in hits.iter().filter(|h| h.normal[2] >= p.max_slope_deg.to_radians().cos()) {
                supports.push((hit.point[2] + p.rest_gap(hit.shell), (hit.point[2] - at[2]).abs(), *hit));
            }
            let Some(nearest) = hits.first() else { break };
            top = nearest.point[2] - 0.5;
            if top <= bottom {
                break;
            }
        }
        let Some(&(z, _, low)) = supports.iter().min_by(|a, b| a.1.total_cmp(&b.1)) else { return Err(SpotRefused::NoSupport) };
        let fits = |z: f32| SPOT_LIFTS.iter().map(|share| [at[0], at[1], z + share * p.step_height]).find(|&feet| q.character_overlap(c, feet).iter().all(passes));
        if let Some(feet) = fits(z) {
            return Ok(feet);
        }
        // The landscape under a skin laid on it (a road or path mesh over the ground): the
        // skin's top, when the first thing over the landscape there is that very surface
        // [design, #4826: a navmesh triangle is coarse and runs under a road; on the
        // landscape below the road a body overlaps the road, so the place was refused and
        // a follower stuck at the road's edge was left to the navmesh surface, under the
        // road. A slab, table or upper floor has its underside below its top, a space a
        // body would be put into: those still leave no room, the level asked for kept].
        if matches!(low.owner, crate::world::Owner::Terrain { .. }) {
            let skin = supports.iter().filter(|s| s.2.point[2] > low.point[2] && !matches!(s.2.owner, crate::world::Owner::Terrain { .. })).min_by(|a, b| a.2.point[2].total_cmp(&b.2.point[2]));
            if let Some(&(z, _, upper)) = skin {
                let rise = upper.point[2] - low.point[2];
                let over = q.ray([at[0], at[1], low.point[2] + 0.1], [0.0, 0.0, 1.0], rise + 1.0, &filter);
                let laid_on = over.is_some_and(|h| h.owner == upper.owner && (h.point[2] - upper.point[2]).abs() < SKIN_SAME);
                if laid_on {
                    return fits(z).ok_or(SpotRefused::NoRoom);
                }
            }
        }
        Err(SpotRefused::NoRoom)
    }

    /// [`PhysWorld::character_spot`] for a body `radius` wide and `height` tall in place of
    /// `c`'s own, of the same tapered form: whether an actor drawn larger than its
    /// character has room for itself at `at` (issue #9290). The radius is held to what a
    /// cone of `c`'s slope at each end leaves of the height. `c` is not changed.
    pub fn body_spot(&mut self, c: &Character, radius: f32, height: f32, at: [f32; 3]) -> Result<[f32; 3], SpotRefused> {
        let mut body = c.clone();
        let p = &mut body.params;
        p.height = height;
        p.radius = if p.bottom_slope > 0.0 { radius.min(p.bottom_flat + BODY_CONES * height / (2.0 * p.bottom_slope)) } else { radius.min(height / 2.0) };
        body.shape = capsule(&body.params, self.k);
        self.character_spot(&body, at)
    }

    /// Whether `c` could walk the straight line from the feet `from` to `to`, seen from
    /// above, whoever stands on the way: a spot for its body ([`PhysWorld::character_spot`])
    /// at every half radius, each at most a stair's riser above or below the last, and at
    /// the end room among the other characters too. No wall fits between two of the tests
    /// [design, #9224, #9287]. The start itself is not tested. `Ok` with its feet at the
    /// end, else what takes up the room where the way stops (nothing: no floor there, or a
    /// step too high).
    pub fn character_way(&mut self, c: &Character, from: [f32; 3], to: [f32; 3]) -> Result<[f32; 3], Vec<crate::world::Owner>> {
        use crate::world::Owner;
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let len = dx.hypot(dy);
        if !len.is_finite() || !from[2].is_finite() {
            return Err(Vec::new());
        }
        let walker = |o: &Owner| matches!(o, Owner::Character { .. } | Owner::Actor { .. });
        let n = (len / (0.5 * c.params.radius).max(1.0)).ceil().max(1.0) as usize;
        let mut feet = from;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let at = [from[0] + dx * t, from[1] + dy * t, feet[2]];
            let spot = self.character_spot_but(c, at, &|o| i < n && walker(o));
            match spot {
                Ok(s) if (s[2] - feet[2]).abs() <= c.params.stair_step_height.max(c.params.step_height) => feet = s,
                Ok(_) | Err(SpotRefused::NoSupport) => return Err(Vec::new()),
                Err(SpotRefused::NoRoom) => {
                    let mut by = self.queries().character_overlap(c, at);
                    by.retain(|o| i == n || !walker(o));
                    return Err(by);
                }
            }
        }
        Ok(feet)
    }

    /// Four-stage parkour ledge probe (Code Mods 0.2 Phase 2B — `physics-movement`):
    ///
    /// 1. Forward obstacle check from waist height along horizontal `forward` up to `max_reach`.
    /// 2. Upper headroom clearance above the character up to `origin[2] + max_height`.
    /// 3. Downward walkable support ray just past the obstacle face.
    /// 4. Landing capsule clearance via `character_overlap` (excluding `c` itself).
    pub fn find_ledge(
        &mut self,
        c: &Character,
        forward: [f32; 2],
        max_height: f32,
        max_reach: f32,
        extra_filter: Option<&crate::world::Filter>,
    ) -> Option<crate::movement_mod::LedgeHit> {
        if !forward.iter().all(|v| v.is_finite())
            || !max_height.is_finite()
            || !max_reach.is_finite()
            || max_height <= 1.0
            || max_reach <= 1.0
            || max_height > crate::movement_mod::MAX_LEDGE_HEIGHT
            || max_reach > crate::movement_mod::MAX_LEDGE_REACH
        {
            return None;
        }
        let flen = forward[0].hypot(forward[1]);
        if flen < 1e-4 {
            return None;
        }
        let fwd = [forward[0] / flen, forward[1] / flen];
        let p = &c.params;
        let mut filter = extra_filter.cloned().unwrap_or_else(|| crate::world::Filter {
            exclude_layers: c.ignore_layers,
            no_dynamic: true,
            no_actors: true,
            ..Default::default()
        });
        if !filter.exclude.contains(&c.key()) {
            filter.exclude.push(c.key());
        }
        let walkable = p.max_slope_deg.to_radians().cos();
        let origin = c.feet;
        let q = self.queries();

        // Stage 1: Forward obstacle probe at waist height (and fallback at chest height).
        let waist_z = origin[2] + (p.height * 0.4).min(max_height * 0.85);
        let chest_z = origin[2] + (p.height * 0.7).min(max_height * 0.95);
        let wall_hit = q
            .ray([origin[0], origin[1], waist_z], [fwd[0], fwd[1], 0.0], max_reach + p.radius, &filter)
            .or_else(|| q.ray([origin[0], origin[1], chest_z], [fwd[0], fwd[1], 0.0], max_reach + p.radius, &filter))?;
        // Must be a non-walkable face blocking forward travel.
        if wall_hit.normal[2].abs() >= walkable {
            return None;
        }
        let wall_dist = wall_hit.distance;
        if wall_dist > max_reach + p.radius {
            return None;
        }

        // Stage 2: Upper clearance above current position up to `max_height` so we never mantle through a ceiling.
        let head_start = [origin[0], origin[1], origin[2] + p.height - p.skin];
        if let Some(ceil) = q.ray(head_start, [0.0, 0.0, 1.0], max_height, &filter) {
            if ceil.distance < p.step_height.min(max_height * 0.5) {
                return None;
            }
        }

        // Stage 3: Downward walkable support probe just past the obstacle face.
        let step_in = (p.radius * 0.65).max(8.0);
        let probe_dist = (wall_dist + step_in).min(max_reach + p.radius + step_in);
        let top_x = origin[0] + fwd[0] * probe_dist;
        let top_y = origin[1] + fwd[1] * probe_dist;
        let top_start_z = origin[2] + max_height + p.step_height * 0.5;
        let min_ledge_z = origin[2] + p.step_height * 0.5;
        let cast_len = (top_start_z - min_ledge_z).max(1.0);
        let support = q.ray([top_x, top_y, top_start_z], [0.0, 0.0, -1.0], cast_len, &filter)?;
        if support.normal[2] < walkable {
            return None;
        }
        let ledge_height = support.point[2] - origin[2];
        if ledge_height <= 0.0 || ledge_height > max_height + 1e-2 {
            return None;
        }

        // Stage 4: Landing capsule clearance (excluding self) at the candidate top surface.
        let rest_z = support.point[2] + p.rest_gap(support.shell);
        let target_point = [top_x, top_y, rest_z];
        let lift_candidates = [0.0f32, p.skin, p.step_height * 0.25];
        let clear = lift_candidates.into_iter().find_map(|lift| {
            let feet = [target_point[0], target_point[1], target_point[2] + lift];
            q.character_overlap(c, feet).is_empty().then_some(feet)
        })?;
        // Also ensure there is clear horizontal air above the ledge lip between character head and target.
        let lip_check_z = clear[2] + p.radius.max(12.0);
        if let Some(block) = q.ray([origin[0], origin[1], lip_check_z], [fwd[0], fwd[1], 0.0], probe_dist, &filter) {
            if block.distance < probe_dist - p.radius * 0.25 {
                return None;
            }
        }
        Some(crate::movement_mod::LedgeHit {
            target_point: clear,
            surface_normal: support.normal,
            ledge_height: clear[2] - origin[2],
            owner: support.owner,
            material: support.material,
        })
    }

    /// One fixed step of character movement (call once per [`PhysWorld::step`], before
    /// it, with the same `dt`).
    ///
    /// The capsule keeps the contact shell of what it stands on between itself and the
    /// bare surface ([`CharacterParams::rest_gap`], the rule the arrival uses, physics.md
    /// §6.2): before moving, a short downward sweep finds the support; its gap becomes the
    /// controller's offset for the step, and a capsule closer to a walkable support than
    /// that gap (e.g. having walked from a static floor onto terrain) is lifted to it.
    /// Wedged into a concave corner of walls, the character does not move horizontally
    /// (see [`wedged`]).
    pub fn move_character(&mut self, c: &mut Character, input: CharacterInput) -> CharacterStep {
        self.update_queries_for(crate::world::QueryConsumer::Controller);
        let start = c.feet;
        let (mut step, push) = self.plan_move(c, input);
        self.apply_move(c, push);
        if c.free_when_pinned {
            self.free_if_pinned(c, &input, start, &mut step);
        }
        step
    }

    /// [`Character::free_when_pinned`]: count the steps the character spends pinned by
    /// the feet, and after [`PINNED_SECS`] put it on the nearest free spot.
    ///
    /// Pinned by the feet: on the ground, out of the water, asked to move or jump, the
    /// step made no headway, the shape cannot rise [`MIN_STEP_UP`] because what is above
    /// it meets it in its lower half (an edge leaning over it), and at the end a step in
    /// no direction makes headway ([`Self::boxed_in`]). Two
    /// boulders tilted against each other north-west of Goodsprings (0x00122057,
    /// 0x00122058, `NVNRockCanyon12`) leave such a slot over the landscape: a fall between
    /// them put the cone's tip on the ground under both lifted edges, where every sweep,
    /// a step up and a jump met one of them, and the player needed the console [observed:
    /// player report R-966B2865, `fnvtool phys walk` 2026-12-09, issue #6935]. Whether the
    /// original's controller can be caught so is not known; its player walks out of such
    /// places [hypothesis: no report of the trap in the original]. A head against a low
    /// ceiling is met in the upper half and never counts [design].
    fn free_if_pinned(&mut self, c: &mut Character, input: &CharacterInput, start: [f32; 3], step: &mut CharacterStep) {
        let dt = self.params.dt;
        let asked = input.jump || input.velocity[0].hypot(input.velocity[1]) > 1e-3;
        let headway = (c.feet[0] - start[0]).hypot(c.feet[1] - start[1]).max((c.feet[2] - start[2]).abs());
        let overhang = (asked && c.grounded && !c.swimming && headway < PINNED_HEADWAY).then(|| self.caught_under(c, c.feet)).flatten();
        let Some(overhang) = overhang else {
            c.pinned_for = 0.0;
            return;
        };
        c.pinned_for += dt;
        if !secs_reached(c.pinned_for, PINNED_SECS, dt) {
            return;
        }
        c.pinned_for = 0.0;
        // Only when no way leads off: a character pressed against a leaning face can walk away.
        if !self.boxed_in(c) {
            return;
        }
        let Some(to) = self.free_spot(c, input.velocity) else { return };
        let from = c.feet;
        self.place_character(c, to);
        let k = self.k;
        self.w.bodies[c.body].set_next_kinematic_translation(c.center(k));
        c.freed = Some(Freed { from, to, overhang });
        step.feet = c.feet;
        step.grounded = c.grounded;
    }

    /// How far above `feet` an edge overhanging `c`'s lower half stops its shape from
    /// rising [`MIN_STEP_UP`] (what holds it down by the bottom cone, see
    /// [`Self::free_if_pinned`]); `None` with room to rise, or when what is above meets
    /// the upper half (a ceiling over the head).
    fn caught_under(&self, c: &Character, feet: [f32; 3]) -> Option<f32> {
        let k = self.k;
        let solid = solid_for(c.ignore_layers, c.passes_characters);
        let filter = QueryFilter::default().exclude_sensors().exclude_rigid_body(c.body).predicate(&solid);
        let q = self.w.query_pipeline_with_filter(filter);
        let offset = c.gap.min(WALL_GAP).max(c.params.skin);
        let opts = ShapeCastOptions {
            max_time_of_impact: (MIN_STEP_UP + offset) * k,
            target_distance: offset * k,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        let at = Pose::from_translation((vec3(feet) + Vector::Z * (c.params.height / 2.0)) * k);
        let (_, hit) = q.cast_shape(&at, Vector::Z, c.shape.as_ref(), opts)?;
        if hit.time_of_impact / k - STEP_UP_MARGIN >= MIN_STEP_UP {
            return None;
        }
        let above = hit.witness1.z / k - feet[2];
        (above < c.params.height / 2.0).then_some(above)
    }

    /// Whether the controller moves `c` nowhere: a step of [`FREE_RING`] in each of
    /// [`FREE_DIRECTIONS`] directions makes no headway ([`Self::free_if_pinned`]).
    fn boxed_in(&self, c: &Character) -> bool {
        let k = self.k;
        let solid = solid_for(c.ignore_layers, c.passes_characters);
        let filter = QueryFilter::default().exclude_sensors().exclude_rigid_body(c.body).predicate(&solid);
        let q = self.w.query_pipeline_with_filter(filter);
        let kcc = c.controller(k);
        let pos = Pose::from_translation(c.center(k));
        (0..FREE_DIRECTIONS).all(|i| {
            let a = i as f32 * std::f32::consts::TAU / FREE_DIRECTIONS as f32;
            let want = Vector::new(a.cos(), a.sin(), 0.0) * (FREE_RING * k);
            let m = kcc.move_shape(self.params.dt, &q, c.shape.as_ref(), &pos, want, |_| {});
            m.translation.x.hypot(m.translation.y) / k < PINNED_HEADWAY
        })
    }

    /// The nearest place to put a pinned character `c` ([`Self::free_if_pinned`]): on
    /// rings [`FREE_RING`] apart out to [`FREE_REACH`], each tried first in the direction
    /// asked (`velocity`), a spot [`Self::character_spot`] gives at the feet's level or a
    /// little above (the top of what pins it), where the character is not caught under an
    /// edge again [design, #6935].
    fn free_spot(&mut self, c: &Character, velocity: [f32; 2]) -> Option<[f32; 3]> {
        let ahead = velocity[1].atan2(velocity[0]);
        let mut turns: Vec<f32> = (0..FREE_DIRECTIONS).map(|i| i as f32 * std::f32::consts::TAU / FREE_DIRECTIONS as f32).collect();
        // Nearest to the direction asked first.
        let off = |a: f32| (a - std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        turns.sort_by(|a, b| off(*a).abs().total_cmp(&off(*b).abs()));
        let rings = (FREE_REACH / FREE_RING).round() as usize;
        for ring in 1..=rings {
            let r = ring as f32 * FREE_RING;
            for &t in &turns {
                let a = ahead + t;
                let [x, y] = [c.feet[0] + r * a.cos(), c.feet[1] + r * a.sin()];
                for rise in [0.0, SPOT_UP] {
                    let Ok(feet) = self.character_spot(c, [x, y, c.feet[2] + rise]) else { continue };
                    if self.caught_under(c, feet).is_none() {
                        return Some(feet);
                    }
                }
            }
        }
        None
    }

    /// [`Self::move_character`]'s work that only reads the world: the character's new
    /// state, the step, and what it pushes. Call [`Self::update_queries`] first, then
    /// [`Self::apply_move`] with the result. A character's move is put into the world as
    /// its next kinematic position, which takes effect at [`PhysWorld::step`], and the
    /// pushes change only loose bodies' velocities, which no move reads: so the moves of
    /// many characters in one step can be planned at once and applied in turn with the
    /// result each would have had alone [observed: the code; a 50-a-side battle spent
    /// about 300 ms of CPU a second moving the characters one by one, CPU profile
    /// 2026-10-23].
    pub fn plan_move(&self, c: &mut Character, input: CharacterInput) -> (CharacterStep, Push) {
        self.plan_move_dt(c, input, self.params.dt)
    }

    /// Plan one character step over an explicit duration `dt` (seconds), letting callers
    /// decouple NPC movement cadence from a higher world physics tick rate while keeping
    /// displacement, gravity, and hold timers exact.
    pub fn plan_move_dt(&self, c: &mut Character, input: CharacterInput, dt: f32) -> (CharacterStep, Push) {
        if let Some(held) = self.held_move(c, &input, dt) {
            return held;
        }
        // The whole shape, given back after a step planned with the head tucked (tucked
        // before it, or by its step-up).
        let full = (c.params.height, c.shape.clone());
        if c.tucked {
            c.tuck(self.k);
        }
        let planned = CONTACT_SCRATCH.with_borrow_mut(|scratch| {
            self.plan_sweeps(c, input, dt, scratch, #[cfg(test)] false)
        });
        if c.params.height != full.0 {
            c.untuck(full);
        }
        if c.tucked {
            // Untucked as soon as the whole character fits where the step left it, with the
            // controller's skin to spare above the head.
            let k = self.k;
            let solid = solid_for(c.ignore_layers, c.passes_characters);
            let filter = QueryFilter::default().exclude_sensors().exclude_rigid_body(c.body).predicate(&solid);
            let q = self.w.query_pipeline_with_filter(filter);
            c.tucked = !fits(&q, c.shape.as_ref(), &Pose::from_translation(c.center(k) + Vector::Z * (c.params.skin * k)), k);
        }
        planned
    }

    fn plan_sweeps(
        &self,
        c: &mut Character,
        input: CharacterInput,
        dt: f32,
        scratch: &mut ContactScratch,
        #[cfg(test)] fresh_views: bool,
    ) -> (CharacterStep, Push) {
        let start_feet = c.feet;
        let has_mods = !c.modifiers.is_empty();
        let g = if has_mods && !c.modifiers.gravity_scale.is_empty() {
            self.params.gravity * c.modifiers.effective_gravity_scale()
        } else {
            self.params.gravity
        };
        let pending_vel = c.pending_velocity.take();
        let pending_imp = c.pending_impulse.take();
        let explicit_motion = pending_vel.is_some();
        let mut impulse_xy = [0.0f32; 2];
        let mut launched_up = false;
        if let Some(pv) = pending_vel {
            c.velocity = [pv[0], pv[1]];
            c.vertical_speed = pv[2];
            if pv[2] > 0.0 {
                launched_up = true;
            }
        }
        if let Some(imp) = pending_imp {
            impulse_xy = [imp[0], imp[1]];
            let next_vz = (f64::from(c.vertical_speed) + f64::from(imp[2])) as f32;
            c.vertical_speed = next_vz.clamp(-crate::movement_mod::MAX_CHAR_SPEED, crate::movement_mod::MAX_CHAR_SPEED);
            if c.vertical_speed > 0.0 && imp[2] > 0.0 {
                launched_up = true;
            }
        }
        let surface = self.water_surface_for(c.feet);
        let mut jump_started = false;
        // Out of the water: no water here [hypothesis]. Feet above the surface do not end
        // swimming: placed 101 above an interior's water while swimming the game's player
        // sank at 12 units/s for 10 s, and at Lake Las Vegas it swam on 74 above the
        // surface [observed: swim_h2o_drops, swim_lake_shore; physics.md §6.6].
        if c.swimming && surface.is_none() {
            c.swimming = false;
        }
        if let (true, Some(s)) = (c.swimming, surface) {
            // Jumping works only above the floating height, and leaves the water [observed:
            // tapped 61 below the surface while sinking, a jump of twice the land height;
            // tapped twice at the floating height, nothing; physics.md §6.6].
            if input.jump && c.feet[2] > s - c.params.float_depth + FLOAT_TOLERANCE {
                c.swimming = false;
                c.vertical_speed = (2.0 * g * (c.params.jump_height * c.params.swim_jump_mult).max(0.0)).sqrt();
                jump_started = c.vertical_speed > 0.0;
            } else if !explicit_motion && pending_imp.is_none() {
                c.vertical_speed = input
                    .override_vertical
                    .and_then(crate::movement_mod::clamp_char_axis)
                    .unwrap_or_else(|| swim_vertical(&c.params, c.feet[2], s, input.vertical, dt));
            }
        }
        let jumping = !c.swimming && input.jump && c.grounded && !launched_up;
        // The step's vertical motion. Out of the water it is gravity's, exact over the step
        // ([`gravity_step`]); a swimmer moves at its stroke's speed. `air_start` is the
        // vertical speed the step started from under gravity, for the touchdown speed.
        let (fall, air_start) = if c.swimming {
            (c.vertical_speed * dt, None)
        } else {
            if jumping {
                c.vertical_speed = (2.0 * g * c.params.jump_height.max(0.0)).sqrt();
                jump_started |= c.vertical_speed > 0.0;
            }
            let start = c.vertical_speed;
            let (rise, end) = gravity_step(start, g, dt, c.params.max_fall_speed);
            c.vertical_speed = end;
            (rise, Some(start))
        };
        let k = self.k;
        let ignore = c.ignore_layers;
        let passes = c.passes_characters;
        let solid = solid_for(ignore, passes);
        let filter = QueryFilter::default().exclude_sensors().exclude_rigid_body(c.body).predicate(&solid);
        // No cast or contact callback writes the physics world. All sweeps
        // below can borrow the same immutable view and character filter.
        let q = self.w.query_pipeline_with_filter(filter);
        // The differential fixture can reconstruct the old per-stage view.
        #[cfg(test)]
        macro_rules! view {
            () => {
                if fresh_views { self.w.query_pipeline_with_filter(filter) } else { q }
            };
        }
        let walkable = c.params.max_slope_deg.to_radians().cos();

        // The support and the gap to keep from it.
        let reach = c.params.step_height + 2.0 * TERRAIN_SHELL + (-fall).max(0.0);
        let support = {
            #[cfg(test)]
            let q = view!();
            let opts = ShapeCastOptions {
                max_time_of_impact: reach * k,
                target_distance: 0.0,
                stop_at_penetration: true,
                compute_impact_geometry_on_penetration: true,
            };
            q.cast_shape(&Pose::from_translation(c.center(k)), -Vector::Z, c.shape.as_ref(), opts)
                .map(|(h, hit)| (h, hit.time_of_impact / k, hit.normal1))
        };
        if let Some((h, toi, n)) = support {
            c.gap = c.params.rest_gap(self.shell_of(h));
            let want = c.gap / n.z.max(walkable);
            if n.z >= walkable && c.vertical_speed <= 0.0 && toi < want - 1e-3 {
                let mut lift = want - toi;
                #[cfg(test)]
                let q = view!();
                let opts = ShapeCastOptions {
                    max_time_of_impact: lift * k,
                    target_distance: c.params.skin * k,
                    stop_at_penetration: false,
                    compute_impact_geometry_on_penetration: true,
                };
                if let Some((_, up)) = q.cast_shape(&Pose::from_translation(c.center(k)), Vector::Z, c.shape.as_ref(), opts) {
                    lift = lift.min(up.time_of_impact / k);
                }
                c.feet[2] += lift;
            }
        }
        c.ground_gap = support.map(|(_, toi, n)| (toi - c.gap / n.z.max(walkable)).max(0.0));
        let on_walkable = support.is_some_and(|(_, toi, n)| n.z >= walkable && toi <= c.gap / n.z + SUPPORT_MARGIN);
        // On steep ground straight under the feet, with no tread at the contact (`stair_tread`:
        // a cone on a stair's edge), the run goes on: a cast onto a triangle's
        // edge there can report a normal level enough to stand on (issue #9495: 28° on a 52°
        // face), and a run ended by one would count its next step from half way up.
        let still_on_face = c.perch_base.is_some() && steep_below(&q, c, walkable, k) && stair_tread(&q, c, &Pose::from_translation(c.center(k)), walkable, k).is_none();
        if (on_walkable && !still_on_face) || !c.grounded || jumping {
            c.perch_base = None;
        }
        if c.grounded && !jumping {
            // A stair climb's footing (issue #5797): the ground under the feet, or the
            // tread whose edge a perched cone rests on (treads shallower than the radius).
            let footing = if on_walkable {
                Some(c.feet[2] - c.gap)
            } else {
                #[cfg(test)]
                let q = view!();
                stair_tread(&q, c, &Pose::from_translation(c.center(k)), walkable, k).filter(|&z| c.stair.next_tread(z, c.params.step_height))
            };
            if let Some(z) = footing {
                c.stair.stood(z, c.params.max_slope_deg);
            }
        }

        let key = if has_mods && !c.modifiers.speed_multiplier.is_empty() {
            let speed_mult = c.modifiers.effective_speed_multiplier();
            [input.velocity[0] * speed_mult, input.velocity[1] * speed_mult]
        } else {
            input.velocity
        };
        let air_scale = if has_mods && !c.modifiers.air_control_scale.is_empty() {
            c.modifiers.effective_air_control_scale()
        } else {
            1.0
        };
        let tether_taut_air = !c.swimming
            && !c.grounded
            && !on_walkable
            && c.tether.as_ref().is_some_and(|t| {
                let attach = [c.feet[0], c.feet[1], c.feet[2] + t.spec.attach_height];
                let d = [
                    t.spec.anchor_pos[0] - attach[0],
                    t.spec.anchor_pos[1] - attach[1],
                    t.spec.anchor_pos[2] - attach[2],
                ];
                let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                dist.is_finite() && dist > t.spec.rest_length
            });
        let gliding_coast = has_mods
            && !c.swimming
            && !c.grounded
            && !on_walkable
            && !c.modifiers.glide_lift.is_empty()
            && c.modifiers.effective_glide_lift() > 1e-6
            && air::is_zero(key);
        // Horizontal velocity this step: the keys' on the ground (after a landing, its
        // speed profile) and while swimming; in the air it approaches them (physics.md
        // §6.4.1). Explicit velocity/impulse requests, taut pendulum swings, and active
        // glides preserve momentum instead of letting vanilla air-release erase them.
        let mut horizontal = if explicit_motion || (tether_taut_air && air::is_zero(key)) || gliding_coast {
            c.velocity
        } else if c.swimming || !c.params.air_control {
            key
        } else if (c.grounded || on_walkable) && !jumping && !launched_up {
            let target = air::ground_velocity(key, input.view, c.since_landing.map(air::landing_index));
            if has_mods && !c.modifiers.friction_scale.is_empty() {
                let friction = c.modifiers.effective_friction_scale();
                if (friction - 1.0).abs() <= 1e-6 {
                    target
                } else {
                    let alpha = if friction <= 1e-6 {
                        0.0
                    } else {
                        (1.0 - (-12.0 * friction * dt).exp()).clamp(0.0, 1.0)
                    };
                    let mut v = [
                        c.velocity[0] + (target[0] - c.velocity[0]) * alpha,
                        c.velocity[1] + (target[1] - c.velocity[1]) * alpha,
                    ];
                    // Low friction on a slope adds downhill gravity acceleration (downhill slides / ice).
                    if friction < 0.85 {
                        if let Some((_, _, n)) = support.filter(|&(_, _, n)| n.z >= walkable && n.z < LEVEL) {
                            let hlen = n.x.hypot(n.y);
                            if hlen > 1e-4 {
                                let slope_sin = (1.0 - n.z * n.z).max(0.0).sqrt();
                                let slide_share = (1.0 - friction / 0.85).clamp(0.0, 1.0);
                                let accel = g * slope_sin * slide_share * dt;
                                v[0] += (n.x / hlen) * accel;
                                v[1] += (n.y / hlen) * accel;
                            }
                        }
                    }
                    v
                }
            } else {
                target
            }
        } else {
            if jumping || launched_up {
                c.air_full = !air::is_zero(key);
                c.air_time = 0.0;
            } else if !c.air_full && !air::is_zero(key) && c.air_time <= air::AIR_FULL_WINDOW + 1e-4 {
                // Pressed just after leaving the ground: as if held at take-off.
                c.air_full = true;
            }
            if has_mods && !c.modifiers.air_control_scale.is_empty() {
                air::air_step_scaled(c.velocity, key, c.air_full, dt, air_scale)
            } else {
                air::air_step(c.velocity, key, c.air_full, dt)
            }
        };
        let mut overridden = false;
        for (dst, src) in horizontal.iter_mut().zip(input.override_velocity) {
            if let Some(v) = src.and_then(crate::movement_mod::clamp_char_axis) {
                *dst = v;
                overridden = true;
            }
        }
        if overridden {
            horizontal = crate::movement_mod::clamp_char_horizontal(horizontal);
        }
        if impulse_xy != [0.0, 0.0] {
            let summed = [
                (f64::from(horizontal[0]) + f64::from(impulse_xy[0])) as f32,
                (f64::from(horizontal[1]) + f64::from(impulse_xy[1])) as f32,
                c.vertical_speed,
            ];
            if let Some(clamped) = crate::movement_mod::clamp_vec3_length(summed, crate::movement_mod::MAX_CHAR_SPEED) {
                horizontal = [clamped[0], clamped[1]];
                c.vertical_speed = clamped[2];
            }
        }
        let mut fall = fall;
        // Aerodynamic drag & glide lift in air (empty-layer fast path leaves vanilla untouched).
        if has_mods
            && !c.swimming
            && !c.grounded
            && !on_walkable
            && (!c.modifiers.air_drag.is_empty() || !c.modifiers.glide_lift.is_empty())
        {
            let drag = c.modifiers.effective_air_drag();
            if drag > 1e-6 {
                let damp = (-drag * dt).exp();
                horizontal[0] *= damp;
                horizontal[1] *= damp;
                if c.vertical_speed < 0.0 {
                    c.vertical_speed *= damp;
                    fall = c.vertical_speed * dt;
                }
            }
            let lift = c.modifiers.effective_glide_lift();
            if lift > 1e-6 && c.vertical_speed < 0.0 {
                // Bounded upward aerodynamic lift countering gravity + gentle glide sink cap.
                let lift_accel = (lift * g).min(g * 1.15);
                let max_sink = (360.0 / (1.0 + lift * 2.5)).max(45.0);
                c.vertical_speed = (c.vertical_speed + lift_accel * dt).clamp(-max_sink, 0.0);
                fall = c.vertical_speed * dt;
                // Convert a bounded share of glide lift into forward thrust along view or velocity.
                let fwd = input
                    .view
                    .filter(|v| v[0].hypot(v[1]) > 1e-4)
                    .map(|v| {
                        let l = v[0].hypot(v[1]);
                        [v[0] / l, v[1] / l]
                    })
                    .or_else(|| horizontal_dir(horizontal));
                if let Some(dir) = fwd {
                    let glide_speed = (280.0 * lift).min(550.0);
                    let cur_fwd = horizontal[0] * dir[0] + horizontal[1] * dir[1];
                    if cur_fwd < glide_speed {
                        let boost = ((glide_speed - cur_fwd) * (4.0 * dt).min(1.0)).max(0.0);
                        horizontal[0] += dir[0] * boost;
                        horizontal[1] += dir[1] * boost;
                    }
                }
            }
        }
        let mut desired = Vector::new(horizontal[0] * dt, horizontal[1] * dt, fall);
        let mut tether_lifted = false;
        let mut tether_vel_xy: Option<[f32; 2]> = None;
        if !c.swimming {
            if let Some(tether) = c.tether.as_ref() {
                let attach = [c.feet[0], c.feet[1], c.feet[2] + tether.spec.attach_height];
                let step_v = [horizontal[0], horizontal[1], c.vertical_speed];
                let res = crate::movement_mod::solve_tether_step(&tether.spec, attach, step_v, dt);
                if res.taut {
                    c.vertical_speed = res.velocity[2];
                    tether_vel_xy = Some([res.velocity[0], res.velocity[1]]);
                    desired = Vector::new(
                        res.velocity[0] * dt + res.positional_correction[0],
                        res.velocity[1] * dt + res.positional_correction[1],
                        res.velocity[2] * dt + res.positional_correction[2],
                    );
                    if desired.z > 0.0 {
                        tether_lifted = true;
                    }
                }
            }
        }
        let on_walkable = on_walkable && !launched_up && !tether_lifted;

        // Up a walkable slope the character keeps its speed along the surface: the game
        // ran up a 32-degree ramp at 288 units/s horizontally, its run speed times the
        // cosine, where sliding the flat velocity along the slope gives the cosine
        // squared (244) [observed: L4.phys.walk.porch_steps capture, physics.md §6.3].
        // Down a slope the flat velocity is kept, as before [hypothesis: not captured].
        if let Some((_, _, n)) = support.filter(|&(_, toi, n)| !c.swimming && c.grounded && c.vertical_speed <= 0.0 && n.z >= walkable && n.z < LEVEL && toi < c.gap / n.z + 1.0) {
            // In the vertical plane of the heading: the game kept its heading across a
            // slope that also fell to the side [observed: L4.phys.walk.hill_run], where
            // sliding along the surface turned the character downhill.
            let v = Vector::new(desired.x, desired.y, 0.0);
            let rise = -(v.x * n.x + v.y * n.y) / n.z;
            let along = Vector::new(v.x, v.y, rise);
            if rise > 0.0 && along.length() > 1e-9 {
                let t = along * (v.length() / along.length());
                desired = Vector::new(t.x, t.y, t.z + desired.z);
            }
        }
        let pos = Pose::from_translation(c.center(k));
        let kcc = c.controller(k);
        let ContactScratch { collisions, step_hits, touched: touched_handles, walls, manifolds } = scratch;
        collisions.clear();
        step_hits.clear();
        touched_handles.clear();
        walls.clear();
        manifolds.clear();
        // Off walkable ground the vertical motion does not slide: a falling player that
        // meets a branch or an edge stays where it touched, at any steepness [observed:
        // the B11 tree drops and `mv_diag_fence_edge` kept their x and y within 0-5 units,
        // physics.md §6.4.1], where rapier's controller slides it off contacts steeper than
        // the slope limit. The horizontal motion is made first, sliding along walls.
        let two_phase = !c.swimming && !on_walkable;
        // Hits of the controller's first move (one a sweep), for `Held`.
        let sweeps;
        let mut moved = if two_phase {
            #[cfg(test)]
            let q = view!();
            let air = KinematicCharacterController { snap_to_ground: None, ..kcc };
            let h = air.move_shape(dt, &q, c.shape.as_ref(), &pos, Vector::new(desired.x, desired.y, 0.0) * k, |hit| collisions.push(hit));
            sweeps = collisions.len();
            let fall = KinematicCharacterController { slide: false, autostep: None, ..air };
            let from = Pose::from_translation(pos.translation + h.translation);
            #[cfg(test)]
            let mut fall_hits = Vec::new();
            let v = fall.move_shape(dt, &q, c.shape.as_ref(), &from, Vector::Z * desired.z * k, |hit| {
                #[cfg(test)]
                if fresh_views {
                    fall_hits.push(hit);
                    return;
                }
                collisions.push(hit);
            });
            #[cfg(test)]
            let fall_contacts = if fresh_views { fall_hits.as_slice() } else { &collisions[sweeps..] };
            #[cfg(not(test))]
            let fall_contacts = &collisions[sweeps..];
            // Moving down and stopped short by something facing up: it holds the character.
            let perched = desired.z < 0.0 && v.translation.z / k > desired.z + 1e-3
                && fall_contacts.iter().any(|h| h.hit.normal1.z > 0.0);
            #[cfg(test)]
            collisions.extend(fall_hits);
            rapier3d::control::EffectiveCharacterMovement {
                translation: h.translation + v.translation,
                grounded: v.grounded || perched,
                is_sliding_down_slope: false,
            }
        } else {
            #[cfg(test)]
            let q = view!();
            let m = kcc.move_shape(dt, &q, c.shape.as_ref(), &pos, desired * k, |hit| collisions.push(hit));
            sweeps = collisions.len();
            m
        };
        touched_handles.extend(collisions.iter().map(|h| h.handle));
        let mut horizontal = [desired.x, desired.y];
        let mut wedged_from = None;
        // A wedge needs a horizontal move and at least one wall hit during the sweep.
        // Only then do the other walls already touching the capsule matter.
        let wedged_now = if !two_phase && horizontal[0].hypot(horizontal[1]) >= WEDGE_MIN_SPEED {
            let wall = |n: Vector| {
                let l = n.x.hypot(n.y);
                (n.z < walkable && n.z > -walkable && l > 1e-3).then_some([n.x / l, n.y / l])
            };
            let rest = c.feet[2] - c.gap;
            {
                #[cfg(test)]
                let q = view!();
                walls.extend(collisions.iter().filter(|h| !ground_edge(&q, h.hit.normal1, h.hit.witness1, rest, k)).filter_map(|h| wall(h.hit.normal1)));
            }
            if walls.is_empty() {
                false
            } else {
                #[cfg(test)]
                let q = view!();
                let reach = (c.gap.max(c.params.skin) + WALL_MARGIN) * k;
                let aabb = c.shape.compute_aabb(&pos).loosened(reach);
                for (_, co) in q.intersect_aabb_conservative(aabb) {
                    let pos12 = pos.inv_mul(co.position());
                    manifolds.clear();
                    let _ = DefaultQueryDispatcher.contact_manifolds(&pos12, c.shape.as_ref(), co.shape(), reach, manifolds, &mut None);
                    for m in manifolds.iter() {
                        if m.points.iter().any(|p| p.dist <= reach && !ground_edge(&q, -(pos.rotation * m.local_n1), pos * (p.local_p1 + m.local_n1 * p.dist), rest, k)) {
                            // `local_n1` points from the capsule towards the obstacle.
                            walls.extend(wall(-(pos.rotation * m.local_n1)));
                        }
                    }
                }
                wedged(horizontal, walls)
            }
        } else {
            false
        };
        // The motion a wedged step gave up, for the step-up below: a wedge of a door jamb
        // and a threshold's lip is a step, not a corner (issue #2494).
        if wedged_now {
            wedged_from = Some(horizontal);
            horizontal = [0.0, 0.0];
            collisions.clear();
            #[cfg(test)]
            let q = view!();
            moved = kcc.move_shape(dt, &q, c.shape.as_ref(), &pos, Vector::new(0.0, 0.0, desired.z) * k, |hit| collisions.push(hit));
            touched_handles.extend(collisions.iter().map(|h| h.handle));
        }
        // rapier 0.36 drops the whole remaining horizontal motion when its sweep meets an
        // exactly level surface and the slide's tangent comes out a hair below horizontal
        // (the slope tangent direction is degenerate for a vertical normal): about one step
        // in sixty of a walk across flat ground went nowhere [observed: tests]. Continue
        // such a step with the horizontal motion it lost.
        for _ in 0..(if two_phase { 0 } else { 2 }) {
            let want = Vector::new(horizontal[0], horizontal[1], 0.0) * k;
            let missing = want - Vector::new(moved.translation.x, moved.translation.y, 0.0);
            let level = |h: &CharacterCollision| h.hit.normal1.z > LEVEL;
            let missing = if collisions.iter().all(level) {
                missing
            } else if !wedged_now && collisions.last().is_some_and(level) && collisions.iter().all(|h| level(h) || h.hit.normal1.z.abs() < UPRIGHT) {
                // The same after a slide along an upright wall: what it lost is the motion
                // along the wall (issue #9495: a character pressing into a wall as it
                // walked along it stood still, step after step).
                collisions.iter().filter(|h| !level(h)).fold(missing, |m, h| {
                    let n = Vector::new(h.hit.normal1.x, h.hit.normal1.y, 0.0);
                    m - n * (m.dot(n).min(0.0) / n.length_squared())
                })
            } else {
                break;
            };
            if collisions.is_empty() || want.length() < 1e-9 || missing.dot(want) <= 1e-3 * want.length_squared() {
                break;
            }
            collisions.clear();
            let from = Pose::from_translation(pos.translation + moved.translation);
            #[cfg(test)]
            let q = view!();
            let more = kcc.move_shape(dt, &q, c.shape.as_ref(), &from, missing, |hit| collisions.push(hit));
            touched_handles.extend(collisions.iter().map(|h| h.handle));
            moved.translation += more.translation;
            moved.grounded = more.grounded;
            moved.is_sliding_down_slope = more.is_sliding_down_slope;
        }
        // How far the sweep moved the feet up, before a step-up or the settle below
        // places them: where a fall met what stopped it.
        let swept_z = moved.translation.z / k;
        // Where the feet rest on the walkable support the settle finds, for the touchdown
        // speed.
        let mut rest_z = None;
        // Up a step the controller's own autostep refused (`step_up_move`).
        let blocked = {
            let [x, y] = wedged_from.unwrap_or(horizontal);
            let want = Vector::new(x, y, 0.0) * k;
            let got = Vector::new(moved.translation.x, moved.translation.y, 0.0);
            want.length() > 1e-6 && got.dot(want) < STEP_BLOCKED * want.length_squared()
        };
        let may_step = !c.swimming && !jumping && c.vertical_speed <= 0.0 && (c.grounded || on_walkable) && c.params.step_height > 0.0;
        if may_step && blocked && (wedged_from.is_some() || collisions.iter().any(|h| h.hit.normal1.z < walkable && h.hit.normal1.z > -walkable)) {
            #[cfg(test)]
            let q = view!();
            // Lifted by the headroom above the head, at most `step_height`: a doorway's
            // lintel or a roof's edge leaves less.
            let offset = c.gap.min(WALL_GAP).max(c.params.skin);
            let opts = ShapeCastOptions {
                max_time_of_impact: (c.params.step_height + offset) * k,
                target_distance: offset * k,
                stop_at_penetration: false,
                compute_impact_geometry_on_penetration: true,
            };
            let lift = q
                .cast_shape(&pos, Vector::Z, c.shape.as_ref(), opts)
                .map_or(c.params.step_height, |(_, hit)| (hit.time_of_impact / k - STEP_UP_MARGIN).clamp(0.0, c.params.step_height));
            let want = Vector::new(desired.x, desired.y, 0.0) * k;
            let further = |t: Vector| t.x * want.x + t.y * want.y > moved.translation.x * want.x + moved.translation.y * want.y + 1e-3 * k;
            let mut stepped = None;
            if lift >= MIN_STEP_UP {
                let base = crest_base(&q, c, walkable, k);
                if let Some(t) = step_up_move(&q, &kcc, c, &pos, want, lift, walkable, base, k, dt, step_hits, None) {
                    if further(t) {
                        stepped = Some((t, base));
                    }
                }
            }
            // A stair's taller riser (issue #5797): during a stair climb a riser up to
            // `stair_step_height` is climbed onto a deep walkable top; a thin wall, a
            // crest or a ledge met from level ground stays at `step_height`.
            if stepped.is_none() && c.stair.run.is_some() && c.params.stair_step_height > c.params.step_height && lift >= c.params.step_height {
                // Measured from the tread the character stands on: a cone perched on a
                // tread's edge (treads shallower than its radius) rests below the tread.
                let rest = c.feet[2] - c.gap;
                let tread = stair_tread(&q, c, &pos, walkable, k).filter(|&z| c.stair.next_tread(z, c.params.step_height)).map_or(rest, |z| z.max(rest));
                let tall = tread - rest + c.params.stair_step_height;
                let tall_opts = ShapeCastOptions { max_time_of_impact: (tall + offset) * k, ..opts };
                let tall_lift = q
                    .cast_shape(&pos, Vector::Z, c.shape.as_ref(), tall_opts)
                    .map_or(tall, |(_, hit)| (hit.time_of_impact / k - STEP_UP_MARGIN).clamp(0.0, tall));
                if tall_lift > lift {
                    let base = crest_base(&q, c, walkable, k);
                    if let Some(t) = step_up_move(&q, &kcc, c, &pos, want, tall_lift, walkable, base, k, dt, step_hits, Some(tread)) {
                        if further(t) {
                            stepped = Some((t, base));
                        }
                    }
                }
            }
            // The head's give (issue #6053): a step the headroom held back is tried again
            // with the head tucked by `HEAD_GIVE`; the character then stays tucked until its
            // whole height fits (`plan_move`). A plank's upper end under a mobile home's
            // door header is climbed so, as the original's player does (physics.md §6.9.4).
            if stepped.is_none() && !c.tucked && lift < c.params.step_height && c.can_tuck() {
                let full = c.tuck(k);
                let tucked_pos = Pose::from_translation(c.center(k));
                let tucked_lift = q
                    .cast_shape(&tucked_pos, Vector::Z, c.shape.as_ref(), opts)
                    .map_or(c.params.step_height, |(_, hit)| (hit.time_of_impact / k - STEP_UP_MARGIN).clamp(0.0, c.params.step_height));
                if tucked_lift >= MIN_STEP_UP && tucked_lift > lift {
                    let base = crest_base(&q, c, walkable, k);
                    if let Some(t) = step_up_move(&q, &kcc, c, &tucked_pos, want, tucked_lift, walkable, base, k, dt, step_hits, None) {
                        // A step up, not a slide under a lintel into the support's shell.
                        if further(t) && t.z >= MIN_STEP_RISE * k {
                            stepped = Some((t, base));
                        }
                    }
                }
                if stepped.is_some() {
                    // Tucked for the rest of the step; `plan_move` gives the shape back.
                    c.tucked = true;
                } else {
                    c.untuck(full);
                }
            }
            if let Some((t, base)) = stepped {
                std::mem::swap(collisions, step_hits);
                touched_handles.extend(collisions.iter().map(|h| h.handle));
                moved.translation = t;
                moved.grounded = true;
                c.stepped += 1;
                c.perch_base.get_or_insert(base);
            } else if !c.tucked && lift < MIN_STEP_UP && c.can_tuck() && lower_ahead(&q, c, [desired.x, desired.y], walkable, k) {
                // A step down held back the same way: walking in over the plank's upper end,
                // the head meets the header before the feet are off the end (issue #6053).
                // A level floor under a low lintel still stops the character.
                let full = c.tuck(k);
                let tucked_pos = Pose::from_translation(c.center(k));
                let flat = KinematicCharacterController { autostep: None, snap_to_ground: None, ..kcc };
                step_hits.clear();
                let m = flat.move_shape(dt, &q, c.shape.as_ref(), &tucked_pos, want, |hit| step_hits.push(hit));
                if m.translation.x * want.x + m.translation.y * want.y > moved.translation.x * want.x + moved.translation.y * want.y + 1e-3 * k {
                    std::mem::swap(collisions, step_hits);
                    touched_handles.extend(collisions.iter().map(|h| h.handle));
                    moved.translation = m.translation;
                    moved.grounded = true;
                    // Tucked for the rest of the step; `plan_move` gives the shape back.
                    c.tucked = true;
                } else {
                    c.untuck(full);
                }
            }
            #[cfg(test)]
            if fresh_views && lift < MIN_STEP_UP {
                // The fresh-view oracle still performs the discarded read.
                let _ = crest_base(&q, c, walkable, k);
            }
        }
        // Settle on the support: the feet rest its contact shell above it (`rest_gap`,
        // physics.md §6.2) on walkable ground, lifted when closer (landing, or after walking
        // onto terrain from a static floor) and pulled down within `step_height` when the
        // step started on the ground (descents; a swimming or rising character is left):
        // on walkable support within `SUPPORT_MARGIN`, or grounded by the controller's
        // verdict. rapier calls the capsule grounded up to about 3.4 units beyond the small
        // gap kept over statics, so a fall onto a static floor lands that high; it is put
        // on the floor on the next step [observed: tests, physics.md §5.4]. Until 2026-11-11
        // it sank by a step's gravity from rest each step, g·dt²: about 0.2 s to reach the
        // margin at 60 Hz, 0.8 s at 240 (half as fast again with the exact gravity).
        // A character that walked off the ground lands as soon as walkable ground is
        // within `step_height` of where it left it (`walked_off_z`): running down a hill
        // or over a small edge, a step can miss the ground (the edge of a mesh, a crease
        // of the terrain), and without this the character fell freely until its arc met
        // the slope again, 0.2-0.4 s later, and the landing slowed it [observed: `fnvtool
        // phys walk` at the owner's steep road, physics.md §6.4.2].
        let walked_off = c.walked_off_z.filter(|_| !c.swimming && !jumping && !launched_up && !tether_lifted && c.vertical_speed <= 0.0);
        let mut settled_support: Option<(ColliderHandle, Vector)> = None;
        if !c.swimming && !launched_up && !tether_lifted && c.vertical_speed <= 0.0 && (on_walkable || moved.grounded || walked_off.is_some()) {
            let at = Pose::from_translation(pos.translation + moved.translation);
            #[cfg(test)]
            let q = view!();
            let opts = ShapeCastOptions {
                max_time_of_impact: (c.params.step_height + 2.0 * TERRAIN_SHELL) * k,
                target_distance: 0.0,
                stop_at_penetration: true,
                compute_impact_geometry_on_penetration: true,
            };
            let below = q.cast_shape(&at, -Vector::Z, c.shape.as_ref(), opts).map(|(h, hit)| (h, hit.time_of_impact / k, hit.normal1));
            if let Some((h, toi, n)) = below.filter(|&(_, _, n)| n.z >= walkable) {
                settled_support = Some((h, n));
                let gap = c.params.rest_gap(self.shell_of(h));
                let mut d = toi - gap / n.z;
                let feet_after = c.feet[2] + moved.translation.z / k;
                let step_down = walked_off.is_some_and(|z| z - (feet_after - d) <= c.params.step_height);
                // A fall touches down where the feet rest on the support, whether the sweep
                // stopped short of it (rapier's grounded band) or went past and is lifted
                // back; a walked-off character's step down is not a fall.
                if !step_down && (moved.grounded || on_walkable || d <= 0.0) && d <= c.params.step_height {
                    rest_z = Some(feet_after - d);
                }
                // `c.grounded` is still the step's start here.
                if d > 0.0 && !(((on_walkable || c.grounded) && d <= c.params.step_height) || step_down) {
                    d = 0.0;
                }
                if d < 0.0 {
                    let opts = ShapeCastOptions { max_time_of_impact: -d * k, target_distance: c.params.skin * k, stop_at_penetration: false, compute_impact_geometry_on_penetration: true };
                    if let Some((_, up)) = q.cast_shape(&at, Vector::Z, c.shape.as_ref(), opts) {
                        d = d.max(-up.time_of_impact / k);
                    }
                }
                if d != 0.0 || on_walkable || step_down {
                    moved.translation.z -= d * k;
                    moved.grounded = true;
                    c.gap = gap;
                }
            }
        }
        // Bodies heavier than `PUSH_MAX_MASS` do not give way to a character (the
        // cars, physics.md §6.10).
        // Push outlives the scratch borrow and keeps its own ordered contacts.
        let push_collisions = if c.params.push_mass > 0.0 {
            let w = &self.w;
            collisions.iter().filter(|h| {
                let body = w.colliders.get(h.handle).and_then(|col| col.parent()).and_then(|b| w.bodies.get(b));
                body.is_none_or(|b| !b.is_dynamic() || b.mass() <= PUSH_MAX_MASS)
            }).copied().collect()
        } else {
            Vec::new()
        };
        let wall_contact_normal = if c.track_ground_info || has_mods || c.tether.is_some() {
            select_wall_normal(collisions, walkable, [desired.x, desired.y])
        } else {
            None
        };
        let push = Push { kcc, dt, ignore, passes, collisions: push_collisions };
        // Downward speed where the feet met the ground, for a landing. The speed at the
        // step's end comes up to a step's gravity (g·dt) after the touchdown, and where a
        // step's end falls in rapier's grounded band depends on the step, so both differed
        // with the physics rate. Under gravity v² + 2·g·z is the same all along the fall, so
        // the speed at the touchdown height follows from the step's starting speed and
        // height: the height the feet rest at on the support (`rest_z`), else where the
        // sweep stopped (on something not walkable, or after a step down), and a step-up
        // adds nothing. A swimmer's speed is its stroke's.
        let falling_speed = match air_start {
            Some(v) => {
                let touchdown = rest_z.unwrap_or(c.feet[2] + swept_z.max(fall));
                let speed = (v * v + 2.0 * g * (start_feet[2] - touchdown)).max(0.0).sqrt();
                c.params.max_fall_speed.map_or(speed, |max| speed.min(max))
            }
            None => -c.vertical_speed,
        };
        let was_grounded = c.grounded;
        c.grounded = moved.grounded;
        // The velocity the next step starts from: what was asked, or what the world let
        // through when a wall took part of it. For taut tethers, derive post-step velocity
        // from `res.velocity[0..2]` (wall-limited) so positional pull-back correction never
        // injects artificial radial velocity or energy into a pendulum swing.
        c.velocity = if let Some(tv) = tether_vel_xy {
            let dlen = desired.x.hypot(desired.y);
            let moved_xy = [moved.translation.x / k, moved.translation.y / k];
            let mlen = moved_xy[0].hypot(moved_xy[1]);
            if dlen <= 1e-5 || mlen >= 0.95 * dlen {
                tv
            } else if mlen > 1e-5 {
                let ratio = (mlen / dlen).clamp(0.0, 1.0);
                let tv_speed = tv[0].hypot(tv[1]) * ratio;
                [moved_xy[0] / mlen * tv_speed, moved_xy[1] / mlen * tv_speed]
            } else {
                [0.0, 0.0]
            }
        } else {
            let asked = [desired.x / dt, desired.y / dt];
            let got = [moved.translation.x / k / dt, moved.translation.y / k / dt];
            if got[0].hypot(got[1]) < 0.95 * asked[0].hypot(asked[1]) { got } else { asked }
        };
        if was_grounded && !c.grounded && !jumping {
            // Walked off an edge: the keys held now decide the air target.
            c.air_full = !air::is_zero(key);
            c.air_time = 0.0;
            // A launch (a mod's upward velocity or impulse) is not a walk off: taken for
            // one, its fall back was pulled onto the ground it left once within
            // `step_height` of it, the arc's last third lost in one step (#8100).
            if !launched_up {
                c.walked_off_z = Some(c.feet[2]);
            }
        }
        if c.grounded || jumping || launched_up || c.swimming {
            c.walked_off_z = None;
        }
        let top = c.air_top_z.unwrap_or(c.feet[2]);
        c.air_time = if c.grounded { 0.0 } else { c.air_time + dt };
        let landing_z = c.feet[2] + moved.translation.z / k;
        c.since_landing = if c.grounded && !was_grounded {
            landing_profile(falling_speed, top - landing_z, c.params.step_height).then_some(0.0)
        } else if c.grounded {
            c.since_landing.map(|t| t + dt).filter(|&t| air::landing_index(t) < air::LANDING_SPEEDS.len())
        } else {
            None
        };
        let mut landed_speed = None;
        if c.swimming {
            // Swimming down onto the ground ends swimming, with no landing [observed: a
            // swimmer reaching the bed walked up it; no landing is [hypothesis]], where
            // the ground is shallower than `wade_depth`; deeper (a dive to the bed) the
            // character swims on, held at the bed [hypothesis: sw_breath's swimmer stayed
            // pressed against the bed 800 down, its state not readable].
            if moved.grounded && c.vertical_speed <= 0.0 {
                let wading = surface.is_some_and(|s| c.feet[2] + moved.translation.z / k <= s - c.params.wade_depth);
                if wading {
                    // A swimmer is never on the ground [design].
                    c.grounded = false;
                } else {
                    c.swimming = false;
                }
                c.vertical_speed = 0.0;
            }
        } else if moved.grounded && c.vertical_speed <= 0.0 {
            if !was_grounded {
                landed_speed = Some(falling_speed.max(0.0));
            }
            c.vertical_speed = 0.0;
        } else if c.vertical_speed > 0.0 && moved.translation.z / k < desired.z - 1e-3 {
            // Head hit a ceiling.
            c.vertical_speed = 0.0;
        }
        c.feet = arr3(vec3(c.feet) + moved.translation / k);
        c.air_top_z = if c.grounded || c.swimming { None } else { Some(top.max(c.feet[2])) };
        // A stair climb (issue #5797): leaving the ground or swimming ends it; walking on
        // uses it up.
        if !c.grounded || c.swimming || jumping {
            c.stair = StairClimb::default();
        } else {
            c.stair.walked((moved.translation.x / k).hypot(moved.translation.y / k));
        }
        // Falling (not on the ground) with the feet `swim_depth` below the surface starts
        // swimming: the fall stops there, with no landing [observed: physics.md §6.6].
        if !c.swimming && !c.grounded && c.vertical_speed < 0.0 {
            let water = self.water_surface_for(c.feet);
            if water.is_some_and(|s| c.feet[2] <= s - c.params.swim_depth) {
                c.swimming = true;
                c.vertical_speed = 0.0;
            }
        }
        // On the ground with the feet `wade_depth` below the surface (walked in): swimming
        // starts where the character is, with no buoyancy to lift it (§6.6) [hypothesis,
        // `CharacterParams::wade_depth`].
        if !c.swimming && c.grounded && !jumping && c.vertical_speed <= 0.0 {
            let water = self.water_surface_for(c.feet);
            if water.is_some_and(|s| c.feet[2] <= s - c.params.wade_depth) {
                c.swimming = true;
                c.grounded = false;
                c.vertical_speed = 0.0;
                c.since_landing = None;
            }
        }
        let mut touched: Vec<Owner> =
            touched_handles.iter().filter_map(|&h| Owner::decode(self.w.colliders.get(h)?.user_data)).collect();
        touched.sort();
        touched.dedup();
        // Publish ground slope, material, and blocking-wall contact normal only when
        // tracking or Phase 2B movement/tether state is active, so unmodded characters
        // pay zero extra material-lookup / ray cost per substep (`Character::ground_info`).
        if c.track_ground_info || has_mods || c.tether.is_some() {
            let ground_support = if c.grounded {
                settled_support.or_else(|| support.filter(|&(_, _, n)| n.z >= walkable).map(|(h, _, n)| (h, n)))
            } else {
                None
            };
            c.ground_info = match ground_support {
                Some((h, n)) => {
                    let nz = n.z.clamp(-1.0, 1.0);
                    let slope_angle_deg = nz.acos().to_degrees();
                    let support_owner = self.w.colliders.get(h).and_then(|co| Owner::decode(co.user_data));
                    let surface_material = self.collider_surface_material(h, c.feet);
                    crate::movement_mod::GroundInfo {
                        grounded: true,
                        slope_angle_deg,
                        surface_material,
                        support_owner,
                        ground_distance: c.ground_gap,
                        wall_contact_normal,
                    }
                }
                None => crate::movement_mod::GroundInfo {
                    grounded: c.grounded,
                    slope_angle_deg: 0.0,
                    surface_material: None,
                    support_owner: None,
                    ground_distance: c.ground_gap,
                    wall_contact_normal,
                },
            };
        } else {
            c.ground_info.grounded = c.grounded;
            c.ground_info.ground_distance = c.ground_gap;
            c.ground_info.wall_contact_normal = None;
        }
        if let Some(tether) = c.tether.as_mut() {
            tether.publish(c.feet);
        }
        let step = CharacterStep {
            feet: c.feet,
            grounded: c.grounded,
            sliding: moved.is_sliding_down_slope,
            landed_speed,
            jump_started,
            gap: c.gap,
            swimming: c.swimming,
            touched,
        };
        let stuck_npc = c.hold_when_stuck
            && input.override_velocity == [None, None]
            && sweeps >= CONTROLLER_SWEEPS
            && c.feet == start_feet
            && c.grounded
            && !c.swimming
            && !jumping;
        // `settle` computes `moved.translation.z -= d * k` in Rapier units and converts back via
        // `/ k`, which can jitter `c.feet[2]` by ~1e-6 on a stationary flat floor; allow a tiny
        // sub-millimetre tolerance when checking whether the step stood still [design].
        let stood_still = (c.feet[0] - start_feet[0]).abs() <= 1e-3
            && (c.feet[1] - start_feet[1]).abs() <= 1e-3
            && (c.feet[2] - start_feet[2]).abs() <= 1e-3;
        let stuck_same_input = !stuck_npc
            && c.hold_when_stuck_same_input
            && input.override_velocity == [None, None]
            && (sweeps >= CONTROLLER_SWEEPS || wedged_from.is_some())
            && stood_still
            && c.grounded
            && !c.swimming
            && !jumping;
        let static_support = if !stuck_npc
            && !stuck_same_input
            && c.hold_when_idle_static
            && input.velocity == [0.0, 0.0]
            && input.override_velocity == [None, None]
            && c.velocity == [0.0, 0.0]
            && !jumping
            && c.grounded
            && on_walkable
            && !c.swimming
            && stood_still
            && c.vertical_speed == 0.0
            && c.since_landing.is_none()
            && c.perch_base.is_none()
            && push.collisions.iter().all(|h| {
                self.w.colliders.get(h.handle).and_then(|col| col.parent()).and_then(|b| self.w.bodies.get(b)).is_none_or(|b| !b.is_dynamic())
            })
        {
            support.map(|(h, ..)| h).filter(|&h| {
                self.w.colliders.get(h).is_some_and(|co| {
                    co.parent().is_none_or(|b| self.w.bodies.get(b).is_some_and(|rb| rb.is_fixed()))
                })
            })
        } else {
            None
        };
        c.held = if stuck_npc {
            Some(Held { feet: c.feet, secs: 0.0, touched: step.touched.clone(), dir: None, retry_secs: STUCK_RETRY_SECS, idle_static: false, support: None })
        } else if stuck_same_input {
            horizontal_dir(input.velocity).map(|dir| Held {
                feet: c.feet,
                secs: 0.0,
                touched: step.touched.clone(),
                dir: Some(dir),
                retry_secs: PLAYER_STUCK_RETRY_SECS,
                idle_static: false,
                support: None,
            })
        } else if let Some(sup) = static_support {
            Some(Held {
                feet: c.feet,
                secs: 0.0,
                touched: step.touched.clone(),
                dir: Some([0.0, 0.0]),
                retry_secs: IDLE_STATIC_RETRY_SECS,
                idle_static: true,
                support: Some(sup),
            })
        } else {
            None
        };
        (step, push)
    }

    /// The step of a character [`Held`] where it got stuck: standing where it is, as the
    /// move that found it stuck left it, without sweeping; `None` when it is not held, or
    /// when this step is a full move ([`STUCK_RETRY_SECS`] after the hold, a jump, moved
    /// elsewhere, or a changed movement direction for `hold_when_stuck_same_input`).
    fn held_move(&self, c: &mut Character, input: &CharacterInput, dt: f32) -> Option<(CharacterStep, Push)> {
        let held = c.held.as_mut()?;
        held.secs += dt;
        let active = if held.idle_static {
            c.hold_when_idle_static
        } else {
            c.hold_when_stuck || (c.hold_when_stuck_same_input && held.dir.is_some())
        };
        let same_dir = if held.idle_static {
            input.velocity == [0.0, 0.0]
        } else {
            match held.dir {
                None => true,
                Some(d) => horizontal_dir(input.velocity).is_some_and(|n| n[0] * d[0] + n[1] * d[1] >= 0.995),
            }
        };
        let support_alive = held.support.is_none_or(|h| self.w.colliders.contains(h));
        if !active
            || !same_dir
            || !support_alive
            || input.jump
            || input.override_velocity.iter().any(Option::is_some)
            || c.swimming
            || !c.grounded
            || c.feet != held.feet
            || c.pending_velocity.is_some()
            || c.pending_impulse.is_some()
            || c.tether.is_some()
            || secs_reached(held.secs, held.retry_secs, dt)
        {
            c.held = None;
            return None;
        }
        let touched = held.touched.clone();
        // As the stuck move left it: on the ground, not moving.
        c.vertical_speed = 0.0;
        c.velocity = [0.0, 0.0];
        c.air_time = 0.0;
        c.since_landing = c.since_landing.map(|t| t + dt).filter(|&t| air::landing_index(t) < air::LANDING_SPEEDS.len());
        if !held.idle_static {
            c.held_steps += 1;
        }
        let push = Push { kcc: c.controller(self.k), dt, ignore: c.ignore_layers, passes: c.passes_characters, collisions: Vec::new() };
        let step = CharacterStep { feet: c.feet, grounded: true, sliding: false, landed_speed: None, jump_started: false, gap: c.gap, swimming: false, touched };
        Some((step, push))
    }

    /// Put a move planned by [`Self::plan_move`] into the world: the bodies heavy enough
    /// to matter are not pushed (filtered in the plan); the rest take the character's
    /// impulses, and the character goes to its new place at the next step.
    pub fn apply_move(&mut self, c: &Character, push: Push) {
        if !push.collisions.is_empty() {
            let solid = solid_for(push.ignore, push.passes);
            let filter = QueryFilter::default().exclude_sensors().exclude_rigid_body(c.body).predicate(&solid);
            let w = &mut self.w;
            let mut q = w.broad_phase.as_query_pipeline_mut(
                w.narrow_phase.query_dispatcher(),
                &mut w.bodies,
                &mut w.colliders,
                filter,
            );
            push.kcc.solve_character_collision_impulses(push.dt, &mut q, c.shape.as_ref(), c.params.push_mass, &push.collisions);
        }
        let k = self.k;
        self.w.bodies[c.body].set_next_kinematic_translation(c.center(k));
    }
}

#[cfg(test)]
#[path = "character_fast_path_tests.rs"]
mod character_fast_path_tests;

/// What a planned move pushes ([`PhysWorld::plan_move`]): the controller and step it was
/// planned with, which colliders count, and the collisions with bodies light enough to
/// give way (none when the character pushes nothing).
pub struct Push {
    kcc: KinematicCharacterController,
    dt: f32,
    ignore: crate::layers::LayerSet,
    passes: bool,
    collisions: Vec<CharacterCollision>,
}

/// Pick the strongest blocking non-walkable wall normal from a step's move contacts,
/// deterministic on ties [design: Code Mods 0.2 Phase 2B].
fn select_wall_normal(
    collisions: &[CharacterCollision],
    walkable: f32,
    desired_xy: [f32; 2],
) -> Option<[f32; 3]> {
    let mut best: Option<(f32, [f32; 3])> = None;
    for col in collisions {
        let n = col.hit.normal1;
        if !n.is_finite() || n.z.abs() >= walkable {
            continue;
        }
        let len = n.length();
        if len < 1e-4 {
            continue;
        }
        let unit = [n.x / len, n.y / len, n.z / len];
        // Prefer the wall most directly opposing horizontal motion; if stationary, prefer most vertical face.
        let oppose = -(unit[0] * desired_xy[0] + unit[1] * desired_xy[1]);
        let score = if desired_xy[0].hypot(desired_xy[1]) > 1e-4 {
            oppose
        } else {
            1.0 - unit[2].abs()
        };
        let replace = match best {
            None => true,
            Some((best_score, best_n)) => {
                score > best_score + 1e-5
                    || ((score - best_score).abs() <= 1e-5
                        && unit.map(f32::to_bits) < best_n.map(f32::to_bits))
            }
        };
        if replace {
            best = Some((score, unit));
        }
    }
    best.map(|(_, n)| n)
}

/// What a character collides with: placed objects not on the layers it ignores, other
/// characters unless it passes through them; never actor hit volumes (shots only,
/// combat.md §5.2).
fn solid_for(ignore: crate::layers::LayerSet, passes: bool) -> impl Fn(ColliderHandle, &Collider) -> bool {
    move |_: ColliderHandle, co: &Collider| solid_owner(Owner::decode(co.user_data), ignore, passes)
}

fn solid_owner(owner: Option<Owner>, ignore: crate::layers::LayerSet, passes: bool) -> bool {
    match owner {
        Some(Owner::Ref { layer, .. }) => !ignore.contains(layer),
        Some(Owner::Actor { .. }) => false,
        Some(Owner::Character { .. }) => !passes,
        _ => true,
    }
}

/// Whether a landing at `speed` (downward, units/s) after a drop of `drop` units from the
/// highest point in the air starts the landing speed profile ([`air::LANDING_SPEEDS`]):
/// from [`air::LANDING_MIN_SPEED`], and only after a drop of more than `step_height`, so
/// a short hop down a slope or off a small edge does not slow a running character
/// [hypothesis: the profile was seen after jumps of 61.6 (physics.md §6.4.1); the original
/// running down the owner's steep road kept its speed, playtest 2026-10-12].
pub fn landing_profile(speed: f32, drop: f32, step_height: f32) -> bool {
    speed >= air::LANDING_MIN_SPEED && drop > step_height
}

/// One step of `dt` s under gravity `g` (units/s², pulling down) from vertical speed `v`
/// (units/s, up positive): the rise over the step (negative for a drop) and the speed at
/// its end, exact for a constant pull at any step length: `v·dt − ½·g·dt²` and `v − g·dt`.
/// A jump at `sqrt(2·g·h)` thus peaks at `h`, and a fall's time and touchdown speed for a
/// given drop are the same at every physics rate (physics.md §5.4). With a `max_fall`
/// speed the fall holds that speed from the moment it reaches it.
///
/// [design: until 2026-11-11 the speed was lowered first and the feet moved at the new
/// speed (semi-implicit Euler), which falls `½·g·dt²` farther each step: a jump peaked
/// `v0·dt/2` low (59.2 at 60 Hz, 61.0 at 240, against the original's 61.5-61.6, §6), and a
/// fall went about `½·g·t·dt` farther than gravity takes it (5.7 units after 1 s at 60 Hz).]
pub fn gravity_step(v: f32, g: f32, dt: f32, max_fall: Option<f32>) -> (f32, f32) {
    let end = v - g * dt;
    match max_fall {
        Some(max) if end < -max => {
            // The speed reaches -max `t` into the step (at its start when already past it).
            let t = if g > 0.0 { ((v + max) / g).clamp(0.0, dt) } else { 0.0 };
            (v * t - 0.5 * g * t * t - max * (dt - t), -max)
        }
        _ => (v * dt - 0.5 * g * dt * dt, end),
    }
}

/// Vertical speed of a swimming character with its feet at `feet_z` under a surface at
/// `surface`, asked to move vertically at `want` (physics.md §6.6, all [observed] at Lake
/// Mead): diving (`want` < 0) always applies; swimming up applies from the floating height
/// (`float_depth` under the surface) or deeper; otherwise, above the floating height, the
/// character sinks at `swim_sink_speed` and stops at that height; at or below it, it stays
/// at its depth (no buoyancy).
pub fn swim_vertical(p: &CharacterParams, feet_z: f32, surface: f32, want: f32, dt: f32) -> f32 {
    let float = surface - p.float_depth;
    if want < 0.0 || (want > 0.0 && feet_z <= float + FLOAT_TOLERANCE) {
        want
    } else if feet_z > float {
        -p.swim_sink_speed.min((feet_z - float) / dt.max(1e-6))
    } else {
        0.0
    }
}

/// How close above the floating height still counts as at it, game units (rounding of the
/// sink's last step) [engineering choice].
const FLOAT_TOLERANCE: f32 = 0.01;

/// Gap kept from walls and other obstacles met while moving, game units [observed: the
/// game stopped 21.9 from the yard fence's face (`L4.phys.walk.fence_stop`): a radius of
/// 21.2 (§6.4.1) and the fence's 0.7 shell; that each obstacle's own shell is kept is
/// [hypothesis], as is the terrain's 3.5 against terrain walls].
const WALL_GAP: f32 = 0.7;

/// Headroom kept above the head when a step is climbed under something, and the lowest
/// step worth trying, game units [engineering choice].
const STEP_UP_MARGIN: f32 = 0.1;
const MIN_STEP_UP: f32 = 1.0;
/// How far a step-up may tuck the head under a ceiling it would meet (issue #6053)
/// [hypothesis: the original's player walks out of Ranger Station Charlie's mobile home
/// onto the plank under its door header with the feet at 6864-6870, its head of about 130
/// reaching up to about 5 above the header's lip (6994.7 by `fnvtool phys cell --ray`),
/// physics.md §6.9.4; how the original gives its head the room is not measured].
const HEAD_GIVE: f32 = 6.0;

/// A step's horizontal motion counts as blocked below this share of what was asked
/// [engineering choice].
const STEP_BLOCKED: f32 = 0.9;

/// The least rise, game units, that counts [`step_up_move`]'s result as a step up,
/// measured from where flat ground would put the shape (the feet less the support's gap):
/// flat ground and descents come out at 0 or lower, a cone resting on a step's edge with
/// its flat tip just short of the top at about the gap or more. The rise was measured from
/// the feet with a minimum of 0.5, which refused rises of a few tenths down to slightly
/// below zero on such edges and held the player on 24-unit catwalk steps until a jump
/// [observed: `fnvtool phys walk` up the REPCONN Facility's stairs, physics.md §6.9.1];
/// [engineering choice].
const MIN_STEP_RISE: f32 = 0.25;

/// How far ahead of the axis a step's top must be walkable for [`step_up_move`] to climb
/// onto it, game units: the cone bottom first rests on the edge with the axis this far
/// short of it at most (3.2 + 24 / 1.58 for the highest step) [engineering choice].
const STEP_PROBE: f32 = 19.0;

/// A step up that rapier's autostep refuses: its last check casts the shape down onto the
/// step and refuses a steep contact normal, and the character's cone bottom (radius 3.2,
/// rising 1.58 per unit, physics.md §6.4.1) meets a step's edge with its own face, 57.7°
/// from level, whenever the flat tip is not yet over the step: so every ledge with a
/// shallow top (the camper's door steps at the Powder Ganger camp, playtest list 5 item
/// 17) needed a jump.
///
/// Here: lift the shape by `lift` (the headroom, at most `step_height`), move it by the
/// horizontal `want` (sliding along walls), and put it down again onto what is below. It
/// climbs only onto a walkable top: straight down from the axis, or from `STEP_PROBE`
/// ahead of it (the cone resting on the edge, the tip short of the top), a walkable
/// surface within a few units of where the feet came down; or onto a crest no higher
/// than `step_height` above the walkable surface the character last stood on
/// ([`on_crest`]: a threshold's lip with no top, a
/// ramp's upper end beyond a gap, which the original walks over without a jump [observed:
/// capture of the original, 2026-11-14, physics.md §6.9.2]); a steep slope rising less
/// than a step per frame is not climbed so [hypothesis: the original climbs such ledges
/// without a jump, the owner's playtest; its step height is not measured]. A step the
/// wedge rule stopped ([`wedged`]) is tried too: a door jamb and the lip beside it wedged
/// the character in the doorway's corner. Actors and creatures walk with the same rules
/// (`plan_move`).
/// Returns the translation (rapier units), writing the sweep contacts into `hits`.
#[allow(clippy::too_many_arguments)]
fn step_up_move(
    q: &rapier3d::pipeline::QueryPipeline,
    kcc: &KinematicCharacterController,
    c: &Character,
    pos: &Pose,
    want: Vector,
    lift: f32,
    walkable: f32,
    base: f32,
    k: f32,
    dt: f32,
    hits: &mut Vec<CharacterCollision>,
    tall: Option<f32>,
) -> Option<Vector> {
    let flat = KinematicCharacterController { autostep: None, snap_to_ground: None, ..*kcc };
    let up = Vector::Z * lift * k;
    let lifted = Pose::from_translation(pos.translation + up);
    hits.clear();
    let h = flat.move_shape(dt, q, c.shape.as_ref(), &lifted, want, |hit| hits.push(hit));
    let across = Vector::new(h.translation.x, h.translation.y, 0.0);
    if across.length() < 1e-3 * k {
        return None;
    }
    let ahead = Pose::from_translation(lifted.translation + across);
    let opts = ShapeCastOptions { max_time_of_impact: (lift + TERRAIN_SHELL) * k, target_distance: 0.0, stop_at_penetration: false, compute_impact_geometry_on_penetration: true };
    // [design, #2511] If the bare cast misses or only reaches level ground without a
    // rise, try the horizontal sweep's gap: a small cone can still be just outside the
    // edge. This fallback must meet a crest off the flat tip, never just flat ground.
    let (down, offset) = match q.cast_shape(&ahead, -Vector::Z, c.shape.as_ref(), opts) {
        Some((_, down)) if down.normal1.z < LEVEL || lift * k - down.time_of_impact + c.gap * k >= MIN_STEP_RISE * k => (down, 0.0),
        _ => {
            let offset = c.gap.min(WALL_GAP).max(c.params.skin);
            let (_, down) = q.cast_shape(&ahead, -Vector::Z, c.shape.as_ref(), ShapeCastOptions { target_distance: offset * k, ..opts })?;
            (down, offset)
        }
    };
    let drop = down.time_of_impact;
    // [design, #2511] Subtract the cast clearance from the rise above flat ground:
    // clearance alone must not turn a level support into a step.
    let rise = lift * k - drop + (c.gap - offset) * k;
    // Or an edge met by the cone's face, off its flat tip, which the shape crossing a gap
    // comes down onto a little lower than it was held before: a plank ramp's upper end
    // beyond a threshold's lip (issue #2494). It must then be a crest (`on_crest`).
    let off_axis = (down.witness1.x - ahead.translation.x).hypot(down.witness1.y - ahead.translation.y) / k;
    if offset > 0.0 && off_axis <= c.params.bottom_flat + CREST_OFF_TIP {
        return None;
    }
    let low = rise < MIN_STEP_RISE * k;
    let sunk_onto_edge = off_axis > c.params.bottom_flat + CREST_OFF_TIP && rise > -CREST_SINK * k;
    if low && !sunk_onto_edge {
        return None;
    }
    let feet = ahead.translation - Vector::Z * (drop + c.params.height / 2.0 * k);
    let dir = across / across.length();
    let top = |from: Vector| {
        let ray = rapier3d::geometry::Ray::new(from + Vector::Z * (c.params.step_height * k), -Vector::Z);
        q.cast_ray_and_get_normal(&ray, (c.params.step_height + STEP_TOP_BELOW) * k, true).filter(|(_, r)| r.normal.z >= walkable).map(|(_, r)| (from.z + c.params.step_height * k - r.time_of_impact) / k)
    };
    let feet_z = feet.z / k;
    if let Some(tread) = tall {
        // A stair's taller riser (issue #5797): only onto a walkable top no more than
        // `stair_step_height` above the tread, that a character can stand on: no crest,
        // no thin edge, and the top reaches `step_width` past the probe at about the same
        // height (a landing or a tread, not a wall's narrow top) [design]. The cone meets
        // a riser this high with its full radius, so it rests on the edge with the axis up
        // to the radius short of it: the probe looks just past that.
        let highest = tread + c.params.stair_step_height + STAIR_TOP_LEVEL;
        let lowest = feet_z - STEP_TOP_BELOW;
        let tall_top = |from: Vector| {
            let ray = rapier3d::geometry::Ray::new(Vector::new(from.x, from.y, highest * k), -Vector::Z);
            q.cast_ray_and_get_normal(&ray, (highest - lowest).max(0.0) * k, true).filter(|(_, r)| r.normal.z >= walkable).map(|(_, r)| highest - r.time_of_impact / k)
        };
        let probe = STEP_PROBE.max(c.params.radius + STAIR_PROBE_PAST);
        let deep = |z: f32| tall_top(feet + dir * ((probe + c.params.step_width) * k)).is_some_and(|d| (d - z).abs() <= STAIR_TOP_LEVEL);
        let landing = [feet, feet + dir * (probe * k)].into_iter().find_map(|p| tall_top(p).filter(|&z| z > lowest));
        if low || offset > 0.0 || !landing.is_some_and(deep) {
            return None;
        }
        return Some(Vector::new(across.x, across.y, lift * k - drop));
    }
    let on_top = [feet, feet + dir * (STEP_PROBE * k)].into_iter().any(|p| top(p).is_some_and(|z| z > feet_z - STEP_TOP_BELOW && z < feet_z + STEP_TOP_ABOVE));
    if (low || !on_top || offset > 0.0) && !on_crest(q, c, &down, dir, base, k) {
        // Or a steep face that tops out within a step (issue #9495): the frame's rise up
        // it is taken however small, as long as it is one.
        let rises = offset == 0.0 && rise > MIN_FACE_RISE * k;
        if !rises || !on_low_face(q, c, &down, dir, base, k) {
            return None;
        }
    }
    let lowered = Vector::new(across.x, across.y, lift * k - drop);
    // The step's contacts, for pushing and the touched list.
    Some(lowered)
}

/// Whether walkable ground [`STEP_PROBE`] ahead of `c`'s feet along `v` lies a step
/// below what they rest on (the feet less their gap): more than [`MIN_STEP_UP`] and at
/// most `step_height` lower.
fn lower_ahead(q: &rapier3d::pipeline::QueryPipeline, c: &Character, v: [f32; 2], walkable: f32, k: f32) -> bool {
    horizontal_dir(v).is_some_and(|d| {
        let from = Vector::new(c.feet[0] + d[0] * STEP_PROBE, c.feet[1] + d[1] * STEP_PROBE, c.feet[2] - c.gap) * k;
        let ray = rapier3d::geometry::Ray::new(from, -Vector::Z);
        q.cast_ray_and_get_normal(&ray, c.params.step_height * k, true)
            .is_some_and(|(_, r)| r.normal.z >= walkable && r.time_of_impact / k > MIN_STEP_UP)
    })
}

/// The height of the tread `c` stands on, for a stair climb (issue #5797): where the shape
/// at `pos` rests on its support (a cast down within its gap and [`SUPPORT_MARGIN`]), when
/// the surface there is walkable, looked at just beyond the contact away from the axis. On
/// a level tread that is the feet less the gap; a cone perched on a tread's edge rests on
/// the edge, above its feet, and the tread lies beyond it [design].
fn stair_tread(q: &rapier3d::pipeline::QueryPipeline, c: &Character, pos: &Pose, walkable: f32, k: f32) -> Option<f32> {
    let opts = ShapeCastOptions { max_time_of_impact: (c.gap + SUPPORT_MARGIN) * k, target_distance: 0.0, stop_at_penetration: false, compute_impact_geometry_on_penetration: true };
    let (_, hit) = q.cast_shape(pos, -Vector::Z, c.shape.as_ref(), opts)?;
    if hit.normal1.z < STAIR_TREAD_HOLD {
        return None;
    }
    let w = hit.witness1;
    let out = Vector::new(w.x - pos.translation.x, w.y - pos.translation.y, 0.0);
    let out = if out.length() > 1e-3 * k { out / out.length() } else { Vector::ZERO };
    let ray = rapier3d::geometry::Ray::new(w + out * (STAIR_TREAD_LOOK * k) + Vector::Z * (STAIR_TREAD_LOOK * k), -Vector::Z);
    q.cast_ray_and_get_normal(&ray, 2.0 * STAIR_TREAD_LOOK * k, true)
        .filter(|(_, r)| r.normal.z >= walkable)
        .map(|(_, r)| (w.z + STAIR_TREAD_LOOK * k - r.time_of_impact) / k)
}

/// How far beyond a support's contact [`stair_tread`] looks for its top, and how far above
/// and below it, game units [design: past an edge's rounding, well short of a riser].
const STAIR_TREAD_LOOK: f32 = 1.0;
/// The least upward share of the contact normal for [`stair_tread`]'s support: a cone
/// resting on an edge with its face meets it at about 0.53, a side touching a riser's face
/// at about 0 [design].
const STAIR_TREAD_HOLD: f32 = 0.25;

/// Whether `shape` at `pose` overlaps nothing the query sees by more than [`FIT_DEPTH`]:
/// resting on a support or touching a wall still fits.
fn fits(q: &rapier3d::pipeline::QueryPipeline, shape: &dyn rapier3d::parry::shape::Shape, pose: &Pose, k: f32) -> bool {
    q.intersect_shape(*pose, shape).all(|(_, co)| {
        rapier3d::parry::query::contact(pose, shape, co.position(), co.shape(), 0.0)
            .ok()
            .flatten()
            .is_none_or(|ct| ct.dist >= -FIT_DEPTH * k)
    })
}

/// Overlap [`fits`] still takes for contact (game units) [engineering choice: well above
/// the solver's rounding, well below any shell].
const FIT_DEPTH: f32 = 0.01;

/// Whether the shape [`step_up_move`] put down rests on a crest: an edge with no walkable
/// top behind it, such as the zero-thickness lip of a caravan's threshold (issue #2494,
/// physics.md §6.9.2) or the upper end of a plank ramp hanging over a gap. The cone
/// bottom meets such an edge with its own steep face, so the contact is not a walkable
/// top and the step's other checks find none (the floor under the axis lies more than
/// [`STEP_TOP_BELOW`] under the perched feet, beyond the edge is a gap). It counts when
/// the contact `down` holds the shape up, lies at most `step_height` above `base`
/// ([`crest_base`]: a higher edge stays a wall, however thin, also after earlier steps
/// perched the cone on it), and just beyond it along
/// `dir` the surface falls away more steeply than the slope limit or is walkable and no
/// higher than the edge: a steep slope continues upwards beyond its contact, and across
/// one sideways the surface stays about as high and is not walkable, so neither counts
/// [design].
fn on_crest(q: &rapier3d::pipeline::QueryPipeline, c: &Character, down: &ShapeCastHit, dir: Vector, base: f32, k: f32) -> bool {
    let p = &c.params;
    let edge = down.witness1;
    if down.normal1.z <= 0.0 || edge.z / k > base + p.step_height + CREST_EPS {
        return false;
    }
    let beyond = Vector::new(edge.x, edge.y, edge.z + p.step_height * k) + dir * (CREST_PROBE * k);
    let ray = rapier3d::geometry::Ray::new(beyond, -Vector::Z);
    let reach = p.step_height + CREST_PROBE + CREST_DROP;
    match q.cast_ray_and_get_normal(&ray, reach * k, true) {
        None => true,
        Some((_, r)) => {
            let z = (beyond.z - r.time_of_impact) / k;
            let edge_z = edge.z / k;
            z < edge_z - CREST_DROP || (r.normal.z >= p.max_slope_deg.to_radians().cos() && z <= edge_z + CREST_LEVEL)
        }
    }
}

/// Whether the shape [`step_up_move`] put down rests on a steep face that tops out no
/// higher than a step (issue #9495, physics.md §6.9.7): the sloped side of a raised tile,
/// a heap of rubble or a stair's leaning riser. Such a face, between the slope limit and
/// the cone bottom's own 57.7°, is no wall the cone rides over and no slope it walks up,
/// and a top narrower than [`STEP_PROBE`] lies between the two places the step-up looks for
/// one. From the contact along `dir` the ground must go on up without a break and then,
/// within [`FACE_REACH`], level out or fall away, nowhere higher than `step_height` above
/// `base` ([`crest_base`], as for a crest: what earlier steps up the face gained does not
/// raise the limit). A slope that goes on rising past that stays too steep to climb, and an
/// edge with lower ground beyond it is [`on_crest`]'s [design].
fn on_low_face(q: &rapier3d::pipeline::QueryPipeline, c: &Character, down: &ShapeCastHit, dir: Vector, base: f32, k: f32) -> bool {
    let p = &c.params;
    // Never higher than a step above the last walkable footing: the slide along the face
    // can lift the feet a little before the first step up it.
    let base = c.stair.footing.map_or(base, |z| z.min(base));
    let limit = base + p.step_height + CREST_EPS;
    let foot = down.witness1;
    let start = foot.z / k;
    if down.normal1.z <= 0.0 || start > limit {
        return false;
    }
    let walkable = p.max_slope_deg.to_radians().cos();
    // Looked down on from a step above the limit, so that ground over the limit is seen.
    let from = limit + p.step_height;
    let mut top = start;
    for i in 1..=(FACE_REACH / FACE_LOOK) as usize {
        let at = foot + dir * (i as f32 * FACE_LOOK * k);
        let ray = rapier3d::geometry::Ray::new(Vector::new(at.x, at.y, from * k), -Vector::Z);
        let hit = q.cast_ray_and_get_normal(&ray, (from - base + CREST_DROP) * k, true).map(|(_, r)| (from - r.time_of_impact / k, r.normal.z));
        match hit {
            Some((z, _)) if z > limit => return false,
            // Risen, and level enough to stand on.
            Some((z, n)) if z > top - CREST_LEVEL && n >= walkable => return z > start + CREST_LEVEL,
            Some((z, _)) if z > top - CREST_LEVEL => top = top.max(z),
            // Falls away behind its top (the contact itself, when it is the face's top edge
            // and the far side falls less steeply along `dir` than a crest's must).
            _ => return true,
        }
    }
    false
}

/// How far ahead of its contact [`on_low_face`] looks for the top of a steep face, and in
/// what steps, game units [design: a face a step (24) high at 47° is 22.4 deep; half the
/// flat tip's width finds a top as narrow as the tip].
const FACE_REACH: f32 = 24.0;
const FACE_LOOK: f32 = 1.5;
/// The least a step up a steep face rises, game units [engineering choice: above the
/// casts' rounding; a slow walk at 144 steps a second gains about 0.2].
const MIN_FACE_RISE: f32 = 0.02;

/// The height [`on_crest`]'s limit counts from, game units: within a run of step-up
/// perches ([`Character::perch_base`]) the height the run started from (or the feet less
/// the gap, when lower); else the walkable surface straight under the feet within
/// `step_height`, as standing there (the floor under a cone placed or walked onto an
/// edge, which a perch's raised feet must not stand in for), or, with none so near, the
/// feet less the gap (a cone that jumped or fell onto an edge high above the ground steps
/// on from where it rests) [design].
fn crest_base(q: &rapier3d::pipeline::QueryPipeline, c: &Character, walkable: f32, k: f32) -> f32 {
    let start = c.feet[2] - c.gap;
    if let Some(base) = c.perch_base {
        return base.min(start);
    }
    let ray = rapier3d::geometry::Ray::new(vec3(c.feet) * k, -Vector::Z);
    q.cast_ray_and_get_normal(&ray, c.params.step_height * k, true)
        .filter(|(_, r)| r.normal.z >= walkable)
        .map_or(start, |(_, r)| (c.feet[2] - r.time_of_impact / k).min(start))
}

/// Whether a contact at `at` with the obstacle's normal `n` is an edge in the ground the
/// character stands on (its feet less their gap at `rest`) and no wall: two triangles'
/// shared side inside a mesh's level floor, or the edge where that floor drops away. The
/// cone bottom meets it with its own steep face, and the cast reports that face's normal.
/// Such an edge lies no higher than the feet's rest and the ground just beyond it is no
/// higher either; a steep face's rises there, and a ledge's edge lies above the rest. The
/// wedge rule ([`wedged`]) took one beside a wall for a corner and held the character there
/// (issue #9495, physics.md §6.9.7) [design].
fn ground_edge(q: &rapier3d::pipeline::QueryPipeline, n: Vector, at: Vector, rest: f32, k: f32) -> bool {
    let across = n.x.hypot(n.y);
    // A wall proper, or a contact above the ground stood on.
    if n.z < GROUND_EDGE_MIN_Z || across < 1e-3 || at.z / k > rest + CREST_LEVEL {
        return false;
    }
    let into = Vector::new(-n.x / across, -n.y / across, 0.0);
    let up = 2.0 * GROUND_EDGE_LOOK;
    let ray = rapier3d::geometry::Ray::new(at + into * (GROUND_EDGE_LOOK * k) + Vector::Z * (up * k), -Vector::Z);
    // Nothing within that reach: no higher.
    q.cast_ray(&ray, (up - CREST_LEVEL) * k, true).is_none()
}

/// How far beyond its contact [`ground_edge`] looks, game units, and the least upward share
/// of the normal it looks at: the cone's own face has 0.53 [design].
const GROUND_EDGE_LOOK: f32 = 1.0;
const GROUND_EDGE_MIN_Z: f32 = 0.25;

/// Whether the ground straight under `c`'s feet, within `step_height`, is too steep to walk.
fn steep_below(q: &rapier3d::pipeline::QueryPipeline, c: &Character, walkable: f32, k: f32) -> bool {
    let ray = rapier3d::geometry::Ray::new(vec3(c.feet) * k, -Vector::Z);
    q.cast_ray_and_get_normal(&ray, c.params.step_height * k, true).is_some_and(|(_, r)| r.normal.z < walkable)
}

/// How far beyond the edge [`on_crest`] looks, and how much lower the surface there must be
/// to fall away (steeper than 45° over that distance), game units [design: past a
/// zero-thickness lip, short of the 10-22 units of gap behind a caravan's threshold].
const CREST_PROBE: f32 = 2.0;
const CREST_DROP: f32 = 2.0;
/// How much higher than the edge a walkable surface beyond it may lie and still count as
/// the edge's own top (a rounding allowance), game units [design].
const CREST_LEVEL: f32 = 0.25;
/// Rounding allowance on the crest's height limit, game units [design: an edge exactly
/// `step_height` high is taken].
const CREST_EPS: f32 = 0.01;
/// How far off the flat tip a crest's contact must lie, and how much lower than it was held
/// before the shape may come down onto it, game units [design: the shape crossing a
/// threshold's gap onto a ramp's end sank 0.56 (the test
/// `character_walks_out_over_a_threshold_lip`); on flat ground the contact lies under the
/// tip, so a slide along a wall corner is not taken as a step].
const CREST_OFF_TIP: f32 = 0.5;
const CREST_SINK: f32 = 2.0;

/// How far a step's top may lie below and above the feet set down on it (the cone
/// resting on the edge holds the feet up to `STEP_TOP_BELOW` under the top), game units
/// [engineering choice: the cone at the probe's distance is 1.58 × (19 − 3.2) = 25 above
/// its tip].
const STEP_TOP_BELOW: f32 = 4.0;
const STEP_TOP_ABOVE: f32 = 26.0;

/// A stair climb (issue #5797, physics.md §6.9.6, [`StairClimb`]): a walkable footing at
/// least this much above the one before is a step up; after one the character may walk
/// this far on the ground and still climb a riser up to `stair_step_height`, game units
/// [design: half a 24-unit riser; past a tread's depth, with room for the axis to come up
/// to the next riser].
const STAIR_MIN_RISE: f32 = 12.0;
const STAIR_RUN: f32 = 64.0;
/// Rounding allowance on the slope a stair's step up must beat, game units [design].
const STAIR_SLOPE_EPS: f32 = 0.5;
/// How far past the character's radius a tall step looks for the riser's top, game units
/// [design: the cone's full radius rests on a riser above 1.58 × (radius − 3.2), 29.7 for
/// the player, with the axis the radius short of the edge].
const STAIR_PROBE_PAST: f32 = 2.0;

/// A stair climb under way (issue #5797, physics.md §6.9.6) [design]: the character's last
/// walkable footing on the ground, and how far it walked since. A footing at least
/// [`STAIR_MIN_RISE`] above the one before, and more than a walkable slope rises over the
/// distance between them, is a step up: the character went up a riser
/// (rapier's autostep or [`step_up_move`], perched on edges between). After one, a riser
/// up to `stair_step_height` is climbed while the character has walked less than
/// [`STAIR_RUN`] on the ground. A cone perched on an edge has the tread beyond it as its
/// footing when that lies no more than `step_height` above the last footing (treads
/// shallower than its radius); a higher edge, met from level ground, is a ledge's and
/// starts no climb.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct StairClimb {
    /// The feet less their gap where the character last started a step on walkable ground.
    footing: Option<f32>,
    /// Distance walked on the ground since then, game units.
    since: f32,
    /// How much further it may walk and still climb a stair's taller riser.
    run: Option<f32>,
}

impl StairClimb {
    /// A step starts on walkable ground with the feet (less their gap) at `z`.
    fn stood(&mut self, z: f32, max_slope_deg: f32) {
        if let Some(before) = self.footing {
            let rise = z - before;
            if rise >= STAIR_MIN_RISE && rise > self.since * max_slope_deg.to_radians().tan() + STAIR_SLOPE_EPS {
                self.run = Some(STAIR_RUN);
            }
        }
        self.footing = Some(z);
        self.since = 0.0;
    }

    /// Whether a tread at `z` that a perched cone rests on can be the climb's next: no
    /// more than a step above the last footing (an edge higher than that, met from the
    /// ground, is a ledge's) [design].
    fn next_tread(&self, z: f32, step_height: f32) -> bool {
        self.footing.is_some_and(|f| z <= f + step_height + CREST_EPS)
    }

    /// A step on the ground moved the character `across` horizontally.
    fn walked(&mut self, across: f32) {
        self.since += across;
        self.run = self.run.map(|r| r - across).filter(|&r| r > 0.0);
    }
}
/// How far a tall step's top may vary in height between the probe and `step_width`
/// beyond it, game units [design: a level landing, not a sloping or stepped surface].
const STAIR_TOP_LEVEL: f32 = 2.0;

/// How much farther than its gap a walkable support may be and still count as standing
/// on it, game units [engineering choice: covers a step's gravity from rest (½·g·dt²:
/// 0.095 units at 60 Hz, 0.38 at 30) and the controller's nudges].
const SUPPORT_MARGIN: f32 = 1.0;

/// Normal z above which a hit counts as an exactly level surface (see `move_character`).
const LEVEL: f32 = 0.99999;

/// Normal z (either way) below which a hit counts as an upright wall's (see
/// `move_character`) [engineering choice: within 0.6 degrees of upright].
const UPRIGHT: f32 = 0.01;

/// Distance beyond the gap within which a wall the capsule already touches counts for
/// [`wedged`], game units [engineering choice].
const WALL_MARGIN: f32 = 0.5;

/// Below this horizontal motion (game units x scale) `wedged` answers no.
const WEDGE_MIN_SPEED: f32 = 1e-6;

/// Whether a horizontal motion `v` is wedged between the walls whose horizontal normals
/// (unit, pointing out of each wall) are given: every wall it pushes into would, after
/// sliding along it, push into another. The only motion along both is then up the crease
/// of the walls, which for walls a character cannot climb means no horizontal motion
/// (the multi-plane clip of sliding controllers). rapier's controller slides along one
/// wall at a time and, in a concave corner, alternated between the faces: the capsule
/// went back and forth about 2 units per step [observed: `fnvtool phys walk` into rock
/// 0x000EDE82, physics.md §6.1].
pub fn wedged(v: [f32; 2], walls: &[[f32; 2]]) -> bool {
    let speed = v[0].hypot(v[1]);
    if speed < WEDGE_MIN_SPEED {
        return false;
    }
    let eps = 1e-3 * speed;
    let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];
    let mut pushed = walls.iter().copied().filter(|&n| dot(v, n) < -eps);
    if pushed.clone().nth(1).is_none() {
        return false;
    }
    pushed.all(|a| {
        let d = dot(v, a);
        let slid = [v[0] - d * a[0], v[1] - d * a[1]];
        walls.iter().any(|&b| dot(a, b) < 0.999 && dot(slid, b) < -eps)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_wedge_but_single_walls_and_open_sides_do_not() {
        let west = [-1.0, 0.0]; // a wall east of the character, facing west
        let south = [0.0, -1.0]; // a wall north of it, facing south
        // Into the inside corner (north-east): stuck.
        assert!(wedged([1.0, 0.2], &[west, south]));
        assert!(wedged([1.0, 1.0], &[west, south]));
        // Along the corner's open side: slides.
        assert!(!wedged([1.0, -0.2], &[west, south]));
        // One wall, or the same wall twice: slides.
        assert!(!wedged([1.0, 0.2], &[west]));
        assert!(!wedged([1.0, 0.2], &[west, west]));
        // A V-shaped notch: two faces at 30 degrees either side of the motion.
        let (s, c) = 30f32.to_radians().sin_cos();
        assert!(wedged([1.0, 0.0], &[[-c, -s], [-c, s]]));
        // Not moving: nothing to decide.
        assert!(!wedged([0.0, 0.0], &[west, south]));
    }

    const G: f32 = 686.7;
    const RATES: [f32; 7] = [30.0, 60.0, 120.0, 144.0, 152.0, 160.0, 240.0];

    /// A jump's whole arc, step by step: (heights at each step's end, speeds).
    fn arc(v0: f32, dt: f32, steps: usize, max: Option<f32>) -> (Vec<f32>, Vec<f32>) {
        let (mut z, mut v) = (0.0f32, v0);
        let (mut zs, mut vs) = (Vec::new(), Vec::new());
        for _ in 0..steps {
            let (rise, end) = gravity_step(v, G, dt, max);
            z += rise;
            v = end;
            zs.push(z);
            vs.push(v);
        }
        (zs, vs)
    }

    #[test]
    fn gravity_steps_follow_the_parabola_at_every_rate() {
        let h = 61.6;
        let v0 = (2.0 * G * h).sqrt();
        for hz in RATES {
            let dt = 1.0 / hz;
            let n = (1.0 * hz).round() as usize;
            let (zs, vs) = arc(v0, dt, n, None);
            for (i, (z, v)) in zs.iter().zip(&vs).enumerate() {
                let t = (i + 1) as f32 * dt;
                let (want_z, want_v) = (v0 * t - 0.5 * G * t * t, v0 - G * t);
                assert!((z - want_z).abs() < 2e-3, "{hz} Hz, step {i}: z {z} vs {want_z}");
                assert!((v - want_v).abs() < 2e-3, "{hz} Hz, step {i}: v {v} vs {want_v}");
                // v² + 2·g·z holds at every step's end: the touchdown speed's rule.
                assert!((v * v + 2.0 * G * z - v0 * v0).abs() < 4.0, "{hz} Hz, step {i}: energy");
            }
            // The highest step's end is within a half step's drop of the apex (g·dt²/8).
            let apex = zs.iter().copied().fold(f32::MIN, f32::max);
            assert!(apex <= h + 1e-3 && h - apex <= G * dt * dt / 8.0 + 1e-3, "{hz} Hz: apex {apex}");
        }
    }

    #[test]
    fn gravity_step_holds_the_fall_at_its_max_speed() {
        let max = 500.0;
        for hz in RATES {
            let dt = 1.0 / hz;
            // From rest for 2 s: max speed reached at t1 = max/g, the drop exact either side.
            let n = (2.0 * hz).round() as usize;
            let (zs, vs) = arc(0.0, dt, n, Some(max));
            let t1 = max / G;
            for (i, (z, v)) in zs.iter().zip(&vs).enumerate() {
                let t = (i + 1) as f32 * dt;
                let want = if t <= t1 { -0.5 * G * t * t } else { -0.5 * G * t1 * t1 - max * (t - t1) };
                assert!((z - want).abs() < 0.02, "{hz} Hz, step {i}: z {z} vs {want}");
                assert!(*v >= -max && (*v - (-G * t).max(-max)).abs() < 2e-3, "{hz} Hz, step {i}: v {v}");
            }
        }
        // Already past the max (a speed set from outside): held at it for the whole step.
        let (rise, end) = gravity_step(-800.0, G, 1.0 / 60.0, Some(max));
        assert!((rise + max / 60.0).abs() < 1e-5 && end == -max, "{rise} {end}");
        // No gravity: the speed carries the feet.
        assert_eq!(gravity_step(-10.0, 0.0, 0.5, Some(max)), (-5.0, -10.0));
    }

    #[test]
    fn reused_contact_buffers_match_fresh_plans_and_ordered_pushes() {
        use crate::water::WaterArea;
        use crate::world::{PhysParams, RefPose};
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};

        let fixture = || {
            let mut world = PhysWorld::new(PhysParams::default());
            let mut add = |id, position, half_extents, rotation, motion| {
                world.add_ref(&RefPose { form_id: id, position, rotation, scale: 1.0 }, &[CollisionObject {
                    node: None, node_block: 0, node_transform: Iso::IDENTITY, body_transform: Iso::IDENTITY,
                    motion, layer: 1, mass: 4.0, friction: 0.5, restitution: 0.0,
                    shape: Shape::Box { half_extents }.into(), shell: 0.0, material: None, wind: false,
                }]);
            };
            let level = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
            let (sin, cos) = 18.0_f32.to_radians().sin_cos();
            add(1, [0.0, 0.0, -10.0], [150.0, 230.0, 10.0], level, Motion::Static);
            add(2, [65.0, 0.0, 58.0], [4.0, 36.0, 60.0], level, Motion::Static);
            add(3, [10.0, 45.0, 58.0], [60.0, 4.0, 60.0], level, Motion::Static);
            add(4, [-25.0, -90.0, 0.0], [60.0, 30.0, 5.0], [cos, 0.0, -sin, 0.0, 1.0, 0.0, sin, 0.0, cos], Motion::Static);
            add(5, [48.0, 85.0, 12.0], [10.0, 10.0, 12.0], level, Motion::Dynamic);
            add(6, [260.0, 85.0, -120.0], [110.0, 145.0, 10.0], level, Motion::Static);
            let mut characters = [
                world.add_character(11, CharacterParams::default(), [3.0, -5.0, 2.0]),
                world.add_character(12, CharacterParams::default(), [-100.0, -90.0, 2.0]),
                world.add_character(13, CharacterParams::default(), [0.0, 85.0, 2.0]),
                world.add_character(14, CharacterParams::default(), [-110.0, 130.0, 1.0]),
            ];
            characters[0].hold_when_stuck_same_input = true;
            characters[3].hold_when_idle_static = true;
            world.step();
            (world, characters)
        };

        let (mut world, mut characters) = fixture();
        let (mut oracle, mut expected) = fixture();
        let mut touched = false;
        let mut landed = false;
        for frame in 0..190 {
            if frame == 145 {
                world.set_water(WaterArea::Interior, Some(60.0));
                oracle.set_water(WaterArea::Interior, Some(60.0));
            }
            world.update_queries_for(crate::world::QueryConsumer::Controller);
            oracle.update_queries_for(crate::world::QueryConsumer::Controller);
            for (i, (actual, expected)) in characters.iter_mut().zip(&mut expected).enumerate() {
                let input = CharacterInput {
                    velocity: match i {
                        0 => [120.0, 120.0],
                        1 => [120.0, 0.0],
                        2 => [170.0, 0.0],
                        _ => [0.0, 0.0],
                    },
                    jump: i == 2 && frame == 34,
                    ..Default::default()
                };
                let (step, push) = world.plan_move(actual, input);
                let (reference, reference_push) = oracle.held_move(expected, &input, oracle.params.dt)
                    .unwrap_or_else(|| oracle.plan_sweeps(expected, input, oracle.params.dt, &mut ContactScratch::default(), true));
                assert_eq!(step, reference, "frame {frame}, character {i}");
                assert_eq!(actual.vertical_speed, expected.vertical_speed);
                assert_eq!(actual.ground_gap, expected.ground_gap);
                assert_eq!(actual.stepped, expected.stepped);
                assert_eq!(actual.held_steps, expected.held_steps);
                assert_eq!(push.collisions.len(), reference_push.collisions.len());
                for (a, b) in push.collisions.iter().zip(&reference_push.collisions) {
                    assert_eq!(a.handle, b.handle);
                    assert_eq!(a.character_pos, b.character_pos);
                    assert_eq!(a.translation_applied, b.translation_applied);
                    assert_eq!(a.translation_remaining, b.translation_remaining);
                    assert_eq!(a.hit.time_of_impact, b.hit.time_of_impact);
                    assert_eq!(a.hit.normal1, b.hit.normal1);
                    assert_eq!(a.hit.normal2, b.hit.normal2);
                    assert_eq!(a.hit.witness1, b.hit.witness1);
                    assert_eq!(a.hit.witness2, b.hit.witness2);
                    assert_eq!(a.hit.status, b.hit.status);
                }
                touched |= !step.touched.is_empty();
                landed |= step.landed_speed.is_some();
                world.apply_move(actual, push);
                oracle.apply_move(expected, reference_push);
            }
            world.step();
            oracle.step();
            let bodies = |world: &PhysWorld| world.w.bodies.iter().filter(|(_, body)| body.is_dynamic())
                .map(|(handle, body)| (handle, body.linvel(), body.angvel())).collect::<Vec<_>>();
            assert_eq!(bodies(&world), bodies(&oracle));
        }
        assert!(touched && landed);
    }

    #[test]
    fn reused_step_hits_match_fresh_plans_at_a_crest_with_and_without_headroom() {
        use crate::world::{PhysParams, RefPose};
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use fnv_world::land::SIDE;

        fn fixture(low: bool) -> (PhysWorld, Character) {
            let mut world = PhysWorld::new(PhysParams::default());
            let params = CharacterParams::default();
            let heights = vec![0.0; SIDE * SIDE];
            for y in -1..=0 {
                world.add_terrain((0, y), &heights);
            }

            let mut add = |form_id, position, shape: Shape| {
                world.add_ref(&RefPose {
                    form_id, position, rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0,
                }, &[CollisionObject {
                    node: None, node_block: 0, node_transform: Iso::IDENTITY, body_transform: Iso::IDENTITY,
                    motion: Motion::Static, layer: 1, mass: 0.0, friction: 0.5, restitution: 0.0,
                    shape: shape.into(), shell: 0.0, material: None, wind: false,
                }]);
            };
            add(1, [-100.0, 0.0, 25.0], Shape::Box { half_extents: [200.0, 200.0, 25.0] });
            add(2, [0.0; 3], Shape::TriMesh {
                vertices: vec![[100.0, -200.0, 50.0], [100.0, 200.0, 50.0], [100.0, 200.0, 68.0], [100.0, -200.0, 68.0]],
                triangles: vec![[0, 1, 2], [0, 2, 3]], materials: vec![0; 2],
            });
            for (id, y) in [(3, 55.0), (4, -55.0)] {
                add(id, [100.0, y, 125.0], Shape::Box { half_extents: [20.0, 10.0, 75.0] });
            }
            if low {
                let bottom = 50.0 + params.height + params.skin + 0.25;
                add(5, [65.0, 0.0, bottom + 5.0], Shape::Box { half_extents: [65.0, 45.0, 5.0] });
            }
            let character = world.add_character(11, params, [0.0, 0.0, 50.0 + params.skin]);
            (world, character)
        }

        for low in [false, true] {
            let (mut world, mut character) = fixture(low);
            let (mut oracle, mut expected) = fixture(low);
            for frame in 0..180 {
                let velocity = if frame < 30 { [0.0; 2] } else { [115.5, 0.0] };
                let input = CharacterInput { velocity, ..Default::default() };
                world.update_queries_for(crate::world::QueryConsumer::Controller);
                oracle.update_queries_for(crate::world::QueryConsumer::Controller);
                let (step, push) = world.plan_move(&mut character, input);
                let (reference, reference_push) = oracle.plan_sweeps(&mut expected, input, oracle.params.dt, &mut ContactScratch::default(), true);
                assert_eq!(step, reference, "low headroom {low}, frame {frame}");
                assert_eq!(step.feet.map(f32::to_bits), reference.feet.map(f32::to_bits));
                assert_eq!(step.gap.to_bits(), reference.gap.to_bits());
                assert_eq!(step.landed_speed.map(f32::to_bits), reference.landed_speed.map(f32::to_bits));
                assert_eq!(character.perch_base.map(f32::to_bits), expected.perch_base.map(f32::to_bits));
                assert_eq!(character.stepped, expected.stepped);
                assert_eq!(
                    push.collisions.iter().map(|hit| (hit.handle, hit.hit.time_of_impact.to_bits())).collect::<Vec<_>>(),
                    reference_push.collisions.iter().map(|hit| (hit.handle, hit.hit.time_of_impact.to_bits())).collect::<Vec<_>>(),
                );
                world.apply_move(&character, push);
                oracle.apply_move(&expected, reference_push);
                world.step();
                oracle.step();
            }
            if low {
                assert!(character.feet[0] < 100.0, "{:?}", character.feet);
                assert_eq!(character.stepped, 0);
            } else {
                assert!(character.feet[0] > 130.0, "{:?}", character.feet);
                assert!(character.stepped > 0);
            }
        }
    }

    #[test]
    fn crouch_height_passes_low_opening_and_blocks_standup_under_lintel() {
        use crate::world::{PhysParams, PhysWorld, RefPose};
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};

        let box_obj = |half_extents: [f32; 3]| CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: 1,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        let pose = |id: u32, position: [f32; 3]| RefPose {
            form_id: id,
            position,
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        };

        let mut world = PhysWorld::new(PhysParams::default());
        // Wide static floor with top surface at z = 0.
        world.add_ref(&pose(1, [0.0, 0.0, -10.0]), &[box_obj([500.0, 500.0, 10.0])]);
        // Low lintel spanning x = 80..180, bottom at z = 100 (blocks standing 128.9, clears crouched ~79.9).
        world.add_ref(&pose(2, [130.0, 0.0, 125.0]), &[box_obj([50.0, 200.0, 25.0])]);
        world.step();

        let mut ch = world.add_character(10, CharacterParams::default(), [0.0, 0.0, 1.0]);
        for _ in 0..10 {
            world.move_character(&mut ch, CharacterInput::default());
            world.step();
        }
        // Standing (128.9) cannot pass x = 80 - radius (~58).
        for _ in 0..45 {
            world.move_character(&mut ch, CharacterInput { velocity: [200.0, 0.0], ..Default::default() });
            world.step();
        }
        assert!(ch.feet[0] < 70.0, "standing character must be blocked by lintel, got x={}", ch.feet[0]);

        // Shrink for sneak-bounding-box -> walks cleanly under the lintel.
        let crouched = HEIGHT * CROUCH_HEIGHT_SCALE;
        assert!(world.set_character_height(&mut ch, crouched));
        assert!((ch.params.height - crouched).abs() < 1e-3);
        for _ in 0..45 {
            world.move_character(&mut ch, CharacterInput { velocity: [120.0, 0.0], ..Default::default() });
            world.step();
        }
        assert!(ch.feet[0] > 95.0 && ch.feet[0] < 170.0, "crouched character should be under lintel, got x={}", ch.feet[0]);

        // Headroom check refuses to stand back up while directly underneath the lintel.
        assert!(!world.set_character_height(&mut ch, HEIGHT), "must not stand up into low lintel");
        assert!((ch.params.height - crouched).abs() < 1e-3);

        // Walk clear past the lintel (x > 210), then standing back up succeeds.
        for _ in 0..90 {
            world.move_character(&mut ch, CharacterInput { velocity: [150.0, 0.0], ..Default::default() });
            world.step();
        }
        assert!(ch.feet[0] > 210.0, "should clear lintel, got x={}", ch.feet[0]);
        assert!(world.set_character_height(&mut ch, HEIGHT), "should stand back up once clear");
        assert!((ch.params.height - HEIGHT).abs() < 1e-3);
    }

    #[test]
    fn a_character_handed_to_another_world_arrives_as_it_was_and_leaves_the_first() {
        use crate::world::{Filter, Owner, PhysParams, PhysWorld, RefPose};
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};

        // A wide static floor, its top at `top`.
        let floor = |w: &mut PhysWorld, id: u32, top: f32| {
            let object = CollisionObject {
                node: None,
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Static,
                layer: 1,
                mass: 0.0,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Box { half_extents: [2000.0, 2000.0, 10.0] }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            };
            let pose = RefPose { form_id: id, position: [0.0, 0.0, top - 10.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 };
            w.add_ref(&pose, &[object]);
            w.step();
        };
        let (mut here, mut there) = (PhysWorld::new(PhysParams::default()), PhysWorld::new(PhysParams::default()));
        floor(&mut here, 1, 0.0);
        floor(&mut there, 2, 500.0);
        // A crouched character walking on the first world's floor.
        let mut ch = here.add_character(7, CharacterParams::default(), [0.0, 0.0, 1.0]);
        assert!(here.set_character_height(&mut ch, HEIGHT * CROUCH_HEIGHT_SCALE));
        ch.hold_when_stuck = true;
        for _ in 0..30 {
            here.move_character(&mut ch, CharacterInput { velocity: [150.0, 0.0], ..Default::default() });
            here.step();
        }
        assert!(ch.grounded);
        let left_at = ch.feet;
        ch.walked_off_z = Some(left_at[2] - 4.0);
        let params = ch.params;

        let feet = [300.0, -200.0, 501.0];
        let mut ch = there.move_character_to(&mut here, ch, feet, [0.0, -150.0, 0.0]);
        assert_eq!(ch.params, params, "the same capsule, crouched");
        assert_eq!((ch.feet, ch.velocity, ch.vertical_speed), (feet, [0.0, -150.0], 0.0));
        assert!(ch.grounded && ch.hold_when_stuck);
        assert_eq!(ch.walked_off_z, Some(feet[2] - 4.0), "the heights it keeps move with the feet");
        // Gone from the first world: a ray down through where it stood meets the floor.
        let down = [0.0, 0.0, -1.0];
        let hit = here.queries().ray([left_at[0], left_at[1], left_at[2] + 300.0], down, 600.0, &Filter::default()).expect("the floor");
        assert!(matches!(hit.owner, Owner::Ref { form_id: 1, .. }), "{hit:?}");
        // In the second: the ray meets its capsule, and it walks on at the velocity it was given.
        let hit = there.queries().ray([feet[0], feet[1], feet[2] + 300.0], down, 600.0, &Filter::default()).expect("the character");
        assert_eq!(hit.owner, Owner::Character { id: 7 });
        there.move_character(&mut ch, CharacterInput { velocity: [0.0, -150.0], ..Default::default() });
        there.step();
        assert!(ch.feet[1] < feet[1] - 1.0 && (ch.feet[2] - feet[2]).abs() < 5.0, "{:?}", ch.feet);
    }
}
