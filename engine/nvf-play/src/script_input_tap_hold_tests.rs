//! #7548: a physical hold of a bound key or mouse button overlapped by a script's TapKey or
//! TapControl of the same input, driven through Bevy's own input systems (physical
//! messages -> `ButtonInput` -> `script_input` -> the script runtime's tick). Each frame
//! compares the raw pressed state with the script polling snapshot (IsKeyPressed,
//! IsControlPressed) and counts the scripts' key-down/key-up events: the hold persists
//! through the tap's expiry, and lets go exactly once, at the real release. A tap with no
//! physical hold still ends on its own. No OS input or window.
use super::*;
use crate::bindings::Bindings;
use crate::script::ScriptState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::MouseButtonInput;
use bevy::input::{ButtonState, InputPlugin};
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;

/// The inputs under test: Forward is control 0 on W (DIK 0x11), Use is control 4 on the
/// left mouse button (code 256), as `GAME_CONTROLS` binds them by default.
#[derive(Clone, Copy, Debug)]
enum Input {
    Key,
    Mouse,
}

impl Input {
    fn code(self) -> u16 {
        match self {
            Input::Key => 0x11,
            Input::Mouse => MOUSE_BASE,
        }
    }
    fn control(self) -> f64 {
        match self {
            Input::Key => 0.0,
            Input::Mouse => 4.0,
        }
    }
}

/// How the script taps the input.
#[derive(Clone, Copy, Debug)]
enum Tap {
    Key,
    Control,
}

fn tick(mut state: ResMut<ScriptState>) {
    state.rt.as_mut().unwrap().game.tick();
}

fn app(input: Input) -> App {
    let mut app = App::new();
    app.add_plugins(InputPlugin)
        .init_resource::<Bindings>()
        .init_resource::<ScriptBlocked>()
        .insert_resource(ScriptState::over_no_plugins())
        .add_systems(PreUpdate, script_input.after(bevy::input::InputSystems))
        .add_systems(Update, tick);
    let code = input.code();
    let mut state = app.world_mut().resource_mut::<ScriptState>();
    let game = &mut state.rt.as_mut().unwrap().game;
    let files = fnv_ui::MemSource::default()
        .with("keys.xml", r#"<menu name="HUDMainMenu"><_Downs>0</_Downs><_Ups>0</_Ups></menu>"#);
    game.ui_tree.load_menu(&files, "keys.xml").unwrap();
    let setup = format!(
        "Begin Function {{}}\n\
         SetOnKeyDownEventHandler (Begin Function {{int key}}\n\
         SetUIFloat \"HUDMainMenu/_Downs\" ((GetUIFloat \"HUDMainMenu/_Downs\") + 1)\nEnd) 1 {code}\n\
         SetOnKeyUpEventHandler (Begin Function {{int key}}\n\
         SetUIFloat \"HUDMainMenu/_Ups\" ((GetUIFloat \"HUDMainMenu/_Ups\") + 1)\nEnd) 1 {code}\n\
         End"
    );
    game.run_query(&setup, RunCtx::default()).unwrap();
    app
}

/// The player's hand on the device: one press or release message, no repeat.
fn physical(app: &mut App, input: Input, state: ButtonState) {
    let window = Entity::PLACEHOLDER;
    match input {
        Input::Key => {
            app.world_mut().write_message(KeyboardInput {
                key_code: KeyCode::KeyW, logical_key: Key::Character("w".into()), state, text: None, repeat: false, window,
            });
        }
        Input::Mouse => {
            app.world_mut().write_message(MouseButtonInput { button: MouseButton::Left, state, window });
        }
    }
}

fn call(app: &mut App, name: &str, arg: f64) -> XVal {
    let mut state = app.world_mut().resource_mut::<ScriptState>();
    let game = &mut state.rt.as_mut().unwrap().game;
    fnv_extender::nvse::call(game, &RunCtx::default(), name, None, &[XVal::Num(arg)])
        .expect("published extender input API")
        .expect("valid input arguments")
}

/// A script's tap, between frames as a script's own run would issue it.
fn tap(app: &mut App, input: Input, how: Tap) {
    match how {
        Tap::Key => call(app, "tapkey", f64::from(input.code())),
        Tap::Control => call(app, "tapcontrol", input.control()),
    };
}

/// One frame of the snapshot: the raw `ButtonInput` state after `script_input`, its
/// just-released edge, the script polling of the key and of its control, and the scripts'
/// key-down and key-up event counts so far.
#[derive(Debug, PartialEq)]
struct Frame {
    raw: bool,
    released: bool,
    key: bool,
    control: bool,
    downs: f64,
    ups: f64,
}

fn frame(app: &mut App, input: Input) -> Frame {
    app.update();
    let (raw, released) = match input {
        Input::Key => {
            let k = app.world().resource::<ButtonInput<KeyCode>>();
            (k.pressed(KeyCode::KeyW), k.just_released(KeyCode::KeyW))
        }
        Input::Mouse => {
            let m = app.world().resource::<ButtonInput<MouseButton>>();
            (m.pressed(MouseButton::Left), m.just_released(MouseButton::Left))
        }
    };
    let key = call(app, "iskeypressed", f64::from(input.code())) == XVal::Num(1.0);
    let control = call(app, "iscontrolpressed", input.control()) == XVal::Num(1.0);
    let mut state = app.world_mut().resource_mut::<ScriptState>();
    let ui = &state.rt.as_mut().unwrap().game.ui_tree;
    let downs = ui.get_float("HUDMainMenu/_Downs").unwrap();
    let ups = ui.get_float("HUDMainMenu/_Ups").unwrap();
    Frame { raw, released, key, control, downs, ups }
}

fn held(downs: f64, ups: f64) -> Frame {
    Frame { raw: true, released: false, key: true, control: true, downs, ups }
}

fn hold_then_tap(input: Input, how: Tap) {
    let mut app = app(input);
    let case = format!("{input:?} hold, {how:?} tap");
    physical(&mut app, input, ButtonState::Pressed);
    assert_eq!(frame(&mut app, input), held(1.0, 0.0), "{case}: the physical press");
    tap(&mut app, input, how);
    assert_eq!(frame(&mut app, input), held(1.0, 0.0), "{case}: the tap's frame");
    // The tap expires here; the player still holds the input.
    for n in 0..3 {
        assert_eq!(frame(&mut app, input), held(1.0, 0.0), "{case}: frame {n} past the tap's expiry");
    }
    physical(&mut app, input, ButtonState::Released);
    let up = Frame { raw: false, released: true, key: false, control: false, downs: 1.0, ups: 1.0 };
    assert_eq!(frame(&mut app, input), up, "{case}: the real release");
    let after = Frame { released: false, ..up };
    assert_eq!(frame(&mut app, input), after, "{case}: one release only");
}

#[test]
fn a_tapkey_of_a_held_key_keeps_the_hold_until_the_real_release() {
    hold_then_tap(Input::Key, Tap::Key);
}

#[test]
fn a_tapcontrol_of_a_held_key_keeps_the_hold_until_the_real_release() {
    hold_then_tap(Input::Key, Tap::Control);
}

#[test]
fn a_tapkey_of_a_held_mouse_button_keeps_the_hold_until_the_real_release() {
    hold_then_tap(Input::Mouse, Tap::Key);
}

#[test]
fn a_tapcontrol_of_a_held_mouse_button_keeps_the_hold_until_the_real_release() {
    hold_then_tap(Input::Mouse, Tap::Control);
}

/// The control: a tap with no physical hold presses the input for its one frame, then
/// lets go on its own.
#[test]
fn a_tap_without_a_physical_hold_still_ends() {
    for input in [Input::Key, Input::Mouse] {
        for how in [Tap::Key, Tap::Control] {
            let case = format!("{input:?} {how:?} tap alone");
            let mut app = app(input);
            assert!(!frame(&mut app, input).raw, "{case}: nothing held");
            tap(&mut app, input, how);
            let f = frame(&mut app, input);
            assert!(f.raw && !f.released, "{case}: the tap's frame presses the input: {f:?}");
            let f = frame(&mut app, input);
            assert!(!f.raw && f.released && !f.key && !f.control, "{case}: the tap ends: {f:?}");
            let f = frame(&mut app, input);
            assert!(!f.raw && !f.released && !f.key && !f.control, "{case}: and stays ended: {f:?}");
        }
    }
}

/// The player presses the input while a script's tap holds it down: the press is the
/// player's from then on, so the tap's end leaves it down until the real release.
#[test]
fn a_physical_press_during_a_tap_outlives_the_tap() {
    for input in [Input::Key, Input::Mouse] {
        for how in [Tap::Key, Tap::Control] {
            let case = format!("{input:?} pressed during a {how:?} tap");
            let mut app = app(input);
            frame(&mut app, input);
            tap(&mut app, input, how);
            assert!(frame(&mut app, input).raw, "{case}: the tap's frame");
            physical(&mut app, input, ButtonState::Pressed);
            for n in 0..3 {
                let f = frame(&mut app, input);
                assert!(f.raw && !f.released && f.key && f.control, "{case}: frame {n} past the tap: {f:?}");
            }
            physical(&mut app, input, ButtonState::Released);
            let f = frame(&mut app, input);
            assert!(!f.raw && f.released && !f.key && !f.control && f.ups == 1.0, "{case}: the real release: {f:?}");
        }
    }
}
