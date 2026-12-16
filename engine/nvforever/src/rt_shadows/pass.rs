//! The RT lamp shadows' visibility pass (rt_shadows.rs, slice S1b; docs/design/rt-shadows.md "S1b")
//! [design]: a compute pass of the world view after its depth prepass and before its main pass (where
//! the ambient occlusion's lighting pass is, ssao.rs), at half the main pass's resolution, one hard ray
//! a texel for each slotted lamp that reaches it. Its GPU objects and the pure parts of its uniform
//! here; render.rs schedules it. Made on the device itself, never through Bevy's cache (as the bounce
//! kernel's and the probe's).

use super::choose::K;
use bevy::math::{Mat4, UVec2, Vec3, Vec4};
#[cfg(test)]
use bevy::math::{IVec2, Vec2};

const SHADER: &str = include_str!("pass.wgsl");
/// The end gap: a ray to a lamp ends this many units short of it (at most half its length), so that
/// the lamp's own bulb or shade does not shadow it [design; small: a larger gap let light through
/// walls (plan R1.2.5)].
pub(crate) const END_GAP: u32 = 8;
/// The lift off the surface a unit of view distance (plus half a unit), against acne where the
/// captured triangles and the drawn depth differ [design].
pub(crate) const LIFT: f32 = 0.002;
/// Bytes of the pass's counts: rays, alpha candidates, housings' candidates (and a word to spare).
pub(crate) const COUNTS_BYTES: u64 = 16;
/// Bytes of the pass's uniform (`Pass` of pass.wgsl).
pub(crate) const PARAMS_BYTES: u64 = 64 + 16 * 5 + 16 * 2 * K as u64;
/// Formats of the visibility and the distances (both read unfiltered by the main pass).
pub(crate) const VISIBILITY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub(crate) const DISTANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
pub(crate) const CONTACT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

/// The half-resolution size of a main pass of `main`: each texel two pixels wide, rounded up.
pub(crate) fn half_size(main: UVec2) -> UVec2 {
    (main + UVec2::ONE) / 2
}

/// Contact's extra channel fits in 8 MiB, and nine rays per texel over the
/// 120-frame counter sample fit in u32. The cap applies to each target size.
pub(crate) fn half_contact_at(enabled: bool, size: UVec2) -> bool {
    enabled && u64::from(size.x) * u64::from(size.y) <= 1920 * 1080
}

/// Whether `half` is a main pass of `main` halved, each side rounded up (the line the smoke reads).
pub(crate) fn is_half(half: UVec2, main: UVec2) -> bool {
    (half * 2).cmpge(main).all() && (half * 2).cmple(main + UVec2::ONE).all() && half.cmpgt(UVec2::ZERO).all()
}

/// Texel i of the pass holds the main pass's pixel 2i (centre 2i + 0.5 from the viewport's
/// origin): a fragment at `rel` (its frame coordinates less the origin, pixel centres at .5) lies at
/// (rel - 0.5) / 2 in texels. The first of the four texels the upsample reads, and the fragment's
/// part between it and the next (rt_shadows.wesl `nvf_rt_visibility`, the same arithmetic).
#[cfg(test)]
pub(crate) fn texel_at(rel: Vec2) -> (IVec2, Vec2) {
    let at = (rel - Vec2::splat(0.5)) * 0.5;
    (at.floor().as_ivec2(), at - at.floor())
}

/// Of a texel's two neighbours along an axis, the one whose view distance is nearer its own (the
/// texel's surface across a silhouette): +1 or -1, 0 where neither holds a surface (pass.wgsl
/// `nearer`, the same rule).
#[cfg(test)]
pub(crate) fn nearer_neighbour(dist: f32, minus: Option<f32>, plus: Option<f32>) -> i32 {
    match (minus, plus) {
        (None, None) => 0,
        (None, Some(_)) => 1,
        (Some(_), None) => -1,
        (Some(m), Some(p)) => {
            if (p - dist).abs() < (m - dist).abs() {
                1
            } else {
                -1
            }
        }
    }
}

/// A slotted lamp as the pass takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LampIn {
    pub(crate) at: Vec3,
    pub(crate) range: f32,
    /// A spot light's direction and outer half angle (radians).
    pub(crate) spot: Option<(Vec3, f32)>,
}

/// A slot's two words of the uniform: (position, reach; reach 0 for an empty slot), then (the spot's
/// direction, the cosine of its outer half angle; -2 for a point light).
pub(crate) fn lamp_words(lamp: Option<LampIn>) -> [Vec4; 2] {
    match lamp {
        None => [Vec4::ZERO, Vec4::new(0.0, 0.0, 0.0, -2.0)],
        Some(l) if !(l.range > 0.0 && l.range.is_finite() && l.at.is_finite()) => [Vec4::ZERO, Vec4::new(0.0, 0.0, 0.0, -2.0)],
        Some(l) => {
            let cone = match l.spot {
                Some((dir, outer)) if dir.length_squared() > 0.0 => dir.normalize().extend(outer.cos()),
                _ => Vec4::new(0.0, 0.0, 0.0, -2.0),
            };
            [l.at.extend(l.range), cone]
        }
    }
}

/// The view as the pass takes it: `clip_from_view` the prepass's own, jittered as Bevy jitters it
/// (render.rs `prepass_projection`), and the main pass's viewport origin in the depth texture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewIn {
    pub(crate) world_from_view: Mat4,
    pub(crate) clip_from_view: Mat4,
    pub(crate) origin: UVec2,
}

/// The room's counts the pass takes: the opaque geometry's triangles, and where the textures and the
/// vertex colours begin in its data (nvf_rtgi_live `RoomView::starts`); the shadow rays' instance mask
/// (effects.rs `SHADOW_MASK` in the effects' own structure, `ROOM_MASK` in the bounce light's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RoomIn {
    pub(crate) opaque: u32,
    pub(crate) textures_at: u32,
    pub(crate) colors_at: u32,
    pub(crate) mask: u32,
}

/// The pass's uniform, as pass.wgsl `Pass` lays it out, in 32-bit words.
pub(crate) fn params_words(view: ViewIn, half: UVec2, main: UVec2, room: RoomIn, lamps: &[Option<LampIn>; K]) -> Vec<u32> {
    let world_from_clip = view.world_from_view * view.clip_from_view.inverse();
    let view_from_world = view.world_from_view.inverse();
    let row_z = Vec4::new(view_from_world.x_axis.z, view_from_world.y_axis.z, view_from_world.z_axis.z, view_from_world.w_axis.z);
    let eye = view.world_from_view.w_axis.truncate();
    let mut f: Vec<f32> = world_from_clip.to_cols_array().to_vec();
    f.extend(row_z.to_array());
    f.extend(eye.extend(LIFT).to_array());
    let mut words: Vec<u32> = f.iter().map(|x| x.to_bits()).collect();
    words.extend([half.x, half.y, main.x, main.y]);
    words.extend([view.origin.x, view.origin.y, room.mask, 0]);
    words.extend([room.opaque, room.textures_at, room.colors_at, END_GAP]);
    for lamp in lamps {
        for w in lamp_words(*lamp) {
            words.extend(w.to_array().map(f32::to_bits));
        }
    }
    words
}

/// The pass's pipeline and group layout of one kind of prepass depth (single or multisampled).
pub(crate) struct PassPipeline {
    pub(crate) layout: wgpu::BindGroupLayout,
    pub(crate) pipeline: wgpu::ComputePipeline,
}

/// The comment lines around pass.wgsl's lamp block, and the block's slot line [design]: the block is
/// held once (slot 0's) and written once per slot by [`lamp_slots`], with no loop around it. Why
/// (pass.wgsl says more): [observed] on a Radeon 780M, AMD's own Vulkan driver crashed in every form
/// of the lamp loop tried, and the same lines written once a slot ran (a diagnostic variant 18 of 18,
/// then this text 14 of 14 on driver 26.11.2); [hypothesis] its compiler fails on something in the lamp loop's
/// shape, which part not known.
pub(crate) const SLOTS_BEGIN: &str = "// LAMP_SLOTS_BEGIN";
pub(crate) const SLOTS_END: &str = "// LAMP_SLOTS_END";
const SLOT_LINE: &str = "let k = 0u;";

/// The start of the line holding byte `at` of `text`.
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// `text` (pass.wgsl) with its lamp block, the lines between [`SLOTS_BEGIN`] and [`SLOTS_END`],
/// written once per slot, each with its slot's `let k = <slot>u;`; the marker lines kept. An error
/// where a marker or the block's slot line is not there exactly once: a kernel without its lamps is
/// never made (tests.rs holds the file to it).
fn lamp_slots(text: &str) -> Result<String, String> {
    let once = |what: &str| match text.matches(what).count() {
        1 => text.find(what).ok_or_else(String::new),
        n => Err(format!("pass.wgsl: `{what}` there {n} times, not once")),
    };
    let (begin, end) = (once(SLOTS_BEGIN)?, once(SLOTS_END)?);
    let from = text[begin..].find('\n').map_or(text.len(), |i| begin + i + 1);
    let to = line_start(text, end);
    if from >= to {
        return Err(format!("pass.wgsl: no lamp block between `{SLOTS_BEGIN}` and `{SLOTS_END}`"));
    }
    let block = &text[from..to];
    if block.matches(SLOT_LINE).count() != 1 {
        return Err(format!("pass.wgsl: the lamp block's `{SLOT_LINE}` not there exactly once"));
    }
    let slots: String = (0..K).map(|k| block.replace(SLOT_LINE, &format!("let k = {k}u;"))).collect();
    Ok(format!("{}{slots}{}", &text[..from], &text[to..]))
}

/// The shader's text for a kind of depth: pass.wgsl with its lamp block written once per slot (an
/// error where the block's lines are not found, [`lamp_slots`]).
pub(crate) fn shader_text(multisampled: bool) -> Result<String, String> {
    Ok(lamp_slots(SHADER)?.replace("DEPTH_TEXTURE", if multisampled { "texture_depth_multisampled_2d" } else { "texture_depth_2d" }))
}

/// The optional kernel adds contact in depth G and uses the spare fourth counter.
pub(crate) fn half_shader_text(multisampled: bool) -> Result<String, String> {
    Ok(shader_text(multisampled)?
        .replace("// HALF_CONTACT_FUNCTIONS", include_str!("half_contact.wgsl"))
        .replace("// HALF: ", "")
        .replace("texture_storage_2d<r32float", "texture_storage_2d<rg32float")
        .replace("array<atomic<u32>, 3>", "array<atomic<u32>, 4>")
        .replace("vec4<f32>(dist, 0.0, 0.0, 0.0)", "vec4<f32>(dist, contact, 0.0, 0.0)"))
}

impl PassPipeline {
    pub(crate) fn new(device: &wgpu::Device, multisampled: bool, half_contact: bool) -> Result<PassPipeline, String> {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
        let read = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None };
        let storage = |format| wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format, view_dimension: wgpu::TextureViewDimension::D2 };
        let entries = [
            entry(0, wgpu::BindingType::AccelerationStructure { vertex_return: false }),
            entry(1, read),
            entry(2, read),
            entry(3, read),
            entry(4, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(PARAMS_BYTES) }),
            entry(5, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled }),
            entry(6, storage(VISIBILITY_FORMAT)),
            entry(7, storage(if half_contact { CONTACT_FORMAT } else { DISTANCE_FORMAT })),
            entry(8, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(COUNTS_BYTES) }),
            entry(9, read),
            entry(10, read),
        ];
        let text = if half_contact { half_shader_text(multisampled)? } else { shader_text(multisampled)? };
        nvf_rtgi_live::scoped(device, "the RT shadows' pass", || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("rt_shadows_pass"), source: wgpu::ShaderSource::Wgsl(text.into()) });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("rt_shadows_pass"), entries: &entries });
            let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("rt_shadows_pass"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("rt_shadows_pass"), layout: Some(&whole), module: &module, entry_point: Some("visibility_pass"), compilation_options: Default::default(), cache: None });
            PassPipeline { layout, pipeline }
        })
    }
}

/// The pass's two textures at a size, with the views the main pass binds (60, 61).
pub(crate) struct Targets {
    pub(crate) size: UVec2,
    pub(crate) half_contact: bool,
    pub(crate) visibility: bevy::render::render_resource::Texture,
    pub(crate) visibility_view: bevy::render::render_resource::TextureView,
    /// Held with its view (the view alone is bound).
    pub(crate) _distances: bevy::render::render_resource::Texture,
    pub(crate) distances_view: bevy::render::render_resource::TextureView,
}

impl Targets {
    /// `storage`: the pass writes them (else the 1x1 stand-ins of the arms that trace nothing,
    /// written once: lit, no distance).
    pub(crate) fn new(device: &bevy::render::renderer::RenderDevice, size: UVec2, storage: bool, half_contact: bool) -> Targets {
        let usage = if storage {
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT
        } else {
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST
        };
        let make = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size.x.max(1), height: size.y.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let visibility = make("rt_shadows_visibility", VISIBILITY_FORMAT);
        let distances = make("rt_shadows_distances", if half_contact { CONTACT_FORMAT } else { DISTANCE_FORMAT });
        let visibility_view = visibility.create_view(&wgpu::TextureViewDescriptor::default());
        let distances_view = distances.create_view(&wgpu::TextureViewDescriptor::default());
        Targets { size, half_contact, visibility, visibility_view, _distances: distances, distances_view }
    }
}
