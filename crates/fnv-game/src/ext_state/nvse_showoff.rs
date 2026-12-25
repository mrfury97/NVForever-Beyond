//! The state `nvse_showoff` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use fnv_script::vm::XVal;
use fnv_sim::FormId;

#[derive(Debug, Default)]
pub struct ShowOffState {
    /// Batch 5's state: the level-up and pause menu asks, live explosions, the shot
    /// switches (`nvse_showoff5`).
    pub b5: crate::ext_state::nvse_showoff5::State,
    /// The item a ShowOff:OnAdd handler is running for (GetAddedItemRefShowOff).
    pub added: Option<FormId>,
    /// The damage of the explosion a ShowOff:OnExplosionHit handler is running for.
    pub explosion_damage: Option<f64>,
    /// SetOnAuxTimerStopHandler's handlers: (the function, the timer's name lower case,
    /// its owner).
    pub timer_stops: Vec<(XVal, String, FormId)>,
    /// SetOnAuxTimerStartHandler's and SetOnAuxTimerUpdateHandler's handlers, as
    /// `timer_stops` (`nvse_showoff3`).
    pub timer_starts: Vec<(XVal, String, FormId)>,
    pub timer_updates: Vec<(XVal, String, FormId)>,
    /// Start, stop, and update handlers set or removed this frame, applied at the next
    /// frame's aux timer update: (kind, set, the function, the name lower case, the owner)
    /// (`nvse_showoff`, `nvse_showoff3`).
    pub pending_handlers: Vec<(AuxTimerHandlerKind, bool, XVal, String, FormId)>,
    /// Each running aux timer's countdown and flags as AuxTimerStart gave them, by owner
    /// and name lower case (AuxTimerTimeToCountdown; the update flag 256).
    pub countdowns: std::collections::HashMap<(FormId, String), (f64, u32)>,
    /// The game time of the last aux timer update (`Game::aux_timer_updates`).
    pub last_update: Option<f64>,
    /// The seeded randomizer's seeds, by the calling plugin lower case.
    pub seeds: std::collections::HashMap<String, crate::ext_state::nvse_showoff3::Seeded>,
    /// SetAllyTemp's and SetEnemyTemp's reactions: (faction, other) to 0 neutral, 1 enemy,
    /// 2 ally, 3 friend (`functions::actor::reaction`).
    pub temp_reactions: std::collections::HashMap<(FormId, FormId), i64>,
    /// SetRadiationExtraData's levels, by reference (`Game::radiation_markers_in`),
    /// carried across same-run loads in `Game::Session`.
    pub radiation: std::collections::HashMap<FormId, f32>,
    /// The plugin (lower case) that started each aux timer, by owner and name
    /// (ClearShowoffSavedData, `nvse_showoff4`).
    pub timer_mods: std::collections::HashMap<(FormId, String), String>,
    /// SetShowOffOnCornerMessageEventHandler's functions, and the corner messages queued
    /// since the last frame for them: (text, icon path, seconds) (`nvse_showoff4`).
    pub corner_handlers: Vec<XVal>,
    pub corner_pending: Vec<(String, String, f64)>,
    /// SetItemHotkeyIconPath's paths, by item base.
    pub hotkey_icons: std::collections::HashMap<FormId, String>,
    /// FreezeAmmoRegen: no regenerating weapon gains rounds (`fnv_combat::attack::Cycle`).
    pub ammo_regen_frozen: bool,
    /// SetOwnershipTemp's targets (a reference or a cell) and the owner each had before:
    /// a save writes that one (`Game::snapshot`); SetOwnership or SetCellOwnership on the
    /// target drops the entry [documented: SetOwnershipTemp, session persistent].
    pub temp_owners: std::collections::HashMap<FormId, Option<FormId>>,
    /// Re-entrancy guard while `ShowOff:OnPreActivateInventoryItem[Alt]` handlers run,
    /// so a handler calling `EquipItem` / `UseAidItem` does not recurse infinitely [design].
    pub in_pre_activate_item: bool,
    /// Actors whose draw-start `ShowOff:OnWeaponUnholster` has already fired while
    /// `weapon_out` is still `false`, preventing duplicate firing when draw finishes.
    /// Value is `None` while the draw is active (`AnimAction::Equip` or scripted
    /// `SetWeaponOut 1` pending in `weapon_due`), or `Some(frame)` if `Equip` ended
    /// before `weapon_out` became `true` so same-frame completion still deduplicates
    /// while a later-frame cancelled draw clears cleanly [design].
    pub unholster_pending: std::collections::HashMap<FormId, Option<u64>>,
    /// `(frame, [(actor, weapon)])` already dispatched to `ShowOff:OnFireWeapon` this
    /// frame, deduplicating `weapon_fired` -> `projectile_fired` and multi-pellet bursts
    /// [observed: Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, ShowOffNVSE Plugin 184,
    /// 2026-11-23, GSDocMitchellHouse (0x00103DF9), 10 official base masters, probe
    /// `w1_3632_onfireweapon_and_forcejam` in #3679 (`Player.FireWeapon` on 7-pellet
    /// Caravan Shotgun `0x000CD53A` invokes callback once)].
    pub fired_this_frame: (u64, Vec<(FormId, FormId)>),
    /// Actors asked by `ForceWeaponJamAnim` / `ForceJamAnim` to play their weapon's jam
    /// animation (`Game::take_force_jam_requests`, consumed by `nvf_play::combat::fire`).
    pub force_jam_requests: Vec<FormId>,
}

/// Which ShowOff aux timer handler list a deferred registration/removal targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuxTimerHandlerKind {
    Start,
    Stop,
    Update,
}

pub const ON_PRE_ACTIVATE_INVENTORY_ITEM_ALT: &str = "showoff:onpreactivateinventoryitemalt";
