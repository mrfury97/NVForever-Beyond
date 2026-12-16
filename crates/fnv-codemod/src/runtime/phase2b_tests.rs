//! Code-mod API 0.2 Phase 2B 2-way parity tests (`Rust == Luau`):
//! `physics-movement`, `input-camera`, `animations`, `spatial-query`, `events-v02`,
//! permission denials, validation upper bounds, clear-then-re-set order,
//! rollback on trap, `in_shutdown` guard, finished-handle reclamation, and full retirement.
use super::{gameplay_tests::WorldFixture, tests::host, *};
use crate::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use crate::phase2b::{
    EventV02, GroundInfo, LedgeHit, Phase2bAction, Phase2bCommand, RayHit, RecordingPhase2bHost,
    SweepHit,
};
use fnv_game::functions::Ctx;
use fnv_sim::FormId;
use std::fs;
use std::path::Path;
use std::sync::Arc;

const P2B_WASM: &[u8] = include_bytes!("../../tests/fixtures/rust-sdk-v02-p2b/p2b_fixture.wasm");
const P2B_LUAU: &str = include_str!("../../tests/fixtures/rust-sdk-v02-p2b/p2b.luau");
const ID: &str = "p2b-parity";

#[derive(Clone, Copy, Debug)]
enum Guest {
    Rust,
    Luau,
}

fn p2b_package(dir: &Path, guest: Guest, permissions: &str) -> Package {
    let runtime = match guest {
        Guest::Rust => {
            fs::write(dir.join("mod.wasm"), P2B_WASM).unwrap();
            "component = \"mod.wasm\"".to_owned()
        }
        Guest::Luau => {
            fs::write(dir.join("main.luau"), P2B_LUAU).unwrap();
            "runtime = \"luau\"\nscripts = [\"main.luau\"]".to_owned()
        }
    };
    fs::write(
        dir.join("codemod.toml"),
        format!(
            r#"id = "{ID}"
name = "Phase 2B parity"
version = "1.0.0"
api = "0.2"
{runtime}
authors = ["Test"]
license = "MIT"
description = "Phase 2B 2-way parity fixture"
permissions = [{permissions}]
function-prefix = "P2b_"
"#
        ),
    )
    .unwrap();
    Package::open(dir).unwrap()
}

fn ctx() -> Ctx {
    Ctx {
        unit: "p2b parity".into(),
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
    "\"script.functions\", \"save\", \"game.read\", \"events\", \"physics.write\", \"input.bind\", \"anim.play\""
}

fn seed_recording_host() -> Arc<RecordingPhase2bHost> {
    let p2b = Arc::new(RecordingPhase2bHost::default());
    p2b.set_velocity_fixture([10.0, 20.0, 30.0]);
    p2b.set_sweep_hit(Some(SweepHit {
        point: [0.0, 120.0, 64.0],
        normal: [0.0, -1.0, 0.0],
        distance: 120.0,
        hit_ref: Some(0x999),
        material: Some("Stone".into()),
    }));
    p2b.set_ledge_hit(Some(LedgeHit {
        target_point: [0.0, 48.0, 96.0],
        surface_normal: [0.0, 0.0, 1.0],
        ledge_height: 96.0,
    }));
    p2b.set_ground_info(GroundInfo {
        grounded: true,
        slope_angle_deg: 5.0,
        ground_distance: 0.0,
        surface_material: Some("Dirt".into()),
        wall_contact_normal: None,
    });
    p2b.set_radial_count(3);
    p2b.set_input_flags(true, true, false);
    p2b.set_axes(0.0, 0.5, 0.0, 0.0);
    p2b.set_actors_in_radius(vec![0x14, 0x100]);
    p2b.set_refs_in_radius(vec![0x200]);
    p2b.set_navmesh_path(vec![[0.0, 0.0, 0.0], [50.0, 0.0, 0.0], [100.0, 0.0, 0.0]]);
    p2b.set_terrain_height(Some(42.0));
    p2b.set_biome(Some("Goodsprings".into()));
    p2b.set_ray_hit(Some(RayHit {
        point: [0.0, 300.0, 300.0],
        normal: [0.0, -1.0, 0.0],
        distance: 360.0,
        hit_ref: Some(0x777),
        material: Some("Wood".into()),
    }));
    p2b
}

fn run_scenario(guest: Guest) -> (Vec<String>, Vec<Phase2bAction>, Vec<u8>, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let package = p2b_package(dir.path(), guest, full_permissions());
    let world = WorldFixture::combat();
    let mut game = world.game();

    let p2b = seed_recording_host();
    let mut h = host();
    h.set_phase2b_host(Arc::clone(&p2b) as Arc<dyn crate::phase2b::Phase2bHost>)
        .unwrap();
    h.load_package_in_game(&package, dir.path(), None, &mut game)
        .unwrap_or_else(|e| panic!("{guest:?} load failed: {e:#}"));

    let mut out = Vec::new();
    for func in ["P2b_RunAll", "P2b_BadInputs"] {
        let val = h
            .call_function(&mut game, func, &ctx(), Vec::new())
            .unwrap_or_else(|e| panic!("{guest:?} {func}: {e:#}"));
        let XVal::Str(text) = val else {
            panic!("{guest:?} {func}: expected string, got {val:?}");
        };
        out.push(text);
    }

    // Deliver a Phase 2B `events-v02` Jump event and verify guest receives it!
    p2b.push_event(EventV02::Jump {
        actor: 0x14,
        feet: [1.0, 2.0, 77.0],
    });
    h.drain_phase2b_events(Some(&mut game));
    let ev_val = h.snapshot()[ID].storage["event_v02"].clone();

    // Test ClearAndReset chronological order + handle releases
    let val = h
        .call_function(&mut game, "P2b_ClearAndReset", &ctx(), Vec::new())
        .unwrap();
    let XVal::Str(text) = val else {
        panic!("{guest:?} clear");
    };
    out.push(text);

    // Hot-reload retirement
    h.reload_in_game(&package, &mut game).unwrap();

    // Generation 2: populate and trap mid-call to verify rollback
    let val = h
        .call_function(&mut game, "P2b_RunAll", &ctx(), Vec::new())
        .unwrap();
    let XVal::Str(text) = val else {
        panic!("{guest:?} trap seed");
    };
    out.push(text);
    let trapped = h.call_function(&mut game, "P2b_TrapAfterAlloc", &ctx(), Vec::new());
    assert!(trapped.is_err(), "{guest:?} expected trap");
    assert!(!h.gameplay_active(ID));
    out.push("trap:true".into());

    // Reload generation 3, allocate, then unload explicitly (on_shutdown guard + retirement)
    h.reload_in_game(&package, &mut game).unwrap();
    let _ = h
        .call_function(&mut game, "P2b_RunAll", &ctx(), Vec::new())
        .unwrap();
    assert!(h.unload_in_game(ID, &mut game).unwrap());
    assert!(!h.gameplay_active(ID));
    assert!(h.with_scope(|s| s.handles().is_empty() && s.layers().is_empty()));

    let shutdown_guard = h.snapshot()[ID].storage["shutdown_guard"].clone();
    let actions = p2b.take_actions();
    (out, actions, ev_val, shutdown_guard)
}

#[test]
fn phase2b_two_way_rust_luau_parity() {
    let (rust_out, rust_actions, rust_ev, rust_guard) = run_scenario(Guest::Rust);
    let (luau_out, luau_actions, luau_ev, luau_guard) = run_scenario(Guest::Luau);

    assert_eq!(rust_out, luau_out, "Rust vs Luau outputs diverged");
    assert_eq!(rust_actions, luau_actions, "Rust vs Luau actions diverged");
    assert_eq!(rust_ev, b"jump:20:77");
    assert_eq!(rust_ev, luau_ev);
    assert_eq!(rust_guard, b"err:wrong-stage");
    assert_eq!(rust_guard, luau_guard);

    // Verify all 7 bad-input probes returned invalid-arg
    assert_eq!(
        rust_out[1],
        "err:invalid-arg|err:invalid-arg|err:invalid-arg|err:invalid-arg|err:invalid-arg|err:invalid-arg|err:invalid-arg"
    );

    // Verify TrapAfterAlloc rolled back: trap-cam NEVER appeared in committed actions!
    assert!(
        !rust_actions.iter().any(|a| matches!(
            a,
            Phase2bAction::Command(Phase2bCommand::SetCameraLayer { spec, .. })
                if spec.name.as_str() == "trap-cam"
        )),
        "rolled-back trap-cam must never be committed"
    );

    // Verify ClearCameraLayer("swing") immediately precedes SetCameraLayer("swing", fov_offset=6.0)
    let clear_pos = rust_actions
        .iter()
        .position(|a| {
            matches!(
                a,
                Phase2bAction::Command(Phase2bCommand::ClearCameraLayer { name, .. })
                    if name.as_str() == "swing"
            )
        })
        .expect("ClearCameraLayer('swing') recorded");
    assert!(
        matches!(
            &rust_actions[clear_pos + 1],
            Phase2bAction::Command(Phase2bCommand::SetCameraLayer { spec, patch, .. })
                if spec.name.as_str() == "swing" && patch.fov_offset == Some(6.0)
        ),
        "ClearCameraLayer must precede SetCameraLayer in exact chronological order"
    );

    // Verify ReleaseGrab precedes its HandlesReleased so throw_impulse is never dropped.
    let (rel_pos, rel_tok) = rust_actions
        .iter()
        .enumerate()
        .find_map(|(i, a)| match a {
            Phase2bAction::Command(Phase2bCommand::ReleaseGrab {
                token,
                throw_impulse: Some(imp),
                ..
            }) if (imp[1] - 300.0).abs() < 1e-4 && (imp[2] - 100.0).abs() < 1e-4 => Some((i, *token)),
            _ => None,
        })
        .expect("ReleaseGrab with throw_impulse recorded");
    assert!(
        matches!(
            &rust_actions[rel_pos + 1],
            Phase2bAction::Scope(crate::ScopeEvent::HandlesReleased { released, .. })
                if released.iter().any(|(t, _)| *t == rel_tok)
        ),
        "ReleaseGrab must immediately precede its HandlesReleased event"
    );

    // Verify StopAnim precedes its HandlesReleased so blend_out > 0 is never dropped.
    let (stop_pos, stop_tok) = rust_actions
        .iter()
        .enumerate()
        .find_map(|(i, a)| match a {
            Phase2bAction::Command(Phase2bCommand::StopAnim {
                token, blend_out, ..
            }) if (*blend_out - 0.25).abs() < 1e-4 => Some((i, *token)),
            _ => None,
        })
        .expect("StopAnim with blend_out recorded");
    assert!(
        matches!(
            &rust_actions[stop_pos + 1],
            Phase2bAction::Scope(crate::ScopeEvent::HandlesReleased { released, .. })
                if released.iter().any(|(t, _)| *t == stop_tok)
        ),
        "StopAnim must immediately precede its HandlesReleased event"
    );
}

#[test]
fn phase2b_permission_denials_in_luau() {
    let dir = tempfile::tempdir().unwrap();
    let package = p2b_package(dir.path(), Guest::Luau, "\"script.functions\", \"save\"");
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&package, dir.path(), None, &mut game)
        .unwrap();
    for which in ["physics", "input", "anim", "spatial", "events"] {
        let val = h
            .call_function(&mut game, "P2b_ProbePerm", &ctx(), vec![XVal::Str(which.into())])
            .unwrap();
        assert_eq!(
            val,
            XVal::Str("err:denied".into()),
            "Luau expected denied for {which}"
        );
    }
}

#[test]
fn phase2b_finished_handle_reclamation_frees_quota() {
    let dir = tempfile::tempdir().unwrap();
    let package = p2b_package(dir.path(), Guest::Luau, full_permissions());
    let world = WorldFixture::combat();
    let mut game = world.game();
    let p2b = seed_recording_host();
    let mut h = host();
    h.set_phase2b_host(Arc::clone(&p2b) as Arc<dyn crate::phase2b::Phase2bHost>)
        .unwrap();
    h.load_package_in_game(&package, dir.path(), None, &mut game)
        .unwrap();
    let _ = h
        .call_function(&mut game, "P2b_RunAll", &ctx(), Vec::new())
        .unwrap();

    let before = h.with_scope(|s| s.handles().len());
    assert!(before >= 5, "expected minted Phase 2B handles, got {before}");

    // Extract one minted handle token and report it finished from the engine adapter.
    let (owner, token) = p2b
        .commands()
        .into_iter()
        .find_map(|c| match c {
            Phase2bCommand::PlayAnim { owner, token, .. } => Some((owner, token)),
            _ => None,
        })
        .expect("PlayAnim command");
    assert_eq!(
        owner,
        OwnerScope::new(
            SessionEpoch::FIRST,
            ID,
            InstanceGeneration(1),
            TierKind::Gameplay
        )
    );
    p2b.push_finished_handle(owner, token);
    let reclaimed = h.drain_finished_phase2a_handles();
    assert_eq!(reclaimed, 1);
    assert_eq!(h.with_scope(|s| s.handles().len()), before - 1);
}
