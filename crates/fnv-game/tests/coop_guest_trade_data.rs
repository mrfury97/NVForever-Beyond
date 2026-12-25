//! A co-op guest trades with a vendor whose store topic is learned only by asking first
//! (#6942), over FalloutNV.esm's Cliff Briscoe: his top-level question about his stock adds
//! CliffBriscoeHaveGuns, which adds CliffBriscoeOpenStore, whose line opens the barter
//! menu [observed: FalloutNV.esm INFO 0x0008D08E, 0x00090A73, 0x0008D08B]. Before, a
//! guest that had not learned the store topic in its own game was offered nothing: Cliff
//! showed only his name.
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

/// CliffBriscoeREF, in NovacGiftShop [observed: FalloutNV.esm ACHR 0x0008CD28].
const CLIFF: FormId = FormId(0x0008_CD28);
/// The top-level question about his stock, CliffBriscoeHaveGuns' line and CliffBriscoeOpenStore's
/// (ShowBarterMenu) [observed: FalloutNV.esm].
const ASK: FormId = FormId(0x0008_D08E);
const GUNS: FormId = FormId(0x0009_0A73);
const STORE: FormId = FormId(0x0008_D08B);

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir()
}

#[test]
fn a_guest_is_offered_cliff_briscoes_store() {
    let Some(dir) = data_dir() else { return };
    let plugins = [Plugin::open(dir.join("FalloutNV.esm")).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&fp).unwrap(), &j, &refs);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&data, world, GameConfig::default());
    g.new_game();
    g.coop_guest = true;
    g.world_logic_off = true;
    g.story_plugins = vec![0];
    g.world.set_enabled(CLIFF, true).ok();

    let lines = g.guest_lines();
    for (line, what) in [(STORE, "the store"), (GUNS, "the topic that adds the store"), (ASK, "the question that adds that topic")] {
        assert!(lines.contains(&line), "a guest is offered {what} ({line})");
    }
    assert!(g.guest_can_talk(CLIFF), "Cliff has something for a guest");
    g.start_dialogue(CLIFF, None).expect("a guest's talk with Cliff opens");
    let offered: Vec<FormId> = g.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert!(offered.contains(&ASK), "the guest can ask what he sells: {offered:X?}");
}
