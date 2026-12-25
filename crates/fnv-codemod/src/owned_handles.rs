//! Generation-scoped owned resources (code-mod API 0.2).
//!
//! A guest never sees a backend ID. It receives an opaque, monotonic token
//! tagged with its [`HandleKind`]; every use re-checks the caller's owner
//! scope (which includes its generation) and the kind. Releases and owner
//! retirement tear resources down in reverse dependency order.

use crate::modifiers::OwnerScope;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::num::NonZeroU64;

/// An opaque, never-reused handle token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HandleToken(NonZeroU64);

impl HandleToken {
    /// Rebuild a token from guest input. Zero is never a valid token.
    pub fn new(raw: u64) -> Option<Self> {
        NonZeroU64::new(raw).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0.get()
    }
}

impl fmt::Display for HandleToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Owned resource categories, matching WIT `modifier-types.handle-kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HandleKind {
    Light,
    Beam,
    Rope,
    ParticleEmitter,
    Decal,
    MeshInstance,
    Sound,
    InputBinding,
    Tether,
    RuntimeForm,
    WorldReference,
    LeveledListInjection,
    Animation,
    AttachedProp,
    AiOrder,
    EncounterSpawner,
    DialogueTree,
    Vehicle,
    HudElement,
    Projectile,
    ActivatorPrompt,
    Quest,
    MapMarker,
    Recipe,
    Vendor,
    Note,
    Terminal,
    StatusEffect,
    VehicleJoint,
    ReplicatedEntity,
    InteriorCell,
    DoorPortal,
    NavmeshRegion,
    PostShader,
    RenderCamera,
    HudRtt,
    SkinnedRig,
    UiPanel,
    SimAgent,
    PoseClaim,
    MovementClaim,
    PhysicalRig,
    RadioStation,
    MusicStems,
    VatsPart,
    Cutscene,
    Destructible,
    DynamicTexture,
    ProceduralMesh,
    WebSocket,
    Worldspace,
    WorldCell,
    StaticChunk,
    Heightfield,
    LightingVolume,
    StaticBatch,
    ReflectionProbe,
    RigHitProxy,
    DialogueScene,
}

impl HandleKind {
    pub const ALL: [Self; 59] = [
        Self::Light,
        Self::Beam,
        Self::Rope,
        Self::ParticleEmitter,
        Self::Decal,
        Self::MeshInstance,
        Self::Sound,
        Self::InputBinding,
        Self::Tether,
        Self::RuntimeForm,
        Self::WorldReference,
        Self::LeveledListInjection,
        Self::Animation,
        Self::AttachedProp,
        Self::AiOrder,
        Self::EncounterSpawner,
        Self::DialogueTree,
        Self::Vehicle,
        Self::HudElement,
        Self::Projectile,
        Self::ActivatorPrompt,
        Self::Quest,
        Self::MapMarker,
        Self::Recipe,
        Self::Vendor,
        Self::Note,
        Self::Terminal,
        Self::StatusEffect,
        Self::VehicleJoint,
        Self::ReplicatedEntity,
        Self::InteriorCell,
        Self::DoorPortal,
        Self::NavmeshRegion,
        Self::PostShader,
        Self::RenderCamera,
        Self::HudRtt,
        Self::SkinnedRig,
        Self::UiPanel,
        Self::SimAgent,
        Self::PoseClaim,
        Self::MovementClaim,
        Self::PhysicalRig,
        Self::RadioStation,
        Self::MusicStems,
        Self::VatsPart,
        Self::Cutscene,
        Self::Destructible,
        Self::DynamicTexture,
        Self::ProceduralMesh,
        Self::WebSocket,
        Self::Worldspace,
        Self::WorldCell,
        Self::StaticChunk,
        Self::Heightfield,
        Self::LightingVolume,
        Self::StaticBatch,
        Self::ReflectionProbe,
        Self::RigHitProxy,
        Self::DialogueScene,
    ];

    /// WIT spelling.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Beam => "beam",
            Self::Rope => "rope",
            Self::ParticleEmitter => "particle-emitter",
            Self::Decal => "decal",
            Self::MeshInstance => "mesh-instance",
            Self::Sound => "sound",
            Self::InputBinding => "input-binding",
            Self::Tether => "tether",
            Self::RuntimeForm => "runtime-form",
            Self::WorldReference => "world-reference",
            Self::LeveledListInjection => "leveled-list-injection",
            Self::Animation => "animation",
            Self::AttachedProp => "attached-prop",
            Self::AiOrder => "ai-order",
            Self::EncounterSpawner => "encounter-spawner",
            Self::DialogueTree => "dialogue-tree",
            Self::Vehicle => "vehicle",
            Self::HudElement => "hud-element",
            Self::Projectile => "projectile",
            Self::ActivatorPrompt => "activator-prompt",
            Self::Quest => "quest",
            Self::MapMarker => "map-marker",
            Self::Recipe => "recipe",
            Self::Vendor => "vendor",
            Self::Note => "note",
            Self::Terminal => "terminal",
            Self::StatusEffect => "status-effect",
            Self::VehicleJoint => "vehicle-joint",
            Self::ReplicatedEntity => "replicated-entity",
            Self::InteriorCell => "interior-cell",
            Self::DoorPortal => "door-portal",
            Self::NavmeshRegion => "navmesh-region",
            Self::PostShader => "post-shader",
            Self::RenderCamera => "render-camera",
            Self::HudRtt => "hud-rtt",
            Self::SkinnedRig => "skinned-rig",
            Self::UiPanel => "ui-panel",
            Self::SimAgent => "sim-agent",
            Self::PoseClaim => "pose-claim",
            Self::MovementClaim => "movement-claim",
            Self::PhysicalRig => "physical-rig",
            Self::RadioStation => "radio-station",
            Self::MusicStems => "music-stems",
            Self::VatsPart => "vats-part",
            Self::Cutscene => "cutscene",
            Self::Destructible => "destructible",
            Self::DynamicTexture => "dynamic-texture",
            Self::ProceduralMesh => "procedural-mesh",
            Self::WebSocket => "web-socket",
            Self::Worldspace => "worldspace",
            Self::WorldCell => "world-cell",
            Self::StaticChunk => "static-chunk",
            Self::Heightfield => "heightfield",
            Self::LightingVolume => "lighting-volume",
            Self::StaticBatch => "static-batch",
            Self::ReflectionProbe => "reflection-probe",
            Self::RigHitProxy => "rig-hit-proxy",
            Self::DialogueScene => "dialogue-scene",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The engine domain that owns cleanup for this kind.
    pub const fn domain(self) -> CleanupDomain {
        match self {
            Self::Light | Self::Beam | Self::Rope | Self::ParticleEmitter | Self::Decal
            | Self::MeshInstance | Self::PostShader | Self::RenderCamera | Self::HudRtt
            | Self::DynamicTexture | Self::ProceduralMesh | Self::StaticBatch
            | Self::ReflectionProbe => CleanupDomain::Render,
            Self::Sound | Self::RadioStation | Self::MusicStems => CleanupDomain::Audio,
            Self::InputBinding | Self::Cutscene => CleanupDomain::Input,
            Self::Tether | Self::Destructible => CleanupDomain::Physics,
            Self::RuntimeForm
            | Self::WorldReference
            | Self::LeveledListInjection
            | Self::Quest
            | Self::MapMarker
            | Self::Recipe
            | Self::Vendor
            | Self::Note
            | Self::StatusEffect => CleanupDomain::Content,
            Self::Animation
            | Self::AttachedProp
            | Self::SkinnedRig
            | Self::PoseClaim
            | Self::MovementClaim
            | Self::PhysicalRig
            | Self::RigHitProxy => CleanupDomain::Animation,
            Self::AiOrder | Self::EncounterSpawner => CleanupDomain::Ai,
            Self::DialogueTree | Self::ActivatorPrompt | Self::DialogueScene => {
                CleanupDomain::Dialogue
            }
            Self::Vehicle | Self::VehicleJoint => CleanupDomain::Vehicle,
            Self::HudElement | Self::Terminal | Self::UiPanel => CleanupDomain::Ui,
            Self::Projectile | Self::VatsPart => CleanupDomain::Combat,
            Self::ReplicatedEntity => CleanupDomain::CoopNet,
            Self::InteriorCell
            | Self::DoorPortal
            | Self::NavmeshRegion
            | Self::Worldspace
            | Self::WorldCell
            | Self::StaticChunk
            | Self::Heightfield
            | Self::LightingVolume => CleanupDomain::WorldBuilder,
            Self::SimAgent | Self::WebSocket => CleanupDomain::Gameplay,
        }
    }
}

impl fmt::Display for HandleKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The subsystem that retires a resource at its next safe boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CleanupDomain {
    Render,
    Audio,
    Input,
    Physics,
    Content,
    Animation,
    Ai,
    Dialogue,
    Vehicle,
    Ui,
    Combat,
    CoopNet,
    WorldBuilder,
    Gameplay,
}

/// A backend registration behind a token. `backend` is private to the
/// owning domain's adapter and never crosses the guest boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OwnedResource {
    pub kind: HandleKind,
    pub domain: CleanupDomain,
    pub backend: u64,
}

impl OwnedResource {
    pub const fn new(kind: HandleKind, backend: u64) -> Self {
        Self {
            kind,
            domain: kind.domain(),
            backend,
        }
    }
}

/// One owned record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedEntry {
    pub owner: OwnerScope,
    pub resource: OwnedResource,
    pub depends_on: BTreeSet<HandleToken>,
}

/// Registry limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandleQuotas {
    pub per_owner: usize,
    pub global: usize,
    pub dependencies: usize,
}

impl Default for HandleQuotas {
    fn default() -> Self {
        Self {
            per_owner: 1024,
            global: 16_384,
            dependencies: 16,
        }
    }
}

/// Why a handle operation was refused. The registry is unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleError {
    /// Unknown, stale, foreign or kind-mismatched token.
    NotFound,
    /// A dependency is unknown or belongs to another owner.
    InvalidDependency,
    /// The edge would form a cycle.
    Cycle,
    TooManyDependencies,
    OwnerQuota,
    GlobalQuota,
    Exhausted,
}

impl fmt::Display for HandleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFound => "handle is not owned by this mod",
            Self::InvalidDependency => "dependency is not owned by the same mod scope",
            Self::Cycle => "dependency would form a cycle",
            Self::TooManyDependencies => "too many handle dependencies",
            Self::OwnerQuota => "the mod's handle quota is exhausted",
            Self::GlobalQuota => "the global handle quota is exhausted",
            Self::Exhausted => "handle tokens are exhausted",
        })
    }
}

impl std::error::Error for HandleError {}

/// A released record in teardown order.
pub type Released = (HandleToken, OwnedEntry);

/// Owned records indexed by token and owner.
#[derive(Clone, Debug)]
pub struct OwnedHandleRegistry {
    last: u64,
    by_token: BTreeMap<HandleToken, OwnedEntry>,
    by_owner: BTreeMap<OwnerScope, BTreeSet<HandleToken>>,
    quotas: HandleQuotas,
}

impl Default for OwnedHandleRegistry {
    fn default() -> Self {
        Self::new(HandleQuotas::default())
    }
}

impl OwnedHandleRegistry {
    pub fn new(quotas: HandleQuotas) -> Self {
        Self {
            last: 0,
            by_token: BTreeMap::new(),
            by_owner: BTreeMap::new(),
            quotas,
        }
    }

    /// Start minting after `last`. Tests use this to exercise exhaustion.
    #[cfg(test)]
    fn with_last_token(mut self, last: u64) -> Self {
        self.last = last;
        self
    }

    pub fn len(&self) -> usize {
        self.by_token.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_token.is_empty()
    }

    pub fn owner_len(&self, owner: &OwnerScope) -> usize {
        self.by_owner.get(owner).map_or(0, BTreeSet::len)
    }

    pub fn owner_kind_len(&self, owner: &OwnerScope, kind: HandleKind) -> usize {
        self.by_owner.get(owner).map_or(0, |tokens| {
            tokens
                .iter()
                .filter(|t| {
                    self.by_token
                        .get(t)
                        .is_some_and(|e| e.resource.kind == kind)
                })
                .count()
        })
    }

    /// The owner's handles of one kind with their backend values, in token order.
    pub fn owner_kind_backends(&self, owner: &OwnerScope, kind: HandleKind) -> Vec<(HandleToken, u64)> {
        self.by_owner.get(owner).map_or_else(Vec::new, |tokens| {
            tokens
                .iter()
                .filter_map(|t| {
                    self.by_token
                        .get(t)
                        .filter(|e| e.resource.kind == kind)
                        .map(|e| (*t, e.resource.backend))
                })
                .collect()
        })
    }

    pub fn kind_len(&self, kind: HandleKind) -> usize {
        self.by_token
            .values()
            .filter(|e| e.resource.kind == kind)
            .count()
    }

    /// Aggregated live handle counts grouped by `(mod_id, HandleKind)` in deterministic order.
    pub fn counts_by_owner_kind(&self) -> BTreeMap<(String, HandleKind), usize> {
        let mut counts = BTreeMap::new();
        for entry in self.by_token.values() {
            *counts
                .entry((entry.owner.mod_id.to_string(), entry.resource.kind))
                .or_insert(0) += 1;
        }
        counts
    }

    /// Register a resource that depends on existing handles of the same owner.
    pub fn insert(
        &mut self,
        owner: &OwnerScope,
        resource: OwnedResource,
        depends_on: BTreeSet<HandleToken>,
    ) -> Result<HandleToken, HandleError> {
        if depends_on.len() > self.quotas.dependencies {
            return Err(HandleError::TooManyDependencies);
        }
        if depends_on
            .iter()
            .any(|dep| self.by_token.get(dep).is_none_or(|entry| entry.owner != *owner))
        {
            return Err(HandleError::InvalidDependency);
        }
        if self.owner_len(owner) >= self.quotas.per_owner {
            return Err(HandleError::OwnerQuota);
        }
        if self.by_token.len() >= self.quotas.global {
            return Err(HandleError::GlobalQuota);
        }
        let next = self.last.checked_add(1).ok_or(HandleError::Exhausted)?;
        let token = HandleToken::new(next).ok_or(HandleError::Exhausted)?;
        self.last = next;
        self.restore(
            token,
            OwnedEntry {
                owner: owner.clone(),
                resource,
                depends_on,
            },
        );
        Ok(token)
    }

    /// Add an edge `token -> dependency` between two handles of `owner`.
    pub fn add_dependency(
        &mut self,
        owner: &OwnerScope,
        token: HandleToken,
        dependency: HandleToken,
    ) -> Result<(), HandleError> {
        let entry = self
            .by_token
            .get(&token)
            .filter(|e| e.owner == *owner)
            .ok_or(HandleError::NotFound)?;
        if !self
            .by_token
            .get(&dependency)
            .is_some_and(|e| e.owner == *owner)
        {
            return Err(HandleError::InvalidDependency);
        }
        if entry.depends_on.contains(&dependency) {
            return Ok(());
        }
        if entry.depends_on.len() >= self.quotas.dependencies {
            return Err(HandleError::TooManyDependencies);
        }
        // `dependency` must not already reach `token`.
        if dependency == token || self.reaches(dependency, token) {
            return Err(HandleError::Cycle);
        }
        self.by_token
            .get_mut(&token)
            .expect("checked entry")
            .depends_on
            .insert(dependency);
        Ok(())
    }

    fn reaches(&self, from: HandleToken, to: HandleToken) -> bool {
        let mut stack = vec![from];
        let mut seen = BTreeSet::new();
        while let Some(current) = stack.pop() {
            if current == to {
                return true;
            }
            if seen.insert(current) {
                if let Some(entry) = self.by_token.get(&current) {
                    stack.extend(entry.depends_on.iter().copied());
                }
            }
        }
        false
    }

    /// Look up a handle as `owner`. Stale, foreign and kind-mismatched
    /// handles are all `NotFound`, so a probe learns nothing.
    pub fn get(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        kind: HandleKind,
    ) -> Result<&OwnedEntry, HandleError> {
        self.by_token
            .get(&token)
            .filter(|e| e.owner == *owner && e.resource.kind == kind)
            .ok_or(HandleError::NotFound)
    }

    /// Release a handle and every handle of the same owner that depends on
    /// it, dependents first.
    pub fn release(
        &mut self,
        owner: &OwnerScope,
        token: HandleToken,
        kind: HandleKind,
    ) -> Result<Vec<Released>, HandleError> {
        self.get(owner, token, kind)?;
        let mut closure = BTreeSet::from([token]);
        loop {
            let before = closure.len();
            for token in self.by_owner.get(owner).into_iter().flatten() {
                if self.by_token[token]
                    .depends_on
                    .iter()
                    .any(|dep| closure.contains(dep))
                {
                    closure.insert(*token);
                }
            }
            if closure.len() == before {
                break;
            }
        }
        Ok(self.remove_in_order(owner, closure))
    }

    /// Release a handle owned by `owner` without requiring the caller to know
    /// its [`HandleKind`]. Used when an engine adapter reports that a transient
    /// resource (e.g. a finished one-shot sound or expired decal) has completed.
    /// Unknown, stale, or already-released tokens are ignored cleanly.
    pub fn release_any(&mut self, owner: &OwnerScope, token: HandleToken) -> Vec<Released> {
        let Some(kind) = self
            .by_token
            .get(&token)
            .filter(|entry| entry.owner == *owner)
            .map(|entry| entry.resource.kind)
        else {
            return Vec::new();
        };
        self.release(owner, token, kind).unwrap_or_default()
    }

    /// Remove every handle `owner` holds in deterministic teardown order.
    pub fn retire_owner(&mut self, owner: &OwnerScope) -> Vec<Released> {
        let tokens = self.by_owner.get(owner).cloned().unwrap_or_default();
        self.remove_in_order(owner, tokens)
    }

    /// Teardown order: a handle leaves only after every remaining handle
    /// that depends on it; among ready handles the newest token goes first.
    fn remove_in_order(&mut self, owner: &OwnerScope, tokens: BTreeSet<HandleToken>) -> Vec<Released> {
        let mut dependents: BTreeMap<HandleToken, usize> =
            tokens.iter().map(|token| (*token, 0)).collect();
        for token in &tokens {
            for dep in &self.by_token[token].depends_on {
                if let Some(count) = dependents.get_mut(dep) {
                    *count += 1;
                }
            }
        }
        let mut ready: BTreeSet<HandleToken> = dependents
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(token, _)| *token)
            .collect();
        let mut out = Vec::with_capacity(tokens.len());
        while let Some(token) = ready.pop_last() {
            let entry = self.by_token.remove(&token).expect("owned token");
            for dep in &entry.depends_on {
                if let Some(count) = dependents.get_mut(dep) {
                    *count -= 1;
                    if *count == 0 {
                        ready.insert(*dep);
                    }
                }
            }
            out.push((token, entry));
        }
        debug_assert_eq!(out.len(), tokens.len(), "owned handle graph is acyclic");
        if let Some(set) = self.by_owner.get_mut(owner) {
            for (token, _) in &out {
                set.remove(token);
            }
            if set.is_empty() {
                self.by_owner.remove(owner);
            }
        }
        out
    }

    /// Reinsert a released entry under its original token. Used to roll back
    /// a staged release; never mints or reuses a token.
    pub(crate) fn restore(&mut self, token: HandleToken, entry: OwnedEntry) {
        self.by_owner
            .entry(entry.owner.clone())
            .or_default()
            .insert(token);
        self.by_token.insert(token, entry);
    }

    /// Remove an uncommitted handle minted in the current transaction.
    /// The monotonic token counter is never decremented so tokens are never reused.
    pub(crate) fn remove_uncommitted(&mut self, owner: &OwnerScope, token: HandleToken) {
        if self.by_token.get(&token).is_some_and(|e| e.owner == *owner) {
            self.by_token.remove(&token);
            if let Some(set) = self.by_owner.get_mut(owner) {
                set.remove(&token);
                if set.is_empty() {
                    self.by_owner.remove(owner);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modifiers::{InstanceGeneration, SessionEpoch, TierKind};

    fn owner(id: &str, generation: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            id,
            InstanceGeneration(generation),
            TierKind::Gameplay,
        )
    }

    fn light(backend: u64) -> OwnedResource {
        OwnedResource::new(HandleKind::Light, backend)
    }

    fn tokens(released: &[Released]) -> Vec<u64> {
        released.iter().map(|(token, _)| token.get()).collect()
    }

    #[test]
    fn tokens_are_monotonic_nonzero_and_never_reused() {
        let mut registry = OwnedHandleRegistry::default();
        let m = owner("m", 1);
        let a = registry.insert(&m, light(10), BTreeSet::new()).unwrap();
        let b = registry.insert(&m, light(11), BTreeSet::new()).unwrap();
        assert_eq!((a.get(), b.get()), (1, 2));
        registry.release(&m, b, HandleKind::Light).unwrap();
        let c = registry.insert(&m, light(12), BTreeSet::new()).unwrap();
        assert_eq!(c.get(), 3);
        assert_eq!(HandleToken::new(0), None);

        let mut full = OwnedHandleRegistry::default().with_last_token(u64::MAX - 1);
        assert_eq!(full.insert(&m, light(1), BTreeSet::new()).unwrap().get(), u64::MAX);
        assert_eq!(
            full.insert(&m, light(2), BTreeSet::new()),
            Err(HandleError::Exhausted)
        );
        assert_eq!(full.len(), 1);
    }

    #[test]
    fn stale_foreign_and_mismatched_handles_are_not_found() {
        let mut registry = OwnedHandleRegistry::default();
        let gen1 = owner("m", 1);
        let gen2 = owner("m", 2);
        let other = owner("other", 1);
        let visual = gen1.with_tier(TierKind::Visual);
        let token = registry.insert(&gen1, light(7), BTreeSet::new()).unwrap();
        assert!(registry.get(&gen1, token, HandleKind::Light).is_ok());
        for (who, kind) in [
            (&gen2, HandleKind::Light),
            (&other, HandleKind::Light),
            (&visual, HandleKind::Light),
            (&gen1, HandleKind::Beam),
        ] {
            assert_eq!(registry.get(who, token, kind), Err(HandleError::NotFound));
            assert_eq!(registry.release(who, token, kind), Err(HandleError::NotFound));
        }
        assert_eq!(
            registry.get(&gen1, HandleToken::new(99).unwrap(), HandleKind::Light),
            Err(HandleError::NotFound)
        );
        assert_eq!(tokens(&registry.release(&gen1, token, HandleKind::Light).unwrap()), [1]);
        assert_eq!(
            registry.release(&gen1, token, HandleKind::Light),
            Err(HandleError::NotFound)
        );
    }

    #[test]
    fn dependency_edges_stay_scope_local_bounded_and_acyclic() {
        let mut registry = OwnedHandleRegistry::new(HandleQuotas {
            per_owner: 8,
            global: 8,
            dependencies: 2,
        });
        let m = owner("m", 1);
        let other = owner("other", 1);
        let a = registry.insert(&m, light(1), BTreeSet::new()).unwrap();
        let b = registry.insert(&m, light(2), BTreeSet::from([a])).unwrap();
        let c = registry.insert(&m, light(3), BTreeSet::from([b])).unwrap();
        let foreign = registry.insert(&other, light(4), BTreeSet::new()).unwrap();
        assert_eq!(
            registry.insert(&m, light(5), BTreeSet::from([foreign])),
            Err(HandleError::InvalidDependency)
        );
        assert_eq!(
            registry.insert(&m, light(5), BTreeSet::from([HandleToken::new(77).unwrap()])),
            Err(HandleError::InvalidDependency)
        );
        assert_eq!(registry.add_dependency(&m, a, c), Err(HandleError::Cycle));
        assert_eq!(registry.add_dependency(&m, a, a), Err(HandleError::Cycle));
        assert_eq!(
            registry.add_dependency(&m, a, foreign),
            Err(HandleError::InvalidDependency)
        );
        assert_eq!(
            registry.add_dependency(&other, a, b),
            Err(HandleError::NotFound)
        );
        registry.add_dependency(&m, c, a).unwrap();
        let d = registry.insert(&m, light(6), BTreeSet::new()).unwrap();
        assert_eq!(
            registry.add_dependency(&m, c, d),
            Err(HandleError::TooManyDependencies)
        );
        assert_eq!(
            registry.insert(&m, light(7), BTreeSet::from([a, b, c])),
            Err(HandleError::TooManyDependencies)
        );
    }

    #[test]
    fn release_cascades_to_dependents_first() {
        let mut registry = OwnedHandleRegistry::default();
        let m = owner("m", 1);
        let base = registry.insert(&m, light(1), BTreeSet::new()).unwrap();
        let beam = registry
            .insert(&m, OwnedResource::new(HandleKind::Beam, 2), BTreeSet::from([base]))
            .unwrap();
        let unrelated = registry.insert(&m, light(3), BTreeSet::new()).unwrap();
        let tail = registry
            .insert(&m, OwnedResource::new(HandleKind::Rope, 4), BTreeSet::from([beam]))
            .unwrap();
        let released = registry.release(&m, base, HandleKind::Light).unwrap();
        assert_eq!(tokens(&released), [tail.get(), beam.get(), base.get()]);
        assert!(registry.get(&m, unrelated, HandleKind::Light).is_ok());
        assert_eq!(registry.owner_len(&m), 1);
    }

    #[test]
    fn retire_owner_tears_down_in_reverse_dependency_order_with_token_tie_breaks() {
        let mut registry = OwnedHandleRegistry::default();
        let m = owner("m", 1);
        let keep = owner("m", 2);
        let one = registry.insert(&m, light(1), BTreeSet::new()).unwrap(); // 1
        let two = registry.insert(&m, light(2), BTreeSet::new()).unwrap(); // 2
        let three = registry.insert(&m, light(3), BTreeSet::from([one])).unwrap(); // 3
        let four = registry.insert(&m, light(4), BTreeSet::new()).unwrap(); // 4
        registry.add_dependency(&m, one, four).unwrap(); // 3 -> 1 -> 4
        let survivor = registry.insert(&keep, light(5), BTreeSet::new()).unwrap();
        let _ = (two, three);
        let order = tokens(&registry.retire_owner(&m));
        // 3 first (nothing depends on it, highest ready), then 2, then 1, then 4.
        assert_eq!(order, [3, 2, 1, 4]);
        assert!(registry.retire_owner(&m).is_empty());
        assert_eq!(registry.len(), 1);
        assert!(registry.get(&keep, survivor, HandleKind::Light).is_ok());
        let again = tokens(&registry.retire_owner(&keep));
        assert_eq!(again, [5]);
        assert!(registry.is_empty());
    }

    #[test]
    fn quotas_are_enforced_before_minting() {
        let mut registry = OwnedHandleRegistry::new(HandleQuotas {
            per_owner: 1,
            global: 2,
            dependencies: 4,
        });
        let a = owner("a", 1);
        let b = owner("b", 1);
        let c = owner("c", 1);
        registry.insert(&a, light(1), BTreeSet::new()).unwrap();
        assert_eq!(
            registry.insert(&a, light(2), BTreeSet::new()),
            Err(HandleError::OwnerQuota)
        );
        registry.insert(&b, light(3), BTreeSet::new()).unwrap();
        assert_eq!(
            registry.insert(&c, light(4), BTreeSet::new()),
            Err(HandleError::GlobalQuota)
        );
        // Refused inserts never consume a token.
        registry.retire_owner(&b);
        assert_eq!(registry.insert(&c, light(5), BTreeSet::new()).unwrap().get(), 3);
    }

    #[test]
    fn every_kind_has_a_cleanup_domain_and_round_trips_its_name() {
        assert_eq!(HandleKind::ALL.len(), 59);
        for kind in HandleKind::ALL {
            assert_eq!(HandleKind::from_name(kind.name()), Some(kind));
            assert_eq!(OwnedResource::new(kind, 0).domain, kind.domain());
        }
    }
}
