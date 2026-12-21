//! NPC diagonal movement (Graphics › World and Animation, `npc-diagonal-movement`, off by
//! default: owner decision 2026-12-08, #6536) [design; every constant an engineering choice,
//! to be judged by eye]. An actor's locomotion plays one walk or run clip of four ways
//! (`fnv_actor::locomotion::choose`: forward within 45° of the travel, back beyond 135°,
//! else left or right; `Locomotion::step`), not a blend of two as the player's body does
//! (`fnv_actor::player_clips::direction_weights`). A fighter facing its target while it
//! goes at an angle (it strafes and backs away facing its target, `residents.rs`;
//! docs/design/combat-ai.md §12.6) so plays a clip whose feet step up to 45° off its way:
//! they slide over the ground. With the row on:
//!
//! - **The turn.** The lower body turns about the actor's up axis toward the travel, by the
//!   angle between the playing clip's way and it, at most [`MAX_TURN`] either way, so the
//!   feet step where the actor goes: at `Bip01 NonAccum`, which the pelvis and the legs
//!   hang from. The first bone from there toward the head that no leg hangs from turns back
//!   as far (`Bip01 Spine` on the people's and the super mutants' skeletons, `Bip01 Spine1`
//!   on the feral ghouls', whose legs hang from the spine [observed: the skeletons decoded
//!   with `fnvtool nif decode`, 2026-12-08]), so the upper body, the arms and the weapon keep
//!   the pose the clips give them, on the target. The player's diagonal turn is the same idea
//!   (`third_motion.rs`). While two clips cross-fade the turn is their angles mixed by their
//!   weights, so it goes over with the clips.
//! - **In game time.** The turn follows that angle by `1 - exp(-dt/TURN_SECONDS)` a frame of
//!   the game's clock: the same at any frame rate, slowed with VATS and slow motion, held
//!   while the clock stands.
//! - **Who.** Drawn actors of a human-type skeleton (`Bip01 NonAccum` with both thighs and
//!   the head below it): people (NPC_ and leveled NPC bases: humans and ghouls) and the
//!   creatures of the types Super Mutant and Feral Ghoul. Never the player's body (not an
//!   actor here) nor another player's stand-in (co-op draws it from the player's base), nor
//!   a creature of another type: deathclaws and protectrons have the same bones. Not while
//!   dead, hidden, on furniture, in the air or swimming.
//! - **Off.** The turn eases back over the same time and the bones are the clips' own again;
//!   with the row off nothing is written.
//! - **Cost.** An actor at rest costs a few comparisons; one that turns, a few rotations
//!   read and two written; one that moves, two feet read after the transforms are
//!   propagated (the slide below). Nothing is allocated per frame.
//!
//! Log, starting `npc diagonal movement:`: the row's state when it changes; one line per
//! skeleton saying which bones turn, or why none; the first time each actor goes more than
//! [`DIAGONAL`] off its clip's way with the row off, and the first time its legs turn that
//! far with it on; at debug level, every [`SAY_EVERY`] while an actor goes at such an angle,
//! the angle and its legs' turn; at the end of a run the summary, with how fast the
//! standing foot slid over the ground going straight, and at an angle with the row off and
//! on ([`measure`]): the slide is what the eye sees, measured on the drawn skeleton.

use crate::actors::ActorWorld;
use crate::furniture::OnFurniture;
use crate::head_look::animated_rotation;
use crate::limbs::ActorRig;
use crate::locomotion::{Dying, Locomotion};
use crate::ragdoll::Corpse;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use fnv_actor::locomotion::{Move, STAND_SPEED};
use fnv_sim::FormId;
use nvf_assets::actor::PreparedSkeleton;
use std::collections::HashSet;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

/// The most the lower body turns either way, radians: 40°, as the player's diagonal turn
/// (`third_motion.rs`) [design]. The clip chosen keeps the travel within 45° of its way, so
/// at most 5° of slide is left.
pub const MAX_TURN: f32 = 40.0 * PI / 180.0;
/// Time constant of the turn's ease, game seconds, as the player's diagonal turn [design].
pub const TURN_SECONDS: f32 = 0.2;
/// A clip more than this off the travel (radians, 10°) is a diagonal move for the log and
/// the summary.
pub const DIAGONAL: f32 = 10.0 * PI / 180.0;
/// The most the clip chosen is off the travel (`fnv_actor::locomotion::direction`: 45°).
/// Further off, the clip playing has not caught up with a change of way yet (a change of
/// clip does not start while one fades in, `Blend::step`); the summary counts that apart.
const CHOICE: f32 = FRAC_PI_4;
/// Below this (radians, about 0.06°) a turn easing back has ended, and the bones are the
/// clips' own again.
const REST: f32 = 1e-3;
/// How often an actor going at an angle says so at debug level, game seconds.
const SAY_EVERY: f32 = 0.5;
/// A foot within this of its height in the bind pose (above the actor's root, skeleton
/// units) stands on the ground, as `foot_ik::PLANTED` [design].
const PLANTED: f32 = 3.0;
/// A standing foot faster than this (units/s) was put somewhere, not slid there: left out.
const SLIDE_CAP: f32 = 2000.0;

/// The bones [observed: the human, super mutant and feral ghoul skeletons' node names].
const LOWER: &str = "Bip01 NonAccum";
const HEAD: &str = "Bip01 Head";
const THIGHS: [&str; 2] = ["Bip01 L Thigh", "Bip01 R Thigh"];
const FEET: [&str; 2] = ["Bip01 L Foot", "Bip01 R Foot"];
/// The creature types (CREA DATA, as the schema names them) whose skeletons are of the
/// human type: `creatures\smspinebreaker\skeleton.nif` and `creatures\ghoul\skeleton.nif`
/// [observed: `fnvtool actor creatures --all`, 2026-12-08].
const HUMAN_TYPE_CREATURES: [&str; 2] = ["Super Mutant", "Feral Ghoul"];

/// The row (`settings.rs`).
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct NpcDiagonalSettings {
    pub on: bool,
}

/// The bones turned on an actor (skeleton node indices).
#[derive(Debug, Clone, PartialEq)]
struct LegRig {
    /// `Bip01 NonAccum`: the lower body turns at it.
    lower: usize,
    /// The first bone from it toward the head that no leg hangs from: it turns back.
    upper: usize,
    /// The bones from below the skeleton's root down to `lower`'s parent, and from
    /// `lower`'s child down to `upper`'s parent (empty when that is `lower`).
    above: Vec<usize>,
    between: Vec<usize>,
    /// The feet, and their height above the root in the bind pose (the summary's slide).
    feet: [usize; 2],
    feet_bind: [f32; 2],
}

/// On an actor's root (inserted by this module on every drawn actor): its turn.
#[derive(Component, Debug)]
pub struct NpcDiagonal {
    /// `None`: not turned (not a human-type skeleton, or not an actor that turns).
    rig: Option<LegRig>,
    /// The lower body's turn as eased, radians, positive to the right.
    turn: f32,
    /// Per bone (`lower`, `upper`): the rotation the animation gave it and the one written
    /// over it last frame ([`animated_rotation`]).
    written: [Option<(Quat, Quat)>; 2],
    /// While it goes more than [`DIAGONAL`] off its clip's way: when its debug line was last
    /// said, game seconds (at most every [`SAY_EVERY`]).
    said_at: Option<f32>,
    /// Its first diagonal move with the row off, and its first turn with it on, logged.
    told: [bool; 2],
    /// What its standing foot's slide counts as this frame ([`NpcDiagonalStats::slide`]:
    /// 0 straight along its clip's way, 1 at an angle with the row off, 2 with it on), and
    /// where its feet were last frame (world space).
    sliding: Option<usize>,
    feet_at: [Option<Vec3>; 2],
}

/// What a run did, for the summary line.
#[derive(Resource, Default)]
pub struct NpcDiagonalStats {
    /// Actors given a state, and those of them that turn.
    pub actors: usize,
    pub rigged: usize,
    /// With the row off (`[0]`) and on (`[1]`): the seconds actors went more than
    /// [`DIAGONAL`] and at most [`CHOICE`] off their clips' way (summed over actors); the
    /// angle between the clips' way and the travel, and between the feet's way (the clips'
    /// after the turn) and the travel, each summed over those seconds; the seconds a clip
    /// went further off, catching up with a change of way.
    pub seconds: [f32; 2],
    pub clip_off: [f32; 2],
    pub feet_off: [f32; 2],
    pub catching: [f32; 2],
    /// How fast the standing foot slid over the ground (units/s, summed over the seconds
    /// measured) and those seconds: going straight along the clip's way (`[0]`), at an angle
    /// with the row off (`[1]`) and on (`[2]`) ([`measure`]).
    pub slide: [f32; 3],
    pub slide_secs: [f32; 3],
    /// Actors whose legs turned more than [`DIAGONAL`], and the largest turn (radians).
    pub turned: usize,
    pub most_turn: f32,
    /// The most actors turned in one frame.
    pub peak: usize,
    pub total: std::time::Duration,
    pub frames: u32,
    /// Skeletons already described in the log.
    described: HashSet<String>,
}

impl NpcDiagonalStats {
    /// `dt` seconds of an actor `off` radians off its clips' way, its legs turned `turn`.
    fn diagonal(&mut self, on: bool, off: f32, turn: f32, dt: f32) {
        let k = usize::from(on);
        if off.abs() > CHOICE {
            self.catching[k] += dt;
            return;
        }
        self.seconds[k] += dt;
        self.clip_off[k] += off.abs() * dt;
        self.feet_off[k] += (off - turn).abs() * dt;
    }
}

pub struct NpcDiagonalPlugin {
    pub on: bool,
}

impl Plugin for NpcDiagonalPlugin {
    fn build(&self, app: &mut App) {
        // After the frame's animation posed the skeletons, before the feet are set on the
        // ground (foot_ik.rs orders itself after `turn` and bends the turned legs) and the
        // heads turn (head_look.rs); transforms are propagated in PostUpdate.
        app.insert_resource(NpcDiagonalSettings { on: self.on })
            .init_resource::<NpcDiagonalStats>()
            .add_systems(Update, (attach, turn).chain().after(crate::locomotion::drive).before(crate::head_look::track))
            .add_systems(PostUpdate, measure.after(TransformSystems::Propagate))
            .add_systems(Last, report);
    }
}

// ---- the angles (pure) ------------------------------------------------------------------

/// `a` wrapped into [−π, π).
fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}

/// The way a walk or run clip steps in the actor's axes: radians from straight ahead,
/// positive to the right (forward 0, right π/2, back π, left −π/2); `None` for a clip
/// that does not move (the idle, the turns on the spot).
pub fn clip_way(mv: Move) -> Option<f32> {
    match mv {
        Move::Forward | Move::FastForward => Some(0.0),
        Move::Right | Move::FastRight => Some(FRAC_PI_2),
        Move::Backward | Move::FastBackward => Some(PI),
        Move::Left | Move::FastLeft => Some(-FRAC_PI_2),
        Move::Idle | Move::TurnLeft | Move::TurnRight => None,
    }
}

/// How far the travel (`velocity` in the actor's axes: x right, y forward) goes to the
/// right of `mv`'s way, radians (negative: to the left), the shorter way round; `None`
/// for a clip that does not move.
pub fn off_clip(velocity: [f32; 2], mv: Move) -> Option<f32> {
    clip_way(mv).map(|way| wrap(velocity[0].atan2(velocity[1]) - way))
}

/// The playing clips' angles to the travel, each through `f`, summed by their blend
/// weights (`cur` at `w`, `prev` the rest), and the weight of the clips that move.
fn mixed(velocity: [f32; 2], cur: Move, prev: Option<Move>, w: f32, f: impl Fn(f32) -> f32) -> (f32, f32) {
    let w = w.clamp(0.0, 1.0);
    [(Some(cur), w), (prev, 1.0 - w)].into_iter().filter_map(|(m, w)| Some((off_clip(velocity, m?)?, w))).fold((0.0, 0.0), |(sum, weight), (off, w)| (sum + f(off) * w, weight + w))
}

/// The lower body's turn wanted, radians to the right: each playing clip's angle to the
/// travel, at most [`MAX_TURN`] either way, mixed by the clips' blend weights. A clip that
/// does not move counts as no turn, so the turn comes in with a walk setting off; so does
/// one going more than a quarter turn off the travel (the way reversed while it still
/// plays: no turn of the hips makes its steps go there, and the side to turn to would flip
/// from frame to frame).
pub fn wanted_turn(velocity: [f32; 2], cur: Move, prev: Option<Move>, w: f32) -> f32 {
    mixed(velocity, cur, prev, w, |off| if off.abs() > FRAC_PI_2 { 0.0 } else { off.clamp(-MAX_TURN, MAX_TURN) }).0
}

/// How far the clips the blend shows step off the travel, radians to the right: the
/// moving clips' angles mixed by their weights; `None` while no clip moves.
pub fn shown_off(velocity: [f32; 2], cur: Move, prev: Option<Move>, w: f32) -> Option<f32> {
    let (sum, weight) = mixed(velocity, cur, prev, w, |off| off);
    (weight > 1e-3).then(|| sum / weight)
}

/// `turn` one frame of `dt` game seconds on toward `target`, exponentially at
/// [`TURN_SECONDS`]: the same at any frame rate, no change while the clock stands.
pub fn eased(turn: f32, target: f32, dt: f32) -> f32 {
    if dt <= 0.0 {
        return turn;
    }
    turn + (target - turn) * (1.0 - (-dt / TURN_SECONDS).exp())
}

/// New local rotations for the lower body's root (`lower`, its parent's rotation in the
/// actor's space `parent`) and the upper body's first bone (`upper`, its parent's rotation
/// in the actor's space before the turn `upper_parent`) that turn the lower body `turn`
/// radians to the right about the actor's up axis (z): each bone about its own place. The
/// upper body keeps its rotation in the actor's space, so the arms and the weapon keep
/// theirs.
pub fn turned_locals(parent: Quat, lower: Quat, upper_parent: Quat, upper: Quat, turn: f32) -> (Quat, Quat) {
    let right = Quat::from_rotation_z(-turn);
    let lower_new = (parent.inverse() * right * parent * lower).normalize();
    let upper_new = (upper_parent.inverse() * right.inverse() * upper_parent * upper).normalize();
    (lower_new, upper_new)
}

// ---- the actors -------------------------------------------------------------------------

/// The bones to turn on a skeleton, or why there are none: `Bip01 NonAccum` (not the root)
/// with both thighs, each with its foot below it, and the head below it.
fn leg_rig(skel: &PreparedSkeleton) -> Result<LegRig, String> {
    let find = |n: &str| skel.names.iter().position(|x| x.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(n)));
    let parent = |i: usize| skel.parents.get(i).copied().flatten();
    // The bones from `i` up to the root, `i` first (a loop in the parents ends it).
    let chain = |i: usize| std::iter::successors(Some(i), move |&n| parent(n)).take(skel.parents.len());
    let below = |i: usize, a: usize| chain(i).any(|n| n == a);
    let lower = find(LOWER).filter(|&i| i > 0).ok_or_else(|| format!("no {LOWER}"))?;
    let head = find(HEAD).filter(|&h| below(h, lower)).ok_or_else(|| format!("no {HEAD} below {LOWER}"))?;
    let [Some(left), Some(right)] = THIGHS.map(|t| find(t).filter(|&i| below(i, lower))) else {
        return Err(format!("no {} and {} below {LOWER}", THIGHS[0], THIGHS[1]));
    };
    let [Some(left_foot), Some(right_foot)] = [(FEET[0], left), (FEET[1], right)].map(|(f, thigh)| find(f).filter(|&i| below(i, thigh))) else {
        return Err(format!("no {} and {} below the thighs", FEET[0], FEET[1]));
    };
    // From the lower body's root's child up to the head.
    let mut path: Vec<usize> = chain(head).take_while(|&n| n != lower).collect();
    path.reverse();
    let k = path.iter().position(|&n| !below(left, n) && !below(right, n)).ok_or_else(|| format!("no bone toward {HEAD} without a leg below it"))?;
    let mut above: Vec<usize> = chain(lower).skip(1).take_while(|&n| n != 0).collect();
    above.reverse();
    let feet = [left_foot, right_foot];
    let feet_bind = feet.map(|f| skel.bind_world.get(f).map_or(0.0, |m| m.translation.z));
    Ok(LegRig { lower, upper: path[k], above, between: path[..k].to_vec(), feet, feet_bind })
}

/// Who `rig` is, for the turn: a person (an NPC_ base or a leveled list of them: humans
/// and ghouls) or a creature of a type whose skeleton is of the human type; else why not.
/// Never the player, nor another player's stand-in, which co-op draws from the player's
/// base.
fn actor_kind(rig: &ActorRig, world: Option<&ActorWorld>) -> Result<String, String> {
    if rig.reference == FormId::PLAYER_REF.0 || rig.base == FormId::PLAYER_BASE.0 {
        return Err("a player".into());
    }
    let w = world.ok_or("no actor records")?;
    match w.actors.sigs.get(&FormId(rig.base)) {
        Some(b"NPC_" | b"LVLN") => Ok("a person".into()),
        // The type of the creature its body comes from (a template's pick).
        Some(b"CREA" | b"LVLC") => match w.actors.creatures.get(&FormId(rig.body)).and_then(|c| c.kind.as_deref()) {
            Some(k) if HUMAN_TYPE_CREATURES.iter().any(|h| h.eq_ignore_ascii_case(k)) => Ok(format!("a creature of type {k}")),
            Some(k) => Err(format!("a creature of type {k}")),
            None => Err("a creature of no type".into()),
        },
        _ => Err("no actor record".into()),
    }
}

/// The drawn actors not given their [`NpcDiagonal`] yet.
type New = (With<Locomotion>, Without<NpcDiagonal>);

/// Give every drawn actor its [`NpcDiagonal`], once.
fn attach(mut commands: Commands, world: Option<Res<ActorWorld>>, mut stats: ResMut<NpcDiagonalStats>, new: Query<(Entity, &ActorRig), New>) {
    for (e, rig) in &new {
        let made = actor_kind(rig, world.as_deref()).and_then(|kind| leg_rig(&rig.skel).map(|legs| (legs, kind)));
        let name = |i: usize| rig.skel.names.get(i).cloned().flatten().unwrap_or_default();
        let said = match &made {
            Ok((legs, kind)) => format!("turns {} (the hips and the legs) and {} back ({kind})", name(legs.lower), name(legs.upper)),
            Err(why) => format!("no turn: {why}"),
        };
        let skeleton = fnv_vfs::normalize(&rig.skeleton);
        if stats.described.insert(format!("{skeleton}|{said}")) {
            debug!("npc diagonal movement: {skeleton}: {said}");
        }
        stats.actors += 1;
        stats.rigged += usize::from(made.is_ok());
        commands.entity(e).insert(NpcDiagonal { rig: made.ok().map(|m| m.0), turn: 0.0, written: [None; 2], said_at: None, told: [false; 2], sliding: None, feet_at: [None; 2] });
    }
}

/// Turn the lower body of `legs` by `turn` over the animated pose (what `transforms` hold,
/// or for a bone still holding what was written over it last frame, the rotation the
/// animation gave it then); `None` when a bone is not there.
fn pose(nodes: &[Entity], legs: &LegRig, turn: f32, written: &mut [Option<(Quat, Quat)>; 2], transforms: &mut Query<&mut Transform>) -> Option<()> {
    let rot = |i: usize| nodes.get(i).and_then(|&e| transforms.get(e).ok()).map(|t| t.rotation);
    let parent = legs.above.iter().try_fold(Quat::IDENTITY, |q, &i| rot(i).map(|r| q * r))?;
    let lower = animated_rotation(rot(legs.lower)?, written[0]);
    let upper_parent = legs.between.iter().try_fold(parent * lower, |q, &i| rot(i).map(|r| q * r))?;
    let upper = animated_rotation(rot(legs.upper)?, written[1]);
    let (lower_new, upper_new) = turned_locals(parent, lower, upper_parent, upper, turn);
    for (k, (i, base, new)) in [(legs.lower, lower, lower_new), (legs.upper, upper, upper_new)].into_iter().enumerate() {
        let mut t = transforms.get_mut(nodes[i]).ok()?;
        if t.rotation.dot(new).abs() < 1.0 - 1e-6 {
            t.rotation = new;
        }
        written[k] = Some((base, new));
    }
    Some(())
}

/// Give back to the clips the bones still holding what was written over them.
fn give_back(nodes: &[Entity], legs: &LegRig, written: &mut [Option<(Quat, Quat)>; 2], transforms: &mut Query<&mut Transform>) {
    for (k, i) in [legs.lower, legs.upper].into_iter().enumerate() {
        let (Some((base, w)), Some(&e)) = (written[k].take(), nodes.get(i)) else { continue };
        if let Ok(mut t) = transforms.get_mut(e) {
            if t.rotation.abs_diff_eq(w, 1e-6) {
                t.rotation = base;
            }
        }
    }
}

/// What [`turn`] reads and writes of an actor.
type Mover = (&'static ActorRig, &'static Locomotion, &'static InheritedVisibility, Has<Dying>, Has<Corpse>, Has<OnFurniture>, Option<&'static Name>, &'static mut NpcDiagonal);

/// Ease every turning actor's lower body toward its travel and pose it (the module notes).
pub(crate) fn turn(time: Res<Time>, settings: Res<NpcDiagonalSettings>, mut stats: ResMut<NpcDiagonalStats>, mut actors: Query<Mover>, mut transforms: Query<&mut Transform>, mut said: Local<Option<bool>>) {
    let t0 = std::time::Instant::now();
    let (dt, now, on) = (time.delta_secs(), time.elapsed_secs(), settings.on);
    if *said != Some(on) {
        *said = Some(on);
        info!("npc diagonal movement: {} (--npc-diagonal-movement)", if on { "on" } else { "off" });
    }
    let side = |a: f32| if a > 0.0 { "right" } else { "left" };
    let mut turning = 0;
    for (rig, lo, vis, dying, corpse, seated, name, mut st) in &mut actors {
        let st = &mut *st;
        let Some(legs) = st.rig.as_ref() else { continue };
        if !vis.get() || dying || corpse || seated || lo.hold {
            // Dead, hidden, seated or held: the death pose, the ragdoll or the furniture's
            // clip has the bones now; give back what was written over them first.
            give_back(&rig.nodes, legs, &mut st.written, &mut transforms);
            (st.turn, st.said_at, st.sliding) = (0.0, None, None);
            continue;
        }
        let grounded = !lo.in_air && !lo.swimming && lo.jump_clip().is_none();
        let moving = grounded && lo.velocity[0].hypot(lo.velocity[1]) >= STAND_SPEED;
        let (cur, prev, w) = (lo.blend.cur.mv, lo.blend.prev.map(|p| p.mv), lo.blend.weight());
        let target = if on && moving { wanted_turn(lo.velocity, cur, prev, w) } else { 0.0 };
        st.turn = eased(st.turn, target, dt);
        let who = name.map_or("an actor", |n| n.as_str());
        let shown = moving.then(|| shown_off(lo.velocity, cur, prev, w)).flatten();
        st.sliding = match shown.map(f32::abs) {
            Some(a) if a <= DIAGONAL => Some(0),
            Some(a) if a <= CHOICE => Some(1 + usize::from(on)),
            _ => None,
        };
        let off = shown.filter(|a| a.abs() > DIAGONAL);
        match off {
            Some(off) => {
                stats.diagonal(on, off, st.turn, dt);
                if st.said_at.is_none_or(|t| now - t >= SAY_EVERY) {
                    st.said_at = Some(now);
                    debug!("npc diagonal movement: {who} at {now:.2} s goes {:.0}° to the {} of its {} clip's way, its legs turned {:.0}°", off.abs().to_degrees(), side(off), cur.group(), st.turn.to_degrees());
                }
                if !on && !st.told[0] && off.abs() <= CHOICE {
                    st.told[0] = true;
                    debug!("npc diagonal movement: {who} goes {:.0}° to the {} of its {} clip's way: its feet slide (the row is off)", off.abs().to_degrees(), side(off), cur.group());
                }
            }
            None => st.said_at = None,
        }
        if on && st.turn.abs() > DIAGONAL && !st.told[1] {
            st.told[1] = true;
            stats.turned += 1;
            debug!("npc diagonal movement: {who} turns its legs toward its way, {:.0}° to the {} ({} clip, {:.0}° off it)", target.abs().to_degrees(), side(target), cur.group(), off.map_or(0.0, f32::abs).to_degrees());
        }
        stats.most_turn = stats.most_turn.max(st.turn.abs());
        if target == 0.0 && st.turn.abs() < REST {
            // Back on the clips.
            st.turn = 0.0;
            if st.written.iter().any(Option::is_some) {
                give_back(&rig.nodes, legs, &mut st.written, &mut transforms);
            }
            continue;
        }
        turning += usize::from(pose(&rig.nodes, legs, st.turn, &mut st.written, &mut transforms).is_some());
    }
    stats.peak = stats.peak.max(turning);
    stats.total += t0.elapsed();
    stats.frames += 1;
}

/// How fast each turning actor's standing foot slides over the ground ([`NpcDiagonalStats::slide`]),
/// once the transforms are propagated: the lower foot while it is within [`PLANTED`] of its
/// height in the bind pose, its speed over the ground since the last frame. A foot the clip
/// sets down where the actor goes stays put; one stepping off its way slides sideways.
fn measure(time: Res<Time>, mut stats: ResMut<NpcDiagonalStats>, mut actors: Query<(&ActorRig, &GlobalTransform, &mut NpcDiagonal)>, globals: Query<&GlobalTransform>) {
    let dt = time.delta_secs();
    for (rig, root, mut st) in &mut actors {
        let st = &mut *st;
        let (Some(legs), Some(k)) = (st.rig.as_ref(), st.sliding) else {
            st.feet_at = [None; 2];
            continue;
        };
        let to_actor = root.affine().inverse();
        let feet = legs.feet.map(|f| rig.nodes.get(f).and_then(|&e| globals.get(e).ok()).map(GlobalTransform::translation));
        let standing = (0..2).filter_map(|s| Some((s, to_actor.transform_point3(feet[s]?).z))).filter(|&(s, z)| z < legs.feet_bind[s] + PLANTED).min_by(|a, b| a.1.total_cmp(&b.1));
        if let (Some((s, _)), true) = (standing, dt > 0.0) {
            if let (Some(now), Some(before)) = (feet[s], st.feet_at[s]) {
                // Over the ground: in the actor's axes (z up), whatever the world's are.
                let speed = to_actor.transform_vector3(now - before).truncate().length() / dt;
                if speed < SLIDE_CAP {
                    stats.slide[k] += speed * dt;
                    stats.slide_secs[k] += dt;
                }
            }
        }
        st.feet_at = feet;
    }
}

/// The run's turns when the app exits (smoke tests read it).
fn report(mut exit: MessageReader<AppExit>, stats: Res<NpcDiagonalStats>, settings: Res<NpcDiagonalSettings>) {
    if exit.read().next().is_none() {
        return;
    }
    let mean = |sum: f32, secs: f32| if secs > 0.0 { (sum / secs).to_degrees() } else { 0.0 };
    let part = |k: usize| {
        let s = stats.seconds[k];
        format!("the clips {:.1}° off it, the feet {:.1}°", mean(stats.clip_off[k], s), mean(stats.feet_off[k], s))
    };
    let slide = |k: usize| if stats.slide_secs[k] > 0.0 { stats.slide[k] / stats.slide_secs[k] } else { 0.0 };
    let per_frame = stats.total.as_secs_f64() * 1e6 / f64::from(stats.frames.max(1));
    debug!(
        "npc diagonal movement summary: {}; {} of {} actors turn their legs; while off {:.1} s at an angle (10° to 45° off the clip's way), {}; while on {:.1} s, {}; {:.1} s further off while a clip caught up with a change of way; the standing foot slid {:.0} units/s going straight along the clip's way, {:.0} at an angle with the row off, {:.0} with it on ({:.1}, {:.1} and {:.1} s measured); legs turned in {} actors, at most {:.1}°; {per_frame:.1} µs a frame, at most {} actors turned at once",
        if settings.on { "on" } else { "off" },
        stats.rigged,
        stats.actors,
        stats.seconds[0],
        part(0),
        stats.seconds[1],
        part(1),
        stats.catching[0] + stats.catching[1],
        slide(0),
        slide(1),
        slide(2),
        stats.slide_secs[0],
        stats.slide_secs[1],
        stats.slide_secs[2],
        stats.turned,
        stats.most_turn.to_degrees(),
        stats.peak
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEG: f32 = PI / 180.0;

    /// A velocity in the actor's axes going `deg` degrees to the right of straight ahead.
    fn going(deg: f32) -> [f32; 2] {
        let (s, c) = (deg * DEG).sin_cos();
        [150.0 * s, 150.0 * c]
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn the_legs_turn_by_the_angle_between_the_clip_and_the_travel() {
        // Ahead and to the right on the forward clip (the choice keeps it within 45°).
        assert!(near(wanted_turn(going(30.0), Move::FastForward, None, 1.0), 30.0 * DEG));
        // Back and to the right on the back clip: the hips turn left, so their back points
        // where it goes.
        assert!(near(wanted_turn(going(150.0), Move::Backward, None, 1.0), -30.0 * DEG));
        assert!(near(wanted_turn(going(-150.0), Move::FastBackward, None, 1.0), 30.0 * DEG));
        // Ahead and to the left on the left clip, behind and to the right on the right one.
        assert!(near(wanted_turn(going(-60.0), Move::Left, None, 1.0), 30.0 * DEG));
        assert!(near(wanted_turn(going(120.0), Move::FastRight, None, 1.0), 30.0 * DEG));
        // Straight along a clip's way: no turn; a clip that does not move: none.
        assert!(near(wanted_turn(going(0.0), Move::Forward, None, 1.0), 0.0));
        assert!(near(wanted_turn(going(90.0), Move::Right, None, 1.0), 0.0));
        assert!(near(wanted_turn(going(30.0), Move::Idle, None, 1.0), 0.0));
        // Never past the limit.
        assert!(near(wanted_turn(going(45.0), Move::Forward, None, 1.0), MAX_TURN));
        assert!(near(wanted_turn(going(-80.0), Move::Forward, None, 1.0), -MAX_TURN));
        // The way reversed while the clip still plays (more than a quarter turn off): no
        // turn helps, and its side would flip from frame to frame.
        assert!(near(wanted_turn(going(100.0), Move::FastForward, None, 1.0), 0.0));
        assert!(near(wanted_turn(going(179.0), Move::Forward, None, 1.0), 0.0));
        assert!(near(wanted_turn(going(-179.0), Move::Forward, None, 1.0), 0.0));
    }

    #[test]
    fn a_cross_fade_mixes_the_clips_angles_by_their_weights() {
        // Going 50° right, from the forward clip (40° at most) to the right one (−40°), a
        // quarter of the way.
        assert!(near(wanted_turn(going(50.0), Move::FastRight, Some(Move::FastForward), 0.25), (0.25 * -40.0 + 0.75 * 40.0) * DEG));
        // Setting off from the idle: the turn comes in with the walk.
        assert!(near(wanted_turn(going(30.0), Move::Forward, Some(Move::Idle), 0.4), 0.4 * 30.0 * DEG));
        // What the blend shows: the moving clips' angles, the idle left out.
        assert!(near(shown_off(going(30.0), Move::Forward, Some(Move::Idle), 0.4).unwrap(), 30.0 * DEG));
        assert!(near(shown_off(going(50.0), Move::FastRight, Some(Move::FastForward), 0.5).unwrap(), 5.0 * DEG));
        assert_eq!(shown_off(going(30.0), Move::TurnLeft, Some(Move::Idle), 0.5), None);
    }

    #[test]
    fn the_ease_is_the_same_at_any_frame_rate_and_holds_while_the_clock_stands() {
        let settle = |fps: f32| (0..(fps as usize / 2)).fold(0.0, |t, _| eased(t, 30.0 * DEG, 1.0 / fps));
        let (a, b, c) = (settle(30.0), settle(60.0), settle(120.0));
        assert!(near(a, b) && near(b, c), "{a} {b} {c}");
        // Half a second is 2.5 time constants.
        assert!(near(a, 30.0 * DEG * (1.0 - (-2.5f32).exp())), "{a}");
        assert_eq!(eased(0.2, 0.5, 0.0), 0.2);
    }

    /// Bones whose axes are far from the actor's, as a skeleton's are: `Bip01` (yawed a
    /// quarter turn), its `NonAccum`, the pelvis and a thigh below it, and the spine.
    fn chain() -> (Quat, Quat, Quat, Quat, Quat) {
        let bip = Quat::from_rotation_z(FRAC_PI_2) * Quat::from_rotation_x(0.1);
        let lower = Quat::from_euler(EulerRot::XYZ, 0.2, -0.3, 1.4);
        let pelvis = Quat::from_euler(EulerRot::ZYX, -1.2, 0.4, 0.3);
        let thigh = Quat::from_euler(EulerRot::XYZ, 2.9, 0.2, -0.5);
        let spine = Quat::from_euler(EulerRot::YXZ, 0.6, -1.1, 0.2);
        (bip, lower, pelvis, thigh, spine)
    }

    fn same(p: Quat, q: Quat) -> bool {
        p.abs_diff_eq(q, 1e-4) || p.abs_diff_eq(-q, 1e-4)
    }

    #[test]
    fn the_hips_turn_toward_the_travel_and_the_upper_body_stays_on_the_target() {
        let (bip, lower, pelvis, thigh, spine) = chain();
        let turn = 30.0 * DEG;
        let (lower_new, spine_new) = turned_locals(bip, lower, bip * lower, spine, turn);
        // The thigh below the pelvis turned 30° to the right about the actor's up axis: a
        // direction level in the actor's space that it carries turns 30° clockwise seen from
        // above.
        let thigh_before = bip * lower * pelvis * thigh;
        let thigh_after = bip * lower_new * pelvis * thigh;
        assert!(same(thigh_after, Quat::from_rotation_z(-turn) * thigh_before));
        let level = thigh_before.inverse() * Vec3::Y;
        let carried = thigh_after * level;
        assert!(near(carried.x.atan2(carried.y), turn), "{carried}");
        // The spine, and so the chest, the arms and the weapon, as the clips have it.
        assert!(same(bip * lower_new * spine_new, bip * lower * spine));
        // No turn: the bones as they were.
        let (l, s) = turned_locals(bip, lower, bip * lower, spine, 0.0);
        assert!(same(l, lower) && same(s, spine));
    }

    #[test]
    fn on_the_ghouls_skeleton_the_bone_above_the_legs_turns_back() {
        // The feral ghoul's legs hang from `Bip01 Spine`: the first bone without a leg below
        // it is `Bip01 Spine1`, turned back over the spine it hangs from.
        let (bip, lower, _, _, spine) = chain();
        let spine1 = Quat::from_euler(EulerRot::XYZ, -0.4, 0.7, 0.1);
        let turn = -25.0 * DEG;
        let (lower_new, spine1_new) = turned_locals(bip, lower, bip * lower * spine, spine1, turn);
        assert!(same(bip * lower_new * spine * spine1_new, bip * lower * spine * spine1));
        assert!(same(bip * lower_new * spine, Quat::from_rotation_z(-turn) * bip * lower * spine));
    }

    fn skeleton(bones: &[(&str, Option<usize>)]) -> PreparedSkeleton {
        PreparedSkeleton { names: bones.iter().map(|(n, _)| Some(n.to_string())).collect(), parents: bones.iter().map(|(_, p)| *p).collect(), ..Default::default() }
    }

    #[test]
    fn the_bones_are_found_on_the_human_and_the_feral_ghoul_skeletons() {
        // The people's: the legs below the pelvis, the spine beside it.
        let human = skeleton(&[
            ("Scene Root", None),
            ("Bip01", Some(0)),
            ("Bip01 NonAccum", Some(1)),
            ("Bip01 Pelvis", Some(2)),
            ("Bip01 L Thigh", Some(3)),
            ("Bip01 R Thigh", Some(3)),
            ("Bip01 Spine", Some(2)),
            ("Bip01 Spine1", Some(6)),
            ("Bip01 Neck", Some(7)),
            ("Bip01 Head", Some(8)),
            ("Bip01 L Calf", Some(4)),
            ("Bip01 L Foot", Some(10)),
            ("Bip01 R Calf", Some(5)),
            ("Bip01 R Foot", Some(12)),
        ]);
        assert_eq!(leg_rig(&human), Ok(LegRig { lower: 2, upper: 6, above: vec![1], between: vec![], feet: [11, 13], feet_bind: [0.0; 2] }));
        // The feral ghoul's: the legs hang from the spine.
        let ghoul = skeleton(&[
            ("Scene Root", None),
            ("Bip01", Some(0)),
            ("Bip01 NonAccum", Some(1)),
            ("Bip01 Pelvis", Some(2)),
            ("Bip01 Spine", Some(2)),
            ("Bip01 L Thigh", Some(4)),
            ("Bip01 R Thigh", Some(4)),
            ("Bip01 Spine1", Some(4)),
            ("Bip01 Head", Some(7)),
            ("Bip01 L Foot", Some(5)),
            ("Bip01 R Foot", Some(6)),
        ]);
        assert_eq!(leg_rig(&ghoul), Ok(LegRig { lower: 2, upper: 7, above: vec![1], between: vec![4], feet: [9, 10], feet_bind: [0.0; 2] }));
        // No legs (a robot on a wheel, a turret): nothing turns.
        let legless = skeleton(&[("Scene Root", None), ("Bip01", Some(0)), ("Bip01 NonAccum", Some(1)), ("Bip01 Spine", Some(2)), ("Bip01 Head", Some(3))]);
        assert!(leg_rig(&legless).is_err());
    }
}
