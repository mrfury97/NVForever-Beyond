//! ITR perk entry notifications through registered script handlers.
use crate::common::tes4;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::data::{EntryPointDef, PerkDef, PerkEffect, PerkEntry};
use fnv_game::game::{Game, GameConfig};
use fnv_game::perks::{ADD_VALUE, CALCULATE_WEAPON_DAMAGE, GET_MAX_CARRY_WEIGHT, HAS_JURY_RIGGING};
use fnv_game::GameData;
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const ACTOR: FormId = FormId::PLAYER_REF;
const PERK: FormId = FormId(0x860);
const WEAPON: FormId = FormId(0x861);

fn query(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), Default::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn fixture(point: u8, test: impl FnOnce(&mut Game)) {
    let plugins = [Plugin::parse(&tes4(), "EntryEvents.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, table, &json, &refs);
    data.weapon_skills.extend([(WEAPON, 41), (FormId(0x862), 41)]);
    data.weapon_anim_types.extend([(WEAPON, 5), (FormId(0x862), 5)]);
    let effect = PerkEffect::EntryPoint(EntryPointDef {
        point, function: ADD_VALUE, value: Some(3.0), conditions: Some(Vec::new()), ..Default::default()
    });
    data.perks.insert(PERK, PerkDef { entries: vec![PerkEntry { effect, ..Default::default() }], ..Default::default() });
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    test(&mut g);
}

#[test]
fn reports_evaluated_entries_with_the_context_form_or_zero() {
    fixture(CALCULATE_WEAPON_DAMAGE, |g| {
        query(g, r#"SetEventHandler "ITR:OnEntryPoint" (begin function {ref rPerk, int iEntry, ref rActor, ref rFilter}
    PlayerREF.NX_SetEVFo "EventPerk" rPerk
    PlayerREF.NX_SetEVFl "EventEntry" iEntry
    PlayerREF.NX_SetEVFo "EventActor" rActor
    PlayerREF.NX_SetEVFo "EventFilter" rFilter
    PlayerREF.NX_SetEVFl "EventCount" ((PlayerREF.NX_GetEVFl "EventCount") + 1)
    end)"#);
        let count = |g: &mut Game| query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "EventCount")"#);
        assert_eq!(g.entry_point_with(ACTOR, CALCULATE_WEAPON_DAMAGE, &[Some(WEAPON)], 5.0).0, 5.0);
        assert_eq!(count(g), XVal::Num(0.0));

        g.player.perks.insert(PERK, 1);
        assert_eq!(g.entry_point_with(ACTOR, CALCULATE_WEAPON_DAMAGE, &[Some(WEAPON)], 5.0).0, 8.0);
        assert_eq!(count(g), XVal::Num(1.0));
        for (key, expected) in [("EventPerk", PERK), ("EventActor", ACTOR), ("EventFilter", WEAPON)] {
            assert_eq!(query(g, &format!(r#"SetFunctionValue (PlayerREF.NX_GetEVFo "{key}")"#)), XVal::Ref(expected.0));
        }
        assert_eq!(query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "EventEntry")"#), XVal::Num(f64::from(CALCULATE_WEAPON_DAMAGE)));

        assert_eq!(g.entry_point(ACTOR, CALCULATE_WEAPON_DAMAGE, 5.0).0, 8.0);
        assert_eq!(count(g), XVal::Num(2.0));
        assert_eq!(query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFo "EventFilter")"#), XVal::Ref(0));
    });
}

#[test]
fn pip_boy_repair_list_reports_the_jury_rigging_decision() {
    fixture(HAS_JURY_RIGGING, |g| {
        let donor = FormId(0x862);
        query(g, r#"SetEventHandler "ITR:OnEntryPoint" (begin function {ref rPerk, int iEntry, ref rActor, ref rFilter}
PlayerREF.NX_SetEVFo "RepairFilter" rFilter
PlayerREF.NX_SetEVFl "RepairEntry" iEntry
PlayerREF.NX_SetEVFl "RepairCalls" ((PlayerREF.NX_GetEVFl "RepairCalls") + 1)
end)"#);
        let count = |g: &mut Game| query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "RepairCalls")"#);
        assert!(!g.player_repair_list(WEAPON, [donor]).contains(&donor));
        g.tick();
        assert_eq!(query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "RepairEntry")"#), XVal::Num(0.0));
        g.player.perks.insert(PERK, 1);
        assert!(g.player_repair_list(WEAPON, [donor]).contains(&donor));
        assert_eq!(count(g), XVal::Num(0.0));
        g.tick();
        assert_eq!(count(g), XVal::Num(1.0));
        g.tick();
        assert_eq!(count(g), XVal::Num(1.0));
        assert_eq!(query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "RepairEntry")"#), XVal::Num(f64::from(HAS_JURY_RIGGING)));
        assert_eq!(query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFo "RepairFilter")"#), XVal::Ref(WEAPON.0));
    });
}

#[test]
fn handler_requeries_the_same_entry_point_without_redispatch() {
    fixture(GET_MAX_CARRY_WEIGHT, |g| {
        g.player.perks.insert(PERK, 1);
        let baseline = query(g, "SetFunctionValue (PlayerREF.GetCalculatedMaxCarryWeight)");
        query(g, r#"SetEventHandler "ITR:OnEntryPoint" (begin function {ref rPerk, int iEntry, ref rActor, ref rFilter}
PlayerREF.NX_SetEVFl "EntryCalls" ((PlayerREF.NX_GetEVFl "EntryCalls") + 1)
if (PlayerREF.NX_GetEVFl "EntryCalls") == 1
    PlayerREF.NX_SetEVFl "NestedCarry" (PlayerREF.GetCalculatedMaxCarryWeight)
endif
end)"#);
        assert_eq!(query(g, "SetFunctionValue (PlayerREF.GetCalculatedMaxCarryWeight)"), baseline);
        assert_eq!(query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "NestedCarry")"#), baseline);
        assert_eq!(query(g, r#"SetFunctionValue (PlayerREF.NX_GetEVFl "EntryCalls")"#), XVal::Num(1.0));
    });
}
