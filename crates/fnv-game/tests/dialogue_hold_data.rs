//! A co-op conversation holds its speaker (`Game::in_player_conversation`) over FalloutNV.esm's own lines:
//! - INFO 0x00105D09 (Ghost Town Gunfight, Sunny Smiles's line) hands her a script package as
//!   it starts: she keeps the package she has until the conversation closes, then takes it up;
//! - the same for every line of the load order whose result script changes an actor's
//!   package or AI (AddScriptPackage, RemoveScriptPackage, EvaluatePackage, ResetAI): said
//!   in an open conversation, its speaker is held until it closes.
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::dialogue::Conversation;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Sunny Smiles's reference and the line that sends her off, INFO 0x00105D09 [observed: FalloutNV.esm; the
/// INFO's begin result is run by `sunnys_sending_off_line_does_not_send_her_off_until_the_conversation_closes`
/// below, which reads the package it sets; the reference is the placed reference 0x00104E85
/// of the NPC Sunny Smiles, the one that test enables and gives the line to].
const SUNNY_REF: FormId = FormId(0x0010_4E85);
const SENDS_OFF: FormId = FormId(0x0010_5D09);
const ADD_SCRIPT_PACKAGE: u16 = 0x1097;
const REMOVE_SCRIPT_PACKAGE: u16 = 0x1098;
const EVALUATE_PACKAGE: u16 = 0x105E;
const RESET_AI: u16 = 0x11FA;

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir()
}

struct Loaded {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn load(dir: &Path) -> Loaded {
    let plugins = [Plugin::open(dir.join("FalloutNV.esm")).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let table = FunctionTable::load(&fp).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Loaded { data, forms, refs }
}

fn coop_game(l: &Loaded) -> Game<'_> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig { package_interval: Some(10.0), ..GameConfig::default() });
    g.new_game();
    g.coop_game = true;
    g.world_runs_in_menu = true;
    g
}

/// A conversation with `speaker`, open and between lines.
fn open(g: &mut Game, speaker: FormId) {
    g.world.set_enabled(speaker, true).ok();
    g.dialogue = Some(Conversation { actor: speaker, through: None, line: None, choices: Vec::new(), topic_list: false, lines: 0, then: None, ending: false });
}

fn package(g: &Game, a: FormId) -> Option<FormId> {
    g.extra.get(&a).and_then(|e| e.current_package)
}

fn script_package(g: &Game, a: FormId) -> Option<FormId> {
    g.extra.get(&a).and_then(|e| e.script_package)
}

#[test]
fn sunnys_sending_off_line_does_not_send_her_off_until_the_conversation_closes() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut g = coop_game(&l);
    g.world.set_enabled(SUNNY_REF, true).ok();
    g.evaluate_package(SUNNY_REF);
    let before = package(&g, SUNNY_REF);
    open(&mut g, SUNNY_REF);
    // Said in the conversation: the begin script gives her a script package.
    assert_eq!(g.run_info(SENDS_OFF, Some(SUNNY_REF), true), Ok(true));
    let given = script_package(&g, SUNNY_REF).expect("the line gave Sunny a script package");
    assert_ne!(Some(given), before, "it is a package she did not have");
    g.frames(240);
    assert_eq!(package(&g, SUNNY_REF), before, "held while the conversation is open");
    g.end_dialogue();
    g.frames(2);
    assert_eq!(package(&g, SUNNY_REF), Some(given), "taken up once it has closed");
}

#[test]
fn every_line_that_changes_a_package_holds_its_speaker_until_the_conversation_closes() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let changes = [ADD_SCRIPT_PACKAGE, REMOVE_SCRIPT_PACKAGE, EVALUATE_PACKAGE, RESET_AI];
    let mut lines: Vec<(FormId, FormId)> = Vec::new();
    let mut unplaced = 0;
    for (info, d) in &l.data.infos {
        let mut n: BTreeMap<u16, u64> = BTreeMap::new();
        for u in d.begin.into_iter().chain(d.end) {
            fnv_game::intro::calls(&l.data.unit(u).program, &mut n);
        }
        if !n.keys().any(|k| changes.contains(k)) {
            continue;
        }
        let Some(base) = fnv_game::coop_services::line_speaker(&l.data, d) else { unplaced += 1; continue };
        match l.refs.refs.iter().filter(|(_, p)| p.base == base).map(|(r, _)| *r).min() {
            Some(r) => lines.push((*info, r)),
            None => unplaced += 1,
        }
    }
    eprintln!("{} lines change packages or AI; {} have no placed speaker", lines.len(), unplaced);
    assert!(lines.len() > 100, "the sweep found the lines: {}", lines.len());
    let mut g = coop_game(&l);
    let (mut handed, mut held, mut taken) = (0, 0, 0);
    for (info, speaker) in lines {
        g.world.set_enabled(speaker, true).ok();
        g.extra.entry(speaker).or_default().script_package = None;
        g.evaluate_package(speaker);
        let before = package(&g, speaker);
        let script_before = script_package(&g, speaker);
        open(&mut g, speaker);
        let _ = g.run_info(info, Some(speaker), true);
        assert_eq!(package(&g, speaker), before, "{info} moved its speaker {speaker} while the conversation was open");
        g.frames(2);
        assert_eq!(package(&g, speaker), before, "{info}: held across frames");
        let asked = script_package(&g, speaker);
        g.end_dialogue();
        g.frames(2);
        if asked != script_before {
            handed += 1;
            if asked.is_some() {
                held += 1;
                // Taken up on the close; a package whose own rules end or replace it at
                // once (its schedule, a goal already met) is not the hold's business.
                if package(&g, speaker) == asked {
                    taken += 1;
                } else {
                    eprintln!("{info}: gave {asked:X?}, the speaker runs {:X?} after the close (was {before:X?})", package(&g, speaker));
                }
            }
        }
    }
    eprintln!("{taken} of {held} taken up exactly on the close");
    assert!(taken * 10 >= held * 9, "nearly every package a line gave is taken up on the close: {taken} of {held}");
    eprintln!("{handed} lines gave their speaker a script package or took it away; {held} of them gave one, taken up on the close");
    assert!(held > 10, "the sweep exercised speakers: {held}");
}

/// The count the spec note gives for the INFO conditions that read a package:
/// `FNVLAB_DATA_DIR=<Data> cargo test -p fnv-game --test integration conditions_that_read_a_package -- --nocapture`
/// prints how many of FalloutNV.esm's INFO records test GetIsCurrentPackage (function 161) and
/// GetCurrentAIPackage (110).
#[test]
fn conditions_that_read_a_package_are_counted_for_the_spec_note() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let count = |f: u16| l.data.infos.values().filter(|d| d.conditions.iter().any(|c| c.function == f)).count();
    let (is_current, current_ai) = (count(161), count(110));
    eprintln!("INFO records testing GetIsCurrentPackage: {is_current}; GetCurrentAIPackage: {current_ai}");
    assert_eq!((is_current, current_ai), (5, 8), "the numbers docs/spec-notes/dialogue.md gives");
}
