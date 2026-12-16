//! API 0.4 (Phase 4A, the character motion tier) runtime verification with
//! the Rust SDK fixture `tests/fixtures/rust-sdk-v04-m1`: claims reach the
//! engine bridge, the motion instance runs both stages, outputs are
//! validated per actor, overruns fall back and then stop the instance, and
//! older API versions and missing permissions are refused.

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::phase4a::{
    ActorFrameIn, ActorPost, AnimEvent, AnimKey, BonePose, Foot, GroundSample, Intent,
    OutputError, Phase4aAction, Phase4aCommand, Phase4aHost, RootTransform,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::tempdir;

#[derive(Default)]
struct RecordingPhase4aHost {
    actions: Mutex<Vec<Phase4aAction>>,
    cache: Mutex<std::collections::HashMap<(String, String), Vec<u8>>>,
}

impl RecordingPhase4aHost {
    fn commands(&self) -> Vec<Phase4aCommand> {
        self.actions
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                Phase4aAction::Command { command, .. } => Some(command.clone()),
                Phase4aAction::Scope(_) => None,
            })
            .collect()
    }

    fn scope_events(&self) -> usize {
        self.actions
            .lock()
            .unwrap()
            .iter()
            .filter(|a| matches!(a, Phase4aAction::Scope(_)))
            .count()
    }
}

impl Phase4aHost for RecordingPhase4aHost {
    fn apply_actions(&self, actions: &[Phase4aAction]) {
        self.actions.lock().unwrap().extend_from_slice(actions);
    }

    fn read_cache_file(&self, mod_id: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self
            .cache
            .lock()
            .unwrap()
            .get(&(mod_id.to_owned(), name.to_owned()))
            .cloned())
    }

    fn write_cache_file(&self, mod_id: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.cache
            .lock()
            .unwrap()
            .insert((mod_id.to_owned(), name.to_owned()), bytes.to_vec());
        Ok(())
    }

    fn read_package_file(&self, mod_id: &str, path: &str) -> Result<Vec<u8>, String> {
        match (mod_id, path) {
            (_, "data/clip.bin") => Ok(vec![7; 42]),
            _ => Err(format!("{path} not found")),
        }
    }

}

fn write_m1_package(dir: &std::path::Path, id: &str, api: &str, perms: &str) -> Package {
    let mod_dir = dir.join("CodeMods").join(id);
    std::fs::create_dir_all(&mod_dir).unwrap();
    let wasm = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/rust-sdk-v04-m1/m1_fixture.wasm"),
    )
    .expect("m1_fixture.wasm must be built");
    std::fs::write(mod_dir.join("mod.wasm"), wasm).unwrap();
    std::fs::write(
        mod_dir.join("codemod.toml"),
        format!(
            r#"
id = "{id}"
name = "M1 {id}"
version = "0.4.0"
api = "{api}"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "Phase 4A motion tier test"
permissions = [{perms}]
function-prefix = "M1_"
"#
        ),
    )
    .unwrap();
    Package::open(&mod_dir).unwrap()
}

const ALL_PERMS: &str =
    r#""anim.pose", "anim.movement", "anim.assets", "game.read", "physics.rig""#;

fn load(tmp: &std::path::Path, pkg: &Package) -> (Host, Arc<RecordingPhase4aHost>, WorldFixture) {
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let rec = Arc::new(RecordingPhase4aHost::default());
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase4a_host(Arc::clone(&rec) as Arc<dyn Phase4aHost>)
        .unwrap();
    host.load_package_in_game(pkg, tmp, None, &mut game)
        .unwrap();
    (host, rec, fixture)
}

fn frame(actor: u32, velocity: [f32; 3]) -> ActorFrameIn {
    ActorFrameIn {
        actor,
        root: RootTransform {
            pos: [10.0, 20.0, 30.0],
            yaw: 0.0,
        },
        intent: Intent {
            desired_velocity: velocity,
            desired_facing: 1.25,
            ..Default::default()
        },
        ground: GroundSample {
            grounded: true,
            normal: [0.0, 0.0, 1.0],
            height: 0.0,
        },
        speed_mult: 1.0,
        ..Default::default()
    }
}

const BUDGET: Duration = Duration::from_millis(20);

#[test]
fn wit_v04_mirror_is_byte_identical() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in [
        "world.wit",
        "deps/api-0.1.0/world.wit",
        "deps/api-0.2.0/world.wit",
        "deps/api-0.3.0/world.wit",
    ] {
        let schema = std::fs::read(root.join("../../schemas/codemod/wit-v04").join(file)).unwrap();
        let sdk = std::fs::read(root.join("../nvforever-codemod/wit-v04").join(file)).unwrap();
        assert_eq!(
            schema, sdk,
            "wit-v04/{file} SDK mirror must be byte-identical"
        );
    }
    // The frozen packages under deps/ are the released ones.
    for (dep, released) in [
        (
            "deps/api-0.1.0/world.wit",
            "../../schemas/codemod/wit/world.wit",
        ),
        (
            "deps/api-0.2.0/world.wit",
            "../../schemas/codemod/wit-v02/world.wit",
        ),
        (
            "deps/api-0.3.0/world.wit",
            "../../schemas/codemod/wit-v03/world.wit",
        ),
    ] {
        let copy = std::fs::read(root.join("../../schemas/codemod/wit-v04").join(dep)).unwrap();
        let original = std::fs::read(root.join(released)).unwrap();
        assert_eq!(copy, original, "{dep} must match {released}");
    }
}

#[test]
fn claims_reach_the_bridge_and_both_stages_round_trip() {
    let tmp = tempdir().unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-main", "0.4", ALL_PERMS);
    let (mut host, rec, _fixture) = load(tmp.path(), &pkg);

    let commands = rec.commands();
    assert_eq!(commands.len(), 3, "{commands:?}");
    match &commands[0] {
        Phase4aCommand::ClaimPose { actor, spec, .. } => {
            assert_eq!(*actor, 0x14);
            assert_eq!(spec.priority, 10);
            assert!(spec.vanilla_as_input);
        }
        other => panic!("expected ClaimPose, got {other:?}"),
    }
    assert!(matches!(
        commands[1],
        Phase4aCommand::ClaimMovement {
            actor: 0x14,
            mode: crate::phase4a::RootMotionMode::ModDisplacement,
            ..
        }
    ));
    assert_eq!(host.motion_mods(), ["m1-main"]);

    let mut first = frame(0x14, [100.0, 0.0, -4.0]);
    first.events = vec![AnimEvent::Jump, AnimEvent::Land(300.0)];
    let prepared = host
        .motion_prepare("m1-main", 0.5, vec![first], BUDGET)
        .unwrap();
    assert_eq!(
        prepared.keys,
        [(0x14, AnimKey::Footstep(Foot::Left))],
        "the key for an actor not sent is refused"
    );
    assert_eq!(prepared.refused, [OutputError::UnknownActor(0x99)]);
    assert_eq!(prepared.outputs.len(), 1);
    let out = &prepared.outputs[0];
    assert_eq!(out.actor, 0x14);
    assert_eq!(out.displacement, [50.0, 0.0, -2.0]);
    assert_eq!(out.facing, Some(1.25));
    assert_eq!(out.state, [1, 1, 2], "frame counter, on the ground, events");

    // The state blob comes back next frame.
    let mut next = frame(0x14, [0.0; 3]);
    next.state = out.state.clone();
    let prepared = host
        .motion_prepare("m1-main", 0.5, vec![next], BUDGET)
        .unwrap();
    assert_eq!(prepared.outputs[0].state, [2, 1, 0]);
    assert!(prepared.keys.is_empty());

    let vanilla = vec![
        BonePose {
            rot: [0.0, 0.0, 0.0, 1.0],
            pos: [0.0, 0.0, 5.0],
        },
        BonePose::IDENTITY,
        BonePose::IDENTITY,
    ];
    let finalized = host
        .pose_finalize(
            "m1-main",
            0.5,
            vec![ActorPost {
                actor: 0x14,
                actual_displacement: [2.0, 0.0, 0.0],
                vanilla_pose: Some(vanilla),
                bone_count: 3,
                ..Default::default()
            }],
            BUDGET,
        )
        .unwrap();
    assert!(finalized.refused.is_empty(), "{:?}", finalized.refused);
    assert_eq!(finalized.keys, [(0x14, AnimKey::Land)]);
    assert_eq!(finalized.poses.len(), 1);
    assert_eq!(
        finalized.poses[0].bones.len(),
        1,
        "mask selects bone 0 only"
    );
    assert_eq!(finalized.poses[0].bones[0].0, 0);
    assert_eq!(finalized.poses[0].bones[0].1.pos, [0.0, 0.0, 8.0]);

    // A pose larger than the skeleton is refused for that actor.
    let finalized = host
        .pose_finalize(
            "m1-main",
            0.5,
            vec![ActorPost {
                actor: 0x14,
                vanilla_pose: None,
                bone_count: 1,
                ..Default::default()
            }],
            BUDGET,
        )
        .unwrap();
    assert_eq!(finalized.refused, [OutputError::BadPose(0x14)]);
}

#[test]
fn an_overrun_stops_only_the_motion_instance_and_it_restarts() {
    let tmp = tempdir().unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-spin", "0.4", ALL_PERMS);
    let (mut host, rec, _fixture) = load(tmp.path(), &pkg);
    let before = rec.scope_events();
    host.motion_prepare("m1-spin", 0.1, vec![frame(0x14, [0.0; 3])], BUDGET)
        .unwrap();
    // Stopped at the hard limit, not the 2 ms asked.
    let spin = |host: &mut Host| {
        let started = std::time::Instant::now();
        let err = host
            .motion_prepare("m1-spin", -1.0, vec![frame(0x14, [0.0; 3])], Duration::from_millis(2))
            .unwrap_err();
        let hard = Duration::from_millis(crate::phase4a::MOTION_HARD_LIMIT_MS);
        assert!(started.elapsed() >= hard / 2, "{:?}", started.elapsed());
        err
    };
    let err = spin(&mut host);
    assert!(matches!(err, MotionCallError::Stopped(_)), "{err}");
    assert!(host.motion_mods().is_empty());
    // The next call starts a new instance, up to MAX_MOTION_RESTARTS times.
    for restart in 1..=super::motion::MAX_MOTION_RESTARTS {
        let prepared = host
            .motion_prepare("m1-spin", 0.1, vec![frame(0x14, [0.0; 3])], BUDGET)
            .unwrap_or_else(|e| panic!("restart {restart}: {e}"));
        assert_eq!(prepared.outputs[0].state, [1, 1, 0], "state starts anew");
        assert!(matches!(spin(&mut host), MotionCallError::Stopped(_)));
    }
    assert_eq!(
        host.motion_prepare("m1-spin", 0.1, vec![], BUDGET),
        Err(MotionCallError::NoMotionTier),
        "no restarts left"
    );
    assert!(host.motion_mods().is_empty());
    // Each instance's owner is live from its start and retired once as it stops: the
    // first and each restart.
    assert_eq!(
        rec.scope_events(),
        before + 1 + super::motion::MAX_MOTION_RESTARTS as usize,
        "each motion instance's scope retired once"
    );
    // The gameplay instance and its claims are untouched.
    assert_eq!(rec.commands().len(), 3);
    assert!(host
        .scope_owner("m1-spin", crate::modifiers::TierKind::Gameplay)
        .is_some());
}

#[test]
fn an_instance_s_first_call_may_run_past_the_budget_to_load() {
    let tmp = tempdir().unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-load", "0.4", ALL_PERMS);
    let (mut host, _rec, _fixture) = load(tmp.path(), &pkg);
    // The first call spins: it is stopped only once the loading allowance,
    // not the 2 ms asked, has passed.
    let started = std::time::Instant::now();
    let err = host
        .motion_prepare("m1-load", -1.0, vec![frame(0x14, [0.0; 3])], Duration::from_millis(2))
        .unwrap_err();
    assert!(matches!(err, MotionCallError::Stopped(_)), "{err}");
    let first = Duration::from_millis(crate::phase4a::FIRST_MOTION_CALL_BUDGET_MS);
    assert!(started.elapsed() >= first / 2, "{:?}", started.elapsed());
}

#[test]
fn a_call_past_the_budget_finishes_and_only_the_hard_limit_stops_it() {
    use super::motion::{call_epochs, note_overrun};
    use super::EPOCH_PERIOD;
    let per = |ms: u64| Duration::from_millis(ms).as_micros() as u64 / EPOCH_PERIOD.as_micros() as u64;
    let hard = crate::phase4a::MOTION_HARD_LIMIT_MS;
    assert_eq!(call_epochs(Duration::from_millis(4)), Some(per(hard)), "a 4 ms budget runs to the hard limit");
    assert_eq!(call_epochs(Duration::from_millis(hard + 10)), Some(per(hard + 10)), "a longer budget is its own limit");
    assert_eq!(call_epochs(EPOCH_PERIOD / 2), None, "no call under an epoch");
    let mut n = 0;
    assert!(!note_overrun("m", &mut n, Duration::from_millis(3), Duration::from_millis(4)));
    assert!(note_overrun("m", &mut n, Duration::from_millis(9), Duration::from_millis(4)));
    assert_eq!(n, 1);
}

#[test]
fn tiny_budgets_skip_the_call() {
    let tmp = tempdir().unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-budget", "0.4", ALL_PERMS);
    let (mut host, _rec, _fixture) = load(tmp.path(), &pkg);
    assert_eq!(
        host.motion_prepare("m1-budget", 0.1, vec![], Duration::from_micros(100)),
        Err(MotionCallError::NoBudget)
    );
    assert_eq!(
        host.motion_prepare("nope", 0.1, vec![], BUDGET),
        Err(MotionCallError::NoMotionTier)
    );
}

#[test]
fn unload_retires_claims_through_the_bridge() {
    let tmp = tempdir().unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-unload", "0.4", ALL_PERMS);
    let (mut host, rec, fixture) = load(tmp.path(), &pkg);
    let before = rec.scope_events();
    let mut game = fixture.game();
    host.unload_in_game("m1-unload", &mut game).unwrap();
    assert!(
        rec.scope_events() >= before + 2,
        "gameplay and motion scopes retire on unload"
    );
    assert!(host.motion_mods().is_empty());
}

#[test]
fn older_api_and_missing_permissions_are_refused() {
    let tmp = tempdir().unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();

    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-v03", "0.3", r#""game.read""#);
    let err = host
        .load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap_err();
    assert!(format!("{err:#}").contains("0.4"), "{err:#}");

    let pkg = write_m1_package(
        tmp.path(),
        "m1-noperm",
        "0.4",
        r#""anim.movement", "anim.assets", "game.read""#,
    );
    let err = host
        .load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap_err();
    assert!(format!("{err:#}").contains("anim.pose"), "{err:#}");
}

/// The `examples/codemods/motion-lean` component end to end. Build it, then set
/// `NVF_MOTION_LEAN_COMPONENT` to its `motion_lean.wasm` (see its README).
#[test]
#[ignore = "needs NVF_MOTION_LEAN_COMPONENT"]
fn motion_lean_example_moves_and_leans_the_player() {
    let wasm = std::fs::read(std::env::var("NVF_MOTION_LEAN_COMPONENT").unwrap()).unwrap();
    let tmp = tempdir().unwrap();
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/codemods/motion-lean/codemod.toml");
    let mod_dir = tmp.path().join("CodeMods").join("motion-lean");
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::copy(example, mod_dir.join("codemod.toml")).unwrap();
    std::fs::write(mod_dir.join("mod.wasm"), wasm).unwrap();
    let pkg = Package::open(&mod_dir).unwrap();
    let (mut host, rec, _fixture) = load(tmp.path(), &pkg);
    assert_eq!(rec.commands().len(), 2, "pose and movement claims");

    let names = [
        "Bip01",
        "Bip01 Pelvis",
        "Bip01 Spine",
        "Bip01 Spine1",
        "Bip01 Head",
    ];
    let mut first = frame(0x14, [0.0, 300.0, 0.0]);
    first.skeleton = Some(crate::phase4a::SkeletonInfo {
        skeleton_id: 1,
        names: names.iter().map(|n| n.to_string()).collect(),
        parents: vec![-1, 0, 1, 2, 3],
        rest: vec![BonePose::IDENTITY; 5],
        ..Default::default()
    });
    let out = host
        .motion_prepare("motion-lean", 0.1, vec![first], BUDGET)
        .unwrap();
    assert_eq!(out.outputs[0].displacement, [0.0, 30.0, 0.0]);
    // A sharp turn to the side: the lean grows.
    let mut turn = frame(0x14, [300.0, 0.0, 0.0]);
    turn.state = out.outputs[0].state.clone();
    host.motion_prepare("motion-lean", 0.1, vec![turn], BUDGET)
        .unwrap();
    let posed = host
        .pose_finalize(
            "motion-lean",
            0.1,
            vec![ActorPost {
                actor: 0x14,
                vanilla_pose: Some(vec![BonePose::IDENTITY; 5]),
                bone_count: 5,
                ..Default::default()
            }],
            BUDGET,
        )
        .unwrap();
    assert!(posed.refused.is_empty(), "{:?}", posed.refused);
    let bones: Vec<u32> = posed.poses[0].bones.iter().map(|(i, _)| *i).collect();
    assert_eq!(bones, [2, 3], "only the spine bones");
    assert!(
        posed.poses[0].bones[0].1.rot[0].abs() > 1e-4,
        "the spine leans"
    );
}

#[test]
fn rigs_are_created_from_gameplay_and_driven_from_the_motion_tier() {
    use crate::phase4a::{BodyMode, MotorTarget, RigCommand};
    let tmp = tempdir().unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-rig", "0.4", ALL_PERMS);
    let (mut host, rec, _fixture) = load(tmp.path(), &pkg);
    let commands = rec.commands();
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Phase4aCommand::CreateRig { actor: 0x14, .. })),
        "{commands:?}"
    );
    let prepared = host
        .motion_prepare("m1-rig", 0.5, vec![frame(0x14, [0.0; 3])], BUDGET)
        .unwrap();
    assert_eq!(
        prepared.rig,
        [
            RigCommand::SetModes {
                actor: 0x14,
                modes: vec![(1, BodyMode::Powered)]
            },
            RigCommand::SetTargets {
                actor: 0x14,
                targets: vec![MotorTarget {
                    body: 1,
                    rot: [0.0, 0.0, 0.0, 1.0],
                    stiffness: 100.0,
                    damping: 10.0,
                    max_torque: 50.0
                }]
            },
            RigCommand::Impulse {
                actor: 0x14,
                body: 0,
                point: [10.0, 20.0, 30.0],
                impulse: [0.0, 0.0, 10.0]
            },
        ],
        "the zero rotation is refused"
    );
    // A component importing physical-rig without physics.rig does not load.
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let pkg = write_m1_package(
        tmp.path(),
        "m1-norig",
        "0.4",
        r#""anim.pose", "anim.movement", "anim.assets", "game.read""#,
    );
    let err = host
        .load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap_err();
    assert!(format!("{err:#}").contains("physics.rig"), "{err:#}");
}

#[test]
fn a_capture_replays_on_a_fresh_instance_without_a_game() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-replay", "0.4", ALL_PERMS);
    // The file the fixture reads at init, as the test host gives it.
    std::fs::create_dir_all(pkg.folder().join("data")).unwrap();
    std::fs::write(pkg.folder().join("data/clip.bin"), [7u8; 42]).unwrap();
    let (mut host, _rec, _fixture) = load(tmp.path(), &pkg);
    assert!(host.start_motion_capture());
    let first = host
        .motion_prepare(
            "m1-replay",
            0.5,
            vec![frame(0x14, [100.0, 0.0, -4.0])],
            BUDGET,
        )
        .unwrap();
    let mut next = frame(0x14, [0.0; 3]);
    next.state = first.outputs[0].state.clone();
    host.motion_prepare("m1-replay", 0.5, vec![next], BUDGET)
        .unwrap();
    host.pose_finalize(
        "m1-replay",
        0.5,
        vec![ActorPost {
            actor: 0x14,
            vanilla_pose: Some(vec![BonePose::IDENTITY; 3]),
            bone_count: 3,
            ..Default::default()
        }],
        BUDGET,
    )
    .unwrap();
    let capture = host.finish_motion_capture().unwrap();
    assert!(!host.motion_capturing());
    assert_eq!(capture.calls.len(), 3);
    assert!(capture.calls[0].answers.is_empty(), "the fixture asks the host nothing while preparing");
    let capture = crate::motion_capture::Capture::from_bytes(&capture.to_bytes().unwrap()).unwrap();

    let replay = |capture: &crate::motion_capture::Capture| {
        let mut fresh = Host::new(None, 7, Duration::ZERO).unwrap();
        fresh
            .set_phase4a_host(Arc::new(crate::motion_capture::PackageFiles {
                root: pkg.folder().to_owned(),
                cache: Some(crate::mod_cache::ModCache::new(tmp.path().join("cache"))),
            }))
            .unwrap();
        fresh.load_package(&pkg, tmp.path()).unwrap();
        fresh.replay_motion(capture, BUDGET)
    };
    let report = replay(&capture);
    assert!(report.reproduced(), "{report:?}");
    assert_eq!((report.missed_answers, report.unused_answers), (0, 0));

    // A different input (the actor off the ground) changes its result.
    let mut changed = capture.clone();
    let crate::motion_capture::CallInput::Prepare(frames) = &mut changed.calls[0].input else {
        panic!("the first call is a prepare");
    };
    frames[0].ground.grounded = false;
    let report = replay(&changed);
    assert_eq!(report.differed, vec![0], "{report:?}");
    assert!(!report.reproduced());
}

#[test]
fn a_mod_keeps_its_cache_files_through_the_host() {
    let tmp = tempdir().unwrap();
    let pkg = write_m1_package(tmp.path(), "m1-cache", "0.4", ALL_PERMS);
    let (_host, rec, _fixture) = load(tmp.path(), &pkg);
    let cache = rec.cache.lock().unwrap().clone();
    assert_eq!(
        cache.get(&("m1-cache".to_owned(), "m1-index.bin".to_owned())),
        Some(&vec![7u8; 4]),
        "written at its first load; a name with a path is refused (else init fails)"
    );
    assert_eq!(cache.len(), 1);
}

#[test]
fn motion_workers_split_a_call_and_match_one_instance() {
    let tmp = tempdir().unwrap();
    let frames = || {
        (0..7u32)
            .map(|i| frame(0x20 + i, [10.0 * i as f32, 1.0, -4.0]))
            .collect::<Vec<_>>()
    };
    let run = |id: &str, workers: usize| {
        let pkg = write_m1_package(tmp.path(), id, "0.4", ALL_PERMS);
        let toml = pkg.folder().join("codemod.toml");
        let mut text = std::fs::read_to_string(&toml).unwrap();
        text.push_str("\n[limits]\nmotion-workers = 3\n");
        std::fs::write(&toml, text).unwrap();
        let pkg = Package::open(pkg.folder()).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        let rec = Arc::new(RecordingPhase4aHost::default());
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.set_motion_workers(workers);
        host.set_phase4a_host(Arc::clone(&rec) as Arc<dyn Phase4aHost>)
            .unwrap();
        host.load_package_in_game(&pkg, tmp.path(), None, &mut game)
            .unwrap();
        let instances = host.motion_instances(id);
        let out = host.motion_prepare(id, 0.5, frames(), BUDGET).unwrap();
        let posts = (0..7u32)
            .map(|i| ActorPost {
                actor: 0x20 + i,
                vanilla_pose: Some(vec![BonePose::IDENTITY; 3]),
                bone_count: 3,
                ..Default::default()
            })
            .collect();
        let pose = host.pose_finalize(id, 0.5, posts, BUDGET).unwrap();
        (
            instances,
            format!("{:?}", out.outputs),
            format!("{:?}", pose.poses),
        )
    };
    let one = run("m1-single", 1);
    let split = run("m1-split", 3);
    assert_eq!(
        (one.0, split.0),
        (1, 3),
        "the engine's cap and the mod's limit"
    );
    assert_eq!(
        one.1, split.1,
        "motion results in actor order, as one instance gives them"
    );
    assert_eq!(one.2, split.2, "poses in actor order");
}
