//! The acceleration structures: one bottom level structure of all triangles of the scene, those with an alpha test as a
//! geometry of their own, and a top level one of it alone. Built once, for tracing; never compacted (wgpu-core 30.0.1
//! locks in opposite orders there and in submit) nor refitted.
//!
//! **What they take** ([`sizes`], #3009 S6): safe wgpu gives no structure's sizes. wgpu-core asks the driver for them
//! when it makes a structure (`get_acceleration_structure_build_sizes`, the structure's buffer made at that size, each
//! build's scratch the larger of its bottom levels' and its top levels' summed scratch sizes) [documented: wgpu-core
//! 30.0.1 `device/ray_tracing.rs` `create_blas`/`create_tlas`, `command/ray_tracing.rs` `max(scratch_buffer_blas_size,
//! scratch_buffer_tlas_size)`], but keeps them to itself. This crate forbids unsafe code; the renderer, which reaches
//! wgpu-hal's device (`Device::as_hal`), hands in the same query ([`measure_with`]) and the bytes charged are then the
//! driver's own. Without it (no renderer, another backend) the old allowance stands ([`allowance`]).

use crate::tables::Tables;
use std::future::Future;
use std::sync::{Arc, OnceLock};

pub(crate) const FLAGS: wgpu::AccelerationStructureFlags = wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE;
const SAME: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// A structure's buffer and its build's scratch, bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuildSizes {
    pub structure: u64,
    pub scratch: u64,
}

/// A structure as the driver is asked its sizes: a bottom level one of these geometries (no index buffers, no
/// transforms: the structures here have neither), or a top level one of so many instances.
#[derive(Clone, Copy, Debug)]
pub enum Asked<'a> {
    Bottom(&'a [wgpu::BlasTriangleGeometrySizeDescriptor]),
    Top(u32),
}

/// Whence the sizes charged came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    /// The driver's, through the renderer's query ([`measure_with`]).
    Driver,
    /// The allowance ([`allowance`]): no query, or the query said nothing.
    Allowance,
}

impl Measure {
    pub fn word(self) -> &'static str {
        match self {
            Measure::Driver => "the driver's sizes",
            Measure::Allowance => "the allowance",
        }
    }
}

/// The driver's sizes of a structure with these flags on this device, or none where it cannot say (another backend).
pub type Sizer = fn(&wgpu::Device, wgpu::AccelerationStructureFlags, Asked<'_>) -> Option<BuildSizes>;

static SIZER: OnceLock<Sizer> = OnceLock::new();

/// The query every later charge asks first (the renderer's, once a process; a second call changes nothing).
pub fn measure_with(sizer: Sizer) {
    let _ = SIZER.set(sizer);
}

/// Bytes a triangle of a bottom level structure and of its build's scratch where the driver is not asked; a top
/// level structure's own and its scratch [hypothesis: an allowance from S0, not measured; kept as it was, the fallback
/// only]. An instance of a top level structure: wgpu-core's instance buffer holds `max_instances` of them, 64 bytes
/// each on Vulkan and Direct3D 12 [documented: `VkAccelerationStructureInstanceKHR`, `D3D12_RAYTRACING_INSTANCE_DESC`;
/// wgpu-core 30.0.1 `create_tlas`, `raw_tlas_instance_size * max_instances`], charged whichever way the sizes came.
pub const TRIANGLE_BYTES: u64 = 256;
pub const TOP_BYTES: u64 = 64 << 10;
pub const INSTANCE_BYTES: u64 = 64;
/// What each size the driver gives is rounded up to: its buffer's placement and the scratch offset's alignment
/// [hypothesis: Vulkan's `minAccelerationStructureScratchOffsetAlignment` and a buffer's memory alignment are at most
/// a few hundred bytes on the devices seen; wgpu does not say them, 4 KiB covers them].
pub const ROUND: u64 = 4 << 10;

/// The allowance of a structure ([`TRIANGLE_BYTES`] a triangle for each of its buffer and scratch, [`TOP_BYTES`] for
/// each of a top level's).
pub fn allowance(asked: Asked<'_>) -> BuildSizes {
    match asked {
        Asked::Bottom(g) => {
            let triangles: u64 = g.iter().map(|d| u64::from(d.index_count.unwrap_or(d.vertex_count) / 3)).sum();
            BuildSizes { structure: triangles * TRIANGLE_BYTES, scratch: triangles * TRIANGLE_BYTES }
        }
        Asked::Top(_) => BuildSizes { structure: TOP_BYTES, scratch: TOP_BYTES },
    }
}

/// The driver's sizes rounded up ([`ROUND`]), where the query is there and answers; else the allowance.
pub fn sizes(device: &wgpu::Device, flags: wgpu::AccelerationStructureFlags, asked: Asked<'_>) -> (BuildSizes, Measure) {
    sized(SIZER.get().and_then(|q| q(device, flags, asked)), asked)
}

/// The driver's answer rounded, or the allowance without one.
pub fn sized(measured: Option<BuildSizes>, asked: Asked<'_>) -> (BuildSizes, Measure) {
    let up = |n: u64| n.div_ceil(ROUND).saturating_mul(ROUND);
    match measured {
        Some(s) => (BuildSizes { structure: up(s.structure), scratch: up(s.scratch) }, Measure::Driver),
        None => (allowance(asked), Measure::Allowance),
    }
}

/// What a build of bottom level structures and top level ones (in one call) charges: the structures and the top levels'
/// instance buffers, kept; the call's one scratch buffer, the larger of the bottom levels' summed scratch and the top
/// levels' [documented: wgpu-core 30.0.1 `command/ray_tracing.rs`], let go once the build is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Charge {
    pub kept: u64,
    pub scratch: u64,
    pub measure: Measure,
}

impl Charge {
    /// `bottoms` and `tops` (with each top's instances) as sized; Driver only where every size was the driver's.
    pub fn of(bottoms: &[(BuildSizes, Measure)], tops: &[(BuildSizes, Measure, u32)]) -> Charge {
        let kept = bottoms.iter().map(|b| b.0.structure).chain(tops.iter().map(|t| t.0.structure + u64::from(t.2.max(1)) * INSTANCE_BYTES)).sum();
        let bottom: u64 = bottoms.iter().map(|b| b.0.scratch).sum();
        let top: u64 = tops.iter().map(|t| t.0.scratch).sum();
        let all = bottoms.iter().map(|b| b.1).chain(tops.iter().map(|t| t.1)).all(|m| m == Measure::Driver);
        Charge { kept, scratch: bottom.max(top), measure: if all { Measure::Driver } else { Measure::Allowance } }
    }
}

/// The bounce light's structure's geometries as [`Accel`] makes them: the opaque corners (the first `opaque`), then the
/// alpha-tested ones, each only where there are any; each with its first corner.
pub(crate) fn geometries(opaque: u32, all: u32) -> Vec<(u32, wgpu::BlasTriangleGeometrySizeDescriptor)> {
    let flags = |opaque| if opaque { wgpu::AccelerationStructureGeometryFlags::OPAQUE } else { wgpu::AccelerationStructureGeometryFlags::empty() };
    let size = |corners, opaque| wgpu::BlasTriangleGeometrySizeDescriptor { vertex_format: wgpu::VertexFormat::Float32x3, vertex_count: corners, index_format: None, index_count: None, flags: flags(opaque) };
    [(0, size(opaque, true)), (opaque, size(all - opaque, false))].into_iter().filter(|g| g.1.vertex_count > 0).collect()
}

/// What the bounce light's two structures charge on `device`, from its tables' geometries ([`geometries`]): the
/// entry's charge, and the exterior window's (#3009 exterior S4), which builds its room the same way.
pub fn room_charge(device: &wgpu::Device, tables: &Tables) -> Charge {
    let descriptors: Vec<_> = geometries(3 * tables.opaque(), tables.corners().len() as u32).into_iter().map(|g| g.1).collect();
    let (bottom, measure) = sizes(device, FLAGS, Asked::Bottom(&descriptors));
    let (top, top_measure) = sizes(device, FLAGS, Asked::Top(1));
    Charge::of(&[(bottom, measure)], &[(top, top_measure, 1)])
}

/// `make`, or the errors it left on the device.
pub fn scoped<T>(device: &wgpu::Device, what: &str, make: impl FnOnce() -> T) -> Result<T, String> {
    let filters = [wgpu::ErrorFilter::Validation, wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Internal];
    let mut scopes: Vec<_> = filters.map(|f| device.push_error_scope(f)).into();
    let out = make();
    let mut found = Vec::new();
    while let Some(scope) = scopes.pop() {
        // Ready at once where wgpu is native.
        let mut future = std::pin::pin!(scope.pop());
        match future.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
            std::task::Poll::Ready(Some(e)) => found.push(format!("{what}: {e}")),
            std::task::Poll::Ready(None) => {}
            std::task::Poll::Pending => found.push(format!("{what}: its errors are not known")),
        }
    }
    if found.is_empty() {
        Ok(out)
    } else {
        Err(found.join("; "))
    }
}

/// Why a device (as it was made) has no kernel.
pub fn supported(device: &wgpu::Device) -> Result<(), String> {
    if !device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
        return Err("the device has no ray queries".into());
    }
    let l = device.limits();
    // Six tables and what is written; the uniform, the structure.
    within(&[
        ("acceleration structures in a stage", 1, u64::from(l.max_acceleration_structures_per_shader_stage)),
        ("buffers and acceleration structures in a stage", 9, u64::from(l.max_buffers_and_acceleration_structures_per_shader_stage)),
        ("storage buffers in a stage", 7, u64::from(l.max_storage_buffers_per_shader_stage)),
        ("uniform buffers in a stage", 1, u64::from(l.max_uniform_buffers_per_shader_stage)),
        ("uniforms with an offset", 1, u64::from(l.max_dynamic_uniform_buffers_per_pipeline_layout)),
        ("as a binding's number", 8, u64::from(l.max_bindings_per_bind_group) - 1),
        // kernel.wgsl `parts`: 64 of `Part`, four vec4 and the window's vec2, 80 bytes with its padding.
        ("bytes of a workgroup", 64 * 80, u64::from(l.max_compute_workgroup_storage_size)),
        ("invocations of a workgroup", 64, u64::from(l.max_compute_invocations_per_workgroup.min(l.max_compute_workgroup_size_x))),
        ("bytes between a uniform's offsets", u64::from(l.min_uniform_buffer_offset_alignment), 256),
    ])
}

/// Why live updates cannot write the volume's texture on a device: the format's features as the adapter has them
/// (`adapter.get_texture_format_features(Rgba16Float)`) and the device's limits. Apart from [`supported`]: its refusal
/// leaves the entry light as it is and takes the updates away alone.
pub fn live_writes(features: wgpu::TextureFormatFeatures, limits: &wgpu::Limits) -> Result<(), String> {
    if !features.flags.contains(wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY) || !features.allowed_usages.contains(wgpu::TextureUsages::STORAGE_BINDING) {
        return Err("the device does not store to rgba16float textures".into());
    }
    within(&[("storage textures in a stage", 1, u64::from(limits.max_storage_textures_per_shader_stage)), ("as a binding's number", 9, u64::from(limits.max_bindings_per_bind_group) - 1)])
}

fn within(needs: &[(&str, u64, u64)]) -> Result<(), String> {
    match needs.iter().find(|(_, needed, most)| needed > most) {
        Some((what, needed, most)) => Err(format!("oversized: {needed} {what}, the device allows {most}")),
        None => Ok(()),
    }
}

/// Why a device cannot hold a scene.
pub fn fits(device: &wgpu::Device, tables: &Tables) -> Result<(), String> {
    let geometries = u64::from(tables.opaque() > 0) + u64::from(tables.opaque() < tables.triangles());
    let l = device.limits();
    let most = l.max_buffer_size.min(l.max_storage_buffer_binding_size);
    let bytes = |n: usize| 4 * n as u64;
    within(&[
        // wgpu-core holds the vertices to the primitives' limit too.
        ("corners in a structure", tables.corners().len() as u64, u64::from(l.max_blas_primitive_count)),
        ("geometries in a structure", geometries, u64::from(l.max_blas_geometry_count)),
        ("instances", 1, u64::from(l.max_tlas_instance_count)),
        ("bytes of corners", bytes(3 * tables.corners().len()), most),
        ("bytes of faces", bytes(tables.faces().len()), most),
        ("bytes of data", bytes(tables.data().len()), most),
        ("bytes of texels", bytes(tables.texels().len()), most),
    ])
}

pub(crate) struct Accel {
    /// Shared with the renderer's view bind groups that trace it (`Room::view`); built here alone.
    pub tlas: Arc<wgpu::Tlas>,
    blas: wgpu::Blas,
    /// With the first corner of each.
    geometries: Vec<(u32, wgpu::BlasTriangleGeometrySizeDescriptor)>,
}

impl Accel {
    /// Not built yet ([`Accel::record`]).
    pub fn new(device: &wgpu::Device, tables: &Tables) -> Result<Accel, String> {
        fits(device, tables)?;
        let geometries = geometries(3 * tables.opaque(), tables.corners().len() as u32);
        let update_mode = wgpu::AccelerationStructureUpdateMode::Build;
        let (tlas, blas) = scoped(device, "making the structures", || {
            let blas = device.create_blas(
                &wgpu::CreateBlasDescriptor { label: Some("rtgi_live_blas"), flags: FLAGS, update_mode },
                wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: geometries.iter().map(|g| g.1.clone()).collect() },
            );
            let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor { label: Some("rtgi_live_tlas"), max_instances: 1, flags: FLAGS, update_mode });
            tlas[0] = Some(wgpu::TlasInstance::new(&blas, SAME, 0, 0xff));
            (Arc::new(tlas), blas)
        })?;
        Ok(Accel { tlas, blas, geometries })
    }

    /// Records both builds (the bottom level first, which wgpu does within one call).
    pub fn record(&self, encoder: &mut wgpu::CommandEncoder, corners: &wgpu::Buffer) {
        let geometries = self.geometries.iter().map(|(first, size)| wgpu::BlasTriangleGeometry {
            size,
            vertex_buffer: corners,
            first_vertex: *first,
            vertex_stride: 12,
            index_buffer: None,
            first_index: None,
            transform_buffer: None,
            transform_buffer_offset: None,
        });
        let entry = wgpu::BlasBuildEntry { blas: &self.blas, geometry: wgpu::BlasGeometries::TriangleGeometries(geometries.collect()) };
        encoder.build_acceleration_structures([&entry], [&*self.tlas]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_writes_need_the_format_and_a_storage_texture() {
        let all = wgpu::TextureFormatFeatures { allowed_usages: wgpu::TextureUsages::all(), flags: wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY };
        assert_eq!(live_writes(all, &wgpu::Limits::default()), Ok(()));
        assert!(live_writes(wgpu::TextureFormatFeatures { flags: wgpu::TextureFormatFeatureFlags::empty(), ..all }, &wgpu::Limits::default()).is_err());
        assert!(live_writes(wgpu::TextureFormatFeatures { allowed_usages: wgpu::TextureUsages::TEXTURE_BINDING, ..all }, &wgpu::Limits::default()).is_err());
        let none = wgpu::Limits { max_storage_textures_per_shader_stage: 0, ..wgpu::Limits::default() };
        assert_eq!(live_writes(all, &none), Err("oversized: 1 storage textures in a stage, the device allows 0".into()));
    }

    /// The bounce light's geometries: the opaque corners, then the alpha-tested ones, each only where there are any.
    #[test]
    fn the_rooms_geometries_split_opaque_from_alpha_tested() {
        let g = geometries(30, 45);
        assert_eq!(g.iter().map(|(first, d)| (*first, d.vertex_count, d.flags.contains(wgpu::AccelerationStructureGeometryFlags::OPAQUE))).collect::<Vec<_>>(), vec![(0, 30, true), (30, 15, false)]);
        assert_eq!(geometries(45, 45).len(), 1);
        assert_eq!(geometries(0, 45).iter().map(|g| g.0).collect::<Vec<_>>(), vec![0]);
    }

    /// Without the driver's word the allowance stands as it was (256 bytes a triangle for each of the structure and
    /// its scratch, 64 KiB each of a top level's); the driver's sizes are rounded up to [`ROUND`].
    #[test]
    fn sizes_are_the_drivers_rounded_or_the_allowance() {
        let d = geometries(30, 45).into_iter().map(|g| g.1).collect::<Vec<_>>();
        assert_eq!(sized(None, Asked::Bottom(&d)), (BuildSizes { structure: 15 * 256, scratch: 15 * 256 }, Measure::Allowance));
        assert_eq!(sized(None, Asked::Top(7)), (BuildSizes { structure: 64 << 10, scratch: 64 << 10 }, Measure::Allowance));
        let (s, m) = sized(Some(BuildSizes { structure: 1, scratch: ROUND + 1 }), Asked::Top(1));
        assert_eq!((s, m), (BuildSizes { structure: ROUND, scratch: 2 * ROUND }, Measure::Driver));
        assert_eq!(sized(Some(BuildSizes { structure: 0, scratch: 2 * ROUND }), Asked::Top(1)).0, BuildSizes { structure: 0, scratch: 2 * ROUND }, "exact multiples stay");
    }

    /// A build call's charge: the structures and the tops' instance buffers kept; one scratch, the larger of the
    /// bottoms' sum and the tops'; the driver's only where every size was.
    #[test]
    fn a_build_charges_its_structures_and_the_larger_scratch() {
        let b = |structure, scratch, m| (BuildSizes { structure, scratch }, m);
        let (d, a) = (Measure::Driver, Measure::Allowance);
        let c = Charge::of(&[b(100, 40, d), b(50, 30, d)], &[(BuildSizes { structure: 10, scratch: 60 }, d, 3)]);
        assert_eq!(c, Charge { kept: 100 + 50 + 10 + 3 * INSTANCE_BYTES, scratch: 70, measure: d });
        let c = Charge::of(&[b(100, 40, d)], &[(BuildSizes { structure: 10, scratch: 60 }, a, 0)]);
        assert_eq!((c.kept, c.scratch, c.measure), (100 + 10 + INSTANCE_BYTES, 60, a), "an empty top still holds one instance's buffer");
        // The old charge of the bounce light's room, without the driver: triangles x 256 + 64 KiB kept (and the
        // instance), the scratch triangles x 256 (it was charged 64 KiB more, for the top's scratch beside the bottom's).
        let d3 = geometries(3 * 1000, 3 * 1000).into_iter().map(|g| g.1).collect::<Vec<_>>();
        let c = Charge::of(&[sized(None, Asked::Bottom(&d3))], &[{ let (s, m) = sized(None, Asked::Top(1)); (s, m, 1) }]);
        assert_eq!((c.kept, c.scratch), (1000 * 256 + (64 << 10) + 64, 1000 * 256));
    }
}
