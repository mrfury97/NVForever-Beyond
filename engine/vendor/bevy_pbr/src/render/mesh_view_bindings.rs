use crate::{
    AreaLightLuts, DfgLut, ScreenSpaceTransmission, ViewFogUniformOffset,
    ViewLightProbesUniformOffset, ViewLightsUniformOffset, ViewScreenSpaceReflectionsUniformOffset,
};
use arrayvec::ArrayVec;
use bevy_core_pipeline::{
    oit::{
        OitBuffers, OrderIndependentTransparencySettings,
        OrderIndependentTransparencySettingsOffset,
    },
    prepass::ViewPrepassTextures,
    tonemapping::{
        get_lut_bind_group_layout_entries, get_lut_bindings, Tonemapping, TonemappingLuts,
    },
};
use bevy_ecs::{
    component::Component,
    entity::{Entity, EntityHashMap},
    query::Has,
    resource::Resource,
    system::{Commands, Query, Res},
};
use bevy_light::{EnvironmentMapLight, IrradianceVolume};
use bevy_math::Vec4;
use bevy_platform::sync::Arc;
use bevy_render::{
    camera::ExtractedCamera,
    globals::{GlobalsBuffer, GlobalsUniform},
    render_asset::RenderAssets,
    render_resource::{binding_types::*, *},
    renderer::{RenderAdapter, RenderDevice},
    texture::{FallbackImage, FallbackImageZero, GpuImage},
    view::{
        Msaa, RenderVisibilityRanges, ViewUniform, ViewUniformOffset, ViewUniforms,
        VISIBILITY_RANGES_STORAGE_BUFFER_COUNT,
    },
};
use core::fmt::Write;
use core::num::NonZero;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::{
    contact_shadows::{
        ContactShadowsBuffer, ContactShadowsUniform, ViewContactShadowsUniformOffset,
    },
    decal::{
        self,
        clustered::{
            DecalsBuffer, RenderClusteredDecals, RenderViewClusteredDecalBindGroupEntries,
        },
    },
    environment_map::{self, RenderViewEnvironmentMapBindGroupEntries},
    irradiance_volume::{
        self, RenderViewIrradianceVolumeBindGroupEntries, IRRADIANCE_VOLUMES_ARE_USABLE,
    },
    prepass,
    resources::{AtmosphereBuffer, AtmosphereSampler, AtmosphereTextures, GpuAtmosphere},
    Bluenoise, ExtractedAtmosphere, FogMeta, GlobalClusterableObjectMeta, GpuClusteredLights,
    GpuFog, GpuLights, LightMeta, LightProbesBuffer, LightProbesUniform, MeshPipeline,
    MeshPipelineKey, RenderViewLightProbes, ScreenSpaceAmbientOcclusionResources,
    ScreenSpaceReflectionsBuffer, ScreenSpaceReflectionsUniform, ShadowSamplers,
    ViewClusterBindings, ViewShadowBindings, ViewTransmissionTexture,
    CLUSTERED_FORWARD_STORAGE_BUFFER_COUNT,
};

#[cfg(all(feature = "webgl", target_arch = "wasm32", not(feature = "webgpu")))]
use bevy_render::render_resource::binding_types::texture_cube;

#[cfg(debug_assertions)]
use {crate::MESH_PIPELINE_VIEW_LAYOUT_SAFE_MAX_TEXTURES, bevy_utils::once, tracing::warn};

pub const TONEMAPPING_LUT_TEXTURE_BINDING_INDEX: u32 = 18;
pub const TONEMAPPING_LUT_SAMPLER_BINDING_INDEX: u32 = 19;

#[derive(Clone)]
pub struct MeshPipelineViewLayout {
    pub main_layout: BindGroupLayoutDescriptor,
    pub binding_array_layout: BindGroupLayoutDescriptor,
    pub empty_layout: BindGroupLayoutDescriptor,
}

bitflags::bitflags! {
    /// A key that uniquely identifies a [`MeshPipelineViewLayout`].
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(transparent)]
    pub struct MeshPipelineViewLayoutKey: u32 {
        const MULTISAMPLED                     = 1 << 0;
        const DEPTH_PREPASS                    = 1 << 1;
        const NORMAL_PREPASS                   = 1 << 2;
        const MOTION_VECTOR_PREPASS            = 1 << 3;
        const DEFERRED_PREPASS                 = 1 << 4;
        const OIT_ENABLED                      = 1 << 5;
        const ATMOSPHERE                       = 1 << 6;
        const STBN                             = 1 << 7;
        const TONEMAP_IN_SHADER                = 1 << 8;
        const ENVIRONMENT_MAP                  = 1 << 9;
        const SCREEN_SPACE_AMBIENT_OCCLUSION   = 1 << 10;
        const IRRADIANCE_VOLUME                = 1 << 11;
        const SCREEN_SPACE_REFLECTIONS         = 1 << 12;
        const CONTACT_SHADOWS                  = 1 << 13;
        const DISTANCE_FOG                     = 1 << 14;
        const AREA_LIGHT_LUTS                  = 1 << 15;
        const VIEW_TRANSMISSION_TEXTURE        = 1 << 16;
        // NVForever sun visibility: bindings 39-42 ([`NvfSunVisibilityBindings`]).
        const NVF_SUN_VISIBILITY               = 1 << 17;
        // NVForever ambient occlusion: bindings 43-44 ([`NvfAmbientOcclusionBindings`]).
        const NVF_AMBIENT_OCCLUSION            = 1 << 18;
        // NVForever sun visibility's light volume: bindings 45-46, with
        // `NVF_SUN_VISIBILITY` only ([`NvfSunVisibilityBindings::cloud_volume`]).
        const NVF_CLOUD_VOLUME                 = 1 << 19;
        // NVForever RTGI volume: bindings 47-49 ([`NvfRtgiVolumeBindings`]).
        const NVF_RTGI_VOLUME                  = 1 << 20;
        // NVForever skin colour: bindings 51-52 ([`NvfSkinAlbedoBindings`]).
        const NVF_SKIN_ALBEDO                  = 1 << 21;
        // NVForever patch (#6073), physical aerial perspective LUT: bindings 53-55 ([`NvfAerialLutBindings`]).
        const NVF_AERIAL_LUT                   = 1 << 22;
        // NVForever Bend screen-space shadows: binding 57 ([`NvfBendShadowsBindings`]).
        const NVF_BEND_SHADOWS                 = 1 << 23;
        // NVForever RT effects: bindings 58-61 ([`NvfRtEffectsBindings`]). Bit 24 by the slot
        // table (#6214); 23 is held for #5963.
        const NVF_RT_EFFECTS                   = 1 << 24;
        // NVForever Two-Level GI-1.0 radiance, direction & sky visibility: bindings 62-64 ([`NvfGiBindings`]).
        const NVF_GI_RADIANCE                  = 1 << 25;
    }
}

/// NVForever sun visibility (2026-11-17, engine/vendor/README.md): what a view's mesh
/// view bind group holds for the game's sun visibility factor (nvforever
/// `sun_visibility.rs`), at bindings 39 (uniform), 40 (cloud transmittance, a filterable
/// float 2D texture), 41 (terrain shadow-height map, an unfilterable float 2D texture,
/// `Rgba32Float`, read with `textureLoad` only) and 42 (a filtering sampler, used with 40
/// only). A view with it gets [`MeshPipelineViewLayoutKey::NVF_SUN_VISIBILITY`] and
/// those bindings, and its pipelines `MeshPipelineKey::NVF_SUN_VISIBILITY` with the
/// shader def of the same name (`cloud` and `terrain` add `NVF_CLOUD_VISIBILITY` and
/// `NVF_TERRAIN_VISIBILITY`). Both sides read this one component in the same frame, so
/// it may be inserted or removed, and `cloud`/`terrain` changed, only during extraction;
/// the texture views and the buffer's contents may change in any render set before
/// `RenderSystems::PrepareBindGroups`. Bevy inserts none; without it views are as
/// upstream's. Bindings 45 and 46 (2026-11-20, nvforever #3032 stage 2i M2): the
/// volumetric clouds' light volume, near and far front sets (filterable float 2D arrays,
/// `R16Float`, sampled with 42), for the cloud shadows from the volume; a stand-in when
/// there is none. They are in the layout only with `cloud_volume` (layout key
/// [`MeshPipelineViewLayoutKey::NVF_CLOUD_VOLUME`], pipeline key
/// `MeshPipelineKey::NVF_CLOUD_VOLUME_VISIBILITY`, shader def `NVF_CLOUD_VOLUME`), which the
/// game leaves off while its Volumetric clouds row is off and on adapters whose fragment stage has
/// too few sampled textures for them (nvforever `sun_visibility.rs` `volume_layout`,
/// `CloudVolumeRoom`): the weather-only layout.
#[derive(Component, Clone)]
pub struct NvfSunVisibilityBindings {
    pub uniform: Buffer,
    pub cloud_texture: TextureView,
    pub terrain_texture: TextureView,
    pub sampler: Sampler,
    pub light_near: TextureView,
    pub light_far: TextureView,
    pub cloud: bool,
    pub terrain: bool,
    /// Bindings 45 and 46 are in the layout and the bind group (and the pipelines get
    /// `NVF_CLOUD_VOLUME`); off, `light_near` and `light_far` are not bound.
    pub cloud_volume: bool,
}

/// NVForever ambient occlusion (2026-11-18, engine/vendor/README.md): what a view's mesh
/// view bind group holds for the game's ambient occlusion on the ambient light (nvforever
/// `ssao_lighting.rs`), at bindings 43 (uniform) and 44 (the half-resolution occlusion, an
/// unfilterable float 2D texture read with `textureLoad`). A view with it gets
/// [`MeshPipelineViewLayoutKey::NVF_AMBIENT_OCCLUSION`] and those bindings, and its
/// pipelines `MeshPipelineKey::NVF_AMBIENT_OCCLUSION`, with the shader def of the same name
/// for the pipelines that write depth (Bevy's own rule for its SSAO: what is not in the
/// depth prepass has no occlusion there). Both sides read this one component in the same
/// frame, so it may be inserted or removed only during extraction; the texture view and
/// the buffer's contents may change in any render set before
/// `RenderSystems::PrepareBindGroups`. Bevy inserts none; without it views are as
/// upstream's.
#[derive(Component, Clone)]
pub struct NvfAmbientOcclusionBindings {
    pub uniform: Buffer,
    pub texture: TextureView,
    pub bent_normal: TextureView,
}

/// NVForever RTGI volume (2026-11-25, engine/vendor/README.md): what a view's mesh view bind
/// group holds for the bounce light of a probe volume (nvforever `rtgi_volume.rs`,
/// #3009), at bindings 47 (uniform), 48 (the volume, a filterable float 3D texture) and 49
/// (a filtering sampler, used with 48 only). A view with it gets
/// [`MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME`] and those bindings, and its pipelines
/// `MeshPipelineKey::NVF_RTGI_VOLUME`; the mesh pipeline pushes no shader def for them: the
/// materials that read the bindings push their own. Both sides read this one component in
/// the same frame, so it may be inserted or removed only during extraction; the texture
/// view, the sampler and the buffer's contents may change in any render set before
/// `RenderSystems::PrepareBindGroups`. Bevy inserts none; without it views are as
/// upstream's.
#[derive(Component, Clone)]
pub struct NvfRtgiVolumeBindings {
    pub uniform: Buffer,
    pub texture: TextureView,
    pub sampler: Sampler,
}

/// NVForever RT effects (2026-11-27, engine/vendor/README.md): what a view's mesh view bind
/// group holds for the ray-traced effects of a room (nvforever `rt_shadows`, #3009 RT look),
/// at bindings 58 (a top level acceleration structure), 59 (a uniform: the view's lamp
/// slots), 60 (the slots' visibility of the view's RT pass, an unfilterable float 2D texture,
/// half resolution) and 61 (that pass's own view distances, an unfilterable float 2D texture),
/// all seen by the fragment stage alone (2026-11-27, slice S1b). A view with it gets
/// [`MeshPipelineViewLayoutKey::NVF_RT_EFFECTS`] and those bindings, and its pipelines
/// `MeshPipelineKey::NVF_RT_EFFECTS`; the mesh pipeline pushes no shader def for them: the
/// materials that trace push their own, under which alone `enable wgpu_ray_query;` and the
/// declarations are compiled. Both sides read this one component in the same frame, so it
/// may be inserted or removed only during extraction; the uniform's contents may change in
/// any render set before `RenderSystems::PrepareBindGroups`. nvforever inserts it only on a
/// device with ray queries whose limits it admitted; Bevy inserts none; without it views are
/// as upstream's.
#[derive(Component, Clone)]
pub struct NvfRtEffectsBindings {
    pub tlas: Arc<Tlas>,
    pub uniform: Buffer,
    pub visibility: TextureView,
    pub depth: TextureView,
}

/// NVForever RT effects: how many mesh view bind groups were made with [`NvfRtEffectsBindings`]
/// in this process (what a run says at its end, nvforever `rtgi_volume.rs`).
pub static NVF_RT_EFFECTS_VIEW_BIND_GROUPS: AtomicU64 = AtomicU64::new(0);

/// NVForever RTGI volume: how many mesh view bind groups [`prepare_mesh_view_bind_groups`] has
/// made in this process, and how many of them with [`NvfRtgiVolumeBindings`]: what a run says at
/// its end (nvforever `rtgi_volume.rs`), counted where it is bound.
pub static NVF_VIEW_BIND_GROUPS: AtomicU64 = AtomicU64::new(0);
pub static NVF_RTGI_VIEW_BIND_GROUPS: AtomicU64 = AtomicU64::new(0);

/// NVForever RTGI volume: the pipelines to watch, and the volume texture of the view bind group
/// bound at the last draw through one of them that was issued ([`NvfRtgiDrawn`]). nvforever's
/// bounce light on entry inserts it once and fills `readers` only while a volume waits for its
/// first draw and then while its first seconds of steady frames are followed (nvforever
/// `rtgi_volume/entry/lost.rs` `SHOWN_SECS`, #8069); without it, or with no pipelines in it, nothing is
/// watched.
#[derive(Resource, Default)]
pub struct NvfRtgiDrawWatch {
    pub readers: bevy_platform::collections::HashSet<CachedRenderPipelineId>,
    pub drawn: bevy_platform::sync::Mutex<Option<TextureViewId>>,
}

impl NvfRtgiDrawWatch {
    /// An issued draw through `pipeline` with a view bind group made with the volume texture
    /// `bound` (none: made without the volume's entries): noted where the pipeline is watched.
    pub fn note(&self, pipeline: CachedRenderPipelineId, bound: Option<TextureViewId>) {
        if let Some(bound) = bound.filter(|_| self.readers.contains(&pipeline)) {
            *self.drawn.lock().unwrap_or_else(bevy_platform::sync::PoisonError::into_inner) = Some(bound);
        }
    }
}

/// NVForever RTGI volume: the last command of `DrawMaterial` (material.rs). A tuple of render
/// commands stops at the first that skips or fails, so this runs only once the others, the
/// pipeline, the bind groups and `DrawMesh`'s draw, were issued: a watched pipeline's draw leaves
/// the volume texture its view bind group was made with ([`MeshViewBindGroup::nvf_rtgi_texture`],
/// what `SetMeshViewBindGroup` bound) in [`NvfRtgiDrawWatch::drawn`].
pub struct NvfRtgiDrawn;

impl<P: bevy_render::render_phase::CachedRenderPipelinePhaseItem> bevy_render::render_phase::RenderCommand<P> for NvfRtgiDrawn {
    type Param = Option<bevy_ecs::system::lifetimeless::SRes<NvfRtgiDrawWatch>>;
    type ViewQuery = Option<bevy_ecs::system::lifetimeless::Read<MeshViewBindGroup>>;
    type ItemQuery = ();

    #[inline]
    fn render<'w>(
        item: &P,
        group: bevy_ecs::query::ROQueryItem<'w, '_, Self::ViewQuery>,
        _entity: Option<()>,
        watch: bevy_ecs::system::SystemParamItem<'w, '_, Self::Param>,
        _pass: &mut bevy_render::render_phase::TrackedRenderPass<'w>,
    ) -> bevy_render::render_phase::RenderCommandResult {
        if let Some(watch) = watch {
            watch.note(item.cached_pipeline(), group.and_then(|g| g.nvf_rtgi_texture));
        }
        bevy_render::render_phase::RenderCommandResult::Success
    }
}

/// NVForever skin colour (2026-11-26, engine/vendor/README.md): what a view's mesh view bind
/// group holds for the game's screen-space skin scattering (nvforever `sss/screen.rs`), at
/// binding 51 (`Rgba8Unorm` post-scatter colour + mark) and binding 52 (`Rgba16Float` HDR
/// RGB specular light, kept out of the diffusion blur). A view with it gets
/// [`MeshPipelineViewLayoutKey::NVF_SKIN_ALBEDO`] and those bindings, and its pipelines
/// `MeshPipelineKey::NVF_SKIN_ALBEDO` with the shader def of the same name. As
/// [`NvfAmbientOcclusionBindings`]: inserted or removed only during extraction; the texture
/// views may change before `RenderSystems::PrepareBindGroups`. Bevy inserts none; without
/// it views are as upstream's.
#[derive(Component, Clone)]
pub struct NvfSkinAlbedoBindings {
    pub texture: TextureView,
    pub spec: TextureView,
}

/// NVForever patch (#6073), physical aerial perspective LUT (nvforever `physical_aerial.rs`):
/// bindings 53 (uniform), 54 (32×16×32 filterable float 3D LUT) and 55 (filtering sampler).
#[derive(Component, Clone)]
pub struct NvfAerialLutBindings {
    pub uniform: Buffer,
    pub texture: TextureView,
    pub sampler: Sampler,
}

/// NVForever Bend screen-space shadows (nvforever `bend_shadows.rs`): what a view's mesh view
/// bind group holds for the sun's wave-parallel screen-space shadow mask, at binding 57 (an
/// unfilterable float 2D texture read with `textureLoad`, `.r` = 1 lit .. 0 shadowed, `.g` > 0.5
/// for the debug view). A view with it gets [`MeshPipelineViewLayoutKey::NVF_BEND_SHADOWS`] and
/// binding 57, and its depth-writing pipelines `MeshPipelineKey::NVF_BEND_SHADOWS` with the
/// shader def of the same name. As [`NvfAmbientOcclusionBindings`]: inserted or removed only
/// during extraction; the texture view may change before `RenderSystems::PrepareBindGroups`.
/// Bevy inserts none; without it views are as upstream's.
#[derive(Component, Clone)]
pub struct NvfBendShadowsBindings {
    pub texture: TextureView,
}

/// NVForever Two-Level GI-1.0 radiance cache + sky visibility (nvforever `gi.rs`), at bindings
/// 58 (uniform), 59 (half-res `Rgba16Float` unfilterable 2D texture read with `textureLoad`:
/// `.rgb` = multi-bounce indirect diffuse irradiance, `.a` = ray-traced sky visibility `0..1`),
/// and 60 (half-res `Rgba16Float` unfilterable 2D texture: `.xyz` = dominant L1 bounce direction,
/// `.w` = half-res depth for bilateral full-res upsample).
/// A view with it gets [`MeshPipelineViewLayoutKey::NVF_GI_RADIANCE`] and bindings 58-60, and
/// its depth-writing pipelines `MeshPipelineKey::NVF_GI_RADIANCE` (`NVF_GI_RADIANCE`).
#[derive(Component, Clone)]
pub struct NvfGiBindings {
    pub uniform: Buffer,
    pub texture: TextureView,
    pub dir_depth_texture: TextureView,
}

impl MeshPipelineViewLayoutKey {
    /// Builds a unique label for each layout based on the flags
    pub fn label(&self) -> String {
        let iter = self
            .iter_names()
            .filter(|(_, key)| self.contains(*key))
            .map(|(name, _)| name.to_lowercase());
        let (lower, _) = iter.size_hint();
        let sep = ",";
        let mut result = String::with_capacity(sep.len() * lower);

        for (i, name) in iter.enumerate() {
            if i != 0 {
                result.push_str(sep);
            }
            write!(&mut result, "{}", name).unwrap();
        }

        format!("mesh_view_layout:{}", result)
    }
}

impl From<MeshPipelineKey> for MeshPipelineViewLayoutKey {
    fn from(value: MeshPipelineKey) -> Self {
        let mut result = MeshPipelineViewLayoutKey::empty();

        if value.msaa_samples() > 1 {
            result |= MeshPipelineViewLayoutKey::MULTISAMPLED;
        }
        if value.contains(MeshPipelineKey::DEPTH_PREPASS) {
            result |= MeshPipelineViewLayoutKey::DEPTH_PREPASS;
        }
        if value.contains(MeshPipelineKey::NORMAL_PREPASS) {
            result |= MeshPipelineViewLayoutKey::NORMAL_PREPASS;
        }
        if value.contains(MeshPipelineKey::MOTION_VECTOR_PREPASS) {
            result |= MeshPipelineViewLayoutKey::MOTION_VECTOR_PREPASS;
        }
        if value.contains(MeshPipelineKey::DEFERRED_PREPASS) {
            result |= MeshPipelineViewLayoutKey::DEFERRED_PREPASS;
        }
        if value.contains(MeshPipelineKey::OIT_ENABLED) {
            result |= MeshPipelineViewLayoutKey::OIT_ENABLED;
        }
        if value.contains(MeshPipelineKey::ATMOSPHERE) {
            result |= MeshPipelineViewLayoutKey::ATMOSPHERE;
        }

        if cfg!(feature = "bluenoise_texture") {
            result |= MeshPipelineViewLayoutKey::STBN;
        }

        if cfg!(feature = "area_light_luts") {
            result |= MeshPipelineViewLayoutKey::AREA_LIGHT_LUTS;
        }

        if value.contains(MeshPipelineKey::TONEMAP_IN_SHADER) {
            result |= MeshPipelineViewLayoutKey::TONEMAP_IN_SHADER;
        }
        if value.contains(MeshPipelineKey::ENVIRONMENT_MAP) {
            result |= MeshPipelineViewLayoutKey::ENVIRONMENT_MAP;
        }
        if value.contains(MeshPipelineKey::SCREEN_SPACE_AMBIENT_OCCLUSION) {
            result |= MeshPipelineViewLayoutKey::SCREEN_SPACE_AMBIENT_OCCLUSION;
        }
        if value.contains(MeshPipelineKey::IRRADIANCE_VOLUME) {
            result |= MeshPipelineViewLayoutKey::IRRADIANCE_VOLUME;
        }
        if value.contains(MeshPipelineKey::SCREEN_SPACE_REFLECTIONS) {
            result |= MeshPipelineViewLayoutKey::SCREEN_SPACE_REFLECTIONS;
        }
        if value.contains(MeshPipelineKey::CONTACT_SHADOWS) {
            result |= MeshPipelineViewLayoutKey::CONTACT_SHADOWS;
        }
        if value.contains(MeshPipelineKey::DISTANCE_FOG) {
            result |= MeshPipelineViewLayoutKey::DISTANCE_FOG;
        }
        if value.contains(MeshPipelineKey::VIEW_TRANSMISSION_TEXTURE) {
            result |= MeshPipelineViewLayoutKey::VIEW_TRANSMISSION_TEXTURE;
        }
        // NVForever sun visibility.
        if value.contains(MeshPipelineKey::NVF_SUN_VISIBILITY) {
            result |= MeshPipelineViewLayoutKey::NVF_SUN_VISIBILITY;
            if value.contains(MeshPipelineKey::NVF_CLOUD_VOLUME_VISIBILITY) {
                result |= MeshPipelineViewLayoutKey::NVF_CLOUD_VOLUME;
            }
        }
        // NVForever ambient occlusion.
        if value.contains(MeshPipelineKey::NVF_AMBIENT_OCCLUSION) {
            result |= MeshPipelineViewLayoutKey::NVF_AMBIENT_OCCLUSION;
        }
        // NVForever RTGI volume.
        if value.contains(MeshPipelineKey::NVF_RTGI_VOLUME) {
            result |= MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME;
        }
        // NVForever skin colour.
        if value.contains(MeshPipelineKey::NVF_SKIN_ALBEDO) {
            result |= MeshPipelineViewLayoutKey::NVF_SKIN_ALBEDO;
        }
        // NVForever patch (#6073), physical aerial perspective LUT.
        if value.contains(MeshPipelineKey::NVF_AERIAL_LUT) {
            result |= MeshPipelineViewLayoutKey::NVF_AERIAL_LUT;
        }
        // NVForever Bend screen-space shadows.
        if value.contains(MeshPipelineKey::NVF_BEND_SHADOWS) {
            result |= MeshPipelineViewLayoutKey::NVF_BEND_SHADOWS;
        }
        // NVForever RT effects.
        if value.contains(MeshPipelineKey::NVF_RT_EFFECTS) {
            result |= MeshPipelineViewLayoutKey::NVF_RT_EFFECTS;
        }
        // NVForever Two-Level GI-1.0.
        if value.contains(MeshPipelineKey::NVF_GI_RADIANCE) {
            result |= MeshPipelineViewLayoutKey::NVF_GI_RADIANCE;
        }

        result
    }
}

impl From<Msaa> for MeshPipelineViewLayoutKey {
    fn from(value: Msaa) -> Self {
        let mut result = MeshPipelineViewLayoutKey::empty();

        if value.samples() > 1 {
            result |= MeshPipelineViewLayoutKey::MULTISAMPLED;
        }

        result
    }
}

impl From<Option<&ViewPrepassTextures>> for MeshPipelineViewLayoutKey {
    fn from(value: Option<&ViewPrepassTextures>) -> Self {
        let mut result = MeshPipelineViewLayoutKey::empty();

        if let Some(prepass_textures) = value {
            if prepass_textures.depth.is_some() {
                result |= MeshPipelineViewLayoutKey::DEPTH_PREPASS;
            }
            if prepass_textures.normal.is_some() {
                result |= MeshPipelineViewLayoutKey::NORMAL_PREPASS;
            }
            if prepass_textures.motion_vectors.is_some() {
                result |= MeshPipelineViewLayoutKey::MOTION_VECTOR_PREPASS;
            }
            if prepass_textures.deferred.is_some() {
                result |= MeshPipelineViewLayoutKey::DEFERRED_PREPASS;
            }
        }

        result
    }
}

pub(crate) fn buffer_layout(
    buffer_binding_type: BufferBindingType,
    has_dynamic_offset: bool,
    min_binding_size: Option<NonZero<u64>>,
) -> BindGroupLayoutEntryBuilder {
    match buffer_binding_type {
        BufferBindingType::Uniform => uniform_buffer_sized(has_dynamic_offset, min_binding_size),
        BufferBindingType::Storage { read_only } => {
            if read_only {
                storage_buffer_read_only_sized(has_dynamic_offset, min_binding_size)
            } else {
                storage_buffer_sized(has_dynamic_offset, min_binding_size)
            }
        }
    }
}

/// NVForever sun visibility: the mesh view layout's entries for
/// [`NvfSunVisibilityBindings`] under `layout_key` (binding, entry): none without
/// [`MeshPipelineViewLayoutKey::NVF_SUN_VISIBILITY`]; 39-42 with it; 45-46 as well with
/// [`MeshPipelineViewLayoutKey::NVF_CLOUD_VOLUME`].
pub fn nvf_sun_visibility_layout_entries(
    layout_key: MeshPipelineViewLayoutKey,
) -> Vec<(u32, BindGroupLayoutEntryBuilder)> {
    let mut out = Vec::new();
    if !layout_key.contains(MeshPipelineViewLayoutKey::NVF_SUN_VISIBILITY) {
        return out;
    }
    out.push((39, uniform_buffer_sized(false, None)));
    out.push((
        40,
        texture_2d(TextureSampleType::Float { filterable: true }),
    ));
    // The terrain shadow-height map is Rgba32Float, which is not filterable without an
    // optional feature: unfilterable, read with loads only.
    out.push((
        41,
        texture_2d(TextureSampleType::Float { filterable: false }),
    ));
    out.push((42, sampler(SamplerBindingType::Filtering)));
    if layout_key.contains(MeshPipelineViewLayoutKey::NVF_CLOUD_VOLUME) {
        // The light volume's near and far front sets (R16Float arrays, filterable).
        out.push((
            45,
            texture_2d_array(TextureSampleType::Float { filterable: true }),
        ));
        out.push((
            46,
            texture_2d_array(TextureSampleType::Float { filterable: true }),
        ));
    }
    out
}

/// NVForever RTGI volume: the mesh view layout's entries for [`NvfRtgiVolumeBindings`]
/// under `layout_key` (binding, entry): 47-49 with
/// [`MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME`], none without.
pub fn nvf_rtgi_layout_entries(
    layout_key: MeshPipelineViewLayoutKey,
) -> Vec<(u32, BindGroupLayoutEntryBuilder)> {
    if !layout_key.contains(MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME) {
        return Vec::new();
    }
    vec![
        (47, uniform_buffer_sized(false, None)),
        (
            48,
            texture_3d(TextureSampleType::Float { filterable: true }),
        ),
        (49, sampler(SamplerBindingType::Filtering)),
    ]
}

/// NVForever RT effects: the mesh view layout's entries for [`NvfRtEffectsBindings`] under
/// `layout_key` (binding, entry): 58-61 with [`MeshPipelineViewLayoutKey::NVF_RT_EFFECTS`],
/// none without. Fragment stage only: the vertex stage's buffer and structure counts stay
/// upstream's.
pub fn nvf_rt_effects_layout_entries(
    layout_key: MeshPipelineViewLayoutKey,
) -> Vec<(u32, BindGroupLayoutEntryBuilder)> {
    if !layout_key.contains(MeshPipelineViewLayoutKey::NVF_RT_EFFECTS) {
        return Vec::new();
    }
    vec![
        (58, acceleration_structure().visibility(ShaderStages::FRAGMENT)),
        (59, uniform_buffer_sized(false, None).visibility(ShaderStages::FRAGMENT)),
        (
            60,
            texture_2d(TextureSampleType::Float { filterable: false })
                .visibility(ShaderStages::FRAGMENT),
        ),
        (
            61,
            texture_2d(TextureSampleType::Float { filterable: false })
                .visibility(ShaderStages::FRAGMENT),
        ),
    ]
}

/// Returns the appropriate bind group layout vec based on the parameters
fn layout_entries(
    layout_key: MeshPipelineViewLayoutKey,
    &MeshPipelineViewLayoutParams {
        clustered_forward_buffer_binding_type,
        visibility_ranges_buffer_binding_type,
        environment_map_entries,
        irradiance_volume_entries,
        clustered_decal_entries,
        is_oit_supported,
    }: &MeshPipelineViewLayoutParams,
) -> [Vec<BindGroupLayoutEntry>; 2] {
    let mut entries = DynamicBindGroupLayoutEntries::new_with_indices(
        ShaderStages::FRAGMENT,
        (
            // View
            (
                0,
                uniform_buffer::<ViewUniform>(true).visibility(ShaderStages::VERTEX_FRAGMENT),
            ),
            // Lights
            (1, uniform_buffer::<GpuLights>(true)),
            // Point Shadow Texture Cube Array
            (
                2,
                #[cfg(all(
                    not(target_abi = "sim"),
                    any(
                        not(feature = "webgl"),
                        not(target_arch = "wasm32"),
                        feature = "webgpu"
                    )
                ))]
                texture_cube_array(TextureSampleType::Depth),
                #[cfg(any(
                    target_abi = "sim",
                    all(feature = "webgl", target_arch = "wasm32", not(feature = "webgpu"))
                ))]
                texture_cube(TextureSampleType::Depth),
            ),
            // Point Shadow Texture Array Comparison Sampler
            (3, sampler(SamplerBindingType::Comparison)),
            // Point Shadow Texture Array Linear Sampler
            #[cfg(feature = "experimental_pbr_pcss")]
            (4, sampler(SamplerBindingType::Filtering)),
            // NVForever ALCS far maps: the far point shadow texture array (light.rs
            // `HoldLightShadowMaps::far_slots`), with binding 2's samplers.
            #[cfg(all(
                not(target_abi = "sim"),
                any(
                    not(feature = "webgl"),
                    not(target_arch = "wasm32"),
                    feature = "webgpu"
                )
            ))]
            (50, texture_cube_array(TextureSampleType::Depth)),
            // Directional Shadow Texture Array
            (
                5,
                #[cfg(any(
                    not(feature = "webgl"),
                    not(target_arch = "wasm32"),
                    feature = "webgpu"
                ))]
                texture_2d_array(TextureSampleType::Depth),
                #[cfg(all(feature = "webgl", target_arch = "wasm32", not(feature = "webgpu")))]
                texture_2d(TextureSampleType::Depth),
            ),
            // Directional Shadow Texture Array Comparison Sampler
            (6, sampler(SamplerBindingType::Comparison)),
            // Directional Shadow Texture Array Linear Sampler
            #[cfg(feature = "experimental_pbr_pcss")]
            (7, sampler(SamplerBindingType::Filtering)),
            // PointLights
            (
                8,
                buffer_layout(
                    clustered_forward_buffer_binding_type,
                    false,
                    Some(GpuClusteredLights::min_size(
                        clustered_forward_buffer_binding_type,
                    )),
                ),
            ),
            // ClusteredLightIndexLists
            (
                9,
                buffer_layout(
                    clustered_forward_buffer_binding_type,
                    false,
                    Some(
                        ViewClusterBindings::min_size_clusterable_object_index_lists(
                            clustered_forward_buffer_binding_type,
                        ),
                    ),
                ),
            ),
            // ClusterOffsetsAndCounts
            (
                10,
                buffer_layout(
                    clustered_forward_buffer_binding_type,
                    false,
                    Some(ViewClusterBindings::min_size_cluster_offsets_and_counts(
                        clustered_forward_buffer_binding_type,
                    )),
                ),
            ),
            // Globals
            (
                11,
                uniform_buffer::<GlobalsUniform>(false).visibility(ShaderStages::VERTEX_FRAGMENT),
            ),
            // Light probes
            (12, uniform_buffer::<LightProbesUniform>(true)),
            // Visibility ranges
            (
                14,
                buffer_layout(
                    visibility_ranges_buffer_binding_type,
                    false,
                    Some(Vec4::min_size()),
                )
                .visibility(ShaderStages::VERTEX),
            ),
        ),
    );

    if layout_key.contains(MeshPipelineViewLayoutKey::DISTANCE_FOG) {
        entries = entries.extend_with_indices((
            // Fog
            (13, uniform_buffer::<GpuFog>(true)),
        ));
    }
    if layout_key.contains(MeshPipelineViewLayoutKey::SCREEN_SPACE_REFLECTIONS) {
        entries = entries.extend_with_indices((
            // Screen space reflection settings
            (15, uniform_buffer::<ScreenSpaceReflectionsUniform>(true)),
        ));
    }
    if layout_key.contains(MeshPipelineViewLayoutKey::CONTACT_SHADOWS) {
        entries = entries.extend_with_indices((
            // Contact shadows settings
            (16, uniform_buffer::<ContactShadowsUniform>(true)),
        ));
    }
    if layout_key.contains(MeshPipelineViewLayoutKey::SCREEN_SPACE_AMBIENT_OCCLUSION) {
        entries = entries.extend_with_indices((
            // Screen space ambient occlusion texture
            (
                17,
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ));
    }

    if layout_key.contains(MeshPipelineViewLayoutKey::TONEMAP_IN_SHADER) {
        // Tonemapping
        let tonemapping_lut_entries = get_lut_bind_group_layout_entries();
        entries = entries.extend_with_indices((
            (
                TONEMAPPING_LUT_TEXTURE_BINDING_INDEX,
                tonemapping_lut_entries[0],
            ),
            (
                TONEMAPPING_LUT_SAMPLER_BINDING_INDEX,
                tonemapping_lut_entries[1],
            ),
        ));
    }

    // Prepass
    if cfg!(any(feature = "webgpu", not(target_arch = "wasm32")))
        || !layout_key.contains(MeshPipelineViewLayoutKey::MULTISAMPLED)
    {
        for (entry, binding) in prepass::get_bind_group_layout_entries(layout_key)
            .iter()
            .zip([20, 21, 22, 23])
        {
            if let Some(entry) = entry {
                entries = entries.extend_with_indices(((binding as u32, *entry),));
            }
        }
    }

    // View Transmission Texture
    if layout_key.contains(MeshPipelineViewLayoutKey::VIEW_TRANSMISSION_TEXTURE) {
        entries = entries.extend_with_indices((
            (
                24,
                texture_2d(TextureSampleType::Float { filterable: true }),
            ),
            (25, sampler(SamplerBindingType::Filtering)),
        ));
    }

    // OIT
    if layout_key.contains(MeshPipelineViewLayoutKey::OIT_ENABLED) {
        // Check if we can use OIT. This is a hack to avoid errors on webgl --
        // the OIT plugin will warn the user that OIT is not supported on their
        // platform, so we don't need to do it here.
        if is_oit_supported {
            entries = entries.extend_with_indices((
                (
                    26,
                    uniform_buffer::<OrderIndependentTransparencySettings>(true),
                ),
                // oit_nodes_capacity
                (27, uniform_buffer::<u32>(false)),
                // oit_nodes
                (28, storage_buffer_sized(false, None)),
                // oit_heads,
                (29, storage_buffer_sized(false, None)),
                // oit_atomic_counter
                (
                    30,
                    storage_buffer_sized(false, NonZero::<u64>::new(size_of::<u32>() as u64)),
                ),
            ));
        }
    }

    // Atmosphere
    if layout_key.contains(MeshPipelineViewLayoutKey::ATMOSPHERE) {
        entries = entries.extend_with_indices((
            // transmittance LUT
            (
                31,
                texture_2d(TextureSampleType::Float { filterable: true }),
            ),
            (32, sampler(SamplerBindingType::Filtering)),
            // atmosphere data buffer
            (33, storage_buffer_read_only::<GpuAtmosphere>(false)),
        ));
    }

    // Blue noise
    if layout_key.contains(MeshPipelineViewLayoutKey::STBN) {
        entries = entries.extend_with_indices(((
            34,
            texture_2d_array(TextureSampleType::Float { filterable: false }),
        ),));
    }
    // LTC LUTs for area lights
    if cfg!(feature = "area_light_luts") {
        entries = entries.extend_with_indices((
            (
                35,
                texture_2d_array(TextureSampleType::Float { filterable: true }),
            ),
            (36, sampler(SamplerBindingType::Filtering)),
        ));
    }
    // DFG LUT
    if cfg!(feature = "dfg_lut") {
        entries = entries.extend_with_indices((
            (
                37,
                texture_2d(TextureSampleType::Float { filterable: true }),
            ),
            (38, sampler(SamplerBindingType::Filtering)),
        ));
    }
    // NVForever sun visibility ([`NvfSunVisibilityBindings`]).
    for (binding, entry) in nvf_sun_visibility_layout_entries(layout_key) {
        entries = entries.extend_with_indices(((binding, entry),));
    }
    // NVForever ambient occlusion ([`NvfAmbientOcclusionBindings`]).
    if layout_key.contains(MeshPipelineViewLayoutKey::NVF_AMBIENT_OCCLUSION) {
        entries = entries.extend_with_indices((
            (43, uniform_buffer_sized(false, None)),
            (
                44,
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
            (
                56,
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ));
    }
    // NVForever RTGI volume ([`NvfRtgiVolumeBindings`]).
    for (binding, entry) in nvf_rtgi_layout_entries(layout_key) {
        entries = entries.extend_with_indices(((binding, entry),));
    }
    // NVForever skin colour ([`NvfSkinAlbedoBindings`]).
    if layout_key.contains(MeshPipelineViewLayoutKey::NVF_SKIN_ALBEDO) {
        entries = entries.extend_with_indices((
            (
                51,
                texture_storage_2d(TextureFormat::Rgba8Unorm, StorageTextureAccess::WriteOnly),
            ),
            (
                52,
                texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
            ),
        ));
    }
    // NVForever patch (#6073), physical aerial perspective LUT ([`NvfAerialLutBindings`]).
    if layout_key.contains(MeshPipelineViewLayoutKey::NVF_AERIAL_LUT) {
        entries = entries.extend_with_indices((
            (53, uniform_buffer_sized(false, None)),
            (
                54,
                texture_3d(TextureSampleType::Float { filterable: true }),
            ),
            (55, sampler(SamplerBindingType::Filtering)),
        ));
    }
    // NVForever Bend screen-space shadows ([`NvfBendShadowsBindings`]).
    if layout_key.contains(MeshPipelineViewLayoutKey::NVF_BEND_SHADOWS) {
        entries = entries.extend_with_indices(((
            57,
            texture_2d(TextureSampleType::Float { filterable: false }),
        ),));
    }
    // NVForever RT effects ([`NvfRtEffectsBindings`]).
    for (binding, entry) in nvf_rt_effects_layout_entries(layout_key) {
        entries = entries.extend_with_indices(((binding, entry),));
    }
    // NVForever Two-Level GI-1.0 ([`NvfGiBindings`], bindings 62-64).
    if layout_key.contains(MeshPipelineViewLayoutKey::NVF_GI_RADIANCE) {
        entries = entries.extend_with_indices((
            (62, uniform_buffer_sized(false, None)),
            (
                63,
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
            (
                64,
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ));
    }

    let mut binding_array_entries = DynamicBindGroupLayoutEntries::new(ShaderStages::FRAGMENT);
    if layout_key.contains(MeshPipelineViewLayoutKey::ENVIRONMENT_MAP) {
        binding_array_entries = binding_array_entries.extend_with_indices((
            (0, environment_map_entries[0]),
            (1, environment_map_entries[1]),
            (2, environment_map_entries[2]),
        ));
    }

    if layout_key.contains(MeshPipelineViewLayoutKey::IRRADIANCE_VOLUME) {
        // Irradiance volumes
        if IRRADIANCE_VOLUMES_ARE_USABLE {
            binding_array_entries = binding_array_entries.extend_with_indices((
                (3, irradiance_volume_entries[0]),
                (4, irradiance_volume_entries[1]),
            ));
        }
    }

    // Clustered decals
    if let Some(clustered_decal_entries) = clustered_decal_entries {
        binding_array_entries = binding_array_entries.extend_with_indices((
            (5, clustered_decal_entries[0]),
            (6, clustered_decal_entries[1]),
            (7, clustered_decal_entries[2]),
        ));
    }

    [entries.to_vec(), binding_array_entries.to_vec()]
}

/// Parameters needed by [`layout_entries`].
#[derive(Clone, Copy)]
struct MeshPipelineViewLayoutParams {
    clustered_forward_buffer_binding_type: BufferBindingType,
    visibility_ranges_buffer_binding_type: BufferBindingType,
    environment_map_entries: [BindGroupLayoutEntryBuilder; 3],
    irradiance_volume_entries: [BindGroupLayoutEntryBuilder; 2],
    clustered_decal_entries: Option<[BindGroupLayoutEntryBuilder; 3]>,
    is_oit_supported: bool,
}

/// Stores the view layouts entries for creating bind group layouts of pipeline keys.
#[derive(Resource, Clone)]
pub struct MeshPipelineViewLayouts {
    params: Arc<MeshPipelineViewLayoutParams>,
}

pub fn init_mesh_pipeline_view_layouts(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    render_adapter: Res<RenderAdapter>,
) {
    let clustered_forward_buffer_binding_type =
        render_device.get_supported_read_only_binding_type(CLUSTERED_FORWARD_STORAGE_BUFFER_COUNT);
    let visibility_ranges_buffer_binding_type =
        render_device.get_supported_read_only_binding_type(VISIBILITY_RANGES_STORAGE_BUFFER_COUNT);

    let res = MeshPipelineViewLayouts {
        params: Arc::new(MeshPipelineViewLayoutParams {
            clustered_forward_buffer_binding_type,
            visibility_ranges_buffer_binding_type,
            environment_map_entries: environment_map::get_bind_group_layout_entries(
                &render_device,
                &render_adapter,
            ),
            irradiance_volume_entries: irradiance_volume::get_bind_group_layout_entries(
                &render_device,
                &render_adapter,
            ),
            clustered_decal_entries: decal::clustered::get_bind_group_layout_entries(
                &render_device,
                &render_adapter,
            ),
            is_oit_supported: bevy_core_pipeline::oit::resolve::is_oit_supported(
                &render_adapter,
                &render_device,
                false,
            ),
        }),
    };

    commands.insert_resource(res);
}

impl MeshPipelineViewLayouts {
    /// Get view bind group layout for the given key.
    pub fn get_view_layout(&self, layout_key: MeshPipelineViewLayoutKey) -> MeshPipelineViewLayout {
        let mut entries = layout_entries(layout_key, &self.params);

        #[cfg(debug_assertions)]
        let texture_count: usize = entries
            .iter()
            .flat_map(|e| {
                e.iter()
                    .filter(|entry| matches!(entry.ty, BindingType::Texture { .. }))
            })
            .count();

        #[cfg(debug_assertions)]
        if texture_count > MESH_PIPELINE_VIEW_LAYOUT_SAFE_MAX_TEXTURES {
            // Issue our own warning here because Naga's error message is a bit cryptic in this situation
            once!(warn!(
                "Too many textures in mesh pipeline view layout, this might cause us \
            to hit `wgpu::Limits::max_sampled_textures_per_shader_stage` in some environments."
            ));
        }

        MeshPipelineViewLayout {
            main_layout: BindGroupLayoutDescriptor {
                label: layout_key.label().into(),
                entries: core::mem::take(&mut entries[0]),
            },
            binding_array_layout: BindGroupLayoutDescriptor {
                label: layout_key
                    .label()
                    .replace("mesh_view_layout:", "mesh_view_layout_binding_array:")
                    .into(),
                entries: core::mem::take(&mut entries[1]),
            },
            empty_layout: BindGroupLayoutDescriptor {
                label: "mesh_view_layout_empty".into(),
                entries: vec![],
            },
        }
    }
}

// NVForever (#5873): Per-view MeshViewBindGroupCache with exact resource-handle keys.
/// Maximum number of frames an unused [`SmallLru4`] slot may remain cached before
/// being released. Four frames keeps 100% hit rate for 4-way ping-pong views while
/// promptly releasing stale `TextureView`/`BindGroup` handles after settings or
/// shadow/upscaling toggles.
const MESH_VIEW_BG_MAX_IDLE_FRAMES: u64 = 4;

/// Per-view cache for [`prepare_mesh_view_bind_groups`] so steady-state frames
/// reuse live `BindGroup`s whenever every bound resource identity, buffer range,
/// and layout ID is unchanged while still writing fresh dynamic `main_offsets`.
#[doc(hidden)]
#[derive(Default)]
pub struct MeshViewBindGroupCache {
    frame: u64,
    views: EntityHashMap<CachedMeshViewBindGroups>,
}

struct SmallLru4<K, T> {
    entries: [Option<(K, u64, u64, T)>; 4],
    tick: u64,
}

impl<K, T> Default for SmallLru4<K, T> {
    fn default() -> Self {
        Self {
            entries: [None, None, None, None],
            tick: 0,
        }
    }
}

impl<K, T> SmallLru4<K, T> {
    fn clear(&mut self) {
        self.entries = [None, None, None, None];
    }

    fn prune_stale(&mut self, frame: u64, max_idle_frames: u64) {
        for slot in &mut self.entries {
            if let Some((_, _, last_frame, _)) = slot
                && frame.wrapping_sub(*last_frame) > max_idle_frames
            {
                *slot = None;
            }
        }
    }

    fn get_or_try_insert_with(
        &mut self,
        frame: u64,
        matches: impl Fn(&K) -> bool,
        make_key: impl FnOnce() -> Option<K>,
        create: impl FnOnce() -> T,
    ) -> Option<&T> {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        for slot_idx in 0..self.entries.len() {
            if let Some((entry_key, entry_tick, entry_frame, _)) = &mut self.entries[slot_idx]
                && matches(entry_key)
            {
                *entry_tick = tick;
                *entry_frame = frame;
                return Some(&self.entries[slot_idx].as_ref().unwrap().3);
            }
        }
        let key = make_key()?;
        let target_idx = self
            .entries
            .iter()
            .position(Option::is_none)
            .unwrap_or_else(|| {
                self.entries
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, entry)| entry.as_ref().map_or(0, |(_, t, _, _)| *t))
                    .map_or(0, |(idx, _)| idx)
            });
        self.entries[target_idx] = Some((key, tick, frame, create()));
        Some(&self.entries[target_idx].as_ref().unwrap().3)
    }
}

// NVForever (#5873): Exact owned resource-handle key for MeshViewBindGroupCache.
// Storing cloned Bevy/wgpu handles (already kept alive by the cached BindGroup for at most
// MESH_VIEW_BG_MAX_IDLE_FRAMES idle frames) prevents freed-address reuse and eliminates hash
// collisions, while `matches()` checks live `BindGroupEntry` slices with zero allocations on hit.
enum CachedBindingResource {
    Buffer {
        buffer: Buffer,
        offset: u64,
        size: Option<core::num::NonZeroU64>,
    },
    BufferArray(Vec<(Buffer, u64, Option<core::num::NonZeroU64>)>),
    Sampler(Sampler),
    SamplerArray(Vec<Sampler>),
    TextureView(TextureView),
    TextureViewArray(Vec<TextureView>),
}

impl CachedBindingResource {
    fn from_resource(resource: &BindingResource<'_>) -> Option<Self> {
        match resource {
            BindingResource::Buffer(bb) => Some(Self::Buffer {
                buffer: Buffer::from(bb.buffer.clone()),
                offset: bb.offset,
                size: bb.size,
            }),
            BindingResource::BufferArray(arr) => Some(Self::BufferArray(
                arr.iter()
                    .map(|bb| (Buffer::from(bb.buffer.clone()), bb.offset, bb.size))
                    .collect(),
            )),
            BindingResource::Sampler(s) => Some(Self::Sampler(Sampler::from((*s).clone()))),
            BindingResource::SamplerArray(arr) => Some(Self::SamplerArray(
                arr.iter().map(|s| Sampler::from((*s).clone())).collect(),
            )),
            BindingResource::TextureView(tv) => {
                Some(Self::TextureView(TextureView::from((*tv).clone())))
            }
            BindingResource::TextureViewArray(arr) => Some(Self::TextureViewArray(
                arr.iter()
                    .map(|tv| TextureView::from((*tv).clone()))
                    .collect(),
            )),
            _ => None,
        }
    }

    fn matches(&self, resource: &BindingResource<'_>) -> bool {
        match (self, resource) {
            (
                Self::Buffer {
                    buffer,
                    offset,
                    size,
                },
                BindingResource::Buffer(bb),
            ) => &**buffer == bb.buffer && *offset == bb.offset && *size == bb.size,
            (Self::BufferArray(cached), BindingResource::BufferArray(arr)) => {
                cached.len() == arr.len()
                    && cached
                        .iter()
                        .zip(*arr)
                        .all(|((b, o, s), bb)| &**b == bb.buffer && *o == bb.offset && *s == bb.size)
            }
            (Self::Sampler(s), BindingResource::Sampler(r)) => &**s == *r,
            (Self::SamplerArray(cached), BindingResource::SamplerArray(arr)) => {
                cached.len() == arr.len() && cached.iter().zip(*arr).all(|(a, b)| &**a == *b)
            }
            (Self::TextureView(tv), BindingResource::TextureView(r)) => &**tv == *r,
            (Self::TextureViewArray(cached), BindingResource::TextureViewArray(arr)) => {
                cached.len() == arr.len() && cached.iter().zip(*arr).all(|(a, b)| &**a == *b)
            }
            _ => false,
        }
    }
}

struct MeshViewBindGroupKey {
    layout_id: BindGroupLayoutId,
    entries: Vec<(u32, CachedBindingResource)>,
}

impl MeshViewBindGroupKey {
    fn from_entries(layout_id: BindGroupLayoutId, entries: &[BindGroupEntry<'_>]) -> Option<Self> {
        let mut owned = Vec::with_capacity(entries.len());
        for entry in entries {
            owned.push((
                entry.binding,
                CachedBindingResource::from_resource(&entry.resource)?,
            ));
        }
        Some(Self {
            layout_id,
            entries: owned,
        })
    }

    fn matches(&self, layout_id: BindGroupLayoutId, entries: &[BindGroupEntry<'_>]) -> bool {
        self.layout_id == layout_id
            && self.entries.len() == entries.len()
            && self
                .entries
                .iter()
                .zip(entries)
                .all(|((binding, res), entry)| {
                    *binding == entry.binding && res.matches(&entry.resource)
                })
    }
}

struct CachedMeshViewBindGroups {
    last_frame: u64,
    target_size: Option<bevy_math::UVec2>,
    main_layout_id: BindGroupLayoutId,
    main: SmallLru4<MeshViewBindGroupKey, BindGroup>,
    binding_array_layout_id: BindGroupLayoutId,
    binding_array: SmallLru4<MeshViewBindGroupKey, BindGroup>,
    empty_layout_id: BindGroupLayoutId,
    empty: BindGroup,
}

#[derive(Component)]
pub struct MeshViewBindGroup {
    pub main: BindGroup,
    pub main_offsets: ArrayVec<u32, 7>,
    pub binding_array: BindGroup,
    pub empty: BindGroup,
    /// NVForever RTGI volume: the volume texture `main` was made with ([`NvfRtgiDrawn`]).
    pub nvf_rtgi_texture: Option<TextureViewId>,
}

pub fn prepare_mesh_view_bind_groups(
    mut commands: Commands,
    (render_device, pipeline_cache, render_adapter): (
        Res<RenderDevice>,
        Res<PipelineCache>,
        Res<RenderAdapter>,
    ),
    mesh_pipeline: Res<MeshPipeline>,
    shadow_samplers: Res<ShadowSamplers>,
    (light_meta, global_clusterable_object_meta, fog_meta, view_uniforms): (
        Res<LightMeta>,
        Res<GlobalClusterableObjectMeta>,
        Res<FogMeta>,
        Res<ViewUniforms>,
    ),
    views: Query<(
        Entity,
        Option<&ExtractedCamera>,
        &ViewShadowBindings,
        &ViewClusterBindings,
        &Msaa,
        Option<&ScreenSpaceAmbientOcclusionResources>,
        Option<&ViewPrepassTextures>,
        Option<&ViewTransmissionTexture>,
        Option<&AtmosphereTextures>,
        Option<&AtmosphereBuffer>,
        &Tonemapping,
        (
            Option<&RenderViewLightProbes<EnvironmentMapLight>>,
            Option<&RenderViewLightProbes<IrradianceVolume>>,
            // NVForever sun visibility.
            Option<&NvfSunVisibilityBindings>,
            // NVForever ambient occlusion.
            Option<&NvfAmbientOcclusionBindings>,
            // NVForever RTGI volume.
            Option<&NvfRtgiVolumeBindings>,
            // NVForever skin colour.
            Option<&NvfSkinAlbedoBindings>,
            // NVForever patch (#6073), physical aerial perspective LUT.
            Option<&NvfAerialLutBindings>,
            // NVForever Bend screen-space shadows.
            Option<&NvfBendShadowsBindings>,
            // NVForever Two-Level GI-1.0.
            Option<&NvfGiBindings>,
            // NVForever RT effects.
            Option<&NvfRtEffectsBindings>,
        ),
        Has<ExtractedAtmosphere>,
        (
            &ViewUniformOffset,
            &ViewLightsUniformOffset,
            &ViewLightProbesUniformOffset,
            Option<&ViewFogUniformOffset>,
            Option<&ViewScreenSpaceReflectionsUniformOffset>,
            Option<&ViewContactShadowsUniformOffset>,
            Option<&OrderIndependentTransparencySettingsOffset>,
            Has<ScreenSpaceTransmission>,
        ),
    )>,
    (images, fallback_image, fallback_image_zero): (
        Res<RenderAssets<GpuImage>>,
        Res<FallbackImage>,
        Res<FallbackImageZero>,
    ),
    (globals_buffer, mut bind_group_cache): (
        Res<GlobalsBuffer>,
        bevy_ecs::system::Local<MeshViewBindGroupCache>,
    ),
    tonemapping_luts: Res<TonemappingLuts>,
    light_probes_buffer: Res<LightProbesBuffer>,
    visibility_ranges: Res<RenderVisibilityRanges>,
    (ssr_buffer, contact_shadows_buffer, oit_buffers): (
        Res<ScreenSpaceReflectionsBuffer>,
        Res<ContactShadowsBuffer>,
        Res<OitBuffers>,
    ),
    (decals_buffer, render_decals, atmosphere_sampler, blue_noise, area_light_luts, dfg_lut): (
        Res<DecalsBuffer>,
        Res<RenderClusteredDecals>,
        Option<Res<AtmosphereSampler>>,
        Res<Bluenoise>,
        Res<AreaLightLuts>,
        Res<DfgLut>,
    ),
    // TODO: Figure out how to reuse the memory. `BindGroupEntry` is non-send on wasm with atomics.
    #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
    mut entries_cache: bevy_ecs::system::Local<Vec<BindGroupEntry>>,
    #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
    mut entries_binding_array_cache: bevy_ecs::system::Local<Vec<BindGroupEntry>>,
) {
    bind_group_cache.frame = bind_group_cache.frame.wrapping_add(1);
    let frame = bind_group_cache.frame;

    if let (
        Some(view_binding),
        Some(light_binding),
        Some(clusterable_objects_binding),
        Some(globals),
        Some(light_probes_binding),
        Some(visibility_ranges_buffer),
    ) = (
        view_uniforms.uniforms.binding(),
        light_meta.view_gpu_lights.binding(),
        global_clusterable_object_meta
            .gpu_clustered_lights
            .binding(),
        globals_buffer.buffer.binding(),
        light_probes_buffer.binding(),
        visibility_ranges.buffer().buffer(),
    ) {
        for (
            entity,
            camera,
            shadow_bindings,
            cluster_bindings,
            msaa,
            ssao_resources,
            prepass_textures,
            transmission_texture,
            atmosphere_textures,
            atmosphere_buffer,
            tonemapping,
            (
                render_view_environment_maps,
                render_view_irradiance_volumes,
                nvf_sun_visibility,
                nvf_ambient_occlusion,
                nvf_rtgi_volume,
                nvf_skin_albedo,
                nvf_aerial_lut, // NVForever patch (#6073)
                nvf_bend_shadows,
                nvf_gi,
                nvf_rt_effects,
            ),
            has_atmosphere,
            (
                view_uniform_offset,
                view_lights_offset,
                view_light_probes_offset,
                view_fog_offset,
                view_ssr_offset,
                view_contact_shadows_offset,
                view_oit_settings_offset,
                has_transmission,
            ),
        ) in &views
        {
            let mut entries = DynamicBindGroupEntries::new();
            let mut entries_binding_array = DynamicBindGroupEntries::new();
            #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
            {
                // Take cache that has static lifetime for `DynamicBindGroupEntries`.
                // See <https://users.rust-lang.org/t/how-to-cache-a-vectors-capacity/94478/10>.
                entries.entries = core::mem::take(&mut *entries_cache)
                    .into_iter()
                    .map(|_| -> BindGroupEntry { unreachable!() })
                    .collect();
                entries_binding_array.entries = core::mem::take(&mut *entries_binding_array_cache)
                    .into_iter()
                    .map(|_| -> BindGroupEntry { unreachable!() })
                    .collect();
            }

            let tonemap_in_shader =
                camera.is_none_or(|camera| !camera.hdr) && tonemapping.is_enabled();
            let mut layout_key = MeshPipelineViewLayoutKey::from(*msaa)
                | MeshPipelineViewLayoutKey::from(prepass_textures);
            let mut offsets = ArrayVec::from_iter([
                view_uniform_offset.offset,
                view_lights_offset.offset,
                **view_light_probes_offset,
            ]);

            entries = entries.extend_with_indices((
                (0, view_binding.clone()),
                (1, light_binding.clone()),
                (2, &shadow_bindings.point_light_depth_texture_view),
                (3, &shadow_samplers.point_light_comparison_sampler),
                #[cfg(feature = "experimental_pbr_pcss")]
                (4, &shadow_samplers.point_light_linear_sampler),
                // NVForever ALCS far maps.
                #[cfg(all(
                    not(target_abi = "sim"),
                    any(
                        not(feature = "webgl"),
                        not(target_arch = "wasm32"),
                        feature = "webgpu"
                    )
                ))]
                (50, &shadow_bindings.nvf_point_light_far_depth_texture_view),
                (5, &shadow_bindings.directional_light_depth_texture_view),
                (6, &shadow_samplers.directional_light_comparison_sampler),
                #[cfg(feature = "experimental_pbr_pcss")]
                (7, &shadow_samplers.directional_light_linear_sampler),
                (8, clusterable_objects_binding.clone()),
                (
                    9,
                    cluster_bindings
                        .clusterable_object_index_lists_binding()
                        .unwrap(),
                ),
                (10, cluster_bindings.offsets_and_counts_binding().unwrap()),
                (11, globals.clone()),
                (12, light_probes_binding.clone()),
                (14, visibility_ranges_buffer.as_entire_binding()),
            ));

            if let Some(view_fog_offset) = view_fog_offset {
                layout_key |= MeshPipelineViewLayoutKey::DISTANCE_FOG;
                offsets.push(view_fog_offset.offset);
                entries =
                    entries.extend_with_indices(((13, fog_meta.gpu_fogs.binding().unwrap()),));
            }

            if let Some(view_ssr_offset) = view_ssr_offset {
                layout_key |= MeshPipelineViewLayoutKey::SCREEN_SPACE_REFLECTIONS;
                offsets.push(**view_ssr_offset);
                entries = entries.extend_with_indices(((15, ssr_buffer.binding().unwrap()),));
            }

            if let Some(view_contact_shadows_offset) = view_contact_shadows_offset {
                layout_key |= MeshPipelineViewLayoutKey::CONTACT_SHADOWS;
                offsets.push(**view_contact_shadows_offset);
                entries = entries
                    .extend_with_indices(((16, contact_shadows_buffer.0.binding().unwrap()),));
            }

            if let Some(view_oit_settings_offset) = view_oit_settings_offset {
                layout_key |= MeshPipelineViewLayoutKey::OIT_ENABLED;
                offsets.push(view_oit_settings_offset.offset);
                entries = entries.extend_with_indices((
                    (26, oit_buffers.settings.binding().unwrap()),
                    (27, oit_buffers.nodes_capacity.binding().unwrap()),
                    (28, oit_buffers.nodes.binding().unwrap()),
                    (29, oit_buffers.heads.binding().unwrap()),
                    (30, oit_buffers.atomic_counter.binding().unwrap()),
                ));
            }

            if has_atmosphere
                && let Some(atmosphere_textures) = atmosphere_textures
                && let Some(atmosphere_buffer) = atmosphere_buffer
                && let Some(atmosphere_sampler) = atmosphere_sampler.as_ref()
                && let Some(atmosphere_buffer_binding) = atmosphere_buffer.buffer.binding()
            {
                layout_key |= MeshPipelineViewLayoutKey::ATMOSPHERE;
                entries = entries.extend_with_indices((
                    (31, &atmosphere_textures.transmittance_lut.default_view),
                    (32, &***atmosphere_sampler),
                    (33, atmosphere_buffer_binding),
                ));
            }

            if cfg!(feature = "bluenoise_texture") {
                layout_key |= MeshPipelineViewLayoutKey::STBN;
                let stbn_view = &images
                    .get(&blue_noise.texture)
                    .expect("STBN texture is added unconditionally with at least a placeholder")
                    .texture_view;
                entries = entries.extend_with_indices(((34, stbn_view),));
            }

            if tonemap_in_shader {
                layout_key |= MeshPipelineViewLayoutKey::TONEMAP_IN_SHADER;
                let lut_bindings =
                    get_lut_bindings(&images, &tonemapping_luts, tonemapping, &fallback_image);
                entries = entries.extend_with_indices((
                    (TONEMAPPING_LUT_TEXTURE_BINDING_INDEX, lut_bindings.0),
                    (TONEMAPPING_LUT_SAMPLER_BINDING_INDEX, lut_bindings.1),
                ));
            }

            if let Some(ssao_resources) = ssao_resources {
                layout_key |= MeshPipelineViewLayoutKey::SCREEN_SPACE_AMBIENT_OCCLUSION;
                let ssao_view = &ssao_resources
                    .screen_space_ambient_occlusion_texture
                    .default_view;
                entries = entries.extend_with_indices(((17, ssao_view),));
            }

            if has_transmission {
                layout_key |= MeshPipelineViewLayoutKey::VIEW_TRANSMISSION_TEXTURE;
                let transmission_view = transmission_texture
                    .map(|transmission| &transmission.view)
                    .unwrap_or(&fallback_image_zero.texture_view);
                let transmission_sampler = transmission_texture
                    .map(|transmission| &transmission.sampler)
                    .unwrap_or(&fallback_image_zero.sampler);
                entries = entries
                    .extend_with_indices(((24, transmission_view), (25, transmission_sampler)));
            }

            // When using WebGL, we can't have a multisampled texture with `TEXTURE_BINDING`
            // See https://github.com/gfx-rs/wgpu/issues/5263
            let prepass_bindings;
            if cfg!(any(feature = "webgpu", not(target_arch = "wasm32"))) || msaa.samples() == 1 {
                prepass_bindings = prepass::get_bindings(prepass_textures);
                for (binding, index) in prepass_bindings
                    .iter()
                    .map(Option::as_ref)
                    .zip([20, 21, 22, 23])
                    .flat_map(|(b, i)| b.map(|b| (b, i)))
                {
                    entries = entries.extend_with_indices(((index, binding),));
                }
            };

            // LTC LUTs for area lights
            if cfg!(feature = "area_light_luts") {
                let (ltc_view, ltc_sampler) = images
                    .get(&area_light_luts.image)
                    .map(|img| (&img.texture_view, &img.sampler))
                    .unwrap_or((
                        &fallback_image.d2_array.texture_view,
                        &fallback_image.d2_array.sampler,
                    ));
                entries = entries.extend_with_indices(((35, ltc_view), (36, ltc_sampler)));
            }

            // DFG LUT
            if cfg!(feature = "dfg_lut") {
                let (dfg_view, dfg_sampler) = images
                    .get(&dfg_lut.texture)
                    .map(|img| (&img.texture_view, &img.sampler))
                    .unwrap_or((&fallback_image.d2.texture_view, &fallback_image.d2.sampler));
                entries = entries.extend_with_indices(((37, dfg_view), (38, dfg_sampler)));
            }

            // NVForever sun visibility: present exactly when `check_views_need_specialization`
            // gave the view's pipelines `MeshPipelineKey::NVF_SUN_VISIBILITY`.
            if let Some(sun) = nvf_sun_visibility {
                layout_key |= MeshPipelineViewLayoutKey::NVF_SUN_VISIBILITY;
                entries = entries.extend_with_indices((
                    (39, sun.uniform.as_entire_binding()),
                    (40, &sun.cloud_texture),
                    (41, &sun.terrain_texture),
                    (42, &sun.sampler),
                ));
                // Bindings 45-46 only in the layout that has them (the weather-only one
                // leaves them out).
                if sun.cloud_volume {
                    layout_key |= MeshPipelineViewLayoutKey::NVF_CLOUD_VOLUME;
                    entries = entries
                        .extend_with_indices(((45, &sun.light_near), (46, &sun.light_far)));
                }
            }

            // NVForever ambient occlusion: present exactly when
            // `check_views_need_specialization` gave the view's pipelines
            // `MeshPipelineKey::NVF_AMBIENT_OCCLUSION`.
            if let Some(ao) = nvf_ambient_occlusion {
                layout_key |= MeshPipelineViewLayoutKey::NVF_AMBIENT_OCCLUSION;
                entries = entries.extend_with_indices((
                    (43, ao.uniform.as_entire_binding()),
                    (44, &ao.texture),
                    (56, &ao.bent_normal),
                ));
            }

            // NVForever RTGI volume: present exactly when `check_views_need_specialization`
            // gave the view's pipelines `MeshPipelineKey::NVF_RTGI_VOLUME`.
            NVF_VIEW_BIND_GROUPS.fetch_add(1, Ordering::Relaxed);
            let nvf_rtgi_texture = nvf_rtgi_volume.map(|v| v.texture.id());
            if let Some(volume) = nvf_rtgi_volume {
                NVF_RTGI_VIEW_BIND_GROUPS.fetch_add(1, Ordering::Relaxed);
                layout_key |= MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME;
                entries = entries.extend_with_indices((
                    (47, volume.uniform.as_entire_binding()),
                    (48, &volume.texture),
                    (49, &volume.sampler),
                ));
            }

            // NVForever skin colour: present exactly when `check_views_need_specialization`
            // gave the view's pipelines `MeshPipelineKey::NVF_SKIN_ALBEDO`.
            if let Some(skin) = nvf_skin_albedo {
                layout_key |= MeshPipelineViewLayoutKey::NVF_SKIN_ALBEDO;
                entries = entries.extend_with_indices(((51, &skin.texture), (52, &skin.spec)));
            }
            // NVForever RT effects: present exactly when `check_views_need_specialization`
            // gave the view's pipelines `MeshPipelineKey::NVF_RT_EFFECTS`.
            if let Some(rt) = nvf_rt_effects {
                NVF_RT_EFFECTS_VIEW_BIND_GROUPS.fetch_add(1, Ordering::Relaxed);
                layout_key |= MeshPipelineViewLayoutKey::NVF_RT_EFFECTS;
                entries = entries.extend_with_indices((
                    (58, rt.tlas.as_binding()),
                    (59, rt.uniform.as_entire_binding()),
                    (60, &rt.visibility),
                    (61, &rt.depth),
                ));
            }

            // NVForever patch (#6073), physical aerial perspective LUT: bindings 53-55.
            if let Some(aerial) = nvf_aerial_lut {
                layout_key |= MeshPipelineViewLayoutKey::NVF_AERIAL_LUT;
                entries = entries.extend_with_indices((
                    (53, aerial.uniform.as_entire_binding()),
                    (54, &aerial.texture),
                    (55, &aerial.sampler),
                ));
            }

            // NVForever Bend screen-space shadows: present exactly when
            // `check_views_need_specialization` gave the view's pipelines
            // `MeshPipelineKey::NVF_BEND_SHADOWS`.
            if let Some(bend) = nvf_bend_shadows {
                layout_key |= MeshPipelineViewLayoutKey::NVF_BEND_SHADOWS;
                entries = entries.extend_with_indices(((57, &bend.texture),));
            }

            // NVForever Two-Level GI-1.0: present exactly when `check_views_need_specialization`
            // gave the view's pipelines `MeshPipelineKey::NVF_GI_RADIANCE`.
            if let Some(gi) = nvf_gi {
                layout_key |= MeshPipelineViewLayoutKey::NVF_GI_RADIANCE;
                entries = entries.extend_with_indices((
                    (62, gi.uniform.as_entire_binding()),
                    (63, &gi.texture),
                    (64, &gi.dir_depth_texture),
                ));
            }

            let environment_map_bind_group_entries =
                render_view_environment_maps.map(|render_view_environment_maps| {
                    layout_key |= MeshPipelineViewLayoutKey::ENVIRONMENT_MAP;

                    RenderViewEnvironmentMapBindGroupEntries::get(
                        Some(render_view_environment_maps),
                        &images,
                        &fallback_image,
                        &render_device,
                        &render_adapter,
                    )
                });
            match environment_map_bind_group_entries {
                Some(RenderViewEnvironmentMapBindGroupEntries::Single {
                    diffuse_texture_view,
                    specular_texture_view,
                    sampler,
                }) => {
                    entries_binding_array = entries_binding_array.extend_with_indices((
                        (0, diffuse_texture_view),
                        (1, specular_texture_view),
                        (2, sampler),
                    ));
                }
                Some(RenderViewEnvironmentMapBindGroupEntries::Multiple {
                    ref diffuse_texture_views,
                    ref specular_texture_views,
                    sampler,
                }) => {
                    entries_binding_array = entries_binding_array.extend_with_indices((
                        (0, diffuse_texture_views.as_slice()),
                        (1, specular_texture_views.as_slice()),
                        (2, sampler),
                    ));
                }
                None => {}
            }

            let irradiance_volume_bind_group_entries =
                if render_view_irradiance_volumes.is_some() && IRRADIANCE_VOLUMES_ARE_USABLE {
                    layout_key |= MeshPipelineViewLayoutKey::IRRADIANCE_VOLUME;

                    Some(RenderViewIrradianceVolumeBindGroupEntries::get(
                        render_view_irradiance_volumes,
                        &images,
                        &fallback_image,
                        &render_device,
                        &render_adapter,
                    ))
                } else {
                    None
                };

            match irradiance_volume_bind_group_entries {
                Some(RenderViewIrradianceVolumeBindGroupEntries::Single {
                    texture_view,
                    sampler,
                }) => {
                    entries_binding_array = entries_binding_array
                        .extend_with_indices(((3, texture_view), (4, sampler)));
                }
                Some(RenderViewIrradianceVolumeBindGroupEntries::Multiple {
                    ref texture_views,
                    sampler,
                }) => {
                    entries_binding_array = entries_binding_array
                        .extend_with_indices(((3, texture_views.as_slice()), (4, sampler)));
                }
                None => {}
            }

            let decal_bind_group_entries = RenderViewClusteredDecalBindGroupEntries::get(
                &render_decals,
                &decals_buffer,
                &images,
                &fallback_image,
                &render_device,
                &render_adapter,
            );

            // Add the decal bind group entries.
            if let Some(ref render_view_decal_bind_group_entries) = decal_bind_group_entries {
                entries_binding_array = entries_binding_array.extend_with_indices((
                    // `clustered_decals`
                    (
                        5,
                        render_view_decal_bind_group_entries
                            .decals
                            .as_entire_binding(),
                    ),
                    // `clustered_decal_textures`
                    (
                        6,
                        render_view_decal_bind_group_entries
                            .texture_views
                            .as_slice(),
                    ),
                    // `clustered_decal_sampler`
                    (7, render_view_decal_bind_group_entries.sampler),
                ));
            }

            let layout = mesh_pipeline.get_view_layout(layout_key);
            let main_layout = pipeline_cache.get_bind_group_layout(&layout.main_layout);
            let binding_array_layout =
                pipeline_cache.get_bind_group_layout(&layout.binding_array_layout);
            let empty_layout = pipeline_cache.get_bind_group_layout(&layout.empty_layout);
            // NVForever (#5873): Reuse per-view bind groups via exact resource-handle cache keys.
            let main_layout_id = main_layout.id();
            let binding_array_layout_id = binding_array_layout.id();
            let empty_layout_id = empty_layout.id();
            let target_size = camera.and_then(|c| c.physical_target_size);

            let (main, binding_array, empty) = match bind_group_cache.views.get_mut(&entity) {
                Some(cached) => {
                    cached.last_frame = frame;
                    if cached.target_size != target_size {
                        cached.main.clear();
                        cached.binding_array.clear();
                        cached.target_size = target_size;
                    }
                    if cached.main_layout_id != main_layout_id {
                        cached.main.clear();
                        cached.main_layout_id = main_layout_id;
                    }
                    if cached.binding_array_layout_id != binding_array_layout_id {
                        cached.binding_array.clear();
                        cached.binding_array_layout_id = binding_array_layout_id;
                    }
                    let main = cached
                        .main
                        .get_or_try_insert_with(
                            frame,
                            |key| key.matches(main_layout_id, &entries),
                            || MeshViewBindGroupKey::from_entries(main_layout_id, &entries),
                            || {
                                render_device.create_bind_group(
                                    "mesh_view_bind_group",
                                    &main_layout,
                                    &entries,
                                )
                            },
                        )
                        .cloned()
                        .unwrap_or_else(|| {
                            render_device.create_bind_group(
                                "mesh_view_bind_group",
                                &main_layout,
                                &entries,
                            )
                        });
                    let binding_array = cached
                        .binding_array
                        .get_or_try_insert_with(
                            frame,
                            |key| key.matches(binding_array_layout_id, &entries_binding_array),
                            || {
                                MeshViewBindGroupKey::from_entries(
                                    binding_array_layout_id,
                                    &entries_binding_array,
                                )
                            },
                            || {
                                render_device.create_bind_group(
                                    "mesh_view_bind_group_binding_array",
                                    &binding_array_layout,
                                    &entries_binding_array,
                                )
                            },
                        )
                        .cloned()
                        .unwrap_or_else(|| {
                            render_device.create_bind_group(
                                "mesh_view_bind_group_binding_array",
                                &binding_array_layout,
                                &entries_binding_array,
                            )
                        });
                    if cached.empty_layout_id != empty_layout_id {
                        cached.empty = render_device.create_bind_group(
                            "mesh_view_bind_group_empty",
                            &empty_layout,
                            &[],
                        );
                        cached.empty_layout_id = empty_layout_id;
                    }
                    cached.main.prune_stale(frame, MESH_VIEW_BG_MAX_IDLE_FRAMES);
                    cached
                        .binding_array
                        .prune_stale(frame, MESH_VIEW_BG_MAX_IDLE_FRAMES);
                    (main, binding_array, cached.empty.clone())
                }
                None => {
                    let mut main_lru = SmallLru4::<MeshViewBindGroupKey, BindGroup>::default();
                    let main = main_lru
                        .get_or_try_insert_with(
                            frame,
                            |key| key.matches(main_layout_id, &entries),
                            || MeshViewBindGroupKey::from_entries(main_layout_id, &entries),
                            || {
                                render_device.create_bind_group(
                                    "mesh_view_bind_group",
                                    &main_layout,
                                    &entries,
                                )
                            },
                        )
                        .cloned()
                        .unwrap_or_else(|| {
                            render_device.create_bind_group(
                                "mesh_view_bind_group",
                                &main_layout,
                                &entries,
                            )
                        });
                    let mut binding_array_lru =
                        SmallLru4::<MeshViewBindGroupKey, BindGroup>::default();
                    let binding_array = binding_array_lru
                        .get_or_try_insert_with(
                            frame,
                            |key| key.matches(binding_array_layout_id, &entries_binding_array),
                            || {
                                MeshViewBindGroupKey::from_entries(
                                    binding_array_layout_id,
                                    &entries_binding_array,
                                )
                            },
                            || {
                                render_device.create_bind_group(
                                    "mesh_view_bind_group_binding_array",
                                    &binding_array_layout,
                                    &entries_binding_array,
                                )
                            },
                        )
                        .cloned()
                        .unwrap_or_else(|| {
                            render_device.create_bind_group(
                                "mesh_view_bind_group_binding_array",
                                &binding_array_layout,
                                &entries_binding_array,
                            )
                        });
                    let empty = render_device.create_bind_group(
                        "mesh_view_bind_group_empty",
                        &empty_layout,
                        &[],
                    );
                    bind_group_cache.views.insert(
                        entity,
                        CachedMeshViewBindGroups {
                            last_frame: frame,
                            target_size,
                            main_layout_id,
                            main: main_lru,
                            binding_array_layout_id,
                            binding_array: binding_array_lru,
                            empty_layout_id,
                            empty: empty.clone(),
                        },
                    );
                    (main, binding_array, empty)
                }
            };

            commands.entity(entity).insert((MeshViewBindGroup {
                nvf_rtgi_texture,
                main_offsets: offsets,
                main,
                binding_array,
                empty,
            },));

            #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
            {
                entries.entries.clear();
                entries_binding_array.entries.clear();
                *entries_cache = entries
                    .entries
                    .into_iter()
                    .map(|_| -> BindGroupEntry<'static> { unreachable!() })
                    .collect();
                *entries_binding_array_cache = entries_binding_array
                    .entries
                    .into_iter()
                    .map(|_| -> BindGroupEntry<'static> { unreachable!() })
                    .collect();
            }
        }
    }
    bind_group_cache.views.retain(|_, cached| cached.last_frame == frame);
}

// NVForever (#5873): Unit tests for SmallLru4 exact-key caching and stale-slot prevention.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_lru4_hits_4_way_ping_pong_evicts_lru_and_prunes_stale_slots() {
        let mut cache = SmallLru4::<(u64, u64), u32>::default();
        let mut builds = 0u32;
        let keys = [(1, 1), (2, 2), (3, 3), (4, 4)];
        let mut frame = 1u64;

        // Warm all 4 slots (e.g. 2x sun visibility ping-pong * 2x depth prepass double buffer).
        for (i, &k) in keys.iter().enumerate() {
            let val = *cache
                .get_or_try_insert_with(
                    frame,
                    |entry| *entry == k,
                    || Some(k),
                    || {
                        builds += 1;
                        (i as u32) + 10
                    },
                )
                .unwrap();
            assert_eq!(val, (i as u32) + 10);
            frame += 1;
        }
        assert_eq!(builds, 4);

        // Repeatedly cycling across all 4 keys hits 100% with zero rebuilds even while pruning every frame.
        for _ in 0..8 {
            for (i, &k) in keys.iter().enumerate() {
                let val = *cache
                    .get_or_try_insert_with(
                        frame,
                        |entry| *entry == k,
                        || Some(k),
                        || {
                            builds += 1;
                            999
                        },
                    )
                    .unwrap();
                assert_eq!(val, (i as u32) + 10);
                cache.prune_stale(frame, MESH_VIEW_BG_MAX_IDLE_FRAMES);
                frame += 1;
            }
        }
        assert_eq!(builds, 4);

        // After switching to a new single key (e.g. toggling a setting / shadow target),
        // unused slots expire once idle > MESH_VIEW_BG_MAX_IDLE_FRAMES.
        for _ in 0..=(MESH_VIEW_BG_MAX_IDLE_FRAMES + 1) {
            let _ = *cache
                .get_or_try_insert_with(
                    frame,
                    |entry| *entry == (9, 9),
                    || Some((9, 9)),
                    || {
                        builds += 1;
                        90
                    },
                )
                .unwrap();
            cache.prune_stale(frame, MESH_VIEW_BG_MAX_IDLE_FRAMES);
            frame += 1;
        }
        assert_eq!(builds, 5);
        assert_eq!(cache.entries.iter().filter(|e| e.is_some()).count(), 1);

        // Clearing drops all cached entries (used on viewport resize / layout change).
        cache.clear();
        assert!(cache.entries.iter().all(Option::is_none));
    }

    #[test]
    fn distinct_resource_handles_never_hit_same_cache_slot() {
        // Models owned Arc-backed wgpu handles stored inside MeshViewBindGroupKey:
        // retaining a clone keeps the old allocation alive while cached so a reallocated
        // resource can never reuse its identity, and exact equality prevents collisions.
        #[derive(Clone)]
        struct FakeHandle(Arc<u8>);
        impl PartialEq for FakeHandle {
            fn eq(&self, other: &Self) -> bool {
                Arc::ptr_eq(&self.0, &other.0)
            }
        }

        let mut cache = SmallLru4::<(u32, FakeHandle, u64), u32>::default();
        let mut builds = 0u32;

        let buf_a = FakeHandle(Arc::new(42));
        let weak_a = Arc::downgrade(&buf_a.0);
        let v1 = *cache
            .get_or_try_insert_with(
                1,
                |(layout, h, off)| *layout == 1 && h == &buf_a && *off == 0,
                || Some((1, buf_a.clone(), 0)),
                || {
                    builds += 1;
                    100
                },
            )
            .unwrap();
        assert_eq!(v1, 100);
        assert_eq!(builds, 1);

        // Caller drops its original buffer and allocates a new buffer with identical contents.
        // Because the cache retains a live clone of `buf_a`, `buf_a` stays alive (address
        // cannot be reused) and `buf_b` is guaranteed to miss and allocate a fresh bind group.
        drop(buf_a);
        assert!(weak_a.upgrade().is_some());
        let buf_b = FakeHandle(Arc::new(42));
        let v2 = *cache
            .get_or_try_insert_with(
                2,
                |(layout, h, off)| *layout == 1 && h == &buf_b && *off == 0,
                || Some((1, buf_b.clone(), 0)),
                || {
                    builds += 1;
                    200
                },
            )
            .unwrap();
        assert_eq!(v2, 200);
        assert_eq!(builds, 2);

        // Same buffer handle with a different offset must also miss.
        let v3 = *cache
            .get_or_try_insert_with(
                3,
                |(layout, h, off)| *layout == 1 && h == &buf_b && *off == 256,
                || Some((1, buf_b.clone(), 256)),
                || {
                    builds += 1;
                    300
                },
            )
            .unwrap();
        assert_eq!(v3, 300);
        assert_eq!(builds, 3);

        // Once stale slots are pruned past MESH_VIEW_BG_MAX_IDLE_FRAMES, the old handle is released.
        cache.prune_stale(1 + MESH_VIEW_BG_MAX_IDLE_FRAMES + 1, MESH_VIEW_BG_MAX_IDLE_FRAMES);
        assert!(weak_a.upgrade().is_none());
    }
}
