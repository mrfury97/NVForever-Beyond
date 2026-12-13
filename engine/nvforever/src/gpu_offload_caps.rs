//! Runtime Vulkan/wgpu capability detection and environment-variable gating for the
//! CPU -> GPU rendering offload passes (Phase 0–3):
//!   - Phase 1: GPU-driven distant tree billboards (`NVF_GPU_TREELOD=0|1`)
//!   - Phase 2: Entity-less GPU-driven static outer world (`NVF_GPU_OUTER_WORLD=0|1`)
//!   - Phase 3: GPU-culled indirect static shadow passes (`NVF_GPU_STATIC_SHADOWS=0|1`)
//!
//! `WgpuSettingsPriority::Functionality` (Bevy's default in `dlss::render_plugin`) already
//! requests every feature and limit supported by the adapter, omitting unsupported ones
//! gracefully instead of failing device creation. This module inspects the actual created
//! `RenderDevice`, enforces conservative minimum limits, and falls back cleanly to the
//! existing CPU/ECS paths when a device lacks any required feature or when an env var
//! disables a pass for A/B benchmarking.

use bevy::prelude::*;
use bevy::render::renderer::RenderDevice;
use bevy::render::settings::{WgpuFeatures, WgpuLimits};
use bevy::render::{RenderApp, RenderStartup};
use std::sync::OnceLock;

/// Minimum bindless texture array elements required before enabling the GPU outer-world
/// bindless texture heap (Phase 2).
pub const MIN_BINDLESS_TEXTURE_SLOTS: u32 = 256;

/// Environment overrides for A/B testing and safe rollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuOffloadEnv {
    pub treelod: bool,
    pub outer_world: bool,
    pub static_shadows: bool,
}

impl Default for GpuOffloadEnv {
    fn default() -> Self {
        Self {
            treelod: true,
            outer_world: true,
            static_shadows: true,
        }
    }
}

impl GpuOffloadEnv {
    /// Read `NVF_GPU_TREELOD`, `NVF_GPU_OUTER_WORLD`, and `NVF_GPU_STATIC_SHADOWS`.
    /// Each defaults to enabled unless explicitly set to `"0"`, `"false"`, or `"off"`.
    pub fn from_process_env() -> Self {
        Self {
            treelod: env_flag_default_true("NVF_GPU_TREELOD"),
            outer_world: env_flag_default_true("NVF_GPU_OUTER_WORLD"),
            static_shadows: env_flag_default_true("NVF_GPU_STATIC_SHADOWS"),
        }
    }
}

fn env_flag_default_true(name: &str) -> bool {
    match std::env::var(name) {
        Ok(v) => {
            let trimmed = v.trim();
            !(trimmed == "0"
                || trimmed.eq_ignore_ascii_case("false")
                || trimmed.eq_ignore_ascii_case("off"))
        }
        Err(_) => true,
    }
}

/// Detected device capabilities and active offload flags for the current `RenderDevice`.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuOffloadCaps {
    pub detected: bool,
    pub texture_binding_array: bool,
    pub non_uniform_indexing: bool,
    pub multi_draw_indirect_count: bool,
    pub indirect_first_instance: bool,
    pub max_binding_array_elements: u32,
    pub max_sampled_textures: u32,
    pub max_storage_buffer_binding_size: u64,
    pub treelod_gpu_enabled: bool,
    pub outer_world_gpu_enabled: bool,
    pub static_shadows_gpu_enabled: bool,
}

impl GpuOffloadCaps {
    /// Compute offload capabilities from actual `wgpu` device features, limits, and env gates.
    pub fn from_device_info(
        features: WgpuFeatures,
        limits: &WgpuLimits,
        env: GpuOffloadEnv,
    ) -> Self {
        let texture_binding_array = features.contains(WgpuFeatures::TEXTURE_BINDING_ARRAY);
        let non_uniform_indexing = features.contains(
            WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
        );
        let multi_draw_indirect_count =
            features.contains(WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT);
        let indirect_first_instance = features.contains(WgpuFeatures::INDIRECT_FIRST_INSTANCE);

        let max_binding_array_elements = limits.max_binding_array_elements_per_shader_stage;
        let max_sampled_textures = limits.max_sampled_textures_per_shader_stage;
        let max_storage_buffer_binding_size = limits.max_storage_buffer_binding_size;

        let treelod_supported = indirect_first_instance;
        let bindless_ok = texture_binding_array
            && non_uniform_indexing
            && max_binding_array_elements >= MIN_BINDLESS_TEXTURE_SLOTS
            && max_sampled_textures >= MIN_BINDLESS_TEXTURE_SLOTS;
        let outer_world_supported =
            bindless_ok && multi_draw_indirect_count && indirect_first_instance;

        let treelod_gpu_enabled = env.treelod && treelod_supported;
        let outer_world_gpu_enabled = env.outer_world && outer_world_supported;
        let static_shadows_gpu_enabled = env.static_shadows && outer_world_gpu_enabled;

        Self {
            detected: true,
            texture_binding_array,
            non_uniform_indexing,
            multi_draw_indirect_count,
            indirect_first_instance,
            max_binding_array_elements,
            max_sampled_textures,
            max_storage_buffer_binding_size,
            treelod_gpu_enabled,
            outer_world_gpu_enabled,
            static_shadows_gpu_enabled,
        }
    }

    /// Whether the device supports bindless texture arrays with non-uniform indexing.
    #[allow(dead_code)]
    #[inline]
    pub fn supports_bindless(&self) -> bool {
        self.texture_binding_array
            && self.non_uniform_indexing
            && self.max_binding_array_elements >= MIN_BINDLESS_TEXTURE_SLOTS
            && self.max_sampled_textures >= MIN_BINDLESS_TEXTURE_SLOTS
    }
}

static DETECTED_CAPS: OnceLock<GpuOffloadCaps> = OnceLock::new();

/// Process-wide detected [`GpuOffloadCaps`] populated during `RenderStartup`.
pub fn detected() -> Option<GpuOffloadCaps> {
    DETECTED_CAPS.get().copied()
}

fn detect_caps_on_render_startup(mut commands: Commands, device: Res<RenderDevice>) {
    let env = GpuOffloadEnv::from_process_env();
    let caps = GpuOffloadCaps::from_device_info(device.features(), &device.limits(), env);
    let _ = DETECTED_CAPS.set(caps);
    info!(
        "gpu_offload: features(binding_array={}, non_uniform={}, mdi_count={}, first_instance={}) \
         limits(max_binding_array={}, max_sampled_tex={}, max_ssbo_mb={}) \
         active(treelod={}, outer_world={}, static_shadows={})",
        caps.texture_binding_array,
        caps.non_uniform_indexing,
        caps.multi_draw_indirect_count,
        caps.indirect_first_instance,
        caps.max_binding_array_elements,
        caps.max_sampled_textures,
        caps.max_storage_buffer_binding_size / (1024 * 1024),
        caps.treelod_gpu_enabled,
        caps.outer_world_gpu_enabled,
        caps.static_shadows_gpu_enabled,
    );
    commands.insert_resource(caps);
}

fn sync_caps_to_main_world(mut caps: ResMut<GpuOffloadCaps>) {
    if !caps.detected {
        if let Some(d) = detected() {
            *caps = d;
        }
    }
}

pub struct GpuOffloadCapsPlugin;

impl Plugin for GpuOffloadCapsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GpuOffloadCaps>()
            .add_systems(First, sync_caps_to_main_world);

        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(RenderStartup, detect_caps_on_render_startup);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_features() -> WgpuFeatures {
        WgpuFeatures::TEXTURE_BINDING_ARRAY
            | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT
            | WgpuFeatures::INDIRECT_FIRST_INSTANCE
    }

    fn full_limits() -> WgpuLimits {
        WgpuLimits {
            max_binding_array_elements_per_shader_stage: 500_000,
            max_sampled_textures_per_shader_stage: 500_000,
            max_storage_buffer_binding_size: 128 * 1024 * 1024,
            ..WgpuLimits::default()
        }
    }

    #[test]
    fn full_vulkan_device_enables_all_offload_paths() {
        let caps = GpuOffloadCaps::from_device_info(
            full_features(),
            &full_limits(),
            GpuOffloadEnv::default(),
        );
        assert!(caps.detected);
        assert!(caps.supports_bindless());
        assert!(caps.treelod_gpu_enabled);
        assert!(caps.outer_world_gpu_enabled);
        assert!(caps.static_shadows_gpu_enabled);
    }

    #[test]
    fn missing_bindless_falls_back_cleanly_while_keeping_treelod() {
        let features = WgpuFeatures::INDIRECT_FIRST_INSTANCE | WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT;
        let caps = GpuOffloadCaps::from_device_info(
            features,
            &full_limits(),
            GpuOffloadEnv::default(),
        );
        assert!(!caps.supports_bindless());
        assert!(caps.treelod_gpu_enabled);
        assert!(!caps.outer_world_gpu_enabled);
        assert!(!caps.static_shadows_gpu_enabled);
    }

    #[test]
    fn missing_mdi_count_disables_outer_world_and_shadows() {
        let features = WgpuFeatures::TEXTURE_BINDING_ARRAY
            | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | WgpuFeatures::INDIRECT_FIRST_INSTANCE;
        let caps = GpuOffloadCaps::from_device_info(
            features,
            &full_limits(),
            GpuOffloadEnv::default(),
        );
        assert!(caps.supports_bindless());
        assert!(caps.treelod_gpu_enabled);
        assert!(!caps.outer_world_gpu_enabled);
        assert!(!caps.static_shadows_gpu_enabled);
    }

    #[test]
    fn env_disable_outer_world_also_disables_dependent_static_shadows() {
        let env = GpuOffloadEnv {
            treelod: true,
            outer_world: false,
            static_shadows: true,
        };
        let caps = GpuOffloadCaps::from_device_info(full_features(), &full_limits(), env);
        assert!(caps.treelod_gpu_enabled);
        assert!(!caps.outer_world_gpu_enabled);
        assert!(!caps.static_shadows_gpu_enabled);
    }

    #[test]
    fn low_binding_array_limit_falls_back_cleanly() {
        let limits = WgpuLimits {
            max_binding_array_elements_per_shader_stage: 64,
            max_sampled_textures_per_shader_stage: 64,
            ..WgpuLimits::default()
        };
        let caps = GpuOffloadCaps::from_device_info(
            full_features(),
            &limits,
            GpuOffloadEnv::default(),
        );
        assert!(!caps.supports_bindless());
        assert!(!caps.outer_world_gpu_enabled);
    }
}
