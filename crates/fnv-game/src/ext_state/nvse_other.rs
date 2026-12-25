//! The state `nvse_other` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::{BTreeMap, HashMap, HashSet};

/// What these functions keep for the session (none of it is saved: DisablePlayerControlsAlt
/// "changes are NOT savebaked" [documented]; the rest [hypothesis]).
#[derive(Debug, Default)]
pub struct OtherState {
    pub drivables: crate::drivables::DrivablesState,
    pub ccc: crate::ext_state::nvse_jip_ccc::CccState,
    /// Bounded SetMaxAniso request; last call wins until the renderer consumes it. Not saved.
    pub texture_filter_level: Option<u16>,
    /// Reload/jam transitions captured at `Game::set_anim_state` for Code Mods 0.2 Phase 2B. Not saved.
    pub codemod_reload_events: Vec<(FormId, FormId, bool)>,
    /// The immutable placed-door graph, built lazily; run-time lock state is read
    /// for every route. Not persisted or rebuilt on each minimap callback.
    pub objective_doors: Option<crate::quest_targets::DoorGraph>,
    /// The ways found through it, as long as they hold. Not saved.
    pub objective_routes: crate::quest_targets::DoorRoutes,
    /// Last objective index returned by GetCurrentObjective (0 initially, retained after
    /// completion or ClearActiveQuest until another active quest has an open objective)
    /// [observed: 2026-11-25, FNV 1.4.0.525 + JIP LN 57.30, w6d9p2_05_getcurrentobjective_details].
    pub last_current_objective: i32,
    /// The plugin and the script whose code made the extender call now running
    /// (`Exec::ext_call`); "" and `None` for the console, a query or a runtime script.
    pub plugin: String,
    /// Whether the currently executing unit is a runtime caller with no load-order plugin
    /// of its own (`crate::game::is_runtime_caller`).
    pub runtime_caller: bool,
    pub script: Option<FormId>,
    /// DisablePlayerControlsAlt's locks, by the plugin that set them [documented: "stored
    /// on a per-mod basis"], in the order of `Player::controls_disabled`.
    pub alt_locks: BTreeMap<String, [bool; 7]>,
    /// SetEditorID's names.
    pub edids: HashMap<FormId, String>,
    /// SetNthDefaultForm's changes, by place in the DOBJ list.
    pub defaults: HashMap<usize, FormId>,
    /// SetDoorTeleport's destinations: (door, position, z rotation in radians).
    pub doors: HashMap<FormId, (FormId, [f32; 3], f32)>,
    /// RemoveScript's and SetScript's changes: a base form's script, `None` when taken
    /// away [observed: nvse-fifth, Doc's reference has no script after RemoveScript].
    pub scripts: HashMap<FormId, Option<FormId>>,
    /// The hotkeys 1–8 (SetHotkeyItem).
    pub hotkeys: [Option<FormId>; 8],
    /// Keys SetIsControl made custom controls.
    pub custom_controls: HashSet<u16>,
    /// SetNthFactionRankNameEx's titles: (faction, rank, female).
    pub ranks: HashMap<(FormId, usize, bool), String>,
    /// SetIsPowerArmor's changes.
    pub power_armor: HashMap<FormId, bool>,
    /// SetConsoleEcho's state; off at the start [observed: nvse-fifth, GetConsoleEcho 0].
    pub echo: bool,
    /// SetPlayerCurrentAmmoRounds, for the engine's combat to take.
    pub set_magazine: Option<u32>,
    /// The sold item's inventory reference while an `OnSell` handler runs (`Game::sold`).
    pub sold_item: Option<FormId>,
    /// One-shot `EndVATScam` exit request for the engine (`Game::take_end_vats_cam_request`).
    pub end_vats_cam_requested: bool,
    /// AddPackageAt's, RemovePackageAt's and RemoveAllPackages' package lists, by actor
    /// base form (`Game::package_list`).
    pub package_lists: HashMap<FormId, Vec<FormId>>,
    /// SetFlagsLow/High's record flags.
    pub flags: HashMap<FormId, u32>,
    /// Explicit `SetPersistent` session overrides (separate from `flags` so unrelated
    /// `SetReferenceFlag` / `SetFlagsLow` writes do not clear persistent-group refs whose
    /// static record lacks bit `0x400`) [design]. Not saved, like `flags`: a load reads
    /// the authored persistence again [observed: o46e2_setpersistent_reload_7902].
    pub persistent_overrides: HashMap<FormId, bool>,
    /// SetActorBaseFlagsLow/High's 32-bit ACBS flags, by actor base form.
    pub acbs_flags: HashMap<FormId, u32>,
    /// Con_SCOF's file name (nothing is written).
    pub scof: Option<String>,
    /// AddAnimation's and DelAnimation's lists, by actor base.
    pub animations: HashMap<FormId, Vec<String>>,
    /// SetLeveledListFlags' raw flags of item lists (the list keeps three bits).
    pub lev_flags: HashMap<FormId, u8>,
    /// Edited actor lists (LVLN, LVLC) (`Game::lev_list`).
    pub lev_actors: HashMap<FormId, crate::ext_state::nvse_leveled::LevList>,
    /// Generic*Form's changed lists, by (list code, form) (`Game::generic_list`).
    pub generic: HashMap<(i64, FormId), Vec<FormId>>,
    /// The keys of the session's cached actor-effect lists (`jip8.actor_effects`,
    /// `generic` code 6) by the source they resolve to (`Game::note_splo_key`), so that
    /// `Game::record_base_spell` visits the matching lists only.
    pub splo_keys: crate::abilities::SploKeys,
    /// SetOwningFactionRequiredRank's ranks, by reference (over the record's XRNK), read
    /// through `Game::owner_rank` / `Game::ownership_in` and carried across same-run loads
    /// in `Game::Session`.
    pub owner_ranks: HashMap<FormId, i32>,
    /// SetZoneOwner's and session SetZoneFlag bit-1 changes, by encounter zone (`nvse_anh`).
    /// Carried across same-run loads in `Game::Session`.
    pub zone_changes: HashMap<FormId, crate::ext_state::nvse_anh::ZoneChange>,
    /// SetShowOffDebugMode's switch (nothing more is printed).
    pub showoff_debug: bool,
    /// LandTextureAddGrass's and LandTextureRemoveGrass's grass lists (`nvse_jip5`).
    pub ltex_grasses: HashMap<FormId, Vec<FormId>>,
    /// Lutana batch 1's record changes (`nvse_lutana`).
    pub lutana: crate::ext_state::nvse_lutana::LutanaState,
    /// SetCasinoChip's chips, by casino (`nvse_jg3`, read through `crate::casino::chip`).
    pub casino_chips: HashMap<FormId, FormId>,
    /// The Set…TerminalMenuItem… changes, by terminal and item (`nvse_jg3`, read through
    /// `crate::terminal::item`).
    pub terminal_items: HashMap<(FormId, usize), crate::terminal::ItemEdit>,
    /// The idle markers' and regions' weather blocks a script changed, whole copies of
    /// the record's (`nvse_jg4`, read through `nvse_jg4::idle_marker` and
    /// `nvse_jg4::region_weathers`).
    pub idle_markers: HashMap<FormId, crate::package::IdleCollection>,
    /// SetIdleMarkerTraitNumeric's flags, the whole byte as set (the collection keeps
    /// only the two bits it plays by; `nvse_jg4`).
    pub idle_marker_flags: HashMap<FormId, u8>,
    pub region_weathers: HashMap<FormId, crate::data::RegionWeathers>,
    /// ITR NVSE's state (`nvse_itr1`).
    pub itr: crate::ext_state::nvse_itr1::ItrState,
    /// ITR NVSE's batch-2 state (`nvse_itr2`).
    pub itr2: crate::ext_state::nvse_itr2::Itr2State,
    /// JIP batch 6's changes: destruction data, creature models, messages (`nvse_jip6`).
    pub jip6: crate::ext_state::nvse_jip6::Jip6State,
    /// JIP batch 7's lists and settings: ammo effects, climate weathers, armour (`nvse_jip7`).
    pub jip7: crate::ext_state::nvse_jip7::Jip7State,
    /// JIP batch 8's changes: actor effects, base effects, water effects, excluded combat
    /// actions (`nvse_jip8`).
    pub jip8: crate::ext_state::nvse_jip8::Jip8State,
    /// JIP batch 9's switches and what the engine tells: the HUD cursor, volumes, fonts,
    /// colours, immortal mode, disabled interaction types (`nvse_jip9`).
    pub jip9: crate::ext_state::nvse_jip9::Jip9State,
    /// JIP batch 10's objectives, added variables, disabled scripts, extra data, map
    /// markers (`nvse_jip10`).
    pub jip10: crate::ext_state::nvse_jip10::Jip10State,
    /// JIP batch 14's effects, primitives, models, VATS, fuses and frequencies (`nvse_jip14`).
    pub jip14: crate::ext_state::nvse_jip14::Jip14State,
    /// The unlisted JIP commands' locks, switches and lights (`nvse_unlisted`).
    pub unlisted: crate::ext_state::nvse_unlisted::UnlistedState,
    /// The New Game flag of the unlisted commands' batch 1 (`nvse_unlisted2`).
    pub unlisted2: crate::ext_state::nvse_unlisted2::Unlisted2State,
    /// SUP's cached JSON files (`nvse_json`).
    pub json: crate::ext_state::nvse_json::JsonState,
    /// JIP batch 11's actor overrides and engine requests (`nvse_jip11`).
    pub jip11: crate::ext_state::nvse_jip11::Jip11State,
    /// JIP batch 13's physics view, requests and follows (`nvse_jip13`).
    pub jip13: crate::ext_state::nvse_jip13::Jip13State,
    /// JIP batch 12's sky, world, barter and menu state (`nvse_jip12`).
    pub jip12: crate::ext_state::nvse_jip12::Jip12State,
    /// JohnnyGuitar batch 5's record changes (`nvse_jg5`).
    pub jg5: crate::ext_state::nvse_jg5::Jg5State,
    /// JohnnyGuitar batch 6's state (`nvse_jg6`).
    pub jg6: crate::ext_state::nvse_jg6::Jg6State,
    /// JohnnyGuitar batch 7's switches, settings and queued texts (`nvse_jg7`).
    pub jg7: crate::ext_state::nvse_jg7::Jg7State,
    /// JohnnyGuitar batch 8's handlers, custom map marker and radio tuning (`nvse_jg8`).
    pub jg8: crate::ext_state::nvse_jg8::Jg8State,
    /// JohnnyGuitar batch 9's sounds from files and scripted holotapes (`nvse_jg9`).
    pub jg9: crate::ext_state::nvse_jg9::Jg9State,
    /// JohnnyGuitar batch 10's requests and switches for the engine (`nvse_jg10`).
    pub jg10: crate::ext_state::nvse_jg10::Jg10State,
}

impl Game<'_> {
    /// A base form's script, RemoveScript's and SetScript's changes first.
    pub fn base_script(&self, base: FormId) -> Option<FormId> {
        match self.other.scripts.get(&base) {
            Some(s) => (*s).filter(|&id| self.data.enabled_script(id).is_some()),
            None => self.data.script_of_base(base),
        }
    }

    /// Whether the script calling with `ctx` tells a story: a quest's script or stage
    /// result, a dialogue result (each runs for a quest), or the script of a trigger
    /// volume (a placed reference whose script has a trigger block: the level designers'
    /// story triggers). An object script on anything else (an activator, a companion, a
    /// terminal) is the player's own business there.
    pub fn is_story_caller(&self, ctx: &crate::functions::Ctx) -> bool {
        if ctx.quest.is_some() {
            return true;
        }
        let Some(r) = ctx.self_ref else { return false };
        let Some(base) = self.world.placed.get(r).map(|p| p.base) else { return false };
        let Some(unit) = self.data.script_of_base(base).and_then(|s| self.data.script(s)) else { return false };
        [crate::game::event::ON_TRIGGER_ENTER, crate::game::event::ON_TRIGGER, crate::game::event::ON_TRIGGER_LEAVE].iter().any(|&b| unit.has_block(b))
    }

    /// The control groups locked now: DisablePlayerControls', every plugin's
    /// DisablePlayerControlsAlt's and, on a co-op guest, the host's scene's
    /// ([`Game::coop_host_locks`]) (the engine reads this).
    pub fn controls_locked(&self) -> [bool; 7] {
        let mut out = self.player.controls_disabled;
        for (o, l) in out.iter_mut().zip(self.coop_host_locks) {
            *o |= l;
        }
        for locks in self.other.alt_locks.values() {
            for (o, l) in out.iter_mut().zip(locks) {
                *o |= l;
            }
        }
        out
    }
}

impl<'a> Game<'a> {
    /// Change a package for the session: a copy of its definition, changed, takes its
    /// place for every reader (`Game::package_def`). A change that leaves the definition
    /// as it is makes no copy: the copies live for the session (readers hold `&'a`), and a
    /// mod's main-loop script may call a setter with the same values every frame (#3150).
    pub fn change_package(&mut self, p: FormId, change: impl FnOnce(&mut crate::package::PackageDef)) {
        let Some(def) = self.package_def(&p) else { return };
        let mut new = def.clone();
        change(&mut new);
        if new == *def {
            return;
        }
        let leaked: &'a crate::package::PackageDef = Box::leak(Box::new(new));
        self.package_overrides.insert(p, leaked);
    }

    pub fn clear_reference_flag_overrides(&mut self, reference: FormId) {
        self.other.persistent_overrides.remove(&reference);
        self.other.flags.remove(&reference);
    }
}
