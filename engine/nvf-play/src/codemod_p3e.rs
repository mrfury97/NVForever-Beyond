//! Code Mods 0.3 Pillar 5 (`anim-ik` / `anim.rig`) engine bridge (`nvf-play`).
//!
//! Thread-safe `Arc<Mutex<Inner>>` bridge between `fnv-codemod`'s `Phase3eHost`
//! and `engine/nvforever`'s `CodemodAnimIkPlugin`:
//! - Tracks active skinned `.glb`/`.gltf` rigs, procedural IK layers, and active
//!   physics-blended ragdoll layers per `OwnerScope`.
//! - Queues `Phase3eEngineOp`s for the Bevy main world.
//! - Supports `report_finished_handle` -> `drain_finished_handles()` reclamation
//!   when a `.glb` rig fails to load on the engine side.
//! - Retires every resource cleanly on `HandlesReleased`, `LayersCleared`, and
//!   `OwnerRetired` with zero vanilla impact when no `anim.rig` mod is active.

use bevy::prelude::Resource;
pub use fnv_codemod;
use fnv_codemod::modifiers::{LayerName, OwnerScope};
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase3e::{
    ActiveRagdollSpec, IkTargetSpec, Phase3eAction, Phase3eCommand, Phase3eHost, RagdollBoneGroup,
    SkinnedRigSpec, IK_LAYER_TARGET_PREFIX, RAGDOLL_LAYER_TARGET_PREFIX,
};
use fnv_codemod::ScopeEvent;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

/// Engine-side operation drained each frame by `engine/nvforever/src/codemod_anim_ik.rs`.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3eEngineOp {
    SpawnSkinnedRig {
        owner: OwnerScope,
        token: HandleToken,
        spec: SkinnedRigSpec,
    },
    SetRigTransform {
        owner: OwnerScope,
        token: HandleToken,
        pos: [f32; 3],
        rot: [f32; 4],
        scale: f32,
    },
    PlayRigClip {
        owner: OwnerScope,
        token: HandleToken,
        clip_name: String,
        weight: f32,
        speed: f32,
        looping: bool,
        blend_secs: f32,
    },
    StopRigClip {
        owner: OwnerScope,
        token: HandleToken,
        clip_name: String,
        blend_out_secs: f32,
    },
    SetRigJointOverride {
        owner: OwnerScope,
        token: HandleToken,
        joint_name: String,
        rot_euler_deg: [f32; 3],
        pos_offset: [f32; 3],
        weight: f32,
    },
    ClearRigJointOverride {
        owner: OwnerScope,
        token: HandleToken,
        joint_name: String,
    },
    DestroySkinnedRig {
        owner: OwnerScope,
        token: HandleToken,
    },
    ImpulseActiveRagdoll {
        owner: OwnerScope,
        actor: u32,
        bone_group: RagdollBoneGroup,
        impulse: [f32; 3],
        duration_secs: f32,
    },
    IkLayersChanged,
    RagdollLayersChanged,
    RetireOwner {
        owner: OwnerScope,
    },
}

/// Snapshot of an active IK target layer in deterministic `(mod_id, layer)` order.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveIkLayer {
    pub owner: OwnerScope,
    pub layer: LayerName,
    pub spec: IkTargetSpec,
}

/// Snapshot of an active physics-blended ragdoll layer in deterministic `(mod_id, layer)` order.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveRagdollLayer {
    pub owner: OwnerScope,
    pub layer: LayerName,
    pub spec: ActiveRagdollSpec,
}

#[derive(Default)]
struct Inner {
    rigs: BTreeMap<(OwnerScope, HandleToken), String>,
    ik_layers: BTreeMap<(OwnerScope, LayerName), IkTargetSpec>,
    ragdoll_layers: BTreeMap<(OwnerScope, LayerName), ActiveRagdollSpec>,
    engine_ops: Vec<Phase3eEngineOp>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
}

/// Thread-safe engine bridge for API 0.3 Pillar 5 (`anim-ik`).
#[derive(Resource, Clone, Default)]
pub struct Phase3eBridge {
    inner: Arc<Mutex<Inner>>,
}

impl Phase3eBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drain pending engine operations for `CodemodAnimIkPlugin`.
    pub fn drain_engine_ops(&self) -> Vec<Phase3eEngineOp> {
        std::mem::take(&mut self.lock().engine_ops)
    }

    /// Report a skinned rig handle that failed to load on the engine side so
    /// `OwnedHandleRegistry` reclaims it cleanly.
    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        let mut inner = self.lock();
        inner.rigs.remove(&(owner.clone(), token));
        inner.finished_handles.push((owner, token));
    }

    /// Return all active IK target layers in deterministic `(mod_id, layer, generation)` order.
    pub fn active_ik_layers(&self) -> Vec<ActiveIkLayer> {
        let inner = self.lock();
        let mut out: Vec<ActiveIkLayer> = inner
            .ik_layers
            .iter()
            .map(|((owner, layer), spec)| ActiveIkLayer {
                owner: owner.clone(),
                layer: layer.clone(),
                spec: spec.clone(),
            })
            .collect();
        out.sort_by(|a, b| {
            a.owner
                .mod_id
                .cmp(&b.owner.mod_id)
                .then_with(|| a.layer.as_str().cmp(b.layer.as_str()))
                .then_with(|| a.owner.generation.cmp(&b.owner.generation))
        });
        out
    }

    /// Return all active ragdoll layers in deterministic `(mod_id, layer, generation)` order.
    pub fn active_ragdoll_layers(&self) -> Vec<ActiveRagdollLayer> {
        let inner = self.lock();
        let mut out: Vec<ActiveRagdollLayer> = inner
            .ragdoll_layers
            .iter()
            .map(|((owner, layer), spec)| ActiveRagdollLayer {
                owner: owner.clone(),
                layer: layer.clone(),
                spec: spec.clone(),
            })
            .collect();
        out.sort_by(|a, b| {
            a.owner
                .mod_id
                .cmp(&b.owner.mod_id)
                .then_with(|| a.layer.as_str().cmp(b.layer.as_str()))
                .then_with(|| a.owner.generation.cmp(&b.owner.generation))
        });
        out
    }

    /// Whether any IK or active ragdoll layer is currently active.
    pub fn has_active_layers(&self) -> bool {
        let inner = self.lock();
        !inner.ik_layers.is_empty() || !inner.ragdoll_layers.is_empty()
    }
}

impl Phase3eHost for Phase3eBridge {
    fn apply_actions(&self, actions: &[Phase3eAction]) {
        let mut inner = self.lock();
        for action in actions {
            match action {
                Phase3eAction::Command { owner, command } => match command {
                    Phase3eCommand::SpawnSkinnedRig { token, spec } => {
                        inner
                            .rigs
                            .insert((owner.clone(), *token), spec.asset_path.clone());
                        inner.engine_ops.push(Phase3eEngineOp::SpawnSkinnedRig {
                            owner: owner.clone(),
                            token: *token,
                            spec: spec.clone(),
                        });
                    }
                    Phase3eCommand::SetRigTransform {
                        token,
                        pos,
                        rot,
                        scale,
                    } => {
                        inner.engine_ops.push(Phase3eEngineOp::SetRigTransform {
                            owner: owner.clone(),
                            token: *token,
                            pos: *pos,
                            rot: *rot,
                            scale: *scale,
                        });
                    }
                    Phase3eCommand::PlayRigClip {
                        token,
                        clip_name,
                        weight,
                        speed,
                        looping,
                        blend_secs,
                    } => {
                        inner.engine_ops.push(Phase3eEngineOp::PlayRigClip {
                            owner: owner.clone(),
                            token: *token,
                            clip_name: clip_name.clone(),
                            weight: *weight,
                            speed: *speed,
                            looping: *looping,
                            blend_secs: *blend_secs,
                        });
                    }
                    Phase3eCommand::StopRigClip {
                        token,
                        clip_name,
                        blend_out_secs,
                    } => {
                        inner.engine_ops.push(Phase3eEngineOp::StopRigClip {
                            owner: owner.clone(),
                            token: *token,
                            clip_name: clip_name.clone(),
                            blend_out_secs: *blend_out_secs,
                        });
                    }
                    Phase3eCommand::SetRigJointOverride {
                        token,
                        joint_name,
                        rot_euler_deg,
                        pos_offset,
                        weight,
                    } => {
                        inner.engine_ops.push(Phase3eEngineOp::SetRigJointOverride {
                            owner: owner.clone(),
                            token: *token,
                            joint_name: joint_name.clone(),
                            rot_euler_deg: *rot_euler_deg,
                            pos_offset: *pos_offset,
                            weight: *weight,
                        });
                    }
                    Phase3eCommand::ClearRigJointOverride { token, joint_name } => {
                        inner
                            .engine_ops
                            .push(Phase3eEngineOp::ClearRigJointOverride {
                                owner: owner.clone(),
                                token: *token,
                                joint_name: joint_name.clone(),
                            });
                    }
                    Phase3eCommand::DestroySkinnedRig { token } => {
                        inner.rigs.remove(&(owner.clone(), *token));
                        inner.engine_ops.push(Phase3eEngineOp::DestroySkinnedRig {
                            owner: owner.clone(),
                            token: *token,
                        });
                    }
                    Phase3eCommand::SetIkTarget { layer, spec } => {
                        inner
                            .ik_layers
                            .insert((owner.clone(), layer.clone()), spec.clone());
                        inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                    }
                    Phase3eCommand::ClearIkTarget { layer } => {
                        if inner.ik_layers.remove(&(owner.clone(), layer.clone())).is_some() {
                            inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                        }
                    }
                    Phase3eCommand::ClearAllIkTargets => {
                        let before = inner.ik_layers.len();
                        inner.ik_layers.retain(|(o, _), _| o != owner);
                        if inner.ik_layers.len() != before {
                            inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                        }
                    }
                    Phase3eCommand::SetActiveRagdoll { layer, spec } => {
                        inner
                            .ragdoll_layers
                            .insert((owner.clone(), layer.clone()), spec.clone());
                        inner.engine_ops.push(Phase3eEngineOp::RagdollLayersChanged);
                    }
                    Phase3eCommand::ImpulseActiveRagdoll {
                        actor,
                        bone_group,
                        impulse,
                        duration_secs,
                    } => {
                        inner
                            .engine_ops
                            .push(Phase3eEngineOp::ImpulseActiveRagdoll {
                                owner: owner.clone(),
                                actor: *actor,
                                bone_group: *bone_group,
                                impulse: *impulse,
                                duration_secs: *duration_secs,
                            });
                    }
                    Phase3eCommand::ClearActiveRagdoll { layer } => {
                        if inner
                            .ragdoll_layers
                            .remove(&(owner.clone(), layer.clone()))
                            .is_some()
                        {
                            inner.engine_ops.push(Phase3eEngineOp::RagdollLayersChanged);
                        }
                    }
                },
                Phase3eAction::Scope(event) => match event {
                    ScopeEvent::HandlesReleased { owner, released } => {
                        for (token, res) in released {
                            if res.kind == HandleKind::SkinnedRig
                                && inner.rigs.remove(&(owner.clone(), *token)).is_some()
                            {
                                inner.engine_ops.push(Phase3eEngineOp::DestroySkinnedRig {
                                    owner: owner.clone(),
                                    token: *token,
                                });
                            }
                        }
                    }
                    ScopeEvent::LayersCleared {
                        owner,
                        name,
                        targets,
                    } => {
                        let mut ik_changed = false;
                        let mut ragdoll_changed = false;
                        for target in targets {
                            if target.starts_with(IK_LAYER_TARGET_PREFIX)
                                && inner.ik_layers.remove(&(owner.clone(), name.clone())).is_some()
                            {
                                ik_changed = true;
                            }
                            if target.starts_with(RAGDOLL_LAYER_TARGET_PREFIX)
                                && inner
                                    .ragdoll_layers
                                    .remove(&(owner.clone(), name.clone()))
                                    .is_some()
                            {
                                ragdoll_changed = true;
                            }
                        }
                        if ik_changed {
                            inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                        }
                        if ragdoll_changed {
                            inner.engine_ops.push(Phase3eEngineOp::RagdollLayersChanged);
                        }
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        let rig_tokens: Vec<HandleToken> = inner
                            .rigs
                            .keys()
                            .filter(|(o, _)| o == owner)
                            .map(|(_, t)| *t)
                            .collect();
                        for token in rig_tokens {
                            inner.rigs.remove(&(owner.clone(), token));
                            inner.engine_ops.push(Phase3eEngineOp::DestroySkinnedRig {
                                owner: owner.clone(),
                                token,
                            });
                        }
                        let ik_before = inner.ik_layers.len();
                        inner.ik_layers.retain(|(o, _), _| o != owner);
                        if inner.ik_layers.len() != ik_before {
                            inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                        }
                        let rd_before = inner.ragdoll_layers.len();
                        inner.ragdoll_layers.retain(|(o, _), _| o != owner);
                        if inner.ragdoll_layers.len() != rd_before {
                            inner.engine_ops.push(Phase3eEngineOp::RagdollLayersChanged);
                        }
                        inner.engine_ops.push(Phase3eEngineOp::RetireOwner {
                            owner: owner.clone(),
                        });
                    }
                },
            }
        }
    }

    fn ik_layer_count(&self, mod_id: &str) -> usize {
        self.lock()
            .ik_layers
            .keys()
            .filter(|(o, _)| o.mod_id.as_ref() == mod_id)
            .count()
    }

    fn has_ik_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.lock()
            .ik_layers
            .keys()
            .any(|(o, l)| o.mod_id.as_ref() == mod_id && l.as_str() == layer)
    }

    fn ragdoll_layer_count(&self, mod_id: &str) -> usize {
        self.lock()
            .ragdoll_layers
            .keys()
            .filter(|(o, _)| o.mod_id.as_ref() == mod_id)
            .count()
    }

    fn has_ragdoll_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.lock()
            .ragdoll_layers
            .keys()
            .any(|(o, l)| o.mod_id.as_ref() == mod_id && l.as_str() == layer)
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }
}
