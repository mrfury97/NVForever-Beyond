//! Regression tests for zero-copy UDF/lambda dispatch and VM hot-path builtins:
//! recursive/re-entrant UDF calls, statement & expression-only lambdas with captured
//! state, multi-cell `GetRefs` walks, cached `GetLoadedTypeArray`, `GetFollowers`
//! filtering, and zero-alloc `SetUIFloatAlt`/`GetUIFloat` UI path walks.

use crate::traits::*;
use crate::common::*;
use crate::game::{Game, GameConfig, RunCtx};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const WRLD: FormId = FormId(0x100);
const CELL_00: FormId = FormId(0x200);
const CELL_10: FormId = FormId(0x201);
const CELL_20: FormId = FormId(0x202);
const NPC_BASE: FormId = FormId(0x400);
const CREA_BASE: FormId = FormId(0x401);
const CELL_30: FormId = FormId(0x203);
const CREATURE_30: FormId = FormId(0x503);
const WEAP_LOW: FormId = FormId(0x410);
const WEAP_A: FormId = FormId(0x810);
const WEAP_B: FormId = FormId(0x811);
const ACTOR_00: FormId = FormId(0x500);
const ACTOR_10: FormId = FormId(0x501);
const ACTOR_20: FormId = FormId(0x502);
const PKG_FOLLOW: FormId = FormId(0x600);
const PKG_WANDER: FormId = FormId(0x601);
const UDF_FACT: FormId = FormId(0x700);

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

struct TestEnv;

impl fnv_script::compile::Env for TestEnv {
    fn form(&self, name: &str) -> Option<fnv_script::compile::FormInfo> {
        if name.eq_ignore_ascii_case("UdfFact") {
            return Some(fnv_script::compile::FormInfo { form: UDF_FACT.0, sig: *b"SCPT" });
        }
        None
    }
    fn info(&self, form: u32) -> Option<fnv_script::compile::FormInfo> {
        Some(fnv_script::compile::FormInfo { form, sig: *b"SCPT" })
    }
    fn editor_id(&self, _: u32) -> Option<String> {
        None
    }
    fn local_form(&self, form: u32) -> Option<u32> {
        Some(form)
    }
    fn script_vars(&self, _: u32) -> Option<Vec<fnv_script::unit::VarDecl>> {
        None
    }
}

fn scpt(table: &FunctionTable, id: FormId, edid: &str, src: &str) -> Vec<u8> {
    let compiled = fnv_script::compile::compile(src, table, &TestEnv, None);
    assert!(compiled.errors().next().is_none(), "{edid}: {:?}", compiled.diags);
    let refs: Vec<u32> = compiled
        .refs
        .iter()
        .map(|r| match r {
            fnv_script::unit::RefSlot::Form(f) => *f,
            other => panic!("unexpected ref slot: {other:?}"),
        })
        .collect();
    let vars: Vec<(u32, &str, u8)> = compiled
        .variables
        .iter()
        .map(|v| {
            let ty = match v.ty {
                fnv_script::unit::VarType::Int => 1,
                _ => 0,
            };
            (v.index, v.name.as_str(), ty)
        })
        .collect();
    let mut fields = vec![sub(b"EDID", z(edid))];
    fields.extend(unit(0, &compiled.bytes, &vars, &refs));
    fields.push(sub(b"SCTX", src.as_bytes().to_vec()));
    record(b"SCPT", 0, id.0, &fields)
}

fn pack_follow(id: FormId, edid: &str, target: FormId) -> Vec<u8> {
    let mut pkdt = vec![0u8; 12];
    pkdt[4] = 1; // Follow
    let psdt = vec![0xFFu8, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    let mut ptdt = Vec::with_capacity(16);
    ptdt.extend_from_slice(&0i32.to_le_bytes());
    ptdt.extend_from_slice(&target.0.to_le_bytes());
    ptdt.extend_from_slice(&0i32.to_le_bytes());
    ptdt.extend_from_slice(&0f32.to_le_bytes());
    record(b"PACK", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"PKDT", pkdt), sub(b"PSDT", psdt), sub(b"PTDT", ptdt)])
}

fn pack_wander(id: FormId, edid: &str) -> Vec<u8> {
    let mut pkdt = vec![0u8; 12];
    pkdt[4] = 4; // Wander
    let psdt = vec![0xFFu8, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
    record(b"PACK", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"PKDT", pkdt), sub(b"PSDT", psdt)])
}

fn ext_cell(id: FormId, gx: i32, gy: i32, achr_id: FormId, edid: &str, flags: u32) -> Vec<u8> {
    ext_cell_of(id, gx, gy, (b"ACHR", NPC_BASE), achr_id, edid, flags)
}

fn ext_cell_of(id: FormId, gx: i32, gy: i32, (sig, base): (&[u8; 4], FormId), achr_id: FormId, edid: &str, flags: u32) -> Vec<u8> {
    let x = gx as f32 * 4096.0 + 100.0;
    let y = gy as f32 * 4096.0 + 100.0;
    let mut data = Vec::with_capacity(24);
    data.extend_from_slice(&x.to_le_bytes());
    data.extend_from_slice(&y.to_le_bytes());
    data.extend_from_slice(&0.0f32.to_le_bytes());
    data.extend_from_slice(&[0u8; 12]);
    let placed = record(sig, flags, achr_id.0, &[sub(b"EDID", z(edid)), sub(b"NAME", base.0.to_le_bytes().to_vec()), sub(b"DATA", data)]);
    let cell_rec = record(b"CELL", 0, id.0, &[sub(b"DATA", vec![0]), sub(b"XCLC", [gx.to_le_bytes(), gy.to_le_bytes()].concat())]);
    [cell_rec, group(id.0.to_le_bytes(), 6, &group(id.0.to_le_bytes(), 9, &placed))].concat()
}

fn fixture() -> Fixture {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let table = FunctionTable::load(&path).unwrap();
    let fact_src = "scn UdfFact\nint n\nBegin Function {n}\n  if n <= 1\n    SetFunctionValue 1\n  else\n    int sub = Call UdfFact (n - 1)\n    SetFunctionValue (n * sub)\n  endif\nEnd\n";
    let wrld_children = [
        ext_cell(CELL_00, 0, 0, ACTOR_00, "Actor00", 0),
        ext_cell(CELL_10, 1, 0, ACTOR_10, "Actor10", 0),
        ext_cell(CELL_20, 2, 0, ACTOR_20, "Actor20", 0),
        ext_cell_of(CELL_30, 3, 0, (b"ACRE", CREA_BASE), CREATURE_30, "Creature30", 0),
    ]
    .concat();
    let wrld_block = [
        record(b"WRLD", 0, WRLD.0, &[sub(b"EDID", z("TestWorld"))]),
        group(WRLD.0.to_le_bytes(), 1, &group(0i32.to_le_bytes(), 4, &group(0i32.to_le_bytes(), 5, &wrld_children))),
    ]
    .concat();
    let bytes = [
        tes4(),
        top(
            b"WEAP",
            &[
                record(b"WEAP", 0, WEAP_LOW.0, &[sub(b"EDID", z("WeapLow"))]),
                record(b"WEAP", 0, WEAP_A.0, &[sub(b"EDID", z("WeapA"))]),
                record(b"WEAP", 0, WEAP_B.0, &[sub(b"EDID", z("WeapB"))]),
            ]
            .concat(),
        ),
        top(b"PACK", &[pack_follow(PKG_FOLLOW, "PkgFollowPlayer", FormId::PLAYER_REF), pack_wander(PKG_WANDER, "PkgWander")].concat()),
        top(
            b"NPC_",
            &[
                record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]),
                record(b"NPC_", 0, NPC_BASE.0, &[sub(b"EDID", z("Scout"))]),
            ]
            .concat(),
        ),
        top(b"CREA", &record(b"CREA", 0, CREA_BASE.0, &[sub(b"EDID", z("Robot"))])),
        top(b"SCPT", &scpt(&table, UDF_FACT, "UdfFact", fact_src)),
        top(b"WRLD", &wrld_block),
    ]
    .concat();

    let plugins = vec![Plugin::parse(&bytes, "UdfHotPath.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
}

fn eval_num(g: &mut Game<'_>, body: &str) -> f64 {
    let v = g
        .run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() })
        .unwrap_or_else(|e| panic!("{body}: {e}"));
    match v {
        XVal::Num(n) => n,
        XVal::Ref(r) => f64::from(r),
        other => panic!("expected numeric result, got {other:?}"),
    }
}

#[test]
fn recursive_udf_and_reentrant_lambdas_work_without_ast_cloning() {
    let f = fixture();
    let mut g = game(&f);

    // Recursive UDF call (5! = 120) exercises borrowed Block::body across nested frames.
    let fact = eval_num(&mut g, "SetFunctionValue (Call UdfFact 5)");
    assert_eq!(fact, 120.0);

    // Statement lambda with captured local mutation + nested expression-only lambda call.
    let lam_res = eval_num(
        &mut g,
        "int acc\n\
         int x\n\
         int y\n\
         ref add\n\
         ref dbl\n\
         let acc := 0\n\
         let add := (Begin Function {x}\n\
           let acc := acc + x\n\
           SetFunctionValue acc\n\
         End)\n\
         let dbl := ({y} => y * 2)\n\
         Call add (Call dbl 3)\n\
         Call add (Call dbl 4)\n\
         SetFunctionValue acc",
    );
    assert_eq!(lam_res, 14.0);
    // Expression-only lambda sets udf_value_set on direct call.
    let expr_res = eval_num(&mut g, "int a\nint b\nref f\nlet f := ({a, b} => a + b)\nSetFunctionValue (Call f 7 8)");
    assert_eq!(expr_res, 15.0);
}

#[test]
fn multi_cell_getrefs_cached_loaded_type_array_and_followers_match_semantics() {
    let f = fixture();
    let mut g = game(&f);

    // Place player in CELL_00; move ACTOR_20 from CELL_20 into CELL_10 so depth=1 sees both ACTOR_00, ACTOR_10, ACTOR_20.
    g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL_00);
    g.world.get(ACTOR_20).unwrap().cell = Some(CELL_10);
    let depth1 = g.ref_walk_list(Some(CELL_00), 200, 1, false);
    assert_eq!(depth1, vec![ACTOR_00, ACTOR_10, ACTOR_20]);

    // Deleting ACTOR_10 hides it unless taken=true.
    g.world.set_deleted(ACTOR_10, true).unwrap();
    assert_eq!(g.ref_walk_list(Some(CELL_00), 200, 1, false), vec![ACTOR_00, ACTOR_20]);
    assert_eq!(g.ref_walk_list(Some(CELL_00), 200, 1, true), vec![ACTOR_00, ACTOR_10, ACTOR_20]);

    // Cached GameData::forms_of_type returns identical ordered list on first and repeat calls:
    // forms < 0x800 first, then file order.
    let first = g.data.forms_of_type(40);
    let second = g.data.forms_of_type(40);
    assert_eq!(first, vec![WEAP_LOW, WEAP_A, WEAP_B]);
    assert_eq!(first, second);

    // GetFollowers filters Follow/Accompany packages and present state accurately.
    g.extra.entry(ACTOR_00).or_default().current_package = Some(PKG_FOLLOW);
    g.extra.entry(ACTOR_20).or_default().current_package = Some(PKG_WANDER);
    g.extra.entry(ACTOR_10).or_default().current_package = Some(PKG_FOLLOW); // deleted -> excluded
    assert_eq!(g.followers_of(FormId::PLAYER_REF), vec![ACTOR_00]);

    // Zero-alloc UI path walk: SetUIFloatAlt / GetUIFloat / indexed FromFirst vs FromLast.
    let xml = r#"<menu name="TestHUD">
        <rect name="List">
            <rect name="Row"><x>10</x></rect>
            <rect name="Row"><x>20</x></rect>
            <rect name="Row"><x>30</x></rect>
        </rect>
    </menu>"#;
    let src = fnv_ui::MemSource::default().with("testhud.xml", xml);
    g.ui_tree.load_menu(&src, "testhud.xml").unwrap();
    assert_eq!(eval_num(&mut g, r#"SetFunctionValue (GetUIFloatAlt "TestHUD/List/Row:0/x")"#), 30.0);
    assert_eq!(eval_num(&mut g, r#"SetFunctionValue (GetUIFloat "TestHUD/List/Row:1/x")"#), 10.0);
    assert_eq!(eval_num(&mut g, r#"SetFunctionValue (GetUIFloat "TestHUD/List/Row:3/x")"#), -999.0);
    assert_eq!(eval_num(&mut g, r#"SetFunctionValue (SetUIFloatAlt "TestHUD/List/*:1/x" 99)"#), 1.0);
    assert_eq!(eval_num(&mut g, r#"SetFunctionValue (GetUIFloatAlt "TestHUD/List/Row:1/x")"#), 99.0);
}

/// `GameData::forms_of_type` as it was before the one-pass index: a walk of every form
/// and a sort, for one type. The oracle for the index.
fn forms_of_type_by_walk(d: &GameData, code: i32) -> Vec<FormId> {
    let mut out: Vec<FormId> = d.sigs.iter().filter(|(_, s)| crate::data::loaded_type_code(s) == Some(code)).map(|(&f, _)| f).collect();
    out.sort_by_key(|f| {
        if f.0 < 0x800 {
            (0u8, u8::MAX - (f.0 >> 8) as u8, u64::from(u32::MAX - f.0))
        } else {
            match d.item_order.get(f).or_else(|| d.actor_order.get(f)) {
                Some(&(p, o)) => (1, p, u64::from(o)),
                None => (2, 0, u64::from(f.0)),
            }
        }
    });
    out
}

/// GetLoadedTypeArray's lists come from one pass over every form, each type put in order
/// when first asked for, and are the same lists as a walk and sort per type gave, asked
/// first or again, in any order of types [observed: 2026-12-12, the script profiler, 244
/// plugins: a walk per new type cost GetLoadedTypeArray 4.5 to 7.3 ms a call]. A fixture
/// that adds a form gets the index built again.
#[test]
fn loaded_type_lists_from_the_index_match_a_walk_per_type() {
    let mut f = fixture();
    let codes: Vec<i32> = (-1..=130).collect();
    for &code in codes.iter().chain(codes.iter().rev()) {
        assert_eq!(f.data.forms_of_type(code), forms_of_type_by_walk(&f.data, code), "type {code}");
    }
    assert_eq!(f.data.forms_of_type(40), vec![WEAP_LOW, WEAP_A, WEAP_B]);
    assert_eq!(f.data.forms_of_type(43), vec![CREA_BASE]);

    f.data.sigs.insert(FormId(0x900), *b"WEAP");
    assert_eq!(f.data.forms_of_type(40), forms_of_type_by_walk(&f.data, 40));
    assert_eq!(f.data.forms_of_type(40), vec![WEAP_LOW, WEAP_A, WEAP_B, FormId(0x900)]);
    assert_eq!(f.data.forms_of_type(43), forms_of_type_by_walk(&f.data, 43));
}

/// GetLoadedTypeArray lists any type GetType gives, not only inventory types, and a mod
/// index of -1 filters nothing: Securitrons On Alert finds its Securitrons with
/// `GetLoadedTypeArray 43 -1` (creature bases) and `60 -1` (placed creatures), and with
/// both lists empty no face ability ever reached a Securitron, so its SwapTexture calls
/// never ran. Placed references come from the loaded cells.
#[test]
fn loaded_type_array_lists_actor_bases_and_loaded_references() {
    let f = fixture();
    let mut g = game(&f);
    let size = |g: &mut Game<'_>, call: &str| eval_num(g, &format!("array_var a\nlet a := {call}\nSetFunctionValue (ar_Size a)"));
    let at = |g: &mut Game<'_>, call: &str, i: usize| eval_num(g, &format!("array_var a\nlet a := {call}\nref r\nlet r := a[{i}]\nSetFunctionValue r"));

    // Inventory types as before; -1 is every plugin, 0 this one, 1 none.
    assert_eq!(size(&mut g, "GetLoadedTypeArray 40"), 3.0);
    assert_eq!(size(&mut g, "GetLoadedTypeArray 40 -1"), 3.0);
    assert_eq!(size(&mut g, "GetLoadedTypeArray 40 0"), 3.0);
    assert_eq!(size(&mut g, "GetLoadedTypeArray 40 1"), 0.0);

    // NPC_ (42): the actor bases; below 0x800 the highest first, as for the weapons.
    assert_eq!(g.data.forms_of_type(42), vec![NPC_BASE, FormId::PLAYER_BASE]);
    assert_eq!(size(&mut g, "GetLoadedTypeArray 42 -1"), 2.0);
    // The placed actors are not listed as records: they are references.
    assert!(g.data.forms_of_type(59).is_empty());
    // Cells (57): exterior cells only while loaded (the fixture has no interiors).
    assert_eq!(size(&mut g, "GetLoadedTypeArray 57"), 0.0);

    // ACHR (59): the references of the loaded cells only.
    g.loaded_cells.insert(CELL_00);
    g.loaded_cells.insert(CELL_20);
    assert_eq!(size(&mut g, "GetLoadedTypeArray 59 -1"), 2.0);
    assert_eq!(at(&mut g, "GetLoadedTypeArray 59 -1", 0), f64::from(ACTOR_00.0));
    assert_eq!(at(&mut g, "GetLoadedTypeArray 59 -1", 1), f64::from(ACTOR_20.0));
    // CREA (43): the creature base; ACRE (60): the placed creature once its cell loads.
    assert_eq!(size(&mut g, "GetLoadedTypeArray 43 -1"), 1.0);
    assert_eq!(at(&mut g, "GetLoadedTypeArray 43 -1", 0), f64::from(CREA_BASE.0));
    assert_eq!(size(&mut g, "GetLoadedTypeArray 60 -1"), 0.0);
    g.loaded_cells.insert(CELL_30);
    assert_eq!(size(&mut g, "GetLoadedTypeArray 60 -1"), 1.0);
    assert_eq!(at(&mut g, "GetLoadedTypeArray 60 -1", 0), f64::from(CREATURE_30.0));
    // The creature is not an ACHR.
    assert_eq!(size(&mut g, "GetLoadedTypeArray 59 -1"), 2.0);
    assert_eq!(size(&mut g, "GetLoadedTypeArray 57"), 3.0, "the three loaded exterior cells");
    // GetBaseAVAlt on a base form reads its first placed reference (an index, not a
    // walk of every reference per call); a base placed nowhere gives 0.
    assert_eq!(g.world.placed.first_of_base(CREA_BASE), Some(CREATURE_30));
    assert_eq!(g.world.placed.first_of_base(NPC_BASE), Some(ACTOR_00));
    assert_eq!(g.world.placed.first_of_base(WEAP_A), None);
}
