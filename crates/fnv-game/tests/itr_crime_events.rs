//! ITR casino ban and crime notifications on a synthetic plugin.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::casino::add_earnings;
use fnv_game::detection::{Band, Detection};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const PLAYER: FormId = FormId::PLAYER_REF;
const CASINO: FormId = FormId(0x800);
const OWNER: FormId = FormId(0x801);
const ITEM: FormId = FormId(0x802);
const CONTAINER: FormId = FormId(0x830);
const OWNED: FormId = FormId(0x831);
const UNOWNED: FormId = FormId(0x832);
const FIRST: FormId = FormId(0x833);
const SECOND: FormId = FormId(0x834);

fn with_game(test: impl FnOnce(&mut Game)) {
    let placed = |sig: &[u8; 4], id: FormId, base: FormId, name: &str, owned: bool| {
        let mut subs = vec![sub(b"EDID", z(name)), sub(b"NAME", u32s(&[base.0])), sub(b"DATA", vec![0; 24])];
        if owned {
            subs.push(sub(b"XOWN", u32s(&[OWNER.0])));
        }
        record(sig, 0, id.0, &subs)
    };
    let refs = [
        placed(b"REFR", CONTAINER, FormId(0x803), "OwnedBox", true),
        placed(b"REFR", OWNED, ITEM, "OwnedItem", true),
        placed(b"REFR", UNOWNED, ITEM, "UnownedItem", false),
        placed(b"ACHR", FIRST, OWNER, "FirstWitness", false),
        placed(b"ACHR", SECOND, OWNER, "SecondWitness", false),
    ].concat();
    let cell_id = FormId(0x200);
    let cell = record(b"CELL", 0, cell_id.0, &[sub(b"DATA", vec![1])]);
    let children = group(cell_id.0.to_le_bytes(), 6, &group(cell_id.0.to_le_bytes(), 9, &refs));
    let cells = group([0; 4], 2, &group([0; 4], 3, &[cell, children].concat()));
    let npc = [
        record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]),
        record(b"NPC_", 0, OWNER.0, &[sub(b"EDID", z("Owner"))]),
    ].concat();
    let casino = record(b"CSNO", 0, CASINO.0, &[sub(b"EDID", z("TestCasino")), sub(b"DATA", [vec![0; 40], u32s(&[100, 0, 0, 0])].concat())]);
    let bytes = [
        tes4(), top(b"NPC_", &npc), top(b"CELL", &cells), top(b"CSNO", &casino),
        top(b"CONT", &record(b"CONT", 0, 0x803, &[sub(b"EDID", z("Box"))])),
        top(b"MISC", &record(b"MISC", 0, ITEM.0, &[sub(b"EDID", z("Trinket"))])),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "CrimeEvents.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let table = FunctionTable::load(&functions).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &json, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.player_entered(Some(cell_id));
    test(&mut g);
}

fn query(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), Default::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn value(g: &mut Game, expr: &str) -> XVal {
    query(g, &format!("SetFunctionValue ({expr})"))
}

#[test]
fn casino_ban_fires_on_transitions_after_the_round_or_setter() {
    with_game(|g| {
        query(g, r#"SetEventHandler "ITR:OnCasinoBan" (begin function {ref rCasino}
PlayerREF.NX_SetEVFo "Casino" rCasino
PlayerREF.NX_SetEVFl "Bans" ((PlayerREF.NX_GetEVFl "Bans") + 1)
end)"#);
        let count = |g: &mut Game| value(g, r#"PlayerREF.NX_GetEVFl "Bans""#);
        add_earnings(g, CASINO, 99, 100);
        g.tick();
        assert_eq!(count(g), XVal::Num(0.0));
        add_earnings(g, CASINO, 1, 100);
        assert_eq!(count(g), XVal::Num(0.0));
        g.tick();
        assert_eq!(count(g), XVal::Num(1.0));
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFo "Casino""#), XVal::Ref(CASINO.0));
        add_earnings(g, CASINO, 5, 100);
        g.tick();
        assert_eq!(count(g), XVal::Num(1.0));
        query(g, "SetCasinoBan TestCasino 0\nSetCasinoBan TestCasino 1");
        g.tick();
        assert_eq!(count(g), XVal::Num(2.0));
    });
}

#[test]
fn only_committed_inventory_thefts_report_loose_and_container_targets() {
    with_game(|g| {
        query(g, r#"SetEventHandler "ITR:OnSteal" (begin function {ref rThief, ref rTarget, ref rItem, ref rOwner, int iQty}
PlayerREF.NX_SetEVFo "Thief" rThief
PlayerREF.NX_SetEVFo "Target" rTarget
PlayerREF.NX_SetEVFo "Item" rItem
PlayerREF.NX_SetEVFo "Owner" rOwner
PlayerREF.NX_SetEVFl "Qty" iQty
end)"#);
        assert!(g.player_stole(Some(OWNED), None, ITEM, 1));
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFl "Qty""#), XVal::Num(0.0));
        g.world.add_item(PLAYER, ITEM, 1).unwrap();
        assert!(!g.player_transferred_theft(Some(UNOWNED), None, ITEM, 1));
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFl "Qty""#), XVal::Num(0.0));
        g.world.add_item(PLAYER, ITEM, 2).unwrap();
        assert!(g.player_transferred_theft(Some(OWNED), None, ITEM, 2));
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFo "Target""#), XVal::Ref(0));
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFl "Qty""#), XVal::Num(2.0));
        g.world.add_item(PLAYER, ITEM, 3).unwrap();
        assert!(g.player_transferred_theft(None, Some(CONTAINER), ITEM, 3));
        for (key, form) in [("Thief", PLAYER), ("Target", CONTAINER), ("Item", ITEM), ("Owner", OWNER)] {
            assert_eq!(value(g, &format!(r#"PlayerREF.NX_GetEVFo "{key}""#)), XVal::Ref(form.0));
        }
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFl "Qty""#), XVal::Num(3.0));
    });
}

#[test]
fn witnessed_theft_reports_each_detector_and_skips_unseen_theft() {
    with_game(|g| {
        query(g, r#"SetEventHandler "ITR:OnWitnessed" (begin function {ref rWitness, ref rPerpetrator, int iCrime, ref rVictim, int iDetection}
rWitness.NX_SetEVFo "Witness" rWitness
rWitness.NX_SetEVFo "Perpetrator" rPerpetrator
rWitness.NX_SetEVFl "Detection" iDetection
rWitness.NX_SetEVFo "Victim" rVictim
rWitness.NX_SetEVFl "Type" (iCrime + 1)
rWitness.NX_SetEVFl "Count" ((rWitness.NX_GetEVFl "Count") + 1)
end)"#);
        let count_a = |g: &mut Game| value(g, r#"FirstWitness.NX_GetEVFl "Count""#);
        let count_b = |g: &mut Game| value(g, r#"SecondWitness.NX_GetEVFl "Count""#);
        for (witness, first, second) in [(None, 0.0, 0.0), (Some(FIRST), 1.0, 0.0), (Some(SECOND), 2.0, 1.0)] {
            if let Some(w) = witness {
                g.detection.pairs.insert((w, PLAYER), (Detection { band: Band::Detected, value: if w == FIRST { 61.75 } else { 84.25 }, ..Default::default() }, g.time));
            }
            assert!(g.player_stole(Some(OWNED), None, ITEM, 1));
            assert_eq!(count_a(g), XVal::Num(first));
            assert_eq!(count_b(g), XVal::Num(second));
        }
        for (w, witness, detection) in [("FirstWitness", FIRST, 61.0), ("SecondWitness", SECOND, 84.0)] {
            assert_eq!(value(g, &format!(r#"{w}.NX_GetEVFo "Witness""#)), XVal::Ref(witness.0));
            assert_eq!(value(g, &format!(r#"{w}.NX_GetEVFl "Detection""#)), XVal::Num(detection));
            assert_eq!(value(g, &format!(r#"{w}.NX_GetEVFo "Perpetrator""#)), XVal::Ref(PLAYER.0));
            assert_eq!(value(g, &format!(r#"{w}.NX_GetEVFo "Victim""#)), XVal::Ref(OWNER.0));
            assert_eq!(value(g, &format!(r#"{w}.NX_GetEVFl "Type""#)), XVal::Num(1.0));
        }
    });
}

#[test]
fn scripted_alarm_does_not_emit_a_steal_event() {
    with_game(|g| {
        query(g, r#"SetEventHandler "ITR:OnSteal" (begin function {ref rThief, ref rTarget, ref rItem, ref rOwner, int iQty}
PlayerREF.NX_SetEVFl "StealCalls" ((PlayerREF.NX_GetEVFl "StealCalls") + 1)
if (PlayerREF.NX_GetEVFl "StealCalls") == 1
    SendStealingAlarm OwnedItem
endif
end)"#);
        query(g, "SendStealingAlarm OwnedItem");
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFl "StealCalls""#), XVal::Num(0.0));
        g.world.add_item(PLAYER, ITEM, 1).unwrap();
        assert!(g.player_transferred_theft(Some(OWNED), None, ITEM, 1));
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFl "StealCalls""#), XVal::Num(1.0));
        assert_eq!(g.player.crime_counts[&OWNER][0], 3);
    });
}

#[test]
fn stealing_alarm_inside_witness_handler_does_not_repeat_crime_accounting() {
    with_game(|g| {
        g.detection.pairs.insert((FIRST, PLAYER), (Detection { band: Band::Detected, value: 70.0, ..Default::default() }, g.time));
        query(g, r#"SetEventHandler "ITR:OnWitnessed" (begin function {}
PlayerREF.NX_SetEVFl "WitnessCalls" ((PlayerREF.NX_GetEVFl "WitnessCalls") + 1)
if (PlayerREF.NX_GetEVFl "WitnessCalls") == 1
    SendStealingAlarm OwnedItem
endif
end)"#);
        query(g, "SendStealingAlarm OwnedItem");
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFl "WitnessCalls""#), XVal::Num(1.0));
        assert_eq!(g.player.crime_counts[&FIRST][0], 1);
        query(g, "SendStealingAlarm OwnedItem");
        assert_eq!(value(g, r#"PlayerREF.NX_GetEVFl "WitnessCalls""#), XVal::Num(2.0));
        assert_eq!(g.player.crime_counts[&FIRST][0], 2);
    });
}

#[test]
fn hostile_trespass_witnesses_have_independent_three_second_cooldowns() {
    with_game(|g| {
        query(g, r#"SetEventHandler "ITR:OnWitnessed" (begin function {ref witness, ref perpetrator, int crimeType}
if crimeType == 2
    witness.NX_SetEVFl "TrespassCalls" ((witness.NX_GetEVFl "TrespassCalls") + 1)
endif
end)"#);
        g.player.crime_enemies.extend([FIRST, SECOND]);
        let first = |g: &mut Game| value(g, r#"FirstWitness.NX_GetEVFl "TrespassCalls""#);
        let second = |g: &mut Game| value(g, r#"SecondWitness.NX_GetEVFl "TrespassCalls""#);
        for (elapsed, seen, expected) in [
            (0.0, &[FIRST][..], (1.0, 0.0)),
            (2.99, &[FIRST, SECOND], (1.0, 1.0)),
            (3.0, &[FIRST, SECOND], (2.0, 1.0)),
        ] {
            g.time = elapsed;
            g.detection.pairs.clear();
            for &witness in seen {
                g.detection.pairs.insert((witness, PLAYER), (Detection { band: Band::Detected, value: 70.0, ..Default::default() }, g.time));
            }
            query(g, "OwnedBox.SendTrespassAlarmAlt");
            assert_eq!((first(g), second(g)), (XVal::Num(expected.0), XVal::Num(expected.1)));
        }
    });
}
