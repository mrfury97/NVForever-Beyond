use super::{fixture, folders, game, n, q};
use fnv_script::vm::XVal;

fn array_to_file(g: &mut fnv_game::game::Game<'_>, elems: &[i32], args: &str) -> f64 {
    let mut script = String::from("let aIn := ar_Construct \"array\"\n");
    for v in elems {
        script.push_str(&format!("ar_Append aIn {v}\n"));
    }
    script.push_str(&format!("SetFunctionValue ({args})"));
    match q(g, &script) {
        XVal::Num(x) => x,
        v => panic!("{args}: {v:?}"),
    }
}

#[test]
fn excel_array_to_file_rejects_biff8_span_overflow_without_mutating() {
    let f = fixture();
    let mut g = game(&f);
    let (_game_dir, layer) = folders();
    let book_path = layer.join("GameRoot").join("xlBounds.xls");

    // Seed sentinel cells at the maximum BIFF8 coordinates so we can detect partial writes.
    assert_eq!(n(&mut g, r#"ExcelWriteFloat "xlBounds" 0 0 255 111"#), 1.0);
    assert_eq!(n(&mut g, r#"ExcelWriteFloat "xlBounds" 0 65535 0 222"#), 1.0);
    let before_bytes = std::fs::read(&book_path).unwrap();

    // Horizontal 2-element write at col 255 overflows (255 + 1 = 256 > 255): fails without mutating.
    assert_eq!(array_to_file(&mut g, &[901, 902], r#"ExcelArrayToFile "xlBounds" 0 0 255 aIn 1"#), -1.0);
    assert_eq!(n(&mut g, r#"ExcelReadFloat "xlBounds" 0 0 255"#), 111.0);
    assert_eq!(std::fs::read(&book_path).unwrap(), before_bytes);

    // Vertical 2-element write at row 65535 overflows (65535 + 1 = 65536 > 65535): fails without mutating.
    assert_eq!(array_to_file(&mut g, &[903, 904], r#"ExcelArrayToFile "xlBounds" 0 65535 0 aIn 0"#), -1.0);
    assert_eq!(n(&mut g, r#"ExcelReadFloat "xlBounds" 0 65535 0"#), 222.0);
    assert_eq!(std::fs::read(&book_path).unwrap(), before_bytes);

    // Overflowing write to a non-existent workbook does not create a file.
    assert_eq!(array_to_file(&mut g, &[1, 2], r#"ExcelArrayToFile "xlBoundsUncreated" 0 0 255 aIn 1"#), -1.0);
    assert!(!layer.join("GameRoot").join("xlBoundsUncreated.xls").exists());

    // Valid boundary writes: col 254 (2 elements -> 254, 255) and row 65534 (2 elements -> 65534, 65535).
    assert_eq!(array_to_file(&mut g, &[301, 302], r#"ExcelArrayToFile "xlBounds" 0 1 254 aIn 1"#), 1.0);
    assert_eq!(n(&mut g, r#"ExcelReadFloat "xlBounds" 0 1 254"#), 301.0);
    assert_eq!(n(&mut g, r#"ExcelReadFloat "xlBounds" 0 1 255"#), 302.0);

    assert_eq!(array_to_file(&mut g, &[401, 402], r#"ExcelArrayToFile "xlBounds" 0 65534 1 aIn 0"#), 1.0);
    assert_eq!(n(&mut g, r#"ExcelReadFloat "xlBounds" 0 65534 1"#), 401.0);
    assert_eq!(n(&mut g, r#"ExcelReadFloat "xlBounds" 0 65535 1"#), 402.0);
}
