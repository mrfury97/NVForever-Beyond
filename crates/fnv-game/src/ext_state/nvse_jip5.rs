//! What `nvse_jip5` and the rules share, apart from the functions that work on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use serde_json::Value as Json;

impl Game<'_> {
    /// The BPND of a body-part data's part of type `part` (0 torso … 14 weapon), the
    /// record's field as decoded [documented: the part type IDs; the layout: xEdit BPTD].
    pub fn body_part(&self, bptd: FormId, part: i64) -> Option<&Json> {
        self.data.record_fields.get(&bptd)?.iter().filter(|(s, _)| s == b"BPND").map(|(_, v)| v).find(|v| v.get("part_type").and_then(Json::as_i64) == Some(part))
    }
}
