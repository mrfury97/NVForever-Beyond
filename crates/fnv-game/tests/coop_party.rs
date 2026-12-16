//! Party mode (`fnv_game::coop_party`): the host's world runs a guest's conversation, with
//! the guest's items standing for the player's while it does. A synthetic plugin built in
//! memory: a clerk who takes a key item for caps and sets a quest stage, a topic that only
//! offers itself to whoever carries the key, and one that offers itself to anyone. No game data.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_party::{Notice, Refusal, Reply, Request, Then, Told, GOODBYE_WAIT, MIN_GAP, WAIT};
use fnv_game::data::{info_flag, topic_type};
use fnv_game::game::{menus, Game, GameConfig};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;

const KEY: u32 = 0x700;
const CASH: u32 = 0x701;
const QC: u32 = 0x900;
const CLERK: u32 = 0x920;
const CLERK_REF: u32 = 0x320;
const CELL: u32 = 0x200;
const GREETING: u32 = 0x930;
const GOODBYE: u32 = 0x931;
const T_DELIVER: u32 = 0x932;
const T_CHAT: u32 = 0x933;
const T_SPEECH: u32 = 0x934;
const T_REPAIR: u32 = 0x935;
const T_TRADE: u32 = 0x936;
const TACT_BASE: u32 = 0x940;
const TACT_REF: u32 = 0x340;
const T_ASK: u32 = 0x937;
const T_YES: u32 = 0x938;
const I_HELLO: u32 = 0xA01;
const I_BYE: u32 = 0xA02;
const I_DELIVER: u32 = 0xA03;
const I_CHAT: u32 = 0xA04;
const I_SPEECH: u32 = 0xA05;
const I_REPAIR: u32 = 0xA06;
const I_TRADE: u32 = 0xA07;
const I_ASK: u32 = 0xA08;
const I_YES: u32 = 0xA09;
const T_FAREWELL: u32 = 0x939;
const I_FAREWELL: u32 = 0xA0A;
const T_HIRE: u32 = 0x93A;
const I_HIRE: u32 = 0xA0B;

const ADD_ITEM: u16 = 0x1002;
const REMOVE_ITEM: u16 = 0x1052;
const SET_STAGE: u16 = 0x1039;
const SHOW_REPAIR_MENU: u16 = 0x117A;
const SHOW_BARTER_MENU: u16 = 0x1173;
const SET_PLAYER_TEAMMATE: u16 = 0x11C5;
const GET_ITEM_COUNT: u16 = 47;
const GET_ACTOR_VALUE: u16 = 14;
const SPEECH: u32 = 43;

fn u32b(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// `player.<op> <ref slot> <count>`: the player is SCRO 1.
fn item_call(op: u16, item_slot: u16, count: i32) -> Vec<u8> {
    let params = [le16(2), vec![b'r'], le16(item_slot), vec![b'n'], count.to_le_bytes().to_vec()].concat();
    [le16(0x1C), le16(1), st(op, &params)].concat()
}

/// `SetStage <quest slot> <stage>`.
fn set_stage(slot: u16, stage: i32) -> Vec<u8> {
    st(SET_STAGE, &[le16(2), vec![b'r'], le16(slot), vec![b'n'], stage.to_le_bytes().to_vec()].concat())
}

/// A condition `GetItemCount item >= 1` run on the target (the player).
fn carries(item: u32) -> Subrecord {
    let mut d = vec![0x60u8, 0, 0, 0];
    d.extend(1f32.to_le_bytes());
    d.extend(GET_ITEM_COUNT.to_le_bytes());
    d.extend([0, 0]);
    d.extend(item.to_le_bytes());
    d.extend([0u8; 4]);
    d.extend(1u32.to_le_bytes());
    d.extend([0u8; 4]);
    sub(b"CTDA", d)
}

/// A condition `GetActorValue Speech >= 50` run on the target (the player).
fn speaks_well() -> Subrecord {
    let mut d = vec![0x60u8, 0, 0, 0];
    d.extend(50f32.to_le_bytes());
    d.extend(GET_ACTOR_VALUE.to_le_bytes());
    d.extend([0, 0]);
    d.extend(SPEECH.to_le_bytes());
    d.extend([0u8; 4]);
    d.extend(1u32.to_le_bytes());
    d.extend([0u8; 4]);
    sub(b"CTDA", d)
}

fn info(id: u32, flags: u16, text: &str, conds: Vec<Subrecord>, end: Vec<Subrecord>) -> Vec<u8> {
    let trdt = [u32b(0), u32b(50), vec![0; 4], vec![1, 0, 0, 0], u32b(0), vec![0; 4]].concat();
    let mut s = vec![sub(b"DATA", vec![0, 0, flags as u8, (flags >> 8) as u8]), sub(b"QSTI", u32b(QC))];
    s.extend([sub(b"TRDT", trdt), sub(b"NAM1", z(text)), sub(b"NAM2", z("")), sub(b"NAM3", z(""))]);
    s.extend(conds);
    s.extend(unit(0, &[], &[], &[]));
    s.push(sub(b"NEXT", vec![]));
    s.extend(end);
    s.push(sub(b"ANAM", u32b(CLERK)));
    record(b"INFO", 0, id, &s)
}

fn topic(id: u32, edid: &str, ty: u8, flags: u8, lines: Vec<u8>) -> Vec<u8> {
    let s = [sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![ty, flags])];
    [record(b"DIAL", 0, id, &s), group(id.to_le_bytes(), 7, &lines)].concat()
}

/// What the fixture's clerk has.
#[derive(Clone, Copy, Default)]
struct Opts {
    hello_flags: u16,
    /// A trade topic (its result opens the barter menu).
    trade: bool,
    /// A question with a yes of its own (a line's own choices).
    submenu: bool,
    /// The greeting is for whoever carries the key: no one else is greeted at all.
    hello_needs_key: bool,
    /// An intercom (a talking activator) beside the clerk.
    intercom: bool,
    /// A top-level farewell of the clerk's own: flagged Goodbye, no script, no choices.
    farewell: bool,
    /// The clerk is a companion: a hire line whose result is `ClerkREF.SetPlayerTeammate 1`.
    companion: bool,
}

fn plugin_bytes(o: Opts) -> Vec<u8> {
    let Opts { hello_flags, trade, submenu, hello_needs_key, intercom, farewell, companion } = o;
    let misc = |id: u32, edid: &str| record(b"MISC", 0, id, &[sub(b"EDID", z(edid)), sub(b"DATA", [1i32.to_le_bytes(), 0f32.to_le_bytes()].concat())]);
    let qust = record(
        b"QUST",
        0,
        QC,
        &[sub(b"EDID", z("QClerk")), sub(b"DATA", [vec![1u8, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat()), sub(b"INDX", 10i16.to_le_bytes().to_vec()), sub(b"QSDT", vec![0])],
    );
    let npc = [record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), record(b"NPC_", 0, CLERK, &[sub(b"EDID", z("Clerk"))])].concat();
    // Delivering the key: it is taken from the player, caps are paid, the quest moves on.
    let body = [item_call(REMOVE_ITEM, 2, 1), item_call(ADD_ITEM, 3, 50), set_stage(4, 10)].concat();
    let deliver = unit(0, &body, &[], &[FormId::PLAYER_REF.0, KEY, CASH, QC]);
    // A repair service: its result opens a menu, on the screen of the game that runs it.
    let repair = unit(0, &[le16(0x1C), le16(1), st(SHOW_REPAIR_MENU, &le16(0))].concat(), &[], &[FormId::PLAYER_REF.0]);
    // A vendor's trade: its result opens the barter menu, which a guest runs on its own game.
    let barter = unit(0, &[le16(0x1C), le16(1), st(SHOW_BARTER_MENU, &le16(0))].concat(), &[], &[FormId::PLAYER_REF.0]);
    let trade_topic = if trade { topic(T_TRADE, "TestTrade", topic_type::TOPIC, 2, info(I_TRADE, 0, "Let's trade", vec![], barter)) } else { Vec::new() };
    let ask = if submenu {
        [
            topic(T_ASK, "TestAsk", topic_type::TOPIC, 2, info(I_ASK, 0, "Will you help?", vec![sub(b"TCLT", u32b(T_YES))], unit(0, &[], &[], &[]))),
            topic(T_YES, "TestYes", topic_type::TOPIC, 0, info(I_YES, 0, "Yes", vec![], unit(0, &[], &[], &[]))),
        ]
        .concat()
    } else {
        Vec::new()
    };
    let hire = unit(0, &[le16(0x1C), le16(1), st(SET_PLAYER_TEAMMATE, &[le16(1), vec![b'n'], 1i32.to_le_bytes().to_vec()].concat())].concat(), &[], &[CLERK_REF]);
    let hire_topic = if companion { topic(T_HIRE, "TestHire", topic_type::TOPIC, 2, info(I_HIRE, 0, "Come with me", vec![], hire)) } else { Vec::new() };
    let top_level = 2u8;
    let farewell = if farewell { topic(T_FAREWELL, "TestFarewell", topic_type::TOPIC, top_level, info(I_FAREWELL, info_flag::GOODBYE, "See you", vec![], unit(0, &[], &[], &[]))) } else { Vec::new() };
    let dial = [
        topic(GREETING, "GREETING", topic_type::TOPIC, 0, info(I_HELLO, hello_flags, "Welcome", if hello_needs_key { vec![carries(KEY)] } else { vec![] }, unit(0, &[], &[], &[]))),
        topic(GOODBYE, "GOODBYE", topic_type::CONVERSATION, 0, info(I_BYE, info_flag::GOODBYE, "Bye", vec![], unit(0, &[], &[], &[]))),
        topic(T_DELIVER, "TestDeliver", topic_type::TOPIC, top_level, info(I_DELIVER, 0, "Here is the key", vec![carries(KEY)], deliver)),
        topic(T_CHAT, "TestChat", topic_type::TOPIC, top_level, info(I_CHAT, 0, "Nice weather", vec![], unit(0, &[], &[], &[]))),
        topic(T_SPEECH, "TestSpeech", topic_type::TOPIC, top_level, info(I_SPEECH, 0, "Let me persuade you", vec![speaks_well()], unit(0, &[], &[], &[]))),
        topic(T_REPAIR, "TestRepair", topic_type::TOPIC, top_level, info(I_REPAIR, 0, "I can repair that", vec![], repair)),
        trade_topic,
        ask,
        farewell,
        hire_topic,
    ]
    .concat();
    let placed = record(b"ACHR", 0, CLERK_REF, &[sub(b"EDID", z("ClerkREF")), sub(b"NAME", u32b(CLERK)), sub(b"DATA", vec![0; 24])]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("ClerkCell"))]);
    let intercom_ref = if intercom { record(b"REFR", 0, TACT_REF, &[sub(b"EDID", z("IntercomREF")), sub(b"NAME", u32b(TACT_BASE)), sub(b"DATA", vec![0; 24])]) } else { Vec::new() };
    let tact = if intercom { top(b"TACT", &record(b"TACT", 0, TACT_BASE, &[sub(b"EDID", z("Intercom"))])) } else { Vec::new() };
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &[placed, intercom_ref].concat()));
    [
        tes4(),
        top(b"MISC", &[misc(KEY, "TestKey"), misc(CASH, "TestCash")].concat()),
        top(b"NPC_", &npc),
        top(b"QUST", &qust),
        tact,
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
    fixture_opts(Opts::default())
}

fn fixture_with(hello_flags: u16, trade: bool) -> Fixture {
    fixture_opts(Opts { hello_flags, trade, ..Opts::default() })
}

fn fixture_opts(o: Opts) -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(o), "Party.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    assert!(data.issues.is_empty(), "{:?}", data.issues);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture, guest: bool) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = Game::new(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g.coop_guest = guest;
    // The fixture's reference has no cell of its own: put it in the shop.
    g.world.get(FormId(CLERK_REF)).unwrap().cell = Some(FormId(CELL));
    g
}

/// A host's world with a guest's actor `at` units from the clerk.
fn host_with_guest(f: &Fixture, at: f32) -> (Game<'_>, FormId) {
    let mut g = game(f, false);
    let guest = g.world.place(FormId::PLAYER_BASE, Some(FormId(CELL)), [at, 0.0, 0.0], [0.0; 3], 1).unwrap();
    g.coop_actors.insert(guest, "Guest".into());
    (g, guest)
}

fn items(list: &[(u32, i32)]) -> BTreeMap<FormId, i32> {
    list.iter().map(|&(i, n)| (FormId(i), n)).collect()
}

fn clerk() -> FormId {
    FormId(CLERK_REF)
}

fn choices(r: &Reply) -> Vec<FormId> {
    match &r.then {
        Then::Choices { choices, .. } => choices.iter().map(|c| c.info).collect(),
        other => panic!("not choices: {other:?}"),
    }
}

fn count(g: &mut Game, who: FormId, item: u32) -> i32 {
    g.world.item_count(who, FormId(item)).unwrap()
}

fn open(g: &mut Game, guest: FormId, carried: &[(u32, i32)]) -> Reply {
    g.party_open(1, Some(guest), &items(carried), clerk())
}

/// A moment later on the guest's real clock: past [`MIN_GAP`], so a new request may go out.
fn later(g: &mut Game) {
    g.party.clock += 1.0;
}

/// A guest's game in a talk with the clerk the host runs, its greeting said, choices shown.
fn talking<'a>(f: &'a Fixture, host: &mut Game, stand_in: FormId) -> Game<'a> {
    let mut guest = game(f, true);
    guest.party.remote = true;
    host.party.talks.clear();
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(open(host, stand_in, &[]));
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    guest.party.out.clear();
    later(&mut guest);
    guest
}

fn shown(g: &Game) -> Vec<FormId> {
    g.dialogue.as_ref().map(|c| c.choices.iter().map(|c| c.info).collect()).unwrap_or_default()
}

#[test]
fn a_guest_talks_to_an_npc_the_host_runs_and_picks_what_the_host_offers() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))], "the greeting is said");
    // A guest that carries nothing is offered the chat, the farewell, and not the delivery.
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_CHAT)) && offered.contains(&FormId(I_BYE)), "{offered:?}");
    assert!(!offered.contains(&FormId(I_DELIVER)));
    assert!(host.dialogue.is_none(), "the host's own screen is not in a conversation");
    assert!(host.party.talks.contains_key(&1));
    // It picks the chat; the host says it and offers the list again.
    let at = offered.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))]);
    assert!(matches!(r.then, Then::Choices { .. }) && r.items.is_empty());
    // Goodbye ends it.
    let bye = choices(&r).iter().position(|i| *i == FormId(I_BYE)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), bye, FormId(I_BYE));
    assert_eq!(r.then, Then::Ended);
    assert!(host.party.talks.is_empty() && host.dialogue.is_none());
}

#[test]
fn a_key_item_is_taken_from_the_guest_that_holds_it_and_the_host_keeps_its_own() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    host.coop_rewards.on = true;
    let r = open(&mut host, guest, &[(KEY, 1)]);
    let offered = choices(&r);
    let at = offered.iter().position(|i| *i == FormId(I_DELIVER)).expect("a guest with the key is offered the delivery");
    let r = host.party_pick(1, Some(guest), &items(&[(KEY, 1)]), at, FormId(I_DELIVER));
    // The key goes from the guest and the caps come to it; nothing of the host's moves.
    let mut change = r.items.clone();
    change.sort();
    assert_eq!(change, vec![(FormId(KEY), -1), (FormId(CASH), 50)]);
    assert_eq!(count(&mut host, FormId::PLAYER_REF, KEY), 1, "the host still has its key");
    assert_eq!(count(&mut host, FormId::PLAYER_REF, CASH), 0, "the reward is not the host's");
    // The quest moved on in the host's world, which is what the quest sync carries to every player.
    assert_eq!(host.quests.get(&FormId(QC)).map(|q| q.stage()), Some(10));
    // The reward is the guest's alone: no hand-out for the party, nothing on the host's screen.
    assert!(host.coop_rewards.due(u64::MAX).is_empty(), "no caps held for a quest's completion");
    assert!(!host.events.iter().any(|e| matches!(e.kind, EventKind::ItemAdded { to: FormId::PLAYER_REF, .. } | EventKind::ItemRemoved { from: FormId::PLAYER_REF, .. })), "the host's HUD shows none of it");
    assert!(host.events.iter().any(|e| matches!(e.kind, EventKind::StageSet { stage: 10, .. })), "the stage is told as any stage is");
}

#[test]
fn a_guest_without_the_key_is_not_offered_the_line_though_the_host_holds_one() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    let r = open(&mut host, guest, &[]);
    let offered = choices(&r);
    assert!(!offered.contains(&FormId(I_DELIVER)), "the host's key does not count for the guest");
    // Asking for it anyway (a made-up pick): not an offered entry.
    for index in 0..offered.len() + 1 {
        let r = host.party_pick(1, Some(guest), &items(&[]), index, FormId(I_DELIVER));
        assert_eq!(r.then, Then::Refused(Refusal::NotAvailable), "index {index}");
        assert!(r.items.is_empty() && r.lines.is_empty());
    }
    assert_eq!(host.quests.get(&FormId(QC)).map(|q| q.stage()).unwrap_or(0), 0, "nothing moved");
    assert_eq!(count(&mut host, FormId::PLAYER_REF, KEY), 1);
}

#[test]
fn a_line_that_the_guests_items_no_longer_allow_is_refused() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[(KEY, 1)]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_DELIVER)).unwrap();
    // The guest gave the key away between the list and the pick.
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_DELIVER));
    assert_eq!(r.then, Then::Refused(Refusal::NotAvailable));
    assert!(r.items.is_empty());
    assert!(host.party.talks.contains_key(&1), "the talk goes on");
}

#[test]
fn the_host_refuses_a_talk_out_of_reach_and_a_guest_without_an_actor() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 5000.0);
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "5000 units away");
    assert_eq!(host.party_open(1, None, &items(&[]), clerk()).then, Then::Refused(Refusal::NoPlace), "no actor in this world and no pose heard: not 'out of reach'");
    assert!(host.party.talks.is_empty());
    // A talk that stretched too far on its way: ended on the next pick.
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    host.world.get(guest).unwrap().pos = [9000.0, 0.0, 0.0];
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert_eq!(r.then, Then::Refused(Refusal::OutOfReach));
    assert!(host.party.talks.is_empty(), "the talk is over");
}

#[test]
fn nobody_else_may_be_in_a_conversation_with_the_npc() {
    let f = fixture();
    // The host is talking to it.
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.start_dialogue(clerk(), None).unwrap();
    assert!(host.dialogue.is_some());
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::Busy));
    assert!(host.dialogue.is_some(), "the host's own conversation is left as it was");
    // Another guest is talking to it.
    let (mut host, guest) = host_with_guest(&f, 100.0);
    assert!(matches!(host.party_open(2, Some(guest), &items(&[]), clerk()).then, Then::Choices { .. }));
    assert_eq!(host.party_open(1, Some(guest), &items(&[]), clerk()).then, Then::Refused(Refusal::Busy));
    // It leaves; the NPC is free again.
    assert!(host.party_leave(2));
    assert!(matches!(host.party_open(1, Some(guest), &items(&[]), clerk()).then, Then::Choices { .. }));
    // A guest that opens the one it already talks to starts over.
    assert!(matches!(host.party_open(1, Some(guest), &items(&[]), clerk()).then, Then::Choices { .. }));
    // A pick with no talk open.
    assert_eq!(host.party_pick(3, Some(guest), &items(&[]), 0, FormId(I_CHAT)).then, Then::Refused(Refusal::NoTalk));
}

#[test]
fn the_hosts_pip_boy_after_its_own_talk_does_not_hold_a_guests_talk() {
    // #8167: the host talked to the NPC, left, and opened the Pip-Boy; the guest was
    // refused as Busy ("someone else is talking") until the Pip-Boy closed.
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.start_dialogue(clerk(), None).unwrap();
    assert!(host.end_dialogue());
    assert!(host.dialogue.is_none(), "the host's talk is over");
    for page in [menus::INVENTORY, menus::STATS, menus::MAP] {
        host.open_menu(page);
        assert!(!host.party_held(), "the Pip-Boy ({page}) holds no guest request");
        let mark = host.events.len();
        let r = open(&mut host, guest, &[]);
        assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))], "the greeting is said through under the host's Pip-Boy");
        let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
        let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
        assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))], "a pick runs too");
        assert!(matches!(r.then, Then::Choices { .. }));
        assert_eq!(host.menu, Some(page), "the host's Pip-Boy is still open on the same page");
        assert!(host.dialogue.is_none(), "the host's screen is not in a conversation");
        assert!(
            !host.events[mark..].iter().any(|e| matches!(e.kind, EventKind::MenuOpened { .. } | EventKind::MenuClosed { .. })),
            "setting the Pip-Boy aside opens and closes nothing for the host"
        );
        assert!(host.party_leave(1));
        host.close_menu();
    }
}

#[test]
fn a_host_in_another_menu_or_loading_is_busy_and_nobody_is_said_to_talk() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    // A talk is open before the host's menu opens.
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    host.open_menu(menus::SLEEP_WAIT);
    assert!(host.party_held());
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::HostBusy), "not Busy: nobody talks to the NPC");
    assert_eq!(host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT)).then, Then::Refused(Refusal::HostBusy));
    assert!(host.party.talks.contains_key(&1), "a held pick keeps the guest's talk");
    assert_eq!(host.menu, Some(menus::SLEEP_WAIT));
    host.close_menu();
    // Once it closes, the same pick runs.
    assert!(!host.party_held());
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))]);
    // A loading screen holds as a menu does.
    host.loading = true;
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::HostBusy));
    host.loading = false;
    // The refusal crosses the wire by its own code.
    assert_eq!(Refusal::from_code(Refusal::HostBusy.code()), Some(Refusal::HostBusy));
    assert_ne!(Refusal::HostBusy.code(), Refusal::Busy.code());
}

#[test]
fn a_guest_told_the_host_is_busy_keeps_its_talk_and_may_ask_again() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = talking(&f, &mut host, stand_in);
    let before = shown(&guest);
    let at = before.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    guest.choose(at).unwrap();
    guest.party_reply(Reply::refused(Refusal::HostBusy));
    assert_eq!(shown(&guest), before, "the choices are back, none left out");
    assert!(guest.party.guest.is_some(), "the talk is still open");
    assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::HostBusy)));
    // An opening the host is too busy for leaves the guest free, told why.
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(Reply::refused(Refusal::HostBusy));
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none());
    assert_eq!(guest.party.refused, Some(Refusal::HostBusy));
}

#[test]
fn the_guests_game_says_the_hosts_lines_asks_for_its_picks_and_takes_the_items() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.world.add_item(FormId::PLAYER_REF, FormId(KEY), 1).unwrap();
    // E on the clerk: a request goes out and nothing opens yet.
    assert_eq!(guest.start_dialogue(clerk(), None), Ok(FormId(0)));
    assert!(guest.dialogue.is_none());
    assert_eq!(guest.party.out, vec![Request::Open { actor: clerk(), topic: None }]);
    guest.party.out.clear();
    // The host's answer opens it; the greeting is said here, and run by no script here.
    let r = open(&mut host, stand_in, &[(KEY, 1)]);
    guest.party_reply(r.clone());
    assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.as_ref().is_some_and(|l| l.info == FormId(I_HELLO))));
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    let shown: Vec<FormId> = guest.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert_eq!(shown, choices(&r), "the host's choices, not this game's own");
    // It picks the delivery: a request, the list is held until the answer.
    let at = shown.iter().position(|i| *i == FormId(I_DELIVER)).unwrap();
    later(&mut guest);
    guest.choose(at).unwrap();
    assert_eq!(guest.party.out, vec![Request::Pick { index: at, info: FormId(I_DELIVER) }]);
    assert!(guest.dialogue.as_ref().unwrap().choices.is_empty());
    assert!(guest.choose(0).is_err(), "nothing is picked while the host answers");
    // The host's answer: the line is said, the key leaves this guest and the caps come to it.
    let r = host.party_pick(1, Some(stand_in), &items(&[(KEY, 1)]), at, FormId(I_DELIVER));
    guest.party_reply(r);
    assert_eq!(count(&mut guest, FormId::PLAYER_REF, KEY), 0);
    assert_eq!(count(&mut guest, FormId::PLAYER_REF, CASH), 50);
    assert_eq!(guest.quests.get(&FormId(QC)).map(|q| q.stage()).unwrap_or(0), 0, "this game's own quests are not touched: the host's world has them");
    // Leaving the talk tells the host.
    guest.party.out.clear();
    guest.end_dialogue();
    assert_eq!(guest.party.out, vec![Request::Leave]);
}

#[test]
fn without_party_mode_a_guest_gets_no_talk_where_only_a_way_out_is_left() {
    // A clerk with nothing for a guest: no Talk, and no conversation opens.
    let f = fixture();
    let mut guest = game(&f, true);
    assert!(!guest.guest_can_talk(clerk()));
    assert!(guest.start_dialogue(clerk(), None).is_err());
    assert!(guest.dialogue.is_none());
    // A farewell alone must not open a guest conversation [design, #7757].
    let f = fixture_opts(Opts { farewell: true, ..Opts::default() });
    let mut guest = game(&f, true);
    assert!(!guest.guest_can_talk(clerk()));
    assert!(guest.start_dialogue(clerk(), None).is_err());
    assert!(guest.dialogue.is_none() && guest.party.out.is_empty());
    // The host's own conversation is not changed.
    let mut host = game(&f, false);
    assert!(host.start_dialogue(clerk(), None).is_ok() && host.dialogue.is_some());
}

#[test]
fn without_party_mode_a_vendor_keeps_talk_and_its_trade_beside_its_own_farewell() {
    let f = fixture_opts(Opts { trade: true, farewell: true, ..Opts::default() });
    let mut guest = game(&f, true);
    assert!(guest.guest_can_talk(clerk()));
    assert!(guest.start_dialogue(clerk(), None).is_ok());
    let offered: Vec<FormId> = guest.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_FAREWELL)), "{offered:?}");
    assert!(!offered.contains(&FormId(I_CHAT)) && !offered.contains(&FormId(I_DELIVER)), "{offered:?}");
}

#[test]
fn with_party_mode_on_a_guest_is_offered_the_hosts_talk_with_nothing_of_its_own() {
    // Party mode: the host's world runs the talk, quest topics included, so a clerk with
    // nothing for a default guest still talks to a party guest.
    let f = fixture_opts(Opts { farewell: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let offered = choices(&open(&mut host, guest, &[]));
    assert!(offered.contains(&FormId(I_CHAT)), "{offered:?}");
    // On the guest's side E asks the host, as ever.
    let mut party_guest = game(&f, true);
    party_guest.party.remote = true;
    assert_eq!(party_guest.start_dialogue(clerk(), None), Ok(FormId(0)));
    assert_eq!(party_guest.party.out, vec![Request::Open { actor: clerk(), topic: None }]);
}

#[test]
fn a_pick_the_host_refuses_leaves_the_guests_choices_as_they_were() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(open(&mut host, stand_in, &[]));
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    let shown = |g: &Game| -> Vec<FormId> { g.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect() };
    let before = shown(&guest);
    let at = before.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    later(&mut guest);
    guest.choose(at).unwrap();
    assert!(shown(&guest).is_empty(), "the list is held while the host answers");
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert_eq!(shown(&guest), before, "the guest is not left in a talk with no lines");
    assert!(guest.party.guest.is_some(), "the talk is still open");
    assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::Busy)), "the player is told why nothing happened");
    // A pick the host does take is answered as always.
    later(&mut guest);
    guest.choose(at).unwrap();
    let r = host.party_pick(1, Some(stand_in), &items(&[]), at, FormId(I_CHAT));
    guest.party_reply(r);
    assert!(guest.dialogue.is_some());
}

#[test]
fn a_service_that_would_act_on_the_host_is_not_offered_to_a_guest() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    assert!(host.party_host_only().contains(&FormId(I_REPAIR)), "its result opens the repair menu");
    assert!(!host.party_host_only().contains(&FormId(I_CHAT)));
    let r = open(&mut host, guest, &[]);
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_CHAT)) && !offered.contains(&FormId(I_REPAIR)), "{offered:?}");
    // Asked for anyway, it is refused and nothing opens on the host's screen.
    let r = host.party_pick(1, Some(guest), &items(&[]), offered.len(), FormId(I_REPAIR));
    assert_eq!(r.then, Then::Refused(Refusal::NotAvailable));
    assert!(host.repair_requests.is_empty());
}

#[test]
fn a_refused_opening_leaves_the_guest_free_and_says_why() {
    let f = fixture();
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.start_dialogue(clerk(), None).unwrap();
    assert!(guest.start_dialogue(clerk(), None).is_err(), "one request at a time");
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none());
    assert_eq!(guest.party.refused, Some(Refusal::Busy));
    // Free to ask again (a moment later: one request each MIN_GAP).
    assert!(guest.start_dialogue(clerk(), None).is_err(), "asked again at once");
    later(&mut guest);
    assert!(guest.start_dialogue(clerk(), None).is_ok());
}

/// #7518: a script's force greet of a Party mode guest (StartConversation, a story's
/// opening talk such as Old World Blues' Think Tank) is asked of the host with its topic, and
/// the host's world says that topic's line to the guest.
#[test]
fn a_party_guests_script_force_greet_is_asked_of_the_host_with_its_topic() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = game(&f, true);
    guest.party.remote = true;
    assert_eq!(guest.force_greet(clerk(), Some(FormId(T_CHAT))), Ok(FormId(0)));
    assert!(guest.dialogue.is_none(), "nothing opens before the host answers");
    assert_eq!(guest.party.out, vec![Request::Open { actor: clerk(), topic: Some(FormId(T_CHAT)) }]);
    assert!(guest.force_greet(clerk(), Some(FormId(T_CHAT))).is_err(), "one request at a time: a script that asks again waits");
    // The host runs the script's topic, not the greeting.
    let r = host.party_open_topic(1, Some(stand_in), &items(&[]), clerk(), Some(FormId(T_CHAT)));
    assert_eq!(r.lines, vec![(FormId(T_CHAT), FormId(I_CHAT))]);
    guest.events.clear();
    guest.party_reply(r);
    assert!(guest.dialogue.as_ref().is_some_and(|c| c.line.as_ref().is_some_and(|l| l.info == FormId(I_CHAT))));
    assert!(guest.events.iter().any(|e| matches!(e.kind, EventKind::DialogueStarted { actor, topic } if actor == clerk() && topic == FormId(T_CHAT))));
    // A force greet with no topic (the greeting) goes as the player's own open does.
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.force_greet(clerk(), None).unwrap();
    assert_eq!(guest.party.out, vec![Request::Open { actor: clerk(), topic: None }]);
}

/// #7518: the host's refusal of a script's force greet is not put on the guest's screen (the
/// player asked for nothing; the script asks again), and the guest is free to ask again.
#[test]
fn a_refused_force_greet_is_not_told_on_the_guests_screen() {
    let f = fixture();
    let mut guest = game(&f, true);
    guest.party.remote = true;
    guest.force_greet(clerk(), None).unwrap();
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert!(guest.dialogue.is_none() && guest.party.opening.is_none());
    assert_eq!(guest.party.refused, None, "not the player's own ask");
    // The player's own ask after it (a moment later: one request each MIN_GAP) is told as ever.
    later(&mut guest);
    guest.start_dialogue(clerk(), None).unwrap();
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert_eq!(guest.party.refused, Some(Refusal::Busy));
}

/// #7518: without Party mode a guest's script force greet is refused (the host's game holds
/// that talk), and for a while E on the actor says to wait for the host instead of nothing.
#[test]
fn without_party_mode_a_guests_refused_force_greet_marks_the_talk_as_the_hosts() {
    let f = fixture();
    let mut guest = game(&f, true);
    assert!(!guest.host_holds_talk(clerk()));
    let why = guest.force_greet(clerk(), None).unwrap_err();
    assert!(why.contains("the host's game holds this talk"), "{why}");
    assert!(guest.dialogue.is_none() && guest.party.out.is_empty(), "nothing opens, nothing is sent");
    assert!(guest.host_holds_talk(clerk()));
    // Forgotten a while after the script's last ask.
    guest.time += fnv_game::coop::HOST_TALK_HOLD + 1.0;
    assert!(!guest.host_holds_talk(clerk()));
    // The host's own game is not a guest's: its force greet opens as ever and marks nothing.
    let mut host = game(&f, false);
    assert!(host.force_greet(clerk(), None).is_ok() && host.dialogue.is_some());
    assert!(!host.host_holds_talk(clerk()));
}

#[test]
fn with_party_mode_off_a_guest_talks_as_it_always_did() {
    let f = fixture();
    let mut guest = game(&f, true);
    assert!(!guest.party.remote);
    // No trade or game at this clerk: the guest has nothing to talk about, and no request goes out.
    assert!(guest.start_dialogue(clerk(), None).is_err());
    assert!(guest.party.out.is_empty() && guest.dialogue.is_none());
    // And the host alone is not changed: its own conversation opens as ever.
    let mut host = game(&f, false);
    assert!(host.start_dialogue(clerk(), None).is_ok() && host.dialogue.is_some());
}

#[test]
fn a_skill_check_reads_the_guest_that_told_its_skill_and_not_the_host() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    // Nothing told: the line is not offered (the host's own Speech is below 50).
    let r = open(&mut host, guest, &[]);
    assert!(!choices(&r).contains(&FormId(I_SPEECH)));
    // A guest whose Speech is 80 is offered it.
    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 80.0)], ..Default::default() });
    let r = open(&mut host, guest, &[]);
    assert!(choices(&r).contains(&FormId(I_SPEECH)), "the guest's Speech counts");
    // The host's own reading is untouched once the talk step is over.
    assert!(host.party.stats.is_none());
    // A guest that tells less is not offered it, and a pick of it is refused.
    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 20.0)], ..Default::default() });
    let r = open(&mut host, guest, &[]);
    assert!(!choices(&r).contains(&FormId(I_SPEECH)));
    let r = host.party_pick(1, Some(guest), &items(&[]), 0, FormId(I_SPEECH));
    assert_eq!(r.then, Then::Refused(Refusal::NotAvailable));
}

#[test]
fn what_a_guest_tells_of_itself_is_kept_within_the_games_ranges() {
    let f = fixture();
    let (mut host, _) = host_with_guest(&f, 100.0);
    // Speech past 100, a number that is not one, a code that is not told, a perk the data lacks.
    host.party_set_traits(1, &Told { stats: vec![(SPEECH as u16, 900.0), (36, f32::NAN), (16, 5000.0), (23, -9999.0), (5, 0.0)], perks: vec![(FormId(0xDEAD), 1)], reps: vec![(FormId(0xDEAD), [5.0, 5.0])] });
    let t = &host.party.traits[&1];
    assert_eq!(t.stats.get(&(SPEECH as u16)), Some(&100.0));
    assert_eq!(t.stats.get(&23), Some(&-1000.0), "karma is kept within its range");
    assert_eq!(t.stats.get(&5), Some(&1.0), "S.P.E.C.I.A.L. is at least 1");
    assert!(!t.stats.contains_key(&36) && !t.stats.contains_key(&16));
    assert!(t.perks.is_empty() && t.reps.is_empty(), "a perk or reputation the data lacks is left out");
    let told = host.party_my_traits();
    assert!(told.stats.iter().any(|(c, _)| *c == SPEECH as u16));
}

#[test]
fn the_guests_heard_pose_counts_before_where_its_actor_was_left() {
    let f = fixture();
    // The actor was left far away (the AI moved it); the guest says it is beside the clerk.
    let (mut host, guest) = host_with_guest(&f, 9000.0);
    let (space, at) = host.space_pos(clerk()).unwrap();
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "by its actor alone it is too far");
    host.party.spots.insert(1, (space, [at[0] + 100.0, at[1], at[2]]));
    let r = open(&mut host, guest, &[]);
    assert!(matches!(r.then, Then::Choices { .. }), "the heard pose, 100 units away, is within reach: {:?}", r.then);
    // A pose far away refuses even though the actor stands beside the clerk.
    let (mut host, guest) = host_with_guest(&f, 50.0);
    let (space, at) = host.space_pos(clerk()).unwrap();
    host.party.spots.insert(1, (space, [at[0] + 9000.0, at[1], at[2]]));
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach));
    // Without an actor, a heard pose is enough; in another space it is out of reach.
    let (mut host, _) = host_with_guest(&f, 50.0);
    let (space, at) = host.space_pos(clerk()).unwrap();
    host.party.spots.insert(1, (space, at));
    assert!(matches!(host.party_open(1, None, &items(&[]), clerk()).then, Then::Choices { .. }), "no actor needed when the pose is heard");
    host.party.spots.insert(1, (FormId(0x1234_5678), at));
    host.party.talks.clear();
    assert_eq!(host.party_open(1, None, &items(&[]), clerk()).then, Then::Refused(Refusal::OutOfReach), "another space");
}

#[test]
fn an_npc_a_script_walks_is_measured_where_it_is_drawn() {
    let f = fixture();
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let (_, at) = host.space_pos(clerk()).unwrap();
    // The world's state still has the clerk where a script's MoveTo put it, far off; the
    // engine draws it walking beside the guest (playtest 2026-12-11, Benny at the Tops).
    host.world.get(clerk()).unwrap().pos = [at[0] + 5000.0, at[1], at[2]];
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "by the world's state alone it is too far");
    host.party.drawn.insert(clerk(), at);
    let r = open(&mut host, guest, &[]);
    assert!(matches!(r.then, Then::Choices { .. }), "drawn 100 units away: within reach: {:?}", r.then);
    // Drawn far off (the guest is not where it says): still refused.
    host.party.talks.clear();
    host.party.drawn.insert(clerk(), [at[0] + 5000.0, at[1], at[2]]);
    host.world.get(clerk()).unwrap().pos = at;
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::OutOfReach), "the drawn place counts first");
}

#[test]
fn a_guest_with_no_place_known_is_told_so_and_not_that_it_is_out_of_reach() {
    let f = fixture();
    let (mut host, _) = host_with_guest(&f, 50.0);
    // No actor given and no pose heard: NoPlace.
    let r = host.party_open(1, None, &items(&[]), clerk());
    assert_eq!(r.then, Then::Refused(Refusal::NoPlace));
    assert_ne!(Refusal::NoPlace, Refusal::OutOfReach);
    assert_eq!(Refusal::from_code(Refusal::NoPlace.code()), Some(Refusal::NoPlace));
    // An actor that is in the world but not placed in a cell has no place either.
    let ghost = host.world.place(FormId::PLAYER_BASE, None, [0.0; 3], [0.0; 3], 1).unwrap();
    assert_eq!(host.party_open(1, Some(ghost), &items(&[]), clerk()).then, Then::Refused(Refusal::NoPlace));
}

#[test]
fn an_npc_nothing_has_moved_is_where_the_plugin_placed_it() {
    let f = fixture();
    // Not materialised: no state of its own (a seated NPC on its furniture is like this).
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = Game::new(&f.data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    assert!(g.world.peek(clerk()).is_none(), "nothing has touched the clerk");
    let (space, _) = g.space_pos(clerk()).expect("the plugin's placement is its place");
    assert_eq!(space, FormId(CELL));
}

#[test]
fn a_greeting_that_only_takes_leave_is_said_to_the_guest_and_ends_the_talk() {
    // The greeting has the Goodbye flag: the host's own talk would open no conversation,
    // and a guest heard "nothing to say" for it. It hears the line, and the talk is over.
    let f = fixture_with(info_flag::GOODBYE, false);
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))]);
    assert_eq!(r.then, Then::Ended);
    assert!(host.party.talks.is_empty() && host.dialogue.is_none());
}

#[test]
fn a_party_guest_keeps_the_trade_a_default_guest_has_when_the_hosts_greeting_takes_leave() {
    // The host's greeting only takes leave (a story the guest has no part in), and the NPC
    // trades. A guest without Party mode is offered the trade; Party mode must offer it too.
    let f = fixture_with(info_flag::GOODBYE, true);
    let mut default_guest = game(&f, true);
    assert!(default_guest.guest_lines().contains(&FormId(I_TRADE)));
    assert!(default_guest.start_dialogue(clerk(), None).is_ok(), "the default guest can trade");
    let default_offered: Vec<FormId> = default_guest.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert!(default_offered.contains(&FormId(I_TRADE)) && !default_offered.contains(&FormId(I_CHAT)) && !default_offered.contains(&FormId(I_DELIVER)), "{default_offered:?}");

    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_ne!(r.then, Then::Refused(Refusal::NothingToSay), "not nothing to say");
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))], "the greeting is said");
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_BYE)), "{offered:?}");
    assert!(host.dialogue.is_none(), "the host's own screen is not in a conversation");
    // The way out ends it.
    let bye = offered.iter().position(|i| *i == FormId(I_BYE)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), bye, FormId(I_BYE));
    assert_eq!(r.then, Then::Ended);
    assert!(host.party.talks.is_empty() && host.dialogue.is_none());
}

#[test]
fn a_party_guest_gets_quest_topics_and_the_trade_together_and_a_default_guest_only_the_trade() {
    let f = fixture_with(0, true);
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let offered = choices(&open(&mut host, guest, &[(KEY, 1)]));
    for want in [I_DELIVER, I_CHAT, I_TRADE, I_BYE] {
        assert!(offered.contains(&FormId(want)), "{want:X} in {offered:X?}");
    }
    // The trade is still on offer after another line is picked.
    let at = offered.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[(KEY, 1)]), at, FormId(I_CHAT));
    assert!(choices(&r).contains(&FormId(I_TRADE)));
    // Without Party mode: the trade, no quest topics.
    let mut default_guest = game(&f, true);
    assert!(default_guest.start_dialogue(clerk(), None).is_ok());
    let default_offered: Vec<FormId> = default_guest.dialogue.as_ref().unwrap().choices.iter().map(|c| c.info).collect();
    assert!(default_offered.contains(&FormId(I_TRADE)), "{default_offered:?}");
    assert!(!default_offered.contains(&FormId(I_CHAT)) && !default_offered.contains(&FormId(I_DELIVER)), "{default_offered:?}");
}

#[test]
fn the_hosts_goodbye_greeting_leaves_no_speech_on_the_host() {
    // The guest hears the greeting through the reply; the host's own game says nothing.
    let f = fixture_with(info_flag::GOODBYE, true);
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    assert_eq!(r.lines, vec![(FormId(GREETING), FormId(I_HELLO))]);
    assert!(host.speech.is_empty(), "no line left on the host: {:?}", host.speech.iter().map(|s| s.info).collect::<Vec<_>>());
}

#[test]
fn the_trade_is_not_added_inside_a_lines_own_choices_and_goodbye_stays_last() {
    let f = fixture_opts(Opts { trade: true, submenu: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let offered = choices(&open(&mut host, guest, &[]));
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_ASK)));
    assert_eq!(offered.last(), Some(&FormId(I_BYE)), "the way out is last: {offered:?}");
    let at = offered.iter().position(|i| *i == FormId(I_ASK)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_ASK));
    let inner = choices(&r);
    assert!(inner.contains(&FormId(I_YES)), "{inner:?}");
    assert!(!inner.contains(&FormId(I_TRADE)), "no trade inside the question: {inner:?}");
}

#[test]
fn an_npc_with_no_line_for_the_guest_still_trades_with_it() {
    // The greeting is for whoever carries the key; the guest does not, so the host's own
    // game has no greeting for it. Without Party mode the guest is offered the trade.
    let f = fixture_opts(Opts { trade: true, hello_needs_key: true, ..Opts::default() });
    let mut default_guest = game(&f, true);
    assert!(default_guest.start_dialogue(clerk(), None).is_ok());
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_BYE)), "{offered:?}");
    assert!(!offered.contains(&FormId(I_CHAT)), "no quest topics without a greeting: {offered:?}");
    // A NPC with nothing to trade still has nothing to say.
    let f = fixture_opts(Opts { hello_needs_key: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    assert_eq!(open(&mut host, guest, &[]).then, Then::Refused(Refusal::NothingToSay));
}

#[test]
fn a_talking_activator_is_served_and_picked_through_where_the_guest_stands() {
    // An intercom speaks through a clerk who stands far from it: the guest stands at the
    // intercom, so the reach of a pick is the intercom's, not the clerk's.
    let f = fixture_opts(Opts { trade: true, intercom: true, ..Opts::default() });
    let (mut host, guest) = host_with_guest(&f, 100.0);
    host.world.get(FormId(TACT_REF)).unwrap().cell = Some(FormId(CELL));
    host.world.get(clerk()).unwrap().pos = [5000.0, 0.0, 0.0];
    let e = host.extra.entry(FormId(TACT_REF)).or_default();
    e.talking_actor = Some(clerk());
    e.talking_actor_set = true;
    assert_eq!(host.talker(FormId(TACT_REF)), (clerk(), Some(FormId(TACT_REF))));
    let r = host.party_open(1, Some(guest), &items(&[]), FormId(TACT_REF));
    let offered = choices(&r);
    assert!(offered.contains(&FormId(I_TRADE)) && offered.contains(&FormId(I_CHAT)), "{offered:?}");
    let at = offered.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_CHAT));
    assert_ne!(r.then, Then::Refused(Refusal::OutOfReach), "the clerk is far, the intercom is where the guest is");
    assert!(choices(&r).contains(&FormId(I_TRADE)), "the trade is still on offer after a pick");
}

#[test]
fn a_line_the_host_cannot_say_now_leaves_the_list_and_the_rest_stays() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = talking(&f, &mut host, stand_in);
    let before = shown(&guest);
    let at = before.iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    // A transient Busy refusal (e.g. incomplete item snapshot on the host) keeps every
    // choice on screen so the guest can retry.
    guest.choose(at).unwrap();
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert_eq!(shown(&guest), before, "Busy keeps the picked line retryable");
    assert!(guest.party.guest.is_some(), "the talk stays open");
    assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::Busy)));
    // An unsayable refusal removes only that line and keeps the rest.
    later(&mut guest);
    guest.party.notice = None;
    guest.choose(at).unwrap();
    guest.party_reply(Reply::refused(Refusal::NotAvailable));
    let left: Vec<FormId> = before.iter().copied().filter(|i| *i != FormId(I_CHAT)).collect();
    assert_eq!(shown(&guest), left, "not offered again and again");
    assert!(guest.party.guest.is_some(), "the talk goes on");
    assert_eq!(guest.party.notice, Some(Notice::PickRefused(Refusal::NotAvailable)));
}

#[test]
fn a_guests_goodbye_closes_the_talk_whatever_the_host_does() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let bye_at = |g: &Game| g.dialogue.as_ref().unwrap().choices.iter().position(|c| c.goodbye).expect("a way out is offered");
    // The host refuses it (busy loading, a menu open): the talk closes here, the host is told.
    let mut guest = talking(&f, &mut host, stand_in);
    let bye = bye_at(&guest);
    let info = guest.dialogue.as_ref().unwrap().choices[bye].info;
    guest.choose(bye).unwrap();
    assert_eq!(guest.party.out, vec![Request::Pick { index: bye, info }], "the host still hears the Goodbye, for its line and scripts");
    guest.party.out.clear();
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none(), "closed");
    assert_eq!(guest.party.out, vec![Request::Leave]);
    assert_eq!(guest.party.notice, None, "nothing to explain: the player left");
    // The host does not answer: closed after GOODBYE_WAIT on the real clock.
    let mut guest = talking(&f, &mut host, stand_in);
    let bye = bye_at(&guest);
    guest.choose(bye).unwrap();
    guest.party.out.clear();
    guest.party.clock += GOODBYE_WAIT / 2.0;
    guest.party_tick();
    assert!(guest.dialogue.is_some(), "the host's farewell may still come");
    guest.party.clock += GOODBYE_WAIT;
    guest.party_tick();
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none(), "closed without the host");
    assert_eq!(guest.party.out, vec![Request::Leave]);
    // The host answers in time: its line is said, then the talk is over as always.
    let mut guest = talking(&f, &mut host, stand_in);
    let bye = bye_at(&guest);
    let info = guest.dialogue.as_ref().unwrap().choices[bye].info;
    guest.choose(bye).unwrap();
    let r = host.party_pick(1, Some(stand_in), &items(&[]), bye, info);
    guest.party_reply(r);
    for _ in 0..8 {
        if guest.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
            guest.skip_response();
        }
    }
    assert!(guest.dialogue.is_none(), "over after the farewell");
}

#[test]
fn clicks_while_the_host_answers_are_not_taken_and_a_paused_world_does_not_hold_the_wait() {
    let f = fixture();
    let (mut host, stand_in) = host_with_guest(&f, 100.0);
    let mut guest = talking(&f, &mut host, stand_in);
    let at = shown(&guest).iter().position(|i| *i == FormId(I_CHAT)).unwrap();
    guest.choose(at).unwrap();
    // Fast clicks while the answer is out: none is taken or queued.
    for _ in 0..10 {
        assert!(guest.choose(0).is_err());
    }
    assert_eq!(guest.party.out.len(), 1, "one request, not eleven");
    // A refusal puts the list back; a click at once is still too soon.
    guest.party_reply(Reply::refused(Refusal::Busy));
    guest.party.clock += MIN_GAP / 2.0;
    assert!(guest.choose(at).is_err(), "within MIN_GAP");
    guest.party.clock += MIN_GAP;
    guest.party.out.clear();
    guest.choose(at).unwrap();
    // Every player is in a menu: the world (game time) stands still, the real clock does not.
    let game_time = guest.time;
    guest.party.clock += WAIT / 2.0;
    guest.party_tick();
    assert!(guest.dialogue.is_some(), "still waiting");
    guest.party.clock += WAIT;
    guest.party_tick();
    assert_eq!(guest.time, game_time);
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none(), "given up, not held forever");
    assert_eq!(guest.party.notice, Some(Notice::NoAnswer), "and the player is told");
    assert_eq!(guest.party.out.last(), Some(&Request::Leave));
    // The answer that comes late: its items are taken (the host's world made them), nothing opens.
    guest.party_reply_late(&Reply { lines: vec![(FormId(T_CHAT), FormId(I_CHAT))], then: Then::Ended, items: vec![(FormId(CASH), 5)] });
    assert_eq!(count(&mut guest, FormId::PLAYER_REF, CASH), 5);
    assert!(guest.dialogue.is_none() && guest.party.guest.is_none());
    // Free to talk again; an unanswered opening times out on the real clock too, and a
    // stray refusal once no opening or talk is active raises no PickRefused notice.
    later(&mut guest);
    assert!(guest.start_dialogue(clerk(), None).is_ok());
    guest.party.notice = None;
    guest.party.clock += WAIT + 1.0;
    guest.party_tick();
    assert!(guest.party.opening.is_none());
    assert_eq!(guest.party.notice, Some(Notice::NoAnswer));
    guest.party.notice = None;
    guest.party_reply(Reply::refused(Refusal::Busy));
    assert_eq!(guest.party.notice, None);
}

// ---- a companion in Party mode (#7801) ----------------------------------------------------

/// The characters of the two guests (their stable IDs, `coop_companions::CharacterId`).
const HIRER: u64 = 0xA1;
const OTHER: u64 = 0xB2;

/// A host's world with the clerk a companion and two guests: guest 1 (character [`HIRER`])
/// beside the clerk, guest 2 (character [`OTHER`]) across the shop; both in the session,
/// so the host knows each one's stand-in.
fn host_with_two_guests(f: &Fixture) -> (Game<'_>, FormId, FormId) {
    let (mut g, hirer) = host_with_guest(f, 100.0);
    let other = g.world.place(FormId::PLAYER_BASE, Some(FormId(CELL)), [-300.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
    g.coop_actors.insert(other, "Other".into());
    g.coop_companions_tick(true, [(HIRER, hirer), (OTHER, other)].into_iter().collect());
    (g, hirer, other)
}

fn companion_fixture() -> Fixture {
    fixture_opts(Opts { companion: true, ..Opts::default() })
}

#[test]
fn a_companion_hired_in_party_mode_joins_the_guest_and_stays_friendly_to_every_player() {
    let f = companion_fixture();
    let (mut host, hirer, other) = host_with_two_guests(&f);
    let r = open(&mut host, hirer, &[]);
    let offered = choices(&r);
    let at = offered.iter().position(|i| *i == FormId(I_HIRE)).expect("the hire line is offered");
    let r = host.party_pick(1, Some(hirer), &items(&[]), at, FormId(I_HIRE));
    assert_eq!(r.then, Then::Ended, "the hire ends the talk, as without Party mode");
    assert!(!host.party.talks.contains_key(&1));
    // The guest leads it, not the host: its stand-in is the follow target.
    assert!(host.is_teammate(clerk()), "hired");
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER), "the hiring guest leads it");
    assert_eq!(host.follow_target(clerk()), hirer);
    // Every player is on its side: the other guest, the hirer and the host.
    for p in [other, hirer, FormId::PLAYER_REF] {
        assert!(!host.would_attack(clerk(), p), "the companion would attack {p}: {:?}", host.hostility_text(clerk(), p));
        assert!(!host.would_attack(p, clerk()));
        assert_eq!(host.reaction_to(clerk(), p), fnv_game::provocation::ALLY, "{p}");
    }
    // The hit of another player is a stray one, never a reason to turn.
    assert!(!host.attacked_by(clerk(), other), "a stray hit by the other player");
    assert!(!host.would_attack(clerk(), other));
}

#[test]
fn a_companion_line_of_a_guest_the_host_cannot_name_is_not_run_as_the_hosts() {
    let f = companion_fixture();
    // A guest whose character is not in the session (no stand-in the host knows).
    let (mut host, guest) = host_with_guest(&f, 100.0);
    let r = open(&mut host, guest, &[]);
    let at = choices(&r).iter().position(|i| *i == FormId(I_HIRE)).unwrap();
    let r = host.party_pick(1, Some(guest), &items(&[]), at, FormId(I_HIRE));
    assert_eq!(r.then, Then::Refused(Refusal::NotAvailable));
    assert!(!host.is_teammate(clerk()), "not hired as the host's companion");
    assert!(host.coop_party.leader_of(clerk()).is_none());
    assert!(host.party.talks.contains_key(&1), "the talk goes on");
}

#[test]
fn a_party_guest_sends_a_companions_hire_line_over_the_companions_wire() {
    let f = companion_fixture();
    let (mut host, hirer, _other) = host_with_two_guests(&f);
    let mut guest = talking(&f, &mut host, hirer);
    let at = shown(&guest).iter().position(|i| *i == FormId(I_HIRE)).expect("the hire line is shown");
    // The host offers this guest the clerk's hire line (`Game::coop_offers_for`).
    assert_eq!(host.coop_offers_for(HIRER, clerk()), vec![FormId(I_HIRE)]);
    guest.coop_view.offers.insert(clerk(), vec![FormId(I_HIRE)]);
    guest.choose(at).unwrap();
    assert_eq!(guest.coop_view.out, vec![fnv_game::coop_companions::Request::Line { actor: clerk(), info: FormId(I_HIRE) }]);
    assert!(!guest.party.out.iter().any(|r| matches!(r, Request::Pick { .. })), "not a party pick: {:?}", guest.party.out);
    assert!(guest.party.out.contains(&Request::Leave), "the host's talk is let go");
    assert!(guest.dialogue.is_none(), "the talk ends, as without Party mode");
    // The host runs it as the companions' wire does: the guest leads the clerk.
    assert_eq!(host.coop_companion_line(HIRER, clerk(), FormId(I_HIRE)), Ok(true));
    assert_eq!(host.coop_party.leader_of(clerk()), Some(HIRER));
}
