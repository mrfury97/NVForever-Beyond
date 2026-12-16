// #5255: the desktop build's chain (no touch module): raw gamepad axes through the
// game's own input processing into the lockpicking menu's keys, stick, apply and step.
fn stick_scene() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::input::InputPlugin, crate::pad::InputSwitchPlugin))
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(16)))
        .init_resource::<Bindings>().init_resource::<crate::pad::StickButtons>()
        .init_resource::<crate::pause::PlayClock>().init_resource::<LockpickStats>()
        .init_resource::<stick::PadPin>().init_resource::<NextState<PlayState>>()
        .insert_resource(crate::sim::test_world::sim(Vec::new(), Vec::new()))
        .insert_resource(ScriptState::over_no_plugins())
        .add_message::<LockpickInput>().add_message::<UiSound>().add_message::<LockOpened>()
        .add_systems(PreUpdate, crate::pad::update_stick_buttons.after(crate::pad::InputSwitchSystems::Switch));
    app.world_mut().resource_mut::<Bindings>().device = crate::bindings::InputDevice::Controller;
    app.world_mut().resource_mut::<Bindings>().automatic_input_switching = false;
    app.insert_resource(LockpickScreen(Some(Session {
        reference: FormId(7), practice: true, name: "Stick lock".into(),
        game: Picking::new(rules::Level::VeryEasy, 100.0, 2, 0.5, Settings::default()),
        status: None, opened: 1.0, pin_clip: PinClip::In, pin_since: 1.0, ended: None, help: None,
        words: Words { skill: "Skill".into(), picks: "Pins".into(), level: "Level".into(), exit: "Leave".into(), force_hint: "F".into(), exit_hint: "E".into() },
        leaving: None, moved: 0.0, aid_torque_until: None,
    })));
    app.add_systems(Update, (keys, stick::input, apply, step).chain());
    app.world_mut().spawn((Window { resolution: (960, 540).into(), focused: true, ..default() }, bevy::window::PrimaryWindow));
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    for _ in 0..3 {
        app.update(); // the stick and trigger are let go: armed
    }
    (app, pad)
}
fn stick_axis(app: &mut App, pad: Entity, axis: GamepadAxis, value: f32) {
    use bevy::input::gamepad::{RawGamepadAxisChangedEvent, RawGamepadEvent};
    app.world_mut().write_message(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(pad, axis, value)));
}
fn stick_trigger(app: &mut App, pad: Entity, value: f32) {
    use bevy::input::gamepad::{RawGamepadButtonChangedEvent, RawGamepadEvent};
    app.world_mut().write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(pad, GamepadButton::RightTrigger2, value)));
}
fn stick_pin(app: &App) -> f32 {
    app.world().resource::<LockpickScreen>().0.as_ref().unwrap().game.pin
}

#[test]
fn the_right_stick_turns_the_pin_on_the_desktop_chain() {
    let (mut app, pad) = stick_scene();
    let start = stick_pin(&app);
    stick_axis(&mut app, pad, GamepadAxis::RightStickX, 0.8);
    for _ in 0..10 {
        app.update();
    }
    let right = stick_pin(&app);
    assert!(right > start + 5.0, "a push right turns the pin right: {start} -> {right}");
    stick_axis(&mut app, pad, GamepadAxis::RightStickX, -1.0);
    for _ in 0..10 {
        app.update();
    }
    assert!(stick_pin(&app) < right - 5.0, "a push left turns it back");
    // Let go: the pin stays where it is (a rate, not an angle from the stick).
    stick_axis(&mut app, pad, GamepadAxis::RightStickX, 0.0);
    app.update();
    let held = stick_pin(&app);
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(stick_pin(&app), held);
    // The right stick puts no torque on the lock.
    assert_eq!(app.world().resource::<LockpickStats>().tries, 0);
}

#[test]
fn a_push_inside_the_dead_zone_turns_nothing() {
    let (mut app, pad) = stick_scene();
    let start = stick_pin(&app);
    // Under the right stick's dead zone (crate::pad::STICK_DEAD, 0.12).
    stick_axis(&mut app, pad, GamepadAxis::RightStickX, 0.09);
    for _ in 0..10 {
        app.update();
    }
    assert_eq!(stick_pin(&app), start);
}

#[test]
fn the_right_trigger_holds_torque() {
    let (mut app, pad) = stick_scene();
    stick_trigger(&mut app, pad, 1.0);
    for _ in 0..3 {
        app.update();
    }
    assert!(app.world().resource::<stick::PadPin>().torque);
    assert!(app.world().resource::<LockpickStats>().tries >= 1, "torque came on (Event::Turning)");
    stick_trigger(&mut app, pad, 0.0);
    app.update();
    assert!(!app.world().resource::<stick::PadPin>().torque);
}

#[test]
fn a_stick_pushed_as_the_menu_opens_waits_to_be_let_go() {
    let (mut app, pad) = stick_scene();
    // A new menu (another lock) opens with the stick already pushed.
    stick_axis(&mut app, pad, GamepadAxis::RightStickX, 1.0);
    app.update();
    app.world_mut().resource_mut::<LockpickScreen>().0.as_mut().unwrap().opened = 2.0;
    let start = stick_pin(&app);
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(stick_pin(&app), start, "the push from before the menu does not carry in");
    stick_axis(&mut app, pad, GamepadAxis::RightStickX, 0.0);
    app.update();
    stick_axis(&mut app, pad, GamepadAxis::RightStickX, 1.0);
    for _ in 0..5 {
        app.update();
    }
    assert!(stick_pin(&app) > start);
}

#[test]
fn the_keyboard_device_leaves_the_stick_alone() {
    let (mut app, pad) = stick_scene();
    app.world_mut().resource_mut::<Bindings>().device = crate::bindings::InputDevice::KeyboardMouse;
    let start = stick_pin(&app);
    stick_axis(&mut app, pad, GamepadAxis::RightStickX, 1.0);
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(stick_pin(&app), start);
}
