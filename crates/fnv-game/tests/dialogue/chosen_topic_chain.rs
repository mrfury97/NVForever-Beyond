//! Which line a topic the player chooses says when some of its lines carry on a chain
//! (dialogue.md §3.4, `Game::select_choice_line`; issue #8178). The shapes are the ones
//! the masters hold, with our own ids and texts [observed: fnvtool dialogue lines --all]:
//!
//! - a topic that stores an opener with a condition, the opener's follow-ups without
//!   one, and then the opener for the other case (which leads into the same chain);
//! - a topic whose Say Once opener is spent, leaving only its follow-up;
//! - a topic with no line of its own that shares (INFC / INFX) a line that carries on a
//!   chain under the topic it is stored in.
//!
//! A line that only a line of another topic names as its follow-up is in the main
//! fixture (`a_topic_chosen_says_its_first_line_even_when_that_line_is_a_follow_up_elsewhere`).

use super::*;

const T_HUB: u32 = 0xC50;
const T_PLAN: u32 = 0xC51;
const T_ONCE: u32 = 0xC52;
const T_SHARED: u32 = 0xC53;
const H_HUB: u32 = 0xC60;
const P_OPEN: u32 = 0xC61;
const P_NEXT: u32 = 0xC62;
const P_END: u32 = 0xC63;
const P_ALT: u32 = 0xC64;
const O_OPEN: u32 = 0xC65;
const O_NEXT: u32 = 0xC66;

fn line(id: u32, text: &'static str) -> L {
    L { id, quest: QA, speaker: Some(NPC1), responses: vec![(1, text, 0)], ..L::default() }
}

fn chain_fixture() -> Fixture {
    let hub = topic(T_HUB, "ChainHub", "Ask.", topic_type::TOPIC, 0, 50.0, vec![L { choices: vec![T_PLAN, T_ONCE, T_SHARED], ..line(H_HUB, "Well?") }]);
    let plan = topic(T_PLAN, "ChainPlan", "The plan.", topic_type::TOPIC, 0, 50.0, vec![
        L { conds: vec![gate(LT, 10.0)], follow: vec![P_NEXT], ..line(P_OPEN, "While the gate is low.") },
        L { follow: vec![P_END], ..line(P_NEXT, "And then.") },
        L { choices: vec![T_PLAN, T_ONCE, T_SHARED], ..line(P_END, "Done.") },
        L { follow: vec![P_END], ..line(P_ALT, "Once the gate is high.") },
    ]);
    let once = topic(T_ONCE, "ChainOnce", "Once.", topic_type::TOPIC, 0, 50.0, vec![
        L { flags: info_flag::SAY_ONCE, follow: vec![O_NEXT], ..line(O_OPEN, "The first time.") },
        L { choices: vec![T_PLAN, T_ONCE, T_SHARED], ..line(O_NEXT, "Every time.") },
    ]);
    let shared = topic_sharing(T_SHARED, "ChainShared", "Shared.", topic_type::TOPIC, 0, 50.0, &[(QA, P_NEXT, 0), (QA, P_ALT, 1)], vec![]);
    let dial = [hub, plan, once, shared].concat();
    fixture_bytes(&[plugin_bytes(), top(b"DIAL", &dial)].concat())
}

/// The talk opened on the hub topic, its line said, the three choices offered.
fn at_hub(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    assert_eq!(g.start_dialogue(actor(), Some(FormId(T_HUB))), Ok(FormId(H_HUB)));
    listen(&mut g);
    assert_eq!(offered(&g), vec![T_PLAN, T_ONCE, T_SHARED]);
    g
}

fn offer_of(g: &Game, topic: u32) -> FormId {
    g.dialogue_choices().iter().find(|c| c.topic.0 == topic).map(|c| c.info).expect("the topic is offered")
}

#[test]
fn the_lines_that_carry_on_a_chain_in_their_own_topic_are_known() {
    let f = chain_fixture();
    let mut got: Vec<u32> = f.data.chain_continuations.iter().map(|i| i.0).filter(|i| (P_OPEN..=O_NEXT).contains(i)).collect();
    got.sort_unstable();
    assert_eq!(got, vec![P_NEXT, P_END, O_NEXT]);
}

/// The opener for the other case is said, not the first opener's follow-up stored
/// before it.
#[test]
fn a_chosen_topic_passes_over_its_own_chain_continuations_for_a_later_opener() {
    let f = chain_fixture();
    let g = at_hub(&f);
    assert_eq!(offer_of(&g, T_PLAN), FormId(P_OPEN), "the gate is low: the first opener");
    let mut h = game(&f);
    set_global(&mut h, G_GATE, 10.0);
    assert_eq!(h.start_dialogue(actor(), Some(FormId(T_HUB))), Ok(FormId(H_HUB)));
    listen(&mut h);
    assert_eq!(offer_of(&h, T_PLAN), FormId(P_ALT), "the gate is high: the second opener, not the first one's follow-up");
    assert_eq!(pick(&mut h, T_PLAN), FormId(P_ALT));
    listen(&mut h);
    let said: Vec<FormId> = h.events.iter().filter_map(|e| match e.kind { EventKind::LineStarted { info, .. } => Some(info), _ => None }).collect();
    assert!(said.ends_with(&[FormId(P_ALT), FormId(P_END)]), "{said:X?}");
    // Said other than as a choice, the stored first sayable line is taken.
    assert_eq!(h.select_line(actor(), Some(FormId::PLAYER_REF), FormId(T_PLAN)), Some(FormId(P_NEXT)));
}

/// With the Say Once opener spent only its follow-up is left: the topic says it.
#[test]
fn a_chain_continuation_is_said_when_no_other_line_of_the_topic_can_be() {
    let f = chain_fixture();
    let mut g = at_hub(&f);
    assert_eq!(pick(&mut g, T_ONCE), FormId(O_OPEN));
    listen(&mut g);
    assert_eq!(offer_of(&g, T_ONCE), FormId(O_NEXT));
    assert_eq!(pick(&mut g, T_ONCE), FormId(O_NEXT));
}

/// A shared line is placed in the topic by its Info Index: it is said there even though
/// it carries on a chain under the topic it is stored in.
#[test]
fn a_shared_line_is_not_passed_over_for_carrying_on_a_chain_where_it_is_stored() {
    let f = chain_fixture();
    assert_eq!(f.data.lines_tried(FormId(T_SHARED)), [P_NEXT, P_ALT].map(FormId));
    let mut g = at_hub(&f);
    assert_eq!(offer_of(&g, T_SHARED), FormId(P_NEXT));
    assert_eq!(pick(&mut g, T_SHARED), FormId(P_NEXT));
}
