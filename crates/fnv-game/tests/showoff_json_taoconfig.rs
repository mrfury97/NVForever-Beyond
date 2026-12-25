//! ShowOff NVSE `ReadFromJSON` / `WriteToJSON` `parserMode = 2` (TaoConfig) parity tests
//! (`docs/spec-notes/ext-showoff.md` §8, `w4d_38_showoff_perk_stagger_fade`).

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
    let plugins = vec![Plugin::parse(&bytes, "ShowOffTaoConfigTest.esm".into()).unwrap()];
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

fn s(g: &mut Game, body: &str) -> String {
    match q(g, body) {
        XVal::Str(t) => t,
        v => panic!("{body}: {v:?}"),
    }
}

#[test]
fn w4d_38_taoconfig_probe_fixture_parity() {
    let f = fixture();
    let mut g = game(&f);

    // Exact fixtures from `tools/capture/nvse/catalogs/wave4d_extenders.json` (`w4d_38_showoff_perk_stagger_fade`).
    assert!(g.mod_files.write_root_bytes(
        "nvseprobe_w4d_so_std.json",
        br#"{"a": 42, "b": "ok"}
"#,
    ));
    assert!(g.mod_files.write_root_bytes(
        "nvseprobe_w4d_so_tao.cfg",
        b"a = 42\nb = \"tao\"\n",
    ));

    // Standard JSON continues to succeed in modes 0, 1, and 2.
    assert_eq!(n(&mut g, r#"ReadFromJSON "nvseprobe_w4d_so_std.json" "/a" 0"#), 42.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "nvseprobe_w4d_so_std.json" "/a" 1"#), 42.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "nvseprobe_w4d_so_std.json" "/a" 2"#), 42.0);

    // TaoConfig succeeds in mode 2 and fails in modes 0 and 1.
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "nvseprobe_w4d_so_tao.cfg" "/a" 0)"#), 0.0);
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "nvseprobe_w4d_so_tao.cfg" "/a" 1)"#), 0.0);
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "nvseprobe_w4d_so_tao.cfg" "/a" 2)"#), 1.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "nvseprobe_w4d_so_tao.cfg" "/a" 2"#), 42.0);
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"nvseprobe_w4d_so_tao.cfg\" \"/b\" 2\nSetFunctionValue t"),
        "tao"
    );
}

#[test]
fn taoconfig_nested_objects_arrays_comments_strings_and_bom() {
    let f = fixture();
    let mut g = game(&f);

    let cfg = concat!(
        "\u{feff}",
        "// leading C++ line comment\r\n",
        "# hash line comment\n",
        "/* multi-line\n",
        "   block comment */\n",
        "section = {\n",
        "  x = 1.5,\n",
        "  \"y\": -2e+1\n",
        "  flag = true,\n",
        "  nothing = null\n",
        "  list = [1, 2, 3,]\n",
        "}\n",
        "note = \"café = 1 // ok # also\"\n",
        "escaped = \"quote: \\\"hi\\\"\\nline2\"\n",
        "exp_val = 1e+2\n",
    );
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_rich.cfg", cfg.as_bytes()));

    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "NVFTest\tao_rich.cfg" "/section/x" 0)"#), 0.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_rich.cfg" "/section/x" 2"#), 1.5);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_rich.cfg" "/section/y" 2"#), -20.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_rich.cfg" "/section/flag" 2"#), 1.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_rich.cfg" "/section/nothing" 2"#), 0.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_rich.cfg" "/section/list/2" 2"#), 3.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_rich.cfg" "/exp_val" 2"#), 100.0);
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\tao_rich.cfg\" \"/note\" 2\nSetFunctionValue t"),
        "café = 1 // ok # also"
    );
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\tao_rich.cfg\" \"/escaped\" 2\nSetFunctionValue t"),
        "quote: \"hi\"\nline2"
    );

    // Top-level explicit JSON array and standalone scientific number also work in mode 2.
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_arr.json", b"[10, 20, 30,]"));
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_arr.json" "/1" 2"#), 20.0);
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_num.cfg", b"1e+3"));
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_num.cfg" "" 2"#), 1000.0);
}

#[test]
fn taoconfig_negative_controls_reject_invalid_syntax() {
    let f = fixture();
    let mut g = game(&f);

    let invalid_cases: &[(&str, &[u8])] = &[
        ("unterminated_block.cfg", br#"a = 1 /* unclosed"#),
        ("slash_star_slash.cfg", br#"a = 1 /*/"#),
        ("missing_value.cfg", b"a ="),
        ("missing_value_before_next.cfg", b"a =\nb = 2"),
        ("missing_key.cfg", b"= 1"),
        ("mismatched_brace.cfg", b"a = 1\n}"),
        ("unclosed_brace.cfg", b"{ a = 1"),
        ("unclosed_string.cfg", b"a = \"unterminated"),
        ("double_comma_arr.cfg", b"a = [1,,2]"),
        ("leading_comma_arr.cfg", b"a = [,1]"),
        ("double_comma_obj.cfg", b"a = 1,, b = 2"),
        ("stray_token.cfg", b"{\"a\": 1} extra"),
        ("bare_word.cfg", b"just_a_key"),
        ("comments_only.cfg", b"// line\n# hash\n/* block */"),
        ("empty_file.cfg", b""),
        ("glued_negative_top.cfg", b"a = -1foo = 2"),
        ("glued_negative_braced.cfg", b"{ a = -1b = 2 }"),
        ("glued_positive.cfg", b"a = 1foo = 2"),
        ("two_dots.cfg", b"a = 1.2.3"),
        ("leading_zero.cfg", b"a = 01"),
        ("lone_surrogate.cfg", br#"a = "\ud800""#),
    ];

    for (name, bytes) in invalid_cases {
        let path = format!("NVFTest\\bad_tao_{name}");
        assert!(g.mod_files.write_root_bytes(&path, bytes));
        assert_eq!(
            n(&mut g, &format!("TestExpr (ReadFromJSON \"{path}\" \"\" 2)")),
            0.0,
            "{name} must fail in mode 2"
        );
        assert_eq!(
            n(&mut g, &format!("TestExpr (ReadFromJSON \"{path}\" \"\" 0)")),
            0.0,
            "{name} must fail in mode 0"
        );
    }

    // Mode 0 strictly rejects `a = 42`.
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_mode0_reject.cfg", b"a = 42"));
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "NVFTest\tao_mode0_reject.cfg" "/a" 0)"#), 0.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_mode0_reject.cfg" "/a" 2"#), 42.0);
}

#[test]
fn writetojson_mode2_preserves_siblings_from_existing_taoconfig() {
    let f = fixture();
    let mut g = game(&f);

    let initial = b"# header\nkeep = 10\nsection = {\n  old = \"stay\",\n  count = 1,\n}\n";
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_write.cfg", initial));

    assert_eq!(n(&mut g, r#"WriteToJSON 99 "NVFTest\tao_write.cfg" "/section/count" 2 0 1 0"#), 1.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_write.cfg" "/keep" 0 0"#), 10.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\tao_write.cfg" "/section/count" 0 0"#), 99.0);
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\tao_write.cfg\" \"/section/old\" 0 0\nSetFunctionValue t"),
        "stay"
    );
}

fn read_num(g: &mut Game, file: &str, ptr: &str) -> f64 {
    n(g, &format!("ReadFromJSON \"{file}\" \"{ptr}\" 2"))
}

fn parses(g: &mut Game, file: &str) -> bool {
    n(g, &format!("TestExpr (ReadFromJSON \"{file}\" \"\" 2)")) == 1.0
}

#[test]
fn taoconfig_number_tokens_share_one_scanner() {
    let f = fixture();
    let mut g = game(&f);

    let ok = b"a = -0\nb = -3.14e-2\nc = 1e+2\nd = 1e-2\ne = -1E+1\nf = 0\ng = 0.5\n";
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_nums.cfg", ok));
    assert_eq!(read_num(&mut g, "NVFTest\\tao_nums.cfg", "/a"), 0.0);
    assert!((read_num(&mut g, "NVFTest\\tao_nums.cfg", "/b") + 0.0314).abs() < 1e-12);
    assert_eq!(read_num(&mut g, "NVFTest\\tao_nums.cfg", "/c"), 100.0);
    assert_eq!(read_num(&mut g, "NVFTest\\tao_nums.cfg", "/d"), 0.01);
    assert_eq!(read_num(&mut g, "NVFTest\\tao_nums.cfg", "/e"), -10.0);
    assert_eq!(read_num(&mut g, "NVFTest\\tao_nums.cfg", "/g"), 0.5);

    // Glued tokens are one malformed token, never two silently split entries.
    for (i, bad) in [
        &b"a = -1foo = 2"[..],
        b"{ a = -1b = 2 }",
        b"a = 1foo = 2",
        b"[-1x, 2]",
        b"a = -",
        b"a = --1",
        b"a = 1.2.3",
        b"a = 01",
        b"a = -01",
    ]
    .iter()
    .enumerate()
    {
        let path = format!("NVFTest\\tao_badnum{i}.cfg");
        assert!(g.mod_files.write_root_bytes(&path, bad));
        assert!(!parses(&mut g, &path), "{:?} must fail", String::from_utf8_lossy(bad));
    }
}

#[test]
fn taoconfig_nesting_depth_is_bounded_without_overflowing_the_stack() {
    let f = fixture();
    let mut g = game(&f);

    let arr = |depth: usize| format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
    let obj = |depth: usize| format!("{}1{}", "{a:".repeat(depth), "}".repeat(depth));

    // [design] limit of 128 nested `[` / `{`, the same as serde_json's default.
    for (label, depth, ok) in [("64", 64, true), ("128", 128, true), ("129", 129, false), ("100k", 100_000, false)] {
        let path = format!("NVFTest\\tao_deep_arr_{label}.cfg");
        assert!(g.mod_files.write_root_bytes(&path, arr(depth).as_bytes()));
        assert_eq!(parses(&mut g, &path), ok, "array depth {depth}");
        if ok {
            assert_eq!(read_num(&mut g, &path, &"/0".repeat(depth)), 1.0);
        }

        let path = format!("NVFTest\\tao_deep_obj_{label}.cfg");
        assert!(g.mod_files.write_root_bytes(&path, obj(depth).as_bytes()));
        assert_eq!(parses(&mut g, &path), ok, "object depth {depth}");
        if ok {
            assert_eq!(read_num(&mut g, &path, &"/a".repeat(depth)), 1.0);
        }
    }

    // The same limit holds for a nested value of an implicit top-level object.
    let nested = format!("k = {}", arr(129));
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_deep_implicit.cfg", nested.as_bytes()));
    assert!(!parses(&mut g, "NVFTest\\tao_deep_implicit.cfg"));
}

#[test]
fn taoconfig_keyword_keys_standalone_values_and_unicode_escapes() {
    let f = fixture();
    let mut g = game(&f);

    // `true` / `false` / `null` are ordinary bare keys when followed by a separator.
    let kw = b"true = 1\nfalse = 2\nnull = 3\n";
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_kwkeys.cfg", kw));
    assert_eq!(read_num(&mut g, "NVFTest\\tao_kwkeys.cfg", "/true"), 1.0);
    assert_eq!(read_num(&mut g, "NVFTest\\tao_kwkeys.cfg", "/false"), 2.0);
    assert_eq!(read_num(&mut g, "NVFTest\\tao_kwkeys.cfg", "/null"), 3.0);

    // Standalone keyword documents are values.
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_kw_true.cfg", b"true"));
    assert_eq!(read_num(&mut g, "NVFTest\\tao_kw_true.cfg", ""), 1.0);
    for (name, text) in [("false", "false"), ("null", "null")] {
        let path = format!("NVFTest\\tao_kw_{name}.cfg");
        assert!(g.mod_files.write_root_bytes(&path, text.as_bytes()));
        assert!(parses(&mut g, &path), "standalone {name}");
        assert_eq!(read_num(&mut g, &path, ""), 0.0, "standalone {name}");
    }

    // JSON string escapes: \uXXXX and a surrogate pair, in values and in quoted keys.
    let esc = "kA = \"caf\\u00e9 \\ud83d\\ude00\"\n\"k\\u0042\" = 7\n";
    assert!(g.mod_files.write_root_bytes("NVFTest\\tao_uesc.cfg", esc.as_bytes()));
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\tao_uesc.cfg\" \"/kA\" 2\nSetFunctionValue t"),
        "café \u{1f600}"
    );
    assert_eq!(read_num(&mut g, "NVFTest\\tao_uesc.cfg", "/kB"), 7.0);
}