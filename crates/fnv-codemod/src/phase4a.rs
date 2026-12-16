//! Code-mod API 0.4 (proposal) Phase 4A: the character motion tier, slice M1
//! (docs/design/code-mods-0.4-animation.md §4-6, §11).
//!
//! Domain types for the per-frame batches the engine sends to and receives from a
//! mod's motion instance, the gameplay-tier pose and movement claims, the batched
//! spatial queries and package file reads, with their validation and quotas, and
//! the host-bridge trait the engine implements.

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::ScopeEvent;

/// Claims one mod may hold (pose and movement each).
pub const MAX_POSE_CLAIMS_PER_MOD: usize = 64;
pub const MAX_MOVEMENT_CLAIMS_PER_MOD: usize = 64;
/// Extra bone names in one claim.
pub const MAX_CLAIM_EXTRA_BONES: usize = 64;
pub const MAX_BONE_NAME_BYTES: usize = 96;
/// One package file read (design §6.6).
pub const MAX_PACKAGE_FILE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_PACKAGE_PATH_BYTES: usize = 256;
/// Per-actor state blob carried between frames (design §5.4).
pub const MAX_ACTOR_STATE_BYTES: usize = 4096;
/// Bones in one returned pose.
pub const MAX_POSE_BONES: usize = 512;
/// Largest displacement one frame may ask for, game units (about 30 m).
pub const MAX_FRAME_DISPLACEMENT: f32 = 2048.0;
/// Default motion tier budget per frame for all mods (design §5.2).
pub const DEFAULT_MOTION_BUDGET_MS: u64 = 4;
/// A motion call stops (its instance is dropped and started again) only past
/// this, or the frame's budget if that is longer. Past the budget but within
/// this the call finishes and counts as an overrun: a thread put aside by
/// the system for a few milliseconds mid-call ran a 0.4 ms call past 4 ms and
/// stopped the instance [observed 2026-12-13, the owner's play] (design §5.2).
pub const MOTION_HARD_LIMIT_MS: u64 = 25;
/// A motion instance's first call may run this long whatever the frame's
/// budget: a mod loads its clip bank there (a 52 MB bank ran past 4 ms on a
/// busy machine and the instance was stopped [observed 2026-12-12, smoke]; it
/// took 126 to 140 ms alone, past 250 with three games loading at once).
/// Once an instance, so a restart's load gets it too (design §5.2).
pub const FIRST_MOTION_CALL_BUDGET_MS: u64 = 1000;
/// Physical rigs one mod may hold (design §6.5): 20 people and the player,
/// and room to spare. Twenty-one kinematic rigs of 18 bodies left the frame
/// time where it was without them [observed 2026-12-12: smoke
/// `codemod-motion-overhaul-crowd-20`, 15.0 against 15.8 ms a frame].
pub const MAX_RIGS_PER_MOD: usize = 24;
/// `physical-rig` commands one motion call may queue.
pub const MAX_RIG_COMMANDS_PER_CALL: usize = 256;
/// Bodies one command may name.
pub const MAX_RIG_BODIES: usize = 64;
/// Largest impulse, game units × mass per second.
pub const MAX_RIG_IMPULSE: f32 = 1.0e6;
/// The longest death hold a mod may ask for (`set-death-hold`), seconds: the
/// engine keeps a killed actor's rig the mod's that long before its corpse's
/// ragdoll takes it [design: GASP-style deaths are 1 to 2 s; more would hold
/// a dead body up on screen].
pub const MAX_DEATH_HOLD: f32 = 3.0;
/// `motion-debug` lines one motion call may draw (design §6.8); more are
/// dropped. A trajectory of 8 points and a few marks for 21 people is about
/// 300 [design].
pub const MAX_DEBUG_LINES: usize = 4096;
/// `motion-debug` labels one motion call may draw; more are dropped.
pub const MAX_DEBUG_LABELS: usize = 128;
/// Bytes of one label's text; longer is cut at a character.
pub const MAX_DEBUG_LABEL_BYTES: usize = 160;

/// Animation keys one motion call may emit (design §6.7).
pub const MAX_KEYS_PER_CALL: usize = 256;
/// Events sent with one actor's frame.
pub const MAX_EVENTS_PER_ACTOR: usize = 32;
/// A `sound` key's name.
pub const MAX_SOUND_NAME_BYTES: usize = 128;

/// A foot, for footstep keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Foot {
    Left,
    Right,
}

/// Why the engine took an actor's pose back (design §6.2 Suspension).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SuspendReason {
    Dialogue,
    Dead,
    OutCold,
    Scripted,
    Other,
}

/// A hit an actor took.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HitInfo {
    pub point: [f32; 3],
    pub direction: [f32; 3],
    pub force: f32,
    pub body_part: String,
    pub weapon_type: String,
    pub crippled: bool,
}

/// What happened to an actor since its last frame, sent with the frame
/// (design §6.7, engine to mod).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AnimEvent {
    /// A weapon was drawn or equipped; its type.
    Equip(String),
    Unequip,
    Fire,
    /// A reload began; the engine's reload time, seconds.
    ReloadStart(f32),
    MeleeStart,
    Jump,
    /// Landed; the vertical speed at impact, units per second.
    Land(f32),
    SneakOn,
    SneakOff,
    HitTaken(HitInfo),
    LimbCrippled(String),
    Death,
    PoseSuspended(SuspendReason),
    PoseResumed,
}

/// A key a mod emits for an actor in place of a vanilla clip's text key
/// (design §6.7, mod to engine).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AnimKey {
    WeaponAttach,
    WeaponDetach,
    MeleeHitWindow(bool),
    ThrowRelease,
    ReloadStage(u8),
    Footstep(Foot),
    Land,
    Sound(String),
}

/// How one body of a physical rig moves (design §6.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BodyMode {
    /// Follows the animated pose.
    Kinematic,
    /// Dynamic, its joint's motors turning it towards its target.
    Powered,
    /// Dynamic, its joint's damping only.
    Limp,
}

/// A powered body's target: its bone's rotation relative to its joint
/// parent's bone, and the motor's strength.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MotorTarget {
    pub body: u16,
    pub rot: [f32; 4],
    pub stiffness: f32,
    pub damping: f32,
    pub max_torque: f32,
}

/// A shape a mod draws over the world for one frame (`motion-debug`,
/// design §6.8): world space, game units, colour components 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub enum DebugShape {
    Line { from: [f32; 3], to: [f32; 3], color: [f32; 4] },
    Label { at: [f32; 3], text: String, color: [f32; 4] },
}

/// What a motion call asks of an actor's rig; the engine applies it before
/// the next physics step.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum RigCommand {
    SetModes {
        actor: u32,
        modes: Vec<(u16, BodyMode)>,
    },
    SetTargets {
        actor: u32,
        targets: Vec<MotorTarget>,
    },
    Impulse {
        actor: u32,
        body: u16,
        point: [f32; 3],
        impulse: [f32; 3],
    },
    /// Whether the engine plays its own hit reactions (staggers) on the actor
    /// while the rig exists (on at the start).
    HitReactions { actor: u32, engine: bool },
    /// Seconds a killing hit leaves the actor's rig the mod's before the
    /// corpse's ragdoll takes it (0, the start: at once). The engine sends the
    /// killing hit as its `hit-taken` too, and the actor unsuspended, flagged
    /// dead, until the hold ends.
    DeathHold { actor: u32, seconds: f32 },
}

/// A rig's bodies: their bones' names and each one's joint parent body
/// (-1 for the root).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RigInfo {
    pub bodies: Vec<String>,
    pub parents: Vec<i32>,
    /// Each body's mass as physics has it (empty when not known).
    #[serde(default)]
    pub masses: Vec<f32>,
}

/// One body after the last physics step, its bone's pose, game units.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RigBodyState {
    pub body: u16,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub lin_vel: [f32; 3],
    pub ang_vel: [f32; 3],
}

/// A rig's centre of mass (game units), its velocity (game units a second) and
/// its mass, and what its bodies touch, after the last physics step (design
/// §6.5, a balance controller's input).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RigBalance {
    pub center: [f32; 3],
    pub velocity: [f32; 3],
    pub mass: f32,
    pub contacts: Vec<RigContact>,
}

/// One body touching something: where (game units), the normal (a unit vector
/// from the thing into the body), the impulse of the last step (mass × game
/// units a second), and the actor or reference touched (none: the terrain).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RigContact {
    pub body: u16,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub impulse: f32,
    pub other: Option<u32>,
}

/// Why an emitted key was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// The actor was not sent in this call.
    UnknownActor(u32),
    TooMany,
    BadSound,
    BadRigCommand(&'static str),
}

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownActor(a) => write!(f, "actor {a:#x} was not sent in this call"),
            Self::TooMany => write!(
                f,
                "more than {MAX_KEYS_PER_CALL} keys or {MAX_RIG_COMMANDS_PER_CALL} rig commands in one call"
            ),
            Self::BadSound => write!(
                f,
                "a sound key needs a name of 1..={MAX_SOUND_NAME_BYTES} bytes"
            ),
            Self::BadRigCommand(why) => write!(f, "physical-rig: {why}"),
        }
    }
}

/// What one motion call emits besides its return value (animation keys and
/// rig commands), checked as it arrives.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallBuffer {
    actors: Vec<u32>,
    pub keys: Vec<(u32, AnimKey)>,
    pub rig: Vec<RigCommand>,
    /// `motion-debug` shapes, at most [`MAX_DEBUG_LINES`] lines and
    /// [`MAX_DEBUG_LABELS`] labels.
    pub debug: Vec<DebugShape>,
    debug_lines: usize,
    debug_labels: usize,
}

impl CallBuffer {
    /// A buffer for a call sending `actors`.
    pub fn for_call(actors: Vec<u32>) -> Self {
        Self {
            actors,
            keys: Vec::new(),
            rig: Vec::new(),
            ..Self::default()
        }
    }

    /// Keep a debug shape: one not finite, or past the call's limits, is
    /// dropped without an error (a drawing aid must never stop a mod).
    /// Colours are clamped to 0..=1; a label's text is cut to
    /// [`MAX_DEBUG_LABEL_BYTES`] at a character. Whether it is kept.
    pub fn push_debug(&mut self, shape: DebugShape) -> bool {
        let finite = |c: &[f32; 4]| c.iter().all(|v| v.is_finite());
        let clamp = |c: [f32; 4]| c.map(|v| v.clamp(0.0, 1.0));
        let shape = match shape {
            DebugShape::Line { from, to, color } => {
                if self.debug_lines >= MAX_DEBUG_LINES
                    || !finite3(from)
                    || !finite3(to)
                    || !finite(&color)
                {
                    return false;
                }
                self.debug_lines += 1;
                DebugShape::Line { from, to, color: clamp(color) }
            }
            DebugShape::Label { at, mut text, color } => {
                if self.debug_labels >= MAX_DEBUG_LABELS || !finite3(at) || !finite(&color) {
                    return false;
                }
                if text.len() > MAX_DEBUG_LABEL_BYTES {
                    let mut end = MAX_DEBUG_LABEL_BYTES;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.truncate(end);
                }
                self.debug_labels += 1;
                DebugShape::Label { at, text, color: clamp(color) }
            }
        };
        self.debug.push(shape);
        true
    }

    pub fn push_rig(&mut self, command: RigCommand) -> Result<(), KeyError> {
        let actor = match &command {
            RigCommand::SetModes { actor, modes } => {
                if modes.len() > MAX_RIG_BODIES {
                    return Err(KeyError::BadRigCommand("too many bodies"));
                }
                *actor
            }
            RigCommand::SetTargets { actor, targets } => {
                if targets.len() > MAX_RIG_BODIES {
                    return Err(KeyError::BadRigCommand("too many bodies"));
                }
                for t in targets {
                    let ok = [t.stiffness, t.damping, t.max_torque]
                        .iter()
                        .all(|v| v.is_finite() && *v >= 0.0);
                    if !ok {
                        return Err(KeyError::BadRigCommand(
                            "stiffness, damping and max-torque must be finite and not negative",
                        ));
                    }
                    if crate::phase3e::validate_quat("target", t.rot).is_err() {
                        return Err(KeyError::BadRigCommand(
                            "a target rotation is not a rotation",
                        ));
                    }
                }
                *actor
            }
            RigCommand::Impulse {
                actor,
                point,
                impulse,
                ..
            } => {
                let size = impulse.iter().map(|v| v * v).sum::<f32>().sqrt();
                if !finite3(*point) || !size.is_finite() || size > MAX_RIG_IMPULSE {
                    return Err(KeyError::BadRigCommand("impulse not finite or too large"));
                }
                *actor
            }
            RigCommand::HitReactions { actor, .. } => *actor,
            RigCommand::DeathHold { actor, seconds } => {
                if !seconds.is_finite() || !(0.0..=MAX_DEATH_HOLD).contains(seconds) {
                    return Err(KeyError::BadRigCommand("a death hold is 0 to 3 seconds"));
                }
                *actor
            }
        };
        if !self.actors.contains(&actor) {
            return Err(KeyError::UnknownActor(actor));
        }
        if self.rig.len() >= MAX_RIG_COMMANDS_PER_CALL {
            return Err(KeyError::TooMany);
        }
        self.rig.push(command);
        Ok(())
    }

    pub fn push(&mut self, actor: u32, key: AnimKey) -> Result<(), KeyError> {
        if !self.actors.contains(&actor) {
            return Err(KeyError::UnknownActor(actor));
        }
        if self.keys.len() >= MAX_KEYS_PER_CALL {
            return Err(KeyError::TooMany);
        }
        if let AnimKey::Sound(name) = &key {
            if name.is_empty() || name.len() > MAX_SOUND_NAME_BYTES {
                return Err(KeyError::BadSound);
            }
        }
        self.keys.push((actor, key));
        Ok(())
    }
}

/// A bone's pose, local to its parent: unit quaternion `[x, y, z, w]` and translation.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BonePose {
    pub rot: [f32; 4],
    pub pos: [f32; 3],
}

impl BonePose {
    pub const IDENTITY: Self = Self {
        rot: [0.0, 0.0, 0.0, 1.0],
        pos: [0.0; 3],
    };

    /// Finite values and a rotation that normalises; returns the normalised pose.
    pub fn validated(self) -> Option<Self> {
        if !self.pos.iter().all(|v| v.is_finite()) {
            return None;
        }
        let rot = crate::phase3e::validate_quat("bone rotation", self.rot).ok()?;
        Some(Self { rot, pos: self.pos })
    }
}

/// An actor's root: feet position (game units, Z up) and heading (radians).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RootTransform {
    pub pos: [f32; 3],
    pub yaw: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Stance {
    #[default]
    Stand,
    Sneak,
    Swim,
    Airborne,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SpeedClass {
    #[default]
    Idle,
    Walk,
    Run,
    Sprint,
}

/// Actions this frame (WIT `action-flags`), one bit each in WIT order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ActionFlags(pub u8);

impl ActionFlags {
    pub const JUMP: u8 = 1 << 0;
    pub const FIRE: u8 = 1 << 1;
    pub const RELOAD: u8 = 1 << 2;
    pub const EQUIP: u8 = 1 << 3;
    pub const UNEQUIP: u8 = 1 << 4;
    pub const MELEE: u8 = 1 << 5;
    pub const BLOCK: u8 = 1 << 6;
    pub const ACTIVATE: u8 = 1 << 7;

    pub fn contains(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
}

/// Actor state flags (WIT `frame-flags`), one bit each in WIT order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FrameFlags(pub u8);

impl FrameFlags {
    pub const FIRST_PERSON: u8 = 1 << 0;
    pub const IN_COMBAT: u8 = 1 << 1;
    pub const SUSPENDED: u8 = 1 << 2;
    pub const RAGDOLLED: u8 = 1 << 3;
    pub const DEAD: u8 = 1 << 4;

    pub fn contains(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Intent {
    pub desired_velocity: [f32; 3],
    pub desired_facing: f32,
    pub stance: Stance,
    pub speed_class: SpeedClass,
    pub aim_target: Option<[f32; 3]>,
    pub look_target: Option<[f32; 3]>,
    pub weapon_type: String,
    pub weapon_drawn: bool,
    pub actions: ActionFlags,
    pub path_corners: Vec<[f32; 3]>,
    /// A stick's push (the player's, with a controller or touch); `None` with keys and
    /// for NPCs.
    #[serde(default)]
    pub analog: Option<AnalogPush>,
}

/// How far a stick is pushed (0–1) and the ground speeds, units/s, of a walk and of a
/// full push in its direction (the WIT `analog-push`).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AnalogPush {
    pub push: f32,
    pub walk_speed: f32,
    pub full_speed: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GroundSample {
    pub grounded: bool,
    pub normal: [f32; 3],
    pub height: f32,
}

impl Default for GroundSample {
    fn default() -> Self {
        Self {
            grounded: false,
            normal: [0.0, 0.0, 1.0],
            height: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SkeletonInfo {
    pub skeleton_id: u32,
    pub skeleton_path: String,
    pub names: Vec<String>,
    pub parents: Vec<i32>,
    pub rest: Vec<BonePose>,
    pub accum_root: Option<u32>,
    pub non_accum_root: Option<u32>,
}

/// One claimed actor's input to `on-motion-prepare`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ActorFrameIn {
    pub actor: u32,
    pub lod: u8,
    pub state: Vec<u8>,
    pub skeleton_id: u32,
    pub skeleton: Option<SkeletonInfo>,
    pub root: RootTransform,
    pub velocity: [f32; 3],
    pub ground: GroundSample,
    pub intent: Intent,
    pub speed_mult: f32,
    pub flags: FrameFlags,
    /// Since this actor's last frame, oldest first; at most
    /// [`MAX_EVENTS_PER_ACTOR`] (older ones are dropped).
    pub events: Vec<AnimEvent>,
}

/// One actor's result of `on-motion-prepare`, validated.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MotionOut {
    pub actor: u32,
    pub state: Vec<u8>,
    pub displacement: [f32; 3],
    pub facing: Option<f32>,
    /// The capsule moves by `displacement` as given, height too, through
    /// what it meets and without falling (WIT `pass-through`).
    #[serde(default)]
    pub pass_through: bool,
    /// The first-person view lowered (game units) and rolled (radians), the
    /// player's only (WIT `view`); clamped by [`MotionOut::view_offset`].
    #[serde(default)]
    pub view: Option<[f32; 2]>,
}

/// The most a mod lowers the first-person view, game units.
pub const MAX_VIEW_DROP: f32 = 60.0;
/// The most a mod rolls the first-person view, radians.
pub const MAX_VIEW_ROLL: f32 = 0.5;

impl MotionOut {
    /// The view offset in range: drop 0..=[`MAX_VIEW_DROP`], roll within
    /// [`MAX_VIEW_ROLL`]; none when either is not a number.
    pub fn view_offset(&self) -> Option<[f32; 2]> {
        let [drop, roll] = self.view?;
        (drop.is_finite() && roll.is_finite()).then(|| [drop.clamp(0.0, MAX_VIEW_DROP), roll.clamp(-MAX_VIEW_ROLL, MAX_VIEW_ROLL)])
    }
}

/// One claimed actor's input to `on-pose-finalize`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ActorPost {
    pub actor: u32,
    pub skeleton_id: u32,
    pub actual_displacement: [f32; 3],
    pub root: RootTransform,
    pub ground: GroundSample,
    pub vanilla_pose: Option<Vec<BonePose>>,
    /// The actor's skeleton size; not sent to the guest, used to check its pose.
    pub bone_count: usize,
}

/// One actor's result of `on-pose-finalize`, validated: the bones to write.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PoseOut {
    pub actor: u32,
    /// `(bone index, local pose)` in ascending bone order.
    pub bones: Vec<(u32, BonePose)>,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum ClaimBones {
    #[default]
    All,
    LowerBody,
    UpperBody,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ClaimSpec {
    pub bones: ClaimBones,
    pub extra: Vec<String>,
    pub priority: u8,
    pub vanilla_as_input: bool,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum RootMotionMode {
    #[default]
    ModDisplacement,
    EngineVelocity,
}

/// Committed Phase 4A command from a gameplay-tier call transaction.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase4aCommand {
    ClaimPose {
        token: HandleToken,
        actor: u32,
        spec: ClaimSpec,
    },
    ReleasePose {
        token: HandleToken,
    },
    ClaimMovement {
        token: HandleToken,
        actor: u32,
        mode: RootMotionMode,
    },
    ReleaseMovement {
        token: HandleToken,
    },
    /// A physical rig on `actor` (design §6.5).
    CreateRig {
        token: HandleToken,
        actor: u32,
    },
    DestroyRig {
        token: HandleToken,
    },
}

/// Delivered to [`Phase4aHost`] in commit order.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase4aAction {
    Command {
        owner: OwnerScope,
        command: Phase4aCommand,
    },
    Scope(ScopeEvent),
}

/// Host bridge for Phase 4A. Queries run synchronously inside a guest call on the
/// engine's thread; they must not block on the code-mod host.
pub trait Phase4aHost: Send + Sync {
    fn apply_actions(&self, actions: &[Phase4aAction]);

    /// Claims the engine dropped (actor deleted, mod package gone) since the last drain.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }

    /// Bytes of `path` inside `mod_id`'s package; the engine confines the read.
    fn read_package_file(&self, _mod_id: &str, _path: &str) -> Result<Vec<u8>, String> {
        Err("package files are unavailable on this host".into())
    }

    /// `actor`'s rig layout, once the engine has built it.
    /// A cache file of `mod_id` (`mod_cache`); `None` when it is not there.
    fn read_cache_file(&self, _mod_id: &str, _name: &str) -> Result<Option<Vec<u8>>, String> {
        Err("this engine keeps no code-mod cache".into())
    }

    fn write_cache_file(&self, _mod_id: &str, _name: &str, _bytes: &[u8]) -> Result<(), String> {
        Err("this engine keeps no code-mod cache".into())
    }

    fn rig_info(&self, _actor: u32) -> Option<RigInfo> {
        None
    }

    /// The game clip at `path` (already checked by [`validate_game_clip_path`]),
    /// decoded and sampled (design §25).
    fn read_game_clip(&self, _path: &str) -> Result<GameClip, String> {
        Err("this engine reads no game clips".into())
    }

    /// `actor`'s rig bodies after the last physics step.
    fn rig_body_states(&self, _actor: u32) -> Option<Vec<RigBodyState>> {
        None
    }

    /// `actor`'s rig's centre of mass and contacts after the last physics step.
    fn rig_balance(&self, _actor: u32) -> Option<RigBalance> {
        None
    }

    /// The share of the motion budget `mod_id`'s calls took the last frame.
    fn motion_load(&self, _mod_id: &str) -> Option<f32> {
        None
    }

    /// Whether `motion-debug` shapes are drawn (the game runs with
    /// `--codemod-dev`); when not, the host drops them as they arrive.
    fn debug_shown(&self) -> Option<bool> {
        None
    }
}

fn finite3(v: [f32; 3]) -> bool {
    v.iter().all(|x| x.is_finite())
}

pub fn validate_bone_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_BONE_NAME_BYTES {
        return Err(format!("bone name must be 1..={MAX_BONE_NAME_BYTES} bytes"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err("bone name cannot contain control characters".into());
    }
    Ok(trimmed.to_owned())
}

pub fn validate_claim_spec(actor: u32, spec: &ClaimSpec) -> Result<ClaimSpec, String> {
    if actor == 0 {
        return Err("actor ref cannot be 0".into());
    }
    if spec.extra.len() > MAX_CLAIM_EXTRA_BONES {
        return Err(format!(
            "claim lists {} extra bones (max {MAX_CLAIM_EXTRA_BONES})",
            spec.extra.len()
        ));
    }
    let extra = spec
        .extra
        .iter()
        .map(|n| validate_bone_name(n))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ClaimSpec {
        bones: spec.bones,
        extra,
        priority: spec.priority,
        vanilla_as_input: spec.vanilla_as_input,
    })
}

/// A package-relative path: forward slashes, no drive, scheme or parent segments.
pub fn validate_package_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > MAX_PACKAGE_PATH_BYTES {
        return Err(format!("path must be 1..={MAX_PACKAGE_PATH_BYTES} bytes"));
    }
    if path.contains([':', '\\']) || path.starts_with('/') {
        return Err("path must be relative, with forward slashes and no drive or scheme".into());
    }
    for segment in path.split('/') {
        if segment.is_empty()
            || matches!(segment, "." | "..")
            || segment.ends_with([' ', '.'])
            || segment
                .chars()
                .any(|c| c.is_control() || "<>\"|?*".contains(c))
        {
            return Err("path contains an invalid segment".into());
        }
    }
    let lower = path.to_ascii_lowercase();
    if lower == "codemod.toml" || lower.ends_with(".wasm") {
        return Err("the manifest and component are not readable as data".into());
    }
    Ok(())
}

/// Samples a second of a game clip as `read-game-clip` returns it (design §25).
pub const GAME_CLIP_RATE: f32 = 30.0;
/// The longest game clip `read-game-clip` samples, seconds.
pub const MAX_GAME_CLIP_SECONDS: f32 = 60.0;
/// The most bone tracks `read-game-clip` returns.
pub const MAX_GAME_CLIP_TRACKS: usize = 256;
/// The longest game clip path, bytes.
pub const MAX_GAME_CLIP_PATH_BYTES: usize = 260;

/// One bone's track of a game clip, sampled at the clip's rate from its start:
/// local rotations `[x, y, z, w]` and positions, game axes, as the bone's
/// parent holds it. Either list is empty when the clip does not move it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GameClipTrack {
    pub bone: String,
    pub rotations: Vec<[f32; 4]>,
    pub positions: Vec<[f32; 3]>,
}

/// A vanilla `.kf` clip from the player's install, decoded and sampled by the
/// engine (`read-game-clip`, design §6.6, §25).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GameClip {
    /// The sequence's name.
    pub name: String,
    /// Seconds from the first sample to the last.
    pub length: f32,
    /// Samples a second ([`GAME_CLIP_RATE`]).
    pub rate: f32,
    /// The clip loops (its cycle type is loop).
    pub looping: bool,
    pub tracks: Vec<GameClipTrack>,
    /// Text keys, seconds from the start, as the clip has them.
    pub text_keys: Vec<(f32, String)>,
}

/// A game clip path as the virtual file system knows it: relative, under
/// `meshes\`, ending in `.kf`, either slash; returned lower-case with
/// backslashes. Never a drive, a scheme or a `..`.
pub fn validate_game_clip_path(path: &str) -> Result<String, String> {
    if path.is_empty() || path.len() > MAX_GAME_CLIP_PATH_BYTES {
        return Err(format!("path must be 1..={MAX_GAME_CLIP_PATH_BYTES} bytes"));
    }
    let norm = path.replace('/', "\\").to_ascii_lowercase();
    if norm.contains(':') || norm.starts_with('\\') {
        return Err("path must be relative to the game's Data, with no drive or scheme".into());
    }
    for segment in norm.split('\\') {
        if segment.is_empty()
            || matches!(segment, "." | "..")
            || segment.chars().any(|c| c.is_control() || "<>\"|?*".contains(c))
        {
            return Err("path contains an invalid segment".into());
        }
    }
    if !norm.starts_with("meshes\\") || !norm.ends_with(".kf") {
        return Err("a game clip is a .kf file under meshes\\".into());
    }
    Ok(norm)
}

/// Why a mod's motion output for one actor was refused (the actor falls back to
/// vanilla for the frame, design §5.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputError {
    UnknownActor(u32),
    Duplicate(u32),
    BadDisplacement(u32),
    BadFacing(u32),
    StateTooLarge(u32),
    BadPose(u32),
}

impl std::fmt::Display for OutputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownActor(a) => {
                write!(f, "output for actor {a:#x}, which was not in this frame")
            }
            Self::Duplicate(a) => write!(f, "two outputs for actor {a:#x}"),
            Self::BadDisplacement(a) => write!(
                f,
                "actor {a:#x}: displacement not finite or above {MAX_FRAME_DISPLACEMENT}"
            ),
            Self::BadFacing(a) => write!(f, "actor {a:#x}: facing is not finite"),
            Self::StateTooLarge(a) => {
                write!(f, "actor {a:#x}: state above {MAX_ACTOR_STATE_BYTES} bytes")
            }
            Self::BadPose(a) => write!(
                f,
                "actor {a:#x}: pose has a bad bone, too many bones or a mask that does not fit"
            ),
        }
    }
}

/// Keep the outputs for actors that were sent, one each, with sane values.
/// Returns the accepted outputs in input order and the refusals.
pub fn validate_motion_outputs(
    sent: &[u32],
    outputs: Vec<MotionOut>,
) -> (Vec<MotionOut>, Vec<OutputError>) {
    let mut accepted: Vec<Option<MotionOut>> = vec![None; sent.len()];
    let mut errors = Vec::new();
    for out in outputs {
        let Some(slot) = sent.iter().position(|&a| a == out.actor) else {
            errors.push(OutputError::UnknownActor(out.actor));
            continue;
        };
        if accepted[slot].is_some() {
            errors.push(OutputError::Duplicate(out.actor));
            continue;
        }
        let d = out.displacement;
        if !finite3(d) || (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > MAX_FRAME_DISPLACEMENT
        {
            errors.push(OutputError::BadDisplacement(out.actor));
            continue;
        }
        if out.facing.is_some_and(|f| !f.is_finite()) {
            errors.push(OutputError::BadFacing(out.actor));
            continue;
        }
        if out.state.len() > MAX_ACTOR_STATE_BYTES {
            errors.push(OutputError::StateTooLarge(out.actor));
            continue;
        }
        accepted[slot] = Some(out);
    }
    (accepted.into_iter().flatten().collect(), errors)
}

/// Turn a guest's `pose-out` (dense list plus optional bit mask) into the bones to
/// write. `bone_count` is the actor's skeleton size.
pub fn select_pose_bones(
    actor: u32,
    pose: &[BonePose],
    mask: &[u64],
    bone_count: usize,
) -> Result<Vec<(u32, BonePose)>, OutputError> {
    if pose.len() > MAX_POSE_BONES.min(bone_count) || mask.len() > bone_count.div_ceil(64).max(1) {
        return Err(OutputError::BadPose(actor));
    }
    let mut out = Vec::with_capacity(pose.len());
    for (i, bone) in pose.iter().enumerate() {
        let selected = mask.is_empty()
            || mask
                .get(i / 64)
                .is_some_and(|w| w & (1u64 << (i % 64)) != 0);
        if !selected {
            continue;
        }
        let bone = bone.validated().ok_or(OutputError::BadPose(actor))?;
        out.push((i as u32, bone));
    }
    Ok(out)
}

/// Keep the poses for actors that were sent, one each.
pub fn validate_pose_outputs(
    sent: &[(u32, usize)],
    outputs: Vec<(u32, Vec<BonePose>, Vec<u64>)>,
) -> (Vec<PoseOut>, Vec<OutputError>) {
    let mut accepted: Vec<Option<PoseOut>> = vec![None; sent.len()];
    let mut errors = Vec::new();
    for (actor, pose, mask) in outputs {
        let Some(slot) = sent.iter().position(|&(a, _)| a == actor) else {
            errors.push(OutputError::UnknownActor(actor));
            continue;
        };
        if accepted[slot].is_some() {
            errors.push(OutputError::Duplicate(actor));
            continue;
        }
        match select_pose_bones(actor, &pose, &mask, sent[slot].1) {
            Ok(bones) => accepted[slot] = Some(PoseOut { actor, bones }),
            Err(e) => errors.push(e),
        }
    }
    (accepted.into_iter().flatten().collect(), errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_spec_validation() {
        let spec = ClaimSpec {
            extra: vec![" Bip01 L Toe0 ".into()],
            ..Default::default()
        };
        assert_eq!(
            validate_claim_spec(7, &spec).unwrap().extra,
            ["Bip01 L Toe0"]
        );
        assert!(validate_claim_spec(0, &spec).is_err());
        let many = ClaimSpec {
            extra: vec!["b".into(); MAX_CLAIM_EXTRA_BONES + 1],
            ..Default::default()
        };
        assert!(validate_claim_spec(7, &many).is_err());
        let bad = ClaimSpec {
            extra: vec!["a\nb".into()],
            ..Default::default()
        };
        assert!(validate_claim_spec(7, &bad).is_err());
    }

    #[test]
    fn debug_shapes_past_the_limits_are_dropped() {
        let mut buf = CallBuffer::for_call(vec![7]);
        let line = |x: f32| DebugShape::Line {
            from: [x, 0.0, 0.0],
            to: [0.0, 0.0, 1.0],
            color: [2.0, -1.0, 0.5, 1.0],
        };
        assert!(!buf.push_debug(line(f32::NAN)));
        for i in 0..MAX_DEBUG_LINES {
            assert!(buf.push_debug(line(i as f32)));
        }
        assert!(!buf.push_debug(line(0.0)));
        assert_eq!(
            buf.debug[0],
            DebugShape::Line { from: [0.0; 3], to: [0.0, 0.0, 1.0], color: [1.0, 0.0, 0.5, 1.0] }
        );
        // Labels count apart from lines; a long one is cut at a character.
        let label = |text: &str| DebugShape::Label {
            at: [0.0; 3],
            text: text.into(),
            color: [1.0; 4],
        };
        assert!(buf.push_debug(label(&"é".repeat(MAX_DEBUG_LABEL_BYTES))));
        let DebugShape::Label { text, .. } = buf.debug.last().unwrap() else {
            panic!("a label");
        };
        assert_eq!(text.len(), MAX_DEBUG_LABEL_BYTES);
        for _ in 1..MAX_DEBUG_LABELS {
            assert!(buf.push_debug(label("a")));
        }
        assert!(!buf.push_debug(label("a")));
        assert_eq!(buf.debug.len(), MAX_DEBUG_LINES + MAX_DEBUG_LABELS);
    }

    #[test]
    fn rig_commands_are_checked_as_they_arrive() {
        let mut buf = CallBuffer::for_call(vec![7]);
        buf.push_rig(RigCommand::HitReactions {
            actor: 7,
            engine: false,
        })
        .unwrap();
        assert_eq!(
            buf.push_rig(RigCommand::HitReactions {
                actor: 8,
                engine: false
            }),
            Err(KeyError::UnknownActor(8))
        );
        buf.push_rig(RigCommand::DeathHold { actor: 7, seconds: 1.5 }).unwrap();
        for seconds in [-0.1, MAX_DEATH_HOLD + 0.1, f32::NAN] {
            assert!(matches!(
                buf.push_rig(RigCommand::DeathHold { actor: 7, seconds }),
                Err(KeyError::BadRigCommand(_))
            ));
        }
        let huge = RigCommand::Impulse {
            actor: 7,
            body: 0,
            point: [0.0; 3],
            impulse: [MAX_RIG_IMPULSE * 2.0, 0.0, 0.0],
        };
        assert!(matches!(
            buf.push_rig(huge),
            Err(KeyError::BadRigCommand(_))
        ));
        assert_eq!(buf.rig.len(), 2);
    }

    #[test]
    fn package_paths_stay_inside_the_package() {
        validate_package_path("data/motion.db").unwrap();
        validate_package_path("profiles/ue5.toml").unwrap();
        for bad in [
            "",
            "/abs",
            "../up",
            "a/../b",
            "c:/x",
            "a\\b",
            "codemod.toml",
            "mod.wasm",
            "a//b",
            "a/ b/.",
        ] {
            assert!(validate_package_path(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn motion_outputs_keep_one_sane_result_per_sent_actor() {
        let ok = MotionOut {
            actor: 0x14,
            displacement: [5.0, 0.0, 0.0],
            ..Default::default()
        };
        let outs = vec![
            ok.clone(),
            MotionOut {
                actor: 0x14,
                ..Default::default()
            },
            MotionOut {
                actor: 0x99,
                ..Default::default()
            },
            MotionOut {
                actor: 0x20,
                displacement: [f32::INFINITY, 0.0, 0.0],
                ..Default::default()
            },
            MotionOut {
                actor: 0x21,
                state: vec![0; MAX_ACTOR_STATE_BYTES + 1],
                ..Default::default()
            },
        ];
        let (accepted, errors) = validate_motion_outputs(&[0x20, 0x14, 0x21], outs);
        assert_eq!(accepted, [ok]);
        assert_eq!(
            errors,
            [
                OutputError::Duplicate(0x14),
                OutputError::UnknownActor(0x99),
                OutputError::BadDisplacement(0x20),
                OutputError::StateTooLarge(0x21),
            ]
        );
    }

    #[test]
    fn view_offsets_stay_in_range() {
        let view = |v| MotionOut { view: Some(v), ..Default::default() }.view_offset();
        assert_eq!(MotionOut::default().view_offset(), None);
        assert_eq!(view([12.0, -0.1]), Some([12.0, -0.1]));
        assert_eq!(view([500.0, 3.0]), Some([MAX_VIEW_DROP, MAX_VIEW_ROLL]));
        assert_eq!(view([-5.0, -3.0]), Some([0.0, -MAX_VIEW_ROLL]));
        assert_eq!(view([f32::NAN, 0.0]), None);
    }

    #[test]
    fn pose_masks_select_bones() {
        let pose = vec![BonePose::IDENTITY; 3];
        let all = select_pose_bones(1, &pose, &[], 70).unwrap();
        assert_eq!(all.iter().map(|b| b.0).collect::<Vec<_>>(), [0, 1, 2]);
        let some = select_pose_bones(1, &pose, &[0b101], 70).unwrap();
        assert_eq!(some.iter().map(|b| b.0).collect::<Vec<_>>(), [0, 2]);
        // More bones than the skeleton has, or a mask wider than it, are refused.
        assert!(select_pose_bones(1, &pose, &[], 2).is_err());
        assert!(select_pose_bones(1, &pose, &[0, 0, 0], 70).is_err());
        let bad = vec![BonePose {
            rot: [0.0; 4],
            pos: [0.0; 3],
        }];
        assert!(select_pose_bones(1, &bad, &[], 70).is_err());
        // Rotations come back normalised.
        let scaled = vec![BonePose {
            rot: [0.0, 0.0, 0.0, 2.0],
            pos: [1.0, 2.0, 3.0],
        }];
        assert_eq!(
            select_pose_bones(1, &scaled, &[], 70).unwrap()[0].1.rot,
            [0.0, 0.0, 0.0, 1.0]
        );
    }

    #[test]
    fn pose_outputs_keep_one_result_per_sent_actor() {
        let (ok, errors) = validate_pose_outputs(
            &[(1, 10), (2, 10)],
            vec![
                (1, vec![BonePose::IDENTITY], vec![]),
                (1, vec![], vec![]),
                (3, vec![], vec![]),
            ],
        );
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].actor, 1);
        assert_eq!(
            errors,
            [OutputError::Duplicate(1), OutputError::UnknownActor(3)]
        );
    }

}
