//! Save-scoped persistence and transient controls for #3705.

use super::*;
use fnv_game::game::{GameSnapshot, TEMP_REF_BASE};
use fnv_save::{EngineSnapshot, SaveBody, SaveHeader, SaveKind};

fn restore<'a>(f: &'a Fixture, snap: &GameSnapshot) -> Game<'a> {
    Game::restore(
        &f.data,
        World::restore(&f.forms, &f.refs, &snap.sim).unwrap(),
        GameConfig { strict: true, ..GameConfig::default() },
        snap,
    ).unwrap()
}

fn round_trip(snap: GameSnapshot) -> GameSnapshot {
    let header = SaveHeader::new(SaveKind::Manual);
    let body = SaveBody::new(snap, EngineSnapshot::new());
    let bytes = fnv_save::encode(&header, &[], &serde_json::to_vec(&body).unwrap());
    let file = fnv_save::decode(std::path::Path::new("Persistence.nvfsave"), &bytes, true).unwrap();
    let decoded: SaveBody<GameSnapshot> = serde_json::from_slice(&file.body).unwrap();
    decoded.game
}

fn check_ref(g: &mut Game, name: &str, expected: f64) {
    for command in ["IsPersistent", "GetPermanent", "GetReferenceFlag 1024"] {
        let query = format!("{name}.{command}");
        assert_eq!(num(g, &query), expected, "{query}");
    }
}

fn runtime_ref_query(g: &mut Game, r: u32, body: &str) -> XVal {
    let ctx = RunCtx { self_ref: Some(FormId(r)), ..RunCtx::default() };
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), ctx).unwrap()
}

fn check_runtime_ref(g: &mut Game, r: u32, expected: f64) {
    for command in ["IsPersistent", "GetPermanent", "GetReferenceFlag 1024"] {
        let query = format!("SetFunctionValue ({command})");
        assert_eq!(runtime_ref_query(g, r, &query), XVal::Num(expected), "{command}");
    }
}

fn check_controls(g: &mut Game, enable_parent: u32, combat_disabled: f64) {
    assert_eq!(
        g.world.enable_parent(FormId(REF_TEMP)).map_or(0, |p| p.reference.0),
        enable_parent,
    );
    assert_eq!(num(g, "TestActorRef.GetCombatDisabled"), combat_disabled);
}

// Contested rule, docs/handoff/contested-rules.md (#7902): change it only with newer evidence there.
// contested-rule: set-persistent [observed: w4d_06_player_setpersistent_0] [hypothesis: the save keeps the change; the return value 0]
#[test]
fn explicit_set_and_clear_follow_the_save_across_loads() {
    let f = fixture();
    let mut live = game(&f);
    let older = live.snapshot();
    let before_count = persistent_ref_count(&mut live, &ConsoleCtx::default(), &[]).unwrap();

    q(&mut live, "TempCrateRef.SetPersistent 1\nPersistCrateRef.SetPersistent 0");
    q(&mut live, "TempCrateRef.SetEnableParent Player\nTestActorRef.SetCombatDisabled 1");
    q(&mut live, "TempCrateRef.SetReferenceFlag 64 1");
    check_controls(&mut live, FormId::PLAYER_REF.0, 1.0);
    let swapped = live.snapshot();

    // Turn off both to make the enumeration and count change as well.
    q(&mut live, "TempCrateRef.SetPersistent 0");
    let neither = live.snapshot();
    let reduced_count = persistent_ref_count(&mut live, &ConsoleCtx::default(), &[]).unwrap();
    assert_ne!(reduced_count, before_count);

    let mut same_run = restore(&f, &swapped);
    same_run.put_session(live.take_session());
    check_ref(&mut same_run, "TempCrateRef", 1.0);
    check_ref(&mut same_run, "PersistCrateRef", 0.0);
    assert_eq!(num(&mut same_run, "Ar_Size (GetFormRefs TestCrate)"), 1.0);
    assert_eq!(persistent_ref_count(&mut same_run, &ConsoleCtx::default(), &[]).unwrap(), before_count);
    assert_eq!(num(&mut same_run, "TempCrateRef.GetReferenceFlag 64"), 0.0);
    check_controls(&mut same_run, 0, 0.0);

    let mut earlier = restore(&f, &older);
    earlier.put_session(same_run.take_session());
    check_ref(&mut earlier, "TempCrateRef", 0.0);
    check_ref(&mut earlier, "PersistCrateRef", 1.0);
    assert_eq!(num(&mut earlier, "Ar_Size (GetFormRefs TestCrate)"), 1.0);

    drop((live, same_run, earlier));
    drop(f);
    let fresh = fixture();
    for (snap, temp, size, count) in [
        (swapped, 1.0, 1.0, before_count),
        (neither, 0.0, 0.0, reduced_count),
    ] {
        let mut cold = restore(&fresh, &round_trip(snap));
        check_ref(&mut cold, "TempCrateRef", temp);
        check_ref(&mut cold, "PersistCrateRef", 0.0);
        assert_eq!(num(&mut cold, "Ar_Size (GetFormRefs TestCrate)"), size);
        assert_eq!(persistent_ref_count(&mut cold, &ConsoleCtx::default(), &[]).unwrap(), count);
        check_controls(&mut cold, 0, 0.0);
    }
}

#[test]
fn a_legacy_save_without_overrides_reads_authored_persistence() {
    let f = fixture();
    let older = game(&f).snapshot();
    assert!(serde_json::to_value(&older).unwrap().get("persistent_overrides").is_none());
    let mut loaded = restore(&f, &round_trip(older));
    check_ref(&mut loaded, "TempCrateRef", 0.0);
    check_ref(&mut loaded, "PersistCrateRef", 1.0);
}

#[test]
fn all_reference_flag_writers_update_restored_persistence() {
    let f = fixture();
    let mut initial = game(&f);
    q(&mut initial, "TempCrateRef.SetPersistent 1");
    let mut loaded = restore(&f, &round_trip(initial.snapshot()));
    let both = prc(&mut loaded);
    check_ref(&mut loaded, "TempCrateRef", 1.0);

    for (write, on) in [
        ("TempCrateRef.SetReferenceFlag 1024 0", false),
        ("SetFormFlag TempCrateRef 1024 1", true),
        ("TempCrateRef.SetFlagsLow 64", false),
        ("TempCrateRef.SetFlagsLow 1088", true),
        ("TempCrateRef.SetFlagsHigh 1", true),
        ("SetFormFlag TempCrateRef 1024 0", false),
        ("TempCrateRef.SetReferenceFlag 1024 1", true),
    ] {
        q(&mut loaded, write);
        let expected = f64::from(u8::from(on));
        check_ref(&mut loaded, "TempCrateRef", expected);
        assert_eq!(num(&mut loaded, "Ar_Size (GetFormRefs TestCrate)"), 1.0 + expected, "{write}");
        assert_eq!(prc(&mut loaded), both - usize::from(!on), "{write}");
    }

    q(&mut loaded, "TempCrateRef.SetReferenceFlag 1024 0");
    let mut reloaded = restore(&f, &round_trip(loaded.snapshot()));
    check_ref(&mut reloaded, "TempCrateRef", 0.0);
    assert_eq!(num(&mut reloaded, "TempCrateRef.GetReferenceFlag 64"), 0.0);
    assert_eq!(prc(&mut reloaded), both - 1);
}

#[test]
fn saved_place_at_me_reference_counts_when_persistent() {
    let f = fixture();
    let mut live = game(&f);
    let baseline = prc(&mut live);
    let XVal::Ref(spawned) = q(&mut live, "ref made\nlet made := TempCrateRef.PlaceAtMe TestCrate 1\nmade.SetPersistent 1\nSetFunctionValue made") else {
        panic!("PlaceAtMe did not return a reference");
    };
    assert_eq!(prc(&mut live), baseline + 1);
    let mut loaded = restore(&f, &round_trip(live.snapshot()));
    check_runtime_ref(&mut loaded, spawned, 1.0);
    assert_eq!(num(&mut loaded, "Ar_Size (GetFormRefs TestCrate)"), 2.0);
    assert_eq!(prc(&mut loaded), baseline + 1);

    loaded.world.set_deleted(FormId(spawned), true).unwrap();
    assert_eq!(num(&mut loaded, "Ar_Size (GetFormRefs TestCrate)"), 1.0);
    assert_eq!(prc(&mut loaded), baseline);
}

#[test]
fn inventory_reference_persistence_is_live_only() {
    let f = fixture();
    let mut live = game(&f);
    q(&mut live, "Player.AddItem TestPistol 1");
    let inventory_ref = "array_var refs\nlet refs := Player.GetInvRefsForItem TestPistol\nSetFunctionValue refs[0]";
    let XVal::Ref(r) = q(&mut live, inventory_ref) else {
        panic!("GetInvRefsForItem did not return an inventory reference");
    };
    assert!(live.temp_item(FormId(r)).is_some());
    check_runtime_ref(&mut live, r, 0.0);
    runtime_ref_query(&mut live, r, "SetPersistent 1");
    check_runtime_ref(&mut live, r, 1.0);

    let saved = round_trip(live.snapshot());
    assert!(!saved.persistent_overrides.contains_key(&FormId(r)));
    let mut loaded = restore(&f, &saved);
    assert_eq!(q(&mut loaded, inventory_ref), XVal::Ref(r), "the inventory handle is reused");
    check_runtime_ref(&mut loaded, r, 0.0);
}

fn inventory_handle(g: &mut Game<'_>, item: &str) -> u32 {
    let query = format!(
        "array_var refs\nlet refs := Player.GetInvRefsForItem {item}\nSetFunctionValue refs[0]"
    );
    let XVal::Ref(id) = q(g, &query) else {
        panic!("{item} did not return an inventory reference");
    };
    id
}

#[test]
fn recycled_inventory_handles_start_without_persistence_or_raw_flags() {
    let f = fixture();
    for advance_frame in [Game::tick, |g: &mut Game<'_>| g.page_tick(1013)] {
        let mut g = game(&f);
        q(&mut g, "Player.AddItem TestPistol 1\nPlayer.AddItem TestRifle 1");
        let a = inventory_handle(&mut g, "TestPistol");
        assert_eq!(g.temp_item(FormId(a)), Some((FormId::PLAYER_REF, FormId(WEAP_PISTOL))));
        runtime_ref_query(&mut g, a, "SetReferenceFlag 1024 1\nSetReferenceFlag 64 1");
        check_runtime_ref(&mut g, a, 1.0);
        let raw_flag = "SetFunctionValue (GetReferenceFlag 64)";
        assert_eq!(runtime_ref_query(&mut g, a, raw_flag), XVal::Num(1.0));

        advance_frame(&mut g);
        assert_eq!(g.temp_item(FormId(a)), None);
        runtime_ref_query(&mut g, a, "SetReferenceFlag 1024 1\nSetReferenceFlag 64 1");
        assert_eq!(runtime_ref_query(&mut g, a, raw_flag), XVal::Num(0.0));
        check_runtime_ref(&mut g, a, 0.0);

        let b = inventory_handle(&mut g, "TestRifle");
        assert_eq!(a, b);
        assert_eq!(g.temp_item(FormId(b)), Some((FormId::PLAYER_REF, FormId(WEAP_RIFLE))));
        check_runtime_ref(&mut g, b, 0.0);
        assert_eq!(runtime_ref_query(&mut g, b, raw_flag), XVal::Num(0.0));
    }
}

#[test]
fn authored_fe_references_keep_flags_when_inventory_handles_skip_and_expire() {
    let base = 0x100_u32;
    let cell = 0x101_u32;
    let authored = [TEMP_REF_BASE, TEMP_REF_BASE + 2];
    let refs = authored.map(|id| {
        placed_ref(b"REFR", 0, id & 0x00FF_FFFF, &format!("FullOrderRef{id:X}"), base, [0.0; 3])
    }).concat();
    let cells = [
        record(b"CELL", 0, cell, &[sub(b"DATA", vec![1])]),
        group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 9, &refs)),
    ].concat();
    let last_plugin = [
        tes4(),
        top(b"STAT", &record(b"STAT", 0, base, &[sub(b"EDID", z("FullOrderBase"))])),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &cells))),
    ].concat();
    let mut plugins = vec![Plugin::parse(&plugin_bytes(), "NvseStubsBatch2.esm".into()).unwrap()];
    let empty = tes4();
    plugins.extend((1..254).map(|index| {
        Plugin::parse(&empty, format!("Empty{index}.esp")).unwrap()
    }));
    plugins.push(Plugin::parse(&last_plugin, "FullOrder.esp".into()).unwrap());
    let f = fixture_from_plugins(&plugins);

    for advance_frame in [Game::tick, |g: &mut Game<'_>| g.page_tick(1013)] {
        let mut g = game(&f);
        for id in authored {
            assert!(f.refs.get(FormId(id)).is_some(), "expected an authored reference at {id:X}");
            check_runtime_ref(&mut g, id, 0.0);
            runtime_ref_query(&mut g, id, "SetPersistent 1\nSetReferenceFlag 64 1");
        }

        q(&mut g, "Player.AddItem TestPistol 1\nPlayer.AddItem TestRifle 1");
        let pistol = inventory_handle(&mut g, "TestPistol");
        let rifle = inventory_handle(&mut g, "TestRifle");
        assert_eq!([pistol, rifle], [TEMP_REF_BASE + 1, TEMP_REF_BASE + 3]);
        advance_frame(&mut g);
        assert_eq!(g.temp_item(FormId(pistol)), None);
        assert_eq!(g.temp_item(FormId(rifle)), None);
        for id in authored {
            assert_eq!(g.temp_item(FormId(id)), None);
            check_runtime_ref(&mut g, id, 1.0);
            assert_eq!(
                runtime_ref_query(&mut g, id, "SetFunctionValue (GetReferenceFlag 64)"),
                XVal::Num(1.0)
            );
        }
    }
}

#[test]
fn set_flags_low_adopts_created_npc_bit_and_preserves_authored_group() {
    let f = fixture();
    let mut live = game(&f);
    let XVal::Ref(npc) = q(&mut live, "SetFunctionValue (TempCrateRef.PlaceAtMe TestActor 1)") else {
        panic!("PlaceAtMe did not return the created NPC");
    };
    assert_eq!(runtime_ref_query(&mut live, npc, "SetFunctionValue (GetReferenceFlag 1024)"), XVal::Num(1.0));
    assert_eq!(runtime_ref_query(&mut live, npc, "SetFunctionValue (IsPersistent)"), XVal::Num(0.0));
    runtime_ref_query(&mut live, npc, "SetFlagsLow 1024");
    check_runtime_ref(&mut live, npc, 1.0);

    q(&mut live, "PersistGroupOnlyRef.SetFlagsLow 64");
    assert_eq!(num(&mut live, "PersistGroupOnlyRef.IsPersistent"), 1.0);
    assert_eq!(num(&mut live, "PersistGroupOnlyRef.GetPermanent"), 1.0);
    assert_eq!(num(&mut live, "PersistGroupOnlyRef.GetReferenceFlag 1024"), 0.0);

    let snap = round_trip(live.snapshot());
    assert!(!snap.persistent_overrides.contains_key(&FormId(REF_PERSIST_GROUP_ONLY)));
    check_runtime_ref(&mut restore(&f, &snap), npc, 1.0);
}
