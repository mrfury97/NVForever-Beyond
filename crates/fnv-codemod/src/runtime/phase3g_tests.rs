//! Code Mods 0.3 Pillar 7 (`3G`: `dev-tools`) runtime tests:
//! - Per-mod CPU µs & fuel profiler telemetry (`avg_us`, `peak_us`, `last_fuel_used`, `fuel_budget`, `total_ticks`)
//! - Live `LayeredModifierRegistry` & `OwnedHandleRegistry` inspector snapshots
//! - Targeted hot-reload preserving `ModStorage` KV values across reload while retiring old layers/handles,
//!   measuring `.luau` reload latency, and recovering cleanly from syntax errors
//! - Sandboxed Luau REPL evaluation (gated to `--codemod-dev`, expression & error formatting,
//!   infinite-loop fuel-cap containment)
//! - Bounded `DevLogBuffer` ring buffer & UTF-8 safe output truncation

use super::gameplay_tests::WorldFixture;
use super::*;
use crate::phase3g::{
    truncate_repl_output, DevLogBuffer, DevLogLevel, ModRuntimeStatus, ReplRuntime, MAX_DEV_LOGS,
    REPL_FUEL_BUDGET, REPL_MAX_OUTPUT_BYTES,
};
use std::time::Duration;
use tempfile::tempdir;

fn write_luau_package(
    dir: &std::path::Path,
    id: &str,
    permissions: &[&str],
    script: &str,
) -> Package {
    let perms = permissions
        .iter()
        .map(|p| format!("\"{p}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let manifest = format!(
        r#"
id = "{id}"
name = "Test {id}"
version = "1.0.0"
api = "0.3"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Test"
function-prefix = "Tst"
permissions = [{perms}]
"#
    );
    std::fs::write(dir.join("codemod.toml"), manifest).unwrap();
    std::fs::write(dir.join("main.luau"), script).unwrap();
    Package::open(dir).unwrap()
}

#[test]
fn telemetry_and_registry_snapshots_reflect_live_mods() {
    let dir = tempdir().unwrap();
    let pkg = write_luau_package(
        dir.path(),
        "telemetry-probe",
        &["save", "events", "world.sim"],
        r#"
local ticks = 0
function on_init()
    storage.set("boot", "v1")
    events.subscribe("tick")
    world_sim.register_sim_agent({
        agent_key = "probe_caravan",
        kind = "caravan",
        worldspace = 0x000DA726,
        pos = { x = 0, y = 0, z = 0 },
        waypoints = { { x = 0, y = 0, z = 0 }, { x = 100, y = 0, z = 0 } },
        speed = 25.0,
        stream_in_radius = 256.0,
        stream_out_radius = 512.0,
        tick_interval_secs = 1.0,
        payload = ""
    })
end
function on_event(kind, _data)
    if kind == "tick" then
        ticks = ticks + 1
        local acc = 0
        for i = 1, 200 do
            acc = acc + i
        end
    end
end
"#,
    );

    let fx = WorldFixture::new();
    let mut host = Host::new(None, 42, Duration::ZERO).unwrap();
    let mut game = fx.game();
    host.load_package_in_game(&pkg, dir.path(), None, &mut game).unwrap();

    for frame in 1..=5 {
        game.frame = frame;
        host.gameplay_stage(&mut game, Some(0.016));
    }

    let snap = host.devtools_snapshot();
    assert_eq!(snap.mods.len(), 1);
    let m = &snap.mods[0];
    assert_eq!(m.mod_id, "telemetry-probe");
    assert_eq!(m.api, ApiVersion::V03);
    assert_eq!(m.status, ModRuntimeStatus::Active);
    assert_eq!(m.total_ticks, 5);
    assert_eq!(m.total_faults, 0);
    assert_eq!(m.fuel_budget, FRAME_FUEL);
    assert!(m.last_fuel_used > 0, "expected non-zero fuel used per tick");
    assert!(m.avg_us >= 0.0);
    assert!(m.peak_us >= m.avg_us);
    assert_eq!(m.storage_keys, 1);

    // OwnedHandleRegistry snapshot must report the live SimAgent handle.
    assert_eq!(snap.total_handles, 1);
    assert_eq!(snap.handle_counts.len(), 1);
    assert_eq!(snap.handle_counts[0].mod_id, "telemetry-probe");
    assert_eq!(
        snap.handle_counts[0].kind,
        crate::owned_handles::HandleKind::SimAgent
    );
    assert_eq!(snap.handle_counts[0].count, 1);
}

#[test]
fn hot_reload_preserves_storage_retires_old_handles_and_recovers_from_syntax_error() {
    let dir = tempdir().unwrap();
    let script_v1 = r#"
function on_init()
    local prev = storage.get("counter") or "0"
    local next_val = tostring(tonumber(prev) + 1)
    storage.set("counter", next_val)
    storage.set("tag", "v1")
    world_sim.register_sim_agent({
        agent_key = "reload_agent",
        kind = "caravan",
        worldspace = 0x000DA726,
        pos = { x = 0, y = 0, z = 0 },
        waypoints = { { x = 0, y = 0, z = 0 }, { x = 100, y = 0, z = 0 } },
        speed = 25.0,
        stream_in_radius = 256.0,
        stream_out_radius = 512.0,
        tick_interval_secs = 1.0,
        payload = ""
    })
end
"#;
    let pkg_v1 = write_luau_package(dir.path(), "hot-reload-luau", &["save", "world.sim"], script_v1);
    let recorder = RecordingScopeAdapter::default();

    let fx = WorldFixture::new();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    host.set_scope_adapter(Box::new(recorder.clone())).unwrap();
    let mut game = fx.game();
    host.load_package_in_game(&pkg_v1, dir.path(), None, &mut game).unwrap();

    let saved1 = host.snapshot();
    assert_eq!(saved1["hot-reload-luau"].storage["counter"], b"1");
    assert_eq!(saved1["hot-reload-luau"].storage["tag"], b"v1");
    assert_eq!(host.devtools_snapshot().total_handles, 1);

    // 1. Hot-reload with valid v2 edit: storage must carry over ("1" -> "2"), old handle retired.
    let script_v2 = script_v1.replace("\"v1\"", "\"v2\"");
    let pkg_v2 = write_luau_package(dir.path(), "hot-reload-luau", &["save", "world.sim"], &script_v2);
    let elapsed_ms = host.reload_in_game_timed(&pkg_v2, &mut game).unwrap();
    assert!(
        elapsed_ms < 250.0,
        "warm Luau hot-reload should be fast, got {elapsed_ms:.2} ms"
    );

    let saved2 = host.snapshot();
    assert_eq!(saved2["hot-reload-luau"].storage["counter"], b"2");
    assert_eq!(saved2["hot-reload-luau"].storage["tag"], b"v2");

    // Verify OwnerRetired(Reload) fired and handle count stayed 1 (no duplicate handles!).
    let events = recorder.take();
    assert!(
        events.iter().any(|e| matches!(
            e,
            ScopeEvent::OwnerRetired {
                reason: RetireReason::Reload,
                ..
            }
        )),
        "expected OwnerRetired(Reload) event on hot reload"
    );
    let snap2 = host.devtools_snapshot();
    assert_eq!(snap2.total_handles, 1);
    assert_eq!(snap2.mods[0].reloads, 1);
    assert!(snap2.mods[0].last_reload_ms.is_some());

    // 2. Save broken syntax -> reload returns Err cleanly WITHOUT crashing or losing storage!
    let pkg_broken = write_luau_package(
        dir.path(),
        "hot-reload-luau",
        &["save", "world.sim"],
        "function on_init( broken syntax !!!",
    );
    let err = host.reload_in_game_timed(&pkg_broken, &mut game);
    assert!(err.is_err(), "broken script must fail reload cleanly");
    let snap_fault = host.devtools_snapshot();
    assert!(snap_fault.mods[0].total_faults >= 1);
    assert!(
        matches!(snap_fault.mods[0].status, ModRuntimeStatus::Faulted(_)),
        "syntax-error hot-reload must surface as Faulted in Profiler even while prior generation runs"
    );

    // 3. Save valid v3 edit -> recovers cleanly, resets rolling window, and preserves storage ("2" -> "3")!
    let script_v3 = script_v1.replace("\"v1\"", "\"v3\"");
    let pkg_v3 = write_luau_package(dir.path(), "hot-reload-luau", &["save", "world.sim"], &script_v3);
    let _ms3 = host.reload_in_game_timed(&pkg_v3, &mut game).unwrap();
    let saved3 = host.snapshot();
    assert_eq!(saved3["hot-reload-luau"].storage["counter"], b"3");
    assert_eq!(saved3["hot-reload-luau"].storage["tag"], b"v3");
    let snap3 = host.devtools_snapshot();
    assert_eq!(snap3.mods[0].status, ModRuntimeStatus::Active);
    assert_eq!(snap3.mods[0].peak_us, 0.0, "rolling telemetry window must reset on reload");
}

#[test]
fn repl_is_gated_by_dev_mode_and_contains_infinite_loops() {
    let mut host = Host::new(None, 123, Duration::ZERO).unwrap();

    // 1. Rejected when dev_mode is false (default).
    let denied = host.eval_repl(ReplRuntime::Luau, None, "1 + 2", None);
    assert!(denied.is_err(), "REPL must reject calls when dev_mode is off");

    // 2. Enable dev_mode -> Luau expressions succeed!
    host.set_dev_mode(true);
    let lua_ok = host
        .eval_repl(ReplRuntime::Luau, None, "6 * 7", None)
        .unwrap();
    assert!(lua_ok.ok, "expected Luau eval ok, got: {}", lua_ok.output);
    assert_eq!(lua_ok.output, "42");
    assert!(lua_ok.fuel_used > 0 && lua_ok.fuel_used <= REPL_FUEL_BUDGET);

    // 3. Syntax errors return ok=false cleanly with diagnostic message.
    let lua_err = host
        .eval_repl(ReplRuntime::Luau, None, "function (broken", None)
        .unwrap();
    assert!(!lua_err.ok);
    assert!(!lua_err.output.is_empty());

    // 4. Infinite loops unwind cleanly under VM interrupt / fuel budget (zero hang!).
    let lua_loop = host
        .eval_repl(ReplRuntime::Luau, None, "while true do end", None)
        .unwrap();
    assert!(!lua_loop.ok, "infinite Luau loop must terminate cleanly");
    assert!(
        lua_loop.output.contains("limit")
            || lua_loop.output.contains("fuel")
            || lua_loop.output.contains("trapped"),
        "expected execution/fuel limit diagnostic, got: {}",
        lua_loop.output
    );

}

#[test]
fn targeted_repl_survives_infinite_loop_and_rolls_back_errors() {
    let dir = tempdir().unwrap();
    // 1. Luau targeted mod: infinite loop must NOT retire the live mod, and an error
    //    after registering a handle must roll back the staged scope mutation!
    let lua_dir = dir.path().join("lua-target");
    std::fs::create_dir_all(&lua_dir).unwrap();
    let lua_pkg = write_luau_package(
        &lua_dir,
        "lua-target",
        &["events", "world.sim"],
        r#"
local counter = 10
function on_init()
    events.subscribe("tick")
end
function on_event(kind, _data)
    if kind == "tick" then
        counter = counter + 1
    end
end
function read_counter()
    return counter
end
"#,
    );

    let fx = WorldFixture::new();
    let mut host = Host::new(None, 77, Duration::ZERO).unwrap();
    host.set_dev_mode(true);
    let mut game = fx.game();
    host.load_package_in_game(&lua_pkg, &lua_dir, None, &mut game)
        .unwrap();

    // Infinite loop in targeted Luau REPL must unwind cleanly and leave mod ACTIVE & ticking.
    let loop_res = host
        .eval_repl(ReplRuntime::Luau, Some("lua-target"), "while true do end", Some(&mut game))
        .unwrap();
    assert!(!loop_res.ok);
    assert!(
        loop_res.output.contains("limit"),
        "expected VM interrupt diagnostic, got: {}",
        loop_res.output
    );
    assert!(host.gameplay_active("lua-target"), "target mod must remain active after REPL loop");
    game.frame = 1;
    host.gameplay_stage(&mut game, Some(0.016));
    let after_tick = host
        .eval_repl(ReplRuntime::Luau, Some("lua-target"), "read_counter()", Some(&mut game))
        .unwrap();
    assert!(after_tick.ok, "got: {}", after_tick.output);
    assert_eq!(after_tick.output, "11");

    // Staged handle mutation followed by an error must roll back cleanly.
    let err_res = host
        .eval_repl(
            ReplRuntime::Luau,
            Some("lua-target"),
            r#"
world_sim.register_sim_agent({
    agent_key = "rolled_back_agent",
    kind = "caravan",
    worldspace = 0x000DA726,
    pos = { x = 0, y = 0, z = 0 },
    waypoints = { { x = 0, y = 0, z = 0 }, { x = 100, y = 0, z = 0 } },
    speed = 25.0,
    stream_in_radius = 256.0,
    stream_out_radius = 512.0,
    tick_interval_secs = 1.0,
    payload = ""
})
error("intentional repl boom")
"#,
            Some(&mut game),
        )
        .unwrap();
    assert!(!err_res.ok);
    assert_eq!(
        host.devtools_snapshot().total_handles,
        0,
        "staged handle must roll back on REPL error"
    );

}

#[test]
fn dev_log_buffer_is_bounded_and_output_truncation_is_utf8_safe() {
    let mut buf = DevLogBuffer::default();
    for i in 0..(MAX_DEV_LOGS + 40) {
        buf.push(DevLogLevel::Info, "mod-a", format!("msg {i}"));
    }
    assert_eq!(buf.len(), MAX_DEV_LOGS);
    assert_eq!(buf.entries().front().unwrap().seq, 41);
    assert_eq!(
        buf.entries().back().unwrap().seq,
        (MAX_DEV_LOGS + 40) as u64
    );

    let big_utf8 = "é".repeat(REPL_MAX_OUTPUT_BYTES);
    let truncated = truncate_repl_output(big_utf8);
    assert!(truncated.len() <= REPL_MAX_OUTPUT_BYTES);
    assert!(truncated.ends_with("... [truncated]"));
}
