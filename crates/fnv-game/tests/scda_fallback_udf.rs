//! Shipped `Begin Function` (`0x000D`) UDFs whose `SCTX` fails source compilation (such
//! as wrapped two-line `SetUIString` arguments rejected under `script-compiler.md` §1,
//! #8236) keep and execute their shipped `SCDA` bytes in `Mode::Auto`, while source-only
//! scripts with the same uncompilable `SCTX` continue to fail without admission.
use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{GameConfig, RunCtx};
use fnv_game::source_compile::{mode, Mode};
use fnv_game::{ui_loading, GameData};
use fnv_script::ir::FUNCTION_BLOCK;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use fnv_ui::MemSource;

const UDF_FLAGS_ZERO: u32 = 0x0100_0810;
const UDF_FLAGS_ONE: u32 = 0x0100_0811;
const SOURCE_ONLY_BROKEN: u32 = 0x0100_0812;
const UDF_UNDECLARED_PARAM: u32 = 0x0100_0813;

fn header(masters: &[&str]) -> Vec<u8> {
    let mut fields = vec![sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())];
    for master in masters {
        fields.extend([sub(b"MAST", z(master)), sub(b"DATA", vec![0; 8])]);
    }
    record(b"TES4", 1, 0, &fields)
}

fn len_str(s: &str) -> Vec<u8> {
    [le16(s.len() as u16), s.as_bytes().to_vec()].concat()
}

fn if_stmt(op: u16, skip: u16, cond: &[u8]) -> Vec<u8> {
    st(op, &[le16(skip), le16(cond.len() as u16), cond.to_vec()].concat())
}

/// Synthetic `Begin Function { int iOption, int iHover }` bytecode (`0x000D`) matching the
/// observed xNVSE layout: `If iOption == 1 && iHover == 1` sets a two-line tooltip string
/// with trailing `\r\n` via `SetUIString` (`0x14A6`), `ElseIf iOption == 2 && iHover == 1`
/// sets a float trait via `SetUIFloat` (`0x14A5`).
fn shipped_ui_udf_scda(trait_path: &str, tooltip: &str, float_path: &str, float_val: f64) -> Vec<u8> {
    let cond1 = ex(&[
        var(b's', 1),
        a("1"),
        a("=="),
        var(b's', 2),
        a("1"),
        a("=="),
        a("&&"),
    ]);
    let cond2 = ex(&[
        var(b's', 1),
        a("2"),
        a("=="),
        var(b's', 2),
        a("1"),
        a("=="),
        a("&&"),
    ]);

    let call_str = st(0x14A6, &[le16(2), len_str(trait_path), len_str(tooltip)].concat());
    let mut float_body = [le16(2), len_str(float_path)].concat();
    float_body.push(b'z');
    float_body.extend_from_slice(&float_val.to_le_bytes());
    let call_flt = st(0x14A5, &float_body);

    let body = [
        if_stmt(0x16, 1, &cond1),
        call_str,
        if_stmt(0x18, 1, &cond2),
        call_flt,
        st(0x19, &[]),
    ]
    .concat();
    let end = st(0x11, &[]);
    let block_len = (body.len() + end.len()) as u32;
    let mut begin_body = [le16(0x000D), block_len.to_le_bytes().to_vec()].concat();
    begin_body.extend_from_slice(&[1, 2, 1, 0, 1, 2, 0, 1, 0]);

    [st(0x1D, &[]), st(0x10, &begin_body), body, end].concat()
}

fn scpt_with_scda(id: u32, edid: &str, flags: u16, scda: &[u8], sctx: &str) -> Vec<u8> {
    let mut schr = vec![0u8; 4];
    schr.extend(0u32.to_le_bytes());
    schr.extend((scda.len() as u32).to_le_bytes());
    schr.extend(2u32.to_le_bytes());
    schr.extend(0u16.to_le_bytes());
    schr.extend(flags.to_le_bytes());

    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"SCHR", schr), sub(b"SCDA", scda.to_vec())];
    for (idx, name) in [(1u32, "iSlot"), (2u32, "iMode")] {
        let mut slsd = idx.to_le_bytes().to_vec();
        slsd.extend([0u8; 12]);
        slsd.push(1);
        slsd.extend([0u8; 7]);
        subs.push(sub(b"SLSD", slsd));
        subs.push(sub(b"SCVR", z(name)));
    }
    subs.push(sub(b"SCTX", sctx.as_bytes().to_vec()));
    record(b"SCPT", 0, id, &subs)
}

fn source_only_scpt(id: u32, edid: &str, sctx: &str) -> Vec<u8> {
    let mut schr = vec![0u8; 4];
    schr.extend(0u32.to_le_bytes());
    schr.extend(0u32.to_le_bytes());
    schr.extend(2u32.to_le_bytes());
    schr.extend(0u16.to_le_bytes());
    schr.extend(0u16.to_le_bytes());

    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"SCHR", schr)];
    for (idx, name) in [(1u32, "iSlot"), (2u32, "iMode")] {
        let mut slsd = idx.to_le_bytes().to_vec();
        slsd.extend([0u8; 12]);
        slsd.push(1);
        slsd.extend([0u8; 7]);
        subs.push(sub(b"SLSD", slsd));
        subs.push(sub(b"SCVR", z(name)));
    }
    subs.push(sub(b"SCTX", sctx.as_bytes().to_vec()));
    record(b"SCPT", 0, id, &subs)
}

#[test]
fn shipped_begin_function_with_wrapped_set_ui_string_source_runs_retained_scda() {
    assert_eq!(mode(), Mode::Auto, "this regression exercises ordinary Auto selection");

    let label_path = "HUDMainMenu/Panel/Tip/string";
    let float_path = "HUDMainMenu/Panel/Opt/value";
    let tooltip = "Synthetic tooltip line.\r\n";

    // Two-line wrapped string literal: intentionally rejected by source compilation (#6758).
    let broken_source = |name: &str| {
        format!(
            "scn {name}\r\nint iSlot\r\nint iMode\r\nBegin Function {{ iSlot, iMode }}\r\n  If iSlot == 1 && iMode == 1\r\n    SetUIString \"{label_path}\" \"Synthetic tooltip line.\r\n\"\r\n  ElseIf iSlot == 2 && iMode == 1\r\n    SetUIFloat \"{float_path}\" 42.5\r\n  EndIf\r\nEnd\r\n"
        )
    };

    let scda_zero = shipped_ui_udf_scda(label_path, tooltip, float_path, 42.5);
    let scda_one = shipped_ui_udf_scda(label_path, tooltip, float_path, 84.5);
    // Shipped 0x000D payload whose first parameter points to undeclared SLSD index 9.
    let mut scda_undeclared = shipped_ui_udf_scda(label_path, tooltip, float_path, 12.5);
    let tail_pos = scda_undeclared.windows(9).position(|w| w == [1, 2, 1, 0, 1, 2, 0, 1, 0]).unwrap();
    scda_undeclared[tail_pos + 2] = 9;

    let base = header(&[]);
    let mod_esp = [
        header(&["Base.esm"]),
        top(
            b"SCPT",
            &[
                scpt_with_scda(UDF_FLAGS_ZERO, "SynthFallbackUdfZero", 0, &scda_zero, &broken_source("SynthFallbackUdfZero")),
                scpt_with_scda(UDF_FLAGS_ONE, "SynthFallbackUdfOne", 1, &scda_one, &broken_source("SynthFallbackUdfOne")),
                source_only_scpt(SOURCE_ONLY_BROKEN, "SynthBrokenSourceOnlyUdf", &broken_source("SynthBrokenSourceOnlyUdf")),
                scpt_with_scda(UDF_UNDECLARED_PARAM, "SynthUndeclaredParamUdf", 0, &scda_undeclared, &broken_source("SynthUndeclaredParamUdf")),
            ]
            .concat(),
        ),
    ]
    .concat();

    let plugins = [
        Plugin::parse(&base, "Base.esm".into()).unwrap(),
        Plugin::parse(&mod_esp, "SynthUiMod.esp".into()).unwrap(),
    ];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &json, &refs);

    assert_eq!(data.source_units.len(), 4, "{:?}", data.source_units);
    for u in &data.source_units {
        assert_eq!(u.error.as_ref().map(|e| e.kind), Some("mismatched_quotes"), "{u:?}");
    }
    assert_eq!(data.issues.count("script_source_does_not_compile"), 4);

    // Retained SCDA UDFs decode cleanly and are admitted even with SCHR.flags == 0.
    for (form, expected_scda) in [(UDF_FLAGS_ZERO, &scda_zero), (UDF_FLAGS_ONE, &scda_one)] {
        let compiled = data.script(FormId(form)).expect("fallback SCDA UDF must be admitted");
        assert_eq!(compiled.raw, 0, "retained SCDA must decode without raw pieces");
        assert_eq!(&compiled.unit.bytes, expected_scda);
        assert!(compiled.has_block(FUNCTION_BLOCK));
    }
    // Negative controls: source-only broken script and undeclared-param 0x000D UDF are not admitted.
    assert!(data.script(FormId(SOURCE_ONLY_BROKEN)).is_none());
    assert!(data.script(FormId(UDF_UNDECLARED_PARAM)).is_none());
    let bad_key = format!("SynthUiMod.esp|SCPT 0x{UDF_UNDECLARED_PARAM:08X}");
    let bad_unit = &data.units[data.unit_by_key[&bad_key]];
    assert!(bad_unit.raw > 0);
    assert_eq!(bad_unit.program.blocks[0].event, 0x000D);
    assert!(!bad_unit.has_block(FUNCTION_BLOCK));

    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    game.new_game();
    let ui_src = MemSource::default().with(
        "menus\\main\\hud_main_menu.xml",
        r#"<menu name="HUDMainMenu"><rect name="Panel"><rect name="Tip"><string>initial</string></rect><rect name="Opt"><value>0</value></rect></rect></menu>"#,
    );
    let paths = ui_src.files.keys().cloned().collect::<Vec<_>>();
    ui_loading::load(&mut game, Box::new(ui_src), paths);

    // Control: iHover == 0 does not match either branch, proving parameter 2 bound 0.
    game.run_query("Begin Function {}\nCall SynthFallbackUdfZero 1 0\nEnd\n", RunCtx::default()).unwrap();
    assert_eq!(game.ui_tree.get_string(label_path).as_deref(), Some("initial"));

    // iOption == 1, iHover == 1 writes the shipped SetUIString payload with CRLF preserved.
    game.run_query("Begin Function {}\nCall SynthFallbackUdfZero 1 1\nEnd\n", RunCtx::default()).unwrap();
    assert_eq!(game.ui_tree.get_string(label_path).as_deref(), Some(tooltip));

    // iOption == 2, iHover == 1 writes the shipped SetUIFloat payload.
    game.run_query("Begin Function {}\nCall SynthFallbackUdfZero 2 1\nEnd\n", RunCtx::default()).unwrap();
    assert_eq!(game.ui_tree.get_float(float_path), Some(42.5));

    // SCHR.flags == 1 fallback UDF behaves identically.
    game.run_query("Begin Function {}\nCall SynthFallbackUdfOne 2 1\nEnd\n", RunCtx::default()).unwrap();
    assert_eq!(game.ui_tree.get_float(float_path), Some(84.5));

    assert!(
        !game.events.iter().any(|e| matches!(e.kind, fnv_game::trace::EventKind::Skipped { .. })),
        "unexpected script skips: {:?}",
        game.events
    );
}
