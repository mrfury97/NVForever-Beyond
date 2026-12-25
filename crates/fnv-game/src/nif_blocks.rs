//! JIP's NIF block functions (N6 of docs/handoff/nvse-next-batch.md;
//! docs/design/nif-blocks.md) [documented: their pages; observed: the peer's nif-blocks
//! set in the original game]. The nodes are the engine's; the game keeps a mirror of the
//! node tree of every reference a script asked about, filled by the engine each frame
//! (`SceneMirror::set_tree`), and queues the scripts' changes for the engine
//! (`SceneMirror::take_edits`). A change shows in the mirror at once [observed: a set
//! reads back in the same frame]. No memory layout of the original is used: nodes are
//! known by name, as on the pages (extender-compat.md §5.8).

use crate::game::Game;
use fnv_script::vm::{ArrayKind, XKey, XVal};
use fnv_sim::FormId;
use std::collections::{HashMap, HashSet};

/// A concrete player model, or the ordinary reference model. In a script query,
/// `Reference` keeps the backend's existing third-person default (spec note #2387).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ModelView {
    #[default]
    Reference,
    ThirdPerson,
    FirstPerson,
}

/// Where a reference's model stands for what waits on it ([`SceneMirror::model_state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelState {
    /// The engine has not told it yet: it is still being read or built.
    Loading,
    /// Its tree is told.
    Told,
    /// The engine said it will not come.
    Missing,
}

/// One node as the scripts see it.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneNode {
    pub name: String,
    pub parent: Option<usize>,
    /// Local translation (game units), rotation (degrees, X Y Z extrinsic) and scale. The
    /// angles are those of the transpose of the rotation the node is drawn with
    /// ([`drawn`]) [observed: GetNifBlockRotation of the 10mm pistol's ProjectileNode,
    /// 90 0 90, is its file matrix's rows taken as columns, the transpose of the drawn
    /// one; hypothesis: set angles are drawn the same way, as B42 True Leaning's lean
    /// right steps right and turns its nodes -18° about Y, a roll right only so (its
    /// `ln_B42Leaning.txt`); observer-checks.md 250].
    pub translation: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
    /// The NiAVObject flags; bit 0 hides it.
    pub flags: u32,
    /// A shape's NiMaterialProperty values in Get/SetMaterialPropertyValue's order:
    /// specular R G B, emissive R G B, glossiness, alpha, emissive mult [documented: the
    /// pages' value IDs 0-8]; `None` for a node or a shape without one.
    pub material: Option<[f32; 9]>,
    /// What else the engine tells of the node for JohnnyGuitar's NIF functions
    /// (`crate::nvse_jg_nif`); `None` when it told nothing more.
    pub info: Option<Box<NodeInfo>>,
}

/// Opaque identities supplied by the drawing backend. These are neither native
/// addresses nor core-owned handles; a backend validates both generations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SceneIdentity {
    pub model: u64,
    pub node: u64,
}

/// The publication available when an edit was queued. An unpublished model keeps
/// the original pending-name contract; a published model pins any late-node lookup.
/// A missing/disappeared model cannot regain authority through a future namesake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneTarget {
    Legacy,
    Missing,
    Model(u64),
    Node(SceneIdentity),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TargetedSceneEdit {
    pub edit: SceneEdit,
    pub target: SceneTarget,
}

/// Structural attachment registration, consumed separately from numeric node edits.
/// The target is captured when the script calls, before the drawing backend runs.
#[derive(Debug, Clone)]
pub struct AttachmentChange {
    pub reference: FormId,
    pub view: ModelView,
    pub target: String,
    pub model: String,
    pub mode: u8,
    pub captured: SceneTarget,
}

/// A node's drawn bound, particle system and render properties, as the engine tells them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeInfo {
    /// Actual drawn model/node lifetime, when published by an identity-aware host.
    /// This does not qualify any material, property or emitter metadata.
    pub identity: Option<SceneIdentity>,
    /// The bounding sphere of the node and what is under it, in the world: centre X Y Z
    /// and radius (GetNiBound).
    pub bound: Option<[f32; 4]>,
    /// A particle system's values by GetNiPSysModifierValue's IDs 0-19, then its spawn
    /// rate (20).
    pub emitter: Option<[f32; 21]>,
    /// A shape's NiAlphaProperty: flags, threshold.
    pub alpha: Option<[f32; 2]>,
    /// A shape's NiStencilProperty: flags, reference, mask.
    pub stencil: Option<[f32; 3]>,
}

/// A change a script made, for the engine to apply to the drawn nodes.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneEdit {
    /// The concrete player model selected when the edit was made. Kept with the
    /// request so a camera switch before consumption cannot redirect it.
    ForModel { view: ModelView, edit: Box<SceneEdit> },
    Translation { r: FormId, node: String, v: [f32; 3] },
    Rotation { r: FormId, node: String, v: [f32; 3] },
    Scale { r: FormId, node: String, v: f32 },
    Flags { r: FormId, node: String, flags: u32 },
    /// The flags of the `child`th child of `node` (0 first, in the order the engine told
    /// them), for a switch whose children are unnamed or share names (#2017).
    ChildFlags { r: FormId, node: String, child: usize, flags: u32 },
    Rename { r: FormId, node: String, to: String },
    Remove { r: FormId, node: String },
    /// A new empty node under `target`, or (`as_parent`) between `target` and its parent.
    Insert { r: FormId, target: String, name: String, as_parent: bool },
    /// A model's nodes under `target` (`model` under meshes).
    Attach { r: FormId, target: String, model: String },
    /// A light (LIGH `light`) as a new node `name` under `target`, at `offset` in that
    /// node's space (JIP's AttachLight, `crate::nvse_unlisted`).
    Light { r: FormId, target: String, name: String, light: FormId, offset: [f32; 3] },
    /// One NiMaterialProperty value of a shape (`id` 0-8, as in [`SceneNode::material`]).
    Material { r: FormId, node: String, id: usize, v: f32 },
    /// One NiAlphaProperty value of a shape (`item`: 0 blendEnable, 1 srcBlend,
    /// 2 dstBlend, 3 testEnable, 4 testMode, 5 threshold; JohnnyGuitar's
    /// SetAlphaPropertyValue, `crate::nvse_jg_nif`).
    AlphaProperty { r: FormId, node: String, item: usize, v: f32 },
    /// One NiStencilProperty value of a shape (`item`: 0 enable, 1 drawMode,
    /// 2 ref, 3 mask, 4 failAction, 5 zFailAction, 6 passAction, 7 testFunc;
    /// JohnnyGuitar's SetStencilPropertyValue, `crate::nvse_jg_nif`).
    StencilProperty { r: FormId, node: String, item: usize, v: f32 },
    /// A particle system's value by GetNiPSysModifierValue's IDs, 20 the spawn rate
    /// (`crate::nvse_jg_nif`).
    Particle { r: FormId, node: String, id: usize, v: f32 },
}

impl SceneEdit {
    /// Remove the queue's model tag; ordinary legacy edits use `Reference`.
    pub fn into_model(self) -> (ModelView, Self) {
        match self {
            Self::ForModel { view, edit } => (view, *edit),
            edit => (ModelView::Reference, edit),
        }
    }

    fn reference(&self) -> FormId {
        match self {
            Self::ForModel { edit, .. } => edit.reference(),
            Self::Translation { r, .. } | Self::Rotation { r, .. } | Self::Scale { r, .. }
            | Self::Flags { r, .. } | Self::ChildFlags { r, .. } | Self::Rename { r, .. }
            | Self::Remove { r, .. } | Self::Insert { r, .. } | Self::Attach { r, .. } | Self::Light { r, .. }
            | Self::Material { r, .. } | Self::AlphaProperty { r, .. } | Self::StencilProperty { r, .. }
            | Self::Particle { r, .. } => *r,
        }
    }
}

/// The mirror and the queued changes.
#[derive(Debug, Default)]
pub struct SceneMirror {
    code_mod_transitions: Option<Vec<(FormId, bool)>>,
    trees: HashMap<(FormId, ModelView), Vec<SceneNode>>,
    /// Models the engine said will not come ([`SceneMirror::set_model_missing`]): a wait
    /// for one ends on that, not on a frame count (#7900).
    missing: HashSet<(FormId, ModelView)>,
    player_view: ModelView,
    watched: HashSet<FormId>,
    /// Changes whenever watched gains a reference ([SceneMirror::watched_stamp]).
    watched_stamp: u64,
    /// Whether the load order's scripts call a NIF block function
    /// ([`crate::data::GameData::scripts_use_nif_blocks`], or a unit compiled while the
    /// game runs did): the engine then tells the player's tree and those of created
    /// references every frame, before any script asks (#2133, #5247).
    nif_scripts: bool,
    edits: Vec<TargetedSceneEdit>,
    attachment_changes: Vec<AttachmentChange>,
    attachment_session: std::sync::Arc<()>,
    identified: HashMap<(FormId, ModelView), Option<u64>>,
    /// The shapes whose vertices a script asked for (SUP's NifBlockGetVerticles), by
    /// reference and lower-case name, and what the engine told of them.
    vert_wanted: HashSet<(FormId, String)>,
    verts: HashMap<(FormId, String), Vec<[f32; 3]>>,
    /// The alpha and stencil property values scripts set (JohnnyGuitar's
    /// Set…PropertyValue), laid over each tree the engine tells: reference, node, alpha
    /// (else stencil), item, value.
    prop_sets: Vec<(FormId, ModelView, String, bool, usize, f32)>,
    /// What became of each runtime node in each drawn model (reference, model, node name
    /// in lower case), with that model's identity then ([`SceneMirror::insert_node`]): the
    /// same model is not given a second copy while the host has not shown the first, nor
    /// one a script took out of it; a model drawn anew gets the node again, told by its
    /// new identity or, without one, by a tree that showed the node and then lacked it.
    inserted: HashMap<(FormId, ModelView, String), (Option<u64>, RuntimeNodeState)>,
    /// The nodes of model files AttachModel attaches, as the engine read them from the
    /// files (by [`model_key`]): roots without a parent, the rest by index in the list.
    /// With them AttachModel shows the model's nodes in the mirror at once so scripts can
    /// query attached nodes right after attaching them [design].
    model_nodes: HashMap<String, Vec<SceneNode>>,
    /// Model files AttachModel needs and the engine has not read yet: the load order's
    /// literal ones ([`attach_model_literals`]) from the start, others from their first
    /// attachment on [design].
    wanted_models: HashSet<String>,
}

/// A runtime node in one drawn model ([`SceneMirror::inserted`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuntimeNodeState {
    /// Queued; no tree the host told has shown it yet.
    Waiting,
    /// A tree the host told showed it: missing after that, the model was drawn anew.
    Shown,
    /// A script removed or renamed it: missing on purpose while this model lives.
    Taken,
}

impl SceneMirror {
    pub(crate) fn track_code_mod_transitions(&mut self, track: bool) {
        self.code_mod_transitions = track.then(Vec::new);
    }

    pub(crate) fn take_code_mod_transitions(&mut self) -> Vec<(FormId, bool)> {
        self.code_mod_transitions.as_mut().map(std::mem::take).unwrap_or_default()
    }

    fn code_mod_transition(&mut self, r: FormId, loaded: bool) {
        if let Some(queue) = &mut self.code_mod_transitions {
            if queue.len() < crate::code_mod::MAX_EVENTS_PER_STAGE {
                queue.push((r, loaded));
            }
        }
    }

    /// Publish separate player models while keeping legacy `set_tree` hosts on their
    /// single reference tree.
    pub fn use_separate_player_models(&mut self) { self.player_view = ModelView::ThirdPerson; }

    /// Whether the host publishes separate first-person and third-person player rigs.
    pub fn uses_separate_player_models(&self) -> bool { self.player_view != ModelView::Reference }

    pub fn resolve_view(&self, r: FormId, view: ModelView) -> ModelView {
        if r != FormId::PLAYER_REF { ModelView::Reference }
        else if view == ModelView::Reference { self.player_view }
        else { view }
    }

    /// Session ownership is separate from a movable Game address or a FormId.
    pub fn attachment_session(&self) -> std::sync::Arc<()> { self.attachment_session.clone() }

    pub fn take_attachment_changes(&mut self) -> Vec<AttachmentChange> {
        std::mem::take(&mut self.attachment_changes)
    }

    pub(crate) fn attachment_change(&mut self, r: FormId, view: ModelView, target: &str, model: &str, mode: u8) {
        let captured = self.target_for(view, &SceneEdit::Attach { r, target: target.into(), model: model.into() });
        self.attachment_changes.push(AttachmentChange {
            reference: r, view: self.resolve_view(r, view), target: target.into(), model: model.into(), mode, captured,
        });
        self.note_watched(r);
    }

    /// Queue a base-form runtime attachment replay (e.g. a base-`WEAP` `AttachModel`
    /// replayed onto `PLAYER_REF` when equipped) without pinning `captured` to whatever
    /// pre-rebuild rig identity happened to be mirrored during `Update` [design].
    /// Hotkey/input equips rebuild `PlayerBody` in `PlaySet::Physics` before
    /// `PlaySet::Scripts` runs this replay, while `nif_mirror` publishes the new rig root
    /// in `PostUpdate`; capturing the stale pre-rebuild root would make `nif_attachments`
    /// mark the newly equipped weapon's attachment permanently `stale`.
    pub(crate) fn replay_attachment_change(&mut self, r: FormId, view: ModelView, target: &str, model: &str, mode: u8) {
        self.attachment_changes.push(AttachmentChange {
            reference: r,
            view: self.resolve_view(r, view),
            target: target.into(),
            model: model.into(),
            mode,
            captured: SceneTarget::Legacy,
        });
        self.note_watched(r);
    }

    fn note_watched(&mut self, r: FormId) {
        if self.watched.insert(r) {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            self.watched_stamp = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// A number that differs whenever the watched references differ: 0 with none, else
    /// one no other mirror or earlier state of this one has had, so the engine can keep
    /// what it worked out from them between frames (a load order's scripts may watch
    /// thousands of references that are not drawn) [design].
    pub fn watched_stamp(&self) -> u64 {
        self.watched_stamp
    }

    /// The references whose trees the engine should tell.
    pub fn watched(&self) -> impl Iterator<Item = FormId> + '_ {
        self.watched.iter().copied()
    }

    /// Whether `r` is currently watched by scripts (O(1) fast-path check).
    pub fn is_watched(&self, r: FormId) -> bool {
        self.watched.contains(&r)
    }

    /// A mirror for a load order whose scripts do (`true`) or do not call a NIF block
    /// function ([`SceneMirror::tells_created_trees`]).
    pub fn for_load_order(nif_scripts: bool) -> Self {
        SceneMirror { nif_scripts, ..Default::default() }
    }

    /// A model file AttachModel will attach (under meshes; a `*suffix*` in front is
    /// dropped): read by the engine ([`SceneMirror::wanted_models`]) unless known [design].
    pub fn want_model(&mut self, model: &str) {
        if let Some((_, path)) = attach_spec(model) {
            if !self.model_nodes.contains_key(&path) {
                self.wanted_models.insert(path);
            }
        }
    }

    /// The model files to read for AttachModel (lower case, under meshes, backslashes) [design].
    pub fn wanted_models(&self) -> Vec<String> {
        self.wanted_models.iter().cloned().collect()
    }

    /// The nodes the engine read from a model file ([`SceneMirror::wanted_models`]); an
    /// empty list for a file it could not read [design].
    pub fn set_model_nodes(&mut self, model: &str, nodes: Vec<SceneNode>) {
        let key = model_key(model);
        self.wanted_models.remove(&key);
        self.model_nodes.insert(key, nodes);
    }

    /// AttachModel's model shown in `r`'s `view` tree at once under `target`: its nodes
    /// named with the suffix as the engine names them (`name` + suffix), unless a node of
    /// its root's name is there already. False when the model's nodes are not known yet
    /// (asked for then) or the tree or the target is not [design].
    pub(crate) fn attach_nodes_now(&mut self, r: FormId, view: ModelView, target: &str, what: &str) -> bool {
        let Some((suffix, path)) = attach_spec(what) else { return false };
        let Some(nodes) = self.model_nodes.get(&path).cloned() else {
            self.wanted_models.insert(path);
            return false;
        };
        let view = self.resolve_view(r, view);
        let Some(t) = self.trees.get_mut(&(r, view)) else { return false };
        let Some(at) = (if target.is_empty() {
            t.iter().position(|n| n.parent.is_none())
        } else {
            find(t, target)
        }) else {
            return false;
        };
        let root = nodes.iter().find(|n| n.parent.is_none()).map(|n| format!("{}{suffix}", n.name));
        if root.as_deref().is_none_or(|n| find(t, n).is_some()) {
            return root.is_some();
        }
        let base = t.len();
        for n in nodes {
            t.push(SceneNode { name: format!("{}{suffix}", n.name), parent: Some(n.parent.map_or(at, |p| base + p)), ..n });
        }
        true
    }

    /// Remove an attached model's root subtree from `r`'s `view` mirror tree when detached
    /// so subsequent re-attaches (e.g. swapping between two weapons that share an
    /// `AttachModel` NIF) immediately expose fresh unmodified node names [design].
    pub(crate) fn detach_nodes_now(&mut self, r: FormId, view: ModelView, what: &str) {
        let Some((suffix, path)) = attach_spec(what) else { return };
        let Some(root_name) = self
            .model_nodes
            .get(&path)
            .and_then(|nodes| nodes.iter().find(|n| n.parent.is_none()))
            .map(|n| format!("{}{suffix}", n.name))
        else {
            return;
        };
        let view = self.resolve_view(r, view);
        let Some(t) = self.trees.get_mut(&(r, view)) else { return };
        let Some(root_idx) = find(t, &root_name) else { return };
        let mut drop_node = vec![false; t.len()];
        drop_node[root_idx] = true;
        loop {
            let mut changed = false;
            for (i, n) in t.iter().enumerate() {
                if !drop_node[i] && n.parent.is_some_and(|p| p < drop_node.len() && drop_node[p]) {
                    drop_node[i] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut remap = vec![None; t.len()];
        let mut next = Vec::with_capacity(t.len());
        for (i, n) in t.drain(..).enumerate() {
            if !drop_node[i] {
                remap[i] = Some(next.len());
                next.push(n);
            }
        }
        for n in &mut next {
            n.parent = n.parent.and_then(|p| remap.get(p).copied().flatten());
        }
        *t = next;
    }

    /// Whether the engine should tell the player's tree and those of the references
    /// scripts created (actors placed with PlaceAtMe, dropped items) every frame, watched
    /// or not, so a script's first read finds them: decided from the load order when the
    /// game is made, before any script runs, not by a script's first call (#2133, #5247;
    /// docs/design/nif-blocks.md). False, the engine walks only the watched trees.
    pub fn tells_created_trees(&self) -> bool {
        self.nif_scripts
    }

    /// A unit compiled while the game runs calls a NIF block function (a Script Runner
    /// file, CompileScript, the console): created trees are told from now on.
    pub fn set_nif_scripts(&mut self) {
        self.nif_scripts = true;
    }

    /// Have the engine tell `r`'s trees from now on, before any script asks (the player:
    /// a new game's first script question would otherwise find no tree and read 0).
    pub fn watch(&mut self, r: FormId) {
        self.note_watched(r);
    }

    /// Whether the engine has told `r`'s tree for `view` (the player's first-person one
    /// with separate player models).
    pub fn has_tree(&self, r: FormId, view: ModelView) -> bool {
        self.trees.contains_key(&(r, self.resolve_view(r, view)))
    }

    /// The engine could not build `r`'s model for `view` (its files failed, or there is
    /// none to build): it will tell no tree of it until it does build one, which
    /// [`SceneMirror::set_tree_for`] then tells. What waits for the model stops waiting
    /// ([`SceneMirror::model_state`], #7900).
    pub fn set_model_missing(&mut self, r: FormId, view: ModelView) {
        let view = self.resolve_view(r, view);
        if !self.trees.contains_key(&(r, view)) {
            self.missing.insert((r, view));
        }
    }

    /// Where `r`'s model for `view` stands: its tree told, said missing, or neither yet
    /// (still loading). A wait for a model ends on this, the asset's load state, so a slow
    /// machine and a fast one see the same thing (#7900).
    pub fn model_state(&self, r: FormId, view: ModelView) -> ModelState {
        let key = (r, self.resolve_view(r, view));
        if self.trees.contains_key(&key) {
            ModelState::Told
        } else if self.missing.contains(&key) {
            ModelState::Missing
        } else {
            ModelState::Loading
        }
    }

    /// The forms the mirror holds a tree of (any model), each once, into `out` (cleared
    /// first): the drawn ones the runtime node lists are replayed into each frame
    /// (`Game::insert_runtime_nodes`), a handful where the lists may hold thousands [design].
    pub(crate) fn drawn_forms_into(&self, out: &mut Vec<FormId>) {
        out.clear();
        out.extend(self.trees.keys().map(|(r, _)| *r));
        out.sort_unstable_by_key(|r| r.0);
        out.dedup();
    }

    /// Whether [`SceneMirror::attach_nodes_now`] would change nothing for a model whose
    /// [`attach_spec`] is `spec` (`None`: not a `.nif`, which it ignores): the model's
    /// nodes are shown already, or it cannot show them yet and has asked for the file
    /// already, or there is no tree or target to show them in. Reads only and allocates
    /// nothing, so the equipped weapon's replay can skip a frame in which nothing changed
    /// [design].
    pub(crate) fn attach_settled(&self, r: FormId, view: ModelView, target: &str, spec: Option<&(String, String)>) -> bool {
        let Some((suffix, path)) = spec else { return true };
        let Some(nodes) = self.model_nodes.get(path) else { return self.wanted_models.contains(path) };
        let view = self.resolve_view(r, view);
        let Some(t) = self.trees.get(&(r, view)) else { return true };
        let at = if target.is_empty() { t.iter().position(|n| n.parent.is_none()) } else { find(t, target) };
        if at.is_none() {
            return true;
        }
        let Some(root) = nodes.iter().find(|n| n.parent.is_none()) else { return true };
        // `find(t, root + suffix).is_some()` without building the name: `find` matches
        // exactly or else ignoring ASCII case, so a case-blind match is the same answer.
        let (a, b) = (root.name.as_bytes(), suffix.as_bytes());
        t.iter().any(|n| {
            let n = n.name.as_bytes();
            n.len() == a.len() + b.len() && n[..a.len()].eq_ignore_ascii_case(a) && n[a.len()..].eq_ignore_ascii_case(b)
        })
    }

    /// The engine tells a watched reference's tree (parents before children).
    pub fn set_tree(&mut self, r: FormId, nodes: Vec<SceneNode>) {
        self.set_tree_for(r, ModelView::Reference, nodes);
    }

    /// Publish one model without replacing the other player rig's tree.
    pub fn set_tree_for(&mut self, r: FormId, view: ModelView, mut nodes: Vec<SceneNode>) {
        let view = self.resolve_view(r, view);
        self.missing.remove(&(r, view));
        // An explicit legacy publication deliberately opts this host back out.
        self.identified.remove(&(r, view));
        for ((ir, iv, name), (_, state)) in self.inserted.iter_mut() {
            if *ir == r && *iv == view && *state == RuntimeNodeState::Waiting && find(&nodes, name).is_some() {
                *state = RuntimeNodeState::Shown;
            }
        }
        for (pr, pv, node, alpha, item, v) in &self.prop_sets {
            if *pr == r && *pv == view {
                if let Some(i) = find(&nodes, node) {
                    lay_prop(&mut nodes[i], *alpha, *item, *v);
                }
            }
        }
        if self.trees.insert((r, view), nodes).is_none() {
            self.code_mod_transition(r, true);
        }
    }

    /// An entity-backed host opts this model into concrete target capture. Even an
    /// empty tree is identified. A missing name can wait only within its published
    /// model identity; a disappeared model cannot become an unpublished target.
    pub fn set_identified_tree_for(&mut self, r: FormId, view: ModelView, nodes: Vec<SceneNode>) {
        let view = self.resolve_view(r, view);
        let model = nodes.iter().find_map(|node| node.info.as_ref()?.identity).map(|identity| identity.model);
        self.set_tree_for(r, view, nodes);
        self.identified.insert((r, view), model);
    }

    /// Publish an actual model root even when its script-visible node tree is empty.
    /// This captures no placeholder node and does not make cold getters succeed.
    pub fn set_identified_model_for(&mut self, r: FormId, view: ModelView, model: u64, nodes: Vec<SceneNode>) {
        let view = self.resolve_view(r, view);
        self.set_tree_for(r, view, nodes);
        self.identified.insert((r, view), Some(model));
    }

    /// A shape's alpha (`alpha`) or stencil property value for the session's reads and
    /// for the engine to draw ([`SceneEdit::AlphaProperty`] / [`SceneEdit::StencilProperty`]),
    /// kept over the trees the engine tells next; false without the node or that
    /// property on it.
    pub fn set_prop(&mut self, r: FormId, node: &str, alpha: bool, item: usize, v: f32) -> bool {
        let view = self.resolve_view(r, ModelView::Reference);
        let Some(t) = self.tree(r) else { return false };
        let Some(i) = find(t, node) else { return false };
        if !lay_prop(&mut t[i], alpha, item, v) {
            return false;
        }
        let name = t[i].name.clone();
        self.prop_sets.retain(|(pr, pv, n, a, k, _)| !(*pr == r && *pv == view && n.eq_ignore_ascii_case(&name) && *a == alpha && *k == item));
        self.prop_sets.push((r, view, name.clone(), alpha, item, v));
        let edit = if alpha {
            SceneEdit::AlphaProperty { r, node: name, item, v }
        } else {
            SceneEdit::StencilProperty { r, node: name, item, v }
        };
        self.queue_for(ModelView::Reference, edit);
        true
    }

    /// The reference's 3D is gone.
    pub fn forget(&mut self, r: FormId) {
        let before = self.trees.len();
        self.trees.retain(|(reference, _), _| *reference != r);
        if self.trees.len() != before {
            self.code_mod_transition(r, false);
        }
        // What scripts took out was out of that 3D only (ext-jippp.md §1).
        self.inserted.retain(|(ir, _, _), (_, state)| *ir != r || *state != RuntimeNodeState::Taken);
    }

    /// One model of the reference is gone. The engine calls it every frame for each watched
    /// reference it does not draw, so without a tree it does no more than one lookup: a
    /// `Taken` entry is made only in a tree the mirror holds ([`SceneMirror::taken_out`]
    /// after `tree_for` found the node) and is dropped with that tree here or in
    /// [`SceneMirror::forget`], so a model with no tree has none to drop [design].
    pub fn forget_model(&mut self, r: FormId, view: ModelView) {
        let view = self.resolve_view(r, view);
        if self.trees.remove(&(r, view)).is_none() {
            return;
        }
        self.code_mod_transition(r, false);
        self.inserted.retain(|(ir, iv, _), (_, state)| *ir != r || *iv != view || *state != RuntimeNodeState::Taken);
    }

    /// A script took these names out of one drawn model (RemoveNifBlock, with what was
    /// under the block; RenameNifBlock): the runtime node list leaves them out of it.
    fn taken_out(&mut self, r: FormId, view: ModelView, names: Vec<String>) {
        let view = self.resolve_view(r, view);
        let model = self.identified.get(&(r, view)).copied().flatten();
        for name in names {
            self.inserted.insert((r, view, name.to_ascii_lowercase()), (model, RuntimeNodeState::Taken));
        }
    }

    /// A new InsertNode call asks again for what a script took out.
    fn asked_again(&mut self, r: FormId, name: &str) {
        self.inserted.retain(|(ir, _, n), (_, state)| *ir != r || *state != RuntimeNodeState::Taken || !n.eq_ignore_ascii_case(name));
    }

    /// The changes made since the last call, for the engine.
    pub fn take_edits(&mut self) -> Vec<SceneEdit> {
        self.take_targeted_edits().into_iter().map(|queued| queued.edit).collect()
    }

    /// The real drawing backend keeps the identities captured when scripts queued
    /// their changes. Legacy `take_edits` deliberately exposes only the old payload.
    pub fn take_targeted_edits(&mut self) -> Vec<TargetedSceneEdit> {
        // The real attachment producer drains its side queue before this mirror.
        // Legacy/headless hosts consuming edits must not retain an unconsumed copy.
        self.attachment_changes.clear();
        std::mem::take(&mut self.edits)
    }

    fn tree(&mut self, r: FormId) -> Option<&mut Vec<SceneNode>> {
        self.tree_for(r, ModelView::Reference)
    }

    fn tree_for(&mut self, r: FormId, view: ModelView) -> Option<&mut Vec<SceneNode>> {
        self.note_watched(r);
        let view = self.resolve_view(r, view);
        self.trees.get_mut(&(r, view))
    }

    fn target_for(&self, view: ModelView, edit: &SceneEdit) -> SceneTarget {
        let r = edit.reference();
        let view = self.resolve_view(r, view);
        let Some(model) = self.identified.get(&(r, view)) else { return SceneTarget::Legacy };
        let Some(tree) = self.trees.get(&(r, view)) else { return SceneTarget::Missing };
        let name = match edit {
            SceneEdit::Rename { node, .. } => node,
            SceneEdit::Insert { target, .. } | SceneEdit::Attach { target, .. } | SceneEdit::Light { target, .. } => target,
            SceneEdit::Translation { node, .. } | SceneEdit::Rotation { node, .. }
            | SceneEdit::Scale { node, .. } | SceneEdit::Flags { node, .. }
            | SceneEdit::ChildFlags { node, .. } | SceneEdit::Remove { node, .. }
            | SceneEdit::Material { node, .. } | SceneEdit::AlphaProperty { node, .. }
            | SceneEdit::StencilProperty { node, .. } | SceneEdit::Particle { node, .. } => node,
            SceneEdit::ForModel { .. } => return SceneTarget::Missing,
        };
        let missing_node = model.map_or(SceneTarget::Missing, SceneTarget::Model);
        let Some(mut index) = find(tree, name) else { return missing_node };
        if let SceneEdit::ChildFlags { child, .. } = edit {
            let Some(found) = tree.iter().enumerate().filter(|(_, n)| n.parent == Some(index)).nth(*child).map(|(i, _)| i) else { return SceneTarget::Missing };
            index = found;
        }
        tree[index].info.as_ref().and_then(|info| info.identity)
            .map_or(missing_node, SceneTarget::Node)
    }

    fn queue_targeted(&mut self, view: ModelView, edit: SceneEdit, target: SceneTarget) {
        let view = self.resolve_view(edit.reference(), view);
        let edit = if view == ModelView::Reference { edit }
            else { SceneEdit::ForModel { view, edit: Box::new(edit) } };
        self.edits.push(TargetedSceneEdit { edit, target });
    }

    fn queue_for(&mut self, view: ModelView, edit: SceneEdit) {
        let target = self.target_for(view, &edit);
        self.queue_targeted(view, edit, target);
    }

    /// InsertNode's node `name` under `target` (`as_parent`: between `target` and its
    /// parent) in each drawn model of `r` that has `target` and lacks `name`, the player's
    /// two models both: shown in the mirror at once and queued for the engine. A model is
    /// given the node once ([`SceneMirror::inserted`]). Whether any drawn model has
    /// `target`.
    ///
    /// The models are looked up by key (the three views, in their declared order), not
    /// by a scan of every tree, and nothing is allocated for a model that already shows
    /// the node: `Game::insert_runtime_nodes` calls this each frame
    /// for every drawn form with runtime nodes [design].
    pub(crate) fn insert_node(&mut self, r: FormId, target: &str, name: &str, as_parent: bool) -> bool {
        self.note_watched(r);
        let mut any = false;
        for view in [ModelView::Reference, ModelView::ThirdPerson, ModelView::FirstPerson] {
            let Some(t) = self.trees.get_mut(&(r, view)) else { continue };
            let Some(i) = find(t, target) else { continue };
            any = true;
            if find(t, name).is_some() {
                continue;
            }
            let model = self.identified.get(&(r, view)).copied().flatten();
            let key = (r, view, name.to_ascii_lowercase());
            if self.inserted.get(&key).is_some_and(|&(m, state)| m == model && state != RuntimeNodeState::Shown) {
                continue;
            }
            let node = SceneNode { name: name.to_string(), parent: if as_parent { t[i].parent } else { Some(i) }, translation: [0.0; 3], rotation: [0.0; 3], scale: 1.0, flags: 0, material: None, info: None };
            t.push(node);
            if as_parent {
                let new = t.len() - 1;
                t[i].parent = Some(new);
            }
            self.inserted.insert(key, (model, RuntimeNodeState::Waiting));
            self.queue_for(view, SceneEdit::Insert { r, target: target.to_string(), name: name.to_string(), as_parent });
        }
        any
    }

    /// A node of a reference's tree as the mirror holds it now (the reference watched
    /// from now on); `None` without the tree or the node.
    pub fn node_now(&mut self, r: FormId, node: &str) -> Option<SceneNode> {
        self.node_for_model(r, ModelView::Reference, node)
    }

    /// Inspect one selected mirror without borrowing names or metadata from another
    /// player model. This is the Rust-side mirror API, not a new script function.
    pub fn node_for_model(&mut self, r: FormId, view: ModelView, node: &str) -> Option<SceneNode> {
        let t = self.tree_for(r, view)?;
        find(t, node).map(|i| t[i].clone())
    }

    /// A particle system's value for the engine (`SceneEdit::Particle`), shown in the
    /// mirror at once; false without the node or a particle system there.
    pub fn set_particle(&mut self, r: FormId, node: &str, id: usize, v: f32) -> bool {
        let Some(t) = self.tree(r) else { return false };
        let Some(i) = find(t, node) else { return false };
        let Some(e) = t[i].info.as_mut().and_then(|n| n.emitter.as_mut()) else { return false };
        let Some(slot) = e.get_mut(id) else { return false };
        *slot = v;
        let node = t[i].name.clone();
        self.queue_for(ModelView::Reference, SceneEdit::Particle { r, node, id, v });
        true
    }

    /// A translation, rotation or scale for the engine, shown in the mirror at once as
    /// the NIF block setters' (SUP's interpolations, `crate::nvse_sup7`).
    pub fn push_edit(&mut self, e: SceneEdit) {
        let (view, e) = e.into_model();
        let (r, node) = match &e {
            SceneEdit::Translation { r, node, .. } | SceneEdit::Rotation { r, node, .. } | SceneEdit::Scale { r, node, .. } => (*r, node.clone()),
            _ => {
                self.queue_for(view, e);
                return;
            }
        };
        if let Some(t) = self.tree_for(r, view) {
            if let Some(i) = find(t, &node) {
                match &e {
                    SceneEdit::Translation { v, .. } => t[i].translation = *v,
                    SceneEdit::Rotation { v, .. } => t[i].rotation = *v,
                    SceneEdit::Scale { v, .. } => t[i].scale = *v,
                    _ => {}
                }
            }
        }
        self.queue_for(view, e);
    }

    /// A shape's vertices as the engine last told them, in the shape's own space; asked
    /// for from now on. `None` until told, or when the reference draws no such shape.
    pub fn vertices(&mut self, r: FormId, node: &str) -> Option<Vec<[f32; 3]>> {
        let key = (r, node.to_ascii_lowercase());
        let v = self.verts.get(&key).cloned();
        self.vert_wanted.insert(key);
        v
    }

    /// The shapes whose vertices the engine should tell (reference, lower-case name).
    pub fn wanted_vertices(&self) -> impl Iterator<Item = &(FormId, String)> + '_ {
        self.vert_wanted.iter()
    }

    /// The engine tells a shape's vertices (none: it draws no shape of that name).
    pub fn set_vertices(&mut self, r: FormId, node: &str, v: Option<Vec<[f32; 3]>>) {
        let key = (r, node.to_ascii_lowercase());
        match v {
            Some(v) => self.verts.insert(key, v),
            None => self.verts.remove(&key),
        };
    }
}

impl Game<'_> {
    /// A model's nodes attached at once under a node of a reference's drawn tree (its
    /// root when `target` is `None`), for the engine (JIPPPLN's AttachFormModel); false
    /// when the tree or the node is not known.
    pub fn attach_model_now(&mut self, r: FormId, target: Option<&str>, model: &str) -> bool {
        let Some(t) = self.scene.tree(r) else { return false };
        let node = match target {
            Some(n) => find(t, n).map(|i| t[i].name.clone()),
            None => t.iter().find(|n| n.parent.is_none()).map(|n| n.name.clone()),
        };
        let Some(node) = node else { return false };
        self.scene.queue_for(ModelView::Reference, SceneEdit::Attach { r, target: node, model: model.to_string() });
        true
    }

    /// A light under a node of a reference's drawn tree, shown in the mirror at once as a
    /// node of its own named `name` (JIP's AttachLight); false when the tree or the node
    /// is not known.
    pub fn attach_light_now(&mut self, r: FormId, target: &str, light: FormId, name: &str, offset: [f32; 3]) -> bool {
        let Some(t) = self.scene.tree(r) else { return false };
        let Some(i) = find(t, target) else { return false };
        let target = t[i].name.clone();
        t.push(SceneNode { name: name.to_string(), parent: Some(i), translation: offset, rotation: [0.0; 3], scale: 1.0, flags: 0, material: None, info: None });
        self.scene.queue_for(ModelView::Reference, SceneEdit::Light { r, target, name: name.to_string(), light, offset });
        true
    }

    /// A node of a reference's drawn tree taken away, for the engine (JIPPPLN's
    /// ClearRuntimeNodes); the mirror forgets it at once.
    pub fn remove_node_now(&mut self, r: FormId, node: &str) {
        crate::nif_blocks::call(self, "removenifblock", Some(r), &[XVal::Str(node.to_string())]);
    }
}

/// Reads one JohnnyGuitar `GetAlphaPropertyValue` item (`0..=5`) from packed
/// `NiAlphaProperty` `[flags, threshold]` [observed: `w6d3_03`, `w6d3p2_03b`, `w6d3p3_03c`]:
/// `0` blendEnable (`flags & 1`), `1` srcBlend (`(flags >> 1) & 0xF`),
/// `2` dstBlend (`(flags >> 5) & 0xF`), `3` testEnable (`(flags >> 9) & 1`),
/// `4` testMode (`(flags >> 10) & 7`), `5` threshold (`u8`); `None` for `item >= 6`.
pub fn alpha_item_get(a: [f32; 2], item: usize) -> Option<f32> {
    let flags = a[0].trunc() as i64 as u32;
    match item {
        0 => Some((flags & 1) as f32),
        1 => Some(((flags >> 1) & 0xF) as f32),
        2 => Some(((flags >> 5) & 0xF) as f32),
        3 => Some(((flags >> 9) & 1) as f32),
        4 => Some(((flags >> 10) & 7) as f32),
        5 => Some(((a[1].trunc() as i64 as u32) & 0xFF) as f32),
        _ => None,
    }
}

/// Writes one JohnnyGuitar `SetAlphaPropertyValue` item (`0..=5`) into packed
/// `NiAlphaProperty` `[flags, threshold]`; probed writes (`0` `4845->1`, `1` `64->0`,
/// `3` `0->0`, `5` `77->77`, and `item >= 6` returning `false`) are
/// [observed: `w6d3_03`, `w6d3p2_03b`, `w6d3p3_03c`]; writes to unprobed items `2` and `4`
/// as well as unprobed overflow masking/wrapping (`& 0xFF` vs clamping on item `5`,
/// overflow on item `3`, and negative inputs) are [hypothesis] / [design].
pub fn alpha_item_set(a: &mut [f32; 2], item: usize, v: f32) -> bool {
    let raw = v.trunc() as i64 as u32;
    let flags = a[0].trunc() as i64 as u32;
    match item {
        0 => a[0] = ((flags & !1) | (raw & 1)) as f32,
        1 => a[0] = ((flags & !(0xF << 1)) | ((raw & 0xF) << 1)) as f32,
        2 => a[0] = ((flags & !(0xF << 5)) | ((raw & 0xF) << 5)) as f32,
        3 => a[0] = ((flags & !(1 << 9)) | ((raw & 1) << 9)) as f32,
        4 => a[0] = ((flags & !(7 << 10)) | ((raw & 7) << 10)) as f32,
        5 => a[1] = (raw & 0xFF) as f32,
        _ => return false,
    }
    true
}

/// Reads one JohnnyGuitar `GetStencilPropertyValue` item (`0..=7`) from packed
/// `NiStencilProperty` `[flags, reference, mask]`: items `1` drawMode (`(flags >> 10) & 3`),
/// `2` ref (`u32`), `3` mask (`u32`), `6` passAction (`(flags >> 7) & 7`), `7` testFunc
/// (`(flags >> 12) & 0xF`), and `None` (`0`) for `item >= 8` are
/// [observed: `w6d3_04`, `w6d3p2_04b`]; exact bit positions of items `0` enable (`flags & 1`),
/// `4` failAction (`(flags >> 1) & 7`), and `5` zFailAction (`(flags >> 4) & 7`) are
/// [documented: nif.xml `NiStencilProperty` flags; hypothesis: all three read `0` on
/// `BrightGlowRight:0` and were never written].
pub fn stencil_item_get(s: [f32; 3], item: usize) -> Option<f32> {
    let flags = s[0].trunc() as i64 as u32;
    match item {
        0 => Some((flags & 1) as f32),
        1 => Some(((flags >> 10) & 3) as f32),
        2 => Some(s[1]),
        3 => Some(s[2]),
        4 => Some(((flags >> 1) & 7) as f32),
        5 => Some(((flags >> 4) & 7) as f32),
        6 => Some(((flags >> 7) & 7) as f32),
        7 => Some(((flags >> 12) & 0xF) as f32),
        _ => None,
    }
}

/// Writes one JohnnyGuitar `SetStencilPropertyValue` item (`0..=7`) into packed
/// `NiStencilProperty` `[flags, reference, mask]`: probed writes for item `1` (`7->3`, 2-bit
/// mask), item `2` (`7->7`), and item `7` (`2->2`) are [observed: `w6d3_04`, `w6d3p2_04b`];
/// returning `false` (`0`) for `item >= 8`, bit positions for items `0`/`4`/`5`, and write
/// bitmask widths for items `0`, `3`, `4`, `5`, `6`, `7` (plus unprobed overflow/negative
/// values on item `2`) are [hypothesis] / [design].
pub fn stencil_item_set(s: &mut [f32; 3], item: usize, v: f32) -> bool {
    let raw = v.trunc() as i64 as u32;
    let flags = s[0].trunc() as i64 as u32;
    match item {
        0 => s[0] = ((flags & !1) | (raw & 1)) as f32,
        1 => s[0] = ((flags & !(3 << 10)) | ((raw & 3) << 10)) as f32,
        2 => s[1] = raw as f32,
        3 => s[2] = raw as f32,
        4 => s[0] = ((flags & !(7 << 1)) | ((raw & 7) << 1)) as f32,
        5 => s[0] = ((flags & !(7 << 4)) | ((raw & 7) << 4)) as f32,
        6 => s[0] = ((flags & !(7 << 7)) | ((raw & 7) << 7)) as f32,
        7 => s[0] = ((flags & !(0xF << 12)) | ((raw & 0xF) << 12)) as f32,
        _ => return false,
    }
    true
}

/// Puts an alpha or stencil property value on a node; false when it has no such property
/// or item.
fn lay_prop(n: &mut SceneNode, alpha: bool, item: usize, v: f32) -> bool {
    let Some(info) = n.info.as_deref_mut() else { return false };
    if alpha {
        info.alpha.as_mut().is_some_and(|a| alpha_item_set(a, item, v))
    } else {
        info.stencil.as_mut().is_some_and(|s| stencil_item_set(s, item, v))
    }
}

/// `model` lower case, with backslashes, under `meshes\`.
fn model_key(model: &str) -> String {
    let p = model.replace('/', "\\").to_ascii_lowercase();
    p.strip_prefix("meshes\\").map(str::to_string).unwrap_or(p)
}

/// AttachModel's `[*suffix*]path`: the suffix and the [`model_key`] of a `.nif` path.
pub(crate) fn attach_spec(what: &str) -> Option<(String, String)> {
    let (suffix, path) = match what.strip_prefix('*') {
        Some(rest) => rest.split_once('*')?,
        None => ("", what),
    };
    let path = model_key(path);
    path.ends_with(".nif").then(|| (suffix.to_string(), path))
}

/// The model files a program attaches by a literal argument (AttachModel's
/// `"node|[*suffix*]model"` or bare `[*suffix*]model`), for the engine to read before
/// the first call ([`SceneMirror::want_model`]) [design].
pub fn attach_model_literals(table: &fnv_script::FunctionTable, p: &fnv_script::Program, out: &mut Vec<String>) {
    use fnv_script::ir::{FuncId, XExpr};
    fn x(table: &fnv_script::FunctionTable, e: &XExpr, out: &mut Vec<String>) {
        match e {
            XExpr::Call { call } => {
                let is_attach = match &call.func {
                    FuncId::Opcode(op) => table
                        .get(*op)
                        .is_some_and(|f| std::iter::once(&f.name).chain(&f.aliases).any(|a| a.eq_ignore_ascii_case("attachmodel"))),
                    FuncId::Name(n) => {
                        n.eq_ignore_ascii_case("attachmodel")
                            || table.unnumbered.get(&n.to_ascii_lowercase()).is_some_and(|u| u.name.eq_ignore_ascii_case("attachmodel"))
                    }
                };
                if is_attach {
                    if let Some(XExpr::Str { s }) = call.args.get(2) {
                        let model = s.split_once('|').map_or(s.as_str(), |(_, m)| m).trim();
                        if !model.is_empty() {
                            out.push(model.to_string());
                        }
                    }
                }
                if let Some(o) = call.on.as_deref() {
                    x(table, o, out);
                }
                for a in &call.args {
                    x(table, a, out);
                }
            }
            XExpr::Unary { e, .. } | XExpr::Member { l: e, .. } => x(table, e, out),
            XExpr::Binary { l, r, .. } => {
                x(table, l, out);
                x(table, r, out);
            }
            XExpr::Assign { target, value, .. } => {
                x(table, target, out);
                x(table, value, out);
            }
            XExpr::Lambda { body, value, .. } => {
                stmts(table, body, out);
                if let Some(v) = value.as_deref() {
                    x(table, v, out);
                }
            }
            _ => {}
        }
    }
    fn stmts(table: &fnv_script::FunctionTable, body: &[fnv_script::Stmt], out: &mut Vec<String>) {
        use fnv_script::Stmt;
        for s in body {
            match s {
                Stmt::Let { expr } | Stmt::Eval { expr } => x(table, expr, out),
                Stmt::While { cond, body } => {
                    x(table, cond, out);
                    stmts(table, body, out);
                }
                Stmt::ForEach { body, .. } => stmts(table, body, out),
                Stmt::If { arms, otherwise } => {
                    for a in arms {
                        for t in &a.cond.0 {
                            if let fnv_script::Token::X { e } = t {
                                x(table, e, out);
                            }
                        }
                        stmts(table, &a.body, out);
                    }
                    if let Some(o) = otherwise.as_deref() {
                        stmts(table, o, out);
                    }
                }
                _ => {}
            }
        }
    }
    for b in &p.blocks {
        stmts(table, &b.body, out);
    }
    stmts(table, &p.top, out);
}

/// The node of that name: exactly, else without regard to case [observed:
/// "bip01 head|…" still inserted; ModelHasBlock is exact].
fn find(t: &[SceneNode], name: &str) -> Option<usize> {
    t.iter().position(|n| n.name == name).or_else(|| t.iter().position(|n| n.name.eq_ignore_ascii_case(name)))
}

/// Every node under `i`, depth first in order.
fn descendants(t: &[SceneNode], i: Option<usize>) -> Vec<usize> {
    let mut out = Vec::new();
    fn walk(t: &[SceneNode], p: Option<usize>, out: &mut Vec<usize>) {
        for (k, n) in t.iter().enumerate() {
            if n.parent == p && Some(k) != p {
                out.push(k);
                walk(t, Some(k), out);
            }
        }
    }
    walk(t, i, &mut out);
    out
}

fn text(args: &[XVal], k: usize) -> String {
    match args.get(k) {
        Some(XVal::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn num(args: &[XVal], k: usize, dflt: f64) -> f64 {
    match args.get(k) {
        Some(XVal::Num(x)) => *x,
        _ => dflt,
    }
}

fn form(args: &[XVal], k: usize) -> Option<FormId> {
    match args.get(k)? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(*r)),
        XVal::Num(x) if *x >= 1.0 && x.fract() == 0.0 => Some(FormId(*x as u32)),
        _ => None,
    }
}

/// The axis an argument names (`X`, `Y`, `Z`), when it names one.
fn axis(v: Option<&XVal>) -> Option<usize> {
    match v? {
        XVal::Str(s) => match s.to_ascii_uppercase().as_str() {
            "X" => Some(0),
            "Y" => Some(1),
            "Z" => Some(2),
            _ => None,
        },
        _ => None,
    }
}

/// A result and values for the script variables the VM writes (`Vm::out_call`).
fn outputs(g: &mut Game, ret: f64, vals: &[f64]) -> XVal {
    let entries = std::iter::once(ret).chain(vals.iter().copied()).enumerate().map(|(i, v)| (XKey::Num(i as f64), XVal::Num(v))).collect();
    XVal::Array(g.ext.new_array(ArrayKind::List, entries))
}

pub type Mat = [[f32; 3]; 3];

pub fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut o = [[0.0; 3]; 3];
    for (i, row) in o.iter_mut().enumerate() {
        for (j, c) in row.iter_mut().enumerate() {
            *c = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

pub fn apply(m: &Mat, v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

/// The rotation of X Y Z angles (radians) taken about the fixed axes in that order,
/// Rz·Ry·Rx: the mirror's convention (`SceneNode::rotation`, the engine's `EulerRot::ZYX`).
pub fn rotation(a: [f32; 3]) -> Mat {
    let (sx, cx) = a[0].sin_cos();
    let (sy, cy) = a[1].sin_cos();
    let (sz, cz) = a[2].sin_cos();
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mul(&rz, &mul(&ry, &rx))
}

/// The rotation a node of those angles (radians, [`SceneNode::rotation`]) is drawn with, and
/// a reference of those angles too: `fnv_world::transform::ref_rotation`,
/// Rx(-x)·Ry(-y)·Rz(-z), is this transpose [observed: docs/spec-notes/world.md §4].
pub fn drawn(a: [f32; 3]) -> Mat {
    transpose(&rotation(a))
}

pub fn transpose(m: &Mat) -> Mat {
    [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]]
}

/// [`rotation`]'s angles back, in degrees. A drawn rotation's angles ([`drawn`]) are those
/// of its transpose ([`drawn_angles`]).
pub fn extrinsic_angles(m: &Mat) -> [f32; 3] {
    let y = (-m[2][0]).clamp(-1.0, 1.0).asin();
    [m[2][1].atan2(m[2][2]), y, m[1][0].atan2(m[0][0])].map(f32::to_degrees)
}

/// [`drawn`]'s angles back, in degrees: those a node or a reference keeps for the rotation
/// it is drawn with.
pub(crate) fn drawn_angles(m: &Mat) -> [f32; 3] {
    extrinsic_angles(&transpose(m))
}

/// A node's translation and drawn rotation ([`drawn`]): as its parent holds it, or
/// (`world`) in the world, through the nodes above it and the reference's own position
/// and angles, turned as the engine draws the reference (#9109). `None` without the tree
/// or the node.
pub fn node_place(g: &mut Game, r: FormId, node: &str, world: bool) -> Option<([f32; 3], Mat)> {
    node_place_for(g, r, node, world, ModelView::Reference)
}

fn node_place_for(g: &mut Game, r: FormId, node: &str, world: bool, view: ModelView) -> Option<([f32; 3], Mat)> {
    let t = g.scene.tree_for(r, view)?.clone();
    let mut i = find(&t, node)?;
    let local = |n: &SceneNode| (n.translation, drawn(n.rotation.map(f32::to_radians)), n.scale);
    let (mut pos, mut rot, _) = local(&t[i]);
    if !world {
        return Some((pos, rot));
    }
    while let Some(p) = t[i].parent {
        let (pt, pr, ps) = local(&t[p]);
        pos = apply(&pr, pos.map(|x| x * ps));
        pos = [pos[0] + pt[0], pos[1] + pt[1], pos[2] + pt[2]];
        rot = mul(&pr, &rot);
        i = p;
    }
    let (rp, ra) = g.ref_pos_rot(r)?;
    let rr = drawn(ra);
    let p = apply(&rr, pos);
    Some(([p[0] + rp[0], p[1] + rp[1], p[2] + rp[2]], mul(&rr, &rot)))
}

/// A node's place in the world (the reference's own place, and the nodes above it), for
/// JohnnyGuitar's distances (`crate::nvse_jg_nif`); `None` without the tree or the node.
pub fn node_world(g: &mut Game, r: FormId, node: &str) -> Option<[f32; 3]> {
    node_place(g, r, node, true).map(|(p, _)| p)
}

/// Shows only the `show`th child of the node of that name (none for a place past the
/// children), each child addressed by its place under the node, not by its name; the
/// engine gets one [`SceneEdit::ChildFlags`] per child. `false` without the tree or the
/// node.
pub fn show_one_child(g: &mut Game, r: FormId, node: &str, show: Option<usize>) -> bool {
    let Some(t) = g.scene.tree(r) else { return false };
    let Some(i) = find(t, node) else { return false };
    let kids: Vec<usize> = (0..t.len()).filter(|&k| t[k].parent == Some(i) && k != i).collect();
    let mut edits = Vec::new();
    for (place, k) in kids.into_iter().enumerate() {
        let flags = if Some(place) == show { t[k].flags & !1 } else { t[k].flags | 1 };
        t[k].flags = flags;
        edits.push(SceneEdit::ChildFlags { r, node: node.to_string(), child: place, flags });
    }
    for edit in edits { g.scene.queue_for(ModelView::Reference, edit); }
    true
}

/// The mirror's node of that name and its children, for JohnnyGuitar's NIF functions.
pub fn node_and_children(g: &mut Game, r: FormId, node: &str) -> Option<(SceneNode, Vec<String>)> {
    let t = g.scene.tree(r)?;
    let i = find(t, node)?;
    let kids = t.iter().enumerate().filter(|(k, n)| n.parent == Some(i) && *k != i).map(|(_, n)| n.name.clone()).collect();
    Some((t[i].clone(), kids))
}

impl Game<'_> {
    /// Whether the engine has published the reference's drawn model nodes (asking marks it
    /// watched, so the engine publishes them).
    pub(crate) fn scene_has_tree(&mut self, r: FormId) -> bool {
        self.scene.tree(r).is_some()
    }
}

/// The name of the reference's root node in the mirror (the first without a parent).
pub fn root_name(g: &mut Game, r: FormId) -> Option<String> {
    g.scene.tree(r)?.iter().find(|n| n.parent.is_none()).map(|n| n.name.clone())
}

/// The model file of a base form (MODL), under meshes.
pub fn model_of(g: &Game, f: FormId) -> Option<String> {
    let b = crate::functions::base_of(g, f).unwrap_or(f);
    match crate::live_reads::record_value(g, b, "MODL", "").or_else(|| crate::live_reads::record_value(g, b, "MODL", "model")) {
        Some(XVal::Str(s)) if !s.is_empty() => Some(s),
        _ => None,
    }
}

/// The script functions that read or change a reference's tree in the mirror by node
/// name, in lower case by their catalogue names (and SynchronizePosition's alias
/// `syncpos`): this file's, and those of the extenders' other modules that ask the mirror
/// (`crate::nvse_jip13`, `crate::nvse_jip14`, `crate::nvse_jippp`, `crate::nvse_sup7`,
/// `crate::nvse_jg_nif`) [design: #5247]. A load order whose scripts call one has the
/// engine tell the trees of created references from the game's first frame
/// ([`SceneMirror::tells_created_trees`]). FireWeapon, which asks only about its own
/// shooter and which shipped scripts call, is left out (docs/design/nif-blocks.md).
pub const NIF_BLOCK_FUNCTIONS: &[&str] = &[
    // JIP LN, this file.
    "getchildblocks",
    "getnifblockparentnodes",
    "getnifblocktranslation",
    "getnifblocktranslationalt",
    "getnifblockrotation",
    "getnifblockrotationalt",
    "setnifblocktranslation",
    "setnifblockrotation",
    "getnifblockscale",
    "setnifblockscale",
    "getnifblockflag",
    "setnifblockflag",
    "renamenifblock",
    "removenifblock",
    "insertnode",
    "attachmodel",
    "attachlight",
    "removelight",
    "getmaterialpropertyvalue",
    "setmaterialpropertyvalue",
    "modelhasblock",
    // JIP LN's references and physics (`crate::nvse_jip13`, `crate::nvse_jip14`).
    "synchronizeposition",
    "syncpos",
    "movetonode",
    "fireweaponex",
    "playsound3dnode",
    // JIP++'s runtime nodes (`crate::nvse_jippp`), added to trees each frame.
    "attachformmodel",
    "copyruntimenodes",
    "clearruntimenodes",
    // SUP (`crate::nvse_sup7`).
    "nifblockinterpolatetranslation",
    "nifblockinterpolaterotation",
    "nifblockinterpolatescale",
    "getnifblocknumverticles",
    "nifblockgetverticles",
    // JohnnyGuitar (`crate::nvse_jg_nif`).
    "get3ddistancebetweenninodes",
    "get3ddistancetoninode",
    "get3ddistancefromhittoninode",
    "getnibound",
    "getnipsysmodifiervalue",
    "setnipsysmodifiervalue",
    "getparticleemitterspawnrate",
    "setparticleemitterspawnrate",
    "getalphapropertyvalue",
    "setalphapropertyvalue",
    "getstencilpropertyvalue",
    "setstencilpropertyvalue",
    "setswitchnodeindex",
];

/// Whether `name` (any case) is one of [`NIF_BLOCK_FUNCTIONS`].
pub fn is_nif_block_function(name: &str) -> bool {
    NIF_BLOCK_FUNCTIONS.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// Finds calls of [`NIF_BLOCK_FUNCTIONS`] in compiled programs: by opcode where the
/// function table numbers the function, else by name, an alias read as the catalogue
/// name it stands for (`FunctionTable::unnumbered`).
pub struct NifCallFinder<'t> {
    table: &'t fnv_script::FunctionTable,
    opcodes: HashSet<u16>,
}

impl<'t> NifCallFinder<'t> {
    pub fn new(table: &'t fnv_script::FunctionTable) -> Self {
        let opcodes = table
            .functions
            .iter()
            .filter(|(_, f)| std::iter::once(&f.name).chain(&f.aliases).any(|n| is_nif_block_function(n)))
            .map(|(&op, _)| op)
            .collect();
        NifCallFinder { table, opcodes }
    }

    fn opcode(&self, op: u16) -> bool {
        self.opcodes.contains(&op)
    }

    fn name(&self, name: &str) -> bool {
        if is_nif_block_function(name) {
            return true;
        }
        let low = name.to_ascii_lowercase();
        self.table.unnumbered.get(&low).is_some_and(|u| is_nif_block_function(&u.name)) || self.table.by_name(&low).is_some_and(|op| self.opcode(op))
    }

    /// Whether the program calls one anywhere: in its blocks' statements (user-defined
    /// functions' too) or its top statements (a result script), their conditions and
    /// extended expressions, the bodies of loops and of lambdas.
    pub fn program(&self, p: &fnv_script::Program) -> bool {
        p.blocks.iter().any(|b| self.stmts(&b.body)) || self.stmts(&p.top)
    }

    fn stmts(&self, body: &[fnv_script::Stmt]) -> bool {
        body.iter().any(|s| self.stmt(s))
    }

    fn stmt(&self, s: &fnv_script::Stmt) -> bool {
        use fnv_script::Stmt;
        match s {
            Stmt::Set { expr, .. } => self.expr(expr),
            Stmt::If { arms, otherwise } => arms.iter().any(|a| self.expr(&a.cond) || self.stmts(&a.body)) || otherwise.as_deref().is_some_and(|o| self.stmts(o)),
            Stmt::Call { call } => self.opcode(call.opcode),
            Stmt::Unmatched { cond, .. } => cond.as_ref().is_some_and(|c| self.expr(c)),
            Stmt::Let { expr } | Stmt::Eval { expr } | Stmt::GoToExpr { expr } => self.x(expr),
            Stmt::While { cond, body } => self.x(cond) || self.stmts(body),
            Stmt::ForEach { head, body } => self.x(&head.var) || self.x(&head.source) || self.stmts(body),
            Stmt::Return | Stmt::Label { .. } | Stmt::GoTo { .. } | Stmt::Break | Stmt::Continue | Stmt::Raw { .. } => false,
        }
    }

    fn expr(&self, e: &fnv_script::Expr) -> bool {
        use fnv_script::Token;
        e.0.iter().any(|t| match t {
            Token::Call { call } => self.opcode(call.opcode),
            Token::X { e } => self.x(e),
            Token::Num { .. } | Token::Var { .. } | Token::Ref { .. } | Token::Op { .. } | Token::Raw { .. } => false,
        })
    }

    fn x(&self, e: &fnv_script::ir::XExpr) -> bool {
        use fnv_script::ir::{FuncId, XExpr};
        match e {
            XExpr::Call { call } => {
                let hit = match &call.func {
                    FuncId::Opcode(op) => self.opcode(*op),
                    FuncId::Name(n) => self.name(n),
                };
                hit || call.on.as_deref().is_some_and(|o| self.x(o)) || call.args.iter().any(|a| self.x(a))
            }
            XExpr::Unary { e, .. } => self.x(e),
            XExpr::Binary { l, r, .. } => self.x(l) || self.x(r),
            XExpr::Member { l, .. } => self.x(l),
            XExpr::Assign { target, value, .. } => self.x(target) || self.x(value),
            XExpr::Lambda { body, value, .. } => self.stmts(body) || value.as_deref().is_some_and(|v| self.x(v)),
            XExpr::Num { .. } | XExpr::Str { .. } | XExpr::Var { .. } | XExpr::Ref { .. } | XExpr::Enum { .. } | XExpr::Axis { .. } => false,
        }
    }
}

/// The functions of this file; `None` for any other name.
pub fn call(g: &mut Game, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let zero = XVal::Num(0.0);
    let list = |g: &mut Game, items: Vec<XVal>| {
        let entries = items.into_iter().enumerate().map(|(i, v)| (XKey::Num(i as f64), v)).collect();
        XVal::Array(g.ext.new_array(ArrayKind::List, entries))
    };
    let r = subject.unwrap_or(FormId(0));
    // The VM removes Alt output variables before dispatch. Axis overloads have
    // one extra input; this is JIP's 1/2 convention, not JohnnyGuitar's 0/1.
    let selector = match name {
        "getchildblocks" | "getnifblockparentnodes" | "getnifblockscale" | "removenifblock" => 1,
        "getnifblocktranslation" | "getnifblockrotation" => if axis(args.get(1)).is_some() { 3 } else { 2 },
        "getnifblocktranslationalt" | "getnifblockrotationalt" | "getnifblockflag"
        | "setnifblockscale" | "renamenifblock" | "getmaterialpropertyvalue" => 2,
        "setnifblocktranslation" => 4,
        "setnifblockrotation" => 5,
        "setnifblockflag" | "setmaterialpropertyvalue" => 3,
        _ => usize::MAX,
    };
    let view = match num(args, selector, 0.0) {
        1.0 => ModelView::ThirdPerson,
        2.0 => ModelView::FirstPerson,
        // Omitted/0 `pcModel` on the player follows the active 1st/3rd-person camera
        // when separate player models are published [observed: Fallout: New Vegas
        // 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-24, `GSDocMitchellHouse`
        // (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy
        // (read-only `PrintToConsole` probe; zero writes to game install or Saves),
        // `w4d_43_nif_selector_and_ui_entities`
        // (`tools/capture/nvse/catalogs/wave4d_extenders.json`, PR #3803 / #3802):
        // `PROBE|w4d_43_nif_selector_and_ui_entities|p1(1p=1,cb=-1/12/-1/-1)|p3(1p=0,cb=12/12/-1/-1)|ui(ret=64,f=0[&false],t=0,c=0)|idle(1,0,1)`;
        // zero DLL, PDB, or third-party source consulted — in 1st person (`1p=1`),
        // omitted `pcModel` returned `-1` (matching `pcModel=2` `-1` rather than
        // `pcModel=1` `12`), and in 3rd person (`1p=0`), omitted `pcModel` returned
        // `12` (matching `pcModel=1` `12`)]. Legacy single-tree hosts and non-`pcModel`
        // functions stay on `ModelView::Reference`.
        _ if selector != usize::MAX && r == FormId::PLAYER_REF && g.scene.uses_separate_player_models() => {
            if g.senses.first_person { ModelView::FirstPerson } else { ModelView::ThirdPerson }
        }
        _ => ModelView::Reference,
    };
    let v = match name {
        // A missing block, or 3D not there yet, gives ar_Null [observed].
        "getchildblocks" => {
            let parent = text(args, 0);
            let Some(t) = g.scene.tree_for(r, view).cloned() else { return Some(Ok(XVal::Array(0))) };
            let at = if parent.is_empty() { None } else {
                match find(&t, &parent) {
                    Some(i) => Some(i),
                    None => return Some(Ok(XVal::Array(0))),
                }
            };
            let names = descendants(&t, at).into_iter().map(|i| XVal::Str(t[i].name.clone())).collect();
            list(g, names)
        }
        // Innermost first [observed: Bip01 Neck1 … Scene Root].
        "getnifblockparentnodes" => {
            let Some(t) = g.scene.tree_for(r, view).cloned() else { return Some(Ok(XVal::Array(0))) };
            let Some(mut i) = find(&t, &text(args, 0)) else { return Some(Ok(XVal::Array(0))) };
            let mut out = Vec::new();
            while let Some(p) = t[i].parent {
                out.push(XVal::Str(t[p].name.clone()));
                i = p;
            }
            list(g, out)
        }
        // JIP: `block [getWorld] [pcModel]`, or ButcherPete's axis overload.
        // Compose through the existing Alt getter's world transform route.
        "getnifblocktranslation" => {
            let component = axis(args.get(1));
            let world = num(args,if component.is_some() {2} else {1},0.0) != 0.0;
            let Some((v,_)) = node_place_for(g,r,&text(args,0),world,view) else {return Some(Ok(XVal::Array(0)))};
            match component {
                Some(a) => XVal::Num(f64::from(v[a])),
                None => list(g,v.into_iter().map(|x|XVal::Num(f64::from(x))).collect()),
            }
        }
        // `block [axis]`: an axis gives that number; otherwise the three as an array
        // [observed: JIP 57.3 gives [5.59, 0, 0] for Bip01 Head].
        "getnifblockrotation" => {
            let Some(t) = g.scene.tree_for(r, view) else { return Some(Ok(XVal::Array(0))) };
            let Some(i) = find(t, &text(args, 0)) else { return Some(Ok(XVal::Array(0))) };
            let v = t[i].rotation;
            match axis(args.get(1)) {
                Some(a) => XVal::Num(f64::from(v[a])),
                None => {
                    let items = v.iter().map(|x| XVal::Num(f64::from(*x))).collect();
                    list(g, items)
                }
            }
        }
        "setnifblocktranslation" | "setnifblockrotation" => {
            let node = text(args, 0);
            let v = [num(args, 1, 0.0) as f32, num(args, 2, 0.0) as f32, num(args, 3, 0.0) as f32];
            if let Some(t) = g.scene.tree_for(r, view) {
                if let Some(i) = find(t, &node) {
                    if name == "setnifblocktranslation" { t[i].translation = v } else { t[i].rotation = v }
                }
            }
            g.scene.queue_for(view, if name == "setnifblocktranslation" { SceneEdit::Translation { r, node, v } } else { SceneEdit::Rotation { r, node, v } });
            zero
        }
        // A missing block 0 [observed].
        "getnifblockscale" => {
            let Some(t) = g.scene.tree_for(r, view) else { return Some(Ok(zero)) };
            XVal::Num(find(t, &text(args, 0)).map_or(0.0, |i| f64::from(t[i].scale)))
        }
        "setnifblockscale" => {
            let node = text(args, 0);
            let v = num(args, 1, 1.0) as f32;
            if let Some(t) = g.scene.tree_for(r, view) {
                if let Some(i) = find(t, &node) {
                    t[i].scale = v;
                }
            }
            g.scene.queue_for(view, SceneEdit::Scale { r, node, v });
            zero
        }
        "getnifblockflag" => {
            let Some(t) = g.scene.tree_for(r, view) else { return Some(Ok(zero)) };
            let bit = num(args, 1, 0.0) as u32;
            XVal::Num(find(t, &text(args, 0)).map_or(0.0, |i| f64::from((t[i].flags >> bit.min(31)) & 1)))
        }
        "setnifblockflag" => {
            let node = text(args, 0);
            let bit = 1u32 << (num(args, 1, 0.0) as u32).min(31);
            let on = num(args, 2, 0.0) != 0.0;
            let mut flags = None;
            if let Some(t) = g.scene.tree_for(r, view) {
                if let Some(i) = find(t, &node) {
                    t[i].flags = if on { t[i].flags | bit } else { t[i].flags & !bit };
                    flags = Some(t[i].flags);
                }
            }
            if let Some(flags) = flags {
                g.scene.queue_for(view, SceneEdit::Flags { r, node, flags });
            }
            zero
        }
        "renamenifblock" => {
            let (node, to) = (text(args, 0), text(args, 1));
            let target = g.scene.target_for(view, &SceneEdit::Rename { r, node: node.clone(), to: to.clone() });
            let old = g.scene.tree_for(r, view).and_then(|t| find(t, &node).map(|i| std::mem::replace(&mut t[i].name, to.clone())));
            let ok = old.is_some();
            if let Some(old) = old {
                g.scene.taken_out(r, view, vec![old]);
                g.scene.queue_targeted(view, SceneEdit::Rename { r, node, to }, target);
            }
            XVal::Num(f64::from(u8::from(ok)))
        }
        "removenifblock" => {
            let node = text(args, 0);
            let target = g.scene.target_for(view, &SceneEdit::Remove { r, node: node.clone() });
            let mut names = Vec::new();
            let ok = match g.scene.tree_for(r, view) {
                Some(t) => match find(t, &node) {
                    Some(i) => {
                        let mut gone: HashSet<usize> = descendants(t, Some(i)).into_iter().collect();
                        gone.insert(i);
                        names.extend(gone.iter().map(|&k| t[k].name.clone()));
                        let keep: Vec<usize> = (0..t.len()).filter(|k| !gone.contains(k)).collect();
                        let remap: HashMap<usize, usize> = keep.iter().enumerate().map(|(n, &o)| (o, n)).collect();
                        let mut nt: Vec<SceneNode> = keep.iter().map(|&k| t[k].clone()).collect();
                        for n in &mut nt {
                            n.parent = n.parent.and_then(|p| remap.get(&p).copied());
                        }
                        *t = nt;
                        true
                    }
                    None => false,
                },
                None => false,
            };
            if ok {
                g.scene.taken_out(r, view, names);
                g.scene.queue_targeted(view, SceneEdit::Remove { r, node }, target);
            }
            XVal::Num(f64::from(u8::from(ok)))
        }
        // `ref add "Target|Name"`: a new node under Target; "^Name" puts it above Target
        // [documented: InsertNode; observed: both return 1 and show in the walks].
        "insertnode" | "attachmodel" => {
            let target_ref = form(args, 0).unwrap_or(r);
            // Modes 1 and 3 insert, 0 and 2 remove [documented: InsertNode's addOrRemove
            // table]. InsertNode removal remains a follow-up; the attachment producer
            // separately consumes modes 0/2 with exact instance ownership.
            let mode = num(args, 1, 1.0);
            let add = mode as i64 & 1 == 1;
            let spec = text(args, 2);
            // [hypothesis: bare model path without nodeName| used by base-WEAP attachments;
            // GECK Wiki AttachModel documents only nodeName|path]. Restrict the bare-path
            // arm to base WEAP forms so non-weapon references without `nodeName|` preserve
            // the existing `0` no-op behavior [design].
            let (target, what) = match spec.split_once('|') {
                Some(pair) => pair,
                None if name == "attachmodel"
                    && !spec.trim().is_empty()
                    && g.data.sig(target_ref).as_ref() == Some(b"WEAP") =>
                {
                    ("", spec.trim())
                }
                None => return Some(Ok(zero)),
            };
            // JIPPPLN's runtime node lists (`crate::nvse_jippp`) keep every well-formed call.
            (crate::ext_calls::EXTENDER.record_runtime_node)(g, target_ref, name == "attachmodel", &spec, mode);
            let player_both = target_ref == FormId::PLAYER_REF && g.scene.uses_separate_player_models();
            if name == "attachmodel" && mode.is_finite() && (0.0..=3.0).contains(&mode) && mode.fract() == 0.0 {
                if add {
                    g.scene.want_model(what);
                }
                // On the player with separate 1st/3rd-person models, AttachModel has no
                // pcModel selector and applies to both models (matching InsertNode), so
                // 1st-person mods (B42 Inject / Interact / Loot / Optics) attach and
                // detach on both rigs wherever the target node exists [hypothesis:
                // observed in gl_B42Inject.txt, ln_B42Interact.txt, ln_B42Loot.txt,
                // ln_B42Optics.txt].
                if player_both {
                    for player_view in [ModelView::ThirdPerson, ModelView::FirstPerson] {
                        g.scene.attachment_change(target_ref, player_view, target, what, mode as u8);
                        if !add {
                            g.scene.detach_nodes_now(target_ref, player_view, what);
                        }
                    }
                } else {
                    g.scene.attachment_change(target_ref, view, target, what, mode as u8);
                    if !add {
                        g.scene.detach_nodes_now(target_ref, view, what);
                    }
                    if target_ref != FormId::PLAYER_REF
                        && crate::functions::items::equipped_weapon(g, FormId::PLAYER_REF) == Some(target_ref)
                    {
                        g.sync_equipped_weapon_attachments();
                    }
                }
            }
            if !add {
                return Some(Ok(zero));
            }
            if name == "insertnode" {
                // Into every drawn model of the reference, the player's both; a model
                // drawn later gets it from the runtime node list
                // (`Game::insert_runtime_nodes`) [hypothesis: B42 True Leaning inserts
                // under Camera1st, a node of the first-person skeleton only, with no model
                // named; observed: mods_reference ln_B42Leaning.txt]. When called on the
                // base form of the player's currently equipped weapon, also apply at once
                // to the player's drawn weapon hierarchy [design].
                let (as_parent, nm) = match what.strip_prefix('^') {
                    Some(n) => (true, n),
                    None => (false, what),
                };
                g.scene.asked_again(target_ref, nm);
                let mut ok = g.scene.insert_node(target_ref, target, nm, as_parent);
                if target_ref != FormId::PLAYER_REF && crate::functions::items::equipped_weapon(g, FormId::PLAYER_REF) == Some(target_ref) {
                    g.scene.asked_again(FormId::PLAYER_REF, nm);
                    ok |= g.scene.insert_node(FormId::PLAYER_REF, target, nm, as_parent);
                }
                return Some(Ok(XVal::Num(f64::from(u8::from(ok)))));
            }
            if player_both {
                let mut any = false;
                for player_view in [ModelView::ThirdPerson, ModelView::FirstPerson] {
                    if g.scene.tree_for(target_ref, player_view).is_some_and(|t| target.is_empty() || find(t, target).is_some()) {
                        g.scene.queue_for(player_view, SceneEdit::Attach { r: target_ref, target: target.to_string(), model: what.to_string() });
                        g.scene.attach_nodes_now(target_ref, player_view, target, what);
                        any = true;
                    }
                }
                return Some(Ok(XVal::Num(f64::from(u8::from(any)))));
            }
            if target_ref != FormId::PLAYER_REF
                && crate::functions::items::equipped_weapon(g, FormId::PLAYER_REF) == Some(target_ref)
            {
                return Some(Ok(XVal::Num(1.0)));
            }
            let Some(t) = g.scene.tree_for(target_ref, view) else { return Some(Ok(zero)) };
            if !target.is_empty() && find(t, target).is_none() {
                return Some(Ok(zero));
            }
            g.scene.queue_for(view, SceneEdit::Attach { r: target_ref, target: target.to_string(), model: what.to_string() });
            g.scene.attach_nodes_now(target_ref, view, target, what);
            XVal::Num(1.0)
        }
        // ---- JIP batch 9 (docs/spec-notes/jip-ui-9.md §3)
        // `block id`: a value of the block's NiMaterialProperty, 0 without one, a block
        // of that name or 3D [hypothesis: the page names no failure value].
        "getmaterialpropertyvalue" => {
            let id = num(args, 1, -1.0);
            let Some(t) = g.scene.tree_for(r, view) else { return Some(Ok(zero)) };
            let v = find(t, &text(args, 0)).and_then(|i| t[i].material).filter(|_| (0.0..9.0).contains(&id)).map_or(0.0, |m| m[id as usize]);
            XVal::Num(f64::from(v))
        }
        // `block id value`: the value, for the engine to draw; this reference's only
        // [hypothesis: the page's note says an inventory reference changes the base's
        // model]. 0 [hypothesis: as the other setters, though the page names a result].
        "setmaterialpropertyvalue" => {
            let (node, id, v) = (text(args, 0), num(args, 1, -1.0), num(args, 2, f64::NAN));
            if !(0.0..9.0).contains(&id) || !v.is_finite() {
                return Some(Ok(zero));
            }
            let (id, v) = (id as usize, v as f32);
            let mut found = false;
            if let Some(t) = g.scene.tree_for(r, view) {
                if let Some(m) = find(t, &node).and_then(|i| t[i].material.as_mut()) {
                    m[id] = v;
                    found = true;
                }
            }
            if found {
                g.scene.queue_for(view, SceneEdit::Material { r, node, id, v });
            }
            zero
        }
        // `block [getWorld] [pcModel]` (the three variables taken out by the VM): 1 and
        // the translation, or 0 and the variables unchanged [documented]. The world
        // position adds the nodes above and the reference's own place, turned as it is
        // drawn (`node_place`). The selected player
        // model uses its own mirror.
        "getnifblocktranslationalt" => {
            let world = num(args, 1, 0.0) != 0.0;
            let Some((pos, _)) = node_place_for(g, r, &text(args, 0), world, view) else { return Some(Ok(outputs(g, 0.0, &[]))) };
            outputs(g, 1.0, &pos.map(f64::from))
        }
        // `block [which] [pcModel]`: 0 extrinsic to the parent (as GetNifBlockRotation),
        // 1 extrinsic in the world, 2/3 decompose the transpose (`m`, the drawn rotation
        // matrix) with the same ZYX Euler extraction [documented: the page's table;
        // observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30,
        // 2026-11-24, `w6_t1_04_nif_trans_rot_alt`
        // (`tools/capture/nvse/catalogs/wave6_t1_nif_rot_alt.json`, `jip-ui-9.md` §3):
        // `r0=(-1.9,0.4,23.5) -> r2=(1.9,0.4,-23.5)` and
        // `r1=(89.0,83.1,80.7) -> r3=(-89.2,-81.7,82.3)`].
        "getnifblockrotationalt" => {
            let which = num(args, 1, 0.0) as i64;
            let Some((_, m)) = node_place_for(g, r, &text(args, 0), which == 1 || which == 3, view) else { return Some(Ok(outputs(g, 0.0, &[]))) };
            let a = if which >= 2 { extrinsic_angles(&m) } else { drawn_angles(&m) };
            outputs(g, 1.0, &a.map(f64::from))
        }
        // `form block` (formatted by the VM): the form's model has a node of that exact name [observed:
        // "projectilenode" 0 where "ProjectileNode" is 1].
        "modelhasblock" => {
            let (Some(f), want) = (form(args, 0), text(args, 1)) else { return Some(Ok(zero)) };
            // A published reference tree includes instance-only nodes absent from
            // MODL. Its exact-name answer, even for an empty tree, is authoritative
            // (nif-player-model-selection.md, ModelHasBlock). Keep file fallback (plus
            // base-form InsertNode entries) for base forms and references awaiting their
            // first publication.
            let reference = f == FormId::PLAYER_REF
                || crate::ext_state::nvse_jg_nif::is_camera_overlay_ref(f)
                || g.world.placed.get(f).is_some()
                || g.world.peek(f).is_some();
            // On the player with separate 1st/3rd-person models, follow the active
            // camera view (`g.senses.first_person`), matching omitted-`pcModel` JIP
            // queries (`w4d_43_nif_selector_and_ui_entities`) so 1st-person scripts
            // gating on `PC1st && ModelHasBlock Player "..."` after 1st-person renames
            // (`pcModel = 2`) observe the 1st-person rig rather than untouched 3rd-person
            // nodes [hypothesis: nif-player-model-selection.md].
            let block_view = if f == FormId::PLAYER_REF && g.scene.uses_separate_player_models() {
                if g.senses.first_person { ModelView::FirstPerson } else { ModelView::ThirdPerson }
            } else {
                ModelView::Reference
            };
            let published = if reference {
                g.scene.tree_for(f, block_view).map(|nodes| !want.is_empty() && nodes.iter().any(|node| node.name == want))
            } else {
                None
            };
            let found = published.unwrap_or_else(|| {
                (!want.is_empty() && g.jippp.has_inserted_node(f, &want))
                    || model_of(g, f).is_some_and(|m| mesh_file_has_block(&format!("meshes\\{m}"), &want))
            });
            XVal::Num(f64::from(u8::from(found)))
        }
        _ => return None,
    };
    Some(Ok(v))
}

/// The most mesh-file answers [`mesh_file_has_block`] keeps; past it the table starts
/// again empty, so a session asking about every model never grows it unbounded [design].
const MESH_BLOCK_CACHE_LIMIT: usize = 4096;

/// [`mesh_file_has_block`]'s answers for non-empty names: the read roots' generation they
/// were read under ([`crate::mod_files::roots_generation`]) and, by (Data path, name),
/// whether the file names the block.
type MeshBlockCache = Option<(u64, HashMap<(String, String), bool>)>;

static MESH_BLOCK_CACHE: std::sync::Mutex<MeshBlockCache> = std::sync::Mutex::new(None);

/// Whether the mesh file at the Data path `path` names a block exactly `want`
/// ([`crate::mod_files::nif_has_name`] over the file the host reads). ModelHasBlock's
/// file fallback asked the host for the whole file each call, an archive read and
/// decompression [observed: 2026-12-12, the script profiler, 244-plugin load order:
/// `ModelHasBlock` 120 µs a call, up to 1 ms, from the start's Script Runner files]; the
/// answer for a non-empty name is kept until the read roots change, which is when the
/// host's files can (`mod_files::set_roots` / `update_roots`); this session's own file
/// writes never reach the host reader. An empty name is never named, and is still asked
/// of the host each time as before.
fn mesh_file_has_block(path: &str, want: &str) -> bool {
    if want.is_empty() {
        return crate::mod_files::read_data(path).is_some_and(|bytes| crate::mod_files::nif_has_name(&bytes, want));
    }
    let generation = crate::mod_files::roots_generation();
    let key = (path.to_string(), want.to_string());
    if let Ok(cache) = MESH_BLOCK_CACHE.lock() {
        if let Some((cached, answers)) = cache.as_ref() {
            if *cached == generation {
                if let Some(&found) = answers.get(&key) {
                    return found;
                }
            }
        }
    }
    // Read with the lock released; kept under the generation taken before the read, so
    // roots changed meanwhile make the next call read again.
    let found = crate::mod_files::read_data(path).is_some_and(|bytes| crate::mod_files::nif_has_name(&bytes, want));
    if let Ok(mut cache) = MESH_BLOCK_CACHE.lock() {
        let (cached, answers) = cache.get_or_insert_with(|| (generation, HashMap::new()));
        if *cached != generation {
            *cached = generation;
            answers.clear();
        }
        if answers.len() >= MESH_BLOCK_CACHE_LIMIT {
            answers.clear();
        }
        answers.insert(key, found);
    }
    found
}

#[cfg(test)]
#[path = "nif_blocks_gate_tests.rs"]
mod gate_tests;
