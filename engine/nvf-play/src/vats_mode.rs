//! VATS mode (docs/design/vats-mode.md): NVForever's own VATS, a Dead Eye-style slow-time
//! mark and fire, not the original's [design: combat is not a parity target].
//!
//! - **Enter** (§3): V (`Control::Vats`) with a gun in hand, not reloading or jammed, a
//!   round loaded and the AP for a shot. With the weapon away V draws it first and enters
//!   once it is out.
//! - **Marking** (§6, §7): the clock runs at [`MARK_SCALE`] (eased in over the swipe,
//!   [`time_scale_at`]); left click (Use) marks the actor under the crosshair, on the body
//!   part the crosshair's ray strikes; each mark reserves the shot's AP
//!   (`fnv_combat::vats::MarkQueue`: no more marks than the AP left and the rounds loaded,
//!   or loaded by a reload from the spare rounds, allow). A tap of right click (Block, let go within [`UNMARK_TAP`] real seconds)
//!   takes the last mark back, or with none ends the mode; held, it aims down the sights
//!   (§11.5); V again ends it; E (Activate) fires.
//! - **Firing** (§9): the clock runs at [`FIRE_SCALE`] (half speed); every
//!   [`SHOT_INTERVAL`] of game time the next mark in
//!   order: the view snaps to it, the hit is rolled on the mark's chance (§17) and
//!   `crate::combat` fires one shot straight at it, or wide of it on a miss
//!   ([`VatsMode::take_shot`]: no spread, no recoil, no jam, whatever the weapon's
//!   cooldown), and its AP is spent. A gun's magazine short of the next shot reloads
//!   from the spare rounds while the queue waits, or ends the queue with none to load
//!   ([`VatsMode::magazine_holds`], #6480). [`AFTER_LAST`] after the last shot the mode is off
//!   and the clock is back at 1. In first person the player's own aim stays (a scope
//!   stays up); in third person a gun with sights is raised for a mark farther than 20 m
//!   and fired from the hip nearer, as the NPCs do (`crate::combat::aims_down_sights`).
//! - **The look** (§5): the swipe, the amber grade and its fading out are four numbers
//!   ([`VatsMode::look`]) the renderer's image-space pass draws (nvforever
//!   `imagespace.rs`); the marks' "x"s are drawn here ([`draw_marks`]).
//! - **Hit chance** (§17): each mark's chance to hit (`fnv_combat::vats::raw_chance`,
//!   `final_chance`: the part's BPTD To Hit Chance, the weapon's skill, the spread at the
//!   mark's distance, the player's to-hit perks, Concentrated Fire, the 95 % cap) is worked
//!   out again every frame and drawn as "NN%" beside its "x" ([`draw_labels`]).
//!   Before marking, the actor under or nearest the crosshair shows every body part's
//!   chance on the part, the same work as a mark's ([`spot_on`]), the part under the
//!   crosshair bracketed and brighter ([`draw_previews`], §17.5).
//! - **Helpers and AP perks** (§18): with Mysterious Stranger or Miss Fortune, a mark's
//!   attack may bring the helper beside the player, who fires one shot of their own
//!   weapon at the mark (an `ActorFire`) and fades away; Friendly Help doubles the odds.
//!   Grim Reaper's Sprint gives AP back after a sequence that killed; Nerves of Steel
//!   speeds the AP's regeneration.
//! - **Sounds** (§10): the base game's `UIVATS*` SOUN records and `UIMenuCancel`, found by Editor ID.
//! - **AP** (§7.2): reserved while marking (the HUD's bar shows what is left after the
//!   reservations, [`VatsMode::reserved`]), spent per shot; outside the mode spent AP comes
//!   back at `fActionPointsRestoreRate` × the maximum a second [hypothesis].
//! - **Scripts** (§12): `fnv_game::Game::set_vats` each frame (GetVATSMode, GetVATSValue).
//! - **Beyond single shots** (§16): an automatic weapon fires a burst a mark
//!   (`fnv_combat::vats::Volley::bursts`); a melee or unarmed weapon marks within 5 m and,
//!   firing, puts the player beside each mark and swings once (`fnv_combat::vats::MeleeRun`,
//!   [`stand_beside`]; the swing is combat's own, [`VatsMode::take_swing`], landing on the mark,
//!   [`VatsMode::melee_mark`]); a grenade or thrown weapon is thrown on the low arc that
//!   lands on each mark (`crate::combat::fire`, `fnv_combat::vats::lob_dir`).
//! - Any menu, a conversation (a forced greeting too), death, a script disabling the
//!   fighting controls or the weapon leaving the hand ends the mode (§9.3, §11.6), and so
//!   does any action but marking, aiming and accepting ([`LEAVING`]: E with nothing
//!   marked activates what is under the crosshair, Wait, Jump, Sneak, the hotkeys…); a
//!   weapon that does not come out within [`DRAW_LIMIT`] gives up entering (§11.8).
//!   Nothing of it is saved (§11.7).
//!
//! Log lines (smoke tests read them): `vats mode: on (…)`, `vats mode: refused: …`,
//! `vats mode: marked …`, `vats mode: mark refused: …`, `vats mode: unmarked …`,
//! `vats mode: firing …`, `vats mode: shot k of n …` (`burst`, `throw`, `swing` for the
//! other kinds, and `closing on …` before a swing), `vats mode: preview …`, `vats mode: off (…)`, and at exit
//! `vats mode summary: …`.

use fnv_extender::traits::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use fnv_combat::rng::SplitMix;
use fnv_combat::vats::{
    final_chance, magazine_step, miss_point, raw_chance, restored_damage, rolled_hit, throw_miss_point, AttackStyle, HitInputs, HitTuning, MagazineStep, MarkQueue, MeleeAction, MeleeLimits, MeleeRun, Refusal, SpecialAttack, Volley, VolleyEvent, HELD_WEAPON_TO_HIT,
    SIZE_HELD_WEAPON, SIZE_TORSO, WHOLE_TO_HIT,
};
use fnv_game::vats::{pick_helper, Helper, HitPerks};
use fnv_game::actor_values::ACTION_POINTS;
use fnv_phys::{layers, Filter, Owner};
use fnv_sim::FormId;
use std::collections::HashMap;

use crate::activate::HudMessage;
use crate::bindings::{Control, ControlInput};
use crate::combat::{ActorFire, Combat, WeaponAnim};
use crate::control::{ControlLocks, Crosshair, PlayerControl};
use crate::hitvol::{ActorParts, WEAPON_PART};
use crate::interface::{bc_supported, plain_font, set_line, Face};
use bevy::image::CompressedImageFormatSupport;
use nvf_assets::GameData;
use crate::phys::PhysState;
use crate::player::{MoveIntent, Player};
use crate::script::{with_world, ScriptState};
use crate::sfx::{LoopSound, PlaySound, Sfx};
use crate::sim::SimState;
use crate::vats_classic::{self as classic, Candidate, ClassicTarget, VatsSlowdown, VatsStyle};
use crate::{space, PlaySet, PlayState, PlayerCamera};

pub mod touch;
mod realtime;

/// The clock's speed while marking [design: the owner's "very, very slow"].
pub const MARK_SCALE: f32 = 0.05;
/// The swipe across the screen on entering, and the easing of the clock with it, real
/// seconds [design].
pub const ENTER_SWIPE: f32 = 0.35;
/// The wash over the whole screen after the swipe fades over this long, real seconds
/// [design, after the references' flash].
pub const ENTER_WASH: f32 = 0.6;
/// The wash's strength when the swipe has crossed [design].
pub const WASH_START: f32 = 0.5;
/// The band riding the swipe's edge [design].
pub const BAND_STRENGTH: f32 = 0.85;
/// The grade fades out over this long on leaving, real seconds [design].
pub const LEAVE_FADE: f32 = 0.3;
/// The clock's speed while the marked shots are fired [design: owner 2026-10-18, "the
/// firing is too fast": half speed instead of normal].
pub const FIRE_SCALE: f32 = 0.5;
/// Between two marked shots, game seconds: 0.4 s of real time at [`FIRE_SCALE`]
/// [design: owner 2026-10-18; was 0.12 at full speed].
pub const SHOT_INTERVAL: f32 = 0.2;
/// From the last shot to the end of the mode, game seconds (0.6 s real at
/// [`FIRE_SCALE`]) [design].
pub const AFTER_LAST: f32 = 0.3;
/// A right click let go within this many real seconds of its press, while marking, is a
/// tap: it takes the last mark back; held longer it aims down the sights (§11.5)
/// [design: owner 2026-10-23, "let the player aim or not whilst vats slow time is
/// running"; the aim waits out the tap so a tap does not twitch the zoom].
pub const UNMARK_TAP: f32 = 0.25;
/// V with the weapon away waits this long, real seconds, for the weapon to come out; then
/// entering is given up (§11.8) [design: a draw is well under a second].
pub const DRAW_LIMIT: f32 = 3.0;
/// The controls whose press ends the mode (§11.8): every action but marking (Use),
/// aiming or unmarking (Block), V and accepting the marks (Activate while marking with a
/// mark made, [`leaving_press`]); moving, looking and the camera go on [design: owner
/// 2026-10-25, "any action besides aiming and marking or accepting marks" kicks the
/// player out, so they are never stuck in the mode].
pub const LEAVING: [Control; 17] = [
    Control::Activate,
    Control::ReadyItem,
    Control::CrouchSneak,
    Control::Jump,
    Control::MenuMode,
    Control::Rest,
    Control::Hotkey1,
    Control::AmmoSwap,
    Control::Hotkey3,
    Control::Hotkey4,
    Control::Hotkey5,
    Control::Hotkey6,
    Control::Hotkey7,
    Control::Hotkey8,
    Control::QuickSave,
    Control::QuickLoad,
    Control::Grab,
];

/// The control pressed this frame that ends the mode (§11.8), if any: one of [`LEAVING`],
/// except Activate while marking with `marks` made, which fires them.
pub fn leaving_press(phase: Phase, marks: usize, pressed: impl Fn(Control) -> bool) -> Option<Control> {
    if phase == Phase::Off {
        return None;
    }
    let accepts = phase == Phase::Marking && marks > 0;
    LEAVING.into_iter().find(|&c| pressed(c) && !(c == Control::Activate && accepts))
}

/// How far the crosshair's ray looks for a target when the projectile has no range of
/// its own, units [design].
pub const REACH: f32 = 8192.0;
/// How far from the eye a melee weapon's marks may be in the Dead Eye style, units
/// (§16.2) [design: owner 2026-10-20, "within 5 meters or so"; 5 m at 70 units a metre].
/// The Classic style has the original's reach instead (`Combat::vats_weapon`'s
/// `classic_reach`, issue #2656); Dead Eye keeps this one, the maintainer's own choice
/// for that style.
pub const MELEE_MARK_REACH: f32 = 350.0;
/// A melee mark is close enough to swing at within the weapon's reach plus this across
/// the ground, units: the two bodies' radii (§16.2) [design].
pub const CLOSE_SLACK: f32 = 64.0;
/// The melee sequence's limits, game seconds (§16.2) [design]: the longest run at a mark,
/// the longest a swing is waited for.
pub const APPROACH_LIMIT: f32 = 2.5;
pub const SWING_LIMIT: f32 = 2.0;
/// Where a teleport looks for the ground: from this far above the spot to this far
/// below, units [design].
const TELEPORT_UP: f32 = 150.0;
const TELEPORT_DOWN: f32 = 600.0;

/// How far from a melee mark's point the player is put, across the ground: half the
/// weapon's reach plus half [`CLOSE_SLACK`] (§16.2) [design].
pub fn stand_off(reach: f32) -> f32 {
    reach * 0.5 + CLOSE_SLACK * 0.5
}

/// The feet `off` units from `mark` across the ground, on the side of `feet` (on the
/// player's line to it), at the mark's height (the ground is looked for from there).
pub fn stand_beside(feet: [f32; 3], mark: [f32; 3], off: f32) -> [f32; 3] {
    let (dx, dy) = (feet[0] - mark[0], feet[1] - mark[1]);
    let len = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = if len > 1e-3 { (dx / len, dy / len) } else { (1.0, 0.0) };
    [mark[0] + ux * off, mark[1] + uy * off, mark[2]]
}

/// Between two throws, game seconds (§16.3) [design].
pub const THROW_INTERVAL: f32 = 0.35;
/// The mode stays, its time slowed, while an explosive it sent is on its way to its mark
/// (`crate::combat::VatsBlast`) and until this many real seconds after it went off: the
/// blast's own show, then what the owner asked for after it [design: the fork owner
/// 2026-11-10, "vats slomo should last until and 2 seconds after the explosion ends unless
/// the projectile [is] flying away from the target"; an explosion's length is the
/// renderer's, about a second of its effect at the firing's half speed].
pub const BLAST_SHOWN: f64 = 1.0;
pub const AFTER_BLAST: f64 = 2.0;
/// After a launched explosive (not a thrown one) has gone off the mode stays this many
/// real seconds in all [design: the fork owner 2026-11-10, "shorten the vats camera after
/// luncher explosion to 1s after hit"].
pub const AFTER_LAUNCHED_BLAST: f64 = 1.0;
/// An explosive on its way is waited for this many real seconds at most [design: a mine
/// or a dud that never goes off must not hold the mode].
pub const BLAST_PATIENCE: f64 = 12.0;
/// A throw leaves the hand at its clip's `Hit` key (`crate::combat`), and the firing waits
/// for that, this many real seconds at most [design: longer than any throw's clip at
/// [`FIRE_SCALE`]].
pub const THROW_PATIENCE: f64 = 6.0;
/// A reload the queue asked for (§9.1, #6480) that has not begun this many real seconds
/// later ends the sequence [design: longer than a weapon's recovery after a shot at
/// [`FIRE_SCALE`]]; a reload under way is waited for however long it takes.
pub const RELOAD_PATIENCE: f64 = 5.0;

/// A helper fires this long (game seconds) after appearing, and leaves this long after
/// appearing (§18.2) [design].
pub const HELPER_DRAW: f32 = 0.3;
pub const HELPER_STAY: f32 = 1.2;
/// The dead-eye style holds the player's next round this long (game seconds) after a
/// helper's shot, so it lands first (§18.2) [design: a bullet crosses a helper's 164 units
/// in far less].
pub const HELPER_LANDS: f32 = 0.1;
/// A helper's eye above its feet, units: where its shot leaves from [design: a person's].
pub const HELPER_EYE: f32 = 110.0;
/// A mark's "x": its size as a share of the screen width, and its colour: the interface's
/// amber (`crate::interface::AMBER`) lifted [`MARK_LIFT`] of the way to white, so it
/// stands out on the amber grade [design: the owner's wishes, 2026-10-24, to match the HUD
/// and then to be brighter; it was a dark red before; owner 2026-10-25: smaller and thinner
/// than 0.019 with 22 % bars].
pub const MARK_SIZE: f32 = 0.013;
/// Each bar's thickness, a share of the "x"'s size [design].
const MARK_BAR: f32 = 10.0;
/// How far the marks' amber is lifted towards white (0 = the HUD's amber) [design].
const MARK_LIFT: f32 = 0.25;
const MARK_COLOUR: Color = Color::srgb(lift(crate::interface::AMBER[0]), lift(crate::interface::AMBER[1]), lift(crate::interface::AMBER[2]));

/// One channel of the interface's amber lifted [`MARK_LIFT`] of the way to white.
const fn lift(c: f32) -> f32 {
    c + (1.0 - c) * MARK_LIFT
}
/// The most marks drawn at once (more are kept but not drawn) [engineering choice].
const MAX_DRAWN: usize = 32;

/// VATS mode's state (§2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Off,
    /// V was pressed with the weapon away: it is being drawn, and the mode starts once it
    /// is out.
    Drawing,
    Marking,
    Firing,
}

/// What was pressed this frame, for the mode.
#[derive(Debug, Clone, Copy, Default)]
struct Keys {
    toggle: bool,
    mark: bool,
    unmark: bool,
    accept: bool,
    /// The classic style's: the target before or after (-1, 1), the part before or after.
    target_step: i32,
    part_step: i32,
    /// The classic style's: queue the weapon's special attack on the selected part.
    special: bool,
    /// The classic style's: the part whose box the pointer came onto this frame (its
    /// place in the preview), from the target screen (`crate::tiles::vats_menu`), or the
    /// part the controller's left stick was pushed towards.
    hover_part: Option<usize>,
    /// The classic style's: the pointer moved this frame; its line into the world (from,
    /// direction, game space), and the part whose point is nearest it on the screen.
    pointer_moved: bool,
    ray: Option<([f32; 3], [f32; 3])>,
    near_part: Option<usize>,
}

/// Where a mark is and what it is on.
#[derive(Debug, Clone, Default)]
struct Spot {
    /// Its point now (game space): the part's capsule centre, followed while the actor
    /// moves; the last one seen once it has no volume.
    point: [f32; 3],
    name: String,
    part: String,
    /// The part's condition actor value (GetVATSValue Targeted Part).
    condition: Option<u16>,
    /// The part's base chance to hit, percent (§17.2).
    base: f32,
    /// The part's size against a torso's, for the range term (§17.2).
    size: f32,
    /// The player's to-hit perks for this mark, read when it was made (§17.3).
    perks: HitPerks,
    /// Marks made before it on the same actor and part (Concentrated Fire).
    earlier: u32,
    /// What the attack would take off the target's Health if it lands, read when it was
    /// queued (`crate::combat::vats_hit_estimate`): the enemy bar shows it.
    damage: f32,
    /// Its chance to hit now, percent (§17.2): drawn beside its "x", rolled on firing.
    chance: f32,
    /// Its last roll while firing (GetVATSValue Is Success).
    landed: Option<bool>,
    /// Queued as the weapon's special attack (the classic style, vats-classic.md §9).
    special: bool,
    /// A projectile in flight (the player's Target Projectiles in V.A.T.S. tweak): its
    /// number in `crate::combat`; the mark's target is then `FormId(0)`.
    projectile: Option<u64>,
    /// Marked while `target` was a live armed mine (`crate::mines::Mines::is_live`): if the
    /// mine detonates or is disarmed before playback reaches it, the mark is dropped.
    mine: bool,
    /// That projectile no longer flies: the mark is dropped as a dead actor's.
    lost: bool,
    /// How much of the part is in sight (0 to 1), under the player's V.A.T.S. Throwables
    /// Use Visibility tweak for a thrown weapon that is no grenade: the chance is times it.
    seen: Option<f32>,
    /// Non-zero once this mark's attack started while its target was alive: monotonic
    /// serial for `crate::kill_cam` to watch it across early-mark and same-frame kills.
    watch_serial: u64,
    /// Pre-rolled hit `(rolled_pct, hit)` for Classic VATS so `shoot()` / `melee_step()`
    /// consumes the exact roll already evaluated by `classic_cameras` (no double-roll).
    prerolled_hit: Option<(f32, bool)>,
    /// Explicit Code Mods 0.4 custom weakpoint handle token (`None` for vanilla body parts).
    custom_weakpoint: Option<u64>,
    /// Pre-rolled critical hit roll in `[0, 1)` handed to `crate::combat` so actual impact
    /// matches the pre-rolled `VatsOutcome::critical`.
    prerolled_crit: Option<f32>,
    /// Pre-rolled dismemberment roll in `[0, 1)` handed to `crate::combat` / `crate::dismember`
    /// so actual dismemberment matches the pre-rolled `VatsOutcome::dismember` / `explode`.
    prerolled_dismember: Option<f32>,
    /// Pre-rolled `VatsOutcome` for `CamStage::Shoot` / `Fly` / `Hit`.
    prerolled_outcome: Option<fnv_game::vats::VatsOutcome>,
}

/// The weapon VATS mode was entered with.
#[derive(Debug, Clone)]
struct InHand {
    id: FormId,
    reach: f32,
    style: AttackStyle,
    /// A melee weapon's own reach, units.
    melee_reach: f32,
    /// Its WEAP Sight FOV (0: no sights).
    sight_fov: f32,
    /// The player's skill with it, and the VATS settings of the hit chance (§17).
    skill: f32,
    hit: HitTuning,
    /// A melee weapon's special attack the player's skill allows, and what it costs
    /// after the Action Point Cost perks (vats-classic.md §9).
    special: Option<(SpecialAttack, f32)>,
}

/// A helper in the world (§18.2).
#[derive(Debug, Clone)]
struct ActiveHelper {
    who: Helper,
    reference: FormId,
    weapon: FormId,
    /// Where they stand (feet), and the mark they came for.
    feet: [f32; 3],
    /// The mark they came for: its place in the queue, its actor, part and point.
    mark: usize,
    target: FormId,
    part: Option<u8>,
    point: [f32; 3],
    /// Game seconds since they appeared, and whether they have fired.
    age: f32,
    fired: bool,
    /// Called by the dead-eye style (§18.2): their shot goes first and, their mark dead,
    /// to another living mark. The classic style's helpers fire at their own mark.
    first: bool,
}

/// How the marks are being spent (§9, §16).
#[derive(Debug, Clone)]
enum Run {
    /// Shots, bursts or throws at fixed intervals.
    Volley(Volley),
    /// Close in and swing at each mark.
    Melee(MeleeRun),
}

impl Run {
    fn all_fired(&self) -> bool {
        match self {
            Run::Volley(v) => v.all_fired(),
            Run::Melee(m) => m.all_fired(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VatsStats {
    pub entered: u32,
    pub marks: u32,
    pub shots: u32,
    pub ap_spent: f32,
    pub refused: u32,
    /// Rolls that hit and missed (§17.4).
    pub hits: u32,
    pub misses: u32,
    /// Helpers that came, and the AP Grim Reaper's Sprint gave back (§18).
    pub helpers: u32,
    pub ap_rewarded: f32,
    /// Reloads the queue asked for between its shots (§9.1, #6480).
    pub reloads: u32,
}

#[derive(Resource, Default)]
pub struct VatsMode {
    pub phase: Phase,
    #[cfg(test)]
    last_end_reason: Option<String>,
    queue: MarkQueue,
    spots: Vec<Spot>,
    run: Option<Run>,
    weapon: Option<InHand>,
    /// Marks whose attack has started (their AP spent).
    started: usize,
    /// A melee sequence: the swing due this frame (`crate::combat::melee` taps Use), the
    /// mark being swung at, and the mark last teleported to.
    swing_now: bool,
    striking: Option<usize>,
    closing: Option<usize>,
    /// Real seconds (`Time<Real>`) when marking began, and when the look began to go.
    entered_at: Option<f64>,
    left_at: Option<f64>,
    now: f64,
    keys: Keys,
    /// The point the shot `crate::combat` fires this frame aims at, and any pre-rolled
    /// critical hit and dismemberment rolls for it.
    shot: Option<[f32; 3]>,
    shot_crit_roll: Option<f32>,
    shot_dismember_roll: Option<f32>,
    /// Projectiles a marked shot this frame landed on, with the weapon
    /// (`crate::combat::Combat::shoot_down`).
    downed: Vec<(u64, FormId)>,
    /// A throw handed to `crate::combat` that has not left the hand yet (its clip winds
    /// up to the `Hit` key): since when (`now`). The firing waits for it.
    throw_held: Option<f64>,
    /// The queue's reload (§9.1, #6480): asked of `crate::combat` this frame
    /// ([`VatsMode::take_reload`]), and the real second (`now`) it was first asked or last
    /// seen under way, for [`RELOAD_PATIENCE`]; `None` while the magazine covers the shots.
    reload_ask: bool,
    reload_since: Option<f64>,
    /// The explosions of `crate::combat::VatsBlast` seen, the real second (`now`) until
    /// which the last one holds the mode, since when an explosive on its way does, and
    /// how many were on their way the frame before.
    blast_seen: u32,
    blast_until: Option<f64>,
    blast_since: Option<f64>,
    blast_flying: u32,
    /// The real second (`now`) the last attack left to play was dropped because its
    /// target had died: the mode ends [`AFTER_KILL`] after it.
    kill_end: Option<f64>,
    /// Monotonic serial assigned in [`start_mark`] to marks whose target was alive before
    /// `crate::combat` ran (`crate::kill_cam`). Never reset across stays.
    watch_serial: u64,
    /// A kill camera has played during this `Phase::Firing` stay; once it ends, the mode
    /// exits without waiting another [`AFTER_LAST`] or [`AFTER_KILL`] if no living marks
    /// remain.
    kill_cam_held: bool,
    /// How much faster than the world's clock the player's own attack runs now: the
    /// playing camera shot's Player time multiplier (`crate::kill_cam`), else 1 (0 before
    /// the first frame).
    player_rate: f32,
    /// The mark shot last, for the scripts (GetVATSValue).
    shooting: Option<usize>,
    /// This stay's shots and AP spent.
    fired: u32,
    spent: f32,
    /// Real seconds when Block went down while marking (a tap unmarks, §11.5).
    block_at: Option<f64>,
    /// Real seconds when the weapon began to be drawn for the mode ([`DRAW_LIMIT`]).
    drawing_at: Option<f64>,
    /// The mark the third-person sights rule looks at while firing (the one being fired
    /// or the next), and whether that rule has the sights up (`None`: not decided yet).
    aim_mark: usize,
    sights_up: Option<bool>,
    /// Whether the player aimed down the sights just before the mode began (kept while
    /// it is off), for the V.A.T.S. Hip Fire tweak.
    aimed_before: bool,
    /// The mode drew the weapon itself, and, once it ended with nothing fired, the weapon
    /// is to go away again (the Entering V.A.T.S. Doesn't Unholster tweak). `draw_weapon`
    /// is set by `update` once Classic VATS confirms a target exists while holstered.
    drew_weapon: bool,
    draw_weapon: bool,
    put_away: bool,
    /// The view before the First Person V.A.T.S. tweak took the firing into first
    /// person, given back when the mode ends.
    pov_before: Option<crate::control::Pov>,
    /// The hit rolls' generator (seeded, so a run repeats), the crit/dismember pre-roll
    /// generator (kept separate so hit-roll sequences are unchanged), and this stay's hits
    /// and misses.
    rng: Option<SplitMix>,
    crit_rng: Option<SplitMix>,
    hits: u32,
    misses: u32,
    /// The roll (and any pre-rolled critical hit / dismemberment rolls) of the melee swing
    /// being made (§17.4).
    blow_lands: bool,
    blow_crit_roll: Option<f32>,
    blow_dismember_roll: Option<f32>,
    /// The helper in the world, if one came (§18.2).
    helper: Option<ActiveHelper>,
    /// The dead-eye style: the marks whose helper roll has been made (the first this many).
    helper_rolled: usize,
    /// The player's kills when the marks began to be fired.
    kills_at_fire: Option<f64>,
    /// A firing exit, possibly recorded by read_keys before update runs.
    firing_exit: Option<FiringExit>,
    /// Classic VATS playback ended this frame after `read_keys` already held
    /// `control.aiming` true; cleared at the start of the next frame's `read_keys`.
    classic_exit: bool,
    /// The AP regeneration factor last applied (Nerves of Steel, §18.4), for the log.
    regen_mult: Option<f64>,
    /// The AP's regeneration stands still: a menu or a loading screen holds game logic
    /// (`crate::pause::game_logic_held`, issue #7009), for the log.
    regen_held: bool,
    /// SOUN FormIDs by Editor ID, found on first use.
    sounds: Option<HashMap<String, FormId>>,
    /// Every body part's chance on the actor under or nearest the crosshair, before it is
    /// marked (§17.5).
    preview: Preview,
    /// The real-time style's state while it is on (`realtime`), and V asking for it on
    /// or off this frame (`update` asks, `realtime::frame` answers).
    rt: Option<realtime::Rt>,
    rt_ask: bool,
    /// Real-time V.A.T.S.'s point for the rounds `crate::combat::fire` fires this frame
    /// with the trigger held, set each frame by `realtime::frame`.
    rt_aim: Option<[f32; 3]>,
    /// The style this stay was entered in, and the classic style's state
    /// (docs/design/vats-classic.md).
    style: VatsStyle,
    classic: ClassicState,
    /// The classic style's attack cameras (§8 there): the request `crate::kill_cam` reads
    /// with its serial, the stage being waited for (its serial, since when in real
    /// seconds), the mark whose Shoot stage has been asked, and whether they are given up
    /// for this stay.
    cam_ask: Option<(u64, CameraAsk)>,
    cam_serial: u64,
    cam_wait: Option<(u64, CamStage, f64)>,
    cam_led: Option<usize>,
    cam_off: bool,
    /// The attack its Shoot camera leads has been let go, the `CPTH` path chosen at Shoot
    /// for this mark (reused by Fly/Hit), the spawned combat projectile id for tracking,
    /// and any pending Mysterious Stranger camera for Classic VATS.
    cam_released: bool,
    cam_path: Option<FormId>,
    cam_projectile: Option<u64>,
    cam_stranger: Option<(usize, fnv_game::vats::VatsShot)>,
    /// A controller works the controls (`crate::bindings::ControlInput::controller`): the
    /// classic screen has no pointer then and shows the controller's buttons.
    pad: bool,
    /// Which way the controller's right stick was pushed last frame (-1, 0, 1), for a push
    /// to change the target once.
    stick_was: i32,
    /// The pointer is on a part of the selected target (its box or its body).
    pointed: bool,
    pub stats: VatsStats,
}

/// When one of a classic attack's cameras plays: before the attack leaves, while its
/// projectile flies, or after it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CamStage {
    Shoot,
    Fly,
    Hit,
}

/// A camera the classic style asks `crate::kill_cam` for: for the queue's attack `mark`,
/// as the scripts see its shot, with its pre-rolled outcome, reused `CPTH` path (for
/// `Fly` and `Hit`), and spawned combat projectile id.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraAsk {
    pub mark: usize,
    pub stage: CamStage,
    pub shot: fnv_game::vats::VatsShot,
    pub outcome: fnv_game::vats::VatsOutcome,
    pub path: Option<FormId>,
    pub projectile: Option<u64>,
}

/// The mode ends this many real seconds after the last attack left to play was dropped
/// because its target had died [design: the fork owner 2026-11-10, "when the target dies,
/// vats should automatically end after a 1s delay - currently the player character keeps
/// shooting the dead body if the NPC got killed at 2/5 shot"; 2 s since "extend the vats
/// kill/slowmo camera by 1 second", the same day].
pub const AFTER_KILL: f64 = 2.0;

/// The attack cameras are given up for a stay when `crate::kill_cam` has not taken a
/// request after this many real seconds (it does not run without the script runtime).
const CAM_PATIENCE: f64 = 1.0;
/// An attack leaves this many real seconds into its Shoot camera [design: the shot is
/// "activated ... when the command starts" (GECK wiki CameraShot, Camera Action), so the
/// attack belongs in it; the moment before is for the eye to find the attacker].
pub const SHOOT_LEAD: f64 = 0.25;

/// Camera frustum snapshot captured on entering Classic VATS so re-scans while the
/// camera turns and zooms onto a selected target keep the entering view's frustum.
#[derive(Debug, Clone, Copy)]
struct EntryFrustum {
    clip_from_view: Mat4,
    transform: GlobalTransform,
    aspect: f32,
}

impl EntryFrustum {
    fn from_camera(cam: &Camera, t: &GlobalTransform) -> Option<Self> {
        let size = cam.logical_viewport_size()?;
        let clip_from_view = cam.clip_from_view();
        if !clip_from_view.is_finite() || clip_from_view == Mat4::ZERO || clip_from_view == Mat4::IDENTITY {
            return None;
        }
        let aspect = if size.y > 0.0 { size.x / size.y } else { 1.0 };
        Some(Self { clip_from_view, transform: *t, aspect })
    }

    fn world_to_ndc(&self, point: [f32; 3]) -> Option<Vec3> {
        let world = space::to_bevy(point);
        let view = self.transform.affine().inverse().transform_point3(world);
        let clip = self.clip_from_view * view.extend(1.0);
        if !clip.is_finite() || clip.w <= 1e-6 {
            return None;
        }
        Some(clip.truncate() / clip.w)
    }

    /// Project `point` into entering NDC: `Some((ndc.x, isotropic_center_dist))` when inside
    /// the frustum (`ndc.z in (0, 1]`, `|ndc.x| <= 1`, `|ndc.y| <= 1`), else `None`.
    fn contains(&self, point: [f32; 3]) -> Option<(f32, f32)> {
        let ndc = self.world_to_ndc(point)?;
        if ndc.z > 0.0 && ndc.z <= 1.0 && ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0 {
            Some((ndc.x, (ndc.x * self.aspect).hypot(ndc.y)))
        } else {
            None
        }
    }
}

/// Pixels of smooth/trackpad scroll that equal one body-part notch in Classic VATS
/// (matches `sup_screen::PIXELS_A_NOTCH`) [design: #6911].
const WHEEL_PIXELS_PER_PART: f32 = 40.0;

/// The classic style's state for a stay (docs/design/vats-classic.md §3, §4).
#[derive(Debug, Clone, Default)]
struct ClassicState {
    /// The clock's speed while targets are chosen (`classic::clock_scale` of the setting).
    scale: f32,
    /// The targets, left to right, and the one the view is on.
    targets: Vec<Candidate>,
    selected: Option<ClassicTarget>,
    /// The selected target's part the next attack is queued on: its place in the preview.
    part: usize,
    /// The part was chosen for this target (by the player or as its best).
    part_set: Option<ClassicTarget>,
    /// The line the player looked along on entering, and the view then (heading, pitch).
    entry_dir: [f32; 3],
    /// Camera frustum captured on entering (used when a `PlayerCamera` viewport is active).
    entry_frustum: Option<EntryFrustum>,
    entry_view: Option<(f32, f32)>,
    /// Where the player stood then (feet, game space): the view is given back only there.
    entry_feet: [f32; 3],
    /// The view to go back to: set on leaving without firing, taken by the next frame.
    restore: Option<(f32, f32)>,
    /// Real seconds when the targets were last looked for.
    scanned_at: f64,
    /// Accumulated smooth-scroll (`MouseScrollUnit::Pixel`) delta toward one part step.
    wheel_pixels: f32,
}

/// One body part on the classic style's target screen (vats-classic.md §4, §11).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicPart {
    /// Its place among the selected target's parts (the mode's own order).
    pub index: usize,
    /// The part's name as the data spells it; empty for a target without parts.
    pub name: String,
    /// The chance to hit it now, percent.
    pub chance: f32,
    /// Its condition, 0 (crippled) to 1; `None` for a part without one.
    pub condition: Option<f32>,
    /// Its condition actor value (25 the head, 26 the torso, 27 to 30 the limbs).
    pub value: Option<u16>,
    /// The part the next attack is queued on.
    pub selected: bool,
    /// Where it is now, game space.
    pub point: [f32; 3],
    /// Explicit Code Mods 0.4 custom weakpoint handle token (`None` for vanilla body parts).
    pub custom_weakpoint: Option<u64>,
}

/// What the classic style's target screen shows (`crate::tiles::vats_menu` writes it into
/// the game's menu file; the engine-drawn screen reads the mode itself).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClassicView {
    /// Dead Eye's: the parts' boxes alone, without the classic style's arrows, buttons,
    /// queue and pointer ([`VatsMode::target_screen`]).
    pub bare: bool,
    pub parts: Vec<ClassicPart>,
    /// The queued attacks in their order, each by its words ([`queued_text`]).
    pub queue: Vec<String>,
    /// The weapon's special attack, when the player can use it ([`special_text`]).
    pub special: Option<String>,
}

/// A part's name on the target screen: as the body part data spells it, "Weapon" for the
/// weapon in the target's hand, none for a target without parts.
pub fn screen_name(part: &str) -> String {
    match part {
        "whole" => String::new(),
        "its weapon" => "Weapon".to_string(),
        _ => part.to_string(),
    }
}

/// [design, #2659] Join the data's target and part names with a colon; a target without
/// parts keeps its name alone. Preserve the existing special-attack suffix.
pub fn queued_text(target: &str, part: &str, special: bool) -> String {
    let what = if part.is_empty() || matches!(part, "whole" | "object" | "projectile") { target.to_string() } else { format!("{target}: {part}") };
    if special {
        format!("{what} (special)")
    } else {
        what
    }
}

/// Left without firing, the view is back where it was once it is within this of it,
/// radians (about a quarter of a degree) [design].
const RESTORE_WITHIN: f32 = 0.004;

/// How far from where the targets were chosen the player may be for the view still to
/// be turned back, units: the player stands still while choosing, so further away is a
/// door, a load or a script's move [design: two paces].
const RESTORE_REACH: f32 = 128.0;

/// Whether the classic style's view is still turned back to where it was (`ClassicState::
/// restore`): not behind a loading screen, and with the player still where the targets
/// were chosen [the owner's review of #2102: after a quick load or a door the view
/// turned toward the old heading for about a second, the mouse and the movement held].
fn restore_stands(loading: bool, feet: [f32; 3], entered: [f32; 3]) -> bool {
    let far = (0..3).map(|i| (feet[i] - entered[i]).powi(2)).sum::<f32>().sqrt();
    !loading && far <= RESTORE_REACH
}

/// The classic style's targets are looked for again this often, real seconds [design:
/// with the world stopped nothing changes; slowed, four times a second is as fresh as
/// `PREVIEW_REBUILD`].
const CLASSIC_SCAN: f64 = 0.25;
/// A target must be within this angle of the line the player looked along on entering,
/// degrees [design: about what the view shows; the original lists the targets in view].
pub const CLASSIC_FRONT: f32 = 55.0;

impl VatsMode {
    /// Marking or firing.
    pub fn active(&self) -> bool {
        matches!(self.phase, Phase::Marking | Phase::Firing)
    }

    /// The mode has Use, Block and Activate for itself (§11.5).
    pub fn holds_input(&self) -> bool {
        self.phase != Phase::Off
    }

    /// The classic style is choosing targets or playing the queued attacks: the player
    /// neither moves nor turns the view, which is the mode's (vats-classic.md §5).
    pub fn holds_view(&self) -> bool {
        self.style == VatsStyle::Classic && (self.active() || self.classic.restore.is_some())
    }

    /// The player is held where they stand unless they walk on purpose (#8919,
    /// `crate::player`'s step, §11.9): the classic style while it chooses targets
    /// [documented: the player cannot move or dodge, vats-classic.md §5], and either style
    /// while the attacks play [design: the hit chance was worked out from where the player
    /// stood]. What is held is what would move them with no movement key: the inertia's
    /// glide, a sprint's run-out, walking actors' pushes, a blow's knockback and a ranged
    /// attack's clip travel.
    pub fn holds_player(&self) -> bool {
        self.phase == Phase::Firing || (self.style == VatsStyle::Classic && self.phase == Phase::Marking)
    }

    /// The attacks playing are melee swings: their approach and their clips' carry are the
    /// attack's own and are not held ([`VatsMode::holds_player`]).
    pub fn melee_playing(&self) -> bool {
        self.phase == Phase::Firing && self.weapon.as_ref().is_some_and(|w| w.style == AttackStyle::Melee)
    }

    /// The shots (and swings) this stay has fired so far.
    pub fn shots_fired(&self) -> u32 {
        self.fired
    }

    /// The queued attacks play (either style): the corner HUD is hidden meanwhile
    /// [design: the fork owner 2026-11-10, "when the vats animation plays ... no hud
    /// element should be visible", and for Dead Eye "port all the fixes we put in vats
    /// into deadeye also"] (`crate::hud`, `crate::reticle`, `crate::corner_messages`,
    /// `crate::quest_messages`). [design, #2659] Classic keeps the enemy bar at bottom
    /// centre; Dead Eye's own marks stay ([`VatsMode::drawn`]).
    pub fn playing_back(&self) -> bool {
        self.phase == Phase::Firing
    }

    /// The classic target screen shows the pointer: with the keyboard and mouse, not with
    /// a controller.
    pub fn pointer_wanted(&self) -> bool {
        self.classic_target().is_some() && !self.pad
    }

    /// A controller works the classic target screen: its buttons are the hints shown.
    pub fn pad(&self) -> bool {
        self.pad
    }

    /// The pointer is on a part of the selected target: the screen's Select button shows.
    pub fn pointed(&self) -> bool {
        self.pointed && self.pointer_wanted()
    }

    /// The style of the stay (the last one, when the mode is off).
    pub fn style(&self) -> VatsStyle {
        self.style
    }

    /// Classic VATS is playing back its queued attacks.
    pub fn classic_firing(&self) -> bool {
        self.style == VatsStyle::Classic && self.phase == Phase::Firing
    }

    /// Classic VATS is holding `control.aiming` for its playback animation clips,
    /// including the remainder of the frame on which playback ends (`read_keys` already
    /// set `control.aiming` before `update` called `end`).
    pub fn classic_holds_aim(&self) -> bool {
        self.classic_firing() || self.classic_exit
    }

    #[cfg(test)]
    pub(crate) fn for_test_classic(phase: Phase, selected: Option<u32>) -> Self {
        Self { phase, style: VatsStyle::Classic, classic: ClassicState { selected: selected.map(ClassicTarget::Actor), ..Default::default() }, ..Default::default() }
    }

    #[cfg(test)]
    pub(crate) fn for_test_classic_exit() -> Self {
        Self { phase: Phase::Off, style: VatsStyle::Classic, classic_exit: true, ..Default::default() }
    }

    #[cfg(test)]
    pub(crate) fn for_test_dead_eye(phase: Phase) -> Self {
        Self { phase, style: VatsStyle::DeadEye, ..Default::default() }
    }

    #[cfg(test)]
    pub(crate) fn set_test_camera_ask(&mut self, mark: usize, stage: CamStage, shot: fnv_game::vats::VatsShot) {
        self.set_test_camera_ask_full(CameraAsk {
            mark,
            stage,
            shot,
            outcome: fnv_game::vats::VatsOutcome::default(),
            path: None,
            projectile: None,
        });
    }

    #[cfg(test)]
    pub(crate) fn set_test_camera_ask_full(&mut self, ask: CameraAsk) {
        self.phase = Phase::Firing;
        self.style = VatsStyle::Classic;
        self.cam_serial += 1;
        self.cam_ask = Some((self.cam_serial, ask));
    }

    /// The classic style's header while targets are chosen (vats-classic.md §4): the
    /// selected target's name and its health as a share, once its preview is built.
    pub fn classic_header(&self) -> Option<(String, f32)> {
        let target = self.classic_target()?;
        let name = self.preview.parts.first().filter(|_| self.preview.target == Some(target))?.spot.name.as_str();
        let share = self.preview.health.map_or(1.0, |(now, max)| if max > 0.0 { (now / max).clamp(0.0, 1.0) } else { 0.0 });
        Some((name.to_string(), share))
    }

    /// The part lit on a target's body (nvforever `vats_highlight`): the classic style's
    /// selected target and the part the next attack would be queued on (`None`: a target
    /// without parts), once its parts are worked out; in Dead Eye, while marking, the
    /// previewed actor's part under the crosshair [design: the fork owner 2026-11-10,
    /// "port all the fixes we put in vats into deadeye also"].
    pub fn highlighted(&self) -> Option<(u32, Option<u8>)> {
        if let Some(rt) = self.rt.as_ref() {
            return rt.lit;
        }
        if self.style == VatsStyle::DeadEye {
            let actor = self.preview.target.and_then(ClassicTarget::actor).filter(|_| self.phase == Phase::Marking)?;
            return self.preview.parts.iter().find(|p| p.under).map(|p| (actor, p.part));
        }
        let actor = self.classic_target()?.actor()?;
        let part = self.preview.parts.get(self.classic.part).filter(|_| self.preview.target == Some(ClassicTarget::Actor(actor)))?;
        Some((actor, part.part))
    }

    /// The body parts lit on the target: every part of the choice [`VatsMode::highlighted`]
    /// names, since one choice stands for each limb condition (§17.5, #9449); `None` in it
    /// for a target without parts, lit whole.
    pub fn lit_parts(&self) -> Option<(u32, Option<Vec<u8>>)> {
        let (actor, part) = self.highlighted()?;
        let Some(q) = part else { return Some((actor, None)) };
        let choice = self.preview.parts.iter().filter(|_| self.preview.target == Some(ClassicTarget::Actor(actor))).find(|p| p.covers(part));
        Some((actor, Some(choice.map_or_else(|| vec![q], |p| p.group.clone()))))
    }

    /// What the classic style's target screen shows now, while targets are chosen and the
    /// selected target's parts are worked out.
    pub fn classic_view(&self) -> Option<ClassicView> {
        let target = self.classic_target()?;
        if self.preview.target != Some(target) {
            return None;
        }
        let parts = self
            .preview
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.shown)
            .map(|(index, p)| ClassicPart {
                index,
                name: screen_name(&p.spot.part),
                chance: p.spot.chance,
                condition: p.condition,
                value: p.spot.condition,
                selected: p.under,
                point: p.spot.point,
                custom_weakpoint: p.spot.custom_weakpoint,
            })
            .collect();
        let queue = self.spots.iter().map(|s| queued_text(&s.name, &s.part, s.special)).collect();
        let special = self.weapon.as_ref().and_then(|w| w.special).map(|(s, cost)| special_text(s.dam_mult, cost));
        Some(ClassicView { bare: false, parts, queue, special })
    }

    /// [design, #2659] The classic selected target, then the playback attack's target
    /// (the selected target until the first attack starts); Dead Eye keeps its preview.
    pub fn bar_target(&self) -> Option<u32> {
        if self.style == VatsStyle::Classic && self.phase == Phase::Firing {
            return match self.shooting {
                Some(i) => {
                    let m = self.queue.marks().get(i)?;
                    let non_actor = self.spots.get(i).is_some_and(|s| s.projectile.is_some() || s.part == "object");
                    (m.target.0 != 0 && !non_actor).then_some(m.target.0)
                }
                None => self.classic.selected.and_then(ClassicTarget::actor),
            };
        }
        self.classic_target()
            .and_then(ClassicTarget::actor)
            .or_else(|| self.preview.target.and_then(ClassicTarget::actor).filter(|_| self.style == VatsStyle::DeadEye && self.phase == Phase::Marking))
    }

    /// [design, #2659] Classic queue reservations affect only the shown loaded count.
    /// Combat still consumes the actual rounds when firing; playback uses that count.
    pub fn displayed_ammo(&self, ammo: Option<(u32, u32)>) -> Option<(u32, u32)> {
        let reserved = if self.style == VatsStyle::Classic && self.phase == Phase::Marking { self.queue.rounds_needed() } else { 0 };
        // With spare rounds the queue may go past the magazine (a reload between the
        // marks, #6480): what the magazine does not cover comes off the spare rounds.
        ammo.map(|(loaded, spare)| {
            let from_loaded = reserved.min(loaded);
            let from_spare = if self.queue.spare > 0 { reserved - from_loaded } else { 0 };
            (loaded - from_loaded, spare.saturating_sub(from_spare))
        })
    }

    /// The damage in sight on the enemy bar's actor ([`VatsMode::bar_target`]): what the
    /// attacks queued on it would take off its Health if every one lands, and one more on
    /// the selected part (the part under the crosshair in Dead Eye) [design: the fork
    /// owner 2026-11-10, "the healthbar should show how much damage will confirmed hit do
    /// if it hits - multiple shots should add"].
    pub fn expected_damage(&self) -> Option<(u32, f32)> {
        let actor = self.bar_target()?;
        let queued: f32 = self.queue.marks().iter().zip(&self.spots).skip(self.started).filter(|(m, _)| m.target.0 == actor).map(|(_, s)| s.damage).sum();
        let next_raw = self.preview.parts.iter().find(|p| self.preview.target == Some(ClassicTarget::Actor(actor)) && p.under).map_or(0.0, |p| p.damage);
        let next = match self.weapon.as_ref().map(|w| w.style) {
            Some(AttackStyle::Burst { shots, .. }) if shots > 0 => next_raw * (self.queue.next_shots() as f32 / shots as f32),
            _ => next_raw,
        };
        Some((actor, queued + next))
    }

    /// The target screen has something to show (`crate::tiles::vats_menu` keeps the game's
    /// menu file built meanwhile): the classic style with a target selected, or Dead Eye
    /// while marking, whose parts' boxes are the same element [design: the fork owner
    /// 2026-11-10, "make the body part health HUD element the same in Dead Eye and
    /// vanilla vats"].
    pub fn screen_up(&self) -> bool {
        self.classic_target().is_some() || (self.style == VatsStyle::DeadEye && self.phase == Phase::Marking)
    }

    /// What the target screen shows now: the classic style's ([`VatsMode::classic_view`]),
    /// or for Dead Eye the previewed actor's parts alone, the one under the crosshair the
    /// selected one.
    pub fn target_screen(&self) -> Option<ClassicView> {
        if self.style == VatsStyle::Classic {
            return self.classic_view();
        }
        if self.phase != Phase::Marking {
            return None;
        }
        let parts = self
            .preview
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.shown)
            .map(|(index, p)| ClassicPart {
                index,
                name: screen_name(&p.spot.part),
                chance: p.spot.chance,
                condition: p.condition,
                value: p.spot.condition,
                selected: p.under,
                point: p.spot.point,
                custom_weakpoint: p.spot.custom_weakpoint,
            })
            .collect();
        Some(ClassicView { bare: true, parts, queue: Vec::new(), special: None })
    }

    /// Build the VATS target screen augmented with any Code Mods 0.4 custom weakpoints
    /// registered on the active target (`combat-vats`).
    pub fn target_screen_with_codemods(
        &self,
        bridge: Option<&crate::codemod_p4b::Phase4bBridge>,
    ) -> Option<ClassicView> {
        let mut view = self.target_screen()?;
        let Some(bridge) = bridge else {
            return Some(view);
        };
        let Some(actor_id) = self.bar_target() else {
            return Some(view);
        };
        let base_chance = view
            .parts
            .first()
            .map_or(75.0, |p| p.chance);
        let base_point = view
            .parts
            .first()
            .map_or([0.0; 3], |p| p.point);
        let custom = bridge.vats_parts_for_target(
            fnv_codemod::phase4b::VatsTarget::ActorRef(actor_id),
        );
        for (tok, part) in custom {
            if view.parts.iter().any(|p| p.custom_weakpoint == Some(tok.get())) {
                continue;
            }
            let index = view.parts.len();
            let chance = (base_chance + part.spec.hit_chance_mod).clamp(0.0, 95.0);
            let condition = Some((part.hp / part.spec.max_hp.max(1.0)).clamp(0.0, 1.0));
            let point = [
                base_point[0] + part.spec.local_offset[0],
                base_point[1] + part.spec.local_offset[1],
                base_point[2] + part.spec.local_offset[2],
            ];
            view.parts.push(ClassicPart {
                index,
                name: part.spec.display_name,
                chance,
                condition,
                value: None,
                selected: false,
                point,
                custom_weakpoint: Some(tok.get()),
            });
        }
        Some(view)
    }

    /// Return `(target_actor_id, part_name, custom_weakpoint_token)` for the VATS shot
    /// currently being fired or struck. Vanilla body parts always return `None` for the token.
    pub fn active_shooting_part(&self) -> Option<(u32, &str, Option<u64>)> {
        if self.phase != Phase::Firing {
            return None;
        }
        let idx = self.shooting.or(self.striking)?;
        let mark = self.queue.marks().get(idx)?;
        let spot = self.spots.get(idx)?;
        Some((mark.target.0, spot.part.as_str(), spot.custom_weakpoint))
    }

    /// Resolve a VATS shot against a Code Mods 0.4 custom weakpoint by its exact handle token,
    /// returning `(effective_damage, remaining_hp, destroyed)`.
    pub fn resolve_codemod_vats_hit_by_token(
        bridge: &crate::codemod_p4b::Phase4bBridge,
        token_raw: u64,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)> {
        let tok = fnv_codemod::owned_handles::HandleToken::new(token_raw)?;
        bridge.apply_vats_hit_with_effective(tok, raw_damage)
    }

    /// Resolve a VATS shot against a Code Mods 0.4 custom weakpoint if `part_name`
    /// matches one registered on `actor_id`, returning `(effective_damage, remaining_hp, destroyed)`.
    pub fn resolve_codemod_vats_hit(
        bridge: &crate::codemod_p4b::Phase4bBridge,
        actor_id: u32,
        part_name: &str,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)> {
        bridge.apply_vats_hit_by_target(
            fnv_codemod::phase4b::VatsTarget::ActorRef(actor_id),
            part_name,
            raw_damage,
        )
    }

    /// Resolve a VATS shot against any custom target (actor, vehicle, or skinned rig).
    pub fn resolve_codemod_vats_hit_any(
        bridge: &crate::codemod_p4b::Phase4bBridge,
        target: fnv_codemod::phase4b::VatsTarget,
        part_name: &str,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)> {
        bridge.apply_vats_hit_by_target(target, part_name, raw_damage)
    }

    /// The special attack of the blow being struck, when it was queued as one
    /// (`crate::combat::melee` multiplies the damage and adds the effect).
    pub fn swing_special(&self) -> Option<SpecialAttack> {
        let i = self.striking.filter(|_| self.phase == Phase::Firing)?;
        self.spots.get(i).filter(|s| s.special).and(self.weapon.as_ref()?.special).map(|(s, _)| s)
    }

    /// The attack camera asked for now, with its serial (`crate::kill_cam` plays each
    /// serial once).
    pub fn camera_ask(&self) -> Option<(u64, CameraAsk)> {
        self.cam_ask.filter(|_| self.phase == Phase::Firing)
    }

    /// Where queued mark `mark` is now (game space), for attack cameras targeting a
    /// projectile or colliderless object (`crate::kill_cam`).
    pub fn mark_point(&self, mark: usize) -> Option<[f32; 3]> {
        self.spots.get(mark).map(|s| s.point)
    }

    /// The attack a Shoot camera shows has left whole: let go, no round of its burst still
    /// to come, no throw still in the hand, and no melee approach/swing still in progress.
    /// `crate::kill_cam` holds the camera till then.
    pub fn attack_out(&self) -> bool {
        self.phase != Phase::Firing
            || (self.cam_released
                && self.throw_held.is_none()
                && !matches!(&self.run, Some(Run::Volley(vo)) if vo.mid_burst())
                && !matches!(&self.run, Some(Run::Melee(run)) if self.cam_led.is_some_and(|k| !run.all_fired() && run.current == k)))
    }

    /// How much faster than the world's clock the player's own attack runs now (the
    /// playing camera shot's Player time multiplier): the marks' pace here and the weapon's
    /// cycle in `crate::combat` go by it, as the player's body does
    /// (`crate::script::PlayerTimeScale`).
    pub fn player_rate(&self) -> f32 {
        if self.player_rate > 0.0 {
            self.player_rate
        } else {
            1.0
        }
    }

    /// Mark `i`'s shot as the scripts see it; uses the landed or pre-rolled hit result,
    /// defaulting to a hit before any roll.
    fn shot_of(&self, i: usize, player: &Player) -> Option<fnv_game::vats::VatsShot> {
        let (m, s) = (self.queue.marks().get(i)?, self.spots.get(i)?);
        Some(fnv_game::vats::VatsShot {
            weapon: self.weapon.as_ref()?.id,
            target: m.target,
            distance: f64::from(crate::combat::distance(player.eye(), s.point)),
            condition: s.condition,
            success: s.landed.or_else(|| s.prerolled_hit.map(|(_, h)| h)).unwrap_or(true),
            height: f64::from(s.point[2] - player.feet[2]),
            action: fnv_game::vats::VATS_ACTION_ATTACK,
        })
    }

    /// The classic style's selected target (actor, destructible/mine, or projectile), while
    /// targets are chosen.
    pub fn classic_target(&self) -> Option<ClassicTarget> {
        self.classic.selected.filter(|_| self.style == VatsStyle::Classic && self.phase == Phase::Marking)
    }

    /// The classic style's selected target (reference), while targets are chosen.
    pub fn selected(&self) -> Option<u32> {
        self.classic_target().and_then(ClassicTarget::ref_id)
    }

    /// The classic style's selected target and its current aim point (game space), for
    /// framing the targeting zoom (`crate::dialogue_zoom`).
    pub fn classic_target_point(&self, phys: &PhysState) -> Option<(FormId, [f32; 3])> {
        let target = self.classic_target()?;
        match target {
            ClassicTarget::Actor(a) => phys.world.actor_aim_point(a).map(|p| (FormId(a), p)),
            ClassicTarget::Object(o) => phys
                .world
                .ref_collision_middle(o)
                .or_else(|| self.preview.parts.first().filter(|_| self.preview.target == Some(target)).map(|p| p.spot.point))
                .map(|p| (FormId(o), p)),
            ClassicTarget::Projectile(_) => self.preview.parts.first().filter(|_| self.preview.target == Some(target)).map(|p| (FormId(0), p.spot.point)),
        }
    }

    /// The actors marked now (references).
    pub fn marked(&self) -> Vec<u32> {
        self.queue.marks().iter().map(|m| m.target.0).collect()
    }

    /// The shot `crate::combat` is to fire now: the point it goes straight at.
    pub fn take_shot(&mut self) -> Option<[f32; 3]> {
        self.shot.take()
    }

    /// Pre-rolled critical hit roll in `[0, 1)` for the shot `crate::combat::fire` is
    /// firing now, if Classic VATS pre-rolled it.
    pub fn take_shot_crit_roll(&mut self) -> Option<f32> {
        self.shot_crit_roll.take()
    }

    /// Pre-rolled dismemberment roll in `[0, 1)` for the shot `crate::combat::fire` is
    /// firing now, if Classic VATS pre-rolled it.
    pub fn take_dismember_roll(&mut self) -> Option<f32> {
        self.shot_dismember_roll.take()
    }

    /// Record the combat projectile id spawned for the active VATS attack (`crate::combat::fire`).
    pub fn note_projectile(&mut self, id: u64) {
        if self.phase == Phase::Firing {
            self.cam_projectile = Some(id);
        }
    }

    /// The combat projectile id spawned for the active VATS attack (`crate::kill_cam`).
    pub fn active_projectile(&self) -> Option<u64> {
        self.cam_projectile.filter(|_| self.phase == Phase::Firing)
    }

    /// `crate::combat`: the projectiles this frame's marked shots landed on, to end.
    pub fn take_shot_down(&mut self) -> Vec<(u64, FormId)> {
        std::mem::take(&mut self.downed)
    }

    /// Resolve Real Time's aim against what the normal gun cycle actually did.
    pub(crate) fn rt_gun_cycle(&mut self, weapon: FormId, was_winding: bool, winding: bool, trigger: bool, rounds: u32) -> Option<[f32; 3]> {
        let aim = self.rt_aim.take();
        if !self.rt_weapon_matches(weapon) {
            return None;
        }
        self.rt.as_mut()?.gun_cycle(aim, was_winding, winding, trigger, rounds)
    }

    pub(crate) fn rt_interrupt(&mut self, processed: u32) {
        if let Some(rt) = self.rt.as_mut() {
            rt.interrupt(processed);
        }
    }

    /// Equipment can change between Real Time's preview and the actual attack.
    pub(crate) fn rt_weapon_matches(&self, weapon: FormId) -> bool {
        self.weapon.as_ref().is_some_and(|w| w.id == weapon)
    }

    /// `crate::combat::melee`: a blow was struck; `aimed`: at the lit part (landed or
    /// missed), not an ordinary swing.
    pub(crate) fn rt_blow_out(&mut self, aimed: bool) {
        if let Some(rt) = self.rt.as_mut() {
            rt.blow_out(aimed);
        }
    }

    pub(crate) fn real_time_active(&self) -> bool {
        self.rt.is_some()
    }

    /// `crate::combat`: the throw it was handed has left the hand, or cannot.
    pub fn throw_left(&mut self) {
        self.throw_held = None;
    }

    /// Whether the mode's end waits for an explosive it sent ([`BLAST_SHOWN`],
    /// [`AFTER_BLAST`], [`BLAST_PATIENCE`]): one on its way to its mark, or one gone off a
    /// moment ago. One flying off from its mark is not waited for.
    fn blast_holds(&mut self, blast: crate::combat::VatsBlast) -> bool {
        if blast.went_off != self.blast_seen {
            self.blast_seen = blast.went_off;
            let thrown = self.weapon.as_ref().is_some_and(|w| w.style == AttackStyle::Thrown);
            let stays = if thrown { BLAST_SHOWN + AFTER_BLAST } else { AFTER_LAUNCHED_BLAST };
            self.blast_until = Some(self.now + stays);
            self.blast_since = None;
            info!("vats mode: the explosive went off; the mode stays {stays:.0} s more");
        }
        // The patience is for the explosive last sent, not for a long queue's first: it
        // starts over when none is on its way, when another leaves and when one goes off
        // (the owner's review of #2102: with a queue of grenades the mode ended while
        // the last one still flew).
        if blast.toward == 0 || blast.toward > self.blast_flying {
            self.blast_since = None;
        }
        self.blast_flying = blast.toward;
        if blast.toward > 0 {
            let since = *self.blast_since.get_or_insert(self.now);
            if self.now - since <= BLAST_PATIENCE {
                return true;
            }
            if self.blast_until.is_none() {
                info!("vats mode: the explosive has not gone off in {BLAST_PATIENCE:.0} s; the mode does not wait for it");
                self.blast_until = Some(self.now);
            }
        }
        self.blast_until.is_some_and(|until| self.now < until)
    }

    /// `crate::combat`: whether the queue asks for a reload this frame (#6480). The
    /// player's own Reload is held while the mode is on (§11.5).
    pub fn take_reload(&mut self) -> bool {
        std::mem::take(&mut self.reload_ask)
    }

    /// The magazine before the queue's next shot (§9.1, #6480; `fnv_combat::vats::
    /// magazine_step`): `Ok(false)` it fires, `Ok(true)` the queue waits for a reload
    /// (asked of `crate::combat` until it begins), `Err` the queue ends: no rounds to
    /// load, or a reload that did not begin within [`RELOAD_PATIENCE`]. `magazine` is
    /// `Combat::player_magazine` (loaded, spare, rounds a shot), `None` for a weapon
    /// without a magazine (melee, thrown): those never wait.
    fn magazine_holds(&mut self, magazine: Option<(u32, u32, u32)>, reloading: bool) -> Result<bool, &'static str> {
        self.reload_ask = false;
        let Some((loaded, spare, per_shot)) = magazine else {
            self.reload_since = None;
            return Ok(false);
        };
        match magazine_step(loaded, spare, per_shot, reloading) {
            MagazineStep::Fire => {
                if self.reload_since.take().is_some() {
                    info!("vats mode: reloaded, {loaded} rounds loaded; the queue goes on");
                }
                Ok(false)
            }
            MagazineStep::Reloading => {
                self.reload_since = Some(self.now);
                Ok(true)
            }
            MagazineStep::Reload => match self.reload_since {
                Some(since) if self.now - since > RELOAD_PATIENCE => {
                    self.reload_since = None;
                    Err("the weapon did not reload")
                }
                since => {
                    if since.is_none() {
                        info!("vats mode: {loaded} rounds loaded, {per_shot} a shot; reloading from {spare} spare");
                        self.stats.reloads += 1;
                        self.reload_since = Some(self.now);
                    }
                    self.reload_ask = true;
                    Ok(true)
                }
            },
            MagazineStep::Empty => {
                self.reload_since = None;
                Err("out of ammo")
            }
        }
    }

    /// Whether the firing waits for a throw still in the hand, no longer than
    /// [`THROW_PATIENCE`].
    fn throw_holds(&mut self) -> bool {
        match self.throw_held {
            Some(since) if self.now - since > THROW_PATIENCE => {
                info!("vats mode: the throw did not leave the hand in {THROW_PATIENCE:.0} s; the firing goes on");
                self.throw_held = None;
                false
            }
            held => held.is_some(),
        }
    }

    /// A melee mark's swing is due now: `crate::combat::melee` taps Use once (§16.2).
    pub fn take_swing(&mut self) -> bool {
        std::mem::take(&mut self.swing_now)
    }

    /// The melee mark being swung at: its actor, its point now, how close across the
    /// ground it must be for the blow to land on it (the weapon's reach plus
    /// [`CLOSE_SLACK`]) (§16.2), and whether the hit roll lets it land (§17.4).
    pub fn melee_mark(&self) -> Option<(u32, [f32; 3], f32, bool)> {
        // Real time: the lit part, when it is within the swing's reach (vats-mode.md §22).
        if let Some(rt) = self.rt.as_ref() {
            return rt.blow;
        }
        if self.phase != Phase::Firing {
            return None;
        }
        let w = self.weapon.as_ref().filter(|w| w.style == AttackStyle::Melee)?;
        let i = self.striking?;
        Some((self.queue.marks().get(i)?.target.0, self.spots.get(i)?.point, w.melee_reach + CLOSE_SLACK, self.blow_lands))
    }

    /// Take the pre-rolled critical hit roll in `[0, 1)` once for the marked target of the
    /// melee swing being struck, if Classic VATS pre-rolled it. Cleave/fan hits on other
    /// actors or subsequent hits on the same swing roll fresh RNG.
    pub fn take_melee_crit_roll(&mut self, target: FormId) -> Option<f32> {
        let marked = self.striking.and_then(|i| self.queue.marks().get(i)).is_some_and(|m| m.target == target);
        if self.phase != Phase::Firing || !marked {
            return None;
        }
        self.blow_crit_roll.take()
    }

    /// Take the pre-rolled dismemberment roll in `[0, 1)` once for the marked target of the
    /// melee swing being struck, if Classic VATS pre-rolled it.
    pub fn take_melee_dismember_roll(&mut self, target: FormId) -> Option<f32> {
        let marked = self.striking.and_then(|i| self.queue.marks().get(i)).is_some_and(|m| m.target == target);
        if self.phase != Phase::Firing || !marked {
            return None;
        }
        self.blow_dismember_roll.take()
    }

    /// Where the view's depth of field is focused (image-modifiers.md §8.4): the mark
    /// being shot while firing, the last marked while marking; none without a mark.
    pub fn focus(&self) -> Option<[f32; 3]> {
        match self.phase {
            Phase::Firing => self.shooting.and_then(|i| self.spots.get(i)).map(|s| s.point),
            Phase::Marking => self.spots.last().map(|s| s.point),
            _ => None,
        }
    }

    /// The AP the marks not yet started hold.
    pub fn reserved(&self) -> f32 {
        if !self.active() {
            return 0.0;
        }
        self.queue.marks().iter().skip(self.started).map(|m| m.cost).sum()
    }

    /// The clock's speed the mode asks for (`script::time_multiplier` multiplies it in).
    pub fn time_scale(&self) -> f32 {
        match (self.phase, self.entered_at) {
            // The classic style stops (or slows) the world at once (vats-classic.md §2).
            (Phase::Marking, _) if self.style == VatsStyle::Classic => self.classic.scale,
            (Phase::Marking, Some(t)) => time_scale_at((self.now - t) as f32),
            (Phase::Firing, _) => FIRE_SCALE,
            _ => 1.0,
        }
    }

    /// The clock's speed the mode's sounds follow (`audio_out::slowed_sound` of it): the
    /// clock's own, but while targets are chosen no slower than firing's [design, #3784: at
    /// marking's near stop every voice and shot played at the 0.4 floor for as long as the
    /// player took, 17 s in a player's report, and read as broken sound; at
    /// [`FIRE_SCALE`] they stay drawn out and lower, the owner's "like the base game",
    /// and can still be made out].
    pub fn sound_scale(&self) -> f32 {
        let clock = self.time_scale();
        if self.phase == Phase::Marking {
            clock.max(FIRE_SCALE)
        } else {
            clock
        }
    }

    /// The player's own aim down the sights runs on real time (§4, §11.5): marking in
    /// this style (the classic style does not aim). The sights come up and go down, the
    /// view turns and a scope sways at their usual pace while the world stays slowed
    /// [design: owner, #6873, "I don't want the aim down sight on the player to be
    /// slowed, allowing them to aim effectively when marking"]. Firing keeps the aim as
    /// it is and runs on the firing clock.
    pub fn aim_on_real_time(&self) -> bool {
        self.phase == Phase::Marking && self.style != VatsStyle::Classic
    }

    /// The look for the image-space pass (§5): the swipe's edge (a share of the screen
    /// width; graded to its left), the band on the edge, the wash over the screen, the
    /// grade's strength.
    pub fn look(&self) -> [f32; 4] {
        let since = |t: Option<f64>| t.map(|t| (self.now - t) as f32);
        // The classic style has no swipe and no wash: its grade comes in evenly over the
        // whole picture while the view narrows onto the target [design: the fork owner
        // 2026-11-10, "remove the screen's scanning and flash effect when enabling vats -
        // instead the color overlay should smoothly come in as the camera zooms"].
        // Only while targets are chosen: the queued attacks play in the picture's own
        // light.
        if self.style == VatsStyle::Classic {
            return classic_look_at(self.phase == Phase::Marking, since(self.entered_at), since(self.left_at));
        }
        look_at(self.active(), since(self.entered_at), since(self.left_at))
    }

    /// The marks to draw (§8, §17.5): one "x" and one chance for each actor and choice (the
    /// parts of one limb condition, #9449) with marks not yet fired, in the order first
    /// marked. Marks on the same part share a point,
    /// so drawing each would stack them; the chance shown is the newest mark's, the one
    /// Concentrated Fire has raised the most.
    fn drawn(&self) -> Vec<([f32; 3], f32)> {
        let skip = if self.phase == Phase::Firing { self.started } else { 0 };
        // The classic style shows what is queued on each part's own label while targets
        // are chosen (`draw_previews`).
        // Nor while its attacks play: nothing is drawn over the picture then.
        if self.style == VatsStyle::Classic {
            return Vec::new();
        }
        let mut seen: Vec<(u32, Option<u8>, Option<u16>)> = Vec::new();
        let mut out: Vec<([f32; 3], f32)> = Vec::new();
        for (m, s) in self.queue.marks().iter().zip(&self.spots).skip(skip).take(if self.active() { usize::MAX } else { 0 }) {
            let key = (m.target.0, m.part.filter(|_| s.condition.is_none()), s.condition);
            match seen.iter().position(|k| *k == key) {
                Some(i) => out[i].1 = s.chance,
                None => {
                    seen.push(key);
                    out.push((s.point, s.chance));
                }
            }
        }
        out
    }

    /// Draw a hit roll at `chance` percent without recording hit/miss stats yet (used when
    /// Classic VATS pre-rolls a mark before its `Shoot` camera).
    fn peek_roll(&mut self, chance: f32) -> (f32, bool) {
        let u = self.rng.get_or_insert(SplitMix(0x7A75_4D0D)).next_f32();
        let hit = forced_roll().unwrap_or_else(|| rolled_hit(chance, u));
        (u * 100.0, hit)
    }

    fn record_roll(&mut self, hit: bool) {
        if hit {
            self.hits += 1;
            self.stats.hits += 1;
        } else {
            self.misses += 1;
            self.stats.misses += 1;
        }
    }

    /// Roll a hit at `chance` percent (§17.4); the test aid `NVF_PLAY_TEST_VATS_ROLL`
    /// (`hit` or `miss`) decides instead. The roll, 0–100, and whether it hit.
    fn roll(&mut self, chance: f32) -> (f32, bool) {
        let (rolled, hit) = self.peek_roll(chance);
        self.record_roll(hit);
        (rolled, hit)
    }

    /// A number in `[0, 1)` from the separate crit/dismember pre-roll generator.
    fn next_crit_roll(&mut self) -> f32 {
        self.crit_rng.get_or_insert(SplitMix(0xC817_5475)).next_f32()
    }

    /// Two numbers in [0, 1) for where a miss goes.
    fn two(&mut self) -> (f32, f32) {
        let r = self.rng.get_or_insert(SplitMix(0x7A75_4D0D));
        (r.next_f32(), r.next_f32())
    }

    fn sound(&mut self, sfx: Option<&Sfx>, edid: &str) -> Option<FormId> {
        let sfx = sfx?;
        let by = self.sounds.get_or_insert_with(|| sfx.forms.sounds.iter().filter_map(|(&id, s)| s.edid.clone().map(|e| (e, id))).collect());
        let found = by.get(edid).copied();
        if found.is_none() {
            debug!("vats mode: no sound {edid}");
        }
        found
    }
}

/// The test aid `NVF_PLAY_TEST_VATS_ROLL`: `hit` or `miss` makes every roll come out so
/// (vats-mode.md §13), for checks about something other than the chance.
fn forced_roll() -> Option<bool> {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| match std::env::var("NVF_PLAY_TEST_VATS_ROLL").ok()?.trim() {
        "hit" => Some(true),
        "miss" => Some(false),
        other => {
            warn!("vats mode: NVF_PLAY_TEST_VATS_ROLL={other}: not hit or miss, rolls are rolled");
            None
        }
    })
}

/// A mark's chance to hit now, percent (§17.2): `cone` is the gun's cone in VATS
/// (`Combat::vats_cone`); a melee weapon has none.
fn chance_of(spot: &Spot, w: &InHand, eye: [f32; 3], cone: Option<f32>) -> f32 {
    let distance = crate::combat::distance(eye, spot.point);
    let cone = if w.style == AttackStyle::Melee { None } else { Some(cone.unwrap_or(0.0)) };
    let raw = raw_chance(&HitInputs { base: spot.base, size: spot.size, skill: w.skill, distance, cone_deg: cone }, &w.hit);
    final_chance(raw, |c| spot.perks.apply(c as f64) as f32, spot.perks.concentrated_fire.then_some(spot.earlier), &w.hit) * spot.seen.unwrap_or(1.0)
}

/// Whether the player's V.A.T.S. Throwables Use Visibility tweak scales this mode's
/// chances: on, with a thrown weapon that lands as itself (a knife, a spear: no grenade)
/// [design: docs/design/tweaks.md].
fn throw_sees(v: &VatsMode, combat: &Combat, script: Option<&ScriptState>) -> bool {
    let on = script.and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.tweaks.vats_throw_visibility);
    on && v.weapon.as_ref().is_some_and(|w| {
        w.style == AttackStyle::Thrown && combat.forms.chain(w.id, None).and_then(|c| c.projectile).and_then(|p| combat.forms.projectiles.get(&p)).is_some_and(|p| p.lands_as_weapon())
    })
}

/// How much of a part at `point` the eye sees: the share of seven points about it (the
/// middle and [`SEEN_SPREAD`] units off it each way) a line reaches [design].
fn part_seen(phys: &mut PhysState, eye: [f32; 3], point: [f32; 3]) -> f32 {
    share_seen(phys, eye, point, SEEN_SPREAD)
}

/// The share of seven points a line from the eye reaches: `point` and `s` units off it each way.
fn share_seen(phys: &mut PhysState, eye: [f32; 3], point: [f32; 3], s: f32) -> f32 {
    let offsets = [[0.0, 0.0, 0.0], [s, 0.0, 0.0], [-s, 0.0, 0.0], [0.0, s, 0.0], [0.0, -s, 0.0], [0.0, 0.0, s], [0.0, 0.0, -s]];
    let seen = offsets.iter().filter(|o| in_sight(phys, eye, [point[0] + o[0], point[1] + o[1], point[2] + o[2]])).count();
    seen as f32 / offsets.len() as f32
}

/// How far from the middle [`part_seen`] tries [design].
const SEEN_SPREAD: f32 = 8.0;

/// Whether the world hides all of a part at `point`: no line reaches its middle or
/// [`HIDDEN_SPREAD`] off it. A post or a wagon in the line of fire changed neither the part
/// the original aims at nor the box's chance [observed: #9886, 2026-12-24]; what it does for a
/// part wholly out of sight is not known [design].
fn hidden(phys: &mut PhysState, eye: [f32; 3], point: [f32; 3]) -> bool {
    share_seen(phys, eye, point, HIDDEN_SPREAD) == 0.0
}

/// How far from the middle [`hidden`] tries: past what a post in the way covers [design].
const HIDDEN_SPREAD: f32 = 24.0;

/// Every mark's chance again (the marks and the player move).
fn rechance(v: &mut VatsMode, combat: &Combat, eye: [f32; 3], mut script: Option<&mut ScriptState>, sim: &mut SimState) {
    let Some(w) = v.weapon.as_ref() else { return };
    let cone = combat.vats_cone;
    for (index, spot) in v.spots.iter_mut().enumerate() {
        let target = v.queue.marks().get(index).map_or(FormId(0), |mark| mark.target);
        spot.chance = live_chance(script.as_deref_mut(), sim, target, w, chance_of(spot, w, eye, cone));
    }
}

fn live_chance(script: Option<&mut ScriptState>, sim: &mut SimState, target: FormId, weapon: &InHand, vanilla: f32) -> f32 {
    crate::codemods::hook(script, sim, fnv_game::code_mod::Hook::HitChance { target, weapon: weapon.id }, vanilla)
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The seconds the player's own aim moves this frame (#6873): the game clock's `game`,
/// or the real clock's `real` while the mode keeps the aim on real time
/// ([`VatsMode::aim_on_real_time`]). A held clock (paused, a menu: `game` 0) holds the
/// aim too, and the aim never runs slower than the game clock.
pub fn aim_seconds(game: f32, real: f32, real_time: bool) -> f32 {
    if real_time && game > 0.0 {
        real.max(game)
    } else {
        game
    }
}

/// [`aim_seconds`] with the mode as it is (none: the game clock).
pub fn aim_seconds_in(mode: Option<&VatsMode>, game: f32, real: f32) -> f32 {
    aim_seconds(game, real, mode.is_some_and(VatsMode::aim_on_real_time))
}

/// The clock's speed `since` real seconds after entering: from 1 down to [`MARK_SCALE`]
/// over the swipe.
pub fn time_scale_at(since: f32) -> f32 {
    1.0 - (1.0 - MARK_SCALE) * smoothstep(since / ENTER_SWIPE)
}

/// The look ([`VatsMode::look`]) while the mode is on (`on`), `entered` real seconds after
/// entering, or `left` seconds after it went off.
pub fn look_at(on: bool, entered: Option<f32>, left: Option<f32>) -> [f32; 4] {
    match (on, entered, left) {
        (true, Some(t), _) if t < ENTER_SWIPE => {
            // The edge crosses from the left edge until the band behind it has left too.
            let edge = t / ENTER_SWIPE * (1.0 + BAND_WIDTH);
            [edge, BAND_STRENGTH, 0.0, 1.0]
        }
        (true, Some(t), _) => [2.0, 0.0, WASH_START * (1.0 - (t - ENTER_SWIPE) / ENTER_WASH).max(0.0), 1.0],
        (true, None, _) => [2.0, 0.0, 0.0, 1.0],
        (false, _, Some(t)) if t < LEAVE_FADE => [2.0, 0.0, 0.0, 1.0 - t / LEAVE_FADE],
        _ => [0.0; 4],
    }
}

/// The classic style's look ([`VatsMode::look`]): no swipe, band or wash; the grade's
/// strength eased in over the zoom's time (`crate::dialogue_zoom::VATS_IN_SECONDS`) and
/// faded out as Dead Eye's is.
pub fn classic_look_at(on: bool, entered: Option<f32>, left: Option<f32>) -> [f32; 4] {
    match (on, entered, left) {
        (true, Some(t), _) => [2.0, 0.0, 0.0, smoothstep(t / crate::dialogue_zoom::VATS_IN_SECONDS)],
        (true, None, _) => [2.0, 0.0, 0.0, 1.0],
        (false, _, Some(t)) if t < LEAVE_FADE => [2.0, 0.0, 0.0, 1.0 - t / LEAVE_FADE],
        _ => [0.0; 4],
    }
}

/// The band's width behind the edge, a share of the screen width (the shader's
/// `VATS_BAND`) [design].
pub const BAND_WIDTH: f32 = 0.22;

/// The player's Action Points: (current, maximum, damage); `None` without the script
/// runtime. The maximum counts the temporary modifiers, as the HUD's bar does.
fn player_ap(script: Option<&mut ScriptState>, sim: &mut SimState) -> Option<(f32, f32, f32)> {
    let rt = script.and_then(|s| s.rt.as_mut())?;
    with_world(rt, sim, |rt| {
        let [base, modifier, damage] = fnv_game::functions::actor_value_parts(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS).ok()?;
        let max = base + modifier + fnv_game::functions::actor_value_temporary(&rt.game, FormId::PLAYER_REF, ACTION_POINTS);
        Some(((max - damage) as f32, max as f32, damage as f32))
    })
}

/// The Action Points the player has to mark with: unlimited in god mode, where an attack
/// takes none (`fnv_game::functions::actor::god_spares`) [design: owner decision
/// 2026-11-15, issue #2743]; unlimited too without the script runtime.
fn ap_to_mark(script: Option<&mut ScriptState>, sim: &mut SimState) -> f32 {
    if crate::combat::god_mode() {
        return f32::INFINITY;
    }
    player_ap(script, sim).map_or(f32::INFINITY, |a| a.0)
}

/// A mark set: on a body part [observed: `o50f_vats_sounds_9480`, 6 of 6]; on a whole actor,
/// an object or a projectile the same [hypothesis] (docs/design/vats-mode.md §10, #9480).
const MARK_SOUND: &str = "UIVATSMove";
/// Another body part chosen [observed: `o50w_vats_part_sound_9480`].
const PART_SOUND: &str = "UIVATSSelectTargetPart";
/// The right click: a mark taken back, 3 of 3, and beside `UIVATSExit` when it leaves with
/// none [observed: `o50f_vats_sounds_9480`].
const UNMARK_SOUND: &str = "UIMenuCancel";

/// The sound side of [`update`].
#[derive(SystemParam)]
struct Sounds<'w> {
    sfx: Option<Res<'w, Sfx>>,
    play: MessageWriter<'w, PlaySound>,
    loops: MessageWriter<'w, LoopSound>,
    /// A helper's shot (§18.2).
    fire: MessageWriter<'w, ActorFire>,
}

impl Sounds<'_> {
    fn play(&mut self, vats: &mut VatsMode, edid: &str) {
        if let Some(sound) = vats.sound(self.sfx.as_deref(), edid) {
            info!("vats mode: sound {edid}");
            self.play.write(PlaySound { sound, at: None });
        }
    }

    fn looping(&mut self, vats: &mut VatsMode, on: bool) {
        if let Some(sound) = vats.sound(self.sfx.as_deref(), "UIVATSLoop") {
            self.loops.write(LoopSound { sound, on });
        }
    }
}

/// Shift is held (for the Shift Ignores Friendly V.A.T.S. tweak, read by [`barred`])
/// [design: docs/design/tweaks.md].
static SHIFT_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The keys the mode takes (after the frame's input, test aids and script locks), and
/// what it holds back from the rest of the game (§11.5): the trigger, reloading and Ammo
/// Swap while it is on. Aiming down the sights is the player's while marking (a tap of
/// Block unmarks instead) and, in Dead Eye first person, while firing; Dead Eye in third
/// person raises a gun's sights by the mark's distance, and Classic VATS playback raises
/// a sighted gun's sights from frame 1. V with the weapon away draws it.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn read_keys(
    input: ControlInput,
    real: Res<Time<Real>>,
    (state, style, lobby): (Res<State<PlayState>>, Option<Res<VatsStyle>>, Option<Res<crate::lobby_settings::LobbySettings>>),
    (locks, idle_hold): (Res<ControlLocks>, Option<Res<crate::control::IdleHold>>),
    mut vats: ResMut<VatsMode>,
    mut control: ResMut<PlayerControl>,
    (player, mut intent): (Res<Player>, ResMut<MoveIntent>),
    mut sounds: Sounds,
    (tweaks, scroll): (Option<Res<crate::tweaks::TweakSettings>>, Option<Res<bevy::input::mouse::AccumulatedMouseScroll>>),
    mut tiles: Option<ResMut<crate::tiles::vats_menu::VatsTiles>>,
    menu_key: Option<ResMut<crate::flashlight::MenuKeyHold>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    vats.classic_exit = false;
    let playing = *state.get() == PlayState::Playing && !input.suppressed();
    SHIFT_HELD.store(input.keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]), std::sync::atomic::Ordering::Relaxed);
    if vats.phase == Phase::Off {
        vats.aimed_before = control.aiming;
    }
    // [design, #8933] The drink owns weapon, view and aim after enforce_locks.
    // Discard pending changes here so they cannot replay when the drink ends.
    let drinking = crate::control::drink_frozen(idle_hold.as_deref());
    // The player's tweak: a weapon the mode drew goes away again when nothing was fired
    // [design: docs/design/tweaks.md].
    if std::mem::take(&mut vats.put_away) && !drinking && tweaks.as_ref().is_some_and(|t| t.vats_keeps_holstered) && vats.phase == Phase::Off {
        control.weapon_out = false;
        info!("vats mode: the weapon it drew is put away again, nothing was fired (tweak)");
    }
    // The player's tweak: the firing in first person, the view given back after [design: docs/design/tweaks.md].
    let first_person = tweaks.as_ref().is_some_and(|t| t.first_person_vats);
    if drinking {
        vats.pov_before = None;
    } else if first_person && vats.phase == Phase::Firing && vats.pov_before.is_none() {
        vats.pov_before = Some(control.pov);
        control.pov = crate::control::Pov::First;
    } else if vats.phase == Phase::Off {
        if let Some(p) = vats.pov_before.take() {
            control.pov = p;
        }
    }
    // The player's tweak: entered not aiming, every shot from the hip [design: docs/design/tweaks.md].
    let hip_fire = tweaks.as_ref().is_some_and(|t| t.vats_hip_fire) && !vats.aimed_before;
    let pressed = |c: Control| playing && input.just_pressed(c);
    let now = real.elapsed_secs_f64();
    vats.keys = Keys { toggle: pressed(Control::Vats), mark: pressed(Control::Use), unmark: false, accept: pressed(Control::Activate), target_step: 0, part_step: 0, special: false, hover_part: None, pointer_moved: false, ray: None, near_part: None };
    vats.pad = input.controller();
    // The controller's Return (B) on the classic screen, and a click on the screen's
    // Return button, read below.
    let mut pad_return = false;
    let mut clicked_return = false;
    // The classic style (vats-classic.md §4, §5): the movement controls choose, left and
    // right the target, forward and back the part; the player stands still.
    if !drinking && vats.holds_view() {
        if vats.phase == Phase::Marking && vats.pad {
            // A controller: the menu file's own buttons [documented: vats_menu.xml,
            // `_xbox_button`: A accepts, B returns, Y is the special attack, the right
            // trigger selects, the left stick is Body Part and the right stick Target],
            // whatever the game's controls are bound to.
            let button = |b: GamepadButton| playing && input.pads.iter().any(|g| g.just_pressed(b));
            vats.keys.accept = button(GamepadButton::South);
            vats.keys.mark = button(GamepadButton::RightTrigger2);
            vats.keys.special = button(GamepadButton::North);
            pad_return = button(GamepadButton::East);
            // The right stick, pushed left or right: the target before or after, once a push.
            // Retain physical history; filter only the action so a switching hold
            // cannot become a delayed target step [design, #2200; pad::update_stick_buttons].
            let direction = |x: f32| if x >= crate::pad::STICK_PRESS { 1 } else if x <= -crate::pad::STICK_PRESS { -1 } else { 0 };
            let way = direction(if playing { input.pads.physical_stick(false).x } else { 0.0 });
            if playing && way != vats.stick_was {
                vats.keys.target_step = direction(crate::pad::stick(&input.pads, false).x);
            }
            vats.stick_was = way;
            // The left stick, pushed any way: the part that lies that way on the screen
            // from the selected one [design: the file names the stick, not the rule]; where
            // none does, the part before (up, left) or after (down, right).
            use crate::pad::StickDir;
            let pushed = input.stick_buttons().as_ref().filter(|_| playing).and_then(|s| StickDir::ALL.into_iter().find(|d| s.just_pressed(*d)));
            if let Some(d) = pushed {
                let (dir, step) = match d {
                    StickDir::Up => ((0.0, -1.0), -1),
                    StickDir::Down => ((0.0, 1.0), 1),
                    StickDir::Left => ((-1.0, 0.0), -1),
                    StickDir::Right => ((1.0, 0.0), 1),
                };
                match tiles.as_deref().filter(|t| t.drawn).and_then(|t| t.toward(dir)) {
                    Some(i) => vats.keys.hover_part = Some(i),
                    None => vats.keys.part_step = step,
                }
            }
        } else if vats.phase == Phase::Marking {
            vats.keys.target_step = i32::from(pressed(Control::SlideRight)) - i32::from(pressed(Control::SlideLeft));
            vats.keys.part_step = i32::from(pressed(Control::Back)) - i32::from(pressed(Control::Forward));
            // Mouse wheel cycles body parts on the classic target screen (wheel up = previous,
            // matching Forward; wheel down = next, matching Back). Smooth-scroll pixel deltas
            // accumulate to `WHEEL_PIXELS_PER_PART` per notch so trackpads do not spin every frame.
            if playing {
                if let Some(s) = scroll.as_deref().filter(|s| s.delta.y != 0.0) {
                    match s.unit {
                        bevy::input::mouse::MouseScrollUnit::Line => {
                            vats.classic.wheel_pixels = 0.0;
                            if vats.keys.part_step == 0 {
                                vats.keys.part_step = if s.delta.y > 0.0 { -1 } else { 1 };
                            }
                        }
                        bevy::input::mouse::MouseScrollUnit::Pixel => {
                            vats.classic.wheel_pixels += s.delta.y;
                            if vats.classic.wheel_pixels.abs() >= WHEEL_PIXELS_PER_PART {
                                let dir = if vats.classic.wheel_pixels > 0.0 { -1 } else { 1 };
                                vats.classic.wheel_pixels %= WHEEL_PIXELS_PER_PART;
                                if vats.keys.part_step == 0 {
                                    vats.keys.part_step = dir;
                                }
                            }
                        }
                    }
                }
            } else {
                vats.classic.wheel_pixels = 0.0;
            }
            // The control R is by default queues the weapon's special attack [documented:
            // vats_menu.xml binds the key R to its special attack button; design: the
            // control and not the key, so a rebound layout keeps one key for it;
            // vats-classic.md §9].
            vats.keys.special = pressed(Control::ReadyItem);
            // The pointer on the target screen (vats-classic.md §11): coming onto a part
            // selects it, and a click on one of the file's arrows or buttons does what
            // that stands for instead of queueing an attack (`vats_menu::click`).
            if let Some(t) = tiles.as_deref_mut().filter(|t| t.drawn) {
                // The test aid's pointer, which may click as it arrives.
                if t.aid_fire(now as f32) {
                    vats.keys.mark = true;
                }
                vats.keys.pointer_moved = t.hover_moved;
                vats.keys.hover_part = t.hover.filter(|_| t.hover_moved);
                vats.keys.near_part = t.near.filter(|_| t.hover_moved);
                vats.keys.ray = t.ray.filter(|_| t.hover_moved);
                if vats.keys.mark {
                    use crate::tiles::vats_menu::Click;
                    // Where the pointer is at the click, against the boxes as last drawn:
                    // the hover (`t.arrow`) is of the frame before, and a pointer that
                    // came onto an arrow and clicked at once queued an attack (#2657).
                    let pointer = t.aid_pointer.or_else(|| windows.single().ok().and_then(|w| w.cursor_position()).map(|p| (p.x, p.y)));
                    let (arrow, button) = t.clicked(pointer);
                    let what = crate::tiles::vats_menu::click(arrow, button, !vats.queue.is_empty());
                    info!("vats mode: classic: a click on the target screen: {what:?} (the hover of the frame before: arrow {:?})", t.arrow);
                    vats.keys.mark = what == Click::Queue;
                    match what {
                        Click::Target(step) => vats.keys.target_step = step,
                        Click::Accept => vats.keys.accept = true,
                        Click::Return => clicked_return = true,
                        Click::Special => vats.keys.special = true,
                        Click::Queue | Click::Nothing => {}
                    }
                }
            }
        }
        let mut i = *intent;
        (i.forward, i.right, i.jump) = (0.0, 0.0, false);
        intent.set_if_neq(i);
        if vats.phase != Phase::Marking || vats.pad {
            vats.classic.wheel_pixels = 0.0;
        }
    } else {
        vats.classic.wheel_pixels = 0.0;
    }
    // Any other action ends the mode (§11.8), here before activation, so an E with
    // nothing marked reaches what is under the crosshair.
    // (While the classic style chooses targets, Ready / Reload is its special attack's.)
    let classic_marking = vats.phase == Phase::Marking && vats.style == VatsStyle::Classic;
    // With a controller none of the game's controls leaves the classic screen: its
    // buttons are the screen's own, and B returns.
    let pad_screen = classic_marking && vats.pad;
    // A Menu Mode press made in the mode is the mode's own: it leaves (below), or on the
    // controller's classic screen, where B is both Menu Mode and the screen's Return, it
    // returns. Used up, so its release opens no Pip-Boy and its hold switches no
    // flashlight (`crate::flashlight`) [design, #2311: B, a controller's back button, left
    // the mode and opened the Pip-Boy on its release; Tab the same]. While a kill camera
    // plays, Menu Mode and Wait pass through so opening a menu ends both VATS and the
    // camera together, and Quick Save / Load do not cut VATS off mid-camera.
    // Classic VATS playback is a committed sequence: non-menu action keys never cancel
    // it, while Menu Mode, Wait, and Quick Load pass through so opening a menu or loading
    // ends VATS via `!playing` in `update`, and Quick Save ends playback unless a kill
    // camera is playing.
    let kill_playing = input.kill_cam.as_deref().is_some_and(|k| k.kill_playing());
    if !kill_playing && !vats.classic_firing() && vats.phase != Phase::Off && pressed(Control::MenuMode) {
        if let Some(mut hold) = menu_key {
            hold.consume();
        }
    }
    // A drink leaves the exit to update, even on a frame with a leaving key.
    let leave = if drinking || kill_playing {
        None
    } else if vats.classic_firing() {
        pressed(Control::QuickSave).then_some(Control::QuickSave)
    } else {
        leaving_press(vats.phase, vats.queue.len(), |c| pressed(c) && !pad_screen && !(classic_marking && c == Control::ReadyItem))
    };
    if let Some(c) = leave {
        vats.now = now;
        vats.keys = Keys::default();
        end(&mut vats, &format!("{} pressed", crate::bindings::label(c)), &mut sounds);
    }
    // Block while marking: a tap unmarks, a hold aims (the aim waits out the tap). The
    // classic style has no aiming: the press takes the last attack back at once.
    if drinking {
        vats.block_at = None;
    } else if vats.phase == Phase::Marking && vats.style == VatsStyle::Classic {
        vats.keys.unmark = if vats.pad { pad_return } else { pressed(Control::Block) || clicked_return };
        vats.block_at = None;
        control.aiming = false;
    } else if vats.phase == Phase::Marking {
        if pressed(Control::Block) {
            vats.block_at = Some(now);
        }
        let held_for = vats.block_at.map(|t| (now - t) as f32);
        let tap = held_for.is_some_and(|h| h < UNMARK_TAP);
        if tap && playing && input.just_released(Control::Block) {
            vats.keys.unmark = true;
        }
        if !(playing && input.pressed(Control::Block)) {
            vats.block_at = None;
        }
        if tap {
            control.aiming = false;
        }
    } else {
        vats.block_at = None;
    }
    // Classic VATS checks for a target in `update` before drawing a holstered weapon
    // (`vats.draw_weapon`); Dead Eye draws at once.
    let waiting_for_host = lobby.as_ref().is_some_and(|l| l.waiting_for_vats_style_lock());
    if waiting_for_host && vats.phase == Phase::Off && vats.rt.is_none() {
        vats.keys.toggle = false;
    }
    let requested_draw = std::mem::take(&mut vats.draw_weapon);
    let in_use = classic::in_use(style.as_deref().copied().unwrap_or_default(), lobby.as_deref());
    let draw_now = !waiting_for_host && (requested_draw || (vats.keys.toggle && in_use != VatsStyle::Classic));
    if vats.phase == Phase::Off && vats.rt.is_none() && playing && draw_now && !control.weapon_out && !locks.fighting && !drinking {
        control.weapon_out = true;
        vats.drew_weapon = true;
        if in_use == VatsStyle::RealTime {
            vats.fired = 0;
        }
        vats.phase = Phase::Drawing;
        vats.drawing_at = Some(now);
        vats.keys.toggle = false;
        info!("vats mode: drawing the weapon first");
    }
    if vats.holds_input() {
        // Held back, not let go: a Use still held when the mode ends fires (#9034). Only a
        // trigger held before the mode took Use for itself: while it chooses targets (or
        // draws the weapon first), a new Use is its mark key, and a mark press still held
        // when the mode ends another way is no shot (peer review on #9076). During the
        // playback any press is held back.
        if vats.phase != Phase::Firing && input.just_pressed(Control::Use) {
            control.trigger = false;
            control.trigger_suspended = false;
        } else {
            control.suspend_trigger();
        }
        control.reload = false;
        control.ammo_swap = false;
        if vats.classic_firing() {
            control.ready_held = None;
        }
    }
    if drinking {
        vats.sights_up = None;
        return;
    }
    match vats.phase {
        Phase::Drawing => control.aiming = false,
        Phase::Firing => {
            let gun = vats.weapon.as_ref().filter(|w| matches!(w.style, AttackStyle::Single | AttackStyle::Burst { .. }));
            match gun.map(|w| w.sight_fov) {
                Some(_) if hip_fire => {
                    if vats.sights_up != Some(false) {
                        vats.sights_up = Some(false);
                        info!("vats mode: fires from the hip (entered not aiming, tweak)");
                    }
                    control.aiming = false;
                }
                // Classic VATS playback raises a sighted gun's sights from frame 1,
                // whatever the distance or camera perspective (`control.cinematic` is not
                // set until `kill_cam::update` runs in `PlaySet::Activation`).
                Some(fov) if vats.style == VatsStyle::Classic => {
                    let up = fov > 0.0;
                    if vats.sights_up != Some(up) {
                        vats.sights_up = Some(up);
                        info!("vats mode: classic playback, the sights {}", if up { "up" } else { "down (no Sight FOV)" });
                    }
                    control.aiming = up;
                }
                // The body's clips show it: a gun's sights up for a far mark, from the hip
                // for a near one, as the NPCs fire (`crate::combat::aims_down_sights`).
                Some(fov) if control.third_person_view() => {
                    let away = vats.spots.get(vats.aim_mark).map(|s| crate::combat::distance(player.eye(), s.point));
                    let up = away.is_some_and(|d| crate::combat::aims_down_sights(vats.sights_up == Some(true), d, fov));
                    if vats.sights_up != Some(up) {
                        vats.sights_up = Some(up);
                        let how = if up { "aims down the sights (beyond 20 m)" } else { "fires from the hip (within 20 m)" };
                        info!("vats mode: third person, mark {} {:.0} units away: {how}", vats.aim_mark + 1, away.unwrap_or(0.0));
                    }
                    control.aiming = up;
                }
                // First person: the player's own aim (a scope stays usable).
                Some(_) => {}
                None => control.aiming = false,
            }
        }
        _ => {}
    }
}

/// What [`update`] reads for the classic style: the two settings, the cameras' state, and
/// the player camera for frustum target discovery.
#[derive(SystemParam)]
struct ClassicIn<'w, 's> {
    style: Res<'w, VatsStyle>,
    /// The host's V.A.T.S. style lock in a co-op session beats `style` ([`classic::in_use`]).
    lobby: Option<Res<'w, crate::lobby_settings::LobbySettings>>,
    slowdown: Res<'w, VatsSlowdown>,
    kill_cam: Option<Res<'w, crate::kill_cam::KillCam>>,
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<PlayerCamera>>,
    p4b: Option<Res<'w, crate::codemod_p4b::Phase4bBridge>>,
}

/// The combat state `update` reads: the projectiles and shots, the weapon's clip, the
/// actors' parts and the mines.
type CombatIn<'w> = (Option<Res<'w, Combat>>, Res<'w, WeaponAnim>, Res<'w, ActorParts>, Option<Res<'w, crate::mines::Mines>>);

/// The mode's work for the frame; before `crate::combat::fire`, which fires the shot asked
/// for ([`VatsMode::take_shot`]).
#[allow(clippy::too_many_arguments)]
fn update(
    (real, time): (Res<Time<Real>>, Res<Time>),
    (state, settings): (Res<State<PlayState>>, ClassicIn),
    mut vats: ResMut<VatsMode>,
    (combat, anim, parts, mines): CombatIn,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    mut phys: ResMut<PhysState>,
    mut player: ResMut<Player>,
    (control, stance): (Res<PlayerControl>, Option<Res<crate::stance::StanceMotion>>),
    (locks, idle_hold): (Res<ControlLocks>, Option<Res<crate::control::IdleHold>>),
    mut hud: ResMut<HudMessage>,
    mut sounds: Sounds,
    (mut touch, place): (touch::Consumer, crate::script::ScriptPlace),
) {
    let ClassicIn { style, lobby, slowdown, kill_cam, cameras, p4b } = settings;
    let style = &classic::in_use(*style, lobby.as_deref());
    let waiting_for_host = lobby.as_ref().is_some_and(|l| l.waiting_for_vats_style_lock());
    let frustum = cameras.single().ok().and_then(|(c, t)| EntryFrustum::from_camera(c, t));
    let v = &mut *vats;
    let was_firing = v.phase == Phase::Firing;
    v.now = real.elapsed_secs_f64();
    v.player_rate = kill_cam.as_deref().and_then(|k| k.player_scale()).unwrap_or(1.0);
    v.shot = None;
    v.shot_crit_roll = None;
    v.shot_dismember_roll = None;
    let mut keys = std::mem::take(&mut v.keys);
    let playing = *state.get() == PlayState::Playing;
    let dead = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(FormId::PLAYER_REF));
    // A conversation (a forced greeting too) or a script's menu, caught before the state
    // follows it (§11.8).
    let held = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.in_menu());
    let Some(combat) = combat else { return };
    // Left without firing, the classic style gives the view back (vats-classic.md §5).
    // It turns back as it turned onto the target, in real time, while the field of view
    // widens again (`crate::dialogue_zoom`), instead of jumping there [design: the fork
    // owner's playtest, 2026-11-10]; the mouse has the view again once it is there.
    // Not behind a loading screen nor after one (a load, a door): the view there is the
    // game's, and the mouse and the movement are not held for a turn back to a heading
    // of another place ([`restore_stands`]).
    if v.classic.restore.is_some() && !restore_stands(*state.get() == PlayState::Loading, player.feet, v.classic.entry_feet) {
        info!("vats mode: the view is not turned back (a load or a move meanwhile)");
        v.classic.restore = None;
    }
    if let Some((heading, pitch)) = v.classic.restore {
        let dt = real.delta_secs();
        player.heading = classic::ease_angle(player.heading, heading, classic::TURN_RATE, dt);
        player.pitch = classic::ease_angle(player.pitch, pitch, classic::TURN_RATE, dt);
        let off = |a: f32, b: f32| (a - b + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        if v.phase != Phase::Off || (off(player.heading, heading).abs() < RESTORE_WITHIN && off(player.pitch, pitch).abs() < RESTORE_WITHIN) {
            if v.phase == Phase::Off {
                (player.heading, player.pitch) = (heading, pitch);
            }
            v.classic.restore = None;
        }
    }
    // A gun's magazine short of the queue's next shot: the queue reloads and waits, or
    // ends with nothing to load (§9.1, #6480). Not before the firing, nor once every shot
    // has left.
    let shots_left = v.phase == Phase::Firing && matches!(&v.run, Some(Run::Volley(vo)) if !vo.all_fired());
    let gun = v.weapon.as_ref().is_some_and(|w| matches!(w.style, AttackStyle::Single | AttackStyle::Burst { .. }));
    // Mark and Fire never reloads mid-queue: its marks stop at the rounds loaded, and a
    // magazine run dry anyway ends the queue (`entry_queue`).
    let magazine = (if shots_left && gun { combat.player_magazine(&sim) } else { None })
        .map(|(loaded, spare, per_shot)| (loaded, if v.style == VatsStyle::Classic { spare } else { 0 }, per_shot));
    let (reload_wait, reload_stop) = match v.magazine_holds(magazine, combat.player_reloading()) {
        Ok(wait) => (wait, None),
        Err(why) => (false, Some(why)),
    };
    let drinking = crate::control::drink_frozen(idle_hold.as_deref());
    // What ends the mode whatever it is doing (§9.3, §11.6, §11.8).
    let stop = if !playing {
        Some("a menu opened")
    } else if dead {
        Some("the player died")
    } else if held {
        Some("a conversation or a script's menu began")
    } else if v.phase == Phase::Drawing && waiting_for_host {
        Some("waiting for the host's V.A.T.S. style lock")
    } else if v.phase == Phase::Drawing && !control.weapon_out {
        Some("the weapon was put away")
    } else if v.phase == Phase::Drawing && v.drawing_at.is_some_and(|t| v.now - t > f64::from(DRAW_LIMIT)) {
        Some("the weapon did not come out")
    } else if locks.fighting {
        Some("a script disabled fighting")
    } else if drinking {
        Some(crate::control::idle_hold_why(idle_hold.as_deref()))
    } else if v.active()
        && !v.run.as_ref().is_some_and(Run::all_fired)
        && v.weapon.as_ref().map(|w| w.id) != combat.player_weapon().filter(|_| control.weapon_out)
    {
        // (The last throw spends the last one carried: then the weapon goes, §16.3.)
        Some("the weapon left the hand")
    } else {
        reload_stop
    };
    match (v.phase, stop) {
        (Phase::Off, _) => {
            // Not while sprinting: a sprint's AP do not come back during it (`crate::sprint`).
            let sprinting = stance.as_deref().is_some_and(|s| s.sprinting);
            // Nor while a menu holds game logic: under `--menu-pause living` the virtual
            // clock runs in the Pip-Boy, a container or barter, which hold the runtime's
            // effects, radiation and needs (`Game::tick`); the AP waits with them (#7009).
            let logic_held = crate::pause::game_logic_held_in(*state.get(), script.as_deref());
            if logic_held != v.regen_held {
                v.regen_held = logic_held;
                if let Some((now, max, damage)) = player_ap(script.as_deref_mut(), &mut sim).filter(|a| a.2 > 0.0) {
                    let what = if logic_held { "held (game logic stands still)" } else { "goes on" };
                    info!("vats mode: AP regeneration {what} at {now:.1} of {max:.0} AP ({damage:.1} spent)");
                }
            }
            // Nor in real-time V.A.T.S., whose AP drain instead (`realtime`, §22).
            let regen_dt = if v.rt.is_some() { 0.0 } else { regen_seconds(sprinting, logic_held, time.delta_secs()) };
            if let Some(m) = regenerate(script.as_deref_mut(), &mut sim, combat.rules.ap_restore_rate, regen_dt) {
                if v.regen_mult != Some(m) && (v.regen_mult.is_some() || m != 1.0) {
                    info!("vats mode: AP regenerates at {m:.2} x (the Action Point Regen perks)");
                }
                v.regen_mult = Some(m);
            }
            // Real Time starts or ends at once; a drink in hand turns the start down as the rest.
            if keys.toggle && (v.rt.is_some() || (!waiting_for_host && *style == VatsStyle::RealTime && !drinking)) {
                v.rt_ask = true;
            } else if keys.toggle && !waiting_for_host {
                let allowed = playing && !dead && !held && !locks.fighting;
                if allowed && drinking {
                    info!("vats mode: turned down, {}", crate::control::idle_hold_why(idle_hold.as_deref()));
                } else {
                    (v.style, v.classic.scale) = (*style, classic::clock_scale(slowdown.0));
                    if !control.weapon_out && *style == VatsStyle::Classic {
                        // Classic VATS while holstered: confirm weapon, rounds, and at least one
                        // target in sight BEFORE requesting a draw (`v.draw_weapon`).
                        match validate_enter(*style, &combat, script.as_deref_mut(), &mut sim, phys.world.params.gravity, allowed) {
                            Ok(ready) => {
                                let melee = ready.weapon.style == AttackStyle::Melee;
                                let (_, first, missed) = classic_targets_for(ready.weapon.reach, melee, classic_entry_dir(&control, &player), frustum, &combat, mines.as_deref(), p4b.as_deref(), script.as_deref_mut(), &mut sim, &mut phys, player.eye());
                                if first.is_some() {
                                    v.draw_weapon = true;
                                } else {
                                    v.stats.refused += 1;
                                    sounds.play(v, "UIVATSEnterFail");
                                    info!("vats mode: refused: no target in sight (classic): {}", missed.text(CLASSIC_FRONT));
                                }
                            }
                            Err(why) => refuse_enter(v, why, &mut hud, &mut sounds),
                        }
                    } else {
                        let entry_ap = try_enter(v, &combat, script.as_deref_mut(), &mut sim, phys.world.params.gravity, allowed, &mut hud, &mut sounds);
                        classic_enter(v, &combat, &parts, mines.as_deref(), p4b.as_deref(), frustum, script.as_deref_mut(), &mut sim, &mut phys, &player, &control, entry_ap, &mut sounds);
                    }
                }
            }
        }
        (_, Some(why)) => end(v, why, &mut sounds),
        (Phase::Drawing, None) => {
            if keys.toggle {
                v.phase = Phase::Off;
                v.put_away |= std::mem::take(&mut v.drew_weapon);
                info!("vats mode: entering cancelled");
            } else if anim.ready && control.weapon_out && *style == VatsStyle::RealTime {
                v.phase = Phase::Off;
                v.rt_ask = true;
            } else if anim.ready && control.weapon_out {
                v.phase = Phase::Off;
                (v.style, v.classic.scale) = (*style, classic::clock_scale(slowdown.0));
                let entry_ap = try_enter(v, &combat, script.as_deref_mut(), &mut sim, phys.world.params.gravity, true, &mut hud, &mut sounds);
                classic_enter(v, &combat, &parts, mines.as_deref(), p4b.as_deref(), frustum, script.as_deref_mut(), &mut sim, &mut phys, &player, &control, entry_ap, &mut sounds);
                if v.phase == Phase::Off {
                    v.put_away |= std::mem::take(&mut v.drew_weapon);
                }
            }
        }
        (Phase::Marking, None) => {
            follow(v, &phys, &combat);
            rechance(v, &combat, player.eye(), script.as_deref_mut(), &mut sim);
            // A finger request is consumed here, not by a separate effect writer.
            // Preview and mark_actor retain the same actor/part/AP legality rules.
            let direct = touch.take(v, &mut phys, &keys);
            let direct_part = direct.selection.filter(|s| sim.present(s.actor) && barred(v, script.as_deref_mut(), &mut sim, s.actor).is_ok());
            if direct.selection.is_some() && direct_part.is_none() { touch.refuse(); }
            if let Some(s) = direct_part {
                let target = ClassicTarget::Actor(s.actor);
                if v.style == VatsStyle::Classic && v.classic.selected != Some(target) {
                    v.classic.selected = Some(target);
                    v.classic.part_set = None;
                }
                (keys.hover_part, keys.near_part, keys.ray) = (None, None, None);
            }
            if direct.fire { keys.accept = true; }
            let chosen = if v.style == VatsStyle::Classic {
                classic_frame(v, &keys, &combat, &parts, mines.as_deref(), p4b.as_deref(), script.as_deref_mut(), &mut sim, &mut phys, &mut player, &control, real.delta_secs(), !direct.hold_camera || direct_part.is_none(), &mut sounds)
            } else {
                // A finger selects a real ray-hit actor for this preview only.
                // Mark and Fire has no Classic target list or camera follow.
                direct_part.map(|s| (ClassicTarget::Actor(s.actor), 0))
            };
            // (The classic style has ended the mode when no target is left.)
            let on = v.phase == Phase::Marking;
            if on {
                preview(v, &combat, &parts, mines.as_deref(), p4b.as_deref(), script.as_deref_mut(), &mut sim, &mut phys, &player, &control, chosen);
            }
            let direct_part = direct_part.filter(|s| {
                let target = ClassicTarget::Actor(s.actor);
                (v.style == VatsStyle::DeadEye || v.classic_target() == Some(target)) && v.preview.target == Some(target)
            });
            let direct_part = direct_part.and_then(|s| {
                let i = v.preview.parts.iter().position(|p| p.covers(s.part))?;
                if v.style == VatsStyle::Classic {
                    v.classic.part = i;
                    v.classic.part_set = Some(ClassicTarget::Actor(s.actor));
                }
                for (n, p) in v.preview.parts.iter_mut().enumerate() { p.under = n == i; }
                // The choice's own aim, whose chance is shown, whichever of its parts is touched.
                Some(touch::Selection { part: v.preview.parts[i].part, ..s })
            });
            if direct.selection.is_some() && direct_part.is_none() { touch.refuse(); }
            if !on {
            } else if let Some(s) = direct_part.filter(|s| s.queue) {
                // Selection never accepts. In enhanced mode only touch Fire requests
                // accept, through the existing branch below on a later contact.
                let point = point_of(&phys, s.actor, s.part).unwrap_or(player.eye());
                let before = v.queue.len();
                mark_actor(v, &combat, &parts, script.as_deref_mut(), &mut sim, &mut phys, &player, &mut hud, &mut sounds, s.actor, s.part, point, false, None);
                touch.queued(v.queue.len() > before);
            } else if keys.toggle {
                end(v, "V pressed again", &mut sounds);
            } else if keys.unmark {
                match v.queue.pop() {
                    Some(m) => {
                        let s = v.spots.pop();
                        info!("vats mode: unmarked {} ({}), {} marks left", m.target, s.map_or_else(String::new, |s| s.part), v.queue.len());
                        sounds.play(v, UNMARK_SOUND);
                    }
                    None => {
                        end(v, "right click with no marks", &mut sounds);
                        sounds.play(v, UNMARK_SOUND);
                    }
                }
            } else if keys.accept {
                // (With nothing marked, E has already ended the mode in `read_keys`.)
                if !v.queue.is_empty() {
                    v.phase = Phase::Firing;
                    (v.aim_mark, v.sights_up) = (0, None);
                    (v.blast_seen, v.blast_until, v.blast_since, v.blast_flying) = (combat.vats_blast.went_off, None, None, 0);
                    v.kill_end = None;
                    v.kill_cam_held = false;
                    (v.cam_ask, v.cam_wait, v.cam_led, v.cam_off, v.cam_released, v.cam_path, v.cam_projectile, v.cam_stranger) =
                        (None, None, None, false, false, None, None, None);
                    (v.shot_crit_roll, v.shot_dismember_roll, v.blow_crit_roll, v.blow_dismember_roll) = (None, None, None, None);
                    let n = v.queue.len();
                    let style = v.weapon.as_ref().map_or(AttackStyle::Single, |w| w.style);
                    let (run, what) = match style {
                        AttackStyle::Single => (Run::Volley(Volley::new(n, SHOT_INTERVAL, AFTER_LAST)), "shots"),
                        AttackStyle::Burst { interval, .. } => {
                            let per_mark: Vec<u32> = v.queue.marks().iter().map(|m| m.shots).collect();
                            (Run::Volley(Volley::bursts_per_mark(per_mark, SHOT_INTERVAL, interval, AFTER_LAST)), "bursts")
                        }
                        AttackStyle::Thrown => (Run::Volley(Volley::new(n, THROW_INTERVAL, AFTER_LAST)), "throws"),
                        AttackStyle::Melee => (Run::Melee(MeleeRun::new(n, MeleeLimits { approach: APPROACH_LIMIT, swing: SWING_LIMIT, after: AFTER_LAST })), "swings"),
                    };
                    v.run = Some(run);
                    v.kills_at_fire = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| rt.game.player_kill_count());
                    sounds.looping(v, false);
                    // Both as E is pressed, none when the last shot is out (§10).
                    sounds.play(v, "UIVATSReady");
                    sounds.play(v, "UIVATSExit");
                    info!("vats mode: firing {n} marked {what}");
                }
            } else if keys.special && v.style == VatsStyle::Classic && v.weapon.as_ref().is_none_or(|w| w.special.is_none()) {
                info!("vats mode: classic: this weapon has no special attack the player can use");
                sounds.play(v, "UIVATSInsufficientAP");
            } else if (keys.mark || keys.special) && v.style == VatsStyle::Classic {
                // The selected target's selected part (vats-classic.md §4), with the
                // weapon's attack or its special attack (§9).
                match selected_preview_mark(v) {
                    Some(SelectedPreviewMark { target: ClassicTarget::Actor(actor), part, point, custom }) => {
                        mark_actor(v, &combat, &parts, script.as_deref_mut(), &mut sim, &mut phys, &player, &mut hud, &mut sounds, actor, part, point, keys.special, custom);
                    }
                    Some(SelectedPreviewMark { target: ClassicTarget::Object(object), point, custom, .. }) => {
                        mark_object(v, object, point, mines.as_deref(), script.as_deref_mut(), &mut sim, &mut phys, &player, &mut hud, &mut sounds, custom);
                    }
                    Some(SelectedPreviewMark { target: ClassicTarget::Projectile(pid), .. }) => {
                        let is_grenade = combat.live_grenades().iter().any(|g| g.id == pid);
                        let proj = combat.vats_projectiles().into_iter().find(|p| p.id == pid).or_else(|| {
                            combat.live_grenades().into_iter().find(|g| g.id == pid).map(|g| crate::combat::VatsProjectile {
                                id: g.id,
                                at: g.at,
                                by_player: g.thrower == FormId::PLAYER_REF,
                                explosive: true,
                                mine: false,
                            })
                        });
                        match proj {
                            Some(p) => mark_projectile(v, p, is_grenade, script.as_deref_mut(), &mut sim, &mut phys, &player, &mut hud, &mut sounds),
                            None => info!("vats mode: projectile {pid} is no longer in flight"),
                        }
                    }
                    None => info!("vats mode: nothing selected to queue an attack on"),
                }
            } else if keys.mark {
                mark(v, &combat, &parts, mines.as_deref(), script.as_deref_mut(), &mut sim, &mut phys, &player, &control, &mut hud, &mut sounds);
            }
        }
        (Phase::Firing, None) => {
            follow(v, &phys, &combat);
            rechance(v, &combat, player.eye(), script.as_deref_mut(), &mut sim);
            let dt = time.delta_secs();
            // The marks' pace is the player's own (a camera shot's Player time multiplier).
            let pace = dt * v.player_rate();
            // An attack whose target has died, been destroyed, or gone is not played ([`AFTER_KILL`]).
            drop_dead_marks(v, &combat, script.as_deref(), &sim, mines.as_deref(), &parts);
            // A throw is in the hand until its clip's `Hit` key: the next waits for it.
            let held = v.throw_holds() || reload_wait;
            // An explosive the marks sent holds the mode's end, not the next mark.
            let blast = v.blast_holds(combat.vats_blast) && matches!(&v.run, Some(Run::Volley(vo)) if vo.all_fired());
            // Keep VATS mode active until a VATS-triggered kill camera finishes: do not
            // launch further marks or call `end()` while `Kind::Kill` has the view.
            let kill_playing = kill_cam.as_deref().is_some_and(|k| k.kill_playing());
            if kill_playing {
                v.kill_cam_held = true;
                // A kill camera has taken over from any classic attack camera; drop the
                // pending attack-camera state so a stale Hit stage does not play after it,
                // and clear an unreleased Shoot lead so that mark requests its camera again.
                (v.cam_wait, v.cam_ask, v.cam_stranger) = (None, None, None);
                if !v.cam_released {
                    (v.cam_led, v.cam_path, v.cam_projectile) = (None, None, None);
                }
                // Let an in-flight melee swing finish its animation stage so it does not
                // stall on SWING_LIMIT after the kill camera ends; never approach/swing
                // another mark or finish the run while the kill camera plays.
                if matches!(&v.run, Some(Run::Melee(run)) if !run.all_fired() && run.approaching().is_none()) {
                    melee_step(v, pace, &combat, script.as_deref_mut(), &mut sim, &mut phys, &mut player, &control, &mut sounds);
                }
            } else {
                let after_kill_cam = std::mem::take(&mut v.kill_cam_held);
                if after_kill_cam && !held && !blast && (v.kill_end.is_some() || v.run.as_ref().is_none_or(Run::all_fired)) {
                    let why = if v.kill_end.is_some() { "the target died" } else { "all shots fired" };
                    end(v, why, &mut sounds);
                } else {
                    // The dead-eye style rolls the next mark's helper before its first round, and
                    // a helper who comes fires first (§18.2).
                    let helper = helper_first(v, script.as_deref_mut(), &mut sim, &mut phys, &player, &mut sounds);
                    // The classic style's cameras hold the next attack while they play (§8 there).
                    let wait = held || helper || classic_cameras(v, kill_cam.as_deref(), &combat, &parts, script.as_deref_mut(), &mut sim, &player, &control) || blast;
                    if let Some(since) = v.kill_end {
                        // Nothing is left to play: the cameras go on, the mode ends in a moment.
                        if v.now - since >= AFTER_KILL {
                            end(v, "the target died", &mut sounds);
                        }
                    } else {
                        match v.run.as_mut() {
                            Some(Run::Volley(vo)) => match (!wait).then_some(vo).and_then(|vo| vo.step(pace)) {
                                // The player's tweak: the rest of a burst is held once its target is
                                // dead [design: docs/design/tweaks.md].
                                Some(VolleyEvent::Shot { mark, round })
                                    if round > 0
                                        && script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.tweaks.vats_burst_stops_on_kill)
                                        && v.queue.marks().get(mark).is_some_and(|m| crate::combat::is_dead(script.as_deref(), m.target.0)) =>
                                {
                                    debug!("vats mode: round {} of mark {} held, the target is dead (tweak)", round + 1, mark + 1);
                                }
                                Some(VolleyEvent::Shot { mark, round }) => {
                                    shoot(v, mark, round, script.as_deref_mut(), &mut sim, &mut phys, &mut player, &control, &mut sounds);
                                }
                                Some(VolleyEvent::Done) => end(v, "all shots fired", &mut sounds),
                                None => {}
                            },
                            Some(Run::Melee(_)) if !wait => melee_step(v, pace, &combat, script.as_deref_mut(), &mut sim, &mut phys, &mut player, &control, &mut sounds),
                            Some(Run::Melee(_)) => {}
                            None => end(v, "nothing to fire", &mut sounds),
                        }
                    }
                }
            }
        }
    }
    // [design, #8933] On the first frozen frame, end() here can queue put_away
    // after read_keys took it. Discard exit overrides before the next frame,
    // which may already be unfrozen.
    if drinking {
        v.put_away = false;
        v.pov_before = None;
    }
    tick_helper(v, time.delta_secs(), script.as_deref_mut(), &mut sim, &mut phys, &mut sounds);
    let exit = v.firing_exit.take();
    if let Some(before) = exit.as_ref().and_then(|exit| exit.kill_baseline) {
        kill_reward(v, before, script.as_deref_mut(), &mut sim);
    }
    tell_scripts(v, script.as_deref_mut(), &player, combat.rules.vats_classic.player_damage_mult);
    tell_itr_playback(v, was_firing, exit, script.as_deref_mut(), &mut sim, place.reach(&mut phys));
}

/// Spent AP comes back outside the mode (§7.2), faster with the Action Point Regen perks
/// (Nerves of Steel, §18.4). The factor used, when any AP was spent.
/// The seconds of this frame the AP regenerates for: none while sprinting (`crate::sprint`)
/// or while game logic is held (`crate::pause::game_logic_held`, issue #7009).
fn regen_seconds(sprinting: bool, logic_held: bool, dt: f32) -> f32 {
    if sprinting || logic_held {
        0.0
    } else {
        dt
    }
}

fn regenerate(script: Option<&mut ScriptState>, sim: &mut SimState, rate: f32, dt: f32) -> Option<f64> {
    let rt = script.and_then(|s| s.rt.as_mut())?;
    if dt <= 0.0 {
        return None;
    }
    with_world(rt, sim, |rt| {
        let g = &mut rt.game;
        let [base, modifier, damage] = fnv_game::functions::actor_value_parts(g, FormId::PLAYER_REF, ACTION_POINTS).ok()?;
        if damage <= 0.0 {
            return None;
        }
        // The player's tweak slows the return while over-encumbered [design: docs/design/tweaks.md].
        let over = g.world.encumbrance(FormId::PLAYER_REF).is_ok_and(|e| e.over);
        let mult = g.ap_regen_mult() * if over { g.tweaks.encumbered_ap_regen } else { 1.0 };
        let max = base + modifier + fnv_game::functions::actor_value_temporary(g, FormId::PLAYER_REF, ACTION_POINTS);
        let left = restored_damage(damage as f32, max as f32, rate * mult as f32, dt) as f64;
        fnv_game::functions::restore_actor_value_damage(g, FormId::PLAYER_REF, ACTION_POINTS, damage - left);
        Some(mult)
    })
}

/// Validated VATS entry state shared by [`try_enter`] and Classic's pre-draw check.
struct EnterReady {
    weapon: crate::combat::VatsWeapon,
    replaced_reach: Option<f32>,
    perk_change: Option<(f32, f32, Vec<String>)>,
    queue: MarkQueue,
    ap_raw: Option<(f32, f32, f32)>,
    ap_now: f32,
    god: bool,
    skill: f32,
    special: Option<SpecialAttack>,
    allowed_special: Option<(SpecialAttack, f32)>,
    min_cost: f32,
    entry_ap: f64,
}

fn refuse_enter(v: &mut VatsMode, why: &str, hud: &mut HudMessage, sounds: &mut Sounds) {
    info!("vats mode: refused: {why}");
    hud.show(why.to_string());
    v.stats.refused += 1;
    sounds.play(v, "UIVATSEnterFail");
}

/// Deduct the VATS entry AP tweak cost once entry is confirmed.
fn deduct_entry_ap(script: Option<&mut ScriptState>, sim: &mut SimState, entry_ap: f64) {
    if entry_ap > 0.0 && !crate::combat::god_mode() {
        if let Some(rt) = script.and_then(|s| s.rt.as_mut()) {
            crate::script::with_world(rt, sim, |rt| {
                fnv_game::functions::add_actor_value_damage(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, entry_ap)
            });
            info!("vats mode: entering cost {entry_ap:.0} AP (tweak)");
        }
    }
}

/// Check weapon, perks, special attack, AP, rounds, and entry AP without mutating state.
fn validate_enter(
    style: VatsStyle,
    combat: &Combat,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    gravity: f32,
    allowed: bool,
) -> Result<EnterReady, &'static str> {
    if !allowed {
        return Err("Fighting is not possible now.");
    }
    let ap_raw = player_ap(script.as_deref_mut(), sim);
    let mut w = combat.vats_weapon(sim, gravity)?;
    // The Classic style lists melee and unarmed targets within the original's reach
    // (`VatsWeapon::classic_reach`, #2656); Dead Eye keeps `MELEE_MARK_REACH`.
    let mut replaced_reach = None;
    if let (VatsStyle::Classic, Some(reach)) = (style, w.classic_reach) {
        replaced_reach = Some(w.reach);
        w.reach = reach;
    }
    let base_cost = w.cost;
    // The Action Point Cost perks (docs/spec-notes/perk-entry-points.md §2).
    let (cost, by) = crate::combat::player_weapon_perk(script.as_deref_mut(), sim, fnv_game::perks::ACTION_POINT_COST, w.id, w.cost);
    let perk_change = if !by.is_empty() {
        let old = w.cost;
        w.cost = cost.max(0.0);
        Some((old, w.cost, by))
    } else {
        None
    };
    let god = crate::combat::god_mode();
    let ap_now = if god { f32::INFINITY } else { ap_raw.map_or(f32::INFINITY, |a| a.0) };
    let skill = combat.player_weapon_skill(script.as_deref_mut(), sim);
    // A melee weapon's special attack, in the classic style and with the skill for it.
    // Resolved before the AP check so a special attack whose AP is below the weapon's
    // attack cost still permits entry.
    let special = combat.vats_special(w.id).filter(|_| w.style == AttackStyle::Melee && style == VatsStyle::Classic);
    let allowed_special = special.filter(|s| s.allowed(skill)).map(|s| (s, s.cost(base_cost, w.cost)));
    let min_cost = allowed_special.map_or(w.cost, |(_, c)| w.cost.min(c));
    let queue = entry_queue(style, &w);
    // Classic VATS permits entering at 0 AP to inspect targets and limb conditions while
    // still enforcing loaded rounds; queueing checks AP per attack. Dead Eye keeps its
    // AP-on-entry refusal.
    // Real Time checks the per-round cost in realtime::frame.
    let check_ap = if style != VatsStyle::DeadEye { f32::INFINITY } else { ap_now };
    queue.check_costing(check_ap, min_cost).map_err(Refusal::message)?;
    // The player's tweak: entering costs Action Points, and is refused without them [design: docs/design/tweaks.md].
    let entry_ap = script.as_deref().and_then(|s| s.rt.as_ref()).map_or(0.0, |rt| rt.game.tweaks.vats_entry_ap);
    if entry_ap > 0.0 && !god && ap_now < entry_ap as f32 {
        return Err("Not enough Action Points to enter V.A.T.S.");
    }
    Ok(EnterReady { weapon: w, replaced_reach, perk_change, queue, ap_raw, ap_now, god, skill, special, allowed_special, min_cost, entry_ap })
}

/// The mark queue a weapon enters with. Classic counts a gun's spare rounds: its marks
/// may go past the magazine, a reload between them (§7.2, #6480). Mark and Fire stops
/// at the rounds loaded, as before #6480 [design: the owner, 2026-12-15, "i dont want
/// this to affect mark and fire"].
fn entry_queue(style: VatsStyle, w: &crate::combat::VatsWeapon) -> MarkQueue {
    let queue = match w.style {
        AttackStyle::Burst { shots, .. } => MarkQueue::bursts(w.cost, w.rounds_per_shot, shots, w.rounds),
        _ => MarkQueue::new(w.cost, w.rounds_per_shot, w.rounds),
    };
    if style == VatsStyle::Classic {
        queue.with_spare(w.spare, w.clip_size)
    } else {
        queue
    }
}

/// V: start marking if the weapon and the AP allow (§3). Returns the deferred entry AP
/// cost for Classic VATS (deducted by [`classic_enter`] only once a target is confirmed).
#[allow(clippy::too_many_arguments)]
fn try_enter(v: &mut VatsMode, combat: &Combat, mut script: Option<&mut ScriptState>, sim: &mut SimState, gravity: f32, allowed: bool, hud: &mut HudMessage, sounds: &mut Sounds) -> f64 {
    let ready = match validate_enter(v.style, combat, script.as_deref_mut(), sim, gravity, allowed) {
        Ok(r) => r,
        Err(why) => {
            refuse_enter(v, why, hud, sounds);
            return 0.0;
        }
    };
    let w = ready.weapon;
    if let Some(old_reach) = ready.replaced_reach {
        info!("vats mode: classic melee reach {:.0} units from the eye (swing {:.0}, in place of {:.0})", w.reach, w.melee_reach, old_reach);
    }
    if let Some((old, new, by)) = ready.perk_change {
        info!("vats mode: perks change the AP cost {old:.1} -> {new:.1} ({})", by.join(", "));
    }
    if ready.god {
        info!("vats mode: god mode: Action Points are unlimited, an attack takes none ({:.0} now)", ready.ap_raw.map_or(0.0, |a| a.0));
    }
    v.queue = ready.queue;
    let deferred_entry_ap = if v.style == VatsStyle::Classic {
        ready.entry_ap
    } else {
        deduct_entry_ap(script, sim, ready.entry_ap);
        0.0
    };
    v.phase = Phase::Marking;
    v.spots.clear();
    v.preview = Preview::default();
    v.run = None;
    v.fired = 0;
    v.started = 0;
    v.kill_cam_held = false;
    v.helper_rolled = 0;
    v.spent = 0.0;
    v.entered_at = Some(v.now);
    v.left_at = None;
    v.stats.entered += 1;
    let ap_text = ready.ap_raw.map_or_else(|| "unlimited".to_string(), |a| format!("{:.0}", a.0));
    let most = v.queue.most_costing(ready.ap_now, ready.min_cost);
    // A single shot's line is as it was; the other kinds name themselves (§16).
    match (w.style, w.style.label()) {
        (_, None) if v.queue.spare > 0 => info!("vats mode: on ({}, {:.0} AP a shot, {} rounds loaded, {} spare, {ap_text} AP; at most {most} marks)", w.edid, w.cost, w.rounds, w.spare),
        (_, None) => info!("vats mode: on ({}, {:.0} AP a shot, {} rounds loaded, {ap_text} AP; at most {most} marks)", w.edid, w.cost, w.rounds),
        (AttackStyle::Melee, Some(kind)) => info!("vats mode: on ({}, {kind}, {:.0} AP a mark, reach {:.0}, {ap_text} AP; at most {most} marks)", w.edid, w.cost, w.melee_reach),
        (AttackStyle::Thrown, Some(kind)) => info!("vats mode: on ({}, {kind}, {:.0} AP a mark, {} carried, {ap_text} AP; at most {most} marks)", w.edid, w.cost, w.rounds),
        (_, Some(kind)) => info!("vats mode: on ({}, {kind}, {:.0} AP a mark, {} rounds loaded, {ap_text} AP; at most {most} marks)", w.edid, w.cost, w.rounds),
    }
    let sight_fov = combat.sight_fov().filter(|&(id, _)| id == w.id).map_or(0.0, |(_, f)| f);
    let skill = ready.skill;
    match (ready.special, ready.allowed_special) {
        (Some(_), Some((s, cost))) => info!("vats mode: {} has a special attack: damage x{:.2}, {cost:.0} AP (skill {skill:.0} of {:.0} needed)", w.edid, s.dam_mult, s.skill),
        (Some(s), None) => info!("vats mode: {} has a special attack the player cannot use yet: skill {skill:.0} of {:.0} needed", w.edid, s.skill),
        _ => {}
    }
    v.weapon = Some(InHand { id: w.id, reach: w.reach, style: w.style, melee_reach: w.melee_reach, sight_fov, skill, hit: combat.rules.vats_hit, special: ready.allowed_special });
    (v.hits, v.misses) = (0, 0);
    // The classic style is entered only with a target in sight: `classic_enter` plays the
    // sound then, or the refusal's alone.
    if v.style != VatsStyle::Classic {
        sounds.play(v, "UIVATSEnter");
    }
    sounds.looping(v, true);
    deferred_entry_ap
}

struct FiringExit {
    kill_baseline: Option<f64>,
}

/// Leave the mode (§2): marks dropped, reservations freed, the look fading out.
fn end(v: &mut VatsMode, why: &str, sounds: &mut Sounds) {
    #[cfg(test)]
    {
        v.last_end_reason = Some(why.to_owned());
    }
    let was = v.phase;
    v.phase = Phase::Off;
    v.put_away = std::mem::take(&mut v.drew_weapon) && v.fired == 0;
    if was == Phase::Firing {
        v.firing_exit = Some(FiringExit { kill_baseline: v.kills_at_fire.take() });
        if v.style == VatsStyle::Classic {
            v.classic_exit = true;
        }
    }
    v.run = None;
    v.shot = None;
    v.shot_crit_roll = None;
    v.shot_dismember_roll = None;
    v.kill_end = None;
    v.kill_cam_held = false;
    v.throw_held = None;
    (v.reload_ask, v.reload_since) = (false, None);
    v.shooting = None;
    v.swing_now = false;
    v.striking = None;
    v.closing = None;
    if matches!(was, Phase::Marking | Phase::Firing) {
        // Accepting has played the leaving sound already (§10).
        if was == Phase::Marking {
            sounds.looping(v, false);
            sounds.play(v, "UIVATSExit");
        }
        v.left_at = Some(v.now);
        info!("vats mode: off ({} shots fired, {:.0} AP spent; {why})", v.fired, v.spent);
        if v.hits + v.misses > 0 {
            info!("vats mode: rolls: {} hit, {} missed", v.hits, v.misses);
        }
    } else if was == Phase::Drawing {
        info!("vats mode: entering cancelled ({why})");
    }
    v.entered_at = None;
    v.queue = MarkQueue::default();
    v.spots.clear();
    v.preview = Preview::default();
    v.blow_lands = false;
    v.blow_crit_roll = None;
    v.blow_dismember_roll = None;
    (v.cam_ask, v.cam_wait, v.cam_led, v.cam_off, v.cam_released, v.cam_path, v.cam_projectile, v.cam_stranger) =
        (None, None, None, false, false, None, None, None);
    // Left without firing, the classic style's view goes back to where it was.
    let restore = v.classic.entry_view.filter(|_| was == Phase::Marking && v.style == VatsStyle::Classic);
    v.classic = ClassicState { scale: v.classic.scale, restore, entry_feet: v.classic.entry_feet, ..ClassicState::default() };
}

/// The words for a weapon's special attack on the target screen [design: NVForever's own;
/// the moves' names are not in the data files].
pub fn special_text(dam_mult: f32, cost: f32) -> String {
    format!("special attack: damage x{dam_mult:.1}, {cost:.0} AP")
}

/// Pre-roll mark `k`'s hit, critical hit roll, and [`fnv_game::vats::VatsOutcome`] once
/// before requesting `CamStage::Shoot` in Classic VATS so `CPTH` path selection sees
/// `Is Success`, `Is Critical`, `Is Fatal`, `Cripple Part`, `Dismember Part`, and
/// `Explode Part` up front and `shoot()` / `melee_step()` / `combat` consume those exact
/// rolls without re-rolling [design: #6909].
#[allow(clippy::too_many_arguments)]
fn preroll_mark(
    v: &mut VatsMode,
    k: usize,
    combat: &Combat,
    parts: &ActorParts,
    script: Option<&mut ScriptState>,
    sim: &mut SimState,
    sneaking: bool,
) -> fnv_game::vats::VatsOutcome {
    if let Some(outcome) = v.spots.get(k).and_then(|s| s.prerolled_outcome) {
        return outcome;
    }
    let Some((chance, special)) = v.spots.get(k).map(|s| (s.chance, s.special)) else {
        return fnv_game::vats::VatsOutcome::default();
    };
    let (rolled, hit) = v.peek_roll(chance);
    let crit_roll = v.next_crit_roll();
    let dismember_roll = v.next_crit_roll();
    let is_actor = v.spots.get(k).is_some_and(|s| s.projectile.is_none() && s.part != "object");
    let outcome = match (v.queue.marks().get(k).copied().filter(|_| is_actor), v.weapon.as_ref()) {
        (Some(m), Some(w)) => {
            let power = if special { w.special.map_or(1.0, |(sp, _)| sp.dam_mult) } else { 1.0 };
            crate::combat::vats_outcome_estimate(
                combat,
                parts,
                script,
                sim,
                crate::combat::VatsOutcomeQuery {
                    weapon: w.id,
                    target: m.target.0,
                    part: m.part,
                    shots: m.shots,
                    chance,
                    power,
                    hit,
                    sneaking,
                    crit_roll,
                    dismember_roll,
                },
            )
        }
        _ => fnv_game::vats::VatsOutcome::default(),
    };
    if let Some(s) = v.spots.get_mut(k) {
        s.prerolled_hit = Some((rolled, hit));
        s.prerolled_crit = Some(crit_roll);
        s.prerolled_dismember = Some(dismember_roll);
        s.prerolled_outcome = Some(outcome);
    }
    outcome
}

/// Whether `path` has at least one `CAMS` shot for `action` (defaults to `true` when
/// `script` data is absent so headless unit tests without a loaded runtime still emit
/// requests).
fn path_has_action(script: Option<&ScriptState>, path: Option<FormId>, action: fnv_game::camera_paths::ShotAction) -> bool {
    let Some(p) = path else { return true };
    let Some(rt) = script.and_then(|s| s.rt.as_ref()) else { return true };
    rt.game
        .data
        .camera_paths
        .get(&p)
        .is_some_and(|def| !fnv_game::camera_paths::action_shots(def, &rt.game.data.camera_shots, action).is_empty())
}

/// The classic style's attack cameras, one frame (vats-classic.md §8). Whether the
/// firing waits this frame.
///
/// For each mark (ranged, burst, thrown, or melee): its outcome is pre-rolled once
/// ([`preroll_mark`]) and its `Shoot` camera is asked of `crate::kill_cam`; [`SHOOT_LEAD`]
/// into it the attack is let go and plays inside it (a burst's rounds, a throw's wind-up,
/// or a melee approach + swing: `kill_cam` holds the camera until [`VatsMode::attack_out`]
/// and a moment more). When `Shoot` finishes, if the Mysterious Stranger arrived a
/// Stranger camera is requested (`GetVATSValue(16)`), else if the chosen `CPTH` path has
/// `Fly` shots and the spawned projectile is in flight `CamStage::Fly` plays on that same
/// path, followed (for non-final marks) by `CamStage::Hit` on the same path; then the next
/// mark. [documented: GECK wiki CameraShot, Camera Action.]
#[allow(clippy::too_many_arguments)]
fn classic_cameras(
    v: &mut VatsMode,
    cam: Option<&crate::kill_cam::KillCam>,
    combat: &Combat,
    parts: &ActorParts,
    script: Option<&mut ScriptState>,
    sim: &mut SimState,
    player: &Player,
    control: &PlayerControl,
) -> bool {
    let Some(cam) = cam.filter(|_| v.style == VatsStyle::Classic && !v.cam_off) else { return false };
    let (next, mid) = match v.run.as_ref() {
        Some(Run::Volley(vo)) => (vo.next_mark(), vo.mid_burst()),
        Some(Run::Melee(run)) => (run.approaching(), v.cam_led.is_some_and(|k| !run.all_fired() && run.current == k)),
        None => return false,
    };
    if let (Some((serial, CamStage::Shoot, _)), Some((path_serial, p))) = (v.cam_wait, cam.last_attack_path()) {
        if path_serial == serial {
            v.cam_path = Some(p);
        }
    }
    if let Some((serial, stage, since)) = v.cam_wait {
        let pending = cam.handled() < serial;
        if pending && v.now - since > CAM_PATIENCE {
            info!("vats mode: classic: no camera answered in {CAM_PATIENCE:.0} s; the attacks play without cameras");
            (v.cam_off, v.cam_wait, v.cam_ask, v.cam_stranger) = (true, None, None, None);
            return false;
        }
        if pending {
            return true;
        }
        match stage {
            CamStage::Shoot if !v.cam_released => {
                if cam.attack_playing() && v.now - since < SHOOT_LEAD {
                    return true;
                }
                v.cam_released = true;
                if let Some(Run::Volley(vo)) = v.run.as_mut() {
                    vo.release();
                }
                return false;
            }
            CamStage::Shoot => {
                // The burst's later rounds or the melee mark's approach/swing go on in the camera.
                if mid {
                    return false;
                }
                if cam.attack_playing() {
                    return true;
                }
                (v.cam_wait, v.cam_ask) = (None, None);
                if let Some((mark, shot)) = v.cam_stranger.take() {
                    classic_stranger_camera(v, mark, shot);
                    if v.cam_wait.is_some() {
                        return true;
                    }
                }
                if let Some(mark) = v.cam_led {
                    if v.spots.get(mark).is_some_and(|s| s.landed.is_some()) {
                        if classic_fly_camera(v, mark, combat, script.as_deref(), player) {
                            return true;
                        }
                        classic_hit_camera(v, mark, script.as_deref(), player);
                        if v.cam_wait.is_some() {
                            return true;
                        }
                    }
                }
            }
            CamStage::Fly => {
                if cam.attack_playing() {
                    return true;
                }
                (v.cam_wait, v.cam_ask) = (None, None);
                if let Some(mark) = v.cam_led {
                    classic_hit_camera(v, mark, script.as_deref(), player);
                    if v.cam_wait.is_some() {
                        return true;
                    }
                }
            }
            CamStage::Hit => {
                if cam.attack_playing() {
                    return true;
                }
                (v.cam_wait, v.cam_ask) = (None, None);
            }
        }
    }
    let Some(k) = next.filter(|k| v.cam_led != Some(*k)) else { return false };
    v.cam_led = Some(k);
    v.cam_released = false;
    v.cam_path = None;
    v.cam_projectile = None;
    let outcome = preroll_mark(v, k, combat, parts, script, sim, control.sneak);
    let Some(shot) = v.shot_of(k, player) else {
        v.cam_released = true;
        return false;
    };
    v.cam_serial += 1;
    v.cam_ask = Some((v.cam_serial, CameraAsk { mark: k, stage: CamStage::Shoot, shot, outcome, path: None, projectile: None }));
    v.cam_wait = Some((v.cam_serial, CamStage::Shoot, v.now));
    true
}

/// Request a Mysterious Stranger camera (`GetVATSValue(16) == 1` -> `MysteriousStrangerCameras`)
/// in Classic VATS when the Stranger was summoned for `mark`.
fn classic_stranger_camera(v: &mut VatsMode, mark: usize, shot: fnv_game::vats::VatsShot) {
    if v.style != VatsStyle::Classic || v.cam_off {
        return;
    }
    let outcome = fnv_game::vats::VatsOutcome { stranger: true, ..Default::default() };
    v.cam_serial += 1;
    v.cam_ask = Some((v.cam_serial, CameraAsk { mark, stage: CamStage::Hit, shot, outcome, path: None, projectile: None }));
    v.cam_wait = Some((v.cam_serial, CamStage::Hit, v.now));
}

/// Mark `i`'s projectile has left and its `Shoot` camera is done: if the chosen path has
/// `ShotAction::Fly` shots and the projectile is still in flight, ask for `CamStage::Fly`
/// on that same path so `ShotActor::Projectile` tracks it until impact.
fn classic_fly_camera(v: &mut VatsMode, i: usize, combat: &Combat, script: Option<&ScriptState>, player: &Player) -> bool {
    if v.style != VatsStyle::Classic || v.cam_off {
        return false;
    }
    let Some(pid) = v.cam_projectile else { return false };
    if combat.projectile_pose(pid).is_none() {
        return false;
    }
    let Some(path) = v.cam_path else { return false };
    if !path_has_action(script, Some(path), fnv_game::camera_paths::ShotAction::Fly) {
        return false;
    }
    let Some(shot) = v.shot_of(i, player) else { return false };
    let outcome = v.spots.get(i).and_then(|s| s.prerolled_outcome).unwrap_or_default();
    v.cam_serial += 1;
    v.cam_ask = Some((v.cam_serial, CameraAsk { mark: i, stage: CamStage::Fly, shot, outcome, path: Some(path), projectile: Some(pid) }));
    v.cam_wait = Some((v.cam_serial, CamStage::Fly, v.now));
    true
}

/// Mark `i`'s attack has left and its Shoot (and any Fly) camera is done: its Hit camera
/// is asked for on the same `CPTH` path (vats-classic.md §8), but not the last mark's,
/// whose kill is the kill camera's.
fn classic_hit_camera(v: &mut VatsMode, i: usize, script: Option<&ScriptState>, player: &Player) {
    if v.style != VatsStyle::Classic || v.cam_off || i + 1 >= v.queue.len() {
        return;
    }
    if v.cam_path.is_some() && !path_has_action(script, v.cam_path, fnv_game::camera_paths::ShotAction::Hit) {
        return;
    }
    let Some(shot) = v.shot_of(i, player) else { return };
    let outcome = v.spots.get(i).and_then(|s| s.prerolled_outcome).unwrap_or_default();
    v.cam_serial += 1;
    v.cam_ask = Some((v.cam_serial, CameraAsk { mark: i, stage: CamStage::Hit, shot, outcome, path: v.cam_path, projectile: v.cam_projectile }));
    v.cam_wait = Some((v.cam_serial, CamStage::Hit, v.now));
}

/// The attacks still to play whose target has died are dropped (their AP was only
/// reserved), and a burst under way on it is cut short; with none left to play the mode
/// ends [`AFTER_KILL`] later (`kill_end`) [design: the fork owner 2026-11-10; until then
/// the queue played on at the body]. Attacks queued on other targets play on. Under
/// the player's V.A.T.S. Drops Shots at a Lost Weapon tweak, so are the attacks marked on
/// an actor's weapon once it holds none (disarmed, its weapon shot from its hand)
/// [design: docs/design/tweaks.md]. An attack on a body part that has gone meanwhile (a
/// script's doing, on a living actor) is dropped too [design, #9886].
fn drop_dead_marks(v: &mut VatsMode, combat: &Combat, script: Option<&ScriptState>, sim: &SimState, mines: Option<&crate::mines::Mines>, parts: &ActorParts) {
    if v.kill_end.is_some() {
        return;
    }
    let lost_weapon = script.and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.tweaks.vats_drops_disarmed_shots);
    let disarmed = |m: &fnv_combat::vats::Mark| lost_weapon && m.part == Some(WEAPON_PART) && parts.by_ref.get(&m.target.0).is_some_and(|p| p.weapon.is_none());
    let lost = |k: usize| v.spots.get(k).is_some_and(|s| s.lost);
    let object_gone = |k: usize, m: &fnv_combat::vats::Mark| {
        let Some(s) = v.spots.get(k).filter(|s| s.part == "object") else {
            return false;
        };
        let destroyed = script.and_then(|sc| sc.rt.as_ref()).is_some_and(|rt| rt.game.extra.get(&m.target).is_some_and(|e| e.destroyed));
        let mine_gone = s.mine && mines.is_some_and(|ms| !ms.is_live(m.target));
        destroyed || mine_gone || !sim.present(m.target.0)
    };
    let gone: Vec<bool> = v
        .queue
        .marks()
        .iter()
        .enumerate()
        .map(|(k, m)| lost(k) || object_gone(k, m) || (m.target.0 != 0 && crate::combat::is_dead(script, m.target.0)) || disarmed(m) || part_gone(combat, parts, script, m.target.0, m.part))
        .collect();
    if !gone.contains(&true) {
        return;
    }
    let is_gone = |k: usize| gone.get(k).copied().unwrap_or(false);
    let mut dropped: Vec<usize> = Vec::new();
    let mut cut = false;
    let none_left = match v.run.as_mut() {
        Some(Run::Volley(vo)) => {
            if vo.fired >= 1 && is_gone(vo.fired - 1) {
                cut = vo.cut_burst();
            }
            while let Some(k) = vo.next_mark().filter(|k| is_gone(*k)) {
                vo.skip();
                dropped.push(k);
            }
            vo.all_fired()
        }
        Some(Run::Melee(run)) => {
            while let Some(k) = run.approaching().filter(|k| is_gone(*k)) {
                run.skip();
                dropped.push(k);
            }
            run.all_fired()
        }
        None => false,
    };
    if dropped.is_empty() && !cut {
        return;
    }
    // A dropped attack's camera, asked for but not yet led into, is not waited for.
    // Once a Shoot camera has already been released (e.g. a melee target dying mid-approach),
    // keep `cam_wait` so it finishes naturally before advancing to the next mark.
    if !v.cam_released && v.cam_led.is_some_and(|k| dropped.contains(&k)) {
        (v.cam_led, v.cam_wait, v.cam_ask, v.cam_released, v.cam_path, v.cam_projectile) = (None, None, None, false, None, None);
    }
    let who = dropped.first().and_then(|k| v.spots.get(*k).zip(v.queue.marks().get(*k))).map_or_else(|| "its target".to_string(), |(s, m)| format!("{} {}", s.name, m.target));
    let why = match dropped.first().and_then(|k| v.queue.marks().get(*k).zip(v.spots.get(*k))) {
        Some((_, s)) if s.lost => "flies no more",
        Some((_, s)) if s.part == "object" => "is destroyed",
        Some((m, _)) if !crate::combat::is_dead(script, m.target.0) && m.part == Some(WEAPON_PART) => "holds no weapon",
        Some((m, _)) if !crate::combat::is_dead(script, m.target.0) => "has lost that body part",
        _ => "is dead",
    };
    info!(
        "vats mode: {who} {why}: {} queued attacks dropped{}{}",
        dropped.len(),
        if cut { ", the burst cut short" } else { "" },
        if none_left { format!("; none left to play, the mode ends in {AFTER_KILL:.0} s") } else { String::new() }
    );
    if none_left {
        v.kill_end = Some(v.now);
    }
}

/// Whether `point` lies in the entering view: inside `frustum` and in front of `eye`
/// along `dir` when a camera viewport is available (ordered by NDC X and aspect-corrected
/// center distance), else within `CLASSIC_FRONT` of `dir` (ordered by bearing and angle).
fn view_coords(frustum: Option<EntryFrustum>, dir: [f32; 3], eye: [f32; 3], point: [f32; 3]) -> Option<(f32, f32)> {
    let to = [point[0] - eye[0], point[1] - eye[1], point[2] - eye[2]];
    if let Some(f) = frustum {
        // In third person the camera sits behind the player; reject targets standing behind
        // `player.eye()` even if they project inside the camera frustum.
        let dot = to[0] * dir[0] + to[1] * dir[1] + to[2] * dir[2];
        if dot <= 0.0 {
            return None;
        }
        return f.contains(point);
    }
    let (bearing, off) = classic::bearing_of(dir, to);
    (off <= CLASSIC_FRONT.to_radians()).then_some((bearing, off))
}

/// The classic style's targets now (vats-classic.md §3): every living actor with a hit
/// volume, plus (for non-melee weapons) live armed mines, `VATS Targetable` destructibles,
/// live thrown grenades, and tweak-allowed projectiles in flight, within the weapon's
/// reach and `fVATSMaxEngageDistance`, inside the entering camera frustum (or within
/// [`CLASSIC_FRONT`] when no camera viewport is active), in sight and not barred; ordered
/// left to right. With them, the place of the one nearest the view center, and the actors
/// passed over by the rule that left each out (the refusal's log line).
///
/// In sight for an actor is any part of it ([`actor_in_sight`]): in a fight the enemies
/// stand behind cover, and one whose chest is behind a rock while its head and gun show
/// is a target [design: the fork owner's tester, 2026-11-10, V did nothing in a fight until
/// one enemy was down; hypothesis: that enemy's aim point was hidden, the one rule here
/// that a fight changes].
#[allow(clippy::too_many_arguments)]
fn classic_targets(
    v: &VatsMode,
    combat: &Combat,
    mines: Option<&crate::mines::Mines>,
    p4b: Option<&crate::codemod_p4b::Phase4bBridge>,
    script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    eye: [f32; 3],
) -> (Vec<Candidate>, Option<usize>, classic::Missed) {
    let reach = v.weapon.as_ref().map_or(REACH, |w| w.reach);
    let melee = v.weapon.as_ref().is_some_and(|w| w.style == AttackStyle::Melee);
    classic_targets_for(reach, melee, v.classic.entry_dir, v.classic.entry_frustum, combat, mines, p4b, script, sim, phys, eye)
}

/// Discover all live Classic VATS `ClassicTarget::Object` candidate FormIDs using the
/// production candidate-discovery pipeline (exposed for cross-crate integration tests).
pub fn classic_vats_discover_objects(
    weapon_reach: f32,
    dir: [f32; 3],
    p4b: Option<&crate::codemod_p4b::Phase4bBridge>,
    phys: &mut PhysState,
    eye: [f32; 3],
) -> Vec<u32> {
    static EMPTY_FORMS: std::sync::LazyLock<fnv_sim::forms::FormStore> =
        std::sync::LazyLock::new(Default::default);
    static EMPTY_REFS: std::sync::LazyLock<fnv_sim::refs::RefTable> =
        std::sync::LazyLock::new(Default::default);
    let mut sim = SimState {
        forms: &EMPTY_FORMS,
        refs: &EMPTY_REFS,
        world: fnv_sim::World::new(&EMPTY_FORMS, &EMPTY_REFS, Default::default()),
    };
    let combat = Combat::from_forms(fnv_combat::CombatForms::default());
    let (candidates, _, _) =
        classic_targets_for(weapon_reach, false, dir, None, &combat, None, p4b, None, &mut sim, phys, eye);
    candidates
        .into_iter()
        .filter_map(|c| match c.target {
            ClassicTarget::Object(id) => Some(id),
            _ => None,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn classic_targets_for(
    weapon_reach: f32,
    to_body: bool,
    dir: [f32; 3],
    frustum: Option<EntryFrustum>,
    combat: &Combat,
    mines: Option<&crate::mines::Mines>,
    p4b: Option<&crate::codemod_p4b::Phase4bBridge>,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    eye: [f32; 3],
) -> (Vec<Candidate>, Option<usize>, classic::Missed) {
    let reach = weapon_reach.min(combat.rules.vats_classic.max_engage.max(1.0));
    let actors: Vec<u32> = phys.world.actor_volumes().filter(|&a| a != FormId::PLAYER_REF.0).collect();
    let mut out = Vec::new();
    let mut missed = classic::Missed { reach, ..Default::default() };
    // A melee or unarmed weapon reaches from body to body, as its swing does
    // (`fnv_combat::damage::melee_reach`): the target's radius comes off the distance, the
    // player's is in the reach (`VatsWeapon::classic_reach`, #2656).
    for actor in actors {
        let Some(p) = phys.world.actor_aim_point(actor) else { continue };
        let centre = crate::combat::distance(eye, p);
        if centre < 1.0 {
            continue;
        }
        let body = if to_body { phys.world.actor_volume(actor).map_or(0.0, |b| b.radius) } else { 0.0 };
        let len = (centre - body).max(0.0);
        if len > reach {
            missed.nearest_far = if missed.far == 0 { len } else { missed.nearest_far.min(len) };
            missed.far += 1;
            continue;
        }
        let Some((bearing, off)) = view_coords(frustum, dir, eye, p) else {
            missed.aside += 1;
            continue;
        };
        if barred_for(to_body, script.as_deref_mut(), sim, actor).is_err() {
            missed.barred += 1;
        } else if !actor_in_sight(phys, eye, actor, p) {
            missed.hidden += 1;
        } else {
            out.push(Candidate { target: ClassicTarget::Actor(actor), bearing, off });
        }
    }
    // Non-actor Classic VATS targets (non-melee weapons): live armed mines, `VATS Targetable`
    // destructibles, live thrown grenades, and tweak-allowed projectiles in flight.
    if !to_body {
        let mut seen_objects = std::collections::HashSet::new();
        if let Some(mines) = mines {
            for (id, pos) in mines.live_entries() {
                if !sim.present(id.0) || script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.extra.get(&id).is_some_and(|e| e.destroyed)) {
                    continue;
                }
                let p = phys.world.ref_collision_middle(id.0).unwrap_or(pos);
                let centre = crate::combat::distance(eye, p);
                if !(1.0..=reach).contains(&centre) {
                    continue;
                }
                let Some((bearing, off)) = view_coords(frustum, dir, eye, p) else { continue };
                if !object_in_sight(phys, eye, id.0, p) {
                    continue;
                }
                if seen_objects.insert(id.0) {
                    out.push(Candidate { target: ClassicTarget::Object(id.0), bearing, off });
                }
            }
        }
        let targetable_refs: Vec<u32> = if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            let ref_ids: Vec<u32> = phys
                .world
                .ref_ids()
                .filter(|&id| !seen_objects.contains(&id) && phys.world.actor_volume(id).is_none() && !sim.is_actor(id) && sim.present(id))
                .collect();
            with_world(rt, sim, |rt| ref_ids.into_iter().filter(|&id| rt.game.vats_targetable(FormId(id))).collect())
        } else {
            Vec::new()
        };
        for id in targetable_refs {
            let Some(p) = phys.world.ref_collision_middle(id) else { continue };
            let centre = crate::combat::distance(eye, p);
            if !(1.0..=reach).contains(&centre) {
                continue;
            }
            let Some((bearing, off)) = view_coords(frustum, dir, eye, p) else { continue };
            if !object_in_sight(phys, eye, id, p) {
                continue;
            }
            if seen_objects.insert(id) {
                out.push(Candidate { target: ClassicTarget::Object(id), bearing, off });
            }
        }
        // Live Code Mods 0.4 spawned Vehicles & Rigs with registered custom VATS weakpoints.
        if let Some(p4b) = p4b {
            for (ref_id, pos) in p4b.bound_vats_objects() {
                if seen_objects.contains(&ref_id) {
                    continue;
                }
                let p = phys.world.ref_collision_middle(ref_id).unwrap_or(pos);
                let centre = crate::combat::distance(eye, p);
                if !(1.0..=reach).contains(&centre) {
                    continue;
                }
                let Some((bearing, off)) = view_coords(frustum, dir, eye, p) else { continue };
                if !object_in_sight(phys, eye, ref_id, p) {
                    continue;
                }
                if seen_objects.insert(ref_id) {
                    out.push(Candidate { target: ClassicTarget::Object(ref_id), bearing, off });
                }
            }
        }
        let mut seen_proj = std::collections::HashSet::new();
        for g in combat.live_grenades() {
            let centre = crate::combat::distance(eye, g.at);
            if !(1.0..=reach).contains(&centre) {
                continue;
            }
            let Some((bearing, off)) = view_coords(frustum, dir, eye, g.at) else { continue };
            if !in_sight(phys, eye, g.at) {
                continue;
            }
            if seen_proj.insert(g.id) {
                out.push(Candidate { target: ClassicTarget::Projectile(g.id), bearing, off });
            }
        }
        let rules = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| ProjectileRules::of(&rt.game.tweaks)).unwrap_or_default();
        if rules.on {
            for p in combat.vats_projectiles().into_iter().filter(|p| rules.allows(p)) {
                if seen_proj.contains(&p.id) {
                    continue;
                }
                let centre = crate::combat::distance(eye, p.at);
                if !(1.0..=reach).contains(&centre) {
                    continue;
                }
                let Some((bearing, off)) = view_coords(frustum, dir, eye, p.at) else { continue };
                if !in_sight(phys, eye, p.at) {
                    continue;
                }
                if seen_proj.insert(p.id) {
                    out.push(Candidate { target: ClassicTarget::Projectile(p.id), bearing, off });
                }
            }
        }
    }
    let first = classic::order(&mut out);
    (out, first, missed)
}

/// Where a classic target is now (game space), for turning the view and building its preview.
fn classic_target_point_of(
    phys: &PhysState,
    combat: &Combat,
    mines: Option<&crate::mines::Mines>,
    p4b: Option<&crate::codemod_p4b::Phase4bBridge>,
    sim: &SimState,
    target: ClassicTarget,
) -> Option<[f32; 3]> {
    match target {
        ClassicTarget::Actor(actor) => phys.world.actor_aim_point(actor),
        ClassicTarget::Object(id) => phys
            .world
            .ref_collision_middle(id)
            .or_else(|| p4b.and_then(|b| b.bound_object_pose(id)))
            .or_else(|| mines.and_then(|m| m.pos(FormId(id))))
            .or_else(|| sim.world.peek(FormId(id)).map(|r| r.pos))
            .or_else(|| sim.refs.get(FormId(id)).map(|r| r.pos)),
        ClassicTarget::Projectile(pid) => combat.projectile_at(pid),
    }
}

/// Whether any of `actor` shows from `eye`: its aim point (`aim`), else the middle of one
/// of its body part capsules, the weapon in its hand among them.
fn actor_in_sight(phys: &mut PhysState, eye: [f32; 3], actor: u32, aim: [f32; 3]) -> bool {
    in_sight(phys, eye, aim) || phys.world.actor_part_centers(actor).into_iter().any(|p| in_sight(phys, eye, p))
}

/// Pick the initial part for `target` in Classic VATS (visible head under the auto-head
/// tweak, else the highest hit-chance part) and sync `preview`'s `under` flags.
fn pick_initial_classic_part(v: &mut VatsMode, target: ClassicTarget, auto_head: bool) {
    if v.preview.target != Some(target) || v.preview.parts.is_empty() {
        return;
    }
    let parts = v.preview.parts.len();
    if v.classic.part_set != Some(target) {
        v.classic.part_set = Some(target);
        let best = (0..parts).max_by(|&a, &b| v.preview.parts[a].spot.chance.total_cmp(&v.preview.parts[b].spot.chance)).unwrap_or(0);
        // The player's V.A.T.S. Starts on the Head tweak: the head (the part whose
        // condition is Perception Condition) when the target has a visible one, for each
        // target when it is first selected [design: docs/design/tweaks.md].
        let head = auto_head
            .then(|| head_part(&v.preview.parts))
            .flatten()
            .filter(|&i| v.preview.parts[i].spot.chance > 0.0);
        v.classic.part = head.unwrap_or(best);
    } else {
        v.classic.part = v.classic.part.min(parts - 1);
    }
    for (i, p) in v.preview.parts.iter_mut().enumerate() {
        p.under = i == v.classic.part;
    }
}

/// The line the classic style takes its targets along on entering (and the holstered
/// entry's check for one): with the detached camera (Gameplay › Camera, #6510) the camera's
/// view line, where the crosshair is, since the body turns to the way it moves and can
/// face away from what the screen shows; otherwise the player's own look, which the
/// camera follows [design: #7889].
fn classic_entry_dir(control: &PlayerControl, player: &Player) -> [f32; 3] {
    match control.crosshair {
        Some(c) if control.orbit.free => c.dir,
        _ => player.look_dir(),
    }
}

/// After [`try_enter`] let the mode start in the classic style: its targets are looked
/// for, the nearest the crosshair selected; with none the mode does not start
/// (vats-classic.md §3) [design: owner 2026-11-09, V with nothing to target only plays
/// the refusal sound].
#[allow(clippy::too_many_arguments)]
fn classic_enter(
    v: &mut VatsMode,
    combat: &Combat,
    parts: &ActorParts,
    mines: Option<&crate::mines::Mines>,
    p4b: Option<&crate::codemod_p4b::Phase4bBridge>,
    frustum: Option<EntryFrustum>,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    player: &Player,
    control: &PlayerControl,
    entry_ap: f64,
    sounds: &mut Sounds,
) {
    if v.phase != Phase::Marking || v.style != VatsStyle::Classic {
        return;
    }
    v.classic = ClassicState {
        scale: v.classic.scale,
        entry_dir: classic_entry_dir(control, player),
        entry_frustum: frustum,
        entry_view: Some((player.heading, player.pitch)),
        entry_feet: player.feet,
        scanned_at: v.now,
        ..ClassicState::default()
    };
    let (targets, first, missed) = classic_targets(v, combat, mines, p4b, script.as_deref_mut(), sim, phys, player.eye());
    let Some(first) = first else {
        // Not a stay: nothing of it is counted or shown. Clear any draw made for this
        // attempt without playing `UIVATSExit`.
        v.phase = Phase::Off;
        v.put_away |= std::mem::take(&mut v.drew_weapon);
        v.entered_at = None;
        v.queue = MarkQueue::default();
        v.weapon = None;
        v.classic.entry_view = None;
        v.stats.entered = v.stats.entered.saturating_sub(1);
        v.stats.refused += 1;
        sounds.looping(v, false);
        sounds.play(v, "UIVATSEnterFail");
        info!("vats mode: refused: no target in sight (classic): {}", missed.text(CLASSIC_FRONT));
        return;
    };
    deduct_entry_ap(script.as_deref_mut(), sim, entry_ap);
    let target = targets[first].target;
    v.classic.selected = Some(target);
    sounds.play(v, "UIVATSEnter");
    info!(
        "vats mode: classic: {} targets, {} selected; the clock at {:.2} while targets are chosen",
        targets.len(),
        target.log_id(),
        v.classic.scale
    );
    v.classic.targets = targets;
    // Populate the initial target's preview and pick its best/head part on Frame 0 so
    // `classic_view()`, `classic_header()`, and `highlighted()` are immediately ready.
    let auto_head = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.tweaks.vats_auto_head);
    preview(v, combat, parts, mines, p4b, script, sim, phys, player, control, Some((target, 0)));
    pick_initial_classic_part(v, target, auto_head);
}

/// The classic style's frame while targets are chosen (vats-classic.md §3 to §5): the
/// targets are looked for again every [`CLASSIC_SCAN`], queued attacks on a target that
/// died or left sight are dropped (their AP was only reserved, so it is back), the
/// movement controls move the selection, and the view turns onto the selected target in
/// real time. The target and part place for [`preview`]; `None` once no target is left
/// (the mode has ended).
#[allow(clippy::too_many_arguments)]
fn classic_frame(
    v: &mut VatsMode,
    keys: &Keys,
    combat: &Combat,
    parts: &ActorParts,
    mines: Option<&crate::mines::Mines>,
    p4b: Option<&crate::codemod_p4b::Phase4bBridge>,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    player: &mut Player,
    control: &PlayerControl,
    real_dt: f32,
    follow_target: bool,
    sounds: &mut Sounds,
) -> Option<(ClassicTarget, usize)> {
    let eye = player.eye();
    let auto_head = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.tweaks.vats_auto_head);
    if v.now - v.classic.scanned_at >= CLASSIC_SCAN {
        v.classic.scanned_at = v.now;
        let (targets, first, missed) = classic_targets(v, combat, mines, p4b, script.as_deref_mut(), sim, phys, eye);
        // Queued attacks whose target is no longer one.
        let mut i = v.queue.len();
        while i > 0 {
            i -= 1;
            let m = v.queue.marks()[i];
            let mark_target = match v.spots.get(i).and_then(|s| s.projectile) {
                Some(pid) => ClassicTarget::Projectile(pid),
                None if v.spots.get(i).is_some_and(|s| s.part == "object") => ClassicTarget::Object(m.target.0),
                None => ClassicTarget::Actor(m.target.0),
            };
            if !targets.iter().any(|c| c.target == mark_target) {
                v.queue.remove(i);
                let s = v.spots.remove(i);
                info!("vats mode: classic: the attack queued on {} {} ({}) is dropped: no longer a target; {:.0} AP reserved", s.name, m.target, s.part, v.queue.reserved());
            }
        }
        // The selection stays on its target; when that is gone it goes to the nearest in
        // the order.
        if !v.classic.selected.is_some_and(|t| targets.iter().any(|c| c.target == t)) {
            let was = v.classic.selected;
            v.classic.selected = first.map(|i| targets[i].target);
            if let (Some(was), Some(now)) = (was, v.classic.selected) {
                info!("vats mode: classic: {} is no longer a target; {} selected", was.log_id(), now.log_id());
            }
        }
        v.classic.targets = targets;
        if v.classic.selected.is_none() {
            info!("vats mode: classic: no target left: {}", missed.text(CLASSIC_FRONT));
            end(v, "no target left", sounds);
            return None;
        }
    }
    let n = v.classic.targets.len();
    let mut at = v.classic.selected.and_then(|t| v.classic.targets.iter().position(|c| c.target == t))?;
    let switched = keys.target_step != 0 && n > 1;
    if switched {
        at = classic::cycle(at, n, keys.target_step);
        v.classic.selected = Some(v.classic.targets[at].target);
        info!("vats mode: classic: target {} of {n}, {}", at + 1, v.classic.targets[at].target.log_id());
        sounds.play(v, "UIVATSSelectTarget");
    }
    let target = v.classic.targets[at].target;
    // Rebuild the preview on the same frame the selected target changes so best/head part
    // selection, UI, and same-frame queueing see the new target immediately.
    let preview_rebuilt = v.preview.target != Some(target);
    if preview_rebuilt {
        preview(v, combat, parts, mines, p4b, script, sim, phys, player, control, Some((target, 0)));
    }
    pick_initial_classic_part(v, target, auto_head);
    let parts_len = if v.preview.target == Some(target) { v.preview.parts.len() } else { 0 };
    if parts_len > 0 {
        if keys.part_step != 0 && parts_len > 1 {
            v.classic.part = classic::cycle(v.classic.part, parts_len, keys.part_step);
            let p = &v.preview.parts[v.classic.part];
            info!("vats mode: classic: part {} ({})", p.spot.part, chance_text(p.spot.chance));
            sounds.play(v, PART_SOUND);
        }
        // The pointer moved: the part whose box it is in, else the part of the target's
        // body its line into the world meets first (so a part in front of another is the
        // one taken, and anywhere on a large body counts), else the part whose point is
        // nearest it on the screen [design: the original picks on the body, observed on
        // the owner's screenshot with the pointer on Sunny Smiles's torso].
        // Skip hover indices on the frame a target changes, since `VatsTiles` holds the
        // previous target's boxes until drawn again.
        if !switched && !preview_rebuilt {
            let on_body = keys.ray.and_then(|(from, dir)| match (target, phys.ray(from, dir, REACH, shot_filter(phys))?.owner) {
                (ClassicTarget::Actor(actor), Owner::Actor { form_id, part, .. }) if form_id == actor && part != fnv_phys::actors::WHOLE => {
                    v.preview.parts.iter().position(|p| p.covers(Some(part)))
                }
                (ClassicTarget::Object(object), Owner::Ref { form_id, .. }) if form_id == object => Some(0),
                _ => None,
            });
            let picked = keys.hover_part.or(on_body).or(keys.near_part);
            if keys.pointer_moved {
                v.pointed = picked.is_some();
            }
            if let Some(i) = picked.filter(|&i| i < parts_len && i != v.classic.part) {
                v.classic.part = i;
                let p = &v.preview.parts[i];
                info!("vats mode: classic: part {} ({}), {}", p.spot.part, chance_text(p.spot.chance), if keys.pointer_moved { "under the pointer" } else { "by the left stick" });
                sounds.play(v, PART_SOUND);
            }
        }
        v.classic.part = v.classic.part.min(parts_len - 1);
    }
    // Keep a validated body contact under its finger until the terminal edge.
    // Ordinary selection resumes target follow (vats-classic.md §5).
    if let Some(p) = classic_target_point_of(phys, combat, mines, p4b, sim, target).filter(|_| follow_target) {
        let (heading, pitch) = Crosshair::aim_at(control.crosshair.as_ref(), eye, p);
        player.heading = classic::ease_angle(player.heading, heading, classic::TURN_RATE, real_dt);
        player.pitch = classic::ease_angle(player.pitch, pitch, classic::TURN_RATE, real_dt);
    }
    Some((target, v.classic.part))
}

/// The point to aim at on an actor: its part's capsule centre, the whole capsule's aim
/// point without parts.
fn point_of(phys: &PhysState, actor: u32, part: Option<u8>) -> Option<[f32; 3]> {
    match part {
        Some(p) => phys.world.actor_part_center(actor, p).or_else(|| phys.world.actor_aim_point(actor)),
        None => phys.world.actor_aim_point(actor),
    }
}

/// The marks follow their actors, moving objects, and projectiles while they fly.
fn follow(v: &mut VatsMode, phys: &PhysState, combat: &Combat) {
    let marks: Vec<_> = v.queue.marks().to_vec();
    for (m, s) in marks.iter().zip(v.spots.iter_mut()) {
        if let Some(id) = s.projectile {
            match combat.projectile_at(id) {
                Some(p) => s.point = p,
                None => s.lost = true,
            }
            continue;
        }
        if s.part == "object" {
            if let Some(p) = phys.world.ref_collision_middle(m.target.0) {
                s.point = p;
            }
            continue;
        }
        if let Some(p) = point_of(phys, m.target.0, m.part) {
            s.point = p;
        }
    }
}

/// Why an actor cannot be marked (§6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bar {
    Dead,
    /// Cloaked, and the player has no Enhanced Sensors.
    Cloaked,
    /// No VATS Melee, with a melee weapon in hand.
    NoVatsMelee,
    /// A companion, under the player's Ignore Companions tweak.
    Companion,
    /// Never a VATS target (`fnv_game::Game::vats_untargetable`), with the reason.
    NoTarget(&'static str),
}

/// Whether `actor` may be marked (§6): `Ok(true)` when it is cloaked and Enhanced Sensors
/// lets it be marked all the same.
fn barred(v: &VatsMode, script: Option<&mut ScriptState>, sim: &mut SimState, actor: u32) -> Result<bool, Bar> {
    let melee = v.weapon.as_ref().is_some_and(|w| w.style == AttackStyle::Melee);
    barred_for(melee, script, sim, actor)
}

fn barred_for(melee: bool, mut script: Option<&mut ScriptState>, sim: &mut SimState, actor: u32) -> Result<bool, Bar> {
    if crate::combat::is_dead(script.as_deref(), actor) {
        return Err(Bar::Dead);
    }
    // The player's tweak: companions are not targets [design: docs/design/tweaks.md].
    if script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.tweaks.vats_ignores_companions && rt.game.is_teammate(FormId(actor))) {
        return Err(Bar::Companion);
    }
    // The player's tweak: with Shift held, no one who would not fight the player [design: docs/design/tweaks.md].
    if SHIFT_HELD.load(std::sync::atomic::Ordering::Relaxed) {
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.tweaks.vats_shift_ignores_friends) {
            if !crate::script::with_world(rt, sim, |rt| rt.game.would_attack_player_in_view(FormId(actor))) {
                return Err(Bar::Companion);
            }
        }
    }
    // SetVATSTargetable 0 (`fnv_extender::nvse_jip14`): no target of the classic style either.
    if script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| !rt.game.actor_vats_targetable(FormId(actor))) {
        return Err(Bar::NoTarget("SetVATSTargetable 0"));
    }
    // A cloaked actor (Invisibility or Chameleon at least 1: a Stealth Boy, a Nightkin's
    // cloak) is not marked unless the player has Enhanced Sensors, whose entry point 69 Has
    // Improved Detection gives "VATS targeting of cloaked enemies" [documented: GECK wiki
    // Perk entry points; hypothesis: the actor values are what "cloaked" reads]
    // (perk-entry-points.md §13).
    let mut cloaked = false;
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        let (c, sensors, never) = crate::script::with_world(rt, sim, |rt| {
            let g = &mut rt.game;
            let av = |g: &mut fnv_game::Game, v: u16| fnv_game::functions::actor_value_capped(g, FormId(actor), v);
            let cloaked = av(g, fnv_game::detection::INVISIBILITY) >= 1.0 || av(g, fnv_game::detection::CHAMELEON) >= 1.0;
            (cloaked, cloaked && g.player_has_entry(fnv_game::perks::HAS_IMPROVED_DETECTION), g.vats_untargetable(FormId(actor)))
        });
        if let Some(why) = never {
            return Err(Bar::NoTarget(why));
        }
        if c && !sensors {
            return Err(Bar::Cloaked);
        }
        cloaked = c;
    }
    // "The player cannot go into VATS with this NPC if he has a melee weapon equipped"
    // [documented: GECK wiki Category:NPC, No VATS Melee] (actor-flags.md §1).
    // The base from the simulation: the game's world is not attached outside its turn.
    let flagged = melee
        && sim.base_of(actor).is_some_and(|b| script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| { let (seed, at) = sim.pick(&rt.game, FormId(actor)); rt.game.runtime_template_source(b, seed, at, |_| false).is_some_and(|(_, d)| d.no_vats_melee) }));
    if flagged {
        return Err(Bar::NoVatsMelee);
    }
    Ok(cloaked)
}

/// What a mark on `actor`'s `part` at `point` is (§17.2, §17.3): the names, the part's
/// base chance and size, the to-hit perks seeing it as the shot, and its chance now; with
/// the perks' names for the log. A mark and the preview of a part (§17.5) both come from
/// here, so the preview's figure is the one the mark then shows.
#[allow(clippy::too_many_arguments)]
fn spot_on(v: &VatsMode, combat: &Combat, parts: &ActorParts, script: Option<&mut ScriptState>, sim: &mut SimState, player: &Player, actor: u32, part: Option<u8>, point: [f32; 3], earlier: u32) -> (Spot, Vec<String>) {
    let bp = combat.vats_part(parts, actor, part);
    let part_name = match (part, bp.as_ref().and_then(|b| b.name.clone())) {
        (Some(crate::hitvol::WEAPON_PART), _) => "its weapon".to_string(),
        (_, Some(n)) => n,
        (Some(p), None) => format!("part {p}"),
        (None, None) => "whole".to_string(),
    };
    let condition = bp.as_ref().and_then(|b| b.actor_value.as_deref()).and_then(fnv_game::combat::limb_condition);
    // The name the health bar shows (`crate::hud_target`): the template chain's, through the
    // leveled list to the entry picked for this actor, and never an Editor ID (#3445).
    let name = sim.ref_shown_name(script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game), actor).unwrap_or_default().to_string();
    // The part's base chance (§17.2): its BPTD To Hit Chance; an actor without
    // parts, or the weapon it holds, our own.
    let (base, size) = match (part, bp.as_ref()) {
        (Some(WEAPON_PART), _) => (HELD_WEAPON_TO_HIT, SIZE_HELD_WEAPON),
        (_, Some(b)) => (b.to_hit_chance as f32, fnv_combat::vats::part_size(b.actor_value.as_deref())),
        (_, None) => (WHOLE_TO_HIT, SIZE_TORSO),
    };
    // The to-hit perks see this mark as the shot (§17.3).
    let shot = v.weapon.as_ref().map(|w| fnv_game::vats::VatsShot {
        weapon: w.id,
        target: FormId(actor),
        distance: crate::combat::distance(player.eye(), point) as f64,
        condition,
        success: false,
        height: (point[2] - player.feet[2]) as f64,
        action: fnv_game::vats::VATS_ACTION_ATTACK,
    });
    let (perks, names) = match (shot, script.and_then(|s| s.rt.as_mut())) {
        (Some(shot), Some(rt)) => with_world(rt, sim, |rt| {
            let perks = rt.game.vats_hit_perks(shot);
            let names: Vec<String> = perks.ops.iter().map(|(p, _)| rt.game.data.name(*p)).collect();
            (perks, names)
        }),
        _ => (HitPerks::default(), Vec::new()),
    };
    let mut spot = Spot { point, name, part: part_name, condition, base, size, perks, earlier, chance: 0.0, landed: None, special: false, damage: 0.0, projectile: None, mine: false, lost: false, seen: None, watch_serial: 0, prerolled_hit: None, prerolled_crit: None, prerolled_dismember: None, prerolled_outcome: None, custom_weakpoint: None };
    if let Some(w) = v.weapon.as_ref() {
        spot.chance = chance_of(&spot, w, player.eye(), combat.vats_cone);
    }
    (spot, names)
}

/// Selected Code Mods 0.4 custom weakpoint metadata carried from a [`PreviewPart`]
/// into a queued [`Spot`].
#[derive(Debug, Clone, PartialEq)]
struct CustomWeakpointMark {
    token: u64,
    display_name: String,
    base_to_hit: f32,
}

/// Resolved Classic VATS preview selection passed to [`mark_actor`] / [`mark_object`].
struct SelectedPreviewMark {
    target: ClassicTarget,
    part: Option<u8>,
    point: [f32; 3],
    custom: Option<CustomWeakpointMark>,
}

/// Resolve the currently selected Classic VATS preview part into the arguments
/// passed to [`mark_actor`] / [`mark_object`], preserving any custom weakpoint token.
fn selected_preview_mark(v: &VatsMode) -> Option<SelectedPreviewMark> {
    let target = v.classic.selected?;
    let p = v.preview.parts.get(v.classic.part)?;
    let custom = p.spot.custom_weakpoint.map(|token| CustomWeakpointMark {
        token,
        display_name: p.spot.part.clone(),
        base_to_hit: p.spot.base,
    });
    Some(SelectedPreviewMark {
        target,
        part: p.part,
        point: p.spot.point,
        custom,
    })
}

/// One choice on the target before it is marked (§17.5): the body parts of one limb
/// condition (#9449).
#[derive(Debug, Clone, Default)]
struct PreviewPart {
    /// The part a mark on it is aimed at ([`aim_part`]; `None`: the whole actor, one capsule).
    part: Option<u8>,
    /// Every part of the choice, in the record's order (empty: no body part).
    group: Vec<u8>,
    /// What a mark on it would be: its point now and its chance now.
    spot: Spot,
    /// Drawn this frame: in sight and not marked already.
    shown: bool,
    /// The part the crosshair is on: a click marks it.
    under: bool,
    /// The classic style: the attacks queued on it (vats-classic.md §4).
    queued: u32,
    /// The classic style: the part's condition now, 0 (crippled) to 1; `None` for a part
    /// without a condition actor value.
    condition: Option<f32>,
    /// What one attack on it would take off the target's Health if it lands (a burst's
    /// rounds together), read as often as the parts are.
    damage: f32,
    /// Local world-space offset for Code Mods 0.4 custom weakpoints.
    custom_offset: [f32; 3],
}

impl PreviewPart {
    /// Whether `part` is one of this choice's.
    fn covers(&self, part: Option<u8>) -> bool {
        self.part == part || part.is_some_and(|q| self.group.contains(&q))
    }
}

/// The part of a choice the classic style's attacks go to: the one with the lowest body part
/// type, wherever the pointer is and whichever is nearest [observed: three creatures' groups,
/// captures `p53i`, `p53m`, `p53q` and `p53s` (`…_9449`), 2026-12-24, #9886; hypothesis: that
/// the type is what decides]. `parts` holds each part, its type
/// (`fnv_combat::data::BodyPart::location`) and whether the world hides it ([`hidden`]). One
/// hidden is passed over while another is not; without a type a part comes last, and of equal
/// types the first in the record goes first [design: not seen in the original].
fn fixed_part(parts: &[(u8, i32, bool)]) -> Option<u8> {
    parts.iter().min_by_key(|p| (p.2, if p.1 < 0 { i32::MAX } else { p.1 })).map(|p| p.0)
}

/// Which part of a choice a mark on it is aimed at in the other styles, NVForever's own: the
/// part under the crosshair (`under`), which a click hits; else the one aimed at before (`was`) while it is in sight, so the label
/// stays put; else the nearest to the eye in sight, or the nearest of all. `parts` holds each
/// part, its distance and whether it is in sight [design, #9449].
fn aim_part(parts: &[(u8, f32, bool)], under: Option<u8>, was: Option<u8>) -> Option<u8> {
    let has = |q: &u8| parts.iter().any(|p| p.0 == *q);
    let seen = |q: &u8| parts.iter().any(|p| p.0 == *q && p.2);
    let nearest = |sight: bool| parts.iter().filter(|p| p.2 || !sight).min_by(|a, b| a.1.total_cmp(&b.1)).map(|p| p.0);
    under.filter(has).or(was.filter(seen)).or_else(|| nearest(true)).or_else(|| nearest(false))
}

/// The head among a target's parts: the one whose condition actor value is Perception
/// Condition (`fnv_game::combat::HEAD`).
fn head_part(parts: &[PreviewPart]) -> Option<usize> {
    parts.iter().position(|p| p.spot.condition == Some(fnv_game::combat::HEAD))
}

/// The target whose parts' chances are shown before marking (§17.5).
#[derive(Debug, Clone, Default)]
struct Preview {
    target: Option<ClassicTarget>,
    parts: Vec<PreviewPart>,
    /// Real seconds when the parts (and their perks) were last worked out.
    built_at: f64,
    /// The classic style: the actor's health now and at most.
    health: Option<(f32, f32)>,
}

/// The preview's actor, when the crosshair is not on one, is the nearest valid actor
/// within this angle of the crosshair's line, degrees [design].
pub const PREVIEW_CONE: f32 = 10.0;
/// The preview's parts, their names and their perks are worked out again this often,
/// real seconds (their points and chances every frame) [design: the perks' conditions
/// may read the distance; four times a second keeps them as fresh as the eye can tell].
const PREVIEW_REBUILD: f64 = 0.25;
/// The most preview labels drawn at once [engineering choice: a skeleton's parts and its
/// weapon].
const MAX_PREVIEW: usize = 24;

/// The shots' filter: through what the character passes and the actors' walking
/// capsules (their hit volumes are their bodies).
fn shot_filter(phys: &PhysState) -> Filter {
    let mut filter = Filter { exclude_layers: layers::shot_ignores(), ..Default::default() };
    filter.exclude.extend(phys.npcs.values().map(|b| b.ch.key()));
    filter
}

/// The line-of-sight filter: world geometry only (actors' capsules, hit volumes and
/// ragdolls are transparent, so an actor standing before a wall cannot mask it).
fn sight_filter() -> Filter {
    Filter { no_actors: true, exclude_layers: layers::shot_ignores(), ..Default::default() }
}

/// The actor to preview (§17.5) and, when the crosshair is on it, the part it is on: the
/// one under the crosshair, else the nearest living actor with a hit volume within
/// [`PREVIEW_CONE`] of the crosshair's line, in reach and in sight.
fn preview_target(phys: &mut PhysState, script: Option<&ScriptState>, from: [f32; 3], dir: [f32; 3], reach: f32, filter: &Filter) -> Option<(u32, Option<Option<u8>>)> {
    if let Some(h) = phys.ray(from, dir, reach, filter.clone()) {
        if let Owner::Actor { form_id, part, .. } = h.owner {
            if !crate::combat::is_dead(script, form_id) {
                return Some((form_id, Some((part != fnv_phys::actors::WHOLE).then_some(part))));
            }
        }
    }
    let cos_cone = PREVIEW_CONE.to_radians().cos();
    let mut best: Option<(f32, u32, [f32; 3])> = None;
    for actor in phys.world.actor_volumes() {
        if actor == FormId::PLAYER_REF.0 {
            continue;
        }
        let Some(p) = phys.world.actor_aim_point(actor) else { continue };
        let d = [p[0] - from[0], p[1] - from[1], p[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if !(1.0..=reach).contains(&len) {
            continue;
        }
        let cos = (d[0] * dir[0] + d[1] * dir[1] + d[2] * dir[2]) / len;
        if cos < cos_cone || best.is_some_and(|b| cos <= b.0) || crate::combat::is_dead(script, actor) {
            continue;
        }
        best = Some((cos, actor, p));
    }
    let (_, actor, p) = best?;
    in_sight(phys, from, p).then_some((actor, None))
}

/// Whether the line from `from` to `to` meets no world before it: actors are excluded
/// by [`sight_filter`] so an actor in front of a wall cannot mask the wall behind it.
fn in_sight(phys: &mut PhysState, from: [f32; 3], to: [f32; 3]) -> bool {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if len < 1.0 {
        return true;
    }
    let dir = [d[0] / len, d[1] / len, d[2] / len];
    match phys.ray(from, dir, len, sight_filter()) {
        None => true,
        Some(h) => h.distance >= len - 2.0,
    }
}

/// Whether the classic style gives a choice of `parts` parts, aimed at `point`, a chance: one
/// of several parts keeps it with a post in the line of fire ([`hidden`]).
fn classic_sees(phys: &mut PhysState, eye: [f32; 3], point: [f32; 3], parts: usize) -> bool {
    if parts > 1 { !hidden(phys, eye, point) } else { in_sight(phys, eye, point) }
}

/// Whether `actor` has lost body part `part` (`fnv_game::Game::limb_gone`).
fn part_gone(combat: &Combat, parts: &ActorParts, script: Option<&ScriptState>, actor: u32, part: Option<u8>) -> bool {
    let Some(rt) = script.and_then(|s| s.rt.as_ref()) else { return false };
    if part == Some(WEAPON_PART) || rt.game.limbs_gone(FormId(actor)).is_empty() {
        return false;
    }
    combat.vats_part(parts, actor, part).is_some_and(|b| rt.game.limb_gone(FormId(actor), b.location()))
}

/// Whether the line from `from` to placed object `object` at `to` is not blocked by other
/// world geometry (meeting `object`'s own collider counts as unobstructed).
fn object_in_sight(phys: &mut PhysState, from: [f32; 3], object: u32, to: [f32; 3]) -> bool {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if len < 1.0 {
        return true;
    }
    let dir = [d[0] / len, d[1] / len, d[2] / len];
    match phys.ray(from, dir, len, sight_filter()) {
        None => true,
        Some(h) => matches!(h.owner, Owner::Ref { form_id, .. } if form_id == object) || h.distance >= len - 2.0,
    }
}

fn projectile_name(is_grenade: bool, mine: bool, explosive: bool) -> &'static str {
    if mine {
        "Mine"
    } else if is_grenade {
        "Grenade"
    } else if explosive {
        "Explosive"
    } else {
        "Projectile"
    }
}

fn object_name(sim: &SimState, script: Option<&ScriptState>, object: u32) -> String {
    let game = script.and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    sim.ref_shown_name(game, object)
        .filter(|s| !s.is_empty())
        .or_else(|| sim.base_of(object).and_then(|b| sim.name(b)).filter(|s| !s.is_empty()))
        .as_deref()
        .unwrap_or("?")
        .to_string()
}

/// The choices an actor's preview shows: the body parts its hit volume has a capsule for,
/// those of one limb condition together [observed: docs/spec-notes/combat-data.md §1.5, one
/// box, name and chance for a radscorpion's four legs of a side; the actor value as the key is
/// the note's hypothesis] (#9449), in the order of each choice's first part in the body part
/// data. A part without a limb condition, and the weapon it holds, stand alone; an actor with
/// one capsule has no choice (empty).
fn parts_of(phys: &PhysState, parts: &ActorParts, actor: u32, limb: impl Fn(u8) -> Option<u16>) -> Vec<Vec<u8>> {
    let mut out: Vec<(Option<u16>, Vec<u8>)> = Vec::new();
    if phys.world.actor_part_count(actor) > 0 {
        if let Some(posed) = parts.by_ref.get(&actor) {
            for s in &posed.segments {
                if out.iter().any(|(_, g)| g.contains(&s.part)) || phys.world.actor_part_center(actor, s.part).is_none() {
                    continue;
                }
                let key = Some(s.part).filter(|&p| p != WEAPON_PART).and_then(&limb);
                match out.iter_mut().find(|(k, _)| key.is_some() && *k == key) {
                    Some((_, g)) => g.push(s.part),
                    None => out.push((key, vec![s.part])),
                }
            }
        }
    }
    out.into_iter().map(|(_, g)| g).collect()
}

/// While marking, every body part's chance on the previewed target (§17.5): the target and
/// its parts' spots are worked out again when the target changes and every
/// [`PREVIEW_REBUILD`]; their points, chances and sight every frame.
#[allow(clippy::too_many_arguments)]
fn preview(
    v: &mut VatsMode,
    combat: &Combat,
    parts: &ActorParts,
    mines: Option<&crate::mines::Mines>,
    p4b: Option<&crate::codemod_p4b::Phase4bBridge>,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    player: &Player,
    control: &PlayerControl,
    chosen: Option<(ClassicTarget, usize)>,
) {
    let (from, dir) = Crosshair::ray(control.crosshair.as_ref(), player.eye(), player.look_dir());
    let reach = v.weapon.as_ref().map_or(REACH, |w| w.reach);
    // An explicit target comes from Classic selection or a validated body touch.
    // The touch consumer resolves the actual part after this preview is built;
    // without either owner, Mark and Fire follows the ordinary crosshair.
    let (target, under) = match chosen {
        Some((target, _)) => (Some(target), None),
        None => {
            let filter = shot_filter(phys);
            match preview_target(phys, script.as_deref(), from, dir, reach, &filter) {
                Some((actor, part)) => (Some(ClassicTarget::Actor(actor)), part),
                None => (None, None),
            }
        }
    };
    let target = realtime::preview_actor(v.real_time_active(), target, script.as_deref());
    let mut pv = std::mem::take(&mut v.preview);
    // The crosshair on another part of a choice takes the choice's aim there at once.
    let moved = under.flatten().is_some_and(|u| target == pv.target && pv.parts.iter().any(|p| p.part != Some(u) && p.group.contains(&u)));
    if target != pv.target || moved || v.now - pv.built_at >= PREVIEW_REBUILD {
        let changed = target != pv.target;
        let was: Vec<u8> = if changed { Vec::new() } else { pv.parts.iter().filter_map(|p| p.part).collect() };
        pv.target = target;
        pv.built_at = v.now;
        pv.parts.clear();
        pv.health = None;
        match target {
            Some(ClassicTarget::Actor(actor)) if barred(v, script.as_deref_mut(), sim, actor).is_ok() => {
                let mut groups = parts_of(phys, parts, actor, |p| combat.vats_part(parts, actor, Some(p)).and_then(|b| fnv_game::combat::limb_condition(b.actor_value.as_deref()?)));
                // A part that is gone is no choice, and no part of one (#9886).
                for group in &mut groups {
                    group.retain(|&p| !part_gone(combat, parts, script.as_deref(), actor, Some(p)));
                }
                groups.retain(|g| !g.is_empty());
                if groups.is_empty() {
                    groups.push(Vec::new());
                }
                let sees = throw_sees(v, combat, script.as_deref());
                for group in groups.into_iter().take(MAX_PREVIEW) {
                    let part = match group.as_slice() {
                        [] => None,
                        &[one] => Some(one),
                        several if v.style == VatsStyle::Classic => {
                            let mut of = Vec::with_capacity(several.len());
                            for &q in several {
                                if let Some(at) = point_of(phys, actor, Some(q)) {
                                    let kind = combat.vats_part(parts, actor, Some(q)).map_or(-1, |b| b.location());
                                    of.push((q, kind, hidden(phys, player.eye(), at)));
                                }
                            }
                            fixed_part(&of)
                        }
                        several => {
                            let mut seen = Vec::with_capacity(several.len());
                            for &q in several {
                                if let Some(at) = point_of(phys, actor, Some(q)) {
                                    seen.push((q, crate::combat::distance(player.eye(), at), in_sight(phys, player.eye(), at)));
                                }
                            }
                            aim_part(&seen, under.flatten(), was.iter().copied().find(|q| several.contains(q)))
                        }
                    };
                    let Some(point) = point_of(phys, actor, part) else { continue };
                    let (mut spot, _) = spot_on(v, combat, parts, script.as_deref_mut(), sim, player, actor, part, point, 0);
                    if let (true, Some(w)) = (sees, v.weapon.as_ref()) {
                        spot.seen = Some(part_seen(phys, player.eye(), point));
                        spot.chance = chance_of(&spot, w, player.eye(), combat.vats_cone);
                    } else if v.style == VatsStyle::Classic && !classic_sees(phys, player.eye(), point, group.len()) {
                        spot.chance = 0.0;
                    }
                    pv.parts.push(PreviewPart { part, group, spot, ..Default::default() });
                }
                // Append any Code Mods 0.4 custom VATS weakpoints registered for this actor.
                if let Some(p4b) = p4b {
                    let base_point = pv
                        .parts
                        .first()
                        .map(|p| p.spot.point)
                        .or_else(|| point_of(phys, actor, None))
                        .unwrap_or([0.0; 3]);
                    for (tok, custom_part) in p4b.vats_parts_for_target(
                        fnv_codemod::phase4b::VatsTarget::ActorRef(actor),
                    ) {
                        let off = custom_part.spec.local_offset;
                        let custom_point = [
                            base_point[0] + off[0],
                            base_point[1] + off[1],
                            base_point[2] + off[2],
                        ];
                        let (mut spot, _) = spot_on(
                            v,
                            combat,
                            parts,
                            script.as_deref_mut(),
                            sim,
                            player,
                            actor,
                            None,
                            custom_point,
                            0,
                        );
                        spot.part = custom_part.spec.display_name;
                        spot.base = (WHOLE_TO_HIT + custom_part.spec.hit_chance_mod).clamp(0.0, 95.0);
                        spot.custom_weakpoint = Some(tok.get());
                        if let (true, Some(w)) = (sees, v.weapon.as_ref()) {
                            spot.seen = Some(part_seen(phys, player.eye(), custom_point));
                            spot.chance = chance_of(&spot, w, player.eye(), combat.vats_cone);
                        } else if v.style == VatsStyle::Classic && !in_sight(phys, player.eye(), custom_point) {
                            spot.chance = 0.0;
                        } else if let Some(w) = v.weapon.as_ref() {
                            spot.chance = chance_of(&spot, w, player.eye(), combat.vats_cone);
                        }
                        let condition = Some((custom_part.hp / custom_part.spec.max_hp.max(1.0)).clamp(0.0, 1.0));
                        pv.parts.push(PreviewPart {
                            part: None,
                            group: Vec::new(),
                            spot,
                            shown: false,
                            under: false,
                            queued: 0,
                            condition,
                            damage: 0.0,
                            custom_offset: off,
                        });
                    }
                }
                // What an attack on each part would do (the enemy bar's damage in sight).
                if let Some(w) = v.weapon.as_ref() {
                    let rounds = match w.style {
                        AttackStyle::Burst { shots, .. } => shots as f32,
                        _ => 1.0,
                    };
                    for p in &mut pv.parts {
                        p.damage = crate::combat::vats_hit_estimate(combat, parts, script.as_deref_mut(), sim, w.id, actor, p.part, 1.0).unwrap_or(0.0) * rounds;
                    }
                }
                // The target screen shows each part's condition, in both styles, and the
                // classic style the target's health (vats-classic.md §4), read as often as the
                // parts are.
                if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                    let (limbs, health) = with_world(rt, sim, |rt| (rt.game.limb_conditions(FormId(actor)), rt.game.health_of(FormId(actor))));
                    for p in &mut pv.parts {
                        p.condition = p.spot.condition.and_then(|c| limbs.get(usize::from(c).wrapping_sub(usize::from(*fnv_game::combat::LIMB_CONDITIONS.start()))).map(|v| (*v as f32 / 100.0).clamp(0.0, 1.0)));
                    }
                    pv.health = Some((health.0 as f32, health.1 as f32));
                }
                if changed {
                    let name = pv.parts.first().map_or("?", |p| p.spot.name.as_str());
                    let figures: Vec<String> = pv.parts.iter().map(|p| format!("{} {}", p.spot.part, chance_text(p.spot.chance))).collect();
                    info!("vats mode: preview {name} {actor:08X}: {}", figures.join(", "));
                }
            }
            Some(ClassicTarget::Object(object)) => {
                if let Some(point) = classic_target_point_of(phys, combat, mines, p4b, sim, ClassicTarget::Object(object)) {
                    let name = object_name(sim, script.as_deref(), object);
                    let shot = v.weapon.as_ref().map(|w| fnv_game::vats::VatsShot {
                        weapon: w.id,
                        target: FormId(object),
                        distance: crate::combat::distance(player.eye(), point) as f64,
                        condition: None,
                        success: false,
                        height: (point[2] - player.feet[2]) as f64,
                        action: fnv_game::vats::VATS_ACTION_ATTACK,
                    });
                    let perks = match (shot, script.as_deref_mut().and_then(|s| s.rt.as_mut())) {
                        (Some(shot), Some(rt)) => with_world(rt, sim, |rt| rt.game.vats_hit_perks(shot)),
                        _ => HitPerks::default(),
                    };
                    let mut spot = Spot {
                        point,
                        name: name.clone(),
                        part: name,
                        condition: None,
                        base: WHOLE_TO_HIT,
                        size: SIZE_TORSO,
                        perks,
                        earlier: 0,
                        chance: 0.0,
                        landed: None,
                        special: false,
                        damage: 0.0,
                        projectile: None,
                        mine: false,
                        lost: false,
                        seen: None,
                        watch_serial: 0,
                        prerolled_hit: None,
                        prerolled_crit: None,
                        prerolled_dismember: None,
                        prerolled_outcome: None,
                        custom_weakpoint: None,
                    };
                    if let Some(w) = v.weapon.as_ref() {
                        spot.chance = if v.style == VatsStyle::Classic && !object_in_sight(phys, player.eye(), object, point) {
                            0.0
                        } else {
                            chance_of(&spot, w, player.eye(), combat.vats_cone)
                        };
                    }
                    if changed {
                        info!("vats mode: preview {} {object:08X}: {}", spot.name, chance_text(spot.chance));
                    }
                    let base_object_name = spot.name.clone();
                    pv.parts.push(PreviewPart { part: None, group: Vec::new(), spot, shown: false, under: false, queued: 0, condition: None, damage: 0.0, custom_offset: [0.0; 3] });
                    // Also append any Code Mods 0.4 custom VATS weakpoints registered on a
                    // Vehicle or Rig HandleToken explicitly bound to this world-reference FormId
                    // (never cast `FormId` directly to `HandleToken`).
                    if let Some(p4b) = p4b {
                        let bound_targets = [
                            p4b.vehicle_token_for_ref(object).map(fnv_codemod::phase4b::VatsTarget::Vehicle),
                            p4b.rig_token_for_ref(object).map(fnv_codemod::phase4b::VatsTarget::Rig),
                        ];
                        for target_kind in bound_targets.into_iter().flatten() {
                            for (tok, custom_part) in p4b.vats_parts_for_target(target_kind) {
                                let off = custom_part.spec.local_offset;
                                let custom_point = [
                                    point[0] + off[0],
                                    point[1] + off[1],
                                    point[2] + off[2],
                                ];
                                let mut cspot = Spot {
                                    point: custom_point,
                                    name: base_object_name.clone(),
                                    part: custom_part.spec.display_name,
                                    condition: None,
                                    base: (WHOLE_TO_HIT + custom_part.spec.hit_chance_mod).clamp(0.0, 95.0),
                                    size: SIZE_TORSO,
                                    perks: HitPerks::default(),
                                    earlier: 0,
                                    chance: 0.0,
                                    landed: None,
                                    special: false,
                                    damage: 0.0,
                                    projectile: None,
                                    mine: false,
                                    lost: false,
                                    seen: None,
                                    watch_serial: 0,
                                    prerolled_hit: None,
                                    prerolled_crit: None,
                                    prerolled_dismember: None,
                                    prerolled_outcome: None,
                                    custom_weakpoint: Some(tok.get()),
                                };
                                if let Some(w) = v.weapon.as_ref() {
                                    cspot.chance = if v.style == VatsStyle::Classic && !object_in_sight(phys, player.eye(), object, custom_point) {
                                        0.0
                                    } else {
                                        chance_of(&cspot, w, player.eye(), combat.vats_cone)
                                    };
                                }
                                let condition = Some((custom_part.hp / custom_part.spec.max_hp.max(1.0)).clamp(0.0, 1.0));
                                pv.parts.push(PreviewPart {
                                    part: None,
                                    group: Vec::new(),
                                    spot: cspot,
                                    shown: false,
                                    under: false,
                                    queued: 0,
                                    condition,
                                    damage: 0.0,
                                    custom_offset: off,
                                });
                            }
                        }
                    }
                }
            }
            Some(ClassicTarget::Projectile(pid)) => {
                if let Some(point) = combat.projectile_at(pid) {
                    let is_grenade = combat.live_grenades().iter().any(|g| g.id == pid);
                    let info = combat.vats_projectiles().into_iter().find(|p| p.id == pid);
                    let name = projectile_name(is_grenade, info.is_some_and(|p| p.mine), info.is_some_and(|p| p.explosive)).to_string();
                    let mut spot = Spot { point, name: name.clone(), part: name, base: WHOLE_TO_HIT, size: SIZE_HELD_WEAPON, projectile: Some(pid), ..Default::default() };
                    if let Some(w) = v.weapon.as_ref() {
                        spot.chance = if v.style == VatsStyle::Classic && !in_sight(phys, player.eye(), point) {
                            0.0
                        } else {
                            chance_of(&spot, w, player.eye(), combat.vats_cone)
                        };
                    }
                    if changed {
                        info!("vats mode: preview {} proj:{pid}: {}", spot.name, chance_text(spot.chance));
                    }
                    pv.parts.push(PreviewPart { part: None, group: Vec::new(), spot, shown: false, under: false, queued: 0, condition: None, damage: 0.0, custom_offset: [0.0; 3] });
                }
            }
            _ => {}
        }
    }
    if let (Some(target), Some(w)) = (pv.target, v.weapon.as_ref()) {
        let eye = player.eye();
        let one = pv.parts.len() == 1;
        // The target a code mod's hit-chance hook is told of (none for a projectile).
        let target_id = FormId(match target {
            ClassicTarget::Actor(id) | ClassicTarget::Object(id) => id,
            ClassicTarget::Projectile(_) => 0,
        });
        for (i, p) in pv.parts.iter_mut().enumerate() {
            let at = match target {
                ClassicTarget::Actor(actor) => point_of(phys, actor, p.part),
                ClassicTarget::Object(object) => classic_target_point_of(phys, combat, mines, p4b, sim, ClassicTarget::Object(object)),
                ClassicTarget::Projectile(pid) => combat.projectile_at(pid),
            };
            if let Some(at) = at {
                p.spot.point = [
                    at[0] + p.custom_offset[0],
                    at[1] + p.custom_offset[1],
                    at[2] + p.custom_offset[2],
                ];
            }
            let queued = match target {
                ClassicTarget::Actor(actor) => v.queue.marks().iter().zip(&v.spots).filter(|(m, s)| s.projectile.is_none() && s.part != "object" && m.target.0 == actor && p.covers(m.part) && s.custom_weakpoint == p.spot.custom_weakpoint).count() as u32,
                ClassicTarget::Object(object) => v.queue.marks().iter().zip(&v.spots).filter(|(m, s)| s.projectile.is_none() && s.part == "object" && m.target.0 == object && s.custom_weakpoint == p.spot.custom_weakpoint).count() as u32,
                ClassicTarget::Projectile(pid) => v.spots.iter().filter(|s| s.projectile == Some(pid)).count() as u32,
            };
            if let Some((_, place)) = chosen {
                // The classic style: the selected part is the bracketed one, a part with
                // attacks queued keeps its label and counts them, and Concentrated Fire's
                // bonus for the next attack shows before it is queued. Occluded parts stay
                // visible on the target screen at 0% (while `throw_sees` keeps its `part_seen`
                // weighting).
                p.spot.earlier = queued;
                let visible = match target {
                    ClassicTarget::Actor(_) => classic_sees(phys, eye, p.spot.point, p.group.len()),
                    ClassicTarget::Projectile(_) => in_sight(phys, eye, p.spot.point),
                    ClassicTarget::Object(object) => object_in_sight(phys, eye, object, p.spot.point),
                };
                let vanilla = if v.style == VatsStyle::Classic && p.spot.seen.is_none() && !visible {
                    0.0
                } else {
                    chance_of(&p.spot, w, eye, combat.vats_cone)
                };
                p.spot.chance = live_chance(script.as_deref_mut(), sim, target_id, w, vanilla);
                p.under = i == place;
                p.queued = queued;
                p.shown = true;
                continue;
            }
            p.spot.chance = live_chance(script.as_deref_mut(), sim, target_id, w, chance_of(&p.spot, w, eye, combat.vats_cone));
            // With one capsule the whole actor is under the crosshair whenever it is.
            p.under = under.is_some_and(|u| one || p.covers(u));
            // A part marked already shows its mark's label only.
            p.shown = queued == 0 && in_sight(phys, from, p.spot.point);
        }
    }
    v.preview = pv;
}

/// Left click: mark the actor (and body part) under the crosshair (§6, §7.2).
#[allow(clippy::too_many_arguments)]
fn mark(
    v: &mut VatsMode,
    combat: &Combat,
    parts: &ActorParts,
    mines: Option<&crate::mines::Mines>,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    player: &Player,
    control: &PlayerControl,
    hud: &mut HudMessage,
    sounds: &mut Sounds,
) {
    let (from, dir) = Crosshair::ray(control.crosshair.as_ref(), player.eye(), player.look_dir());
    let reach = v.weapon.as_ref().map_or(REACH, |w| w.reach);
    // Through what the character passes and the actors' walking capsules (their hit
    // volumes are their bodies), as the shots go.
    let mut filter = Filter { exclude_layers: layers::shot_ignores(), ..Default::default() };
    filter.exclude.extend(phys.npcs.values().map(|b| b.ch.key()));
    let hit = phys.ray(from, dir, reach, filter);
    // A projectile in flight, under the player's tweaks, nearer than what the ray met
    // [design: docs/design/tweaks.md].
    let rules = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| ProjectileRules::of(&rt.game.tweaks)).unwrap_or_default();
    if rules.on {
        let until = hit.as_ref().map_or(reach, |h| crate::combat::distance(from, h.point) + PROJECTILE_PICK);
        if let Some(p) = projectile_under(&combat.vats_projectiles(), &rules, from, dir, until) {
            let is_grenade = combat.live_grenades().iter().any(|g| g.id == p.id);
            mark_projectile(v, p, is_grenade, script, sim, phys, player, hud, sounds);
            return;
        }
    }
    // A placed object VATS may target (§20): a destructible flagged VATS Targetable, or
    // one a script's SetVatsTarget turned on.
    if let Some((object, point)) = hit.as_ref().and_then(|h| match h.owner {
        Owner::Ref { form_id, .. } => Some((form_id, h.point)),
        _ => None,
    }) {
        let targetable = script.as_deref_mut().and_then(|s| s.rt.as_mut()).is_some_and(|rt| with_world(rt, sim, |rt| rt.game.vats_targetable(FormId(object))));
        // The player's tweak: a live mine lying in the world [design: docs/design/tweaks.md].
        let targetable = targetable || (rules.mines && mines.is_some_and(|m| m.is_live(FormId(object))));
        if targetable {
            mark_object(v, object, point, mines, script, sim, phys, player, hud, sounds, None);
        } else {
            info!("vats mode: nothing to mark under the crosshair ({object:08X} is not a VATS target)");
        }
        return;
    }
    let Some((actor, part)) = hit.as_ref().and_then(|h| match h.owner {
        Owner::Actor { form_id, part, .. } => Some((form_id, (part != fnv_phys::actors::WHOLE).then_some(part))),
        _ => None,
    }) else {
        info!("vats mode: nothing to mark under the crosshair");
        return;
    };
    let fallback = hit.map_or(from, |h| h.point);
    mark_actor(v, combat, parts, script, sim, phys, player, hud, sounds, actor, part, fallback, false, None);
}

/// Mark `actor` on `part` (§6, §7.2): the crosshair's click, and the classic style's
/// queued attack on the selected part (vats-classic.md §4). `fallback` is the mark's
/// point when the part has no volume to give one.
#[allow(clippy::too_many_arguments)]
fn mark_actor(
    v: &mut VatsMode,
    combat: &Combat,
    parts: &ActorParts,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    player: &Player,
    hud: &mut HudMessage,
    sounds: &mut Sounds,
    actor: u32,
    part: Option<u8>,
    fallback: [f32; 3],
    special: bool,
    custom_weakpoint: Option<CustomWeakpointMark>,
) {
    // SetVATSTargetable 0 (`fnv_extender::nvse_jip14`).
    if script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| !rt.game.actor_vats_targetable(FormId(actor))) {
        info!("vats mode: {actor:08X} is not a VATS target (SetVATSTargetable 0): not marked");
        return;
    }
    match barred(v, script.as_deref_mut(), sim, actor) {
        Err(Bar::Dead) => {
            info!("vats mode: {actor:08X} is dead: not marked");
            return;
        }
        Err(Bar::Cloaked) => {
            v.stats.refused += 1;
            info!("vats mode: {actor:08X} is cloaked: not marked (Enhanced Sensors would let the player mark it)");
            return;
        }
        Err(Bar::NoTarget(why)) => {
            v.stats.refused += 1;
            info!("vats mode: {actor:08X} is {why}: not marked");
            return;
        }
        Err(Bar::NoVatsMelee) => {
            v.stats.refused += 1;
            info!("vats mode: {actor:08X} is flagged No VATS Melee: not marked with a melee weapon");
            return;
        }
        Err(Bar::Companion) => {
            v.stats.refused += 1;
            info!("vats mode: {actor:08X} is a companion: not marked (tweak)");
            return;
        }
        Ok(true) => info!("vats mode: {actor:08X} is cloaked: marked through Enhanced Sensors"),
        Ok(false) => {}
    }
    let ap_now = ap_to_mark(script.as_deref_mut(), sim);
    // The marks already on the same choice, whichever of its parts they are aimed at (#9449).
    let choice = v.preview.parts.iter().filter(|_| v.preview.target == Some(ClassicTarget::Actor(actor))).find(|p| p.covers(part));
    let earlier = v.queue.marks().iter().filter(|m| m.target.0 == actor && (m.part == part || choice.is_some_and(|c| c.covers(m.part)))).count() as u32;
    // The classic style's special attack costs its own AP (vats-classic.md §9).
    let special = v.weapon.as_ref().and_then(|w| w.special).filter(|_| special && v.style == VatsStyle::Classic);
    let cost = special.map_or(v.queue.cost, |(_, cost)| cost);
    match v.queue.push_costing(FormId(actor), part, ap_now, cost) {
        Ok(k) => {
            let point = if custom_weakpoint.is_some() {
                fallback
            } else {
                point_of(phys, actor, part).unwrap_or(fallback)
            };
            v.stats.marks += 1;
            let sees = throw_sees(v, combat, script.as_deref());
            let (mut spot, names) = spot_on(v, combat, parts, script.as_deref_mut(), sim, player, actor, part, point, earlier);
            if let Some(cw) = custom_weakpoint {
                spot.part = cw.display_name;
                spot.base = cw.base_to_hit;
                spot.custom_weakpoint = Some(cw.token);
                if let Some(w) = v.weapon.as_ref() {
                    spot.chance = chance_of(&spot, w, player.eye(), combat.vats_cone);
                }
            }
            // The player's tweak: a thrown weapon's chance by how much of the part shows.
            // Otherwise, in Classic VATS an occluded part queues at 0% and stays 0% across
            // subsequent `rechance` passes.
            if let (true, Some(w)) = (sees, v.weapon.as_ref()) {
                spot.seen = Some(part_seen(phys, player.eye(), point));
                spot.chance = chance_of(&spot, w, player.eye(), combat.vats_cone);
                info!("vats mode: the part is {:.0}% in sight (tweak)", spot.seen.unwrap_or(1.0) * 100.0);
            } else if v.style == VatsStyle::Classic && !classic_sees(phys, player.eye(), point, choice.map_or(1, |c| c.group.len())) {
                spot.seen = Some(0.0);
                spot.chance = 0.0;
            }
            if let Some(w) = v.weapon.as_ref() {
                spot.chance = live_chance(script, sim, FormId(actor), w, spot.chance);
            }
            spot.special = special.is_some();
            // What it would do: the figure its part shows now, scaled for a partial burst
            // and times a special attack's multiplier.
            let burst_share = match (v.weapon.as_ref().map(|w| w.style), v.queue.marks().last()) {
                (Some(AttackStyle::Burst { shots, .. }), Some(m)) if shots > 0 => m.shots as f32 / shots as f32,
                _ => 1.0,
            };
            spot.damage = v.preview.parts.iter().find(|p| v.preview.target == Some(ClassicTarget::Actor(actor)) && p.covers(part) && p.spot.custom_weakpoint == spot.custom_weakpoint).map_or(0.0, |p| p.damage) * burst_share * special.map_or(1.0, |(s, _)| s.dam_mult);
            if let Some((s, cost)) = special {
                info!("vats mode: classic: mark {k} is a special attack: damage x{:.2}, {cost:.0} AP", s.dam_mult);
            }
            let perk_text = if names.is_empty() { String::new() } else { format!(", perks {}", names.join(", ")) };
            let cf = if spot.perks.concentrated_fire && earlier > 0 { format!(", concentrated fire +{earlier}") } else { String::new() };
            // What the preview showed for this part (§17.5): the same figure.
            let previewed = match v.preview.parts.iter().find(|p| earlier == 0 && v.preview.target == Some(ClassicTarget::Actor(actor)) && p.covers(part) && p.spot.custom_weakpoint == spot.custom_weakpoint) {
                Some(p) => format!("; previewed {}", chance_text(p.spot.chance)),
                None => String::new(),
            };
            info!(
                "vats mode: marked {} {actor:08X} ({}), mark {k}; {:.0} AP reserved, {} AP left; {:.0}% to hit (base {:.0}{perk_text}{cf}); {:.0} units, skill {:.0}, cone {}{previewed}",
                spot.name,
                spot.part,
                v.queue.reserved(),
                if ap_now.is_finite() { format!("{:.0}", ap_now - v.queue.reserved()) } else { "unlimited".into() },
                spot.chance,
                spot.base,
                crate::combat::distance(player.eye(), spot.point),
                v.weapon.as_ref().map_or(0.0, |w| w.skill),
                combat.vats_cone.map_or("none".to_string(), |c| format!("{c:.2} deg")),
            );
            // Which of the choice's parts it goes to, in the classic style by the lowest type (#9886).
            if let (Some(q), Some(c)) = (part, choice.filter(|c| c.group.len() > 1)) {
                let of: Vec<String> = c.group.iter().map(u8::to_string).collect();
                let kind = combat.vats_part(parts, actor, part).and_then(|b| b.part_type).unwrap_or_else(|| "no type".into());
                info!("vats mode: mark {k} goes to part {q} ({kind}) of {}", of.join("_"));
            }
            v.spots.push(spot);
            sounds.play(v, MARK_SOUND);
        }
        Err(r) => {
            v.stats.refused += 1;
            info!("vats mode: mark refused: {} ({} marks, {:.0} AP reserved)", r.message(), v.queue.len(), v.queue.reserved());
            hud.show(r.message().to_string());
            sounds.play(v, "UIVATSInsufficientAP");
        }
    }
}

/// Mark the placed object `object` at `point` (§20): the whole object, at
/// [`WHOLE_TO_HIT`]'s base chance; its point stays where it was marked.
#[allow(clippy::too_many_arguments)]
fn mark_object(
    v: &mut VatsMode,
    object: u32,
    point: [f32; 3],
    mines: Option<&crate::mines::Mines>,
    mut script: Option<&mut ScriptState>,
    sim: &mut SimState,
    phys: &mut PhysState,
    player: &Player,
    hud: &mut HudMessage,
    sounds: &mut Sounds,
    custom_weakpoint: Option<CustomWeakpointMark>,
) {
    let ap_now = ap_to_mark(script.as_deref_mut(), sim);
    let earlier = v.queue.marks().iter().filter(|m| m.target.0 == object).count() as u32;
    let mine = mines.is_some_and(|m| m.is_live(FormId(object)));
    match v.queue.push(FormId(object), None, ap_now) {
        Ok(k) => {
            let name = object_name(sim, script.as_deref(), object);
            let shot = v.weapon.as_ref().map(|w| fnv_game::vats::VatsShot {
                weapon: w.id,
                target: FormId(object),
                distance: crate::combat::distance(player.eye(), point) as f64,
                condition: None,
                success: false,
                height: (point[2] - player.feet[2]) as f64,
                action: fnv_game::vats::VATS_ACTION_ATTACK,
            });
            let perks = match (shot, script.as_deref_mut().and_then(|s| s.rt.as_mut())) {
                (Some(shot), Some(rt)) => with_world(rt, sim, |rt| rt.game.vats_hit_perks(shot)),
                _ => HitPerks::default(),
            };
            let mut spot = Spot { point, name, part: "object".into(), condition: None, base: WHOLE_TO_HIT, size: SIZE_TORSO, perks, earlier, chance: 0.0, landed: None, special: false, damage: 0.0, projectile: None, mine, lost: false, seen: None, watch_serial: 0, prerolled_hit: None, prerolled_crit: None, prerolled_dismember: None, prerolled_outcome: None, custom_weakpoint: None };
            if let Some(cw) = custom_weakpoint {
                spot.base = cw.base_to_hit;
                spot.custom_weakpoint = Some(cw.token);
            }
            if v.style == VatsStyle::Classic && !object_in_sight(phys, player.eye(), object, point) {
                spot.seen = Some(0.0);
                spot.chance = 0.0;
            } else if let Some(w) = v.weapon.as_ref() {
                spot.chance = chance_of(&spot, w, player.eye(), None);
            }
            if let Some(w) = v.weapon.as_ref() {
                spot.chance = live_chance(script, sim, FormId(object), w, spot.chance);
            }
            v.stats.marks += 1;
            info!("vats mode: marked object {} {object:08X}, mark {k}; {:.0} AP reserved; {:.0}% to hit; {:.0} units", spot.name, v.queue.reserved(), spot.chance, crate::combat::distance(player.eye(), point));
            v.spots.push(spot);
            sounds.play(v, MARK_SOUND);
        }
        Err(r) => {
            v.stats.refused += 1;
            info!("vats mode: mark refused: {} ({} marks, {:.0} AP reserved)", r.message(), v.queue.len(), v.queue.reserved());
            hud.show(r.message().to_string());
            sounds.play(v, "UIVATSInsufficientAP");
        }
    }
}

/// How near the crosshair's line a projectile must pass to be marked: this many units,
/// or [`PROJECTILE_CONE`] radians off it far away [design].
const PROJECTILE_PICK: f32 = 24.0;
const PROJECTILE_CONE: f32 = 0.03;

/// Which projectiles may be marked: the player's tweaks [design: docs/design/tweaks.md].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProjectileRules {
    /// Target Projectiles in V.A.T.S.
    pub on: bool,
    /// Its Mines option: thrown mines in the air, and live mines lying in the world.
    pub mines: bool,
    /// V.A.T.S. Targets Your Own Projectiles.
    pub own: bool,
    /// V.A.T.S. Ignores Non-Explosive Projectiles.
    pub explosive_only: bool,
}

impl ProjectileRules {
    pub fn of(t: &fnv_game::tweaks::Tweaks) -> ProjectileRules {
        ProjectileRules { on: t.vats_target_projectiles, mines: t.vats_target_projectiles && t.vats_target_mines, own: t.vats_target_own_projectiles, explosive_only: t.vats_ignore_non_explosive }
    }

    fn allows(&self, p: &crate::combat::VatsProjectile) -> bool {
        (self.own || !p.by_player) && (self.mines || !p.mine) && (p.explosive || !self.explosive_only)
    }
}

/// The projectile the crosshair's line (`from`, `dir`, as far as `until`) passes nearest,
/// within [`PROJECTILE_PICK`] units or [`PROJECTILE_CONE`] of it, that `rules` allow.
pub fn projectile_under(all: &[crate::combat::VatsProjectile], rules: &ProjectileRules, from: [f32; 3], dir: [f32; 3], until: f32) -> Option<crate::combat::VatsProjectile> {
    let mut best: Option<(f32, crate::combat::VatsProjectile)> = None;
    for p in all.iter().filter(|p| rules.allows(p)) {
        let d = [p.at[0] - from[0], p.at[1] - from[1], p.at[2] - from[2]];
        let t = d[0] * dir[0] + d[1] * dir[1] + d[2] * dir[2];
        if t <= 0.0 || t > until {
            continue;
        }
        let off = ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) - t * t).max(0.0).sqrt();
        if off > PROJECTILE_PICK.max(t * PROJECTILE_CONE) {
            continue;
        }
        let angle = off / t;
        if best.is_none_or(|(a, _)| angle < a) {
            best = Some((angle, *p));
        }
    }
    best.map(|(_, p)| p)
}

/// Mark the projectile `p` in flight (the player's tweak): the whole of it, its chance by
/// the distance and the player's skill only, as small as a held weapon [design:
/// docs/design/tweaks.md; the readme's rule, "only the distance + player skill"].
#[allow(clippy::too_many_arguments)]
fn mark_projectile(v: &mut VatsMode, p: crate::combat::VatsProjectile, is_grenade: bool, mut script: Option<&mut ScriptState>, sim: &mut SimState, phys: &mut PhysState, player: &Player, hud: &mut HudMessage, sounds: &mut Sounds) {
    let ap_now = ap_to_mark(script.as_deref_mut(), sim);
    let earlier = v.spots.iter().filter(|s| s.projectile == Some(p.id)).count() as u32;
    match v.queue.push(FormId(0), None, ap_now) {
        Ok(k) => {
            let name = projectile_name(is_grenade, p.mine, p.explosive).to_string();
            let mut spot = Spot { point: p.at, name, part: "projectile".into(), base: WHOLE_TO_HIT, size: SIZE_HELD_WEAPON, earlier, projectile: Some(p.id), ..Default::default() };
            if v.style == VatsStyle::Classic && !in_sight(phys, player.eye(), p.at) {
                spot.seen = Some(0.0);
                spot.chance = 0.0;
            } else if let Some(w) = v.weapon.as_ref() {
                spot.chance = chance_of(&spot, w, player.eye(), None);
            }
            if let Some(w) = v.weapon.as_ref() {
                spot.chance = live_chance(script, sim, FormId(0), w, spot.chance);
            }
            v.stats.marks += 1;
            info!("vats mode: marked projectile {} ({}), mark {k}; {:.0} AP reserved; {:.0}% to hit; {:.0} units", p.id, spot.name, v.queue.reserved(), spot.chance, crate::combat::distance(player.eye(), p.at));
            v.spots.push(spot);
            sounds.play(v, MARK_SOUND);
        }
        Err(r) => {
            v.stats.refused += 1;
            info!("vats mode: mark refused: {} ({} marks, {:.0} AP reserved)", r.message(), v.queue.len(), v.queue.reserved());
            hud.show(r.message().to_string());
            sounds.play(v, "UIVATSInsufficientAP");
        }
    }
}

/// How often a missed shot's point is drawn before it is taken as it is ([`shoot`]).
const MISS_DRAWS: usize = 8;

/// Fire round `round` of mark `i` (§9.1, §16.1, §16.3): the view snaps to it,
/// `crate::combat` fires at it this frame (a throw on its arc); the mark's first round
/// spends its AP.
#[allow(clippy::too_many_arguments)]
fn shoot(v: &mut VatsMode, i: usize, round: u32, mut script: Option<&mut ScriptState>, sim: &mut SimState, phys: &mut PhysState, player: &mut Player, control: &PlayerControl, sounds: &mut Sounds) {
    let Some((point, chance)) = v.spots.get(i).map(|s| (s.point, s.chance)) else { return };
    face(player, control, point);
    // Round 0 consumes any Classic VATS pre-rolled hit and crit roll without re-rolling;
    // Dead Eye and later burst rounds roll fresh (§17.4).
    let (rolled, hit) = if round == 0 {
        match v.spots.get_mut(i).and_then(|s| s.prerolled_hit.take()) {
            Some((r, h)) => {
                v.record_roll(h);
                (r, h)
            }
            None => v.roll(chance),
        }
    } else {
        v.roll(chance)
    };
    let crit_roll = if round == 0 { v.spots.get_mut(i).and_then(|s| s.prerolled_crit.take()) } else { None };
    let dismember_roll = if round == 0 { v.spots.get_mut(i).and_then(|s| s.prerolled_dismember.take()) } else { None };
    let thrown = v.weapon.as_ref().is_some_and(|w| w.style == AttackStyle::Thrown);
    let aim = if hit {
        point
    } else if thrown {
        let (u1, u2) = v.two();
        throw_miss_point(point, u1, u2)
    } else {
        // A miss misses: the wide point is drawn again while the line through it still
        // meets the marked actor, at most [`MISS_DRAWS`] times. Wide of a dog's torso
        // is still its legs [observed: smoke `vats-mode-miss`, a forced miss on the
        // torso that hit "Right Legs" for 14.9].
        let (eye, target) = (player.eye(), v.queue.marks().get(i).map(|m| m.target.0));
        let filter = shot_filter(phys);
        let mut aim = point;
        for _ in 0..MISS_DRAWS {
            let (u1, u2) = v.two();
            aim = miss_point(eye, point, u1, u2);
            let d = [aim[0] - eye[0], aim[1] - eye[1], aim[2] - eye[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
            let met = phys.ray(eye, [d[0] / len, d[1] / len, d[2] / len], REACH, filter.clone());
            if !met.is_some_and(|h| matches!(h.owner, Owner::Actor { form_id, .. } if Some(form_id) == target)) {
                break;
            }
        }
        aim
    };
    if let Some(s) = v.spots.get_mut(i) {
        s.landed = Some(hit);
    }
    // A projectile marked (the player's tweak) ends where it is when the shot lands
    // [design: docs/design/tweaks.md].
    if let (true, Some(id), Some(w)) = (hit, v.spots.get(i).and_then(|s| s.projectile), v.weapon.as_ref().map(|w| w.id)) {
        v.downed.push((id, w));
    }
    let outcome = format!("{chance:.0}% to hit: {} (rolled {rolled:.0})", if hit { "hit" } else { "missed" });
    v.shot = Some(aim);
    v.shot_crit_roll = crit_roll;
    v.shot_dismember_roll = dismember_roll;
    v.throw_held = thrown.then_some(v.now);
    v.shooting = Some(i);
    v.fired += 1;
    v.stats.shots += 1;
    // The sights rule looks at this mark until its burst is out, then at the next.
    let rounds = v.queue.marks().get(i).map_or(1, |m| m.shots);
    v.aim_mark = if round + 1 < rounds { i } else { (i + 1).min(v.spots.len().saturating_sub(1)) };
    if round > 0 {
        debug!("vats mode: round {} of mark {}: {outcome}", round + 1, i + 1);
        return;
    }
    let cost = start_mark(v, i, script.as_deref_mut(), sim);
    // The dead-eye style has rolled this mark's helper already ([`helper_first`]).
    if v.style == VatsStyle::Classic {
        call_helper(v, i, script, sim, phys, player, sounds);
    }
    let (Some(m), Some(s)) = (v.queue.marks().get(i), v.spots.get(i)) else { return };
    let n = v.queue.len();
    match v.weapon.as_ref().map(|w| w.style) {
        Some(AttackStyle::Burst { .. }) => info!("vats mode: burst {} of {n} at {} {} ({}), {} shots, {cost:.0} AP spent; round 1 {outcome}", i + 1, s.name, m.target, s.part, m.shots),
        Some(AttackStyle::Thrown) => info!("vats mode: throw {} of {n} at {} {} ({}), {cost:.0} AP spent; {outcome}", i + 1, s.name, m.target, s.part),
        _ => info!("vats mode: shot {} of {n} at {} {} ({}), {cost:.0} AP spent; {outcome}", i + 1, s.name, m.target, s.part),
    }
}

/// The view snaps to `point`.
fn face(player: &mut Player, control: &PlayerControl, point: [f32; 3]) {
    let eye = player.eye();
    (player.heading, player.pitch) = Crosshair::aim_at(control.crosshair.as_ref(), eye, point);
}

/// Mark `i`'s attack starts: its AP is spent (§7.2). The AP spent.
fn start_mark(v: &mut VatsMode, i: usize, script: Option<&mut ScriptState>, sim: &mut SimState) -> f32 {
    let Some(m) = v.queue.marks().get(i).copied() else { return 0.0 };
    v.started = v.started.max(i + 1);
    // Capture pre-shot target liveness before `crate::combat` runs on this frame, so
    // same-frame kills and early-mark kills still trigger `crate::kill_cam` (actors only).
    let is_actor = m.target.0 != 0 && v.spots.get(i).is_none_or(|s| s.projectile.is_none() && s.part != "object");
    if is_actor && !crate::combat::is_dead(script.as_deref(), m.target.0) {
        v.watch_serial += 1;
        if let Some(s) = v.spots.get_mut(i) {
            s.watch_serial = v.watch_serial;
        }
    }
    let Some(rt) = script.and_then(|sc| sc.rt.as_mut()) else { return 0.0 };
    let left = with_world(rt, sim, |rt| {
        fnv_game::functions::add_actor_value_damage(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, m.cost as f64);
        fnv_game::functions::actor_value(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS).unwrap_or(0.0)
    });
    // God mode: the game takes none (`ap_to_mark`); the cost is still counted as the
    // attack's in the lines and the summary.
    if crate::combat::god_mode() {
        info!("vats mode: god mode: attack {} takes none of the player's Action Points: {left:.0} left", i + 1);
    }
    v.spent += m.cost;
    v.stats.ap_spent += m.cost;
    m.cost
}

/// A melee sequence's frame (§16.2): the player is put beside the mark, swings at it, and
/// the swing is waited for.
#[allow(clippy::too_many_arguments)]
fn melee_step(v: &mut VatsMode, dt: f32, combat: &Combat, mut script: Option<&mut ScriptState>, sim: &mut SimState, phys: &mut PhysState, player: &mut Player, control: &PlayerControl, sounds: &mut Sounds) {
    let Some(Run::Melee(run)) = v.run.as_mut() else { return };
    let i = run.current.min(run.marks.saturating_sub(1));
    let eye = player.eye();
    let across = v.spots.get(i).map_or(f32::INFINITY, |s| ((s.point[0] - eye[0]).powi(2) + (s.point[1] - eye[1]).powi(2)).sqrt());
    let close = across <= v.weapon.as_ref().map_or(0.0, |w| w.melee_reach) + CLOSE_SLACK;
    let action = run.step(dt, close, combat.player_swinging());
    match action {
        Some(MeleeAction::Approach(i)) => {
            let Some(s) = v.spots.get(i) else { return };
            let p = s.point;
            // Once a mark: the player is put on the ground between where they stand and
            // the mark, `stand_off` from it across the ground (owner 2026-10-20: "a
            // teleport to target and attack").
            if v.closing != Some(i) {
                v.closing = Some(i);
                let reach = v.weapon.as_ref().map_or(0.0, |w| w.melee_reach);
                let feet = stand_beside(player.feet, p, stand_off(reach));
                phys.place_player(feet, TELEPORT_UP, TELEPORT_DOWN);
                player.feet = phys.prev_feet;
                info!("vats mode: teleported to {} {} ({}), {across:.0} units away, now {:.0}", s.name, v.queue.marks()[i].target, s.part, stand_off(reach));
            }
            face(player, control, p);
        }
        Some(MeleeAction::Swing(i)) => {
            let Some((p, chance)) = v.spots.get(i).map(|s| (s.point, s.chance)) else { return };
            face(player, control, p);
            let (rolled, hit) = match v.spots.get_mut(i).and_then(|s| s.prerolled_hit.take()) {
                Some((r, h)) => {
                    v.record_roll(h);
                    (r, h)
                }
                None => v.roll(chance),
            };
            v.blow_lands = hit;
            v.blow_crit_roll = v.spots.get_mut(i).and_then(|s| s.prerolled_crit.take());
            v.blow_dismember_roll = v.spots.get_mut(i).and_then(|s| s.prerolled_dismember.take());
            if let Some(s) = v.spots.get_mut(i) {
                s.landed = Some(hit);
            }
            v.swing_now = true;
            v.striking = Some(i);
            v.shooting = Some(i);
            v.fired += 1;
            v.stats.shots += 1;
            let cost = start_mark(v, i, script.as_deref_mut(), sim);
            call_helper(v, i, script, sim, phys, player, sounds);
            let (m, s) = (v.queue.marks()[i], &v.spots[i]);
            info!(
                "vats mode: swing {} of {} at {} {} ({}), {across:.0} units across, {cost:.0} AP spent; {chance:.0}% to hit: {} (rolled {rolled:.0})",
                i + 1,
                v.queue.len(),
                s.name,
                m.target,
                s.part,
                if hit { "hit" } else { "missed" }
            );
        }
        // The view stays on the mark being swung at.
        Some(MeleeAction::Wait(i)) => {
            if let Some(p) = v.spots.get(i).map(|s| s.point).filter(|_| v.striking == Some(i)) {
                face(player, control, p);
            }
        }
        Some(MeleeAction::Done) => end(v, "all shots fired", sounds),
        None => {}
    }
}

impl VatsMode {
    /// Started marks whose target was alive when their attack began (`crate::kill_cam`,
    /// §19): each mark's monotonic serial and shot as the scripts see it, in queue order.
    pub fn watched_shots(&self, player: &Player) -> Vec<(u64, fnv_game::vats::VatsShot)> {
        if self.phase != Phase::Firing {
            return Vec::new();
        }
        let Some(weapon) = self.weapon.as_ref().map(|w| w.id) else {
            return Vec::new();
        };
        let eye = player.eye();
        self.queue
            .marks()
            .iter()
            .zip(&self.spots)
            .filter(|(_, s)| s.watch_serial != 0)
            .map(|(m, s)| {
                let d = ((s.point[0] - eye[0]).powi(2) + (s.point[1] - eye[1]).powi(2) + (s.point[2] - eye[2]).powi(2)).sqrt();
                let shot = fnv_game::vats::VatsShot {
                    weapon,
                    target: m.target,
                    distance: d as f64,
                    condition: s.condition,
                    success: s.landed.unwrap_or(false),
                    height: (s.point[2] - player.feet[2]) as f64,
                    action: fnv_game::vats::VATS_ACTION_ATTACK,
                };
                (s.watch_serial, shot)
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn push_test_watched_mark(&mut self, weapon: FormId, target: FormId, point: [f32; 3], started: bool, alive: bool) {
        self.phase = Phase::Firing;
        if self.weapon.is_none() {
            self.weapon = Some(InHand {
                id: weapon,
                reach: REACH,
                style: AttackStyle::Single,
                melee_reach: 75.0,
                sight_fov: 0.0,
                skill: 50.0,
                hit: HitTuning::default(),
                special: None,
            });
        }
        if self.queue.rounds == 0 {
            self.queue = MarkQueue::new(20.0, 1, 100);
        }
        let idx = self.queue.push(target, None, f32::INFINITY).unwrap() - 1;
        let serial = if started && alive {
            self.started = self.started.max(idx + 1);
            self.watch_serial += 1;
            self.watch_serial
        } else if started {
            self.started = self.started.max(idx + 1);
            0
        } else {
            0
        };
        self.spots.push(Spot { point, landed: started.then_some(true), watch_serial: serial, ..Default::default() });
    }
}

/// The test aid `NVF_PLAY_TEST_VATS_HELPER`: `stranger` or `fortune` brings that helper
/// for every mark whose odds for them are above 0 (the player has the perk), `none` none
/// (vats-mode.md §13).
fn forced_helper() -> Option<Option<Helper>> {
    static FORCED: std::sync::OnceLock<Option<Option<Helper>>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| match std::env::var("NVF_PLAY_TEST_VATS_HELPER").ok()?.trim() {
        "stranger" => Some(Some(Helper::Stranger)),
        "fortune" => Some(Some(Helper::Fortune)),
        "none" => Some(None),
        other => {
            warn!("vats mode: NVF_PLAY_TEST_VATS_HELPER={other}: not stranger, fortune or none; helpers are rolled");
            None
        }
    })
}

/// Where a helper stands for a mark at `point` (§18.2): `away` from the player's feet across
/// the line to the mark, on its right, else its left, else behind the player; the first
/// spot from whose eye nothing but the mark's actor stands in the way. `None` when all are
/// blocked.
fn helper_spot(phys: &mut PhysState, feet: [f32; 3], point: [f32; 3], target: u32, away: f32) -> Option<[f32; 3]> {
    let (dx, dy) = (point[0] - feet[0], point[1] - feet[1]);
    let flat = (dx * dx + dy * dy).sqrt().max(1e-3);
    let (fx, fy) = (dx / flat, dy / flat);
    let spots = [[feet[0] + fy * away, feet[1] - fx * away, feet[2]], [feet[0] - fy * away, feet[1] + fx * away, feet[2]], [feet[0] - fx * away, feet[1] - fy * away, feet[2]]];
    spots.into_iter().find(|&at| helper_sees(phys, [at[0], at[1], at[2] + HELPER_EYE], point, target, None))
}

/// Whether nothing but `target`'s actor stands between a helper's `eye` and `point`; the
/// helper's own body (`me`, once they stand in the world) is looked through.
fn helper_sees(phys: &mut PhysState, eye: [f32; 3], point: [f32; 3], target: u32, me: Option<u32>) -> bool {
    let to = [point[0] - eye[0], point[1] - eye[1], point[2] - eye[2]];
    let len = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    if len < 1.0 {
        return false;
    }
    let dir = [to[0] / len, to[1] / len, to[2] / len];
    let mut filter = Filter { exclude_layers: layers::shot_ignores(), ..Default::default() };
    filter.exclude.extend(phys.npcs.values().map(|b| b.ch.key()));
    let mut from = 0.0;
    for _ in 0..4 {
        let at = [eye[0] + dir[0] * from, eye[1] + dir[1] * from, eye[2] + dir[2] * from];
        match phys.ray(at, dir, len + 30.0 - from, filter.clone()) {
            None => return true,
            Some(h) if matches!(h.owner, Owner::Actor { form_id, .. } if Some(form_id) == me) => from += h.distance + 1.0,
            Some(h) => {
                let seen = matches!(h.owner, Owner::Actor { form_id, .. } if form_id == target) || from + h.distance >= len - 30.0;
                if !seen && me.is_some() {
                    info!("vats mode: a helper's line to {target:08X} is blocked {:.0} units out by {:?}", from + h.distance, h.owner);
                }
                return seen;
            }
        }
    }
    false
}

/// A helper's odds in `odds`.
fn odds_of(odds: fnv_game::vats::HelperOdds, who: Helper) -> f64 {
    match who {
        Helper::Stranger => odds.stranger,
        Helper::Fortune => odds.fortune,
    }
}

/// The queue's marks a dead-eye helper may fire at, in the order tried (§18.2): the one
/// they came for (`own`), then the marks still to play (from `next`), then those played;
/// each once. `own` past the queue (a helper outliving the stay) tries none of it.
fn helper_marks(own: usize, next: usize, n: usize) -> Vec<usize> {
    if own >= n {
        return Vec::new();
    }
    let next = next.min(n);
    std::iter::once(own).chain((next..n).chain(0..next).filter(|&k| k != own)).collect()
}

/// A helper in the world holds the dead-eye style's next round: until their shot has left
/// and [`HELPER_LANDS`] more, unless they found nothing to fire at.
fn helper_holds(h: &ActiveHelper) -> bool {
    h.first && h.age < HELPER_STAY && (!h.fired || h.age < HELPER_DRAW + HELPER_LANDS)
}

/// The dead-eye style's helper roll (§18.2): the next mark's, made before its first round
/// leaves; a helper in the world holds the player's rounds until their shot has left, so it
/// lands on a living mark. Whether the volley waits this frame. The classic style rolls as
/// each attack starts ([`shoot`]); melee rolls at the swing in both ([`melee_step`]).
fn helper_first(v: &mut VatsMode, script: Option<&mut ScriptState>, sim: &mut SimState, phys: &mut PhysState, player: &Player, sounds: &mut Sounds) -> bool {
    if v.style == VatsStyle::Classic {
        return false;
    }
    if let Some(h) = &v.helper {
        return helper_holds(h);
    }
    let Some(k) = v.run.as_ref().and_then(|r| match r {
        Run::Volley(vo) => vo.next_mark(),
        Run::Melee(_) => None,
    }) else {
        return false;
    };
    if k < v.helper_rolled {
        return false;
    }
    v.helper_rolled = k + 1;
    call_helper(v, k, script, sim, phys, player, sounds);
    v.helper.is_some()
}

/// Mark `i`'s attack started: with Mysterious Stranger or Miss Fortune, one of them may come
/// for it (§18.1, §18.2). One helper at a time.
#[allow(clippy::too_many_arguments)]
fn call_helper(v: &mut VatsMode, i: usize, script: Option<&mut ScriptState>, sim: &mut SimState, phys: &mut PhysState, player: &Player, sounds: &mut Sounds) {
    if v.helper.is_some() {
        return;
    }
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else { return };
    let (Some(m), Some(point)) = (v.queue.marks().get(i).copied(), v.spots.get(i).map(|s| s.point)) else { return };
    let odds = with_world(rt, sim, |rt| rt.game.vats_helper_odds(m.target));
    if odds.stranger + odds.fortune <= 0.0 {
        return;
    }
    let u = v.two().0 as f64;
    let who = match forced_helper() {
        Some(Some(Helper::Stranger)) => (odds.stranger > 0.0).then_some(Helper::Stranger),
        Some(Some(Helper::Fortune)) => (odds.fortune > 0.0).then_some(Helper::Fortune),
        Some(None) => None,
        None => pick_helper(odds, u),
    };
    let Some(who) = who else {
        debug!("vats mode: no helper for mark {} ({:.0}% the Stranger, {:.0}% Miss Fortune, rolled {:.0})", i + 1, odds.stranger * 100.0, odds.fortune * 100.0, u * 100.0);
        return;
    };
    let Some(feet) = helper_spot(phys, player.feet, point, m.target.0, odds.distance as f32) else {
        info!("vats mode: {} would come for mark {}, but nowhere beside the player sees it", who.label(), i + 1);
        return;
    };
    let heading = (point[0] - feet[0]).atan2(point[1] - feet[1]);
    let (reference, weapon) = with_world(rt, sim, |rt| {
        let g = &mut rt.game;
        (g.summon_vats_helper(who, feet, heading), g.data.by_edid(who.weapon_edid()))
    });
    let (Some(reference), Some(weapon)) = (reference, weapon) else {
        info!("vats mode: {} cannot come: the load order has no {} or {}", who.label(), who.edid(), who.weapon_edid());
        return;
    };
    info!(
        "vats mode: {} comes for mark {} ({}), {:.0} units from the player ({:.0}% odds, rolled {:.0})",
        who.label(),
        i + 1,
        m.target,
        odds.distance,
        if who == Helper::Stranger { odds.stranger } else { odds.fortune } * 100.0,
        u * 100.0
    );
    v.stats.helpers += 1;
    // The Stranger's theme [observed: FalloutNV.esm SOUN MUSMysteriousStrangerA01, A02;
    // hypothesis: played as he comes, one of the two].
    if who == Helper::Stranger {
        sounds.play(v, if u < odds.stranger / 2.0 { "MUSMysteriousStrangerA01" } else { "MUSMysteriousStrangerA02" });
        if v.style == VatsStyle::Classic && !v.cam_off {
            let condition = v.spots.get(i).and_then(|s| s.condition);
            let stranger_shot = fnv_game::vats::VatsShot {
                weapon,
                target: m.target,
                distance: f64::from(crate::combat::distance(player.eye(), point)),
                condition,
                success: true,
                height: f64::from(point[2] - player.feet[2]),
                action: fnv_game::vats::VATS_ACTION_ATTACK,
            };
            v.cam_stranger = Some((i, stranger_shot));
        }
    }
    let first = v.style != VatsStyle::Classic;
    v.helper = Some(ActiveHelper { who, reference, weapon, feet, mark: i, target: m.target, part: m.part, point, age: 0.0, fired: false, first });
}

/// What a helper's shot aims at (§18.2): their own mark; called by the dead-eye style, the
/// first of [`helper_marks`] whose actor lives and qualifies for them (the Stranger's health
/// limit), another mark only when in their sight. `None`: no living mark for them.
fn helper_aim(v: &VatsMode, h: &ActiveHelper, script: Option<&mut ScriptState>, sim: &mut SimState, phys: &mut PhysState) -> Option<(FormId, [f32; 3])> {
    let own = (h.target, point_of(phys, h.target.0, h.part).unwrap_or(h.point));
    let Some(rt) = script.and_then(|s| s.rt.as_mut()).filter(|_| h.first) else { return Some(own) };
    let eye = [h.feet[0], h.feet[1], h.feet[2] + HELPER_EYE];
    let n = v.queue.len();
    let mut tries: Vec<(FormId, Option<u8>, [f32; 3])> = Vec::new();
    if h.mark >= n || v.queue.marks()[h.mark].target != h.target {
        tries.push((h.target, h.part, h.point));
    }
    for k in helper_marks(h.mark, v.started, n) {
        let (m, fallback) = (v.queue.marks()[k], v.spots.get(k).map_or(h.point, |s| s.point));
        tries.push((m.target, m.part, fallback));
    }
    tries.into_iter().find_map(|(target, part, fallback)| {
        if odds_of(with_world(rt, sim, |rt| rt.game.vats_helper_odds(target)), h.who) <= 0.0 {
            info!("vats mode: {} passes over {target}: dead, or not one they act on", h.who.label());
            return None;
        }
        let point = point_of(phys, target.0, part).unwrap_or(fallback);
        // Their own mark they were placed to see; its shot strikes it whoever has stepped
        // between (`ActorFire::sure`).
        (target == h.target || helper_sees(phys, eye, point, target.0, Some(h.reference.0))).then_some((target, point))
    })
}

/// The helper's frame (§18.2): their shot at the mark after [`HELPER_DRAW`], their leaving
/// after [`HELPER_STAY`]. Runs whether the mode is on or not.
fn tick_helper(v: &mut VatsMode, dt: f32, mut script: Option<&mut ScriptState>, sim: &mut SimState, phys: &mut PhysState, sounds: &mut Sounds) {
    let Some(mut h) = v.helper.clone() else { return };
    h.age += dt.max(0.0);
    if !h.fired && h.age >= HELPER_DRAW {
        h.fired = true;
        match helper_aim(v, &h, script.as_deref_mut(), sim, phys) {
            Some((target, point)) => {
                let origin = [h.feet[0], h.feet[1], h.feet[2] + HELPER_EYE];
                let to = [point[0] - origin[0], point[1] - origin[1], point[2] - origin[2]];
                let len = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt().max(1e-3);
                let aim = [to[0] / len, to[1] / len, to[2] / len];
                // A dead-eye helper's shot strikes the living mark it was aimed at, not
                // whoever stands in the line (the player, beside whom a dog bites).
                let sure = h.first.then_some(target);
                sounds.fire.write(ActorFire { shooter: h.reference, weapon: h.weapon, origin, aim, cone: 0.0, muzzle: None, harmless: false, sure });
                if target == h.target {
                    info!("vats mode: {} fires at {} from {len:.0} units", h.who.label(), target);
                } else {
                    info!("vats mode: {} fires at {} from {len:.0} units, not their mark {} (dead or out of sight)", h.who.label(), target, h.target);
                }
            }
            None => {
                info!("vats mode: {} has no living mark in sight to fire at", h.who.label());
                // Nothing to stay for.
                h.age = h.age.max(HELPER_STAY);
            }
        }
    }
    v.helper = Some(h.clone());
    if h.age >= HELPER_STAY {
        let (r, who) = (h.reference, h.who);
        v.helper = None;
        if let Some(rt) = script.and_then(|s| s.rt.as_mut()) {
            with_world(rt, sim, |rt| rt.game.dismiss_vats_helper(r));
        }
        info!("vats mode: {} leaves", who.label());
    }
}

/// After a sequence that killed (the player's kills rose since it began to be fired), the
/// Player Kill AP Reward perks give AP back (Grim Reaper's Sprint, §18.3).
fn kill_reward(v: &mut VatsMode, before: f64, script: Option<&mut ScriptState>, sim: &mut SimState) {
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else { return };
    let given = with_world(rt, sim, |rt| {
        let g = &mut rt.game;
        let kills = g.player_kill_count() - before;
        if kills < 1.0 {
            return None;
        }
        let reward = g.vats_kill_ap_reward();
        if reward <= 0.0 {
            return None;
        }
        let [_, _, damage] = fnv_game::functions::actor_value_parts(g, FormId::PLAYER_REF, ACTION_POINTS).ok()?;
        let back = reward.min(damage.max(0.0));
        fnv_game::functions::restore_actor_value_damage(g, FormId::PLAYER_REF, ACTION_POINTS, back);
        Some((kills, reward, back))
    });
    if let Some((kills, reward, back)) = given {
        v.stats.ap_rewarded += back as f32;
        info!("vats mode: {kills:.0} killed: the Player Kill AP Reward perks give {reward:.0} AP back ({back:.0} restored)");
    }
}

fn tell_itr_playback(
    v: &VatsMode,
    was_firing: bool,
    exit: Option<FiringExit>,
    script: Option<&mut ScriptState>,
    sim: &mut SimState,
    reach: Option<crate::script::WorldReach<'_>>,
) {
    let firing = v.phase == Phase::Firing;
    let edge = match exit {
        Some(_) => fnv_game::vats::itr_playback_event(true, false),
        None => fnv_game::vats::itr_playback_event(was_firing, firing).filter(|_| firing),
    };
    let Some((key, event)) = edge else { return };
    let Some(rt) = script.and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.handled(key)) else { return };
    let arg = if let Some(exit) = exit {
        let kills = exit.kill_baseline.map_or(0.0, |before| (rt.game.player_kill_count() - before).max(0.0).trunc());
        fnv_script::vm::XVal::Num(kills)
    } else {
        fnv_script::vm::XVal::Ref(v.queue.marks().first().map_or(0, |mark| mark.target.0))
    };
    crate::script::with_script_world(rt, sim, reach, |rt| rt.game.dispatch_event(event, vec![arg], None));
}

#[cfg(test)]
#[path = "vats_mode/itr_playback_tests.rs"]
mod itr_playback_tests;

/// GetVATSMode and GetVATSValue's view of the mode (§12).
fn tell_scripts(v: &VatsMode, script: Option<&mut ScriptState>, player: &Player, damage_mult: f32) {
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else { return };
    use fnv_game::vats::{VatsShot, MODE_OFF, MODE_PLAYBACK, MODE_TARGET_SELECT, VATS_ACTION_ATTACK};
    let mode = match v.phase {
        Phase::Marking => MODE_TARGET_SELECT,
        Phase::Firing => MODE_PLAYBACK,
        _ => MODE_OFF,
    };
    let shot = v.shooting.filter(|_| mode == MODE_PLAYBACK).and_then(|i| {
        let (m, s) = (v.queue.marks().get(i)?, v.spots.get(i)?);
        let eye = player.eye();
        let d = ((s.point[0] - eye[0]).powi(2) + (s.point[1] - eye[1]).powi(2) + (s.point[2] - eye[2]).powi(2)).sqrt();
        Some(VatsShot { weapon: v.weapon.as_ref()?.id, target: m.target, distance: d as f64, condition: s.condition, success: s.landed.unwrap_or(false), height: (s.point[2] - player.feet[2]) as f64, action: VATS_ACTION_ATTACK })
    });
    if rt.game.vats.mode != mode || rt.game.vats.shot != shot {
        rt.game.set_vats(mode, shot);
    }
    // The classic style's playback: the player takes a share of a hit (vats-classic.md §7).
    let share = (v.style == VatsStyle::Classic && v.phase == Phase::Firing).then_some(damage_mult);
    if rt.game.vats.player_damage_mult != share {
        match share {
            Some(m) => info!("vats mode: classic: while the attacks play the player takes {:.0}% of a hit (fVATSPlayerDamageMult)", m * 100.0),
            None => debug!("vats mode: classic: the player takes whole hits again"),
        }
        rt.game.vats.player_damage_mult = share;
    }
}

/// A mark's "x" on the screen: two crossed bars.
#[derive(Component)]
struct MarkCross(usize);

fn spawn_marks(mut commands: Commands) {
    for i in 0..MAX_PREVIEW {
        commands.spawn((Node { position_type: PositionType::Absolute, ..default() }, Visibility::Hidden, GlobalZIndex(5), PreviewLabel { i, shown: String::new(), width: 0.0 }));
    }
    // The classic style's bars: one a part's label, each a dark ground and its filled share.
    for i in 0..MAX_PREVIEW {
        for fill in [false, true] {
            let colour = if fill { LABEL_COLOUR } else { BAR_GROUND };
            commands.spawn((Node { position_type: PositionType::Absolute, ..default() }, BackgroundColor(colour), Visibility::Hidden, GlobalZIndex(if fill { 5 } else { 4 }), PreviewBar { i, fill }));
        }
    }
    commands.spawn((Node { position_type: PositionType::Absolute, ..default() }, Visibility::Hidden, GlobalZIndex(5), ClassicHeader { shown: String::new(), width: 0.0 }));
    for i in 0..MAX_DRAWN {
        commands.spawn((Node { position_type: PositionType::Absolute, ..default() }, Visibility::Hidden, GlobalZIndex(5), MarkLabel { i, shown: String::new() }));
    }
    for i in 0..MAX_DRAWN {
        commands
            .spawn((Node { position_type: PositionType::Absolute, ..default() }, Visibility::Hidden, GlobalZIndex(5), MarkCross(i)))
            .with_children(|p| {
                for deg in [45.0f32, -45.0] {
                    p.spawn((
                        Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(MARK_BAR), top: Val::Percent((100.0 - MARK_BAR) / 2.0), ..default() },
                        BackgroundColor(MARK_COLOUR),
                        UiTransform::from_rotation(Rot2::degrees(deg)),
                    ));
                }
            });
    }
}

/// Put each mark's "x" where its point is on the screen (§8).
fn draw_marks(
    vats: Res<VatsMode>,
    windows: Query<&Window>,
    cameras: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    mut crosses: Query<(&MarkCross, &mut Node, &mut Visibility)>,
) {
    let width = windows.iter().next().map_or(1280.0, |w| w.width());
    // At the HUD's scale (`crate::interface::ui_scale`, #1631), as the labels are.
    let size = (MARK_SIZE * width * crate::interface::ui_scale()).max(6.0);
    let camera = cameras.single().ok();
    let spots: Vec<[f32; 3]> = vats.drawn().into_iter().map(|(p, _)| p).collect();
    for (c, mut node, mut vis) in &mut crosses {
        let at = spots.get(c.0).zip(camera).and_then(|(p, (cam, t))| cam.world_to_viewport(t, space::to_bevy(*p)).ok());
        let want = if at.is_some() { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
        if let Some(at) = at {
            node.left = Val::Px(at.x - size / 2.0);
            node.top = Val::Px(at.y - size / 2.0);
            node.width = Val::Px(size);
            node.height = Val::Px(size);
        }
    }
}

/// A mark's chance to hit, "NN%", beside its "x" (§17.5); `shown` is the text its glyphs
/// now spell.
#[derive(Component)]
struct MarkLabel {
    i: usize,
    shown: String,
}

/// The labels' font: the HUD's (`crate::hud`), and where the line stands in it.
const LABEL_FONT: &str = "textures\\fonts\\baked-in_monofonto_large.fnt";
/// The label's baseline below its top, interface units (960 to the view's height).
const LABEL_BASE: f32 = 30.0;
/// Its height, interface units, for centring it on the "x".
const LABEL_HEIGHT: f32 = 36.0;
/// The marks' brightened amber [design: the owner's wishes, 2026-10-24; it was a creamy
/// white before].
const LABEL_COLOUR: Color = MARK_COLOUR;

/// The text of a chance: whole percent.
pub fn chance_text(chance: f32) -> String {
    format!("{:.0}%", chance.clamp(0.0, 100.0))
}

/// Put each mark's chance beside its "x" (§17.5): to its right, centred on it.
#[allow(clippy::too_many_arguments)]
fn draw_labels(
    mut commands: Commands,
    vats: Res<VatsMode>,
    windows: Query<&Window>,
    cameras: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    mut face_: Local<crate::interface::Kept<Face>>,
    mut labels: Query<(Entity, &mut MarkLabel, &mut Node, &mut Visibility)>,
) {
    // The HUD's lengths at the UI scale (`crate::interface::hud_units`, #1631): the
    // letters are set in them, and the places here follow.
    let _hud = crate::interface::hud_units();
    let scale = crate::interface::ui_scale();
    let (width, height) = windows.iter().next().map_or((1280.0, 720.0), |w| (w.width(), w.height()));
    let size = (MARK_SIZE * width * scale).max(6.0);
    let tall = LABEL_HEIGHT / 960.0 * height * scale;
    let camera = cameras.single().ok();
    let spots = vats.drawn();
    // New letters (`crate::vector_font::screen_face`): every label drawn again.
    let stale = face_.stale();
    for (e, mut label, mut node, mut vis) in &mut labels {
        let spot = spots.get(label.i);
        let at = spot.zip(camera).and_then(|((p, _), (cam, t))| cam.world_to_viewport(t, space::to_bevy(*p)).ok());
        let want = if at.is_some() { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
        let (Some(at), Some((_, chance))) = (at, spot) else { continue };
        node.left = Val::Px(at.x + size * 0.75);
        node.top = Val::Px(at.y - tall / 2.0);
        let text = chance_text(*chance);
        if label.shown != text || stale {
            let f = face_.get_or_make(|| crate::interface::screen_face(LABEL_FONT, plain_font(36.0, 15.0), data.as_deref(), &mut images, bc_supported(formats.as_deref())));
            commands.entity(e).despawn_related::<Children>().with_children(|p| {
                if let Some(line) = f.font.lines(&text, None).into_iter().next() {
                    set_line(p, f, &line, 0.0, LABEL_BASE, LABEL_COLOUR);
                }
            });
            label.shown = text;
        }
    }
}

/// A bar of the classic style's screen (vats-classic.md §4): under part label `i` the
/// part's condition; the ground or the filled share. (The target's health is the HUD's
/// enemy bar, `crate::hud`.)
#[derive(Component)]
struct PreviewBar {
    i: usize,
    fill: bool,
}

/// The bars' ground [design: dark, so the amber share reads on any picture].
const BAR_GROUND: Color = Color::srgba(0.0, 0.0, 0.0, 0.55);
/// A bar's height and the least width of a part's bar, interface units (960 to the view's
/// height) [design].
const BAR_HEIGHT: f32 = 5.0;
const BAR_MIN_WIDTH: f32 = 60.0;
/// The header: its top from the view's top, and its bar's width, interface units [design:
/// the original names the target and shows its health at the top of the view].
const HEADER_TOP: f32 = 150.0;

/// The classic style's header: the selected target's name; `shown` and `width` as a
/// [`PreviewLabel`]'s.
#[derive(Component)]
struct ClassicHeader {
    shown: String,
    width: f32,
}

/// A previewed part's chance (§17.5): `shown` is the text its glyphs now spell, `width`
/// that text's width in interface units.
#[derive(Component)]
struct PreviewLabel {
    i: usize,
    shown: String,
    width: f32,
}

/// The part under the crosshair's preview: the amber lifted this far towards white,
/// brighter than the marks' [design].
const PREVIEW_UNDER_LIFT: f32 = 0.75;
const PREVIEW_UNDER_COLOUR: Color = Color::srgb(
    crate::interface::AMBER[0] + (1.0 - crate::interface::AMBER[0]) * PREVIEW_UNDER_LIFT,
    crate::interface::AMBER[1] + (1.0 - crate::interface::AMBER[1]) * PREVIEW_UNDER_LIFT,
    crate::interface::AMBER[2] + (1.0 - crate::interface::AMBER[2]) * PREVIEW_UNDER_LIFT,
);

impl VatsMode {
    /// The preview labels to draw (§17.5), while marking only: each shown part's point,
    /// its text and whether the crosshair is on it.
    fn previewed(&self) -> impl Iterator<Item = (&PreviewPart, [f32; 3])> {
        let on = self.phase == Phase::Marking || self.rt.is_some();
        self.preview.parts.iter().filter(move |p| on && p.shown).map(|p| (p, p.spot.point))
    }
}

/// A previewed part's label (§17.5): its name as the body part data spells it and its
/// chance, "Head 41%"; the whole actor's chance alone; the part under the crosshair in
/// brackets, "[Head 41%]" [design: NVForever's own wording; the name was in small letters
/// until the fork owner's playtest of 2026-11-10, "left legs" for "Left Legs"].
pub fn preview_text(out: &mut String, part: &str, chance: f32, under: bool) {
    use std::fmt::Write;
    out.clear();
    if under {
        out.push('[');
    }
    match part {
        "whole" => {}
        "its weapon" => out.push_str("Weapon "),
        _ => {
            out.push_str(part);
            out.push(' ');
        }
    }
    let _ = write!(out, "{:.0}%", chance.clamp(0.0, 100.0));
    if under {
        out.push(']');
    }
}

/// Put each previewed part's chance on its point (§17.5): centred on it, a label that
/// would overlap one placed before it moved down a line, so a far actor's labels stay
/// apart.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_previews(
    mut commands: Commands,
    vats: Res<VatsMode>,
    windows: Query<&Window>,
    cameras: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    mut face_: Local<crate::interface::Kept<Face>>,
    mut text: Local<String>,
    mut placed: Local<Vec<[f32; 4]>>,
    mut labels: Query<(Entity, &mut PreviewLabel, &mut Node, &mut Visibility)>,
    mut bars: Query<(&PreviewBar, &mut Node, &mut Visibility), (Without<PreviewLabel>, Without<ClassicHeader>)>,
    mut header: Query<(Entity, &mut ClassicHeader, &mut Node, &mut Visibility), (Without<PreviewLabel>, Without<PreviewBar>)>,
    tiles: Option<Res<crate::tiles::vats_menu::VatsTiles>>,
) {
    // The parts' labels and bars are the game's menu file's while it draws them
    // (`crate::tiles::vats_menu`, vats-classic.md §11); the header stays this drawing's.
    let from_file = tiles.is_some_and(|t| t.drawn);
    // New letters (`crate::vector_font::screen_face`): every label drawn again.
    let stale = face_.stale();
    // Each bar's place and share this frame: left, top, width, share.
    let mut bar_at: [Option<[f32; 4]>; MAX_PREVIEW] = [None; MAX_PREVIEW];
    // The HUD's lengths at the UI scale (`crate::interface::hud_units`, #1631): the
    // letters are set in them, and an interface unit here is as many pixels.
    let _hud = crate::interface::hud_units();
    let (width, height) = windows.iter().next().map_or((1280.0, 720.0), |w| (w.width(), w.height()));
    let px = height / 960.0 * crate::interface::ui_scale();
    let tall = LABEL_HEIGHT * px;
    let camera = cameras.single().ok();
    placed.clear();
    let mut shown = vats.previewed().filter(|_| !from_file);
    // The labels in their order (the query's is not theirs).
    let mut order: [Option<Entity>; MAX_PREVIEW] = [None; MAX_PREVIEW];
    for (e, label, _, _) in &labels {
        if let Some(slot) = order.get_mut(label.i) {
            *slot = Some(e);
        }
    }
    for e in order.into_iter().flatten() {
        let Ok((e, mut label, mut node, mut vis)) = labels.get_mut(e) else { continue };
        let next = shown.next();
        let at = next.zip(camera).and_then(|((_, p), (cam, t))| cam.world_to_viewport(t, space::to_bevy(p)).ok());
        let want = if at.is_some() { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
        let (Some(at), Some((p, _))) = (at, next) else { continue };
        preview_text(&mut text, &p.spot.part, p.spot.chance, p.under);
        if p.queued > 0 {
            use std::fmt::Write;
            let _ = write!(text, " x{}", p.queued);
        }
        if label.shown != *text || stale {
            let f = face_.get_or_make(|| crate::interface::screen_face(LABEL_FONT, plain_font(36.0, 15.0), data.as_deref(), &mut images, bc_supported(formats.as_deref())));
            let colour = if p.under { PREVIEW_UNDER_COLOUR } else { LABEL_COLOUR };
            let line = f.font.lines(&text, None).into_iter().next();
            label.width = line.as_ref().map_or(0.0, |l| l.width);
            commands.entity(e).despawn_related::<Children>().with_children(|c| {
                if let Some(line) = &line {
                    set_line(c, f, line, 0.0, LABEL_BASE, colour);
                }
            });
            label.shown.clone_from(&text);
        }
        let w = label.width * px;
        let (x, mut y) = (at.x - w / 2.0, at.y - tall / 2.0);
        while placed.iter().any(|r| x < r[0] + r[2] && r[0] < x + w && y < r[1] + r[3] && r[1] < y + tall) {
            y += tall;
        }
        placed.push([x, y, w, tall]);
        node.left = Val::Px(x);
        node.top = Val::Px(y);
        if let Some(share) = p.condition {
            let bw = w.max(BAR_MIN_WIDTH * px);
            bar_at[label.i] = Some([at.x - bw / 2.0, y + tall * 0.92, bw, share]);
        }
    }
    drop(shown);
    // [design, #2659] The target name and health belong to the HUD's bottom enemy bar
    // (`crate::hud`, `crate::hud_target`). The fallback header keeps the existing
    // special-attack hint near the top when the file's buttons are unavailable.
    let head = vats.classic_view().and_then(|v| v.special).filter(|_| !from_file).map(|special| format!("[{}] {special}", crate::bindings::label(Control::ReadyItem)));
    for (e, mut h, mut node, mut vis) in &mut header {
        let want = if head.is_some() { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
        let Some(ref name) = head else { continue };
        if h.shown != *name || stale {
            let f = face_.get_or_make(|| crate::interface::screen_face(LABEL_FONT, plain_font(36.0, 15.0), data.as_deref(), &mut images, bc_supported(formats.as_deref())));
            let line = f.font.lines(name, None).into_iter().next();
            h.width = line.as_ref().map_or(0.0, |l| l.width);
            commands.entity(e).despawn_related::<Children>().with_children(|c| {
                if let Some(line) = &line {
                    set_line(c, f, line, 0.0, LABEL_BASE, LABEL_COLOUR);
                }
            });
            h.shown.clone_from(name);
        }
        let top = HEADER_TOP * px;
        node.left = Val::Px(width / 2.0 - h.width * px / 2.0);
        node.top = Val::Px(top);
    }
    for (bar, mut node, mut vis) in &mut bars {
        let at = bar_at.get(bar.i).copied().flatten();
        let want = if at.is_some() { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
        let Some([x, y, w, share]) = at else { continue };
        let tall = (BAR_HEIGHT * px).max(2.0);
        node.left = Val::Px(x);
        node.top = Val::Px(y);
        node.width = Val::Px(if bar.fill { w * share.clamp(0.0, 1.0) } else { w });
        node.height = Val::Px(tall);
    }
}

fn report(mut exit: MessageReader<AppExit>, vats: Res<VatsMode>) {
    if exit.read().next().is_none() {
        return;
    }
    let s = vats.stats;
    if s.entered == 0 && s.refused == 0 {
        return;
    }
    info!(
        "vats mode summary: entered {} times, {} marks, {} shots, {:.0} AP spent, {} refused, {} hit, {} missed, {} helpers, {:.0} AP rewarded",
        s.entered, s.marks, s.shots, s.ap_spent, s.refused, s.hits, s.misses, s.helpers, s.ap_rewarded
    );
}

/// VATS mode's input pass (`read_keys`), for systems that hold player input before it
/// sets playback state (`crate::kill_cam::hold_input`).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct VatsReadKeys;

/// VATS mode's frame (`update`), for systems that read what it decided (`crate::kill_cam`).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct VatsUpdate;

/// The controller buttons the classic style's target screen reads as its own in
/// [`read_keys`], whatever the game's controls are bound to [documented: vats_menu.xml,
/// `_xbox_button`: A accepts, B returns, Y is the special attack; the right trigger
/// selects].
pub const SCREEN_BUTTONS: [GamepadButton; 4] = [GamepadButton::South, GamepadButton::East, GamepadButton::North, GamepadButton::RightTrigger2];

/// The screen's buttons ([`SCREEN_BUTTONS`]) held from the game's controls
/// ([`ControlInput`]): those down while the controller's classic target screen is up,
/// and after it goes until they are let go. A press the screen takes (B its Return)
/// is then no Sneak, Jump or other control bound to the same button as well, nor is
/// its release [design, #9251: B left the screen and stood the player up, Sneak being
/// bound to B; #2311 the same for Menu Mode]. V.A.T.S. itself is not held: it is the
/// mode's own control.
#[derive(Resource, Default, Debug)]
pub struct ScreenButtons {
    held: Vec<GamepadButton>,
}

impl ScreenButtons {
    /// Whether the game's control `c` is held back now: a controller works the controls
    /// and `c`'s button is one the screen holds.
    pub fn holds(&self, b: &crate::bindings::Bindings, c: Control) -> bool {
        !self.held.is_empty()
            && c != Control::Vats
            && b.device == crate::bindings::InputDevice::Controller
            && matches!(b.pad(c), Some(crate::pad::PadInput::Button(p)) if self.held.contains(&p))
    }
}

/// Works out [`ScreenButtons`] at the start of the frame, before any control is read:
/// the screen is up as the frame before left it (its presses are read in [`read_keys`],
/// after the game's controls). A button is held through the frame it is let go, so its
/// release reaches no control either.
pub(crate) fn settle_screen_buttons(
    vats: Option<Res<VatsMode>>,
    bindings: Option<Res<crate::bindings::Bindings>>,
    pads: crate::pad::ActionPads,
    mut hold: ResMut<ScreenButtons>,
) {
    let controller = bindings.is_some_and(|b| b.device == crate::bindings::InputDevice::Controller);
    let screen = controller && vats.is_some_and(|v| v.phase == Phase::Marking && v.style == VatsStyle::Classic);
    let before = std::mem::take(&mut hold.held);
    hold.held = SCREEN_BUTTONS
        .into_iter()
        .filter(|&b| (screen || before.contains(&b)) && pads.iter().any(|g| g.pressed(b) || g.just_released(b)))
        .collect();
    if hold.held != before && !hold.held.is_empty() {
        debug!("vats mode: the screen's buttons {:?} are held from the game's controls", hold.held);
    }
}

pub struct VatsModePlugin;

impl Plugin for VatsModePlugin {
    fn build(&self, app: &mut App) {
        crate::player::MoveStep::Vats.configure(app);
        classic::register(app);
        touch::install(app);
        app.init_resource::<VatsMode>()
            .init_resource::<ScreenButtons>()
            .add_systems(PreUpdate, settle_screen_buttons.after(bevy::input::InputSystems).after(crate::pad::device::automatic).after(crate::bindings::settle_ask_hold))
            .add_systems(Startup, spawn_marks)
            .add_systems(Update, read_keys.in_set(VatsReadKeys).in_set(crate::player::MoveStep::Vats).after(crate::control::enforce_locks).after(crate::player::encumbered_walks))
            .add_systems(Update, update.in_set(PlaySet::Activation).in_set(VatsUpdate).after(crate::activate::activate).before(crate::combat::CombatSteps).before(crate::combat::fire))
            .add_systems(Update, (realtime::frame, realtime::hold_b).chain().in_set(PlaySet::Activation).after(VatsUpdate).before(crate::combat::CombatSteps).before(crate::combat::fire))
            .add_systems(Update, (draw_marks, draw_labels, draw_previews.after(crate::tiles::vats_menu::write_system)).after(PlaySet::Activation))
            .add_systems(Last, report);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_projectile_near_the_crosshair_line_is_marked_by_the_tweaks() {
        use crate::combat::VatsProjectile;
        let p = |id, at, by_player, explosive, mine| VatsProjectile { id, at, by_player, explosive, mine };
        let all = [p(1, [500.0, 10.0, 0.0], false, true, false), p(2, [400.0, 60.0, 0.0], false, true, false), p(3, [300.0, 2.0, 0.0], true, true, false), p(4, [200.0, 1.0, 0.0], false, false, false), p(5, [100.0, 0.0, 0.0], false, true, true)];
        let on = ProjectileRules { on: true, ..Default::default() };
        let pick = |r: &ProjectileRules, until| projectile_under(&all, r, [0.0; 3], [1.0, 0.0, 0.0], until).map(|p| p.id);
        // Nearest the line by angle; not the player's own, not a mine.
        assert_eq!(pick(&on, 1000.0), Some(4));
        assert_eq!(pick(&ProjectileRules { explosive_only: true, ..on }, 1000.0), Some(1));
        assert_eq!(pick(&ProjectileRules { own: true, explosive_only: true, ..on }, 1000.0), Some(3));
        assert_eq!(pick(&ProjectileRules { mines: true, ..on }, 1000.0), Some(5));
        // Not beyond what the ray met; 60 off at 400 is too far off.
        assert_eq!(pick(&ProjectileRules { explosive_only: true, ..on }, 450.0), None);
    }

    use super::*;

    #[test]
    fn the_head_is_the_part_with_perception_condition() {
        let part = |c: Option<u16>| PreviewPart { spot: Spot { condition: c, ..Default::default() }, ..Default::default() };
        let parts = [part(Some(26)), part(None), part(Some(fnv_game::combat::HEAD)), part(Some(27))];
        assert_eq!(head_part(&parts), Some(2));
        assert_eq!(head_part(&parts[..2]), None);
    }

    #[test]
    fn switching_with_the_right_stick_does_not_delay_a_vats_target_step() {
        use bevy::input::gamepad::{Gamepad, GamepadAxis};
        use crate::{bindings::{Bindings, InputDevice}, pad::device::tests::playing_app};
        for x in [-0.8, 0.8] {
            let (mut app, pad) = playing_app(InputDevice::KeyboardMouse);
            app.insert_resource(VatsMode { phase: Phase::Marking, style: VatsStyle::Classic, ..default() })
                .init_resource::<ControlLocks>().init_resource::<MoveIntent>()
                .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .add_message::<PlaySound>().add_message::<LoopSound>().add_message::<ActorFire>()
                .add_systems(Update, read_keys.after(crate::control::read_controls));
            app.update();
            app.world_mut().get_mut::<Gamepad>(pad).unwrap().analog_mut().set(GamepadAxis::RightStickX, x);
            app.update();
            assert_eq!(app.world().resource::<Bindings>().device, InputDevice::Controller);
            assert_eq!(app.world().resource::<VatsMode>().keys.target_step, 0, "the switching edge is filtered");
            for _ in 0..2 {
                app.update();
                assert_eq!(app.world().resource::<VatsMode>().keys.target_step, 0, "the continued physical hold is not a new push");
            }
            app.world_mut().get_mut::<Gamepad>(pad).unwrap().analog_mut().set(GamepadAxis::RightStickX, 0.0);
            app.update();
            assert_eq!(app.world().resource::<VatsMode>().keys.target_step, 0);
            app.world_mut().get_mut::<Gamepad>(pad).unwrap().analog_mut().set(GamepadAxis::RightStickX, x);
            app.update();
            assert_eq!(app.world().resource::<VatsMode>().keys.target_step, if x > 0.0 { 1 } else { -1 });
            app.update();
            assert_eq!(app.world().resource::<VatsMode>().keys.target_step, 0);
        }
    }

    #[test]
    fn block_release_and_pad_press_in_one_frame_cannot_unmark_across_a_switch() {
        use crate::{bindings::{Bindings, InputDevice}, pad::device::tests::{button, control_button, playing_app}};
        let (mut app, pad) = playing_app(InputDevice::KeyboardMouse);
        app.insert_resource(VatsMode { phase: Phase::Marking, style: VatsStyle::DeadEye, ..default() })
            .init_resource::<ControlLocks>().init_resource::<MoveIntent>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_message::<PlaySound>().add_message::<LoopSound>().add_message::<ActorFire>()
            .add_systems(Update, read_keys.after(crate::control::read_controls));
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Block, true);
        app.update();
        assert!(app.world().resource::<VatsMode>().block_at.is_some());
        button(&mut app, pad, true);
        app.update();
        assert_eq!(app.world().resource::<Bindings>().device, InputDevice::KeyboardMouse);
        assert!(!app.world().resource::<VatsMode>().keys.unmark);
        button(&mut app, pad, false);
        app.update();
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Block, false);
        button(&mut app, pad, true);
        app.update();
        assert_eq!(app.world().resource::<Bindings>().device, InputDevice::KeyboardMouse);
        assert!(app.world().resource::<VatsMode>().keys.unmark, "the original device's release remains available");
        assert!(app.world().resource::<VatsMode>().block_at.is_none());
        button(&mut app, pad, false);
        app.update();
        button(&mut app, pad, true);
        app.update();
        assert_eq!(app.world().resource::<Bindings>().device, InputDevice::Controller);
        assert!(!app.world().resource::<VatsMode>().keys.unmark);
    }

    /// `read_keys` after the Menu Mode key's hold (`crate::flashlight::menu_key`), as the
    /// game runs them, with the mode at `vats` (50 ms frames).
    fn menu_key_app(device: crate::bindings::InputDevice, vats: VatsMode) -> (App, Entity) {
        use crate::flashlight::{menu_key, Flashlight, MenuKeyHold};
        let (mut app, pad) = crate::pad::device::tests::playing_app(device);
        app.insert_resource(vats)
            .init_resource::<ControlLocks>().init_resource::<MoveIntent>()
            .init_resource::<Flashlight>().init_resource::<MenuKeyHold>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_message::<PlaySound>().add_message::<LoopSound>().add_message::<ActorFire>().add_message::<crate::menu::OpenInventory>()
            .add_systems(Update, (menu_key, read_keys).chain().after(crate::control::read_controls));
        app.update();
        (app, pad)
    }

    /// Menu Mode down for `frames` frames, then let go: the Pip-Boy opens asked for
    /// meanwhile, and whether the first frame asked the mode to unmark.
    fn menu_mode_press(app: &mut App, pad: Entity, device: crate::bindings::InputDevice, frames: usize) -> (usize, bool) {
        use crate::pad::device::tests::control_button;
        let opened = |app: &App| app.world().resource::<Messages<crate::menu::OpenInventory>>().iter_current_update_messages().count();
        let mut opens = 0;
        let mut unmark = false;
        control_button(app, pad, device, Control::MenuMode, true);
        for i in 0..frames {
            app.update();
            opens += opened(app);
            unmark |= i == 0 && app.world().resource::<VatsMode>().keys.unmark;
        }
        control_button(app, pad, device, Control::MenuMode, false);
        app.update();
        (opens + opened(app), unmark)
    }

    #[test]
    fn menu_mode_leaving_the_mode_opens_no_pip_boy_and_switches_no_light() {
        use crate::{bindings::InputDevice, flashlight::{Flashlight, HOLD_SECONDS}};
        // B on a controller, Tab on the keyboard (#2311): a tap, then a hold past the
        // light's time. Dead Eye leaves on either; the classic style on the keyboard (B on
        // the controller's classic screen is the screen's Return, the next test).
        let held = (HOLD_SECONDS / 0.05) as usize * 2;
        for (style, device) in [(VatsStyle::DeadEye, InputDevice::Controller), (VatsStyle::DeadEye, InputDevice::KeyboardMouse), (VatsStyle::Classic, InputDevice::KeyboardMouse)] {
            for frames in [1, held] {
                let (mut app, pad) = menu_key_app(device, VatsMode { phase: Phase::Marking, style, ..default() });
                let (opens, _) = menu_mode_press(&mut app, pad, device, frames);
                let case = format!("{style:?}, {device:?}, {frames} frames");
                assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Off, "{case}: the press leaves");
                assert_eq!(opens, 0, "{case}: no Pip-Boy on the release");
                assert_eq!(app.world().resource::<Flashlight>().toggles, 0, "{case}: no light");
                // Out of the mode the key is the Pip-Boy's again: a tap opens it, a hold
                // switches the light.
                assert_eq!(menu_mode_press(&mut app, pad, device, 1).0, 1, "{case}: a second press opens it");
                assert_eq!(menu_mode_press(&mut app, pad, device, held).0, 0, "{case}");
                assert_eq!(app.world().resource::<Flashlight>().toggles, 1, "{case}: a hold out of the mode switches the light");
            }
        }
    }

    #[test]
    fn b_returning_on_the_controllers_classic_screen_opens_no_pip_boy() {
        use crate::{bindings::InputDevice, flashlight::{Flashlight, HOLD_SECONDS}};
        // B is both Menu Mode and the classic screen's Return: the press is the screen's
        // (it unmarks, or with nothing marked leaves, in `update`), not the Pip-Boy's.
        let device = InputDevice::Controller;
        for frames in [1, (HOLD_SECONDS / 0.05) as usize * 2] {
            let (mut app, pad) = menu_key_app(device, VatsMode { phase: Phase::Marking, style: VatsStyle::Classic, ..default() });
            let (opens, unmark) = menu_mode_press(&mut app, pad, device, frames);
            assert!(unmark, "{frames} frames: B is the screen's Return");
            assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Marking, "{frames} frames: no game control leaves the screen");
            assert_eq!(opens, 0, "{frames} frames: no Pip-Boy on the release");
            assert_eq!(app.world().resource::<Flashlight>().toggles, 0, "{frames} frames: no light");
        }
    }

    #[test]
    fn b_returning_on_the_controllers_classic_screen_is_no_sneak() {
        use crate::bindings::{Bindings, InputDevice};
        use crate::pad::{device::tests::control_button, PadInput};
        // #9251: Sneak bound to B, the classic screen's Return. The press leaves the
        // screen (unmarks; with nothing marked the mode ends, in `update`) and does not
        // stand the sneaking player up, nor does its release after the mode is gone.
        let device = InputDevice::Controller;
        for sneaking in [true, false] {
            let (mut app, pad) = menu_key_app(device, VatsMode { phase: Phase::Marking, style: VatsStyle::Classic, ..default() });
            app.init_resource::<ScreenButtons>().add_systems(PreUpdate, settle_screen_buttons.after(bevy::input::InputSystems));
            app.world_mut().resource_mut::<Bindings>().rebind_pad(Control::CrouchSneak, PadInput::Button(GamepadButton::East));
            app.world_mut().resource_mut::<PlayerControl>().sneak = sneaking;
            app.update();
            let sneak = |app: &App| app.world().resource::<PlayerControl>().sneak;
            control_button(&mut app, pad, device, Control::CrouchSneak, true);
            app.update();
            assert!(app.world().resource::<VatsMode>().keys.unmark, "sneaking {sneaking}: B is the screen's Return");
            assert_eq!(sneak(&app), sneaking, "sneaking {sneaking}: B on the screen is no Sneak");
            // The mode ends while B is still down; the release reaches no control either.
            app.world_mut().resource_mut::<VatsMode>().phase = Phase::Off;
            app.update();
            control_button(&mut app, pad, device, Control::CrouchSneak, false);
            app.update();
            app.update();
            assert_eq!(sneak(&app), sneaking, "sneaking {sneaking}: B let go after the mode");
            assert!(app.world().resource::<ScreenButtons>().held.is_empty(), "sneaking {sneaking}: B let go is held no more");
            // Out of the mode B is Sneak again.
            control_button(&mut app, pad, device, Control::CrouchSneak, true);
            app.update();
            assert_eq!(sneak(&app), !sneaking, "sneaking {sneaking}: B out of the mode toggles sneaking");
            control_button(&mut app, pad, device, Control::CrouchSneak, false);
            app.update();
        }
        // The hold is the controller's alone: the same press on the keyboard's classic
        // screen is no screen button (its Return is Aim / Block or the screen's button).
        let b = {
            let mut b = Bindings::game_defaults();
            b.device = InputDevice::Controller;
            b.rebind_pad(Control::CrouchSneak, PadInput::Button(GamepadButton::East));
            b
        };
        let hold = ScreenButtons { held: vec![GamepadButton::East] };
        assert!(hold.holds(&b, Control::CrouchSneak));
        assert!(!hold.holds(&b, Control::Forward), "a control on another input");
        let mut v = b.clone();
        v.rebind_pad(Control::Vats, PadInput::Button(GamepadButton::East));
        assert!(!hold.holds(&v, Control::Vats), "V.A.T.S. is the mode's own control");
        let mut k = b.clone();
        k.device = InputDevice::KeyboardMouse;
        assert!(!hold.holds(&k, Control::CrouchSneak), "the keyboard's presses");
    }

    #[test]
    fn the_view_is_not_turned_back_after_a_load_or_a_door() {
        let at = [100.0, 200.0, 30.0];
        assert!(restore_stands(false, at, at));
        assert!(restore_stands(false, [140.0, 200.0, 30.0], at), "a step aside is still there");
        assert!(!restore_stands(true, at, at), "behind a loading screen");
        assert!(!restore_stands(false, [100.0, 200.0 + 2.0 * RESTORE_REACH, 30.0], at), "elsewhere");
    }

    #[test]
    fn the_wait_for_explosives_counts_from_the_last_one_sent() {
        use crate::combat::VatsBlast;
        let flying = |toward| VatsBlast { toward, off: 0, went_off: 0 };
        let mut v = VatsMode { style: VatsStyle::DeadEye, ..Default::default() };
        // The first of a long queue flies.
        assert!(v.blast_holds(flying(1)));
        // Eleven seconds on another leaves: the patience starts over.
        v.now = 11.0;
        assert!(v.blast_holds(flying(2)));
        v.now = 20.0;
        assert!(v.blast_holds(flying(2)), "9 s after the last one left");
        // None on its way: the next one's patience is its own.
        v.now = 21.0;
        assert!(!v.blast_holds(flying(0)));
        v.now = 40.0;
        assert!(v.blast_holds(flying(1)));
        // One that never goes off is not waited for beyond the patience.
        v.now = 40.0 + BLAST_PATIENCE + 1.0;
        assert!(!v.blast_holds(flying(1)));
    }

    #[test]
    fn any_action_but_marking_aiming_and_accepting_leaves() {
        let only = |k: Control| move |c: Control| c == k;
        // Activate accepts with a mark made, and leaves (to activate) with none or while firing.
        assert_eq!(leaving_press(Phase::Marking, 2, only(Control::Activate)), None);
        assert_eq!(leaving_press(Phase::Marking, 0, only(Control::Activate)), Some(Control::Activate));
        assert_eq!(leaving_press(Phase::Firing, 2, only(Control::Activate)), Some(Control::Activate));
        assert_eq!(leaving_press(Phase::Drawing, 0, only(Control::Activate)), Some(Control::Activate));
        for c in [Control::Rest, Control::Jump, Control::CrouchSneak, Control::Hotkey3, Control::QuickLoad, Control::Grab] {
            assert_eq!(leaving_press(Phase::Marking, 1, only(c)), Some(c), "{c:?}");
        }
        // The mode's own controls, moving and the camera stay.
        for c in [Control::Use, Control::Block, Control::Vats, Control::Forward, Control::Run, Control::TogglePov] {
            assert_eq!(leaving_press(Phase::Marking, 1, only(c)), None, "{c:?}");
        }
        assert_eq!(leaving_press(Phase::Off, 0, only(Control::Rest)), None);
    }

    #[test]
    fn code_mod_hit_chance_uses_the_live_vats_chance() {
        let mut script = ScriptState::over_no_plugins();
        let mut sim = crate::codemods::m3b_tests::sim();
        let weapon = InHand {
            id: FormId(14), reach: REACH, style: AttackStyle::Melee, melee_reach: 75.0,
            sight_fov: 0.0, skill: 33.0, hit: HitTuning::default(), special: None,
        };
        let spot = Spot { point: [35.0, 0.0, 0.0], base: 58.0, size: SIZE_TORSO, ..default() };
        let base = chance_of(&spot, &weapon, [0.0; 3], None);
        let target = FormId(20);
        assert_eq!(live_chance(Some(&mut script), &mut sim, target, &weapon, base).to_bits(), base.to_bits());
        crate::codemods::m3b_tests::load_hooks(&mut script);
        assert_eq!(live_chance(Some(&mut script), &mut sim, target, &weapon, base), 37.5);
    }

    /// Issue #7009: the AP spent before the Pip-Boy opened stays spent while it is up (under
    /// `--menu-pause living` its frames still carry seconds) and comes back once it is down.
    #[test]
    fn ap_does_not_regenerate_while_a_menu_holds_game_logic() {
        let mut script = ScriptState::over_no_plugins();
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            // No load order: the player's AP is given a whole of 100.
            fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 100.0).unwrap();
            fnv_game::functions::add_actor_value_damage(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 40.0);
        });
        let spent = |script: &mut ScriptState, sim: &mut SimState| player_ap(Some(script), sim).expect("the player's AP").2;
        assert_eq!(spent(&mut script, &mut sim), 40.0);
        const RATE: f32 = 0.06;
        // The Pip-Boy (its page's code on the runtime, the state `Menu`): ten seconds pass.
        script.rt.as_mut().unwrap().game.open_menu(crate::script::MENU_INVENTORY);
        for state in [PlayState::Menu, PlayState::Playing] {
            let held = crate::pause::game_logic_held_in(state, Some(&script));
            assert!(held, "{state:?} with the Pip-Boy's code open");
            for _ in 0..10 {
                assert_eq!(regenerate(Some(&mut script), &mut sim, RATE, regen_seconds(false, held, 1.0)), None);
            }
            assert_eq!(spent(&mut script, &mut sim), 40.0, "{state:?}: no AP came back in the menu");
        }
        // The frame the menu's state is set before its code reaches the runtime holds too.
        script.rt.as_mut().unwrap().game.engine_menu_closed(crate::script::MENU_INVENTORY);
        assert!(crate::pause::game_logic_held_in(PlayState::Menu, Some(&script)));
        // Closed: the AP comes back again.
        let held = crate::pause::game_logic_held_in(PlayState::Playing, Some(&script));
        assert!(!held);
        let m = regenerate(Some(&mut script), &mut sim, RATE, regen_seconds(false, held, 1.0));
        let ap = player_ap(Some(&mut script), &mut sim);
        assert!(m.is_some() && ap.unwrap().2 < 40.0, "{m:?} {ap:?}");
        // A sprint holds it as before.
        assert_eq!(regen_seconds(true, false, 1.0), 0.0);
        assert_eq!(regen_seconds(false, false, 0.5), 0.5);
    }

    #[test]
    fn a_chance_reads_as_whole_percent() {
        assert_eq!(chance_text(62.4), "62%");
        assert_eq!(chance_text(94.6), "95%");
        assert_eq!(chance_text(0.0), "0%");
        assert_eq!(chance_text(-3.0), "0%");
    }

    #[test]
    fn a_marks_chance_follows_range_and_perks() {
        let w = |style, skill| InHand { id: FormId(1), reach: REACH, style, melee_reach: 75.0, sight_fov: 0.0, skill, hit: HitTuning { spread_mult: 1.1, ..HitTuning::default() }, special: None };
        let torso = Spot { point: [500.0, 0.0, 0.0], base: 60.0, size: SIZE_TORSO, ..Default::default() };
        let gun = w(AttackStyle::Single, 50.0);
        let near = chance_of(&torso, &gun, [0.0; 3], Some(2.0));
        let far = chance_of(&Spot { point: [3000.0, 0.0, 0.0], ..torso.clone() }, &gun, [0.0; 3], Some(2.0));
        assert!(near > far && far > 0.0, "{near} {far}");
        // Melee ignores the range: the player is put beside the mark.
        let blade = w(AttackStyle::Melee, 50.0);
        assert_eq!(chance_of(&torso, &blade, [0.0; 3], None), chance_of(&Spot { point: [300.0, 0.0, 0.0], ..torso.clone() }, &blade, [0.0; 3], None));
        // A melee mark follows the skill and is not pinned at the cap.
        let head = Spot { base: 30.0, ..torso.clone() };
        let (weak, strong) = (chance_of(&head, &w(AttackStyle::Melee, 0.0), [0.0; 3], None), chance_of(&head, &blade, [0.0; 3], None));
        assert!(weak < strong && strong < 95.0, "{weak} {strong}");
        // Close by: capped at fVATSMaxChance.
        assert_eq!(chance_of(&torso, &gun, [490.0, 0.0, 0.0], Some(2.0)), 95.0);
        // Concentrated Fire's bonus counts only with the perk.
        let again = Spot { earlier: 2, ..torso.clone() };
        assert_eq!(chance_of(&again, &gun, [0.0; 3], Some(2.0)), near);
        let cf = Spot { perks: HitPerks { ops: Vec::new(), concentrated_fire: true }, ..again };
        assert!((chance_of(&cf, &gun, [0.0; 3], Some(2.0)) - (near + 10.0)).abs() < 1e-3);
    }

    /// #9286: VATS mode entered with the gun still away marks at the chance its shots roll
    /// once the gun is out: the cone is set with the weapon away, a crippled arm included.
    #[test]
    fn the_marking_chance_with_the_weapon_away_is_the_rolled_chance() {
        use crate::{combat::{CasingFx, CombatStats, PlayerLimbs, ShotFired}, sfx::ScaledSound, sim::test_world};
        use bevy::ecs::system::RunSystemOnce;

        const GUN: FormId = FormId(0x650);
        const AMMO: FormId = FormId(0x651);
        const PROJ: FormId = FormId(0x652);

        let mut weapon = test_world::item_base(GUN.0);
        weapon.sig = *b"WEAP";
        if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
            item.kind = fnv_sim::forms::ItemKind::Weapon;
            item.health = Some(100);
        }
        let mut ammo = test_world::item_base(AMMO.0);
        ammo.sig = *b"AMMO";
        if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
            item.kind = fnv_sim::forms::ItemKind::Ammo;
        }
        let mut sim = test_world::sim(vec![weapon, ammo], Vec::new());
        sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
        sim.world.add_item(FormId::PLAYER_REF, AMMO, 12).unwrap();
        sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            GUN,
            fnv_combat::data::WeaponStats {
                edid: Some("TestLaserRifle".into()),
                health: 100,
                clip_size: 12,
                ammo_use: 1,
                anim_type: Some("Rifle - Ballistic (2 Hand)".into()),
                ammo: Some(AMMO),
                projectile: Some(PROJ),
                projectile_count: 1,
                min_spread: 0.5,
                ..Default::default()
            },
        );
        forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats::default());
        forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { speed: 2000.0, range: 4000.0, ..Default::default() });

        // A crippled arm, as in the report: it widens the VATS cone.
        let mut limbs = PlayerLimbs::default();
        limbs.condition[3] = 0.0;
        let mut app = App::new();
        app.init_resource::<Time>()
            .insert_resource(Combat::from_forms(forms))
            .insert_resource(sim)
            .insert_resource(ScriptState::over_no_plugins())
            .init_resource::<PhysState>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .init_resource::<PlayerControl>()
            .insert_resource(WeaponAnim { ready: false, ..Default::default() })
            .init_resource::<CombatStats>()
            .insert_resource(limbs)
            .add_message::<ShotFired>()
            .add_message::<PlaySound>()
            .add_message::<CasingFx>()
            .add_message::<LoopSound>()
            .add_message::<ScaledSound>()
            .add_systems(Update, crate::combat::fire);
        app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();
        // equip_sync leaves the gun away: no cone was set this visit.
        app.world_mut().resource_mut::<WeaponAnim>().ready = false;
        assert_eq!(app.world().resource::<Combat>().vats_cone, None);

        let gun = InHand { id: GUN, reach: REACH, style: AttackStyle::Single, melee_reach: 0.0, sight_fov: 0.0, skill: 35.0, hit: HitTuning::default(), special: None };
        let head = Spot { point: [653.0, 0.0, 112.0], part: "Head".into(), base: 30.0, size: 0.89, ..Default::default() };
        let eye = [0.0, 0.0, 112.0];

        // Marking, the gun still away.
        app.update();
        let marking_cone = app.world().resource::<Combat>().vats_cone;
        assert!(marking_cone.is_some_and(|c| c > 0.0), "the gun's cone is set with the weapon away: {marking_cone:?}");
        let shown = chance_of(&head, &gun, eye, marking_cone);
        assert!(shown < gun.hit.max_chance, "not the cap a missing cone gives: {shown}");

        // Playback: the gun is out, the shot rolls with the cone of that frame.
        app.world_mut().resource_mut::<WeaponAnim>().ready = true;
        app.update();
        let rolled_cone = app.world().resource::<Combat>().vats_cone;
        let rolled = chance_of(&head, &gun, eye, rolled_cone);
        assert_eq!(marking_cone, rolled_cone);
        assert_eq!(shown, rolled, "the chance shown while marking is the chance rolled");
    }

    #[test]
    fn a_preview_figure_is_the_marks_chance() {
        let gun = InHand { id: FormId(1), reach: REACH, style: AttackStyle::Single, melee_reach: 0.0, sight_fov: 0.0, skill: 45.0, hit: HitTuning::default(), special: None };
        let head = Spot { point: [900.0, 0.0, 60.0], part: "Head".into(), base: 30.0, size: 0.4, ..Default::default() };
        let mut v = VatsMode { phase: Phase::Marking, queue: MarkQueue::new(20.0, 1, 100), weapon: Some(gun.clone()), style: VatsStyle::DeadEye, ..Default::default() };
        let previewed = chance_of(&head, &gun, [0.0; 3], Some(1.5));
        v.preview = Preview { health: None, target: Some(ClassicTarget::Actor(7)), parts: vec![PreviewPart { part: Some(1), group: vec![1], spot: Spot { chance: previewed, ..head.clone() }, shown: true, under: true, queued: 0, condition: None, damage: 0.0, custom_offset: [0.0; 3] }], built_at: 0.0 };
        // Marked, the part's chance is worked out again the marks' way: the same figure.
        v.queue.push(FormId(7), Some(1), f32::INFINITY).unwrap();
        v.spots.push(head);
        let combat_cone = Some(1.5);
        for s in &mut v.spots {
            s.chance = chance_of(s, v.weapon.as_ref().unwrap(), [0.0; 3], combat_cone);
        }
        assert_eq!(chance_text(v.spots[0].chance), chance_text(previewed));
        assert_eq!(v.previewed().count(), 1);
        v.phase = Phase::Firing;
        assert_eq!(v.previewed().count(), 0, "nothing is previewed while firing");
        v.phase = Phase::Marking;
        v.preview.parts[0].shown = false;
        assert_eq!(v.previewed().count(), 0, "a hidden or marked part is not drawn");
    }

    #[test]
    fn the_classic_grade_fades_in_without_a_swipe_or_a_wash() {
        // No edge crossing the picture (2 is past its right side), no band, no wash.
        assert_eq!(classic_look_at(true, Some(0.0), None), [2.0, 0.0, 0.0, 0.0]);
        let half = classic_look_at(true, Some(crate::dialogue_zoom::VATS_IN_SECONDS / 2.0), None);
        assert_eq!((half[0], half[1], half[2]), (2.0, 0.0, 0.0));
        assert!((half[3] - 0.5).abs() < 1e-6);
        assert_eq!(classic_look_at(true, Some(5.0), None), [2.0, 0.0, 0.0, 1.0]);
        assert_eq!(classic_look_at(false, None, Some(LEAVE_FADE / 2.0))[3], 0.5);
        assert_eq!(classic_look_at(false, None, Some(LEAVE_FADE)), [0.0; 4]);
        // Dead Eye keeps its swipe.
        assert!(look_at(true, Some(0.1), None)[1] > 0.0);
    }

    #[test]
    fn a_preview_label_names_the_part() {
        let mut t = String::new();
        preview_text(&mut t, "Head", 41.4, false);
        assert_eq!(t, "Head 41%");
        preview_text(&mut t, "Left Arm", 7.6, true);
        assert_eq!(t, "[Left Arm 8%]");
        preview_text(&mut t, "whole", 62.0, false);
        assert_eq!(t, "62%");
        preview_text(&mut t, "its weapon", 120.0, false);
        assert_eq!(t, "Weapon 100%");
    }

    #[test]
    fn the_clock_eases_down_over_the_swipe() {
        assert_eq!(time_scale_at(0.0), 1.0);
        let mid = time_scale_at(ENTER_SWIPE / 2.0);
        assert!(mid < 1.0 && mid > MARK_SCALE, "{mid}");
        assert!((time_scale_at(ENTER_SWIPE) - MARK_SCALE).abs() < 1e-6);
        assert!((time_scale_at(10.0) - MARK_SCALE).abs() < 1e-6);
    }

    #[test]
    fn the_players_aim_runs_on_real_time_only_while_marking() {
        // #6873: marking (VATS mode's own style) the aim takes the real clock's seconds.
        let mode = |phase, style| VatsMode { phase, style, ..Default::default() };
        let (real, game) = (1.0 / 60.0, MARK_SCALE / 60.0);
        let marking = mode(Phase::Marking, VatsStyle::DeadEye);
        assert!(marking.aim_on_real_time());
        assert_eq!(aim_seconds_in(Some(&marking), game, real), real);
        // Firing keeps the aim as it is, on the firing clock; drawing, off and the classic
        // style (which does not aim) keep the game clock; so does no mode at all.
        for other in [mode(Phase::Firing, VatsStyle::DeadEye), mode(Phase::Drawing, VatsStyle::DeadEye), mode(Phase::Off, VatsStyle::DeadEye), mode(Phase::Marking, VatsStyle::Classic)] {
            assert!(!other.aim_on_real_time(), "{:?} {:?}", other.phase, other.style);
            assert_eq!(aim_seconds_in(Some(&other), game, real), game);
        }
        assert_eq!(aim_seconds_in(None, game, real), game);
        // The sights come up in the same real time as outside the mode: a 0.25 s raise
        // over 15 frames of 60 fps, where the slowed clock would take 20 times as long.
        let raise = 0.25;
        let frames = (raise / real).ceil() as usize;
        let up: f32 = (0..frames).map(|_| aim_seconds_in(Some(&marking), game, real)).sum();
        assert!(up >= raise - 1e-4, "{up}");
        let slowed: f32 = (0..frames).map(|_| game).sum();
        assert!(slowed < raise / 10.0, "{slowed}");
    }

    #[test]
    fn a_held_clock_holds_the_aim_and_it_never_runs_slower_than_the_game() {
        // Paused or under a menu the game clock stands (0): the aim stands with it.
        assert_eq!(aim_seconds(0.0, 1.0 / 60.0, true), 0.0);
        // A game clock running faster than real (a script's multiplier above 1) wins.
        assert_eq!(aim_seconds(0.05, 1.0 / 60.0, true), 0.05);
        assert_eq!(aim_seconds(0.001, 1.0 / 60.0, false), 0.001);
    }

    #[test]
    fn the_swipe_crosses_then_the_wash_fades_and_the_grade_stays() {
        let start = look_at(true, Some(0.0), None);
        assert_eq!(start, [0.0, BAND_STRENGTH, 0.0, 1.0]);
        let half = look_at(true, Some(ENTER_SWIPE / 2.0), None);
        assert!(half[0] > 0.5 && half[0] < 0.7, "{half:?}");
        let after = look_at(true, Some(ENTER_SWIPE), None);
        assert_eq!(after, [2.0, 0.0, WASH_START, 1.0]);
        assert_eq!(look_at(true, Some(ENTER_SWIPE + ENTER_WASH + 1.0), None), [2.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn leaving_fades_the_grade_out() {
        let l = look_at(false, None, Some(LEAVE_FADE / 2.0));
        assert!((l[3] - 0.5).abs() < 1e-6, "{l:?}");
        assert_eq!(look_at(false, None, Some(LEAVE_FADE)), [0.0; 4]);
        assert_eq!(look_at(false, None, None), [0.0; 4]);
    }

    #[test]
    fn marking_nearly_stops_the_clock_and_firing_halves_it() {
        let mut v = VatsMode { phase: Phase::Marking, entered_at: Some(0.0), now: 5.0, style: VatsStyle::DeadEye, ..Default::default() };
        assert!((v.time_scale() - MARK_SCALE).abs() < 1e-6);
        v.phase = Phase::Firing;
        assert_eq!(v.time_scale(), FIRE_SCALE);
        assert_eq!(FIRE_SCALE, 0.5, "owner 2026-10-18: half speed");
        // The shots come SHOT_INTERVAL / FIRE_SCALE apart in real time.
        assert!((SHOT_INTERVAL / FIRE_SCALE - 0.4).abs() < 1e-6);
        v.phase = Phase::Drawing;
        assert_eq!(v.time_scale(), 1.0);
        v.phase = Phase::Off;
        assert_eq!(v.time_scale(), 1.0);
    }

    /// #3784: sounds slow while targets are chosen only as far as while firing.
    #[test]
    fn marking_slows_sound_no_more_than_firing() {
        let mut v = VatsMode { phase: Phase::Marking, entered_at: Some(0.0), now: 5.0, style: VatsStyle::DeadEye, ..Default::default() };
        assert_eq!(v.sound_scale(), FIRE_SCALE);
        // Early in the swipe the clock is still faster: the sound follows it.
        v.now = 0.0;
        assert_eq!(v.sound_scale(), 1.0);
        // The classic style's full stop too.
        v.style = VatsStyle::Classic;
        v.classic.scale = 0.0;
        assert_eq!(v.sound_scale(), FIRE_SCALE);
        v.phase = Phase::Firing;
        assert_eq!(v.sound_scale(), FIRE_SCALE);
        v.phase = Phase::Off;
        assert_eq!(v.sound_scale(), 1.0);
    }

    #[test]
    fn the_classic_style_stops_the_clock_at_once_and_holds_the_view() {
        // The default slowdown, a full stop, from the first frame: no ease.
        let mut v = VatsMode { phase: Phase::Marking, entered_at: Some(0.0), now: 0.0, style: VatsStyle::Classic, ..Default::default() };
        v.classic.scale = classic::clock_scale(VatsSlowdown::default().0);
        assert_eq!(v.time_scale(), 0.0);
        assert!(v.holds_view());
        // Half speed, the slider's other end.
        v.classic.scale = classic::clock_scale(0.5);
        assert_eq!(v.time_scale(), 0.5);
        // The attacks play as Dead Eye's, the view still held.
        v.phase = Phase::Firing;
        assert_eq!(v.time_scale(), FIRE_SCALE);
        assert!(v.holds_view());
        v.phase = Phase::Off;
        assert_eq!(v.time_scale(), 1.0);
        assert!(!v.holds_view());
        // Dead Eye never holds the view.
        let d = VatsMode { phase: Phase::Marking, style: VatsStyle::DeadEye, ..Default::default() };
        assert!(!d.holds_view());
    }

    #[test]
    fn a_queued_special_attack_holds_its_own_ap_and_marks_its_blow() {
        let bat = SpecialAttack::from_fields(None, 50.0, 2.0, 35.0).unwrap();
        let hand = InHand { id: FormId(1), reach: MELEE_MARK_REACH, style: AttackStyle::Melee, melee_reach: 75.0, sight_fov: 0.0, skill: 60.0, hit: HitTuning::default(), special: Some((bat, 35.0)) };
        let mut v = VatsMode { phase: Phase::Marking, queue: MarkQueue::new(25.0, 1, u32::MAX), style: VatsStyle::Classic, weapon: Some(hand), ..Default::default() };
        v.queue.push(FormId(7), None, 80.0).unwrap();
        v.spots.push(Spot::default());
        v.queue.push_costing(FormId(7), None, 80.0, 35.0).unwrap();
        v.spots.push(Spot { special: true, ..Default::default() });
        assert_eq!(v.reserved(), 60.0, "an ordinary attack and a special one");
        assert_eq!(v.swing_special(), None, "nothing is struck while targets are chosen");
        v.phase = Phase::Firing;
        v.started = 1;
        assert_eq!(v.reserved(), 35.0);
        v.striking = Some(0);
        assert_eq!(v.swing_special(), None, "the first blow is the weapon's own attack");
        v.striking = Some(1);
        assert_eq!(v.swing_special(), Some(bat));
        assert_eq!(special_text(2.0, 35.0), "special attack: damage x2.0, 35 AP");
    }

    #[test]
    fn the_classic_style_draws_no_marks_while_targets_are_chosen() {
        let mut v = VatsMode { phase: Phase::Marking, queue: MarkQueue::new(20.0, 1, 100), style: VatsStyle::Classic, ..Default::default() };
        v.queue.push(FormId(7), Some(1), f32::INFINITY).unwrap();
        v.spots.push(Spot { point: [7.0, 1.0, 0.0], chance: 63.0, ..Default::default() });
        assert!(v.drawn().is_empty(), "the part's own label counts the queued attacks");
        v.phase = Phase::Firing;
        assert!(v.drawn().is_empty(), "nor while they play: nothing of the HUD is drawn then");
        assert!(v.playing_back());
        v.style = VatsStyle::DeadEye;
        assert_eq!(v.drawn(), vec![([7.0, 1.0, 0.0], 63.0)], "Dead Eye's marks show while its shots are fired");
        assert!(v.playing_back(), "and the rest of the HUD is not drawn there either");
    }

    #[test]
    fn the_reservation_shrinks_as_shots_are_fired() {
        let mut v = VatsMode { phase: Phase::Marking, queue: MarkQueue::new(26.0, 1, 6), style: VatsStyle::DeadEye, ..Default::default() };
        v.queue.push(FormId(1), None, 92.0).unwrap();
        v.queue.push(FormId(2), Some(1), 92.0).unwrap();
        assert_eq!(v.reserved(), 52.0);
        v.phase = Phase::Firing;
        v.started = 1;
        assert_eq!(v.reserved(), 26.0);
        v.phase = Phase::Off;
        assert_eq!(v.reserved(), 0.0);
    }

    #[test]
    fn queued_rows_keep_the_target_and_data_part_names() {
        assert_eq!(queued_text("Practice robot", "Left probe", false), "Practice robot: Left probe");
        assert_eq!(queued_text("Practice robot", "Left probe", true), "Practice robot: Left probe (special)");
        assert_eq!(queued_text("Practice robot", "", false), "Practice robot");
        assert_eq!(queued_text("Practice robot", "whole", true), "Practice robot (special)");
    }

    #[test]
    fn classic_displayed_ammo_reserves_rounds_without_consuming_them() {
        for rounds_per_attack in [1, 3] {
            let mut v = VatsMode { phase: Phase::Marking, style: VatsStyle::Classic, queue: MarkQueue::new(20.0, rounds_per_attack, 6), ..Default::default() };
            let actual = Some((6, 18));
            assert_eq!(v.displayed_ammo(actual), actual);
            v.queue.push(FormId(1), Some(1), 100.0).unwrap();
            assert_eq!(v.displayed_ammo(actual), Some((6 - rounds_per_attack, 18)));
            v.queue.push(FormId(2), Some(2), 100.0).unwrap();
            assert_eq!(v.displayed_ammo(actual), Some((6 - 2 * rounds_per_attack, 18)));
            assert_eq!(v.queue.rounds, 6);
            assert_eq!(v.displayed_ammo(None), None);
            assert_eq!(v.displayed_ammo(Some((0, 18))), Some((0, 18)));
            v.style = VatsStyle::DeadEye;
            assert_eq!(v.displayed_ammo(actual), actual);
            v.style = VatsStyle::Classic;
            v.phase = Phase::Firing;
            assert_eq!(v.displayed_ammo(Some((5, 18))), Some((5, 18)));
            v.phase = Phase::Off;
            assert_eq!(v.displayed_ammo(actual), actual);
            v.phase = Phase::Marking;
            v.queue.pop();
            assert_eq!(v.displayed_ammo(actual), Some((6 - rounds_per_attack, 18)));
            while v.queue.pop().is_some() {}
            assert_eq!(v.displayed_ammo(actual), actual);
        }
    }

    #[test]
    fn classic_enemy_bar_follows_the_playback_attack() {
        let mut v = VatsMode { phase: Phase::Marking, style: VatsStyle::Classic, queue: MarkQueue::new(20.0, 1, 6), ..Default::default() };
        v.classic.selected = Some(ClassicTarget::Actor(1));
        v.queue.push(FormId(2), Some(1), 100.0).unwrap();
        v.queue.push(FormId(3), Some(2), 100.0).unwrap();
        assert_eq!(v.bar_target(), Some(1));
        v.phase = Phase::Firing;
        assert_eq!(v.bar_target(), Some(1));
        v.shooting = Some(0);
        assert_eq!(v.bar_target(), Some(2));
        v.shooting = Some(1);
        assert_eq!(v.bar_target(), Some(3));
        v.phase = Phase::Off;
        assert_eq!(v.bar_target(), None);
        v.phase = Phase::Firing;
        v.style = VatsStyle::DeadEye;
        assert_eq!(v.bar_target(), None);
    }

    #[test]
    fn a_melee_teleport_lands_beside_the_mark_on_the_players_side() {
        // A machete: reach 150 × 0.5 = 75; put 69.5 units from the mark, within reach + slack.
        let off = stand_off(75.0);
        assert!((off - 69.5).abs() < 1e-4);
        assert!(off <= 75.0 + CLOSE_SLACK);
        let feet = stand_beside([300.0, 0.0, 10.0], [0.0, 0.0, 40.0], off);
        assert_eq!(feet, [69.5, 0.0, 40.0]);
        // Standing on the mark: put to one side all the same.
        let feet = stand_beside([5.0, 5.0, 0.0], [5.0, 5.0, 0.0], 50.0);
        assert!((((feet[0] - 5.0).powi(2) + (feet[1] - 5.0).powi(2)).sqrt() - 50.0).abs() < 1e-4);
        // The owner's 5 m at 70 units a metre.
        assert_eq!(MELEE_MARK_REACH, 350.0);
    }

    #[test]
    fn third_person_shots_use_the_sights_beyond_20_m_only() {
        use crate::combat::aims_down_sights;
        // 20 m = 1,400 units; once up, the sights stay up to 1,350.
        assert!(!aims_down_sights(false, 1400.0, 55.0) && aims_down_sights(false, 1401.0, 55.0));
        assert!(aims_down_sights(true, 1360.0, 55.0) && !aims_down_sights(true, 1350.0, 55.0));
        // A gun without sights (Sight FOV 0) never raises them.
        assert!(!aims_down_sights(false, 5000.0, 0.0));
        assert_eq!(crate::combat::distance([0.0, 0.0, 0.0], [3.0, 4.0, 12.0]), 13.0);
    }

    #[test]
    fn marks_on_one_part_draw_once_with_the_newest_chance() {
        let mut v = VatsMode { phase: Phase::Marking, queue: MarkQueue::new(20.0, 1, 100), style: VatsStyle::DeadEye, ..Default::default() };
        for (target, part, chance) in [(7, Some(1), 63.0), (7, Some(1), 68.0), (9, None, 40.0), (7, Some(1), 73.0), (7, Some(2), 30.0)] {
            v.queue.push(FormId(target), part, f32::INFINITY).unwrap();
            v.spots.push(Spot { point: [target as f32, part.unwrap_or(0) as f32, 0.0], chance, ..Default::default() });
        }
        assert_eq!(v.drawn(), vec![([7.0, 1.0, 0.0], 73.0), ([9.0, 0.0, 0.0], 40.0), ([7.0, 2.0, 0.0], 30.0)]);
        v.phase = Phase::Firing;
        v.started = 3;
        assert_eq!(v.drawn(), vec![([7.0, 1.0, 0.0], 73.0), ([7.0, 2.0, 0.0], 30.0)], "the fired marks go");
    }

    /// A firing .357 queue of 4 marks with 2 rounds loaded (#6480).
    fn firing_past_the_magazine(spare: u32) -> VatsMode {
        let mut v = VatsMode { phase: Phase::Firing, queue: MarkQueue::new(26.0, 1, 2).with_spare(spare, 6), style: VatsStyle::Classic, ..Default::default() };
        for _ in 0..4.min(2 + spare) {
            v.queue.push(FormId(7), None, 1000.0).unwrap();
        }
        v
    }

    #[test]
    fn only_classic_marks_past_the_magazine_mark_and_fire_stops_at_the_rounds_loaded() {
        // A .357 with 2 of 6 loaded and 10 spare (#6480 applies to Classic only).
        let w = crate::combat::VatsWeapon {
            id: FormId(0x10),
            edid: "WeapNV357Revolver".into(),
            cost: 26.0,
            style: AttackStyle::Single,
            rounds_per_shot: 1,
            rounds: 2,
            spare: 10,
            clip_size: 6,
            reach: REACH,
            melee_reach: 0.0,
            classic_reach: None,
        };
        let classic = entry_queue(VatsStyle::Classic, &w);
        assert_eq!(classic.most(1000.0), 12, "Classic: the loaded and the spare, a reload between");
        let mut dead_eye = entry_queue(VatsStyle::DeadEye, &w);
        assert_eq!(dead_eye.spare, 0);
        assert_eq!(dead_eye.most(1000.0), 2, "Mark and Fire: the rounds loaded only");
        for k in 1..=2 {
            assert_eq!(dead_eye.push(FormId(7), None, 1000.0), Ok(k));
        }
        assert_eq!(dead_eye.push(FormId(7), None, 1000.0), Err(Refusal::Rounds));
        // An empty magazine with spare rounds: Classic enters (the first shot reloads),
        // Mark and Fire is refused as out of ammo.
        let empty = crate::combat::VatsWeapon { rounds: 0, ..w };
        assert_eq!(entry_queue(VatsStyle::Classic, &empty).check(1000.0), Ok(()));
        assert_eq!(entry_queue(VatsStyle::DeadEye, &empty).check(1000.0), Err(Refusal::Rounds));
    }

    #[test]
    fn an_empty_magazine_mid_queue_reloads_and_the_queue_goes_on() {
        let mut v = firing_past_the_magazine(10);
        assert_eq!(v.queue.len(), 4, "the marks go past the 2 loaded");
        // Two shots leave from the magazine.
        assert_eq!(v.magazine_holds(Some((2, 10, 1)), false), Ok(false));
        assert!(!v.take_reload());
        assert_eq!(v.magazine_holds(Some((1, 10, 1)), false), Ok(false));
        // Empty with 10 spare: the queue waits and asks combat for a reload each frame
        // until it begins.
        v.now = 1.0;
        assert_eq!(v.magazine_holds(Some((0, 10, 1)), false), Ok(true));
        assert!(v.take_reload() && !v.take_reload(), "asked once a frame");
        v.now = 1.1;
        assert_eq!(v.magazine_holds(Some((0, 10, 1)), false), Ok(true));
        assert!(v.take_reload());
        assert_eq!(v.stats.reloads, 1, "one reload, however many frames it is asked");
        // Under way: waited for, however long (no patience while it runs).
        v.now = 20.0;
        assert_eq!(v.magazine_holds(Some((0, 10, 1)), true), Ok(true));
        assert!(!v.take_reload(), "not asked again while it runs");
        // Done: 6 loaded, the queue goes on.
        assert_eq!(v.magazine_holds(Some((6, 4, 1)), false), Ok(false));
        assert_eq!(v.reload_since, None);
    }

    #[test]
    fn an_empty_magazine_mid_queue_without_spare_ammo_ends_the_queue() {
        let mut v = firing_past_the_magazine(0);
        assert_eq!(v.queue.len(), 2, "no spare rounds: the marks stop at the 2 loaded");
        assert_eq!(v.queue.push(FormId(7), None, 1000.0), Err(Refusal::Rounds));
        assert_eq!(v.magazine_holds(Some((2, 0, 1)), false), Ok(false));
        // Should the magazine still run dry (shots taken outside the queue's count), the
        // queue ends instead of waiting for a reload that cannot come.
        assert_eq!(v.magazine_holds(Some((0, 0, 1)), false), Err("out of ammo"));
        assert!(!v.take_reload());
        assert_eq!(v.stats.reloads, 0);
    }

    #[test]
    fn a_reload_that_never_begins_ends_the_queue_and_weapons_without_a_magazine_never_wait() {
        let mut v = firing_past_the_magazine(10);
        v.now = 1.0;
        assert_eq!(v.magazine_holds(Some((0, 10, 1)), false), Ok(true));
        v.now = 1.0 + RELOAD_PATIENCE - 0.1;
        assert_eq!(v.magazine_holds(Some((0, 10, 1)), false), Ok(true));
        v.now = 1.0 + RELOAD_PATIENCE + 0.1;
        assert_eq!(v.magazine_holds(Some((0, 10, 1)), false), Err("the weapon did not reload"));
        // Melee and thrown weapons have no magazine.
        assert_eq!(v.magazine_holds(None, false), Ok(false));
        assert!(!v.take_reload());
    }

    #[test]
    fn the_rounds_past_the_magazine_come_off_the_spare_count_shown() {
        let mut v = firing_past_the_magazine(10);
        (v.phase, v.style) = (Phase::Marking, VatsStyle::Classic);
        assert_eq!(v.displayed_ammo(Some((2, 10))), Some((0, 8)));
    }

    #[test]
    fn the_melee_mark_is_the_one_being_swung_at_while_firing() {
        let mut v = VatsMode { phase: Phase::Firing, queue: MarkQueue::new(20.0, 1, 100), style: VatsStyle::DeadEye, ..Default::default() };
        v.queue.push(FormId(7), None, 92.0).unwrap();
        v.spots.push(Spot { point: [1.0, 2.0, 3.0], name: "dog".into(), part: "whole".into(), ..Default::default() });
        v.weapon = Some(InHand { id: FormId(1), reach: MELEE_MARK_REACH, style: AttackStyle::Melee, melee_reach: 75.0, sight_fov: 0.0, skill: 50.0, hit: HitTuning::default(), special: None });
        assert_eq!(v.melee_mark(), None, "no swing yet");
        v.striking = Some(0);
        assert_eq!(v.melee_mark(), Some((7, [1.0, 2.0, 3.0], 75.0 + CLOSE_SLACK, false)), "the roll has not let it land");
        v.blow_lands = true;
        assert_eq!(v.melee_mark(), Some((7, [1.0, 2.0, 3.0], 75.0 + CLOSE_SLACK, true)));
        v.swing_now = true;
        assert!(v.take_swing() && !v.take_swing(), "one tap");
        v.weapon.as_mut().unwrap().style = AttackStyle::Thrown;
        assert_eq!(v.melee_mark(), None, "a throw is no blow");
    }
    #[test]
    fn a_dead_eye_helper_tries_their_mark_then_the_marks_to_come_then_the_played() {
        assert_eq!(helper_marks(1, 2, 4), vec![1, 2, 3, 0], "their own first, then 2 and 3 to come, then 0 played");
        assert_eq!(helper_marks(0, 0, 3), vec![0, 1, 2]);
        assert_eq!(helper_marks(2, 1, 3), vec![2, 1, 0], "their own is not tried twice");
        assert_eq!(helper_marks(0, 9, 2), vec![0, 1], "next past the queue: the played ones");
        assert!(helper_marks(3, 0, 3).is_empty(), "a helper outliving the stay's queue tries none of it");
    }

    #[test]
    fn a_dead_eye_helper_fires_before_the_players_round() {
        let helper = |age: f32, fired: bool, first: bool| ActiveHelper {
            who: Helper::Stranger,
            reference: FormId(0xFF00_0001),
            weapon: FormId(2),
            feet: [0.0; 3],
            mark: 0,
            target: FormId(7),
            part: None,
            point: [0.0; 3],
            age,
            fired,
            first,
        };
        assert!(helper_holds(&helper(0.0, false, true)), "come, not fired: the round waits");
        assert!(helper_holds(&helper(HELPER_DRAW, true, true)), "just fired: the round waits for the shot to land");
        assert!(!helper_holds(&helper(HELPER_DRAW + HELPER_LANDS, true, true)), "landed: the round goes");
        assert!(!helper_holds(&helper(HELPER_STAY, true, true)), "nothing to fire at: leaving, holds nothing");
        assert!(!helper_holds(&helper(0.0, false, false)), "the classic style's helper holds nothing");

    }

    #[test]
    fn touch_gesture_binding_pulse_uses_native_vats_draw_admission_and_all_locks() {
        use bevy::input::{keyboard::{Key, KeyboardInput}, ButtonState};
        use crate::bindings::Bindings;
        for barrier in 0..4 {
            let (mut app, _) = menu_key_app(crate::bindings::InputDevice::KeyboardMouse, VatsMode::default());
            app.insert_resource(VatsStyle::DeadEye);
            app.world_mut().resource_mut::<Bindings>().rebind(Control::Vats, crate::bindings::Input::Key(KeyCode::F9));
            if barrier == 1 { app.insert_resource(crate::script_input::ScriptBlocked { keys: vec![KeyCode::F9], ..default() }); }
            if barrier == 2 { app.world_mut().resource_mut::<ControlLocks>().fighting = true; }
            if barrier == 3 { app.init_resource::<crate::pad::PlatformInputGate>(); app.world_mut().resource_mut::<crate::pad::PlatformInputGate>().set_blocked(true); }
            app.world_mut().write_message(KeyboardInput { key_code: KeyCode::F9, logical_key: Key::Character("VATS gesture fixture".into()),
                state: ButtonState::Pressed, repeat: false, text: None, window: Entity::PLACEHOLDER });
            app.update();
            assert_eq!(app.world().resource::<VatsMode>().phase, if barrier == 0 { Phase::Drawing } else { Phase::Off });
            assert_eq!(app.world().resource::<PlayerControl>().weapon_out, barrier == 0);
            assert_eq!(app.world().resource::<VatsMode>().stats.shots, 0, "gesture does not invent a shot/AP action");
        }
        // In Classic VATS (the default style when VatsStyle is absent), read_keys alone
        // defers drawing until update confirms a target is in sight.
        let (mut classic_app, _) = menu_key_app(crate::bindings::InputDevice::KeyboardMouse, VatsMode::default());
        classic_app.world_mut().resource_mut::<Bindings>().rebind(Control::Vats, crate::bindings::Input::Key(KeyCode::F9));
        classic_app.world_mut().write_message(KeyboardInput { key_code: KeyCode::F9, logical_key: Key::Character("VATS gesture fixture".into()),
            state: ButtonState::Pressed, repeat: false, text: None, window: Entity::PLACEHOLDER });
        classic_app.update();
        assert_eq!(classic_app.world().resource::<VatsMode>().phase, Phase::Off);
        assert!(!classic_app.world().resource::<PlayerControl>().weapon_out);
        assert!(classic_app.world().resource::<VatsMode>().keys.toggle);
    }

    #[test]
    fn a_joining_guest_waits_for_the_hosts_style_before_drawing() {
        use crate::{bindings::InputDevice, lobby_settings::LobbySettings, pad::device::tests::control_button};

        let device = InputDevice::KeyboardMouse;
        for host_rows in [Some(Vec::new()), Some(vec![("vats-style-lock".into(), "Off".into())]), None] {
            let waiting = host_rows.as_ref().is_some_and(Vec::is_empty);
            let mut lobby = LobbySettings::default();
            lobby.set_session(host_rows.is_some());
            lobby.set_host(host_rows);
            let (mut app, pad) = menu_key_app(device, VatsMode::default());
            app.insert_resource(lobby).insert_resource(VatsStyle::DeadEye);
            control_button(&mut app, pad, device, Control::Vats, true);
            app.update();
            assert_eq!(app.world().resource::<PlayerControl>().weapon_out, !waiting);
            assert_eq!(app.world().resource::<VatsMode>().phase, if waiting { Phase::Off } else { Phase::Drawing });
        }
    }

    #[test]
    fn kill_cam_hold_input_runs_before_vats_read_keys_and_preserves_classic_aiming() {
        use crate::{bindings::InputDevice, control::LockStats, furniture::PlayerSeat, kill_cam::{KillCam, KillCamPlugin}, pad::device::tests::playing_app};
        let gun = InHand { id: FormId(1), reach: REACH, style: AttackStyle::Single, melee_reach: 0.0, sight_fov: 55.0, skill: 50.0, hit: HitTuning::default(), special: None };
        let mut vats = VatsMode { phase: Phase::Firing, style: VatsStyle::Classic, weapon: Some(gun), ..Default::default() };
        vats.spots.push(Spot { point: [300.0, 0.0, 112.0], ..Default::default() });
        let (mut app, _) = playing_app(InputDevice::KeyboardMouse);
        app.add_plugins(KillCamPlugin)
            .configure_sets(Update, (PlaySet::Input, PlaySet::Physics, PlaySet::Activation).chain())
            .insert_resource(vats)
            .init_resource::<ControlLocks>()
            .init_resource::<LockStats>()
            .init_resource::<MoveIntent>()
            .init_resource::<PlayerSeat>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, crate::control::enforce_locks.after(crate::control::read_controls))
            .add_systems(Update, read_keys.in_set(VatsReadKeys).after(PlaySet::Input).after(crate::control::enforce_locks).before(PlaySet::Physics));
        app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
        app.world_mut().resource_mut::<KillCam>().set_test_attack();
        // With no player input pressed, hold_input runs before read_keys: it must neither
        // wipe Classic VATS aiming nor falsely count VATS aiming as held player input.
        for _ in 0..3 {
            app.update();
            assert!(app.world().resource::<PlayerControl>().aiming, "Classic VATS aiming survives kill_cam::hold_input");
            assert_eq!(app.world().resource::<KillCam>().test_held(), Some(0), "no raw player input was held");
        }
        // Raw player movement during the attack camera is still stripped and counted by
        // hold_input, while read_keys still sets Classic VATS aiming afterwards.
        app.world_mut().resource_mut::<MoveIntent>().forward = 1.0;
        app.update();
        assert_eq!(app.world().resource::<MoveIntent>().forward, 0.0);
        assert_eq!(app.world().resource::<KillCam>().test_held(), Some(1));
        assert!(app.world().resource::<PlayerControl>().aiming);
    }

    #[test]
    fn classic_firing_raises_sights_from_frame_one_within_20m_while_dead_eye_keeps_cutoff() {
        use crate::{bindings::InputDevice, control::Pov, pad::device::tests::playing_app};
        let weapon = |style, sight_fov| InHand { id: FormId(1), reach: REACH, style, melee_reach: 75.0, sight_fov, skill: 50.0, hit: HitTuning::default(), special: None };
        let run = |style, hand, distance, pov, cinematic| {
            let mut vats = VatsMode { phase: Phase::Firing, style, weapon: Some(hand), ..Default::default() };
            vats.spots.push(Spot { point: [distance, 0.0, 112.0], ..Default::default() });
            let (mut app, _) = playing_app(InputDevice::KeyboardMouse);
            app.insert_resource(vats)
                .init_resource::<ControlLocks>()
                .init_resource::<MoveIntent>()
                .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .add_message::<PlaySound>()
                .add_message::<LoopSound>()
                .add_message::<ActorFire>()
                .add_systems(Update, read_keys.after(crate::control::read_controls));
            {
                let mut c = app.world_mut().resource_mut::<PlayerControl>();
                c.weapon_out = true;
                c.pov = pov;
                c.cinematic = cinematic;
            }
            app.update();
            app.world().resource::<PlayerControl>().aiming
        };
        // Classic VATS raises sights from frame 1 (cinematic still false, in either POV)
        // even within 20 m (300 units) for sighted single and burst guns.
        assert!(run(VatsStyle::Classic, weapon(AttackStyle::Single, 55.0), 300.0, Pov::First, false));
        assert!(run(VatsStyle::Classic, weapon(AttackStyle::Single, 55.0), 300.0, Pov::Third, false));
        assert!(run(VatsStyle::Classic, weapon(AttackStyle::Burst { shots: 3, interval: 0.1 }, 55.0), 300.0, Pov::First, false));
        // Unsighted guns, melee, and thrown weapons do not raise sights in Classic VATS.
        assert!(!run(VatsStyle::Classic, weapon(AttackStyle::Single, 0.0), 300.0, Pov::First, false));
        assert!(!run(VatsStyle::Classic, weapon(AttackStyle::Melee, 55.0), 300.0, Pov::First, false));
        assert!(!run(VatsStyle::Classic, weapon(AttackStyle::Thrown, 55.0), 300.0, Pov::First, false));
        // Dead Eye in third person keeps the 20 m (1,400 units) hip-fire / sights cutoff.
        assert!(!run(VatsStyle::DeadEye, weapon(AttackStyle::Single, 55.0), 300.0, Pov::Third, false));
        assert!(run(VatsStyle::DeadEye, weapon(AttackStyle::Single, 55.0), 2000.0, Pov::Third, false));
    }

    /// #9034: a Use (the left mouse button, a controller's right trigger) held through the
    /// mode's end fires without a new press, so an automatic weapon keeps firing; one let go
    /// meanwhile does not, and a new press after it does.
    #[test]
    fn a_trigger_held_through_the_mode_s_end_fires_without_a_new_press() {
        use crate::{bindings::{Bindings, Control, InputDevice}, pad::device::tests::{control_button, playing_app}};
        use bevy::ecs::system::RunSystemOnce;
        for device in [InputDevice::KeyboardMouse, InputDevice::Controller] {
            for let_go in [false, true] {
                let (mut app, pad) = playing_app(device);
                app.world_mut().resource_mut::<Bindings>().automatic_input_switching = false;
                app.insert_resource(VatsMode::for_test_classic(Phase::Firing, None))
                    .init_resource::<ControlLocks>()
                    .init_resource::<MoveIntent>()
                    .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                    .add_message::<PlaySound>()
                    .add_message::<LoopSound>()
                    .add_message::<ActorFire>()
                    .add_systems(Update, read_keys.after(crate::control::read_controls));
                app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
                // Pressed during the playback and held: the mode holds the trigger back.
                control_button(&mut app, pad, device, Control::Use, true);
                for _ in 0..4 {
                    app.update();
                    assert!(!app.world().resource::<PlayerControl>().trigger, "{device:?}: the mode holds the trigger");
                }
                if let_go {
                    control_button(&mut app, pad, device, Control::Use, false);
                    app.update();
                }
                app.world_mut().run_system_once(|mut v: ResMut<VatsMode>, mut s: Sounds| end(&mut v, "all shots fired", &mut s)).unwrap();
                for frame in 0..3 {
                    app.update();
                    assert_eq!(app.world().resource::<PlayerControl>().trigger, !let_go, "{device:?} let_go={let_go} frame {frame}");
                }
                if let_go {
                    control_button(&mut app, pad, device, Control::Use, true);
                    app.update();
                    assert!(app.world().resource::<PlayerControl>().trigger, "{device:?}: a new press fires");
                } else {
                    control_button(&mut app, pad, device, Control::Use, false);
                    app.update();
                    assert!(!app.world().resource::<PlayerControl>().trigger, "{device:?}: let go, it stops");
                }
            }
        }
    }

    /// Peer review on #9076: a Use pressed to mark while the mode chooses targets, still held
    /// when the mode ends another way (V), fires no shot; a trigger held from before the
    /// mode, with no mark press, is still carried through and fires when it ends (#9034).
    #[test]
    fn a_mark_press_held_through_the_mode_s_end_fires_nothing() {
        use crate::{bindings::{Bindings, Control, InputDevice}, pad::device::tests::{control_button, playing_app}};
        use bevy::ecs::system::RunSystemOnce;
        for device in [InputDevice::KeyboardMouse, InputDevice::Controller] {
            for style in [VatsStyle::Classic, VatsStyle::DeadEye] {
                for held_before in [false, true] {
                    let (mut app, pad) = playing_app(device);
                    app.world_mut().resource_mut::<Bindings>().automatic_input_switching = false;
                    app.insert_resource(VatsMode::default())
                        .init_resource::<ControlLocks>()
                        .init_resource::<MoveIntent>()
                        .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                        .add_message::<PlaySound>()
                        .add_message::<LoopSound>()
                        .add_message::<ActorFire>()
                        .add_systems(Update, read_keys.after(crate::control::read_controls));
                    app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
                    if held_before {
                        // Firing before the mode: the trigger is down when it starts.
                        control_button(&mut app, pad, device, Control::Use, true);
                        app.update();
                        assert!(app.world().resource::<PlayerControl>().trigger, "{device:?} {style:?}: firing before the mode");
                    }
                    app.insert_resource(VatsMode { phase: Phase::Marking, style, ..default() });
                    if !held_before {
                        // The mark press, held.
                        control_button(&mut app, pad, device, Control::Use, true);
                    }
                    for _ in 0..3 {
                        app.update();
                        assert!(!app.world().resource::<PlayerControl>().trigger, "{device:?} {style:?} held_before={held_before}: the mode has Use");
                    }
                    app.world_mut().run_system_once(|mut v: ResMut<VatsMode>, mut s: Sounds| end(&mut v, "V pressed", &mut s)).unwrap();
                    for frame in 0..3 {
                        app.update();
                        assert_eq!(app.world().resource::<PlayerControl>().trigger, held_before, "{device:?} {style:?} held_before={held_before} frame {frame}");
                    }
                }
            }
        }
    }

    #[test]
    fn classic_exit_holds_aim_guard_for_remainder_of_exit_frame_only() {
        use crate::{bindings::InputDevice, pad::device::tests::playing_app};
        use bevy::ecs::system::RunSystemOnce;
        let (mut app, _) = playing_app(InputDevice::KeyboardMouse);
        app.insert_resource(VatsMode::for_test_classic(Phase::Firing, None))
            .init_resource::<ControlLocks>()
            .init_resource::<MoveIntent>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, read_keys.after(crate::control::read_controls));
        // Ending Classic playback sets classic_exit so classic_holds_aim stays true for the
        // rest of the exit frame, then the next frame's read_keys clears it.
        app.world_mut().run_system_once(|mut v: ResMut<VatsMode>, mut s: Sounds| end(&mut v, "done", &mut s)).unwrap();
        assert!(!app.world().resource::<VatsMode>().classic_firing());
        assert!(app.world().resource::<VatsMode>().classic_holds_aim());
        app.update();
        assert!(!app.world().resource::<VatsMode>().classic_holds_aim());

        // Ending Dead Eye playback or Classic marking does not set classic_exit.
        *app.world_mut().resource_mut::<VatsMode>() = VatsMode::for_test_dead_eye(Phase::Firing);
        app.world_mut().run_system_once(|mut v: ResMut<VatsMode>, mut s: Sounds| end(&mut v, "done", &mut s)).unwrap();
        assert!(!app.world().resource::<VatsMode>().classic_holds_aim());
        *app.world_mut().resource_mut::<VatsMode>() = VatsMode::for_test_classic(Phase::Marking, None);
        app.world_mut().run_system_once(|mut v: ResMut<VatsMode>, mut s: Sounds| end(&mut v, "cancel", &mut s)).unwrap();
        assert!(!app.world().resource::<VatsMode>().classic_holds_aim());
    }

    #[test]
    fn early_mark_kill_keeps_watched_shot_exposed_when_later_marks_are_dropped() {
        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);
        let mut script = ScriptState::over_no_plugins();
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        let player = Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        let parts = ActorParts::default();
        let gun = InHand { id: WEAPON, reach: REACH, style: AttackStyle::Single, melee_reach: 75.0, sight_fov: 0.0, skill: 50.0, hit: HitTuning::default(), special: None };
        let mut v = VatsMode {
            phase: Phase::Firing,
            style: VatsStyle::DeadEye,
            queue: MarkQueue::new(20.0, 1, 100),
            weapon: Some(gun),
            run: Some(Run::Volley(Volley::new(3, SHOT_INTERVAL, AFTER_LAST))),
            ..Default::default()
        };
        for _ in 0..3 {
            v.queue.push(TARGET, None, f32::INFINITY).unwrap();
            v.spots.push(Spot { point: [200.0, 0.0, 60.0], ..Default::default() });
        }
        // Mark 1 fires while TARGET is alive.
        let Some(VolleyEvent::Shot { mark: 0, round: 0 }) = v.run.as_mut().and_then(|r| match r {
            Run::Volley(vo) => vo.step(0.0),
            _ => None,
        }) else {
            panic!("expected first mark to fire");
        };
        v.spots[0].landed = Some(true);
        start_mark(&mut v, 0, Some(&mut script), &mut sim);
        assert_eq!(v.started, 1);

        // TARGET dies on mark 1; drop_dead_marks skips marks 2 and 3 without advancing `v.started`.
        script.rt.as_mut().unwrap().game.extra.entry(TARGET).or_default().dead = true;
        drop_dead_marks(&mut v, &Combat::from_forms(Default::default()), Some(&script), &sim, None, &parts);
        assert_eq!(v.started, 1, "dropped marks do not advance started");
        assert!(v.kill_end.is_some());
        assert!(v.run.as_ref().is_some_and(Run::all_fired));

        // Mark 1 remains exposed through watched_shots so kill_cam still watches TARGET.
        let watched = v.watched_shots(&player);
        assert_eq!(watched.len(), 1);
        assert_eq!(watched[0].0, 1);
        assert_eq!(watched[0].1.target, TARGET);
        assert_eq!(watched[0].1.weapon, WEAPON);
        assert!(watched[0].1.success);
    }

    #[test]
    fn vats_stays_firing_during_kill_cam_and_ends_immediately_when_it_finishes() {
        use crate::kill_cam::KillCam;
        use std::time::Duration;

        const WEAPON: FormId = FormId(0x600);
        const TARGET: FormId = FormId(0x500);

        let mut script = ScriptState::over_no_plugins();
        script
            .rt
            .as_mut()
            .unwrap()
            .game
            .run_source(
                r#"SetEventHandler "ITR:OnVATSLeave" (Begin Function {int kills}
PrintC "leave %g" kills
End)"#,
                Default::default(),
            )
            .unwrap();
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        let mut volley = Volley::new(1, SHOT_INTERVAL, AFTER_LAST);
        let _ = volley.step(0.0); // mark 0 fired, volley now waiting AFTER_LAST -> Done
        assert!(volley.all_fired());

        let gun = InHand { id: WEAPON, reach: REACH, style: AttackStyle::Single, melee_reach: 75.0, sight_fov: 0.0, skill: 50.0, hit: HitTuning::default(), special: None };
        let mut vats = VatsMode {
            phase: Phase::Firing,
            style: VatsStyle::Classic,
            queue: MarkQueue::new(20.0, 1, 100),
            weapon: Some(gun),
            run: Some(Run::Volley(volley)),
            started: 1,
            fired: 1,
            shooting: Some(0),
            kills_at_fire: Some(0.0),
            ..Default::default()
        };
        vats.queue.push(TARGET, None, f32::INFINITY).unwrap();
        vats.spots.push(Spot { point: [200.0, 0.0, 60.0], landed: Some(true), watch_serial: 1, ..Default::default() });

        let mut combat = Combat::from_forms(fnv_combat::CombatForms::default());
        combat.rules.vats_classic.player_damage_mult = 0.75;

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .insert_resource(KillCam::test_with_kill_show())
            .insert_resource(vats)
            .insert_resource(combat)
            .init_resource::<WeaponAnim>()
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);

        // Advance well past AFTER_LAST (0.3 s) and AFTER_KILL (2 s) while Kind::Kill plays.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_secs(5));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs(5));
        app.update();

        {
            let v = app.world().resource::<VatsMode>();
            assert_eq!(v.phase, Phase::Firing, "VATS must stay active while Kind::Kill plays");
            assert!(v.playing_back());
            assert!(v.left_at.is_none(), "end() must not run mid-kill-cam");
            let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert_eq!(game.vats.mode, fnv_game::vats::MODE_PLAYBACK, "GetVATSMode stays in playback");
            assert_eq!(game.vats.player_damage_mult, Some(0.75), "fVATSPlayerDamageMult stays active");
            assert!(game.console_out.is_empty(), "ITR:OnVATSLeave waits until the kill camera ends");
        }

        // Even with kill_end stamped right at t = 5.0 s (only 16 ms before the next frame,
        // far below AFTER_KILL = 2 s and AFTER_LAST = 0.3 s), ending Kind::Kill exits VATS
        // on the very next frame without any extra delay.
        app.world_mut().resource_mut::<VatsMode>().kill_end = Some(5.0);
        app.world_mut().resource_mut::<KillCam>().clear_test_show();
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(16));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(16));
        app.update();

        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.phase, Phase::Off, "VATS ends immediately once Kind::Kill finishes");
        assert!(!v.playing_back());
        assert!(v.left_at.is_some());
        let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        assert_eq!(game.vats.mode, fnv_game::vats::MODE_OFF);
        assert_eq!(game.vats.player_damage_mult, None);
        assert_eq!(game.console_out, vec!["leave 0"]);
    }

    #[test]
    fn vats_pauses_next_living_mark_during_kill_cam_then_resumes_after() {
        use crate::kill_cam::KillCam;
        use std::time::Duration;

        const ENEMY_A: FormId = FormId(0x500);
        const ENEMY_B: FormId = FormId(0x501);

        let mut script = ScriptState::over_no_plugins();
        script.rt.as_mut().unwrap().game.extra.entry(ENEMY_A).or_default().dead = true;
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };

        // 2 marks: mark 0 on ENEMY_A already fired (killed ENEMY_A); mark 1 on living ENEMY_B queued next.
        let mut volley = Volley::new(2, SHOT_INTERVAL, AFTER_LAST);
        let _ = volley.step(0.0);
        assert!(!volley.all_fired());

        let mut vats = VatsMode {
            phase: Phase::Firing,
            style: VatsStyle::DeadEye,
            queue: MarkQueue::new(20.0, 1, 100),
            run: Some(Run::Volley(volley)),
            started: 1,
            fired: 1,
            shooting: Some(0),
            ..Default::default()
        };
        vats.queue.push(ENEMY_A, None, f32::INFINITY).unwrap();
        vats.spots.push(Spot { point: [200.0, 0.0, 60.0], landed: Some(true), watch_serial: 1, ..Default::default() });
        vats.queue.push(ENEMY_B, None, f32::INFINITY).unwrap();
        vats.spots.push(Spot { point: [300.0, 0.0, 60.0], chance: 95.0, ..Default::default() });

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::DeadEye)
            .init_resource::<VatsSlowdown>()
            .insert_resource(KillCam::test_with_kill_show())
            .insert_resource(vats)
            .insert_resource(Combat::from_forms(fnv_combat::CombatForms::default()))
            .init_resource::<WeaponAnim>()
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);

        // While ENEMY_A's kill cam plays, mark 1 on ENEMY_B must wait.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_secs(2));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs(2));
        app.update();
        {
            let v = app.world().resource::<VatsMode>();
            assert_eq!(v.phase, Phase::Firing);
            assert_eq!(v.started, 1, "mark 2 must not fire while mark 1's kill camera plays");
        }

        // Once ENEMY_A's kill cam finishes, VATS resumes and fires mark 1 on living ENEMY_B.
        app.world_mut().resource_mut::<KillCam>().clear_test_show();
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_secs_f32(SHOT_INTERVAL + 0.1));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(SHOT_INTERVAL + 0.1));
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.phase, Phase::Firing, "living mark 2 keeps VATS active after mark 1's kill cam");
        assert_eq!(v.started, 2, "mark 2 fires once mark 1's kill cam finishes");
    }

    #[test]
    fn in_sight_excludes_actors_so_closer_actor_cannot_mask_wall() {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use fnv_phys::{HitVolume, RefPose};

        let wall = CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: layers::STATIC,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents: [10.0, 120.0, 120.0] }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        let eye = [0.0, 0.0, 100.0];

        // Closer actor at x=100, solid wall at x=200, target actor behind wall at x=300.
        let mut phys = PhysState::default();
        phys.world.add_ref(&RefPose { form_id: 0x100, position: [200.0, 0.0, 100.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[wall]);
        phys.world.set_actor_volume(0x501, HitVolume { feet: [100.0, 0.0, 0.0], radius: 25.0, height: 180.0, dead: false });
        phys.world.set_actor_volume(0x502, HitVolume { feet: [300.0, 0.0, 0.0], radius: 25.0, height: 180.0, dead: false });
        phys.world.update_queries();

        assert!(in_sight(&mut phys, eye, [100.0, 0.0, 100.0]), "actor in front of the wall is visible");
        assert!(!in_sight(&mut phys, eye, [300.0, 0.0, 100.0]), "closer actor must not mask the wall hiding the rear target");
        assert!(!actor_in_sight(&mut phys, eye, 0x502, [300.0, 0.0, 100.0]), "actor behind wall must not be in sight");

        // Without the wall, the closer actor remains transparent so the rear actor is visible.
        let mut open = PhysState::default();
        open.world.set_actor_volume(0x501, HitVolume { feet: [100.0, 0.0, 0.0], radius: 25.0, height: 180.0, dead: false });
        open.world.set_actor_volume(0x502, HitVolume { feet: [300.0, 0.0, 0.0], radius: 25.0, height: 180.0, dead: false });
        open.world.update_queries();
        assert!(in_sight(&mut open, eye, [300.0, 0.0, 100.0]), "another actor alone does not occlude LOS");
    }

    #[test]
    fn partial_burst_magazine_enters_queues_and_fires_short_volley() {
        use crate::sim::test_world;
        use bevy::ecs::system::RunSystemOnce;
        use std::time::Duration;

        const GUN: FormId = FormId(0x610);
        const AMMO: FormId = FormId(0x611);
        const PROJ: FormId = FormId(0x612);
        const TARGET: FormId = FormId(0x510);

        let mut weapon = test_world::item_base(GUN.0);
        weapon.sig = *b"WEAP";
        if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
            item.kind = fnv_sim::forms::ItemKind::Weapon;
            item.health = Some(100);
        }
        let mut ammo = test_world::item_base(AMMO.0);
        ammo.sig = *b"AMMO";
        if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
            item.kind = fnv_sim::forms::ItemKind::Ammo;
        }
        let mut sim = test_world::sim(vec![weapon, ammo], Vec::new());
        sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
        sim.world.add_item(FormId::PLAYER_REF, AMMO, 4).unwrap();
        sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 100.0).unwrap();
        });

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            GUN,
            fnv_combat::data::WeaponStats {
                edid: Some("TestCarbine".into()),
                health: 100,
                clip_size: 24,
                ammo_use: 1,
                automatic: true,
                fire_rate: 12.0, // burst_shots(12.0) == 5
                anim_type: Some("Rifle - Automatic (2 Hand)".into()),
                ammo: Some(AMMO),
                projectile: Some(PROJ),
                projectile_count: 1,
                action_points: Some(20.0),
                ..Default::default()
            },
        );
        forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats { clip_rounds: 1, ..Default::default() });
        forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::DeadEye)
            .init_resource::<VatsSlowdown>()
            .init_resource::<VatsMode>()
            .insert_resource(Combat::from_forms(forms))
            .insert_resource(WeaponAnim { ready: true, ..Default::default() })
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);

        app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();
        assert_eq!(app.world().resource::<Combat>().vats_weapon(app.world().resource::<SimState>(), -686.7).unwrap().rounds, 4);

        // Entering VATS with 4 rounds in a 5-round burst weapon must succeed.
        app.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app.update();
        {
            let mut v = app.world_mut().resource_mut::<VatsMode>();
            assert_eq!(v.phase, Phase::Marking, "4 rounds in a 5-round burst weapon must enter VATS");
            assert_eq!(v.queue.next_shots(), 4);
            assert_eq!(v.queue.push(TARGET, None, 100.0), Ok(1));
            assert_eq!(v.queue.marks()[0].shots, 4);
            assert_eq!(v.queue.rounds_needed(), 4);
            assert_eq!(v.queue.push(TARGET, None, 100.0), Err(Refusal::Rounds));
            v.spots.push(Spot { point: [200.0, 0.0, 100.0], chance: 95.0, ..Default::default() });
            v.keys.accept = true;
        }
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Firing);

        for _ in 0..12 {
            app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(100));
            app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(100));
            app.update();
        }
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.phase, Phase::Off, "short burst volley completes cleanly");
        assert_eq!(v.stats.shots, 4, "partial burst must fire exactly 4 rounds, not 5");
    }

    #[test]
    fn cheaper_melee_special_attack_allows_classic_entry_and_special_queue() {
        use crate::sim::test_world;
        use bevy::ecs::system::RunSystemOnce;
        use fnv_phys::HitVolume;

        const MACHETE: FormId = FormId(0x620);
        const ACTOR_BASE: FormId = FormId(0x621);
        const TARGET: u32 = 0x520;

        let mut weapon = test_world::item_base(MACHETE.0);
        weapon.sig = *b"WEAP";
        if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
            item.kind = fnv_sim::forms::ItemKind::Weapon;
            item.health = Some(100);
        }
        let mut actor = test_world::item_base(ACTOR_BASE.0);
        actor.sig = *b"NPC_";
        actor.data = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
        let mut target_ref = test_world::placed(TARGET, ACTOR_BASE.0);
        target_ref.sig = *b"ACHR";
        let mut sim = test_world::sim(vec![weapon, actor], vec![target_ref]);
        sim.world.add_item(FormId::PLAYER_REF, MACHETE, 1).unwrap();
        sim.world.equip(FormId::PLAYER_REF, MACHETE).unwrap();

        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            // 17 AP: below the 20 AP normal swing, above the 16 AP special attack.
            fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 17.0).unwrap();
        });

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            MACHETE,
            fnv_combat::data::WeaponStats {
                edid: Some("TestMachete".into()),
                health: 100,
                anim_type: Some("Melee (1 Hand)".into()),
                action_points: Some(20.0),
                reach: 1.0,
                vats_special: SpecialAttack::from_fields(None, 0.0, 0.7, 16.0),
                ..Default::default()
            },
        );

        let mut phys = PhysState::default();
        phys.world.set_actor_volume(TARGET, HitVolume { feet: [100.0, 0.0, 0.0], radius: 20.0, height: 160.0, dead: false });
        phys.world.update_queries();

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<VatsMode>()
            .insert_resource(Combat::from_forms(forms))
            .insert_resource(WeaponAnim { ready: true, ..Default::default() })
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(phys)
            .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);

        app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();
        app.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Marking, "17 AP must enter Classic VATS for a 16 AP special attack");

        // Normal 20 AP attack is still refused.
        app.world_mut().resource_mut::<VatsMode>().keys.mark = true;
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().queue.len(), 0);

        // 16 AP special attack queues cleanly.
        app.world_mut().resource_mut::<VatsMode>().keys.special = true;
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.queue.len(), 1);
        assert_eq!(v.reserved(), 16.0);
        assert!(v.spots[0].special);
    }

    #[test]
    fn holstered_classic_vats_checks_targets_before_drawing_and_preserves_entry_ap_on_refusal() {
        use crate::{bindings::InputDevice, pad::device::tests::{control_button, playing_app}, sim::test_world};
        use bevy::ecs::system::RunSystemOnce;
        use fnv_phys::HitVolume;

        const GUN: FormId = FormId(0x630);
        const AMMO: FormId = FormId(0x631);
        const PROJ: FormId = FormId(0x632);
        const ACTOR_BASE: FormId = FormId(0x633);
        const TARGET: u32 = 0x530;

        let mut weapon = test_world::item_base(GUN.0);
        weapon.sig = *b"WEAP";
        if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
            item.kind = fnv_sim::forms::ItemKind::Weapon;
            item.health = Some(100);
        }
        let mut ammo = test_world::item_base(AMMO.0);
        ammo.sig = *b"AMMO";
        if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
            item.kind = fnv_sim::forms::ItemKind::Ammo;
        }
        let mut actor = test_world::item_base(ACTOR_BASE.0);
        actor.sig = *b"NPC_";
        actor.data = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
        let mut target_ref = test_world::placed(TARGET, ACTOR_BASE.0);
        target_ref.sig = *b"ACHR";
        let mut sim = test_world::sim(vec![weapon, ammo, actor], vec![target_ref]);
        sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
        sim.world.add_item(FormId::PLAYER_REF, AMMO, 12).unwrap();
        sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

        let mut script = ScriptState::over_no_plugins();
        script.rt.as_mut().unwrap().game.tweaks.vats_entry_ap = 10.0;
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 100.0).unwrap();
        });

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            GUN,
            fnv_combat::data::WeaponStats {
                edid: Some("TestPistol".into()),
                health: 100,
                clip_size: 6,
                ammo_use: 1,
                anim_type: Some("Pistol - Ballistic (1 Hand)".into()),
                ammo: Some(AMMO),
                projectile: Some(PROJ),
                projectile_count: 1,
                action_points: Some(20.0),
                ..Default::default()
            },
        );
        forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats { clip_rounds: 1, ..Default::default() });
        forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });

        let (mut app, pad) = playing_app(InputDevice::KeyboardMouse);
        app.insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<VatsMode>()
            .insert_resource(Combat::from_forms(forms))
            .insert_resource(WeaponAnim { ready: false, ..Default::default() })
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .init_resource::<PhysState>()
            .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .init_resource::<ControlLocks>()
            .init_resource::<MoveIntent>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, (read_keys, update).chain().after(crate::control::read_controls));
        app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();

        let current_ap = |app: &mut App| -> f32 {
            app.world_mut()
                .run_system_once(|mut sc: ResMut<ScriptState>, mut s: ResMut<SimState>| player_ap(Some(&mut sc), &mut s).unwrap().0)
                .unwrap()
        };

        // 1. Holstered, no target: pressing V refuses without drawing or deducting entry AP.
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, true);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Off);
        assert!(!app.world().resource::<PlayerControl>().weapon_out, "must not draw weapon with no target in sight");
        assert!(!app.world().resource::<VatsMode>().drew_weapon);
        assert_eq!(app.world().resource::<VatsMode>().stats.refused, 1);
        assert_eq!(current_ap(&mut app), 100.0, "no entry AP spent on refusal");

        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, false);
        app.update();

        // 2. Holstered with target in sight: V confirms target, then next frame draws weapon.
        {
            let mut phys = app.world_mut().resource_mut::<PhysState>();
            phys.world.set_actor_volume(TARGET, HitVolume { feet: [200.0, 0.0, 0.0], radius: 20.0, height: 160.0, dead: false });
            phys.world.update_queries();
        }
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, true);
        app.update();
        assert!(app.world().resource::<VatsMode>().draw_weapon, "target confirmed: draw requested");
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, false);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Drawing);
        assert!(app.world().resource::<PlayerControl>().weapon_out);
        assert!(app.world().resource::<VatsMode>().drew_weapon);

        // 3. Target vanishes before draw finishes: classic_enter refuses without deducting
        // entry AP and clears drew_weapon cleanly into put_away.
        {
            let mut phys = app.world_mut().resource_mut::<PhysState>();
            phys.world.remove_actor_volume(TARGET);
            phys.world.update_queries();
        }
        app.world_mut().resource_mut::<WeaponAnim>().ready = true;
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.phase, Phase::Off);
        assert!(!v.drew_weapon, "drew_weapon must be cleared on refused classic_enter");
        assert!(v.put_away, "put_away records the unholster for the tweak");
        assert_eq!(v.stats.entered, 0);
        assert_eq!(current_ap(&mut app), 100.0, "deferred entry AP must not be deducted when classic_enter refuses");
    }

    /// The classic style with a 20 AP gun, 100 AP and two actors in front of the player, each
    /// with `body`'s parts: a part's data and its capsule (its offset to the side, its lowest
    /// and highest point, its radius).
    fn classic_two_targets(body: Vec<(fnv_combat::data::BodyPart, f32, f32, f32, f32)>) -> App {
        use crate::{hitvol::{PartSegment, PosedParts}, sim::test_world};
        use bevy::ecs::system::RunSystemOnce;
        use fnv_combat::data::BodyPartData;
        use fnv_phys::{HitVolume, PartCapsule};

        const GUN: FormId = FormId(0x640);
        const AMMO: FormId = FormId(0x641);
        const PROJ: FormId = FormId(0x642);
        const BPTD: FormId = FormId(0x643);
        const ACTOR_BASE: FormId = FormId(0x644);
        const A: u32 = 0x541;
        const B: u32 = 0x542;

        let mut weapon = test_world::item_base(GUN.0);
        weapon.sig = *b"WEAP";
        if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
            item.kind = fnv_sim::forms::ItemKind::Weapon;
            item.health = Some(100);
        }
        let mut ammo = test_world::item_base(AMMO.0);
        ammo.sig = *b"AMMO";
        if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
            item.kind = fnv_sim::forms::ItemKind::Ammo;
        }
        let mut actor = test_world::item_base(ACTOR_BASE.0);
        actor.sig = *b"NPC_";
        actor.name = Some("Raider".into());
        actor.data = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
        let refs: Vec<_> = [A, B].into_iter().map(|id| { let mut r = test_world::placed(id, ACTOR_BASE.0); r.sig = *b"ACHR"; r }).collect();
        let mut sim = test_world::sim(vec![weapon, ammo, actor], refs);
        sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
        sim.world.add_item(FormId::PLAYER_REF, AMMO, 12).unwrap();
        sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 100.0).unwrap();
        });

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            GUN,
            fnv_combat::data::WeaponStats {
                edid: Some("TestRifle".into()),
                health: 100,
                clip_size: 12,
                ammo_use: 1,
                anim_type: Some("Rifle - Ballistic (2 Hand)".into()),
                ammo: Some(AMMO),
                projectile: Some(PROJ),
                projectile_count: 1,
                action_points: Some(20.0),
                ..Default::default()
            },
        );
        forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats { clip_rounds: 1, ..Default::default() });
        forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });
        forms.body_parts.insert(
            BPTD,
            BodyPartData {
                edid: None,
                model: None,
                parts: body.iter().map(|b| b.0.clone()).collect(),
                ragdoll: None,
            },
        );

        let mut phys = PhysState::default();
        let mut parts = ActorParts::default();
        for (id, y) in [(A, -20.0), (B, 40.0)] {
            let vol = HitVolume { feet: [250.0, y, 0.0], radius: 20.0, height: 160.0, dead: false };
            let caps: Vec<_> = body
                .iter()
                .enumerate()
                .map(|(i, &(_, side, low, high, radius))| PartCapsule { part: i as u8, a: [250.0, y + side, low], b: [250.0, y + side, high], radius })
                .collect();
            phys.world.set_actor_parts(id, vol, &caps);
            parts.by_ref.insert(
                id,
                PosedParts {
                    data: BPTD,
                    weapon: None,
                    segments: caps
                        .iter()
                        .map(|c| PartSegment { part: c.part, limb: fnv_combat::data::Limb::Torso, a: c.a, b: c.b, radius: None, fitted: false })
                        .collect(),
                },
            );
        }
        phys.world.update_queries();

        let mut combat = Combat::from_forms(forms);
        combat.vats_cone = Some(3.0);

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<VatsMode>()
            .insert_resource(combat)
            .insert_resource(WeaponAnim { ready: true, ..Default::default() })
            .insert_resource(parts)
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(phys)
            .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);
        app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();
        app
    }

    fn limb(name: &str, actor_value: &str, to_hit_chance: u32) -> fnv_combat::data::BodyPart {
        fnv_combat::data::BodyPart { name: Some(name.into()), actor_value: Some(actor_value.into()), to_hit_chance, ..Default::default() }
    }

    #[test]
    fn classic_entry_and_target_switch_build_preview_and_select_part_on_same_frame() {
        // Part 0 = Head (low base chance 15), Part 1 = Torso (high base chance 80): best part is index 1, not 0.
        let mut app = classic_two_targets(vec![(limb("Head", "PerceptionCondition", 15), 0.0, 130.0, 145.0, 8.0), (limb("Torso", "EnduranceCondition", 80), 0.0, 75.0, 110.0, 12.0)]);

        // Frame 0 entry: preview, classic_view, classic_header, and highlighted must all be ready immediately with Torso (part 1).
        app.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app.update();
        let first_actor = {
            let v = app.world().resource::<VatsMode>();
            assert_eq!(v.phase, Phase::Marking);
            let actor = v.selected().expect("target selected on frame 0");
            let view = v.classic_view().expect("classic_view ready on frame 0");
            assert_eq!(view.parts.len(), 2);
            assert!(!view.parts[0].selected && view.parts[1].selected, "best part (Torso, index 1) selected immediately on frame 0");
            assert!(v.classic_header().is_some(), "classic_header ready on frame 0");
            assert_eq!(v.highlighted(), Some((actor, Some(1))), "highlighted ready on frame 0");
            actor
        };

        // Frame 1 target switch + same-frame mark: preview rebuilds and best part (1) on the new target is queued on the same frame.
        {
            let mut v = app.world_mut().resource_mut::<VatsMode>();
            v.classic.part = 0; // simulate player having moved to Head on the first target
            v.keys.target_step = 1;
            v.keys.mark = true;
        }
        app.update();
        let v = app.world().resource::<VatsMode>();
        let second_actor = v.selected().expect("second target selected");
        assert_ne!(second_actor, first_actor);
        assert_eq!(v.preview.target, Some(ClassicTarget::Actor(second_actor)), "preview rebuilt on switch frame");
        assert_eq!(v.highlighted(), Some((second_actor, Some(1))), "new target's best part selected on switch frame");
        assert_eq!(v.queue.len(), 1);
        assert_eq!(v.queue.marks()[0].target, FormId(second_actor));
        assert_eq!(v.queue.marks()[0].part, Some(1), "same-frame queue must use the new target's best part");
    }

    #[test]
    fn a_choice_is_aimed_at_the_part_pointed_at_then_the_one_before_then_the_nearest_in_sight() {
        let legs = [(3, 90.0, false), (4, 120.0, true), (5, 100.0, true)];
        assert_eq!(aim_part(&legs, Some(3), Some(4)), Some(3), "under the crosshair");
        assert_eq!(aim_part(&legs, Some(9), Some(4)), Some(4), "the crosshair on another choice: as before");
        assert_eq!(aim_part(&legs, None, Some(3)), Some(5), "the one before is out of sight");
        assert_eq!(aim_part(&legs, None, None), Some(5));
        assert_eq!(aim_part(&legs[..1], None, None), Some(3), "none in sight");
        assert_eq!(aim_part(&[], None, None), None);
    }

    #[test]
    fn a_classic_choice_goes_to_its_lowest_type() {
        // Neither the nearest nor the first: the order of the list says nothing.
        assert_eq!(fixed_part(&[(3, 9, false), (4, 8, false), (5, 4, false)]), Some(5), "the last");
        assert_eq!(fixed_part(&[(3, 9, false), (4, 7, false), (5, 8, false)]), Some(4), "in the middle");
        assert_eq!(fixed_part(&[(3, 9, false), (4, 7, true), (5, 8, false)]), Some(5), "the lowest is hidden");
        assert_eq!(fixed_part(&[(3, 9, true), (4, 7, true)]), Some(4), "all are");
        assert_eq!(fixed_part(&[(3, -1, false), (4, 12, false)]), Some(4), "no type comes last");
        assert_eq!(fixed_part(&[(3, 7, false), (4, 7, false)]), Some(3));
        assert_eq!(fixed_part(&[]), None);
    }

    #[test]
    fn classic_attacks_go_to_the_choices_lowest_type_that_is_there() {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use fnv_phys::RefPose;
        // A made-up creature: a body and three legs of one side, the lowest type neither the
        // first in the list, nor the last, nor the nearest.
        let leg = |kind: &str, side: f32| {
            let mut l = limb("Left Legs", "LeftMobilityCondition", 60);
            l.part_type = Some(kind.into());
            (l, side, 20.0, 50.0, 6.0)
        };
        let mut app = classic_two_targets(vec![(limb("Body", "EnduranceCondition", 80), 0.0, 75.0, 110.0, 12.0), leg("Left Leg 2", 0.0), leg("Left Arm 2", -70.0), leg("Left Leg 1", 70.0)]);
        // The world's box between the eye and leg `q`, so wide to each side.
        fn block(app: &mut App, id: u32, actor: u32, q: u8, half: f32) {
            let object = CollisionObject {
                node: None,
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Static,
                layer: layers::STATIC,
                mass: 0.0,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Box { half_extents: [2.0, half, 100.0] }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            };
            let mut phys = app.world_mut().resource_mut::<PhysState>();
            let at = phys.world.actor_part_center(actor, q).unwrap();
            phys.world.add_ref(&RefPose { form_id: id, position: [at[0] * 0.9, at[1] * 0.9, 60.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[object]);
            phys.world.update_queries();
        }
        // The legs' part and chance, worked out anew.
        fn legs(app: &mut App) -> (Option<u8>, f32) {
            app.world_mut().resource_mut::<VatsMode>().preview.built_at = -1.0e9;
            app.update();
            let v = app.world().resource::<VatsMode>();
            let p = v.preview.parts.iter().find(|p| p.spot.part == "Left Legs").unwrap();
            (p.part, p.spot.chance)
        }
        app.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app.update();
        let actor = app.world().resource::<VatsMode>().selected().unwrap();
        let (part, open) = legs(&mut app);
        assert_eq!(part, Some(2));
        assert!(open > 0.0);

        // A post in the line of fire changes neither the part nor the chance, queued or not.
        block(&mut app, 0x100, actor, 2, 3.0);
        assert_eq!(legs(&mut app), (Some(2), open));
        app.world_mut().resource_mut::<VatsMode>().classic.part = 1;
        app.update();
        for _ in 0..2 {
            app.world_mut().resource_mut::<VatsMode>().keys.mark = true;
            app.update();
        }
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.queue.marks().iter().map(|m| m.part).collect::<Vec<_>>(), [Some(2), Some(2)], "two attacks, the same leg");
        assert!(v.spots.iter().all(|s| s.chance > 0.0));

        // Wholly hidden, it leaves the attack to the next type.
        block(&mut app, 0x101, actor, 2, 32.0);
        let (part, chance) = legs(&mut app);
        assert_eq!(part, Some(3));
        assert!(chance > 0.0);

        // Gone, a part is no part of the choice; all gone, the choice is.
        let lose = |app: &mut App, location: i32| {
            app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(FormId(actor)).or_default().limbs_gone.insert(location, false);
        };
        lose(&mut app, 7);
        assert_eq!(legs(&mut app).0, Some(1));
        assert_eq!(app.world().resource::<VatsMode>().preview.parts[1].group, [1, 2]);
        lose(&mut app, 8);
        lose(&mut app, 4);
        app.world_mut().resource_mut::<VatsMode>().preview.built_at = -1.0e9;
        app.update();
        assert!(app.world().resource::<VatsMode>().preview.parts.iter().all(|p| p.spot.part != "Left Legs"));
        // And the attacks queued on it are dropped as they are played.
        app.world_mut().resource_mut::<VatsMode>().keys.accept = true;
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().resource::<VatsMode>().kill_end.is_some() || app.world().resource::<VatsMode>().phase == Phase::Off);
    }

    #[test]
    fn the_parts_of_one_limb_condition_are_one_choice() {
        use bevy::ecs::system::RunSystemOnce;
        // A made-up creature: a body, three legs of one side, one of the other.
        let leg = |side: f32| (limb("Left Legs", "LeftMobilityCondition", 40), side, 20.0, 50.0, 6.0);
        let mut app = classic_two_targets(vec![
            (limb("Body", "EnduranceCondition", 80), 0.0, 75.0, 110.0, 12.0),
            leg(-14.0),
            (limb("Right Legs", "RightMobilityCondition", 40), 14.0, 20.0, 50.0, 6.0),
            leg(-5.0),
            leg(3.0),
        ]);
        app.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app.update();
        let actor = {
            let v = app.world().resource::<VatsMode>();
            let view = v.classic_view().unwrap();
            assert_eq!(view.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Body", "Left Legs", "Right Legs"], "one box and name each");
            assert_eq!(v.preview.parts[1].group, [1, 3, 4]);
            v.selected().unwrap()
        };
        assert_eq!(app.world().resource::<VatsMode>().lit_parts(), Some((actor, Some(vec![0]))));

        // The legs picked: all three are lit, and the attack is queued on one of them.
        app.world_mut().resource_mut::<VatsMode>().keys.part_step = 1;
        app.update();
        app.world_mut().resource_mut::<VatsMode>().keys.mark = true;
        app.update();
        let aimed = {
            let v = app.world().resource::<VatsMode>();
            assert_eq!(v.lit_parts(), Some((actor, Some(vec![1, 3, 4]))));
            assert_eq!(v.queue.len(), 1);
            v.queue.marks()[0].part.unwrap()
        };
        assert!([1, 3, 4].contains(&aimed));

        // Aimed at another leg meanwhile, the next one still counts as on the same choice.
        let other = if aimed == 3 { 4 } else { 3 };
        app.world_mut().resource_mut::<VatsMode>().preview.parts[1].part = Some(other);
        app.world_mut().resource_mut::<VatsMode>().keys.mark = true;
        app.update();
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.queue.marks().iter().map(|m| m.part).collect::<Vec<_>>(), [Some(aimed), Some(other)]);
        assert_eq!(v.spots.iter().map(|s| s.earlier).collect::<Vec<_>>(), [0, 1]);
        assert_eq!(v.preview.parts.iter().map(|p| p.queued).collect::<Vec<_>>(), [0, 2, 0], "both count on the one box");

        // Mark and Fire draws one label for the two of them.
        let mut v = app.world_mut().resource_mut::<VatsMode>();
        v.style = VatsStyle::DeadEye;
        assert_eq!(v.drawn().len(), 1);
        app.world_mut().run_system_once(|mut v: ResMut<VatsMode>, mut s: Sounds| end(&mut v, "done", &mut s)).unwrap();
    }

    #[test]
    fn each_step_plays_the_sound_the_original_plays() {
        use bevy::ecs::system::RunSystemOnce;
        const NAMES: [&str; 8] = ["UIVATSEnter", "UIVATSMove", "UIVATSSelectTargetPart", "UIVATSSelectTarget", "UIVATSInsufficientAP", "UIVATSReady", "UIVATSExit", "UIMenuCancel"];
        let mut app = classic_two_targets(vec![(limb("Head", "PerceptionCondition", 15), 0.0, 130.0, 145.0, 8.0), (limb("Torso", "EnduranceCondition", 80), 0.0, 75.0, 110.0, 12.0)]);
        let mut fx = fnv_combat::fx::FxForms::default();
        for (i, name) in NAMES.iter().enumerate() {
            fx.sounds.insert(FormId(0x700 + i as u32), fnv_combat::fx::Sound { edid: Some((*name).into()), ..Default::default() });
        }
        app.insert_resource(Sfx::new(fx));
        // What one frame with these keys plays.
        fn step(app: &mut App, keys: impl FnOnce(&mut Keys)) -> Vec<&'static str> {
            app.world_mut().resource_mut::<Messages<PlaySound>>().clear();
            keys(&mut app.world_mut().resource_mut::<VatsMode>().keys);
            app.update();
            app.world_mut().resource_mut::<Messages<PlaySound>>().drain().map(|p| NAMES[(p.sound.0 - 0x700) as usize]).collect()
        }
        assert_eq!(step(&mut app, |k| k.toggle = true), ["UIVATSEnter"]);
        assert_eq!(step(&mut app, |k| k.part_step = 1), ["UIVATSSelectTargetPart"], "another part");
        assert_eq!(step(&mut app, |k| k.target_step = 1), ["UIVATSSelectTarget"], "another target");
        assert_eq!(step(&mut app, |k| k.mark = true), ["UIVATSMove"], "a mark");
        assert_eq!(step(&mut app, |k| k.unmark = true), ["UIMenuCancel"], "the mark taken back");
        assert_eq!(step(&mut app, |k| k.unmark = true), ["UIVATSExit", "UIMenuCancel"], "left with no mark");
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Off);

        assert_eq!(step(&mut app, |k| k.toggle = true), ["UIVATSEnter"]);
        for _ in 0..5 {
            assert_eq!(step(&mut app, |k| k.mark = true), ["UIVATSMove"]);
        }
        assert_eq!(step(&mut app, |k| k.mark = true), ["UIVATSInsufficientAP"], "100 AP buy five");
        assert_eq!(step(&mut app, |k| k.accept = true)[..2], ["UIVATSReady", "UIVATSExit"], "both as the attacks start");
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Firing);
        app.world_mut().resource_mut::<Messages<PlaySound>>().clear();
        app.world_mut().run_system_once(|mut v: ResMut<VatsMode>, mut s: Sounds| end(&mut v, "all shots fired", &mut s)).unwrap();
        assert!(app.world().resource::<Messages<PlaySound>>().is_empty(), "no second leaving sound when the last shot is out");
    }

    #[test]
    fn classic_firing_ignores_leaving_press_while_dead_eye_keeps_it() {
        use crate::{bindings::InputDevice, pad::device::tests::control_button};

        // Classic Phase::Firing ignores non-menu leaving actions and clears ready_held.
        for ctrl in [Control::Activate, Control::ReadyItem, Control::Jump, Control::CrouchSneak, Control::Hotkey3, Control::Grab] {
            let (mut app, pad) = menu_key_app(InputDevice::KeyboardMouse, VatsMode::for_test_classic(Phase::Firing, None));
            app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
            if ctrl == Control::ReadyItem {
                app.world_mut().resource_mut::<PlayerControl>().ready_held = Some(0.1);
            }
            control_button(&mut app, pad, InputDevice::KeyboardMouse, ctrl, true);
            app.update();
            assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Firing, "Classic Firing must ignore {ctrl:?}");
            if ctrl == Control::ReadyItem {
                assert_eq!(app.world().resource::<PlayerControl>().ready_held, None, "Classic Firing clears ready_held");
            }
        }

        // MenuMode during Classic Phase::Firing is NOT consumed so releasing it opens the Pip-Boy (ending VATS via !playing).
        let (mut app, pad) = menu_key_app(InputDevice::KeyboardMouse, VatsMode::for_test_classic(Phase::Firing, None));
        let (opens, _) = menu_mode_press(&mut app, pad, InputDevice::KeyboardMouse, 1);
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Firing, "read_keys does not cancel Classic Firing on MenuMode");
        assert_eq!(opens, 1, "MenuMode passes through to open the Pip-Boy during Classic Firing");

        // Quick Save ends Classic Phase::Firing when no kill camera is playing,
        // and does not end it while a kill camera is playing.
        let (mut app, pad) = menu_key_app(InputDevice::KeyboardMouse, VatsMode::for_test_classic(Phase::Firing, None));
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::QuickSave, true);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Off, "QuickSave ends Classic Firing without kill cam");

        let (mut app, pad) = menu_key_app(InputDevice::KeyboardMouse, VatsMode::for_test_classic(Phase::Firing, None));
        app.insert_resource(crate::kill_cam::KillCam::test_with_kill_show());
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::QuickSave, true);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Firing, "QuickSave does not cut VATS off mid-kill-cam");

        // Dead Eye Phase::Firing keeps its existing leaving_press behavior.
        let (mut app, pad) = menu_key_app(InputDevice::KeyboardMouse, VatsMode::for_test_dead_eye(Phase::Firing));
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Activate, true);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Off, "Dead Eye Firing still leaves on Activate");
    }

    #[test]
    fn melee_step_advances_on_player_rate_pace() {
        use crate::kill_cam::KillCam;
        use std::time::Duration;

        // Run both normal playback (kill = false) and kill-camera in-flight swing (kill = true):
        // with player_rate = 4.0 and raw dt = 0.5 s (< SWING_LIMIT 2.0 s), pace = 2.0 s >= SWING_LIMIT
        // completes the swing stage in one frame.
        for kill in [false, true] {
            let mut run = MeleeRun::new(1, MeleeLimits { approach: APPROACH_LIMIT, swing: SWING_LIMIT, after: AFTER_LAST });
            assert_eq!(run.step(0.0, true, false), Some(MeleeAction::Swing(0)));
            assert!(!run.all_fired() && run.approaching().is_none());

            let mut vats = VatsMode {
                phase: Phase::Firing,
                style: VatsStyle::Classic,
                queue: MarkQueue::new(20.0, 1, 10),
                weapon: None,
                run: Some(Run::Melee(run)),
                started: 1,
                fired: 1,
                striking: Some(0),
                ..Default::default()
            };
            vats.queue.push(FormId(0x550), None, f32::INFINITY).unwrap();
            vats.spots.push(Spot { point: [40.0, 0.0, 60.0], ..Default::default() });

            let script = ScriptState::over_no_plugins();
            let (forms, refs) = {
                let g = &script.rt.as_ref().unwrap().game;
                (g.world.forms, g.world.placed)
            };
            let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };

            let mut app = App::new();
            app.init_resource::<Time<Real>>()
                .init_resource::<Time>()
                .insert_resource(State::new(PlayState::Playing))
                .insert_resource(VatsStyle::Classic)
                .init_resource::<VatsSlowdown>()
                .insert_resource(KillCam::test_with_player_scale(kill, 0.25, 4.0))
                .insert_resource(vats)
                .insert_resource(Combat::from_forms(fnv_combat::CombatForms::default()))
                .init_resource::<WeaponAnim>()
                .init_resource::<ActorParts>()
                .insert_resource(sim)
                .insert_resource(script)
                .insert_resource(PhysState::default())
                .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
                .init_resource::<ControlLocks>()
                .init_resource::<HudMessage>()
                .add_message::<PlaySound>()
                .add_message::<LoopSound>()
                .add_message::<ActorFire>()
                .add_systems(Update, update);

            app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(500));
            app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(500));
            app.update();

            let v = app.world().resource::<VatsMode>();
            assert!((v.player_rate() - 4.0).abs() < 1e-4, "kill={kill}: expected player_rate 4.0, got {}", v.player_rate());
            assert!(v.run.as_ref().is_some_and(Run::all_fired), "kill={kill}: melee_step must advance on pace (0.5 * 4.0 = 2.0 >= SWING_LIMIT)");
            assert_eq!(v.phase, Phase::Firing, "kill={kill}: still waiting AFTER_LAST or kill cam");
        }
    }

    #[test]
    fn classic_melee_requests_attack_camera_and_holds_until_shoot_lead() {
        use crate::kill_cam::KillCam;
        use std::time::Duration;

        const BLADE: FormId = FormId(0x660);
        const TARGET: FormId = FormId(0x560);
        const MELEE_PATH: FormId = FormId(0x760);

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            BLADE,
            fnv_combat::data::WeaponStats {
                edid: Some("TestMachete".into()),
                base_damage: 25,
                anim_type: Some("Melee (1 Hand)".into()),
                reach: 1.0,
                action_points: Some(20.0),
                ..Default::default()
            },
        );
        let mut vats = VatsMode {
            phase: Phase::Firing,
            style: VatsStyle::Classic,
            queue: MarkQueue::new(20.0, 1, 10),
            weapon: Some(InHand {
                id: BLADE,
                reach: MELEE_MARK_REACH,
                style: AttackStyle::Melee,
                melee_reach: 75.0,
                sight_fov: 0.0,
                skill: 50.0,
                hit: HitTuning::default(),
                special: None,
            }),
            run: Some(Run::Melee(MeleeRun::new(1, MeleeLimits { approach: APPROACH_LIMIT, swing: SWING_LIMIT, after: AFTER_LAST }))),
            ..Default::default()
        };
        vats.queue.push(TARGET, None, f32::INFINITY).unwrap();
        vats.spots.push(Spot { point: [40.0, 0.0, 60.0], chance: 100.0, ..Default::default() });

        let script = ScriptState::over_no_plugins();
        let (s_forms, refs) = {
            let g = &script.rt.as_ref().unwrap().game;
            (g.world.forms, g.world.placed)
        };
        let sim = SimState { forms: s_forms, refs, world: fnv_sim::World::new(s_forms, refs, Default::default()) };

        let mut combat = Combat::from_forms(forms);
        combat.set_test_weapon(BLADE);

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<KillCam>()
            .insert_resource(vats)
            .insert_resource(combat)
            .init_resource::<WeaponAnim>()
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);

        // Frame 1: classic_cameras requests Shoot for melee mark 0 and holds melee_step.
        app.update();
        {
            let v = app.world().resource::<VatsMode>();
            let (serial, ask) = v.camera_ask().expect("melee mark must request Shoot camera");
            assert_eq!(serial, 1);
            assert_eq!((ask.mark, ask.stage), (0, CamStage::Shoot));
            assert_eq!(v.started, 0, "melee_step must be held before SHOOT_LEAD");
            assert!(!v.attack_out(), "attack_out must stay false while waiting on Shoot lead");
        }

        // KillCam accepts serial 1 and starts playing the Shoot shot.
        {
            let mut cam = app.world_mut().resource_mut::<KillCam>();
            cam.set_test_handled(1);
            cam.set_test_attack();
            cam.set_test_attack_path(1, MELEE_PATH);
        }
        // Before SHOOT_LEAD (0.10 s < 0.25 s): melee_step stays held.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(100));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(50));
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().started, 0, "melee_step stays held during SHOOT_LEAD");

        // Past SHOOT_LEAD (0.30 s >= 0.25 s): released, melee_step swings inside the camera, attack_out stays false while swinging.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(200));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(50));
        app.update();
        {
            let v = app.world().resource::<VatsMode>();
            assert_eq!(v.started, 1, "melee swing starts once SHOOT_LEAD elapses");
            assert!(v.swing_now, "swing_now requested for combat::melee");
            assert!(!v.attack_out(), "attack_out stays false while melee swing is in progress");
        }

        // Complete the swing (advance past SWING_LIMIT) -> attack_out becomes true so Shoot can finish.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(100));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(SWING_LIMIT + 0.1));
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert!(v.run.as_ref().is_some_and(Run::all_fired));
        assert!(v.attack_out(), "attack_out becomes true once the melee swing finishes");
    }

    #[test]
    fn classic_preroll_hit_and_crit_consumed_once_without_double_roll() {
        use crate::kill_cam::KillCam;
        use std::time::Duration;

        const GUN: FormId = FormId(0x661);
        const TARGET: FormId = FormId(0x561);

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            GUN,
            fnv_combat::data::WeaponStats {
                edid: Some("TestPistol".into()),
                base_damage: 20,
                crit_damage: 20,
                crit_mult: 1.0,
                anim_type: Some("Pistol - Ballistic (1 Hand)".into()),
                action_points: Some(20.0),
                ..Default::default()
            },
        );
        let mut vats = VatsMode {
            phase: Phase::Firing,
            style: VatsStyle::Classic,
            queue: MarkQueue::new(20.0, 1, 10),
            weapon: Some(InHand {
                id: GUN,
                reach: REACH,
                style: AttackStyle::Single,
                melee_reach: 0.0,
                sight_fov: 0.0,
                skill: 50.0,
                hit: HitTuning::default(),
                special: None,
            }),
            run: Some(Run::Volley(Volley::new(1, SHOT_INTERVAL, AFTER_LAST))),
            ..Default::default()
        };
        vats.queue.push(TARGET, None, f32::INFINITY).unwrap();
        vats.spots.push(Spot { point: [200.0, 0.0, 100.0], chance: 50.0, ..Default::default() });

        let script = ScriptState::over_no_plugins();
        let (s_forms, refs) = {
            let g = &script.rt.as_ref().unwrap().game;
            (g.world.forms, g.world.placed)
        };
        let sim = SimState { forms: s_forms, refs, world: fnv_sim::World::new(s_forms, refs, Default::default()) };

        let mut combat = Combat::from_forms(forms);
        combat.set_test_weapon(GUN);

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<KillCam>()
            .insert_resource(vats)
            .insert_resource(combat)
            .init_resource::<WeaponAnim>()
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);

        // Frame 1: pre-roll happens once when Shoot is requested; stats not counted until shot leaves.
        app.update();
        let (pre_hit, pre_crit, pre_dismember) = {
            let v = app.world().resource::<VatsMode>();
            let (_, ask) = v.camera_ask().expect("Shoot camera requested");
            let pre_hit = v.spots[0].prerolled_hit.expect("hit pre-rolled");
            let pre_crit = v.spots[0].prerolled_crit.expect("crit pre-rolled");
            let pre_dismember = v.spots[0].prerolled_dismember.expect("dismember pre-rolled");
            assert_eq!(ask.shot.success, pre_hit.1, "CameraAsk shot.success must match pre-rolled hit");
            assert_eq!(v.hits + v.misses, 0, "roll stats must not be counted before firing");
            (pre_hit, pre_crit, pre_dismember)
        };

        // Release Shoot after SHOOT_LEAD -> shoot() consumes exact pre-rolled hit, crit, and dismember without re-rolling.
        {
            let mut cam = app.world_mut().resource_mut::<KillCam>();
            cam.set_test_handled(1);
            cam.set_test_attack();
        }
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(300));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(50));
        app.update();
        let mut v = app.world_mut().resource_mut::<VatsMode>();
        assert_eq!(v.spots[0].landed, Some(pre_hit.1), "shoot() must use the exact pre-rolled hit");
        assert_eq!(v.spots[0].prerolled_hit, None, "pre-rolled hit consumed");
        assert_eq!(v.spots[0].prerolled_crit, None, "pre-rolled crit consumed");
        assert_eq!(v.spots[0].prerolled_dismember, None, "pre-rolled dismember consumed");
        assert_eq!(v.take_shot_crit_roll(), Some(pre_crit), "exact pre-rolled crit roll passed to combat::fire");
        assert_eq!(v.take_dismember_roll(), Some(pre_dismember), "exact pre-rolled dismember roll passed to combat::fire");
        assert_eq!(v.hits + v.misses, 1, "exactly one roll recorded");
        assert_eq!(v.hits == 1, pre_hit.1);
    }

    #[test]
    fn classic_thrown_requests_fly_camera_with_projectile_id() {
        use crate::kill_cam::KillCam;
        use fnv_game::camera_paths::{CameraPathDef, CameraShotDef, ShotAction, ShotActor};
        use std::time::Duration;

        const GRENADE: FormId = FormId(0x662);
        const TARGET: FormId = FormId(0x562);
        const GRENADE_PATH: FormId = FormId(0x762);
        const SHOOT_SHOT: FormId = FormId(0x862);
        const FLY_SHOT: FormId = FormId(0x863);

        let shot_def = |action: ShotAction, loc: ShotActor| CameraShotDef {
            model: None,
            action,
            location: loc,
            target: ShotActor::Target,
            flags: 0,
            time_player: 1.0,
            time_target: 1.0,
            time_global: 0.25,
            max_time: 3.0,
            min_time: 0.5,
            target_pct: 0.0,
            imod: None,
        };
        let script = ScriptState::over_plugins_with(&[], |data| {
            data.camera_shots.insert(SHOOT_SHOT, shot_def(ShotAction::Shoot, ShotActor::Attacker));
            data.camera_shots.insert(FLY_SHOT, shot_def(ShotAction::Fly, ShotActor::Projectile));
            data.camera_paths.insert(
                GRENADE_PATH,
                CameraPathDef { parent: None, previous: None, zoom: 0, shots: vec![SHOOT_SHOT, FLY_SHOT], conditions: Vec::new() },
            );
        });
        let (s_forms, refs) = {
            let g = &script.rt.as_ref().unwrap().game;
            (g.world.forms, g.world.placed)
        };
        let sim = SimState { forms: s_forms, refs, world: fnv_sim::World::new(s_forms, refs, Default::default()) };

        let mut vats = VatsMode {
            phase: Phase::Firing,
            style: VatsStyle::Classic,
            queue: MarkQueue::new(24.0, 1, 3),
            weapon: Some(InHand {
                id: GRENADE,
                reach: REACH,
                style: AttackStyle::Thrown,
                melee_reach: 0.0,
                sight_fov: 0.0,
                skill: 50.0,
                hit: HitTuning::default(),
                special: None,
            }),
            run: Some(Run::Volley(Volley::new(1, THROW_INTERVAL, AFTER_LAST))),
            ..Default::default()
        };
        vats.queue.push(TARGET, None, f32::INFINITY).unwrap();
        vats.spots.push(Spot { point: [400.0, 0.0, 60.0], chance: 95.0, ..Default::default() });

        let mut combat = Combat::from_forms(fnv_combat::CombatForms::default());
        combat.set_test_weapon(GRENADE);

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<KillCam>()
            .insert_resource(vats)
            .insert_resource(combat)
            .init_resource::<WeaponAnim>()
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);

        // Frame 1: Shoot requested.
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().camera_ask().map(|(_, a)| a.stage), Some(CamStage::Shoot));

        // Frame 2: KillCam accepts Shoot on GRENADE_PATH and SHOOT_LEAD elapses -> throw starts winding up.
        {
            let mut cam = app.world_mut().resource_mut::<KillCam>();
            cam.set_test_handled(1);
            cam.set_test_attack();
            cam.set_test_attack_path(1, GRENADE_PATH);
        }
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(300));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(50));
        app.update();
        assert!(!app.world().resource::<VatsMode>().attack_out(), "throw still in hand holds Shoot");

        // Combat releases the grenade (throw_left + spawned projectile 123) and Shoot finishes.
        app.world_mut().resource_mut::<Combat>().insert_test_flying(123, [50.0, 0.0, 80.0], [200.0, 0.0, 50.0]);
        {
            let mut v = app.world_mut().resource_mut::<VatsMode>();
            v.throw_left();
            v.note_projectile(123);
            assert!(v.attack_out(), "attack_out becomes true once grenade leaves hand");
            assert_eq!(v.active_projectile(), Some(123));
        }
        app.world_mut().resource_mut::<KillCam>().clear_test_show();
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(50));
        app.update();

        let (_, ask) = app.world().resource::<VatsMode>().camera_ask().expect("Fly camera requested after Shoot");
        assert_eq!(ask.stage, CamStage::Fly);
        assert_eq!(ask.path, Some(GRENADE_PATH), "Fly must reuse the path picked at Shoot");
        assert_eq!(ask.projectile, Some(123), "Fly must pass the spawned thrown projectile id");
    }

    #[test]
    fn melee_target_dying_mid_approach_keeps_released_shoot_camera_and_skips_hit() {
        use crate::kill_cam::KillCam;
        use std::time::Duration;

        const BLADE: FormId = FormId(0x665);
        const TARGET_A: FormId = FormId(0x565);
        const TARGET_B: FormId = FormId(0x566);

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            BLADE,
            fnv_combat::data::WeaponStats {
                edid: Some("TestKnife".into()),
                base_damage: 15,
                anim_type: Some("One Hand Melee".into()),
                action_points: Some(20.0),
                ..Default::default()
            },
        );
        let mut vats = VatsMode {
            phase: Phase::Firing,
            style: VatsStyle::Classic,
            queue: MarkQueue::new(20.0, 1, 2),
            weapon: Some(InHand {
                id: BLADE,
                reach: REACH,
                style: AttackStyle::Melee,
                melee_reach: 64.0,
                sight_fov: 0.0,
                skill: 50.0,
                hit: HitTuning::default(),
                special: None,
            }),
            run: Some(Run::Melee(MeleeRun::new(2, MeleeLimits { approach: APPROACH_LIMIT, swing: SWING_LIMIT, after: AFTER_LAST }))),
            ..Default::default()
        };
        vats.queue.push(TARGET_A, None, f32::INFINITY).unwrap();
        vats.queue.push(TARGET_B, None, f32::INFINITY).unwrap();
        // Far enough that approach does not immediately swing before target dies.
        vats.spots.push(Spot { point: [400.0, 0.0, 60.0], chance: 95.0, ..Default::default() });
        vats.spots.push(Spot { point: [500.0, 0.0, 60.0], chance: 95.0, ..Default::default() });

        let script = ScriptState::over_no_plugins();
        let (s_forms, refs) = {
            let g = &script.rt.as_ref().unwrap().game;
            (g.world.forms, g.world.placed)
        };
        let sim = SimState { forms: s_forms, refs, world: fnv_sim::World::new(s_forms, refs, Default::default()) };
        let mut combat = Combat::from_forms(forms);
        combat.set_test_weapon(BLADE);

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<KillCam>()
            .insert_resource(vats)
            .insert_resource(combat)
            .init_resource::<WeaponAnim>()
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(PhysState::default())
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);

        // Frame 1: Shoot requested for mark 0.
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().camera_ask().map(|(_, a)| (a.mark, a.stage)), Some((0, CamStage::Shoot)));

        // Frame 2: KillCam accepts Shoot (serial 1) and SHOOT_LEAD elapses -> cam_released = true,
        // melee approach begins (player teleports closer, still approaching because TARGET_A hasn't swung yet).
        {
            let mut cam = app.world_mut().resource_mut::<KillCam>();
            cam.set_test_handled(1);
            cam.set_test_attack();
        }
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(300));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(50));
        app.update();
        {
            let v = app.world().resource::<VatsMode>();
            assert!(v.cam_released, "Shoot camera must be released");
            assert_eq!(v.spots[0].landed, None, "mark 0 is still approaching and has not swung");
        }

        // TARGET_A dies mid-approach while Shoot camera is still playing.
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(TARGET_A).or_default().dead = true;
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(50));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(50));
        app.update();
        {
            let v = app.world().resource::<VatsMode>();
            assert!(v.cam_wait.is_some(), "released Shoot camera must not be wiped when approaching melee target dies");
            assert!(v.attack_out(), "attack_out becomes true once dropped melee mark advances");
        }

        // Shoot camera finishes naturally -> must skip Hit for dropped mark 0 and move straight to mark 1 Shoot.
        app.world_mut().resource_mut::<KillCam>().clear_test_show();
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(50));
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(50));
        app.update();
        let (_, ask) = app.world().resource::<VatsMode>().camera_ask().expect("next mark's Shoot requested");
        assert_eq!((ask.mark, ask.stage), (1, CamStage::Shoot), "dropped melee mark that never swung must skip Hit and advance to mark 1 Shoot");
    }

    #[test]
    fn classic_occluded_part_shows_zero_selects_visible_and_queues_zero() {
        use crate::{hitvol::{PartSegment, PosedParts}, sim::test_world};
        use bevy::ecs::system::RunSystemOnce;
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use fnv_combat::data::{BodyPart, BodyPartData};
        use fnv_phys::{HitVolume, PartCapsule, RefPose};

        const GUN: FormId = FormId(0x670);
        const AMMO: FormId = FormId(0x671);
        const PROJ: FormId = FormId(0x672);
        const BPTD: FormId = FormId(0x673);
        const ACTOR_BASE: FormId = FormId(0x674);
        const TARGET: u32 = 0x570;

        let build = |wall_z: f32, auto_head: bool| -> App {
            let mut weapon = test_world::item_base(GUN.0);
            weapon.sig = *b"WEAP";
            if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
                item.kind = fnv_sim::forms::ItemKind::Weapon;
                item.health = Some(100);
            }
            let mut ammo = test_world::item_base(AMMO.0);
            ammo.sig = *b"AMMO";
            if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
                item.kind = fnv_sim::forms::ItemKind::Ammo;
            }
            let mut actor = test_world::item_base(ACTOR_BASE.0);
            actor.sig = *b"NPC_";
            actor.name = Some("Raider".into());
            actor.data = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
            let mut target_ref = test_world::placed(TARGET, ACTOR_BASE.0);
            target_ref.sig = *b"ACHR";
            let mut sim = test_world::sim(vec![weapon, ammo, actor], vec![target_ref]);
            sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
            sim.world.add_item(FormId::PLAYER_REF, AMMO, 12).unwrap();
            sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

            let mut script = ScriptState::over_no_plugins();
            script.rt.as_mut().unwrap().game.tweaks.vats_auto_head = auto_head;
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 100.0).unwrap();
            });

            let mut forms = fnv_combat::CombatForms::default();
            forms.weapons.insert(
                GUN,
                fnv_combat::data::WeaponStats {
                    edid: Some("TestRifle".into()),
                    health: 100,
                    clip_size: 12,
                    ammo_use: 1,
                    anim_type: Some("Rifle - Ballistic (2 Hand)".into()),
                    ammo: Some(AMMO),
                    projectile: Some(PROJ),
                    projectile_count: 1,
                    action_points: Some(20.0),
                    ..Default::default()
                },
            );
            forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats { clip_rounds: 1, ..Default::default() });
            forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });
            forms.body_parts.insert(
                BPTD,
                BodyPartData {
                    edid: None,
                    model: None,
                    parts: vec![
                        BodyPart { name: Some("Head".into()), actor_value: Some("PerceptionCondition".into()), to_hit_chance: 60, ..BodyPart::default() },
                        BodyPart { name: Some("Torso".into()), actor_value: Some("EnduranceCondition".into()), to_hit_chance: 90, ..BodyPart::default() },
                    ],
                    ragdoll: None,
                },
            );

            let wall = CollisionObject {
                node: None,
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Static,
                layer: layers::STATIC,
                mass: 0.0,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Box { half_extents: [10.0, 100.0, 45.0] }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            };
            let mut phys = PhysState::default();
            phys.world.add_ref(&RefPose { form_id: 0x100, position: [150.0, 0.0, wall_z], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[wall]);

            let vol = HitVolume { feet: [250.0, 0.0, 0.0], radius: 20.0, height: 180.0, dead: false };
            let caps = [
                PartCapsule { part: 0, a: [250.0, 0.0, 160.0], b: [250.0, 0.0, 175.0], radius: 8.0 },
                PartCapsule { part: 1, a: [250.0, 0.0, 45.0], b: [250.0, 0.0, 65.0], radius: 12.0 },
            ];
            phys.world.set_actor_parts(TARGET, vol, &caps);
            phys.world.update_queries();

            let mut parts = ActorParts::default();
            parts.by_ref.insert(
                TARGET,
                PosedParts {
                    data: BPTD,
                    weapon: None,
                    segments: caps
                        .iter()
                        .map(|c| PartSegment { part: c.part, limb: if c.part == 0 { fnv_combat::data::Limb::Head } else { fnv_combat::data::Limb::Torso }, a: c.a, b: c.b, radius: None, fitted: false })
                        .collect(),
                },
            );

            let mut combat = Combat::from_forms(forms);
            combat.vats_cone = Some(2.0);

            let mut app = App::new();
            app.init_resource::<Time<Real>>()
                .init_resource::<Time>()
                .insert_resource(State::new(PlayState::Playing))
                .insert_resource(VatsStyle::Classic)
                .init_resource::<VatsSlowdown>()
                .init_resource::<VatsMode>()
                .insert_resource(combat)
                .insert_resource(WeaponAnim { ready: true, ..Default::default() })
                .insert_resource(parts)
                .insert_resource(sim)
                .insert_resource(script)
                .insert_resource(phys)
                .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
                .init_resource::<ControlLocks>()
                .init_resource::<HudMessage>()
                .add_message::<PlaySound>()
                .add_message::<LoopSound>()
                .add_message::<ActorFire>()
                .add_systems(Update, update);
            app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();
            app
        };

        // 1. Low cover hides Torso (z=55) while Head (z=167) is clear.
        let mut app = build(65.0, false);
        app.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app.update();
        {
            let v = app.world().resource::<VatsMode>();
            assert_eq!(v.phase, Phase::Marking);
            let view = v.classic_view().expect("classic_view ready");
            assert_eq!(view.parts.len(), 2, "occluded limb stays shown on Classic target screen");
            assert!(view.parts[0].chance > 0.0, "visible head has positive chance");
            assert_eq!(view.parts[1].chance, 0.0, "occluded torso shows 0%");
            assert!(view.parts[0].selected && !view.parts[1].selected, "initial part prefers visible head over occluded higher-base torso");
        }

        // Cycle to the occluded torso and queue it: queued chance must remain 0% across subsequent frames.
        {
            let mut v = app.world_mut().resource_mut::<VatsMode>();
            v.keys.part_step = 1;
            v.keys.mark = true;
        }
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().queue.len(), 1);
        assert_eq!(app.world().resource::<VatsMode>().spots[0].chance, 0.0, "occluded queued mark is 0%");
        assert_eq!(app.world().resource::<VatsMode>().spots[0].seen, Some(0.0));
        // Next frame runs rechance(): chance must stay 0%.
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().spots[0].chance, 0.0, "rechance preserves 0% on occluded queued mark");

        // 2. High cover hides Head (z=167) while Torso (z=55) is clear, with vats_auto_head enabled:
        // initial selection must fall back to visible Torso rather than occluded Head.
        let mut app_high = build(160.0, true);
        app_high.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app_high.update();
        let view = app_high.world().resource::<VatsMode>().classic_view().expect("classic_view ready");
        assert_eq!(view.parts[0].chance, 0.0, "occluded head shows 0%");
        assert!(view.parts[1].chance > 0.0, "visible torso has positive chance");
        assert!(!view.parts[0].selected && view.parts[1].selected, "auto-head falls back to visible part when head is occluded");
    }

    #[test]
    fn classic_discovers_previews_and_queues_destructible_mine_and_grenade() {
        use crate::{mines::Mines, sim::test_world};
        use bevy::ecs::system::RunSystemOnce;
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use fnv_phys::RefPose;

        const GUN: FormId = FormId(0x680);
        const AMMO: FormId = FormId(0x681);
        const PROJ: FormId = FormId(0x682);
        const DEST_BASE: FormId = FormId(0x683);
        const MINE_BASE: FormId = FormId(0x684);
        const DEST_REF: u32 = 0x580;
        const MINE_REF: u32 = 0x581;
        const GRENADE_ID: u64 = 77;

        let mut weapon = test_world::item_base(GUN.0);
        weapon.sig = *b"WEAP";
        if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
            item.kind = fnv_sim::forms::ItemKind::Weapon;
            item.health = Some(100);
        }
        let mut ammo = test_world::item_base(AMMO.0);
        ammo.sig = *b"AMMO";
        if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
            item.kind = fnv_sim::forms::ItemKind::Ammo;
        }
        let mut dest_base = test_world::item_base(DEST_BASE.0);
        dest_base.sig = *b"STAT";
        dest_base.name = Some("Explosive Barrel".into());
        let mut mine_base = test_world::item_base(MINE_BASE.0);
        mine_base.sig = *b"PROJ";
        mine_base.name = Some("Frag Mine".into());

        let dest_ref = test_world::placed(DEST_REF, DEST_BASE.0);
        let mut mine_ref = test_world::placed(MINE_REF, MINE_BASE.0);
        mine_ref.sig = *b"PGRE";
        let mut sim = test_world::sim(vec![weapon, ammo, dest_base, mine_base], vec![dest_ref, mine_ref]);
        sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
        sim.world.add_item(FormId::PLAYER_REF, AMMO, 12).unwrap();
        sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

        let mut script = ScriptState::over_no_plugins();
        script.rt.as_mut().unwrap().game.extra.entry(FormId(DEST_REF)).or_default().vats_target = Some(true);
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 100.0).unwrap();
        });

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            GUN,
            fnv_combat::data::WeaponStats {
                edid: Some("TestRifle".into()),
                health: 100,
                clip_size: 12,
                ammo_use: 1,
                anim_type: Some("Rifle - Ballistic (2 Hand)".into()),
                ammo: Some(AMMO),
                projectile: Some(PROJ),
                projectile_count: 1,
                action_points: Some(20.0),
                ..Default::default()
            },
        );
        forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats { clip_rounds: 1, ..Default::default() });
        forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });

        let mut combat = Combat::from_forms(forms);
        combat.vats_cone = Some(2.0);
        combat.insert_test_grenade(GRENADE_ID, [260.0, -100.0, 112.0], FormId(0x999));

        let mut mines = Mines::default();
        mines.insert_test_live(FormId(MINE_REF), [240.0, 0.0, 100.0]);

        let barrel = CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: layers::STATIC,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents: [15.0, 15.0, 25.0] }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        let mut phys = PhysState::default();
        phys.world.add_ref(&RefPose { form_id: DEST_REF, position: [220.0, 100.0, 112.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[barrel]);
        phys.world.update_queries();

        // Melee weapons must not discover non-actor objects/mines/grenades.
        let (melee_targets, _, _) = classic_targets_for(500.0, true, [1.0, 0.0, 0.0], None, &combat, Some(&mines), None, Some(&mut script), &mut sim, &mut phys, [0.0, 0.0, 112.0]);
        assert!(melee_targets.is_empty(), "melee weapons exclude destructibles, mines, and mid-air grenades");

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<VatsMode>()
            .insert_resource(combat)
            .insert_resource(mines)
            .insert_resource(WeaponAnim { ready: true, ..Default::default() })
            .init_resource::<ActorParts>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(phys)
            .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);
        app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();

        // Enter Classic VATS: all 3 non-actor targets discovered left-to-right [DEST, MINE, GRENADE],
        // with MINE (dead center) selected first.
        app.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app.update();
        {
            let v = app.world().resource::<VatsMode>();
            let phys = app.world().resource::<PhysState>();
            assert_eq!(v.phase, Phase::Marking);
            assert_eq!(
                v.classic.targets.iter().map(|c| c.target).collect::<Vec<_>>(),
                vec![ClassicTarget::Object(DEST_REF), ClassicTarget::Object(MINE_REF), ClassicTarget::Projectile(GRENADE_ID)]
            );
            assert_eq!(v.classic_target(), Some(ClassicTarget::Object(MINE_REF)));
            assert_eq!(v.selected(), Some(MINE_REF));
            assert!(v.classic_target_point(phys).is_some(), "dialogue_zoom receives target point");
            assert_eq!(v.bar_target(), None, "actor health bar is not shown for non-actor target");
            assert_eq!(v.highlighted(), None, "body part highlight is not shown for non-actor target");
            let view = v.classic_view().expect("classic_view ready for mine");
            assert_eq!(view.parts.len(), 1);
            assert!(view.parts[0].chance > 0.0);
            assert_eq!(v.classic_header().map(|(n, _)| n).as_deref(), Some("Frag Mine"));
        }

        // Queue Mine, switch right to Grenade and queue, switch right (wrap) to Destructible and queue.
        app.world_mut().resource_mut::<VatsMode>().keys.mark = true;
        app.update();
        {
            let mut v = app.world_mut().resource_mut::<VatsMode>();
            v.keys.target_step = 1;
            v.keys.mark = true;
        }
        app.update();
        {
            let mut v = app.world_mut().resource_mut::<VatsMode>();
            v.keys.target_step = 1;
            v.keys.mark = true;
        }
        app.update();

        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.queue.len(), 3, "all three non-actor targets queued");
        assert_eq!(v.queue.marks()[0].target, FormId(MINE_REF));
        assert_eq!(v.spots[0].part, "object");
        assert_eq!(v.queue.marks()[1].target, FormId(0));
        assert_eq!(v.spots[1].projectile, Some(GRENADE_ID));
        assert_eq!(v.spots[1].name, "Grenade", "queued grenade name matches preview/header");
        assert_eq!(v.queue.marks()[2].target, FormId(DEST_REF));
        assert_eq!(v.spots[2].part, "object");
        assert_eq!(v.classic_view().unwrap().queue, vec!["Frag Mine", "Grenade", "Explosive Barrel"]);
    }

    #[test]
    fn classic_frustum_discovers_wide_excludes_outside_and_falls_back_headless() {
        use bevy::camera::{CameraProjection, RenderTargetInfo};
        use fnv_phys::HitVolume;

        const WIDE_LEFT: u32 = 0x590;
        const CENTER: u32 = 0x591;
        const MID_RIGHT: u32 = 0x592;

        let mut phys = PhysState::default();
        let eye = [0.0, 0.0, 112.0];
        // Looking along +X: +Y is left, -Y is right.
        // WIDE_LEFT: ~60 deg left (outside CLASSIC_FRONT 55 deg).
        // CENTER: 0 deg.
        // MID_RIGHT: ~35 deg right (inside CLASSIC_FRONT 55 deg).
        phys.world.set_actor_volume(WIDE_LEFT, HitVolume { feet: [150.0, 260.0, 0.0], radius: 20.0, height: 180.0, dead: false });
        phys.world.set_actor_volume(CENTER, HitVolume { feet: [300.0, 0.0, 0.0], radius: 20.0, height: 180.0, dead: false });
        phys.world.set_actor_volume(MID_RIGHT, HitVolume { feet: [200.0, -140.0, 0.0], radius: 20.0, height: 180.0, dead: false });
        phys.world.update_queries();

        let combat = Combat::from_forms(fnv_combat::CombatForms::default());
        let script = ScriptState::over_no_plugins();
        let (s_forms, refs) = {
            let g = &script.rt.as_ref().unwrap().game;
            (g.world.forms, g.world.placed)
        };
        let mut sim = SimState { forms: s_forms, refs, world: fnv_sim::World::new(s_forms, refs, Default::default()) };
        let cam_t = GlobalTransform::from(Transform::from_translation(space::to_bevy(eye)).looking_to(space::to_bevy([1.0, 0.0, 0.0]), Vec3::Y));

        let make_cam = |fov_deg: f32, aspect: f32, with_viewport: bool| -> Camera {
            let mut cam = Camera::default();
            cam.computed.clip_from_view = PerspectiveProjection { fov: fov_deg.to_radians(), aspect_ratio: aspect, ..Default::default() }.get_clip_from_view();
            if with_viewport {
                cam.computed.target_info = Some(RenderTargetInfo { physical_size: UVec2::new(1600, 900), scale_factor: 1.0 });
            }
            cam
        };

        // 1. Wide frustum (100 deg vertical, 16:9 -> ~65+ deg horizontal half-FOV):
        // finds WIDE_LEFT (-60 deg) even though it exceeds CLASSIC_FRONT = 55 deg, ordered left-to-right.
        let wide_cam = make_cam(100.0, 16.0 / 9.0, true);
        let wide_frustum = EntryFrustum::from_camera(&wide_cam, &cam_t);
        assert!(wide_frustum.is_some());
        let (targets, first, _) = classic_targets_for(REACH, false, [1.0, 0.0, 0.0], wide_frustum, &combat, None, None, None, &mut sim, &mut phys, eye);
        assert_eq!(
            targets.iter().map(|c| c.target).collect::<Vec<_>>(),
            vec![ClassicTarget::Actor(WIDE_LEFT), ClassicTarget::Actor(CENTER), ClassicTarget::Actor(MID_RIGHT)]
        );
        assert_eq!(targets[first.unwrap()].target, ClassicTarget::Actor(CENTER));

        // 2. Narrow frustum (30 deg vertical, 1:1 -> 15 deg half-FOV):
        // excludes both WIDE_LEFT and MID_RIGHT (even though MID_RIGHT < 55 deg).
        let narrow_cam = make_cam(30.0, 1.0, true);
        let narrow_frustum = EntryFrustum::from_camera(&narrow_cam, &cam_t);
        let (targets, first, missed) = classic_targets_for(REACH, false, [1.0, 0.0, 0.0], narrow_frustum, &combat, None, None, None, &mut sim, &mut phys, eye);
        assert_eq!(targets.iter().map(|c| c.target).collect::<Vec<_>>(), vec![ClassicTarget::Actor(CENTER)]);
        assert_eq!(first, Some(0));
        assert_eq!(missed.aside, 2);

        // 3. Headless camera (no viewport -> logical_viewport_size() is None): falls back to CLASSIC_FRONT = 55 deg.
        let headless_cam = make_cam(30.0, 1.0, false);
        assert!(EntryFrustum::from_camera(&headless_cam, &cam_t).is_none());
        let (targets, first, missed) = classic_targets_for(REACH, false, [1.0, 0.0, 0.0], None, &combat, None, None, None, &mut sim, &mut phys, eye);
        assert_eq!(
            targets.iter().map(|c| c.target).collect::<Vec<_>>(),
            vec![ClassicTarget::Actor(CENTER), ClassicTarget::Actor(MID_RIGHT)]
        );
        assert_eq!(targets[first.unwrap()].target, ClassicTarget::Actor(CENTER));
        assert_eq!(missed.aside, 1);
    }

    #[test]
    fn classic_mouse_wheel_cycles_parts_and_dead_eye_ignores_it() {
        use crate::{bindings::InputDevice, pad::device::tests::playing_app};
        use bevy::input::mouse::{MouseScrollUnit, MouseWheel};

        let send_wheel = |app: &mut App, unit: MouseScrollUnit, y: f32| {
            if y != 0.0 {
                app.world_mut().write_message(MouseWheel { unit, x: 0.0, y, window: Entity::PLACEHOLDER, phase: bevy::input::touch::TouchPhase::Moved });
            }
        };

        let run_wheel = |style: VatsStyle, unit: MouseScrollUnit, delta_y: f32| -> i32 {
            let (mut app, _) = playing_app(InputDevice::KeyboardMouse);
            app.insert_resource(VatsMode { phase: Phase::Marking, style, ..Default::default() })
                .init_resource::<ControlLocks>()
                .init_resource::<MoveIntent>()
                .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .add_message::<PlaySound>()
                .add_message::<LoopSound>()
                .add_message::<ActorFire>()
                .add_systems(Update, read_keys.after(crate::control::read_controls));
            send_wheel(&mut app, unit, delta_y);
            app.update();
            app.world().resource::<VatsMode>().keys.part_step
        };

        assert_eq!(run_wheel(VatsStyle::Classic, MouseScrollUnit::Line, 1.0), -1, "wheel up steps to previous part");
        assert_eq!(run_wheel(VatsStyle::Classic, MouseScrollUnit::Line, -1.0), 1, "wheel down steps to next part");
        assert_eq!(run_wheel(VatsStyle::Classic, MouseScrollUnit::Line, 0.0), 0, "no wheel yields 0");
        assert_eq!(run_wheel(VatsStyle::DeadEye, MouseScrollUnit::Line, 1.0), 0, "Dead Eye ignores scroll wheel");
        assert_eq!(run_wheel(VatsStyle::DeadEye, MouseScrollUnit::Line, -1.0), 0, "Dead Eye ignores scroll wheel");

        // Smooth/trackpad pixel scroll accumulates to WHEEL_PIXELS_PER_PART (40 px) before stepping once.
        let (mut app, _) = playing_app(InputDevice::KeyboardMouse);
        app.insert_resource(VatsMode { phase: Phase::Marking, style: VatsStyle::Classic, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<MoveIntent>()
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, read_keys.after(crate::control::read_controls));
        send_wheel(&mut app, MouseScrollUnit::Pixel, 15.0);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().keys.part_step, 0, "15 px below threshold");
        send_wheel(&mut app, MouseScrollUnit::Pixel, 15.0);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().keys.part_step, 0, "30 px still below threshold");
        send_wheel(&mut app, MouseScrollUnit::Pixel, 15.0);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().keys.part_step, -1, "45 px crosses threshold and steps once");
        send_wheel(&mut app, MouseScrollUnit::Pixel, 10.0);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().keys.part_step, 0, "5 px remainder + 10 px stays below threshold");
    }

    #[test]
    fn classic_allows_zero_ap_inspection_entry_while_dead_eye_refuses() {
        use crate::sim::test_world;
        use bevy::ecs::system::RunSystemOnce;
        use fnv_phys::HitVolume;

        const GUN: FormId = FormId(0x690);
        const AMMO: FormId = FormId(0x691);
        const PROJ: FormId = FormId(0x692);
        const ACTOR_BASE: FormId = FormId(0x693);
        const TARGET: u32 = 0x595;

        let build = |style: VatsStyle, ammo_count: i32, entry_ap: f64| -> App {
            let mut weapon = test_world::item_base(GUN.0);
            weapon.sig = *b"WEAP";
            if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
                item.kind = fnv_sim::forms::ItemKind::Weapon;
                item.health = Some(100);
            }
            let mut ammo = test_world::item_base(AMMO.0);
            ammo.sig = *b"AMMO";
            if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
                item.kind = fnv_sim::forms::ItemKind::Ammo;
            }
            let mut actor = test_world::item_base(ACTOR_BASE.0);
            actor.sig = *b"NPC_";
            actor.name = Some("Raider".into());
            actor.data = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
            let mut target_ref = test_world::placed(TARGET, ACTOR_BASE.0);
            target_ref.sig = *b"ACHR";
            let mut sim = test_world::sim(vec![weapon, ammo, actor], vec![target_ref]);
            sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
            if ammo_count > 0 {
                sim.world.add_item(FormId::PLAYER_REF, AMMO, ammo_count).unwrap();
            }
            sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

            let mut script = ScriptState::over_no_plugins();
            script.rt.as_mut().unwrap().game.tweaks.vats_entry_ap = entry_ap;
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 0.0).unwrap();
            });

            let mut forms = fnv_combat::CombatForms::default();
            forms.weapons.insert(
                GUN,
                fnv_combat::data::WeaponStats {
                    edid: Some("TestPistol".into()),
                    health: 100,
                    clip_size: 6,
                    ammo_use: 1,
                    anim_type: Some("Pistol - Ballistic (1 Hand)".into()),
                    ammo: Some(AMMO),
                    projectile: Some(PROJ),
                    projectile_count: 1,
                    action_points: Some(20.0),
                    ..Default::default()
                },
            );
            forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats { clip_rounds: 1, ..Default::default() });
            forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });

            let mut phys = PhysState::default();
            phys.world.set_actor_volume(TARGET, HitVolume { feet: [200.0, 0.0, 0.0], radius: 20.0, height: 160.0, dead: false });
            phys.world.update_queries();

            let mut app = App::new();
            app.init_resource::<Time<Real>>()
                .init_resource::<Time>()
                .insert_resource(State::new(PlayState::Playing))
                .insert_resource(style)
                .init_resource::<VatsSlowdown>()
                .init_resource::<VatsMode>()
                .insert_resource(Combat::from_forms(forms))
                .insert_resource(WeaponAnim { ready: true, ..Default::default() })
                .init_resource::<ActorParts>()
                .insert_resource(sim)
                .insert_resource(script)
                .insert_resource(phys)
                .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
                .init_resource::<ControlLocks>()
                .init_resource::<HudMessage>()
                .add_message::<PlaySound>()
                .add_message::<LoopSound>()
                .add_message::<ActorFire>()
                .add_systems(Update, update);
            app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();
            app
        };

        // 1. Classic VATS at 0 AP with rounds loaded: enters for inspection, refuses queueing on AP.
        let mut classic = build(VatsStyle::Classic, 6, 0.0);
        classic.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        classic.update();
        assert_eq!(classic.world().resource::<VatsMode>().phase, Phase::Marking, "Classic enters at 0 AP for inspection");
        assert!(classic.world().resource::<VatsMode>().classic_view().is_some());
        classic.world_mut().resource_mut::<VatsMode>().keys.mark = true;
        classic.update();
        assert_eq!(classic.world().resource::<VatsMode>().queue.len(), 0, "queueing still enforces AP");
        assert_eq!(classic.world().resource::<HudMessage>().text(), Refusal::ActionPoints.message());

        // 2. Classic VATS at 0 AP with 0 rounds loaded: still refused for no ammo.
        let mut empty = build(VatsStyle::Classic, 0, 0.0);
        empty.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        empty.update();
        assert_eq!(empty.world().resource::<VatsMode>().phase, Phase::Off, "Classic still enforces loaded rounds at 0 AP");
        assert_eq!(empty.world().resource::<HudMessage>().text(), "Out of ammo.");

        // 3. Classic VATS at 0 AP with vats_entry_ap tweak > 0: still refused.
        let mut taxed = build(VatsStyle::Classic, 6, 10.0);
        taxed.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        taxed.update();
        assert_eq!(taxed.world().resource::<VatsMode>().phase, Phase::Off, "vats_entry_ap tweak still enforced at 0 AP");

        // 4. Dead Eye at 0 AP with rounds loaded: keeps AP-on-entry refusal.
        let mut dead_eye = build(VatsStyle::DeadEye, 6, 0.0);
        dead_eye.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        dead_eye.update();
        assert_eq!(dead_eye.world().resource::<VatsMode>().phase, Phase::Off, "Dead Eye still refuses 0-AP entry");
        assert_eq!(dead_eye.world().resource::<HudMessage>().text(), Refusal::ActionPoints.message());
    }

    /// #9478: what the third-person body bends by in the playback is the aim at the mark. The
    /// view a frame earlier (here straight down) leaves nothing in it, and seen from outside
    /// it is the line through the crosshair, a degree or two off the eye's at a distance.
    #[test]
    fn a_shot_turns_the_players_pitch_onto_the_mark_whatever_the_view_was() {
        let mut player = Player { heading: 1.0, pitch: -crate::player::MAX_PITCH, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        // The reported shot: an ant's head 811 units away, low over the ground.
        let mark = [0.0, 811.0, 40.0];
        let to_mark = (mark[2] - player.eye()[2]).atan2(mark[1]);
        face(&mut player, &PlayerControl::default(), mark);
        assert!((player.pitch - to_mark).abs() < 1e-5, "first person: {}", player.pitch.to_degrees());

        // Under the third-person camera with a gun aimed, placed while it looked down.
        let pivot = [0.0, 0.0, 120.0];
        let looked = -1.0;
        let (_, at) = crate::control::third_person_spot(pivot, 1.0, looked, crate::control::AIM_SHOULDER, 150.0);
        let control = PlayerControl { pov: crate::control::Pov::Third, crosshair: Some(Crosshair::placed(at, 1.0, looked, pivot)), ..Default::default() };
        (player.heading, player.pitch) = (1.0, looked);
        face(&mut player, &control, mark);
        assert!((player.pitch - to_mark).abs() < 2f32.to_radians(), "third person: {}", player.pitch.to_degrees());
        // Next to level: the aim-down clip has a small share of the body.
        let [(_, level), (_, up), (_, down)] = fnv_actor::player_clips::aim_weights(player.pitch);
        assert!(level > 0.9 && up == 0.0 && down < 0.1, "level {level}, down {down}");
    }

    #[test]
    fn classic_vats_with_the_detached_camera_takes_targets_where_the_camera_looks() {
        use bevy::camera::{CameraProjection, RenderTargetInfo};
        use fnv_phys::HitVolume;

        // The body faces +Y (heading 0); the detached camera stands in front of it and looks
        // back along -Y, past the body, at an actor in the middle of the screen (#7889).
        let player = Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        let eye = player.eye();
        let cam_at = [0.0, 250.0, 130.0];
        let crosshair = Crosshair::placed(cam_at, std::f32::consts::PI, 0.0, eye);
        let mut detached = PlayerControl { pov: crate::control::Pov::Third, crosshair: Some(crosshair), ..Default::default() };
        detached.orbit.free = true;
        detached.orbit.yaw = std::f32::consts::PI;

        let dir = classic_entry_dir(&detached, &player);
        assert!((dir[1] + 1.0).abs() < 1e-4 && dir[0].abs() < 1e-4, "the camera's line, not the body's: {dir:?}");
        // Attached (or first person), the player's own look as before, crosshair or not.
        let attached = PlayerControl { orbit: crate::control::Orbit { free: false, ..detached.orbit }, ..detached };
        assert_eq!(classic_entry_dir(&attached, &player), player.look_dir());
        assert_eq!(classic_entry_dir(&PlayerControl::default(), &player), player.look_dir());

        let mut phys = PhysState::default();
        const AHEAD_OF_CAMERA: u32 = 0x5B0;
        phys.world.set_actor_volume(AHEAD_OF_CAMERA, HitVolume { feet: [0.0, -400.0, 0.0], radius: 20.0, height: 180.0, dead: false });
        phys.world.update_queries();
        let combat = Combat::from_forms(fnv_combat::CombatForms::default());
        let script = ScriptState::over_no_plugins();
        let (s_forms, refs) = {
            let g = &script.rt.as_ref().unwrap().game;
            (g.world.forms, g.world.placed)
        };
        let mut sim = SimState { forms: s_forms, refs, world: fnv_sim::World::new(s_forms, refs, Default::default()) };

        // The camera's own frustum (the view the player sees).
        let cam_t = GlobalTransform::from(Transform::from_translation(space::to_bevy(cam_at)).looking_to(space::to_bevy(crosshair.dir), Vec3::Y));
        let mut cam = Camera::default();
        cam.computed.clip_from_view = PerspectiveProjection { fov: 75.0_f32.to_radians(), aspect_ratio: 16.0 / 9.0, ..Default::default() }.get_clip_from_view();
        cam.computed.target_info = Some(RenderTargetInfo { physical_size: UVec2::new(1600, 900), scale_factor: 1.0 });
        let frustum = EntryFrustum::from_camera(&cam, &cam_t).expect("viewport frustum");

        // Along the body's look the actor is behind the eye and never a target (the bug).
        let (targets, first, missed) = classic_targets_for(REACH, false, player.look_dir(), Some(frustum), &combat, None, None, None, &mut sim, &mut phys, eye);
        assert!(targets.is_empty() && first.is_none());
        assert_eq!(missed.aside, 1);
        // Along the camera's line it is the target, with the viewport's frustum…
        let (targets, first, _) = classic_targets_for(REACH, false, dir, Some(frustum), &combat, None, None, None, &mut sim, &mut phys, eye);
        assert_eq!(targets.iter().map(|c| c.target).collect::<Vec<_>>(), vec![ClassicTarget::Actor(AHEAD_OF_CAMERA)]);
        assert_eq!(first, Some(0));
        // …and without one (the `CLASSIC_FRONT` cone around the entry line).
        let (targets, first, _) = classic_targets_for(REACH, false, dir, None, &combat, None, None, None, &mut sim, &mut phys, eye);
        assert_eq!(targets.iter().map(|c| c.target).collect::<Vec<_>>(), vec![ClassicTarget::Actor(AHEAD_OF_CAMERA)]);
        assert_eq!(first, Some(0));
        let (targets, _, _) = classic_targets_for(REACH, false, player.look_dir(), None, &combat, None, None, None, &mut sim, &mut phys, eye);
        assert!(targets.is_empty(), "the body's look keeps the actor out of the cone");
    }

    #[test]
    fn classic_entry_frustum_persists_across_rescan_rejects_behind_player_and_is_aspect_isotropic() {
        use crate::sim::test_world;
        use bevy::camera::{CameraProjection, RenderTargetInfo};
        use bevy::ecs::system::RunSystemOnce;
        use fnv_phys::HitVolume;
        use std::time::Duration;

        // 1. Third-person camera placed behind the player: target standing behind player.eye()
        //    between camera and player is inside camera frustum yet must be rejected.
        let eye = [0.0, 0.0, 112.0];
        let dir = [1.0, 0.0, 0.0];
        let tp_cam_t = GlobalTransform::from(Transform::from_translation(space::to_bevy([-200.0, 0.0, 120.0])).looking_to(space::to_bevy(dir), Vec3::Y));
        let mut tp_cam = Camera::default();
        tp_cam.computed.clip_from_view = PerspectiveProjection { fov: 75.0_f32.to_radians(), aspect_ratio: 16.0 / 9.0, ..Default::default() }.get_clip_from_view();
        tp_cam.computed.target_info = Some(RenderTargetInfo { physical_size: UVec2::new(1600, 900), scale_factor: 1.0 });
        let tp_frustum = EntryFrustum::from_camera(&tp_cam, &tp_cam_t).expect("viewport frustum");

        let mut phys = PhysState::default();
        const BEHIND: u32 = 0x5A0;
        const FRONT: u32 = 0x5A1;
        phys.world.set_actor_volume(BEHIND, HitVolume { feet: [-80.0, 0.0, 22.0], radius: 20.0, height: 180.0, dead: false });
        phys.world.set_actor_volume(FRONT, HitVolume { feet: [200.0, 0.0, 22.0], radius: 20.0, height: 180.0, dead: false });
        phys.world.update_queries();
        assert!(tp_frustum.contains([-80.0, 0.0, 112.0]).is_some(), "behind-player point projects inside third-person frustum");

        let combat = Combat::from_forms(fnv_combat::CombatForms::default());
        let script = ScriptState::over_no_plugins();
        let (s_forms, refs) = {
            let g = &script.rt.as_ref().unwrap().game;
            (g.world.forms, g.world.placed)
        };
        let mut sim = SimState { forms: s_forms, refs, world: fnv_sim::World::new(s_forms, refs, Default::default()) };
        let (targets, _, missed) = classic_targets_for(REACH, false, dir, Some(tp_frustum), &combat, None, None, None, &mut sim, &mut phys, eye);
        assert_eq!(targets.iter().map(|c| c.target).collect::<Vec<_>>(), vec![ClassicTarget::Actor(FRONT)]);
        assert_eq!(missed.aside, 1, "target behind player.eye() must be rejected");

        // 2. Aspect-ratio-correct center distance on 16:9:
        //    HORIZ at ndc=(0.30, 0.0) is 0.533 vertical half-heights from center;
        //    VERT at ndc=(0.0, 0.40) is 0.400 vertical half-heights -> VERT is closer in pixels.
        let iso_cam_t = GlobalTransform::from(Transform::from_translation(space::to_bevy(eye)).looking_to(space::to_bevy(dir), Vec3::Y));
        let mut iso_cam = Camera::default();
        iso_cam.computed.clip_from_view = PerspectiveProjection { fov: 90.0_f32.to_radians(), aspect_ratio: 16.0 / 9.0, ..Default::default() }.get_clip_from_view();
        iso_cam.computed.target_info = Some(RenderTargetInfo { physical_size: UVec2::new(1600, 900), scale_factor: 1.0 });
        let iso_frustum = EntryFrustum::from_camera(&iso_cam, &iso_cam_t).expect("16:9 frustum");

        let mut iso_phys = PhysState::default();
        const HORIZ: u32 = 0x5A2;
        const VERT: u32 = 0x5A3;
        iso_phys.world.set_actor_volume(HORIZ, HitVolume { feet: [300.0, -160.0, 22.0], radius: 20.0, height: 180.0, dead: false });
        iso_phys.world.set_actor_volume(VERT, HitVolume { feet: [300.0, 0.0, 142.0], radius: 20.0, height: 180.0, dead: false });
        iso_phys.world.update_queries();
        let (iso_targets, iso_first, _) = classic_targets_for(REACH, false, dir, Some(iso_frustum), &combat, None, None, None, &mut sim, &mut iso_phys, eye);
        assert_eq!(iso_targets[iso_first.unwrap()].target, ClassicTarget::Actor(VERT), "isotropic 16:9 distance prefers closer-in-pixels VERT over HORIZ");

        // 3. EntryFrustum snapshot persists across CLASSIC_SCAN re-scan even after live PlayerCamera
        //    turns and narrows onto one target.
        const GUN: FormId = FormId(0x6A0);
        const AMMO: FormId = FormId(0x6A1);
        const PROJ: FormId = FormId(0x6A2);
        const ACTOR_BASE: FormId = FormId(0x6A3);
        const LEFT: u32 = 0x5A4;
        const RIGHT: u32 = 0x5A5;

        let mut weapon = test_world::item_base(GUN.0);
        weapon.sig = *b"WEAP";
        if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
            item.kind = fnv_sim::forms::ItemKind::Weapon;
            item.health = Some(100);
        }
        let mut ammo = test_world::item_base(AMMO.0);
        ammo.sig = *b"AMMO";
        if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
            item.kind = fnv_sim::forms::ItemKind::Ammo;
        }
        let mut actor = test_world::item_base(ACTOR_BASE.0);
        actor.sig = *b"NPC_";
        actor.data = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
        let refs: Vec<_> = [LEFT, RIGHT].into_iter().map(|id| { let mut r = test_world::placed(id, ACTOR_BASE.0); r.sig = *b"ACHR"; r }).collect();
        let mut app_sim = test_world::sim(vec![weapon, ammo, actor], refs);
        app_sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
        app_sim.world.add_item(FormId::PLAYER_REF, AMMO, 12).unwrap();
        app_sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

        let mut forms = fnv_combat::CombatForms::default();
        forms.weapons.insert(
            GUN,
            fnv_combat::data::WeaponStats {
                edid: Some("TestPistol".into()),
                health: 100,
                clip_size: 12,
                ammo_use: 1,
                anim_type: Some("Pistol - Ballistic (1 Hand)".into()),
                ammo: Some(AMMO),
                projectile: Some(PROJ),
                projectile_count: 1,
                action_points: Some(20.0),
                ..Default::default()
            },
        );
        forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats { clip_rounds: 1, ..Default::default() });
        forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });

        let mut app_phys = PhysState::default();
        app_phys.world.set_actor_volume(LEFT, HitVolume { feet: [200.0, 150.0, 22.0], radius: 20.0, height: 180.0, dead: false });
        app_phys.world.set_actor_volume(RIGHT, HitVolume { feet: [200.0, -150.0, 22.0], radius: 20.0, height: 180.0, dead: false });
        app_phys.world.update_queries();

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Time>()
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(VatsStyle::Classic)
            .init_resource::<VatsSlowdown>()
            .init_resource::<VatsMode>()
            .insert_resource(Combat::from_forms(forms))
            .insert_resource(WeaponAnim { ready: true, ..Default::default() })
            .init_resource::<ActorParts>()
            .insert_resource(app_sim)
            .insert_resource(ScriptState::over_no_plugins())
            .insert_resource(app_phys)
            .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(PlayerControl { weapon_out: true, ..Default::default() })
            .init_resource::<ControlLocks>()
            .init_resource::<HudMessage>()
            .add_message::<PlaySound>()
            .add_message::<LoopSound>()
            .add_message::<ActorFire>()
            .add_systems(Update, update);
        let mut wide_cam = Camera::default();
        wide_cam.computed.clip_from_view = PerspectiveProjection { fov: 100.0_f32.to_radians(), aspect_ratio: 16.0 / 9.0, ..Default::default() }.get_clip_from_view();
        wide_cam.computed.target_info = Some(RenderTargetInfo { physical_size: UVec2::new(1600, 900), scale_factor: 1.0 });
        let cam_entity = app.world_mut().spawn((wide_cam, PlayerCamera, iso_cam_t)).id();
        app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();

        app.world_mut().resource_mut::<VatsMode>().keys.toggle = true;
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().classic.targets.len(), 2, "both targets found on entry");

        // Now narrow and rotate the live PlayerCamera tightly onto LEFT so RIGHT is outside it.
        app.world_mut().get_mut::<Camera>(cam_entity).unwrap().computed.clip_from_view =
            PerspectiveProjection { fov: 15.0_f32.to_radians(), aspect_ratio: 1.0, ..Default::default() }.get_clip_from_view();
        *app.world_mut().get_mut::<GlobalTransform>(cam_entity).unwrap() =
            GlobalTransform::from(Transform::from_translation(space::to_bevy(eye)).looking_at(space::to_bevy([200.0, 150.0, 112.0]), Vec3::Y));

        // Advance past CLASSIC_SCAN (0.25 s): re-scan uses the snapshotted entry_frustum, keeping both targets.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(500));
        app.update();
        assert_eq!(
            app.world().resource::<VatsMode>().classic.targets.iter().map(|c| c.target).collect::<Vec<_>>(),
            vec![ClassicTarget::Actor(LEFT), ClassicTarget::Actor(RIGHT)],
            "snapshotted entry_frustum must keep both targets across re-scan after camera zooms/turns"
        );
    }

    #[test]
    fn classic_bar_target_is_none_during_non_actor_playback() {
        let mut v = VatsMode { phase: Phase::Firing, style: VatsStyle::Classic, queue: MarkQueue::new(20.0, 1, 10), ..Default::default() };
        v.classic.selected = Some(ClassicTarget::Actor(1));
        v.queue.push(FormId(2), Some(1), 100.0).unwrap();
        v.spots.push(Spot { part: "Head".into(), ..Default::default() });
        v.queue.push(FormId(3), None, 100.0).unwrap();
        v.spots.push(Spot { part: "object".into(), ..Default::default() });
        v.queue.push(FormId(0), None, 100.0).unwrap();
        v.spots.push(Spot { part: "projectile".into(), projectile: Some(77), ..Default::default() });

        v.shooting = None;
        assert_eq!(v.bar_target(), Some(1), "before first shot leaves, falls back to classic.selected actor");
        v.shooting = Some(0);
        assert_eq!(v.bar_target(), Some(2), "actor mark shows actor health bar");
        v.shooting = Some(1);
        assert_eq!(v.bar_target(), None, "object mark must not fall back to stale classic.selected actor");
        v.shooting = Some(2);
        assert_eq!(v.bar_target(), None, "projectile mark must not fall back to stale classic.selected actor");
    }

    #[test]
    fn drop_dead_marks_drops_destroyed_object_detonated_mine_and_gone_projectile() {
        use crate::{mines::Mines, sim::test_world};

        const INTACT_OBJ: u32 = 0x5B0;
        const BROKEN_OBJ: u32 = 0x5B1;
        const MINE_REF: u32 = 0x5B2;
        const ACTOR_REF: u32 = 0x5B3;
        const BASE: u32 = 0x6B0;

        let mut base = test_world::item_base(BASE);
        base.sig = *b"STAT";
        let refs = [INTACT_OBJ, BROKEN_OBJ, MINE_REF, ACTOR_REF].map(|id| test_world::placed(id, BASE)).to_vec();
        let mut sim = test_world::sim(vec![base], refs);

        let mut script = ScriptState::over_no_plugins();
        // Mark BROKEN_OBJ as destroyed.
        script.rt.as_mut().unwrap().game.extra.entry(FormId(BROKEN_OBJ)).or_default().destroyed = true;

        let mut mines = Mines::default();
        mines.insert_test_live(FormId(MINE_REF), [200.0, 0.0, 10.0]);
        // Detonate / remove MINE_REF from live mines before drop_dead_marks runs.
        mines.remove_test_live(FormId(MINE_REF));

        let mut v = VatsMode {
            phase: Phase::Firing,
            style: VatsStyle::Classic,
            queue: MarkQueue::new(20.0, 1, 10),
            run: Some(Run::Volley(Volley::new(5, SHOT_INTERVAL, AFTER_LAST))),
            ..Default::default()
        };
        // Mark 0: intact destructible (stays).
        v.queue.push(FormId(INTACT_OBJ), None, f32::INFINITY).unwrap();
        v.spots.push(Spot { name: "Barrel".into(), part: "object".into(), ..Default::default() });
        // Mark 1: destroyed destructible (dropped).
        v.queue.push(FormId(BROKEN_OBJ), None, f32::INFINITY).unwrap();
        v.spots.push(Spot { name: "Broken Barrel".into(), part: "object".into(), ..Default::default() });
        // Mark 2: detonated mine (dropped).
        v.queue.push(FormId(MINE_REF), None, f32::INFINITY).unwrap();
        v.spots.push(Spot { name: "Frag Mine".into(), part: "object".into(), mine: true, ..Default::default() });
        // Mark 3: gone projectile (dropped).
        v.queue.push(FormId(0), None, f32::INFINITY).unwrap();
        v.spots.push(Spot { name: "Grenade".into(), part: "projectile".into(), projectile: Some(88), lost: true, ..Default::default() });
        // Mark 4: living actor (stays).
        v.queue.push(FormId(ACTOR_REF), None, f32::INFINITY).unwrap();
        v.spots.push(Spot { name: "Raider".into(), part: "whole".into(), ..Default::default() });

        // First mark is intact: start_mark must NOT arm watch_serial for an object mark.
        let Some(VolleyEvent::Shot { mark: 0, .. }) = v.run.as_mut().and_then(|r| match r {
            Run::Volley(vo) => vo.step(0.0),
            _ => None,
        }) else {
            panic!("expected mark 0 to fire");
        };
        start_mark(&mut v, 0, Some(&mut script), &mut sim);
        assert_eq!(v.spots[0].watch_serial, 0, "object mark must not arm kill-cam watch_serial");

        // Now next_mark is 1 (broken object), followed by 2 (detonated mine) and 3 (lost projectile):
        // drop_dead_marks must skip all three and land on mark 4 (living actor).
        drop_dead_marks(&mut v, &Combat::from_forms(Default::default()), Some(&script), &sim, Some(&mines), &ActorParts::default());
        let next = match v.run.as_ref() {
            Some(Run::Volley(vo)) => vo.next_mark(),
            _ => None,
        };
        assert_eq!(next, Some(4), "destroyed object, detonated mine, and lost projectile are all skipped");
        assert!(v.kill_end.is_none(), "living actor mark 4 remains to fire");

        // Starting mark 3 (projectile) would never arm watch_serial, while mark 4 (living actor) DOES.
        start_mark(&mut v, 3, Some(&mut script), &mut sim);
        assert_eq!(v.spots[3].watch_serial, 0, "projectile mark must not arm kill-cam watch_serial");
        start_mark(&mut v, 4, Some(&mut script), &mut sim);
        assert_eq!(v.spots[4].watch_serial, 1, "living actor mark arms kill-cam watch_serial");
    }

    #[test]
    fn custom_weakpoint_preview_to_queued_spot_and_resolution() {
        use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
        use fnv_codemod::owned_handles::HandleToken;
        use fnv_codemod::phase4b::{EventV04, Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget};

        const ACTOR: u32 = 0x0010_0042;
        let bridge = crate::codemod_p4b::Phase4bBridge::new();
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "vats-e2e-mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let tok = HandleToken::new(777).unwrap();
        bridge
            .execute(Phase4bCommand::RegisterVatsPart {
                owner,
                token: tok,
                target: VatsTarget::ActorRef(ACTOR),
                spec: VatsPartSpec {
                    part_id: "core_reactor".into(),
                    display_name: "Core Reactor".into(),
                    bone_or_node: "Spine2".into(),
                    local_offset: [0.0, 0.0, 20.0],
                    hit_radius: 12.0,
                    hit_chance_mod: -10.0,
                    damage_mult: 3.0,
                    max_hp: 50.0,
                    destructible: true,
                },
            })
            .unwrap();

        let script = ScriptState::over_no_plugins();
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        let mut phys = PhysState::default();
        phys.world.set_actor_volume(
            ACTOR,
            fnv_phys::HitVolume { feet: [0.0, 120.0, 0.0], radius: 20.0, height: 180.0, dead: false },
        );
        phys.world.update_queries();
        let combat = Combat::from_forms(fnv_combat::CombatForms::default());
        let parts = ActorParts::default();
        let player = Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 112.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        };
        let control = PlayerControl { weapon_out: true, ..Default::default() };
        let mut hud = HudMessage::default();
        let mut world = World::new();
        world.init_resource::<Messages<PlaySound>>();
        world.init_resource::<Messages<LoopSound>>();
        world.init_resource::<Messages<ActorFire>>();
        let mut sounds_state = bevy::ecs::system::SystemState::<Sounds>::new(&mut world);
        let mut sounds = sounds_state.get_mut(&mut world).unwrap();

        let mut v = VatsMode {
            phase: Phase::Marking,
            style: VatsStyle::Classic,
            queue: MarkQueue::new(15.0, 1, 10),
            ..Default::default()
        };
        v.classic.selected = Some(ClassicTarget::Actor(ACTOR));

        // 1. Run production `preview(...)` with `Phase4bBridge`: both vanilla whole-body and custom weakpoint appear.
        preview(
            &mut v,
            &combat,
            &parts,
            None,
            Some(&bridge),
            None,
            &mut sim,
            &mut phys,
            &player,
            &control,
            Some((ClassicTarget::Actor(ACTOR), 0)),
        );
        let custom_idx = v
            .preview
            .parts
            .iter()
            .position(|p| p.spot.custom_weakpoint == Some(tok.get()))
            .expect("preview must include registered custom weakpoint");
        let vanilla_idx = v
            .preview
            .parts
            .iter()
            .position(|p| p.spot.custom_weakpoint.is_none())
            .expect("preview must retain vanilla body part");

        // 2. Select the custom weakpoint and queue via the exact production `selected_preview_mark` -> `mark_actor` path.
        v.classic.part = custom_idx;
        let SelectedPreviewMark { target: ClassicTarget::Actor(a0), part: part0, point: pt0, custom: cw0 } =
            selected_preview_mark(&v).expect("custom weakpoint selection must resolve")
        else {
            panic!("expected actor target");
        };
        assert_eq!(a0, ACTOR);
        assert_eq!(cw0.as_ref().map(|c| c.token), Some(tok.get()));
        mark_actor(
            &mut v,
            &combat,
            &parts,
            None,
            &mut sim,
            &mut phys,
            &player,
            &mut hud,
            &mut sounds,
            a0,
            part0,
            pt0,
            false,
            cw0,
        );

        // 3. Also select the vanilla part and queue via the exact same path -> custom_weakpoint must be None.
        v.classic.part = vanilla_idx;
        let SelectedPreviewMark { target: ClassicTarget::Actor(a1), part: part1, point: pt1, custom: cw1 } =
            selected_preview_mark(&v).expect("vanilla selection must resolve")
        else {
            panic!("expected actor target");
        };
        assert!(cw1.is_none(), "vanilla selection must not carry a custom weakpoint token");
        mark_actor(
            &mut v,
            &combat,
            &parts,
            None,
            &mut sim,
            &mut phys,
            &player,
            &mut hud,
            &mut sounds,
            a1,
            part1,
            pt1,
            false,
            cw1,
        );

        // 4. Enter firing and inspect `active_shooting_part()` for both queued shots.
        v.phase = Phase::Firing;
        v.shooting = Some(0);
        let (target0, name0, tok0) = v.active_shooting_part().expect("shot 0 must be active");
        assert_eq!(target0, ACTOR);
        assert_eq!(name0, "Core Reactor");
        assert_eq!(tok0, Some(tok.get()));

        v.shooting = Some(1);
        let (target1, _name1, tok1) = v.active_shooting_part().expect("shot 1 must be active");
        assert_eq!(target1, ACTOR);
        assert_eq!(tok1, None, "vanilla queued shot must carry custom_weakpoint = None");

        // 5. Resolve live VATS damage using the queued token -> 3.0x multiplier & destroyed event.
        let (scaled, hp, destroyed) =
            VatsMode::resolve_codemod_vats_hit_by_token(&bridge, tok0.unwrap(), 20.0)
                .expect("queued custom weakpoint token must resolve");
        assert!((scaled - 60.0).abs() < 1e-3);
        assert_eq!(hp, 0.0);
        assert!(destroyed);
        let events = bridge.drain_events();
        assert!(events.iter().any(|e| matches!(e, EventV04::VatsPartHit { .. })));
        assert!(events.iter().any(|e| matches!(e, EventV04::VatsPartDestroyed { .. })));
    }

    #[test]
    fn distinct_vehicle_and_rig_ref_ids_preview_queue_and_resolve_object_impacts() {
        use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
        use fnv_codemod::owned_handles::HandleToken;
        use fnv_codemod::phase4b::{EventV04, Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget};

        const VEHICLE_REF: u32 = 0x0001_2345;
        const RIG_REF: u32 = 0x0001_2346;
        let vehicle_handle = HandleToken::new(99).unwrap();
        let rig_handle = HandleToken::new(107).unwrap();
        let veh_wp = HandleToken::new(920).unwrap();
        let rig_wp = HandleToken::new(921).unwrap();

        let bridge = crate::codemod_p4b::Phase4bBridge::new();
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "veh-rig-e2e-mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        // Bind distinct world-reference FormIDs to distinct Vehicle/Rig HandleTokens.
        bridge.bind_vehicle_ref(vehicle_handle, VEHICLE_REF);
        bridge.bind_rig_ref(rig_handle, RIG_REF);
        assert_eq!(bridge.vehicle_token_for_ref(99), None, "raw HandleToken must never alias as FormId");
        assert_eq!(bridge.vehicle_token_for_ref(VEHICLE_REF), Some(vehicle_handle));
        assert_eq!(bridge.rig_token_for_ref(RIG_REF), Some(rig_handle));

        bridge
            .execute(Phase4bCommand::RegisterVatsPart {
                owner: owner.clone(),
                token: veh_wp,
                target: VatsTarget::Vehicle(vehicle_handle),
                spec: VatsPartSpec {
                    part_id: "axle".into(),
                    display_name: "Front Axle".into(),
                    bone_or_node: "Axle_F".into(),
                    local_offset: [0.0, 0.0, 10.0],
                    hit_radius: 18.0,
                    hit_chance_mod: 0.0,
                    damage_mult: 2.5,
                    max_hp: 40.0,
                    destructible: true,
                },
            })
            .unwrap();
        bridge
            .execute(Phase4bCommand::RegisterVatsPart {
                owner,
                token: rig_wp,
                target: VatsTarget::Rig(rig_handle),
                spec: VatsPartSpec {
                    part_id: "core".into(),
                    display_name: "Power Core".into(),
                    bone_or_node: "Spine".into(),
                    local_offset: [0.0, 0.0, 15.0],
                    hit_radius: 14.0,
                    hit_chance_mod: 0.0,
                    damage_mult: 4.0,
                    max_hp: 30.0,
                    destructible: true,
                },
            })
            .unwrap();

        let script = ScriptState::over_no_plugins();
        let (forms, refs) = {
            let game = &script.rt.as_ref().unwrap().game;
            (game.world.forms, game.world.placed)
        };
        let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        let mut phys = PhysState::default();
        let box_verts = |c: [f32; 3]| {
            vec![
                [c[0] - 10.0, c[1] - 10.0, c[2] - 10.0],
                [c[0] + 10.0, c[1] - 10.0, c[2] - 10.0],
                [c[0] + 10.0, c[1] + 10.0, c[2] - 10.0],
                [c[0] - 10.0, c[1] + 10.0, c[2] - 10.0],
                [c[0] - 10.0, c[1] - 10.0, c[2] + 10.0],
                [c[0] + 10.0, c[1] - 10.0, c[2] + 10.0],
                [c[0] + 10.0, c[1] + 10.0, c[2] + 10.0],
                [c[0] - 10.0, c[1] + 10.0, c[2] + 10.0],
            ]
        };
        let box_idx = vec![
            [0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6],
            [0, 5, 1], [0, 4, 5], [2, 7, 3], [2, 6, 7],
            [0, 3, 7], [0, 7, 4], [1, 5, 6], [1, 6, 2],
        ];
        phys.world.add_static_trimesh(VEHICLE_REF, &box_verts([0.0, 140.0, 40.0]), &box_idx);
        phys.world.add_static_trimesh(RIG_REF, &box_verts([40.0, 140.0, 40.0]), &box_idx);
        phys.world.update_queries();

        let combat = Combat::from_forms(fnv_combat::CombatForms::default());
        let parts = ActorParts::default();
        let player = Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 112.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        };
        let control = PlayerControl { weapon_out: true, ..Default::default() };
        let mut hud = HudMessage::default();
        let mut world = World::new();
        world.init_resource::<Messages<PlaySound>>();
        world.init_resource::<Messages<LoopSound>>();
        world.init_resource::<Messages<ActorFire>>();
        let mut sounds_state = bevy::ecs::system::SystemState::<Sounds>::new(&mut world);
        let mut sounds = sounds_state.get_mut(&mut world).unwrap();

        let mut v = VatsMode {
            phase: Phase::Marking,
            style: VatsStyle::Classic,
            queue: MarkQueue::new(15.0, 1, 10),
            ..Default::default()
        };

        // 1. Preview & queue Vehicle weakpoint via ClassicTarget::Object(VEHICLE_REF) -> distinct HandleToken(99).
        v.classic.selected = Some(ClassicTarget::Object(VEHICLE_REF));
        preview(
            &mut v, &combat, &parts, None, Some(&bridge), None, &mut sim, &mut phys, &player, &control,
            Some((ClassicTarget::Object(VEHICLE_REF), 0)),
        );
        let veh_idx = v
            .preview
            .parts
            .iter()
            .position(|p| p.spot.custom_weakpoint == Some(veh_wp.get()))
            .expect("ClassicTarget::Object(VEHICLE_REF) preview must include Vehicle weakpoint via bound HandleToken(99)");
        v.classic.part = veh_idx;
        let SelectedPreviewMark { target: ClassicTarget::Object(o0), point: pt0, custom: cw0, .. } =
            selected_preview_mark(&v).expect("vehicle weakpoint selection must resolve")
        else {
            panic!("expected object target");
        };
        mark_object(&mut v, o0, pt0, None, None, &mut sim, &mut phys, &player, &mut hud, &mut sounds, cw0);

        // 2. Preview & queue Rig weakpoint via ClassicTarget::Object(RIG_REF) -> distinct HandleToken(107).
        v.classic.selected = Some(ClassicTarget::Object(RIG_REF));
        preview(
            &mut v, &combat, &parts, None, Some(&bridge), None, &mut sim, &mut phys, &player, &control,
            Some((ClassicTarget::Object(RIG_REF), 0)),
        );
        let rig_idx = v
            .preview
            .parts
            .iter()
            .position(|p| p.spot.custom_weakpoint == Some(rig_wp.get()))
            .expect("ClassicTarget::Object(RIG_REF) preview must include Rig weakpoint via bound HandleToken(107)");
        v.classic.part = rig_idx;
        let SelectedPreviewMark { target: ClassicTarget::Object(o1), point: pt1, custom: cw1, .. } =
            selected_preview_mark(&v).expect("rig weakpoint selection must resolve")
        else {
            panic!("expected object target");
        };
        mark_object(&mut v, o1, pt1, None, None, &mut sim, &mut phys, &player, &mut hud, &mut sounds, cw1);

        // 3. Enter firing, verify active_shooting_part() carries the distinct RefIds + weakpoint tokens,
        // and resolve BOTH projectile and melee object impacts!
        v.phase = Phase::Firing;
        v.shooting = Some(0);
        let (t0, _, tok0) = v.active_shooting_part().expect("vehicle shot active");
        assert_eq!(t0, VEHICLE_REF);
        assert_eq!(tok0, Some(veh_wp.get()));
        let proj_by = crate::combat::By {
            actor: FormId::PLAYER_REF,
            weapon: FormId(0x600),
            ammo: None,
            harmless: false,
            sure: None,
            vats: true,
            sneaking: false,
            vats_crit_roll: None,
            vats_dismember_roll: None,
            vats_weakpoint: Some((t0, tok0.unwrap())),
            sound: None,
        };
        let proj_dealt = crate::combat::resolve_projectile_vats_weakpoint_damage(
            Some(&bridge), &proj_by, FormId(VEHICLE_REF), 20.0,
        );
        assert!((proj_dealt - 50.0).abs() < 1e-3);
        let evs0 = bridge.drain_events();
        assert!(evs0.iter().any(|e| matches!(e, EventV04::VatsPartHit { .. })));
        assert!(evs0.iter().any(|e| matches!(e, EventV04::VatsPartDestroyed { .. })));

        v.shooting = Some(1);
        let (t1, _, tok1) = v.active_shooting_part().expect("rig shot active");
        assert_eq!(t1, RIG_REF);
        assert_eq!(tok1, Some(rig_wp.get()));
        let melee_dealt = crate::combat::resolve_melee_vats_weakpoint_damage(
            Some(&bridge), Some((t1, tok1.unwrap())), true, FormId(RIG_REF), 10.0,
        );
        assert!((melee_dealt - 40.0).abs() < 1e-3);
        let evs1 = bridge.drain_events();
        assert!(evs1.iter().any(|e| matches!(e, EventV04::VatsPartHit { .. })));
        assert!(evs1.iter().any(|e| matches!(e, EventV04::VatsPartDestroyed { .. })));
    }

    fn freeze_for_drink(app: &mut App) {
        use crate::control::{FrozenState, IdleHold};
        let frozen = FrozenState::from_control(app.world().resource::<PlayerControl>(), Some(app.world().resource::<MoveIntent>()));
        app.world_mut().resource_mut::<IdleHold>().frozen = Some(frozen);
    }

    /// [design, #8933] Drinking silently blocks entry and cancels active VATS
    /// without changing the weapon, view or aim during or after the drink.
    #[test]
    fn vats_refuses_entry_and_draw_while_drinking() {
        use crate::control::{enforce_locks, IdleHold, LockStats, Pov};
        use crate::pad::device::tests::{control_button, playing_app};
        use crate::{bindings::InputDevice, furniture::PlayerSeat, sim::test_world, tweaks::TweakSettings};
        use bevy::ecs::system::RunSystemOnce;
        use fnv_combat::fx::{FxForms, Sound};
        use fnv_phys::HitVolume;

        const GUN: FormId = FormId(0x690);
        const AMMO: FormId = FormId(0x691);
        const PROJ: FormId = FormId(0x692);
        const ACTOR_BASE: FormId = FormId(0x693);
        const TARGET: u32 = 0x590;

        let build_app = |style: VatsStyle, weapon_out: bool| {
            let mut weapon = test_world::item_base(GUN.0);
            weapon.sig = *b"WEAP";
            if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
                item.kind = fnv_sim::forms::ItemKind::Weapon;
                item.health = Some(100);
            }
            let mut ammo = test_world::item_base(AMMO.0);
            ammo.sig = *b"AMMO";
            if let fnv_sim::forms::BaseData::Item(item) = &mut ammo.data {
                item.kind = fnv_sim::forms::ItemKind::Ammo;
            }
            let mut actor = test_world::item_base(ACTOR_BASE.0);
            actor.sig = *b"NPC_";
            actor.data = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
            let mut target_ref = test_world::placed(TARGET, ACTOR_BASE.0);
            target_ref.sig = *b"ACHR";
            let mut sim = test_world::sim(vec![weapon, ammo, actor], vec![target_ref]);
            sim.world.add_item(FormId::PLAYER_REF, GUN, 1).unwrap();
            sim.world.add_item(FormId::PLAYER_REF, AMMO, 12).unwrap();
            sim.world.equip(FormId::PLAYER_REF, GUN).unwrap();

            let mut script = ScriptState::over_no_plugins();
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, ACTION_POINTS, 100.0).unwrap();
            });

            let mut forms = fnv_combat::CombatForms::default();
            forms.weapons.insert(
                GUN,
                fnv_combat::data::WeaponStats {
                    edid: Some("DrinkTestPistol".into()),
                    health: 100,
                    clip_size: 6,
                    ammo_use: 1,
                    anim_type: Some("Pistol - Ballistic (1 Hand)".into()),
                    ammo: Some(AMMO),
                    projectile: Some(PROJ),
                    projectile_count: 1,
                    action_points: Some(20.0),
                    ..Default::default()
                },
            );
            forms.ammo.insert(AMMO, fnv_combat::data::AmmoStats { clip_rounds: 1, ..Default::default() });
            forms.projectiles.insert(PROJ, fnv_combat::data::ProjectileStats { kind: Some("Missile".into()), speed: 2000.0, range: 4000.0, ..Default::default() });

            let mut phys = PhysState::default();
            phys.world.set_actor_volume(TARGET, HitVolume { feet: [200.0, 0.0, 0.0], radius: 20.0, height: 160.0, dead: false });
            phys.world.update_queries();

            let (mut app, pad) = playing_app(InputDevice::KeyboardMouse);
            app.world_mut().resource_mut::<PlayerControl>().weapon_out = weapon_out;
            app.insert_resource(style)
                .insert_resource(TweakSettings { vats_keeps_holstered: true, ..Default::default() })
                .init_resource::<VatsSlowdown>()
                .init_resource::<VatsMode>()
                .insert_resource(Combat::from_forms(forms))
                .insert_resource(WeaponAnim { ready: weapon_out, ..Default::default() })
                .init_resource::<ActorParts>()
                .insert_resource(sim)
                .insert_resource(script)
                .insert_resource(phys)
                .insert_resource(Player { heading: std::f32::consts::FRAC_PI_2, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
                .init_resource::<ControlLocks>()
                .init_resource::<IdleHold>()
                .init_resource::<LockStats>()
                .init_resource::<PlayerSeat>()
                .init_resource::<MoveIntent>()
                .init_resource::<HudMessage>()
                .add_message::<PlaySound>()
                .add_message::<LoopSound>()
                .add_message::<ActorFire>()
                .add_systems(Update, (enforce_locks, read_keys, update).chain().after(crate::control::read_controls));
            app.world_mut().run_system_once(crate::combat::equip_sync).unwrap();
            (app, pad)
        };

        for style in [VatsStyle::DeadEye, VatsStyle::Classic] {
            for weapon_out in [true, false] {
                let (mut app, pad) = build_app(style, weapon_out);
                let mut fx = FxForms::default();
                fx.sounds.insert(FormId(0x694), Sound { edid: Some("UIVATSEnterFail".into()), ..Default::default() });
                app.insert_resource(Sfx::new(fx));
                freeze_for_drink(&mut app);
                control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, true);
                app.update();
                let v = app.world().resource::<VatsMode>();
                assert_eq!(v.phase, Phase::Off, "style={style:?} weapon_out={weapon_out}: no entry while drinking");
                assert_eq!(v.stats.entered, 0);
                assert!(!v.draw_weapon && !v.drew_weapon, "style={style:?} weapon_out={weapon_out}: no draw while drinking");
                assert_eq!(v.stats.refused, 0, "style={style:?} weapon_out={weapon_out}: turned down silently, not refused");
                assert_eq!(app.world().resource::<PlayerControl>().weapon_out, weapon_out);
                assert!(app.world().resource::<HudMessage>().text().is_empty(), "no HUD message");
                assert!(app.world().resource::<Messages<PlaySound>>().is_empty(), "no fail sound");
            }
        }

        // [design, #8933] A drink between Classic target confirmation and the draw cancels the request.
        let (mut app, pad) = build_app(VatsStyle::Classic, false);
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, true);
        app.update();
        assert!(app.world().resource::<VatsMode>().draw_weapon, "target confirmed");
        assert!(!app.world().resource::<PlayerControl>().weapon_out);
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, false);
        freeze_for_drink(&mut app);
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.phase, Phase::Off);
        assert!(!v.draw_weapon && !v.drew_weapon, "pending draw consumed");
        assert!(!app.world().resource::<PlayerControl>().weapon_out);
        app.world_mut().resource_mut::<IdleHold>().frozen = None;
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Off);
        assert!(!app.world().resource::<PlayerControl>().weapon_out, "pending draw must not replay");

        // [design, #8933] Let VATS draw the gun so an unfired exit would normally holster it.
        let (mut app, pad) = build_app(VatsStyle::DeadEye, false);
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, true);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Drawing);
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Vats, false);
        app.world_mut().resource_mut::<WeaponAnim>().ready = true;
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.phase, Phase::Marking);
        assert_eq!(v.weapon.as_ref().map(|w| w.id), Some(GUN));
        assert!(v.drew_weapon);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().phase, Phase::Marking, "stays active without a drink");
        assert!(app.world().resource::<PlayerControl>().weapon_out);
        freeze_for_drink(&mut app);
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Jump, true);
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert_eq!(v.phase, Phase::Off);
        assert_eq!(v.last_end_reason.as_deref(), Some("the player is drinking"));
        let queued_holster = v.put_away;
        assert!(app.world().resource::<PlayerControl>().weapon_out);
        // A second frozen read_keys would silently consume a queued holster.
        app.world_mut().resource_mut::<IdleHold>().frozen = None;
        app.update();
        assert!(app.world().resource::<PlayerControl>().weapon_out, "no delayed holster");
        assert!(!queued_holster, "the drink must not queue a holster on exit");

        // Freeze during first-person playback with a return to third person pending.
        // Also exercise update alone so read_keys cannot mask a missing POV clear.
        for update_only in [false, true] {
            let (mut app, pad) = build_app(VatsStyle::Classic, true);
            app.world_mut().resource_mut::<TweakSettings>().first_person_vats = true;
            app.world_mut().resource_mut::<PlayerControl>().pov = Pov::First;
            let mut v = VatsMode::for_test_classic(Phase::Firing, None);
            v.pov_before = Some(Pov::Third);
            app.insert_resource(v);
            freeze_for_drink(&mut app);
            if update_only {
                app.world_mut().run_system_once(update).unwrap();
            } else {
                control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::QuickSave, true);
                app.update();
            }
            let v = app.world().resource::<VatsMode>();
            assert_eq!(v.phase, Phase::Off);
            assert_eq!(v.last_end_reason.as_deref(), Some("the player is drinking"));
            assert!(v.pov_before.is_none(), "pending POV discarded, update_only={update_only}");
            app.world_mut().resource_mut::<IdleHold>().frozen = None;
            app.update();
            assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First, "no delayed POV change");
        }
    }

    // Stop after read_keys so update cannot take the keys before the assertions.
    fn drink_keys_app(vats: VatsMode) -> (App, Entity) {
        use crate::control::{enforce_locks, IdleHold, LockStats};
        let (mut app, pad) = menu_key_app(crate::bindings::InputDevice::KeyboardMouse, vats);
        app.init_resource::<IdleHold>()
            .init_resource::<LockStats>()
            .init_resource::<crate::furniture::PlayerSeat>()
            .add_systems(Update, enforce_locks.after(crate::control::read_controls).before(read_keys));
        (app, pad)
    }

    #[test]
    fn drinking_discards_vats_block_and_target_input() {
        use crate::{bindings::InputDevice, pad::device::tests::control_button};

        // Check both a held Block and a release inside the unmark tap window.
        for release in [false, true] {
            let (mut app, pad) = drink_keys_app(VatsMode::for_test_dead_eye(Phase::Marking));
            control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Block, true);
            app.update();
            assert!(app.world().resource::<VatsMode>().block_at.is_some());
            freeze_for_drink(&mut app);
            if release {
                control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::Block, false);
            }
            app.update();
            let v = app.world().resource::<VatsMode>();
            assert!(v.block_at.is_none());
            assert!(!v.keys.unmark);
        }

        let (mut app, pad) = drink_keys_app(VatsMode::for_test_classic(Phase::Marking, None));
        freeze_for_drink(&mut app);
        control_button(&mut app, pad, InputDevice::KeyboardMouse, Control::SlideRight, true);
        app.update();
        assert_eq!(app.world().resource::<VatsMode>().keys.target_step, 0);
    }

    /// [design, #8933] A drink can catch the firing tweaks either on the way in or on the way out.
    #[test]
    fn drinking_discards_vats_firing_and_exit_overrides() {
        use crate::{control::{IdleHold, Pov}, tweaks::TweakSettings};
        use bevy::ecs::system::RunSystemOnce;

        let (mut app, _) = drink_keys_app(VatsMode::default());
        app.insert_resource(TweakSettings { first_person_vats: true, vats_keeps_holstered: true, ..Default::default() });
        let mut v = VatsMode::for_test_classic(Phase::Firing, None);
        v.weapon = Some(InHand { id: FormId(1), reach: REACH, style: AttackStyle::Single, melee_reach: 0.0, sight_fov: 55.0, skill: 50.0, hit: HitTuning::default(), special: None });
        v.drew_weapon = true;
        app.insert_resource(v);
        let mut control = app.world_mut().resource_mut::<PlayerControl>();
        control.weapon_out = true;
        control.pov = Pov::Third;
        freeze_for_drink(&mut app);
        app.update();
        let control = app.world().resource::<PlayerControl>();
        assert_eq!(control.pov, Pov::Third);
        assert!(!control.aiming);
        assert!(app.world().resource::<VatsMode>().pov_before.is_none());

        app.world_mut().resource_mut::<IdleHold>().frozen = None;
        app.update();
        let control = app.world().resource::<PlayerControl>();
        assert_eq!(control.pov, Pov::First);
        assert!(control.aiming);
        app.world_mut().run_system_once(|mut v: ResMut<VatsMode>, mut s: Sounds| end(&mut v, "done", &mut s)).unwrap();
        let v = app.world().resource::<VatsMode>();
        assert!(v.put_away);
        assert_eq!(v.pov_before, Some(Pov::Third));
        assert_eq!(v.sights_up, Some(true));
        freeze_for_drink(&mut app);
        app.update();
        let v = app.world().resource::<VatsMode>();
        assert!(!v.put_away && v.pov_before.is_none());
        assert!(v.sights_up.is_none());
        let control = app.world().resource::<PlayerControl>();
        assert!(control.weapon_out);
        assert_eq!(control.pov, Pov::First);
        app.world_mut().resource_mut::<IdleHold>().frozen = None;
        app.update();
        let control = app.world().resource::<PlayerControl>();
        assert!(control.weapon_out);
        assert_eq!(control.pov, Pov::First);
    }
}
