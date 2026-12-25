//! Which radios are on across a save (#8284; docs/spec-notes/radio.md §4), on a synthetic
//! plugin: a receiver whose script switches it on once in its life, one without a script,
//! and an activator that is no radio.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{ActMode, Game, GameConfig, GameSnapshot};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const STATION: u32 = 0x300;
const STARTS_ON: u32 = 0x301;
const BY_HAND: u32 = 0x302;
const BUTTON: u32 = 0x303;
const START_ON_SCRIPT: u32 = 0x310;
const GLOBAL: u32 = 0x800;
/// The radio that starts on, one switched by hand, and a button.
const ON_REF: FormId = FormId(0x400);
const HAND_REF: FormId = FormId(0x401);
const BUTTON_REF: FormId = FormId(0x402);
const P: FormId = FormId::PLAYER_REF;
const ACTIVATE: u16 = 0x100D;
const ON_ACTIVATE: u16 = 0x02;
const ON_LOAD: u16 = 0x15;

fn placed(id: FormId, base: u32) -> Vec<u8> {
    let data = [100f32, 200.0, 10.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"REFR", 0, id.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn acti(fid: u32, edid: &str, extra: &[Subrecord]) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"MODL", z("Clutter\\Test.nif"))];
    subs.extend_from_slice(extra);
    record(b"ACTI", 0, fid, &subs)
}

fn plugin_bytes() -> Vec<u8> {
    let station = sub(b"RNAM", STATION.to_le_bytes().to_vec());
    // begin OnLoad / if init == 0 / Activate <itself> / set init to 1 / endif / end
    // begin OnActivate / Activate / end
    let itself = [vec![b'r'], le16(1)].concat();
    let unset = ex(&[var(b's', 1), a("0"), a("==")]);
    let onload = [
        st(0x16, &[le16(3), le16(unset.len() as u16), unset].concat()),
        st(ACTIVATE, &[le16(1), itself].concat()),
        set(var(b's', 1), ex(&[a("1")])),
        st(0x19, &[]),
    ]
    .concat();
    let blocks = script(&[(ON_LOAD, None, onload), (ON_ACTIVATE, None, st(ACTIVATE, &le16(0)))]);
    let mut subs = vec![sub(b"EDID", z("StartOn"))];
    subs.extend(unit(0, &blocks, &[(1, "init", 1)], &[ON_REF.0]));
    let scpt = record(b"SCPT", 0, START_ON_SCRIPT, &subs);
    let tact = record(b"TACT", 0, STATION, &[sub(b"EDID", z("Station"))]);
    let actis = [
        acti(STARTS_ON, "StartsOn", &[sub(b"SCRI", START_ON_SCRIPT.to_le_bytes().to_vec()), station.clone()]),
        acti(BY_HAND, "ByHand", &[station]),
        acti(BUTTON, "Button", &[]),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let refs = [placed(ON_REF, STARTS_ON), placed(HAND_REF, BY_HAND), placed(BUTTON_REF, BUTTON)].concat();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    let glob = record(b"GLOB", 0, GLOBAL, &[sub(b"EDID", z("TestGlobal")), sub(b"FNAM", vec![b's']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())]);
    let cells = group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()));
    [tes4(), top(b"GLOB", &glob), top(b"SCPT", &scpt), top(b"TACT", &tact), top(b"ACTI", &actis), top(b"CELL", &cells)].concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Radios.esm".into()).unwrap()];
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

/// The player in the room for a while: the radio that starts on has switched itself on.
fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g.frames(5);
    assert_eq!((g.radio_on(ON_REF), g.radio_on(HAND_REF)), (true, false));
    g
}

/// Saved as a file is, changed by `edit`, loaded, and the room entered again.
fn reload<'a>(f: &'a Fixture, g: &Game, edit: impl FnOnce(&mut Json)) -> Game<'a> {
    let mut v = serde_json::to_value(g.snapshot()).unwrap();
    edit(&mut v);
    let back: GameSnapshot = serde_json::from_value(v).unwrap();
    let world = World::restore(&f.forms, &f.refs, &back.sim).unwrap();
    let mut h = fnv_extender::restore(&f.data, world, g.cfg, &back).unwrap();
    h.player_entered(None);
    h.player_entered(Some(FormId(CELL)));
    h.frames(5);
    h
}

fn before_8284(v: &mut Json) {
    v.as_object_mut().unwrap().remove("radios_switched").expect("the save says which radios are on");
}

#[test]
fn a_radio_that_starts_on_plays_after_a_load() {
    let f = fixture();
    let h = reload(&f, &game(&f), |_| ());
    assert!(h.radio_on(ON_REF));
    // And after the next one.
    assert!(reload(&f, &h, |_| ()).radio_on(ON_REF));
}

#[test]
fn what_the_player_switched_stays_switched() {
    let f = fixture();
    let mut g = game(&f);
    g.activate(P, ON_REF, ActMode::Default).unwrap();
    g.activate(P, HAND_REF, ActMode::Default).unwrap();
    g.activate(P, BUTTON_REF, ActMode::Default).unwrap();
    assert_eq!((g.radio_on(ON_REF), g.radio_on(HAND_REF)), (false, true));
    let s = g.snapshot();
    assert_eq!(s.radios_switched.as_ref().map(|r| r.iter().copied().collect::<Vec<_>>()), Some(vec![HAND_REF]), "radios only");
    let h = reload(&f, &g, |_| ());
    assert_eq!((h.radio_on(ON_REF), h.radio_on(HAND_REF)), (false, true));
}

/// A save from before the radios were in it has the radio that starts on playing again;
/// nothing says what the player switched by hand.
#[test]
fn an_older_save_gets_its_radios_back() {
    let f = fixture();
    let mut g = game(&f);
    g.activate(P, HAND_REF, ActMode::Default).unwrap();
    let h = reload(&f, &g, before_8284);
    assert_eq!((h.radio_on(ON_REF), h.radio_on(HAND_REF)), (true, false));
}

/// An older save made before the player met the radio: its script switches it on, once.
#[test]
fn an_older_save_leaves_a_radio_not_met_to_its_script() {
    let f = fixture();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    let h = reload(&f, &g, before_8284);
    assert_eq!((h.radio_on(ON_REF), h.radio_switches(ON_REF)), (true, 1));
}
