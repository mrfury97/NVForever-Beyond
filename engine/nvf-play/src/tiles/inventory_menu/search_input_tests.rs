use super::*;
use crate::menu::model::{Category, Command, Quantity, Side};
use crate::pipboy::{self, Frame, Phase};
use bevy::input::ButtonState;
use fnv_game::yui_ini::{YsiCategoryDef, YsiCategoryIndex};
use fnv_sim::FormId;
use fnv_ui::{MemSource, Ui};

const STIM: FormId = FormId(0xF221);
const PSYCHO: FormId = FormId(0xF222);

fn fixture(enabled: bool, frame: Frame) -> App {
    let mut app = super::super::tests::native_inventory_app();
    install(&mut app);
    app.init_resource::<crate::menu::PromptKeys>()
        .init_resource::<crate::bindings::Bindings>()
        .insert_resource(crate::tweaks::TweakSettings {
            drop_key: true,
            ..default()
        })
        .add_systems(
            Update,
            (
                pipboy::close_keys,
                pipboy::keys,
                pipboy::hotkey_panel::track,
            )
                .before(pipboy::apply_input),
        );
    let world = app.world_mut();
    world.resource_mut::<PipBoy>().frame = frame;
    let mut script = world.resource_mut::<ScriptState>();
    let game = &mut script.rt.as_mut().unwrap().game;
    game.tweaks.menu_search = enabled;
    game.set_yui_config(None);
    let files = MemSource::default().with(
        "menus/prefabs/lStewieAl/MenuSearch/Inventory.xml",
        r#"<text name="IM_SearchBar"><visible>0</visible><string>untouched</string></text>"#,
    );
    let root = game.ui_tree.menu("InventoryMenu").unwrap();
    // Publish a canary even in the disabled control to detect any stray tile writes.
    ui_search_bar::publish_for_menu(&mut game.ui_tree, &files, root, Some(INVENTORY)).unwrap();
    for id in [STIM, PSYCHO] {
        game.small.ysi_tag.insert(id, "(fixture-med)".into());
    }

    let bases = [(STIM, "Stimpak"), (PSYCHO, "Psycho")]
        .into_iter()
        .map(|(id, name)| {
            let mut base = crate::sim::test_world::item_base(id.0);
            base.name = Some(name.into());
            base
        })
        .collect();
    let mut sim = crate::sim::test_world::sim(bases, vec![]);
    for id in [STIM, PSYCHO] {
        sim.world.add_item(FormId::PLAYER_REF, id, 3).unwrap();
    }
    let mut model = MenuModel::open_inventory(&mut sim.world).unwrap();
    model.apply(
        &mut sim.world,
        Command::SetCategory(Side::Player, Category::Aid),
    );
    model.set_ysi_categories(Some(YsiCategoryIndex {
        categories: vec![YsiCategoryDef {
            name: "Medicines".into(),
            tag: "(fixture-meds)".into(),
            tab: 2,
            parent: None,
            min_count: 1,
            row_icon: None,
            preview_icon: None,
            template: "ySIDefault".into(),
        }],
        tag_to_category: [("(fixture-med)".into(), 0)].into(),
    }));
    model.apply_ysi_options(true, false, |id| game.ysi_item_display(id));
    assert_eq!(model.selected_row(Side::Player).unwrap().name, "Medicines");
    model.apply(&mut sim.world, Command::One);
    model.apply_ysi_options(true, false, |id| game.ysi_item_display(id));
    world.insert_resource(sim);
    world.insert_resource(ActiveMenu(Some(model)));
    app
}

fn event(app: &mut App, key_code: KeyCode, state: ButtonState, text: Option<&str>) {
    send_key(app, key_code, state, text, false);
}

fn send_key(
    app: &mut App,
    key_code: KeyCode,
    state: ButtonState,
    text: Option<&str>,
    repeat: bool,
) {
    app.world_mut().write_message(KeyboardInput {
        key_code,
        state,
        logical_key: text.map_or(
            Key::Unidentified(bevy::input::keyboard::NativeKey::Unidentified),
            |s| Key::Character(s.into()),
        ),
        text: text.map(Into::into),
        repeat,
        window: Entity::PLACEHOLDER,
    });
}

fn complete_shortcut(app: &mut App, ctrl: KeyCode) {
    event(app, ctrl, ButtonState::Pressed, None);
    event(app, KeyCode::KeyF, ButtonState::Pressed, Some("f"));
    event(app, KeyCode::KeyF, ButtonState::Released, None);
    event(app, ctrl, ButtonState::Released, None);
}

#[test]
fn complete_same_frame_shortcut_uses_event_order_for_either_control() {
    for ctrl in [KeyCode::ControlLeft, KeyCode::ControlRight] {
        let mut app = fixture(true, Frame::Device);
        event(&mut app, KeyCode::KeyF, ButtonState::Pressed, Some("f"));
        event(&mut app, ctrl, ButtonState::Pressed, None);
        app.update();
        assert!(!app.world().resource::<Search>().focused);
        event(&mut app, KeyCode::KeyF, ButtonState::Released, None);
        event(&mut app, ctrl, ButtonState::Released, None);
        app.update();

        complete_shortcut(&mut app, ctrl);
        app.update();
        assert_query(&app, true, true, "");
    }
}

#[test]
fn control_press_and_release_before_f_does_not_open_search() {
    let mut app = fixture(true, Frame::Device);
    event(&mut app, KeyCode::ControlLeft, ButtonState::Pressed, None);
    event(&mut app, KeyCode::ControlLeft, ButtonState::Released, None);
    event(&mut app, KeyCode::KeyF, ButtonState::Pressed, Some("f"));
    app.update();
    assert!(!app.world().resource::<Search>().focused);
    assert_eq!(model(&app).search_text(), "");
}

#[test]
fn modifier_shortcuts_skip_printable_text_until_the_modifier_is_released() {
    for modifier in [KeyCode::ControlLeft, KeyCode::SuperRight, KeyCode::AltLeft] {
        let mut app = fixture(true, Frame::Device);
        focus(&mut app, KeyCode::ControlLeft);
        event(&mut app, modifier, ButtonState::Pressed, None);
        tap(&mut app, KeyCode::KeyV, Some("v"));
        assert_query(&app, true, true, "");

        event(&mut app, modifier, ButtonState::Released, None);
        tap(&mut app, KeyCode::KeyV, Some("v"));
        assert_query(&app, true, true, "v");
    }
}

#[test]
fn shift_and_both_altgr_event_forms_preserve_layout_text() {
    let mut app = fixture(true, Frame::Device);
    focus(&mut app, KeyCode::ControlLeft);
    event(&mut app, KeyCode::ShiftLeft, ButtonState::Pressed, None);
    tap(&mut app, KeyCode::KeyS, Some("S"));
    event(&mut app, KeyCode::ShiftLeft, ButtonState::Released, None);
    event(&mut app, KeyCode::ControlLeft, ButtonState::Pressed, None);
    event(&mut app, KeyCode::AltRight, ButtonState::Pressed, None);
    tap(&mut app, KeyCode::KeyE, Some("\u{20AC}"));
    event(&mut app, KeyCode::AltRight, ButtonState::Released, None);
    event(&mut app, KeyCode::ControlLeft, ButtonState::Released, None);
    app.update();
    app.world_mut().write_message(KeyboardInput {
        key_code: KeyCode::AltRight,
        state: ButtonState::Pressed,
        logical_key: Key::AltGraph,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
    app.update();
    tap(&mut app, KeyCode::KeyQ, Some("@"));
    assert_query(&app, true, true, "S\u{20AC}@");
}

#[test]
fn fullscreen_handler_consumes_alt_enter_without_releasing_search() {
    #[derive(Resource, Default)]
    struct Fullscreen {
        enabled: bool,
        flips: usize,
    }

    for enter in [KeyCode::Enter, KeyCode::NumpadEnter] {
        let mut app = fixture(true, Frame::Screen);
        crate::full_screen_key::setup(&mut app);
        app.init_resource::<Fullscreen>();
        crate::settings::add_setting(&mut app, crate::settings::Setting {
            key: crate::full_screen_key::KEY,
            group: "Display",
            label: "Full screen",
            note: "",
            switches: "",
            get: |world| world.resource::<Fullscreen>().enabled,
            set: |world, enabled| {
                let mut fullscreen = world.resource_mut::<Fullscreen>();
                fullscreen.enabled = enabled;
                fullscreen.flips += 1;
            },
            slider: None,
        });
        let assert_fullscreen = |app: &App, enabled, flips| {
            let fullscreen = app.world().resource::<Fullscreen>();
            assert_eq!((fullscreen.enabled, fullscreen.flips), (enabled, flips));
            assert_query(app, true, true, "");
        };
        focus(&mut app, KeyCode::ControlLeft);
        assert_fullscreen(&app, false, 0);

        // Only fullscreen consumption can keep search focused when Enter arrives
        // before Alt in the same frame.
        event(&mut app, enter, ButtonState::Pressed, None);
        event(&mut app, KeyCode::AltLeft, ButtonState::Pressed, None);
        app.update();
        assert_fullscreen(&app, true, 1);

        for _ in 0..2 {
            // Give the synthetic Alt a raw edge so the Windows hardware check
            // does not reject the chord before it can exercise Enter's repeat.
            send_key(&mut app, KeyCode::AltLeft, ButtonState::Pressed, None, true);
            send_key(&mut app, enter, ButtonState::Pressed, None, true);
            app.update();
            assert_fullscreen(&app, true, 1);
        }

        event(&mut app, enter, ButtonState::Released, None);
        event(&mut app, KeyCode::AltLeft, ButtonState::Released, None);
        app.update();
        assert_fullscreen(&app, true, 1);

        event(&mut app, KeyCode::AltLeft, ButtonState::Pressed, None);
        event(&mut app, enter, ButtonState::Pressed, None);
        app.update();
        assert_fullscreen(&app, false, 2);
    }
}

#[test]
fn fullscreen_repress_in_the_release_frame_keeps_enter_captured() {
    let mut app = fixture(true, Frame::Screen);
    crate::full_screen_key::setup(&mut app);
    focus(&mut app, KeyCode::ControlLeft);
    let enter = KeyCode::Enter;
    let alt = KeyCode::AltLeft;
    event(&mut app, alt, ButtonState::Pressed, None);
    event(&mut app, enter, ButtonState::Pressed, None);
    app.update();

    send_key(&mut app, alt, ButtonState::Pressed, None, true);
    send_key(&mut app, enter, ButtonState::Pressed, None, true);
    event(&mut app, enter, ButtonState::Released, None);
    event(&mut app, enter, ButtonState::Pressed, None);
    app.update();
    assert!(app.world().resource::<Search>().holds_key(enter));
    assert_query(&app, true, true, "");
}

#[test]
fn fullscreen_edges_keep_fresh_and_raw_input_when_search_holds_enter() {
    use ButtonState::{Pressed, Released};

    for (enter, other_enter) in [
        (KeyCode::Enter, KeyCode::NumpadEnter),
        (KeyCode::NumpadEnter, KeyCode::Enter),
    ] {
        let repeat = (enter, Pressed, true);
        let cases = [
            (vec![], Some(enter), true),
            (vec![repeat], None, false),
            (vec![repeat, (enter, Released, false), (enter, Pressed, false)], None, true),
            (vec![repeat, (other_enter, Pressed, false)], None, true),
            (vec![repeat], Some(other_enter), true),
        ];
        for (events, raw, expected) in cases {
            let mut app = App::new();
            app.add_plugins(bevy::input::InputPlugin)
                .insert_resource(Search { held: [enter].into(), ..Search::default() });
            crate::full_screen_key::setup(&mut app);
            for &(key, state, repeat) in &events {
                send_key(&mut app, key, state, None, repeat);
            }
            app.add_systems(
                PreUpdate,
                (move |mut keys: ResMut<ButtonInput<KeyCode>>| {
                    keys.press(KeyCode::AltLeft);
                    if let Some(key) = raw {
                        keys.press(key);
                    }
                })
                    .after(bevy::input::InputSystems)
                    .before(crate::full_screen_key::read),
            );
            app.world_mut().run_schedule(PreUpdate);
            assert_eq!(
                app.world().resource::<crate::full_screen_key::Asked>().consumed_enter(),
                expected,
                "{events:?}"
            );
        }
    }
}

#[test]
fn live_hud_cursor_keeps_search_from_capturing_its_keys() {
    let mut app = fixture(true, Frame::Device);
    focus(&mut app, KeyCode::ControlLeft);
    let world = app.world_mut();
    world.resource_mut::<TileMenus>().hud = true;
    let mut script = world.resource_mut::<ScriptState>();
    let game = &mut script.rt.as_mut().unwrap().game;
    let source = MemSource::default().with("hud.xml", r#"<menu name="HUDMainMenu"/>"#);
    game.ui_tree.load_menu(&source, "hud.xml").unwrap();
    game.other.jip9.hud_cursor = true;

    event(&mut app, KeyCode::ControlLeft, ButtonState::Pressed, None);
    event(&mut app, KeyCode::KeyF, ButtonState::Pressed, Some("f"));
    app.update();
    assert_query(&app, false, false, "");
    assert!(app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::KeyF));
    event(&mut app, KeyCode::ControlLeft, ButtonState::Released, None);
    event(&mut app, KeyCode::KeyV, ButtonState::Pressed, Some("v"));
    app.update();
    assert_query(&app, false, false, "");
    assert!(app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::KeyV));
}

#[test]
fn focus_loss_and_modal_takeover_publish_retained_query_visibility() {
    for window_lost in [true, false] {
        for query in ["", "Stim"] {
            let mut app = fixture(true, Frame::Device);
            focus(&mut app, KeyCode::ControlLeft);
            if !query.is_empty() {
                stim(&mut app);
            }
            assert_query(&app, true, true, query);
            if window_lost {
                app.world_mut().write_message(KeyboardFocusLost);
            } else {
                app.init_resource::<crate::message_menu::MessagePanel>();
                app.world_mut().resource_mut::<crate::message_menu::MessagePanel>().view = Some(default());
            }
            app.update();
            assert_query(&app, false, !query.is_empty(), query);
        }
    }
}

#[test]
fn escape_refocus_and_type_in_one_frame_at_the_character_limit() {
    let mut app = fixture(true, Frame::Device);
    focus(&mut app, KeyCode::ControlLeft);
    let full = "x".repeat(MAX_SEARCH_CHARS);
    tap(&mut app, KeyCode::KeyX, Some(&full));
    assert_query(&app, true, true, &full);

    event(&mut app, KeyCode::Escape, ButtonState::Pressed, None);
    complete_shortcut(&mut app, KeyCode::ControlLeft);
    tap(&mut app, KeyCode::KeyV, Some("v"));
    assert_query(&app, true, true, "v");
}

#[test]
fn simultaneous_rebound_console_press_keeps_its_input() {
    let mut app = fixture(true, Frame::Screen);
    app.init_resource::<crate::console::Console>();
    let key = KeyCode::F9;
    app.world_mut().resource_mut::<Bindings>().set(
        Control::Console,
        crate::bindings::Binding {
            key: Some(key),
            mouse: None,
        },
    );
    complete_shortcut(&mut app, KeyCode::ControlRight);
    event(&mut app, key, ButtonState::Pressed, None);
    app.update();
    assert!(!app.world().resource::<Search>().focused);
    assert!(app
        .world()
        .resource::<ButtonInput<KeyCode>>()
        .just_pressed(key));
    assert_eq!(
        ui(&app).get_string(&format!("{BAR}/string")).as_deref(),
        Some("untouched")
    );
}

#[test]
fn held_tab_cannot_close_pipboy_on_repeat_and_release() {
    for leave_items in [false, true] {
        let mut app = fixture(true, Frame::Device);
        focus(&mut app, KeyCode::ControlLeft);
        event(&mut app, KeyCode::Tab, ButtonState::Pressed, Some("\t"));
        app.update();
        if leave_items {
            app.world_mut().resource_mut::<PipBoy>().page = Page::Stats;
            app.update();
        } else {
            tap(&mut app, KeyCode::Enter, None);
        }
        assert!(!app.world().resource::<Search>().focused);
        assert!(app
            .world()
            .resource::<Search>()
            .held
            .contains(&KeyCode::Tab));

        send_key(
            &mut app,
            KeyCode::Tab,
            ButtonState::Pressed,
            Some("\t"),
            true,
        );
        event(&mut app, KeyCode::Tab, ButtonState::Released, None);
        app.update();
        assert!(app
            .world_mut()
            .resource_mut::<Messages<crate::menu::MenuInput>>()
            .drain()
            .all(|input| !matches!(input.0, Command::Close)));
        assert!(!app
            .world()
            .resource::<Search>()
            .held
            .contains(&KeyCode::Tab));

        tap(&mut app, KeyCode::Tab, Some("\t"));
        assert!(app
            .world_mut()
            .resource_mut::<Messages<crate::menu::MenuInput>>()
            .drain()
            .any(|input| matches!(input.0, Command::Close)));
    }
}

fn tap(app: &mut App, key: KeyCode, text: Option<&str>) {
    event(app, key, ButtonState::Pressed, text);
    event(app, key, ButtonState::Released, None);
    app.update();
}

fn focus(app: &mut App, ctrl: KeyCode) {
    event(app, ctrl, ButtonState::Pressed, None);
    event(app, KeyCode::KeyF, ButtonState::Pressed, Some("f"));
    app.update();
    event(app, KeyCode::KeyF, ButtonState::Released, None);
    event(app, ctrl, ButtonState::Released, None);
    app.update();
}

fn stim(app: &mut App) {
    for (key, text) in [
        (KeyCode::KeyS, "S"),
        (KeyCode::KeyT, "t"),
        (KeyCode::KeyI, "i"),
        (KeyCode::KeyM, "m"),
    ] {
        tap(app, key, Some(text));
    }
}

fn model(app: &App) -> &MenuModel {
    app.world().resource::<ActiveMenu>().0.as_ref().unwrap()
}

fn ui(app: &App) -> &Ui {
    &app.world()
        .resource::<ScriptState>()
        .rt
        .as_ref()
        .unwrap()
        .game
        .ui_tree
}

fn rows(app: &App) -> Vec<&str> {
    model(app)
        .list(Side::Player)
        .rows
        .iter()
        .map(|r| r.name.as_str())
        .collect()
}

fn assert_query(app: &App, focused: bool, visible: bool, query: &str) {
    assert_eq!(app.world().resource::<Search>().focused, focused);
    assert_eq!(model(app).search_text(), query);
    assert_eq!(
        ui(app).get_string(&format!("{BAR}/string")).as_deref(),
        Some(query)
    );
    assert_eq!(
        ui(app).get_float(&format!("{BAR}/visible")),
        Some(f64::from(u8::from(visible)))
    );
}

#[test]
fn disabled_search_leaves_published_traits_and_rows_alone() {
    let mut app = fixture(false, Frame::Device);
    focus(&mut app, KeyCode::ControlLeft);
    stim(&mut app);
    assert!(!app.world().resource::<Search>().focused);
    assert_eq!(model(&app).search_text(), "");
    assert_eq!(
        ui(&app).get_string(&format!("{BAR}/string")).as_deref(),
        Some("untouched")
    );
    assert_eq!(ui(&app).get_float(&format!("{BAR}/visible")), Some(0.0));
    assert_eq!(rows(&app), ["Back", "Psycho", "Stimpak"]);
}

#[test]
fn both_control_keys_filter_medicines_in_both_views() {
    for (frame, ctrl) in [
        (Frame::Screen, KeyCode::ControlRight),
        (Frame::Device, KeyCode::ControlLeft),
    ] {
        let mut app = fixture(true, frame);
        focus(&mut app, ctrl);
        assert_query(&app, true, true, "");
        stim(&mut app);
        assert_query(&app, true, true, "Stim");
        assert_eq!(rows(&app), ["Back", "Stimpak"]);
        for _ in 0..4 {
            tap(&mut app, KeyCode::Backspace, None);
        }
        assert_query(&app, true, true, "");
        assert_eq!(rows(&app), ["Back", "Psycho", "Stimpak"]);
    }
}

#[test]
fn editing_and_release_keys_do_not_reach_inventory_actions() {
    let mut app = fixture(true, Frame::Device);
    focus(&mut app, KeyCode::ControlLeft);
    for (key, text) in [
        (KeyCode::KeyR, Some("R")),
        (KeyCode::KeyE, Some("E")),
        (KeyCode::KeyX, Some("X")),
        (KeyCode::KeyS, Some("S")),
        (KeyCode::KeyW, Some("W")),
        (KeyCode::Tab, Some("\t")),
        (KeyCode::Digit1, Some("1")),
        (KeyCode::Space, Some(" ")),
        (KeyCode::KeyA, Some("a")),
        (KeyCode::KeyQ, Some("q")),
        (KeyCode::F1, None),
    ] {
        tap(&mut app, key, text);
        assert!(app.world().resource::<Search>().focused);
        assert!(
            app.world_mut()
                .resource_mut::<Messages<crate::menu::MenuInput>>()
                .drain()
                .next()
                .is_none(),
            "{key:?}"
        );
    }
    assert_query(&app, true, true, "REXSW1 aq");
    assert_eq!(app.world().resource::<PipBoy>().tab(), 2);
    assert_eq!(app.world().resource::<PipBoy>().page, Page::Items);
    assert!(app.world().resource::<HotkeyHold>().slot.is_none());
    for id in [STIM, PSYCHO] {
        let mut sim = app.world_mut().resource_mut::<SimState>();
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, id).unwrap(), 3);
    }

    tap(&mut app, KeyCode::Escape, None);
    assert_query(&app, false, false, "");
    assert!(app
        .world_mut()
        .resource_mut::<Messages<crate::menu::MenuInput>>()
        .drain()
        .next()
        .is_none());
    focus(&mut app, KeyCode::ControlLeft);
    stim(&mut app);
    tap(&mut app, KeyCode::Enter, None);
    assert_query(&app, false, true, "Stim");
    tap(&mut app, KeyCode::ArrowUp, None);
    assert_eq!(model(&app).selected_row(Side::Player).unwrap().name, "Back");
    tap(&mut app, KeyCode::ArrowDown, None);
    assert_eq!(
        model(&app).selected_row(Side::Player).unwrap().name,
        "Stimpak"
    );
}

#[test]
fn leaving_items_or_putting_away_clears_the_query() {
    for close in [false, true] {
        let mut app = fixture(true, Frame::Screen);
        focus(&mut app, KeyCode::ControlRight);
        stim(&mut app);
        let mut pip = app.world_mut().resource_mut::<PipBoy>();
        if close {
            pip.phase = Phase::Down;
        } else {
            pip.page = Page::Stats;
        }
        app.update();
        assert_query(&app, false, false, "");
        assert_eq!(rows(&app), ["Back", "Psycho", "Stimpak"]);
    }
}

#[test]
fn other_keyboard_owners_keep_their_keys() {
    for blocker in ["console", "pause", "message box", "quantity", "text"] {
        let mut app = fixture(true, Frame::Device);
        let world = app.world_mut();
        match blocker {
            "console" => world.init_resource::<crate::console::Console>(),
            "pause" => world.init_resource::<crate::pause::Paused>(),
            "message box" => world.init_resource::<crate::message_menu::MessagePanel>(),
            "text" => world.init_resource::<KeyboardCapture>(),
            _ => world.init_resource::<ActiveMenu>(),
        };
        match blocker {
            "console" => world.resource_mut::<crate::console::Console>().open = true,
            "pause" => world.resource_mut::<crate::pause::Paused>().0 = true,
            "message box" => {
                world
                    .resource_mut::<crate::message_menu::MessagePanel>()
                    .view = Some(default())
            }
            "text" => world.resource_mut::<KeyboardCapture>().0 = true,
            _ => {
                world
                    .resource_mut::<ActiveMenu>()
                    .0
                    .as_mut()
                    .unwrap()
                    .quantity = Some(Quantity {
                    cmd: Command::Drop,
                    side: Side::Player,
                    row: 1,
                    item: None,
                    units: None,
                    max: 3,
                    amount: 1,
                    label: None,
                })
            }
        }
        event(&mut app, KeyCode::ControlLeft, ButtonState::Pressed, None);
        event(&mut app, KeyCode::KeyF, ButtonState::Pressed, Some("f"));
        app.update();
        assert!(!app.world().resource::<Search>().focused, "{blocker}");
        assert!(
            app.world()
                .resource::<ButtonInput<KeyCode>>()
                .just_pressed(KeyCode::KeyF),
            "{blocker}"
        );
        assert_eq!(model(&app).search_text(), "");
        assert_eq!(
            ui(&app).get_string(&format!("{BAR}/string")).as_deref(),
            Some("untouched")
        );
    }
}

/// #7555 (BUG-0296): search is switched on and off only by the game's tweak, which the
/// running game copies from `TweakSettings` every frame (`crate::tweaks::sync`, before the
/// menus) and which nothing writes after startup (the modular INIs, `PostStartup`); no
/// settings row, console command or script changes it. With the real `sync` in the frame, the
/// typed query and the same `IM_SearchBar` tile go through every `finish` with search on: the
/// disabled arm of `finish` is never taken while the inventory is open.
#[test]
fn the_search_switch_holds_from_startup_through_every_finish() {
    let mut app = fixture(true, Frame::Screen);
    let mut tweaks = app.world().resource::<crate::tweaks::TweakSettings>().clone();
    tweaks.game.menu_search = true;
    app.insert_resource(tweaks)
        .add_systems(Update, crate::tweaks::sync.before(pipboy::apply_input));
    let bar = ui(&app).find_tile(BAR).unwrap();
    focus(&mut app, KeyCode::ControlLeft);
    stim(&mut app);
    assert_query(&app, true, true, "Stim");
    for _ in 0..5 {
        app.update();
        let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        assert!(game.tweaks.menu_search);
        assert_eq!(game.tweaks, app.world().resource::<crate::tweaks::TweakSettings>().game);
        assert_eq!(ui(&app).find_tile(BAR), Some(bar), "the same bar tile");
        assert_query(&app, true, true, "Stim");
    }
    assert_eq!(rows(&app), ["Back", "Stimpak"]);
}
