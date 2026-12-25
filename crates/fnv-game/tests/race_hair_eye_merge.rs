//! Multi-plugin `RACE` `HNAM`/`ENAM` additive merging and playable hair/eye sharing
//! (`fnv_sim::race_merge` + `Tweaks::merge_race_hairs_and_eyes` /
//! `share_playable_hairs_and_eyes`), verified through `GetRaceHairs`, `GetRaceEyes`, and
//! `GenericGetForm` on a synthetic 3-plugin `LoadOrder`.

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const RACE_A: u32 = 0x0000_0810;
const RACE_B: u32 = 0x0000_0811;
const RACE_C: u32 = 0x0000_0812;
const HAIR_1: u32 = 0x0000_0820;
const HAIR_B: u32 = 0x0000_0821;
const HAIR_NPC: u32 = 0x0000_0822;
const HAIR_DEL: u32 = 0x0000_0823;
const EYE_1: u32 = 0x0000_0830;
const EYE_B: u32 = 0x0000_0831;
const EYE_NPC: u32 = 0x0000_0832;

const HAIR_2_LOCAL: u32 = 0x0100_0840;
const EYE_2_LOCAL: u32 = 0x0100_0850;
const HAIR_2: u32 = 0x0100_0840;
const EYE_2: u32 = 0x0100_0850;

const HAIR_3_LOCAL: u32 = 0x0100_0840;
const EYE_3_LOCAL: u32 = 0x0100_0850;
const HAIR_3: u32 = 0x0200_0840;
const EYE_3: u32 = 0x0200_0850;

fn tes4_with_masters(masters: &[&str]) -> Vec<u8> {
    let hedr = [1.34f32.to_le_bytes().as_slice(), &0i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
    let mut subs = vec![sub(b"HEDR", hedr)];
    for m in masters {
        subs.push(sub(b"MAST", z(m)));
        subs.push(sub(b"DATA", vec![0; 8]));
    }
    record(b"TES4", 0, 0, &subs)
}

fn race_rec(id: u32, edid: &str, playable: bool, hairs: &[u32], eyes: &[u32]) -> Vec<u8> {
    let data = [vec![0; 16], vec![0; 16], u32s(&[u32::from(playable)])].concat();
    record(
        b"RACE",
        0,
        id,
        &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"DATA", data), sub(b"HNAM", u32s(hairs)), sub(b"ENAM", u32s(eyes))],
    )
}

fn hair_rec(id: u32, edid: &str, flags: u8) -> Vec<u8> {
    record(b"HAIR", 0, id, &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"DATA", vec![flags])])
}

fn eye_rec(id: u32, edid: &str, flags: u8) -> Vec<u8> {
    record(b"EYES", 0, id, &[sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"DATA", vec![flags])])
}

fn build_plugins() -> Vec<Plugin> {
    let base = [
        tes4(),
        top(
            b"HAIR",
            &[
                hair_rec(HAIR_1, "Hair1", 1),
                hair_rec(HAIR_B, "HairB", 1),
                hair_rec(HAIR_NPC, "HairNpc", 0),
                hair_rec(HAIR_DEL, "HairDel", 1),
            ]
            .concat(),
        ),
        top(b"EYES", &[eye_rec(EYE_1, "Eye1", 1), eye_rec(EYE_B, "EyeB", 1), eye_rec(EYE_NPC, "EyeNpc", 0)].concat()),
        top(
            b"RACE",
            &[
                race_rec(RACE_A, "RaceA", true, &[HAIR_1, HAIR_DEL], &[EYE_1]),
                race_rec(RACE_B, "RaceB", true, &[HAIR_B], &[EYE_B]),
                race_rec(RACE_C, "RaceC", false, &[HAIR_NPC], &[EYE_NPC]),
            ]
            .concat(),
        ),
        top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))])),
    ]
    .concat();

    let mod1 = [
        tes4_with_masters(&["Base.esm"]),
        top(b"HAIR", &hair_rec(HAIR_2_LOCAL, "Hair2", 1)),
        top(b"EYES", &eye_rec(EYE_2_LOCAL, "Eye2", 1)),
        top(b"RACE", &race_rec(RACE_A, "RaceA", true, &[HAIR_1, HAIR_2_LOCAL], &[EYE_1, EYE_2_LOCAL])),
    ]
    .concat();

    let mod2 = [
        tes4_with_masters(&["Base.esm"]),
        top(b"HAIR", &[hair_rec(HAIR_3_LOCAL, "Hair3", 1), record(b"HAIR", 0x20, HAIR_DEL, &[sub(b"EDID", z("HairDel"))])].concat()),
        top(b"EYES", &eye_rec(EYE_3_LOCAL, "Eye3", 1)),
        top(b"RACE", &race_rec(RACE_A, "RaceA", true, &[HAIR_1, HAIR_3_LOCAL], &[EYE_1, EYE_3_LOCAL])),
    ]
    .concat();

    vec![
        Plugin::parse(&base, "Base.esm".into()).unwrap(),
        Plugin::parse(&mod1, "HairMod1.esp".into()).unwrap(),
        Plugin::parse(&mod2, "HairMod2.esp".into()).unwrap(),
    ]
}

fn query(g: &mut Game<'_>, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), Default::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn eval_array(g: &mut Game<'_>, expr: &str) -> Vec<u32> {
    let n = match query(g, &format!("SetFunctionValue (Ar_Size ({expr}))")) {
        XVal::Num(x) => x as usize,
        v => panic!("Ar_Size ({expr}): {v:?}"),
    };
    (0..n)
        .map(|i| match query(g, &format!("array_var a\nlet a := ({expr})\nSetFunctionValue a[{i}]")) {
            XVal::Ref(f) => f,
            v => panic!("({expr})[{i}]: {v:?}"),
        })
        .collect()
}

#[test]
fn get_race_hairs_and_eyes_respect_merge_and_playable_sharing_tweaks() {
    let plugins = build_plugins();
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let funcs: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let refs = RefTable::build(&lo, &schema);
    let forms = FormStore::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &funcs, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

    let ra = "RaceA";
    let rb = "RaceB";
    let rc = "RaceC";

    // 1. Default OFF: vanilla last-winner wins.
    assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {ra}")), vec![HAIR_1, HAIR_3]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceEyes {ra}")), vec![EYE_1, EYE_3]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {rb}")), vec![HAIR_B]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceEyes {rb}")), vec![EYE_B]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {rc}")), vec![HAIR_NPC]);

    // 2. Merge ON, Share OFF: Race A unions Base + Mod1 + Mod2 in deterministic order,
    // deduplicating Hair1/Eye1 and filtering deleted HairDel.
    g.tweaks.merge_race_hairs_and_eyes = true;
    assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {ra}")), vec![HAIR_1, HAIR_2, HAIR_3]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceEyes {ra}")), vec![EYE_1, EYE_2, EYE_3]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {rb}")), vec![HAIR_B]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceEyes {rb}")), vec![EYE_B]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {rc}")), vec![HAIR_NPC]);

    // 3. Merge ON + Share Playable ON: Playable Race B keeps its own HairB/EyeB first, then
    // receives all playable hairs/eyes (excluding non-playable and deleted); non-playable
    // Race C stays excluded.
    g.tweaks.share_playable_hairs_and_eyes = true;
    assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {rb}")), vec![HAIR_B, HAIR_1, HAIR_2, HAIR_3]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceEyes {rb}")), vec![EYE_B, EYE_1, EYE_2, EYE_3]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {rc}")), vec![HAIR_NPC]);
    assert_eq!(eval_array(&mut g, &format!("GetRaceEyes {rc}")), vec![EYE_NPC]);

    // Exact consistency with fnv_sim::race_merge (shared by fnv-actor).
    let merge = g.tweaks.race_hair_eye_merge();
    for (race, edid) in [(RACE_A, ra), (RACE_B, rb), (RACE_C, rc)] {
        let expected_h: Vec<u32> = g.data.race_hair_eye.hairs_for(FormId(race), merge).unwrap().into_iter().map(|f| f.0).collect();
        let expected_e: Vec<u32> = g.data.race_hair_eye.eyes_for(FormId(race), merge).unwrap().into_iter().map(|f| f.0).collect();
        assert_eq!(eval_array(&mut g, &format!("GetRaceHairs {edid}")), expected_h);
        assert_eq!(eval_array(&mut g, &format!("GetRaceEyes {edid}")), expected_e);
    }

    // 4. Runtime script edits (GenericDeleteForm / ClearRaceEyes) still override the merged base.
    query(&mut g, &format!("ClearRaceEyes {rb}"));
    assert!(eval_array(&mut g, &format!("GetRaceEyes {rb}")).is_empty());
}
