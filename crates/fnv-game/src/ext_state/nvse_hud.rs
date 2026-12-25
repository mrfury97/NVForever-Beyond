//! The state `nvse_hud` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub struct HudState {
    /// JohnnyGuitar's HUD visibility override.
    pub visibility: u32,
    /// Corner messages waiting, the one shown included, and when the shown one ends.
    pub corner_queue: usize,
    pub corner_until: f64,
    /// True once the engine's corner-message queue (`nvf_play::corner_messages`) syncs
    /// its live count here [design]: `hud_tick` then leaves expiry to the engine instead
    /// of advancing the headless [`CORNER_SECONDS`] timer.
    pub corner_queue_synced: bool,
    /// `ClearMessageQueue` calls so far [design].
    pub corner_clears: u64,
    /// Latched by `ClearMessageQueue` until `nvf-play` clears its live corner-message
    /// queue (`take_corner_clear`) [design].
    pub corner_clear_pending: bool,
    /// Event-log watermark (`Game::events.len()`) recorded at the latest
    /// `ClearMessageQueue` call so same-frame notifications emitted before it are
    /// dropped while messages queued after it still show [design].
    pub corner_clear_event_index: Option<usize>,
    /// Actors SetWeaponOut 1 holds drawn: a HolsterWeapon puts the weapon away and it
    /// comes out again [observed: controls1, after SetWeaponOut 1 and HolsterWeapon the
    /// player reads 0 for 10 frames and 1 from 15 to 120; SetWeaponOut 0 puts it away
    /// for good; hypothesis: that the drawn hold is what brings it back].
    pub forced_out: BTreeSet<FormId>,
    /// IsWeaponOut changes due: actor -> (out, the frame, whether to ask the engine then).
    pub weapon_due: BTreeMap<FormId, (bool, u64, bool)>,
    /// Draws (true) and holsters for the engine to take.
    pub weapon_asks: Vec<(FormId, bool)>,
}

/// Seconds a corner message stays [hypothesis: the queue's pace is not measured].
pub const CORNER_SECONDS: f64 = 2.0;

impl Default for HudState {
    fn default() -> Self {
        HudState {
            visibility: HUD_ALL,
            corner_queue: 0,
            corner_until: 0.0,
            corner_queue_synced: false,
            corner_clears: 0,
            corner_clear_pending: false,
            corner_clear_event_index: None,
            forced_out: BTreeSet::new(),
            weapon_due: BTreeMap::new(),
            weapon_asks: Vec::new(),
        }
    }
}

impl HudState {
    /// Sync the live corner-message count (showing + waiting) from the engine's
    /// corner-message queue (`nvf_play::corner_messages`) [design].
    pub fn sync_corner_queue(&mut self, count: usize) {
        self.corner_queue = count;
        self.corner_queue_synced = true;
    }

    /// Consume the live-HUD clear latch set by `ClearMessageQueue` without discarding
    /// [`HudState::corner_clear_event_index`] (which `nvf_play::script` consumes when it
    /// drains `Game::events`) [design].
    pub fn take_corner_clear(&mut self) -> bool {
        std::mem::take(&mut self.corner_clear_pending)
    }

    /// Consume the `Game::events` watermark recorded at the latest `ClearMessageQueue`
    /// call when draining `Game::events` (`nvf_play::script`) [design].
    pub fn take_corner_clear_event_index(&mut self) -> Option<usize> {
        self.corner_clear_event_index.take()
    }
}

/// Every HUD visibility flag, bits 0-16 [documented: GetHUDVisibilityOverride's flag
/// list; observed: hud1 reads 131071].
pub const HUD_ALL: u32 = 0x1FFFF;
