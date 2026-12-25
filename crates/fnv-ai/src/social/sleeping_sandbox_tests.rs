use super::*;
use crate::goal::Goal;
use crate::sandbox::{Doing, Sandbox};
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::anim_state::AnimState;
use fnv_game::awareness::State;
use fnv_game::game::{FurnitureUse, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, World, settings::Setting};
use std::path::Path;

const CELL: FormId = FormId(0x801);
const BASE_A: FormId = FormId(0x802);
const BASE_B: FormId = FormId(0x803);
const FIRST: FormId = FormId(0x804);
const SECOND: FormId = FormId(0x805);
const BED: FormId = FormId(0x806);
const BED_BASE: FormId = FormId(0x807);
const PACKAGE: FormId = FormId(0x808);
const ROOM: Space = Space::Interior(CELL.0);
const PLAYER: Place = Place { space: ROOM, pos: [0.0; 3] };

fn sub(sig: [u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
    Subrecord { sig, data: data.into(), extended: false }
}

fn record(sig: &[u8; 4], id: FormId, subs: &[Subrecord]) -> Vec<u8> {
    let bytes = write_subrecords(subs);
    [&sig[..], &(bytes.len() as u32).to_le_bytes(), &[0; 4], &id.0.to_le_bytes(), &[0; 4],
        &15u16.to_le_bytes(), &[0; 2], &bytes].concat()
}

fn group(label: [u8; 4], kind: u32, data: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + data.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], data].concat()
}

fn fixture() -> Plugin {
    let header = record(b"TES4", FormId(0), &[sub(*b"HEDR", [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat())]);
    let npc = |id, name: &[u8]| record(b"NPC_", id, &[sub(*b"EDID", name), sub(*b"DATA", [0; 11])]);
    let placed = |sig: &[u8; 4], id, base: FormId, x: f32| record(sig, id, &[
        sub(*b"NAME", base.0.to_le_bytes()),
        sub(*b"DATA", [x.to_le_bytes().as_slice(), &[0; 20]].concat()),
    ]);
    let refs = [
        placed(b"ACHR", FIRST, BASE_A, 50.0),
        placed(b"ACHR", SECOND, BASE_B, 100.0),
        placed(b"REFR", BED, BED_BASE, 50.0),
    ].concat();
    let cell = [
        record(b"CELL", CELL, &[sub(*b"EDID", b"SocialRoom\0"), sub(*b"DATA", [1])]),
        group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &refs)),
    ].concat();
    let dialogue = [
        (0x810, b"HELLO\0".as_slice(), 1),
        (0x812, b"IdleChatter\0".as_slice(), 0),
        (0x814, b"PLAYERTHROWGRENADE\0".as_slice(), 0),
        (0x816, b"ObserveCombat\0".as_slice(), 0),
        (0x818, b"PLAYERINIRONSITES\0".as_slice(), 0),
    ].into_iter().flat_map(|(id, edid, kind): (u32, &[u8], u8)| {
        let topic = record(b"DIAL", FormId(id), &[sub(*b"EDID", edid)]);
        let response = [0u32.to_le_bytes(), 50u32.to_le_bytes(), [0; 4], [1, 0, 0, 0], [0; 4], [0; 4]].concat();
        let info = record(b"INFO", FormId(id + 1), &[
            sub(*b"DATA", [kind, 0, 0, 0]),
            // Only FIRST has an opener, so the two conversation roles are tested independently.
            sub(*b"ANAM", BASE_A.0.to_le_bytes()),
            sub(*b"TRDT", response),
            sub(*b"NAM1", b"Test line.\0"),
        ]);
        [topic, group(id.to_le_bytes(), 7, &info)].concat()
    }).collect::<Vec<_>>();
    let bytes = [
        header,
        group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE, b"Player\0"), npc(BASE_A, b"First\0"), npc(BASE_B, b"Second\0")].concat()),
        group(*b"FURN", 0, &record(b"FURN", BED_BASE, &[sub(*b"EDID", b"Bed\0")])),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
        group(*b"DIAL", 0, &dialogue),
    ].concat();
    Plugin::parse(&bytes, "SandboxSocial.esm".into()).unwrap()
}

fn with_sandboxers(second: bool, test: impl FnOnce(&mut Ai, &mut Game)) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let functions = root.join("schemas/script/functions.json");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let plugins = [fixture()];
    let order = LoadOrder::new(&plugins).unwrap();
    let refs = RefTable::build(&order, &schema);
    let mut data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(),
        &serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap(), &refs);
    let def = PackageDef { ty: PackageType::Sandbox, ..Default::default() };
    data.package_defs.insert(PACKAGE, def.clone());
    let mut forms = FormStore::build(&order, &schema);
    forms.settings.insert("faisocialchanceforconversationinterior".into(), Setting::Float(100.0));
    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig::default());
    game.set_actor_place(FormId::PLAYER_REF, Some(CELL), PLAYER.pos, 0.0).unwrap();
    let mut ai = Ai::new(Default::default());
    for actor in [FIRST, SECOND].into_iter().take(if second { 2 } else { 1 }) {
        ai.add(&game, actor).unwrap();
        let agent = ai.agents.get_mut(&actor).unwrap();
        let at = Place { space: ROOM, pos: agent.walker.feet };
        agent.package = Some(PACKAGE);
        agent.activity = Activity::There;
        agent.sandbox = Some(Sandbox::start(&game, actor, PACKAGE, &def, &Goal::Inside { space: ROOM, at }, at));
    }
    ai.social.next_chatter = Some(0.0);
    ai.social.next_try = Some(0.0);
    test(&mut ai, &mut game);
}

#[derive(Clone, Copy)]
enum Sleep {
    Awake,
    Sandbox,
    Furniture,
}

impl Sleep {
    fn apply(self, ai: &mut Ai, game: &mut Game, actor: FormId) {
        match self {
            Self::Awake => {}
            Self::Sandbox => ai.agents.get_mut(&actor).unwrap().sandbox.as_mut().unwrap().doing = Doing::Sleeping(BED),
            Self::Furniture => game.set_furniture_use(actor, Some(FurnitureUse { reference: BED, marker_id: 1, state: 3 })),
        }
    }

    fn awake(self) -> bool {
        matches!(self, Self::Awake)
    }
}

const STATES: [Sleep; 3] = [Sleep::Awake, Sleep::Sandbox, Sleep::Furniture];

#[test]
fn only_awake_sandboxers_greet_or_chatter() {
    for sleep in STATES {
        with_sandboxers(false, |ai, game| {
            sleep.apply(ai, game, FIRST);
            ai.social(game, &NavGraph::default(), 0.25);
            assert_eq!(ai.events.iter().any(|e| e.actor == FIRST && matches!(e.event, AiEvent::Hello { .. })), sleep.awake());
        });
        with_sandboxers(false, |ai, game| {
            sleep.apply(ai, game, FIRST);
            ai.social.greeted.insert(FIRST);
            ai.social(game, &NavGraph::default(), 0.25);
            assert_eq!(ai.events.iter().any(|e| e.actor == FIRST && matches!(e.event, AiEvent::IdleChatter { .. })), sleep.awake());
        });
    }
}

#[test]
fn only_awake_sandboxers_comment_on_player_actions_and_combat() {
    for sleep in STATES {
        with_sandboxers(false, |ai, game| {
            sleep.apply(ai, game, FIRST);
            game.set_anim_state(FormId::PLAYER_REF, AnimState { throwing: true, ..Default::default() });
            let mut events = Vec::new();
            ai.player_actions(game, PLAYER, &mut events);
            assert_eq!(events.iter().any(|(actor, e)| *actor == FIRST && matches!(e, AiEvent::PlayerAction { .. })), sleep.awake());
        });
        with_sandboxers(true, |ai, game| {
            sleep.apply(ai, game, FIRST);
            ai.agents.get_mut(&SECOND).unwrap().walker.feet[0] = 900.0;
            game.awareness.actors.entry(SECOND).or_default().state = State::Combat;
            let mut events = Vec::new();
            ai.observe_combat(game, &NavGraph::default(), PLAYER, &mut events);
            assert_eq!(events.iter().any(|(actor, e)| *actor == FIRST && matches!(e, AiEvent::ObserveCombat { fighter: SECOND, .. })), sleep.awake());
        });
        with_sandboxers(true, |ai, game| {
            sleep.apply(ai, game, FIRST);
            game.awareness.actors.entry(SECOND).or_default().state = State::Combat;
            // Skip commentary so the nearby fighter tests the spectator reaction.
            ai.social.observed.insert(FIRST, f64::INFINITY);
            ai.observe_combat(game, &NavGraph::default(), PLAYER, &mut Vec::new());
            assert_eq!(ai.events.iter().any(|e| e.actor == FIRST && matches!(e.event, AiEvent::SpectatorFlee { fighter: SECOND, .. })), sleep.awake());
        });
    }
}

#[test]
fn an_actor_someone_is_fighting_makes_no_comment_on_the_fight() {
    // #9602: a fighter back on its package said "none of my business" with a super mutant
    // shooting at it.
    use fnv_game::awareness::Timers;
    use fnv_game::detection::{Band, Detection};
    for (target, comments) in [(FIRST, false), (FormId::PLAYER_REF, true)] {
        with_sandboxers(true, |ai, game| {
            ai.agents.get_mut(&SECOND).unwrap().walker.feet[0] = 900.0;
            let (now, t) = (game.time, Timers::default());
            let a = game.awareness.actors.entry(SECOND).or_default();
            a.observe(target, &Detection { value: 5.0, band: Band::Detected, ..Default::default() }, [0.0; 3], now, &t);
            a.settle(SECOND, now, &t, true);
            assert_eq!(game.combat_target_of(SECOND), Some(target));
            let mut events = Vec::new();
            ai.observe_combat(game, &NavGraph::default(), PLAYER, &mut events);
            assert_eq!(events.iter().any(|(actor, e)| *actor == FIRST && matches!(e, AiEvent::ObserveCombat { .. })), comments, "the fighter fights {target}");
        });
    }
}

#[test]
fn an_actor_in_the_players_iron_sights_comments_once() {
    with_sandboxers(false, |ai, game| {
        // FIRST under the crosshair.
        game.senses.crosshair_far = Some(FIRST);
        let said = |ai: &mut Ai, game: &mut Game, sights: bool| {
            game.set_anim_state(FormId::PLAYER_REF, AnimState { iron_sights: sights, ..Default::default() });
            let mut events = Vec::new();
            ai.player_actions(game, PLAYER, &mut events);
            events.iter().any(|(actor, e)| *actor == FIRST && matches!(e, AiEvent::PlayerAction { topic: "PLAYERINIRONSITES", .. }))
        };
        // Not aiming: nothing; aiming at it: its line, once while the sights stay on it.
        assert!(!said(ai, game, false));
        assert!(said(ai, game, true));
        assert!(!said(ai, game, true));
        // Off the sights and back on, within the comment timer: still quiet.
        assert!(!said(ai, game, false));
        assert!(!said(ai, game, true));
    });
}

#[test]
fn both_sandboxers_must_be_awake_for_a_random_conversation() {
    for (starter, partner) in [(Sleep::Awake, Sleep::Awake), (Sleep::Sandbox, Sleep::Awake), (Sleep::Awake, Sleep::Sandbox),
                               (Sleep::Furniture, Sleep::Awake), (Sleep::Awake, Sleep::Furniture)] {
        with_sandboxers(true, |ai, game| {
            starter.apply(ai, game, FIRST);
            partner.apply(ai, game, SECOND);
            ai.social.greeted.extend([FIRST, SECOND]);
            ai.social.next_chatter = Some(f64::INFINITY);
            ai.social(game, &NavGraph::default(), 0.25);
            let started = starter.awake() && partner.awake();
            assert_eq!(game.in_actor_conversation(FIRST), started);
            assert_eq!(game.in_actor_conversation(SECOND), started);
            assert_eq!(ai.events.iter().any(|e| e.actor == FIRST && matches!(e.event, AiEvent::Chat { partner: SECOND, .. })), started);
        });
    }
}

#[test]
fn a_partner_who_falls_asleep_before_meeting_cannot_start_the_chat() {
    with_sandboxers(true, |ai, game| {
        ai.agents.get_mut(&FIRST).unwrap().chat = Some(Chat::Going { partner: SECOND, since: 0.0 });
        ai.agents.get_mut(&SECOND).unwrap().chat = Some(Chat::Waiting { starter: FIRST });
        Sleep::Sandbox.apply(ai, game, SECOND);
        ai.chats_on(game, &NavGraph::default());
        assert!(!game.in_actor_conversation(FIRST));
        assert!(!game.in_actor_conversation(SECOND));
        assert!(ai.agents[&FIRST].chat.is_none() && ai.agents[&SECOND].chat.is_none());
    });
}
