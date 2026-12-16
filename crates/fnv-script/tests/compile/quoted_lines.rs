use super::{World, compile, table};

#[test]
fn set_ui_string_requires_the_closing_quote_on_the_same_line() {
    let t = table();
    for ending in ["\n", "\r\n"] {
        let source = |argument: &str| {
            format!("scn ExampleScript\nbegin Function {{}}\nSetUIString \"ExampleMenu/Panel/*:9/string\" {argument}\nend")
                .replace('\n', ending)
        };
        for argument in ["\"Line one.\"", "\"AABB\" ; trailing"] {
            let c = compile(&source(argument), &t, &World, None);
            assert_eq!(
                c.errors().count(),
                0,
                "{ending:?} {argument:?}: {:?}",
                c.diags
            );
        }

        let rejected = |argument: &str| {
            let c = compile(&source(argument), &t, &World, None);
            assert!(
                c.errors().any(|d| d.kind == "mismatched_quotes"),
                "{ending:?} {argument:?}: {:?}",
                c.diags
            );
        };
        for argument in [
            "\"Line one.\n\"",
            "\"AA\nBB\"",
            "\"AA\n\nBB\"",
            "\"AA;BB\"",
            "\"AA;\nBB\"",
            "\"AA\n;BB\"",
            "\"AA",
        ] {
            rejected(argument);
        }
        for breaks in [7, 8, 9] {
            rejected(&format!("\"AA{}\nBB\"", "\nXX".repeat(breaks - 1)));
        }
    }
}
