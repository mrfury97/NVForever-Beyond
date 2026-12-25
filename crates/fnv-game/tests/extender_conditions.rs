//! Independently authored CTDA records and live source-getter controls for #2388 and #2707.
//! Uses only existing public baseline APIs; no process-global roots or game assets.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{GameData, cond, functions::senses::Motion, game::{Game, GameConfig, RunCtx}};
use fnv_script::{FunctionTable, vm::{ArgValue, Value, XVal}};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const LOCAL_PERK: u32 = 0x800;
const PERK: u32 = 0x0100_0800;
const NPC_BASE: u32 = 0x803;
const NPC_REF: FormId = FormId(0x0100_0804);
const PLAYER_SWIMMING_CONDITION: u16 = 0x05A0;
const VANILLA_SWIMMING_CONDITION: u16 = 0x00B9;
const PERK_CONDITION: u16 = 0x05C3;
const SIGHTS_CONDITION: u16 = 0x177A;

struct Fixture { data: GameData, forms: FormStore, refs: RefTable }

fn fixture() -> Fixture {
    let leading = [tes4(), top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]))].concat();
    let perk = record(b"PERK", 0, LOCAL_PERK, &[sub(b"EDID", z("OwnedConditionPerk")), sub(b"DATA", vec![0, 1, 3, 1, 0])]);
    let weapon = |id, name: &str, flags1: u8, flags2: u32, mod1_effect: u32, mod3: Option<&str>| {
        let data = [&0i32.to_le_bytes()[..], &100i32.to_le_bytes(), &1.0f32.to_le_bytes(), &10i16.to_le_bytes(), &[1u8]].concat();
        let mut dnam = vec![0u8; 204];
        dnam[12] = flags1;
        dnam[56..60].copy_from_slice(&flags2.to_le_bytes());
        dnam[140..144].copy_from_slice(&mod1_effect.to_le_bytes());
        let mut fields = vec![sub(b"EDID", z(name)), sub(b"DATA", data), sub(b"DNAM", dnam)];
        if let Some(path) = mod3 {
            fields.push(sub(b"MOD3", z(path)));
        }
        record(b"WEAP", 0, id, &fields)
    };
    let npc = record(b"NPC_", 0, NPC_BASE, &[sub(b"EDID", z("OwnedSwimNpc"))]);
    let placed_npc = record(b"ACHR", 0, 0x804, &[sub(b"EDID", z("OwnedSwimNpcRef")), sub(b"NAME", NPC_BASE.to_le_bytes().to_vec())]);
    let cell = [record(b"CELL", 0, 0x805, &[sub(b"EDID", z("OwnedSwimCell")), sub(b"DATA", vec![1])]), group(0x805u32.to_le_bytes(), 6, &group(0x805u32.to_le_bytes(), 8, &placed_npc))].concat();
    let weapons = [
        weapon(0x801, "OwnedIronWeapon", 0, 0, 0, None),
        weapon(0x802, "OwnedScopedWeapon", 1 << 2, 0, 0, Some("Owned\\scope.nif")),
        weapon(0x806, "OwnedModScopedWeapon", 1 << 2, 1 << 13, 14, Some("Owned\\modscope.nif")),
    ]
    .concat();
    let owned = [tes4(), top(b"NPC_", &npc), top(b"PERK", &perk), top(b"WEAP", &weapons), top(b"CELL", &cell)].concat();
    let plugins = [Plugin::parse(&leading, "OwnedLeading.esm".into()).unwrap(), Plugin::parse(&owned, "OwnedConditions.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&functions).unwrap(), &json, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
}

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap()
}

fn source(g: &mut Game, call: &str) -> f64 {
    let XVal::Num(value) = q(g, &format!("SetFunctionValue ({call})")) else { panic!("a numeric source control is required") };
    value
}

fn condition(g: &Game, function: u16, raw_perk: u32) -> cond::Condition {
    // Real public CTDA parser, including a deliberately nonidentity plugin FormID map.
    cond::parse(&serde_json::json!({
        "type": 0, "function": function, "comparison_value_raw": 1.0f32.to_bits(),
        "parameter1_raw": raw_perk, "parameter2_raw": 0, "run_on": 0,
    }), &g.data.param_types, &|raw| (raw == LOCAL_PERK).then_some(PERK)).unwrap()
}

fn value(g: &mut Game, c: &cond::Condition) -> f64 {
    g.eval_conditions(std::slice::from_ref(c), Some(FormId::PLAYER_REF), None, "owned CTDA")[0].value
}

#[test]
fn perk_rank_ctda_tracks_source_rank_and_maps_its_perk_form() {
    let f = fixture();
    let mut g = game(&f);
    let c = condition(&g, PERK_CONDITION, LOCAL_PERK);
    assert_eq!(c.opcode(), 0x15C3);
    for rank in [0, 1, 2, 0] {
        if rank == 0 { q(&mut g, "PlayerREF.RemovePerk OwnedConditionPerk"); }
        else { q(&mut g, &format!("PlayerREF.SetPerkRank OwnedConditionPerk {rank}")); }
        let expected = source(&mut g, "PlayerREF.GetPerkRank OwnedConditionPerk");
        assert_eq!(expected, f64::from(rank), "owned source state must really change");
        assert_eq!(value(&mut g, &c), expected, "CTDA must follow actual rank {rank}");
        assert_eq!(g.conditions_pass(std::slice::from_ref(&c), Some(FormId::PLAYER_REF), None, "rank compare"), rank == 1);
    }
    assert!(matches!(c.params.as_slice(), [ArgValue::Value(Value::Ref(p))] if *p == PERK), "perk parameter must be mapped as a form, not left as a local integer");
    let null = condition(&g, PERK_CONDITION, 0);
    assert_eq!(value(&mut g, &null), 0.0, "the existing null-form condition rule stays ahead of dispatch");
    assert!(!g.events.iter().any(|e| matches!(e.kind, fnv_game::trace::EventKind::CallFailed { .. })), "valid source/CTDA and null control must not fail a call");
    assert_eq!(g.unhandled.get(&0x15C3), None);
    assert_eq!(source(&mut game(&f), "PlayerREF.GetPerkRank OwnedConditionPerk"), 0.0, "another game keeps no rank");
}

#[test]
fn iron_sights_ctda_tracks_aiming_and_weapon_state_without_unknown_fallback() {
    let f = fixture();
    let mut g = game(&f);
    let c = condition(&g, SIGHTS_CONDITION, 0);
    assert_eq!(c.opcode(), 0x277A);
    q(&mut g, "PlayerREF.AddItem OwnedIronWeapon 1\nPlayerREF.AddItem OwnedScopedWeapon 1");
    for (weapon, aiming, expected) in [(None, false, 0.0), (None, true, 0.0), (Some("OwnedIronWeapon"), false, 0.0), (Some("OwnedIronWeapon"), true, 1.0), (Some("OwnedScopedWeapon"), true, 0.0), (Some("OwnedIronWeapon"), true, 1.0)] {
        if let Some(weapon) = weapon { q(&mut g, &format!("PlayerREF.EquipItem {weapon}")); }
        g.jip2.told.aiming = aiming;
        assert_eq!(source(&mut g, "GetPCUsingIronSights"), expected, "owned source weapon/aim control");
        assert_eq!(value(&mut g, &c), expected, "CTDA weapon {weapon:?}, aiming {aiming}");
        assert_eq!(g.conditions_pass(std::slice::from_ref(&c), Some(FormId::PLAYER_REF), None, "sights compare"), expected == 1.0);
    }
    assert!(c.params.is_empty(), "the no-argument condition must not decode phantom form parameters");
    assert_eq!(g.unhandled.get(&0x277A), None);
    let unknown = condition(&g, 0x6FFF, 0);
    assert_eq!(value(&mut g, &unknown), 0.0);
    assert_eq!(g.unhandled.get(&0x7FFF), Some(&1), "unrelated unknown opcode still follows the old dispatcher");
}

#[test]
fn player_swimming_ctda_tracks_player_motion_and_preserves_vanilla_is_swimming() {
    let f = fixture();
    let mut g = game(&f);
    let c = condition(&g, PLAYER_SWIMMING_CONDITION, 0);
    assert_eq!(c.opcode(), 0x15A0);
    assert!(c.params.is_empty(), "parameterless IsPlayerSwimming condition must not decode phantom numeric parameters");

    let vanilla = condition(&g, VANILLA_SWIMMING_CONDITION, 0);
    assert_eq!(vanilla.opcode(), 0x10B9);

    for swimming in [false, true, false] {
        g.set_motion(FormId::PLAYER_REF, Motion { swimming, ..Motion::default() });
        let expected = f64::from(u8::from(swimming));
        assert_eq!(source(&mut g, "IsPlayerSwimming"), expected, "named source getter must follow player swimming={swimming}");
        assert_eq!(value(&mut g, &c), expected, "CTDA 0x05A0 must follow player swimming={swimming}");
        assert_eq!(g.conditions_pass(std::slice::from_ref(&c), Some(FormId::PLAYER_REF), None, "player swimming compare"), swimming);
        // Vanilla IsSwimming still returns 0 for the player regardless of Motion.swimming.
        assert_eq!(value(&mut g, &vanilla), 0.0, "vanilla IsSwimming must still return 0 on the player");
    }

    // Vanilla IsSwimming continues to follow NPC motion while IsPlayerSwimming reads the player.
    g.set_motion(NPC_REF, Motion { swimming: true, ..Motion::default() });
    assert_eq!(g.eval_conditions(std::slice::from_ref(&vanilla), Some(NPC_REF), None, "npc swimming")[0].value, 1.0);
    assert_eq!(g.eval_conditions(std::slice::from_ref(&c), Some(NPC_REF), None, "player swimming on npc")[0].value, 0.0);

    assert_eq!(g.unhandled.get(&0x15A0), None, "0x15A0 must not hit the unhandled opcode table");
    assert!(!g.events.iter().any(|e| matches!(e.kind, fnv_game::trace::EventKind::CallFailed { .. })), "valid IsPlayerSwimming CTDA must not record CallFailed");

    let mut fresh = game(&f);
    assert_eq!(value(&mut fresh, &c), 0.0, "a fresh Game starts with player not swimming");
    let unknown = condition(&fresh, 0x6FFE, 0);
    assert_eq!(value(&mut fresh, &unknown), 0.0);
    assert_eq!(fresh.unhandled.get(&0x7FFE), Some(&1), "unrelated unknown condition opcode stays unhandled");
}

#[test]
fn get_pc_using_scope_and_iron_sights_honor_effective_flags_mods_and_overrides() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "PlayerREF.AddItem OwnedIronWeapon 1\nPlayerREF.AddItem OwnedScopedWeapon 1\nPlayerREF.AddItem OwnedModScopedWeapon 1");
    g.jip2.told.aiming = true;

    // 1. Vanilla non-scoped pistol: iron sights active, scope inactive.
    q(&mut g, "PlayerREF.EquipItem OwnedIronWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (0.0, 1.0));

    // 2. Natively scoped rifle (HasScope=1, ScopeFromMod=0, MOD3 non-empty): scope active.
    q(&mut g, "PlayerREF.EquipItem OwnedScopedWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (1.0, 0.0));
    assert_eq!(source(&mut g, "PlayerREF.IsEquippedWeaponScoped"), 1.0);

    // 3. Unmodded ScopeFromMod weapon (e.g. 5.56mm Pistol GRA: MOD3 present, HasScope=1,
    //    ScopeFromMod=1, no Increase Zoom mod attached) -> NOT scoped, iron sights active!
    q(&mut g, "PlayerREF.EquipItem OwnedModScopedWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (0.0, 1.0));
    assert_eq!(source(&mut g, "PlayerREF.IsEquippedWeaponScoped"), 0.0);

    // 4. Same weapon WITH Increase Zoom mod (slot 1 -> bit 0) attached -> scope active!
    q(&mut g, "PlayerREF.SetEquippedWeaponModFlags 1");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (1.0, 0.0));
    assert_eq!(source(&mut g, "PlayerREF.IsEquippedWeaponScoped"), 2.0);

    // Removing the zoom mod returns to iron sights.
    q(&mut g, "PlayerREF.SetEquippedWeaponModFlags 0");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (0.0, 1.0));

    // 5. Runtime SetWeaponFlags2 0 clears ScopeFromMod -> scope becomes active immediately.
    q(&mut g, "SetWeaponFlags2 0 OwnedModScopedWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (1.0, 0.0));
    // Re-enabling ScopeFromMod (1 << 13 = 8192) restores iron sights while unmodded.
    q(&mut g, "SetWeaponFlags2 8192 OwnedModScopedWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (0.0, 1.0));

    // 6. Runtime SetWeaponFlag 2 0/1 and RemoveScopeModelPath/SetScopeModelPath overrides.
    q(&mut g, "PlayerREF.EquipItem OwnedScopedWeapon");
    q(&mut g, "SetWeaponFlag 2 0 OwnedScopedWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (0.0, 1.0));
    q(&mut g, "SetWeaponFlag 2 1 OwnedScopedWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (1.0, 0.0));

    // Removing MOD3 while keeping HasScope=1: GetPCUsingIronSights=1 while
    // IsEquippedWeaponScoped stays 1, then SetScopeModelPath re-enters scope.
    q(&mut g, "RemoveScopeModelPath OwnedScopedWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (0.0, 1.0));
    assert_eq!(source(&mut g, "PlayerREF.IsEquippedWeaponScoped"), 1.0);
    q(&mut g, "SetScopeModelPath \"Owned\\empty_scope.nif\" OwnedScopedWeapon");
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (1.0, 0.0));

    // Not aiming always returns (0, 0).
    g.jip2.told.aiming = false;
    assert_eq!((source(&mut g, "GetPCUsingScope"), source(&mut g, "GetPCUsingIronSights")), (0.0, 0.0));
}
