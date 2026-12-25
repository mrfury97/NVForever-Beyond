//! The Pip-Boy glance, the live Pip-Boy (NVForever's own [design: in place of the Realtime
//! Pip-Boy Map, Real Time Equipment and Holo Panel mods, which need a script extender and
//! fight the Pip-Boy menus]): the Pip-Boy Glance control (unbound until the player binds it on
//! the Controls tab, `crate::bindings`) raises the **whole Pip-Boy** while the player keeps
//! walking, with no pause. Tab (Menu Mode) stays the full, paused Pip-Boy.
//!
//! - **It is the full Pip-Boy.** The glance opens the player's inventory model as the full
//!   Pip-Boy does (`crate::menu::ActiveMenu`, `Mode::Inventory`) but marks it live
//!   ([`crate::menu::LiveMenu`], [`super::PipBoy::live`]); every page, tab and action of the
//!   full Pip-Boy then runs unchanged: STATS (Status, S.P.E.C.I.A.L., Skills, Perks, General,
//!   with the hints' items), ITEMS (equip, use, drop, repair, mod, the hotkey panel) and DATA
//!   (the maps with their drag and zoom, markers and fast travel, Quests, Notes, Radio). Their
//!   own systems draw into the same image and read the same pointer, so nothing here draws
//!   or acts for them.
//! - **The game goes on.** The state stays `PlayState::Playing` (`crate::menu::keep_menu_state`
//!   leaves it), so the world, the physics, the AI and the game clock run. The scripts' game
//!   is told of no open menu (`Game::menu` stays empty: `GetMenuMode` reads 0, GameMode blocks
//!   run on) [design], but `GetPipBoyMode` reads what the full Pip-Boy's does (2, 3, 4, then 0,
//!   `super::pipboy_mode`), so a mod that branches on it at a use gets the same branch from
//!   here as from the full Pip-Boy; the HUD, the prompt and the screen blood are left as they are.
//! - **The arm.** The same first-person clip as the full Pip-Boy (`super::RAISE_CLIP`), held at
//!   [`GLANCE_HOLD`] instead of its `Hit` key ([`super::PipBoy::hold`]), so the screen stays
//!   lower in the view and the world is seen over it [design]; going down it plays on from the
//!   matching point after `Hit`. The view is first person while it is up and goes back to
//!   what it was. [`Glance`] mirrors its phase and clip for the body (nvforever
//!   `player_body.rs`: the check clip, the arm's view, the weapon hidden) and the crosshair.
//! - **When.** Only while playing: no menu open, the game not paused, a Pip-Boy worn and the
//!   Use Pip-Boy setting on, and the NVF Features setting Pip-Boy Glance on. A script's
//!   Pip-Boy lock, furniture holding the player, a conversation or a loading screen put it
//!   down at once; the pause menu opened over it (Esc) holds it up, as it was, until Continue
//!   (`crate::pause::OverPipBoy`, #8986); the No Pip-Boy In Combat tweak bars it as it bars Tab.
//! - **Input** [design]: the glance is an input mode. While it is up the pointer is free (the
//!   view does not turn with the mouse; walking and the movement keys go on) and it holds the
//!   game's other controls except those that leave the game or save
//!   ([`crate::bindings::ControlHold::glance_keeps`]), so a click is not an attack and E is
//!   not Activate. The pages read their keys through [`crate::pad::PageKeys`], which does not
//!   see the walking keys and the glance's tab keys as the player bound them
//!   ([`crate::pad::LiveKeys`]): W, A, S and D walk and are not rows and tabs, the arrows are.
//!   Q and E (Controls: Glance: Previous Page and Next Page, free to share a key with a game
//!   control) change the page, round; Left and Right change the page's tabs; F1, F2 and F3
//!   show the pages. In third person, where the screen is drawn small with no device beside it,
//!   a row of STATS, ITEMS and DATA buttons over the screen shows a page with a left click
//!   ([`PageButton`], #6622); it lies off the screen, so the click never reaches the page. Pointer, wheel,
//!   drag and click are the pages' own. The glance key again puts it down; Esc (Start) opens the
//!   pause menu over it (#8986); Tab makes it the full Pip-Boy (the game pauses, the arm comes
//!   on up).
//! - **Putting itself down.** Fast travel from the DATA page's map goes through the page's
//!   own close, so the travel plays as it does outside the Pip-Boy. Using an aid item, equipping
//!   or taking off clothes and weapons, reading notes and books keep it up [design, #5023]. An
//!   aid item's use animation (a mod's, as Hit - B42 Inject) waits for the glance to be put
//!   down: the live Pip-Boy reports the Pip-Boy's mode as the full one does, so the mod plays
//!   it as it does from the full Pip-Boy, once the arm is away.
//! - Logged: `pipboy glance: up`, `pipboy glance: down`, `pipboy glance: down (it gives way)`,
//!   `pipboy glance: down (fast travel)`, `pipboy glance: the full Pip-Boy`.

use super::data::travel::FastTravelGo;
use super::{Page, Phase, PipBoy, PipBoyInput, UsePipBoy};
use crate::bindings::{Control, ControlHold, ControlInput};
use crate::control::{ControlLocks, PlayerControl};
use crate::menu::model::{MenuModel, Mode};
use crate::menu::{ActiveMenu, FreshMenu, LiveMenu};
use crate::sim::SimState;
use crate::PlayState;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use fnv_sim::FormId;

/// Where the arm is held while the glance is up, seconds into the raise clip: before the
/// clip's `Hit` (0.333 s, the screen straight before the eye) [design: the screen low and
/// left in the view, the world seen over it; tuned against a reference screenshot,
/// together with the arms' wider view while the glance is up (nvforever `player_body.rs`
/// `GLANCE_FOV`)].
pub const GLANCE_HOLD: f32 = 0.31;

/// The setting's key (`crate::settings`).
pub const SETTING_KEY: &str = "PipBoyGlance";

/// The keys of the glance's two size rows (NVF Features › Gameplay, `crate::settings`, #6621): the screen
/// held on the arm in first person, and the flat screen drawn in the lower left in third person
/// (`super::glance_flat`).
pub const SIZE_FIRST_KEY: &str = "pipboy-glance-size-first-person";
/// See [`SIZE_FIRST_KEY`].
pub const SIZE_THIRD_KEY: &str = "pipboy-glance-size-third-person";

/// The sizes the two rows offer, against the glance's own size (1, the look before the rows)
/// [design, #6621: small enough to keep the world in view, large enough to read on a small or
/// far screen; six choices, so a list].
pub const SIZES: [f32; 6] = [0.7, 0.85, 1.0, 1.15, 1.3, 1.5];

/// The glance's size in first and in third person (#6621), each one of [`SIZES`]: 1 keeps the
/// look it had before the rows. Read by nvforever `player_body.rs` (the arm's lens, through
/// [`first_person_frame`]) and `super::flat_screen` (the flat image, [`third_person_scale`]).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct GlanceSize {
    pub first_person: f32,
    pub third_person: f32,
}

impl Default for GlanceSize {
    fn default() -> Self {
        GlanceSize { first_person: 1.0, third_person: 1.0 }
    }
}

/// The view's vertical field of view (radians) the first-person glance's place was tuned at:
/// the game's default field of view, 75 degrees across 4:3 [design: `player_body.rs`
/// `GLANCE_SHIFT` was picked at nvforever's `--fov` default, 75]. See [`fov_share`].
pub fn tuned_vfov() -> f32 {
    crate::free_cam::vertical_fov(75.0)
}

/// How far the first-person glance's shift is stretched at a view of vertical field of view
/// `vfov` (radians) so that it lands on the same part of the screen as at [`tuned_vfov`]: 1
/// there. The arm itself is drawn the same share of the screen at any field of view (its lens
/// magnification divides the view's out, `player_body::arms_magnification`), but the shift is a
/// distance across the view at the arm's depth, which the screen shows smaller as the view
/// widens; stretched by the ratio of the half-angles' tangents it shows the same [design, #6621:
/// the glance stays in the lower left at a wide or narrow field of view].
pub fn fov_share(vfov: f32) -> f32 {
    let tuned = tuned_vfov();
    if !vfov.is_finite() || vfov <= 0.0 || vfov >= std::f32::consts::PI || vfov == tuned {
        return 1.0;
    }
    (vfov / 2.0).tan() / (tuned / 2.0).tan()
}

/// The first-person glance's lens scale and shift (`player_body.rs` `GLANCE_SCALE`,
/// `GLANCE_SHIFT`, passed in as `scale` and `shift`) for the size chosen and a view of vertical
/// field of view `vfov` (radians): the scale times the size, so the screen is drawn that much
/// bigger or smaller; the shift kept on the same part of the screen at any field of view
/// ([`fov_share`]). At size 1 and the default field of view they are as given.
pub fn first_person_frame(scale: f32, shift: Vec2, size: f32, vfov: f32) -> (f32, Vec2) {
    (scale * fit_size(size), shift * fov_share(vfov))
}

/// The third-person (flat) glance's size against the screen menu's: `base`
/// (`super::GLANCE_FLAT_SCALE`) times the size chosen.
pub fn third_person_scale(base: f32, size: f32) -> f32 {
    base * fit_size(size)
}

/// `size` as one of [`SIZES`]' range: a stray number (an edited INI) cannot hide the glance or
/// blow it up past the largest choice.
fn fit_size(size: f32) -> f32 {
    if size.is_finite() {
        size.clamp(SIZES[0], SIZES[SIZES.len() - 1])
    } else {
        1.0
    }
}

fn size_names() -> Vec<String> {
    SIZES.iter().map(|s| format!("{:.0}%", s * 100.0)).collect()
}

fn size_name(size: f32) -> String {
    size_names()[crate::settings::nearest(&SIZES, size)].clone()
}

/// A choice of the size rows from its name, or (an INI edited by hand) a number: a share
/// (1.15) or a percentage (115).
fn size_of(text: &str) -> Option<f32> {
    crate::settings::choice_of(text, &size_names(), |v| crate::settings::nearest(&SIZES, if v > 2.0 { v / 100.0 } else { v })).map(|i| SIZES[i])
}

fn first_chosen(w: &World) -> String {
    size_name(w.resource::<GlanceSize>().first_person)
}

fn third_chosen(w: &World) -> String {
    size_name(w.resource::<GlanceSize>().third_person)
}

fn take_first(w: &mut World, text: &str) -> bool {
    size_of(text).map(|s| w.resource_mut::<GlanceSize>().first_person = s).is_some()
}

fn take_third(w: &mut World, text: &str) -> bool {
    size_of(text).map(|s| w.resource_mut::<GlanceSize>().third_person = s).is_some()
}

/// The glance's setting, and the arm's phase as the body and the crosshair read it: a mirror of
/// the Pip-Boy's while it is the live one ([`mirror`]).
#[derive(Resource, Debug)]
pub struct Glance {
    /// The setting (NVF Features: Pip-Boy Glance).
    pub on: bool,
    pub phase: Phase,
    /// Seconds into the raise clip ([`GLANCE_HOLD`] while up).
    pub clip_time: f32,
}

impl Default for Glance {
    fn default() -> Self {
        Glance { on: false, phase: Phase::Down, clip_time: 0.0 }
    }
}

impl Glance {
    /// Whether any of the arm shows.
    pub fn shown(&self) -> bool {
        self.phase != Phase::Down
    }

    /// Up or coming up: the glance holds the game's controls.
    pub fn open(&self) -> bool {
        matches!(self.phase, Phase::Raising | Phase::Up)
    }
}

/// Where the first-person arm's Pip-Boy clip is: the full Pip-Boy's on the arm, else the
/// glance's (nvforever `player_body.rs`). The live Pip-Boy is the full one's, held lower.
pub fn arm_clip(pip: &PipBoy, glance: &Glance) -> Option<f32> {
    if pip.on_arm() {
        Some(pip.clip_time)
    } else {
        glance.shown().then_some(glance.clip_time)
    }
}

/// What the glance is doing, as the third-person body shows it (nvforever
/// `pipboy_check.rs`). The full Pip-Boy (Tab) has no check: the body does what it does on
/// main.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Check {
    #[default]
    None,
    /// The glance (`Glance`).
    Glance,
}

impl Check {
    /// This game's player's: the glance, only while it is up or coming up (which needs its
    /// settings row on and its key used, `allowed`).
    pub fn of(glance: &Glance) -> Check {
        if glance.open() {
            Check::Glance
        } else {
            Check::None
        }
    }
}

/// How far the live Pip-Boy's arm is turned (radians, in the view's frame: yaw about the up axis, pitch about the
/// right axis) so that its screen faces the eye, whatever the clip's pose: measured from the screen's posed
/// triangles' normal against the ray to the eye by nvforever `pipboy_arm::face_eye` (before the body is posed), applied by
/// `player_body` [design, #5023: the screen angles away from the viewer]. Zero unless the live
/// Pip-Boy is up.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct GlanceFace {
    pub yaw: f32,
    pub pitch: f32,
    /// Where the screen's middle lies, in the arm's frame about the eye (x right, y ahead, z up): the point the
    /// turn is made about, so the device turns in place.
    pub centre: [f32; 3],
    /// The share of the turn `player_body` did not apply in the pose last measured: 1 less the rise's ease,
    /// 0 once the arm is up. The screen measured while the arm comes up is turned only that much less, so
    /// [`face_step_within`] measures it as it would be with the whole turn: without it the turn wound up
    /// while the arm rose and overshot as the ease reached 1, then settled back (#5935).
    pub lag: f32,
}

/// The most the live Pip-Boy's arm turns in a frame to face the eye, radians (about 7 degrees: the usual 35 degrees
/// are made in a tenth of a second) [design].
pub const FACE_STEP: f32 = 0.12;

/// One step of the correction: the heading and the elevation (radians, in the view's frame: x right, y up,
/// z towards the eye) of the screen's normal `n` and of the direction `to_eye`, the turn so far, and the new turn
/// and the angle between the two directions (degrees). The arm turns by `gain` of what is left each frame.
pub fn face_step(face: GlanceFace, n: [f32; 3], to_eye: [f32; 3], gain: f32) -> (GlanceFace, f32) {
    face_step_within(face, n, to_eye, gain, FACE_STEP)
}

/// [`face_step`] with the most it may turn in a frame given: the arm coming up is turned all the way
/// in each frame, so that it faces the eye when it is in view however slow the frames are.
pub fn face_step_within(face: GlanceFace, n: [f32; 3], to_eye: [f32; 3], gain: f32, most: f32) -> (GlanceFace, f32) {
    let heading = |v: [f32; 3]| v[0].atan2(v[2]);
    let elevation = |v: [f32; 3]| v[1].atan2(v[0].hypot(v[2]));
    // The normal as the whole turn would leave it: a yaw turns it towards a greater heading, a pitch to a
    // lower elevation, and `lag` of the turn was not applied (#5935).
    let lag = face.lag.clamp(0.0, 1.0);
    let (n_heading, n_elevation) = (heading(n) + lag * face.yaw, elevation(n) - lag * face.pitch);
    let dot = (n[0] * to_eye[0] + n[1] * to_eye[1] + n[2] * to_eye[2]) / ((n[0].powi(2) + n[1].powi(2) + n[2].powi(2)).sqrt() * (to_eye[0].powi(2) + to_eye[1].powi(2) + to_eye[2].powi(2)).sqrt()).max(1e-9);
    let angle = dot.clamp(-1.0, 1.0).acos().to_degrees();
    // At most [`FACE_STEP`] a frame: one bad reading (a screen not yet posed) cannot throw the arm out of the view.
    let step = |d: f32| (gain * d).clamp(-most, most);
    let yaw = (face.yaw + step(heading(to_eye) - n_heading)).clamp(-1.3, 1.3);
    let pitch = (face.pitch + step(n_elevation - elevation(to_eye))).clamp(-0.9, 0.9);
    (GlanceFace { yaw, pitch, ..face }, angle)
}

/// Which screens of the arm coming up are measured, degrees [design]: the steepest the screen's normal may point
/// up or down from the view's level, and the most the screen may be off the ray to the eye. For most of the rise
/// the clip holds the screen with its back or its edge to the eye, or its normal nearly straight up or down:
/// there its heading and elevation say nothing of the turn the screen needs (a reading 88 degrees off asked for
/// a turn of 220 degrees), and measured as the whole turn (`GlanceFace::lag`) such readings set the turn at its
/// ends, the arm coming up turned 50 to 75 degrees the wrong way. The screen of the arm nearly up reads 35 to 40
/// degrees off the eye before any turn, which is the turn it needs, well within both
/// [design: NVForever's smoke pipboy-glance-equip-holds-arm, 2026-12-11, a reading each frame of the rise].
pub const RISE_READ_STEEPEST: f32 = 60.0;
/// See [`RISE_READ_STEEPEST`].
pub const RISE_READ_MOST: f32 = 60.0;

/// One step of the correction while the arm comes up, measured as the whole turn: from a screen that faces the
/// eye (`n`, the screen's posed normal as measured, either side) within [`RISE_READ_MOST`], its normal within
/// [`RISE_READ_STEEPEST`] of level, by the share of the rise made (`1 - lag`): the clip still moves the screen
/// early in the rise, so the readings nearest the end count most. `None` for a reading not taken: the turn found
/// so far holds.
pub fn face_rising(face: GlanceFace, n: [f32; 3], to_eye: [f32; 3]) -> Option<(GlanceFace, f32)> {
    let dot = n[0] * to_eye[0] + n[1] * to_eye[1] + n[2] * to_eye[2];
    let steep = n[1].atan2(n[0].hypot(n[2])).abs().to_degrees();
    let gain = 1.0 - face.lag.clamp(0.0, 1.0);
    let (next, angle) = face_step_within(face, n, to_eye, gain, 1.3);
    (dot > 0.0 && steep <= RISE_READ_STEEPEST && angle <= RISE_READ_MOST).then_some((next, angle))
}

pub(super) fn setup(app: &mut App) {
    app.init_resource::<GlanceFace>().init_resource::<GlanceSize>().init_resource::<Glance>().init_resource::<ControlHold>().init_resource::<crate::pad::LiveKeys>();
    crate::settings::add_setting(
        app,
        crate::settings::Setting {
            key: SETTING_KEY,
            group: crate::pause::GROUP_MENUS,
            label: "Pip-Boy glance",
            note: "On: the Pip-Boy Glance key (bind in Controls) raises the whole Pip-Boy as you keep moving, no pause. Q/E pages, Left/Right tabs, Tab the full Pip-Boy.",
            switches: "",
            get: |w| w.resource::<Glance>().on,
            set: |w, on| w.resource_mut::<Glance>().on = on,
            slider: None,
        },
    );
    let size_row = |key: &'static str, label: &'static str, note: &'static str| crate::settings::Setting { key, group: crate::pause::GROUP_MENUS, label, note, switches: "", get: |_| false, set: |_, _| {}, slider: None };
    crate::settings::add_choice_list(
        app,
        size_row(SIZE_FIRST_KEY, "Pip-Boy glance size, first person", "How big the Pip-Boy glance's screen is drawn on the arm in first person. It keeps its place at any field of view."),
        crate::settings::ChoiceList { names: |_| size_names(), chosen: first_chosen, pick: take_first, save: first_chosen, load: take_first, ask_keep: false },
    );
    crate::settings::add_choice_list(
        app,
        size_row(SIZE_THIRD_KEY, "Pip-Boy glance size, third person", "How big the Pip-Boy glance's screen is drawn in the lower left in third person."),
        crate::settings::ChoiceList { names: |_| size_names(), chosen: third_chosen, pick: take_third, save: third_chosen, load: take_third, ask_keep: false },
    );
}

/// What may keep the glance from coming up or staying up, read together.
#[derive(SystemParam)]
pub(super) struct Gate<'w> {
    state: Res<'w, State<PlayState>>,
    paused: Res<'w, crate::pause::Paused>,
    over: Option<Res<'w, crate::pause::OverPipBoy>>,
    use_pipboy: Res<'w, UsePipBoy>,
    locks: Option<Res<'w, ControlLocks>>,
    seat: Option<Res<'w, crate::furniture::PlayerSeat>>,
    tweaks: Option<Res<'w, crate::tweaks::TweakSettings>>,
    after: Option<Res<'w, crate::after_combat::AfterCombat>>,
}

/// Whether the glance may be up now. A script's Pip-Boy lock holds it as it holds the
/// full Pip-Boy [documented: GECK wiki DisablePlayerControls, PipboyFlag]; a knocked down
/// or dead player has every lock on (`crate::script::ScriptState::locks`), furniture
/// holding the player ([`crate::furniture::PlayerSeat`]) leaves no arm free [design], and the
/// player's No Pip-Boy In Combat tweak bars the glance as it bars the Pip-Boy.
#[allow(clippy::too_many_arguments)]
fn allowed(glance: &Glance, state: PlayState, paused: bool, use_pipboy: &UsePipBoy, wears: bool, control: &PlayerControl, locks: ControlLocks, seated: bool, combat_barred: bool) -> bool {
    glance.on
        && state == PlayState::Playing
        && !paused
        && use_pipboy.on
        && wears
        && control.portrait.is_none()
        && !control.cinematic
        && !locks.pipboy
        && !seated
        && !combat_barred
}

/// The Pip-Boy Glance control raises and lowers the live Pip-Boy; anything that leaves no room
/// for it puts it down. Runs before the full Pip-Boy follows the menus (`super::follow_menu`),
/// which raises and lowers the arm for the open inventory, live or not.
#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    input: ControlInput,
    gate: Gate,
    mut sim: Option<ResMut<SimState>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    (mut active, mut fresh, mut live): (ResMut<ActiveMenu>, ResMut<FreshMenu>, ResMut<LiveMenu>),
    mut pip: ResMut<PipBoy>,
    mut control: ResMut<PlayerControl>,
    glance: Res<Glance>,
    mut next: ResMut<NextState<PlayState>>,
    mut taken: ResMut<super::KeysTaken>,
) {
    let locks = gate.locks.as_deref().copied().unwrap_or_default();
    let seated = gate.seat.as_ref().is_some_and(|s| s.hold.is_some());
    let barred = gate.tweaks.as_ref().is_some_and(|t| t.no_pipboy_in_combat) && gate.after.as_ref().is_some_and(|a| a.fighting);
    let state = *gate.state.get();
    let wears = sim.as_deref().is_some_and(super::wears_pipboy);
    let ok = allowed(&glance, state, gate.paused.0, &gate.use_pipboy, wears, &control, locks, seated, barred);
    // The live menu is over once the arm is down again; a menu opened the usual way
    // (`crate::menu::open_menus`) cleared it already.
    if live.0 && active.0.is_none() && pip.phase == Phase::Down {
        live.0 = false;
    }
    // A menu that is not the glance's inventory (a co-op trade's barter screen, opened while the
    // arm lowers) is not the live one either.
    if live.0 && active.0.as_ref().is_some_and(|m| m.mode != Mode::Inventory) {
        live.0 = false;
    }
    if pip.live != live.0 {
        pip.live = live.0;
    }
    // The pause menu opened over the live Pip-Boy (`crate::pause::OverPipBoy`, #8986): it
    // waits up, as it was, until Continue goes back to it; its keys are the pause menu's.
    if live.0 && active.0.is_some() && gate.paused.0 && gate.over.as_deref().is_some_and(|o| o.live()) {
        return;
    }
    let pressed = input.just_pressed(Control::PipBoyGlance);
    if live.0 && active.0.is_some() {
        if !ok {
            // The pause menu, a conversation, a script's lock...: the arm goes down.
            active.0 = None;
            info!("pipboy glance: down (it gives way)");
        } else if pressed {
            active.0 = None;
            info!("pipboy glance: down");
        } else if input.just_pressed(Control::MenuMode) {
            // Tab: the full Pip-Boy, paused, the arm on up to the full hold.
            live.0 = false;
            pip.live = false;
            next.set(PlayState::Menu);
            // This Tab is spent: `close_keys` runs later this frame and would close what it opened.
            taken.take();
            // The scripts see the Pip-Boy as a menu now, as when it is opened the usual way.
            if let Some(m) = active.0.as_ref().map(|m| m.mode) {
                crate::script::engine_menu_opened_in_world(script.as_deref_mut(), sim.as_deref_mut(), m);
            }
            // A glance kept in third person (`super::keeps_view`): the full Pip-Boy is on the arm in first person,
            // as from Tab, and the view goes back to third person when it is put down.
            if pip.frame == super::Frame::Device && control.pov == crate::control::Pov::Third {
                pip.saved_pov = Some(control.pov);
                control.pov = crate::control::Pov::First;
                control.orbit = default();
            }
            info!("pipboy glance: the full Pip-Boy");
        }
        return;
    }
    let free = pip.phase == Phase::Down && pip.warming.is_none() || (live.0 && pip.phase == Phase::Lowering);
    if pressed && ok && active.0.is_none() && free {
        let (Some(mut sim), mut script) = (sim, script) else { return };
        match MenuModel::open_inventory(&mut sim.world) {
            Ok(mut m) => {
                if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                    crate::menu::sync_ysi_model(&mut m, &mut rt.game);
                }
                active.0 = Some(m);
                fresh.0 = true;
                live.0 = true;
                pip.live = true;
                info!("pipboy glance: up, {} {}", pip.page.title(), pip.page.tabs()[pip.tab()]);
            }
            Err(e) => warn!("pipboy glance: the inventory cannot be read: {e}"),
        }
    }
}

/// The live Pip-Boy goes down for fast travel (the DATA page's own close already sends the menu away,
/// `super::data::travel::go`; here the arm is not left waiting for a frame) [design, #5023]. A used aid
/// item does not put it down: it reports the Pip-Boy's mode as the full one does
/// ([`super::pipboy_mode`]), so a mod that animates the use (Hit - B42 Inject) takes its Pip-Boy branch
/// and plays only once the arm is away, as from the full Pip-Boy (#5198 review;
/// docs/spec-notes/ext-knvse.md §B42 Inject's aid-use path).
pub(super) fn lower_on_events(mut travel: MessageReader<FastTravelGo>, mut active: ResMut<ActiveMenu>, live: Res<LiveMenu>) {
    let going = travel.read().count() > 0;
    if !live.0 || active.0.as_ref().is_none_or(|m| m.mode != Mode::Inventory) {
        return;
    }
    if going {
        active.0 = None;
        info!("pipboy glance: down (fast travel)");
    }
}

/// A stamp of what the player carries: the items and their counts, and what is worn. It changes when
/// anything adds, removes, equips or takes off an item.
fn inventory_stamp(world: &mut fnv_sim::World<'_>) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let inv = world.get(FormId::PLAYER_REF).ok()?.inventory.as_ref()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (item, _, count) in inv.groups() {
        (item.0, count).hash(&mut hasher);
    }
    for worn in inv.equipped_iter() {
        worn.0.hash(&mut hasher);
    }
    Some(hasher.finish())
}

/// The live Pip-Boy reads the inventory again when the player's inventory changes (a script or the
/// game adds or removes an item while it is up), keeping each column's selection, so no row is missing
/// and none acts on an item that is gone [design, #5023].
pub(super) fn refresh_inventory(sim: Option<ResMut<SimState>>, script: Option<ResMut<crate::script::ScriptState>>, mut active: ResMut<ActiveMenu>, live: Res<LiveMenu>, mut seen: Local<Option<u64>>) {
    if !live.0 || active.0.as_ref().is_none_or(|m| m.mode != Mode::Inventory) {
        *seen = None;
        return;
    }
    let Some(mut sim) = sim else { return };
    let Some(now) = inventory_stamp(&mut sim.world) else { return };
    // The first look is of the model just opened.
    if seen.replace(now).is_none_or(|before| before == now) {
        return;
    }
    let Some(m) = active.0.as_mut() else { return };
    match m.refresh(&mut sim.world) {
        Ok(()) => {
            if let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) {
                crate::menu::sync_ysi_model(m, &mut rt.game);
            }
        }
        Err(e) => warn!("pipboy glance: the inventory cannot be read again: {e}"),
    }
}

/// Q and E, the glance's own controls ([`Control::GlancePagePrev`] and
/// [`Control::GlancePageNext`], read only while the live Pip-Boy is up, so they may share a key
/// with a game control, which is held meanwhile): the previous and next page, STATS, ITEMS,
/// DATA, round [design, #5023]. Left and Right step the page's own tabs, as on the full
/// Pip-Boy (`super::keys`).
pub(super) fn tab_keys(input: ControlInput, pip: Res<PipBoy>, prompt: Res<crate::menu::PromptKeys>, active: Res<ActiveMenu>, taken: Res<super::KeysTaken>, mut out: MessageWriter<PipBoyInput>) {
    // "How many?" and the pages' text fields have the keys, as for the pages' own keys.
    if !(pip.live && pip.open()) || prompt.held(&active) || taken.taken() {
        return;
    }
    for (c, by) in [(Control::GlancePagePrev, -1), (Control::GlancePageNext, 1)] {
        if input.just_pressed(c) {
            out.write(PipBoyInput::Page(step_page(pip.page, by)));
        }
    }
}

/// The page `by` buttons along from `page`, going round.
fn step_page(page: Page, by: i32) -> Page {
    let at = Page::ALL.iter().position(|p| *p == page).unwrap_or(0) as i32;
    Page::ALL[(at + by).rem_euclid(Page::ALL.len() as i32) as usize]
}

// ---- The page buttons over the third-person glance's small screen (#6622) -----------------

/// One of the page buttons drawn in a row over the live Pip-Boy's small screen in third person
/// (`super::flat_screen`, [`super::glance_flat`]): there is no device in view whose STATS, ITEMS and
/// DATA buttons the mouse could click, so the row stands in for them [design, #6622: the full
/// Pip-Boy's page buttons sit on the device beside its screen; here the row sits over the screen,
/// clear of the HUD under it].
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageButton(pub Page);

/// The row's height, as a share of the small screen's height [design].
pub const BUTTON_ROW_H: f32 = 0.09;
/// The room between the row's foot and the screen's top, a share of the screen's height [design].
pub const BUTTON_ROW_GAP: f32 = 0.015;
/// The room between two buttons, a share of the screen's width [design].
pub const BUTTON_GAP: f32 = 0.015;

/// Where each page's button lies, as shares of the small screen's size from its top left (x
/// across its width, y down its height; the row is over the screen, so its y are below 0): the
/// three pages in the device's order, equal, across the screen's width.
pub fn button_boxes() -> [(Page, Rect); 3] {
    let w = (1.0 - BUTTON_GAP * (Page::ALL.len() as f32 - 1.0)) / Page::ALL.len() as f32;
    let (top, foot) = (-(BUTTON_ROW_GAP + BUTTON_ROW_H), -BUTTON_ROW_GAP);
    let mut i = 0.0;
    Page::ALL.map(|p| {
        let x = i * (w + BUTTON_GAP);
        i += 1.0;
        (p, Rect::new(x, top, x + w, foot))
    })
}

/// The page whose button is under `cursor`, the small screen's top left at `screen_min` and its size
/// `screen_size` (all in the same pixels). Never one for a point on the screen itself, so a click on a
/// button is never also a click on the page, and the screen's clicks are the page's alone.
pub fn button_at(cursor: Vec2, screen_min: Vec2, screen_size: Vec2) -> Option<Page> {
    if !(cursor.is_finite() && screen_size.is_finite() && screen_size.min_element() > 0.0) {
        return None;
    }
    let share = (cursor - screen_min) / screen_size;
    if share.y >= 0.0 {
        return None;
    }
    button_boxes().into_iter().find(|(_, r)| share.x >= r.min.x && share.x < r.max.x && share.y >= r.min.y && share.y < r.max.y).map(|(p, _)| p)
}

/// The share of the screen's height the buttons' names stand: the row's, less room above and below.
const BUTTON_TEXT: f32 = BUTTON_ROW_H * 0.62;

/// Draw the row of page buttons as children of the small screen's image node, `screen_h` its height in
/// hundredths of the window's height. Their looks follow the page shown and the pointer
/// ([`page_buttons`]).
pub(super) fn spawn_page_buttons(s: &mut ChildSpawnerCommands, screen_h: f32) {
    for (p, r) in button_boxes() {
        let pct = |v: f32| Val::Percent(100.0 * v);
        s.spawn((
            PageButton(p),
            Node {
                position_type: PositionType::Absolute,
                left: pct(r.min.x),
                top: pct(r.min.y),
                width: pct(r.width()),
                height: pct(r.height()),
                border: UiRect::all(Val::Px(2.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::BLACK.with_alpha(0.6)),
            BorderColor::all(button_look(false, false).0),
            Pickable::IGNORE,
            Name::new(format!("Pip-Boy glance page button {}", p.title())),
        ))
        .with_children(|b| {
            b.spawn((Text::new(p.title()), TextFont { font_size: bevy::text::FontSize::Vh(screen_h * BUTTON_TEXT), ..default() }, TextColor(button_look(false, false).2), Pickable::IGNORE));
        });
    }
}

/// A button's border, fill and text colours: the page shown boxed and filled as the screen menu's
/// header shows it (`super::frame`), one under the pointer boxed brightly, the others dimmed.
fn button_look(shown: bool, hovered: bool) -> (Color, Color, Color) {
    use super::frame::{DIMMED, FILL, LINE, TEXT};
    use crate::interface::pipboy_amber as amber;
    let back = Color::BLACK.with_alpha(0.6);
    match (shown, hovered) {
        (true, _) => (amber(LINE), amber(FILL.0 * 0.5).with_alpha(0.75), amber(TEXT)),
        (false, true) => (amber(LINE), back, amber(TEXT)),
        (false, false) => (amber(DIMMED), back, amber(DIMMED)),
    }
}

type ButtonNodes<'w, 's> = Query<'w, 's, (&'static PageButton, &'static mut BackgroundColor, &'static mut BorderColor, &'static Children)>;

/// The page buttons over the third-person glance's small screen: a left click on one shows its page
/// (as the device's buttons and the glance's Previous and Next Page controls do, through
/// [`PipBoyInput::Page`]); the page shown and the button under the pointer light up. The screen's
/// clicks are not touched: a button lies off the screen ([`button_at`]), where the screen's pointer
/// (`super::flat_pointer`) is none and no click reaches the page. The game's own mouse controls
/// are held while the glance is up ([`ControlHold`]), so the click is not an attack either.
#[allow(clippy::too_many_arguments)]
pub(super) fn page_buttons(
    pip: Res<PipBoy>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    pad_pointer: Option<Res<crate::pad::pointer::PadPointer>>,
    screens: Query<(&ComputedNode, &UiGlobalTransform), With<super::FlatScreen>>,
    mut buttons: ButtonNodes,
    mut texts: Query<&mut TextColor>,
    (prompt, active, taken): (Res<crate::menu::PromptKeys>, Res<ActiveMenu>, Res<super::KeysTaken>),
    mut out: MessageWriter<PipBoyInput>,
) {
    if buttons.is_empty() {
        return;
    }
    let screen = screens.iter().next().map(|(n, at)| (at.translation - n.size() / 2.0, n.size()));
    let cursor = windows.single().ok().filter(|_| !crate::pad::pointer::asleep(pad_pointer.as_deref())).and_then(|w| w.physical_cursor_position());
    let ready = pip.live && pip.phase == Phase::Up && super::glance_flat(&pip);
    let under = match (cursor, screen) {
        (Some(c), Some((min, size))) if ready => button_at(c, min, size),
        _ => None,
    };
    for (button, mut fill, mut border, children) in &mut buttons {
        let (line, back, ink) = button_look(button.0 == pip.page, under == Some(button.0));
        fill.set_if_neq(BackgroundColor(back));
        border.set_if_neq(BorderColor::all(line));
        for c in children {
            if let Ok(mut t) = texts.get_mut(*c) {
                t.set_if_neq(TextColor(ink));
            }
        }
    }
    // "How many?" and the pages' text fields hold the page as they hold the keys.
    if prompt.held(&active) || taken.taken() {
        return;
    }
    if let Some(p) = under.filter(|_| mouse.as_ref().is_some_and(|m| m.just_pressed(MouseButton::Left))) {
        info!("pipboy glance: page button {}", p.title());
        out.write(PipBoyInput::Page(p));
    }
}

/// The glance's phase and clip, as the Pip-Boy's while it is the live one, else down: what the
/// body (nvforever `player_body.rs`, `pipboy_check.rs`) and the crosshair read.
pub(super) fn mirror(pip: Res<PipBoy>, mut glance: ResMut<Glance>) {
    let (phase, clip) = if pip.live { (pip.phase, pip.clip_time) } else { (Phase::Down, 0.0) };
    if glance.phase != phase || glance.clip_time != clip {
        glance.phase = phase;
        glance.clip_time = clip;
    }
}

/// The keys the live Pip-Boy's pages do not see: the walking controls' and the glance's tab
/// controls' keys as the player bound them. The modifiers (Run, Sneak) stay the pages' own
/// (Shift and Ctrl take a whole stack or one) [design].
pub fn masked_keys(bindings: &crate::bindings::Bindings) -> Vec<KeyCode> {
    let mut keys: Vec<KeyCode> = [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight, Control::Jump, Control::GlancePagePrev, Control::GlancePageNext].into_iter().filter_map(|c| bindings.get(c).key).collect();
    keys.sort_by_key(|k| format!("{k:?}"));
    keys.dedup();
    keys
}

/// The controls the glance holds back: the game's, but for walking and the few that leave the
/// game, while it is up; its own buttons on a controller; and the keys its pages do not see.
pub(super) fn hold_controls(pip: Res<PipBoy>, bindings: Res<crate::bindings::Bindings>, mut hold: ResMut<ControlHold>, mut keys: ResMut<crate::pad::LiveKeys>) {
    let up = pip.live && pip.open();
    let want = ControlHold { glance_pad: up && bindings.device == crate::bindings::InputDevice::Controller, glance: up, ..*hold };
    if *hold != want {
        *hold = want;
    }
    let masked = if up { masked_keys(&bindings) } else { Vec::new() };
    if keys.0 != masked {
        keys.0 = masked;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first-person size and place (#6621): unchanged at size 1 and the default field of view;
    /// the scale follows the size; the shift lands on the same share of the screen at any field of view.
    #[test]
    fn the_first_person_glance_keeps_its_look_by_default_and_its_place_at_any_fov() {
        let (scale, shift) = (0.46, Vec2::new(-7.2, -1.9));
        let tuned = crate::free_cam::vertical_fov(75.0);
        assert_eq!(first_person_frame(scale, shift, 1.0, tuned), (scale, shift), "today's look, exactly");
        assert_eq!(fov_share(tuned), 1.0);
        for fov in [55.0_f32, 75.0, 90.0, 110.0] {
            let v = crate::free_cam::vertical_fov(fov);
            for size in SIZES {
                let (k, at) = first_person_frame(scale, shift, size, v);
                assert!((k - scale * size).abs() < 1e-6, "the size scales the lens: {fov} {size}");
                // A distance across the view at one depth shows as its share of the half-view's tangent.
                let on_screen = at / (v / 2.0).tan();
                let tuned_on_screen = shift / (tuned / 2.0).tan();
                assert!((on_screen - tuned_on_screen).length() < 1e-4, "{fov} degrees, size {size}: {on_screen} against {tuned_on_screen}");
            }
        }
        // Wider than the default: the shift stretches; narrower: it shrinks.
        assert!(fov_share(crate::free_cam::vertical_fov(100.0)) > 1.0);
        assert!(fov_share(crate::free_cam::vertical_fov(60.0)) < 1.0);
        // No usable angle: as tuned.
        for bad in [0.0, -1.0, f32::NAN, std::f32::consts::PI] {
            assert_eq!(fov_share(bad), 1.0, "{bad}");
        }
    }

    /// The third-person (flat) size: the base times the size, the base at 1; a stray stored number is
    /// held to the list's range.
    #[test]
    fn the_third_person_glance_is_scaled_by_its_size() {
        let base = 0.42;
        assert_eq!(third_person_scale(base, 1.0), base);
        assert!((third_person_scale(base, 0.7) - 0.294).abs() < 1e-6);
        assert!((third_person_scale(base, 1.5) - 0.63).abs() < 1e-6);
        assert!((third_person_scale(base, 9.0) - 0.63).abs() < 1e-6, "no larger than the largest choice");
        assert!((third_person_scale(base, 0.0) - 0.294).abs() < 1e-6, "no smaller than the smallest");
        assert_eq!(third_person_scale(base, f32::NAN), base);
        assert_eq!(first_person_frame(0.46, Vec2::ZERO, f32::INFINITY, 1.0).0, 0.46);
    }

    /// The two rows: lists of six (so never sliders), 100% by default, each its own view's size, and the
    /// INI's text read back by name or by number.
    #[test]
    fn the_size_rows_are_lists_that_keep_each_views_size() {
        let mut app = App::new();
        setup(&mut app);
        let w = app.world_mut();
        assert_eq!(*w.resource::<GlanceSize>(), GlanceSize::default());
        assert_eq!(size_names(), ["70%", "85%", "100%", "115%", "130%", "150%"]);
        assert!(SIZES.len() <= crate::settings::LIST_MOST, "a list, not a slider");
        assert_eq!((first_chosen(w), third_chosen(w)), ("100%".to_string(), "100%".to_string()));
        assert!(take_first(w, "130%"));
        assert_eq!(w.resource::<GlanceSize>().first_person, 1.3);
        assert_eq!(w.resource::<GlanceSize>().third_person, 1.0, "the other view's size stays");
        assert!(take_third(w, "85"), "a percentage");
        assert_eq!(w.resource::<GlanceSize>().third_person, 0.85);
        assert!(take_third(w, "1.15"), "a share");
        assert_eq!(third_chosen(w), "115%");
        assert!(!take_first(w, "huge"));
        assert_eq!(first_chosen(w), "130%");
        let settings = w.resource::<crate::settings::Settings>();
        for key in [SIZE_FIRST_KEY, SIZE_THIRD_KEY] {
            let i = settings.index(key).unwrap_or_else(|| panic!("{key} registered"));
            assert!(settings.choices(i).is_some(), "{key} is a list");
            assert!(settings.list()[i].note.chars().count() <= crate::settings::NOTE_BUDGET, "{key}'s note");
        }
    }

    /// The page buttons (#6622): the three pages in the device's order, side by side across the small
    /// screen's width, all over the screen and none on it.
    #[test]
    fn the_page_buttons_stand_in_a_row_over_the_screen() {
        let boxes = button_boxes();
        assert_eq!(boxes.map(|(p, _)| p), Page::ALL);
        for (i, (_, r)) in boxes.iter().enumerate() {
            assert!(r.min.x >= 0.0 && r.max.x <= 1.0 + 1e-6, "within the screen's width: {r:?}");
            assert!(r.max.y < 0.0 && r.min.y < r.max.y, "over the screen: {r:?}");
            assert!(r.width() > 0.3, "wide enough for its name: {r:?}");
            if let Some((_, next)) = boxes.get(i + 1) {
                assert!(r.max.x < next.min.x, "apart from the next: {r:?} {next:?}");
            }
        }
        assert!((boxes[0].1.min.x).abs() < 1e-6 && (boxes[2].1.max.x - 1.0).abs() < 1e-5, "the row as wide as the screen");
    }

    /// A point on a button finds its page; a point on the screen, between the buttons or off the row finds
    /// none, so the screen's clicks stay the page's.
    #[test]
    fn a_point_finds_the_page_button_under_it_and_never_one_on_the_screen() {
        let (min, size) = (Vec2::new(100.0, 450.0), Vec2::new(400.0, 300.0));
        let at = |share: Vec2| min + share * size;
        for (p, r) in button_boxes() {
            assert_eq!(button_at(at(r.center()), min, size), Some(p), "{p:?}'s middle");
            assert_eq!(button_at(at(r.min + Vec2::splat(1e-3)), min, size), Some(p), "{p:?}'s top left corner");
            assert_eq!(button_at(at(r.max), min, size), None, "{p:?}'s far corner is outside");
        }
        let row = button_boxes()[0].1.center().y;
        assert_eq!(button_at(at(Vec2::new(0.5, 0.5)), min, size), None, "the screen's middle");
        assert_eq!(button_at(at(Vec2::new(0.1, 0.0)), min, size), None, "the screen's top edge");
        assert_eq!(button_at(at(Vec2::new(0.1, -BUTTON_ROW_GAP / 2.0)), min, size), None, "between the row and the screen");
        let gap = (button_boxes()[0].1.max.x + button_boxes()[1].1.min.x) / 2.0;
        assert_eq!(button_at(at(Vec2::new(gap, row)), min, size), None, "between two buttons");
        assert_eq!(button_at(at(Vec2::new(-0.01, row)), min, size), None, "left of the row");
        assert_eq!(button_at(at(Vec2::new(1.01, row)), min, size), None, "right of the row");
        assert_eq!(button_at(at(Vec2::new(0.5, -0.5)), min, size), None, "far over the row");
        assert_eq!(button_at(at(Vec2::new(0.5, row)), min, Vec2::ZERO), None, "no screen laid out");
        assert_eq!(button_at(Vec2::NAN, min, size), None);
    }

    /// The glance in third person, its small screen laid out at `min` (physical pixels) and `size`, the
    /// buttons drawn, the cursor at `cursor` and the left button pressed if `press`: the page shown after
    /// the frame and the page buttons' log of inputs.
    fn click_buttons(live: bool, cursor: Vec2, press: bool, prompt: bool) -> (Page, Vec<PipBoyInput>) {
        use crate::menu::PromptKeys;
        let (min, size) = (Vec2::new(100.0, 450.0), Vec2::new(400.0, 300.0));
        let mut app = App::new();
        app.add_message::<PipBoyInput>().init_resource::<ActiveMenu>().init_resource::<super::super::KeysTaken>().insert_resource(PromptKeys(prompt));
        app.insert_resource(PipBoy { live, phase: Phase::Up, page: Page::Items, ..default() });
        let mut mouse = ButtonInput::<MouseButton>::default();
        if press {
            mouse.press(MouseButton::Left);
        }
        app.insert_resource(mouse);
        let mut window = Window::default();
        window.set_physical_cursor_position(Some(cursor.as_dvec2()));
        app.world_mut().spawn((window, bevy::window::PrimaryWindow));
        app.world_mut().spawn((super::super::FlatScreen, ComputedNode { size, ..default() }, UiGlobalTransform::from_xy(min.x + size.x / 2.0, min.y + size.y / 2.0)));
        app.add_systems(Startup, |mut commands: Commands| {
            commands.spawn(Node::default()).with_children(|s| spawn_page_buttons(s, 40.0));
        });
        app.add_systems(Update, (page_buttons, super::super::apply_input).chain());
        app.update();
        let sent = app.world().resource::<Messages<PipBoyInput>>().iter_current_update_messages().copied().collect();
        (app.world().resource::<PipBoy>().page, sent)
    }

    /// A left click on a page button shows its page (and nothing else: the page under it gets no
    /// click, the button lying off the screen); a click on the screen, a cursor over a button with no
    /// click, the full Pip-Boy and the "How many?" prompt change nothing.
    #[test]
    fn a_click_on_a_page_button_shows_its_page() {
        let (min, size) = (Vec2::new(100.0, 450.0), Vec2::new(400.0, 300.0));
        let on = |p: Page| min + button_boxes().into_iter().find(|(q, _)| *q == p).unwrap().1.center() * size;
        assert_eq!(click_buttons(true, on(Page::Data), true, false), (Page::Data, vec![PipBoyInput::Page(Page::Data)]));
        assert_eq!(click_buttons(true, on(Page::Stats), true, false), (Page::Stats, vec![PipBoyInput::Page(Page::Stats)]));
        assert_eq!(click_buttons(true, on(Page::Items), true, false).0, Page::Items, "the page shown already");
        assert_eq!(click_buttons(true, min + size / 2.0, true, false), (Page::Items, vec![]), "a click on the screen is the page's");
        assert_eq!(click_buttons(true, on(Page::Data), false, false), (Page::Items, vec![]), "only pointed at");
        assert_eq!(click_buttons(false, on(Page::Data), true, false), (Page::Items, vec![]), "not the glance");
        assert_eq!(click_buttons(true, on(Page::Data), true, true), (Page::Items, vec![]), "the prompt has the input");
    }

    /// The arm coming up at 60 fps over half a second, its pose turned by the rise's ease of the turn
    /// (`player_body`), the screen 35 degrees off the eye at the start: the turn rises to its final value
    /// and does not overshoot it (#5935).
    #[test]
    fn the_rising_arm_turns_straight_to_the_eye_without_overshoot() {
        let (h0, e0) = (0.6_f32, -0.25_f32);
        let dir = |h: f32, e: f32| [h.sin() * e.cos(), e.sin(), h.cos() * e.cos()];
        let run = |measure_whole: bool| {
            let mut face = GlanceFace::default();
            let (mut most_yaw, mut most_pitch) = (0.0_f32, 0.0_f32);
            for frame in 0..60 {
                let ease = (frame as f32 / 30.0).min(1.0);
                // The pose: the screen's normal turned by `ease` of the turn.
                let n = dir(h0 + ease * face.yaw, e0 - ease * face.pitch);
                face.lag = if measure_whole { 1.0 - ease } else { 0.0 };
                face = match (ease < 1.0, measure_whole) {
                    (true, true) => face_rising(face, n, [0.0, 0.0, 1.0]).map_or(face, |(f, _)| f),
                    (true, false) => face_step_within(face, n, [0.0, 0.0, 1.0], 1.0, 1.3).0,
                    (false, _) => face_step(face, n, [0.0, 0.0, 1.0], 0.35).0,
                };
                most_yaw = most_yaw.max(-face.yaw);
                most_pitch = most_pitch.max(-face.pitch);
            }
            (face, most_yaw, most_pitch)
        };
        let (face, most_yaw, most_pitch) = run(true);
        assert!((face.yaw + h0).abs() < 0.01 && (face.pitch - e0).abs() < 0.01, "faces the eye: {face:?}");
        assert!(most_yaw <= h0 * 1.01 && most_pitch <= -e0 * 1.01, "no overshoot: {most_yaw} {most_pitch}");
        // As before the fix: the turn winds up while the arm rises.
        let (_, wound, _) = run(false);
        assert!(wound > h0 * 1.3, "the old measure overshoots: {wound}");
    }
    use crate::ItemUsed;
    use fnv_sim::forms::ItemKind;

    /// The screen of the rising arm read with its back or its edge to the eye, or its normal nearly straight up,
    /// leaves the turn as it is; one that faces the eye is measured as the whole turn, by the share of the rise made.
    #[test]
    fn the_rising_arm_reads_only_a_screen_that_faces_the_eye() {
        let face = GlanceFace { yaw: 0.2, pitch: -0.1, centre: [0.0; 3], lag: 0.5 };
        let eye = [0.0, 0.0, 1.0];
        assert_eq!(face_rising(face, [0.3, 0.1, -0.9], eye), None, "its back to the eye");
        assert_eq!(face_rising(face, [0.0, 0.95, 0.3], eye), None, "its normal nearly straight up");
        assert_eq!(face_rising(face, [-0.95, 0.0, 0.1], eye), None, "edge-on to the eye");
        let (next, angle) = face_rising(face, [0.3, 0.0, 0.95], eye).expect("faces the eye");
        assert!(angle < 20.0 && next != face, "{next:?} {angle}");
        // Half the rise made: half the step the whole-turn measure asks for.
        let whole = face_step_within(face, [0.3, 0.0, 0.95], eye, 1.0, 1.3).0;
        assert!(((next.yaw - face.yaw) * 2.0 - (whole.yaw - face.yaw)).abs() < 1e-5, "{next:?} {whole:?}");
    }

    /// Coming up, the arm is turned all the way at once, wherever it started; in view it turns by a
    /// small step a frame.
    #[test]
    fn the_rising_arm_is_turned_in_one_step() {
        let n = [0.6, 0.0, 0.8];
        let to_eye = [0.0, 0.0, 1.0];
        let (slow, _) = face_step(GlanceFace::default(), n, to_eye, 0.35);
        assert!((slow.yaw + FACE_STEP).abs() < 1e-5, "{slow:?}");
        let (full, angle) = face_step_within(GlanceFace::default(), n, to_eye, 1.0, 1.3);
        assert!((full.yaw + 0.6f32.atan2(0.8)).abs() < 1e-5, "{full:?}");
        assert!((angle - 36.87).abs() < 0.1, "{angle}");
    }

    #[test]
    fn q_and_e_step_the_page_round() {
        assert_eq!(step_page(Page::Items, -1), Page::Stats);
        assert_eq!(step_page(Page::Items, 1), Page::Data);
        assert_eq!(step_page(Page::Data, 1), Page::Stats);
        assert_eq!(step_page(Page::Stats, -1), Page::Data);
    }
    use crate::bindings::{Binding, Bindings};
    use super::super::HOLD_SECONDS;
    use fnv_game::game::menus;

    fn gate_ok(glance: &Glance, state: PlayState, locks: ControlLocks, seated: bool, barred: bool) -> bool {
        allowed(glance, state, false, &UsePipBoy::default(), true, &PlayerControl::default(), locks, seated, barred)
    }

    /// A script's Pip-Boy lock (DisablePlayerControls; every lock while knocked down), furniture
    /// holding the player, a conversation, the pause and the combat tweak keep the glance down.
    #[test]
    fn the_glance_stays_down_under_the_pipboy_lock_and_in_furniture() {
        let glance = Glance { on: true, ..Glance::default() };
        let ok = |locks: ControlLocks, seated: bool| gate_ok(&glance, PlayState::Playing, locks, seated, false);
        assert!(ok(ControlLocks::default(), false));
        assert!(!ok(ControlLocks { pipboy: true, ..ControlLocks::default() }, false), "the script's Pip-Boy lock");
        assert!(!ok(ControlLocks::ALL, false), "knocked down: every lock");
        assert!(ok(ControlLocks { movement: true, ..ControlLocks::default() }, false), "a movement lock alone leaves the arm");
        assert!(!ok(ControlLocks::default(), true), "seated in furniture");
        assert!(!gate_ok(&glance, PlayState::Dialogue, ControlLocks::default(), false, false), "a conversation");
        assert!(!gate_ok(&glance, PlayState::Loading, ControlLocks::default(), false, false), "a loading screen");
        assert!(!gate_ok(&glance, PlayState::Menu, ControlLocks::default(), false, false), "another menu");
        assert!(!gate_ok(&glance, PlayState::Playing, ControlLocks::default(), false, true), "No Pip-Boy In Combat");
        assert!(!allowed(&glance, PlayState::Playing, true, &UsePipBoy::default(), true, &PlayerControl::default(), ControlLocks::default(), false, false), "the pause menu");
        assert!(!gate_ok(&Glance::default(), PlayState::Playing, ControlLocks::default(), false, false), "off by default");
    }

    /// The walking keys, whatever they are bound to, never reach the pages; the arrows and the
    /// modifiers do. Q and E (the glance's own tab keys) are the glance's.
    #[test]
    fn the_pages_do_not_see_the_walking_keys() {
        let mut b = Bindings::game_defaults();
        let keys = masked_keys(&b);
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::Space, KeyCode::KeyQ, KeyCode::KeyE] {
            assert!(keys.contains(&k), "{k:?}");
        }
        for k in [KeyCode::ArrowUp, KeyCode::ArrowDown, KeyCode::ArrowLeft, KeyCode::ArrowRight, KeyCode::Enter, KeyCode::ShiftLeft, KeyCode::ControlLeft, KeyCode::Escape, KeyCode::Tab, KeyCode::KeyR, KeyCode::KeyX] {
            assert!(!keys.contains(&k), "{k:?} is the pages'");
        }
        // Rebound to the arrows: the arrows walk, W is free for the pages.
        for (c, k) in [(Control::Forward, KeyCode::ArrowUp), (Control::Back, KeyCode::ArrowDown)] {
            b.set(c, Binding { key: Some(k), mouse: None });
        }
        let keys = masked_keys(&b);
        assert!(keys.contains(&KeyCode::ArrowUp) && keys.contains(&KeyCode::ArrowDown) && !keys.contains(&KeyCode::KeyW));
    }

    /// The pages read their keys through `PageKeys`: a masked key is not pressed for them, the
    /// others are.
    #[test]
    fn menu_keys_leave_out_the_masked_keys() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let mut input = ButtonInput::<KeyCode>::default();
        for k in [KeyCode::KeyW, KeyCode::ArrowUp, KeyCode::KeyA] {
            input.press(k);
        }
        world.insert_resource(input);
        world.insert_resource(crate::pad::LiveKeys(vec![KeyCode::KeyW, KeyCode::KeyA]));
        let seen = world
            .run_system_once(|keys: crate::pad::PageKeys| {
                let snap = keys.snapshot();
                (keys.just_pressed(KeyCode::KeyW), keys.any_just_pressed([KeyCode::KeyA, KeyCode::ArrowUp]), keys.pressed(KeyCode::KeyA), snap.just_pressed(KeyCode::KeyW), snap.just_pressed(KeyCode::ArrowUp))
            })
            .unwrap();
        assert_eq!(seen, (false, true, false, false, true));
        world.insert_resource(crate::pad::LiveKeys::default());
        let seen = world.run_system_once(|keys: crate::pad::PageKeys| keys.just_pressed(KeyCode::KeyW)).unwrap();
        assert!(seen, "nothing masked: as the full Pip-Boy");
    }

    /// While the live Pip-Boy is up the game's controls but the walk and the few that leave the
    /// game are held, so a click is not an attack and Q and E are not Auto Move and Activate;
    /// the walk is not held.
    #[test]
    fn the_mode_holds_the_games_other_controls() {
        let up = ControlHold { glance: true, ..default() };
        for c in [Control::Use, Control::Activate, Control::Block, Control::ReadyItem, Control::AutoMove, Control::Rest, Control::Vats, Control::Hotkey1, Control::Grab, Control::LowerWeapon, Control::TogglePov] {
            assert!(up.holds(c, false), "{c:?}");
        }
        for c in [Control::PipBoyGlance, Control::MenuMode, Control::Console, Control::GlancePagePrev, Control::GlancePageNext] {
            assert!(!up.holds(c, false), "{c:?}");
        }
        for c in [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight, Control::Run, Control::CrouchSneak, Control::Jump] {
            assert!(!up.holds(c, false), "{c:?} walks on");
        }
        let down = ControlHold::default();
        assert!(!down.holds(Control::Use, false) && !down.holds(Control::AutoMove, false));
    }

    #[test]
    fn hold_controls_follow_the_live_pipboy_only() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(Bindings::game_defaults());
        world.init_resource::<ControlHold>();
        world.init_resource::<crate::pad::LiveKeys>();
        // The full Pip-Boy up: nothing held, nothing masked.
        world.insert_resource(PipBoy { phase: Phase::Up, clip_time: HOLD_SECONDS, ..default() });
        world.run_system_once(hold_controls).unwrap();
        assert_eq!(*world.resource::<ControlHold>(), ControlHold::default());
        assert!(world.resource::<crate::pad::LiveKeys>().0.is_empty());
        // The live one up: held, with its keys masked.
        world.insert_resource(PipBoy { phase: Phase::Up, clip_time: GLANCE_HOLD, live: true, ..default() });
        world.run_system_once(hold_controls).unwrap();
        assert!(world.resource::<ControlHold>().glance);
        assert!(world.resource::<crate::pad::LiveKeys>().0.contains(&KeyCode::KeyW));
        // Going down: the game's controls are back.
        world.insert_resource(PipBoy { phase: Phase::Lowering, clip_time: 0.5, live: true, ..default() });
        world.run_system_once(hold_controls).unwrap();
        assert_eq!(*world.resource::<ControlHold>(), ControlHold::default());
        assert!(world.resource::<crate::pad::LiveKeys>().0.is_empty());
    }

    #[test]
    fn the_live_pipboy_holds_lower_than_the_full_one_and_mirrors_going_down() {
        let mut p = PipBoy { live: true, ..default() };
        p.raise();
        assert_eq!((p.phase, p.clip_time), (Phase::Raising, 0.0));
        assert!(!p.advance(0.1));
        assert!(p.advance(1.0));
        assert_eq!((p.phase, p.clip_time), (Phase::Up, GLANCE_HOLD));
        const { assert!(GLANCE_HOLD < HOLD_SECONDS) };
        p.lower();
        assert_eq!(p.phase, Phase::Lowering);
        assert!((p.clip_time - (2.0 * HOLD_SECONDS - GLANCE_HOLD)).abs() < 1e-6, "the way up mirrored");
        // Raised again on the way down: from the mirrored point, at most the hold.
        p.advance(0.05);
        p.raise();
        assert_eq!(p.phase, Phase::Raising);
        assert!(p.clip_time <= GLANCE_HOLD && p.clip_time > 0.0);
        p.lower();
        assert!(p.advance(10.0));
        assert_eq!((p.phase, p.clip_time), (Phase::Down, 0.0));
        // The full Pip-Boy is as it was.
        let mut f = PipBoy::default();
        f.raise();
        f.advance(10.0);
        assert_eq!((f.phase, f.clip_time), (Phase::Up, HOLD_SECONDS));
    }

    /// Tab on the live Pip-Boy makes it the full one: the hold moves on to the full hold.
    #[test]
    fn the_live_pipboy_made_full_comes_on_up() {
        let mut p = PipBoy { live: true, phase: Phase::Up, clip_time: GLANCE_HOLD, ..default() };
        p.live = false;
        assert!(!p.advance(0.05));
        assert!(p.clip_time > GLANCE_HOLD);
        p.advance(1.0);
        assert_eq!((p.phase, p.clip_time), (Phase::Up, HOLD_SECONDS));
    }

    /// The mode scripts read (`GetPipBoyMode`) is the same from the live Pip-Boy as from the full
    /// one at every phase: a mod that branches on it at the moment an item is used (Hit - B42
    /// Inject's direct branch, and its animation only once the mode is 0) takes the same path.
    /// The correction turns a screen that faces away to face the eye: iterating it on a model of the
    /// arm (the screen's normal turned by the correction, the eye straight ahead) reaches under 10 degrees
    /// from any start within a quarter turn, and does nothing for one already square-on.
    #[test]
    fn the_arm_turns_until_the_screen_faces_the_eye() {
        use bevy::math::{Quat, Vec3};
        // The screen's normal as the arm holds it with no correction, in the arm's frame (x right, y forward,
        // z up): towards the eye is -y. A start yawed to the left and pitched up.
        for (yaw0, pitch0) in [(-0.7f32, 0.2f32), (0.9, -0.3), (0.0, 0.0), (-1.1, 0.5)] {
            let base = Quat::from_rotation_z(yaw0) * Quat::from_rotation_x(pitch0) * Vec3::NEG_Y;
            let to_eye = Vec3::NEG_Y;
            let mut face = GlanceFace::default();
            let mut angle = 0.0;
            for _ in 0..60 {
                let n = Quat::from_rotation_z(face.yaw) * Quat::from_rotation_x(face.pitch) * base;
                // The view frame: x right, y up, z to the eye = the arm's x, z, -y.
                let view = |v: Vec3| [v.x, v.z, -v.y];
                (face, angle) = face_step(face, view(n), view(to_eye), 0.35);
            }
            assert!(angle < 10.0, "start {yaw0}/{pitch0}: {angle} degrees off after the correction");
        }
        let (same, angle) = face_step(GlanceFace::default(), [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], 0.35);
        assert_eq!(same, GlanceFace::default());
        assert!(angle < 0.01);
    }

    /// One wild reading (a rebuilt arm's screen read before it is posed, its triangles about the world's origin)
    /// moves the arm at most `FACE_STEP`, so the screen stays in the view; good readings after it bring it back.
    #[test]
    fn one_bad_reading_cannot_throw_the_arm_out_of_the_view() {
        let settled = GlanceFace { yaw: 0.6, pitch: -0.05, centre: [1.0, 2.0, 3.0], lag: 0.0 };
        // The normal pointing straight back from the eye, the eye far to one side: the worst reading.
        let (next, _) = face_step(settled, [0.0, 0.0, -1.0], [1.0, 0.0, -0.01], 0.35);
        assert!((next.yaw - settled.yaw).abs() <= FACE_STEP + 1e-6, "{next:?}");
        assert!((next.pitch - settled.pitch).abs() <= FACE_STEP + 1e-6, "{next:?}");
        assert_eq!(next.centre, settled.centre, "the turn's centre is the arm's, not the reading's");
    }

    #[test]
    fn the_live_pipboy_reports_the_same_modes_as_the_full_one() {
        for phase in [Phase::Down, Phase::Raising, Phase::Up, Phase::Lowering] {
            let full = PipBoy { phase, ..default() };
            let live = PipBoy { phase, live: true, ..default() };
            // Resting phases of the full one defer to the menu being open (3 / 0); the live one's
            // are the same numbers, with no `Game::menu` set.
            let expected = match phase {
                Phase::Down => None,
                Phase::Raising => Some(2),
                Phase::Up => Some(3),
                Phase::Lowering => Some(4),
            };
            assert_eq!(super::super::pipboy_mode(&live), expected, "live {phase:?}");
            if phase != Phase::Up {
                assert_eq!(super::super::pipboy_mode(&full), expected, "full {phase:?}");
            }
        }
    }

    /// What a script's handler reads through the runtime: during a use from the live Pip-Boy,
    /// `GetPipBoyMode` is true (3), going down it is 4 (not 0), and only after it is 0, exactly
    /// the sequence the full Pip-Boy gives a mod; and the game's menu is not held meanwhile.
    #[test]
    fn a_script_handler_sees_a_use_from_the_live_pipboy_as_from_the_full_one() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        fn mode(world: &mut World) -> f64 {
            let mut state = world.resource_mut::<crate::script::ScriptState>();
            let rt = state.rt.as_mut().unwrap();
            // The test runs the mod's own two reads: `if GetPipBoyMode` at the use, and the loop's
            // `GetPipBoyMode == 0`.
            match rt.game.run_query("Begin Function {}\nint m = GetPipBoyMode\nSetFunctionValue (m * 10 + (GetPipBoyMode == 0))\nEnd", RunCtx::default()).unwrap() {
                XVal::Num(n) => n,
                other => panic!("{other:?}"),
            }
        }
        let mut world = World::new();
        world.insert_resource(crate::script::ScriptState::over_no_plugins());
        let mut sequence = Vec::new();
        for (phase, clip) in [(Phase::Up, GLANCE_HOLD), (Phase::Lowering, 0.5), (Phase::Down, 0.0)] {
            world.insert_resource(PipBoy { phase, clip_time: clip, live: true, ..default() });
            world.run_system_once(super::super::sync_pipboy_mode).unwrap();
            sequence.push(mode(&mut world));
            assert!(world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.menu.is_none(), "{phase:?}: no menu is held for the scripts");
        }
        // 3 and not zero at the use; 4 and not zero while the arm goes down; 0 and zero at the end.
        assert_eq!(sequence, [30.0, 40.0, 1.0]);
        // The full Pip-Boy gives a mod the same numbers.
        let mut full = Vec::new();
        for (phase, clip, menu) in [(Phase::Up, HOLD_SECONDS, true), (Phase::Lowering, 0.5, false), (Phase::Down, 0.0, false)] {
            {
                let mut state = world.resource_mut::<crate::script::ScriptState>();
                let game = &mut state.rt.as_mut().unwrap().game;
                if menu {
                    game.open_menu(menus::INVENTORY);
                } else {
                    game.close_menu();
                }
            }
            world.insert_resource(PipBoy { phase, clip_time: clip, ..default() });
            world.run_system_once(super::super::sync_pipboy_mode).unwrap();
            full.push(mode(&mut world));
        }
        assert_eq!(full, sequence, "the live Pip-Boy and the full one read alike");
    }

    #[test]
    fn the_arm_follows_the_full_pipboy_first_and_the_glance_mirrors_the_live_one() {
        use bevy::ecs::system::RunSystemOnce;
        let mut pip = PipBoy::default();
        let mut g = Glance::default();
        assert_eq!(arm_clip(&pip, &g), None);
        let mut world = World::new();
        world.insert_resource(PipBoy { live: true, phase: Phase::Up, clip_time: GLANCE_HOLD, ..default() });
        world.insert_resource(Glance::default());
        world.run_system_once(mirror).unwrap();
        let mirrored = world.resource::<Glance>();
        g = Glance { on: false, phase: mirrored.phase, clip_time: mirrored.clip_time };
        assert_eq!((g.phase, g.clip_time), (Phase::Up, GLANCE_HOLD));
        assert!(g.open() && g.shown());
        assert_eq!(Check::of(&g), Check::Glance);
        // Not live: down, as far as the body is concerned.
        world.insert_resource(PipBoy { phase: Phase::Up, clip_time: HOLD_SECONDS, ..default() });
        world.run_system_once(mirror).unwrap();
        assert!(!world.resource::<Glance>().shown());
        pip.raise();
        assert_eq!(arm_clip(&pip, &Glance::default()), Some(0.0));
    }

    /// The normal Tab Pip-Boy has no check clip and hides no weapon, whatever the glance
    /// setting: only an open glance has one.
    #[test]
    fn the_normal_pipboy_has_no_check() {
        use bevy::ecs::system::RunSystemOnce;
        for on in [true, false] {
            let mut world = World::new();
            world.insert_resource(Glance { on, ..Glance::default() });
            for phase in [Phase::Raising, Phase::Up, Phase::Lowering] {
                world.insert_resource(PipBoy { phase, clip_time: 0.2, ..default() });
                world.run_system_once(mirror).unwrap();
                assert_eq!(Check::of(world.resource::<Glance>()), Check::None, "the full Pip-Boy {phase:?}, glance row {on}");
            }
            world.insert_resource(PipBoy { phase: Phase::Raising, clip_time: 0.1, live: true, ..default() });
            world.run_system_once(mirror).unwrap();
            assert_eq!(Check::of(world.resource::<Glance>()), Check::Glance, "the live one");
        }
    }

    fn sim_with(items: &[(u32, ItemKind)]) -> SimState {
        let edids = [(0x100, "Stim"), (0x106, "Plain")];
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Item};
        use fnv_sim::{FormStore, RefTable, SimConfig, World as SimWorld};
        let mut forms = FormStore::default();
        for &(id, kind) in items {
            // 0x107: a Pip-Boy (an apparel item in the Pip-Boy's slot).
            let slots = (id == 0x107).then_some(1 << 6);
            let data = BaseData::Item(Item { kind, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None });
            forms.bases.insert(FormId(id), BaseForm { id: FormId(id), sig: *b"MISC", edid: edids.iter().find(|e| e.0 == id).map(|e| e.1.to_string()), name: Some(format!("Item {id:X}")), script: None, prompt: None, voice_filter: false, data });
        }
        // The player, whose inventory the live Pip-Boy opens.
        forms.bases.insert(FormId::PLAYER_BASE, BaseForm { id: FormId::PLAYER_BASE, sig: *b"NPC_", edid: None, name: Some("Courier".into()), script: None, prompt: None, voice_filter: false, data: BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None }) });
        forms.sigs.insert(FormId::PLAYER_BASE, *b"NPC_");
        let forms: &'static FormStore = Box::leak(Box::new(forms));
        let refs: &'static RefTable = Box::leak(Box::new(RefTable::default()));
        let mut world = SimWorld::new(forms, refs, SimConfig::default());
        world.add_item(FormId::PLAYER_REF, FormId(items[0].0), 1).expect("the player carries something");
        SimState { forms, refs, world }
    }

    /// A small app with the pieces the live rules read: an open live inventory, `ItemUsed` and
    /// `FastTravelGo` messages.
    fn live_app(items: &[(u32, ItemKind)]) -> App {
        let mut app = App::new();
        app.add_message::<ItemUsed>().add_message::<FastTravelGo>().insert_resource(sim_with(items)).insert_resource(LiveMenu(true)).add_systems(Update, lower_on_events);
        let model = {
            let mut sim = app.world_mut().resource_mut::<SimState>();
            MenuModel::open_inventory(&mut sim.world).expect("an empty inventory opens")
        };
        app.insert_resource(ActiveMenu(Some(model)));
        app
    }

    /// The scripts see the live Pip-Boy as the full one while it is up and the mode 0 only once it is
    /// down, so a mod that animates an aid item's use (Hit - B42 Inject) starts its animation then: the
    /// uses made while it was up give one animation, of the last item, as from the full Pip-Boy.
    #[test]
    fn scripts_see_the_pipboy_until_the_live_one_is_down() {
        use super::super::pipboy_mode;
        let mode = |phase| pipboy_mode(&PipBoy { live: true, phase, ..default() });
        assert_eq!(mode(Phase::Raising), Some(2));
        assert_eq!(mode(Phase::Up), Some(3), "the uses made now take the mod's Pip-Boy branch");
        assert_eq!(mode(Phase::Lowering), Some(4));
        assert_eq!(mode(Phase::Down), None, "the Pip-Boy is closed: the animation may start");
    }

    /// An item added or taken away while the live Pip-Boy is up shows or goes from its list.
    #[test]
    fn the_live_inventory_follows_what_the_player_carries() {
        use crate::menu::model::Side;
        let mut app = live_app(&[(0x102, ItemKind::Weapon), (0x103, ItemKind::Weapon)]);
        app.add_systems(Update, refresh_inventory);
        let rows = |app: &App| app.world().resource::<ActiveMenu>().0.as_ref().expect("up").list(Side::Player).rows.len();
        app.update();
        let before = rows(&app);
        assert_eq!(before, 1, "the one weapon carried");
        app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, FormId(0x103), 1).unwrap();
        app.update();
        assert_eq!(rows(&app), 2, "a script gave another one while it was up");
        app.world_mut().resource_mut::<SimState>().world.remove_item(FormId::PLAYER_REF, FormId(0x102), 1).unwrap();
        app.update();
        assert_eq!(rows(&app), 1, "a script took one away");
    }

    /// Fast travelling from the live Pip-Boy puts it down.
    #[test]
    fn fast_travel_lowers_the_live_pipboy() {
        let mut app = live_app(&[(0x105, ItemKind::Misc)]);
        app.update();
        assert!(app.world().resource::<ActiveMenu>().0.is_some());
        app.world_mut().write_message(FastTravelGo(0x1234));
        app.update();
        assert!(app.world().resource::<ActiveMenu>().0.is_none());
    }

    /// The full Pip-Boy is not the live one's to put down: nothing happens to a paused menu.
    #[test]
    fn the_full_pipboy_is_left_alone() {
        let mut app = live_app(&[(0x100, ItemKind::Aid)]);
        app.insert_resource(LiveMenu(false));
        app.world_mut().write_message(ItemUsed { item: 0x100, limb: None });
        app.world_mut().write_message(FastTravelGo(0x1234));
        app.update();
        assert!(app.world().resource::<ActiveMenu>().0.is_some());
    }

    /// A player wearing a Pip-Boy (an apparel item in its slot) with the live inventory open.
    fn wearing_app(live: bool, pov: crate::control::Pov) -> App {
        let mut sim = sim_with(&[(0x107, ItemKind::Armor)]);
        sim.world.equip(FormId::PLAYER_REF, FormId(0x107)).unwrap();
        assert!(super::super::wears_pipboy(&sim));
        let model = MenuModel::open_inventory(&mut sim.world).unwrap();
        let mut app = App::new();
        app.insert_resource(sim).insert_resource(ActiveMenu(Some(model))).init_resource::<super::super::UsePipBoy>();
        app.insert_resource(PipBoy { live, ..default() }).insert_resource(PlayerControl { pov, ..default() });
        app
    }

    /// The glance raised in third person keeps the view (the body raises its arm, the screen is drawn small,
    /// `flat_screen`); in first person, and the full Pip-Boy from either, go to first person as before.
    #[test]
    fn the_glance_keeps_third_person_and_the_full_pipboy_does_not() {
        use crate::control::Pov;
        use bevy::ecs::system::RunSystemOnce;
        for (live, pov, kept) in [(true, Pov::Third, true), (true, Pov::First, false), (false, Pov::Third, false)] {
            let mut app = wearing_app(live, pov);
            app.world_mut().run_system_once(super::super::follow_menu).unwrap();
            let pip = app.world().resource::<PipBoy>();
            assert_eq!(pip.frame, super::super::Frame::Device, "worn: on the device");
            assert_eq!(pip.phase, Phase::Raising);
            let now = app.world().resource::<PlayerControl>().pov;
            assert_eq!(now == Pov::Third, kept, "live {live}, from {pov:?}: {now:?}");
            assert_eq!(pip.saved_pov.is_some(), !kept, "a kept view has nothing to give back");
            assert_eq!(super::super::glance_flat(pip), live, "only the live Pip-Boy's flat image is the small one");
        }
    }

    /// A menu opened the usual way is not the glance's live one.
    #[test]
    fn the_live_flag_is_cleared_by_another_menu() {
        let mut live = LiveMenu(true);
        live.0 = false;
        assert_eq!(live, LiveMenu::default());
    }

    /// Promoting the live Pip-Boy to the full Pip-Boy with Tab dispatches `OnMenuOpen 1002`
    /// against the live simulation world so Power Armor holo-panel scripts can restore the
    /// Pip-Boy slot mask.
    #[test]
    fn promoting_glance_to_full_pipboy_runs_menu_open_in_live_world() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_esm::{
            raw::{write_subrecords, Subrecord},
            Plugin,
        };
        use fnv_game::game::RunCtx;
        use fnv_sim::World as SimWorld;

        const TEST_PIPBOY: FormId = FormId(0x0001_5038);
        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let z = |text: &str| [text.as_bytes(), &[0]].concat();
        let rec = |sig: &[u8; 4], id: u32, subs: &[Subrecord]| {
            let body = write_subrecords(subs);
            [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
        };
        let top = |sig: &[u8; 4], body: &[u8]| {
            [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
        };
        let mut bmdt = Vec::with_capacity(8);
        bmdt.extend(super::super::PIPBOY_SLOT.to_le_bytes());
        bmdt.extend([0u8; 4]);
        let plugin_bytes = [
            rec(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
            top(b"NPC_", &rec(b"NPC_", FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))])),
            top(
                b"ARMO",
                &rec(
                    b"ARMO",
                    TEST_PIPBOY.0,
                    &[sub(b"EDID", z("PipBoy")), sub(b"FULL", z("Pip-Boy 3000")), sub(b"BMDT", bmdt)],
                ),
            ),
        ]
        .concat();
        let plugins = [Plugin::parse(&plugin_bytes, "PipBoyGlancePromoteTest.esm".into()).unwrap()];
        let mut script = crate::script::ScriptState::over_plugins(&plugins);
        let forms = script.rt.as_ref().unwrap().game.world.forms;
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::default());
        let mut sim_world = SimWorld::new(forms, refs, Default::default());
        sim_world.add_item(FormId::PLAYER_REF, TEST_PIPBOY, 1).unwrap();
        sim_world.equip_scripted(FormId::PLAYER_REF, TEST_PIPBOY).unwrap();
        sim_world.mutate_item_override(TEST_PIPBOY, |o| o.slots = Some(0));
        let mut sim = SimState { forms, refs, world: sim_world };
        {
            let rt = script.rt.as_mut().unwrap();
            let setup = r#"Begin Function {}
SetOnMenuOpenEventHandler (Begin Function {int iMenu}
    if Player.GetEquipped PipBoy
        SetEquipmentSlotsMask 64 PipBoy
    endif
End) 1 1002
End"#;
            crate::script::with_world(rt, &mut sim, |rt| {
                rt.game.run_query(setup, RunCtx::default()).unwrap();
            });
        }
        let model = MenuModel::open_inventory(&mut sim.world).unwrap();

        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::Tab);
        let mut app = App::new();
        app.insert_resource(keys)
            .init_resource::<ButtonInput<MouseButton>>()
            .insert_resource(Bindings::game_defaults())
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(NextState::<PlayState>::default())
            .insert_resource(crate::pause::Paused(false))
            .init_resource::<UsePipBoy>()
            .insert_resource(sim)
            .insert_resource(script)
            .insert_resource(ActiveMenu(Some(model)))
            .insert_resource(FreshMenu(false))
            .insert_resource(LiveMenu(true))
            .insert_resource(PipBoy { live: true, phase: Phase::Up, clip_time: GLANCE_HOLD, ..default() })
            .insert_resource(PlayerControl::default())
            .insert_resource(Glance { on: true, ..default() })
            .init_resource::<super::super::KeysTaken>();
        app.world_mut().run_system_once(update).unwrap();

        assert!(!app.world().resource::<LiveMenu>().0);
        assert!(!app.world().resource::<PipBoy>().live);
        assert_eq!(
            app.world().resource::<SimState>().world.effective_slots(TEST_PIPBOY),
            Some(super::super::PIPBOY_SLOT),
            "Tab promotion from Glance must run OnMenuOpen 1002 with the live simulation world"
        );
    }
}
