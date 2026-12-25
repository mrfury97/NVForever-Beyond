//! Retired scene-clone provenance, not persistent temporary base forms.
//!
//! An inert created reference can leave a tombstone after its model is deleted.
//! Keep that identity reconstructible without making the temporary base valid again.
//! See docs/spec-notes/temporary-scene-bases.md for the bounded save policy.

use crate::game::{Game, GameSnapshot, RetiredSceneBase};
use crate::ext_state::nvse_data::{CLONE_BASE, CLONE_LOCAL};
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const FORMAT: &str = "fnv.game.state/2-retired-scenes";
pub(crate) const FORMAT_WITH_LAMBDAS: &str = "fnv.game.state/2-retired-scenes-lambda-handles";
// Existing runtime-compiled units start at FE200000. Local clones must also stay
// inside their existing index-zero allocation range. These are allocator limits,
// not original-game format constants.
pub(crate) const MAX_SEQUENCE: u32 = crate::game::COMPILED_BASE - CLONE_BASE - 1;

fn sequence(alias: FormId) -> Option<u32> {
    let id = alias.0;
    if (CLONE_LOCAL + 1..=0x00FF_FFFF).contains(&id) {
        Some(id - CLONE_LOCAL)
    } else if (CLONE_BASE + 1..crate::game::COMPILED_BASE).contains(&id) {
        Some(id - CLONE_BASE)
    } else {
        None
    }
}

impl GameSnapshot {
    /// Put back the retired scene records a load with another load order took out before
    /// its FormID walk (#7411): `bases` with each `original` already in the current load
    /// order, and the tombstones (deleted reference -> alias) that name them. Aliases are
    /// runtime identities, not plugin records, so they come back unchanged. When none is
    /// left (every original's plugin is gone) the snapshot takes the format without
    /// retired provenance, as a save made without them would have.
    pub fn put_back_retired_scenes(&mut self, bases: BTreeMap<FormId, RetiredSceneBase>, tombstones: BTreeMap<FormId, FormId>) {
        self.sim.deleted_created.extend(tombstones);
        self.retired_scene_bases = bases;
        if self.retired_scene_bases.is_empty() {
            self.clone_sequence_floor = None;
            match self.format.as_str() {
                FORMAT => self.format = crate::game::SNAPSHOT_FORMAT.into(),
                FORMAT_WITH_LAMBDAS => self.format = crate::game::LAMBDA_SNAPSHOT_FORMAT.into(),
                _ => {}
            }
        }
    }

    pub(crate) fn check_retired_scene_bases(&self) -> Result<(), String> {
        let versioned = matches!(self.format.as_str(), FORMAT | FORMAT_WITH_LAMBDAS);
        if self.retired_scene_bases.is_empty() {
            if versioned {
                return Err(format!("unsupported snapshot format {:?}: retired scene provenance is absent", self.format));
            }
            if self.clone_sequence_floor.is_some() {
                return Err("retired scene save format requires provenance and an identity reservation".into());
            }
            return Ok(());
        }
        if !versioned {
            return Err("retired scene provenance requires the versioned snapshot format".into());
        }
        let floor = self.clone_sequence_floor.filter(|n| *n > 0 && *n <= MAX_SEQUENCE)
            .ok_or("invalid retired scene clone sequence reservation")?;
        let bases: BTreeSet<_> = self.sim.deleted_created.values().copied().collect();
        for (&alias, descriptor) in &self.retired_scene_bases {
            let seq = sequence(alias).ok_or("invalid retired scene alias identity")?;
            if seq > floor || !bases.contains(&alias)
                || descriptor.original.0 == 0 || descriptor.original == alias
                || self.retired_scene_bases.contains_key(&descriptor.original)
                || self.sim.refs.contains_key(&alias) || self.sim.deleted_created.contains_key(&alias)
                || !fnv_sim::world::TemporarySceneBase::supports_kind(descriptor.kind)
                || self.sim.refs.values().any(|state| state.base == alias)
                || self.sim.deleted_created.iter().any(|(id, base)| *base == alias && (!id.is_dynamic() || self.sim.refs.contains_key(id) || id.0 >= self.sim.next_dynamic))
            {
                return Err("inconsistent retired scene provenance or live reference".into());
            }
            if self.sim.refs.values().any(|state| state.inventory.as_ref().is_some_and(|inv| inv.count(alias) > 0)) {
                return Err(format!("saving an inventory item of temporary cloned base {alias} is not supported yet"));
            }
        }
        Ok(())
    }
}

impl Game<'_> {
    /// Omit placed references of temporary scene clones (STAT, MSTT, PROJ, MISC:
    /// every kind with an admitted scene descriptor) and carried temporary MISC
    /// items from the save copy, retaining their retired reference IDs as
    /// tombstones. The live inventories and placements are untouched (#6808).
    pub(crate) fn omit_temporary_scene_refs(&self, sim: &mut fnv_sim::world::Snapshot) -> BTreeSet<FormId> {
        let misc: BTreeSet<_> = self.clones.iter()
            .filter_map(|(&alias, &original)| (self.data.sig(original) == Some(*b"MISC")).then_some(alias))
            .collect();
        let mut omitted = BTreeSet::new();
        if self.clones.is_empty() {
            return omitted;
        }
        let deleted = &mut sim.deleted_created;
        sim.refs.retain(|&id, state| {
            if id.is_dynamic() && self.clones.contains_key(&state.base) && self.world.temporary_scene_base(state.base).is_some() {
                omitted.insert(id);
                deleted.insert(id, state.base);
                return false;
            }
            if let Some(inv) = state.inventory.as_mut() {
                let stacks: Vec<_> = inv.iter()
                    .filter_map(|(item, _)| misc.contains(&item).then_some(item))
                    .collect();
                for alias in stacks {
                    inv.remove(alias, i32::MAX);
                }
            }
            true
        });
        omitted
    }

    /// Say in the log which live temporary scene references a save leaves out.
    pub(crate) fn log_temporary_scene_omission(&self, snapshot: &GameSnapshot) {
        let omitted: Vec<_> = snapshot.sim.deleted_created.iter()
            .filter(|(id, base)| self.world.temporary_scene_base(**base).is_some() && self.world.peek(**id).is_some_and(|s| !s.deleted()))
            .collect();
        if let Some((reference, base)) = omitted.first() {
            let original = self.unclone(**base);
            tracing::warn!(
                "save: left out {} placed reference(s) of temporary cloned bases (first {reference}, base {base}, clone of {original}); temporary clones are not saved, so these references are gone after loading",
                omitted.len()
            );
        }
    }

    pub(crate) fn retired_scene_snapshot(&self, sim: &fnv_sim::world::Snapshot) -> BTreeMap<FormId, RetiredSceneBase> {
        let bases: BTreeSet<_> = sim.deleted_created.values().copied().collect();
        let mut saved: BTreeMap<_, _> = self.retired_scene_bases.iter()
            .filter(|(alias, _)| bases.contains(*alias)).map(|(&alias, value)| (alias, value.clone())).collect();
        for alias in bases {
            if let Some(descriptor) = self.world.temporary_scene_base(alias) {
                saved.insert(alias, RetiredSceneBase {
                    original: descriptor.original,
                    kind: self.data.sig(descriptor.original).unwrap_or_default(),
                    model_override: descriptor.model_override.clone(),
                });
            }
        }
        saved
    }

    pub(crate) fn validate_retired_scene_bases(&self, snapshot: &GameSnapshot) -> Result<(), String> {
        for (&alias, descriptor) in &snapshot.retired_scene_bases {
            if self.data.sig(alias).is_some() || self.world.forms.sig(alias).is_some()
                || self.data.sig(descriptor.original) != Some(descriptor.kind)
                || self.world.forms.sig(descriptor.original) != Some(descriptor.kind)
                || self.data.script_of_base(descriptor.original).is_some()
                || self.base_script(descriptor.original).is_some()
                || self.clones.contains_key(&descriptor.original)
            {
                return Err(format!("retired scene base {alias} has a conflicting or unsupported original"));
            }
            if let Some(current) = self.world.temporary_scene_base(alias) {
                if self.clones.get(&alias) != Some(&descriptor.original)
                    || current.original != descriptor.original || current.model_override != descriptor.model_override
                {
                    return Err(format!("retired scene base {alias} has inconsistent runtime provenance"));
                }
            } else if self.clones.contains_key(&alias) {
                return Err(format!("retired scene base {alias} has no admitted scene descriptor"));
            }
        }
        Ok(())
    }

    /// Reserve past clone IDs without restoring the corresponding temporary forms.
    pub fn next_clone_identity(&mut self, local: bool) -> Result<FormId, String> {
        loop {
            let next = self.clone_seq.checked_add(1).filter(|n| *n <= MAX_SEQUENCE)
                .ok_or("temporary clone identity space exhausted")?;
            let id = if local {
                CLONE_LOCAL.checked_add(next).filter(|id| *id <= 0x00FF_FFFF)
            } else {
                CLONE_BASE.checked_add(next)
            }.ok_or("temporary clone identity space exhausted")?;
            self.clone_seq = next;
            let id = FormId(id);
            if self.data.sig(id).is_none() && self.world.forms.sig(id).is_none()
                && !self.clones.contains_key(&id) && !self.retired_scene_bases.contains_key(&id)
            {
                return Ok(id);
            }
        }
    }
}
