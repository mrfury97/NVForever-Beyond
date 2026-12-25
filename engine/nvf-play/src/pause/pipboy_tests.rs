//! Esc in the Pip-Boy opens the pause menu over it, and Continue goes back to it as it was
//! (#8986, [`super::OverPipBoy`]).

use super::*;
use crate::menu::model::{Command, MenuModel};
use crate::menu::{ActiveMenu, LiveMenu, MenuInput, PromptKeys};
use crate::pipboy::{self, KeysTaken, Phase, PipBoy};

/// The pause menu's open, keys and resume, the Pip-Boy's close keys, and the menus' and the
/// pause menu's close on leaving `Menu`, as the plugins order them; the Pip-Boy up on ITEMS
/// with a row and tabs chosen, full (`Menu`) or live (`Playing`).
fn pip_app(live: bool) -> App {
    let mut app = App::new();
    app.add_plugins(bevy::state::app::StatesPlugin)
        .insert_state(if live { PlayState::Playing } else { PlayState::Menu })
        .init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<Time>().init_resource::<Time<Real>>().init_resource::<PlayClock>()
        .init_resource::<PauseAid>().init_resource::<Paused>().init_resource::<Page>()
        .init_resource::<PauseView>().init_resource::<Settings>()
        .init_resource::<crate::graphics_resume::GraphicsResume>()
        .init_resource::<PageRequest>().init_resource::<LoadList>().init_resource::<PauseStatus>()
        .init_resource::<Listening>().init_resource::<SettingsLayout>().init_resource::<OverPipBoy>()
        .init_resource::<Assets<Image>>().insert_resource(crate::save::SaveConfig::with_dir(None))
        .add_message::<crate::save::SaveRequest>().add_message::<crate::save::LoadRequest>()
        .add_message::<MainMenuRequest>().add_message::<AppExit>().add_message::<crate::ui_sounds::UiSound>()
        .add_message::<MenuInput>()
        .init_resource::<KeysTaken>().init_resource::<PromptKeys>()
        .init_resource::<pipboy::repair::PipRepair>().init_resource::<pipboy::item_mod::PipItemMod>()
        .init_resource::<crate::pad::MenuKeys>()
        .insert_resource(LiveMenu(live))
        .insert_resource({
            let mut pip = PipBoy::default();
            pip.phase = Phase::Up;
            pip.page = pipboy::Page::Items;
            pip.tabs = [2, 3, 1];
            pip.live = live;
            pip
        });
    let mut model = MenuModel::empty_inventory();
    model.selected = [4, 0];
    app.insert_resource(ActiveMenu(Some(model)));
    app.add_systems(First, pipboy::clear_keys_taken)
        .add_systems(
            Update,
            (
                (choose, finish_resume).chain(),
                open.run_if(
                    in_state(PlayState::Playing)
                        .or_else(in_state(PlayState::Dialogue))
                        .and_then(crate::menu::no_menu)
                        .or_else(pipboy::esc_pauses.and_then(pipboy::takes_keys)),
                )
                .after(choose),
                // Unordered against `open`, as in `PipBoyPlugin` (peer review on #8999).
                pipboy::close_keys.run_if(|pip: Res<PipBoy>| pip.opening()).run_if(pipboy::takes_keys),
            ),
        )
        .add_systems(OnExit(PlayState::Menu), (crate::menu::close_menu, close.after(crate::menu::close_menu)));
    app
}

/// One fresh key press for the next update (the test app has no input system).
fn press(app: &mut App, key: KeyCode) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.reset_all();
    keys.press(key);
}

fn idle(app: &mut App) {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
    app.update();
}

fn closes(app: &mut App) -> usize {
    app.world_mut().resource_mut::<Messages<MenuInput>>().drain().filter(|m| m.0 == Command::Close).count()
}

fn state(app: &App) -> PlayState {
    *app.world().resource::<State<PlayState>>().get()
}

/// The Pip-Boy as the player left it: open, its page, tabs and selected row.
fn pipboy_as_left(app: &App) -> bool {
    let pip = app.world().resource::<PipBoy>();
    let row = app.world().resource::<ActiveMenu>().0.as_ref().map(|m| m.selected);
    pip.page == pipboy::Page::Items && pip.tabs == [2, 3, 1] && row == Some([4, 0])
}

#[test]
fn esc_in_the_full_pipboy_pauses_over_it_and_continue_goes_back() {
    let mut app = pip_app(false);
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(app.world().resource::<Paused>().0, "Esc opens the pause menu");
    assert_eq!(*app.world().resource::<OverPipBoy>(), OverPipBoy::Full);
    assert_eq!(closes(&mut app), 0, "the Pip-Boy is not closed");
    // The Pip-Boy holds `Menu` already: no transition, which would close it.
    assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Unchanged));
    idle(&mut app);
    assert_eq!(state(&app), PlayState::Menu);
    assert!(pipboy_as_left(&app), "the Pip-Boy waits under the pause menu");
    // Tab is the pause menu's (or nothing) while it is open, not the Pip-Boy's close.
    press(&mut app, KeyCode::Tab);
    app.update();
    assert_eq!(closes(&mut app), 0, "Tab under the pause menu");
    assert!(app.world().resource::<Paused>().0);
    // Esc on the main page: Continue, back to the Pip-Boy as it was.
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(!app.world().resource::<Paused>().0, "Esc resumes");
    assert_eq!(*app.world().resource::<OverPipBoy>(), OverPipBoy::No);
    assert_eq!(closes(&mut app), 0, "the resuming Esc does not close the Pip-Boy");
    idle(&mut app);
    assert_eq!(state(&app), PlayState::Menu, "the Pip-Boy still holds the game");
    assert!(!app.world().resource::<Paused>().0, "the resuming Esc did not open it again");
    assert!(pipboy_as_left(&app), "page, tab and selection as left");
    // Tab still puts the Pip-Boy away.
    press(&mut app, KeyCode::Tab);
    app.update();
    assert_eq!(closes(&mut app), 1);
    // And Esc pauses over it again.
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(app.world().resource::<Paused>().0);
}

#[test]
fn a_controllers_b_still_puts_the_pipboy_away_and_a_prompt_keeps_esc() {
    let mut app = pip_app(false);
    app.insert_resource(crate::pad::MenuKeys::with_back(true));
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(!app.world().resource::<Paused>().0, "B is not Start");
    assert_eq!(closes(&mut app), 1, "B puts the Pip-Boy away");

    let mut app = pip_app(false);
    app.insert_resource(PromptKeys(true));
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(!app.world().resource::<Paused>().0, "\"How many?\" has the keys");
    assert_eq!(closes(&mut app), 0);
}

#[test]
fn a_load_from_the_pause_menu_closes_the_pipboy_under_it() {
    for live in [false, true] {
        let mut app = pip_app(live);
        press(&mut app, KeyCode::Escape);
        app.update();
        idle(&mut app);
        assert!(app.world().resource::<Paused>().0, "live {live}");
        assert_eq!(state(&app), PlayState::Menu);
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Loading);
        idle(&mut app);
        assert_eq!(state(&app), PlayState::Loading);
        assert!(app.world().resource::<ActiveMenu>().0.is_none(), "live {live}: the Pip-Boy's menu is closed");
        assert!(!app.world().resource::<Paused>().0);
        assert_eq!(*app.world().resource::<OverPipBoy>(), OverPipBoy::No);
    }
}

#[test]
fn esc_in_the_live_pipboy_pauses_the_game_and_continue_brings_it_back_live() {
    let mut app = pip_app(true);
    press(&mut app, KeyCode::Escape);
    app.update();
    assert!(app.world().resource::<Paused>().0);
    assert_eq!(*app.world().resource::<OverPipBoy>(), OverPipBoy::Live);
    assert_eq!(closes(&mut app), 0);
    idle(&mut app);
    assert_eq!(state(&app), PlayState::Menu, "the pause menu holds the game");
    assert!(pipboy_as_left(&app));
    press(&mut app, KeyCode::Escape);
    app.update();
    assert_eq!(*app.world().resource::<OverPipBoy>(), OverPipBoy::BackToLive);
    idle(&mut app);
    assert_eq!(state(&app), PlayState::Playing, "the game goes on again");
    assert!(!app.world().resource::<Paused>().0);
    assert_eq!(*app.world().resource::<OverPipBoy>(), OverPipBoy::No);
    assert!(app.world().resource::<LiveMenu>().0, "still the live Pip-Boy");
    assert!(pipboy_as_left(&app), "its inventory kept, as left");
    assert_eq!(closes(&mut app), 0);
}

/// The Pip-Boy's own keys say nothing while the pause menu is open over it.
#[test]
fn the_pipboys_keys_are_silent_under_the_pause_menu() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    let mut keys = ButtonInput::<KeyCode>::default();
    keys.press(KeyCode::Tab);
    world.insert_resource(keys);
    for paused in [false, true] {
        world.insert_resource(Paused(paused));
        let seen = world.run_system_once(|keys: crate::pad::PageKeys| (keys.just_pressed(KeyCode::Tab), keys.snapshot().just_pressed(KeyCode::Tab))).unwrap();
        assert_eq!(seen, (!paused, !paused), "paused {paused}");
    }
}

/// Peer review on #8999: the Enter that chose Continue (the pause menu closed within the
/// frame, the key taken, `KeysTaken`) reaches no page of the Pip-Boy under it, whichever
/// order the page's system ran in; a page that takes keys itself still reads them.
#[test]
fn a_taken_key_reaches_no_pipboy_page() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = World::new();
    let mut keys = ButtonInput::<KeyCode>::default();
    keys.press(KeyCode::Enter);
    world.insert_resource(keys);
    world.insert_resource(Paused(false));
    for taken in [false, true] {
        let mut t = KeysTaken::default();
        if taken {
            t.take();
        }
        world.insert_resource(t);
        let seen = world.run_system_once(|keys: crate::pad::PageKeys| (keys.just_pressed(KeyCode::Enter), keys.snapshot().just_pressed(KeyCode::Enter), keys.held())).unwrap();
        assert_eq!(seen, (!taken, !taken, taken), "taken {taken}");
        let own = world.run_system_once(|keys: crate::pad::TakingKeys, _t: ResMut<KeysTaken>| keys.just_pressed(KeyCode::Enter)).unwrap();
        assert!(own, "taken {taken}: the taking page's own view");
    }
}

/// Save from the pause menu opened over the Pip-Boy: the Pip-Boy under it holds no save up
/// (a menu open on its own does).
#[test]
fn the_pipboy_under_the_pause_menu_does_not_refuse_a_save() {
    let mut world = World::new();
    let mut script = crate::script::ScriptState::over_no_plugins();
    script.rt.as_mut().unwrap().game.open_menu(fnv_game::game::menus::INVENTORY);
    world.insert_resource(script);
    world.init_resource::<crate::loading::Loading>();
    world.insert_resource(State::new(PlayState::Menu));
    world.insert_resource(ActiveMenu(Some(MenuModel::empty_inventory())));
    world.insert_resource(Paused(true));
    world.insert_resource(OverPipBoy::Full);
    assert_eq!(crate::save::not_now(&world), None, "paused over the Pip-Boy");
    world.insert_resource(OverPipBoy::No);
    assert!(crate::save::not_now(&world).is_some(), "a menu under a pause menu that was not opened over it");
    world.insert_resource(Paused(false));
    world.insert_resource(OverPipBoy::Full);
    assert!(crate::save::not_now(&world).is_some(), "the Pip-Boy alone");
}
