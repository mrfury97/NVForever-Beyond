use super::*;
use crate::{
    menu::{
        ActiveMenu, MenuInput, PromptKeys,
        model::{Command, MenuModel, Quantity, Side},
    },
    pipboy::{self, KeysTaken, Page, Phase, PipBoy},
};
use bevy::input::{
    mouse::{MouseScrollUnit, MouseWheel},
    touch::TouchPhase,
};

fn finish_answer(mut script: ResMut<ScriptState>) {
    script.rt.as_mut().unwrap().finish_answer();
}

fn scheduled_message(quantity: Option<Quantity>) -> App {
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    game.open_menu(menus::INVENTORY);
    game.show_box_buttons(FormId(0x100), 0);

    let mut pip = PipBoy::default();
    pip.phase = Phase::Up;
    pip.page = Page::Items;
    let mut inventory = MenuModel::empty_inventory();
    inventory.quantity = quantity;
    let mut app = App::new();
    app.insert_resource(script)
        .insert_resource(pip)
        .insert_resource(ActiveMenu(Some(inventory)))
        .init_resource::<PromptKeys>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ScriptHud>()
        .init_resource::<crate::message_menu::MessagePanel>()
        .init_resource::<KeysTaken>()
        .init_resource::<pipboy::repair::PipRepair>()
        .init_resource::<pipboy::item_mod::PipItemMod>()
        .init_resource::<pipboy::hotkey_panel::HotkeyHold>()
        .init_resource::<crate::hotkeys::Hotkeys>()
        .add_message::<MouseWheel>()
        .add_message::<MenuInput>()
        .configure_sets(Update, (PlaySet::Scripts, PlaySet::Ui).chain())
        .add_systems(First, pipboy::clear_keys_taken)
        .add_systems(
            Update,
            (crate::script_hud::menu_keys, finish_answer)
                .chain()
                .in_set(PlaySet::Scripts),
        )
        .add_systems(
            Update,
            (
                crate::menu::quantity_keys,
                pipboy::items::keys.run_if(pipboy::takes_keys),
            )
                .chain()
                .in_set(PlaySet::Ui),
        );
    app
}

fn check_scheduled_answer(quantity: Option<Quantity>, command: Command) {
    let mut app = scheduled_message(quantity);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Enter);
    app.update();

    let rt = app.world().resource::<ScriptState>().rt.as_ref().unwrap();
    assert_eq!(rt.game.menu, Some(menus::INVENTORY));
    assert!(rt.game.boxes.is_empty());
    let commands = app
        .world_mut()
        .resource_mut::<Messages<MenuInput>>()
        .drain()
        .collect::<Vec<_>>();
    assert!(
        commands.is_empty(),
        "answering ShowMessage sent menu commands"
    );
    assert_eq!(
        app.world()
            .resource::<ActiveMenu>()
            .0
            .as_ref()
            .unwrap()
            .quantity
            .is_some(),
        matches!(command, Command::AmountOk)
    );

    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.reset(KeyCode::Enter);
    keys.press(KeyCode::Enter);
    app.update();
    assert!(
        app.world_mut()
            .resource_mut::<Messages<MenuInput>>()
            .drain()
            .any(|m| m.0 == command)
    );
}

#[test]
fn scheduled_message_enter_does_not_use_the_selected_item() {
    check_scheduled_answer(None, Command::One);
}

#[test]
fn scheduled_message_enter_does_not_confirm_the_stack_prompt() {
    check_scheduled_answer(
        Some(Quantity {
            cmd: Command::Drop,
            side: Side::Player,
            row: 0,
            item: None,
            units: None,
            max: 5,
            amount: 2,
            label: None,
        }),
        Command::AmountOk,
    );
}

#[test]
fn scheduled_message_discards_stack_wheel_input_through_the_answer_frame() {
    let mut app = scheduled_message(Some(Quantity {
        cmd: Command::Drop,
        side: Side::Player,
        row: 0,
        item: None,
        units: None,
        max: 5,
        amount: 2,
        label: None,
    }));
    crate::menu::schedule_quantity_pointer_test(&mut app);
    let window = app.world_mut().spawn_empty().id();
    let scroll = |app: &mut App, unit, y| {
        app.world_mut().write_message(MouseWheel {
            unit,
            x: 0.0,
            y,
            window,
            phase: TouchPhase::Moved,
        });
        app.update();
        app.world().resource::<ActiveMenu>().0.as_ref().unwrap().quantity.unwrap().amount
    };

    assert_eq!(scroll(&mut app, MouseScrollUnit::Line, 1.0), 2, "box open");
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
    assert_eq!(scroll(&mut app, MouseScrollUnit::Line, 1.5), 2, "answer frame");
    assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.boxes.is_empty());

    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset(KeyCode::Enter);
    assert_eq!(scroll(&mut app, MouseScrollUnit::Pixel, 10.0), 2, "no covered wheel remainder");
    assert_eq!(scroll(&mut app, MouseScrollUnit::Pixel, 10.0), 3, "fresh wheel input");
}

#[test]
fn script_toggle_releases_the_rendered_pipboy_under_the_open_box() {
    let mut script = ScriptState::over_no_plugins();
    let game = &mut script.rt.as_mut().unwrap().game;
    game.open_menu(menus::INVENTORY);
    let message = FormId(0x100);
    game.show_box_buttons(message, 2);
    let mut active = ActiveMenu(Some(MenuModel::empty_inventory()));

    game.run_query("Begin Function {}\nTogglePipBoy\nEnd", Default::default())
        .unwrap();
    sync_closed_pipboy(game, &game.events, &mut &mut active);

    assert!(active.0.is_none());
    assert_eq!(game.menu, Some(menus::MESSAGE));
    assert_eq!(game.boxes, [message]);
}
