//! Keyboard ownership for the tiled Items page (native-menu-search.md).

use fnv_extender::traits::*;
use super::{
    ActiveMenu, HotkeyHold, InventoryTiles, Mode, Page, PipBoy, PipItemMod, PipRepair, ScriptState,
    TileMenus,
};
use crate::bindings::{binding_just_pressed, Bindings, Control, KeyboardCapture};
use crate::menu::model::{MenuModel, SearchError, MAX_SEARCH_CHARS};
use crate::sim::SimState;
use bevy::ecs::system::SystemParam;
use bevy::input::keyboard::{Key, KeyboardFocusLost, KeyboardInput};
use bevy::prelude::*;
use fnv_game::game::menus::INVENTORY;
use fnv_game::ui_search_bar;
use std::collections::HashSet;

pub(super) const BAR: &str = "InventoryMenu/IM_SearchBar";
const MODIFIER_KEYS: [KeyCode; 6] = [
    KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::AltLeft, KeyCode::AltRight,
    KeyCode::SuperLeft, KeyCode::SuperRight,
];

type InventoryState<'w> = (
    Option<ResMut<'w, ScriptState>>,
    Option<ResMut<'w, ActiveMenu>>,
    Option<ResMut<'w, SimState>>,
);

#[derive(Resource, Default)]
pub(crate) struct Search {
    pub(super) focused: bool,
    used: bool,
    clear: bool,
    held: HashSet<KeyCode>,
    alt_graph: bool,
}

impl Search {
    pub(crate) fn holds_key(&self, key: KeyCode) -> bool {
        self.held.contains(&key)
    }
}

#[derive(SystemParam)]
struct Owners<'w> {
    console: Option<Res<'w, crate::console::Console>>,
    bindings: Option<Res<'w, Bindings>>,
    mouse: crate::pad::ActionButtons<'w, MouseButton>,
    pause: Option<Res<'w, crate::pause::Paused>>,
    box_panel: Option<Res<'w, crate::message_menu::MessagePanel>>,
    loading: Option<Res<'w, crate::loading::Loading>>,
    platform: Option<Res<'w, crate::pad::PlatformInputGate>>,
    repair: Option<Res<'w, PipRepair>>,
    item_mod: Option<Res<'w, PipItemMod>>,
    hotkey: Option<Res<'w, HotkeyHold>>,
    fullscreen: Option<Res<'w, crate::full_screen_key::Asked>>,
}

impl Owners<'_> {
    fn blocked(&self) -> bool {
        self.console.as_ref().is_some_and(|c| c.open)
            || self.pause.as_ref().is_some_and(|p| p.0)
            || self.box_panel.as_ref().is_some_and(|b| b.view.is_some())
            || self.loading.as_ref().is_some_and(|l| l.active())
            || self.platform.as_ref().is_some_and(|p| !p.allows_actions())
            || !super::lists_closed(self.repair.as_deref(), self.item_mod.as_deref())
            || self.hotkey.as_ref().is_some_and(|h| h.controller.is_some())
    }
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<Search>()
        .add_message::<KeyboardFocusLost>()
        .add_systems(
            PreUpdate,
            read.after(bevy::input::InputSystems)
                .after(crate::full_screen_key::read)
                .after(crate::pad::menu_keys)
                .after(crate::pause::CaptureText)
                .after(crate::pad::PlatformInputSystems::Remember)
                .before(crate::script_input::ScriptInputSet)
                .before(bevy::ui::UiSystems::Focus),
        )
        .add_systems(
            Update,
            finish
                .in_set(crate::PlaySet::Ui)
                .after(crate::pipboy::apply_input)
                .before(super::settle),
        );
}

fn inventory(active: &mut ActiveMenu) -> Option<&mut MenuModel> {
    active.0.as_mut().filter(|m| m.mode == Mode::Inventory)
}

fn on_items(pip: &PipBoy, tiles: &TileMenus) -> bool {
    tiles.inventory && pip.open() && pip.page == Page::Items
}

#[derive(Clone, Copy)]
struct Modifiers {
    held: [bool; 6],
    alt_graph: bool,
}

impl Modifiers {
    fn control(self) -> bool {
        self.held[0] || self.held[1]
    }

    fn alt(self) -> bool {
        self.held[2] || self.held[3]
    }

    fn super_key(self) -> bool {
        self.held[4] || self.held[5]
    }

    fn control_shortcut(self) -> bool {
        self.control() && !self.alt() && !self.super_key()
    }

    fn allows_text(self) -> bool {
        // Windows drops AltGr's synthetic Ctrl and labels right Alt as AltGraph.
        // Also accept the layout chord when left Ctrl and right Alt arrive separately.
        let alt_gr = self.held[3] && !self.held[2] && !self.held[1]
            && (self.alt_graph || self.held[0]);
        !self.super_key() && (alt_gr || !(self.control() || self.alt()))
    }

    fn update(&mut self, event: &KeyboardInput) {
        if let Some(side) = MODIFIER_KEYS.iter().position(|&key| key == event.key_code) {
            self.held[side] = event.state.is_pressed();
            if event.key_code == KeyCode::AltRight {
                self.alt_graph = event.state.is_pressed() && event.logical_key == Key::AltGraph;
            }
        }
    }
}

fn change_query(
    model: &mut MenuModel,
    sim: &mut SimState,
    game: &mut fnv_game::Game<'_>,
    query: &str,
) -> Result<(), SearchError> {
    if model.set_search(&mut sim.world, query)? {
        // Refresh rebuilds the raw rows. Restore the active inventory's ySI folders and icons
        // before any tile reader can see the refreshed list.
        model.apply_ysi_options(
            game.ysi_sort_inventory(),
            game.ysi_add_inventory_icons(),
            |item| game.ysi_item_display(item),
        );
    }
    Ok(())
}

fn read(
    mut search: ResMut<Search>,
    (pip, switch, tiles): (Res<PipBoy>, Res<TileMenus>, Res<InventoryTiles>),
    (script, active, sim): InventoryState,
    (mut keys, mut typed, mut lost): (
        ResMut<ButtonInput<KeyCode>>,
        MessageReader<KeyboardInput>,
        MessageReader<KeyboardFocusLost>,
    ),
    (switching, mut capture): (
        Option<Res<crate::pad::SwitchingInput>>,
        Option<ResMut<KeyboardCapture>>,
    ),
    owners: Owners,
) {
    let lost_focus = lost.read().count() != 0;
    let items = on_items(&pip, &switch);
    if !items && search.held.is_empty() {
        if let Some(alt) = typed.read().filter(|e| e.key_code == KeyCode::AltRight).last() {
            search.alt_graph = alt.state.is_pressed() && alt.logical_key == Key::AltGraph;
        }
        search.alt_graph &= !lost_focus;
        return;
    }
    let events: Vec<_> = typed.read().collect();
    let console = binding_just_pressed(
        owners.bindings.as_deref(),
        Control::Console,
        |key| {
            switching.as_ref().map_or_else(
                || keys.just_pressed(key),
                |s| s.filter(&keys).just_pressed(key),
            )
        },
        |button| owners.mouse.just_pressed(button),
    );
    let console_key = owners
        .bindings
        .as_ref()
        .and_then(|b| b.get(Control::Console).key);
    let physical = |key| {
        switching.as_ref().map_or_else(
            || keys.pressed(key) || search.held.contains(&key),
            |s| s.physical_key_pressed(key),
        )
    };
    // InputSystems has already applied the frame's edges. The first transition
    // recovers the pre-frame state, with the physical snapshot for unchanged keys.
    let start = Modifiers {
        held: MODIFIER_KEYS.map(|key| {
            events.iter().find(|event| event.key_code == key).map_or_else(
                || physical(key),
                |event| !event.state.is_pressed() || event.repeat,
            )
        }),
        alt_graph: search.alt_graph,
    };
    let mut modifiers = start;
    let events: Vec<_> = events.into_iter().map(|event| {
        modifiers.update(event);
        (event, modifiers)
    }).collect();
    search.alt_graph = modifiers.alt_graph && !lost_focus;
    // A repeat can recreate a just-pressed edge on the same frame as the release.
    // Mask the entire frame before retiring the key, even after leaving Items.
    search.held.retain(|&key| {
        let released = lost_focus
            || keys.just_released(key)
            || switching
                .as_ref()
                .is_some_and(|s| !s.physical_key_pressed(key))
            || events
                .iter()
                .any(|(e, _)| e.key_code == key && !e.state.is_pressed());
        if console && console_key == Some(key) {
            return !released;
        }
        // A fresh Enter after its release can already have reached fullscreen this
        // frame. Keep masking its next repeat if we reset the new press here too.
        let repressed_enter = released && matches!(key, KeyCode::Enter | KeyCode::NumpadEnter)
            && !lost_focus
            && keys.pressed(key)
            && events.iter().rev().find(|(e, _)| e.key_code == key && !e.repeat)
                .is_some_and(|(e, _)| e.state.is_pressed());
        keys.reset(key);
        !released || repressed_enter
    });

    let (Some(mut script), Some(mut active), Some(mut sim)) = (script, active, sim) else {
        return;
    };
    let Some(game) = script
        .bypass_change_detection()
        .rt
        .as_mut()
        .map(|rt| &mut rt.game)
    else {
        return;
    };
    if !game.tweaks.menu_search || !items {
        return;
    }
    let blocked = lost_focus
        || console
        || owners.blocked()
        || capture.as_ref().is_some_and(|c| c.0)
        || super::super::input::hud_input_menu(game, switch.hud, false, false).is_some()
        || super::modal_over(game.top_menu())
        || !game.boxes.is_empty()
        || active
            .0
            .as_ref()
            .is_none_or(|m| m.mode != Mode::Inventory || m.quantity.is_some())
        || tiles.shown.is_none_or(|menu| !game.ui_tree.is_live(menu))
        || game.ui_tree.find_tile(BAR).is_none();
    if blocked {
        if std::mem::take(&mut search.focused) {
            let query = inventory(&mut active).map_or("", |model| model.search_text());
            ui_search_bar::write_query(&mut game.ui_tree, INVENTORY, !query.is_empty(), query);
        }
        return;
    }

    let accepts = |event: &KeyboardInput| switching.as_ref().is_none_or(|s| s.allows(event));
    let focuses = |event: &KeyboardInput, modifiers: Modifiers| {
        modifiers.control_shortcut() && event.state.is_pressed()
            && !event.repeat
            && event.key_code == KeyCode::KeyF
            && accepts(event)
    };
    let raw_shortcut = start.control_shortcut()
        && modifiers.control_shortcut()
        && !events.iter().any(|(event, _)| event.key_code == KeyCode::KeyF)
        && switching.as_ref().map_or_else(
            || keys.just_pressed(KeyCode::KeyF),
            |s| s.filter(&keys).just_pressed(KeyCode::KeyF),
        );
    let shortcut = raw_shortcut || events.iter().any(|&(event, modifiers)| focuses(event, modifiers));
    if !shortcut && !search.focused {
        return;
    }

    if raw_shortcut {
        search.focused = true;
    }
    search.used |= shortcut;
    // The same raw view feeds PageKeys, physical tile keys, and hotkey/close listeners.
    // Consume this frame even when Enter or Escape releases focus.
    search
        .held
        .extend(keys.get_pressed().copied().filter(|&key| {
            switching
                .as_ref()
                .is_none_or(|s| s.physical_key_pressed(key))
        }));
    keys.reset_all();
    if let Some(capture) = capture.as_deref_mut() {
        capture.0 = true;
    }
    let Some(model) = active.0.as_ref() else {
        return;
    };
    let previous = model.search_text();
    let mut query = previous.to_owned();
    let mut len = query.chars().count();
    let fullscreen_enter = owners.fullscreen.as_ref().is_some_and(|asked| asked.consumed_enter());
    for (event, modifiers) in events {
        if focuses(event, modifiers) {
            search.focused = true;
            continue;
        }
        if !event.state.is_pressed() || !search.focused || !accepts(event) {
            continue;
        }
        match event.key_code {
            KeyCode::Enter | KeyCode::NumpadEnter if fullscreen_enter || modifiers.alt() => (),
            KeyCode::Enter | KeyCode::NumpadEnter => search.focused = false,
            KeyCode::Escape => {
                search.focused = false;
                query.clear();
                len = 0;
            }
            KeyCode::Backspace => {
                if query.pop().is_some() {
                    len -= 1;
                }
            }
            _ if modifiers.allows_text() => {
                let text = event.text.as_deref().or(match &event.logical_key {
                    Key::Character(chars) => Some(chars.as_str()),
                    _ => None,
                });
                if let Some(text) = text {
                    for ch in text
                        .chars()
                        .filter(|ch| !ch.is_control())
                        .take(MAX_SEARCH_CHARS - len)
                    {
                        query.push(ch);
                        len += 1;
                    }
                }
            }
            _ => (),
        }
    }
    let changed = query != previous;
    if changed {
        if let Some(model) = inventory(&mut active) {
            if let Err(error) = change_query(model, &mut sim, game, &query) {
                warn!("inventory search: {error}");
            }
        }
    }
    if shortcut || changed || !search.focused {
        if let Some(model) = active.0.as_ref() {
            let text = model.search_text();
            ui_search_bar::write_query(
                &mut game.ui_tree,
                INVENTORY,
                search.focused || !text.is_empty(),
                text,
            );
            debug!(
                "inventory search: focused={}, chars={}",
                search.focused,
                text.chars().count()
            );
        }
    }
}

fn finish(
    mut search: ResMut<Search>,
    (pip, switch): (Res<PipBoy>, Res<TileMenus>),
    (script, active, sim): InventoryState,
) {
    if !search.used {
        return;
    }
    let (Some(mut script), Some(mut active), Some(mut sim)) = (script, active, sim) else {
        reset_page(&mut search);
        return;
    };
    let Some(game) = script
        .bypass_change_detection()
        .rt
        .as_mut()
        .map(|rt| &mut rt.game)
    else {
        reset_page(&mut search);
        return;
    };
    let enabled = game.tweaks.menu_search;
    search.clear |= !enabled
        || !on_items(&pip, &switch)
        || active.0.as_ref().is_none_or(|m| m.mode != Mode::Inventory);
    if !search.clear {
        return;
    }
    search.focused = false;
    if enabled {
        ui_search_bar::write_query(&mut game.ui_tree, INVENTORY, false, "");
    }
    if let Some(model) = inventory(&mut active).filter(|m| !m.search_text().is_empty()) {
        match change_query(model, &mut sim, game, "") {
            Err(SearchError::QuantityOpen) => return,
            Err(error) => warn!("inventory search: {error}"),
            Ok(()) => (),
        }
    }
    reset_page(&mut search);
}

fn reset_page(search: &mut Search) {
    *search = Search {
        held: std::mem::take(&mut search.held),
        alt_graph: search.alt_graph,
        ..Search::default()
    };
}

#[cfg(test)]
#[path = "search_input_tests.rs"]
mod tests;
