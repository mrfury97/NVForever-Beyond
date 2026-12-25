//! The ratchet on the registry of implemented extender functions (#7895).
//!
//! `crates/fnv-game/data/extender_registry.tsv` lists every extender name and alias of
//! the function catalogue (`schemas/script/functions.json`, family `extender`) that
//! reaches a handler, with its owner (`fnv_extender::nvse::extender_registry`). This test
//! probes each catalogue name on an empty game (`fnv_extender::nvse::probe_handler`), retrying
//! unresolved setters with arguments. It fails when:
//! - a listed name reaches no handler any more, or another owner (an implementation was
//!   dropped or moved: edit the list in the same change, so review sees it);
//! - a name reaches a handler and is not listed (a new implementation: add it);
//! - two dispatchers answer one name (only the first ever runs);
//! - the list is not sorted, repeats a name, names an unknown owner, or lists a name the
//!   catalogue no longer has.
//!
//! To write the list from what the code answers now (then read the diff before
//! committing: every removed line is a function that no longer works):
//!
//! ```text
//! NVF_BLESS_EXTENDER_REGISTRY=1 cargo test --release --locked -p fnv-game --test extender_registry
//! ```

use fnv_esm::{LoadOrder, Schema};
use fnv_game::game::GameConfig;
use fnv_extender::nvse::{self, OWNER_CALL, OWNER_SCRIPT};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_script::vm::XVal;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const BLESS: &str = "NVF_BLESS_EXTENDER_REGISTRY";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn registry_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/extender_registry.tsv")
}

/// Every extender name and alias of the catalogue, lower case.
fn catalogue_names(catalogue: &serde_json::Value) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for row in catalogue["functions"].as_array().expect("functions") {
        if row["family"].as_str() != Some("extender") {
            continue;
        }
        let aliases = row["aliases"].as_array().into_iter().flatten().filter_map(|a| a.as_str());
        for n in row["name"].as_str().into_iter().chain(aliases) {
            names.insert(n.to_ascii_lowercase());
        }
    }
    names
}

const HEADER: &str = "\
# The registry of implemented extender functions (#7895): every extender name and alias of
# schemas/script/functions.json that reaches a handler, lower case, a tab, and its owner:
# the dispatcher of fnv_extender::nvse::NVSE_DISPATCHERS that answers it (named by module),
# `call` (nvse::call's own arms) or `script` (the script VM, Game::ext_call's handlers or
# the compiler's flow statements). nvse::call reads it to go straight to a dispatcher.
# The test crates/fnv-game/tests/extender_registry.rs checks it against the code: a name
# that stops reaching its owner fails it, so dropping an implementation needs this file
# edited in the same change. To write it from the code (read the diff before committing):
#   NVF_BLESS_EXTENDER_REGISTRY=1 cargo test --release --locked -p fnv-game --test extender_registry
";

#[test]
fn extender_registry_matches_what_the_code_answers() {
    let schemas = root().join("schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let catalogue: serde_json::Value = serde_json::from_str(fnv_script::table::FUNCTIONS_JSON).unwrap();
    let table = FunctionTable::builtin().unwrap();
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &catalogue, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

    // Probe every catalogue name; a handler that panics took the name (quietly here).
    let names = catalogue_names(&catalogue);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let probes: BTreeMap<String, nvse::HandlerProbe> = names.iter().map(|n| (n.clone(), nvse::probe_handler(&mut g, n))).collect();

    let actual: BTreeMap<&str, &str> = probes.iter().filter_map(|(n, p)| Some((n.as_str(), p.owner()?))).collect();
    let mut problems = Vec::new();
    for (name, probe) in &probes {
        if probe.dispatchers.len() > 1 {
            problems.push(format!("{name}: answered by {} dispatchers ({}); only the first runs: drop the others", probe.dispatchers.len(), probe.dispatchers.join(", ")));
        }
    }
    // `nvse::call` jumps to a name's dispatcher; the ordered walk would give the same
    // answer only while no earlier dispatcher answers the name with other arguments.
    let order: BTreeMap<&str, usize> = nvse::dispatcher_names().enumerate().map(|(i, n)| (n, i)).collect();
    let shapes: [&[XVal]; 5] = [
        &[XVal::Num(1.0)],
        &[XVal::Num(1.0), XVal::Num(2.0)],
        &[XVal::Str("someVar".into())],
        &[XVal::Ref(FormId::PLAYER_REF.0), XVal::Num(1.0)],
        &[XVal::Str("someVar".into()), XVal::Num(1.0), XVal::Ref(FormId::PLAYER_REF.0)],
    ];
    for (name, owner) in &actual {
        let Some(&at) = order.get(owner) else { continue };
        for args in shapes {
            let earlier: Vec<_> = nvse::answering_dispatchers(&mut g, name, args).into_iter().filter(|d| order[d] < at).collect();
            if !earlier.is_empty() {
                problems.push(format!("{name}: owned by {owner}, but the earlier {} answer it with {args:?}", earlier.join(", ")));
                break;
            }
        }
    }
    std::panic::set_hook(hook);

    if std::env::var_os(BLESS).is_some_and(|v| v == "1") {
        let mut text = HEADER.to_string();
        for (name, owner) in &actual {
            writeln!(text, "{name}\t{owner}").unwrap();
        }
        std::fs::write(registry_path(), text).unwrap();
        assert!(problems.is_empty(), "the list is written, but:\n{}", problems.join("\n"));
        return;
    }

    // The file's own shape.
    let owners: BTreeSet<&str> = nvse::dispatcher_names().chain([OWNER_CALL, OWNER_SCRIPT]).collect();
    assert_eq!(owners.len(), nvse::dispatcher_names().count() + 2, "two dispatchers share a name, or one is named `call`/`script`");
    let text = nvse::EXTENDER_REGISTRY_TSV;
    let data_lines = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#'));
    for line in data_lines {
        let ok = line.split_once('\t').is_some_and(|(n, o)| !n.is_empty() && n == n.to_ascii_lowercase() && !o.contains('\t'));
        if !ok {
            problems.push(format!("not `name<TAB>owner` in lower case: {line:?}"));
        }
    }
    let listed = nvse::extender_registry();
    for pair in listed.windows(2) {
        if pair[0].0 >= pair[1].0 {
            problems.push(format!("not sorted, or listed twice: {} then {}", pair[0].0, pair[1].0));
        }
    }
    for (name, owner) in listed {
        if !owners.contains(owner) {
            problems.push(format!("{name}: unknown owner {owner}"));
        }
        if !names.contains(*name) {
            problems.push(format!("{name}: not an extender name or alias of functions.json any more: drop the line"));
        }
    }

    // The ratchet: what is listed still answers, with the same owner; what answers is listed.
    let listed: BTreeMap<&str, &str> = listed.iter().copied().collect();
    for (name, owner) in &listed {
        match actual.get(name) {
            None if names.contains(*name) => problems.push(format!("{name}: listed ({owner}) but reaches no handler now: an implementation was lost")),
            Some(now) if now != owner => problems.push(format!("{name}: listed as {owner}, answered by {now} now")),
            _ => {}
        }
    }
    for (name, owner) in &actual {
        if !listed.contains_key(name) {
            problems.push(format!("{name}: reaches a handler ({owner}) and is not listed: add `{name}\t{owner}`"));
        }
    }
    assert!(
        problems.is_empty(),
        "crates/fnv-game/data/extender_registry.tsv does not match the code ({} problems):\n{}\n\nAdding a function: add its line (or {BLESS}=1, \
         see this file's header). Removing one: edit the list in the same change.",
        problems.len(),
        problems.join("\n")
    );
}
