//! JohnnyGuitar's NIF, particle and camera functions (#1007;
//! docs/spec-notes/ext-jg-nif-camera.md) on a synthetic plugin, called from scripts, with
//! the engine's part played by the test: the scene mirror's tree with what the engine
//! tells of each node, the camera's place, the hit point.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::functions::camera::CameraView;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::nif_blocks::{NodeInfo, SceneEdit, SceneNode};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x900;
const P: FormId = FormId::PLAYER_REF;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let npcs = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestRoom")), sub(b"DATA", vec![1])]);
    let bytes = [tes4(), top(b"NPC_", &npcs), top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell)))].concat();
    let plugins = vec![Plugin::parse(&bytes, "JgNifTest.esm".into()).unwrap()];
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

fn node(name: &str, parent: Option<usize>, translation: [f32; 3], info: NodeInfo) -> SceneNode {
    SceneNode { name: name.into(), parent, translation, rotation: [0.0; 3], scale: 1.0, flags: 0, material: None, info: Some(Box::new(info)) }
}

fn emitter() -> [f32; 21] {
    let mut e = [0.0; 21];
    e[1] = 1.0;
    e[14] = 3.0;
    e[20] = 50.0;
    e
}

/// The player at the origin with a tree: a root, a head 100 up, a switch node with three
/// children, a particle system and a shape with alpha and stencil properties.
fn tree() -> Vec<SceneNode> {
    let none = NodeInfo::default;
    vec![
        node("Scene Root", None, [0.0; 3], NodeInfo { bound: Some([0.0, 0.0, 60.0, 70.0]), ..none() }),
        node("Bip01 Head", Some(0), [0.0, 0.0, 100.0], none()),
        node("Switch", Some(0), [0.0; 3], none()),
        node("A", Some(2), [0.0; 3], none()),
        node("B", Some(2), [0.0; 3], none()),
        node("C", Some(2), [0.0; 3], none()),
        node("ParticleEmitter", Some(0), [0.0; 3], NodeInfo { emitter: Some(emitter()), ..none() }),
        node("Glass", Some(0), [0.0; 3], NodeInfo { alpha: Some([4845.0, 128.0]), stencil: Some([19840.0, 0.0, 4294967295.0]), ..none() }),
    ]
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g.scene.set_tree(P, tree());
    g
}

const VARS: &str = "float fX\nfloat fY\nfloat fZ\nfloat fOn\nint iX\nstring_var sName\narray_var aR\n";

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("{VARS}Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn n(g: &mut Game, expr: &str) -> f64 {
    let body = if expr.contains('\n') { expr.to_string() } else { format!("SetFunctionValue ({expr})") };
    match q(g, &body) {
        XVal::Num(x) => x,
        v => panic!("{expr}: {v:?}"),
    }
}

#[test]
fn distances_and_bounds() {
    let f = fixture();
    let mut g = game(&f);
    let at = g.ref_pos_rot(P).unwrap().0;
    let head = [at[0], at[1], at[2] + 100.0];
    // The head is 100 above the player's place.
    assert!((n(&mut g, &format!("PlayerREF.Get3DDistanceToNiNode \"Bip01 Head\" {} {} {}", head[0], head[1], head[2] + 30.0)) - 30.0).abs() < 1e-3);
    assert!((n(&mut g, "Get3DDistanceBetweenNiNodes PlayerREF PlayerREF \"Bip01 Head\" \"Scene Root\"") - 100.0).abs() < 1e-3);
    // No hit yet: 0; then 40 from the head.
    assert_eq!(n(&mut g, "PlayerREF.Get3DDistanceFromHitToNiNode \"Bip01 Head\""), 0.0);
    g.note_hit_point(P, [head[0] + 40.0, head[1], head[2]]);
    assert!((n(&mut g, "PlayerREF.Get3DDistanceFromHitToNiNode \"Bip01 Head\"") - 40.0).abs() < 1e-3);
    // The root's bound without a block.
    assert_eq!(n(&mut g, "let aR := PlayerREF.GetNiBound\nSetFunctionValue aR[2] * 1000 + aR[3]"), 60_070.0);
    // A missing block returns a 4-element zero-radius array [observed: w4c_b3_11b_jgnif_nodes_bounds].
    assert_eq!(n(&mut g, "let aR := PlayerREF.GetNiBound \"NVFNoSuchBlock\"\nSetFunctionValue (ar_Size aR)"), 4.0);
    assert_eq!(n(&mut g, "let aR := PlayerREF.GetNiBound \"NVFNoSuchBlock\"\nSetFunctionValue aR[3]"), 0.0);
}

#[test]
fn particles_properties_and_switches() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(n(&mut g, "PlayerREF.GetNiPSysModifierValue \"ParticleEmitter\" 14"), 3.0);
    assert_eq!(n(&mut g, "PlayerREF.GetParticleEmitterSpawnRate \"ParticleEmitter\""), 50.0);
    assert_eq!(n(&mut g, "PlayerREF.GetNiPSysModifierValue \"Glass\" 14"), 0.0);
    g.scene.take_edits();
    assert_eq!(n(&mut g, "PlayerREF.SetParticleEmitterSpawnRate \"ParticleEmitter\" 1000"), 1.0);
    // SetNiPSysModifierValue mutates the live value and returns 0 [observed: w6d3_05].
    assert_eq!(n(&mut g, "PlayerREF.SetNiPSysModifierValue \"ParticleEmitter\" 14 5"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetNiPSysModifierValue \"ParticleEmitter\" 14"), 5.0);
    assert_eq!(n(&mut g, "PlayerREF.SetNiPSysModifierValue \"Nothing\" 14 5"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetParticleEmitterSpawnRate \"ParticleEmitter\""), 1000.0);
    let edits = g.scene.take_edits();
    assert!(edits.contains(&SceneEdit::Particle { r: P, node: "ParticleEmitter".into(), id: 20, v: 1000.0 }));
    // The properties: read, set, kept over the next tree the engine tells, and queued for the engine.
    // Glass has NiAlphaProperty flags=4845 (0x12ED: blend=1, src=6, dst=7, test=1, mode=4), threshold=128
    // and NiStencilProperty flags=19840 (0x4D80: enable=0, drawMode=3, fail=0, zFail=0, pass=3, testFunc=4), ref=0, mask=0xFFFFFFFF.
    g.scene.take_edits();
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 0"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 1"), 6.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 2"), 7.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 3"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 4"), 4.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 5"), 128.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 6"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 0"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 1"), 3.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 2"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 3"), f64::from(4_294_967_295.0f32));
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 4"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 5"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 6"), 3.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 7"), 4.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 8"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.SetAlphaPropertyValue \"Glass\" 5 64"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.SetAlphaPropertyValue \"Glass\" 6 1"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.SetStencilPropertyValue \"Glass\" 1 7"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.SetStencilPropertyValue \"Glass\" 8 1"), 0.0);
    let prop_edits = g.scene.take_edits();
    assert!(prop_edits.contains(&SceneEdit::AlphaProperty { r: P, node: "Glass".into(), item: 5, v: 64.0 }));
    assert!(prop_edits.contains(&SceneEdit::StencilProperty { r: P, node: "Glass".into(), item: 1, v: 7.0 }));
    g.scene.set_tree(P, tree());
    // drawMode masks 7 & 3 == 3; ref (item 2) and testFunc (item 7) round-trip (w6d3_04 / w6d3p2_04b).
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 5") * 10.0 + n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 1"), 643.0);
    assert_eq!(n(&mut g, "PlayerREF.SetStencilPropertyValue \"Glass\" 2 7"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 2"), 7.0);
    assert_eq!(n(&mut g, "PlayerREF.SetStencilPropertyValue \"Glass\" 7 2"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetStencilPropertyValue \"Glass\" 7"), 2.0);
    // Bitfield masking matches original JG 528 (w6d3_03 / w6d3p2_03b / w6d3p3_03c):
    // set1(64) masks to 4 bits -> 0; set0(4845) masks to 1 bit -> 1; set3(0) -> 0; set5(77) -> 77.
    assert_eq!(n(&mut g, "PlayerREF.SetAlphaPropertyValue \"Glass\" 1 64"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 1"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.SetAlphaPropertyValue \"Glass\" 0 4845"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 0"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.SetAlphaPropertyValue \"Glass\" 3 0"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 3"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.SetAlphaPropertyValue \"Glass\" 5 77"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.GetAlphaPropertyValue \"Glass\" 5"), 77.0);
    // The switch shows its second child alone.
    q(&mut g, "PlayerREF.SetSwitchNodeIndex \"Switch\" 1");
    let flags: Vec<(String, usize, u32)> = g.scene.take_edits().into_iter().filter_map(|e| match e {
        SceneEdit::ChildFlags { node, child, flags, .. } => Some((node, child, flags & 1)),
        _ => None,
    }).collect();
    assert_eq!(flags, vec![("Switch".into(), 0, 1), ("Switch".into(), 1, 0), ("Switch".into(), 2, 1)]);
    // The 3D drawn again for the model flags, not for lights alone.
    g.take_appearance_changes();
    q(&mut g, "PlayerREF.Update3DAlt 32");
    assert!(g.take_appearance_changes().is_empty());
    q(&mut g, "PlayerREF.Update3DAlt 1");
    assert_eq!(g.take_appearance_changes().len(), 1);
    assert_eq!(n(&mut g, "PlayerREF.UpdateScenegraph 0"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.UpdateScenegraph -1"), 0.0);
    assert_eq!(n(&mut g, "UpdateScenegraph 0"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.Update3DAlt 0"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.Update3DAlt 32"), 1.0);
    assert_eq!(n(&mut g, "PlayerREF.Update3DAlt -1"), 1.0);
    assert_eq!(n(&mut g, "Update3DAlt 32"), 1.0);
    // Standing (nothing told): Idle (0) in slot 0, nothing in slot 4.
    assert_eq!(n(&mut g, "PlayerREF.GetSequenceAnimGroup 0"), 0.0);
    assert_eq!(n(&mut g, "PlayerREF.GetSequenceAnimGroup 4"), -1.0);
}

#[test]
fn a_switch_addresses_its_children_by_place() {
    // Children unnamed, or named like a node elsewhere in the model (#2017): each is
    // hidden or shown by its place under the switch, and no other node changes.
    let f = fixture();
    let mut g = game(&f);
    let none = NodeInfo::default;
    g.scene.set_tree(P, vec![
        node("Scene Root", None, [0.0; 3], none()),
        node("Lamp", Some(0), [0.0; 3], none()),
        node("Switch", Some(0), [0.0; 3], none()),
        node("", Some(2), [0.0; 3], none()),
        node("Lamp", Some(2), [0.0; 3], none()),
        node("", Some(2), [0.0; 3], none()),
    ]);
    for (k, want) in [(0, [0, 1, 1]), (1, [1, 0, 1]), (2, [1, 1, 0]), (3, [1, 1, 1])] {
        q(&mut g, &format!("PlayerREF.SetSwitchNodeIndex \"Switch\" {k}"));
        let edits: Vec<(usize, u32)> = g.scene.take_edits().into_iter().map(|e| match e {
            SceneEdit::ChildFlags { node, child, flags, .. } if node == "Switch" => (child, flags & 1),
            other => panic!("index {k}: {other:?}"),
        }).collect();
        assert_eq!(edits, (0..3).map(|c| (c, want[c])).collect::<Vec<_>>(), "index {k}");
        // The Lamp beside the switch (found first by name) is left alone.
        assert_eq!(g.scene.node_now(P, "Lamp").map(|n| n.flags & 1), Some(0), "index {k}");
    }
}

#[test]
fn the_camera() {
    let f = fixture();
    let mut g = game(&f);
    // No engine yet: zeros.
    assert_eq!(n(&mut g, "GetCameraTranslation fX fY fZ 0\nSetFunctionValue fX + fY + fZ"), 0.0);
    let at = g.ref_pos_rot(P).unwrap().0;
    // First person: world returns camera position, local returns (0, 0, 0)
    // [observed: w6_t1_10a_jg_cam_trans].
    g.ui.camera.view = Some(CameraView { pos: [at[0], at[1] - 3.7, at[2] + 118.0], heading: 0.0, pitch: 0.0, roll: 0.0, fov_y: std::f32::consts::FRAC_PI_2, aspect: 1.0, first_person: true });
    assert_eq!(n(&mut g, "GetCameraTranslation fX fY fZ 1\nSetFunctionValue fX + fY + fZ"), 0.0);
    // Third person: camera 100 behind the player, facing north with a 90° view, square.
    g.ui.camera.view = Some(CameraView { pos: [at[0], at[1] - 100.0, at[2]], heading: 0.0, pitch: 0.0, roll: 0.0, fov_y: std::f32::consts::FRAC_PI_2, aspect: 1.0, first_person: false });
    assert_eq!(n(&mut g, "GetCameraTranslation fX fY fZ 1\nSetFunctionValue fY"), -100.0);
    // The player's place is at the screen's centre, 100 ahead -> D3D9 NDC zOut 0.95095
    // [observed: w6_t1_10d_jg_w2s_depth].
    let w2s = n(&mut g, "let fOn := WorldToScreen fX fY fZ 0 0 0 0 PlayerREF\nSetFunctionValue fOn * 1000 + fX * 100 + fY * 10 + fZ");
    assert!((w2s - (1000.0 + 50.0 + 5.0 + 0.95095)).abs() < 1e-4, "w2s={w2s}");
    // The overrides for the engine to put on the third-person camera.
    q(&mut g, "SetCameraTranslate 1 10 -50 20\nSetCameraRotate 1 3 90");
    assert_eq!(g.ui.camera.translate_override, Some([10.0, -50.0, 20.0]));
    assert_eq!(g.ui.camera.rotate_override, [None, None, Some(90.0)]);
    q(&mut g, "SetCameraTranslate 0 0 0 0\nSetCameraRotate 0 3 0");
    assert_eq!((g.ui.camera.translate_override, g.ui.camera.rotate_override), (None, [None; 3]));
    // Mode -1 captures the rotation the camera is drawn with (the fly camera's while it
    // flies); `0 0 0` lets everything go.
    g.ui.camera.fly_on = true;
    g.ui.camera.tfc = fnv_game::functions::camera::TfcPose { pos: [0.0; 3], angle_x: 90.0, angle_z: 90.0 };
    q(&mut g, "SetCameraRotate 1 -1 0
SetCameraRotate 1 3 0");
    assert_eq!(g.ui.camera.rotate_base, Some([90.0, 0.0, 90.0]));
    assert_eq!(g.ui.camera.rotate_override, [None, None, Some(0.0)]);
    g.ui.camera.fly_on = false;
    q(&mut g, "SetCameraRotate 0 0 0");
    assert_eq!((g.ui.camera.rotate_base, g.ui.camera.rotate_override), (None, [None; 3]));
    // Off for the capture alone lets only the base go.
    q(&mut g, "SetCameraRotate 1 3 45
SetCameraRotate 1 -1 0
SetCameraRotate 0 -1 0");
    assert_eq!((g.ui.camera.rotate_base, g.ui.camera.rotate_override), (None, [None, None, Some(45.0)]));
    // A capture takes the rotation the engine gave before the script's own angles, so an
    // axis set in an earlier frame is not counted twice, and none without an engine.
    g.ui.camera.natural_rotation = Some([10.0, 0.0, 20.0]);
    g.ui.camera.view = Some(CameraView { pos: [at[0], at[1] - 100.0, at[2]], heading: 45.0_f32.to_radians(), pitch: 0.0, roll: 0.0, fov_y: std::f32::consts::FRAC_PI_2, aspect: 1.0, first_person: false });
    q(&mut g, "SetCameraRotate 1 3 45\nSetCameraRotate 1 -1 0");
    assert_eq!(g.ui.camera.rotate_base, Some([10.0, 0.0, 20.0]), "the drawn 45 is not in it");
    q(&mut g, "SetCameraRotate 0 0 0");
    g.ui.camera.natural_rotation = None;
    g.ui.camera.tfc = fnv_game::functions::camera::TfcPose { pos: [0.0; 3], angle_x: 70.0, angle_z: 80.0 };
    q(&mut g, "SetCameraRotate 1 -1 0");
    assert_eq!(g.ui.camera.rotate_base, Some([0.0; 3]), "no engine view: not the stale free-camera angles");
    q(&mut g, "SetCameraRotate 0 0 0");
}

#[test]
fn the_legacy_world_to_screen_writes_named_locals() {
    let f = fixture();
    let mut g = game(&f);
    let at = g.ref_pos_rot(P).unwrap().0;
    // The camera 100 behind the player, facing north: a point 100 ahead is the screen's
    // centre, as in `the_camera`.
    g.ui.camera.view = Some(CameraView { pos: [at[0], at[1] - 100.0, at[2]], heading: 0.0, pitch: 0.0, roll: 0.0, fov_y: std::f32::consts::FRAC_PI_2, aspect: 1.0, first_person: false });
    fn call(g: &mut Game, p: [f32; 3], mode: f64) -> (f64, f64, f64, f64) {
        let body = |expr: &str| format!("let fOn := JGLegacyWorldToScreen \"fX\" \"fY\" \"fZ\" {} {} {} {mode}\nSetFunctionValue {expr}", p[0], p[1], p[2]);
        (n(g, &body("fOn")), n(g, &body("fX")), n(g, &body("fY")), n(g, &body("fZ")))
    }
    // The player's place: on screen, the centre at 0.95095 depth.
    let (on, x, y, z) = call(&mut g, at, 0.0);
    assert_eq!(on, 1.0);
    assert!((x - 0.5).abs() < 1e-4 && (y - 0.5).abs() < 1e-4, "centre: {x}, {y}");
    assert!((z - 0.950_95).abs() < 1e-4, "depth: {z}");
    // 500 right, 900 behind: off screen. Mode 0 clamps to the square's corner; mode 2
    // leaves the projection alone.
    let behind = [at[0] + 500.0, at[1] - 1000.0, at[2] + 500.0];
    let (on0, x0, y0, z0) = call(&mut g, behind, 0.0);
    assert_eq!(on0, 0.0);
    assert!((x0 - 1.0).abs() < 1e-4 && y0.abs() < 1e-4, "clamped: {x0}, {y0}");
    assert!((z0 - 1.006_562).abs() < 1e-3, "behind depth: {z0}");
    let (on2, x2, y2, _) = call(&mut g, behind, 2.0);
    assert_eq!(on2, 0.0);
    assert!((x2 - 0.777_778).abs() < 1e-4 && (y2 - 0.222_222).abs() < 1e-4, "unclamped: {x2}, {y2}");
    // An integer local takes the projection's int storage, and a name that does not exist
    // is skipped without failing the call.
    let int = n(&mut g, &format!("let fOn := JGLegacyWorldToScreen \"iX\" \"fY\" \"fZ\" {} {} {} 0\nSetFunctionValue fOn * 100 + iX", behind[0], behind[1], behind[2]));
    assert_eq!(int, 1.0, "int local");
    let truncated = n(&mut g, &format!("let fOn := JGLegacyWorldToScreen \"iX\" \"fY\" \"fZ\" {} {} {} 2\nSetFunctionValue fOn * 100 + iX", behind[0], behind[1], behind[2]));
    assert_eq!(truncated, 0.0, "int local truncates a fractional projection");
    let named = n(&mut g, &format!("let sName := \"fX\"\nlet fOn := JGLegacyWorldToScreen sName \"fY\" \"fZ\" {} {} {} 0\nSetFunctionValue fOn * 100 + fX", at[0], at[1], at[2]));
    assert!((named - 100.5).abs() < 1e-4, "string_var name: {named}");
    let missing = n(&mut g, &format!("let fOn := JGLegacyWorldToScreen \"fX\" \"nope\" \"fZ\" {} {} {} 0\nSetFunctionValue fOn * 100 + fX", at[0], at[1], at[2]));
    assert!((missing - 100.5).abs() < 1e-4, "missing name: {missing}");
    // No camera: 0 and zeros, as WorldToScreen's own answer.
    g.ui.camera.view = None;
    let none = n(&mut g, "fX = 7\nfY = 7\nfZ = 7\nlet fOn := JGLegacyWorldToScreen \"fX\" \"fY\" \"fZ\" 0 0 0 0\nSetFunctionValue fOn * 1000000 + fX * 10000 + fY * 100 + fZ");
    assert_eq!(none, 0.0, "no camera: 0 and zeros");
}

#[test]
fn nif_translation_world_flag_composes_reference_and_parent_instead_of_returning_local() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g,"PlayerREF.SetPos X 100\nPlayerREF.SetPos Y -200\nPlayerREF.SetPos Z 300\nPlayerREF.SetAngle Z 90");
    let mut root = node("OwnedRoot",None,[10.0,20.0,30.0],NodeInfo::default());
    root.scale=2.0;
    g.scene.set_tree(P,vec![root,node("OwnedHand",Some(0),[1.0,2.0,3.0],NodeInfo::default())]);
    let sum = |world|format!("let aR := PlayerREF.GetNifBlockTranslation \"OwnedHand\" {world}\nSetFunctionValue aR[0] * 10000 + aR[1] * 100 + aR[2]");
    assert_eq!(n(&mut g,&sum(0)),10203.0);
    // (12, 24, 36) in the reference, drawn at Z 90 (clockwise from above): (24, -12, 36) (#9109).
    assert!((n(&mut g,&sum(1))-(124.0*10000.0-212.0*100.0+336.0)).abs()<0.5,"getWorld1 must compose the owning reference and parent scale");
    assert_eq!(n(&mut g,"let aR := PlayerREF.GetNifBlockTranslation \"OwnedHand\"\nSetFunctionValue aR[0]*10000+aR[1]*100+aR[2]"),10203.0);
    assert_eq!(n(&mut g,"ar_Size (PlayerREF.GetNifBlockTranslation \"MissingOwnedNode\" 1)"),-1.0);
    let axis=fnv_extender::nvse::call(&mut g,&Default::default(),"getnifblocktranslation",Some(P),&[XVal::Str("OwnedHand".into()),XVal::Str("Z".into()),XVal::Num(1.0)]).unwrap().unwrap();
    assert_eq!(axis,XVal::Num(336.0));
}

#[test]
fn camera_overlay_refs_resolve_and_accept_nif_edits() {
    let f = fixture();
    let mut g = game(&f);

    // Built-in JohnnyGuitar camera overlay EditorIDs resolve to distinct valid REFRs and round-trip.
    let pre_is = q(&mut g, "SetFunctionValue (EditorIDToFormID \"JG_CameraOverlayRef_PreIS\")");
    let pre_ui = q(&mut g, "SetFunctionValue (EditorIDToFormID \"jg_cameraoverlayref_preui\")");
    assert_eq!(pre_is, XVal::Ref(fnv_extender::nvse_jg_nif::CAMERA_OVERLAY_PRE_IS.0));
    assert_eq!(pre_ui, XVal::Ref(fnv_extender::nvse_jg_nif::CAMERA_OVERLAY_PRE_UI.0));
    assert_ne!(pre_is, pre_ui);

    assert_eq!(
        q(&mut g, "ref rCam\nlet rCam := EditorIDToFormID \"JG_CameraOverlayRef_PreIS\"\nSetFunctionValue (GetEditorID rCam)"),
        XVal::Str("JG_CameraOverlayRef_PreIS".into()),
    );
    assert_eq!(
        q(&mut g, "ref rCam\nlet rCam := EditorIDToFormID \"JG_CameraOverlayRef_PreUI\"\nSetFunctionValue (GetEditorID rCam)"),
        XVal::Str("JG_CameraOverlayRef_PreUI".into()),
    );
    assert_eq!(
        n(&mut g, "ref rCam\nlet rCam := EditorIDToFormID \"JG_CameraOverlayRef_PreIS\"\nSetFunctionValue (IsFormValid rCam) * 10 + (IsReference rCam)"),
        11.0,
    );

    // Synthetic camera-overlay attachment and SetNifBlockTranslation (alias SetNifTrans)
    // run cleanly without raising NoReference and queue the expected first-person translation edit.
    g.scene.take_edits();
    q(
        &mut g,
        "ref rCamera\n\
         let rCamera := EditorIDToFormID \"JG_CameraOverlayRef_PreIS\"\n\
         AttachModel rCamera 3 \"Scene Root|synthetic\\overlay.nif\"\n\
         rCamera.SetNifTrans \"OverlayNode\" 0 7.5 0 2\n\
         rCamera.SetParticleEmitterSpawnRate \"OverlayEmitter\" 0",
    );
    assert!(
        !g.events.iter().any(|e| matches!(e.kind, fnv_game::trace::EventKind::ScriptError { .. })),
        "unexpected script errors: {:?}",
        g.events,
    );
    let edits = g.scene.take_edits();
    assert!(
        edits.iter().any(|e| matches!(
            e,
            SceneEdit::Translation { r, node, v }
                if *r == fnv_extender::nvse_jg_nif::CAMERA_OVERLAY_PRE_IS && node == "OverlayNode" && *v == [0.0, 7.5, 0.0]
        )),
        "expected Translation edit on PreIS overlay ref, got {edits:?}",
    );

    // Reserved range sits strictly in [CAMERA_OVERLAY_BASE, LAMBDA_BASE), disjoint from temp_item.
    for id in [fnv_extender::nvse_jg_nif::CAMERA_OVERLAY_PRE_IS, fnv_extender::nvse_jg_nif::CAMERA_OVERLAY_PRE_UI] {
        assert!((fnv_game::game::CAMERA_OVERLAY_BASE..fnv_game::game::LAMBDA_BASE).contains(&id.0));
        assert!(g.temp_item(id).is_none());
    }

    // A loaded plugin record occupying the same FormID wins over the synthetic fallback in
    // form_sig (IsReference / GetType) and GetEditorID.
    let mut f_loaded = fixture();
    let slot = fnv_extender::nvse_jg_nif::CAMERA_OVERLAY_PRE_IS;
    f_loaded.data.sigs.insert(slot, *b"MISC");
    f_loaded.data.edids.insert("loadedatoverlayslot".into(), slot);
    f_loaded.data.edid_of.insert(slot, "LoadedAtOverlaySlot".into());
    let mut g_loaded = game(&f_loaded);
    assert_eq!(
        n(
            &mut g_loaded,
            "ref rSlot\nlet rSlot := EditorIDToFormID \"LoadedAtOverlaySlot\"\nSetFunctionValue (IsFormValid rSlot) * 10 + (IsReference rSlot)",
        ),
        10.0,
        "loaded MISC record must win in form_sig (valid, not REFR)",
    );
    assert_eq!(
        q(
            &mut g_loaded,
            "ref rSlot\nlet rSlot := EditorIDToFormID \"LoadedAtOverlaySlot\"\nSetFunctionValue (GetEditorID rSlot)",
        ),
        XVal::Str("LoadedAtOverlaySlot".into()),
    );
}

#[test]
fn camera_overlay_refs_support_model_has_block_and_vanilla_watch_fast_path() {
    let f = fixture();
    let mut g = game(&f);
    let pre_is = fnv_extender::nvse_jg_nif::CAMERA_OVERLAY_PRE_IS;
    let pre_ui = fnv_extender::nvse_jg_nif::CAMERA_OVERLAY_PRE_UI;

    // Vanilla fast-path: neither overlay ref is watched until a script touches it.
    assert!(!g.scene.is_watched(pre_is));
    assert!(!g.scene.is_watched(pre_ui));

    // ModelHasBlock on an overlay ref marks it watched and returns 0 before publication.
    assert_eq!(
        n(&mut g, "ref rCam\nlet rCam := EditorIDToFormID \"JG_CameraOverlayRef_PreIS\"\nSetFunctionValue (ModelHasBlock rCam \"OverlayNode\")"),
        0.0,
    );
    assert!(g.scene.is_watched(pre_is));
    assert!(!g.scene.is_watched(pre_ui));

    // Once the engine publishes the overlay tree, ModelHasBlock matches exact block names.
    g.scene.set_tree(
        pre_is,
        vec![
            node("Scene Root", None, [0.0; 3], NodeInfo::default()),
            node("OverlayNode", Some(0), [0.0, 7.5, 0.0], NodeInfo::default()),
        ],
    );
    assert_eq!(
        n(&mut g, "ref rCam\nlet rCam := EditorIDToFormID \"JG_CameraOverlayRef_PreIS\"\nSetFunctionValue (ModelHasBlock rCam \"OverlayNode\")"),
        1.0,
    );
    assert_eq!(
        n(&mut g, "ref rCam\nlet rCam := EditorIDToFormID \"JG_CameraOverlayRef_PreIS\"\nSetFunctionValue (ModelHasBlock rCam \"overlaynode\")"),
        0.0,
    );
    assert_eq!(
        n(&mut g, "ref rCam\nlet rCam := EditorIDToFormID \"JG_CameraOverlayRef_PreIS\"\nSetFunctionValue (ModelHasBlock rCam \"Missing\")"),
        0.0,
    );
}
