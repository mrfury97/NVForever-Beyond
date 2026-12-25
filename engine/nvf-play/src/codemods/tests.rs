use super::*;
use crate::{
    console::{run_call, ConsoleCall},
    script::ScriptState,
};

pub(crate) fn open_dev(home: &EngineHome, bytes: &[u8]) -> (PathBuf, Launch) {
    let folder = home.root.join("dev-hello");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("codemod.toml"),
        include_str!("../../../../examples/codemods/hello/codemod.toml"),
    )
    .unwrap();
    std::fs::write(folder.join("mod.wasm"), bytes).unwrap();
    let vfs = Vfs::open(&home.root, &[]).unwrap();
    let launch = Launch::discover(Some(home), Arc::new(vfs), &[], Some(&folder)).unwrap();
    (folder, launch)
}

pub(crate) fn fixture(init: &str, loaded: &str, tick: &str) -> Vec<u8> {
    wat::parse_str(format!(
        r#"
        (component
          (core module $guest
            (memory (export "memory") 1)
            (func (export "init") (result i32) {init} i32.const 0)
            (func (export "config") (param i32 i32))
            (func (export "visual") (param f32))
            (func (export "shutdown"))
            (func (export "loaded") {loaded})
            (func (export "tick") {tick})
            (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 256))
          (core instance $instance (instantiate $guest))
          (alias core export $instance "memory" (core memory $memory))
          (alias core export $instance "realloc" (core func $realloc))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $instance "init") (memory $memory)))
          (func (export "on-config-changed") (param "key" string)
            (canon lift (core func $instance "config") (memory $memory) (realloc $realloc)))
          (func (export "on-visual-tick") (param "dt" f32)
            (canon lift (core func $instance "visual")))
          (func (export "on-shutdown") (canon lift (core func $instance "shutdown")))
          (func (export "on-game-loaded") (canon lift (core func $instance "loaded")))
          (func (export "on-tick") (canon lift (core func $instance "tick"))))
        "#
    ))
    .unwrap()
}

pub(crate) fn console(rt: &mut crate::script::Runtime, line: &str) -> String {
    let reply = run_call(rt, &ConsoleCall::programmatic(line.into(), None));
    assert_eq!(reply.lines.len(), 1, "{:?}", reply.lines);
    reply.lines.into_iter().next().unwrap()
}

#[test]
fn save_header_reports_missing_and_older_versions_with_semver_precedence() {
    let current = Version::parse("1.4.0-rc.2+local").unwrap();
    let versions = [
        (WORLD_V04_PLACE_RECORD_MOD.into(), "1".into()),
        ("absent".into(), "1.0.0".into()),
        ("older".into(), "1.4.0".into()),
        ("same".into(), "1.4.0-rc.2+save".into()),
        ("newer".into(), "1.3.9".into()),
    ];
    assert_eq!(
        save_warnings(&versions, |id| {
            assert_ne!(id, WORLD_V04_PLACE_RECORD_MOD);
            (id != "absent").then_some(&current)
        }),
        [
            "codemod[absent]: save used 1.0.0, but the mod is missing or inactive",
            "codemod[older]: save used 1.4.0, but loaded version 1.4.0-rc.2+local is older",
        ]
    );
}

#[test]
fn gameplay_trap_faults_the_mod_and_dev_reload_can_recover_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = EngineHome::new(dir.path());
    let (folder, launch) = open_dev(&home, &fixture("", "", "unreachable"));
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
    assert!(console(rt, "codemods").starts_with("codemod[hello]: 0.1.0 loaded, "));
    let mods = rt.codemods.as_deref_mut().unwrap();
    mods.begin_frame(&rt.game, &rt.game.world, Some(13));
    mods.tick(&mut rt.game);
    assert!(console(rt, "codemods").starts_with("codemod[hello]: 0.1.0 faulted, "));
    assert!(frame_times(&script, 13)["hello"] > 0);
    assert!(frame_times(&script, 14).is_empty());

    let rt = script.rt.as_mut().unwrap();
    std::fs::write(folder.join("mod.wasm"), fixture("unreachable", "", "")).unwrap();
    assert!(console(rt, "codemod reload hello").contains("init failed"));
    assert!(console(rt, "codemods").contains("faulted"));
    assert!(console(rt, "codemod reload another").contains("only for the --codemod package"));
    std::fs::write(folder.join("mod.wasm"), fixture("", "", "")).unwrap();
    assert_eq!(
        console(rt, "codemod reload hello"),
        "codemod[hello]: reloaded 0.1.0"
    );
    assert!(console(rt, "codemods").contains("loaded"));
}

#[test]
fn dev_reload_notifies_asset_caches_only_after_success() {
    let dir = tempfile::tempdir().unwrap();
    let home = EngineHome::new(dir.path());
    let (folder, mut launch) = open_dev(&home, &fixture("", "", ""));
    let bridge = crate::codemod_p3g::Phase3gBridge::default();
    bridge.set_dev_mode(true);
    launch.set_phase3g_bridge(bridge.clone());
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
    std::fs::write(folder.join("mod.wasm"), b"invalid").unwrap();
    let session = rt.codemods.as_deref_mut().unwrap();
    assert!(session.reload_with_dependents("hello", &mut rt.game).is_err());
    assert!(bridge.take_reloaded().is_empty());
    std::fs::write(folder.join("mod.wasm"), fixture("", "", "nop")).unwrap();
    session.reload_with_dependents("hello", &mut rt.game).unwrap();
    assert_eq!(bridge.take_reloaded(), ["hello".to_owned()].into());
    assert!(bridge.take_reloaded().is_empty());
}

#[test]
fn codemod_reload_rejects_replaced_directory_and_allows_rebuilt_component() {
    let dir = tempfile::tempdir().unwrap();
    let home = EngineHome::new(dir.path());
    let bytes = fixture("", "", "");
    let (folder, launch) = open_dev(&home, &bytes);
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);

    let original = dir.path().join("original");
    std::fs::rename(&folder, &original).unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(original.join("codemod.toml"), folder.join("codemod.toml")).unwrap();
    std::fs::write(folder.join("mod.wasm"), &bytes).unwrap();
    assert!(console(rt, "codemod reload hello").contains("folder was replaced after discovery"));
    assert!(console(rt, "codemods").contains("loaded"));

    std::fs::rename(&folder, dir.path().join("replacement")).unwrap();
    std::fs::rename(&original, &folder).unwrap();
    std::fs::write(folder.join("mod.wasm"), fixture("", "", "nop")).unwrap();
    assert_eq!(console(rt, "codemod reload hello"), "codemod[hello]: reloaded 0.1.0");
}

#[test]
fn code_mod_console_locals_take_precedence_without_loaded_mods() {
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    assert!(rt.codemods.is_none());
    for (name, value) in [("codemods", 17), ("codemod", 23)] {
        assert_eq!(console(rt, &format!("int {name}")), format!("int {name} >> ran"));
        let assign = format!("set {name} to {value}");
        assert_eq!(console(rt, &assign), format!("{assign} >> {value}"));
        assert_eq!(console(rt, name), format!("{name} >> {value}"));
    }
}

#[test]
#[ignore = "run after building the M3a Wasm test fixture"]
fn codemod_inline_hook_time_is_collected_in_the_current_frame() {
    use bevy::diagnostic::FrameCount;
    use fnv_game::code_mod::Hook;

    #[derive(Resource, Default)]
    struct Samples(Vec<BTreeMap<String, u64>>);

    let bytes = std::fs::read(std::env::var_os("NVF_M3A_COMPONENT").unwrap()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let home = EngineHome::new(dir.path());
    let (folder, _) = open_dev(&home, &bytes);
    let manifest = include_str!("../../../../examples/codemods/hello/codemod.toml")
        .replace("id = \"hello\"", "id = \"hook-first\"")
        .replace(
            r#"["script.functions", "save"]"#,
            r#"["game.read", "game.write", "events", "hooks", "config", "ui", "save"]"#,
        );
    std::fs::write(folder.join("codemod.toml"), manifest).unwrap();
    let launch = Launch::discover(
        Some(&home), Arc::new(Vfs::open(&home.root, &[]).unwrap()), &[], Some(&folder),
    ).unwrap();
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
    let status = console(rt, "codemods");
    assert!(status.starts_with("codemod[hook-first]: 0.1.0 loaded"), "{status}");
    let mut app = App::new();
    let play = crate::script_draw::tests::play_over(&[]);
    app.insert_resource(script)
        .insert_resource(crate::sim::SimState::new(play.lo, play.schema, play.index))
        .insert_resource(FrameCount(13))
        .init_resource::<Samples>()
        .add_systems(PreUpdate, begin_frame)
        .add_systems(Update, (|mut script: ResMut<ScriptState>, frame: Res<FrameCount>| {
            if frame.0 == 13 {
                let game = &mut script.rt.as_mut().unwrap().game;
                assert_eq!(game.code_mod_hook(Hook::FallDamage { actor: FormId::PLAYER_REF }, 10.0), 12.0);
            }
        }).in_set(crate::PlaySet::Activation))
        .add_systems(Update, (|script: Res<ScriptState>, frame: Res<FrameCount>, mut samples: ResMut<Samples>| {
            samples.0.push(frame_times(&script, frame.0));
        }).after(crate::PlaySet::Activation));
    app.update();
    app.world_mut().resource_mut::<FrameCount>().0 += 1;
    app.update();
    let samples = &app.world().resource::<Samples>().0;
    assert!(samples[0]["hook-first"] > 0);
    assert_eq!(samples[1]["hook-first"], 0);
}

#[test]
fn discovered_disabled_packages_are_listed_without_creating_a_host() {
    let dir = tempfile::tempdir().unwrap();
    let home = EngineHome::new(dir.path());
    let (folder, _) = open_dev(&home, &fixture("", "", ""));
    let installed = home.root.join("codemods");
    std::fs::create_dir(&installed).unwrap();
    std::fs::rename(folder, installed.join("hello")).unwrap();
    let launch = Launch::discover(
        Some(&home),
        Arc::new(Vfs::open(&home.root, &[]).unwrap()),
        &[],
        None,
    )
    .unwrap();
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
    assert!(rt.codemods.as_ref().unwrap().host.is_none());
    assert!(console(rt, "codemods").starts_with("codemod[hello]: 0.1.0 disabled"));
    assert!(console(rt, "codemod reload hello").contains("requires --codemod"));
}
