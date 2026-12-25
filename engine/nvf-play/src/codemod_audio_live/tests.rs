use super::*;
use crate::audio_decide::{DecideCtx, SoundInfo, SoundParams, decide, next_sound_id};
use crate::reverb::{RoomSend, preset, static_preset_arc};
use crate::sfx::Pan;
use bevy::audio::Decodable;
use fnv_codemod::{Host, Manifest};
use std::time::Duration;

fn shot(path: &str) -> SoundInfo {
    SoundInfo {
        id: next_sound_id(),
        form: None,
        path: path.into(),
        category: "shot".into(),
        source: None,
        position: Some([0.0; 3]),
        looping: false,
        reverb_control: 20,
        min_distance: 0.0,
        max_distance: 100.0,
        distance_gain: 1.0,
    }
}

fn start_params(sound: &SoundInfo, pipeline: &AudioPipeline) -> SoundParams {
    decide(
        sound,
        &DecideCtx {
            room_preset: Some(static_preset_arc(preset(Some("Cave")).unwrap())),
            room_wet_scale: 1.0,
            reverb_enabled: true,
            voice_reverb_enabled: true,
            occlusion_muffle: 0.0,
            is_voice: false,
            is_placed: true,
            skip_reverb: false,
            initial_decision: None,
            category_rules: Some(pipeline.category_rules()),
        },
    )
}

#[test]
fn visual_fault_keeps_gameplay_audio_rule_effect_until_guest_clears_it() {
    let manifest = Manifest::parse(
        r#"
id = "dual-owner"
name = "Dual owner test"
version = "0.1.0"
api = "0.3.1"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "Audio rule owner test"
permissions = ["audio.control", "visual.bones"]
function-prefix = "Dual_"
"#,
    )
    .unwrap();
    let bridge = AudioLiveBridge::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_audio_live_host(Arc::new(bridge.clone())).unwrap();
    host.load(
        &manifest,
        &wat::parse_str(include_str!("rule_owner.wat")).unwrap(),
    )
    .unwrap();
    let mut pipeline = AudioPipeline::default();
    let sound = shot("owner");
    host.run_audio_decide(0.01, vec![], vec![]);
    apply_bridge_actions(&bridge, &mut pipeline);
    assert_eq!(start_params(&sound, &pipeline).level_db, -9.0);
    assert!(host.visual_active("dual-owner"));
    host.visual_frame(0.016, Duration::from_millis(100))
        .unwrap();
    assert!(!host.visual_active("dual-owner"));
    apply_bridge_actions(&bridge, &mut pipeline);
    assert_eq!(start_params(&sound, &pipeline).level_db, -9.0);
    host.run_audio_decide(0.01, vec![], vec![]);
    assert!(
        host.has_audio_control_mods(),
        "guest requires clear-category-rule to return Ok(true)"
    );
    apply_bridge_actions(&bridge, &mut pipeline);
    assert_eq!(start_params(&sound, &pipeline).level_db, 0.0);
}

#[test]
fn boosted_category_send_survives_wasm_identity_and_gain_only_through_pcm_decoder() {
    use crate::codemods::{Session, m3b_tests};
    use fnv_install::EngineHome;
    let temp = tempfile::tempdir().unwrap();
    let home = EngineHome::new(temp.path());
    let dir = home.root.join("codemods").join("start-edit");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("codemod.toml"),
        r#"
id = "start-edit"
name = "Start edit test"
version = "0.1.0"
api = "0.3.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Audio decision test"
permissions = ["audio.control"]
function-prefix = "Start_"
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.luau"),
        r#"
function on_init()
    audio_live.set_category_rule("shot", { send_scale = 2 })
    audio_live.register_sound_hook({ "shot", "radio" })
end
function on_sounds_start(items)
    local out = {}
    for i, item in ipairs(items) do
        local decision = item.built_in
        if item.info.path == "gain" then decision.level_db = -6 end
        if item.info.path == "author" then decision.send = 1.9 end
        if item.info.category == "radio" then decision.send = 0.25 end
        out[i] = decision
    end
    return out
end
"#,
    )
    .unwrap();
    let mut launch = m3b_tests::discover(&home);
    launch
        .set_enabled("start-edit", Some("audio.control"))
        .unwrap();
    let bridge = AudioLiveBridge::new();
    launch.set_audio_live_bridge(bridge.clone());
    let mut script = ScriptState::over_no_plugins();
    let rt = script.rt.as_mut().unwrap();
    rt.codemods = Session::start(Some(&launch), Default::default(), &mut rt.game);
    // These tests check what the mod's hook does, not its time: every parallel test
    // advances the one codemod engine's epoch, so a busy runner ran the hook past its
    // wall-clock limit (`AUDIO_EPOCHS`) and the sound came out unchanged (#8394). The
    // limit has its own tests in fnv-codemod.
    if let Some(host) = rt.codemods.as_deref().and_then(|s| s.host.clone()) {
        host.lock().unwrap().lift_audio_time_limit();
    }
    let mut app = App::new();
    app.insert_resource(script)
        .insert_resource(bridge)
        .init_resource::<Time<Real>>()
        .init_resource::<AudioPipeline>()
        .init_resource::<Assets<PcmSound>>()
        .init_resource::<Assets<Panned<PcmSound>>>()
        .init_resource::<Assets<Panned<LayeredMusic>>>()
        .init_resource::<Assets<Panned<AudioSource>>>()
        .init_resource::<Assets<Panned<RadioSound>>>()
        .add_plugins(CodemodAudioLivePlugin);
    app.update();
    let source = PcmSound::from_samples(vec![0.25; 2048], 1, 8000);
    let mut checks = Vec::new();
    for (path, send, db) in [
        ("identity", 1.6, 0.0),
        ("gain", 1.6, -6.0),
        ("author", 1.0, 0.0),
    ] {
        let info = shot(path);
        let world = app.world_mut();
        let params = start_params(&info, world.resource::<AudioPipeline>());
        let room = params.reverb.clone().unwrap();
        assert_eq!(room.send, 1.6);
        let controls = Pan::center();
        let asset = source.with_controls(Some(controls.clone()), Some(room.clone()), false);
        let handle = world.resource_mut::<Assets<PcmSound>>().add(asset);
        let entity = world.spawn(AudioPlayer(handle.clone())).id();
        world.resource_mut::<AudioPipeline>().register_started(
            entity,
            info,
            controls.clone(),
            &params,
            false,
        );
        checks.push((handle, controls, room, send, db));
    }
    let mut info = shot("placed-radio");
    info.category = "radio".into();
    let world = app.world_mut();
    let params = start_params(&info, world.resource::<AudioPipeline>());
    let controls = Pan::center();
    let radio = world.resource_mut::<Assets<Panned<RadioSound>>>().add(Panned {
        reverb: params.reverb.clone(),
        ..Panned::new(RadioSound::test_tone(), controls.clone())
    });
    let entity = world.spawn(AudioPlayer(radio.clone())).id();
    world.resource_mut::<AudioPipeline>().register_started(entity, info, controls, &params, false);
    app.update();
    let radios = app.world().resource::<Assets<Panned<RadioSound>>>();
    assert_eq!(radios.get(&radio).unwrap().reverb.as_ref().unwrap().send, 0.25);
    for (handle, controls, room, send, db) in checks {
        let asset = app
            .world()
            .resource::<Assets<PcmSound>>()
            .get(&handle)
            .unwrap();
        let effective = asset.reverb().unwrap();
        assert_eq!(effective.send, send);
        assert!(Arc::ptr_eq(&effective.preset, &room.preset));
        assert_eq!(controls.gain_db_eased().0, db);
        let reference = |wet_send| {
            let pan = Pan::center();
            pan.set_gain_db(db, 0);
            source
                .with_controls(
                    Some(pan),
                    Some(RoomSend {
                        send: wet_send,
                        ..room.clone()
                    }),
                    false,
                )
                .decoder()
                .take(4096)
                .collect::<Vec<_>>()
        };
        let samples: Vec<_> = asset.decoder().take(4096).collect();
        assert!(
            samples == reference(send),
            "decoded PCM differs at send {send} and gain {db}"
        );
        assert!(
            samples != reference(if send > 1.0 { 1.0 } else { 1.6 }),
            "PCM must distinguish boosted from capped send"
        );
    }
}
