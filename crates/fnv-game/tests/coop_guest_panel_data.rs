//! A co-op guest uses Vault 3's control panel and goes through the vault door
//! (`fnv_game::coop_services`), over FalloutNV.esm's own records:
//! - the panel (ACTI 0x000F2DF8, reference 0x00176AAE) has V03ControlPodScript
//!   (SCPT 0x000F2DF5), whose OnActivate block answers the player's press and whose GameMode
//!   block, once the handle's animation has ended, activates its linked reference (the vault
//!   door, reference 0x000F26FD) with the player;
//! - in a replication guest's game, which runs no world reference's script, the guest's own
//!   activation of the panel gets the script run for a while and the guest takes the door.
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_services::PANEL_RUN;
use fnv_game::game::{ActMode, Game, GameConfig};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

/// The panel's reference, its script, and the door it is linked to [observed: FalloutNV.esm
/// REFR 0x00176AAE (XLKR), SCPT 0x000F2DF5, REFR 0x000F26FD (XTEL)].
const PANEL_REF: FormId = FormId(0x0017_6AAE);
const PANEL_SCRIPT: FormId = FormId(0x000F_2DF5);
const DOOR_REF: FormId = FormId(0x000F_26FD);

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir()
}

struct Loaded {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn load(dir: &Path) -> Loaded {
    let plugins = [Plugin::open(dir.join("FalloutNV.esm")).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let table = FunctionTable::load(&fp).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Loaded { data, forms, refs }
}

fn guest(l: &Loaded) -> Game<'_> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig::default());
    g.new_game();
    g.coop_guest = true;
    g.world_logic_off = true;
    g.story_plugins = vec![0];
    g
}


/// Whether the player went through the vault door by an activation since the last call.
fn through_the_door(g: &mut Game) -> bool {
    let went = g.events.iter().any(|e| {
        matches!(&e.kind, EventKind::Activated { reference, by, outcome: Some(o) }
            if *reference == DOOR_REF && *by == FormId::PLAYER_REF && o["result"] == "teleported")
    });
    g.events.clear();
    went
}

#[test]
fn a_guest_uses_vault_3s_panel_and_takes_the_door() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let unit = l.data.script(PANEL_SCRIPT).expect("V03ControlPodScript is in the data");
    assert!(unit.game_mode_activates_link_with_player(), "the panel's GameMode activates its linked reference with the player");
    let mut g = guest(&l);
    g.activate(FormId::PLAYER_REF, PANEL_REF, ActMode::Hand).unwrap();
    assert!(g.guest_own_refs.contains_key(&PANEL_REF), "the panel's script runs in the guest's game");
    let mut frames = 0;
    while frames < 60 * 5 && !through_the_door(&mut g) {
        g.tick();
        frames += 1;
    }
    assert!(frames < 60 * 5, "the guest went through the vault door");
    eprintln!("through the door after {frames} frames");
    for _ in 0..(PANEL_RUN as usize + 1) * 60 {
        g.tick();
    }
    assert!(!g.guest_own_refs.contains_key(&PANEL_REF), "the panel's script stops running in the guest's game");
}

#[test]
fn only_panels_that_activate_their_link_with_the_player_are_granted() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let n = l.data.scripts.keys().filter(|s| l.data.script(**s).is_some_and(|u| u.game_mode_activates_link_with_player())).count();
    eprintln!("{n} scripts of the masters activate their link with the player from GameMode");
    assert!((1..100).contains(&n), "found by the data, a handful: {n}");
}
