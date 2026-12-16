use super::*;
use fnv_esm::raw::{Subrecord, write_subrecords};
use fnv_game::aid::DEHYDRATION;
use fnv_game::data::{EffectItem, MagicEffectDef, NeedStage};
use fnv_game::functions::{actor_value, set_actor_value_current};
use fnv_game::runner::{Action, Applier, apply_now};

const PLAYER: FormId = FormId::PLAYER_REF;
const WATER: FormId = FormId(0x0001_51A3);
const STAGE_SPELL: FormId = FormId(0x0015_FA1C);
const WATER_EFFECT: FormId = FormId(0x801);
const STAGE_EFFECT: FormId = FormId(0x802);
const STAGE: FormId = FormId(0x803);

fn record(sig: &[u8; 4], id: u32, sub: &[u8; 4], data: Vec<u8>) -> Vec<u8> {
    let body = write_subrecords(&[Subrecord {
        sig: *sub,
        data,
        extended: false,
    }]);
    [
        &sig[..],
        &(body.len() as u32).to_le_bytes(),
        &[0; 4],
        &id.to_le_bytes(),
        &[0; 8],
        &body,
    ]
    .concat()
}

fn group(sig: &[u8; 4], records: &[u8]) -> Vec<u8> {
    [
        &b"GRUP"[..],
        &((24 + records.len()) as u32).to_le_bytes(),
        sig,
        &[0; 12],
        records,
    ]
    .concat()
}

fn app() -> App {
    let header = record(
        b"TES4",
        0,
        b"HEDR",
        [
            1.34f32.to_le_bytes(),
            1u32.to_le_bytes(),
            0x1000u32.to_le_bytes(),
        ]
        .concat(),
    );
    let water = record(b"ALCH", WATER.0, b"EDID", b"WaterPurified\0".to_vec());
    let player = record(
        b"NPC_",
        FormId::PLAYER_BASE.0,
        b"DATA",
        [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat(),
    );
    let plugin = fnv_esm::Plugin::parse(
        &[header, group(b"ALCH", &water), group(b"NPC_", &player)].concat(),
        "WaterTest.esm".into(),
    )
    .unwrap();
    let plugins = Box::leak(vec![plugin].into_boxed_slice());
    let mut state = ScriptState::over_plugins(plugins);
    let rt = state.rt.as_mut().unwrap();
    let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
    let mut played_world = World::new(forms, refs, default());
    played_world.add_item(PLAYER, WATER, 2).unwrap();
    let schema = Box::leak(Box::new(
        fnv_esm::Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv"))
            .unwrap(),
    ));
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas/script/functions.json");
    let json = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut data = GameData::build(lo, schema, FunctionTable::load(&path).unwrap(), &json, refs);
    data.need_stages.insert(
        DEHYDRATION,
        vec![NeedStage {
            stage: STAGE,
            threshold: 200,
            spell: STAGE_SPELL,
        }],
    );
    // The two instantaneous doses take the same 63 points as the reported pilot
    // case. Only the hydration effect and the stage penalty matter to this test.
    data.magic_effects.insert(
        WATER_EFFECT,
        MagicEffectDef {
            actor_value: Some(DEHYDRATION),
            ..default()
        },
    );
    data.magic_effects.insert(
        STAGE_EFFECT,
        MagicEffectDef {
            flags: MagicEffectDef::RECOVER | MagicEffectDef::DETRIMENTAL,
            actor_value: Some(fnv_game::actor_values::ENDURANCE),
            ..default()
        },
    );
    for (item, effect, magnitude) in [(WATER, WATER_EFFECT, 63), (STAGE_SPELL, STAGE_EFFECT, 1)] {
        data.effect_items.insert(
            item,
            vec![EffectItem {
                effect,
                magnitude,
                area: 0,
                duration: 0,
                actor_value: None,
                conditions: vec![],
            }],
        );
    }
    rt.game.data = Box::leak(Box::new(data));
    rt.came_through = true;
    let mut app = App::new();
    app.insert_resource(state)
        .insert_resource(SimState {
            forms,
            refs,
            world: played_world,
        })
        .insert_resource(PlayWorld(crate::PlayData {
            lo,
            schema,
            index: Box::leak(Box::new(fnv_world::WorldIndex::default())),
            world: 0,
            interior: None,
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages: false,
        }))
        .insert_resource(Location {
            world: 0,
            interior: None,
        })
        .init_resource::<Time>()
        .init_resource::<crate::pause::PlayClock>()
        .init_resource::<crate::pause::Paused>()
        .init_resource::<crate::pause::Page>()
        .init_resource::<crate::loading::Loading>()
        .init_resource::<crate::tiles::mods::ModsPage>()
        .init_resource::<PhysState>()
        .init_resource::<ScriptHud>()
        .init_resource::<crate::corner_messages::CornerMessages>()
        .init_resource::<crate::quest_messages::QuestMessages>()
        .add_message::<RefChanged>()
        .add_message::<crate::fade::RefFade>()
        .add_message::<crate::RefRepose>()
        .add_message::<TravelRequest>()
        .add_message::<OpenContainer>()
        .add_message::<ItemUsed>()
        .add_message::<crate::furniture::UseFurniture>()
        .add_message::<crate::terminal::OpenTerminal>()
        .add_message::<crate::lockpick::OpenLockpick>()
        .add_message::<crate::save::LoadRefused>()
        .add_systems(Update, run_scripts);
    app.world_mut()
        .resource_mut::<PhysState>()
        .place_player([0.0; 3], 60.0, 1000.0);
    game(&mut app, |g| {
        g.set_hardcore(true);
        set_actor_value_current(g, PLAYER, DEHYDRATION, 265.65).unwrap();
    });
    app.update();
    assert!(game(&mut app, has_stage_spell));
    app
}

fn game<T>(app: &mut App, f: impl FnOnce(&mut Game) -> T) -> T {
    app.world_mut()
        .resource_scope(|world, mut state: Mut<ScriptState>| {
            with_world(
                state.rt.as_mut().unwrap(),
                &mut world.resource_mut::<SimState>(),
                |rt| f(&mut rt.game),
            )
        })
}

fn has_stage_spell(g: &mut Game) -> bool {
    let called = fnv_game::functions::console::call_words(
        g,
        Some(PLAYER),
        "IsSpellTarget",
        &[format!("{:08X}", STAGE_SPELL.0)],
        "hydration test",
    )
    .unwrap();
    called.value.num() == 1.0
}

fn run_held_second(app: &mut App) {
    app.insert_resource(crate::pause::PlayClock::frozen_frame(0.25));
    for _ in 0..4 {
        app.update();
    }
}

#[test]
fn dehydration_stage_clears_while_the_live_dialogue_still_holds_the_game() {
    let mut app = app();
    let before = game(&mut app, |g| {
        let actor = g
            .world
            .place(FormId::PLAYER_BASE, None, [0.0; 3], [0.0; 3], 1)
            .unwrap();
        g.dialogue = Some(fnv_game::dialogue::Conversation {
            actor,
            through: None,
            line: None,
            choices: vec![],
            topic_list: true,
            lines: 0,
            then: None,
            ending: false,
        });
        g.time
    });
    for (expected, stage) in [(202.65, true), (139.65, false)] {
        game(&mut app, |g| {
            apply_now(
                g,
                &mut Applier::default(),
                &Action::Consume {
                    item: "WaterPurified".into(),
                    actor: None,
                    label: None,
                },
            )
            .unwrap();
        });
        run_held_second(&mut app);
        game(&mut app, |g| {
            assert!(
                g.dialogue.is_some() && g.time == before,
                "dialogue holds game-mode time"
            );
            assert!((actor_value(g, PLAYER, DEHYDRATION).unwrap() - expected).abs() < 0.01);
            assert_eq!(has_stage_spell(g), stage);
        });
    }
}

#[test]
fn dehydration_stage_clears_on_the_live_pipboy_item_used_path() {
    let mut app = app();
    game(&mut app, |g| {
        g.menu = Some(fnv_game::game::menus::INVENTORY);
        set_actor_value_current(g, PLAYER, DEHYDRATION, 202.65).unwrap();
        // The inventory system already removed the item before sending ItemUsed.
        assert_eq!(g.world.remove_item(PLAYER, WATER, 1).unwrap(), 1);
    });
    app.world_mut().write_message(ItemUsed {
        item: WATER.0,
        limb: None,
    });
    run_held_second(&mut app);
    game(&mut app, |g| {
        assert_eq!(g.menu, Some(fnv_game::game::menus::INVENTORY));
        assert!((actor_value(g, PLAYER, DEHYDRATION).unwrap() - 139.65).abs() < 0.01);
        assert!(!has_stage_spell(g));
    });
}

#[test]
fn dehydration_stage_clears_on_the_next_game_mode_frame() {
    // Play runs (no menu, no conversation): the drink is left to the needs tick of the
    // scripts' frame, as in the headless run's `advance_seconds` after a `consume`.
    let mut app = app();
    for (expected, stage) in [(202.65, true), (139.65, false)] {
        game(&mut app, |g| {
            assert!(!g.in_menu());
            apply_now(
                g,
                &mut Applier::default(),
                &Action::Consume {
                    item: "WaterPurified".into(),
                    actor: None,
                    label: None,
                },
            )
            .unwrap();
        });
        app.update();
        game(&mut app, |g| {
            assert!((actor_value(g, PLAYER, DEHYDRATION).unwrap() - expected).abs() < 0.01);
            assert_eq!(has_stage_spell(g), stage);
        });
    }
}
