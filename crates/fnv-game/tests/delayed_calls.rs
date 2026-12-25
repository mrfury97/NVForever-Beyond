//! xNVSE delayed-call pause and MenuMode countdown behavior (`crates/fnv-game/src/delayed.rs`,
//! docs/spec-notes/ext-udf.md §6): `CallAfterSeconds` / `CallForSeconds` / `CallAfterFrames`
//! `runWhen` 0/1/2 (including MenuMode countdown and pause in Start/Main/Console) and
//! `CallWhile` / `CallWhilePerSeconds` `flags` (`DontRunInMenuMode`, `DontRunInGameMode`,
//! `DontRunWhilePaused`).
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{
    game::{menus, RunCtx},
    Game, GameConfig, GameData,
};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const G_MODE0: u32 = 0xA00;
const G_MODE1: u32 = 0xA01;
const G_MODE2: u32 = 0xA02;
const G_WHILE_CALLS: u32 = 0xA03;
const G_WHILE_ARG_SUM: u32 = 0xA04;
const G_FRAMES2: u32 = 0xA05;
const G_FRAMES0: u32 = 0xA06;
const G_FOR_SECS: u32 = 0xA07;
const G_PER_SECS: u32 = 0xA08;
const G_STEWIE_VER: u32 = 0xA09;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn global_rec(id: u32, edid: &str) -> Vec<u8> {
    record(
        b"GLOB",
        0,
        id,
        &[
            sub(b"EDID", z(edid)),
            sub(b"FNAM", vec![b'f']),
            sub(b"FLTV", 0f32.to_le_bytes().to_vec()),
        ],
    )
}

fn udf_rec(id: u32, edid: &str, src: &str) -> Vec<u8> {
    let src = src.replacen("\nBegin Function", "\nstring_var sourceMarker\nBegin Function", 1);
    let mut fields = vec![sub(b"EDID", z(edid))];
    fields.extend(unit(0, &script(&[(0, None, Vec::new())]), &[], &[]));
    fields.push(sub(b"SCTX", src.into_bytes()));
    record(b"SCPT", 0, id, &fields)
}

fn fixture() -> Fixture {
    let globals = [
        global_rec(G_MODE0, "Mode0Hits"),
        global_rec(G_MODE1, "Mode1Hits"),
        global_rec(G_MODE2, "Mode2Hits"),
        global_rec(G_WHILE_CALLS, "WhileCalls"),
        global_rec(G_WHILE_ARG_SUM, "WhileArgSum"),
        global_rec(G_FRAMES2, "Frames2Hits"),
        global_rec(G_FRAMES0, "Frames0Hits"),
        global_rec(G_FOR_SECS, "ForSecsHits"),
        global_rec(G_PER_SECS, "PerSecsHits"),
        global_rec(G_STEWIE_VER, "StewieVer"),
    ]
    .concat();

    let scripts = [
        udf_rec(0xB00, "HitMode0", "scn HitMode0\nBegin Function {}\n  set Mode0Hits to Mode0Hits + 1\nEnd\n"),
        udf_rec(0xB01, "HitMode1", "scn HitMode1\nBegin Function {}\n  set Mode1Hits to Mode1Hits + 1\nEnd\n"),
        udf_rec(0xB02, "HitMode2", "scn HitMode2\nBegin Function {}\n  set Mode2Hits to Mode2Hits + 1\nEnd\n"),
        udf_rec(
            0xB03,
            "OnWhileUpdate",
            "scn OnWhileUpdate\nint a\nint b\nBegin Function {a, b}\n  set WhileCalls to WhileCalls + 1\n  set WhileArgSum to a + b\nEnd\n",
        ),
        udf_rec(
            0xB04,
            "StartWhileOnKey",
            "scn StartWhileOnKey\nint keyCode\nBegin Function {keyCode}\n  CallWhile OnWhileUpdate ({} => IsKeyPressed keyCode == 1 || IsButtonPressed keyCode == 1) 25 1053 1008\nEnd\n",
        ),
        udf_rec(0xB05, "HitFrames2", "scn HitFrames2\nBegin Function {}\n  set Frames2Hits to Frames2Hits + 1\nEnd\n"),
        udf_rec(0xB06, "HitFrames0", "scn HitFrames0\nBegin Function {}\n  set Frames0Hits to Frames0Hits + 1\nEnd\n"),
        udf_rec(0xB07, "HitForSecs", "scn HitForSecs\nBegin Function {}\n  set ForSecsHits to ForSecsHits + 1\nEnd\n"),
        udf_rec(
            0xB08,
            "HitPerSecs",
            "scn HitPerSecs\nint bonus\nBegin Function {bonus}\n  set PerSecsHits to PerSecsHits + bonus\nEnd\n",
        ),
        udf_rec(
            0xB09,
            "MakeFrameLambdas",
            "scn MakeFrameLambdas\nint iter\nint acc\nstring_var sTag\narray_var aVals\nref fnBump\nref fnRead\nBegin Function {iter}\n  let acc := iter\n  let sTag := \"iter\"\n  let aVals := Ar_List iter\n  let fnBump := (begin function {}\n    let acc += Ar_Size aVals\n  end)\n  let fnRead := ({} => acc)\n  Call fnBump\n  set Mode0Hits to Call fnRead\n  set Mode1Hits to Call ({int v} => v + acc) 1\n  CallWhile (begin function {}\n    if sv_Length sTag > 0\n      set WhileCalls to WhileCalls + 1\n    endif\n    let acc := 0\n  end) ({} => acc > 0) 4\nEnd\n",
        ),
    ]
    .concat();

    let bytes = [tes4(), top(b"GLOB", &globals), top(b"SCPT", &scripts)].concat();
    let plugins = [Plugin::parse(&bytes, "DelayedCalls.esm".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn new_game(f: &Fixture) -> Game<'_> {
    fnv_extender::new_game(
        &f.data,
        World::new(&f.forms, &f.refs, SimConfig::default()),
        GameConfig { strict: true, frame_seconds: 0.02, ..Default::default() },
    )
}

fn run(g: &mut Game<'_>, body: &str) {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), RunCtx::default()).unwrap();
}

#[test]
fn setting_time_records_the_calling_unit() {
    let f = fixture();
    let mut g = new_game(&f);
    g.ui.time_multiplier_by = "previous unit".into();
    run(&mut g, "SetGlobalTimeMultiplier 0.5");
    assert!(!g.ui.time_multiplier_by.is_empty());
    assert_ne!(g.ui.time_multiplier_by, "previous unit");
}

fn glob(g: &Game<'_>, id: u32) -> f32 {
    g.world.global(FormId(id)).unwrap()
}

#[test]
fn call_after_seconds_counts_in_menu_mode_and_pauses_in_start_and_console() {
    let f = fixture();
    let mut g = new_game(&f);

    // Queue 0.06s (3 ticks at dt = 0.02) under runWhen 0 (GameMode only),
    // 1 (always), and 2 (GameMode + MenuMode, paused in Start/Main/Console).
    run(
        &mut g,
        r#"
        CallAfterSeconds 0.06 HitMode0 0
        CallAfterSeconds 0.06 HitMode1 1
        CallAfter 0.06 HitMode2 2
        "#,
    );

    // 1 tick in StartMenu (1013): only runWhen 1 advances (remaining 0.04); 0 and 2 stay at 0.06.
    g.open_menu(menus::START);
    g.tick();
    assert_eq!((glob(&g, G_MODE0), glob(&g, G_MODE1), glob(&g, G_MODE2)), (0.0, 0.0, 0.0));

    // 2 ticks in Console (3): runWhen 1 reaches 0 and fires; runWhen 0 and 2 stay paused at 0.06!
    g.close_menu();
    g.open_menu(menus::CONSOLE);
    g.tick();
    g.tick();
    assert_eq!(glob(&g, G_MODE1), 1.0, "runWhen 1 counts down and fires even in paused menus");
    assert_eq!(glob(&g, G_MODE0), 0.0, "runWhen 0 pauses in MenuMode");
    assert_eq!(glob(&g, G_MODE2), 0.0, "runWhen 2 pauses in Start/Console menus");

    // 2 ticks in InventoryMenu (1002): runWhen 2 counts down (0.06 -> 0.02), still not fired;
    // runWhen 0 still paused at 0.06.
    g.close_menu();
    g.open_menu(menus::INVENTORY);
    g.tick();
    g.tick();
    assert_eq!((glob(&g, G_MODE0), glob(&g, G_MODE2)), (0.0, 0.0));

    // 3rd tick in InventoryMenu (1002): runWhen 2 fires in MenuMode! runWhen 0 still paused!
    g.tick();
    assert_eq!(glob(&g, G_MODE2), 1.0, "runWhen 2 counts down and fires in non-pause MenuMode");
    assert_eq!(glob(&g, G_MODE0), 0.0, "runWhen 0 must not count down in MenuMode");

    // Back to GameMode: runWhen 0 still has all 3 ticks (0.06s) left.
    g.close_menu();
    g.tick();
    g.tick();
    assert_eq!(glob(&g, G_MODE0), 0.0, "runWhen 0 did not elapse while paused in MenuMode");
    g.tick();
    assert_eq!(glob(&g, G_MODE0), 1.0, "runWhen 0 fires after 3 full GameMode ticks");
}

#[test]
fn call_while_flags_25_runs_in_barter_pauses_in_start_and_console_and_passes_args() {
    let f = fixture();
    let mut g = new_game(&f);

    // Mirror BarterCategories' exact OnKeyDown:203 -> CallWhile ... 25 (1 | 8 | 16) flow.
    run(&mut g, r#"SetEventHandler "OnKeyDown:203" StartWhileOnKey"#);
    g.open_menu(1053); // BarterMenu
    g.input.held.insert(203);
    g.tick();
    // Same tick: jip_keys queues CallWhile, then run_delayed runs it once with args (1053, 1008).
    assert_eq!(glob(&g, G_WHILE_CALLS), 1.0);
    assert_eq!(glob(&g, G_WHILE_ARG_SUM), 2061.0);

    // Remove the key-down registrar now so re-pressing key 203 later cannot queue a
    // second CallWhile and mask whether the original one survived pause/GameMode.
    run(&mut g, r#"RemoveEventHandler "OnKeyDown:203" StartWhileOnKey"#);

    // Another tick in BarterMenu while key 203 is held -> runs again.
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 2.0);

    // Switch to StartMenu (1013) and release key 203 while paused: DontRunWhilePaused (16)
    // must keep the CallWhile alive without evaluating or dropping it.
    g.close_menu();
    g.open_menu(menus::START);
    g.input.held.remove(&203);
    g.tick();
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 2.0, "paused in StartMenu");

    // Also paused in Console (3).
    g.close_menu();
    g.open_menu(menus::CONSOLE);
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 2.0, "paused in Console");

    // In GameMode (no menu): DontRunInGameMode (8) holds it without evaluating/dropping.
    g.close_menu();
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 2.0, "held in GameMode by DontRunInGameMode");

    // Re-hold key 203 and re-open ContainerMenu (1008): the original CallWhile resumes!
    g.input.held.insert(203);
    g.open_menu(1008);
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 3.0, "original CallWhile survived pause and resumed");

    // Release key 203 while unpaused in ContainerMenu (1008): condition evaluates false and drops.
    g.input.held.remove(&203);
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 3.0);

    // Re-holding key 203 now does NOT re-run dropped CallWhile.
    g.input.held.insert(203);
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 3.0, "dropped cleanly once condition was false");
}

#[test]
fn call_after_frames_call_for_seconds_and_call_while_per_seconds_respect_pause() {
    let f = fixture();
    let mut g = new_game(&f);

    run(
        &mut g,
        r#"
        CallAfterFrames 2 HitFrames2 2
        CallAfterFrames 0 HitFrames0 1
        CallForSeconds 0.06 HitForSecs 2
        CallWhilePerSeconds 0.04 HitPerSecs ({} => 1) 17 5
        "#,
    );

    // Pause in StartMenu (1013) for 3 ticks:
    // - CallAfterFrames 0 runWhen 1 fires on tick 1
    // - CallAfterFrames 2 runWhen 2, CallForSeconds 0.06 runWhen 2, CallWhilePerSeconds flags 17 all pause!
    g.open_menu(menus::START);
    g.tick();
    assert_eq!(glob(&g, G_FRAMES0), 1.0, "CallAfterFrames 0 runWhen 1 runs next frame");
    g.tick();
    g.tick();
    assert_eq!(glob(&g, G_FRAMES2), 0.0, "CallAfterFrames 2 runWhen 2 paused in StartMenu");
    assert_eq!(glob(&g, G_FOR_SECS), 0.0, "CallForSeconds runWhen 2 paused in StartMenu");
    assert_eq!(glob(&g, G_PER_SECS), 0.0, "CallWhilePerSeconds flags 17 paused in StartMenu");

    // Open BarterMenu (1053): unpaused MenuMode!
    g.close_menu();
    g.open_menu(1053);
    // Tick 1: AfterFrames 2->1 (no), ForSecs 0.06->0.04 (runs: 1), PerSecs 0.04->0.02 (no)
    g.tick();
    assert_eq!(glob(&g, G_FRAMES2), 0.0);
    assert_eq!(glob(&g, G_FOR_SECS), 1.0);
    assert_eq!(glob(&g, G_PER_SECS), 0.0);

    // Tick 2: AfterFrames 1->0 (runs: 1), ForSecs 0.04->0.02 (runs: 2), PerSecs 0.02->0.00 (runs: +5)
    g.tick();
    assert_eq!(glob(&g, G_FRAMES2), 1.0);
    assert_eq!(glob(&g, G_FOR_SECS), 2.0);
    assert_eq!(glob(&g, G_PER_SECS), 5.0);

    // Tick 3: AfterFrames done, ForSecs 0.02->0.00 (runs 3rd/final tick and drops), PerSecs 0.04->0.02 (no)
    g.tick();
    assert_eq!(glob(&g, G_FRAMES2), 1.0);
    assert_eq!(glob(&g, G_FOR_SECS), 3.0, "CallForSeconds 0.06 at dt=0.02 runs all 3 ticks");
    assert_eq!(glob(&g, G_PER_SECS), 5.0);

    // Tick 4: ForSecs stays at 3, PerSecs 0.02->0.00 (runs again: +5 -> 10)
    g.tick();
    assert_eq!(glob(&g, G_FOR_SECS), 3.0);
    assert_eq!(glob(&g, G_PER_SECS), 10.0);

    // Short positive duration (<= frame_seconds) runs once and drops; 0.0 runs zero times.
    run(
        &mut g,
        r#"
        CallForSeconds 0.01 HitForSecs 2
        CallForSeconds 0.0 HitMode0 2
        "#,
    );
    g.tick();
    assert_eq!(glob(&g, G_FOR_SECS), 4.0, "CallForSeconds 0.01 at dt=0.02 runs once");
    assert_eq!(glob(&g, G_MODE0), 0.0, "CallForSeconds 0.0 runs zero times");
    g.tick();
    assert_eq!(glob(&g, G_FOR_SECS), 4.0, "CallForSeconds 0.01 dropped after its single run");
}

#[test]
fn stewie_plugin_version_stays_at_970_gate() {
    let f = fixture();
    let mut g = new_game(&f);
    run(&mut g, r#"set StewieVer to GetPluginVersion "lStewieAl's Tweaks""#);
    assert_eq!(glob(&g, G_STEWIE_VER), 975.0);
}

#[test]
fn call_while_sibling_lambdas_share_captured_locals() {
    let f = fixture();
    let mut g = new_game(&f);
    // Stateless script (script runner / result script) creates two sibling lambdas in
    // CallWhile that both read/mutate a shared local countdown `countdown`, then
    // schedules a nested CallAfterSeconds 0 lambda on the final iteration.
    run(
        &mut g,
        r#"
        int countdown = 4
        SetEventHandlerAlt "TestDone" (begin function {}
            set Mode2Hits to Mode2Hits + 1
        end)
        CallWhile (begin function {}
            set WhileCalls to WhileCalls + 1
            if countdown <= 1
                set Mode0Hits to Mode0Hits + 1
                CallAfterSeconds 0 ({} => DispatchEventAlt "TestDone")
            endif
        end) ({} => countdown > 0 && (countdown -= 1)) 4
        "#,
    );
    // Tick 1: countdown 4->3 (truthy), body runs (WhileCalls=1, countdown<=1 false)
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 1.0);
    assert_eq!(glob(&g, G_MODE0), 0.0);
    assert_eq!(glob(&g, G_MODE2), 0.0);
    // Tick 2: countdown 3->2 (truthy), body runs (WhileCalls=2, countdown<=1 false)
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 2.0);
    assert_eq!(glob(&g, G_MODE0), 0.0);
    // Tick 3: countdown 2->1 (truthy), body sees shared countdown==1 -> queues CallAfterSeconds 0
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 3.0);
    assert_eq!(glob(&g, G_MODE0), 1.0, "body lambda saw condition lambda's countdown mutation");
    assert_eq!(glob(&g, G_MODE2), 0.0, "CallAfterSeconds 0 fires next frame");
    // Tick 4: countdown 1->0 (falsy, CallWhile drops) AND CallAfterSeconds 0 dispatches TestDone
    g.tick();
    assert_eq!(glob(&g, G_WHILE_CALLS), 3.0);
    assert_eq!(glob(&g, G_MODE0), 1.0);
    assert_eq!(glob(&g, G_MODE2), 1.0, "nested CallAfterSeconds 0 dispatched event");
}

#[test]
fn recursive_lambda_preserves_outer_param_while_sharing_outer_capture() {
    let f = fixture();
    let mut g = new_game(&f);
    // Recursive lambda with parameter `iN` and shared outer capture `iSum`:
    // inner calls must not clobber the outer frame's `iN`, while mutations to
    // the captured outer `iSum` remain visible across all frames.
    run(
        &mut g,
        r#"
        int iSum
        ref rRec
        let iSum := 0
        let rRec := (begin function {int iN}
            let iSum += 1
            if iN > 1
                Call rRec (iN - 1)
            endif
            ; If the recursive call clobbered `iN`, this adds the wrong value.
            set Mode0Hits to Mode0Hits + iN
        end)
        Call rRec 3
        set Mode1Hits to iSum
        "#,
    );
    // Expected: iN values after recursion unwind are 1 + 2 + 3 = 6; shared iSum = 3.
    assert_eq!(glob(&g, G_MODE0), 6.0, "outer frame parameter preserved across recursion");
    assert_eq!(glob(&g, G_MODE1), 3.0, "captured outer variable stayed shared across recursion");
}

#[test]
fn deferred_inner_lambda_reads_outer_lambda_bound_parameter_after_return() {
    let f = fixture();
    let mut g = new_game(&f);
    // An outer lambda binds parameter `iCode` and schedules a deferred inner lambda
    // (`CallWhile` / `CallAfterSeconds`) that reads `iCode` on subsequent ticks after
    // the outer lambda has already returned.
    run(
        &mut g,
        r#"
        int iTicks = 2
        ref fnSchedule
        ref fnReturned
        let fnSchedule := (begin function {int iCode}
            CallWhile (begin function {}
                set Mode0Hits to Mode0Hits + iCode
                let iTicks -= 1
            end) ({} => iTicks > 0 && iCode == 205) 1
            SetFunctionValue ({} => iCode)
        end)
        let fnReturned := Call fnSchedule 205
        set Mode1Hits to Call fnReturned
        "#,
    );
    // Returned closure immediately sees the bound `iCode` after `fnSchedule` returned.
    assert_eq!(glob(&g, G_MODE1), 205.0, "returned closure must read outer lambda parameter after return");
    // Deferred CallWhile runs across ticks and continues to read `iCode == 205`.
    g.tick();
    assert_eq!(glob(&g, G_MODE0), 205.0, "first CallWhile tick saw bound outer parameter");
    g.tick();
    assert_eq!(glob(&g, G_MODE0), 410.0, "second CallWhile tick saw bound outer parameter");
    g.tick();
    assert_eq!(glob(&g, G_MODE0), 410.0, "CallWhile stopped once shared iTicks reached 0");
}

#[test]
fn repeated_lambda_creation_reclaims_and_bounds_capture_slots() {
    let f = fixture();
    let mut g = new_game(&f);

    // Run a lambda-creating UDF 500 times (re-making sibling lambdas, running an
    // Ar_Map temporary lambda, and scheduling a CallWhile with temporary lambdas).
    for i in 1..=500 {
        g.run_function(
            &fnv_script::vm::XVal::Ref(0xB09),
            None,
            vec![fnv_script::vm::XVal::Num(f64::from(i))],
            None,
            RunCtx::default(),
        )
        .unwrap();
        // Tick once so the CallWhile body runs once (setting acc := 0), then once more to drop it.
        g.tick();
        g.tick();
        assert_eq!(glob(&g, G_MODE0), (i + 1) as f32);
        assert_eq!(glob(&g, G_MODE1), (i + 2) as f32);
    }
    assert_eq!(glob(&g, G_WHILE_CALLS), 500.0);

    let (allocated, live) = g.lambda_capture_stats();
    assert!(
        allocated <= 4 && live <= 4,
        "lambda_captures must stay strictly bounded after 500 iterations, got allocated={allocated}, live={live}"
    );
    assert!(
        g.ext.strings.len() <= 4 && g.ext.arrays.len() <= 4,
        "promoted string_var and array_var locals must be freed on capture reclaim, got strings={}, arrays={}",
        g.ext.strings.len(),
        g.ext.arrays.len(),
    );

    // Save/load round-trip preserves determinism and keeps capture slots bounded post-load.
    let snap = g.snapshot();
    let mut restored = fnv_extender::restore(
        &f.data,
        World::new(&f.forms, &f.refs, SimConfig::default()),
        GameConfig { strict: true, frame_seconds: 0.02, ..Default::default() },
        &snap,
    )
    .unwrap();
    assert_eq!(restored.lambda_capture_stats(), (0, 0));

    for i in 1..=20 {
        restored
            .run_function(
                &fnv_script::vm::XVal::Ref(0xB09),
                None,
                vec![fnv_script::vm::XVal::Num(f64::from(i))],
                None,
                RunCtx::default(),
            )
            .unwrap();
        restored.tick();
        restored.tick();
    }
    let (post_alloc, post_live) = restored.lambda_capture_stats();
    assert!(
        post_alloc <= 4 && post_live <= 4,
        "post-load lambda_captures must stay strictly bounded, got allocated={post_alloc}, live={post_live}"
    );
    assert!(
        restored.ext.strings.len() <= 4 && restored.ext.arrays.len() <= 4,
        "post-load string_var and array_var tables must stay bounded, got strings={}, arrays={}",
        restored.ext.strings.len(),
        restored.ext.arrays.len(),
    );
}
