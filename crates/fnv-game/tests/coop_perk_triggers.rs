//! The triggers that ask the player's perks, which every co-op player sets off
//! (`fnv_game::Game::coop_perk_triggers`): the Wild Wasteland traits' special places are
//! built so (a trigger whose `OnTriggerEnter player` block asks `player.HasPerk`, plays
//! a sound, shows a message and may bring things in). A synthetic plugin built in memory,
//! its scripts compiled from source at load; no game data.
//!
//! Picked: that trigger. Not picked: the same with a quest stage set, and a trigger that
//! asks nothing of the perks. On the host a guest's actor walking in runs the script for
//! that guest: its perks answer `HasPerk`, its screen gets the message and the sound, the
//! world gets what the script brought in. Alone, nothing changes.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop::CoopNotice;
use fnv_game::game::{event, Game, GameConfig};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const QUEST: u32 = 0x310;
const PERK: u32 = 0x320;
const NOT_A_PERK: u32 = 0x321;
const SOUND: u32 = 0x330;
const MESSAGE: u32 = 0x331;
const MESSAGE_BUTTONS: u32 = 0x332;
const MESSAGE_BOX: u32 = 0x333;
const MESSAGE_FMT: u32 = 0x334;
const S_WILD: u32 = 0x900;
const S_STORY: u32 = 0x901;
const S_PLAIN: u32 = 0x902;
const S_ONCE: u32 = 0x903;
const S_SPENT: u32 = 0x904;
const S_BOX_TRIG: u32 = 0x905;
const S_ENC_TRIG: u32 = 0x906;
const S_ENC_NEAR: u32 = 0x907;
const B_WILD: u32 = 0xA00;
const B_STORY: u32 = 0xA01;
const B_PLAIN: u32 = 0xA02;
const B_ACTOR: u32 = 0xA03;
const B_ONCE: u32 = 0xA04;
const B_SPENT: u32 = 0xA05;
const B_BOX_TRIG: u32 = 0xA06;
const B_ENC_TRIG: u32 = 0xA07;
const B_ENC_NEAR: u32 = 0xA08;
const R_WILD: u32 = 0xB00;
const R_STORY: u32 = 0xB01;
const R_PLAIN: u32 = 0xB02;
const R_BROUGHT: u32 = 0xB03;
const R_GUEST: u32 = 0xB04;
const R_OTHER_GUEST: u32 = 0xB05;
const R_ONCE: u32 = 0xB06;
const R_SPENT: u32 = 0xB07;
const R_BOX_TRIG: u32 = 0xB08;
const R_ENC_TRIG: u32 = 0xB09;
const R_ENC_NEAR: u32 = 0xB0A;
const R_AMBUSH_A: u32 = 0xB0B;
const R_AMBUSH_B: u32 = 0xB0C;
const R_AMBUSH_C: u32 = 0xB0D;

/// A placed reference's "initially disabled" record flag.
const INITIALLY_DISABLED: u32 = 0x800;

fn f32b(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// A script compiled from its source at load (it declares a string variable, which
/// makes the build compile it).
fn source_script(fid: u32, edid: &str, source: &str) -> Vec<u8> {
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), &[(1, "sSource", 0)], &[]);
    subs.push(sub(b"SCTX", format!("scn {edid}\nstring_var sSource\n{source}").into_bytes()));
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(edid))], subs].concat())
}

fn acti(fid: u32, edid: &str, script: u32) -> Vec<u8> {
    record(b"ACTI", 0, fid, &[sub(b"EDID", z(edid)), sub(b"SCRI", script.to_le_bytes().to_vec())])
}

fn placed(sig: &[u8; 4], flags: u32, fid: u32, edid: &str, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(sig, flags, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn npc(fid: u32, edid: &str) -> Vec<u8> {
    let mut acbs = 0u32.to_le_bytes().to_vec();
    acbs.extend([0u8; 16]);
    acbs.extend(0i16.to_le_bytes());
    acbs.extend(0u16.to_le_bytes());
    record(b"NPC_", 0, fid, &[sub(b"EDID", z(edid)), sub(b"ACBS", acbs), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())])
}

fn plugin_bytes() -> Vec<u8> {
    let body = "begin OnTriggerEnter player\nif player.HasPerk TestTrait\nPlaySound TestSound\nShowMessage TestMessage\nTestBroughtRef.Enable\nendif\nend\n";
    let scripts = [
        source_script(S_WILD, "TestWildTriggerScript", body),
        source_script(S_STORY, "TestStoryTriggerScript", "begin OnTriggerEnter player\nif player.HasPerk TestTrait\nSetStage TestQuest 10\nendif\nend\n"),
        // Once-by-variable kind (as in WWRatCaveSoundScript): once, by a variable of its own.
        source_script(S_ONCE, "TestOnceTriggerScript", "short doonce
begin OnTriggerEnter player
if player.HasPerk TestTrait && doonce == 0
PlaySound TestSound
ShowMessage TestMessage
set doonce to 1
endif
end
"),
        // The generic one's kind: once, by disabling itself.
        source_script(S_SPENT, "TestSpentTriggerScript", "begin OnTriggerEnter player
if player.HasPerk TestTrait
PlaySound TestSound
ShowMessage TestMessage
endif
disable
end
"),
        source_script(S_PLAIN, "TestPlainTriggerScript", "begin OnTriggerEnter player\nTestBroughtRef.Enable\nend\n"),
        // Perk trigger that shows unsupported message types (buttons, message box, format arg).
        source_script(S_BOX_TRIG, "TestBoxTriggerScript", "short n
begin OnTriggerEnter player
if player.HasPerk TestTrait
set n to 1
ShowMessage TestButtonsMessage
ShowMessage TestBoxMessage
ShowMessage TestFmtMessage n
endif
end
"),
        // Random-encounter ambush trigger (enables two initially-disabled actors, no HasPerk).
        source_script(S_ENC_TRIG, "TestEncTriggerScript", "begin OnTriggerEnter player
TestAmbushARef.Enable
TestAmbushBRef.Enable
PlaySound TestSound
ShowMessage TestMessage
end
"),
        // Random-encounter GameMode distance ambush that also asks player.HasPerk.
        source_script(S_ENC_NEAR, "TestEncNearScript", "begin GameMode
if GetDistance player < 500
TestAmbushCRef.Enable
if player.HasPerk TestTrait
ShowMessage TestMessage
endif
endif
end
"),
    ]
    .concat();
    let npcs = [npc(0x7, "Player"), npc(B_ACTOR, "TestActor")].concat();
    let actis = [
        acti(B_WILD, "TestWildTrigger", S_WILD),
        acti(B_STORY, "TestStoryTrigger", S_STORY),
        acti(B_PLAIN, "TestPlainTrigger", S_PLAIN),
        acti(B_ONCE, "TestOnceTrigger", S_ONCE),
        acti(B_SPENT, "TestSpentTrigger", S_SPENT),
        acti(B_BOX_TRIG, "TestBoxTrigger", S_BOX_TRIG),
        acti(B_ENC_TRIG, "TestEncTrigger", S_ENC_TRIG),
        acti(B_ENC_NEAR, "TestEncNear", S_ENC_NEAR),
    ]
    .concat();
    let quest = record(b"QUST", 0, QUEST, &[sub(b"EDID", z("TestQuest")), sub(b"DATA", [vec![0, 50, 0, 0], f32b(0.0)].concat())]);
    let perks = [
        record(b"PERK", 0, PERK, &[sub(b"EDID", z("TestTrait")), sub(b"DATA", vec![1, 1, 1, 1, 0])]),
        record(b"PERK", 0, NOT_A_PERK + 1, &[sub(b"EDID", z("OtherTrait")), sub(b"DATA", vec![1, 1, 1, 1, 0])]),
    ]
    .concat();
    let sound = record(b"SOUN", 0, SOUND, &[sub(b"EDID", z("TestSound"))]);
    let messages = [
        record(b"MESG", 0, MESSAGE, &[sub(b"EDID", z("TestMessage")), sub(b"DESC", z("...")), sub(b"DNAM", 0u32.to_le_bytes().to_vec()), sub(b"TNAM", 4u32.to_le_bytes().to_vec())]),
        record(b"MESG", 0, MESSAGE_BUTTONS, &[sub(b"EDID", z("TestButtonsMessage")), sub(b"DESC", z("Pick")), sub(b"DNAM", 1u32.to_le_bytes().to_vec()), sub(b"ITXT", z("Yes")), sub(b"ITXT", z("No"))]),
        record(b"MESG", 0, MESSAGE_BOX, &[sub(b"EDID", z("TestBoxMessage")), sub(b"DESC", z("Notice")), sub(b"DNAM", 1u32.to_le_bytes().to_vec())]),
        record(b"MESG", 0, MESSAGE_FMT, &[sub(b"EDID", z("TestFmtMessage")), sub(b"DESC", z("Value %.0f")), sub(b"DNAM", 0u32.to_le_bytes().to_vec()), sub(b"TNAM", 4u32.to_le_bytes().to_vec())]),
    ]
    .concat();
    let refs = [
        placed(b"REFR", 0, R_WILD, "TestWildRef", B_WILD, 0.0),
        placed(b"REFR", 0, R_STORY, "TestStoryRef", B_STORY, 100.0),
        placed(b"REFR", 0, R_PLAIN, "TestPlainRef", B_PLAIN, 200.0),
        placed(b"REFR", INITIALLY_DISABLED, R_BROUGHT, "TestBroughtRef", B_PLAIN, 300.0),
        placed(b"REFR", 0, R_ONCE, "TestOnceRef", B_ONCE, 600.0),
        placed(b"REFR", 0, R_SPENT, "TestSpentRef", B_SPENT, 700.0),
        placed(b"REFR", 0, R_BOX_TRIG, "TestBoxTrigRef", B_BOX_TRIG, 800.0),
        placed(b"REFR", 0, R_ENC_TRIG, "TestEncTrigRef", B_ENC_TRIG, 900.0),
        placed(b"REFR", 0, R_ENC_NEAR, "TestEncNearRef", B_ENC_NEAR, 410.0),
        placed(b"ACHR", INITIALLY_DISABLED, R_AMBUSH_A, "TestAmbushARef", B_ACTOR, 910.0),
        placed(b"ACHR", INITIALLY_DISABLED, R_AMBUSH_B, "TestAmbushBRef", B_ACTOR, 920.0),
        placed(b"ACHR", INITIALLY_DISABLED, R_AMBUSH_C, "TestAmbushCRef", B_ACTOR, 420.0),
        placed(b"ACHR", 0, R_GUEST, "TestGuestRef", B_ACTOR, 400.0),
        placed(b"ACHR", 0, R_OTHER_GUEST, "TestOtherGuestRef", B_ACTOR, 500.0),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(b"PERK", &perks),
        top(b"SOUN", &sound),
        top(b"MESG", &messages),
        top(b"NPC_", &npcs),
        top(b"ACTI", &actis),
        top(b"SCPT", &scripts),
        top(b"QUST", &quest),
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
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopPerkTriggers.esm".into()).unwrap()];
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

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g
}

/// The guest `R_GUEST` walks into the trigger: what the engine reports.
fn walks_in(g: &mut Game, who: u32) {
    g.ref_event(FormId(R_WILD), event::ON_TRIGGER_ENTER, Some(Value::Ref(who)), Some(FormId(who)));
}

fn messages(g: &Game) -> usize {
    g.events.iter().filter(|e| matches!(e.kind, EventKind::MessageShown { .. })).count()
}

#[test]
fn the_triggers_that_ask_the_perks_are_picked_by_what_their_scripts_do() {
    let f = fixture();
    let g = game(&f);
    let found = g.coop_perk_triggers();
    assert!(found.contains(&FormId(S_WILD)), "{found:?}");
    assert!(!found.contains(&FormId(S_STORY)), "a trigger that sets a stage is the story's: {found:?}");
    assert!(!found.contains(&FormId(S_PLAIN)), "a trigger that asks no perk: {found:?}");
}

#[test]
fn a_perk_trigger_counts_only_with_other_players_in_the_game() {
    let f = fixture();
    let mut g = game(&f);
    assert!(!g.coop_perk_trigger(FormId(R_WILD)), "alone: nothing changes");
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    assert!(g.coop_perk_trigger(FormId(R_WILD)));
    assert!(!g.coop_perk_trigger(FormId(R_STORY)));
    assert!(!g.coop_perk_trigger(FormId(R_PLAIN)));
}

#[test]
fn a_guest_with_the_trait_walking_in_sees_the_event_and_the_host_does_not_get_its_message() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    // The host's own player lacks the trait; the guest's character has it.
    assert_eq!(g.set_coop_perks(FormId(R_GUEST), &[PERK]), 1);
    assert!(!g.world.is_enabled(FormId(R_BROUGHT)).unwrap());
    walks_in(&mut g, R_GUEST);
    assert!(g.world.is_enabled(FormId(R_BROUGHT)).unwrap(), "what the script brought in is the world's");
    assert_eq!(
        g.take_coop_notices(),
        vec![CoopNotice::Shown { to: FormId(R_GUEST), message: FormId(MESSAGE) }, CoopNotice::Heard { to: FormId(R_GUEST), sound: FormId(SOUND), system: false }].into_iter().rev().collect::<Vec<_>>(),
        "the sound and the message go to the guest that walked in"
    );
    assert!(g.sound_requests.is_empty(), "nothing plays on the host's side");
    assert_eq!(messages(&g), 0, "nothing shows on the host's screen");
    assert_eq!(g.coop_acting, None, "the run is over");
}

#[test]
fn a_guest_without_the_trait_sees_nothing_whatever_the_host_holds() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    // The host has the trait; the guest told the host it has none.
    g.player.perks.insert(FormId(PERK), 1);
    g.set_coop_perks(FormId(R_GUEST), &[]);
    walks_in(&mut g, R_GUEST);
    assert!(!g.world.is_enabled(FormId(R_BROUGHT)).unwrap());
    assert!(g.take_coop_notices().is_empty());
    // A guest whose game has not told the host yet holds none either.
    g.coop_actors.insert(FormId(R_OTHER_GUEST), "C".into());
    walks_in(&mut g, R_OTHER_GUEST);
    assert!(!g.world.is_enabled(FormId(R_BROUGHT)).unwrap());
}

#[test]
fn a_guests_perks_are_kept_only_as_far_as_they_are_perks_of_the_load_order() {
    let f = fixture();
    let mut g = game(&f);
    // Not another player's actor: nothing kept.
    assert_eq!(g.set_coop_perks(FormId(R_GUEST), &[PERK]), 0);
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    // A form that is no perk (a forged list) counts for nothing; one that is a perk does.
    assert_eq!(g.set_coop_perks(FormId(R_GUEST), &[NOT_A_PERK, 0xDEAD_BEEF, PERK]), 1);
    assert!(g.coop_has_perk(FormId(R_GUEST), FormId(PERK)));
    assert!(!g.coop_has_perk(FormId(R_GUEST), FormId(NOT_A_PERK)));
    // The newest list replaces the last.
    g.set_coop_perks(FormId(R_GUEST), &[]);
    assert!(!g.coop_has_perk(FormId(R_GUEST), FormId(PERK)));
}

#[test]
fn the_hosts_own_player_walking_in_is_as_it_was_alone() {
    let f = fixture();
    // Alone, and with a guest in the game: the host's player's perks, sound and message,
    // on the host's side.
    for guest in [false, true] {
        let mut g = game(&f);
        if guest {
            g.coop_actors.insert(FormId(R_GUEST), "B".into());
        }
        g.player.perks.insert(FormId(PERK), 1);
        walks_in(&mut g, FormId::PLAYER_REF.0);
        assert!(g.world.is_enabled(FormId(R_BROUGHT)).unwrap(), "guest: {guest}");
        assert_eq!(g.sound_requests.len(), 1, "guest: {guest}");
        assert_eq!(messages(&g), 1, "guest: {guest}");
        assert!(g.take_coop_notices().is_empty(), "guest: {guest}");
    }
}

#[test]
fn a_trigger_that_is_not_a_perk_trigger_takes_no_other_player_for_the_player() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    // The plain trigger and the story's are held for the player; a guest's actor is not it.
    g.ref_event(FormId(R_PLAIN), event::ON_TRIGGER_ENTER, Some(Value::Ref(R_GUEST)), Some(FormId(R_GUEST)));
    assert!(!g.world.is_enabled(FormId(R_BROUGHT)).unwrap());
}

fn enters(g: &mut Game, trigger: u32, who: u32) {
    g.ref_event(FormId(trigger), event::ON_TRIGGER_ENTER, Some(Value::Ref(who)), Some(FormId(who)));
}

fn told(g: &mut Game) -> usize {
    g.take_coop_notices().len()
}

/// A once-by-variable trigger (the rat cave's): each player has its message and sound
/// once, whoever came first; the host's own as it was.
#[test]
fn each_player_gets_a_once_trigger_once() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    g.coop_actors.insert(FormId(R_OTHER_GUEST), "C".into());
    g.player.perks.insert(FormId(PERK), 1);
    g.set_coop_perks(FormId(R_GUEST), &[PERK]);
    g.set_coop_perks(FormId(R_OTHER_GUEST), &[PERK]);
    // The host first: its own message and sound, on its side.
    enters(&mut g, R_ONCE, FormId::PLAYER_REF.0);
    assert_eq!((g.sound_requests.len(), messages(&g), told(&mut g)), (1, 1, 0));
    enters(&mut g, R_ONCE, FormId::PLAYER_REF.0);
    assert_eq!((g.sound_requests.len(), messages(&g)), (1, 1), "the host's once");
    // The guest after the host: still gets its own.
    enters(&mut g, R_ONCE, R_GUEST);
    assert_eq!(told(&mut g), 2, "its message and its sound");
    enters(&mut g, R_ONCE, R_GUEST);
    assert_eq!(told(&mut g), 0, "once");
    // A third player has its own too, and the host's side is as it was.
    enters(&mut g, R_ONCE, R_OTHER_GUEST);
    assert_eq!(told(&mut g), 2);
    assert_eq!((g.sound_requests.len(), messages(&g)), (1, 1));
}

/// A trigger that disables itself (the generic one): in a co-op game spent for the player
/// that set it off, standing for the rest.
#[test]
fn a_trigger_that_disables_itself_is_spent_for_one_player_only() {
    let f = fixture();
    // The host alone in a co-op game (a lobby is open, nobody has joined): the host never
    // sees it again, as when it was disabled, but it stands for a player who joins.
    let mut alone = game(&f);
    alone.coop_game = true;
    alone.player.perks.insert(FormId(PERK), 1);
    enters(&mut alone, R_SPENT, FormId::PLAYER_REF.0);
    assert_eq!(messages(&alone), 1);
    enters(&mut alone, R_SPENT, FormId::PLAYER_REF.0);
    assert_eq!(messages(&alone), 1);
    assert!(alone.world.is_enabled(FormId(R_SPENT)).unwrap());

    let mut g = game(&f);
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    g.set_coop_perks(FormId(R_GUEST), &[PERK]);
    g.player.perks.insert(FormId(PERK), 1);
    enters(&mut g, R_SPENT, FormId::PLAYER_REF.0);
    assert_eq!(messages(&g), 1);
    assert!(g.world.is_enabled(FormId(R_SPENT)).unwrap(), "it stands for the others");
    enters(&mut g, R_SPENT, FormId::PLAYER_REF.0);
    assert_eq!(messages(&g), 1, "spent for the host");
    enters(&mut g, R_SPENT, R_GUEST);
    assert_eq!(told(&mut g), 2, "the guest after the host still gets it");
    enters(&mut g, R_SPENT, R_GUEST);
    assert_eq!(told(&mut g), 0, "spent for the guest");
    assert!(g.world.is_enabled(FormId(R_SPENT)).unwrap());
}

/// The host played alone first: its spent trigger is in the save, so a guest that joins
/// the loaded game still gets it and the host does not get it again.
#[test]
fn a_trigger_the_host_spent_alone_is_kept_in_the_save_for_a_guest_who_joins() {
    let f = fixture();
    let mut host = game(&f);
    host.coop_game = true;
    host.player.perks.insert(FormId(PERK), 1);
    enters(&mut host, R_SPENT, FormId::PLAYER_REF.0);
    assert_eq!(messages(&host), 1);
    let snap = host.snapshot();
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::restore(&f.data, world, GameConfig::default(), &snap).unwrap();
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    g.set_coop_perks(FormId(R_GUEST), &[PERK]);
    enters(&mut g, R_SPENT, FormId::PLAYER_REF.0);
    assert_eq!(messages(&g), 0, "the host does not get it again");
    enters(&mut g, R_SPENT, R_GUEST);
    assert_eq!(told(&mut g), 2, "the guest does");
}

/// Single player is as it was: the trigger's own `disable` is done, nothing is spent and
/// the save gains nothing; a save with a spent set (made in a co-op game) keeps it.
#[test]
fn single_player_still_disables_the_trigger_and_saves_nothing_new() {
    let f = fixture();
    let mut g = game(&f);
    g.player.perks.insert(FormId(PERK), 1);
    enters(&mut g, R_SPENT, FormId::PLAYER_REF.0);
    assert_eq!(messages(&g), 1);
    assert!(!g.world.is_enabled(FormId(R_SPENT)).unwrap(), "disabled, as ever");
    assert!(g.coop_trigger_spent.is_empty());
    assert!(g.snapshot().perk_triggers_spent.is_empty());
    // The doonce trigger runs its block once through its own variable.
    enters(&mut g, R_ONCE, FormId::PLAYER_REF.0);
    enters(&mut g, R_ONCE, FormId::PLAYER_REF.0);
    assert_eq!(g.sound_requests.len(), 1 + 1, "one sound for each trigger, once each");
}

/// Messages with buttons, the Message Box flag, or format arguments are out of scope for
/// guest-run perk triggers and must be dropped rather than leaking onto the host's screen.
#[test]
fn unsupported_guest_messages_are_dropped_and_do_not_leak_to_host() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    g.set_coop_perks(FormId(R_GUEST), &[PERK]);
    enters(&mut g, R_BOX_TRIG, R_GUEST);
    assert!(g.message_box.is_none(), "guest message box must not open on the host");
    assert_eq!(messages(&g), 0, "unsupported guest messages must not emit on the host");
    assert!(g.take_coop_notices().is_empty(), "unsupported guest messages are not forwarded");
    assert_eq!(g.coop_acting, None, "the run is over");

    // Control: the host's own player still gets its messages and message box as before.
    g.player.perks.insert(FormId(PERK), 1);
    enters(&mut g, R_BOX_TRIG, FormId::PLAYER_REF.0);
    assert_eq!(messages(&g), 3, "the host still sees all three messages");
    assert!(g.message_box.is_some(), "the host still opens its message box");
    assert!(g.take_coop_notices().is_empty());
}

/// Random encounters preserve their existing behavior: their `ShowMessage` and `PlaySound`
/// stay on the host and their `player.HasPerk` still reads the host's perks, not a guest's.
#[test]
fn random_encounters_preserve_host_perks_messages_and_sounds() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_actors.insert(FormId(R_GUEST), "B".into());
    g.set_coop_perks(FormId(R_GUEST), &[PERK]);
    assert!(g.coop_encounter(FormId(R_ENC_TRIG)));
    assert!(!g.coop_perk_trigger(FormId(R_ENC_TRIG)));
    assert!(g.coop_encounter(FormId(R_ENC_NEAR)));
    assert!(!g.coop_perk_trigger(FormId(R_ENC_NEAR)));

    // Encounter trigger fired with a guest actor: ambush enables, message and sound stay host's.
    enters(&mut g, R_ENC_TRIG, R_GUEST);
    assert!(g.world.is_enabled(FormId(R_AMBUSH_A)).unwrap());
    assert!(g.world.is_enabled(FormId(R_AMBUSH_B)).unwrap());
    assert_eq!(g.sound_requests.len(), 1, "encounter sound stays on the host");
    assert_eq!(messages(&g), 1, "encounter message stays on the host");
    assert!(g.take_coop_notices().is_empty(), "encounter does not divert to guest notices");
    assert_eq!(g.coop_acting, None);

    // GameMode encounter nearest the guest (x=410 vs guest x=400, host x=0): distance uses
    // nearest player (enables ambush), but player.HasPerk still reads the host's perks.
    g.ref_event(FormId(R_ENC_NEAR), event::GAME_MODE, None, None);
    assert!(g.world.is_enabled(FormId(R_AMBUSH_C)).unwrap(), "nearest player distance still triggers ambush");
    assert_eq!(messages(&g), 1, "guest perk does not satisfy encounter player.HasPerk");
    assert!(g.take_coop_notices().is_empty());

    // Giving the perk to the host satisfies the encounter's player.HasPerk as before.
    g.player.perks.insert(FormId(PERK), 1);
    g.ref_event(FormId(R_ENC_NEAR), event::GAME_MODE, None, None);
    assert_eq!(messages(&g), 2, "host perk satisfies encounter player.HasPerk");
    assert!(g.take_coop_notices().is_empty());
}
