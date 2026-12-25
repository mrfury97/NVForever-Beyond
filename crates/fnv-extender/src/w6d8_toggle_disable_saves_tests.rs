//! Regression tests for ToggleDisableSaves keying by the calling script's plugin (#7229):
//! JAM's bullet time runs it from a key handler and a main-loop callback, neither with a
//! quest or self_ref, so the old reference-based owner keyed them to different values and
//! the block never cleared when the mod later called it with 0. A console, a query or a
//! Script Runner file shares one owner and never releases a mod's block.

use crate::traits::*;
use fnv_game::common::*;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const JAM_HITS: u32 = 0xA00;

/// Two plugins so a test can tell one mod's block from another's, and JAM's scripts as
/// SCPT function scripts of `Jam.esm` — the plugin name is what a plugin's own records
/// carry, so both JAM paths below key to the same owner.
fn jam_fixture() -> (GameData, FormStore, RefTable) {
    let key_handler = {
        let mut f = vec![sub(b"EDID", z("JBTOnKey"))];
        f.extend(unit(0, &script(&[(0, None, Vec::new())]), &[], &[]));
        f.push(sub(b"SCTX", b"scn JBTOnKey\nint iKey\nstring_var sourceMarker\nBegin Function {iKey}\n  set KeyHits to KeyHits + 1\n  ToggleDisableSaves 1\nEnd\n".to_vec()));
        record(b"SCPT", 0, 0xB00, &f)
    };
    let main_loop = {
        let mut f = vec![sub(b"EDID", z("JBTMainLoop"))];
        f.extend(unit(0, &script(&[(0, None, Vec::new())]), &[], &[]));
        f.push(sub(b"SCTX", b"scn JBTMainLoop\nstring_var sourceMarker\nBegin Function\n  ToggleDisableSaves 0\nEnd\n".to_vec()));
        record(b"SCPT", 0, 0xB01, &f)
    };
    let scripts = [&key_handler[..], &main_loop[..]].concat();
    let bytes = [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))])),
        top(
            b"GLOB",
            &record(
                b"GLOB",
                0,
                JAM_HITS,
                &[sub(b"EDID", z("KeyHits")), sub(b"FNAM", vec![b'f']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())],
            ),
        ),
        top(b"SCPT", &scripts),
    ]
    .concat();
    let plugins = vec![
        Plugin::parse(&bytes, "Jam.esm".into()).unwrap(),
        Plugin::parse(&tes4(), "Other.esm".into()).unwrap(),
    ];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let p = root.join("script/functions.json");
    let j: Json = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    (data, forms, refs)
}

fn game(f: &(GameData, FormStore, RefTable)) -> Game<'_> {
    let (data, forms, refs) = f;
    let world = World::new(forms, refs, SimConfig::default());
    Game::new(data, world, GameConfig { strict: true, frame_seconds: 0.02, ..GameConfig::default() })
}

fn run(g: &mut Game, body: &str) {
    g.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), RunCtx::default()).unwrap();
}

fn hits(g: &Game) -> f32 {
    g.world.global(FormId(JAM_HITS)).unwrap()
}

/// Call ToggleDisableSaves as a script of `plugin` would: `Game::other.plugin` set to the
/// calling script's plugin (game.rs sets it from the running unit per call).
fn toggle(g: &mut Game, plugin: &str, on: bool) {
    g.other.plugin = plugin.into();
    let ctx = RunCtx::default();
    crate::nvse_jg7::call(g, &ctx, "toggledisablesaves", None, &[XVal::Num(if on { 1.0 } else { 0.0 })])
        .expect("ToggleDisableSaves is handled")
        .expect("no error");
}

/// The real JAM paths: a key handler (no quest, no self_ref) registers the block; a
/// main-loop callback (on the player) lifts it. Both are functions of one plugin, so both
/// key to that plugin and saving comes back.
#[test]
fn one_mod_disables_then_enables_saving() {
    let f = jam_fixture();
    let mut g = game(&f);
    assert!(!g.saves_disabled());
    run(&mut g, "SetOnKeyDownEventHandler JBTOnKey 1 30");
    g.jip_event("keydown", None, vec![XVal::Num(30.0)]);
    assert!(g.saves_disabled(), "the mod blocks saving");
    // JAM's main-loop callback: runs on the player, as SetGameMainLoopCallback does.
    run(&mut g, "SetGameMainLoopCallback JBTMainLoop 1");
    g.tick();
    assert!(!g.saves_disabled(), "the same mod unblocks it");
    assert_eq!(hits(&g), 1.0, "the key handler ran once");
}

#[test]
fn two_mods_block_until_both_enable() {
    let f = jam_fixture();
    let mut g = game(&f);
    toggle(&mut g, "jam.esm", true);
    toggle(&mut g, "other.esm", true);
    assert!(g.saves_disabled());
    // One mod enabling leaves the other's block.
    toggle(&mut g, "jam.esm", false);
    assert!(g.saves_disabled(), "other.esm still blocks");
    toggle(&mut g, "other.esm", false);
    assert!(!g.saves_disabled(), "both have enabled");
}

#[test]
fn console_does_not_release_a_mod_block() {
    let f = jam_fixture();
    let mut g = game(&f);
    // A mod disables saving through ToggleDisableSaves.
    toggle(&mut g, "jam.esm", true);
    assert!(g.saves_disabled());
    // The console (no plugin, a reference selected or not) must not release the mod block:
    // "Does not work when set from the console" (GECK wiki ToggleDisableSaves). The old
    // 0xFF key, or a selected reference's byte equal to a mod's load-order position, let the
    // console lift it (#7229).
    for sel in [None, Some(FormId(0x00000014))] {
        g.other.plugin.clear();
        let ctx = RunCtx { self_ref: sel, ..RunCtx::default() };
        crate::nvse_jg7::call(&mut g, &ctx, "toggledisablesaves", None, &[XVal::Num(0.0)])
            .unwrap()
            .unwrap();
        assert!(g.saves_disabled(), "console with selection {sel:?} cannot lift the mod block");
    }
    // Only the calling script can lift it.
    toggle(&mut g, "jam.esm", false);
    assert!(!g.saves_disabled());
}

#[test]
fn loading_a_save_clears_the_block() {
    let f = jam_fixture();
    let mut g = game(&f);
    toggle(&mut g, "jam.esm", true);
    assert!(g.saves_disabled());
    // The block is session state (OtherState is not saved), so a restored game starts clear.
    let snap = g.snapshot();
    let (data, forms, refs) = &f;
    let world = World::restore(forms, refs, &snap.sim).unwrap();
    let back = Game::restore(data, world, g.cfg, &snap).unwrap();
    assert!(!back.saves_disabled(), "a load clears the block");
}
