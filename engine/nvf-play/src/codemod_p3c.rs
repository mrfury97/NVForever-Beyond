//! Code Mods 0.3 Render FX (`render.rtt` / `render.material`) engine bridge.
//!
//! Thread-safe `Arc<Mutex<Inner>>` bridge between `fnv-codemod`'s `Phase3cHost`
//! and `engine/nvforever`'s `CodemodRenderFxPlugin`:
//! - Tracks secondary RTT cameras, HUD/mesh RTT bindings and PBR material layers.
//! - Carries validated shader pairs and player-selected admission limits.
//! - Queues `Phase3cEngineOp`s for the Bevy main/render worlds.
//! - Supports `report_finished_handle` -> `drain_finished_handles()` reclamation
//!   when a resource fails.
//! - Retires every resource cleanly on `HandlesReleased`, `LayersCleared`, and
//!   `OwnerRetired` with zero vanilla impact when no render mod is active.

use bevy::math::{EulerRot, Quat, Vec3};
use bevy::prelude::Resource;
use fnv_codemod::modifiers::{LayerName, OwnerScope};
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase3c::{
    HudRttSpec, MaterialOverrideSpec, MaterialTarget, Phase3cAction, Phase3cCommand, Phase3cHost,
    PostShaderSpec, RenderCameraSpec, ShaderBudget, MATERIAL_LAYER_TARGET_PREFIX,
};
use fnv_codemod::ScopeEvent;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

/// Engine-side operation drained each frame by `engine/nvforever/src/codemod_render_fx.rs`.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3cEngineOp {
    RegisterPostShader {
        owner: OwnerScope,
        token: HandleToken,
        spec: PostShaderSpec,
    },
    UpdatePostShaderUniforms {
        owner: OwnerScope,
        token: HandleToken,
        params: Vec<f32>,
        enabled: bool,
    },
    RemovePostShader {
        owner: OwnerScope,
        token: HandleToken,
    },
    CameraShader { owner: OwnerScope, camera: HandleToken, shader: HandleToken },
    CreateRenderCamera {
        owner: OwnerScope,
        token: HandleToken,
        spec: RenderCameraSpec,
    },
    UpdateRenderCamera {
        owner: OwnerScope,
        token: HandleToken,
        pos: [f32; 3],
        rot: [f32; 4],
        fov_deg: f32,
        enabled: bool,
    },
    BindRenderCameraToHud {
        owner: OwnerScope,
        hud_token: HandleToken,
        cam_token: HandleToken,
        rect: HudRttSpec,
    },
    RemoveHudRtt {
        owner: OwnerScope,
        hud_token: HandleToken,
    },
    BindRenderCameraToMesh {
        owner: OwnerScope,
        cam_token: HandleToken,
        mesh_token: HandleToken,
        part_name: Option<String>,
    },
    UnbindMeshRtt {
        owner: OwnerScope,
        mesh_token: HandleToken,
    },
    DestroyRenderCamera {
        owner: OwnerScope,
        token: HandleToken,
    },
    MaterialLayersChanged,
    RetireOwner {
        owner: OwnerScope,
    },
}

/// Snapshot of an active material override layer for deterministic folding.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveMaterialLayer {
    pub owner: OwnerScope,
    pub layer: LayerName,
    pub spec: MaterialOverrideSpec,
}

/// [design] Per-layer interpolation in the same game-space camera frame as
/// the arms lens. Updates replace the target without restarting the motion.
#[derive(Default)]
struct ViewmodelLayer {
    translation: Vec3,
    rotation: Quat,
    target: Vec3,
    turn: Quat,
}

impl ViewmodelLayer {
    fn set(&mut self, spec: &fnv_codemod::phase3c::ViewmodelOffset) {
        let [x, y, z] = spec.rotation_deg.map(f32::to_radians);
        self.target = Vec3::from_array(spec.offset) * spec.blend;
        self.turn = Quat::IDENTITY.slerp(Quat::from_euler(EulerRot::XYZ, x, y, z), spec.blend);
    }

    fn advance(&mut self, weight: f32) {
        self.translation = self.translation.lerp(self.target, weight);
        self.rotation = self.rotation.slerp(self.turn, weight).normalize();
    }
}

#[derive(Default)]
struct Inner {
    view: Option<fnv_codemod::phase3c::PlayerView>,
    // [design] Latest live binding wins. Removing it reveals the preceding owner.
    pipboy: Vec<(OwnerScope, HandleToken)>,
    capture: Option<OwnerScope>,
    hidden: std::collections::BTreeSet<(OwnerScope, &'static str)>,
    viewmodel: BTreeMap<(OwnerScope, LayerName), ViewmodelLayer>,
    suppress_scope: std::collections::BTreeSet<OwnerScope>,
    shader_budget: ShaderBudget,
    post_shaders: BTreeMap<(OwnerScope, HandleToken), String>,
    render_cameras: BTreeMap<(OwnerScope, HandleToken), String>,
    hud_rtts: BTreeMap<(OwnerScope, HandleToken), HandleToken>,
    material_layers: BTreeMap<(OwnerScope, LayerName), MaterialOverrideSpec>,
    engine_ops: Vec<Phase3cEngineOp>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
}

/// Thread-safe engine bridge for API 0.3 Pillar 3 (`render-fx`).
#[derive(Resource, Clone, Default)]
pub struct Phase3cBridge {
    inner: Arc<Mutex<Inner>>,
}

impl Phase3cBridge {
    /// [design] Independent layers cannot dry each other out.
    pub fn global_wetness(&self) -> f32 {
        self.lock().material_layers.values()
            .filter(|spec| spec.target == MaterialTarget::GlobalWetness)
            .filter_map(|spec| spec.wetness)
            .fold(0.0, f32::max).clamp(0.0, 1.0)
    }

    pub fn publish_player_view(&self, view: Option<fnv_codemod::phase3c::PlayerView>) {
        self.lock().view = view;
    }

    pub fn hud_hidden(&self, element: &str) -> bool {
        self.lock().hidden.iter().any(|(_, part)| *part == element)
    }

    pub fn captured_owner(&self, open: bool) -> Option<OwnerScope> {
        let mut inner = self.lock();
        if !open || inner.pipboy.last().map(|(o, _)| o) != inner.capture.as_ref() {
            inner.capture = None;
        }
        inner.capture.clone()
    }

    pub fn pipboy_camera(&self) -> Option<(OwnerScope, HandleToken)> {
        self.lock().pipboy.last().cloned()
    }

    /// [design] Once per first-person pose. A 40 ms time constant smooths
    /// stepped input without depending on refresh rate. Clearing is immediate.
    pub fn step_viewmodel(&self, dt: f32) -> Option<(Vec3, Quat)> {
        let mut inner = self.lock();
        if inner.viewmodel.is_empty() {
            return None;
        }
        let weight = 1.0 - (-dt.max(0.0) / 0.04).exp();
        let mut offset = Vec3::ZERO;
        let mut turn = Quat::IDENTITY;
        for layer in inner.viewmodel.values_mut() {
            layer.advance(weight);
            offset += layer.translation;
            turn = layer.rotation * turn;
        }
        Some((offset.clamp_length_max(fnv_codemod::phase3c::MAX_VIEWMODEL_OFFSET), turn.normalize()))
    }

    pub fn suppresses_scope_for(&self, owner: &OwnerScope) -> bool {
        self.lock().suppress_scope.contains(owner)
    }

    pub fn suppress_vanilla_scope(&self) -> bool {
        !self.lock().suppress_scope.is_empty()
    }

    pub fn set_shader_budget(&self, budget: ShaderBudget) {
        self.lock().shader_budget = budget;
    }

    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drain pending engine operations for `CodemodRenderFxPlugin`.
    pub fn drain_engine_ops(&self) -> Vec<Phase3cEngineOp> {
        std::mem::take(&mut self.lock().engine_ops)
    }

    /// Report a handle that failed or finished on the engine side (e.g., Naga WGSL
    /// validation failure) so `OwnedHandleRegistry` reclaims it and key uniqueness frees up.
    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        let mut inner = self.lock();
        inner.post_shaders.remove(&(owner.clone(), token));
        inner.pipboy.retain(|(o, t)| o != &owner || *t != token);
        inner.render_cameras.remove(&(owner.clone(), token));
        inner.hud_rtts.remove(&(owner.clone(), token));
        inner.finished_handles.push((owner, token));
    }

    /// Return all active material override layers in deterministic `(mod_id, layer)` order.
    pub fn active_material_layers(&self) -> Vec<ActiveMaterialLayer> {
        let inner = self.lock();
        let mut out: Vec<ActiveMaterialLayer> = inner
            .material_layers
            .iter()
            .map(|((owner, layer), spec)| ActiveMaterialLayer {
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

    /// Whether any material override layer is currently active.
    pub fn has_active_material_layers(&self) -> bool {
        !self.lock().material_layers.is_empty()
    }
}

impl Phase3cHost for Phase3cBridge {
    fn player_view(&self) -> Option<fnv_codemod::phase3c::PlayerView> {
        self.lock().view.clone()
    }

    fn shader_budget(&self) -> ShaderBudget { self.lock().shader_budget }

    fn apply_actions(&self, actions: &[Phase3cAction]) {
        let mut inner = self.lock();
        for action in actions {
            match action {
                Phase3cAction::Command { owner, command } => match command {
                    Phase3cCommand::RegisterPostShader { token, spec } => {
                        inner
                            .post_shaders
                            .insert((owner.clone(), *token), spec.shader_key.clone());
                        inner.engine_ops.push(Phase3cEngineOp::RegisterPostShader {
                            owner: owner.clone(),
                            token: *token,
                            spec: spec.clone(),
                        });
                    }
                    Phase3cCommand::UpdatePostShaderUniforms {
                        token,
                        params,
                        enabled,
                    } => {
                        inner
                            .engine_ops
                            .push(Phase3cEngineOp::UpdatePostShaderUniforms {
                                owner: owner.clone(),
                                token: *token,
                                params: params.clone(),
                                enabled: *enabled,
                            });
                    }
                    Phase3cCommand::RemovePostShader { token } => {
                        inner.post_shaders.remove(&(owner.clone(), *token));
                        inner.engine_ops.push(Phase3cEngineOp::RemovePostShader {
                            owner: owner.clone(),
                            token: *token,
                        });
                    }
                    Phase3cCommand::CreateRenderCamera { token, spec } => {
                        inner
                            .render_cameras
                            .insert((owner.clone(), *token), spec.camera_key.clone());
                        inner.engine_ops.push(Phase3cEngineOp::CreateRenderCamera {
                            owner: owner.clone(),
                            token: *token,
                            spec: spec.clone(),
                        });
                    }
                    Phase3cCommand::UpdateRenderCamera {
                        token,
                        pos,
                        rot,
                        fov_deg,
                        enabled,
                    } => {
                        inner.engine_ops.push(Phase3cEngineOp::UpdateRenderCamera {
                            owner: owner.clone(),
                            token: *token,
                            pos: *pos,
                            rot: *rot,
                            fov_deg: *fov_deg,
                            enabled: *enabled,
                        });
                    }
                    Phase3cCommand::BindRenderCameraToHud {
                        hud_token,
                        cam_token,
                        rect,
                    } => {
                        inner
                            .hud_rtts
                            .insert((owner.clone(), *hud_token), *cam_token);
                        inner
                            .engine_ops
                            .push(Phase3cEngineOp::BindRenderCameraToHud {
                                owner: owner.clone(),
                                hud_token: *hud_token,
                                cam_token: *cam_token,
                                rect: rect.clone(),
                            });
                    }
                    Phase3cCommand::CameraShader { camera, shader } => {
                        inner.engine_ops.push(Phase3cEngineOp::CameraShader {
                            owner: owner.clone(), camera: *camera, shader: *shader,
                        });
                    }
                    Phase3cCommand::HudHidden { element, hidden } => {
                        let key = (owner.clone(), *element);
                        if *hidden { inner.hidden.insert(key); } else { inner.hidden.remove(&key); }
                    }
                    Phase3cCommand::CapturePipboy(capture) => {
                        if inner.pipboy.last().is_some_and(|(o, _)| o == owner) {
                            inner.capture = capture.then(|| owner.clone());
                        }
                    }
                    Phase3cCommand::PipboyCamera(camera) => {
                        if camera.is_none() && inner.capture.as_ref() == Some(owner) {
                            inner.capture = None;
                        }
                        inner.pipboy.retain(|(o, _)| o != owner);
                        if let Some(token) = camera {
                            inner.pipboy.push((owner.clone(), *token));
                        }
                    }
                    Phase3cCommand::ViewmodelOffset { layer, spec } => {
                        let key = (owner.clone(), layer.clone());
                        if let Some(spec) = spec {
                            inner.viewmodel.entry(key).or_default().set(spec);
                        } else {
                            inner.viewmodel.remove(&key);
                        }
                    }
                    Phase3cCommand::SuppressVanillaScope(suppress) => {
                        if *suppress {
                            inner.suppress_scope.insert(owner.clone());
                        } else {
                            inner.suppress_scope.remove(owner);
                        }
                    }
                    Phase3cCommand::BindRenderCameraToMesh {
                        cam_token,
                        mesh_token,
                        part_name,
                    } => {
                        inner
                            .engine_ops
                            .push(Phase3cEngineOp::BindRenderCameraToMesh {
                                owner: owner.clone(),
                                cam_token: *cam_token,
                                mesh_token: *mesh_token,
                                part_name: part_name.clone(),
                            });
                    }
                    Phase3cCommand::DestroyRenderCamera { token } => {
                        inner.pipboy.retain(|(o, t)| o != owner || t != token);
                        inner.render_cameras.remove(&(owner.clone(), *token));
                        let dependent_huds: Vec<HandleToken> = inner
                            .hud_rtts
                            .iter()
                            .filter(|((o, _), cam)| o == owner && *cam == token)
                            .map(|((_, h), _)| *h)
                            .collect();
                        for h in dependent_huds {
                            inner.hud_rtts.remove(&(owner.clone(), h));
                            inner.engine_ops.push(Phase3cEngineOp::RemoveHudRtt {
                                owner: owner.clone(),
                                hud_token: h,
                            });
                        }
                        inner.engine_ops.push(Phase3cEngineOp::DestroyRenderCamera {
                            owner: owner.clone(),
                            token: *token,
                        });
                    }
                    Phase3cCommand::SetMaterialOverrideLayer { layer, spec } => {
                        inner
                            .material_layers
                            .insert((owner.clone(), layer.clone()), spec.clone());
                        inner
                            .engine_ops
                            .push(Phase3cEngineOp::MaterialLayersChanged);
                    }
                    Phase3cCommand::ClearMaterialOverrideLayer { layer } => {
                        if inner
                            .material_layers
                            .remove(&(owner.clone(), layer.clone()))
                            .is_some()
                        {
                            inner
                                .engine_ops
                                .push(Phase3cEngineOp::MaterialLayersChanged);
                        }
                    }
                },
                Phase3cAction::Scope(event) => match event {
                    ScopeEvent::LayersCleared {
                        owner,
                        name,
                        targets,
                    } => {
                        if targets.iter().any(|t| t == fnv_codemod::phase3c::VIEWMODEL_TARGET) {
                            inner.viewmodel.remove(&(owner.clone(), name.clone()));
                        }
                        if targets
                            .iter()
                            .any(|t| t.starts_with(MATERIAL_LAYER_TARGET_PREFIX))
                            && inner
                                .material_layers
                                .remove(&(owner.clone(), name.clone()))
                                .is_some()
                        {
                            inner
                                .engine_ops
                                .push(Phase3cEngineOp::MaterialLayersChanged);
                        }
                    }
                    ScopeEvent::HandlesReleased { owner, released } => {
                        for (token, res) in released {
                            match res.kind {
                                HandleKind::PostShader => {
                                    if inner.post_shaders.remove(&(owner.clone(), *token)).is_some()
                                    {
                                        inner.engine_ops.push(Phase3cEngineOp::RemovePostShader {
                                            owner: owner.clone(),
                                            token: *token,
                                        });
                                    }
                                }
                                HandleKind::RenderCamera => {
                                    inner.pipboy.retain(|(o, t)| o != owner || t != token);
                                    if inner
                                        .render_cameras
                                        .remove(&(owner.clone(), *token))
                                        .is_some()
                                    {
                                        inner.engine_ops.push(
                                            Phase3cEngineOp::DestroyRenderCamera {
                                                owner: owner.clone(),
                                                token: *token,
                                            },
                                        );
                                    }
                                }
                                HandleKind::HudRtt => {
                                    if inner.hud_rtts.remove(&(owner.clone(), *token)).is_some() {
                                        inner.engine_ops.push(Phase3cEngineOp::RemoveHudRtt {
                                            owner: owner.clone(),
                                            hud_token: *token,
                                        });
                                    }
                                }
                                HandleKind::MeshInstance => {
                                    inner.engine_ops.push(Phase3cEngineOp::UnbindMeshRtt {
                                        owner: owner.clone(),
                                        mesh_token: *token,
                                    });
                                    // Remove any material override layers specifically targeting this mesh.
                                    let before = inner.material_layers.len();
                                    inner.material_layers.retain(|(o, _), spec| {
                                        !(o == owner
                                            && spec.target == MaterialTarget::MeshHandle(*token))
                                    });
                                    if inner.material_layers.len() != before {
                                        inner
                                            .engine_ops
                                            .push(Phase3cEngineOp::MaterialLayersChanged);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        inner.pipboy.retain(|(o, _)| o != owner);
                        inner.viewmodel.retain(|(o, _), _| o != owner);
                        inner.suppress_scope.remove(owner);
                        inner.hidden.retain(|(o, _)| o != owner);
                        if inner.capture.as_ref() == Some(owner) { inner.capture = None; }
                        let had_any = inner.post_shaders.keys().any(|(o, _)| o == owner)
                            || inner.render_cameras.keys().any(|(o, _)| o == owner)
                            || inner.hud_rtts.keys().any(|(o, _)| o == owner)
                            || inner.material_layers.keys().any(|(o, _)| o == owner);
                        inner.post_shaders.retain(|(o, _), _| o != owner);
                        inner.render_cameras.retain(|(o, _), _| o != owner);
                        inner.hud_rtts.retain(|(o, _), _| o != owner);
                        let mat_before = inner.material_layers.len();
                        inner.material_layers.retain(|(o, _), _| o != owner);
                        if inner.material_layers.len() != mat_before {
                            inner
                                .engine_ops
                                .push(Phase3cEngineOp::MaterialLayersChanged);
                        }
                        if had_any {
                            inner.engine_ops.push(Phase3cEngineOp::RetireOwner {
                                owner: owner.clone(),
                            });
                        }
                    }
                },
            }
        }
    }

    fn post_shader_token(&self, mod_id: &str, shader_key: &str) -> Option<HandleToken> {
        self.lock()
            .post_shaders
            .iter()
            .find(|((o, _), k)| o.mod_id.as_ref() == mod_id && k.as_str() == shader_key)
            .map(|((_, tok), _)| *tok)
    }

    fn render_camera_token(&self, mod_id: &str, camera_key: &str) -> Option<HandleToken> {
        self.lock()
            .render_cameras
            .iter()
            .find(|((o, _), k)| o.mod_id.as_ref() == mod_id && k.as_str() == camera_key)
            .map(|((_, tok), _)| *tok)
    }

    fn material_layer_count(&self, mod_id: &str) -> usize {
        self.lock()
            .material_layers
            .keys()
            .filter(|(o, _)| o.mod_id.as_ref() == mod_id)
            .count()
    }

    fn has_material_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.lock()
            .material_layers
            .keys()
            .any(|(o, l)| o.mod_id.as_ref() == mod_id && l.as_str() == layer)
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::OwnedResource;

    #[test]
    fn viewmodel_layers_smooth_replace_and_clear_per_owner() {
        let a = OwnerScope::new(SessionEpoch::FIRST, "a", InstanceGeneration(1), TierKind::Gameplay);
        let b = OwnerScope::new(SessionEpoch::FIRST, "b", InstanceGeneration(1), TierKind::Gameplay);
        let key = LayerName::new("pose").unwrap();
        let set = |owner: &OwnerScope, x| Phase3cAction::Command {
            owner: owner.clone(),
            command: Phase3cCommand::ViewmodelOffset {
                layer: key.clone(),
                spec: Some(fnv_codemod::phase3c::ViewmodelOffset {
                    offset: [x, 0.0, 0.0], rotation_deg: [0.0, 0.0, 90.0], blend: 0.5,
                }),
            },
        };
        let fx = Phase3cBridge::new();
        assert!(fx.step_viewmodel(1.0).is_none());
        fx.apply_actions(&[set(&a, 4.0)]);
        let (first, _) = fx.step_viewmodel(0.01).unwrap();
        assert!(first.x > 0.0 && first.x < 2.0);
        fx.apply_actions(&[set(&a, 4.0)]);
        assert!(fx.step_viewmodel(0.01).unwrap().0.x > first.x);
        fx.apply_actions(&[set(&a, 6.0), set(&b, 2.0)]);
        let (offset, turn) = fx.step_viewmodel(1.0).unwrap();
        assert!((offset.x - 4.0).abs() < 1e-5);
        assert!((turn * Vec3::X).distance(Vec3::Y) < 1e-5);
        fx.apply_actions(&[Phase3cAction::Scope(ScopeEvent::LayersCleared {
            owner: b, name: key, targets: vec![fnv_codemod::phase3c::VIEWMODEL_TARGET.to_owned()],
        })]);
        assert_eq!(fx.step_viewmodel(1.0).unwrap().0.x, 3.0);
        fx.apply_actions(&[Phase3cAction::Scope(ScopeEvent::OwnerRetired {
            owner: a, reason: fnv_codemod::RetireReason::Reload, targets: vec![], released: vec![],
        })]);
        assert!(fx.step_viewmodel(1.0).is_none());
    }

    #[test]
    fn display_ownership_survives_other_owners_and_retires_by_generation() {
        let bridge = Phase3cBridge::new();
        let a = OwnerScope::new(SessionEpoch::FIRST, "a", InstanceGeneration(1), TierKind::Gameplay);
        let b = OwnerScope::new(SessionEpoch::FIRST, "b", InstanceGeneration(2), TierKind::Gameplay);
        let token = HandleToken::new(42).unwrap();
        let command = |owner: &OwnerScope, command| Phase3cAction::Command { owner: owner.clone(), command };
        for owner in [&a, &b] {
            bridge.apply_actions(&[
                command(owner, Phase3cCommand::PipboyCamera(Some(token))),
                command(owner, Phase3cCommand::SuppressVanillaScope(true)),
            ]);
        }
        bridge.apply_actions(&[
            command(&b, Phase3cCommand::CapturePipboy(true)),
            command(&b, Phase3cCommand::HudHidden { element: "ammo", hidden: true }),
        ]);
        assert!(bridge.hud_hidden("ammo"));
        assert_eq!(bridge.captured_owner(true), Some(b.clone()));
        assert!(bridge.captured_owner(false).is_none());
        assert!(bridge.captured_owner(true).is_none());
        assert_eq!(bridge.pipboy_camera(), Some((b.clone(), token)));
        bridge.apply_actions(&[Phase3cAction::Scope(ScopeEvent::OwnerRetired {
            owner: b.clone(),
            reason: fnv_codemod::RetireReason::Reload,
            targets: vec![],
            released: vec![],
        })]);
        assert!(bridge.suppresses_scope_for(&a));
        assert!(!bridge.suppresses_scope_for(&b));
        assert!(!bridge.hud_hidden("ammo"));
        assert_eq!(bridge.pipboy_camera(), Some((a.clone(), token)));
        assert!(bridge.suppress_vanilla_scope());
        bridge.apply_actions(&[
            command(&a, Phase3cCommand::DestroyRenderCamera { token }),
            command(&a, Phase3cCommand::SuppressVanillaScope(false)),
        ]);
        assert!(bridge.pipboy_camera().is_none());
        assert!(!bridge.suppress_vanilla_scope());
    }

    #[test]
    fn mesh_instance_release_emits_unbind_mesh_rtt() {
        let bridge = Phase3cBridge::new();
        let owner = OwnerScope::new(
            SessionEpoch::FIRST,
            "m",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let mesh_tok = HandleToken::new(42).unwrap();
        bridge.apply_actions(&[Phase3cAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner.clone(),
            released: vec![(mesh_tok, OwnedResource::new(HandleKind::MeshInstance, 0))],
        })]);
        let ops = bridge.drain_engine_ops();
        assert_eq!(
            ops,
            vec![Phase3cEngineOp::UnbindMeshRtt {
                owner,
                mesh_token: mesh_tok,
            }]
        );
    }
}
