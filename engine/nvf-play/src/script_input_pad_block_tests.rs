//! #8723: DisableControl, DisableButton and DisableKey of Activate against the controller's
//! button, with made-up scripts. A loot menu that blocks Activate while it takes must keep
//! the controller's press from activating, on the press, while it is held, and at its
//! release (a press sharing Activate's built-in grab hold acts on release,
//! `crate::pad::resolver`), even when the script lifts the block before the release.
//! Driven through `script_input` and the resolver as the game runs them; no OS input.
use super::*;
use crate::bindings::{Bindings, InputDevice};
use crate::pad::binding::PadBinding;
use crate::pad::PadInput;
use crate::script::ScriptState;
use fnv_game::game::RunCtx;

/// What `ControlInput` says of Activate each frame, as the activation reads it.
#[derive(Resource, Default)]
struct Seen {
    /// Frames Activate was just pressed (an activation).
    presses: u32,
    /// Activate held this frame.
    held: bool,
}

fn read(input: ControlInput, mut seen: ResMut<Seen>) {
    seen.held = input.pressed(Control::Activate);
    seen.presses += u32::from(input.just_pressed(Control::Activate));
}

/// Activate's index in the extender's controls (`GAME_CONTROLS`' order).
fn activate_code() -> usize {
    GAME_CONTROLS.iter().position(|(c, _, _)| *c == Control::Activate).unwrap()
}

/// A controller game with the resolver, or without (a plain press on its own button).
fn game(resolver: bool) -> (App, Entity) {
    let mut app = App::new();
    let mut bindings = Bindings::default();
    bindings.device = InputDevice::Controller;
    assert_eq!(bindings.pad_binding(Control::Activate), Some(PadBinding::Press(PadInput::Button(GamepadButton::South))), "Activate is on A by default");
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<Time<Real>>()
        .insert_resource(bindings)
        .init_resource::<ScriptBlocked>()
        .init_resource::<crate::pad::StickButtons>()
        .init_resource::<Seen>()
        .add_message::<MouseWheel>()
        .insert_resource(ScriptState::over_no_plugins())
        .add_systems(PreUpdate, script_input)
        .add_systems(Update, read);
    if resolver {
        app.init_resource::<crate::pad::resolver::PadResolver>()
            .add_systems(PreUpdate, crate::pad::resolver::resolve.after(script_input));
    }
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    app.update();
    (app, pad)
}

fn run(app: &mut App, line: &str) {
    let mut state = app.world_mut().resource_mut::<ScriptState>();
    state.rt.as_mut().unwrap().game.run_query(&format!("Begin Function {{}}\n{line}\nEnd"), RunCtx::default()).unwrap();
}

/// One frame with A as given: Bevy's gamepad system would move last frame's state first;
/// here the press and release edges are set by hand, then cleared for the next frame.
fn frame(app: &mut App, pad: Entity, a: Option<bool>) {
    {
        let mut g = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
        let d = g.digital_mut();
        d.clear();
        match a {
            Some(true) => d.press(GamepadButton::South),
            Some(false) => d.release(GamepadButton::South),
            None => {}
        }
    }
    app.update();
}

fn presses(app: &App) -> u32 {
    app.world().resource::<Seen>().presses
}

/// The whole press: down, held some frames, up, a frame after.
fn press_and_release(app: &mut App, pad: Entity, mid: impl FnOnce(&mut App)) {
    frame(app, pad, Some(true));
    for _ in 0..3 {
        frame(app, pad, None);
    }
    mid(app);
    frame(app, pad, None);
    frame(app, pad, Some(false));
    frame(app, pad, None);
}

#[test]
fn a_plain_controller_press_activates_once() {
    for resolver in [false, true] {
        let (mut app, pad) = game(resolver);
        press_and_release(&mut app, pad, |_| {});
        assert_eq!(presses(&app), 1, "resolver {resolver}");
    }
}

#[test]
fn disable_control_of_activate_closes_the_controllers_button() {
    for resolver in [false, true] {
        let (mut app, pad) = game(resolver);
        run(&mut app, &format!("DisableControl {}", activate_code()));
        frame(&mut app, pad, Some(true));
        assert!(!app.world().resource::<Seen>().held, "resolver {resolver}: a disabled Activate is not held");
        press_and_release(&mut app, pad, |_| {});
        assert_eq!(presses(&app), 0, "resolver {resolver}: no activation, on press, hold or release");
        // Enabled again: the next press acts.
        run(&mut app, &format!("EnableControl {}", activate_code()));
        press_and_release(&mut app, pad, |_| {});
        assert_eq!(presses(&app), 1, "resolver {resolver}");
    }
}

#[test]
fn a_block_lifted_before_the_release_does_not_let_that_press_act() {
    for (block, lift) in [
        (format!("DisableControl {}", activate_code()), format!("EnableControl {}", activate_code())),
        ("DisableButton 4096".to_string(), "EnableButton 4096".to_string()),
    ] {
        for resolver in [false, true] {
            let (mut app, pad) = game(resolver);
            run(&mut app, &block);
            press_and_release(&mut app, pad, |app| run(app, &lift));
            assert_eq!(presses(&app), 0, "{block}, resolver {resolver}: the press began closed");
            press_and_release(&mut app, pad, |_| {});
            assert_eq!(presses(&app), 1, "{block}, resolver {resolver}: the next press acts");
        }
    }
}

#[test]
fn disable_button_closes_only_the_buttons_it_names() {
    for resolver in [false, true] {
        // B (8192) is not Activate's: A still activates.
        let (mut app, pad) = game(resolver);
        run(&mut app, "DisableButton 8192");
        press_and_release(&mut app, pad, |_| {});
        assert_eq!(presses(&app), 1, "resolver {resolver}");
        // A (4096), as part of every button (63487).
        let (mut app, pad) = game(resolver);
        run(&mut app, "DisableButton 63487");
        press_and_release(&mut app, pad, |_| {});
        assert_eq!(presses(&app), 0, "resolver {resolver}");
    }
}

/// [hypothesis, docs/handoff/observer-checks/8723-disabled-activate-on-a-controller.md] DisableKey names a keyboard scancode:
/// it closes E, not the controller's A. If the original shows otherwise, this test changes
/// with that observation.
#[test]
fn disable_key_of_activates_key_leaves_the_controller_to_disable_control() {
    for resolver in [false, true] {
        let (mut app, pad) = game(resolver);
        let e = app.world().resource::<Bindings>().get(Control::Activate).key.and_then(key_code).expect("Activate has a key");
        run(&mut app, &format!("DisableKey {e}"));
        frame(&mut app, pad, None);
        assert!(app.world().resource::<ScriptBlocked>().keys.contains(&KeyCode::KeyE), "the key is closed");
        press_and_release(&mut app, pad, |_| {});
        assert_eq!(presses(&app), 1, "resolver {resolver}");
    }
}
