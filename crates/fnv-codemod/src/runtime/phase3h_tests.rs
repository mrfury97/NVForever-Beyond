//! API 0.3 Pillar 8 (Phase 3H) runtime verification:
//! 2-way `Rust == Luau` parity for `world-sim` (`world.sim`),
//! `api = "0.1"` / `api = "0.2"` non-leak in Luau, capability gating,
//! `events_v03_mask` `sim-agent-*` routing & cross-mod owner isolation,
//! quotas (`<= 64` sim agents/mod, `<= 32` reverb zones/mod), same-tick unregister+re-register,
//! prefix-scoped clear, trap rollback, `OwnerRetired`/`RetireReason::Restore` cleanup,
//! and strict Luau type & NaN checks.

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase3h::{
    ActiveReverbInfo, Phase3hAction, Phase3hCommand, Phase3hHost, ReverbPreset, SimAgentEvent,
    SimAgentEventKind, SimAgentKind, SimAgentSnapshot, SimAgentState,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::tempdir;

#[derive(Default)]
struct RecordingPhase3hHost {
    actions: Mutex<Vec<Phase3hAction>>,
    agents: Mutex<BTreeMap<(OwnerScope, HandleToken), SimAgentSnapshot>>,
    active_reverb: Mutex<Option<ActiveReverbInfo>>,
    events: Mutex<Vec<SimAgentEvent>>,
    finished: Mutex<Vec<(OwnerScope, HandleToken)>>,
}

impl RecordingPhase3hHost {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn commands(&self) -> Vec<Phase3hCommand> {
        self.actions
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                Phase3hAction::Command { command, .. } => Some(command.clone()),
                Phase3hAction::Scope(_) => None,
            })
            .collect()
    }

    fn snapshot(&self) -> Vec<Phase3hAction> {
        self.actions.lock().unwrap().clone()
    }

    fn push_event(&self, ev: SimAgentEvent) {
        self.events.lock().unwrap().push(ev);
    }

    fn set_active_reverb(&self, info: Option<ActiveReverbInfo>) {
        *self.active_reverb.lock().unwrap() = info;
    }

    fn finish_handle(&self, owner: OwnerScope, token: HandleToken) {
        self.agents.lock().unwrap().remove(&(owner.clone(), token));
        self.finished.lock().unwrap().push((owner, token));
    }
}

impl Phase3hHost for RecordingPhase3hHost {
    fn apply_actions(&self, actions: &[Phase3hAction]) {
        self.actions.lock().unwrap().extend_from_slice(actions);
        let mut agents = self.agents.lock().unwrap();
        for action in actions {
            match action {
                Phase3hAction::Command { owner, command } => match command {
                    Phase3hCommand::RegisterSimAgent { token, spec } => {
                        agents.insert(
                            (owner.clone(), *token),
                            SimAgentSnapshot {
                                token: *token,
                                agent_key: spec.agent_key.clone(),
                                kind: spec.kind,
                                state: SimAgentState::VirtualOffscreen,
                                world_id: spec.world_id,
                                pos: spec.pos,
                                yaw: 0.0,
                                waypoint_index: 0,
                                materialized_ref: None,
                                payload: spec.payload.clone(),
                            },
                        );
                    }
                    Phase3hCommand::UpdateSimAgent {
                        token,
                        pos,
                        payload,
                        ..
                    } => {
                        if let Some(a) = agents.get_mut(&(owner.clone(), *token)) {
                            if let Some(p) = pos {
                                a.pos = *p;
                            }
                            if let Some(pl) = payload {
                                a.payload = pl.clone();
                            }
                        }
                    }
                    Phase3hCommand::UnregisterSimAgent { token } => {
                        agents.remove(&(owner.clone(), *token));
                    }
                    Phase3hCommand::SetReverbZone { .. }
                    | Phase3hCommand::ClearReverbZone { .. }
                    | Phase3hCommand::ClearAllReverbZones
                    | Phase3hCommand::SetListenerOverride { .. } => {}
                },
                Phase3hAction::Scope(ScopeEvent::OwnerRetired { owner, .. }) => {
                    agents.retain(|(o, _), _| o != owner);
                }
                Phase3hAction::Scope(_) => {}
            }
        }
    }

    fn get_sim_agent(&self, owner: &OwnerScope, token: HandleToken) -> Option<SimAgentSnapshot> {
        self.agents
            .lock()
            .unwrap()
            .get(&(owner.clone(), token))
            .cloned()
    }

    fn list_sim_agents(&self, owner: &OwnerScope) -> Vec<SimAgentSnapshot> {
        let mut out: Vec<SimAgentSnapshot> = self
            .agents
            .lock()
            .unwrap()
            .iter()
            .filter(|((o, _), _)| o == owner)
            .map(|(_, s)| s.clone())
            .collect();
        out.sort_by(|a, b| a.agent_key.cmp(&b.agent_key).then(a.token.cmp(&b.token)));
        out
    }

    fn get_active_reverb_zone(&self) -> Option<ActiveReverbInfo> {
        self.active_reverb.lock().unwrap().clone()
    }

    fn drain_events(&self) -> Vec<SimAgentEvent> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut *self.finished.lock().unwrap())
    }
}

#[derive(Clone, Copy)]
enum GuestKind {
    Rust,
    Luau,
}

fn write_p8_package(
    dir: &std::path::Path,
    id: &str,
    api: &str,
    perms: &str,
    kind: GuestKind,
    inline_source: Option<&str>,
) -> Package {
    let mod_dir = dir.join("CodeMods").join(id);
    std::fs::create_dir_all(&mod_dir).unwrap();
    let entry_line = match kind {
        GuestKind::Rust => {
            let fixture_wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/rust-sdk-v03-p8/p8_fixture.wasm");
            let wasm = std::fs::read(&fixture_wasm).expect("p8_fixture.wasm must be built");
            std::fs::write(mod_dir.join("mod.wasm"), wasm).unwrap();
            r#"component = "mod.wasm""#
        }
        GuestKind::Luau => {
            std::fs::write(mod_dir.join("mod.luau"), inline_source.unwrap()).unwrap();
            "runtime = \"luau\"\nscripts = [\"mod.luau\"]"
        }
    };
    let manifest = format!(
        r#"
id = "{id}"
name = "P8 {id}"
version = "0.3.0"
api = "{api}"
{entry_line}
authors = ["Test"]
license = "MIT"
description = "Phase 3H world-sim test"
permissions = [{perms}]
function-prefix = "P8_"
"#
    );
    std::fs::write(mod_dir.join("codemod.toml"), manifest).unwrap();
    Package::open(&mod_dir).unwrap()
}

fn host_with_recorder(rec: Arc<RecordingPhase3hHost>) -> Host {
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_phase3h_host(rec as Arc<dyn Phase3hHost>).unwrap();
    host
}

#[test]
fn two_way_parity_rust_luau_world_sim() {
    let luau_script = r#"
function on_init()
    events_v03.subscribe("sim-agent-tick")
    events_v03.subscribe("sim-agent-materialized")
    events_v03.subscribe("sim-agent-dematerialized")
    local h = assert(world_sim.register_sim_agent({
        agent_key = "merchant-convoy",
        kind = "caravan",
        world_id = 0x000DA726,
        pos = { x = -71680.0, y = 2400.0, z = 8370.0 },
        route = {
            { x = -71680.0, y = 2600.0, z = 8370.0 },
            { x = -71680.0, y = 2200.0, z = 8370.0 },
        },
        speed = 80.0,
        stream_in_radius = 1024.0,
        stream_out_radius = 1536.0,
        tick_interval_secs = 0.5,
        faction_id = 0x00100001,
        payload = "cargo=medkits",
    }))
    assert(world_sim.update_sim_agent(h, {
        pos = { x = -71675.0, y = 2420.0, z = 8370.0 },
        speed = 95.0,
        payload = "cargo=water",
    }))
    local snap = assert(world_sim.get_sim_agent(h))
    assert(snap.agent_key == "merchant-convoy")
    assert(snap.payload == "cargo=water")
    local list = world_sim.list_sim_agents()
    assert(#list == 1 and list[1].agent_key == "merchant-convoy")
    assert(world_sim.set_reverb_zone("canyon_basin", {
        world_id = 0x000DA726,
        center = { x = -71680.0, y = 2048.0, z = 8400.0 },
        half_extents = { x = 1200.0, y = 1200.0, z = 512.0 },
        shape = "box",
        preset = "canyon",
        wet_scale = 1.25,
        occlusion_boost = 0.3,
        priority = 10,
        fade_distance = 256.0,
    }))
    local active = world_sim.get_active_reverb_zone()
    assert(active and active.preset == "canyon")
    assert(world_sim.clear_reverb_zone("canyon_basin"))
    assert(world_sim.clear_all_reverb_zones())
    assert(world_sim.unregister_sim_agent(h))
end
"#;

    let run_one = |kind: GuestKind, script: Option<&str>| -> Vec<Phase3hCommand> {
        let dir = tempdir().unwrap();
        let pkg = write_p8_package(
            dir.path(),
            "p8-parity",
            "0.3",
            r#""world.sim", "events""#,
            kind,
            script,
        );
        let rec = RecordingPhase3hHost::new();
        rec.set_active_reverb(Some(ActiveReverbInfo {
            mod_id: "p8-parity".into(),
            layer: "canyon_basin".into(),
            preset: ReverbPreset::Canyon,
            wet_scale: 1.25,
            occlusion_boost: 0.3,
            blend_factor: 1.0,
        }));
        let mut host = host_with_recorder(Arc::clone(&rec));
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        rec.commands()
    };

    let rust_cmds = run_one(GuestKind::Rust, None);
    let luau_cmds = run_one(GuestKind::Luau, Some(luau_script));

    assert_eq!(rust_cmds.len(), 6);
    assert_eq!(rust_cmds, luau_cmds, "Rust == Luau parity mismatch");
}

#[test]
fn api_01_and_02_never_leak_world_sim_in_luau() {
    for api in ["0.1", "0.2"] {
        let dir = tempdir().unwrap();
        let luau_pkg = write_p8_package(
            dir.path(),
            &format!("no-leak-luau-{}", api.replace('.', "")),
            api,
            "",
            GuestKind::Luau,
            Some("function on_init() assert(world_sim == nil, 'world_sim leaked to old api') end"),
        );
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        let fixture = WorldFixture::new();
        let mut game = fixture.game();
        host.load_package_in_game(&luau_pkg, dir.path(), None, &mut game)
            .unwrap();
    }
}

#[test]
fn capability_gating_denies_world_sim_without_permission() {
    let dir = tempdir().unwrap();
    let pkg = write_p8_package(
        dir.path(),
        "no-perm",
        "0.3",
        "",
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    local h, err = world_sim.register_sim_agent({
        agent_key = "blocked",
        kind = "caravan",
        pos = { x = 0, y = 0, z = 0 },
    })
    assert(h == nil and err and err.code == "denied", "expected denied for register_sim_agent")
    local ok, err2 = world_sim.set_reverb_zone("z1", {
        center = { x = 0, y = 0, z = 0 },
        half_extents = { x = 64, y = 64, z = 64 },
        preset = "cave",
    })
    assert(ok == nil and err2 and err2.code == "denied", "expected denied for set_reverb_zone")
end
"#,
        ),
    );
    let rec = RecordingPhase3hHost::new();
    let mut host = host_with_recorder(Arc::clone(&rec));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(rec.commands().is_empty());
}

#[test]
fn events_v03_sim_agent_routing_and_owner_isolation() {
    let dir = tempdir().unwrap();
    let script_a = r#"
function on_init()
    events_v03.subscribe("sim-agent-tick")
    events_v03.subscribe("sim-agent-materialized")
    local h = assert(world_sim.register_sim_agent({
        agent_key = "a1",
        kind = "caravan",
        pos = { x = 0, y = 0, z = 0 },
    }))
end
function on_event_v03(ev)
    if ev.kind == "sim-agent-materialized" and ev.agent_key == "a1" then
        assert(world_sim.update_sim_agent(ev.handle, { payload = "mat-ok" }))
    end
end
"#;
    let script_b = r#"
function on_init()
    events_v03.subscribe("sim-agent-tick")
    events_v03.subscribe("sim-agent-materialized")
end
function on_event_v03(ev)
    if ev.kind == "sim-agent-materialized" or ev.kind == "sim-agent-tick" then
        error("cross-mod sim-agent event leaked to mod-b!")
    end
end
"#;
    let pkg_a = write_p8_package(
        dir.path(),
        "mod-a",
        "0.3",
        r#""world.sim", "events""#,
        GuestKind::Luau,
        Some(script_a),
    );
    let pkg_b = write_p8_package(
        dir.path(),
        "mod-b",
        "0.3",
        r#""world.sim", "events""#,
        GuestKind::Luau,
        Some(script_b),
    );
    let rec = RecordingPhase3hHost::new();
    let mut host = host_with_recorder(Arc::clone(&rec));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg_a, dir.path(), None, &mut game)
        .unwrap();
    host.load_package_in_game(&pkg_b, dir.path(), None, &mut game)
        .unwrap();

    let token = match &rec.commands()[0] {
        Phase3hCommand::RegisterSimAgent { token, .. } => *token,
        other => panic!("expected RegisterSimAgent, got {other:?}"),
    };
    rec.push_event(SimAgentEvent {
        target_mod_id: "mod-a".into(),
        event_kind: SimAgentEventKind::Materialized,
        token,
        agent_key: "a1".into(),
        kind: SimAgentKind::Caravan,
        state: SimAgentState::MaterializedOnline,
        pos: [10.0, 20.0, 30.0],
        yaw: 0.5,
        waypoint_index: 1,
        materialized_ref: None,
        payload: vec![],
    });
    host.drain_phase3h_events(Some(&mut game));
    assert!(rec.commands().iter().any(|c| matches!(
        c,
        Phase3hCommand::UpdateSimAgent { payload: Some(p), .. } if p == b"mat-ok"
    )));
}

#[test]
fn quotas_same_tick_reregister_and_idempotent_reverb_updates() {
    let dir = tempdir().unwrap();
    let script = r#"
function on_init()
    -- Same-tick register -> unregister -> re-register with identical agent_key works!
    local tmp = assert(world_sim.register_sim_agent({
        agent_key = "reuse-key",
        kind = "squad",
        pos = { x = 0, y = 0, z = 0 },
    }))
    assert(world_sim.unregister_sim_agent(tmp))
    local reused = assert(world_sim.register_sim_agent({
        agent_key = "reuse-key",
        kind = "squad",
        pos = { x = 10, y = 0, z = 0 },
    }))
    -- Duplicate live key is rejected.
    local dup, dup_err = world_sim.register_sim_agent({
        agent_key = "reuse-key",
        kind = "squad",
        pos = { x = 20, y = 0, z = 0 },
    })
    assert(dup == nil and dup_err ~= nil, "expected duplicate key rejection")

    -- Fill up to 64 agents total (1 already registered + 63 more).
    for i = 2, 64 do
        assert(world_sim.register_sim_agent({
            agent_key = "agent-" .. tostring(i),
            kind = "caravan",
            pos = { x = i * 10, y = 0, z = 0 },
        }))
    end
    local over, over_err = world_sim.register_sim_agent({
        agent_key = "agent-65",
        kind = "caravan",
        pos = { x = 650, y = 0, z = 0 },
    })
    assert(over == nil and over_err ~= nil, "65th agent must fail quota")

    -- Fill up to 32 reverb zones; updating an existing layer is idempotent.
    for i = 1, 32 do
        assert(world_sim.set_reverb_zone("zone_" .. tostring(i), {
            center = { x = 0, y = 0, z = 0 },
            half_extents = { x = 128, y = 128, z = 128 },
            preset = "cave",
        }))
    end
    assert(world_sim.set_reverb_zone("zone_1", {
        center = { x = 10, y = 0, z = 0 },
        half_extents = { x = 128, y = 128, z = 128 },
        preset = "hangar",
    }))
    local z33, z33_err = world_sim.set_reverb_zone("zone_33", {
        center = { x = 0, y = 0, z = 0 },
        half_extents = { x = 128, y = 128, z = 128 },
        preset = "cave",
    })
    assert(z33 == nil and z33_err ~= nil, "33rd reverb zone must fail quota")
end
"#;
    let pkg = write_p8_package(
        dir.path(),
        "quota-mod",
        "0.3",
        r#""world.sim""#,
        GuestKind::Luau,
        Some(script),
    );
    let rec = RecordingPhase3hHost::new();
    let mut host = host_with_recorder(Arc::clone(&rec));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert_eq!(rec.agents.lock().unwrap().len(), 64);
}

#[test]
fn trap_rollback_and_owner_retired_restore_cleanup() {
    let dir = tempdir().unwrap();
    let trap_pkg = write_p8_package(
        dir.path(),
        "trap-mod",
        "0.3",
        r#""world.sim""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    assert(world_sim.register_sim_agent({
        agent_key = "rolled-back",
        kind = "caravan",
        pos = { x = 0, y = 0, z = 0 },
    }))
    assert(world_sim.set_reverb_zone("rolled_back_zone", {
        center = { x = 0, y = 0, z = 0 },
        half_extents = { x = 100, y = 100, z = 100 },
        preset = "cave",
    }))
    error("deliberate trap")
end
"#,
        ),
    );
    let rec = RecordingPhase3hHost::new();
    let mut host = host_with_recorder(Arc::clone(&rec));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let _ = host.load_package_in_game(&trap_pkg, dir.path(), None, &mut game);
    assert!(
        rec.commands().is_empty(),
        "trapped turn must roll back staged world-sim commands"
    );

    // Now test clean OwnerRetired on restore()
    let live_pkg = write_p8_package(
        dir.path(),
        "live-mod",
        "0.3",
        r#""world.sim""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    assert(world_sim.register_sim_agent({
        agent_key = "live-agent",
        kind = "vehicle",
        pos = { x = 1, y = 2, z = 3 },
    }))
    assert(world_sim.set_reverb_zone("live_zone", {
        center = { x = 0, y = 0, z = 0 },
        half_extents = { x = 100, y = 100, z = 100 },
        preset = "metal-vault",
    }))
end
"#,
        ),
    );
    host.load_package_in_game(&live_pkg, dir.path(), None, &mut game)
        .unwrap();
    assert_eq!(rec.agents.lock().unwrap().len(), 1);
    host.restore(Default::default()).unwrap();
    assert!(rec.agents.lock().unwrap().is_empty());
    assert!(rec.snapshot().iter().any(|a| matches!(
        a,
        Phase3hAction::Scope(ScopeEvent::OwnerRetired {
            reason: RetireReason::Restore,
            ..
        })
    )));
}

#[test]
fn strict_luau_validation_rejects_nan_and_bad_hysteresis() {
    let dir = tempdir().unwrap();
    let luau_pkg = write_p8_package(
        dir.path(),
        "strict-luau",
        "0.3",
        r#""world.sim""#,
        GuestKind::Luau,
        Some(
            r#"
function on_init()
    local ok_nan = pcall(function()
        world_sim.register_sim_agent({
            agent_key = "bad",
            kind = "caravan",
            pos = { x = 0/0, y = 0, z = 0 },
        })
    end)
    assert(not ok_nan, "NaN pos must be rejected in Luau")

    -- Hysteresis violation: stream_out_radius < stream_in_radius + 128
    local h, err = world_sim.register_sim_agent({
        agent_key = "bad-hyst",
        kind = "caravan",
        pos = { x = 0, y = 0, z = 0 },
        stream_in_radius = 500.0,
        stream_out_radius = 550.0,
    })
    assert(h == nil and err and err.code == "invalid-arg", "bad hysteresis must fail")
end
"#,
        ),
    );
    let rec = RecordingPhase3hHost::new();
    let mut host = host_with_recorder(Arc::clone(&rec));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&luau_pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(rec.commands().is_empty());
}

#[test]
fn drain_finished_handles_reclaims_quota_and_agent_key() {
    let dir = tempdir().unwrap();
    let script = r#"
function on_init()
    events_v03.subscribe("sim-agent-tick")
    for i = 1, 64 do
        assert(world_sim.register_sim_agent({
            agent_key = "slot-" .. tostring(i),
            kind = "caravan",
            pos = { x = i * 10, y = 0, z = 0 },
        }))
    end
end
function on_event_v03(ev)
    if ev.kind == "sim-agent-tick" then
        -- Slot 1 was finished on the engine side; registering the exact same agent_key
        -- while previously at 64/64 quota must succeed after drain_finished_phase2a_handles().
        local h, err = world_sim.register_sim_agent({
            agent_key = "slot-1",
            kind = "caravan",
            pos = { x = 999, y = 0, z = 0 },
        })
        assert(h ~= nil, "expected reclaimed quota & agent_key, got: " .. tostring(err and err.message))
    end
end
"#;
    let pkg = write_p8_package(
        dir.path(),
        "reclaim-mod",
        "0.3",
        r#""world.sim", "events""#,
        GuestKind::Luau,
        Some(script),
    );
    let rec = RecordingPhase3hHost::new();
    let mut host = host_with_recorder(Arc::clone(&rec));
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert_eq!(rec.agents.lock().unwrap().len(), 64);

    // Find slot-1's (owner, token) and report it finished from the engine side.
    let (owner_1, token_1) = rec
        .agents
        .lock()
        .unwrap()
        .iter()
        .find(|(_, s)| s.agent_key == "slot-1")
        .map(|((o, t), _)| (o.clone(), *t))
        .unwrap();
    rec.finish_handle(owner_1, token_1);

    // Deliver a tick event to trigger re-registration of "slot-1".
    rec.push_event(SimAgentEvent {
        target_mod_id: "reclaim-mod".into(),
        event_kind: SimAgentEventKind::Tick,
        token: token_1,
        agent_key: "slot-1".into(),
        kind: SimAgentKind::Caravan,
        state: SimAgentState::VirtualOffscreen,
        pos: [0.0, 0.0, 0.0],
        yaw: 0.0,
        waypoint_index: 0,
        materialized_ref: None,
        payload: vec![],
    });
    host.drain_phase3h_events(Some(&mut game));
    assert_eq!(rec.agents.lock().unwrap().len(), 64);
    assert!(rec
        .agents
        .lock()
        .unwrap()
        .values()
        .any(|s| s.agent_key == "slot-1" && (s.pos[0] - 999.0).abs() < 1e-3));
}

#[test]
fn luau_script_permissions_preflight_rejects_ungranted_world_sim() {
    let tmp = tempdir().unwrap();
    let mod_dir = tmp.path().join("CodeMods").join("p8-preflight");
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::write(mod_dir.join("mod.luau"), "function on_init() end\n").unwrap();
    std::fs::write(
        mod_dir.join("codemod.toml"),
        r#"
id = "p8-preflight"
name = "P8 Preflight"
version = "0.3.0"
api = "0.3"
runtime = "luau"
scripts = ["mod.luau"]
authors = ["Test"]
license = "MIT"
description = "Phase 3H script-permissions preflight test"
permissions = ["events"]
script-permissions = ["events", "world.sim"]
function-prefix = "P8Pre_"
"#,
    )
    .unwrap();
    let pkg = Package::open(&mod_dir).unwrap();
    let fixture = WorldFixture::new();
    let mut game = fixture.game();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let err = host
        .load_package_in_game(&pkg, tmp.path(), None, &mut game)
        .unwrap_err();
    assert!(
        err.to_string().contains("world.sim"),
        "expected missing world.sim in preflight error, got: {err:#}"
    );
}
