//! What a co-op guest is offered by an unhired companion, over FalloutNV.esm's own Boone
//! (`fnv_game::coop_companions`): his hire line is found as a companion line and offered
//! to a guest beside him.
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::GameConfig;
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

/// Craig Boone's placed reference, and the line that hires him (`SetPlayerTeammate 1`;
/// its only condition `GetIsID Boone`) [observed: FalloutNV.esm].
const BOONE_REF: FormId = FormId(0x0009_6BCE);
const HIRE_LINE: FormId = FormId(0x0015_F30D);
const GUEST: u64 = 7;

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir()
}

#[test]
fn a_guest_beside_an_unhired_boone_is_offered_his_hire_line() {
    let Some(dir) = data_dir() else { return };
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
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig::default());
    g.new_game();
    g.world.set_enabled(BOONE_REF, true).ok();

    let lines = g.coop_companion_lines();
    let line = lines.lines.get(&HIRE_LINE).copied();
    assert!(line.is_some_and(|l| l.hires), "the hire line is a hire line: {line:?}");
    // The guest stands 28 units from him, in his space.
    let (space, at) = {
        let s = g.world.peek(BOONE_REF).unwrap();
        (g.world.placed.world_of(s.cell.unwrap()).unwrap_or(s.cell.unwrap()), s.pos)
    };
    g.coop_party.set_spots(std::collections::BTreeMap::from([(GUEST, (space, [at[0] + 28.0, at[1], at[2]]))]));
    assert!(g.coop_in_reach(GUEST, BOONE_REF));
    let offers = g.coop_offers_for(GUEST, BOONE_REF);
    assert!(offers.contains(&HIRE_LINE), "Boone offers his hire line to the guest: {offers:X?}");
    // Restrained (a test aid's SetRestrained 1, as in the pair run), he still does.
    let args = ["1".to_string()];
    fnv_game::functions::console::call_words(&mut g, Some(BOONE_REF), "SetRestrained", &args, "test").unwrap();
    let offers = g.coop_offers_for(GUEST, BOONE_REF);
    assert!(offers.contains(&HIRE_LINE), "a restrained Boone offers it too: {offers:X?}");
    // A guest's game, told of the offer, opens a conversation on it and not "nothing to trade".
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut guest = fnv_extender::new_game(&data, world, GameConfig::default());
    guest.new_game();
    guest.coop_guest = true;
    guest.world.set_enabled(BOONE_REF, true).ok();
    guest.coop_view.offers.insert(BOONE_REF, offers);
    let opened = guest.start_dialogue(BOONE_REF, None);
    assert!(opened.is_ok(), "the guest talks to Boone: {opened:?}");
}
