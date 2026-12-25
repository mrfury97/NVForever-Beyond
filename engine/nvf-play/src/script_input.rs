//! The extender's input functions' side in the engine (task D6;
//! docs/spec-notes/ext-input.md): each frame, right after Bevy reads the devices, the
//! keys and mouse buttons held and the controls' bindings go to the script runtime
//! (`fnv_game::script_input`), the keys scripts disabled go to [`ScriptBlocked`] (which
//! `bindings::ControlInput` leaves out, so the player's controls ignore them), and the
//! keys scripts tapped are pressed for one frame.

use fnv_extender::traits::*;
use crate::bindings::{dik_key, Binding, Bindings, Control, ControlInput, GAME_CONTROLS, GAME_INI_CONTROLS};
use bevy::prelude::*;
use bevy::input::mouse::MouseWheel;
use bevy::window::PrimaryWindow;
use fnv_sim::FormId;
use fnv_game::script_input::MOUSE_BASE;

pub struct ScriptInputPlugin;

/// Physical script input observes acknowledged cursor state before callbacks.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ScriptInputSet;

impl Plugin for ScriptInputPlugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::Handover.configure(app);
        crate::player::MoveStep::Scripts.configure(app);
        crate::os_key_layout::capture_main_thread();
        app.init_resource::<ScriptBlocked>()
            .init_resource::<MenuPadButtons>()
            .add_message::<MouseWheel>()
            .configure_sets(PreUpdate, ScriptInputSet.after(bevy::input::InputSystems).after(crate::codemods::FrameBegin).before(crate::pipboy::TouchPointerSet))
            // [design, #2200] Scripts see consumed switching presses as absent too.
            .add_systems(PreUpdate, script_input.in_set(ScriptInputSet).after(crate::pad::device::automatic).after(crate::pad::update_stick_buttons))
            .add_systems(PreUpdate, publish_virtual_controls.run_if(resource_exists::<Bindings>).after(script_input).before(crate::pipboy::TouchPointerSet).after(crate::pad::PlatformInputSystems::Remember).before(bevy::ui::UiSystems::Focus))
            // The player's state the scripts read (sights up, for the HUD bars' aiming
            // condition) is handed over after combat has updated it this frame and before
            // the scripts run [design]; so is the magazine's count (GetPlayerCurrentAmmoRounds
            // reads this frame's, after a shot, #7899).
            .add_systems(Update, tell_player_state.in_set(crate::ScriptStep::Handover).after(crate::PlaySet::Activation))
            // The mod-file roots are in place, and `tell_magazine` applies the scripts' pending
            // ammo writes (SetPlayerCurrentAmmoRounds), which must reach combat before it
            // steps: first in the frame, before any system of `Update` reads the script
            // runtime or the magazine (#7899).
            .add_systems(First, (mod_file_roots, tell_magazine).chain())
            // The scripts' moves (SetPlayerMovementFlags, Jump, SetAutoMove, SetVelEx) go on
            // the controls once they are read and before the player's body steps on them;
            // after the step, the next frame's controls would overwrite them (#7899).
            .add_systems(Update, script_moves.in_set(crate::player::MoveStep::Scripts).after(crate::PlaySet::Input).before(crate::PlaySet::Physics));
    }
}

/// The keys and mouse buttons scripts disabled (DisableKey, DisableControl), and on a
/// controller the controls DisableControl disabled and the buttons DisableButton did
/// (#8723): DisableControl, with JIP, "also covers a controller" [documented:
/// DisableControl; EnableControl; docs/spec-notes/ext-input.md §3], DisableButton takes
/// the controller button bits [documented: DisableButton; ext-input.md §3a].
#[derive(Resource, Default)]
pub struct ScriptBlocked {
    pub keys: Vec<KeyCode>,
    pub mouse: Vec<MouseButton>,
    /// The controls DisableControl disabled, closed on the controller too.
    pub controls: Vec<Control>,
    /// The controller buttons DisableButton disabled, as the extender's bits.
    pub pad_buttons: u32,
    /// Controls whose controller press began, or went on, while scripts closed them: closed
    /// until the button is let go, the frame it comes up included [design, #8723]. As a
    /// disabled key's press never acts once the key is enabled again, a press acted on at
    /// its release (a press sharing a hold, `crate::pad::resolver`) does not act when the
    /// script's block was lifted before the release.
    pub pad_latched: Vec<Control>,
}

impl ScriptBlocked {
    /// Whether controller button `b` is closed by DisableButton.
    pub fn pad_button(&self, b: GamepadButton) -> bool {
        pad_bit(b) & self.pad_buttons != 0
    }
}

/// The controller buttons the open menu has for its own keys this frame, which the
/// controller functions read as up (`crate::pad::menu_taken_buttons`) [hypothesis, #9216];
/// empty while playing or on the keyboard.
#[derive(Resource, Default, Debug)]
pub struct MenuPadButtons(pub Vec<GamepadButton>);

/// The extender's bit of a controller button ([`PAD_BITS`]); 0 for one it has none for.
pub(crate) fn pad_bit(b: GamepadButton) -> u32 {
    PAD_BITS.iter().find(|(p, _)| *p == b).map_or(0, |(_, m)| *m)
}

/// The actual non-key movement view used by IsControlPressed, without inventing
/// physical keys. Both the publisher and App regression use this central admission.
pub fn admitted_virtual_controls(input: &ControlInput) -> std::collections::BTreeSet<u8> {
    GAME_CONTROLS[..GAME_INI_CONTROLS].iter().enumerate().filter_map(|(i,(c,_,_))|
        (matches!(c,Control::Forward|Control::Back|Control::SlideLeft|Control::SlideRight) && input.touch_movement_pressed(*c)).then_some(i as u8)).collect()
}
fn publish_virtual_controls(input: ControlInput, mut script: Option<ResMut<crate::script::ScriptState>>) {
    if let Some(rt)=script.as_deref_mut().and_then(|s|s.rt.as_mut()) {
        rt.game.input.virtual_controls=admitted_virtual_controls(&input);
    }
}

/// The extender's code of a mouse button: 256 left, 257 right, 258 middle, then the extra
/// buttons [documented: Template:DirectX Scancodes].
fn mouse_code(b: MouseButton) -> Option<u16> {
    Some(MOUSE_BASE
        + match b {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
            MouseButton::Back => 3,
            MouseButton::Forward => 4,
            MouseButton::Other(n) if n < 8 => n,
            MouseButton::Other(_) => return None,
        })
}

fn mouse_of(code: u16) -> Option<MouseButton> {
    [MouseButton::Left, MouseButton::Right, MouseButton::Middle, MouseButton::Back, MouseButton::Forward, MouseButton::Other(5), MouseButton::Other(6), MouseButton::Other(7)]
        .into_iter()
        .find(|&b| mouse_code(b) == Some(code))
}

fn key_code(k: KeyCode) -> Option<u16> {
    (0u8..=255).find(|&c| dik_key(c) == Some(k)).map(u16::from)
}

#[cfg(test)]
#[test]
fn console_tab_stays_hidden_from_script_polling_and_handlers_until_release() {
    use bevy::input::{ButtonState, InputPlugin, keyboard::{Key, KeyboardInput}};
    use crate::{console::{Console, ReadFocusModifiers, capture_tab}, script::ScriptState};
    use fnv_game::game::RunCtx;
    use fnv_script::vm::XVal;

    let mut app = App::new();
    app.add_plugins(InputPlugin)
        .add_message::<bevy::window::WindowFocused>()
        .init_resource::<Console>()
        .init_resource::<ReadFocusModifiers>()
        .init_resource::<ScriptBlocked>()
        .insert_resource(ScriptState::over_no_plugins())
        .add_systems(PreUpdate, (capture_tab, script_input).chain().after(bevy::input::InputSystems))
        .add_systems(Update, |mut state: ResMut<ScriptState>| state.rt.as_mut().unwrap().game.tick());
    app.world_mut().resource_mut::<Console>().open = true;
    let code = key_code(KeyCode::Tab).unwrap();
    {
        let mut state = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut state.rt.as_mut().unwrap().game;
        let files = fnv_ui::MemSource::default().with("keys.xml", r#"<menu name="HUDMainMenu"><_Downs>0</_Downs></menu>"#);
        game.ui_tree.load_menu(&files, "keys.xml").unwrap();
        let setup = format!(
            "Begin Function {{}}\nSetFunctionValue (SetOnKeyDownEventHandler (Begin Function {{int key}}\n\
             SetUIFloat \"HUDMainMenu/_Downs\" ((GetUIFloat \"HUDMainMenu/_Downs\") + 1)\nEnd) 1 {code})\nEnd"
        );
        assert_eq!(game.run_query(&setup, RunCtx::default()).unwrap(), XVal::Num(1.0));
    }
    let send_tab = |app: &mut App, state, repeat| {
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Tab, logical_key: Key::Tab, state, text: None, repeat, window: Entity::PLACEHOLDER,
        });
    };
    let check = |app: &mut App, pressed, downs| {
        app.update();
        let mut state = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut state.rt.as_mut().unwrap().game;
        let value = fnv_extender::nvse::call(game, &RunCtx::default(), "iskeypressed", None, &[XVal::Num(f64::from(code))]).unwrap().unwrap();
        assert_eq!(value, XVal::Num(pressed));
        assert_eq!(game.ui_tree.get_float("HUDMainMenu/_Downs"), Some(downs));
    };

    send_tab(&mut app, ButtonState::Pressed, false);
    check(&mut app, 0.0, 0.0);
    send_tab(&mut app, ButtonState::Released, false);
    check(&mut app, 0.0, 0.0);
    app.world_mut().resource_mut::<Console>().open = false;
    send_tab(&mut app, ButtonState::Pressed, false);
    check(&mut app, 1.0, 1.0);
    send_tab(&mut app, ButtonState::Released, false);
    check(&mut app, 0.0, 1.0);

    app.world_mut().resource_mut::<Console>().open = true;
    send_tab(&mut app, ButtonState::Pressed, false);
    check(&mut app, 0.0, 1.0);
    app.world_mut().resource_mut::<Console>().open = false;
    send_tab(&mut app, ButtonState::Pressed, true);
    check(&mut app, 0.0, 1.0);
    send_tab(&mut app, ButtonState::Released, false);
    send_tab(&mut app, ButtonState::Pressed, false);
    check(&mut app, 1.0, 2.0);
    check(&mut app, 1.0, 2.0);
}

/// Let go of a key or mouse button the scripts pressed.
fn release(c: u16, keys: &mut ButtonInput<KeyCode>, mouse: &mut ButtonInput<MouseButton>) {
    match c.checked_sub(MOUSE_BASE) {
        Some(_) => mouse_of(c).into_iter().for_each(|b| mouse.release(b)),
        None => dik_key(c as u8).into_iter().for_each(|k| keys.release(k)),
    }
}

/// This frame's physical key and mouse-button messages, read beside Bevy's own input
/// systems; absent in apps without the input plugin.
type PhysicalMessages<'w> = (
    Option<Res<'w, Messages<bevy::input::keyboard::KeyboardInput>>>,
    Option<Res<'w, Messages<bevy::input::mouse::MouseButtonInput>>>,
);

#[derive(Default)]
struct PhysicalCursors(
    bevy::ecs::message::MessageCursor<bevy::input::keyboard::KeyboardInput>,
    bevy::ecs::message::MessageCursor<bevy::input::mouse::MouseButtonInput>,
);

/// The key and mouse codes whose last physical message since the previous run was a
/// press: the player pressed them again while a script's tap held them down, so ending the
/// tap must not let them go.
fn physical_downs(physical: &PhysicalMessages, cursors: &mut PhysicalCursors) -> std::collections::BTreeSet<u16> {
    use bevy::input::ButtonState;
    let mut last = std::collections::BTreeMap::new();
    if let Some(m) = physical.0.as_deref() {
        for e in cursors.0.read(m) {
            if let Some(c) = key_code(e.key_code) {
                last.insert(c, e.state == ButtonState::Pressed);
            }
        }
    }
    if let Some(m) = physical.1.as_deref() {
        for e in cursors.1.read(m) {
            if let Some(c) = mouse_code(e.button) {
                last.insert(c, e.state == ButtonState::Pressed);
            }
        }
    }
    last.into_iter().filter_map(|(c, down)| down.then_some(c)).collect()
}

/// Whether a menu is open and where (`crate::pad::menu_open_at`), and the buttons it has
/// for its own, written for `tell_player_state`.
type MenuNow<'w> = (Option<Res<'w, State<crate::PlayState>>>, Option<Res<'w, crate::pause::Paused>>, crate::pad::MenuPages<'w>, Option<ResMut<'w, MenuPadButtons>>);

#[allow(clippy::too_many_arguments)]
fn script_input(
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut bindings: Option<ResMut<Bindings>>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    primary: Query<Entity, With<PrimaryWindow>>,
    mut blocked: ResMut<ScriptBlocked>,
    switching: Option<Res<crate::pad::SwitchingInput>>,
    pads: crate::pad::ActionPads,
    (sticks, resolver): (Option<Res<crate::pad::StickButtons>>, Option<Res<crate::pad::resolver::PadResolver>>),
    mut tapped: Local<Vec<u16>>,
    mut script_held: Local<Vec<u16>>,
    console: Option<Res<crate::console::Console>>,
    physical: PhysicalMessages,
    mut cursors: Local<PhysicalCursors>,
    (play, paused, pages, mut menu_pad): MenuNow,
) {
    // Last frame's taps end, except where the player's own press holds the input now
    // [design, #7548]: a tap of a key the player already held never joins `tapped` (below),
    // and a real press of a tapped key in the frame since keeps it down until the real
    // key-up, which Bevy applies itself.
    let down = physical_downs(&physical, &mut cursors);
    for c in tapped.drain(..).filter(|c| !down.contains(c)) {
        release(c, &mut keys, &mut mouse);
    }
    // Wheel directions are physical pulses, not MouseButton::Other aliases. Drain
    // current messages even without a runtime/window so they cannot replay later.
    let window = primary.single().ok();
    let mut wheel_codes = [false; 2];
    for event in wheel.read() {
        if Some(event.window) != window || !event.y.is_finite() { continue; }
        if event.y > 0.0 { wheel_codes[0] = true; }
        else if event.y < 0.0 { wheel_codes[1] = true; }
    }
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let top_menu = rt.game.top_menu();
    let input = &mut rt.game.input;
    input.key_layout.get_or_insert_with(crate::os_key_layout::query);
    // Keys scripts held last frame and no longer hold (ReleaseKey, ReleaseControl) are let go.
    for c in script_held.drain(..).filter(|c| !input.script_held.contains(c)) {
        release(c, &mut keys, &mut mouse);
    }
    // SetControl's changes reach the player's controls first.
    if let Some(b) = bindings.as_deref_mut() {
        for (c, mouse, code) in std::mem::take(&mut input.rebinds) {
            let Some(&(control, _, _)) = GAME_CONTROLS.get(c) else { continue };
            let old = b.get(control);
            let new = if mouse {
                Binding { mouse: code.and_then(mouse_of), ..old }
            } else {
                Binding { key: code.and_then(|k| u8::try_from(k).ok()).and_then(dik_key), ..old }
            };
            b.set(control, new);
        }
    }
    let action_keys = switching.as_ref().map_or_else(|| std::borrow::Cow::Borrowed(&*keys), |s| s.filter(&keys));
    let action_mouse = switching.as_ref().map_or_else(|| std::borrow::Cow::Borrowed(&*mouse), |s| s.filter(&mouse));
    // This snapshot drives polling, bound controls, and script key edges.
    input.held = action_keys.get_pressed()
        .filter(|&&k| !console.as_ref().is_some_and(|c| c.captures_key(k)))
        .filter_map(|&k| key_code(k)).chain(action_mouse.get_pressed().filter_map(|&b| mouse_code(b))).collect();
    drop((action_keys, action_mouse));
    // 264/265 are the documented up/down wheel codes. Rebuilding held each frame
    // releases a direction immediately when that frame has no matching message.
    input.held.extend(wheel_codes.into_iter().zip([MOUSE_BASE + 8, MOUSE_BASE + 9])
        .filter_map(|(pressed, code)| pressed.then_some(code)));
    if let Some(b) = bindings.as_deref() {
        // The engine's controls are the extender's 0–27, in the same order.
        input.bindings = GAME_CONTROLS[..GAME_INI_CONTROLS].iter().map(|(c, _, _)| {
            let bind = b.get(*c);
            (bind.key.and_then(key_code), bind.mouse.and_then(mouse_code))
        }).collect();
    }
    // Before taps/holds below alter engine keys: use the published input snapshot,
    // selected device and the same controller binding reader as ControlInput.
    // DisableControl blocks gameplay, not these documented event transitions.
    // An open menu's buttons are its keys (`crate::pad::menu_keys`), not the game controls
    // bound to them: the Pip-Boy's LT pages it and is no Aim to the scripts, and its own
    // buttons read as up to the controller functions [hypothesis, #9216].
    let controller = bindings.as_deref().is_some_and(|b| b.device == crate::bindings::InputDevice::Controller);
    let (taken, own) = crate::pad::menu_open_at(play.as_deref(), paused.as_deref(), top_menu, &pages)
        .filter(|_| controller)
        .map_or_else(Default::default, |at| crate::pad::menu_taken_buttons(at, pages.wasd()));
    input.event_controls = bindings.as_deref().map(|b| {
        let keys = !controller || crate::bindings::keys_with_pad();
        GAME_CONTROLS.iter().take(fnv_game::script_input::CONTROLS).enumerate().fold(0, |mask, (c, (control, _, _))| {
            let keyboard = keys && input.bindings.get(c).is_some_and(|(k, m)| [*k, *m].into_iter().flatten().any(|code| input.held.contains(&code)));
            let menu_has = taken.iter().any(|x| crate::bindings::pad_buttons_of(b, *control).1.contains(x));
            let pad = controller && !menu_has && crate::bindings::pad_control_held(b, *control, resolver.as_deref(), &pads, sticks.as_deref());
            mask | (u32::from(keyboard || pad) << c)
        })
    });
    let codes = input.blocked();
    blocked.keys = codes.iter().filter(|&&c| c < MOUSE_BASE).filter_map(|&c| dik_key(c as u8)).collect();
    blocked.mouse = codes.iter().filter_map(|&c| mouse_of(c)).collect();
    // On a controller DisableControl closes the control itself, DisableButton its buttons
    // (`ControlInput`'s pad path reads them) [documented: ext-input.md §3, §3a; #8723].
    blocked.controls = input.disabled_controls.iter().filter_map(|&c| GAME_CONTROLS[..GAME_INI_CONTROLS].get(usize::from(c)).map(|(c, _, _)| *c)).collect();
    blocked.pad_buttons = rt.game.jip2.told.pad.disabled_buttons;
    if let Some(b) = bindings.as_deref() {
        let down = |x: GamepadButton| pads.iter().any(|g| g.pressed(x) || g.just_released(x));
        let latched = std::mem::take(&mut blocked.pad_latched);
        blocked.pad_latched = GAME_CONTROLS.iter().map(|(c, _, _)| *c).filter(|&c| {
            let (_, buttons) = crate::bindings::pad_buttons_of(b, c);
            buttons.iter().any(|&x| down(x)) && (latched.contains(&c) || crate::bindings::script_closes_pad(b, &blocked, c))
        }).collect();
    } else {
        blocked.pad_latched.clear();
    }
    for c in std::mem::take(&mut input.taps).into_iter().chain(input.script_held.iter().copied()) {
        // Down already (the player's hold, or a script's): this tap is no press of its own
        // and so has nothing to let go of next frame [design, #7548].
        let already = match c.checked_sub(MOUSE_BASE) {
            Some(_) => mouse_of(c).is_some_and(|b| mouse.pressed(b)),
            None => dik_key(c as u8).is_some_and(|k| keys.pressed(k)),
        };
        match c.checked_sub(MOUSE_BASE) {
            Some(_) => mouse_of(c).into_iter().for_each(|b| mouse.press(b)),
            None => dik_key(c as u8).into_iter().for_each(|k| keys.press(k)),
        }
        if !already && !input.script_held.contains(&c) {
            tapped.push(c);
        }
    }
    script_held.extend(input.script_held.iter().copied());
    sync_pad_state(&mut rt.game, &pads, &own);
    if let Some(m) = menu_pad.as_deref_mut() {
        m.0 = own;
    }
}

/// The rounds in the player's magazine for GetPlayerCurrentAmmoRounds.
fn tell_magazine(mut combat: Option<ResMut<crate::combat::Combat>>, mut script: Option<ResMut<crate::script::ScriptState>>) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    // SetPlayerCurrentAmmoRounds: the rounds go in the weapon in hand.
    if let (Some(n), Some(c)) = (rt.game.other.set_magazine.take(), combat.as_deref_mut()) {
        if let Some((w, _)) = c.magazine_for_save() {
            c.restore_magazine((w, n), None);
        }
    }
    rt.game.player_magazine = combat.and_then(|c| c.magazine_for_save()).map(|m| m.1);
}

/// The player's speed resources script_moves reads back for GetRunSpeed.
type PlayerSpeeds<'w> = (Option<Res<'w, crate::player::MoveSpeeds>>, Option<Res<'w, crate::player::StatSpeed>>, Option<Res<'w, crate::player::PerkSpeed>>);

/// What scripts ask of the player's and actors' moves (`fnv_extender::nvse_jg9`: Jump,
/// SetAutoMove, SetPlayerMovementFlags, SetVelEx), after the controls are read so this
/// frame's moves carry them; and what those functions read back: the player's run speed,
/// spread, grenade hold and view.
#[allow(clippy::too_many_arguments)]
fn script_moves(
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut control: Option<ResMut<crate::control::PlayerControl>>,
    mut intent: Option<ResMut<crate::player::MoveIntent>>,
    mut phys: Option<ResMut<crate::phys::PhysState>>,
    mut knocks: Option<ResMut<Messages<crate::combat::Knockback>>>,
    combat: Option<Res<crate::combat::Combat>>,
    speeds: PlayerSpeeds,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let st = &mut rt.game.other.jg9;
    for who in std::mem::take(&mut st.jumps) {
        if who == FormId::PLAYER_REF {
            if let Some(i) = intent.as_deref_mut() {
                i.jump = true;
            }
        } else if let Some(b) = phys.as_deref_mut().and_then(|p| p.npcs.get_mut(&who.0)) {
            b.jump = true;
        }
        info!("script moves: {who} jumps");
    }
    if let (Some(on), Some(c)) = (st.auto_move.take(), control.as_deref_mut()) {
        c.auto_move = on;
        info!("script moves: auto move {}", if on { "on" } else { "off" });
    }
    // The flags as the keys: forward and back, left and right, walking, running and
    // sneaking, jumping (SetPlayerMovementFlags' page lists them).
    if let (Some(f), Some(i)) = (st.move_flags.take(), intent.as_deref_mut()) {
        i.analog_scale = 1.0; // An explicit script movement request owns its native pace.
        let axis = |plus: u32, minus: u32| f32::from(u8::from(f & plus != 0)) - f32::from(u8::from(f & minus != 0));
        i.forward = axis(1, 2);
        i.right = axis(8, 4);
        if f & (256 | 512) != 0 {
            i.walk = f & 256 != 0 && f & 512 == 0;
        }
        i.sneak = f & 1024 != 0;
        i.jump |= f & 4096 != 0;
    }
    for (who, v) in std::mem::take(&mut st.velocities) {
        let line = set_vel_ex(who, v, phys.as_deref_mut(), knocks.as_deref_mut());
        info!("script moves: {line}");
    }
    let (moves, stat, perk) = speeds;
    if let Some(m) = moves {
        let factor = stat.map_or(1.0, |s| s.0) * perk.map_or(1.0, |p| p.0);
        st.run_speeds.insert(FormId::PLAYER_REF, m.run * factor);
    }
    if let Some(c) = combat {
        if let Some(s) = c.player_spread {
            st.spreads.insert(FormId::PLAYER_REF, s);
        }
        st.grenade_hold = c.grenade_hold;
    }
    st.third_person = control.as_deref().is_some_and(|c| c.pov != crate::control::Pov::First);
}

/// SetVelEx's velocity on `who`: "Same as SetVel but accepts all three axes at once"
/// [documented: GECK wiki SetVelEx], so a character goes up or down at z and is pushed
/// along the ground at (x, y) as the console's SetVel pushes it (`crate::console::set_vel`,
/// one push along the two axes together); a loose object's bodies take all three. It is
/// not `SetActorVelocity`'s one-frame override (`PhysState::apply_script_velocity`): no
/// documented source says SetVelEx holds for one frame only. Speeds are clamped to
/// `fnv_phys::MAX_CHAR_SPEED` as SetVel's are [design]; non-finite ones never arrive
/// (`fnv_extender::nvse_jg9` drops them).
fn set_vel_ex(who: FormId, v: [f32; 3], phys: Option<&mut crate::phys::PhysState>, knocks: Option<&mut Messages<crate::combat::Knockback>>) -> String {
    let Some(p) = phys else { return "SetVelEx: no physics in this run".into() };
    let id = who.0;
    let c = v.map(|x| fnv_phys::clamp_char_axis(x).unwrap_or(0.0));
    let ch = if who == FormId::PLAYER_REF { p.player.as_mut() } else { p.npcs.get_mut(&id).map(|n| &mut n.ch) };
    let Some(ch) = ch else {
        let n: usize = (0..3).map(|axis| p.world.set_ref_velocity(id, axis, c[axis])).max().unwrap_or(0);
        return format!("SetVelEx: {who} at ({:.0}, {:.0}, {:.0}) units/s ({n} bodies)", c[0], c[1], c[2]);
    };
    if c[2] != 0.0 {
        ch.vertical_speed = c[2];
        ch.grounded = false;
    }
    let [hx, hy] = fnv_phys::clamp_char_horizontal([c[0], c[1]]);
    let along = hx.hypot(hy);
    if let (true, Some(k)) = (along > 0.0, knocks) {
        let dir = [hx / along, hy / along];
        k.write(crate::combat::Knockback { form_id: id, dir, speed: along, secs: crate::console::SET_VEL_SECS, attacker: 0, blow: 0, power: false });
    }
    format!("SetVelEx: {who} {:.0} units/s up, pushed {along:.0} units/s along the ground", c[2])
}

#[cfg(test)]
mod set_vel_ex_tests {
    use super::*;

    /// SetVelEx pushes as SetVel does (a `SET_VEL_SECS` knockback along the ground, the
    /// vertical speed set at once), not a one-frame override; made-up values.
    #[test]
    fn set_vel_ex_pushes_like_set_vel_and_sets_no_one_frame_override() {
        let mut phys = crate::phys::PhysState::default();
        let mut ch = phys.world.add_character(0x14, fnv_phys::CharacterParams::default(), [0.0; 3]);
        ch.grounded = true;
        phys.player = Some(ch);
        let mut knocks = Messages::<crate::combat::Knockback>::default();

        let line = set_vel_ex(FormId::PLAYER_REF, [30.0, 40.0, 120.0], Some(&mut phys), Some(&mut knocks));
        assert!(line.contains("120 units/s up, pushed 50 units/s along the ground"), "{line}");
        let pushed: Vec<_> = knocks.drain().collect();
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0].form_id, 0x14);
        assert!((pushed[0].dir[0] - 0.6).abs() < 1e-6 && (pushed[0].dir[1] - 0.8).abs() < 1e-6);
        assert_eq!(pushed[0].speed, 50.0);
        assert_eq!(pushed[0].secs, crate::console::SET_VEL_SECS);
        let ch = phys.player.as_ref().unwrap();
        assert_eq!(ch.vertical_speed, 120.0);
        assert!(!ch.grounded);
        assert_eq!(phys.player_script_vel, crate::phys::ScriptVelocity::default(), "SetVelEx sets no one-frame override");

        // Huge finite speeds are clamped as SetVel clamps them.
        set_vel_ex(FormId::PLAYER_REF, [90_000.0, 0.0, 90_000.0], Some(&mut phys), Some(&mut knocks));
        let pushed: Vec<_> = knocks.drain().collect();
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0].speed, fnv_phys::MAX_CHAR_SPEED);
        assert_eq!(phys.player.as_ref().unwrap().vertical_speed, fnv_phys::MAX_CHAR_SPEED);
    }
}

/// The pad's buttons as the extender's controller functions number them
/// (`fnv_extender::nvse_jip2::Pad`).
const PAD_BITS: [(GamepadButton, u32); 14] = [
    (GamepadButton::DPadUp, 0x1),
    (GamepadButton::DPadDown, 0x2),
    (GamepadButton::DPadLeft, 0x4),
    (GamepadButton::DPadRight, 0x8),
    (GamepadButton::Start, 0x10),
    (GamepadButton::Select, 0x20),
    (GamepadButton::LeftThumb, 0x40),
    (GamepadButton::RightThumb, 0x80),
    (GamepadButton::LeftTrigger, 0x100),
    (GamepadButton::RightTrigger, 0x200),
    (GamepadButton::South, 0x1000),
    (GamepadButton::East, 0x2000),
    (GamepadButton::West, 0x4000),
    (GamepadButton::North, 0x8000),
];

/// Whether a physics character is airborne (`!grounded && !swimming`, matching
/// `crate::pipboy::data::travel` and `crate::combat`) [design].
fn character_in_air(c: &fnv_phys::Character) -> bool {
    !c.grounded && !c.swimming
}

/// Sync `Motion::in_air` for the player and every loaded physics NPC before scripts run,
/// preserving other `Motion` fields and clearing stale `in_air` flags when `PhysState` or
/// an actor's character is absent [design].
fn sync_motion_in_air(game: &mut fnv_game::game::Game, phys: Option<&crate::phys::PhysState>) {
    for (&id, motion) in &mut game.senses.motion {
        let ch = phys.and_then(|p| {
            if id == FormId::PLAYER_REF {
                p.player.as_ref()
            } else {
                p.npcs.get(&id.0).map(|n| &n.ch)
            }
        });
        motion.in_air = ch.is_some_and(character_in_air);
    }
    let Some(p) = phys else { return };
    if p.player.as_ref().is_some_and(character_in_air) && !game.motion(FormId::PLAYER_REF).in_air {
        let mut motion = game.motion(FormId::PLAYER_REF);
        motion.in_air = true;
        game.set_motion(FormId::PLAYER_REF, motion);
    }
    for (&id, npc) in &p.npcs {
        if character_in_air(&npc.ch) {
            let fid = FormId(id);
            if !game.motion(fid).in_air {
                let mut motion = game.motion(fid);
                motion.in_air = true;
                game.set_motion(fid, motion);
            }
        }
    }
}

/// Read one trigger's live analog value (`0.0..=1.0`) from an action-filtered pad,
/// falling back to `1.0` when a digital-only controller reports `pressed` with a zero/absent
/// analog reading [design: preserves `#2200` switching suppression because `ActionPad::get`
/// returns `Some(0.0)` and `ActionPad::pressed` returns `false` on consumed switching presses].
fn pad_trigger_value(pad: &crate::pad::device::ActionPad<'_>, button: GamepadButton) -> f32 {
    let analog = pad.get(button).filter(|v| v.is_finite()).map_or(0.0, |v| v.clamp(0.0, 1.0));
    if analog == 0.0 && pad.pressed(button) {
        1.0
    } else {
        analog
    }
}

/// Publish live gamepad state across all connected action-filtered pads so controller
/// queries, `OnButtonDown`/`OnButtonUp`, and `SetOnTriggerDownEventHandler`/
/// `SetOnTriggerUpEventHandler` (via `Game::jip_keys` in `Game::tick` / `Game::page_tick`)
/// see current-frame input regardless of controller enumeration order [design].
///
/// The buttons an open menu has for its own (`menu_own`) read as up [hypothesis, #9216].
fn sync_pad_state(game: &mut fnv_game::game::Game, pads: &crate::pad::ActionPads, menu_own: &[GamepadButton]) {
    let mut connected = false;
    let mut buttons = 0u32;
    let mut triggers = [0.0f32; 2];
    let mut left_stick = Vec2::ZERO;
    let mut right_stick = Vec2::ZERO;
    for g in pads.iter() {
        connected = true;
        for &(b, mask) in &PAD_BITS {
            if g.pressed(b) && !menu_own.contains(&b) {
                buttons |= mask;
            }
        }
        for (t, b) in [GamepadButton::LeftTrigger2, GamepadButton::RightTrigger2].into_iter().enumerate() {
            if !menu_own.contains(&b) {
                triggers[t] = triggers[t].max(pad_trigger_value(&g, b));
            }
        }
        let (l, r) = (g.left_stick(), g.right_stick());
        if l.length_squared() > left_stick.length_squared() {
            left_stick = l;
        }
        if r.length_squared() > right_stick.length_squared() {
            right_stick = r;
        }
    }
    let pad = &mut game.jip2.told.pad;
    pad.connected = connected;
    pad.buttons = buttons;
    pad.sticks = [left_stick.x, left_stick.y, right_stick.x, right_stick.y];
    game.publish_pad_triggers(triggers[0], triggers[1]);
}

/// Tell the scripts the player's auto-move, aiming, kill-camera, actors' airborne state
/// (player and physics NPCs), and connected pads (GetAutoMove,
/// GetPCUsingScope/IronSights, IsInKillCam, IsInAir, the controller functions), and
/// whether the sights are up (`Combat::player_sights_up`: not while blocking with a melee
/// weapon or while a reload holds them down), for SUP's HUD bars' aiming condition.
#[allow(clippy::too_many_arguments)]
fn tell_player_state(
    control: Option<Res<crate::control::PlayerControl>>,
    combat: Option<Res<crate::combat::Combat>>,
    anim: Option<Res<crate::combat::WeaponAnim>>,
    kill_cam: Option<Res<crate::kill_cam::KillCam>>,
    vats: Option<Res<crate::vats_mode::VatsMode>>,
    phys: Option<Res<crate::phys::PhysState>>,
    (pads, menu_pad): (crate::pad::ActionPads, Option<Res<MenuPadButtons>>),
    mut script: Option<ResMut<crate::script::ScriptState>>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    sync_motion_in_air(&mut rt.game, phys.as_deref());
    let classic_vats = vats.as_deref().is_some_and(crate::vats_mode::VatsMode::classic_holds_aim);
    let told = &mut rt.game.jip2.told;
    if let Some(c) = control {
        told.auto_move = c.auto_move;
        told.aiming = c.aiming && c.weapon_out && !c.cinematic && !classic_vats;
        told.sights_up = match (combat.as_deref(), anim.as_deref()) {
            (Some(cb), Some(a)) => cb.player_sights_up(a, told.aiming),
            _ => false,
        };
    }
    told.kill_cam = kill_cam.is_some_and(|k| k.kill_playing());
    sync_pad_state(&mut rt.game, &pads, menu_pad.as_deref().map_or(&[], |m| &m.0));
    // The rounds left after this frame's shots, as `tell_magazine` told them before combat.
    if let Some(c) = combat.as_deref() {
        rt.game.player_magazine = c.magazine_for_save().map(|m| m.1);
    }
}

/// Marker inserted once [`init_mod_file_roots`] has populated `fnv_game::mod_files` for
/// this `App` (either early during `PlayPlugin::build` or on the first `Update`).
#[derive(Resource)]
pub(crate) struct ModFileRootsReady;

/// Populate `fnv_game::mod_files` read roots, archive list, and VFS hooks from `data`:
/// NVForever's mods layer first, then any mounted loose layers highest-precedence first,
/// with the game's `Data` folder last (so `mod_files::data_dir` remains `Data`).
pub(crate) fn init_mod_file_roots(d: &nvf_assets::GameData) {
    let vfs = d.vfs.clone();
    let reader_vfs = d.vfs.clone();
    let mods = fnv_install::EngineHome::default_root().map(|r| fnv_install::EngineHome::new(r).mods());
    let data_dir = vfs.data_dir().to_path_buf();
    let mut read_roots: Vec<std::path::PathBuf> = Vec::new();
    // The VFS's loose roots (a Mod Organizer 2 merge's mod folders) come after NVForever's
    // layer; the file questions ask the VFS's index for them (`Roots::hosted_from`).
    let hosted_from = usize::from(mods.is_some());
    if let Some(m) = mods {
        read_roots.push(m);
    }
    for root in vfs.loose_roots().iter().rev() {
        if !read_roots.iter().any(|existing| existing == root) {
            read_roots.push(root.clone());
        }
    }
    if read_roots.last() != Some(&data_dir) {
        read_roots.retain(|existing| existing != &data_dir);
        read_roots.push(data_dir);
    }
    let archives: Vec<String> = vfs.archives().map(str::to_string).collect();
    // With a Mod Organizer 2 profile merged over Data (`--mo2`) the mods' loose files are in
    // the VFS's index, not under Data on disk: the file readers ask it (`reader`, `lookup`) and
    // the folder listings list it (`list`), so a mod's own `Config` files and folders are found
    // as the merge has them [observed: Nuclear Sunset's MAPMO reads its colours from
    // `Config\Main And Pause Menus Overhaul - Presets.ini` in its mod folder; read as missing,
    // the HUD and Pip-Boy were coloured 0 0 0, black]. (Walking the 1,665 mod folders on disk
    // instead was tried: every lookup then walked them, and the start never finished.)
    let list_vfs = d.vfs.clone();
    fnv_game::mod_files::update_roots(move |r| {
        r.list = Some(std::sync::Arc::new(move |prefix: &str| {
            let pre = prefix.to_ascii_lowercase();
            list_vfs.loose_paths_under(&pre)
        }));
        r.read = read_roots;
        r.hosted_from = Some(hosted_from);
        r.archives = archives;
        r.reader = Some(std::sync::Arc::new(move |p: &str| reader_vfs.read(p).and_then(Result::ok)));
        r.lookup = Some(std::sync::Arc::new(move |p: &str| {
            if vfs.loose_path(p).is_some() {
                1
            } else if vfs.exists(p) {
                2
            } else {
                0
            }
        }));
    });
}

/// Once the game's Data is open: mods' files are read from NVForever's mods layer, then
/// the game's Data, and the archives answer FileExists (fnv_game::mod_files). Also reloads
/// `kNVSE.ini` (`[Anim Fixes] sLegacyAnimTimePaths`) because `Game::new` can run before
/// VFS roots are populated here.
fn mod_file_roots(
    data: Option<Res<nvf_assets::GameData>>,
    ready: Option<Res<ModFileRootsReady>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut done: Local<bool>,
) {
    if ready.is_some() || *done {
        return;
    }
    let Some(d) = data else { return };
    *done = true;
    init_mod_file_roots(&d);
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        rt.game.reload_knvse_ini();
        // The AnimGroupOverride folders, read meanwhile on a thread of their own.
        rt.game.prefetch_anim_folders();
    }
}

#[cfg(test)]
#[path = "script_input_page_key_tests.rs"]
mod page_key_tests;

#[cfg(test)]
#[path = "script_input_wheel_tests.rs"]
mod wheel_tests;

#[cfg(test)]
#[path = "script_input_tap_hold_tests.rs"]
mod tap_hold_tests;
#[cfg(test)]
#[path = "script_input_pad_block_tests.rs"]
mod pad_block_tests;

#[cfg(test)]
#[path = "script_input_mcm_page_tests.rs"]
mod mcm_page_tests;

#[cfg(test)]
mod kill_cam_state_tests {
    use super::*;
    use crate::kill_cam::KillCam;
    use crate::script::ScriptState;
    use fnv_game::game::RunCtx;
    use fnv_script::vm::XVal;

    fn is_in_kill_cam(app: &mut App) -> XVal {
        let mut state = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut state.rt.as_mut().unwrap().game;
        fnv_extender::nvse::call(game, &RunCtx::default(), "isinkillcam", None, &[])
            .expect("IsInKillCam handler")
            .expect("IsInKillCam result")
    }

    #[test]
    fn tell_player_state_tracks_kill_cam_and_excludes_classic_attack_cam() {
        let mut app = App::new();
        app.insert_resource(ScriptState::over_no_plugins())
            .init_resource::<KillCam>()
            .add_systems(Update, tell_player_state);

        // Inactive by default.
        app.update();
        assert_eq!(is_in_kill_cam(&mut app), XVal::Num(0.0));

        // Active kill camera reports 1.
        app.insert_resource(KillCam::test_with_kill_show());
        app.update();
        assert_eq!(is_in_kill_cam(&mut app), XVal::Num(1.0));

        // Classic VATS attack camera (non-kill) reports 0.
        app.insert_resource(KillCam::test_with_attack_show());
        app.update();
        assert_eq!(is_in_kill_cam(&mut app), XVal::Num(0.0));

        // Back to active kill camera, then removed resource resets to 0 (no stale true).
        app.insert_resource(KillCam::test_with_kill_show());
        app.update();
        assert_eq!(is_in_kill_cam(&mut app), XVal::Num(1.0));

        app.world_mut().remove_resource::<KillCam>();
        app.update();
        assert_eq!(is_in_kill_cam(&mut app), XVal::Num(0.0));
    }

    fn is_in_air(app: &mut App, subject: Option<FormId>) -> XVal {
        let mut state = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut state.rt.as_mut().unwrap().game;
        fnv_extender::nvse::call(game, &RunCtx::default(), "isinair", subject, &[])
            .expect("IsInAir handler")
            .expect("IsInAir result")
    }

    #[test]
    fn tell_player_state_tracks_player_and_npc_in_air_from_physics() {
        let mut app = App::new();
        app.insert_resource(ScriptState::over_no_plugins())
            .add_systems(Update, tell_player_state);

        let npc_id = 0x1234u32;
        let npc_ref = FormId(npc_id);

        // Preserve existing Motion fields (e.g. sneaking) while updating in_air.
        {
            let mut state = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            game.set_motion(
                FormId::PLAYER_REF,
                fnv_game::functions::senses::Motion { sneaking: true, ..Default::default() },
            );
        }

        // Absent PhysState reports 0 for player and NPC.
        app.update();
        assert_eq!(is_in_air(&mut app, None), XVal::Num(0.0));
        assert_eq!(is_in_air(&mut app, Some(npc_ref)), XVal::Num(0.0));

        // Grounded player and grounded NPC report 0.
        let mut phys = crate::phys::PhysState::default();
        let mut ch = phys.world.add_character(FormId::PLAYER_REF.0, fnv_phys::CharacterParams::default(), [0.0, 0.0, 0.0]);
        ch.grounded = true;
        ch.swimming = false;
        phys.player = Some(ch);
        let mut npc_ch = phys.world.add_character(npc_id, fnv_phys::CharacterParams::default(), [64.0, 0.0, 0.0]);
        npc_ch.grounded = true;
        npc_ch.swimming = false;
        phys.npcs.insert(
            npc_id,
            crate::phys::NpcBody {
                standing_height: npc_ch.params.height,
                ch: npc_ch,
                prev_feet: [64.0, 0.0, 0.0],
                velocity: [0.0, 0.0],
                script_vel: crate::phys::ScriptVelocity::default(),
                jump: false,
                sink: 0.0,
                lift: crate::phys::step_lift::StepLift::default(),
                sneak_crouch: false,
                step_accum: 0.0,
                last_step_dt: 0.0,
            },
        );
        app.insert_resource(phys);
        app.update();
        assert_eq!(is_in_air(&mut app, None), XVal::Num(0.0));
        assert_eq!(is_in_air(&mut app, Some(npc_ref)), XVal::Num(0.0));

        // Player airborne (not grounded, not swimming) reports 1 and preserves sneaking; NPC stays 0.
        app.world_mut().resource_mut::<crate::phys::PhysState>().player.as_mut().unwrap().grounded = false;
        app.update();
        assert_eq!(is_in_air(&mut app, None), XVal::Num(1.0));
        assert_eq!(is_in_air(&mut app, Some(npc_ref)), XVal::Num(0.0));
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.motion(FormId::PLAYER_REF).sneaking);

        // Player swimming (not grounded, swimming) reports 0; NPC airborne reports 1.
        {
            let mut p = app.world_mut().resource_mut::<crate::phys::PhysState>();
            p.player.as_mut().unwrap().swimming = true;
            p.npcs.get_mut(&npc_id).unwrap().ch.grounded = false;
        }
        app.update();
        assert_eq!(is_in_air(&mut app, None), XVal::Num(0.0));
        assert_eq!(is_in_air(&mut app, Some(npc_ref)), XVal::Num(1.0));

        // Unloading the airborne NPC clears its in_air flag immediately (no stale true).
        app.world_mut().resource_mut::<crate::phys::PhysState>().npcs.remove(&npc_id);
        app.update();
        assert_eq!(is_in_air(&mut app, Some(npc_ref)), XVal::Num(0.0));

        // Player back airborne, then removing PhysState resets to 0 (no stale true).
        app.world_mut().resource_mut::<crate::phys::PhysState>().player.as_mut().unwrap().swimming = false;
        app.update();
        assert_eq!(is_in_air(&mut app, None), XVal::Num(1.0));

        app.world_mut().remove_resource::<crate::phys::PhysState>();
        app.update();
        assert_eq!(is_in_air(&mut app, None), XVal::Num(0.0));
    }

    #[test]
    fn mod_file_roots_reloads_knvse_ini_into_existing_script_runtime() {
        // Held past the Guard below, which puts the previous roots back (#5645).
        let _roots = crate::mod_roots_test_lock();
        let mut previous = None;
        fnv_game::mod_files::update_roots(|r| previous = Some(std::mem::take(r)));
        struct Guard {
            root: std::path::PathBuf,
            previous: Option<fnv_game::mod_files::Roots>,
        }
        impl Drop for Guard {
            fn drop(&mut self) {
                if let Some(prev) = self.previous.take() {
                    fnv_game::mod_files::set_roots(prev);
                }
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("nvf-mod-file-roots-knvse-ini-{}-{stamp}", std::process::id()));
        let plugins = root.join("NVSE").join("Plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        let _guard = Guard { root: root.clone(), previous };

        std::fs::write(
            plugins.join("kNVSE.ini"),
            b"[Anim Fixes]\nsLegacyAnimTimePaths = B42Inject,B42Interact,B42Loot\n",
        )
        .unwrap();

        // Game::new runs BEFORE mod_file_roots populates VFS roots: defaults hold initially.
        let mut app = App::new();
        app.insert_resource(ScriptState::over_no_plugins())
            .add_systems(Update, mod_file_roots);
        {
            let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
            assert!(game.knvse_ini.legacy_anim_time_paths.is_empty());
        }

        // Once GameData opens, mod_file_roots updates roots and reloads kNVSE.ini immediately.
        let data = nvf_assets::GameData::new(
            std::sync::Arc::new(fnv_vfs::Vfs::open(&root, &[]).unwrap()),
            std::sync::Arc::new(fnv_nif::Schema::default()),
        );
        app.insert_resource(data);
        app.update();

        let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        assert_eq!(game.knvse_ini.legacy_anim_time_paths, vec!["b42inject", "b42interact", "b42loot"]);
    }
}

#[cfg(test)]
mod pad_trigger_event_tests {
    use super::*;
    use crate::bindings::{Bindings, InputDevice};
    use crate::script::ScriptState;
    use crate::tiles::mods::{self, ModsPage};
    use fnv_game::game::{menus, RunCtx};
    use fnv_script::vm::XVal;

    fn tick_game(mut state: ResMut<ScriptState>) {
        state.rt.as_mut().unwrap().game.tick();
    }

    fn setup_app(with_switching: bool) -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Bindings>()
            .init_resource::<ScriptBlocked>()
            .init_resource::<crate::pad::StickButtons>()
            .add_message::<MouseWheel>()
            .insert_resource(ScriptState::over_no_plugins());
        if with_switching {
            app.init_resource::<crate::pad::SwitchingInput>()
                .add_systems(PreUpdate, (crate::pad::device::automatic, script_input).chain());
        } else {
            app.add_systems(PreUpdate, script_input);
        }
        app.add_systems(Update, (tell_player_state, tick_game).chain());
        {
            let mut state = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            let files = fnv_ui::MemSource::default().with(
                "triggers.xml",
                r#"<menu name="HUDMainMenu"><rect name="Trig"><_ltDown>0</_ltDown><_rtDown>0</_rtDown><_ltUp>0</_ltUp><_rtUp>0</_rtUp><_pageRt>0</_pageRt></rect></menu>"#,
            );
            game.ui_tree.load_menu(&files, "triggers.xml").unwrap();
            game.ui_tree.update();
            let setup = "Begin Function {}\n\
                SetOnTriggerDownEventHandler (Begin Function {int iTrig}\n\
                  SetUIFloat \"HUDMainMenu/Trig/_ltDown\" ((GetUIFloat \"HUDMainMenu/Trig/_ltDown\") + 1)\n\
                End) 1 0\n\
                SetOnTriggerDownEventHandler (Begin Function {int iTrig}\n\
                  SetUIFloat \"HUDMainMenu/Trig/_rtDown\" ((GetUIFloat \"HUDMainMenu/Trig/_rtDown\") + 1)\n\
                  if MenuMode 1013\n\
                    SetUIFloat \"HUDMainMenu/Trig/_pageRt\" ((GetUIFloat \"HUDMainMenu/Trig/_pageRt\") + 1)\n\
                  endif\n\
                End) 1 1\n\
                SetOnTriggerUpEventHandler (Begin Function {int iTrig}\n\
                  SetUIFloat \"HUDMainMenu/Trig/_ltUp\" ((GetUIFloat \"HUDMainMenu/Trig/_ltUp\") + 1)\n\
                End) 1 0\n\
                SetOnTriggerUpEventHandler (Begin Function {int iTrig}\n\
                  SetUIFloat \"HUDMainMenu/Trig/_rtUp\" ((GetUIFloat \"HUDMainMenu/Trig/_rtUp\") + 1)\n\
                End) 1 1\n\
                End\n";
            game.run_query(setup, RunCtx::default()).unwrap();
        }
        app
    }

    fn count(app: &App, name: &str) -> f64 {
        app.world()
            .resource::<ScriptState>()
            .rt
            .as_ref()
            .unwrap()
            .game
            .ui_tree
            .get_float(&format!("HUDMainMenu/Trig/{name}"))
            .unwrap()
    }

    fn trigger_getter(app: &mut App, name: &str) -> f64 {
        let mut state = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut state.rt.as_mut().unwrap().game;
        match fnv_extender::nvse::call(game, &RunCtx::default(), name, None, &[]).unwrap().unwrap() {
            XVal::Num(n) => n,
            v => panic!("{name}: {v:?}"),
        }
    }

    #[test]
    fn gamepad_triggers_fire_jip_handlers_across_analog_digital_multipad_and_disconnect() {
        let mut app = setup_app(false);
        let pad_idle = app.world_mut().spawn(Gamepad::default()).id();
        let pad_active = app.world_mut().spawn(Gamepad::default()).id();

        // Analog noise below 30/255 does not fire.
        app.world_mut().get_mut::<Gamepad>(pad_active).unwrap().analog_mut().set(GamepadButton::LeftTrigger2, 0.05);
        app.update();
        assert_eq!((count(&app, "_ltDown"), count(&app, "_rtDown")), (0.0, 0.0));

        // Analog LT above 30/255 (even below Bevy's 0.75 digital threshold) on second pad fires LT down once.
        app.world_mut().get_mut::<Gamepad>(pad_active).unwrap().analog_mut().set(GamepadButton::LeftTrigger2, 0.25);
        app.update();
        app.update();
        assert_eq!((count(&app, "_ltDown"), count(&app, "_rtDown")), (1.0, 0.0));
        assert!((trigger_getter(&mut app, "getlefttrigger") - 0.25).abs() < 1e-4);

        // Non-finite analog value on first pad is sanitized and does not poison active pad or fire RT.
        app.world_mut().get_mut::<Gamepad>(pad_idle).unwrap().analog_mut().set(GamepadButton::RightTrigger2, f32::NAN);
        app.update();
        assert_eq!((count(&app, "_ltDown"), count(&app, "_rtDown"), count(&app, "_ltUp")), (1.0, 0.0, 0.0));
        assert_eq!(trigger_getter(&mut app, "getrighttrigger"), 0.0);

        // Release LT -> fires LT up once.
        app.world_mut().get_mut::<Gamepad>(pad_active).unwrap().analog_mut().set(GamepadButton::LeftTrigger2, 0.0);
        app.update();
        assert_eq!((count(&app, "_ltUp"), count(&app, "_rtUp")), (1.0, 0.0));

        // Digital-only press on a pad with no analog reading fires LT down, then release fires LT up.
        let pad_digital = app.world_mut().spawn(Gamepad::default()).id();
        app.world_mut().get_mut::<Gamepad>(pad_digital).unwrap().digital_mut().press(GamepadButton::LeftTrigger2);
        app.update();
        assert_eq!(count(&app, "_ltDown"), 2.0);
        assert_eq!(trigger_getter(&mut app, "getlefttrigger"), 1.0);
        app.world_mut().get_mut::<Gamepad>(pad_digital).unwrap().digital_mut().release(GamepadButton::LeftTrigger2);
        app.update();
        assert_eq!(count(&app, "_ltUp"), 2.0);

        // Press RT on active pad, then despawn (disconnect) all pads -> fires RT down then RT up cleanly.
        app.world_mut().get_mut::<Gamepad>(pad_active).unwrap().analog_mut().set(GamepadButton::RightTrigger2, 0.9);
        app.update();
        assert_eq!((count(&app, "_rtDown"), count(&app, "_rtUp")), (1.0, 0.0));
        app.world_mut().despawn(pad_idle);
        app.world_mut().despawn(pad_active);
        app.world_mut().despawn(pad_digital);
        app.update();
        assert_eq!((count(&app, "_rtDown"), count(&app, "_rtUp")), (1.0, 1.0));
    }

    #[test]
    fn switching_frame_suppresses_trigger_edge_until_next_frame_and_mods_page_receives_triggers() {
        let mut app = setup_app(true);
        app.world_mut().resource_mut::<Bindings>().device = InputDevice::KeyboardMouse;
        app.world_mut().resource_mut::<Bindings>().automatic_input_switching = true;
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        app.update();

        // Pull LT past switching threshold: device switches to Controller, switching frame is suppressed, next frame fires LT down.
        app.world_mut().get_mut::<Gamepad>(pad).unwrap().analog_mut().set(GamepadButton::LeftTrigger2, 0.8);
        app.update();
        assert_eq!(app.world().resource::<Bindings>().device, InputDevice::Controller);
        assert_eq!(count(&app, "_ltDown"), 0.0, "consumed switching press must not fire on switching frame");
        app.update();
        assert_eq!(count(&app, "_ltDown"), 1.0, "held trigger fires once controller is active");

        // Under ModsPage (`page_tick(menus::START)`), pulling RT fires inside MenuMode 1013 and does not replay on tick().
        let mut page_app = App::new();
        page_app
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ScriptBlocked>()
            .init_resource::<ModsPage>()
            .add_message::<MouseWheel>()
            .insert_resource(ScriptState::over_no_plugins())
            .add_systems(PreUpdate, script_input)
            .add_systems(Update, (tell_player_state, |mut s: ResMut<ScriptState>, mut p: ResMut<ModsPage>| mods::tick(&mut s.rt.as_mut().unwrap().game, &mut p)).chain());
        {
            let mut state = page_app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            let files = fnv_ui::MemSource::default().with(
                "triggers.xml",
                r#"<menu name="HUDMainMenu"><rect name="Trig"><_ltDown>0</_ltDown><_rtDown>0</_rtDown><_ltUp>0</_ltUp><_rtUp>0</_rtUp><_pageRt>0</_pageRt></rect></menu>"#,
            );
            game.ui_tree.load_menu(&files, "triggers.xml").unwrap();
            game.run_query(
                "Begin Function {}\n\
                 SetOnTriggerDownEventHandler (Begin Function {int iTrig}\n\
                   SetUIFloat \"HUDMainMenu/Trig/_rtDown\" ((GetUIFloat \"HUDMainMenu/Trig/_rtDown\") + 1)\n\
                   if MenuMode 1013\n\
                     SetUIFloat \"HUDMainMenu/Trig/_pageRt\" ((GetUIFloat \"HUDMainMenu/Trig/_pageRt\") + 1)\n\
                   endif\n\
                 End) 1 1\n\
                 End\n",
                RunCtx::default(),
            )
            .unwrap();
        }
        let page_pad = page_app.world_mut().spawn(Gamepad::default()).id();
        page_app.world_mut().get_mut::<Gamepad>(page_pad).unwrap().analog_mut().set(GamepadButton::RightTrigger2, 0.85);
        page_app.update();
        assert_eq!((count(&page_app, "_rtDown"), count(&page_app, "_pageRt")), (1.0, 1.0));
        // Subsequent regular tick must not replay the already-consumed RT press.
        page_app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.tick();
        assert_eq!((count(&page_app, "_rtDown"), count(&page_app, "_pageRt")), (1.0, 1.0));
        assert!(!page_app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.menu_open(menus::START));
    }

    /// #9216: the Pip-Boy's LT pages it; scripts see no Aim (Block, control 6) and no LT
    /// while it is open, and both again once it is closed. The pause menu takes LT too
    /// (no Aim), but its Mods page leaves the trigger itself to the mods' menus.
    #[test]
    fn pipboy_lt_paging_is_no_aim_to_scripts_and_aim_without_a_menu_is_as_before() {
        use crate::pad::{binding::PadBinding, PadInput};
        let mut app = setup_app(false);
        app.insert_resource(State::new(crate::PlayState::Playing)).init_resource::<MenuPadButtons>();
        {
            let mut b = app.world_mut().resource_mut::<Bindings>();
            b.device = InputDevice::Controller;
            b.automatic_input_switching = false;
            b.set_pad_binding(Control::Block, Some(PadBinding::Press(PadInput::Button(GamepadButton::LeftTrigger2))));
        }
        let aim = GAME_CONTROLS.iter().position(|(c, _, _)| *c == Control::Block).unwrap();
        assert_eq!(aim, 6);
        let aim_held = |app: &App| app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.input.event_controls.unwrap() & (1 << aim) != 0;
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        let set_lt = |app: &mut App, v: f32| {
            let mut g = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            g.analog_mut().set(GamepadButton::LeftTrigger2, v);
            if v > 0.5 { g.digital_mut().press(GamepadButton::LeftTrigger2) } else { g.digital_mut().release(GamepadButton::LeftTrigger2) }
        };
        let pipboy = |app: &mut App, open: bool| {
            app.insert_resource(State::new(if open { crate::PlayState::Menu } else { crate::PlayState::Playing }));
            let mut state = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            if open { game.open_menu(menus::INVENTORY) } else { game.menu = None }
        };
        app.update();

        // No menu: LT is Aim to the scripts and fires the trigger handler, as before.
        set_lt(&mut app, 1.0);
        app.update();
        assert!(aim_held(&app));
        assert_eq!(count(&app, "_ltDown"), 1.0);
        assert_eq!(trigger_getter(&mut app, "getlefttrigger"), 1.0);
        set_lt(&mut app, 0.0);
        app.update();
        assert!(!aim_held(&app));

        // The Pip-Boy open (ITEMS): LT held pages it, and is neither Aim nor a trigger.
        pipboy(&mut app, true);
        app.update();
        set_lt(&mut app, 1.0);
        for _ in 0..3 {
            app.update();
            assert!(!aim_held(&app), "LT paging the Pip-Boy is no Aim");
        }
        assert_eq!(count(&app, "_ltDown"), 1.0, "no trigger press while the Pip-Boy has LT");
        assert_eq!(trigger_getter(&mut app, "getlefttrigger"), 0.0);
        assert!(app.world().resource::<MenuPadButtons>().0.contains(&GamepadButton::LeftTrigger2));

        // Closed with LT still down: Aim and the trigger are the player's again.
        pipboy(&mut app, false);
        app.update();
        assert!(aim_held(&app));
        assert_eq!(count(&app, "_ltDown"), 2.0);
        assert!(app.world().resource::<MenuPadButtons>().0.is_empty());

        // The pause menu takes LT for its tabs: no Aim, but the trigger still reads (Mods page).
        set_lt(&mut app, 0.0);
        app.update();
        app.insert_resource(crate::pause::Paused(true));
        set_lt(&mut app, 1.0);
        app.update();
        assert!(!aim_held(&app));
        assert_eq!(count(&app, "_ltDown"), 3.0);

        // On the keyboard and mouse nothing of the menu touches the pad's reads.
        app.insert_resource(crate::pause::Paused(false));
        pipboy(&mut app, true);
        app.world_mut().resource_mut::<Bindings>().device = InputDevice::KeyboardMouse;
        app.update();
        assert!(app.world().resource::<MenuPadButtons>().0.is_empty());
        assert_eq!(trigger_getter(&mut app, "getlefttrigger"), 1.0);
    }

    #[test]
    fn script_input_installs_os_key_layout_query() {
        let mut app = setup_app(false);
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.input.key_layout.is_none());
        app.update();
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.input.key_layout.is_some());
    }

    #[test]
    fn tell_player_state_suppresses_aiming_during_classic_playback_and_exit_frame() {
        use crate::vats_mode::{Phase, VatsMode};
        let mut app = App::new();
        app.insert_resource(ScriptState::over_no_plugins())
            .insert_resource(crate::control::PlayerControl { aiming: true, weapon_out: true, cinematic: false, ..Default::default() })
            .insert_resource(VatsMode::for_test_classic(Phase::Firing, None))
            .add_systems(Update, tell_player_state);

        // During Classic VATS playback (even before cinematic turns on): scripts see aiming = false.
        app.update();
        assert!(!app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.jip2.told.aiming);

        // On the Firing -> Off exit frame (`classic_exit = true`): scripts still see aiming = false.
        *app.world_mut().resource_mut::<VatsMode>() = VatsMode::for_test_classic_exit();
        app.update();
        assert!(!app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.jip2.told.aiming);

        // Once Classic has fully exited (`classic_exit = false`), normal player aiming reports true.
        *app.world_mut().resource_mut::<VatsMode>() = VatsMode::for_test_classic(Phase::Off, None);
        app.update();
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.jip2.told.aiming);

        // Dead Eye first-person aiming still reports true when not cinematic.
        *app.world_mut().resource_mut::<VatsMode>() = VatsMode::for_test_dead_eye(Phase::Firing);
        app.update();
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.jip2.told.aiming);
    }
}
