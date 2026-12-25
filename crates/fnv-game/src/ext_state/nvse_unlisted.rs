//! What `nvse_unlisted` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use fnv_sim::FormId;

/// What these commands keep for the session.
#[derive(Debug, Default)]
pub struct UnlistedState {
    /// LockEquipment 1's actors (a script's EquipItem and UnequipItem still work, §2.2).
    pub locked_equipment: BTreeSet<FormId>,
    /// SetTeammateUsingAmmo 0's actors (every actor reads 1 until set).
    pub no_ammo: BTreeSet<FormId>,
    /// ToggleDetectionFix, ToggleIgnoreLockedDoors and DisableScriptedActivate's
    /// switches, by reference (kept for the session; no effect is built, §4).
    pub detection_fix: BTreeSet<FormId>,
    pub ignore_locked_doors: BTreeSet<FormId>,
    pub no_scripted_activate: BTreeSet<FormId>,
    /// AttachLight's lights, by reference and lower-case node: the light and the node
    /// the mirror holds it as.
    pub lights: BTreeMap<(FormId, String), (FormId, String)>,
    /// Transient one-shot `RefreshAnimData` requests for the engine's animation consumers
    /// (not saved) [design].
    pub anim_refreshes: BTreeSet<FormId>,
}

impl UnlistedState {
    pub fn queue_anim_refresh(&mut self, actor: FormId) {
        let set = &mut self.anim_refreshes;
        if actor != FormId::PLAYER_REF && !set.contains(&actor) {
            let non_player = set.len().saturating_sub(usize::from(set.contains(&FormId::PLAYER_REF)));
            if non_player >= REFRESH_QUEUE_LIMIT {
                if let Some(evict) = set.iter().copied().find(|&id| id != FormId::PLAYER_REF) {
                    set.remove(&evict);
                }
            }
        }
        set.insert(actor);
    }

    pub fn take_player_anim_refresh(&mut self) -> bool {
        self.anim_refreshes.remove(&FormId::PLAYER_REF)
    }

    pub fn take_npc_anim_refreshes(&mut self) -> BTreeSet<FormId> {
        let player = self.anim_refreshes.remove(&FormId::PLAYER_REF);
        let npcs = std::mem::take(&mut self.anim_refreshes);
        if player {
            self.anim_refreshes.insert(FormId::PLAYER_REF);
        }
        npcs
    }
}

/// Bound on queued non-player `RefreshAnimData` requests when no renderer drains them
/// (mirrors `nvse_vheyes::QUEUE_LIMIT`) [design].
pub const REFRESH_QUEUE_LIMIT: usize = 1024;
