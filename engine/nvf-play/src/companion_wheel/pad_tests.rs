//! The wheel driven by a controller alone (#7350): the left stick points at a slice, A uses
//! it, B closes the wheel, the D-pad steps round it.

use super::*;
use crate::bindings::{Bindings, InputDevice};
use bevy::input::{
    gamepad::{RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent, RawGamepadEvent},
    InputPlugin,
};

#[derive(Resource, Default)]
struct Seen(Vec<WheelInput>);

fn collect(mut input: MessageReader<WheelInput>, mut seen: ResMut<Seen>) {
    seen.0.extend(input.read().copied());
}

fn button(label: &'static str, command: Command) -> WheelButton {
    WheelButton { command, alt: false, enabled: true, label, context: None }
}

/// An open wheel with the eight buttons, the controller the input device.
fn scene() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, InputPlugin, bevy::state::app::StatesPlugin))
        .insert_state(PlayState::Menu)
        .init_resource::<Bindings>()
        .init_resource::<crate::pad::StickButtons>()
        .init_resource::<crate::pad::MenuKeys>()
        .insert_resource(crate::pause::Paused(false))
        .init_resource::<Seen>()
        .add_message::<WheelInput>()
        .add_plugins(crate::pad::InputSwitchPlugin)
        .add_systems(
            PreUpdate,
            (crate::pad::update_stick_buttons, crate::pad::menu_keys).chain().after(crate::pad::InputSwitchSystems::Switch),
        )
        .add_systems(Update, (keys, collect).chain());
    app.world_mut().resource_mut::<Bindings>().device = InputDevice::Controller;
    let buttons: Vec<WheelButton> = Command::ALL.iter().map(|c| button(c.name(), *c)).collect();
    let unavailable = vec![None; buttons.len()];
    app.insert_resource(WheelScreen(Some(Session {
        companion: FormId(0x001732D1),
        name: "ED-E".into(),
        buttons,
        unavailable,
        selected: None,
        exit_hover: false,
        fresh: false,
        refreshed: 0.0,
    })));
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    app.update();
    app.update();
    (app, pad)
}

fn press(app: &mut App, pad: Entity, b: GamepadButton, down: bool) {
    app.world_mut().write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(pad, b, if down { 1.0 } else { 0.0 })));
    app.update();
}

fn tap(app: &mut App, pad: Entity, b: GamepadButton) {
    press(app, pad, b, true);
    press(app, pad, b, false);
}

fn stick(app: &mut App, pad: Entity, x: f32, y: f32) {
    for (axis, v) in [(GamepadAxis::LeftStickX, x), (GamepadAxis::LeftStickY, y)] {
        app.world_mut().write_message(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(pad, axis, v)));
    }
    app.update();
}

fn selected(app: &App) -> Option<usize> {
    app.world().resource::<WheelScreen>().0.as_ref().and_then(|s| s.selected)
}

#[test]
fn the_stick_points_at_the_slice_in_its_direction() {
    // Up and a little right: the first slice (between 30° and 60° from straight up).
    let up_right = Vec2::new((45f32).to_radians().sin(), (45f32).to_radians().cos());
    assert_eq!(aimed(up_right), Some(0));
    // Straight right (90° to 120° is the second slice's edge, 60° to 90° ...): each slice
    // is hit at its middle angle.
    for (i, s) in SLICES.iter().enumerate() {
        let a = (s.from + s.to) / 2.0;
        assert_eq!(aimed(Vec2::new(a.sin(), a.cos())), Some(i), "slice {i}");
    }
    // Resting near the middle, or pointing straight up or down (the gaps), picks nothing.
    assert_eq!(aimed(up_right * 0.3), None);
    assert_eq!(aimed(Vec2::new(0.0, 1.0)), None);
    assert_eq!(aimed(Vec2::new(0.0, -1.0)), None);
}

#[test]
fn a_controller_alone_picks_and_uses_a_slice_and_closes_the_wheel() {
    let (mut app, pad) = scene();
    // The stick toward the lower left: Open Inventory (slice 7, 270° to 300°).
    let a = (SLICES[6].from + SLICES[6].to) / 2.0;
    stick(&mut app, pad, a.sin(), a.cos());
    assert_eq!(selected(&app), Some(6));
    // Let go: the pick stays.
    stick(&mut app, pad, 0.0, 0.0);
    assert_eq!(selected(&app), Some(6));
    // A uses it.
    tap(&mut app, pad, GamepadButton::South);
    assert_eq!(app.world().resource::<Seen>().0, vec![WheelInput::Use(Command::OpenInventory)]);
    // The D-pad steps round from it.
    tap(&mut app, pad, GamepadButton::DPadRight);
    assert_eq!(selected(&app), Some(7));
    tap(&mut app, pad, GamepadButton::DPadLeft);
    assert_eq!(selected(&app), Some(6));
    // B closes the wheel.
    tap(&mut app, pad, GamepadButton::East);
    assert_eq!(app.world().resource::<Seen>().0.last(), Some(&WheelInput::Close));
}
