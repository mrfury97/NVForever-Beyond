//! Authored tests for JIP LN `GetNoUnequip` paired with `SetNoUnequip`, `EquipItem`
//! `NoUnequipFlag`, `UnequipItem`, and `World::equip_lock` persistence.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    game::{Game, GameConfig, GameSnapshot, RunCtx},
    trace::EventKind,
    GameData,
};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{world::SimError, FormId, FormStore, RefTable, SimConfig, World};

const CELL_ID: FormId = FormId(0x200);
const NPC_BASE: FormId = FormId(0x800);
const PISTOL: FormId = FormId(0x801);
const RIFLE: FormId = FormId(0x802);
const NPC_REF: FormId = FormId(0x300);

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
    let npc_base = record(b"NPC_", 0, NPC_BASE.0, &[sub(b"EDID", z("TestCompanionBase"))]);
    let weap = |id: FormId, edid: &str| {
        let data = [&0i32.to_le_bytes()[..], &100i32.to_le_bytes(), &2.0f32.to_le_bytes(), &15i16.to_le_bytes(), &[1u8]].concat();
        record(b"WEAP", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"DATA", data), sub(b"DNAM", vec![0; 204])])
    };
    let placed_npc = record(
        b"ACHR",
        0,
        NPC_REF.0,
        &[sub(b"EDID", z("TestCompanionRef")), sub(b"NAME", NPC_BASE.0.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])],
    );
    let cell = record(b"CELL", 0, CELL_ID.0, &[sub(b"EDID", z("NoUnequipCell"))]);
    let children = group(CELL_ID.0.to_le_bytes(), 6, &group(CELL_ID.0.to_le_bytes(), 9, &placed_npc));
    let bytes = [
        tes4(),
        top(b"NPC_", &[player, npc_base].concat()),
        top(b"WEAP", &[weap(PISTOL, "TestPistol"), weap(RIFLE, "TestRifle")].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "NoUnequipTest.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn eval(g: &mut Game<'_>, body: &str) -> XVal {
    let before = g.events.len();
    let v = g
        .run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), RunCtx::default())
        .unwrap_or_else(|e| panic!("{body}: {e}"));
    assert!(
        !g.events[before..].iter().any(|e| matches!(
            e.kind,
            EventKind::Stub { .. }
                | EventKind::Unhandled { .. }
                | EventKind::CallFailed { .. }
                | EventKind::ScriptError { .. }
        )),
        "{body}: {:?}",
        &g.events[before..]
    );
    v
}

#[test]
fn get_no_unequip_tracks_set_no_unequip_equip_flag_unequip_and_saves() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() });

    eval(&mut g, "player.AddItem TestPistol 1\nplayer.AddItem TestRifle 1\nTestCompanionRef.AddItem TestPistol 1");

    // Non-inventory refs and omitted receiver return 0.
    assert_eq!(eval(&mut g, "SetFunctionValue (GetNoUnequip)"), XVal::Num(0.0));
    assert_eq!(eval(&mut g, "SetFunctionValue (player.GetNoUnequip)"), XVal::Num(0.0));

    // Unequipped inventory ref reads 0, and SetNoUnequip 1 on an unequipped item does not lock it.
    let inv_check = "array_var refs\nref r\nlet refs := player.GetInvRefsForItem TestPistol\nlet r := refs[0]\nSetFunctionValue (r.GetNoUnequip)";
    assert_eq!(eval(&mut g, inv_check), XVal::Num(0.0));
    eval(&mut g, "array_var refs\nref r\nlet refs := player.GetInvRefsForItem TestPistol\nlet r := refs[0]\nr.SetNoUnequip 1");
    assert_eq!(eval(&mut g, inv_check), XVal::Num(0.0));

    // Equipped without NoUnequipFlag reads 0 (matches data2 observation).
    eval(&mut g, "player.EquipItem TestPistol 0");
    assert_eq!(eval(&mut g, inv_check), XVal::Num(0.0));

    // SetNoUnequip 1 on the equipped inventory ref makes GetNoUnequip read 1 and blocks unequip.
    eval(&mut g, "ref r\nlet r := player.GetEquippedItemRefForItem TestPistol\nr.SetNoUnequip 1");
    assert_eq!(eval(&mut g, "ref r\nlet r := player.GetEquippedItemRefForItem TestPistol\nSetFunctionValue (r.GetNoUnequip)"), XVal::Num(1.0));
    assert_eq!(g.world.unequip(FormId::PLAYER_REF, PISTOL), Err(SimError::EquipLocked { item: PISTOL, on: true }));

    // Save/restore preserves the NoUnequip lock and GetNoUnequip readback.
    let snap: GameSnapshot = serde_json::from_str(&serde_json::to_string(&g.checked_snapshot().unwrap()).unwrap()).unwrap();
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    let mut restored = fnv_extender::restore(&f.data, world, g.cfg, &snap).unwrap();
    assert_eq!(eval(&mut restored, "ref r\nlet r := player.GetEquippedItemRefForItem TestPistol\nSetFunctionValue (r.GetNoUnequip)"), XVal::Num(1.0));

    // SetNoUnequip 0 clears the lock: GetNoUnequip reads 0 and unequip now succeeds.
    eval(&mut restored, "ref r\nlet r := player.GetEquippedItemRefForItem TestPistol\nr.SetNoUnequip 0");
    assert_eq!(eval(&mut restored, "ref r\nlet r := player.GetEquippedItemRefForItem TestPistol\nSetFunctionValue (r.GetNoUnequip)"), XVal::Num(0.0));
    assert!(restored.world.unequip(FormId::PLAYER_REF, PISTOL).unwrap());

    // EquipItem with NoUnequipFlag = 1 sets NoUnequip directly; UnequipItem (with NoEquip = 1) clears it.
    eval(&mut restored, "player.EquipItem TestRifle 1");
    assert_eq!(eval(&mut restored, "ref r\nlet r := player.GetEquippedItemRefForItem TestRifle\nSetFunctionValue (r.GetNoUnequip)"), XVal::Num(1.0));
    eval(&mut restored, "player.UnequipItem TestRifle 1");
    assert_eq!(
        eval(&mut restored, "array_var refs\nref r\nlet refs := player.GetInvRefsForItem TestRifle\nlet r := refs[0]\nSetFunctionValue (r.GetNoUnequip)"),
        XVal::Num(0.0),
        "UnequipItem NoEquip lock must not read as NoUnequip"
    );

    // Unoutfitted NPC carrying an unequipped weapon (IsEquipped == 0, before EquipItem):
    // SetNoUnequip 1 must NOT lock the unequipped pistol and GetNoUnequip must stay 0.
    let npc_inv_check = "array_var refs\nref r\nlet refs := TestCompanionRef.GetInvRefsForItem TestPistol\nlet r := refs[0]\nSetFunctionValue (r.GetNoUnequip)";
    assert_eq!(
        eval(&mut restored, "array_var refs\nref r\nlet refs := TestCompanionRef.GetInvRefsForItem TestPistol\nlet r := refs[0]\nSetFunctionValue (r.IsEquipped)"),
        XVal::Num(0.0)
    );
    eval(&mut restored, "array_var refs\nref r\nlet refs := TestCompanionRef.GetInvRefsForItem TestPistol\nlet r := refs[0]\nr.SetNoUnequip 1");
    assert_eq!(restored.world.equip_lock(NPC_REF, PISTOL), None, "unequipped item on unoutfitted NPC must not acquire NoUnequip lock");
    assert_eq!(eval(&mut restored, npc_inv_check), XVal::Num(0.0));

    // NPC actors (even before cell outfitting) keep independent NoUnequip state once equipped.
    eval(&mut restored, "TestCompanionRef.EquipItem TestPistol 1");
    assert_eq!(
        eval(&mut restored, "ref r\nlet r := TestCompanionRef.GetEquippedItemRefForItem TestPistol\nSetFunctionValue (r.GetNoUnequip)"),
        XVal::Num(1.0)
    );
    eval(&mut restored, "ref r\nlet r := TestCompanionRef.GetEquippedItemRefForItem TestPistol\nr.SetNoUnequip 0");
    assert_eq!(
        eval(&mut restored, "ref r\nlet r := TestCompanionRef.GetEquippedItemRefForItem TestPistol\nSetFunctionValue (r.GetNoUnequip)"),
        XVal::Num(0.0)
    );
    assert_eq!(eval(&mut restored, inv_check), XVal::Num(0.0));
}

#[test]
fn scripted_equip_item_refusals_do_not_abort_and_broken_weapon_equips() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() });
    // Uncarried item: script continues without aborting and item is not added or equipped.
    assert_eq!(
        eval(&mut g, "int s\nlet s := 1\nplayer.EquipItem TestPistol 0 1\nlet s := 2\nSetFunctionValue s"),
        XVal::Num(2.0),
    );
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, PISTOL).unwrap(), 0);
    // Locked slot: script continues without aborting and locked item stays equipped.
    eval(&mut g, "player.AddItem TestPistol 1\nplayer.AddItem TestRifle 1\nplayer.EquipItem TestPistol 1 1");
    assert_eq!(
        eval(&mut g, "int s\nlet s := 1\nplayer.EquipItem TestRifle 0 1\nlet s := 2\nSetFunctionValue s"),
        XVal::Num(2.0),
    );
    assert!(g.world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap().is_equipped(PISTOL));
    assert!(!g.world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap().is_equipped(RIFLE));
    // 0%-health broken weapon: scripted EquipItem equips it without aborting.
    eval(&mut g, "player.UnequipItem TestPistol 0 1\nplayer.RemoveItem TestRifle 1");
    g.world.add_item_at_condition(FormId::PLAYER_REF, RIFLE, 1, Some(0.0)).unwrap();
    assert_eq!(
        eval(&mut g, "int s\nlet s := 1\nplayer.EquipItem TestRifle 0 1\nlet s := 2\nSetFunctionValue s"),
        XVal::Num(2.0),
    );
    assert!(g.world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap().is_equipped(RIFLE));
}

/// EquipMe / UnequipMe take no parameters and lock nothing: after a mod holsters and
/// re-draws the player's weapon with them, the menu can still put another weapon in its
/// slot (#6184).
#[test]
fn equip_me_and_unequip_me_set_no_lock() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() });
    eval(&mut g, "player.AddItem TestPistol 1\nplayer.AddItem TestRifle 1");
    let inv_ref = "array_var refs\nref r\nlet refs := player.GetInvRefsForItem TestPistol\nlet r := refs[0]\n";
    eval(&mut g, &format!("{inv_ref}r.EquipMe"));
    assert!(g.world.get(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap().is_equipped(PISTOL));
    assert_eq!(g.world.equip_lock(FormId::PLAYER_REF, PISTOL), None, "EquipMe sets no NoUnequip lock");
    eval(&mut g, &format!("{inv_ref}r.UnequipMe"));
    assert_eq!(g.world.equip_lock(FormId::PLAYER_REF, PISTOL), None, "UnequipMe sets no NoEquip lock");
    eval(&mut g, &format!("{inv_ref}r.EquipMe"));
    // The menu's path: another weapon in the same slot.
    assert!(g.world.equip(FormId::PLAYER_REF, RIFLE).is_ok());
    assert!(g.world.equip(FormId::PLAYER_REF, PISTOL).is_ok());
}

/// A lock goes with the item: dropping the locked weapon frees it, so picking it up again
/// (or another of the same base) is not locked on for good; a save carrying a lock on an
/// item its actor no longer has loads without it (#6184).
#[test]
fn a_lock_goes_when_the_item_leaves_the_actor() {
    let f = fixture();
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() });
    let p = FormId::PLAYER_REF;
    eval(&mut g, "player.AddItem TestPistol 1\nplayer.AddItem TestRifle 1\nplayer.EquipItem TestPistol 1");
    assert_eq!(g.world.equip_lock(p, PISTOL), Some(fnv_sim::world::EquipLock::NoUnequip));
    assert_eq!(g.world.equip(p, RIFLE).map(|_| ()), Err(SimError::EquipLocked { item: PISTOL, on: true }));

    // The player's own drop is the way out of a lock no script releases.
    let dropped = g.world.player_drop_item(PISTOL, 1).unwrap();
    assert_eq!(dropped.len(), 1);
    assert_eq!(g.world.equip_lock(p, PISTOL), None, "the lock went with the dropped weapon");
    eval(&mut g, "player.AddItem TestPistol 1\nplayer.EquipItem TestPistol 0");
    assert!(g.world.equip(p, RIFLE).is_ok(), "a pistol picked up again is not locked on");

    // A NoEquip lock goes once no unit is carried.
    eval(&mut g, "player.UnequipItem TestRifle 1");
    assert_eq!(g.world.equip_lock(p, RIFLE), Some(fnv_sim::world::EquipLock::NoEquip));
    g.world.remove_item(p, RIFLE, 1).unwrap();
    assert_eq!(g.world.equip_lock(p, RIFLE), None);

    // A save written before the fix, with a lock on an item the player no longer has.
    eval(&mut g, "player.EquipItem TestPistol 0");
    let mut snap: GameSnapshot = serde_json::from_str(&serde_json::to_string(&g.checked_snapshot().unwrap()).unwrap()).unwrap();
    let r = snap.sim.refs.get_mut(&p).unwrap();
    r.equip_locks.insert(RIFLE, fnv_sim::world::EquipLock::NoUnequip);
    r.equip_locks.insert(PISTOL, fnv_sim::world::EquipLock::NoUnequip);
    let world = World::restore(&f.forms, &f.refs, &snap.sim).unwrap();
    assert_eq!(world.equip_lock(p, RIFLE), None, "not carried: the lock is gone on load");
    assert_eq!(world.equip_lock(p, PISTOL), Some(fnv_sim::world::EquipLock::NoUnequip), "worn: the lock stays");
}
