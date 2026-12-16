//! A person by its base record: a human NPC spawned with PlaceAtMe counts as one, as a
//! placed ACHR does; a creature, placed or spawned, does not (#5541). The combat AI's
//! "people only crouch, block and bound" rule (`engine/nvforever/src/npc_combat.rs`) and
//! the crouched hiding at a flee spot ([`Game::sneaks`]) both read [`Game::is_human_npc`].

use crate::combat_group::Flight;
use crate::common::*;
use crate::game::GameConfig;
use crate::{Game, GameData};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CELL: u32 = 0x200;
const NPC_BASE: u32 = 0x800;
const CREA_BASE: u32 = 0x801;
const PLACED_NPC: FormId = FormId(0x900);
const PLACED_CREA: FormId = FormId(0x901);

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn actor_ref(sig: &[u8; 4], id: FormId, base: u32) -> Vec<u8> {
    let data = [0f32; 6].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(sig, 0, id.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn fixture() -> Fixture {
    let refs = [actor_ref(b"ACHR", PLACED_NPC, NPC_BASE), actor_ref(b"ACRE", PLACED_CREA, CREA_BASE)].concat();
    let cell = [
        record(b"CELL", 0, CELL, &[sub(b"DATA", vec![1])]),
        group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &refs)),
    ]
    .concat();
    let bytes = [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, NPC_BASE, &[sub(b"EDID", z("TestFiend"))])),
        top(b"CREA", &record(b"CREA", 0, CREA_BASE, &[sub(b"EDID", z("TestGecko"))])),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "SpawnedPerson.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

/// The four actors: placed NPC, placed creature, spawned NPC, spawned creature.
fn actors(g: &mut Game) -> [FormId; 4] {
    let spawn = |g: &mut Game, base: u32| g.world.place(FormId(base), Some(FormId(CELL)), [64.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    let (npc, crea) = (spawn(g, NPC_BASE), spawn(g, CREA_BASE));
    assert!(npc.0 >= 0xFF00_0000 && crea.0 >= 0xFF00_0000, "PlaceAtMe makes created references: {npc:?} {crea:?}");
    assert!(g.world.placed.get(npc).is_none(), "a created reference is not in the plugins' reference table");
    [PLACED_NPC, PLACED_CREA, npc, crea]
}

#[test]
fn a_spawned_human_npc_is_a_person_and_a_creature_is_not() {
    let f = fixture();
    let mut g = Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    let [placed_npc, placed_crea, npc, crea] = actors(&mut g);
    assert!(g.is_human_npc(placed_npc));
    assert!(g.is_human_npc(npc), "a PlaceAtMe human NPC is a person");
    assert!(!g.is_human_npc(placed_crea));
    assert!(!g.is_human_npc(crea));
}

#[test]
fn a_spawned_human_npc_hides_crouched_at_its_flee_spot() {
    let f = fixture();
    let mut g = Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    let all = actors(&mut g);
    for a in all {
        g.start_combat(a, FormId::PLAYER_REF);
        assert!(g.awareness.state(a).in_combat(), "{a:?} fights");
        assert!(!g.sneaks(a), "{a:?} stands to fight before it flees");
        let flight = Flight { from: FormId::PLAYER_REF, from_at: [0.0; 3], since: 0.0, spot: None, arrived: Some(0.0), cornered: None, forced: false };
        g.awareness.tactics.flights.insert(a, flight);
        assert!(g.at_flee_spot(a));
    }
    let [placed_npc, placed_crea, npc, crea] = all;
    assert!(g.sneaks(placed_npc));
    assert!(g.sneaks(npc), "a PlaceAtMe human NPC hides crouched at its flee spot");
    assert!(!g.sneaks(placed_crea));
    assert!(!g.sneaks(crea));
}
