//! The list of game-data tests, `docs/game-data-tests.md`, is the files that call this
//! crate, with the command that runs each (#7913). This test fails when they differ, and
//! when a test file reads a game-data variable itself instead of through this crate (its
//! skip would be silent again). On a difference it prints the table to paste.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const LIST: &str = "docs/game-data-tests.md";
const BEGIN: &str = "<!-- game-data-tests:begin (crates/nvf-test-data/tests/list.rs checks this table) -->";
const END: &str = "<!-- game-data-tests:end -->";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

/// Every `.rs` file under `dir`, build output and vendored code left out.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if !matches!(name.as_str(), "target" | "vendor" | "node_modules") && !name.starts_with('.') {
                rust_files(&p, out);
            }
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
}

/// `[[test]]` targets of a crate's Cargo.toml: path → name.
fn test_targets(manifest: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for block in manifest.split("[[test]]").skip(1) {
        let field = |key: &str| {
            block.lines().take_while(|l| !l.trim_start().starts_with('[')).find_map(|l| {
                let (k, v) = l.split_once('=')?;
                (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
            })
        };
        if let (Some(name), Some(path)) = (field("name"), field("path")) {
            out.insert(path, name);
        }
    }
    out
}

/// The cargo command that runs the game-data tests of `file` (relative to the root).
fn command(root: &Path, file: &str) -> String {
    let parts: Vec<&str> = file.split('/').collect();
    let (krate_dir, rest) = (parts[..2].join("/"), parts[2..].join("/"));
    let manifest = fs::read_to_string(root.join(&krate_dir).join("Cargo.toml")).unwrap();
    let package = manifest.lines().find_map(|l| l.strip_prefix("name = ")).unwrap().trim_matches('"').to_string();
    let stem = Path::new(file).file_stem().unwrap().to_string_lossy().into_owned();
    let autotests = !manifest.contains("autotests = false");
    let target = if let Some(module) = rest.strip_prefix("src/") {
        let module = module.trim_end_matches(".rs").trim_end_matches("/mod").replace('/', "::");
        format!("--lib {module}::")
    } else if let Some(name) = test_targets(&manifest).get(&rest) {
        format!("--test {name}")
    } else if autotests {
        format!("--test {stem}")
    } else {
        // fnv-game: the files of tests/main.rs, one binary named `integration`.
        format!("--test integration {stem}::")
    };
    // A file with ignored tests (a measurement such as abilities.rs's) runs them too.
    let ignored = if fs::read_to_string(root.join(file)).unwrap().contains("#[ignore") { " -- --include-ignored" } else { "" };
    format!("cargo test --release --locked -p {package} {target}{ignored}")
}

fn table(root: &Path, files: &[String]) -> String {
    let mut t = String::from("| File | Runs with |\n|---|---|\n");
    for f in files {
        t += &format!("| `{f}` | `{}` |\n", command(root, f));
    }
    t
}

#[test]
fn the_list_is_the_files_that_use_the_helper() {
    let root = root();
    let mut all = Vec::new();
    rust_files(&root.join("crates"), &mut all);
    rust_files(&root.join("engine"), &mut all);
    let own = root.join("crates/nvf-test-data");
    let mut files = Vec::new();
    let mut bypass = Vec::new();
    for p in all.iter().filter(|p| !p.starts_with(&own)) {
        let text = fs::read_to_string(p).unwrap_or_default();
        let rel = p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        if text.contains("nvf_test_data::") {
            files.push(rel.clone());
        }
        // A test file that reads a data variable itself skips silently again.
        let in_tests = rel.split('/').any(|c| c == "tests");
        let code = text.lines().filter(|l| !l.trim_start().starts_with("//"));
        if in_tests && code.into_iter().any(|l| nvf_test_data::DATA_VARS.iter().any(|v| l.contains(&format!("\"{v}\"")))) {
            bypass.push(rel);
        }
    }
    files.sort();
    assert!(bypass.is_empty(), "these test files read a game-data variable themselves; use nvf_test_data::data_dir instead: {bypass:?}");
    // A Windows checkout may have CRLF line endings.
    let doc = fs::read_to_string(root.join(LIST)).unwrap().replace("\r\n", "\n");
    let listed = doc.split_once(BEGIN).and_then(|(_, r)| r.split_once(END)).map(|(t, _)| t.trim().to_string()).unwrap_or_default();
    let want = table(&root, &files);
    assert_eq!(listed, want.trim(), "{LIST} is out of date; replace the table between its markers with:\n\n{want}");
}

#[test]
fn a_target_is_found_by_its_path() {
    let m = "[package]\nname = \"x\"\n\n[[test]]\nname = \"integration\"\npath = \"tests/main.rs\"\n\n[[test]]\nname = \"sup5\"\npath = \"tests/sup5.rs\"\n";
    let t = test_targets(m);
    assert_eq!(t.get("tests/main.rs").map(String::as_str), Some("integration"));
    assert_eq!(t.get("tests/sup5.rs").map(String::as_str), Some("sup5"));
}
