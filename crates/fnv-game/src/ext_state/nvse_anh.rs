//! What `nvse_anh` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;

/// SetZoneOwner's and session SetZoneFlag (`nvse_lutana`) changes to a zone
/// (`min_level` and `match_pc_below_min` live on `fnv_sim::World` / `WorldSession`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ZoneChange {
    pub owner: Option<FormId>,
    pub never_resets: Option<bool>,
    /// Mask of overridden ECZN DATA flag bits outside bits 0..=1 (`extra_flag_bits` holds values).
    pub extra_flag_mask: u8,
    pub extra_flag_bits: u8,
}

impl Game<'_> {
    /// An encounter zone's record (ECZN DATA) with saved `SetZoneRespawns`
    /// (`World::zone_respawns_override`) and session `SetZoneMinLevel`,
    /// `SetZoneOwner`, and `SetZoneFlag` (`nvse_lutana`) changes.
    pub fn zone(&self, z: FormId) -> Option<fnv_sim::forms::ZoneDef> {
        let mut d = self.world.effective_zone_def(z)?;
        if let Some(respawns) = self.world.zone_respawns_override(z) {
            d.never_resets = !respawns;
        }
        if let Some(c) = self.other.zone_changes.get(&z) {
            if let Some(o) = c.owner {
                d.owner = (o.0 != 0).then_some(o);
            }
            d.never_resets = c.never_resets.unwrap_or(d.never_resets);
        }
        Some(d)
    }
}
