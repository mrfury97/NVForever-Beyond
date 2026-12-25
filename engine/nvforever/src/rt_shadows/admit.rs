//! Whether a device may have the RT effects' bindings, asked before anything of them is made
//! (rt_shadows.rs; plan Revision 1, R1.2.2 and R1.2.3) [design]. Every forward pipeline drawn in
//! a view with the bindings shares the view's layout, so the fullest of them pays the binding
//! counts: its fragment stage is counted for storage buffers, acceleration structures and
//! uniforms, and against the combined buffers and structures limit, which the bounce volume's
//! admission (rtgi_volume/admit.rs: textures, samplers, uniforms) does not count.

use bevy::pbr::{MeshLayouts, MeshPipelineViewLayoutKey, MeshPipelineViewLayouts, StandardMaterial};
use bevy::render::render_resource::{AsBindGroup, BindGroupLayoutEntry, BindingType, BufferBindingType, ShaderStages};
use bevy::render::renderer::RenderDevice;
use bevy::render::settings::{WgpuFeatures, WgpuLimits};

/// The fragment stage's bindings that wgpu counts against the buffer and structure limits,
/// binding arrays left out (they count against other limits).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RtCounts {
    pub(crate) storage: u32,
    pub(crate) uniforms: u32,
    pub(crate) structures: u32,
    /// Sampled textures (since slice S1b the view's group holds two more: 60-61).
    pub(crate) textures: u32,
}

impl RtCounts {
    pub(crate) fn of<'a>(entries: impl IntoIterator<Item = &'a BindGroupLayoutEntry>) -> RtCounts {
        let mut out = RtCounts::default();
        for e in entries.into_iter().filter(|e| e.count.is_none() && e.visibility.contains(ShaderStages::FRAGMENT)) {
            match e.ty {
                BindingType::Buffer { ty: BufferBindingType::Uniform, .. } => out.uniforms += 1,
                BindingType::Buffer { ty: BufferBindingType::Storage { .. }, .. } => out.storage += 1,
                BindingType::AccelerationStructure { .. } => out.structures += 1,
                BindingType::Texture { .. } => out.textures += 1,
                _ => {}
            }
        }
        out
    }

    pub(crate) fn plus(self, o: RtCounts) -> RtCounts {
        RtCounts { storage: self.storage + o.storage, uniforms: self.uniforms + o.uniforms, structures: self.structures + o.structures, textures: self.textures + o.textures }
    }

    /// What wgpu holds to `max_buffers_and_acceleration_structures_per_shader_stage`.
    pub(crate) fn combined(self) -> u32 {
        self.storage + self.uniforms + self.structures
    }
}

/// Of several layouts that are alternatives (one of them in a pipeline), the one with the most
/// buffers and structures together: a layout that exists, never a sum of maxima of each kind.
pub(crate) fn fullest(layouts: impl IntoIterator<Item = RtCounts>) -> RtCounts {
    layouts.into_iter().max_by_key(|c| (c.combined(), c.storage, c.uniforms)).unwrap_or_default()
}

/// Why the RT effects are off for a view: what the reason line says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The device was made without `EXPERIMENTAL_RAY_QUERY`.
    NoRayQueries,
    /// A limit is short (the text says which).
    Limit(String),
    /// The room was refused (the bounce light's live updates took none for the visit).
    Room(String),
    /// The bounce light's known-crash rule (#8069, rtgi_volume/admit.rs `driver_rule`): the effects
    /// trace the room the bounce light keeps, which it never keeps on such an adapter, so nothing
    /// of theirs is made there either.
    KnownCrash,
}

impl Refusal {
    pub(crate) fn text(&self) -> String {
        match self {
            Refusal::NoRayQueries => "the device has no ray queries".into(),
            Refusal::Limit(why) => format!("a limit is short: {why}"),
            Refusal::Room(why) => format!("the room was refused: {why}"),
            Refusal::KnownCrash => crate::rtgi_volume::KNOWN_CRASH_WHY.into(),
        }
    }
}

/// The device's answer, from its features and limits and each pipeline that can be drawn in a view
/// with the RT bindings (`pipelines`: a material's name and its fragment stage with the view's and
/// the mesh's groups, [`fragment_totals`]); each must fit, and the fullest is given back for the
/// line. The effects' compute pass is held to the bounce kernel's limits
/// (`nvf_rtgi_live::supported`, asked by the caller with the device).
pub(crate) fn admit(features: WgpuFeatures, limits: &WgpuLimits, pipelines: &[(&'static str, RtCounts)]) -> Result<RtCounts, Refusal> {
    if !features.contains(WgpuFeatures::EXPERIMENTAL_RAY_QUERY) {
        return Err(Refusal::NoRayQueries);
    }
    for (name, fragment) in pipelines {
        fits(limits, *fragment).map_err(|why| Refusal::Limit(format!("{why} ({name})")))?;
    }
    Ok(fullest(pipelines.iter().map(|p| p.1)))
}

/// The view group's highest binding with the RT bindings (58-61, rt_shadows.wesl
/// `nvf_rt_depth_texture`; 56 before they moved there, #6214, #8342).
pub(crate) const HIGHEST_VIEW_BINDING: u32 = 61;

/// Whether one pipeline's fragment stage fits the limits.
fn fits(limits: &WgpuLimits, fragment: RtCounts) -> Result<(), String> {
    let needs = [
        ("acceleration structures in the fragment stage", fragment.structures, limits.max_acceleration_structures_per_shader_stage),
        ("storage buffers in the fragment stage", fragment.storage, limits.max_storage_buffers_per_shader_stage),
        ("uniform buffers in the fragment stage", fragment.uniforms, limits.max_uniform_buffers_per_shader_stage),
        ("buffers and acceleration structures in the fragment stage", fragment.combined(), limits.max_buffers_and_acceleration_structures_per_shader_stage),
        ("sampled textures in the fragment stage", fragment.textures, limits.max_sampled_textures_per_shader_stage),
        ("bindings of a group (as a binding's number)", HIGHEST_VIEW_BINDING, limits.max_bindings_per_bind_group.saturating_sub(1)),
    ];
    match needs.iter().find(|(_, has, most)| has > most) {
        Some((what, has, most)) => Err(format!("{has} {what}, the device allows {most}")),
        None => Ok(()),
    }
}

/// The fullest view key with the RT bindings: the bounce volume's (rtgi_volume/admit.rs
/// `view_key`, which the room's visit has) with them.
pub(crate) fn view_key() -> MeshPipelineViewLayoutKey {
    crate::rtgi_volume::admit_view_key() | MeshPipelineViewLayoutKey::NVF_RT_EFFECTS
}

/// The mesh group's fragment stage on this device: the fullest of bevy_pbr's own mesh layouts as
/// it made them ([`fullest`]). The skin's, morph targets' and their descriptors' buffers are seen
/// by the vertex stage alone and are not counted; the mesh's own array is seen by both.
pub(crate) fn mesh_counts(mesh: &MeshLayouts) -> RtCounts {
    let all = [&mesh.model_only, &mesh.lightmapped, &mesh.skinned, &mesh.skinned_motion, &mesh.morphed, &mesh.morphed_motion, &mesh.morphed_skinned, &mesh.morphed_skinned_motion];
    fullest(all.map(|l| RtCounts::of(&l.entries)))
}

/// Each pipeline that can be drawn in a view with the RT bindings, as this device makes its
/// groups: the view's layout under [`view_key`] (bevy_pbr's own), the mesh's ([`mesh_counts`])
/// and one of the world's materials (sun_visibility.rs `world_material_counts`' list), named.
pub(crate) fn fragment_totals(device: &RenderDevice, layouts: &MeshPipelineViewLayouts, mesh: &MeshLayouts) -> Vec<(&'static str, RtCounts)> {
    let view = layouts.get_view_layout(view_key());
    let base = RtCounts::of(view.main_layout.entries.iter().chain(view.binding_array_layout.entries.iter())).plus(mesh_counts(mesh));
    fn of<M: AsBindGroup>(device: &RenderDevice) -> RtCounts {
        let bindless = bevy::render::material_bind_groups::material_uses_bindless_resources::<M>(device);
        RtCounts::of(&M::bind_group_layout_entries(device, !bindless))
    }
    [
        ("terrain", of::<crate::terrain::TerrainMaterial>(device)),
        ("NIF", of::<nvf_assets::nif_material::NifMaterial>(device)),
        ("NIF terrain blend", of::<nvf_assets::nif_surface_blend::NifBlendMaterial>(device)),
        ("standard", of::<StandardMaterial>(device)),
        ("sky", of::<crate::sky::SkyMaterial>(device)),
        ("grass", of::<crate::grass::GrassMaterial>(device)),
        ("leaves", of::<crate::tree::LeafMaterial>(device)),
        ("bark", of::<crate::tree::BarkMaterial>(device)),
        ("billboards", of::<crate::tree::BillboardMaterial>(device)),
        ("water", of::<crate::water::WaterMaterial>(device)),
        ("cloud volume", of::<crate::volumetric_clouds::CloudVolumeMaterial>(device)),
        ("distant glows", of::<crate::distant_lights::GlowMaterial>(device)),
    ]
    .into_iter()
    .map(|(name, m)| (name, base.plus(m)))
    .collect()
}

/// The RT bindings alone (bindings 58-61), as the vendored layout makes them.
#[cfg(test)]
pub(crate) fn rt_bindings() -> RtCounts {
    let entries: Vec<BindGroupLayoutEntry> = bevy::pbr::nvf_rt_effects_layout_entries(MeshPipelineViewLayoutKey::NVF_RT_EFFECTS).into_iter().map(|(b, e)| e.build(b, ShaderStages::FRAGMENT)).collect();
    RtCounts::of(&entries)
}
