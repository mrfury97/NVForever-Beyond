//! What `nvse_jip14` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use std::sync::Arc;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use crate::data::EffectItem;
use fnv_sim::FormId;

/// Projection target requested by `ProjectExtraCamera` [documented: ProjectExtraCamera; design].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtraCameraTarget {
    /// A named 3D geometry block (`NiTriShape`/`NiTriStrips`) on `reference`'s drawn model.
    Geometry { reference: FormId, node: String },
    /// A UI image tile path (originally prefixed with `*` in `targetGeometry`, stored
    /// without the leading `*`).
    UiTile { path: String },
}

/// An attached named extra camera (`AttachExtraCamera`) [documented: AttachExtraCamera; design].
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraCamera {
    /// Caller-supplied camera name (case-preserving; stored under its ASCII lowercase key).
    pub name: String,
    /// Calling reference that owns `parent_node`.
    pub reference: FormId,
    /// Optional parent node name on `reference`'s 3D model (`None` anchors at the root).
    pub parent_node: Option<String>,
    /// Most recent valid projection request for this camera, if any.
    pub projection: Option<ExtraCameraProjection>,
    /// Monotonic revision bumped whenever attach or projection parameters change.
    pub revision: u64,
}

/// Active projection parameters for a named extra camera (`ProjectExtraCamera`)
/// [documented: ProjectExtraCamera; design].
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraCameraProjection {
    pub target: ExtraCameraTarget,
    /// Clamped field-of-view angle in degrees (`EXTRA_CAMERA_MIN_FOV_DEG..=EXTRA_CAMERA_MAX_FOV_DEG`).
    pub fov_deg: f32,
    /// Clamped square pixel resolution (`EXTRA_CAMERA_MIN_PX..=EXTRA_CAMERA_MAX_PX`).
    pub pixel_size: u32,
    /// Non-zero `grayscale` flag from `ProjectExtraCamera`.
    pub grayscale: bool,
    /// Monotonic update sequence for engine change detection.
    pub sequence: u64,
}

/// A primitive a script gave or changed: sphere or box (or a collision plane), half
/// extents (a sphere's radius first).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScriptPrimitive {
    /// 1 box, 2 sphere, 3 plane [documented: AddPrimitive].
    pub shape: u8,
    pub bounds: [f32; 3],
}

#[derive(Debug, Default)]
pub struct Jip14State {
    /// AddNewEffect's entries, by magic item: those put at the top (newest first) and
    /// those appended.
    pub added_effects: BTreeMap<FormId, (Vec<EffectItem>, Vec<EffectItem>)>,
    /// Signed script-level `[magnitude, area, duration]` trait overrides for `AddNewEffect`
    /// slots, keyed by `(item, back, at)` so `SetNthEffectTraitNumeric` preserves negative
    /// values while `EffectItem` keeps unsigned fields [observed:
    /// `w6d2_05_nth_effect_traits_and_base_edges`; design].
    pub added_effect_traits: BTreeMap<(FormId, bool, usize), [f64; 3]>,
    /// AddPrimitive's primitives and SetPrimitiveBound's changes, by reference.
    pub primitives: BTreeMap<FormId, ScriptPrimitive>,
    /// SetRefrModelPath's models (`None`: the base's again), by reference.
    pub ref_models: BTreeMap<FormId, Option<String>>,
    /// SetVATSTargetable 0's actors, for the session [documented: "targetable again once
    /// a saved game is loaded"].
    pub vats_off: BTreeSet<FormId>,
    /// The engine's VATS targets while VATS is up.
    pub vats_targets: Vec<FormId>,
    /// SetNoGunWobble's actors.
    pub no_wobble: BTreeSet<FormId>,
    /// The projectiles' fuses (seconds left) as the engine tells them, and the scripts'
    /// new fuses for it.
    pub fuses: BTreeMap<FormId, f32>,
    pub fuse_sets: Vec<(FormId, f32)>,
    /// SetAnimSequenceFrequency's frequencies, by reference and lower-case sequence ("*":
    /// every sequence).
    pub anim_freq: BTreeMap<(FormId, String), f32>,
    /// The item whose script runs now (its holder and base), for GetSelfAsInventoryRef.
    pub item_running: Option<(FormId, FormId)>,
    /// The drawn objects' sequence names (lower case), as the engine tells them.
    pub sequences: BTreeMap<FormId, Vec<String>>,
    /// Transient one-shot `UpdatePlayer3D` request for the engine's player body rebuild
    /// (not saved) [design].
    pub update_player_3d: bool,
    /// Attached named extra cameras (`AttachExtraCamera` / `ProjectExtraCamera`), keyed
    /// by ASCII lowercase camera name; session-transient (cleared on restore/new game)
    /// [documented: AttachExtraCamera, ProjectExtraCamera; design].
    pub extra_cameras: BTreeMap<String, ExtraCamera>,
    /// Monotonic counter incremented on any extra-camera attach, detach, projection
    /// update, or clear [design].
    pub extra_camera_revision: u64,
    /// Unique lifetime token for this `Game` instance so engine consumers can detect
    /// game/save replacement even when camera names match across sessions [design].
    pub extra_camera_session: Arc<()>,
}

impl<'a> Game<'a> {
    /// A magic item's effects as scripts list them: AddNewEffect's at the top, newest
    /// first, the record's RemoveNthEffect left, AddNewEffect's appended. Every
    /// Nth-effect function indexes this list (`EffectSlot`, #2016).
    pub fn effect_list(&self, item: FormId) -> std::borrow::Cow<'a, [EffectItem]> {
        let data: &'a crate::data::GameData = self.data;
        let own = data.effect_items.get(&self.unclone(item)).map(Vec::as_slice).unwrap_or(&[]);
        let added = self.other.jip14.added_effects.get(&item);
        if added.is_none() && !self.other.jip11.removed_effects.contains_key(&item) {
            return std::borrow::Cow::Borrowed(own);
        }
        let kept = self.effect_indices(item).into_iter().map(|i| own[i].clone());
        match added {
            None => std::borrow::Cow::Owned(kept.collect()),
            Some((front, back)) => std::borrow::Cow::Owned(front.iter().rev().cloned().chain(kept).chain(back.iter().cloned()).collect()),
        }
    }

    /// A magic item's effects as they are applied: the record's at their own places (the
    /// active effects keep a record index), then AddNewEffect's [decision: the order the
    /// effects take hold in is not the list's].
    pub fn applied_effects(&self, item: FormId) -> std::borrow::Cow<'a, [EffectItem]> {
        let data: &'a crate::data::GameData = self.data;
        let own = data.effect_items.get(&self.unclone(item)).map(Vec::as_slice).unwrap_or(&[]);
        match self.other.jip14.added_effects.get(&item) {
            None => std::borrow::Cow::Borrowed(own),
            Some((front, back)) => std::borrow::Cow::Owned(own.iter().chain(front.iter().rev()).chain(back).cloned().collect()),
        }
    }
}

impl crate::game::Game<'_> {
    /// A reference's primitive as the scripts left it, if they gave or changed one:
    /// whether a sphere and its half extents.
    pub fn script_primitive(&self, r: FormId) -> Option<(bool, [f32; 3])> {
        self.other.jip14.primitives.get(&r).filter(|p| p.shape != 3).map(|p| (p.shape == 2, p.bounds))
    }
}
