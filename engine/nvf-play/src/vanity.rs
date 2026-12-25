//! The vanity cameras: the idle one, and the one on a key.
//!
//! **The idle vanity camera**: when the player has touched nothing for a while, the camera
//! goes out to third person and slowly circles them; any input ends it.
//!
//! - **When** [observed: FalloutNV.esm `fVanityModeAutoDelay` 120; hypothesis: its meaning,
//!   seconds without input before the vanity camera starts, from its name]: after the
//!   setting's seconds with no key, mouse button, mouse motion or controller input, while
//!   the game is played (no menu), the HUD is up and the free camera is off. 0 or less
//!   turns it off [design].
//! - **What** [hypothesis: the original's circling camera is not captured; observer check
//!   109]: the same circling camera as Toggle POV held (`crate::control::Orbit`), turning
//!   [`TURN_RATE`] radians a second around the player, from first person the view going to
//!   third meanwhile.
//! - **The end**: the first input of any kind (it still does what it does), a menu, or the
//!   HUD going. The camera swings back behind the player and the view stays third person,
//!   as after Toggle POV held [design: the owner's rule for that camera, 2026-10-19]. The
//!   player's Vanity Camera Returns to First Person tweak puts a view that was first person
//!   back to first person, after this camera and after Toggle POV held
//!   ([`end_view`]).
//!
//! **The vanity camera on a key** (Gameplay › Camera › Vanity camera on a key, off by
//! default [owner 2026-12-07, #6536]), NVForever's own:
//!
//! - **Start**: in third person, a double tap of the Vanity Camera key (Z by default, the
//!   game's Grab key; `crate::bindings::KeyTaps`) starts a free orbit around the player: the
//!   circling camera of Toggle POV held (`crate::control::Orbit`), turned by the look. Grab on
//!   the same key acts on a hold of it meanwhile, and whenever the key works ([`Vanity::armed`]).
//!   Not while moving, nor while another camera has the view (the character creator's, a
//!   cinematic or a minigame's, the detached camera, the console's free camera).
//! - **The swing**: the mouse turns the orbit [`VanityKey::swing`] times as far as it turns the
//!   view, 5 across and 3 up and down by default [design, #6536: the values of the settings
//!   file the owner chose, under `fVanityModeXMult` and `fVanityModeYMult`; hypothesis: their
//!   meaning, the orbit's turn a mouse count as a multiple of the look's; observed: FalloutNV.esm
//!   has no game setting of either name] ([`swing`], `crate::player::mouse_look`). A
//!   controller's right stick turns it as Toggle POV's hold does.
//! - **The distance**: the camera comes no farther from the player than [`VanityKey::distance`],
//!   300 by default [design, #6536: the settings file's `fChaseCameraMax`; observed: no game
//!   setting of FalloutNV.esm] ([`camera_distance`], `crate::control::place_camera`); the
//!   wheel's zoom is kept for after.
//! - **The end**: the key's double tap again, any movement (the movement keys or stick, Auto
//!   Move), leaving third person (Toggle POV), a menu or another camera. The camera swings back
//!   behind the player and the view stays third person. Toggle POV pressed keeps its own
//!   hold of the orbit, as when it is pressed at any time.
//!
//! The rows: the switch `vanity-camera-key`, then `vanity-camera-swing-x`,
//! `vanity-camera-swing-y` and `vanity-camera-distance`, greyed while it is off (the layout's
//! `NEEDS`); the Controls row of Vanity Camera is greyed while it is off too ([`key_greyed`]).
//!
//! Log: `vanity camera: on after N s idle` and `vanity camera: off (why)`; `vanity: on (key): …`,
//! `vanity: off (why)` and `vanity: not on (key): moving`.

use crate::bindings::{Control, ControlInput};
use crate::control::{PlayerControl, Pov};
use crate::control::{stop_part, stop_value};
use crate::settings::{Setting, Slider};
use crate::sim::SimState;
use crate::{PlayState, PlaySet};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;

/// How fast the idle camera circles, radians a second [design: a turn in about 42 s].
pub const TURN_RATE: f32 = 0.15;
/// Seconds without input when the master lacks `fVanityModeAutoDelay` [observed: its
/// value in FalloutNV.esm].
pub const DEFAULT_DELAY: f32 = 120.0;
/// A stick pushed this far counts as input [design].
const STICK_DEAD: f32 = 0.2;

/// The mouse's turn of the orbit on a key across and up and down, as multiples of its turn of
/// the view (module notes).
pub const SWING: Vec2 = Vec2::new(5.0, 3.0);
/// The swing rows' choices: 0.5 to 10 in steps of 0.5 [design].
const SWING_LEAST: f32 = 0.5;
const SWING_STEP: f32 = 0.5;
const SWING_CHOICES: usize = 20;
/// The orbit on a key comes no farther from the player than this, game units (module notes).
pub const DISTANCE: f32 = 300.0;
/// The distance row's choices: 100 to 450, the wheel's farthest (`crate::control::MAX_DISTANCE`),
/// in steps of 25 [design].
const DISTANCE_LEAST: f32 = 100.0;
const DISTANCE_STEP: f32 = 25.0;
const DISTANCE_CHOICES: usize = 15;

/// The vanity cameras' state: the idle one's and the one on a key.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct Vanity {
    /// Seconds without input.
    pub idle: f32,
    /// The camera circles now, and whether the view was first person when it began.
    pub on: Option<bool>,
    /// The vanity camera on a key orbits now ([`KeyOrbit`]).
    pub key: Option<KeyOrbit>,
    /// The Vanity Camera key works now (its switch on, playing in third person, no other
    /// camera): its double tap is read, and Grab on the same key waits for a hold
    /// (`crate::bindings::KeyTaps`).
    pub armed: bool,
}

/// The vanity camera on a key while it orbits: its rows as they are now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyOrbit {
    /// The camera comes no farther from the player than this, game units.
    pub cap: f32,
    /// The mouse's turn of the orbit across and up and down, as multiples of the look's.
    pub swing: Vec2,
}

/// The Gameplay › Camera rows of the vanity camera on a key (module notes).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct VanityKey {
    /// `vanity-camera-key`: a double tap of the Vanity Camera key orbits the camera.
    pub on: bool,
    /// `vanity-camera-swing-x`, `vanity-camera-swing-y`: the mouse's turn of the orbit across
    /// and up and down, as multiples of its turn of the view.
    pub swing: Vec2,
    /// `vanity-camera-distance`: the camera no farther from the player, game units.
    pub distance: f32,
}

impl Default for VanityKey {
    fn default() -> Self {
        VanityKey { on: false, swing: SWING, distance: DISTANCE }
    }
}

/// The third-person camera's distance for the player's zoom `distance`: no farther than the
/// vanity camera's cap while it orbits on its key (`crate::control::place_camera`).
pub fn camera_distance(distance: f32, vanity: Option<&Vanity>) -> f32 {
    vanity.and_then(|v| v.key).map_or(distance, |k| distance.min(k.cap))
}

/// The look's turn `delta` of the circling camera, swung as the vanity camera on a key's rows
/// ask while it orbits: the mouse's turn times [`KeyOrbit::swing`] (`stick`: a controller's
/// right stick, left as it is) (`crate::player::mouse_look`).
pub fn swing(delta: Vec2, vanity: Option<&Vanity>, stick: bool) -> Vec2 {
    match vanity.and_then(|v| v.key) {
        Some(k) if !stick => delta * k.swing,
        _ => delta,
    }
}

/// What the Vanity Camera binding's Controls row says while its switch is off
/// (`crate::stance::binding_greyed`).
pub const KEY_OFF: &str = "Turn on Vanity Camera on a Key in Gameplay > Camera first.";

/// Why the Vanity Camera binding is greyed now (its switch is off); `None`: it is not, or no
/// switch is registered (a test app).
pub fn key_greyed(world: &World) -> Option<&'static str> {
    world.get_resource::<VanityKey>().is_some_and(|k| !k.on).then_some(KEY_OFF)
}

impl Vanity {
    /// One frame of `dt` seconds: whether there was input, and whether the camera may
    /// circle now at all (`allowed`). What changed: `Some(true)` the camera starts,
    /// `Some(false)` it ends.
    pub fn step(&mut self, dt: f32, input: bool, allowed: bool, delay: f32) -> Option<bool> {
        if input || !allowed || delay <= 0.0 {
            self.idle = 0.0;
            return self.on.take().map(|_| false);
        }
        self.idle += dt;
        (self.on.is_none() && self.idle >= delay).then_some(true)
    }
}

/// The view after a circling camera ends: first person again when it was so and the
/// player's tweak asks for it, else third person.
pub fn end_view(was_first: bool, return_first: bool) -> Pov {
    if was_first && return_first {
        Pov::First
    } else {
        Pov::Third
    }
}

/// A swing row's multiple at its slider part, and the part of a multiple.
fn swing_at(part: f32) -> f32 {
    stop_value(part, SWING_LEAST, SWING_STEP, SWING_CHOICES)
}

fn swing_part(m: f32) -> f32 {
    stop_part(m, SWING_LEAST, SWING_STEP, SWING_CHOICES)
}

/// The distance row's units at its slider part, and the part of a distance.
fn distance_at(part: f32) -> f32 {
    stop_value(part, DISTANCE_LEAST, DISTANCE_STEP, DISTANCE_CHOICES)
}

fn distance_part(d: f32) -> f32 {
    stop_part(d, DISTANCE_LEAST, DISTANCE_STEP, DISTANCE_CHOICES)
}

pub struct VanityPlugin;

impl Plugin for VanityPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Vanity>()
            .init_resource::<VanityKey>()
            .add_systems(Update, idle.in_set(PlaySet::Input).before(crate::control::read_controls))
            // After the controls (Toggle POV's own hold of the orbit), before the look turns it.
            .add_systems(Update, key.in_set(PlaySet::Input).after(crate::control::read_controls).before(crate::player::mouse_look));
        let group = crate::pause::GROUP_MENUS;
        crate::settings::add_setting(
            app,
            Setting {
                key: "vanity-camera-key",
                group,
                label: "Vanity camera on a key",
                note: "On: in third person, double-tap the Vanity Camera key (Z, Grab's) to orbit the camera around you with the mouse; holding Z still grabs. Off: Z only grabs.",
                switches: "",
                get: |w| w.resource::<VanityKey>().on,
                set: |w, on| w.resource_mut::<VanityKey>().on = on,
                slider: None,
            },
        );
        for (key, label, note, slider) in [
            (
                "vanity-camera-swing-x",
                "Vanity camera turn speed",
                "How far the mouse swings the vanity camera around you, as a multiple of how far it turns the view.",
                Slider::choice(SWING_CHOICES, |w| swing_part(w.resource::<VanityKey>().swing.x), |w, v| w.resource_mut::<VanityKey>().swing.x = swing_at(v), |v| format!("{:.1}x", swing_at(v))),
            ),
            (
                "vanity-camera-swing-y",
                "Vanity camera tilt speed",
                "How far the mouse swings the vanity camera up and down, as a multiple of how far it turns the view.",
                Slider::choice(SWING_CHOICES, |w| swing_part(w.resource::<VanityKey>().swing.y), |w, v| w.resource_mut::<VanityKey>().swing.y = swing_at(v), |v| format!("{:.1}x", swing_at(v))),
            ),
            (
                "vanity-camera-distance",
                "Vanity camera distance",
                "The vanity camera stays within this many units of you, however far the mouse wheel zoomed out.",
                Slider::choice(DISTANCE_CHOICES, |w| distance_part(w.resource::<VanityKey>().distance), |w, v| w.resource_mut::<VanityKey>().distance = distance_at(v), |v| format!("{:.0}", distance_at(v))),
            ),
        ] {
            crate::settings::add_setting(app, Setting::slider(key, group, label, note, slider));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn idle(
    time: Res<Time>,
    state: Res<State<PlayState>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    pads: Query<&Gamepad>,
    view: Option<Res<crate::hud::HudView>>,
    free: Option<Res<crate::free_cam::FreeCam>>,
    sim: Option<Res<SimState>>,
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    mut control: ResMut<PlayerControl>,
    mut vanity: ResMut<Vanity>,
) {
    let pad = pads.iter().any(|p| p.get_pressed().next().is_some() || p.left_stick().length() > STICK_DEAD || p.right_stick().length() > STICK_DEAD);
    let input = keys.get_pressed().next().is_some() || mouse.get_pressed().next().is_some() || motion.delta != Vec2::ZERO || pad;
    let c = &*control;
    let allowed = *state.get() == PlayState::Playing
        && view.is_some_and(|v| v.shown)
        && !free.is_some_and(|f| f.on)
        && c.portrait.is_none()
        && !c.cinematic
        && !c.auto_move
        && !c.orbit.free
        && (vanity.on.is_some() || !c.orbit.held);
    let delay = sim.and_then(|s| s.world.setting_f32("fVanityModeAutoDelay")).unwrap_or(DEFAULT_DELAY);
    let was_first = vanity.on;
    match vanity.step(time.delta_secs(), input, allowed, delay) {
        Some(true) => {
            vanity.on = Some(control.pov == Pov::First);
            control.orbit.held = true;
            control.orbit.moved = true;
            info!("vanity camera: on after {delay:.0} s idle");
        }
        Some(false) => {
            control.orbit = control.orbit.released();
            let back = tweaks.is_some_and(|t| t.vanity_returns_first);
            control.pov = end_view(was_first.unwrap_or(false), back);
            info!("vanity camera: off ({}), the view {:?}", if input { "input" } else { "not allowed now" }, control.pov);
        }
        None => {}
    }
    if vanity.on.is_some() {
        let o = &mut control.orbit;
        o.yaw = (o.yaw + TURN_RATE * time.delta_secs() + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    }
}

/// The vanity camera on a key (module notes): whether its key works, its start and end, and
/// its rows while it orbits.
fn key(input: ControlInput, state: Res<State<PlayState>>, rows: Res<VanityKey>, free: Option<Res<crate::free_cam::FreeCam>>, mut control: ResMut<PlayerControl>, mut vanity: ResMut<Vanity>) {
    let c = &*control;
    let playing = *state.get() == PlayState::Playing;
    // Another camera has the view: the character creator's, a cinematic or a minigame's, the
    // detached camera, the console's free camera.
    let other = c.portrait.is_some() || c.cinematic || c.scene_cam || c.orbit.free || free.is_some_and(|f| f.on);
    vanity.armed = rows.on && playing && c.pov == Pov::Third && !other;
    let moving = [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight].into_iter().any(|m| input.pressed(m)) || input.move_stick().is_some_and(|v| v != Vec2::ZERO) || c.auto_move;
    // With Orbit Camera on a controller binding of its own, Toggle POV switches the view at
    // once (`crate::control::read_controls`): that is leaving third person, below.
    let orbit_key = if input.bindings.split_moved(Control::OrbitCamera) { Control::OrbitCamera } else { Control::TogglePov };
    let rows_now = KeyOrbit { cap: rows.distance, swing: rows.swing };
    if vanity.key.is_some() {
        // (why, whether the orbit is let go here; Toggle POV's press keeps its own hold of it).
        let end = if input.just_pressed(Control::VanityCamera) {
            Some(("key", true))
        } else if moving {
            Some(("movement", true))
        } else if input.just_pressed(orbit_key) {
            Some((crate::bindings::label(orbit_key), false))
        } else if c.pov != Pov::Third {
            Some(("left third person", true))
        } else if !playing {
            Some(("not playing", true))
        } else if other {
            Some(("another camera", true))
        } else if !c.orbit.held {
            Some(("the orbit let go", false))
        } else if !rows.on {
            Some(("switched off", true))
        } else {
            None
        };
        match end {
            Some((why, release)) => {
                vanity.key = None;
                if release {
                    control.orbit = control.orbit.released();
                }
                info!("vanity: off ({why})");
            }
            None => vanity.key = Some(rows_now),
        }
    } else if vanity.armed && input.just_pressed(Control::VanityCamera) {
        if moving {
            info!("vanity: not on (key): moving");
            return;
        }
        let o = &mut control.orbit;
        (o.held, o.moved, o.look_after) = (true, true, None);
        vanity.key = Some(rows_now);
        info!(
            "vanity: on (key): no farther than {:.0} units (the zoom at {:.0}), the mouse swinging it {:.1} x across and {:.1} x up and down",
            rows.distance, control.distance, rows.swing.x, rows.swing.y
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_starts_after_the_delay_and_any_input_ends_it() {
        let mut v = Vanity::default();
        assert_eq!(v.step(60.0, false, true, 120.0), None);
        assert_eq!(v.step(59.0, false, true, 120.0), None);
        assert_eq!(v.step(1.0, false, true, 120.0), Some(true));
        v.on = Some(true);
        assert_eq!(v.step(1.0, false, true, 120.0), None);
        assert_eq!(v.step(0.1, true, true, 120.0), Some(false));
        assert_eq!((v.on, v.idle), (None, 0.0));
        // Input before the delay starts the count again; a menu does too.
        assert_eq!(v.step(100.0, false, true, 120.0), None);
        assert_eq!(v.step(0.1, false, false, 120.0), None);
        assert_eq!(v.step(100.0, false, true, 120.0), None);
        // 0 turns it off.
        assert_eq!(v.step(1000.0, false, true, 0.0), None);
    }

    #[test]
    fn the_view_after_it_by_the_tweak() {
        assert_eq!(end_view(true, false), Pov::Third);
        assert_eq!(end_view(true, true), Pov::First);
        assert_eq!(end_view(false, true), Pov::Third);
    }

    /// #6536: only while the orbit on a key is on does the camera keep within its distance and
    /// the mouse swing it faster; a controller's stick is left as it is.
    #[test]
    fn the_key_orbit_caps_the_distance_and_swings_only_the_mouse() {
        let off = Vanity::default();
        let on = Vanity { key: Some(KeyOrbit { cap: 300.0, swing: SWING }), ..default() };
        assert_eq!((camera_distance(450.0, Some(&off)), camera_distance(450.0, None)), (450.0, 450.0));
        assert_eq!((camera_distance(450.0, Some(&on)), camera_distance(170.0, Some(&on))), (300.0, 170.0));
        let d = Vec2::new(0.25, -0.5);
        assert_eq!(swing(d, Some(&on), false), Vec2::new(1.25, -1.5));
        assert_eq!((swing(d, Some(&on), true), swing(d, Some(&off), false)), (d, d));
    }

    /// The rows' sliders keep their values on their steps: the defaults, the ends, and a
    /// value between steps taken to the nearest.
    #[test]
    fn the_sliders_round_trip_their_values() {
        for m in [0.5, 3.0, 5.0, 10.0] {
            assert_eq!(swing_at(swing_part(m)), m);
        }
        assert_eq!(swing_at(swing_part(4.8)), 5.0);
        for d in [100.0, 300.0, 450.0] {
            assert_eq!(distance_at(distance_part(d)), d);
        }
        assert_eq!(distance_at(distance_part(1000.0)), 450.0);
    }

    /// #6536: in third person with its switch on, a double tap of the Vanity Camera key (as
    /// `crate::bindings::KeyTaps` gives it) starts the orbit; movement, the double tap again
    /// and leaving third person end it, the orbit let go; Toggle POV's press keeps its hold.
    #[test]
    fn a_double_tap_orbits_and_movement_the_key_or_first_person_ends_it() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<crate::bindings::KeyTaps>()
            .insert_resource(PlayerControl { pov: Pov::Third, ..default() })
            .insert_resource(VanityKey { on: true, ..default() })
            .init_resource::<Vanity>()
            .add_systems(Update, key);
        let double_tap = |app: &mut App, down: bool| {
            let mut t = app.world_mut().resource_mut::<crate::bindings::KeyTaps>();
            t.double = crate::pad::resolver::VirtualButton { pressed: down, before: !down };
        };
        let on = |app: &App| (app.world().resource::<Vanity>().key.is_some(), app.world().resource::<PlayerControl>().orbit.held);
        app.update();
        assert!(app.world().resource::<Vanity>().armed, "third person, the switch on");
        double_tap(&mut app, true);
        app.update();
        assert_eq!(on(&app), (true, true));
        double_tap(&mut app, false);
        app.update();
        assert_eq!(on(&app), (true, true), "it stays on");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        app.update();
        assert_eq!(on(&app), (false, false), "movement ends it");
        double_tap(&mut app, true);
        app.update();
        assert_eq!(on(&app), (false, false), "not while moving");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::KeyW);
        double_tap(&mut app, false);
        app.update();
        double_tap(&mut app, true);
        app.update();
        assert_eq!(on(&app), (true, true));
        double_tap(&mut app, false);
        app.update();
        double_tap(&mut app, true);
        app.update();
        assert_eq!(on(&app), (false, false), "the double tap again ends it");
        double_tap(&mut app, false);
        app.update();
        double_tap(&mut app, true);
        app.update();
        double_tap(&mut app, false);
        app.world_mut().resource_mut::<PlayerControl>().pov = Pov::First;
        app.update();
        assert_eq!(on(&app), (false, false), "first person ends it");
        assert!(!app.world().resource::<Vanity>().armed, "and its key rests there");
        app.world_mut().resource_mut::<PlayerControl>().pov = Pov::Third;
        app.update();
        double_tap(&mut app, true);
        app.update();
        assert_eq!(on(&app), (true, true));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyF);
        double_tap(&mut app, false);
        app.update();
        assert_eq!(on(&app), (false, true), "Toggle POV's press ends it and keeps the orbit's hold");
    }
}
