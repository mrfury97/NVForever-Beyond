//! Phase 2: FrameGraph-style transient render-target memory aliasing pool.
//!
//! Computes non-overlapping physical memory offsets across disjoint single-frame
//! render-pass groups (`ScreenSss`, `Shafts`, `PbrDof`, `PostGlow`) and binds
//! `VK_IMAGE_CREATE_ALIAS_BIT` textures into `wgpu_hal::vulkan::Device`'s shared
//! high-priority `TransientAliasHeap` slab.
//!
//! Disable via `NVF_VRAM_TRANSIENT_ALIAS=0` to fall back to standard Bevy `TextureCache`
//! for A/B verification.

use bevy::prelude::*;
use bevy::render::render_resource::{
    TextureAspect, TextureDescriptor, TextureFormat, TextureUsages, TextureView,
    TextureViewDescriptor,
};
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::{Render, RenderApp, RenderSystems};
use std::collections::HashMap;

/// Disjoint render-pass liveness groups on the main graphics queue.
///
/// Two groups whose `[first_pass, last_pass]` intervals do not overlap safely share
/// the same physical Vulkan memory slab (`VK_IMAGE_CREATE_ALIAS_BIT` + automatic
/// aliasing barrier on write entry in vendored `wgpu-hal/src/vulkan/command.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TransientPassGroup {
    /// Screen-space skin subsurface scattering (`sss/screen.rs` horizontal blur scratch).
    /// Runs right after `main_opaque_pass_3d`, dead before shafts / DoF / post.
    ScreenSss = 0,
    /// Light shafts quarter-res blur ping-pong (`shafts.rs`).
    Shafts = 1,
    /// Physically-based Depth of Field single-frame scratch targets (`pbr_dof.rs`).
    PbrDof = 2,
    /// Post-process bright-pass / glow ping-pong (`post.rs`).
    PostGlow = 3,
}

impl TransientPassGroup {
    /// Inclusive `(first_pass, last_pass)` execution interval inside a frame.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const fn interval(self) -> (u32, u32) {
        match self {
            Self::ScreenSss => (2, 3),
            Self::Shafts => (4, 4),
            Self::PbrDof => (5, 5),
            Self::PostGlow => (6, 6),
        }
    }
}

/// Pure liveness specification for one transient render target in the FrameGraph packer.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransientSlotSpec {
    pub id: u32,
    pub size_bytes: u64,
    pub alignment: u64,
    pub first_pass: u32,
    pub last_pass: u32,
}

/// Packed physical offsets and memory-savings summary produced by [`pack_transient_intervals`].
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransientAliasPlan {
    /// Physical slab byte offset assigned to each input spec (same order as input).
    pub offsets: Vec<u64>,
    pub virtual_bytes: u64,
    pub physical_bytes: u64,
    pub saved_bytes: u64,
}

/// Greedy first-fit FrameGraph interval-coloring allocator (Frostbite / UE5 RDG style).
///
/// Assigns each transient target the lowest aligned offset in a shared physical slab that
/// does not overlap any other target whose `[first_pass, last_pass]` interval intersects it.
#[cfg_attr(not(test), allow(dead_code))]
pub fn pack_transient_intervals(specs: &[TransientSlotSpec]) -> TransientAliasPlan {
    // Place largest targets first for tighter packing, then restore original input order.
    let mut order: Vec<usize> = (0..specs.len()).collect();
    order.sort_by(|&a, &b| {
        specs[b]
            .size_bytes
            .cmp(&specs[a].size_bytes)
            .then_with(|| specs[a].first_pass.cmp(&specs[b].first_pass))
    });

    // Placed blocks: (offset, end, first_pass, last_pass).
    let mut placed: Vec<(u64, u64, u32, u32)> = Vec::with_capacity(specs.len());
    let mut offsets = vec![0u64; specs.len()];
    let mut virtual_bytes = 0u64;
    let mut physical_bytes = 0u64;

    for idx in order {
        let s = specs[idx];
        virtual_bytes = virtual_bytes.saturating_add(s.size_bytes);
        if s.size_bytes == 0 {
            continue;
        }
        let align = s.alignment.max(1);
        // Gather physical byte ranges occupied by targets whose pass intervals intersect `s`.
        let mut conflicts: Vec<(u64, u64)> = placed
            .iter()
            .filter(|&&(_, _, fp, lp)| !(lp < s.first_pass || s.last_pass < fp))
            .map(|&(off, end, _, _)| (off, end))
            .collect();
        conflicts.sort_by_key(|&(off, _)| off);

        let mut candidate = 0u64;
        for (c_start, c_end) in conflicts {
            let aligned = candidate.div_ceil(align) * align;
            if aligned + s.size_bytes <= c_start {
                candidate = aligned;
                break;
            }
            if c_end > candidate {
                candidate = c_end;
            }
        }
        let final_off = candidate.div_ceil(align) * align;
        let final_end = final_off + s.size_bytes;
        offsets[idx] = final_off;
        placed.push((final_off, final_end, s.first_pass, s.last_pass));
        if final_end > physical_bytes {
            physical_bytes = final_end;
        }
    }

    TransientAliasPlan {
        offsets,
        virtual_bytes,
        physical_bytes,
        saved_bytes: virtual_bytes.saturating_sub(physical_bytes),
    }
}

/// Convert `wgpu::TextureUsages` into `wgpu::wgt::TextureUses` for Vulkan HAL creation.
fn map_wgpu_texture_uses(usage: TextureUsages, format: TextureFormat) -> wgpu::wgt::TextureUses {
    use wgpu::wgt::TextureUses as H;
    let mut out = H::empty();
    if usage.contains(TextureUsages::COPY_SRC) {
        out |= H::COPY_SRC;
    }
    if usage.contains(TextureUsages::COPY_DST) {
        out |= H::COPY_DST;
    }
    if usage.contains(TextureUsages::TEXTURE_BINDING) {
        out |= H::RESOURCE;
    }
    if usage.contains(TextureUsages::STORAGE_BINDING) {
        out |= H::STORAGE_READ_WRITE;
    }
    if usage.contains(TextureUsages::RENDER_ATTACHMENT) {
        if format.has_depth_aspect() || format.has_stencil_aspect() {
            out |= H::DEPTH_STENCIL_WRITE | H::DEPTH_STENCIL_READ;
        } else {
            out |= H::COLOR_TARGET;
        }
    }
    out
}

fn create_aspect_views(
    texture: &bevy::render::render_resource::Texture,
    format: TextureFormat,
) -> (Option<TextureView>, Option<TextureView>) {
    let depth_view = format.has_depth_aspect().then(|| {
        texture.create_view(&TextureViewDescriptor {
            aspect: TextureAspect::DepthOnly,
            ..default()
        })
    });
    let stencil_view = format.has_stencil_aspect().then(|| {
        texture.create_view(&TextureViewDescriptor {
            aspect: TextureAspect::StencilOnly,
            ..default()
        })
    });
    (depth_view, stencil_view)
}

/// Conservative Vulkan image alignment padding between consecutive sub-allocations inside
/// one pass group (256 KiB covers NVIDIA/AMD 64 KiB tiled image alignment with margin).
const GROUP_SLOT_ALIGN: u64 = 256 * 1024;

struct AliasedEntry {
    cached: CachedTexture,
    size_bytes: u64,
    offset: u64,
    frames_unused: u8,
    taken: bool,
}

/// Render-world cache of Vulkan-aliased transient render targets grouped by disjoint
/// [`TransientPassGroup`]s. Reuses created `VkImage` handles across frames (zero per-frame
/// allocation churn) while backing disjoint pass groups with the same physical VRAM slab.
#[derive(Resource, Default)]
pub struct TransientAliasCache {
    /// Cached aliased textures keyed by `(group, slot_index_in_group, descriptor)`.
    entries: HashMap<(TransientPassGroup, u8, TextureDescriptor<'static>), AliasedEntry>,
    /// Per-group byte cursor & slot counter for the current frame.
    group_cursor: [u64; 4],
    group_slot: [u8; 4],
    logged_once: bool,
}

impl TransientAliasCache {
    /// Acquire an aliased transient render target for `group`.
    ///
    /// Within one `group`, consecutive calls get disjoint byte offsets inside the shared
    /// slab; across different disjoint `group`s, cursors start at offset `0` so their
    /// physical VRAM overlaps. Falls back transparently to `fallback` if non-Vulkan or
    /// `NVF_VRAM_TRANSIENT_ALIAS=0`.
    pub fn get(
        &mut self,
        device: &RenderDevice,
        fallback: &mut TextureCache,
        group: TransientPassGroup,
        descriptor: TextureDescriptor<'static>,
    ) -> CachedTexture {
        let g = group as usize;
        let slot_idx = self.group_slot[g];
        let cursor_off = self.group_cursor[g];
        self.group_slot[g] = slot_idx.saturating_add(1);

        let key = (group, slot_idx, descriptor.clone());
        if let Some(entry) = self.entries.get_mut(&key) {
            if entry.offset == cursor_off {
                entry.taken = true;
                entry.frames_unused = 0;
                self.group_cursor[g] =
                    (entry.offset + entry.size_bytes).div_ceil(GROUP_SLOT_ALIGN) * GROUP_SLOT_ALIGN;
                return entry.cached.clone();
            }
        }

        // Try Vulkan aliased allocation via vendored wgpu-hal `TransientAliasHeap`.
        let created = unsafe {
            device
                .wgpu_device()
                .as_hal::<wgpu::hal::api::Vulkan>()
                .and_then(|hal_dev| {
                    if !hal_dev.transient_alias_enabled() {
                        return None;
                    }
                    let hal_desc = wgpu::hal::TextureDescriptor {
                        label: descriptor.label,
                        size: descriptor.size,
                        mip_level_count: descriptor.mip_level_count,
                        sample_count: descriptor.sample_count,
                        dimension: descriptor.dimension,
                        format: descriptor.format,
                        usage: map_wgpu_texture_uses(descriptor.usage, descriptor.format),
                        memory_flags: wgpu::hal::MemoryFlags::empty(),
                        view_formats: descriptor.view_formats.to_vec(),
                    };
                    hal_dev
                        .create_aliased_texture(&hal_desc, cursor_off)
                        .ok()
                })
        };

        let Some((hal_tex, aligned_off, req_size)) = created else {
            return fallback.get(device, descriptor);
        };

        let wgpu_tex = unsafe {
            device
                .wgpu_device()
                .create_texture_from_hal::<wgpu::hal::api::Vulkan>(
                    hal_tex,
                    &descriptor,
                    wgpu::wgt::TextureUses::UNINITIALIZED,
                )
        };
        let texture = bevy::render::render_resource::Texture::from(wgpu_tex);
        let default_view = texture.create_view(&TextureViewDescriptor::default());
        let (depth_view, stencil_view) = create_aspect_views(&texture, descriptor.format);
        let cached = CachedTexture {
            texture,
            default_view,
            depth_view,
            stencil_view,
        };
        self.group_cursor[g] =
            (aligned_off + req_size).div_ceil(GROUP_SLOT_ALIGN) * GROUP_SLOT_ALIGN;
        self.entries.insert(
            key,
            AliasedEntry {
                cached: cached.clone(),
                size_bytes: req_size,
                offset: aligned_off,
                frames_unused: 0,
                taken: true,
            },
        );
        cached
    }

    /// End-of-frame sweep: reset per-group cursors, drop stale unused aliased images, and
    /// publish live virtual/physical savings to `wgpu_hal::vulkan::Device`.
    pub fn end_frame(&mut self, device: &RenderDevice) {
        self.group_cursor = [0; 4];
        self.group_slot = [0; 4];

        let mut virtual_bytes = 0u64;
        let mut aliased_images = 0u32;
        self.entries.retain(|_, e| {
            if e.taken {
                e.taken = false;
                e.frames_unused = 0;
                virtual_bytes = virtual_bytes.saturating_add(e.size_bytes);
                aliased_images = aliased_images.saturating_add(1);
                true
            } else {
                e.frames_unused = e.frames_unused.saturating_add(1);
                e.frames_unused < 4
            }
        });

        if let Some(hal_dev) = unsafe { device.wgpu_device().as_hal::<wgpu::hal::api::Vulkan>() } {
            hal_dev.record_transient_alias_footprint(virtual_bytes, aliased_images);
            if !self.logged_once && aliased_images > 0 {
                self.logged_once = true;
                let st = hal_dev.transient_alias_stats();
                info!(
                    "vram transient aliasing: {} images, virtual {:.1} MB -> physical {:.1} MB (saved {:.1} MB, {} slab)",
                    st.aliased_images,
                    st.virtual_bytes as f64 / (1024.0 * 1024.0),
                    st.physical_bytes as f64 / (1024.0 * 1024.0),
                    st.saved_bytes as f64 / (1024.0 * 1024.0),
                    st.slab_count,
                );
            }
        }
    }
}

fn end_frame_transient_alias(mut cache: ResMut<TransientAliasCache>, device: Res<RenderDevice>) {
    cache.end_frame(&device);
}

pub struct VramTransientPlugin;

impl Plugin for VramTransientPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<TransientAliasCache>()
            .add_systems(Render, end_frame_transient_alias.in_set(RenderSystems::Cleanup));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disjoint_pass_groups_alias_at_offset_zero() {
        let specs = [
            TransientSlotSpec { id: 0, size_bytes: 16 * 1024 * 1024, alignment: 65536, first_pass: 2, last_pass: 3 },
            TransientSlotSpec { id: 1, size_bytes: 16 * 1024 * 1024, alignment: 65536, first_pass: 4, last_pass: 4 },
            TransientSlotSpec { id: 2, size_bytes: 12 * 1024 * 1024, alignment: 65536, first_pass: 5, last_pass: 5 },
            TransientSlotSpec { id: 3, size_bytes: 8 * 1024 * 1024, alignment: 65536, first_pass: 6, last_pass: 6 },
        ];
        let plan = pack_transient_intervals(&specs);
        assert_eq!(plan.offsets, vec![0, 0, 0, 0]);
        assert_eq!(plan.virtual_bytes, 52 * 1024 * 1024);
        assert_eq!(plan.physical_bytes, 16 * 1024 * 1024);
        assert_eq!(plan.saved_bytes, 36 * 1024 * 1024);
    }

    #[test]
    fn overlapping_intervals_never_share_physical_bytes() {
        let specs = [
            TransientSlotSpec { id: 0, size_bytes: 10 * 1024 * 1024, alignment: 65536, first_pass: 2, last_pass: 5 },
            TransientSlotSpec { id: 1, size_bytes: 6 * 1024 * 1024, alignment: 65536, first_pass: 3, last_pass: 4 },
            TransientSlotSpec { id: 2, size_bytes: 4 * 1024 * 1024, alignment: 65536, first_pass: 5, last_pass: 6 },
        ];
        let plan = pack_transient_intervals(&specs);
        // 0 overlaps both 1 and 2; 1 and 2 do NOT overlap each other -> 1 and 2 can share memory above 0!
        assert_eq!(plan.offsets[0], 0);
        assert_eq!(plan.offsets[1], 10 * 1024 * 1024);
        assert_eq!(plan.offsets[2], 10 * 1024 * 1024);
        assert_eq!(plan.physical_bytes, 16 * 1024 * 1024);
        assert_eq!(plan.saved_bytes, 4 * 1024 * 1024);
    }

    #[test]
    fn alignment_is_strictly_honored() {
        let specs = [
            TransientSlotSpec { id: 0, size_bytes: 1000, alignment: 262144, first_pass: 1, last_pass: 2 },
            TransientSlotSpec { id: 1, size_bytes: 2000, alignment: 65536, first_pass: 1, last_pass: 2 },
        ];
        let plan = pack_transient_intervals(&specs);
        for (spec, &off) in specs.iter().zip(plan.offsets.iter()) {
            assert_eq!(off % spec.alignment, 0);
        }
        // Larger slot (id=1) placed at 0; smaller slot (id=0) must align up to 262144.
        assert_eq!(plan.offsets[1], 0);
        assert_eq!(plan.offsets[0], 262144);
        assert_eq!(plan.physical_bytes, 262144 + 1000);
    }

    #[test]
    fn built_in_pass_groups_are_pairwise_disjoint() {
        let groups = [
            TransientPassGroup::ScreenSss,
            TransientPassGroup::Shafts,
            TransientPassGroup::PbrDof,
            TransientPassGroup::PostGlow,
        ];
        for i in 0..groups.len() {
            for j in (i + 1)..groups.len() {
                let (a0, a1) = groups[i].interval();
                let (b0, b1) = groups[j].interval();
                assert!(a1 < b0 || b1 < a0, "{:?} overlaps {:?}", groups[i], groups[j]);
            }
        }
    }
}
