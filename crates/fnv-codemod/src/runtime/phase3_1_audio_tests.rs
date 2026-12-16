use crate::capabilities::{import_rule, ImportRule};
use crate::phase2a::{Phase2aAction, Phase2aCommand, RecordingPhase2aHost};
use crate::phase2b::{RayHit, RecordingPhase2bHost};
use crate::phase3_1_audio::{
    AudioDecision, AudioLiveAction, AudioLiveCommand, ListenerInfo, RecordingAudioLiveHost,
    SoundInfo, SoundStartItem, MAX_GAIN_DB, MAX_LOWPASS_HZ, MAX_MUFFLE, MAX_SEND, MIN_GAIN_DB,
    MIN_LOWPASS_HZ,
};
use crate::phase3h::{Phase3hAction, Phase3hHost, ReverbPresetParams};
use crate::runtime::gameplay_tests::WorldFixture;
use crate::runtime::Host;
use crate::{ApiVersion, Manifest, Package};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::tempdir;

#[derive(Default)]
struct MockPhase3hAudioHost {
    actions: Mutex<Vec<Phase3hAction>>,
    preset_at_value: Mutex<Option<ReverbPresetParams>>,
    preset_queries: Mutex<Vec<[f32; 3]>>,
    retired_override_mods: Mutex<Vec<String>>,
    epoch_gate: Option<Arc<AtomicBool>>,
}

impl Phase3hHost for MockPhase3hAudioHost {
    fn apply_actions(&self, actions: &[Phase3hAction]) {
        self.actions.lock().unwrap().extend_from_slice(actions);
    }

    fn preset_at(&self, pos: [f32; 3]) -> Option<ReverbPresetParams> {
        self.preset_queries.lock().unwrap().push(pos);
        if let Some(gate) = &self.epoch_gate {
            gate.store(true, Ordering::Release);
        }
        *self.preset_at_value.lock().unwrap()
    }

    fn clear_listener_override_for_mod(&self, mod_id: &str) {
        self.retired_override_mods
            .lock()
            .unwrap()
            .push(mod_id.to_owned());
    }
}

fn write_audio_pkg(
    root: &std::path::Path,
    id: &str,
    api: &str,
    runtime: &str,
    permissions: &str,
    script: &str,
) -> Package {
    let dir = root.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let ext = "main.luau";
    std::fs::write(dir.join(ext), script).unwrap();
    std::fs::write(
        dir.join("codemod.toml"),
        format!(
            "id = \"{id}\"\n\
             name = \"Audio 0.3.1 Test\"\n\
             version = \"0.3.1\"\n\
             api = \"{api}\"\n\
             runtime = \"{runtime}\"\n\
             scripts = [\"{ext}\"]\n\
             authors = [\"Test\"]\n\
             license = \"MIT\"\n\
             description = \"0.3.1 audio parity test\"\n\
             permissions = [{permissions}]\n\
             function-prefix = \"Aud031_\"\n"
        ),
    )
    .unwrap();
    Package::open(&dir).unwrap()
}

#[test]
fn wit_v031_audio_interfaces_and_capabilities_gated() {
    let raw_v03 = r#"
id = "aud-gate-test"
name = "Audio Gate Test"
version = "0.1.0"
api = "0.3"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Test"
permissions = ["audio.control"]
function-prefix = "Aud_"
"#;
    assert!(Manifest::parse(raw_v03).is_err());

    let raw_v031 = raw_v03.replace("api = \"0.3\"", "api = \"0.3.1\"");
    let m = Manifest::parse(&raw_v031).expect("0.3.1 audio.control manifest should parse");
    assert_eq!(m.api_version().unwrap(), ApiVersion::V031);
    assert!(m.permissions.contains("audio.control"));

    for iface in ["audio-3d-ext", "spatial-query-ext", "world-sim-ext", "audio-live"] {
        assert_eq!(
            import_rule(ApiVersion::V031, (0, 3, 1), iface).unwrap(),
            ImportRule::Gated
        );
        assert!(import_rule(ApiVersion::V03, (0, 3, 1), iface).is_err());
    }
}

#[test]
fn api_031_audio_non_leak_in_02_and_03_luau() {
    for api in ["0.2", "0.3"] {
        let perms = if api == "0.3" {
            r#""audio.play", "game.read", "world.sim""#
        } else {
            r#""audio.play", "game.read""#
        };
        let lua_src = if api == "0.2" {
            r#"
            function on_init()
                assert(audio.is_playing == nil, "is_playing leaked into 0.2")
                assert(audio.stop_sound_fade == nil, "stop_sound_fade leaked into 0.2")
                assert(spatial.raycast_batch == nil, "raycast_batch leaked into 0.2")
                assert(audio_live == nil, "audio_live leaked into 0.2")
            end
            "#
        } else {
            r#"
            function on_init()
                assert(audio.is_playing == nil, "is_playing leaked into 0.3")
                assert(spatial.raycast_batch == nil, "raycast_batch leaked into 0.3")
                assert(world_sim.set_listener_override == nil, "set_listener_override leaked into 0.3")
                assert(world_sim.preset_at == nil, "preset_at leaked into 0.3")
                assert(audio_live == nil, "audio_live leaked into 0.3")
            end
            "#
        };

        let dir = tempdir().unwrap();
        let pkg_lua = write_audio_pkg(dir.path(), "nonleak-aud-lua", api, "luau", perms, lua_src);
        {
                let pkg = pkg_lua;
            let fixture = WorldFixture::new();
            let mut game = fixture.game();
            let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
            host.disable_audio_epoch_limit();
            host.load_package_in_game(&pkg, dir.path(), None, &mut game)
                .unwrap();
        }
    }
}

#[test]
fn api_031_luau_audio_live_raycast_reverb_and_retire() {
    let luau_src = r#"
        local snd
        local want_fade = false
        function on_init()
            events.subscribe("tick")
            audio_live.set_category_rule("footstep", { send_scale = 0.75, level_db = -2.0 })
            assert(audio_live.clear_category_rule("footstep") == true)
            assert(audio_live.clear_category_rule("footstep") == false)
            audio_live.set_category_rule("shot", { send_scale = 1.25, muffle_scale = 0.5 })
            audio_live.register_sound_hook({ "shot" })

            snd = assert(audio.play_sound_2d({ vfs_path = "sound/fx/test.wav" }, 0.9, 1.0, {
                category = "shot",
                initial_decision = { send = 0.4, level_db = -1.5, lowpass_hz = 4000.0 },
            }))
            want_fade = true

            local hits = assert(spatial.raycast_batch({
                { from = { x = 0, y = 0, z = 10 }, to = { x = 0, y = 100, z = 10 } },
                { from = { x = 1, y = 0, z = 10 }, to = { x = 1, y = 100, z = 10 } },
            }, "sound"))
            assert(#hits == 2 and hits[1] ~= nil and math.abs(hits[1].distance - 42.0) < 0.01)

            assert(world_sim.set_reverb_zone("helmet_zone", {
                center = { x = 0, y = 0, z = 0 },
                half_extents = { x = 256, y = 256, z = 256 },
                shape = "box",
                preset = {
                    room = -900, room_hf = -200, room_rolloff = 0.0,
                    decay_time = 1.8, decay_hf_ratio = 0.7, reflections = -1000,
                    reflections_delay = 0.02, reverb = -300, reverb_delay = 0.03,
                    diffusion = 90.0, density = 95.0, hf_reference = 5000.0,
                },
            }))
            assert(world_sim.set_listener_override({ room = -800, decay_time = 2.0 }, 150))
            local pa = assert(world_sim.preset_at({ x = 0, y = 0, z = 0 }))
            assert(pa.room == -1200)
        end

        function on_sounds_start(items)
            local lis = audio_live.listener()
            assert(lis.interior == true and lis.cell == 0x100)
            local out = {}
            for i = 1, #items do
                local dec = items[i].built_in
                dec.send = 9.0
                dec.level_db = 999.0
                dec.muffle = 5.0
                dec.lowpass_hz = 50.0
                out[i] = dec
            end
            return out
        end

        function on_event(kind, _data)
            if kind == "tick" and want_fade and snd ~= nil then
                assert(audio.is_playing(snd) == true)
                assert(audio.stop_sound_fade(snd, 250) == true)
                assert(audio.is_playing(snd) == false)
                snd = nil
                want_fade = false
            end
        end

        function on_audio_tick(dt)
            local active = audio_live.active_sounds()
            if #active > 0 then
                audio_live.set_muffle(active[1].id, 2.0, 50)
                audio_live.set_send(active[1].id, -1.0, 50)
                audio_live.set_gain(active[1].id, -100.0, 50)
                audio_live.set_lowpass(active[1].id, 99999.0, 50)
            end
        end

        function on_sounds_stop(ids)
            if #ids > 0 then
                audio_live.clear(ids[1])
            end
        end
    "#;


    let perms = r#""audio.play", "audio.control", "game.read", "world.sim", "events""#;
    {
            let (runtime, src) = ("luau", luau_src);
        let dir = tempdir().unwrap();
        let pkg = write_audio_pkg(dir.path(), "aud031-parity", "0.3.1", runtime, perms, src);
        let fixture = WorldFixture::new();
        let mut game = fixture.game();

        let p2a = Arc::new(RecordingPhase2aHost::default());
        let p2b = Arc::new(RecordingPhase2bHost::default());
        p2b.set_ray_hit(Some(RayHit {
            point: [0.0, 42.0, 10.0],
            normal: [0.0, -1.0, 0.0],
            distance: 42.0,
            hit_ref: None,
            material: Some("Concrete".into()),
        }));
        let p3h = Arc::new(MockPhase3hAudioHost::default());
        *p3h.preset_at_value.lock().unwrap() = Some(ReverbPresetParams {
            room: -1200,
            ..ReverbPresetParams::default()
        });
        let alive = Arc::new(RecordingAudioLiveHost::default());
        alive.set_listener(ListenerInfo {
            position: [1.0, 2.0, 3.0],
            forward: [0.0, 1.0, 0.0],
            up: [0.0, 0.0, 1.0],
            cell: Some(0x100),
            interior: true,
        });
        alive.set_active_sounds(vec![SoundInfo {
            id: 77,
            form: Some(0x200),
            path: "sound/fx/shot.wav".into(),
            category: "shot".into(),
            source: None,
            position: Some([1.0, 2.0, 3.0]),
            looping: false,
            reverb_control: 100,
            min_distance: 50.0,
            max_distance: 1000.0,
            distance_gain: 0.9,
        }]);

        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.disable_audio_epoch_limit();
        host.set_phase2a_host(Arc::clone(&p2a) as Arc<dyn crate::phase2a::Phase2aHost>)
            .unwrap();
        host.set_phase2b_host(Arc::clone(&p2b) as Arc<dyn crate::phase2b::Phase2bHost>)
            .unwrap();
        host.set_phase3h_host(Arc::clone(&p3h) as Arc<dyn Phase3hHost>)
            .unwrap();
        host.set_audio_live_host(Arc::clone(&alive) as Arc<dyn crate::phase3_1_audio::AudioLiveHost>)
            .unwrap();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        host.gameplay_stage(&mut game, Some(0.016));

        let decisions = host.run_audio_decide(
            0.016,
            vec![SoundStartItem {
                info: SoundInfo {
                    id: 88,
                    form: None,
                    path: "sound/fx/shot2.wav".into(),
                    category: "shot".into(),
                    source: None,
                    position: None,
                    looping: false,
                    reverb_control: 0,
                    min_distance: 0.0,
                    max_distance: 0.0,
                    distance_gain: 1.0,
                },
                built_in: AudioDecision::default(),
            }],
            vec![77],
        );
        assert_eq!(decisions.len(), 1, "{runtime}");
        assert_eq!(decisions[0].0, 88, "{runtime}");
        // Verify host clamping on on_sounds_start decision
        assert!((decisions[0].1.send.unwrap() - MAX_SEND).abs() < 1e-6);
        assert!((decisions[0].1.level_db.unwrap() - MAX_GAIN_DB).abs() < 1e-6);
        assert!((decisions[0].1.muffle.unwrap() - MAX_MUFFLE).abs() < 1e-6);
        assert!((decisions[0].1.lowpass_hz.unwrap() - MIN_LOWPASS_HZ).abs() < 1e-6);

        let alive_cmds: Vec<AudioLiveCommand> = alive
            .take_actions()
            .into_iter()
            .filter_map(|a| match a {
                AudioLiveAction::Command { command, .. } => Some(command),
                AudioLiveAction::RetireMod { .. } | AudioLiveAction::RetireOwner { .. } => None,
            })
            .collect();
        assert!(alive_cmds.iter().any(|c| matches!(
            c,
            AudioLiveCommand::SetMuffle { id: 77, k, .. } if (*k - MAX_MUFFLE).abs() < 1e-6
        )));
        assert!(alive_cmds.iter().any(|c| matches!(
            c,
            AudioLiveCommand::SetGain { id: 77, db, .. } if (*db - MIN_GAIN_DB).abs() < 1e-6
        )));
        assert!(alive_cmds.iter().any(|c| matches!(
            c,
            AudioLiveCommand::SetLowpass { id: 77, hz, .. } if (*hz - MAX_LOWPASS_HZ).abs() < 1e-6
        )));
        assert!(alive_cmds
            .iter()
            .any(|c| matches!(c, AudioLiveCommand::ClearSound { id: 77 })));

        let p2a_cmds: Vec<Phase2aCommand> = p2a
            .take_actions()
            .into_iter()
            .filter_map(|a| match a {
                Phase2aAction::Command(c) => Some(c),
                Phase2aAction::Scope(_) => None,
            })
            .collect();
        assert!(p2a_cmds
            .iter()
            .any(|c| matches!(c, Phase2aCommand::PlaySound2d { category: Some(cat), .. } if cat == "shot")));
        assert!(p2a_cmds
            .iter()
            .any(|c| matches!(c, Phase2aCommand::StopSoundFade { fade_ms: 250, .. })));

        // Unload cleanly retires both AudioLiveHost and Phase3hHost.
        let _ = host.unload_in_game("aud031-parity", &mut game);
        assert!(alive.take_actions().iter().any(|action| matches!(action,
            AudioLiveAction::RetireOwner { owner } if &*owner.mod_id == "aud031-parity" && owner.tier == crate::modifiers::TierKind::Gameplay
        )));
        assert!(p3h
            .actions
            .lock()
            .unwrap()
            .iter()
            .any(|a| matches!(a, Phase3hAction::Scope(crate::runtime::ScopeEvent::OwnerRetired { owner, .. }) if owner.mod_id.as_ref() == "aud031-parity")));

    }
}

#[test]
fn audio_live_50_sound_batch_and_epoch_overrun_safety() {
    let dir = tempdir().unwrap();
    let batch_lua = r#"
        function on_init()
            audio_live.register_sound_hook({ "shot", "overlap" })
        end
        function on_sounds_start(items)
            local out = {}
            for i = 1, #items do
                local d = items[i].built_in
                d.send = 0.5
                out[i] = d
            end
            return out
        end
    "#;
    let overrun_lua = r#"
        function on_init()
            audio_live.register_sound_hook({ "overlap", "ambient" })
            world_sim.set_listener_override({ room = -700, decay_time = 1.6 }, 100)
        end
        local fault_batch_started = false
        function on_sounds_start(items)
            local out = {}
            local saw_overlap = false
            local saw_extra = false
            for i, item in ipairs(items) do
                local d = item.built_in
                d.level_db = -7
                out[i] = d
                saw_overlap = saw_overlap or item.info.id == 50
                saw_extra = saw_extra or item.info.id == 51
            end
            fault_batch_started = saw_overlap and saw_extra
            return out
        end
        function on_audio_tick(_dt)
            if fault_batch_started then
                local ok = audio_live.set_gain(51, -9, 0)
                assert(ok == true)
                world_sim.preset_at({ x = 50, y = 51, z = 0 })
                while true do end
            end
        end
    "#;
    let batch_pkg = write_audio_pkg(
        dir.path(),
        "batch-mod",
        "0.3.1",
        "luau",
        r#""audio.control""#,
        batch_lua,
    );
    let overrun_pkg = write_audio_pkg(
        dir.path(),
        "overrun-mod",
        "0.3.1",
        "luau",
        r#""audio.control", "world.sim""#,
        overrun_lua,
    );

    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let alive = Arc::new(RecordingAudioLiveHost::default());
    // Gate epoch interruption until MockPhase3hAudioHost::preset_at observes the witness call,
    // so slow CI runners cannot time out before preset_at while the infinite loop still traps.
    let epoch_gate = Arc::new(AtomicBool::new(false));
    let p3h = Arc::new(MockPhase3hAudioHost {
        epoch_gate: Some(Arc::clone(&epoch_gate)),
        ..Default::default()
    });
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_audio_epoch_gate(Some(Arc::clone(&epoch_gate)));
    host.set_phase3h_host(Arc::clone(&p3h) as Arc<dyn Phase3hHost>)
        .unwrap();
    host.set_audio_live_host(Arc::clone(&alive) as Arc<dyn crate::phase3_1_audio::AudioLiveHost>)
        .unwrap();
    host.load_package_in_game(&batch_pkg, dir.path(), None, &mut game)
        .unwrap();
    host.load_package_in_game(&overrun_pkg, dir.path(), None, &mut game)
        .unwrap();

    let batch: Vec<SoundStartItem> = (1..=51)
        .map(|i| SoundStartItem {
            info: SoundInfo {
                id: i,
                form: None,
                path: format!("sound/fx/{i}.wav"),
                category: match i { 50 => "overlap", 51 => "ambient", _ => "shot" }.into(),
                source: None,
                position: None,
                looping: false,
                reverb_control: 0,
                min_distance: 0.0,
                max_distance: 0.0,
                distance_gain: 1.0,
            },
            built_in: AudioDecision::default(),
        })
        .collect();

    // Both guests publish without the tick. The distinct IDs cannot arm the fault-batch witness.
    let mut control_batch = batch[49..].to_vec();
    control_batch[0].info.id = 150;
    control_batch[1].info.id = 151;
    let control = host.run_audio_decide(0.0, control_batch, Vec::new());
    assert_eq!(control.len(), 2);
    assert_eq!(
        (control[0].0, control[0].1.send, control[0].1.level_db),
        (150, Some(0.5), Some(-7.0))
    );
    assert_eq!(
        (control[1].0, control[1].1.send, control[1].1.level_db),
        (151, None, Some(-7.0))
    );

    let out = host.run_audio_decide(0.016, batch, Vec::new());
    let snap = host.devtools_snapshot();
    assert_eq!(
        out.len(),
        50,
        "batch-mod status: {:?}",
        snap.mods
            .iter()
            .map(|m| (&m.mod_id, &m.status))
            .collect::<Vec<_>>()
    );
    assert_eq!(out.iter().map(|(id, _)| *id).collect::<Vec<_>>(), (1..=50).collect::<Vec<_>>());
    assert!(out.iter().all(|(_, decision)| decision.send == Some(0.5) && decision.level_db.is_none()));
    assert!(!alive.actions().iter().any(|a| matches!(a, AudioLiveAction::Command {
        command: AudioLiveCommand::SetGain { id: 51, .. }, ..
    })));
    // This unstaged read witnesses the tick after the guest returned its overlapping start edits.
    assert_eq!(*p3h.preset_queries.lock().unwrap(), [[50.0, 51.0, 0.0]]);
    // The infinite loop mod must be fault-retired without dropping gameplay or other mods.
    assert!(alive.retired_mods().contains(&"overrun-mod".to_string()));
    assert!(p3h
        .retired_override_mods
        .lock()
        .unwrap()
        .contains(&"overrun-mod".to_string()));
    // Second audio pass: overrun-mod is skipped, batch-mod still serves cleanly.
    epoch_gate.store(false, Ordering::Release);
    let out2 = host.run_audio_decide(
        0.016,
        vec![SoundStartItem {
            info: SoundInfo {
                id: 99,
                form: None,
                path: "sound/fx/99.wav".into(),
                category: "shot".into(),
                source: None,
                position: None,
                looping: false,
                reverb_control: 0,
                min_distance: 0.0,
                max_distance: 0.0,
                distance_gain: 1.0,
            },
            built_in: AudioDecision::default(),
        }],
        Vec::new(),
    );
    assert_eq!(out2.len(), 1);
    assert_eq!(out2[0].0, 99);
}

#[test]
fn stop_sound_fade_queues_fade_before_release_and_rejects_disallowed_stages() {
    let luau_ok = r#"
        local snd
        function on_init()
            events.subscribe("tick")
            snd = assert(audio.play_sound_2d({ vfs_path = "sound/fx/fade.wav" }, 1.0, 1.0))
        end
        function on_event(kind, _data)
            if kind == "tick" and snd ~= nil then
                assert(audio.stop_sound_fade(snd, 300) == true)
                snd = nil
            end
        end
    "#;
    let dir = tempdir().unwrap();
    let perms = r#""audio.play", "audio.control", "events""#;
    let pkg = write_audio_pkg(dir.path(), "fade-order", "0.3.1", "luau", perms, luau_ok);
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let p2a = Arc::new(RecordingPhase2aHost::default());
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.disable_audio_epoch_limit();
    host.set_phase2a_host(Arc::clone(&p2a) as Arc<dyn crate::phase2a::Phase2aHost>)
        .unwrap();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    let _ = p2a.take_actions();
    host.gameplay_stage(&mut game, Some(0.016));

    let actions = p2a.take_actions();
    let fade_idx = actions
        .iter()
        .position(|a| matches!(a, Phase2aAction::Command(Phase2aCommand::StopSoundFade { fade_ms: 300, .. })))
        .expect("expected StopSoundFade command");
    let release_idx = actions
        .iter()
        .position(|a| {
            matches!(
                a,
                Phase2aAction::Scope(crate::runtime::ownership::ScopeEvent::HandlesReleased { .. })
            )
        })
        .expect("expected HandlesReleased event");
    assert!(
        fade_idx < release_idx,
        "StopSoundFade ({fade_idx}) must precede HandlesReleased ({release_idx})"
    );

    // Calling stop_sound_fade in audio hooks or shutdown must fail WrongStage.
    for (stage_name, src) in [
        (
            "on_sounds_start",
            r#"
                local snd
                function on_init()
                    audio_live.register_sound_hook({"shot"})
                    snd = assert(audio.play_sound_2d({ vfs_path = "sound/fx/fade.wav" }, 1.0, 1.0))
                end
                function on_sounds_start(items)
                    local ok, err = audio.stop_sound_fade(snd, 100)
                    assert(ok == nil and err ~= nil and err.code == "wrong-stage", err and err.code or tostring(err))
                    local dec = items[1].built_in
                    dec.level_db = -7.0
                    return { dec }
                end
            "#,
        ),
        (
            "on_audio_tick",
            r#"
                local snd
                function on_init()
                    audio_live.register_sound_hook({"shot"})
                    snd = assert(audio.play_sound_2d({ vfs_path = "sound/fx/fade.wav" }, 1.0, 1.0))
                end
                function on_audio_tick(dt)
                    local ok, err = audio.stop_sound_fade(snd, 100)
                    assert(ok == nil and err ~= nil and err.code == "wrong-stage", err and err.code or tostring(err))
                    audio_live.set_muffle(5, 0.33, 0)
                end
            "#,
        ),
        (
            "on_sounds_stop",
            r#"
                local snd
                function on_init()
                    audio_live.register_sound_hook({"shot"})
                    snd = assert(audio.play_sound_2d({ vfs_path = "sound/fx/fade.wav" }, 1.0, 1.0))
                end
                function on_sounds_stop(ids)
                    local ok, err = audio.stop_sound_fade(snd, 100)
                    assert(ok == nil and err ~= nil and err.code == "wrong-stage", err and err.code or tostring(err))
                    audio_live.clear(6)
                end
            "#,
        ),
        (
            "on_shutdown",
            r#"
                local snd
                function on_init()
                    snd = assert(audio.play_sound_2d({ vfs_path = "sound/fx/fade.wav" }, 1.0, 1.0))
                end
                function on_shutdown()
                    local ok, err = audio.stop_sound_fade(snd, 100)
                    assert(ok == nil and err ~= nil and err.code == "wrong-stage", err and err.code or tostring(err))
                end
            "#,
        ),
    ] {
        let stage_dir = tempdir().unwrap();
        let pkg = write_audio_pkg(stage_dir.path(), "fade-stage", "0.3.1", "luau", perms, src);
        let mut g = fixture.game();
        let p2a_s = Arc::new(RecordingPhase2aHost::default());
        let alive_s = Arc::new(RecordingAudioLiveHost::default());
        let mut h = Host::new(None, 7, Duration::ZERO).unwrap();
        h.disable_audio_epoch_limit();
        h.set_phase2a_host(Arc::clone(&p2a_s) as Arc<dyn crate::phase2a::Phase2aHost>)
            .unwrap();
        h.set_audio_live_host(Arc::clone(&alive_s) as Arc<dyn crate::phase3_1_audio::AudioLiveHost>)
            .unwrap();
        h.load_package_in_game(&pkg, stage_dir.path(), None, &mut g)
            .unwrap();
        let _ = p2a_s.take_actions();
        if stage_name == "on_shutdown" {
            h.shutdown_in_game(&mut g);
        } else {
            let decs = h.run_audio_decide(
                0.016,
                vec![SoundStartItem {
                    info: SoundInfo {
                        id: 5,
                        form: None,
                        path: "sound/fx/x.wav".into(),
                        category: "shot".into(),
                        source: None,
                        position: None,
                        looping: false,
                        reverb_control: 0,
                        min_distance: 0.0,
                        max_distance: 0.0,
                        distance_gain: 1.0,
                    },
                    built_in: AudioDecision::default(),
                }],
                vec![6],
            );
            let alive_cmds = alive_s.take_actions();
            match stage_name {
                "on_sounds_start" => {
                    assert_eq!(decs.len(), 1);
                    assert_eq!(decs[0].1.level_db, Some(-7.0));
                }
                "on_audio_tick" => {
                    assert!(alive_cmds.iter().any(|a| matches!(
                        a,
                        AudioLiveAction::Command {
                            command: AudioLiveCommand::SetMuffle { id: 5, .. },
                            ..
                        }
                    )));
                }
                "on_sounds_stop" => {
                    assert!(alive_cmds.iter().any(|a| matches!(
                        a,
                        AudioLiveAction::Command {
                            command: AudioLiveCommand::ClearSound { id: 6 },
                            ..
                        }
                    )));
                }
                _ => unreachable!(),
            }
        }
        assert!(
            !p2a_s.take_actions().iter().any(|a| matches!(
                a,
                Phase2aAction::Command(Phase2aCommand::StopSoundFade { .. })
            )),
            "{stage_name} stop_sound_fade must not queue StopSoundFade"
        );
    }
}

#[test]
fn clear_category_rule_tracks_ownership_and_preserves_across_rollback() {
    let luau_src = r#"
        function on_init()
            assert(audio_live.clear_category_rule("shot") == false)
            audio_live.set_category_rule("shot", { level_db = -3.0 })
            assert(audio_live.clear_category_rule("shot") == true)
            assert(audio_live.clear_category_rule("shot") == false)
            audio_live.set_category_rule("ambient", { send_scale = 0.5 })
        end
    "#;
    let dir = tempdir().unwrap();
    let pkg = write_audio_pkg(
        dir.path(),
        "rule-tracker",
        "0.3.1",
        "luau",
        r#""audio.control""#,
        luau_src,
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let alive = Arc::new(RecordingAudioLiveHost::default());
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.disable_audio_epoch_limit();
    host.set_audio_live_host(Arc::clone(&alive) as Arc<dyn crate::phase3_1_audio::AudioLiveHost>)
        .unwrap();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    let init_cmds = alive.take_actions();
    assert!(init_cmds.iter().any(|a| matches!(
        a,
        AudioLiveAction::Command {
            command: AudioLiveCommand::SetCategoryRule { category, .. },
            ..
        } if category == "ambient"
    )));

    // Verify ScopeState rollback/commit semantics directly on AudioLiveRuleTracker:
    // 1) Clearing a committed rule then rolling back keeps it tracked as owned.
    // 2) Adding a rule then rolling back removes it so clear returns false.
    let scope_owner = crate::modifiers::OwnerScope::new(
        crate::modifiers::SessionEpoch(1),
        "rule-tracker",
        crate::modifiers::InstanceGeneration(1),
        crate::modifiers::TierKind::Gameplay,
    );
    let mut s = crate::runtime::ownership::ScopeState::default();
    s.register(&scope_owner);
    s.begin(&scope_owner);
    s.set_audio_live_rule(
        &scope_owner,
        0,
        "voice".into(),
        crate::phase3_1_audio::CategoryAudioRule::default(),
    );
    s.commit(&scope_owner);

    s.begin(&scope_owner);
    assert!(s.clear_audio_live_rule(&scope_owner, "voice".into()));
    s.rollback(&scope_owner);

    s.begin(&scope_owner);
    assert!(s.clear_audio_live_rule(&scope_owner, "voice".into()));
    assert!(!s.clear_audio_live_rule(&scope_owner, "voice".into()));
    s.set_audio_live_rule(
        &scope_owner,
        0,
        "ui".into(),
        crate::phase3_1_audio::CategoryAudioRule::default(),
    );
    s.rollback(&scope_owner);

    s.begin(&scope_owner);
    assert!(!s.clear_audio_live_rule(&scope_owner, "ui".into()));
    s.commit(&scope_owner);
}

#[test]
fn on_sounds_start_unchanged_built_in_is_omitted_from_decisions() {
    let luau_src = r#"
        function on_init()
            audio_live.register_sound_hook({ "shot" })
        end
        function on_sounds_start(items)
            local out = {}
            for i = 1, #items do
                local dec = items[i].built_in
                if items[i].info.id == 202 then
                    dec.level_db = -6.0
                end
                out[i] = dec
            end
            return out
        end
    "#;
    let dir = tempdir().unwrap();
    let pkg = write_audio_pkg(
        dir.path(),
        "unchanged-start",
        "0.3.1",
        "luau",
        r#""audio.control""#,
        luau_src,
    );
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let alive = Arc::new(RecordingAudioLiveHost::default());
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.disable_audio_epoch_limit();
    host.set_audio_live_host(alive).unwrap();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    let mk = |id| SoundStartItem {
        info: SoundInfo {
            id,
            form: None,
            path: "sound/fx/x.wav".into(),
            category: "shot".into(),
            source: None,
            position: None,
            looping: false,
            reverb_control: 0,
            min_distance: 0.0,
            max_distance: 0.0,
            distance_gain: 1.0,
        },
        built_in: AudioDecision {
            send: Some(1.6),
            no_reverb: false,
            level_db: Some(-3.0),
            ..Default::default()
        },
    };
    let out = host.run_audio_decide(0.0, vec![mk(201), mk(202)], Vec::new());
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, 202);
    assert_eq!(out[0].1.level_db, Some(-6.0));
    assert_eq!(out[0].1.send, Some(1.6));
}

#[test]
fn dual_visual_bones_and_audio_control_wasm_runs_audio_on_gameplay_store() {
    let wasm = wat::parse_str(
        r#"
        (component $root
          (import "nvforever:api/types@0.1.0" (instance $types
            (type $error_code' (enum "not-found" "wrong-type" "not-loaded" "invalid-arg" "denied" "wrong-stage" "failed"))
            (export "error-code" (type $error_code (eq $error_code')))
            (type $error' (record (field "code" $error_code) (field "message" string)))
            (export "error" (type $error (eq $error')))
            (type $vec3' (record (field "x" f32) (field "y" f32) (field "z" f32)))
            (export "vec3" (type $vec3 (eq $vec3')))))
          (alias export $types "error" (type $err))
          (alias export $types "vec3" (type $t_vec3))
          (import "nvforever:api/visual-bones@0.1.0" (instance))
          (import "nvforever:api/audio-live@0.3.1" (instance $al
            (alias outer $root $err (type $al_err))
            (alias outer $root $t_vec3 (type $al_vec3))
            (type $reverb_preset_params' (record
              (field "room" s32)
              (field "room-hf" s32)
              (field "room-rolloff" f32)
              (field "decay-time" f32)
              (field "decay-hf-ratio" f32)
              (field "reflections" s32)
              (field "reflections-delay" f32)
              (field "reverb" s32)
              (field "reverb-delay" f32)
              (field "diffusion" f32)
              (field "density" f32)
              (field "hf-reference" f32)))
            (export "reverb-preset-params" (type $reverb_preset_params (eq $reverb_preset_params')))
            (type $audio_decision' (record
              (field "send" (option f32))
              (field "preset" (option $reverb_preset_params))
              (field "no-reverb" bool)
              (field "level-db" (option f32))
              (field "lift" (option f32))
              (field "muffle" (option f32))
              (field "lowpass-hz" (option f32))))
            (export "audio-decision" (type $audio_decision (eq $audio_decision')))
            (type $sound_info' (record
              (field "id" u64)
              (field "form" (option u32))
              (field "path" string)
              (field "category" string)
              (field "source" (option u32))
              (field "position" (option $al_vec3))
              (field "looping" bool)
              (field "reverb-control" u8)
              (field "min-distance" f32)
              (field "max-distance" f32)
              (field "distance-gain" f32)))
            (export "sound-info" (type $sound_info (eq $sound_info')))
            (type $sound_start_item' (record
              (field "info" $sound_info)
              (field "built-in" $audio_decision)))
            (export "sound-start-item" (type $sound_start_item (eq $sound_start_item')))
            (export "register-sound-hook" (func (param "categories" (list string)) (result (result (error $al_err)))))
            (export "set-muffle" (func (param "id" u64) (param "k" f32) (param "ease-ms" u32) (result (result (error $al_err)))))
            (export "clear" (func (param "id" u64) (result (result (error $al_err)))))))
          (alias export $al "audio-decision" (type $audio_decision))
          (alias export $al "sound-start-item" (type $sound_start_item))
          (alias export $al "register-sound-hook" (func $reg_hook))
          (alias export $al "set-muffle" (func $set_muffle))
          (alias export $al "clear" (func $clear_sound))
          (type $id_list (list u64))
          (type $start_list (list $sound_start_item))
          (type $decision_list (list $audio_decision))

          (core module $m
            (import "al" "reg_hook" (func $c_reg_hook (param i32 i32 i32)))
            (import "al" "set_muffle" (func $c_set_muffle (param i64 f32 i32 i32)))
            (import "al" "clear" (func $c_clear (param i64 i32)))
            (memory (export "mem") 1)
            (global $saw_init (mut i32) (i32.const 0))
            (global $saw_start (mut i32) (i32.const 0))
            (func (export "realloc") (param i32 i32 i32 i32) (result i32)
              (i32.const 1024))
            (func (export "init") (result i32)
              (global.set $saw_init (i32.const 1))
              (call $c_reg_hook (i32.const 0) (i32.const 0) (i32.const 64))
              (i32.const 0))
            (func (export "visual") (param f32))
            (func (export "start") (param i32 i32) (result i32)
              (global.set $saw_start (i32.const 1))
              ;; Write one AudioDecision at addr 256 with muffle = Some(0.42f32)
              (i32.store8 (i32.const 336) (i32.const 1))
              (f32.store (i32.const 340) (f32.const 0.42))
              ;; Return list (ptr=256, len=1) at addr 512
              (i32.store (i32.const 512) (i32.const 256))
              (i32.store (i32.const 516) (i32.const 1))
              (i32.const 512))
            (func (export "tick") (param f32)
              (if (i32.and (global.get $saw_init) (global.get $saw_start))
                (then
                  (call $c_set_muffle (i64.const 88) (f32.const 0.61) (i32.const 0) (i32.const 128)))))
            (func (export "stop") (param i32 i32)
              (if (local.get 1)
                (then
                  (call $c_clear (i64.const 88) (i32.const 160)))))
            (func (export "shutdown")))

          ;; Bootstrap memory & realloc via shim core instance first
          (core module $shim
            (memory (export "mem") 1)
            (func (export "realloc") (param i32 i32 i32 i32) (result i32) (i32.const 2048)))
          (core instance $shim_i (instantiate $shim))
          (alias core export $shim_i "mem" (core memory $mem_fwd))
          (alias core export $shim_i "realloc" (core func $realloc_fwd))
          (core func $c_reg_l (canon lower (func $reg_hook) (memory $mem_fwd) (realloc $realloc_fwd)))
          (core func $c_muf_l (canon lower (func $set_muffle) (memory $mem_fwd) (realloc $realloc_fwd)))
          (core func $c_clr_l (canon lower (func $clear_sound) (memory $mem_fwd) (realloc $realloc_fwd)))
          (core instance $al_i
            (export "reg_hook" (func $c_reg_l))
            (export "set_muffle" (func $c_muf_l))
            (export "clear" (func $c_clr_l)))
          (core instance $mi (instantiate $m (with "al" (instance $al_i))))
          (alias core export $mi "mem" (core memory $mem))
          (alias core export $mi "realloc" (core func $realloc))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $mi "init") (memory $mem)))
          (func (export "on-visual-tick") (param "dt" f32)
            (canon lift (core func $mi "visual")))
          (func (export "on-sounds-start") (param "items" $start_list) (result $decision_list)
            (canon lift (core func $mi "start") (memory $mem) (realloc $realloc)))
          (func (export "on-audio-tick") (param "dt" f32)
            (canon lift (core func $mi "tick")))
          (func (export "on-sounds-stop") (param "ids" $id_list)
            (canon lift (core func $mi "stop") (memory $mem) (realloc $realloc)))
          (func (export "on-shutdown")
            (canon lift (core func $mi "shutdown"))))
    "#,
    )
    .unwrap();

    let manifest = Manifest::parse(
        r#"
id = "dual-rust"
name = "Dual Rust"
version = "0.1.0"
api = "0.3.1"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "Dual visual.bones + audio.control"
permissions = ["visual.bones", "audio.control"]
function-prefix = "Dual_"
"#,
    )
    .unwrap();
    let alive = Arc::new(RecordingAudioLiveHost::default());
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.disable_audio_epoch_limit();
    host.set_audio_live_host(Arc::clone(&alive) as Arc<dyn crate::phase3_1_audio::AudioLiveHost>)
        .unwrap();
    host.load(&manifest, &wasm).unwrap();
    assert!(host.visual_active("dual-rust"));

    let out = host.run_audio_decide(
        0.016,
        vec![SoundStartItem {
            info: SoundInfo {
                id: 88,
                form: None,
                path: "sound/fx/shot.wav".into(),
                category: "shot".into(),
                source: None,
                position: None,
                looping: false,
                reverb_control: 0,
                min_distance: 0.0,
                max_distance: 0.0,
                distance_gain: 1.0,
            },
            built_in: AudioDecision::default(),
        }],
        vec![88],
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, 88);
    assert!((out[0].1.muffle.unwrap() - 0.42).abs() < 1e-6);

    let cmds: Vec<AudioLiveCommand> = alive
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            AudioLiveAction::Command { command, .. } => Some(command),
            AudioLiveAction::RetireMod { .. } | AudioLiveAction::RetireOwner { .. } => None,
        })
        .collect();
    assert!(cmds
        .iter()
        .any(|c| matches!(c, AudioLiveCommand::SetMuffle { id: 88, k, .. } if (*k - 0.61).abs() < 1e-6)));
    assert!(cmds
        .iter()
        .any(|c| matches!(c, AudioLiveCommand::ClearSound { id: 88 })));
    assert!(host.visual_active("dual-rust"));
}
