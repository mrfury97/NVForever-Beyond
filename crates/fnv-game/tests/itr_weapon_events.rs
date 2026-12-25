use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{Game, GameConfig, GameData};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};

const PISTOL: FormId = FormId(0x820);
const RIFLE: FormId = FormId(0x821);
const ACTOR: FormId = FormId(0x810);

fn with_game(test: impl FnOnce(&mut Game<'_>)) {
    let weapon = |id: FormId, name| record(b"WEAP", 0, id.0, &[sub(b"EDID", z(name)), sub(b"DATA", vec![0; 15])]);
    let npcs = [
        record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]),
        record(b"NPC_", 0, 0x811, &[sub(b"EDID", z("ProbeNpcBase"))]),
    ].concat();
    let target = record(b"ACHR", 0, ACTOR.0, &[
        sub(b"EDID", z("ProbeNpc")), sub(b"NAME", 0x811u32.to_le_bytes().to_vec()),
        sub(b"DATA", vec![0; 24]),
    ]);
    let cell = record(b"CELL", 0, 0x800, &[sub(b"DATA", vec![1])]);
    let children = group(0x800u32.to_le_bytes(), 6, &group(0x800u32.to_le_bytes(), 9, &target));
    let cells = top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat())));
    let weapons = [weapon(PISTOL, "ProbePistol"), weapon(RIFLE, "ProbeRifle")].concat();
    let plugins = [Plugin::parse(&[tes4(), top(b"NPC_", &npcs), top(b"WEAP", &weapons), cells].concat(), "WeaponEvents.esm".into()).unwrap()];
    let load = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    test(&mut g);
}

#[test]
fn switch_and_unequip_report_the_old_slot_for_player_and_npc() {
    with_game(|g| {
        for actor in [FormId::PLAYER_REF, ACTOR] {
            g.world.add_item(actor, PISTOL, 1).unwrap();
            g.world.add_item(actor, RIFLE, 1).unwrap();
        }
        g.run_source(r#"SetEventHandler "ITR:OnPreWeaponSwitch" (Begin Function {ref actor, ref oldWeapon, ref newWeapon}
int wasEquipped
let wasEquipped := 0
if oldWeapon
let wasEquipped := actor.GetEquipped oldWeapon
endif
PrintC "%i|%i|%i|%g" actor oldWeapon newWeapon wasEquipped
SetFunctionValue 0
End)
Player.EquipItem ProbePistol
Player.EquipItem ProbePistol
Player.EquipItem ProbeRifle
Player.UnequipItem ProbeRifle
ProbeNpc.EquipItem ProbePistol
ProbeNpc.EquipItem ProbeRifle"#, Default::default()).unwrap();
        assert_eq!(g.console_out, [
            "00000014|00000000|00000820|0",
            "00000014|00000820|00000821|1",
            "00000014|00000821|00000000|1",
            "00000810|00000000|00000820|0",
            "00000810|00000820|00000821|1",
        ]);
    });
}

#[test]
fn dropping_a_spare_is_silent_and_the_held_copy_reports_before_removal() {
    with_game(|g| {
        g.world.add_item(ACTOR, PISTOL, 2).unwrap();
        g.world.equip(ACTOR, PISTOL).unwrap();
        g.run_source(r#"SetEventHandler "ITR:OnWeaponDrop" (Begin Function {ref actor, ref weapon}
int held
let held := actor.GetEquipped weapon
PrintC "%i|%i|%g" actor weapon held
End)
ProbeNpc.Drop ProbePistol 1"#, Default::default()).unwrap();
        assert!(g.console_out.is_empty());
        g.run_source("ProbeNpc.Drop ProbePistol 1", Default::default()).unwrap();
        assert_eq!(g.console_out, ["00000810|00000820|1"]);
        assert_eq!(g.world.item_count(ACTOR, PISTOL).unwrap(), 0);
    });
}
