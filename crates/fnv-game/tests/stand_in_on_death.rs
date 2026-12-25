//! A stand-in enabled in place of an actor who died elsewhere (#6064: Vulpes Inculta
//! killed on the Strip, then met at Nipton). The mechanism the Nipton scene's data uses, on a
//! synthetic plugin (no game data), docs/spec-notes/nipton-vulpes-greeting.md §4:
//!
//! - one actor's OnDeath sets a global [hypothesis: what sets the original's global
//!   0x001599CC, observer check 6064-vulpes-killed-on-the-strip];
//! - a code box in another cell reads it and enables either the actor's double there or a
//!   stand-in, both placed persistent and Initially Disabled [documented: VNiptonCodeBox's
//!   script 0x0016B08D enables 0x0013BF5B, or 0x001547C2 when global 0x001599CC is 2 or 3];
//! - a reference whose enable parent is the double, with "opposite": enabled exactly while
//!   the double is disabled, whether the double lives or not.
//!
//! What the tests pin: the OnDeath runs after fDyingTimer although the player has left
//! the cell by then; a dead persistent actor moved away from its authored cell stays dead
//! where it died when that cell loads again; a death is no Disable for enable children.

use crate::common::{group, record, sub, tes4, top, z};
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{event, Game, GameConfig};
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::RefSlot;
use fnv_script::vm::Value;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

/// Where the first actor is placed by the data (a holding cell, as for actors a script
/// brings out with MoveTo), the street it is brought to, and the town with the code box.
const HOLDING: u32 = 0x200;
const STRIP: u32 = 0x201;
const NIPTON: u32 = 0x202;
const STATE: u32 = 0x910;
const STRIP_SCRIPT: u32 = 0x920;
const BOX_SCRIPT: u32 = 0x921;
const STRIP_NPC: u32 = 0x800;
const NIPTON_NPC: u32 = 0x801;
const STAND_IN_NPC: u32 = 0x802;
const BOX: u32 = 0x810;
const MARKER: u32 = 0x811;
const STRIP_REF: u32 = 0x300;
const STRIP_SPOT: u32 = 0x301;
const NIPTON_REF: u32 = 0x302;
const STAND_IN_REF: u32 = 0x303;
const BOX_REF: u32 = 0x304;
/// Enable parent NIPTON_REF, opposite.
const OPPOSITE_REF: u32 = 0x305;
/// Enable parent NIPTON_REF, same state.
const SAME_REF: u32 = 0x306;
const PERSISTENT: u32 = 0x400;
const INITIALLY_DISABLED: u32 = 0x800;

const NAMES: &[(&str, u32, &[u8; 4])] = &[
    ("player", 0x14, b"REFR"),
    ("TVulpesState", STATE, b"GLOB"),
    ("TStripVulpesRef", STRIP_REF, b"ACHR"),
    ("TNiptonVulpesRef", NIPTON_REF, b"ACHR"),
    ("TStandInRef", STAND_IN_REF, b"ACHR"),
];

struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        NAMES.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(editor_id)).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(_, f, s)| FormInfo { form: *f, sig: **s })
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        NAMES.iter().find(|(_, f, _)| *f == form).map(|(n, _, _)| n.to_string())
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, _form: u32) -> Option<Vec<VarDecl>> {
        None
    }
}

/// SCHR, SCDA, SCRO and SCTX of an object script compiled from `src`.
fn unit(table: &FunctionTable, src: &str) -> Vec<Subrecord> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let refs: Vec<u32> = c.refs.iter().filter_map(|r| if let RefSlot::Form(f) = r { Some(*f) } else { None }).collect();
    let mut schr = vec![0u8; 4];
    schr.extend((refs.len() as u32).to_le_bytes());
    schr.extend((c.bytes.len() as u32).to_le_bytes());
    schr.extend(0u32.to_le_bytes());
    schr.extend(0u16.to_le_bytes());
    schr.extend(1u16.to_le_bytes());
    let mut out = vec![sub(b"SCHR", schr), sub(b"SCDA", c.bytes.clone())];
    out.extend(refs.iter().map(|r| sub(b"SCRO", r.to_le_bytes().to_vec())));
    out.push(sub(b"SCTX", src.as_bytes().to_vec()));
    out
}

fn glob(fid: u32, edid: &str, v: f32) -> Vec<u8> {
    record(b"GLOB", 0, fid, &[sub(b"EDID", z(edid)), sub(b"FNAM", vec![b's']), sub(b"FLTV", v.to_le_bytes().to_vec())])
}

fn npc(fid: u32, edid: &str, script: Option<u32>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"ACBS", vec![0; 24])];
    if let Some(s) = script {
        subs.push(sub(b"SCRI", s.to_le_bytes().to_vec()));
    }
    subs.push(sub(b"DATA", [30i32.to_le_bytes().to_vec(), vec![5; 7]].concat()));
    record(b"NPC_", 0, fid, &subs)
}

fn data_at(x: f32) -> Subrecord {
    sub(b"DATA", [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect())
}

fn placed(sig: &[u8; 4], flags: u32, fid: u32, edid: &str, base: u32, x: f32, parent: Option<(u32, bool)>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec())];
    if let Some((p, opposite)) = parent {
        subs.push(sub(b"XESP", [p.to_le_bytes().to_vec(), vec![u8::from(opposite), 0, 0, 0]].concat()));
    }
    subs.push(data_at(x));
    record(sig, flags, fid, &subs)
}

/// An interior cell with its persistent references.
fn cell(fid: u32, edid: &str, refs: &[u8]) -> Vec<u8> {
    let c = record(b"CELL", 0, fid, &[sub(b"EDID", z(edid))]);
    [c, group(fid.to_le_bytes(), 6, &group(fid.to_le_bytes(), 8, refs))].concat()
}

fn plugin(table: &FunctionTable) -> Vec<u8> {
    let scpt = [
        record(b"SCPT", 0, STRIP_SCRIPT, &[vec![sub(b"EDID", z("TStripVulpesScript"))], unit(table, "scn TStripVulpesScript\nbegin OnDeath\n  set TVulpesState to 3\nend\n")].concat()),
        record(
            b"SCPT",
            0,
            BOX_SCRIPT,
            &[
                vec![sub(b"EDID", z("TNiptonCodeBoxScript"))],
                unit(table, "scn TNiptonCodeBoxScript\nbegin OnActivate\n  if TVulpesState == 2 || TVulpesState == 3\n    TStandInRef.Enable\n  else\n    TNiptonVulpesRef.Enable\n  endif\nend\n"),
            ]
            .concat(),
        ),
    ]
    .concat();
    let globs = [
        glob(STATE, "TVulpesState", 0.0),
        glob(0x900, "GameYear", 2281.0),
        glob(0x901, "GameMonth", 9.0),
        glob(0x902, "GameDay", 19.0),
        glob(0x903, "GameHour", 9.0),
        glob(0x904, "GameDaysPassed", 1.0),
    ]
    .concat();
    // fDyingTimer as FalloutNV.esm sets it (docs/spec-notes/npc-behaviour-compare.md §16.3).
    let gmst = record(b"GMST", 0, 0x880, &[sub(b"EDID", z("fDyingTimer")), sub(b"DATA", 2f32.to_le_bytes().to_vec())]);
    let npcs = [npc(0x7, "Player", None), npc(STRIP_NPC, "TStripVulpes", Some(STRIP_SCRIPT)), npc(NIPTON_NPC, "TNiptonVulpes", None), npc(STAND_IN_NPC, "TStandIn", None)].concat();
    let acti = [
        record(b"ACTI", 0, BOX, &[sub(b"EDID", z("TCodeHolder")), sub(b"SCRI", BOX_SCRIPT.to_le_bytes().to_vec())]),
        record(b"ACTI", 0, MARKER, &[sub(b"EDID", z("TMarker"))]),
    ]
    .concat();
    let p = PERSISTENT;
    let off = PERSISTENT | INITIALLY_DISABLED;
    let cells = [
        cell(HOLDING, "THolding", &placed(b"ACHR", p, STRIP_REF, "TStripVulpesRef", STRIP_NPC, 10.0, None)),
        cell(STRIP, "TStrip", &placed(b"REFR", p, STRIP_SPOT, "TStripSpot", MARKER, 500.0, None)),
        cell(
            NIPTON,
            "TNipton",
            &[
                placed(b"ACHR", off, NIPTON_REF, "TNiptonVulpesRef", NIPTON_NPC, 20.0, None),
                placed(b"ACHR", off, STAND_IN_REF, "TStandInRef", STAND_IN_NPC, 30.0, None),
                placed(b"REFR", p, BOX_REF, "TCodeBoxRef", BOX, 0.0, None),
                placed(b"REFR", 0, OPPOSITE_REF, "TOppositeRef", MARKER, 40.0, Some((NIPTON_REF, true))),
                placed(b"REFR", 0, SAME_REF, "TSameRef", MARKER, 50.0, Some((NIPTON_REF, false))),
            ]
            .concat(),
        ),
    ]
    .concat();
    [
        tes4(),
        top(b"GMST", &gmst),
        top(b"GLOB", &globs),
        top(b"SCPT", &scpt),
        top(b"NPC_", &npcs),
        top(b"ACTI", &acti),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let bytes = plugin(&table);
    let plugins = vec![Plugin::parse(&bytes, "StandIn.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g
}

fn enabled(g: &Game, r: u32) -> bool {
    g.world.is_enabled(FormId(r)).unwrap()
}

/// The player reaches Nipton: its cell loads and the code box's script runs.
fn reach_nipton(g: &mut Game) {
    g.player_entered(Some(FormId(NIPTON)));
    g.ref_event(FormId(BOX_REF), event::ON_ACTIVATE, Some(Value::Ref(FormId::PLAYER_REF.0)), Some(FormId::PLAYER_REF));
}

/// The data's state before anyone is met: both at Nipton disabled, the opposite child
/// enabled and the same-state child disabled.
#[test]
fn as_placed_the_children_follow_the_disabled_double() {
    let f = fixture();
    let g = game(&f);
    assert!(!enabled(&g, NIPTON_REF) && !enabled(&g, STAND_IN_REF));
    assert!(enabled(&g, OPPOSITE_REF), "opposite of a disabled parent");
    assert!(!enabled(&g, SAME_REF), "same as a disabled parent");
    assert_eq!(g.world.global(FormId(STATE)).unwrap(), 0.0);
}

/// Nobody killed on the Strip: the code box enables the double, and its children follow.
#[test]
fn alive_on_the_strip_the_double_comes_out_at_nipton() {
    let f = fixture();
    let mut g = game(&f);
    reach_nipton(&mut g);
    assert!(enabled(&g, NIPTON_REF), "the double is enabled");
    assert!(!enabled(&g, STAND_IN_REF), "the stand-in stays disabled");
    assert!(!enabled(&g, OPPOSITE_REF) && enabled(&g, SAME_REF), "the children follow the double");
}

/// #6064's path: the actor is brought from its holding cell to the Strip, killed there,
/// and the player walks off before fDyingTimer is over. The OnDeath still runs and sets
/// the global, so at Nipton the code box enables the stand-in and the double stays away.
#[test]
fn killed_on_the_strip_the_stand_in_comes_out_at_nipton() {
    let f = fixture();
    let mut g = game(&f);
    let strip = FormId(STRIP_REF);
    g.player_entered(Some(FormId(STRIP)));
    g.run_console_line("TStripVulpesRef.MoveTo TStripSpot", Default::default()).unwrap();
    assert_eq!(g.cell_of(strip), Some(FormId(STRIP)), "brought out to the Strip");
    assert!(g.kill(strip, Some(FormId::PLAYER_REF)));
    assert!(g.is_dying(strip), "OnDeath waits for fDyingTimer");
    assert_eq!(g.world.global(FormId(STATE)).unwrap(), 0.0);
    // The player leaves the Strip at once; the game goes on elsewhere.
    g.player_entered(Some(FormId(HOLDING)));
    for _ in 0..240 {
        g.tick();
    }
    assert!(!g.is_dying(strip));
    assert_eq!(g.world.global(FormId(STATE)).unwrap(), 3.0, "its OnDeath set the global");
    reach_nipton(&mut g);
    assert!(enabled(&g, STAND_IN_REF), "the stand-in is enabled");
    assert!(!enabled(&g, NIPTON_REF), "the double stays disabled");
    assert!(enabled(&g, OPPOSITE_REF) && !enabled(&g, SAME_REF));
}

/// A persistent actor with no Respawn flag, moved out of its authored cell and killed,
/// stays dead and where it died: not re-enabled, re-placed or brought back when its
/// authored cell loads again, even after the three days of a cell reset
/// (docs/spec-notes/dead-on-spawn.md §4).
#[test]
fn a_dead_persistent_actor_moved_away_stays_dead_where_it_died() {
    let f = fixture();
    let mut g = game(&f);
    let strip = FormId(STRIP_REF);
    g.player_entered(Some(FormId(STRIP)));
    g.run_console_line("TStripVulpesRef.MoveTo TStripSpot", Default::default()).unwrap();
    let died_at = g.world.peek(strip).unwrap().pos;
    assert!(g.kill(strip, Some(FormId::PLAYER_REF)));
    g.player_entered(Some(FormId(HOLDING)));
    g.player_entered(Some(FormId(NIPTON)));
    g.world.advance_hours(100.0).unwrap();
    g.player_entered(Some(FormId(HOLDING)));
    assert!(g.is_dead(strip));
    assert!(enabled(&g, STRIP_REF), "a body stays enabled");
    assert_eq!(g.cell_of(strip), Some(FormId(STRIP)), "still in the cell it died in");
    assert_eq!(g.world.peek(strip).unwrap().pos, died_at);
    assert!(g.take_cell_resets().iter().all(|r| r.respawned.is_empty()));
}

/// A death is not a Disable: the double killed in Nipton keeps its enable children as an
/// enabled parent does [hypothesis: GECK wiki Enable Parent names the parent's enabled
/// state only].
#[test]
fn a_dead_enable_parent_still_counts_as_enabled() {
    let f = fixture();
    let mut g = game(&f);
    reach_nipton(&mut g);
    assert!(g.kill(FormId(NIPTON_REF), Some(FormId::PLAYER_REF)));
    assert!(enabled(&g, NIPTON_REF));
    assert!(!enabled(&g, OPPOSITE_REF), "the opposite child stays disabled");
    assert!(enabled(&g, SAME_REF));
    // Disabling the body flips both children.
    g.world.set_enabled(FormId(NIPTON_REF), false).unwrap();
    assert!(enabled(&g, OPPOSITE_REF) && !enabled(&g, SAME_REF));
}
