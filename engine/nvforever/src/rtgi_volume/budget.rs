//! The bounce light's GPU budget as the app is made (#3009 S6, docs/design/rtgi-entry.md) [design]:
//! the structures' sizes from the driver, handed to nvf-rtgi-live for every charge on its budget
//! ([`driver_sizes`]), and the ceiling's test aid ([`CEILING_AID`]).

use nvf_rtgi_live::{Asked, BuildSizes};

/// The aid that sets the bounce light's budget ceiling, MiB, within [`CEILING_MIB`] (default
/// nvf-rtgi-live's `DEFAULT_CEILING`, 512 MiB).
pub(crate) const CEILING_AID: &str = "NVF_PLAY_DEBUG_RTGI_BUDGET_MIB";
pub(crate) const CEILING_MIB: std::ops::RangeInclusive<u64> = 256..=4096;

/// The driver's sizes of a structure: Vulkan's `vkGetAccelerationStructureBuildSizesKHR` through
/// wgpu-hal's device, asked as wgpu-core asks it when it makes the structure (no buffers named, a
/// vertex stride of 0, the same flags) [documented: wgpu-core 30.0.1 `device/ray_tracing.rs`
/// `create_blas`/`create_tlas`; wgpu-hal 30.0.1 `vulkan/device.rs`]; none on another backend or a
/// device without ray queries. Handed to nvf-rtgi-live ([`configure`]) for every charge there.
fn driver_sizes(device: &wgpu::Device, flags: wgpu::AccelerationStructureFlags, asked: Asked<'_>) -> Option<BuildSizes> {
    use wgpu::hal::{self, Device as _};
    if !device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
        return None;
    }
    // wgpu-hal's Vulkan query reads a geometry's transform buffer where the flags ask for one, and
    // unwraps it [documented: wgpu-hal 30.0.2 `vulkan/device.rs` `get_acceleration_structure_build_sizes`,
    // `triangles.transform.as_ref().unwrap()` under `USE_TRANSFORM`]; the entries here name none, so
    // such a structure is sized by the allowance, never by a panic inside the unsafe call below.
    if flags.contains(wgpu::AccelerationStructureFlags::USE_TRANSFORM) {
        return None;
    }
    // SAFETY: the device's handle is borrowed for one query of sizes; nothing is made, written or kept.
    let hal = unsafe { device.as_hal::<hal::api::Vulkan>() }?;
    let triangles = |g: &[wgpu::BlasTriangleGeometrySizeDescriptor]| -> Vec<hal::AccelerationStructureTriangles<'static, hal::vulkan::Buffer>> {
        g.iter()
            .map(|d| hal::AccelerationStructureTriangles {
                vertex_buffer: None,
                vertex_format: d.vertex_format,
                first_vertex: 0,
                vertex_count: d.vertex_count,
                vertex_stride: 0,
                indices: d.index_format.zip(d.index_count).map(|(format, count)| hal::AccelerationStructureTriangleIndices { format, buffer: None, offset: 0, count }),
                transform: None,
                flags: d.flags,
            })
            .collect()
    };
    let entries = match asked {
        Asked::Bottom(g) => hal::AccelerationStructureEntries::Triangles(triangles(g)),
        Asked::Top(count) => hal::AccelerationStructureEntries::Instances(hal::AccelerationStructureInstances { buffer: None, offset: 0, count }),
    };
    // SAFETY: a query: the device has ray queries, so wgpu-hal loaded the acceleration structure
    // functions it calls (wgpu-core makes every structure through the same call); the entries name no
    // buffer, which the query does not read but for a transform's, and these have none (flags with
    // USE_TRANSFORM returned above).
    let got = unsafe { hal.get_acceleration_structure_build_sizes(&hal::GetAccelerationStructureBuildSizesDescriptor { entries: &entries, flags }) };
    Some(BuildSizes { structure: got.acceleration_structure_size, scratch: got.build_scratch_size })
}

/// The budget's driver: the structures' sizes from the driver ([`driver_sizes`], for the bounce light's
/// structures in nvf-rtgi-live), and the ceiling's test aid ([`CEILING_AID`]). Once, as the app is
/// made (main.rs), before any entry.
pub(crate) fn configure() {
    nvf_rtgi_live::measure_with(driver_sizes);
    if let Some(text) = crate::dev_aids::var(CEILING_AID) {
        match ceiling_of(&text) {
            Some(mib) => {
                nvf_rtgi_live::set_default_ceiling(mib << 20);
                bevy::log::info!("rtgi budget: test aid {CEILING_AID}={mib}: the bounce light's ceiling {mib} MiB (default {} MiB)", nvf_rtgi_live::DEFAULT_CEILING >> 20);
            }
            None => bevy::log::warn!("{CEILING_AID}={text:?} is not a number of MiB within {CEILING_MIB:?}; the ceiling stays {} MiB", nvf_rtgi_live::DEFAULT_CEILING >> 20),
        }
    }
}

/// The aid's MiB, within [`CEILING_MIB`]; none otherwise.
pub(crate) fn ceiling_of(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok().filter(|m| CEILING_MIB.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ceiling's aid: MiB within 256..=4096, else none (the default stays).
    #[test]
    fn the_ceiling_aid_is_clamped() {
        assert_eq!(ceiling_of(" 1024 "), Some(1024));
        assert_eq!(ceiling_of("256"), Some(256));
        assert_eq!(ceiling_of("4096"), Some(4096));
        assert_eq!(ceiling_of("255"), None);
        assert_eq!(ceiling_of("4097"), None);
        assert_eq!(ceiling_of("1.5"), None);
        assert_eq!(ceiling_of("lots"), None);
    }
}
