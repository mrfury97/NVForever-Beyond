//! The state `nvse_jippp` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::HashMap;

/// JIP PP LN's session state.
#[derive(Debug, Default)]
pub struct JipppState {
    /// The runtime node lists, by base form or reference.
    pub nodes: HashMap<FormId, Vec<RuntimeNode>>,
    /// Base `WEAP` form whose `AttachModel` entries were last replayed onto `PLAYER_REF`,
    /// so swapping between two weapons that share an attachment NIF still tears down the
    /// previous weapon's instance (`mode = 2`) and spawns a fresh one (`mode = 3`) [design].
    pub replayed_weapon: Option<FormId>,
    /// Base-`WEAP` `AttachModel` `(target, model)` entries currently replayed onto
    /// `PLAYER_REF`'s drawn weapon hierarchy so unequipping or swapping detaches them
    /// cleanly [design].
    pub replayed_weapon_attachments: Vec<(String, String)>,
    /// Each replayed attachment's model as `SceneMirror::attach_nodes_now` reads it (suffix,
    /// file key), kept beside [`JipppState::replayed_weapon_attachments`] so a frame in
    /// which nothing changed is told apart without allocating [design].
    pub replayed_weapon_specs: Vec<Option<(String, String)>>,
    /// How many forms [`JipppState::nodes`] had when all of them were last put in the
    /// mirror's watched set (`None`: not yet, or the lists were replaced). Forms are only
    /// ever added to the lists (`entry().or_default()`; a cleared list keeps its form) except
    /// when a session's lists replace them all ([`JipppState::lists_replaced`]), so a count
    /// that has not changed means no form is new [design].
    pub watched_forms: Option<usize>,
    /// The drawn forms of a frame, kept to reuse the allocation.
    pub drawn: Vec<FormId>,
    /// ClampToGround calls, for the engine (which knows the ground) to take.
    pub clamp: Vec<FormId>,
}

/// One entry of a form's runtime node list: an InsertNode or AttachModel call (or an
/// AttachFormModel / CopyRuntimeNodes copy of one) [documented: HasRuntimeNode, "the
/// runtime data created by AttachModel and InsertNode"].
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeNode {
    /// AttachModel's (a model under a node) rather than InsertNode's (a new node).
    pub attached: bool,
    /// The call's `"Target|Name"` (or `"Target|model.nif"`) as given.
    pub spec: String,
    /// The plugin whose script made it (ClearRuntimeNodes clears its caller's only).
    pub plugin: String,
}

/// A runtime node list's InsertNode entries as `(target, name, as_parent)`: `"Target|Name"`,
/// `^Name` for a node between the target and its parent [documented: InsertNode].
pub fn inserted_entries(list: &[RuntimeNode]) -> impl Iterator<Item = (&str, &str, bool)> + '_ {
    list.iter().filter(|n| !n.attached).filter_map(|n| {
        let (target, what) = n.spec.split_once('|')?;
        Some(match what.strip_prefix('^') {
            Some(name) => (target, name, true),
            None => (target, what, false),
        })
    })
}

/// A weapon's AttachModel entries as the equipped weapon's replay reads them:
/// `(target, model)`, an empty or missing target being the weapon's root `"Weapon"`
/// [hypothesis: base-WEAP AttachModel overrides apply to the equipped player weapon
/// hierarchy, as `Game::sync_equipped_weapon_attachments` says].
pub fn weapon_attachments(list: &[RuntimeNode]) -> impl Iterator<Item = (&str, &str)> + '_ {
    list.iter().filter(|n| n.attached).filter_map(|n| {
        let (raw_target, what) = match n.spec.split_once('|') {
            Some((t, w)) => (t.trim(), w.trim()),
            None => ("", n.spec.trim()),
        };
        if what.is_empty() {
            return None;
        }
        Some((if raw_target.is_empty() { "Weapon" } else { raw_target }, what))
    })
}

impl Game<'_> {
    /// A reference's InsertNode entries in each of its drawn models that lacks them: a
    /// model drawn after the call (the player's before its 3D is built, as a Script Runner
    /// file at a load) or drawn anew (the player's body rebuilt) [documented: the
    /// addOrRemove table as ext-jippp.md §1 gives it, mode 3 also at once on a drawn
    /// reference; hypothesis: the list's nodes are built into the 3D whenever it is
    /// built]. Each frame (`Game::tick`); when `f` is the player's currently equipped
    /// weapon base form, its `InsertNode` entries are also replayed into `PLAYER_REF`'s
    /// drawn models so weapon-attached helper nodes (e.g. `##SightingNode|^##SightHelper`)
    /// appear in the equipped weapon hierarchy [design].
    ///
    /// The work follows the forms the mirror holds a tree of (a handful) and the equipped
    /// weapon, not the size of the lists (thousands of forms with a large mod list): a form
    /// with no tree has no model to put a node in, and nothing is cloned for it. A form
    /// drawn later still gets its nodes because every form with a list is in the mirror's
    /// watched set (the engine tells a watched reference's tree once it is drawn), and the
    /// watched set never shrinks: the forms are put in it at the first frame after they
    /// gain a list, as the old per-frame pass over every list did, and not again
    /// ([`JipppState::watched_forms`]) [design].
    pub fn insert_runtime_nodes(&mut self) {
        if self.jippp.nodes.is_empty() && self.jippp.replayed_weapon_attachments.is_empty() {
            return;
        }
        if self.jippp.watched_forms != Some(self.jippp.nodes.len()) {
            for &f in self.jippp.nodes.keys() {
                self.scene.watch(f);
            }
            self.jippp.watched_forms = Some(self.jippp.nodes.len());
        }
        let equipped_weapon = crate::functions::items::equipped_weapon(self, FormId::PLAYER_REF);
        let mut drawn = std::mem::take(&mut self.jippp.drawn);
        self.scene.drawn_forms_into(&mut drawn);
        let nodes = &self.jippp.nodes;
        let scene = &mut self.scene;
        for &f in &drawn {
            let Some(list) = nodes.get(&f) else { continue };
            for (target, name, as_parent) in inserted_entries(list) {
                scene.insert_node(f, target, name, as_parent);
            }
        }
        // The equipped weapon's own nodes into the player's models (a base form has no
        // tree of its own; the player's models are looked up by key, so this costs a few
        // lookups while the player is not drawn).
        if let Some(w) = equipped_weapon.filter(|&w| w != FormId::PLAYER_REF) {
            if let Some(list) = nodes.get(&w) {
                for (target, name, as_parent) in inserted_entries(list) {
                    scene.insert_node(FormId::PLAYER_REF, target, name, as_parent);
                }
            }
        }
        self.jippp.drawn = drawn;
        self.sync_weapon_attachments_for(equipped_weapon);
    }

    /// Replay `AttachModel` entries recorded on the player's currently equipped base `WEAP`
    /// form onto `PLAYER_REF`'s drawn rigs (mapping an empty/root target to `"Weapon"`), and
    /// detach previously replayed weapon attachments (`mode = 2`) before re-attaching
    /// (`mode = 3`) on unequip or weapon swap [hypothesis: base-WEAP AttachModel overrides
    /// apply to the equipped player weapon hierarchy; design: emit mode 2/3 transitions
    /// keyed by `replayed_weapon` so shared-NIF weapon swaps refresh cleanly].
    pub fn sync_equipped_weapon_attachments(&mut self) {
        let equipped_weapon = crate::functions::items::equipped_weapon(self, FormId::PLAYER_REF);
        self.sync_weapon_attachments_for(equipped_weapon);
    }

    /// The player's models the equipped weapon's attachments are replayed into.
    pub fn weapon_views(&self) -> &'static [crate::nif_blocks::ModelView] {
        use crate::nif_blocks::ModelView;
        if self.scene.uses_separate_player_models() {
            &[ModelView::ThirdPerson, ModelView::FirstPerson]
        } else {
            &[ModelView::Reference]
        }
    }

    /// Whether [`Game::sync_equipped_weapon_attachments`] would change nothing this frame:
    /// the same weapon, the same entries in the same order as last replayed, and every
    /// replayed model shown in each of the player's models already (or not showable yet,
    /// its file asked for). Allocates nothing [design].
    pub fn weapon_attachments_settled(&self, equipped_weapon: Option<FormId>) -> bool {
        if equipped_weapon != self.jippp.replayed_weapon {
            return false;
        }
        let list = equipped_weapon.and_then(|w| self.jippp.nodes.get(&w)).map_or(&[][..], Vec::as_slice);
        let prev = &self.jippp.replayed_weapon_attachments;
        let mut same = 0;
        for (target, model) in weapon_attachments(list) {
            match prev.get(same) {
                Some((t, m)) if t == target && m == model => same += 1,
                _ => return false,
            }
        }
        if same != prev.len() || self.jippp.replayed_weapon_specs.len() != prev.len() {
            return false;
        }
        let views = self.weapon_views();
        prev.iter()
            .zip(&self.jippp.replayed_weapon_specs)
            .all(|((target, _), spec)| views.iter().all(|&v| self.scene.attach_settled(FormId::PLAYER_REF, v, target, spec.as_ref())))
    }

    pub fn sync_weapon_attachments_for(&mut self, equipped_weapon: Option<FormId>) {
        if self.weapon_attachments_settled(equipped_weapon) {
            return;
        }
        let wanted: Vec<(String, String)> = equipped_weapon
            .and_then(|w| self.jippp.nodes.get(&w))
            .map(|list| weapon_attachments(list).map(|(t, m)| (t.to_string(), m.to_string())).collect())
            .unwrap_or_default();
        let views = self.weapon_views();

        let weapon_changed = equipped_weapon != self.jippp.replayed_weapon;
        let prev = std::mem::take(&mut self.jippp.replayed_weapon_attachments);
        for (target, model) in &prev {
            if weapon_changed || !wanted.iter().any(|w| w.0 == *target && w.1 == *model) {
                for &v in views {
                    self.scene.replay_attachment_change(FormId::PLAYER_REF, v, target, model, 2);
                    self.scene.detach_nodes_now(FormId::PLAYER_REF, v, model);
                }
            }
        }
        for (target, model) in &wanted {
            if weapon_changed || !prev.iter().any(|p| p.0 == *target && p.1 == *model) {
                self.scene.want_model(model);
                for &v in views {
                    self.scene.replay_attachment_change(FormId::PLAYER_REF, v, target, model, 3);
                }
            }
            for &v in views {
                self.scene.attach_nodes_now(FormId::PLAYER_REF, v, target, model);
            }
        }
        self.jippp.replayed_weapon = equipped_weapon;
        self.jippp.replayed_weapon_specs = wanted.iter().map(|(_, model)| crate::nif_blocks::attach_spec(model)).collect();
        self.jippp.replayed_weapon_attachments = wanted;
    }
}

impl JipppState {
    /// Whether `f` has an `InsertNode` entry whose inserted block name matches
    /// `exact_name` case-sensitively [documented: ModelHasBlock includes nodes inserted
    /// into the model].
    pub fn has_inserted_node(&self, f: FormId, exact_name: &str) -> bool {
        self.nodes
            .get(&f)
            .is_some_and(|list| list.iter().any(|n| !n.attached && added_name(&n.spec) == Some(exact_name)))
    }

    /// The lists were replaced as a whole (a session's, `Game::put_session`): every form
    /// is put in the mirror's watched set again at the next frame [design].
    pub fn lists_replaced(&mut self) {
        self.watched_forms = None;
    }
}

/// The node a spec adds: the part after `|`, without InsertNode's `^` [documented:
/// InsertNode].
pub fn added_name(spec: &str) -> Option<&str> {
    spec.split_once('|').map(|(_, n)| n.trim_start_matches('^'))
}
