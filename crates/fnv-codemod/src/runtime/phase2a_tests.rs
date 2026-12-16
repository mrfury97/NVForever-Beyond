//! Code-mod API 0.2 Phase 2A 2-way parity tests (`Rust == Luau`):
//! `weather-sky`, `vfx-render`, `audio-3d`, permission denials, validation,
//! transaction rollback on trap, `in_shutdown` guard, and full retirement.
use super::{
    gameplay_tests::WorldFixture,
    tests::host,
    v02::{audio_3d, vfx_render, weather_sky},
    *,
};
use crate::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use crate::phase2a::{
    Phase2aAction, Phase2aCommand, PrecipitationKind, RecordingPhase2aHost, WeatherStateSnapshot,
};
use fnv_game::functions::Ctx;
use fnv_sim::FormId;
use std::fs;
use std::path::Path;
use std::sync::Arc;

const P2A_WASM: &[u8] = include_bytes!("../../tests/fixtures/rust-sdk-v02-p2a/p2a_fixture.wasm");
const P2A_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2a/p2a.luau");
const ID: &str = "p2a-parity";

#[derive(Clone, Copy, Debug)]
enum Guest {
    Rust,
    Luau,
}

fn p2a_package(dir: &Path, guest: Guest, permissions: &str) -> Package {
    let runtime = match guest {
        Guest::Rust => {
            fs::write(dir.join("mod.wasm"), P2A_WASM).unwrap();
            "component = \"mod.wasm\"".to_owned()
        }
        Guest::Luau => {
            fs::write(dir.join("main.luau"), P2A_LUAU).unwrap();
            "runtime = \"luau\"\nscripts = [\"main.luau\"]".to_owned()
        }
    };
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{ID}"
name = "Phase 2A parity"
version = "1.0.0"
api = "0.2"
{runtime}
authors = ["Test"]
license = "MIT"
description = "Phase 2A 2-way parity fixture"
permissions = [{permissions}]
function-prefix = "P2a_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn ctx() -> Ctx {
    Ctx {
        unit: "p2a parity".into(),
        opcode: 0,
        on: Some(FormId(0x14)),
        self_ref: None,
        action_ref: None,
        quest: None,
        inst: None,
        in_condition: false,
    }
}

fn full_permissions() -> &'static str {
    "\"script.functions\", \"save\", \"weather.write\", \"vfx.draw\", \"audio.play\""
}

fn run_scenario(guest: Guest) -> (Vec<String>, Vec<Phase2aCommand>, Vec<ScopeEvent>, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let package = p2a_package(dir.path(), guest, full_permissions());
    let world = WorldFixture::combat();
    let mut game = world.game();

    let p2a = Arc::new(RecordingPhase2aHost::default());
    p2a.set_weather_state(WeatherStateSnapshot {
        current_weather_id: Some(0x15E),
        outgoing_weather_id: None,
        transition: 1.0,
        effective_wind: [10.0, -5.0, 0.0],
        effective_fog_start: 100.0,
        effective_fog_end: 1500.0,
        effective_fog_density: 1.0,
        effective_cloud_coverage: 0.4,
        effective_precipitation: PrecipitationKind::Rain,
        is_interior: false,
        is_underwater: false,
    });

    let mut h = host();
    h.set_phase2a_host(Arc::clone(&p2a) as Arc<dyn crate::phase2a::Phase2aHost>)
        .unwrap();
    h.load_package_in_game(&package, dir.path(), None, &mut game)
        .unwrap_or_else(|e| panic!("{guest:?} load failed: {e:#}"));

    let mut out = Vec::new();
    for func in ["P2a_RunAll", "P2a_BadInputs", "P2a_Clear"] {
        let val = h
            .call_function(&mut game, func, &ctx(), Vec::new())
            .unwrap_or_else(|e| panic!("{guest:?} {func}: {e:#}"));
        let XVal::Str(text) = val else {
            panic!("{guest:?} {func}: expected string, got {val:?}");
        };
        out.push(text);
    }

    // Re-populate and test hot-reload retirement.
    let val = h
        .call_function(&mut game, "P2a_RunAll", &ctx(), Vec::new())
        .unwrap();
    let XVal::Str(text) = val else {
        panic!("{guest:?} reload seed");
    };
    out.push(text);
    h.reload_in_game(&package, &mut game).unwrap();

    // Populate generation 2 and trap mid-call after staging transient weather/light/sound.
    let val = h
        .call_function(&mut game, "P2a_RunAll", &ctx(), Vec::new())
        .unwrap();
    let XVal::Str(text) = val else {
        panic!("{guest:?} trap seed");
    };
    out.push(text);
    let trapped = h.call_function(&mut game, "P2a_TrapAfterAlloc", &ctx(), Vec::new());
    assert!(trapped.is_err(), "{guest:?} expected trap");
    assert!(!h.gameplay_active(ID));
    out.push("trap:true".into());

    // Reload generation 3, allocate, then unload explicitly to exercise on_shutdown guard + retirement.
    h.reload_in_game(&package, &mut game).unwrap();
    let val = h
        .call_function(&mut game, "P2a_RunAll", &ctx(), Vec::new())
        .unwrap();
    let XVal::Str(text) = val else {
        panic!("{guest:?} unload seed");
    };
    out.push(text);
    assert!(h.unload_in_game(ID, &mut game).unwrap());
    assert!(!h.gameplay_active(ID));
    assert!(h.with_scope(|s| s.handles().is_empty() && s.layers().is_empty()));

    let shutdown_guard = h.snapshot()[ID].storage["shutdown_guard"].clone();
    let commands = p2a.take_commands();
    let events = p2a.take_scope_events();
    (out, commands, events, shutdown_guard)
}

#[test]
fn rust_and_luau_v02_guests_produce_identical_phase2a_traces() {
    let (r_out, r_cmds, r_ev, r_shut) = run_scenario(Guest::Rust);
    let (l_out, l_cmds, l_ev, l_shut) = run_scenario(Guest::Luau);

    assert_eq!(r_out, l_out);
    assert_eq!(r_cmds, l_cmds);
    assert_eq!(r_ev, l_ev);
    assert_eq!(r_shut, b"err:wrong-stage|err:wrong-stage");
    assert_eq!(l_shut, r_shut);

    assert_eq!(r_out[0], "ok:wx=Some(350):prec=rain:r=1:l=2:s=6");
    assert_eq!(
        r_out[1],
        "err:invalid-arg|err:invalid-arg|err:invalid-arg|err:not-found|err:invalid-arg|err:invalid-arg"
    );
    assert_eq!(r_out[2], "true:false:true:true:err:not-found");

    // Verify Phase 2A.1 commands arrived identically across both guests.
    assert!(
        r_cmds
            .iter()
            .any(|c| matches!(c, Phase2aCommand::UpdateParticleEmitter { spec, .. } if spec.additive && spec.emit_radius == 12.0)),
        "expected UpdateParticleEmitter with additive+emit_radius"
    );
    assert!(
        r_cmds
            .iter()
            .any(|c| matches!(c, Phase2aCommand::UpdateSound { volume, pitch, pos: Some([12.0, 24.0, 36.0]), .. } if (*volume - 0.75).abs() < 1e-5 && (*pitch - 1.35).abs() < 1e-5)),
        "expected UpdateSound with modulated volume/pitch/pos"
    );
    assert!(
        r_cmds
            .iter()
            .any(|c| matches!(c, Phase2aCommand::SpawnMeshInstance { spec, .. } if spec.asset == "assets/meshes/beacon.glb")),
        "expected SpawnMeshInstance with .glb asset"
    );

    // Verify ZERO commands from P2a_TrapAfterAlloc or on_shutdown leaked to the adapter.
    for cmd in &r_cmds {
        if let Phase2aCommand::SetWeatherLayer { spec, .. } = cmd {
            assert_ne!(spec.name.as_str(), "transient-trap");
            assert_ne!(spec.name.as_str(), "during-shutdown");
        }
        if let Phase2aCommand::SpawnLight { spec, .. } = cmd {
            assert_ne!(spec.intensity, 1000.0);
            assert_ne!(spec.intensity, 500.0);
        }
    }

    // Confirm reload, gameplay-trap, and unload all emitted OwnerRetired cleanly.
    let retired_reasons: Vec<_> = r_ev
        .iter()
        .filter_map(|e| match e {
            ScopeEvent::OwnerRetired { owner, reason, .. } => Some((owner.generation.0, *reason)),
            _ => None,
        })
        .collect();
    assert_eq!(
        retired_reasons,
        [
            (1, RetireReason::Reload),
            (2, RetireReason::GameplayTrap),
            (3, RetireReason::Unload),
        ]
    );
    let _ = OwnerScope::new(
        SessionEpoch::FIRST,
        ID,
        InstanceGeneration(1),
        TierKind::Gameplay,
    );
}

#[test]
fn phase2a_permissions_are_enforced_across_rust_and_luau() {
    let world = WorldFixture::combat();
    let mut game = world.game();

    // Rust component importing Phase 2A interfaces is blocked at preflight without tokens.
    let rust_dir = tempfile::tempdir().unwrap();
    let rust_pkg = p2a_package(rust_dir.path(), Guest::Rust, "\"script.functions\", \"save\"");
    let err = host().check(&rust_pkg).unwrap_err();
    assert!(
        format!("{err:#}").contains("requires permission"),
        "expected permission preflight error, got: {err:#}"
    );

    // The Luau script host enforces every Phase 2A token dynamically at call time.
    let dir = tempfile::tempdir().unwrap();
    let pkg = p2a_package(dir.path(), Guest::Luau, "\"script.functions\", \"save\"");
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    for probe in ["weather", "vfx", "audio"] {
        let val = h
            .call_function(&mut game, "P2a_ProbePerm", &ctx(), vec![XVal::Str(probe.into())])
            .unwrap();
        assert_eq!(val, XVal::Str("err:denied".into()), "Luau {probe}");
    }
}

#[test]
fn phase2a_api_01_scripts_do_not_expose_weather_vfx_audio() {
    let world = WorldFixture::combat();
    let mut game = world.game();

    // Luau api = "0.1" probe. The manifest grants `save`, so the
    // `storage.set` sentinel in `on_shutdown` would land if shutdown were
    // incorrectly dispatched to a 0.1 mod.
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.luau"),
        "function on_init() assert(weather == nil and vfx == nil and audio == nil and script.call == nil, 'v01 leaked 2A') end\n\
         function on_shutdown() storage.set('leaked_shutdown', '1') end",
    )
    .unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "v01-iso"
name = "V01"
version = "1.0.0"
api = "0.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["T"]
license = "MIT"
description = "d"
permissions = ["save"]
function-prefix = "Iso_"
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    let data = h.mods[0].gameplay.as_mut().unwrap().store.data_mut();
    assert_eq!(
        weather_sky::Host::get_weather_state(data).unwrap_err().code,
        ErrorCode::Denied
    );
    assert_eq!(
        vfx_render::Host::clear_post_process_layer(data, "x".into())
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    assert_eq!(
        audio_3d::Host::clear_music_layer(data, "x".into())
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    // Shutdown must NOT invoke on_shutdown for api = "0.1" mods.
    h.shutdown_in_game(&mut game);
    let saved = h.snapshot();
    assert!(
        !saved
            .get("v01-iso")
            .is_some_and(|r| r.storage.contains_key("leaked_shutdown")),
        "luau api=0.1 must not invoke on_shutdown"
    );

    // Dispatching control: the same sentinel under api = "0.2" must land on
    // shutdown, proving the absent key above is a real non-dispatch signal.
    let control_dir = tempfile::tempdir().unwrap();
    fs::write(
        control_dir.path().join("main.luau"),
        "function on_shutdown() storage.set('leaked_shutdown', '1') end",
    )
    .unwrap();
    fs::write(
        control_dir.path().join("codemod.toml"),
        r#"id = "v02-iso-control"
name = "V02 Control"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["T"]
license = "MIT"
description = "d"
permissions = ["save"]
function-prefix = "Iso_"
"#,
    )
    .unwrap();
    let control_pkg = Package::open(control_dir.path()).unwrap();
    let mut control_host = host();
    control_host
        .load_package_in_game(&control_pkg, control_dir.path(), None, &mut game)
        .unwrap();
    control_host.shutdown_in_game(&mut game);
    let control_saved = control_host.snapshot();
    assert!(
        control_saved
            .get("v02-iso-control")
            .is_some_and(|r| r.storage.contains_key("leaked_shutdown")),
        "luau api=0.2 control must invoke on_shutdown"
    );
}

#[test]
fn dynamic_weather_example_runs_reloads_and_retires_cleanly() {
    let example_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/codemods/dynamic-weather");
    let pkg = Package::open(&example_dir).expect("open dynamic-weather example");
    assert_eq!(pkg.manifest.id, "dynamic-weather");
    assert_eq!(pkg.manifest.api, "0.2");

    let world = WorldFixture::combat();
    let mut game = world.game();
    let rec = Arc::new(RecordingPhase2aHost::default());
    rec.set_weather_state(WeatherStateSnapshot {
        current_weather_id: Some(0x0010_A245),
        outgoing_weather_id: None,
        transition: 0.0,
        effective_wind: [10.0, 0.0, 0.0],
        effective_fog_start: 500.0,
        effective_fog_end: 5000.0,
        effective_fog_density: 0.2,
        effective_cloud_coverage: 0.3,
        effective_precipitation: PrecipitationKind::None,
        is_interior: false,
        is_underwater: false,
    });

    let mut h = host();
    h.set_phase2a_host(rec.clone()).unwrap();
    h.check(&pkg).expect("dynamic-weather passes preflight check");
    h.load_package_in_game(&pkg, &example_dir, None, &mut game)
        .expect("dynamic-weather loads with zero ESP");
    game.queue_code_mod_event(fnv_game::code_mod::Event::GameLoaded);

    // Tick enough frames to trigger storm layer application + rad-lightning strike (cooldown starts at 18).
    for _ in 0..22 {
        h.gameplay_stage(&mut game, Some(0.016));
    }
    let cmds = rec.take_commands();
    assert!(
        cmds.iter().any(|c| matches!(c, Phase2aCommand::SetWeatherLayer { .. })),
        "expected SetWeatherLayer from dynamic-weather"
    );
    assert!(
        cmds.iter().any(|c| matches!(c, Phase2aCommand::SetPostProcessLayer { .. })),
        "expected SetPostProcessLayer from dynamic-weather"
    );
    assert!(
        cmds.iter().any(|c| matches!(c, Phase2aCommand::SetMusicLayer { .. })),
        "expected SetMusicLayer from dynamic-weather"
    );
    assert!(
        cmds.iter().any(|c| matches!(c, Phase2aCommand::TriggerLightning { .. })),
        "expected TriggerLightning from dynamic-weather"
    );
    assert!(
        cmds.iter().any(|c| matches!(c, Phase2aCommand::SpawnLight { .. })),
        "expected SpawnLight from dynamic-weather"
    );
    assert!(
        cmds.iter().any(|c| matches!(c, Phase2aCommand::DrawBeam { .. })),
        "expected DrawBeam (jagged lightning bolt) from dynamic-weather"
    );
    assert!(
        cmds.iter().any(|c| matches!(c, Phase2aCommand::BurstParticles { .. })),
        "expected BurstParticles from dynamic-weather"
    );
    assert!(
        cmds.iter().any(|c| matches!(c, Phase2aCommand::PlaySound3d { .. })),
        "expected PlaySound3d (rad_thunder.wav) from dynamic-weather"
    );

    // Trigger config update callback cleanly.
    h.config_changed_in_game("dynamic-weather", "storm_intensity", &mut game)
        .expect("on_config_changed succeeds");

    // Hot reload retires the old instance generation cleanly and boots the new one.
    let _ = rec.take_scope_events();
    h.reload_in_game(&pkg, &mut game)
        .expect("reload dynamic-weather succeeds");
    let reload_events = rec.take_scope_events();
    assert!(
        reload_events
            .iter()
            .any(|e| matches!(e, ScopeEvent::OwnerRetired { owner, .. } if owner.mod_id.as_ref() == "dynamic-weather")),
        "expected OwnerRetired on reload, got: {reload_events:?}"
    );
    h.gameplay_stage(&mut game, Some(0.016));
    assert!(
        rec.take_commands()
            .iter()
            .any(|c| matches!(c, Phase2aCommand::SetWeatherLayer { .. })),
        "expected SetWeatherLayer after reload"
    );

    // Shutdown retires the live owner cleanly.
    let _ = rec.take_scope_events();
    h.shutdown_in_game(&mut game);
    let shutdown_events = rec.take_scope_events();
    assert!(
        shutdown_events
            .iter()
            .any(|e| matches!(e, ScopeEvent::OwnerRetired { owner, .. } if owner.mod_id.as_ref() == "dynamic-weather")),
        "expected OwnerRetired on shutdown, got: {shutdown_events:?}"
    );
}

#[test]
fn finished_one_shot_sounds_recycle_handles_past_1024_quota() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        "id = \"snd-recycle\"\nname = \"Snd\"\nversion = \"0.2.0\"\napi = \"0.2\"\n\
         runtime = \"luau\"\nscripts = [\"main.luau\"]\nauthors = [\"T\"]\n\
         license = \"MIT\"\ndescription = \"d\"\n\
         permissions = [\"script.functions\", \"audio.play\"]\nfunction-prefix = \"Snd_\"\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("main.luau"),
        "function on_init()\n\
           script.register_function('Snd_PlayOne', {}, 'int')\n\
         end\n\
         function on_call(id, args, ctx)\n\
           local h, err = audio.play_sound_2d('assets/audio/ping.wav', 0.8, 1.0)\n\
           if h == nil then error('play failed: ' .. tostring(err and err.code)) end\n\
           return 1\n\
         end\n",
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::combat();
    let mut game = world.game();
    let rec = Arc::new(RecordingPhase2aHost::default());
    let mut h = host();
    h.set_phase2a_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    // Play 1,200 one-shot sounds (> 1024 per-mod handle quota), simulating
    // engine playback completion draining back each frame via Host::begin_frame.
    for i in 0..1200_u32 {
        h.begin_frame(GameTime {
            frame: u64::from(i) + 1,
            ..Default::default()
        });
        let val = h
            .call_function(&mut game, "Snd_PlayOne", &ctx(), Vec::new())
            .unwrap_or_else(|e| panic!("sound #{i} failed: {e:?}"));
        assert_eq!(val, XVal::Num(1.0));
        for cmd in rec.take_commands() {
            if let Phase2aCommand::PlaySound2d { owner, token, .. } = cmd {
                rec.push_finished_handle(owner, token);
            }
        }
    }
    h.begin_frame(GameTime {
        frame: 1201,
        ..Default::default()
    });
    assert_eq!(ownership::lock(&h.scope).handles().len(), 0);
}

#[test]
fn clear_layer_then_set_layer_in_same_callback_preserves_order() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        "id = \"order-test\"\nname = \"Order\"\nversion = \"0.2.0\"\napi = \"0.2\"\n\
         runtime = \"luau\"\nscripts = [\"main.luau\"]\nauthors = [\"T\"]\n\
         license = \"MIT\"\ndescription = \"d\"\n\
         permissions = [\"script.functions\", \"weather.write\"]\nfunction-prefix = \"Ord_\"\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("main.luau"),
        "local seed_id = 0\n\
         function on_init()\n\
           seed_id = script.register_function('Ord_Seed', {}, 'int')\n\
           script.register_function('Ord_ClearThenSet', {}, 'int')\n\
         end\n\
         function on_call(id, args, ctx)\n\
           if id == seed_id then\n\
             weather.set_layer({ name = 'storm', priority = 5, weight = 1.0, mode = 'override' }, { fog_end = 1200.0 })\n\
             return 1\n\
           else\n\
             mod_scope.clear_layer('storm')\n\
             weather.set_layer({ name = 'storm', priority = 5, weight = 1.0, mode = 'override' }, { fog_end = 2400.0 })\n\
             return 2\n\
           end\n\
         end\n",
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::combat();
    let mut game = world.game();
    let rec = Arc::new(RecordingPhase2aHost::default());
    let mut h = host();
    h.set_phase2a_host(rec.clone()).unwrap();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    assert_eq!(
        h.call_function(&mut game, "Ord_Seed", &ctx(), Vec::new()).unwrap(),
        XVal::Num(1.0)
    );
    let _ = rec.take_actions();

    assert_eq!(
        h.call_function(&mut game, "Ord_ClearThenSet", &ctx(), Vec::new()).unwrap(),
        XVal::Num(2.0)
    );
    let actions = rec.take_actions();
    assert_eq!(actions.len(), 2, "expected exact [Scope(LayersCleared), Command(SetWeatherLayer)], got {actions:?}");
    assert!(
        matches!(&actions[0], Phase2aAction::Scope(ScopeEvent::LayersCleared { name, .. }) if name.as_str() == "storm"),
        "clear_layer must be delivered FIRST, got {:?}",
        actions[0]
    );
    assert!(
        matches!(&actions[1], Phase2aAction::Command(Phase2aCommand::SetWeatherLayer { spec, patch, .. }) if spec.name.as_str() == "storm" && patch.fog_end == Some(2400.0)),
        "new SetWeatherLayer must be delivered SECOND so it survives, got {:?}",
        actions[1]
    );
}
