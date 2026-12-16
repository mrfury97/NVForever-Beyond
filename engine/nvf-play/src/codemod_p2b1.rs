//! Live engine bridge for Code Mods 0.2 Phase 2B.1 (`hud-overlay` & `combat-pipeline`).
//!
//! Connects `fnv_codemod::Host` to `engine/nvforever` (`codemod_hud`,
//! `codemod_projectiles`) and `engine/nvf-play` (`combat` `on-pre-damage` &
//! custom projectile impact damage).

use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2b1::{
    Phase2b1Action, Phase2b1Command, Phase2b1Host, ScreenPoint,
};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

/// Read-only main gameplay camera projection snapshot updated each frame by
/// `engine/nvforever/src/codemod_hud.rs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct CameraProjectionSnapshot {
    /// Combined `clip_from_view * view_from_world` matrix in Bevy Y-up space.
    pub view_proj: Mat4,
    /// Camera world position in Bevy Y-up space.
    pub cam_pos: Vec3,
    /// Camera forward unit vector in Bevy Y-up space (`-Z` in camera local).
    pub cam_forward: Vec3,
    /// `true` once a live gameplay camera has published a valid matrix.
    pub valid: bool,
}

impl CameraProjectionSnapshot {
    /// Project a Fallout Z-up world position `[x, y, z]` into normalized
    /// `0.0..=1.0` screen space (top-left origin `(0, 0)` -> bottom-right `(1, 1)`).
    pub fn project_game_pos(&self, game_pos: [f32; 3]) -> Option<ScreenPoint> {
        if !self.valid || !game_pos.iter().all(|v| v.is_finite()) {
            return None;
        }
        let bevy_pos = crate::space::to_bevy(game_pos);
        let depth = (bevy_pos - self.cam_pos).dot(self.cam_forward);
        if !depth.is_finite() {
            return None;
        }
        let clip = self.view_proj * bevy_pos.extend(1.0);
        if !clip.w.is_finite() || clip.w.abs() < 1e-6 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        if !ndc.x.is_finite() || !ndc.y.is_finite() {
            return None;
        }
        // NDC: x in [-1, 1] left->right, y in [-1, 1] bottom->top.
        // Screen space: x in [0, 1] left->right, y in [0, 1] top->bottom.
        let x = (ndc.x + 1.0) * 0.5;
        let y = (1.0 - ndc.y) * 0.5;
        let on_screen = depth > 0.0 && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y);
        Some(ScreenPoint {
            x,
            y,
            depth,
            on_screen,
        })
    }
}

/// Authoritative impact request emitted by `engine/nvforever/src/codemod_projectiles.rs`
/// and applied in `engine/nvf-play/src/combat.rs`.
#[derive(Clone, Debug)]
pub struct CodemodProjectileImpact {
    pub shooter: Option<u32>,
    pub direct_target: Option<u32>,
    pub game_pos: [f32; 3],
    pub damage: f32,
    pub impact_radius: f32,
}

#[derive(Default)]
struct BridgeQueues {
    hud_actions: Vec<Phase2b1Action>,
    projectile_actions: Vec<Phase2b1Action>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    radial_events: Vec<(String, u64, String)>,
    projectile_impacts: Vec<CodemodProjectileImpact>,
}

/// Shared bridge connecting `fnv_codemod::Host` to `codemod_hud`,
/// `codemod_projectiles`, and `combat`.
#[derive(Resource, Clone, Default)]
pub struct Phase2b1Bridge {
    queues: Arc<Mutex<BridgeQueues>>,
    camera: Arc<RwLock<CameraProjectionSnapshot>>,
}

impl Phase2b1Bridge {
    /// Publish the latest main gameplay camera projection snapshot.
    pub fn publish_camera(&self, snapshot: CameraProjectionSnapshot) {
        *self
            .camera
            .write()
            .unwrap_or_else(PoisonError::into_inner) = snapshot;
    }

    /// Report an expired or failed transient handle back to `OwnedHandleRegistry`.
    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        self.queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finished_handles
            .push((owner, token));
    }

    /// Enqueue a radial menu selection for `on-event-v02` (`radial-select`) delivery.
    pub fn push_radial_select(&self, owner_mod_id: String, handle: u64, entry_id: String) {
        self.queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .radial_events
            .push((owner_mod_id, handle, entry_id));
    }

    /// Enqueue a custom projectile hit/detonation for authoritative combat damage.
    pub fn push_projectile_impact(&self, impact: CodemodProjectileImpact) {
        self.queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .projectile_impacts
            .push(impact);
    }

    pub fn drain_hud(&self) -> Vec<Phase2b1Action> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .hud_actions,
        )
    }

    pub fn drain_projectiles(&self) -> Vec<Phase2b1Action> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .projectile_actions,
        )
    }

    pub fn drain_projectile_impacts(&self) -> Vec<CodemodProjectileImpact> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .projectile_impacts,
        )
    }
}

impl Phase2b1Host for Phase2b1Bridge {
    fn world_to_screen(&self, pos: [f32; 3]) -> Option<ScreenPoint> {
        let snap = *self
            .camera
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        snap.project_game_pos(pos)
    }

    fn apply_action(&self, action: Phase2b1Action) {
        let mut q = self.queues.lock().unwrap_or_else(PoisonError::into_inner);
        match action {
            Phase2b1Action::Command(cmd) => match cmd {
                Phase2b1Command::SpawnProjectile { .. } => {
                    q.projectile_actions.push(Phase2b1Action::Command(cmd));
                }
                other => {
                    q.hud_actions.push(Phase2b1Action::Command(other));
                }
            },
            Phase2b1Action::Scope(event) => {
                q.hud_actions.push(Phase2b1Action::Scope(event.clone()));
                q.projectile_actions.push(Phase2b1Action::Scope(event));
            }
        }
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finished_handles,
        )
    }

    fn drain_radial_events(&self) -> Vec<(String, u64, String)> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .radial_events,
        )
    }
}

pub struct CodemodPhase2b1Plugin;

impl Plugin for CodemodPhase2b1Plugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Phase2b1Bridge>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::CameraProjection;

    #[test]
    fn camera_projection_maps_center_and_behind_camera() {
        // Camera at Bevy origin looking along -Z (which corresponds to Fallout +Y).
        let proj = PerspectiveProjection {
            fov: std::f32::consts::FRAC_PI_2,
            aspect_ratio: 16.0 / 9.0,
            near: 0.1,
            far: 1000.0,
            ..default()
        }
        .get_clip_from_view();
        let view = Transform::from_translation(Vec3::ZERO)
            .looking_to(Vec3::NEG_Z, Vec3::Y)
            .to_matrix()
            .inverse();
        let snap = CameraProjectionSnapshot {
            view_proj: proj * view,
            cam_pos: Vec3::ZERO,
            cam_forward: Vec3::NEG_Z,
            valid: true,
        };
        // Fallout (0, 100, 0) -> Bevy (0, 0, -100) is directly in front of camera.
        let front = snap.project_game_pos([0.0, 100.0, 0.0]).unwrap();
        assert!((front.x - 0.5).abs() < 1e-4);
        assert!((front.y - 0.5).abs() < 1e-4);
        assert!((front.depth - 100.0).abs() < 1e-3);
        assert!(front.on_screen);

        // Fallout (0, -100, 0) -> Bevy (0, 0, +100) is behind camera.
        let behind = snap.project_game_pos([0.0, -100.0, 0.0]).unwrap();
        assert!(behind.depth < 0.0);
        assert!(!behind.on_screen);
    }
}
