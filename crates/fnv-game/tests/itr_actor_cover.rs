//! Live caller position and winning NAVM triangle identity in the ITR cover query.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::{
    vm::{ArrayKind, XKey, XVal},
    FunctionTable,
};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CELL: FormId = FormId(0x200);
const MESH: FormId = FormId(0x800);
const PLAYER: FormId = FormId::PLAYER_REF;

fn query(g: &mut Game, expr: &str) -> XVal {
    g.run_query(
        &format!("Begin Function {{}}\nSetFunctionValue ({expr})\nEnd"),
        Default::default(),
    )
    .unwrap()
}

fn assert_info(g: &mut Game, call: &str, mesh: FormId, triangle: f64) {
    g.clear_console_locals();
    g.run_console_line("array_var result", Default::default())
        .unwrap();
    g.run_console_line(&format!("let result := {call}"), Default::default())
        .unwrap();
    let map = g.ext.arrays.values().next().unwrap();
    assert_eq!(map.kind, ArrayKind::StringMap);
    assert_eq!(map.entries.len(), 5);
    for (key, value) in [
        ("hasCover", XVal::Num(0.0)),
        ("hasProcedure", XVal::Num(0.0)),
        ("navmesh", XVal::Ref(mesh.0)),
        ("state", XVal::Num(-1.0)),
        ("triangle", XVal::Num(triangle)),
    ] {
        assert!(
            map.entries.contains(&(XKey::Str(key.into()), value)),
            "{key}: {:?}",
            map.entries
        );
    }
}

fn with_cover_game(data_cell: u32, test: impl FnOnce(&mut Game)) {
    let npc = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let actor = record(
        b"ACHR",
        0,
        0x301,
        &[
            sub(b"EDID", z("TestActor")),
            sub(b"NAME", u32s(&[7])),
            sub(b"DATA", vec![0; 24]),
        ],
    );
    let box_base = record(b"CONT", 0, 0x302, &[sub(b"EDID", z("BoxBase"))]);
    let box_ref = record(
        b"REFR",
        0,
        0x303,
        &[
            sub(b"EDID", z("TestBox")),
            sub(b"NAME", u32s(&[0x302])),
            sub(b"DATA", vec![0; 24]),
        ],
    );
    let points = [
        [0.0f32, 0.0, 0.0],
        [64.0, 0.0, 0.0],
        [0.0, 64.0, 0.0],
        [64.0, 64.0, 0.0],
    ];
    let v = points
        .into_iter()
        .flatten()
        .flat_map(f32::to_le_bytes)
        .collect();
    let t = [
        0u16, 1, 2, 65535, 65535, 65535, 0, 0, 1, 3, 2, 65535, 65535, 65535, 0, 0,
    ]
    .into_iter()
    .flat_map(u16::to_le_bytes)
    .collect();
    let mesh = record(
        b"NAVM",
        0,
        MESH.0,
        &[
            sub(b"DATA", u32s(&[data_cell, 4, 2, 0, 0, 0])),
            sub(b"NVVX", v),
            sub(b"NVTR", t),
        ],
    );
    let cell = record(b"CELL", 0, CELL.0, &[sub(b"DATA", vec![1])]);
    let group_children = group(
        CELL.0.to_le_bytes(),
        6,
        &group(CELL.0.to_le_bytes(), 9, &[actor, box_ref, mesh].concat()),
    );
    let cells = group(
        [0; 4],
        2,
        &group([0; 4], 3, &[cell, group_children].concat()),
    );
    let bytes = [
        tes4(),
        top(b"NPC_", &npc),
        top(b"CONT", &box_base),
        top(b"CELL", &cells),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "Cover.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(
        &lo,
        &schema,
        FunctionTable::load(&functions).unwrap(),
        &json,
        &refs,
    );
    let mut g = fnv_extender::new_game(
        &data,
        World::new(&forms, &refs, SimConfig::default()),
        GameConfig::default(),
    );
    test(&mut g);
}

fn load_cell(g: &mut Game) {
    let player = g.world.get(PLAYER).unwrap();
    player.cell = Some(CELL);
    player.pos = [10.0, 10.0, 2.0];
    g.player_entered(Some(CELL));
}

#[test]
fn returns_cover_state_and_navmesh_triangle_from_current_actor_position() {
    with_cover_game(CELL.0, |g| {
        assert!(!g.data.itr_cover_meshes_initialized(), "cover navmesh index must be lazy");
        for call in [
            "PlayerREF.GetActorCoverState",
            "TestActor.GetActorCoverState",
            "TestBox.GetActorCoverState",
            "GetActorCoverState",
        ] {
            assert_eq!(query(g, call), XVal::Num(-1.0));
        }
        assert_eq!(
            query(g, "ar_Size (TestBox.GetActorCoverInfo)"),
            XVal::Num(0.0)
        );
        assert_eq!(query(g, "ar_Size (GetActorCoverInfo)"), XVal::Num(0.0));
        assert!(
            !g.data.itr_cover_meshes_initialized(),
            "state/non-actor queries must not build the cover navmesh index"
        );
        assert_info(g, "PlayerREF.GetActorCoverInfo", FormId(0), -1.0);
        assert!(
            g.data.itr_cover_meshes_initialized(),
            "first actor GetActorCoverInfo call initializes the cover navmesh index"
        );
        load_cell(g);
        g.world.get(FormId(0x301)).unwrap().pos = [60.0, 60.0, 0.0];
        assert_info(g, "PlayerREF.GetActorCoverInfo", MESH, 0.0);
        assert_info(g, "TestActor.GetActorCoverInfo", MESH, 1.0);
        g.nav_switches.navmeshes.insert(MESH, false);
        assert_info(g, "TestActor.GetActorCoverInfo", FormId(0), -1.0);
    });
}

#[test]
fn resolves_navm_from_containing_cell_for_zero_and_unmapped_data_cells() {
    for data_cell in [0, 0x00ff_fffe] {
        with_cover_game(data_cell, |g| {
            load_cell(g);
            assert_info(g, "PlayerREF.GetActorCoverInfo", MESH, 0.0);
        });
    }
}
