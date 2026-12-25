//! A co-op guest uses a control panel that opens a door (`fnv_game::coop_services`), on a
//! synthetic plugin built in memory (no game data): a panel whose OnActivate arms it and whose
//! GameMode block then activates the reference it is linked to with the player, and a
//! teleport door linked from it. A replication guest's game runs no
//! world reference's script, so the panel's GameMode never ran and the guest never travelled.
//! The scripts are compiled from source by NVForever's compiler.

use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_services::PANEL_RUN;
use fnv_game::game::{ActMode, Game, GameConfig};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::{RefSlot, VarType};
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const PANEL_SCRIPT: u32 = 0x901;
const PLAIN_SCRIPT: u32 = 0x902;
const PANEL: u32 = 0x903;
const PLAIN: u32 = 0x904;
const DOOR: u32 = 0x905;
const CELL: u32 = 0x200;
const OTHER_CELL: u32 = 0x201;
const PANEL_REF: u32 = 0x300;
const PLAIN_REF: u32 = 0x301;
const DOOR_REF: u32 = 0x302;
const DEST_DOOR_REF: u32 = 0x303;

/// A panel written for this test, not any master's: the press arms it, and a later GameMode
/// frame reads its linked reference and activates it with the player [design].
const PANEL_SRC: &str = "scn TPanelScript
short armed
ref linked
begin OnActivate
  set armed to 1
end
begin GameMode
  if armed == 1
    set linked to GetLinkedRef
    set armed to 2
    linked.Activate player
  endif
end
";
/// A panel whose GameMode only counts: nothing for a guest to run.
const PLAIN_SRC: &str = "scn TPlainScript\nshort mode\nshort ticks\nbegin onActivate\n  set mode to 2\nend\nbegin gameMode\n  set ticks to ticks + 1\nend\n";

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}

fn record(sig: &[u8; 4], flags: u32, fid: u32, subs: &[Subrecord]) -> Vec<u8> {
    let payload = write_subrecords(subs);
    [&sig[..], &(payload.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload]
        .concat()
}

fn group(label: [u8; 4], gtype: i32, body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &gtype.to_le_bytes(), &[0; 8], body].concat()
}

fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    group(*sig, 0, body)
}

fn schema() -> Schema {
    Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap()
}

fn catalogue() -> (FunctionTable, serde_json::Value) {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    (FunctionTable::load(&p).unwrap(), j)
}

/// The one name the scripts use.
struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        editor_id.eq_ignore_ascii_case("player").then_some(FormInfo { form: 0x14, sig: *b"REFR" })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        (form == 0x14).then_some(FormInfo { form, sig: *b"REFR" })
    }
    fn editor_id(&self, _form: u32) -> Option<String> {
        None
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, _form: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

/// SCHR, SCDA, the variables and references, and SCTX of a unit compiled from `src`.
fn unit(table: &FunctionTable, src: &str) -> Vec<Subrecord> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let mut schr = vec![0u8; 4];
    schr.extend((c.refs.len() as u32).to_le_bytes());
    schr.extend((c.bytes.len() as u32).to_le_bytes());
    schr.extend((c.variables.len() as u32).to_le_bytes());
    schr.extend(0u16.to_le_bytes());
    schr.extend(1u16.to_le_bytes());
    let mut out = vec![sub(b"SCHR", schr), sub(b"SCDA", c.bytes.clone()), sub(b"SCTX", src.as_bytes().to_vec())];
    for v in &c.variables {
        let mut slsd = v.index.to_le_bytes().to_vec();
        slsd.extend([0u8; 12]);
        slsd.push(u8::from(matches!(v.ty, VarType::Int)));
        slsd.extend([0u8; 7]);
        out.push(sub(b"SLSD", slsd));
        out.push(sub(b"SCVR", z(&v.name)));
    }
    for r in &c.refs {
        // The reference list in order: forms (SCRO) and local reference variables (SCRV).
        match r {
            RefSlot::Form(f) => out.push(sub(b"SCRO", f.to_le_bytes().to_vec())),
            RefSlot::Local(v) => out.push(sub(b"SCRV", v.to_le_bytes().to_vec())),
            RefSlot::Unmapped(_) => {}
        }
    }
    out
}

fn plugin(table: &FunctionTable) -> Vec<u8> {
    let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat();
    let tes4 = record(b"TES4", 1, 0, &[sub(b"HEDR", hedr)]);
    let scpt = [
        record(b"SCPT", 0, PANEL_SCRIPT, &[vec![sub(b"EDID", z("TPanelScript"))], unit(table, PANEL_SRC)].concat()),
        record(b"SCPT", 0, PLAIN_SCRIPT, &[vec![sub(b"EDID", z("TPlainScript"))], unit(table, PLAIN_SRC)].concat()),
    ]
    .concat();
    let acti = [
        record(b"ACTI", 0, PANEL, &[sub(b"EDID", z("TPanel")), sub(b"SCRI", PANEL_SCRIPT.to_le_bytes().to_vec())]),
        record(b"ACTI", 0, PLAIN, &[sub(b"EDID", z("TPlain")), sub(b"SCRI", PLAIN_SCRIPT.to_le_bytes().to_vec())]),
    ]
    .concat();
    let door = record(b"DOOR", 0, DOOR, &[sub(b"EDID", z("TDoor"))]);
    let placed = |id: u32, base: u32, extra: Vec<Subrecord>| {
        record(b"REFR", 0, id, &[vec![sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])], extra].concat())
    };
    // XTEL: destination door, position and rotation, No Alarm [xEdit REFR XTEL].
    let xtel = [DEST_DOOR_REF.to_le_bytes().to_vec(), [0f32, 0.0, 0.75, 0.0, 0.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect(), 0u32.to_le_bytes().to_vec()].concat();
    let refs = [
        // The panel is linked to the door (XLKR).
        placed(PANEL_REF, PANEL, vec![sub(b"XLKR", DOOR_REF.to_le_bytes().to_vec())]),
        placed(PLAIN_REF, PLAIN, vec![]),
        placed(DOOR_REF, DOOR, vec![sub(b"XTEL", xtel)]),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TCell"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    let other_cell = record(b"CELL", 0, OTHER_CELL, &[sub(b"EDID", z("TOtherCell"))]);
    let other_children = group(OTHER_CELL.to_le_bytes(), 6, &group(OTHER_CELL.to_le_bytes(), 9, &placed(DEST_DOOR_REF, DOOR, vec![])));
    [
        tes4,
        top(b"SCPT", &scpt),
        top(b"ACTI", &acti),
        top(b"DOOR", &door),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children, other_cell, other_children].concat()))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let (table, j) = catalogue();
    let plugins = vec![Plugin::parse(&plugin(&table), "Panel.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let forms = FormStore::build(&lo, &schema());
    let refs = RefTable::build(&lo, &schema());
    let data = GameData::build(&lo, &schema(), table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture, guest: bool) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.coop_guest = guest;
    g.world_logic_off = guest;
    g
}

/// Whether the player went through the door by an activation since the last call.
fn travelled(g: &mut Game) -> bool {
    let went = g.events.iter().any(|e| {
        matches!(&e.kind, EventKind::Activated { reference, by, outcome: Some(o) }
            if reference.0 == DOOR_REF && *by == FormId::PLAYER_REF && o["result"] == "teleported")
    });
    g.events.clear();
    went
}

fn armed(g: &Game, script_ref: u32) -> f64 {
    match g.var(fnv_game::game::InstKey::Ref { reference: FormId(script_ref) }, 1) {
        fnv_script::vm::Value::Num(n) => n,
        _ => -1.0,
    }
}

#[test]
fn a_guest_using_a_panel_that_opens_its_door_travels_through_it() {
    let f = fixture();
    let mut g = game(&f, true);
    let panel = FormId(PANEL_REF);
    assert!(f.data.script(FormId(PANEL_SCRIPT)).unwrap().game_mode_activates_link_with_player(), "the panel's GameMode activates its link with the player");
    assert!(!f.data.script(FormId(PLAIN_SCRIPT)).unwrap().game_mode_activates_link_with_player(), "a counting GameMode does not");

    g.activate(FormId::PLAYER_REF, panel, ActMode::Hand).unwrap();
    assert_eq!(armed(&g, PANEL_REF), 1.0, "the panel's own activation ran");
    assert!(g.guest_own_refs.contains_key(&panel), "the panel's script runs in the guest's game");
    assert!(!travelled(&mut g), "no travel at the press");
    let mut frames = 0;
    while frames < 60 * 3 && !travelled(&mut g) {
        g.tick();
        frames += 1;
    }
    assert!(frames < 60 * 3, "the guest went through the door");
    assert_eq!(armed(&g, PANEL_REF), 2.0);
    // The grant runs out; the panel's script is a world reference's again.
    for _ in 0..(PANEL_RUN as usize + 1) * 60 {
        g.tick();
    }
    assert!(!g.guest_own_refs.contains_key(&panel), "the panel's script stops running in the guest's game");
}

#[test]
fn a_panel_whose_game_mode_does_not_open_a_link_gets_no_grant() {
    let f = fixture();
    let mut g = game(&f, true);
    g.activate(FormId::PLAYER_REF, FormId(PLAIN_REF), ActMode::Hand).unwrap();
    assert!(g.guest_own_refs.is_empty(), "nothing of it runs in the guest's game");
    for _ in 0..60 {
        g.tick();
    }
    assert_eq!(g.var(fnv_game::game::InstKey::Ref { reference: FormId(PLAIN_REF) }, 2), fnv_script::vm::Value::Num(0.0), "its GameMode did not run");
}

#[test]
fn a_host_or_single_player_game_is_unchanged() {
    let f = fixture();
    let mut g = game(&f, false);
    g.activate(FormId::PLAYER_REF, FormId(PANEL_REF), ActMode::Hand).unwrap();
    assert!(g.guest_own_refs.is_empty(), "no grant outside a co-op guest's game");
    // Its press ran the panel's own OnActivate block as before, and nothing more.
    assert_eq!(armed(&g, PANEL_REF), 1.0, "the panel's own activation ran");
    for _ in 0..60 {
        g.tick();
    }
    assert!(g.guest_own_refs.is_empty(), "still no grant after the frames");
}
