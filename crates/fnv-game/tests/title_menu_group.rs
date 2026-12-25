//! Authored title-start quest consumers through the ordinary source compiler.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{game::{menus, GameSnapshot, RunCtx}, trace::EventKind, Game, GameConfig, GameData};
use fnv_script::{vm::XVal, FunctionTable};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const TITLE_VISITS: u32 = 0xA00;
const TITLE_BOOTS: u32 = 0xA01;
const TITLE_QUERY: u32 = 0xA02;
const LEGACY_VISITS: u32 = 0xA03;
const ANY_VISITS: u32 = 0xA04;
const LEGACY_BOOTS: u32 = 0xA05;
const LEGACY_TITLE_QUERY: u32 = 0xA06;
const AFTER_LOAD: u32 = 0xA07;
const GAME_VISITS: u32 = 0xA08;
const TITLE_LEGACY_QUERY: u32 = 0xA09;
const ANY_TITLE_QUERY: u32 = 0xA0A;
const UNFILTERED_QUERY: u32 = 0xA0B;

struct Fixture { data: GameData, forms: FormStore, refs: RefTable }

fn source_record(id: u32, name: &str, kind: u16, body: &str) -> Vec<u8> {
    let mut fields = vec![sub(b"EDID", z(name))];
    fields.extend(unit(kind, &script(&[(0, None, Vec::new())]), &[], &[]));
    // An extender variable selects the real Auto source path, without inventing
    // extender opcode/argument bytes or changing process-wide compiler mode.
    fields.push(sub(b"SCTX", format!("scn {name}\nstring_var sourceMarker\n{body}\n").into_bytes()));
    record(b"SCPT", 0, id, &fields)
}

fn fixture() -> Fixture {
    let globals = [
        (TITLE_VISITS, "TitleVisits"), (TITLE_BOOTS, "TitleBoots"), (TITLE_QUERY, "TitleQuery"),
        (LEGACY_VISITS, "LegacyVisits"), (ANY_VISITS, "AnyVisits"), (LEGACY_BOOTS, "LegacyBoots"),
        (LEGACY_TITLE_QUERY, "LegacyTitleQuery"), (AFTER_LOAD, "AfterLoad"), (GAME_VISITS, "GameVisits"),
        (TITLE_LEGACY_QUERY, "TitleLegacyQuery"), (ANY_TITLE_QUERY, "AnyTitleQuery"), (UNFILTERED_QUERY, "UnfilteredQuery"),
    ].into_iter().map(|(id, name)| record(b"GLOB", 0, id, &[
        sub(b"EDID", z(name)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec()),
    ])).collect::<Vec<_>>().concat();
    let sources = [
        source_record(0xB00, "OwnedTitleBoot", 1, r#"
Begin MenuMode 4
  set TitleVisits to TitleVisits + 1
  set TitleQuery to MenuMode 4
  set TitleLegacyQuery to MenuMode 1013
  if GetGameRestarted
    set TitleBoots to TitleBoots + 1
    SetEventHandler "PostLoadGame" OwnedAfterLoad
  endif
End"#),
        source_record(0xB01, "OwnedLegacyBlocks", 1, r#"
Begin MenuMode 1013
  set LegacyVisits to LegacyVisits + 1
  set LegacyTitleQuery to MenuMode 4
  set UnfilteredQuery to MenuMode
End
Begin MenuMode
  set AnyVisits to AnyVisits + 1
  set AnyTitleQuery to MenuMode 4
End
Begin GameMode
  set GameVisits to GameVisits + 1
End"#),
        source_record(0xB02, "OwnedLegacyBoot", 1, r#"
Begin MenuMode 1013
  if GetGameRestarted
    set LegacyBoots to LegacyBoots + 1
  endif
End"#),
        source_record(0xB03, "OwnedAfterLoad", 0, r#"
float status
Begin Function {status}
  set AfterLoad to AfterLoad + status
End"#),
    ].concat();
    let quests = (0..3u32).map(|i| record(b"QUST", 0, 0xC00 + i, &[
        sub(b"EDID", z(&format!("OwnedTitleQuest{i}"))), sub(b"SCRI", (0xB00 + i).to_le_bytes().to_vec()),
        sub(b"DATA", [vec![fnv_game::quest::START_GAME_ENABLED, 0, 0, 0], 0.01f32.to_le_bytes().to_vec()].concat()),
    ])).collect::<Vec<_>>().concat();
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player")),
        sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let bytes = [tes4(), top(b"NPC_", &player), top(b"GLOB", &globals), top(b"SCPT", &sources), top(b"QUST", &quests)].concat();
    let plugins = [Plugin::parse(&bytes, "OwnedTitleStartup.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    assert_eq!(data.source_units.len(), 4, "all four authored SCPT units must select source compilation");
    for source in &data.source_units {
        assert!(source.error.is_none(), "source setup: {source:?}");
        assert!(source.unknown_functions.is_empty() && source.unknown_enums.is_empty(), "source setup: {source:?}");
    }
    for i in 0..3 {
        assert_eq!(data.quests[&FormId(0xC00 + i)].script, Some(FormId(0xB00 + i)));
        assert!(data.script(FormId(0xB00 + i)).is_some(), "attached source unit has a real dispatch entry");
    }
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, frame_seconds: 0.02, ..Default::default() });
    g.new_game();
    g
}
fn value(g: &Game<'_>, id: u32) -> f32 { g.world.global(FormId(id)).unwrap() }
fn query(g: &mut Game<'_>, code: u16) -> XVal {
    g.run_query(&format!("Begin Function {{}}\nSetFunctionValue (MenuMode {code})\nEnd\n"), RunCtx::default()).unwrap()
}
fn clean(g: &Game<'_>) {
    assert!(!g.events.iter().any(|e| matches!(e.kind, EventKind::Stub { .. } | EventKind::Unhandled { .. }
        | EventKind::Skipped { .. } | EventKind::ScriptError { .. } | EventKind::CallFailed { .. } | EventKind::ArgUnread { .. })), "{:?}", g.events);
}

#[test]
fn source_title_start_registers_the_recipient_before_the_load_event() {
    let f = fixture(); let mut g = game(&f);
    g.came_through_start_menu(3, 0.02);
    assert_eq!(value(&g, TITLE_VISITS), 3.0, "the real startup consumer must admit the source group-4 block");
    assert_eq!((value(&g, TITLE_BOOTS), value(&g, LEGACY_BOOTS)), (1.0, 1.0));
    assert_eq!((value(&g, TITLE_QUERY), value(&g, TITLE_LEGACY_QUERY)), (1.0, 1.0));
    assert_eq!((value(&g, LEGACY_VISITS), value(&g, ANY_VISITS), value(&g, GAME_VISITS)), (3.0, 3.0, 0.0));
    assert_eq!(g.dispatch_event("PostLoadGame", vec![XVal::Num(1.0)], None), 1);
    assert_eq!(value(&g, AFTER_LOAD), 1.0, "the registered source UDF must receive the load event");
    assert_eq!(query(&mut g, 4), XVal::Num(0.0), "the title context ends before the load recipient runs");
    clean(&g);
}

#[test]
fn ordinary_pause_pages_and_gameplay_keep_their_existing_admission() {
    let f = fixture(); let mut g = game(&f);
    g.open_menu(menus::START);
    g.frames(2);
    assert_eq!((value(&g, TITLE_VISITS), value(&g, LEGACY_VISITS), value(&g, ANY_VISITS)), (0.0, 2.0, 2.0));
    assert_eq!((query(&mut g, 4), query(&mut g, menus::START)), (XVal::Num(0.0), XVal::Num(1.0)));
    assert_eq!(value(&g, UNFILTERED_QUERY), 1.0, "the unfiltered query still sees an ordinary open pause menu");
    g.close_menu();
    g.open_menu(menus::MESSAGE);
    let clock = g.time;
    g.page_tick(menus::START);
    assert_eq!(g.menu, Some(menus::MESSAGE));
    assert_eq!(g.time, clock);
    assert_eq!((value(&g, TITLE_VISITS), value(&g, LEGACY_VISITS), value(&g, ANY_VISITS)), (0.0, 3.0, 2.0));
    assert_eq!(value(&g, LEGACY_TITLE_QUERY), 0.0, "a held pause page is not a title frame");
    g.close_menu();
    g.page_tick(menus::INVENTORY);
    assert_eq!((value(&g, TITLE_VISITS), value(&g, LEGACY_VISITS), value(&g, ANY_VISITS)), (0.0, 3.0, 2.0));
    g.tick();
    assert_eq!((value(&g, TITLE_VISITS), value(&g, GAME_VISITS)), (0.0, 1.0));
    assert_eq!(query(&mut g, 4), XVal::Num(0.0));
    clean(&g);
}

#[test]
fn title_queries_work_inside_retained_legacy_and_unfiltered_blocks() {
    let f = fixture(); let mut g = game(&f);
    g.came_through_start_menu(2, 0.02);
    assert_eq!(value(&g, LEGACY_TITLE_QUERY), 1.0, "group-4 function query must share the admitted startup context");
    assert_eq!(value(&g, ANY_TITLE_QUERY), 1.0);
    // The unfiltered function's existing held-page semantics are not changed here.
    assert_eq!(value(&g, UNFILTERED_QUERY), 0.0);
    assert_eq!((value(&g, LEGACY_VISITS), value(&g, ANY_VISITS)), (2.0, 2.0), "each retained block runs once per startup frame");
    g.page_tick(menus::START);
    assert_eq!(value(&g, LEGACY_TITLE_QUERY), 0.0);
    assert_eq!((value(&g, LEGACY_VISITS), value(&g, ANY_VISITS)), (3.0, 2.0));
    clean(&g);
}

#[test]
fn repeated_start_frames_keep_restart_consumption_and_restore_has_no_title_context() {
    let f = fixture(); let mut g = game(&f);
    g.came_through_start_menu(1, 0.02);
    assert_eq!(value(&g, TITLE_VISITS), 1.0);
    g.came_through_start_menu(2, 0.02);
    assert_eq!((value(&g, TITLE_VISITS), value(&g, TITLE_BOOTS), value(&g, LEGACY_BOOTS)), (3.0, 1.0, 1.0));
    assert_eq!(g.dispatch_event("PostLoadGame", vec![XVal::Num(1.0)], None), 1);
    let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
    let snapshot: GameSnapshot = serde_json::from_slice(&bytes).unwrap();
    let world = World::restore(g.world.forms, g.world.placed, &snapshot.sim).unwrap();
    let mut back = fnv_extender::restore(g.data, world, g.cfg, &snapshot).unwrap();
    assert_eq!(query(&mut back, 4), XVal::Num(0.0));
    back.page_tick(menus::START);
    assert_eq!(value(&back, TITLE_VISITS), 3.0, "restoring does not retain the temporary startup phase");
    back.came_through_start_menu(1, 0.02);
    assert_eq!(value(&back, TITLE_VISITS), 4.0);
    assert_eq!(query(&mut back, 4), XVal::Num(0.0));
    clean(&g); clean(&back);
}

#[test]
fn a_load_starts_the_start_game_quests_of_plugins_added_since_the_save() {
    let f = fixture(); let mut g = game(&f);
    // A quest the game stopped stays stopped through the load.
    assert!(g.stop_quest(FormId(0xC02)));
    let mut snapshot: GameSnapshot = serde_json::from_slice(&serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap()).unwrap();
    // The save was made before the plugin of quest 0xC01 was added: no entry for it (#2944).
    snapshot.quests.remove(&FormId(0xC01));
    let world = World::restore(g.world.forms, g.world.placed, &snapshot.sim).unwrap();
    let back = fnv_extender::restore(g.data, world, g.cfg, &snapshot).unwrap();
    assert!(back.quests[&FormId(0xC01)].running, "a start-game-enabled quest the save does not know starts with the load");
    assert!(back.quests[&FormId(0xC00)].running, "a running quest stays running");
    assert!(!back.quests[&FormId(0xC02)].running, "a quest the save holds stopped stays stopped");
}

#[test]
fn start_menu_frames_run_whole_past_their_time_limit_and_name_the_slowest_scripts() {
    // #6102, #7900: the limit is a watchdog: a limit of zero (a machine slower than any)
    // still runs every frame, and says it went over.
    let f = fixture(); let mut g = game(&f);
    let progress = std::sync::Arc::new(fnv_game::start_frames::StartFramesProgress::default());
    let report = g.came_through_start_menu_within(5, 0.02, std::time::Duration::ZERO, Some(progress.clone()));
    assert_eq!((report.ran, report.asked, report.over_limit), (5, 5, true));
    assert!(report.unfinished.is_empty(), "{:?}", report.unfinished);
    assert_eq!(value(&g, LEGACY_VISITS), 5.0, "every frame runs all its blocks");
    assert!(progress.running().is_none(), "no script is left marked running once the frames end");
    let named: Vec<FormId> = report.slowest.iter().map(|s| s.0).collect();
    for script in [0xB00, 0xB01, 0xB02] {
        assert!(named.contains(&FormId(script)), "{script:X} ran and is counted: {:?}", report.slowest);
    }
    let label = &report.slowest.iter().find(|s| s.0 == FormId(0xB01)).unwrap().1;
    assert!(label.contains("OwnedLegacyBlocks") && label.contains("OwnedTitleStartup.esm"), "{label}");
    // The UDF the title block registered runs outside the frames: not counted as theirs.
    assert_eq!(g.dispatch_event("PostLoadGame", vec![XVal::Num(1.0)], None), 1);
    clean(&g);

    // Without a limit, the same frames, and no warning.
    let mut g = game(&f);
    let report = g.came_through_start_menu_within(4, 0.02, std::time::Duration::MAX, None);
    assert_eq!((report.ran, report.over_limit), (4, false));
    assert_eq!(value(&g, LEGACY_VISITS), 4.0);
    clean(&g);
}

const LATE_VISITS: u32 = 0xA20;
const LATE_REGISTERED: u32 = 0xA21;
const STARTER_QUEST: u32 = 0xC20;
const LATE_QUEST: u32 = 0xC21;

/// A start-game quest whose MenuMode 1013 block starts a second quest on its `start_at`th
/// frame; the second quest registers, as an MCM mod adds itself to MCM's list, once its
/// own MenuMode 1013 timer has counted half a second of menu time (#7900).
fn late_fixture(start_at: u32) -> Fixture {
    let globals = [(LATE_VISITS, "LateVisits"), (LATE_REGISTERED, "LateRegistered")]
        .into_iter()
        .map(|(id, name)| record(b"GLOB", 0, id, &[sub(b"EDID", z(name)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())]))
        .collect::<Vec<_>>()
        .concat();
    let sources = [
        source_record(0xB20, "LateStarterScript", 1, &format!(r#"
int frames
Begin MenuMode 1013
  set frames to frames + 1
  if frames == {start_at}
    StartQuest LateMcmQuest
  endif
End"#)),
        source_record(0xB21, "LateMcmScript", 1, r#"
float timer
Begin MenuMode 1013
  set LateVisits to LateVisits + 1
  set timer to timer + GetSecondsPassed
  if timer >= 0.5
    set LateRegistered to 1
  endif
End"#),
    ]
    .concat();
    let quests = [
        record(b"QUST", 0, STARTER_QUEST, &[
            sub(b"EDID", z("LateStarterQuest")), sub(b"SCRI", 0xB20u32.to_le_bytes().to_vec()),
            sub(b"DATA", [vec![fnv_game::quest::START_GAME_ENABLED, 0, 0, 0], 0.01f32.to_le_bytes().to_vec()].concat()),
        ]),
        record(b"QUST", 0, LATE_QUEST, &[
            sub(b"EDID", z("LateMcmQuest")), sub(b"SCRI", 0xB21u32.to_le_bytes().to_vec()),
            sub(b"DATA", [vec![0, 0, 0, 0], 0.01f32.to_le_bytes().to_vec()].concat()),
        ]),
    ]
    .concat();
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let bytes = [tes4(), top(b"NPC_", &player), top(b"GLOB", &globals), top(b"SCPT", &sources), top(b"QUST", &quests)].concat();
    let plugins = [Plugin::parse(&bytes, "LateMcm.esp".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    for source in &data.source_units {
        assert!(source.error.is_none() && source.unknown_functions.is_empty(), "source setup: {source:?}");
    }
    Fixture { data, forms, refs }
}

#[test]
fn a_quest_started_during_the_start_menus_frames_gets_its_frames_and_registers() {
    // #7900: the second quest starts on frame 40 of 60; it used to get 20 frames (a third
    // of a second), too few for its half-second timer, and never registered.
    let f = late_fixture(40);
    let mut g = game(&f);
    let report = g.came_through_start_menu_within(60, 1.0 / 60.0, std::time::Duration::MAX, None);
    assert_eq!(value(&g, LATE_VISITS), 60.0, "the late quest ran its 60 frames");
    assert_eq!(value(&g, LATE_REGISTERED), 1.0, "and its timer ran out: it registered");
    assert_eq!((report.asked, report.ran), (60, 100), "40 more frames, for it");
    assert!(report.unfinished.is_empty(), "{:?}", report.unfinished);
    assert!(g.quests[&FormId(STARTER_QUEST)].running && g.quests[&FormId(LATE_QUEST)].running);
    clean(&g);

    // The frames are not waited out for a quest that nothing has started by their end.
    let f = late_fixture(230);
    let mut g = game(&f);
    let report = g.came_through_start_menu_within(60, 1.0 / 60.0, std::time::Duration::MAX, None);
    assert_eq!((report.ran, value(&g, LATE_VISITS)), (60, 0.0));
    assert!(report.unfinished.is_empty() && g.quests.get(&FormId(LATE_QUEST)).is_none_or(|q| !q.running));
    clean(&g);
}

#[test]
fn start_menu_registration_is_the_same_on_a_slow_machine_and_a_fast_one() {
    // #7900: the frames end on the game's state, not on the clock. A slow machine (the
    // watchdog's limit already passed, as when every script runs slowly) and a fast one
    // (no limit) run the same frames, and the same quest registers.
    let f = late_fixture(40);
    let run = |limit: std::time::Duration| {
        let mut g = game(&f);
        let report = g.came_through_start_menu_within(60, 1.0 / 60.0, limit, None);
        clean(&g);
        (report.ran, report.over_limit, value(&g, LATE_VISITS), value(&g, LATE_REGISTERED))
    };
    let slow = run(std::time::Duration::ZERO);
    let fast = run(std::time::Duration::MAX);
    assert!(slow.1 && !fast.1, "only the slow run is over the watchdog's limit");
    assert_eq!((slow.0, slow.2, slow.3), (fast.0, fast.2, fast.3));
    assert_eq!(fast.3, 1.0);
}

#[test]
fn menumode4_insert_node_survives_cold_load_session() {
    let sources = source_record(
        0xB60,
        "MenuMode4NodeBoot",
        1,
        r#"
short bDoOnceMenu4
Begin MenuMode 4
  if bDoOnceMenu4
    return
  endif
  set bDoOnceMenu4 to 1
  InsertNode Player 3 "Bip01 R Hand|AttachedObj1"
End"#,
    );
    let quest = record(
        b"QUST",
        0,
        0xC60,
        &[
            sub(b"EDID", z("MenuMode4NodeQuest")),
            sub(b"SCRI", 0xB60u32.to_le_bytes().to_vec()),
            sub(b"DATA", [vec![fnv_game::quest::START_GAME_ENABLED, 0, 0, 0], 0.1f32.to_le_bytes().to_vec()].concat()),
        ],
    );
    let player = record(
        b"NPC_",
        0,
        7,
        &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())],
    );
    let bytes = [
        tes4(),
        top(b"NPC_", &player),
        top(b"SCPT", &sources),
        top(b"QUST", &quest),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "MenuMode4NodeTest.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);

    let cfg = GameConfig { strict: true, frame_seconds: 0.02, ..Default::default() };
    let mut snap_game = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), cfg);
    snap_game.new_game();
    let snap = snap_game.snapshot();

    // Cold startup: start_menu_frames runs Begin MenuMode 4 BEFORE Game::restore.
    let mut boot = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), cfg);
    boot.new_game();
    boot.came_through_start_menu(4, 0.02);
    assert!(boot.jippp.nodes.contains_key(&FormId::PLAYER_REF), "InsertNode ran in Begin MenuMode 4");
    // Transient dynamic 0xFF ref node must NOT leak across session handoff.
    boot.jippp.nodes.insert(
        FormId(0xFF00_0042),
        vec![fnv_extender::nvse_jippp::RuntimeNode {
            attached: false,
            spec: "Bip01 R Hand|TransientNode".into(),
            plugin: String::new(),
        }],
    );

    let session = boot.take_session();
    let mut restored = fnv_extender::restore(&data, World::new(&forms, &refs, SimConfig::default()), cfg, &snap).unwrap();
    restored.put_session(session);

    // 1. InsertNode on PLAYER_REF survived session handoff; dynamic 0xFF ref was dropped.
    assert!(restored.jippp.nodes.contains_key(&FormId::PLAYER_REF), "PLAYER_REF InsertNode survives save load");
    assert!(!restored.jippp.nodes.contains_key(&FormId(0xFF00_0042)), "transient 0xFF runtime node dropped on load");

    // 2. When player 3D publishes after load, tick() replays the inserted node into the scene tree.
    restored.scene.set_tree(
        FormId::PLAYER_REF,
        vec![fnv_game::nif_blocks::SceneNode {
            name: "Bip01 R Hand".into(),
            parent: None,
            translation: [0.0; 3],
            rotation: [0.0; 3],
            scale: 1.0,
            flags: 0,
            material: None,
            info: None,
        }],
    );
    restored.tick();
    assert!(
        restored.scene.node_now(FormId::PLAYER_REF, "AttachedObj1").is_some(),
        "AttachedObj1 replayed onto player tree after load"
    );
    clean(&boot);
    clean(&restored);
}

#[test]
fn cold_load_session_preserves_jip_handlers_and_base_field_overrides() {
    const RELOAD_HITS: u32 = 0xA20;
    const CONTROL_HITS: u32 = 0xA21;
    const RAGDOLL_HITS: u32 = 0xA22;
    const LAMBDA_HITS: u32 = 0xA23;
    const TEST_ITEM: u32 = 0xD10;

    let globals = [
        (RELOAD_HITS, "ReloadHits"),
        (CONTROL_HITS, "ControlHits"),
        (RAGDOLL_HITS, "RagdollHits"),
        (LAMBDA_HITS, "LambdaHits"),
    ]
    .into_iter()
    .map(|(id, name)| {
        record(
            b"GLOB",
            0,
            id,
            &[sub(b"EDID", z(name)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())],
        )
    })
    .collect::<Vec<_>>()
    .concat();
    let item = record(
        b"MISC",
        0,
        TEST_ITEM,
        &[
            sub(b"EDID", z("SessionTestItem")),
            sub(b"DATA", [225i32.to_le_bytes().as_slice(), 1.0f32.to_le_bytes().as_slice()].concat()),
        ],
    );
    let sources = [
        source_record(
            0xB20,
            "ColdLoadBootScript",
            1,
            r#"
Begin MenuMode
  if GetGameRestarted
    Player.AuxVarSetFlt "*_NumFiles" 42
    SetValueAlt SessionTestItem 60
    SetOnReloadWeaponEventHandler ColdReloadUdf 1
    SetOnControlDownEventHandler ColdControlUdf 1 7
    SetOnRagdollEventHandler ColdRagdollUdf 1
    SetOnReloadWeaponEventHandler (Begin Function {ref rW}
      set LambdaHits to LambdaHits + 1
    End) 1
  endif
End"#,
        ),
        source_record(
            0xB21,
            "ColdReloadUdf",
            0,
            r#"
ref rWeap
Begin Function {rWeap}
  if (GetValueAlt rWeap) == 60
    set ReloadHits to ReloadHits + 1
  endif
End"#,
        ),
        source_record(
            0xB22,
            "ColdControlUdf",
            0,
            r#"
int iCtrl
Begin Function {iCtrl}
  if iCtrl == 7
    set ControlHits to ControlHits + 1
  endif
End"#,
        ),
        source_record(
            0xB23,
            "ColdRagdollUdf",
            0,
            r#"
Begin Function {}
  set RagdollHits to RagdollHits + 1
End"#,
        ),
    ]
    .concat();
    let quest = record(
        b"QUST",
        0,
        0xC20,
        &[
            sub(b"EDID", z("ColdLoadBootQuest")),
            sub(b"SCRI", 0xB20u32.to_le_bytes().to_vec()),
            sub(b"DATA", [vec![fnv_game::quest::START_GAME_ENABLED, 0, 0, 0], 0.01f32.to_le_bytes().to_vec()].concat()),
        ],
    );
    let player = record(
        b"NPC_",
        0,
        7,
        &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())],
    );
    let bytes = [
        tes4(),
        top(b"NPC_", &player),
        top(b"GLOB", &globals),
        top(b"MISC", &item),
        top(b"SCPT", &sources),
        top(b"QUST", &quest),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "ColdLoadSession.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    let f = Fixture { data, forms, refs };

    // 1. Produce a clean save snapshot before startup session state exists.
    let saved_game = game(&f);
    let bytes = serde_json::to_vec(&saved_game.checked_snapshot().unwrap()).unwrap();
    let snapshot: GameSnapshot = serde_json::from_slice(&bytes).unwrap();

    // 2. Simulate cold --load: start-menu frames run Begin MenuMode / GetGameRestarted,
    //    then restore_save restores the snapshot and hands over take_session -> put_session.
    let mut startup = game(&f);
    startup.came_through_start_menu(2, 0.02);
    let session = startup.take_session();

    let world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
    let mut restored = fnv_extender::restore(&f.data, world, GameConfig::default(), &snapshot).unwrap();
    restored.put_session(session);

    // 3. Fire reload, control-down, and ragdoll after cold load:
    //    - Named JIP reload & control handlers survive and read preserved SetValueAlt override.
    //    - SetOnRagdollEventHandler and lambda handlers are flushed on load.
    restored.weapon_reloaded(FormId::PLAYER_REF, FormId(TEST_ITEM));
    restored.jip_event("controldown", None, vec![XVal::Num(7.0)]);
    restored.jip_event("ragdoll", Some(FormId::PLAYER_REF), Vec::new());

    assert_eq!(value(&restored, RELOAD_HITS), 1.0, "named SetOnReloadWeaponEventHandler + base override survive cold load");
    assert_eq!(value(&restored, CONTROL_HITS), 1.0, "named SetOnControlDownEventHandler survives cold load");
    assert_eq!(value(&restored, RAGDOLL_HITS), 0.0, "SetOnRagdollEventHandler is flushed on load");
    assert_eq!(value(&restored, LAMBDA_HITS), 0.0, "lambda JIP handlers are flushed on load");

    // 4. Temporary `*_NumFiles` AuxVar clears on load (ext-save.md §7), while SetValueAlt base-form override survives.
    let num_files = restored
        .run_query("Begin Function {}\nSetFunctionValue (Player.AuxVarGetFlt \"*_NumFiles\")\nEnd\n", RunCtx::default())
        .unwrap();
    assert_eq!(num_files, XVal::Num(0.0), "temporary *_NumFiles AuxVar does not carry across load");

    let item_val = restored
        .run_query("Begin Function {}\nSetFunctionValue (GetValueAlt SessionTestItem)\nEnd\n", RunCtx::default())
        .unwrap();
    assert_eq!(item_val, XVal::Num(60.0), "SetValueAlt base-form override survives cold load");

    // 5. Fresh-process restore without put_session has neither temp AuxVars nor session overrides.
    let fresh_world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
    let mut fresh = fnv_extender::restore(&f.data, fresh_world, GameConfig::default(), &snapshot).unwrap();
    let fresh_val = fresh
        .run_query("Begin Function {}\nSetFunctionValue (GetValueAlt SessionTestItem)\nEnd\n", RunCtx::default())
        .unwrap();
    assert_eq!(fresh_val, XVal::Num(225.0), "fresh restore without session handoff reverts to authored value");
    let fresh_files = fresh
        .run_query("Begin Function {}\nSetFunctionValue (Player.AuxVarGetFlt \"*_NumFiles\")\nEnd\n", RunCtx::default())
        .unwrap();
    assert_eq!(fresh_files, XVal::Num(0.0), "temporary * AuxVars are not serialized into snapshots");

    clean(&restored);
    clean(&fresh);
}

#[test]
fn jip_session_handoff_drops_dynamic_ref_filters_and_keeps_plugin_handlers() {
    const DYN_HITS: u32 = 0xA31;
    const PLAYER_HITS: u32 = 0xA32;
    const TEST_WEAP: u32 = 0xD20;

    let globals = [
        (DYN_HITS, "DynamicFilterHits"),
        (PLAYER_HITS, "PlayerFilterHits"),
    ]
    .into_iter()
    .map(|(id, name)| {
        record(
            b"GLOB",
            0,
            id,
            &[sub(b"EDID", z(name)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())],
        )
    })
    .collect::<Vec<_>>()
    .concat();
    let weap = record(b"MISC", 0, TEST_WEAP, &[sub(b"EDID", z("FilterTestItem"))]);
    let sources = [
        source_record(
            0xB30,
            "DynFilterUdf",
            0,
            r#"
ref rWeap
Begin Function {rWeap}
  set DynamicFilterHits to DynamicFilterHits + 1
End"#,
        ),
        source_record(
            0xB31,
            "PlayerFilterUdf",
            0,
            r#"
ref rWeap
Begin Function {rWeap}
  set PlayerFilterHits to PlayerFilterHits + 1
End"#,
        ),
    ]
    .concat();
    let player = record(
        b"NPC_",
        0,
        7,
        &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())],
    );
    let bytes = [tes4(), top(b"NPC_", &player), top(b"GLOB", &globals), top(b"MISC", &weap), top(b"SCPT", &sources)].concat();
    let plugins = [Plugin::parse(&bytes, "JipSessionSafety.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    let f = Fixture { data, forms, refs };

    let mut save_a = game(&f);

    // Register a dynamic 0xFF-filtered JIP handler and a PlayerRef-filtered JIP handler.
    save_a
        .run_query(
            "Begin Function {}\n\
             ref rClone\n\
             let rClone := TempCloneForm FilterTestItem\n\
             SetOnFireWeaponEventHandler DynFilterUdf 1 rClone\n\
             SetOnFireWeaponEventHandler PlayerFilterUdf 1 PlayerRef\n\
             End\n",
            RunCtx::default(),
        )
        .unwrap();

    // Transfer session from Save A to Save B.
    let session = save_a.take_session();
    let mut save_b = game(&f);
    save_b.put_session(session);

    // Firing fireweapon for a dynamic 0xFF ref must NOT hit DynFilterUdf, while PlayerRef filter survives.
    let dyn_ref = FormId(0xFF00_0001);
    save_b.jip_event("fireweapon", Some(dyn_ref), vec![XVal::Ref(TEST_WEAP)]);
    save_b.jip_event("fireweapon", Some(FormId::PLAYER_REF), vec![XVal::Ref(TEST_WEAP)]);
    assert_eq!(value(&save_b, DYN_HITS), 0.0, "dynamic 0xFF ref-filtered JIP handler must be dropped across session handoff");
    assert_eq!(value(&save_b, PLAYER_HITS), 1.0, "PlayerRef-filtered loaded-SCPT JIP handler survives session handoff");

    clean(&save_a);
    clean(&save_b);
}

/// Desert Natural Weathers' shape (#8969): a Start Game Enabled quest registers an
/// OnCellEnter handler in `Begin MenuMode 4` under GetGameRestarted, the handler sets a
/// quest variable, and the mod's weather shuffle reads it. After a cold load (the start
/// menu's frames, then the save restored and the session handed over) the handler is
/// registered once and runs for the cell the save loads into, without the player leaving
/// it [hypothesis: observer check 8969-cell-enter-after-load].
#[test]
fn menumode4_cell_enter_handler_runs_for_the_cell_a_save_loads_into() {
    const ENTER_HITS: u32 = 0xA40;
    const BOOTS: u32 = 0xA41;
    const LOAD_CELL: u32 = 0xE40;
    const NEXT_CELL: u32 = 0xE41;
    let globals = [(ENTER_HITS, "CellEnterHits"), (BOOTS, "CellEnterBoots")]
        .into_iter()
        .map(|(id, name)| {
            record(b"GLOB", 0, id, &[sub(b"EDID", z(name)), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())])
        })
        .collect::<Vec<_>>()
        .concat();
    let sources = [
        // The quest's variable is declared in the record (SLSD/SCVR), as a compiled
        // plugin's is, so the handler's script can name it.
        {
            let mut fields = vec![sub(b"EDID", z("CellEnterMainScript"))];
            fields.extend(unit(1, &script(&[(0, None, Vec::new())]), &[(1, "CurrentCell", 1)], &[]));
            fields.push(sub(
                b"SCTX",
                b"scn CellEnterMainScript\nstring_var sourceMarker\nref CurrentCell\nBegin MenuMode 4\n  if GetGameRestarted\n    set CellEnterBoots to CellEnterBoots + 1\n    SetEventHandler \"OnCellEnter\" CellEnterUdf\n  endif\nEnd\n".to_vec(),
            ));
            record(b"SCPT", 0, 0xB40, &fields)
        },
        source_record(
            0xB41,
            "CellEnterUdf",
            0,
            r#"
ref rCell
Begin Function {rCell}
  set CellEnterQuest.CurrentCell to rCell
  set CellEnterHits to CellEnterHits + 1
End"#,
        ),
    ]
    .concat();
    let quest = record(
        b"QUST",
        0,
        0xC40,
        &[
            sub(b"EDID", z("CellEnterQuest")),
            sub(b"SCRI", 0xB40u32.to_le_bytes().to_vec()),
            sub(b"DATA", [vec![fnv_game::quest::START_GAME_ENABLED, 0, 0, 0], 0.1f32.to_le_bytes().to_vec()].concat()),
        ],
    );
    let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let bytes = [tes4(), top(b"NPC_", &player), top(b"GLOB", &globals), top(b"SCPT", &sources), top(b"QUST", &quest)].concat();
    let plugins = [Plugin::parse(&bytes, "CellEnterAfterLoad.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    let f = Fixture { data, forms, refs };

    // The save, made in a game whose player stands in LOAD_CELL.
    let mut saved = game(&f);
    saved.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(LOAD_CELL));
    let bytes = serde_json::to_vec(&saved.checked_snapshot().unwrap()).unwrap();
    let snapshot: GameSnapshot = serde_json::from_slice(&bytes).unwrap();

    // Cold load: the start menu's frames run MenuMode 4 (GetGameRestarted true once),
    // then the save is restored and the session handed over.
    let mut startup = game(&f);
    startup.came_through_start_menu(4, 0.02);
    assert_eq!(value(&startup, BOOTS), 1.0, "MenuMode 4 ran its GetGameRestarted init once");
    assert_eq!(value(&startup, ENTER_HITS), 0.0, "no cell is entered under the start menu");
    let session = startup.take_session();
    let world = World::restore(&f.forms, &f.refs, &snapshot.sim).unwrap();
    let mut restored = fnv_extender::restore(&f.data, world, GameConfig::default(), &snapshot).unwrap();
    restored.put_session(session);
    assert_eq!(restored.cell_of(FormId::PLAYER_REF), Some(FormId(LOAD_CELL)));

    let current = |g: &mut Game<'_>| match g.run_query("Begin Function {}\nSetFunctionValue CellEnterQuest.CurrentCell\nEnd\n", RunCtx::default()).unwrap() {
        XVal::Ref(r) => r,
        XVal::Num(x) => x as u32,
        other => panic!("{other:?}"),
    };
    assert_eq!(current(&mut restored), 0, "the save holds no cell yet");

    // The first frame after the load enters the cell loaded into; the player never moved.
    restored.tick();
    assert_eq!(value(&restored, ENTER_HITS), 1.0, "OnCellEnter ran once for the cell the save loads into");
    assert_eq!(current(&mut restored), LOAD_CELL, "the handler set the quest variable");
    restored.tick();
    assert_eq!(value(&restored, ENTER_HITS), 1.0, "staying in the cell sends nothing more");
    assert_eq!(value(&restored, BOOTS), 0.0, "the save's value: the init did not run again after the load");

    // Crossing into another cell enters it as before.
    restored.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(NEXT_CELL));
    restored.tick();
    assert_eq!(value(&restored, ENTER_HITS), 2.0);
    assert_eq!(current(&mut restored), NEXT_CELL);
    clean(&startup);
    clean(&restored);
}
