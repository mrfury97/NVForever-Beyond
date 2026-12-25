use super::*;
use fnv_game::data::GameData;
use fnv_game::game::{Game, GameConfig};
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};

fn empty_game() -> (GameData, FormStore, RefTable) {
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    (data, forms, refs)
}

#[test]
fn discovery_distinguishes_setters_aliases_and_literal_text() {
    let (data, forms, refs) = empty_game();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

    // Field setters need a value, even through a forwarding dispatcher or a compiler alias.
    for (name, owner) in [
        ("SetWeight", OWNER_CALL),
        ("setBASEitemValue", OWNER_CALL),
        ("SetWeaponIsAutomatic", OWNER_CALL),
        ("SetArmorARAlt", "nvse_anh"),
        ("SetValue", OWNER_SCRIPT),
        ("SetAmmo", OWNER_SCRIPT),
    ] {
        assert_eq!(probe_handler(&mut g, name).owner(), Some(owner), "{name}");
    }
    let op = fnv_game::command_opcodes::opcode_of("SetWeight").unwrap();
    assert!(reaches_handler(&mut g, &data.table, u16::try_from(op).unwrap()));

    // A bare word that compiles as a string has no script handler. Direct dispatch
    // still takes precedence for the two message-time spellings.
    for name in ["GetFOSEVersion", "GetFOSERevision", "GetFOSEBeta", "SetUnknownFieldXYZ", "UnknownCommandXYZ"] {
        assert_eq!(probe_handler(&mut g, name).owner(), None, "{name}");
    }
    for name in ["GetMessageDisplayTime", "GetMDT"] {
        assert_eq!(probe_handler(&mut g, name).owner(), Some("nvse_lutana"), "{name}");
    }
    assert_eq!(probe_handler(&mut g, "While").owner(), Some(OWNER_SCRIPT));
}

#[test]
fn dispatch_cache_hits_and_preserves_precedence_and_unknown_miss() {
    let (data, forms, refs) = empty_game();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig::default());
    let ctx = RunCtx::default();

    // Early slot (disablehardcoretracking) resolves cold and warm.
    assert!(!g.player.hardcore_was_off);
    let first = call(&mut g, &ctx, "disablehardcoretracking", None, &[]);
    assert!(matches!(first, Some(Ok(XVal::Num(n))) if n == 0.0));
    assert!(g.player.hardcore_was_off);

    // A base-game function the extender registry does not list (#7895) is found by the
    // walk and cached to its dispatcher.
    assert!(registered_dispatcher("disablehardcoretracking").is_none());
    let cached_idx = NVSE_DISPATCH_CACHE.with(|c| c.borrow().get("disablehardcoretracking").copied());
    assert_eq!(cached_idx.map(|i| NVSE_DISPATCHERS[i].0), Some("hardcore_tracking"), "resolved function must populate dispatch cache");
    let second = call(&mut g, &ctx, "disablehardcoretracking", None, &[]);
    assert!(matches!(second, Some(Ok(XVal::Num(n))) if n == 0.0));

    // Tail module (ui_functions::call -> getuifloat) resolves identically cold and cached.
    let ui_args = [XVal::Str("HUDMainMenu\\missing\\x".into())];
    let r1 = call(&mut g, &ctx, "getuifloat", None, &ui_args);
    let r2 = call(&mut g, &ctx, "getuifloat", None, &ui_args);
    assert_eq!(r1, r2);
    // A registered extender function goes straight to its dispatcher, not cached (#7895).
    assert_eq!(registered_dispatcher("getuifloat").map(|i| NVSE_DISPATCHERS[i].0), Some("ui_functions"));
    assert!(!NVSE_DISPATCH_CACHE.with(|c| c.borrow().contains_key("getuifloat")));

    // enablekey clears ITR key_masks both cold and warm.
    g.other.itr.key_masks.insert(42, std::collections::BTreeSet::from([1]));
    let _ = call(&mut g, &ctx, "enablekey", None, &[XVal::Num(42.0)]);
    assert!(!g.other.itr.key_masks.contains_key(&42));
    g.other.itr.key_masks.insert(42, std::collections::BTreeSet::from([1]));
    let _ = call(&mut g, &ctx, "enablekey", None, &[XVal::Num(42.0)]);
    assert!(!g.other.itr.key_masks.contains_key(&42));

    // Unknown function returns None and is never cached.
    assert!(call(&mut g, &ctx, "not_a_real_nvse_fn_xyz", None, &[]).is_none());
    assert!(!NVSE_DISPATCH_CACHE.with(|c| c.borrow().contains_key("not_a_real_nvse_fn_xyz")));
}

/// `call` skips the dispatchers for [`OWN_NAMES`]; that is only the same answer while no
/// dispatcher takes one of them, whatever its arguments look like.
#[test]
fn own_names_are_taken_by_no_dispatcher() {
    let (data, forms, refs) = empty_game();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig::default());
    let ctx = RunCtx::default();
    let shapes: [&[XVal]; 4] = [
        &[],
        &[XVal::Str("someVar".into())],
        &[XVal::Num(2.0)],
        &[XVal::Str("someVar".into()), XVal::Num(1.0), XVal::Ref(FormId::PLAYER_REF.0)],
    ];
    for name in OWN_NAMES {
        for args in shapes {
            for (idx, (_, dispatch)) in NVSE_DISPATCHERS.iter().enumerate() {
                let on = Some(FormId::PLAYER_REF);
                assert!(dispatch(&mut g, &ctx, name, on, on, args).is_none(), "dispatcher {idx} takes {name}: drop it from OWN_NAMES");
            }
        }
        // `call` still answers each of them.
        assert!(call(&mut g, &ctx, name, Some(FormId::PLAYER_REF), &[]).is_some(), "{name}");
        assert!(!NVSE_DISPATCH_CACHE.with(|c| c.borrow().contains_key(name)), "{name} cached to a dispatcher");
    }
}

mod fast_getters {
    use super::super::*;
    use fnv_game::common::{record, sub, tes4, top, z};
    use fnv_game::data::GameData;
    use fnv_game::game::{Game, GameConfig};
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    const HAT: u32 = 0x8A0;
    const SUIT: u32 = 0x8A1;
    const CAPS: u32 = 0x8A2;

    /// An ARMO whose BMDT biped flags are `slots` (general flags 0).
    fn armor(id: u32, slots: u32) -> Vec<u8> {
        let mut bmdt = vec![0u8; 8];
        bmdt[0..4].copy_from_slice(&slots.to_le_bytes());
        record(b"ARMO", 0, id, &[sub(b"BMDT", bmdt)])
    }

    fn fixture() -> (GameData, FormStore, RefTable) {
        let bytes = [
            tes4(),
            top(b"NPC_", &record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))])),
            // Slot 10 (hat) and slot 2 (upper body).
            top(b"ARMO", &[armor(HAT, 1 << 10), armor(SUIT, 1 << 2)].concat()),
            top(b"MISC", &record(b"MISC", 0, CAPS, &[sub(b"EDID", z("FastCaps")), sub(b"MODL", z(r"Clutter\Junk\NukaColaCap.NIF"))])),
        ]
        .concat();
        let plugins = [Plugin::parse(&bytes, "FastGetters.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
        (data, forms, refs)
    }

    fn equipped(g: &mut Game, slot: f64) -> XVal {
        call(g, &RunCtx::default(), "getequippedobject", Some(FormId::PLAYER_REF), &[XVal::Num(slot)]).unwrap().unwrap()
    }

    /// GetEquippedObject reads each worn item's biped flags through `field_override` (no
    /// allocation) and skips the dispatchers: the record's slots, then a setter's, then a
    /// generic override for the same key, the same as the lookup by `format!` gave.
    #[test]
    fn get_equipped_object_follows_the_record_and_slot_setters() {
        let (data, forms, refs) = fixture();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let player = FormId::PLAYER_REF;
        for item in [HAT, SUIT] {
            g.world.add_item(player, FormId(item), 1).unwrap();
            g.world.equip(player, FormId(item)).unwrap();
        }
        // No override at all: the map is empty and the records answer.
        assert!(g.field_overrides.is_empty());
        assert_eq!(equipped(&mut g, 10.0), XVal::Ref(HAT));
        assert_eq!(equipped(&mut g, 2.0), XVal::Ref(SUIT));
        assert_eq!(equipped(&mut g, 0.0), XVal::Ref(0));
        // Slots outside 0–31 match nothing.
        for slot in [-1.0, 32.0, 63.0, 1000.0] {
            assert_eq!(equipped(&mut g, slot), XVal::Ref(0), "slot {slot}");
        }
        // SetEquipmentSlotsMask moves the hat to slot 0 (Head): read back at once.
        let r = call(&mut g, &RunCtx::default(), "setequipmentslotsmask", None, &[XVal::Num(1.0), XVal::Ref(HAT)]).unwrap().unwrap();
        assert_eq!(r, XVal::Num(0.0));
        assert_eq!(equipped(&mut g, 0.0), XVal::Ref(HAT));
        assert_eq!(equipped(&mut g, 10.0), XVal::Ref(0));
        // Unrelated overrides in the map leave the suit's record slots readable.
        assert_eq!(equipped(&mut g, 2.0), XVal::Ref(SUIT));
        // The armour setter used by the extender families, and a raw override.
        g.set_armo_slots(FormId(SUIT), 1 << 3);
        assert_eq!(equipped(&mut g, 2.0), XVal::Ref(0));
        assert_eq!(equipped(&mut g, 3.0), XVal::Ref(SUIT));
        g.field_overrides.insert((FormId(SUIT), "BMDT/biped_flags".into()), XVal::Num(f64::from(1u32 << 31)));
        assert_eq!(equipped(&mut g, 31.0), XVal::Ref(SUIT));
        assert_eq!(equipped(&mut g, 3.0), XVal::Ref(0));
        // A key of another field of the same form is not this one.
        g.field_overrides.insert((FormId(HAT), "BMDT/general_flags".into()), XVal::Num(4.0));
        assert_eq!(equipped(&mut g, 0.0), XVal::Ref(HAT));
        assert_eq!(equipped(&mut g, 2.0), XVal::Ref(0));
    }

    /// GetModelPath (two `field` reads, MODL whole then `model`) reads the record, then
    /// SetModelPath's path, and other overrides do not disturb either.
    #[test]
    fn get_model_path_reads_the_record_then_the_setter() {
        let (data, forms, refs) = fixture();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let ctx = RunCtx::default();
        let model = |g: &mut Game| call(g, &RunCtx::default(), "getmodelpath", None, &[XVal::Ref(CAPS)]).unwrap().unwrap();
        assert_eq!(model(&mut g), XVal::Str(r"Clutter\Junk\NukaColaCap.NIF".into()));
        g.field_overrides.insert((FormId(CAPS), "DATA/value".into()), XVal::Num(3.0));
        assert_eq!(model(&mut g), XVal::Str(r"Clutter\Junk\NukaColaCap.NIF".into()));
        call(&mut g, &ctx, "setmodelpath", None, &[XVal::Str("fast_m1.nif".into()), XVal::Ref(CAPS)]).unwrap().unwrap();
        assert_eq!(model(&mut g), XVal::Str("fast_m1.nif".into()));
        assert_eq!(model(&mut g), XVal::Str("fast_m1.nif".into()));
    }
}
