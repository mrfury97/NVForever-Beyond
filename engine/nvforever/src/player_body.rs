//! The player's own body in `--play` (docs/design/player-body.md), as two rigs:
//!
//! - **Third person**: the player's NPC_ (FormID 7) assembled like a placed NPC
//!   (`actors.rs`) on `characters\_male\skeleton.nif`, wearing what the simulation has
//!   equipped, standing at the character's feet and facing the view's heading. Seen in
//!   third person and while the camera circles the player.
//! - **First person**: the game's separate arms rig, `characters\_1stperson\skeleton.nif`,
//!   with the arms and hands only (`fnv_actor::first_person`: hands' `…1st.nif`
//!   variants, the `Arms` shapes of the upper body and of upper-body armour) and the
//!   weapon's first-person model (WEAP WNAM). Its `Bip01 Looking` node turns with the
//!   view's pitch, so arms and weapon follow the view, and the camera sits at its
//!   `Camera1st` node (118 units up, 78 crouched) [hypothesis: the node names; observed:
//!   the nodes, and the first-person sneak clips lower `Bip01 NonAccum` by 40;
//!   animation.md §9.5].
//!
//! Both play layered KF clips (`nvf_assets::anim_blend`) from their own folder, chosen by
//! `fnv_actor::player_clips`: an idle, movement in four directions walking or running,
//! sneaking, swimming, jumping and landing, turning on the spot, and the weapon drawn,
//! held (aimed down the sights, or blocking) and holstered, with the weapon moving
//! between the hand and the holster bone at the clips' `Attach`/`Detach` keys. Attacks
//! and reloads (combat step C4, `nvf_play::combat`): the body tells combat when the weapon
//! is out and how long the attack and reload clips run (`WeaponAnim`), and plays the clip
//! once each time combat counts an attack or a reload up (a round-by-round reload: the
//! opening clip, then the reload clip again for each round).
//!
//! The weapon model keeps its node tree under the `Weapon` node, and the clips move its
//! parts by name as they move bones: the slide, hammer and trigger of a pistol in its
//! attack clip, the magazine in its reload clip, a minigun's barrel in its spin clip
//! (animation.md §9.8).
//!
//! Runs in `nvf_play::player::BodySet`: after the character moved, before the camera is
//! placed. The eye (`Player::body_eye`) is the first-person rig's camera node. Without
//! actors (`--no-actors`) there is no body and the eye stays at the fixed eye height;
//! without a first-person skeleton the third-person body's head gives the eye and its
//! head is hidden in first person.
//!
//! **The body in first person** ([`PlayerBody::first_person_body`], `--first-person-body`
//! and the settings page; off as the original, which draws the arms rig alone): the
//! third-person body is drawn in first person too, without its head, standing so that
//! its eyes are under the camera, and upright whatever the pitch. While the arms rig's
//! arms are up the body's own arms and hands are hidden, and its weapon while it is in
//! the hand. On furniture the seated body is drawn without its head, the view turns no
//! further from the way the body faces than a neck does ([`seated_heading`]) and the eyes
//! go round the neck with it. While an idle drives the first-person view (the opening's
//! wake-up) the body is not drawn: the arms rig plays the idle alone. Nor in a
//! conversation's close-up ([`TalkZoom`]), whose aim then has the view: no seat or bed
//! turns it back meanwhile (docs/design/dialogue-play.md §8.8).
//!
//! **The shadow** [engineering choice; the original casts no sun shadows from the world]:
//! the third-person body casts the player's shadow in every view, head, arms and weapon
//! included, and the arms rig and its weapon cast none on the world. What of the body the
//! camera is not to see is drawn on [`SHADOW_LAYER`], which the sun casts from and no
//! camera sees, instead of being hidden (a hidden entity casts no shadow). The arms rig
//! is on [`ARMS_LAYER`], which the sun does not cast from. What the camera sees of the
//! body is on [`BODY_LAYER`], which the sun casts from and the flashlight does not. The unseen body stands where
//! the arms rig is and would shade it, so the arms rig takes its sun shadows from a light
//! of its own ([`ArmsShade`], `NifSurface::shade_light`) that casts from the world's
//! layer and the arms', but only what lies by the eye toward the sun ([`near_shade_casters`]), and
//! from the sun's own map what lies beyond the unseen body (`nif_material.wesl`
//! `shadow_past_body`): buildings, hills, what is seen of the body and the arms
//! themselves shade the arms, as before the unseen body cast anything.
//!
//! **Lying on a bed** ([`lying_view`]; owner requests 2026-10-10): in first person the
//! view is the lying body's, whether or not the body is drawn. It keeps its place in the
//! body's own frame while the body lies down and gets up, so the picture leans with the
//! head and ends on its side; the mouse turns the head in that frame, as far as a neck
//! does. In third person the camera's pivot is lifted clear of the bed.
//!
//! **Third-person body motion** ([`PlayerBody::third_motion`]; `--third-person-motion` and
//! the settings page's NVF Features › Visual Only rows, off by default: owner 2026-12-07, #6536;
//! `third_motion.rs`, docs/design/player-body.md §1.4a.5): in third person the body leans
//! into its movement, trails it, turns its hips into a diagonal run and sways on quick
//! turns, and the camera's pivot trails a rise or a fall, bobs with the footfalls and sits
//! lower indoors. The root takes the lean and the turns after the heading and the sprint's
//! lean, and the spine, the chest and the neck their turns on top of the posed clips
//! ([`turn_upper_body`]); down the sights the upper body stays the clips' own, square to
//! the view. It stands aside wherever the body is not the player's own to move (furniture,
//! an idle, a conversation's close-up, the Pip-Boy, a script's sequence), and while a
//! script moves the upper body by nodes, its own put above the spine or the neck or the
//! rig's own turned or moved by the script ([`script_moves_body`]). Going to the left with
//! no weapon drawn, where the original's own left clip is no mirror image of the right one
//! (the unarmed walk and run), the body plays the right one mirrored, the arms their own
//! (`mirror_legs`).

use fnv_extender::traits::*;
use crate::actors::{part_uses, ActorWorld};
use crate::idles::{IdleSlot, PlayerIdles};
use crate::sky::{Sun, ARMS_LAYER, BODY_LAYER, SHADOW_LAYER};
use crate::world::WorldRoot;
use crate::view_sway::{SwayInput, SwayPose, ViewSway};
use crate::weapon_lower::{LowerInput, WeaponLower};
use crate::third_motion::{ThirdMotion, ThirdMotionInput, ThirdMotionPose, ThirdMotionSettings};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers, VisibilitySystems};
use bevy::light::CascadeShadowConfigBuilder;
use bevy::math::Affine3A;
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use fnv_actor::first_person::{self, is_first_person_shape, shape_shows, ArmsSource, Show};
use fnv_actor::player_clips::{
    aim_clips, aim_variant, aim_weights, attack_clips, attack_stem, block_clips, blocks, direction_weights, equip_clips, holster_clips, idle_clips, jump_clips,
    limping_idle_clips, limping_move_clips, limping_turn_clips, move_clips, reload_clips, reload_open_clips, toddler_idle_clips, toddler_move_clips,
    toddler_turn_clips, turn_clips, Aim, ClipKeys, Dir, HandEvent, Stance, Transition, WeaponHands, WeaponPhase, UNARMED,
};
use fnv_actor::weapon::AnimType;
use fnv_actor::Appearance;
use fnv_sim::FormId;
use nvf_assets::actor::{attach_held_nodes, dismember_mesh, rigid_local, spawn_actor, ActorCtx, ActorParts, LiveBone, PartShape, PartUse, Partition, PreparedSkeleton, SplitMesh};
#[cfg(test)]
use nvf_assets::actor::PreparedPart;
use nvf_assets::anim_blend::{Animator, ExtraNode, Mode, DEFAULT_FADE};
use nvf_assets::material_anim::StoredLook;
use nvf_assets::anim_play::Clip;
use nvf_assets::model::ModelCtx;
use nvf_assets::nif_material::NifMaterial;
use nvf_play::combat::WeaponAnim;
use nvf_play::control::{BodyView, PlayerControl};
use nvf_play::phys::PhysState;
use nvf_play::player::{MoveIntent, Player, MAX_PITCH};
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use nvf_play::PlayWorld;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Layer roles ([`Animator`] tags).
const TAG_IDLE: u32 = 0;
const TAG_MOVE: u32 = 10; // + 0 along, + 1 sideways
const TAG_TURN: u32 = 20;
const TAG_JUMP: u32 = 30;
const TAG_LAND: u32 = 31;
const TAG_AIM: u32 = 40; // + 0 level, + 1 up, + 2 down
const TAG_GRIP: u32 = 45;
/// The weapon type's idle clip, its weapon-part tracks only ([`ClipKey::WeaponParts`]).
const TAG_WEAPON_PARTS: u32 = 46;
const TAG_HOLSTER: u32 = 50;
const TAG_EQUIP: u32 = 60;
const TAG_ATTACK: u32 = 70; // + 0 level, + 1 up, + 2 down
const TAG_RELOAD: u32 = 75;
const TAG_FURNITURE: u32 = 80;
/// How far a clip over another is lifted in priority, so it takes the bones it keys.
const OVER_LIFT: i32 = 1000;
/// The Pip-Boy coming up (`pipboy_arm.rs`).
const TAG_PIPBOY: u32 = 90;
/// The glance checked on the third-person body (`pipboy_check.rs`).
const TAG_CHECK: u32 = 91;
/// The crouch kept under an idle on the first-person rig while sneaking
/// ([`ClipKey::Crouch`], [`crouch_under_idle`]).
const TAG_CROUCH: u32 = 92;
/// The Pip-Boy clip fades in over its first 8 frames [observed: its `Blend: 8` key;
/// hypothesis: frames at 30 a second, as for idles] and out over its last 8 going down
/// [design].
const PIPBOY_BLEND: f32 = 8.0 / 30.0;

/// The field of view the first-person arms are drawn with while the Pip-Boy is up,
/// degrees, as the game's field-of-view setting counts them (across a 4:3 picture)
/// [documented: `Fallout_default.ini` `fPipboy1stPersonFOV=47.0`, and the owner's
/// `Fallout.ini` the same].
pub const PIPBOY_FOV: f32 = 47.0;

/// The field of view the first-person arms and weapon are drawn with otherwise, degrees
/// as [`PIPBOY_FOV`] [documented: `Fallout_default.ini` `fDefault1stPersonFOV=55`,
/// docs/design/layer3.md; hypothesis: that it is the view of the arms' own camera, so
/// they are drawn bigger than through the world's 75: our 9mm pistol was drawn smaller
/// than the game's, with less of its detail and a coarser mip (owner's `Weapon Quality`
/// screenshots, playtest list 5 item 18)].
pub const FIRST_PERSON_FOV: f32 = 55.0;

/// The field of view the arms are drawn with while the Pip-Boy glance is up, degrees as
/// [`PIPBOY_FOV`] [design: wider than [`FIRST_PERSON_FOV`], so the raised Pip-Boy sits
/// small in the lower left with the world over it; picked with
/// `nvf_play::pipboy::glance::GLANCE_HOLD`].
pub const GLANCE_FOV: f32 = 70.0;

/// How much of the first-person arm sway (`view_sway.rs`: the walking bob, the breathing at rest,
/// the lag behind a turn and a start) the arm shows while the live Pip-Boy (the glance) is up
/// [design, #5023: a very slight bob so the arm is not a still picture; the sway the arms already have, a third of it, so the screen stays readable and the
/// pointer, which is found on the posed model, keeps its rows].
pub const GLANCE_SWAY: f32 = 0.35;

/// How much smaller the live Pip-Boy's picture is drawn than the arms' view gives it, and where its
/// centre moves to (rig units across the view: x right, y up), so it sits small in the lower left
/// corner of the screen, about a quarter of it, the screen facing the viewer (the clip held near its `Hit` key, `GLANCE_HOLD`) and still readable [design,
/// #5023: small and low].
pub const GLANCE_SCALE: f32 = 0.46;
// [design: owner playtest 12-15] "the pipboy glance is too far left now ... move it right a bit and make the hand a fist to be less obtrusive"
pub const GLANCE_SHIFT: Vec2 = Vec2::new(-6.3, -1.9);

// [design: owner playtest 12-15] The 960x540 default screen centre (~216,345) at
// 11 units ahead (e2 log) gives C.xz = (216-480,270-345) * 11 * tan(vfov/2) / 270.
const GLANCE_CENTRE: Vec3 = Vec3::new(-6.2, 11.0, -1.75);

// Scale the posed arm about the fixed lower-left anchor A at (106,420) in 960x540.
// A + r*(k*arm + shift - A) gives shift + (r-1)*(shift - A) for the new shift.
// The anchor and shift share the same FOV correction. glance_turn scales depth
// about 11 by the same ratio to preserve the normal before the eye-facing turn.
fn glance_frame(size: f32, vfov: f32) -> (f32, Vec2) {
    use nvf_play::pipboy::glance::{first_person_frame, fov_share, tuned_vfov};
    let (scale, shift) = first_person_frame(GLANCE_SCALE, GLANCE_SHIFT, size, vfov);
    let ratio = scale / GLANCE_SCALE;
    let centre = Vec2::new(GLANCE_CENTRE.x, GLANCE_CENTRE.z);
    let units_per_pixel = GLANCE_CENTRE.y * (tuned_vfov() / 2.0).tan() / 270.0;
    let anchor = centre + Vec2::new(106.0 - 216.0, 345.0 - 420.0) * units_per_pixel;
    (scale, shift + (ratio - 1.0) * (shift - anchor * fov_share(vfov)))
}

fn glance_turn(face: nvf_play::pipboy::glance::GlanceFace, scale: f32, shift: Vec2, ease: f32) -> (Quat, Vec3, f32) {
    let turn = Quat::IDENTITY.slerp(Quat::from_rotation_z(face.yaw) * Quat::from_rotation_x(face.pitch), ease);
    let depth = 1.0 + (scale / GLANCE_SCALE - 1.0) * ease;
    let base = Vec3::new(shift.x, (1.0 - depth) * GLANCE_CENTRE.y, shift.y);
    // Keep the live turn about the measured screen middle, including sway.
    let c = Vec3::from(face.centre);
    (turn, turn * (base - c) + c, depth)
}

/// Whether the arms' sway runs this frame: the Weapon Inertia switch (alone: the Global Toggle
/// does not reach it [owner 2026-12-23, #9744]), first person, no idle holding the view, and not
/// under the full Pip-Boy, but under the live one, which keeps it ([`GLANCE_SWAY`]).
pub fn sway_runs(switch: bool, third_view: bool, idle_holds: bool, pipboy_up: bool, live: bool) -> bool {
    switch && !third_view && !idle_holds && (!pipboy_up || live)
}

/// The clock the arms' sway and the first-person head bob step on: the game's `dt`, but
/// under the full Pip-Boy the clip's own (`pipboy_dt`), which runs on while the picture
/// stands still (`--menu-pause`). Both are switched off there ([`sway_runs`]) and fade
/// out; on the game's clock, 0 with the picture frozen, their fade never ran and the
/// offsets the arms had when the Pip-Boy came up (a turn's lag, a walk's bob) stayed on
/// for the whole raise, so it ended somewhere else each time (#6141).
pub fn rig_dt(dt: f32, pipboy_dt: f32, full_pipboy: bool) -> f32 {
    if full_pipboy { pipboy_dt } else { dt }
}

/// How much of the Pip-Boy clip shows at `t` seconds into it: up over its first
/// [`PIPBOY_BLEND`], down over its last (smoothstep).
pub fn pipboy_ease(t: f32) -> f32 {
    let e = (t.min(nvf_play::pipboy::CLIP_SECONDS - t) / PIPBOY_BLEND).clamp(0.0, 1.0);
    e * e * (3.0 - 2.0 * e)
}

/// As [`pipboy_ease`] for the glance, whose clip is held before [`PIPBOY_BLEND`] is over:
/// up over its way to the hold, down over the clip's last as long.
pub fn glance_ease(t: f32) -> f32 {
    let over = nvf_play::pipboy::glance::GLANCE_HOLD;
    let e = (t.min(nvf_play::pipboy::CLIP_SECONDS - t) / over).clamp(0.0, 1.0);
    e * e * (3.0 - 2.0 * e)
}

/// The turn of the view about the eye, game space: heading about the up axis, then pitch about the right
/// axis, as the camera is turned (`space::look_rotation`). Not the shortest arc from the heading's
/// direction to the view's, which carries a roll about the view line once the view is both turned and
/// pitched: the glance's shift and turn, made in this frame, were rolled off the camera's.
pub fn look_frame(forward: Vec3) -> Quat {
    let forward = forward.normalize_or(Vec3::Y);
    Quat::from_rotation_z(-forward.x.atan2(forward.y)) * Quat::from_rotation_x(forward.z.clamp(-1.0, 1.0).asin())
}

/// Where the Pip-Boy clip is shown at `t` seconds into it with movement inertia: eased into
/// its hold at the `Hit` key and out of it, so the arm settles there and sets off from rest
/// (a cubic with the clip's own speed at the far ends, none at the hold); without, the clip
/// stopped dead at the hold with the arm still moving about 28 units/s, and set off at that
/// speed [design: the owner's tenth playtest, 2026-11-14: "PipBoy jitters a lot also"; the
/// motion trace]. The time spent is the clip's own.
pub fn pipboy_clip_time(t: f32) -> f32 {
    use nvf_play::pipboy::{CLIP_SECONDS, HOLD_SECONDS};
    let out = |x: f32| x + x * x - x * x * x;
    if t <= HOLD_SECONDS {
        HOLD_SECONDS * out((t / HOLD_SECONDS).clamp(0.0, 1.0))
    } else {
        let down = CLIP_SECONDS - HOLD_SECONDS;
        HOLD_SECONDS + down * (1.0 - out((1.0 - (t - HOLD_SECONDS) / down).clamp(0.0, 1.0)))
    }
}

/// Where the Pip-Boy's own clock `t` (the original clip's seconds: up until
/// `HOLD_SECONDS`, held there, down until `CLIP_SECONDS`) falls in the clip the load order
/// actually supplies: up maps onto the clip's start..`Hit`, down onto `Hit`..its end.
/// Identity for the original clip. Nuclear Sunset's Optimization Patch ships a 0.067 s
/// `pipboy.kf` (`Hit` at 0.033); held at 0.333 s it sat past its end, in the pose with the
/// arm put away, so the Pip-Boy was drawn below the view [observed 2026-11-21 in FadedLight's
/// Nuclear Sunset fork, #4492].
pub fn pipboy_clip_at(clip: &Clip, t: f32) -> f32 {
    let hit = clip.text_keys.iter().find(|(_, k)| k.trim().eq_ignore_ascii_case("hit")).map(|(at, _)| *at);
    pipboy_time_in(clip.start, clip.stop, hit, t)
}

/// Authored raise/lower durations of `clip` (`pipboy.kf` / `pipboyfemale.kf`), matching
/// [`pipboy_clip_at`]'s `start..Hit` / `Hit..stop` split and accounting for `clip.frequency`
/// [design, #6756].
pub fn pipboy_clip_timing(clip: &Clip) -> nvf_play::pipboy::PipBoyTiming {
    let hit = clip.text_keys.iter().find(|(_, k)| k.trim().eq_ignore_ascii_case("hit")).map(|(at, _)| *at);
    let mut timing = nvf_play::pipboy::PipBoyTiming::from_clip(clip.start, clip.stop, hit);
    if clip.frequency.is_finite() && clip.frequency > 0.0 && (clip.frequency - 1.0).abs() > f32::EPSILON {
        timing.raise_seconds = (timing.raise_seconds / clip.frequency).max(nvf_play::pipboy::MIN_PHASE_SECONDS);
        timing.lower_seconds = (timing.lower_seconds / clip.frequency).max(nvf_play::pipboy::MIN_PHASE_SECONDS);
    }
    timing
}

/// [`pipboy_clip_at`] for a clip from `start` to `stop` with its `Hit` key at `hit`.
fn pipboy_time_in(start: f32, stop: f32, hit: Option<f32>, t: f32) -> f32 {
    use nvf_play::pipboy::{CLIP_SECONDS, HOLD_SECONDS};
    let stop = stop.max(start);
    let hit = hit.filter(|h| (start..=stop).contains(h)).unwrap_or(start + (stop - start) * HOLD_SECONDS / CLIP_SECONDS);
    if t <= HOLD_SECONDS {
        start + (hit - start) * (t / HOLD_SECONDS).clamp(0.0, 1.0)
    } else {
        hit + (stop - hit) * ((t - HOLD_SECONDS) / (CLIP_SECONDS - HOLD_SECONDS)).clamp(0.0, 1.0)
    }
}

/// How much bigger the arms are drawn so that they look as through a view of `arms_fov`
/// (the game's degrees across 4:3) inside the view's own vertical field of view
/// `view_vfov` (radians): the ratio of the two views' half-widths.
pub fn arms_magnification(view_vfov: f32, arms_fov: f32) -> f32 {
    let arms_vfov_half = ((arms_fov.to_radians() / 2.0).tan() * 3.0 / 4.0).atan();
    (view_vfov / 2.0).tan() / arms_vfov_half.tan()
}
/// Idles (`idles.rs`): one role per idle started, so an idle keeps its layer while the
/// next one fades in over it.
const TAG_SPECIAL: u32 = 1000;

/// Biped slots of headgear hidden in first person when the third-person body has to stand
/// in for the first-person rig ([`first_person::HEAD_SLOTS`]).
const HEAD_SLOTS: u32 = first_person::HEAD_SLOTS;

/// Time in the air before the jump loop plays, and the shortest fall that plays a
/// landing, seconds [engineering choice: steps and slopes leave the ground briefly].
const AIRBORNE_LOOP: f32 = 0.15;
const AIRBORNE_LAND: f32 = 0.35;
/// How long after its touchdown a crouched jump is still measured, seconds: the landing
/// clip's time and more (`Motion::crouched_jump`).
const CROUCHED_JUMP_AFTER: f32 = 1.0;
/// The jump loop (falling) starts only with the ground farther below the feet than this,
/// or out of the controller's reach, game units: running down a slope or sliding over
/// rocks leaves the ground for a few steps without a fall [engineering choice: the
/// controller's step height, the drop it walks down without leaving the ground; the
/// original's rule is not documented (physics.md §6.4.2)].
const FALL_GAP: f32 = 24.0;
/// A landing counts (its log line, its clip, the view's dip) only after the body fell
/// faster than this in the flight, units/s: on a car wreck's roof a player was logged
/// "landed at 0 units/s" after time off the ground with no fall at all (player report
/// R-BRQX496D, #3611), and the landing clip and dip that followed bobbed the view
/// [engineering choice: real landings in that report were 144 to 442 units/s].
const LAND_MIN_FALL: f32 = 30.0;
/// Turning on the spot faster than this (radians per second) plays a turn clip
/// [engineering choice].
const TURN_RATE: f32 = 1.0;
/// Without a first-person rig: share of the view's pitch the neck takes when nothing else
/// bends the body, so the eye clears the chest looking down [engineering choice].
const NECK_PITCH: f32 = 0.6;
/// Blend-in of an attack clip, seconds [engineering choice: a shot should show at once].
const ATTACK_FADE: f32 = 0.03;
/// The body in first person: how far behind the camera its eyes stand, in the skeleton's
/// units, so the open neck stays out of the picture looking down [engineering choice].
const OWN_BODY_BACK: f32 = 4.0;
/// How much further back it stands with the view straight down, and the pitch (radians
/// below level) from which that sets in: 4 units keep the neck out of a view up to about
/// 70 degrees down, but straight down the camera stood over the open neck and saw into
/// the body through it [observed: owner report 2026-12-02, #5328, Raider Blastmaster
/// Armor; the same in a frame at 89 degrees down in Goodsprings]. A person looking down
/// their front sees chest and feet, the neck behind the view [engineering choice].
const OWN_BODY_BACK_DOWN: f32 = 12.0;
const OWN_BODY_BACK_DOWN_FROM: f32 = 0.96;

/// How far behind the camera the body's eyes stand in first person at view pitch `pitch`
/// (radians, negative looks down), in the skeleton's units: [`OWN_BODY_BACK`], eased up
/// by [`OWN_BODY_BACK_DOWN`] between [`OWN_BODY_BACK_DOWN_FROM`] and straight down.
fn own_body_back(pitch: f32) -> f32 {
    let t = ((-pitch - OWN_BODY_BACK_DOWN_FROM) / (std::f32::consts::FRAC_PI_2 - OWN_BODY_BACK_DOWN_FROM)).clamp(0.0, 1.0);
    OWN_BODY_BACK + OWN_BODY_BACK_DOWN * t * t * (3.0 - 2.0 * t)
}

/// The body's open neck in first person, as the view straight down sees it: the top of the
/// hole is about this far below the camera and this far ahead of the body's eyes (behind
/// them, negative), in the skeleton's units [observed: frames at 89 degrees down with a
/// 100 degree field of view in Goodsprings, the body stood 13, 16 and 19 units back: the
/// hole's top edge moved down the picture as it does for a point 25 to 31 units down and
/// 2 to 9 behind the eyes, in T-45d Power Armor, Leather Armor and the female Raider
/// Blastmaster Armor, #5328; these are the deep, far-forward end of that].
const NECK_HOLE_DOWN: f32 = 27.0;
const NECK_HOLE_AHEAD: f32 = -2.0;
/// How far past the view's lower edge the hole is kept, radians [engineering choice].
const NECK_MARGIN: f32 = 2.0 * std::f32::consts::PI / 180.0;

/// How far behind the camera the body's eyes must stand, in the skeleton's units, so its
/// open neck stays out of the bottom of a view of vertical field `vfov` at pitch `pitch`
/// (radians, negative looks down): the view's lower edge reaches `vfov / 2 - down` past
/// straight down toward the back, and a point [`NECK_HOLE_DOWN`] below the camera is out
/// of the view when it is further behind than that edge. [`own_body_back`]'s 16 units clear
/// the default 75 degree setting's view; a wider one showed the hole (the rim and the
/// ground through it) at the bottom of the picture, male and female, in most armours
/// [observed: #5328, the frames above]. Zero while the edge does not reach behind.
fn own_neck_clear(pitch: f32, vfov: f32) -> f32 {
    let past = vfov / 2.0 - (std::f32::consts::FRAC_PI_2 + pitch.min(0.0)) + NECK_MARGIN;
    if past <= 0.0 {
        return 0.0;
    }
    NECK_HOLE_DOWN * past.min(1.4).tan() + NECK_HOLE_AHEAD
}

#[cfg(test)]
mod own_neck_clear_tests {
    use super::*;

    #[test]
    fn only_a_wide_view_near_straight_down_needs_the_body_further_back() {
        let d = |deg: f32| deg.to_radians();
        // fov 75 at 4:3 and 100: vertical 59.8 and 83.6 degrees.
        let (narrow, wide) = (d(59.8), d(83.6));
        assert_eq!(own_neck_clear(0.0, wide), 0.0);
        assert_eq!(own_neck_clear(-d(45.0), wide), 0.0);
        // The default view straight down: #5354's curve already clears it.
        assert!(own_neck_clear(-d(89.0), narrow) < own_body_back(-d(89.0)));
        // The wide one needs more, and more the further down it looks.
        let (w80, w89) = (own_neck_clear(-d(80.0), wide), own_neck_clear(-d(89.0), wide));
        assert!(own_body_back(-d(89.0)) < w89 && w80 < w89, "{w80} {w89}");
        assert!((w89 - (NECK_HOLE_DOWN * d(41.8 - 1.0 + 2.0).tan() + NECK_HOLE_AHEAD)).abs() < 0.05, "{w89}");
    }
}

#[cfg(test)]
mod own_body_back_tests {
    use super::*;

    #[test]
    fn the_body_stands_further_back_only_near_straight_down() {
        assert_eq!(own_body_back(0.4), OWN_BODY_BACK);
        assert_eq!(own_body_back(0.0), OWN_BODY_BACK);
        assert_eq!(own_body_back(-50f32.to_radians()), OWN_BODY_BACK);
        let (a, b) = (own_body_back(-70f32.to_radians()), own_body_back(-80f32.to_radians()));
        assert!(OWN_BODY_BACK < a && a < b && b < OWN_BODY_BACK + OWN_BODY_BACK_DOWN);
        assert!((own_body_back(-std::f32::consts::FRAC_PI_2) - (OWN_BODY_BACK + OWN_BODY_BACK_DOWN)).abs() < 1e-4);
    }
}

/// Align the visible body with the camera in the ground plane.
fn upright_body_offset(root: Transform, eye: Vec3, body_eye: Vec3, pitch: f32, vfov: Option<f32>) -> Vec3 {
    let curve = own_body_back(pitch);
    let clear = vfov.map_or(0.0, |v| own_neck_clear(pitch, v));
    let back = root.rotation * Vec3::new(0.0, curve.max(clear) * root.scale.x, 0.0);
    Vec3::new(eye.x - body_eye.x - back.x, eye.y - body_eye.y - back.y, 0.0)
}
/// The body in first person on furniture: how far the view turns to either side of the
/// way the body faces, radians [owner decision 2026-10-10: "limited to a real person's
/// head movement"; engineering choice: 80 degrees, about what a neck turns].
const NECK_TURN: f32 = 80.0 * std::f32::consts::PI / 180.0;
/// The same with the player's Turn Further While Seated tweak: 115 degrees [design: docs/design/tweaks.md].
const NECK_TURN_WIDE: f32 = 115.0 * std::f32::consts::PI / 180.0;
/// How fast a view turned further than that when the body sits down comes round to it,
/// radians per second [engineering choice].
const NECK_RETURN_RATE: f32 = 4.0;
/// And how far down it tilts, radians [engineering choice: 75 degrees, head and eyes;
/// steeper, the view is down the body's own collar].
const NECK_DOWN: f32 = 75.0 * std::f32::consts::PI / 180.0;
/// Lying on a bed: how far the third-person camera's pivot is lifted above the head, in
/// game units, so the camera's way round the body is clear of the mattress and the bed's
/// frame [engineering choice].
const LYING_PIVOT_UP: f32 = 40.0;
/// Lying on a bed: how far below level the first-person view looks at most, radians
/// [engineering choice: 10 degrees; the head is on the pillow, and lower is the inside of
/// the mattress].
const LYING_DOWN: f32 = 10.0 * std::f32::consts::PI / 180.0;
/// Getting on or off a bed in first person: a hit nearer the pelvis than this, game units,
/// is a shape the pelvis is inside (the mattress: a solid ray starts its hit there) and
/// says nothing of what lies between it and the eye [engineering choice, #6956].
const BED_EYE_INSIDE: f32 = 1.0;
/// An attack clip with a `Loop` key goes round its repeated part while the shots come no
/// further apart than this, seconds [engineering choice: the clips that have the key are
/// the `attackspin` ones, of weapons that fire many times a second; animation.md §9.8].
const LOOP_HOLD: f32 = 0.25;
/// A step across the ground farther than this in one frame (game units) is the game putting
/// the player somewhere, not motion, as for the ground velocity's springs
/// (`nvf_play::inertia::MovementInertia::check_placed`; [`drive_body`]) [design].
const PLACED_STEP: f32 = 500.0;
/// Third-person body motion: the ground speed (units/s) from which the player counts as
/// moving, as for the first-person step count [design].
const THIRD_MOVING: f32 = 20.0;
/// Down the sights in third person the upper body comes square to the view over this
/// (seconds, a time constant) and goes back as long ([`turn_upper_body`]) [design: the
/// turn sway's aim share's, `third_motion.rs`].
const SQUARE_SECONDS: f32 = 0.2;
/// The third-person body motion's debug line comes at most this often, seconds.
const THIRD_LOG_SECONDS: f32 = 0.5;

/// The share of the sun's light the arms rig's shade light carries. The materials need
/// some to work the sun's part of the light out (`nif_material.wesl`), and the world gets
/// that much more sun with it [engineering choice: a thousandth, a quarter of one step of
/// an 8-bit picture at full brightness].
const ARMS_SHADE_SHARE: f32 = 1.0 / 1024.0;

/// How far from the camera the [`ArmsShade`] light's cascade reaches (game units): the
/// arms rig and its weapon lie within about 100 units of the eye [engineering choice].
const ARMS_SHADE_REACH: f32 = 256.0;

/// The light the arms rig's sun shadows are read from (module docs, "The shadow"): a
/// child of the sun, so it points the same way, with the sun's colour and
/// [`ARMS_SHADE_SHARE`] of its strength. It casts from the world's layer and the arms',
/// and not from the sun's shadow-only layer. Its one shadow cascade reaches only
/// [`ARMS_SHADE_REACH`] from the camera, around the arms: a cascade takes every caster
/// between it and the sun, so what shades the arms still does, while the pass draws only
/// those (before 2026-10-12 it was the sun's first cascade, about 190 casters at
/// Goodsprings against about 30 then; the arms' shadows are finer for it). Of those it
/// draws only the ones by the eye toward the sun ([`near_shade_casters`]). It turns with the
/// sun, so its cascade is snapped to a grid anchored near the camera as the sun's are
/// (shadow_anchor.rs).
#[derive(Component)]
pub(crate) struct ArmsShade;

/// How far toward the sun from the eye the [`ArmsShade`] light's casters are looked for,
/// and how far from that line they may lie (game units): the arms rig and its weapon reach
/// about 60 units from the eye, and past the plane through the eye and 24 units more the
/// sun's own map takes over (`nif_material.wesl` `shadow_past_body`) [engineering
/// choice].
const ARMS_SHADE_LINE: f32 = 96.0;
const ARMS_SHADE_NEAR: f32 = 64.0;

/// Keep in the [`ArmsShade`] light's cascades only the casters whose bounds come within
/// [`ARMS_SHADE_NEAR`] of the line from the view's camera [`ARMS_SHADE_LINE`] toward the
/// sun (PostUpdate, after Bevy's light visibility). Bevy keeps every caster between a
/// cascade and the light, so at a low sun the column toward the sun took in hills,
/// buildings and distant land far off, each drawn into a map as large as the sun's: up to
/// 3.6 ms a frame at Novac at 07:00 for 36-38 casters [observed 2026-11-02, #1374]. The
/// land is left out too: a cell's land box spans its hills, so it holds the eye wherever
/// the player stands, and the land filling the whole map still cost about 0.9 ms there
/// [observed 2026-11-02, 5 casters left]; a slope rising toward the sun shades the arms
/// from past the body, through the sun's map. Grass (`grass::GrassChunk`, a caster only
/// under Physical lighting) is left out the same way: a chunk's box spans its patch of
/// ground, so it holds the eye like the land, and grass casts for the sun and the moon
/// only [design, #6075]. What
/// shades the arms from further off is read from the sun's own map beyond the unseen body
/// instead, so this light is left with what the body's clearance hides there: the arms on
/// themselves, a roof or a door frame right at the head. What it still costs is the pass
/// itself, whatever it draws: about 0.75 ms at Novac at 07:00 with 4096² maps for one
/// caster as for three, against 0.25 ms for none [observed 2026-11-02, #1374].
#[allow(clippy::type_complexity)]
pub(crate) fn near_shade_casters(
    mut shade: Query<(&mut bevy::camera::visibility::CascadesVisibleEntities, &GlobalTransform), With<ArmsShade>>,
    views: Query<&GlobalTransform, With<Camera>>,
    casters: Query<(&bevy::camera::primitives::Aabb, &GlobalTransform, Has<crate::terrain::LandMesh>, Has<crate::grass::GrassChunk>)>,
) {
    for (mut visible, light) in &mut shade {
        // A directional light shines along its forward axis.
        let to_sun = light.back().as_vec3();
        for (view, cascades) in visible.entities.iter_mut() {
            let Ok(eye) = views.get(*view) else { continue };
            let eye = eye.translation();
            for cascade in cascades.iter_mut() {
                cascade.entities.retain(|e| match casters.get(*e) {
                    Ok((aabb, at, land, grass)) => !land && !grass && near_line(aabb, at, eye, to_sun),
                    Err(_) => true,
                });
            }
        }
    }
}

/// Whether the bounds `aabb` at `at` come within [`ARMS_SHADE_NEAR`] of the line from
/// `eye` [`ARMS_SHADE_LINE`] along `to_sun`: the nearest point of the box, as placed, to
/// points every 16 units along the line.
fn near_line(aabb: &bevy::camera::primitives::Aabb, at: &GlobalTransform, eye: Vec3, to_sun: Vec3) -> bool {
    let place = at.affine();
    let back = place.inverse();
    let (min, max) = (Vec3::from(aabb.min()), Vec3::from(aabb.max()));
    let steps = (ARMS_SHADE_LINE / 16.0) as usize;
    (0..=steps).any(|i| {
        let p = eye + to_sun * (i as f32 * 16.0);
        let nearest = back.transform_point3(p).clamp(min, max);
        place.transform_point3(nearest).distance(p) <= ARMS_SHADE_NEAR
    })
}

/// A copy of material `m` whose sun shadows are the [`ArmsShade`] light's and whose depth
/// is squeezed in front of the world, so no wall, door or actor the camera stands against
/// hides the arms or the weapon (`NifSurface::first_person`; `m` itself is shared with
/// other actors and weapons).
/// Marks entities attached to the player's third-person rig (`AttachModel` / `ANIO`) so
/// [`sync_third_layers`] keeps them on `SHADOW_LAYER` while the camera is in first person
/// and on `BODY_LAYER` in third person [design].
#[derive(Component)]
pub(crate) struct PlayerThirdLayer;

pub(crate) fn arms_material(materials: &mut Assets<NifMaterial>, m: &Handle<NifMaterial>) -> Handle<NifMaterial> {
    let Some(mut copy) = materials.get(m).cloned() else { return m.clone() };
    copy.extension.shade_light = true;
    copy.extension.first_person = true;
    materials.add(copy)
}

/// Depth bias for the first-person arms shade cascade (`ARMS_SHADE_REACH = 256` u,
/// `texel_size ≈ 0.11–0.22` u): ~4 mm (~1.3–2.5 texels) so close-up fingers, iron sights,
/// and weapon rails do not detach as they would under world-scale `SUN_DEPTH_BIAS` (#6216)
/// [design].
pub const ARMS_SHADE_DEPTH_BIAS: f32 = 0.28;

/// Test aid `NVF_PLAY_TEST_NO_ARMS_SHADE=1`: no [`ArmsShade`] light, for measuring what it
/// costs (#1374; docs/design/frame-rate-audit.md §1).
fn no_arms_shade() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("NVF_PLAY_TEST_NO_ARMS_SHADE").is_ok_and(|v| v == "1"))
}

/// Keep the [`ArmsShade`] light: there while the arms rig is drawn and the sun casts
/// shadows, so that nothing pays for it otherwise.
///
/// The light is despawned when not wanted, never hidden. A hidden directional light
/// keeps its shadow views in Bevy 0.19.1's render world, and when it is shown again
/// Bevy gives it a new set without despawning the old (`add_light_view_entities`
/// replaces the light's `DirectionalLightViewEntities`, which runs no removal hook).
/// The old views keep their place among the views, so the light's shadow phase was
/// batched once per set every frame, and the doubled batch sets upset the shadow
/// passes' shared indirect draw buffers: the sun's cascades lost or gained whole
/// batch sets from frame to frame, hillsides flickering between lit and shadowed in
/// first person, more often the more times the arms had been hidden and shown
/// [observed 2026-10-26: owner's captures; gone with GPU culling off or without this
/// light; a probe in the batching saw this light's 12 batch sets prepared as 24].
#[allow(clippy::type_complexity)]
fn shade_light(
    mut commands: Commands,
    state: Res<PlayerBody>,
    performance: Res<crate::shadow_rate::PerformanceShadows>,
    sun: Query<(Entity, &DirectionalLight), (With<Sun>, Without<ArmsShade>)>,
    mut shade: Query<(Entity, &mut DirectionalLight), With<ArmsShade>>,
) {
    // A sun casting no shadows has no shade light either.
    let Ok((sun, sun_light)) = sun.single() else { return };
    let arms_drawn = state.body.as_ref().and_then(|b| b.first.as_ref()).is_some_and(|f| f.shown == Some(true));
    // Nor with Sun shadows on Performance (shadow_rate.rs): one shadow view less.
    let on = arms_drawn && sun_light.shadow_maps_enabled && !no_arms_shade() && !performance.0;
    let illuminance = sun_light.illuminance * ARMS_SHADE_SHARE;
    if let Ok((e, mut light)) = shade.single_mut() {
        if !on {
            debug!("arms shade light off");
            commands.entity(e).despawn();
        } else if light.color != sun_light.color || light.illuminance != illuminance {
            light.color = sun_light.color;
            light.illuminance = illuminance;
        }
    } else if on {
        let cascades = CascadeShadowConfigBuilder {
            num_cascades: 1,
            minimum_distance: 5.0,
            first_cascade_far_bound: ARMS_SHADE_REACH,
            maximum_distance: ARMS_SHADE_REACH,
            overlap_proportion: 0.0,
        }
        .build();
        debug!("arms shade light on");
        commands.spawn((
            Name::new("Arms shade light"),
            ArmsShade,
            DirectionalLight {
                color: sun_light.color,
                illuminance,
                shadow_maps_enabled: true,
                shadow_depth_bias: ARMS_SHADE_DEPTH_BIAS,
                ..default()
            },
            cascades,
            RenderLayers::from_layers(&[0, ARMS_LAYER, BODY_LAYER]),
            // On the current seamless doors place's slot (place_layers.rs).
            crate::place_layers::SlotAware,
            Transform::IDENTITY,
            ChildOf(sun),
        ));
    }
}

/// A clip choice, for the clip caches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ClipKey {
    /// Posture; limping (a leg crippled, standing); toddler (`SetPCToddler`).
    Idle(Stance, bool, bool),
    /// Posture, female, running, direction, the weapon drawn; limping; toddler.
    Move(Stance, bool, bool, Dir, Option<&'static str>, bool, bool),
    /// The clip of `Move` with the way mirrored left for right, played mirrored but for the
    /// arms: its hips, legs, spine, neck, head and root's travel go to the other side, its
    /// arms stay its own (`mirror_legs`; the third-person body motion's way to the left).
    /// Only with no weapon drawn, for a set whose own clips to the left and the right are no
    /// mirror images of each other (`mirror_legs::NOT_MIRRORED`); else `None`, and the set's
    /// own clips play.
    MoveMirrored(Stance, bool, bool, Dir, Option<&'static str>, bool, bool),
    Aim(Stance, &'static str, Aim, bool),
    Block(Stance, &'static str),
    Holster(Stance, &'static str),
    Equip(Stance, &'static str, bool),
    Jump(Stance, Option<&'static str>, Option<Dir>, bool),
    /// Posture, the weapon drawn, to the left; limping; toddler.
    Turn(Stance, Option<&'static str>, bool, bool, bool),
    /// Weapon prefix, attack clip stem (`attackright`), down the sights.
    Attack(Stance, &'static str, &'static str, bool),
    /// Weapon prefix, WEAP reload animation (`ReloadL`).
    Reload(Stance, &'static str, &'static str),
    /// The opening clip of a round-by-round reload (`ReloadX` → `1hpreloadxstart.kf`).
    ReloadOpen(Stance, &'static str, &'static str),
    /// The Pip-Boy coming up (first person); a woman's.
    PipBoy(bool),
    /// The glance checked (third person, upper body only, `pipboy_check.rs`).
    PipBoyCheck,
    /// Weapon prefix and hand grip number: the grip clip (`1lmhandgrip1.kf`,
    /// `2hahandgrip1_plasmarifle.kf`).
    Grip(&'static str, u8),
    /// The weapon type's idle (`1hmidle.kf`, `sneak1hmidle.kf`) with only its tracks on
    /// weapon parts (`##…` nodes): the Ripper's running chain (#5805).
    WeaponParts(Stance, &'static str),
    /// The sneaking idle (`sneakmtidle.kf`) with only its `Bip01 NonAccum` track, lifted
    /// over every other clip: the crouch kept under an idle on the first-person rig
    /// ([`crouch_under_idle`], #8917).
    Crouch,
}

impl ClipKey {
    /// A crippled leg's choice (standing).
    fn limping(self) -> bool {
        matches!(self, ClipKey::Idle(Stance::Stand, true, false) | ClipKey::Move(Stance::Stand, .., true, false) | ClipKey::Turn(Stance::Stand, .., true, false))
    }

    fn candidates(self) -> Vec<String> {
        match self {
            ClipKey::Idle(Stance::Stand, _, true) => toddler_idle_clips(Stance::Stand),
            ClipKey::Idle(Stance::Stand, true, false) => limping_idle_clips(),
            ClipKey::Idle(s, _, _) => idle_clips(s),
            ClipKey::Move(Stance::Stand, female, fast, d, w, _, true) => toddler_move_clips(Stance::Stand, female, fast, d, w),
            ClipKey::Move(Stance::Stand, female, fast, d, w, true, false) => limping_move_clips(female, fast, d, w),
            ClipKey::Move(s, female, fast, d, w, _, _) => move_clips(s, female, fast, d, w),
            ClipKey::MoveMirrored(s, female, fast, d, w, limping, toddler) => ClipKey::Move(s, female, fast, other_side(d), w, limping, toddler).candidates(),
            ClipKey::Aim(s, p, a, sights) => aim_clips(s, p, a, sights),
            ClipKey::Block(s, p) => block_clips(s, p),
            ClipKey::Holster(s, p) => holster_clips(s, p),
            ClipKey::Equip(s, p, e) => equip_clips(s, p, e),
            ClipKey::Jump(s, w, d, land) => jump_clips(s, w, d, land),
            ClipKey::Turn(Stance::Stand, w, left, _, true) => toddler_turn_clips(Stance::Stand, w, left),
            ClipKey::Turn(Stance::Stand, w, left, true, false) => limping_turn_clips(w, left),
            ClipKey::Turn(s, w, left, _, _) => turn_clips(s, w, left),
            ClipKey::Attack(s, p, a, sights) => attack_clips(s, p, a, sights),
            ClipKey::Reload(s, p, r) => reload_clips(s, p, r),
            ClipKey::ReloadOpen(s, p, r) => reload_open_clips(s, p, r),
            // [observed: `_1stperson\locomotion\female\pipboyfemale.kf` beside the
            // male one]
            ClipKey::Grip(p, n) => vec![format!("{p}handgrip{n}.kf")],
            ClipKey::WeaponParts(s, p) => {
                let own = (s == Stance::Sneak).then(|| format!("sneak{p}idle.kf"));
                own.into_iter().chain([format!("{p}idle.kf")]).collect()
            }
            ClipKey::PipBoyCheck => vec![crate::pipboy_check::GLANCE_CLIP.to_string()],
            ClipKey::Crouch => idle_clips(Stance::Sneak),
            ClipKey::PipBoy(female) => {
                let own = if female { vec!["locomotion\\female\\pipboyfemale.kf".to_string()] } else { Vec::new() };
                own.into_iter().chain(["locomotion\\male\\pipboy.kf".to_string()]).collect()
            }
        }
    }
}

/// The way mirrored left for right: left for right and back, ahead and back as they are.
fn other_side(d: Dir) -> Dir {
    match d {
        Dir::Left => Dir::Right,
        Dir::Right => Dir::Left,
        d => d,
    }
}

/// `clip` with only its transform tracks on weapon parts (nodes named `##…`), nothing
/// else; `None` when it has none.
fn weapon_parts_clip(clip: &Clip) -> Option<Clip> {
    tracks_only(clip, |n| n.starts_with("##"))
}

/// The node the first-person sneaking clips lower by 40 units: the crouch
/// (docs/spec-notes/animation.md §9.5).
const CROUCH_NODE: &str = "Bip01 NonAccum";

/// The sneaking idle's crouch alone ([`ClipKey::Crouch`]): its `Bip01 NonAccum` track,
/// lifted by [`OVER_LIFT`] so that it takes that node from an idle that keys it too.
/// `None` when the clip does not key the node.
fn crouch_clip(clip: &Clip) -> Option<Clip> {
    let mut c = tracks_only(clip, |n| n.eq_ignore_ascii_case(CROUCH_NODE))?;
    for p in &mut c.priorities {
        *p += OVER_LIFT;
    }
    Some(c)
}

/// `clip` with only the transform tracks whose node `keep` names, and none of its other
/// keys; `None` when it keeps none.
fn tracks_only(clip: &Clip, keep: impl Fn(&str) -> bool) -> Option<Clip> {
    let mut c = clip.clone();
    let keep: Vec<bool> = c.tracks.iter().map(|(n, _)| keep(n)).collect();
    if !keep.contains(&true) {
        return None;
    }
    let mut k = keep.iter();
    c.tracks.retain(|_| *k.next().unwrap_or(&false));
    let mut k = keep.iter();
    c.priorities.retain(|_| *k.next().unwrap_or(&false));
    c.accum_root = None;
    c.text_keys.clear();
    c.visibility.clear();
    c.emitters.clear();
    c.materials.clear();
    c.free.clear();
    c.free_visibility.clear();
    c.lights.clear();
    Some(c)
}

/// A loaded clip with what the body reads from it.
struct ClipInfo {
    path: String,
    clip: Arc<Clip>,
    keys: ClipKeys,
    /// Ground speed of its accumulation root (movement clips).
    speed: Option<f32>,
    /// Its track on the `Weapon` node.
    weapon_track: Option<usize>,
    /// How its motion goes along its time ([`ClipMotion`]), worked out when first asked.
    motion: std::sync::OnceLock<ClipMotion>,
}

/// How a clip's motion is spread over its time, for playing it by how far its motion has
/// got instead of by its clock: a draw whose arm comes up in its first fifth (the fists')
/// then follows the settling curve as a whole and not only its slow tail [design: the
/// owner's eleventh playtest, 2026-11-15: "some equip animations are not affected - check
/// that every animation for guns/melee weapons is affected, they can use the same curve";
/// the trace `movement-inertia-trace-weapons`: the fists came up at 980 units/s in 0.1 s].
#[derive(Debug, Clone, PartialEq)]
struct ClipMotion {
    /// The share of the motion done (0–1, rising) at each of [`MOTION_STEPS`] + 1 even
    /// steps of the clip's time; the steps that jump are left out of it.
    done: Vec<f32>,
    /// Where the clip's own pose jumps (shares of its time): a step its keys take at once
    /// (the straight razor's put-away swings the arm 34 units in one key at 97 %), eased
    /// across when played (`Animator::smooth_jump`).
    jumps: Vec<f32>,
}

/// Steps a clip's motion is measured in.
const MOTION_STEPS: usize = 120;
/// A turn of a bone counts as this many units of motion per radian (about an arm's reach
/// from the shoulder to the hand), a move as itself.
const MOTION_REACH: f32 = 25.0;
/// A turn of a hand counts as this many units of motion per radian: about how far the held
/// weapon's muzzle or blade swings with it [hypothesis].
const MOTION_HAND_REACH: f32 = 12.0;
/// A step (or two in a row) moving this many times as much as any of the steps two to
/// four away, and at least the share after it of the clip's motion, is a jump of its pose:
/// a key the clip takes at once, not a quick swing (which builds up over several steps).
const MOTION_JUMP_RATIO: f32 = 6.0;
const MOTION_JUMP_SHARE: f32 = 0.03;

impl ClipMotion {
    /// The motion of `clip` on skeleton `skel`: how far the hands go, as seen from the eye
    /// ([`Self::hand_steps`]), or, on a skeleton without hands, its bones' own motion
    /// ([`Self::bone_steps`]).
    fn of(clip: &Clip, skel: &PreparedSkeleton) -> ClipMotion {
        let step = Self::hand_steps(clip, skel).unwrap_or_else(|| Self::bone_steps(clip));
        Self::from_steps(step)
    }

    /// The motion of each step of `clip`'s time: both hands' moves and turns (a turn by
    /// [`MOTION_HAND_REACH`] units a radian) in the space of the first-person camera node
    /// (`Camera1st`; the skeleton's root without one), the clip's tracks posed through the
    /// skeleton's hierarchy with its bind pose where the clip has no track. `None` without
    /// a hand bone. What is seen moves, not what the bones do on their own: summed by bone,
    /// a turn of the upper arm (that swings the hand over a long arm) counted as little as
    /// one of the wrist, so the razor's draw raced through its swing (two pushes of 390 and
    /// 360 units/s where the original makes one) and the frag mine's ended with a flick (the
    /// traces `movement-inertia-trace-weapons` and `-rest` against their `-original`s,
    /// 2026-11-16).
    fn hand_steps(clip: &Clip, skel: &PreparedSkeleton) -> Option<Vec<f32>> {
        let find = |name: &str| {
            skel.by_name.get(name).copied().or_else(|| skel.names.iter().position(|n| n.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))))
        };
        let hands: Vec<usize> = ["Bip01 R Hand", "Bip01 L Hand"].into_iter().filter_map(find).collect();
        if hands.is_empty() {
            return None;
        }
        let camera = find("Camera1st");
        let mut track = vec![None; skel.parents.len()];
        for (name, k) in &clip.tracks {
            if let Some(i) = find(name).filter(|&i| i < track.len()) {
                track[i] = Some(k);
            }
        }
        let (start, stop) = (clip.start, clip.stop.max(clip.start));
        // The clip's local transform of node `n` at `t`, the bind pose where it has none.
        let local = |n: usize, t: f32| -> Affine3A {
            let mut l = skel.locals.get(n).copied().unwrap_or_default();
            if let Some(k) = track[n] {
                if let Some(p) = k.translation.sample(t) {
                    l.translation = Vec3::from_array(p);
                }
                if let Some([w, x, y, z]) = k.rotation_at(t) {
                    l.rotation = Quat::from_xyzw(x, y, z, w);
                }
                if let Some([s]) = k.scale.sample(t) {
                    l.scale = Vec3::splat(s);
                }
            }
            affine(l)
        };
        // Node `n` in the root's space (the root's own transform left out, as the animator
        // poses it).
        let model = |n: usize, t: f32| -> Affine3A {
            let (mut m, mut cur, mut depth) = (Affine3A::IDENTITY, Some(n), 0);
            while let Some(i) = cur.filter(|&i| i > 0 && depth < 256) {
                m = local(i, t) * m;
                cur = skel.parents.get(i).copied().flatten();
                depth += 1;
            }
            m
        };
        let pose = |t: f32| -> Vec<(Vec3, Quat)> {
            let eye = camera.map_or(Affine3A::IDENTITY, |c| model(c, t)).inverse();
            hands
                .iter()
                .map(|&h| {
                    let (_, r, p) = (eye * model(h, t)).to_scale_rotation_translation();
                    (p, r)
                })
                .collect()
        };
        let mut last = pose(start);
        let mut step = Vec::with_capacity(MOTION_STEPS);
        for i in 1..=MOTION_STEPS {
            let now = pose(start + (stop - start) * i as f32 / MOTION_STEPS as f32);
            let moved: f32 = now.iter().zip(&last).map(|((p, q), (p0, q0))| p.distance(*p0) + MOTION_HAND_REACH * q.angle_between(*q0)).sum();
            step.push(if moved.is_finite() { moved } else { 0.0 });
            last = now;
        }
        Some(step)
    }

    /// The motion of each step of `clip`'s time as its bones' own moves and turns (a turn
    /// by [`MOTION_REACH`] units a radian), summed: the arms only, the fingers' motion being
    /// small and many, and the weapon's node (the flamer swinging off the back while the
    /// hands hold still) made the playback all but stop with the hands (the trace
    /// `movement-inertia-trace-weapons`, 2026-11-15).
    fn bone_steps(clip: &Clip) -> Vec<f32> {
        let (start, stop) = (clip.start, clip.stop.max(clip.start));
        let arms = |n: &str| {
            let n = n.to_ascii_lowercase();
            !n.contains("finger") && n != "weapon"
        };
        let tracks: Vec<_> = clip.tracks.iter().filter(|(n, _)| arms(n)).map(|(_, t)| t).collect();
        let pose = |t: f32| -> Vec<(Option<Vec3>, Option<Quat>)> {
            tracks.iter().map(|k| (k.translation.sample(t).map(Vec3::from_array), k.rotation_at(t).map(|[w, x, y, z]| Quat::from_xyzw(x, y, z, w)))).collect()
        };
        let mut last = pose(start);
        let mut step = Vec::with_capacity(MOTION_STEPS);
        for i in 1..=MOTION_STEPS {
            let now = pose(start + (stop - start) * i as f32 / MOTION_STEPS as f32);
            let moved: f32 = now
                .iter()
                .zip(&last)
                .map(|((p, q), (p0, q0))| {
                    let along = p.zip(*p0).map_or(0.0, |(a, b)| a.distance(b));
                    let turned = q.zip(*q0).map_or(0.0, |(a, b)| a.angle_between(b));
                    along + MOTION_REACH * turned
                })
                .sum();
            step.push(moved);
            last = now;
        }
        step
    }

    /// The motion done along the clip's time from each step's motion, its jumps left out.
    fn from_steps(mut step: Vec<f32>) -> ClipMotion {
        let total: f32 = step.iter().sum();
        let jumped: Vec<usize> = (0..step.len())
            .filter(|&i| {
                let around = (2..=4).flat_map(|d| [i.checked_sub(d), Some(i + d)]).flatten().filter_map(|k| step.get(k)).fold(0.0f32, |a, m| a.max(*m));
                total > 1e-3 && step[i] > MOTION_JUMP_SHARE * total && step[i] > MOTION_JUMP_RATIO * around
            })
            .collect();
        let jumps = jumped.iter().map(|&i| (i as f32 + 0.5) / MOTION_STEPS as f32).collect();
        for &i in &jumped {
            step[i] = 0.0;
        }
        let kept: f32 = step.iter().sum();
        let mut done = Vec::with_capacity(MOTION_STEPS + 1);
        done.push(0.0);
        let mut sum = 0.0;
        for (i, m) in step.iter().enumerate() {
            sum += m;
            // A clip that does not move (or only jumps) goes by its clock.
            done.push(if kept > 1e-3 { sum / kept } else { (i + 1) as f32 / MOTION_STEPS as f32 });
        }
        ClipMotion { done, jumps }
    }

    /// The share of its time (0–1) at which `share` of the motion is done.
    fn time_for(&self, share: f32) -> f32 {
        let share = share.clamp(0.0, 1.0);
        let i = self.done.partition_point(|d| *d < share).clamp(1, MOTION_STEPS);
        let (a, b) = (self.done[i - 1], self.done[i]);
        let within = if b > a { (share - a) / (b - a) } else { 0.0 };
        (i as f32 - 1.0 + within) / MOTION_STEPS as f32
    }

    /// The share of the motion done at `time` (a share of the clip's time).
    fn done_at(&self, time: f32) -> f32 {
        let x = time.clamp(0.0, 1.0) * MOTION_STEPS as f32;
        let i = (x.floor() as usize).min(MOTION_STEPS - 1);
        self.done[i] + (self.done[i + 1] - self.done[i]) * (x - i as f32)
    }

    /// Whether a jump of the pose lies between the times `from` and `to` (shares).
    fn jumps_between(&self, from: f32, to: f32) -> bool {
        let (a, b) = if from <= to { (from, to) } else { (to, from) };
        self.jumps.iter().any(|j| *j > a && *j <= b)
    }
}

impl ClipInfo {
    fn new(path: String, clip: Arc<Clip>, speed: Option<f32>) -> ClipInfo {
        let keys = ClipKeys::parse(&clip.text_keys);
        let weapon_track = clip.tracks.iter().position(|(n, _)| n.eq_ignore_ascii_case("Weapon"));
        ClipInfo { path, clip, keys, speed, weapon_track, motion: std::sync::OnceLock::new() }
    }

    /// Its [`ClipMotion`] on skeleton `skel` (the rig's that plays it).
    fn motion(&self, skel: &PreparedSkeleton) -> &ClipMotion {
        self.motion.get_or_init(|| {
            let m = ClipMotion::of(&self.clip, skel);
            debug!("player rig: {} played by its motion, jumps of its pose at {:?}", self.path, m.jumps);
            m
        })
    }

    fn fade(&self) -> f32 {
        self.keys.blend_seconds(DEFAULT_FADE)
    }

    /// Where the clip leaves the `Weapon` node at its end (`bind`: the node's bind pose,
    /// for the parts the track does not key).
    fn weapon_end(&self, bind: Transform) -> Option<Transform> {
        let (_, t) = &self.clip.tracks[self.weapon_track?];
        let time = self.clip.stop;
        Some(Transform {
            translation: t.translation.sample(time).map_or(bind.translation, Vec3::from_array),
            rotation: t.rotation_at(time).map_or(bind.rotation, |[w, x, y, z]| Quat::from_xyzw(x, y, z, w)),
            scale: Vec3::splat(t.scale.sample(time).map_or(bind.scale.x, |[s]| s)),
        })
    }
}

/// The `Weapon` node's rest pose (what it takes where no clip keys it): in the hand,
/// where the draw clip leaves it; holstered, where the holster clip holds it (`None`:
/// the node's bind transform, its place under the right hand).
fn weapon_rest(in_hand: bool, drawn: Option<Transform>, holstered: Option<Transform>) -> Option<Transform> {
    if in_hand { drawn } else { holstered }
}

/// Which view a rig is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Third,
    First,
}

/// One shape of the weapon model.
struct WeaponPart {
    entity: Entity,
    /// The model nodes above it whose names begin `##`, each with whether the clips
    /// last showed it: clips show and hide such nodes (the minigun's gun while it is
    /// holstered) [observed: animation.md §9.7].
    tags: Vec<(String, bool)>,
    /// Whether it hangs from a bone of its own (the minigun's backpack) rather than
    /// from the `Weapon` node.
    on_bone: bool,
    /// Never shown: a mine's lit light while the mine is a held weapon.
    never: bool,
    /// The visibility last written to the entity.
    shown: Option<bool>,
}

/// kNVSE replacement files by a clip file's name, in lower case (`Rig::overrides`).
type Overrides = Arc<HashMap<String, Vec<String>>>;

#[cfg(test)]
mod override_prefetch_tests;

#[derive(Default)]
struct PlayerOverrides {
    paths: Vec<String>,
    active: Overrides,
    pending: Option<Overrides>,
}

impl PlayerOverrides {
    fn activate_ready(&mut self, mut ready: impl FnMut(&str) -> bool) {
        if let Some(pending) = &self.pending {
            if self.paths.iter().all(|path| ready(path)) {
                self.active = pending.clone();
                self.pending = None;
            }
        }
    }
}

/// One skeleton with its parts, clips and weapon.
struct Rig {
    view: View,
    root: Entity,
    /// First person: the nodes above the root that draw the rig bigger about the eye
    /// ([`place_lens`]).
    lens: Option<[Entity; 2]>,
    /// The skeleton's folder (`meshes\characters\_male\`), and its path.
    folder: String,
    skeleton: String,
    animator: Animator,
    clips: HashMap<ClipKey, Option<Arc<ClipInfo>>>,
    /// Resolved `ClipInfo` cached by normalized VFS path across kNVSE override swaps so
    /// switching weapons A -> B -> A reuses parsed metadata without re-scanning text keys [design].
    clip_info_by_path: HashMap<String, Option<Arc<ClipInfo>>>,
    /// The up and down forms of clips, by path (failures too).
    variants: HashMap<String, Option<Arc<ClipInfo>>>,
    /// kNVSE's replacement files for this view ([`apply_anim_overrides`]): a clip's file
    /// name, in lower case, to the replacement's path under meshes.
    overrides: Overrides,
    /// The rig's current main body clip path (under meshes) and clip metadata, updated
    /// each frame in [`pose_rig`] for `anim_state.rs` (`GetPlayingAnimSequencePaths`,
    /// `GetAnimationAttributes`, `GetPlayingAnimBySequenceType`) [design].
    active_clip: Option<(String, Arc<Clip>)>,
    /// The first-person Pip-Boy device clip path (under meshes) and clip metadata when
    /// posed, kept separate from [`Self::active_clip`] so body/idle queries stay unchanged
    /// [design, #6916].
    pipboy_clip: Option<(String, Arc<Clip>)>,
    /// Third person: the head bone and the eye in its space.
    head: Option<usize>,
    eye_local: Vec3,
    /// First person: the node that turns with the pitch, and the camera node.
    looking: Option<usize>,
    camera: Option<usize>,
    /// First person: the turn that nodes a script put above the camera node add to it
    /// this frame, in the world ([`script_offset`]); the view takes it.
    script_turn: Option<Quat>,
    /// Where [`pose_rig`] placed the rig's root this frame, before the first-person lens
    /// ([`place_lens`]) takes it under itself: the rig's place for the scripts' world
    /// positions (`nif_mirror`, [`PlayerBody::posed_root`]).
    posed_root: Option<Transform>,
    /// First person: what the camera was placed from this frame: the script nodes' offset
    /// above the camera node ([`script_offset`]), the rig's root and the camera node in
    /// the animator's model space; [`follow_script_nodes`] moves the view by what the
    /// scripts changed after.
    script_used: Option<(Affine3A, Affine3A, Affine3A)>,
    /// First person: the node above the arms that the sway turns and moves
    /// (`view_sway.rs`).
    translate: Option<usize>,
    weapon_node: Option<usize>,
    /// The skeleton node the weapon node should hang from, and the one it was last
    /// attached to.
    weapon_parent: Option<usize>,
    /// Where the holster clip holds the `Weapon` node under the holster bone, from the
    /// last pose with the weapon holstered: the place it keeps on furniture
    /// ([`pose_furniture`]).
    holstered_weapon: Option<Transform>,
    /// The furniture clip [`pose_furniture`] last logged the weapon's place for.
    furniture_logged: Option<u32>,
    /// The special idle [`pose_rig`] last logged the holstered weapon's place for.
    idle_weapon_logged: Option<u32>,
    attached: Option<usize>,
    weapon_model: Option<Entity>,
    /// The weapon model's particle systems, when it has any: the holder carrying their
    /// clip-driven emitter ([`crate::particles::ModelEmitter::held`]) and the systems'
    /// names (the dynamite's fuse sparks, [`drive_weapon_emitters`]).
    weapon_emitter: Option<(Entity, Vec<String>)>,
    /// The weapon model's own idle/free material tracks (such as `shishkebab.nif`'s
    /// looping `NiTextureTransformController`s on `FlameEffectMesh`), paired with the
    /// elapsed play clock in seconds (`actor_materials::pose_player`) [design].
    weapon_materials: Option<(Arc<Clip>, f32)>,
    /// The weapon model's shapes.
    weapon_parts: Vec<WeaponPart>,
    /// The weapon is in the hand with no draw, attack or reload clip playing, and the
    /// parts' pose then was logged ([`pose_rig`]).
    idle_logged: bool,
    /// An idle covers the crouch this rig keeps under it ([`crouch_under_idle`]), for the log.
    crouch_kept: bool,
    /// Down the sights: the most the spine was turned back to the sights clip's facing
    /// since the sights went up ([`keep_sights_facing`]; logged as they come down).
    sights_turned: Option<f32>,
    /// The way from the `Weapon` node down to the weapon model's `ProjectileNode`, when
    /// it has one: each node's place in the animator's extra nodes (a named node; the
    /// clips may move it) and its transform in the model [hypothesis: the node marks
    /// the muzzle; animation.md §9.9].
    muzzle: Option<Vec<(Option<usize>, Transform)>>,
    /// That node's entity (muzzle flashes are spawned under it; `shot_fx.rs`).
    muzzle_entity: Option<Entity>,
    /// The way down to the weapon model's `ShellCasingNode`, as `muzzle`, and its entity.
    casing: Option<Vec<(Option<usize>, Transform)>>,
    casing_entity: Option<Entity>,
    /// The way down to the weapon model's `##SightingNode`, as `muzzle`
    /// (`iron_sights.rs`), and its entity (for live script-inserted parents via
    /// `InsertNode` and `SetNifBlockTranslation`/`Rotation` edits) [design].
    sighting: Option<Vec<(Option<usize>, Transform)>>,
    sighting_entity: Option<Entity>,
    /// The way down to a second sighting node, `##SightingNode2`, which the player's
    /// Toggle Sighting Node key switches to (docs/design/tweaks.md), and its entity.
    sighting2: Option<Vec<(Option<usize>, Transform)>>,
    sighting2_entity: Option<Entity>,
    /// The weapon model's scope eyepiece, when `scope_lens` knows the model (3D scopes),
    /// and the entity the lens is drawn on (`scope_lens::LensMount`, under the model).
    scope_eye: Option<crate::scope_lens::Eyepiece>,
    /// While a 3D scope is up: the eye goes behind the eyepiece instead of on the
    /// sighting node (`line_up_sights`).
    use_lens: bool,
    /// The equipped weapon has WEAP DNAM flags 1 bit 6, "Don't Use 1st Person IS
    /// Animations" (`fnv_actor::records::Weapon::no_first_person_is`): the arms rig keeps the hip
    /// clips while aimed ([`Rig::sights_clips`]). Set as the weapon is equipped.
    no_first_person_is: bool,
    /// Down the iron sights: how far past the eye along the line of sight the sighting
    /// node goes (`iron_sights::eye_relief`), measured while the gun is only held (not
    /// during an attack's or a reload's clip, whose hand moves: a lever worked) and kept
    /// for the weapon model.
    sight_relief: Option<f32>,
    /// The true iron sights' hold and this frame's measures (`line_up_sights`).
    sights_line: SightsLine,
    /// Third person: the entities drawn for the body's parts.
    drawn: Vec<Drawn>,
    /// The forms of the appearance's parts with at least one shape spawned (a part
    /// whose model did not load has none), in the parts' order.
    spawned_forms: Vec<FormId>,
    /// First person: whether the rig is shown (last applied).
    shown: Option<bool>,
    /// Third person: what of the rig the camera sees (last applied).
    seen: Option<Seen>,
    /// The furniture clip it plays (`BodyClip::serial`), while it plays one.
    furniture: Option<u32>,
    /// The clip played over it (`BodyClip::over`), by serial, while it plays.
    furniture_over: Option<u32>,
    /// Seconds since the last attack started, and the repeated part of its clip, if it
    /// has one: from and to, seconds into the clip.
    since_attack: f32,
    attack_loop: Option<(f32, f32)>,
    /// The attack clip a wind-up started, until its shot leaves: the shot plays on in
    /// it rather than starting it again.
    wound_up: Option<Arc<Clip>>,
    /// The wound-up clip's `Hit` key, from its start (where a held throw waits).
    wound_hit: Option<f32>,
    /// The attack clip last started and its `Eject` key, seconds into the clip, when it
    /// has one; and whether its layer passed the key in the last pose.
    attack_eject: Option<(Arc<Clip>, f32)>,
    ejected: bool,
    /// How far its melee attack clip's root travelled in the last pose (x, y in the
    /// body's axes, unscaled), while one whose root travels plays: the player is carried
    /// that far (`nvf_play::player::Lunge`, docs/spec-notes/actors.md §8.13).
    carry: Option<Vec2>,
}

/// Whether `path` (under the data folder, `meshes\…`, as `Rig::clip_for` names a clip)
/// is one of kNVSE's replacement files in `overrides` (their paths under meshes).
fn is_replacement(overrides: &HashMap<String, Vec<String>>, path: &str) -> bool {
    let Some(rest) = path.get(7..).filter(|_| path.get(..7).is_some_and(|h| h.eq_ignore_ascii_case("meshes\\"))) else { return false };
    overrides.values().flatten().any(|p| p.eq_ignore_ascii_case(rest))
}

/// Whether a rig in `view` plays the down-the-sights clips (`…aimis…`, `…attack…is`)
/// while Block is held (`aiming`), given the weapon's "Don't Use 1st Person IS
/// Animations" flag (`no_first_person_is`) and whether its model has a sighting node
/// (`has_sighting`; camera.md §4.1, #8381).
///
/// The third-person body always does [observed: the owner, 2026-10-24, "third person is
/// still animated"; its own flag, "Don't Use 3rd Person IS Animations", is not built].
/// The arms rig does unless the weapon has the flag: "When checked, the player will not
/// use the weapon's iron sight animation in 1st person mode" [documented: GECK wiki
/// Weapons]; with it the original keeps the hip pose and only narrows the view
/// [observed: the owner's screenshots, 2026-10-24, Laser Rifle (flag on, no node) at the
/// hip and aimed]. A gun without the flag and without a sighting node (the Plasma
/// Pistol) plays the clip too [hypothesis: the original goes by the flag, not the node;
/// observer check 8381]; true iron sights then have nothing to line up
/// (`Rig::line_up_sights`). A flagged weapon whose model has a sighting node (none in
/// FalloutNV.esm: #8381's survey) is aimed down its sights all the same, so a mod's or a
/// script's added sights are used [design].
fn plays_sights_clips(view: View, aiming: bool, no_first_person_is: bool, has_sighting: bool) -> bool {
    aiming && (view != View::First || !no_first_person_is || has_sighting)
}

/// The node of a weapon model that shots are drawn from, by either of its names
/// (animation.md §9.9).
const MUZZLE_NODES: [&str; 2] = ["ProjectileNode", "##ProjectileNode"];

fn affine(t: Transform) -> Affine3A {
    Affine3A::from_scale_rotation_translation(t.scale, t.rotation, t.translation)
}

/// The true iron sights from one frame to the next, and what they did this frame (the
/// motion trace and the exit summary, #4960). Angles in degrees.
#[derive(Clone, Copy, Default)]
struct SightsLine {
    /// The gun as last only held (no attack's, reload's or jam's clip in), in the frame of
    /// `Bip01 Translate`'s parent: lined up in place of the gun while such a clip moves it
    /// (`iron_sights::to_line_up`). Gone when the sights come down.
    held: Option<crate::iron_sights::Aim>,
    /// The turn the sights gave the arms then.
    held_turn: Quat,
    /// How far they turned the arms (`Bip01 Translate`) this frame.
    turn: f32,
    /// While such a clip is in: how far it has turned the gun off the held gun's axis, and
    /// how far the sights' turn of the arms is off the one they gave the held gun.
    gun_off_hold: f32,
    arms_off_hold: f32,
    /// While such a clip is in: how far aside or up it has moved the sighting point off the
    /// held gun's line, units (its kick along the barrel left out; #9701).
    sight_off_line: f32,
    /// While such a clip is in: the most it would have brought the sights nearer the eye
    /// than they are held, and the gun was kept out instead (`keep_sights_ahead`); logged
    /// as the clip ends.
    kept_out: Option<f32>,
    /// This frame: a kNVSE replacement of the down-the-sights clip is in. Only then may a
    /// clip's own pose keep its distance from the eye (`iron_sights::kept_relief`, #6373):
    /// the stock clips are lined up as they always were.
    replaced_aim: bool,
}

type ScriptEditedQuery<'w, 's> = Query<'w, 's, (), Or<(With<crate::nif_mirror::InsertedNode>, With<crate::nif_mirror::ScriptTransformedNode>)>>;
type SightingChangedQuery<'w, 's> = Query<'w, 's, (), Or<(Changed<Name>, Added<crate::nif_mirror::InsertedNode>, Added<crate::nif_attachments::AttachedNode>)>>;

/// Live transform of a weapon child `node` relative to the rig's `weapon_root` entity
/// by walking Bevy's parent chain, so script-inserted parents (`InsertNode`) and
/// `SetNifBlockTranslation`/`Rotation` edits applied by `nif_mirror` take effect on true
/// iron sights. When `require_script_edit` is true, returns `None` unless at least one
/// node on the chain carries `InsertedNode` or `ScriptTransformedNode`, keeping unedited
/// vanilla weapons on the zero-lag static animator path (`extra_local`). Returns `None`
/// if `node` is not under `weapon_root` [design].
fn live_weapon_node_local(
    weapon_root: Entity,
    node: Entity,
    parents: &Query<&ChildOf>,
    transforms: &Query<&mut Transform>,
    script_edited: &ScriptEditedQuery,
    require_script_edit: bool,
) -> Option<Affine3A> {
    let mut e = node;
    let mut m = Affine3A::IDENTITY;
    let mut edited = false;
    for _ in 0..256 {
        if e == weapon_root {
            return (!require_script_edit || edited).then_some(m);
        }
        if script_edited.contains(e) {
            edited = true;
        }
        m = affine(*transforms.get(e).ok()?) * m;
        e = parents.get(e).ok()?.parent();
    }
    None
}

/// Find the first entity under `weapon_root` matching any name in `names` (preserving
/// `names` priority order, matching `nvf_assets::model::node_path`) [design].
fn find_under_weapon(
    weapon_root: Entity,
    nodes: &Query<(Option<&Name>, Option<&Children>)>,
    names: &[&str],
) -> Option<Entity> {
    let mut best: Option<(usize, Entity)> = None;
    let mut stack = vec![weapon_root];
    let mut visited = 0usize;
    while let Some(e) = stack.pop() {
        visited += 1;
        if visited > 512 {
            break;
        }
        if let Ok((name, children)) = nodes.get(e) {
            if let Some(n) = name {
                if let Some(rank) = names.iter().position(|want| n.as_str().eq_ignore_ascii_case(want)) {
                    if best.is_none_or(|(best_rank, _)| rank < best_rank) {
                        best = Some((rank, e));
                        if rank == 0 {
                            return Some(e);
                        }
                    }
                }
            }
            if let Some(ch) = children {
                stack.extend(ch.iter().rev());
            }
        }
    }
    best.map(|(_, e)| e)
}

/// What nodes a script put above skeleton node `c` (JIP's InsertNode, moved by
/// SetNifBlockRotation and SetNifBlockTranslation, `crate::nif_mirror`) add to its place
/// in the rig, in model space; `None` without such nodes. The bones take the animator's
/// pose, the inserted nodes their own transforms, through the drawn entities up to the
/// skeleton's root. In the original the first-person camera hangs from the skeleton
/// [hypothesis: B42 True Leaning leans the view by nodes it inserts above `Camera1st`
/// and `Bip01 Looking`; observed: mods_reference ln_B42Leaning.txt].
fn script_offset(a: &Animator, c: usize, parents: &Query<&ChildOf>, transforms: &Query<&mut Transform>) -> Option<Affine3A> {
    let root = *a.nodes.first()?;
    let mut e = *a.nodes.get(c)?;
    let (mut drawn, mut plain, mut inserted) = (Affine3A::IDENTITY, Affine3A::IDENTITY, false);
    for _ in 0..256 {
        if e == root {
            return inserted.then(|| drawn * plain.inverse());
        }
        match a.nodes.iter().position(|&n| n == e) {
            Some(i) => {
                let l = affine(a.locals[i]);
                drawn = l * drawn;
                plain = l * plain;
            }
            None => {
                drawn = transforms.get(e).map_or(Affine3A::IDENTITY, |t| affine(*t)) * drawn;
                inserted = true;
            }
        }
        e = parents.get(e).ok()?.parent();
    }
    None
}

/// The script nodes above the first-person camera node as the mirror set them this frame
/// (`nif_mirror`, after the scripts ran): the view and the arms' lens move by what they
/// changed since the body was posed ([`drive_body`], before the scripts), so the view is
/// drawn with the same values as the arms. Without it the view kept the previous frame's
/// while a lean eased in or out, and shook against the arms [observed: the reporter's
/// playtest of B42 True Leaning, 2026-11-20].
fn follow_script_nodes(state: Res<PlayerBody>, parents: Query<&ChildOf>, mut transforms: Query<&mut Transform>, cams: Query<Entity, With<nvf_play::PlayerCamera>>) {
    let Some(f) = state.body.as_ref().and_then(|b| b.first.as_ref()).filter(|_| state.script_view) else { return };
    let (Some((used, root_m, plain)), Some(c)) = (f.script_used, f.camera) else { return };
    let Some(now) = script_offset(&f.animator, c, &parents, &transforms) else { return };
    if now.abs_diff_eq(used, 1e-4) {
        return;
    }
    let moved = Vec3::from((root_m * now * plain).translation - (root_m * used * plain).translation);
    let root = root_m.to_scale_rotation_translation().1;
    let turn = |o: Affine3A| root * o.to_scale_rotation_translation().1 * root.inverse();
    let turned = turn(now) * turn(used).inverse();
    if let Some(mut t) = cams.single().ok().and_then(|cam| transforms.get_mut(cam).ok()) {
        t.translation += nvf_play::space::to_bevy(moved.to_array());
        t.rotation = nvf_play::space::view_rotation(turned) * t.rotation;
    }
    // The lens stands at the eye ([`place_lens`]); the rig's root under it keeps its pose.
    let (Some([outer, _]), Some(posed)) = (f.lens, f.posed_root) else { return };
    let Ok(at) = transforms.get(outer).copied() else { return };
    let at = Transform { translation: at.translation + moved, ..at };
    if let Ok(mut t) = transforms.get_mut(outer) {
        *t = at;
    }
    if let Ok(mut t) = transforms.get_mut(f.root) {
        *t = Transform::from_matrix(at.to_matrix().inverse() * posed.to_matrix());
    }
}

/// An entity drawn for a part of the third-person body.
struct Drawn {
    entity: Entity,
    /// Of the head (head, hair, headgear): not seen when the body stands in for the
    /// first-person rig.
    head: bool,
    /// One the first-person rig has its own of (arms, hands, gloves, the Pip-Boy): not
    /// seen while that rig's arms are up in front of the body.
    arm: bool,
}

/// Where a layer's time is after going round the repeated part of its clip, `start` to
/// `end` seconds into it: unchanged before `end`.
fn loop_time(time: f32, start: f32, end: f32) -> f32 {
    if time < end || start >= end {
        return time;
    }
    start + (time - end).rem_euclid(end - start)
}

impl Rig {
    /// The device clip's sampled time after posing the rig [design].
    pub(crate) fn pipboy_clip_time(&self) -> Option<(&str, f32)> {
        let (path, clip) = self.pipboy_clip.as_ref()?;
        self.animator.layers.iter()
            .find(|layer| layer.tag == TAG_PIPBOY && Arc::ptr_eq(&layer.clip, clip))
            .map(|layer| (path.as_str(), layer.time))
    }

    /// Whether the equipped weapon currently has a sighting node — either from its static
    /// NIF path or resolved live under `Weapon` (e.g. after `RenameNifBlock` /
    /// `AttachModel` swaps or adds `##SightingNode`) [design].
    fn has_sighting(&self) -> bool {
        self.sighting.is_some() || self.sighting_entity.is_some()
    }

    /// Whether the rig plays the down-the-sights clips (`…aimis…`, `…attack…is`) while
    /// Block is held: [`plays_sights_clips`] for this rig's view and weapon.
    fn sights_clips(&self, aiming: bool) -> bool {
        plays_sights_clips(self.view, aiming, self.no_first_person_is, self.has_sighting())
    }

    /// Where the weapon's muzzle is in the last pose with the rig at `root` (game
    /// space): under the node the `Weapon` node hangs from, down the weapon model to its
    /// `ProjectileNode`, each node where the clips have it.
    fn muzzle_at(&self, root: Transform) -> Option<Vec3> {
        Some(self.weapon_node_at(root, self.muzzle.as_ref()?)?.translation.into())
    }

    /// Where the weapon's muzzle is and the barrel's forward unit vector (game space) in
    /// the last pose with the rig at `root`: `ProjectileNode` position and weapon model
    /// `+X` axis (the barrel axis used by `line_up_sights`).
    fn weapon_aim_at(&self, root: Transform) -> Option<([f32; 3], [f32; 3])> {
        let muzzle = self.muzzle_at(root)?;
        let model = self.weapon_node_at(root, &[])?;
        let dir = model.transform_vector3(Vec3::X).normalize_or_zero();
        (dir.length_squared() > 0.5).then_some((muzzle.to_array(), dir.to_array()))
    }

    /// Where a node of the weapon model is in the last pose with the rig at `root`
    /// (game space), given the way down to it from the `Weapon` node.
    fn weapon_node_at(&self, root: Transform, path: &[(Option<usize>, Transform)]) -> Option<Affine3A> {
        let a = &self.animator;
        let mut m = affine(root) * a.model_space(self.weapon_parent?) * affine(a.locals[self.weapon_node?]);
        for (extra, bind) in path {
            m *= affine(extra.and_then(|k| a.extra_local(k)).unwrap_or(*bind));
        }
        Some(m)
    }

    /// The point the true iron sights put on the eye (a 3D scope's point behind the
    /// eyepiece, else the sighting node), the barrel's axis, and whether they are iron
    /// sights, in model space. Walks the sighting node's live Bevy parent chain up to
    /// `Weapon` so script-inserted parents (`InsertNode`) and `SetNifBlockTranslation` /
    /// `SetNifBlockRotation` edits move the sight point, falling back to the static NIF
    /// node path when unavailable, and also resolving from a live `sighting_entity` even
    /// when the base weapon lacks a static sighting path [design].
    fn sight_point(&self, live: (&Query<&ChildOf>, &Query<&mut Transform>, &ScriptEditedQuery)) -> Option<(Vec3, Vec3, bool)> {
        let second = nvf_play::tweaks::SECOND_SIGHT.load(std::sync::atomic::Ordering::Relaxed) && (self.sighting2.is_some() || self.sighting2_entity.is_some());
        let (sighting, entity) = if second {
            (self.sighting2.as_deref(), self.sighting2_entity)
        } else {
            (self.sighting.as_deref(), self.sighting_entity)
        };
        match (self.use_lens.then_some(self.scope_eye).flatten(), sighting) {
            (Some(e), _) => {
                let model = self.weapon_node_at(Transform::IDENTITY, &[])?;
                Some((model.transform_point3(crate::scope_lens::eye_point(&e)), model.transform_vector3(Vec3::X), false))
            }
            (None, Some(path)) => {
                // Derive the barrel axis from the weapon root (`&[]`), not from the
                // immediate parent of `##SightingNode` (`&path[..path.len() - 1]`).
                // When `##SightingNode` is a direct child of the NIF root `path` has
                // length 1 so `&path[..0]` was `&[]`, but when nested under animated
                // helper nodes (e.g. `##SIGHTANIM -> ##ISControl -> ##SightingNode`),
                // rotating a parent helper in an `AimIS` clip tilted the barrel axis
                // off the weapon root (`+X`, matching `weapon_aim_at`), while `sight`
                // still evaluates the full path so helper translations move the eye point.
                let model = self.weapon_node_at(Transform::IDENTITY, &[])?;
                let live_sight = entity.and_then(|node| {
                    let weapon_node = self.weapon_node?;
                    let weapon_root = *self.animator.nodes.get(weapon_node)?;
                    let local = live_weapon_node_local(weapon_root, node, live.0, live.1, live.2, true)?;
                    Some(model * local)
                });
                let sight = live_sight.or_else(|| self.weapon_node_at(Transform::IDENTITY, path))?;
                Some((sight.translation.into(), model.transform_vector3(Vec3::X), true))
            }
            (None, None) => {
                let node = entity?;
                let weapon_node = self.weapon_node?;
                let weapon_root = *self.animator.nodes.get(weapon_node)?;
                let local = live_weapon_node_local(weapon_root, node, live.0, live.1, live.2, false)?;
                let base = self.animator.model_space(self.weapon_parent?) * affine(self.animator.locals[weapon_node]);
                let sight = base * local;
                Some((sight.translation.into(), base.transform_vector3(Vec3::X), true))
            }
        }
    }

    /// Re-resolve `sighting_entity` (`iron_sights::SIGHTING_NODES`) and `sighting2_entity`
    /// (`##SightingNode2`) under `Weapon` if missing or renamed away (e.g. via
    /// `RenameNifBlock`), clearing both the cached entity and its stale static path when
    /// renamed away or despawned [design].
    #[cfg(test)]
    fn refresh_sighting_entity(&mut self, nodes: &Query<(Option<&Name>, Option<&Children>)>) {
        self.refresh_sighting_entity_gated(nodes, true);
    }

    /// Like [`Self::refresh_sighting_entity`], but only scans `Weapon`'s subtree for a
    /// currently-`None` sighting slot when `rescan_missing` is true (an ECS `Name`,
    /// `InsertedNode`, or `AttachedNode` change occurred), so steady frames on weapons
    /// lacking `##SightingNode2` or any sighting node perform zero DFS walks [design].
    fn refresh_sighting_entity_gated(&mut self, nodes: &Query<(Option<&Name>, Option<&Children>)>, rescan_missing: bool) {
        let Some(weapon_root) = self.weapon_node.and_then(|i| self.animator.nodes.get(i).copied()) else {
            self.sighting = None;
            self.sighting_entity = None;
            self.sighting2 = None;
            self.sighting2_entity = None;
            return;
        };
        let matches_any = |entity: Entity, names: &[&str]| {
            nodes
                .get(entity)
                .ok()
                .and_then(|(n, _)| n)
                .is_some_and(|n| names.iter().any(|want| n.as_str().eq_ignore_ascii_case(want)))
        };
        match self.sighting_entity {
            Some(e) if !matches_any(e, &crate::iron_sights::SIGHTING_NODES) => {
                // Renamed away or despawned: drop the stale static path so `sight_point`
                // uses the replacement's live transform (or `None`) instead of falling back
                // to the old static node.
                self.sighting = None;
                self.sighting_entity = find_under_weapon(weapon_root, nodes, &crate::iron_sights::SIGHTING_NODES);
            }
            None if rescan_missing => {
                self.sighting_entity = find_under_weapon(weapon_root, nodes, &crate::iron_sights::SIGHTING_NODES);
            }
            _ => {}
        }
        match self.sighting2_entity {
            Some(e) if !matches_any(e, &["##SightingNode2"]) => {
                self.sighting2 = None;
                self.sighting2_entity = find_under_weapon(weapon_root, nodes, &["##SightingNode2"]);
            }
            None if rescan_missing => {
                self.sighting2_entity = find_under_weapon(weapon_root, nodes, &["##SightingNode2"]);
            }
            _ => {}
        }
    }

    /// Whether a kNVSE replacement file (`overrides`) is the level down-the-sights clip of
    /// this frame's stance and weapon type, and it is in (fading in, held or fading out)
    /// (#6373).
    fn replaced_aim_in(&mut self, ctx: &mut ActorCtx, f: &Frame) -> bool {
        if self.overrides.is_empty() || !self.sights_clips(true) {
            return false;
        }
        let Some(c) = self.clip(ctx, ClipKey::Aim(f.stance, f.prefix, Aim::Level, true)) else { return false };
        is_replacement(&self.overrides, &c.path) && self.animator.layers.iter().any(|l| Arc::ptr_eq(&l.clip, &c.clip) && l.ease > 0.0)
    }

    /// Whether an attack's, a reload's or a jam's clip is in.
    fn clip_moves_gun(&self) -> bool {
        self.animator.layers.iter().any(|l| ((TAG_ATTACK..TAG_ATTACK + 3).contains(&l.tag) || l.tag == TAG_RELOAD) && l.ease > 0.0)
    }

    /// Down the true iron sights, while a clip moves the gun (`clip_moves_gun`): after the
    /// sway, move the arms' node `t` on along the view (`view`, model space) so the sights
    /// come no nearer the eye than where they are held (the eye relief) less
    /// [`crate::iron_sights::KICK_BACK`]. A shot's clip and the sway's recoil pull the gun
    /// back; the Service Rifle's rear sight came through the camera with each shot (the
    /// owner, 2026-11-30). The clip's turn and its moves up and aside still play.
    fn keep_sights_ahead(&mut self, t: usize, view: Vec3, live: (&Query<&ChildOf>, &Query<&mut Transform>, &ScriptEditedQuery)) {
        if !self.clip_moves_gun() {
            if let Some(k) = self.sights_line.kept_out.take() {
                info!("true iron sights: a clip's kick kept {k:.1} units off the eye");
            }
            return;
        }
        let (Some(camera), Some((sight, _, iron))) = (self.camera, self.sight_point(live)) else { return };
        let Some(view) = view.try_normalize() else { return };
        let a = &self.animator;
        let eye: Vec3 = a.model_space(camera).translation.into();
        let keep = if iron { self.sight_relief.unwrap_or(0.0) } else { 0.0 } - crate::iron_sights::KICK_BACK;
        let short = keep - (sight - eye).dot(view);
        if short <= 0.0 {
            return;
        }
        let parent = a.skel.parents[t].map_or(Affine3A::IDENTITY, |p| a.model_space(p));
        self.animator.locals[t].translation += parent.inverse().transform_vector3(view * short);
        let line = &mut self.sights_line;
        line.kept_out = Some(line.kept_out.unwrap_or(0.0).max(short));
    }

    /// True iron sights (`iron_sights.rs`): turn and move the arms' node `t` (`Bip01
    /// Translate`) in the last pose so the weapon's `##SightingNode` lies a share `share`
    /// of the way onto the camera node, the barrel's axis (the weapon model's +X
    /// [observed: every `ProjectileNode` lies ahead along it]) along `view` (model
    /// space). Nothing when the weapon has no such node or does not hang below `t`.
    ///
    /// Nodes scripts put above the camera node and above `t` (`script_offset`: a lean's,
    /// ISControl's `##trm`) are drawn with: the eye, the view and the gun are taken where
    /// they are drawn, so the sights meet the eye the view is drawn from [hypothesis:
    /// B42 True Leaning and ISControl move them while aiming; observed: their
    /// `ln_B42Leaning.txt`, `ln_ISControl.txt`].
    fn line_up_sights(&mut self, t: usize, share: f32, view: Vec3, (parents, transforms, script_edited): (&Query<&ChildOf>, &Query<&mut Transform>, &ScriptEditedQuery)) {
        let (Some(camera), Some(hand)) = (self.camera, self.weapon_parent) else { return };
        let a = &self.animator;
        let mut up = Some(hand);
        while let Some(n) = up.filter(|&n| n != t) {
            up = a.skel.parents[n];
        }
        if up.is_none() {
            return;
        }
        // A 3D scope: the point behind the eyepiece (`scope_lens`); else the sighting node.
        let Some((sight, barrel, iron)) = self.sight_point((parents, transforms, script_edited)) else { return };
        let a = &self.animator;
        let eye: Vec3 = a.model_space(camera).translation.into();
        // (The clip's own pose: the sights' change is not yet in `t`'s local this frame.)
        // Iron sights: the gun pushed on along the line of sight so the gripping hand is
        // not at the eye (`iron_sights::eye_relief`), and never pulled nearer the eye than
        // a clip whose own pose is already down the sights holds it (a kNVSE pack's,
        // `iron_sights::kept_relief`, #6373); a 3D scope keeps its own eye point.
        let busy = self.clip_moves_gun();
        if iron && (!busy || self.sight_relief.is_none()) {
            let grip = a.skel.by_name.get("Bip01 R Hand").map(|&h| Vec3::from(a.model_space(h).translation));
            let replaced = self.sights_line.replaced_aim;
            let relief = if replaced { crate::iron_sights::kept_relief(eye, view, sight, barrel, grip) } else { grip.map_or(0.0, |g| crate::iron_sights::eye_relief(sight, barrel, g)) };
            if self.sight_relief.is_none_or(|r| (r - relief).abs() > 0.5) {
                let authored = if replaced { crate::iron_sights::authored_share(eye, view, sight, barrel) } else { 0.0 };
                if authored > 0.0 {
                    info!("true iron sights: the clip holds the sights on the eye's line ({authored:.2}); kept {relief:.1} units out");
                } else {
                    debug!("true iron sights: eye relief {relief:.1} units");
                }
            }
            self.sight_relief = Some(relief);
        }
        let relief = if iron { self.sight_relief.unwrap_or(0.0) } else { 0.0 };
        let a = &self.animator;
        let at_camera = script_offset(a, camera, parents, transforms).unwrap_or(Affine3A::IDENTITY);
        let above = script_offset(a, t, parents, transforms).unwrap_or(Affine3A::IDENTITY);
        let (eye, view) = (at_camera.transform_point3(eye), at_camera.transform_vector3(view));
        let (sight, barrel) = (above.transform_point3(sight), above.transform_vector3(barrel));
        let parent = above * a.skel.parents[t].map_or(Affine3A::IDENTITY, |p| a.model_space(p));
        // Taken in the frame of `t`'s parent (`Bip01 Looking`, which turns with the pitch),
        // so a gun kept from before a clip stays lined up as the view turns. While an
        // attack's, a reload's or a jam's clip moves the gun, the gun as it was held is lined
        // up: the clip's motion of the gun, the arms and the camera node plays over the
        // lined-up hold as the clip has it. Lined up on the moving gun, the sights undid that
        // motion by turning the whole arms rig the other way about the eye: the CG02 BB gun's
        // lever stroke put its right forearm across the view (#4960).
        let into = parent.inverse();
        let now = crate::iron_sights::Aim { eye: into.transform_point3(eye), sight: into.transform_point3(sight), barrel: into.transform_vector3(barrel) };
        let line = &mut self.sights_line;
        let held = line.held;
        let aim = crate::iron_sights::to_line_up(&mut line.held, now, busy);
        let view = into.transform_vector3(view);
        let lined = crate::iron_sights::correction(aim.eye + view.normalize_or_zero() * relief, view, aim.sight, aim.barrel, share);
        let moved = lined * affine(self.animator.locals[t]);
        self.animator.locals[t] = Transform::from_matrix(Mat4::from(moved));
        let turn = lined.to_scale_rotation_translation().1;
        line.turn = turn.angle_between(Quat::IDENTITY).to_degrees();
        if !busy {
            line.held_turn = turn;
        } else if let Some(h) = held {
            line.sight_off_line = (now.sight - h.sight).reject_from(h.barrel.normalize_or_zero()).length();
            line.gun_off_hold = h.barrel.angle_between(now.barrel).to_degrees();
            line.arms_off_hold = line.held_turn.angle_between(turn).to_degrees();
        }
    }

    /// Where the weapon's `ShellCasingNode` is and the way a casing leaves it: the
    /// node's own +z [hypothesis: animation.md §9.9].
    fn casing_at(&self, root: Transform) -> Option<(Vec3, Vec3)> {
        let m = self.weapon_node_at(root, self.casing.as_ref()?)?;
        Some((m.translation.into(), m.transform_vector3(Vec3::Z).normalize_or_zero()))
    }

    /// The first existing file of a clip choice in this rig's folder (cached, failures
    /// too).
    fn clip(&mut self, ctx: &mut ActorCtx, key: ClipKey) -> Option<Arc<ClipInfo>> {
        self.clip_for(ctx, key, false)
    }

    /// [`Self::clip`], `measuring` when read only to measure a mirrored way's own clips
    /// (its log line says so rather than that it plays).
    fn clip_for(&mut self, ctx: &mut ActorCtx, key: ClipKey, measuring: bool) -> Option<Arc<ClipInfo>> {
        if let Some(c) = self.clips.get(&key) {
            return c.clone();
        }
        // The clip of the mirrored way, mirrored but for the arms, made once: with no weapon
        // drawn (the arms hold one under the clip's own chest; under the mirrored chest it
        // swung across the body), for a set whose own clips to the left and the right, as
        // they resolve, are no mirror images of each other (`mirror_legs::NOT_MIRRORED`). Any
        // other set plays its own.
        if let ClipKey::MoveMirrored(s, female, fast, dir, w, limping, toddler) = key {
            let set = |d| ClipKey::Move(s, female, fast, d, w, limping, toddler);
            let apart = if w.is_some() {
                None
            } else {
                let (left, right) = (self.clip_for(ctx, set(Dir::Left), true), self.clip_for(ctx, set(Dir::Right), true));
                left.zip(right).and_then(|(l, r)| Some((mirror_legs::hips_apart(&l.clip, &r.clip, &self.animator.skel)?, l.path.clone())))
            };
            let found = match &apart {
                Some((a, left)) if *a > mirror_legs::NOT_MIRRORED => self.clip(ctx, set(other_side(dir))).and_then(|c| {
                    let clip = mirror_legs::mirrored_clip(&c.clip, &self.animator.skel)?;
                    info!("player {:?} rig: {key:?} plays {} mirrored, the arms its own ({left} faces {a:.0}° off its mirror image)", self.view, c.path);
                    Some(Arc::new(ClipInfo::new(c.path.clone(), Arc::new(clip), c.speed)))
                }),
                _ => None,
            };
            if found.is_none() {
                match (&apart, w) {
                    (_, Some(_)) => info!("player {:?} rig: {key:?}: a weapon drawn, the way's own plays", self.view),
                    (Some((a, left)), None) if *a <= mirror_legs::NOT_MIRRORED => info!("player {:?} rig: {key:?}: {left} faces within {a:.0}° of the way to the right mirrored: the way's own plays", self.view),
                    _ => info!("player {:?} rig: {key:?}: no mirrored clip, the way's own plays", self.view),
                }
            }
            self.clips.insert(key, found.clone());
            return found;
        }
        // A kNVSE replacement of a candidate's file comes first [documented:
        // SetActorAnimationPath, "the anim group that is overridden is specified in the
        // KF file"; hypothesis: a replacement file is named as the clip it replaces, as
        // in the mods' folders (`mtfastforward.kf`)].
        // A replacement whose path ends as the candidate does (`locomotion\female\
        // mtforward.kf`) beats one that only shares the file's name, so a folder with
        // `male` and `female` files gives each body its own; among equals the later file
        // (the stack's top) wins.
        let replaced = key.candidates().into_iter().find_map(|c| {
            let c = c.to_ascii_lowercase();
            let name = c.rsplit('\\').next().unwrap_or(&c);
            let found = self.overrides.get(name)?;
            let tail = format!("\\{c}");
            let other_sex = if c.contains("female\\") { "\\male\\" } else { "\\female\\" };
            let pick = found.iter().rev().find(|p| p.to_ascii_lowercase().ends_with(&tail)).or_else(|| found.iter().rev().find(|p| !p.to_ascii_lowercase().contains(other_sex)));
            pick.map(|p| format!("meshes\\{p}"))
        });
        let mut path = replaced.filter(|p| ctx.models.data.vfs.exists(p)).or_else(|| key.candidates().into_iter().map(|c| format!("{}{c}", self.folder)).find(|p| ctx.models.data.vfs.exists(p)));
        // A grip clip may carry the weapon's name after its number
        // (`2hrhandgrip3_combatshotgun.kf`): the folder's one for that prefix and number.
        if let (None, ClipKey::Grip(p, n)) = (&path, key) {
            let stem = format!("{}{p}handgrip{n}_", self.folder);
            path = ctx.models.data.vfs.paths(|x| x.starts_with(&stem) && x.ends_with(".kf") && !x[self.folder.len()..].contains('\\')).into_iter().min();
        }
        let found = path.and_then(|path| {
            // The check keeps to the upper body: the legs walk on. Cache that
            // filtered clip by ClipKey below, since other keys can use the same file.
            if matches!(key, ClipKey::PipBoyCheck) {
                let clip = ctx.clip(&path)?;
                let clip = Arc::new(crate::pipboy_check::upper_clip(&clip));
                let speed = clip.root_speed();
                return Some(Arc::new(ClipInfo::new(path, clip, speed)));
            }
            // The same for the weapon parts' idle: none when it moves no weapon part.
            if matches!(key, ClipKey::WeaponParts(..)) {
                let full: Arc<Clip> = ctx.clip(&path)?;
                let clip = weapon_parts_clip(full.as_ref())?;
                debug!("player rig: {path} moves {} weapon parts while the weapon is in hand", clip.tracks.len());
                return Some(Arc::new(ClipInfo::new(path, Arc::new(clip), None)));
            }
            // The crouch alone, kept by its file's path too: a RefreshAnimData clears the
            // rig's choices (`apply_anim_overrides`), and a new copy would start a second
            // layer that fades in over the first.
            if matches!(key, ClipKey::Crouch) {
                let norm = format!("{}#crouch", fnv_vfs::normalize(&path));
                if let Some(cached) = self.clip_info_by_path.get(&norm) {
                    return cached.clone();
                }
                let info = ctx.clip(&path).and_then(|full| crouch_clip(&full)).map(|c| Arc::new(ClipInfo::new(path.clone(), Arc::new(c), None)));
                debug!("player {:?} rig: the crouch under an idle from {path}: {}", self.view, if info.is_some() { "its Bip01 NonAccum" } else { "none (no Bip01 NonAccum track)" });
                self.clip_info_by_path.insert(norm, info.clone());
                return info;
            }
            let norm = fnv_vfs::normalize(&path);
            if let Some(cached) = self.clip_info_by_path.get(&norm) {
                return cached.clone();
            }
            let info = ctx.clip(&path).map(|clip| Arc::new(ClipInfo::new(path, clip.clone(), clip.root_speed())));
            self.clip_info_by_path.insert(norm, info.clone());
            info
        });
        match &found {
            Some(c) if measuring => info!("player {:?} rig: {key:?} read to measure the mirrored way: {}", self.view, c.path),
            Some(c) if key.limping() => info!("player {:?} rig: limping {key:?} plays {}", self.view, c.path),
            Some(c) if matches!(key, ClipKey::Grip(..)) => info!("player {:?} rig: hand grip {}", self.view, c.path),
            Some(c) if matches!(key, ClipKey::Move(..) | ClipKey::PipBoy(_) | ClipKey::PipBoyCheck)
                || (self.view == View::First && matches!(key, ClipKey::Aim(_, _, Aim::Level, true) | ClipKey::Attack(_, _, _, true))) =>
            {
                info!("player {:?} rig: {key:?} plays {}", self.view, c.path)
            }
            // Without it the arm never comes up (#1330): said where a player's log shows it.
            None if matches!(key, ClipKey::PipBoy(_)) => warn!("player {:?} rig: {key:?}: none of {:?} in {} could be read; the Pip-Boy cannot come up", self.view, key.candidates(), self.folder),
            Some(c) => debug!("player {:?} rig: {key:?} plays {} ({:.3} s, shot at {:?}, repeats to {:?})", self.view, c.path, c.clip.length(), c.keys.hit, c.keys.loop_end),
            None => debug!("player {:?} rig: {key:?}: none of {:?} in {}", self.view, key.candidates(), self.folder),
        }
        let found = found.map(|c| self.over_the_sights(ctx, key, &c).unwrap_or(c));
        self.clips.insert(key, found.clone());
        found
    }

    /// First person down the sights, an attack with only a hip clip (`2hrattack4.kf`, the
    /// Laser Rifle's) while the aim has its down-the-sights clip: that hip clip played over
    /// the sights' hold (`sights_shot`, #9701). `None` for any other choice.
    fn over_the_sights(&mut self, ctx: &mut ActorCtx, key: ClipKey, c: &Arc<ClipInfo>) -> Option<Arc<ClipInfo>> {
        let ClipKey::Attack(stance, prefix, _, true) = key else { return None };
        if self.view != View::First || sights_shot::is_sights_form(&c.path) {
            return None;
        }
        let hold = self.clip(ctx, ClipKey::Aim(stance, prefix, Aim::Level, true)).filter(|h| sights_shot::is_sights_form(&h.path))?;
        // Kept by both files' paths, as the crouch is (`ClipKey::Crouch`).
        let norm = format!("{}#over:{}", fnv_vfs::normalize(&c.path), fnv_vfs::normalize(&hold.path));
        if let Some(cached) = self.clip_info_by_path.get(&norm) {
            return cached.clone();
        }
        let info = sights_shot::over_the_hold(&c.clip, &hold.clip, &self.animator.skel).map(|clip| Arc::new(ClipInfo::new(c.path.clone(), Arc::new(clip), None)));
        if info.is_some() {
            info!("player {:?} rig: {} has no down-the-sights form: its shot is played over {}", self.view, c.path, hold.path);
        }
        self.clip_info_by_path.insert(norm, info.clone());
        info
    }

    /// The up or down form of clip `c` (`2hrattackleftup.kf` beside `2hrattackleft.kf`),
    /// if its folder has one (cached, failures too).
    fn variant(&mut self, ctx: &mut ActorCtx, c: &ClipInfo, aim: Aim) -> Option<Arc<ClipInfo>> {
        let path = aim_variant(&c.path, aim);
        if let Some(v) = self.variants.get(&path) {
            return v.clone();
        }
        let found = if ctx.models.data.vfs.exists(&path) { ctx.clip(&path) } else { None }.map(|clip| Arc::new(ClipInfo::new(path.clone(), clip, None)));
        debug!("player {:?} rig: {aim:?} form of {}: {}", self.view, c.path, if found.is_some() { &path } else { "none" });
        self.variants.insert(path, found.clone());
        found
    }

    /// The draw and holster timings of weapon `prefix` for this rig.
    fn transitions(&mut self, ctx: &mut ActorCtx, stance: Stance, prefix: &'static str) -> (Transition, Transition) {
        let draw = self.clip(ctx, ClipKey::Equip(stance, prefix, true));
        let away = self.clip(ctx, ClipKey::Equip(stance, prefix, false));
        (
            draw.map_or(Transition::new(0.0, None), |c| Transition::new(c.clip.length(), c.keys.attach)),
            away.map_or(Transition::new(0.0, None), |c| Transition::new(c.clip.length(), c.keys.detach)),
        )
    }
}

struct Body {
    worn: Vec<FormId>,
    biped_models: fnv_actor::resolve::BipedModels,
    /// The look chosen in the character creator the body was built with (`None`: the
    /// player record's).
    look: Option<fnv_actor::Look>,
    /// AgeRace's and SexChange's change the body was built with (`ActorWorld::change`,
    /// `crate::appearance`).
    change: fnv_actor::Change,
    /// Whether the third-person rig was built with `--first-person-body` arm splitting
    /// (`PlayerBody::first_person_body`), so toggling the setting rebuilds the body cleanly
    /// without splitting meshes for default players [design, #3227].
    first_person_body: bool,
    female: bool,
    scale: f32,
    third: Rig,
    first: Option<Rig>,
    /// The armour addons (ARMO and WEAP BIPL members, by Editor ID) the first-person rig
    /// wears and drew a shape of, for the log.
    first_addons: Vec<String>,
}

impl Body {
    /// Its rigs' top entities, directly under the world root: the third-person rig's root
    /// and the first-person rig's outer lens (or its root).
    fn tops(&self) -> impl Iterator<Item = Entity> + '_ {
        std::iter::once(self.third.root).chain(self.first.as_ref().map(|f| f.lens.map_or(f.root, |[outer, _]| outer)))
    }
}

/// The first-person movement clock's steps while the player moves standing on the ground,
/// walking and running, for the exit summary (smoke tests read it, #4941): two steps a
/// cycle of the rig's synced phase, counted continuously.
#[derive(Debug, Clone, Default)]
struct StepCount {
    last_phase: Option<f32>,
    /// Walking (0) and running (1): seconds, steps, distance.
    gait: [(f32, f32, f32); 2],
}

impl StepCount {
    fn update(&mut self, dt: f32, phase: f32, speed: f32, fast: bool, moving: bool) {
        if !moving || dt <= 0.0 {
            self.last_phase = None;
            return;
        }
        let g = &mut self.gait[usize::from(fast)];
        if let Some(p) = self.last_phase {
            let d = (phase - p).rem_euclid(1.0);
            if d < 0.5 {
                g.0 += dt;
                g.1 += 2.0 * d;
                g.2 += speed * dt;
            }
        }
        self.last_phase = Some(phase);
    }

    fn summary(&self) -> String {
        let one = |(secs, steps, dist): (f32, f32, f32)| if secs < 1.0 { "none".to_string() } else { format!("{:.2} a second at {:.0} u/s over {:.1} s", steps / secs, dist / secs, secs) };
        format!("walking {}, running {}", one(self.gait[0]), one(self.gait[1]))
    }
}

/// State kept across body rebuilds (an outfit change rebuilds the body).
struct Motion {
    weapon: Option<FormId>,
    /// The weapon's mod flags: its model is the one for them (`Weapon::model_for`,
    /// docs/spec-notes/weapon-mods.md §2).
    weapon_mods: u8,
    /// The weapon's models as last drawn, third and first person: a script that sets them
    /// (`crate::weapon_models`) draws the weapon again.
    weapon_models: [Option<String>; 2],
    prefix: &'static str,
    /// The weapon's DNAM Hand Grip ([`Frame::grip`]).
    grip: Option<u8>,
    hands: WeaponHands,
    events: Vec<HandEvent>,
    speed: f32,
    last_feet: Option<[f32; 3]>,
    airborne: f32,
    /// The fastest the character fell in this flight, and at the last landing (units/s):
    /// a harder landing stands up slower (`nvf_play::inertia::MovementInertia::land_stretch`).
    fall_speed: f32,
    landed_speed: f32,
    /// Playing the jump loop: in the air long enough, with the ground far below
    /// ([`FALL_GAP`]); kept until the character is on the ground again.
    falling: bool,
    /// Falls (jump loops started) and landings played, for the summary at exit.
    falls: u32,
    landings: u32,
    last_heading: Option<f32>,
    turn_rate: f32,
    /// The view an idle gave the first-person camera last frame (`Player::body_view`).
    idle_view: Option<Quat>,
    /// Seconds until the line saying where the character stands after an idle let it
    /// go.
    after_idle: Option<f32>,
    /// Once-a-second status (debug log).
    log_elapsed: f32,
    /// On furniture with the body in first person: the view has come within the neck's
    /// reach of the way the body faces, and is held there.
    seat_settled: bool,
    /// The same: the way the body faced last frame, to turn the view with it.
    seat_facing: Option<f32>,
    /// Lying on a bed in first person: where the view looks in the body's own frame.
    lying: Option<LyingView>,
    /// Getting on or off a bed in first person: the eye was pulled clear of the bed last
    /// frame (logged once per pull).
    bed_eye_pulled: bool,
    /// The attack, reload, reload round and spin-up counts last acted on (`WeaponAnim`).
    attacks_seen: u32,
    reloads_seen: u32,
    reload_rounds_seen: u32,
    jams_seen: u32,
    spin_ups_seen: u32,
    wind_ups_seen: u32,
    /// Interned clip names (attack stems, reload names) for the clip keys.
    names: HashMap<String, &'static str>,
    /// Ground velocity in the view's frame (x right, y ahead), smoothed.
    velocity: Vec2,
    /// The first-person arms' sway (`view_sway.rs`).
    sway: ViewSway,
    /// The stride's phase the walking bob and the head bob follow: the arms rig's, else the
    /// ground covered (`view_sway::StridePhase`, #7866).
    stride: crate::view_sway::StridePhase,
    /// Under the full Pip-Boy: seconds of its clock since it came up, and whether the
    /// sway and bob were out (logged once, #6141). `None` with no full Pip-Boy.
    pipboy_rig: Option<(f32, bool)>,
    /// The camera's bob: first person's, and the third-person pivot's smoothing
    /// (`head_bob.rs`).
    head: crate::head_bob::HeadBob,
    /// The last times (seconds of the game's clock) the sway moved the first-person arms and
    /// the head moved the view off the clips' pose (the exit summary, a smoke check).
    moved_at: [Option<f32>; 2],
    /// The first-person weapon lowered against a wall or a friend (`weapon_lower.rs`).
    lower: WeaponLower,
    /// The first-person sprint pose's fade (`sprint_view.rs`).
    sprint: crate::sprint_view::SprintView,
    /// A code mod's dip of the first-person view was last reported on (a smoke check).
    mod_view_told: bool,
    /// The true iron sights were last reported on the eye (a smoke check).
    sights_told: bool,
    /// The weapon was last reported lowered (a smoke check).
    lower_told: bool,
    /// How far the gun is on its way up to the eye (0–1, not eased; `iron_sights::step`).
    sights_share: f32,
    /// The first-person view's way into a crouch and out of one (0 standing, 1 crouched): a
    /// timer over the clips' cross-over (`Frame::stance_fade`).
    crouch: nvf_play::ease::EaseOut,
    /// The true iron sights' move along the settling curve, with movement inertia, and how
    /// far the gun is moved by it this frame (0–1).
    sights: nvf_play::ease::Settled,
    sights_eased: f32,
    /// The true iron sights could run last frame (the sway's raise follows their share).
    sights_ran: bool,
    /// Aiming while VATS mode marks: the real and the game seconds since the aim was
    /// taken, and whether the sights coming up has been reported (a smoke check, #6873).
    marking_aim: Option<(f32, f32, bool)>,
    /// Down the sights while an attack's, reload's or jam's clip played: the most it turned
    /// the gun off the held gun's axis, and the most the sights' turn of the arms was off
    /// the held gun's (degrees; `SightsLine`, the exit summary, #4960); the most it took the sights aside of
    /// the held gun's line (units, #9701).
    sights_peak: [f32; 3],
    /// The first-person rig's steps a second, walking and running (the exit summary).
    steps: StepCount,
    /// Where the game last put the player as last seen (`Player::placed`): a new place is a
    /// placement, not motion ([`PLACED_STEP`]).
    placed_seen: Option<[f32; 3]>,
    /// Third-person body motion (`third_motion.rs`, [`PlayerBody::third_motion`]).
    third: ThirdMotion,
    /// A footfall of the body in view since it was last posed ([`collect_footsteps`]).
    third_step: bool,
    /// Down the sights: how far the upper body is held square to the view, 0–1
    /// ([`turn_upper_body`]).
    third_square: f32,
    /// The main switch as last logged (`None`: not yet).
    third_told: Option<bool>,
    /// The body in first person as last logged (`None`: not yet; #5839).
    first_body_told: Option<bool>,
    /// Whether the body in first person last stood further back for a wide view's open
    /// neck (`own_neck_clear`), as logged (#5328).
    neck_clear_told: bool,
    /// The body in first person through crouched jumps: seconds left of the one going on
    /// ([`CROUCHED_JUMP_AFTER`]) and the most its eyes stood over the view's, units (`None`:
    /// no crouched jump yet; the exit summary, #9768).
    crouched_jump: (f32, Option<f32>),
    /// Seconds since the motion's last debug line.
    third_log: f32,
    /// A script moving the upper body by nodes holds the motion back
    /// ([`script_moves_body`]); logged as that starts.
    third_stood_down: bool,
    /// V.A.T.S. shots seen so far this stay: each new one logs the body's aim (`vats_aim`).
    vats_shots: u32,
}

impl Motion {
    fn intern(&mut self, s: String) -> &'static str {
        if let Some(v) = self.names.get(&s) {
            return v;
        }
        let v: &'static str = Box::leak(s.clone().into_boxed_str());
        self.names.insert(s, v);
        v
    }
}

impl Default for Motion {
    fn default() -> Self {
        Motion {
            weapon: None,
            weapon_mods: 0,
            weapon_models: [None, None],
            prefix: UNARMED,
            grip: None,
            hands: WeaponHands::default(),
            events: Vec::new(),
            speed: 0.0,
            last_feet: None,
            airborne: 0.0,
            fall_speed: 0.0,
            landed_speed: 0.0,
            falling: false,
            falls: 0,
            landings: 0,
            last_heading: None,
            turn_rate: 0.0,
            idle_view: None,
            after_idle: None,
            log_elapsed: 0.0,
            seat_settled: false,
            seat_facing: None,
            lying: None,
            bed_eye_pulled: false,
            attacks_seen: 0,
            reloads_seen: 0,
            reload_rounds_seen: 0,
            jams_seen: 0,
            spin_ups_seen: 0,
            wind_ups_seen: 0,
            names: HashMap::new(),
            velocity: Vec2::ZERO,
            sway: ViewSway::default(),
            stride: crate::view_sway::StridePhase::default(),
            pipboy_rig: None,
            head: crate::head_bob::HeadBob::default(),
            moved_at: [None; 2],
            lower: WeaponLower::default(),
            sprint: crate::sprint_view::SprintView::default(),
            mod_view_told: false,
            sights_told: false,
            lower_told: false,
            sights_share: 0.0,
            crouch: nvf_play::ease::EaseOut::default(),
            sights: nvf_play::ease::Settled::default(),
            sights_eased: 0.0,
            sights_ran: false,
            marking_aim: None,
            sights_peak: [0.0; 3],
            steps: StepCount::default(),
            placed_seen: None,
            third: ThirdMotion::default(),
            third_step: false,
            third_square: 0.0,
            third_told: None,
            first_body_told: None,
            neck_clear_told: false,
            crouched_jump: (0.0, None),
            third_log: 0.0,
            third_stood_down: false,
            vats_shots: 0,
        }
    }
}

#[derive(Resource, Default)]
pub struct PlayerBody {
    /// Draw the body in first person too (`--first-person-body`, the settings page).
    pub first_person_body: bool,
    /// Weapon Inertia: the first-person arms and weapon lag, bob, dip, breathe and recoil,
    /// heavier weapons more (`view_sway.rs`; off with `--no-weapon-sway`, the settings page).
    pub weapon_sway: bool,
    /// Camera Motion: the first-person view bobs, breathes, gets out of breath and jolts when
    /// hit (`head_bob.rs`; off with `--no-head-bob`, the settings page).
    pub head_bob: bool,
    /// Lower the first-person weapon against a wall or a friendly actor close ahead
    /// (`weapon_lower.rs`; off with `--no-weapon-lower`, the settings page).
    pub weapon_lower: bool,
    /// Line the gun's sights up with the eye while aiming (`iron_sights.rs`; off with
    /// `--no-true-iron-sights`, the settings page).
    pub true_iron_sights: bool,
    /// Third-person body motion: in third person the body leans, trails, turns into a
    /// diagonal run and sways on top of its clips, and the camera trails, bobs and sits
    /// lower indoors (`third_motion.rs`; `--third-person-motion`, the settings page's NVF
    /// Features › Visual Only rows; off by default, owner 2026-12-07, #6536).
    pub third_motion: ThirdMotionSettings,
    /// A minigame's close camera wants the player's own body out of its view: the slot
    /// machine's camera in on the reels (`slots_view.rs`), where the seated body's head
    /// and arms came between it and the reels [observed 2026-11-11, test run]. The
    /// body still casts its shadow.
    pub out_of_view: bool,
    /// What a conversation's close-up asks of the body this frame ([`TalkZoom`], set by
    /// [`sense_dialogue_zoom`]).
    talk: TalkZoom,
    /// The close-up held the body drawn in first person out of view last frame (for the
    /// log line when that changes).
    own_hidden: bool,
    body: Option<Body>,
    /// The muzzle node of the weapon in hand in the rig in view, this frame.
    muzzle_entity: Option<Entity>,
    /// Its `ShellCasingNode`, likewise.
    casing_entity: Option<Entity>,
    /// The third-person head's eye this frame, game space, while the view is from
    /// outside; `None` in first person or without a body.
    head_eye: Option<[f32; 3]>,
    /// The weapon muzzle position and barrel forward unit vector (game space) in the rig
    /// in view while a weapon is drawn in hand; `None` when holstered or unarmed.
    weapon_aim: Option<([f32; 3], [f32; 3])>,
    motion: Motion,
    /// Why the body could not be built (reported once).
    failed: Option<String>,
    /// This frame's first-person view takes the turn of the script nodes above the camera
    /// node (`Rig::script_turn`), so [`follow_script_nodes`] keeps it with them.
    script_view: bool,
    /// Set by `ensure_body` when `UpdatePlayer3D` rebuilds the player rigs so
    /// `apply_anim_overrides` forces an immediate override/clip refresh on the same frame
    /// [design].
    force_anim_refresh: bool,
}

/// Borrowed material-driving view of a player rig for `actor_materials::pose_player` [design].
pub(crate) struct MaterialRig<'a> {
    pub root: Entity,
    pub animator: &'a Animator,
    pub weapon_materials: Option<(&'a Clip, f32)>,
}

impl PlayerBody {
    pub(crate) fn first_person_mount(&self, name: &str) -> Option<Entity> {
        let rig = self.body.as_ref()?.first.as_ref()?;
        if crate::iron_sights::SIGHTING_NODES.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            rig.sighting_entity
        } else if name.eq_ignore_ascii_case("##SightingNode2") {
            rig.sighting2_entity
        } else {
            None
        }
    }

    pub(crate) fn held_model(&self, weapon: FormId) -> Option<Entity> {
        if self.motion.weapon != Some(weapon) || !self.motion.hands.in_hand {
            return None;
        }
        self.body.as_ref()?.first.as_ref()?.weapon_model
    }

    /// Keep the mounted surface through the lowering blend. The menu-style
    /// scope state clears as soon as the aim control is released.
    pub(crate) fn aimed_lens_model(&self) -> Option<Entity> {
        let rig = self.body.as_ref()?.first.as_ref()?;
        if !rig.use_lens || self.motion.sights_share <= 0.0 {
            return None;
        }
        self.held_model(self.motion.weapon?)
    }

    /// Only the currently equipped first-person rig can supply the live mount.
    pub(crate) fn sighting_node(&self, weapon: FormId) -> Option<Entity> {
        self.held_model(weapon)?;
        let rig = self.body.as_ref()?.first.as_ref()?;
        if nvf_play::tweaks::SECOND_SIGHT.load(std::sync::atomic::Ordering::Relaxed) {
            rig.sighting2_entity.or(rig.sighting_entity)
        } else {
            rig.sighting_entity
        }
    }
}

impl PlayerBody {
    /// [design: show_rigs] Add-ons follow the part at their attachment, with the body
    /// as the fallback for an attachment outside the known skeleton.
    pub(crate) fn effect_part(&self, attachment: Entity) -> EffectPart {
        let Some(rig) = self.body.as_ref().map(|b| &b.third) else { return EffectPart::Body };
        if let Some(d) = rig.drawn.iter().find(|d| d.entity == attachment) {
            return if d.head { EffectPart::Head } else if d.arm { EffectPart::Arms } else { EffectPart::Body };
        }
        rig.animator.nodes.iter().position(|e| *e == attachment).map_or(EffectPart::Body, |i| effect_bone_part(&rig.animator.skel, i))
    }

    /// [design: show_rigs] The camera's current decision, including the headless body.
    pub(crate) fn sees_effect(&self, part: EffectPart) -> bool {
        self.body.as_ref().and_then(|b| b.third.seen).is_some_and(|s| s.effect_part(part))
    }

    /// The landing clip after a jump or fall is playing (GetAnimAction 12, `anim_state`).
    pub fn landing(&self) -> bool {
        self.body.as_ref().is_some_and(|b| b.third.animator.layers.iter().any(|l| l.tag == TAG_LAND && !l.finished()))
    }

    /// The rigs built with their animators and any held weapon's own idle/free material
    /// clip + elapsed clock (`actor_materials::pose_player`) [design].
    pub(crate) fn material_rigs(&self) -> Vec<MaterialRig<'_>> {
        let Some(b) = self.body.as_ref() else { return Vec::new() };
        fn one(r: &Rig) -> MaterialRig<'_> {
            MaterialRig {
                root: r.root,
                animator: &r.animator,
                weapon_materials: r.weapon_materials.as_ref().map(|(c, t)| (c.as_ref(), *t)),
            }
        }
        std::iter::once(one(&b.third)).chain(b.first.as_ref().map(one)).collect()
    }

    #[cfg(test)]
    pub(crate) fn set_weapon_materials(&mut self, first_person: bool, clip: Option<(Arc<Clip>, f32)>) {
        if let Some(b) = self.body.as_mut() {
            if first_person {
                if let Some(f) = b.first.as_mut() {
                    f.weapon_materials = clip;
                }
            } else {
                b.third.weapon_materials = clip;
            }
        }
    }

    /// Whether the first-person rig is drawn (`pipboy_arm.rs`).
    pub fn first_person_drawn(&self) -> bool {
        self.body.as_ref().and_then(|b| b.first.as_ref()).is_some_and(|f| f.shown == Some(true))
    }

    /// The device clip's sampled time after posing the first-person rig [design].
    pub(crate) fn pipboy_clip_time(&self) -> Option<(&str, f32)> {
        self.body.as_ref()?.first.as_ref()?.pipboy_clip_time()
    }

    /// The active clip for the player's selected view, for animation queries.
    pub fn active_clip(&self, first_person: bool) -> Option<(&str, &Arc<Clip>)> {
        let b = self.body.as_ref()?;
        let rig = if first_person { b.first.as_ref().unwrap_or(&b.third) } else { &b.third };
        rig.active_clip.as_ref().map(|(p, c)| (p.as_str(), c))
    }

    /// The real arms rig available for hidden draws [design: pipboy_arm.rs].
    pub fn first_person_root(&self) -> Option<Entity> {
        self.body.as_ref()?.first.as_ref().map(|f| f.root)
    }
    /// A tried-and-missing native raise clip cannot support direct manipulation.
    /// Unknown still uses the ordinary rig.clip load/female-to-male fallback.
    #[cfg(any(target_os = "android", test))]
    pub fn pipboy_clip_missing(&self) -> bool {
        self.body.as_ref().and_then(|body| body.first.as_ref()
            .and_then(|rig|rig.clips.get(&ClipKey::PipBoy(body.female))))
            .is_some_and(Option::is_none)
    }

    pub(crate) fn third_person_root(&self) -> Option<Entity> {
        Some(self.body.as_ref()?.third.root)
    }

    /// The root entities of the rigs built (the body's, then the arms rig's).
    pub fn roots(&self) -> Vec<Entity> {
        let Some(b) = self.body.as_ref() else { return Vec::new() };
        std::iter::once(b.third.root).chain(b.first.as_ref().map(|f| f.root)).collect()
    }

    /// Whether the body drawn is a woman's; `None` without a body.
    pub fn female(&self) -> Option<bool> {
        self.body.as_ref().map(|b| b.female)
    }

    /// The third-person head's eye this frame, game space, while the view is from
    /// outside (the flashlight follows it, `flashlight.rs`); `None` in first person or
    /// without a body.
    pub fn head_eye(&self) -> Option<[f32; 3]> {
        self.head_eye
    }

    /// Muzzle position and barrel forward unit vector (game space) of the weapon in hand
    /// in the rig in view, for weapon-attached flashlight alignment (`flashlight.rs`).
    pub fn weapon_aim(&self) -> Option<([f32; 3], [f32; 3])> {
        self.weapon_aim
    }

    #[cfg(test)]
    pub(crate) fn set_weapon_aim_for_test(&mut self, aim: Option<([f32; 3], [f32; 3])>) {
        self.weapon_aim = aim;
    }

    #[cfg(test)]
    pub(crate) fn for_extra_camera_test(third_root: Entity, first_root: Entity, first_drawn: bool) -> Self {
        let skel = Arc::new(PreparedSkeleton::default());
        let make_rig = |root: Entity, view: View, shown: Option<bool>| Rig {
            view, root, lens: None, folder: String::new(), skeleton: String::new(),
            animator: Animator::new(skel.clone(), vec![root], None),
            clips: HashMap::new(), clip_info_by_path: HashMap::new(), variants: HashMap::new(), overrides: Arc::default(), active_clip: None, pipboy_clip: None, head: None,
            eye_local: Vec3::ZERO, looking: None, camera: None, script_turn: None, posed_root: None,
            script_used: None, translate: None, weapon_node: None, weapon_parent: None, holstered_weapon: None, furniture_logged: None, idle_weapon_logged: None, attached: None,
            weapon_model: None, weapon_emitter: None, weapon_materials: None, weapon_parts: Vec::new(), idle_logged: false, crouch_kept: false,
            sights_turned: None, muzzle: None, muzzle_entity: None, casing: None, casing_entity: None,
            sighting: None, sighting_entity: None, scope_eye: None, use_lens: false, no_first_person_is: false, sight_relief: None, sights_line: SightsLine::default(), drawn: Vec::new(),
            spawned_forms: Vec::new(), shown, seen: None, furniture: None, furniture_over: None,
            since_attack: f32::INFINITY, attack_loop: None, wound_up: None, wound_hit: None,
            sighting2: None, sighting2_entity: None, attack_eject: None, ejected: false, carry: None,
        };
        Self {
            body: Some(Body {
                worn: Vec::new(), biped_models: Default::default(), look: None, change: fnv_actor::Change::default(),
                first_person_body: false, female: false, scale: 1.0,
                third: make_rig(third_root, View::Third, Some(!first_drawn)),
                first: Some(make_rig(first_root, View::First, Some(first_drawn))),
                first_addons: Vec::new(),
            }),
            ..Default::default()
        }
    }

    /// The entity of the muzzle node (`ProjectileNode`) of the weapon in hand, in the
    /// rig in view; `None` without a body, a weapon in hand or such a node.
    pub fn muzzle_entity(&self) -> Option<Entity> {
        self.muzzle_entity
    }

    /// The entity of the `ShellCasingNode` of the weapon in hand, in the rig in view, as
    /// [`Self::muzzle_entity`]: where a casing is seen to leave (`shot_fx.rs`).
    pub fn casing_entity(&self) -> Option<Entity> {
        self.casing_entity
    }

    /// The armour the drawn body wears (none before it is built).
    pub fn worn(&self) -> &[FormId] {
        self.body.as_ref().map_or(&[], |b| &b.worn)
    }

    /// The third-person rig as an actor's rig of the player's reference, for its ragdoll
    /// (`death_cam.rs`): its root entity and the rig.
    pub fn third_rig(&self) -> Option<(Entity, crate::limbs::ActorRig)> {
        self.script_rig(false)
    }

    /// Where a player rig's root was posed this frame, before the first-person lens
    /// (`Rig::posed_root`): the rig's place in the world, as the scripts' world
    /// positions take it (`nif_mirror`).
    pub fn posed_root(&self, first_person: bool) -> Option<Transform> {
        let body = self.body.as_ref()?;
        if first_person { body.first.as_ref()?.posed_root } else { body.third.posed_root }
    }

    /// Each built player rig separately, including a hidden rig, for script model
    /// selection. Its names and entities must stay with the same model (#2387).
    /// Whether the first-person rig was built: `None` while no body was built yet (its
    /// files still being read, or the world not there yet), `Some(false)` when the body
    /// failed or was built without a first-person rig. What waits for the player's
    /// first-person model ends on this, not on a frame count (#7900).
    pub fn first_person_built(&self) -> Option<bool> {
        match &self.body {
            Some(b) => Some(b.first.is_some()),
            None if self.failed.is_some() => Some(false),
            None => None,
        }
    }

    pub fn script_rig(&self, first_person: bool) -> Option<(Entity, crate::limbs::ActorRig)> {
        let body = self.body.as_ref()?;
        let r = if first_person { body.first.as_ref()? } else { &body.third };
        let rig = crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0,
            base: FormId::PLAYER_BASE.0,
            body: FormId::PLAYER_BASE.0,
            skeleton: r.skeleton.clone(),
            skel: r.animator.skel.clone(),
            nodes: r.animator.nodes.clone(),
            base_scale: 1.0,
        };
        Some((r.root, rig))
    }

    /// Borrowed view of a built player rig `(root, skel, nodes)` without cloning
    /// `ActorRig` per frame, for `nif_mirror`'s per-frame index [design].
    pub(crate) fn script_rig_ref(
        &self,
        first_person: bool,
    ) -> Option<(Entity, &Arc<nvf_assets::actor::PreparedSkeleton>, &[Entity])> {
        let body = self.body.as_ref()?;
        let r = if first_person { body.first.as_ref()? } else { &body.third };
        Some((r.root, &r.animator.skel, &r.animator.nodes))
    }

    /// Both player rig animators `(first, third)` and whether the first-person rig is
    /// currently shown, for KF `ScriptLine:` text-key dispatch (`anim_sounds.rs`) [design].
    pub(crate) fn script_animators(&self) -> (Option<&Animator>, Option<&Animator>, bool) {
        let Some(b) = self.body.as_ref() else { return (None, None, false) };
        let first_shown = b.first.as_ref().is_some_and(|f| f.shown == Some(true));
        (b.first.as_ref().map(|f| &f.animator), Some(&b.third.animator), first_shown)
    }

    /// Authored CPU-only rigs for the real scene-mirror pipeline controls. This
    /// bypasses asset loading, not script_rig/root/name/publication or edit dispatch.
    #[cfg(test)]
    pub(crate) fn synthetic_script_models(
        third: (Entity, crate::limbs::ActorRig),
        first: Option<(Entity, crate::limbs::ActorRig)>,
    ) -> Self {
        fn rig((root, actor): (Entity, crate::limbs::ActorRig), view: View) -> Rig {
            Rig {
                view, root, lens: None, folder: String::new(), skeleton: actor.skeleton,
                animator: Animator::new(actor.skel, actor.nodes, None),
                clips: HashMap::new(), clip_info_by_path: HashMap::new(), variants: HashMap::new(), overrides: Arc::default(), active_clip: None, pipboy_clip: None, head: None,
                eye_local: Vec3::ZERO, looking: None, camera: None, script_turn: None, posed_root: None, script_used: None, translate: None,
                weapon_node: None, weapon_parent: None, holstered_weapon: None, furniture_logged: None, idle_weapon_logged: None, attached: None,
                weapon_model: None, weapon_emitter: None, weapon_materials: None, weapon_parts: Vec::new(),
                idle_logged: false, crouch_kept: false, sights_turned: None, muzzle: None, muzzle_entity: None,
                casing: None, casing_entity: None, sighting: None, sighting_entity: None, scope_eye: None, sight_relief: None, sights_line: SightsLine::default(),
                use_lens: false, no_first_person_is: false, drawn: Vec::new(), spawned_forms: Vec::new(), shown: Some(false), seen: None,
                furniture: None, furniture_over: None, since_attack: f32::INFINITY, attack_loop: None,
                wound_up: None, wound_hit: None, sighting2: None, sighting2_entity: None, attack_eject: None, ejected: false, carry: None,
            }
        }
        Self {
            body: Some(Body {
                worn: Vec::new(), biped_models: Default::default(), look: None, change: fnv_actor::Change::default(),
                first_person_body: false, female: false, scale: 1.0, third: rig(third, View::Third),
                first: first.map(|r| rig(r, View::First)),
                first_addons: Vec::new(),
            }),
            ..Self::default()
        }
    }

    /// Mutate one player rig node mapping in place (preserving the `Vec` allocation
    /// address and length) to test `nif_mirror`'s rig-identity cache invalidation.
    #[cfg(test)]
    pub(crate) fn set_test_rig_node(&mut self, first_person: bool, index: usize, entity: Entity) {
        let body = self.body.as_mut().expect("synthetic player body");
        let r = if first_person { body.first.as_mut().expect("first-person rig") } else { &mut body.third };
        r.animator.nodes[index] = entity;
    }

    /// Build the actual player rigs through the owning resolver/asset path for
    /// dialogue-provider controls; no ready state or private worn vector is seeded.
    #[cfg(test)]
    pub(crate) fn dialogue_fixture_body(
        commands: &mut Commands, parent: Entity, world: &ActorWorld, ctx: &mut ActorCtx,
        worn: &[FormId], look: Option<&fnv_actor::Look>,
    ) -> Result<Self, String> {
        Ok(Self { body: Some(build(commands, parent, world, ctx, worn, look, Default::default(), false)?), ..Self::default() })
    }

    /// The clips heard (`anim_sounds.rs`): the animator of the rig in view (the
    /// first-person rig while it is shown, else the body), whether that is the
    /// first-person rig, and the armour worn.
    pub fn heard(&self) -> Option<(&Animator, bool, &[FormId])> {
        let b = self.body.as_ref()?;
        match b.first.as_ref().filter(|f| f.shown == Some(true)) {
            Some(f) => Some((&f.animator, true, &b.worn)),
            None => Some((&b.third.animator, false, &b.worn)),
        }
    }

    /// The active render layer for entities attached to the player's third-person rig
    /// (`BODY_LAYER` when the third-person body is seen by the camera or before the first
    /// `show_rigs` pass; `SHADOW_LAYER` while hidden in first person) [design].
    pub fn third_person_layer(&self) -> RenderLayers {
        let on = self.body.as_ref().and_then(|b| b.third.seen).is_none_or(|s| s.body);
        Seen::layer(on)
    }
}

/// Seconds the first-person arms take to ease onto a looping clip again after its seam
/// (95%) [design: the owner's sixth playtest, 2026-11-14, the idle's
/// hitch every 2.5 s].
const SEAM_SECONDS: f32 = 0.3;
/// With movement inertia, the share of a draw's or a holster's time (along its settling
/// curve) after which its clip hands the arms over to what follows (`pose_rig`).
const EQUIP_HANDOVER_FROM: f32 = 0.35;

/// How far a draw's or a holster's clip has handed the arms over (0–1) at `x`, the share of
/// its time: from [`EQUIP_HANDOVER_FROM`] on, by a curve that starts with no speed and no
/// pull, is quickest a little before the middle and tapers off over its last part, coming
/// to rest with no speed, pull or jerk left (its speed goes as `u³(1 − u)⁴`: the integral
/// `70u⁴ − 224u⁵ + 280u⁶ − 160u⁷ + 35u⁸`) [design: the owner, 2026-11-16: "make the last
/// 25% of the equip and holster animations smoother without changing their timing"]. With
/// `6u⁵ − 15u⁴ + 10u³` the hand-over came into the last quarter at nine tenths of its top
/// speed with 29 % still to go and braked all of it there (the 10mm pistol's put-away, 105
/// units/s to none in 0.16 s); now 15 % is left, braked over the whole quarter.
fn handover_share(x: f32) -> f32 {
    let u = ((x - EQUIP_HANDOVER_FROM) / (1.0 - EQUIP_HANDOVER_FROM)).clamp(0.0, 1.0);
    if u < 0.5 {
        u * u * u * u * (70.0 + u * (-224.0 + u * (280.0 + u * (-160.0 + u * 35.0))))
    } else {
        // The same from its end, where the expanded form loses its last digits in f32 (it
        // stepped back by a thousandth): what is left is `v⁵(v³ + 8uv² + 28u²v + 56u³)`.
        let v = 1.0 - u;
        1.0 - v * v * v * v * v * (v * v * v + 8.0 * u * v * v + 28.0 * u * u * v + 56.0 * u * u * u)
    }
}

/// The share of a draw's or a holster's time from which [`equip_curve`] leaves the settling
/// curve for its own end.
const EQUIP_TAIL_FROM: f32 = 0.75;

/// How far a draw or a holster has got (0–1) at `x`, the share of its time, with movement
/// inertia: the settling curve, its last quarter a quintic that carries on from it (place,
/// speed and pull alike) and comes to rest with no speed and no pull left [design: the owner,
/// 2026-11-16: "make the last 25% of the equip and holster animations smoother without
/// changing their timing"]. The settling curve stops with the arms still braking (its pull
/// at the end is 0.8 of a draw a time², the speed dropping to nothing at an angle); this end
/// eases out of the braking too. Same time, still only rising.
fn equip_curve(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= EQUIP_TAIL_FROM {
        return nvf_play::ease::settle(x);
    }
    let h = 1.0 - EQUIP_TAIL_FROM;
    let (p0, v, a) = nvf_assets::anim_blend::settle_slopes(EQUIP_TAIL_FROM);
    // The quintic in s (0–1 over the tail) with p(0), p'(0), p''(0) the curve's and p(1) = 1,
    // p'(1) = p''(1) = 0.
    let (v0, a0, d) = (v * h, a * h * h, 1.0 - p0);
    let c3 = 10.0 * d - 6.0 * v0 - 1.5 * a0;
    let c4 = -15.0 * d + 8.0 * v0 + 1.5 * a0;
    let c5 = 6.0 * d - 3.0 * v0 - 0.5 * a0;
    let s = (x - EQUIP_TAIL_FROM) / h;
    p0 + s * (v0 + s * (0.5 * a0 + s * (c3 + s * (c4 + s * c5))))
}

/// The `x` at which [`equip_curve`] is `y` (by halving; it only rises).
fn equip_curve_inv(y: f32) -> f32 {
    let y = y.clamp(0.0, 1.0);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        if equip_curve(mid) < y {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Test aid `NVF_PLAY_TEST_MOTION_TRACE=<file>`: one CSV line a frame of the first-person
/// motion, for finding hitches and two-step moves by numbers: time, frame time, view
/// heading and pitch, the eye (game space), the right hand from the camera node in the
/// arms rig's model space and its turn from the camera node's (scaled axis; the clips'
/// turn (yaw, pitch, roll), the true iron sights' share, aiming, falling, sneaking, the
/// ground speed and a weapon out; at the end the true iron sights' turn of the arms and,
/// while a clip moves the gun, how far off the held gun's they are ([`SightsLine`]), and
/// the right elbow from the camera node.
#[derive(Default)]
struct MotionTrace {
    file: Option<std::io::BufWriter<std::fs::File>>,
    /// Beside it (`<file>.layers`): the first-person rig's layers each frame (tag, shown
    /// fade, weight, time / length, rate; `<` leaving), the hands' phase and time and
    /// `seam` where the pose eased across a jump, for telling which clip a hitch in the
    /// trace comes from.
    layers: Option<std::io::BufWriter<std::fs::File>>,
    tried: bool,
}

impl MotionTrace {
    fn wanted(&mut self) -> bool {
        if !self.tried {
            self.tried = true;
            if let Ok(path) = std::env::var("NVF_PLAY_TEST_MOTION_TRACE") {
                match std::fs::File::create(&path) {
                    Ok(f) => {
                        let mut w = std::io::BufWriter::new(f);
                        let _ = std::io::Write::write_all(&mut w, b"t,dt,heading,pitch,eye_x,eye_y,eye_z,hand_x,hand_y,hand_z,hand_rx,hand_ry,hand_rz,sway_x,sway_y,sway_z,sway_yaw,sway_pitch,sway_roll,sights,aiming,falling,sneaking,speed,drawn,feet_z,airborne,lhand_x,lhand_y,lhand_z,lens,rgrip_x,rgrip_y,rgrip_z,rgrip_turn,lgrip_x,lgrip_y,lgrip_z,sights_turn,gun_off_hold,arms_off_hold,relbow_x,relbow_y,relbow_z\n");
                        info!("motion trace: writing {path}");
                        self.file = Some(w);
                        self.layers = std::fs::File::create(format!("{path}.layers")).ok().map(std::io::BufWriter::new);
                    }
                    Err(e) => warn!("NVF_PLAY_TEST_MOTION_TRACE: {path}: {e}"),
                }
            }
        }
        self.file.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    fn write(&mut self, t: f64, dt: f32, player: &Player, eye: Option<Vec3>, hand: Option<(Vec3, Vec3)>, sway: SwayPose, flags: (f32, bool, bool, bool, f32, bool), airborne: f32, left: Option<Vec3>, lens: f32, grips: Option<(Vec3, f32, Vec3)>, line: SightsLine, elbow: Option<Vec3>) {
        let Some(w) = self.file.as_mut() else { return };
        let e = eye.unwrap_or(Vec3::NAN);
        let (h, r) = hand.unwrap_or((Vec3::NAN, Vec3::NAN));
        let l = left.unwrap_or(Vec3::NAN);
        let (rg, rt, lg) = grips.unwrap_or((Vec3::NAN, f32::NAN, Vec3::NAN));
        let el = elbow.unwrap_or(Vec3::NAN);
        let (yaw, pitch, roll) = sway.rotation.to_euler(EulerRot::ZXY);
        let (sights, aiming, falling, sneaking, speed, drawn) = flags;
        let b = |v: bool| u8::from(v);
        let line = format!(
            "{t:.5},{dt:.5},{:.5},{:.5},{:.3},{:.3},{:.3},{:.4},{:.4},{:.4},{:.6},{:.6},{:.6},{:.4},{:.4},{:.4},{yaw:.5},{pitch:.5},{roll:.5},{sights:.4},{},{},{},{speed:.1},{},{:.3},{airborne:.3},{:.4},{:.4},{:.4},{lens:.5},{:.3},{:.3},{:.3},{rt:.2},{:.3},{:.3},{:.3},{:.2},{:.2},{:.2},{:.3},{:.3},{:.3}\n",
            player.heading, player.pitch, e.x, e.y, e.z, h.x, h.y, h.z, r.x, r.y, r.z, sway.offset.x, sway.offset.y, sway.offset.z, b(aiming), b(falling), b(sneaking), b(drawn), player.feet[2], l.x, l.y, l.z, rg.x, rg.y, rg.z, lg.x, lg.y, lg.z, line.turn, line.gun_off_hold, line.arms_off_hold, el.x, el.y, el.z
        );
        let _ = std::io::Write::write_all(w, line.as_bytes());
    }

    /// One line of the layers' file (`layers`).
    fn write_layers(&mut self, t: f64, hands: &WeaponHands, animator: Option<&Animator>) {
        let Some(w) = self.layers.as_mut() else { return };
        let mut line = format!("{t:.5} {:?} {:.4}{}", hands.phase, hands.time, if animator.is_some_and(|a| a.seamed) { " seam" } else { "" });
        for l in animator.map(|a| a.layers.as_slice()).unwrap_or_default() {
            let len = l.clip.length().max(1e-6);
            line += &format!(" | {}{} e{:.4} w{:.3} x{:.4} r{:.3}", if l.is_leaving() { "<" } else { "" }, l.tag, l.shown_ease(), l.weight, l.time / len, l.rate);
        }
        line.push('\n');
        let _ = std::io::Write::write_all(w, line.as_bytes());
    }
}

/// Blows the player took since the body was last posed, as one punch (view frame: x
/// right, y ahead, z up): the arms and the camera's place jolt and settle on their springs
/// (`view_sway.rs`, `head_bob.rs`) [design: the owner, 2026-11-14, "damage screenshake";
/// the camera's rotation is never shaken].
#[derive(Resource, Default)]
struct PlayerBlows {
    punch: Vec3,
    count: u32,
}

/// A blow of `share` (the part of the player's health it took) as a punch: down and back,
/// a little aside by turns.
fn blow_punch(share: f32, n: u32) -> Vec3 {
    let strength = 0.6 + 1.4 * (share.max(0.0) * 4.0).min(1.0);
    let side = if n.is_multiple_of(2) { 1.0 } else { -1.0 } * (0.3 + 0.2 * ((n as f32 * 7.31).sin()).abs());
    Vec3::new(side, -0.4, -1.0) * strength
}

fn collect_blows(mut hits: MessageReader<nvf_play::combat::ActorHit>, mut blows: ResMut<PlayerBlows>) {
    for h in hits.read().filter(|h| h.form_id == FormId::PLAYER_REF.0 && h.share > 0.0) {
        blows.count = blows.count.wrapping_add(1);
        let p = blow_punch(h.share, blows.count);
        blows.punch += p;
    }
}

/// The footfalls of the body in view since it was last posed, for the third-person body
/// motion's bob: `anim_sounds.rs` hears the clips' keys after the body is posed, so a step
/// reaches the motion the frame after (`anim_sounds::PlayerFootstep`).
fn collect_footsteps(mut steps: MessageReader<crate::anim_sounds::PlayerFootstep>, mut body: ResMut<PlayerBody>) {
    if steps.read().count() > 0 {
        body.motion.third_step = true;
    }
}

#[path = "player_sequence_pose_aid.rs"]
mod sequence_pose_aid;

#[path = "player_body/mirror_legs.rs"]
mod mirror_legs;
#[path = "player_body/sights_shot.rs"]
mod sights_shot;
#[path = "player_body/vats_aim.rs"]
mod vats_aim;

pub struct PlayerBodyPlugin {
    /// `--first-person-body`.
    pub first_person_body: bool,
    /// Not `--no-weapon-sway`.
    pub weapon_sway: bool,
    /// Not `--no-head-bob`.
    pub head_bob: bool,
    /// Not `--no-weapon-lower`.
    pub weapon_lower: bool,
    /// Not `--no-true-iron-sights`.
    pub true_iron_sights: bool,
    /// `--third-person-motion`.
    pub third_motion: bool,
}

/// The Tweaks tab's key turns true iron sights on and off [design: docs/design/tweaks.md].
fn toggle_iron_sights(input: nvf_play::bindings::ControlInput, mut body: ResMut<PlayerBody>) {
    if !input.suppressed() && input.just_pressed(nvf_play::bindings::Control::ToggleIronSights) {
        body.true_iron_sights = !body.true_iron_sights;
        info!("player body: true iron sights {} (key)", if body.true_iron_sights { "on" } else { "off" });
    }
}

impl Plugin for PlayerBodyPlugin {
    fn build(&self, app: &mut App) {
        crate::idles::install_inspect_cancellation(app);
        crate::idles::install_activate_idle_hold(app);
        // Furniture (`furniture.rs`) says what the body plays before it is posed.
        app.insert_resource(PlayerBody { first_person_body: self.first_person_body, weapon_sway: self.weapon_sway, head_bob: self.head_bob, weapon_lower: self.weapon_lower, true_iron_sights: self.true_iron_sights, third_motion: ThirdMotionSettings { on: self.third_motion, ..default() }, ..default() })
            .init_resource::<crate::furniture::BodyOverride>()
            .init_resource::<crate::furniture::PlayerUse>()
            .init_resource::<crate::weapon_lower::Ahead>()
            .init_resource::<WarmPose>()
            .init_resource::<PlayerBlows>()
            .add_message::<crate::anim_sounds::PlayerFootstep>()
            .add_systems(Update, (collect_blows, collect_footsteps).in_set(nvf_play::player::BodySet).before(drive_body))
            .init_resource::<crate::script_sequences::PlayerSequences>()
            .add_systems(Update, (restore_warm_pose, crate::furniture::drive_player, ensure_body, crate::weapon_lower::sense, apply_anim_overrides, sync_runtime_extra, crate::script_sequences::prepare, sense_dialogue_zoom, drive_body, sync_third_layers, drive_weapon_emitters, shade_light, draw_warm_pose).chain().in_set(nvf_play::player::BodySet))
            .add_systems(Update, toggle_iron_sights)
            .add_systems(PostUpdate, sync_dialogue_rig_visibility.before(VisibilitySystems::VisibilityPropagate))
            .add_systems(PostUpdate, sync_hidden_biped_slots.after(crate::nif_mirror::MirrorSystems).before(VisibilitySystems::VisibilityPropagate))
            .add_systems(
                PostUpdate,
                sync_codemod_body_visibility_mask
                    .after(sync_dialogue_rig_visibility)
                    .after(sync_hidden_biped_slots)
                    .before(VisibilitySystems::VisibilityPropagate),
            )
            .add_systems(PostUpdate, follow_script_nodes.after(crate::nif_mirror::MirrorSystems).before(bevy::transform::TransformSystems::Propagate))
            .add_systems(PostUpdate, near_shade_casters.after(bevy::light::SimulationLightSystems::CheckLightVisibility))
            .add_systems(PostUpdate, sequence_pose_aid::observe.after(bevy::transform::TransformSystems::Propagate))
            .add_systems(Last, report);
    }
}

/// [design: this file] Only ECS transforms/visibility are borrowed for a render frame.
#[derive(Resource, Default)]
struct WarmPose {
    transforms: Vec<(Entity, Transform)>,
    visibility: Option<(Entity, Visibility)>,
}

/// [design: this file] Marks only culling overrides inserted by the warm-up.
#[derive(Component)]
struct WarmUnculled;

fn restore_warm_pose(
    mut commands: Commands,
    mut pip: ResMut<nvf_play::pipboy::PipBoy>,
    mut saved: ResMut<WarmPose>,
    mut transforms: Query<&mut Transform>,
    mut visibility: Query<&mut Visibility>,
    unculled: Query<Entity, With<WarmUnculled>>,
) {
    for (e, before) in saved.transforms.drain(..) {
        if let Ok(mut t) = transforms.get_mut(e) {
            *t = before;
        }
    }
    if let Some((e, before)) = saved.visibility.take() {
        if let Ok(mut v) = visibility.get_mut(e) {
            *v = before;
        }
    }
    // [design: #2862] Keep WarmUnculled/NoFrustumCulling across consecutive warm frames.
    // Removing via Commands here while draw_warm_pose checks Has<NoFrustumCulling> later
    // in the same chain leaves the deferred removal pending, which stripped culling off
    // every alternating warm frame while the rig stood behind the camera.
    if pip.warm_clip().is_none() {
        for e in &unculled {
            commands.entity(e).remove::<(NoFrustumCulling, WarmUnculled)>();
        }
    }
    pip.pose_hidden = false;
}

/// [design: this file] Pose after the normal body has supplied the eye, view and weapon
/// state. Restore animator locals/layers immediately; restore ECS transforms before the
/// next body tick, even if the body then returns early (death, furniture, a missing rig).
#[allow(clippy::too_many_arguments)]
fn draw_warm_pose(
    mut commands: Commands,
    mut pip: ResMut<nvf_play::pipboy::PipBoy>,
    mut state: ResMut<PlayerBody>,
    mut saved: ResMut<WarmPose>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    mut transforms: Query<&mut Transform>,
    mut visibility: Query<&mut Visibility>,
    children: Query<&Children>,
    mut meshes: Query<(Has<NoFrustumCulling>, &mut Mesh3d)>,
    unculled: Query<Entity, With<WarmUnculled>>,
    cameras: Query<(&GlobalTransform, &Projection), With<nvf_play::PlayerCamera>>,
    sizing: Option<Res<nvf_play::pipboy::touch_presentation::PipBoySize>>,
) {
    let clear_unculled = |commands: &mut Commands| {
        for e in &unculled {
            commands.entity(e).remove::<(NoFrustumCulling, WarmUnculled)>();
        }
    };
    let Some(t) = pip.warm_clip() else {
        clear_unculled(&mut commands);
        return;
    };
    let Ok((cam, projection)) = cameras.single() else {
        clear_unculled(&mut commands);
        return;
    };
    // [design: world.rs::setup_root] The rig's parent is in game space, the camera is not.
    let eye = crate::world::bevy_to_game(cam.translation());
    let forward = crate::world::bevy_to_game(cam.forward().as_vec3());
    let Some(body) = state.body.as_mut() else {
        clear_unculled(&mut commands);
        return;
    };
    let female = body.female;
    let Some(rig) = body.first.as_mut() else {
        clear_unculled(&mut commands);
        return;
    };
    let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
    let Some(clip) = rig.clip(&mut ctx, ClipKey::PipBoy(female)) else {
        clear_unculled(&mut commands);
        return;
    };
    let next_timing = pipboy_clip_timing(&clip.clip);
    if pip.timing != next_timing {
        info!("pipboy: clip timing raise {:.3} s, lower {:.3} s ({})", next_timing.raise_seconds, next_timing.lower_seconds, clip.path);
        pip.timing = next_timing;
    }
    // [design: this file] Capture descendants, including extra weapon nodes and the lens.
    let outer = rig.lens.map_or(rig.root, |l| l[0]);
    for e in std::iter::once(outer).chain(children.iter_descendants(outer)) {
        if let Ok(before) = transforms.get(e) {
            saved.transforms.push((e, *before));
        }
        if let Ok((unculled, mut mesh)) = meshes.get_mut(e) {
            // [design: #1803] Rebuild retained colour bins after borrowing visibility
            // and swapping materials, including retries delayed by an upload.
            mesh.set_changed();
            if !unculled {
                commands.entity(e).insert((NoFrustumCulling, WarmUnculled));
            }
        }
    }
    if let Ok(mut v) = visibility.get_mut(rig.root) {
        saved.visibility = Some((rig.root, *v));
        *v = Visibility::Inherited;
    }
    let a = &mut rig.animator;
    let layers = a.layers.clone();
    let locals = a.locals.clone();
    a.begin();
    let i = a.want(&clip.clip, TAG_PIPBOY, 1.0, Mode::Once, 0.0);
    a.layers[i].time = pipboy_clip_at(&clip.clip, t);
    a.layers[i].ease = 1.0;
    a.end();
    a.pose_unsmoothed();
    a.apply(&mut transforms);
    a.layers = layers;
    a.locals = locals;
    // [design: this file] Covered draws use the normal lens. The backstop also places
    // the rig behind the camera, so FOV/aspect cannot expose any of the down pose.
    let covered = pip.warming.as_ref().is_some_and(|w| w.covered);
    if !covered {
        if let Ok(mut root) = transforms.get_mut(outer) {
            root.translation = eye - forward * 10_000.0;
        }
    } else if let (Some([_, inner]), Projection::Perspective(p)) = (rig.lens, projection) {
        if let Ok(mut lens) = transforms.get_mut(inner) {
            let k = arms_magnification(p.fov, sizing.as_deref().map_or(PIPBOY_FOV, |s| s.device_fov(PIPBOY_FOV)));
            lens.scale = Vec3::new(k, 1.0, k);
        }
    }
    pip.warming.as_mut().expect("warm pose").drawn = true;
    pip.pose_hidden = true;
}

/// The body's falls at exit (smoke tests read it).
fn report(mut exit: MessageReader<AppExit>, body: Res<PlayerBody>) {
    if exit.read().next().is_some() {
        let m = &body.motion;
        info!("player body summary: {} falls (the jump loop), {} landings", m.falls, m.landings);
        info!("player first-person steps summary: {}", m.steps.summary());
        info!(
            "player body summary: weapon sway {}, most turn lag {:.2} degrees sideways and {:.2} up or down, deepest bob {:.2} units, deepest jump or landing dip {:.2} units, weapon weight {}",
            if body.weapon_sway { "on" } else { "off" },
            m.sway.peak_lag.x.to_degrees(),
            m.sway.peak_lag.y.to_degrees(),
            m.sway.peak_dip,
            m.sway.peak_lift_dip.max(0.0) + 0.0,
            if body.weapon_sway { "on" } else { "off" }
        );
        let (head, pivot) = m.head.pivot_rms();
        info!("player body summary: head bob {}, deepest first-person dip {:.2} units; third-person pivot over {} frames moved {pivot:.3} units a frame (rms) against the head's {head:.3}, pivot/head {:.2}", if body.head_bob { "on" } else { "off" }, m.head.peak_dip, m.head.frames, pivot / head.max(1e-3));
        info!("player body summary: head inertia, deepest take-off or landing dip {:.2} units; breathing camera {}, highest rise {:.2} units", m.head.peak_land.max(0.0) + 0.0, if body.head_bob { "on" } else { "off" }, m.head.peak_breath.max(0.0) + 0.0);
        info!("player body summary: most gun recoil back {:.2} units, most out of breath {:.2}", m.sway.peak_recoil.max(0.0) + 0.0, m.head.peak_exertion);
        info!(
            "player body summary: off the clips' pose, the arms last moved by Weapon Inertia {}, the view by the head's springs (Camera Motion, Movement Inertia's landing dip) {}",
            m.moved_at[0].map_or("never".to_string(), |t| format!("at {t:.1} s")),
            m.moved_at[1].map_or("never".to_string(), |t| format!("at {t:.1} s"))
        );
        info!("player body summary: weapon lowering {}, lowered {} times, most {:.2}", if body.weapon_lower { "on" } else { "off" }, m.lower.times, m.lower.peak);
        info!(
            "player body summary: true iron sights {}; while a clip moved the gun down the sights it turned it up to {:.1} degrees off its hold, and the sights turned the arms up to {:.1} degrees off the held gun's line-up; the sights went up to {:.1} units aside of the held gun's line",
            if body.true_iron_sights { "on" } else { "off" },
            m.sights_peak[0],
            m.sights_peak[1],
            m.sights_peak[2]
        );
        if let Some(over) = m.crouched_jump.1 {
            info!("player body summary: through the crouched jumps the body's eyes stood at most {over:.1} units over the view's");
        }
        let p = m.third.peaks();
        if p.frames > 0 {
            info!(
                "third-person motion summary: {} frames, most lean {:.1} degrees, most diagonal {:.1} degrees, most turn sway {:.1} degrees, most lag {:.1} units, most camera offset {:.1} units, most head pitch {:.1} degrees, {} bobs, most head turn {:.1} degrees",
                p.frames, p.lean_deg, p.diagonal_deg, p.turn_sway_deg, p.lag_units, p.camera_units, p.head_pitch_deg, p.bobs, p.head_yaw_deg
            );
        }
        if p.accel_frames > 0 {
            info!(
                "detached camera lean summary: {} frames, most lean ahead {:.1} degrees, back {:.1} degrees, to the side {:.1} degrees, in all {:.1} degrees",
                p.accel_frames, p.accel_ahead_deg, p.accel_back_deg, p.accel_side_deg, p.total_lean_deg
            );
        }
    }
}

/// The player's equipped armour and weapon in the simulation, and the weapon's mods.
/// Equipped armour whose live session slot mask was zeroed (`SetEquipmentSlotsMask 0`, e.g.
/// Power Armor Pip-Boy hiding/holo-panel mods) is omitted from the rendered body while closed,
/// except pieces already drawn on the current body during `Phase::Lowering` so the dismissal
/// clip stays visible until it finishes [hypothesis].
fn equipped(sim: &SimState, world: &ActorWorld, keep_zero_slot: Option<&[FormId]>) -> (Vec<FormId>, Option<FormId>, u8) {
    let Some(inv) = sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()) else { return (Vec::new(), None, 0) };
    let eq = inv.equipped();
    let mut worn: Vec<FormId> = eq
        .iter()
        .copied()
        .filter(|id| {
            world.actors.armors.contains_key(id)
                && (sim.world.effective_slots(*id) != Some(0) || keep_zero_slot.is_some_and(|kept| kept.contains(id)))
        })
        .collect();
    let weapon = eq.iter().copied().find(|id| world.actors.weapons.contains_key(id));
    // A weapon with "Hide Backpack" goes with the armour: while it is equipped the body is
    // dressed without the pieces in the Backpack slot (`Resolver::resolve_wearing`).
    // So does one with armour addons of its own (WEAP BIPL: a hand-to-hand weapon's hand
    // model, `Resolver::resolve_wearing`), for the third-person body and, when the weapon
    // has no model of its own, the first-person arms ([`build`]).
    worn.extend(weapon.filter(|w| world.actors.weapons.get(w).is_some_and(|x| x.hide_backpack || !x.addons.is_empty())));
    (worn, weapon, weapon.map_or(0, |w| inv.equipped_mods(w)))
}

/// Snapshot of the equipped pieces whose effective model differs from the authored
/// one. The same snapshot is used as the rig key and by both appearance resolutions.
pub(crate) fn equipped_biped_models<'a>(
    actors: &fnv_actor::ActorForms,
    worn: &[FormId],
    overrides: impl Fn(FormId) -> [Option<&'a str>; 2],
) -> fnv_actor::resolve::BipedModels {
    let pieces = worn.iter().copied().flat_map(|id| {
        let addons = actors.armors.get(&id).map(|a| a.addons.as_slice())
            .or_else(|| actors.weapons.get(&id).map(|w| w.addons.as_slice()))
            .unwrap_or_default();
        std::iter::once(id).chain(addons.iter().copied())
    });
    pieces.filter_map(|id| {
        let armor = actors.armors.get(&id)?;
        let [male, female] = overrides(id);
        if male.is_none() && female.is_none() {
            return None;
        }
        let model = fnv_actor::resolve::mesh_path;
        let authored_male = armor.worn[0].as_deref();
        let authored_female = armor.worn[1].as_deref();
        let male = male.or(authored_male);
        let effective = [male, female.or(authored_female).or(male)].map(|path| path.map(model));
        let authored = [authored_male, authored_female.or(authored_male)].map(|path| path.map(model));
        (effective != authored).then_some((id, effective))
    }).collect()
}

#[cfg(test)]
#[path = "player_body/biped_model_path_tests.rs"]
mod biped_model_path_tests;

/// The centre of the eye parts in the head bone's space, from their meshes [observed:
/// the race's eye parts hang from `Bip01 Head` by `Prn`, actors.md §1.2].
fn eye_centre(skel: &PreparedSkeleton, head: usize, parts: &[&nvf_assets::actor::PreparedPart]) -> Option<Vec3> {
    let mut sum = Vec3::ZERO;
    let mut n = 0.0;
    for part in parts {
        let Some(&b) = skel.by_name.get(part.attach_bone()) else { continue };
        for s in &part.shapes {
            let Some(VertexAttributeValues::Float32x3(pos)) = s.cpu.attribute(Mesh::ATTRIBUTE_POSITION) else { continue };
            if pos.is_empty() {
                continue;
            }
            let c = pos.iter().fold(Vec3::ZERO, |a, p| a + Vec3::from_array(*p)) / pos.len() as f32;
            // Into the attachment bone's space, then the head's (normally the same bone).
            let local = rigid_local(skel, b, &part.root, &s.transform).transform_point3(c);
            let world = skel.bind_world[b].transform_point3(local);
            sum += skel.bind_world[head].inverse().transform_point3(world);
            n += 1.0;
        }
    }
    (n > 0.0).then(|| sum / n)
}

/// A point in front of the head when the eyes cannot be measured: 9 units forward and 7
/// up from the head bone at the bind pose [engineering choice].
fn default_eye(skel: &PreparedSkeleton, head: usize) -> Vec3 {
    let bind = skel.bind_world[head];
    let world = bind.translation + Vec3A::new(0.0, 9.0, 7.0);
    bind.inverse().transform_point3(world.into())
}

#[derive(Default)]
struct BodyRebuildState {
    last_look: f32,
    last_pipboy_resets: u64,
}

#[allow(clippy::too_many_arguments)]
fn ensure_body(
    mut commands: Commands,
    world: Option<Res<ActorWorld>>,
    sim: Res<SimState>,
    mut state: ResMut<PlayerBody>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    root: Query<Entity, With<WorldRoot>>,
    (parents, children): (Query<&ChildOf>, Query<&Children>),
    layered: Query<(), crate::place_layers::Layered>,
    (death, knock): (Res<crate::death_cam::DeathCam>, Res<crate::player_knockdown::PlayerKnockdown>),
    pip: Option<Res<nvf_play::pipboy::PipBoy>>,
    (mut script, real, mut rebuild): (Option<ResMut<nvf_play::script::ScriptState>>, Res<Time<Real>>, Local<BodyRebuildState>),
) {
    let (Some(world), Ok(world_root)) = (world, root.single()) else { return };
    // [design, #5771] A seamless door's crossing makes the other world root the current one
    // (world.rs `apply_place_swap`): the body goes under it, retagged for its place's slot.
    for top in state.body.iter().flat_map(|b| b.tops()) {
        if parents.get(top).is_ok_and(|p| p.parent() != world_root) {
            commands.entity(world_root).add_child(top);
            crate::place_layers::mark_retag(&mut commands, top, &children, &layered);
        }
    }
    let (update_3d, equip_mask, pipboy_reset) = match script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        Some(rt) => {
            let resets = rt.game.ui.pipboy_resets;
            let reset = resets > rebuild.last_pipboy_resets;
            rebuild.last_pipboy_resets = resets;
            (rt.game.take_update_player_3d(), rt.game.take_player_equipped_model_reload(), reset)
        }
        None => (false, 0, false),
    };
    // The dead or knocked-down player's body lies as its ragdoll left it: it is not
    // rebuilt.
    if state.failed.is_some() || death.down() || knock.ragdolled() {
        return;
    }
    let lowering = pip.as_deref().is_some_and(|p| p.phase == nvf_play::pipboy::Phase::Lowering);
    let keep_zero_slot = lowering.then(|| state.body.as_ref().map(|b| b.worn.as_slice())).flatten();
    let (worn, weapon, weapon_mods) = equipped(&sim, &world, keep_zero_slot);
    let biped_models = script.as_deref().and_then(|s| s.rt.as_ref()).map_or_else(Default::default, |rt| {
        equipped_biped_models(&world.actors, &worn, |id| rt.game.biped_model_path_overrides(id))
    });
    // The look chosen in the character creator (docs/spec-notes/character-creator.md §5).
    let look = script.as_deref().and_then(|s| s.rt.as_ref()).and_then(|rt| rt.game.player.look.as_ref()).map(nvf_play::creator::actor_look);
    let state = &mut *state;
    let force_body = update_3d || pipboy_reset || (equip_mask & !fnv_extender::nvse_gaps::EQUIP_SLOT_WEAPON_BIT) != 0;
    let force_weapon = update_3d || (equip_mask & fnv_extender::nvse_gaps::EQUIP_SLOT_WEAPON_BIT) != 0;
    if update_3d {
        state.force_anim_refresh = true;
    }
    let mut rebuilt = false;
    // A new look rebuilds the body, at most every [`LOOK_REBUILD`] seconds while a
    // slider is dragged [design]. Explicit UpdatePlayer3D / non-weapon ReloadEquippedModels
    // bypasses the slider throttle so scripted 3D/equipment reloads apply immediately.
    // AgeRace and SexChange before the creator gave a look (`crate::appearance`).
    let change = world.change(FormId::PLAYER_REF.0);
    let look_changed = state.body.as_ref().is_some_and(|b| b.look != look || b.change != change);
    let look_due = look_changed && real.elapsed_secs() - rebuild.last_look >= LOOK_REBUILD;
    let fp_body = state.first_person_body;
    if state.body.as_ref().is_none_or(|b| b.worn != worn || b.biped_models != biped_models || b.first_person_body != fp_body) || look_due || force_body {
        if look_due {
            rebuild.last_look = real.elapsed_secs();
            debug!("player body: the look changed; rebuilt");
        } else if update_3d {
            debug!("player body: rebuilt for UpdatePlayer3D");
        } else if pipboy_reset {
            debug!("player body: rebuilt for ResetPipboyManager");
        } else if force_body {
            debug!("player body: rebuilt for ReloadEquippedModels ({equip_mask:#x})");
        }
        let old = state.body.take();
        if let Some(old) = &old {
            for top in old.tops() {
                commands.entity(top).despawn();
            }
        }
        let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
        match build(&mut commands, world_root, &world, &mut ctx, &worn, look.as_ref(), biped_models, fp_body) {
            Ok(mut b) => {
                // The new body goes on with the old one's clips and pose: no T-pose while
                // its clips would fade in [owner 2026-10-17: "a few frames where the model
                // is t posing"].
                if let Some(old) = &old {
                    b.third.animator.continue_from(&old.third.animator);
                    info!("player body: rebuilt; it goes on with the old body's {} clips and pose", b.third.animator.layers.len());
                    if let (Some(n), Some(o)) = (b.first.as_mut(), old.first.as_ref()) {
                        n.animator.continue_from(&o.animator);
                    }
                }
                info!(
                    "player body: third-person rig {} nodes (eye {:.1?} in the head's space), first-person rig {}, wearing {:?} with the addons {:?}",
                    b.third.animator.nodes.len(),
                    b.third.eye_local,
                    b.first.as_ref().map_or("missing".to_string(), |f| format!("{} nodes from {}", f.animator.nodes.len(), f.folder)),
                    worn.iter().map(|w| w.to_string()).collect::<Vec<_>>(),
                    // The armour addons of their biped model lists the first-person rig
                    // wears (`fnv_actor::first_person::worn_addons`; a held fist weapon's
                    // hand model among them, #3226).
                    b.first_addons
                );
                state.body = Some(b);
                rebuilt = true;
            }
            Err(e) => {
                warn!("player body: {e}; playing without one");
                state.failed = Some(e);
                return;
            }
        }
    }
    let Some(body) = state.body.as_mut() else { return };
    let m = &mut state.motion;
    let w = weapon.and_then(|id| world.actors.weapons.get(&id));
    let drawn = [false, true].map(|first| w.and_then(|w| w.model_for(first, weapon_mods)));
    if !rebuilt && !force_weapon && m.weapon == weapon && m.weapon_mods == weapon_mods && m.weapon_models.iter().zip(drawn).all(|(a, b)| a.as_deref() == b) {
        return;
    }
    m.weapon = weapon;
    m.weapon_mods = weapon_mods;
    m.weapon_models = drawn.map(|d| d.map(str::to_string));
    m.prefix = w.and_then(|w| w.anim_type.as_deref()).and_then(AnimType::from_name).map_or(UNARMED, AnimType::prefix);
    m.grip = w.and_then(|w| w.grip);
    info!("player weapon: {}, animations {}", weapon.map_or("none (fists)".to_string(), |w| w.to_string()), m.prefix);
    if weapon.is_some() {
        info!("player weapon: mods {weapon_mods} on, models {:?} and {:?} (first person)", w.and_then(|w| w.model_for(false, weapon_mods)), w.and_then(|w| w.model_for(true, weapon_mods)));
    }
    for rig in std::iter::once(&mut body.third).chain(body.first.as_mut()) {
        if let Some(e) = rig.weapon_model.take() {
            commands.entity(e).despawn();
        }
        rig.animator.set_extra(Vec::new());
        rig.weapon_emitter = None;
        rig.weapon_materials = None;
        rig.muzzle = None;
        rig.muzzle_entity = None;
        rig.casing = None;
        rig.casing_entity = None;
        rig.sighting = None;
        rig.sighting_entity = None;
        rig.sighting2 = None;
        rig.sighting2_entity = None;
        rig.scope_eye = None;
        rig.no_first_person_is = w.is_some_and(|w| w.no_first_person_is);
        rig.sight_relief = None;
        rig.sights_line = SightsLine::default();
        for p in rig.weapon_parts.drain(..).filter(|p| p.on_bone) {
            commands.entity(p.entity).despawn();
        }
        // A weapon whose model is one of its own addons, worn by the arms in first person
        // and by the body in third, is not drawn in the hand a second time (the boxing
        // gloves: #5859 in first person, #6595 in third).
        let model = w.and_then(|w| w.model_for(rig.view == View::First, weapon_mods));
        let worn_as_addon = w.zip(model).is_some_and(|(w, m)| fnv_actor::first_person::is_own_addon_model(&world.actors, w, m));
        let model = model.filter(|_| !worn_as_addon);
        if worn_as_addon {
            info!("player weapon model ({:?} person): not drawn, its model is one of its own addons the {}", rig.view, if rig.view == View::First { "arms wear" } else { "body wears" });
        }
        let (Some(path), Some(node)) = (model.map(fnv_actor::resolve::mesh_path), rig.weapon_node) else { continue };
        // In the arms rig's hands the weapon wears its `1stperson` textures where it has
        // them (`nvf_assets::texture::first_person_texture`).
        // With the weapon's alternate textures for the view (texture-swaps.md §4).
        let swaps = weapon.map_or(&[][..], |id| world.actors.weapon_alt_textures(id, rig.view == View::First, weapon_mods));
        let pm = models.model_swapped(&path, rig.view == View::First, swaps);
        match pm {
            Some(pm) => {
                // The holder stands for the model's root, whose own transform is left out
                // in both views, as on NPCs (`weapons::spawn_model`, #9461).
                let holder = commands.spawn((Name::new(format!("Player weapon {path}")), Transform::IDENTITY, Visibility::Inherited)).id();
                commands.entity(rig.animator.nodes[node]).add_child(holder);
                let (_, turn, _) = pm.root.to_scale_rotation_translation();
                if pm.root != Affine3A::IDENTITY {
                    info!("player weapon model ({:?} person): {path}: its root's own transform ({:.1} degrees) left out under the Weapon node", rig.view, turn.angle_between(Quat::IDENTITY).to_degrees());
                }
                // The model's own particle systems emit from the holder as the rig's clips
                // switch them on: the dynamite's fuse sparks while the throw lights it
                // (docs/spec-notes/particles.md §7.6).
                if pm.particles {
                    let names: Vec<String> = models.particles(&path).map(|pp| pp.systems.iter().map(|d| d.name.clone()).collect()).unwrap_or_default();
                    if !names.is_empty() {
                        info!("player weapon model ({:?} person): particle systems {names:?}, emitting as the clips say", rig.view);
                        commands.entity(holder).insert(crate::particles::ModelEmitter::held(path.clone()));
                        rig.weapon_emitter = Some((holder, names));
                    }
                }
                if let Some(idle) = pm.rig.as_ref().and_then(|r| r.idle.as_ref()).filter(|c| !c.materials.is_empty()) {
                    info!("player weapon model ({:?} person): {} idle material track(s)", rig.view, idle.materials.len());
                    rig.weapon_materials = Some((Arc::new(idle.clone()), 0.0));
                }
                // A node of the model whose `UPB` string names a bone hangs its shapes
                // from that bone instead [observed: the minigun's `Backpack` node says
                // `Bip01 Spine2`; hypothesis: that is its meaning; animation.md §9.7].
                let bones = models.node_strings(&path, "UPB");
                let skel = rig.animator.skel.clone();
                let in_hand = m.hands.in_hand;
                // A mine's lit light shows only on a live mine, never in the hand.
                let mine = matches!(m.prefix, "1lm" | "1md");
                // The model's nodes keep their tree and their names, so the clips can
                // move its parts [observed: the clips' tracks on `##Slide`, `##Clip`,
                // `##MinigunBarrel` name nodes of the weapon models; animation.md §9.8].
                let local = |a: &Affine3A| Transform::from_matrix(Mat4::from(*a));
                let part_nodes = spawn_weapon_nodes(&mut commands, holder, &pm.nodes);
                // The same nodes on the rig's skeleton, for code mods' `visual-bones` (#8910).
                let mut held = held_weapon_bones(rig.animator.nodes[node], holder, Transform::IDENTITY, &pm.nodes, &part_nodes);
                let mut extra: Vec<ExtraNode> = Vec::new();
                // Each node's place among the extra nodes, if it has a name.
                let extra_of: Vec<Option<usize>> = pm
                    .nodes
                    .iter()
                    .zip(&part_nodes)
                    .map(|(n, e)| {
                        let name = n.name.clone()?;
                        extra.push(ExtraNode { name, entity: *e, bind: local(&n.local) });
                        Some(extra.len() - 1)
                    })
                    .collect();
                let muzzle = nvf_assets::model::node_path(&pm.nodes, &MUZZLE_NODES);
                rig.muzzle_entity = muzzle.as_ref().and_then(|path| path.last()).map(|&i| part_nodes[i]);
                rig.muzzle = muzzle.map(|path| path.into_iter().map(|i| (extra_of[i], local(&pm.nodes[i].local))).collect());
                let casing = nvf_assets::model::node_path(&pm.nodes, &["ShellCasingNode", "##ShellCasingNode"]);
                rig.casing_entity = casing.as_ref().and_then(|path| path.last()).map(|&i| part_nodes[i]);
                rig.casing = casing.map(|path| path.into_iter().map(|i| (extra_of[i], local(&pm.nodes[i].local))).collect());
                let sighting = nvf_assets::model::node_path(&pm.nodes, &crate::iron_sights::SIGHTING_NODES);
                rig.sighting_entity = sighting.as_ref().and_then(|path| path.last()).map(|&i| part_nodes[i]);
                rig.sighting = sighting.map(|path| path.into_iter().map(|i| (extra_of[i], local(&pm.nodes[i].local))).collect());
                let sighting2 = nvf_assets::model::node_path(&pm.nodes, &["##SightingNode2"]);
                rig.sighting2_entity = sighting2.as_ref().and_then(|path| path.last()).map(|&i| part_nodes[i]);
                rig.sighting2 = sighting2.map(|path| path.into_iter().map(|i| (extra_of[i], local(&pm.nodes[i].local))).collect());
                // A new weapon starts on its first sight (the Toggle Sighting Node key).
                nvf_play::tweaks::SECOND_SIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
                if rig.view == View::First {
                    // 3D scopes: the lens is drawn on an entity at the eyepiece, its disc
                    // (+Z of a Bevy circle) facing back up the barrel (−X), its up the
                    // model's +Y, its right +Z.
                    rig.scope_eye = crate::scope_lens::eyepiece(&path);
                    if let Some(e) = rig.scope_eye {
                        let turn = Quat::from_mat3(&Mat3::from_cols(Vec3::Z, Vec3::Y, Vec3::NEG_X));
                        let mount = commands.spawn((Name::new("Scope lens mount"), crate::scope_lens::LensMount { radius: e.radius }, Transform::from_translation(e.centre).with_rotation(turn), Visibility::Inherited)).id();
                        commands.entity(holder).add_child(mount);
                        info!("scope lens: {path} eyepiece at ({:.2}, {:.2}, {:.2}), radius {:.2}", e.centre.x, e.centre.y, e.centre.z, e.radius);
                    }
                    info!(
                        "player weapon model (First person): {}: aimed with the {}",
                        if rig.sighting.is_some() { "a sighting node" } else { "no sighting node" },
                        if rig.sights_clips(true) { "down-the-sights clips" } else { "hip clips, the view zoomed (Don't Use 1st Person IS Animations)" }
                    );
                }
                let mut shapes = 0usize;
                for s in &pm.shapes {
                    let bone = s.ancestors.iter().find_map(|a| nvf_assets::actor::upb_bone(&bones, a, &skel.by_name));
                    if bone.is_some() && rig.view == View::First {
                        // On the body, behind the first-person view.
                        continue;
                    }
                    let tags: Vec<(String, bool)> =
                        s.ancestors.iter().chain(s.name.as_ref()).filter(|n| n.starts_with("##")).map(|n| (n.clone(), true)).collect();
                    let never = mine && nvf_play::mines::lit_part(s.name.as_deref(), &s.ancestors);
                    let shown = !never && (tags.is_empty() || in_hand);
                    let visibility = if shown { Visibility::Inherited } else { Visibility::Hidden };
                    // On a bone of its own the shape keeps its place in the whole model;
                    // else it sits under its node, which the clips may move.
                    let (parent, place) = match bone {
                        Some(b) => (rig.animator.nodes[b], local(&s.transform)),
                        None => (s.node.map_or(holder, |n| part_nodes[n]), local(&s.own)),
                    };
                    // The shadow on the world is the third-person body's, weapon
                    // included: the arms rig's weapon casts none there, and takes none
                    // from that body.
                    let e = match rig.view {
                        View::Third => commands.spawn((Mesh3d(s.mesh.clone()), MeshMaterial3d(s.material.clone()), place, visibility)).id(),
                        View::First => {
                            let material = arms_material(&mut models.materials, &s.material);
                            commands.spawn((Mesh3d(s.mesh.clone()), MeshMaterial3d(material), place, visibility, RenderLayers::layer(ARMS_LAYER))).id()
                        }
                    };
                    commands.entity(parent).add_child(e);
                    // Named, so the clips can drive its glow (`##Bulbs:0` in `1hpaim.kf`;
                    // actor_materials.rs).
                    if let Some(name) = &s.name {
                        commands.entity(e).insert((nvf_assets::actor::ShapeName(name.to_ascii_lowercase()), StoredLook(s.look)));
                    }
                    if let (None, Some(name)) = (bone, &s.name) {
                        extra.push(ExtraNode { name: name.clone(), entity: e, bind: place });
                        held.push((parent, LiveBone { name: Some(name.clone()), entity: e, parent: None, bind: place }));
                    }
                    shapes += 1;
                    rig.weapon_parts.push(WeaponPart { entity: e, tags, on_bone: bone.is_some(), never, shown: Some(shown) });
                }
                rig.weapon_model = Some(holder);
                rig.seen = None;
                info!("{}", weapon_model_summary(rig.view, &path, pm.nodes.len(), shapes, extra.len(), rig.muzzle.as_ref().map(Vec::len)));
                // The shapes hung from a bone of their own (the flamer's tank on the
                // spine), said apart: a held model without that node hangs all from the
                // hand (#6040).
                if rig.view == View::Third {
                    let mut on_bones: Vec<(String, usize)> = Vec::new();
                    for s in &pm.shapes {
                        let Some(b) = s.ancestors.iter().find_map(|a| nvf_assets::actor::upb_bone(&bones, a, &skel.by_name)) else { continue };
                        let name = skel.names.get(b).cloned().flatten().unwrap_or_default();
                        match on_bones.iter_mut().find(|(n, _)| *n == name) {
                            Some((_, k)) => *k += 1,
                            None => on_bones.push((name, 1)),
                        }
                    }
                    if !on_bones.is_empty() {
                        let list: Vec<String> = on_bones.iter().map(|(n, k)| format!("{k} on {n}")).collect();
                        info!("player weapon model (Third person): {path}: shape(s) hung from bones of their own: {}", list.join(", "));
                    }
                }
                if let Some(warning) = weapon_zero_shapes_warning(rig.view, &path, shapes) {
                    warn!("{warning}");
                }
                rig.animator.set_extra(extra);
                attach_held_nodes(&mut commands, rig.root, holder, held);
            }
            None => warn!("player weapon {path}: model not loaded"),
        }
    }
}

/// The held weapon's nodes as bones of the rig's skeleton (#8910): the holder, unnamed,
/// under the `Weapon` bone (it stands for the model's root, whose own transform is left
/// out, #9461), then the model's nodes, parents first, named or not (an unnamed
/// node keeps the chain whole but is not listed by name). Their entities and places are
/// [`spawn_weapon_nodes`]'s; the named shapes the clips may move follow later.
pub(crate) fn held_weapon_bones(weapon: Entity, holder: Entity, holder_place: Transform, nodes: &[nvf_assets::model::ModelNode], entities: &[Entity]) -> Vec<(Entity, LiveBone)> {
    let depth = |mut i: usize| {
        let mut d = 0;
        // A parent index past the node list ends the walk (malformed model).
        while let Some(p) = nodes.get(i).and_then(|n| n.parent).filter(|_| d <= nodes.len()) {
            i = p;
            d += 1;
        }
        d
    };
    let mut order: Vec<usize> = (0..nodes.len().min(entities.len())).collect();
    order.sort_by_key(|&i| depth(i));
    std::iter::once((weapon, LiveBone { name: None, entity: holder, parent: None, bind: holder_place }))
        .chain(order.into_iter().map(|i| {
            let n = &nodes[i];
            let parent = n.parent.and_then(|p| entities.get(p).copied()).unwrap_or(holder);
            (parent, LiveBone { name: n.name.clone(), entity: entities[i], parent: None, bind: Transform::from_matrix(Mat4::from(n.local)) })
        }))
        .collect()
}

/// Keep the authored transform tree under its weapon holder. The animator and
/// the scene mirror use the same entities [design, #5524].
pub(super) fn spawn_weapon_nodes(commands: &mut Commands, holder: Entity, nodes: &[nvf_assets::model::ModelNode]) -> Vec<Entity> {
    let entities: Vec<_> = nodes.iter().map(|node| {
        let transform = Transform::from_matrix(Mat4::from(node.local));
        let mut entity = commands.spawn((transform, Visibility::Inherited));
        if let Some(name) = &node.name {
            entity.insert(Name::new(name.clone()));
        }
        entity.id()
    }).collect();
    for (node, &entity) in nodes.iter().zip(&entities) {
        commands.entity(node.parent.map_or(holder, |parent| entities[parent])).add_child(entity);
    }
    entities
}

/// Summary line logged when a player weapon model is attached (#3282).
fn weapon_model_summary(view: View, path: &str, nodes: usize, shapes: usize, named_parts: usize, muzzle_depth: Option<usize>) -> String {
    format!(
        "player weapon model ({view:?} person): {path}, {nodes} nodes, {shapes} shape(s), {named_parts} named parts for the clips, {}",
        match muzzle_depth {
            Some(p) => format!("{p} {} node(s) down: shots are drawn from it", MUZZLE_NODES[0]),
            None => format!("no {}: shots are drawn from the eye", MUZZLE_NODES[0]),
        }
    )
}

/// Warning line logged when a loaded player weapon model spawns zero drawn shapes (#3282).
fn weapon_zero_shapes_warning(view: View, path: &str, shapes: usize) -> Option<String> {
    (shapes == 0).then(|| format!("player weapon model ({view:?} person): {path} spawned 0 drawn shapes"))
}

/// The least time between two body rebuilds for a changed look, seconds.
const LOOK_REBUILD: f32 = 0.1;

#[allow(clippy::too_many_arguments)]
fn build(commands: &mut Commands, parent: Entity, world: &ActorWorld, ctx: &mut ActorCtx, worn: &[FormId], look: Option<&fnv_actor::Look>, biped_models: fnv_actor::resolve::BipedModels, first_person_body: bool) -> Result<Body, String> {
    let resolve = |worn: &[FormId]| world.resolve_as_with_biped_models(FormId::PLAYER_BASE.0, FormId::PLAYER_REF.0, Some(worn), look, &biped_models);
    let a = resolve(worn)?;
    // The armour pieces drawn (an addon in the Backpack slot is left out while a weapon
    // with Hide Backpack is held).
    let mut drawn: Vec<String> = Vec::new();
    for p in a.parts.iter().filter(|p| p.role == "armor") {
        let name = world.actors.armors.get(&p.form).and_then(|x| x.edid.clone()).unwrap_or_else(|| p.form.to_string());
        if !drawn.contains(&name) {
            drawn.push(name);
        }
    }
    info!("player body: armour drawn {drawn:?}");
    let scale = a.race_height as f32;
    let third = build_rig(commands, parent, world, ctx, &a, View::Third, None, first_person_body)?;
    let vfs = ctx.models.data.vfs.clone();
    // A held weapon's own addons (WEAP BIPL, `equipped`) are worn by the first-person
    // arms only when the weapon has no model of its own for that view: the Bladed
    // Gauntlet's or the knuckles' hand model is all there is of them (#3226). The power
    // fist's metal hand stays the third-person body's: its rigid model is drawn over the
    // arms' bare hand (`first_person::wears_weapon_addons_of`); the boxing gloves, whose model
    // is one of their addons, are worn (#5859).
    let first_worn = first_person::first_person_worn(&world.actors, worn);
    let first_a = if first_worn.len() == worn.len() { None } else { Some(resolve(&first_worn)?) };
    let (fa, shows) = first_person::appearance(&world.actors, first_a.as_ref().unwrap_or(&a), |p| vfs.exists(p));
    let first = match build_rig(commands, parent, world, ctx, &fa, View::First, Some(&shows), false) {
        Ok(r) => Some(r),
        Err(e) => {
            warn!("player body: no first-person rig ({e}); the third-person body's head gives the view");
            None
        }
    };
    // Of those, the ones the built rig drew a shape of (none without a rig).
    let first_addons = first.as_ref().map_or_else(Vec::new, |r| {
        first_person::worn_addons(&world.actors, &first_worn, &fa)
            .into_iter()
            .filter(|x| r.spawned_forms.contains(x))
            .map(|x| world.actors.armors.get(&x).and_then(|x| x.edid.clone()).unwrap_or_else(|| x.to_string()))
            .collect()
    });
    Ok(Body { worn: worn.to_vec(), biped_models, look: look.cloned(), change: world.change(FormId::PLAYER_REF.0), first_person_body, female: a.female, scale, third, first, first_addons })
}

/// Select how an upper-body part's first-person arms are found (`by name`, `by partition`,
/// `by weights`, or `none`) and, for `ByPartition` / `ByWeights`, the per-shape arm/body
/// triangle splits [design, #3227].
fn select_upper_body_arms(u: &PartUse, meshes: &Assets<Mesh>, include_body: bool) -> (ArmsSource, Vec<Option<SplitMesh>>) {
    let part = &u.part;
    let n = part.shapes.len();
    if part.shapes.iter().any(|s| s.name.as_deref().is_some_and(first_person::is_arms_shape)) {
        return (ArmsSource::ByName, vec![None; n]);
    }
    let mut by_part: Vec<Option<SplitMesh>> = Vec::with_capacity(n);
    let mut any_part = false;
    for (index, s) in part.shapes.iter().enumerate() {
        let split = if !s.cap && s.name.as_deref().is_none_or(|nm| fnv_actor::mesh::pipboy_sleeve(nm).is_none()) {
            nvf_assets::actor::split_mesh_by_partitions(part_mesh(u, index, meshes), &s.partitions, include_body, |p| first_person::is_arm_body_part(p.body_part))
        } else {
            None
        };
        any_part |= split.is_some();
        by_part.push(split);
    }
    if any_part {
        return (ArmsSource::ByPartition, by_part);
    }
    let mut by_weights: Vec<Option<SplitMesh>> = Vec::with_capacity(n);
    let mut any_weights = false;
    for (index, s) in part.shapes.iter().enumerate() {
        let split = if !s.cap && s.name.as_deref().is_none_or(|nm| fnv_actor::mesh::pipboy_sleeve(nm).is_none()) {
            s.skin
                .as_ref()
                .and_then(|(_, bones)| nvf_assets::actor::split_mesh_by_weights(part_mesh(u, index, meshes), bones, include_body, first_person::partition_arm_triangles))
        } else {
            None
        };
        any_weights |= split.is_some();
        by_weights.push(split);
    }
    if any_weights {
        return (ArmsSource::ByWeights, by_weights);
    }
    (ArmsSource::None, vec![None; n])
}

/// Outcome of preparing a `Show::Arms` upper-body part for `View::First`, including the
/// details logged by [`build_rig`] for upstream smoke checks (#2457, #5442, #6044, #3227).
struct FirstPersonUpperBody {
    source: ArmsSource,
    kept: usize,
    arm_only_sleeves: Vec<String>,
    sleeve_partitions: Vec<(String, Vec<u16>)>,
    weighted_arm_parts: Vec<(String, Vec<u16>)>,
    partition_cuts: Vec<String>,
}

/// Filter a `Show::Arms` upper-body part for `View::First`: keep `Arms…` shapes (`ByName`),
/// arm partitions (`ByPartition`, #2457), or arm/hand-weighted triangles (`ByWeights`,
/// #3227) beside the worn Pip-Boy sleeve, hide other shapes
/// by index, and drop third-person-only bone weights against `skel` [design, #3227].
fn prepare_first_person_upper_body(u: &mut PartUse, armour: bool, skel: &PreparedSkeleton, meshes: &mut Assets<Mesh>) -> FirstPersonUpperBody {
    let (source, splits) = select_upper_body_arms(u, meshes, false);
    let sleeved = if armour && source == ArmsSource::ByName {
        sleeved_limbs(u, meshes)
    } else {
        Vec::new()
    };
    u.allow_partial_skin = true;
    u.meshes.resize(u.part.shapes.len(), None);
    let mut kept = 0usize;
    let mut arm_only_sleeves: Vec<String> = Vec::new();
    let mut sleeve_partitions = Vec::new();
    let mut weighted_arm_parts: Vec<(String, Vec<u16>)> = Vec::new();
    let mut partition_cuts: Vec<String> = Vec::new();
    for (si, (s, split)) in u.part.shapes.iter().zip(splits).enumerate() {
        let hidden_by_name = s.name.as_deref().is_some_and(|n| u.hidden_shapes.iter().any(|h| h.eq_ignore_ascii_case(n)));
        let is_sleeve = s.name.as_deref().is_some_and(|n| fnv_actor::mesh::pipboy_sleeve(n).is_some());
        let mut keep_whole = false;
        let mut keep_split: Option<Mesh> = None;
        match source {
            // Preserve pre-#3227 `ByName` behaviour: only named non-first-person shapes are
            // hidden; unnamed shapes stay drawn as before.
            ArmsSource::ByName => {
                let limb = s.name.as_deref().filter(|_| armour)
                    .and_then(|name| limb_shape(name, s, &sleeved).map(|is_arm| (name, is_arm)));
                if let Some(name) = s.name.as_deref().filter(|n| armour && !s.cap && arm_only(n, &s.partitions)) {
                    arm_only_sleeves.push(name.to_string());
                    keep_whole = true;
                } else if let Some((name, is_arm)) = limb {
                    let kept = s.partitions.iter().zip(&is_arm)
                        .filter(|&(_, &arm)| arm)
                        .map(|(partition, _)| partition.body_part)
                        .collect();
                    sleeve_partitions.push((name.to_string(), kept));
                    keep_split = Some(arm_partition_mesh(part_mesh(u, si, meshes), &s.partitions, &is_arm, true));
                } else if let Some(name) = s.name.as_deref().filter(|n| armour && !s.cap && mixed_arm_shape(n, &s.partitions)) {
                    let cpu = part_mesh(u, si, meshes);
                    let is_arm = shape_arm_partitions(cpu, s);
                    let by_weight: Vec<u16> = s.partitions.iter().zip(&is_arm).filter(|&(q, &a)| a && !first_person::is_arm_body_part(q.body_part)).map(|(q, _)| q.body_part).collect();
                    if !by_weight.is_empty() {
                        weighted_arm_parts.push((name.to_string(), by_weight));
                    }
                    keep_split = Some(arm_partition_mesh(cpu, &s.partitions, &is_arm, true));
                } else {
                    keep_whole = s.name.as_deref().is_none_or(is_first_person_shape);
                }
            }
            ArmsSource::ByPartition | ArmsSource::ByWeights => {
                if is_sleeve {
                    keep_whole = true;
                } else if let Some(split) = split {
                    if source == ArmsSource::ByPartition {
                        if let Some(name) = s.name.as_deref() {
                            partition_cuts.push(name.to_string());
                        }
                    }
                    keep_split = Some(split.arm);
                }
            }
            ArmsSource::None => keep_whole = is_sleeve,
        }
        if let Some(mut arm_mesh) = keep_split {
            if let Some((_, bones)) = &s.skin {
                nvf_assets::actor::drop_missing_skin_bones(&mut arm_mesh, bones, |b| skel.by_name.contains_key(b), first_person::is_arm_bone);
            }
            u.meshes[si] = Some(meshes.add(arm_mesh));
            if !hidden_by_name {
                kept += 1;
            }
        } else if keep_whole {
            if let Some((_, bones)) = &s.skin {
                if bones.iter().any(|b| !skel.by_name.contains_key(b)) {
                    let mut m = part_mesh(u, si, meshes).clone();
                    if nvf_assets::actor::drop_missing_skin_bones(&mut m, bones, |b| skel.by_name.contains_key(b), first_person::is_arm_bone) {
                        u.meshes[si] = Some(meshes.add(m));
                    }
                }
            }
            if !hidden_by_name {
                kept += 1;
            }
        } else if !u.hidden_indices.contains(&si) {
            u.hidden_indices.push(si);
        }
    }
    FirstPersonUpperBody { source, kept, arm_only_sleeves, sleeve_partitions, weighted_arm_parts, partition_cuts }
}

/// After partition and hood splits, separate arm-weighted triangles out of `Show::Arms` third-person parts so
/// `--first-person-body` hides the body's own arms while the arms rig is up without hiding
/// the torso [design, #3227]. When `first_person_body` is `false`, returns empty markers
/// with zero mesh splits or extra draws for default players. Returns
/// `(arm_only_shapes, extra_arm_part_flags)`.
fn prepare_third_person_upper_body(
    first_person_body: bool,
    uses: &mut Vec<PartUse>,
    hide: &mut Vec<Vec<bool>>,
    arms: &mut Vec<Vec<bool>>,
    shows: &[Option<Show>],
    part_index: &mut Vec<usize>,
    meshes: &mut Assets<Mesh>,
) -> (HashSet<(usize, usize)>, Vec<bool>) {
    let orig_len = uses.len();
    let mut arm_shapes: HashSet<(usize, usize)> = HashSet::new();
    let mut extra_arm_part: Vec<bool> = vec![false; orig_len];
    if !first_person_body {
        return (arm_shapes, extra_arm_part);
    }
    for p in 0..orig_len {
        if shows[p] != Some(Show::Arms) {
            continue;
        }
        let (source, splits) = select_upper_body_arms(&uses[p], meshes, true);
        if source != ArmsSource::ByWeights {
            continue;
        }
        let shape_count = uses[p].part.shapes.len();
        let mut arm_split_meshes: Vec<Option<Handle<Mesh>>> = vec![None; shape_count];
        let mut keep_in_arm_part = vec![false; shape_count];
        let mut has_split = false;
        for (si, split) in splits.into_iter().enumerate() {
            let Some(split) = split else { continue };
            if let Some(body_mesh) = split.body {
                uses[p].meshes.resize(shape_count, None);
                uses[p].meshes[si] = Some(meshes.add(body_mesh));
                arm_split_meshes[si] = Some(meshes.add(split.arm));
                keep_in_arm_part[si] = true;
                has_split = true;
            } else {
                arm_shapes.insert((p, si));
            }
        }
        if has_split {
            let mut arm_use = uses[p].clone();
            arm_use.meshes = arm_split_meshes;
            arm_use.hidden_indices = (0..shape_count)
                .filter(|&si| !keep_in_arm_part[si] || uses[p].hidden_indices.contains(&si))
                .collect();
            uses.push(arm_use);
            hide.push(hide[p].clone());
            arms.push(arms[p].clone());
            part_index.push(part_index[p]);
            extra_arm_part.push(true);
        }
    }
    (arm_shapes, extra_arm_part)
}

fn mixed_arm_shape(name: &str, partitions: &[Partition]) -> bool {
    first_person::mixed_arms_shape(name, partitions.iter().filter(|p| !p.cap && !p.indices.is_empty()).map(|p| p.body_part))
}

/// [`first_person::arm_only_shape`] over the partitions a shape draws.
fn arm_only(name: &str, partitions: &[Partition]) -> bool {
    first_person::arm_only_shape(name, partitions.iter().filter(|p| !p.cap && !p.indices.is_empty()).map(|p| p.body_part))
}

/// [`first_person::limb_in_other_shape`] over the partitions a shape draws.
fn limb_in_other(name: &str, partitions: &[Partition]) -> bool {
    first_person::limb_in_other_shape(name, partitions.iter().filter(|p| !p.cap && !p.indices.is_empty()).map(|p| p.body_part))
}

/// The arms (body parts 3–6) that the shapes of `u` drawn in first person by their names, or
/// whole as sleeves ([`arm_only`]), sleeve rather than only cuff
/// ([`first_person::sleeve_weighted`], #5839).
fn sleeved_limbs(u: &PartUse, meshes: &Assets<Mesh>) -> Vec<u16> {
    let mut out = Vec::new();
    for (si, s) in u.part.shapes.iter().enumerate() {
        let Some(name) = s.name.as_deref() else { continue };
        if s.cap || !(is_first_person_shape(name) || arm_only(name, &s.partitions)) {
            continue;
        }
        let cpu = part_mesh(u, si, meshes);
        let bones = s.skin.as_ref().map_or(&[][..], |(_, names)| names.as_slice());
        for p in s.partitions.iter().filter(|p| !p.cap && first_person::is_arm_limb_part(p.body_part)) {
            if !out.contains(&p.body_part) && first_person::sleeve_weighted(partition_top_bones(cpu, p, bones)) {
                out.push(p.body_part);
            }
        }
    }
    out
}

/// Per partition of a shape [`limb_in_other`] accepts: whether the arms rig takes it, an
/// arm itself ([`first_person::is_arm_limb_part`]) that no shape drawn by name already
/// sleeves (`sleeved`, [`sleeved_limbs`]); its shoulder pads and torso stay (#5839).
fn limb_partitions(partitions: &[Partition], sleeved: &[u16]) -> Vec<bool> {
    partitions.iter().map(|p| !p.cap && first_person::is_arm_limb_part(p.body_part) && !sleeved.contains(&p.body_part)).collect()
}

/// [`limb_partitions`] of a shape named `name` when it is a [`limb_in_other`] shape giving
/// the arms rig at least one partition.
fn limb_shape(name: &str, s: &PartShape, sleeved: &[u16]) -> Option<Vec<bool>> {
    if s.cap || !limb_in_other(name, &s.partitions) {
        return None;
    }
    let is_arm = limb_partitions(&s.partitions, sleeved);
    is_arm.iter().any(|&a| a).then_some(is_arm)
}

/// The heaviest skin bone of each vertex partition `p` of mesh `cpu` draws (`bones`: the
/// skin's bone names), each vertex once.
fn partition_top_bones<'a>(cpu: &Mesh, p: &Partition, bones: &'a [String]) -> Vec<&'a str> {
    let joints = match (cpu.attribute(Mesh::ATTRIBUTE_JOINT_INDEX), cpu.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)) {
        (Some(VertexAttributeValues::Uint16x4(j)), Some(VertexAttributeValues::Float32x4(w))) => Some((j, w)),
        _ => None,
    };
    let top = |v: u32| -> Option<&'a str> {
        let (j, w) = joints?;
        let (j, w) = (j.get(v as usize)?, w.get(v as usize)?);
        let k = (0..4).max_by(|&a, &b| w[a].total_cmp(&w[b]))?;
        bones.get(usize::from(j[k])).map(String::as_str)
    };
    let mut vertices = p.indices.clone();
    vertices.sort_unstable();
    vertices.dedup();
    vertices.into_iter().filter_map(top).collect()
}

/// Per partition of a mixed `Arms…` shape (`partitions`, its mesh `cpu`, its skin's bone
/// names `bones`): whether it is an arm's, by its body part or, labelled body, by its
/// vertices' weights ([`first_person::arm_weighted`], #6044). Caps are neither.
fn arm_partitions(cpu: &Mesh, partitions: &[Partition], bones: &[String]) -> Vec<bool> {
    partitions
        .iter()
        .map(|p| {
            if p.cap {
                return false;
            }
            if first_person::is_arm_body_part(p.body_part) {
                return true;
            }
            first_person::arm_weighted(partition_top_bones(cpu, p, bones))
        })
        .collect()
}

/// The shape's arm partitions (`arms`) or its body ones, caps left out: `is_arm` from
/// [`arm_partitions`], in the partitions' order.
fn arm_partition_mesh(cpu: &Mesh, partitions: &[Partition], is_arm: &[bool], arms: bool) -> Mesh {
    dismember_mesh(cpu, partitions, |p| {
        let i = partitions.iter().position(|q| std::ptr::eq(q, p));
        !p.cap && i.and_then(|i| is_arm.get(i).copied()).unwrap_or_else(|| first_person::is_arm_body_part(p.body_part)) == arms
    })
}

/// [`arm_partitions`] of shape `s` drawn with mesh `cpu`.
fn shape_arm_partitions(cpu: &Mesh, s: &PartShape) -> Vec<bool> {
    arm_partitions(cpu, &s.partitions, s.skin.as_ref().map_or(&[][..], |(_, names)| names.as_slice()))
}

fn part_mesh<'a>(u: &'a PartUse, index: usize, meshes: &'a Assets<Mesh>) -> &'a Mesh {
    u.meshes.get(index).and_then(|h| h.as_ref()).and_then(|h| meshes.get(h)).unwrap_or(&u.part.shapes[index].cpu)
}

/// Split shape `si` of `u` into two draws on the body skeleton by `split` (per partition, in
/// the partitions' order, caps false): the partitions `split` marks move to a new shape
/// pushed after the others, the rest stay at `si`. Each draw can then go on its own layer.
fn split_shape(u: &mut PartUse, meshes: &mut Assets<Mesh>, si: usize, split: &[bool]) {
    let s = &u.part.shapes[si];
    let cpu = part_mesh(u, si, meshes);
    let moved_mesh = arm_partition_mesh(cpu, &s.partitions, split, true);
    let kept_mesh = arm_partition_mesh(cpu, &s.partitions, split, false);
    let (mut moved, mut kept) = (Vec::new(), Vec::new());
    for (p, &m) in s.partitions.iter().zip(split) {
        if m { moved.push(p.clone()) } else { kept.push(p.clone()) }
    }
    let mut moved_shape = s.clone();
    moved_shape.partitions = Arc::new(moved);
    // The weight fallback must see only the triangles left after a hood split.
    moved_shape.cpu = Arc::new(moved_mesh.clone());
    moved_shape.mesh = meshes.add(moved_mesh);
    let shapes = &mut Arc::make_mut(&mut u.part).shapes;
    shapes[si].partitions = Arc::new(kept);
    shapes[si].cpu = Arc::new(kept_mesh.clone());
    shapes[si].mesh = meshes.add(kept_mesh);
    shapes.push(moved_shape);
    u.meshes[si] = None;
    u.meshes.push(None);
    u.materials.push(u.materials[si].clone());
}

/// The body part and cap flag of each partition of `s`, for the headless rules.
fn partition_parts(s: &PartShape) -> Vec<(u16, bool)> {
    s.partitions.iter().map(|p| (p.body_part, p.cap || p.indices.is_empty())).collect()
}

/// Per shape of part `u` of the third-person body (`show`: how the part appears in first
/// person), whether the first-person rig's arms stand in for it while they are up. Shapes
/// of which only some partitions are arms are split into two draws, the arm one pushed after
/// the others. The body hides what overlaps the arms rig's arms
/// ([`first_person::hidden_arm_partitions`], #5863) and the mixed `Arms…` shapes' arm
/// partitions of worn armour (#4977, #6044).
fn body_arm_shapes(u: &mut PartUse, meshes: &mut Assets<Mesh>, show: Option<Show>, armour: bool) -> Vec<bool> {
    let mut arms: Vec<_> = u.part.shapes.iter().map(|s| shape_shows(show, s.name.as_deref())).collect();
    if show != Some(Show::Arms) {
        return arms;
    }
    let by_partition = first_person::arms_by_partition(u.part.shapes.iter().filter_map(|s| s.name.as_deref()));
    // The race's upper body names its arms (`Arms:0`, `Arms:1`): drawn by name alone, as
    // the arms rig draws it.
    if !armour && !by_partition {
        return arms;
    }
    // The body splits shapes of `u` and writes the flag of `si`: an index, not an iterator.
    #[allow(clippy::needless_range_loop)]
    for si in 0..arms.len() {
        let s = &u.part.shapes[si];
        let Some(name) = s.name.as_deref().or(by_partition.then_some("")) else { continue };
        // A named mixed sleeve still has torso triangles that must stay on the body.
        if s.cap || (arms[si] && !(armour && mixed_arm_shape(name, &s.partitions))) {
            continue;
        }
        let is_arm = match first_person::hidden_arm_partitions(name, by_partition, &partition_parts(s)) {
            Some(h) => h,
            None if armour && !by_partition && mixed_arm_shape(name, &s.partitions) => shape_arm_partitions(part_mesh(u, si, meshes), s),
            None => continue,
        };
        // Every partition drawn is the arms': the whole shape.
        if s.partitions.iter().zip(&is_arm).all(|(p, &a)| a || p.cap || p.indices.is_empty()) {
            arms[si] = true;
            continue;
        }
        split_shape(u, meshes, si, &is_arm);
        arms[si] = false;
    }
    arms.resize(u.part.shapes.len(), true);
    arms
}

/// Per shape of part `u` of the third-person body, whether it is of the head (`whole`: the
/// head itself, the hair or headgear, every shape; `by_shape`: a piece covering the upper
/// body and a head slot, [`first_person::head_by_shape`], its hood alone). Of such a piece
/// a shape with partitions of both is split, the head's pushed after the others; a shape
/// labelled as the body whose vertices hang on the head is the head's
/// ([`first_person::head_weighted`]); a shape no partition says anything of goes with the
/// head, as the whole piece did before (#6525).
fn body_head_shapes(u: &mut PartUse, meshes: &mut Assets<Mesh>, whole: bool, by_shape: bool) -> Vec<bool> {
    let n = u.part.shapes.len();
    if !by_shape {
        return vec![whole; n];
    }
    let mut head = vec![false; n];
    // The body splits shapes of `u` and writes the flag of `si`: an index, not an iterator.
    #[allow(clippy::needless_range_loop)]
    for si in 0..n {
        let s = &u.part.shapes[si];
        let Some(split) = first_person::head_partitions(&partition_parts(s)) else {
            head[si] = true;
            continue;
        };
        if !split.iter().any(|&h| h) {
            let bones = s.skin.as_ref().map_or(&[][..], |(_, names)| names.as_slice());
            let cpu = part_mesh(u, si, meshes);
            let tops = s.partitions.iter().filter(|p| !p.cap).flat_map(|p| partition_top_bones(cpu, p, bones));
            head[si] = first_person::head_weighted(tops);
            continue;
        }
        if s.partitions.iter().zip(&split).all(|(p, &h)| h || p.cap || p.indices.is_empty()) {
            head[si] = true;
            continue;
        }
        split_shape(u, meshes, si, &split);
    }
    head.resize(u.part.shapes.len(), true);
    head
}

/// Slot ownership follows the resolved part, including its first-person variants.
fn biped_part_slots(actors: &fnv_actor::ActorForms, part: &fnv_actor::resolve::Part) -> u32 {
    use fnv_actor::resolve::slot;
    match part.role.as_str() {
        "armor" => actors.armors.get(&part.form).map_or(0, |armor| armor.slots),
        "body:upper_body" => slot::UPPER_BODY,
        "body:left_hand" => slot::LEFT_HAND,
        "body:right_hand" => slot::RIGHT_HAND,
        "hair" => slot::HAIR,
        "head_part" => slot::HEAD,
        role if role.starts_with("head:") => slot::HEAD,
        _ => 0,
    }
}

/// Render visibility of a player mesh under the script's slot mask. The ordinary
/// visibility remains writable by the NIF mirror and the Pip-Boy lights while masked.
#[derive(Component)]
pub(crate) struct BipedShape {
    slots: u32,
    unmasked: Option<Visibility>,
}

impl BipedShape {
    pub(crate) fn new(slots: u32) -> Self {
        Self { slots, unmasked: None }
    }

    pub(crate) fn hidden(&self, mask: u32) -> bool {
        self.slots & mask != 0
    }

    pub(crate) fn unmasked_visibility(&self) -> Option<Visibility> {
        self.unmasked
    }

    /// Save a visibility write while the slot mask owns the rendered component.
    /// The caller writes Visibility directly when this returns false.
    pub(crate) fn remember_visibility(&mut self, want: Visibility) -> bool {
        if let Some(unmasked) = &mut self.unmasked {
            *unmasked = want;
            true
        } else {
            false
        }
    }
}

pub(crate) fn hidden_biped_mask(script: Option<&ScriptState>) -> u32 {
    script.and_then(|s| s.rt.as_ref()).map_or(0, |rt| rt.game.hidden_biped_slots_mask())
}

/// The full slot mask sampled before input and used for the rest of the frame.
#[derive(Resource, Default, PartialEq, Eq)]
pub(crate) struct FrameBipedMask(pub(crate) u32);

fn sync_hidden_biped_slots(
    script: Option<Res<ScriptState>>,
    frame_mask: Option<Res<FrameBipedMask>>,
    mut shapes: Query<(&mut BipedShape, &mut Visibility)>,
    mut previous: Local<u32>,
) {
    let mask = frame_mask.as_deref().map_or_else(|| hidden_biped_mask(script.as_deref()), |mask| mask.0);
    if mask == 0 && *previous == 0 {
        return;
    }
    if mask != *previous {
        debug!("player body: hidden biped slots {mask:#07x}");
        *previous = mask;
    }
    // New meshes must also take an already active mask.
    for (mut shape, mut visible) in &mut shapes {
        match (shape.hidden(mask), shape.unmasked) {
            (true, None) => {
                shape.unmasked = Some(*visible);
                visible.set_if_neq(Visibility::Hidden);
            }
            (false, Some(unmasked)) => {
                shape.unmasked = None;
                visible.set_if_neq(unmasked);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "player_body/hidden_biped_slots_tests.rs"]
mod hidden_biped_slots_tests;

/// Draw the Pip-Boy light's glow shapes that `part_uses` leaves out of every actor
/// (`fnv_actor::mesh::hidden_for_pipboy`): the player's third-person rig spawns them,
/// hidden until the light is on (`flashlight::PipBoyLightGlow`, #6620).
fn keep_light_glow(uses: &mut [(usize, PartUse)]) {
    for (_, u) in uses {
        u.hidden_shapes.retain(|n| !fnv_actor::mesh::is_light_effect_shape(n));
    }
}

/// Spawn one rig of appearance `a` under `parent` (its transform set each frame).
/// `shows` (first person): per part of `a`, how it shows.
#[allow(clippy::too_many_arguments)]
fn build_rig(commands: &mut Commands, parent: Entity, world: &ActorWorld, ctx: &mut ActorCtx, a: &Appearance, view: View, shows: Option<&[Show]>, first_person_body: bool) -> Result<Rig, String> {
    let skel = ctx.skeleton(&a.skeleton).ok_or_else(|| format!("skeleton {} not loaded", a.skeleton))?;
    let mut stats = crate::actors::ActorStats::default();
    let mut uses = part_uses(a, world, ctx, &mut stats);
    if stats.parts_missing > 0 {
        warn!("player {view:?} rig: {} parts not loaded", stats.parts_missing);
    }
    if view == View::Third {
        // The Pip-Boy light's glow (`PipboyLightEffect`), left out of every other actor,
        // is drawn on the player's body while the light is on (flashlight.rs, #6620).
        keep_light_glow(&mut uses);
    }
    if let Some(shows) = shows {
        // Upper-body models show their `Arms…` shapes and the worn Pip-Boy sleeve (`ByName`),
        // or arm partitions (`ByPartition`, #2457), or arm/hand-weighted triangles
        // (`ByWeights`, #3227). Log per upper-body model how its arms were found.
        for (i, u) in &mut uses {
            if shows[*i] == Show::Arms {
                let p = &a.parts[*i];
                let prep = prepare_first_person_upper_body(u, p.role == "armor", &skel, &mut ctx.models.meshes);
                for name in &prep.arm_only_sleeves {
                    info!("player First rig part {} {}: {name} is a sleeve by its arm partitions alone: drawn whole", p.form, p.model);
                }
                for (name, kept) in &prep.sleeve_partitions {
                    info!("player First rig part {} {}: {name} keeps a sleeve beside other pieces: its arm partition(s) {kept:?} alone are drawn", p.form, p.model);
                }
                for (name, by_weight) in &prep.weighted_arm_parts {
                    info!("player First rig part {} {}: {name}'s body part(s) {by_weight:?} weighted to the arms: drawn as arms", p.form, p.model);
                }
                if prep.source == ArmsSource::ByPartition {
                    let cut = &prep.partition_cuts;
                    info!("player First rig part {} {}: no Arms shape, the arm partitions of {cut:?} are drawn", p.form, p.model);
                }
                info!("player First rig part {} {}: first-person arms {} ({} shapes)", p.form, p.model, prep.source.as_str(), prep.kept);
            }
        }
    }
    for (i, u) in &uses {
        let p = &a.parts[*i];
        let drawn: Vec<&str> = u
            .part
            .shapes
            .iter()
            .enumerate()
            .filter(|(si, s)| !u.hidden_indices.contains(si) && !s.name.as_deref().is_some_and(|n| u.hidden_shapes.iter().any(|h| h.eq_ignore_ascii_case(n))))
            .map(|(_, s)| s.name.as_deref().unwrap_or("(unnamed)"))
            .collect();
        debug!("player {view:?} rig part {} {} {}: shapes {drawn:?}", p.role, p.form, p.model);
    }
    let head = skel.by_name.get("Bip01 Head").copied();
    let eye_local = match view {
        View::Third => {
            let eyes: Vec<_> = uses.iter().filter(|(i, _)| a.parts[*i].role.ends_with("_eye")).map(|(_, u)| &*u.part).collect();
            head.and_then(|h| eye_centre(&skel, h, &eyes).or_else(|| Some(default_eye(&skel, h)))).unwrap_or(Vec3::new(0.0, 0.0, 120.0))
        }
        View::First => Vec3::ZERO,
    };
    // Third person: per shape, whether the first-person rig takes its place.
    let body_shows: Vec<_> = uses.iter().map(|(i, _)| (view == View::Third).then(|| first_person::show(&world.actors, &a.parts[*i])).flatten()).collect();
    let arms: Vec<_> = uses.iter_mut().zip(&body_shows).map(|((i, u), &show)| {
        body_arm_shapes(u, &mut ctx.models.meshes, show, a.parts[*i].role == "armor")
    }).collect();
    // Per shape, whether it is of the head: the head, the hair and headgear whole; of a
    // suit with a hood, the hood alone (#6525).
    let mut hide: Vec<Vec<bool>> = uses
        .iter_mut()
        .map(|(i, u)| {
            let p = &a.parts[*i];
            let slots = world.actors.armors.get(&p.form).map_or(0, |ar| ar.slots);
            let whole = p.role.starts_with("head") || p.role == "hair" || slots & HEAD_SLOTS != 0;
            let by_shape = view == View::Third && p.role == "armor" && first_person::head_by_shape(slots);
            let head = body_head_shapes(u, &mut ctx.models.meshes, whole, by_shape);
            if by_shape {
                let kept: Vec<&str> = u.part.shapes.iter().zip(&head).filter(|(s, &h)| !h && !s.cap).filter_map(|(s, _)| s.name.as_deref()).collect();
                info!("player {view:?} rig part {} {}: covers the head and the upper body; with the head hidden, {kept:?} stay", p.form, p.model);
            }
            head
        })
        .collect();
    // A head split pushed shapes after the arm flags were made: none of them is an arm.
    let mut arms: Vec<Vec<bool>> = arms.into_iter().zip(&hide).map(|(mut a, h)| {
        a.resize(h.len(), false);
        a
    }).collect();
    let mut part_index: Vec<usize> = uses.iter().map(|(i, _)| *i).collect();
    let mut uses: Vec<PartUse> = uses.into_iter().map(|(_, u)| u).collect();
    let (arm_shapes, extra_arm_part) = prepare_third_person_upper_body(
        view == View::Third && first_person_body, &mut uses, &mut hide, &mut arms, &body_shows, &mut part_index, &mut ctx.models.meshes,
    );
    if view == View::First {
        // The arms take no shadow from the unseen body they are in the middle of.
        for u in &mut uses {
            u.materials = (u.part.shapes.iter().enumerate()).map(|(i, s)| arms_material(&mut ctx.models.materials, u.materials.get(i).unwrap_or(&s.material))).collect();
        }
    }
    // The first-person rig hangs under two nodes that can draw it bigger about the eye
    // ([`place_lens`]).
    let lens = (view == View::First).then(|| {
        let outer = commands.spawn((Name::new("Arms lens"), Transform::IDENTITY, Visibility::Inherited, ChildOf(parent))).id();
        let inner = commands.spawn((Transform::IDENTITY, Visibility::Inherited, ChildOf(outer))).id();
        [outer, inner]
    });
    let parent = lens.map_or(parent, |[_, inner]| inner);
    let spawned = spawn_actor(commands, parent, Transform::from_scale(Vec3::splat(a.race_height as f32)), &skel, &uses);
    commands.entity(spawned.root).insert(Name::new(format!("Player body ({view:?} person)")));
    if view == View::Third {
        crate::codemod_visual::worn_model_extras(commands, &spawned, FormId::PLAYER_REF.0, &uses, |i| {
            let part = &a.parts[part_index[i]];
            world.actors.armors.contains_key(&part.form).then_some(part.form)
        });
    }
    let drawn = (spawned.drawn.iter().zip(&spawned.part_of).zip(&spawned.shape_of))
        .map(|((&entity, &p), &s)| Drawn { entity, head: hide[p][s], arm: extra_arm_part[p] || arm_shapes.contains(&(p, s)) || arms[p][s] })
        .collect();
    if view == View::Third {
        for ((&e, &p), &s) in spawned.drawn.iter().zip(&spawned.part_of).zip(&spawned.shape_of) {
            if uses[p].part.shapes[s].name.as_deref().is_some_and(fnv_actor::mesh::is_light_effect_shape) {
                // Hidden until the light is on (`flashlight::show_pipboy_glow`); a sheet of
                // light casts no shadow.
                commands.entity(e).insert((crate::flashlight::PipBoyLightGlow, Visibility::Hidden, bevy::light::NotShadowCaster));
            }
        }
    }
    let slots: Vec<_> = part_index.iter().map(|&i| biped_part_slots(&world.actors, &a.parts[i])).collect();
    for (&entity, &part) in spawned.drawn.iter().zip(&spawned.part_of) {
        if slots[part] != 0 {
            commands.entity(entity).insert(BipedShape::new(slots[part]));
        }
    }
    // `SwapTexture Player …` draws on these (texture_swap.rs).
    for &entity in &spawned.drawn {
        commands.entity(entity).insert(crate::texture_swap::PlayerShape);
    }
    let mut spawned_forms: Vec<FormId> = Vec::new();
    for &p in &spawned.part_of {
        let form = a.parts[part_index[p]].form;
        if !spawned_forms.contains(&form) {
            spawned_forms.push(form);
        }
    }
    if view == View::First {
        // The arms rig casts no shadow on the world: the third-person body casts the
        // player's.
        for e in &spawned.drawn {
            commands.entity(*e).insert((RenderLayers::layer(ARMS_LAYER), crate::pipboy_ready::PipBoyShape));
        }
        for ((&e, &p), &s) in spawned.drawn.iter().zip(&spawned.part_of).zip(&spawned.shape_of) {
            let shape = &uses[p].part.shapes[s];
            if let Some(part) = shape.name.as_deref().and_then(crate::pipboy_arm::part) {
                // The CPU copy: the pointer is followed onto the posed shape
                // (`pipboy_arm::follow_pointer`). Keep Pip-Boy glow quads unculled so tiny
                // button glow meshes on ARMS_LAYER cannot be frustum-culled after warm-up
                // [design].
                commands.entity(e).insert((part, crate::pipboy_arm::PartMesh(shape.cpu.clone())));
                if matches!(part, crate::pipboy_arm::PipBoyPart::Needle | crate::pipboy_arm::PipBoyPart::TabKnob | crate::pipboy_arm::PipBoyPart::ScrollKnob) {
                    // Which replacer it is, when a control is left still (#9502).
                    let model = crate::pipboy_arm::model_from(&ctx.models.data.vfs, &a.parts[part_index[p]].model);
                    commands.entity(e).insert(crate::pipboy_arm::PartModel(model.into()));
                }
                if matches!(part, crate::pipboy_arm::PipBoyPart::Glow(_)) {
                    commands.entity(e).insert(NoFrustumCulling);
                }
            }
        }
    }
    let folder = a.skeleton.rfind('\\').map_or(String::new(), |i| a.skeleton[..=i].to_string());
    let node = |n: &str| skel.by_name.get(n).copied();
    let weapon_node = node("Weapon");
    let weapon_parent = weapon_node.and_then(|w| skel.parents[w]);
    let (looking, camera, translate) = match view {
        View::First => (node("Bip01 Looking"), node("Camera1st"), node("Bip01 Translate")),
        View::Third => (None, None, None),
    };
    if view == View::First && camera.is_none() {
        return Err(format!("{} has no Camera1st node", a.skeleton));
    }
    let animator = Animator::new(skel.clone(), spawned.nodes, Some("Bip01"));
    Ok(Rig {
        view,
        root: spawned.root,
        lens,
        folder,
        skeleton: a.skeleton.clone(),
        animator,
        clips: HashMap::new(),
        clip_info_by_path: HashMap::new(),
        variants: HashMap::new(),
        overrides: Arc::default(),
        active_clip: None,
        pipboy_clip: None,
        head,
        eye_local,
        looking,
        camera,
        script_turn: None,
        posed_root: None,
        script_used: None,
        translate,
        weapon_node,
        weapon_parent,
        holstered_weapon: None,
        furniture_logged: None, idle_weapon_logged: None,
        attached: weapon_parent,
        weapon_model: None,
        weapon_emitter: None,
        weapon_materials: None,
        weapon_parts: Vec::new(),
        idle_logged: false, crouch_kept: false,
        sights_turned: None,
        muzzle: None,
        muzzle_entity: None,
        casing: None,
        casing_entity: None,
        sighting: None,
        sighting_entity: None,
        sighting2: None,
        sighting2_entity: None,
        scope_eye: None,
        use_lens: false, no_first_person_is: false,
        sight_relief: None,
        sights_line: SightsLine::default(),
        drawn,
        spawned_forms,
        shown: None,
        seen: None,
        furniture: None,
        furniture_over: None,
        since_attack: f32::INFINITY,
        attack_loop: None,
        wound_up: None,
        wound_hit: None,
        attack_eject: None,
        ejected: false,
        carry: None,
    })
}

/// What both rigs play this frame.
struct Frame {
    /// Smooth weapon animations are on. In the first-person rig ([`pose_rig`]): every
    /// clip's fade follows the settling curve (`anim_blend::Layer::smooth`: quick first,
    /// slow at the end, never straight); and the turning-on-the-spot clips are left out
    /// (they started and stopped with every turn of the view, restarting under an aim: "the
    /// animation resets and kinda skips", the seventh playtest; the arms' turn is the sway's).
    inertia: bool,
    /// The real arm-gesture producer owns clip_time, including settle/cancel.
    pipboy_manual: bool,
    /// Eased crouch is on: in the first-person rig a crouch is kept through a jump (no
    /// standing jump or landing clip while sneaking).
    crouch_jump: bool,
    /// With smooth weapon animations: the aim and block clips cross over this long (seconds)
    /// along the settling curve, the same time and curve as the true iron sights' move to
    /// the eye and the zoom, so going down the sights is one motion [design: the owner's
    /// sixth and seventh playtests, 2026-11-14].
    aim_fade: Option<f32>,
    /// While the first-person view goes into a crouch or out of one: the standing and
    /// sneaking clips (idle, movement, aim) cross over this long (seconds), so the view
    /// and the arms' hold change together, slowly (`nvf_play::inertia::MovementInertia::crouch_seconds`).
    stance_fade: Option<f32>,
    /// With smooth weapon animations: the first-person idle and movement clips cross over
    /// this long (seconds), so stopping and starting ease the arms over.
    move_fade: Option<f32>,
    /// With smooth weapon animations, while a weapon is drawn or put away: how far through its
    /// clip the draw or holster is (0–1, along the settling curve: about the clip's own
    /// speed at first, very slow at the end).
    equip_at: Option<f32>,
    /// With smooth weapon animations: how many times its own length the first-person
    /// landing clip takes (`nvf_play::inertia::LAND_STRETCH`, longer for a hard landing
    /// with Landing weight).
    land_stretch: Option<f32>,
    /// With smooth weapon animations: how many times their base times the hands take to
    /// draw, put away, aim and come back from a reload or an attack (the weapon's handling,
    /// `nvf_play::inertia::MovementInertia::hands`).
    hands_pace: Option<f32>,
    dt: f32,
    /// The seconds the player's own aim moves this frame: `dt`, or the real clock's while
    /// VATS mode marks (`nvf_play::vats_mode::aim_seconds`, #6873). The aim and block
    /// clips' cross-overs take the difference on top, so the sights come up and go down
    /// at their usual pace while the rest of the body stays slowed.
    aim_dt: f32,
    stance: Stance,
    dirs: Option<[(Dir, f32); 2]>,
    /// Third-person body motion on, in third person: the third-person rig going to the left
    /// may play the clips of the way to the right mirrored ([`ClipKey::MoveMirrored`]: with no
    /// weapon drawn, where the set's own left clip is no mirror image of its right one).
    mirror_left: bool,
    fast: bool,
    female: bool,
    /// A leg is crippled and the weapon not drawn: standing, the body limps
    /// (`locomotion\hurt\` clips).
    limping: bool,
    /// `SetPCToddler 1`: standing, the body plays the toddler walk animation set.
    toddler: bool,
    /// The weapon prefix, and whether the weapon is out.
    prefix: &'static str,
    /// The weapon's DNAM Hand Grip (1 to 6), `None` for the default.
    grip: Option<u8>,
    drawn: Option<&'static str>,
    hands: WeaponHands,
    airborne: f32,
    landing: bool,
    turn_rate: f32,
    pitch: f32,
    /// The third-person body is drawn in first person: it stays upright whatever the
    /// pitch, as the arms rig alone follows the view.
    upright: bool,
    /// Block held.
    aiming: bool,
    speed: f32,
    /// Sprint share (0–1, `nvf_play::stance::StanceMotion::sprint_share`), so [`movement_rate`]
    /// eases the first-person pistol pace out to the ground-speed match over a sprint (#8380).
    sprint_share: f32,
    /// The attack and reload clips of the weapon, and whether each starts this frame.
    attack: Option<&'static str>,
    reload: Option<&'static str>,
    /// The weapon's jam animation (`JamA`), and whether a shot jammed it since the last
    /// frame (combat, the owner's playtest list 5 item 9).
    jam: Option<&'static str>,
    jam_now: bool,
    attack_now: bool,
    reload_now: bool,
    /// A round-by-round reload starts on a round: the reload clip plays from its start.
    reload_round_now: bool,
    /// How fast the reload clips play (`nvf_play::combat::WeaponAnim::reload_rate`).
    reload_rate: f32,
    /// How fast the attack and the draw and holster clips play
    /// (`nvf_play::combat::WeaponAnim::attack_rate`, `equip_rate`).
    attack_rate: f32,
    equip_rate: f32,
    /// The weapon starts to spin up this frame: its attack clip plays from the start.
    spin_now: bool,
    /// A pull starts a shot that leaves at the clip's `Hit` key (a throw's release): the
    /// attack clip plays from the start now, and the shot does not restart it
    /// (`nvf_play::combat::WeaponAnim::wind_ups`).
    wind_now: bool,
    /// The throw is held at its release (`nvf_play::combat::WeaponAnim::throw_held`): the
    /// wound-up clip waits at its `Hit` key.
    throw_held: bool,
    /// An automatic melee weapon's swing is held (`nvf_play::combat::WeaponAnim::
    /// attack_held`): its attack clip goes round its repeated part until let go.
    attack_held: bool,
}

#[derive(Clone, Copy)]
struct IdleView {
    rotation: Quat,
    preserve_look: bool,
}

/// Where a rig stands in the frame and what it plays beside its own clips.
struct Posed<'a> {
    root: Transform,
    /// The pitch the first-person rig turns by.
    look_pitch: f32,
    /// The idles the rig plays (`idles.rs`).
    special: &'a IdleSlot<Arc<Clip>>,
    sequences: &'a [crate::script_sequences::Sample],
    /// Script-layer blends can use the device-menu clock while the world is held.
    sequence_dt: f32,
    /// Menu real time for first-person seam smoothing while the Pip-Boy arm clip runs
    /// under a held virtual clock (`--menu-pause original`) [design: #2862].
    pipboy_dt: f32,
    /// The Pip-Boy shows: seconds into its clip (first person).
    pipboy: Option<f32>,
    glance: bool,
    /// A script's seek on the currently held first-person device clip.
    pipboy_seek: Option<(&'a str, f32)>,
    /// The Pip-Boy checked (third person): what the player does and the check playing.
    check: Option<(nvf_play::pipboy::glance::Check, &'a mut crate::pipboy_check::CheckPlay)>,
    /// The sway of the arms (first person, `view_sway.rs`).
    sway: SwayPose,
    /// True iron sights (first person, `iron_sights.rs`): how far in (0–1), and the
    /// view's direction in the rig's model space.
    sights: Option<(f32, Vec3)>,
    /// Third-person body motion's turns of the upper body (`third_motion.rs`) and how far
    /// down the sights it is held square to the view (0–1; [`turn_upper_body`]): the
    /// third-person rig in third person, while the motion shows.
    motion: Option<(ThirdMotionPose, f32)>,
}

/// The hand grip clip (`<prefix>handgrip<n>[_<name>].kf`) a rig plays over the aim of a
/// weapon whose WEAP DNAM Hand Grip is `grip` (1 to 6, `None` for DEFAULT): the weapon's
/// own grip, in the first-person arms rig as in the third-person body; `None` plays none.
///
/// - The GECK wiki calls the field "a hand pose animation for 3rd person" [documented:
///   GECK wiki Weapons], but the arms rig's folder ships the same grip clips as the body's
///   (`_1stperson\` beside `_male\`) [observed: Fallout - Meshes.bsa,
///   weapon-data-fields.md §7], and the one first-person grip compared with the original
///   is played there: the frag mine's frames show the left hand out of view and the right
///   thumb over the rim as `_1stperson\1lmhandgrip1.kf` poses them [observed: the game's
///   frames, owner 2026-10-23, animation.md §9.11]. [hypothesis: the original plays the
///   weapon's grip clip in first person too; until #5443 only the body did, so a weapon
///   with its own grip held its type's default left hand in first person: the pre-order
///   Grenade Rifle's left forearm across the gun at the hip. Observer check
///   `5443-first-person-hand-grip`.]
/// - A Land Mine weapon with the default grip is held with its type's grip clip: it puts
///   the left hand out of view and the right thumb over the mine's rim [observed: as
///   above; `1lmhandgrip1.kf` is the type's only grip clip; hypothesis: the game plays it
///   for the weapon's default grip].
fn grip_clip(grip: Option<u8>, prefix: &str) -> Option<u8> {
    grip.or_else(|| (prefix == "1lm").then_some(1))
}

/// The turn and offset (in the hand's frame, game units) a Land Mine weapon is given in
/// the first-person hand over what its clips say [observed: fitted to the game's frames of
/// the frag mine, docs/spec-notes/animation.md §9.11].
fn land_mine_grip() -> (Quat, Vec3) {
    (Quat::from_rotation_x(240f32.to_radians()), Vec3::new(4.4, -3.9, 4.5))
}

// Shared by ordinary and direct arm poses: the real Animator samples the clip
// at this absolute time; it never advances an owned finger pose on its own.
fn set_pipboy_layer(a: &mut Animator, clip: &Arc<Clip>, time: f32) {
    let i=a.want(clip,TAG_PIPBOY,1.0,Mode::Once,0.0);
    (a.layers[i].rate,a.layers[i].time)=(0.0,time);
}
fn ease_pipboy_layer(a:&mut Animator,time:f32) {
    for layer in a.layers.iter_mut().filter(|layer|layer.tag==TAG_PIPBOY) {
        (layer.weight,layer.ease)=(1.0,pipboy_ease(time));
    }
}

/// First person, the pistols' (`1hp`) movement clips: their pace at the gait's full speed in
/// any direction, times their own clock, walking and running [design: fitted to the
/// original's 9mm Pistol, animation.md §9.5 and #4941: 1.94 steps a second walking forward over
/// `1hpforward.kf`'s 1.267 s (2 / 1.267 × 1.23), 2.18 back over `1hpbackward.kf`'s 1.133 s
/// (2.17), 1.88–2.06 sideways over `1hpleft.kf`'s 1.200 s (2.05); 2.81–2.91 running over
/// `1hpfastforward.kf`'s 0.800 s (2 / 0.8 × 1.144 = 2.86)]. Matched to the ground speed (as
/// the third person and every other clip are) they stepped 1.68 and 2.38. The original's
/// own speeds with the pistol out (76.8 forward, 83.1 back, 62.3 sideways, 309.1 running
/// [observed: physics.md §6.3]) don't give its rates; the clips' cycles do, in every
/// direction (animation.md §9.5).
const FIRST_PERSON_PISTOL_WALK_PACE: f32 = 1.23;
const FIRST_PERSON_PISTOL_RUN_PACE: f32 = 1.144;

/// The first-person movement clips' rate where the original's pace is known to differ from
/// the ground-speed match: a pistol drawn (`drawn`, the movement clips' own prefix: a
/// holstered pistol plays the unarmed `mt` clips), standing, the adult's unhurt clips. It
/// scales with `speed` over the gait's full speed that way (`MoveSpeeds::OBSERVED`, backwards
/// `BACK_SPEED_FRACTION` of it by `back_share` as `nvf_play::player::velocity` does), so a
/// slower or faster player (armour, perks) steps in proportion; over a sprint,
/// [`movement_rate`] eases it out to the ground-speed match (#8380). `full` has to stay the
/// player's own full speed: once `nvf_play` moves at the original's slower speeds with a
/// weapon out, it follows them, or the bob slows with the speed. `None` elsewhere: third
/// person, limping (no weapon is drawn then since #5116, so not with a pistol), the toddler, sneaking,
/// swimming, other weapons [design: unobserved there, #4941].
fn first_person_pace(first_person: bool, drawn: Option<&str>, stance: Stance, unhurt_adult: bool, fast: bool, speed: f32, back_share: f32) -> Option<f32> {
    if !first_person || drawn != Some("1hp") || stance != Stance::Stand || !unhurt_adult {
        return None;
    }
    let speeds = nvf_play::player::MoveSpeeds::OBSERVED;
    let back = back_share.clamp(0.0, 1.0) * (1.0 - nvf_play::player::BACK_SPEED_FRACTION);
    let full = if fast { speeds.run } else { speeds.walk } * (1.0 - back);
    let pace = if fast { FIRST_PERSON_PISTOL_RUN_PACE } else { FIRST_PERSON_PISTOL_WALK_PACE };
    Some((pace * speed / full).clamp(0.25, 2.5))
}

/// The movement clips' playback rate: the ground-speed match (`speed / expected_speed`,
/// clamped to `0.25..=2.5`), or [`first_person_pace`] where the original's first-person
/// pistol pace differs (#4941). Over a sprint (`sprint_share` in `0..=1`), eases the
/// first-person pistol pace out to the ground-speed match so the original's run multiplier
/// does not stack on top of the sprint's speed (#8380) [design].
fn movement_rate(speed: f32, expected_speed: f32, pace: Option<f32>, sprint_share: f32) -> f32 {
    if !expected_speed.is_finite() || expected_speed <= 1.0 {
        return 1.0;
    }
    let matched = if speed.is_finite() {
        (speed / expected_speed).clamp(0.25, 2.5)
    } else {
        1.0
    };
    match pace {
        Some(p) if p.is_finite() => {
            let s = if sprint_share.is_finite() {
                sprint_share.clamp(0.0, 1.0)
            } else {
                0.0
            };
            p * (1.0 - s) + matched * s
        }
        _ => matched,
    }
}

/// The backward share of the movement as `nvf_play::player::velocity` takes it (the backward
/// component over the direction's length), from the clips' weights; 0 when not moving back.
fn back_share(dirs: Option<[(Dir, f32); 2]>) -> f32 {
    dirs.map_or(0.0, |[a, b]| {
        let len = a.1.hypot(b.1);
        if a.0 == Dir::Backward && len > 1e-6 { a.1 / len } else { 0.0 }
    })
}

/// Sneaking in first person, keep the crouch under an idle on the first-person rig that
/// does not hold the view (a script's item use, B42 Interact, Inject and Loot; an
/// activation's drink): lay `crouch` ([`ClipKey::Crouch`], `None` when not sneaking or
/// the rig's folder has no crouch) over the rig's clips while such an idle shows, and
/// after it until the idle has faded out and the stance's own idle is back in full. Returns whether it is
/// laid. Call between [`Animator::begin`] and [`Animator::end`], after the frame's other
/// clips are asked for.
///
/// Once an idle covers the rig its other clips are not played, the sneaking ones with
/// them, and the view rose the 40 units they lower `Bip01 NonAccum` by; it came down
/// again as the idle faded out (player report R-CSSYCXFY, #8917: B42 Interact, Inject
/// and Loot "stand up abruptly before crouching back down") [design: the crouch is the
/// player's stance, which no idle asked to change; what the original does with a
/// standing idle played while crouched is observer check 8917-idle-while-crouched].
/// The crouch takes the node outright, so an idle that keys `Bip01 NonAccum` itself
/// moves it no more while the player sneaks; a scene that holds the view ([`crate::idles::Playing::holds`])
/// places the view itself and keeps it. Only the pose: the sneaking itself (what
/// detection reads) is the controls', which no idle touches.
fn crouch_under_idle(a: &mut Animator, crouch: Option<&Arc<Clip>>, special: &IdleSlot<Arc<Clip>>) -> bool {
    let Some(clip) = crouch else { return false };
    // A scene that holds the view places it itself, also while the idle before it fades
    // out and after it: its layer is an idle's too, so the settling below would keep the
    // crouch over it for the whole scene.
    if special.shown().any(|(p, _)| p.holds) {
        return false;
    }
    let under_idle = special.shown().any(|(p, _)| !p.holds);
    // After the idle the crouch stays until the idle's own layer has faded out (it may key
    // the node, above the stance's clips) and the stance's idle is back in full (what of
    // the node the stance's clips do not take yet would be the bind pose's).
    let idle_layer = a.layers.iter().any(|l| (TAG_SPECIAL..TAG_SPECIAL + 1000).contains(&l.tag));
    let stance_short = a.layers.iter().find(|l| l.tag == TAG_IDLE && !l.is_leaving()).is_none_or(|l| l.ease < 1.0);
    let settling = a.layer(clip, TAG_CROUCH).is_some() && (idle_layer || stance_short);
    if !(under_idle || settling) {
        return false;
    }
    // At once: under it the stance's clips put the node where the crouch does.
    a.want(clip, TAG_CROUCH, 1.0, Mode::Loop, 0.0);
    true
}

/// Pose `rig` for the frame, apply the weapon events, place it at its root; returns the
/// eye (game space): the camera node in first person, between the eyes in third. With
/// it, in first person while an idle drives the camera node, the node's rotation (game
/// space): the view the animation gives.
///
/// Once an idle covers the rig (it has faded in, or fades in over the idle before it)
/// the rig's other clips are not played: a special idle takes the place of what the body
/// would do by itself [hypothesis: the clips of the opening share track priorities with
/// the standing idle, so both cannot play; idles.md §4]. Sneaking, the crouch stays
/// under it ([`crouch_under_idle`]).
fn pose_rig(rig: &mut Rig, f: &Frame, events: &[HandEvent], posed: Posed, ctx: &mut ActorCtx, (transforms, parents, script_edited): (&mut Query<&mut Transform>, &Query<&ChildOf>, &ScriptEditedQuery)) -> Option<(Vec3, Option<IdleView>)> {
    let Posed { root, look_pitch, special, sequences, sequence_dt, pipboy_dt, pipboy, glance, pipboy_seek, check, sway, sights, motion } = posed;
    let motion = motion.filter(|_| rig.view == View::Third);
    rig.carry = None;
    let pipboy = pipboy.filter(|_| rig.view == View::First).and_then(|t| Some((rig.clip(ctx, ClipKey::PipBoy(f.female))?, t)));
    let fist = pipboy.as_ref().filter(|_| glance).and_then(|(_, t)| {
        let hold = rig.clip(ctx, ClipKey::Aim(Stance::Stand, "h2h", Aim::Level, false))?;
        Some((hold, glance_ease(*t)))
    });
    let check = check.filter(|_| rig.view == View::Third).and_then(|(want, play)| {
        use nvf_play::pipboy::glance::Check;
        let kind = play.clip_for(want);
        let Some(c) = (kind != Check::None).then(|| rig.clip(ctx, ClipKey::PipBoyCheck)).flatten() else {
            *play = crate::pipboy_check::CheckPlay::default();
            return None;
        };
        let keys = crate::pipboy_check::CheckKeys::read(c.clip.length(), &c.clip.text_keys);
        let before = *play;
        let step = play.step(want, f.dt, keys);
        if play.closing && !before.closing {
            info!("player {:?} rig: Pip-Boy check {:?} put away {:.2} s into its clip (arm up at {:.2} s), going on from {:.2} s", rig.view, play.kind, before.t, keys.up, play.t);
        }
        if before.kind != play.kind {
            if play.kind == Check::None && before.closing {
                info!("player {:?} rig: Pip-Boy check {:?} gone {:.2} s after it was put away", rig.view, before.kind, before.out + f.dt);
            } else {
                info!("player {:?} rig: Pip-Boy check {:?} -> {:?}", rig.view, before.kind, play.kind);
            }
        }
        let (t, w) = step?;
        Some((c, t, w))
    });
    let draw = rig.clip(ctx, ClipKey::Equip(f.stance, f.prefix, true));
    let put_away = rig.clip(ctx, ClipKey::Equip(f.stance, f.prefix, false));
    let holster = rig.clip(ctx, ClipKey::Holster(f.stance, f.prefix));
    let skel = rig.animator.skel.clone();
    let bone = |name: &str| skel.by_name.get(name).copied();
    for ev in events {
        match ev {
            // At the Equip Speed perks' rate (Quick Draw), as the hands time it.
            // With movement inertia in first person the clip shows at once and the arms ease
            // across the step to its first pose (`Animator::smooth_jump`); its share is then
            // the hand-over's (`EQUIP_HANDOVER_FROM`).
            HandEvent::StartDraw => {
                if let Some(c) = &draw {
                    let warped = f.inertia && rig.view == View::First && f.equip_at.is_some();
                    let l = rig.animator.restart(&c.clip, TAG_EQUIP, 1.0, Mode::Once, if warped { 0.0 } else { c.fade() });
                    rig.animator.layers[l].rate = f.equip_rate;
                    if warped {
                        rig.animator.smooth_jump();
                    }
                }
            }
            HandEvent::StartHolster => {
                if let Some(c) = &put_away {
                    let warped = f.inertia && rig.view == View::First && f.equip_at.is_some();
                    let l = rig.animator.restart(&c.clip, TAG_EQUIP, 1.0, Mode::Once, if warped { 0.0 } else { c.fade() });
                    rig.animator.layers[l].rate = f.equip_rate;
                    if warped {
                        rig.animator.smooth_jump();
                    }
                }
            }
            // The holstered weapon's clip goes at once; with movement inertia in first person
            // the arms ease across what it held (the flamer's draw: a 7 to 86 units/s step at the
            // hand-over, the trace `movement-inertia-trace-weapons`, 2026-11-15).
            HandEvent::ToHand => {
                rig.animator.cut(TAG_HOLSTER);
                if f.inertia && rig.view == View::First && f.equip_at.is_some() {
                    rig.animator.smooth_jump();
                }
            }
            HandEvent::ToHolster | HandEvent::Drawn | HandEvent::Holstered => {}
        }
    }
    // In the hand, the `Weapon` node rests where the draw clip leaves it: the aim and
    // movement clips of some types (`2hh`, `1hp`) do not drive it, and the draw, attack
    // and reload clips that do agree on the place [observed: animation.md §9.7;
    // hypothesis: the game leaves the node where the last clip put it].
    let drawn_weapon = rig.weapon_node.and_then(|n| draw.as_ref().filter(|_| f.hands.in_hand)?.weapon_end(skel.locals[n]));
    // So do the weapon's parts the draw clip moves: the 9mm pistol's hammer stays cocked
    // while held, as its draw clip leaves it; the aim clip does not key it [observed:
    // animation.md §9.8, the game's 9mm cocked at idle in the owner's screenshot].
    rig.animator.set_extra_rest(draw.as_ref().filter(|_| f.hands.in_hand).map(|c| &c.clip));
    // In the hand, the weapon hangs from the bone the draw clip's `prn:` names (`Bip01 R
    // ForeTwist` for fists, `Bip01 R Hand` for a rifle), taken from the draw clip of the
    // weapon held now: a weapon equipped while another is out (a script's EquipItem after
    // the fists were drawn) hangs from its own draw clip's bone, not the last one's
    // (before 2026-10-20 the bone was taken only when a draw put the weapon in the hand,
    // and a varmint rifle given after drawing the fists hung from the forearm, below the
    // first-person view).
    if f.hands.in_hand {
        rig.weapon_parent = draw.as_ref().and_then(|c| c.keys.prn.as_ref()).and_then(|(_, b)| bone(b)).or_else(|| bone("Bip01 R Hand"));
        rig.holstered_weapon = None;
    } else {
        // The holster clip's `prn:` names the holster bone [observed: `Bip01 Pelvis` for
        // pistols, `Bip01 Spine2` for rifles, `Bip01 Translate` in first person]; the
        // unequip clip's says the same.
        let from_keys = holster.as_ref().and_then(|c| c.keys.prn.as_ref()).or_else(|| put_away.as_ref().and_then(|c| c.keys.prn.as_ref()));
        if let Some(b) = from_keys.and_then(|(_, b)| bone(b)) {
            rig.weapon_parent = Some(b);
        }
        rig.holstered_weapon = rig.weapon_node.and_then(|n| holster.as_ref()?.weapon_end(skel.locals[n]));
    }
    // Holstered, the `Weapon` node rests where the holster clip holds it: a special idle
    // with no `Weapon` track (the drink from water, `3rdPersonActWater`) takes the place
    // of the holster clip (below), and at the node's bind transform (its place under the
    // right hand) a rifle on the back swung round to the front of the body [observed in
    // NVForever: player report R-8543PPDX, #7149; the same fix as on furniture, #3612].
    if let Some(n) = rig.weapon_node {
        rig.animator.set_rest(n, weapon_rest(f.hands.in_hand, drawn_weapon, rig.holstered_weapon));
    }

    // The frame's clips.
    let mut want: Vec<(Arc<ClipInfo>, u32, f32, Mode)> = Vec::with_capacity(8);
    if let Some(c) = rig.clip(ctx, ClipKey::Idle(f.stance, f.limping, f.toddler)) {
        want.push((c, TAG_IDLE, 1.0, Mode::Loop));
    }
    let mut expected_speed = 0.0;
    let main_dir = f.dirs.map(|w| if w[0].1 >= w[1].1 { w[0].0 } else { w[1].0 });
    // A crouched jump in first person keeps the crouch: no jump clip, and the crouched walk
    // plays on through the air. The weapons' jump clips stand the body up, and so does the
    // unarmed sneaking one (the eye 118 units over the feet instead of 78), which drew the
    // view up mid-jump and back down after it; and dropping the walk for the idle after
    // 0.15 s in the air lifted the eye 9 units on a hop off a slope [design: the owner's
    // fifth playtest, 2026-11-14: "jumping from crouch … looks like the character stands and
    // then jumps"; tenth: "sometimes still"; the trace `movement-inertia-trace-crouch-jump`].
    let first_inertia = f.inertia && rig.view == View::First;
    // The body drawn under the arms keeps it too: stood up by its jump clip, with the view
    // still at the crouched eye, it was in front of the camera (#9768).
    let keep_crouch = f.crouch_jump && (rig.view == View::First || f.upright) && f.stance == Stance::Sneak;
    if f.airborne >= AIRBORNE_LOOP && !keep_crouch {
        if let Some(c) = rig.clip(ctx, ClipKey::Jump(f.stance, f.drawn, main_dir, false)) {
            want.push((c, TAG_JUMP, 1.0, Mode::Loop));
        }
    } else if let Some(w) = f.dirs {
        let mirrored = f.mirror_left && rig.view == View::Third && w[1].0 == Dir::Left;
        for (i, (dir, weight)) in w.into_iter().enumerate() {
            if weight <= 0.0 {
                continue;
            }
            let key = ClipKey::Move(f.stance, f.female, f.fast, dir, f.drawn, f.limping, f.toddler);
            let c = if mirrored { rig.clip(ctx, ClipKey::MoveMirrored(f.stance, f.female, f.fast, dir, f.drawn, f.limping, f.toddler)).or_else(|| rig.clip(ctx, key)) } else { rig.clip(ctx, key) };
            if let Some(c) = c {
                expected_speed += weight * c.speed.unwrap_or(0.0);
                want.push((c, TAG_MOVE + i as u32, weight, Mode::Synced));
            }
        }
    } else if f.turn_rate.abs() > TURN_RATE && !first_inertia && !nvf_play::tweaks::NO_TURN_CLIP.load(std::sync::atomic::Ordering::Relaxed) {
        // (The player's No Turning Animation tweak plays none, docs/design/tweaks.md.)
        // Heading grows clockwise: a negative rate turns left.
        if let Some(c) = rig.clip(ctx, ClipKey::Turn(f.stance, f.drawn, f.turn_rate < 0.0, f.limping, f.toddler)) {
            want.push((c, TAG_TURN, 1.0, Mode::Loop));
        }
    }
    // The player's No Landing Animation tweak plays none (docs/design/tweaks.md).
    if f.landing && !keep_crouch && !nvf_play::tweaks::NO_LAND_CLIP.load(std::sync::atomic::Ordering::Relaxed) {
        if let Some(c) = rig.clip(ctx, ClipKey::Jump(f.stance, f.drawn, main_dir, true)) {
            rig.animator.restart(&c.clip, TAG_LAND, 1.0, Mode::Once, c.fade());
        }
    }
    // First person pitches the whole arms rig instead of bending the body.
    let sights_clips = rig.sights_clips(f.aiming);
    let aim_w = match rig.view {
        View::Third if !f.upright => aim_weights(f.pitch),
        _ => [(Aim::Level, 1.0), (Aim::Up, 0.0), (Aim::Down, 0.0)],
    };
    // With movement inertia the first-person hold is asked for through the draw too, under
    // the draw clip (which outranks it): when the draw ends the hold is already there.
    // Asked for only after it, it was still fading in as the draw clip faded out, and the
    // arms-down idle showed through: the gun went down and came up again (seventh playtest).
    // Putting the weapon away the arms go to the arms-down pose under the clip instead (below).
    let holding = if first_inertia { f.hands.phase == WeaponPhase::Drawing || (f.hands.in_hand && f.hands.phase != WeaponPhase::Holstering) } else { f.hands.in_hand && f.hands.phase != WeaponPhase::Drawing };
    if holding {
        if f.aiming && blocks(f.prefix) {
            if let Some(c) = rig.clip(ctx, ClipKey::Block(f.stance, f.prefix)) {
                want.push((c, TAG_AIM, 1.0, Mode::Loop));
            }
        } else {
            for (i, (aim, w)) in aim_w.into_iter().enumerate() {
                // The level clip plays at any weight: the up and down clips of rifles
                // and two-handed melee weapons drive the spine only, so the arms are the
                // level clip's alone and both hands stay on the weapon [observed:
                // animation.md §9.6].
                if w <= 0.0 && aim != Aim::Level {
                    continue;
                }
                if let Some(c) = rig.clip(ctx, ClipKey::Aim(f.stance, f.prefix, aim, sights_clips)) {
                    want.push((c, TAG_AIM + i as u32, w, Mode::Loop));
                }
            }
            // The weapon type's idle, its weapon-part tracks only, going round under the
            // rest: the Ripper's chain runs while it is in hand [observed: `1hmidle.kf`
            // of both rigs keys the teeth, `1hmaim.kf` and the attack clips do not;
            // hypothesis: that the original plays the type's idle with the weapon out,
            // as its name says; #5805].
            if let Some(c) = rig.clip(ctx, ClipKey::WeaponParts(f.stance, f.prefix)) {
                want.push((c, TAG_WEAPON_PARTS, 1.0, Mode::Loop));
            }
            // The weapon's hand grip clip over the aim, in both rigs ([`grip_clip`], #5443).
            if let Some(c) = grip_clip(f.grip, f.prefix).and_then(|n| rig.clip(ctx, ClipKey::Grip(f.prefix, n))) {
                want.push((c, TAG_GRIP, 1.0, Mode::Loop));
            }
        }
    }
    // With movement inertia in first person the arms-down pose is under the put-away clip all
    // through it, so the clip hands over to it as it ends (below).
    if !f.hands.in_hand || (first_inertia && f.hands.phase == WeaponPhase::Holstering) {
        if let Some(c) = &holster {
            want.push((c.clone(), TAG_HOLSTER, 1.0, Mode::Once));
        }
    }
    if f.hands.in_hand && (f.attack_now || f.spin_now || f.wind_now) {
        if let Some(c) = f.attack.and_then(|a| rig.clip(ctx, ClipKey::Attack(f.stance, f.prefix, a, sights_clips))) {
            // A clip with a `Loop` key plays on through the shots that follow while it
            // runs (a minigun's spin) instead of starting again at each, going round from
            // its `Fire` key to its `Loop` key [documented: GECK wiki NiTextKeyExtraData,
            // combat.md §4.2; observed: the barrel turns at one speed between the two,
            // animation.md §9.8]. A spin-up starts it from the beginning, so the first
            // shot, which combat holds back until then, meets the `Fire` key.
            rig.attack_loop = c.keys.hit.zip(c.keys.loop_end).filter(|(from, to)| from < to).map(|(from, to)| (from - c.clip.start, to - c.clip.start));
            rig.attack_eject = c.keys.eject.map(|e| (c.clip.clone(), e - c.clip.start));
            let playing = rig.animator.layers.iter().any(|l| l.tag == TAG_ATTACK && Arc::ptr_eq(&l.clip, &c.clip) && !l.finished());
            // The shot of a wind-up that started this clip plays on in it.
            let wound = f.attack_now && !f.wind_now && rig.wound_up.take().is_some_and(|w| Arc::ptr_eq(&w, &c.clip)) && playing;
            let going = !f.spin_now && !f.wind_now && (wound || (rig.attack_loop.is_some() && playing));
            if f.wind_now {
                rig.wound_up = Some(c.clip.clone());
                rig.wound_hit = c.keys.hit.map(|h| h - c.clip.start);
                info!("player {:?} rig: {} starts at the pull; the shot leaves at its Hit key", rig.view, c.path);
            }
            if !going {
                // At the attack's rate: the weapon's multipliers and the Modify Attack Speed
                // perks, as combat times the shot. With movement inertia in first person the
                // clip starts at once and the arms ease across the jump back to its start
                // (`Animator::smooth_jump`): its kick shows whole, with no snap between shots
                // [design: the owner's eighth playtest, 2026-11-14, "the jump is not instant to
                // the next recoil point"].
                let l = rig.animator.restart(&c.clip, TAG_ATTACK, aim_w[0].1, Mode::Once, if first_inertia { 0.0 } else { ATTACK_FADE });
                if first_inertia {
                    rig.animator.smooth_jump();
                }
                rig.animator.layers[l].rate = f.attack_rate;
                debug!("player {:?} rig: {} moves the weapon's {:?}", rig.view, c.path, rig.animator.extra_driven(&c.clip));
                // The attack's own up and down forms keep the body bent with the pitch while
                // it plays, as the aim's do [observed: `2hrattackleftup.kf`, §9.6].
                for (i, (aim, w)) in aim_w.into_iter().enumerate().skip(1) {
                    let tag = TAG_ATTACK + i as u32;
                    rig.animator.cut(tag);
                    if let Some(v) = (rig.view == View::Third).then(|| rig.variant(ctx, &c, aim)).flatten() {
                        let l = rig.animator.restart(&v.clip, tag, w, Mode::Once, ATTACK_FADE);
                        rig.animator.layers[l].rate = f.attack_rate;
                    }
                }
            }
            // A spin-up is not a shot: the clip runs on to its `Fire` key by itself.
            if f.attack_now {
                rig.since_attack = 0.0;
            }
        }
    }
    // A reload: its clip, or the opening clip of one that loads round by round; then the
    // reload clip from its start for each round, running on past its `Hit` key to close
    // the weapon after the last (`fnv_combat::attack`).
    if f.hands.in_hand && (f.reload_now || f.reload_round_now) {
        let open = f.reload_now && !f.reload_round_now;
        let key = |r| if open { ClipKey::ReloadOpen(f.stance, f.prefix, r) } else { ClipKey::Reload(f.stance, f.prefix, r) };
        let found = f.reload.and_then(|r| rig.clip(ctx, key(r)).or_else(|| rig.clip(ctx, ClipKey::Reload(f.stance, f.prefix, r))));
        if let Some(c) = found {
            // A round follows straight on from the opening clip or the last round: no
            // fade back through the held pose [hypothesis: the clips are made to chain,
            // the opening's end and the round's `Hit` close to its start pose].
            let fade = if f.reload_round_now || first_inertia { 0.0 } else { c.fade() };
            let layer = rig.animator.restart(&c.clip, TAG_RELOAD, 1.0, Mode::Once, fade);
            // With movement inertia in first person the arms ease into the reload as across a
            // loop's seam: the clip plays whole from its start, the step to it dies away.
            if first_inertia {
                rig.animator.smooth_jump();
            }
            // At the player's reload rate, as the cycle times it (Agility, Rapid Reload).
            rig.animator.layers[layer].rate = f.reload_rate;
            // The weapon shapes whose material it drives (That Gun's `##Lights:0` glow, #5822).
            let colours: Vec<&str> = c.clip.materials.iter().map(|m| m.shape.as_str()).collect();
            info!("player {:?} rig: {} moves the weapon's {:?} and drives the material of {colours:?} (reload at x{:.2})", rig.view, c.path, rig.animator.extra_driven(&c.clip), f.reload_rate);
        }
    }
    // A jam: the weapon's jam clip (`1hpjama.kf`), played once on the reload layer as a
    // reload is [observed: the clips sit beside the reload clips in both rigs' folders].
    if f.hands.in_hand && f.jam_now {
        if let Some(c) = f.jam.and_then(|j| rig.clip(ctx, ClipKey::Reload(f.stance, f.prefix, j))) {
            rig.animator.restart(&c.clip, TAG_RELOAD, 1.0, Mode::Once, if first_inertia { 0.0 } else { c.fade() });
            if first_inertia {
                rig.animator.smooth_jump();
            }
            debug!("player {:?} rig: jam clip {}", rig.view, c.path);
        }
    }
    if matches!(f.hands.phase, WeaponPhase::Drawing | WeaponPhase::Holstering) {
        let c = if f.hands.phase == WeaponPhase::Drawing { &draw } else { &put_away };
        if let Some(c) = c {
            want.push((c.clone(), TAG_EQUIP, 1.0, Mode::Once));
        }
    }
    // Record the rig's main body clip (movement/jump/turn, else standing idle) for
    // `anim_state.rs` (`GetPlayingAnimSequencePaths`, `GetAnimationAttributes`).
    let main_clip = want
        .iter()
        .filter(|(_, tag, _, _)| *tag == TAG_JUMP || (*tag >= TAG_MOVE && *tag < TAG_MOVE + 4) || *tag == TAG_TURN)
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .or_else(|| want.iter().find(|(_, tag, _, _)| *tag == TAG_IDLE));
    rig.active_clip = main_clip.map(|(c, ..)| (c.path.clone(), c.clip.clone()));
    rig.pipboy_clip = pipboy.as_ref().map(|(c, _)| (c.path.clone(), c.clip.clone()));
    let covered = special.covers();
    // Once per idle that covers the rig with the weapon holstered: where the weapon hangs.
    let idle_serial = special.cur.as_ref().filter(|_| covered && !f.hands.in_hand).map(|c| c.serial);
    if let (Some(serial), Some(n)) = (idle_serial.filter(|s| rig.idle_weapon_logged != Some(*s)), rig.weapon_node) {
        rig.idle_weapon_logged = Some(serial);
        let on = rig.weapon_parent.and_then(|b| skel.names.get(b).cloned().flatten()).unwrap_or_default();
        let rest = rig.animator.rest_pose(n);
        let place = if rest.is_some() && rest == rig.holstered_weapon { "at the holster clip's place" } else { "at its bind transform" };
        info!("player {:?} rig: during an idle, the holstered weapon hangs from {on} {place}", rig.view);
    }
    // Sneaking in first person: the crouch an idle on the rig keeps ([`crouch_under_idle`]).
    let crouch = (rig.view == View::First && f.stance == Stance::Sneak).then(|| rig.clip(ctx, ClipKey::Crouch)).flatten();
    let a = &mut rig.animator;
    a.begin();
    let is_aim = |tag: u32| (TAG_AIM..TAG_AIM + 3).contains(&tag);
    let is_move = |tag: u32| tag == TAG_IDLE || (TAG_MOVE..TAG_MOVE + 4).contains(&tag);
    // An aim clip coming in over another aim clip (the hold to the sights, to a block and
    // back) crosses over the aim's time. One coming in with none there (after a draw)
    // keeps its own, short time: over the aim's, slower than the draw clip leaves, the
    // arms-down idle showed through and the gun went down and came up again (the seventh
    // playtest: "starts pulling out the gun then quickly retracts it").
    let aim_crossing = a.layers.iter().any(|l| is_aim(l.tag) && l.ease > 0.0);
    // The fades with movement inertia, first person: a crouch's, the aim's, a start's or
    // stop's, else the clip's own.
    let crouch_fade = |tag: u32| f.stance_fade.filter(|_| rig.view == View::First && (is_aim(tag) || is_move(tag)));
    let fade_for = |tag: u32| -> Option<f32> {
        if let Some(t) = crouch_fade(tag) {
            return Some(t);
        }
        if !first_inertia {
            return f.aim_fade.filter(|_| is_aim(tag) && aim_crossing);
        }
        match (f.aim_fade, f.move_fade) {
            (Some(t), _) if is_aim(tag) && aim_crossing => Some(t),
            (_, Some(t)) if is_move(tag) => Some(t),
            _ => None,
        }
    };
    for (c, tag, w, mode) in want.iter().filter(|_| !covered) {
        let fade = if *tag == TAG_HOLSTER { 0.0 } else { fade_for(*tag).unwrap_or_else(|| c.fade()) };
        let l = a.want(&c.clip, *tag, *w, *mode, fade);
        if *tag == TAG_EQUIP {
            a.layers[l].rate = f.equip_rate;
        }
    }
    let aims_in = a.layers.iter().any(|l| is_aim(l.tag));
    // The layers leaving take the same times, and with movement inertia every first-person
    // fade follows the settling curve.
    for l in a.layers.iter_mut() {
        if let Some(t) = fade_for(l.tag) {
            l.fade_out = t;
        }
        // A draw's or a holster's clip keeps a straight fade: the hand-over sets it (below).
        if (first_inertia && l.tag != TAG_EQUIP) || (f.aim_fade.is_some() && is_aim(l.tag)) || crouch_fade(l.tag).is_some() {
            l.smooth = true;
        } else if !first_inertia && l.tag < TAG_SPECIAL {
            // None of the rules above holds now (Animation Smoothing, Weapon Handling's aim or
            // the eased crouch switched off, or the crouch done): the rig's own layers take
            // the clips' own straight fade again. Kept, a layer that stays (the idle, a drawn
            // weapon's hold) faded the switched-off way for the rest of the session: the hold
            // crossed over to the sights along the settling curve over the aim's 0.6 s. A layer
            // already leaving keeps its way out, but one left to the draw's hand-over (which
            // no longer runs) goes at the clips' pace instead of never.
            if !l.is_leaving() {
                l.straighten();
                l.fade_out = DEFAULT_FADE;
            } else if !l.fade_out.is_finite() {
                l.fade_out = DEFAULT_FADE;
            }
        }
        // A draw's or a holster's clip lets go slowly: its last pose is not the pose that
        // follows (the arms down after a holster), and over its own short time the
        // hand-over was a second movement.
        if let (true, TAG_EQUIP, Some(t)) = (first_inertia, l.tag, f.move_fade) {
            // A draw's clip with the hold coming in: it goes as the hold comes (below).
            l.fade_out = if aims_in && draw.as_ref().is_some_and(|c| Arc::ptr_eq(&c.clip, &l.clip)) { f32::INFINITY } else { t };
        }
        // A reload, a jam or an attack ending: the arms go back to the hold slowly, along
        // the settling curve, the heavier the weapon the slower (`Frame::hands_pace`).
        if let (true, Some(pace)) = (first_inertia, f.hands_pace) {
            if l.tag == TAG_RELOAD {
                l.fade_out = nvf_play::inertia::RELOAD_OUT_SECONDS * pace;
            } else if (TAG_ATTACK..TAG_ATTACK + 3).contains(&l.tag) {
                l.fade_out = nvf_play::inertia::ATTACK_OUT_SECONDS * pace;
            }
        }
    }
    // A draw or a holster with smooth weapon animations: the clip is played by its place,
    // its motion along the settling curve (`ClipMotion`: `at` is the share of the motion
    // done), and a jump of the clip's own pose is eased across.
    if let Some(at) = f.equip_at {
        let c = if f.hands.phase == WeaponPhase::Drawing { &draw } else { &put_away };
        let mut jumped = false;
        let skel = a.skel.clone();
        for l in a.layers.iter_mut().filter(|l| l.tag == TAG_EQUIP) {
            let len = l.clip.length();
            let x = match c.as_ref().filter(|c| Arc::ptr_eq(&c.clip, &l.clip)) {
                Some(c) => {
                    let x = c.motion(&skel).time_for(at);
                    jumped |= len > 0.0 && c.motion(&skel).jumps_between(l.time / len, x);
                    x
                }
                None => at.clamp(0.0, 1.0),
            };
            (l.time, l.rate) = (x * len, 0.0);
        }
        if jumped {
            a.smooth_jump();
        }
    } else {
        // Played by its rate again (Smooth weapon animations switched off part-way): the
        // clip goes on from where it is instead of holding the place it was put at.
        for l in a.layers.iter_mut().filter(|l| l.tag == TAG_EQUIP && l.rate == 0.0) {
            l.rate = f.equip_rate;
        }
    }
    // Clips that play once to their end once started: landing, attack, reload.
    for (tag, w) in [(TAG_LAND, 1.0), (TAG_ATTACK, aim_w[0].1), (TAG_ATTACK + 1, aim_w[1].1), (TAG_ATTACK + 2, aim_w[2].1), (TAG_RELOAD, 1.0)] {
        if let Some(c) = a.layers.iter().find(|l| l.tag == tag && !l.finished()).map(|l| l.clip.clone()).filter(|_| !covered) {
            a.want(&c, tag, w, Mode::Once, 0.0);
        }
    }
    // A landing with movement inertia: the clip is played by its place along
    // `land_curve` over a longer time, so the view dips at the clip's own pace from the
    // landing frame on and stands up slowly to a soft end (at the clip's own pace the
    // standing up took 0.4 s).
    if let (View::First, Some(stretch)) = (rig.view, f.land_stretch) {
        for l in a.layers.iter_mut().filter(|l| l.tag == TAG_LAND && !l.finished()) {
            let length = l.clip.length().max(1e-3);
            let u = nvf_play::inertia::land_curve_inv((l.time / length).clamp(0.0, 1.0), stretch) + f.dt.max(0.0) / (length * stretch.max(1.0));
            (l.time, l.rate) = (nvf_play::inertia::land_curve(u, stretch) * length, 0.0);
        }
    } else {
        // Played by its clock again (Movement Inertia switched off part-way through a
        // landing): held at the place it was put at, the view stayed dipped.
        for l in a.layers.iter_mut().filter(|l| l.tag == TAG_LAND && l.rate == 0.0) {
            l.rate = 1.0;
        }
    }
    // The idles: each at the time its playback is at. One that has ended holds its last
    // pose until it is gone or the next idle takes over from it (a collection's next
    // idle starts a frame later), so the view it gives does not jump in between; the
    // rig's other clips are back under it meanwhile.
    let mut view_driven = false;
    let mut preserve_look = true;
    for (p, w) in special.shown() {
        let newest = special.cur.as_ref().is_some_and(|c| c.serial == p.serial);
        let i = a.want(&p.clip, TAG_SPECIAL + p.serial % 1000, if newest { 1.0 } else { w }, Mode::Once, p.play.keys.blend_in);
        let l = &mut a.layers[i];
        (l.rate, l.time) = (0.0, p.play.time());
        if !newest {
            // The one before: its share shrinks as the new one fades in.
            l.weight = w;
        }
        if rig.camera.is_some() && p.clip.tracks.iter().any(|(n, _)| n == crate::idles::CAMERA_NODE) {
            view_driven = true;
            preserve_look &= p.gameplay_overlay;
        }
    }
    let kept = crouch_under_idle(a, crouch.as_ref().map(|c| &c.clip), special);
    if kept != rig.crouch_kept {
        rig.crouch_kept = kept;
        info!("player {:?} rig: {}", rig.view, if kept { "sneaking under an idle: the crouch is kept" } else { "the crouch is the stance's own again" });
    }
    for sequence in sequences {
        let tag = 0x4000_0000 | sequence.request.serial;
        if sequence.request.stopped.is_some() {
            if let Some(layer) = a.layers.iter_mut().find(|l| l.tag == tag) {
                layer.fade_out = sequence.request.ease_out;
            }
            continue;
        }
        let mode = if sequence.clip.cycle_type != 2 { Mode::Loop } else { Mode::Once };
        let i = a.want(&sequence.clip, tag, sequence.weight, mode, sequence.fade_in);
        let layer = &mut a.layers[i];
        layer.rate = 0.0;
        layer.time = sequence.time;
        layer.weight = sequence.weight;
        layer.target = sequence.weight;
        layer.weight_as_blend = true;
        layer.additive = sequence.additive.clone();
        layer.sequence_priority = sequence.request.priority;
        layer.fade_out = sequence.request.ease_out;
    }
    // The Pip-Boy: its clip at the time the Pip-Boy is at, over the rest (its tracks'
    // priority is above the others' [observed: 98]); it does not turn the view.
    if let Some((c, t)) = &pipboy {
        let time = if f.inertia && !f.pipboy_manual { pipboy_clip_time(*t) } else { *t };
        let seek = pipboy_seek.filter(|(path, _)| c.path.strip_prefix("meshes\\")
            .unwrap_or(&c.path).eq_ignore_ascii_case(path));
        let time = seek.map_or_else(|| pipboy_clip_at(&c.clip, time), |(_, at)| at.clamp(c.clip.start, c.clip.stop));
        set_pipboy_layer(a, &c.clip, time);
        // Direct manipulation owns the sampled pose and its original blend law.
        // Ordinary automatic raises retain movement-inertia smoothing.
        if f.pipboy_manual {
            for layer in a.layers.iter_mut().filter(|l| l.tag == TAG_PIPBOY) {
                layer.smooth = false;
            }
        }
    }
    // The Pip-Boy checked: the arm's clip at its time over the upper body.
    if let Some((c, t, _)) = &check {
        let i = a.want(&c.clip, TAG_CHECK, 1.0, Mode::Once, 0.0);
        let l = &mut a.layers[i];
        (l.rate, l.time) = (0.0, *t);
    }
    a.end();
    // Movement clips play at the speed the character actually moves [hypothesis: the
    // game matches the clip's root motion to the ground speed]; in first person a drawn
    // pistol steps at the original's pace (#4941), eased back to the ground-speed match
    // over a sprint (#8380).
    let pace = first_person_pace(rig.view == View::First, f.drawn, f.stance, !f.limping && !f.toddler, f.fast, f.speed, back_share(f.dirs));
    let rate = movement_rate(f.speed, expected_speed, pace, f.sprint_share);
    let attack_time = |a: &Animator| {
        let (clip, _) = rig.attack_eject.as_ref()?;
        a.layers.iter().find(|l| l.tag == TAG_ATTACK && Arc::ptr_eq(&l.clip, clip)).map(|l| l.time)
    };
    let before = attack_time(a);
    // A melee attack clip whose root travels, and where it was (its travel carries the
    // player, actors.md §8.13; shots and reloads do not carry [design]).
    let carried = if matches!(f.prefix, "h2h" | "1hm" | "2hm") { a.layers.iter().rev().find(|l| l.tag == TAG_ATTACK && !l.finished()).map(|l| (l.clip.clone(), l.time)) } else { None };
    let carried = carried.filter(|(c, _)| c.root_reach() > nvf_assets::anim_play::CARRY_MIN);
    a.advance(f.dt, rate);
    // Marking in VATS mode the aim's cross-overs run on the real clock (`Frame::aim_dt`).
    let aim_extra = (f.aim_dt - f.dt).max(0.0);
    if aim_extra > 0.0 {
        a.advance_pose_blends(aim_extra, |l| is_aim(l.tag));
    }
    if rig.view == View::First {
        let seq_extra = (sequence_dt - f.dt).max(0.0);
        a.advance_pose_blends(seq_extra, |layer| layer.tag & 0x4000_0000 != 0);
        a.advance_seam_clock((pipboy_dt - f.dt - seq_extra).max(0.0));
    }
    // A draw or a holster with movement inertia: over the last part of its time the clip
    // hands the arms over to what follows (the hold, the arms down) along the settling
    // curve while it still slows to its end, so the two are one motion. Played to its end
    // first and then faded out, its last pose (3 units off the hold for a 10mm pistol) made
    // a second movement after the arms had nearly stopped [design: the owner's ninth
    // playtest, 2026-11-14: "they slow down but then the animation speeds up"; the trace].
    // The hand-over sets off with no speed and no sudden pull (`handover_share`): along the
    // settling curve, whose start is sharp, the arms of the fists' and the 10mm pistol's
    // holster, nearly stopped, set off again at 350 units/s within two frames (the trace
    // `movement-inertia-trace-weapons`, 2026-11-15).
    // A draw hands over no faster than the hold it hands over to comes in: the hold fades
    // in under the draw at its own pace and shares a priority with it on the spine and
    // the arms, so a draw that let go first left the two together short of the whole
    // (98.7 %) and the arms-down idle under them showed through: the arms sagged towards
    // it and came back, a kick and a second movement at the 10mm pistol's draw's end (the
    // trace `movement-inertia-trace-weapons` and its layers' file; the owner, 2026-11-15,
    // "pistol drawing animation is not smooth at all, it hitches multiple times").
    // After the draw, its clip leaving keeps covering what the hold has not yet taken too
    // (dropping its last 2 % in one frame was a second kick).
    if first_inertia {
        let over = f.equip_at.map(|at| handover_share(equip_curve_inv(at)));
        // The aim clips together (the hold, or the hold crossing over to the sights or a block:
        // their shares then add up to about the whole, so an aim taken up right after a draw
        // does not bring the draw clip back).
        let aims: Vec<f32> = a.layers.iter().filter(|l| is_aim(l.tag)).map(|l| l.shown_ease()).collect();
        let hold = (!aims.is_empty()).then(|| aims.iter().sum::<f32>().min(1.0));
        for l in a.layers.iter_mut().filter(|l| l.tag == TAG_EQUIP) {
            let a_draw = draw.as_ref().is_some_and(|c| Arc::ptr_eq(&c.clip, &l.clip));
            let leaving = l.is_leaving();
            let own = match over {
                Some(o) if !leaving => 1.0 - o,
                _ => l.ease,
            };
            let keep = match hold {
                // Drawing: its own hand-over, or what the hold has not yet taken.
                Some(h) if a_draw && !leaving => own.max(1.0 - h),
                // Drawn and leaving (it does not fade by itself then): what the hold has not
                // yet taken, never more than it had; gone once the hold is whole.
                Some(h) if a_draw => own.min(1.0 - h),
                _ => own,
            };
            (l.ease, l.smooth) = (keep.clamp(0.0, 1.0), false);
        }
    }
    // A throw held at its release waits at the wound-up clip's `Hit` key.
    if let (true, Some(clip), Some(hit)) = (f.throw_held, rig.wound_up.as_ref(), rig.wound_hit) {
        for l in a.layers.iter_mut().filter(|l| (TAG_ATTACK..TAG_ATTACK + 3).contains(&l.tag) && Arc::ptr_eq(&l.clip, clip)) {
            l.time = l.time.min(hit);
        }
    }
    rig.carry = carried.and_then(|(c, from)| Some(c.root_travel(from, a.layers.iter().find(|l| l.tag == TAG_ATTACK && Arc::ptr_eq(&l.clip, &c))?.time)));
    // The attack clip passing its `Eject` key: the casing leaves now (combat throws it).
    rig.ejected = match (before, attack_time(a), &rig.attack_eject) {
        (Some(from), Some(to), Some((_, key))) => from < *key && to >= *key,
        _ => false,
    };
    // While the shots keep coming, or an automatic melee weapon's swing is held, an
    // attack clip with a repeated part goes round it; after the last shot, or let go, it
    // plays out from where it is.
    rig.since_attack += f.dt;
    if let Some((from, to)) = rig.attack_loop.filter(|_| rig.since_attack <= LOOP_HOLD || f.attack_held) {
        for l in a.layers.iter_mut().filter(|l| (TAG_ATTACK..TAG_ATTACK + 3).contains(&l.tag)) {
            l.time = loop_time(l.time, from, to);
        }
    }
    if let Some((_, t)) = pipboy {
        ease_pipboy_layer(a, t);
    }
    // Only the clip asked for this frame: a check layer the old body handed on at a
    // rebuild (`continue_from`; its clip is the old cache's) fades out as any other.
    if let Some((c, _, w)) = check {
        for l in a.layers.iter_mut().filter(|l| l.tag == TAG_CHECK && Arc::ptr_eq(&l.clip, &c.clip)) {
            (l.weight, l.ease) = (1.0, w);
        }
    }
    a.pose();
    // [design: owner playtest 12-15] Close only the left digits with the unarmed hold
    // [observed: Fallout - Meshes.bsa, meshes\characters\_1stperson\h2haim.kf].
    // Leave the wrist and screen on pipboy.kf / pipboyfemale.kf.
    if let Some((hold, ease)) = fist {
        for (name, track) in &hold.clip.tracks {
            if !name.starts_with("Bip01 L Finger") && !name.starts_with("Bip01 L Thumb") {
                continue;
            }
            let Some(&bone) = a.skel.by_name.get(name) else { continue };
            if let Some([w, x, y, z]) = track.rotation_at(hold.clip.start) {
                let rotation = &mut a.locals[bone].rotation;
                *rotation = rotation.slerp(Quat::from_xyzw(x, y, z, w), ease);
            }
        }
    }
    // A Land Mine weapon sits turned in the first-person hand: the clips leave the frag
    // mine on its edge, underside to the view, where the game shows its top tilted back
    // with the handle in the hand [observed: the game's first-person frames (owner
    // 2026-10-23); our pose of `1lmaim.kf` matches NifSkope's; the turn and offset are
    // fitted to those frames, the game's own rule is unknown; animation.md §9.11].
    if rig.view == View::First && f.prefix == "1lm" {
        if let Some(w) = rig.weapon_node {
            let (turn, offset) = land_mine_grip();
            a.locals[w].rotation = turn * a.locals[w].rotation;
            a.locals[w].translation = turn * a.locals[w].translation + offset;
        }
    }
    let turned = (rig.view == View::Third && f.aiming && f.hands.in_hand && !blocks(f.prefix)).then(|| bone("Bip01 Spine").map_or(0.0, |s| keep_sights_facing(a, s)));
    match (turned, rig.sights_turned) {
        (Some(t), m) => rig.sights_turned = Some(m.unwrap_or(0.0).max(t)),
        (None, Some(m)) => {
            info!("player sights: upper body turned back to the sights clip's facing by up to {m:.1}° while down the sights");
            rig.sights_turned = None;
        }
        (None, None) => {}
    }
    // Third-person body motion: the spine, the chest and the neck turned on top of the clips
    // (and of the turn back to the sights' facing above, which leaves them alone).
    if let Some((pose, square)) = motion {
        turn_upper_body(a, &pose, square);
    }
    // Each time the weapon comes to rest in the hand, the parts it holds away from their
    // place in the model (the 9mm pistol's cocked hammer; smoke `weapon-parts-rest`).
    let busy = |t: u32| t == TAG_EQUIP || t == TAG_RELOAD || (TAG_ATTACK..TAG_ATTACK + 3).contains(&t);
    let idle = f.hands.in_hand && rig.weapon_model.is_some() && !a.layers.iter().any(|l| busy(l.tag) && l.ease > 0.0);
    if idle && !rig.idle_logged {
        let parts: Vec<String> = a.extra_moved().filter(|p| p.1 > 0.01 || p.2 > 0.1).map(|(n, d, turn)| format!("{n} {d:.1} units {turn:.0}°")).collect();
        info!("player {:?} rig: weapon at rest in the hand, parts away from their place: {}", rig.view, if parts.is_empty() { "none".to_string() } else { parts.join(", ") });
    }
    rig.idle_logged = idle;
    if let Some(l) = rig.looking {
        // The arms rig turns about `Bip01 Looking` with the view's pitch (about the
        // actor's right axis, x) [hypothesis: the node's role, from its name and place].
        let bind = a.skel.locals[l];
        a.locals[l].rotation = Quat::from_rotation_x(look_pitch) * bind.rotation;
    }
    // This frame's measures start at nothing; the hold lasts while the sights are up.
    let replaced_aim = sights.is_some() && rig.replaced_aim_in(ctx, f);
    rig.sights_line = SightsLine { held: rig.sights_line.held, held_turn: rig.sights_line.held_turn, kept_out: rig.sights_line.kept_out, replaced_aim, ..default() };
    match (sights.filter(|(s, _)| *s > 0.0), rig.translate) {
        (Some((share, view)), Some(t)) => rig.line_up_sights(t, share, view, (parents, &*transforms, script_edited)),
        _ => rig.sights_line.held = None,
    }
    let a = &mut rig.animator;
    if let Some(t) = rig.translate.filter(|_| sway != SwayPose::NONE) {
        // The sway turns the arms about the eye (`Bip01 Looking`'s origin, which
        // `Bip01 Translate` hangs from) and moves them in the view's frame; the camera
        // node beside them stays put.
        let posed = a.locals[t];
        a.locals[t].rotation = sway.rotation * posed.rotation;
        a.locals[t].translation = sway.rotation * posed.translation + sway.offset;
    }
    // Fully down the sights, a shot's kick keeps the sights off the eye.
    if let (Some((_, view)), Some(t)) = (sights.filter(|(s, _)| *s >= 1.0), rig.translate) {
        rig.keep_sights_ahead(t, view, (parents, &*transforms, script_edited));
    }
    let a = &mut rig.animator;
    a.apply(transforms);
    if let Ok(mut t) = transforms.get_mut(rig.root) {
        *t = root;
    }
    rig.posed_root = Some(root);
    let root_m = Affine3A::from_scale_rotation_translation(root.scale, root.rotation, root.translation);
    match rig.view {
        View::First => {
            let c = rig.camera?;
            // With the nodes a script put above the camera: their move and turn too.
            let offset = script_offset(a, c, parents, transforms);
            let m = root_m * offset.unwrap_or(Affine3A::IDENTITY) * a.model_space(c);
            rig.script_turn = offset.map(|o| root.rotation * o.to_scale_rotation_translation().1 * root.rotation.inverse());
            rig.script_used = offset.map(|o| (o, root_m, a.model_space(c)));
            Some((m.translation.into(), view_driven.then(|| IdleView { rotation: m.to_scale_rotation_translation().1, preserve_look })))
        }
        View::Third => rig.head.map(|h| ((root_m * a.model_space(h)).transform_point3(rig.eye_local), None)),
    }
}

/// Down the sights in third person the body stays square to the view, whatever way the
/// legs step. The sights clips (`2hraimis.kf`, `1hpaimis.kf`) take the spine, arms and
/// head (priority 50) but leave `Bip01 NonAccum`, the body's node that the pelvis and
/// `Bip01 Spine` both hang from, to the movement clips (26 under 30). The unarmed
/// `male\mtleft.kf` and `mtfastleft.kf`, which a rifle (no `2hrleft.kf`) strafes left
/// with, turn that node a further 90° (yaw 177.5° against 87.5–90° in every other move
/// and in the weapons' own side-steps), so strafing left swung the body and the rifle a
/// quarter turn off the crosshair [observed: `kf_pose_compare` and `fnvtool actor
/// locomotion --samples`, animation.md §9.6; the owner's playtest 2026-10-23].
///
/// The aim clips' own rotation of the nodes above the spine is taken in place of the
/// blend's, faded with the aim clips; the movement clip keeps their translation (the
/// bob) and the legs below the pelvis. In the original, strafing left down the sights
/// the hips stay square to the camera and the legs step as in a backpedal [observed:
/// the owner's capture 2026-10-23], which is that [hypothesis: the game's rule is not
/// known]. Turning only the spine instead wrung the skin at the waist a quarter turn.
/// Standing still the aim clip holds those nodes itself and nothing changes. Returns
/// the largest turn, degrees.
fn keep_sights_facing(a: &mut Animator, spine: usize) -> f32 {
    let aim = |l: &nvf_assets::anim_blend::Layer| (TAG_AIM..TAG_AIM + 3).contains(&l.tag);
    let ease = a.layers.iter().filter(|l| aim(l)).map(|l| l.ease).fold(0.0f32, f32::max).min(1.0);
    let mut most = 0.0f32;
    let mut cur = a.skel.parents.get(spine).copied().flatten();
    while let Some(n) = cur.filter(|&n| n > 0 && ease > 0.0) {
        if let Some(own) = a.local_from(n, aim) {
            let posed = a.locals[n].rotation;
            let r = posed.slerp(own.rotation, ease).normalize();
            most = most.max(posed.angle_between(r).to_degrees());
            a.locals[n].rotation = r;
        }
        cur = a.skel.parents[n];
    }
    most
}

/// Third-person body motion's turns of the upper body (`third_motion.rs`), laid over the
/// posed clips of `a` as `head_look.rs` turns a head: each bone turns about its own place,
/// the turn given in the rig's model space and taken into the bone's parent's frame from
/// the posed chain (the turns of the bones above it in), so the bones' own axes, which
/// differ from bone to bone, do not matter. The rig's model space is the body frame
/// ([`ThirdMotionPose`]: x right, y ahead, z up) turned by the root's rotation.
///
/// - The yaws (`Bip01 Spine`'s counter-turn of the diagonal, `Bip01 Neck1`'s of the sway)
///   turn about the rig's own up, the axis of the root's yaw (the last factor of
///   [`ThirdMotionPose::root_rotation`]), so they take back exactly as much of it.
/// - The pitches (`Bip01 Spine2`'s lead, `Bip01 Neck1`'s following the view) tip about the
///   body frame's right, the view's, after the neck's yaw: the head nods where the camera
///   looks without rolling. The neck's nods about its right as turned toward the view
///   ([`ThirdMotionPose::neck_look_yaw`]), so a head turned aside after the Detached
///   camera still nods without rolling (#7805).
///
/// Down the sights (`square` 1, eased between) the spine takes back the whole of the root's
/// turn instead and the chest and the neck are left to the clips: the upper body is the
/// clips' own, square to the view, so the gun stays on the crosshair while the hips and the
/// legs lean, turn and sway [design].
fn turn_upper_body(a: &mut Animator, m: &ThirdMotionPose, square: f32) {
    let root = m.root_rotation;
    // A turn about the body frame's axes, in the rig's model space.
    let in_rig = |q: Quat| root.inverse() * q * root;
    let keep = 1.0 - square;
    let turns = [
        ("Bip01 Spine", Quat::from_rotation_z(m.spine_yaw).slerp(root.inverse(), square)),
        ("Bip01 Spine2", in_rig(Quat::from_rotation_x(m.spine2_pitch * keep))),
        ("Bip01 Neck1", {
            let aside = Quat::from_rotation_z(m.neck_look_yaw * keep);
            in_rig(aside * Quat::from_rotation_x(m.neck_pitch * keep) * aside.inverse()) * Quat::from_rotation_z(m.neck_yaw * keep)
        }),
    ];
    for (name, turn) in turns {
        let Some(&b) = a.skel.by_name.get(name) else { continue };
        let parent = a.skel.parents[b].map_or(Quat::IDENTITY, |p| a.model_space(p).to_scale_rotation_translation().1);
        a.locals[b].rotation = (parent.inverse() * turn * parent * a.locals[b].rotation).normalize();
    }
}

#[cfg(test)]
mod upper_body_tests {
    use super::*;

    const CHEST: usize = 2;
    const HEAD: usize = 4;

    /// A spine, chest, neck and head whose bones' own axes all differ, as a skeleton's do.
    fn animator() -> Animator {
        let names = ["Bip01", "Bip01 Spine", "Bip01 Spine2", "Bip01 Neck1", "Bip01 Head"];
        let bone = |x: f32, z: f32, (rx, ry, rz): (f32, f32, f32)| Transform { translation: Vec3::new(x, 0.0, z), rotation: Quat::from_rotation_x(rx) * Quat::from_rotation_y(ry) * Quat::from_rotation_z(rz), ..default() };
        let skel = PreparedSkeleton {
            names: names.iter().map(|n| Some(n.to_string())).collect(),
            parents: vec![None, Some(0), Some(1), Some(2), Some(3)],
            locals: vec![Transform::IDENTITY, bone(0.0, 60.0, (-1.2, 0.3, 1.6)), bone(12.0, 0.0, (0.2, -0.4, 0.1)), bone(15.0, 1.0, (0.5, 0.2, -0.3)), bone(4.0, 0.0, (-0.1, 0.6, 0.2))],
            by_name: names.iter().enumerate().map(|(i, n)| (n.to_string(), i)).collect(),
            ..default()
        };
        Animator::new(Arc::new(skel), vec![Entity::PLACEHOLDER; names.len()], None)
    }

    /// Bone `b`'s turn in the rig's model space.
    fn turn(a: &Animator, b: usize) -> Quat {
        a.model_space(b).to_scale_rotation_translation().1
    }

    fn same(p: Quat, q: Quat) -> bool {
        p.abs_diff_eq(q, 1e-4) || p.abs_diff_eq(-q, 1e-4)
    }

    #[test]
    fn the_counter_turns_keep_the_head_on_the_view_and_the_chest_on_the_sway() {
        // The hips turned 0.5 rad right into a diagonal and 0.2 rad left by a turn's sway.
        let (diagonal, sway) = (0.5, 0.2);
        let pose = ThirdMotionPose { root_rotation: Quat::from_rotation_z(sway - diagonal), spine_yaw: diagonal, neck_yaw: -sway, ..ThirdMotionPose::NONE };
        let mut a = animator();
        let (chest, head) = (turn(&a, CHEST), turn(&a, HEAD));
        turn_upper_body(&mut a, &pose, 0.0);
        // In the body frame: the head as the clips have it, the chest turned by the sway alone.
        assert!(same(pose.root_rotation * turn(&a, HEAD), head));
        assert!(same(pose.root_rotation * turn(&a, CHEST), Quat::from_rotation_z(sway) * chest));
    }

    #[test]
    fn the_head_nods_about_the_views_right() {
        // Leaning ahead 0.1 rad with the hips 0.5 rad into a diagonal; the view 0.4 rad up.
        let lean = Quat::from_rotation_x(-0.1);
        let pose = ThirdMotionPose { root_rotation: lean * Quat::from_rotation_z(-0.5), spine_yaw: 0.5, neck_pitch: 0.4, ..ThirdMotionPose::NONE };
        let mut a = animator();
        let head = turn(&a, HEAD);
        turn_upper_body(&mut a, &pose, 0.0);
        assert!(same(pose.root_rotation * turn(&a, HEAD), Quat::from_rotation_x(0.4) * lean * head));
    }

    #[test]
    fn a_head_turned_toward_the_view_nods_about_its_own_right() {
        // #7805: the hips swayed 0.2 rad left, the view 0.7 rad right of the body's heading
        // and 0.4 rad up. In the body frame the head turns 0.7 rad right, then nods up about
        // its own right: no roll.
        let (sway, aside, up) = (0.2, -0.7, 0.4);
        let pose = ThirdMotionPose { root_rotation: Quat::from_rotation_z(sway), neck_yaw: aside - sway, neck_look_yaw: aside, neck_pitch: up, ..ThirdMotionPose::NONE };
        let mut a = animator();
        let head = turn(&a, HEAD);
        turn_upper_body(&mut a, &pose, 0.0);
        assert!(same(pose.root_rotation * turn(&a, HEAD), Quat::from_rotation_z(aside) * Quat::from_rotation_x(up) * head));
    }

    #[test]
    fn down_the_sights_the_upper_body_is_the_clips_own() {
        let pose = ThirdMotionPose {
            root_rotation: Quat::from_rotation_x(-0.1) * Quat::from_rotation_y(0.05) * Quat::from_rotation_z(0.3),
            spine_yaw: 0.4,
            spine2_pitch: 0.1,
            neck_yaw: -0.2,
            neck_pitch: 0.3,
            ..ThirdMotionPose::NONE
        };
        let mut a = animator();
        let (chest, head) = (turn(&a, CHEST), turn(&a, HEAD));
        turn_upper_body(&mut a, &pose, 1.0);
        assert!(same(pose.root_rotation * turn(&a, CHEST), chest));
        assert!(same(pose.root_rotation * turn(&a, HEAD), head));
    }
}

/// The bones whose turn or place a script holding stands the third-person body motion
/// down ([`script_moves_body`]), with every node of the rig above them.
const SCRIPT_HELD_BONES: [&str; 6] = ["Bip01 Spine", "Bip01 Spine1", "Bip01 Spine2", "Bip01 Neck", "Bip01 Neck1", "Bip01 Head"];

/// The script's own nodes in the world: the nodes a script put (InsertNode) and those whose
/// turn or place a script holds ([`script_moves_body`]).
type ScriptNodes<'w, 's> = (Query<'w, 's, (), With<crate::nif_mirror::InsertedNode>>, Query<'w, 's, (), With<crate::nif_mirror::ScriptHeldNode>>);

/// Whether a script moves the upper body of the third-person rig posed by `a` by nodes, and
/// so does the third-person body motion's work itself: the motion stands down rather than
/// stack on it [design]. Either a node the script put above `Bip01 Spine` or `Bip01 Neck1`
/// (a script's InsertNode: `nif_mirror::InsertedNode`), or a turn or a place the script
/// holds (SetNifBlockRotation, SetNifBlockTranslation: `nif_mirror::ScriptHeldNode`) on a
/// bone of [`SCRIPT_HELD_BONES`] or a node of the rig above one (a custom skeleton's
/// spine- and head-tracking nodes between the root and the spine or the head). Only the
/// nodes from those bones up are looked at.
fn script_moves_body(a: &Animator, parents: &Query<&ChildOf>, (inserted, held): &ScriptNodes) -> bool {
    let bone = |n: &str| a.nodes.get(*a.skel.by_name.get(n)?).copied();
    let root = a.nodes.first().copied();
    // A node of the script's own above the spine or the neck: up through the skeleton,
    // the rig's root and what it hangs from.
    let put_above = |from: Entity| {
        let mut e = from;
        for _ in 0..256 {
            let Ok(p) = parents.get(e) else { return false };
            e = p.parent();
            if inserted.contains(e) {
                return true;
            }
        }
        false
    };
    // A held turn or place on the bone or above it, up to the rig's root.
    let held_on = |from: Entity| {
        let mut e = from;
        for _ in 0..256 {
            if held.contains(e) {
                return true;
            }
            let Some(p) = parents.get(e).ok().filter(|_| Some(e) != root) else { return false };
            e = p.parent();
        }
        false
    };
    ["Bip01 Spine", "Bip01 Neck1"].into_iter().filter_map(bone).any(put_above) || SCRIPT_HELD_BONES.into_iter().filter_map(bone).any(held_on)
}

#[cfg(test)]
mod script_moves_body_tests {
    use super::*;
    use crate::nif_mirror::{InsertedNode, ScriptHeldNode};
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn a_script_holding_the_spine_the_neck_the_head_or_a_node_above_stands_the_motion_down() {
        // A custom skeleton's tracking node between the root and the spine; an arm off the
        // chest; the rig hung in the world.
        let mut world = World::new();
        let outside = world.spawn_empty().id();
        let root = world.spawn(ChildOf(outside)).id();
        let tracking = world.spawn(ChildOf(root)).id();
        let spine = world.spawn(ChildOf(tracking)).id();
        let neck = world.spawn(ChildOf(spine)).id();
        let head = world.spawn(ChildOf(neck)).id();
        let arm = world.spawn(ChildOf(spine)).id();
        let names = ["Scene Root", "Bip01 SpineTracking", "Bip01 Spine", "Bip01 Neck1", "Bip01 Head", "Bip01 L UpperArm"];
        let skel = PreparedSkeleton {
            names: names.iter().map(|n| Some(n.to_string())).collect(),
            parents: vec![None, Some(0), Some(1), Some(2), Some(3), Some(2)],
            locals: vec![Transform::IDENTITY; names.len()],
            by_name: names.iter().enumerate().map(|(i, n)| (n.to_string(), i)).collect(),
            ..default()
        };
        let a = Arc::new(Animator::new(Arc::new(skel), vec![root, tracking, spine, neck, head, arm], None));
        let moves = |world: &mut World| {
            let a = a.clone();
            world.run_system_once(move |parents: Query<&ChildOf>, nodes: ScriptNodes| script_moves_body(&a, &parents, &nodes)).unwrap()
        };
        assert!(!moves(&mut world));
        for (node, stands_down) in [(head, true), (neck, true), (spine, true), (tracking, true), (root, true), (arm, false), (outside, false)] {
            world.entity_mut(node).insert(ScriptHeldNode);
            assert_eq!(moves(&mut world), stands_down, "a turn held on node {node:?}");
            world.entity_mut(node).remove::<ScriptHeldNode>();
        }
        // A node of the script's own put above the neck, as before.
        let put = world.spawn((InsertedNode, ChildOf(spine))).id();
        world.entity_mut(neck).insert(ChildOf(put));
        assert!(moves(&mut world));
    }
}

/// The outer node stands at the eye looking along `forward`. The inner node scales
/// across the view to simulate a different field of view without a second camera.
/// Only the live glance also scales depth, to resize the arm without distorting it.
/// The rig's root keeps the place [`pose_rig`] gave it under the lens nodes.
#[allow(clippy::too_many_arguments)]
fn place_lens(rig: &Rig, eye: Vec3, forward: Vec3, scale: Vec3, shift: Vec2, ahead: f32, turn: Quat, transforms: &mut Query<&mut Transform>) {
    let Some([outer, inner]) = rig.lens else { return };
    let Ok(root) = transforms.get(rig.root).copied() else { return };
    let [at, lens, local] = lens_nodes(eye, forward, root, scale, shift, ahead, turn);
    for (e, t) in [(outer, at), (inner, lens), (rig.root, local)] {
        if let Ok(mut m) = transforms.get_mut(e) {
            *m = t;
        }
    }
}

/// The lens nodes' transforms ([`place_lens`]): the outer node at the eye in the camera's own frame
/// ([`look_frame`]), the inner one's scale, shift and turn made in that frame, and the rig's root under them
/// keeping its world place.
fn lens_nodes(eye: Vec3, forward: Vec3, root: Transform, scale: Vec3, shift: Vec2, ahead: f32, turn: Quat) -> [Transform; 3] {
    let at = Transform { translation: eye, rotation: look_frame(forward), scale: Vec3::ONE };
    let local = Transform::from_matrix(at.to_matrix().inverse() * root.to_matrix());
    [at, Transform { translation: Vec3::new(shift.x, ahead, shift.y), rotation: turn, scale }, local]
}

/// Pose the third-person rig with a furniture clip alone and place it at `root`
/// (`crate::furniture`); returns the eye. The clips of one use play in different frames,
/// so a new clip replaces the last at once instead of fading in.
fn pose_furniture(rig: &mut Rig, o: &crate::furniture::BodyClip, special: &IdleSlot<Arc<Clip>>, dt: f32, root: Transform, transforms: &mut Query<&mut Transform>) -> Option<Vec3> {
    let a = &mut rig.animator;
    let mode = if o.looped { Mode::Loop } else { Mode::Once };
    if rig.furniture != Some(o.serial) {
        a.layers.retain(|l| l.tag >= TAG_SPECIAL);
        let i = a.restart(&o.clip, TAG_FURNITURE, 1.0, mode, 0.0);
        // Over a clip under it, the clip takes the bones it keys outright; the one under
        // poses the rest (an emote's clip that keys no `Bip01 NonAccum`, or the head
        // alone, would leave those in the bind pose: the body sank to the waist).
        if o.under.is_some() {
            a.lift(i, OVER_LIFT);
        }
        rig.furniture = Some(o.serial);
    }
    // The holstered weapon keeps its place on the holster bone: the seat clips have no
    // `Weapon` track (`dynamicidle_chairsit.kf`), and the holster clip, which does, also
    // keys `Bip01 Spine2` and `Bip01 NonAccum`, so only its `Weapon` place is kept. At the
    // node's bind transform (its place under the right hand) a rifle on the back stood up
    // through the seated body's head [observed in NVForever: player report R-DNBYBM6D,
    // #3612; NPCs keep the stance's `Weapon` track on furniture, `weapons.rs`].
    if let Some(n) = rig.weapon_node {
        a.set_rest(n, rig.holstered_weapon);
        if rig.furniture_logged != Some(o.serial) {
            rig.furniture_logged = Some(o.serial);
            let on = rig.weapon_parent.and_then(|b| a.skel.names.get(b).cloned().flatten()).unwrap_or_default();
            let place = if rig.holstered_weapon.is_some() { "at the holster clip's place" } else { "at its bind transform" };
            info!("player body: on furniture, the weapon hangs from {on} {place}");
        }
    }
    a.begin();
    if let Some(under) = &o.under {
        a.want(under, TAG_FURNITURE - 1, 1.0, Mode::Loop, 0.0);
    }
    a.want(&o.clip, TAG_FURNITURE, 1.0, mode, 0.0);
    // A clip over it, once, above its priority (the fillet table's stabs and misses).
    match &o.over {
        Some((clip, serial)) => {
            if rig.furniture_over != Some(*serial) {
                let i = a.restart(clip, TAG_FURNITURE + 1, 1.0, Mode::Once, 0.06);
                a.lift(i, OVER_LIFT);
                rig.furniture_over = Some(*serial);
            }
            if a.layer(clip, TAG_FURNITURE + 1).is_some_and(|l| !l.finished()) {
                a.want(clip, TAG_FURNITURE + 1, 1.0, Mode::Once, 0.06);
            }
        }
        None => rig.furniture_over = None,
    }
    // Over it the idle the body plays there (a fidget on furniture, `idles.rs`), as
    // `pose_rig` lays them.
    for (p, w) in special.shown() {
        let newest = special.cur.as_ref().is_some_and(|c| c.serial == p.serial);
        let i = a.want(&p.clip, TAG_SPECIAL + p.serial % 1000, if newest { 1.0 } else { w }, Mode::Once, p.play.keys.blend_in);
        let l = &mut a.layers[i];
        (l.rate, l.time) = (0.0, p.play.time());
        if !newest {
            l.weight = w;
        }
    }
    a.end();
    a.advance(dt, 1.0);
    a.pose();
    a.apply(transforms);
    if let Ok(mut t) = transforms.get_mut(rig.root) {
        *t = root;
    }
    let root_m = Affine3A::from_scale_rotation_translation(root.scale, root.rotation, root.translation);
    rig.head.map(|h| (root_m * a.model_space(h)).transform_point3(rig.eye_local))
}

/// The view's heading on furniture with the body in first person: within [`NECK_TURN`] of
/// `facing` (the body's heading) it is the player's; the mouse cannot take it further
/// once it has been there (`settled`); a view further round when the body sits down
/// comes to the nearer limit at [`NECK_RETURN_RATE`]. Also whether it is within reach.
fn seated_heading(heading: f32, facing: f32, settled: &mut bool, dt: f32) -> (f32, bool) {
    use std::f32::consts::{PI, TAU};
    let turned = (heading - facing + PI).rem_euclid(TAU) - PI;
    let wide = nvf_play::tweaks::SEATED_WIDE.load(std::sync::atomic::Ordering::Relaxed);
    let over = turned.abs() - if wide { NECK_TURN_WIDE } else { NECK_TURN };
    if over <= 0.0 {
        *settled = true;
        return (heading, true);
    }
    let back = if *settled { over } else { over.min(NECK_RETURN_RATE * dt) };
    let within = back >= over;
    *settled |= within;
    ((facing + turned.signum() * (turned.abs() - back)).rem_euclid(TAU), within)
}

/// The compass heading bone `b` of the posed rig faces when the rig's root faces
/// `heading`: the root's, turned by the bone's turn about the vertical since the bind
/// pose (the clips of getting on furniture turn the body inside the rig).
fn bone_heading(rig: &Rig, b: usize, heading: f32) -> f32 {
    let a = &rig.animator;
    let forward = a.model_space(b).matrix3 * a.skel.bind_world[b].matrix3.inverse() * Vec3A::Y;
    heading + forward.x.atan2(forward.y)
}

/// How bone `b` of the posed rig is turned in game space since the bind pose, the rig's
/// root facing `heading`: it takes +X to the bone's right, +Y to the way it faces and +Z
/// to its up (the bind pose stands upright facing the rig's +Y).
fn bone_turn(rig: &Rig, b: usize, heading: f32) -> Quat {
    let a = &rig.animator;
    let turned = Mat3::from(a.model_space(b).matrix3 * a.skel.bind_world[b].matrix3.inverse());
    (Quat::from_rotation_z(-heading) * Quat::from_mat3(&turned)).normalize()
}

/// The way a view looks and the top of its picture, for a turn clockwise from +Y towards
/// +X and a tilt up from the XY plane: in game space for a compass heading and a pitch,
/// in a body's own frame ([`bone_turn`]) for its head's turn and tilt.
fn view_axes(turn: f32, tilt: f32) -> (Vec3, Vec3) {
    let (st, ct) = turn.sin_cos();
    let (sp, cp) = tilt.sin_cos();
    (Vec3::new(st * cp, ct * cp, sp), Vec3::new(-st * sp, -ct * sp, cp))
}

/// The compass heading and pitch of the level view nearest a view that looks along
/// `forward` with `up` the top of its picture (game space). Looking straight up or down
/// the top of the picture says which way the view is turned; `heading` is kept when
/// neither does.
fn view_angles(forward: Vec3, up: Vec3, heading: f32) -> (f32, f32) {
    let pitch = forward.z.clamp(-1.0, 1.0).asin().clamp(-MAX_PITCH, MAX_PITCH);
    let (sp, cp) = pitch.sin_cos();
    let flat = forward.truncate() * cp - up.truncate() * sp;
    let heading = if flat.length_squared() > 1e-6 { flat.x.atan2(flat.y).rem_euclid(std::f32::consts::TAU) } else { heading };
    (heading, pitch)
}

/// The first-person view of a body lying on a bed, in the body's own frame: the head's
/// turn to the body's right and its tilt towards the top of the body's head, radians.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LyingView {
    turn: f32,
    tilt: f32,
    /// The heading and pitch given to the player for it.
    wrote: (f32, f32),
}

/// One frame of the view of a body lying on a bed (or lying down on it, or getting up)
/// [engineering choice throughout; the original's player never lies down]:
///
/// - The view keeps its place in the body's frame (`frame`, [`bone_turn`] of the pelvis)
///   from frame to frame, so it lies back with the body and the picture leans with it:
///   on its back the body looks at the ceiling, the top of the picture towards the top
///   of its head; with the head turned on the pillow the room is on its side [owner
///   request 2026-10-10: the camera sideways when lying].
/// - The mouse (`look`: the heading and pitch asked for since the last frame) turns and
///   tilts the head in that frame. A heading and pitch set by anything else (the first
///   frame, a test aid) are taken as they are, in game space.
/// - The head turns as far as a seated one ([`NECK_TURN`], [`NECK_DOWN`];
///   [`seated_heading`] for a view that starts further round): beyond that the view is
///   in the body.
/// - The further the body has lain back, the less the view looks below level, down to
///   [`LYING_DOWN`]: the head is on the pillow and below it is the mattress. A body on
///   its side turns its head up to the ceiling but not down into the pillow.
///
/// Returns the view, the way it looks and the top of its picture (game space), and
/// whether it is within the neck's reach.
fn lying_view(last: Option<LyingView>, frame: Quat, heading: f32, pitch: f32, look: [f32; 2], settled: &mut bool, dt: f32) -> (LyingView, [Vec3; 2], bool) {
    use std::f32::consts::{PI, TAU};
    let near = |a: f32, b: f32| ((a - b + PI).rem_euclid(TAU) - PI).abs() < 1e-3;
    let (turn, tilt) = match last {
        Some(v) if near(heading, v.wrote.0 + look[0]) && near(pitch, (v.wrote.1 + look[1]).clamp(-MAX_PITCH, MAX_PITCH)) => (v.turn + look[0], v.tilt + look[1]),
        _ => {
            let d = frame.inverse() * view_axes(heading, pitch).0;
            (d.x.atan2(d.y), d.z.clamp(-1.0, 1.0).asin())
        }
    };
    let (turn, within) = seated_heading(turn, 0.0, settled, dt);
    let mut turn = (turn + PI).rem_euclid(TAU) - PI;
    let mut tilt = tilt.clamp(-NECK_DOWN, MAX_PITCH);
    let lain = (1.0 - (frame * Vec3::Z).z).clamp(0.0, 1.0);
    let lowest = -MAX_PITCH + (MAX_PITCH - LYING_DOWN) * lain;
    let ahead = frame * view_axes(turn, tilt).0;
    if ahead.z < lowest.sin() {
        // Up to the lowest it may look, the same way round.
        let d = frame.inverse() * (ahead.truncate().try_normalize().unwrap_or(Vec2::Y) * lowest.cos()).extend(lowest.sin());
        (turn, tilt) = (d.x.atan2(d.y), d.z.clamp(-1.0, 1.0).asin());
    }
    let (forward, up) = view_axes(turn, tilt);
    let (forward, up) = (frame * forward, frame * up);
    (LyingView { turn, tilt, wrote: view_angles(forward, up, heading) }, [forward, up], within)
}

/// Whether the first-person eye is kept clear of the bed this frame: on a bed's getting-on
/// or getting-off clip (played once; the lying loop is not) and not in third person
/// [design, #6956].
fn bed_clip_eye_guarded(lying: bool, looped: bool, third_view: bool) -> bool {
    lying && !looped && !third_view
}

/// What the eye's ray from the pelvis may stop on: the world's solid shapes, not actors,
/// their hit volumes or loose clutter (as the death camera's, `death_cam::clear`).
fn bed_eye_filter() -> fnv_phys::Filter {
    fnv_phys::Filter {
        exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()),
        no_dynamic: true,
        ..Default::default()
    }
}

/// `to`, or `margin` short of the nearest of `hits` (distances along the ray from `from`
/// towards `to`, game space) that is not a shape `from` is inside ([`BED_EYE_INSIDE`]); never
/// behind `from`.
fn clear_eye(from: Vec3, to: Vec3, hits: impl Iterator<Item = f32>, margin: f32) -> Vec3 {
    let d = to - from;
    let len = d.length();
    if len < 1e-3 {
        return to;
    }
    match hits.filter(|&h| h > BED_EYE_INSIDE).min_by(f32::total_cmp) {
        Some(h) if h - margin < len => from + d / len * (h - margin).clamp(0.0, len),
        _ => to,
    }
}

/// What of the third-person rig the camera sees. All of it casts the shadow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    /// Any of it.
    body: bool,
    /// Its head, its arms and hands, the weapon on its `Weapon` node.
    head: bool,
    arms: bool,
    weapon: bool,
}

/// [design: show_rigs] The independently hidden parts of the third-person body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EffectPart {
    Body,
    Head,
    Arms,
}

/// [design: build_rig] Descendants follow their head or arm branch. Unclassified
/// bones follow the body; the names select branches, not individual finger bones.
fn effect_bone_part(skel: &PreparedSkeleton, mut bone: usize) -> EffectPart {
    for _ in 0..skel.parents.len() {
        match skel.names.get(bone).and_then(|n| n.as_deref()) {
            Some("Bip01 Head") => return EffectPart::Head,
            Some("Bip01 L UpperArm" | "Bip01 R UpperArm") => return EffectPart::Arms,
            _ => {}
        }
        let Some(parent) = skel.parents.get(bone).copied().flatten() else { break };
        bone = parent;
    }
    EffectPart::Body
}

impl Seen {
    fn effect_part(self, part: EffectPart) -> bool {
        self.body && match part {
            EffectPart::Body => true,
            EffectPart::Head => self.head,
            EffectPart::Arms => self.arms,
        }
    }

    /// Seen with the body in first person: the arms rig's arms stand in for the body's
    /// own while they are up, with the weapon out (in hand, drawing or putting away) or
    /// the Pip-Boy raised, so the body's arms and hands are hidden then and one pair of
    /// hands is drawn (#1523) [hypothesis, from reading this file: the Pip-Boy clip plays
    /// on the arms rig only, and the body's hands were still seen beside it]. The body's
    /// weapon is hidden while the arms rig holds it.
    fn upright(in_hand: bool, weapon_moving: bool, pipboy_up: bool) -> Self {
        let arms_up = in_hand || weapon_moving || pipboy_up;
        Seen { body: true, head: false, arms: !arms_up, weapon: !in_hand }
    }

    /// Seen on furniture: in third person all of it, in first person all but the head
    /// when the body is drawn there (`drawn`, `--first-person-body`), and on a bed
    /// (`lying`: getting on, lying, getting off) not its arms either: the bed clips hold a
    /// hand by the face (`DynamicIdle_Sleep`, docs/spec-notes/furniture.md §7), and with
    /// the eye at the posed head that hand hung in front of the view (#6956) [design].
    fn on_furniture(third_view: bool, drawn: bool, out_of_view: bool, lying: bool) -> Self {
        Seen { body: (third_view || drawn) && !out_of_view, head: third_view, arms: third_view || !lying, weapon: true }
    }

    /// The render layer of a drawn entity: the seen body's when the camera sees it, else
    /// the one only the sun's shadows are cast from. Neither is the world's, so the
    /// flashlight casts no shadow from the player (`flashlight.rs`).
    fn layer(on: bool) -> RenderLayers {
        RenderLayers::layer(if on { BODY_LAYER } else { SHADOW_LAYER })
    }

    fn part(self, d: &Drawn) -> bool {
        self.body && (self.head || !d.head) && (self.arms || !d.arm)
    }

    /// A shape of the weapon model: the ones on a bone of their own (the minigun's
    /// backpack) are seen with the body.
    fn weapon_part(self, p: &WeaponPart) -> bool {
        self.body && (self.weapon || p.on_bone)
    }
}

/// Show the camera `seen` of the third-person rig, and the first-person rig or not.
///
/// `hidden` (photo mode's Hide Player): neither is seen, whatever the view.
fn show_rigs(body: &mut Body, commands: &mut Commands, visibility: &mut Query<&mut Visibility>, seen: Seen, first: bool, hidden: bool) {
    let (seen, first) = if hidden { (Seen { body: false, head: false, arms: false, weapon: false }, false) } else { (seen, first) };
    let third = &mut body.third;
    if third.seen != Some(seen) {
        for d in &third.drawn {
            commands.entity(d.entity).insert(Seen::layer(seen.part(d)));
        }
        for p in &third.weapon_parts {
            commands.entity(p.entity).insert(Seen::layer(seen.weapon_part(p)));
        }
        third.seen = Some(seen);
        debug!("player body: the camera sees {seen:?} of the body");
    }
    if let Some(f) = body.first.as_mut() {
        let want = if first { Visibility::Inherited } else { Visibility::Hidden };
        if let Ok(mut v) = visibility.get_mut(f.root) {
            if *v != want {
                *v = want;
            }
        }
        if f.shown != Some(first) {
            debug!("player body: first-person rig {}", if first { "shown" } else { "hidden" });
            f.shown = Some(first);
        }
    }
}

/// Apply the conversation's visibility to the arms and weapon together, after both
/// activation and NPC packages have run. `show_rigs` still drives the rig root's
/// visibility for the current pose and camera.
fn sync_dialogue_rig_visibility(body: Res<PlayerBody>, script: Option<Res<ScriptState>>, mut visibility: Query<&mut Visibility>) {
    let Some([lens, _]) = body.body.as_ref().and_then(|b| b.first.as_ref()).and_then(|f| f.lens) else { return };
    let Ok(mut visible) = visibility.get_mut(lens) else { return };
    let talking = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.dialogue.is_some());
    if visible.set_if_neq(if talking { Visibility::Hidden } else { Visibility::Inherited }) {
        debug!("player body: dialogue {} first-person rig (weapon {:?})", if talking { "hides" } else { "releases" }, body.motion.hands.phase);
    }
}

#[derive(Default)]
struct CodemodBodyMaskBackup {
    third_root: Option<(Entity, Visibility)>,
    first_root: Option<(Entity, Visibility)>,
}

fn apply_root_hide_mask(
    target: Option<Entity>,
    hide: bool,
    fallback_restore: Option<Visibility>,
    saved: &mut Option<(Entity, Visibility)>,
    visibility: &mut Query<&mut Visibility>,
) {
    if let Some((old_e, old_vis)) = *saved {
        if !hide || target != Some(old_e) {
            if let Ok(mut v) = visibility.get_mut(old_e) {
                if *v == Visibility::Hidden {
                    let want = if target == Some(old_e) {
                        fallback_restore.unwrap_or(old_vis)
                    } else {
                        old_vis
                    };
                    *v = want;
                }
            }
            *saved = None;
        }
    }
    if hide {
        if let Some(ent) = target {
            if let Ok(mut v) = visibility.get_mut(ent) {
                if *v != Visibility::Hidden {
                    *saved = Some((ent, *v));
                    *v = Visibility::Hidden;
                } else if saved.is_none() {
                    *saved = Some((ent, Visibility::Hidden));
                }
            }
        }
    }
}

/// Apply opt-in Code Mod camera-layer player visibility mask (`BodyVisibility`, A2 v0.3.1)
/// right before `VisibilityPropagate`, auto-restoring the prior visibility when cleared.
fn sync_codemod_body_visibility_mask(
    body: Res<PlayerBody>,
    cam_layers: Option<Res<nvf_play::codemod_p2b::CameraLayerState>>,
    mut visibility: Query<&mut Visibility>,
    mut backup: Local<CodemodBodyMaskBackup>,
) {
    let policy = cam_layers
        .as_deref()
        .map_or(nvf_play::codemod_p2b::BodyVisibility::Inherit, |c| {
            c.resolved_body_visibility()
        });
    let third_target = body.body.as_ref().map(|b| b.third.root);
    let first_target = body
        .body
        .as_ref()
        .and_then(|b| b.first.as_ref().map(|f| f.root));
    let first_vanilla_vis = body
        .body
        .as_ref()
        .and_then(|b| b.first.as_ref())
        .and_then(|f| f.shown)
        .map(|s| if s { Visibility::Inherited } else { Visibility::Hidden });

    let hide_third = matches!(
        policy,
        nvf_play::codemod_p2b::BodyVisibility::HideThirdPerson
            | nvf_play::codemod_p2b::BodyVisibility::HideAll
    );
    let hide_first = matches!(policy, nvf_play::codemod_p2b::BodyVisibility::HideAll);

    apply_root_hide_mask(third_target, hide_third, None, &mut backup.third_root, &mut visibility);
    apply_root_hide_mask(
        first_target,
        hide_first,
        first_vanilla_vis,
        &mut backup.first_root,
        &mut visibility,
    );
}

/// What a conversation's close-up (`nvf_play::dialogue_zoom::DialogueZoom`,
/// docs/design/dialogue-play.md §8.8) asks of the player's body and view this frame
/// [design, #6134]. The classic VATS
/// style's target view uses the same zoom (`crate::vats_mode`), and so asks the same.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct TalkZoom {
    /// The conversation's aim has the view: the zoom is wanted (the view locked on the
    /// face, `nvf_play::dialogue_look::view_locked`), or from third person the camera is
    /// still at the eye (`PlayerControl::talk_camera` past `TALK_CAMERA_CLOSE`). Neither
    /// a seat nor a bed turns the heading and pitch back within the neck's reach then
    /// ([`seated_view`], [`lying_frame`]), and no sprint roll is started.
    aim: bool,
    /// How far the zoom has come, eased (`DialogueZoom::blend`): 0 off, 1 framed.
    blend: f32,
}

impl TalkZoom {
    fn of(zoom: Option<&nvf_play::dialogue_zoom::DialogueZoom>, control: &PlayerControl) -> Self {
        let close = control.own_third_person() && !control.third_person_view();
        TalkZoom { aim: zoom.is_some_and(|z| z.wanted()) || close, blend: zoom.map_or(0.0, |z| z.blend()) }
    }

    /// The close-up is wanted, or still easing out: the view is the conversation's.
    fn close_up(self) -> bool {
        self.aim || self.blend > 0.0
    }

    /// Whether the body drawn in first person (`drawn`: `--first-person-body`, upright or
    /// on furniture) is held out of the camera's view: from the moment the zoom is wanted
    /// until it has eased all the way out, so it never comes back into a narrowed view
    /// still aimed at the speaker [design: the original's close-up shows no player body,
    /// observed for third person, dialogue-play.md §8.8]. Like `PlayerBody::out_of_view`
    /// it is drawn for its shadow only. The first-person arms and weapon are
    /// [`sync_dialogue_rig_visibility`]'s, for the whole conversation, zoom or not.
    fn hides(self, drawn: bool) -> bool {
        drawn && self.close_up()
    }

    /// The first-person camera's view while the close-up comes and goes: the body's own
    /// (`view`, `Player::body_view`: lying on a bed, a sprint's roll, a script's lean)
    /// gives way to the conversation's heading and pitch with the zoom, all of it once
    /// framed (`None`: the camera looks along the heading and pitch), and comes back with
    /// it as the zoom eases out, so neither end turns or rolls the picture at once
    /// [design]. The face lands where `crate::dialogue_zoom` puts it only on an upright
    /// picture: no roll while framed.
    fn view(self, view: Option<Quat>, heading: f32, pitch: f32) -> Option<Quat> {
        let v = view?;
        if self.blend <= 0.0 {
            Some(v)
        } else if self.blend >= 1.0 {
            None
        } else {
            Some(v.slerp(crate::sprint_view::rolled_view(heading, pitch, 0.0), self.blend))
        }
    }
}

/// Say when a conversation's close-up starts or stops holding the body drawn in first
/// person out of view ([`TalkZoom::hides`]); smoke tests read it.
fn note_own_hidden(was: &mut bool, hidden: bool) {
    if *was != hidden {
        *was = hidden;
        info!("player body: {}", if hidden { "the dialogue zoom hides the body drawn in first person" } else { "the dialogue zoom no longer hides the body drawn in first person" });
    }
}

/// Read the conversation's close-up for [`drive_body`] ([`TalkZoom`]).
fn sense_dialogue_zoom(zoom: Option<Res<nvf_play::dialogue_zoom::DialogueZoom>>, control: Res<PlayerControl>, mut state: ResMut<PlayerBody>) {
    let talk = TalkZoom::of(zoom.as_deref(), &control);
    if state.talk != talk {
        state.talk = talk;
    }
}

/// The view on a seat with the body drawn in first person, one frame: the heading turned
/// with the body (`facing` now, `last` the frame before), then held within the neck's
/// reach of it ([`seated_heading`]) and the pitch no lower than [`NECK_DOWN`]. Returns the
/// heading, the pitch and whether the view is within reach.
///
/// While the conversation's aim has the view (`aim`, [`TalkZoom::aim`]) both are left as
/// the conversation set them and `settled` is cleared, so once the close-up lets go a
/// view further round than the neck turns comes back at [`NECK_RETURN_RATE`], not at once
/// [design, #6134: the view clamps for seats and beds; the body is not seen while
/// the zoom is in, [`TalkZoom::hides`]].
fn seated_view(heading: f32, pitch: f32, facing: f32, last: Option<f32>, settled: &mut bool, aim: bool, dt: f32) -> (f32, f32, bool) {
    use std::f32::consts::{PI, TAU};
    if aim {
        *settled = false;
        return (heading, pitch, true);
    }
    let heading = match last {
        Some(last) => (heading + (facing - last + PI).rem_euclid(TAU) - PI).rem_euclid(TAU),
        None => heading,
    };
    let (heading, within) = seated_heading(heading, facing, settled, dt);
    (heading, pitch.max(-NECK_DOWN), within)
}

/// One frame of the view of a body on a bed ([`lying_view`]) for the player's heading and
/// pitch, which it sets to the view's ([`LyingView::wrote`]); `last` is the view kept from
/// the frame before.
///
/// While the conversation's aim has the view (`aim`) nothing is written back: the view is
/// worked out from the conversation's heading and pitch, within the neck's reach, only
/// for the camera to come from and go back to ([`TalkZoom::view`]) and for the eyes'
/// place; `last` is dropped and `settled` cleared, so when the close-up lets go the
/// lying view takes the heading and pitch as they are and turns them back within the
/// neck's reach at [`NECK_RETURN_RATE`] [design, #6134: the view clamps for seats and
/// beds].
#[allow(clippy::too_many_arguments)]
fn lying_frame(last: &mut Option<LyingView>, settled: &mut bool, frame: Quat, heading: &mut f32, pitch: &mut f32, look: [f32; 2], aim: bool, dt: f32) -> (LyingView, [Vec3; 2], bool) {
    if aim {
        *last = None;
        *settled = false;
        // As a view already held within reach: the same view each frame, nothing eased.
        let mut held = true;
        return lying_view(None, frame, *heading, *pitch, [0.0; 2], &mut held, dt);
    }
    let (v, axes, within) = lying_view(*last, frame, *heading, *pitch, look, settled, dt);
    (*heading, *pitch) = v.wrote;
    *last = Some(v);
    (v, axes, within)
}

/// Switch the held weapon model's particle systems on and off as the seen rig's clips
/// say (`Animator::emitter`): the dynamite's `##PCloud01` sparks at the fuse from the
/// throw clip's lighting to its release (docs/spec-notes/particles.md §7.6). A system
/// the clips hide (`NiVisController`) does not emit, nor does the rig the camera does not
/// see: the third-person body stands behind the arms in first person, drawn for its
/// shadow only.
/// kNVSE's SetActorAnimationPath and AnimGroupOverride on the player
/// (docs/design/knvse-anim.md): each frame the game says which replacement files apply
/// now, conditions run (`Game::anim_overrides_now`); when that changes, each rig takes
/// the new files once their prefetches settle and forgets the clips it chose. Until
/// then the last complete selection keeps playing [design].
fn apply_anim_overrides(
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    sim: Option<ResMut<nvf_play::sim::SimState>>,
    mut state: ResMut<PlayerBody>,
    mut parts: Option<ResMut<ActorParts>>,
    data: Option<Res<nvf_assets::GameData>>,
    mut current: Local<[PlayerOverrides; 2]>,
) {
    let (Some(rt), Some(mut sim)) = (script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim) else { return };
    let forced = rt.game.take_player_anim_refresh() || std::mem::take(&mut state.force_anim_refresh);
    let empty = rt.game.anim_paths.actor.is_empty() && rt.game.anim_paths.weapon.is_empty() && rt.game.anim_folders.active.is_empty() && current.iter().all(|c| c.paths.is_empty());
    if empty && !forced {
        return;
    }
    let now = nvf_play::script::with_world(rt, &mut sim, |rt| {
        if forced {
            rt.game.refresh_anim_folders_for(FormId::PLAYER_REF);
        }
        [rt.game.anim_overrides_now(FormId::PLAYER_REF, false), rt.game.anim_overrides_now(FormId::PLAYER_REF, true)]
    });
    for (i, paths) in now.into_iter().enumerate() {
        let current = &mut current[i];
        if forced || current.paths != paths {
            // By file name, in stack order (a later file wins, `Rig::clip`).
            let mut map: HashMap<String, Vec<String>> = HashMap::new();
            for p in &paths {
                map.entry(p.rsplit('\\').next().unwrap_or(p).to_ascii_lowercase()).or_default().push(p.clone());
                // [design] Start reading replacement KF clips ahead of the next clip pick.
                if let (Some(parts), Some(data)) = (parts.as_deref_mut(), data.as_deref()) {
                    parts.prefetch_clip(data, &format!("meshes\\{p}"));
                }
            }
            info!("player {} rig: {} kNVSE replacement file(s){}", if i == 1 { "First" } else { "Third" }, paths.len(), if paths.is_empty() { String::new() } else { format!(": {}", paths.join(", ")) });
            current.paths = paths;
            current.pending = Some(Arc::new(map));
        }
        current.activate_ready(|path| {
            parts.as_deref_mut().is_none_or(|parts| data.is_none() || parts.prefetched_clip_ready(&format!("meshes\\{path}")))
        });
    }
    let Some(body) = state.body.as_mut() else { return };
    let rigs = [Some(&mut body.third), body.first.as_mut()];
    for (i, rig) in rigs.into_iter().enumerate() {
        let Some(rig) = rig else { continue };
        if forced || !Arc::ptr_eq(&rig.overrides, &current[i].active) {
            rig.overrides = current[i].active.clone();
            rig.clips.clear();
            rig.variants.clear();
        }
    }
}

/// Bind `InsertNode` and `AttachModel` descendants of the player's rigs into each rig's
/// `Animator` (`set_runtime_extra`) so KF clips can drive attachment points and attached
/// item sub-parts (e.g. B42 Inject's `B42AttachPointL`, `##Needle_B42`, `##Stim_B42`,
/// `##Cap_B42`). Steady frames with no structural changes do zero walks [design].
#[allow(clippy::type_complexity)]
fn sync_runtime_extra(
    mut state: ResMut<PlayerBody>,
    children: Query<&Children>,
    runtime_nodes: Query<(&Name, Option<&crate::nif_attachments::AttachedNode>), Or<(With<crate::nif_mirror::InsertedNode>, With<crate::nif_attachments::AttachedNode>)>>,
    changed: Query<(), Or<(Added<crate::nif_mirror::InsertedNode>, Added<crate::nif_attachments::AttachedNode>, Changed<Name>)>>,
    mut removed_inserted: RemovedComponents<crate::nif_mirror::InsertedNode>,
    mut removed_attached: RemovedComponents<crate::nif_attachments::AttachedNode>,
    mut last_roots: Local<[Option<Entity>; 2]>,
) {
    let dirty = !changed.is_empty()
        || removed_inserted.read().next().is_some()
        || removed_attached.read().next().is_some();
    let Some(body) = state.body.as_mut() else {
        *last_roots = [None, None];
        return;
    };
    let rigs = [Some(&mut body.third), body.first.as_mut()];
    for (i, rig) in rigs.into_iter().enumerate() {
        let Some(rig) = rig else {
            last_roots[i] = None;
            continue;
        };
        let root_changed = last_roots[i] != Some(rig.root);
        let stale = rig.animator.runtime_extra().iter().any(|x| runtime_nodes.get(x.entity).is_err());
        if !dirty && !root_changed && !stale {
            continue;
        }
        last_roots[i] = Some(rig.root);
        let mut found = Vec::new();
        let mut stack = vec![rig.root];
        let mut steps = 0usize;
        while let Some(e) = stack.pop() {
            steps += 1;
            if steps > 4096 {
                break;
            }
            if e != rig.root {
                if let Ok((name, attached)) = runtime_nodes.get(e) {
                    let s = name.as_str();
                    if !s.is_empty() {
                        let bind = attached.map_or(Transform::IDENTITY, |a| a.source.local);
                        found.push(ExtraNode { name: s.to_string(), entity: e, bind });
                    }
                }
            }
            if let Ok(ch) = children.get(e) {
                stack.extend(ch.iter().rev());
            }
        }
        rig.animator.set_runtime_extra(found);
    }
}

/// Keep entities attached to the player's third-person rig (`AttachModel` / `ANIO`) on
/// `SHADOW_LAYER` while the camera is in first person and on `BODY_LAYER` in third person
/// so third-person hand attachments never float visibly in first-person view [design].
fn sync_third_layers(
    state: Res<PlayerBody>,
    mut commands: Commands,
    attached: Query<(Entity, Option<&RenderLayers>), With<PlayerThirdLayer>>,
    layers: Query<Option<&RenderLayers>>,
) {
    let want = state.third_person_layer();
    // After the camera hands back first person, a cached hidden body in show_rigs
    // must still be shadow-only on the meshes themselves.
    if let Some(third) = state.body.as_ref().map(|b| &b.third).filter(|r| r.seen.is_some_and(|s| !s.body)) {
        for part in &third.drawn {
            if layers.get(part.entity).is_ok_and(|current| current != Some(&want)) {
                commands.entity(part.entity).insert(want.clone());
            }
        }
    }
    for (e, current) in &attached {
        if current != Some(&want) {
            commands.entity(e).insert(want.clone());
        }
    }
}

/// Camera idles hand back their final direction. Gameplay overlays keep player look.
fn apply_idle_view(player: &mut Player, idle_view: &mut Option<Quat>, view: Option<IdleView>) {
    if let Some(view) = view {
        player.body_view = Some(view.rotation);
        *idle_view = (!view.preserve_look).then_some(view.rotation);
    } else if let Some(view) = idle_view.take() {
        let forward = view * Vec3::Y;
        player.heading = forward.x.atan2(forward.y);
        player.pitch = forward.z.clamp(-1.0, 1.0).asin();
    }
}

fn drive_weapon_emitters(state: Res<PlayerBody>, mut emitters: Query<&mut crate::particles::ModelEmitter>) {
    let Some(body) = state.body.as_ref() else { return };
    let first_seen = body.first.as_ref().is_some_and(|f| f.shown == Some(true));
    let third_seen = body.third.seen.is_some_and(|s| s.body && s.weapon);
    for (rig, seen) in std::iter::once((&body.third, third_seen)).chain(body.first.as_ref().map(|f| (f, first_seen))) {
        let Some((holder, names)) = &rig.weapon_emitter else { continue };
        let Ok(mut em) = emitters.get_mut(*holder) else { continue };
        let mut on: HashMap<String, Option<f32>> = HashMap::new();
        for name in names.iter().filter(|_| seen) {
            if rig.animator.visible(name) == Some(false) {
                continue;
            }
            if let Some((true, rate)) = rig.animator.emitter(name) {
                on.insert(name.clone(), rate);
            }
        }
        let was = em.driven.as_ref().map_or(0, HashMap::len);
        if was != on.len() {
            // Smoke tests read it (`thrown-dynamite`): the fuse lit in the hand.
            info!("player {:?} rig weapon particles: {}", rig.view, if on.is_empty() { "off".to_string() } else { format!("{:?} on", on.keys().collect::<Vec<_>>()) });
        }
        if em.driven.as_ref() != Some(&on) {
            em.driven = Some(on);
        }
    }
}

/// The aim and block clips are all in and none is leaving (the arms' aim has crossed over).
fn aim_layers_settled(a: &Animator) -> bool {
    let aim = |tag: u32| (TAG_AIM..TAG_AIM + 3).contains(&tag);
    a.layers.iter().any(|l| aim(l.tag)) && a.layers.iter().filter(|l| aim(l.tag)).all(|l| !l.is_leaving() && l.ease >= 1.0)
}

/// The game clock, and the real one (the player's aim runs on it while VATS mode marks).
type TimeAndReal<'w> = (Res<'w, Time>, Option<Res<'w, Time<Real>>>);

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn drive_body(
    mut commands: Commands,
    (time, play_clock, paused, turbo, sim, mut told_scale, sequences, mut trace, stance_motion): (TimeAndReal, Option<Res<nvf_play::pause::PlayClock>>, Option<Res<nvf_play::pause::Paused>>, Option<Res<nvf_play::script::PlayerTimeScale>>, Option<Res<nvf_play::sim::SimState>>, Local<Option<f32>>, Res<crate::script_sequences::PlayerSequences>, Local<MotionTrace>, Option<Res<nvf_play::stance::StanceMotion>>),
    d: Res<PlayWorld>,
    intent: Res<MoveIntent>,
    control: Res<PlayerControl>,
    mut phys: ResMut<PhysState>,
    mut player: ResMut<Player>,
    mut view: ResMut<BodyView>,
    mut state: ResMut<PlayerBody>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    mut transforms: Query<&mut Transform>,
    mut visibility: Query<&mut Visibility>,
    mut anim: ResMut<WeaponAnim>,
    (furniture, mut idles, mut seat, (mut pip, glance, mut check, mut glance_face), cams, first_fov, limbs, (death, knock), (zoom, combat, script, mut true_sights, scope, (scope_overlay, render_fx), mut lens3d, lens_sway), (ahead, mut lunge, s1st, vats, inertia, mut blows, photo)): (
        Res<crate::furniture::BodyOverride>,
        ResMut<PlayerIdles>,
        ResMut<nvf_play::furniture::PlayerSeat>,
        (ResMut<nvf_play::pipboy::PipBoy>, Res<nvf_play::pipboy::glance::Glance>, ResMut<crate::pipboy_check::PlayerCheck>, ResMut<nvf_play::pipboy::glance::GlanceFace>),
        Query<&Projection, With<nvf_play::PlayerCamera>>,
        (Option<Res<nvf_play::free_cam::FirstPersonFov>>, Option<Res<crate::Args>>, Option<Res<nvf_play::pipboy::touch_presentation::PipBoySize>>, Option<Res<crate::split::view::HalfAspect>>, Option<Res<nvf_play::pipboy::glance::GlanceSize>>),
        Option<Res<nvf_play::combat::PlayerLimbs>>,
        (Res<crate::death_cam::DeathCam>, Res<crate::player_knockdown::PlayerKnockdown>),
        (Option<Res<nvf_play::aim_zoom::AimZoom>>, Option<Res<nvf_play::combat::Combat>>, Option<Res<ScriptState>>, Option<ResMut<nvf_play::aim_zoom::TrueSights>>, Option<Res<nvf_play::aim_zoom::Scope>>, (Option<Res<crate::scope_view::ScopeCompositeTargets>>, Option<Res<nvf_play::codemod_p3c::Phase3cBridge>>), Option<ResMut<nvf_play::aim_zoom::Scope3d>>, Option<Res<nvf_play::aim_zoom::LensSway>>),
        (Res<crate::weapon_lower::Ahead>, ResMut<nvf_play::player::Lunge>, Option<Res<nvf_play::console::ShowFirstPerson>>, Option<Res<nvf_play::vats_mode::VatsMode>>, Option<Res<nvf_play::inertia::MovementInertia>>, Option<ResMut<PlayerBlows>>, Option<Res<nvf_play::photo_mode::PhotoMode>>),
    ),
    (mut driven, parents, sighting_nodes, sighting_changed, mut toddler, script_nodes, script_edited, location, free_turn, (posed_by_mod, root_by_mod)): (ResMut<nvf_play::player::ViewDriven>, Query<&ChildOf>, Query<(Option<&Name>, Option<&Children>)>, SightingChangedQuery, Option<ResMut<nvf_play::player::PlayerToddler>>, ScriptNodes, ScriptEditedQuery, Option<Res<nvf_play::Location>>, Option<Res<nvf_play::control::FreeTurn>>, (Option<Res<nvf_play::codemod_p4a::PlayerPosedByMod>>, Option<Res<nvf_play::codemod_p4a::RootMotionOverride>>)),
) {
    let state = &mut *state;
    // Third-person body motion's main switch, said at the start and when it changes.
    let motion_on = state.third_motion.on;
    if state.motion.third_told != Some(motion_on) {
        state.motion.third_told = Some(motion_on);
        info!("third-person motion: {}", if motion_on { "on" } else { "off" });
    }
    // The body in first person, said at the start and when it changes: what the view
    // shows of the worn armour depends on it (#5839).
    if state.motion.first_body_told != Some(state.first_person_body) {
        state.motion.first_body_told = Some(state.first_person_body);
        info!("first-person body: {}", if state.first_person_body { "on" } else { "off" });
    }
    // Photo mode's Hide Player: no rig is drawn (the shadow stays).
    let hidden = photo.as_deref().is_some_and(|p| p.hides_player());
    player.body_view = None;
    // Set again below while the body's attack clip carries the player.
    let was_carrying = std::mem::replace(&mut lunge.carrying, false);
    // Set again below when the sights come up; not on the frames that leave early.
    if let Some(t) = true_sights.as_deref_mut() {
        t.0 = false;
    }
    anim.drawing = false;
    anim.holstering = false;
    state.head_eye = None;
    let own_body = state.first_person_body;
    let talk = state.talk;
    let seat_look = std::mem::take(&mut seat.look);
    // A footfall since the body was last posed is used this frame or dropped, never kept
    // through furniture, death or a missing body to arrive after.
    let third_step = std::mem::take(&mut state.motion.third_step);
    let Some(body) = state.body.as_mut() else {
        player.body_eye = None;
        view.pivot = None;
        // No body to time the weapon: it is ready as soon as it is wanted out.
        anim.ready = control.weapon_out;
        anim.muzzle = None;
        anim.casing = None;
        state.muzzle_entity = None;
        state.casing_entity = None;
        state.weapon_aim = None;
        return;
    };
    if death.down() || knock.ragdolled() {
        // Dead or knocked down: the clips stop and the ragdoll has the body
        // (`death_cam.rs`, `player_knockdown.rs`). The whole body is drawn, but for its
        // head while the view is inside it (a knockdown's view is outside).
        anim.ready = false;
        anim.muzzle = None;
        anim.casing = None;
        state.muzzle_entity = None;
        state.casing_entity = None;
        state.weapon_aim = None;
        // The third-person body motion starts again from rest when the body is the player's.
        state.motion.third.reset();
        show_rigs(body, &mut commands, &mut visibility, Seen { body: true, head: death.third_person() || knock.ragdolled(), arms: true, weapon: true }, false, hidden);
        return;
    }
    let (time, real) = time;
    // Turbo slows the world's clock, not the player's clips (magic-archetypes.md §2).
    let dt = time.delta_secs() * turbo.as_deref().map_or(1.0, |t| t.0);
    // The player's own aim (the aim clips, the true iron sights, the body squaring to the
    // view, the arms' sway down the sights): on the real clock while VATS mode marks, at
    // its usual pace with the world slowed (#6873, vats-mode.md §4, §11.5).
    let aim_dt = nvf_play::vats_mode::aim_seconds_in(vats.as_deref(), dt, real.as_ref().map_or(0.0, |r| r.delta_secs()));
    if !paused.as_deref().is_some_and(|p| p.0) {
        if let Some((_, clock)) = body.third.weapon_materials.as_mut() {
            *clock += dt;
        }
        if let Some((_, clock)) = body.first.as_mut().and_then(|f| f.weapon_materials.as_mut()) {
            *clock += dt;
        }
    }
    let m = &mut state.motion;
    let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };

    // What the character is doing.
    let (grounded, swimming, ground_gap) = phys.player.as_ref().map_or((true, false, None), |c| (c.grounded, c.swimming, c.ground_gap));
    // The body's vertical velocity in the air, for the weapon's jump and landing.
    let vertical = phys.player.as_ref().filter(|c| !c.grounded && !c.swimming).map_or(0.0, |c| c.vertical_speed);
    let stance = if swimming {
        Stance::Swim
    } else if control.sneak {
        Stance::Sneak
    } else {
        Stance::Stand
    };
    // The movement clips: the keys', or with movement inertia the way the body glides
    // once the keys are let go or brakes against them (`nvf_play::inertia`).
    let (forward, right, fast) = if d.auto_walk > 0.0 {
        (1.0, 0.0, true)
    } else {
        let (f, r, walk) = inertia.as_deref().map_or((intent.forward, intent.right, intent.walk), |i| i.clip_intent(intent.forward, intent.right, intent.walk, player.heading));
        // A sprint from a walk (Always Run off) runs: the run clips from half a sprint on
        // (`nvf_play::sprint`).
        let sprint_runs = stance_motion.as_deref().is_some_and(|s| s.sprint_share >= nvf_play::sprint::RUN_GAIT_FROM);
        (f, r, !walk || sprint_runs)
    };
    let feet = player.feet;
    // The game putting the player somewhere (a door, a load, a script's move: a new
    // `Player::placed`), or a step farther than [`PLACED_STEP`] in a frame, is no motion: the
    // frame's step and turn are not counted, and the third-person body motion starts again
    // from rest. Counted, a jump of thousands of units through a door would run the smoothed
    // speed and velocity up for most of a second after it.
    let placed = (player.placed.is_some() && player.placed != m.placed_seen) || m.last_feet.is_some_and(|l| (feet[0] - l[0]).hypot(feet[1] - l[1]) > PLACED_STEP);
    m.placed_seen = player.placed;
    if placed {
        m.third.reset();
    }
    if dt > 0.0 && !placed {
        // The step's speed, velocity and turn rate, smoothed alike at any frame rate.
        let follow = |tau: f32| 1.0 - (-dt / tau).exp();
        let step = m.last_feet.map_or(Vec2::ZERO, |l| Vec2::new(feet[0] - l[0], feet[1] - l[1]) / dt);
        let moved = step.length();
        m.speed += (moved - m.speed) * follow(0.15);
        // In the view's frame: the heading is clockwise from +y.
        let (sin, cos) = player.heading.sin_cos();
        let local = Vec2::new(step.x * cos - step.y * sin, step.x * sin + step.y * cos);
        m.velocity += (local - m.velocity) * follow(0.1);
        if let Some(h) = m.last_heading {
            let dh = (player.heading - h + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            m.turn_rate += (dh / dt - m.turn_rate) * follow(0.1);
        }
    }
    m.last_feet = Some(feet);
    m.last_heading = Some(player.heading);
    // The body and the view are drawn lifted over a step or a bump climbed in one physics
    // step, so they climb it smoothly; the feet stay where the character is
    // (`nvf_play::phys::step_lift`, owner's playtest list 7 item 9).
    let feet = [feet[0], feet[1], feet[2] + phys.drawn_lift_of(FormId::PLAYER_REF.0)];
    let airborne_before = m.airborne;
    m.airborne = if grounded || swimming { 0.0 } else { m.airborne + dt };
    let was_falling = m.falling;
    m.falling = m.airborne > 0.0 && (m.falling || (m.airborne >= AIRBORNE_LOOP && ground_gap.is_none_or(|g| g > FALL_GAP)));
    let landing = was_falling && airborne_before >= AIRBORNE_LAND && m.airborne == 0.0 && m.fall_speed > LAND_MIN_FALL;
    if was_falling && airborne_before >= AIRBORNE_LAND && m.airborne == 0.0 && !landing {
        info!("player view: down again after {airborne_before:.2}s off the ground without a fall ({:.0} units/s): no landing", m.fall_speed);
    }
    if m.airborne > 0.0 {
        m.fall_speed = m.fall_speed.max(-vertical);
    } else {
        if landing {
            m.landed_speed = m.fall_speed;
            info!("player view: landed at {:.0} units/s", m.landed_speed);
        }
        m.fall_speed = 0.0;
    }
    m.falls += u32::from(m.falling && !was_falling);
    m.landings += u32::from(landing);
    if m.falling != was_falling {
        let gap = ground_gap.map_or("out of reach".to_string(), |g| format!("{g:.1} units"));
        debug!("player body: {} after {:.2}s in the air (ground {gap} below)", if m.falling { "falling" } else { "down again" }, airborne_before.max(m.airborne));
    }

    let script_scale = sim.as_deref().and_then(|s| s.script_scale(FormId::PLAYER_REF.0)).unwrap_or(1.0).max(nvf_play::sim::MIN_DRAWN_SCALE);
    // From outside in a co-op revive too, the view held in first person meanwhile
    // (`PlayerKnockdown::camera_outside`): no first-person arms at the eye.
    let third_view = knock.third_person_view(&control);
    if seat.seated && furniture.0.is_none() {
        // Vehicle-mounted seat without a furniture animation clip: suppress the headless
        // first-person own-body rig so it never stands awkwardly on the vehicle chassis.
        player.body_eye = None;
        view.pivot = None;
        m.head.pivot_reset();
        anim.ready = false;
        anim.muzzle = None;
        anim.casing = None;
        state.muzzle_entity = None;
        state.casing_entity = None;
        state.weapon_aim = None;
        show_rigs(body, &mut commands, &mut visibility, Seen { body: false, head: false, arms: false, weapon: false }, false, hidden);
        return;
    }
    if let Some(o) = furniture.0.as_ref() {
        // On furniture: the third-person body plays the furniture's clip where the
        // furniture has it. In first person the view is that body's eye and the body is
        // not drawn (seen from inside it gets in the way of looking round) [design],
        // unless the body is wanted in first person: then all but its head is, and the
        // view turns only as far as a neck does, so it never looks into the body.
        let root = Transform { translation: Vec3::from_array(o.pos), rotation: Quat::from_rotation_z(-o.heading), scale: Vec3::splat(body.scale * script_scale) };
        let mut eye = pose_furniture(&mut body.third, o, &idles.third, dt, root, &mut transforms);
        let pelvis = body.third.animator.skel.by_name.get("Bip01 Pelvis").copied();
        // A body on a bed: the frame it lies in is its pelvis's.
        let lying = o.lying.then(|| pelvis.map_or(root.rotation, |b| bone_turn(&body.third, b, o.heading)));
        let own_body = if let (Some(frame), false) = (lying, third_view) {
            // Lying down: the view is the lying body's, drawn or not ([`lying_view`]),
            // but in a conversation's close-up ([`lying_frame`], [`TalkZoom::view`]).
            let third = &body.third;
            let (mut heading, mut pitch) = (player.heading, player.pitch);
            let (v, [forward, up], within) = lying_frame(&mut m.lying, &mut m.seat_settled, frame, &mut heading, &mut pitch, seat_look, talk.aim, dt);
            (player.heading, player.pitch) = (heading, pitch);
            m.seat_facing = None;
            // The camera leans with the head: its right, the way it looks and its top.
            player.body_view = talk.view(Some(Quat::from_mat3(&Mat3::from_cols(forward.cross(up), forward, up))), heading, pitch);
            // With the body drawn the eyes go round the neck with the view, about the
            // body's own length, as a head turned on a pillow: the open neck stays
            // behind the view.
            if let (true, Some(e), Some(h)) = (own_body, eye.as_mut(), third.head) {
                let root_m = Affine3A::from_scale_rotation_translation(root.scale, root.rotation, root.translation);
                let neck = Vec3::from((root_m * third.animator.model_space(h)).translation);
                let faces = frame.inverse() * (bone_turn(third, h, o.heading) * Vec3::Y);
                *e = neck + Quat::from_axis_angle(frame * Vec3::Z, faces.x.atan2(faces.y) - v.turn) * (*e - neck);
            }
            own_body && within
        } else if own_body && !third_view {
            use std::f32::consts::TAU;
            let third = &body.third;
            m.lying = None;
            // The way the body faces is its pelvis's: the clips of getting on and off
            // turn it inside the rig. The view turns with it (owner report 2026-10-10:
            // sitting down, the camera "didn't move in line with the rest of the body"),
            // and within a neck's reach of it is the player's.
            let facing = pelvis.map_or(o.heading, |b| bone_heading(third, b, o.heading)).rem_euclid(TAU);
            // Not in a conversation's close-up: its aim has the view ([`seated_view`]).
            let last = m.seat_facing.replace(facing);
            let (heading, pitch, within) = seated_view(player.heading, player.pitch, facing, last, &mut m.seat_settled, talk.aim, dt);
            (player.heading, player.pitch) = (heading, pitch);
            // The eyes go round the neck with the view, as a turned head's do: the open
            // neck stays behind the view whichever way it looks.
            if let (Some(e), Some(h)) = (eye.as_mut(), third.head) {
                let root_m = Affine3A::from_scale_rotation_translation(root.scale, root.rotation, root.translation);
                let neck = Vec3::from((root_m * third.animator.model_space(h)).translation);
                *e = neck + Quat::from_rotation_z(bone_heading(third, h, o.heading) - heading) * (*e - neck);
            }
            within
        } else {
            m.seat_settled = false;
            m.seat_facing = None;
            m.lying = None;
            false
        };
        // Not seen in a conversation's close-up ([`TalkZoom::hides`]).
        let own_hidden = talk.hides(own_body);
        note_own_hidden(&mut state.own_hidden, own_hidden);
        let own_body = own_body && !own_hidden;
        // Getting on or off a bed in first person, the eye keeps in front of what lies
        // between it and the pelvis (a bunk's upper rails, #6956); lying, the view is
        // left as it is ([`lying_view`], #177).
        if let (true, Some(e), Some(b)) = (bed_clip_eye_guarded(o.lying, o.looped, third_view), eye.as_mut(), pelvis) {
            let root_m = Affine3A::from_scale_rotation_translation(root.scale, root.rotation, root.translation);
            let from = Vec3::from((root_m * body.third.animator.model_space(b)).translation);
            let d = *e - from;
            let len = d.length();
            if len > 1e-3 {
                let hits = phys.ray_all(from.to_array(), d.to_array(), len + crate::death_cam::WALL_MARGIN, bed_eye_filter());
                let cleared = clear_eye(from, *e, hits.iter().map(|h| h.distance), crate::death_cam::WALL_MARGIN);
                if cleared != *e && !m.bed_eye_pulled {
                    debug!("player view: getting on or off a bed, the eye pulled {:.1} units towards the pelvis, clear of the bed", (cleared - *e).length());
                }
                m.bed_eye_pulled = cleared != *e;
                *e = cleared;
            }
        }
        player.body_eye = eye.map(|e| e.to_array());
        state.head_eye = eye.filter(|_| third_view).map(|e| e.to_array());
        // Third person: the pivot is above the body; the further the body has lain
        // back, the higher, clear of the bed.
        let lift = lying.map_or(0.0, |frame| LYING_PIVOT_UP * (1.0 - (frame * Vec3::Z).z).clamp(0.0, 1.0));
        view.pivot = eye.map(|e| [o.pos[0], o.pos[1], e.z + 5.0 + lift]);
        m.head.pivot_reset();
        // The third-person body motion stands aside on furniture (lying down too) and fades.
        m.third.update(&state.third_motion, &ThirdMotionInput { dt, heading: player.heading, pitch: player.pitch, footstep: third_step, ..default() });
        anim.ready = false;
        anim.muzzle = None;
        anim.casing = None;
        state.muzzle_entity = None;
        state.casing_entity = None;
        state.weapon_aim = None;
        show_rigs(body, &mut commands, &mut visibility, Seen::on_furniture(third_view, own_body, state.out_of_view, o.lying), false, hidden);
        return;
    }
    if body.third.furniture.take().is_some() {
        body.third.animator.cut(TAG_FURNITURE);
    }
    m.seat_settled = false;
    m.seat_facing = None;
    m.lying = None;
    // The weapon: draw and holster, timed by the clips of the rig in view.
    let prefix = m.prefix;
    let timing_rig = match body.first.as_mut() {
        Some(f) if !third_view => f,
        _ => &mut body.third,
    };
    let (draw_t, away_t) = timing_rig.transitions(&mut ctx, stance, prefix);
    // The Equip Speed perks (Quick Draw): the draw and holster take 1 ÷ the rate as long;
    // times the player's Agility (the original's), or with Weapon Handling the weapon's
    // weight and the attributes by its class (`nvf_play::inertia::MovementInertia::equip_rate`).
    let equip_pace = inertia.as_deref().map_or(1.0, |i| i.equip_rate());
    let eq = if anim.equip_rate > 0.0 { anim.equip_rate } else { 1.0 } * equip_pace;
    // With movement inertia the clip is played along its curve (`equip_curve`, `Frame::equip_at`):
    // the weapon changes hands when the curve reaches the clip's own moment for it.
    let warped = inertia.as_deref().is_some_and(|i| i.smooth_hands());
    // Played by its motion (`ClipMotion`): the moment is where the curve reaches the motion
    // done by then.
    let (draw_c, away_c) = (timing_rig.clip(&mut ctx, ClipKey::Equip(stance, prefix, true)), timing_rig.clip(&mut ctx, ClipKey::Equip(stance, prefix, false)));
    let skel = timing_rig.animator.skel.clone();
    let quick = |t: fnv_actor::player_clips::Transition, c: Option<&Arc<ClipInfo>>| {
        let length = t.length / eq;
        let moved = |x: f32| c.map_or(x, |c| c.motion(&skel).done_at(x));
        let switch_at = if warped && t.length > 0.0 { length * equip_curve_inv(moved(t.switch_at / t.length)) } else { t.switch_at / eq };
        fnv_actor::player_clips::Transition { length, switch_at }
    };
    let (draw_t, away_t) = (quick(draw_t, draw_c.as_ref()), quick(away_t, away_c.as_ref()));
    let want_out = control.weapon_out && stance != Stance::Swim;
    let mut events = std::mem::take(&mut m.events);
    m.hands.update(want_out, dt, draw_t, away_t, &mut events);
    let equip_at = match m.hands.phase {
        WeaponPhase::Drawing if warped && draw_t.length > 0.0 => Some(equip_curve(m.hands.time / draw_t.length)),
        WeaponPhase::Holstering if warped && away_t.length > 0.0 => Some(equip_curve(m.hands.time / away_t.length)),
        _ => None,
    };
    // The first-person view's way into a crouch and out of one (`Frame::stance_fade`): a
    // timer over the cross-over's time, for the clips' fades while it runs and for the log.
    let crouching = stance == Stance::Sneak;
    let crouch_seconds = inertia.as_deref().filter(|i| i.eased_crouch() && stance != Stance::Swim).map(|i| i.crouch_seconds(crouching));
    let stance_fade = match crouch_seconds {
        Some(t) => {
            let goal = f32::from(u8::from(crouching));
            let was = m.crouch.value;
            m.crouch.retarget(goal, t, 1.0);
            m.crouch.step(dt);
            if m.crouch.value == goal && was != goal {
                info!("player view: {} (eased crouch)", if crouching { "crouched" } else { "standing" });
            }
            (m.crouch.value != goal || was != goal).then_some(t)
        }
        None => {
            m.crouch = nvf_play::ease::EaseOut::at(f32::from(u8::from(crouching)));
            None
        }
    };

    // Attacks and reloads (combat): the clips of the weapon, their timing in the rig in
    // view, and whether combat started one since the last frame.
    // A melee swing plays the clip combat chose (a combo's next group, a power attack's
    // direction; `fnv_combat::melee`), else the weapon's attack animation.
    let attack = match anim.swing.clone() {
        Some(stem) => m.intern(stem),
        None => m.intern(attack_stem(anim.attack.as_deref())),
    };
    let reload = anim.reload.clone().map(|r| m.intern(r));
    let attack_clip = timing_rig.clip(&mut ctx, ClipKey::Attack(stance, prefix, attack, timing_rig.sights_clips(control.aiming)));
    let reload_clip = reload.and_then(|r| timing_rig.clip(&mut ctx, ClipKey::Reload(stance, prefix, r)));
    // A reload keeps a lowered weapon up for its length (`weapon_lower.rs`).
    let reload_len = reload_clip.as_ref().map_or(0.0, |c| c.clip.length() / if anim.reload_rate > 0.0 { anim.reload_rate } else { 1.0 });
    let reload_open = reload.and_then(|r| timing_rig.clip(&mut ctx, ClipKey::ReloadOpen(stance, prefix, r)));
    let jam = anim.jam.clone().map(|j| m.intern(j));
    let jam_len = jam.and_then(|j| timing_rig.clip(&mut ctx, ClipKey::Reload(stance, prefix, j))).map(|c| c.clip.length()).filter(|l| *l > 0.0);
    anim.timing = nvf_play::combat::clip_timing(
        attack_clip.as_ref().map(|c| (c.clip.length(), c.keys.hit, c.keys.hit.zip(c.keys.loop_end).filter(|(fire, back)| fire < back).map(|(_, back)| back))),
        reload_clip.as_ref().map(|c| (c.clip.length(), c.keys.hit)),
        reload_open.as_ref().map(|c| c.clip.length()),
        attack_clip.as_ref().and_then(|c| c.keys.next_attack.as_ref()).map(|(t, v)| (*t, v.as_str())),
        attack_clip.as_ref().and_then(|c| c.keys.attach),
    );
    anim.timing.jam_len = jam_len;
    anim.ejects_on_key = attack_clip.as_ref().is_some_and(|c| c.keys.eject.is_some());
    anim.timed = Some(attack.to_string());
    anim.ready = m.hands.phase == WeaponPhase::Drawn && m.hands.in_hand;
    anim.drawing = m.hands.phase == WeaponPhase::Drawing;
    anim.holstering = m.hands.phase == WeaponPhase::Holstering;
    let attack_now = anim.attacks != m.attacks_seen;
    let reload_now = anim.reloads != m.reloads_seen;
    let reload_round_now = anim.reload_rounds != m.reload_rounds_seen;
    let spin_now = anim.spin_ups != m.spin_ups_seen;
    let wind_now = anim.wind_ups != m.wind_ups_seen;
    m.wind_ups_seen = anim.wind_ups;
    m.attacks_seen = anim.attacks;
    m.reloads_seen = anim.reloads;
    m.reload_rounds_seen = anim.reload_rounds;
    let jam_now = anim.jams != m.jams_seen;
    m.jams_seen = anim.jams;
    m.spin_ups_seen = anim.spin_ups;

    // While an idle turns the first-person view, its rig keeps the heading the idle
    // started at and the camera node alone places the view: mouse look and movement are
    // ignored (`nvf_play::player::ViewDriven`) [design: the owner's wish, playtest of
    // 2026-10-11; the opening's scripts leave looking on, so the original may let the
    // view turn; hypothesis that the body does not swing round with the view].
    if !idles.holds_camera() {
        if let Some(h) = idles.held.take() {
            seat.hold = None;
            // The character stands where it stood before the idles held it, clear of what
            // it collides with: let go where it was held (the opening's marker, against
            // the bed), it was pushed up onto the bed frame [design: owner report
            // 2026-10-16; idles.md §4]. The stand-up ends with the view over the marker,
            // so the view steps aside by that much (22 units in the opening).
            let hit = phys.place_player(h.free, 60.0, 200.0);
            let stood = phys.player.as_ref().map_or(h.free, |c| c.feet);
            info!(
                "player view: idle over; the character stands at ({:.0}, {:.0}, {:.0}), {:.0} units from where it was held{}",
                stood[0],
                stood[1],
                stood[2],
                (stood[0] - h.feet[0]).hypot(stood[1] - h.feet[1]),
                if hit.is_some() { "" } else { " (no ground under it)" }
            );
            player.feet = stood;
            m.after_idle = Some(1.0);
        }
    }
    // The game put the player somewhere else while held (a script's move landing after
    // the idle began): the scene plays there.
    if let Some(h) = idles.held.and_then(|h| h.moved(player.placed, player.heading, player.pitch)) {
        info!("player view: the game moved the player while an idle holds them: held at ({:.0}, {:.0}, {:.0}) now", h.feet[0], h.feet[1], h.feet[2]);
        idles.held = Some(h);
    }
    // A second later: where the collision has left the character (a smoke check).
    if let Some(t) = m.after_idle.as_mut() {
        *t -= dt;
        if *t <= 0.0 {
            m.after_idle = None;
            let at = player.feet;
            info!("player view: a second after the idle the character stands at ({:.0}, {:.0}, {:.0})", at[0], at[1], at[2]);
        }
    }
    if driven.0 != idles.held.is_some() {
        driven.0 = idles.held.is_some();
        info!("player view: {}", if driven.0 { "driven by an idle's camera node; mouse look and movement ignored" } else { "back to the player" });
        if own_body {
            info!("player body: {} in first person", if driven.0 { "not drawn while the idle drives the view" } else { "drawn again" });
        }
    }
    // The switches of Advanced movement (`nvf_play::inertia::MovementInertia`, the main
    // switch over all but the recoil and the sway, #9744; the sway's, the head bob's and the
    // breath's are `PlayerBody`'s).
    let smooth_with = inertia.as_deref().filter(|i| i.smooth_hands());
    let smooth = smooth_with.is_some();
    let advanced = inertia.as_deref().is_none_or(|i| i.advanced);
    let is_toddler = toddler.as_deref().is_some_and(|t| t.active);
    if let Some(t) = toddler.as_deref_mut() {
        t.clip_walk_speed = if t.active {
            let key = ClipKey::Move(Stance::Stand, body.female, false, Dir::Forward, None, false, true);
            body.third
                .clip(&mut ctx, key)
                .and_then(|c| c.speed)
                .or_else(|| body.first.as_mut().and_then(|f| f.clip(&mut ctx, key)).and_then(|c| c.speed))
        } else {
            None
        };
    }
    // Sprint (`sprint_view.rs`): its share (also eases the first-person pistol pace out to the
    // ground-speed match, #8380) and how out of breath it left the player.
    let (sprint_share, winded) = stance_motion.as_deref().map_or((0.0, 0.0), |s| (s.sprint_share, s.winded));
    let frame = Frame {
        inertia: smooth,
        pipboy_manual: pip.manual_pose(),
        crouch_jump: inertia.as_deref().is_some_and(|i| i.eased_crouch()),
        aim_fade: inertia.as_deref().filter(|i| i.smooth_hands() || i.handles()).map(|i| i.aim_seconds(control.aiming)),
        stance_fade,
        move_fade: smooth.then_some(nvf_play::inertia::MOVE_FADE_SECONDS),
        land_stretch: inertia.as_deref().filter(|i| i.landing_weight()).map(|i| i.land_stretch(m.landed_speed)),
        hands_pace: smooth_with.map(|i| i.hands()),
        equip_at,
        dt,
        aim_dt,
        stance,
        dirs: direction_weights(forward, right),
        mirror_left: motion_on && advanced && third_view,
        fast,
        female: body.female,
        // No limp with the weapon drawn: its own walk plays (`locomotion::Locomotion::
        // posture_set`, owner 2026-11-30; most weapon limps hold no leg tracks).
        limping: limbs.as_deref().is_some_and(|l| l.limp_animation()) && m.hands.phase != WeaponPhase::Drawn,
        toddler: is_toddler,
        prefix,
        grip: m.grip,
        drawn: (m.hands.phase == WeaponPhase::Drawn).then_some(prefix),
        hands: m.hands,
        airborne: if m.falling { m.airborne } else { 0.0 },
        landing,
        turn_rate: m.turn_rate,
        pitch: player.pitch,
        // Not while an idle drives the view (the opening's wake-up): the arms rig plays
        // the idle and the body would stand where the view lies [design: owner report
        // 2026-10-16, "the players own body standing over themselves"].
        upright: own_body && !third_view && body.first.is_some() && idles.held.is_none(),
        aiming: control.aiming,
        speed: m.speed,
        sprint_share,
        attack: Some(attack),
        reload,
        jam,
        jam_now,
        attack_now,
        reload_now,
        reload_round_now,
        reload_rate: if anim.reload_rate > 0.0 { anim.reload_rate } else { 1.0 },
        attack_rate: if anim.attack_rate > 0.0 { anim.attack_rate } else { 1.0 },
        equip_rate: eq,
        spin_now,
        wind_now,
        throw_held: anim.throw_held,
        attack_held: anim.attack_held,
    };
    // The body stands on the drawn ground under the feet (`nvf_play::phys::drawn_sink`);
    // its eye counts from the feet as before: without the sink, and without the share of
    // the lift that easing the body onto changes of the drawn ground put there (else a
    // crack in a broken road's drawn floor moved the view at once and eased it back,
    // feedback 2026-11-12; `step_lift::StepLift::ground_at`).
    let sink = Vec3::Z * phys.drawn_sink_of(FormId::PLAYER_REF.0);
    let ground_lift = phys.drawn_ground_lift_of(FormId::PLAYER_REF.0);
    let eye_sink = sink - Vec3::Z * ground_lift;
    // A script's SetScale on the player sizes both rigs, so the view (the first-person
    // camera node) comes down with the body: Fallout 3's baby stage, CG01 stage 0,
    // `player.SetScale 0.4`, stage 100 `1` [observed: TTW's Fallout3.esm, fnvtool script
    // decompile; owner's TTW run 2026-11-02, the baby was drawn full size].
    if *told_scale != Some(script_scale) {
        if told_scale.is_some() || script_scale != 1.0 {
            info!("player body: drawn at scale {script_scale:.2} (SetScale), race height {:.2}", body.scale);
        }
        *told_scale = Some(script_scale);
    }
    // The arm comes up for the full Pip-Boy (its clip on the arm) and for the glance
    // (`glance::arm_clip`), not while the Pip-Boy warms up hidden.
    let pipboy = nvf_play::pipboy::glance::arm_clip(&pip, &glance).filter(|_| pip.warming.is_none());
    let want = nvf_play::pipboy::glance::Check::of(&glance);
    // Third-person body motion (`third_motion.rs`): updated every frame in either view, so it
    // fades in and out, and drawn on the body in third person only. It stands aside where
    // the body is not the player's own to move: an idle playing on it or holding the view, a
    // conversation's close-up, the Pip-Boy (on the arm, or checked on the body), a script's
    // sequence posing it, the character creator, and a script moving its upper body by
    // nodes ([`script_moves_body`]); and with Advanced Movement's Global Toggle off, as every row
    // under it. Furniture, lying down, death and a knockdown leave before this. The Detached
    // camera's lean into starts, stops and turns stands aside the same way but for the main
    // switch and the Global Toggle (`ThirdMotionInput::body_own`).
    // A code mod that poses the player's body (`pose-control`) leans it itself: the lean
    // into starts, stops and turns stands aside (`nvf_play::codemod_p4a::PlayerPosedByMod`).
    let mut settings = state.third_motion;
    settings.accel_lean &= !posed_by_mod.as_deref().is_some_and(|m| m.0);
    let scripted = (settings.on || settings.accel_lean) && script_moves_body(&body.third.animator, &parents, &script_nodes);
    let stood_down = settings.on && scripted;
    if stood_down != m.third_stood_down {
        m.third_stood_down = stood_down;
        if stood_down {
            info!("third-person motion: standing down, a script drives the body's own control nodes");
        }
    }
    let pipboy_up = pipboy.is_some() || check.0.kind != nvf_play::pipboy::glance::Check::None;
    let own = !talk.close_up() && idles.held.is_none() && !idles.third.covers() && !pipboy_up && sequences.third.is_empty() && control.portrait.is_none();
    let body_motion = m.third.update(
        &settings,
        &ThirdMotionInput {
            dt,
            active: settings.on && advanced && third_view && own && !stood_down,
            velocity: m.velocity,
            vertical_speed: vertical,
            airborne: m.falling,
            heading: player.heading,
            pitch: player.pitch,
            // Where the camera looks off the body's heading (the Detached camera, Toggle POV
            // circling): the head turns toward it (#7805).
            look_yaw: control.view_heading(player.heading) - player.heading,
            aiming: control.aiming,
            weapon_out: m.hands.phase == WeaponPhase::Drawn,
            moving: (d.auto_walk > 0.0 || intent.forward != 0.0 || intent.right != 0.0) && m.speed > THIRD_MOVING,
            interior: location.as_deref().is_some_and(|l| l.interior.is_some()),
            // The forward clip leads the blend (a diagonal mixes it with a sideways one) and
            // no jump plays; a strafe, its sideways clip leading, keeps the hips square.
            diagonal_allowed: !m.falling && frame.dirs.is_some_and(|[(along, ahead), (_, aside)]| along == Dir::Forward && ahead >= aside),
            // The Detached camera's 360-degree movement already turns the body to the way it
            // goes, the weapon away or out (not while it holds still for a special idle).
            turns_to_travel: free_turn.is_some_and(|t| t.mode == nvf_play::control::FreeMode::Travel),
            running: fast,
            body_own: third_view && own && !scripted,
            footstep: third_step,
        },
    );
    let body_motion = if third_view { body_motion } else { ThirdMotionPose::NONE };
    let (motion_gain, lean_gain) = (m.third.gain(), m.third.accel_gain());
    if motion_gain > 0.0 || lean_gain > 0.0 {
        m.third_log += dt;
        if m.third_log >= THIRD_LOG_SECONDS {
            m.third_log = 0.0;
            let r = m.third.readout();
            if motion_gain > 0.0 {
                debug!(
                    "third-person motion: lean {:.1} {:.1} deg, diagonal {:.1} deg, sway {:.1} deg, lag {:.1} units, camera {:.1} units, head {:.1} deg, head turn {:.1} deg",
                    r.lean_forward_deg, r.lean_side_deg, r.diagonal_deg, r.turn_sway_deg, r.lag_units, r.camera_units, r.head_deg, r.head_yaw_deg
                );
            }
            if lean_gain > 0.0 {
                debug!("detached camera lean: {:.1} deg ahead, {:.1} deg to the right", r.accel_forward_deg, r.accel_side_deg);
            }
        }
    } else {
        m.third_log = 0.0;
    }
    // Down the sights the upper body comes square to the view ([`turn_upper_body`]).
    let sights_up = f32::from(u8::from(control.aiming && m.hands.in_hand && !blocks(prefix)));
    if aim_dt > 0.0 {
        m.third_square += (sights_up - m.third_square) * (1.0 - (-aim_dt / SQUARE_SECONDS).exp());
        if (sights_up - m.third_square).abs() < crate::third_motion::GAIN_FLOOR {
            m.third_square = sights_up;
        }
    }
    // In third person the sprint's lean about the feet (`sprint_view.rs`).
    let lean = if third_view { crate::sprint_view::lean(sprint_share) } else { Quat::IDENTITY };
    // The body motion's lean and turns after the heading's turn and the sprint's lean, about
    // the feet, and its lag in the heading's frame.
    let heading_turn = Quat::from_rotation_z(-player.heading);
    let root = Transform { translation: Vec3::from_array(feet) - sink + heading_turn * body_motion.root_offset, rotation: heading_turn * lean * body_motion.root_rotation, scale: Vec3::splat(body.scale * script_scale) };
    let third = Posed { root, look_pitch: player.pitch, special: &idles.third, sequences: &sequences.third, sequence_dt: dt, pipboy_dt: 0.0, pipboy: None, glance: false, pipboy_seek: None, check: Some((want, &mut check.0)), sway: SwayPose::NONE, sights: None, motion: (!body_motion.is_none()).then_some((body_motion, m.third_square)) };
    let third_eye = pose_rig(&mut body.third, &frame, &events, third, &mut ctx, (&mut transforms, &parents, &script_edited)).map(|(e, _)| e + eye_sink);
    // The body's aim at each V.A.T.S. shot, in the pose that shows it (#9478).
    let vats_shots = vats.as_deref().map_or(0, nvf_play::vats_mode::VatsMode::shots_fired);
    if third_view && vats_shots > m.vats_shots {
        vats_aim::log(vats_shots, frame.pitch, player.eye(), vats.as_deref().and_then(nvf_play::vats_mode::VatsMode::focus), stance, &body.third.animator.layers);
    }
    m.vats_shots = vats_shots;
    // The third-person body's melee attack clip carries the player by its root's travel
    // (actors.md §8.13), turned by the heading and scaled with the body.
    if let Some(d) = body.third.carry.filter(|_| dt > 0.0) {
        let (s, c) = player.heading.sin_cos();
        let k = body.scale * script_scale;
        lunge.owed[0] += (d.x * c + d.y * s) * k;
        lunge.owed[1] += (-d.x * s + d.y * c) * k;
        if !was_carrying {
            info!("player: the body's attack clip carries the player");
        }
        lunge.carrying = true;
    }
    let (held, pitch, mut at) = idles.held.map_or((player.heading, player.pitch, [feet[0], feet[1], feet[2] - ground_lift]), |h| (h.heading, player.pitch - h.pitch, h.feet));
    if let Some(h) = idles.held {
        // The character stays where the scene plays (and collides with nothing there).
        seat.hold = Some(h.feet);
    }
    // A heavier weapon in the hand sways slower and further, with its switch on.
    let gun_weight = combat.as_deref().filter(|_| m.hands.in_hand).and_then(|c| c.forms.weapons.get(&c.player_weapon()?)).map_or(0.0, |w| w.weight);
    let weight = gun_weight;
    // A shot of a gun or launcher this frame: its recoil on the gun's springs, stronger for
    // a heavier gun (`view_sway.rs`); thrown and melee weapons have none.
    let soft_recoil = inertia.as_deref().is_none_or(|i| i.soft_recoil());
    let kick = if attack_now && matches!(prefix, "1hp" | "2hr" | "2ha" | "2hh" | "2hl") { 0.7 + 0.6 * nvf_play::ease::smoothstep(2.0, 20.0, gun_weight) } else { 0.0 };
    // The blows taken since last frame, as one punch (already in the view's frame).
    let punch = blows.as_deref_mut().map_or(Vec3::ZERO, |b| std::mem::take(&mut b.punch));
    let punch = if advanced && state.head_bob { punch } else { Vec3::ZERO };
    let hard_landings = inertia.as_deref().is_some_and(|i| i.landing_weight());
    // The arms' field of view: the console's `fov` can ask for another first-person field
    // of view; otherwise the settings page's (`--viewmodel-fov`). The sway, tuned at the
    // original's 55°, is scaled against the arms' size for it, so it looks the same size at
    // any viewmodel field of view (`view_sway::rescale`).
    let viewmodel_fov = {
        let (asked_fov, args, ..) = &first_fov;
        asked_fov.as_ref().and_then(|f| f.0).or_else(|| args.as_ref().map(|a| a.viewmodel_fov)).unwrap_or(FIRST_PERSON_FOV)
    };
    let sway_share = arms_magnification(1.0, FIRST_PERSON_FOV) / arms_magnification(1.0, viewmodel_fov).max(1e-3);
    // The arms sway in first person by themselves: not under the full Pip-Boy or an idle; under the
    // live one (the glance) a little, with no weapon's doings (it is hidden).
    let live = pip.live && pipboy.is_some();
    // The Pip-Boy clip's own clock: it runs on while the picture stands still
    // (`--menu-pause`), the game's `dt` being 0 then.
    let pipboy_dt = if pipboy.is_some() && !paused.as_deref().is_some_and(|p| p.0) {
        dt.max(play_clock.as_deref().and_then(nvf_play::pause::PlayClock::frame_secs).unwrap_or(0.0))
    } else {
        0.0
    };
    let rig_dt = rig_dt(dt, pipboy_dt, pipboy.is_some() && !live);
    // The stride the bobs follow: the arms rig's movement phase, or with none moving it (a
    // two-handed weapon's rig, #7866) the ground covered.
    let stride_phase = body.first.as_ref().map(|f| m.stride.update(f.animator.phase, m.speed, fast, rig_dt));
    let sway = body.first.as_ref().map_or(SwayPose::NONE, |f| {
        m.sway.update(SwayInput {
            // Down the sights while VATS mode marks, the sway and breathing at their usual pace.
            dt: if control.aiming { rig_dt.max(aim_dt) } else { rig_dt },
            heading: player.heading,
            pitch: player.pitch,
            velocity: m.velocity,
            vertical,
            phase: stride_phase.unwrap_or(f.animator.phase),
            sights: control.aiming && !live,
            sneaking: stance == Stance::Sneak,
            airborne: m.falling,
            heft: crate::view_sway::heft(if live { 0.0 } else { weight }),
            breathing: true,
            hard_landings,
            // How far the gun is up to aim or block: the true iron sights' own share
            // while they ran last frame, else the aim or block clip asked for.
            raised: if live { 0.0 } else if m.sights_ran { m.sights_eased } else { f32::from(u8::from(control.aiming && m.hands.in_hand)) },
            // How far the weapon is drawn: with movement inertia the draw's and the holster's
            // own progress, so their trail moves with the clip; a step at the draw's end
            // dipped the gun 1.4 units after the clip had settled (ninth playtest's trace).
            drawn: if live { 0.0 } else { match (equip_at, m.hands.phase) {
                (Some(at), WeaponPhase::Drawing) => at,
                (Some(at), WeaponPhase::Holstering) => 1.0 - at,
                _ => f32::from(u8::from(m.hands.in_hand && m.hands.phase == WeaponPhase::Drawn)),
            } },
            kick: if live { 0.0 } else { kick },
            punch: if live { Vec3::ZERO } else { punch },
            exertion: if advanced && state.head_bob { m.head.exertion() } else { 0.0 },
            reloading: if live { 0.0 } else { f32::from(u8::from(f.animator.layers.iter().any(|l| l.tag == TAG_RELOAD && !l.finished() && !l.is_leaving()))) },
            on: sway_runs(state.weapon_sway, third_view, idles.held.is_some() || idles.first.covers(), pipboy.is_some(), live),
            sprint: sprint_share,
            // The player's held breath down a gun's sights (#6527, the Hold Breath tweak).
            steady: if live { 1.0 } else { nvf_play::tweaks::sights_steady() },
        })
    });
    let sway = crate::view_sway::rescale(sway, sway_share * if live { GLANCE_SWAY } else { 1.0 });
    let mut moved = [sway != SwayPose::NONE, false];
    // The head bob in first person moves the whole arms rig, camera node, arms and
    // weapon together (`head_bob.rs`).
    if let Some(f) = body.first.as_ref() {
        let o = m.head.first_person(crate::head_bob::BobInput {
            dt: rig_dt,
            speed: m.speed,
            phase: stride_phase.unwrap_or(f.animator.phase),
            heading: player.heading,
            sights: control.aiming,
            sneaking: stance == Stance::Sneak,
            airborne: m.falling,
            velocity: m.velocity,
            vertical,
            out_of_breath: advanced && state.head_bob,
            hard_landings,
            // The take-off and landing dip is Movement Inertia's, the rest Camera Motion's.
            landing: hard_landings && !third_view && idles.held.is_none() && !idles.first.covers() && pipboy.is_none(),
            breathing: advanced && state.head_bob && !third_view && idles.held.is_none() && !idles.first.covers() && pipboy.is_none(),
            // The view's nudge back from a shot is Advanced Recoil's.
            kick: if soft_recoil { kick } else { 0.0 },
            punch,
            on: advanced && state.head_bob && !third_view && idles.held.is_none() && !idles.first.covers() && pipboy.is_none(),
            // Sprint's bob and its out of breath, Camera Motion's (`sprint_view.rs`).
            sprint: sprint_share,
            winded: if advanced && state.head_bob { winded } else { 0.0 },
        });
        at = [at[0] + o.x, at[1] + o.y, at[2] + o.z];
        moved[1] = o != Vec3::ZERO;
    }
    // A code mod's dip of the first-person view (a slide's, `motion-out.view`): the whole
    // arms rig lower, as the head bob moves it, and rolled below with the sprint's roll.
    let mod_view = root_by_mod.as_deref().and_then(|r| r.player_view).filter(|_| !third_view && idles.held.is_none() && !idles.first.covers() && pipboy.is_none());
    if let Some([drop, _]) = mod_view {
        at[2] -= drop;
    }
    if mod_view.is_some() != m.mod_view_told {
        m.mod_view_told = mod_view.is_some();
        info!("player view: {}", if m.mod_view_told { "a code mod dips the first-person view" } else { "the code mod's dip is over" });
    }
    // Under the full Pip-Boy the sway and the bob fade out on its clock: say once when
    // they are out, and how far into the raise (#6141; smoke `pipboy-raise-rig-out`).
    m.pipboy_rig = if pipboy.is_some() && !live {
        let (secs, told) = m.pipboy_rig.unwrap_or((0.0, false));
        let secs = secs + rig_dt;
        let out = !moved[0] && !moved[1];
        if out && !told {
            info!("pipboy: the arms' sway and bob are out {secs:.2} s after it came up");
        }
        Some((secs, told || out))
    } else {
        None
    };
    for (at, moved) in m.moved_at.iter_mut().zip(moved) {
        if moved {
            *at = Some(time.elapsed_secs());
        }
    }
    // Lowered against a wall or a friend ahead (`weapon_lower.rs`): a drawn weapon, not
    // fists; aiming, the trigger, an attack or a reload bring it up.
    let lowered = m.lower.update(LowerInput {
        dt,
        // The switch is for the automatic lowering; by hand works either way.
        wall: ahead.wall.filter(|_| state.weapon_lower),
        friendly: ahead.friendly && state.weapon_lower,
        by_hand: control.lowered,
        up_for: if reload_now {
            reload_len
        } else if control.aiming || control.trigger || attack_now {
            crate::weapon_lower::HOLD_UP_SECONDS
        } else {
            0.0
        },
        on: body.first.is_some() && !third_view && idles.held.is_none() && !idles.first.covers() && pipboy.is_none() && m.hands.phase == WeaponPhase::Drawn && prefix != UNARMED,
    });
    if m.lower.down != m.lower_told {
        m.lower_told = m.lower.down;
        info!("weapon lowering: {}", if m.lower.down { if control.lowered { "lowered by hand" } else if ahead.friendly { "lowered for a friendly actor ahead" } else { "lowered against a surface ahead" } } else { "raised" });
    }
    let sway = crate::weapon_lower::then(sway, crate::weapon_lower::pose(lowered, crate::weapon_lower::weight(prefix), crate::weapon_lower::turns_in(prefix)));
    // Sprinting lowers the gun further (`sprint_view.rs`), faded where the arms are not the
    // player's.
    let sprint_pose = m.sprint.pose_share(sprint_share, idles.held.is_none() && !idles.first.covers() && pipboy.is_none(), dt);
    let sprint_weight = if prefix == UNARMED { crate::sprint_view::FISTS } else { crate::weapon_lower::weight(prefix) };
    let sway = crate::weapon_lower::then(sway, crate::sprint_view::pose(sprint_pose, sprint_weight, crate::weapon_lower::turns_in(prefix)));
    // True iron sights: brought up at their own pace while the view zooms in, for the
    // guns whose model has a sighting node, while the player looks through the arms rig
    // by themself.
    // A 3D scope brings the gun's eyepiece to the eye the same way (`scope_lens`), on its
    // own switch, for scoped guns whose model the table knows.
    let mount = body.first.as_ref().and_then(|f| f.scope_eye);
    let has_lens = mount.is_some_and(|e| !e.custom_only);
    if let Some(l) = lens3d.as_deref_mut() {
        if l.lens != has_lens {
            l.lens = has_lens;
        }
    }
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let mod_lens = render_fx.as_deref().is_some_and(|b| b.suppress_vanilla_scope());
    let native_lens = lens3d.as_deref().is_some_and(|l| l.on) && has_lens;
    let scoped = (mod_lens || native_lens) && combat.as_deref().is_some_and(|c| c.player_weapon_scoped(game));
    if let Some(f) = body.first.as_mut() {
        f.refresh_sighting_entity_gated(&sighting_nodes, !sighting_changed.is_empty());
    }
    let has_node = body.first.as_ref().is_some_and(Rig::has_sighting);
    // A scoped model can also carry a separate iron sight. Use the
    // measured glass for optics and the live node for other sights.
    let alignment = crate::iron_sights::alignment(
        state.true_iron_sights, has_node, mount.is_some(), native_lens && scoped, mod_lens && scoped,
    );
    let lens_aim = alignment == crate::iron_sights::Alignment::Lens;
    if let Some(f) = body.first.as_mut() {
        f.use_lens = lens_aim;
    }
    let sights_can = can_use_true_sights(
        third_view,
        idles.held.is_some(),
        idles.first.covers(),
        pipboy.is_some(),
        combat.as_deref(),
        game,
        mod_lens && scoped,
        lens_aim,
        state.true_iron_sights,
        body.first.as_ref(),
    );
    // With movement inertia the gun's way up to the eye takes the aim clips' cross-over time
    // (`Frame::aim_fade`).
    let aimed = zoom.as_deref().is_some_and(|z| z.aimed);
    // `sights_share`: the way's progress (0 down, 1 on the eye); `sights_eased`: how far the
    // gun is moved. With movement inertia along the settling curve over the aim's times
    // (the aim clips' cross-over and the zoom run on the same), else straight and eased.
    (m.sights_share, m.sights_eased) = match (sights_can, smooth_with) {
        (false, _) => {
            m.sights.reset();
            (0.0, 0.0)
        }
        (true, None) => {
            // Weapon Handling's pace, else the sights' own; the settling curve kept where
            // the gun is, so Animation Smoothing switched on part-way goes on from there.
            let s = match inertia.as_deref().filter(|i| i.handles()) {
                Some(i) => crate::iron_sights::step_over(m.sights_share, aimed, aim_dt, i.aim_seconds(true), i.aim_seconds(false)),
                None => crate::iron_sights::step(m.sights_share, aimed, aim_dt),
            };
            let eased = crate::iron_sights::ease(s);
            m.sights.place(eased, aimed);
            (s, eased)
        }
        (true, Some(i)) => {
            let v = m.sights.step(aimed, aim_dt, i.aim_seconds(true), i.aim_seconds(false));
            (if m.sights.is_up() { 1.0 } else if m.sights.is_down() { 0.0 } else { v.clamp(1e-4, 1.0 - 1e-4) }, v)
        }
    };
    m.sights_ran = sights_can;
    // Marking in VATS mode with the aim taken: how long the sights take to come up, in real
    // and in game seconds (the aim clips crossed over, the zoom full, the true iron sights
    // on the eye) [smoke: vats-mode-aim-realtime, #6873].
    if vats.as_deref().is_some_and(|v| v.aim_on_real_time()) && control.aiming && m.hands.in_hand {
        let rig = if third_view { Some(&body.third.animator) } else { body.first.as_ref().map(|f| &f.animator) };
        let up = rig.is_some_and(aim_layers_settled) && zoom.as_deref().is_none_or(|z| !z.aimed || z.blend >= 1.0) && (!sights_can || m.sights_share >= 1.0);
        let t = m.marking_aim.get_or_insert((0.0, 0.0, false));
        if !t.2 {
            (t.0, t.1) = (t.0 + aim_dt, t.1 + dt);
            if up {
                t.2 = true;
                info!("vats mode: sights up while marking in {:.2} s real time ({:.3} s game time, {})", t.0, t.1, if third_view { "third person" } else { "first person" });
            }
        }
    } else {
        m.marking_aim = None;
    }
    let sights_in = (m.sights_share > 0.0).then_some(m.sights_eased);
    // The view's direction in the arms rig's own frame (turned by the heading only); a 3D
    // scope's sway turns the gun off it (`scope_view.rs`).
    let gun_dir = match lens_sway.as_deref().filter(|_| lens_aim) {
        Some(s) => s.look_dir(player.heading, player.pitch),
        None => nvf_play::space::look_dir(player.heading, player.pitch),
    };
    let sights = sights_in.map(|s| (s, Quat::from_rotation_z(held) * Vec3::from_array(gun_dir)));
    // The crosshair goes while the gun is on its way to the eye.
    let lined = sights.is_some();
    if let Some(t) = true_sights.as_deref_mut() {
        t.0 = lined;
    }
    if (m.sights_share >= 1.0) != m.sights_told {
        m.sights_told = !m.sights_told;
        info!("true iron sights: {}", if m.sights_told { "the sights are on the eye" } else { "off the eye" });
    }
    let pipboy_seek = game.filter(|_| pip.phase == nvf_play::pipboy::Phase::Up && !pip.manual_pose())
        .and_then(fnv_game::Game::pipboy_sequence_seek);
    let full = pip.on_arm() && !pip.live;
    let first = Posed { root: Transform { translation: Vec3::from_array(at), rotation: Quat::from_rotation_z(-held), ..root }, look_pitch: pitch, special: &idles.first, sequences: &sequences.first, sequence_dt: dt.max(sequences.first_menu_dt), pipboy_dt, pipboy, glance: !full, pipboy_seek, check: None, sway, sights, motion: None };
    // With movement inertia the arms' looping clips have their seams smoothed (the idle's
    // hand turned back in one frame at each loop; `nvf_assets::anim_blend` `Seams`).
    if let Some(f) = body.first.as_mut() {
        f.animator.smooth_seams(smooth.then_some(SEAM_SECONDS));
    }
    let first = body.first.as_mut().and_then(|f| pose_rig(f, &frame, &events, first, &mut ctx, (&mut transforms, &parents, &script_edited)));
    if let Some(clip) = body.first.as_ref().and_then(|f| f.clips.get(&ClipKey::PipBoy(body.female))).and_then(|c| c.as_ref()) {
        let next_timing = pipboy_clip_timing(&clip.clip);
        if pip.timing != next_timing {
            info!("pipboy: clip timing raise {:.3} s, lower {:.3} s ({})", next_timing.raise_seconds, next_timing.lower_seconds, clip.path);
            pip.timing = next_timing;
        }
    }
    if let Some(l) = body.first.as_ref().map(|f| f.sights_line) {
        m.sights_peak = [m.sights_peak[0].max(l.gun_off_hold), m.sights_peak[1].max(l.arms_off_hold), m.sights_peak[2].max(l.sight_off_line)];
    }
    let first_eye = first.map(|(e, _)| e);
    // The steps of the phase the rig's movement clips just advanced, for the exit summary.
    if let Some(phase) = body.first.as_ref().map(|f| f.animator.phase) {
        m.steps.update(dt, phase, m.speed, fast, !third_view && !m.falling && stance == Stance::Stand && m.speed > 20.0);
    }
    // The arms and the weapon are drawn as through the first-person view, narrower than
    // the world's, and narrower still while the Pip-Boy shows.
    let mut lens_k = 1.0;
    if let (Some(f), Some(eye)) = (body.first.as_ref(), first_eye) {
        // Sized for the view the arms are drawn in: a wide split-screen half's
        // (`crate::split::view::HalfAspect::arms_vfov`).
        let arms_vfov = |v: f32| first_fov.3.as_deref().map_or(v, |h| h.arms_vfov(v));
        let camera_vfov = cams.single().ok().and_then(|p| match p {
            Projection::Perspective(p) => Some(p.fov),
            _ => None,
        });
        let vfov = camera_vfov.map(arms_vfov);
        // Down the true iron sights the gun zooms with the view (`iron_sights.rs`, the
        // zoom): drawn as at the unzoomed view, the share of the way the sights are up.
        let sights_zoom = sights_in.filter(|_| !lens_aim).zip(zoom.as_deref().and_then(|z| z.base())).map(|(s, base)| (s, arms_vfov(base)));
        // The arms' field of view (`viewmodel_fov`). The full Pip-Boy narrows the view onto
        // the screen; the glance widens it, the arm drawn smaller and lower with the world
        // seen past it.
        let pip_size = &first_fov.2;
        let glance_size = first_fov.4.as_deref().map_or(1.0, |s| s.first_person);
        let first_fov = viewmodel_fov;
        let mut shift = Vec2::ZERO;
        let mut turn = Quat::IDENTITY;
        let mut ahead = 0.0;
        let mut depth_scale = 1.0;
        let k = match (pipboy, vfov) {
            (Some(t), Some(v)) => {
                let normal = arms_magnification(v, first_fov);
                let (to, ease) = if full { (pip_size.as_deref().map_or(PIPBOY_FOV, |s| s.device_fov(PIPBOY_FOV)), pipboy_ease(t)) } else { (GLANCE_FOV, glance_ease(t)) };
                // The live Pip-Boy sits small in the lower left corner (`GLANCE_SCALE`,
                // `GLANCE_SHIFT`), the full one as before.
                // Its size and its place for the field of view (#6621): the shift is across the view the
                // camera draws, so it is the camera's own angle, not the arms' (`arms_vfov`).
                let (scale, at) = if full { (1.0, Vec2::ZERO) } else { glance_frame(glance_size, camera_vfov.unwrap_or(v)) };
                shift = at * ease;
                if !full {
                    let moved;
                    (turn, moved, depth_scale) = glance_turn(*glance_face, scale, shift, ease);
                    // What of the turn the pose lacks, for the screen's measure (`GlanceFace::lag`, #5935).
                    glance_face.bypass_change_detection().lag = 1.0 - ease;
                    shift = Vec2::new(moved.x, moved.z);
                    ahead = moved.y;
                }
                normal + (arms_magnification(v, to) * scale - normal) * ease
            }
            (None, Some(v)) => {
                let k = arms_magnification(v, first_fov);
                sights_zoom.map_or(k, |(s, base)| k + (arms_magnification(base, first_fov) - k) * s)
            }
            _ => 1.0,
        };
        let forward = Vec3::from_array(nvf_play::space::look_dir(player.heading, player.pitch));
        // The lens parent is the camera frame. Apply the mod's local transform
        // after the sights solver and before propagation. Never move the eye,
        // the third-person rig, or the wrist UI along with the viewmodel.
        if !third_view && pipboy.is_none() && idles.held.is_none() && !idles.first.covers() {
            if let Some((offset, rotation)) = render_fx.as_deref().and_then(|fx| fx.step_viewmodel(aim_dt)) {
                shift += Vec2::new(offset.x, offset.z);
                ahead += offset.y;
                turn = rotation * turn;
            }
        }
        place_lens(f, eye, forward, Vec3::new(k, depth_scale, k), shift, ahead, turn, &mut transforms);
        lens_k = k;
    }
    let idle_view = first.and_then(|(_, v)| v).map(|mut v| {
        v.rotation = Quat::from_rotation_z(held - player.heading) * v.rotation;
        v
    });
    apply_idle_view(&mut player, &mut m.idle_view, idle_view);
    // Sprint's side sway (`sprint_view.rs`, Camera Motion): a small roll of the first-person
    // view about its own line, so the crosshair's point and the aim stay.
    let stride = stride_phase.unwrap_or(0.0);
    // None started in a conversation's close-up, whose view is upright ([`TalkZoom::view`]).
    let roll_on = advanced && state.head_bob && !third_view && idles.held.is_none() && !idles.first.covers() && pipboy.is_none() && !talk.aim;
    let roll = m.sprint.roll(stride, sprint_share, roll_on, dt) + mod_view.map_or(0.0, |[_, r]| r);
    if roll != 0.0 && player.body_view.is_none() && !third_view {
        player.body_view = Some(crate::sprint_view::rolled_view(player.heading, player.pitch, roll));
    }
    // A script's nodes above the camera node turn the first-person view with them (a
    // lean's roll, `script_offset`); an idle's view has them already.
    let script_turn = body.first.as_ref().and_then(|f| f.script_turn).filter(|_| !third_view && first.and_then(|(_, v)| v).is_none());
    if let Some(turn) = script_turn {
        let view = player.body_view.unwrap_or_else(|| crate::sprint_view::rolled_view(player.heading, player.pitch, 0.0));
        player.body_view = Some(turn * view);
    }
    state.script_view = script_turn.is_some();
    // A conversation's close-up takes the view from the sprint's roll and a script's lean
    // as it comes in, and gives it back as it goes ([`TalkZoom::view`]); an idle that
    // drives the view keeps it (the opening's wake-up).
    if first.and_then(|(_, v)| v).is_none() {
        player.body_view = talk.view(player.body_view, player.heading, player.pitch);
    }
    m.events = events;

    // The eye: the first-person camera node; without that rig, the head's eye, swung
    // forward about the neck by the pitch while no weapon bends the body.
    let eye = first_eye.or_else(|| {
        let mut e = third_eye?;
        if let (false, Some(h)) = (m.hands.in_hand, body.third.head) {
            let head = Affine3A::from_scale_rotation_translation(root.scale, root.rotation, root.translation) * body.third.animator.model_space(h);
            let right = Vec3::new(player.heading.cos(), -player.heading.sin(), 0.0);
            let neck = Vec3::from(head.translation) + eye_sink;
            e = neck + Quat::from_axis_angle(right, NECK_PITCH * player.pitch) * (e - neck);
        }
        Some(e)
    });
    player.body_eye = eye.map(|e| e.to_array());
    // Test aid: one line a frame of the first-person motion (`MotionTrace`).
    if trace.wanted() {
        let left = body.first.as_ref().and_then(|f| {
            let bone = |n: &str| f.animator.skel.by_name.get(n).copied();
            Some(Vec3::from(f.animator.model_space(bone("Bip01 L Hand")?).translation) - Vec3::from(f.animator.model_space(bone("Camera1st")?).translation))
        });
        let hand = body.first.as_ref().and_then(|f| {
            let bone = |n: &str| f.animator.skel.by_name.get(n).copied();
            let (h, c) = (f.animator.model_space(bone("Bip01 R Hand")?), f.animator.model_space(bone("Camera1st")?));
            let rot = |a: Affine3A| a.to_scale_rotation_translation().1;
            let turn = rot(c).inverse() * rot(h);
            Some((Vec3::from(h.translation) - Vec3::from(c.translation), turn.to_scaled_axis()))
        });
        // Each hand in the weapon's frame (the `Weapon` node, model space): where it holds
        // the gun, to see a hand leave its grip; the right hand with its turn there.
        let grips = body.first.as_ref().filter(|_| m.hands.in_hand).and_then(|f| {
            let gun = f.weapon_node_at(Transform::IDENTITY, &[])?.inverse();
            let bone = |n: &str| f.animator.skel.by_name.get(n).map(|&b| gun * f.animator.model_space(b));
            let (r, l) = (bone("Bip01 R Hand")?, bone("Bip01 L Hand")?);
            Some((Vec3::from(r.translation), r.to_scale_rotation_translation().1.to_scaled_axis().length().to_degrees(), Vec3::from(l.translation)))
        });
        // The right elbow against the camera node: where the arms are in the view (#4960).
        let elbow = body.first.as_ref().and_then(|f| {
            let bone = |n: &str| f.animator.skel.by_name.get(n).copied();
            Some(Vec3::from(f.animator.model_space(bone("Bip01 R Forearm")?).translation) - Vec3::from(f.animator.model_space(bone("Camera1st")?).translation))
        });
        let sights_line = body.first.as_ref().map(|f| f.sights_line).unwrap_or_default();
        trace.write(time.elapsed_secs_f64(), dt, &player, eye, hand, sway, (m.sights_share, control.aiming, m.falling, stance == Stance::Sneak, m.speed, m.hands.phase == WeaponPhase::Drawn), m.airborne, left, lens_k, grips, sights_line, elbow);
        trace.write_layers(time.elapsed_secs_f64(), &m.hands, body.first.as_ref().map(|f| &f.animator));
    }
    state.head_eye = third_eye.filter(|_| third_view).map(|e| e.to_array());
    // The third-person pivot: the head's height above the feet without the stride's
    // rise and fall (`head_bob.rs`), with the third-person body motion's camera offset
    // (`ThirdMotionPose::pivot_z`), which the camera's collision rays then start from.
    view.pivot = third_eye.or(eye).map(|e| {
        // From the feet without the drawn ground's share of the lift, as the eye.
        let base = feet[2] - ground_lift;
        let up = e.z - base;
        let up = if third_view { m.head.pivot_height(up, dt) } else { up };
        [feet[0], feet[1], base + up + 5.0 + body_motion.pivot_z]
    });
    if !third_view {
        m.head.pivot_reset();
    }

    // The body in first person stands where its eyes are under the camera (and a little
    // behind), feet on the ground: the view is the arms rig's, the body is moved to it.
    if let (true, Some(cam), Some(head)) = (frame.upright, first_eye, third_eye) {
        // Further back still where a wide view would show the open neck (#5328).
        let vfov = cams.single().ok().and_then(|p| match p {
            Projection::Perspective(p) => Some(p.fov),
            _ => None,
        });
        let (curve, clear) = (own_body_back(player.pitch), vfov.map_or(0.0, |v| own_neck_clear(player.pitch, v)));
        // Smoke tests read it (`first-person-body-neck-female`).
        if (clear > curve) != m.neck_clear_told {
            m.neck_clear_told = clear > curve;
            info!("player body: first person, {} units behind the camera{}", clear.max(curve).round(), if clear > curve { " for the wide view's open neck" } else { "" });
        }
        m.crouched_jump.0 = match (stance == Stance::Sneak, m.airborne > 0.0) {
            (true, true) => CROUCHED_JUMP_AFTER,
            (true, false) => (m.crouched_jump.0 - dt).max(0.0),
            (false, _) => 0.0,
        };
        if m.crouched_jump.0 > 0.0 {
            m.crouched_jump.1 = Some(m.crouched_jump.1.map_or(head.z - cam.z, |most| most.max(head.z - cam.z)));
        }
        if let Ok(mut t) = transforms.get_mut(body.third.root) {
            t.translation += upright_body_offset(root, cam, head, player.pitch, vfov);
        }
    }

    // The weapon nodes' parents, and the weapon parts the clips show or hide (a part
    // no playing clip speaks for stays as it was).
    for rig in std::iter::once(&mut body.third).chain(body.first.as_mut()) {
        for p in &mut rig.weapon_parts {
            for (tag, on) in &mut p.tags {
                if let Some(v) = rig.animator.visible(tag) {
                    *on = v;
                }
            }
            let shown = !p.never && p.tags.iter().all(|(_, on)| *on);
            if p.shown != Some(shown) {
                if let Ok(mut v) = visibility.get_mut(p.entity) {
                    *v = if shown { Visibility::Inherited } else { Visibility::Hidden };
                    p.shown = Some(shown);
                }
            }
        }
        if rig.attached != rig.weapon_parent {
            if let (Some(w), Some(p)) = (rig.weapon_node, rig.weapon_parent) {
                commands.entity(rig.animator.nodes[w]).insert(ChildOf(rig.animator.nodes[p]));
                // Smoke tests read it (`varmint-after-fists`): the weapon drawn hangs from
                // its own draw clip's bone.
                info!(
                    "player {:?} rig weapon {}: now on {:?}",
                    rig.view,
                    m.weapon.filter(|_| rig.weapon_model.is_some()).map_or("none".to_string(), |w| w.to_string()),
                    rig.animator.skel.names[p]
                );
                rig.attached = Some(p);
            }
        }
    }
    // Which rig is seen; without a first-person rig the third-person head is hidden
    // from inside. With the body in first person, the arms rig's arms and weapon stand
    // in for the body's own while they are up (weapon out, drawing or putting away, or
    // the Pip-Boy raised: `Seen::upright`).
    let has_first = body.first.is_some();
    // The muzzle of the weapon in hand, for combat (shots are drawn from it;
    // `WeaponAnim::muzzle`): in the first-person rig while that view is on (its weapon
    // is the one seen in hand, with or without the body below it), else the body's.
    let seen = match body.first.as_ref() {
        Some(f) if !third_view => f,
        _ => &body.third,
    };
    anim.muzzle = if m.hands.in_hand { seen.muzzle_at(root).map(|p| p.to_array()) } else { None };
    state.weapon_aim = if m.hands.in_hand { seen.weapon_aim_at(root) } else { None };
    state.muzzle_entity = seen.muzzle_entity.filter(|_| m.hands.in_hand);
    state.casing_entity = seen.casing_entity.filter(|_| m.hands.in_hand);
    anim.casing = if m.hands.in_hand { seen.casing_at(root).map(|(p, d)| (p.to_array(), d.to_array())) } else { None };
    if seen.ejected && m.hands.in_hand {
        anim.ejects = anim.ejects.wrapping_add(1);
    }
    let seen = if frame.upright {
        Seen::upright(m.hands.in_hand, m.hands.phase != WeaponPhase::Holstered, pipboy.is_some())
    } else {
        // The glance checked: the weapon in the hand is not seen (`pipboy_check.rs`).
        Seen { body: third_view || !has_first, head: third_view || has_first, arms: true, weapon: !(m.hands.in_hand && check.0.hides_weapon()) }
    };
    // Through a scope the arms rig is not drawn (docs/spec-notes/weapon-scopes.md §2),
    // unless the scope is shown in its lens (3D scopes) or the active scope NIF has zero
    // drawable shapes (no 2D mask drawn, e.g. scripted 3D PiP scopes) [design].
    let scoped = should_suppress_first_person(scope.as_deref(), scope_overlay.as_deref())
        && !mod_lens;
    // The console's Show1stPerson shows it in third person too, at the eye.
    let s1st = s1st.is_some_and(|s| s.0);
    // Nor while the classic VATS style chooses targets: the view is on the target alone
    // [observed: the owner's screenshots of the original's VATS, 2026-11-10, no arms or
    // weapon in the picture].
    let targeting = vats.is_some_and(|v| v.classic_target().is_some());
    // Nor the body drawn in first person in a conversation's close-up ([`TalkZoom::hides`]).
    let own_hidden = talk.hides(frame.upright);
    note_own_hidden(&mut state.own_hidden, own_hidden);
    let seen = Seen { body: seen.body && !state.out_of_view && !own_hidden, ..seen };
    show_rigs(body, &mut commands, &mut visibility, seen, (!third_view || s1st) && !scoped && !targeting, hidden);

    m.log_elapsed += dt;
    if m.log_elapsed >= 1.0 {
        m.log_elapsed = 0.0;
        let layers = |r: &Rig| {
            let playing = r.animator.layers.iter().filter(|l| l.ease > 0.01).map(|l| format!("{}:{}×{:.2}", l.tag, l.clip.name, l.weight)).collect::<Vec<_>>().join(" ");
            // The weapon parts the clips hold away from their place in the model.
            let parts: Vec<String> = r.animator.extra_moved().filter(|p| p.1 > 0.01 || p.2 > 0.1).map(|(n, d, turn)| format!("{n} {d:.1} units {turn:.0}°")).collect();
            if parts.is_empty() {
                playing
            } else {
                format!("{playing}; weapon parts {}", parts.join(", "))
            }
        };
        debug!(
            "player body: {stance:?} speed {:.0} weapon {:?} {} in hand {} airborne {:.2}s view {} eye z {:.1} (feet {:.1}); third [{}]; first [{}]",
            m.speed,
            m.hands.phase,
            m.prefix,
            m.hands.in_hand,
            m.airborne,
            if third_view { "third" } else { "first" },
            player.body_eye.map_or(f32::NAN, |e| e[2]),
            feet[2],
            layers(&body.third),
            body.first.as_ref().map_or(String::new(), layers),
        );
    }
}

fn should_suppress_first_person(
    scope: Option<&nvf_play::aim_zoom::Scope>,
    scope_overlay: Option<&crate::scope_view::ScopeCompositeTargets>,
) -> bool {
    scope.is_some_and(|s| s.on && !s.lens_3d) && !scope_overlay.is_some_and(|c| c.empty_model)
}

/// Whether true iron sights (or a 3D scope eyepiece) may align the first-person weapon
/// onto the eye: honors live `SetSightFOV` overrides via `Combat::sight_fov_with` and
/// live renamed/attached `##SightingNode` entities via `Rig::has_sighting` [design].
#[allow(clippy::too_many_arguments)]
fn can_use_true_sights(
    third_view: bool,
    held_idle: bool,
    first_idle_covers: bool,
    pipboy_up: bool,
    combat: Option<&nvf_play::combat::Combat>,
    game: Option<&fnv_game::Game<'_>>,
    mod_scope: bool,
    lens_aim: bool,
    true_iron_sights: bool,
    first_rig: Option<&Rig>,
) -> bool {
    !third_view
        && !held_idle
        && !first_idle_covers
        && !pipboy_up
        && (mod_scope || combat.is_some_and(|c| c.sight_fov_with(game).is_some()))
        && (lens_aim || ((true_iron_sights || mod_scope) && first_rig.is_some_and(Rig::has_sighting)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #8917: a script's idle on the first-person rig started while sneaking (B42
    /// Interact, Inject and Loot) keeps the crouched eye and the sneaking from its start
    /// to its end. Before, once the idle had faded in the rig's sneaking clips were no
    /// longer played and the eye rose 40 units to the standing height, and came back down
    /// as the idle faded out.
    #[test]
    fn a_script_idle_started_while_sneaking_keeps_the_crouched_eye_and_the_sneaking() {
        use crate::idles::PlayerIdles;
        use fnv_actor::idle_play::{IdleKeys, IdlePlay};
        use fnv_game::idles::IdleSource;
        use fnv_nif::anim::{Channel, TransformTrack};

        // The first-person rig cut down to the crouch: `Bip01 NonAccum` and the camera
        // node 118 units over it (animation.md §9.5).
        let mut world = World::new();
        let nodes: Vec<Entity> = (0..3).map(|_| world.spawn(Transform::IDENTITY).id()).collect();
        let skel = Arc::new(PreparedSkeleton {
            names: vec![Some("Scene Root".into()), Some(CROUCH_NODE.into()), Some(crate::idles::CAMERA_NODE.into())],
            parents: vec![None, Some(0), Some(1)],
            locals: vec![Transform::IDENTITY, Transform::IDENTITY, Transform::from_xyz(0.0, 0.0, 118.0)],
            bind_world: vec![Affine3A::IDENTITY, Affine3A::IDENTITY, Affine3A::from_translation(Vec3::new(0.0, 0.0, 118.0))],
            by_name: [("Scene Root".into(), 0), (CROUCH_NODE.into(), 1), (crate::idles::CAMERA_NODE.into(), 2)].into_iter().collect(),
            ..Default::default()
        });
        let at = |z: f32| {
            Arc::new(TransformTrack { translation: Channel::Static(Some([0.0, 0.0, z])), rotation: Channel::Static(None), euler: None, scale: Channel::Static(None), per_cycle: None })
        };
        let clip = |name: &str, stop: f32, cycle_type: i64, tracks: Vec<(String, Arc<TransformTrack>)>, priorities: Vec<i32>| Clip {
            name: name.into(), start: 0.0, stop, frequency: 1.0, cycle_type, tracks, priorities, skipped: 0, accum_root: None,
            text_keys: vec![], visibility: vec![], emitters: vec![], materials: vec![], free: vec![], free_visibility: vec![], lights: vec![],
        };
        // `sneakmtidle.kf`: the node 40 units down, at 28, with the camera node.
        let sneak_idle = Arc::new(clip("sneakmtidle", 2.0, 0, vec![(CROUCH_NODE.into(), at(-40.0)), (crate::idles::CAMERA_NODE.into(), at(118.0))], vec![28, 20]));
        let crouch = Arc::new(crouch_clip(&sneak_idle).expect("the sneaking idle keys the crouch"));
        assert_eq!(crouch.tracks.len(), 1, "the crouch alone");
        assert_eq!(crouch.priorities, vec![28 + OVER_LIFT]);
        // A standing item-use idle that keys both nodes itself, the camera a little
        // further forward, above the stance's priorities.
        let use_idle = Arc::new(clip("B42Use", 2.4, 2, vec![(CROUCH_NODE.into(), at(0.0)), (crate::idles::CAMERA_NODE.into(), at(118.0))], vec![95, 95]));

        let mut a = Animator::new(skel, nodes, None);
        let mut idles = PlayerIdles::default();
        let control = PlayerControl { sneak: true, ..Default::default() };
        let stance = if control.sneak { Stance::Sneak } else { Stance::Stand };
        // One frame as `pose_rig` lays it; the eye's height over the feet.
        let frame = |a: &mut Animator, idles: &mut PlayerIdles, crouch: Option<&Arc<Clip>>| -> f32 {
            a.begin();
            if !idles.first.covers() {
                a.want(&sneak_idle, TAG_IDLE, 1.0, Mode::Loop, DEFAULT_FADE);
            }
            for (p, w) in idles.first.shown() {
                let newest = idles.first.cur.as_ref().is_some_and(|c| c.serial == p.serial);
                let i = a.want(&p.clip, TAG_SPECIAL + p.serial % 1000, if newest { 1.0 } else { w }, Mode::Once, p.play.keys.blend_in);
                (a.layers[i].rate, a.layers[i].time) = (0.0, p.play.time());
            }
            crouch_under_idle(a, crouch.filter(|_| stance == Stance::Sneak), &idles.first);
            a.end();
            a.advance(1.0 / 60.0, 1.0);
            a.pose();
            idles.first.advance(1.0 / 60.0);
            a.model_space(2).translation.z
        };
        let play = || IdlePlay::new(IdleKeys { length: 2.4, loop_range: None, blend_in: 0.3, blend_out: 0.3 }, Some(1));

        for (keep, what) in [(Some(&crouch), "with the crouch kept"), (None, "without")] {
            a.layers.clear();
            // Crouched, settled.
            for _ in 0..60 {
                frame(&mut a, &mut idles, keep);
            }
            assert!((frame(&mut a, &mut idles, keep) - 78.0).abs() < 0.01, "crouched before the idle");
            // A script's idle: no movement lock, so it holds nothing.
            idles.first.start_clip(IdleSource::Script, use_idle.clone(), play());
            assert!(!idles.holds_camera());
            let (mut low, mut high, mut frames) = (f32::INFINITY, f32::NEG_INFINITY, 0);
            while !idles.first.is_empty() || frames < 240 {
                let eye = frame(&mut a, &mut idles, keep);
                (low, high) = (low.min(eye), high.max(eye));
                // The sneaking is the controls': nothing of the idle changes it.
                assert!(control.sneak && stance == Stance::Sneak, "{what}: still sneaking at frame {frames}");
                frames += 1;
                assert!(frames < 1000, "the idle ends");
            }
            if keep.is_some() {
                assert!((low - 78.0).abs() < 0.01 && (high - 78.0).abs() < 0.01, "{what}: the eye stays crouched throughout ({low:.2}..{high:.2})");
                assert!(!crouch_under_idle(&mut a, keep, &idles.first), "the crouch goes once the stance's idle is back in full");
            } else {
                assert!(high > 117.0, "{what}: the idle stood the view up ({high:.2}), the report's case");
            }
        }

        // A scene that holds the view, started while the script's idle shows: the crouch
        // goes once it shows, and does not stay for the scene as the idle's settling.
        a.layers.clear();
        for _ in 0..60 {
            frame(&mut a, &mut idles, Some(&crouch));
        }
        idles.first.start_clip(IdleSource::Script, use_idle.clone(), play());
        for _ in 0..40 {
            frame(&mut a, &mut idles, Some(&crouch));
        }
        assert!(idles.first.covers() && a.layer(&crouch, TAG_CROUCH).is_some(), "the crouch kept under the script's idle");
        let before = idles.first.cur.take();
        idles.first.start_clip(IdleSource::Script, use_idle.clone(), play());
        idles.first.prev = before;
        idles.first.cur.as_mut().expect("the holding scene").holds = true;
        for _ in 0..40 {
            frame(&mut a, &mut idles, Some(&crouch));
        }
        assert!(idles.first.prev.is_none() && idles.first.playing().is_some_and(|p| p.holds), "the holding scene alone shows");
        assert!(!crouch_under_idle(&mut a, Some(&crouch), &idles.first), "the holding scene places the view itself");
    }

    /// #5443: a weapon's own hand grip is played in the first-person arms rig as on the
    /// body (the old rule kept it to the body, so the pre-order Grenade Rifle's left arm
    /// held its type's default pose in first person); the default grip plays none, save
    /// the Land Mine type's `1lmhandgrip1.kf`.
    #[test]
    fn the_weapons_hand_grip_is_played_in_both_rigs() {
        // A rig asks for the same grip whichever view it is: the choice takes no view.
        assert_eq!(grip_clip(Some(3), "2hr"), Some(3));
        assert_eq!(grip_clip(Some(1), "2ha"), Some(1));
        assert_eq!(grip_clip(Some(2), "1gt"), Some(2));
        // The default grip: none, save the Land Mine's.
        assert_eq!(grip_clip(None, "2hr"), None);
        assert_eq!(grip_clip(None, "2hl"), None);
        assert_eq!(grip_clip(None, "1hp"), None);
        assert_eq!(grip_clip(None, "1lm"), Some(1));
        // A Land Mine weapon with a grip of its own keeps it.
        assert_eq!(grip_clip(Some(2), "1lm"), Some(2));
    }

    /// #5443: the grip clip for a weapon's number is the folder's `<prefix>handgrip<n>.kf`
    /// (one with the weapon's name after the number is looked for when that is missing).
    #[test]
    fn the_grip_clip_is_named_by_prefix_and_number() {
        assert_eq!(ClipKey::Grip("2hr", 3).candidates(), vec!["2hrhandgrip3.kf".to_string()]);
        assert_eq!(ClipKey::Grip("1lm", 1).candidates(), vec!["1lmhandgrip1.kf".to_string()]);
    }

    /// A kNVSE pack's `2hraimis.kf` is told from the stock clip of the same name (#6373).
    #[test]
    fn a_knvse_replacement_is_told_from_the_stock_clip() {
        let overrides: HashMap<String, Vec<String>> =
            [("2hraimis.kf".to_string(), vec!["AnimGroupOverride\\Rock_SingleShotgun\\_1stPerson\\2hrAimIS.kf".to_string()])].into_iter().collect();
        assert!(is_replacement(&overrides, "meshes\\animgroupoverride\\rock_singleshotgun\\_1stperson\\2hraimis.kf"));
        assert!(is_replacement(&overrides, "Meshes\\AnimGroupOverride\\Rock_SingleShotgun\\_1stPerson\\2hrAimIS.kf"));
        assert!(!is_replacement(&overrides, "meshes\\characters\\_1stperson\\2hraimis.kf"));
        assert!(!is_replacement(&overrides, "2hraimis.kf"));
        assert!(!is_replacement(&HashMap::new(), "meshes\\animgroupoverride\\rock_singleshotgun\\_1stperson\\2hraimis.kf"));
    }

    /// #6620: the player's third-person rig keeps the Pip-Boy light's glow shape that
    /// `part_uses` leaves out (spawned hidden, shown with the light), and leaves every
    /// other hidden shape (the other sleeve, the hair's hat shape) hidden.
    #[test]
    fn the_third_person_rig_keeps_the_pipboy_light_glow() {
        let use_of = |hidden: &[&str]| PartUse {
            part: Arc::new(nvf_assets::actor::PreparedPart::default()),
            materials: vec![],
            layers: vec![],
            meshes: vec![],
            hidden_shapes: hidden.iter().map(|n| n.to_string()).collect(),
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        };
        let mut uses = vec![(0, use_of(&["PipboyLightEffect:0", "PipBoyOff"])), (1, use_of(&["Hat"]))];
        keep_light_glow(&mut uses);
        assert_eq!(uses[0].1.hidden_shapes, ["PipBoyOff"]);
        assert_eq!(uses[1].1.hidden_shapes, ["Hat"]);
    }

    /// A rig of four nodes for the holster tests: the root, `Bip01 Pelvis` (raised and
    /// turned as a biped's pelvis is, its x up the spine), `Bip01 R Hand` and `Weapon`
    /// (made-up places).
    fn holster_rig(weapon_parent: usize, weapon_local: Transform) -> Rig {
        let skel = Arc::new(PreparedSkeleton { parents: vec![None, Some(0), Some(0), Some(2)], ..Default::default() });
        let actor = crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0, base: FormId::PLAYER_BASE.0, body: FormId::PLAYER_BASE.0,
            skeleton: String::new(), skel, nodes: vec![Entity::PLACEHOLDER; 4], base_scale: 1.0,
        };
        let mut pb = PlayerBody::synthetic_script_models((Entity::PLACEHOLDER, actor), None);
        let mut rig = pb.body.take().unwrap().third;
        rig.animator.locals = vec![
            Transform::IDENTITY,
            Transform::from_xyz(0.0, 0.0, 68.0).with_rotation(Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2)),
            Transform::from_xyz(-30.0, 2.0, 40.0),
            weapon_local,
        ];
        rig.weapon_node = Some(3);
        rig.weapon_parent = Some(weapon_parent);
        rig
    }

    /// #4721, #9461: holstered, the weapon model hangs at holster bone ∘ the holster clip's
    /// `Weapon` place ∘ the node's place below the model's root, the placement NPCs'
    /// weapons get (`weapons::spawn_model`). Made-up places, a holster place out to the
    /// side of the pelvis as the pistols'.
    #[test]
    fn a_holstered_weapon_hangs_from_the_holster_bone_at_the_clip_place() {
        let holster = Transform::from_xyz(2.0, -3.0, -14.0).with_rotation(Quat::from_rotation_z(0.3));
        let rig = holster_rig(1, holster);
        // A node of the model one level down (a muzzle or sighting node).
        let node = Transform::from_xyz(12.0, 0.0, 3.0);
        let pelvis = rig.animator.model_space(1);
        let want = pelvis * affine(holster) * affine(node);
        let got = rig.weapon_node_at(Transform::IDENTITY, &[(None, node)]).unwrap();
        assert!(got.abs_diff_eq(want, 1e-4), "{got:?} != {want:?}");
        // The model's origin is the holster place itself, its distance from the pelvis,
        // nowhere near the hand.
        let origin = Vec3::from(rig.weapon_node_at(Transform::IDENTITY, &[]).unwrap().translation);
        let pelvis_at = Vec3::from(pelvis.translation);
        assert!((origin.distance(pelvis_at) - holster.translation.length()).abs() < 1e-3);
        assert!(origin.distance(Vec3::new(-30.0, 2.0, 40.0)) > 30.0, "not at the hand");
    }

    /// In the hand the same composition holds with the hand as the bone.
    #[test]
    fn a_drawn_weapon_hangs_from_the_hand() {
        let place = Transform::from_xyz(6.0, 2.0, 1.0);
        let rig = holster_rig(2, place);
        let got = rig.weapon_node_at(Transform::IDENTITY, &[]).unwrap();
        let want = rig.animator.model_space(2) * affine(place);
        assert!(got.abs_diff_eq(want, 1e-4));
    }

    /// #7149: holstered, the `Weapon` node rests at the holster clip's place, so an idle
    /// with no `Weapon` track (the drink from water) leaves a rifle on the back instead of
    /// at the node's bind transform under the right hand; in the hand it rests where the
    /// draw clip leaves it.
    #[test]
    fn holstered_weapon_rests_at_the_holster_place() {
        let drawn = Transform::from_xyz(1.0, 2.0, 3.0);
        let holstered = Transform::from_xyz(-4.0, 5.0, 6.0).with_rotation(Quat::from_rotation_z(1.0));
        assert_eq!(weapon_rest(false, None, Some(holstered)), Some(holstered), "holstered: the holster clip's place");
        assert_eq!(weapon_rest(false, Some(drawn), Some(holstered)), Some(holstered), "holstered: never the draw clip's place");
        assert_eq!(weapon_rest(true, Some(drawn), Some(holstered)), Some(drawn), "in the hand: the draw clip's place");
        assert_eq!(weapon_rest(true, None, Some(holstered)), None, "in the hand with no draw clip: the bind transform");
        assert_eq!(weapon_rest(false, None, None), None, "no holster clip: the bind transform");
    }

    #[test]
    fn only_gameplay_overlay_preserves_look_after_first_person_camera_idle() {
        let mut player = Player {
            heading: 0.2, pitch: 0.37, eye_height: 0.0, feet: [0.0; 3],
            body_eye: None, body_view: None, placed: None,
        };
        let animated = Quat::from_rotation_x(-0.4);
        let mut idle_view = None;
        let overlay = IdleView { rotation: animated, preserve_look: true };
        apply_idle_view(&mut player, &mut idle_view, Some(overlay));
        assert_eq!(player.body_view, Some(animated));
        apply_idle_view(&mut player, &mut idle_view, None);
        assert_eq!((player.heading, player.pitch), (0.2, 0.37));

        // Vanilla activation idles leave movement and look free during playback.
        // When they end, main hands back the track's final direction.
        let activation = IdleView { rotation: animated, preserve_look: false };
        apply_idle_view(&mut player, &mut idle_view, Some(activation));
        assert_eq!(player.body_view, Some(animated));
        apply_idle_view(&mut player, &mut idle_view, None);
        assert_eq!(player.heading, 0.0);
        assert!((player.pitch + 0.4).abs() < 1e-5);
    }

    #[test]
    fn first_person_pistol_steps_at_the_originals_pace() {
        let pistol = Some("1hp");
        let fraction = nvf_play::player::BACK_SPEED_FRACTION;
        let walk = first_person_pace(true, pistol, Stance::Stand, true, false, 86.8, 0.0).unwrap();
        let run = first_person_pace(true, pistol, Stance::Stand, true, true, 344.0, 0.0).unwrap();
        let back = first_person_pace(true, pistol, Stance::Stand, true, false, 86.8 * fraction, back_share(Some([(Dir::Backward, 1.0), (Dir::Right, 0.0)]))).unwrap();
        let side = first_person_pace(true, pistol, Stance::Stand, true, false, 86.8, back_share(Some([(Dir::Forward, 0.0), (Dir::Left, 1.0)]))).unwrap();
        assert!((2.0 / 1.267 * walk - 1.94).abs() < 0.01, "walking forward: {}", 2.0 / 1.267 * walk);
        assert!((2.0 / 0.8 * run - 2.86).abs() < 0.01, "running: {}", 2.0 / 0.8 * run);
        assert!((2.0 / 1.133 * back - 2.17).abs() < 0.01, "walking back: {}", 2.0 / 1.133 * back);
        assert!((2.0 / 1.2 * side - 2.05).abs() < 0.01, "walking sideways: {}", 2.0 / 1.2 * side);
        // A diagonal back takes the share `velocity` does (the backward component over the length).
        assert!((back_share(Some([(Dir::Backward, 0.5), (Dir::Left, 0.5)])) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        assert_eq!(first_person_pace(false, pistol, Stance::Stand, true, false, 86.8, 0.0), None, "third person keeps the ground-speed match");
        assert_eq!(first_person_pace(true, Some("2hr"), Stance::Stand, true, false, 86.8, 0.0), None, "other weapons keep it");
        assert_eq!(first_person_pace(true, None, Stance::Stand, true, false, 86.8, 0.0), None, "a holstered pistol (and fists) keep it");
        assert_eq!(first_person_pace(true, pistol, Stance::Stand, false, false, 74.0, 0.0), None, "limping keeps it");
        assert_eq!(first_person_pace(true, pistol, Stance::Sneak, true, false, 49.0, 0.0), None, "sneaking keeps it");
        assert_eq!(first_person_pace(true, pistol, Stance::Swim, true, false, 49.0, 0.0), None, "swimming keeps it");
    }

    #[test]
    fn first_person_pistol_sprint_eases_to_ground_speed_match() {
        let pistol = Some("1hp");
        let speeds = nvf_play::player::MoveSpeeds::OBSERVED;
        let sprint_mult = nvf_play::sprint::SPRINT_SPEED;
        // Synthetic clip root speeds (not game-file values).
        let walk_clip_speed = 80.0;
        let run_clip_speed = 360.0;

        // Walking and running at sprint_share = 0 keep the original pistol paces unchanged.
        let walk_pace = first_person_pace(true, pistol, Stance::Stand, true, false, speeds.walk, 0.0);
        let walk_rate = movement_rate(speeds.walk, walk_clip_speed, walk_pace, 0.0);
        assert!((walk_rate - FIRST_PERSON_PISTOL_WALK_PACE).abs() < 1e-6, "walk rate: {walk_rate}");

        let run_pace = first_person_pace(true, pistol, Stance::Stand, true, true, speeds.run, 0.0);
        let run_rate = movement_rate(speeds.run, run_clip_speed, run_pace, 0.0);
        assert!((run_rate - FIRST_PERSON_PISTOL_RUN_PACE).abs() < 1e-6, "run rate: {run_rate}");

        // Full sprint eases completely to the ground-speed match, well below the un-eased
        // run pace multiplied by sprint speed.
        let sprint_speed = speeds.run * sprint_mult;
        let sprint_pace = first_person_pace(true, pistol, Stance::Stand, true, true, sprint_speed, 0.0);
        let full_sprint_rate = movement_rate(sprint_speed, run_clip_speed, sprint_pace, 1.0);
        let expected_match = (sprint_speed / run_clip_speed).clamp(0.25, 2.5);
        assert!((full_sprint_rate - expected_match).abs() < 1e-6, "full sprint rate {full_sprint_rate} vs match {expected_match}");
        let uneased = FIRST_PERSON_PISTOL_RUN_PACE * sprint_mult;
        assert!(full_sprint_rate < uneased, "full sprint rate {full_sprint_rate} should stay below un-eased {uneased}");

        // Smooth monotonic ramp across sprint_share = 0.0, 0.25, 0.5, 0.75, 1.0 as speed
        // rises from run to full sprint.
        let rate_at = |s: f32| {
            let speed = speeds.run * (1.0 + (sprint_mult - 1.0) * s);
            let pace = first_person_pace(true, pistol, Stance::Stand, true, true, speed, 0.0);
            movement_rate(speed, run_clip_speed, pace, s)
        };
        let samples = [0.0, 0.25, 0.5, 0.75, 1.0].map(rate_at);
        for w in samples.windows(2) {
            assert!(w[0] < w[1], "ramp must increase monotonically: {samples:?}");
        }
        assert!((samples[0] - run_rate).abs() < 1e-6);
        assert!((samples[4] - full_sprint_rate).abs() < 1e-6);

        // Continuity right at sprint onset near s = 0.0.
        let near_zero = rate_at(1e-4);
        assert!((near_zero - run_rate).abs() < 1e-3, "discontinuity near s = 0: {near_zero} vs {run_rate}");
    }

    #[test]
    fn movement_rate_handles_modifiers_varying_sprint_speeds_clamps_and_fallbacks() {
        let pistol = Some("1hp");
        let speeds = nvf_play::player::MoveSpeeds::OBSERVED;
        let sprint_mult = nvf_play::sprint::SPRINT_SPEED;
        let run_clip_speed = 360.0;

        // Varying synthetic sprint multipliers, including one hitting the 2.5 upper clamp.
        for mult in [1.25_f32, 1.8, 3.0] {
            let speed = speeds.run * mult;
            let pace = first_person_pace(true, pistol, Stance::Stand, true, true, speed, 0.0);
            let rate = movement_rate(speed, run_clip_speed, pace, 1.0);
            let expected = (speed / run_clip_speed).clamp(0.25, 2.5);
            assert!((rate - expected).abs() < 1e-6, "mult {mult}: got {rate}, expected {expected}");
        }
        let clamped_high = movement_rate(speeds.run * 3.0, run_clip_speed, first_person_pace(true, pistol, Stance::Stand, true, true, speeds.run * 3.0, 0.0), 1.0);
        assert!((clamped_high - 2.5).abs() < 1e-6, "high clamp: {clamped_high}");
        let clamped_low = movement_rate(10.0, run_clip_speed, first_person_pace(true, pistol, Stance::Stand, true, true, 10.0, 0.0), 1.0);
        assert!((clamped_low - 0.25).abs() < 1e-6, "low clamp: {clamped_low}");

        // Non-sprint speed modifier (0.75x): slowed run keeps proportional pistol pace;
        // slowed sprint uses the slowed ground-speed match.
        let modifier = 0.75;
        let slow_run_speed = speeds.run * modifier;
        let slow_run_pace = first_person_pace(true, pistol, Stance::Stand, true, true, slow_run_speed, 0.0);
        let slow_run_rate = movement_rate(slow_run_speed, run_clip_speed, slow_run_pace, 0.0);
        assert!((slow_run_rate - FIRST_PERSON_PISTOL_RUN_PACE * modifier).abs() < 1e-6, "slow run: {slow_run_rate}");

        let slow_sprint_speed = slow_run_speed * sprint_mult;
        let slow_sprint_pace = first_person_pace(true, pistol, Stance::Stand, true, true, slow_sprint_speed, 0.0);
        let slow_sprint_rate = movement_rate(slow_sprint_speed, run_clip_speed, slow_sprint_pace, 1.0);
        let expected_slow_sprint = (slow_sprint_speed / run_clip_speed).clamp(0.25, 2.5);
        assert!((slow_sprint_rate - expected_slow_sprint).abs() < 1e-6, "slow sprint: {slow_sprint_rate}");
        assert!(slow_sprint_rate > slow_run_rate, "slow sprint {slow_sprint_rate} should exceed slow run {slow_run_rate}");
        assert!(slow_sprint_rate < slow_sprint_pace.unwrap(), "slow sprint {slow_sprint_rate} should stay below un-eased {}", slow_sprint_pace.unwrap());

        // Out-of-range sprint_share clamps to [0.0, 1.0].
        let sprint_speed = speeds.run * sprint_mult;
        let sprint_pace = first_person_pace(true, pistol, Stance::Stand, true, true, sprint_speed, 0.0);
        assert!((movement_rate(sprint_speed, run_clip_speed, sprint_pace, -0.5) - movement_rate(sprint_speed, run_clip_speed, sprint_pace, 0.0)).abs() < 1e-6);
        assert!((movement_rate(sprint_speed, run_clip_speed, sprint_pace, 1.5) - movement_rate(sprint_speed, run_clip_speed, sprint_pace, 1.0)).abs() < 1e-6);

        // Degenerate expected_speed <= 1.0 always falls back to 1.0.
        for bad_expected in [-5.0, 0.0, 1.0] {
            assert!((movement_rate(sprint_speed, bad_expected, sprint_pace, 0.0) - 1.0).abs() < 1e-6);
            assert!((movement_rate(sprint_speed, bad_expected, sprint_pace, 1.0) - 1.0).abs() < 1e-6);
            assert!((movement_rate(sprint_speed, bad_expected, None, 0.5) - 1.0).abs() < 1e-6);
        }

        // With pace = None (third person, non-pistol, sneaking, etc.), sprint_share has no effect.
        let matched = (sprint_speed / run_clip_speed).clamp(0.25, 2.5);
        for s in [-0.5, 0.0, 0.5, 1.0, 1.5] {
            assert!((movement_rate(sprint_speed, run_clip_speed, None, s) - matched).abs() < 1e-6, "pace=None at s={s}");
        }

        // Non-finite inputs never poison the rate with NaN.
        assert!((movement_rate(sprint_speed, f32::NAN, sprint_pace, 0.5) - 1.0).abs() < 1e-6);
        assert!((movement_rate(f32::NAN, run_clip_speed, None, 0.5) - 1.0).abs() < 1e-6);
        assert!((movement_rate(sprint_speed, run_clip_speed, sprint_pace, f32::NAN) - sprint_pace.unwrap()).abs() < 1e-6);
        assert!((movement_rate(sprint_speed, run_clip_speed, Some(f32::NAN), 0.5) - matched).abs() < 1e-6);
    }

    #[test]
    fn step_count_reads_two_steps_a_cycle() {
        let mut s = StepCount::default();
        for f in 0..180 {
            s.update(1.0 / 60.0, (f as f32 / 60.0 / 0.8).fract(), 87.0, false, true);
        }
        let (secs, steps, _) = s.gait[0];
        assert!((steps / secs - 2.5).abs() < 0.03, "{}", steps / secs);
        assert!(s.summary().contains("running none"), "{}", s.summary());
    }

    /// A plugin with an authored NPC and its greeting, that NPC placed, and the greeting's
    /// INFO: a conversation to start with `Game::force_greet`.
    fn greeting_script() -> (ScriptState, FormId, FormId) {
        use fnv_esm::raw::{group_type, write_subrecords, Subrecord};

        // [documented: schemas/fnv and crates/fnv-ai/tests/talk.rs] An authored NPC
        // and one greeting, with INFO nested under its DIAL.
        let npc = FormId(0x800);
        let topic = FormId(0x801);
        let info = FormId(0x802);
        let record = |sig: &[u8; 4], id: FormId, fields: &[(&[u8; 4], &[u8])]| {
            let fields: Vec<_> = fields.iter().map(|&(sig, data)| Subrecord { sig: *sig, data: data.to_vec(), extended: false }).collect();
            let data = write_subrecords(&fields);
            [&sig[..], &(data.len() as u32).to_le_bytes(), &[0; 4], &id.0.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &data].concat()
        };
        let group = |label: [u8; 4], kind: i32, data: &[u8]| {
            [&b"GRUP"[..], &((24 + data.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], data].concat()
        };
        let header = [1.34_f32.to_le_bytes(), 3_u32.to_le_bytes(), 0x803_u32.to_le_bytes()].concat();
        let npc_group = group(*b"NPC_", group_type::TOP, &record(b"NPC_", npc, &[(b"EDID", b"Greeter\0")]));
        let lines = record(b"INFO", info, &[(b"DATA", &[0; 4]), (b"TRDT", &[0; 24]), (b"NAM1", b"Hello.\0")]);
        let dial = record(b"DIAL", topic, &[(b"EDID", b"GREETING\0"), (b"DATA", &[0; 2])]);
        let children = group(topic.0.to_le_bytes(), group_type::TOPIC_CHILDREN, &lines);
        let bytes = [
            record(b"TES4", FormId(0), &[(b"HEDR", &header)]),
            npc_group,
            group(*b"DIAL", group_type::TOP, &[dial, children].concat()),
        ].concat();
        let plugin = fnv_esm::Plugin::parse(&bytes, "Greeting.esp".into()).unwrap();
        let mut scripts = ScriptState::over_plugins(&[plugin]);
        let actor = scripts.rt.as_mut().unwrap().game.world.place(npc, None, [0.0; 3], [0.0; 3], 1).unwrap();
        (scripts, actor, info)
    }

    fn check_npc_dialogue_rig_visibility(drawn: bool) {
        use bevy::asset::{AssetApp, AssetPlugin};
        use bevy::camera::visibility::VisibilityPlugin;

        let (scripts, actor, info) = greeting_script();

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), bevy::transform::TransformPlugin))
            .init_asset::<Mesh>()
            .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
            .add_plugins(VisibilityPlugin)
            .insert_resource(scripts)
            .insert_resource(PlayerControl { weapon_out: drawn, ..default() })
            .add_systems(Update, move |mut scripts: ResMut<ScriptState>, mut frame: Local<u8>| {
                let game = &mut scripts.rt.as_mut().unwrap().game;
                match *frame {
                    1 => assert_eq!(game.force_greet(actor, None), Ok(info)),
                    2 => assert!(game.end_dialogue()),
                    _ => {}
                }
                *frame += 1;
            })
            .add_systems(PostUpdate, sync_dialogue_rig_visibility.before(VisibilitySystems::VisibilityPropagate));
        let world = app.world_mut();
        let lens = world.spawn(Visibility::Inherited).id();
        let inner = world.spawn((Visibility::Inherited, ChildOf(lens))).id();
        let root = world.spawn((Visibility::Inherited, ChildOf(inner))).id();
        let arms = world.spawn((Visibility::Inherited, ChildOf(root))).id();
        let weapon = world.spawn((if drawn { Visibility::Inherited } else { Visibility::Hidden }, ChildOf(root))).id();
        let third = world.spawn(Visibility::Inherited).id();
        let rig = |root| (root, crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0, base: FormId::PLAYER_BASE.0, body: FormId::PLAYER_BASE.0,
            skeleton: String::new(), skel: Arc::new(PreparedSkeleton::default()), nodes: vec![root], base_scale: 1.0,
        });
        let mut body = PlayerBody::synthetic_script_models(rig(third), Some(rig(root)));
        body.body.as_mut().unwrap().first.as_mut().unwrap().lens = Some([lens, inner]);
        let hands = WeaponHands { phase: if drawn { WeaponPhase::Drawn } else { WeaponPhase::Holstered }, in_hand: drawn, ..default() };
        body.motion.hands = hands;
        world.insert_resource(body);

        let check = |world: &World, talking: bool| {
            assert_eq!(world.get::<InheritedVisibility>(arms).unwrap().get(), !talking);
            assert_eq!(world.get::<InheritedVisibility>(weapon).unwrap().get(), drawn && !talking);
            assert!(world.get::<InheritedVisibility>(third).unwrap().get());
            assert_eq!(world.resource::<PlayerBody>().motion.hands, hands);
            assert_eq!(world.resource::<PlayerControl>().weapon_out, drawn);
        };
        app.update();
        check(app.world(), false);
        app.update();
        check(app.world(), true);
        app.update();
        check(app.world(), false);
    }

    #[test]
    fn npc_dialogue_hides_and_restores_drawn_first_person_weapon() {
        check_npc_dialogue_rig_visibility(true);
    }

    #[test]
    fn npc_dialogue_leaves_first_person_weapon_holstered() {
        check_npc_dialogue_rig_visibility(false);
    }

    #[test]
    fn mixed_named_arm_shape_splits_triangles_between_rigs() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};

        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 15]);
        mesh.insert_indices(Indices::U32((0..15).collect()));
        let partitions = [
            Partition { body_part: 3, cap: false, indices: vec![0, 1, 2] },
            Partition { body_part: 5000, cap: false, indices: vec![3, 4, 5] },
            Partition { body_part: 0, cap: false, indices: vec![6, 7, 8] },
            Partition { body_part: 7, cap: false, indices: vec![9, 10, 11] },
            Partition { body_part: 203, cap: true, indices: vec![12, 13, 14] },
        ];

        assert!(mixed_arm_shape("Arms06", &partitions));
        let mut shape = nvf_assets::actor::PartShape::skinned_cpu(Some("Arms06".into()), Arc::new(mesh), Vec::new(), Vec::new());
        shape.partitions = Arc::new(partitions.to_vec());
        let mut uses = PartUse {
            materials: vec![shape.material.clone()],
            part: Arc::new(PreparedPart { shapes: vec![shape], ..default() }),
            layers: Vec::new(),
            meshes: vec![None],
            hidden_shapes: Vec::new(),
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        };
        let mut meshes = Assets::<Mesh>::default();
        let mut first = uses.clone();
        let prep = prepare_first_person_upper_body(&mut first, true, &PreparedSkeleton::default(), &mut meshes);
        assert_eq!((prep.source, prep.kept), (ArmsSource::ByName, 1));
        assert!(prep.weighted_arm_parts.is_empty());
        assert!(prep.partition_cuts.is_empty());
        let first_person = part_mesh(&first, 0, &meshes);
        assert_eq!(first_person.indices().unwrap().iter().collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
        assert_eq!(body_arm_shapes(&mut uses, &mut meshes, Some(Show::Arms), false), [true]);
        assert_eq!(body_arm_shapes(&mut uses, &mut meshes, Some(Show::Arms), true), [false, true]);
        let body = meshes.get(&uses.part.shapes[0].mesh).unwrap();
        let arms = meshes.get(&uses.part.shapes[1].mesh).unwrap();
        assert_eq!(body.indices().unwrap().iter().collect::<Vec<_>>(), [6, 7, 8, 9, 10, 11]);
        assert_eq!(arms.indices().unwrap().iter().collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
    }

    /// #5839: Leather Armor, Reinforced's `Armor:0` (torso 0, right sleeve 5, pads 5000 and
    /// 3000): the arms rig takes the sleeve alone while no named shape sleeves that arm,
    /// nothing once one does.
    #[test]
    fn a_sleeve_beside_shoulder_pads_gives_the_arms_its_partition_alone() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};

        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 12]);
        mesh.insert_indices(Indices::U32((0..12).collect()));
        let partitions = [
            Partition { body_part: 0, cap: false, indices: vec![0, 1, 2] },
            Partition { body_part: 5, cap: false, indices: vec![3, 4, 5] },
            Partition { body_part: 5000, cap: false, indices: vec![6, 7, 8] },
            Partition { body_part: 3000, cap: false, indices: vec![9, 10, 11] },
        ];
        assert!(limb_in_other("Armor:0", &partitions));
        assert!(!mixed_arm_shape("Armor:0", &partitions) && !arm_only("Armor:0", &partitions));
        let is_arm = limb_partitions(&partitions, &[]);
        assert_eq!(is_arm, [false, true, false, false]);
        let arms = arm_partition_mesh(&mesh, &partitions, &is_arm, true);
        let body = arm_partition_mesh(&mesh, &partitions, &is_arm, false);
        assert_eq!(arms.indices().unwrap().iter().collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!(body.indices().unwrap().iter().collect::<Vec<_>>(), [0, 1, 2, 6, 7, 8, 9, 10, 11]);
        // The radiation suit's `UpperBody:0` (0, 5) beside an `Arms:0` that sleeves the
        // right arm: nothing more for the arms.
        assert_eq!(limb_partitions(&partitions, &[5, 3]), [false; 4]);

        let mesh = Arc::new(mesh);
        let cuff = nvf_assets::actor::PartShape::skinned_cpu(
            Some("Arms01:0".into()), mesh.clone(), Vec::new(), vec![partitions[1].clone()],
        );
        let armour = nvf_assets::actor::PartShape::skinned_cpu(
            Some("Armor:0".into()), mesh, Vec::new(), partitions.to_vec(),
        );
        let mut body = PartUse {
            materials: vec![cuff.material.clone(), armour.material.clone()],
            part: Arc::new(PreparedPart { shapes: vec![cuff, armour], ..default() }),
            layers: Vec::new(),
            meshes: vec![None; 2],
            hidden_shapes: Vec::new(),
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        };
        let mut meshes = Assets::<Mesh>::default();
        let mut first = body.clone();
        let prep = prepare_first_person_upper_body(&mut first, true, &PreparedSkeleton::default(), &mut meshes);
        assert_eq!(prep.source, ArmsSource::ByName);
        assert_eq!(prep.kept, 2);
        assert_eq!(prep.sleeve_partitions, [("Armor:0".to_string(), vec![5])]);
        assert!(first.hidden_indices.is_empty());
        assert_eq!(part_mesh(&first, 1, &meshes).indices().unwrap().iter().collect::<Vec<_>>(), [3, 4, 5]);

        assert_eq!(body_arm_shapes(&mut body, &mut meshes, Some(Show::Arms), false), [true, false]);
        assert_eq!(body.part.shapes.len(), 2);
        assert_eq!(body_arm_shapes(&mut body, &mut meshes, Some(Show::Arms), true), [true, false, true]);
        assert_eq!(meshes.get(&body.part.shapes[1].mesh).unwrap().indices().unwrap().iter().collect::<Vec<_>>(),
            [0, 1, 2, 6, 7, 8, 9, 10, 11]);
        assert_eq!(meshes.get(&body.part.shapes[2].mesh).unwrap().indices().unwrap().iter().collect::<Vec<_>>(), [3, 4, 5]);
    }

    /// A part of authored shapes (no game mesh): each `(name, body parts, bone)` a shape of
    /// one triangle per partition, every vertex on `bone` (index 0 of its skin).
    fn fixture_part(shapes: &[(&str, &[u16], &str)]) -> PartUse {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};
        let shapes = shapes
            .iter()
            .map(|&(name, parts, bone)| {
                let n = parts.len() * 3;
                let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
                mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; n]);
                mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; n]));
                mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, VertexAttributeValues::Float32x4(vec![[1.0, 0.0, 0.0, 0.0]; n]));
                mesh.insert_indices(Indices::U32((0..n as u32).collect()));
                let partitions = parts.iter().enumerate().map(|(i, &bp)| Partition { body_part: bp, cap: false, indices: (3 * i as u32..3 * i as u32 + 3).collect() }).collect();
                nvf_assets::actor::PartShape::fixture(name, mesh, partitions, vec![bone.to_string()])
            })
            .collect::<Vec<_>>();
        let n = shapes.len();
        PartUse {
            part: Arc::new(nvf_assets::actor::PreparedPart { shapes, ..Default::default() }),
            materials: vec![Handle::default(); n],
            layers: vec![],
            meshes: vec![None; n],
            hidden_shapes: vec![],
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        }
    }

    fn body_parts_of(u: &PartUse, si: usize) -> Vec<u16> {
        u.part.shapes[si].partitions.iter().map(|p| p.body_part).collect()
    }

    /// #5863: while the arms rig's arms are up the third-person body hides every arm of the
    /// worn armour, the ones the arms rig draws by name too, whatever the weapon's pose puts
    /// in the view; its torso, legs and shoulder pads stay.
    #[test]
    fn the_body_hides_its_arms_wherever_the_arms_rig_draws_arms() {
        let mut meshes = Assets::<Mesh>::default();
        // A suit whose `Arms:0` sleeves the right arm, its `UpperBody:0` doubling that arm;
        // a left sleeve named for something else; a shape of pads and a sleeve; the legs.
        let mut u = fixture_part(&[
            ("Arms:0", &[5], "Bip01 R Forearm"),
            ("UpperBody:0", &[0, 5], "Bip01 Spine2"),
            ("body:0", &[3000, 3], "Bip01 L Forearm"),
            ("Armor:0", &[0, 5000, 3000], "Bip01 Spine2"),
            ("Legs:0", &[7, 10], "Bip01 Pelvis"),
        ]);
        let arms = body_arm_shapes(&mut u, &mut meshes, Some(Show::Arms), true);
        assert_eq!(arms, [true, false, true, false, false, true], "the doubled right arm goes in a draw of its own, hidden");
        assert_eq!(u.part.shapes.len(), 6);
        assert_eq!(body_parts_of(&u, 1), [0], "the torso stays");
        assert_eq!(body_parts_of(&u, 5), [5]);
        assert_eq!(u.materials.len(), 6);
        assert_eq!(u.meshes.len(), 6);
        // Not worn armour (the race's body, named `Arms…`): by name alone.
        let mut race = fixture_part(&[("Arms:0", &[0, 3000], "Bip01 Spine2"), ("UpperBody", &[0, 5], "Bip01 Spine2")]);
        assert_eq!(body_arm_shapes(&mut race, &mut meshes, Some(Show::Arms), false), [true, false]);
        // A part the arms rig does not draw (the legs, a hat): none.
        let mut hat = fixture_part(&[("Hat", &[5], "Bip01 Head")]);
        assert_eq!(body_arm_shapes(&mut hat, &mut meshes, None, true), [false]);
    }

    /// #2457, #5863: of an outfit with no `Arms…` shape the arms rig draws every arm
    /// partition, the upper-arm sections too; the body hides the same.
    #[test]
    fn the_body_hides_the_arm_partitions_of_an_outfit_drawn_by_partition() {
        let mut meshes = Assets::<Mesh>::default();
        let mut u = fixture_part(&[("hest:0", &[0, 3000, 3, 7], "Bip01 Spine2"), ("objdefault01:0", &[5, 5000], "Bip01 R Forearm"), ("legs", &[7, 10], "Bip01 Pelvis")]);
        let arms = body_arm_shapes(&mut u, &mut meshes, Some(Show::Arms), true);
        assert_eq!(arms, [false, true, false, true]);
        assert_eq!(body_parts_of(&u, 0), [0, 7]);
        assert_eq!(body_parts_of(&u, 3), [3000, 3]);
    }

    /// #6525: a suit covering the upper body and the head (the radiation suits) is hidden
    /// with the head by its hood alone; headgear alone and the head go whole.
    #[test]
    fn a_suit_with_a_hood_is_hidden_with_the_head_by_its_hood_alone() {
        let mut meshes = Assets::<Mesh>::default();
        let mut suit = fixture_part(&[
            ("UpperBody:1", &[1], "Bip01 Head"),
            ("UpperBody:81", &[1000], "Bip01 Neck1"),
            ("UpperBody:10", &[0, 5, 7, 10, 3000, 5000, 7000, 10000], "Bip01 Spine2"),
            ("Collar", &[0, 1], "Bip01 Spine2"),
            ("Visor", &[0], "Bip01 Head"),
        ]);
        let head = body_head_shapes(&mut suit, &mut meshes, true, true);
        assert_eq!(head, [true, true, false, false, true, true], "hood, neck and visor go; torso, legs and the collar's body stay");
        assert_eq!(body_parts_of(&suit, 3), [0]);
        assert_eq!(body_parts_of(&suit, 5), [1]);
        // Headgear alone, the head and the hair: whole; anything else: never.
        let mut hat = fixture_part(&[("Hat", &[0], "Bip01 Spine2"), ("Brim", &[], "Bip01 Head")]);
        assert_eq!(body_head_shapes(&mut hat, &mut meshes, true, false), [true, true]);
        let mut shirt = fixture_part(&[("UpperBody", &[0, 1], "Bip01 Head")]);
        assert_eq!(body_head_shapes(&mut shirt, &mut meshes, false, false), [false]);
        // A shape no partition says anything of: with the head, as the whole suit was.
        let mut odd = fixture_part(&[("Rigid", &[], "Bip01 Spine2")]);
        assert_eq!(body_head_shapes(&mut odd, &mut meshes, true, true), [true]);
    }

    #[test]
    fn hood_split_keeps_its_triangles_out_of_the_arm_weight_fallback() {
        let mut meshes = Assets::<Mesh>::default();
        let mut suit = fixture_part(&[("Suit", &[0, 1], "Bip01 L Forearm")]);
        assert_eq!(body_arm_shapes(&mut suit, &mut meshes, Some(Show::Arms), true), [false]);
        assert_eq!(body_head_shapes(&mut suit, &mut meshes, true, true), [false, true]);
        let (source, cuts) = select_upper_body_arms(&suit, &meshes, true);
        assert_eq!(source, ArmsSource::ByWeights);
        assert_eq!(cuts[0].as_ref().unwrap().arm.indices().unwrap().iter().collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(cuts[1].as_ref().unwrap().arm.indices().unwrap().iter().collect::<Vec<_>>(), [3, 4, 5]);
    }

    #[test]
    fn pure_named_arm_shape_uses_the_whole_shape() {
        let name = "Arms02";
        let partitions = [
            Partition { body_part: 3, cap: false, indices: vec![0, 1, 2] },
            Partition { body_part: 5000, cap: false, indices: vec![3, 4, 5] },
            Partition { body_part: 203, cap: true, indices: vec![6, 7, 8] },
            Partition { body_part: 0, cap: false, indices: Vec::new() },
        ];
        assert!(shape_shows(Some(Show::Arms), Some(name)));
        assert!(!mixed_arm_shape(name, &partitions));
    }

    /// The arms' sway runs under the live Pip-Boy and not under the full one: a slight bob, so
    /// the glance is not a still picture of the arm.
    /// The live Pip-Boy is drawn smaller than the arms' view gives it and moved down and left,
    /// the full one as it was.
    #[test]
    fn the_live_pipboy_sits_small_in_the_lower_left() {
        const { assert!(GLANCE_SCALE < 1.0 && GLANCE_SCALE > 0.3) };
        const { assert!(GLANCE_SHIFT.x < 0.0 && GLANCE_SHIFT.y < 0.0) };
        
    }

    /// The glance's shift and turn are made in the camera's own frame at any heading and pitch, so the raised
    /// Pip-Boy keeps its place in the view looking up or down: the lens frame was the shortest arc from the
    /// heading's direction to the view's, which is rolled about the view line once the view is both turned
    /// and pitched (seen with the glance raised at a heading and pitch other than level, #5573).
    #[test]
    fn the_glance_lens_frame_is_the_cameras_own_at_any_heading_and_pitch() {
        let (shift, ahead, turn) = (Vec2::new(-9.0, -7.0), 3.0, Quat::from_rotation_z(0.6) * Quat::from_rotation_x(0.2));
        // The screen's middle in the view's frame (the arm hangs from `Bip01 Looking` and `Camera1st`, which
        // turn with the view's pitch, so it is the same there at any pitch): the rig's root is put there, and
        // where the lens puts that point is read in the camera's frame.
        let place = |heading_deg: f32, pitch_deg: f32| {
            let (h, p) = (heading_deg.to_radians(), pitch_deg.to_radians());
            let forward = Vec3::new(p.cos() * h.sin(), p.cos() * h.cos(), p.sin());
            let eye = Vec3::new(100.0, -40.0, 120.0);
            // The camera's rotation (`nvf_play::space::look_rotation`'s, in game space).
            let camera = Quat::from_rotation_z(-h) * Quat::from_rotation_x(p);
            let root = Transform { translation: eye + camera * Vec3::new(-6.0, 25.0, -12.0), rotation: camera, scale: Vec3::ONE };
            let [at, lens, local] = lens_nodes(eye, forward, root, Vec3::new(0.8, 1.0, 0.8), shift, ahead, turn);
            let world = at.to_matrix() * lens.to_matrix() * local.to_matrix() * Vec4::new(0.0, 0.0, 0.0, 1.0);
            (at.rotation, camera, camera.inverse() * (world.truncate() - eye), forward)
        };
        let (_, _, level, _) = place(0.0, 0.0);
        for heading in [0.0, 90.0, 37.0, 200.0] {
            for pitch in [60.0, -60.0, 30.0, -80.0, 0.0] {
                let (at, camera, in_camera, forward) = place(heading, pitch);
                // Axis by axis (`angle_between` loses its digits in f32 near zero).
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    assert!((at * axis).distance(camera * axis) < 1e-4, "heading {heading}, pitch {pitch}: the lens frame's {axis} is off the camera's: {} against {}", at * axis, camera * axis);
                }
                assert!((at * Vec3::Y).distance(forward) < 1e-4);
                // Where the screen sits against the eye does not depend on where the view looks.
                assert!((in_camera - level).length() < 1e-3, "heading {heading}, pitch {pitch}: the screen's middle sits at {in_camera}, level {level}");
            }
        }
    }

    #[test]
    fn viewmodel_offset_is_camera_local_and_does_not_move_the_eye() {
        let eye = Vec3::new(125.0, 17.0, 42.0);
        let camera = Quat::from_rotation_z(1.1) * Quat::from_rotation_x(-0.42);
        let root = Transform::from_translation(eye + camera * Vec3::Y * 16.0);
        let offset = Vec3::new(-1.0, 2.0, 3.0);
        let turn = Quat::from_rotation_y(0.45);
        let [at, lens, local] = lens_nodes(eye, camera * Vec3::Y, root, Vec3::new(1.25, 1.0, 1.25), Vec2::new(offset.x, offset.z), offset.y, turn);
        let placed = at.to_matrix() * lens.to_matrix() * local.to_matrix();
        assert_eq!(at.translation, eye);
        let anchor = camera.inverse() * (placed.transform_point3(Vec3::ZERO) - eye);
        assert!(anchor.distance(offset + Vec3::Y * 16.0) < 0.001);
        assert!((camera.inverse() * at.rotation * lens.rotation * Vec3::Z).distance(turn * Vec3::Z) < 0.001);
    }

    #[test]
    fn the_arm_sways_under_the_live_pipboy_but_not_the_full_one() {
        // The switch on, first person, no idle, no Pip-Boy: as ever.
        assert!(sway_runs(true, false, false, false, false));
        // The full Pip-Boy (up, not live): still.
        assert!(!sway_runs(true, false, false, true, false));
        // The live one: sways.
        assert!(sway_runs(true, false, false, true, true));
        // Everything else that stops it still does: the switch, third person, an idle.
        assert!(!sway_runs(false, false, false, true, true));
        assert!(!sway_runs(true, true, false, true, true));
        assert!(!sway_runs(true, false, true, true, true));
    }

    /// Under the full Pip-Boy with the picture frozen (the game's `dt` 0) the sway and the
    /// head bob still fade out on the clip's clock and end at none, whatever the arms were
    /// doing when it came up (#6141); elsewhere they keep the game's clock.
    #[test]
    fn the_rig_fades_out_under_a_frozen_full_pipboy() {
        use crate::view_sway::{SwayInput, SwayPose, ViewSway};
        assert_eq!(rig_dt(1.0 / 60.0, 0.0, false), 1.0 / 60.0);
        assert_eq!(rig_dt(0.0, 1.0 / 60.0, true), 1.0 / 60.0);
        let mut sway = ViewSway::default();
        let mut bob = crate::head_bob::HeadBob::default();
        // Walking ahead while turning the view, for a second.
        let walking = |i: usize| SwayInput { dt: 1.0 / 60.0, heading: i as f32 * 0.03, pitch: 0.4, velocity: Vec2::new(0.0, 250.0), phase: (i as f32 / 60.0).fract(), on: true, ..SwayInput::default() };
        for i in 0..60 {
            sway.update(walking(i));
            bob.first_person(crate::head_bob::BobInput { dt: 1.0 / 60.0, speed: 250.0, phase: (i as f32 / 60.0).fract(), heading: 0.0, sights: false, sneaking: false, airborne: false, velocity: Vec2::new(0.0, 250.0), vertical: 0.0, out_of_breath: true, hard_landings: true, landing: true, on: true, breathing: false, kick: 0.0, punch: Vec3::ZERO, sprint: 0.0, winded: 0.0 });
        }
        assert_ne!(sway.update(walking(60)), SwayPose::NONE, "the arms sway before");
        // The full Pip-Boy comes up and the picture stands still: the game's dt is 0.
        let dt = rig_dt(0.0, 1.0 / 60.0, true);
        let (mut p, mut o) = (SwayPose::NONE, Vec3::ONE);
        for _ in 0..(1.5 * 60.0) as usize {
            p = sway.update(SwayInput { dt, on: false, ..walking(60) });
            o = bob.first_person(crate::head_bob::BobInput { dt, speed: 250.0, phase: 0.0, heading: 0.0, sights: false, sneaking: false, airborne: false, velocity: Vec2::new(0.0, 250.0), vertical: 0.0, out_of_breath: true, hard_landings: true, landing: false, on: false, breathing: false, kick: 0.0, punch: Vec3::ZERO, sprint: 0.0, winded: 0.0 });
        }
        assert_eq!(p, SwayPose::NONE);
        assert_eq!(o, Vec3::ZERO);
    }

    /// What the live Pip-Boy shows is the sway's own breathing at rest and its bob walking, a
    /// third of it: small, still, and more walking than standing.
    #[test]
    fn the_live_arm_breathes_standing_and_bobs_more_walking_but_only_slightly() {
        use crate::view_sway::{rescale, SwayInput, ViewSway};
        fn peak(speed: f32, share: f32) -> f32 {
            let mut sway = ViewSway::default();
            let mut peak: f32 = 0.0;
            for i in 0..600 {
                let pose = sway.update(SwayInput { dt: 1.0 / 60.0, velocity: Vec2::new(0.0, speed), phase: (i as f32 / 72.0).fract(), on: true, ..Default::default() });
                let pose = rescale(pose, share);
                peak = peak.max(pose.offset.length()).max(pose.rotation.to_scaled_axis().length() * 10.0);
            }
            peak
        }
        let (still, walking, full) = (peak(0.0, GLANCE_SWAY), peak(150.0, GLANCE_SWAY), peak(150.0, 1.0));
        assert!(still > 0.0, "it breathes at rest: {still}");
        assert!(walking > still, "it bobs more walking: {walking} against {still}");
        assert!(walking < full, "and less than the weapon's sway: {walking} against {full}");
        assert!(walking < 2.0, "slightly: {walking} units at most");
    }

    #[test]
    fn the_glance_keeps_its_lower_left_anchor_and_clears_the_compass() {
        use nvf_play::pipboy::glance::{tuned_vfov, GlanceFace};
        let v = tuned_vfov();
        let mag = arms_magnification(v, GLANCE_FOV);
        let focal = 270.0 / (v / 2.0).tan();
        let c = GLANCE_CENTRE;
        // Measure offsets from the logged centre (216,345) since c is rounded.
        let pixels = |delta: Vec3| Vec2::new(delta.x, -delta.z) * (focal / c.y);
        let anchor = Vec2::new(c.x, c.z) + Vec2::new(-110.0, -75.0) * (c.y / focal);
        let k0 = mag * GLANCE_SCALE;
        let arm = (c - Vec3::new(GLANCE_SHIFT.x, 0.0, GLANCE_SHIFT.y)) / Vec3::new(k0, 1.0, k0);
        let yaw = 32_f32.to_radians();
        let pitch = 8_f32.to_radians();
        let expected = Quat::from_rotation_z(yaw) * Quat::from_rotation_x(pitch);
        for step in 70..=150 {
            let size = step as f32 / 100.0;
            let (scale, shift) = glance_frame(size, v);
            assert_eq!(scale, GLANCE_SCALE * size);
            assert!((shift - anchor).distance(size * (GLANCE_SHIFT - anchor)) < 1e-5, "size {size}");

            let k = mag * scale;
            let pivot = c + Vec3::new(c.x - anchor.x, 0.0, c.z - anchor.y) * (size - 1.0);
            let face = GlanceFace { centre: pivot.to_array(), yaw, pitch, lag: 0.0 };
            let (turn, offset, depth) = glance_turn(face, scale, shift, 1.0);
            let middle = turn * (arm * Vec3::new(k, depth, k)) + offset;
            assert!(turn.dot(expected) > 0.99999);
            assert!((k / k0 - depth).abs() < 1e-5, "preserve the normal before turning");
            assert!(middle.distance(pivot) < 1e-5, "size {size}");

            // Default casing x=40..330, y=267..450.
            let pixel = Vec2::new(216.0, 345.0) + pixels(middle - c);
            let ratio = k / k0 * c.y / middle.y;
            let min = pixel - Vec2::new(176.0, 78.0) * ratio;
            let max = pixel + Vec2::new(114.0, 105.0) * ratio;
            assert!(min.x >= 0.0 && min.y >= 0.0 && max.x <= 960.0 && max.y <= 466.0,
                "size {size}: {min}..{max}");
        }
    }

    /// Each size keeps its projected scale and position across camera fields of view.
    #[test]
    fn the_glance_is_one_size_and_place_on_screen_at_any_fov() {
        let tuned = nvf_play::free_cam::vertical_fov(75.0);
        assert_eq!(glance_frame(1.0, tuned), (GLANCE_SCALE, GLANCE_SHIFT));
        // What the screen shows of a thing across the view at one depth: its size over the half-view's tangent.
        let shown = |size: f32, fov: f32| {
            let v = nvf_play::free_cam::vertical_fov(fov);
            let (scale, shift) = glance_frame(size, v);
            (arms_magnification(v, GLANCE_FOV) * scale / (v / 2.0).tan(), shift / (v / 2.0).tan())
        };
        for step in 70..=150 {
            let size = step as f32 / 100.0;
            let (k0, at0) = shown(size, 75.0);
            for fov in [50.0, 60.0, 90.0, 100.0, 120.0] {
                let (k, at) = shown(size, fov);
                assert!((k / k0 - 1.0).abs() < 1e-4, "{fov} degrees, size {size}: {k} against {k0}");
                assert!((at - at0).length() / at0.length() < 1e-4, "{fov} degrees, size {size}: {at} against {at0}");
            }
        }
    }

    #[test]
    fn the_glance_draws_the_arm_smaller_and_fully_so_at_its_hold() {
        use nvf_play::pipboy::{glance::GLANCE_HOLD, CLIP_SECONDS, HOLD_SECONDS};
        let v = 75f32.to_radians() * 0.75;
        assert!(arms_magnification(v, GLANCE_FOV) < arms_magnification(v, FIRST_PERSON_FOV));
        assert_eq!(glance_ease(0.0), 0.0);
        assert_eq!(glance_ease(GLANCE_HOLD), 1.0);
        // Put down from the hold (the clip mirrored past its `Hit`), still fully wide.
        assert_eq!(glance_ease(2.0 * HOLD_SECONDS - GLANCE_HOLD), 1.0);
        assert_eq!(glance_ease(CLIP_SECONDS), 0.0);
    }

    #[test]
    fn the_hand_over_sets_off_softly_and_ends_at_rest() {
        assert_eq!(handover_share(0.0), 0.0);
        assert_eq!(handover_share(EQUIP_HANDOVER_FROM), 0.0);
        assert_eq!(handover_share(1.0), 1.0);
        let d = 1e-3;
        let speed = |x: f32| (handover_share(x + d) - handover_share(x)) / d;
        assert!(speed(EQUIP_HANDOVER_FROM) < 1e-3 && speed(1.0 - d) < 1e-2, "no speed at either end");
        // Its pull grows from nothing: a tenth of the way in it moves at under a fifth of its
        // top speed (the settling curve's start was at about three fifths).
        let top = speed(0.5 * (1.0 + EQUIP_HANDOVER_FROM));
        assert!(speed(EQUIP_HANDOVER_FROM + 0.1 * (1.0 - EQUIP_HANDOVER_FROM)) < 0.2 * top);
        // Its last quarter only tapers off: under a fifth of the way left, entered at under
        // two thirds of its top speed (the owner, 2026-11-16: "make the last 25% smoother").
        let top = (0..100).map(|i| speed(EQUIP_HANDOVER_FROM + i as f32 * 0.0064)).fold(0.0f32, f32::max);
        assert!(1.0 - handover_share(EQUIP_TAIL_FROM) < 0.2, "{} left", 1.0 - handover_share(EQUIP_TAIL_FROM));
        assert!(speed(EQUIP_TAIL_FROM) < 0.67 * top, "{} against {top}", speed(EQUIP_TAIL_FROM));
        // (Steps of a hundredth: finer ones are lost to f32 rounding of the polynomial.)
        let coarse = |x: f32| (handover_share(x + 0.01) - handover_share(x)) / 0.01;
        assert!((1..=24).all(|i| coarse(EQUIP_TAIL_FROM + i as f32 * 0.01) <= coarse(EQUIP_TAIL_FROM + (i - 1) as f32 * 0.01)), "it only slows over the last quarter");
    }

    #[test]
    fn a_draws_last_quarter_eases_to_rest_from_the_settling_curve() {
        // The settling curve up to the last quarter, the same ends.
        for x in [0.0, 0.2, 0.5, EQUIP_TAIL_FROM] {
            assert_eq!(equip_curve(x), nvf_play::ease::settle(x), "at {x}");
        }
        assert!((equip_curve(1.0) - 1.0).abs() < 1e-6);
        // Place, speed and pull carry on across the join.
        let (_, v, a) = nvf_assets::anim_blend::settle_slopes(EQUIP_TAIL_FROM);
        let d = 1e-3;
        let (x0, x1, x2) = (EQUIP_TAIL_FROM, EQUIP_TAIL_FROM + d, EQUIP_TAIL_FROM + 2.0 * d);
        let speed = (equip_curve(x1) - equip_curve(x0)) / d;
        let pull = (equip_curve(x2) - 2.0 * equip_curve(x1) + equip_curve(x0)) / (d * d);
        assert!((speed - v).abs() < 0.01 && (pull - a).abs() < 0.2, "speed {speed} against {v}, pull {pull} against {a}");
        // It only rises, and arrives with no speed and no pull, where the settling curve
        // still brakes.
        let n = 1000;
        assert!((1..=n).all(|i| equip_curve(i as f32 / n as f32) >= equip_curve((i - 1) as f32 / n as f32)));
        let (_, end_speed, end_pull) = nvf_assets::anim_blend::settle_slopes(1.0);
        assert!(end_speed.abs() < 1e-4 && end_pull < -0.5, "the settling curve brakes to its end: {end_pull}");
        let h = 0.01;
        let tail_speed = (1.0 - equip_curve(1.0 - h)) / h;
        let settle_speed = (1.0 - nvf_play::ease::settle(1.0 - h)) / h;
        assert!(tail_speed < 0.5 * settle_speed, "its last hundredth goes slower: {tail_speed} against {settle_speed}");
        // The inverse finds the time again.
        for x in [0.1, 0.5, 0.8, 0.95] {
            assert!((equip_curve_inv(equip_curve(x)) - x).abs() < 1e-3, "at {x}");
        }
    }

    #[test]
    fn a_clip_is_played_by_its_motion_and_its_jumps_are_found() {
        // All the motion in the first fifth of the time (the fists' draw).
        let done: Vec<f32> = (0..=MOTION_STEPS).map(|i| (i as f32 / (0.2 * MOTION_STEPS as f32)).min(1.0)).collect();
        let m = ClipMotion { done, jumps: vec![0.97] };
        assert!((m.time_for(0.5) - 0.1).abs() < 1e-3, "half the motion at a tenth of the time: {}", m.time_for(0.5));
        assert!((m.time_for(1.0) - 0.2).abs() < 1e-2 && m.time_for(0.0) == 0.0);
        for share in [0.1, 0.3, 0.77, 0.95] {
            assert!((m.done_at(m.time_for(share)) - share).abs() < 1e-3, "{share}");
        }
        assert!(m.jumps_between(0.9, 0.98) && m.jumps_between(0.98, 0.9) && !m.jumps_between(0.5, 0.96) && !m.jumps_between(0.97, 0.99));
        // A still clip goes by its clock.
        let still = ClipMotion { done: (0..=MOTION_STEPS).map(|i| i as f32 / MOTION_STEPS as f32).collect(), jumps: Vec::new() };
        assert!((still.time_for(0.4) - 0.4).abs() < 1e-4);
    }

    #[test]
    fn the_pip_boy_clip_settles_into_its_hold_and_sets_off_from_rest() {
        use nvf_play::pipboy::{CLIP_SECONDS, HOLD_SECONDS};
        let speed = |t: f32| (pipboy_clip_time(t + 1e-3) - pipboy_clip_time(t - 1e-3)) / 2e-3;
        assert_eq!(pipboy_clip_time(0.0), 0.0);
        assert!((pipboy_clip_time(HOLD_SECONDS) - HOLD_SECONDS).abs() < 1e-6);
        assert!((pipboy_clip_time(CLIP_SECONDS) - CLIP_SECONDS).abs() < 1e-5);
        assert!((speed(1e-3) - 1.0).abs() < 0.02, "starts at the clip's own speed: {}", speed(1e-3));
        assert!(speed(HOLD_SECONDS - 1e-3).abs() < 0.03 && speed(HOLD_SECONDS + 1e-3).abs() < 0.03, "at rest at the hold");
        assert!((speed(CLIP_SECONDS - 2e-3) - 1.0).abs() < 0.03, "ends at the clip's own speed");
        let mut last = 0.0;
        for i in 1..=100 {
            let t = pipboy_clip_time(CLIP_SECONDS * i as f32 / 100.0);
            assert!(t >= last, "never backwards");
            last = t;
        }
    }

    #[test]
    fn a_short_pip_boy_clip_is_held_at_its_own_hit_key() {
        use nvf_play::pipboy::{CLIP_SECONDS, HOLD_SECONDS};
        // The original clip: its own times.
        for t in [0.0, 0.1, HOLD_SECONDS, 0.5, CLIP_SECONDS] {
            assert!((pipboy_time_in(0.0, CLIP_SECONDS, Some(HOLD_SECONDS), t) - t).abs() < 1e-5);
        }
        // Nuclear Sunset's 0.067 s clip, Hit at 0.033: held there, not past its end.
        let (hit, stop) = (1.0 / 30.0, 2.0 / 30.0);
        assert!((pipboy_time_in(0.0, stop, Some(hit), HOLD_SECONDS) - hit).abs() < 1e-6);
        assert!((pipboy_time_in(0.0, stop, Some(hit), CLIP_SECONDS) - stop).abs() < 1e-6);
        assert!((pipboy_time_in(0.0, stop, Some(hit), HOLD_SECONDS / 2.0) - hit / 2.0).abs() < 1e-6);
        // No Hit key (or one outside the clip): the original's share of the clip.
        assert!((pipboy_time_in(0.0, stop, None, HOLD_SECONDS) - stop * HOLD_SECONDS / CLIP_SECONDS).abs() < 1e-6);
        assert!((pipboy_time_in(0.0, stop, Some(5.0), HOLD_SECONDS) - stop * HOLD_SECONDS / CLIP_SECONDS).abs() < 1e-6);
    }

    #[test]
    fn pipboy_clip_timing_reads_authored_hit_and_stop_durations() {
        use nvf_play::pipboy::{CLIP_SECONDS, HOLD_SECONDS, PipBoyTiming};
        let vanilla = Clip {
            name: "Pipboy".into(),
            start: 0.0,
            stop: CLIP_SECONDS,
            frequency: 1.0,
            cycle_type: 2,
            tracks: Vec::new(),
            priorities: Vec::new(),
            skipped: 0,
            accum_root: None,
            text_keys: vec![(0.0, "start".into()), (HOLD_SECONDS, "Hit".into()), (CLIP_SECONDS, "end".into())],
            visibility: Vec::new(),
            emitters: Vec::new(),
            materials: Vec::new(),
            lights: Vec::new(),
            free: Vec::new(),
            free_visibility: Vec::new(),
        };
        assert_eq!(pipboy_clip_timing(&vanilla), PipBoyTiming::default());

        let faster = Clip {
            stop: CLIP_SECONDS / 3.0,
            text_keys: vec![(0.0, "start".into()), (HOLD_SECONDS / 3.0, "Hit".into()), (CLIP_SECONDS / 3.0, "end".into())],
            ..vanilla.clone()
        };
        let t = pipboy_clip_timing(&faster);
        assert!((t.raise_seconds - HOLD_SECONDS / 3.0).abs() < 1e-5);
        assert!((t.lower_seconds - (CLIP_SECONDS - HOLD_SECONDS) / 3.0).abs() < 1e-5);
        // Frequency-scaled clips (vanilla stop/Hit with frequency 3.0) also finish 3x faster.
        let freq_fast = Clip {
            frequency: 3.0,
            ..vanilla.clone()
        };
        let tf = pipboy_clip_timing(&freq_fast);
        assert!((tf.raise_seconds - HOLD_SECONDS / 3.0).abs() < 1e-5);
        assert!((tf.lower_seconds - (CLIP_SECONDS - HOLD_SECONDS) / 3.0).abs() < 1e-5);
        // Zero-duration clip falls back safely to vanilla defaults.
        let zero = Clip { stop: 0.0, text_keys: Vec::new(), ..vanilla };
        assert_eq!(pipboy_clip_timing(&zero), PipBoyTiming::default());
    }

    #[test]
    fn hidden_pose_cleanup_restores_transforms_visibility_and_only_its_own_culling() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let original = Transform::from_xyz(1.0, 2.0, 3.0);
        let rig = world.spawn((Transform::from_xyz(9.0, 9.0, 9.0), Visibility::Inherited)).id();
        let borrowed = world.spawn((NoFrustumCulling, WarmUnculled)).id();
        let existing = world.spawn(NoFrustumCulling).id();
        world.insert_resource(WarmPose { transforms: vec![(rig, original)], visibility: Some((rig, Visibility::Hidden)) });
        let mut pip = nvf_play::pipboy::PipBoy::default();
        pip.pose_hidden = true;
        world.insert_resource(pip);
        world.run_system_once(restore_warm_pose).unwrap();
        assert_eq!(*world.get::<Transform>(rig).unwrap(), original);
        assert_eq!(*world.get::<Visibility>(rig).unwrap(), Visibility::Hidden);
        assert!(world.get::<NoFrustumCulling>(borrowed).is_none());
        assert!(world.get::<WarmUnculled>(borrowed).is_none());
        assert!(world.get::<NoFrustumCulling>(existing).is_some());
        assert!(world.resource::<WarmPose>().transforms.is_empty());
        assert!(!world.resource::<nvf_play::pipboy::PipBoy>().pose_hidden);
    }

    #[test]
    fn warm_pose_keeps_no_frustum_culling_across_consecutive_frames_and_cleans_up_on_release_or_abort() {
        use fnv_nif::anim::{Channel, TransformTrack};
        let (mut app, _files) = crate::outfits::tests::asset_fixture();
        app.init_resource::<WarmPose>()
            .add_systems(Update, (restore_warm_pose, draw_warm_pose).chain());

        let world = app.world_mut();
        let cam_entity = world
            .spawn((
                GlobalTransform::IDENTITY,
                Projection::Perspective(PerspectiveProjection::default()),
                nvf_play::PlayerCamera,
            ))
            .id();
        let outer = world.spawn((Transform::from_xyz(1.0, 2.0, 3.0), Visibility::Inherited)).id();
        let inner = world.spawn((Transform::IDENTITY, Visibility::Inherited, ChildOf(outer))).id();
        let root = world.spawn((Transform::IDENTITY, Visibility::Hidden, ChildOf(inner))).id();
        let bone = world.spawn((Transform::from_xyz(10.0, 0.0, 0.0), Visibility::Inherited, ChildOf(root))).id();
        let warm_mesh = world.spawn((Mesh3d::default(), Transform::IDENTITY, ChildOf(root))).id();
        let pre_unculled = world.spawn((Mesh3d::default(), NoFrustumCulling, Transform::IDENTITY, ChildOf(root))).id();
        let third_root = world.spawn((Transform::IDENTITY, Visibility::Inherited)).id();

        let skel = Arc::new(PreparedSkeleton {
            names: vec![Some("Root".into()), Some("Arm".into())],
            parents: vec![None, Some(0)],
            locals: vec![Transform::IDENTITY, Transform::from_xyz(10.0, 0.0, 0.0)],
            bind_world: vec![Affine3A::IDENTITY, Affine3A::from_translation(Vec3::new(10.0, 0.0, 0.0))],
            by_name: [("Root".into(), 0), ("Arm".into(), 1)].into_iter().collect(),
            ..Default::default()
        });
        let make_clip = |x: f32, priority: i32| {
            Arc::new(Clip {
                name: "warm".into(),
                start: 0.0,
                stop: 1.0,
                frequency: 1.0,
                cycle_type: 2,
                tracks: vec![(
                    "Arm".into(),
                    Arc::new(TransformTrack {
                        translation: Channel::Static(Some([x, 0.0, 0.0])),
                        rotation: Channel::Static(None),
                        euler: None,
                        scale: Channel::Static(None),
                        per_cycle: None,
                    }),
                )],
                priorities: vec![priority],
                skipped: 0,
                accum_root: None,
                text_keys: vec![],
                visibility: vec![],
                emitters: vec![],
                materials: vec![],
                free: vec![],
                free_visibility: vec![],
                lights: vec![],
            })
        };
        let idle = make_clip(10.0, 10);
        let pip_clip = Arc::new(ClipInfo::new("pipboy".into(), make_clip(42.0, 98), None));
        let mut animator = Animator::new(skel.clone(), vec![root, bone], None);
        animator.smooth_seams(Some(SEAM_SECONDS));
        animator.begin();
        animator.want(&idle, TAG_IDLE, 1.0, Mode::Loop, 0.0);
        animator.end();
        animator.advance(0.1, 1.0);
        animator.pose();
        // World paused: last_dt becomes 0.0 before hidden warming runs.
        animator.advance(0.0, 1.0);

        let third_rig = Rig {
            view: View::Third, root: third_root, lens: None, folder: String::new(), skeleton: String::new(),
            animator: Animator::new(skel, vec![third_root, bone], None),
            clips: HashMap::new(), clip_info_by_path: HashMap::new(), variants: HashMap::new(), overrides: Arc::default(), active_clip: None, pipboy_clip: None, head: None,
            eye_local: Vec3::ZERO, looking: None, camera: None, script_turn: None, posed_root: None,
            script_used: None, translate: None, weapon_node: None, weapon_parent: None, holstered_weapon: None, furniture_logged: None, idle_weapon_logged: None, attached: None,
            weapon_model: None, weapon_emitter: None, weapon_materials: None, weapon_parts: Vec::new(), idle_logged: false, crouch_kept: false,
            sights_turned: None, muzzle: None, muzzle_entity: None, casing: None, casing_entity: None,
            sighting: None, sighting_entity: None, scope_eye: None, use_lens: false, no_first_person_is: false, sight_relief: None, sights_line: SightsLine::default(), drawn: Vec::new(),
            spawned_forms: Vec::new(), shown: Some(false), seen: None, furniture: None, furniture_over: None,
            since_attack: f32::INFINITY, attack_loop: None, wound_up: None, wound_hit: None,
            sighting2: None, sighting2_entity: None, attack_eject: None, ejected: false, carry: None,
        };
        let mut first_rig = Rig {
            view: View::First, root, lens: Some([outer, inner]), folder: String::new(), skeleton: String::new(),
            animator,
            clips: [(ClipKey::PipBoy(false), Some(pip_clip))].into_iter().collect(),
            clip_info_by_path: HashMap::new(),
            variants: HashMap::new(), overrides: Arc::default(), active_clip: None, pipboy_clip: None, head: None,
            eye_local: Vec3::ZERO, looking: None, camera: None, script_turn: None, posed_root: None,
            script_used: None, translate: None, weapon_node: None, weapon_parent: None, holstered_weapon: None, furniture_logged: None, idle_weapon_logged: None, attached: None,
            weapon_model: None, weapon_emitter: None, weapon_materials: None, weapon_parts: Vec::new(), idle_logged: false, crouch_kept: false,
            sights_turned: None, muzzle: None, muzzle_entity: None, casing: None, casing_entity: None,
            sighting: None, sighting_entity: None, scope_eye: None, use_lens: false, no_first_person_is: false, sight_relief: None, sights_line: SightsLine::default(), drawn: Vec::new(),
            spawned_forms: Vec::new(), shown: Some(false), seen: None, furniture: None, furniture_over: None,
            since_attack: f32::INFINITY, attack_loop: None, wound_up: None, wound_hit: None,
            sighting2: None, sighting2_entity: None, attack_eject: None, ejected: false, carry: None,
        };
        first_rig.clips.insert(ClipKey::Idle(Stance::Stand, false, false), Some(Arc::new(ClipInfo::new("idle".into(), idle, None))));

        let pb = PlayerBody {
            body: Some(Body {
                worn: Vec::new(), biped_models: Default::default(), look: None, change: fnv_actor::Change::default(),
                first_person_body: false, female: false, scale: 1.0, third: third_rig, first: Some(first_rig), first_addons: Vec::new(),
            }),
            ..Default::default()
        };
        world.insert_resource(pb);
        let mut pip = nvf_play::pipboy::PipBoy::default();
        pip.phase = nvf_play::pipboy::Phase::Raising;
        pip.warming = Some(nvf_play::pipboy::Warming {
            since: std::time::Instant::now(),
            frames: 0, asked_at: 0, covered: false, device: true,
            saved_frame: nvf_play::pipboy::Frame::Device, saved_page: None, drawn: false,
        });
        world.insert_resource(pip);

        // Consecutive cold-warm frames: NoFrustumCulling must NEVER flicker off on even/odd frames,
        // and the hidden warm pose must apply the Pip-Boy clip (x = 42.0) despite last_dt == 0.0.
        for step in 0..4 {
            app.update();
            assert!(app.world().get::<NoFrustumCulling>(warm_mesh).is_some(), "warm frame {step} lost NoFrustumCulling");
            assert!(app.world().get::<WarmUnculled>(warm_mesh).is_some(), "warm frame {step} lost WarmUnculled");
            assert!(app.world().get::<NoFrustumCulling>(pre_unculled).is_some(), "pre-existing NoFrustumCulling preserved");
            assert!(app.world().get::<WarmUnculled>(pre_unculled).is_none(), "pre-existing NoFrustumCulling not tagged WarmUnculled");
            assert_eq!(*app.world().get::<Visibility>(root).unwrap(), Visibility::Inherited);
            let posed_x = app.world().get::<Transform>(bone).unwrap().translation.x;
            assert!((posed_x - 42.0).abs() < 1e-4, "warm frame {step} did not pose clip unsmoothed: x={posed_x}");
        }

        // Animator seam history must still hold the pre-warm pose (10.0) when evaluated at dt == 0.
        {
            let mut pb = app.world_mut().resource_mut::<PlayerBody>();
            let first = pb.body.as_mut().unwrap().first.as_mut().unwrap();
            first.animator.pose();
            assert!((first.animator.locals[1].translation.x - 10.0).abs() < 1e-4, "warm pose corrupted seam history");
        }

        // Abort mid-warm (camera lost): draw_warm_pose cleans up WarmUnculled immediately.
        app.world_mut().despawn(cam_entity);
        app.update();
        assert!(app.world().get::<NoFrustumCulling>(warm_mesh).is_none(), "abort cleans up borrowed NoFrustumCulling");
        assert!(app.world().get::<WarmUnculled>(warm_mesh).is_none());
        assert!(app.world().get::<NoFrustumCulling>(pre_unculled).is_some(), "abort keeps pre-existing NoFrustumCulling");
        assert_eq!(*app.world().get::<Visibility>(root).unwrap(), Visibility::Hidden);
        assert_eq!(app.world().get::<Transform>(outer).unwrap().translation, Vec3::new(1.0, 2.0, 3.0));
        assert!(!app.world().resource::<nvf_play::pipboy::PipBoy>().pose_hidden);
    }

    #[test]
    fn the_body_stays_shadow_only_when_a_revive_hands_back_first_person() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let third = world.spawn(Visibility::Inherited).id();
        let first = world.spawn(Visibility::Hidden).id();
        let sleeve = world.spawn((ChildOf(third), Seen::layer(true))).id();
        let rig = |root| (root, crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0, base: FormId::PLAYER_BASE.0, body: FormId::PLAYER_BASE.0,
            skeleton: String::new(), skel: Arc::new(PreparedSkeleton::default()), nodes: vec![root], base_scale: 1.0,
        });
        let mut pb = PlayerBody::synthetic_script_models(rig(third), Some(rig(first)));
        pb.body.as_mut().unwrap().third.drawn.push(Drawn { entity: sleeve, head: false, arm: true });
        world.insert_resource(pb);
        for outside in [true, false] {
            world.run_system_once(move |mut pb: ResMut<PlayerBody>, mut commands: Commands, mut vis: Query<&mut Visibility>| {
                let seen = Seen { body: outside, head: true, arms: true, weapon: true };
                show_rigs(pb.body.as_mut().unwrap(), &mut commands, &mut vis, seen, !outside, false);
            }).unwrap();
        }
        // The cache now says hidden, but the sleeve is on the chase camera's layer again.
        world.entity_mut(sleeve).insert(Seen::layer(true));
        world.run_system_once(sync_third_layers).unwrap();
        assert_eq!(world.get::<RenderLayers>(sleeve), Some(&RenderLayers::layer(SHADOW_LAYER)));
        assert!(world.resource::<PlayerBody>().first_person_drawn());
    }

    #[test]
    fn show_rigs_restores_desynced_first_person_visibility() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let third_root = world.spawn(Visibility::Inherited).id();
        let first_root = world.spawn(Visibility::Hidden).id();
        let skel = Arc::new(PreparedSkeleton::default());
        let make_rig = |root: Entity, view: View, shown: Option<bool>| Rig {
            view, root, lens: None, folder: String::new(), skeleton: String::new(),
            animator: Animator::new(skel.clone(), vec![root], None),
            clips: HashMap::new(), clip_info_by_path: HashMap::new(), variants: HashMap::new(), overrides: Arc::default(), active_clip: None, pipboy_clip: None, head: None,
            eye_local: Vec3::ZERO, looking: None, camera: None, script_turn: None, posed_root: None,
            script_used: None, translate: None, weapon_node: None, weapon_parent: None, holstered_weapon: None, furniture_logged: None, idle_weapon_logged: None, attached: None,
            weapon_model: None, weapon_emitter: None, weapon_materials: None, weapon_parts: Vec::new(), idle_logged: false, crouch_kept: false,
            sights_turned: None, muzzle: None, muzzle_entity: None, casing: None, casing_entity: None,
            sighting: None, sighting_entity: None, scope_eye: None, use_lens: false, no_first_person_is: false, sight_relief: None, sights_line: SightsLine::default(), drawn: Vec::new(),
            spawned_forms: Vec::new(), shown, seen: None, furniture: None, furniture_over: None,
            since_attack: f32::INFINITY, attack_loop: None, wound_up: None, wound_hit: None,
            sighting2: None, sighting2_entity: None, attack_eject: None, ejected: false, carry: None,
        };
        let pb = PlayerBody {
            body: Some(Body {
                worn: Vec::new(), biped_models: Default::default(), look: None, change: fnv_actor::Change::default(),
                first_person_body: false, female: false, scale: 1.0,
                third: make_rig(third_root, View::Third, None),
                // Cached as shown == Some(true), yet ECS Visibility was externally hidden.
                first: Some(make_rig(first_root, View::First, Some(true))),
                first_addons: Vec::new(),
            }),
            ..Default::default()
        };
        world.insert_resource(pb);
        let seen = Seen { body: false, head: true, arms: true, weapon: true };
        world.run_system_once(move |mut pb: ResMut<PlayerBody>, mut commands: Commands, mut vis: Query<&mut Visibility>| {
            show_rigs(pb.body.as_mut().unwrap(), &mut commands, &mut vis, seen, true, false);
        }).unwrap();
        assert_eq!(*world.get::<Visibility>(first_root).unwrap(), Visibility::Inherited);
        assert!(world.resource::<PlayerBody>().first_person_drawn());
        // Hiding hides cleanly; re-showing shows again.
        world.run_system_once(move |mut pb: ResMut<PlayerBody>, mut commands: Commands, mut vis: Query<&mut Visibility>| {
            show_rigs(pb.body.as_mut().unwrap(), &mut commands, &mut vis, seen, false, false);
        }).unwrap();
        assert_eq!(*world.get::<Visibility>(first_root).unwrap(), Visibility::Hidden);
        assert!(!world.resource::<PlayerBody>().first_person_drawn());
    }

    #[test]
    fn upright_first_person_body_eases_back_without_moving_its_feet_vertically() {
        let root = Transform::from_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::splat(1.5));
        let eye = Vec3::new(4.0, 6.0, 9.0);
        let body_eye = Vec3::new(3.0, 4.0, 5.0);
        let offset = |pitch: f32| upright_body_offset(root, eye, body_eye, pitch.to_radians(), None);
        assert!(offset(0.0).abs_diff_eq(Vec3::new(7.0, 2.0, 0.0), 1e-5));
        assert_eq!(offset(-50.0), offset(0.0));
        let (down, straight_down) = (offset(-70.0), offset(-90.0));
        assert!(offset(0.0).x < down.x && down.x < straight_down.x);
        assert_eq!(down.z, 0.0);
        assert!(straight_down.abs_diff_eq(Vec3::new(25.0, 2.0, 0.0), 1e-5));
    }

    #[test]
    fn the_raised_pip_boy_hides_the_bodys_arms_in_first_person() {
        // Weapon away, Pip-Boy down: the body's own arms are seen.
        assert!(Seen::upright(false, false, false).arms);
        // Weapon away, Pip-Boy up: the arms rig's raised arm stands in for them (#1523).
        assert_eq!(Seen::upright(false, false, true), Seen { body: true, head: false, arms: false, weapon: true });
        // Weapon out or moving, as before.
        assert_eq!(Seen::upright(true, true, false), Seen { body: true, head: false, arms: false, weapon: false });
        assert!(!Seen::upright(false, true, false).arms);
    }

    #[test]
    fn on_a_bed_the_bodys_arms_are_hidden_from_the_first_person_view() {
        // #6956: first person with the body drawn, on a bed (getting on, lying, getting
        // off): the body but neither its head nor its arms.
        assert_eq!(Seen::on_furniture(false, true, false, true), Seen { body: true, head: false, arms: false, weapon: true });
        // On a seat the arms stay seen, as before.
        assert_eq!(Seen::on_furniture(false, true, false, false), Seen { body: true, head: false, arms: true, weapon: true });
        // Third person on a bed: all of it.
        assert_eq!(Seen::on_furniture(true, false, false, true), Seen { body: true, head: true, arms: true, weapon: true });
        // First person, body not drawn (or out of view): nothing of it, bed or not.
        for lying in [false, true] {
            assert!(!Seen::on_furniture(false, false, false, lying).body);
            assert!(!Seen::on_furniture(false, true, true, lying).body);
        }
    }

    #[test]
    fn the_eye_is_kept_clear_of_the_bed_only_on_its_clips_in_first_person() {
        assert!(bed_clip_eye_guarded(true, false, false), "getting on or off a bed, first person");
        assert!(!bed_clip_eye_guarded(true, true, false), "lying: the view is #177's, left as it is");
        assert!(!bed_clip_eye_guarded(true, false, true), "third person: the camera's own");
        assert!(!bed_clip_eye_guarded(false, false, false), "a seat's clips");
    }

    #[test]
    fn the_eye_stops_short_of_what_lies_between_it_and_the_pelvis() {
        let (from, to) = (Vec3::ZERO, Vec3::new(0.0, 0.0, 50.0));
        // Nothing hit: the eye where the clip has it.
        assert_eq!(clear_eye(from, to, std::iter::empty(), 8.0), to);
        // A rail 30 units up: the eye 8 short of it.
        assert_eq!(clear_eye(from, to, [40.0, 30.0].into_iter(), 8.0), Vec3::new(0.0, 0.0, 22.0));
        // Just past the eye but within the margin: pulled back too.
        assert_eq!(clear_eye(from, to, [54.0].into_iter(), 8.0), Vec3::new(0.0, 0.0, 46.0));
        // Beyond the margin: left as it is.
        assert_eq!(clear_eye(from, to, [58.5].into_iter(), 8.0), to);
        // The pelvis inside the mattress (a hit at the start) is no obstacle.
        assert_eq!(clear_eye(from, to, [0.0, 0.5].into_iter(), 8.0), to);
        // A rail right by the pelvis: the eye at the pelvis, never behind it.
        assert_eq!(clear_eye(from, to, [3.0].into_iter(), 8.0), from);
    }

    #[test]
    fn effect_bones_follow_their_branch_and_unknown_bones_follow_the_body() {
        let skel = PreparedSkeleton {
            names: ["Bip01", "Bip01 Head", "eye", "Bip01 L UpperArm", "finger", "Bip01 R UpperArm", "hand", "extra"].map(|n| Some(n.to_string())).to_vec(),
            parents: vec![None, Some(0), Some(1), Some(0), Some(3), Some(0), Some(5), None],
            ..default()
        };
        for (bone, part) in [(0, EffectPart::Body), (1, EffectPart::Head), (2, EffectPart::Head), (3, EffectPart::Arms), (4, EffectPart::Arms), (5, EffectPart::Arms), (6, EffectPart::Arms), (7, EffectPart::Body), (99, EffectPart::Body)] {
            assert_eq!(effect_bone_part(&skel, bone), part);
        }
    }

    #[test]
    fn effect_addons_follow_first_person_headless_and_third_person_parts() {
        let parts = [EffectPart::Body, EffectPart::Head, EffectPart::Arms];
        let first = Seen { body: false, head: true, arms: true, weapon: true };
        assert_eq!(parts.map(|p| first.effect_part(p)), [false, false, false]);
        let headless = Seen { body: true, head: false, arms: false, weapon: false };
        assert_eq!(parts.map(|p| headless.effect_part(p)), [true, false, false]);
        let third = Seen { body: true, head: true, arms: true, weapon: true };
        assert_eq!(parts.map(|p| third.effect_part(p)), [true, true, true]);
        assert!(!PlayerBody::default().sees_effect(EffectPart::Body));
    }

    #[test]
    fn shade_casters_near_the_line_to_the_sun() {
        use bevy::camera::primitives::Aabb;
        let eye = Vec3::new(100.0, 120.0, 0.0);
        let up = Vec3::Y;
        let low = Vec3::new(1.0, 0.25, 0.0).normalize();
        let small = Aabb::from_min_max(Vec3::splat(-10.0), Vec3::splat(10.0));
        // Land 120 units below the eye, 4,096 units square: never near the line.
        let land = Aabb::from_min_max(Vec3::new(-2048.0, -5.0, -2048.0), Vec3::new(2048.0, 5.0, 2048.0));
        let ground = GlobalTransform::from_translation(Vec3::new(100.0, 0.0, 0.0));
        assert!(!near_line(&land, &ground, eye, up));
        assert!(!near_line(&land, &ground, eye, low));
        // A roof 80 units over the head with the sun overhead; not with a low sun off to the side.
        let roof = GlobalTransform::from_translation(eye + up * 80.0);
        assert!(near_line(&small, &roof, eye, up));
        assert!(!near_line(&small, &roof, eye, Vec3::new(0.0, 0.0, 1.0)));
        // A box beside the eye (the arms), and one 1,000 units off.
        assert!(near_line(&small, &GlobalTransform::from_translation(eye + Vec3::X * 50.0), eye, up));
        assert!(!near_line(&small, &GlobalTransform::from_translation(eye + Vec3::X * 1000.0), eye, low));
        // Scale counts: the far box scaled 100 times reaches the line.
        assert!(near_line(&small, &GlobalTransform::from(Transform::from_translation(eye + Vec3::X * 1000.0).with_scale(Vec3::splat(100.0))), eye, low));
    }

    #[test]
    fn arms_shade_leaves_out_land_and_grass_by_the_eye() {
        use bevy::camera::primitives::Aabb;
        use bevy::camera::visibility::{CascadesVisibleEntities, VisibleMeshEntities};
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let eye = Vec3::new(0.0, 120.0, 0.0);
        let view = world.spawn((Camera3d::default(), Camera::default(), GlobalTransform::from_translation(eye))).id();
        let small = Aabb::from_min_max(Vec3::splat(-10.0), Vec3::splat(10.0));
        // A prop, a grass chunk and land, each with its box right by the eye.
        let prop = world.spawn((small, GlobalTransform::from_translation(eye + Vec3::X * 30.0))).id();
        let grass = world.spawn((small, GlobalTransform::from_translation(eye + Vec3::X * 30.0), crate::grass::GrassChunk::test_stub())).id();
        let land = world.spawn((small, GlobalTransform::from_translation(eye + Vec3::X * 30.0), crate::terrain::LandMesh)).id();
        let mut visible = CascadesVisibleEntities::default();
        visible.entities.insert(view, vec![VisibleMeshEntities { entities: vec![prop, grass, land] }]);
        // The light shines straight down (its forward axis), so the sun is overhead.
        let light = Transform::default().looking_to(Vec3::NEG_Y, Vec3::X);
        let shade = world.spawn((ArmsShade, visible, GlobalTransform::from(light))).id();
        world.run_system_once(near_shade_casters).unwrap();
        let kept = &world.get::<CascadesVisibleEntities>(shade).unwrap().entities[&view][0].entities;
        assert_eq!(kept, &vec![prop], "grass casts for the sun and the moon only, as land is left out (#1374, #6075)");
    }

    #[test]
    fn head_slots() {
        // Head, Hair, Headband, Hat, Eye Glasses, Nose Ring, Earrings, Mask, Mouth Object.
        for b in [0, 1, 9, 10, 11, 12, 13, 14, 16] {
            assert!(HEAD_SLOTS & 1 << b != 0, "bit {b}");
        }
        // Upper body, hands, weapon, Pip-Boy, backpack, necklace, choker.
        for b in [2, 3, 4, 5, 6, 7, 8, 15] {
            assert!(HEAD_SLOTS & 1 << b == 0, "bit {b}");
        }
    }

    #[test]
    fn a_seated_view_turns_as_far_as_a_neck() {
        let deg = |d: f32| d.to_radians().rem_euclid(std::f32::consts::TAU);
        let close = |a: f32, b: f32| ((a - b + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI).abs() < 1e-4;
        // Within reach the view is the player's, either side, across north too.
        let mut settled = false;
        for h in [350.0, 10.0, 80.0, 290.0] {
            assert_eq!(seated_heading(deg(h), deg(10.0), &mut settled, 0.016), (deg(h), true), "{h}");
        }
        assert!(settled);
        // Once there, the mouse takes it no further than the limit.
        let (h, within) = seated_heading(deg(150.0), deg(10.0), &mut settled, 0.016);
        assert!(close(h, deg(90.0)) && within, "{h}");
        let (h, within) = seated_heading(deg(200.0), deg(10.0), &mut settled, 0.016);
        assert!(close(h, deg(290.0)) && within, "{h}");
        // Sitting down facing the chair: the view comes round at the return rate, and
        // is out of reach until it has.
        let mut settled = false;
        let (h, within) = seated_heading(deg(170.0), deg(10.0), &mut settled, 0.1);
        assert!(close(h, deg(170.0) - 0.1 * NECK_RETURN_RATE) && !within && !settled, "{h}");
        let mut h = deg(170.0);
        let mut frames = 0;
        while !seated_heading(h, deg(10.0), &mut settled, 0.016).1 {
            h = seated_heading(h, deg(10.0), &mut settled, 0.016).0;
            frames += 1;
            assert!(frames < 100);
        }
        assert!(settled && frames > 10);
    }

    #[test]
    fn a_view_lies_down_with_its_body() {
        use std::f32::consts::{FRAC_PI_2, PI, TAU};
        let close = |a: Vec3, b: Vec3| (a - b).length() < 1e-3;
        // Standing, facing east: the view is the player's, level.
        let standing = Quat::from_rotation_z(-FRAC_PI_2);
        let mut settled = false;
        let (v, [forward, up], within) = lying_view(None, standing, FRAC_PI_2 + 0.3, -0.2, [0.0; 2], &mut settled, 0.016);
        assert!((v.turn - 0.3).abs() < 1e-4 && (v.tilt + 0.2).abs() < 1e-4 && within, "{v:?}");
        assert!(close(forward, view_axes(FRAC_PI_2 + 0.3, -0.2).0) && close(up, view_axes(FRAC_PI_2 + 0.3, -0.2).1));
        assert!((v.wrote.0 - (FRAC_PI_2 + 0.3)).abs() < 1e-4 && (v.wrote.1 + 0.2).abs() < 1e-4, "{v:?}");

        // The body lies back, its head to the west: a view straight ahead looks at the
        // ceiling, the top of the picture towards the top of the head. The level view
        // nearest to it looks east, the way the feet point, as far up as a view goes.
        let on_back = standing * Quat::from_rotation_x(FRAC_PI_2);
        assert!(close(on_back * Vec3::Y, Vec3::Z) && close(on_back * Vec3::Z, -Vec3::X));
        let ahead = LyingView { turn: 0.0, tilt: 0.0, wrote: (FRAC_PI_2, 0.0) };
        let (v, [forward, up], _) = lying_view(Some(ahead), on_back, FRAC_PI_2, 0.0, [0.0; 2], &mut settled, 0.016);
        assert!(close(forward, Vec3::Z) && close(up, -Vec3::X), "{forward} {up}");
        assert!((v.wrote.0 - FRAC_PI_2).abs() < 1e-3 && v.wrote.1 == MAX_PITCH, "{v:?}");
        // The mouse turns the head in the body's frame, also where a level view is
        // already as far up as it goes: to the body's right is south here.
        let (heading, pitch) = look_after(v, [0.5, 0.25]);
        let (v, [forward, _], _) = lying_view(Some(v), on_back, heading, pitch, [0.5, 0.25], &mut settled, 0.016);
        assert!((v.turn - 0.5).abs() < 1e-4 && (v.tilt - 0.25).abs() < 1e-4, "{v:?}");
        assert!(forward.y < -0.3 && forward.z > 0.5 && forward.x < -0.1, "{forward}");
        // No further than a neck turns, and not down into the body.
        let (heading, pitch) = look_after(v, [2.0, -3.0]);
        let (v, _, within) = lying_view(Some(v), on_back, heading, pitch, [2.0, -3.0], &mut settled, 0.016);
        assert!((v.turn - NECK_TURN).abs() < 1e-4 && v.tilt >= -NECK_DOWN - 1e-4 && within, "{v:?}");
        // A heading and pitch set from outside are taken in game space: north and a
        // little up is to the body's left.
        let (v, [forward, _], _) = lying_view(Some(v), on_back, 0.0, 0.3, [0.0; 2], &mut settled, 0.016);
        assert!(close(forward, view_axes(0.0, 0.3).0) && v.turn < -1.0, "{v:?} {forward}");

        // On its right side (its right is down): the head turns up to the ceiling but
        // not into the pillow.
        let on_side = on_back * Quat::from_rotation_z(-FRAC_PI_2);
        assert!(close(on_side * Vec3::X, -Vec3::Z), "{}", on_side * Vec3::X);
        let mut settled = true;
        for (turn, tilt) in [(1.2, 0.0), (0.8, -0.9), (0.6, 0.7), (-1.3, 0.2), (0.0, 0.0)] {
            let last = LyingView { turn: 0.0, tilt: 0.0, wrote: (0.0, 0.0) };
            let (v, [forward, up], _) = lying_view(Some(last), on_side, turn, tilt, [turn, tilt], &mut settled, 0.016);
            assert!(forward.z >= -LYING_DOWN.sin() - 1e-3, "{turn} {tilt}: {forward}");
            assert!((forward.length() - 1.0).abs() < 1e-3 && forward.dot(up).abs() < 1e-3);
            // Looking up is left alone.
            assert!(turn > 0.0 || ((v.turn - turn).abs() < 1e-4 && (v.tilt - tilt).abs() < 1e-4), "{turn} {tilt}: {v:?}");
            assert!((0.0..TAU).contains(&v.wrote.0) && v.wrote.1.abs() <= MAX_PITCH && v.turn.abs() <= PI);
        }
    }

    /// The heading and pitch the mouse leaves the player with after `look`.
    fn look_after(v: LyingView, look: [f32; 2]) -> (f32, f32) {
        ((v.wrote.0 + look[0]).rem_euclid(std::f32::consts::TAU), (v.wrote.1 + look[1]).clamp(-MAX_PITCH, MAX_PITCH))
    }

    #[test]
    fn the_dialogue_zoom_hides_the_body_drawn_in_first_person_until_it_has_eased_out() {
        use bevy::time::TimeUpdateStrategy;
        use nvf_play::dialogue_look::{DialogueLookPlugin, SpeakerFace};
        use nvf_play::dialogue_zoom::DialogueZoom;

        // A real conversation and the real close-up (`dialogue_zoom::track`), the face
        // drawn 100 units ahead of the eye, 50 ms a frame.
        let (scripts, actor, _) = greeting_script();
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::default());
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(50)))
            .add_plugins(DialogueLookPlugin)
            .insert_resource(scripts)
            .insert_resource(SpeakerFace(Some((actor.0, [0.0, 100.0, 112.0]))))
            .insert_resource(SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) })
            .init_resource::<PhysState>()
            .init_resource::<nvf_play::pause::MenuPause>()
            .init_resource::<nvf_play::pause::Paused>()
            .init_resource::<PlayerControl>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerBody { first_person_body: true, ..default() })
            .add_systems(Update, sense_dialogue_zoom.in_set(nvf_play::player::BodySet));
        app.world_mut().spawn((nvf_play::PlayerCamera, Projection::Perspective(PerspectiveProjection::default())));
        let talk = |app: &App| app.world().resource::<PlayerBody>().talk;
        let blend = |app: &App| app.world().resource::<DialogueZoom>().blend();
        let rolled = crate::sprint_view::rolled_view(0.0, 0.0, 0.3);

        // No conversation: the body drawn in first person is seen, the body's view is its own.
        app.update();
        assert_eq!(talk(&app), TalkZoom::default());
        assert!(!talk(&app).hides(true));
        assert_eq!(talk(&app).view(Some(rolled), 0.0, 0.0), Some(rolled));

        // From the frame the zoom is wanted the body is not seen.
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.force_greet(actor, None).unwrap();
        app.update();
        assert!(talk(&app).aim && talk(&app).hides(true), "{:?}", talk(&app));
        for _ in 0..30 {
            app.update();
        }
        assert_eq!(blend(&app), 1.0);
        assert!(talk(&app).hides(true));
        assert_eq!(talk(&app).view(Some(rolled), 0.0, 0.0), None, "framed: the view is the conversation's, upright");

        // The conversation over: still hidden while the zoom eases out, the body's view
        // coming back with it; given back once it is out.
        assert!(app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.end_dialogue());
        app.update();
        let easing = talk(&app);
        assert!(!easing.aim && easing.blend > 0.0 && easing.blend < 1.0 && easing.hides(true), "{easing:?}");
        assert!(easing.view(Some(rolled), 0.0, 0.0).is_some_and(|v| v != rolled));
        for _ in 0..20 {
            app.update();
        }
        assert_eq!(blend(&app), 0.0);
        assert_eq!(talk(&app), TalkZoom::default());
        assert!(!talk(&app).hides(true));
        assert_eq!(talk(&app).view(Some(rolled), 0.0, 0.0), Some(rolled));
    }

    #[test]
    fn the_close_up_hides_only_a_drawn_body_and_takes_the_view_with_it() {
        use nvf_play::control::Pov;
        // Without the zoom nothing changes; a body not drawn in first person stays so.
        assert!(!TalkZoom::default().hides(true));
        assert!(!TalkZoom { aim: true, blend: 1.0 }.hides(false));
        assert!(TalkZoom { aim: false, blend: 0.01 }.hides(true), "easing out");
        assert!(TalkZoom { aim: true, blend: 0.0 }.hides(true), "the first frame");
        // From third person the camera at the eye is the conversation's view, even easing out.
        let mut control = PlayerControl { pov: Pov::Third, talk_camera: 0.9, ..default() };
        assert!(TalkZoom::of(None, &control).aim);
        control.talk_camera = 0.5;
        assert!(!TalkZoom::of(None, &control).aim, "the camera behind the player: the player's own view");
        assert_eq!(TalkZoom::of(None, &PlayerControl::default()), TalkZoom::default());
        // The body's view (a bed's, rolled) gives way to the heading and pitch with the zoom.
        let (heading, pitch) = (1.0, -0.2);
        let body = crate::sprint_view::rolled_view(heading + 0.4, pitch, 1.2);
        let plain = crate::sprint_view::rolled_view(heading, pitch, 0.0);
        let at = |blend: f32| TalkZoom { aim: true, blend }.view(Some(body), heading, pitch);
        assert_eq!(at(0.0), Some(body));
        assert_eq!(at(1.0), None);
        let half = at(0.5).unwrap();
        assert!((half.angle_between(body) - half.angle_between(plain)).abs() < 1e-3, "half way");
        assert!(body.slerp(plain, 0.25).angle_between(at(0.25).unwrap()) < 1e-3);
        assert_eq!(TalkZoom { aim: true, blend: 0.5 }.view(None, heading, pitch), None, "no body view: the heading and pitch's");
    }

    #[test]
    fn a_conversations_close_up_has_the_seated_view_and_gives_it_back_gently() {
        let deg = |d: f32| d.to_radians().rem_euclid(std::f32::consts::TAU);
        let apart = |a: f32, b: f32| ((a - b + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI).abs();
        let dt = 0.016;
        // Without the close-up, as before: the view turns with the body and is held
        // within the neck's reach, at once once settled, and no lower than NECK_DOWN.
        let mut settled = true;
        let (h, p, within) = seated_view(deg(20.0), -1.5, deg(15.0), Some(deg(10.0)), &mut settled, false, dt);
        assert!(apart(h, deg(25.0)) < 1e-4 && p == -NECK_DOWN && within, "{h} {p}");
        let (h, _, _) = seated_view(deg(170.0), 0.0, deg(10.0), Some(deg(10.0)), &mut settled, false, dt);
        assert!(apart(h, deg(90.0)) < 1e-4, "{h}");
        // The conversation's aim, behind the seated body and steeply down, is left as it is.
        let aim = (deg(200.0), -1.4);
        let (h, p, within) = seated_view(aim.0, aim.1, deg(12.0), Some(deg(10.0)), &mut settled, true, dt);
        assert!((h, p, within) == (aim.0, aim.1, true) && !settled);
        // Let go, the heading comes round at the return rate, not at once; the pitch is
        // held at NECK_DOWN at once [design: as when sitting down].
        let (mut h, p, within) = seated_view(aim.0, aim.1, deg(12.0), Some(deg(12.0)), &mut settled, false, dt);
        assert!((apart(h, aim.0) - NECK_RETURN_RATE * dt).abs() < 1e-4 && !within && p == -NECK_DOWN, "{h}");
        let mut frames = 0;
        loop {
            let (next, _, within) = seated_view(h, p, deg(12.0), Some(deg(12.0)), &mut settled, false, dt);
            assert!(apart(next, h) <= NECK_RETURN_RATE * dt + 1e-4);
            h = next;
            frames += 1;
            if within {
                break;
            }
            assert!(frames < 100);
        }
        assert!(settled && frames > 5 && apart(h, deg(12.0)) <= NECK_TURN + 1e-4);
    }

    #[test]
    fn a_conversations_close_up_has_the_lying_view_and_gives_it_back_gently() {
        use std::f32::consts::FRAC_PI_2;
        let dt = 0.016;
        let looks = |h: f32, p: f32| Vec3::from_array(nvf_play::space::look_dir(h, p));
        // On its back, its head to the west (`a_view_lies_down_with_its_body`): north is
        // to the body's left. A view of the ceiling, held.
        let on_back = Quat::from_rotation_z(-FRAC_PI_2) * Quat::from_rotation_x(FRAC_PI_2);
        let (mut last, mut settled) = (None, true);
        let (mut heading, mut pitch) = (FRAC_PI_2, 0.0);
        lying_frame(&mut last, &mut settled, on_back, &mut heading, &mut pitch, [0.0; 2], false, dt);
        assert!(last.is_some());
        // The conversation aims north and a little down, past the neck's reach (about
        // 97° to the left in the body's frame): its heading and pitch are left as they are.
        // It stays above the lowest a lying view may look ([`LYING_DOWN`]): that limit is
        // applied at once, not at the return rate, and is not what this test is about.
        let aim = (0.0, -7.0_f32.to_radians());
        (heading, pitch) = aim;
        let (v, [forward, _], _) = lying_frame(&mut last, &mut settled, on_back, &mut heading, &mut pitch, [0.0; 2], true, dt);
        assert!((heading, pitch) == aim && last.is_none() && !settled);
        assert!((v.turn + NECK_TURN).abs() < 1e-4, "the camera comes from the view within reach: {v:?}");
        assert!(forward.angle_between(looks(aim.0, aim.1)) > 0.2);
        // Let go, the lying view takes the heading and pitch as they are and turns back at
        // the return rate, not at once.
        let mut was = looks(heading, pitch);
        let mut frames = 0;
        loop {
            let (_, [forward, _], within) = lying_frame(&mut last, &mut settled, on_back, &mut heading, &mut pitch, [0.0; 2], false, dt);
            assert!(forward.angle_between(was) <= NECK_RETURN_RATE * dt + 1e-3, "frame {frames}");
            was = forward;
            frames += 1;
            if within {
                break;
            }
            assert!(frames < 100);
        }
        assert!(settled && frames > 3, "{frames}");
        let (v, _, _) = lying_frame(&mut last, &mut settled, on_back, &mut heading, &mut pitch, [0.0; 2], false, dt);
        assert!((v.turn + NECK_TURN).abs() < 1e-3 && (heading, pitch) == v.wrote, "{v:?}");
    }

    #[test]
    fn a_level_view_is_found_for_a_leaning_one() {
        use std::f32::consts::FRAC_PI_2;
        // A level view is its own.
        for (h, p) in [(0.3, 0.2), (4.0, -1.0), (2.0, 1.3)] {
            let (forward, up) = view_axes(h, p);
            let (heading, pitch) = view_angles(forward, up, 0.0);
            assert!((heading - h).abs() < 1e-4 && (pitch - p).abs() < 1e-4, "{h} {p}");
        }
        // Straight up, the top of the picture to the west: the view is turned east.
        let (heading, pitch) = view_angles(Vec3::Z, -Vec3::X, 0.0);
        assert!((heading - FRAC_PI_2).abs() < 1e-3 && pitch == MAX_PITCH);
        // Level, the picture on its side: the heading is the view's own.
        let (heading, pitch) = view_angles(Vec3::X, Vec3::Y, 0.0);
        assert!((heading - FRAC_PI_2).abs() < 1e-4 && pitch.abs() < 1e-4);
    }

    #[test]
    fn default_eye_is_in_front_of_and_above_the_head() {
        let skel = PreparedSkeleton { bind_world: vec![Affine3A::from_translation(Vec3::new(0.0, 0.0, 110.0))], ..Default::default() };
        assert_eq!(default_eye(&skel, 0), Vec3::new(0.0, 9.0, 7.0));
    }

    #[test]
    fn an_attack_clip_goes_round_its_repeated_part() {
        // 2hhattackspin.kf: repeated from `Fire` at 0.967 s to `Loop` at 1.633 s.
        let (start, end) = (0.967, 1.633);
        assert_eq!(loop_time(0.5, start, end), 0.5);
        assert_eq!(loop_time(1.6, start, end), 1.6);
        assert!((loop_time(1.633, start, end) - start).abs() < 1e-5);
        assert!((loop_time(1.733, start, end) - (start + 0.1)).abs() < 1e-5);
        // A long frame, or a shot during the way out: back inside the repeated part.
        let t = loop_time(2.4, start, end);
        assert!((start..end).contains(&t), "{t}");
        // No repeated part to go round.
        assert_eq!(loop_time(3.0, 2.5, 2.5), 3.0);
    }

    pub(super) fn player_refresh_fixture() -> (App, crate::outfits::tests::TestFiles) {
        let (mut app, files) = crate::outfits::tests::asset_fixture();
        {
            let mut world = app.world_mut().resource_mut::<ActorWorld>();
            let mut npc = world.actors.npcs[&crate::outfits::tests::OTHER].clone();
            npc.id = FormId::PLAYER_BASE;
            world.actors.npcs.insert(FormId::PLAYER_BASE, npc);
        }
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(crate::outfits::tests::actor_forms(vec![])));
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::default());
        let mut sim = fnv_sim::World::new(forms, refs, Default::default());
        sim.get(FormId::PLAYER_REF).unwrap().inventory = Some(crate::outfits::tests::equipped());
        app.insert_resource(SimState { forms, refs, world: sim })
            .insert_resource(nvf_play::script::ScriptState::over_plugins(&[]))
            .init_resource::<PlayerBody>()
            .init_resource::<crate::death_cam::DeathCam>()
            .init_resource::<crate::player_knockdown::PlayerKnockdown>()
            .init_resource::<Time<Real>>();
        app.world_mut().spawn(WorldRoot);
        app.add_systems(Update, (ensure_body, apply_anim_overrides).chain());
        // Initial frame builds the player body and weapon model.
        app.update();
        assert!(app.world().resource::<PlayerBody>().body.is_some(), "player body built");
        assert!(
            app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.weapon_model.is_some(),
            "player weapon model built"
        );
        (app, files)
    }

    #[test]
    fn update_player_3d_rebuilds_body_and_weapon_bypassing_look_throttle_and_clears_anim_cache() {
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        let (mut app, _files) = player_refresh_fixture();
        let before_root = app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.root;
        let before_weapon = app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.weapon_model.unwrap();

        // Real script call at elapsed Real time 0.0 (within LOOK_REBUILD cooldown).
        assert_eq!(
            app.world_mut()
                .resource_mut::<nvf_play::script::ScriptState>()
                .rt
                .as_mut()
                .unwrap()
                .game
                .run_query(
                    "Begin Function {}\nSetFunctionValue (UpdatePlayer3D)\nEnd",
                    RunCtx::default(),
                ),
            Ok(XVal::Num(0.0))
        );
        assert!(app.world().resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.update_player_3d_pending());

        app.update();
        let body = app.world().resource::<PlayerBody>().body.as_ref().unwrap();
        let after_root = body.third.root;
        let after_weapon = body.third.weapon_model.unwrap();
        assert_ne!(after_root, before_root, "UpdatePlayer3D rebuilds player rig immediately");
        assert_ne!(after_weapon, before_weapon, "UpdatePlayer3D respawns equipped weapon model");
        assert!(app.world().get_entity(before_root).is_err(), "old rig despawned");
        assert!(!app.world().resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.update_player_3d_pending());
        assert!(!app.world().resource::<PlayerBody>().force_anim_refresh, "anim refresh flag consumed by apply_anim_overrides");

        // Next frame: strictly one-shot, no second rebuild.
        app.update();
        let body2 = app.world().resource::<PlayerBody>().body.as_ref().unwrap();
        assert_eq!(body2.third.root, after_root);
        assert_eq!(body2.third.weapon_model, Some(after_weapon));
    }

    #[test]
    fn reload_equipped_models_weapon_slot_respawns_player_weapon_without_rebuilding_body() {
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        let (mut app, _files) = player_refresh_fixture();
        let before_root = app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.root;
        let before_weapon = app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.weapon_model.unwrap();

        assert_eq!(
            app.world_mut()
                .resource_mut::<nvf_play::script::ScriptState>()
                .rt
                .as_mut()
                .unwrap()
                .game
                .run_query(
                    "Begin Function {}\nSetFunctionValue (ReloadEquippedModels 5)\nEnd",
                    RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() },
                ),
            Ok(XVal::Num(0.0))
        );

        app.update();
        let body = app.world().resource::<PlayerBody>().body.as_ref().unwrap();
        assert_eq!(body.third.root, before_root, "slot 5 reload keeps body skeleton intact");
        let after_weapon = body.third.weapon_model.unwrap();
        assert_ne!(after_weapon, before_weapon, "slot 5 reload respawns weapon model");
        assert!(app.world().get_entity(before_weapon).is_err(), "old weapon model despawned");

        // Next frame: strictly one-shot.
        app.update();
        assert_eq!(app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.weapon_model, Some(after_weapon));
    }

    #[test]
    fn reload_equipped_models_armor_slot_rebuilds_player_body_and_weapon_one_shot() {
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        let (mut app, _files) = player_refresh_fixture();
        let before_root = app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.root;
        let before_weapon = app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.weapon_model.unwrap();

        assert_eq!(
            app.world_mut()
                .resource_mut::<nvf_play::script::ScriptState>()
                .rt
                .as_mut()
                .unwrap()
                .game
                .run_query(
                    "Begin Function {}\nSetFunctionValue (ReloadEquippedModels 2)\nEnd",
                    RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() },
                ),
            Ok(XVal::Num(0.0))
        );

        app.update();
        let body = app.world().resource::<PlayerBody>().body.as_ref().unwrap();
        let after_root = body.third.root;
        let after_weapon = body.third.weapon_model.unwrap();
        assert_ne!(after_root, before_root, "armour slot reload rebuilds player body");
        assert_ne!(after_weapon, before_weapon, "rebuilt body respawns weapon model");

        // Next frame: strictly one-shot.
        app.update();
        assert_eq!(app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.root, after_root);
    }

    #[test]
    fn zero_slots_mask_hides_worn_armour_until_restored_and_reset_pipboy_manager_rebuilds_body() {
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        let (mut app, _files) = player_refresh_fixture();
        app.init_resource::<nvf_play::pipboy::PipBoy>();

        let armor_id = *app
            .world()
            .resource::<PlayerBody>()
            .body
            .as_ref()
            .unwrap()
            .worn
            .iter()
            .find(|id| app.world().resource::<ActorWorld>().actors.armors.contains_key(id))
            .expect("fixture wears at least one armour piece");

        // Zeroing the live slot mask while Pip-Boy is closed omits the piece from rendered worn armour.
        app.world_mut()
            .resource_mut::<SimState>()
            .world
            .mutate_item_override(armor_id, |o| o.slots = Some(0));
        app.update();
        assert!(
            !app.world().resource::<PlayerBody>().body.as_ref().unwrap().worn.contains(&armor_id),
            "zeroed slot mask hides piece while closed"
        );

        // Restoring a non-zero slot mask brings the piece back immediately.
        app.world_mut()
            .resource_mut::<SimState>()
            .world
            .mutate_item_override(armor_id, |o| o.slots = Some(1 << 6));
        app.update();
        assert!(
            app.world().resource::<PlayerBody>().body.as_ref().unwrap().worn.contains(&armor_id),
            "restored slot mask renders piece again"
        );

        // During Phase::Lowering, zeroing the slot mask keeps the already-drawn piece until Phase::Down.
        app.world_mut().resource_mut::<nvf_play::pipboy::PipBoy>().phase = nvf_play::pipboy::Phase::Lowering;
        app.world_mut()
            .resource_mut::<SimState>()
            .world
            .mutate_item_override(armor_id, |o| o.slots = Some(0));
        app.update();
        assert!(
            app.world().resource::<PlayerBody>().body.as_ref().unwrap().worn.contains(&armor_id),
            "lowering dismissal keeps already-drawn piece visible"
        );

        // Once closed (Phase::Down), the zeroed piece is hidden.
        app.world_mut().resource_mut::<nvf_play::pipboy::PipBoy>().phase = nvf_play::pipboy::Phase::Down;
        app.update();
        assert!(
            !app.world().resource::<PlayerBody>().body.as_ref().unwrap().worn.contains(&armor_id),
            "closed phase hides zeroed piece"
        );

        // ResetPipboyManager triggers an immediate one-shot body rebuild.
        let before_root = app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.root;
        assert_eq!(
            app.world_mut()
                .resource_mut::<nvf_play::script::ScriptState>()
                .rt
                .as_mut()
                .unwrap()
                .game
                .run_query(
                    "Begin Function {}\nResetPipboyManager\nSetFunctionValue 1\nEnd",
                    RunCtx::default(),
                ),
            Ok(XVal::Num(1.0))
        );
        app.update();
        let after_root = app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.root;
        assert_ne!(after_root, before_root, "ResetPipboyManager rebuilds player body");
        app.update();
        assert_eq!(
            app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.root,
            after_root,
            "ResetPipboyManager rebuild is one-shot"
        );
    }

    #[test]
    fn refresh_anim_data_clears_player_rig_clips_and_variants_one_shot() {
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        let (mut app, _files) = player_refresh_fixture();
        // Seed cached clip & variant entries on the third-person rig.
        {
            let mut pb = app.world_mut().resource_mut::<PlayerBody>();
            let rig = &mut pb.body.as_mut().unwrap().third;
            rig.clips.insert(ClipKey::Idle(Stance::Stand, false, false), None);
            rig.variants.insert("test_up.kf".into(), None);
        }

        // Steady frame without RefreshAnimData leaves cached clips intact.
        app.update();
        {
            let pb = app.world().resource::<PlayerBody>();
            let rig = &pb.body.as_ref().unwrap().third;
            assert_eq!(rig.clips.len(), 1);
            assert_eq!(rig.variants.len(), 1);
        }

        // Script calls RefreshAnimData on PlayerREF.
        assert_eq!(
            app.world_mut()
                .resource_mut::<nvf_play::script::ScriptState>()
                .rt
                .as_mut()
                .unwrap()
                .game
                .run_query(
                    "Begin Function {}\nSetFunctionValue (RefreshAnimData)\nEnd",
                    RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() },
                ),
            Ok(XVal::Num(0.0))
        );

        // Next frame: apply_anim_overrides consumes the one-shot flag and clears caches.
        app.update();
        {
            let pb = app.world().resource::<PlayerBody>();
            let rig = &pb.body.as_ref().unwrap().third;
            assert!(rig.clips.is_empty(), "RefreshAnimData clears cached player clips");
            assert!(rig.variants.is_empty(), "RefreshAnimData clears cached player variants");
        }
        assert!(
            !app.world()
                .resource::<nvf_play::script::ScriptState>()
                .rt
                .as_ref()
                .unwrap()
                .game
                .anim_refresh_pending(FormId::PLAYER_REF)
        );

        // Re-populate cache and run another frame: must NOT clear again (one-shot).
        {
            let mut pb = app.world_mut().resource_mut::<PlayerBody>();
            let rig = &mut pb.body.as_mut().unwrap().third;
            rig.clips.insert(ClipKey::Idle(Stance::Stand, false, false), None);
        }
        app.update();
        assert_eq!(app.world().resource::<PlayerBody>().body.as_ref().unwrap().third.clips.len(), 1);
    }

    #[test]
    fn weapon_model_log_reports_shape_count_and_warns_when_zero() {
        let line = weapon_model_summary(View::First, r"meshes\weapons\1handpistol\32snubnose.nif", 8, 7, 15, Some(2));
        assert!(
            line.contains(r"player weapon model (First person): meshes\weapons\1handpistol\32snubnose.nif, 8 nodes, 7 shape(s), 15 named parts for the clips, 2 ProjectileNode node(s) down"),
            "{line}"
        );
        assert_eq!(weapon_zero_shapes_warning(View::First, r"meshes\weapons\1handpistol\32snubnose.nif", 7), None);

        let empty = weapon_model_summary(View::Third, r"meshes\weapons\empty.nif", 8, 0, 8, None);
        assert!(empty.contains("8 nodes, 0 shape(s), 8 named parts for the clips, no ProjectileNode"), "{empty}");
        assert_eq!(
            weapon_zero_shapes_warning(View::Third, r"meshes\weapons\empty.nif", 0).as_deref(),
            Some(r"player weapon model (Third person): meshes\weapons\empty.nif spawned 0 drawn shapes")
        );
    }

    /// Regression test for #3227: an upper-body mod outfit with one unnamed skinned shape
    /// and no arm partitions selects its arm/hand triangles by bone weights for the
    /// first-person arms rig, and splits them into an `arm: true` companion draw on the
    /// third-person body so `--first-person-body` hides the body's arms while keeping the
    /// torso visible when the weapon is up.
    #[test]
    fn unnamed_single_shape_outfit_draws_first_person_arms_and_hides_third_person_arms() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};
        use nvf_assets::actor::{mesh_indices_u32, PartShape};

        let mut cpu = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        cpu.insert_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![
                [0.0, 0.0, 100.0],
                [5.0, 0.0, 100.0],
                [2.5, 0.0, 110.0],
                [20.0, 0.0, 105.0],
                [30.0, 0.0, 100.0],
                [40.0, 0.0, 95.0],
            ],
        );
        let bones = vec!["Bip01 Spine2".to_string(), "Bip01 L UpperArm".to_string(), "Bip01 L Forearm".to_string()];
        cpu.insert_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(vec![[0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 0], [1, 2, 0, 0], [2, 0, 0, 0]]),
        );
        cpu.insert_attribute(
            Mesh::ATTRIBUTE_JOINT_WEIGHT,
            VertexAttributeValues::Float32x4(vec![[1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]]),
        );
        cpu.insert_indices(Indices::U32(vec![0, 1, 2, 3, 4, 5]));
        let shape = PartShape::skinned_cpu(None, Arc::new(cpu), bones, Vec::new());
        let part = Arc::new(PreparedPart { shapes: vec![shape], ..Default::default() });
        let skel = PreparedSkeleton {
            names: vec![None, Some("Bip01 Spine2".into()), Some("Bip01 L UpperArm".into()), Some("Bip01 L Forearm".into())],
            parents: vec![None, Some(0), Some(1), Some(2)],
            locals: vec![Transform::IDENTITY; 4],
            bind_world: vec![Affine3A::IDENTITY; 4],
            by_name: HashMap::from([
                ("Bip01 Spine2".into(), 1),
                ("Bip01 L UpperArm".into(), 2),
                ("Bip01 L Forearm".into(), 3),
            ]),
            bbx_half_width: None,
        };

        // First-person rig: extracts arm triangles by weights.
        let mut meshes = Assets::<Mesh>::default();
        let mut fp_use = PartUse {
            part: part.clone(),
            materials: Vec::new(),
            layers: Vec::new(),
            meshes: Vec::new(),
            hidden_shapes: Vec::new(),
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        };
        let prep = prepare_first_person_upper_body(&mut fp_use, true, &skel, &mut meshes);
        assert_eq!(prep.source, ArmsSource::ByWeights);
        assert_eq!(prep.kept, 1);
        assert!(prep.partition_cuts.is_empty());
        assert!(fp_use.hidden_indices.is_empty());
        let fp_mesh = meshes.get(fp_use.meshes[0].as_ref().expect("arm mesh handle")).expect("arm mesh");
        assert_eq!(mesh_indices_u32(fp_mesh), vec![3, 4, 5]);

        // Third-person rig with `--first-person-body` OFF: no mesh split and no extra draws.
        let mut tp_default_uses = vec![PartUse {
            part: part.clone(),
            materials: Vec::new(),
            layers: Vec::new(),
            meshes: Vec::new(),
            hidden_shapes: Vec::new(),
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        }];
        let mut hide_off = vec![vec![false]];
        let mut arms_off = vec![vec![false]];
        let mut part_index_off = vec![0usize];
        let (arm_shapes_off, extra_arm_part_off) = prepare_third_person_upper_body(false, &mut tp_default_uses, &mut hide_off, &mut arms_off, &[Some(Show::Arms)], &mut part_index_off, &mut meshes);
        assert!(arm_shapes_off.is_empty());
        assert_eq!(tp_default_uses.len(), 1, "default third-person build must not add companion draws");
        assert!(tp_default_uses[0].meshes.is_empty(), "default third-person build must not split meshes");
        assert_eq!(extra_arm_part_off, vec![false]);

        // Third-person rig with `--first-person-body` ON: splits torso (`arm: false`) from arms (`arm: true`).
        let mut tp_uses = vec![PartUse {
            part,
            materials: Vec::new(),
            layers: Vec::new(),
            meshes: Vec::new(),
            hidden_shapes: Vec::new(),
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        }];
        let mut hide = vec![vec![false]];
        let mut arms = vec![vec![false]];
        let mut part_index = vec![0usize];
        let (arm_shapes, extra_arm_part) = prepare_third_person_upper_body(true, &mut tp_uses, &mut hide, &mut arms, &[Some(Show::Arms)], &mut part_index, &mut meshes);
        assert!(arm_shapes.is_empty());
        assert_eq!(tp_uses.len(), 2, "companion arm PartUse created for mixed shape");
        assert_eq!(extra_arm_part, vec![false, true]);
        let torso_mesh = meshes.get(tp_uses[0].meshes[0].as_ref().expect("torso handle")).expect("torso mesh");
        let arm_mesh = meshes.get(tp_uses[1].meshes[0].as_ref().expect("arm handle")).expect("arm mesh");
        assert_eq!(mesh_indices_u32(torso_mesh), vec![0, 1, 2]);
        assert_eq!(mesh_indices_u32(arm_mesh), vec![3, 4, 5]);

        // With first-person-body on and weapon up, torso stays visible and third-person arms hide.
        let seen = Seen::upright(true, false, false);
        let torso_drawn = Drawn { entity: Entity::PLACEHOLDER, head: false, arm: false };
        let arm_drawn = Drawn { entity: Entity::PLACEHOLDER, head: false, arm: true };
        assert!(seen.part(&torso_drawn), "torso stays visible in first-person-body mode");
        assert!(!seen.part(&arm_drawn), "third-person body arms hide while first-person arms are up");
        assert!(Seen::upright(false, false, false).part(&arm_drawn), "third-person body arms return when holstered");
    }

    /// Regression test for #4176 review: `ArmsSource::ByName` keeps unnamed shapes drawn
    /// (hiding only named non-first-person shapes), matching pre-#3227 behaviour.
    #[test]
    fn partition_arms_keep_the_per_use_vertex_positions() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
        use nvf_assets::actor::PartShape;

        let mut original = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        original.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0]; 6]);
        original.insert_indices(Indices::U32(vec![0, 1, 2, 3, 4, 5]));
        let mut effective = original.clone();
        effective.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[1.0, 2.0, 3.0]; 6]);
        let mut meshes = Assets::<Mesh>::default();
        let mut shape = PartShape::skinned_cpu(None, Arc::new(original), Vec::new(), Vec::new());
        shape.partitions = Arc::new(vec![
            Partition { body_part: 3, cap: false, indices: vec![0, 1, 2] },
            Partition { body_part: 0, cap: false, indices: vec![3, 4, 5] },
        ]);
        let part = PartUse {
            part: Arc::new(PreparedPart { shapes: vec![shape], ..Default::default() }),
            materials: Vec::new(),
            layers: Vec::new(),
            meshes: vec![Some(meshes.add(effective))],
            hidden_shapes: Vec::new(),
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        };
        let (source, mut shapes) = select_upper_body_arms(&part, &meshes, false);
        assert_eq!(source, ArmsSource::ByPartition);
        let split = shapes.pop().flatten().unwrap();
        assert!(split.body.is_none());
        assert_eq!(split.arm.indices().unwrap().iter().collect::<Vec<_>>(), [0, 1, 2]);
        let Some(VertexAttributeValues::Float32x3(positions)) = split.arm.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("expected vertex positions") };
        assert_eq!(positions.as_slice(), &[[1.0, 2.0, 3.0]; 6]);
    }

    #[test]
    fn by_name_first_person_upper_body_preserves_unnamed_shapes() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};
        use nvf_assets::actor::PartShape;

        let make_cpu = || {
            let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
            m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0]; 3]);
            m.insert_indices(Indices::U32(vec![0, 1, 2]));
            Arc::new(m)
        };
        let shapes = vec![
            PartShape::skinned_cpu(Some("Arms:0".into()), make_cpu(), Vec::new(), Vec::new()),
            PartShape::skinned_cpu(Some("UpperBody:0".into()), make_cpu(), Vec::new(), Vec::new()),
            PartShape::skinned_cpu(None, make_cpu(), Vec::new(), Vec::new()),
        ];
        let part = Arc::new(PreparedPart { shapes, ..Default::default() });
        let skel = PreparedSkeleton::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut fp_use = PartUse {
            part,
            materials: Vec::new(),
            layers: Vec::new(),
            meshes: Vec::new(),
            hidden_shapes: Vec::new(),
            hidden_indices: Vec::new(),
            allow_partial_skin: false,
            by_ancestor: false,
            no_shadow: false,
        };
        let prep = prepare_first_person_upper_body(&mut fp_use, true, &skel, &mut meshes);
        assert_eq!(prep.source, ArmsSource::ByName);
        assert_eq!(prep.kept, 2, "Arms:0 and the unnamed shape stay drawn");
        assert!(prep.partition_cuts.is_empty());
        assert_eq!(fp_use.hidden_indices, vec![1], "only named non-first-person UpperBody:0 is hidden");
    }

    #[test]
    fn live_weapon_node_local_gates_on_script_edits_and_walks_inserted_or_moved_parents() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let weapon_root = world.spawn(Transform::IDENTITY).id();
        let holder = world.spawn((Transform::IDENTITY, ChildOf(weapon_root))).id();
        let plain_parent = world.spawn((Transform::from_translation(Vec3::new(0.0, -0.25, 0.06)), ChildOf(holder))).id();
        let sighting = world.spawn((Transform::from_translation(Vec3::new(-10.0, 7.5, 0.0)), ChildOf(plain_parent))).id();
        let unrelated = world.spawn(Transform::from_translation(Vec3::new(1.0, 2.0, 3.0))).id();

        // Untouched vanilla chain returns None when require_script_edit=true (keeps static animator path).
        let (unedited, missing) = world
            .run_system_once(move |parents: Query<&ChildOf>, transforms: Query<&mut Transform>, edited: ScriptEditedQuery| {
                (
                    live_weapon_node_local(weapon_root, sighting, &parents, &transforms, &edited, true),
                    live_weapon_node_local(weapon_root, unrelated, &parents, &transforms, &edited, false),
                )
            })
            .unwrap();
        assert!(unedited.is_none(), "untouched vanilla chain must defer to static animator path");
        assert!(missing.is_none(), "node outside weapon_root must return None");

        // Marking parent as InsertedNode enables live walk and includes parent offset.
        world.entity_mut(plain_parent).insert(crate::nif_mirror::InsertedNode);
        let inserted = world
            .run_system_once(move |parents: Query<&ChildOf>, transforms: Query<&mut Transform>, edited: ScriptEditedQuery| {
                live_weapon_node_local(weapon_root, sighting, &parents, &transforms, &edited, true)
            })
            .unwrap();
        let pos: Vec3 = inserted.expect("InsertedNode parent enables live walk").translation.into();
        assert!((pos - Vec3::new(-10.0, 7.25, 0.06)).length() < 1e-4, "expected inserted parent offset, got {pos:?}");

        // Replacing with ScriptTransformedNode (SetNifBlockTranslation/Rotation) also enables live walk.
        world.entity_mut(plain_parent).remove::<crate::nif_mirror::InsertedNode>();
        world.entity_mut(plain_parent).insert(crate::nif_mirror::ScriptTransformedNode);
        let moved = world
            .run_system_once(move |parents: Query<&ChildOf>, transforms: Query<&mut Transform>, edited: ScriptEditedQuery| {
                live_weapon_node_local(weapon_root, sighting, &parents, &transforms, &edited, true)
            })
            .unwrap();
        let pos_moved: Vec3 = moved.expect("ScriptTransformedNode parent enables live walk").translation.into();
        assert!((pos_moved - Vec3::new(-10.0, 7.25, 0.06)).length() < 1e-4, "expected moved parent offset, got {pos_moved:?}");
    }

    #[test]
    fn refresh_sighting_entity_handles_both_sighting_names_sighting2_and_clears_when_renamed_away() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let parent_bone = world.spawn((Name::new("WeaponParent"), Transform::IDENTITY)).id();
        let weapon_root = world.spawn((Name::new("Weapon"), Transform::IDENTITY, ChildOf(parent_bone))).id();
        let old_sight = world.spawn((Name::new("##SightingNode"), Transform::from_translation(Vec3::new(1.0, 2.0, 3.0)), ChildOf(weapon_root))).id();
        let alt_sight = world.spawn((Name::new("AltSightNode"), Transform::from_translation(Vec3::new(4.0, 5.0, 6.0)), ChildOf(weapon_root))).id();
        let second_sight = world.spawn((Name::new("##SightingNode2"), Transform::from_translation(Vec3::new(7.0, 8.0, 9.0)), ChildOf(weapon_root))).id();
        let third_root = world.spawn(Transform::IDENTITY).id();

        let mk_rig = |root: Entity, nodes: Vec<Entity>, parents: Vec<Option<usize>>| (root, crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0, base: FormId::PLAYER_BASE.0, body: FormId::PLAYER_BASE.0,
            skeleton: String::new(), skel: Arc::new(PreparedSkeleton { parents, ..Default::default() }), nodes, base_scale: 1.0,
        });
        let mut pb = PlayerBody::synthetic_script_models(
            mk_rig(third_root, vec![third_root], vec![None]),
            Some(mk_rig(parent_bone, vec![parent_bone, weapon_root], vec![None, Some(0)])),
        );
        {
            let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
            rig.weapon_parent = Some(0);
            rig.weapon_node = Some(1);
            rig.animator.locals = vec![Transform::IDENTITY, Transform::IDENTITY];
            // Base weapon lacks a static sighting path; only live sighting_entity is resolved.
            rig.sighting = None;
            rig.sighting_entity = None;
            rig.sighting2 = None;
            rig.sighting2_entity = None;
        }
        world.insert_resource(pb);

        // Initial refresh discovers `##SightingNode` and `##SightingNode2`.
        let (ent1, ent2_init, pt1) = world
            .run_system_once(
                |mut pb: ResMut<PlayerBody>,
                 nodes: Query<(Option<&Name>, Option<&Children>)>,
                 parents: Query<&ChildOf>,
                 transforms: Query<&mut Transform>,
                 edited: ScriptEditedQuery| {
                    let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                    rig.refresh_sighting_entity(&nodes);
                    (rig.sighting_entity, rig.sighting2_entity, rig.sight_point((&parents, &transforms, &edited)))
                },
            )
            .unwrap();
        assert_eq!(ent1, Some(old_sight));
        assert_eq!(ent2_init, Some(second_sight));
        let (pos1, _, iron1) = pt1.expect("live sighting_entity resolves without static path");
        assert!(iron1);
        assert!((pos1 - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-4, "got {pos1:?}");

        // Rename `old_sight` away and rename `alt_sight` to `SightingNode` (second name in SIGHTING_NODES).
        world.entity_mut(old_sight).insert(Name::new("OldSightNode"));
        world.entity_mut(alt_sight).insert(Name::new("SightingNode"));
        let (ent_alt, pt_alt) = world
            .run_system_once(
                |mut pb: ResMut<PlayerBody>,
                 nodes: Query<(Option<&Name>, Option<&Children>)>,
                 parents: Query<&ChildOf>,
                 transforms: Query<&mut Transform>,
                 edited: ScriptEditedQuery| {
                    let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                    rig.refresh_sighting_entity(&nodes);
                    (rig.sighting_entity, rig.sight_point((&parents, &transforms, &edited)))
                },
            )
            .unwrap();
        assert_eq!(ent_alt, Some(alt_sight), "must match SightingNode from SIGHTING_NODES");
        let (pos2, _, iron2) = pt_alt.expect("renamed SightingNode resolves");
        assert!(iron2);
        assert!((pos2 - Vec3::new(4.0, 5.0, 6.0)).length() < 1e-4, "got {pos2:?}");

        // Rename both sighting nodes away: both cached entities must be cleared to None.
        world.entity_mut(alt_sight).insert(Name::new("GoneSightNode"));
        world.entity_mut(second_sight).insert(Name::new("GoneSightNode2"));
        let (cleared1, cleared2, pt_none) = world
            .run_system_once(
                |mut pb: ResMut<PlayerBody>,
                 nodes: Query<(Option<&Name>, Option<&Children>)>,
                 parents: Query<&ChildOf>,
                 transforms: Query<&mut Transform>,
                 edited: ScriptEditedQuery| {
                    let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                    rig.refresh_sighting_entity(&nodes);
                    (rig.sighting_entity, rig.sighting2_entity, rig.sight_point((&parents, &transforms, &edited)))
                },
            )
            .unwrap();
        assert_eq!(cleared1, None, "sighting_entity must clear when renamed away");
        assert_eq!(cleared2, None, "sighting2_entity must clear when renamed away");
        assert!(pt_none.is_none());
    }

    #[test]
    fn refresh_sighting_entity_clears_stale_static_path_on_rename_swap_and_rename_away() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let parent_bone = world.spawn((Name::new("WeaponParent"), Transform::IDENTITY)).id();
        let weapon_root = world.spawn((Name::new("Weapon"), Transform::IDENTITY, ChildOf(parent_bone))).id();
        let old_sight = world.spawn((Name::new("##SightingNode"), Transform::from_translation(Vec3::new(1.0, 2.0, 3.0)), ChildOf(weapon_root))).id();
        let alt_sight = world.spawn((Name::new("AltSight"), Transform::from_translation(Vec3::new(4.0, 5.0, 6.0)), ChildOf(weapon_root))).id();
        let old_sight2 = world.spawn((Name::new("##SightingNode2"), Transform::from_translation(Vec3::new(7.0, 8.0, 9.0)), ChildOf(weapon_root))).id();
        let third_root = world.spawn(Transform::IDENTITY).id();

        let mk_rig = |root: Entity, nodes: Vec<Entity>, parents: Vec<Option<usize>>| (root, crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0, base: FormId::PLAYER_BASE.0, body: FormId::PLAYER_BASE.0,
            skeleton: String::new(), skel: Arc::new(PreparedSkeleton { parents, ..Default::default() }), nodes, base_scale: 1.0,
        });
        let mut pb = PlayerBody::synthetic_script_models(
            mk_rig(third_root, vec![third_root], vec![None]),
            Some(mk_rig(parent_bone, vec![parent_bone, weapon_root], vec![None, Some(0)])),
        );
        {
            let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
            rig.weapon_parent = Some(0);
            rig.weapon_node = Some(1);
            rig.animator.locals = vec![Transform::IDENTITY, Transform::IDENTITY];
            // Start with static sighting paths populated (as `ensure_body` does for vanilla weapons).
            rig.sighting = Some(vec![(None, Transform::from_translation(Vec3::new(1.0, 2.0, 3.0)))]);
            rig.sighting_entity = Some(old_sight);
            rig.sighting2 = Some(vec![(None, Transform::from_translation(Vec3::new(7.0, 8.0, 9.0)))]);
            rig.sighting2_entity = Some(old_sight2);
        }
        world.insert_resource(pb);

        // 1. Rename-swap WITHOUT InsertedNode / ScriptTransformedNode:
        //    old_sight -> "OldSight", alt_sight -> "##SightingNode".
        //    Stale static `rig.sighting` must clear so `sight_point` resolves `alt_sight`'s
        //    live transform rather than falling back to the old static path (1, 2, 3).
        world.entity_mut(old_sight).insert(Name::new("OldSight"));
        world.entity_mut(alt_sight).insert(Name::new("##SightingNode"));
        let (static_after_swap, ent_after_swap, pt_swap) = world
            .run_system_once(
                |mut pb: ResMut<PlayerBody>,
                 nodes: Query<(Option<&Name>, Option<&Children>)>,
                 parents: Query<&ChildOf>,
                 transforms: Query<&mut Transform>,
                 edited: ScriptEditedQuery| {
                    let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                    rig.refresh_sighting_entity_gated(&nodes, false);
                    (rig.sighting.is_some(), rig.sighting_entity, rig.sight_point((&parents, &transforms, &edited)))
                },
            )
            .unwrap();
        assert!(!static_after_swap, "stale static sighting path must clear on rename-swap");
        assert_eq!(ent_after_swap, Some(alt_sight));
        let (pos_swap, _, iron_swap) = pt_swap.expect("rename-swapped sighting node must resolve");
        assert!(iron_swap);
        assert!((pos_swap - Vec3::new(4.0, 5.0, 6.0)).length() < 1e-4, "expected alt_sight (4,5,6), got {pos_swap:?}");

        // 2. Rename-away with NO replacement (and rename old_sight2 away too):
        //    both static paths and cached entities must become None, and `sight_point` returns None.
        world.entity_mut(alt_sight).insert(Name::new("OldSight2"));
        world.entity_mut(old_sight2).insert(Name::new("OldSecondSight"));
        let (has_s1, ent1, has_s2, ent2, pt_gone) = world
            .run_system_once(
                |mut pb: ResMut<PlayerBody>,
                 nodes: Query<(Option<&Name>, Option<&Children>)>,
                 parents: Query<&ChildOf>,
                 transforms: Query<&mut Transform>,
                 edited: ScriptEditedQuery| {
                    let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                    rig.refresh_sighting_entity_gated(&nodes, false);
                    (
                        rig.sighting.is_some(),
                        rig.sighting_entity,
                        rig.sighting2.is_some(),
                        rig.sighting2_entity,
                        rig.sight_point((&parents, &transforms, &edited)),
                    )
                },
            )
            .unwrap();
        assert!(!has_s1, "rig.sighting must clear on rename-away");
        assert_eq!(ent1, None, "rig.sighting_entity must clear on rename-away");
        assert!(!has_s2, "rig.sighting2 must clear on rename-away");
        assert_eq!(ent2, None, "rig.sighting2_entity must clear on rename-away");
        assert!(pt_gone.is_none(), "sight_point must return None after rename-away");

        // 3. Steady-frame gating: with `sighting_entity == None` and `rescan_missing == false`,
        //    no subtree DFS runs even if a node exists; passing `rescan_missing == true` discovers it.
        world.entity_mut(alt_sight).insert(Name::new("##SightingNode"));
        let (gated_ent, rescanned_ent) = world
            .run_system_once(
                |mut pb: ResMut<PlayerBody>, nodes: Query<(Option<&Name>, Option<&Children>)>| {
                    let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                    rig.refresh_sighting_entity_gated(&nodes, false);
                    let gated = rig.sighting_entity;
                    rig.refresh_sighting_entity_gated(&nodes, true);
                    (gated, rig.sighting_entity)
                },
            )
            .unwrap();
        assert_eq!(gated_ent, None, "steady frame (rescan_missing=false) must not walk subtree");
        assert_eq!(rescanned_ent, Some(alt_sight), "dirty frame (rescan_missing=true) discovers new sighting node");
    }

    /// #8381: in first person the weapon's "Don't Use 1st Person IS Animations" flag
    /// decides, not the sighting node; the third-person body always aims down the sights.
    #[test]
    fn sights_clips_follow_the_first_person_is_flag_not_the_sighting_node() {
        // (weapon, flag, sighting node, first person plays the down-the-sights clips)
        let cases = [
            ("Plasma Pistol 00004343", false, false, true),
            ("Plasma Defender 00090727", false, true, true),
            ("Laser Rifle 00004336, Laser Pistol 00004335", true, false, false),
            ("a flagged gun given sights by a mod or a script [design]", true, true, true),
        ];
        for (name, flag, node, first) in cases {
            assert_eq!(plays_sights_clips(View::First, true, flag, node), first, "{name}: first person aimed");
            assert!(plays_sights_clips(View::Third, true, flag, node), "{name}: third person aimed");
            for view in [View::First, View::Third] {
                assert!(!plays_sights_clips(view, false, flag, node), "{name}: {view:?} not aimed keeps the hip clips");
            }
        }
    }

    #[test]
    fn sights_clips_tracks_live_sighting_entity_after_rename_swap_and_attachment() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let parent_bone = world.spawn((Name::new("WeaponParent"), Transform::IDENTITY)).id();
        let weapon_root = world.spawn((Name::new("Weapon"), Transform::IDENTITY, ChildOf(parent_bone))).id();
        let old_sight = world.spawn((Name::new("##SightingNode"), Transform::IDENTITY, ChildOf(weapon_root))).id();
        let alt_sight = world.spawn((Name::new("NewIS"), Transform::IDENTITY, ChildOf(weapon_root))).id();
        let third_root = world.spawn(Transform::IDENTITY).id();

        let mk_rig = |root: Entity, nodes: Vec<Entity>, parents: Vec<Option<usize>>| (root, crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0, base: FormId::PLAYER_BASE.0, body: FormId::PLAYER_BASE.0,
            skeleton: String::new(), skel: Arc::new(PreparedSkeleton { parents, ..Default::default() }), nodes, base_scale: 1.0,
        });
        let mut pb = PlayerBody::synthetic_script_models(
            mk_rig(third_root, vec![third_root], vec![None]),
            Some(mk_rig(parent_bone, vec![parent_bone, weapon_root], vec![None, Some(0)])),
        );
        {
            let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
            rig.weapon_parent = Some(0);
            rig.weapon_node = Some(1);
            rig.animator.locals = vec![Transform::IDENTITY, Transform::IDENTITY];
            // The Laser Rifle has "Don't Use 1st Person IS Animations": only a sighting node
            // brings the down-the-sights clips (`plays_sights_clips`, #8381).
            rig.no_first_person_is = true;
            // 1. Vanilla scoped weapon with static ##SightingNode: down-the-sights clips on.
            rig.sighting = Some(vec![(None, Transform::IDENTITY)]);
            rig.sighting_entity = Some(old_sight);
            assert!(rig.sights_clips(true));
            assert!(!rig.sights_clips(false));
        }
        world.insert_resource(pb);

        // 2. Rename-swap (`##SightingNode -> OldIS`, `NewIS -> ##SightingNode`) clears stale
        //    static `rig.sighting` while resolving live `rig.sighting_entity = Some(alt_sight)`.
        //    `sights_clips(true)` must stay true so 1st person stays in AimIS/AttackIS clips.
        world.entity_mut(old_sight).insert(Name::new("OldIS"));
        world.entity_mut(alt_sight).insert(Name::new("##SightingNode"));
        let (static_after_swap, entity_after_swap, clips_after_swap) = world
            .run_system_once(|mut pb: ResMut<PlayerBody>, nodes: Query<(Option<&Name>, Option<&Children>)>| {
                let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                rig.refresh_sighting_entity_gated(&nodes, true);
                (rig.sighting.is_some(), rig.sighting_entity, rig.sights_clips(true))
            })
            .unwrap();
        assert!(!static_after_swap);
        assert_eq!(entity_after_swap, Some(alt_sight));
        assert!(clips_after_swap, "live renamed sighting_entity must keep sights_clips enabled");

        // 3. Weapon without any sighting node (e.g. unmodded Laser Rifle): sights_clips stays false.
        world.entity_mut(alt_sight).insert(Name::new("NewIS"));
        let (entity_none, clips_none) = world
            .run_system_once(|mut pb: ResMut<PlayerBody>, nodes: Query<(Option<&Name>, Option<&Children>)>| {
                let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                rig.refresh_sighting_entity_gated(&nodes, true);
                (rig.sighting_entity, rig.sights_clips(true))
            })
            .unwrap();
        assert_eq!(entity_none, None);
        assert!(!clips_none, "weapon without static or live sighting node must keep hip clips");

        // 4. Weapon lacking static sighting node gains a live ##SightingNode (e.g. attached lens):
        //    sights_clips becomes true once discovered on the dirty rescan.
        world.entity_mut(alt_sight).insert(Name::new("##SightingNode"));
        let (entity_gained, clips_gained) = world
            .run_system_once(|mut pb: ResMut<PlayerBody>, nodes: Query<(Option<&Name>, Option<&Children>)>| {
                let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
                rig.refresh_sighting_entity_gated(&nodes, true);
                (rig.sighting_entity, rig.sights_clips(true))
            })
            .unwrap();
        assert_eq!(entity_gained, Some(alt_sight));
        assert!(clips_gained, "live attached sighting_entity on weapon without static sighting node must enable sights_clips");
    }

    #[test]
    fn sights_can_honors_runtime_sight_fov_override_and_live_sighting_entity() {
        let weapon = FormId(0x0000_0801);
        let mut world = World::new();
        let parent_bone = world.spawn((Name::new("WeaponParent"), Transform::IDENTITY)).id();
        let weapon_root = world.spawn((Name::new("Weapon"), Transform::IDENTITY, ChildOf(parent_bone))).id();
        let live_sight = world.spawn((Name::new("##SightingNode"), Transform::IDENTITY, ChildOf(weapon_root))).id();
        let third_root = world.spawn(Transform::IDENTITY).id();

        let mk_rig = |root: Entity, nodes: Vec<Entity>, parents: Vec<Option<usize>>| (root, crate::limbs::ActorRig {
            reference: FormId::PLAYER_REF.0, base: FormId::PLAYER_BASE.0, body: FormId::PLAYER_BASE.0,
            skeleton: String::new(), skel: Arc::new(PreparedSkeleton { parents, ..Default::default() }), nodes, base_scale: 1.0,
        });
        let mut pb = PlayerBody::synthetic_script_models(
            mk_rig(third_root, vec![third_root], vec![None]),
            Some(mk_rig(parent_bone, vec![parent_bone, weapon_root], vec![None, Some(0)])),
        );
        let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
        rig.sighting = None;
        rig.sighting_entity = Some(live_sight);

        // Minimal synthetic plugin defining WEAP `TestOpticGun` (0x00000801).
        let sub = |tag: &[u8; 4], body: &[u8]| {
            let mut v = Vec::with_capacity(6 + body.len());
            v.extend_from_slice(tag);
            v.extend_from_slice(&(body.len() as u16).to_le_bytes());
            v.extend_from_slice(body);
            v
        };
        let rec = |tag: &[u8; 4], id: u32, body: &[u8]| {
            let mut v = Vec::with_capacity(24 + body.len());
            v.extend_from_slice(tag);
            v.extend_from_slice(&(body.len() as u32).to_le_bytes());
            v.extend_from_slice(&0u32.to_le_bytes());
            v.extend_from_slice(&id.to_le_bytes());
            v.extend_from_slice(&0u64.to_le_bytes());
            v.extend_from_slice(body);
            v
        };
        let grup = |label: &[u8; 4], body: &[u8]| {
            let mut v = Vec::with_capacity(24 + body.len());
            v.extend_from_slice(b"GRUP");
            v.extend_from_slice(&((24 + body.len()) as u32).to_le_bytes());
            v.extend_from_slice(label);
            v.extend_from_slice(&0u32.to_le_bytes());
            v.extend_from_slice(&0u64.to_le_bytes());
            v.extend_from_slice(body);
            v
        };
        let mut raw = Vec::new();
        raw.extend(rec(b"TES4", 0, &sub(b"HEDR", &[0u8; 12])));
        raw.extend(grup(b"WEAP", &rec(b"WEAP", weapon.0, &sub(b"EDID", b"TestOpticGun\0"))));
        let plugin = fnv_esm::Plugin::parse(&raw, "TestOpticGun.esp".into()).unwrap();

        let mut script = nvf_play::script::ScriptState::over_plugins(&[plugin]);
        let game = &mut script.rt.as_mut().unwrap().game;

        // 1. Weapon with base ESM sight_fov == 0.0 (disabled) gains a runtime SetSightFOV override.
        let combat_zero = nvf_play::combat::Combat::for_test_sighted_gun(weapon, 0.0);
        game.run_query(
            "Begin Function {}\nSetSightFOV 45 TestOpticGun\nEnd\n",
            fnv_game::game::RunCtx::default(),
        )
        .unwrap();
        assert_eq!(game.weapon_sight_fov_override(weapon), Some(45.0));

        assert!(
            !can_use_true_sights(false, false, false, false, Some(&combat_zero), None, false, false, true, Some(rig)),
            "without Game override lookup, base sight_fov == 0.0 stays disabled"
        );
        assert!(
            can_use_true_sights(false, false, false, false, Some(&combat_zero), Some(game), false, false, true, Some(rig)),
            "runtime SetSightFOV override > 0.0 must enable true iron sights with live sighting_entity"
        );

        // 2. Weapon with base ESM sight_fov == 60.0 overridden down to 0.0 disables true iron sights.
        let combat_base = nvf_play::combat::Combat::for_test_sighted_gun(weapon, 60.0);
        game.run_query(
            "Begin Function {}\nSetSightFOV 0 TestOpticGun\nEnd\n",
            fnv_game::game::RunCtx::default(),
        )
        .unwrap();
        assert_eq!(game.weapon_sight_fov_override(weapon), Some(0.0));
        assert!(
            !can_use_true_sights(false, false, false, false, Some(&combat_base), Some(game), false, false, true, Some(rig)),
            "runtime SetSightFOV override == 0.0 must disable true iron sights"
        );

        // 3. Unmodded weapon with no static sighting path and no live sighting_entity stays disabled.
        game.run_query(
            "Begin Function {}\nSetSightFOV 60 TestOpticGun\nEnd\n",
            fnv_game::game::RunCtx::default(),
        )
        .unwrap();
        rig.sighting_entity = None;
        assert!(
            !can_use_true_sights(false, false, false, false, Some(&combat_base), Some(game), false, false, true, Some(rig)),
            "weapon without static or live sighting node must keep true iron sights off"
        );
    }

    #[test]
    fn empty_scope_overlay_keeps_first_person_rig_visible() {
        let on_2d = nvf_play::aim_zoom::Scope { on: true, lens_3d: false, ..default() };
        let on_3d = nvf_play::aim_zoom::Scope { on: true, lens_3d: true, ..default() };
        let mut empty = crate::scope_view::ScopeCompositeTargets::default();
        empty.empty_model = true;
        assert!(should_suppress_first_person(Some(&on_2d), None));
        assert!(!should_suppress_first_person(Some(&on_3d), None));
        assert!(!should_suppress_first_person(Some(&on_2d), Some(&empty)));
    }

    #[test]
    fn codemod_body_visibility_mask_hides_and_restores_rigs() {
        let mut world = World::new();
        let third_root = world.spawn(Visibility::Inherited).id();
        let first_root = world.spawn(Visibility::Inherited).id();
        let skel = Arc::new(PreparedSkeleton::default());
        let make_rig = |root: Entity, view: View, shown: Option<bool>| Rig {
            view, root, lens: None, folder: String::new(), skeleton: String::new(),
            animator: Animator::new(skel.clone(), vec![root], None),
            clips: HashMap::new(), clip_info_by_path: HashMap::new(), variants: HashMap::new(), overrides: Arc::default(), active_clip: None, pipboy_clip: None, head: None,
            eye_local: Vec3::ZERO, looking: None, camera: None, script_turn: None, posed_root: None,
            script_used: None, translate: None, weapon_node: None, weapon_parent: None, holstered_weapon: None, furniture_logged: None, idle_weapon_logged: None, attached: None,
            weapon_model: None, weapon_emitter: None, weapon_materials: None, weapon_parts: Vec::new(), idle_logged: false, crouch_kept: false,
            sights_turned: None, muzzle: None, muzzle_entity: None, casing: None, casing_entity: None,
            sighting: None, sighting_entity: None, scope_eye: None, use_lens: false, no_first_person_is: false, sight_relief: None, sights_line: SightsLine::default(), drawn: Vec::new(),
            spawned_forms: Vec::new(), shown, seen: None, furniture: None, furniture_over: None,
            since_attack: f32::INFINITY, attack_loop: None, wound_up: None, wound_hit: None,
            sighting2: None, sighting2_entity: None, attack_eject: None, ejected: false, carry: None,
        };
        let pb = PlayerBody {
            body: Some(Body {
                worn: Vec::new(), biped_models: Default::default(), look: None, change: fnv_actor::Change::default(),
                first_person_body: false, female: false, scale: 1.0,
                third: make_rig(third_root, View::Third, None),
                first: Some(make_rig(first_root, View::First, Some(true))),
                first_addons: Vec::new(),
            }),
            ..Default::default()
        };
        world.insert_resource(pb);
        let mut cam = nvf_play::codemod_p2b::CameraLayerState::default();
        cam.set_layer(
            "mod_a",
            "cutscene",
            nvf_play::codemod_p2b::CameraLayerSpec {
                priority: 10,
                weight: 1.0,
                body_visibility: nvf_play::codemod_p2b::BodyVisibility::HideThirdPerson,
                ..default()
            },
        );
        world.insert_resource(cam);

        let mut schedule = Schedule::default();
        schedule.add_systems(sync_codemod_body_visibility_mask);
        schedule.run(&mut world);
        assert_eq!(*world.get::<Visibility>(third_root).unwrap(), Visibility::Hidden);
        assert_eq!(*world.get::<Visibility>(first_root).unwrap(), Visibility::Inherited);

        // Escalate to HideAll -> both roots hidden.
        world.resource_mut::<nvf_play::codemod_p2b::CameraLayerState>().set_layer(
            "mod_a",
            "cutscene",
            nvf_play::codemod_p2b::CameraLayerSpec {
                priority: 10,
                weight: 1.0,
                body_visibility: nvf_play::codemod_p2b::BodyVisibility::HideAll,
                ..default()
            },
        );
        schedule.run(&mut world);
        assert_eq!(*world.get::<Visibility>(third_root).unwrap(), Visibility::Hidden);
        assert_eq!(*world.get::<Visibility>(first_root).unwrap(), Visibility::Hidden);

        // Clear layer -> both restore cleanly.
        world
            .resource_mut::<nvf_play::codemod_p2b::CameraLayerState>()
            .clear_layer("mod_a", "cutscene");
        schedule.run(&mut world);
        assert_eq!(*world.get::<Visibility>(third_root).unwrap(), Visibility::Inherited);
        assert_eq!(*world.get::<Visibility>(first_root).unwrap(), Visibility::Inherited);
    }

    #[test]
    fn sight_point_uses_weapon_root_barrel_axis_when_sighting_node_has_rotated_parent() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let parent_bone = world.spawn((Name::new("WeaponParent"), Transform::IDENTITY)).id();
        let weapon_root = world.spawn((Name::new("Weapon"), Transform::IDENTITY, ChildOf(parent_bone))).id();
        let helper_group = world.spawn((Name::new("##AnimGroup"), Transform::IDENTITY, ChildOf(weapon_root))).id();
        let helper_control = world
            .spawn((
                Name::new("##SightControl"),
                Transform::from_translation(Vec3::new(0.0, 0.5, 0.0)).with_rotation(Quat::from_rotation_z(0.25)),
                ChildOf(helper_group),
            ))
            .id();
        let sighting = world
            .spawn((
                Name::new("##SightingNode"),
                Transform::from_translation(Vec3::new(-12.0, 8.0, 0.0)),
                ChildOf(helper_control),
            ))
            .id();
        let third_root = world.spawn(Transform::IDENTITY).id();

        let weapon_rot = Quat::from_rotation_y(0.15);
        let skel_locals = vec![Transform::IDENTITY, Transform::from_rotation(weapon_rot)];
        let mk_rig = |root: Entity, nodes: Vec<Entity>, parents: Vec<Option<usize>>, locals: Vec<Transform>| {
            (
                root,
                crate::limbs::ActorRig {
                    reference: FormId::PLAYER_REF.0,
                    base: FormId::PLAYER_BASE.0,
                    body: FormId::PLAYER_BASE.0,
                    skeleton: String::new(),
                    skel: Arc::new(PreparedSkeleton { parents, locals, ..Default::default() }),
                    nodes,
                    base_scale: 1.0,
                },
            )
        };
        let mut pb = PlayerBody::synthetic_script_models(
            mk_rig(third_root, vec![third_root], vec![None], vec![Transform::IDENTITY]),
            Some(mk_rig(parent_bone, vec![parent_bone, weapon_root], vec![None, Some(0)], skel_locals)),
        );
        let expected_barrel;
        let expected_animated_sight;
        {
            let rig = pb.body.as_mut().unwrap().first.as_mut().unwrap();
            rig.weapon_parent = Some(0);
            rig.weapon_node = Some(1);
            // Skeleton locals [0, 1] followed by 3 extra nodes: helper_group (0), helper_control (1), sighting (2).
            let helper_anim = Transform::from_translation(Vec3::new(0.2, 0.5, -0.1)).with_rotation(Quat::from_rotation_z(0.25));
            let sight_bind = Transform::from_translation(Vec3::new(-12.0, 8.0, 0.0));
            rig.animator.locals = vec![
                Transform::IDENTITY,
                Transform::from_rotation(weapon_rot),
                Transform::IDENTITY,
                helper_anim,
                sight_bind,
            ];
            rig.sighting = Some(vec![
                (Some(0), Transform::IDENTITY),
                (Some(1), Transform::IDENTITY),
                (Some(2), sight_bind),
            ]);
            rig.sighting_entity = Some(sighting);
            expected_barrel = weapon_rot * Vec3::X;
            expected_animated_sight = (affine(Transform::from_rotation(weapon_rot)) * affine(helper_anim) * affine(sight_bind)).translation;
        }
        world.insert_resource(pb);

        // 1. Static/animated path (no script edit markers): barrel must match weapon root +X,
        //    not the rotated intermediate helper node, while sight includes helper animation.
        let pt_anim = world
            .run_system_once(
                |pb: Res<PlayerBody>, parents: Query<&ChildOf>, transforms: Query<&mut Transform>, edited: ScriptEditedQuery| {
                    let rig = pb.body.as_ref().unwrap().first.as_ref().unwrap();
                    rig.sight_point((&parents, &transforms, &edited))
                },
            )
            .unwrap();
        let (pos_anim, barrel_anim, iron_anim) = pt_anim.expect("nested sighting path resolves");
        assert!(iron_anim);
        assert!(
            (barrel_anim - expected_barrel).length() < 1e-5,
            "barrel axis must come from weapon root (+X={expected_barrel:?}), got {barrel_anim:?}"
        );
        assert!(
            (pos_anim - Vec3::from(expected_animated_sight)).length() < 1e-5,
            "sight position must reflect animated intermediate parent ({expected_animated_sight:?}), got {pos_anim:?}"
        );

        // 2. Script-edited live walk on the same nested path: barrel still comes from weapon root,
        //    while sight reflects live ECS transforms along the parent chain.
        world.entity_mut(helper_control).insert((
            crate::nif_mirror::ScriptTransformedNode,
            Transform::from_translation(Vec3::new(0.0, 1.0, 0.25)).with_rotation(Quat::from_rotation_z(-0.4)),
        ));
        let pt_live = world
            .run_system_once(
                |pb: Res<PlayerBody>, parents: Query<&ChildOf>, transforms: Query<&mut Transform>, edited: ScriptEditedQuery| {
                    let rig = pb.body.as_ref().unwrap().first.as_ref().unwrap();
                    rig.sight_point((&parents, &transforms, &edited))
                },
            )
            .unwrap();
        let live_ctrl = Transform::from_translation(Vec3::new(0.0, 1.0, 0.25)).with_rotation(Quat::from_rotation_z(-0.4));
        let sight_bind = Transform::from_translation(Vec3::new(-12.0, 8.0, 0.0));
        let expected_live_sight: Vec3 = (affine(Transform::from_rotation(weapon_rot)) * affine(live_ctrl) * affine(sight_bind)).translation.into();
        let (pos_live, barrel_live, iron_live) = pt_live.expect("script-edited nested sighting path resolves");
        assert!(iron_live);
        assert!(
            (barrel_live - expected_barrel).length() < 1e-5,
            "live-walk barrel axis must still come from weapon root (+X={expected_barrel:?}), got {barrel_live:?}"
        );
        assert!(
            (pos_live - expected_live_sight).length() < 1e-5,
            "live sight position must reflect ScriptTransformedNode parent ({expected_live_sight:?}), got {pos_live:?}"
        );
    }
}

#[cfg(test)]
#[path = "movement_camera_tests.rs"]
mod movement_camera_tests;

#[cfg(test)]
mod sequence_consumer_tests;

#[cfg(test)]
#[path="player_body/arm_gesture_tests.rs"]
mod arm_gesture_tests;
