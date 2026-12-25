//! What `nvse_json` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use std::collections::BTreeMap;
use serde_json::Value;

/// The cached files, by lower-case path.
#[derive(Debug, Default)]
pub struct JsonState {
    pub cache: BTreeMap<String, Value>,
}
