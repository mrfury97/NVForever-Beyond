//! [design] One independently mergeable declaration per wire feature.
use std::{collections::BTreeMap, env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=features");
    let mut entries = BTreeMap::new();
    for entry in fs::read_dir("features").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "wire") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let text = fs::read_to_string(&path).unwrap();
        let fields: Vec<_> = text.split_whitespace().collect();
        let [id, revision, mode] = fields[..] else { panic!("expected ID REVISION MODE in {path:?}") };
        let id = id.parse::<u32>().unwrap();
        let revision = revision.parse::<u16>().unwrap();
        assert!(id > 0 && revision > 0, "zero feature or revision in {path:?}");
        let required = match mode {
            "required" => true,
            "optional" => false,
            _ => panic!("unknown feature mode in {path:?}"),
        };
        assert!(entries.insert(id, (revision, required)).is_none(), "duplicate feature {id} in {path:?}");
    }
    let mut code = String::from("&[");
    for (id, (revision, required)) in entries {
        code.push_str(&format!("Feature {{ id: {id}, revision: {revision}, required: {required} }},"));
    }
    code.push(']');
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("features.rs"), code).unwrap();
}
