//! Lifetime-segregated Vulkan VRAM pool allocator with `VK_EXT_memory_priority` /
//! `VK_EXT_pageable_device_local_memory` residency hints and per-domain telemetry.
//!
//! Splits GPU allocations into four segregated `gpu-allocator` pools so short-lived or
//! streamed world textures never pin or fragment permanent render-target or mega-buffer
//! memory blocks, and smaller texture blocks (16-32 MiB) can empty out and return
//! memory to the OS via `vkFreeMemory`.

use alloc::sync::Arc;
use alloc::vec::Vec;
use ash::{ext, vk};
use hashbrown::HashMap;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::AllocationSizes;

const MB: u64 = 1024 * 1024;

/// Lifetime / usage domain for a GPU memory allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum VramPoolKind {
    /// Color/depth/stencil render targets, shadow maps, and storage render targets.
    RenderTargets = 0,
    /// GPU-only buffers (vertex/index mega-buffers, uniforms, storage, BLAS/TLAS).
    Buffers = 1,
    /// Sampled-only world & UI textures (streamable, smaller reclaimable blocks).
    SampledTextures = 2,
    /// Host-visible upload/readback staging buffers.
    Staging = 3,
}

impl VramPoolKind {
    pub const ALL: [Self; 4] = [
        Self::RenderTargets,
        Self::Buffers,
        Self::SampledTextures,
        Self::Staging,
    ];

    /// Vulkan residency priority hint (`0.0..=1.0`, `VK_EXT_memory_priority`).
    pub const fn priority(self) -> f32 {
        match self {
            Self::RenderTargets => 1.0,
            Self::Buffers => 0.9,
            Self::SampledTextures => 0.5,
            Self::Staging => 0.25,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::RenderTargets => "RenderTargets",
            Self::Buffers => "Buffers",
            Self::SampledTextures => "SampledTextures",
            Self::Staging => "Staging",
        }
    }
}

/// Classify a Vulkan texture descriptor into its lifetime pool.
pub fn classify_texture_pool(usage: wgt::TextureUses) -> VramPoolKind {
    const RT_USES: wgt::TextureUses = wgt::TextureUses::COLOR_TARGET
        .union(wgt::TextureUses::DEPTH_STENCIL_WRITE)
        .union(wgt::TextureUses::STORAGE_READ_WRITE)
        .union(wgt::TextureUses::STORAGE_WRITE_ONLY);
    if usage.intersects(RT_USES) {
        VramPoolKind::RenderTargets
    } else {
        VramPoolKind::SampledTextures
    }
}

/// Classify a buffer's memory location into its lifetime pool.
pub fn classify_buffer_pool(location: gpu_allocator::MemoryLocation) -> VramPoolKind {
    match location {
        gpu_allocator::MemoryLocation::GpuOnly => VramPoolKind::Buffers,
        gpu_allocator::MemoryLocation::CpuToGpu
        | gpu_allocator::MemoryLocation::GpuToCpu
        | gpu_allocator::MemoryLocation::Unknown => VramPoolKind::Staging,
    }
}

/// Block sizing policy per segregated pool, derived from `wgt::MemoryHints`.
pub fn pool_allocation_sizes(
    kind: VramPoolKind,
    hints: &wgt::MemoryHints,
) -> gpu_allocator::AllocationSizes {
    let small = matches!(hints, wgt::MemoryHints::MemoryUsage);
    let (dev_min, dev_max, host_min, host_max) = match (kind, small) {
        // Render targets & shadow maps: medium blocks; giant 4K/MSAA targets fall back to dedicated
        // allocations that return directly to the driver on drop.
        (VramPoolKind::RenderTargets, false) => (32 * MB, 64 * MB, 4 * MB, 16 * MB),
        (VramPoolKind::RenderTargets, true) => (8 * MB, 32 * MB, 4 * MB, 8 * MB),
        // Buffers & mega-buffers: larger contiguous device blocks for low overhead.
        (VramPoolKind::Buffers, false) => (32 * MB, 128 * MB, 8 * MB, 32 * MB),
        (VramPoolKind::Buffers, true) => (8 * MB, 64 * MB, 4 * MB, 16 * MB),
        // Sampled world textures: small 16-32 MiB blocks so streaming/eviction actually empties
        // blocks and calls vkFreeMemory back to the OS instead of pinning 256 MiB blocks.
        (VramPoolKind::SampledTextures, false) => (16 * MB, 32 * MB, 4 * MB, 16 * MB),
        (VramPoolKind::SampledTextures, true) => (8 * MB, 16 * MB, 4 * MB, 8 * MB),
        // Host-visible staging/readback buffers.
        (VramPoolKind::Staging, false) => (8 * MB, 32 * MB, 8 * MB, 32 * MB),
        (VramPoolKind::Staging, true) => (4 * MB, 16 * MB, 4 * MB, 16 * MB),
    };
    gpu_allocator::AllocationSizes::new(dev_min, host_min)
        .with_max_device_memblock_size(dev_max)
        .with_max_host_memblock_size(host_max)
}

/// Snapshot of a single segregated VRAM pool.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VramPoolSnapshot {
    pub allocated_bytes: u64,
    pub reserved_bytes: u64,
    pub allocation_count: u64,
    pub block_count: u64,
    pub priority: f32,
}

impl VramPoolSnapshot {
    /// Unallocated slack inside reserved Vulkan memory blocks (`reserved - allocated`).
    pub fn slack_bytes(&self) -> u64 {
        self.reserved_bytes.saturating_sub(self.allocated_bytes)
    }
}

/// Full report across all segregated Vulkan VRAM pools.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VramPoolsReport {
    pub segregated: bool,
    pub memory_priority_enabled: bool,
    pub pageable_memory_enabled: bool,
    pub blocks_tagged_priority: u64,
    /// Dedicated Vulkan transfer queue family index, if opened by the device (Phase 4).
    pub transfer_queue_family: Option<u32>,
    pub render_targets: VramPoolSnapshot,
    pub buffers: VramPoolSnapshot,
    pub sampled_textures: VramPoolSnapshot,
    pub staging: VramPoolSnapshot,
}

impl VramPoolsReport {
    pub fn has_dedicated_transfer_queue(&self) -> bool {
        self.transfer_queue_family.is_some()
    }
    pub fn total_allocated_bytes(&self) -> u64 {
        self.render_targets.allocated_bytes
            + self.buffers.allocated_bytes
            + self.sampled_textures.allocated_bytes
            + self.staging.allocated_bytes
    }

    pub fn total_reserved_bytes(&self) -> u64 {
        self.render_targets.reserved_bytes
            + self.buffers.reserved_bytes
            + self.sampled_textures.reserved_bytes
            + self.staging.reserved_bytes
    }

    pub fn total_device_reserved_bytes(&self) -> u64 {
        self.render_targets.reserved_bytes
            + self.buffers.reserved_bytes
            + self.sampled_textures.reserved_bytes
    }
}

struct PoolSlot {
    allocator: gpu_allocator::vulkan::Allocator,
    /// Active sub-allocation count per `vk::DeviceMemory` handle so `vkSetDeviceMemoryPriorityEXT`
    /// is invoked once when a block first appears and cleaned up safely if the driver recycles
    /// the handle after `vkFreeMemory`.
    mem_refcounts: HashMap<vk::DeviceMemory, u32>,
    priority: f32,
}

/// Segregated Vulkan memory pool manager owned by `wgpu_hal::vulkan::Device`.
pub(super) struct VramPoolAllocator {
    segregated: bool,
    pools: [Mutex<PoolSlot>; 4],
    memory_priority_enabled: bool,
    pageable_fn: Option<ext::pageable_device_local_memory::Device>,
    blocks_tagged_priority: AtomicU64,
    transfer_queue_family: Option<u32>,
}

impl VramPoolAllocator {
    pub(super) fn new(
        instance: &ash::Instance,
        device: &ash::Device,
        physical_device: vk::PhysicalDevice,
        buffer_device_address: bool,
        memory_hints: &wgt::MemoryHints,
        memory_priority_enabled: bool,
        pageable_fn: Option<ext::pageable_device_local_memory::Device>,
        transfer_queue_family: Option<u32>,
    ) -> Result<Self, gpu_allocator::AllocationError> {
        let segregated = std::env::var("NVF_VRAM_POOLS")
            .ok()
            .as_deref()
            .map(str::trim)
            != Some("0");

        let legacy_sizes: gpu_allocator::AllocationSizes =
            AllocationSizes::from_memory_hints(memory_hints).into();

        let make_slot = |kind: VramPoolKind| -> Result<Mutex<PoolSlot>, gpu_allocator::AllocationError> {
            let allocation_sizes = if segregated {
                pool_allocation_sizes(kind, memory_hints)
            } else {
                legacy_sizes
            };
            let allocator = gpu_allocator::vulkan::Allocator::new(
                &gpu_allocator::vulkan::AllocatorCreateDesc {
                    instance: instance.clone(),
                    device: device.clone(),
                    physical_device,
                    debug_settings: Default::default(),
                    buffer_device_address,
                    allocation_sizes,
                },
            )?;
            Ok(Mutex::new(PoolSlot {
                allocator,
                mem_refcounts: HashMap::new(),
                priority: kind.priority(),
            }))
        };

        let pools = [
            make_slot(VramPoolKind::RenderTargets)?,
            make_slot(VramPoolKind::Buffers)?,
            make_slot(VramPoolKind::SampledTextures)?,
            make_slot(VramPoolKind::Staging)?,
        ];

        Ok(Self {
            segregated,
            pools,
            memory_priority_enabled,
            pageable_fn,
            blocks_tagged_priority: AtomicU64::new(0),
            transfer_queue_family,
        })
    }

    #[inline]
    fn slot_index(&self, kind: VramPoolKind) -> usize {
        if self.segregated {
            kind as usize
        } else {
            VramPoolKind::Buffers as usize
        }
    }

    pub(super) fn allocate(
        &self,
        kind: VramPoolKind,
        desc: &gpu_allocator::vulkan::AllocationCreateDesc<'_>,
    ) -> Result<gpu_allocator::vulkan::Allocation, gpu_allocator::AllocationError> {
        let mut slot = self.pools[self.slot_index(kind)].lock();
        let alloc = slot.allocator.allocate(desc)?;
        if let Some(ref pageable) = self.pageable_fn {
            let mem = unsafe { alloc.memory() };
            let prio = if self.segregated { slot.priority } else { 0.5 };
            let count = slot.mem_refcounts.entry(mem).or_insert(0);
            if *count == 0 {
                unsafe {
                    (pageable.fp().set_device_memory_priority_ext)(pageable.device(), mem, prio)
                };
                self.blocks_tagged_priority.fetch_add(1, Ordering::Relaxed);
            }
            *count += 1;
        }
        Ok(alloc)
    }

    pub(super) fn free(
        &self,
        kind: VramPoolKind,
        allocation: gpu_allocator::vulkan::Allocation,
    ) -> Result<(), gpu_allocator::AllocationError> {
        let mut slot = self.pools[self.slot_index(kind)].lock();
        let mem = unsafe { allocation.memory() };
        let res = slot.allocator.free(allocation);
        if self.pageable_fn.is_some() {
            if let hashbrown::hash_map::Entry::Occupied(mut e) = slot.mem_refcounts.entry(mem) {
                let c = e.get_mut();
                *c = c.saturating_sub(1);
                if *c == 0 {
                    e.remove();
                }
            }
        }
        res
    }

    /// Tag a dedicated (non-pool) `vk::DeviceMemory` handle with an explicit priority.
    pub(super) fn tag_dedicated_priority(&self, memory: vk::DeviceMemory, priority: f32) {
        if let Some(ref pageable) = self.pageable_fn {
            unsafe {
                (pageable.fp().set_device_memory_priority_ext)(
                    pageable.device(),
                    memory,
                    priority.clamp(0.0, 1.0),
                )
            };
            self.blocks_tagged_priority.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn generate_combined_report(&self) -> wgt::AllocatorReport {
        let mut allocations = Vec::new();
        let mut blocks = Vec::new();
        let mut total_allocated_bytes = 0u64;
        let mut total_reserved_bytes = 0u64;

        let iter_indices: &[usize] = if self.segregated { &[0, 1, 2, 3] } else { &[1] };
        for &idx in iter_indices {
            let r = self.pools[idx].lock().allocator.generate_report();
            let base_alloc_idx = allocations.len();
            total_allocated_bytes += r.total_allocated_bytes;
            total_reserved_bytes += r.total_capacity_bytes;
            allocations.extend(r.allocations.into_iter().map(|a| wgt::AllocationReport {
                name: a.name,
                offset: a.offset,
                size: a.size,
            }));
            blocks.extend(r.blocks.into_iter().map(|b| wgt::MemoryBlockReport {
                size: b.size,
                allocations: (b.allocations.start + base_alloc_idx)
                    ..(b.allocations.end + base_alloc_idx),
            }));
        }

        wgt::AllocatorReport {
            allocations,
            blocks,
            total_allocated_bytes,
            total_reserved_bytes,
        }
    }

    pub(super) fn vram_pools_report(&self) -> VramPoolsReport {
        let snap = |kind: VramPoolKind| -> VramPoolSnapshot {
            if !self.segregated && kind != VramPoolKind::Buffers {
                return VramPoolSnapshot {
                    priority: kind.priority(),
                    ..Default::default()
                };
            }
            let r = self.pools[kind as usize].lock().allocator.generate_report();
            VramPoolSnapshot {
                allocated_bytes: r.total_allocated_bytes,
                reserved_bytes: r.total_capacity_bytes,
                allocation_count: r.allocations.len() as u64,
                block_count: r.blocks.len() as u64,
                priority: kind.priority(),
            }
        };

        VramPoolsReport {
            segregated: self.segregated,
            memory_priority_enabled: self.memory_priority_enabled,
            pageable_memory_enabled: self.pageable_fn.is_some(),
            blocks_tagged_priority: self.blocks_tagged_priority.load(Ordering::Relaxed),
            transfer_queue_family: self.transfer_queue_family,
            render_targets: snap(VramPoolKind::RenderTargets),
            buffers: snap(VramPoolKind::Buffers),
            sampled_textures: snap(VramPoolKind::SampledTextures),
            staging: snap(VramPoolKind::Staging),
        }
    }
}

/// Telemetry snapshot for Phase 2 transient render-target memory aliasing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransientAliasStats {
    pub enabled: bool,
    pub virtual_bytes: u64,
    pub physical_bytes: u64,
    pub saved_bytes: u64,
    pub aliased_images: u32,
    pub slab_count: u32,
}

/// A single shared device-local `VkDeviceMemory` slab backing multiple non-overlapping
/// `VK_IMAGE_CREATE_ALIAS_BIT` transient render targets. Freed automatically only once the
/// last aliased `VkImage` holding an `Arc<TransientSlab>` has been destroyed.
pub(super) struct TransientSlab {
    pub(super) memory: vk::DeviceMemory,
    pub(super) size: u64,
    device: Arc<super::DeviceShared>,
}

impl Drop for TransientSlab {
    fn drop(&mut self) {
        unsafe {
            self.device.raw.free_memory(self.memory, None);
        }
    }
}

/// Shared Vulkan memory heap for Phase 2 transient render-target aliasing.
pub(super) struct TransientAliasHeap {
    enabled: bool,
    /// Active slab per Vulkan `memory_type_index`.
    slabs: Mutex<HashMap<u32, Arc<TransientSlab>>>,
    virtual_bytes: AtomicU64,
    aliased_images: AtomicU32,
}

impl TransientAliasHeap {
    pub(super) fn new() -> Self {
        let enabled = std::env::var("NVF_VRAM_TRANSIENT_ALIAS")
            .ok()
            .as_deref()
            .map(str::trim)
            != Some("0");
        Self {
            enabled,
            slabs: Mutex::new(HashMap::new()),
            virtual_bytes: AtomicU64::new(0),
            aliased_images: AtomicU32::new(0),
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    /// Ensure a shared device-local slab exists for `mem_type_index` with at least `needed_size`
    /// bytes (rounded up to 16 MiB granularity, min 32 MiB) and priority `1.0`.
    pub(super) fn ensure_slab(
        &self,
        device: &Arc<super::DeviceShared>,
        pools: &VramPoolAllocator,
        mem_type_index: u32,
        needed_size: u64,
    ) -> Result<Arc<TransientSlab>, crate::DeviceError> {
        let mut guard = self.slabs.lock();
        if let Some(existing) = guard.get(&mem_type_index) {
            if existing.size >= needed_size {
                return Ok(Arc::clone(existing));
            }
        }
        let step = 16 * MB;
        let alloc_size = needed_size.max(32 * MB).div_ceil(step) * step;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(alloc_size)
            .memory_type_index(mem_type_index);
        let memory = unsafe { device.raw.allocate_memory(&info, None) }
            .map_err(super::map_host_device_oom_err)?;
        pools.tag_dedicated_priority(memory, VramPoolKind::RenderTargets.priority());
        let slab = Arc::new(TransientSlab {
            memory,
            size: alloc_size,
            device: Arc::clone(device),
        });
        guard.insert(mem_type_index, Arc::clone(&slab));
        Ok(slab)
    }

    pub(super) fn record_virtual_footprint(&self, virtual_bytes: u64, aliased_images: u32) {
        self.virtual_bytes.store(virtual_bytes, Ordering::Relaxed);
        self.aliased_images.store(aliased_images, Ordering::Relaxed);
    }

    pub(super) fn stats(&self) -> TransientAliasStats {
        let guard = self.slabs.lock();
        let physical_bytes: u64 = guard.values().map(|s| s.size).sum();
        let slab_count = guard.len() as u32;
        drop(guard);
        let virtual_bytes = self.virtual_bytes.load(Ordering::Relaxed);
        let aliased_images = self.aliased_images.load(Ordering::Relaxed);
        TransientAliasStats {
            enabled: self.enabled,
            virtual_bytes,
            physical_bytes,
            saved_bytes: virtual_bytes.saturating_sub(physical_bytes),
            aliased_images,
            slab_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_usage_classifies_render_targets_vs_sampled() {
        assert_eq!(
            classify_texture_pool(wgt::TextureUses::RESOURCE | wgt::TextureUses::COPY_DST),
            VramPoolKind::SampledTextures
        );
        assert_eq!(
            classify_texture_pool(wgt::TextureUses::COLOR_TARGET | wgt::TextureUses::RESOURCE),
            VramPoolKind::RenderTargets
        );
        assert_eq!(
            classify_texture_pool(wgt::TextureUses::DEPTH_STENCIL_WRITE | wgt::TextureUses::RESOURCE),
            VramPoolKind::RenderTargets
        );
        assert_eq!(
            classify_texture_pool(wgt::TextureUses::STORAGE_READ_WRITE | wgt::TextureUses::RESOURCE),
            VramPoolKind::RenderTargets
        );
    }

    #[test]
    fn buffer_location_classifies_gpu_vs_staging() {
        assert_eq!(
            classify_buffer_pool(gpu_allocator::MemoryLocation::GpuOnly),
            VramPoolKind::Buffers
        );
        assert_eq!(
            classify_buffer_pool(gpu_allocator::MemoryLocation::CpuToGpu),
            VramPoolKind::Staging
        );
        assert_eq!(
            classify_buffer_pool(gpu_allocator::MemoryLocation::GpuToCpu),
            VramPoolKind::Staging
        );
    }

    #[test]
    fn pool_priorities_are_strictly_ordered() {
        assert!(VramPoolKind::RenderTargets.priority() > VramPoolKind::Buffers.priority());
        assert!(VramPoolKind::Buffers.priority() > VramPoolKind::SampledTextures.priority());
        assert!(VramPoolKind::SampledTextures.priority() > VramPoolKind::Staging.priority());
    }
}
