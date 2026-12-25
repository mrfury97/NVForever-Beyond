//! Clean-room loader for ppNVSE / VanillaPlugins+ Devkit text files (`Data/Devkit/`).
//!
//! Reads plain-text `.trait`, `.kit`, and `.txt` files under `Data/Devkit/` (including
//! `Data/Devkit/Pre-Processor/` and recursive subdirectories such as `Data/Devkit/Mods/<Mod>/`
//! `[design]`) to populate [`PpState`] with extended item-mod slots, compatible slot mods,
//! and form traits (see `docs/spec-notes/ext-pp.md` §6 for the per-element
//! `[documented]`/`[hypothesis]`/`[design]` breakdown; no plugin DLL, PDB, or third-party
//! C++ source was consulted).
//!
//! Akimbo sets are not parsed here until a documented source for akimbo set syntax is
//! found (`docs/spec-notes/ext-pp.md` §7).
//!
//! When no `Data/Devkit/` directory or matching files exist, this loader is a no-op and
//! leaves unmodded vanilla state completely unchanged.

use fnv_game::data::GameData;
use crate::nvse_pp::{PpState, SlotModEntry};
use fnv_script::vm::XVal;
use fnv_sim::FormId;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Data-relative root folder for ppNVSE Devkit text files (see `docs/spec-notes/ext-pp.md` §6).
pub const DEVKIT_DIR: &str = "Devkit";

/// File extensions recognized under `Data/Devkit/` (see `docs/spec-notes/ext-pp.md` §6).
pub const DEVKIT_EXTENSIONS: [&str; 3] = [".trait", ".kit", ".txt"];

fn has_devkit_ext(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    DEVKIT_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

fn is_trait_ext(rel: &str) -> bool {
    rel.to_ascii_lowercase().ends_with(".trait")
}

/// Strip a leading UTF-8 BOM if present.
fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}')
        .or_else(|| text.strip_prefix("\u{ef}\u{bb}\u{bf}"))
        .unwrap_or(text)
}

/// Load all Devkit text files from the active `mod_files` read roots (loose disk + host VFS).
/// Returns the number of files loaded. No-op when `Data/Devkit/` is absent or empty.
pub fn load_devkit_from_data(data: &GameData, pp: &mut PpState) -> usize {
    let mut rels: Vec<String> = fnv_game::mod_files::files_under(DEVKIT_DIR)
        .into_iter()
        .filter(|rel| has_devkit_ext(rel))
        .collect();
    if rels.is_empty() {
        return 0;
    }
    // Load Pre-Processor `.trait` declarations before `.kit`/`.txt` mod files [design].
    rels.sort_by(|a, b| {
        is_trait_ext(b)
            .cmp(&is_trait_ext(a))
            .then_with(|| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()))
    });
    let mut loaded = 0usize;
    for rel in rels {
        let full = format!("{DEVKIT_DIR}\\{rel}");
        if let Some(bytes) = fnv_game::mod_files::read_data_file(&full) {
            let text = String::from_utf8_lossy(&bytes);
            parse_devkit_text(&text, is_trait_ext(&rel), data, pp);
            loaded += 1;
        }
    }
    loaded
}

/// Load all Devkit text files under `<root>/Devkit/` across explicit data roots
/// (earlier root wins on case-insensitive relative path collision). Returns the number
/// of files loaded.
pub fn load_devkit_from_roots(roots: &[PathBuf], data: &GameData, pp: &mut PpState) -> usize {
    let mut seen: HashSet<String> = HashSet::new();
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for root in roots {
        let Some(devkit_dir) = find_dir_ci(root, DEVKIT_DIR) else { continue };
        collect_devkit_files(&devkit_dir, "", &mut seen, &mut found);
    }
    if found.is_empty() {
        return 0;
    }
    found.sort_by(|(a, _), (b, _)| {
        is_trait_ext(b)
            .cmp(&is_trait_ext(a))
            .then_with(|| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()))
    });
    let mut loaded = 0usize;
    for (rel, path) in found {
        if let Ok(bytes) = std::fs::read(&path) {
            let text = String::from_utf8_lossy(&bytes);
            parse_devkit_text(&text, is_trait_ext(&rel), data, pp);
            loaded += 1;
        }
    }
    loaded
}

fn find_dir_ci(base: &Path, name: &str) -> Option<PathBuf> {
    let direct = base.join(name);
    if direct.is_dir() {
        return Some(direct);
    }
    std::fs::read_dir(base)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)))
}

fn collect_devkit_files(dir: &Path, prefix: &str, seen: &mut HashSet<String>, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name().to_string_lossy().to_ascii_lowercase());
    for e in entries {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let rel = if prefix.is_empty() { name } else { format!("{prefix}\\{name}") };
        if path.is_dir() {
            collect_devkit_files(&path, &rel, seen, out);
        } else if path.is_file() && has_devkit_ext(&rel) && seen.insert(rel.to_ascii_lowercase()) {
            out.push((rel, path));
        }
    }
}

/// Strip line comments (`//` [documented: GECK Wiki `Devkit`]; `;` and `#` [design])
/// outside double quotes.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_quotes = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => in_quotes = !in_quotes,
            b';' | b'#' if !in_quotes => return line[..i].trim(),
            b'/' if !in_quotes && i + 1 < bytes.len() && bytes[i + 1] == b'/' => return line[..i].trim(),
            _ => {}
        }
        i += 1;
    }
    line.trim()
}

/// Split a Devkit value list into tokens (whitespace and comma splitting [design]),
/// keeping quoted `"..."` strings intact.
fn tokenize_values(raw: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut chars = raw.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() || ch == ',' {
            chars.next();
            continue;
        }
        if ch == '"' {
            chars.next();
            let mut s = String::new();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                s.push(c);
            }
            out.push((s, true));
        } else {
            let mut s = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == ',' || c == '{' || c == '}' {
                    break;
                }
                s.push(c);
                chars.next();
            }
            if !s.is_empty() {
                out.push((s, false));
            }
        }
    }
    out
}

/// Resolve an EditorID ([documented: GECK Wiki `Kit::Link`]) or `0x`-prefixed hex FormID
/// ([design]) against loaded `GameData`.
fn resolve_form(data: &GameData, token: &str) -> Option<FormId> {
    let t = token.trim().trim_matches('"');
    if t.is_empty() {
        return None;
    }
    if let Some(fid) = data.by_edid(t) {
        return Some(fid);
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        if let Ok(id) = u32::from_str_radix(hex, 16) {
            let fid = FormId(id);
            if data.sig(fid).is_some() {
                return Some(fid);
            }
        }
    }
    None
}

fn parse_trait_val(token: &str, quoted: bool, data: &GameData) -> XVal {
    if quoted {
        return XVal::Str(token.to_string());
    }
    if let Ok(n) = token.parse::<f64>() {
        if n.is_finite() {
            return XVal::Num(n);
        }
    }
    if let Some(fid) = resolve_form(data, token) {
        return XVal::Ref(fid.0);
    }
    XVal::Str(token.to_string())
}

/// Split a Devkit text into logical statements where `{` and `}` are isolated tokens.
fn split_statements(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in strip_bom(text).lines() {
        let line = strip_comment(raw_line);
        if line.is_empty() {
            continue;
        }
        let mut cur = String::new();
        let mut in_quotes = false;
        for ch in line.chars() {
            match ch {
                '"' => {
                    in_quotes = !in_quotes;
                    cur.push(ch);
                }
                '{' | '}' if !in_quotes => {
                    let trimmed = cur.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                    cur.clear();
                    out.push(ch.to_string());
                }
                _ => cur.push(ch),
            }
        }
        let trimmed = cur.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    out
}

#[derive(Debug, Clone)]
enum Scope {
    Link {
        form: Option<FormId>,
    },
    Slot {
        form: Option<FormId>,
        slot_lower: String,
        slot_display: String,
    },
    AddMod {
        form: Option<FormId>,
        slot_lower: String,
        slot_display: String,
        item_mod: Option<FormId>,
    },
    Other,
}

/// Parse one Devkit text document into [`PpState`].
pub fn parse_devkit_text(text: &str, is_trait_file: bool, data: &GameData, pp: &mut PpState) {
    let stmts = split_statements(text);
    let mut stack: Vec<Scope> = Vec::new();
    let mut pending: Option<Scope> = None;

    for stmt in stmts {
        if stmt == "{" {
            let scope = pending.take().unwrap_or(Scope::Other);
            stack.push(scope);
            continue;
        }
        if stmt == "}" {
            pending = None;
            stack.pop();
            continue;
        }
        // Any unbraced pending scope is complete on the next statement.
        pending = None;

        let Some((raw_key, raw_val)) = stmt.split_once(':') else { continue };
        let key = raw_key.trim();
        let key_lower = key.to_ascii_lowercase();
        let val = raw_val.trim();
        if key.is_empty() {
            continue;
        }

        // Pre-processor `.trait` file at top level: `Type: 40`, `TestPair: int int`.
        if is_trait_file && stack.is_empty() {
            if key_lower != "type" {
                let types: Vec<String> = tokenize_values(val).into_iter().map(|(t, _)| t.to_ascii_lowercase()).collect();
                pp.trait_schemas.insert(key_lower, types);
            }
            continue;
        }

        match stack.last_mut() {
            None => {
                if key_lower == "link" {
                    let form = tokenize_values(val).first().and_then(|(t, _)| resolve_form(data, t));
                    pending = Some(Scope::Link { form });
                }
            }
            Some(Scope::Link { form }) => {
                let target_form = *form;
                match key_lower.as_str() {
                    "slot" => {
                        if let Some((slot_name, _)) = tokenize_values(val).into_iter().next() {
                            let lower = slot_name.trim().to_ascii_lowercase();
                            if !lower.is_empty() {
                                pp.slots.insert(lower.clone());
                                if let Some(f) = target_form {
                                    pp.slot_mods.entry(f).or_default().entry(lower.clone()).or_insert_with(|| (slot_name.clone(), Vec::new()));
                                }
                                pending = Some(Scope::Slot { form: target_form, slot_lower: lower, slot_display: slot_name });
                            }
                        }
                    }
                    _ => {
                        if let Some(f) = target_form {
                            let vals: Vec<XVal> = tokenize_values(val).into_iter().map(|(t, q)| parse_trait_val(&t, q, data)).collect();
                            pp.traits.insert((f, key_lower), vals);
                        }
                    }
                }
            }
            Some(Scope::Slot { form, slot_lower, slot_display }) => {
                if key_lower == "add" {
                    let item_mod = tokenize_values(val).first().and_then(|(t, _)| resolve_form(data, t));
                    if let (Some(f), Some(m)) = (*form, item_mod) {
                        let entry = pp
                            .slot_mods
                            .entry(f)
                            .or_default()
                            .entry(slot_lower.clone())
                            .or_insert_with(|| (slot_display.clone(), Vec::new()));
                        if !entry.1.iter().any(|e| e.item_mod == m) {
                            entry.1.push(SlotModEntry { item_mod: m, attached_model: None });
                        }
                    }
                    pending = Some(Scope::AddMod {
                        form: *form,
                        slot_lower: slot_lower.clone(),
                        slot_display: slot_display.clone(),
                        item_mod,
                    });
                }
            }
            Some(Scope::AddMod { form, slot_lower, slot_display, item_mod }) => {
                if key_lower == "attachedmodel" {
                    if let (Some(f), Some(m), Some((path, _))) = (*form, *item_mod, tokenize_values(val).into_iter().next()) {
                        let entry = pp
                            .slot_mods
                            .entry(f)
                            .or_default()
                            .entry(slot_lower.clone())
                            .or_insert_with(|| (slot_display.clone(), Vec::new()));
                        if let Some(slot_mod) = entry.1.iter_mut().find(|e| e.item_mod == m) {
                            slot_mod.attached_model = Some(path);
                        }
                    }
                }
            }
            Some(Scope::Other) => {}
        }
    }
}
