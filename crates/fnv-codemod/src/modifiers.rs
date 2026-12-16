//! Deterministic, owner-scoped modifier layers (code-mod API 0.2).
//!
//! Every 0.2 override is a named layer owned by one mod generation and tier.
//! Effective values are recomputed from the current game base by folding
//! the surviving layers in ascending `(priority, load ordinal, mod ID, layer
//! name)` order, so the result never depends on call order and a retired
//! owner leaves no residue. See `docs/design/code-mods-0.2.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

/// Identifies one game session. A loaded save or new game starts a new epoch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionEpoch(pub u64);

impl SessionEpoch {
    pub const FIRST: Self = Self(1);

    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Counts loads of one mod ID within a host. Hot reload starts a new
/// generation; the stable load ordinal is tracked separately.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstanceGeneration(pub u64);

/// The store a resource belongs to. Gameplay and visual scopes of one mod
/// are distinct owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TierKind {
    Gameplay,
    Visual,
    /// The 0.4 character motion instance.
    Motion,
}

/// The owner of every layer and handle.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OwnerScope {
    pub session: SessionEpoch,
    pub mod_id: Arc<str>,
    pub generation: InstanceGeneration,
    pub tier: TierKind,
    /// Which of the mod's parallel motion instances (code-mods-0.4-animation.md
    /// §5.4, §19); 0 for every other store.
    pub worker: u8,
}

impl OwnerScope {
    pub fn new(
        session: SessionEpoch,
        mod_id: impl Into<Arc<str>>,
        generation: InstanceGeneration,
        tier: TierKind,
    ) -> Self {
        Self {
            session,
            mod_id: mod_id.into(),
            generation,
            tier,
            worker: 0,
        }
    }

    /// The same owner as motion worker `worker`.
    pub fn with_worker(&self, worker: u8) -> Self {
        Self {
            worker,
            ..self.clone()
        }
    }

    /// The same mod generation in the other tier.
    pub fn with_tier(&self, tier: TierKind) -> Self {
        Self {
            tier,
            ..self.clone()
        }
    }
}

impl fmt::Display for OwnerScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}#{}@{}/{:?}{}",
            self.mod_id,
            self.generation.0,
            self.session.0,
            self.tier,
            if self.worker > 0 {
                format!("+w{}", self.worker)
            } else {
                String::new()
            }
        )
    }
}

/// Longest layer name, in bytes.
pub const MAX_LAYER_NAME_BYTES: usize = 64;

/// A guest-chosen layer name: 1 to 64 bytes of `[A-Za-z0-9_.:-]`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayerName(Arc<str>);

impl LayerName {
    pub fn new(name: impl AsRef<str>) -> Result<Self, ModifierError> {
        let name = name.as_ref();
        if !(1..=MAX_LAYER_NAME_BYTES).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        {
            return Err(ModifierError::InvalidName);
        }
        Ok(Self(name.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LayerName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One layer's identity: owner plus name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModifierLayerId {
    pub owner: OwnerScope,
    pub name: LayerName,
}

/// How a layer combines with the accumulator `x`, given value `v` and weight `w`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendMode {
    /// `x + w*v`
    Add,
    /// `x * (1 + w*(v - 1))`
    Multiply,
    /// `x + w*(v - x)`
    Override,
}

impl BlendMode {
    /// Apply one layer to a numeric accumulator.
    pub fn apply(self, x: f64, weight: f64, value: f64) -> f64 {
        match self {
            Self::Add => x + weight * value,
            Self::Multiply => x * (1.0 + weight * (value - 1.0)),
            Self::Override => x + weight * (value - x),
        }
    }
}

/// Values a layer may carry. Every component must be finite.
pub trait LayerValue: Clone {
    fn is_finite(&self) -> bool;
}

impl LayerValue for f64 {
    fn is_finite(&self) -> bool {
        f64::is_finite(*self)
    }
}

impl LayerValue for f32 {
    fn is_finite(&self) -> bool {
        f32::is_finite(*self)
    }
}

impl<const N: usize> LayerValue for [f32; N] {
    fn is_finite(&self) -> bool {
        self.iter().all(|v| v.is_finite())
    }
}

/// A layer's parameters and value.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer<T> {
    pub priority: i32,
    pub weight: f32,
    pub mode: BlendMode,
    pub value: T,
}

/// A stored layer with the owner's resolved load ordinal.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerEntry<T> {
    pub load_ordinal: u32,
    pub layer: Layer<T>,
}

/// Registry limits. A batch exceeding any limit is rejected whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerQuotas {
    pub per_owner: usize,
    pub global: usize,
    pub per_target: usize,
    pub batch: usize,
}

impl Default for LayerQuotas {
    fn default() -> Self {
        Self {
            per_owner: 256,
            global: 4096,
            per_target: 32,
            batch: 64,
        }
    }
}

/// Why a registry operation was refused. The registry is unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModifierError {
    InvalidName,
    InvalidWeight,
    NonFinite,
    DuplicateRow,
    BatchTooLarge,
    OwnerQuota,
    GlobalQuota,
    TargetQuota,
}

impl fmt::Display for ModifierError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidName => "layer names are 1 to 64 bytes of [A-Za-z0-9_.:-]",
            Self::InvalidWeight => "layer weight must be finite and within [0, 1]",
            Self::NonFinite => "layer values and results must be finite",
            Self::DuplicateRow => "a batch names the same target and layer twice",
            Self::BatchTooLarge => "layer batch exceeds its size limit",
            Self::OwnerQuota => "the mod's layer quota is exhausted",
            Self::GlobalQuota => "the global layer quota is exhausted",
            Self::TargetQuota => "the target's layer quota is exhausted",
        })
    }
}

impl std::error::Error for ModifierError {}

/// One row of an upsert batch.
#[derive(Clone, Debug)]
pub struct LayerRow<K, T> {
    pub target: K,
    pub name: LayerName,
    pub layer: Layer<T>,
}

type LayerMap<T> = BTreeMap<ModifierLayerId, LayerEntry<T>>;
pub(crate) type PreviousLayerRow<K, T> = (K, LayerName, Option<LayerEntry<T>>);

/// Owner-scoped layers indexed by target and owner.
#[derive(Clone, Debug)]
pub struct LayeredModifierRegistry<K, T> {
    by_target: BTreeMap<K, LayerMap<T>>,
    by_owner: BTreeMap<OwnerScope, BTreeSet<(K, LayerName)>>,
    total: usize,
    quotas: LayerQuotas,
}

impl<K: Ord + Clone, T: LayerValue> Default for LayeredModifierRegistry<K, T> {
    fn default() -> Self {
        Self::new(LayerQuotas::default())
    }
}

impl<K: Ord + Clone, T: LayerValue> LayeredModifierRegistry<K, T> {
    pub fn new(quotas: LayerQuotas) -> Self {
        Self {
            by_target: BTreeMap::new(),
            by_owner: BTreeMap::new(),
            total: 0,
            quotas,
        }
    }

    pub fn len(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Number of layers `owner` holds.
    pub fn owner_len(&self, owner: &OwnerScope) -> usize {
        self.by_owner.get(owner).map_or(0, BTreeSet::len)
    }

    /// Whether any layer targets `target`. Callers skip the fold when not.
    pub fn has_layers(&self, target: &K) -> bool {
        self.by_target.contains_key(target)
    }

    /// Iterate over every active `(target, layer_id, entry)` in deterministic order.
    pub fn iter_all(&self) -> impl Iterator<Item = (&K, &ModifierLayerId, &LayerEntry<T>)> {
        self.by_target.iter().flat_map(|(target, map)| {
            map.iter().map(move |(id, entry)| (target, id, entry))
        })
    }

    /// Insert or replace each `(target, owner, name)` row. Every row is
    /// validated against values, weights and quotas before any change.
    pub fn upsert_batch(
        &mut self,
        owner: &OwnerScope,
        load_ordinal: u32,
        rows: Vec<LayerRow<K, T>>,
    ) -> Result<(), ModifierError> {
        self.upsert_batch_recording(owner, load_ordinal, rows)
            .map(|_| ())
    }

    /// Like [`Self::upsert_batch`], returning each affected `(target, name)` and
    /// its previous entry (`None` for a new row) so a transaction can roll back.
    pub(crate) fn upsert_batch_recording(
        &mut self,
        owner: &OwnerScope,
        load_ordinal: u32,
        rows: Vec<LayerRow<K, T>>,
    ) -> Result<Vec<PreviousLayerRow<K, T>>, ModifierError> {
        if rows.len() > self.quotas.batch {
            return Err(ModifierError::BatchTooLarge);
        }
        let mut seen = BTreeSet::new();
        let mut owner_added = 0_usize;
        let mut target_added: BTreeMap<&K, usize> = BTreeMap::new();
        for row in &rows {
            let weight = row.layer.weight;
            if !weight.is_finite() || !(0.0..=1.0).contains(&weight) {
                return Err(ModifierError::InvalidWeight);
            }
            if !row.layer.value.is_finite() {
                return Err(ModifierError::NonFinite);
            }
            if !seen.insert((&row.target, &row.name)) {
                return Err(ModifierError::DuplicateRow);
            }
            let exists = self
                .by_owner
                .get(owner)
                .is_some_and(|set| set.contains(&(row.target.clone(), row.name.clone())));
            if !exists {
                owner_added += 1;
                *target_added.entry(&row.target).or_default() += 1;
            }
        }
        if self.owner_len(owner).saturating_add(owner_added) > self.quotas.per_owner {
            return Err(ModifierError::OwnerQuota);
        }
        if self.total.saturating_add(owner_added) > self.quotas.global {
            return Err(ModifierError::GlobalQuota);
        }
        for (target, added) in &target_added {
            let current = self.by_target.get(*target).map_or(0, BTreeMap::len);
            if current.saturating_add(*added) > self.quotas.per_target {
                return Err(ModifierError::TargetQuota);
            }
        }
        let mut previous = Vec::with_capacity(rows.len());
        for row in rows {
            let prev = self.insert_unchecked(
                owner,
                row.target.clone(),
                row.name.clone(),
                LayerEntry {
                    load_ordinal,
                    layer: row.layer,
                },
            );
            previous.push((row.target, row.name, prev));
        }
        Ok(previous)
    }

    /// Reinsert a previously removed entry without quota checks. Used to
    /// roll back a staged removal or overwrite; returns any displaced entry.
    pub(crate) fn insert_unchecked(
        &mut self,
        owner: &OwnerScope,
        target: K,
        name: LayerName,
        entry: LayerEntry<T>,
    ) -> Option<LayerEntry<T>> {
        let id = ModifierLayerId {
            owner: owner.clone(),
            name: name.clone(),
        };
        let previous = self
            .by_target
            .entry(target.clone())
            .or_default()
            .insert(id, entry);
        if previous.is_none() {
            self.total += 1;
        }
        self.by_owner
            .entry(owner.clone())
            .or_default()
            .insert((target, name));
        previous
    }

    /// Remove a single `(target, owner, name)` row. Used to roll back an
    /// uncommitted insert from a transaction.
    pub(crate) fn remove_one(&mut self, owner: &OwnerScope, target: &K, name: &LayerName) {
        let _ = self.remove_one_entry(owner, target, name);
    }

    /// Remove a single `(target, owner, name)` row and return its entry if present.
    pub(crate) fn remove_one_entry(
        &mut self,
        owner: &OwnerScope,
        target: &K,
        name: &LayerName,
    ) -> Option<LayerEntry<T>> {
        let entry = self.take(target, owner, name.clone())?;
        if let Some(set) = self.by_owner.get_mut(owner) {
            set.remove(&(target.clone(), name.clone()));
            if set.is_empty() {
                self.by_owner.remove(owner);
            }
        }
        Some(entry)
    }

    /// Remove every layer `owner` named `name`, across targets. Returns the
    /// removed rows in target order; callers recompute those targets.
    pub fn remove_named(
        &mut self,
        owner: &OwnerScope,
        name: &LayerName,
    ) -> Vec<(K, LayerEntry<T>)> {
        self.remove_named_matching(owner, name, |_| true)
    }

    /// Remove `owner`'s layers named `name` whose target satisfies `pred`.
    pub fn remove_named_matching(
        &mut self,
        owner: &OwnerScope,
        name: &LayerName,
        mut pred: impl FnMut(&K) -> bool,
    ) -> Vec<(K, LayerEntry<T>)> {
        let Some(set) = self.by_owner.get_mut(owner) else {
            return Vec::new();
        };
        let keys: Vec<_> = set
            .iter()
            .filter(|(target, n)| n == name && pred(target))
            .cloned()
            .collect();
        for key in &keys {
            set.remove(key);
        }
        if set.is_empty() {
            self.by_owner.remove(owner);
        }
        keys.into_iter()
            .filter_map(|(target, name)| {
                let entry = self.take(&target, owner, name)?;
                Some((target, entry))
            })
            .collect()
    }

    /// Remove all of `owner`'s layers whose target satisfies `pred`.
    pub fn remove_owner_matching(
        &mut self,
        owner: &OwnerScope,
        mut pred: impl FnMut(&K) -> bool,
    ) -> Vec<(K, LayerName, LayerEntry<T>)> {
        let Some(set) = self.by_owner.get_mut(owner) else {
            return Vec::new();
        };
        let keys: Vec<_> = set
            .iter()
            .filter(|(target, _)| pred(target))
            .cloned()
            .collect();
        for key in &keys {
            set.remove(key);
        }
        if set.is_empty() {
            self.by_owner.remove(owner);
        }
        keys.into_iter()
            .filter_map(|(target, name)| {
                let entry = self.take(&target, owner, name.clone())?;
                Some((target, name, entry))
            })
            .collect()
    }

    /// Remove every layer `owner` holds. Returns the removed rows sorted by
    /// `(target, name)`.
    pub fn remove_owner(&mut self, owner: &OwnerScope) -> Vec<(K, LayerName, LayerEntry<T>)> {
        let Some(set) = self.by_owner.remove(owner) else {
            return Vec::new();
        };
        set.into_iter()
            .filter_map(|(target, name)| {
                let entry = self.take(&target, owner, name.clone())?;
                Some((target, name, entry))
            })
            .collect()
    }

    fn take(&mut self, target: &K, owner: &OwnerScope, name: LayerName) -> Option<LayerEntry<T>> {
        let layers = self.by_target.get_mut(target)?;
        let entry = layers.remove(&ModifierLayerId {
            owner: owner.clone(),
            name,
        })?;
        if layers.is_empty() {
            self.by_target.remove(target);
        }
        self.total -= 1;
        Some(entry)
    }

    /// The layers on `target` in fold order.
    pub fn ordered(&self, target: &K) -> Vec<(&ModifierLayerId, &LayerEntry<T>)> {
        let mut layers: Vec<_> = self
            .by_target
            .get(target)
            .map(|map| map.iter().collect())
            .unwrap_or_default();
        layers.sort_by(|(a_id, a), (b_id, b)| {
            (a.layer.priority, a.load_ordinal, &a_id.owner.mod_id, &a_id.name)
                .cmp(&(b.layer.priority, b.load_ordinal, &b_id.owner.mod_id, &b_id.name))
                .then_with(|| a_id.cmp(b_id))
        });
        layers
    }
}

impl<K: Ord + Clone> LayeredModifierRegistry<K, f64> {
    /// Fold the layers on `target` over `base`. A non-finite base, layer or
    /// intermediate result is an error; keep the previous effective value.
    pub fn fold(&self, target: &K, base: f64) -> Result<f64, ModifierError> {
        if !base.is_finite() {
            return Err(ModifierError::NonFinite);
        }
        let mut x = base;
        for (_, entry) in self.ordered(target) {
            let layer = &entry.layer;
            x = layer
                .mode
                .apply(x, f64::from(layer.weight), layer.value);
            if !x.is_finite() {
                return Err(ModifierError::NonFinite);
            }
        }
        Ok(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(id: &str, generation: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            id,
            InstanceGeneration(generation),
            TierKind::Gameplay,
        )
    }

    fn row(target: &str, name: &str, priority: i32, weight: f32, mode: BlendMode, value: f64) -> LayerRow<String, f64> {
        LayerRow {
            target: target.into(),
            name: LayerName::new(name).unwrap(),
            layer: Layer {
                priority,
                weight,
                mode,
                value,
            },
        }
    }

    #[test]
    fn blend_formulas_match_the_design() {
        assert_eq!(BlendMode::Add.apply(10.0, 0.5, 4.0), 12.0);
        assert_eq!(BlendMode::Multiply.apply(10.0, 0.5, 3.0), 20.0);
        assert_eq!(BlendMode::Multiply.apply(10.0, 0.0, 3.0), 10.0);
        assert_eq!(BlendMode::Override.apply(10.0, 0.25, 30.0), 15.0);
        assert_eq!(BlendMode::Override.apply(10.0, 1.0, 30.0), 30.0);
    }

    #[test]
    fn fold_orders_by_priority_then_load_ordinal_then_mod_then_name() {
        let mut registry = LayeredModifierRegistry::<String, f64>::default();
        let a = owner("aaa", 1);
        let b = owner("bbb", 1);
        // b loads first (ordinal 0) but a's override has the lower priority.
        registry
            .upsert_batch(&b, 0, vec![row("fog", "mul", 5, 1.0, BlendMode::Multiply, 2.0)])
            .unwrap();
        registry
            .upsert_batch(&a, 1, vec![row("fog", "set", 1, 1.0, BlendMode::Override, 100.0)])
            .unwrap();
        // (100) * 2 = 200, not 100.
        assert_eq!(registry.fold(&"fog".into(), 7.0).unwrap(), 200.0);

        // Equal priority: lower load ordinal first, regardless of insert order.
        let mut registry = LayeredModifierRegistry::<String, f64>::default();
        registry
            .upsert_batch(&a, 1, vec![row("x", "add", 0, 1.0, BlendMode::Add, 1.0)])
            .unwrap();
        registry
            .upsert_batch(&b, 0, vec![row("x", "mul", 0, 1.0, BlendMode::Multiply, 3.0)])
            .unwrap();
        assert_eq!(registry.fold(&"x".into(), 1.0).unwrap(), 4.0); // (1*3)+1

        // Equal priority and ordinal: mod ID, then layer name.
        let mut registry = LayeredModifierRegistry::<String, f64>::default();
        registry
            .upsert_batch(
                &a,
                0,
                vec![
                    row("x", "b-mul", 0, 1.0, BlendMode::Multiply, 2.0),
                    row("x", "a-add", 0, 1.0, BlendMode::Add, 5.0),
                ],
            )
            .unwrap();
        assert_eq!(registry.fold(&"x".into(), 1.0).unwrap(), 12.0); // (1+5)*2
        let order: Vec<_> = registry
            .ordered(&"x".into())
            .into_iter()
            .map(|(id, _)| id.name.as_str().to_owned())
            .collect();
        assert_eq!(order, ["a-add", "b-mul"]);
    }

    #[test]
    fn fold_recomputes_from_the_current_base_and_empty_targets_pass_through() {
        let mut registry = LayeredModifierRegistry::<String, f64>::default();
        assert!(!registry.has_layers(&"fog".into()));
        assert_eq!(registry.fold(&"fog".into(), 3.5).unwrap(), 3.5);
        registry
            .upsert_batch(&owner("m", 1), 0, vec![row("fog", "half", 0, 0.5, BlendMode::Override, 0.0)])
            .unwrap();
        assert_eq!(registry.fold(&"fog".into(), 10.0).unwrap(), 5.0);
        assert_eq!(registry.fold(&"fog".into(), 20.0).unwrap(), 10.0);
    }

    #[test]
    fn non_finite_inputs_and_results_are_rejected() {
        let mut registry = LayeredModifierRegistry::<String, f64>::default();
        let m = owner("m", 1);
        assert_eq!(
            registry.upsert_batch(&m, 0, vec![row("x", "n", 0, 1.0, BlendMode::Add, f64::NAN)]),
            Err(ModifierError::NonFinite)
        );
        assert_eq!(
            registry.upsert_batch(&m, 0, vec![row("x", "n", 0, f32::INFINITY, BlendMode::Add, 1.0)]),
            Err(ModifierError::InvalidWeight)
        );
        assert_eq!(
            registry.upsert_batch(&m, 0, vec![row("x", "n", 0, 1.01, BlendMode::Add, 1.0)]),
            Err(ModifierError::InvalidWeight)
        );
        assert_eq!(
            registry.upsert_batch(&m, 0, vec![row("x", "n", 0, -0.01, BlendMode::Add, 1.0)]),
            Err(ModifierError::InvalidWeight)
        );
        registry
            .upsert_batch(&m, 0, vec![row("x", "big", 0, 1.0, BlendMode::Multiply, f64::MAX)])
            .unwrap();
        assert_eq!(registry.fold(&"x".into(), f64::MAX), Err(ModifierError::NonFinite));
        assert_eq!(registry.fold(&"x".into(), f64::NAN), Err(ModifierError::NonFinite));
        assert_eq!(registry.fold(&"x".into(), 1.0).unwrap(), f64::MAX);
    }

    #[test]
    fn invalid_batches_roll_back_completely() {
        let mut registry = LayeredModifierRegistry::<String, f64>::new(LayerQuotas {
            per_owner: 3,
            global: 4,
            per_target: 2,
            batch: 3,
        });
        let m = owner("m", 1);
        registry
            .upsert_batch(&m, 0, vec![row("a", "one", 0, 1.0, BlendMode::Add, 1.0)])
            .unwrap();
        let before = format!("{registry:?}");
        for (rows, error) in [
            (
                vec![
                    row("b", "ok", 0, 1.0, BlendMode::Add, 1.0),
                    row("c", "bad", 0, 1.0, BlendMode::Add, f64::INFINITY),
                ],
                ModifierError::NonFinite,
            ),
            (
                vec![
                    row("b", "dup", 0, 1.0, BlendMode::Add, 1.0),
                    row("b", "dup", 0, 1.0, BlendMode::Add, 2.0),
                ],
                ModifierError::DuplicateRow,
            ),
            (
                vec![
                    row("b", "1", 0, 1.0, BlendMode::Add, 1.0),
                    row("c", "2", 0, 1.0, BlendMode::Add, 1.0),
                    row("d", "3", 0, 1.0, BlendMode::Add, 1.0),
                ],
                ModifierError::OwnerQuota,
            ),
            (
                vec![
                    row("a", "two", 0, 1.0, BlendMode::Add, 1.0),
                    row("a", "three", 0, 1.0, BlendMode::Add, 1.0),
                ],
                ModifierError::TargetQuota,
            ),
            (
                vec![
                    row("e", "1", 0, 1.0, BlendMode::Add, 1.0),
                    row("f", "2", 0, 1.0, BlendMode::Add, 1.0),
                    row("g", "3", 0, 1.0, BlendMode::Add, 1.0),
                    row("h", "4", 0, 1.0, BlendMode::Add, 1.0),
                ],
                ModifierError::BatchTooLarge,
            ),
        ] {
            assert_eq!(registry.upsert_batch(&m, 0, rows), Err(error));
            assert_eq!(format!("{registry:?}"), before);
        }
        // Replacing an existing row costs no quota.
        registry
            .upsert_batch(&m, 0, vec![row("a", "one", 0, 1.0, BlendMode::Add, 9.0)])
            .unwrap();
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.fold(&"a".into(), 0.0).unwrap(), 9.0);
        // The global cap counts every owner.
        let other = owner("other", 1);
        registry
            .upsert_batch(
                &other,
                1,
                vec![
                    row("x", "1", 0, 1.0, BlendMode::Add, 1.0),
                    row("y", "2", 0, 1.0, BlendMode::Add, 1.0),
                    row("z", "3", 0, 1.0, BlendMode::Add, 1.0),
                ],
            )
            .unwrap();
        assert_eq!(
            registry.upsert_batch(&m, 0, vec![row("b", "x", 0, 1.0, BlendMode::Add, 1.0)]),
            Err(ModifierError::GlobalQuota)
        );
    }

    #[test]
    fn removal_by_name_or_owner_reports_affected_targets_and_keeps_indexes_consistent() {
        let mut registry = LayeredModifierRegistry::<String, f64>::default();
        let gen1 = owner("m", 1);
        let gen2 = owner("m", 2);
        let visual = gen1.with_tier(TierKind::Visual);
        registry
            .upsert_batch(
                &gen1,
                0,
                vec![
                    row("fog", "storm", 0, 1.0, BlendMode::Add, 1.0),
                    row("wind", "storm", 0, 1.0, BlendMode::Add, 1.0),
                    row("wind", "calm", 0, 1.0, BlendMode::Add, 1.0),
                ],
            )
            .unwrap();
        registry
            .upsert_batch(&gen2, 0, vec![row("fog", "storm", 0, 1.0, BlendMode::Add, 5.0)])
            .unwrap();
        registry
            .upsert_batch(&visual, 0, vec![row("fog", "storm", 0, 1.0, BlendMode::Add, 7.0)])
            .unwrap();
        let storm = LayerName::new("storm").unwrap();
        let removed: Vec<_> = registry
            .remove_named(&gen1, &storm)
            .into_iter()
            .map(|(target, _)| target)
            .collect();
        assert_eq!(removed, ["fog", "wind"]);
        assert!(registry.remove_named(&gen1, &storm).is_empty());
        // Other generations and tiers keep their same-named layers.
        assert_eq!(registry.fold(&"fog".into(), 0.0).unwrap(), 12.0);
        let removed: Vec<_> = registry
            .remove_owner(&gen1)
            .into_iter()
            .map(|(target, name, _)| (target, name.as_str().to_owned()))
            .collect();
        assert_eq!(removed, [("wind".to_owned(), "calm".to_owned())]);
        assert!(!registry.has_layers(&"wind".into()));
        assert_eq!(registry.len(), 2);
        assert_eq!(registry.owner_len(&gen1), 0);
        registry.remove_owner(&gen2);
        registry.remove_owner(&visual);
        assert!(registry.is_empty());
        assert!(!registry.has_layers(&"fog".into()));
    }

    #[test]
    fn layer_names_are_bounded() {
        assert!(LayerName::new("dust-storm.v2:a_b").is_ok());
        for bad in ["", "has space", "slash/no", "ünï", &"x".repeat(65)] {
            assert_eq!(LayerName::new(bad), Err(ModifierError::InvalidName));
        }
        assert!(LayerName::new("x".repeat(64)).is_ok());
    }
}
