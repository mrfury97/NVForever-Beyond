//! The contested-rules register (`docs/handoff/contested-rules.md`, #7902) and the code
//! and tests that carry its markers agree.
//!
//! A rule for the original's behaviour that has flipped on a hypothesis is written down
//! in the register: its versions, the evidence each had, and the observer check that
//! would settle it. Its code and its tests carry a marker line, the marker word followed
//! by the rule's id and its evidence, exactly as the register's `Evidence:` line has it.
//! Each pinned test's body is fingerprinted in the register, so a change to its asserts
//! fails here until the register's evidence, history and fingerprint are changed with it:
//! the next change has to update the evidence, not only rewrite the test.
//!
//! This test checks that:
//! - every marker in `crates/` and `engine/` names a rule of the register, with the
//!   register's evidence, and sits in a file the rule lists (`Code:` or `Pinned:`);
//! - every file the register lists holds the rule's marker; a pinned test's marker is in
//!   the comments and attributes right above its `fn`, and its body's fingerprint is the
//!   register's;
//! - every check a rule names exists (a file in `docs/handoff/observer-checks/`, or
//!   `oN`, a numbered check in `docs/handoff/observer-checks.md`);
//! - a rule whose evidence holds a `[hypothesis` names a check, and the list of such rules
//!   (`docs/handoff/observer-checks/7902-rules-on-hypothesis.md`, one ``- `id` `` item each)
//!   names exactly them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The marker word, built so that this file does not hold a marker itself.
fn marker() -> String {
    ["contested", "-rule:"].concat()
}

const REGISTER: &str = "docs/handoff/contested-rules.md";
const HYPOTHESIS_LIST: &str = "docs/handoff/observer-checks/7902-rules-on-hypothesis.md";

#[derive(Debug, Default)]
struct Rule {
    evidence: String,
    checks: Vec<String>,
    code: Vec<String>,
    /// (path, test function, fingerprint)
    pinned: Vec<(String, String, String)>,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The register's rules: a `## <id>: <title>` heading, then `- Evidence:`, `- Check:`,
/// `- Code:` and `- Pinned:` lines (the last two may repeat).
fn register() -> BTreeMap<String, Rule> {
    let text = read(REGISTER);
    let mut rules: BTreeMap<String, Rule> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            current = h.split_once(':').map(|(id, _)| id.trim().to_owned()).filter(|id| {
                !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            });
            if let Some(id) = &current {
                assert!(rules.insert(id.clone(), Rule::default()).is_none(), "{REGISTER}: rule {id} twice");
            }
            continue;
        }
        let Some(id) = &current else { continue };
        let rule = rules.get_mut(id).unwrap();
        let line = line.trim();
        if let Some(v) = line.strip_prefix("- Evidence:") {
            rule.evidence = v.trim().to_owned();
        } else if let Some(v) = line.strip_prefix("- Check:") {
            let v = v.trim();
            if v != "none" {
                rule.checks.extend(v.split(',').map(|c| c.trim().trim_matches('`').to_owned()).filter(|c| !c.is_empty()));
            }
        } else if let Some(v) = line.strip_prefix("- Code:") {
            rule.code.push(v.trim().trim_matches('`').to_owned());
        } else if let Some(v) = line.strip_prefix("- Pinned:") {
            let parts: Vec<&str> = v.split_whitespace().map(|p| p.trim_matches('`')).collect();
            assert_eq!(parts.len(), 3, "{REGISTER}: rule {id}: `- Pinned: <path> <fn> <fingerprint>`, got {v:?}");
            rule.pinned.push((parts[0].to_owned(), parts[1].to_owned(), parts[2].to_owned()));
        }
    }
    rules
}

/// Every `.rs` file under `crates/` and `engine/`, build output left out.
fn sources() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if p.is_dir() {
                if !matches!(name.as_ref(), "target" | ".git" | "node_modules") && !name.starts_with("target-") {
                    walk(&p, out);
                }
            } else if name.ends_with(".rs") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root().join("crates"), &mut out);
    walk(&root().join("engine"), &mut out);
    out
}

fn rel(p: &Path) -> String {
    p.strip_prefix(root()).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// The markers in a text: (line index, rule id, evidence).
fn markers(text: &str) -> Vec<(usize, String, String)> {
    let m = marker();
    text.lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let rest = line[line.find(&m)? + m.len()..].trim();
            let (id, evidence) = rest.split_once(' ').unwrap_or((rest, ""));
            Some((i, id.to_owned(), evidence.trim().to_owned()))
        })
        .collect()
}

/// FNV-1a 64 of the function's lines, trimmed, with blank and comment lines left out:
/// a reformat or a new comment keeps it, a changed assert does not.
fn fingerprint(lines: &[&str]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for line in lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with("//")) {
        for b in line.bytes().chain(std::iter::once(b'\n')) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// The function `name` in `text`: whether `id`'s marker is in the comments and
/// attributes right above it, and its fingerprint (from the `fn` line to the closing
/// brace at the same indentation).
fn pinned_fn(text: &str, name: &str, id: &str) -> Option<(bool, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| {
        let t = l.trim_start();
        let t = t.strip_prefix("pub ").unwrap_or(t);
        t.strip_prefix("fn ").is_some_and(|r| r.starts_with(name) && r[name.len()..].starts_with(['(', '<']))
    })?;
    let indent = &lines[start][..lines[start].len() - lines[start].trim_start().len()];
    let close = format!("{indent}}}");
    let end = start + lines[start..].iter().position(|l| *l == close)?;
    let m = marker();
    let mut marked = false;
    for l in lines[..start].iter().rev() {
        let t = l.trim_start();
        if !(t.starts_with("//") || t.starts_with("#[")) {
            break;
        }
        if t.find(&m).is_some_and(|at| t[at + m.len()..].split_whitespace().next() == Some(id)) {
            marked = true;
        }
    }
    Some((marked, fingerprint(&lines[start..=end])))
}

fn check_exists(check: &str) -> bool {
    if let Some(n) = check.strip_prefix('o').filter(|n| n.chars().all(|c| c.is_ascii_digit())) {
        return read("docs/handoff/observer-checks.md").lines().any(|l| l.starts_with(&format!("{n}. ")));
    }
    root().join("docs/handoff/observer-checks").join(format!("{check}.md")).is_file()
}

#[test]
fn the_register_and_the_marked_code_agree() {
    let rules = register();
    assert!(!rules.is_empty(), "{REGISTER} lists no rule");
    let mut problems = Vec::new();

    // Every marker names a rule, with its evidence, in a file the rule lists.
    let mut marked_files: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in sources() {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if !text.contains(&marker()) {
            continue;
        }
        let file = rel(&path);
        for (i, id, evidence) in markers(&text) {
            let at = format!("{file}:{}", i + 1);
            let Some(rule) = rules.get(&id) else {
                problems.push(format!("{at}: marker for {id:?}, which {REGISTER} does not list"));
                continue;
            };
            if evidence != rule.evidence {
                problems.push(format!("{at}: {id}'s evidence is {evidence:?} here and {:?} in {REGISTER}; change both together", rule.evidence));
            }
            if !rule.code.contains(&file) && !rule.pinned.iter().any(|(p, _, _)| *p == file) {
                problems.push(format!("{at}: {id} is marked here but {REGISTER} does not list the file under Code or Pinned"));
            }
            marked_files.entry(id).or_default().insert(file.clone());
        }
    }

    let hypothesis_list = read(HYPOTHESIS_LIST);
    for (id, rule) in &rules {
        if rule.evidence.is_empty() {
            problems.push(format!("{REGISTER}: {id} has no Evidence line"));
        }
        if rule.pinned.is_empty() {
            problems.push(format!("{REGISTER}: {id} pins no test"));
        }
        let marked = marked_files.get(id).cloned().unwrap_or_default();
        for file in &rule.code {
            if !marked.contains(file) {
                problems.push(format!("{REGISTER}: {id} lists {file} under Code, which holds no marker for it"));
            }
        }
        for (file, name, want) in &rule.pinned {
            let Ok(text) = std::fs::read_to_string(root().join(file)) else {
                problems.push(format!("{REGISTER}: {id} pins {file}, which does not exist"));
                continue;
            };
            match pinned_fn(&text, name, id) {
                None => problems.push(format!("{REGISTER}: {id} pins {name} in {file}, not found there")),
                Some((marked, got)) => {
                    if !marked {
                        problems.push(format!("{file}: {name} carries no marker for {id} above it"));
                    }
                    if got != *want {
                        problems.push(format!(
                            "{file}: {name} changed (fingerprint {got}, the register has {want}). It pins a contested rule \
                             ({id}): change it only with newer evidence, written into {REGISTER} (Evidence, History) \
                             in the same change, then put {got} on its Pinned line"
                        ));
                    }
                }
            }
        }
        for check in &rule.checks {
            if !check_exists(check) {
                problems.push(format!("{REGISTER}: {id} names check {check}, which does not exist (settled? then update the rule's evidence)"));
            }
        }
        let on_hypothesis = rule.evidence.contains("[hypothesis");
        if on_hypothesis && rule.checks.is_empty() {
            problems.push(format!("{REGISTER}: {id} rests partly on a hypothesis and names no observer check"));
        }
        let listed = hypothesis_list.lines().any(|l| l.starts_with(&format!("- `{id}`")));
        if on_hypothesis != listed {
            problems.push(format!(
                "{HYPOTHESIS_LIST}: {id} {} (its evidence {} [hypothesis])",
                if listed { "is listed but should not be" } else { "is missing" },
                if on_hypothesis { "holds a" } else { "holds no" }
            ));
        }
    }
    assert!(problems.is_empty(), "contested rules (#7902):\n{}", problems.join("\n"));
}

#[test]
fn the_fingerprint_ignores_comments_and_layout() {
    let a = fingerprint(&["fn t() {", "    // why", "    assert!(x);", "", "}"]);
    let b = fingerprint(&["fn t() {", "        assert!(x);", "    // [observed: newer]", "}"]);
    let c = fingerprint(&["fn t() {", "    assert!(!x);", "}"]);
    assert_eq!(a, b);
    assert_ne!(a, c);
}
