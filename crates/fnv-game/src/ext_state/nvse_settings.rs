//! The state `nvse_settings` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use std::collections::HashMap;

/// The INI settings, by lower-case "name:category", read on first use.
#[derive(Debug, Default, Clone)]
pub struct IniState {
    pub values: Option<HashMap<String, String>>,
}

impl IniState {
    /// The files are read again on the next use, so the session's changes go
    /// (con_RefreshINI).
    pub fn reload(&mut self) {
        self.values = None;
    }

    pub fn values(&mut self, texts: &[String]) -> &mut HashMap<String, String> {
        self.values.get_or_insert_with(|| {
            let mut m = HashMap::new();
            for t in texts {
                parse(t, &mut m);
            }
            m
        })
    }
}

/// Every `key=value` of INI text under its section, as lower-case "key:section".
pub fn parse(text: &str, into: &mut HashMap<String, String>) {
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            section = rest.trim_end_matches(']').trim().to_ascii_lowercase();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            into.insert(format!("{}:{section}", k.trim().to_ascii_lowercase()), v.trim().to_string());
        }
    }
}
