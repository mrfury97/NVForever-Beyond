//! A co-op guest buys a doctor's services and they act on the guest (`fnv_game::coop_services`), over FalloutNV.esm's own doctors:
//! - the doctors, their quests and their service lines are found in the data;
//! - a guest is offered the heal and the rad removal;
//! - in a replication guest's game, the rad removal line takes the guest's caps and
//!   clears the guest's rads; the heal line takes its caps, and the doctor's own script,
//!   run in the guest's game, heals the guest some seconds later;
//! - what the guest paid is its own, not the host's story: nothing of it is undone in
//!   its save.
//!
//! Needs the game data, never in the repository: set `FNVLAB_DATA_DIR` to the game's
//! `Data` folder. Without it the test prints why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::functions::console::call_words;
use fnv_game::game::{ActMode, Game, GameConfig};
use fnv_game::GameData;
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

/// VDoctors, the doctors' quest: stage 10 ResetHealth, 20 the addiction cure, 30 the
/// rads [observed: `fnvtool esm decode` of QUST VDoctors, 0x000CE959].
const VDOCTORS: FormId = FormId(0x000C_E959);
/// A doctor's heal line (75 caps; it hands the doctor's own variable a value) and rad removal
/// line (100 caps; it moves VDoctors to its rads stage) [observed: `fnvtool esm decode` of INFO
/// 0x000CE882 and 0x000CE87F].
const HEAL_LINE: FormId = FormId(0x000C_E882);
const RADS_LINE: FormId = FormId(0x000C_E87F);
const CAPS: FormId = FormId(0xF);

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

fn guest(l: &Loaded) -> Game<'_> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig::default());
    g.new_game();
    g.coop_guest = true;
    g.world_logic_off = true;
    g.story_plugins = vec![0];
    g
}

fn console(g: &mut Game, func: &str, args: &[&str]) -> f64 {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    match call_words(g, Some(FormId::PLAYER_REF), func, &args, "test").unwrap_or_else(|e| panic!("{func}: {e}")).value {
        Value::Num(n) => n,
        _ => 0.0,
    }
}

fn caps(g: &mut Game) -> i32 {
    g.world.item_count(FormId::PLAYER_REF, CAPS).unwrap_or(0)
}

/// The line's begin and end scripts, as the conversation runs them, said by `doctor`.
fn say(g: &mut Game, doctor: FormId, line: FormId) {
    let d = g.data.infos[&line].clone();
    for u in [d.begin, d.end].into_iter().flatten() {
        g.run_info_result(doctor, u, d.quest);
    }
}

#[test]
fn a_guest_buys_a_doctors_heal_and_rad_removal_for_itself() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut g = guest(&l);
    let (quests, scripts, doctors, lines) = {
        let s = g.coop_services();
        (s.quests.clone(), s.scripts.clone(), s.doctors.clone(), s.lines.clone())
    };
    eprintln!("doctor quests {quests:X?}; {} doctor scripts; {} doctors; {} service lines", scripts.len(), doctors.len(), lines.len());
    assert!(quests.contains(&VDOCTORS), "VDoctors is a doctor quest: {quests:X?}");
    assert!(lines.contains(&HEAL_LINE) && lines.contains(&RADS_LINE), "the heal and rad lines are services");
    assert!(lines.len() < 200, "only doctors' lines: {}", lines.len());
    assert!(g.guest_lines().contains(&HEAL_LINE) && g.guest_lines().contains(&RADS_LINE), "a guest is offered them");
    // VDoctors' stages run again each time a player pays.
    assert!(l.data.quests[&VDOCTORS].repeated_stages(), "VDoctors allows repeated stages");

    // A doctor of the heal line, placed in the world.
    let speaker = fnv_game::coop_services::line_speaker(&l.data, &l.data.infos[&HEAL_LINE]).expect("the heal line names its doctor");
    let doctor = l.refs.refs.iter().find(|(_, p)| p.base == speaker).map(|(r, _)| *r).expect("the doctor is placed");
    g.world.set_enabled(doctor, true).ok();
    eprintln!("the heal line's doctor: {} ({doctor})", l.data.name(speaker));

    // The guest: hurt, irradiated, with caps.
    console(&mut g, "AddItem", &["Caps001", "500"]);
    let full = console(&mut g, "GetAV", &["Health"]);
    console(&mut g, "DamageAV", &["Health", "40"]);
    console(&mut g, "DamageAV", &["RadiationRads", "300"]);
    let hurt = console(&mut g, "GetAV", &["Health"]);
    let rads = console(&mut g, "GetAV", &["RadiationRads"]);
    assert!(hurt < full && rads >= 300.0, "the guest is hurt ({hurt}/{full}) and irradiated ({rads})");
    let caps0 = caps(&mut g);
    // What the setup gave counts as nothing either way (the new game's own scripts and the
    // test's AddItem run as a guest's would).
    g.coop_story = Default::default();

    // Rad removal: the stage acts on the guest at once.
    say(&mut g, doctor, RADS_LINE);
    assert_eq!(caps(&mut g), caps0 - 100, "the guest paid 100 caps");
    assert_eq!(console(&mut g, "GetAV", &["RadiationRads"]), 0.0, "the guest's rads are gone");

    // The heal: the doctor's script heals the guest when its procedure ends.
    say(&mut g, doctor, HEAL_LINE);
    assert_eq!(caps(&mut g), caps0 - 175, "the guest paid 75 more");
    assert!(g.guest_own_refs.contains_key(&doctor), "the doctor's script runs in the guest's game");
    let mut healed_at = None;
    for frame in 0..60 * 20 {
        g.tick();
        if healed_at.is_none() && console(&mut g, "GetAV", &["Health"]) >= full {
            healed_at = Some(frame);
        }
    }
    let healed_at = healed_at.expect("the guest is healed");
    eprintln!("healed after {healed_at} frames");
    assert!(healed_at > 60 * 5, "after the doctor's procedure, not at once: frame {healed_at}");

    // Paid and cured for good: nothing of it is the host's story.
    assert!(g.coop_story.is_empty(), "the guest's purchase is its own: {:?}", g.coop_story);
    // The doctor's script runs out.
    for _ in 0..60 * 15 {
        g.tick();
    }
    assert!(!g.guest_own_refs.contains_key(&doctor), "the doctor's script stops running in the guest's game");
}

/// Over the masters' own NPCs, a guest in conversation with a doctor is offered the
/// doctor's service lines and nothing else of the story, and the repair and crafting lines
/// are the guest's too (docs/spec-notes/coop-guest-services.md).
#[test]
fn a_guest_talking_to_a_masters_doctor_is_offered_only_services_and_goodbye() {
    use fnv_game::dialogue::Choice;
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut g = guest(&l);
    let doctors = g.coop_services().doctors.clone();
    let lines = g.guest_lines().clone();
    // Every line that opens the repair or crafting menu is a guest's.
    let opens = |d: &fnv_game::data::InfoDef, op: u16| {
        d.begin.into_iter().chain(d.end).any(|u| {
            let mut n = std::collections::BTreeMap::new();
            fnv_game::intro::calls(&l.data.unit(u).program, &mut n);
            n.contains_key(&op)
        })
    };
    let (repair, recipe): (Vec<_>, Vec<_>) = (
        l.data.infos.iter().filter(|(_, d)| opens(d, 0x117A)).map(|(i, _)| *i).collect(),
        l.data.infos.iter().filter(|(_, d)| opens(d, 0x1250)).map(|(i, _)| *i).collect(),
    );
    eprintln!("{} repair lines, {} crafting lines, {} service lines, {} guest lines", repair.len(), recipe.len(), g.coop_services().lines.len(), lines.len());
    assert!(!repair.is_empty(), "the masters have repair lines");
    assert!(repair.iter().chain(&recipe).all(|i| lines.contains(i)), "a guest is offered every repair and crafting line");
    // A shop's keeper reaches the barter only through topics its lines add: Cliff
    // Briscoe's first line (INFO 0x0008D08E) adds the topic of INFO 0x00090A73, which adds
    // the line whose begin script opens the barter (0x0008D08B) [observed: `fnvtool esm decode`, INFO records].
    for i in [0x0008D08E, 0x00090A73, 0x0008D08B] {
        assert!(lines.contains(&FormId(i)), "0x{i:08X} leads to Cliff Briscoe's barter");
    }
    // No guest line outside the doctor service seeds moves a story, the trade menus' lines
    // included (a repair or crafting line that also sets a stage would be caught): none calls SetStage on a quest but the doctors' (a quest's reward that adds a
    // shop's topic is not a guest line).
    let doctor_quests = &g.coop_services().quests;
    // A doctor's object script (run in a guest's game while it sees to the guest) names no
    // quest but the doctors'.
    assert!(!g.coop_services().scripts.is_empty());
    for s in &g.coop_services().scripts {
        let u = *l.data.scripts.get(s).unwrap();
        for q in fnv_game::coop_services::game_mode_quests_named(&l.data, u).expect("a doctor script reads whole") {
            assert!(doctor_quests.contains(&q), "doctor script {s:?} names the story quest {q:?} in its GameMode block");
        }
    }
    let mut leaks = Vec::new();
    for i in &lines {
        let Some(d) = l.data.infos.get(i) else { continue };
        if g.coop_services().lines.contains(i) {
            continue;
        }
        let mut n = std::collections::BTreeMap::new();
        for u in d.begin.into_iter().chain(d.end) {
            fnv_game::intro::calls(&l.data.unit(u).program, &mut n);
        }
        if !n.contains_key(&0x1039) {
            continue;
        }
        let named = d.begin.into_iter().chain(d.end).flat_map(|u| l.data.unit(u).unit.refs.iter().cloned()).filter_map(|r| match r {
            fnv_script::unit::RefSlot::Form(f) if l.data.quests.contains_key(&FormId(f)) => Some(FormId(f)),
            _ => None,
        });
        if named.into_iter().any(|q| !doctor_quests.contains(&q)) {
            leaks.push(*i);
        }
    }
    assert!(leaks.is_empty(), "guest lines that set a story quest's stage: {leaks:X?}");
    // The doctors placed in the world: those that talk offer only services and Goodbye.
    let goodbye = l.data.goodbye;
    // Hurt, irradiated and with caps: a doctor's lines ask for it.
    console(&mut g, "AddItem", &["Caps001", "500"]);
    console(&mut g, "DamageAV", &["Health", "40"]);
    console(&mut g, "DamageAV", &["RadiationRads", "300"]);
    let (mut talked, mut with_service) = (0, 0);
    for (r, p) in l.refs.refs.iter().filter(|(_, p)| doctors.contains(&p.base)) {
        g.world.set_enabled(*r, true).ok();
        if g.start_dialogue(*r, None).is_err() {
            g.end_dialogue();
            continue;
        }
        for _ in 0..20_000 {
            if g.dialogue.as_ref().is_none_or(|c| !c.choices.is_empty()) {
                break;
            }
            g.tick();
        }
        let choices: Vec<Choice> = g.dialogue_choices().to_vec();
        if !choices.is_empty() {
            talked += 1;
            with_service += usize::from(choices.iter().any(|c| !c.goodbye && Some(c.topic) != goodbye && lines.contains(&c.info)));
            for c in &choices {
                assert!(lines.contains(&c.info) || Some(c.topic) == goodbye || c.goodbye, "{} offers a guest {c:?}", l.data.name(p.base));
            }
        }
        g.end_dialogue();
    }
    eprintln!("{talked} doctors talked to a guest, {with_service} offered a service");
    assert!(talked > 0 && with_service > 0, "a guest can buy a doctor's service");
}

/// The first town's doctor (REF base 0x00104C0C) has a story of his own besides the procedure
/// a guest pays for, in other blocks of his script: his heal line (INFO 0x001674B0, topic
/// DoctorMedical66YES) is still a service a guest is offered [observed: `fnvtool esm decode`, INFO 0x001674B0].
#[test]
fn a_guest_is_offered_the_heal_of_a_doctor_with_a_story_of_his_own() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let g = guest(&l);
    assert!(g.coop_services().doctors.contains(&FormId(0x0010_4C0C)), "the doctor with a story is a doctor");
    assert!(g.coop_services().lines.contains(&FormId(0x0016_74B0)), "his heal line is a service");
    assert!(g.guest_lines().contains(&FormId(0x0016_74B0)), "a guest is offered it");
}

/// The New Vegas clinic's doctor (NPC_ 0x000EC7A3) keeps her heal and implants under her own
/// talk quest (QUST 0x001474CB), not a doctors' quest: her paid heal lines (INFO 0x0014CCC0,
/// 0x0014CCBB, 0x0014CCB9) and an implant line (INFO 0x0014C128) are services, and the heal topic's
/// lines that lead to them (INFO 0x0014CCCC at 33-66% health) are a guest's. Their timer quest
/// (QUST 0x00176ACB) is a procedure's [observed: `fnvtool dialogue lines --quest vDialogueMedicalClinic`,
/// `fnvtool script decompile --form` of those INFO and QUST records; pair runs n95k and n95h, 2026-12-09].
#[test]
fn a_guest_is_offered_a_clinic_doctors_heal_and_implants_under_her_own_quest() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let g = guest(&l);
    let s = g.coop_services();
    assert!(s.doctors.contains(&FormId(0x000E_C7A3)), "the clinic's doctor is a doctor");
    assert!(s.procedures.contains(&FormId(0x0017_6ACB)), "the timer quest: {:X?}", s.procedures);
    assert!(s.talk_state.contains(&FormId(0x0014_74CB)), "her talk quest holds only her talk's state");
    for i in [0x0014_CCC0, 0x0014_CCBB, 0x0014_CCB9, 0x0014_C128] {
        assert!(s.lines.contains(&FormId(i)), "0x{i:08X} is a service");
    }
    for i in [0x0014_CCCB, 0x0014_CCCC, 0x0014_CCCD, 0x0014_CCC0, 0x0014_C128] {
        assert!(g.guest_lines().contains(&FormId(i)), "0x{i:08X} is a guest's");
    }
}

/// The Tops casino's greeter (VTopsGreeter1REF, 0x00128594) checks the player's weapons by her
/// lines' end scripts (INFO 0x00128585, 0x0012857F, 0x0016230D): each activates a frisking
/// trigger (REFR 0x001287E8 or 0x001287E9) whose script puts the player's weapons into a
/// container (0x00127D84) and gives them back from it (SCPT 0x001287E2, 0x001287E3), writes
/// only her talk quest's state (VDialogueTops, QUST 0x00128588) and starts the casino's watch
/// (QUST 0x001292AC) [observed: `fnvtool dialogue lines --quest VDialogueTops`, `fnvtool script
/// decompile --form` of those records; pair run n95l2, 2026-12-10, where a guest got "nothing
/// to trade or play"]. A guest is offered them; what the check does with its weapons is the
/// casino checkpoint's (`Game::coop_check_in`, `Game::coop_check_out`).
#[test]
fn a_guest_is_offered_a_casino_greeters_weapon_check() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let g = guest(&l);
    let s = g.coop_services();
    for c in [0x0012_87E2, 0x0012_87E3] {
        assert!(s.checkpoints.contains(&FormId(c)), "0x{c:08X} is a checkpoint: {:X?}", s.checkpoints);
    }
    assert!(s.watches.contains(&FormId(0x0012_92AC)), "the casino's watch: {:X?}", s.watches);
    assert!(s.talk_state.contains(&FormId(0x0012_8588)), "the greeter's talk quest holds only her talk's state");
    for i in [0x0012_8585, 0x0012_857F, 0x0016_230D] {
        assert!(s.lines.contains(&FormId(i)), "0x{i:08X} is a service");
    }
    for i in [0x0012_8585, 0x0012_857F, 0x0016_230D, 0x0012_8580, 0x0012_8582] {
        assert!(g.guest_lines().contains(&FormId(i)), "0x{i:08X} is a guest's");
    }
}

/// The Tops greeter's check when the guest is alone. Her frisking trigger
/// (REFR 0x001287E8, SCPT 0x001287E2)
/// puts the player's weapons into the casino's locker (TopsWeaponLockerREF, 0x00127D84) and
/// a companion's into its own (TopsCompanionLocker1REF, 0x00128595, Boone's
/// CraigBooneREF 0x00096BCE among them) [observed: FalloutNV.esm SCPT 0x001287E2]. Those
/// lockers are the host's. The guest's checkpoint holds its weapons locally until
/// the exit door (REFR 0x0012858F, SCPT 0x001287E4) activates the trigger as the player.
#[test]
fn a_guests_casino_check_takes_nothing_into_the_hosts_lockers() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut g = guest(&l);
    let (greeter, frisk, locker) = (FormId(0x0012_8594), FormId(0x0012_87E8), FormId(0x0012_7D84));
    let (boone, companion_locker) = (FormId(0x0009_6BCE), FormId(0x0012_8595));
    let pistol = l.data.edids["weapnv9mmpistol"];
    let count = |g: &mut Game, who: FormId| g.world.item_count(who, pistol).unwrap_or(0);
    g.world.add_item(FormId::PLAYER_REF, pistol, 2).unwrap();
    g.world.add_item(locker, pistol, 1).unwrap();
    g.world.add_item(companion_locker, pistol, 1).unwrap();
    g.world.add_item(boone, pistol, 1).unwrap();
    let (in_locker, in_companion_locker, boones) = (count(&mut g, locker), count(&mut g, companion_locker), count(&mut g, boone));
    g.activate(greeter, frisk, ActMode::Block).unwrap();
    let held = g.coop_checked.get(&locker).is_some_and(|h| h.iter().any(|(i, ..)| *i == pistol));
    assert_eq!(count(&mut g, FormId::PLAYER_REF), 0, "the frisk takes the guest's pistol");
    assert!(held, "the guest's checkpoint holds the pistol");
    assert_eq!(count(&mut g, locker), in_locker, "nothing of the guest's goes into the host's locker");
    assert_eq!(g.coop_check_in(locker, 40, None), 0, "a repeated check takes nothing twice");
    g.activate(FormId::PLAYER_REF, FormId(0x0012_858F), ActMode::Hand).unwrap();
    assert!(!g.coop_checked.contains_key(&locker));
    assert_eq!(count(&mut g, FormId::PLAYER_REF), 2, "the door returns both pistols");
    g.activate(FormId::PLAYER_REF, frisk, ActMode::Block).unwrap();
    assert_eq!(count(&mut g, FormId::PLAYER_REF), 2, "a repeated return gives nothing twice");
    assert_eq!(count(&mut g, locker), in_locker, "the host's locker stays untouched");
    assert!(g.coop_checkpoints.is_empty());
    let args: Vec<String> = ["TopsCompanionLocker1REF", "1", "0", "40"].iter().map(|s| s.to_string()).collect();
    call_words(&mut g, Some(boone), "RemoveAllTypedItems", &args, "test").unwrap();
    assert_eq!(count(&mut g, boone), boones, "the host's companion keeps its own");
    assert_eq!(count(&mut g, companion_locker), in_companion_locker, "and its locker gets nothing in the guest's game");
}
