//! A co-op guest's conversation with a service NPC (`fnv_game::Game::guest_lines`, `fnv_game::coop_services`): in the default
//! mode a guest may use a doctor's heal and rad removal and a vendor's repair, and nothing of the story, and each acts on the guest's own character and
//! caps. A synthetic plugin built in memory (a doctor built the way the masters' are, docs/spec-notes/coop-guest-services.md); no game data. The scripts are
//! compiled from source by NVForever's compiler.

use crate::common;

use common::{group, record, sub, tes4, top, z};
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::data::{info_flag, topic_type};
use fnv_game::functions::console::call_words;
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::compile::{compile, Env, FormInfo};
use fnv_script::unit::{RefSlot, VarType};
use fnv_script::vm::Value;
use fnv_script::{FunctionTable, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CASH: u32 = 0x700;
/// The doctors' quest: no objectives, stage 40 heals the player, stage 70 removes rads (the test's own numbers).
const DOC_QUEST: u32 = 0x910;
/// A story quest a doctor's line also moves.
const STORY_QUEST: u32 = 0x911;
/// The quest the lines belong to.
const TALK_QUEST: u32 = 0x900;
const DOCTOR: u32 = 0x920;
const DOCTOR_SCRIPT: u32 = 0x921;
/// An object script that sets a doctor quest's stage and a story quest's: not a doctor's.
const MIXED_SCRIPT: u32 = 0x922;
/// A script whose GameMode block only writes a story quest's variable (`set TStoryQ.seen to 1`) beside the doctors' stage.
const VARSET_SCRIPT: u32 = 0x923;
const DOCTOR_REF: u32 = 0x320;
const CELL: u32 = 0x200;
const GREETING: u32 = 0x930;
const GOODBYE: u32 = 0x931;
const T_HEAL: u32 = 0x932;
const T_RADS: u32 = 0x933;
const T_REPAIR: u32 = 0x934;
const T_STORY: u32 = 0x935;
const I_HELLO: u32 = 0xA01;
const I_BYE: u32 = 0xA02;
const I_HEAL: u32 = 0xA03;
const I_RADS: u32 = 0xA04;
const I_REPAIR: u32 = 0xA05;
const I_STORY: u32 = 0xA06;
/// A shop's chain, as a gift shop's keeper has it: a top-level topic that adds a second
/// topic, whose line adds the topic that opens the barter.
const T_SELL: u32 = 0x936;
const T_GUNS: u32 = 0x937;
const T_STORE: u32 = 0x938;
const I_SELL: u32 = 0xA07;
const I_GUNS: u32 = 0xA08;
const I_STORE: u32 = 0xA09;
/// A quest's reward line: it moves a story quest and also adds the shop's second topic.
const T_REWARD: u32 = 0x939;
const I_REWARD: u32 = 0xA0A;
/// A clinic's doctor keeps her own services under her talk quest (module notes of
/// `fnv_game::coop_services`): a heal topic whose line offers the paid heal, and an implant.
const T_WOUNDED: u32 = 0x93A;
const T_PAY_HEAL: u32 = 0x93B;
const T_IMPLANT: u32 = 0x93C;
/// Lines said by the doctor that look like services but are the story's: one starts a
/// story quest, one writes a story quest's variable.
const T_START_STORY: u32 = 0x93D;
const T_STORY_VAR: u32 = 0x93E;
const I_WOUNDED: u32 = 0xA0B;
const I_PAY_HEAL: u32 = 0xA0C;
const I_IMPLANT: u32 = 0xA0D;
const I_START_STORY: u32 = 0xA0E;
const I_STORY_VAR: u32 = 0xA0F;
/// The procedure's timer quest: no stages, its script waits and gives the controls back.
const TIMER_QUEST: u32 = 0x912;
const TIMER_SCRIPT: u32 = 0x924;
/// The talk quest's script: variables only.
const TALK_SCRIPT: u32 = 0x925;
const IMPLANT_PERK: u32 = 0x940;

/// The doctor's own script, shaped like the masters' doctors': a line sets Variable01, and the
/// script sets the quest's stage that heals. Every script here is written for the test.
/// The procedure is its GameMode block; its OnDeath block moves a story quest, as the script of a
/// doctor with a story of his own does (the first town's): he is still a doctor.
const DOCTOR_SRC: &str = "scn TDoctorScript\nbegin GameMode\n  if GetActorValue Variable01 == 1\n    SetStage TDocQ 40\n    SetActorValue Variable01 3\n  endif\nend\nbegin OnDeath\n  SetStage TStoryQ 10\nend\n";
const MIXED_SRC: &str = "scn TMixedScript
begin GameMode
  SetStage TDocQ 40
  SetStage TStoryQ 10
end
";
const VARSET_SRC: &str = "scn TVarSetScript
begin GameMode
  SetStage TDocQ 40
  set TStoryQ.seen to 1
end
";
const HEAL_SRC: &str = "player.RemoveItem TCash 60
SetActorValue Variable01 1
";
const RADS_SRC: &str = "player.RemoveItem TCash 90
SetStage TDocQ 70
";
const STORE_SRC: &str = "ShowBarterMenu
";
const REPAIR_SRC: &str = "ShowRepairMenu
";
const STORY_SRC: &str = "SetStage TStoryQ 10
";
const HEAL_STAGE_SRC: &str = "player.ResetHealth
";
const RADS_STAGE_SRC: &str = "player.RestoreAV RadiationRads 500
";
const TALK_SRC: &str = "scn TClinicTalkScript\nshort implants\n";
const TIMER_SRC: &str = "scn TTimerScript
short started
float left
begin GameMode
  if started == 0
    set left to 2
    set started to 1
  endif
  set left to left - GetSecondsPassed
  if left <= 0
    EnablePlayerControls
    set started to 0
    StopQuest TTimerQ
  endif
end
";
const PAY_HEAL_SRC: &str = "DisablePlayerControls
StartQuest TTimerQ
SetActorValue Variable01 1
player.RemoveItem TCash 50
";
const IMPLANT_SRC: &str = "player.AddPerk TImplant
player.RemoveItem TCash 400
set TClinicTalk.implants to TClinicTalk.implants + 1
DisablePlayerControls
StartQuest TTimerQ
";
const START_STORY_SRC: &str = "SetActorValue Variable01 1
StartQuest TStoryQ
";
const STORY_VAR_SRC: &str = "player.RemoveItem TCash 10
SetActorValue Variable01 1
set TStoryQ.seen to 1
";

/// The names the scripts use.
struct Names;

impl Env for Names {
    fn form(&self, editor_id: &str) -> Option<FormInfo> {
        match editor_id.to_ascii_lowercase().as_str() {
            "tdocq" => Some(FormInfo { form: DOC_QUEST, sig: *b"QUST" }),
            "tstoryq" => Some(FormInfo { form: STORY_QUEST, sig: *b"QUST" }),
            "tcash" => Some(FormInfo { form: CASH, sig: *b"MISC" }),
            "player" => Some(FormInfo { form: 0x14, sig: *b"REFR" }),
            "tclinictalk" => Some(FormInfo { form: TALK_QUEST, sig: *b"QUST" }),
            "ttimerq" => Some(FormInfo { form: TIMER_QUEST, sig: *b"QUST" }),
            "timplant" => Some(FormInfo { form: IMPLANT_PERK, sig: *b"PERK" }),
            _ => None,
        }
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        match form {
            DOC_QUEST | STORY_QUEST | TALK_QUEST | TIMER_QUEST => Some(FormInfo { form, sig: *b"QUST" }),
            IMPLANT_PERK => Some(FormInfo { form, sig: *b"PERK" }),
            CASH => Some(FormInfo { form, sig: *b"MISC" }),
            0x14 => Some(FormInfo { form, sig: *b"REFR" }),
            _ => None,
        }
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        match form {
            DOC_QUEST => Some("TDocQ".to_string()),
            STORY_QUEST => Some("TStoryQ".to_string()),
            TALK_QUEST => Some("TClinicTalk".to_string()),
            TIMER_QUEST => Some("TTimerQ".to_string()),
            IMPLANT_PERK => Some("TImplant".to_string()),
            CASH => Some("TCash".to_string()),
            _ => None,
        }
    }
    fn local_form(&self, local: u32) -> Option<u32> {
        Some(local)
    }
    fn script_vars(&self, form: u32) -> Option<Vec<VarDecl>> {
        match form {
            STORY_QUEST => Some(vec![VarDecl { index: 1, name: "seen".to_string(), ty: VarType::Int }]),
            TALK_QUEST => Some(vec![VarDecl { index: 1, name: "implants".to_string(), ty: VarType::Int }]),
            _ => None,
        }
    }
}

/// SCHR, SCDA, SCTX and the references of a unit compiled from `src`.
fn unit(table: &FunctionTable, kind: u16, src: &str) -> Vec<Subrecord> {
    let c = compile(src, table, &Names, None);
    assert!(c.errors().next().is_none(), "{src}: {:?}", c.diags);
    let mut schr = vec![0u8; 4];
    schr.extend((c.refs.len() as u32).to_le_bytes());
    schr.extend((c.bytes.len() as u32).to_le_bytes());
    schr.extend((c.variables.len() as u32).to_le_bytes());
    schr.extend(kind.to_le_bytes());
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
        if let RefSlot::Form(f) = r {
            out.push(sub(b"SCRO", f.to_le_bytes().to_vec()));
        }
    }
    out
}

fn u32b(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// A line of the doctor: its end script compiled from `end`, offering `choices`.
fn info(table: &FunctionTable, id: u32, flags: u16, text: &str, choices: &[u32], end: Option<&str>) -> Vec<u8> {
    info_adding(table, id, flags, text, choices, &[], end)
}

/// As [`info`], and saying it adds the topics `adds` to those the player knows.
fn info_adding(table: &FunctionTable, id: u32, flags: u16, text: &str, choices: &[u32], adds: &[u32], end: Option<&str>) -> Vec<u8> {
    let trdt = [u32b(0), u32b(50), vec![0; 4], vec![1, 0, 0, 0], u32b(0), vec![0; 4]].concat();
    let mut s = vec![sub(b"DATA", vec![0, 0, flags as u8, (flags >> 8) as u8]), sub(b"QSTI", u32b(TALK_QUEST))];
    s.extend([sub(b"TRDT", trdt), sub(b"NAM1", z(text)), sub(b"NAM2", z("")), sub(b"NAM3", z(""))]);
    s.extend(choices.iter().map(|t| sub(b"TCLT", u32b(*t))));
    s.extend(adds.iter().map(|t| sub(b"NAME", u32b(*t))));
    s.extend(unit(table, 0, "scn TEmpty\nbegin Function {}\nend\n"));
    s.push(sub(b"NEXT", vec![]));
    match end {
        Some(src) => s.extend(unit(table, 0, src)),
        None => s.extend(unit(table, 0, "scn TEmpty\nbegin Function {}\nend\n")),
    }
    s.push(sub(b"ANAM", u32b(DOCTOR)));
    record(b"INFO", 0, id, &s)
}

fn topic(id: u32, edid: &str, ty: u8, flags: u8, lines: Vec<u8>) -> Vec<u8> {
    let s = [sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![ty, flags])];
    [record(b"DIAL", 0, id, &s), group(id.to_le_bytes(), 7, &lines)].concat()
}

fn quest(table: &FunctionTable, id: u32, edid: &str, stages: &[(i16, &str)]) -> Vec<u8> {
    // Start game enabled, so its lines are said.
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"DATA", [vec![1u8, 50, 0, 0], 5.0f32.to_le_bytes().to_vec()].concat())];
    for (i, src) in stages {
        subs.push(sub(b"INDX", i.to_le_bytes().to_vec()));
        subs.push(sub(b"QSDT", vec![0]));
        if !src.is_empty() {
            subs.extend(unit(table, 0, src));
        }
    }
    record(b"QUST", 0, id, &subs)
}

/// A quest with no stages run by script `script`, started with the game or not.
fn scripted_quest(id: u32, edid: &str, script: u32, running: bool) -> Vec<u8> {
    let subs = [sub(b"EDID", z(edid)), sub(b"SCRI", u32b(script)), sub(b"DATA", [vec![u8::from(running), 50, 0, 0], 5.0f32.to_le_bytes().to_vec()].concat())];
    record(b"QUST", 0, id, &subs)
}

fn plugin(table: &FunctionTable) -> Vec<u8> {
    let misc = record(b"MISC", 0, CASH, &[sub(b"EDID", z("TCash")), sub(b"DATA", [1i32.to_le_bytes(), 0f32.to_le_bytes()].concat())]);
    let scpt = [record(b"SCPT", 0, DOCTOR_SCRIPT, &[vec![sub(b"EDID", z("TDoctorScript"))], unit(table, 0, DOCTOR_SRC)].concat()),
        record(b"SCPT", 0, MIXED_SCRIPT, &[vec![sub(b"EDID", z("TMixedScript"))], unit(table, 0, MIXED_SRC)].concat()),
        record(b"SCPT", 0, VARSET_SCRIPT, &[vec![sub(b"EDID", z("TVarSetScript"))], unit(table, 0, VARSET_SRC)].concat()),
        record(b"SCPT", 0, TALK_SCRIPT, &[vec![sub(b"EDID", z("TClinicTalkScript"))], unit(table, 1, TALK_SRC)].concat()),
        record(b"SCPT", 0, TIMER_SCRIPT, &[vec![sub(b"EDID", z("TTimerScript"))], unit(table, 1, TIMER_SRC)].concat()),
    ]
    .concat();
    let quests = [
        // The talking quest of the lines, a doctors' quest and a story quest.
        scripted_quest(TALK_QUEST, "TClinicTalk", TALK_SCRIPT, true),
        scripted_quest(TIMER_QUEST, "TTimerQ", TIMER_SCRIPT, false),
        quest(table, DOC_QUEST, "TDocQ", &[(40, HEAL_STAGE_SRC), (70, RADS_STAGE_SRC)]),
        quest(table, STORY_QUEST, "TStoryQ", &[(10, "")]),
    ]
    .concat();
    // The player's base form, whose reference carries the player's inventory, and the doctor.
    let perk = record(b"PERK", 0, IMPLANT_PERK, &[sub(b"EDID", z("TImplant"))]);
    let npc = [
        record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]),
        record(b"NPC_", 0, DOCTOR, &[sub(b"EDID", z("TDoctor")), sub(b"SCRI", u32b(DOCTOR_SCRIPT))]),
    ]
    .concat();
    let dial = [
        topic(GREETING, "GREETING", topic_type::TOPIC, 0, info(table, I_HELLO, 0, "Welcome", &[T_SELL, T_HEAL, T_RADS, T_REPAIR, T_STORY, T_WOUNDED, T_IMPLANT, T_START_STORY, T_STORY_VAR], None)),
        topic(GOODBYE, "GOODBYE", topic_type::CONVERSATION, 0, info(table, I_BYE, info_flag::GOODBYE, "Take care", &[], None)),
        topic(T_HEAL, "TestHeal", topic_type::TOPIC, 0, info(table, I_HEAL, 0, "Hold still", &[], Some(HEAL_SRC))),
        topic(T_RADS, "TestRads", topic_type::TOPIC, 0, info(table, I_RADS, 0, "Drink this", &[], Some(RADS_SRC))),
        topic(T_REPAIR, "TestRepair", topic_type::TOPIC, 0, info(table, I_REPAIR, 0, "Let me see it", &[], Some(REPAIR_SRC))),
        // The barter chain: reached through topics each line adds.
        topic(T_SELL, "TestSell", topic_type::TOPIC, 2, info_adding(table, I_SELL, 0, "Guns, mostly", &[], &[T_GUNS], None)),
        topic(T_GUNS, "TestGuns", topic_type::TOPIC, 0, info_adding(table, I_GUNS, 0, "Maybe a few", &[], &[T_STORE], None)),
        topic(T_STORE, "TestStore", topic_type::TOPIC, 0, info(table, I_STORE, 0, "Have a look", &[], Some(STORE_SRC))),
        // A quest's reward: it sets a story stage and adds the shop's second topic.
        topic(T_REWARD, "TestReward", topic_type::TOPIC, 0, info_adding(table, I_REWARD, 0, "Your reward", &[], &[T_GUNS], Some(STORY_SRC))),
        // The clinic's own heal: a topic whose line offers the paid heal, and an implant.
        topic(T_WOUNDED, "TestWounded", topic_type::TOPIC, 0, info(table, I_WOUNDED, 0, "Let me look", &[T_PAY_HEAL], None)),
        topic(T_PAY_HEAL, "TestPayHeal", topic_type::TOPIC, 0, info(table, I_PAY_HEAL, info_flag::GOODBYE, "Lie down", &[], Some(PAY_HEAL_SRC))),
        topic(T_IMPLANT, "TestImplant", topic_type::TOPIC, 0, info(table, I_IMPLANT, info_flag::GOODBYE, "Count back from ten", &[], Some(IMPLANT_SRC))),
        topic(T_START_STORY, "TestStartStory", topic_type::TOPIC, 0, info(table, I_START_STORY, 0, "Follow me", &[], Some(START_STORY_SRC))),
        topic(T_STORY_VAR, "TestStoryVar", topic_type::TOPIC, 0, info(table, I_STORY_VAR, 0, "I heard", &[], Some(STORY_VAR_SRC))),
        // A line of the story, said by the same doctor.
        topic(T_STORY, "TestStory", topic_type::TOPIC, 0, info(table, I_STORY, 0, "About the boss", &[], Some(STORY_SRC))),
    ]
    .concat();
    let placed = record(b"ACHR", 0, DOCTOR_REF, &[sub(b"EDID", z("TDoctorREF")), sub(b"NAME", u32b(DOCTOR)), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TClinic"))]);
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &placed));
    [
        tes4(),
        top(b"MISC", &misc),
        top(b"SCPT", &scpt),
        top(b"PERK", &perk),
        top(b"NPC_", &npc),
        top(b"QUST", &quests),
        top(b"DIAL", &dial),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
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
    let plugins = vec![Plugin::parse(&bytes, "Clinic.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    assert!(data.issues.is_empty(), "{:?}", data.issues);
    Fixture { data, forms, refs }
}

/// A game in the clinic: a replication guest's (`world_logic_off`) or the host's own.
fn game(f: &Fixture, guest: bool) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.coop_guest = guest;
    g.world_logic_off = guest;
    g.world.get(doctor()).unwrap().cell = Some(FormId(CELL));
    g
}

fn doctor() -> FormId {
    FormId(DOCTOR_REF)
}

fn listen(g: &mut Game) {
    for _ in 0..20_000 {
        if g.dialogue.as_ref().is_none_or(|c| !c.choices.is_empty()) {
            return;
        }
        g.tick();
    }
    panic!("the doctor never stopped speaking");
}

fn offered(g: &Game) -> Vec<u32> {
    g.dialogue_choices().iter().map(|c| c.topic.0).collect()
}

fn sorted(mut v: Vec<u32>) -> Vec<u32> {
    v.sort();
    v
}

fn pick(g: &mut Game, topic: u32) {
    let i = g.dialogue_choices().iter().position(|c| c.topic.0 == topic).unwrap_or_else(|| panic!("0x{topic:X} is not offered: {:X?}", offered(g)));
    g.choose(i).unwrap();
}

fn console(g: &mut Game, func: &str, args: &[&str]) -> f64 {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    match call_words(g, Some(FormId::PLAYER_REF), func, &args, "test").unwrap_or_else(|e| panic!("{func}: {e}")).value {
        Value::Num(n) => n,
        _ => 0.0,
    }
}

fn caps(g: &mut Game) -> i32 {
    g.world.item_count(FormId::PLAYER_REF, FormId(CASH)).unwrap_or(0)
}

/// The conversation's topics at the doctor's opening choices.
fn open(g: &mut Game) {
    g.start_dialogue(doctor(), None).unwrap();
    listen(g);
}

#[test]
fn the_data_finds_the_doctors_service_lines_and_the_repair_line() {
    let f = fixture();
    let g = game(&f, true);
    let s = g.coop_services();
    assert!(s.quests.contains(&FormId(DOC_QUEST)), "the doctors' quest: {:X?}", s.quests);
    assert!(!s.quests.contains(&FormId(STORY_QUEST)));
    assert!(s.doctors.contains(&FormId(DOCTOR)), "the doctor: {:X?}", s.doctors);
    assert!(s.scripts.contains(&FormId(DOCTOR_SCRIPT)) && !s.scripts.contains(&FormId(MIXED_SCRIPT)), "a script that also moves a story quest is no doctor's: {:X?}", s.scripts);
    assert!(!s.scripts.contains(&FormId(VARSET_SCRIPT)), "a script that writes a story quest's variable is no doctor's: {:X?}", s.scripts);
    assert!(s.lines.contains(&FormId(I_HEAL)) && s.lines.contains(&FormId(I_RADS)), "{:X?}", s.lines);
    assert!(!s.lines.contains(&FormId(I_STORY)), "a line of the story is no service");
    let lines = g.guest_lines();
    for i in [I_HEAL, I_RADS, I_REPAIR] {
        assert!(lines.contains(&FormId(i)), "0x{i:X} is offered to a guest");
    }
    assert!(!lines.contains(&FormId(I_STORY)));
}

#[test]
fn a_guest_is_offered_the_doctors_services_and_repair_and_no_quest_topic() {
    let f = fixture();
    // The host is offered all of it.
    let mut host = game(&f, false);
    open(&mut host);
    assert_eq!(sorted(offered(&host)), sorted(vec![T_SELL, T_HEAL, T_RADS, T_REPAIR, T_STORY, T_WOUNDED, T_IMPLANT, T_START_STORY, T_STORY_VAR]));
    // A guest: the services, repair and Goodbye; not the story's.
    let mut g = game(&f, true);
    assert!(g.guest_can_talk(doctor()));
    open(&mut g);
    let seen: Vec<u32> = offered(&g).into_iter().filter(|t| *t != GOODBYE).collect();
    assert_eq!(sorted(seen), sorted(vec![T_SELL, T_HEAL, T_RADS, T_REPAIR, T_WOUNDED, T_IMPLANT]));
}

#[test]
fn a_guests_heal_heals_the_guest_and_charges_the_guest() {
    let f = fixture();
    let mut g = game(&f, true);
    console(&mut g, "AddItem", &["TCash", "500"]);
    console(&mut g, "SetAV", &["Health", "100"]);
    let full = console(&mut g, "GetAV", &["Health"]);
    console(&mut g, "DamageAV", &["Health", "40"]);
    let hurt = console(&mut g, "GetAV", &["Health"]);
    assert!(hurt < full, "the guest is hurt: {hurt}/{full}");
    let before = caps(&mut g);
    open(&mut g);
    pick(&mut g, T_HEAL);
    listen(&mut g);
    assert_eq!(caps(&mut g), before - 60, "the guest paid from its own caps");
    // The doctor's own script, run in the guest's game, heals the guest once the
    // conversation is over (the game is held while it goes on).
    g.end_dialogue();
    assert!(g.guest_own_refs.contains_key(&doctor()), "the doctor's script runs in the guest's game");
    for _ in 0..60 * 5 {
        g.tick();
        if console(&mut g, "GetAV", &["Health"]) >= full {
            break;
        }
    }
    assert_eq!(console(&mut g, "GetAV", &["Health"]), full, "the guest is healed");
    // It was the guest's own: nothing of it is a story to undo.
    assert_eq!(caps(&mut g), before - 60);
}

#[test]
fn a_guests_rad_removal_clears_the_guests_rads_and_charges_the_guest() {
    let f = fixture();
    let mut g = game(&f, true);
    console(&mut g, "AddItem", &["TCash", "500"]);
    console(&mut g, "DamageAV", &["RadiationRads", "300"]);
    assert!(console(&mut g, "GetAV", &["RadiationRads"]) >= 300.0);
    let before = caps(&mut g);
    open(&mut g);
    pick(&mut g, T_RADS);
    listen(&mut g);
    assert_eq!(caps(&mut g), before - 90);
    assert_eq!(console(&mut g, "GetAV", &["RadiationRads"]), 0.0);
}

#[test]
fn a_guests_repair_line_opens_the_repair_menu_in_the_guests_game() {
    use fnv_game::repair::{RepairRequest, REPAIR_SERVICES_MENU};
    let f = fixture();
    let mut g = game(&f, true);
    open(&mut g);
    pick(&mut g, T_REPAIR);
    for _ in 0..20_000 {
        if g.menu.is_some() {
            break;
        }
        g.tick();
    }
    // The menu is the guest's: it lists the guest's own items and takes the guest's caps
    // (`nvf_play::repair`, on the player of the game that opened it).
    assert_eq!(g.menu, Some(REPAIR_SERVICES_MENU));
    assert_eq!(g.repair_requests, vec![RepairRequest { vendor: doctor() }]);
}

#[test]
fn a_guest_reaches_a_shops_barter_through_the_topics_its_lines_add() {
    let f = fixture();
    let g = game(&f, true);
    for i in [I_SELL, I_GUNS, I_STORE] {
        assert!(g.guest_lines().contains(&FormId(i)), "0x{i:X} leads to the barter, so a guest may choose it");
    }
    let mut g = game(&f, true);
    open(&mut g);
    assert!(offered(&g).contains(&T_SELL), "{:X?}", offered(&g));
    pick(&mut g, T_SELL);
    listen(&mut g);
    assert!(offered(&g).contains(&T_GUNS), "the topic the line added: {:X?}", offered(&g));
    pick(&mut g, T_GUNS);
    listen(&mut g);
    assert!(offered(&g).contains(&T_STORE), "{:X?}", offered(&g));
    assert!(!offered(&g).contains(&T_STORY));
}

/// A line whose scripts move a story quest does not become a guest's by adding a topic that
/// holds a guest line: the shop's second topic is added by a quest's reward as well.
#[test]
fn a_story_line_that_adds_the_shops_topic_is_not_a_guest_line() {
    let f = fixture();
    let g = game(&f, true);
    assert!(g.guest_lines().contains(&FormId(I_GUNS)), "the shop's own chain is a guest's");
    assert!(!g.guest_lines().contains(&FormId(I_REWARD)), "a line of SetStage on a story quest stays the host's");
    assert!(!g.guest_lines().contains(&FormId(I_STORY)));
}

/// The doctor a guest's line set going runs its GameMode procedure only: its OnHit and
/// OnDeath blocks, which move a story quest, do not run in the guest's game, and a
/// doctor that dies stops seeing to the guest.
#[test]
fn a_guests_doctor_runs_its_procedure_and_not_its_story_blocks() {
    let f = fixture();
    let mut g = game(&f, true);
    console(&mut g, "AddItem", &["TCash", "500"]);
    console(&mut g, "SetAV", &["Health", "100"]);
    let full = console(&mut g, "GetAV", &["Health"]);
    console(&mut g, "DamageAV", &["Health", "40"]);
    open(&mut g);
    pick(&mut g, T_HEAL);
    listen(&mut g);
    g.end_dialogue();
    assert!(g.guest_own_refs.contains_key(&doctor()));
    let story = console(&mut g, "GetStage", &["TStoryQ"]);
    // The host's fight kills the doctor before its procedure has run.
    assert!(g.kill(doctor(), None));
    for _ in 0..60 * 5 {
        g.tick();
    }
    assert!(!g.guest_own_refs.contains_key(&doctor()), "a dead doctor sees to nobody");
    assert!(console(&mut g, "GetAV", &["Health"]) < full, "its procedure did not run after its death");
    assert_eq!(console(&mut g, "GetStage", &["TStoryQ"]), story, "its OnDeath is the host's story, not the guest's");
}

/// A guest that leaves the co-op game while its doctor's procedure is running drops it:
/// nothing of it goes on.
#[test]
fn a_guest_that_leaves_mid_procedure_drops_the_doctors_script() {
    let f = fixture();
    let mut g = game(&f, true);
    console(&mut g, "AddItem", &["TCash", "500"]);
    console(&mut g, "SetAV", &["Health", "100"]);
    let full = console(&mut g, "GetAV", &["Health"]);
    console(&mut g, "DamageAV", &["Health", "40"]);
    open(&mut g);
    pick(&mut g, T_HEAL);
    listen(&mut g);
    g.end_dialogue();
    assert!(g.guest_own_refs.contains_key(&doctor()));
    g.coop_guest = false;
    for _ in 0..60 * 5 {
        g.tick();
    }
    assert!(g.guest_own_refs.is_empty(), "the procedure is dropped");
    assert!(console(&mut g, "GetAV", &["Health"]) < full, "nothing of it runs once the guest has left");
}

/// A vendor who is dead cannot be talked to, a guest's included.
#[test]
fn a_guest_cannot_talk_to_a_dead_vendor() {
    let f = fixture();
    let mut g = game(&f, true);
    assert!(g.kill(doctor(), None));
    assert!(g.start_dialogue(doctor(), None).is_err(), "a dead doctor offers no barter, repair or heal");
    assert!(g.dialogue.is_none());
}

/// A clinic's doctor keeps her heal and implants under her own talk quest, not a doctors'
/// quest: they are a guest's because of what they do (take the payment, set her actor value or
/// give an implant's perk, hold the controls for the procedure's timer, count in the talk's own
/// state). A line of hers that starts a story quest, or writes a story quest's variable, is not.
#[test]
fn a_doctors_services_under_her_own_talk_quest_are_a_guests() {
    let f = fixture();
    let g = game(&f, true);
    let s = g.coop_services();
    assert!(s.procedures.contains(&FormId(TIMER_QUEST)), "the timer quest: {:X?}", s.procedures);
    assert!(s.talk_state.contains(&FormId(TALK_QUEST)), "the talk quest: {:X?}", s.talk_state);
    for q in [STORY_QUEST, DOC_QUEST] {
        assert!(!s.procedures.contains(&FormId(q)) && !s.talk_state.contains(&FormId(q)), "0x{q:X} has stages");
    }
    assert!(s.lines.contains(&FormId(I_PAY_HEAL)) && s.lines.contains(&FormId(I_IMPLANT)), "{:X?}", s.lines);
    assert!(!s.lines.contains(&FormId(I_START_STORY)), "starting a story quest is the host's");
    assert!(!s.lines.contains(&FormId(I_STORY_VAR)), "writing a story quest's variable is the host's");
    let lines = g.guest_lines();
    for i in [I_WOUNDED, I_PAY_HEAL, I_IMPLANT] {
        assert!(lines.contains(&FormId(i)), "0x{i:X} is a guest's");
    }
    for i in [I_START_STORY, I_STORY_VAR] {
        assert!(!lines.contains(&FormId(i)), "0x{i:X} is the host's");
    }
}

/// Run the guest's game until the controls are back or the time runs out.
fn until_controls_back(g: &mut Game) {
    for _ in 0..60 * 10 {
        if console(g, "GetPlayerControlsDisabled", &[]) == 0.0 {
            return;
        }
        g.tick();
    }
}

/// The clinic's heal, as a guest: its wounded topic leads to the paid heal; the guest pays, the
/// doctor's own script heals it in its own game, and the procedure's timer gives its controls back.
#[test]
fn a_guest_is_healed_by_a_clinic_doctor_through_her_own_topics() {
    let f = fixture();
    let mut g = game(&f, true);
    console(&mut g, "AddItem", &["TCash", "500"]);
    console(&mut g, "SetAV", &["Health", "100"]);
    let full = console(&mut g, "GetAV", &["Health"]);
    console(&mut g, "DamageAV", &["Health", "40"]);
    let before = caps(&mut g);
    open(&mut g);
    pick(&mut g, T_WOUNDED);
    listen(&mut g);
    pick(&mut g, T_PAY_HEAL);
    for _ in 0..20_000 {
        if g.dialogue.is_none() {
            break;
        }
        g.tick();
    }
    g.end_dialogue();
    assert_eq!(caps(&mut g), before - 50, "the guest paid from its own caps");
    assert!(g.guest_own_quests.contains(&FormId(TIMER_QUEST)), "the timer runs in the guest's game");
    for _ in 0..60 * 10 {
        g.tick();
        if console(&mut g, "GetAV", &["Health"]) >= full {
            break;
        }
    }
    assert_eq!(console(&mut g, "GetAV", &["Health"]), full, "the guest is healed");
    until_controls_back(&mut g);
    assert_eq!(console(&mut g, "GetPlayerControlsDisabled", &[]), 0.0, "the guest has its controls back");
}

/// The clinic's implant, as a guest: the guest pays, gets the implant's perk, the talk quest
/// counts it, and the timer gives the controls back.
#[test]
fn a_guest_buys_a_clinic_doctors_implant() {
    let f = fixture();
    let mut g = game(&f, true);
    console(&mut g, "AddItem", &["TCash", "500"]);
    let before = caps(&mut g);
    open(&mut g);
    pick(&mut g, T_IMPLANT);
    for _ in 0..20_000 {
        if g.dialogue.is_none() {
            break;
        }
        g.tick();
    }
    g.end_dialogue();
    assert_eq!(caps(&mut g), before - 400);
    assert_eq!(console(&mut g, "HasPerk", &["TImplant"]), 1.0, "the guest has the implant");
    until_controls_back(&mut g);
    assert_eq!(console(&mut g, "GetPlayerControlsDisabled", &[]), 0.0, "the guest has its controls back");
}
