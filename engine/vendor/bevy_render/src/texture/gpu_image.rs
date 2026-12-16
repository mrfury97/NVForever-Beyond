use crate::{
    render_asset::{AssetExtractionError, PrepareAssetError, RenderAsset},
    render_resource::{DefaultImageSampler, Sampler, SamplerId, Texture, TextureView, WeakSampler},
    renderer::{RenderDevice, RenderQueue},
};
use bevy_asset::{AssetId, RenderAssetUsages};
use bevy_ecs::system::{Local, SystemParamItem, lifetimeless::SRes};
use bevy_image::{Image, ImageSampler};
use bevy_log::warn;
use bevy_math::{AspectRatio, UVec2};
use bevy_platform::collections::HashMap;
use wgpu::{
    AddressMode, CompareFunction, Extent3d, FilterMode, MipmapFilterMode, SamplerBorderColor,
    SamplerDescriptor, TexelCopyBufferLayout, TextureFormat, TextureUsages,
};
use wgpu_types::{TextureDescriptor, TextureViewDescriptor};

/// Semantic key for deduplicating [`Sampler`] objects created by [`GpuImage::prepare_asset`].
///
/// Without deduplication, every [`Image`] with [`ImageSampler::Descriptor`] creates a distinct
/// `VkSampler` and [`SamplerId`], overflowing `SAMPLER_BINDLESS_LIMIT` and causing bindless
/// material allocators to spill into many slabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SamplerCacheKey {
    address_mode_u: AddressMode,
    address_mode_v: AddressMode,
    address_mode_w: AddressMode,
    mag_filter: FilterMode,
    min_filter: FilterMode,
    mipmap_filter: MipmapFilterMode,
    lod_min_clamp_bits: u32,
    lod_max_clamp_bits: u32,
    compare: Option<CompareFunction>,
    anisotropy_clamp: u16,
    border_color: Option<SamplerBorderColor>,
}

impl SamplerCacheKey {
    #[inline]
    fn from_wgpu(desc: &SamplerDescriptor<'_>) -> Self {
        Self {
            address_mode_u: desc.address_mode_u,
            address_mode_v: desc.address_mode_v,
            address_mode_w: desc.address_mode_w,
            mag_filter: desc.mag_filter,
            min_filter: desc.min_filter,
            mipmap_filter: desc.mipmap_filter,
            lod_min_clamp_bits: desc.lod_min_clamp.to_bits(),
            lod_max_clamp_bits: desc.lod_max_clamp.to_bits(),
            compare: desc.compare,
            anisotropy_clamp: desc.anisotropy_clamp,
            border_color: desc.border_color,
        }
    }
}

/// Weak entries are scoped to the active default sampler's device epoch. The
/// GPU sampler drops as soon as its last owner drops, even between preparations.
#[derive(Default)]
pub struct GpuImageSamplerCache {
    device_epoch: Option<SamplerId>,
    samplers: HashMap<SamplerCacheKey, WeakSampler>,
    prune_at: usize,
}

impl GpuImageSamplerCache {
    fn get_or_create(
        &mut self,
        epoch: SamplerId,
        render_device: &RenderDevice,
        wgpu_desc: &SamplerDescriptor<'_>,
    ) -> Sampler {
        if self.device_epoch != Some(epoch) {
            self.samplers.clear();
            self.device_epoch = Some(epoch);
            self.prune_at = 64;
        }
        let key = SamplerCacheKey::from_wgpu(wgpu_desc);
        if let Some(sampler) = self.samplers.get(&key).and_then(WeakSampler::upgrade) {
            return sampler;
        }
        // Bound the dead descriptor metadata without scanning all live
        // descriptors for each image unload or cache miss.
        if self.samplers.len() >= self.prune_at {
            self.samplers.retain(|_, sampler| sampler.is_live());
            self.prune_at = self.samplers.len().saturating_mul(2).max(64);
        }
        let sampler = render_device.create_sampler(wgpu_desc);
        self.samplers.insert(key, sampler.downgrade());
        sampler
    }
}

/// The GPU-representation of an [`Image`].
/// Consists of the [`Texture`], its [`TextureView`] and the corresponding [`Sampler`], and the texture's size.
#[derive(Debug, Clone)]
pub struct GpuImage {
    pub texture: Texture,
    pub texture_view: TextureView,
    pub sampler: Sampler,
    pub texture_descriptor: TextureDescriptor<Option<&'static str>, &'static [TextureFormat]>,
    pub texture_view_descriptor: Option<TextureViewDescriptor<Option<&'static str>>>,
    pub had_data: bool,
}

impl RenderAsset for GpuImage {
    type SourceAsset = Image;
    type Param = (
        SRes<RenderDevice>,
        SRes<RenderQueue>,
        SRes<DefaultImageSampler>,
        Local<'static, GpuImageSamplerCache>,
    );

    #[inline]
    fn asset_usage(image: &Self::SourceAsset) -> RenderAssetUsages {
        image.asset_usage
    }

    fn take_gpu_data(
        source: &mut Self::SourceAsset,
        previous_gpu_asset: Option<&Self>,
    ) -> Result<Self::SourceAsset, AssetExtractionError> {
        let data = source.data.take();

        // check if this image originally had data and no longer does, that implies it
        // has already been extracted
        let valid_upload = data.is_some() || previous_gpu_asset.is_none_or(|prev| !prev.had_data);

        valid_upload
            .then(|| Self::SourceAsset {
                data,
                ..source.clone()
            })
            .ok_or(AssetExtractionError::AlreadyExtracted)
    }

    #[inline]
    fn byte_len(image: &Self::SourceAsset) -> Option<usize> {
        image.data.as_ref().map(Vec::len)
    }

    /// NVForever texture view swap: an image replaced in place (a texture reloaded
    /// at another size under the same handle) keeps drawing its previous texture
    /// while the upload budget defers the new one, instead of having no
    /// `GpuImage` for a frame or more, which made every material prepared in the
    /// gap wait and its meshes vanish.
    #[inline]
    fn keep_previous_while_deferred() -> bool {
        true
    }

    /// Converts the extracted image into a [`GpuImage`].
    fn prepare_asset(
        image: Self::SourceAsset,
        _: AssetId<Self::SourceAsset>,
        (render_device, render_queue, default_sampler, sampler_cache): &mut SystemParamItem<
            Self::Param,
        >,
        previous_asset: Option<&Self>,
    ) -> Result<Self, PrepareAssetError<Self::SourceAsset>> {
        let had_data = image.data.is_some();
        let texture = if let Some(prev) = previous_asset
            && prev.texture_descriptor == image.texture_descriptor
            && (!had_data
                || prev
                    .texture_descriptor
                    .usage
                    .contains(TextureUsages::COPY_DST))
            && let Some(block_bytes) = image.texture_descriptor.format.block_copy_size(None)
        {
            if let Some(ref data) = image.data {
                let (block_width, block_height) =
                    image.texture_descriptor.format.block_dimensions();

                // queue copy
                render_queue.write_texture(
                    prev.texture.as_image_copy(),
                    data,
                    TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(image.width() / block_width * block_bytes),
                        rows_per_image: Some(image.height() / block_height),
                    },
                    image.texture_descriptor.size,
                );
            }

            if !image.copy_on_resize {
                // TODO else could clear here? probably not necessary as textures without data are only useful as render
                // targets and will normally be overwritten immediately anyway
            }

            // reuse previous texture
            prev.texture.clone()
        } else if let Some(ref data) = image.data {
            render_device.create_texture_with_data(
                render_queue,
                &image.texture_descriptor,
                image.data_order,
                data,
            )
        } else {
            let new_texture = render_device.create_texture(&image.texture_descriptor);
            if image.copy_on_resize {
                if let Some(previous) = previous_asset {
                    let mut command_encoder =
                        render_device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("copy_image_on_resize"),
                        });
                    let copy_size = Extent3d {
                        width: image
                            .texture_descriptor
                            .size
                            .width
                            .min(previous.texture_descriptor.size.width),
                        height: image
                            .texture_descriptor
                            .size
                            .height
                            .min(previous.texture_descriptor.size.height),
                        depth_or_array_layers: image
                            .texture_descriptor
                            .size
                            .depth_or_array_layers
                            .min(previous.texture_descriptor.size.depth_or_array_layers),
                    };

                    command_encoder.copy_texture_to_texture(
                        previous.texture.as_image_copy(),
                        new_texture.as_image_copy(),
                        copy_size,
                    );
                    render_queue.submit([command_encoder.finish()]);
                } else {
                    warn!("No previous asset to copy from for image: {:?}", image);
                }
            }
            new_texture
        };

        let texture_view = if let Some(prev) = previous_asset.as_ref()
            && prev.texture_descriptor == image.texture_descriptor
            && prev
                .texture_descriptor
                .usage
                .contains(TextureUsages::COPY_DST)
            && prev.texture_view_descriptor == image.texture_view_descriptor
        {
            prev.texture_view.clone()
        } else {
            image
                .texture_view_descriptor
                .as_ref()
                .map(|desc| texture.create_view(desc))
                .unwrap_or_else(|| texture.create_view(&TextureViewDescriptor::default()))
        };
        let sampler = match image.sampler {
            ImageSampler::Default => (***default_sampler).clone(),
            ImageSampler::Descriptor(descriptor) => {
                let wgpu_desc = descriptor.as_wgpu();
                sampler_cache.get_or_create(default_sampler.id(), render_device, &wgpu_desc)
            }
        };

        Ok(GpuImage {
            texture,
            texture_view,
            sampler,
            texture_descriptor: image.texture_descriptor,
            texture_view_descriptor: image.texture_view_descriptor,
            had_data,
        })
    }
}

impl GpuImage {
    /// Returns the aspect ratio (width / height) of a 2D image.
    #[inline]
    pub fn aspect_ratio(&self) -> AspectRatio {
        AspectRatio::try_from_pixels(
            self.texture_descriptor.size.width,
            self.texture_descriptor.size.height,
        )
        .expect(
            "Failed to calculate aspect ratio: Image dimensions must be positive, non-zero values",
        )
    }

    /// Returns the size of a 2D image.
    #[inline]
    pub fn size_2d(&self) -> UVec2 {
        UVec2::new(
            self.texture_descriptor.size.width,
            self.texture_descriptor.size.height,
        )
    }

    /// Gets the view format of this image.
    /// If the view format is not explicitly provided, falls back to the base image format
    #[inline]
    pub fn view_format(&self) -> TextureFormat {
        self.texture_view_descriptor
            .as_ref()
            .and_then(|view_desc| view_desc.format)
            .unwrap_or(self.texture_descriptor.format)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_cache_key_ignores_label_and_tracks_all_fields() {
        let base = SamplerDescriptor {
            label: Some("tex_a"),
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            lod_min_clamp: 0.0,
            lod_max_clamp: 32.0,
            compare: None,
            anisotropy_clamp: 16,
            border_color: None,
        };
        let same_other_label = SamplerDescriptor {
            label: Some("tex_b"),
            ..base
        };
        assert_eq!(
            SamplerCacheKey::from_wgpu(&base),
            SamplerCacheKey::from_wgpu(&same_other_label)
        );

        let variants = [
            SamplerDescriptor {
                address_mode_u: AddressMode::MirrorRepeat,
                ..base
            },
            SamplerDescriptor {
                address_mode_v: AddressMode::Repeat,
                ..base
            },
            SamplerDescriptor {
                address_mode_w: AddressMode::Repeat,
                ..base
            },
            SamplerDescriptor {
                mag_filter: FilterMode::Nearest,
                ..base
            },
            SamplerDescriptor {
                min_filter: FilterMode::Nearest,
                ..base
            },
            SamplerDescriptor {
                mipmap_filter: MipmapFilterMode::Nearest,
                ..base
            },
            SamplerDescriptor {
                lod_min_clamp: 1.0,
                ..base
            },
            SamplerDescriptor {
                lod_max_clamp: 16.0,
                ..base
            },
            SamplerDescriptor {
                compare: Some(CompareFunction::LessEqual),
                ..base
            },
            SamplerDescriptor {
                anisotropy_clamp: 4,
                ..base
            },
            SamplerDescriptor {
                border_color: Some(SamplerBorderColor::OpaqueBlack),
                ..base
            },
        ];
        let base_key = SamplerCacheKey::from_wgpu(&base);
        for variant in variants {
            assert_ne!(base_key, SamplerCacheKey::from_wgpu(&variant));
        }
    }

    #[test]
    fn sampler_cache_releases_unloaded_images_and_keeps_shared_samplers() {
        use crate::render_asset::RenderAssets;
        use bevy_ecs::{system::SystemState, world::World};
        use bevy_image::ImageSamplerDescriptor;

        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = RenderDevice::from(device);
        let default_sampler =
            DefaultImageSampler(device.create_sampler(&SamplerDescriptor::default()));
        let mut world = World::new();
        world.insert_resource(device);
        world.insert_resource(RenderQueue::new(queue));
        world.insert_resource(default_sampler);
        let mut state = SystemState::<<GpuImage as RenderAsset>::Param>::new(&mut world);
        let mut render_assets = RenderAssets::<GpuImage>::default();
        let images = bevy_asset::Assets::<Image>::default();
        let first = images.reserve_handle();
        let second = images.reserve_handle();
        let descriptor = ImageSamplerDescriptor::linear();
        let image = || Image {
            sampler: ImageSampler::Descriptor(descriptor.clone()),
            ..Image::default()
        };

        for id in [first.id(), second.id()] {
            let prepared =
                GpuImage::prepare_asset(image(), id, &mut state.get_mut(&mut world).unwrap(), None)
                    .expect("the noop renderer prepares the image");
            render_assets.insert(id, prepared);
        }
        let sampler = &render_assets.get(first.id()).unwrap().sampler;
        let first_id = sampler.id();
        let weak = sampler.downgrade();
        assert_eq!(
            first_id,
            render_assets.get(second.id()).unwrap().sampler.id()
        );

        // Match prepare_assets' unload order: the render asset drops first.
        drop(render_assets.remove(first.id()));
        GpuImage::unload_asset(first.id(), &mut state.get_mut(&mut world).unwrap());
        assert_eq!(weak.upgrade().unwrap().id(), first_id);
        drop(render_assets.remove(second.id()));
        GpuImage::unload_asset(second.id(), &mut state.get_mut(&mut world).unwrap());
        assert!(weak.upgrade().is_none());

        let prepared = GpuImage::prepare_asset(
            image(),
            first.id(),
            &mut state.get_mut(&mut world).unwrap(),
            None,
        )
        .expect("a later image can recreate the sampler");
        assert_ne!(prepared.sampler.id(), first_id);
    }

    /// NVForever texture view swap: an image replaced at another size keeps its
    /// previous `GpuImage` while the upload budget defers the new one, and the
    /// queued upload replaces it.
    #[test]
    fn a_deferred_image_keeps_its_previous_gpu_image_until_the_new_one_is_prepared() {
        use crate::render_asset::{
            prepare_assets, ExtractedAssets, PrepareNextFrameAssets,
            RenderAssetBytesPerFrameLimiter, RenderAssets,
        };
        use bevy_ecs::{system::RunSystemOnce, world::World};
        use wgpu::TextureDimension;

        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = RenderDevice::from(device);
        let default_sampler =
            DefaultImageSampler(device.create_sampler(&SamplerDescriptor::default()));
        let mut world = World::new();
        world.insert_resource(device);
        world.insert_resource(RenderQueue::new(queue));
        world.insert_resource(default_sampler);
        world.init_resource::<ExtractedAssets<GpuImage>>();
        world.init_resource::<RenderAssets<GpuImage>>();
        world.init_resource::<PrepareNextFrameAssets<GpuImage>>();
        world.insert_resource(RenderAssetBytesPerFrameLimiter {
            max_bytes: Some(1),
            bytes_written: Default::default(),
        });
        let images = bevy_asset::Assets::<Image>::default();
        let id = images.reserve_handle().id();
        let image = |side: u32| {
            Image::new_fill(
                Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                &[255, 255, 255, 255],
                TextureFormat::Rgba8Unorm,
                RenderAssetUsages::RENDER_WORLD,
            )
        };
        // One frame: the budget starts at `spent` bytes, the extraction brings
        // `extracted` (as `extract_render_asset` fills the lists).
        let frame = |world: &mut World, spent: usize, extracted: Option<Image>| {
            world
                .resource::<RenderAssetBytesPerFrameLimiter>()
                .bytes_written
                .store(spent, core::sync::atomic::Ordering::Relaxed);
            {
                let mut assets = world.resource_mut::<ExtractedAssets<GpuImage>>();
                assets.added.clear();
                if let Some(image) = extracted {
                    assets.extracted.push((id, image));
                    assets.added.insert(id);
                }
            }
            world
                .run_system_once(prepare_assets::<GpuImage>)
                .expect("prepare_assets runs");
        };
        let side = |world: &World| {
            world
                .resource::<RenderAssets<GpuImage>>()
                .get(id)
                .map(|gpu| gpu.texture_descriptor.size.width)
        };

        frame(&mut world, 0, Some(image(1)));
        assert_eq!(side(&world), Some(1));
        // The budget is spent: the 2 x 2 version waits, the 1 x 1 one stays.
        frame(&mut world, 1, Some(image(2)));
        assert_eq!(side(&world), Some(1));
        frame(&mut world, 1, None);
        assert_eq!(side(&world), Some(1));
        // Budget again: the queued version replaces it.
        frame(&mut world, 0, None);
        assert_eq!(side(&world), Some(2));
    }

    #[test]
    fn sampler_cache_prunes_dead_descriptors_and_flushes_on_device_recovery() {
        let (device, _) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let device = RenderDevice::from(device);
        let epoch = SamplerId::new();
        let mut cache = GpuImageSamplerCache::default();
        let descriptor = SamplerDescriptor::default();
        let shared = cache.get_or_create(epoch, &device, &descriptor);
        for i in 1..200 {
            let unique = SamplerDescriptor {
                lod_max_clamp: f32::from(i as u16) / 16.0,
                ..descriptor
            };
            drop(cache.get_or_create(epoch, &device, &unique));
        }
        assert!(cache.samplers.len() <= 64);
        assert_eq!(
            cache.get_or_create(epoch, &device, &descriptor).id(),
            shared.id()
        );
        let fresh = cache.get_or_create(SamplerId::new(), &device, &descriptor);
        assert_ne!(fresh.id(), shared.id());
        assert_eq!(cache.samplers.len(), 1);
    }
}
