//! Code Mods 0.3 Pillar 4 (`3D`: `mod-interop`) integration & 3-way parity tests.
//!
//! Covers:
//! - Multi-hop `Luau -> Luau -> Rust Wasm` synchronous cross-mod `call-mod` chain
//! - Pub-sub `publish-topic` -> `events-v03::interop-topic` fan-out & subscriber isolation
//! - Semantic-versioned `[dependencies]` topological load ordering, optional deps,
//!   transitive missing/mismatch rejection, and 2-node / 3-node cycle rejection
//! - Call-stack cycle rejection (`A -> A`, `A -> B -> A`), max depth (`<= 8` ok, 9 rejected),
//!   fuel carving (no turn-fuel amplification), rate limits, oversized payload rejection
//! - Callee error/oversized rollback (callee stays alive) & callee trap containment (caller survives)
//! - `OwnerRetired` cleanup on unload
//! - Strict `0.1` / `0.2` non-leak, capability gating, and Luau strict type checks

use super::*;
use crate::{resolve, Discovery, DiscoveryOptions, Manifest, Package, Settings};
use std::path::Path;

const P4_RUST_WASM: &[u8] =
    include_bytes!("../../tests/fixtures/rust-sdk-v03-p4/p4_fixture.wasm");

fn write_pkg(root: &Path, id: &str, toml: &str, files: &[(&str, &[u8])]) -> Package {
    let dir = root.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("codemod.toml"), toml).unwrap();
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    Package::open(&dir).unwrap()
}

fn manifest_toml(
    id: &str,
    version: &str,
    api: &str,
    runtime: &str,
    entry: &str,
    perms: &str,
    extra: &str,
) -> String {
    let prefix = format!("P4_{}_", id.replace('-', "_"));
    let body_entry = if runtime == "wasm" {
        format!("component = \"{entry}\"")
    } else {
        format!("scripts = [\"{entry}\"]")
    };
    format!(
        "id = \"{id}\"\n\
         name = \"{id}\"\n\
         version = \"{version}\"\n\
         api = \"{api}\"\n\
         runtime = \"{runtime}\"\n\
         {body_entry}\n\
         authors = [\"Test\"]\n\
         license = \"MIT OR Apache-2.0\"\n\
         description = \"Pillar 4 test mod\"\n\
         permissions = [{perms}]\n\
         function-prefix = \"{prefix}\"\n\
         {extra}\n"
    )
}

#[test]
fn luau_to_luau_to_rust_call_mod_and_pubsub_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let rust_toml = manifest_toml(
        "rust-core",
        "1.2.0",
        "0.3",
        "wasm",
        "p4_fixture.wasm",
        r#""interop.export", "interop.call", "events", "save""#,
        "",
    );
    let mid_code = br#"
function on_init()
    local ok, err = mod_interop.export_function("forward_to_rust", "utf8->mid_resp:rust")
    assert(ok == true, "mid export failed: " .. tostring(err))
    mod_interop.subscribe_topic("luau-pub", "broadcast.tick")
    events_v03.subscribe("interop-topic")
end

function on_interop_call(caller, fn_name, payload)
    if fn_name == "forward_to_rust" then
        local resp, err = mod_interop.call_mod("rust-core", "rust_transform", "mid:" .. payload)
        assert(resp ~= nil, "mid call_mod failed: " .. tostring(err))
        return "mid_resp(" .. caller .. "):" .. resp
    end
    return nil, "unknown mid fn " .. fn_name
end

function on_event_v03(ev)
    if ev.kind == "interop-topic" then
        storage.set("mid_topic", ev.publisher_mod_id .. "|" .. ev.topic .. "|" .. ev.payload)
    end
end
"#;
    let mid_toml = manifest_toml(
        "luau-mid",
        "1.1.0",
        "0.3",
        "luau",
        "main.luau",
        r#""interop.export", "interop.call", "events", "save""#,
        "[dependencies]\nrust-core = \"^1.0\"\n",
    );

    let luau_pub_code = br#"
function on_init()
    local ok, err = mod_interop.export_function("luau_echo", "utf8->luau:utf8")
    assert(ok == true, "export failed: " .. tostring(err))
    local resp, cerr = mod_interop.call_mod("luau-mid", "forward_to_rust", "hello-3hop")
    assert(resp == "mid_resp(luau-pub):rust(luau-mid):mid:hello-3hop", "unexpected 3-hop resp: " .. tostring(resp) .. " err=" .. tostring(cerr))
    storage.set("three_way_result", resp)

    local exports = mod_interop.list_mod_exports(nil)
    assert(#exports >= 7, "expected >= 7 exports, got " .. tostring(#exports))
    local filtered = mod_interop.list_mod_exports("luau-mid")
    assert(#filtered == 1 and filtered[1].fn_name == "forward_to_rust", "filtered exports mismatch")

    local loaded = mod_interop.list_loaded_mods()
    assert(#loaded == 3, "expected 3 loaded mods at luau-pub init (before unsub-mod), got " .. tostring(#loaded))
    assert(loaded[1].mod_id == "luau-mid" and loaded[1].api == "0.3", "loaded[1] mismatch")

    local count, perr = mod_interop.publish_topic("broadcast.tick", "market-42")
    assert(count == 2, "expected 2 subscribers (luau-mid + rust-core), got " .. tostring(count) .. " err=" .. tostring(perr))
end

function on_interop_call(caller, fn_name, payload)
    if fn_name == "luau_echo" then
        return "luau(" .. caller .. "):" .. payload
    end
    return nil, "unknown fn"
end
"#;
    let luau_toml = manifest_toml(
        "luau-pub",
        "1.0.0",
        "0.3",
        "luau",
        "main.luau",
        r#""interop.export", "interop.call", "events", "save""#,
        "[dependencies]\nluau-mid = \"^1.1\"\nrust-core = { version = \">=1.0.0, <2.0.0\", optional = false }\n",
    );

    // Unsubscribed bystander holding events + interop.call must receive ZERO topic events.
    let unsub_code = br#"
function on_init()
    events_v03.subscribe("interop-topic")
    storage.set("unsub_count", "0")
end
function on_event_v03(ev)
    if ev.kind == "interop-topic" then
        storage.set("unsub_count", "LEAKED")
    end
end
"#;
    let unsub_toml = manifest_toml(
        "unsub-mod",
        "1.0.0",
        "0.3",
        "luau",
        "main.luau",
        r#""interop.call", "events", "save""#,
        "",
    );

    let mut discovery = Discovery::default();
    let mut settings = Settings::default();
    for (id, toml, files) in [
        ("rust-core", rust_toml, vec![("p4_fixture.wasm", P4_RUST_WASM)]),
        ("luau-mid", mid_toml, vec![("main.luau", &mid_code[..])]),
        ("luau-pub", luau_toml, vec![("main.luau", &luau_pub_code[..])]),
        ("unsub-mod", unsub_toml, vec![("main.luau", &unsub_code[..])]),
    ] {
        let pkg = write_pkg(tmp.path(), id, &toml, &files);
        settings.mods.insert(id.into(), true);
        discovery.packages.insert(id.into(), pkg);
    }

    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    assert!(plan.disabled.is_empty(), "unexpected disabled: {:?}", plan.disabled);
    // Topological order: rust-core before luau-mid before luau-pub!
    let pos = |id: &str| plan.order.iter().position(|x| x == id).unwrap();
    assert!(pos("rust-core") < pos("luau-mid"));
    assert!(pos("luau-mid") < pos("luau-pub"));

    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let failed = host.load_plan(&discovery, &plan, None);
    assert!(failed.is_empty(), "load failures: {failed:?}");

    // Drain committed interop topics and verify fan-out + isolation.
    host.drain_interop_topic_events(None);

    let snap = host.snapshot();
    assert_eq!(
        snap["luau-pub"].storage.get("three_way_result").map(Vec::as_slice),
        Some(b"mid_resp(luau-pub):rust(luau-mid):mid:hello-3hop".as_slice())
    );
    assert_eq!(
        snap["rust-core"].storage.get("last_topic").map(Vec::as_slice),
        Some(b"luau-pub|broadcast.tick|market-42".as_slice())
    );
    assert_eq!(
        snap["luau-mid"].storage.get("mid_topic").map(Vec::as_slice),
        Some(b"luau-pub|broadcast.tick|market-42".as_slice())
    );
    assert_eq!(
        snap["unsub-mod"].storage.get("unsub_count").map(Vec::as_slice),
        Some(b"0".as_slice()),
        "unsubscribed mod must never receive interop-topic"
    );

    // OwnerRetired cleanup: unloading rust-core removes its exports & subscriptions.
    assert!(host.unload("rust-core").unwrap());
    host.with_scope(|scope| {
        assert!(!scope.interop().has_export("rust-core", "rust_transform"));
        assert!(!scope.interop().is_subscribed("rust-core", "luau-pub", "broadcast.tick"));
    });
}

#[test]
fn dependencies_topological_semver_optional_and_cycle_rejection() {
    let tmp = tempfile::tempdir().unwrap();
    let noop = b"function on_init() end\n";

    // Self-dependency rejected at manifest parse.
    let self_dep = manifest_toml(
        "self-bad",
        "1.0.0",
        "0.3",
        "luau",
        "main.luau",
        "",
        "[dependencies]\nself-bad = \"^1.0\"\n",
    );
    assert!(Manifest::parse(&self_dep).is_err());

    let mut discovery = Discovery::default();
    let mut settings = Settings::default();
    let specs: &[(&str, &str, &str)] = &[
        // aaa-addon sorts alphabetically BEFORE zzz-core, but depends on zzz-core + missing optional
        (
            "aaa-addon",
            "1.0.0",
            "[dependencies]\nzzz-core = \"^1.0\"\nopt-missing = { version = \"^2.0\", optional = true }\nopt-mismatch = { version = \"~3.0\", optional = true }\n",
        ),
        ("zzz-core", "1.4.2", ""),
        ("opt-mismatch", "1.0.0", ""),
        // Mismatched required dep + transitive dependent
        ("bad-req", "1.0.0", "[dependencies]\nzzz-core = \"^2.0\"\n"),
        ("trans-dep", "1.0.0", "[dependencies]\nbad-req = \"^1.0\"\n"),
        // 2-node cycle
        ("cyc-a", "1.0.0", "[dependencies]\ncyc-b = \"^1.0\"\n"),
        ("cyc-b", "1.0.0", "[dependencies]\ncyc-a = \"^1.0\"\n"),
        // 3-node cycle
        ("tri-a", "1.0.0", "[dependencies]\ntri-b = \"^1.0\"\n"),
        ("tri-b", "1.0.0", "[dependencies]\ntri-c = \"^1.0\"\n"),
        ("tri-c", "1.0.0", "[dependencies]\ntri-a = \"^1.0\"\n"),
        // Unrelated healthy mod
        ("healthy-d", "1.0.0", ""),
    ];
    for (id, ver, extra) in specs {
        let toml = manifest_toml(id, ver, "0.3", "luau", "main.luau", "", extra);
        let pkg = write_pkg(tmp.path(), id, &toml, &[("main.luau", noop)]);
        settings.mods.insert((*id).into(), true);
        discovery.packages.insert((*id).into(), pkg);
    }

    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    let pos = |id: &str| plan.order.iter().position(|x| x == id);
    assert!(pos("zzz-core").unwrap() < pos("aaa-addon").unwrap());
    assert!(pos("healthy-d").is_some());
    assert!(pos("opt-mismatch").is_some());

    assert!(plan.disabled.contains_key("bad-req"));
    assert!(plan.disabled.contains_key("trans-dep"));
    for cyc in ["cyc-a", "cyc-b", "tri-a", "tri-b", "tri-c"] {
        assert!(
            plan.disabled.get(cyc).is_some_and(|r| r.contains("cycle")),
            "expected {cyc} disabled for cycle, got {:?}",
            plan.disabled.get(cyc)
        );
    }
}

#[test]
fn callee_error_oversized_trap_rollback_and_cycle_depth_enforcement() {
    let tmp = tempfile::tempdir().unwrap();
    let rust_toml = manifest_toml(
        "rust-core",
        "1.0.0",
        "0.3",
        "wasm",
        "p4_fixture.wasm",
        r#""interop.export", "interop.call", "events", "save""#,
        "",
    );
    let caller_code = br#"
function on_init()
    mod_interop.export_function("bounce", "bounce back")

    -- 1. Self-call rejected as denied
    local r1, e1 = mod_interop.call_mod("caller-mod", "bounce", "x")
    assert(r1 == nil and e1.code == "denied", "expected self-call denied, got " .. tostring(e1 and e1.code))

    -- 2. Mutual recursion A -> B -> A rejected as denied
    local r2, e2 = mod_interop.call_mod("rust-core", "rust_chain", "caller-mod:bounce:hi")
    assert(r2 == nil and e2.code == "denied", "expected mutual cycle denied, got " .. tostring(e2 and e2.code))

    -- 3. Oversized request (> 8192 bytes) rejected as invalid-arg
    local big = string.rep("A", 8193)
    local r3, e3 = mod_interop.call_mod("rust-core", "rust_transform", big)
    assert(r3 == nil and e3.code == "invalid-arg", "expected oversized request invalid-arg")

    -- 4. Callee application Err rolls back its staged export AND keeps callee alive
    local r4, e4 = mod_interop.call_mod("rust-core", "rust_error", "x")
    assert(r4 == nil and e4.code == "invalid-arg", "expected rust_error invalid-arg")
    local ex4 = mod_interop.list_mod_exports("rust-core")
    for _, item in ipairs(ex4) do
        assert(item.fn_name ~= "temp_err_rollback", "temp_err_rollback should have rolled back")
    end

    -- 5. Callee oversized return (> 8192 bytes) rolls back AND keeps callee alive
    local r5, e5 = mod_interop.call_mod("rust-core", "rust_oversized", "x")
    assert(r5 == nil and e5.code == "failed", "expected rust_oversized failed")
    local ex5 = mod_interop.list_mod_exports("rust-core")
    for _, item in ipairs(ex5) do
        assert(item.fn_name ~= "temp_big_rollback", "temp_big_rollback should have rolled back")
    end

    -- Confirm rust-core is still alive after Err and oversized return!
    local alive, ealive = mod_interop.call_mod("rust-core", "rust_transform", "still-here")
    assert(alive == "rust(caller-mod):still-here", "rust-core should still be alive: " .. tostring(ealive))

    -- 6. Callee trap retires ONLY callee, rolls back its exports, and caller survives!
    local r6, e6 = mod_interop.call_mod("rust-core", "rust_trap", "boom")
    assert(r6 == nil and e6.code == "failed", "expected rust_trap failed")

    -- Calling retired rust-core now returns not-found
    local r7, e7 = mod_interop.call_mod("rust-core", "rust_transform", "after-trap")
    assert(r7 == nil and e7.code == "not-found", "expected retired callee not-found, got " .. tostring(e7 and e7.code))

    storage.set("caller_survived", "YES")
end

function on_interop_call(caller, fn_name, payload)
    return "bounced:" .. payload
end
"#;
    let caller_toml = manifest_toml(
        "caller-mod",
        "1.0.0",
        "0.3",
        "luau",
        "main.luau",
        r#""interop.export", "interop.call", "save""#,
        "[dependencies]\nrust-core = \"^1.0\"\n",
    );

    let mut discovery = Discovery::default();
    let mut settings = Settings::default();
    discovery.packages.insert(
        "rust-core".into(),
        write_pkg(tmp.path(), "rust-core", &rust_toml, &[("p4_fixture.wasm", P4_RUST_WASM)]),
    );
    discovery.packages.insert(
        "caller-mod".into(),
        write_pkg(tmp.path(), "caller-mod", &caller_toml, &[("main.luau", caller_code)]),
    );
    settings.mods.insert("rust-core".into(), true);
    settings.mods.insert("caller-mod".into(), true);

    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    let mut host = Host::new(None, 11, Duration::ZERO).unwrap();
    let failed = host.load_plan(&discovery, &plan, None);
    assert!(failed.is_empty(), "load failures: {failed:?}");

    let snap = host.snapshot();
    assert_eq!(
        snap["caller-mod"].storage.get("caller_survived").map(Vec::as_slice),
        Some(b"YES".as_slice())
    );
    assert!(host.gameplay_active("caller-mod"));
    assert!(!host.gameplay_active("rust-core"));
}

#[test]
fn max_depth_eight_succeeds_and_nine_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let mut discovery = Discovery::default();
    let mut settings = Settings::default();

    // Create 10 chain nodes: node-0 calls node-1 calls ... calls node-9 (depth 9 -> rejected),
    // and node-0 calls node-1 ... calls node-8 (depth 8 -> succeeds!).
    for i in 0..=9usize {
        let id = format!("node-{i}");
        let code = format!(
            r#"
function on_init()
    mod_interop.export_function("hop", "hop")
    if {i} == 0 then
        local ok8, err8 = mod_interop.call_mod("node-1", "hop", "8")
        assert(ok8 == "reached-8", "depth 8 should succeed, got " .. tostring(ok8) .. " err=" .. tostring(err8 and err8.code))
        local ok9, err9 = mod_interop.call_mod("node-1", "hop", "9")
        assert(ok9 == nil and err9 ~= nil and string.find(err9.message, "denied") ~= nil and string.find(err9.message, "depth limit") ~= nil,
            "depth 9 should be denied, got " .. tostring(ok9) .. " err=" .. tostring(err9 and err9.message))
        storage.set("depth_ok", "PASS")
    end
end
function on_interop_call(caller, fn_name, payload)
    local target_depth = tonumber(payload)
    if {i} == target_depth then
        return "reached-" .. payload
    end
    local next_mod = "node-" .. tostring({i} + 1)
    local res, err = mod_interop.call_mod(next_mod, "hop", payload)
    if res == nil then
        return nil, err.code .. ":" .. err.message
    end
    return res
end
"#
        );
        // Make node-0 load last so node-1..node-9 are all loaded before node-0 runs on_init.
        let extra = if i == 0 {
            let mut s = String::from("[dependencies]\n");
            for j in 1..=9 {
                s.push_str(&format!("node-{j} = \"^1.0\"\n"));
            }
            s
        } else {
            String::new()
        };
        let toml = manifest_toml(
            &id,
            "1.0.0",
            "0.3",
            "luau",
            "main.luau",
            r#""interop.export", "interop.call", "save""#,
            &extra,
        );
        let pkg = write_pkg(tmp.path(), &id, &toml, &[("main.luau", code.as_bytes())]);
        settings.mods.insert(id.clone(), true);
        discovery.packages.insert(id, pkg);
    }

    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    let mut host = Host::new(None, 13, Duration::ZERO).unwrap();
    let failed = host.load_plan(&discovery, &plan, None);
    assert!(failed.is_empty(), "depth test failed: {failed:?}");
    let snap = host.snapshot();
    assert_eq!(
        snap["node-0"].storage.get("depth_ok").map(Vec::as_slice),
        Some(b"PASS".as_slice())
    );
}

#[test]
fn api_non_leak_capability_gating_and_luau_strict_types() {
    let tmp = tempfile::tempdir().unwrap();
    let mut discovery = Discovery::default();
    let mut settings = Settings::default();

    let luau_v02 = br#"
function on_init()
    assert(mod_interop == nil, "mod_interop must not leak to api 0.2 Luau")
    storage.set("ok", "v02-luau")
end
"#;
    let luau_no_perms = br#"
function on_init()
    local ok1, e1 = mod_interop.export_function("x", "")
    assert(ok1 == nil and e1.code == "denied", "expected denied without interop.export")
    local ok2, e2 = mod_interop.call_mod("luau-strict", "x", "hi")
    assert(ok2 == nil and e2.code == "denied", "expected denied without interop.call")
    storage.set("ok", "gated")
end
"#;
    let luau_strict = br#"
function on_init()
    local ok = pcall(function()
        mod_interop.publish_topic("t", 12345)
    end)
    assert(not ok, "expected error for non-string payload")
    storage.set("ok", "luau-strict")
end
"#;

    for (id, api, rt, entry, perms, code) in [
        ("luau-v02", "0.2", "luau", "main.luau", r#""save""#, &luau_v02[..]),
        ("luau-gated", "0.3", "luau", "main.luau", r#""save""#, &luau_no_perms[..]),
        ("luau-strict", "0.3", "luau", "main.luau", r#""interop.export", "save""#, &luau_strict[..]),
    ] {
        let toml = manifest_toml(id, "1.0.0", api, rt, entry, perms, "");
        let pkg = write_pkg(tmp.path(), id, &toml, &[(entry, code)]);
        settings.mods.insert(id.into(), true);
        discovery.packages.insert(id.into(), pkg);
    }

    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    let mut host = Host::new(None, 17, Duration::ZERO).unwrap();
    let failed = host.load_plan(&discovery, &plan, None);
    assert!(failed.is_empty(), "non-leak/gating failures: {failed:?}");
    let snap = host.snapshot();
    assert_eq!(snap["luau-v02"].storage.get("ok").map(Vec::as_slice), Some(b"v02-luau".as_slice()));
    assert_eq!(snap["luau-gated"].storage.get("ok").map(Vec::as_slice), Some(b"gated".as_slice()));
    assert_eq!(snap["luau-strict"].storage.get("ok").map(Vec::as_slice), Some(b"luau-strict".as_slice()));
}

#[test]
fn r1_low_fuel_caller_rejected_without_retiring_target() {
    let tmp = tempfile::tempdir().unwrap();
    let rust_toml = manifest_toml(
        "rust-core",
        "1.0.0",
        "0.3",
        "wasm",
        "p4_fixture.wasm",
        r#""interop.export", "interop.call", "events", "save""#,
        "",
    );
    let caller_code = br#"
function on_init()
    storage.set("calls", "0")
end
function on_config_changed(key)
    if key == "starve" then
        local r, e = mod_interop.call_mod("rust-core", "rust_transform", "low")
        assert(r == nil and e ~= nil and e.code == "failed",
            "expected failed on low fuel, got " .. tostring(r) .. " err=" .. tostring(e and e.code))
        storage.set("starve_result", e.message)
    elseif key == "healthy" then
        local r, e = mod_interop.call_mod("rust-core", "rust_transform", "ok")
        assert(r == "rust(caller-fuel):ok", "target should still be alive: " .. tostring(e and e.message))
        storage.set("healthy_result", r)
    end
end
"#;
    let caller_toml = manifest_toml(
        "caller-fuel",
        "1.0.0",
        "0.3",
        "luau",
        "main.luau",
        r#""interop.call", "save""#,
        "[dependencies]\nrust-core = \"^1.0\"\n",
    );

    let mut discovery = Discovery::default();
    let mut settings = Settings::default();
    discovery.packages.insert(
        "rust-core".into(),
        write_pkg(tmp.path(), "rust-core", &rust_toml, &[("p4_fixture.wasm", P4_RUST_WASM)]),
    );
    discovery.packages.insert(
        "caller-fuel".into(),
        write_pkg(tmp.path(), "caller-fuel", &caller_toml, &[("main.luau", caller_code)]),
    );
    settings.mods.insert("rust-core".into(), true);
    settings.mods.insert("caller-fuel".into(), true);

    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    let mut host = Host::new(None, 23, Duration::ZERO).unwrap();
    let failed = host.load_plan(&discovery, &plan, None);
    assert!(failed.is_empty(), "load failures: {failed:?}");

    // Cap caller's remaining frame fuel strictly below MIN_INTEROP_CALL_FUEL (250_000).
    let caller_idx = host.mods.iter().position(|m| m.id == "caller-fuel").unwrap();
    host.mods[caller_idx].frame_fuel = crate::phase3d::MIN_INTEROP_CALL_FUEL - 50_000;
    host.config_changed("caller-fuel", "starve").unwrap();

    // Target must remain alive and callable once caller has normal fuel again.
    assert!(host.gameplay_active("rust-core"));
    host.mods[caller_idx].frame_fuel = FRAME_FUEL;
    host.config_changed("caller-fuel", "healthy").unwrap();

    let snap = host.snapshot();
    assert!(
        String::from_utf8_lossy(snap["caller-fuel"].storage.get("starve_result").unwrap())
            .contains("insufficient caller fuel")
    );
    assert_eq!(
        snap["caller-fuel"].storage.get("healthy_result").map(Vec::as_slice),
        Some(b"rust(caller-fuel):ok".as_slice())
    );
}

#[test]
fn r1_unsubscribe_v03_suppresses_interop_topic_and_restore_preserves_registry() {
    let tmp = tempfile::tempdir().unwrap();
    let pub_code = br#"
function on_init()
    mod_interop.export_function("ping", "ping")
end
function on_interop_call(caller, fn_name, payload)
    return "pong:" .. payload
end
function on_config_changed(key)
    mod_interop.publish_topic("t.ev", key)
end
"#;
    let sub_code = br#"
local count = 0
function on_init()
    events_v03.subscribe("interop-topic")
    mod_interop.subscribe_topic("pub-mod", "t.ev")
    storage.set("received", "")
end
function on_event_v03(ev)
    if ev.kind == "interop-topic" then
        count = count + 1
        storage.set("received", ev.payload .. ":" .. tostring(count))
    end
end
function on_config_changed(key)
    if key == "unsub_v03" then
        events_v03.unsubscribe("interop-topic")
    elseif key == "call_ping" then
        local r, e = mod_interop.call_mod("pub-mod", "ping", "after-restore")
        assert(r == "pong:after-restore", "call after restore failed: " .. tostring(e and e.message))
        storage.set("post_restore_rpc", r)
    end
end
"#;
    let pub_toml = manifest_toml(
        "pub-mod",
        "1.0.0",
        "0.3",
        "luau",
        "main.luau",
        r#""interop.export", "events", "save""#,
        "",
    );
    let sub_toml = manifest_toml(
        "sub-mod",
        "1.0.0",
        "0.3",
        "luau",
        "main.luau",
        r#""interop.call", "events", "save""#,
        "[dependencies]\npub-mod = \"^1.0\"\n",
    );

    let mut discovery = Discovery::default();
    let mut settings = Settings::default();
    discovery.packages.insert(
        "pub-mod".into(),
        write_pkg(tmp.path(), "pub-mod", &pub_toml, &[("main.luau", pub_code)]),
    );
    discovery.packages.insert(
        "sub-mod".into(),
        write_pkg(tmp.path(), "sub-mod", &sub_toml, &[("main.luau", sub_code)]),
    );
    settings.mods.insert("pub-mod".into(), true);
    settings.mods.insert("sub-mod".into(), true);

    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    let mut host = Host::new(None, 29, Duration::ZERO).unwrap();
    let failed = host.load_plan(&discovery, &plan, None);
    assert!(failed.is_empty(), "load failures: {failed:?}");

    // 1. First topic delivered when subscribed via both mod_interop & events_v03.
    host.config_changed("pub-mod", "msg1").unwrap();
    host.drain_interop_topic_events(None);
    assert_eq!(
        host.snapshot()["sub-mod"].storage.get("received").map(Vec::as_slice),
        Some(b"msg1:1".as_slice())
    );

    // 2. Queue a stale topic, then run Host::restore() (RetireReason::Restore):
    //    stale pending_topics must be purged, while live exports & subscriptions stay intact!
    host.config_changed("pub-mod", "stale-pre-restore").unwrap();
    host.with_scope(|s| assert_eq!(s.interop().pending_topic_len(), 1));
    let saved = host.snapshot();
    host.restore(saved).unwrap();
    host.with_scope(|s| {
        assert_eq!(s.interop().pending_topic_len(), 0, "stale queued topics must be purged on restore");
        assert!(s.interop().has_export("pub-mod", "ping"), "live exports must survive restore");
        assert!(
            s.interop().is_subscribed("sub-mod", "pub-mod", "t.ev"),
            "live subscriptions must survive restore"
        );
    });
    host.drain_interop_topic_events(None);
    assert_eq!(
        host.snapshot()["sub-mod"].storage.get("received").map(Vec::as_slice),
        Some(b"msg1:1".as_slice())
    );

    // Post-restore RPC and pub-sub still work!
    host.config_changed("sub-mod", "call_ping").unwrap();
    assert_eq!(
        host.snapshot()["sub-mod"].storage.get("post_restore_rpc").map(Vec::as_slice),
        Some(b"pong:after-restore".as_slice())
    );

    // 3. Unsubscribing events_v03("interop-topic") suppresses subsequent delivery.
    host.config_changed("sub-mod", "unsub_v03").unwrap();
    host.config_changed("pub-mod", "msg2-suppressed").unwrap();
    host.drain_interop_topic_events(None);
    assert_eq!(
        host.snapshot()["sub-mod"].storage.get("received").map(Vec::as_slice),
        Some(b"msg1:1".as_slice()),
        "unsubscribe_v03(interop-topic) must suppress interop-topic delivery"
    );
}


/// #8186: retiring every mod goes from the last of the load order to the first, so a
/// dependent's `on-shutdown` runs while what it depends on is loaded.
#[test]
fn retiring_every_mod_shuts_dependents_down_before_their_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let perms = r#""interop.call", "events", "save""#;
    let base_code = br#"
function on_init() end
"#;
    let top_code = br#"
function on_shutdown()
    local ids = {}
    for _, m in ipairs(mod_interop.list_loaded_mods()) do
        table.insert(ids, m.mod_id)
    end
    storage.set("at_shutdown", table.concat(ids, " "))
end
"#;
    let mut discovery = Discovery::default();
    let mut settings = Settings::default();
    for (id, extra, code) in [
        ("base-mod", "", &base_code[..]),
        ("top-mod", "[dependencies]\nbase-mod = \"^1.0\"\n", &top_code[..]),
    ] {
        let toml = manifest_toml(id, "1.0.0", "0.3", "luau", "main.luau", perms, extra);
        let pkg = write_pkg(tmp.path(), id, &toml, &[("main.luau", code)]);
        settings.mods.insert(id.into(), true);
        discovery.packages.insert(id.into(), pkg);
    }
    let plan = resolve(&discovery, &settings, &DiscoveryOptions::default(), &[], &[]);
    assert_eq!(plan.order, ["base-mod", "top-mod"]);

    let fixture = super::gameplay_tests::WorldFixture::new();
    let mut game = fixture.game();
    let mut host = Host::new(None, 7, Duration::ZERO).unwrap();
    let failed = host.load_plan_in_game(&discovery, &plan, None, &mut game);
    assert!(failed.is_empty(), "load failures: {failed:?}");

    let saved = host.retire_all_in_game(&mut game);
    let seen = saved["top-mod"].storage.get("at_shutdown").expect("on-shutdown ran");
    assert_eq!(String::from_utf8_lossy(seen), "base-mod top-mod");
}
