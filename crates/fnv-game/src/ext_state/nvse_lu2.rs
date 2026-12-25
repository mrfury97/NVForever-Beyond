//! What `nvse_lu2` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::HashMap;

/// The map marker flags [documented: xEdit REFR FNAM; GetMapMarkerHidden,
/// GetMapMarkerTravel, SetMapMarkerVisible].
pub const MARKER_VISIBLE: u8 = 1;

pub const MARKER_TRAVEL: u8 = 2;

pub const MARKER_HIDDEN: u8 = 4;

/// This batch's session state (not saved).
#[derive(Debug, Default)]
pub struct State {
    /// SetMapMarkerHidden / Travel / Visible's flags and SetMapMarkerType's types, by
    /// marker reference (`Game::marker_flags`, read by the Pip-Boy's map too).
    pub marker_flags: HashMap<FormId, u8>,
    /// Mask of `MARKER_*` flag bits explicitly set or cleared by a script
    /// (`SetMapMarkerVisible`, `SetMapMarkerTravel`, `SetMapMarkerHidden`), distinct
    /// from the authored `FNAM` bits.
    pub marker_flag_overrides: HashMap<FormId, u8>,
    pub marker_kind: HashMap<FormId, u8>,
    /// SetRadio…'s radio data, by station reference.
    pub radio: HashMap<FormId, fnv_sim::refs::RadioData>,
    /// SetHotkey's health and mod flags of each hotkey's unit (slot 0 is key 1).
    pub hotkey_data: [Option<(f32, u8)>; 8],
}

impl Game<'_> {
    /// A map marker's flags as they stand: a script's, else the record's; `None` for a
    /// reference that is no map marker.
    pub fn marker_flags(&self, r: FormId) -> Option<u8> {
        let m = self.world.placed.get(r).and_then(|p| p.map_marker)?;
        Some(self.other.lutana.lu2.marker_flags.get(&r).copied().unwrap_or(m.flags))
    }

    /// Whether a script explicitly overrode `bit` (`MARKER_VISIBLE`, `MARKER_TRAVEL`, or
    /// `MARKER_HIDDEN`) on map marker `r`: `Some(true)` when set on, `Some(false)` when
    /// cleared, `None` when the bit still comes from the authored `FNAM` record (or `r`
    /// is no map marker).
    pub fn marker_flag_override(&self, r: FormId, bit: u8) -> Option<bool> {
        let mask = self.other.lutana.lu2.marker_flag_overrides.get(&r).copied()?;
        if mask & bit == 0 {
            return None;
        }
        Some(self.marker_flags(r)? & bit != 0)
    }

    /// Clear a script override bit on `r` (used when `ShowMap` re-enables travel after a
    /// prior `SetMapMarkerTravel 0`).
    pub fn clear_marker_flag_override(&mut self, r: FormId, bit: u8) {
        if let Some(mask) = self.other.lutana.lu2.marker_flag_overrides.get_mut(&r) {
            *mask &= !bit;
            if *mask == 0 {
                self.other.lutana.lu2.marker_flag_overrides.remove(&r);
            }
        }
    }

    /// Effective `MARKER_TRAVEL` bit for map marker `r` (`GetMapMarkerTravel`,
    /// `GetMapMarkerVisible`, and Pip-Boy fast-travel):
    /// - Explicit `SetMapMarkerTravel` override wins (`Some(on)`), cleared if a subsequent
    ///   `ShowMap r 1` re-enables travel.
    /// - Otherwise `true` when the player discovered `r` (`found_markers`), `ShowMap r 1`
    ///   or `ShowAllMapMarkers` with travel enabled it on a shown marker, or the authored
    ///   `FNAM` record sets BOTH `MARKER_VISIBLE` and `MARKER_TRAVEL` (`FNAM & 3 == 3`)
    ///   [observed: observer check 252 (#3468, `o31_mapmarker_visible` control + probe
    ///   plugin: authored `FNAM=3` reads Vis=2/Trv=1 while authored `FNAM=2` alone reads
    ///   Vis=0/Trv=0; `ShowMap 1` and discovery set Vis=2/Trv=1) and the 2026-11-22 live
    ///   map-marker probe documented in `docs/spec-notes/ext-lutana.md` §9
    ///   (`SetMapMarkerTravel 1` alone reads Vis=0/Trv=1; `SetMapMarkerTravel 0` on
    ///   `FNAM=3` reads Vis=1/Trv=0)].
    pub fn marker_travel(&self, r: FormId) -> bool {
        let Some(m) = self.world.placed.get(r).and_then(|p| p.map_marker) else {
            return false;
        };
        if let Some(on) = self.marker_flag_override(r, MARKER_TRAVEL) {
            return on;
        }
        if self.player.found_markers.contains(&r) {
            return true;
        }
        if m.flags & (MARKER_VISIBLE | MARKER_TRAVEL) == (MARKER_VISIBLE | MARKER_TRAVEL) {
            return true;
        }
        let flags = self.marker_flags(r).unwrap_or(m.flags);
        let hidden = flags & MARKER_HIDDEN != 0;
        let shown = self.map_marker_shown(r, hidden);
        shown && (self.player.travel_markers.contains(&r) || self.player.all_markers.is_some_and(|a| a.shown && a.travel))
    }
}
