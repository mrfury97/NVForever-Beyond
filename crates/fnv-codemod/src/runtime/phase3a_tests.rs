//! API 0.3 Pillar 1 (Phase 3A) runtime verification:
//! 2-way `Rust == Luau` parity for `coop-net` (`net.sync`) and
//! `events-v03`, `api = "0.1"` / `api = "0.2"` non-leak in Luau,
//! permission denial, host-only enforcement, rate-limit enforcement,
//! rollback-on-trap, and WIT freeze/mirror invariants.

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::phase3a::{
    EventV03, LobbyStatus, PeerInfo, Phase3aAction, Phase3aCommand, Phase3aHost,
    ReplicatedEntityKind, ReplicatedEntityState, MAX_MSGS_PER_SEC,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

#[derive(Default)]
struct RecordingPhase3aHost {
    actions: Mutex<Vec<Phase3aAction>>,
    is_host: AtomicBool,
    connected: AtomicBool,
}

impl RecordingPhase3aHost {
    fn host_connected() -> Arc<Self> {
        Arc::new(Self {
            actions: Mutex::new(Vec::new()),
            is_host: AtomicBool::new(true),
            connected: AtomicBool::new(true),
        })
    }

    fn client_connected() -> Arc<Self> {
        Arc::new(Self {
            actions: Mutex::new(Vec::new()),
            is_host: AtomicBool::new(false),
            connected: AtomicBool::new(true),
        })
    }

    fn snapshot(&self) -> Vec<Phase3aAction> {
        self.actions.lock().unwrap().clone()
    }
}

impl Phase3aHost for RecordingPhase3aHost {
    fn apply_actions(&self, actions: &[Phase3aAction]) {
        self.actions.lock().unwrap().extend_from_slice(actions);
    }

    fn lobby_status(&self) -> LobbyStatus {
        LobbyStatus {
            connected: self.connected.load(Ordering::Relaxed),
            is_host: self.is_host.load(Ordering::Relaxed),
            local_peer_id: if self.is_host.load(Ordering::Relaxed) { 0 } else { 1 },
            peers: vec![PeerInfo {
                peer_id: 0,
                name: "Host".into(),
                is_host: true,
                ping_ms: 0,
            }],
            mod_sync: Vec::new(),
        }
    }

    fn is_authoritative_host(&self) -> bool {
        !self.connected.load(Ordering::Relaxed) || self.is_host.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug)]
enum GuestKind {
    Rust,
    Luau,
}

fn write_p3a_package(
    dir: &std::path::Path,
    id: &str,
    guest: GuestKind,
    api: &str,
    permissions: &str,
    override_script: Option<&str>,
) -> Package {
    let mod_dir = dir.join(id);
    std::fs::create_dir_all(&mod_dir).unwrap();
    let (runtime_line, entry_line) = match guest {
        GuestKind::Rust => {
            let wasm = include_bytes!(
                "../../tests/fixtures/rust-sdk-v03-p3a/p3a_fixture.wasm"
            );
            std::fs::write(mod_dir.join("p3a_fixture.wasm"), wasm).unwrap();
            ("runtime = \"wasm\"", "component = \"p3a_fixture.wasm\"")
        }
        GuestKind::Luau => {
            let src = override_script
                .unwrap_or(include_str!("../../tests/fixtures/rust-sdk-v03-p3a/p3a.luau"));
            std::fs::write(mod_dir.join("main.luau"), src).unwrap();
            ("runtime = \"luau\"", "scripts = [\"main.luau\"]")
        }
    };
    let manifest = format!(
        r#"id = "{id}"
name = "P3A Test"
version = "0.3.0"
api = "{api}"
{runtime_line}
{entry_line}
authors = ["Test"]
license = "MIT"
description = "Phase 3A test"
permissions = [{permissions}]
function-prefix = "P3a_"
"#
    );
    std::fs::write(mod_dir.join("codemod.toml"), manifest).unwrap();
    Package::open(&mod_dir).unwrap()
}

fn normalize_commands(actions: &[Phase3aAction]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|a| match a {
            Phase3aAction::Command { command, .. } => Some(match command {
                Phase3aCommand::SendToPeer {
                    peer_id,
                    channel,
                    payload,
                    reliable,
                } => format!("send_to_peer:{peer_id}:{channel}:{}:{reliable}", payload.len()),
                Phase3aCommand::SendToHost {
                    channel,
                    payload,
                    reliable,
                } => format!("send_to_host:{channel}:{}:{reliable}", payload.len()),
                Phase3aCommand::Broadcast {
                    channel,
                    payload,
                    reliable,
                } => format!("broadcast:{channel}:{}:{reliable}", payload.len()),
                Phase3aCommand::SetReplicatedState {
                    table_key,
                    entry_key,
                    value,
                } => format!("set_state:{table_key}.{entry_key}:{}", value.len()),
                Phase3aCommand::DeleteReplicatedState {
                    table_key,
                    entry_key,
                } => format!("del_state:{table_key}.{entry_key}"),
                Phase3aCommand::RegisterReplicatedEntity { spec, .. } => {
                    format!(
                        "reg_ent:{}:{}:{:?}:{:?}",
                        spec.entity_key,
                        spec.kind.name(),
                        spec.pos,
                        spec.meta
                    )
                }
                Phase3aCommand::UpdateReplicatedEntity { pos, vel, meta, .. } => {
                    format!("upd_ent:{pos:?}:{vel:?}:{meta:?}")
                }
                Phase3aCommand::RemoveReplicatedEntity { .. } => "rem_ent".into(),
            }),
            Phase3aAction::Scope(_) => None,
        })
        .collect()
}

#[test]
fn wit_v03_mirrors_and_frozen_01_02_stay_byte_identical() {
    let v01_schema = include_str!("../../../../schemas/codemod/wit/world.wit");
    let v02_schema = include_str!("../../../../schemas/codemod/wit-v02/world.wit");
    let v03_schema = include_str!("../../../../schemas/codemod/wit-v03/world.wit");

    assert_eq!(
        v01_schema,
        include_str!("../../../../schemas/codemod/wit-v03/deps/api-0.1.0/world.wit")
    );
    assert_eq!(
        v02_schema,
        include_str!("../../../../schemas/codemod/wit-v03/deps/api-0.2.0/world.wit")
    );
    assert_eq!(
        v03_schema,
        include_str!("../../../nvforever-codemod/wit-v03/world.wit")
    );
    assert!(v03_schema.contains("package nvforever:api@0.3.0;"));
}

#[test]
fn phase3a_two_way_rust_luau_parity_and_events_v03() {
    let dir = tempdir().unwrap();
    let mut traces = Vec::new();
    for guest in [GuestKind::Rust, GuestKind::Luau] {
        let pkg = write_p3a_package(
            dir.path(),
            &format!("p3a-parity-{}", match guest {
                GuestKind::Rust => "rust",
                GuestKind::Luau => "luau",
            }),
            guest,
            "0.3",
            r#""net.sync", "events""#,
            None,
        );
        // Deterministic package digest must be 64 lowercase hex chars.
        let digest = pkg.package_digest_hex(None).unwrap();
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));

        let world = WorldFixture::new();
        let mut game = world.game();
        let recorder = RecordingPhase3aHost::host_connected();
        let mut host = Host::new(None, 42, Duration::ZERO).unwrap();
        host.set_phase3a_host(recorder.clone()).unwrap();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();

        // Dispatch all 5 EventV03 kinds to verify on-event-v03 runs cleanly in all 3 runtimes.
        let mod_id = pkg.manifest.id.clone();
        host.dispatch_event_v03(
            None,
            EventV03::NetMessage {
                target_mod_id: mod_id.clone(),
                sender_peer: 1,
                channel: "chat".into(),
                payload: b"yo".to_vec(),
                reliable: true,
            },
        );
        host.dispatch_event_v03(
            None,
            EventV03::ReplicatedStateChanged {
                target_mod_id: mod_id.clone(),
                table_key: "weather".into(),
                entry_key: "preset".into(),
                value: Some(b"clear".to_vec()),
            },
        );
        host.dispatch_event_v03(
            None,
            EventV03::ReplicatedEntityUpdated {
                target_mod_id: mod_id,
                entity_key: "buggy-alpha".into(),
                removed: false,
                state: Some(ReplicatedEntityState {
                    entity_key: "buggy-alpha".into(),
                    owner_mod: pkg.manifest.id.clone(),
                    kind: ReplicatedEntityKind::Vehicle,
                    pos: [1.0, 2.0, 3.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                    vel: [0.0; 3],
                    meta: Vec::new(),
                    seq: 1,
                }),
            },
        );
        host.dispatch_event_v03(
            None,
            EventV03::PeerJoined {
                peer: PeerInfo {
                    peer_id: 2,
                    name: "Boone".into(),
                    is_host: false,
                    ping_ms: 15,
                },
            },
        );
        host.dispatch_event_v03(None, EventV03::PeerLeft { peer_id: 2 });

        let trace = normalize_commands(&recorder.snapshot());
        assert_eq!(trace.len(), 9, "expected 9 commands for {guest:?}: {trace:?}");
        traces.push(trace);
    }
    assert_eq!(traces[0], traces[1], "Rust vs Luau parity mismatch");
}

#[test]
fn phase3a_apis_do_not_leak_to_v01_or_v02_in_luau() {
    let dir = tempdir().unwrap();
    let luau_check = r#"
function on_init()
    assert(coop_net == nil, "coop_net leaked into older API")
    assert(events_v03 == nil, "events_v03 leaked into older API")
end
"#;
    for api in ["0.1", "0.2"] {
        let pkg = write_p3a_package(
            dir.path(),
            &format!("noleak-{}-luau", api.replace('.', "")),
            GuestKind::Luau,
            api,
            "",
            Some(luau_check),
        );
        let world = WorldFixture::new();
        let mut game = world.game();
        let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
    }
}

#[test]
fn phase3a_enforces_net_sync_permission_host_authority_rate_limit_and_trap_rollback() {
    let dir = tempdir().unwrap();

    // 1. Missing net.sync permission -> denied.
    let denied_luau = r#"
function on_init()
    local ok, err = coop_net.broadcast("ch", "hi", true)
    assert(ok == nil and err.code == "denied", "expected denied without net.sync")
end
"#;
    let pkg = write_p3a_package(dir.path(), "p3a-denied", GuestKind::Luau, "0.3", "", Some(denied_luau));
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut host = Host::new(None, 1, Duration::ZERO).unwrap();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    // 2. Non-host client calling host-authoritative state/entity APIs -> denied!
    let client_luau = r#"
function on_init()
    local ok1, err1 = coop_net.set_replicated_state("w", "k", "v")
    assert(ok1 == nil and err1.code == "denied", "client set_replicated_state must be denied")
    local ok2, err2 = coop_net.delete_replicated_state("w", "k")
    assert(ok2 == nil and err2.code == "denied", "client delete_replicated_state must be denied")
    local h, err3 = coop_net.register_replicated_entity({
        entity_key = "e1",
        kind = "prop",
        pos = { x = 0, y = 0, z = 0 },
        rot = { x = 0, y = 0, z = 0, w = 1 },
    })
    assert(h == nil and err3.code == "denied", "client register_replicated_entity must be denied")
end
"#;
    let pkg_client = write_p3a_package(
        dir.path(),
        "p3a-client-auth",
        GuestKind::Luau,
        "0.3",
        r#""net.sync""#,
        Some(client_luau),
    );
    let world_c = WorldFixture::new();
    let mut game_c = world_c.game();
    let client_rec = RecordingPhase3aHost::client_connected();
    let mut host_client = Host::new(None, 2, Duration::ZERO).unwrap();
    host_client.set_phase3a_host(client_rec).unwrap();
    host_client
        .load_package_in_game(&pkg_client, dir.path(), None, &mut game_c)
        .unwrap();

    // 3. Rate limiter rejects flood past MAX_MSGS_PER_SEC cleanly without trapping.
    let flood_luau = format!(
        r#"
function on_init()
    local rejected = 0
    for i = 1, {} do
        local ok, err = coop_net.broadcast("spam", "x", false)
        if not ok then
            assert(err.code == "failed", "expected failed on rate limit")
            rejected = rejected + 1
        end
    end
    assert(rejected >= 1, "expected rate limiter to reject excess messages")
end
"#,
        MAX_MSGS_PER_SEC + 10
    );
    let pkg_flood = write_p3a_package(
        dir.path(),
        "p3a-flood",
        GuestKind::Luau,
        "0.3",
        r#""net.sync""#,
        Some(&flood_luau),
    );
    let world_f = WorldFixture::new();
    let mut game_f = world_f.game();
    let mut host_flood = Host::new(None, 3, Duration::ZERO).unwrap();
    host_flood.set_phase3a_host(RecordingPhase3aHost::host_connected()).unwrap();
    host_flood
        .load_package_in_game(&pkg_flood, dir.path(), None, &mut game_f)
        .unwrap();

    // 4. Trap rollback: staged set_replicated_state + register_replicated_entity are rolled back!
    let trap_luau = r#"
function on_init()
    assert(coop_net.set_replicated_state("t", "k", "v"))
    assert(coop_net.register_replicated_entity({
        entity_key = "rolled-back",
        kind = "custom",
        pos = { x = 0, y = 0, z = 0 },
        rot = { x = 0, y = 0, z = 0, w = 1 },
    }))
    error("boom")
end
"#;
    let pkg_trap = write_p3a_package(
        dir.path(),
        "p3a-trap",
        GuestKind::Luau,
        "0.3",
        r#""net.sync""#,
        Some(trap_luau),
    );
    let world_t = WorldFixture::new();
    let mut game_t = world_t.game();
    let trap_rec = RecordingPhase3aHost::host_connected();
    let mut host_trap = Host::new(None, 4, Duration::ZERO).unwrap();
    host_trap.set_phase3a_host(trap_rec.clone()).unwrap();
    assert!(host_trap
        .load_package_in_game(&pkg_trap, dir.path(), None, &mut game_t)
        .is_err());
    // Committed actions must NOT contain the staged commands (only OwnerRetired on InitFailed).
    assert!(
        normalize_commands(&trap_rec.snapshot()).is_empty(),
        "staged Phase 3A commands must roll back on init error"
    );
}

#[test]
fn phase3a_r1_fixes_rate_limits_same_turn_quotas_and_peer_id_bounds() {
    let dir = tempdir().unwrap();

    // 1. peer_id > 255 rejected with invalid-arg; same-turn duplicate entity_key rejected with invalid-arg;
    //    rate limit enforced on delete_replicated_state & register/remove_replicated_entity.
    let script = format!(
        r#"
function on_init()
    -- Finding #6: peer_id > 255 rejected
    local ok_p, err_p = coop_net.send_to_peer(256, "ch", "hi", true)
    assert(ok_p == nil and err_p.code == "invalid-arg", "expected invalid-arg for peer_id > 255")

    -- Finding #5: same-turn duplicate entity_key rejected synchronously
    local h1, e1 = coop_net.register_replicated_entity({{
        entity_key = "dup-key",
        kind = "prop",
        pos = {{ x = 0, y = 0, z = 0 }},
        rot = {{ x = 0, y = 0, z = 0, w = 1 }},
    }})
    assert(h1 ~= nil, "first register should succeed")
    local h2, e2 = coop_net.register_replicated_entity({{
        entity_key = "dup-key",
        kind = "prop",
        pos = {{ x = 1, y = 0, z = 0 }},
        rot = {{ x = 0, y = 0, z = 0, w = 1 }},
    }})
    assert(h2 == nil and e2.code == "invalid-arg", "same-turn duplicate entity_key must be rejected")

    -- Finding #2: delete_replicated_state & register_replicated_entity enforce outbound rate limit
    local rejected = 0
    for i = 1, {} do
        local ok, err = coop_net.delete_replicated_state("t", "k" .. tostring(i))
        if not ok then
            assert(err.code == "failed", "expected failed on delete rate limit")
            rejected = rejected + 1
        end
    end
    assert(rejected >= 1, "delete_replicated_state must enforce outbound rate limit")
    local h3, e3 = coop_net.register_replicated_entity({{
        entity_key = "post-flood",
        kind = "prop",
        pos = {{ x = 0, y = 0, z = 0 }},
        rot = {{ x = 0, y = 0, z = 0, w = 1 }},
    }})
    assert(h3 == nil and e3.code == "failed", "register_replicated_entity must enforce outbound rate limit")
    local ok_r, e_r = coop_net.remove_replicated_entity(h1)
    assert(ok_r == nil and e_r.code == "failed", "remove_replicated_entity must enforce outbound rate limit")
end
"#,
        MAX_MSGS_PER_SEC + 5
    );
    let pkg = write_p3a_package(
        dir.path(),
        "p3a-r1-checks",
        GuestKind::Luau,
        "0.3",
        r#""net.sync""#,
        Some(&script),
    );
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut host = Host::new(None, 9, Duration::ZERO).unwrap();
    host.set_phase3a_host(RecordingPhase3aHost::host_connected()).unwrap();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();

    // 2. Finding #5: same-turn replicated state quota (256) enforced synchronously via ScopeState.
    let mut scope = crate::runtime::ownership::ScopeState::default();
    let owner = crate::modifiers::OwnerScope {
        session: crate::modifiers::SessionEpoch(1),
        mod_id: std::sync::Arc::from("quota-mod"),
        tier: crate::modifiers::TierKind::Gameplay,
        generation: crate::modifiers::InstanceGeneration(1),
        worker: 0,
    };
    scope.register(&owner);
    scope.begin(&owner);
    for i in 0..crate::phase3a::MAX_REPLICATED_ENTRIES_PER_MOD {
        let k = format!("k{i}");
        assert!(scope.can_insert_replicated_state(&owner, "quota-mod", "t", &k));
        scope.record_phase3a_command(
            &owner,
            Phase3aCommand::SetReplicatedState {
                table_key: "t".into(),
                entry_key: k,
                value: b"v".to_vec(),
            },
        );
    }
    // 257th distinct key in same turn must be rejected, while updating existing key is allowed!
    assert!(!scope.can_insert_replicated_state(&owner, "quota-mod", "t", "k_overflow"));
    assert!(scope.can_insert_replicated_state(&owner, "quota-mod", "t", "k0"));
}


#[test]
fn phase3a_granted_network_calls_require_a_backend() {
    let dir = tempdir().unwrap();
    let script = r#"
function on_init()
    local ok, err = coop_net.broadcast("sync", "test", true)
    assert(ok == nil and err.code == "failed")
    assert(string.find(err.message, "backend is unavailable", 1, true))
    assert(not coop_net.get_lobby_status().connected)
end
"#;
    let package = write_p3a_package(
        dir.path(), "p3a-no-backend", GuestKind::Luau, "0.3", r#""net.sync""#, Some(script),
    );
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut host = Host::new(None, 1, Duration::ZERO).unwrap();
    host.load_package_in_game(&package, dir.path(), None, &mut game).unwrap();
}
