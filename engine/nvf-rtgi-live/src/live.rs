//! The scene on a device, the kernel's pipelines, and the points of a room solved with both, batch by batch; what they
//! wrote, read back.

use crate::accel::{live_writes, scoped, supported, Accel};
use crate::entry::{Cause, Refusal};
use crate::tables::{PackedLight, Points, Tables, PLACE};
use nvf_rtgi::{Cancel, Failed, LightState, Moments, Probe, V3};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const WGSL: &str = include_str!("kernel.wgsl");
/// Rays of one dispatch at most, shadow rays not counted: a driver that is kept waiting longer gives the device up.
pub const MOST_RAYS_A_DISPATCH: u32 = 1 << 18;
/// Rays of one dispatch at most if each of a point's met a surface where most lamps reach, and all of them had a shadow
/// ray.
const MOST_WITH_SHADOWS: u32 = 1 << 24;
/// Words of the shader's `Params`, bytes of a batch's (a uniform's offset is a multiple of at most 256).
const PARAMS: usize = 16;
pub(crate) const SLOT: u64 = 256;
/// Bytes of a point's moments and counts, of its hits and backs, of a meeting and of a ray's answer.
const MOMENTS: u64 = 64;
const REACH: u64 = 8;
const MEETING: u64 = 32;
const ANSWER: u64 = 80;
/// Bytes after the corners' last, zero: the highest vertex wgpu gives a geometry of the structure is its corners' count,
/// one past its last [documented: wgpu-hal 30.0.1 `vulkan/command.rs` `build_acceleration_structures`,
/// `max_vertex(vertex_count)`], and every address from a geometry's first corner to that vertex's end is to be within
/// the vertex buffer [documented: Vulkan spec, `vkCmdBuildAccelerationStructuresKHR`, the `maxVertex` valid usage]; the
/// alpha-tested geometry's last corner is the buffer's last (#7974).
pub const SPARE_CORNER: u64 = 12;
/// Bytes of a point's word of [`Target::Texture`]: whether it was not written.
const SKIPPED: u64 = 4;

/// What a solve writes, to a buffer ([`Live::out`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Each point's moments and counts ([`probes_of`]).
    Moments,
    /// Each point's hits and backs ([`reach_of`]): whether it is valid, as [`Probe::valid`] has it. Nothing is lit and
    /// the light is not read.
    Reach,
    /// What each single ray met and brought ([`answers_of`]): for looking into differences.
    Replay,
    /// The solver's triangle test, point i against primitive i along direction i % rays ([`meetings_of`]).
    Meetings,
    /// Each point's four texels of the volume's texture, as nvf-rtgi packs them ([`Live::texture`]), and a word of
    /// whether it was not written ([`skipped_of`]).
    Texture,
    /// A test aid for [`Target::Texture`]'s guard, nothing gathered: each point's word of [`Live::out`], written
    /// before, is the bits of one of its sums (C0 to Cz's red, green and blue by its number mod 12; the others
    /// 0.25), and is then whether it was not written. One invocation a point.
    Guard,
}

impl Target {
    /// Whether it writes the volume's texture.
    fn writes(self) -> bool {
        matches!(self, Target::Texture | Target::Guard)
    }
}

impl Target {
    fn entry(self) -> &'static str {
        match self {
            Target::Moments => "solve",
            Target::Reach => "reach",
            Target::Replay => "replay",
            Target::Meetings => "meetings",
            Target::Texture => "solve_texture",
            Target::Guard => "guard",
        }
    }
}

/// The pipeline for a target. It is made on the device itself, by no cache and no list of pipelines.
pub struct Kernel {
    target: Target,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl Kernel {
    pub fn new(device: &wgpu::Device, target: Target) -> Result<Kernel, String> {
        Kernel::cached(device, target, None)
    }

    /// [`Kernel::new`] made through a pipeline cache of the caller's (the renderer's driver cache, which it keeps on
    /// disk): the driver's compile of the pipeline, a second or more on a cold driver [observed 2026-11-26 and
    /// 2026-11-28: 1.2-2.6 s a start], is then answered from it on a later start whatever the driver's own disk cache
    /// does. The same pipeline either way; `None` is [`Kernel::new`].
    pub fn cached(device: &wgpu::Device, target: Target, cache: Option<&wgpu::PipelineCache>) -> Result<Kernel, String> {
        supported(device)?;
        let buffer = |ty, size| wgpu::BindingType::Buffer { ty, has_dynamic_offset: size > 0, min_binding_size: wgpu::BufferSize::new(size) };
        let storage = |read_only| buffer(wgpu::BufferBindingType::Storage { read_only }, 0);
        let mut bindings: Vec<(u32, wgpu::BindingType)> = vec![(0, wgpu::BindingType::AccelerationStructure { vertex_return: false })];
        bindings.extend((1..7).map(|b| (b, storage(true))));
        bindings.push((7, buffer(wgpu::BufferBindingType::Uniform, 4 * PARAMS as u64)));
        bindings.push((8, storage(false)));
        if target.writes() {
            // The format's features are the adapter's (`live_writes`); the device's limits are checked here too.
            let format = wgpu::TextureFormatFeatures { allowed_usages: wgpu::TextureUsages::STORAGE_BINDING, flags: wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY };
            live_writes(format, &device.limits())?;
            bindings.push((9, wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba16Float, view_dimension: wgpu::TextureViewDimension::D3 }));
        }
        let entries: Vec<_> = bindings.into_iter().map(|(binding, ty)| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None }).collect();
        let entry = target.entry();
        scoped(device, "the kernel", || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("rtgi_live"), source: wgpu::ShaderSource::Wgsl(WGSL.into()) });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("rtgi_live"), entries: &entries });
            let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("rtgi_live"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: Some(&whole), module: &module, entry_point: Some(entry), compilation_options: Default::default(), cache });
            Kernel { target, layout, pipeline }
        })
    }

    pub fn target(&self) -> Target {
        self.target
    }
}

/// A buffer of these words; never empty, which could not be bound.
fn held<T: bytemuck::NoUninit>(device: &wgpu::Device, label: &str, of: &[T], usage: wgpu::BufferUsages) -> Result<wgpu::Buffer, String> {
    let contents: &[u8] = if of.is_empty() { &[0; 16] } else { bytemuck::cast_slice(of) };
    held_parts(device, label, contents, 0, &[], usage)
}

/// The mapped allocation is zero-initialized, including spare window source lanes.
fn held_parts(device: &wgpu::Device, label: &str, head: &[u8], gap: usize, tail: &[u8], usage: wgpu::BufferUsages) -> Result<wgpu::Buffer, String> {
    let size = ((head.len() + gap + tail.len()) as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: true });
    // A refused allocation can leave an invalid buffer inside the error scope. Let the scope
    // report the driver error even when the initial mapping is unavailable.
    {
        let mut mapped = buffer.get_mapped_range_mut(..).map_err(|e| format!("{label}: {e}"))?;
        mapped.slice(..head.len()).copy_from_slice(head);
        if !tail.is_empty() {
            mapped.slice(head.len() + gap..head.len() + gap + tail.len()).copy_from_slice(tail);
        }
    }
    buffer.unmap();
    Ok(buffer)
}

/// The existing area-source rows, packed for a single queue write between exterior sweeps.
/// Unoccupied rows have zero area, so the gather casts no visibility ray for them.
#[derive(Debug)]
pub struct WindowEmission([[u32; 11]; nvf_rtgi::MAX_EMISSION_SAMPLES]);

impl WindowEmission {
    pub fn pack(samples: &[nvf_rtgi::EmissionSample]) -> Result<Self, String> {
        let mut packed = Self([[0; 11]; nvf_rtgi::MAX_EMISSION_SAMPLES]);
        if samples.len() > packed.0.len() {
            return Err("too many window emission samples".into());
        }
        for (s, row) in samples.iter().zip(&mut packed.0) {
            if !Tables::supports_position(s.position) || !(0.999..1.001).contains(&s.normal.length())
                || !s.area.is_finite() || s.area <= 0.0 || !s.radiance.0.iter().all(|c| (0.0..=1.0).contains(c)) {
                return Err("invalid window emission sample".into());
            }
            row[..3].copy_from_slice(&s.position.0.map(f32::to_bits));
            row[3] = s.area.to_bits();
            row[4..7].copy_from_slice(&s.normal.0.map(f32::to_bits));
            row[7] = u32::from(s.two_sided);
            row[8..].copy_from_slice(&s.radiance.0.map(f32::to_bits));
        }
        Ok(packed)
    }

    pub fn spare_bytes(tables: &Tables) -> u64 {
        (nvf_rtgi::MAX_EMISSION_SAMPLES as u64 - u64::from(tables.emission_samples)) * size_of::<[u32; 11]>() as u64
    }
}

/// A scene on a device.
pub struct Room {
    accel: Accel,
    corners: wgpu::Buffer,
    faces: wgpu::Buffer,
    data: wgpu::Buffer,
    texels: wgpu::Buffer,
    opaque: u32,
    at: [u32; 4],
    rays: u32,
    emission_samples: u32,
    window_emission_at: Option<u64>,
    triangles: u32,
}

impl Room {
    /// The buffers are uploaded with the next submit; the structures have to be built ([`Room::record_build`]) before
    /// anything is encoded with them.
    pub fn new(device: &wgpu::Device, tables: &Tables) -> Result<Room, String> {
        Self::upload(device, tables, false)
    }

    /// An outdoor scene whose sample rows can be replaced independently of ray geometry.
    pub fn window(device: &wgpu::Device, tables: &Tables) -> Result<Room, String> {
        Self::upload(device, tables, true)
    }

    pub fn write_window_emission(&self, queue: &wgpu::Queue, emission: &WindowEmission) -> Result<(), String> {
        let offset = self.window_emission_at.ok_or("scene has no writable emission rows")?;
        queue.write_buffer(&self.data, offset, bytemuck::cast_slice(&emission.0));
        Ok(())
    }

    fn upload(device: &wgpu::Device, tables: &Tables, window: bool) -> Result<Room, String> {
        if window {
            let limits = device.limits();
            let bytes = size_of_val(tables.data()) as u64 + WindowEmission::spare_bytes(tables);
            if bytes > limits.max_buffer_size.min(limits.max_storage_buffer_binding_size) {
                return Err(format!("window data with source rows needs {bytes} bytes"));
            }
        }
        let accel = Accel::new(device, tables)?;
        let storage = wgpu::BufferUsages::STORAGE;
        scoped(device, "the scene's tables", || Ok(Room {
            // One spare corner after the last (#7974): wgpu gives each geometry's highest vertex as its count, one past
            // its last corner, and Vulkan holds every address up to it within the buffer.
            corners: held_parts(device, "rtgi_live_corners", bytemuck::cast_slice(tables.corners()), SPARE_CORNER as usize, &[], storage | wgpu::BufferUsages::BLAS_INPUT)?,
            faces: held(device, "rtgi_live_faces", tables.faces(), storage)?,
            data: if window {
                let (head, tail) = tables.data().split_at(tables.data().len() - 256);
                held_parts(device, "rtgi_live_data", bytemuck::cast_slice(head), WindowEmission::spare_bytes(tables) as usize,
                    bytemuck::cast_slice(tail), storage | wgpu::BufferUsages::COPY_DST)?
            } else {
                held(device, "rtgi_live_data", tables.data(), storage)?
            },
            texels: held(device, "rtgi_live_texels", tables.texels(), storage)?,
            opaque: tables.opaque(),
            at: tables.starts(),
            rays: tables.rays(),
            emission_samples: if window { nvf_rtgi::MAX_EMISSION_SAMPLES as u32 } else { tables.emission_samples },
            window_emission_at: window.then(|| 4 * (u64::from(tables.starts()[3]) + crate::tables::DIRECTION as u64 * u64::from(tables.rays()))),
            triangles: tables.triangles(),
            accel,
        }))?
    }

    /// The gather traces at most one additional visibility segment per emission sample.
    pub(crate) fn batch(&self, config: &Config, target: Target, lamps: u32, groups: u32) -> u32 {
        let samples = if config.emission_gain > 0.0 && matches!(target, Target::Moments | Target::Texture) { self.emission_samples } else { 0 };
        batch_size(config.points, self.rays, lamps, samples, groups)
    }

    /// Records the structures' builds. What is wrong with them shows where the encoder is finished and submitted:
    /// within [`scoped`] it comes back as text.
    pub fn record_build(&self, encoder: &mut wgpu::CommandEncoder) {
        self.accel.record(encoder, &self.corners);
    }

    /// [`Room::record_build`] in a submit of its own.
    pub fn build(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String> {
        scoped(device, "building the structures", || {
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_live_build") });
            self.record_build(&mut encoder);
            queue.submit([encoder.finish()]);
        })
    }

    /// Of its buffers, without the structures.
    pub fn bytes(&self) -> u64 {
        [&self.corners, &self.faces, &self.data, &self.texels].iter().map(|b| b.size()).sum()
    }

    /// The scene's driver objects, read-only, for passes of the renderer's own that trace it (the
    /// RT lamp shadows, docs/design/rt-shadows.md): they bind them; nothing here is written or
    /// rebuilt through it. The structures are built before a room leaves the entry ([`Kept`]).
    ///
    /// [`Kept`]: crate::Kept
    pub fn view(&self) -> RoomView<'_> {
        RoomView {
            tlas: &self.accel.tlas,
            corners: &self.corners,
            faces: &self.faces,
            data: &self.data,
            texels: &self.texels,
            opaque: self.opaque,
            triangles: self.triangles,
            starts: self.at,
        }
    }
}

/// A [`Room`] as passes outside this crate read it ([`Room::view`]): its top level structure (one
/// instance of all its triangles, mask 0xff, the alpha-tested triangles a geometry of their own
/// after the opaque ones), the kernel's four tables as tables.rs packs them, and their counts.
#[derive(Clone, Copy)]
pub struct RoomView<'a> {
    /// Shared: a view bind group may hold it a frame after the room is given up.
    pub tlas: &'a Arc<wgpu::Tlas>,
    pub corners: &'a wgpu::Buffer,
    pub faces: &'a wgpu::Buffer,
    pub data: &'a wgpu::Buffer,
    pub texels: &'a wgpu::Buffer,
    /// Triangles of the opaque geometry, which come first.
    pub opaque: u32,
    pub triangles: u32,
    /// Where the textures, colours, the sRGB table and the directions begin in `data` (tables.rs).
    pub starts: [u32; 4],
}

/// What is asked of the solves of a room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// Of a batch; fewer where the rays would be more than [`MOST_RAYS_A_DISPATCH`].
    pub points: u32,
    /// As [`nvf_rtgi::GatherConfig::emission`]: 0..=1.
    pub emission: f32,
    /// Gain on explicit material emission, 0..=4.
    pub emission_gain: f32,
    /// Where the structure's queries start: of a ray in units of its direction, of a shadow ray of its segment. The
    /// solver's is an open 0 for a ray, which the least positive numbers are: a triangle at a computed 0 is not met
    /// whether the driver takes the near end as open or not. A shadow ray from a hit, a lamp's or the window's sun
    /// ray, starts at the further of this and the number above half the lift of its start over its length, the
    /// solver's open start there (trace.rs `sees`, `sees_towards`, #7336). Above the least numbers it is for looking
    /// into differences, and it is the
    /// structure's alone: the solver's own test, which decides a point's listed triangles and those in the place of
    /// the structure's nearest, meets above 0 whatever it is, as on the CPU.
    pub near: f32,
    /// The exterior window's points ([design], #3009; [`Points::window`]): [`Target::Texture`] then writes each point's
    /// sky moments, m S0 and m S_up, into the alphas of slabs 2 and 3, and decides each point's m itself: 0 (all four
    /// texels written as 0) where more than a quarter of what its rays met shows its back or a half float cannot hold
    /// it ([`skipped_of`], [`inside_of`]), else 1, a point that meets nothing too. S0 = misses / rays, S_up =
    /// 2 sum(miss d.y) / rays with d.y the ray's world up part (kernel.wgsl `sky_of`; nvf-rtgi's [`nvf_rtgi::sky`]).
    /// On, every kernel that lights also bounces the sun: at each lit surface a shadow ray towards each directional
    /// that faces it, and those in sight join the lamps' side of the difference, taken against the ambient alone
    /// (nvf-rtgi's [`nvf_rtgi::window_gathered`] is the reference); of the physical source the directionals in sight
    /// in the place of all of them. Off, every kernel writes what it did before, bit for bit.
    pub window: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config { points: 512, emission: 0.25, emission_gain: nvf_rtgi::GatherConfig::DEFAULT_EMISSION_GAIN, near: 1e-30, window: false }
    }
}

/// The most shadow rays of one hit in `light`: the lamps of its cell, and in the window ([`Config::window`]) one towards
/// each directional (kernel.wgsl, the window's sun).
fn shadowing(light: &PackedLight, config: &Config) -> u32 {
    light.most_lamps().saturating_add(if config.window { light.directionals() } else { 0 })
}

/// How many points a batch has, of `asked` points with `rays` each, where no hit is in the reach of more lamps than
/// `lamps`.
fn batch_size(asked: u32, rays: u32, lamps: u32, samples: u32, most_groups: u32) -> u32 {
    let shadowed = MOST_WITH_SHADOWS / rays.max(1).saturating_mul(lamps.saturating_add(1)).saturating_add(samples);
    asked.min(MOST_RAYS_A_DISPATCH / rays.max(1)).min(shadowed).min(most_groups).max(1)
}

/// What another light asks of a [`Live`] ([`Live::update_light`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relight {
    /// Written into the light's buffer; the batches are as they were.
    Written,
    /// Batches of `batch` points, and new buffers of `bytes` in all (the light's and the batches'): admitted first,
    /// then made by [`Live::rebind`]. Nothing was written.
    Rebind { batch: u32, bytes: u64 },
}

/// Of a light of `light` bytes in batches of `batch` points, with `held` bytes for the light and batches of `now`:
/// a light that needs another batch size, or does not fit, is rebound.
fn relight(now: u32, held: u64, batch: u32, light: u64, count: u32) -> Relight {
    if batch == now && light <= held {
        Relight::Written
    } else {
        Relight::Rebind { batch, bytes: roomy(light) + SLOT * u64::from(count.div_ceil(batch)) }
    }
}

/// A light's buffer, with room for half as many words again: a lamp that comes or moves does not make one a frame.
fn roomy(bytes: u64) -> u64 {
    (bytes + bytes / 2).next_multiple_of(4)
}

/// Whether an order takes each of `count` points once.
fn an_order(order: &[u32], count: u32) -> Result<(), String> {
    let mut met = vec![false; count as usize];
    let once = order.iter().all(|i| met.get_mut(*i as usize).is_some_and(|m| !std::mem::replace(m, true)));
    if once && order.len() == met.len() {
        Ok(())
    } else {
        Err(format!("an order of {} points that is not one of {count}", order.len()))
    }
}

/// The points of a room, the light, and where the light around them goes.
pub struct Live {
    kernel: Arc<Kernel>,
    room: Arc<Room>,
    places: wgpu::Buffer,
    params: wgpu::Buffer,
    lights: wgpu::Buffer,
    out: wgpu::Buffer,
    /// The volume's texture, of [`Target::Texture`].
    atlas: Option<wgpu::TextureView>,
    /// The most lamps of a cell of the light in the light's buffer.
    lamps: u32,
    bind: wgpu::BindGroup,
    count: u32,
    batch: u32,
    config: Config,
    /// The device's workgroups of a dispatch.
    groups: u32,
    slab_step: u32,
    /// Whether the light in the light's buffer is the physical source's ([`PackedLight::physical`]): the batches'
    /// uniforms say so (`physical`).
    physical: bool,
}

impl Live {
    pub fn new(device: &wgpu::Device, kernel: Arc<Kernel>, room: Arc<Room>, points: &Points, light: &LightState, config: &Config) -> Result<Live, String> {
        Live::packed(device, kernel, room, points, &PackedLight::of(light)?, config)
    }

    /// [`Live::new`] with light that was packed elsewhere.
    pub fn packed(device: &wgpu::Device, kernel: Arc<Kernel>, room: Arc<Room>, points: &Points, light: &PackedLight, config: &Config) -> Result<Live, String> {
        Self::packed_gated(device, kernel, room, points, light, config, None, &|| ())
    }

    /// Of [`Target::Texture`] (or [`Target::Guard`]): the batches write their points' texels into `atlas`, the
    /// volume's texture that the points were laid out for ([`Points::layout`]): 3D, rgba16float, one mip level, with
    /// storage binding. Only those texels are written; the shell and the points that are not reached stay as they are.
    pub fn texture(device: &wgpu::Device, kernel: Arc<Kernel>, room: Arc<Room>, points: &Points, light: &PackedLight, config: &Config, atlas: &wgpu::TextureView) -> Result<Live, String> {
        Self::packed_gated(device, kernel, room, points, light, config, Some(atlas), &|| ())
    }

    /// [`Live::texture`] off the thread that owns the device: `gate` is taken around each driver call (it returns a
    /// read guard, as [`WgpuWaves::with_gate`](crate::WgpuWaves::with_gate)'s); the points' words are made outside it.
    #[allow(clippy::too_many_arguments)]
    pub fn texture_gated<G>(device: &wgpu::Device, kernel: Arc<Kernel>, room: Arc<Room>, points: &Points, light: &PackedLight, config: &Config, atlas: &wgpu::TextureView, gate: &impl Fn() -> G) -> Result<Live, String> {
        Self::packed_gated(device, kernel, room, points, light, config, Some(atlas), gate)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn packed_gated<G>(device: &wgpu::Device, kernel: Arc<Kernel>, room: Arc<Room>, points: &Points, light: &PackedLight, config: &Config, atlas: Option<&wgpu::TextureView>, gate: &impl Fn() -> G) -> Result<Live, String> {
        let limits = { let _guard = gate(); device.limits() };
        let Config { emission, near, .. } = *config;
        // The CPU reference admits the same ranges for the two material contributions.
        if !((0.0..=1.0).contains(&emission) && nvf_rtgi::GatherConfig::EMISSION_GAINS.contains(&config.emission_gain) && near > 0.0 && near < 1.0) {
            return Err(format!("{config:?}"));
        }
        let (slab_step, size) = points.layout();
        if kernel.target.writes() != atlas.is_some() {
            return Err("a texture for a kernel that writes none, or none for one that does".into());
        }
        if let Some(view) = atlas {
            let t = view.texture();
            let has = [t.width(), t.height(), t.depth_or_array_layers()];
            // One level: a view of another would be written at the first one's places.
            let fit = t.dimension() == wgpu::TextureDimension::D3 && t.format() == wgpu::TextureFormat::Rgba16Float && t.usage().contains(wgpu::TextureUsages::STORAGE_BINDING) && t.mip_level_count() == 1;
            if slab_step == 0 || has != size || !fit {
                return Err(format!("a texture of {has:?} ({:?}, {:?}) for points of one of {size:?}", t.format(), t.usage()));
            }
        }
        let count = u32::try_from(points.positions().len()).map_err(|_| "too many points")?;
        let places = points.words()?;
        let lights = light.words();
        let groups = limits.max_compute_workgroups_per_dimension;
        let batch = room.batch(config, kernel.target, shadowing(light, config), groups);
        let batches = count.div_ceil(batch);
        let out_bytes = match kernel.target {
            Target::Moments => u64::from(count) * MOMENTS,
            Target::Reach => u64::from(count) * REACH,
            Target::Replay => u64::from(count) * u64::from(room.rays) * ANSWER,
            Target::Meetings if count > room.triangles => return Err(format!("{count} points for {} triangles", room.triangles)),
            Target::Meetings => u64::from(count) * MEETING,
            Target::Texture | Target::Guard => u64::from(count) * SKIPPED,
        };
        let most = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
        for (what, bytes) in [("points", 4 * places.len() as u64), ("what is written", out_bytes), ("lights", 4 * lights.len() as u64), ("batches", SLOT * u64::from(batches))] {
            if bytes > most {
                return Err(format!("oversized: {bytes} bytes of {what}, the device allows {most}"));
            }
        }
        let params = slots(&room, count, batch, slab_step, config, light.physical());
        let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let _guard = gate();
        let (places, params, lights, out, bind) = scoped(device, "a room's points", || {
            let places = held(device, "rtgi_live_points", &places, usage)?;
            let params = held(device, "rtgi_live_params", &params, wgpu::BufferUsages::UNIFORM)?;
            let lights = held(device, "rtgi_live_lights", lights, usage)?;
            let out = device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_live_out"), size: out_bytes, usage: usage | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
            let bind = bound(device, &kernel, &room, [&places, &params, &lights, &out], atlas);
            Ok::<_, String>((places, params, lights, out, bind))
        })??;
        Ok(Live { kernel, room, places, params, lights, out, atlas: atlas.cloned(), lamps: shadowing(light, config), bind, count, batch, config: *config, groups, slab_step, physical: light.physical() })
    }

    /// Bytes of the buffers [`Live::texture`] (or [`Live::packed`]) makes beside the room, to be admitted before they
    /// are made: the points and their lists, the light, a slot a batch, and what is written; and of those, the bytes
    /// written through mapped staging, held until the first submit after them is done.
    pub fn estimate(room: &Room, points: &Points, light: &PackedLight, config: &Config, most_groups: u32, target: Target) -> [u64; 2] {
        let count = points.positions().len() as u64;
        let batch = room.batch(config, target, shadowing(light, config), most_groups);
        let out = match target {
            Target::Moments => MOMENTS,
            Target::Reach => REACH,
            Target::Replay => u64::from(room.rays) * ANSWER,
            Target::Meetings => MEETING,
            Target::Texture | Target::Guard => SKIPPED,
        };
        let staged = points.bytes() + light.bytes() + SLOT * count.div_ceil(u64::from(batch));
        [staged + count * out, staged]
    }

    /// Another light for the batches encoded from now on: a round has one, so call it between rounds, once every
    /// batch of the last one is submitted. Written where the batches stay as they are and it fits the light's
    /// buffer; else nothing is, and the sizes to admit come back for [`Live::rebind`]. A light of the other source
    /// ([`PackedLight::physical`]) is rebound, for the batches' uniforms to say it.
    pub fn update_light(&mut self, queue: &wgpu::Queue, light: &PackedLight) -> Relight {
        let batch = self.room.batch(&self.config, self.kernel.target, shadowing(light, &self.config), self.groups);
        let answer = match relight(self.batch, self.lights.size(), batch, light.bytes(), self.count) {
            Relight::Written if light.physical() != self.physical => Relight::Rebind { batch, bytes: roomy(light.bytes()) + SLOT * u64::from(self.count.div_ceil(batch)) },
            answer => answer,
        };
        if answer == Relight::Written {
            queue.write_buffer(&self.lights, 0, bytemuck::cast_slice(light.words()));
            self.lamps = shadowing(light, &self.config);
        }
        answer
    }

    /// The light in buffers of its own and batches of the size it allows, once [`Relight::Rebind`]'s bytes are
    /// admitted; [`Live::batches`] may change. The old buffers are dropped here: call it where driver objects may be
    /// dropped (under the device's gate), between rounds. An error leaves all as it was.
    pub fn rebind(&mut self, device: &wgpu::Device, light: &PackedLight) -> Result<(), String> {
        let batch = self.room.batch(&self.config, self.kernel.target, shadowing(light, &self.config), self.groups);
        let limits = device.limits();
        let most = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
        let room = roomy(light.bytes());
        if room > most || SLOT * u64::from(self.count.div_ceil(batch)) > most {
            return Err(format!("oversized: {room} bytes of lights for batches of {batch}, the device allows {most}"));
        }
        let mut words = light.words().to_vec();
        words.resize(room as usize / 4, 0);
        let params = slots(&self.room, self.count, batch, self.slab_step, &self.config, light.physical());
        let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let (params, lights, bind) = scoped(device, "a room's light", || {
            let params = held(device, "rtgi_live_params", &params, wgpu::BufferUsages::UNIFORM)?;
            let lights = held(device, "rtgi_live_lights", &words, usage)?;
            let bind = bound(device, &self.kernel, &self.room, [&self.places, &params, &lights, &self.out], self.atlas.as_ref());
            Ok::<_, String>((params, lights, bind))
        })??;
        (self.params, self.lights, self.bind, self.batch, self.lamps, self.physical) = (params, lights, bind, batch, shadowing(light, &self.config), light.physical());
        Ok(())
    }

    /// Batches of at most `points` points from now on (within the dispatch caps), for a device on which one batch
    /// takes too long: the batches' uniforms made again, the light kept. Call it between rounds, where driver objects
    /// may be dropped; [`Live::batches`] changes. Returns the bytes of the new uniforms (staged as they are made); an
    /// error leaves all as it was.
    pub fn set_points(&mut self, device: &wgpu::Device, points: u32) -> Result<u64, String> {
        let config = Config { points: points.max(1), ..self.config };
        let batch = self.room.batch(&config, self.kernel.target, self.lamps, self.groups);
        let params = slots(&self.room, self.count, batch, self.slab_step, &config, self.physical);
        let (params, bind) = scoped(device, "a room's batches", || {
            let params = held(device, "rtgi_live_params", &params, wgpu::BufferUsages::UNIFORM)?;
            let bind = bound(device, &self.kernel, &self.room, [&self.places, &params, &self.lights, &self.out], self.atlas.as_ref());
            Ok::<_, String>((params, bind))
        })??;
        let bytes = params.size();
        (self.params, self.bind, self.batch, self.config) = (params, bind, batch, config);
        Ok(bytes)
    }

    /// The points a batch is asked for ([`Config::points`]), before the dispatch caps.
    pub fn asked_points(&self) -> u32 {
        self.config.points
    }

    /// The points a batch of `points` asked for would have after the dispatch caps (the rays of a
    /// dispatch, with the shadow rays of the light in the buffer, and the device's workgroups);
    /// `u32::MAX` gives the hard limit itself.
    pub fn capped(&self, points: u32) -> u32 {
        self.room.batch(&Config { points: points.max(1), ..self.config }, self.kernel.target, self.lamps, self.groups)
    }

    /// The order a round's batches take the points in, each once: the first batch takes the first
    /// [`Live::batch_points`] of it. When, as [`Live::update_light`].
    pub fn set_order(&self, queue: &wgpu::Queue, order: &[u32]) -> Result<(), String> {
        an_order(order, self.count)?;
        queue.write_buffer(&self.places, 4 * PLACE as u64 * u64::from(self.count), bytemuck::cast_slice(order));
        Ok(())
    }

    pub fn points(&self) -> u32 {
        self.count
    }

    /// Batches of a whole round, and the points of each but the last.
    pub fn batches(&self) -> u32 {
        self.count.div_ceil(self.batch)
    }

    pub fn batch_points(&self) -> u32 {
        self.batch
    }

    /// One batch, in a pass of its own: the points at its place in the order, each whole. The structures have to be
    /// built in this encoder or before.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, batch: u32, timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>) {
        if batch >= self.batches() {
            return;
        }
        let count = self.batch.min(self.count - batch * self.batch);
        // A point a workgroup, or a ray an invocation.
        let groups = match self.kernel.target {
            Target::Moments | Target::Reach | Target::Texture => count,
            Target::Replay => (count * self.room.rays).div_ceil(64),
            Target::Meetings | Target::Guard => count.div_ceil(64),
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("rtgi_live"), timestamp_writes: timestamps });
        pass.set_pipeline(&self.kernel.pipeline);
        pass.set_bind_group(0, &self.bind, &[batch * SLOT as u32]);
        pass.dispatch_workgroups(groups, 1, 1);
    }

    /// What the batches write, by the points' numbers (of answers by their order's): for [`probes_of`], [`reach_of`],
    /// [`answers_of`], [`meetings_of`] or [`skipped_of`], by the kernel's target.
    pub fn out(&self) -> &wgpu::Buffer {
        &self.out
    }

    /// What is held beside the room, by its name.
    pub fn bytes(&self) -> Vec<(&'static str, u64)> {
        vec![("points", self.places.size()), ("lights", self.lights.size()), ("batches", self.params.size()), ("what is written", self.out.size())]
    }
}

/// The batches' uniforms, a slot each: the words of the kernel's `Params`. `physical`: the light is the physical
/// source's ([`PackedLight::physical`]). The final word is the gain for explicit surface emission.
fn slots(room: &Room, count: u32, batch: u32, slab_step: u32, config: &Config, physical: bool) -> Vec<u32> {
    let mut params = vec![0u32; count.div_ceil(batch) as usize * SLOT as usize / 4];
    let [textures, colors, linear, directions] = room.at;
    for (i, slot) in params.chunks_mut(SLOT as usize / 4).enumerate() {
        let first = i as u32 * batch;
        // The twelfth is `zero`; the fourteenth `window`, the fifteenth `physical`.
        let words = [first, batch.min(count - first), room.rays, room.opaque, textures, colors, linear, directions, PLACE as u32 * count, config.emission.to_bits(), config.near.to_bits(), 0, slab_step, u32::from(config.window), u32::from(physical), config.emission_gain.to_bits()];
        slot[..words.len()].copy_from_slice(&words);
    }
    params
}

fn bound(device: &wgpu::Device, kernel: &Kernel, room: &Room, [places, params, lights, out]: [&wgpu::Buffer; 4], atlas: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
    let buffers = [(1, &room.corners), (2, &room.faces), (3, &room.data), (4, &room.texels), (5, lights), (6, places), (8, out)];
    let mut entries: Vec<_> = buffers.into_iter().map(|(binding, b)| wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }).collect();
    entries.push(wgpu::BindGroupEntry { binding: 0, resource: room.accel.tlas.as_binding() });
    if let Some(view) = atlas {
        entries.push(wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(view) });
    }
    let slot = wgpu::BufferBinding { buffer: params, offset: 0, size: wgpu::BufferSize::new(4 * PARAMS as u64) };
    entries.push(wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Buffer(slot) });
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("rtgi_live"), layout: &kernel.layout, entries: &entries })
}

/// The bytes of a buffer once the GPU is done with what was submitted: copied, mapped and waited for.
pub fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer) -> Result<Vec<u8>, String> {
    let staging = scoped(device, "a readback", || {
        let staging = device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_live_readback"), size: buffer.size(), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_live_readback") });
        encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
        queue.submit([encoder.finish()]);
        staging
    })?;
    let done = Arc::new(Mutex::new(None));
    let set = Arc::clone(&done);
    staging.map_async(wgpu::MapMode::Read, .., move |r| {
        if let Ok(mut d) = set.lock() {
            *d = Some(r.is_ok());
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("waiting for the GPU: {e}"))?;
    if done.lock().map_or(None, |d| *d) != Some(true) {
        return Err("a readback was not mapped".into());
    }
    let bytes = staging.get_mapped_range(..).map_err(|e| format!("a readback: {e}"))?.to_vec();
    staging.unmap();
    Ok(bytes)
}

/// Who polls the device while a readback is outstanding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll {
    /// The renderer already has a polling thread.
    External,
    /// A headless caller polls for this submission in short, bounded waits.
    Wait,
}

#[derive(Clone, Copy)]
pub struct Until<'a> {
    pub deadline: Instant,
    pub cancel: Cancel<'a>,
    pub poll: Poll,
}

impl Until<'_> {
    pub(crate) fn check(self, stage: &'static str) -> Result<(), Refusal> {
        if (self.cancel)() {
            Err(Refusal::solver(stage, Failed::Cancelled))
        } else if Instant::now() >= self.deadline {
            Err(Refusal { stage, reason: Cause::Deadline })
        } else {
            Ok(())
        }
    }
}

/// A driver object used across gate acquisitions. Take it under the gate on every exit path.
pub(crate) struct Gated<'a, T, G, F: Fn() -> G> {
    value: Option<T>,
    gate: &'a F,
}

impl<'a, T, G, F: Fn() -> G> Gated<'a, T, G, F> {
    pub(crate) fn new(value: T, gate: &'a F) -> Self {
        Self { value: Some(value), gate }
    }
}

impl<T, G, F: Fn() -> G> std::ops::Deref for Gated<'_, T, G, F> {
    type Target = T;
    fn deref(&self) -> &T { self.value.as_ref().unwrap() }
}

impl<T, G, F: Fn() -> G> Drop for Gated<'_, T, G, F> {
    fn drop(&mut self) {
        let _guard = (self.gate)();
        drop(self.value.take());
    }
}

/// Record the optional dispatch and its copy in the same submission. The gate guards driver calls
/// on the entry thread, including bounded polls. Waiting on the channel leaves it free. `tail`,
/// asked under the gate first, gives a buffer the same submission writes (the moments wave's
/// resolved timestamps): copied into the same staging after `buffer`, it comes back with it, read
/// under the same gate, with no map or wait of its own. That staging is made before anything is
/// encoded; where it cannot be, the answer's alone is, and the tail is left out (an error of the
/// optional part never refuses the answer). The answer, and the tail's bytes where it came back.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_batch<'t, G>(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer, tail: impl FnOnce() -> Option<&'t wgpu::Buffer>, until: Until<'_>, gate: &impl Fn() -> G, encode: impl FnOnce(&mut wgpu::CommandEncoder), submitted: impl FnOnce()) -> Result<(Vec<u8>, Option<Vec<u8>>), Refusal> {
    let stage = "readback";
    let api = |s| Refusal::device(stage, s);
    let (send, recv) = mpsc::channel();
    let (staging, timed, submission) = {
        let _guard = gate();
        until.check(stage)?;
        let make = |size| device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_entry_readback"), size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let with_tail = tail().and_then(|t| scoped(device, "readback with the timestamps", || make(buffer.size() + t.size())).ok().map(|s| (s, t)));
        let pair = scoped(device, stage, || {
            let (staging, tail) = match with_tail {
                Some((s, t)) => (s, Some(t)),
                None => (make(buffer.size()), None),
            };
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_entry") });
            encode(&mut encoder);
            encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
            if let Some(t) = tail {
                encoder.copy_buffer_to_buffer(t, 0, &staging, buffer.size(), t.size());
            }
            ((staging, tail.is_some()), queue.submit([encoder.finish()]))
        }).map_err(api)?;
        let ((staging, timed), submission) = pair;
        staging.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = send.send(r);
        });
        (staging, timed, submission)
    };
    let staging = Gated::new(staging, gate);
    submitted();
    wait_for_map(until, recv, |slice| {
        let _guard = gate();
        device.poll(wgpu::PollType::Wait { submission_index: Some(submission.clone()), timeout: Some(slice) })
    })?;
    let _guard = gate();
    until.check(stage)?;
    let mut bytes = staging.get_mapped_range(..).map_err(|e| api(e.to_string()))?.to_vec();
    staging.unmap();
    until.check(stage)?;
    let tail = bytes.split_off((buffer.size() as usize).min(bytes.len()));
    Ok((bytes, timed.then_some(tail)))
}

fn wait_for_map(until: Until<'_>, recv: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>, mut poll: impl FnMut(Duration) -> Result<wgpu::PollStatus, wgpu::PollError>) -> Result<(), Refusal> {
    let stage = "readback";
    loop {
        until.check(stage)?;
        let slice = until.deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(2));
        let timeout = match until.poll {
            Poll::External => slice,
            Poll::Wait => {
                match poll(slice) {
                    Ok(_) | Err(wgpu::PollError::Timeout) => {}
                    Err(e) => return Err(Refusal::device(stage, e.to_string())),
                }
                Duration::ZERO
            }
        };
        match recv.recv_timeout(timeout) {
            Ok(result) => return result.map_err(|e| Refusal::device(stage, e.to_string())),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(e) => return Err(Refusal::device(stage, e.to_string())),
        }
    }
}

/// Little-endian words, as a readback has them, `N` a row; what is left over is no row.
fn rows<const N: usize>(bytes: &[u8]) -> Vec<[u32; N]> {
    let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
    words.as_chunks::<N>().0.to_vec()
}

/// The points' [`Probe`]s, of [`Target::Moments`].
pub fn probes_of(bytes: &[u8]) -> Vec<Probe> {
    bytes.as_chunks::<64>().0.iter().map(|row| probe_row(row).0).collect()
}

/// Decode one moments row, retaining its raw counters so the entry driver can validate them.
pub(crate) fn probe_row(row: &[u8; 64]) -> (Probe, [f32; 4]) {
    let words = row.as_chunks::<4>().0;
    let value = |i: usize| f32::from_le_bytes(words[i]);
    let c = std::array::from_fn(|k| V3([value(4 * k), value(4 * k + 1), value(4 * k + 2)]));
    let raw = std::array::from_fn(|k| value(4 * k + 3));
    let [hits, backs, lamps, shadow_rays] = raw.map(|n| n as u32);
    (Probe { moments: Moments { c }, hits, backs, lamps, shadow_rays }, raw)
}

/// Of each point, its hits and of them the backs, of [`Target::Reach`]: valid where hits > 0 and 4 backs <= hits.
pub fn reach_of(bytes: &[u8]) -> Vec<[u32; 2]> {
    rows::<2>(bytes)
}

/// The points that were not written, of [`Target::Texture`]: their light is no number or past a half float's range.
/// In the window ([`Config::window`]) those and the points inside ([`inside_of`]): none of them has its light in the
/// texture, their four texels are 0.
pub fn skipped_of(bytes: &[u8]) -> Vec<u32> {
    rows::<1>(bytes).iter().enumerate().filter(|(_, w)| w[0] != 0).map(|(i, _)| i as u32).collect()
}

/// Of the window ([`Config::window`], [`Target::Texture`]): the points inside geometry, more than a quarter of what
/// their rays met showing its back; written as 0 (m = 0).
pub fn inside_of(bytes: &[u8]) -> Vec<u32> {
    rows::<1>(bytes).iter().enumerate().filter(|(_, w)| w[0] == 2).map(|(i, _)| i as u32).collect()
}

/// What a ray met, of [`Target::Replay`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Answer {
    pub hit: bool,
    pub hidden: bool,
    pub front: bool,
    /// The solver's test met nothing near what the structure met: this is the structure's.
    pub plain: bool,
    /// The primitive: [`Tables::order`] has the scene's number.
    pub primitive: u32,
    pub t: f32,
    pub weights: [f32; 3],
    pub p: V3,
    pub start: V3,
    pub light: V3,
    /// Of the lamps' grid; `None` outside it.
    pub cell: Option<u32>,
    pub lamps: u32,
    pub shadow_rays: u32,
    /// The lamps in sight.
    pub free: u32,
}

/// Those of all rays, by the points' order and then the directions'; `None` of one that was not written.
pub fn answers_of(bytes: &[u8]) -> Vec<Option<Answer>> {
    let of = |w: &[u32; 20]| {
        let f = |k: usize| f32::from_bits(w[k]);
        let v = |k: usize| V3([f(k), f(k + 1), f(k + 2)]);
        let flag = |bit: u32| w[0] & bit != 0;
        (w[19] == 1).then(|| Answer {
            hit: flag(1),
            hidden: flag(2),
            front: flag(4),
            plain: flag(16),
            primitive: w[1],
            t: f(2),
            weights: v(3).0,
            p: v(6),
            start: v(9),
            light: v(12),
            cell: (w[15] != u32::MAX).then_some(w[15]),
            lamps: w[16],
            shadow_rays: w[17],
            free: w[18],
        })
    };
    rows(bytes).iter().map(of).collect()
}

/// The solver's triangle test, of [`Target::Meetings`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meeting {
    /// The distance and the weights.
    pub met: Option<(f32, [f32; 3])>,
    /// The edges' functions.
    pub edges: [f32; 3],
}

pub fn meetings_of(bytes: &[u8]) -> Vec<Meeting> {
    let of = |w: &[u32; 8]| {
        let f = w.map(f32::from_bits);
        Meeting { met: (w[0] == 1).then_some((f[1], [f[5], f[6], f[7]])), edges: [f[2], f[3], f[4]] }
    };
    rows(bytes).iter().map(of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_objects_drop_under_the_gate_on_return() {
        struct Object<'a>(&'a Mutex<()>, &'a std::cell::Cell<bool>);
        impl Drop for Object<'_> {
            fn drop(&mut self) {
                assert!(matches!(self.0.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
                self.1.set(true);
            }
        }
        let gate = Mutex::new(());
        let lock = || gate.lock().unwrap();
        for result in [Ok(()), Err(())] {
            let dropped = std::cell::Cell::new(false);
            let work = || {
                let _object = Gated::new(Object(&gate, &dropped), &lock);
                assert!(gate.try_lock().is_ok());
                result?;
                Ok(())
            };
            assert_eq!(work(), result);
            assert!(dropped.get() && gate.try_lock().is_ok());
        }
    }

    #[test]
    fn readback_waits_for_its_callback_or_the_end_of_the_visit() {
        let (_pending, recv) = mpsc::channel();
        let external = Until { poll: Poll::External, cancel: &|| false, deadline: Instant::now() + Duration::from_millis(8) };
        let why = wait_for_map(external, recv, |_| panic!("the external poller owns this")).unwrap_err();
        assert_eq!(why, Refusal { stage: "readback", reason: Cause::Deadline });

        let flag = std::sync::atomic::AtomicBool::new(false);
        let cancel = || flag.load(std::sync::atomic::Ordering::Relaxed);
        let headless = Until { deadline: Instant::now() + Duration::from_secs(5), cancel: &cancel, poll: Poll::Wait };
        let (send, recv) = mpsc::channel();
        let why = wait_for_map(headless, recv, |slice| {
            assert!(slice <= Duration::from_millis(2));
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            Err(wgpu::PollError::Timeout)
        }).unwrap_err();
        assert_eq!(why, Refusal::solver("readback", Failed::Cancelled));
        assert!(send.send(Ok(())).is_err(), "a late callback has no waiting entry");
    }

    /// With the ray query capability, to SPIR-V too; the uniform and the rows are what the Rust side writes.
    #[test]
    fn the_kernel_parses_validates_and_becomes_spirv() {
        let module = naga::front::wgsl::parse_str(WGSL).unwrap_or_else(|e| panic!("{}", e.emit_to_string(WGSL)));
        let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::RAY_QUERY);
        let info = validator.validate(&module).unwrap_or_else(|e| panic!("{}", e.emit_to_string(WGSL)));
        let entries: Vec<_> = module.entry_points.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(entries, [Target::Moments, Target::Texture, Target::Guard, Target::Replay, Target::Reach, Target::Meetings].map(Target::entry));
        // The texture's binding, as Kernel::new lays it out.
        let (_, atlas) = module.global_variables.iter().find(|(_, v)| v.name.as_deref() == Some("atlas")).unwrap();
        assert_eq!(atlas.binding, Some(naga::ResourceBinding { group: 0, binding: 9 }));
        let format = naga::TypeInner::Image { dim: naga::ImageDimension::D3, arrayed: false, class: naga::ImageClass::Storage { format: naga::StorageFormat::Rgba16Float, access: naga::StorageAccess::STORE } };
        assert_eq!(module.types[atlas.ty].inner, format);
        let options = naga::back::spv::Options { lang_version: (1, 4), ..Default::default() };
        assert!(!naga::back::spv::write_vec(&module, &info, &options, None).unwrap().is_empty());
        let (_, ty) = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("Params")).unwrap();
        let naga::TypeInner::Struct { members, span } = &ty.inner else { panic!() };
        assert!(*span as usize == 4 * PARAMS && members.iter().enumerate().all(|(i, m)| m.offset as usize == 4 * i));
        assert_eq!([3, 7, 8, 9, 10, 11, 12, 13].map(|i| members[i].name.as_deref().unwrap()), ["opaque", "directions_at", "order_at", "emission", "near", "zero", "slab_step", "window"]);
        assert_eq!(members[14].name.as_deref(), Some("physical"), "the fifteenth word, live.rs `slots`");
        assert_eq!(members[15].name.as_deref(), Some("emission_gain"));
        assert_eq!(module.types[members[15].ty].inner, naga::TypeInner::Scalar(naga::Scalar::F32));
        // The physical source's lamp colour where tables.rs packs it, and the constants it mirrors (nvf-rtgi light.rs).
        let physical = [
            format!("const LAMP_LINEAR: u32 = {}u;", crate::tables::LAMP_LINEAR),
            format!("const PHYSICAL_SCALE: f32 = {:?};", nvf_rtgi::PHYSICAL_SCALE),
            format!("const PHYSICAL_CORE: f32 = {:?};", nvf_rtgi::PHYSICAL_CORE),
            format!("const PHYSICAL_LAMP_GAIN: f32 = {:?};", nvf_rtgi::PHYSICAL_LAMP_GAIN),
        ];
        for line in physical {
            assert!(WGSL.contains(&line), "{line}");
        }
        // The rows as tables.rs packs them and as the readbacks take them.
        use crate::tables::{ALONG, AXES, DIRECTION, GIVEN, INVERSE, SHEAR};
        let lines = [
            format!("const DIRECTION: u32 = {DIRECTION}u;"),
            format!("const MATERIAL_WORDS: u32 = {}u;", crate::tables::MATERIAL_WORDS),
            format!("const GIVEN: u32 = {GIVEN}u;"),
            format!("const ALONG: u32 = {ALONG}u;"),
            format!("const SHEAR: u32 = {SHEAR}u;"),
            format!("const AXES: u32 = {AXES}u;"),
            format!("const INVERSE: u32 = {INVERSE}u;"),
            format!("const PLACE: u32 = {PLACE}u;"),
            format!("const MOMENTS: u32 = {}u;", MOMENTS / 4),
            format!("const ANSWER: u32 = {}u;", ANSWER / 4),
            format!("const MEETING: u32 = {}u;", MEETING / 4),
            "const FACE: u32 = 21u;".into(),
            "const NEAR: u32 = 7u;".into(),
            "const NONE: u32 = 0xffffffffu;".into(),
            "if texture == NONE || texture >= rows(p.textures_at, p.colors_at, 8u)".into(),
            "if !(len > 0.99 && len < 1.01) {".into(),
            "if !(begin <= FAR) {".into(),
            format!("const MAX_NEAR: u32 = {}u;", crate::tables::MOST_NEAR),
        ];
        for line in lines {
            assert!(WGSL.contains(&line), "{line}");
        }
    }

    #[test]
    fn a_window_relight_writes_the_same_source_words_as_scene_upload() {
        use nvf_rtgi::{directions, prepare, EmissionSample, Instance, Material, Mesh, SceneInput, SceneLimits};
        let mesh = Mesh { positions: vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], indices: vec![0, 1, 2], ..Mesh::default() };
        let placement = Instance { mesh: 0, material: 0, world_from_local: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]] };
        let input = SceneInput { meshes: vec![mesh], materials: vec![Material::default()], instances: vec![placement], textures: vec![] };
        let mut scene = prepare(input, &SceneLimits::default(), 1, &|| false).unwrap();
        let sample = EmissionSample { position: V3::new(-2., 3., 5.), normal: V3::new(0., -1., 0.), two_sided: true, area: 8., radiance: V3::new(0.2, 0.3, 0.9) };
        scene.set_emission_samples(vec![sample]).unwrap();
        let tables = Tables::new(&scene, &directions(8)).unwrap();
        let packed = WindowEmission::pack(&[sample]).unwrap();
        let start = tables.starts()[3] as usize + crate::tables::DIRECTION * tables.rays() as usize;
        assert_eq!(packed.0[0].as_slice(), &tables.data()[start..tables.data().len() - 256]);
        assert!(packed.0[1..].iter().all(|row| *row == [0; 11]));
        assert_eq!(WindowEmission::spare_bytes(&tables), size_of_val(&packed.0[1..]) as u64);
    }

    #[test]
    fn batches() {
        assert_eq!(batch_size(512, 512, 24, 0, 65_535), 512);
        assert_eq!([(4096, 512), (4096, 4096), (1, 64), (0, 64), (1 << 20, 1)].map(|(points, rays)| batch_size(points, rays, 0, 0, 65_535)), [512, 64, 1, 1, 65_535]);
        assert_eq!([63, 127, 4096, u32::MAX - 1, u32::MAX].map(|lamps| batch_size(512, 512, lamps, 0, 65_535)), [512, 256, 7, 1, 1]);
        assert_eq!(batch_size(512, 512, 63, 64, 65_535), 511);
    }

    #[test]
    fn an_order_takes_each_point_once() {
        assert_eq!(an_order(&[2, 0, 1], 3), Ok(()));
        for order in [&[0, 1][..], &[0, 1, 1], &[0, 1, 3], &[0, 1, 2, 0], &[u32::MAX, 0, 1]] {
            assert!(an_order(order, 3).is_err(), "{order:?}");
        }
        assert!(an_order(&[], 0).is_ok() && an_order(&[0], 0).is_err());
    }

    #[test]
    fn a_light_is_written_or_rebound() {
        // The same batches and a light that fits: written, a smaller one too.
        assert_eq!(relight(512, 4096, 512, 4096, 3705), Relight::Written);
        assert_eq!(relight(512, 4096, 512, 64, 3705), Relight::Written);
        // A larger light: its buffer with room to spare and the batches' uniforms, admitted first.
        assert_eq!(relight(512, 4096, 512, 4100, 3705), Relight::Rebind { batch: 512, bytes: 6152 + 8 * SLOT });
        // More lamps in one place make smaller batches: more slots, whatever the light's bytes.
        let fewer = batch_size(512, 512, 127, 0, 65_535);
        assert_eq!(fewer, 256);
        assert_eq!(relight(512, 4096, fewer, 64, 3705), Relight::Rebind { batch: 256, bytes: 96 + 15 * SLOT });
        // Fewer lamps again: back to the larger batches.
        assert_eq!(relight(256, 4096, 512, 64, 3705), Relight::Rebind { batch: 512, bytes: 96 + 8 * SLOT });
        assert_eq!(roomy(6), 12);
    }

    #[test]
    fn readbacks() {
        let mut words = [0u32; 32];
        words[16..].copy_from_slice(&std::array::from_fn::<f32, 16, _>(|i| i as f32).map(f32::to_bits));
        let p = probes_of(bytemuck::cast_slice(&words));
        assert_eq!((p.len(), p[0]), (2, Probe::default()));
        assert_eq!((p[1].hits, p[1].backs, p[1].lamps, p[1].shadow_rays, p[1].moments.c[2]), (3, 7, 11, 15, V3::new(8.0, 9.0, 10.0)));
        assert_eq!(reach_of(bytemuck::cast_slice(&[5u32, 1, 512, 0, 7])), [[5, 1], [512, 0]], "the last word is no row");
        let mut words = [0u32; 40];
        (words[20], words[21], words[35], words[39]) = (1 | 4, 7, u32::MAX, 1);
        let a = answers_of(bytemuck::cast_slice(&words));
        let one = a[1].unwrap();
        assert!(a[0].is_none() && one.hit && one.front && !one.hidden && one.primitive == 7 && one.cell.is_none());
        let mut words = [0u32; 8];
        (words[0], words[1], words[6]) = (1, 2.5f32.to_bits(), 0.25f32.to_bits());
        assert_eq!(meetings_of(bytemuck::cast_slice(&words)), [Meeting { met: Some((2.5, [0.0, 0.25, 0.0])), edges: [0.0; 3] }]);
        assert_eq!(skipped_of(bytemuck::cast_slice(&[0u32, 1, 0, 7])), [1, 3]);
        assert_eq!((skipped_of(bytemuck::cast_slice(&[2u32, 0, 1, 2])), inside_of(bytemuck::cast_slice(&[2u32, 0, 1, 2]))), (vec![0, 2, 3], vec![0, 3]));
    }
}
