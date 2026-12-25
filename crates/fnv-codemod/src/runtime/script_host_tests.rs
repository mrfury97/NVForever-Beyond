use super::{
    gameplay_tests::WorldFixture,
    tests::{fixture, host, visual_manifest},
    *,
};
use crate::{discover, resolve, DiscoveryOptions, Settings};
use fnv_game::{code_mod::Event, game::RunCtx};
use std::{fs, path::Path};
use wasmtime::Trap;

const HELLO: &str = include_str!("../../../../examples/codemods/hello-script/codemod.toml");
const LUA: &str = include_str!("../../../../examples/codemods/hello-script/main.lua");

fn package(path: &Path, manifest: &str, script: &str) -> Package {
    fs::write(path.join("codemod.toml"), manifest).unwrap();
    fs::write(path.join("main.lua"), script).unwrap();
    Package::open(path).unwrap()
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

fn capture_logs() -> (Log, tracing::subscriber::DefaultGuard) {
    // Ensure a process-wide INFO sink is installed before any sibling test
    // can cache `Interest::never()` on a callsite (without enabling TRACE,
    // which slows down Cranelift/Wasmtime).
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_writer(std::io::sink)
        .try_init();
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(log.clone())
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();
    (log, guard)
}

fn add(game: &mut Game<'_>, name: &str) {
    let value = game
        .run_function(
            &XVal::Str(name.into()),
            None,
            vec![XVal::Num(2.0), XVal::Num(3.0)],
            None,
            RunCtx::default(),
        )
        .unwrap();
    assert_eq!(value, XVal::Num(5.0));
}

#[test]
fn hello_script_loads_via_discovery_logs_calls_and_restores_storage() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("codemods/hello-script");
    fs::create_dir_all(&folder).unwrap();
    let pkg = package(&folder, HELLO, LUA);
    let settings = Settings {
        mods: BTreeMap::from([("hello-script".into(), true)]),
        ..Settings::default()
    };
    let options = DiscoveryOptions::default();
    let found = discover(temp.path(), None, &options).unwrap();
    let plan = resolve(&found, &settings, &options, &[], &[]);
    assert_eq!(plan.order, ["hello-script"]);

    let (log, _guard) = capture_logs();
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let initial = Arc::new(Mutex::new(host()));
    assert!(initial
        .lock()
        .unwrap()
        .load_plan_in_game(&found, &plan, None, &mut game)
        .is_empty());
    Host::attach_to_game(Arc::clone(&initial), &mut game);
    game.queue_code_mod_event(Event::GameLoaded);
    game.run_code_mod_stage(None);
    assert!(String::from_utf8_lossy(&log.0.lock().unwrap())
        .contains("codemod[hello-script]: Hello from Lua"));
    add(&mut game, "HelloScript_Add");
    // A handler that names the mod's function registers without a report; a name no code
    // mod has is reported when it is registered (#9501).
    let reports = |game: &fnv_game::Game<'_>| {
        game.events
            .iter()
            .filter(|e| matches!(e.kind, fnv_game::trace::EventKind::ScriptError { .. }))
            .count()
    };
    for (name, told) in [("HelloScript_Add", 0), ("HelloScript_Missing", 1)] {
        let source = format!("Begin Function {{}}\nSetOnHitEventHandler \"{name}\" 1 0\nEnd\n");
        game.run_query(&source, RunCtx::default()).unwrap();
        assert_eq!(reports(&game), told, "{name}");
    }

    let mut header = fnv_save::SaveHeader::new(fnv_save::SaveKind::Quick);
    let mut body = fnv_save::SaveBody::new(game.snapshot(), fnv_save::EngineSnapshot::new());
    initial.lock().unwrap().write_save(&mut header, &mut body);
    let encoded = serde_json::to_vec(&body.codemods).unwrap();
    assert_eq!(body.codemods["hello-script"].storage["calls"], b"1");

    let restored = Arc::new(Mutex::new(host()));
    restored
        .lock()
        .unwrap()
        .restore(serde_json::from_slice(&encoded).unwrap())
        .unwrap();
    restored
        .lock()
        .unwrap()
        .load_package_in_game(&pkg, temp.path(), None, &mut game)
        .unwrap();
    Host::attach_to_game(Arc::clone(&restored), &mut game);
    add(&mut game, "HelloScript_Add");
    assert_eq!(
        restored.lock().unwrap().snapshot()["hello-script"].storage["calls"],
        b"2"
    );
}

#[test]
fn script_mods_keep_separate_state_and_resume_the_saved_random_stream() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let lua = r#"
        function on_config_changed(key)
            storage.set(key, tostring(random.next_u32()))
        end
    "#;
    let a = package(first.path(), HELLO, lua);
    let b = package(
        second.path(),
        &HELLO
            .replace("hello-script", "other-script")
            .replace("\"save\"", "\"save\", \"visual.bones\""),
        lua,
    );
    let mut expected = rng(777, "hello-script", b"gameplay");
    let mut other_expected = rng(777, "other-script", b"gameplay");
    let mut initial = host();
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    initial
        .load_package_in_game(&a, first.path(), None, &mut game)
        .unwrap();
    initial
        .load_package_in_game(&b, second.path(), None, &mut game)
        .unwrap();
    assert!(initial.ticker.is_none());
    initial.config_changed("hello-script", "roll").unwrap();
    assert!(initial.snapshot()["other-script"].storage.is_empty());
    initial.config_changed("other-script", "roll").unwrap();

    let saves = initial.snapshot();
    assert_eq!(
        saves["hello-script"].storage["roll"],
        expected.next_u32().to_string().as_bytes()
    );
    assert_eq!(
        saves["other-script"].storage["roll"],
        other_expected.next_u32().to_string().as_bytes()
    );
    let mut restored = host();
    restored.restore(saves).unwrap();
    restored
        .load_package_in_game(&a, first.path(), None, &mut game)
        .unwrap();
    restored.config_changed("hello-script", "roll").unwrap();
    assert_eq!(
        restored.snapshot()["hello-script"].storage["roll"],
        expected.next_u32().to_string().as_bytes(),
    );
}

#[test]
fn restoring_older_save_resets_script_gameplay_rng_to_fresh_draw() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = package(
        dir.path(),
        HELLO,
        "function on_config_changed(key) storage.set(key, tostring(random.next_u32())) end",
    );
    let fixture = WorldFixture::combat();
    let mut host = host();
    host.load_package_in_game(&pkg, dir.path(), None, &mut fixture.game())
        .unwrap();
    host.config_changed("hello-script", "roll").unwrap();
    let fresh = host.snapshot()["hello-script"].storage["roll"].clone();

    // The older save predates this mod and has no record for its active instance.
    host.restore(BTreeMap::new()).unwrap();
    assert!(host.snapshot()["hello-script"].storage.is_empty());
    host.config_changed("hello-script", "roll").unwrap();
    assert_eq!(host.snapshot()["hello-script"].storage["roll"], fresh);
}

#[test]
fn script_host_measures_the_same_wasmtime_fuel_cutoff() {
    let temp = tempfile::tempdir().unwrap();
    let pkg = package(
        temp.path(),
        HELLO,
        "function on_config_changed(key) while true do end end",
    );
    let mut remaining = Vec::new();
    for _ in 0..3 {
        let mut host = host();
        let fixture = WorldFixture::combat();
        host.load_package_in_game(&pkg, temp.path(), None, &mut fixture.game())
            .unwrap();
        let err = host.config_changed("hello-script", "x").unwrap_err();
        assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap::OutOfFuel));
        assert!(!host.gameplay_active("hello-script"));
        remaining.push(host.mods[0].frame_fuel);
    }
    assert_eq!(remaining, [FRAME_FUEL - CALL_FUEL; 3]);
}

#[test]
fn script_host_permissions_are_enforced_in_the_mod_store() {
    let temp = tempfile::tempdir().unwrap();
    let manifest = HELLO.replace("\"events\", \"script.functions\", \"save\"", "");
    let fixture = WorldFixture::combat();
    let script = "function on_init() globals.set(100, 1) end";
    let pkg = package(temp.path(), &manifest, script);
    let mut host = host();
    let mut game = fixture.game();
    host.check(&pkg)
        .expect("check compiles syntax without running on_init");
    let error = host
        .load_package_in_game(&pkg, temp.path(), None, &mut game)
        .unwrap_err();
    assert!(format!("{error:#}").contains("Denied: permission game.write is required"));
    assert!(!host.gameplay_active("hello-script"));
    assert!(host.snapshot().is_empty());

    let allowed = package(
        temp.path(),
        &manifest.replace("\npermissions = []", "\npermissions = [\"game.write\"]"),
        script,
    );
    let error = host
        .load_package_in_game(&allowed, temp.path(), None, &mut game)
        .unwrap_err();
    assert!(!format!("{error:#}").contains("permission game.write is required"));
}

#[test]
fn script_paths_refuse_escape_junctions_and_oversize_inputs() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("main.lua"), LUA).unwrap();
    let manifest = HELLO.replace("main.lua", "../main.lua");
    assert!(Manifest::parse(&manifest)
        .unwrap_err()
        .to_string()
        .contains("relative .lua, .luau path inside the mod folder"));

    crate::files::link_dir(outside.path(), &root.path().join("linked"));
    let pkg = package(
        root.path(),
        &HELLO.replace("main.lua", "linked/main.lua"),
        LUA,
    );
    let error = host().check(&pkg).unwrap_err();
    assert!(format!("{error:#}").contains("open script \"linked/main.lua\""));

    let oversized = " ".repeat(crate::MAX_SCRIPT_BYTES + 1);
    let pkg = package(root.path(), HELLO, &oversized);
    assert!(format!("{:#}", host().check(&pkg).unwrap_err()).contains("read script \"main.lua\""));
}

#[test]
fn script_check_reports_syntax_and_compiles_chunks_in_manifest_order() {
    let temp = tempfile::tempdir().unwrap();
    let pkg = package(temp.path(), HELLO, "function on_init(");
    let err = host().check(&pkg).unwrap_err();
    assert!(format!("{err:#}").contains("main.lua"));

    let pkg = package(
        temp.path(),
        &HELLO.replace("\"main.lua\"", "\"helper.lua\", \"main.lua\""),
        "function on_init() assert(sum() == 6 and type(sum) == 'function') end",
    );
    fs::write(
        temp.path().join("helper.lua"),
        r#"
        function sum()
            local data = {1, 2, 3}
            local total = 0
            for i = 1, 3 do
                if i == 1 then total = total + data[i]
                elseif not false then total = total + data[i]
                else error("unexpected branch") end
            end
            return total
        end
    "#,
    )
    .unwrap();
    let fixture = WorldFixture::combat();
    host()
        .load_package_in_game(&pkg, temp.path(), None, &mut fixture.game())
        .unwrap();
}

#[test]
fn sdk_wit_matches_host_api() {
    let sdk = include_str!("../../../nvforever-codemod/wit/world.wit");
    let host = include_str!("../../../../schemas/codemod/wit/world.wit");
    assert!(sdk.lines().eq(host.lines()));
}

#[test]
fn script_host_v02_check_loads_and_preserves_01_lua_behavior() {
    let temp = tempfile::tempdir().unwrap();
    let manifest_v02 = HELLO.replace("api = \"0.1\"", "api = \"0.2\"");
    let lua = format!(
        "{LUA}\nfunction on_config_changed(key)\n\
         local changed, err = mod_scope.clear_layer(key)\n\
         assert(err == nil and changed == false)\n\
         end\n"
    );
    let pkg = package(temp.path(), &manifest_v02, &lua);
    let info = host().check(&pkg).unwrap();
    assert!(info
        .imports
        .iter()
        .any(|import| import == "nvforever:api/mod-scope@0.2.0"));

    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let runtime = Arc::new(Mutex::new(host()));
    runtime
        .lock()
        .unwrap()
        .load_package_in_game(&pkg, temp.path(), None, &mut game)
        .unwrap();
    Host::attach_to_game(Arc::clone(&runtime), &mut game);
    add(&mut game, "HelloScript_Add");
    assert_eq!(
        runtime.lock().unwrap().snapshot()["hello-script"].storage["calls"],
        b"1"
    );
    runtime
        .lock()
        .unwrap()
        .config_changed_in_game("hello-script", "absent-layer", &mut game)
        .unwrap();
}

#[test]
fn luau_math_random_rejects_overflow_interval_without_trapping() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"
function on_init()
    local ok, err = pcall(math.random, -1e308, 1e308)
    assert(not ok, "overflow interval must fail cleanly")
    assert(string.find(tostring(err), "interval too large", 1, true) ~= nil, tostring(err))
    local ok2, err2 = pcall(math.random, 1e308)
    assert(not ok2, "huge upper bound must fail cleanly")
    assert(err2 ~= nil)
    local r = math.random(1, 10)
    assert(r >= 1 and r <= 10 and r == math.floor(r))
end
"#;
    let pkg = package(dir.path(), HELLO, script);
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(h.gameplay_active("hello-script"));
}

#[test]
fn js_manifests_are_rejected() {
    let js_runtime = r#"
id = "hello-js"
name = "Hello JS"
version = "0.1.0"
api = "0.1"
runtime = "js"
scripts = ["main.js"]
authors = ["Test"]
license = "MIT"
description = "JS runtime is unsupported"
function-prefix = "HelloJs_"
"#;
    assert!(Manifest::parse(js_runtime).is_err());
    let js_script = js_runtime.replace("runtime = \"js\"", "runtime = \"script-host\"");
    let err = Manifest::parse(&js_script).unwrap_err();
    assert!(err.to_string().contains(".lua, .luau"), "{err:#}");
}

#[test]
fn package_source_admits_luau_aliases_and_rejects_js_bypass() {
    for (runtime, file) in [("luau", "main.luau"), ("script-host", "main.lua")] {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            "id = \"alias-pkg\"\nname = \"Alias\"\nversion = \"0.1.0\"\napi = \"0.1\"\n\
             runtime = \"{runtime}\"\nscripts = [\"{file}\"]\nauthors = [\"T\"]\n\
             license = \"MIT\"\ndescription = \"d\"\nfunction-prefix = \"Alias_\"\n"
        );
        fs::write(dir.path().join("codemod.toml"), &toml).unwrap();
        fs::write(dir.path().join(file), "function on_init() end\n").unwrap();
        let pkg = Package::open(dir.path()).unwrap();
        assert!(
            script_host::PackageSource::read(&pkg, None).is_ok(),
            "{runtime} alias with {file} must read"
        );
        // Hand-built bypass: mutate the public manifest past `Manifest::parse`.
        let mut pkg = Package::open(dir.path()).unwrap();
        fs::write(dir.path().join("main.js"), "function onInit() {}\n").unwrap();
        pkg.manifest.scripts = vec!["main.js".to_string()];
        let err = script_host::PackageSource::read(&pkg, None)
            .err()
            .expect("JavaScript payload must be rejected");
        assert!(err.to_string().contains(".lua"), "{runtime} bypass: {err:#}");
    }
}

#[test]
#[ignore = "run after building the Rust SDK Wasm test fixture"]
fn compiled_rust_sdk_template_handles_game_events_and_vm_calls() {
    let wasm = fs::read(std::env::var_os("NVF_RUST_SDK_COMPONENT").expect("SDK fixture component"))
        .unwrap();
    let manifest = Manifest::parse(include_str!(
        "../../../../templates/codemod-rust-template/codemod.toml"
    ))
    .unwrap();
    let (log, _guard) = capture_logs();
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let host = Arc::new(Mutex::new(host()));
    host.lock()
        .unwrap()
        .load_in_game(&manifest, &wasm, &mut game)
        .unwrap();
    Host::attach_to_game(Arc::clone(&host), &mut game);
    game.queue_code_mod_event(Event::GameLoaded);
    game.run_code_mod_stage(None);
    assert!(String::from_utf8_lossy(&log.0.lock().unwrap()).contains("Hello from the Rust SDK"));
    add(&mut game, "MyMod_Add");
}

#[test]
fn script_mod_requesting_visual_bones_warns_on_load_without_changing_gameplay() {
    let (log, _guard) = capture_logs();
    let dir = tempfile::tempdir().unwrap();
    let manifest = HELLO.replace("\"save\"", "\"save\", \"visual.bones\"");
    let pkg = package(dir.path(), &manifest, LUA);
    assert!(pkg.manifest.permissions.contains("visual.bones"));
    let fixture = WorldFixture::combat();
    let mut game = fixture.game();
    let host = Arc::new(Mutex::new(host()));
    {
        let mut host = host.lock().unwrap();
        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        assert!(host.gameplay_active("hello-script"));
        assert!(!host.visual_active("hello-script"));
        assert!(host.ticker.is_none());
    }
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert_eq!(
        text.matches("visual.bones requested by a script mod")
            .count(),
        1,
        "{text}"
    );
    Host::attach_to_game(Arc::clone(&host), &mut game);
    add(&mut game, "HelloScript_Add");
}

#[test]
fn bundled_luau_uses_dedicated_exception_engine_and_coexists_with_raw_wasm() {
    assert!(!Engine::same(
        engine().unwrap(),
        script_host_engine().unwrap()
    ));
    assert!(Component::new(engine().unwrap(), script_host::bundled()).is_err());
    assert!(script_host::component(script_host_engine().unwrap()).is_ok());

    let dir = tempfile::tempdir().unwrap();
    let manifest = HELLO.replace("\"save\"", "\"save\", \"visual.bones\"");
    let lua = format!(
        "{LUA}\nfunction on_config_changed(k)\n\
         local ok, err = pcall(error, 'boom')\n\
         assert(not ok and string.find(tostring(err), 'boom', 1, true) ~= nil)\n\
         storage.set(k, 'luau-ok')\n\
         end\n"
    );
    let pkg = package(dir.path(), &manifest, &lua);

    let cache_dir = tempfile::tempdir().unwrap();
    let world = WorldFixture::combat();
    let mut game = world.game();
    let h1 = Arc::new(Mutex::new(
        Host::new(
            Some(CacheTrust::ephemeral(cache_dir.path()).unwrap()),
            777,
            Duration::from_secs(123),
        )
        .unwrap(),
    ));
    {
        let mut host = h1.lock().unwrap();
        let info1 = host.check(&pkg).unwrap();
        assert!(!info1.cache_hit);
        let source = script_host::PackageSource::read(&pkg, None).unwrap();
        let (_, info2) = host.prepare(&pkg.manifest, source.borrow()).unwrap();
        assert!(info2.cache_hit);

        host.load_package_in_game(&pkg, dir.path(), None, &mut game)
            .unwrap();
        assert!(host.gameplay_active("hello-script"));
        assert!(!host.visual_active("hello-script"));
        assert!(host.ticker.is_none());

        // Coexist with a raw Wasm visual mod on the same Host: only raw Wasm
        // starts the single raw epoch ticker and runs visual ticks.
        let raw_wasm = fixture("", "", "", "nop", "(loop br 0)");
        host.load(&visual_manifest("raw-mod"), &raw_wasm).unwrap();
        assert!(host.ticker.is_some());
        assert!(host.visual_active("raw-mod"));
        assert!(!host.visual_active("hello-script"));
        host.visual_frame_with_clock(0.016, Duration::from_millis(2), || Duration::ZERO);
        assert!(!host.visual_active("raw-mod"));
        assert!(host.gameplay_active("raw-mod"));
        assert!(host.gameplay_active("hello-script"));

        host.config_changed("hello-script", "exn").unwrap();
        assert_eq!(host.snapshot()["hello-script"].storage["exn"], b"luau-ok");
    }
    Host::attach_to_game(Arc::clone(&h1), &mut game);
    add(&mut game, "HelloScript_Add");

    // A second Host sharing the cache root gets a cache hit on script_host_engine.
    let mut game2 = world.game();
    let h2 = Arc::new(Mutex::new(
        Host::new(
            Some(CacheTrust::ephemeral(cache_dir.path()).unwrap()),
            777,
            Duration::from_secs(123),
        )
        .unwrap(),
    ));
    {
        let mut host = h2.lock().unwrap();
        assert!(host.check(&pkg).unwrap().cache_hit);
        host.load_package_in_game(&pkg, dir.path(), None, &mut game2)
            .unwrap();
        assert!(host.gameplay_active("hello-script"));
    }
    Host::attach_to_game(Arc::clone(&h2), &mut game2);
    add(&mut game2, "HelloScript_Add");
}

#[test]
fn script_host_declared_needs_fail_check_prepare_and_load_before_init() {
    for (runtime, file, api) in [
        ("luau", "main.luau", "0.2"),
        ("script-host", "main.lua", "0.1"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mod_dir = root.path().join("codemods/decl-mod");
        fs::create_dir_all(&mod_dir).unwrap();
        let manifest = format!(
            "id = \"decl-mod\"\nname = \"Declared\"\nversion = \"0.1.0\"\napi = \"{api}\"\n\
             runtime = \"{runtime}\"\nscripts = [\"{file}\"]\nauthors = [\"Test\"]\n\
             license = \"MIT\"\ndescription = \"d\"\npermissions = [\"events\"]\n\
             script-permissions = [\"events\", \"save\"]\nfunction-prefix = \"Decl_\"\n"
        );
        // If `init` or top-level chunk execution ever ran, `init` would register a
        // function or error with "init must not run" instead of failing admission.
        let script = r#"
error("top-level must not run")
function on_init()
    error("init must not run")
end
"#;
        fs::write(mod_dir.join("codemod.toml"), &manifest).unwrap();
        fs::write(mod_dir.join(file), script).unwrap();
        let pkg = Package::open(&mod_dir).unwrap();

        let check_err = host().check(&pkg).unwrap_err();
        let check_msg = format!("{check_err:#}");
        assert!(
            check_msg.contains("script declaration requires permission save"),
            "{runtime}: {check_msg}"
        );
        assert!(
            !check_msg.contains("must not run"),
            "{runtime}: {check_msg}"
        );

        let world = WorldFixture::combat();
        let mut game = world.game();
        let mut h = host();
        let load_err = h
            .load_package_in_game(&pkg, root.path(), None, &mut game)
            .unwrap_err();
        let load_msg = format!("{load_err:#}");
        assert!(
            load_msg.contains("script declaration requires permission save"),
            "{runtime}: {load_msg}"
        );
        assert!(!load_msg.contains("must not run"), "{runtime}: {load_msg}");
        assert!(!h.gameplay_active("decl-mod"));
        assert!(h.snapshot().is_empty());

        let settings = Settings {
            mods: BTreeMap::from([("decl-mod".into(), true)]),
            ..Settings::default()
        };
        let options = DiscoveryOptions::default();
        let found = discover(root.path(), None, &options).unwrap();
        let plan = resolve(&found, &settings, &options, &[], &[]);
        assert_eq!(plan.order, ["decl-mod"]);
        let failed = h.load_plan_in_game(&found, &plan, None, &mut game);
        assert!(
            failed["decl-mod"].contains("script declaration requires permission save"),
            "{runtime}: {:?}",
            failed
        );
        assert!(!h.gameplay_active("decl-mod"));

        // Granting the declared capability allows check and load when script init is valid.
        let granted_manifest = manifest.replace(
            "permissions = [\"events\"]",
            "permissions = [\"events\", \"save\"]",
        );
        fs::write(mod_dir.join("codemod.toml"), &granted_manifest).unwrap();
        fs::write(
            mod_dir.join(file),
            "function on_init() storage.set('ok', '1') end\n",
        )
        .unwrap();
        let granted_pkg = Package::open(&mod_dir).unwrap();
        h.check(&granted_pkg).unwrap();
        h.load_package_in_game(&granted_pkg, root.path(), None, &mut game)
            .unwrap();
        assert!(h.gameplay_active("decl-mod"));
        assert_eq!(h.snapshot()["decl-mod"].storage["ok"], b"1");
    }
}

#[test]
fn script_host_rejected_reload_preserves_running_guest_and_registrations() {
    let temp = tempfile::tempdir().unwrap();
    let pkg = package(temp.path(), HELLO, LUA);
    let world = WorldFixture::combat();
    let mut game = world.game();
    let runtime = Arc::new(Mutex::new(host()));
    {
        let mut h = runtime.lock().unwrap();
        h.load_package_in_game(&pkg, temp.path(), None, &mut game)
            .unwrap();
        assert_eq!(
            h.scope_owner("hello-script", TierKind::Gameplay)
                .unwrap()
                .generation,
            InstanceGeneration(1)
        );
    }
    Host::attach_to_game(Arc::clone(&runtime), &mut game);
    add(&mut game, "HelloScript_Add");

    // Add an ungranted declared need to `script-permissions`; reload must fail in
    // `prepare` before retiring generation 1 or clearing its registrations.
    let ungranted = HELLO.replace(
        "script-permissions = [\"events\", \"script.functions\", \"save\"]",
        "script-permissions = [\"events\", \"script.functions\", \"save\", \"game.write\"]",
    );
    let bad_pkg = package(temp.path(), &ungranted, LUA);
    {
        let mut h = runtime.lock().unwrap();
        let err = h.reload_in_game(&bad_pkg, &mut game).unwrap_err();
        assert!(
            format!("{err:#}").contains("script declaration requires permission game.write"),
            "{err:#}"
        );
        assert!(h.gameplay_active("hello-script"));
        assert_eq!(
            h.scope_owner("hello-script", TierKind::Gameplay)
                .unwrap()
                .generation,
            InstanceGeneration(1)
        );
        assert_eq!(h.snapshot()["hello-script"].storage["calls"], b"1");
    }
    add(&mut game, "HelloScript_Add");
    assert_eq!(
        runtime.lock().unwrap().snapshot()["hello-script"].storage["calls"],
        b"2"
    );

    // Granting the declared need allows reload and preserves saved storage.
    let granted = ungranted.replace(
        "\npermissions = [\"events\", \"script.functions\", \"save\"]",
        "\npermissions = [\"events\", \"script.functions\", \"save\", \"game.write\"]",
    );
    let good_pkg = package(temp.path(), &granted, LUA);
    let mut h = runtime.lock().unwrap();
    h.reload_in_game(&good_pkg, &mut game).unwrap();
    assert_eq!(
        h.scope_owner("hello-script", TierKind::Gameplay)
            .unwrap()
            .generation,
        InstanceGeneration(2)
    );
    assert_eq!(h.snapshot()["hello-script"].storage["calls"], b"2");
}

#[test]
fn manifest_and_prepare_validate_script_permissions_tokens_and_runtime() {
    let wasm_with_script_perms = format!(
        "{}\nscript-permissions = [\"save\"]",
        super::tests::MANIFEST
    );
    let err = Manifest::parse(&wasm_with_script_perms).unwrap_err();
    assert!(
        err.to_string()
            .contains("script-permissions require runtime = \"script-host\" or \"luau\""),
        "{err:#}"
    );

    for (api, bad_token, expected) in [
        ("0.1", "net.bogus", "unknown permission"),
        ("0.1", "net.http", "requires api = \"0.4\""),
        ("0.1", "vfx.draw", "requires api = \"0.2\""),
        ("0.1", "weather.write", "requires api = \"0.2\""),
    ] {
        let toml = HELLO
            .replace("api = \"0.1\"", &format!("api = \"{api}\""))
            .replace(
                "script-permissions = [\"events\", \"script.functions\", \"save\"]",
                &format!("script-permissions = [\"{bad_token}\"]"),
            );
        let err = Manifest::parse(&toml).unwrap_err();
        assert!(
            err.to_string().contains(expected),
            "{api} / {bad_token}: {err:#}"
        );
    }

    // Mutated-manifest bypasses past `Manifest::parse` are caught at `prepare`/`check`/`load`.
    let dir = tempfile::tempdir().unwrap();
    let mut pkg = package(dir.path(), HELLO, LUA);
    pkg.manifest.script_permissions.insert("game.write".into());
    let err = host().check(&pkg).unwrap_err();
    assert!(
        format!("{err:#}").contains("script declaration requires permission game.write"),
        "{err:#}"
    );

    let mut invalid_pkg = package(dir.path(), HELLO, LUA);
    invalid_pkg
        .manifest
        .script_permissions
        .insert("net.bogus".into());
    let err = host().check(&invalid_pkg).unwrap_err();
    assert!(format!("{err:#}").contains("unknown permission"), "{err:#}");

    let mut wasm_manifest = Manifest::parse(super::tests::MANIFEST).unwrap();
    wasm_manifest.script_permissions.insert("save".into());
    let empty_wasm = super::tests::fixture("", "", "", "", "");
    let err = host().load(&wasm_manifest, &empty_wasm).unwrap_err();
    assert!(
        format!("{err:#}")
            .contains("script-permissions require runtime = \"script-host\" or \"luau\""),
        "{err:#}"
    );
}

#[test]
fn script_host_v02_declared_needs_and_undeclared_calls_enforce_active_capabilities() {
    for token in ["weather.write", "combat.write", "vehicles.control"] {
        let root = tempfile::tempdir().unwrap();
        let mod_dir = root.path().join("codemods/v02-decl");
        fs::create_dir_all(&mod_dir).unwrap();
        let manifest = format!(
            "id = \"v02-decl\"\nname = \"V02 Decl\"\nversion = \"0.1.0\"\napi = \"0.2\"\n             runtime = \"luau\"\nscripts = [\"main.luau\"]\nauthors = [\"Test\"]\n             license = \"MIT\"\ndescription = \"d\"\npermissions = [\"events\"]\n             script-permissions = [\"{token}\"]\nfunction-prefix = \"V2D_\"\n"
        );
        let script = r#"
error("top-level must not run")
function on_init()
    error("init must not run")
end
"#;
        fs::write(mod_dir.join("codemod.toml"), &manifest).unwrap();
        fs::write(mod_dir.join("main.luau"), script).unwrap();
        let pkg = Package::open(&mod_dir).unwrap();

        let check_err = format!("{:#}", host().check(&pkg).unwrap_err());
        assert!(
            check_err.contains(&format!("script declaration requires permission {token}")),
            "{token}: {check_err}"
        );
        assert!(!check_err.contains("must not run"), "{token}: {check_err}");

        let world = WorldFixture::combat();
        let mut game = world.game();
        let mut h = host();
        let load_err = format!(
            "{:#}",
            h.load_package_in_game(&pkg, root.path(), None, &mut game)
                .unwrap_err()
        );
        assert!(
            load_err.contains(&format!("script declaration requires permission {token}")),
            "{token}: {load_err}"
        );
        assert!(!load_err.contains("must not run"), "{token}: {load_err}");
        assert!(!h.gameplay_active("v02-decl"));

        let settings = Settings {
            mods: BTreeMap::from([("v02-decl".into(), true)]),
            ..Settings::default()
        };
        let options = DiscoveryOptions::default();
        let found = discover(root.path(), None, &options).unwrap();
        let plan = resolve(&found, &settings, &options, &[], &[]);
        let failed = h.load_plan_in_game(&found, &plan, None, &mut game);
        assert!(
            failed["v02-decl"].contains(&format!("script declaration requires permission {token}")),
            "{token}: {failed:?}"
        );
    }

    // Granting active `weather.write` admits check and real Phase 2A execution,
    // while omitting both declaration and grant passes check and denies dynamically at runtime.
    let dir = tempfile::tempdir().unwrap();
    let granted_toml = r#"id = "v02-weather"
name = "V02 Weather"
version = "0.1.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "d"
permissions = ["weather.write"]
script-permissions = ["weather.write"]
function-prefix = "V2W_"
"#;
    let weather_lua = r#"
function on_init()
    local ok, err = weather.set_layer(
        { name = "storm", priority = 1, weight = 1.0, mode = "override" },
        { fog_density = 0.5 }
    )
    assert(ok, err and err.message)
    local st, st_err = weather.get_state()
    assert(st ~= nil and st_err == nil)
end
"#;
    fs::write(dir.path().join("codemod.toml"), granted_toml).unwrap();
    fs::write(dir.path().join("main.luau"), weather_lua).unwrap();
    let granted_pkg = Package::open(dir.path()).unwrap();
    let p2a = Arc::new(crate::phase2a::RecordingPhase2aHost::default());
    let world = WorldFixture::combat();
    let mut game = world.game();
    let mut h = host();
    h.set_phase2a_host(Arc::clone(&p2a) as Arc<dyn crate::phase2a::Phase2aHost>)
        .unwrap();
    h.check(&granted_pkg).unwrap();
    h.load_package_in_game(&granted_pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(h.gameplay_active("v02-weather"));
    assert!(
        p2a.take_commands()
            .iter()
            .any(|c| matches!(c, crate::phase2a::Phase2aCommand::SetWeatherLayer { .. })),
        "expected SetWeatherLayer command when weather.write is granted"
    );

    let dyn_dir = tempfile::tempdir().unwrap();
    fs::write(
        dyn_dir.path().join("codemod.toml"),
        r#"id = "v02-weather-dyn"
name = "V02 Weather Dyn"
version = "0.1.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "d"
permissions = []
function-prefix = "V2Wd_"
"#,
    )
    .unwrap();
    fs::write(
        dyn_dir.path().join("main.luau"),
        r#"
function on_init()
    local st, err = weather.get_state()
    assert(st == nil and err ~= nil and err.code == "denied", "expected runtime denial")
end
"#,
    )
    .unwrap();
    let dyn_pkg = Package::open(dyn_dir.path()).unwrap();
    h.check(&dyn_pkg).unwrap();
    h.load_package_in_game(&dyn_pkg, dyn_dir.path(), None, &mut game)
        .unwrap();
    assert!(h.gameplay_active("v02-weather-dyn"));
}
#[test]
fn luau_v031_script_call_reaches_get_pos() {
    // #8471: `api = "0.3.1"` is newer than 0.2, so the `script.call` binding
    // (gated on "0.2 or newer") must be present and able to reach the gameplay
    // catalogue. Before the fix the gate was an exact `== "0.2"` list, so a 0.3.1
    // mod lost `script.call`; this test fails if that regresses.
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "v031-getpos"
name = "V031 GetPos"
version = "0.1.0"
api = "0.3.1"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "script.call reaches GetPos on 0.3.1"
permissions = ["game.write", "save"]
function-prefix = "V31Gp_"
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
function on_init()
    assert(type(script) == "table" and type(script.call) == "function",
        "script.call must be bound on 0.3.1")
    local x, err = script.call("GetPos", 0x14, { "X" })
    assert(x ~= nil and err == nil, "GetPos X failed: " .. tostring(err and err.message))
    assert(type(x) == "number", "GetPos X must return a number, got " .. type(x))
    storage.set("pos-x", tostring(x))
end
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(h.gameplay_active("v031-getpos"));
    // The player sits at the origin in the fixture, so GetPos X is 0.
    assert_eq!(h.snapshot()["v031-getpos"].storage["pos-x"], b"0");
}

#[test]
fn luau_v04_inherits_v02_content_api() {
    // #8471: `api = "0.4"` is newer than 0.2, so the 0.2 `content` API (installed
    // on "0.2 or newer") must be present and usable. Before the fix the gate was
    // an exact `== "0.2"` list, so a 0.4 mod lost `content`; this test fails if
    // that regresses.
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "v04-content"
name = "V04 Content"
version = "0.1.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "0.4 inherits the 0.2 content API"
permissions = ["content.define", "save"]
function-prefix = "V4Ct_"
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
function on_init()
    assert(type(content) == "table", "content must be bound on 0.4")
    local res, err = content.define_misc({ key = "v04_misc", name = "V04 Misc" })
    assert(res ~= nil and err == nil,
        "define_misc failed: " .. tostring(err and err.message))
    storage.set("defined", "1")
end
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(h.gameplay_active("v04-content"));
    assert_eq!(h.snapshot()["v04-content"].storage["defined"], b"1");
}


#[test]
fn luau_v04_inherits_v031_bindings() {
    // #8471: `api = "0.4"` is newer than 0.3.1, so the 0.3.1 bindings (installed on
    // "0.3.1 or newer") must be present. `audio.play_voice_with_lip` is added only by
    // the 0.3.1 install, so a 0.4 mod losing it is the exact-match bug this fixes.
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("codemod.toml"),
        r#"id = "v04-v031"
name = "V04 V031"
version = "0.1.0"
api = "0.4"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "0.4 inherits the 0.3.1 bindings"
permissions = ["save"]
function-prefix = "V4V31_"
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("main.luau"),
        r#"
function on_init()
    assert(type(audio) == "table", "audio must be bound on 0.4")
    assert(type(audio.play_voice_with_lip) == "function",
        "play_voice_with_lip (0.3.1) must be bound on 0.4")
    storage.set("v031", "1")
end
"#,
    )
    .unwrap();
    let pkg = Package::open(dir.path()).unwrap();
    let world = WorldFixture::new();
    let mut game = world.game();
    let mut h = host();
    h.load_package_in_game(&pkg, dir.path(), None, &mut game)
        .unwrap();
    assert!(h.gameplay_active("v04-v031"));
    assert_eq!(h.snapshot()["v04-v031"].storage["v031"], b"1");
}
