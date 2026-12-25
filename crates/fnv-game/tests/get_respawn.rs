//! Clean-room integration tests for `GetRespawn` (5388 / 0x150C).
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{Game, GameConfig, GameData};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x900;
const PLAIN_ACTOR_BASE: u32 = 0x910;
const PLAIN_ACTOR_REF: u32 = 0x911;
const RESPAWN_ACTOR_BASE: u32 = 0x912;
const RESPAWN_ACTOR_REF: u32 = 0x913;
const PLAIN_CREA_BASE: u32 = 0x914;
const PLAIN_CREA_REF: u32 = 0x915;
const RESPAWN_CREA_BASE: u32 = 0x916;
const RESPAWN_CREA_REF: u32 = 0x917;
const PLAIN_BOX_BASE: u32 = 0x920;
const PLAIN_BOX_REF: u32 = 0x921;
const RESPAWN_BOX_BASE: u32 = 0x922;
const RESPAWN_BOX_REF: u32 = 0x923;
const MISC_ITEM: u32 = 0x930;
const MISC_ITEM_REF: u32 = 0x931;
const WEAP_ITEM: u32 = 0x932;

fn acbs(flags: u32) -> Vec<u8> {
    let mut b = vec![0u8; 24];
    b[0..4].copy_from_slice(&flags.to_le_bytes());
    b[16..18].copy_from_slice(&1u16.to_le_bytes());
    b
}

fn npc(id: u32, edid: &str, flags: u32) -> Vec<u8> {
    record(
        b"NPC_",
        0,
        id,
        &[
            sub(b"EDID", z(edid)),
            sub(b"ACBS", acbs(flags)),
            sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat()),
        ],
    )
}

fn crea(id: u32, edid: &str, flags: u32) -> Vec<u8> {
    let data = [vec![0u8, 50, 50, 50], 25i16.to_le_bytes().to_vec(), vec![0; 2], 5i16.to_le_bytes().to_vec(), vec![5; 7]].concat();
    record(b"CREA", 0, id, &[sub(b"EDID", z(edid)), sub(b"ACBS", acbs(flags)), sub(b"DATA", data)])
}

fn cont(id: u32, edid: &str, respawns: bool) -> Vec<u8> {
    let mut data = vec![if respawns { 0x02 } else { 0x00 }];
    data.extend_from_slice(&0.0f32.to_le_bytes());
    record(b"CONT", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", data)])
}

fn placed(sig: &[u8; 4], id: u32, edid: &str, base: u32) -> Vec<u8> {
    record(
        sig,
        0,
        id,
        &[
            sub(b"EDID", z(edid)),
            sub(b"NAME", base.to_le_bytes().to_vec()),
            sub(b"DATA", vec![0u8; 24]),
        ],
    )
}

fn plugin_bytes() -> Vec<u8> {
    let npcs = [
        npc(7, "Player", 0),
        npc(PLAIN_ACTOR_BASE, "PlainActorBase", 0),
        npc(RESPAWN_ACTOR_BASE, "RespawnActorBase", 0x08),
    ]
    .concat();
    let creas = [
        crea(PLAIN_CREA_BASE, "PlainCreaBase", 0),
        crea(RESPAWN_CREA_BASE, "RespawnCreaBase", 0x08),
    ]
    .concat();
    let conts = [
        cont(PLAIN_BOX_BASE, "PlainBoxBase", false),
        cont(RESPAWN_BOX_BASE, "RespawnBoxBase", true),
    ]
    .concat();
    let misc = record(b"MISC", 0, MISC_ITEM, &[sub(b"EDID", z("NonRespawnMisc"))]);
    let weap = record(b"WEAP", 0, WEAP_ITEM, &[sub(b"EDID", z("NonRespawnWeap"))]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("RespawnTestCell")), sub(b"DATA", vec![1])]);
    let refs = [
        placed(b"ACHR", PLAIN_ACTOR_REF, "PlainActorRef", PLAIN_ACTOR_BASE),
        placed(b"ACHR", RESPAWN_ACTOR_REF, "RespawnActorRef", RESPAWN_ACTOR_BASE),
        placed(b"ACRE", PLAIN_CREA_REF, "PlainCreaRef", PLAIN_CREA_BASE),
        placed(b"ACRE", RESPAWN_CREA_REF, "RespawnCreaRef", RESPAWN_CREA_BASE),
        placed(b"REFR", PLAIN_BOX_REF, "PlainBoxRef", PLAIN_BOX_BASE),
        placed(b"REFR", RESPAWN_BOX_REF, "RespawnBoxRef", RESPAWN_BOX_BASE),
        placed(b"REFR", MISC_ITEM_REF, "NonRespawnMiscRef", MISC_ITEM),
    ]
    .concat();
    let cell_children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    let cell_top = top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, cell_children].concat())));
    [tes4(), top(b"NPC_", &npcs), top(b"CREA", &creas), top(b"CONT", &conts), top(b"MISC", &misc), top(b"WEAP", &weap), cell_top].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "RespawnTest.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.player_entered(Some(FormId(CELL)));
    g
}

fn query(g: &mut Game<'_>, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), Default::default())
        .unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn num(g: &mut Game<'_>, expr: &str) -> f64 {
    match query(g, &format!("SetFunctionValue ({expr})")) {
        XVal::Num(x) => x,
        v => panic!("{expr}: {v:?}"),
    }
}

#[test]
fn get_respawn_matches_observed_actor_reference_only_semantics() {
    let f = fixture();
    let mut g = game(&f);

    // Observed: placed actor refs return 1 only when the actor base has Respawn;
    // base-form arguments, containers, non-actor forms/refs, and omitted target return 0.
    assert_eq!(num(&mut g, "PlainActorRef.GetRespawn"), 0.0);
    assert_eq!(num(&mut g, "RespawnActorRef.GetRespawn"), 1.0);
    assert_eq!(num(&mut g, "PlainCreaRef.GetRespawn"), 0.0);
    assert_eq!(num(&mut g, "RespawnCreaRef.GetRespawn"), 1.0);

    assert_eq!(num(&mut g, "GetRespawn PlainActorBase"), 0.0);
    assert_eq!(num(&mut g, "GetRespawn RespawnActorBase"), 0.0);
    assert_eq!(num(&mut g, "GetRespawn PlainCreaBase"), 0.0);
    assert_eq!(num(&mut g, "GetRespawn RespawnCreaBase"), 0.0);

    assert_eq!(num(&mut g, "PlainBoxRef.GetRespawn"), 0.0);
    assert_eq!(num(&mut g, "RespawnBoxRef.GetRespawn"), 0.0);
    assert_eq!(num(&mut g, "GetRespawn PlainBoxBase"), 0.0);
    assert_eq!(num(&mut g, "GetRespawn RespawnBoxBase"), 0.0);

    // Observed: SetContainerRespawns 1 does not make GetRespawn return 1 on CONT.
    query(&mut g, "PlainBoxRef.SetContainerRespawns 1");
    assert_eq!(num(&mut g, "PlainBoxRef.GetRespawn"), 0.0);
    assert_eq!(num(&mut g, "GetRespawn PlainBoxBase"), 0.0);

    assert_eq!(num(&mut g, "GetRespawn NonRespawnMisc"), 0.0);
    assert_eq!(num(&mut g, "NonRespawnMiscRef.GetRespawn"), 0.0);
    assert_eq!(num(&mut g, "GetRespawn NonRespawnWeap"), 0.0);
    assert_eq!(num(&mut g, "GetRespawn"), 0.0);

    // Unprobed live SetActorBaseFlagsLow override routed via Game::respawns on placed refs.
    query(&mut g, "SetActorBaseFlagsLow 8 PlainActorBase");
    assert_eq!(num(&mut g, "GetRespawn PlainActorBase"), 0.0);
    assert_eq!(num(&mut g, "PlainActorRef.GetRespawn"), 1.0);
    query(&mut g, "SetActorBaseFlagsLow 0 PlainActorBase");
    assert_eq!(num(&mut g, "PlainActorRef.GetRespawn"), 0.0);

    query(&mut g, "SetActorBaseFlagsLow 0 RespawnCreaBase");
    assert_eq!(num(&mut g, "RespawnCreaRef.GetRespawn"), 0.0);
}
