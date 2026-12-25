//! ITR limb commands use the same state as the vanilla dismemberment path.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

fn with_limb_game(test: impl FnOnce(&mut Game)) {
    let leveled = |sig: &[u8; 4], id, base| {
        record(sig, 0, id, &[
            sub(b"LVLD", vec![0]),
            sub(b"LVLF", vec![0]),
            sub(b"LVLO", u32s(&[1, base, 1])),
        ])
    };
    let placed = |sig: &[u8; 4], id, base, name| {
        record(sig, 0, id, &[sub(b"EDID", z(name)), sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])])
    };
    let cell_id = 0x200u32.to_le_bytes();
    let placed_actors = [
        placed(b"ACHR", 0x301, 0x811, "LeveledNPC"),
        placed(b"ACRE", 0x302, 0x812, "LeveledCreature"),
        placed(b"ACHR", 0x303, 7, "DirectNPC"),
        placed(b"ACRE", 0x304, 0x802, "DirectCreature"),
    ].concat();
    let children = group(cell_id, 6, &group(cell_id, 9, &placed_actors));
    let cell = record(b"CELL", 0, 0x200, &[sub(b"DATA", vec![1])]);
    let cells = group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()));
    let bytes = [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
        top(b"CREA", &record(b"CREA", 0, 0x802, &[sub(b"EDID", z("CreatureBase"))])),
        top(b"LVLN", &leveled(b"LVLN", 0x811, 7)),
        top(b"LVLC", &leveled(b"LVLC", 0x812, 0x802)),
        top(b"CELL", &cells),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "Limbs.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&functions).unwrap(), &json, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    test(&mut g);
}

fn q(g: &mut Game, expr: &str, expect: f64) {
    let result = g.run_query(&format!("Begin Function {{}}\nSetFunctionValue ({expr})\nEnd"), Default::default()).unwrap();
    assert_eq!(result, XVal::Num(expect), "{expr}");
}

#[test]
fn distinguishes_limb_loss_and_retains_velocity_only_for_gone_limbs() {
    with_limb_game(|g| {
        let player = FormId::PLAYER_REF;
        q(g, r#"GetCommandOpcode "GetLimbGoneType""#, 16614.0);
        q(g, r#"GetCommandOpcode "SetDismLimbVel""#, 16603.0);
        for limb in [-1, 0, 1, 2, 99] {
            q(g, &format!("PlayerREF.GetLimbGoneType {limb}"), 0.0);
        }
        q(g, "PlayerREF.SetDismemberedLimbVelocity 0 10 20 30", 0.0);
        assert_eq!(g.dismember(player, &[(1, true), (2, false)], None), [(1, true), (2, false)]);
        for (limb, expected) in [(0, 0.0), (1, 2.0), (2, 1.0), (3, 0.0), (4, 0.0), (99, 0.0)] {
            q(g, &format!("PlayerREF.GetLimbGoneType {limb}"), expected);
        }
        q(g, "GetLimbGoneType 1", 0.0);
        q(g, "PlayerREF.SetDismemberedLimbVelocity 1 10 20 30", 1.0);
        q(g, "PlayerREF.SetDismLimbVel 2 -1 2.5 3 0 1", 1.0);
        q(g, "PlayerREF.SetDismLimbVel 99 1 2 3", 0.0);
        assert_eq!(g.extra[&player].dismembered_limb_velocity.get(&1), Some(&[10.0, 20.0, 30.0]));
        assert_eq!(g.extra[&player].dismembered_limb_velocity.get(&2), Some(&[-1.0, 2.5, 3.0]));
        assert_eq!(g.extra[&player].dismembered_limb_velocity.len(), 2);
    });
}

#[test]
fn leveled_actor_references_report_their_own_gone_limb_state_and_velocity() {
    with_limb_game(|g| {
        for (ref_id, name) in [(0x301, "LeveledNPC"), (0x302, "LeveledCreature")] {
            let actor = FormId(ref_id);
            q(g, &format!("{name}.GetLimbGoneType 1"), 0.0);
            assert_eq!(g.dismember(actor, &[(1, true)], None), [(1, true)]);
            q(g, &format!("{name}.GetLimbGoneType 1"), 2.0);
            q(g, &format!("{name}.SetDismemberedLimbVelocity 0 50 0 100"), 0.0);
            q(g, &format!("{name}.SetDismemberedLimbVelocity 1 50 0 100"), 1.0);
            assert_eq!(g.extra[&actor].dismembered_limb_velocity.get(&1), Some(&[50.0, 0.0, 100.0]));
        }
    });
}


#[test]
fn shared_actor_predicate_keeps_its_original_scope() {
    with_limb_game(|g| {
        for name in ["PlayerREF", "DirectNPC", "DirectCreature"] {
            q(g, &format!("{name}.ForceCrouch 1"), 1.0);
        }
        for name in ["LeveledNPC", "LeveledCreature"] {
            q(g, &format!("{name}.ForceCrouch 1"), 0.0);
        }
    });
}
