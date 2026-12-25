//! Code Mods 0.3.1 PBR material extension, mipmap chain generator, and shared
//! glTF asset cache (`A1` + `B1` v0.3.1 + `C5` diagnostics).

use bevy::asset::{embedded_asset, RenderAssetUsages};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::Affine2;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use std::collections::BTreeMap;
use std::sync::LazyLock;

const CODEMOD_PBR_SHADER: &str = "embedded://nvforever/codemod_pbr.wesl";

pub type CodemodPbrMaterial = ExtendedMaterial<StandardMaterial, CodemodPbrExt>;

pub type CodemodGltfCacheParams<'w> = (
    Option<ResMut<'w, Assets<CodemodPbrMaterial>>>,
    Option<ResMut<'w, CodemodAssetCache>>,
    Option<ResMut<'w, Assets<SkinnedMeshInverseBindposes>>>,
);

/// Uniform data for per-slot `KHR_texture_transform`, `normalTexture.scale`,
/// and `occlusionTexture.strength` when a glTF material diverges from Bevy's
/// single shared `StandardMaterial::uv_transform` or unit normal/occlusion factors.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, Reflect)]
pub struct CodemodPbrUniform {
    pub normal_uv0: Vec4,
    pub normal_uv1: Vec4,
    pub mr_uv0: Vec4,
    pub mr_uv1: Vec4,
    pub occlusion_uv0: Vec4,
    pub occlusion_uv1: Vec4,
    pub emissive_uv0: Vec4,
    pub emissive_uv1: Vec4,
    pub scalars: Vec4,
}

impl CodemodPbrUniform {
    pub fn pack_slot(affine: Affine2, uv_channel: u32) -> (Vec4, Vec4) {
        let c0 = affine.matrix2.x_axis;
        let c1 = affine.matrix2.y_axis;
        let t = affine.translation;
        (
            Vec4::new(c0.x, c0.y, c1.x, c1.y),
            Vec4::new(t.x, t.y, uv_channel as f32, 0.0),
        )
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default, PartialEq)]
pub struct CodemodPbrExt {
    #[uniform(100)]
    pub params: CodemodPbrUniform,
}

impl MaterialExtension for CodemodPbrExt {
    fn fragment_shader() -> ShaderRef {
        CODEMOD_PBR_SHADER.into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        CODEMOD_PBR_SHADER.into()
    }
}

fn sync_import_limits(settings: Option<Res<crate::codemod_gltf::budget::AssetBudget>>, mut cache: ResMut<CodemodAssetCache>) {
    if let Some(settings) = settings.filter(|s| s.is_changed()) {
        cache.limits = settings.effective();
    }
}

pub struct CodemodPbrPlugin;

impl Plugin for CodemodPbrPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "codemod_pbr.wesl");
        app.add_plugins(MaterialPlugin::<CodemodPbrMaterial>::default())
            .init_resource::<CodemodAssetCache>()
            .add_systems(PreUpdate, sync_import_limits);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MipKind {
    NoMips,
    ColorSrgb,
    AlphaMask { cutoff_u8: u8 },
    NormalMap,
    LinearData,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GltfSamplerKey {
    pub mag_linear: bool,
    pub min_linear: bool,
    pub mip_linear: bool,
    pub generate_mips: bool,
    pub wrap_u: u32,
    pub wrap_v: u32,
}

impl Default for GltfSamplerKey {
    fn default() -> Self {
        Self {
            mag_linear: true,
            min_linear: true,
            mip_linear: true,
            generate_mips: true,
            wrap_u: 10497, // REPEAT
            wrap_v: 10497, // REPEAT
        }
    }
}

impl GltfSamplerKey {
    pub fn legacy() -> Self {
        Self {
            generate_mips: false,
            ..Self::default()
        }
    }

    pub fn to_image_sampler(self) -> ImageSampler {
        let addr = |wrap: u32| match wrap {
            33071 => ImageAddressMode::ClampToEdge,
            33648 => ImageAddressMode::MirrorRepeat,
            _ => ImageAddressMode::Repeat,
        };
        let mag_filter = if self.mag_linear {
            ImageFilterMode::Linear
        } else {
            ImageFilterMode::Nearest
        };
        let min_filter = if self.min_linear {
            ImageFilterMode::Linear
        } else {
            ImageFilterMode::Nearest
        };
        let mipmap_filter = if self.mip_linear {
            ImageFilterMode::Linear
        } else {
            ImageFilterMode::Nearest
        };
        ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: addr(self.wrap_u),
            address_mode_v: addr(self.wrap_v),
            mag_filter,
            min_filter,
            mipmap_filter,
            ..ImageSamplerDescriptor::linear()
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImageRoleKey {
    pub image_idx: usize,
    pub is_srgb: bool,
    pub mip_kind: MipKind,
    pub sampler: GltfSamplerKey,
}

#[derive(Clone)]
pub struct DecodedRawRgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

static SRGB_TO_LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    let mut lut = [0.0_f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let u = i as f32 / 255.0;
        *slot = if u <= 0.04045 {
            u / 12.92
        } else {
            ((u + 0.055) / 1.055).powf(2.4)
        };
    }
    lut
});

#[inline]
fn linear_to_srgb_u8(l: f32) -> u8 {
    let c = l.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Build a Bevy [`Image`] from decoded base RGBA8 bytes, generating a full mipmap
/// chain down to 1×1 when `mip_kind != MipKind::NoMips && sampler.generate_mips`.
pub fn build_mipmapped_gltf_image(
    raw: &DecodedRawRgba,
    is_srgb: bool,
    mip_kind: MipKind,
    sampler: GltfSamplerKey,
) -> Result<Image, String> {
    let w = raw.width;
    let h = raw.height;
    let expected_base = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "glTF image pixel count overflow".to_owned())?;
    if raw.rgba.len() != expected_base {
        return Err("glTF raw RGBA buffer length mismatch".into());
    }

    let format = if is_srgb {
        TextureFormat::Rgba8UnormSrgb
    } else {
        TextureFormat::Rgba8Unorm
    };
    let wants_mips = mip_kind != MipKind::NoMips && sampler.generate_mips;
    let mip_count: u32 = if wants_mips {
        32 - w.max(h).leading_zeros()
    } else {
        1
    };

    let mut total_bytes: usize = 0;
    for level in 0..mip_count {
        let lw = (w >> level).max(1) as usize;
        let lh = (h >> level).max(1) as usize;
        total_bytes = total_bytes
            .checked_add(lw * lh * 4)
            .ok_or_else(|| "glTF mip chain size overflow".to_owned())?;
    }

    let mut data = Vec::with_capacity(total_bytes);
    data.extend_from_slice(&raw.rgba);

    if mip_count > 1 {
        let srgb_lut = &*SRGB_TO_LINEAR;
        let target_alpha_cov: f32 = match mip_kind {
            MipKind::AlphaMask { cutoff_u8 } => {
                let passing = raw
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|px| px[3] >= cutoff_u8)
                    .count();
                passing as f32 / (w as usize * h as usize).max(1) as f32
            }
            _ => 0.0,
        };

        let mut prev_w = w;
        let mut prev_h = h;
        let mut prev_buf = raw.rgba.clone();

        for _level in 1..mip_count {
            let next_w = (prev_w / 2).max(1);
            let next_h = (prev_h / 2).max(1);
            let mut next_buf = vec![0_u8; next_w as usize * next_h as usize * 4];
            let mut alpha_floats: Vec<f32> = if matches!(mip_kind, MipKind::AlphaMask { .. }) {
                Vec::with_capacity(next_w as usize * next_h as usize)
            } else {
                Vec::new()
            };

            let odd_w = prev_w > 1 && !prev_w.is_multiple_of(2);
            let odd_h = prev_h > 1 && !prev_h.is_multiple_of(2);

            for dy in 0..next_h {
                let sy0 = dy * 2;
                let tap_y = if prev_h == 1 {
                    1
                } else if odd_h && dy + 1 == next_h {
                    3
                } else {
                    2
                };
                for dx in 0..next_w {
                    let sx0 = dx * 2;
                    let tap_x = if prev_w == 1 {
                        1
                    } else if odd_w && dx + 1 == next_w {
                        3
                    } else {
                        2
                    };
                    let dst_idx = (dy as usize * next_w as usize + dx as usize) * 4;
                    let count = (tap_x * tap_y) as f32;

                    match mip_kind {
                        MipKind::NormalMap => {
                            let mut nx = 0.0_f32;
                            let mut ny = 0.0_f32;
                            let mut nz = 0.0_f32;
                            for oy in 0..tap_y {
                                let py = (sy0 + oy).min(prev_h - 1) as usize;
                                for ox in 0..tap_x {
                                    let px = (sx0 + ox).min(prev_w - 1) as usize;
                                    let si = (py * prev_w as usize + px) * 4;
                                    nx += prev_buf[si] as f32 / 255.0 * 2.0 - 1.0;
                                    ny += prev_buf[si + 1] as f32 / 255.0 * 2.0 - 1.0;
                                    nz += prev_buf[si + 2] as f32 / 255.0 * 2.0 - 1.0;
                                }
                            }
                            let v = Vec3::new(nx, ny, nz).normalize_or(Vec3::Z);
                            next_buf[dst_idx] =
                                ((v.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                            next_buf[dst_idx + 1] =
                                ((v.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                            next_buf[dst_idx + 2] =
                                ((v.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                            next_buf[dst_idx + 3] = 255;
                        }
                        MipKind::ColorSrgb | MipKind::AlphaMask { .. } => {
                            let mut r = 0.0_f32;
                            let mut g = 0.0_f32;
                            let mut b = 0.0_f32;
                            let mut a = 0.0_f32;
                            for oy in 0..tap_y {
                                let py = (sy0 + oy).min(prev_h - 1) as usize;
                                for ox in 0..tap_x {
                                    let px = (sx0 + ox).min(prev_w - 1) as usize;
                                    let si = (py * prev_w as usize + px) * 4;
                                    r += srgb_lut[prev_buf[si] as usize];
                                    g += srgb_lut[prev_buf[si + 1] as usize];
                                    b += srgb_lut[prev_buf[si + 2] as usize];
                                    a += prev_buf[si + 3] as f32;
                                }
                            }
                            next_buf[dst_idx] = linear_to_srgb_u8(r / count);
                            next_buf[dst_idx + 1] = linear_to_srgb_u8(g / count);
                            next_buf[dst_idx + 2] = linear_to_srgb_u8(b / count);
                            let avg_a = a / count;
                            next_buf[dst_idx + 3] = avg_a.round().clamp(0.0, 255.0) as u8;
                            if matches!(mip_kind, MipKind::AlphaMask { .. }) {
                                alpha_floats.push(avg_a);
                            }
                        }
                        MipKind::LinearData | MipKind::NoMips => {
                            let mut r = 0.0_f32;
                            let mut g = 0.0_f32;
                            let mut b = 0.0_f32;
                            let mut a = 0.0_f32;
                            for oy in 0..tap_y {
                                let py = (sy0 + oy).min(prev_h - 1) as usize;
                                for ox in 0..tap_x {
                                    let px = (sx0 + ox).min(prev_w - 1) as usize;
                                    let si = (py * prev_w as usize + px) * 4;
                                    r += prev_buf[si] as f32;
                                    g += prev_buf[si + 1] as f32;
                                    b += prev_buf[si + 2] as f32;
                                    a += prev_buf[si + 3] as f32;
                                }
                            }
                            next_buf[dst_idx] = (r / count).round().clamp(0.0, 255.0) as u8;
                            next_buf[dst_idx + 1] = (g / count).round().clamp(0.0, 255.0) as u8;
                            next_buf[dst_idx + 2] = (b / count).round().clamp(0.0, 255.0) as u8;
                            next_buf[dst_idx + 3] = (a / count).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }

            if let MipKind::AlphaMask { cutoff_u8 } = mip_kind {
                if target_alpha_cov > 0.0 && target_alpha_cov < 1.0 && !alpha_floats.is_empty() {
                    let total_px = alpha_floats.len() as f32;
                    let mut lo = 0.25_f32;
                    let mut hi = 4.0_f32;
                    for _ in 0..12 {
                        let mid = 0.5 * (lo + hi);
                        let pass = alpha_floats
                            .iter()
                            .filter(|&&a| (a * mid).round().clamp(0.0, 255.0) as u8 >= cutoff_u8)
                            .count() as f32
                            / total_px;
                        if pass < target_alpha_cov {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    let scale = 0.5 * (lo + hi);
                    for (i, &a) in alpha_floats.iter().enumerate() {
                        next_buf[i * 4 + 3] = (a * scale).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }

            data.extend_from_slice(&next_buf);
            prev_w = next_w;
            prev_h = next_h;
            prev_buf = next_buf;
        }
    }

    let mut image = Image::new_uninit(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = mip_count;
    image.sampler = sampler.to_image_sampler();
    image.data = Some(data);
    Ok(image)
}

/// Canonical cache key for shared Code Mod glTF asset handles (`B1` v0.3.1).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetCacheKey {
    pub mod_id: String,
    pub asset_path: String,
    pub legacy_profile: bool,
}

#[derive(Clone)]
pub struct CachedGltfPrimitive {
    pub mesh: Handle<Mesh>,
    pub morphs: Option<std::sync::Arc<crate::codemod_gltf::MorphSpec>>,
    pub base_material: StandardMaterial,
    pub standard_handle: Option<Handle<StandardMaterial>>,
    pub pbr_ext: Option<CodemodPbrExt>,
    pub pbr_ext_handle: Option<Handle<CodemodPbrMaterial>>,
}

#[derive(Clone)]
pub struct CachedGltfNode {
    pub node_index: usize,
    pub name: Option<String>,
    pub transform: Transform,
    pub skin: Option<usize>,
    pub primitives: Vec<CachedGltfPrimitive>,
    pub children: Vec<CachedGltfNode>,
}

#[derive(Clone)]
pub struct CachedGltfEntry {
    pub key: AssetCacheKey,
    pub roots: Vec<CachedGltfNode>,
    #[allow(dead_code)]
    pub images: BTreeMap<ImageRoleKey, Handle<Image>>,
    #[allow(dead_code)]
    pub skins: Vec<crate::codemod_gltf::ParsedGltfSkin>,
    pub animations: Vec<crate::codemod_gltf::ParsedGltfAnimation>,
    pub inverse_bindposes: Vec<Option<(Handle<SkinnedMeshInverseBindposes>, Vec<usize>)>>,
    pub gpu_bytes: usize,
    pub last_used_seq: u64,
}

/// Shared per-package glTF handle cache with bounded LRU eviction (`B1` v0.3.1 / `C5`).
#[derive(Resource, Default)]
pub struct CodemodAssetCache {
    pub limits: crate::codemod_gltf::CodeModAssetBudget,
    pub entries: BTreeMap<AssetCacheKey, CachedGltfEntry>,
    pub mod_resident_bytes: BTreeMap<String, usize>,
    pub total_resident_bytes: usize,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub evictions: u64,
    access_seq: u64,
}

impl CodemodAssetCache {

    pub fn get_hit(&mut self, key: &AssetCacheKey) -> Option<&CachedGltfEntry> {
        if self.entries.contains_key(key) {
            self.access_seq = self.access_seq.wrapping_add(1);
            let seq = self.access_seq;
            self.cache_hits = self.cache_hits.wrapping_add(1);
            let entry = self.entries.get_mut(key).expect("checked");
            entry.last_used_seq = seq;
            Some(entry)
        } else {
            None
        }
    }

    pub fn admit(
        &mut self,
        key: AssetCacheKey,
        bytes: usize,
        upload: impl FnOnce(&AssetCacheKey) -> CachedGltfEntry,
    ) -> Result<&CachedGltfEntry, String> {
        let owner_cap = self.limits.max_mod_gpu_resident_bytes;
        let global_cap = self.limits.max_global_gpu_resident_bytes;
        if bytes > owner_cap || bytes > global_cap {
            return Err(format!("GPU budget: {bytes} bytes exceed owner limit {owner_cap} or global limit {global_cap}"));
        }
        if let Some(old) = self.entries.remove(&key) {
            self.subtract_bytes(&old.key.mod_id, old.gpu_bytes);
        }
        // Reclaim the owner's share first, even when another mod is older globally.
        self.evict_to_budget(owner_cap - bytes, Some(&key.mod_id));
        self.evict_to_budget(global_cap - bytes, None);
        let mut entry = upload(&key);
        self.access_seq = self.access_seq.wrapping_add(1);
        entry.last_used_seq = self.access_seq;
        self.cache_misses = self.cache_misses.wrapping_add(1);
        self.add_bytes(&key.mod_id, bytes);
        Ok(self.entries.entry(key).or_insert(entry))
    }

    pub fn evict_mod(&mut self, mod_id: &str) -> usize {
        let keys: Vec<AssetCacheKey> = self
            .entries
            .keys()
            .filter(|k| k.mod_id == mod_id)
            .cloned()
            .collect();
        let count = keys.len();
        for key in keys {
            if let Some(removed) = self.entries.remove(&key) {
                self.subtract_bytes(&removed.key.mod_id, removed.gpu_bytes);
                self.evictions = self.evictions.wrapping_add(1);
            }
        }
        count
    }

    fn evict_to_budget(&mut self, cap: usize, owner: Option<&str>) {
        while owner.map_or(self.total_resident_bytes, |id| self.mod_resident_bytes.get(id).copied().unwrap_or(0)) > cap {
            let candidate = self
                .entries
                .iter()
                .filter(|(k, _)| owner.is_none_or(|id| k.mod_id == id))
                .min_by_key(|(_, e)| e.last_used_seq)
                .map(|(k, _)| k.clone());
            let Some(victim_key) = candidate else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim_key) {
                self.subtract_bytes(&removed.key.mod_id, removed.gpu_bytes);
                self.evictions = self.evictions.wrapping_add(1);
            }
        }
    }

    fn add_bytes(&mut self, mod_id: &str, bytes: usize) {
        self.total_resident_bytes = self.total_resident_bytes.saturating_add(bytes);
        let slot = self.mod_resident_bytes.entry(mod_id.to_owned()).or_insert(0);
        *slot = slot.saturating_add(bytes);
    }

    fn subtract_bytes(&mut self, mod_id: &str, bytes: usize) {
        self.total_resident_bytes = self.total_resident_bytes.saturating_sub(bytes);
        if let Some(slot) = self.mod_resident_bytes.get_mut(mod_id) {
            *slot = slot.saturating_sub(bytes);
            if *slot == 0 {
                self.mod_resident_bytes.remove(mod_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn codemod_pbr_shader_guards_forward_and_deferred_prepass_pipelines() {
        // A Windows checkout may have CRLF line endings.
        let wesl = include_str!("codemod_pbr.wesl").replace("\r\n", "\n");
        assert!(wesl.contains("@if(PREPASS_PIPELINE) import bevy_pbr::{"));
        assert!(wesl.contains("prepass::io::{VertexOutput, FragmentOutput}"));
        assert!(wesl.contains("pbr_deferred_functions::deferred_output"));
        assert!(wesl.contains("@if(PREPASS_PIPELINE)\n    let out = deferred_output(in, pbr_input);"));
        assert!(wesl.contains("@if(!PREPASS_PIPELINE)\n    var out: FragmentOutput;"));
        assert!(wesl.contains("@if(!PREPASS_PIPELINE)\n    out.color = main_pass_post_lighting_processing(pbr_input, out.color);"));
        assert!(wesl.contains("SCREEN_SPACE_AMBIENT_OCCLUSION && !PREPASS_PIPELINE"));
        assert!(wesl.contains("alpha_discard(\n        pbr_input.material.flags,\n        pbr_input.material.alpha_cutoff,\n        pbr_input.material.base_color,"));
    }
}
