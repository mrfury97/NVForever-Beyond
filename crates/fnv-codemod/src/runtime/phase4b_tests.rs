use super::*;
use crate::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use crate::owned_handles::{HandleKind, HandleToken};
use crate::phase2b::BodyVisibility;
use crate::phase4b::{
    self, ActorCue, CameraKeyframe, CutsceneSpec, CutsceneState, DebrisSpec, DestructTarget,
    DestructibleSpec, EventV04, EventV04Kind, FractureStage, MusicStem, MusicStemsSpec,
    Phase4bCommand, Phase4bHost, RadioStationSpec, RadioTrack, RadioTransmitter,
    RecordingPhase4bHost, SubtitleCue, VatsPartSpec, VatsTarget,
};

fn test_owner(mod_id: &str) -> OwnerScope {
    OwnerScope::new(
        SessionEpoch(1),
        mod_id,
        InstanceGeneration(1),
        TierKind::Gameplay,
    )
}

#[test]
fn v04_luau_allows_non_motion_and_rejects_motion_tokens() {
    let ok_manifest = r#"
id = "test-v04-radio"
name = "V04 Radio Luau"
version = "1.0.0"
authors = ["NVForever"]
license = "MIT"
description = "Cut 4A test"
function-prefix = "t4a"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
permissions = ["audio.radio", "combat.vats", "camera.cinematic", "world.destruct", "assets.preload", "audio.control", "events"]
"#;
    let parsed = Manifest::parse(ok_manifest).expect("non-motion 0.4 Luau manifest should parse");
    assert_eq!(parsed.api_version().unwrap(), ApiVersion::V04);

    let bad_manifest = r#"
id = "test-v04-motion-luau"
name = "V04 Motion Luau"
version = "1.0.0"
authors = ["NVForever"]
license = "MIT"
description = "Cut 4A test"
function-prefix = "t4a"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
permissions = ["anim.pose"]
"#;
    let err = Manifest::parse(bad_manifest).unwrap_err().to_string();
    assert!(
        err.contains("requires runtime = \"wasm\""),
        "unexpected error: {err}"
    );
}

#[test]
fn validate_radio_station_and_stems_bounds() {
    let valid_station = RadioStationSpec {
        key: "mojave_indie".into(),
        name: "Mojave Indie Radio".into(),
        transmitter: Some(RadioTransmitter {
            world_id: 0x000DA726,
            position: [100.0, 200.0, 50.0],
            radius: 15000.0,
            static_falloff: 0.35,
        }),
        tracks: vec![RadioTrack {
            id: "track_01".into(),
            asset: "audio/song1.ogg".into(),
            title: "Wasteland Blues".into(),
            artist: Some("The Drifters".into()),
            duration_secs: Some(185.0),
        }],
        shuffle: true,
        loop_playlist: true,
        initial_enabled: true,
    };
    phase4b::validate_radio_station(&valid_station).unwrap();

    let mut bad_path = valid_station.clone();
    bad_path.tracks[0].asset = "../escape.ogg".into();
    assert!(phase4b::validate_radio_station(&bad_path).is_err());

    let mut bad_ext = valid_station;
    bad_ext.tracks[0].asset = "audio/song1.mp3".into();
    assert!(phase4b::validate_radio_station(&bad_ext).is_err());

    let valid_stems = MusicStemsSpec {
        key: "boss_theme".into(),
        stems: vec![
            MusicStem {
                name: "ambient".into(),
                asset: "audio/ambient.ogg".into(),
                weight: 1.0,
            },
            MusicStem {
                name: "combat".into(),
                asset: "audio/combat.ogg".into(),
                weight: 0.0,
            },
        ],
        crossfade_ms: 1200,
        volume: 0.9,
    };
    phase4b::validate_music_stems(&valid_stems).unwrap();

    let mut dup_stems = valid_stems;
    dup_stems.stems[1].name = "ambient".into();
    assert!(phase4b::validate_music_stems(&dup_stems).is_err());
}

#[test]
fn validate_vats_cutscene_and_destructible_bounds() {
    let valid_vats = VatsPartSpec {
        part_id: "left_tire".into(),
        display_name: "Left Front Tire".into(),
        bone_or_node: "Wheel_FL".into(),
        local_offset: [0.0, 0.0, 12.0],
        hit_radius: 28.0,
        hit_chance_mod: -10.0,
        damage_mult: 1.5,
        max_hp: 120.0,
        destructible: true,
    };
    phase4b::validate_vats_part(&valid_vats).unwrap();

    let mut nan_vats = valid_vats;
    nan_vats.hit_radius = f32::NAN;
    assert!(phase4b::validate_vats_part(&nan_vats).is_err());

    let valid_cutscene = CutsceneSpec {
        key: "intro_pan".into(),
        duration_secs: 6.0,
        camera_track: vec![
            CameraKeyframe {
                time_secs: 0.0,
                position: [0.0, 0.0, 100.0],
                look_at: [100.0, 0.0, 100.0],
                fov_deg: 65.0,
                roll_deg: 0.0,
            },
            CameraKeyframe {
                time_secs: 6.0,
                position: [50.0, 50.0, 110.0],
                look_at: [100.0, 0.0, 100.0],
                fov_deg: 55.0,
                roll_deg: 2.0,
            },
        ],
        actor_cues: vec![ActorCue {
            time_secs: 1.0,
            actor: 0x14,
            move_to: Some([10.0, 20.0, 0.0]),
            anim_group: Some("Idle".into()),
            look_at: None,
        }],
        subtitles: vec![SubtitleCue {
            time_secs: 0.5,
            duration_secs: 3.0,
            speaker: "Doc Mitchell".into(),
            text: "Welcome back to Goodsprings.".into(),
            voice_asset: Some("voice/doc.wav".into()),
        }],
        letterbox: true,
        body_visibility: BodyVisibility::HideAll,
        skippable: true,
        lock_movement: true,
        priority: 100,
    };
    phase4b::validate_cutscene(&valid_cutscene).unwrap();

    let mut non_monotonic = valid_cutscene;
    non_monotonic.camera_track[1].time_secs = 0.0;
    non_monotonic.camera_track[0].time_secs = 2.0;
    assert!(phase4b::validate_cutscene(&non_monotonic).is_err());

    let valid_destruct = DestructibleSpec {
        max_hp: 200.0,
        stages: vec![
            FractureStage {
                hp_threshold: 100.0,
                replacement_asset: Some("meshes/barricade_cracked.glb".into()),
                sound_asset: Some("audio/wood_crack.wav".into()),
                vfx_id: Some("dust_puff".into()),
            },
            FractureStage {
                hp_threshold: 0.0,
                replacement_asset: Some("meshes/barricade_ruined.glb".into()),
                sound_asset: Some("audio/wood_break.wav".into()),
                vfx_id: Some("splinters".into()),
            },
        ],
        debris: Some(DebrisSpec {
            chunk_count: 8,
            chunk_asset: Some("meshes/plank_chunk.glb".into()),
            impulse_scale: 1.2,
            lifetime_secs: 10.0,
        }),
        invalidate_navmesh: true,
        disable_collision_on_breach: true,
    };
    phase4b::validate_destructible(&valid_destruct).unwrap();

    let mut unsorted_stages = valid_destruct;
    unsorted_stages.stages.reverse();
    assert!(phase4b::validate_destructible(&unsorted_stages).is_err());
}

#[test]
fn recording_phase4b_host_tracks_state_and_events() {
    let rec = RecordingPhase4bHost::default();
    let owner = test_owner("mod.alpha");
    let tok_vats = HandleToken::new(10).unwrap();
    let tok_cut = HandleToken::new(11).unwrap();
    let tok_dest = HandleToken::new(12).unwrap();

    rec.execute(Phase4bCommand::RegisterVatsPart {
        owner: owner.clone(),
        token: tok_vats,
        target: VatsTarget::ActorRef(0x14),
        spec: VatsPartSpec {
            part_id: "core".into(),
            display_name: "Reactor Core".into(),
            bone_or_node: "Bip01 Spine2".into(),
            local_offset: [0.0; 3],
            hit_radius: 15.0,
            hit_chance_mod: 0.0,
            damage_mult: 2.0,
            max_hp: 150.0,
            destructible: true,
        },
    })
    .unwrap();
    assert_eq!(rec.get_vats_part_hp(&owner, tok_vats), Some(150.0));

    rec.execute(Phase4bCommand::PlayCutscene {
        owner: owner.clone(),
        token: tok_cut,
        spec: CutsceneSpec {
            key: "boss_intro".into(),
            duration_secs: 3.0,
            camera_track: vec![CameraKeyframe {
                time_secs: 0.0,
                position: [0.0; 3],
                look_at: [1.0, 0.0, 0.0],
                fov_deg: 70.0,
                roll_deg: 0.0,
            }],
            actor_cues: vec![],
            subtitles: vec![],
            letterbox: true,
            body_visibility: BodyVisibility::HideAll,
            skippable: true,
            lock_movement: true,
            priority: 50,
        },
    })
    .unwrap();
    assert_eq!(rec.cutscene_status(&owner, tok_cut), Some(CutsceneState::Playing));

    rec.execute(Phase4bCommand::RegisterDestructible {
        owner: owner.clone(),
        token: tok_dest,
        target: DestructTarget::WorldRef(0x1234),
        spec: DestructibleSpec {
            max_hp: 100.0,
            stages: vec![],
            debris: None,
            invalidate_navmesh: true,
            disable_collision_on_breach: true,
        },
    })
    .unwrap();
    rec.execute(Phase4bCommand::FractureProp {
        owner: owner.clone(),
        token: tok_dest,
        impact_point: [1.0, 2.0, 3.0],
        impulse: [0.0, 10.0, 5.0],
        damage: 45.0,
    })
    .unwrap();
    assert_eq!(rec.get_destructible_hp(&owner, tok_dest), Some(55.0));

    let ev = EventV04::CutsceneFinished {
        owner_mod_id: "mod.alpha".into(),
        cutscene: tok_cut,
        key: "boss_intro".into(),
        state: CutsceneState::Skipped,
    };
    assert_eq!(ev.kind(), EventV04Kind::CutsceneFinished);
    assert_eq!(ev.owner_mod_id(), "mod.alpha");
    assert_eq!(HandleKind::from_name("radio-station"), Some(HandleKind::RadioStation));
    assert_eq!(HandleKind::from_name("destructible"), Some(HandleKind::Destructible));
}

#[test]
fn external_bridge_preflight_enforces_net_localhost_and_net_http() {
    let ws_wasm = wat::parse_str(
        r#"
        (component
          (import "nvforever:api/external-bridge@0.4.0" (instance
            (export "ws-connect" (func (param "url" string) (result (result u64 (error string)))))))
          (core module $guest
            (memory (export "mem") 1)
            (func (export "init") (result i32) i32.const 0)
            (func (export "shutdown")))
          (core instance $i (instantiate $guest))
          (alias core export $i "mem" (core memory $mem))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $i "init") (memory $mem)))
          (func (export "on-shutdown") (canon lift (core func $i "shutdown"))))
        "#,
    )
    .unwrap();

    let telemetry_wasm = wat::parse_str(
        r#"
        (component
          (import "nvforever:api/external-bridge@0.4.0" (instance
            (export "telemetry-broadcast" (func (param "channel" string) (param "payload" (list u8)) (result (result (error string)))))))
          (core module $guest
            (memory (export "mem") 1)
            (func (export "init") (result i32) i32.const 0)
            (func (export "shutdown")))
          (core instance $i (instantiate $guest))
          (alias core export $i "mem" (core memory $mem))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $i "init") (memory $mem)))
          (func (export "on-shutdown") (canon lift (core func $i "shutdown"))))
        "#,
    )
    .unwrap();

    let make_manifest = |id: &str, perms: &str| {
        Manifest::parse(&format!(
            r#"
id = "{id}"
name = "External Bridge Preflight Test"
version = "1.0.0"
api = "0.4"
component = "mod.wasm"
authors = ["NVForever"]
license = "MIT"
description = "Preflight test"
function-prefix = "ebt"
permissions = [{perms}]
"#
        ))
        .unwrap()
    };

    // Importing external-bridge with NEITHER token fails load at preflight (§6).
    let mut h = super::tests::host();
    let err = h
        .load(&make_manifest("eb-none", ""), &ws_wasm)
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("interface external-bridge requires permission net.localhost or net.http"),
        "got: {err}"
    );
    assert!(!h.gameplay_active("eb-none"));

    // Importing external-bridge HTTP/WS with ONLY net.localhost loads cleanly.
    let mut h = super::tests::host();
    h.load(&make_manifest("eb-local", r#""net.localhost""#), &ws_wasm)
        .unwrap();
    assert!(h.gameplay_active("eb-local"));

    // Importing external-bridge HTTP/WS with ONLY net.http loads cleanly.
    let mut h = super::tests::host();
    h.load(&make_manifest("eb-http", r#""net.http""#), &ws_wasm)
        .unwrap();
    assert!(h.gameplay_active("eb-http"));

    // Importing UDP telemetry-broadcast requires strictly net.localhost (net.http alone fails load).
    let mut h = super::tests::host();
    let err = h
        .load(&make_manifest("eb-tel-http", r#""net.http""#), &telemetry_wasm)
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("interface external-bridge requires permission net.localhost"),
        "got: {err}"
    );
    let mut h = super::tests::host();
    h.load(&make_manifest("eb-tel-local", r#""net.localhost""#), &telemetry_wasm)
        .unwrap();
    assert!(h.gameplay_active("eb-tel-local"));
}
