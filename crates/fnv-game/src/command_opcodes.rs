//! The commands' opcodes by name and the names by opcode (`schemas/script/command_opcodes.json`),
//! for the conditions, the script host and xNVSE's GetCommandOpcode (#9648).

use std::collections::HashMap;
use std::sync::OnceLock;

/// Every command's opcode by lower-case name or alias, as GetCommandOpcode gave them in
/// the original game [observed: schemas/script/command_opcodes.json, xNVSE 6.4.9, JIP LN
/// 57.30, JohnnyGuitar 528; it agrees with all 455 vanilla opcodes the catalogue holds].
pub fn opcodes() -> &'static HashMap<String, u32> {
    static TABLE: OnceLock<HashMap<String, u32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let doc: serde_json::Value =
            serde_json::from_str(include_str!("../../../schemas/script/command_opcodes.json")).unwrap_or_default();
        doc["opcodes"]
            .as_object()
            .map(|m| m.iter().filter_map(|(k, v)| Some((k.to_ascii_lowercase(), u32::try_from(v.as_u64()?).ok()?))).collect())
            .unwrap_or_default()
    })
}

/// Every name and alias the opcode table gives `code`, as spelled there.
pub fn opcode_names(code: u32) -> Vec<String> {
    static TABLE: OnceLock<HashMap<u32, Vec<String>>> = OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let doc: serde_json::Value =
            serde_json::from_str(include_str!("../../../schemas/script/command_opcodes.json")).unwrap_or_default();
        let mut by: HashMap<u32, Vec<String>> = HashMap::new();
        if let Some(m) = doc["opcodes"].as_object() {
            for (k, v) in m {
                if let Some(c) = v.as_u64().and_then(|c| u32::try_from(c).ok()) {
                    by.entry(c).or_default().push(k.clone());
                }
            }
        }
        by
    });
    t.get(&code).cloned().unwrap_or_default()
}

/// A command's opcode by name or alias, any case.
pub fn opcode_of(name: &str) -> Option<u32> {
    opcodes().get(&name.to_ascii_lowercase()).copied()
}
