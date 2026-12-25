use super::*;
use wasmtime::Trap;

pub(super) const MANIFEST: &str = r#"
id = "hello"
name = "Hello"
version = "1.0.0"
api = "0.1"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "Synthetic component"
function-prefix = "Hello_"
"#;

pub(super) fn fixture(
    imports: &str,
    body: &str,
    init: &str,
    gameplay: &str,
    visual: &str,
) -> Vec<u8> {
    wat::parse_str(format!(
        r#"
        (component
          {imports}
          (core module $guest
            (memory (export "mem") 1)
            {body}
            (func (export "init") (result i32) {init} i32.const 0)
            (func (export "config") (param i32 i32) {gameplay})
            (func (export "visual") (param f32) {visual})
            (func (export "shutdown"))
            (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 256))
          (core instance $guest-instance (instantiate $guest))
          (alias core export $guest-instance "mem" (core memory $mem))
          (alias core export $guest-instance "realloc" (core func $realloc))
          (func (export "init") (result (result (error string)))
             (canon lift (core func $guest-instance "init") (memory $mem)))
          (func (export "on-config-changed") (param "key" string)
             (canon lift (core func $guest-instance "config") (memory $mem) (realloc $realloc)))
          (func (export "on-visual-tick") (param "dt" f32)
             (canon lift (core func $guest-instance "visual")))
          (func (export "on-shutdown") (canon lift (core func $guest-instance "shutdown"))))
    "#
    ))
    .unwrap()
}

pub(super) fn host() -> Host {
    Host::new(None, 777, Duration::from_secs(123)).unwrap()
}

#[test]
fn refuses_ungranted_interface_before_execution() {
    let component = fixture(
        r#"(import "nvforever:api/storage@0.1.0" (instance))"#,
        "",
        "",
        "",
        "",
    );
    let manifest = Manifest::parse(MANIFEST).unwrap();
    let error = host().load(&manifest, &component).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("interface storage requires permission save"),
        "{error:#}"
    );
    let manifest = Manifest::parse(&format!("{MANIFEST}\npermissions = [\"save\"]")).unwrap();
    host().load(&manifest, &component).unwrap();
}

#[test]
fn memory_growth_exhaustion_traps_and_disables_mod() {
    let component = fixture("", "", "", "i32.const 512 memory.grow drop", "");
    let mut host = host();
    host.load(&Manifest::parse(MANIFEST).unwrap(), &component)
        .unwrap();
    let error = host.config_changed("hello", "x").unwrap_err();
    assert!(
        format!("{error:?}").contains("linear memory limit"),
        "{error:?}"
    );
    assert!(!host.gameplay_active("hello"));
}

#[test]
fn gameplay_trap_disables_only_offender() {
    let mut host = host();
    let trap = fixture("", "", "", "unreachable", "");
    let ok = fixture("", "", "", "", "");
    let other = Manifest::parse(&MANIFEST.replace("\"hello\"", "\"other\"")).unwrap();
    host.load(&Manifest::parse(MANIFEST).unwrap(), &trap)
        .unwrap();
    host.load(&other, &ok).unwrap();
    let error = host.config_changed("hello", "x").unwrap_err();
    assert!(error.downcast_ref::<Trap>().is_some());
    assert!(!host.gameplay_active("hello"));
    assert_eq!(host.config_changed("hello", "x").unwrap(), None);
    assert!(host.config_changed("other", "x").unwrap().is_some());
}

#[test]
fn gameplay_fuel_cutoff_and_frame_budget_are_deterministic() {
    let manifest = Manifest::parse(MANIFEST).unwrap();
    let wasm = fixture("", "", "", "(loop br 0)", "");
    let mut remainders = Vec::new();
    for _ in 0..3 {
        let mut host = host();
        host.load(&manifest, &wasm).unwrap();
        let error = host.config_changed("hello", "x").unwrap_err();
        assert_eq!(error.downcast_ref::<Trap>(), Some(&Trap::OutOfFuel));
        assert!(!host.gameplay_active("hello"));
        remainders.push(host.mods[0].frame_fuel);
    }
    assert_eq!(remainders, [FRAME_FUEL - CALL_FUEL; 3]);

    let wasm = fixture("", "", "", "nop", "");
    let mut host = host();
    host.load(&manifest, &wasm).unwrap();
    let cost = host.config_changed("hello", "x").unwrap().unwrap();
    assert!(cost > 0);
    // Wasmtime requires fuel to remain when its last check runs.
    host.mods[0].frame_fuel = cost + 1;
    assert_eq!(host.config_changed("hello", "x").unwrap(), Some(cost));
    assert_eq!(host.mods[0].frame_fuel, 1);
    host.begin_frame(GameTime {
        frame: 1,
        ..GameTime::default()
    });
    assert_eq!(host.mods[0].frame_fuel, FRAME_FUEL);
    host.mods[0].frame_fuel = 0;
    host.begin_frame(GameTime {
        frame: 1,
        ..GameTime::default()
    });
    assert!(host
        .config_changed("hello", "x")
        .unwrap_err()
        .to_string()
        .contains("frame fuel"));
}

#[test]
fn reactivated_guest_keeps_remaining_fuel_until_next_frame() {
    let manifest = Manifest::parse(MANIFEST).unwrap();
    let wasm = fixture("", "", "", "nop", "");
    let mut host = host();
    host.load(&manifest, &wasm).unwrap();
    host.mods[0].frame_fuel = 500;
    assert!(host.unload("hello").unwrap());
    let remaining = host.mods[0].frame_fuel;
    host.load_impl(
        &manifest,
        script_host::Source::wasm(&manifest, &wasm).unwrap(),
        None,
        Default::default(),
        true,
        |engine| TICKERS.acquire(engine),
    ).unwrap();
    assert_eq!(host.mods[0].frame_fuel, remaining);
    host.begin_frame(GameTime::default());
    assert_eq!(host.mods[0].frame_fuel, remaining);
    host.begin_frame(GameTime { frame: 1, ..GameTime::default() });
    assert_eq!(host.mods[0].frame_fuel, FRAME_FUEL);
}

#[test]
#[ignore = "wall-clock epoch calibration on the target machine"]
fn visual_epoch_timeout_preserves_gameplay_and_guest_memory() {
    let manifest =
        Manifest::parse(&format!("{MANIFEST}\npermissions = [\"visual.bones\"]")).unwrap();
    let wasm = fixture(
        "",
        "",
        "i32.const 128 i32.const 5 i32.store",
        "i32.const 128 i32.load i32.const 5 i32.ne if unreachable end",
        "i32.const 128 i32.const 6 i32.store (loop br 0)",
    );
    let mut timings = Vec::new();
    for _ in 0..5 {
        let mut host = host();
        host.load(&manifest, &wasm).unwrap();
        let mut slot = host.mods[0].visual.lock().unwrap();
        let start = Instant::now();
        let error = {
            let _epoch = host.ticker.as_ref().unwrap().enter();
            slot.as_mut()
                .unwrap()
                .call_visual(0.016, VISUAL_EPOCHS)
                .unwrap_err()
        };
        timings.push(start.elapsed());
        assert_eq!(error.downcast_ref::<Trap>(), Some(&Trap::Interrupt));
        drop(slot);
        assert!(host.gameplay_active("hello"));
        assert!(host.config_changed("hello", "x").unwrap().is_some());
    }
    // The OS can preempt a test thread, especially in shared CI. Check the
    // shortest trial against the two-epoch window and report all measurements.
    eprintln!("visual epoch trials: {timings:?}");
    let fastest = *timings.iter().min().unwrap();
    assert!(
        fastest >= EPOCH_PERIOD && fastest <= EPOCH_PERIOD * 3,
        "{timings:?}"
    );
}

pub(super) fn visual_manifest(id: &str) -> Manifest {
    Manifest::parse(
        &format!("{MANIFEST}\npermissions = [\"visual.bones\"]")
            .replace("\"hello\"", &format!("\"{id}\"")),
    )
    .unwrap()
}

#[test]
fn visual_trap_and_epoch_interruption_preserve_gameplay() {
    for end in ["unreachable", "(loop br 0)"] {
        let wasm = fixture(
            "",
            "",
            "i32.const 128 i32.const 5 i32.store",
            "i32.const 128 i32.load i32.const 5 i32.ne if unreachable end",
            &format!("i32.const 128 i32.const 6 i32.store {end}"),
        );
        let mut host = host();
        host.load(&visual_manifest("hello"), &wasm).unwrap();
        let rng = serde_json::to_vec(&host.random_state("hello").unwrap()).unwrap();
        let used = host.config_changed("hello", "x").unwrap();
        let fuel = host.mods[0].frame_fuel;
        host.visual_frame_with_clock(0.016, Duration::from_millis(2), || Duration::ZERO);
        assert!(!host.visual_active("hello"));
        assert!(host.gameplay_active("hello"));
        assert_eq!(host.mods[0].frame_fuel, fuel);
        assert_eq!(
            serde_json::to_vec(&host.random_state("hello").unwrap()).unwrap(),
            rng
        );
        assert_eq!(host.config_changed("hello", "x").unwrap(), used);
    }
}

#[test]
fn ticker_start_failure_keeps_gameplay_initialized() {
    let mut host = host();
    let wasm = fixture(
        "",
        "",
        "i32.const 128 i32.const 5 i32.store",
        "i32.const 128 i32.load i32.const 5 i32.ne if unreachable end",
        "",
    );
    host.load_with_ticker(&visual_manifest("hello"), &wasm, |_| {
        bail!("injected ticker startup error")
    })
    .unwrap();
    assert!(host.ticker.is_none());
    assert!(!host.visual_active("hello"));
    assert!(host.config_changed("hello", "x").unwrap().is_some());
}

#[test]
fn visual_and_gameplay_share_memory_and_gameplay_keeps_priority() {
    let manifest = || {
        Manifest::parse(&format!(
            "{MANIFEST}\npermissions = [\"visual.bones\"]\n[limits]\nmemory-mb = 1"
        ))
        .unwrap()
    };
    for visual in ["i32.const 5 memory.grow drop", ""] {
        let mut host = host();
        // Memory, not time: a busy machine must not stop the empty tick (#7120).
        host.visual_epochs = u64::MAX / 2;
        let wasm = fixture(
            "",
            "",
            "i32.const 5 memory.grow drop",
            "i32.const 10 memory.grow drop",
            visual,
        );
        host.load(&manifest(), &wasm).unwrap();
        let total = Arc::clone(
            &host.mods[0]
                .gameplay
                .as_ref()
                .unwrap()
                .store
                .data()
                .limits
                .total,
        );
        // Init runs once in each tier and grows one page to six in each store.
        let page = 64 * 1024;
        assert_eq!(total.used.load(Ordering::Relaxed), 12 * page);
        host.visual_frame_with_clock(0.016, Duration::from_millis(2), || Duration::ZERO);
        assert_eq!(host.visual_active("hello"), visual.is_empty());
        assert_eq!(
            total.used.load(Ordering::Relaxed),
            if visual.is_empty() {
                12 * page
            } else {
                6 * page
            }
        );
        host.config_changed("hello", "x").unwrap();
        assert!(!host.visual_active("hello"));
        assert_eq!(total.used.load(Ordering::Relaxed), 16 * page);
        host.shutdown();
        assert_eq!(total.used.load(Ordering::Relaxed), 0);
    }

    let mut host = host();
    let wasm = fixture("", "", "i32.const 8 memory.grow drop", "", "");
    host.load(&manifest(), &wasm).unwrap();
    assert!(
        !host.visual_active("hello"),
        "the second init must respect the shared cap"
    );
    assert!(host.config_changed("hello", "x").unwrap().is_some());
}

#[test]
fn visual_budget_skips_and_rotates_between_mods() {
    let wasm = fixture("", "", "", "", "unreachable");
    let mut host = host();
    for id in ["hello", "other"] {
        host.load(&visual_manifest(id), &wasm).unwrap();
    }
    host.visual_frame_with_clock(0.016, Duration::ZERO, || Duration::ZERO);
    assert!(host.visual_active("hello") && host.visual_active("other"));
    let times = [Duration::ZERO, Duration::from_micros(1500)];
    let mut times = times.into_iter();
    host.visual_frame_with_clock(0.016, Duration::from_millis(2), || times.next().unwrap());
    assert!(!host.visual_active("other"));
    assert!(host.visual_active("hello"));
    assert!(times.next().is_none());
}

#[test]
fn random_state_round_trips_and_is_mod_local() {
    let wasm = fixture("", "", "", "", "");
    let mut host = host();
    host.load(&Manifest::parse(MANIFEST).unwrap(), &wasm)
        .unwrap();
    let mut expected = host.random_state("hello").unwrap();
    let serialized = serde_json::to_vec(&expected).unwrap();
    let actual = random::Host::next_u32(host.mods[0].gameplay.as_mut().unwrap().store.data_mut())
        .unwrap();
    assert_eq!(actual, expected.next_u32());
    let restored = serde_json::from_slice(&serialized).unwrap();
    assert!(host.restore_random("hello", restored));
    assert_eq!(
        actual,
        random::Host::next_u32(host.mods[0].gameplay.as_mut().unwrap().store.data_mut()).unwrap()
    );
    assert_ne!(
        rng(777, "other", b"gameplay").next_u32(),
        rng(777, "hello", b"gameplay").next_u32()
    );
}

#[test]
fn precompiled_cache_tracks_bytes_and_rejects_modified_entries() {
    let root = tempfile::tempdir().unwrap();
    let one = fixture("", "", "", "", "");
    let two = fixture("", "", "", "", "nop");
    let cache = Cache::open(CacheTrust::ephemeral(root.path()).unwrap()).unwrap();
    let engine = engine().unwrap();
    assert!(!cache.compile(engine, &one).unwrap().1);
    assert!(
        Cache::open(CacheTrust::ephemeral(root.path()).unwrap())
            .unwrap()
            .compile(engine, &one)
            .unwrap()
            .1
    );
    let directory = root.path().join("codemods");
    let entry = std::fs::read_dir(directory)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut native = std::fs::read(&entry).unwrap();
    let last = native.len() - 1;
    native[last] ^= 1;
    std::fs::write(entry, native).unwrap();
    assert!(!cache.compile(engine, &one).unwrap().1);
    assert!(!cache.compile(engine, &two).unwrap().1);
    let no_fuel = Engine::new(&engine_config(false, false)).unwrap();
    assert!(!cache.compile(&no_fuel, &one).unwrap().1);
}

/// #6194: with its key kept outside the cache, a later start (a new `CacheTrust` reading
/// the key file) takes the compiled code; an entry written under another key is rebuilt.
#[test]
fn persistent_cache_key_reuses_entries_across_starts() {
    use crate::cache::KEY_FILE;
    let root = tempfile::tempdir().unwrap();
    let keys = tempfile::tempdir().unwrap();
    let key_dir = keys.path().join("keys");
    let wasm = fixture("", "", "", "", "");
    let engine = engine().unwrap();
    let start = || Cache::open(CacheTrust::persistent(root.path(), &key_dir).unwrap()).unwrap();
    assert!(
        !start().compile(engine, &wasm).unwrap().1,
        "the first start compiles"
    );
    let key = std::fs::read(key_dir.join(KEY_FILE)).unwrap();
    assert_eq!(key.len(), 32);
    assert!(
        start().compile(engine, &wasm).unwrap().1,
        "a later start reuses the entry"
    );
    assert_eq!(
        std::fs::read(key_dir.join(KEY_FILE)).unwrap(),
        key,
        "the key is kept"
    );

    let other_keys = tempfile::tempdir().unwrap();
    let other =
        Cache::open(CacheTrust::persistent(root.path(), other_keys.path()).unwrap()).unwrap();
    assert!(
        !other.compile(engine, &wasm).unwrap().1,
        "another key's entry is a miss"
    );
    assert!(other.compile(engine, &wasm).unwrap().1);
    assert!(
        !start().compile(engine, &wasm).unwrap().1,
        "the entry was replaced under the other key"
    );

    // The host takes the same trust: a host for a new game start hits the cache.
    let host = Host::new(
        Some(CacheTrust::persistent(root.path(), &key_dir).unwrap()),
        0,
        Duration::ZERO,
    )
    .unwrap();
    assert!(
        host.cache
            .as_ref()
            .unwrap()
            .compile(engine, &wasm)
            .unwrap()
            .1
    );
}

#[test]
fn persistent_cache_key_refuses_a_key_the_cache_could_supply() {
    use crate::cache::KEY_FILE;
    let root = tempfile::tempdir().unwrap();
    // Inside the cache folder, or the cache folder itself: refused before anything is read.
    assert!(CacheTrust::persistent(root.path(), root.path()).is_err());
    assert!(CacheTrust::persistent(root.path(), &root.path().join("codemods")).is_err());
    assert!(!root.path().join(KEY_FILE).exists());

    let keys = tempfile::tempdir().unwrap();
    std::fs::write(keys.path().join(KEY_FILE), [7; 31]).unwrap();
    assert!(
        CacheTrust::persistent(root.path(), keys.path()).is_err(),
        "a short key"
    );
    std::fs::write(keys.path().join(KEY_FILE), [7; 33]).unwrap();
    assert!(
        CacheTrust::persistent(root.path(), keys.path()).is_err(),
        "a long key"
    );
    assert_eq!(
        std::fs::read(keys.path().join(KEY_FILE)).unwrap(),
        [7; 33],
        "a bad key is left as it is"
    );

    std::fs::write(keys.path().join(KEY_FILE), [7; 32]).unwrap();
    assert!(CacheTrust::persistent(root.path(), keys.path()).is_ok());
    let alias = keys.path().join("alias");
    std::fs::hard_link(keys.path().join(KEY_FILE), &alias).unwrap();
    assert!(
        CacheTrust::persistent(root.path(), keys.path()).is_err(),
        "a hard-linked key"
    );
    std::fs::remove_file(alias).unwrap();

    let links = tempfile::tempdir().unwrap();
    let linked = links.path().join("linked-keys");
    crate::files::link_dir(keys.path(), &linked);
    assert!(
        CacheTrust::persistent(root.path(), &linked).is_err(),
        "a linked key folder"
    );
}

#[test]
fn cache_rejects_cache_supplied_keys_linked_paths_and_oversize_entries() {
    use crate::cache::MAX_CACHE_BYTES;
    use crate::files::link_dir;
    let root = tempfile::tempdir().unwrap();
    let original = fixture("", "", "", "", "");
    let forged_key = [2; 32];
    let trusted = Cache::open(CacheTrust::ephemeral(root.path()).unwrap()).unwrap();
    let engine = engine().unwrap();
    assert!(!trusted.compile(engine, &original).unwrap().1);
    assert!(trusted.compile(engine, &original).unwrap().1);
    std::fs::write(root.path().join("codemods.key"), forged_key).unwrap();
    let native = std::fs::read_dir(root.path().join("codemods"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();

    // Present a genuine native artifact with an attacker-chosen MAC and a
    // matching key file beside the cache. The safe API ignores that key.
    let mut forged = std::fs::read(&native).unwrap();
    let mut mac = <hmac::Hmac<Sha256> as hmac::Mac>::new_from_slice(&forged_key).unwrap();
    hmac::Mac::update(
        &mut mac,
        &hex::decode(native.file_name().unwrap().to_str().unwrap()).unwrap(),
    );
    hmac::Mac::update(&mut mac, &forged[32..]);
    forged[..32].copy_from_slice(&hmac::Mac::finalize(mac).into_bytes());
    std::fs::write(&native, &forged).unwrap();
    assert!(!trusted.compile(engine, &original).unwrap().1);
    assert!(trusted.compile(engine, &original).unwrap().1);

    let alias = root.path().join("linked-native");
    let original_native = std::fs::read(&native).unwrap();
    std::fs::hard_link(&native, &alias).unwrap();
    assert!(
        !trusted.compile(engine, &original).unwrap().1,
        "a valid hard-linked artifact is a miss"
    );
    assert_eq!(std::fs::read(alias).unwrap(), original_native);
    assert!(trusted.compile(engine, &original).unwrap().1);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&native)
        .unwrap()
        .set_len(MAX_CACHE_BYTES as u64 + 1)
        .unwrap();
    assert!(!trusted.compile(engine, &original).unwrap().1);
    assert!(trusted.compile(engine, &original).unwrap().1);

    let links = tempfile::tempdir().unwrap();
    let linked_root = links.path().join("linked-root");
    link_dir(root.path(), &linked_root);
    assert!(Cache::open(CacheTrust::ephemeral(&linked_root).unwrap()).is_err());
    let other_root = tempfile::tempdir().unwrap();
    link_dir(
        &root.path().join("codemods"),
        &other_root.path().join("codemods"),
    );
    let host = Host::new(
        Some(CacheTrust::ephemeral(other_root.path()).unwrap()),
        0,
        Duration::ZERO,
    )
    .unwrap();
    assert!(host.cache.is_none());
    assert!(
        !host
            .prepare(
                &Manifest::parse(MANIFEST).unwrap(),
                script_host::Source::Wasm(&original),
            )
            .unwrap()
            .1
            .cache_hit
    );
    assert!(Host::new(None, 0, Duration::ZERO).unwrap().cache.is_none());

    std::fs::remove_file(&native).unwrap();
    link_dir(links.path(), &native);
    assert!(!trusted.compile(engine, &original).unwrap().1);
    assert!(native.is_dir());
}

#[test]
#[ignore = "run on the calibration machine with --ignored --nocapture"]
fn measure_fuel_and_host_call_cost() {
    const N: u64 = 5_000_000;
    let wasm = wat::parse_str(
        r#"
      (component
        (import "nvforever:api/game-time@0.1.0"
          (instance $time (export "frame" (func (result u64)))))
        (alias export $time "frame" (func $frame))
        (core func $lower-frame (canon lower (func $frame)))
        (core instance $host (export "frame" (func $lower-frame)))
        (core module $guest
          (import "host" "frame" (func $frame (result i64)))
          (func (export "work") (param $left i32) (param $host i32) (result i32)
            (local $acc i32)
            (loop $loop
              local.get $acc i32.const 1664525 i32.mul local.get $left i32.add local.set $acc
              local.get $host if call $frame drop end
              local.get $left i32.const 1 i32.sub local.tee $left br_if $loop)
            local.get $acc))
        (core instance $instance (instantiate $guest (with "host" (instance $host))))
        (func (export "work") (param "left" s32) (param "host" s32) (result s32)
          (canon lift (core func $instance "work"))))
    "#,
    )
    .unwrap();
    let run = |fuel, with_host| {
        let engine = Engine::new(&engine_config(fuel, false)).unwrap();
        let component = Component::new(&engine, &wasm).unwrap();
        let mut linker = Linker::new(&engine);
        linker
            .instance("nvforever:api/game-time@0.1.0")
            .unwrap()
            .func_wrap("frame", |_, (): ()| Ok((std::hint::black_box(1_u64),)))
            .unwrap();
        let mut store = Store::new(&engine, ());
        store.set_epoch_deadline(u64::MAX / 2);
        let instance = linker.instantiate(&mut store, &component).unwrap();
        let work = instance
            .get_typed_func::<(i32, i32), (i32,)>(&mut store, "work")
            .unwrap();
        let mut samples = Vec::new();
        let mut used = 0;
        for _ in 0..9 {
            if fuel {
                store.set_fuel(u64::MAX).unwrap();
            }
            let before = Instant::now();
            std::hint::black_box(
                work.call(&mut store, (N as i32, i32::from(with_host)))
                    .unwrap(),
            );
            samples.push(before.elapsed().as_secs_f64() * 1000.0);
            if fuel {
                used = u64::MAX - store.get_fuel().unwrap();
            }
        }
        samples.sort_by(f64::total_cmp);
        (samples[4], used)
    };
    let (unmetered_ms, _) = run(false, false);
    let (metered_ms, used) = run(true, false);
    let (host_ms, _) = run(true, true);
    println!(
        "{}",
        serde_json::json!({
            "iterations": N, "samples": 9, "unmetered_ms": unmetered_ms, "metered_ms": metered_ms,
            "fuel_units": used, "fuel_per_ms": used as f64 / metered_ms,
            "fuel_overhead_pct": (metered_ms / unmetered_ms - 1.0) * 100.0,
            "host_call_increment_ns": (host_ms - metered_ms) * 1_000_000.0 / N as f64,
        })
    );
}

#[test]
#[ignore = "run after building the Rust hello example"]
fn hello_component_smoke() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let file =
        std::env::var_os("NVF_HELLO_COMPONENT").expect("path to the compiled hello component");
    let manifest = Manifest::parse(include_str!(
        "../../../../examples/codemods/hello/codemod.toml"
    ))
    .unwrap();
    super::gameplay_tests::hello_vm_round_trip(&std::fs::read(file).unwrap(), &manifest);
}

#[test]
fn component_log_import_is_fuel_bounded_before_transfer_and_shares_output_quota() {
    let wasm = wat::parse_str(format!(
        r#"
        (component
          (type $log-api (instance
            (type $enum (enum "trace" "debug" "info" "warn" "error"))
            (export "level" (type $level (eq $enum)))
            (export "write" (func (param "l" $level) (param "msg" string)))))
          (import "nvforever:api/log@0.1.0" (instance $log (type $log-api)))
          (core module $mem (memory (export "memory") 1))
          (core instance $mem-instance (instantiate $mem))
          (alias core export $mem-instance "memory" (core memory $memory))
          (core func $lower (canon lower (func $log "write") (memory $memory)))
          (core instance $host
            (export "memory" (memory $memory))
            (export "write" (func $lower)))
          (core module $guest
            (import "host" "memory" (memory 1))
            (import "host" "write" (func $write (param i32 i32 i32)))
            (func (export "init") (result i32) i32.const 0)
            (func (export "config") (param i32 i32))
            (func (export "shutdown"))
            (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 256)
            (func (export "visual") (param $dt f32)
              (local $left i32)
              local.get $dt f32.const 0 f32.lt
              if
                i32.const 2 i32.const 1024 i32.const {huge} call $write
              else
                i32.const 2 i32.const 1024 i32.const 8193 call $write
                i32.const 17 local.set $left
                loop $repeat
                  i32.const 2 i32.const 1024 i32.const 1 call $write
                  local.get $left i32.const 1 i32.sub local.tee $left br_if $repeat
                end
              end))
          (core instance $guest-instance (instantiate $guest (with "host" (instance $host))))
          (alias core export $guest-instance "realloc" (core func $realloc))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $guest-instance "init") (memory $memory)))
          (func (export "on-config-changed") (param "key" string)
            (canon lift (core func $guest-instance "config") (memory $memory)
                (realloc $realloc)))
          (func (export "on-visual-tick") (param "dt" f32)
            (canon lift (core func $guest-instance "visual")))
          (func (export "on-shutdown") (canon lift (core func $guest-instance "shutdown"))))
    "#,
        huge = VISUAL_HOSTCALL_FUEL + 1
    ))
    .unwrap();
    let mut host = host();
    host.load(&visual_manifest("hello"), &wasm).unwrap();
    let mut slot = host.mods[0].visual.lock().unwrap();
    let visual = slot.as_mut().unwrap();
    let log = visual.store.data().visual_log.clone().unwrap();
    visual.call_visual(0.0, u64::MAX / 2).unwrap();
    // The 8193-byte record was dropped and only 16 one-byte records were delivered.
    assert_eq!(log.lock().unwrap().remaining(), (0, 8192 - 16));
    // The second invocation consists of constants and one import. Its encoded
    // string alone exceeds the per-host-call lift budget, so canonical lifting traps.
    let error = visual.call_visual(-1.0, u64::MAX / 2).unwrap_err();
    assert_eq!(
        error.downcast_ref::<Trap>(),
        Some(&Trap::HostcallFuelExhausted)
    );
    assert_eq!(log.lock().unwrap().remaining(), (16, 8192));
    drop(slot);
    assert!(host.config_changed("hello", "x").unwrap().is_some());
}

#[test]
fn legacy_storage_remove_still_links_and_removes_saved_data() {
    let wasm = wat::parse_str(r#"
        (component
          (import "nvforever:api/storage@0.1.0" (instance $storage
            (export "remove" (func (param "key" string)))))
          (core module $mem (memory (export "memory") 1))
          (core instance $abi (instantiate $mem))
          (alias core export $abi "memory" (core memory $memory))
          (core func $lower (canon lower (func $storage "remove") (memory $memory)))
          (core module $guest
            (import "abi" "memory" (memory 1))
            (import "abi" "remove" (func $remove (param i32 i32)))
            (data (i32.const 64) "key")
            (func (export "init") (result i32)
              i32.const 64 i32.const 3 call $remove
              i32.const 0)
            (func (export "visual") (param f32))
            (func (export "shutdown")))
          (core instance $host (export "memory" (memory $memory)) (export "remove" (func $lower)))
          (core instance $guest-inst (instantiate $guest (with "abi" (instance $host))))
          (func (export "init") (result (result (error string)))
            (canon lift (core func $guest-inst "init") (memory $memory)))
          (func (export "on-visual-tick") (param "dt" f32)
            (canon lift (core func $guest-inst "visual")))
          (func (export "on-shutdown") (canon lift (core func $guest-inst "shutdown"))))
    "#).unwrap();
    let mut host = host();
    let manifest = Manifest::parse(&format!("{MANIFEST}\npermissions = [\"save\"]")).unwrap();
    host.restore(BTreeMap::from([(
        "hello".into(),
        CodeModSaveState {
            version: "1.0.0".into(),
            storage: BTreeMap::from([("key".into(), vec![1]), ("other".into(), vec![2])]),
            rng: fnv_save::CodeModRngState { seed: [0; 32], stream: 0, word_pos: 0 },
        },
    )])).unwrap();
    host.load(&manifest, &wasm).unwrap();
    assert_eq!(host.snapshot()["hello"].storage, BTreeMap::from([("other".into(), vec![2])]));
}

#[test]
fn gameplay_storage_transfer_accepts_full_budget_and_traps_oversized_lift() {
    let wasm = wat::parse_str(format!(r#"
      (component
        (import "nvforever:api/types@0.1.0" (instance $types
          (type $code (enum "not-found" "wrong-type" "not-loaded" "invalid-arg" "denied" "wrong-stage" "failed"))
          (export "error-code" (type $export-code (eq $code)))
          (type $err (record (field "code" $export-code) (field "message" string)))
          (export "error" (type (eq $err)))))
        (alias export $types "error" (type $error))
        (import "nvforever:api/storage@0.1.0" (instance $storage
          (export "set" (func (param "key" string) (param "data" (list u8))
            (result (result (error $error)))))))
        (core module $mem
          (memory (export "mem") 34)
          (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 128))
        (core instance $abi (instantiate $mem))
        (alias core export $abi "mem" (core memory $memory))
        (alias core export $abi "realloc" (core func $realloc))
        (core func $lower (canon lower (func $storage "set") (memory $memory) (realloc $realloc)))
        (core module $guest
          (import "abi" "mem" (memory 34))
          (import "abi" "set" (func $set (param i32 i32 i32 i32 i32)))
          (data (i32.const 64) "k")
          (func (export "init") (result i32)
            i32.const 64 i32.const 1 i32.const 4096 i32.const {valid} i32.const 256 call $set
            i32.const 256 i32.load8_u if unreachable end i32.const 0)
          (func (export "config") (param i32 i32)
            i32.const 64 i32.const 1 i32.const 4096 i32.const {oversized} i32.const 256 call $set)
          (func (export "visual") (param f32))
          (func (export "shutdown")))
        (core instance $host (export "mem" (memory $memory)) (export "set" (func $lower)))
        (core instance $guest-inst (instantiate $guest (with "abi" (instance $host))))
        (func (export "init") (result (result (error string)))
          (canon lift (core func $guest-inst "init") (memory $memory)))
        (func (export "on-config-changed") (param "key" string)
          (canon lift (core func $guest-inst "config") (memory $memory) (realloc $realloc)))
        (func (export "on-visual-tick") (param "dt" f32)
          (canon lift (core func $guest-inst "visual")))
        (func (export "on-shutdown") (canon lift (core func $guest-inst "shutdown"))))
    "#, valid = MAX_STORAGE_BYTES - 1, oversized = GAMEPLAY_HOSTCALL_FUEL + 1)).unwrap();
    let mut host = host();
    let manifest = Manifest::parse(&format!("{MANIFEST}\npermissions = [\"save\"]")).unwrap();
    host.load(&manifest, &wasm).unwrap();
    assert_eq!(
        host.snapshot()["hello"].storage["k"].len(),
        MAX_STORAGE_BYTES - 1
    );
    let error = host.config_changed("hello", "x").unwrap_err();
    assert_eq!(
        error.downcast_ref::<Trap>(),
        Some(&Trap::HostcallFuelExhausted)
    );
    assert_eq!(
        host.snapshot()["hello"].storage["k"].len(),
        MAX_STORAGE_BYTES - 1
    );
}

#[test]
fn raw_wasm_rejects_exceptions_and_gc_while_allowing_ordinary_components() {
    let exn_wasm = fixture(
        "",
        "(tag $e)",
        "block $catch try_table (catch $e $catch) throw $e end end",
        "",
        "",
    );
    // Confirm the exception-using component is valid when exceptions are enabled.
    Component::new(script_host_engine().unwrap(), &exn_wasm).unwrap();

    let v01 = Manifest::parse(MANIFEST).unwrap();
    let v02 = Manifest::parse(&MANIFEST.replace("api = \"0.1\"", "api = \"0.2\"")).unwrap();
    for manifest in [&v01, &v02] {
        let mut h = host();
        let error = h.load(manifest, &exn_wasm).unwrap_err();
        assert!(format!("{error:#}").contains("exceptions"), "{error:#}");
        assert!(!h.gameplay_active("hello"));
    }

    let exn_dir = tempfile::tempdir().unwrap();
    std::fs::write(exn_dir.path().join("codemod.toml"), MANIFEST).unwrap();
    std::fs::write(exn_dir.path().join("mod.wasm"), &exn_wasm).unwrap();
    let exn_pkg = Package::open(exn_dir.path()).unwrap();
    let check_err = host().check(&exn_pkg).unwrap_err();
    assert!(
        format!("{check_err:#}").contains("exceptions"),
        "{check_err:#}"
    );

    let exn_cache_dir = tempfile::tempdir().unwrap();
    let exn_cache = Cache::open(CacheTrust::ephemeral(exn_cache_dir.path()).unwrap()).unwrap();
    assert!(exn_cache.compile(engine().unwrap(), &exn_wasm).is_err());
    assert!(exn_cache
        .compile(engine().unwrap(), script_host::bundled())
        .is_err());

    let gc_wasm = fixture("", "(type $s (struct))", "", "", "");
    let gc_err = host().load(&v01, &gc_wasm).unwrap_err();
    assert!(format!("{gc_err:#}").contains("gc"), "{gc_err:#}");
    assert!(Component::new(script_host_engine().unwrap(), &gc_wasm).is_err());

    // Ordinary raw Wasm control (0.1 & 0.2, check, cache miss/hit, gameplay, and visual tick).
    let ok_wasm = fixture("", "", "", "nop", "");
    let ok_manifest_str = format!("{MANIFEST}\npermissions = [\"visual.bones\"]");
    let ok_dir = tempfile::tempdir().unwrap();
    std::fs::write(ok_dir.path().join("codemod.toml"), &ok_manifest_str).unwrap();
    std::fs::write(ok_dir.path().join("mod.wasm"), &ok_wasm).unwrap();
    let ok_pkg = Package::open(ok_dir.path()).unwrap();

    let cache_dir = tempfile::tempdir().unwrap();
    let mut h1 = Host::new(
        Some(CacheTrust::ephemeral(cache_dir.path()).unwrap()),
        777,
        Duration::from_secs(123),
    )
    .unwrap();
    assert!(!h1.check(&ok_pkg).unwrap().cache_hit);
    h1.load(&ok_pkg.manifest, &ok_wasm).unwrap();
    assert!(h1.gameplay_active("hello"));
    assert!(h1.visual_active("hello"));
    assert!(h1.ticker.is_some());
    assert!(h1.config_changed("hello", "x").unwrap().is_some());
    // Memory/liveness control, not wall-clock time (#7120).
    h1.visual_epochs = u64::MAX / 2;
    h1.visual_frame_with_clock(0.016, Duration::from_millis(2), || Duration::ZERO);
    assert!(h1.visual_active("hello"));

    let ok_v02_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        ok_v02_dir.path().join("codemod.toml"),
        ok_manifest_str.replace("api = \"0.1\"", "api = \"0.2\""),
    )
    .unwrap();
    std::fs::write(ok_v02_dir.path().join("mod.wasm"), &ok_wasm).unwrap();
    let ok_v02_pkg = Package::open(ok_v02_dir.path()).unwrap();
    let mut h2 = Host::new(
        Some(CacheTrust::ephemeral(cache_dir.path()).unwrap()),
        777,
        Duration::from_secs(123),
    )
    .unwrap();
    assert!(h2.check(&ok_v02_pkg).unwrap().cache_hit);
    h2.load(&ok_v02_pkg.manifest, &ok_wasm).unwrap();
    assert!(h2.gameplay_active("hello"));
    assert!(h2.visual_active("hello"));
    assert!(h2.config_changed("hello", "x").unwrap().is_some());
}
