//! What `nvse_jip4` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use fnv_sim::FormId;
use std::collections::HashMap;

/// This file's session state (not saved).
#[derive(Debug, Default)]
pub struct Jip4State {
    /// SetQuestFlag's changes to the record flags of a quest (IDs 2–4 and 7), as the
    /// whole flag byte.
    pub quest_flags: HashMap<FormId, u8>,
    /// Explicit `SetQuestFlag q 5 on` session overrides so clearing flag 5 (`0`) overrides
    /// the Pip-Boy-shown fallback [observed: `w6d2_26_quest_flag_5_clear_and_all_bits`].
    pub quest_flag5: HashMap<FormId, bool>,
    /// Invalidates placed-light and light-backed emittance consumers. Values remain
    /// in canonical field_overrides (light-session-consumers.md).
    pub light_revision: u64,
}
