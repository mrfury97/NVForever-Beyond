//! The Pip-Boy raised and lowered for the scripts (issue #5713).
//!
//! JohnnyGuitar's TogglePipBoy opens the Pip-Boy's menu code at once, so `MenuMode` and
//! `GetPipBoyMode` read it in the same frame (`fnv_extender::nvse_jg7`), and asks the engine
//! for the real Pip-Boy (`Game::pipboy_requests`). [`scripts_toggle`] raises it on the
//! page asked for, as Tab does (`crate::menu::OpenInventory`), or lowers it.
//!
//! A Pip-Boy code the scripts hold with no Pip-Boy on screen (the request refused: a
//! conversation, the player's controls disabled, the No Pip-Boy in Combat tweak; or a
//! code set some other way) is closed after [`UNSHOWN_SECS`] by [`drop_unshown`]. Before,
//! such a code stayed open: a mod's TogglePipBoy left 1002 open with nothing drawn and every
//! conversation after it waited behind it, its first line held and no dialogue menu shown
//! [observed: player report R-9ZZLN647's log].
//!
//! Log: `pipboy: a script (<script> of <plugin>) raises the Pip-Boy on menu <code>` /
//! `… lowers the Pip-Boy`, and `pipboy: menu <code> is open for the scripts with no
//! Pip-Boy on screen for <s> s: closed`.

use super::{Page, Phase, PipBoy};
use crate::menu::model::Command;
use crate::menu::{MenuInput, OpenInventory};
use bevy::prelude::*;
use fnv_game::game::menus;

/// Seconds a Pip-Boy menu code may be open for the scripts with the Pip-Boy down [design:
/// a raise begins within a frame of its request; half a second leaves room for a slow frame].
pub const UNSHOWN_SECS: f32 = 0.5;

/// The page a Pip-Boy menu code opens on.
pub fn page_of(code: u16) -> Page {
    match code {
        menus::STATS => Page::Stats,
        menus::MAP => Page::Data,
        _ => Page::Items,
    }
}

/// The scripts' raises and lowers of the Pip-Boy.
pub fn scripts_toggle(
    script: Option<ResMut<crate::script::ScriptState>>,
    mut pip: ResMut<PipBoy>,
    mut open: MessageWriter<OpenInventory>,
    mut close: MessageWriter<MenuInput>,
) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    if rt.game.pipboy_requests.is_empty() {
        return;
    }
    for r in std::mem::take(&mut rt.game.pipboy_requests) {
        let who = format!("{} of {}", r.script.map_or("no script".to_string(), |s| s.to_string()), if r.plugin.is_empty() { "?" } else { &r.plugin });
        match r.open {
            Some(code) => {
                info!("pipboy: a script ({who}) raises the Pip-Boy on menu {code}");
                if pip.phase == Phase::Down && !pip.live {
                    let page = page_of(code);
                    pip.open_at = Some((page, pip.tabs[page.index()]));
                    open.write(OpenInventory);
                }
            }
            None => {
                info!("pipboy: a script ({who}) lowers the Pip-Boy");
                if pip.opening() && !pip.live {
                    close.write(MenuInput(Command::Close));
                }
            }
        }
    }
}

/// Whether the scripts' menu `code` is a Pip-Boy code with no Pip-Boy on screen for it.
pub fn unshown(code: Option<u16>, phase: Phase, live: bool) -> bool {
    code.is_some_and(menus::is_pipboy) && phase == Phase::Down && !live
}

/// Seconds the scripts' Pip-Boy code has been open with the Pip-Boy down ([`drop_unshown`]).
#[derive(Resource, Default)]
pub struct UnshownHold(pub f32);

/// Close a Pip-Boy menu code the scripts hold with the Pip-Boy down for [`UNSHOWN_SECS`].
pub fn drop_unshown(real: Res<Time<Real>>, script: Option<ResMut<crate::script::ScriptState>>, pip: Res<PipBoy>, mut held: ResMut<UnshownHold>) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    if !unshown(rt.game.menu, pip.phase, pip.live) {
        held.0 = 0.0;
        return;
    }
    held.0 += real.delta_secs();
    if held.0 >= UNSHOWN_SECS {
        let code = rt.game.menu.unwrap_or_default();
        warn!("pipboy: menu {code} is open for the scripts with no Pip-Boy on screen for {:.1} s: closed", held.0);
        rt.game.close_menu();
        held.0 = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use fnv_game::game::RunCtx;

    fn world() -> World {
        let mut world = World::new();
        world.insert_resource(crate::script::ScriptState::over_no_plugins());
        world.insert_resource(PipBoy::default());
        world.init_resource::<Messages<OpenInventory>>();
        world.init_resource::<Messages<MenuInput>>();
        world
    }

    fn run(world: &mut World, src: &str) {
        let mut state = world.resource_mut::<crate::script::ScriptState>();
        state.rt.as_mut().unwrap().game.run_query(&format!("Begin Function {{}}\n{src}\nEnd"), RunCtx::default()).unwrap();
    }

    fn menu(world: &World) -> Option<u16> {
        world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.menu
    }

    #[test]
    fn toggle_pipboy_raises_the_real_pipboy_on_the_page_asked_for() {
        let mut world = world();
        run(&mut world, "TogglePipBoy 1003");
        assert_eq!(menu(&world), Some(menus::STATS), "the code is open in the same frame");
        world.run_system_once(scripts_toggle).unwrap();
        assert_eq!(world.resource::<Messages<OpenInventory>>().len(), 1, "the Pip-Boy is asked for as Tab asks");
        assert_eq!(world.resource::<PipBoy>().open_at.map(|(p, _)| p), Some(Page::Stats));
        assert!(world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.pipboy_requests.is_empty());
    }

    #[test]
    fn a_pipboy_code_with_no_pipboy_on_screen_is_closed() {
        // Issue #5713: the Pip-Boy never came up for the scripts' 1002, which then held
        // every conversation.
        assert!(unshown(Some(menus::INVENTORY), Phase::Down, false));
        assert!(!unshown(Some(menus::INVENTORY), Phase::Up, false), "the Pip-Boy is up for it");
        assert!(!unshown(Some(menus::INVENTORY), Phase::Raising, false));
        assert!(!unshown(Some(menus::INVENTORY), Phase::Down, true), "the live glance holds no code");
        assert!(!unshown(Some(menus::MESSAGE), Phase::Down, false), "not a Pip-Boy code");
        assert!(!unshown(None, Phase::Down, false));

        let mut world = world();
        world.insert_resource(Time::<Real>::default());
        world.init_resource::<UnshownHold>();
        run(&mut world, "TogglePipBoy");
        assert_eq!(menu(&world), Some(menus::INVENTORY));
        // Down all along (the request refused): within the limit it stays, then it closes.
        let step = |world: &mut World, secs: f32| {
            world.resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(secs));
            world.run_system_once(drop_unshown).unwrap();
        };
        step(&mut world, 0.2);
        assert_eq!(menu(&world), Some(menus::INVENTORY));
        step(&mut world, 0.2);
        step(&mut world, 0.2);
        assert_eq!(menu(&world), None, "closed after {UNSHOWN_SECS} s with no Pip-Boy");
    }
}
