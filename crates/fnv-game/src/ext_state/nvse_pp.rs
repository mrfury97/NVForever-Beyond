//! The state `nvse_pp` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// This plugin's state.
#[derive(Debug, Default)]
pub struct PpState {
    /// AX variables: (form, key lower case) -> (the key as first given, the entries;
    /// `None` a nulled entry). Session only [documented: "all AX values remain valid for
    /// the session"].
    pub ax: BTreeMap<AxKey, AxList>,
    /// The form instances, saved with the game (`GameSnapshot::form_instances`)
    /// [documented: CreateFormInstance, "tied to the users save game"].
    pub instances: BTreeMap<FormId, Instance>,
    pub handlers: Vec<InstanceHandler>,
    pub mod_handlers: Vec<ModHandler>,
    /// The extended slots' mods by object (a base form, an instance or a reference):
    /// slot lower case -> (slot as given, item mod). Session only [hypothesis].
    pub attached: HashMap<FormId, BTreeMap<String, (String, FormId)>>,
    /// The extended slots Devkit defines (lower case); AttachMod attaches only in these.
    /// Populated by `crate::nvse_pp_devkit` when `Data/Devkit/` files are present; empty
    /// on unmodded vanilla.
    pub slots: std::collections::BTreeSet<String>,
    /// Per-form extended slot compatibility lists populated by `crate::nvse_pp_devkit`:
    /// base form -> (slot lower case -> (slot display name, compatible item mods)).
    pub slot_mods: HashMap<FormId, BTreeMap<String, (String, Vec<SlotModEntry>)>>,
    /// Per-form Devkit traits populated by `crate::nvse_pp_devkit`:
    /// (base form, trait key lower case) -> ordered trait values.
    pub traits: HashMap<(FormId, String), Vec<XVal>>,
    /// Pre-processor `.trait` schema declarations (trait key lower case -> param types).
    pub trait_schemas: HashMap<String, Vec<String>>,
    pub loops: Vec<CallLoop>,
    /// SetSightingNode's node and the weapon the player had then.
    pub sighting: Option<(Option<FormId>, String)>,
    /// EvaluateString's texts and what each compiled to (`None`: it does not compile);
    /// at most [`EVALUATE_MAX`] (`Game::evaluate_string`).
    pub evaluated: HashMap<String, Option<u32>>,
    /// The count in the last instance's editor ID ("Inst" and it); it only rises, so no
    /// two instances share one (restored from the saved editor IDs on a load).
    pub inst_seq: u32,
    /// SetWeaponDegradationMult's multipliers by weapon base.
    pub degradation: HashMap<FormId, f64>,
}

/// An AX key's entries: the key as first given and the entries (`None` a nulled one).
pub type AxList = (String, Vec<Option<XVal>>);

/// A SetOnInstanceDeconstruct / SetOnInstanceReconstruct registration.
#[derive(Debug, Clone, PartialEq)]
pub struct InstanceHandler {
    pub reconstruct: bool,
    pub priority: i32,
    pub func: XVal,
    /// The instance key it is for (lower case); `None` for every instance.
    pub filter: Option<String>,
}

/// A CallLoop registration.
#[derive(Debug, Clone, PartialEq)]
pub struct CallLoop {
    pub func: XVal,
    pub on: FormId,
    pub args: Vec<XVal>,
    /// Seconds between calls.
    pub delay: f64,
    /// The game time of the next call.
    pub next: f64,
}

/// One Devkit-registered compatible item mod for an extended slot (`[hypothesis]` /
/// `[design]`: see `docs/spec-notes/ext-pp.md` §6; `attached_model` is stored for future
/// visual attachment).
#[derive(Debug, Clone, PartialEq)]
pub struct SlotModEntry {
    pub item_mod: FormId,
    pub attached_model: Option<String>,
}

/// An AX key: the form it is on (`None` global) and the key, lower case.
pub type AxKey = (Option<FormId>, String);

/// An OnAttachItemMod / OnDetachItemMod registration: filter 1 the item mod, filter 2 the
/// object [documented: OnAttachItemMod].
#[derive(Debug, Clone, PartialEq)]
pub struct ModHandler {
    pub attach: bool,
    pub priority: i32,
    pub func: XVal,
    pub on_rebuild: bool,
    pub item_mod: Option<FormId>,
    pub object: Option<FormId>,
}

/// A form instance: the base form it was made from, its key and its editor ID
/// [documented: CreateFormInstance, "ParentsEditorID + "Inst" + InstanceCount"].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub parent: FormId,
    pub key: String,
    pub edid: String,
}

/// What lasts across a load (`Game::take_session`): the instance and item-mod handlers of
/// function scripts, and the instances the old game had (they are deconstructed when
/// the new one starts).
#[derive(Debug, Clone, Default)]
pub struct PpSession {
    pub handlers: Vec<InstanceHandler>,
    pub mod_handlers: Vec<ModHandler>,
    pub gone: Vec<(FormId, String)>,
}

/// The most distinct texts EvaluateString compiles in one game (`Game::evaluate_string`).
pub const EVALUATE_MAX: usize = 1_024;

impl Game<'_> {
    /// An object's base form, through references and inventory references.
    pub fn pp_base(&self, f: FormId) -> FormId {
        crate::functions::base_of(self, f).unwrap_or(f)
    }
}

impl Game<'_> {
    /// The saved instances back after a load (`Game::restore`): each is a clone of its base
    /// form again, with its editor ID.
    pub fn pp_restore_instances(&mut self, saved: &[(FormId, Instance)]) {
        for (id, i) in saved {
            self.clones.insert(*id, i.parent);
            self.clones_revision = crate::ext_state::nvse_data::next_revision();
            self.other.edids.insert(*id, i.edid.clone());
            self.pp.instances.insert(*id, i.clone());
            self.clone_seq = self.clone_seq.max(id.0.saturating_sub(crate::ext_state::nvse_data::CLONE_BASE));
            let n = i.edid.strip_prefix("Inst").and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
            self.pp.inst_seq = self.pp.inst_seq.max(n);
        }
    }

    /// What lasts across a load ([`PpSession`]): handlers of function scripts (a lambda
    /// belongs to the old game [hypothesis, as the event handlers]).
    pub fn pp_take_session(&mut self) -> PpSession {
        let script = |f: &XVal| self.session_function(f);
        PpSession {
            handlers: self.pp.handlers.iter().filter(|h| script(&h.func)).cloned().collect(),
            mod_handlers: self.pp.mod_handlers.iter().filter(|h| script(&h.func)).cloned().collect(),
            gone: self.pp.instances.iter().map(|(id, i)| (*id, i.key.clone())).collect(),
        }
    }
}
