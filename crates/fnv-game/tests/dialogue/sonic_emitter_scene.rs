//! Issue #8178: Old World Blues' Think Tank hands over the Sonic Emitter only through one
//! path, rebuilt here from the issue's decode of OldWorldBlues.esm with our own ids [the
//! shape is documented in the issue: fnvtool script decompile / esm decode; the ids,
//! texts and the second speaker are ours]:
//!
//! - the player agrees to help (`T_HELP`); its line sets the stage gate (TestGate 10,
//!   standing in for NVDLC03MQ02 10) and offers the closing choice (`T_CLOSE`);
//! - the closing topic has no line of its own and borrows three through INFC / INFX: one
//!   said while the gate is below 10, the Say Once line that opens the emitter scene,
//!   spoken by another member through ANAM, and a fallback line;
//! - the scene's last line offers three choices; the first has the line that opens the
//!   hand-over chain, the other two borrow that same line through INFC;
//! - the hand-over chain is a run of follow-ups whose speakers alternate (ANAM), every
//!   line said through Dr. Klein (GetIsID on him), and the item comes in the end script of
//!   its last line (here: TestOut 15 stands in for the item call).
//!
//! What OldWorldBlues.esm adds to that shape [observed: fnvtool dialogue lines --all,
//! 2026-12-19]: the scene's opening line is also the follow-up (TCFU) of a line under
//! another topic. A chosen topic used to pass such a line over while its fallback could
//! be said, so the scene never played and the emitter was never handed over; now a line
//! the topic shares is said whatever it follows (dialogue.md §3.4, the other shapes in
//! chosen_topic_chain.rs). What the original does with each step is
//! observer check 8178-think-tank-emitter.

use super::*;

const KLEIN: u32 = NPC1;
const OTHER: u32 = NPC2;
const T_HELP: u32 = 0xC10;
const T_CLOSE: u32 = 0xC11;
const T_SCENE: u32 = 0xC12;
const T_HUB: u32 = 0xC13;
const T_GIVE: u32 = 0xC14;
const T_GIVE_B: u32 = 0xC15;
const T_GIVE_C: u32 = 0xC16;
const H_HELP: u32 = 0xC20;
const X_EARLY: u32 = 0xC21;
const X_SCENE: u32 = 0xC22;
const X_SCENE_LAST: u32 = 0xC23;
const X_FALLBACK: u32 = 0xC24;
/// A line elsewhere that names the scene line as its follow-up (as the add-on's data has).
const X_LEAD_IN: u32 = 0xC25;
/// The hand-over chain: `CHAIN` lines from `Y_FIRST` on.
const Y_FIRST: u32 = 0xC30;
const CHAIN: u32 = 15;
/// What the chain's last end script sets TestOut to.
const GIVEN: f32 = 15.0;

fn through_klein() -> Vec<Subrecord> {
    vec![ctda(EQ, 1.0, 0x48, KLEIN, 0)]
}

/// A line said through Dr. Klein with `speaker` as its fixed speaker.
fn said(id: u32, speaker: u32, text: &'static str) -> L {
    L { id, quest: QA, speaker: Some(speaker), conds: through_klein(), responses: vec![(1, text, 0)], ..L::default() }
}

/// The plugin with the hand-over path; `scene` changes the scene's opening line for the
/// variants, and with `lead_in` another line (`X_LEAD_IN`) names it as its follow-up.
fn emitter_fixture(lead_in: bool, scene: impl FnOnce(&mut L)) -> Fixture {
    let help = topic(T_HELP, "EmitterHelp", "Agree.", topic_type::TOPIC, 0, 50.0, vec![L {
        choices: vec![T_CLOSE],
        end: None,
        end_raw: Some(unit(0, &set(var(b'G', 1), ex(&[a("10")])), &[], &[G_GATE])),
        ..said(H_HELP, KLEIN, "Splendid.")
    }]);
    let close = topic_sharing(
        T_CLOSE, "EmitterClose", "Close.", topic_type::TOPIC, 0, 50.0,
        &[(QA, X_EARLY, 0), (QA, X_SCENE, 1), (QA, X_FALLBACK, 2)],
        vec![],
    );
    let mut opener = L { flags: info_flag::SAY_ONCE, follow: vec![X_SCENE_LAST], ..said(X_SCENE, OTHER, "Scene opens.") };
    scene(&mut opener);
    let scene_topic = topic(T_SCENE, "EmitterScene", "", topic_type::TOPIC, 0, 50.0, vec![
        opener,
        L { choices: vec![T_GIVE, T_GIVE_B, T_GIVE_C], ..said(X_SCENE_LAST, KLEIN, "Choose.") },
    ]);
    let hub = topic(T_HUB, "EmitterHub", "", topic_type::TOPIC, 0, 50.0, vec![
        L { conds: [through_klein(), vec![gate(LT, 10.0)]].concat(), ..said(X_EARLY, KLEIN, "Not yet.") },
        said(X_FALLBACK, KLEIN, "Fallback."),
    ]
    .into_iter()
    .chain(lead_in.then(|| L { follow: vec![X_SCENE], ..said(X_LEAD_IN, KLEIN, "Elsewhere.") }))
    .collect());
    let chain: Vec<L> = (0..CHAIN)
        .map(|n| {
            let speaker = if n % 2 == 0 { OTHER } else { KLEIN };
            let mut l = said(Y_FIRST + n, speaker, "And so on.");
            if n + 1 < CHAIN {
                l.follow = vec![Y_FIRST + n + 1];
            } else {
                l.end = Some("15");
            }
            l
        })
        .collect();
    let give = topic(T_GIVE, "EmitterGive", "Thanks.", topic_type::TOPIC, 0, 50.0, chain);
    let give_b = topic_sharing(T_GIVE_B, "EmitterGiveB", "Fine.", topic_type::TOPIC, 0, 50.0, &[(QA, Y_FIRST, 0)], vec![]);
    let give_c = topic_sharing(T_GIVE_C, "EmitterGiveC", "Whatever.", topic_type::TOPIC, 0, 50.0, &[(QA, Y_FIRST, 0)], vec![]);
    let dial = [help, close, scene_topic, hub, give, give_b, give_c].concat();
    fixture_bytes(&[plugin_bytes(), top(b"DIAL", &dial)].concat())
}

/// The talk opened on the help topic, its line said, the closing choice offered.
fn agreed(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    assert_eq!(g.start_dialogue(actor(), Some(FormId(T_HELP))), Ok(FormId(H_HELP)));
    listen(&mut g);
    assert_eq!(g.world.global(FormId(G_GATE)).unwrap(), 10.0, "agreeing sets the gate");
    assert_eq!(offered(&g), vec![T_CLOSE]);
    g
}

/// Listens to the hand-over chain after its first line: the follow-ups are said one after
/// another without a choice, and the last line leads nowhere, so the topic list comes
/// back (the fixture's top-level topics).
fn walk_to_the_end(g: &mut Game) {
    listen(g);
    assert!(g.dialogue.as_ref().is_some_and(|c| c.topic_list), "the chain ends on the topic list: {:X?}", offered(g));
}

#[test]
fn the_closing_choice_borrows_the_say_once_scene_line_over_the_fallback() {
    let f = emitter_fixture(false, |_| {});
    assert_eq!(f.data.lines_tried(FormId(T_CLOSE)), [X_EARLY, X_SCENE, X_FALLBACK].map(FormId));
    let mut g = agreed(&f);
    assert_eq!(g.dialogue_choices()[0].info, FormId(X_SCENE), "the gate line is past and the scene line is not yet said");
    assert_eq!(pick(&mut g, T_CLOSE), FormId(X_SCENE));
    listen(&mut g);
    assert_eq!(offered(&g), vec![T_GIVE, T_GIVE_B, T_GIVE_C]);
}

#[test]
fn every_choice_after_the_scene_walks_the_whole_hand_over_chain_to_its_end_script() {
    for choice in [T_GIVE, T_GIVE_B, T_GIVE_C] {
        let f = emitter_fixture(false, |_| {});
        let mut g = agreed(&f);
        pick(&mut g, T_CLOSE);
        listen(&mut g);
        assert_eq!(pick(&mut g, choice), FormId(Y_FIRST), "0x{choice:X}");
        walk_to_the_end(&mut g);
        let said: Vec<FormId> = g.events.iter().filter_map(|e| match e.kind { EventKind::LineStarted { info, .. } => Some(info), _ => None }).collect();
        let chain: Vec<FormId> = (0..CHAIN).map(|n| FormId(Y_FIRST + n)).collect();
        assert!(said.ends_with(&chain), "0x{choice:X}: every line of the chain is said, in order: {said:X?}");
        assert_eq!(out(&g), GIVEN, "0x{choice:X}: the last line's end script runs");
    }
}

/// The scene's opening line is Say Once: once said, the closing choice falls back to the
/// fallback line, as the data orders them.
#[test]
fn once_the_scene_was_said_the_closing_choice_says_the_fallback() {
    let f = emitter_fixture(false, |_| {});
    let mut g = agreed(&f);
    pick(&mut g, T_CLOSE);
    listen(&mut g);
    pick(&mut g, T_GIVE);
    walk_to_the_end(&mut g);
    assert_eq!(out(&g), GIVEN);
    // Talked to again in the same game: the scene line is spent for every actor.
    g.end_dialogue();
    assert_eq!(g.start_dialogue(actor(), Some(FormId(T_HELP))), Ok(FormId(H_HELP)));
    listen(&mut g);
    assert_eq!(g.dialogue_choices()[0].info, FormId(X_FALLBACK));
}

/// The add-on's own shape: the scene line is the follow-up of a line under another topic.
/// The closing choice still says it (it comes before the fallback in the topic's shared
/// lines), the hand-over runs, and afterwards the fallback is said.
#[test]
fn a_scene_line_that_is_a_follow_up_elsewhere_is_still_said_by_the_closing_choice() {
    let f = emitter_fixture(true, |_| {});
    assert!(f.data.infos[&FormId(X_LEAD_IN)].follow_ups.contains(&FormId(X_SCENE)));
    let mut g = agreed(&f);
    assert_eq!(g.dialogue_choices()[0].info, FormId(X_SCENE));
    assert_eq!(pick(&mut g, T_CLOSE), FormId(X_SCENE));
    listen(&mut g);
    assert_eq!(offered(&g), vec![T_GIVE, T_GIVE_B, T_GIVE_C]);
    pick(&mut g, T_GIVE_B);
    walk_to_the_end(&mut g);
    assert_eq!(out(&g), GIVEN);
    g.end_dialogue();
    assert_eq!(g.start_dialogue(actor(), Some(FormId(T_HELP))), Ok(FormId(H_HELP)));
    listen(&mut g);
    assert_eq!(g.dialogue_choices()[0].info, FormId(X_FALLBACK));
}

/// What would turn the path off (observer check 8178-think-tank-emitter, step 3; the
/// add-on's scene line has no Goodbye flag): NVForever's behaviour pinned.
///
/// A scene line with the Goodbye flag ends the talk when it is over, before its
/// follow-ups (`Game::finish_line`): the hand-over choices never come.
#[test]
fn a_goodbye_scene_line_ends_the_talk_before_the_hand_over_choices() {
    let f = emitter_fixture(false, |l| l.flags |= info_flag::GOODBYE);
    let mut g = agreed(&f);
    assert_eq!(pick(&mut g, T_CLOSE), FormId(X_SCENE));
    listen(&mut g);
    assert!(g.dialogue.is_none());
    assert_ne!(out(&g), GIVEN);
}
