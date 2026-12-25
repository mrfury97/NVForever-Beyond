//! ShowOff NVSE `ReadFromJSON` / `WriteToJSON` `parserMode = 1` (JAXN) parity tests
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
    let plugins = vec![Plugin::parse(&bytes, "ShowOffJaxnTest.esm".into()).unwrap()];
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
fn w4d_38_probe_fixture_parity() {
    let f = fixture();
    let mut g = game(&f);

    // Exact fixtures from `tools/capture/nvse/catalogs/wave4d_extenders.json` (`w4d_38_showoff_perk_stagger_fade`).
    assert!(g.mod_files.write_root_bytes(
        "nvseprobe_w4d_so_std.json",
        br#"{"a": 42, "b": "ok"}
"#,
    ));
    assert!(g.mod_files.write_root_bytes(
        "nvseprobe_w4d_so_jaxn.json",
        b"// comment\n{\"a\": 42, \"b\": \"jaxn\",}\n",
    ));

    assert_eq!(n(&mut g, r#"ReadFromJSON "nvseprobe_w4d_so_std.json" "/a" 0"#), 42.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "nvseprobe_w4d_so_std.json" "/a" 1"#), 42.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "nvseprobe_w4d_so_std.json" "/a" 2"#), 42.0);

    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "nvseprobe_w4d_so_jaxn.json" "/a" 0)"#), 0.0);
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "nvseprobe_w4d_so_jaxn.json" "/a" 1)"#), 1.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "nvseprobe_w4d_so_jaxn.json" "/a" 1"#), 42.0);
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"nvseprobe_w4d_so_jaxn.json\" \"/b\" 1\nSetFunctionValue t"),
        "jaxn"
    );

    // Mode 2 (TaoConfig) also accepts `//` comments and trailing commas, while unsupported
    // non-0/1/2 modes (e.g., mode 99) remain strict JSON [design].
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "nvseprobe_w4d_so_jaxn.json" "/a" 2)"#), 1.0);
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "nvseprobe_w4d_so_jaxn.json" "/a" 99)"#), 0.0);
}

#[test]
fn jaxn_comments_bom_trailing_commas_and_strings() {
    let f = fixture();
    let mut g = game(&f);

    let jaxn = concat!(
        "\u{feff}",
        "// leading line comment\r\n",
        "{\n",
        "  /* multi-line\n",
        "     block comment with // nested slashes */\n",
        "  \"url\": \"http://example.com\",\n",
        "  \"fake_comment\": \"/* not a comment */\",\n",
        "  \"fake_comma\": \"a, }\",\n",
        "  \"escaped\": \"foo \\\"// bar\\\"\",\n",
        "  \"backslash_before_quote\": \"foo \\\\\" // trailing comment after backslash-quote\n",
        "  ,\n",
        "  \"arr\": [\n",
        "    10,\n",
        "    20, // comment before trailing comma\n",
        "    [\n",
        "      30,\n",
        "      40, /* comment before ] */\n",
        "    ],\n",
        "  ],\n",
        "  \"n\": 7,\n",
        "} // EOF comment without trailing newline"
    );
    assert!(g.mod_files.write_root_bytes("NVFTest\\jaxn_rich.json", jaxn.as_bytes()));

    // Mode 0 strictly rejects comments and trailing commas.
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "NVFTest\jaxn_rich.json" "/n" 0)"#), 0.0);

    // Mode 1 parses comments, BOM, and trailing commas while leaving string literals intact.
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\jaxn_rich.json" "/n" 1"#), 7.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\jaxn_rich.json" "/arr/2/1" 1"#), 40.0);
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\jaxn_rich.json\" \"/url\" 1\nSetFunctionValue t"),
        "http://example.com"
    );
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\jaxn_rich.json\" \"/fake_comment\" 1\nSetFunctionValue t"),
        "/* not a comment */"
    );
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\jaxn_rich.json\" \"/fake_comma\" 1\nSetFunctionValue t"),
        "a, }"
    );
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\jaxn_rich.json\" \"/escaped\" 1\nSetFunctionValue t"),
        "foo \"// bar\""
    );
    assert_eq!(
        s(&mut g, "string_var t\nlet t := ReadFromJSON \"NVFTest\\jaxn_rich.json\" \"/backslash_before_quote\" 1\nSetFunctionValue t"),
        "foo \\"
    );
}

#[test]
fn jaxn_negative_controls_reject_invalid_syntax() {
    let f = fixture();
    let mut g = game(&f);

    let invalid_cases: &[(&str, &[u8])] = &[
        ("unterminated_block.json", br#"{"a": 1 /* unclosed"#),
        ("slash_star_slash.json", br#"{"a": 1 /*/ }"#),
        ("double_comma_mid.json", br#"[1,,2]"#),
        ("double_comma_end.json", br#"[1,,]"#),
        ("double_comma_comment.json", br#"[1, /* c */ , ]"#),
        ("leading_comma_val.json", br#"[,1]"#),
        ("leading_comma_empty_arr.json", br#"[,]"#),
        ("leading_comma_empty_obj.json", br#"{,}"#),
        ("merged_numbers_comment.json", br#"[1/*c*/2]"#),
        ("comments_only.json", b"// only line\n/* only block */"),
    ];

    for (name, bytes) in invalid_cases {
        let path = format!("NVFTest\\bad_{name}");
        assert!(g.mod_files.write_root_bytes(&path, bytes));
        assert_eq!(
            n(&mut g, &format!("TestExpr (ReadFromJSON \"{path}\" \"\" 1)")),
            0.0,
            "{name} must fail in mode 1"
        );
        assert_eq!(
            n(&mut g, &format!("TestExpr (ReadFromJSON \"{path}\" \"\" 0)")),
            0.0,
            "{name} must fail in mode 0"
        );
    }

    // Mode 0 strictly rejects each JAXN construct individually.
    let mode0_rejected: &[(&str, &[u8])] = &[
        ("line_comment.json", b"// c\n{\"a\": 1}"),
        ("block_comment.json", b"/* c */ {\"a\": 1}"),
        ("trailing_obj.json", br#"{"a": 1,}"#),
        ("trailing_arr.json", br#"[1,]"#),
    ];
    for (name, bytes) in mode0_rejected {
        let path = format!("NVFTest\\m0_{name}");
        assert!(g.mod_files.write_root_bytes(&path, bytes));
        assert_eq!(
            n(&mut g, &format!("TestExpr (ReadFromJSON \"{path}\" \"\" 0)")),
            0.0,
            "{name} must fail in mode 0"
        );
        assert_eq!(
            n(&mut g, &format!("TestExpr (ReadFromJSON \"{path}\" \"\" 1)")),
            1.0,
            "{name} must succeed in mode 1"
        );
    }
}

#[test]
fn writetojson_mode1_preserves_siblings_and_respects_cache() {
    let f = fixture();
    let mut g = game(&f);

    let initial = b"// config\n{\n  \"keep\": 10,\n  /* update target */\n  \"count\": 1,\n}\n";
    assert!(g.mod_files.write_root_bytes("NVFTest\\jaxn_write.json", initial));

    // Mode 1 updates `/count` while keeping `/keep`, writing standard JSON back.
    assert_eq!(n(&mut g, r#"WriteToJSON 99 "NVFTest\jaxn_write.json" "/count" 1 0 1 0"#), 1.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\jaxn_write.json" "/keep" 0 0"#), 10.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\jaxn_write.json" "/count" 0 0"#), 99.0);

    // Cache interaction: mode 1 cached read populates cache, while `useCache = 0` bypasses it
    // so mode 0 still rejects the on-disk JAXN file.
    assert!(g.mod_files.write_root_bytes("NVFTest\\jaxn_cache.json", initial));
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\jaxn_cache.json" "/keep" 1 1"#), 10.0);
    assert_eq!(n(&mut g, r#"TestExpr (ReadFromJSON "NVFTest\jaxn_cache.json" "/keep" 0 0)"#), 0.0);
    // `WriteToJSON` with `saveFile = 0, useCache = 1` updates the cached doc without editing the file.
    assert_eq!(n(&mut g, r#"WriteToJSON 77 "NVFTest\jaxn_cache.json" "/count" 1 1 0"#), 1.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\jaxn_cache.json" "/count" 0 1"#), 77.0);
    assert_eq!(n(&mut g, r#"ReadFromJSON "NVFTest\jaxn_cache.json" "/count" 1 0"#), 1.0);
}
