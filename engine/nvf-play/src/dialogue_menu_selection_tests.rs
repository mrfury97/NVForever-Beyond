//! #7553 (BUG-0192): the hand-built dialogue menu's first draw after a failed speech
//! challenge, before another input. Tile rendering is off here (no `DialogTiles`: the
//! hand-built menu draws, `draw`'s tile branch is not taken); the tile painter is another
//! path, not tested here. The frame: `crate::dialogue::input` (Enter chooses the selected
//! challenge, which fails), the hand-off `crate::dialogue::draw`, then this module's
//! [`draw`], in one update.
use fnv_extender::traits::*;
use super::*;
use crate::script::ScriptState;
use crate::sim::SimState;
use crate::PlayState;
use bevy::input::mouse::AccumulatedMouseScroll;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_esm::Plugin;
use fnv_game::dialogue::{Choice, Conversation};
use fnv_sim::FormId;

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}
fn z(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}
fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}
fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}

const ACTOR: u32 = 0x301;
/// A plain topic and line.
const PLAIN: (u32, u32) = (0xa01, 0xa02);
/// A Say Once speech challenge: failed, it cannot be said again and its row goes.
const ONCE: (u32, u32) = (0xa03, 0xa04);
/// A repeatable speech challenge: failed, its row stays (darkened).
const AGAIN: (u32, u32) = (0xa05, 0xa06);

/// INFO DATA's first flags byte: Say Once is bit 2, Speech Challenge bit 7 [documented:
/// schemas/fnv/gameplay.json INFO DATA flags1, from xEdit wbDefinitionsFNV.pas]; DNAM 3 is
/// Average [documented: the same file's INFO DNAM].
fn world() -> (ScriptState, SimState) {
    let info = |id: u32, text: &str, flags: u8, challenge: bool| {
        let mut subs = vec![sub(b"DATA", vec![0, 0, flags, 0]), sub(b"TRDT", vec![0; 24]), sub(b"NAM1", z(text))];
        if challenge {
            subs.push(sub(b"DNAM", 3u32.to_le_bytes().to_vec()));
        }
        record(b"INFO", id, &subs)
    };
    let topic = |(t, i): (u32, u32), text: &str, flags: u8, challenge: bool| {
        [record(b"DIAL", t, &[sub(b"EDID", z(&format!("Topic{t:X}"))), sub(b"FULL", z(text))]), group(t.to_le_bytes(), 7, &info(i, text, flags, challenge))].concat()
    };
    let npc = |id: u32| record(b"NPC_", id, &[sub(b"EDID", z(&format!("Npc{id:X}")))]);
    let placed = record(b"ACHR", ACTOR, &[sub(b"EDID", z("TalkerRef")), sub(b"NAME", 0x801u32.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = [record(b"CELL", 0x200, &[sub(b"DATA", vec![1])]), group(0x200u32.to_le_bytes(), 6, &group(0x200u32.to_le_bytes(), 8, &placed))].concat();
    let bytes = [
        record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
        group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE.0), npc(0x801)].concat()),
        group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cell))),
        group(
            *b"DIAL",
            0,
            &[topic(PLAIN, "Tell me about the town.", 0, false), topic(ONCE, "Trust me.", 0x84, true), topic(AGAIN, "Come on, trust me.", 0x80, true)].concat(),
        ),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "SelectionFrame.esm".into()).unwrap()];
    let mut script = ScriptState::over_plugins(&plugins);
    let rt = script.rt.as_mut().unwrap();
    let forms = rt.game.world.forms;
    let refs = rt.game.world.placed;
    let sim = SimState { forms, refs, world: std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default())) };
    (script, sim)
}

fn choice((topic, info): (u32, u32)) -> Choice {
    Choice { topic: FormId(topic), info: FormId(info), chars: 1, prompt: false, goodbye: false, darkened: false, challenge: None, dumb: false }
}

/// The hand-built menu over a conversation offering `offered`, the player's Speech 0.
fn app(offered: &[(u32, u32)]) -> App {
    let (mut script, sim) = world();
    let rt = script.rt.as_mut().unwrap();
    fnv_game::functions::set_actor_value_current(&mut rt.game, FormId::PLAYER_REF, fnv_game::actor_values::SPEECH, 0.0).unwrap();
    rt.game.dialogue = Some(Conversation {
        actor: FormId(ACTOR),
        through: None,
        line: None,
        choices: offered.iter().copied().map(choice).collect(),
        topic_list: true,
        lines: 1,
        then: None,
        ending: false,
    });
    let mut phys = crate::phys::PhysState::default();
    let _ = phys.place_player([0.; 3], 48., 400.);
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(script)
        .insert_resource(sim)
        .insert_resource(phys)
        .insert_resource(State::new(PlayState::Dialogue))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<AccumulatedMouseScroll>()
        .init_resource::<crate::bindings::Bindings>()
        .init_resource::<Assets<Image>>()
        .init_resource::<crate::pad::PadGlyphs>()
        .insert_resource(crate::dialogue_touch::TouchDialogue { enabled: false, ..crate::dialogue_touch::TouchDialogue::default() })
        .init_resource::<DialogueMenu>()
        .insert_resource(GoodbyeHint(true))
        .configure_sets(Update, (crate::PlaySet::Scripts, crate::PlaySet::Ui).chain())
        .add_systems(Update, draw.in_set(crate::PlaySet::Ui).in_set(DrawMenu));
    crate::dialogue::install_classic_input_fixture(&mut app);
    app
}

/// One frame with `key` gone down (and up again after it).
fn frame(app: &mut App, key: Option<KeyCode>) {
    if let Some(k) = key {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(k);
    }
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release_all();
    keys.clear();
}

/// What the draw left: the choices offered, the selection the menu drew with, and the
/// choices whose frame shows.
fn drawn(app: &mut App) -> (Vec<FormId>, usize, Vec<usize>) {
    let offered = app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.dialogue.as_ref().map(|c| c.choices.iter().map(|c| c.topic).collect()).unwrap_or_default();
    let selected = app.world().resource::<DialogueMenu>().selected;
    let mut q = app.world_mut().query::<(&Frame, &Visibility)>();
    let mut framed: Vec<usize> = q.iter(app.world()).filter(|(_, v)| **v != Visibility::Hidden).map(|(f, _)| f.0).collect();
    framed.sort();
    (offered, selected, framed)
}

#[test]
fn a_failed_last_challenge_that_takes_its_row_leaves_another_choice_framed() {
    let mut app = app(&[PLAIN, ONCE]);
    frame(&mut app, None);
    assert_eq!(drawn(&mut app), (vec![FormId(PLAIN.0), FormId(ONCE.0)], 0, vec![0]), "opened on the first choice, framed");
    frame(&mut app, Some(KeyCode::ArrowDown));
    let (_, selected, framed) = drawn(&mut app);
    assert_eq!((selected, framed), (1, vec![1]), "Down selects the challenge, the last row");
    // Enter chooses it; Speech 0 fails it; with no failure line its Say Once row goes and
    // the same list stays. The first draw after, before any other input:
    frame(&mut app, Some(KeyCode::Enter));
    let (offered, selected, framed) = drawn(&mut app);
    assert_eq!(offered, vec![FormId(PLAIN.0)], "the failed Say Once challenge's row went, the other choice stays");
    assert!(selected < offered.len(), "the selection is a choice offered: {selected} of {}", offered.len());
    assert_eq!(framed, vec![0], "the choice left is framed on the very next draw");
}

#[test]
fn a_failed_challenge_that_keeps_its_row_stays_framed() {
    // The control: a repeatable challenge fails, its row stays (darkened), the selection with it.
    let mut app = app(&[PLAIN, AGAIN]);
    frame(&mut app, None);
    frame(&mut app, Some(KeyCode::ArrowDown));
    frame(&mut app, Some(KeyCode::Enter));
    let (offered, selected, framed) = drawn(&mut app);
    assert_eq!(offered, vec![FormId(PLAIN.0), FormId(AGAIN.0)], "a repeatable challenge keeps its row");
    assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.dialogue.as_ref().unwrap().choices[1].darkened);
    assert_eq!((selected, framed), (1, vec![1]), "the failed challenge stays selected and framed");
}

/// #9197: a script's own entry (ITR's AddDialogueTopicEntry, added while the list is built
/// in ITR:OnDialogueMenuBuild) is a row of the menu after the list's choices; chosen, it
/// fires ITR:OnDialogueTopicSelected with the speaker and its id, and the list stays.
#[test]
fn a_script_entry_added_while_the_list_is_built_is_a_row_that_fires_its_event() {
    let mut app = app(&[PLAIN]);
    {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let g = &mut script.rt.as_mut().unwrap().game;
        g.run_source(
            r#"SetEventHandler "ITR:OnDialogueMenuBuild" (begin function {ref rSpeaker}
AddDialogueTopicEntry "Ask about the bounty." 77
end)
SetEventHandler "ITR:OnDialogueTopicSelected" (begin function {ref rSpeaker, int iID}
PrintC "%i|%g" rSpeaker iID
end)"#,
            Default::default(),
        )
        .unwrap();
        // A list built as the conversation builds it (`Game::build_choices`), which runs
        // ITR:OnDialogueMenuBuild. The fixture's topics belong to no quest, so that list
        // offers none of them: the conversation keeps the choice it offers.
        let def = g.data.infos.get(&FormId(PLAIN.1)).unwrap().clone();
        let _ = g.build_choices(FormId(ACTOR), FormId(PLAIN.0), &def);
        assert_eq!(g.itr_topic_entries(), [("Ask about the bounty.".to_string(), 77)], "the handler added its entry while the list was built");
    }
    frame(&mut app, None);
    let own = app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.dialogue.as_ref().unwrap().choices.len();
    assert!(own > 0, "the list built offers the conversation's own choices");
    let rows: Vec<String> = app.world().resource::<DialogueMenu>().view.as_ref().unwrap().choices.iter().map(|c| c.label.clone()).collect();
    assert_eq!(rows.len(), own + 1, "the entry is a row after the choices: {rows:?}");
    assert_eq!(rows[own], "Ask about the bounty.");
    for _ in 0..own {
        frame(&mut app, Some(KeyCode::ArrowDown));
    }
    let (offered, selected, framed) = drawn(&mut app);
    assert_eq!((selected, framed), (own, vec![own]), "Down reaches the entry's row and frames it");
    frame(&mut app, Some(KeyCode::Enter));
    let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    assert_eq!(game.console_out, [format!("{ACTOR:08X}|77")], "ITR:OnDialogueTopicSelected with the speaker and the id");
    let (after, selected, framed) = drawn(&mut app);
    assert_eq!(after, offered, "the conversation's choices stay");
    assert_eq!((selected, framed), (own, vec![own]), "the entry's row stays selected and framed");
}
