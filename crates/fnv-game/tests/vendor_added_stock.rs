//! What a quest stage adds to a vendor's container with `AddItemHealthPercent` stays until
//! it is bought when the container's base lacks the Respawns flag (#9609):
//! over saves and loads, absences long
//! enough for a cell reset, merchant restock days, `ResetInterior`, and the replay of a
//! co-op guest's claimed stage in its own world. A second box with the flag gets the same
//! items and loses them, so the resets here are real ones. On a synthetic plugin built in
//! memory (no game data); the stage's script is compiled by NVForever's compiler.

use crate::common::{group, record, sub, tes4, top, z};
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_joint::ClaimedStage;
use fnv_game::game::{Game, GameConfig, GameSnapshot};
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::RefSlot;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const QUEST: u32 = 0x900;
const STAGE: i32 = 100;
const ARMOR: u32 = 0xA00;
const RIFLE: u32 = 0xA01;
/// What both boxes' bases hold.
const STOCK: u32 = 0xA02;
/// Without the Respawns flag (the case of #9609).
const TRUNK_BASE: u32 = 0xD00;
/// With it: the control.
const RESPAWNING_BASE: u32 = 0xD01;
const SHOP: u32 = 0x200;
const ELSEWHERE: u32 = 0x201;
const TRUNK: u32 = 0x300;
const RESPAWNING: u32 = 0x301;
const VENDOR_BASE: u32 = 0x800;

const NAMES: &[(&str, u32, &[u8; 4])] = &[
    ("TrunkRef", TRUNK, b"REFR"),
    ("RespawningRef", RESPAWNING, b"REFR"),
    ("TestPowerArmor", ARMOR, b"ARMO"),
    ("TestGaussRifle", RIFLE, b"WEAP"),
];

/// The stage's result script: each item to each box, at a condition below full and at full.
const RESULT: &str = "TrunkRef.AddItemHealthPercent TestPowerArmor 1 0.75\nTrunkRef.AddItemHealthPercent TestGaussRifle 2 1.0\n\
    RespawningRef.AddItemHealthPercent TestPowerArmor 1 0.75\nRespawningRef.AddItemHealthPercent TestGaussRifle 2 1.0\n";

struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        NAMES.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(editor_id)).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(n, _, _)| n.to_string())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, _form: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

/// The stage's result script as the plugin stores it.
fn result_script(table: &FunctionTable) -> Vec<Subrecord> {
    let c = compile(RESULT, table, &Names, None);
    assert!(c.errors().next().is_none(), "{:?}", c.diags);
    let refs: Vec<u32> = c.refs.iter().filter_map(|r| if let RefSlot::Form(f) = r { Some(*f) } else { None }).collect();
    let mut out = crate::common::unit(0, &c.bytes, &[], &refs);
    out.push(sub(b"SCTX", RESULT.as_bytes().to_vec()));
    out
}

fn plugin(table: &FunctionTable) -> Vec<u8> {
    let glob = |fid: u32, edid: &str, v: f32| record(b"GLOB", 0, fid, &[sub(b"EDID", z(edid)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", v.to_le_bytes().to_vec())]);
    let globs = [glob(0x901, "GameYear", 2281.0), glob(0x902, "GameMonth", 9.0), glob(0x903, "GameDay", 19.0), glob(0x904, "GameHour", 9.0), glob(0x905, "GameDaysPassed", 1.0)].concat();
    let armor = record(b"ARMO", 0, ARMOR, &[sub(b"EDID", z("TestPowerArmor")), sub(b"BMDT", vec![4, 0, 0, 0, 0, 0, 0, 0]), sub(b"DATA", [5000i32.to_le_bytes(), 1000i32.to_le_bytes(), 45f32.to_le_bytes()].concat())]);
    let rifle = record(b"WEAP", 0, RIFLE, &[sub(b"EDID", z("TestGaussRifle")), sub(b"DATA", [3000i32.to_le_bytes().to_vec(), 400i32.to_le_bytes().to_vec(), 12f32.to_le_bytes().to_vec(), vec![0; 3]].concat())]);
    let stock = record(b"MISC", 0, STOCK, &[sub(b"EDID", z("TestStock")), sub(b"DATA", [1i32.to_le_bytes(), 1f32.to_le_bytes()].concat())]);
    let cont = |fid: u32, edid: &str, flags: u8| {
        record(b"CONT", 0, fid, &[sub(b"EDID", z(edid)), sub(b"CNTO", [STOCK.to_le_bytes(), 1i32.to_le_bytes()].concat()), sub(b"DATA", [vec![flags], 0f32.to_le_bytes().to_vec()].concat())])
    };
    let mut quest = vec![sub(b"EDID", z("TestVendorQuest")), sub(b"DATA", [vec![0u8, 0, 0, 0], 5.0f32.to_le_bytes().to_vec()].concat()), sub(b"INDX", (STAGE as i16).to_le_bytes().to_vec()), sub(b"QSDT", vec![0])];
    quest.extend(result_script(table));
    let npcs = [record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), record(b"NPC_", 0, VENDOR_BASE, &[sub(b"EDID", z("TestVendor"))])].concat();
    let placed = |sig, fid: u32, edid: &str, base: u32, stock: Option<u32>| {
        let mut subs = vec![sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec())];
        subs.extend(stock.map(|s| sub(b"XMRC", s.to_le_bytes().to_vec())));
        subs.push(sub(b"DATA", vec![0; 24]));
        record(sig, 0, fid, &subs)
    };
    let refs = [
        placed(b"REFR", TRUNK, "TrunkRef", TRUNK_BASE, None),
        placed(b"REFR", RESPAWNING, "RespawningRef", RESPAWNING_BASE, None),
        placed(b"ACHR", 0x310, "TrunkVendorRef", VENDOR_BASE, Some(TRUNK)),
        placed(b"ACHR", 0x311, "OtherVendorRef", VENDOR_BASE, Some(RESPAWNING)),
    ]
    .concat();
    let cell = |fid: u32, edid: &str, refs: &[u8]| {
        [record(b"CELL", 0, fid, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![1])]), group(fid.to_le_bytes(), 6, &group(fid.to_le_bytes(), 8, refs))].concat()
    };
    let cells = [cell(SHOP, "TestShop", &refs), cell(ELSEWHERE, "TestElsewhere", &[])].concat();
    [
        tes4(),
        top(b"GLOB", &globs),
        top(b"NPC_", &npcs),
        top(b"ARMO", &armor),
        top(b"WEAP", &rifle),
        top(b"MISC", &stock),
        top(b"CONT", &[cont(TRUNK_BASE, "TestTrunk", 0), cont(RESPAWNING_BASE, "TestRespawningBox", 2)].concat()),
        top(b"QUST", &record(b"QUST", 0, QUEST, &quest)),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let plugins = vec![Plugin::parse(&plugin(&table), "VendorStock.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

/// A new game, the player in `cell`.
fn game(f: &Fixture, cell: u32) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.player_entered(Some(FormId(cell)));
    g
}

/// Saved as text and loaded again.
fn reload<'a>(f: &'a Fixture, g: &Game) -> Game<'a> {
    let text = serde_json::to_string(&g.checked_snapshot().unwrap()).unwrap();
    let snap: GameSnapshot = serde_json::from_str(&text).unwrap();
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    fnv_extender::restore(&f.data, world, GameConfig { strict: true, ..GameConfig::default() }, &snap).unwrap()
}

/// Out of the shop for `hours`, and back in: the containers the visit reset.
fn away(g: &mut Game, hours: f64) -> Vec<FormId> {
    g.player_entered(Some(FormId(ELSEWHERE)));
    g.world.advance_hours(hours).unwrap();
    g.player_entered(Some(FormId(SHOP)));
    g.take_cell_resets().into_iter().flat_map(|r| r.containers).collect()
}

/// What `container` holds: item, count and condition (`None`: full).
fn held(g: &mut Game, container: u32) -> Vec<(u32, i32, Option<f32>)> {
    g.world.item_count(FormId(container), FormId(STOCK)).unwrap();
    let inv = g.world.peek(FormId(container)).unwrap().inventory.as_ref().unwrap();
    let mut out: Vec<_> = inv.groups().map(|(i, e, n)| (i.0, n, e.condition)).collect();
    out.sort_by_key(|r| r.0);
    out
}

/// A box's authored contents and the stage's items.
fn arsenal() -> Vec<(u32, i32, Option<f32>)> {
    vec![(ARMOR, 1, Some(0.75)), (RIFLE, 2, None), (STOCK, 1, None)]
}

fn authored() -> Vec<(u32, i32, Option<f32>)> {
    vec![(STOCK, 1, None)]
}

/// The absence in the player's report: 776.3 h [observed: R-FNPG8T2T's log, #9609].
const LONG: f64 = 776.3;

/// Whether the player is in the shop when the stage runs or elsewhere, before ever having
/// been there: the trunk keeps the items through a load, a reset with restock days in it, a
/// load of that, and another reset; the box with the flag goes back to its base's contents.
#[test]
fn added_stock_outlives_loads_and_cell_resets_without_the_respawns_flag() {
    let f = fixture();
    for start in [SHOP, ELSEWHERE] {
        let mut g = game(&f, start);
        g.set_stage(FormId(QUEST), STAGE);
        assert_eq!(held(&mut g, TRUNK), arsenal(), "the stage's items reach the trunk");
        assert_eq!(held(&mut g, RESPAWNING), arsenal());

        let mut g = reload(&f, &g);
        assert_eq!(held(&mut g, TRUNK), arsenal(), "after a save and load");
        assert_eq!(held(&mut g, RESPAWNING), arsenal(), "a load alone resets nothing");

        g.player_entered(Some(FormId(SHOP)));
        g.take_cell_resets();
        assert_eq!(away(&mut g, LONG), vec![FormId(RESPAWNING)], "the cell resets, the trunk is spared");
        assert_eq!(held(&mut g, TRUNK), arsenal(), "after a long absence");
        assert_eq!(held(&mut g, RESPAWNING), authored(), "the control box lost them");

        let mut g = reload(&f, &g);
        assert_eq!(away(&mut g, LONG), vec![FormId(RESPAWNING)]);
        assert_eq!(held(&mut g, TRUNK), arsenal(), "a load and another absence");
    }
}

/// Saved while away and loaded, the absence counts on: the cell still resets on the
/// return, and the trunk still keeps the items.
#[test]
fn added_stock_outlives_a_reset_that_spans_a_save_and_load() {
    let f = fixture();
    let mut g = game(&f, SHOP);
    g.set_stage(FormId(QUEST), STAGE);
    g.player_entered(Some(FormId(ELSEWHERE)));
    g.world.advance_hours(LONG / 2.0).unwrap();
    let mut g = reload(&f, &g);
    g.world.advance_hours(LONG / 2.0).unwrap();
    g.player_entered(Some(FormId(SHOP)));
    let reset: Vec<FormId> = g.take_cell_resets().into_iter().flat_map(|r| r.containers).collect();
    assert_eq!(reset, vec![FormId(RESPAWNING)]);
    assert_eq!(held(&mut g, TRUNK), arsenal());
}

/// Merchant restock days while the player stays in the shop, and a script's
/// `ResetInterior`: neither touches the trunk.
#[test]
fn added_stock_outlives_restock_days_and_reset_interior() {
    let f = fixture();
    let mut g = game(&f, SHOP);
    g.set_stage(FormId(QUEST), STAGE);
    // A week holds both restock weekdays.
    g.world.advance_hours(7.0 * 24.0).unwrap();
    assert_eq!(held(&mut g, RESPAWNING), authored(), "the control box restocked");
    assert_eq!(held(&mut g, TRUNK), arsenal());

    let ctx = fnv_game::functions::Ctx { unit: "test".into(), opcode: 0x1127, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    g.call_function(&ctx, &[fnv_script::vm::ArgValue::Value(fnv_script::vm::Value::Ref(SHOP))]);
    assert_eq!(away(&mut g, 1.0), vec![FormId(RESPAWNING)], "ResetInterior reset the cell");
    assert_eq!(held(&mut g, TRUNK), arsenal());
}

/// What was bought stays bought: neither a reset nor a load brings it back.
#[test]
fn bought_stock_does_not_come_back() {
    let f = fixture();
    let mut g = game(&f, SHOP);
    g.set_stage(FormId(QUEST), STAGE);
    assert_eq!(g.world.remove_item(FormId(TRUNK), FormId(ARMOR), 1).unwrap(), 1);
    away(&mut g, LONG);
    let mut g = reload(&f, &g);
    assert_eq!(held(&mut g, TRUNK), vec![(RIFLE, 2, None), (STOCK, 1, None)]);
}

/// A co-op guest that claimed the stage in the host's game: its own world replays it on the
/// next load ([`Game::replay_claims`]). The replay mutes only what goes to the player
/// [design: coop-shared-progress.md §3.5], so the vendor there gets the items, once, and
/// keeps them as above.
#[test]
fn a_guests_claimed_stage_stocks_the_vendor_in_its_own_world() {
    let f = fixture();
    let mut g = game(&f, SHOP);
    g.player.claims.stages.entry(FormId(QUEST)).or_default().push(ClaimedStage { stage: STAGE, line: None });
    let mut g = reload(&f, &g);
    assert_eq!(held(&mut g, TRUNK), authored(), "claimed, not replayed yet");
    g.replay_claims();
    assert!(g.quests.get(&FormId(QUEST)).is_some_and(|q| q.stages_done.contains(&STAGE)), "the stage is replayed");
    assert_eq!(held(&mut g, TRUNK), arsenal());

    let mut g = reload(&f, &g);
    g.replay_claims();
    assert_eq!(held(&mut g, TRUNK), arsenal(), "the next load adds nothing twice");
    assert_eq!(away(&mut g, LONG), vec![FormId(RESPAWNING)]);
    assert_eq!(held(&mut g, TRUNK), arsenal());
}
