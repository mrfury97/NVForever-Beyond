//! #9274: a guest's run under Party mode (`Game::party_swap`) that leaves a menu open while
//! the host is in the Pip-Boy. The Pip-Boy is never dropped silently with its arm up: a
//! second menu closes it for the host (its close event, which lowers the engine's arm), a
//! message box waits over it, and nothing opened gives it back as it was.

use crate::crafting::RECIPE_MENU;
use crate::game::{menus, Game, GameConfig};
use crate::trace::EventKind;
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use std::collections::BTreeMap;

fn data() -> (crate::data::GameData, FormStore, RefTable) {
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = crate::data::GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    (data, forms, refs)
}

fn menu_events(g: &Game, from: usize) -> Vec<EventKind> {
    g.events[from..].iter().filter(|e| matches!(e.kind, EventKind::MenuOpened { .. } | EventKind::MenuClosed { .. })).map(|e| e.kind.clone()).collect()
}

/// The report's case: the host reads the ITEMS page, a guest's campfire script opens the
/// recipe menu on the host. The Pip-Boy closes for the host (so the engine lowers the arm),
/// the recipe menu is the open menu, and closing it leaves the host in no menu.
#[test]
fn a_guest_run_opening_the_recipe_menu_closes_the_host_pipboy() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.open_menu(menus::INVENTORY);
    let mark = g.events.len();
    g.party_swap(1, &BTreeMap::new(), None, |g| g.open_menu(RECIPE_MENU));
    assert_eq!(g.open_menu_code(), Some(RECIPE_MENU));
    assert!(!g.menu_open(menus::PIPBOY), "the Pip-Boy is no longer open");
    assert_eq!(g.menu_under, None);
    assert_eq!(menu_events(&g, mark), vec![EventKind::MenuOpened { menu: RECIPE_MENU }, EventKind::MenuClosed { menu: menus::INVENTORY }]);
    // The host can leave: the recipe menu closes as any other, and nothing is left open.
    assert_eq!(g.close_menu(), Some(RECIPE_MENU));
    assert_eq!(g.open_menu_code(), None);
    assert!(!g.menu_open(menus::PIPBOY));
}

/// A run that opens nothing gives the host's Pip-Boy back, with no menu event.
#[test]
fn a_guest_run_opening_nothing_keeps_the_host_pipboy() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.open_menu(menus::INVENTORY);
    let mark = g.events.len();
    let open = g.party_swap(1, &BTreeMap::new(), None, |g| g.open_menu_code()).0;
    assert_eq!(open, None, "the Pip-Boy is aside while the guest's run goes");
    assert_eq!(g.open_menu_code(), Some(menus::INVENTORY));
    assert!(menu_events(&g, mark).is_empty());
}

/// A message box the run opens waits over the Pip-Boy, as one does outside Party mode;
/// closing it gives the Pip-Boy back.
#[test]
fn a_guest_run_message_box_waits_over_the_host_pipboy() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.open_menu(menus::INVENTORY);
    let mark = g.events.len();
    g.party_swap(1, &BTreeMap::new(), None, |g| g.open_menu(menus::MESSAGE));
    assert_eq!(g.open_menu_code(), Some(menus::MESSAGE));
    assert_eq!(g.pipboy_under_message(), Some(menus::INVENTORY));
    assert!(!menu_events(&g, mark).contains(&EventKind::MenuClosed { menu: menus::INVENTORY }));
    g.close_menu();
    assert_eq!(g.open_menu_code(), Some(menus::INVENTORY));
}
