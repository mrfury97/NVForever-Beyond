//! ShowOff NVSE `AuxTimer` frame-counting mode (`flags & 4 == 0`) regression tests
//! (`docs/spec-notes/ext-showoff.md` §6, `AuxTimerStart` flag 4).

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let npcs = record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]);
    let bytes = [tes4(), top(b"NPC_", &npcs)].concat();
    let plugins = vec![Plugin::parse(&bytes, "ShowOffAuxTimerFramesTest.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    fnv_extender::new_game(&f.data, world, GameConfig { strict: true, ..GameConfig::default() })
}

fn q(g: &mut Game, body: &str) -> XVal {
    g.run_query(&format!("Begin Function {{ }}\n{body}\nEnd\n"), RunCtx::default())
        .unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn n(g: &mut Game, expr: &str) -> f64 {
    let body = if expr.contains('\n') {
        expr.to_string()
    } else {
        format!("SetFunctionValue ({expr})")
    };
    match q(g, &body) {
        XVal::Num(x) => x,
        XVal::Ref(r) => f64::from(r),
        v => panic!("{expr}: {v:?}"),
    }
}

#[test]
fn frame_timer_counts_frames_independent_of_dt_and_fires_stop() {
    let f = fixture();
    let mut g = game(&f);

    q(
        &mut g,
        r#"ref cbStop
let cbStop := (Begin Function {string_var nm, ref owner}
  player.AuxVarSetFlt "*stop_n" ((player.AuxVarGetFlt "*stop_n") + 1)
End)
player.AuxVarSetRef "*cb_stop" cbStop
SetOnAuxTimerStopHandler 1 cbStop "*f3" player"#,
    );
    // Activate handler on the next frame before starting the 3-frame timer.
    g.tick();

    q(&mut g, r#"AuxTimerStart "*f3" 3 0"#);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*f3""#), 3.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeElapsed "*f3""#), 0.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeToCountdown "*f3""#), 3.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*stop_n""#), 0.0);

    // Tick 1 with tiny dt: still decrements by exactly 1 frame.
    g.cfg.frame_seconds = 0.001;
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*f3""#), 2.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeElapsed "*f3""#), 1.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeToCountdown "*f3""#), 3.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*stop_n""#), 0.0);

    // Tick 2 with huge dt (10s): still decrements by exactly 1 frame.
    g.cfg.frame_seconds = 10.0;
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*f3""#), 1.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeElapsed "*f3""#), 2.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeToCountdown "*f3""#), 3.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*stop_n""#), 0.0);

    // Tick 3: expires cleanly and fires stop handler.
    g.cfg.frame_seconds = 0.001;
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*f3""#), -1.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeToCountdown "*f3""#), -1.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*stop_n""#), 1.0);

    // Zero-frame timer expires on the first tick, matching seconds timers.
    q(&mut g, r#"AuxTimerStart "*f0" 0 0"#);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*f0""#), 0.0);
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*f0""#), -1.0);
}

#[test]
fn frame_timer_update_handler_receives_one_per_frame_until_expiry() {
    let f = fixture();
    let mut g = game(&f);

    q(
        &mut g,
        r#"ref cbUpd
ref cbStop
let cbUpd := (Begin Function {string_var nm, ref owner, float delta}
  player.AuxVarSetFlt "*upd_n" ((player.AuxVarGetFlt "*upd_n") + 1)
  player.AuxVarSetFlt "*upd_sum" ((player.AuxVarGetFlt "*upd_sum") + delta)
End)
let cbStop := (Begin Function {string_var nm, ref owner}
  player.AuxVarSetFlt "*stop_n" ((player.AuxVarGetFlt "*stop_n") + 1)
End)
player.AuxVarSetRef "*cb_upd" cbUpd
player.AuxVarSetRef "*cb_stop" cbStop
SetOnAuxTimerUpdateHandler 1 cbUpd "*fu" player
SetOnAuxTimerStopHandler 1 cbStop "*fu" player"#,
    );
    g.tick();

    // Flag 256 (Run OnTimerUpdate Event), bit 4 unset -> frame-counting + update events.
    g.cfg.frame_seconds = 0.25;
    q(&mut g, r#"AuxTimerStart "*fu" 3 256"#);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fu""#), 3.0);

    g.tick();
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*upd_n""#), 1.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*upd_sum""#), 1.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fu""#), 2.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*stop_n""#), 0.0);

    g.tick();
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*upd_n""#), 2.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*upd_sum""#), 2.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fu""#), 1.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*stop_n""#), 0.0);

    // 3rd tick fires update (delta 1.0) and then expires & fires stop handler.
    g.tick();
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*upd_n""#), 3.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*upd_sum""#), 3.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*stop_n""#), 1.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fu""#), -1.0);

    // Subsequent ticks do not fire update or stop again.
    g.tick();
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*upd_n""#), 3.0);
    assert_eq!(n(&mut g, r#"player.AuxVarGetFlt "*stop_n""#), 1.0);
}

#[test]
fn frame_timer_pause_freezes_frames_and_resumes_cleanly() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, r#"AuxTimerStart "*fp" 4 256"#);
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fp""#), 3.0);

    // Pause returns previous paused state (0), then stays at 3.0 frames across arbitrary ticks.
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*fp" 1"#), 0.0);
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*fp""#), 1.0);
    g.cfg.frame_seconds = 5.0;
    for _ in 0..5 {
        g.tick();
    }
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fp""#), 3.0);

    // Resume returns previous paused state (1), then ticks down remaining 3 frames.
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*fp" 0"#), 1.0);
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*fp""#), 0.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fp""#), 3.0);

    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fp""#), 2.0);
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fp""#), 1.0);
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fp""#), -1.0);
}

#[test]
fn seconds_timer_remains_time_based_and_restarting_switches_mode_cleanly() {
    let f = fixture();
    let mut g = game(&f);

    q(
        &mut g,
        r#"ref cbUpd
let cbUpd := (Begin Function {string_var nm, ref owner, float delta}
  player.AuxVarSetFlt "*s_upd" ((player.AuxVarGetFlt "*s_upd") + delta)
End)
player.AuxVarSetRef "*cb_s_upd" cbUpd
SetOnAuxTimerUpdateHandler 1 cbUpd "*mode" player"#,
    );
    g.tick();

    // Default flags (7) and flags = 4 | 256 (260) count game seconds controlled by dt.
    g.cfg.frame_seconds = 0.25;
    q(&mut g, r#"AuxTimerStart "*mode" 0.6 260"#);
    // Updates run before the frame's time advances, so tick 1 reports the previous frame's dt
    // (the default 1/60 s); tick 2 then reports 0.25.
    g.tick();
    assert!((n(&mut g, r#"player.AuxVarGetFlt "*s_upd""#) - 1.0 / 60.0).abs() < 1e-9);
    assert!((n(&mut g, r#"AuxTimerTimeLeft "*mode""#) - 0.35).abs() < 1e-9);
    g.tick(); // time becomes 0.50; update saw dt = 0.25
    assert!((n(&mut g, r#"player.AuxVarGetFlt "*s_upd""#) - (1.0 / 60.0 + 0.25)).abs() < 1e-9);
    assert!((n(&mut g, r#"AuxTimerTimeLeft "*mode""#) - 0.10).abs() < 1e-9);

    // Pause in seconds mode, then restart same key in frames mode (flags = 0): must clear paused & switch to frames.
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*mode" 1"#), 0.0);
    q(&mut g, r#"AuxTimerStart "*mode" 2 0"#);
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*mode""#), 0.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*mode""#), 2.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeToCountdown "*mode""#), 2.0);

    g.cfg.frame_seconds = 10.0;
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*mode""#), 1.0);

    // Restart back from frames mode (flags = 0) to default seconds mode (flags = 7): 0.5s survives 1 tick at dt = 0.1s.
    g.cfg.frame_seconds = 0.1;
    q(&mut g, r#"AuxTimerStart "*mode" 0.5"#);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*mode""#), 0.5);
    g.tick();
    assert!((n(&mut g, r#"AuxTimerTimeLeft "*mode""#) - 0.4).abs() < 1e-9);
}

#[test]
fn frame_timer_elapsed_survives_pause_and_resume_idempotently() {
    let f = fixture();
    let mut g = game(&f);

    q(&mut g, r#"AuxTimerStart "*fe" 4 0"#);
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fe""#), 3.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeElapsed "*fe""#), 1.0);

    // Repeated pause 1 / 1: the first returns 0, the second 1, and nothing double-freezes.
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*fe" 1"#), 0.0);
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*fe" 1"#), 1.0);
    for _ in 0..3 {
        g.tick();
    }
    // Paused: left and the pre-pause elapsed are both retained.
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fe""#), 3.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeElapsed "*fe""#), 1.0);

    // Repeated resume 0 / 0: no time jump.
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*fe" 0"#), 1.0);
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*fe" 0"#), 0.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "*fe""#), 3.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeElapsed "*fe""#), 1.0);

    g.tick();
    let left = n(&mut g, r#"AuxTimerTimeLeft "*fe""#);
    let elapsed = n(&mut g, r#"AuxTimerTimeElapsed "*fe""#);
    assert_eq!((left, elapsed), (2.0, 2.0));
    assert_eq!(left + elapsed, n(&mut g, r#"AuxTimerTimeToCountdown "*fe""#));
    assert_eq!(left + elapsed, 4.0);
}

#[test]
fn seconds_timer_elapsed_survives_pause_and_resume_idempotently() {
    let f = fixture();
    let mut g = game(&f);
    g.cfg.frame_seconds = 0.25;

    q(&mut g, r#"AuxTimerStart "*se" 1 4"#);
    g.tick();
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    assert!(close(n(&mut g, r#"AuxTimerTimeLeft "*se""#), 0.75));
    assert!(close(n(&mut g, r#"AuxTimerTimeElapsed "*se""#), 0.25));

    assert_eq!(n(&mut g, r#"AuxTimerPaused "*se" 1"#), 0.0);
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*se" 1"#), 1.0);
    g.tick();
    g.tick();
    assert!(close(n(&mut g, r#"AuxTimerTimeLeft "*se""#), 0.75));
    assert!(close(n(&mut g, r#"AuxTimerTimeElapsed "*se""#), 0.25));

    assert_eq!(n(&mut g, r#"AuxTimerPaused "*se" 0"#), 1.0);
    assert_eq!(n(&mut g, r#"AuxTimerPaused "*se" 0"#), 0.0);
    assert!(close(n(&mut g, r#"AuxTimerTimeLeft "*se""#), 0.75));
    assert!(close(n(&mut g, r#"AuxTimerTimeElapsed "*se""#), 0.25));

    g.tick();
    let left = n(&mut g, r#"AuxTimerTimeLeft "*se""#);
    let elapsed = n(&mut g, r#"AuxTimerTimeElapsed "*se""#);
    assert!(close(left, 0.5) && close(elapsed, 0.5));
    assert!(close(left + elapsed, 1.0));
}

#[test]
fn nan_countdown_expires_and_negative_countdown_never_reports_negative_elapsed() {
    let f = fixture();
    let mut g = game(&f);

    // [design] a NaN countdown is taken as 0, so neither mode makes an immortal timer.
    for (name, flags) in [("*nanf", 0), ("*nans", 4)] {
        q(&mut g, &format!("AuxTimerStart \"{name}\" (sqrt -1) {flags}"));
        assert_eq!(n(&mut g, &format!("AuxTimerTimeLeft \"{name}\"")), 0.0, "{name}");
        assert_eq!(n(&mut g, &format!("AuxTimerTimeElapsed \"{name}\"")), 0.0, "{name}");
        g.tick();
        assert_eq!(n(&mut g, &format!("AuxTimerTimeLeft \"{name}\"")), -1.0, "{name} must expire");
    }

    // A negative countdown reads left 0 and never a negative elapsed time.
    for (name, flags) in [("*negf", 0), ("*negs", 4)] {
        q(&mut g, &format!("AuxTimerStart \"{name}\" -5 {flags}"));
        assert!(n(&mut g, &format!("AuxTimerTimeElapsed \"{name}\"")) >= 0.0, "{name}");
        g.tick();
        assert_eq!(n(&mut g, &format!("AuxTimerTimeLeft \"{name}\"")), -1.0, "{name}");
    }
}

fn roundtrip_snapshot(snap: &fnv_game::game::GameSnapshot) -> fnv_game::game::GameSnapshot {
    let bytes = serde_json::to_vec(snap).expect("serialize GameSnapshot");
    serde_json::from_slice(&bytes).expect("deserialize GameSnapshot")
}

fn restore_cold<'a>(f: &'a Fixture, snap: &fnv_game::game::GameSnapshot) -> Game<'a> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    fnv_extender::restore(&f.data, world, GameConfig { strict: true, ..GameConfig::default() }, snap)
        .expect("Game::restore")
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn seconds_timer_persists_across_save_and_restore_and_expires() {
    let f = fixture();
    let mut g = game(&f);
    g.cfg.frame_seconds = 0.25;

    // Permanent-private (flags=4) and permanent-public (default flags=7).
    q(&mut g, r#"AuxTimerStart "sec_priv" 2.0 4"#);
    q(&mut g, r#"AuxTimerStart "_sec_pub" 3.0"#);
    g.tick(); // +0.25s
    g.tick(); // +0.50s

    assert!(close(n(&mut g, r#"AuxTimerTimeLeft "sec_priv""#), 1.5));
    assert!(close(n(&mut g, r#"AuxTimerTimeElapsed "sec_priv""#), 0.5));
    assert!(close(n(&mut g, r#"AuxTimerTimeLeft "_sec_pub""#), 2.5));
    assert!(close(n(&mut g, r#"AuxTimerTimeElapsed "_sec_pub""#), 0.5));

    let snap = roundtrip_snapshot(&g.snapshot());
    assert_eq!(snap.aux_timers.len(), 2);

    // Advance original game's clock far past expiry before restoring.
    for _ in 0..20 {
        g.tick();
    }
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "sec_priv""#), -1.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "_sec_pub""#), -1.0);

    // Cold restore: timers resume from exact saved remaining/elapsed and countdown.
    let mut r = restore_cold(&f, &snap);
    r.cfg.frame_seconds = 0.25;
    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "sec_priv""#), 1.5));
    assert!(close(n(&mut r, r#"AuxTimerTimeElapsed "sec_priv""#), 0.5));
    assert_eq!(n(&mut r, r#"AuxTimerTimeToCountdown "sec_priv""#), 2.0);
    assert_eq!(n(&mut r, r#"AuxTimerPaused "sec_priv""#), 0.0);

    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "_sec_pub""#), 2.5));
    assert!(close(n(&mut r, r#"AuxTimerTimeElapsed "_sec_pub""#), 0.5));
    assert_eq!(n(&mut r, r#"AuxTimerTimeToCountdown "_sec_pub""#), 3.0);

    // Tick 5 times (+1.25s): sec_priv has 0.25s left, _sec_pub has 1.25s left.
    for _ in 0..5 {
        r.tick();
    }
    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "sec_priv""#), 0.25));
    assert!(close(n(&mut r, r#"AuxTimerTimeElapsed "sec_priv""#), 1.75));
    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "_sec_pub""#), 1.25));

    // Tick 1 more time (+0.25s): sec_priv hits 0.0s remaining; the next tick's
    // `expire_aux_timers` removes it while `_sec_pub` keeps counting down.
    r.tick();
    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "sec_priv""#), 0.0));
    r.tick();
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "sec_priv""#), -1.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeToCountdown "sec_priv""#), -1.0);
    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "_sec_pub""#), 0.75));
}

#[test]
fn frame_timer_persists_across_save_and_restore_independent_of_dt() {
    let f = fixture();
    let mut g = game(&f);
    g.cfg.frame_seconds = 0.5;

    // Frame timer with flags=0 (and another with flags=256 update bit).
    q(&mut g, r#"AuxTimerStart "frm_priv" 5 0"#);
    q(&mut g, r#"AuxTimerStart "_frm_upd" 4 256"#);
    g.tick();
    g.tick();
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "frm_priv""#), 3.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeElapsed "frm_priv""#), 2.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "_frm_upd""#), 2.0);
    assert_eq!(n(&mut g, r#"AuxTimerTimeElapsed "_frm_upd""#), 2.0);

    let snap = roundtrip_snapshot(&g.snapshot());

    // Advance frames in live game past expiry.
    for _ in 0..10 {
        g.tick();
    }
    assert_eq!(n(&mut g, r#"AuxTimerTimeLeft "frm_priv""#), -1.0);

    let mut r = restore_cold(&f, &snap);
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "frm_priv""#), 3.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeElapsed "frm_priv""#), 2.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeToCountdown "frm_priv""#), 5.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "_frm_upd""#), 2.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeElapsed "_frm_upd""#), 2.0);

    // Huge dt still decrements frame timers by exactly 1 frame per tick.
    r.cfg.frame_seconds = 9.0;
    r.tick();
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "frm_priv""#), 2.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeElapsed "frm_priv""#), 3.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "_frm_upd""#), 1.0);

    r.tick();
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "frm_priv""#), 1.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "_frm_upd""#), -1.0);

    r.tick();
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "frm_priv""#), -1.0);
}

#[test]
fn paused_timers_stay_paused_across_save_and_restore() {
    let f = fixture();
    let mut g = game(&f);
    g.cfg.frame_seconds = 0.25;

    q(&mut g, r#"AuxTimerStart "p_sec" 2.0 7"#);
    q(&mut g, r#"AuxTimerStart "p_frm" 5 0"#);
    g.tick(); // p_sec: 1.75 left / 0.25 elapsed; p_frm: 4 left / 1 elapsed
    assert_eq!(n(&mut g, r#"AuxTimerPaused "p_sec" 1"#), 0.0);
    assert_eq!(n(&mut g, r#"AuxTimerPaused "p_frm" 1"#), 0.0);

    // Ticking while paused does not advance them.
    g.tick();
    g.tick();

    let snap = roundtrip_snapshot(&g.snapshot());
    let mut r = restore_cold(&f, &snap);
    r.cfg.frame_seconds = 0.25;

    assert_eq!(n(&mut r, r#"AuxTimerPaused "p_sec""#), 1.0);
    assert_eq!(n(&mut r, r#"AuxTimerPaused "p_frm""#), 1.0);
    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "p_sec""#), 1.75));
    assert!(close(n(&mut r, r#"AuxTimerTimeElapsed "p_sec""#), 0.25));
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "p_frm""#), 4.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeElapsed "p_frm""#), 1.0);

    // Still frozen after restore while paused.
    r.tick();
    r.tick();
    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "p_sec""#), 1.75));
    assert!(close(n(&mut r, r#"AuxTimerTimeElapsed "p_sec""#), 0.25));
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "p_frm""#), 4.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeElapsed "p_frm""#), 1.0);

    // Unpause and verify they resume cleanly.
    assert_eq!(n(&mut r, r#"AuxTimerPaused "p_sec" 0"#), 1.0);
    assert_eq!(n(&mut r, r#"AuxTimerPaused "p_frm" 0"#), 1.0);
    r.tick();
    assert!(close(n(&mut r, r#"AuxTimerTimeLeft "p_sec""#), 1.5));
    assert!(close(n(&mut r, r#"AuxTimerTimeElapsed "p_sec""#), 0.5));
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "p_frm""#), 3.0);
    assert_eq!(n(&mut r, r#"AuxTimerTimeElapsed "p_frm""#), 2.0);
}

#[test]
fn temporary_prefix_and_expired_timers_are_not_saved_and_do_not_leak_on_same_run_reload() {
    let f = fixture();
    let mut g = game(&f);
    g.cfg.frame_seconds = 0.25;

    // Early save with only one permanent timer.
    q(&mut g, r#"AuxTimerStart "early_perm" 10.0 7"#);
    let early_snap = roundtrip_snapshot(&g.snapshot());

    // Start temporary-private, temporary-public, zero/expired, and another permanent timer.
    q(&mut g, r#"AuxTimerStart "*temp_priv" 10.0 7"#);
    q(&mut g, r#"AuxTimerStart "*_temp_pub" 10.0 0"#);
    q(&mut g, r#"AuxTimerStart "expired_zero" 0.0 7"#);
    q(&mut g, r#"AuxTimerStart "later_perm" 5.0 7"#);

    let later_snap = roundtrip_snapshot(&g.snapshot());
    let saved_names: Vec<&str> = later_snap.aux_timers.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(saved_names, vec!["early_perm", "later_perm"]);

    // Cold restore of later_snap: neither temporary timer nor expired_zero survives.
    let mut r_later = restore_cold(&f, &later_snap);
    assert_eq!(n(&mut r_later, r#"AuxTimerTimeLeft "*temp_priv""#), -1.0);
    assert_eq!(n(&mut r_later, r#"AuxTimerTimeLeft "*_temp_pub""#), -1.0);
    assert_eq!(n(&mut r_later, r#"AuxTimerTimeLeft "expired_zero""#), -1.0);
    assert!(close(n(&mut r_later, r#"AuxTimerTimeLeft "later_perm""#), 5.0));

    // Same-run reload back to early_snap via take_session/put_session:
    // temporary timers and later_perm must NOT leak into the reloaded older save.
    let session = g.take_session();
    let mut r_early = restore_cold(&f, &early_snap);
    r_early.put_session(session);
    assert!(close(n(&mut r_early, r#"AuxTimerTimeLeft "early_perm""#), 10.0));
    assert_eq!(n(&mut r_early, r#"AuxTimerTimeLeft "later_perm""#), -1.0);
    assert_eq!(n(&mut r_early, r#"AuxTimerTimeLeft "*temp_priv""#), -1.0);
    assert_eq!(n(&mut r_early, r#"AuxTimerTimeLeft "*_temp_pub""#), -1.0);
}

#[test]
fn older_snapshot_without_aux_timers_field_deserializes_and_clears_session_timers() {
    let f = fixture();
    let mut g = game(&f);

    // Produce a JSON snapshot and strip the `aux_timers` key to simulate an older .nvfsave.
    let mut val = serde_json::to_value(g.snapshot()).expect("snapshot to json");
    val.as_object_mut().expect("snapshot object").remove("aux_timers");
    let legacy_snap: fnv_game::game::GameSnapshot =
        serde_json::from_value(val).expect("legacy snapshot without aux_timers must deserialize");
    assert!(legacy_snap.aux_timers.is_empty());

    // Start live timers in the current session, then perform a same-run reload of legacy_snap.
    q(&mut g, r#"AuxTimerStart "live_perm" 10.0 7"#);
    q(&mut g, r#"AuxTimerStart "*live_temp" 10.0 7"#);
    assert!(n(&mut g, r#"AuxTimerTimeLeft "live_perm""#) > 0.0);

    let session = g.take_session();
    let mut restored = restore_cold(&f, &legacy_snap);
    restored.put_session(session);

    assert_eq!(n(&mut restored, r#"AuxTimerTimeLeft "live_perm""#), -1.0);
    assert_eq!(n(&mut restored, r#"AuxTimerTimeLeft "*live_temp""#), -1.0);
}

#[test]
fn aux_timer_snapshot_preserves_plugin_owner_flags_ordering_and_filters_invalid() {
    let f = fixture();
    let mut g = game(&f);

    // Start timers in non-sorted order with distinct flags and plugin owners.
    q(&mut g, r#"AuxTimerStart "zeta" 5.0 7"#);
    q(&mut g, r#"AuxTimerStart "alpha" 4 256"#);
    g.showoff.timer_mods.insert((fnv_sim::FormId::PLAYER_REF, "zeta".into()), "mod_a.esp".into());
    g.showoff.timer_mods.insert((fnv_sim::FormId::PLAYER_REF, "alpha".into()), "mod_b.esp".into());

    let snap = roundtrip_snapshot(&g.snapshot());
    // Deterministic `(owner, name)` ordering and preserved flags + plugin metadata.
    let ordered: Vec<(&str, u32, &str)> = snap
        .aux_timers
        .iter()
        .map(|t| (t.name.as_str(), t.flags, t.plugin.as_str()))
        .collect();
    assert_eq!(ordered, vec![("alpha", 256, "mod_b.esp"), ("zeta", 7, "mod_a.esp")]);

    // Plugin owner survives restore: ClearShowoffSavedData 0 1 (query plugin "") does not
    // clear timers owned by mod_a.esp / mod_b.esp, while it clears an unowned ("") timer.
    let mut r = restore_cold(&f, &snap);
    assert_eq!(
        r.showoff.timer_mods.get(&(fnv_sim::FormId::PLAYER_REF, "zeta".into())).map(String::as_str),
        Some("mod_a.esp")
    );
    assert_eq!(
        r.showoff.timer_mods.get(&(fnv_sim::FormId::PLAYER_REF, "alpha".into())).map(String::as_str),
        Some("mod_b.esp")
    );
    q(&mut r, r#"AuxTimerStart "local_tmr" 3.0 7"#);
    q(&mut r, "ClearShowoffSavedData 0 1");
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "local_tmr""#), -1.0, "matching plugin timer cleared");
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "zeta""#), 5.0, "mod_a.esp timer preserved");
    assert_eq!(n(&mut r, r#"AuxTimerTimeLeft "alpha""#), 4.0, "mod_b.esp timer preserved");

    // Omitted `flags` deserializes to default `7` (seconds mode).
    let mut timer_val = serde_json::to_value(&snap.aux_timers[0]).expect("serialize SavedAuxTimer");
    timer_val.as_object_mut().expect("SavedAuxTimer object").remove("flags");
    let omitted_flags: fnv_extender::nvse_jip2::SavedAuxTimer =
        serde_json::from_value(timer_val).expect("deserialize SavedAuxTimer without flags");
    assert_eq!(omitted_flags.flags, 7);

    // Non-finite and negative remaining values are ignored on restore, and duplicate
    // case-folded entries with empty plugin clear any stale plugin owner.
    let mut custom_snap = g.snapshot();
    custom_snap.aux_timers = vec![
        fnv_extender::nvse_jip2::SavedAuxTimer {
            owner: fnv_sim::FormId::PLAYER_REF,
            name: "dup_tmr".into(),
            remaining: 5.0,
            countdown: 5.0,
            flags: 7,
            paused: false,
            plugin: "mod_a.esp".into(),
        },
        fnv_extender::nvse_jip2::SavedAuxTimer {
            owner: fnv_sim::FormId::PLAYER_REF,
            name: "DUP_TMR".into(),
            remaining: 3.0,
            countdown: 5.0,
            flags: 7,
            paused: false,
            plugin: String::new(),
        },
        fnv_extender::nvse_jip2::SavedAuxTimer {
            owner: fnv_sim::FormId::PLAYER_REF,
            name: "bad_nan".into(),
            remaining: f64::NAN,
            countdown: 5.0,
            flags: 7,
            paused: false,
            plugin: String::new(),
        },
        fnv_extender::nvse_jip2::SavedAuxTimer {
            owner: fnv_sim::FormId::PLAYER_REF,
            name: "bad_neg".into(),
            remaining: -1.0,
            countdown: 5.0,
            flags: 7,
            paused: false,
            plugin: String::new(),
        },
    ];
    let mut r2 = restore_cold(&f, &custom_snap);
    assert_eq!(n(&mut r2, r#"AuxTimerTimeLeft "bad_nan""#), -1.0);
    assert_eq!(n(&mut r2, r#"AuxTimerTimeLeft "bad_neg""#), -1.0);
    assert!(close(n(&mut r2, r#"AuxTimerTimeLeft "dup_tmr""#), 3.0));
    assert!(
        !r2.showoff.timer_mods.contains_key(&(fnv_sim::FormId::PLAYER_REF, "dup_tmr".into())),
        "stale mod_a.esp owner was cleared by empty-plugin duplicate"
    );
}
