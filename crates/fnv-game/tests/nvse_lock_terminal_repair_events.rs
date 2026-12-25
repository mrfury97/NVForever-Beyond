//! xNVSE's lock, terminal and repair events on a synthetic plugin (no game data):
//! `OnLockpickSuccess`, `OnLockpickBroken`, `OnLockBroken` from `fnv_game::lockpick`,
//! `OnTerminalHacked` and `OnTerminalHackFailed` from `fnv_game::terminal::hacked`, and
//! `OnRepair` from `fnv_game::repair::repaired`, each reaching a handler a script
//! registered with SetEventHandler, with its arguments in order (docs/spec-notes/
//! ext-events.md §2.1; #9045).

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::data::TerminalDef;
use fnv_game::game::{Game, GameConfig};
use fnv_game::lockpick::{self, Level};
use fnv_game::repair::{self, RepairKind};
use fnv_game::terminal;
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CELL: u32 = 0x200;
const DOOR: u32 = 0x8A0;
const TERMINAL: u32 = 0x8B0;
const GUN: u32 = 0x8C0;
const VENDOR: u32 = 0x8D0;
const DOOR_REF: u32 = 0x300;
const BOX_REF: u32 = 0x301;
const TERMINAL_REF: u32 = 0x302;
const OTHER_TERMINAL_REF: u32 = 0x303;
const VENDOR_REF: u32 = 0x304;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn placed(sig: &[u8; 4], fid: u32, base: u32) -> Vec<u8> {
    record(sig, 0, fid, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
}

fn fixture() -> Fixture {
    let player = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]);
    let vendor = record(b"NPC_", 0, VENDOR, &[sub(b"EDID", z("OwnedVendor"))]);
    let weap_data = [&10i32.to_le_bytes()[..], &100i32.to_le_bytes(), &1.0f32.to_le_bytes(), &10i16.to_le_bytes(), &[12u8]].concat();
    let gun = record(b"WEAP", 0, GUN, &[sub(b"EDID", z("OwnedGun")), sub(b"DATA", weap_data)]);
    let stats = [record(b"STAT", 0, DOOR, &[sub(b"EDID", z("OwnedDoor"))]), record(b"STAT", 0, TERMINAL, &[sub(b"EDID", z("OwnedTerminal"))])].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("OwnedCell"))]);
    let refs = [
        placed(b"REFR", DOOR_REF, DOOR),
        record(b"REFR", 0, BOX_REF, &[sub(b"EDID", z("OwnedBoxRef")), sub(b"NAME", DOOR.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]),
        placed(b"REFR", TERMINAL_REF, TERMINAL),
        placed(b"REFR", OTHER_TERMINAL_REF, TERMINAL),
        placed(b"ACHR", VENDOR_REF, VENDOR),
    ]
    .concat();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    let bytes = [
        tes4(),
        top(b"NPC_", &[player, vendor].concat()),
        top(b"STAT", &stats),
        top(b"WEAP", &gun),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "OwnedLockEvents.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &json, &refs);
    data.terminals.insert(FormId(TERMINAL), TerminalDef { difficulty: 1, ..TerminalDef::default() });
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));
    g
}

fn query(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), Default::default()).unwrap()
}

fn num(g: &mut Game, key: &str) -> f64 {
    match query(g, &format!("SetFunctionValue (GetModLocalData \"{key}\")")) {
        XVal::Num(n) => n,
        other => panic!("{key}: expected a number, got {other:?}"),
    }
}

fn form(g: &mut Game, key: &str) -> FormId {
    match query(g, &format!("SetFunctionValue (GetModLocalData \"{key}\")")) {
        XVal::Ref(id) => FormId(id),
        other => panic!("{key}: expected a reference, got {other:?}"),
    }
}

fn text(g: &mut Game, key: &str) -> String {
    match query(g, &format!("SetFunctionValue (GetModLocalData \"{key}\")")) {
        XVal::Str(s) => s,
        other => panic!("{key}: expected a string, got {other:?}"),
    }
}

fn no_errors(g: &Game) {
    assert!(!g.events.iter().any(|e| matches!(e.kind, EventKind::ScriptError { .. } | EventKind::CallFailed { .. })), "{:?}", g.events);
}

/// A handler for `event` (taking one reference) that counts its runs under `key`, keeps
/// the reference and the event's name.
fn counting(event: &str, key: &str) -> String {
    format!(
        r#"SetEventHandler "{event}" (Begin Function {{ref rObj}}
SetModLocalData "{key}.n" ((GetModLocalData "{key}.n") + 1)
SetModLocalData "{key}.ref" rObj
SetModLocalData "{key}.ev" (GetCurrentEventName)
End)"#
    )
}

#[test]
fn lock_events_run_once_with_the_object() {
    let f = fixture();
    let mut g = game(&f);
    let setup = [
        counting("OnLockpickSuccess", "ok"),
        counting("OnLockpickBroken", "pin"),
        counting("OnLockBroken", "lock"),
        // The "first" filter is the object: this one hears the box only.
        r#"SetEventHandler "OnLockpickSuccess" (Begin Function {ref rObj}
SetModLocalData "okbox.n" ((GetModLocalData "okbox.n") + 1)
End) "first"::OwnedBoxRef"#
            .into(),
    ]
    .join("\n");
    query(&mut g, &setup);
    no_errors(&g);

    // Picked open: OnLockpickSuccess with the door, after the unlock.
    lockpick::opened(&mut g, FormId(DOOR_REF), Level::Easy, true);
    assert_eq!(num(&mut g, "ok.n"), 1.0);
    assert_eq!(form(&mut g, "ok.ref"), FormId(DOOR_REF));
    assert_eq!(text(&mut g, "ok.ev"), "OnLockpickSuccess");
    assert_eq!(num(&mut g, "okbox.n"), 0.0, "a handler filtered to another object does not run");

    // Forced open: no OnLockpickSuccess [hypothesis].
    lockpick::opened(&mut g, FormId(BOX_REF), Level::Easy, false);
    assert_eq!(num(&mut g, "ok.n"), 1.0);
    lockpick::opened(&mut g, FormId(BOX_REF), Level::Easy, true);
    assert_eq!(num(&mut g, "ok.n"), 2.0);
    assert_eq!(num(&mut g, "okbox.n"), 1.0);

    // A pin breaks on a lock: OnLockpickBroken with it; on a practice lock nothing.
    lockpick::pin_broke(&mut g, Some(FormId(DOOR_REF)));
    assert_eq!(num(&mut g, "pin.n"), 1.0);
    assert_eq!(form(&mut g, "pin.ref"), FormId(DOOR_REF));
    assert_eq!(text(&mut g, "pin.ev"), "OnLockpickBroken");
    lockpick::pin_broke(&mut g, None);
    assert_eq!(num(&mut g, "pin.n"), 1.0);

    // Forcing fails: OnLockBroken with the object, once; the pin that goes with it is no
    // OnLockpickBroken [hypothesis].
    lockpick::broke(&mut g, FormId(BOX_REF));
    assert_eq!(num(&mut g, "lock.n"), 1.0);
    assert_eq!(form(&mut g, "lock.ref"), FormId(BOX_REF));
    assert_eq!(text(&mut g, "lock.ev"), "OnLockBroken");
    assert_eq!(num(&mut g, "pin.n"), 1.0);
    assert!(g.locks.broken.contains(&FormId(BOX_REF)), "the lock is broken when the handler has run");
    no_errors(&g);
}

#[test]
fn terminal_events_run_once_with_the_terminal() {
    let f = fixture();
    let mut g = game(&f);
    let setup = [counting("OnTerminalHacked", "hack"), counting("OnTerminalHackFailed", "fail")].join("\n");
    query(&mut g, &setup);
    no_errors(&g);

    assert!(terminal::hacked(&mut g, FormId(TERMINAL_REF), true) > 0.0);
    assert_eq!(num(&mut g, "hack.n"), 1.0);
    assert_eq!(form(&mut g, "hack.ref"), FormId(TERMINAL_REF));
    assert_eq!(text(&mut g, "hack.ev"), "OnTerminalHacked");
    assert_eq!(num(&mut g, "fail.n"), 0.0);
    assert_eq!(g.terminals.access[&FormId(TERMINAL_REF)], terminal::Access::Hacked);

    terminal::hacked(&mut g, FormId(OTHER_TERMINAL_REF), false);
    assert_eq!(num(&mut g, "fail.n"), 1.0);
    assert_eq!(form(&mut g, "fail.ref"), FormId(OTHER_TERMINAL_REF));
    assert_eq!(text(&mut g, "fail.ev"), "OnTerminalHackFailed");
    assert_eq!(num(&mut g, "hack.n"), 1.0);

    // The no-lockout tweak still runs OnTerminalHackFailed [design, #9045]; the terminal
    // is left as it was.
    let mut g = game(&f);
    query(&mut g, &counting("OnTerminalHackFailed", "fail"));
    g.tweaks.no_terminal_lockout = true;
    terminal::hacked(&mut g, FormId(TERMINAL_REF), false);
    assert_eq!(num(&mut g, "fail.n"), 1.0);
    assert_eq!(form(&mut g, "fail.ref"), FormId(TERMINAL_REF));
    assert!(!g.terminals.access.contains_key(&FormId(TERMINAL_REF)));
    no_errors(&g);
}

#[test]
fn on_repair_runs_with_the_item_the_repairer_and_the_kind() {
    let f = fixture();
    let mut g = game(&f);
    g.world.add_item(FormId::PLAYER_REF, FormId(GUN), 1).unwrap();
    // Nothing listens: nothing happens.
    repair::repaired(&mut g, FormId(GUN), FormId::PLAYER_REF, RepairKind::Normal);
    query(
        &mut g,
        r#"SetEventHandler "OnRepair" (Begin Function {ref rItem, ref rBy, int iKind}
SetModLocalData "rep.n" ((GetModLocalData "rep.n") + 1)
SetModLocalData "rep.item" rItem
SetModLocalData "rep.base" (rItem.GetBaseObject)
SetModLocalData "rep.by" rBy
SetModLocalData "rep.kind" iKind
SetModLocalData "rep.ev" (GetCurrentEventName)
End)"#,
    );
    no_errors(&g);

    repair::repaired(&mut g, FormId(GUN), FormId::PLAYER_REF, RepairKind::Normal);
    assert_eq!(num(&mut g, "rep.n"), 1.0);
    let item = form(&mut g, "rep.item");
    assert_eq!(g.temp_item(item), Some((FormId::PLAYER_REF, FormId(GUN))), "the repaired inventory item");
    assert_eq!(form(&mut g, "rep.base"), FormId(GUN));
    assert_eq!(form(&mut g, "rep.by"), FormId::PLAYER_REF);
    assert_eq!(num(&mut g, "rep.kind"), 0.0);
    assert_eq!(text(&mut g, "rep.ev"), "OnRepair");

    repair::repaired(&mut g, FormId(GUN), FormId(VENDOR_REF), RepairKind::Vendor);
    assert_eq!(num(&mut g, "rep.n"), 2.0);
    assert_eq!(form(&mut g, "rep.by"), FormId(VENDOR_REF));
    assert_eq!(num(&mut g, "rep.kind"), 1.0);
    no_errors(&g);
}
