//! DDS → GPU textures. BC1/BC2/BC3 and BC7 retain their mip chains; BC5 data and
//! explicitly requested normal maps have separate interpretations (dds-bc5.md); BC4 is
//! linear data only (dds.md §6).

mod filtering;
pub mod levels;
pub mod view_swap;

use crate::data::GameData;
use bevy::asset::RenderAssetUsages;
use bevy::image::{
    CompressedImageFormatSupport, CompressedImageFormats, ImageAddressMode, ImageFilterMode, ImageSampler,
    ImageSamplerDescriptor,
};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension};
use bevy::asset::AssetHandleProvider;
use fnv_dds::{block_alpha, to_rgba8, Dds, DdsHeader, DdsLevels, Format};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// The interpretation requested by a texture consumer. Linear data is never
/// implicitly treated as a normal map (water also uses it for heights).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureUsage {
    Color,
    #[default]
    Linear,
    /// Material normal maps. Unsigned BC5 keeps its two channels when the device can
    /// sample its blocks. Signed BC5 and the unsigned fallback expand to RGBA [design].
    Normal,
    /// Offscreen Metal prototype: only terrain may discard the normal's alpha.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    TerrainNormalBc1,
    /// An authored set's `_n` (#2981, docs/spec-notes/pbr-materials.md): unsigned BC5 on the
    /// block grid goes to the GPU as it is (`Bc5RgUnorm`), so Bevy rebuilds Z from the two
    /// channels (`TWO_COMPONENT_NORMAL_MAP`, with the vendored clamp, engine/vendor/README.md);
    /// off the grid or without BC support the two channels are stored as they are in
    /// `Rg8Unorm`, and signed BC5 is moved to 0..1 (`x * 0.5 + 0.5`) in `Rg8Unorm`, the range
    /// Bevy's two-channel path expects. Three-channel files (BC7, BC1-3) load as for
    /// [`TextureUsage::Normal`].
    NormalTwoChannel,
    /// The alpha of a DXT5 file alone, as a height map ([`TextureCache::alpha_height`],
    /// #3486): a cache key of its own, never a way to decode a picture.
    AlphaHeight,
}

impl TextureUsage {
    fn from_srgb(srgb: bool) -> Self {
        if srgb { Self::Color } else { Self::Linear }
    }

    /// The role fnv-dds' `loader_refusal` judges. [`TextureUsage::AlphaHeight`] never decodes a
    /// picture here (alpha heights read their file on their own); were it asked, it is judged
    /// as before the rule moved: neither colour nor linear data.
    fn loader_usage(self) -> fnv_dds::Usage {
        match self {
            Self::Color => fnv_dds::Usage::Color,
            Self::Linear => fnv_dds::Usage::Linear,
            Self::Normal | Self::AlphaHeight => fnv_dds::Usage::Normal,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            Self::TerrainNormalBc1 => fnv_dds::Usage::Normal,
            Self::NormalTwoChannel => fnv_dds::Usage::NormalTwoChannel,
        }
    }
}

/// The roles a file is read ahead for ([`TextureCache::offer`]; an alpha height reads its own).
const TEXTURE_USAGES: [TextureUsage; 4] = [TextureUsage::Color, TextureUsage::Linear, TextureUsage::Normal, TextureUsage::NormalTwoChannel];

/// An image and whether its source lacked a specular alpha channel. BC5 normal
/// expansion has a synthesized storage alpha which is not a source mask.
struct DecodedTexture {
    image: Image,
    lacks_alpha: bool,
    /// The file's DX10 header names an `_SRGB` format (a hint only; the role decides).
    srgb_code: bool,
    /// The file's own format, before any decode on the CPU (`None`: not decoded from a DDS
    /// file here). An authored `_p` is judged by it (`crate::authored::note_source`).
    source: Option<Format>,
    /// The file's own top level (width, height), before the texture size setting left levels
    /// out ([`mip_skip`]): what an authored `_p` is judged by (`crate::authored::note_source`).
    file_size: (u32, u32),
    /// Levels in the file, and the file's index of the image's largest level (the levels
    /// above it left out); 0 and 0 for an image not decoded from a flat DDS file here.
    file_levels: u32,
    top_level: u32,
    /// The file's residency record ([`Residency`]): filled in by the cache's loads of flat
    /// textures only ([`load_file`]).
    residency: Option<Residency>,
}

impl From<Image> for DecodedTexture {
    fn from(image: Image) -> Self {
        let lacks_alpha = crate::nif_spawn::format_lacks_alpha(image.texture_descriptor.format);
        let size = image.texture_descriptor.size;
        Self { image, lacks_alpha, srgb_code: false, source: None, file_size: (size.width, size.height), file_levels: 0, top_level: 0, residency: None }
    }
}

/// A cached flat texture's residency record: what a change of its resolution in place
/// ([`TextureCache::reload_at`]) needs to know of its file, kept beside the cache's entry
/// ([`TextureCache::residency`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Residency {
    /// The VFS path of the file read (the cache key's path, resolved: [`resolved_path`]).
    pub path: String,
    /// The kind of source the file lies in; `None` when no source has the path (bytes handed
    /// in by [`TextureCache::offer`] for a path not mounted, as tests do).
    pub source: Option<fnv_vfs::SourceKind>,
    /// Mip levels in the file.
    pub file_levels: u32,
    /// The file's index of the largest level loaded now (0: the file's own top level).
    pub top_level: u32,
    /// The levels the Texture size setting leaves out at load (0 Full, 1 Half, 2 Quarter):
    /// the largest level a texture is ever to be loaded at. A small texture may keep levels
    /// above it ([`skip_levels`]), so `top_level` can be less.
    pub floor: u32,
    /// Loaded below its floor by texture streaming's start rule ([`stream_start_level`]) and
    /// still streaming's to change: false for every texture while streaming is off, and set
    /// false for good once something other than a world model asks for the texture
    /// ([`TextureCache::stream_census`]).
    pub streamed: bool,
}

type CachedTexture = (Handle<Image>, TextureFormat, bool);
type GrassTextures = HashMap<(String, TextureUsage, u8), Option<(Handle<Image>, bool)>>;
type CachedTextures = HashMap<(String, TextureUsage), Option<CachedTexture>>;

/// Loaded textures by (VFS path, usage); `None` remembers a failure.
/// Each loaded handle retains its source's alpha classification.
#[derive(Resource, Default)]
pub struct TextureCache {
    map: CachedTextures,
    /// Copies sampled with clamped edges ([`Self::get_clamped`]), by the same key.
    clamped: CachedTextures,
    /// Grass textures with clamped edges and alpha-coverage-preserving mipmaps
    /// ([`Self::get_grass`]), keyed by `(path, usage, cutoff_u8)`.
    grass: GrassTextures,
    /// Files read ahead on a worker thread ([`Self::offer`]), by resolved path, with when
    /// they came in.
    ahead: HashMap<String, (Vec<u8>, f64)>,
    /// Textures decoded on worker threads for models prepared there
    /// (`ModelCtx::models_ready`), shared with them.
    pub(crate) workers: Arc<WorkerTextures>,
    /// Counts changes to `map`, so a copy of it for worker threads is made again only
    /// when it changed ([`Self::snapshot`]).
    generation: u64,
    /// Mean linear diffuse RGB per loaded 2D texture handle (computed from the smallest mip at load time).
    mean_rgb: HashMap<AssetId<Image>, [f32; 3]>,
    /// Original normal handles seen in successful, fully prepared mesh materials. IDs
    /// only, so the detector doesn't keep the images alive.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    mesh_normals: HashMap<AssetId<Image>, bool>, // true once the render world confirmed upload
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    mesh_normals_changed: bool,
    pub failures: Vec<String>,
    /// The residency record of each flat texture held, by the same key as `map` and
    /// `clamped` ([`Self::residency`]); dropped with the last of its entries.
    residency: HashMap<(String, TextureUsage), Residency>,
    /// Reloads at another level asked for and not applied yet ([`Self::reload_at`]).
    reloads: Vec<PendingReload>,
    /// Reloads applied or given up, for whoever asked ([`Self::take_reloaded`]).
    reloaded: Vec<TextureReloaded>,
    /// Land the pending reloads together, once every one is read
    /// ([`Self::land_reloads_together`]; the texture swap aid, which measures them as one).
    reload_batch: bool,
    /// The render world's follower of reloaded images ([`view_swap`]), told of each image
    /// as its reload is asked for.
    pub(crate) view_swaps: view_swap::TextureViewSwaps,
    /// Textures streaming loaded low that something other than a world model asked for since
    /// (pinned: [`WorkerTextures::stream_request`]), to be put back at their floor once
    /// ([`Self::stream_census`]).
    restores: std::collections::HashSet<(String, TextureUsage)>,
}

impl TextureCache {
    /// The state shared with the worker threads, for a background task to ask a texture's
    /// alpha of ([`WorkerTextures::solid_texels`]).
    pub fn worker_textures(&self) -> Arc<WorkerTextures> {
        self.workers.clone()
    }

    /// Cached 1x1 mean linear RGB color for an image loaded through this cache.
    pub fn mean_rgb(&self, id: AssetId<Image>) -> Option<[f32; 3]> {
        self.mean_rgb.get(&id).copied()
    }

    /// The residency record ([`Residency`]) of the flat texture held at the cache key's
    /// resolved `path` in role `usage`: `None` for one not held, a cube map, an alpha height
    /// and a failure.
    pub fn residency(&self, path: &str, usage: TextureUsage) -> Option<&Residency> {
        self.residency.get(&(path.to_string(), usage))
    }

    /// Drop the residency records whose entries are all gone.
    fn prune_residency(&mut self) {
        let (map, clamped) = (&self.map, &self.clamped);
        self.residency.retain(|k, _| map.get(k).is_some_and(Option::is_some) || clamped.get(k).is_some_and(Option::is_some));
    }
}

/// Decode a bounded DDS texture payload into tightly packed RGBA8 pixels for
/// Code Mods 0.4 `vfx-render-v04` / `codemod_gltf`.
pub fn decode_dds_rgba8(bytes: &[u8], max_dim: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let dds = Dds::parse(bytes).map_err(|e| format!("DDS parse failed: {e}"))?;
    let (w, h) = (dds.header.width, dds.header.height);
    if w == 0 || h == 0 || w > max_dim || h > max_dim {
        return Err(format!(
            "DDS texture {w}x{h} exceeds {max_dim}x{max_dim} budget"
        ));
    }
    let top = *dds
        .levels
        .first()
        .and_then(|face| face.first())
        .ok_or_else(|| "DDS texture has no mip level 0".to_owned())?;
    let rgba = to_rgba8(dds.format, top)
        .ok_or_else(|| format!("DDS format {:?} cannot be decoded to RGBA8", dds.format))?;
    let expected = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "DDS RGBA8 size overflow".to_owned())?;
    if rgba.len() != expected {
        return Err(format!(
            "DDS RGBA8 byte length {} != expected {expected}",
            rgba.len()
        ));
    }
    Ok((w, h, rgba))
}

/// Seconds a texture read ahead waits to be loaded before it is dropped.
const AHEAD_KEEP_SECS: f64 = 30.0;

type TextureLoadGates = HashMap<(String, TextureUsage), Weak<Mutex<()>>>;

/// The textures worker threads decoded, by (resolved path, usage): the handle reserved for
/// each, its format, and the image until the main thread puts it in the image store
/// ([`TextureCache::take_workers`]). A worker that needs a texture another one decoded
/// takes the same handle. Entries stay a while after their image went in, so workers with
/// an older copy of the cache's list ([`TextureCache::snapshot`]) still find them.
#[derive(Default)]
pub struct WorkerTextures {
    entries: Mutex<HashMap<(String, TextureUsage), WorkerTexture>>,
    /// Failed keys remain remembered after their one diagnostic is collected. Worker
    /// snapshots contain successes only, so removing failures would retry them forever.
    failed: Mutex<HashMap<(String, TextureUsage), Option<String>>>,
    /// Only workers loading the same resolved texture wait for each other. Weak entries
    /// do not keep a lock alive after its producer and waiters finish.
    loading: Mutex<TextureLoadGates>,
    /// Whether a texture's alpha is a cut-out mask, by resolved path
    /// ([`Self::alpha_is_mask`]).
    masks: Mutex<HashMap<String, bool>>,
    /// Whether every texel of a texture is opaque, by resolved path
    /// ([`Self::alpha_is_opaque`]).
    opaques: Mutex<HashMap<String, bool>>,
    /// Whether a texture has a solid texel, by resolved path ([`Self::solid_texels`]).
    solids: Mutex<HashMap<String, SolidTexels>>,
    /// Authored material sets' scalar files and warnings (`crate::authored::find`), shared
    /// by the main thread and the workers.
    pub(crate) authored: crate::authored::Memo,
    /// Texture streaming only: the cache keys asked for outside a world model's preparation
    /// ([`stream_scope`]), which therefore load at their floor and are never streamed
    /// ([`Self::stream_request`]). Empty while streaming is off.
    pinned: Mutex<std::collections::HashSet<(String, TextureUsage)>>,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn terrain_bc1_prototype() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("NVF_TERRAIN_BC1_PROTOTYPE").is_some_and(|v| v == "1"))
}

struct WorkerTexture {
    handle: Handle<Image>,
    format: TextureFormat,
    lacks_alpha: bool,
    image: Option<Image>,
    /// When the image went into the store (real seconds); `None` while it waits.
    stored_at: Option<f64>,
    /// The file's residency record, for the cache's entry ([`TextureCache::residency`]).
    residency: Option<Residency>,
}

/// Seconds a worker texture's entry stays after its image went into the store.
const WORKER_KEEP_SECS: f64 = 30.0;

/// The worker entries' copies of each handle, by image.
fn worker_copies(entries: &HashMap<(String, TextureUsage), WorkerTexture>) -> HashMap<AssetId<Image>, usize> {
    let mut n = HashMap::new();
    for w in entries.values() {
        *n.entry(w.handle.id()).or_insert(0) += 1;
    }
    n
}

/// The textures the cache holds, with their formats, as a worker thread sees them. It
/// holds no strong handle: a running read-ahead or warm task keeps its snapshot for as
/// long as it runs, and strong copies there made every cached texture look in use to the
/// release sweep, the GPU ledger and a travel trim (release.rs, #5439). A worker takes a
/// strong handle ([`Self::get`]) only while the cache (or a material) still holds the
/// texture; one let go of since is not in the snapshot any more, and the worker decodes it
/// again as it would a texture never cached.
#[derive(Default)]
pub struct TextureSnapshot(HashMap<(String, TextureUsage), SnapshotTexture>);

/// One texture of a [`TextureSnapshot`]: its handle's weak side, its format and whether it
/// lacks a specular alpha.
struct SnapshotTexture {
    handle: std::sync::Weak<bevy::asset::StrongHandle>,
    format: TextureFormat,
    lacks_alpha: bool,
}

impl TextureSnapshot {
    pub fn new() -> Self {
        Self::default()
    }

    /// The texture under `key` with a strong handle, its format and whether it lacks a
    /// specular alpha, while something still holds it.
    pub fn get(&self, key: &(String, TextureUsage)) -> Option<(Handle<Image>, TextureFormat, bool)> {
        let t = self.0.get(key)?;
        Some((Handle::Strong(t.handle.upgrade()?), t.format, t.lacks_alpha))
    }

    /// Whether the texture under `key` is in the snapshot and still held.
    pub fn contains_key(&self, key: &(String, TextureUsage)) -> bool {
        self.0.get(key).is_some_and(|t| t.handle.strong_count() > 0)
    }

    /// The textures in the snapshot (held or not).
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A texture for a worker thread: from the cache's list, from another worker, or read and
/// decoded here under a handle reserved from `images` (the image store's handle provider).
/// `None`: not in any archive, or not decodable (a load on the main thread reports why).
pub(crate) fn worker_texture(
    raw_path: &str,
    usage: TextureUsage,
    data: &GameData,
    cached: &TextureSnapshot,
    workers: &WorkerTextures,
    images: &AssetHandleProvider,
    bc_supported: bool,
) -> Option<(Handle<Image>, TextureFormat, bool)> {
    let key = (resolved_texture_key(raw_path, |p| data.vfs.exists(p)), usage);
    worker_texture_key(key, data, cached, workers, images, bc_supported)
}

/// [`worker_texture`] for a file at exactly `path` (normalised only, never turned to another
/// file by [`resolved_path`]): an authored set's member, as the index names it (#2981).
pub(crate) fn worker_texture_exact(
    path: &str,
    usage: TextureUsage,
    data: &GameData,
    cached: &TextureSnapshot,
    workers: &WorkerTextures,
    images: &AssetHandleProvider,
    bc_supported: bool,
) -> Option<(Handle<Image>, TextureFormat, bool)> {
    worker_texture_key((fnv_vfs::normalize(path), usage), data, cached, workers, images, bc_supported)
}

fn worker_texture_key(
    key: (String, TextureUsage),
    data: &GameData,
    cached: &TextureSnapshot,
    workers: &WorkerTextures,
    images: &AssetHandleProvider,
    bc_supported: bool,
) -> Option<(Handle<Image>, TextureFormat, bool)> {
    // Before the list is looked in: a request outside a world model pins the texture.
    let stream = workers.stream_request(&key.0, key.1);
    if let Some(found) = cached.get(&key) {
        return Some(found);
    }
    let usage = key.1;
    workers.load_once(key, images, |key_path| {
        let (path, cube) = split_cube(key_path);
        let mut decoded = load_file_as(data, path, cube, usage, bc_supported, None, mip_skip(), stream)?;
        decoded.image.texture_descriptor.label = Some(folder_label(path));
        crate::authored::srgb_warning(&workers.authored, path, usage, decoded.srgb_code);
        // The file's own size, not the one left after the texture size setting.
        crate::authored::note_source(&workers.authored, path, decoded.source, decoded.file_size);
        Ok(decoded)
    })
}

/// [design] Decodes textures on a read-pool thread ahead of their first use on the main
/// thread, into the same worker list models prepared there use ([`WorkerTextures`]): the
/// main thread's first [`TextureCache::get`] or [`TextureCache::normal`] of one then takes
/// the decoded image under its reserved handle instead of opening and reading the file
/// (`TextureCache::load_key`). For the textures a cell draws outside its models (its
/// landscape layers and its water), read ahead with the cell (`nvforever::world`).
/// The main thread's own load stays the fallback: a texture not warmed yet is loaded there
/// as before, and a warm that loses that race leaves the main thread's copy in the cache
/// ([`TextureCache::take_workers`] keeps an entry already there).
#[derive(Clone)]
pub struct TextureWarmer {
    data: GameData,
    cached: Arc<TextureSnapshot>,
    workers: Arc<WorkerTextures>,
    images: AssetHandleProvider,
    bc_supported: bool,
}

impl TextureWarmer {
    pub(crate) fn new(data: GameData, cached: Arc<TextureSnapshot>, workers: Arc<WorkerTextures>, images: AssetHandleProvider, bc_supported: bool) -> Self {
        Self { data, cached, workers, images, bc_supported }
    }

    /// Decode the colour texture at a NIF texture path as [`TextureCache::get`] with
    /// `srgb` set loads it; whether it is (or already was) decoded.
    pub fn colour(&self, raw_path: &str) -> bool {
        self.warm(raw_path, TextureUsage::Color)
    }

    /// As [`Self::colour`], for linear data ([`TextureCache::get`] with `srgb` unset).
    pub fn linear(&self, raw_path: &str) -> bool {
        self.warm(raw_path, TextureUsage::Linear)
    }

    /// As [`Self::colour`], for a material normal slot ([`TextureCache::normal`]).
    pub fn normal(&self, raw_path: &str) -> bool {
        self.warm(raw_path, TextureUsage::Normal)
    }

    /// [design] Decode any terrain height map (`authored_height` `_p` or DXT5
    /// `alpha_height`) for a landscape diffuse path on the read pool when Authored
    /// materials are on, so `TerrainCtx::folded_material` finds it without reading disk.
    pub fn terrain_heights(&self, raw_path: &str) {
        self.terrain_heights_with(crate::authored::enabled(), raw_path);
    }

    pub(crate) fn terrain_heights_with(&self, enabled: bool, raw_path: &str) {
        if !enabled {
            return;
        }
        let key = resolved_path(raw_path, |p| self.data.vfs.exists(p));
        if !crate::authored::key_eligible(&key) {
            return;
        }
        if self.data.pbr_index().lookup(&key).is_some() {
            let (data, cached, workers, images, bc) = (&self.data, &self.cached, &self.workers, &self.images, self.bc_supported);
            let _ = crate::authored::find_height(data, true, &key, &workers.authored, |path, usage| {
                let (h, format, _) = worker_texture_exact(path, usage, data, cached, workers, images, bc)?;
                Some((h, Some(format)))
            });
            return;
        }
        if !self.bc_supported {
            return;
        }
        let ah_key = (key, TextureUsage::AlphaHeight);
        if self.cached.contains_key(&ah_key) {
            return;
        }
        let _ = self.workers.load_once(ah_key, &self.images, |path| {
            let Some(bytes) = self.data.read(path) else {
                return Err(String::new());
            };
            match crate::guard::guarded(|| alpha_height_image(&bytes)) {
                Ok(Some(mut image)) => {
                    image.texture_descriptor.label = Some(folder_label(path));
                    let size = image.texture_descriptor.size;
                    Ok(DecodedTexture { image, lacks_alpha: true, srgb_code: false, source: None, file_size: (size.width, size.height), file_levels: 0, top_level: 0, residency: None })
                }
                Ok(None) => Err(String::new()),
                Err(e) => Err(e),
            }
        });
    }

    fn warm(&self, raw_path: &str, usage: TextureUsage) -> bool {
        worker_texture(raw_path, usage, &self.data, &self.cached, &self.workers, &self.images, self.bc_supported).is_some()
    }
}

impl WorkerTextures {
    /// Texture streaming's say on a request for the texture at cache key `key`: whether its
    /// first load may start low ([`stream_start_level`]). Always false while streaming is off
    /// (one atomic load, nothing else). With it on: a request outside a world model's
    /// preparation ([`stream_scope`]) pins the key (it loads at its floor, and a copy already
    /// loaded low is put back: [`TextureCache::stream_census`]), and a pinned key, a
    /// first-person, Pip-Boy, landscape or interface file ([`streams_by_path`]) never starts low.
    fn stream_request(&self, path: &str, usage: TextureUsage) -> bool {
        if !streaming() {
            return false;
        }
        let key = (path.to_string(), usage);
        let mut pinned = self.pinned.lock().expect("pinned textures");
        if !stream_scope_active() {
            pinned.insert(key);
            return false;
        }
        streams_by_path(path) && !pinned.contains(&key)
    }

    fn load_gate(&self, key: &(String, TextureUsage)) -> Arc<Mutex<()>> {
        let mut loading = self.loading.lock().expect("worker texture gates");
        if let Some(gate) = loading.get(key).and_then(Weak::upgrade) {
            return gate;
        }
        // Engineering budget: bound idle key metadata without scanning the map for
        // every texture. Active gates must stay discoverable until all waiters leave.
        if loading.len() >= 256 {
            loading.retain(|_, gate| gate.strong_count() != 0);
        }
        let gate = Arc::new(Mutex::new(()));
        loading.insert(key.clone(), Arc::downgrade(&gate));
        gate
    }

    /// Entries decoded by workers (tests).
    #[cfg(test)]
    pub(crate) fn entries_len(&self) -> usize {
        self.entries.lock().expect("worker textures").len()
    }

    /// Reserve one handle and decode once for concurrent requests for this key. The
    /// directory mutex is never held during I/O/decoding or while waiting on a key.
    fn load_once(
        &self,
        key: (String, TextureUsage),
        images: &AssetHandleProvider,
        load: impl FnOnce(&str) -> Result<DecodedTexture, String>,
    ) -> Option<(Handle<Image>, TextureFormat, bool)> {
        let gate = self.load_gate(&key);
        // The gate carries no data. A panicking producer has published no partial
        // image, so a later request may safely retry under the recovered gate.
        let _loading = gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let shared = |w: &WorkerTexture| (w.handle.clone(), w.format, w.lacks_alpha);
        if let Some(w) = self.entries.lock().expect("worker textures").get(&key) {
            return Some(shared(w));
        }
        if self.failed.lock().expect("worker textures").contains_key(&key) {
            return None;
        }
        let decoded = match load(&key.0) {
            Ok(decoded) => decoded,
            Err(error) => {
                self.failed.lock().expect("worker textures").insert(key, Some(error));
                return None;
            }
        };
        let mut entries = self.entries.lock().expect("worker textures");
        let w = entries.entry(key).or_insert_with(|| WorkerTexture {
            handle: images.reserve_handle().typed::<Image>(),
            format: decoded.image.texture_descriptor.format,
            lacks_alpha: decoded.lacks_alpha,
            image: Some(decoded.image),
            stored_at: None,
            residency: decoded.residency,
        });
        Some(shared(w))
    }
}

/// The archive path a NIF texture path loads from: normalised, the PC's own form of it if
/// any ([`pc_texture`]), and the `1stperson` twin when the named file is in no archive or
/// loose folder and the twin is ([`missing_texture_twin`]).
pub fn resolved_path(raw_path: &str, exists: impl Fn(&str) -> bool) -> String {
    let path = fnv_vfs::texture_path(raw_path);
    let path = pc_texture(&path, &exists).unwrap_or(path);
    missing_texture_twin(&path, &exists).unwrap_or(path)
}

/// The `1stperson` twin ([`first_person_texture`]) of a texture a model names, when the named
/// file itself exists nowhere and the twin does; `None` when the named file exists (it is
/// used) or neither does (the name stays, and fails to load as before). [observed (#9133):
/// `OldWorldBlues - Main.bsa` holds only `1stpersonnvdlc03handteleporter.dds` and its
/// maps, while the Transportalponder's world model names `nvdlc03handteleporter.dds`;
/// hypothesis: the original draws the third-person and world model with the twin;
/// docs/spec-notes/first-person-textures.md §5]
pub fn missing_texture_twin(path: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let path = fnv_vfs::texture_path(path);
    if exists(&path) {
        return None;
    }
    first_person_texture(&path, exists)
}

fn resolved_texture_key(raw_path: &str, exists: impl Fn(&str) -> bool) -> String {
    let (raw, cube) = split_cube(raw_path);
    let path = resolved_path(raw, &exists);
    // [design] Prefer the exact path. For an extensionless cube-map request,
    // fall back to the same filename with the DDS extension.
    if cube && !path.rsplit('\\').next().is_some_and(|name| name.contains('.')) && !exists(&path) {
        let dds = resolved_path(&format!("{path}.dds"), &exists);
        if exists(&dds) {
            return cube_key(dds, cube);
        }
    }
    cube_key(path, cube)
}

/// Anisotropic filtering of the game's textures made from now on (8 unless the
/// renderer's graphics settings say otherwise: nvforever `graphics.rs`).
static ANISOTROPY: AtomicU16 = AtomicU16::new(8);

/// Set the anisotropic filtering (1, 2, 4, 8 or 16) of textures made from now on.
pub fn set_anisotropy(clamp: u16) {
    ANISOTROPY.store(clamp.clamp(1, 16), Ordering::Relaxed);
}

/// How many of the largest mip levels every flat texture the cache makes from now on leaves
/// out (#3780). Full size is 0; Half and Quarter are 1 and 2. [design: the levels left out
/// are never uploaded, so the texture takes a quarter or a sixteenth of the video memory]
static MIP_SKIP: AtomicU8 = AtomicU8::new(0);

/// Set how many of the largest mip levels textures made from now on leave out (0, 1 or 2).
pub fn set_mip_skip(skip: u8) {
    MIP_SKIP.store(skip.min(2), Ordering::Relaxed);
}

/// How many of the largest mip levels textures made from now on leave out ([`set_mip_skip`]).
pub fn mip_skip() -> u8 {
    MIP_SKIP.load(Ordering::Relaxed)
}

/// Texture streaming (nvforever `texture_streaming.rs`): when on, a world texture's first load
/// starts a little blurrier than the Texture size setting allows ([`stream_start_level`]) and
/// the game reloads it sharper where it is seen big ([`TextureCache::reload_at`]). Off by
/// default; set once at the start, before any texture loads.
static STREAMING: AtomicBool = AtomicBool::new(false);

/// Turn texture streaming's start rule on or off for textures loaded from now on.
pub fn set_streaming(on: bool) {
    STREAMING.store(on, Ordering::Relaxed);
}

/// Serialize changes to the process-wide setting and restore it before unlocking.
#[cfg(test)]
pub(crate) fn streaming_for_test(on: bool) -> impl Drop {
    use std::sync::{MutexGuard, PoisonError};

    static STREAMING_LOCK: Mutex<()> = Mutex::new(());
    struct Restore {
        prev: bool,
        _lock: MutexGuard<'static, ()>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            set_streaming(self.prev);
        }
    }

    let lock = STREAMING_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let restore = Restore { prev: streaming(), _lock: lock };
    set_streaming(on);
    restore
}

/// Whether texture streaming's start rule is on ([`set_streaming`]).
pub fn streaming() -> bool {
    STREAMING.load(Ordering::Relaxed)
}

/// Levels the start rule leaves out beyond the floor ([`stream_start_level`]). [design: two
/// levels is a sixteenth of the memory, sharp enough for a thing a few metres off on a 1080p
/// screen; the streamer reloads what is seen bigger within a second]
pub const STREAM_START_EXTRA_LEVELS: u32 = 2;

/// The file level a streamed texture's first load starts at, for a texture whose floor (the
/// Texture size setting's levels left out) is `floor` in a file of `file_levels` levels:
/// `min(floor + 2, file_levels - 3)`, so never sharper than the setting allows and never with
/// fewer than three levels left. `None` when the file is too short for any level at or past
/// the floor to leave three (such a texture loads as the setting says and is not streamed).
pub fn stream_start_level(floor: u32, file_levels: u32) -> Option<u32> {
    let blurriest = file_levels.checked_sub(MIP_SKIP_MIN_LEVELS)?;
    (floor <= blurriest).then(|| (floor + STREAM_START_EXTRA_LEVELS).min(blurriest))
}

/// Whether the file at a texture's resolved path may be streamed at all: not a first-person
/// twin ([`is_first_person_texture`]), and not in the Pip-Boy's, the landscape's or the
/// interface's folders. [design: the arms, weapon and Pip-Boy are always seen close; the
/// landscape bakes its layers into each cell (nvforever `terrain_surface.rs`), which a reload
/// would make bake again; interface pictures are laid out by their size]
pub fn streams_by_path(path: &str) -> bool {
    if is_first_person_texture(path) {
        return false;
    }
    let lower = format!("\\{}", path.to_ascii_lowercase());
    !["\\pipboy3000\\", "\\landscape\\", "\\interface\\"].iter().any(|folder| lower.contains(folder))
}

thread_local! {
    /// Whether this thread is preparing a world model now ([`stream_scope`]).
    static STREAM_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While held, texture requests on this thread come from a world model's preparation and may
/// start low (`true`), or come from something else and pin their texture (`false`): see
/// [`WorkerTextures::stream_request`]. The thread's previous state comes back when it drops.
pub struct StreamScope {
    was: bool,
}

/// Enter a [`StreamScope`] for this thread (nvf-assets `model.rs` holds one while it prepares
/// a model: on for a world model, off for a first-person one).
pub fn stream_scope(on: bool) -> StreamScope {
    StreamScope { was: STREAM_SCOPE.with(|s| s.replace(on)) }
}

impl Drop for StreamScope {
    fn drop(&mut self) {
        STREAM_SCOPE.with(|s| s.set(self.was));
    }
}

/// Whether this thread is in a world model's [`StreamScope`].
fn stream_scope_active() -> bool {
    STREAM_SCOPE.with(std::cell::Cell::get)
}

pub fn sampler() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: ANISOTROPY.load(Ordering::Relaxed),
        ..ImageSamplerDescriptor::linear()
    })
}

/// Build a GPU image from DDS bytes. DXT1/3/5 are decoded to RGBA when the device
/// cannot sample BC; cube maps and unsupported formats still return an error.
pub fn dds_image(bytes: &[u8], srgb: bool, bc_supported: bool) -> Result<Image, String> {
    // A panic while decoding is this texture's failure, not the game's (guard.rs).
    dds_texture(bytes, TextureUsage::from_srgb(srgb), bc_supported, false).map(|d| d.image)
}

/// [`dds_image`] with the largest level only, its smaller ones left out: for a sheet of
/// pictures cut out by rectangles (a font's glyphs), where a smaller level blends each
/// picture with its neighbours. The base game's font textures have one level
/// [observed: fonts.md §2]; a localized or modded one may have more (#1439).
pub fn dds_image_top(bytes: &[u8], srgb: bool, bc_supported: bool) -> Result<Image, String> {
    dds_texture(bytes, TextureUsage::from_srgb(srgb), bc_supported, true).map(|d| d.image)
}

/// The smallest longer side a texture's new largest level may have when levels are left
/// out. [design: at 64 texels a level is a few KiB, so nothing is gained below it, and small
/// icons and detail maps keep their look (#3780)]
const MIP_SKIP_MIN_SIDE: u32 = 64;

/// The fewest levels a texture keeps when levels are left out. [design: a chain this short
/// was authored short on purpose (#3780)]
const MIP_SKIP_MIN_LEVELS: u32 = 3;

/// How many of its largest levels a texture of `levels` levels leaves out when `requested`
/// are asked for: as many as leave [`MIP_SKIP_MIN_LEVELS`] levels and a largest level of at
/// least [`MIP_SKIP_MIN_SIDE`] on its longer side. With `blocks` (a block-compressed file the
/// GPU takes as blocks at full size), also only as many as leave the new largest level on the
/// 4-texel block grid (at least 4 and a multiple of 4 on both sides). [design: a level off the
/// grid would go up decoded on the CPU, larger than the full-size blocks, or for BC7 not at
/// all (#3780)]
fn skip_levels(width: u32, height: u32, levels: u32, requested: u8, blocks: bool) -> usize {
    let off_grid = |skip: u32| {
        let (w, h) = (width >> skip, height >> skip);
        w < 4 || h < 4 || !w.is_multiple_of(4) || !h.is_multiple_of(4)
    };
    let mut skip = u32::from(requested.min(2));
    while skip > 0
        && (levels.saturating_sub(skip) < MIP_SKIP_MIN_LEVELS || (width.max(height) >> skip) < MIP_SKIP_MIN_SIDE || (blocks && off_grid(skip)))
    {
        skip -= 1;
    }
    skip as usize
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn terrain_bc1(levels: &[&[u8]]) -> Vec<u8> {
    let mut data = Vec::with_capacity(levels.iter().map(|level| level.len() / 2).sum());
    for block in levels.iter().flat_map(|level| level.as_chunks::<16>().0) {
        // BC2/BC3 store alpha first and use four RGB palette entries unconditionally.
        // BC1 needs descending endpoints for that palette. Swapping the endpoints
        // swaps both pairs of indices (0↔1, 2↔3). Equal endpoints use opaque entry 0.
        let mut a = u16::from_le_bytes([block[8], block[9]]);
        let mut b = u16::from_le_bytes([block[10], block[11]]);
        let mut indices = u32::from_le_bytes(block[12..16].try_into().unwrap());
        if a == b {
            indices = 0;
        } else if a < b {
            std::mem::swap(&mut a, &mut b);
            indices ^= 0x5555_5555;
        }
        data.extend(a.to_le_bytes());
        data.extend(b.to_le_bytes());
        data.extend(indices.to_le_bytes());
    }
    data
}

/// Which of a flat texture's largest levels a load leaves out: the Texture size setting's
/// request, which [`skip_levels`] turns into a count per texture, or an exact count, for a
/// texture changed in place to another level ([`TextureCache::reload_at`]). Only the cache's
/// loads say `Exact`; the setting's rules are unchanged by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelsOut {
    /// The setting's request (0 Full, 1 Half, 2 Quarter).
    Setting(u8),
    /// Exactly this many of the file's largest levels (the caller checked that the levels
    /// left are enough: [`TextureCache::reload_at`]).
    Exact(u32),
    /// Texture streaming's first load of a texture whose floor is the setting's request:
    /// [`stream_start_level`], or the setting's count where the file is too short for it.
    Start(u8),
}

impl LevelsOut {
    /// The count for a texture of `width` × `height` with `levels` levels; `blocks`: it stays
    /// on the block grid ([`on_block_grid`], [`skip_levels`]).
    fn count(self, width: u32, height: u32, levels: u32, blocks: bool) -> usize {
        match self {
            LevelsOut::Setting(requested) => skip_levels(width, height, levels, requested, blocks),
            LevelsOut::Exact(n) => n as usize,
            LevelsOut::Start(floor) => stream_start_level(u32::from(floor), levels).map_or_else(|| skip_levels(width, height, levels, floor, blocks), |l| l as usize),
        }
    }

    /// Whether any level may be left out, so that reading only the levels kept can pay.
    fn any(self) -> bool {
        match self {
            LevelsOut::Setting(requested) => requested > 0,
            LevelsOut::Exact(n) => n > 0,
            LevelsOut::Start(_) => true,
        }
    }
}

/// Time spent reading a texture's file and decoding it, added up by a load
/// ([`load_levels`]), for a caller that reports it ([`TextureCache::finish_reloads`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ReadTimes {
    read: std::time::Duration,
    decode: std::time::Duration,
}

fn dds_texture(bytes: &[u8], usage: TextureUsage, bc_supported: bool, top_only: bool) -> Result<DecodedTexture, String> {
    // Every level of the file: what calls this lays out by the file's own size (interface
    // pictures, fonts) or builds its own picture from it. Only the cache's textures leave
    // levels out (`decode`).
    crate::guard::guarded(|| dds_image_unguarded(bytes, usage, bc_supported, top_only, 0))
}

/// The mean alpha (of 255) from which a normal map's alpha is not read as a specular mask:
/// the shape gets the specular of a normal map without alpha (`nif_spawn::UNMASKED_SPECULAR`)
/// [hypothesis: an alpha left white, not a painted mask. Of the 2,998 normal maps with an
/// alpha channel, 16 have a mean of 250 or more and the next has 245.6; among the 16 are
/// three distant (LOD) building maps, a dumpster, a cafeteria tray and the gore caps
/// `gore\meatcapgore01_n.dds` (254.8, no texel below 226) and `gore\fxbasegore_n.dds`
/// (254.4), while authored masks have quartiles 21 / 35 / 58 [observed:
/// `crates/fnv-nif/examples/normal_mask_survey.rs`]. Read as a full mask, the reflectance
/// gave the caps' dark red meat an F0 of 0.16, 50 times the median mask's, and they drew
/// as silvery foil (#6232)].
pub const FULL_MASK_MEAN: f64 = 250.0;

/// The level a normal map's alpha is measured on ([`alpha_unpainted`]): the file's smallest
/// level of at least 4 × 4 texels, `None` when even the largest is smaller.
fn alpha_probe_level(header: &DdsHeader) -> Option<u32> {
    (0..header.levels()).rev().find(|&m| {
        let (w, h) = header.level_dims(m);
        w >= 4 && h >= 4
    })
}

/// Whether a normal map's alpha is all but full ([`FULL_MASK_MEAN`]), measured on its
/// smallest level of at least 4 × 4 texels (a mip level keeps the top level's mean).
/// Formats this cannot decode on the CPU (BC7) count as painted. An error when that level
/// is one `t` does not hold (a file read in part: [`read_kept_levels`] reads it).
fn alpha_unpainted(t: &DdsLevels) -> Result<bool, String> {
    let Some(m) = alpha_probe_level(&t.header) else { return Ok(false) };
    let Some(level) = (m as usize).checked_sub(t.first as usize).and_then(|i| t.levels.get(i)) else {
        return Err(format!("level {m}, which the alpha is measured on, was not read"));
    };
    let (w, h) = t.header.level_dims(m);
    let rgba = match t.format {
        Format::Dxt3 | Format::Dxt5 => fnv_dds::decode_blocks(t.format, w, h, level),
        Format::Dxt1 | Format::Bc4U | Format::Bc4S | Format::Bc5U | Format::Bc5S | Format::Bc7 => None,
        other => to_rgba8(other, level),
    };
    let Some(rgba) = rgba.filter(|p| p.len() >= 4) else { return Ok(false) };
    let px = rgba.as_chunks::<4>().0;
    Ok(px.iter().map(|p| f64::from(p[3])).sum::<f64>() / px.len() as f64 >= FULL_MASK_MEAN)
}

fn dds_image_unguarded(bytes: &[u8], usage: TextureUsage, bc_supported: bool, top_only: bool, skip: u8) -> Result<DecodedTexture, String> {
    dds_image_levels(bytes, usage, bc_supported, top_only, LevelsOut::Setting(skip))
}

/// [`dds_image_unguarded`] with the levels left out given as [`LevelsOut`].
fn dds_image_levels(bytes: &[u8], usage: TextureUsage, bc_supported: bool, top_only: bool, out: LevelsOut) -> Result<DecodedTexture, String> {
    let bytes = fnv_dds::normalize_dds(bytes).map_err(|e| e.to_string())?;
    let dds = Dds::parse(&bytes).map_err(|e| e.to_string())?;
    decode_levels(&dds.tail(0), usage, bc_supported, top_only, out)
}

/// Whether a flat texture stays on the block grid when levels are left out
/// ([`skip_levels`]): a block file the GPU takes as blocks at full size (its top level's
/// sides multiples of 4). The whole read and the read in part ([`read_kept_levels`]) ask the
/// same, so both keep the same levels.
fn on_block_grid(header: &DdsHeader, format: Format, bc_supported: bool) -> bool {
    let (w, h) = (header.width, header.height);
    bc_supported && format.block_bytes().is_some() && w >= 4 && h >= 4 && w.is_multiple_of(4) && h.is_multiple_of(4)
}
/// The image of a flat texture's levels in role `usage`: `t` holds the file's levels from
/// `t.first` down, all of them for a whole read ([`Dds::tail`] of 0) and the ones the Texture
/// size setting keeps for a read in part ([`read_kept_levels`]); the same levels give the
/// same image either way. The levels `out` says are left out (the setting's as [`skip_levels`]
/// decides, or an exact count); a level the image needs that `t` does not hold is an error
/// (the read in part then reads whole), and so is an exact count that leaves no level.
fn decode_levels(t: &DdsLevels, usage: TextureUsage, bc_supported: bool, top_only: bool, out: LevelsOut) -> Result<DecodedTexture, String> {
    let srgb = usage == TextureUsage::Color;
    let file_levels = t.file_levels();
    let first = t.first as usize;
    if top_only && first > 0 {
        return Err("the largest level was not read".into());
    }
    // [`colour_shape_ok`]'s rule, by the header.
    if let Some(why) = fnv_dds::flat_shape_refusal(&t.header, if top_only { 1 } else { file_levels }) {
        return Err(why);
    }
    // The refusals by format and role: fnv-dds `loader_refusal`, shared with `fnvtool pbr
    // survey`. What follows decodes only what it lets through.
    if let Some(why) = fnv_dds::loader_refusal(&t.header, t.format, usage.loader_usage(), bc_supported) {
        return Err(why);
    }
    // A block file the GPU takes as blocks at full size stays on the block grid when levels
    // are left out (`skip_levels`): the same path, and never more memory than full size.
    let (top_w, top_h) = (t.header.width, t.header.height);
    let blocks = on_block_grid(&t.header, t.format, bc_supported);
    // A sheet of the largest level only never drops levels (#1439): the text layout needs
    // the file's own top level.
    let skip = if top_only { 0 } else { out.count(top_w, top_h, file_levels, blocks) };
    if skip > 0 && skip >= file_levels as usize {
        return Err(format!("{skip} levels left out of a file of {file_levels}"));
    }
    if skip < first {
        return Err(format!("levels from {skip} are needed and only those from {first} were read"));
    }
    let (w, h) = t.header.level_dims(skip as u32);
    let levels = if top_only { &t.levels[..1] } else { &t.levels[skip - first..] };
    // The GPU takes block formats only when the top level's sides are multiples of 4.
    let aligned = w >= 4 && h >= 4 && w.is_multiple_of(4) && h.is_multiple_of(4);
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let usage = if usage == TextureUsage::TerrainNormalBc1
        && !(bc_supported && aligned && matches!(t.format, Format::Dxt3 | Format::Dxt5))
    {
        TextureUsage::Normal
    } else {
        usage
    };
    // The colour space follows the role, never a DX10 header's `_SRGB` code (#2981,
    // dds.md §6): legacy files state none, and the hint is only reported.
    let (format, data) = match t.format {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        Format::Dxt3 | Format::Dxt5 if usage == TextureUsage::TerrainNormalBc1 => {
            (TextureFormat::Bc1RgbaUnorm, terrain_bc1(levels))
        }
        Format::Dxt1 | Format::Dxt3 | Format::Dxt5 => {
            if !bc_supported || !aligned {
                // Reuse the bounded DDS decoder when BC sampling is unavailable, or
                // dimensions cannot use a block texture (dds.md §3, #2164). Keep all
                // parsed mip levels and the caller's diffuse/linear colour intent.
                let mut out = Vec::new();
                for (m, l) in levels.iter().enumerate() {
                    let (lw, lh) = t.header.level_dims((skip + m) as u32);
                    out.extend(fnv_dds::decode_blocks(t.format, lw, lh, l).ok_or("block data too short")?);
                }
                (if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm }, out)
            } else {
                let f = match (t.format, srgb) {
                    (Format::Dxt1, true) => TextureFormat::Bc1RgbaUnormSrgb,
                    (Format::Dxt1, false) => TextureFormat::Bc1RgbaUnorm,
                    (Format::Dxt3, true) => TextureFormat::Bc2RgbaUnormSrgb,
                    (Format::Dxt3, false) => TextureFormat::Bc2RgbaUnorm,
                    (_, true) => TextureFormat::Bc3RgbaUnormSrgb,
                    (_, false) => TextureFormat::Bc3RgbaUnorm,
                };
                (f, levels.concat())
            }
        }
        // BC7 has no CPU decoder in the tree: it goes to the GPU as it is or not at all (off
        // the grid or without BC support it was refused above; the guard holds the level
        // uploaded, should one left out ever come off the grid).
        Format::Bc7 => {
            if !aligned {
                return Err(format!("BC7 needs sides that are multiples of 4 ({w}x{h}); it is not decoded on the CPU"));
            }
            (if srgb { TextureFormat::Bc7RgbaUnormSrgb } else { TextureFormat::Bc7RgbaUnorm }, levels.concat())
        }
        // One channel: linear data only (a height or a mask), never a colour or a normal.
        Format::Bc4U | Format::Bc4S => {
            let signed = t.format == Format::Bc4S;
            if bc_supported && aligned {
                (if signed { TextureFormat::Bc4RSnorm } else { TextureFormat::Bc4RUnorm }, levels.concat())
            } else {
                let mut out = Vec::new();
                for (m, level) in levels.iter().enumerate() {
                    let (lw, lh) = t.header.level_dims((skip + m) as u32);
                    let values = fnv_dds::decode_bc4(t.format, lw, lh, level).ok_or("invalid BC4 block data")?;
                    if signed {
                        out.extend(values.into_iter().map(|v| (v * 127.0).round() as i8 as u8));
                    } else {
                        out.extend(values.into_iter().map(|v| (v * 255.0).round() as u8));
                    }
                }
                (if signed { TextureFormat::R8Snorm } else { TextureFormat::R8Unorm }, out)
            }
        }
        Format::Bc5U | Format::Bc5S => {
            let signed = t.format == Format::Bc5S;
            if usage == TextureUsage::NormalTwoChannel {
                if !signed && bc_supported && aligned {
                    (TextureFormat::Bc5RgUnorm, levels.concat())
                } else {
                    let mut out = Vec::new();
                    for (m, level) in levels.iter().enumerate() {
                        let (lw, lh) = t.header.level_dims((skip + m) as u32);
                        let pixels = fnv_dds::decode_bc5(t.format, lw, lh, level).ok_or("invalid BC5 block data")?;
                        for [r, g] in pixels {
                            // Unsigned: the channels as stored; signed (-1..1): moved to 0..1.
                            let (r, g) = if signed { (r * 0.5 + 0.5, g * 0.5 + 0.5) } else { (r, g) };
                            out.extend([(r.clamp(0.0, 1.0) * 255.0).round() as u8, (g.clamp(0.0, 1.0) * 255.0).round() as u8]);
                        }
                    }
                    (TextureFormat::Rg8Unorm, out)
                }
            } else if !signed && usage == TextureUsage::Normal && bc_supported && aligned {
                // Only the base level needs aligned dimensions. DDS and wgpu both
                // store the smaller mips in full blocks; preserve the entire chain.
                (TextureFormat::Bc5RgUnorm, levels.concat())
            } else if usage != TextureUsage::Normal && bc_supported && aligned {
                (if signed { TextureFormat::Bc5RgSnorm } else { TextureFormat::Bc5RgUnorm }, levels.concat())
            } else {
                let mut out = Vec::new();
                for (m, level) in levels.iter().enumerate() {
                    let (lw, lh) = t.header.level_dims((skip + m) as u32);
                    let pixels = fnv_dds::decode_bc5(t.format, lw, lh, level).ok_or("invalid BC5 block data")?;
                    for [r, g] in pixels {
                        if usage == TextureUsage::Normal {
                            let [x, y] = if signed { [r, g] } else { [r * 2.0 - 1.0, g * 2.0 - 1.0] };
                            // Expand here to use Bevy's three-component path, as every
                            // other game normal map does (the authored `_n` role keeps two
                            // channels: `NormalTwoChannel`).
                            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
                            out.extend([normal_byte(x), normal_byte(y), normal_byte(z), 255]);
                        } else if signed {
                            out.extend([(r * 127.0).round() as i8 as u8, (g * 127.0).round() as i8 as u8]);
                        } else {
                            out.extend([(r * 255.0).round() as u8, (g * 255.0).round() as u8]);
                        }
                    }
                }
                let format = if usage == TextureUsage::Normal { TextureFormat::Rgba8Unorm }
                    else if signed { TextureFormat::Rg8Snorm } else { TextureFormat::Rg8Unorm };
                (format, out)
            }
        }
        other => {
            let mut out = Vec::new();
            for l in levels {
                out.extend(to_rgba8(other, l).ok_or("unsupported layout")?);
            }
            (if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm }, out)
        }
    };
    let mut img = checked_image(w, h, levels.len() as u32, format, data)?;
    img.sampler = sampler();
    // No specular mask in the alpha: a format without alpha (BC4 and BC5 also when
    // expanded or decoded on the CPU) or a DX10 header stating every alpha opaque. Every
    // successful path, the CPU-decoded DXT one included, ends here. A DX10 BC1 keeps its
    // source's classification when decoded to RGBA8 off the block grid, as it has when
    // uploaded as blocks; a legacy odd-sized DXT1 keeps main's classification (alpha
    // read as a mask) unchanged. A normal map whose alpha is all but full holds no mask
    // either ([`FULL_MASK_MEAN`]).
    let lacks_alpha = (usage == TextureUsage::Normal && alpha_unpainted(t)?)
        || t.header.alpha_opaque()
        || matches!(t.format, Format::Bc5U | Format::Bc5S | Format::Bc4U | Format::Bc4S)
        || (t.format == Format::Dxt1 && t.header.dx10.is_some())
        || crate::nif_spawn::format_lacks_alpha(format);
    Ok(DecodedTexture {
        image: img,
        lacks_alpha,
        srgb_code: t.header.srgb_hint() == Some(true),
        source: Some(t.format),
        file_size: (top_w, top_h),
        file_levels,
        top_level: skip as u32,
        residency: None,
    })
}

fn normal_byte(value: f32) -> u8 {
    ((value + 1.0) * 0.5 * 255.0).round() as u8
}

/// The shape a colour texture must have for this loader (and the cloud volume, which follows
/// it: nvforever cloud_shadows.rs `volume_alpha_of`): a plain 2D texture, not a cube map; its
/// sides within [`MAX_TEXTURE_SIDE`]; no more of its `mips` levels than its size allows (as
/// [`checked_image`] checks them, before anything is decoded).
pub fn colour_shape_ok(dds: &Dds, mips: u32) -> Result<(), String> {
    // fnv-dds `flat_shape_refusal`, shared with `fnvtool pbr survey`; its side limit is this
    // loader's.
    const _: () = assert!(MAX_TEXTURE_SIDE == fnv_dds::MAX_SIDE);
    fnv_dds::flat_shape_refusal(&dds.header, mips).map_or(Ok(()), Err)
}

/// The end of a texture path that asks for the file as a cube map ([`cube_path`]): the
/// texture caches key a cube map by its path with this added, so a file loaded as a cube
/// map is never handed out for a flat texture slot, nor the other way round.
const CUBE_KEY: &str = "#cube";

/// The path to pass to a texture source (`TextureSource::texture`, [`TextureCache::get`])
/// to have the file at a NIF texture path loaded as a cube map ([`dds_cube_image`]): the
/// environment cube of texture-set slot 4 (docs/spec-notes/nif.md §6 "Window glass and
/// environment maps").
pub fn cube_path(raw_path: &str) -> String {
    format!("{raw_path}{CUBE_KEY}")
}

/// Why a slot-4 file that is a flat texture (no cube-map flag) is not loaded as a cube
/// map ([`dds_cube_image`]). A file that says it is a cube map but does not hold six
/// faces fails with another message, a warning ([`texture_failed`]).
const NOT_A_CUBE: &str = "a flat texture, not a cube map";

/// Report a texture that did not load (`key`: the cache key, a cube map's with
/// [`CUBE_KEY`]). A slot-4 file that is a flat texture, not a cube map (6 shapes of the
/// base and DLC models, docs/spec-notes/nif.md §6 "Environment maps on other shapes"),
/// is the model's own data, not a broken file: one info line per file, kept out of the
/// failure list, and its shape is drawn without the environment map. Every other failure
/// is a warning, as before (`guard::failed`).
fn texture_failed(failures: &mut Vec<String>, key: &str, error: &str) {
    match split_cube(key) {
        (file, true) if error == NOT_A_CUBE => info!("environment map not drawn: {file} is a flat texture, not a cube map"),
        _ => crate::guard::failed(failures, "texture", format!("{key}: {error}")),
    }
}

/// A requested path and whether it asks for a cube map ([`cube_path`]).
fn split_cube(raw_path: &str) -> (&str, bool) {
    raw_path.strip_suffix(CUBE_KEY).map_or((raw_path, false), |p| (p, true))
}

/// The cache key of a resolved path, loaded as a cube map or not.
fn cube_key(path: String, cube: bool) -> String {
    if cube {
        path + CUBE_KEY
    } else {
        path
    }
}

/// The file's image for a cache key: a cube map ([`dds_cube_image`]) for a key that asks
/// for one, else [`dds_texture`] for the usage with the levels `out` says left out (the
/// Texture size setting, [`mip_skip`], or a level asked for: [`TextureCache::reload_at`]).
fn decode(bytes: &[u8], cube: bool, usage: TextureUsage, bc_supported: bool, out: LevelsOut) -> Result<DecodedTexture, String> {
    if cube {
        dds_cube_image(bytes, usage == TextureUsage::Color, bc_supported).map(DecodedTexture::from)
    } else {
        // The cache's flat textures are the ones the texture size setting shrinks (#3780),
        // but for the menus' pictures ([`load_file`]).
        crate::guard::guarded(|| dds_image_levels(bytes, usage, bc_supported, false, out))
    }
}

/// The image for a cache key's file (`file`: its resolved path, a cube map's without
/// [`CUBE_KEY`]), with `skip` levels left out of a flat texture (the Texture size setting,
/// [`mip_skip`]). Bytes read ahead (`ahead`, [`TextureCache::offer`]) are decoded as they
/// are. Otherwise, when the setting leaves levels out of a flat texture, only the levels kept
/// are read ([`read_kept_levels`]); when that does not apply or fails, the file is read whole
/// and decoded as before, so the image is the same either way. A flat texture's image comes
/// with its residency record ([`Residency`]).
#[cfg(test)]
fn load_file(data: &GameData, file: &str, cube: bool, usage: TextureUsage, bc_supported: bool, ahead: Option<Vec<u8>>, skip: u8) -> Result<DecodedTexture, String> {
    load_file_as(data, file, cube, usage, bc_supported, ahead, skip, false)
}

/// [`load_file`], with texture streaming's start rule when `stream` is set (the caller asked
/// [`WorkerTextures::stream_request`]): a flat texture whose file is long enough
/// ([`stream_start_level`]) starts at that level, and its record says it is streamed.
#[allow(clippy::too_many_arguments)]
fn load_file_as(data: &GameData, file: &str, cube: bool, usage: TextureUsage, bc_supported: bool, ahead: Option<Vec<u8>>, skip: u8, stream: bool) -> Result<DecodedTexture, String> {
    let stream = stream && !cube;
    // The menus' pictures keep their full size ([`keeps_full_size`]).
    let skip = if keeps_full_size(file) { 0 } else { skip };
    let out = if stream { LevelsOut::Start(skip) } else { LevelsOut::Setting(skip) };
    let mut decoded = load_levels(data, file, cube, usage, bc_supported, ahead, out, &mut ReadTimes::default())?;
    if !cube {
        decoded.residency = Some(Residency {
            path: file.to_string(),
            source: data.vfs.source_kind(file),
            file_levels: decoded.file_levels,
            top_level: decoded.top_level,
            floor: u32::from(skip),
            streamed: stream && stream_start_level(u32::from(skip), decoded.file_levels).is_some(),
        });
    }
    Ok(decoded)
}

/// [`load_file`]'s image without the residency record, with the levels `out` says left out,
/// adding the time spent reading and decoding to `times`. A read in part is tried when any
/// level may be left out of a flat texture whose bytes were not read ahead.
#[allow(clippy::too_many_arguments)]
fn load_levels(
    data: &GameData,
    file: &str,
    cube: bool,
    usage: TextureUsage,
    bc_supported: bool,
    ahead: Option<Vec<u8>>,
    out: LevelsOut,
    times: &mut ReadTimes,
) -> Result<DecodedTexture, String> {
    let kept = if ahead.is_none() && !cube && out.any() {
        let _span = bevy::log::info_span!("texture::read_kept").entered();
        read_levels(data, file, usage, bc_supported, out, times)
    } else {
        None
    };
    match kept {
        Some(decoded) => Ok(decoded),
        None => {
            let read_span = bevy::log::info_span!("texture::read").entered();
            let read_from = std::time::Instant::now();
            let read = ahead.or_else(|| data.read(file));
            times.read += read_from.elapsed();
            drop(read_span);
            let _decode_span = bevy::log::info_span!("texture::decode").entered();
            let bytes = read.ok_or_else(|| {
                crate::data::note_absent(data, file);
                "not in any archive".to_string()
            })?;
            let decode_from = std::time::Instant::now();
            let decoded = decode(&bytes, cube, usage, bc_supported, out);
            times.decode += decode_from.elapsed();
            decoded
        }
    }
}

/// Flat textures loaded by reading only the levels the Texture size setting keeps
/// ([`read_kept_levels`]), the bytes of the larger levels left unread on disk by that, and
/// the reads in part that fell back to a whole read. For [`ranged_summary`].
static RANGED_LOADS: AtomicU64 = AtomicU64::new(0);
static RANGED_UNREAD: AtomicU64 = AtomicU64::new(0);
static RANGED_FALLBACKS: AtomicU64 = AtomicU64::new(0);

/// One line of what reading the kept levels alone did over the run: `textures read in part:
/// 812 loaded from their kept levels, 431.2 MiB left unread; 3 read whole after all`.
pub fn ranged_summary() -> String {
    format!(
        "textures read in part: {} loaded from their kept levels, {:.1} MiB left unread; {} read whole after all",
        RANGED_LOADS.load(Ordering::Relaxed),
        RANGED_UNREAD.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0),
        RANGED_FALLBACKS.load(Ordering::Relaxed)
    )
}

/// The image of the flat texture at `file` with `skip` levels left out (`skip` > 0), read in
/// part: the headers first (one read of [`fnv_dds::HEADER_FETCH_LEN`] bytes), then the bytes
/// of the levels kept, from the first one kept to the end of the chain (a file stores its
/// largest level first, docs/spec-notes/dds.md). The image equals [`decode`]'s of the whole
/// file ([`decode_levels`] takes the same levels).
///
/// `None` sends the caller to the whole read: when no source has the file (the whole read
/// says so), when the test aid names it ([`GameData::read_range`]), when the setting leaves
/// no level of this texture out (a small one: [`skip_levels`]) and when the file is a
/// compressed archive entry [design: there is no reading a part of a zlib stream, so a read
/// in part inflates the whole entry; two reads would inflate it twice where one whole read
/// inflates it once]. Any failure of the read in part (a header not read here, a short file,
/// a level that does not decode) also falls back, with one debug line, so no texture fails
/// to load that the whole read loads; the whole read then reports a broken file as before.
#[cfg(test)]
fn read_kept_levels(data: &GameData, file: &str, usage: TextureUsage, bc_supported: bool, skip: u8) -> Option<DecodedTexture> {
    read_levels(data, file, usage, bc_supported, LevelsOut::Setting(skip), &mut ReadTimes::default())
}

/// [`read_kept_levels`] with the levels left out given as [`LevelsOut`], adding the time
/// spent in the two reads and in the decode to `times`.
fn read_levels(data: &GameData, file: &str, usage: TextureUsage, bc_supported: bool, out: LevelsOut, times: &mut ReadTimes) -> Option<DecodedTexture> {
    if data.vfs.source_kind(file)? == fnv_vfs::SourceKind::Compressed {
        return None;
    }
    let fall_back = |why: String| {
        RANGED_FALLBACKS.fetch_add(1, Ordering::Relaxed);
        debug!("texture size: {file} read whole ({why})");
        None
    };
    let read_from = std::time::Instant::now();
    let head = data.read_range(file, 0, fnv_dds::HEADER_FETCH_LEN);
    times.read += read_from.elapsed();
    let head = match head? {
        Ok((head, _)) => head,
        Err(e) => return fall_back(format!("header: {e}")),
    };
    let layout = match fnv_dds::DdsLayout::from_header(&head, None) {
        Ok(layout) => layout,
        Err(e) => return fall_back(e.to_string()),
    };
    let [face] = layout.levels.as_slice() else {
        return fall_back(format!("{} faces", layout.levels.len()));
    };
    let header = &layout.header;
    let kept = out.count(header.width, header.height, header.levels(), on_block_grid(header, layout.format, bc_supported)) as u32;
    // A normal map's alpha is measured on a small level, which may lie above the levels kept
    // when one side is short (`alpha_unpainted`): it is read too, and not uploaded.
    let first = match usage {
        TextureUsage::Normal => alpha_probe_level(header).map_or(kept, |m| m.min(kept)),
        _ => kept,
    };
    if first == 0 {
        return None;
    }
    let (Some(from), Some(last)) = (face.get(first as usize), face.last()) else {
        return fall_back(format!("level {first} of {}", face.len()));
    };
    let Ok(len) = usize::try_from(last.end - from.start) else {
        return fall_back("levels too long".into());
    };
    let read_from = std::time::Instant::now();
    let body = data.read_range(file, from.start, len);
    times.read += read_from.elapsed();
    let body = match body? {
        Ok((body, _)) => body,
        Err(e) => return fall_back(format!("levels: {e}")),
    };
    let decode_from = std::time::Instant::now();
    let levels = DdsLevels::from_parts(&head, first, &body);
    let decoded = levels.map(|levels| crate::guard::guarded(|| decode_levels(&levels, usage, bc_supported, false, out)));
    times.decode += decode_from.elapsed();
    let decoded = match decoded {
        Ok(decoded) => decoded,
        Err(e) => return fall_back(e.to_string()),
    };
    match decoded {
        Ok(decoded) => {
            RANGED_LOADS.fetch_add(1, Ordering::Relaxed);
            RANGED_UNREAD.fetch_add(from.start.saturating_sub(fnv_dds::HEADER_FETCH_LEN as u64), Ordering::Relaxed);
            Some(decoded)
        }
        Err(e) => fall_back(e),
    }
}

/// Whether a texture the cache loads keeps every level whatever the texture size setting
/// ([`mip_skip`]): a picture in an `interface` folder (`textures\interface\`, or a DLC's
/// `textures\dlc04\interface\`), as the main menu, the loading screens and the credits draw
/// them through the cache. [design: the row says menus keep full size (#3780); the base
/// game's loading-screen pictures lie in such folders, docs/spec-notes/loading-screens.md;
/// a mod's loading screen named elsewhere is cut like a world texture]
fn keeps_full_size(path: &str) -> bool {
    path.contains("\\interface\\")
}

/// Build a cube-map GPU image from DDS bytes: the six faces in the file's order (+X, -X,
/// +Y, -Y, +Z, -Z [documented: Microsoft's DDS documentation, "Cubic Environment Maps"]),
/// each with its mip chain, as the six layers of a texture viewed as a cube. An error for a
/// file that is not a cube map with all six faces. Block-compressed faces are decoded when
/// the device cannot sample them or their side is not a multiple of 4, as in [`dds_image`].
pub fn dds_cube_image(bytes: &[u8], srgb: bool, bc_supported: bool) -> Result<Image, String> {
    crate::guard::guarded(|| dds_cube_image_unguarded(bytes, srgb, bc_supported))
}

fn dds_cube_image_unguarded(bytes: &[u8], srgb: bool, bc_supported: bool) -> Result<Image, String> {
    let dds = Dds::parse(bytes).map_err(|e| e.to_string())?;
    if !dds.header.is_cubemap() {
        return Err(NOT_A_CUBE.into());
    }
    if dds.levels.len() != 6 {
        return Err(format!("a cube map with {} face(s), not six", dds.levels.len()));
    }
    let (w, h) = (dds.header.width, dds.header.height);
    if w != h {
        return Err(format!("cube faces of {w}x{h} are not square"));
    }
    let mips = dds.levels[0].len() as u32;
    let block = matches!(dds.format, Format::Dxt1 | Format::Dxt3 | Format::Dxt5);
    let compressed = block && bc_supported && w % 4 == 0;
    let mut data = Vec::new();
    for face in &dds.levels {
        if face.len() as u32 != mips {
            return Err("cube faces with different mip counts".into());
        }
        for (m, l) in face.iter().enumerate() {
            if compressed {
                data.extend_from_slice(l);
            } else if block {
                let (lw, lh) = dds.header.level_dims(m as u32);
                data.extend(fnv_dds::decode_blocks(dds.format, lw, lh, l).ok_or("block data too short")?);
            } else {
                data.extend(to_rgba8(dds.format, l).ok_or("unsupported layout")?);
            }
        }
    }
    let format = match (compressed, dds.format, srgb) {
        (true, Format::Dxt1, true) => TextureFormat::Bc1RgbaUnormSrgb,
        (true, Format::Dxt1, false) => TextureFormat::Bc1RgbaUnorm,
        (true, Format::Dxt3, true) => TextureFormat::Bc2RgbaUnormSrgb,
        (true, Format::Dxt3, false) => TextureFormat::Bc2RgbaUnorm,
        (true, _, true) => TextureFormat::Bc3RgbaUnormSrgb,
        (true, _, false) => TextureFormat::Bc3RgbaUnorm,
        (false, _, true) => TextureFormat::Rgba8UnormSrgb,
        (false, _, false) => TextureFormat::Rgba8Unorm,
    };
    let mut img = checked_image_layers(w, h, mips, 6, format, data)?;
    img.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::Cube), ..default() });
    img.sampler = sampler();
    Ok(img)
}

/// The largest side of a texture taken from a file. Above every texture the game ships
/// (4096 at most [observed]) and within what desktop GPUs take; a larger size in a file
/// is a broken header.
pub const MAX_TEXTURE_SIDE: u32 = 16384;

/// A 2D image of `w`×`h` with `mips` levels whose bytes are `data`, or why the GPU would
/// refuse it. Bevy closes the game on a texture the GPU refuses (a zero or oversized
/// side, more levels than the size allows), and the render thread panics when the data
/// is shorter than the size says; so every image made from a file's numbers is built
/// here (docs/design/broken-files.md).
pub fn checked_image(w: u32, h: u32, mips: u32, format: TextureFormat, data: Vec<u8>) -> Result<Image, String> {
    checked_image_layers(w, h, mips, 1, format, data)
}

/// [`checked_image`] with `layers` layers, each with its whole mip chain in turn.
fn checked_image_layers(w: u32, h: u32, mips: u32, layers: u32, format: TextureFormat, data: Vec<u8>) -> Result<Image, String> {
    if w == 0 || h == 0 || w > MAX_TEXTURE_SIDE || h > MAX_TEXTURE_SIDE {
        return Err(format!("size {w}x{h} out of range (1 to {MAX_TEXTURE_SIDE})"));
    }
    let most = 32 - w.max(h).leading_zeros();
    if mips == 0 || mips > most {
        return Err(format!("{mips} mip levels for a {w}x{h} texture (at most {most})"));
    }
    let (bw, bh) = format.block_dimensions();
    let block = format.block_copy_size(None).ok_or("format has no single block size")? as usize;
    let expected: usize = (0..mips).map(|m| ((w >> m).max(1).div_ceil(bw) * (h >> m).max(1).div_ceil(bh)) as usize * block).sum::<usize>() * layers as usize;
    if data.len() != expected {
        return Err(format!("{} bytes of data for a {w}x{h} texture of {mips} levels ({expected} expected)", data.len()));
    }
    // Construct uninitialized so `mip_level_count` is set alongside full mip-chain `data`
    // without triggering Bevy `Image::new`'s single-mip byte-count check on uncompressed formats.
    let mut img = Image::new_uninit(Extent3d { width: w, height: h, depth_or_array_layers: layers }, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
    img.texture_descriptor.mip_level_count = mips;
    img.texture_descriptor.label = Some("dds texture");
    img.data = Some(data);
    Ok(img)
}

/// The GPU label of a game texture: its folder under `textures\` (`textures\clutter`),
/// so the GPU allocator's report (nvforever `stress_sample.rs`) tells what kinds of
/// texture it holds. One string per folder, made once.
fn folder_label(path: &str) -> &'static str {
    static LABELS: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    let mut parts = path.split('\\');
    let folder = match (parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), Some(_)) => format!("{a}\\{b}"),
        _ => "textures".to_string(),
    };
    let mut labels = LABELS.lock().expect("texture labels");
    labels.get_or_insert_with(HashMap::new).entry(folder).or_insert_with_key(|k| Box::leak(k.clone().into_boxed_str()))
}

/// The PC's own form of a texture a model names in a console's folder: the same path
/// with `\pc\` for `\xbox\`, when that file exists. [observed: the Pip-Boy models
/// (`pipboy3000\pipboyarm.nif` and the rest) name `textures\pipboy3000\xbox\english\
/// PipBoyArm01.dds`, whose buttons are labelled with the console's LT and RT, and
/// `pipboy3000\pc\english\pipboyarm01.dds` lies beside it, as do `ps3` and `ps3o`
/// forms; the owner's screenshots of the PC game show no such labels. hypothesis: the
/// PC game reads the `pc` folder's file; docs/spec-notes/pipboy.md §1]
pub fn pc_texture(path: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    let i = lower.find("\\xbox\\")?;
    let pc = format!("{}\\pc\\{}", &path[..i], &path[i + "\\xbox\\".len()..]);
    exists(&pc).then_some(pc)
}

/// The first-person form of a texture a model names: the same folder with `1stperson`
/// before the file name, when that file exists. [observed: `meshes\weapons\2handrifle\
/// laserrifle.nif`, the only laser rifle model, names `LaserRifle01.dds` (128x128), and
/// `1stpersonlaserrifle01.dds` (1024x1024) lies beside it; 413 of the 455 `1stperson`
/// textures in the archives, all weapons', have such a plain twin and no model names
/// them; the owner's screenshot of the game shows the gun's small print sharp in first
/// person. hypothesis: the game draws the first-person weapon with these;
/// docs/spec-notes/first-person-textures.md §3]
pub fn first_person_texture(path: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let path = fnv_vfs::texture_path(path);
    if is_first_person_texture(&path) {
        return None;
    }
    let file = path.rfind('\\').map_or(0, |i| i + 1);
    let first = format!("{}1stperson{}", &path[..file], &path[file..]);
    exists(&first).then_some(first)
}

/// Whether a texture's file name is in its first-person form (starts `1stperson`).
pub fn is_first_person_texture(path: &str) -> bool {
    let path = fnv_vfs::texture_path(path);
    let file = path.rfind('\\').map_or(0, |i| i + 1);
    path[file..].starts_with("1stperson")
}

impl TextureCache {
    /// Drop the textures nothing else holds (no live material uses them), after their
    /// grace time (`crate::release`); the number dropped. Keys: (path, usage, clamped).
    /// The textures held, for the stress census: an entry is idle when only the cache
    /// holds its image (it waits out its keep time).
    pub fn share(&self) -> crate::release::CacheShare {
        let mut s = crate::release::CacheShare::default();
        for (h, _, _) in self.map.values().chain(self.clamped.values()).flatten() {
            s.entries += 1;
            s.idle += usize::from(!crate::release::held_beyond(h, 1));
            s.images.insert(h.id());
        }
        s
    }

    /// The handles of the images the cache holds, clamped copies included (remembered
    /// failures hold none), for the GPU ledger ([`GpuLedger`](crate::release::GpuLedger)).
    pub fn handles(&self) -> impl Iterator<Item = &Handle<Image>> {
        self.map.values().chain(self.clamped.values()).flatten().map(|(h, ..)| h)
    }

    /// The copies of each image's handle the worker list holds ([`WorkerTextures`], kept
    /// `WORKER_KEEP_SECS` after the image went in): the cache's own beside its map's, so
    /// neither the sweep nor the GPU ledger takes them for a holder.
    pub fn worker_copies(&self) -> HashMap<AssetId<Image>, usize> {
        worker_copies(&self.workers.entries.lock().expect("worker textures"))
    }

    /// Drop the textures nothing has used for `keep.secs` ([`KeepLimits`](crate::release::KeepLimits)):
    /// counted from when the model or part that last held one went unused, where `hints`
    /// says (release.rs [`ImageHints`](crate::release::ImageHints)).
    /// A travel trim's sweep (`keep` is [`TRIM`](crate::release::TRIM)) drops the worker
    /// entries whose image went into the store whatever their age, and every sweep counts
    /// the worker list's copies of a handle as the cache's own ([`Self::worker_copies`]).
    pub fn release(&mut self, idle: &mut crate::release::Unused<(String, TextureUsage, bool)>, hints: &crate::release::ImageHints, now: f64, keep: crate::release::KeepLimits) -> usize {
        use crate::release::held_beyond;
        let mut ids = HashMap::new();
        let handles: Vec<_> = [(false, &self.map), (true, &self.clamped)]
            .into_iter()
            .flat_map(|(clamp, map)| map.iter().filter_map(move |((p, usage), h)| h.as_ref().map(|(h, _, _)| ((p.clone(), *usage, clamp), h))))
            .inspect(|(k, h)| {
                ids.insert(k.clone(), h.id());
            })
            .collect();
        self.ahead.retain(|_, (_, at)| now - *at < AHEAD_KEEP_SECS);
        // A worker may lose the canonical-key race while its distinct handle is
        // still sampled by a material. Keep that handle discoverable only while
        // an external owner holds it; canonical copies retain their usual grace
        // (none at a travel trim: the place left is gone, #5439).
        let canonical: std::collections::HashSet<_> = ids.values().copied().collect();
        let worker_keep = if keep == crate::release::TRIM { 0.0 } else { WORKER_KEEP_SECS };
        let copies = {
            let mut workers = self.workers.entries.lock().expect("worker textures");
            workers.retain(|_, w| {
                w.stored_at.is_none_or(|t| now - t < worker_keep)
                    || (!canonical.contains(&w.handle.id()) && held_beyond(&w.handle, 1))
            });
            worker_copies(&workers)
        };
        let entries: Vec<_> = handles.into_iter().map(|(k, h)| (k, held_beyond(h, 1 + copies.get(&h.id()).copied().unwrap_or(0)))).collect();
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        self.mesh_normals.retain(|id, _| canonical.contains(id) || copies.contains_key(id));
        let drop = idle.sweep_timed(now, entries, keep.secs, keep.max, |k| ids.get(k).and_then(|&id| hints.since(id)));
        for (k @ (p, usage, clamp), _) in &drop {
            if let Some(id) = ids.get(k) {
                self.mean_rgb.remove(id);
            }
            (if *clamp { &mut self.clamped } else { &mut self.map }).remove(&(p.clone(), *usage));
        }
        if !drop.is_empty() {
            self.prune_residency();
        }
        self.generation += u64::from(!drop.is_empty());
        drop.len()
    }

    /// After [`Self::release`] (with the same `idle`): drop the longest unused textures
    /// while the unused ones hold more than `bound` bytes, none unused for less than
    /// `min_age` seconds ([`TextureByteBound`](crate::release::TextureByteBound)); the
    /// number dropped and their bytes. An entry's bytes are its image's
    /// ([`image_bytes`](crate::release::image_bytes)); one not in `images` counts none.
    pub fn release_over_bytes(&mut self, idle: &mut crate::release::Unused<(String, TextureUsage, bool)>, images: &Assets<Image>, now: f64, bound: u64, min_age: f64) -> (usize, u64) {
        let (map, clamped) = (&self.map, &self.clamped);
        let bytes = |(p, usage, clamp): &(String, TextureUsage, bool)| {
            let h = (if *clamp { clamped } else { map }).get(&(p.clone(), *usage));
            h.and_then(|e| e.as_ref()).and_then(|(h, ..)| images.get(h.id())).map_or(0, crate::release::image_bytes)
        };
        let drop = idle.over_bytes(now, bound, min_age, bytes);
        for ((p, usage, clamp), _) in &drop {
            (if *clamp { &mut self.clamped } else { &mut self.map }).remove(&(p.clone(), *usage));
        }
        if !drop.is_empty() {
            self.prune_residency();
        }
        self.generation += u64::from(!drop.is_empty());
        (drop.len(), drop.iter().map(|(_, b)| b).sum())
    }
    /// Put the images worker threads decoded into the image store and the cache (a texture
    /// the main thread loaded meanwhile keeps its own; the worker's copy stays for the
    /// materials made with it); the number put in. `now`: real seconds.
    pub fn take_workers(&mut self, images: &mut Assets<Image>, now: f64) -> usize {
        let mut n = 0;
        let mut entries = self.workers.entries.lock().expect("worker textures");
        for (key, w) in entries.iter_mut() {
            let Some(mut image) = w.image.take() else { continue };
            filtering::publish(&mut image);
            let mean = mean_linear_rgb(&image);
            if images.insert(w.handle.id(), image).is_ok() {
                if let Some(rgb) = mean {
                    self.mean_rgb.insert(w.handle.id(), rgb);
                }
                // A texture the main thread loaded meanwhile keeps its own entry and record.
                if let Some(r) = w.residency.as_ref().filter(|_| !self.map.contains_key(key)) {
                    self.residency.insert(key.clone(), r.clone());
                }
                self.map.entry(key.clone()).or_insert_with(|| Some((w.handle.clone(), w.format, w.lacks_alpha)));
                n += 1;
            }
            w.stored_at = Some(now);
        }
        drop(entries);
        for (key, error) in self.workers.failed.lock().expect("worker textures").iter_mut() {
            let Some(e) = error.take() else { continue };
            if key.1 == TextureUsage::AlphaHeight {
                if !e.is_empty() {
                    bevy::log::info_once!("landscape heights: {} {e}; such textures stay flat (the only one said)", key.0);
                }
            } else {
                texture_failed(&mut self.failures, &key.0, &e);
            }
            self.map.entry(key.clone()).or_insert(None);
        }
        self.generation += u64::from(n > 0);
        n
    }

    /// The textures held now with their formats, for worker threads (`ModelCtx`
    /// keeps the copy while it is unchanged and in use). Weak: the copy holds none of them
    /// ([`TextureSnapshot`]); the cache's handles are all strong (made by the image store).
    pub fn snapshot(&self, images: &Assets<Image>) -> TextureSnapshot {
        TextureSnapshot(
            self.map
                .iter()
                .filter_map(|(k, h)| {
                    let (h, _, lacks_alpha) = h.as_ref()?;
                    let Handle::Strong(strong) = h else { return None };
                    let format = images.get(h)?.texture_descriptor.format;
                    Some((k.clone(), SnapshotTexture { handle: Arc::downgrade(strong), format, lacks_alpha: *lacks_alpha }))
                })
                .collect(),
        )
    }

    /// Changes to the cache so far ([`Self::snapshot`]).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Number of non-world pinned texture entries observed by worker loads.
    pub fn pinned_count(&self) -> usize {
        self.workers.pinned.lock().expect("pinned textures").len()
    }

    /// The bytes of the texture file at `path` (resolved: [`resolved_path`]), read ahead on
    /// a worker thread, for the first load of it; kept unless it is loaded already.
    pub fn offer(&mut self, path: String, bytes: Vec<u8>, now: f64) {
        let loaded = TEXTURE_USAGES.iter().any(|&usage| self.map.contains_key(&(path.clone(), usage)) || self.clamped.contains_key(&(path.clone(), usage)));
        if !loaded {
            self.ahead.insert(path, (bytes, now));
        }
    }

    /// Whether the texture at the resolved path `path` is loaded (or failed to load), being
    /// put in from a worker thread, or its file read ahead ([`Self::offer`]): loading it
    /// reads no file.
    pub fn has_or_ahead(&self, path: &str) -> bool {
        let key = |usage: TextureUsage| (path.to_string(), usage);
        self.ahead.contains_key(path)
            || TEXTURE_USAGES.iter().any(|&usage| self.map.contains_key(&key(usage)) || self.workers.entries.lock().expect("worker textures").contains_key(&key(usage)))
    }

    /// Textures loaded and held now (failures not counted).
    pub fn len(&self) -> usize {
        self.map
            .values()
            .chain(self.clamped.values())
            .filter(|h| h.is_some())
            .count()
            + self.grass.values().filter(|h| h.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Load (once) the texture at a NIF texture path (the PC's own form of it, if any:
    /// [`pc_texture`]).
    pub fn get(
        &mut self,
        raw_path: &str,
        srgb: bool,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<Handle<Image>> {
        self.load(raw_path, TextureUsage::from_srgb(srgb), false, data, images, formats).map(|(h, _, _)| h)
    }

    /// Like [`Self::get`], a copy of the texture whose sampler clamps at its edges
    /// instead of repeating (the grass atlas, nvforever `grass.rs`).
    pub fn get_clamped(
        &mut self,
        raw_path: &str,
        srgb: bool,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<Handle<Image>> {
        self.load(raw_path, TextureUsage::from_srgb(srgb), true, data, images, formats).map(|(h, _, _)| h)
    }

    /// Load a grass atlas with clamped edges and Castano alpha-coverage-preserving mipmaps
    /// calibrated to `alpha_cutoff` (in-place BC3/BC2/RGBA8 alpha rewrite, zero extra VRAM).
    /// Prevents both box-filtered alpha erosion and broken binary-thresholded DDS mips from
    /// discarding distant grass fragments (especially under 1x DLSS/FSR/TAA without MSAA A2C).
    pub fn get_grass(
        &mut self,
        raw_path: &str,
        srgb: bool,
        alpha_cutoff: f32,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<Handle<Image>> {
        let usage = TextureUsage::from_srgb(srgb);
        let cutoff = if alpha_cutoff.is_finite() { alpha_cutoff.clamp(0.05, 0.95) } else { 0.5 };
        let cutoff_u8 = (cutoff * 255.0).round() as u8;
        let path = resolved_texture_key(raw_path, |p| data.vfs.exists(p));
        let key = (path.clone(), usage, cutoff_u8);
        if let Some(h) = self.grass.get(&key) {
            return h.clone().map(|(h, _)| h);
        }
        let bc = formats.is_none_or(|f| f.0.contains(CompressedImageFormats::BC));
        let (file, cube) = split_cube(&path);
        let read = self.ahead.remove(file).map(|(bytes, _)| bytes).or_else(|| data.read(file));
        let result = match read {
            None => Err("not in any archive".to_string()),
            Some(bytes) => decode(&bytes, cube, usage, bc, LevelsOut::Setting(mip_skip())),
        };
        let handle = match result {
            Ok(DecodedTexture { mut image, lacks_alpha, srgb_code, source, .. }) => {
                image.texture_descriptor.label = Some(folder_label(file));
                crate::authored::srgb_warning(&self.workers.authored, file, usage, srgb_code);
                let size = image.texture_descriptor.size;
                crate::authored::note_source(&self.workers.authored, file, source, (size.width, size.height));
                if let ImageSampler::Descriptor(d) = &mut image.sampler {
                    d.address_mode_u = ImageAddressMode::ClampToEdge;
                    d.address_mode_v = ImageAddressMode::ClampToEdge;
                }
                preserve_alpha_coverage_mips(&mut image, cutoff);
                let mean = mean_linear_rgb(&image);
                let img_handle = images.add(image);
                if let Some(rgb) = mean {
                    self.mean_rgb.insert(img_handle.id(), rgb);
                }
                Some((img_handle, lacks_alpha))
            }
            Err(e) => {
                texture_failed(&mut self.failures, &path, &e);
                None
            }
        };
        self.grass.insert(key, handle.clone());
        self.generation += 1;
        handle.map(|(h, _)| h)
    }

    /// Load for a material normal slot, returning the source's no-alpha flag.
    /// Synthesized BC5 storage alpha must not become a specular mask.
    pub fn normal(
        &mut self,
        raw_path: &str,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<(Handle<Image>, bool)> {
        self.normal_with_format(raw_path, data, images, formats)
            .map(|(image, _, lacks_alpha)| (image, lacks_alpha))
    }

    /// Like `Self::normal`, with the loaded format retained after render extraction takes
    /// the image out of the main-world asset store.
    pub fn normal_with_format(
        &mut self,
        raw_path: &str,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<(Handle<Image>, TextureFormat, bool)> {
        self.load(raw_path, TextureUsage::Normal, false, data, images, formats)
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(crate) fn record_mesh_normals(&mut self, normals: impl Iterator<Item = AssetId<Image>>) {
        let before = self.mesh_normals.len();
        for id in normals {
            self.mesh_normals.entry(id).or_default();
        }
        self.mesh_normals_changed |= self.mesh_normals.len() != before;
    }

    /// Resolve an original that a prepared mesh actually uses, including a worker handle
    /// that lost the canonical-key race. A miss must not load the original.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn ready_mesh_normal(&self, path: String, images: &Assets<Image>) -> Option<Handle<Image>> {
        if self.mesh_normals.is_empty() {
            return None;
        }
        let key = (path, TextureUsage::Normal);
        let confirmed = |h: &Handle<Image>| self.mesh_normals.contains_key(&h.id()) && images.contains(h);
        self.map.get(&key).and_then(Option::as_ref)
            .map(|(h, _, _)| h).filter(|h| confirmed(h)).cloned()
            .or_else(|| {
                let workers = self.workers.entries.lock().expect("worker textures");
                workers.get(&key).map(|w| &w.handle).filter(|h| confirmed(h)).cloned()
            })
    }

    /// Existing terrain variants whose mesh originals have arrived since the last check.
    /// The caller checks GPU readiness before replacing any live material's binding.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub fn terrain_normal_replacements(&mut self, images: &Assets<Image>) -> Vec<(AssetId<Image>, Handle<Image>)> {
        if !std::mem::take(&mut self.mesh_normals_changed) {
            return Vec::new();
        }
        self.map.iter().filter_map(|((path, usage), variant)| {
            if *usage != TextureUsage::TerrainNormalBc1 {
                return None;
            }
            let old = variant.as_ref()?.0.id();
            Some((old, self.ready_mesh_normal(path.clone(), images)?))
        }).collect()
    }

    /// The cache no longer needs these variants once terrain has rebound. Other readers
    /// (for example an extracted material) keep their own handles until done.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub fn retire_terrain_normals(&mut self, rebound: &HashMap<AssetId<Image>, Handle<Image>>) {
        for image in rebound.values() {
            if let Some(uploaded) = self.mesh_normals.get_mut(&image.id()) {
                *uploaded = true;
            }
        }
        self.map.retain(|(_, usage), v| {
            *usage != TextureUsage::TerrainNormalBc1
                || !v.as_ref().is_some_and(|(h, _, _)| rebound.contains_key(&h.id()))
        });
        self.prune_residency();
    }

    /// Terrain can reuse a prepared mesh's original normal, including a worker handle
    /// that lost the canonical-key race. Otherwise keep the BC1 path without loading an
    /// original just to check for sharing.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub fn terrain_normal_bc1(
        &mut self,
        raw_path: &str,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<Handle<Image>> {
        let path = resolved_texture_key(raw_path, |p| data.vfs.exists(p));
        if let Some(original) = self.ready_mesh_normal(path.clone(), images) {
            if self.mesh_normals[&original.id()] {
                return Some(original);
            }
            // The mesh can arrive first. Queue its upload check when terrain joins it.
            self.mesh_normals_changed = true;
        }
        self.load_key(path, TextureUsage::TerrainNormalBc1, false, data, images, formats).map(|(image, _, _)| image)
    }

    /// Load (once) the file at exactly `path` in role `usage`: normalised only, never turned
    /// to another file by [`resolved_path`]. For an authored set's members, by the path the
    /// index names (#2981).
    pub(crate) fn exact(
        &mut self,
        path: &str,
        usage: TextureUsage,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<(Handle<Image>, bool)> {
        self.load_key(fnv_vfs::normalize(path), usage, false, data, images, formats)
            .map(|(image, _, lacks_alpha)| (image, lacks_alpha))
    }

    /// The deepest an authored set's height map may be drawn, in texture-coordinate units: the
    /// end of the scalar range (`fnv_pbr::PARALLAX_DEPTH_RANGE`), for marches that share one
    /// step grid across sets (nvforever terrain.rs `PARALLAX_SCALE`).
    pub const AUTHORED_HEIGHT_MAX_DEPTH: f32 = *fnv_pbr::PARALLAX_DEPTH_RANGE.end();

    /// The authored height map (`_p`) for a texture drawn outside the NIF shapes, with its
    /// depth (UV units): the set the index finds for the texture's resolved path, as a shape's
    /// diffuse finds it, of which only the `_p` is loaded (`crate::authored::find_height`).
    /// For the landscape's texture layers (nvforever terrain.rs "Parallax", #3322) [design].
    /// `None` while the run's Authored materials state is off (`crate::authored::enabled`),
    /// for a texture no set may take (`crate::authored::key_eligible`), without a set or
    /// without a height map to draw.
    pub fn authored_height(
        &mut self,
        raw_path: &str,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<(Handle<Image>, f32)> {
        self.authored_height_with(crate::authored::enabled(), raw_path, data, images, formats)
    }

    /// [`Self::authored_height`] with the setting's state given (the tests').
    pub(crate) fn authored_height_with(
        &mut self,
        enabled: bool,
        raw_path: &str,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<(Handle<Image>, f32)> {
        let key = resolved_path(raw_path, |p| data.vfs.exists(p));
        if !crate::authored::key_eligible(&key) {
            return None;
        }
        let workers = self.workers.clone();
        let height = crate::authored::find_height(data, enabled, &key, &workers.authored, |path, usage| {
            let (h, _) = self.exact(path, usage, data, images, formats)?;
            let format = images.get(&h).map(|i| i.texture_descriptor.format);
            Some((h, format))
        })?;
        Some((height.depth_map?, height.depth_scale))
    }

    /// A landscape diffuse's alpha as a height map, for texture packs in the convention of
    /// the original's terrain parallax shaders (#3486; docs/spec-notes/pbr-materials.md
    /// "Heights from a ground pack's diffuse alpha") [design], and its depth
    /// ([`ALPHA_HEIGHT_DEPTH`]): `None` without one, while the run's Authored materials state
    /// is off, and whenever the authored index knows an active set for the diffuse
    /// (`PbrIndex::lookup`), with a `_p` or not: the set alone decides then. The caller asks
    /// only for landscape layers, before their picture is loaded (the file may be read ahead).
    pub fn alpha_height(
        &mut self,
        raw_path: &str,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<(Handle<Image>, f32)> {
        self.alpha_height_with(crate::authored::enabled(), raw_path, data, images, formats)
    }

    /// [`Self::alpha_height`] with the setting's state given (the tests').
    pub(crate) fn alpha_height_with(
        &mut self,
        enabled: bool,
        raw_path: &str,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<(Handle<Image>, f32)> {
        let path = resolved_path(raw_path, |p| data.vfs.exists(p));
        if !enabled || !crate::authored::key_eligible(&path) || data.pbr_index().lookup(&path).is_some() || formats.is_some_and(|f| !f.0.contains(CompressedImageFormats::BC)) {
            return None;
        }
        let key = (path, TextureUsage::AlphaHeight);
        if let Some(h) = self.map.get(&key) {
            return h.clone().map(|(h, _, _)| (h, ALPHA_HEIGHT_DEPTH));
        }
        // Decoded or checked on a worker thread ([`TextureWarmer::terrain_heights`]).
        {
            let mut entries = self.workers.entries.lock().expect("worker textures");
            if let Some(w) = entries.get_mut(&key) {
                if let Some(mut image) = w.image.take() {
                    filtering::publish(&mut image);
                    let _ = images.insert(w.handle.id(), image);
                    w.stored_at = Some(0.0);
                }
                let h = (w.handle.clone(), w.format, w.lacks_alpha);
                drop(entries);
                self.map.insert(key, Some(h.clone()));
                self.generation += 1;
                return Some((h.0, ALPHA_HEIGHT_DEPTH));
            }
            drop(entries);
            let mut failed = self.workers.failed.lock().expect("worker textures");
            if let Some(err) = failed.get_mut(&key) {
                let err = err.take();
                drop(failed);
                if let Some(e) = err.filter(|e| !e.is_empty()) {
                    bevy::log::info_once!("landscape heights: {} {e}; such textures stay flat (the only one said)", key.0);
                }
                self.map.insert(key, None);
                self.generation += 1;
                return None;
            }
        }
        // The file may be read ahead for its picture: looked at, not taken.
        let bytes = self.ahead.get(&key.0).map(|(b, _)| std::borrow::Cow::Borrowed(b.as_slice())).or_else(|| data.read(&key.0).map(std::borrow::Cow::Owned));
        let found = match bytes.as_deref().map_or(Ok(None), |b| crate::guard::guarded(|| alpha_height_image(b))) {
            Ok(image) => image.map(|mut image| {
                image.texture_descriptor.label = Some(folder_label(&key.0));
                let format = image.texture_descriptor.format;
                (images.add(image), format, true)
            }),
            // A layout left out: said once.
            Err(e) => {
                bevy::log::info_once!("landscape heights: {} {e}; such textures stay flat (the only one said)", key.0);
                None
            }
        };
        self.map.insert(key, found.clone());
        self.generation += 1;
        found.map(|(h, _, _)| (h, ALPHA_HEIGHT_DEPTH))
    }

    fn load(
        &mut self,
        raw_path: &str,
        usage: TextureUsage,
        clamp: bool,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<CachedTexture> {
        let path = resolved_texture_key(raw_path, |p| data.vfs.exists(p));
        self.load_key(path, usage, clamp, data, images, formats)
    }

    fn load_key(
        &mut self,
        path: String,
        usage: TextureUsage,
        clamp: bool,
        data: &GameData,
        images: &mut Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Option<CachedTexture> {
        // Before the cache is looked in: a request outside a world model pins the texture.
        // A clamped copy is never streamed.
        let stream = self.workers.stream_request(&path, usage) && !clamp;
        if let Some(h) = (if clamp { &self.clamped } else { &self.map }).get(&(path.clone(), usage)) {
            return h.clone();
        }
        // Decoded on a worker thread: its handle (and its image, if still waiting).
        if !clamp {
            let mut entries = self.workers.entries.lock().expect("worker textures");
            if let Some(w) = entries.get_mut(&(path.clone(), usage)) {
                if let Some(mut image) = w.image.take() {
                    filtering::publish(&mut image);
                    let mean = mean_linear_rgb(&image);
                    if images.insert(w.handle.id(), image).is_ok() {
                        if let Some(rgb) = mean {
                            self.mean_rgb.insert(w.handle.id(), rgb);
                        }
                    }
                    w.stored_at = Some(0.0);
                }
                let h = (w.handle.clone(), w.format, w.lacks_alpha);
                let residency = w.residency.clone();
                drop(entries);
                if let Some(r) = residency {
                    self.residency.insert((path.clone(), usage), r);
                }
                self.map.insert((path, usage), Some(h.clone()));
                self.generation += 1;
                return Some(h);
            }
            drop(entries);
            // Negative-cache hit from a worker thread: skip repeating archive scans on the
            // main thread for a texture already proven missing or undecodable [design].
            let mut failed = self.workers.failed.lock().expect("worker textures");
            if let Some(err) = failed.get_mut(&(path.clone(), usage)) {
                let err = err.take();
                drop(failed);
                if let Some(e) = err {
                    texture_failed(&mut self.failures, &path, &e);
                }
                self.map.insert((path, usage), None);
                self.generation += 1;
                return None;
            }
        }
        let bc = formats.is_none_or(|f| f.0.contains(CompressedImageFormats::BC));
        // The file behind the key: a cube map's key is its path with [`CUBE_KEY`] added.
        let (file, cube) = split_cube(&path);
        let ahead = self.ahead.remove(file).map(|(bytes, _)| bytes);
        let result = load_file_as(data, file, cube, usage, bc, ahead, mip_skip(), stream);
        let handle = match result {
            Ok(DecodedTexture { mut image, lacks_alpha, srgb_code, source, file_size, residency, .. }) => {
                if let Some(r) = residency {
                    if clamp && streaming() {
                        // The record stays the plain image's, which streaming may have loaded
                        // at another level than this copy's.
                        self.residency.entry((path.clone(), usage)).or_insert(r);
                    } else {
                        self.residency.insert((path.clone(), usage), r);
                    }
                }
                image.texture_descriptor.label = Some(folder_label(file));
                #[cfg(any(target_os = "macos", target_os = "ios"))]
                if usage == TextureUsage::TerrainNormalBc1 && matches!(source, Some(Format::Dxt3 | Format::Dxt5))
                    && image.texture_descriptor.format == TextureFormat::Bc1RgbaUnorm
                {
                    bevy::log::info!("terrain BC1 prototype: converted {file} ({source:?}, {} bytes)", image.data.as_ref().map_or(0, Vec::len));
                }
                crate::authored::srgb_warning(&self.workers.authored, file, usage, srgb_code);
                // The file's own size, not the one left after the texture size setting.
                crate::authored::note_source(&self.workers.authored, file, source, file_size);
                if clamp {
                    if let ImageSampler::Descriptor(d) = &mut image.sampler {
                        d.address_mode_u = ImageAddressMode::ClampToEdge;
                        d.address_mode_v = ImageAddressMode::ClampToEdge;
                    }
                }
                let mean = mean_linear_rgb(&image);
                let format = image.texture_descriptor.format;
                let img_handle = images.add(image);
                if let Some(rgb) = mean {
                    self.mean_rgb.insert(img_handle.id(), rgb);
                }
                Some((img_handle, format, lacks_alpha))
            }
            Err(e) => {
                texture_failed(&mut self.failures, &path, &e);
                None
            }
        };
        (if clamp { &mut self.clamped } else { &mut self.map }).insert((path, usage), handle.clone());
        self.generation += 1;
        handle
    }
}

/// The fewest levels a texture reloaded at another level keeps ([`TextureCache::reload_at`]),
/// as the Texture size setting keeps ([`MIP_SKIP_MIN_LEVELS`]).
const RELOAD_MIN_LEVELS: u32 = MIP_SKIP_MIN_LEVELS;

/// A reload asked for ([`TextureCache::reload_at`]): its cache key, image, level and the read
/// running on the read pool.
struct PendingReload {
    key: (String, TextureUsage),
    id: AssetId<Image>,
    level: u32,
    task: bevy::tasks::Task<(Result<DecodedTexture, String>, ReadTimes)>,
}

/// A reload applied or given up ([`TextureCache::take_reloaded`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TextureReloaded {
    /// The cache key's resolved path and role.
    pub path: String,
    pub usage: TextureUsage,
    /// The image, the same handle before and after.
    pub id: AssetId<Image>,
    /// The file's level the image was asked to start at.
    pub level: u32,
    /// The image's GPU bytes before and after ([`image_bytes`](crate::release::image_bytes)),
    /// or why the texture was left as it was.
    pub result: Result<(u64, u64), String>,
    /// Time spent reading the file's levels and decoding them, on the read pool.
    pub read: std::time::Duration,
    pub decode: std::time::Duration,
}

/// A texture that may be reloaded at another level ([`TextureCache::reload_candidates`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReloadCandidate {
    pub path: String,
    pub usage: TextureUsage,
    pub id: AssetId<Image>,
    /// Its GPU bytes now ([`image_bytes`](crate::release::image_bytes)).
    pub bytes: u64,
    /// Something besides the cache holds the image (a material).
    pub in_use: bool,
    /// The file's level it starts at now, and the levels it may be reloaded at.
    pub top_level: u32,
    pub levels: std::ops::RangeInclusive<u32>,
}

impl TextureCache {
    /// The file levels the texture held at the cache key's resolved `path` in role `usage`
    /// may be reloaded at ([`Self::reload_at`]), with its handle, or why it may not be: it must
    /// be held with a residency record ([`Residency`]: flat textures the cache loaded from a
    /// mounted file) and be a plain 2D image, and from the record's floor (the Texture size
    /// setting's levels left out: a reload never goes above it) to where
    /// [`RELOAD_MIN_LEVELS`] levels are left. A texture with a clamped copy is left out
    /// [design: the copy is another image of the same file sharing the record; reloading one
    /// would leave the record wrong for the other].
    fn reload_range(&self, path: &str, usage: TextureUsage, images: &Assets<Image>) -> Result<(std::ops::RangeInclusive<u32>, &Handle<Image>), String> {
        let key = (path.to_string(), usage);
        let Some(Some((handle, ..))) = self.map.get(&key) else { return Err("not held".into()) };
        if self.clamped.get(&key).is_some_and(Option::is_some) {
            return Err("it has a clamped copy".into());
        }
        let Some(r) = self.residency.get(&key) else { return Err("no residency record".into()) };
        if r.source.is_none() {
            return Err("its file is in no source".into());
        }
        let Some(image) = images.get(handle.id()) else { return Err("its image is not in the image store".into()) };
        let d = &image.texture_descriptor;
        if d.dimension != TextureDimension::D2 || d.size.depth_or_array_layers != 1 || image.texture_view_descriptor.is_some() {
            return Err("not a plain 2D image".into());
        }
        let highest = r.file_levels.saturating_sub(RELOAD_MIN_LEVELS);
        if r.floor > highest {
            return Err(format!("{} levels in the file leave no level to change to", r.file_levels));
        }
        Ok((r.floor..=highest, handle))
    }

    /// The textures that may be reloaded at a level other than their own now, for a caller
    /// that picks some (nvforever's texture swap test aid).
    pub fn reload_candidates(&self, images: &Assets<Image>) -> Vec<ReloadCandidate> {
        self.map
            .iter()
            .filter_map(|((path, usage), entry)| {
                let (handle, ..) = entry.as_ref()?;
                let (levels, _) = self.reload_range(path, *usage, images).ok()?;
                let top_level = self.residency.get(&(path.clone(), *usage))?.top_level;
                // No other level to go to.
                if levels.start() == levels.end() && levels.contains(&top_level) {
                    return None;
                }
                Some(ReloadCandidate {
                    path: path.clone(),
                    usage: *usage,
                    id: handle.id(),
                    bytes: images.get(handle.id()).map_or(0, crate::release::image_bytes),
                    in_use: crate::release::held_beyond(handle, 1),
                    top_level,
                    levels,
                })
            })
            .collect()
    }

    /// Reload the texture held at the cache key's resolved `path` in role `usage` with its
    /// largest level being the file's level `level` (one more or one fewer than now makes it
    /// a quarter or four times the size), in place: the same handle, so every material that
    /// holds it keeps it. The file's levels are read and decoded on the read pool (the far
    /// class: [`crate::read_pool::spawn_at`]); [`Self::finish_reloads`] puts the image in
    /// once read. The render world's follower ([`view_swap`]) is told of the image now, before
    /// the new one can reach the GPU, so it knows the view the materials hold.
    ///
    /// Refused (nothing changes) for a texture [`Self::reload_range`] leaves out, a level
    /// outside its range or its own level now, and a texture with a reload pending. The
    /// image's id on success.
    pub fn reload_at(
        &mut self,
        path: &str,
        usage: TextureUsage,
        level: u32,
        data: &GameData,
        images: &Assets<Image>,
        formats: Option<&CompressedImageFormatSupport>,
    ) -> Result<AssetId<Image>, String> {
        let (range, handle) = self.reload_range(path, usage, images)?;
        let id = handle.id();
        if !range.contains(&level) {
            return Err(format!("level {level} is outside {}..={}", range.start(), range.end()));
        }
        let key = (path.to_string(), usage);
        let r = self.residency.get(&key).ok_or("no residency record")?;
        if r.top_level == level {
            return Err(format!("it is at level {level} already"));
        }
        if self.reloads.iter().any(|p| p.key == key) {
            return Err("a reload of it is pending".into());
        }
        let bc = formats.is_none_or(|f| f.0.contains(CompressedImageFormats::BC));
        let (data, file) = (data.clone(), r.path.clone());
        // A promotion (a larger level, a texture in view getting sharper) reads in the near
        // class, ahead of far reads; a demotion (memory given back) can wait.
        let class = if level < r.top_level { crate::read_pool::ReadClass::Near } else { crate::read_pool::ReadClass::Far };
        let priority = crate::read_pool::ReadPriority::new(class, 0);
        let (task, _) = crate::read_pool::spawn_at(priority, async move {
            let mut times = ReadTimes::default();
            let decoded = load_levels(&data, &file, false, usage, bc, None, LevelsOut::Exact(level), &mut times);
            (decoded, times)
        });
        self.view_swaps.watch(id);
        self.reloads.push(PendingReload { key, id, level, task });
        Ok(id)
    }

    /// Whether reloads are pending ([`Self::reload_at`]).
    pub fn reloading(&self) -> bool {
        !self.reloads.is_empty()
    }

    /// Land the pending reloads together, once every one of them is read, instead of each as
    /// soon as its own read is done ([`Self::finish_reloads`]): for a caller that measures
    /// the reloads it asked as one (nvforever's texture swap aid). Off by default.
    pub fn land_reloads_together(&mut self, on: bool) {
        self.reload_batch = on;
    }

    /// Put in the image of each pending reload whose read is done, in this frame; the number
    /// put in. The others stay pending (all of them while [`Self::land_reloads_together`] is
    /// on and one is still reading). Each keeps its handle, its GPU label and its sampler
    /// (addressing and filtering, as [`filtering::publish`] sets for an image published now),
    /// and its record's level follows. A reload that failed, or whose texture the cache let go
    /// or gave another image meanwhile, changes nothing. Each outcome goes to
    /// [`Self::take_reloaded`].
    pub fn finish_reloads(&mut self, images: &mut Assets<Image>) -> usize {
        if self.reloads.is_empty() || (self.reload_batch && !self.reloads.iter().all(|p| p.task.is_finished())) {
            return 0;
        }
        let (done, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.reloads).into_iter().partition(|p| p.task.is_finished());
        self.reloads = waiting;
        let mut applied = 0;
        for mut pending in done {
            let Some((decoded, times)) = bevy::tasks::futures::check_ready(&mut pending.task) else {
                self.view_swaps.unwatch(pending.id);
                continue;
            };
            let result = self.apply_reload(&pending, decoded, images);
            if result.is_ok() {
                applied += 1;
            } else {
                self.view_swaps.unwatch(pending.id);
            }
            let (path, usage) = pending.key;
            self.reloaded.push(TextureReloaded { path, usage, id: pending.id, level: pending.level, result, read: times.read, decode: times.decode });
        }
        applied
    }

    /// One reload's image put in place of the old one ([`Self::finish_reloads`]): the bytes
    /// before and after, or why nothing changed.
    fn apply_reload(&mut self, pending: &PendingReload, decoded: Result<DecodedTexture, String>, images: &mut Assets<Image>) -> Result<(u64, u64), String> {
        let mut decoded = decoded?;
        let held = self.map.get(&pending.key).and_then(Option::as_ref).is_some_and(|(h, ..)| h.id() == pending.id);
        if !held || !self.residency.contains_key(&pending.key) {
            return Err("the cache let it go meanwhile".into());
        }
        let old = images.get(pending.id).ok_or("its image is gone")?;
        if decoded.top_level != pending.level {
            return Err(format!("read at level {} instead of {}", decoded.top_level, pending.level));
        }
        let before = crate::release::image_bytes(old);
        decoded.image.texture_descriptor.label = old.texture_descriptor.label;
        decoded.image.sampler = old.sampler.clone();
        decoded.image.asset_usage = old.asset_usage;
        filtering::publish(&mut decoded.image);
        let after = crate::release::image_bytes(&decoded.image);
        let format = decoded.image.texture_descriptor.format;
        images.insert(pending.id, decoded.image).map_err(|e| format!("not put in: {e:?}"))?;
        // The entry names the image's format, which a level off the block grid changes.
        if let Some(Some(entry)) = self.map.get_mut(&pending.key) {
            entry.1 = format;
        }
        if let Some(r) = self.residency.get_mut(&pending.key) {
            r.top_level = pending.level;
        }
        // The workers' copy of the cache names each image's format, which a level off the
        // block grid changes (decoded on the CPU).
        self.generation += 1;
        Ok((before, after))
    }

    /// The reloads applied or given up since the last call ([`TextureReloaded`]).
    pub fn take_reloaded(&mut self) -> Vec<TextureReloaded> {
        std::mem::take(&mut self.reloaded)
    }

    /// The render world's follower of reloaded images ([`view_swap`]): how many material
    /// slots took a new view ([`view_swap::TextureViewSwaps::take_slots_changed`]).
    pub fn view_swaps(&self) -> &view_swap::TextureViewSwaps {
        &self.view_swaps
    }

    /// What texture streaming (nvforever `texture_streaming.rs`) may change now: the textures
    /// its start rule loaded low that it still owns ([`Residency::streamed`]) and that may be
    /// reloaded ([`Self::reload_at`]), and the ones to put back at their floor. A streamed
    /// texture that something other than a world model has asked for since (pinned:
    /// [`WorkerTextures::stream_request`]) stops being streamed here, for good, and is listed
    /// to be put back while it is below its floor. Empty while streaming is off.
    pub fn stream_census(&mut self, images: &Assets<Image>) -> StreamCensus {
        if !streaming() {
            return StreamCensus::default();
        }
        {
            let pinned = self.workers.pinned.lock().expect("pinned textures");
            for (key, r) in self.residency.iter_mut() {
                if r.streamed && pinned.contains(key) {
                    r.streamed = false;
                    if r.top_level > r.floor {
                        self.restores.insert(key.clone());
                    }
                }
            }
        }
        let residency = &self.residency;
        self.restores.retain(|key| residency.get(key).is_some_and(|r| !r.streamed && r.top_level > r.floor));
        let entry = |key: &(String, TextureUsage)| -> Option<StreamedTexture> {
            let r = self.residency.get(key)?;
            let (_, handle) = self.reload_range(&key.0, key.1, images).ok()?;
            let size = images.get(handle.id())?.texture_descriptor.size;
            let file_side = (u64::from(size.width.max(size.height)) << r.top_level).min(u64::from(u32::MAX)) as u32;
            Some(StreamedTexture { path: key.0.clone(), usage: key.1, id: handle.id(), top_level: r.top_level, floor: r.floor, file_levels: r.file_levels, file_side })
        };
        StreamCensus {
            streamed: self.residency.iter().filter(|(_, r)| r.streamed).filter_map(|(key, _)| entry(key)).collect(),
            restore: self.restores.iter().filter_map(entry).collect(),
        }
    }
}

/// A texture texture streaming may reload ([`TextureCache::stream_census`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamedTexture {
    /// The cache key's resolved path and role, as [`TextureCache::reload_at`] takes them.
    pub path: String,
    pub usage: TextureUsage,
    /// Its image, the same handle across reloads.
    pub id: AssetId<Image>,
    /// The file's level it starts at now, its floor ([`Residency::floor`]) and the file's levels.
    pub top_level: u32,
    pub floor: u32,
    pub file_levels: u32,
    /// The longer side of the file's own largest level, in texels.
    pub file_side: u32,
}

/// What texture streaming may change now ([`TextureCache::stream_census`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamCensus {
    /// The textures it owns.
    pub streamed: Vec<StreamedTexture>,
    /// Textures it loaded low that are pinned since, to be put back at their floor once.
    pub restore: Vec<StreamedTexture>,
}

/// How a texture's alpha is spread over its top level: the shares of texels that are clear
/// (alpha 8 or less of 255), opaque (247 or more) and in between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlphaShares {
    pub clear: f32,
    pub opaque: f32,
    pub partial: f32,
}

impl AlphaShares {
    /// A cut-out mask: a part of the texture is clear and nearly all the rest opaque, the
    /// in-between texels being only the edges between them. The game's corn
    /// (`textures\landscape\plants\maize_d.dds`) is 32% clear, 60% opaque, 8% between
    /// [observed]; dirty glass and smoke are mostly in between.
    pub fn is_mask(self) -> bool {
        self.clear >= MASK_MIN_CLEAR && self.partial <= MASK_MAX_PARTIAL
    }
}

/// Least clear share of a cut-out mask [engineering choice: a texture with no hole is no
/// cut-out].
pub const MASK_MIN_CLEAR: f32 = 0.02;
/// Most in-between share of a cut-out mask [engineering choice from the survey of blended
/// alpha-tested shapes, docs/design/fsr-upscaling.md "Blended cut-outs": plants, lattices and
/// grave flowers lie at or under 0.12 (glass shards 0.12, corn 0.08); the next are hair at
/// 0.14 (excluded otherwise), explosion debris at 0.15, translucent glasses at 0.26 and up].
pub const MASK_MAX_PARTIAL: f32 = 0.13;

/// The alpha shares of a DDS file's top level, read from at most about 16,000 of its
/// texels' blocks spread over it. `None` for files that do not parse and for layouts
/// without alpha.
pub fn alpha_shares(bytes: &[u8]) -> Option<AlphaShares> {
    let bytes = fnv_dds::normalize_dds(bytes).ok()?;
    let dds = Dds::parse(&bytes).ok()?;
    let top = *dds.levels.first()?.first()?;
    let (w, h) = (dds.header.width as usize, dds.header.height as usize);
    let mut counts = [0usize; 3];
    let mut add = |a: u8| counts[if a <= 8 { 0 } else if a >= 247 { 1 } else { 2 }] += 1;
    match dds.format {
        Format::Dxt1 | Format::Dxt3 | Format::Dxt5 => {
            let size = dds.format.block_bytes()?;
            let blocks = (w.div_ceil(4) * h.div_ceil(4)).min(top.len() / size);
            let step = blocks.div_ceil(16_384).max(1);
            for b in top.chunks_exact(size).take(blocks).step_by(step) {
                for a in block_alpha(dds.format, b) {
                    add(a);
                }
            }
        }
        Format::A8R8G8B8 | Format::A4R4G4B4 | Format::A8B8G8R8 | Format::A1R5G5B5 | Format::A8L8 => {
            let rgba = to_rgba8(dds.format, top)?;
            let texels = rgba.len() / 4;
            let step = texels.div_ceil(262_144).max(1);
            for p in rgba.as_chunks::<4>().0.iter().step_by(step) {
                add(p[3]);
            }
        }
        // No alpha, or (BC7) no CPU decoder: no alpha information.
        Format::R8G8B8 | Format::X8R8G8B8 | Format::X8B8G8R8 | Format::R5G6B5 | Format::X1R5G5B5 | Format::L8
        | Format::Bc5U | Format::Bc5S | Format::Bc4U | Format::Bc4S | Format::Bc7 => return None,
    }
    let n = counts.iter().sum::<usize>().max(1) as f32;
    Some(AlphaShares { clear: counts[0] as f32 / n, opaque: counts[1] as f32 / n, partial: counts[2] as f32 / n })
}

/// The depth of a height read from a diffuse's alpha, in texture-coordinate units: one value
/// for every pack, which none can set [design, #3486: clean at 0.03 and 0.06 and shifting too
/// far at 0.08 on Sandstone Desert, jojokengly's measurements].
pub const ALPHA_HEIGHT_DEPTH: f32 = 0.03;

/// The alpha of a DXT5 file as a BC4 image of the same size and levels, its blocks copied
/// without decoding: a DXT5 (BC3) block's first 8 bytes are laid out as a BC4 block
/// [documented: Microsoft, "Texture Block Compression in Direct3D 11", BC3 and BC4]. `None`
/// when the alpha does not vary, when the file has none (DXT1, a layout without alpha) and for a
/// file that does not parse (its own load as a picture reports it); an error for a layout whose
/// alpha is not read (the first version reads DXT5 only; a BC7 is not looked into).
fn alpha_height_image(bytes: &[u8]) -> Result<Option<Image>, String> {
    // Whether the alpha is a height: the shared rule ([`fnv_pbr::ground::ground_alpha`], which
    // `fnvtool pbr survey` reports): a DXT5 whose alpha varies, judged on the largest level of
    // at most 256 texels a side; another format with a real alpha is refused with a reason.
    use fnv_pbr::ground::GroundAlpha;
    match fnv_pbr::ground::ground_alpha(bytes) {
        GroundAlpha::Height { .. } => {}
        GroundAlpha::Refused(why) => return Err(why),
        GroundAlpha::Unreadable | GroundAlpha::NoAlpha | GroundAlpha::Opaque | GroundAlpha::Flat { .. } => return Ok(None),
    }
    let Ok(dds) = Dds::parse(bytes) else { return Ok(None) };
    let (w, h) = (dds.header.width, dds.header.height);
    let levels = &dds.levels[0];
    let mut data = Vec::with_capacity(levels.iter().map(|l| l.len() / 2).sum());
    for l in levels {
        for b in l.as_chunks::<16>().0 {
            data.extend_from_slice(&b[..8]);
        }
    }
    let mut image = checked_image(w, h, levels.len() as u32, TextureFormat::Bc4RUnorm, data)?;
    image.sampler = sampler();
    Ok(Some(image))
}

/// Whether every texel of a DDS file's top level is opaque ([`fnv_dds::alpha_all_opaque`],
/// moved there so `fnvtool pbr survey` reads alpha as the engine does).
pub use fnv_dds::alpha_all_opaque;

/// The least alpha (of 255) of a solid texel (250 / 255 = 0.98, engineering choice).
pub const SOLID_ALPHA: u8 = 250;

/// How solid a texture is, for a blended shape's solid core (`nif_spawn::solid_core`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolidTexels {
    /// No solid texel: no core.
    None,
    /// Some solid texels, or an alpha that cannot be read here (BC7): a core of the solid texels
    /// alone, so a thin part elsewhere in the texture stays see-through.
    Some,
    /// Of the texels a lower cut would take (`nif_spawn::SOLID_CORE_CUT`), all but a quarter at
    /// most are solid: the rest are the edges of what is solid (a border, a filtered seam).
    Mostly,
    /// [`SolidTexels::Mostly`], and nine tenths of all its texels are solid: a surface to the eye
    /// with little that is see-through (the Goodsprings water tank's: 96 %). Its shapes without
    /// an environment map have their core at all times, not for the light in the air alone (#4290) [engineering choice].
    Whole,
}

impl SolidTexels {
    /// The core's alpha cut, `None` for no core.
    pub fn cut(self) -> Option<f32> {
        match self {
            SolidTexels::None => None,
            SolidTexels::Some => Some(crate::nif_spawn::SOLID_CORE_CUT_THIN),
            SolidTexels::Mostly | SolidTexels::Whole => Some(crate::nif_spawn::SOLID_CORE_CUT),
        }
    }

    /// From how many texels there are, how many the lower cut would take and how many are solid.
    fn of(all: usize, taken: usize, solid: usize) -> SolidTexels {
        match solid {
            0 => SolidTexels::None,
            n if n * 10 >= all * 9 => SolidTexels::Whole,
            n if n * 4 >= taken * 3 => SolidTexels::Mostly,
            _ => SolidTexels::Some,
        }
    }
}

/// How solid a DDS file's top level is ([`SolidTexels`]). A layout without alpha is mostly
/// solid (a shape with one is drawn opaque already: `nif_spawn::blend_is_opaque`). BC7 cannot be
/// told here (no CPU decoder). `None` for a file that does not parse.
pub fn alpha_solidity(bytes: &[u8]) -> Option<SolidTexels> {
    let bytes = fnv_dds::normalize_dds(bytes).ok()?;
    let dds = Dds::parse(&bytes).ok()?;
    if dds.alpha_opaque() {
        return Some(SolidTexels::Mostly);
    }
    let top = *dds.levels.first()?.first()?;
    let (w, h) = (dds.header.width as usize, dds.header.height as usize);
    let least = (crate::nif_spawn::SOLID_CORE_CUT * 255.0).ceil() as u8;
    let (mut all, mut taken, mut solid) = (0usize, 0usize, 0usize);
    let mut count = |a: u8| {
        all += 1;
        taken += usize::from(a >= least);
        solid += usize::from(a >= SOLID_ALPHA);
    };
    match dds.format {
        Format::Dxt1 | Format::Dxt3 | Format::Dxt5 => {
            let size = dds.format.block_bytes()?;
            let blocks = (w.div_ceil(4) * h.div_ceil(4)).min(top.len() / size);
            let across = w.div_ceil(4).max(1);
            for (i, b) in top.chunks_exact(size).take(blocks).enumerate() {
                // A block past the image's edge holds padding texels.
                let (x, y) = (i % across * 4, i / across * 4);
                for (k, &a) in block_alpha(dds.format, b).iter().enumerate() {
                    if x + k % 4 < w && y + k / 4 < h {
                        count(a);
                    }
                }
            }
        }
        Format::A8R8G8B8 | Format::A4R4G4B4 | Format::A8B8G8R8 | Format::A1R5G5B5 | Format::A8L8 => {
            let rgba = to_rgba8(dds.format, top)?;
            rgba.as_chunks::<4>().0.iter().for_each(|p| count(p[3]));
        }
        Format::R8G8B8 | Format::X8R8G8B8 | Format::X8B8G8R8 | Format::R5G6B5 | Format::X1R5G5B5 | Format::L8
        | Format::Bc5U | Format::Bc5S | Format::Bc4U | Format::Bc4S => return Some(SolidTexels::Mostly),
        Format::Bc7 => return Some(SolidTexels::Some),
    }
    Some(SolidTexels::of(all, taken, solid))
}

/// A texture's top-level alpha, one byte per texel, rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct AlphaMap {
    pub width: usize,
    pub height: usize,
    pub alpha: Vec<u8>,
}

/// The top-level alpha of a DDS file. `None` for files that do not parse and for layouts
/// without alpha.
pub fn alpha_map(bytes: &[u8]) -> Option<AlphaMap> {
    let bytes = fnv_dds::normalize_dds(bytes).ok()?;
    alpha_map_of(&Dds::parse(&bytes).ok()?)
}

/// [`alpha_map`] of a texture already parsed (one parse for the reader and its checks).
pub fn alpha_map_of(dds: &Dds) -> Option<AlphaMap> {
    let top = *dds.levels.first()?.first()?;
    let (width, height) = (dds.header.width as usize, dds.header.height as usize);
    if width == 0 || height == 0 {
        return None;
    }
    // Formats without alpha information are refused before the map is allocated.
    match dds.format {
        Format::Dxt1 | Format::Dxt3 | Format::Dxt5
        | Format::A8R8G8B8 | Format::A4R4G4B4 | Format::A8B8G8R8 | Format::A1R5G5B5 | Format::A8L8 => {}
        // No alpha, or (BC7) no CPU decoder.
        Format::R8G8B8 | Format::X8R8G8B8 | Format::X8B8G8R8 | Format::R5G6B5 | Format::X1R5G5B5 | Format::L8
        | Format::Bc5U | Format::Bc5S | Format::Bc4U | Format::Bc4S | Format::Bc7 => return None,
    }
    let mut alpha = vec![0u8; width * height];
    match dds.format {
        Format::Dxt1 | Format::Dxt3 | Format::Dxt5 => {
            let size = dds.format.block_bytes()?;
            let across = width.div_ceil(4);
            let blocks = (across * height.div_ceil(4)).min(top.len() / size);
            for (n, b) in top.chunks_exact(size).take(blocks).enumerate() {
                let (bx, by) = (n % across * 4, n / across * 4);
                for (i, a) in block_alpha(dds.format, b).into_iter().enumerate() {
                    let (x, y) = (bx + i % 4, by + i / 4);
                    if x < width && y < height {
                        alpha[y * width + x] = a;
                    }
                }
            }
        }
        Format::A8R8G8B8 | Format::A4R4G4B4 | Format::A8B8G8R8 | Format::A1R5G5B5 | Format::A8L8 => {
            let rgba = to_rgba8(dds.format, top)?;
            for (a, p) in alpha.iter_mut().zip(rgba.as_chunks::<4>().0) {
                *a = p[3];
            }
        }
        _ => return None,
    }
    Some(AlphaMap { width, height, alpha })
}

impl AlphaMap {
    /// The part of a rectangular cell of the texture that holds every texel above
    /// `clear` alpha, widened by `pad` texels: `[s0, s1, t0, t1]` in the cell's own
    /// coordinates, s from its corner `origin` towards `s_end`, t towards `t_end`, each
    /// 0..1 (texture coordinates, 0..1 over the texture, wrapping). `None` when the cell
    /// holds nothing above `clear`. The cell's edges must follow the texture's axes.
    pub fn kept_part(&self, origin: [f32; 2], s_end: [f32; 2], t_end: [f32; 2], clear: u8, pad: f32) -> Option<[f32; 4]> {
        let (w, h) = (self.width as f32, self.height as f32);
        let lo = [origin[0].min(s_end[0]).min(t_end[0]), origin[1].min(s_end[1]).min(t_end[1])];
        let hi = [origin[0].max(s_end[0]).max(t_end[0]), origin[1].max(s_end[1]).max(t_end[1])];
        let (ds, dt) = ([s_end[0] - origin[0], s_end[1] - origin[1]], [t_end[0] - origin[0], t_end[1] - origin[1]]);
        let det = ds[0] * dt[1] - ds[1] * dt[0];
        if det.abs() < 1e-12 {
            return None;
        }
        // Texels whose centres lie in the cell.
        let (x0, x1) = ((lo[0] * w - 0.5).ceil() as i64, (hi[0] * w - 0.5).floor() as i64);
        let (y0, y1) = ((lo[1] * h - 0.5).ceil() as i64, (hi[1] * h - 0.5).floor() as i64);
        let mut kept: Option<[f32; 4]> = None;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (tx, ty) = (x.rem_euclid(self.width as i64) as usize, y.rem_euclid(self.height as i64) as usize);
                if self.alpha[ty * self.width + tx] <= clear {
                    continue;
                }
                let (u, v) = ((x as f32 + 0.5) / w - origin[0], (y as f32 + 0.5) / h - origin[1]);
                let s = (u * dt[1] - v * dt[0]) / det;
                let t = (ds[0] * v - ds[1] * u) / det;
                let k = kept.get_or_insert([s, s, t, t]);
                *k = [k[0].min(s), k[1].max(s), k[2].min(t), k[3].max(t)];
            }
        }
        // A texel's own half and the pad, in cell coordinates.
        let s_texels = (ds[0] * w).abs().max((ds[1] * h).abs()).max(1.0);
        let t_texels = (dt[0] * w).abs().max((dt[1] * h).abs()).max(1.0);
        kept.map(|[s0, s1, t0, t1]| {
            let (ps, pt) = ((0.5 + pad) / s_texels, (0.5 + pad) / t_texels);
            [(s0 - ps).max(0.0), (s1 + ps).min(1.0), (t0 - pt).max(0.0), (t1 + pt).min(1.0)]
        })
    }
}

impl WorkerTextures {
    /// Whether the texture at a NIF texture path has a cut-out mask in its alpha
    /// ([`AlphaShares::is_mask`]). Each file is read and its alpha counted once, then
    /// remembered by resolved path for the main thread and the workers alike: many shapes
    /// share a texture.
    pub fn alpha_is_mask(&self, raw_path: &str, data: &GameData) -> bool {
        let path = resolved_path(raw_path, |p| data.vfs.exists(p));
        remembered(&self.masks, path, |path| data.read(path).and_then(|bytes| alpha_shares(&bytes)).is_some_and(|s| s.is_mask()))
    }

    /// Whether every texel of the texture at a NIF texture path is opaque
    /// ([`alpha_all_opaque`]); false for a file that is missing or cannot be told. Read
    /// once per file and remembered, as [`Self::alpha_is_mask`].
    pub fn alpha_is_opaque(&self, raw_path: &str, data: &GameData) -> bool {
        let path = resolved_path(raw_path, |p| data.vfs.exists(p));
        remembered(&self.opaques, path, |path| data.read(path).and_then(|bytes| alpha_all_opaque(&bytes)).unwrap_or(false))
    }

    /// Whether the texture at a NIF texture path is solid ([`alpha_solidity`]), how far;
    /// false for a file that is missing or does not parse. Reads the file: call it on a task
    /// (nvforever `solid_cores.rs` does). Read once per
    /// file and remembered, as [`Self::alpha_is_mask`].
    pub fn solid_texels(&self, raw_path: &str, data: &GameData) -> SolidTexels {
        let path = resolved_path(raw_path, |p| data.vfs.exists(p));
        remembered(&self.solids, path, |path| data.read(path).and_then(|bytes| alpha_solidity(&bytes)).unwrap_or(SolidTexels::None))
    }
}

/// `compute`'s answer for `key`, worked out the first time only. The map is not held while
/// it is worked out, so two threads asking at once may both compute it, to the same answer.
fn remembered<T: Copy>(known: &Mutex<HashMap<String, T>>, key: String, compute: impl FnOnce(&str) -> T) -> T {
    if let Some(&answer) = known.lock().expect("alpha masks").get(&key) {
        return answer;
    }
    let answer = compute(&key);
    known.lock().expect("alpha masks").insert(key, answer);
    answer
}

#[cfg(test)]
mod tests {
    use super::first_person_texture;
    use super::{alpha_shares, dds_image, remembered, AlphaShares, TextureFormat};
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn owned_worker_image(srgb: bool) -> super::DecodedTexture {
        super::dds_image(&dds(b"DXT1", 4, 4, &[0; 8]), srgb, true).unwrap().into()
    }

    #[test]
    fn worker_texture_contenders_decode_once_and_share_the_uploaded_handle() {
        use std::sync::{atomic::{AtomicUsize, Ordering}, mpsc};
        use std::time::{Duration, Instant};
        let mut cache = super::TextureCache::default();
        let mut images = bevy::prelude::Assets::<bevy::prelude::Image>::default();
        let provider = images.get_handle_provider();
        let key = ("textures\\owned.dds".to_string(), super::TextureUsage::Color);
        let attempts = AtomicUsize::new(0);
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let handles = std::thread::scope(|scope| {
            let workers = &*cache.workers;
            let (key_ref, provider_ref, attempts_ref) = (&key, &provider, &attempts);
            let producer = scope.spawn(move || workers.load_once(key_ref.clone(), provider_ref, |_| {
                attempts_ref.fetch_add(1, Ordering::Relaxed);
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(owned_worker_image(true))
            }));
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let gate = workers.load_gate(&key);
            let consumers: Vec<_> = (0..7).map(|_| scope.spawn(|| workers.load_once(key.clone(), &provider, |_| {
                attempts.fetch_add(1, Ordering::Relaxed);
                Ok(owned_worker_image(true))
            }))).collect();
            // The producer and all seven consumers must have reached the same key's
            // gate before it is released, rather than testing eight sequential hits.
            let deadline = Instant::now() + Duration::from_secs(5);
            while std::sync::Arc::strong_count(&gate) != 9 && Instant::now() < deadline {
                std::thread::yield_now();
            }
            let reached = std::sync::Arc::strong_count(&gate);
            release_tx.send(()).unwrap();
            let mut handles = vec![producer.join().unwrap().unwrap()];
            handles.extend(consumers.into_iter().map(|t| t.join().unwrap().unwrap()));
            assert_eq!(reached, 9, "all requests must contend with the held producer");
            handles
        });
        assert_eq!(attempts.load(Ordering::Relaxed), 1);
        assert!(handles.iter().all(|h| *h == handles[0]));
        assert_eq!(cache.take_workers(&mut images, 1.0), 1);
        assert!(images.get(&handles[0].0).is_some());
        assert_eq!(cache.snapshot(&images).get(&key), Some(handles[0].clone()));
        assert_eq!(cache.take_workers(&mut images, 2.0), 0);
    }

    #[test]
    fn worker_texture_different_keys_make_progress_while_one_is_loading() {
        use std::sync::mpsc;
        use std::time::Duration;
        let workers = super::WorkerTextures::default();
        let images = bevy::prelude::Assets::<bevy::prelude::Image>::default().get_handle_provider();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let (workers_ref, images_ref) = (&workers, &images);
            let first = scope.spawn(move || workers_ref.load_once(("first.dds".into(), super::TextureUsage::Color), images_ref, |_| {
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(owned_worker_image(true))
            }));
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            // Its producer releases the first: a single global decode lock deadlocks
            // until the bounded channel timeout and fails this regression.
            let other = workers.load_once(("other.dds".into(), super::TextureUsage::Color), &images, |_| {
                release_tx.send(()).unwrap();
                Ok(owned_worker_image(true))
            }).unwrap();
            assert_ne!(first.join().unwrap().unwrap().0, other.0);
        });
    }

    #[test]
    fn worker_texture_failure_stays_cached_after_its_diagnostic_is_collected() {
        let mut cache = super::TextureCache::default();
        let mut images = bevy::prelude::Assets::<bevy::prelude::Image>::default();
        let provider = images.get_handle_provider();
        let key = ("textures\\missing-owned.dds".to_string(), super::TextureUsage::Color);
        assert!(cache.workers.load_once(key.clone(), &provider, |_| Err("owned missing texture".into())).is_none());
        assert_eq!(cache.take_workers(&mut images, 1.0), 0);
        assert_eq!(cache.failures.len(), 1);
        assert!(cache.workers.load_once(key, &provider, |_| panic!("stale success-only snapshots must not retry failed textures")).is_none());
        cache.take_workers(&mut images, 2.0);
        assert_eq!(cache.failures.len(), 1, "each failure is reported only once");
    }

    #[test]
    fn worker_texture_color_spaces_keep_distinct_handles_and_formats() {
        let workers = super::WorkerTextures::default();
        let images = bevy::prelude::Assets::<bevy::prelude::Image>::default().get_handle_provider();
        let color = workers.load_once(("owned.dds".into(), super::TextureUsage::Color), &images, |_| Ok(owned_worker_image(true))).unwrap();
        let linear = workers.load_once(("owned.dds".into(), super::TextureUsage::Linear), &images, |_| Ok(owned_worker_image(false))).unwrap();
        assert_ne!(color.0, linear.0);
        assert_ne!(color.1, linear.1);
    }

    #[test]
    fn worker_texture_gate_pruning_keeps_active_keys_and_releases_idle_keys() {
        let workers = super::WorkerTextures::default();
        let key = ("active.dds".to_string(), super::TextureUsage::Color);
        let held = workers.load_gate(&key);
        for n in 0..1024 {
            drop(workers.load_gate(&(format!("idle{n}.dds"), super::TextureUsage::Color)));
        }
        let found = workers.load_gate(&key);
        assert!(std::sync::Arc::ptr_eq(&held, &found));
        assert!(workers.loading.lock().unwrap().len() <= 256);
    }


    #[test]
    fn the_kept_part_of_a_cell_holds_its_visible_texels_and_the_pad() {
        use super::AlphaMap;
        // 8 x 8, visible texels at x 4..=5, y 2..=3 only.
        let mut alpha = vec![0u8; 64];
        for y in 2..=3 {
            for x in 4..=5 {
                alpha[y * 8 + x] = 255;
            }
        }
        let map = AlphaMap { width: 8, height: 8, alpha };
        // The whole texture, s along +u, t along +v: x 4..=5 is 4/8..6/8, y 2..=3 is 2/8..4/8.
        let k = map.kept_part([0.0, 0.0], [1.0, 0.0], [0.0, 1.0], 8, 0.0).unwrap();
        assert_eq!(k, [0.5, 0.75, 0.25, 0.5]);
        // One texel of pad each way.
        let k = map.kept_part([0.0, 0.0], [1.0, 0.0], [0.0, 1.0], 8, 1.0).unwrap();
        assert_eq!(k, [0.375, 0.875, 0.125, 0.625]);
        // A cell stored the other way round (t from the bottom up): the same texels.
        let k = map.kept_part([0.0, 1.0], [1.0, 1.0], [0.0, 0.0], 8, 0.0).unwrap();
        assert_eq!(k, [0.5, 0.75, 0.5, 0.75]);
        // A cell with nothing visible.
        assert_eq!(map.kept_part([0.0, 0.5], [0.5, 0.5], [0.0, 1.0], 8, 0.0), None);
    }

    #[test]
    fn a_dxt5_alpha_map_reads_each_block_in_place() {
        use super::alpha_map;
        // 8 x 4: two DXT5 blocks, the first all alpha 0 (a0 = a1 = 0), the second 255.
        let mut payload = Vec::new();
        payload.extend([0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        payload.extend([255u8, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let m = alpha_map(&dds(b"DXT5", 8, 4, &payload)).unwrap();
        assert_eq!((m.width, m.height), (8, 4));
        assert_eq!(m.alpha[0], 0);
        assert_eq!(m.alpha[4], 255);
        assert_eq!(m.alpha[3 * 8 + 7], 255);
    }

    /// #3486: the BC4 copy of a DXT5's alpha reads as the decoded alpha does, every level.
    #[test]
    fn an_alpha_height_is_the_dxt5s_alpha_blocks_as_bc4() {
        // Every block its own endpoints (both orders) and indices; two levels.
        let block = |k: u8| [k.wrapping_mul(37), k.wrapping_mul(91).wrapping_add(5), k, k.wrapping_mul(3), 0x92, 0x24, k ^ 0x5a, 0xc7, 0x1f, 0x2e, 0x10, 0x84, 1, 2, 3, 4];
        let payload: Vec<u8> = (0..5).flat_map(block).collect();
        let mut bytes = dds(b"DXT5", 8, 8, &payload);
        bytes[28..32].copy_from_slice(&2u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&(0x1007u32 | 0x20000).to_le_bytes());
        let image = super::alpha_height_image(&bytes).unwrap().expect("a varying alpha");
        assert_eq!((image.texture_descriptor.format, image.texture_descriptor.mip_level_count), (TextureFormat::Bc4RUnorm, 2));
        let copied = image.data.as_deref().unwrap();
        assert_eq!(copied.len(), 5 * 8);
        for (level, (side, at)) in [(8u32, 0usize), (4, 4)].into_iter().enumerate() {
            let blocks = (side / 4 * side / 4) as usize;
            let alpha = fnv_dds::decode_blocks(fnv_dds::Format::Dxt5, side, side, &payload[at * 16..(at + blocks) * 16]).unwrap();
            let height = fnv_dds::decode_bc4(fnv_dds::Format::Bc4U, side, side, &copied[at * 8..(at + blocks) * 8]).unwrap();
            for (a, h) in alpha.as_chunks::<4>().0.iter().zip(&height) {
                assert!((f32::from(a[3]) / 255.0 - h).abs() <= 1.0 / 255.0, "level {level}: {} and {h}", a[3]);
            }
        }
        // Constant, opaque and near-constant alphas are no heights; nor is a DXT1.
        for a in [0u8, 128, 255] {
            assert!(super::alpha_height_image(&dds(b"DXT5", 4, 4, &dxt5_block(a))).unwrap().is_none(), "{a}");
        }
        let two = |a: u8, b: u8| dds(b"DXT5", 8, 4, &[dxt5_block(a), dxt5_block(b)].concat());
        assert!(super::alpha_height_image(&two(200, 215)).unwrap().is_none());
        assert!(super::alpha_height_image(&two(200, 216)).unwrap().is_some());
        assert!(super::alpha_height_image(&dds(b"DXT1", 4, 4, &[0; 8])).unwrap().is_none());
        // A layout whose alpha is not read says so; an unreadable file is an error too.
        assert!(super::alpha_height_image(&dds(b"DXT3", 4, 4, &[0; 16])).is_err());
        assert!(super::alpha_height_image(&rgba8_dds(4, 4, 1, false, &[7; 64])).is_err());
        assert!(super::alpha_height_image(&rgba8_dds(4, 4, 1, false, &[255; 64])).unwrap().is_none());
        assert!(super::alpha_height_image(b"not a dds").unwrap().is_none());
    }

    #[test]
    fn a_mask_is_worked_out_once_per_path() {
        let known = Mutex::new(HashMap::new());
        let mut asked = Vec::new();
        assert!(remembered(&known, "a.dds".into(), |p| { asked.push(p.to_string()); true }));
        assert!(remembered(&known, "a.dds".into(), |p| { asked.push(p.to_string()); false }), "the first answer is kept");
        assert!(!remembered(&known, "b.dds".into(), |p| { asked.push(p.to_string()); false }));
        assert_eq!(asked, ["a.dds", "b.dds"]);
    }

    /// A DDS file of one level: the header (fnv-dds layout) and `payload`.
    fn dds(fourcc: &[u8; 4], w: u32, h: u32, payload: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[..4].copy_from_slice(b"DDS ");
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut b, 4, 124);
        put(&mut b, 8, 0x1007);
        put(&mut b, 12, h);
        put(&mut b, 16, w);
        put(&mut b, 28, 1);
        put(&mut b, 76, 32);
        put(&mut b, 80, 4);
        b[84..88].copy_from_slice(fourcc);
        put(&mut b, 108, 0x1000);
        b.extend_from_slice(payload);
        b
    }

    /// A DXT5 block with every texel at alpha `a` (endpoints a and a, index 0).
    fn dxt5_block(a: u8) -> [u8; 16] {
        let mut blk = [0u8; 16];
        blk[0] = a;
        blk[1] = a;
        blk
    }

    /// #6232: a normal map whose alpha is all but full (the gore caps' `meatcapgore01_n.dds`,
    /// mean 254.8) holds no specular mask; one at the median authored mask (35) does, and so
    /// does one just under the line. A colour map's alpha is not judged.
    #[test]
    fn a_normal_map_with_an_all_but_full_alpha_holds_no_mask() {
        let map = |alphas: [u8; 4]| {
            let payload: Vec<u8> = alphas.iter().flat_map(|&a| dxt5_block(a)).collect();
            dds(b"DXT5", 8, 8, &payload)
        };
        // Mean (255 + 255 + 255 + 240) / 4 = 251.25: unpainted, as blocks or decoded.
        for bc in [true, false] {
            assert!(super::dds_texture(&map([255, 255, 255, 240]), super::TextureUsage::Normal, bc, false).unwrap().lacks_alpha);
        }
        // Mean (255 + 255 + 255 + 230) / 4 = 248.75: a mask.
        assert!(!super::dds_texture(&map([255, 255, 255, 230]), super::TextureUsage::Normal, true, false).unwrap().lacks_alpha);
        assert!(!super::dds_texture(&map([35; 4]), super::TextureUsage::Normal, true, false).unwrap().lacks_alpha);
        assert!(!super::dds_texture(&map([255; 4]), super::TextureUsage::Color, true, false).unwrap().lacks_alpha);
    }

    /// A cube map (DDS caps2 0xFE00, six faces: `textures\effects\shinybright_e.dds`)
    /// loads only as a cube: six layers viewed as a cube, the faces' blocks as they are or
    /// decoded for a GPU without BC formats; a flat texture is no cube, and a cube map is
    /// still refused as a flat texture (nif.md §6 "Window glass and environment maps").
    #[test]
    fn cube_maps_load_as_cubes_only() {
        let mut cube = dds(b"DXT1", 4, 4, &[0x55; 6 * 8]);
        cube[112..116].copy_from_slice(&0xFE00u32.to_le_bytes());
        let img = super::dds_cube_image(&cube, true, true).unwrap();
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(img.texture_descriptor.size.depth_or_array_layers, 6);
        assert_eq!(img.texture_view_descriptor.as_ref().and_then(|v| v.dimension), Some(super::TextureViewDimension::Cube));
        assert_eq!(img.data.as_ref().unwrap().len(), 6 * 8);
        let rgba = super::dds_cube_image(&cube, false, false).unwrap();
        assert_eq!(rgba.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(rgba.data.as_ref().unwrap().len(), 6 * 4 * 4 * 4);
        assert!(dds_image(&cube, true, true).is_err());
        assert_eq!(super::dds_cube_image(&dds(b"DXT1", 4, 4, &[0; 8]), true, true).err().as_deref(), Some(super::NOT_A_CUBE), "a flat texture");
        // Five faces flagged (+X..-Z, no +Z... any five): a broken cube, not a flat texture,
        // so it is a warning, not the flat texture's info line (`texture_failed`).
        let mut five = dds(b"DXT1", 4, 4, &[0x55; 5 * 8]);
        five[112..116].copy_from_slice(&0x7E00u32.to_le_bytes());
        let e = super::dds_cube_image(&five, true, true).unwrap_err();
        assert_ne!(e, super::NOT_A_CUBE);
        let mut failures = Vec::new();
        super::texture_failed(&mut failures, &super::cube_path("textures\\a_e.dds"), &e);
        assert_eq!(failures.len(), 1, "a five-face cube is a failure: {e}");
        super::texture_failed(&mut failures, &super::cube_path("textures\\b_e.dds"), super::NOT_A_CUBE);
        assert_eq!(failures.len(), 1, "a flat slot-4 texture is not");
        assert_eq!(super::split_cube(&super::cube_path("textures\\a_e.dds")), ("textures\\a_e.dds", true));
        assert_eq!(super::split_cube("textures\\a.dds"), ("textures\\a.dds", false));
    }

    #[test]
    fn extensionless_cube_requests_resolve_the_existing_dds() {
        let lookup = |p: &str| matches!(p, "textures\\effects\\sample.dds" | "textures\\effects\\exact" | "textures\\effects\\exact.dds");
        for (request, expected) in [
            ("effects/Sample#cube", "textures\\effects\\sample.dds#cube"),
            ("effects/Sample.dds#cube", "textures\\effects\\sample.dds#cube"),
            ("effects/Exact#cube", "textures\\effects\\exact#cube"),
            ("effects/Missing#cube", "textures\\effects\\missing#cube"),
            ("effects/Sample", "textures\\effects\\sample"),
        ] {
            assert_eq!(super::resolved_texture_key(request, lookup), expected);
        }
    }

    /// A block texture whose sides are not multiples of 4 becomes an RGBA image of its
    /// own size; one with bytes after its last level loads as if they were not there [#2164].
    #[test]
    fn odd_sized_and_overlong_block_textures_load() {
        // 6x5 DXT5 = 2x2 blocks, every texel opaque.
        let payload: Vec<u8> = (0..4).flat_map(|_| dxt5_block(255)).collect();
        let img = dds_image(&dds(b"DXT5", 6, 5, &payload), true, true).unwrap();
        assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
        assert_eq!((img.width(), img.height()), (6, 5));
        let data = img.data.as_ref().unwrap();
        assert_eq!(data.len(), 6 * 5 * 4);
        assert!(data.chunks(4).all(|t| t[3] == 255));
        // Decoded on the CPU, so a GPU without BC formats shows it too.
        assert!(dds_image(&dds(b"DXT5", 6, 5, &payload), true, false).is_ok());
        // 8x8 with 8 bytes over: the blocks go to the GPU as they are.
        let mut long = payload.clone();
        long.extend_from_slice(&[0xAB; 8]);
        let img = dds_image(&dds(b"DXT5", 8, 8, &long), false, true).unwrap();
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc3RgbaUnorm);
        assert_eq!(img.data.as_ref().unwrap().len(), 64);
    }

    #[test]
    fn cut_out_masks_are_told_from_translucent_alpha() {
        // 8x8 = four blocks: two clear, one opaque, one in between.
        let mut payload = Vec::new();
        for a in [0u8, 0, 255, 128] {
            payload.extend_from_slice(&dxt5_block(a));
        }
        let s = alpha_shares(&dds(b"DXT5", 8, 8, &payload)).unwrap();
        assert_eq!(s, AlphaShares { clear: 0.5, opaque: 0.25, partial: 0.25 });
        assert!(!s.is_mask(), "a quarter in between is translucent");
        // Interpolated DXT5 indices: a0 = 255, a1 = 0, index 7 is (1·255 + 6·0)/7 ≈ 36.
        let mut blk = [0u8; 16];
        blk[0] = 255;
        blk[2..8].copy_from_slice(&[0xFF; 6]);
        let mut mask = Vec::new();
        for b in [dxt5_block(0), dxt5_block(255), dxt5_block(255), blk] {
            mask.extend_from_slice(&b);
        }
        let s = alpha_shares(&dds(b"DXT5", 8, 8, &mask)).unwrap();
        assert!((s.partial - 0.25).abs() < 1e-6, "{s:?}");
        let mostly = [dxt5_block(0), dxt5_block(255), dxt5_block(255), dxt5_block(255), dxt5_block(255), dxt5_block(255), dxt5_block(255), dxt5_block(0)];
        let s = alpha_shares(&dds(b"DXT5", 16, 8, &mostly.concat())).unwrap();
        assert!(s.is_mask(), "{s:?}");
        // All opaque: no hole, no cut-out.
        assert!(!alpha_shares(&dds(b"DXT5", 4, 4, &dxt5_block(255))).unwrap().is_mask());
        // DXT1 punch-through: colour 0 ≤ colour 1 and index 3 is clear.
        let mut dxt1 = [0u8; 8];
        dxt1[2] = 1;
        dxt1[4..8].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
        let s = alpha_shares(&dds(b"DXT1", 4, 4, &dxt1)).unwrap();
        assert_eq!(s, AlphaShares { clear: 0.5, opaque: 0.5, partial: 0.0 });
        assert!(s.is_mask());
        // #3230: whether every texel is opaque, all of them looked at.
        assert_eq!(super::alpha_all_opaque(&dds(b"DXT1", 4, 4, &dxt1)), Some(false), "punch-through texels");
        // The same indices with colour 0 above colour 1: four colours, no clear one.
        let mut solid = dxt1;
        (solid[0], solid[2]) = (2, 1);
        assert_eq!(super::alpha_all_opaque(&dds(b"DXT1", 4, 4, &solid)), Some(true));
        assert_eq!(super::alpha_all_opaque(&dds(b"DXT5", 4, 4, &dxt5_block(255))), Some(true));
        assert_eq!(super::alpha_all_opaque(&dds(b"DXT5", 4, 4, &dxt5_block(254))), Some(false));
        // One clear block among many opaque ones is found (nothing is sampled).
        let mut many: Vec<u8> = std::iter::repeat_n(solid, 64 * 64).flatten().collect();
        assert_eq!(super::alpha_all_opaque(&dds(b"DXT1", 256, 256, &many)), Some(true));
        let last = many.len() - 8;
        many[last..].copy_from_slice(&dxt1);
        assert_eq!(super::alpha_all_opaque(&dds(b"DXT1", 256, 256, &many)), Some(false));
        assert_eq!(super::alpha_all_opaque(b"not a dds"), None);
        // A solid texel: alpha 250 or more, in any block; DXT1's clear texels are 0.
        use super::SolidTexels;
        let solidity = |blocks: &[u8], w: u32| super::alpha_solidity(&dds(b"DXT5", w, 4, blocks));
        assert_eq!(solidity(&dxt5_block(255), 4), Some(SolidTexels::Whole));
        assert_eq!(solidity(&dxt5_block(250), 4), Some(SolidTexels::Whole));
        // Nine tenths of all the texels: 9 blocks of 10, not 8, clear ones counted.
        let of_ten = |solid: usize| [vec![dxt5_block(255); solid], vec![dxt5_block(0); 10 - solid]].concat().concat();
        assert_eq!(solidity(&of_ten(9), 40), Some(SolidTexels::Whole));
        assert_eq!(solidity(&of_ten(8), 40), Some(SolidTexels::Mostly));
        assert_eq!(SolidTexels::Whole.cut(), SolidTexels::Mostly.cut());
        assert_eq!(solidity(&dxt5_block(249), 4), Some(SolidTexels::None));
        // Clear texels do not count against it; a pane's do, though one texel is solid.
        assert_eq!(solidity(&[dxt5_block(0), dxt5_block(255)].concat(), 8), Some(SolidTexels::Mostly));
        assert_eq!(solidity(&[dxt5_block(230), dxt5_block(230), dxt5_block(255)].concat(), 12), Some(SolidTexels::Some));
        // A border of 230 on three blocks of 255 is the edge of what is solid.
        assert_eq!(solidity(&[dxt5_block(255), dxt5_block(255), dxt5_block(255), dxt5_block(230)].concat(), 16), Some(SolidTexels::Mostly));
        assert_eq!(super::alpha_solidity(&dds(b"DXT1", 4, 4, &dxt1)), Some(SolidTexels::Mostly));
        assert_eq!((SolidTexels::None.cut(), SolidTexels::Some.cut(), SolidTexels::Mostly.cut()), (None, Some(0.98), Some(0.88)));
        // #9783: a lamp post with a glass globe in one texture, 87 % solid and 13 % at 217: the
        // cut is the solid part's, and the glass is under it, so the bulb behind it stays in
        // view. The water tank's border texels (226 and up, #3032) stay over it.
        let lamp = [vec![dxt5_block(255); 87], vec![dxt5_block(217); 13]].concat().concat();
        let cut = solidity(&lamp, 400).and_then(SolidTexels::cut).expect("the post has its core");
        assert!(217.0 / 255.0 < cut && cut <= 226.0 / 255.0, "{cut}");
        // A 1 texel wide pane of 230 in a block padded with 255: the first column of each row.
        let mut pane = dxt5_block(255);
        pane[..8].copy_from_slice(&{
            // Alpha endpoints 255 and 230, index 0 for 255 and 1 for 230, 3 bits a texel.
            let bits = (0..16u64).filter(|k| k.is_multiple_of(4)).fold(0u64, |bits, k| bits | 1 << (3 * k));
            let mut block = (bits << 16).to_le_bytes();
            (block[0], block[1]) = (255, 230);
            block
        });
        assert_eq!(super::alpha_solidity(&dds(b"DXT5", 1, 4, &pane)), Some(SolidTexels::None));
        assert_eq!(super::alpha_solidity(&dds(b"DXT5", 4, 4, &pane)), Some(SolidTexels::Mostly));
        assert_eq!(super::alpha_solidity(b"not a dds"), None);
        // DXT3: explicit 4-bit alphas, 0x0F → 255 then 0.
        let mut dxt3 = [0u8; 16];
        dxt3[..8].copy_from_slice(&[0x0F; 8]);
        let s = alpha_shares(&dds(b"DXT3", 4, 4, &dxt3)).unwrap();
        assert_eq!(s, AlphaShares { clear: 0.5, opaque: 0.5, partial: 0.0 });
    }

    #[test]
    fn the_first_person_twin_is_used_when_it_exists() {
        let twin = r"textures\weapons\2handrifle\1stpersonlaserrifle01.dds";
        let exists = |p: &str| p == twin;
        assert_eq!(first_person_texture(r"textures\weapons\2handrifle\LaserRifle01.dds", exists).as_deref(), Some(twin));
        // A path as models write it, without the `textures` folder.
        assert_eq!(first_person_texture(r"weapons\2handrifle\LaserRifle01.dds", exists).as_deref(), Some(twin));
        assert_eq!(first_person_texture(r"textures\weapons\2handrifle\LaserRifle02.dds", exists), None);
        // Already a first-person texture: kept.
        assert_eq!(first_person_texture(r"textures\weapons\2handrifle\1stPersonLaserRifle01.dds", |_| true), None);
    }

    #[test]
    fn a_missing_texture_falls_back_to_its_first_person_twin() {
        use super::{missing_texture_twin, resolved_path};
        let plain = r"textures\nvdlc03\weapons\1handpistol\nvdlc03handteleporter.dds";
        let twin = r"textures\nvdlc03\weapons\1handpistol\1stpersonnvdlc03handteleporter.dds";
        let named = r"NVDLC03\Weapons\1handpistol\NVDLC03HandTeleporter.dds";
        // Plain present (twin too): the plain file is used.
        let both = |p: &str| p == plain || p == twin;
        assert_eq!(missing_texture_twin(named, both), None);
        assert_eq!(resolved_path(named, both), plain);
        // Plain missing, twin present: the twin.
        let twin_only = |p: &str| p == twin;
        assert_eq!(missing_texture_twin(named, twin_only).as_deref(), Some(twin));
        assert_eq!(resolved_path(named, twin_only), twin);
        // Both missing: the name is unchanged.
        assert_eq!(missing_texture_twin(named, |_| false), None);
        assert_eq!(resolved_path(named, |_| false), plain);
        // A missing first-person name has no twin of its own.
        assert_eq!(resolved_path(twin, |_| false), twin);
    }
    // Authored BC blocks, not game data: colour index zero selects the first RGB565
    // endpoint. DXT3 uses explicit 8/15 alpha, DXT5 endpoint96, DXT1 opaque colour.
    fn colour_block(fourcc: &[u8; 4], rgb565: u16) -> Vec<u8> {
        let mut colour = vec![0u8; 8];
        colour[..2].copy_from_slice(&rgb565.to_le_bytes());
        match fourcc {
            b"DXT1" => colour,
            b"DXT3" => { let mut block = vec![0x88; 8]; block.extend(colour); block }
            b"DXT5" => { let mut block = vec![96, 96, 0, 0, 0, 0, 0, 0]; block.extend(colour); block }
            _ => unreachable!(),
        }
    }
    fn alpha_for(fourcc: &[u8; 4]) -> u8 {
        match fourcc { b"DXT1" => 255, b"DXT3" => 136, b"DXT5" => 96, _ => unreachable!() }
    }
    fn mip_fixture(fourcc: &[u8; 4]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut payload = Vec::new();
        let mut expected = Vec::new();
        let mut top = Vec::new();
        for (size, colour, rgb) in [(8u32, 0xf800, [255, 0, 0]), (4, 0x07e0, [0, 255, 0]), (2, 0x001f, [0, 0, 255]), (1, 0xffff, [255, 255, 255])] {
            for _ in 0..size.div_ceil(4).pow(2) { payload.extend(colour_block(fourcc, colour)); }
            let pixel = [rgb[0], rgb[1], rgb[2], alpha_for(fourcc)];
            for _ in 0..size*size { expected.extend(pixel); if size == 8 { top.extend(pixel); } }
        }
        let mut bytes = dds(fourcc, 8, 8, &payload);
        bytes[8..12].copy_from_slice(&0x0002_1007u32.to_le_bytes());
        bytes[28..32].copy_from_slice(&4u32.to_le_bytes());
        bytes[108..112].copy_from_slice(&0x0040_1008u32.to_le_bytes());
        (bytes, expected, top)
    }

    #[test]
    fn aligned_bc_textures_without_bc_support_keep_colour_alpha_mips_and_colour_space() {
        for fourcc in [b"DXT1", b"DXT3", b"DXT5"] {
            let (bytes, expected, _) = mip_fixture(fourcc);
            for srgb in [false, true] {
                let image = dds_image(&bytes, srgb, false).unwrap();
                assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (8, 8, 4));
                assert_eq!(image.texture_descriptor.format, if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm });
                assert_eq!(image.data.as_ref().unwrap(), &expected);
                assert_eq!(expected.len(), (8*8 + 4*4 + 2*2 + 1)*4);
            }
        }
    }
    #[test]
    fn dxt1_cutout_transparency_survives_the_non_bc_fallback() {
        // Equal black endpoints plus colour index3: the authored BC1 transparent entry.
        let block = [0, 0, 0, 0, 255, 255, 255, 255];
        for srgb in [false, true] {
            let image = dds_image(&dds(b"DXT1", 4, 4, &block), srgb, false).unwrap();
            assert_eq!(image.data.unwrap(), vec![0; 4 * 4 * 4]);
        }
    }
    #[test]
    fn top_only_bc_fallback_decodes_only_the_requested_largest_level() {
        for fourcc in [b"DXT1", b"DXT3", b"DXT5"] {
            let (bytes, _, expected) = mip_fixture(fourcc);
            for srgb in [false, true] {
                let image = super::dds_image_top(&bytes, srgb, false).unwrap();
                assert_eq!(image.texture_descriptor.mip_level_count, 1);
                assert_eq!((image.width(), image.height()), (8, 8));
                assert_eq!(image.texture_descriptor.format, if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm });
                assert_eq!(image.data.as_ref().unwrap(), &expected);
            }
        }
    }
    #[test]
    fn bc_capable_aligned_textures_keep_compressed_format_bytes_and_mips() {
        for (fourcc, linear, srgb_format) in [(b"DXT1", TextureFormat::Bc1RgbaUnorm, TextureFormat::Bc1RgbaUnormSrgb), (b"DXT3", TextureFormat::Bc2RgbaUnorm, TextureFormat::Bc2RgbaUnormSrgb), (b"DXT5", TextureFormat::Bc3RgbaUnorm, TextureFormat::Bc3RgbaUnormSrgb)] {
            let (bytes, _, _) = mip_fixture(fourcc);
            for srgb in [false, true] {
                let image = dds_image(&bytes, srgb, true).unwrap();
                assert_eq!(image.texture_descriptor.format, if srgb { srgb_format } else { linear });
                assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (8, 8, 4));
                assert_eq!(image.data.as_ref().unwrap(), &bytes[128..]);
                let top = super::dds_image_top(&bytes, srgb, true).unwrap();
                assert_eq!(top.texture_descriptor.mip_level_count, 1);
                let length = if fourcc == b"DXT1" { 32 } else { 64 };
                assert_eq!(top.data.as_ref().unwrap(), &bytes[128..128+length]);
            }
        }
    }
    #[test]
    fn npot_bc_fallback_crops_edge_blocks_identically_with_and_without_bc_support() {
        for fourcc in [b"DXT1", b"DXT3", b"DXT5"] {
            let mut payload = Vec::new();
            for colour in [0xf800, 0x07e0, 0x001f, 0xffff] { payload.extend(colour_block(fourcc, colour)); }
            let bytes = dds(fourcc, 6, 5, &payload);
            let colours = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
            for srgb in [false, true] {
                let cpu = dds_image(&bytes, srgb, false).unwrap();
                let supported = dds_image(&bytes, srgb, true).unwrap();
                assert_eq!(cpu.data, supported.data);
                assert_eq!(cpu.texture_descriptor.format, supported.texture_descriptor.format);
                assert_eq!((cpu.width(), cpu.height()), (6, 5));
                let pixels = cpu.data.as_ref().unwrap();
                for y in 0..5usize { for x in 0..6usize {
                    let rgb = colours[(y/4)*2+x/4];
                    assert_eq!(&pixels[(y*6+x)*4..(y*6+x)*4+4], &[rgb[0], rgb[1], rgb[2], alpha_for(fourcc)]);
                }}
            }
        }
    }
    #[test]
    fn unsupported_or_malformed_dds_remains_an_error_in_both_capability_paths() {
        for bc in [false, true] {
            assert!(dds_image(&dds(b"ATI2", 4, 4, &[0; 16]), true, bc).is_err());
            assert!(dds_image(&dds(b"DX10", 4, 4, &[0; 16]), true, bc).is_err());
            assert!(dds_image(&dds(b"DXT1", 4, 4, &[0; 7]), true, bc).is_err());
            assert!(dds_image(&dds(b"DXT5", 0, 4, &[0; 16]), false, bc).is_err());
            assert!(dds_image(&dds(b"DXT5", super::MAX_TEXTURE_SIDE + 4, 4, &[0; 16]), false, bc).is_err());
            let mut cube = dds(b"DXT1", 4, 4, &[0; 48]);
            cube[112..116].copy_from_slice(&0x0000_fe00u32.to_le_bytes());
            assert!(dds_image(&cube, true, bc).unwrap_err().contains("cube map"));
        }
    }

    #[test]
    fn checked_image_keeps_validated_multi_level_rgba_data() {
        // Authored bytes for an 8x8, 4x4, 2x2, 1x1 chain. Image::new's debug-only
        // base-level assertion must not reject this valid 340-byte payload.
        let data: Vec<u8> = (0..340).map(|i| (i % 251) as u8).collect();
        for format in [TextureFormat::Rgba8Unorm, TextureFormat::Rgba8UnormSrgb] {
            let image = super::checked_image(8, 8, 4, format, data.clone()).unwrap();
            assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (8, 8, 4));
            assert_eq!(image.texture_descriptor.format, format);
            assert_eq!(image.data.as_ref().unwrap(), &data);
        }
    }

    /// A legacy 32-bit `A8R8G8B8` DDS file with `mips` levels, optionally flagged as a
    /// six-face cube map (`caps2 = 0xFE00`).
    fn rgba8_dds(w: u32, h: u32, mips: u32, cube: bool, payload: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[..4].copy_from_slice(b"DDS ");
        let put = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut b, 4, 124);
        put(&mut b, 8, 0x21007); // CAPS | HEIGHT | WIDTH | PIXELFORMAT | MIPMAPCOUNT
        put(&mut b, 12, h);
        put(&mut b, 16, w);
        put(&mut b, 28, mips);
        put(&mut b, 76, 32); // pixel format size
        put(&mut b, 80, 0x41); // DDPF_RGB | DDPF_ALPHAPIXELS
        put(&mut b, 88, 32); // RGBBitCount
        put(&mut b, 92, 0x00FF_0000); // R mask
        put(&mut b, 96, 0x0000_FF00); // G mask
        put(&mut b, 100, 0x0000_00FF); // B mask
        put(&mut b, 104, 0xFF00_0000); // A mask
        put(&mut b, 108, 0x0040_1008); // DDSCAPS_COMPLEX | DDSCAPS_TEXTURE | DDSCAPS_MIPMAP
        if cube {
            put(&mut b, 112, 0xFE00);
        }
        b.extend_from_slice(payload);
        b
    }

    #[test]
    fn multimip_uncompressed_dds_and_cubemap_build_without_panic() {
        // 16x16 with 5 mips: 16^2 + 8^2 + 4^2 + 2^2 + 1^2 = 341 texels = 1364 RGBA8 bytes.
        let expected_2d = (16 * 16 + 8 * 8 + 4 * 4 + 2 * 2 + 1) * 4;
        let dds_2d = rgba8_dds(16, 16, 5, false, &vec![0xAB; expected_2d]);
        for (srgb, want_fmt) in [(true, TextureFormat::Rgba8UnormSrgb), (false, TextureFormat::Rgba8Unorm)] {
            let img = dds_image(&dds_2d, srgb, true).unwrap();
            assert_eq!(img.texture_descriptor.format, want_fmt);
            assert_eq!(img.texture_descriptor.size, super::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 });
            assert_eq!(img.texture_descriptor.mip_level_count, 5);
            assert_eq!(img.data.as_ref().unwrap().len(), expected_2d);
        }

        // 8x8 with 4 mips across 6 cube faces: (64 + 16 + 4 + 1) * 4 * 6 = 2040 bytes.
        let expected_cube = (8 * 8 + 4 * 4 + 2 * 2 + 1) * 4 * 6;
        let dds_cube = rgba8_dds(8, 8, 4, true, &vec![0xCD; expected_cube]);
        let cube_img = super::dds_cube_image(&dds_cube, true, true).unwrap();
        assert_eq!(cube_img.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
        assert_eq!(cube_img.texture_descriptor.size, super::Extent3d { width: 8, height: 8, depth_or_array_layers: 6 });
        assert_eq!(cube_img.texture_descriptor.mip_level_count, 4);
        assert_eq!(cube_img.data.as_ref().unwrap().len(), expected_cube);

        // Multi-mip odd-sized DXT1 decoded to RGBA8 on CPU: 6x6 (4 blocks) + 3x3 (1) + 1x1 (1).
        let mut odd_dxt1 = dds(b"DXT1", 6, 6, &[0x55; (4 + 1 + 1) * 8]);
        odd_dxt1[8..12].copy_from_slice(&0x21007u32.to_le_bytes());
        odd_dxt1[28..32].copy_from_slice(&3u32.to_le_bytes());
        let decoded = dds_image(&odd_dxt1, false, true).unwrap();
        assert_eq!(decoded.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(decoded.texture_descriptor.mip_level_count, 3);
        assert_eq!(decoded.data.as_ref().unwrap().len(), (6 * 6 + 3 * 3 + 1) * 4);

        // Multi-mip DXT1 cube decoded to RGBA8 when BC compression is unavailable.
        let mut dxt1_cube = dds(b"DXT1", 8, 8, &[0x55; (4 + 1 + 1 + 1) * 8 * 6]);
        dxt1_cube[8..12].copy_from_slice(&0x21007u32.to_le_bytes());
        dxt1_cube[28..32].copy_from_slice(&4u32.to_le_bytes());
        dxt1_cube[108..112].copy_from_slice(&0x0040_1008u32.to_le_bytes());
        dxt1_cube[112..116].copy_from_slice(&0xFE00u32.to_le_bytes());
        let decoded_cube = super::dds_cube_image(&dxt1_cube, true, false).unwrap();
        assert_eq!(decoded_cube.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
        assert_eq!(decoded_cube.texture_descriptor.mip_level_count, 4);
        assert_eq!(decoded_cube.data.as_ref().unwrap().len(), expected_cube);

        // Multi-layer array image via checked_image_layers.
        let expected_layers = (8 * 8 + 4 * 4 + 2 * 2 + 1) * 4 * 3;
        let arr = super::checked_image_layers(8, 8, 4, 3, TextureFormat::Rgba8Unorm, vec![0; expected_layers]).unwrap();
        assert_eq!(arr.texture_descriptor.mip_level_count, 4);
        assert_eq!(arr.texture_descriptor.size.depth_or_array_layers, 3);
        assert_eq!(arr.data.as_ref().unwrap().len(), expected_layers);

        // Truncated (mip-0 only) and overlong buffers are rejected cleanly with Err.
        assert!(super::checked_image(16, 16, 5, TextureFormat::Rgba8Unorm, vec![0; 16 * 16 * 4]).is_err());
        assert!(super::checked_image(16, 16, 5, TextureFormat::Rgba8Unorm, vec![0; expected_2d + 1]).is_err());
    }
}


#[cfg(test)]
pub(crate) mod bc5_tests {
    use super::*;

    pub(crate) fn dds(tag: &[u8; 4], w: u32, h: u32, mips: u32, payload: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; 128];
        bytes[..4].copy_from_slice(b"DDS ");
        for (offset, value) in [(4, 124), (8, 0x21007), (12, h), (16, w), (28, mips), (76, 32), (80, 4)] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[84..88].copy_from_slice(tag);
        bytes.extend_from_slice(payload);
        bytes
    }

    /// The DXT5 block of `painted.dds`: alpha 35 on every texel (both endpoints, index 0),
    /// colour bytes 255.
    pub(crate) const PAINTED: [u8; 16] = [35, 35, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255];

    pub(crate) struct OwnedData {
        root: std::path::PathBuf,
        pub(crate) data: GameData,
    }

    impl OwnedData {
        pub(crate) fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let root = std::env::temp_dir().join(format!("nvf-bc5-owned-{}-{stamp}-{serial}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            std::fs::create_dir(root.join("textures")).unwrap();
            let mut signed = [0; 16]; signed[0] = 129; signed[8] = 127;
            std::fs::write(root.join("textures/signed.dds"), dds(b"BC5S", 4, 4, 1, &signed)).unwrap();
            std::fs::write(root.join("textures/unsigned.dds"), dds(b"ATI2", 4, 4, 1, &signed)).unwrap();
            std::fs::write(root.join("textures/old.dds"), dds(b"DXT5", 4, 4, 1, &[255; 16])).unwrap();
            // A DXT5 whose alpha is a painted mask (35, the median), where old.dds's all-255
            // alpha holds none as a normal map (`FULL_MASK_MEAN`).
            std::fs::write(root.join("textures/painted.dds"), dds(b"DXT5", 4, 4, 1, &PAINTED)).unwrap();
            let data = GameData::new(Arc::new(fnv_vfs::Vfs::open(&root, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
            Self { root, data }
        }

        pub(crate) fn root(&self) -> &std::path::Path {
            &self.root
        }
    }

    impl Drop for OwnedData {
        fn drop(&mut self) {
            // Only these authored files and the two directories we created, no recursion.
            for name in ["signed.dds", "unsigned.dds", "old.dds", "painted.dds"] {
                let _ = std::fs::remove_file(self.root.join("textures").join(name));
            }
            let _ = std::fs::remove_dir(self.root.join("textures"));
            let _ = std::fs::remove_dir(&self.root);
        }
    }

    pub(crate) fn triangle() -> Mesh {
        use bevy::mesh::{Indices, PrimitiveTopology};
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::MAIN_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]])
            .with_inserted_indices(Indices::U32(vec![0, 1, 2]))
    }

    #[test]
    fn signed_and_unsigned_linear_images_keep_format_and_endpoint_meaning() {
        let mut block = [0; 16]; block[0] = 129; block[8] = 127;
        let signed = dds(b"BC5S", 4, 4, 1, &block);
        let native = dds_image(&signed, false, true).unwrap();
        assert_eq!(native.texture_descriptor.format, TextureFormat::Bc5RgSnorm);
        assert_eq!(native.data.as_deref(), Some(block.as_slice()));
        let fallback = dds_image(&signed, false, false).unwrap();
        assert_eq!(fallback.texture_descriptor.format, TextureFormat::Rg8Snorm);
        assert_eq!(fallback.data.as_deref(), Some([129, 127].repeat(16).as_slice()));
        let unsigned = dds(b"ATI2", 4, 4, 1, &block);
        let native_u = dds_image(&unsigned, false, true).unwrap();
        assert_eq!(native_u.texture_descriptor.format, TextureFormat::Bc5RgUnorm);
        assert_eq!(native_u.data.as_deref(), Some(block.as_slice()));
        let fallback_u = dds_image(&unsigned, false, false).unwrap();
        assert_eq!(fallback_u.texture_descriptor.format, TextureFormat::Rg8Unorm);
        assert_eq!(fallback_u.data, fallback.data);
        for bytes in [&signed, &unsigned] {
            assert!(dds_image(bytes, true, true).unwrap_err().contains("no sRGB"));
            assert!(alpha_shares(bytes).is_none());
            assert!(alpha_map(bytes).is_none());
        }
        for format in [TextureFormat::Bc5RgSnorm, TextureFormat::Bc5RgUnorm, TextureFormat::Rg8Snorm, TextureFormat::Rg8Unorm] {
            assert!(crate::nif_spawn::format_lacks_alpha(format));
        }
        assert!(!crate::nif_spawn::format_lacks_alpha(TextureFormat::Rgba8Unorm));
    }

    #[test]
    fn normal_expansion_is_finite_without_shader_bias_or_alpha_confusion() {
        // Outside the unit disk, on its edge, and at zero: independent literal bytes.
        for (x, y, rgba) in [(129, 127, [0, 255, 128, 255]), (127, 0, [255, 128, 128, 255]), (0, 0, [128, 128, 255, 255])] {
            let mut block = [0; 16]; block[0] = x; block[8] = y;
            let bytes = dds(b"BC5S", 4, 4, 1, &block);
            for bc in [false, true] {
                let normal = dds_texture(&bytes, TextureUsage::Normal, bc, false).unwrap();
                assert_eq!(normal.image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
                assert_eq!(normal.image.data.as_deref(), Some(rgba.repeat(16).as_slice()));
                assert!(normal.lacks_alpha, "synthesized alpha is not a specular mask");
                for pixel in normal.image.data.as_ref().unwrap().as_chunks::<4>().0 {
                    let n = Vec3::new(pixel[0] as f32, pixel[1] as f32, pixel[2] as f32) / 127.5 - Vec3::ONE;
                    assert!(n.is_finite() && n.length_squared() > 0.0);
                }
            }
        }
        // Unsigned XY: native `Bc5RgUnorm` when BC-supported and block-aligned, or CPU-expanded
        // with its own unbias (not signed byte reinterpretation) when BC support is unavailable.
        let mut block = [0; 16]; block[0] = 255;
        let ati2 = dds(b"ATI2", 4, 4, 1, &block);
        let native = dds_texture(&ati2, TextureUsage::Normal, true, false).unwrap();
        assert_eq!(native.image.texture_descriptor.format, TextureFormat::Bc5RgUnorm);
        assert_eq!(native.image.data.as_deref(), Some(block.as_slice()));
        assert!(native.lacks_alpha, "native BC5 normal map carries no specular mask");
        let fallback = dds_texture(&ati2, TextureUsage::Normal, false, false).unwrap();
        assert_eq!(fallback.image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(fallback.image.data.as_deref(), Some([255, 0, 128, 255].repeat(16).as_slice()));
    }

    #[test]
    fn bc5_partial_dimensions_and_mips_keep_exact_upload_lengths() {
        let bytes = dds(b"BC5S", 5, 3, 2, &[0; 48]);
        let linear = dds_image(&bytes, false, true).unwrap();
        assert_eq!((linear.width(), linear.height(), linear.texture_descriptor.mip_level_count), (5, 3, 2));
        assert_eq!(linear.texture_descriptor.format, TextureFormat::Rg8Snorm);
        assert_eq!(linear.data.as_ref().unwrap().len(), (15 + 2) * 2);
        let normal = dds_texture(&bytes, TextureUsage::Normal, true, false).unwrap();
        assert_eq!(normal.image.data.as_deref(), Some([128, 128, 255, 255].repeat(17).as_slice()));
        let top = dds_image_top(&bytes, false, true).unwrap();
        assert_eq!(top.texture_descriptor.mip_level_count, 1);
        assert_eq!(top.data.as_ref().unwrap().len(), 30);
        assert!(dds_image(&bytes[..bytes.len() - 1], false, true).is_err());
    }

    #[test]
    fn cache_roles_isolate_normal_linear_color_and_failure() {
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::default();
        // A refused color request must not poison either valid interpretation.
        assert!(cache.get("signed.dds", true, &owned.data, &mut images, None).is_none());
        let linear = cache.get("signed.dds", false, &owned.data, &mut images, None).unwrap();
        let normal = cache.normal("signed.dds", &owned.data, &mut images, None).unwrap();
        assert_ne!(linear, normal.0);
        assert!(normal.1);
        assert_eq!(images.get(&linear).unwrap().texture_descriptor.format, TextureFormat::Bc5RgSnorm);
        assert_eq!(images.get(&normal.0).unwrap().texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(cache.normal("SIGNED.dds", &owned.data, &mut images, None).unwrap(), normal);
        assert_eq!(cache.get("signed.dds", false, &owned.data, &mut images, None), Some(linear));
        let old_color = cache.get("old.dds", true, &owned.data, &mut images, None).unwrap();
        let old_linear = cache.get("old.dds", false, &owned.data, &mut images, None).unwrap();
        let old_normal = cache.normal("old.dds", &owned.data, &mut images, None).unwrap();
        assert_ne!(old_color, old_linear);
        assert_ne!(old_linear, old_normal.0);
        assert_ne!(old_color, old_normal.0);
        // Its alpha is all 255: no specular mask as a normal map (`FULL_MASK_MEAN`, #6232).
        assert!(old_normal.1);
        assert_eq!(images.get(&old_color).unwrap().texture_descriptor.format, TextureFormat::Bc3RgbaUnormSrgb);
        assert_eq!(images.get(&old_normal.0).unwrap().texture_descriptor.format, TextureFormat::Bc3RgbaUnorm);
        assert_eq!(images.get(&old_linear).unwrap().data, images.get(&old_normal.0).unwrap().data);
        assert_eq!(cache.failures.len(), 1);
        assert!(cache.has_or_ahead("textures\\signed.dds"));
        cache.offer("textures\\signed.dds".into(), vec![1, 2, 3], 0.0);
        assert!(cache.ahead.is_empty());
    }

    #[test]
    fn normal_workers_share_one_handle_and_preserve_metadata_through_adoption() {
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::default();
        let provider = images.get_handle_provider();
        let empty = TextureSnapshot::new();
        let barrier = std::sync::Barrier::new(6);
        let handles = std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..6).map(|_| scope.spawn(|| {
                barrier.wait();
                worker_texture("signed.dds", TextureUsage::Normal, &owned.data, &empty, &cache.workers, &provider, true).unwrap()
            })).collect();
            tasks.into_iter().map(|task| task.join().unwrap()).collect::<Vec<_>>()
        });
        assert!(handles.iter().all(|h| *h == handles[0]));
        assert!(handles[0].2);
        assert_eq!(cache.workers.entries.lock().unwrap().len(), 1);
        // Main adoption runs before take_workers, using the worker's exact identity.
        let normal = cache.normal("signed.dds", &owned.data, &mut images, None).unwrap();
        assert_eq!(normal, (handles[0].0.clone(), true));
        assert_eq!(cache.take_workers(&mut images, 1.0), 0);
        let snapshot = cache.snapshot(&images);
        assert_eq!(snapshot.get(&("textures\\signed.dds".into(), TextureUsage::Normal)), Some(handles[0].clone()));
        let isolated = WorkerTextures::default();
        assert_eq!(worker_texture("signed.dds", TextureUsage::Normal, &owned.data, &snapshot, &isolated, &provider, true), Some(handles[0].clone()));
        assert!(isolated.entries.lock().unwrap().is_empty(), "snapshot hit must not decode again");
        let linear = worker_texture("signed.dds", TextureUsage::Linear, &owned.data, &snapshot, &cache.workers, &provider, true).unwrap();
        assert_ne!(linear.0, normal.0);
        assert_eq!(linear.1, TextureFormat::Bc5RgSnorm);
        assert_eq!(cache.take_workers(&mut images, 2.0), 1);
        assert_eq!(cache.get("signed.dds", false, &owned.data, &mut images, None), Some(linear.0));
        assert!(worker_texture("signed.dds", TextureUsage::Color, &owned.data, &snapshot, &cache.workers, &provider, true).is_none());
        cache.take_workers(&mut images, 3.0);
        assert_eq!(cache.failures.len(), 1);
        assert!(worker_texture("signed.dds", TextureUsage::Color, &owned.data, &snapshot, &cache.workers, &provider, true).is_none());
        cache.take_workers(&mut images, 4.0);
        assert_eq!(cache.failures.len(), 1);
        assert_eq!(cache.normal("signed.dds", &owned.data, &mut images, None).unwrap(), normal);
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn terrain_bc1_normal_keeps_shared_alpha_and_bc5_fallback() {
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let terrain = cache.terrain_normal_bc1("old.dds", &owned.data, &mut images, None).unwrap();
        let (shared, lacks_alpha) = cache.normal("old.dds", &owned.data, &mut images, None).unwrap();
        assert_ne!(terrain, shared);
        assert!(lacks_alpha, "all-white alpha is unpainted");
        let terrain = images.get(&terrain).unwrap();
        let shared = images.get(&shared).unwrap();
        assert_eq!(terrain.texture_descriptor.format, TextureFormat::Bc1RgbaUnorm);
        assert_eq!(terrain.data.as_deref(), Some([255, 255, 255, 255, 0, 0, 0, 0].as_slice()));
        assert_eq!(shared.texture_descriptor.format, TextureFormat::Bc3RgbaUnorm);
        assert_eq!(shared.data.as_deref(), Some([255; 16].as_slice()));

        // Ascending endpoints and all four source indices (0, 1, 2, 3 in each row).
        let bc2 = dds(b"DXT3", 4, 4, 1, &[0, 0, 0, 0, 0, 0, 0, 0, 31, 0, 0, 248, 228, 228, 228, 228]);
        let terrain = dds_texture(&bc2, TextureUsage::TerrainNormalBc1, true, false).unwrap().image;
        assert_eq!(terrain.texture_descriptor.format, TextureFormat::Bc1RgbaUnorm);
        // The BC1 block must use descending endpoints and indices 1, 0, 3, 2.
        assert_eq!(terrain.data.as_deref(), Some([0, 248, 31, 0, 177, 177, 177, 177].as_slice()));

        let terrain = cache.terrain_normal_bc1("signed.dds", &owned.data, &mut images, None).unwrap();
        let (shared, _) = cache.normal("signed.dds", &owned.data, &mut images, None).unwrap();
        let terrain = images.get(&terrain).unwrap();
        let shared = images.get(&shared).unwrap();
        assert_eq!(terrain.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(terrain.data, shared.data);
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn terrain_reuses_the_confirmed_mesh_handle_not_the_first_cached_copy() {
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let (canonical, _) = cache.normal("old.dds", &owned.data, &mut images, None).unwrap();
        let fallback = cache.terrain_normal_bc1("old.dds", &owned.data, &mut images, None).unwrap();
        assert_eq!(images.get(&fallback).unwrap().texture_descriptor.format, TextureFormat::Bc1RgbaUnorm);
        let snapshot = cache.snapshot(&images);
        assert_eq!(snapshot.get(&("textures\\old.dds".into(), TextureUsage::Normal)).unwrap().0, canonical);
        assert!(cache.terrain_normal_replacements(&images).is_empty(), "a cached normal alone isn't proof of mesh use");
        // A worker with an older snapshot can decode a second handle for this key.
        let (mesh, _, _) = worker_texture("old.dds", TextureUsage::Normal, &owned.data,
            &TextureSnapshot::new(), &cache.workers, &images.get_handle_provider(), true).unwrap();
        assert_ne!(mesh, canonical);
        assert_eq!(cache.take_workers(&mut images, 1.0), 1);
        cache.record_mesh_normals(std::iter::once(mesh.id()));
        let ready: HashMap<_, _> = cache.terrain_normal_replacements(&images).into_iter().collect();
        assert_eq!(ready, HashMap::from([(fallback.id(), mesh.clone())]));
        let count = images.len();
        assert_eq!(cache.terrain_normal_bc1("Textures/OLD.DDS", &owned.data, &mut images, None), Some(fallback.clone()));
        assert_eq!(images.len(), count, "terrain must not allocate a BC1 copy");
        cache.retire_terrain_normals(&ready);
        assert_eq!(cache.normal("old.dds", &owned.data, &mut images, None).unwrap().0, canonical);
        assert_eq!(cache.terrain_normal_bc1("old.dds", &owned.data, &mut images, None), Some(mesh));
        assert!(images.contains(&fallback), "retirement must not remove an image another reader still holds");

        cache.mesh_normals.clear();
        assert_ne!(cache.terrain_normal_bc1("old.dds", &owned.data, &mut images, None), Some(fallback));
    }

    #[test]
    fn unsigned_normal_upload_covers_full_chain_capability_and_partial_blocks() {
        let data: Vec<u8> = (0..7).flat_map(|block| [block; 16]).collect();
        let bytes = dds(b"ATI2", 8, 8, 4, &data);
        // 8x8, 4x4, 2x2, 1x1. Even the final two mips occupy a full BC5 block.
        let native = dds_texture(&bytes, TextureUsage::Normal, true, false).unwrap();
        assert_eq!(native.image.texture_descriptor.format, TextureFormat::Bc5RgUnorm);
        assert_eq!(native.image.texture_descriptor.mip_level_count, 4);
        assert_eq!(native.image.data.as_deref(), Some(data.as_slice()));
        assert!(native.lacks_alpha);

        let fallback = dds_texture(&bytes, TextureUsage::Normal, false, false).unwrap();
        assert_eq!(fallback.image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(fallback.image.texture_descriptor.mip_level_count, 4);
        assert_eq!(fallback.image.data.as_ref().unwrap().len(), (64 + 16 + 4 + 1) * 4);
        for (w, h) in [(6_u32, 4_u32), (4, 6), (2, 4), (4, 2), (1, 1)] {
            let blocks = vec![0; (w.div_ceil(4) * h.div_ceil(4) * 16) as usize];
            let partial = dds_texture(&dds(b"ATI2", w, h, 1, &blocks), TextureUsage::Normal, true, false).unwrap();
            assert_eq!(partial.image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
            assert_eq!(partial.image.data.as_ref().unwrap().len(), (w * h * 4) as usize);
        }
        assert!(dds_texture(&bytes[..bytes.len() - 1], TextureUsage::Normal, true, false).is_err());
    }

    #[test]
    fn unsigned_normal_cache_uses_the_reported_bc_capability() {
        let owned = OwnedData::new();
        for (formats, expected) in [
            (CompressedImageFormats::empty(), TextureFormat::Rgba8Unorm),
            (CompressedImageFormats::BC, TextureFormat::Bc5RgUnorm),
        ] {
            let mut cache = TextureCache::default();
            let mut images = Assets::<Image>::default();
            let formats = CompressedImageFormatSupport(formats);
            let loaded = cache.normal_with_format("unsigned.dds", &owned.data, &mut images, Some(&formats)).unwrap();
            assert_eq!(loaded.1, expected);
            assert!(loaded.2);
            images.remove(loaded.0.id()).unwrap();
            assert_eq!(cache.normal_with_format("unsigned.dds", &owned.data, &mut images, Some(&formats)), Some(loaded));
        }
    }

    /// The authored `_n` role (#2981): unsigned BC5 on the block grid goes up natively,
    /// otherwise its channels are stored as they are; signed BC5 is moved to 0..1. Both
    /// fall back to `Rg8Unorm`, which Bevy reads as a two-channel normal map too.
    #[test]
    fn two_channel_normals_keep_unsigned_bytes_and_bias_signed_ones() {
        let usage = TextureUsage::NormalTwoChannel;
        // Red endpoint 129, green 127, every index 0: each texel is the first endpoint.
        let mut block = [0; 16]; block[0] = 129; block[8] = 127;
        let unsigned = dds(b"ATI2", 4, 4, 1, &block);
        let native = dds_texture(&unsigned, usage, true, false).unwrap();
        assert_eq!(native.image.texture_descriptor.format, TextureFormat::Bc5RgUnorm);
        assert_eq!(native.image.data.as_deref(), Some(block.as_slice()));
        assert!(native.lacks_alpha, "two channels hold no specular mask");
        let fallback = dds_texture(&unsigned, usage, false, false).unwrap();
        assert_eq!(fallback.image.texture_descriptor.format, TextureFormat::Rg8Unorm);
        assert_eq!(fallback.image.data.as_deref(), Some([129, 127].repeat(16).as_slice()), "unsigned bytes unchanged");
        assert!(fallback.lacks_alpha);
        // Signed: -127 reads as -1 (byte 0), 127 as 1 (byte 255), 0 as 0 (byte 128); never native.
        for (x, y, want) in [(129u8, 127u8, [0u8, 255]), (0, 0, [128, 128]), (64, 192, [192, 63])] {
            let mut block = [0; 16]; block[0] = x; block[8] = y;
            let signed = dds(b"BC5S", 4, 4, 1, &block);
            for bc in [true, false] {
                let t = dds_texture(&signed, usage, bc, false).unwrap();
                assert_eq!(t.image.texture_descriptor.format, TextureFormat::Rg8Unorm, "signed BC5, bc {bc}");
                assert_eq!(t.image.data.as_deref(), Some(want.repeat(16).as_slice()), "signed ({x}, {y}), bc {bc}");
                assert!(t.lacks_alpha);
            }
        }
        // Off the block grid with BC support: decoded, exact length for two levels.
        let odd = dds(b"ATI2", 5, 3, 2, &[0; 48]);
        let t = dds_texture(&odd, usage, true, false).unwrap();
        assert_eq!(t.image.texture_descriptor.format, TextureFormat::Rg8Unorm);
        assert_eq!(t.image.data.as_ref().unwrap().len(), (15 + 2) * 2);
        // Three-channel files load as the game's normal maps do.
        assert_eq!(dds_texture(&dds(b"DXT5", 4, 4, 1, &[0; 16]), usage, true, false).unwrap().image.texture_descriptor.format, TextureFormat::Bc3RgbaUnorm);
        assert!(dds_texture(&dds(b"BC4U", 4, 4, 1, &[0; 8]), usage, true, false).err().unwrap().contains("BC4"));
    }

    /// A legacy uncompressed 24-bit `R8G8B8` file (`DDPF_RGB`, 24 bits, masks 0xFF0000 /
    /// 0xFF00 / 0xFF [documented: MS "Programming Guide for DDS", common formats table]) of
    /// `w`x`h` with `mips` levels, then `payload`.
    pub(crate) fn r8g8b8(w: u32, h: u32, mips: u32, payload: &[u8]) -> Vec<u8> {
        rgb_masks(w, h, mips, 24, [0xFF_0000, 0xFF00, 0xFF, 0], payload)
    }

    /// A legacy uncompressed file of `bits` per texel with the R, G, B and A `masks`
    /// (`DDPF_RGB`, with `DDPF_ALPHAPIXELS` when the alpha mask is not 0; the rows of the
    /// layouts table of dds.md §2 and §2.1) of `w`x`h` with `mips` levels, then `payload`.
    pub(crate) fn rgb_masks(w: u32, h: u32, mips: u32, bits: u32, masks: [u32; 4], payload: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; 128];
        bytes[..4].copy_from_slice(b"DDS ");
        let flags = if masks[3] == 0 { 0x40 } else { 0x41 };
        for (offset, value) in [(4, 124), (8, 0x2100F), (12, h), (16, w), (20, w * bits / 8), (28, mips), (76, 32), (80, flags), (88, bits), (92, masks[0]), (96, masks[1]), (100, masks[2]), (104, masks[3]), (108, 0x1000)] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(payload);
        bytes
    }

    /// Uncompressed 24-bit files load in every role a pack's file can have, at any size: the
    /// rows are packed tight (`(width * 24 + 7) / 8` bytes, [documented: MS "Programming
    /// Guide for DDS", DDS File Layout]), so a 5x3 file of three levels (5x3, 2x1, 1x1) is
    /// 54 bytes, each texel stored B, G, R and read as opaque RGBA8; the colour space follows
    /// the role. As a normal map, whether its made-up alpha (255) counts as a specular mask
    /// goes by the mean-alpha rule ([`FULL_MASK_MEAN`]), which looks only at levels of at
    /// least 4x4: a 5x3 file has none, so it keeps a full mask; an 8x4 file holds none.
    #[test]
    fn uncompressed_24_bit_files_load_in_every_role_at_any_size() {
        let payload: Vec<u8> = (0..54u8).collect();
        let bytes = r8g8b8(5, 3, 3, &payload);
        let want: Vec<u8> = payload.chunks(3).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
        for usage in [TextureUsage::Color, TextureUsage::Linear, TextureUsage::Normal, TextureUsage::NormalTwoChannel] {
            for bc in [true, false] {
                let t = dds_texture(&bytes, usage, bc, false).unwrap_or_else(|e| panic!("{usage:?}, bc {bc}: {e}"));
                let srgb = usage == TextureUsage::Color;
                assert_eq!(t.image.texture_descriptor.format, if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm }, "{usage:?}");
                assert_eq!((t.image.width(), t.image.height(), t.image.texture_descriptor.mip_level_count), (5, 3, 3));
                assert_eq!(t.image.data.as_deref(), Some(want.as_slice()), "{usage:?}: tight rows, B G R to R G B A");
                assert_eq!(t.source, Some(fnv_dds::Format::R8G8B8));
                if usage == TextureUsage::Normal {
                    // Known gap, not changed here: a layout without alpha used as a normal map
                    // with a side under 4 texels gets its made-up alpha of 255 read as a full
                    // specular mask (the tiny-map case of #6232; pbr-loader-gaps handoff).
                    assert!(!t.lacks_alpha, "5x3: no level of 4x4 or more, so the mean-alpha rule does not apply");
                }
            }
        }
        // Every side of level 0 at least 4: the made-up alpha is all but full, so no mask.
        let wide = r8g8b8(8, 4, 1, &[0x80; 96]);
        for bc in [true, false] {
            assert!(dds_texture(&wide, TextureUsage::Normal, bc, false).unwrap().lacks_alpha, "8x4, bc {bc}: no specular mask");
        }
        // One byte short of the tight layout: refused as cut off, never read with padded rows.
        assert!(dds_texture(&bytes[..bytes.len() - 1], TextureUsage::Color, true, false).is_err());
    }

    /// The two-channel role has handles of its own beside the Normal and Linear roles of the
    /// same file, and is among the roles a read-ahead offer and `has_or_ahead` look at.
    #[test]
    fn two_channel_role_is_cached_apart_from_normal_and_linear() {
        let owned = OwnedData::new();
        let cache = TextureCache::default();
        let images = Assets::<Image>::default();
        let provider = images.get_handle_provider();
        let empty = TextureSnapshot::new();
        let two = worker_texture("unsigned.dds", TextureUsage::NormalTwoChannel, &owned.data, &empty, &cache.workers, &provider, true).unwrap();
        let normal = worker_texture("unsigned.dds", TextureUsage::Normal, &owned.data, &empty, &cache.workers, &provider, true).unwrap();
        let linear = worker_texture("unsigned.dds", TextureUsage::Linear, &owned.data, &empty, &cache.workers, &provider, true).unwrap();
        assert!(two.0 != normal.0 && two.0 != linear.0);
        assert_eq!((two.1, normal.1, linear.1), (TextureFormat::Bc5RgUnorm, TextureFormat::Bc5RgUnorm, TextureFormat::Bc5RgUnorm));
        assert!(TEXTURE_USAGES.contains(&TextureUsage::NormalTwoChannel));
        let only_two = TextureCache::default();
        let _ = worker_texture("unsigned.dds", TextureUsage::NormalTwoChannel, &owned.data, &empty, &only_two.workers, &provider, true).unwrap();
        assert!(only_two.has_or_ahead("textures\\unsigned.dds"), "a two-channel load counts as loaded");
    }

    #[test]
    fn release_tracks_each_usage_and_clamped_copy_independently() {
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::default();
        let color = cache.get("old.dds", true, &owned.data, &mut images, None).unwrap();
        let linear = cache.get("old.dds", false, &owned.data, &mut images, None).unwrap();
        let clamped = cache.get_clamped("old.dds", false, &owned.data, &mut images, None).unwrap();
        let normal = cache.normal("old.dds", &owned.data, &mut images, None).unwrap();
        assert_ne!(linear, clamped);
        drop((color, linear, clamped));
        let mut idle = crate::release::Unused::default();
        let hints = crate::release::ImageHints::default();
        let keep = crate::release::KeepLimits { secs: 0.0, max: 0 };
        assert_eq!(cache.release(&mut idle, &hints, 1.0, keep), 3);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.normal("old.dds", &owned.data, &mut images, None).unwrap(), normal);
        drop(normal);
        assert_eq!(cache.release(&mut idle, &hints, 2.0, keep), 1);
        assert!(cache.is_empty());
        assert!(cache.snapshot(&images).is_empty());
    }

    /// A snapshot a running worker task keeps holds none of the cache's textures (#5439):
    /// the ledger sees an unused texture idle and the sweep (a trim's limits here) drops it
    /// with the snapshot alive; the snapshot then no longer gives it, so a worker decodes it
    /// again. A texture something else holds stays given.
    #[test]
    fn a_live_snapshot_does_not_keep_the_cache_textures_in_use() {
        use crate::release::{GpuLedger, ImageHints, Unused, TRIM};
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::default();
        let drawn = cache.get("old.dds", true, &owned.data, &mut images, None).unwrap();
        let left = cache.get("old.dds", false, &owned.data, &mut images, None).unwrap();
        drop(left);
        let snapshot = Arc::new(cache.snapshot(&images));
        let (color, linear) = (("textures\\old.dds".to_string(), TextureUsage::Color), ("textures\\old.dds".to_string(), TextureUsage::Linear));
        assert_eq!(snapshot.len(), 2);
        assert!(snapshot.contains_key(&linear));
        let mut l = GpuLedger::default();
        l.count_textures(cache.handles(), &cache.worker_copies(), &images);
        assert!(l.textures_idle > 0, "the snapshot's copy is no holder");
        assert_eq!(cache.release(&mut Unused::default(), &ImageHints::default(), 1.0, TRIM), 1, "the unused one goes");
        assert!(snapshot.get(&linear).is_none() && !snapshot.contains_key(&linear));
        assert_eq!(snapshot.get(&color).map(|(h, ..)| h), Some(drawn));
    }

    /// The GPU ledger counts every image the cache holds, the clamped copy too, by its
    /// descriptor, and splits them by whether a material still holds them.
    #[test]
    fn the_gpu_ledger_counts_the_cache_and_its_clamped_copies() {
        use crate::release::{image_bytes, GpuLedger};
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::default();
        let color = cache.get("old.dds", true, &owned.data, &mut images, None).unwrap();
        let clamped = cache.get_clamped("old.dds", false, &owned.data, &mut images, None).unwrap();
        let normal = cache.normal("old.dds", &owned.data, &mut images, None).unwrap().0;
        let bytes = |h: &Handle<Image>| image_bytes(images.get(h).unwrap());
        let (held, all) = (bytes(&color) + bytes(&clamped), bytes(&color) + bytes(&clamped) + bytes(&normal));
        assert!(all > 0);
        drop(normal);
        let mut l = GpuLedger::default();
        l.count_textures(cache.handles(), &cache.worker_copies(), &images);
        assert_eq!((l.texture_count, l.textures_unsized), (3, 0));
        assert_eq!((l.textures_in_use, l.textures_idle), (held, all - held));
        drop((color, clamped));
        l.count_textures(cache.handles(), &cache.worker_copies(), &images);
        assert_eq!((l.textures_in_use, l.textures_idle), (0, all));
    }

    /// The worker list's copy of a texture taken into the cache is the cache's own (#5439):
    /// the ledger counts the texture idle and the sweep sees it unused; the entry stays its
    /// keep time in a regular sweep and goes at a travel trim's.
    #[test]
    fn worker_entries_are_the_cache_own_copies_and_go_at_a_trim() {
        use crate::release::{GpuLedger, ImageHints, KeepLimits, Unused, TRIM};
        let owned = OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::default();
        let provider = images.get_handle_provider();
        let warmed = worker_texture("old.dds", TextureUsage::Color, &owned.data, &TextureSnapshot::new(), &cache.workers, &provider, true).unwrap();
        drop(warmed);
        assert_eq!(cache.take_workers(&mut images, 1.0), 1);
        assert_eq!(cache.worker_copies().values().sum::<usize>(), 1);
        let mut l = GpuLedger::default();
        l.count_textures(cache.handles(), &cache.worker_copies(), &images);
        assert!(l.textures_in_use == 0 && l.textures_idle > 0, "the worker copy holds nothing");
        // A regular sweep without a grace time sees it unused and drops it; the worker entry
        // waits out its keep time.
        let (mut idle, hints) = (Unused::default(), ImageHints::default());
        assert_eq!(cache.release(&mut idle, &hints, 2.0, KeepLimits { secs: 0.0, max: 100 }), 1);
        assert_eq!(cache.workers.entries_len(), 1);
        // A trim drops it whatever its age.
        cache.release(&mut idle, &hints, 3.0, TRIM);
        assert_eq!(cache.workers.entries_len(), 0);
    }
}

/// DX10 files, BC7 and BC4 per role (#2981 stage 1). Every file is generated here.
#[cfg(test)]
mod dx10_tests {
    use super::*;

    /// A DX10 DDS file: the header with FourCC `DX10`, the extension (DXGI code, 2D, an
    /// array of one, `misc` and `flags2` as given), then `payload`.
    pub(super) fn dx10(dxgi: u32, misc: u32, flags2: u32, w: u32, h: u32, mips: u32, payload: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; 128];
        bytes[..4].copy_from_slice(b"DDS ");
        for (offset, value) in [(4, 124), (8, 0x21007), (12, h), (16, w), (28, mips), (76, 32), (80, 4), (108, 0x1000)] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[84..88].copy_from_slice(b"DX10");
        for value in [dxgi, 3, misc, 1, flags2] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(payload);
        bytes
    }

    const OPAQUE: u32 = 3;
    const ROLES: [TextureUsage; 3] = [TextureUsage::Color, TextureUsage::Linear, TextureUsage::Normal];

    #[test]
    fn bc7_takes_its_colour_space_from_the_role_not_the_code() {
        let block: Vec<u8> = (0..16).collect();
        for code in [98, 99] {
            let bytes = dx10(code, 0, 0, 4, 4, 1, &block);
            for (usage, format) in ROLES.into_iter().zip([TextureFormat::Bc7RgbaUnormSrgb, TextureFormat::Bc7RgbaUnorm, TextureFormat::Bc7RgbaUnorm]) {
                let t = dds_texture(&bytes, usage, true, false).unwrap();
                assert_eq!(t.image.texture_descriptor.format, format, "dxgi {code} {usage:?}");
                assert_eq!(t.image.data.as_deref(), Some(block.as_slice()));
                assert!(!t.lacks_alpha, "no alpha mode stated: the alpha may be a mask");
            }
            // An OPAQUE alpha mode says the alpha holds no mask, whatever the role.
            let opaque = dx10(code, 0, OPAQUE, 4, 4, 1, &block);
            for usage in ROLES {
                assert!(dds_texture(&opaque, usage, true, false).unwrap().lacks_alpha);
            }
        }
        assert_eq!(dds_image(&dx10(99, 0, 0, 4, 4, 1, &block), false, true).unwrap().texture_descriptor.format, TextureFormat::Bc7RgbaUnorm);
    }

    #[test]
    fn bc7_off_the_block_grid_or_without_bc_support_is_refused() {
        // 6×5: 2×2 blocks.
        let odd = dx10(98, 0, 0, 6, 5, 1, &[0; 64]);
        for usage in ROLES {
            let e = dds_texture(&odd, usage, true, false).err().unwrap();
            assert!(e.contains("multiples of 4") && e.contains("6x5"), "{e}");
        }
        assert!(dds_image_top(&odd, true, true).unwrap_err().contains("multiples of 4"));
        let even = dx10(99, 0, 0, 8, 8, 1, &[0; 64]);
        for usage in ROLES {
            assert!(dds_texture(&even, usage, false, false).err().unwrap().contains("BC texture support"));
        }
    }

    /// Full chains down to 1×1 upload with whole blocks per level; a chain longer than the
    /// size allows parses (fnv-dds takes up to 32 levels) and is refused at upload.
    #[test]
    fn bc7_and_bc4_full_chains_upload_with_exact_lengths() {
        let total: usize = (0..13).map(|i| (4096usize >> i).max(1).div_ceil(4).pow(2) * 16).sum();
        let big = dx10(99, 0, 0, 4096, 4096, 13, &vec![0; total]);
        let img = dds_image(&big, true, true).unwrap();
        assert_eq!((img.width(), img.texture_descriptor.mip_level_count, img.data.as_ref().unwrap().len()), (4096, 13, total));
        let too_long = dx10(99, 0, 0, 4096, 4096, 14, &vec![0; total + 16]);
        assert!(Dds::parse(&too_long).is_ok());
        assert!(dds_image(&too_long, true, true).unwrap_err().contains("14 mip levels"));
        let small = dx10(98, 0, 0, 8, 4, 4, &[0; 80]);
        let img = dds_image(&small, false, true).unwrap();
        assert_eq!((img.texture_descriptor.mip_level_count, img.data.as_ref().unwrap().len()), (4, 80));
        assert_eq!(dds_image_top(&small, false, true).unwrap().data.as_ref().unwrap().len(), 32);
        // 5×3 BC4, 3 levels (5×3, 2×1, 1×1), off the grid: decoded to R8, one byte a texel.
        let bc4 = dx10(80, 0, 0, 5, 3, 3, &[0; 32]);
        let img = dds_image(&bc4, false, true).unwrap();
        assert_eq!(img.texture_descriptor.format, TextureFormat::R8Unorm);
        assert_eq!((img.texture_descriptor.mip_level_count, img.data.as_ref().unwrap().len()), (3, 15 + 2 + 1));
    }

    #[test]
    fn bc4_is_linear_data_native_or_decoded_to_r8() {
        // Unsigned: endpoints 255/0, indices 0..7 twice; signed: 127/-127.
        let unsigned = [255u8, 0, 0x88, 0xc6, 0xfa, 0x88, 0xc6, 0xfa];
        let signed = [127u8, 129, 0x88, 0xc6, 0xfa, 0x88, 0xc6, 0xfa];
        for (code, block, native, fallback) in [
            (80, unsigned, TextureFormat::Bc4RUnorm, TextureFormat::R8Unorm),
            (81, signed, TextureFormat::Bc4RSnorm, TextureFormat::R8Snorm),
        ] {
            let bytes = dx10(code, 0, 0, 4, 4, 1, &block);
            let t = dds_texture(&bytes, TextureUsage::Linear, true, false).unwrap();
            assert_eq!(t.image.texture_descriptor.format, native);
            assert_eq!(t.image.data.as_deref(), Some(block.as_slice()));
            assert!(t.lacks_alpha);
            let t = dds_texture(&bytes, TextureUsage::Linear, false, false).unwrap();
            assert_eq!(t.image.texture_descriptor.format, fallback);
            assert_eq!(t.image.data.as_ref().unwrap().len(), 16);
            assert!(t.lacks_alpha);
            for usage in [TextureUsage::Color, TextureUsage::Normal] {
                for bc in [true, false] {
                    assert!(dds_texture(&bytes, usage, bc, false).err().unwrap().contains("BC4"), "{usage:?}");
                }
            }
            assert!(alpha_shares(&bytes).is_none());
            assert!(alpha_map(&bytes).is_none());
        }
        // The R8 bytes: 255, 0, then 6/7 … 1/7 of 255, rounded.
        let decoded = dds_image(&dx10(80, 0, 0, 4, 4, 1, &unsigned), false, false).unwrap();
        assert_eq!(&decoded.data.as_ref().unwrap()[..8], &[255, 0, 219, 182, 146, 109, 73, 36]);
        let decoded = dds_image(&dx10(81, 0, 0, 4, 4, 1, &signed), false, false).unwrap();
        assert_eq!(&decoded.data.as_ref().unwrap()[..8], &[127, 129, 91, 54, 18, 238, 202, 165]);
        // The legacy BC4U FourCC reads the same.
        let legacy = bc5_tests::dds(b"BC4U", 4, 4, 1, &unsigned);
        assert_eq!(dds_image(&legacy, false, true).unwrap().texture_descriptor.format, TextureFormat::Bc4RUnorm);
        for format in [TextureFormat::Bc4RUnorm, TextureFormat::Bc4RSnorm, TextureFormat::R8Unorm, TextureFormat::R8Snorm] {
            assert!(crate::nif_spawn::format_lacks_alpha(format));
        }
        for format in [TextureFormat::Bc7RgbaUnorm, TextureFormat::Bc7RgbaUnormSrgb] {
            assert!(!crate::nif_spawn::format_lacks_alpha(format));
        }
    }

    /// The OPAQUE alpha mode survives every path, the early CPU decode of a DXT texture
    /// off the block grid included.
    #[test]
    fn opaque_alpha_mode_holds_on_every_path() {
        // Alpha 35, a painted mask: an all-but-full alpha holds none whatever the alpha mode
        // (`FULL_MASK_MEAN`).
        let odd_payload: Vec<u8> = (0..4).flat_map(|_| { let mut b = [0u8; 16]; b[0] = 35; b[1] = 35; b }).collect();
        for (flags2, opaque) in [(0, false), (1, false), (OPAQUE, true)] {
            // 6×5 BC3 through DX10: decoded to RGBA8 here.
            let odd = dx10(77, 0, flags2, 6, 5, 1, &odd_payload);
            for usage in ROLES {
                let t = dds_texture(&odd, usage, true, false).unwrap();
                assert!(matches!(t.image.texture_descriptor.format, TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb));
                assert_eq!(t.lacks_alpha, opaque, "{usage:?} miscFlags2 {flags2}");
            }
            // 4×4 BC3 uploaded as blocks, and 1×1 B8G8R8A8 converted to RGBA8.
            let aligned = dx10(78, 0, flags2, 4, 4, 1, &odd_payload[..16]);
            assert_eq!(dds_texture(&aligned, TextureUsage::Normal, true, false).unwrap().lacks_alpha, opaque);
            let bgra = dx10(87, 0, flags2, 1, 1, 1, &[1, 2, 3, 4]);
            let t = dds_texture(&bgra, TextureUsage::Color, true, false).unwrap();
            assert_eq!(t.image.data.as_deref(), Some([3u8, 2, 1, 4].as_slice()));
            assert_eq!(t.lacks_alpha, opaque);
        }
        // DX10 BC1 lacks alpha by its format, as legacy DXT1 does.
        assert!(dds_texture(&dx10(71, 0, 0, 4, 4, 1, &[0; 8]), TextureUsage::Normal, true, false).unwrap().lacks_alpha);
    }

    /// An odd-sized BC1 normal map decoded to RGBA8: through a DX10 header it keeps BC1's
    /// "no alpha mask", as the same file on the block grid has. The legacy DXT1 beside it
    /// keeps main's classification (its alpha read as a mask) on purpose; the difference
    /// is pinned here.
    #[test]
    fn odd_sized_dx10_bc1_normal_keeps_no_mask_unlike_its_legacy_counterpart() {
        // 6×5 = 2×2 blocks of 8 bytes, colour 0 white above colour 1: opaque texels.
        let blocks: Vec<u8> = (0..4).flat_map(|_| [0xFF, 0xFF, 0, 0, 0, 0, 0, 0]).collect();
        let dx10_odd = dds_texture(&dx10(71, 0, 0, 6, 5, 1, &blocks), TextureUsage::Normal, true, false).unwrap();
        let legacy_odd = dds_texture(&bc5_tests::dds(b"DXT1", 6, 5, 1, &blocks), TextureUsage::Normal, true, false).unwrap();
        assert_eq!(dx10_odd.image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(legacy_odd.image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(dx10_odd.image.data, legacy_odd.image.data);
        assert!(dx10_odd.lacks_alpha, "DX10 BC1 carries its source classification through the expansion");
        assert!(!legacy_odd.lacks_alpha, "legacy odd-sized DXT1: unchanged from main");
        // On the block grid both are BC1 blocks without a mask.
        let dx10_even = dds_texture(&dx10(71, 0, 0, 8, 8, 1, &blocks), TextureUsage::Normal, true, false).unwrap();
        let legacy_even = dds_texture(&bc5_tests::dds(b"DXT1", 8, 8, 1, &blocks), TextureUsage::Normal, true, false).unwrap();
        assert!(dx10_even.lacks_alpha && legacy_even.lacks_alpha);
    }

    /// The DX10 codes of the legacy uncompressed layouts (dds.md §6.2: B8G8R8X8 and its sRGB
    /// twin, B5G6R5, B5G5R5A1, B4G4R4A4) load as those layouts do, in every role: the same
    /// texel bytes under the DX10 header and under the legacy masks decode to the same RGBA8
    /// in the role's colour space, and to the values worked out from the DXGI names. The
    /// channels of every texel hold distinct non-zero values (B5G5R5A1 also has a texel with
    /// its alpha bit clear), so two codes or two channels swapped fail. Byte order [documented: MS "DXGI_FORMAT enumeration", Remarks, "Byte
    /// Order (LSB/MSB)"]: whole-byte components lie in name order (B8G8R8X8 is stored B, G,
    /// R, X); in B5G6R5 and B5G5R5A1 the first-named component, blue, is in the least
    /// significant bits, so B5G5R5A1's alpha is the top bit. B4G4R4A4 is the legacy A4R4G4B4
    /// (the mapping cited at fnv-dds `DXGI_FORMATS`): blue in the low nibble, alpha in the
    /// top one. B8G8R8X8's fourth byte reads as opaque; as a 4x4 normal map it then holds no
    /// specular mask by the mean-alpha rule ([`FULL_MASK_MEAN`], levels of 4x4 and up only),
    /// not because the layout has no alpha.
    #[test]
    fn dx10_codes_of_the_legacy_uncompressed_layouts_load_as_those_layouts() {
        let le = |v: u16| v.to_le_bytes().to_vec();
        // Per code: the legacy bits and masks (R, G, B, A) it equals, then two texels as
        // stored and as RGBA8. Widening: 5 bits (c << 3) | (c >> 2), 6 bits (c << 2) | (c >> 4),
        // 4 bits c * 17.
        let bgrx = [(vec![0x30, 0x60, 0x90, 0x00], [0x90, 0x60, 0x30, 255]), (vec![0x0A, 0x0B, 0x0C, 0x7F], [0x0C, 0x0B, 0x0A, 255])];
        let cases = [
            // r 8, g 48, b 28: 0x4000 | 0x0600 | 0x1C = 0x461C -> 66, 195, 231.
            // r 31, g 1, b 16: 0xF800 | 0x0020 | 0x10 = 0xF830 -> 255, 4, 132.
            (85u32, 16u32, [0xF800, 0x07E0, 0x001F, 0], [(le(0x461C), [66, 195, 231, 255]), (le(0xF830), [255, 4, 132, 255])]),
            // r 6, g 17, b 27: 0x1800 | 0x0220 | 0x1B = 0x1A3B -> 49, 140, 222; alpha bit 0, then 1.
            (86, 16, [0x7C00, 0x03E0, 0x001F, 0x8000], [(le(0x1A3B), [49, 140, 222, 0]), (le(0x9A3B), [49, 140, 222, 255])]),
            (88, 32, [0xFF_0000, 0xFF00, 0xFF, 0], bgrx.clone()),
            (93, 32, [0xFF_0000, 0xFF00, 0xFF, 0], bgrx),
            // a 3, r 12, g 5, b 9: 0x3C59 -> 204, 85, 153, 51; a 14, r 2, g 10, b 7: 0xE2A7 -> 34, 170, 119, 238.
            (115, 16, [0x0F00, 0x00F0, 0x000F, 0xF000], [(le(0x3C59), [204, 85, 153, 51]), (le(0xE2A7), [34, 170, 119, 238])]),
        ];
        for (code, bits, masks, texels) in cases {
            // 5x3 with two levels (5x3, 2x1), rows packed tight: 17 texels, the two in turn.
            let payload: Vec<u8> = (0..17).flat_map(|i| texels[i % 2].0.clone()).collect();
            let want: Vec<u8> = (0..17).flat_map(|i| texels[i % 2].1).collect();
            let bytes = dx10(code, 0, 0, 5, 3, 2, &payload);
            let legacy = bc5_tests::rgb_masks(5, 3, 2, bits, masks, &payload);
            for usage in [TextureUsage::Color, TextureUsage::Linear, TextureUsage::Normal, TextureUsage::NormalTwoChannel] {
                for bc in [true, false] {
                    let at = format!("dxgi {code}, {usage:?}, bc {bc}");
                    let t = dds_texture(&bytes, usage, bc, false).unwrap_or_else(|e| panic!("{at}: {e}"));
                    let l = dds_texture(&legacy, usage, bc, false).unwrap_or_else(|e| panic!("{at}, legacy masks: {e}"));
                    let srgb = usage == TextureUsage::Color;
                    assert_eq!(t.image.texture_descriptor.format, if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm }, "{at}");
                    assert_eq!(t.image.data.as_deref(), Some(want.as_slice()), "{at}: the texels as the DXGI name lays them out");
                    assert_eq!(t.image.data, l.image.data, "{at}: as the legacy masks decode the same bytes");
                    assert_eq!((t.image.texture_descriptor.format, t.source, t.lacks_alpha), (l.image.texture_descriptor.format, l.source, l.lacks_alpha), "{at}");
                    assert_eq!(t.srgb_code, code == 93, "{at}: the sRGB hint, reported whatever the role");
                    assert!(!l.srgb_code, "{at}: a legacy header states no colour space");
                }
            }
        }
        // The fourth byte of B8G8R8X8 and of its sRGB twin reads as opaque.
        for code in [88, 93] {
            let bytes = dx10(code, 0, 0, 4, 4, 1, &[0x30, 0x60, 0x90, 0x10].repeat(16));
            let normal = dds_texture(&bytes, TextureUsage::Normal, true, false).unwrap();
            assert!(normal.image.data.as_ref().unwrap().chunks(4).all(|p| p == [0x90, 0x60, 0x30, 255]), "dxgi {code}: the unused byte reads as opaque");
            assert!(normal.lacks_alpha, "dxgi {code}: 4x4, all-but-full alpha, so no specular mask");
        }
    }

    #[test]
    fn dx10_cube_maps_and_unknown_codes_are_refused() {
        assert!(dds_image(&dx10(98, 0x4, 0, 4, 4, 1, &[0; 96]), true, true).unwrap_err().contains("cube"));
        assert!(dds_image(&dx10(95, 0, 0, 4, 4, 1, &[0; 16]), true, true).unwrap_err().contains("dxgi=95"));
        // The alpha readers report no alpha information for BC7 (no CPU decoder).
        let bc7 = dx10(98, 0, 0, 8, 8, 1, &[0; 64]);
        assert!(alpha_shares(&bc7).is_none());
        assert!(alpha_map(&bc7).is_none());
        // A DX10 BC3 is read by both like a legacy DXT5.
        let mut blocks = Vec::new();
        for a in [0u8, 255, 255, 255] {
            let mut b = [0u8; 16]; b[0] = a; b[1] = a;
            blocks.extend_from_slice(&b);
        }
        let bc3 = dx10(77, 0, 0, 8, 8, 1, &blocks);
        assert_eq!(alpha_shares(&bc3).unwrap(), AlphaShares { clear: 0.25, opaque: 0.75, partial: 0.0 });
        assert_eq!(alpha_map(&bc3).unwrap().alpha[0], 0);
    }

    #[test]
    fn roles_of_one_dx10_file_keep_their_own_handles_and_a_refusal_poisons_none() {
        let workers = WorkerTextures::default();
        let images = Assets::<Image>::default().get_handle_provider();
        let bc7 = dx10(99, 0, 0, 4, 4, 1, &[0; 16]);
        let load = |usage| workers.load_once(("textures\\pbr\\a.dds".into(), usage), &images, |_| dds_texture(&bc7, usage, true, false));
        let (color, linear, normal) = (load(TextureUsage::Color).unwrap(), load(TextureUsage::Linear).unwrap(), load(TextureUsage::Normal).unwrap());
        assert_eq!((color.1, linear.1, normal.1), (TextureFormat::Bc7RgbaUnormSrgb, TextureFormat::Bc7RgbaUnorm, TextureFormat::Bc7RgbaUnorm));
        assert!(color.0 != linear.0 && linear.0 != normal.0 && color.0 != normal.0);
        let bc4 = dx10(80, 0, 0, 4, 4, 1, &[0; 8]);
        let load4 = |usage| workers.load_once(("textures\\pbr\\a_p.dds".into(), usage), &images, |_| dds_texture(&bc4, usage, true, false));
        assert!(load4(TextureUsage::Color).is_none());
        let height = load4(TextureUsage::Linear).unwrap();
        assert_eq!(height.1, TextureFormat::Bc4RUnorm);
        assert!(height.2);
    }

    #[test]
    fn load_key_reuses_worker_negative_cache_without_rereading_archive() {
        let owned = bc5_tests::OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let provider = images.get_handle_provider();
        let path = "textures\\old.dds".to_string();
        let key = (path.clone(), TextureUsage::Color);
        // Simulate a worker having already proven `(path, Color)` invalid/missing.
        assert!(cache.workers.load_once(key.clone(), &provider, |_| Err("worker missing".into())).is_none());
        let gen_before = cache.generation;
        // Even though `old.dds` exists in `owned.data`, `load_key` short-circuits via `workers.failed`.
        assert!(cache.load_key(path.clone(), TextureUsage::Color, false, &owned.data, &mut images, None).is_none());
        assert_eq!(cache.generation, gen_before + 1);
        assert_eq!(cache.map.get(&key), Some(&None));
        assert_eq!(cache.failures.len(), 1);
    }

    #[test]
    fn mean_linear_rgb_decodes_rgba_bc1_and_bc3_smallest_mip() {
        // 2x2 -> 1x1 Rgba8UnormSrgb: mip 0 is 4 pixels (16 B), mip 1 is 1 pixel [200, 100, 50, 255].
        let mut rgba = vec![255u8; 16];
        rgba.extend_from_slice(&[200, 100, 50, 255]);
        let img = super::checked_image(2, 2, 2, TextureFormat::Rgba8UnormSrgb, rgba).unwrap();
        let mean = super::mean_linear_rgb(&img).unwrap();
        assert!((mean[0] - super::srgb_to_linear(200.0 / 255.0)).abs() < 1e-4);
        assert!((mean[1] - super::srgb_to_linear(100.0 / 255.0)).abs() < 1e-4);
        assert!((mean[2] - super::srgb_to_linear(50.0 / 255.0).clamp(0.04, 0.92)).abs() < 1e-4);

        // Linear Rgba8Unorm [128, 128, 128, 255] -> ~0.502.
        let lin_img = super::checked_image(1, 1, 1, TextureFormat::Rgba8Unorm, vec![128, 128, 128, 255]).unwrap();
        let lin_mean = super::mean_linear_rgb(&lin_img).unwrap();
        assert!((lin_mean[0] - 128.0 / 255.0).abs() < 1e-4);

        // BC1/DXT1 4x4 single block: pure red c0=0xF800, pure red c1=0xF800 -> red channel dominates.
        let mut bc1_block = [0u8; 8];
        bc1_block[0..2].copy_from_slice(&0xF800u16.to_le_bytes());
        bc1_block[2..4].copy_from_slice(&0xF800u16.to_le_bytes());
        let bc1_img = super::checked_image(4, 4, 1, TextureFormat::Bc1RgbaUnormSrgb, bc1_block.to_vec()).unwrap();
        let bc1_mean = super::mean_linear_rgb(&bc1_img).unwrap();
        assert!(bc1_mean[0] > 0.85 && bc1_mean[1] <= 0.05 && bc1_mean[2] <= 0.05);

        // BC3/DXT5 4x4 single block: color endpoints in bytes 8..12, pure green c0=0x07E0, c1=0x07E0.
        let mut bc3_block = [0u8; 16];
        bc3_block[8..10].copy_from_slice(&0x07E0u16.to_le_bytes());
        bc3_block[10..12].copy_from_slice(&0x07E0u16.to_le_bytes());
        let bc3_img = super::checked_image(4, 4, 1, TextureFormat::Bc3RgbaUnormSrgb, bc3_block.to_vec()).unwrap();
        let bc3_mean = super::mean_linear_rgb(&bc3_img).unwrap();
        assert!(bc3_mean[1] > 0.85 && bc3_mean[0] <= 0.05 && bc3_mean[2] <= 0.05);
    }

    /// A texture warmed on a read-pool thread ([`TextureWarmer`]) is taken by the
    /// main thread's first load under the warmed handle, without opening the file again
    /// (it is gone from disk by then), in the role it was warmed for only; a texture the
    /// cache held when the warmer was made is not decoded again.
    #[test]
    fn a_warmed_texture_is_taken_by_the_main_thread_without_reading_its_file() {
        let owned = bc5_tests::OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let warmer = TextureWarmer::new(owned.data.clone(), Arc::new(TextureSnapshot::new()), cache.workers.clone(), images.get_handle_provider(), true);
        let w = warmer.clone();
        let warmed = bevy::tasks::block_on(crate::read_pool::read_pool().spawn(async move { (w.colour("old.dds"), w.linear("missing.dds")) }));
        assert_eq!(warmed, (true, false), "the colour role decoded; a missing file is remembered, not decoded");
        assert_eq!(cache.workers.entries_len(), 1);
        let warmed_handle = cache.workers.entries.lock().unwrap().get(&("textures\\old.dds".to_string(), TextureUsage::Color)).map(|w| w.handle.clone()).unwrap();
        // The main thread reads nothing from here on: the file is gone.
        std::fs::remove_file(owned.root().join("textures/old.dds")).unwrap();
        let got = cache.get("old.dds", true, &owned.data, &mut images, None).expect("taken from the warmed list");
        assert_eq!(got, warmed_handle);
        assert!(images.contains(&got), "the decoded image went into the store under its reserved handle");
        // Another role of the same file was not warmed: the main thread would read it (and,
        // the file being gone, fails), as before the warm.
        assert!(cache.get("old.dds", false, &owned.data, &mut images, None).is_none());
        // A missing file warmed is a remembered failure the main thread does not look up again.
        assert!(cache.get("missing.dds", false, &owned.data, &mut images, None).is_none());
        // A warmer made once the cache holds the texture finds it in its snapshot.
        let snapshot = Arc::new(cache.snapshot(&images));
        let again = TextureWarmer::new(owned.data.clone(), snapshot, cache.workers.clone(), images.get_handle_provider(), true);
        assert!(again.colour("old.dds"));
        assert_eq!(cache.workers.entries_len(), 1, "no second decode of a held texture");
    }

    /// Terrain alpha heights warmed via [`TextureWarmer::terrain_heights_with`] are
    /// reused by [`TextureCache::alpha_height_with`] without reading disk, and flat-alpha
    /// diffuses remember their negative result without logging a texture failure.
    #[test]
    fn warmed_terrain_alpha_height_reuses_worker_result_without_rereading() {
        let owned = bc5_tests::OwnedData::new();
        // Write a DXT5 with varying alpha (block byte 0 = 0, byte 1 = 255) under landscape\.
        let land_dir = owned.root().join("textures/landscape");
        std::fs::create_dir_all(&land_dir).unwrap();
        let mut varied = [0u8; 16];
        varied[0] = 0;
        varied[1] = 255;
        varied[2] = 0b10_000_001; // mixes endpoints 0 and 255 across texels
        let varied_path = land_dir.join("varied.dds");
        let flat_path = land_dir.join("flat.dds");
        std::fs::write(&varied_path, bc5_tests::dds(b"DXT5", 4, 4, 1, &varied)).unwrap();
        std::fs::write(&flat_path, bc5_tests::dds(b"DXT5", 4, 4, 1, &[255u8; 16])).unwrap();
        let data = GameData::new(Arc::new(fnv_vfs::Vfs::open(owned.root(), &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let warmer = TextureWarmer::new(data.clone(), Arc::new(TextureSnapshot::new()), cache.workers.clone(), images.get_handle_provider(), true);
        warmer.terrain_heights_with(true, "landscape\\varied.dds");
        warmer.terrain_heights_with(true, "landscape\\flat.dds");
        // Delete both files so any main-thread disk read would fail or miss.
        std::fs::remove_file(&varied_path).unwrap();
        std::fs::remove_file(&flat_path).unwrap();
        let _ = std::fs::remove_dir(&land_dir);

        let (h, depth) = cache.alpha_height_with(true, "landscape\\varied.dds", &data, &mut images, None).expect("warmed alpha height reused");
        assert_eq!(depth, ALPHA_HEIGHT_DEPTH);
        assert!(images.contains(&h));
        assert!(cache.alpha_height_with(true, "landscape\\flat.dds", &data, &mut images, None).is_none());
        assert_eq!(cache.failures.len(), 0, "flat alpha is not a texture failure");
    }

    #[test]
    fn preserve_alpha_coverage_mips_fixes_bc3_broken_and_eroded_mips_without_touching_rgb() {
        // 128x128 BC3 (DXT5) atlas with 8 mips containing realistic multi-pixel grass blades
        // (2-6 px wide across organic clusters, ~22% coverage in top half and ~45% in bottom
        // half). Deliberately wipe mips 1..7 alpha blocks to zero (simulating broken
        // binary-thresholded DDS mips like ccon_v15_summer.dds) and stamp recognizable RGB
        // bytes in every block to verify RGB is untouched.
        let (w, h, mips) = (128u32, 128u32, 8u32);
        let mut raw = Vec::new();
        let mut rgb_tags: Vec<(usize, [u8; 8])> = Vec::new();
        let mut mip0_opaque = 0usize;
        let (mut mw, mut mh) = (w, h);
        for m in 0..mips {
            let bw = (mw as usize).div_ceil(4).max(1);
            let bh = (mh as usize).div_ceil(4).max(1);
            for by in 0..bh {
                for bx in 0..bw {
                    let mut alphas = [0u8; 16];
                    if m == 0 {
                        for py in 0..4 {
                            for px in 0..4 {
                                let x = bx * 4 + px;
                                let y = by * 4 + py;
                                // Organic multi-pixel grass blades (3-6 px wide with varied
                                // heights and slant, matching real grass atlas silhouettes).
                                let bx_id = (x + (y / 12)) / 4;
                                let col_h = ((bx_id.wrapping_mul(2654435761) >> 24) % 48) + 8;
                                let tuft_y = y % 64;
                                let blade = (bx_id.wrapping_mul(1103515245).wrapping_add(12345) >> 16) % 7;
                                let opaque = if y < 64 {
                                    tuft_y >= (64 - col_h) && blade < 2
                                } else {
                                    tuft_y >= (60 - col_h.min(56)) && blade < 4
                                };
                                if opaque {
                                    mip0_opaque += 1;
                                }
                                alphas[py * 4 + px] = if opaque { 255 } else { 0 };
                            }
                        }
                    }
                    let ablk = encode_bc3_alpha_block(&alphas);
                    let rgb_blk = [
                        (m as u8).wrapping_add(1),
                        (bx as u8).wrapping_add(17),
                        (by as u8).wrapping_add(31),
                        0x5A,
                        0xA5,
                        0x3C,
                        0xC3,
                        0x99,
                    ];
                    let off = raw.len();
                    raw.extend_from_slice(&ablk);
                    raw.extend_from_slice(&rgb_blk);
                    rgb_tags.push((off + 8, rgb_blk));
                }
            }
            mw = (mw / 2).max(1);
            mh = (mh / 2).max(1);
        }

        let mip0_cov = mip0_opaque as f32 / (w * h) as f32;
        let mut img = checked_image(w, h, mips, TextureFormat::Bc3RgbaUnormSrgb, raw).unwrap();
        let cutoff = 100.0 / 255.0;
        preserve_alpha_coverage_mips(&mut img, cutoff);

        let data = img.data.as_ref().unwrap();
        // 1) Every RGB block across all 7 mips must be byte-for-byte identical.
        for (off, expected) in rgb_tags {
            assert_eq!(&data[off..off + 8], &expected, "BC3 RGB block must stay untouched");
        }
        // 2) Mips 1..5 must recover coverage near mip 0 instead of staying 0%.
        let mut off = 0usize;
        let (mut mw, mut mh) = (w, h);
        for m in 0..mips {
            let bw = (mw as usize).div_ceil(4).max(1);
            let bh = (mh as usize).div_ceil(4).max(1);
            let sz = bw * bh * 16;
            let a = decode_bc3_alpha_plane(&data[off..off + sz], mw, mh);
            let pass = a.iter().filter(|&&v| (v as f32 / 255.0) >= cutoff).count() as f32 / a.len() as f32;
            if m <= 4 {
                assert!(
                    (pass - mip0_cov).abs() < 0.12,
                    "mip {m} ({mw}x{mh}) coverage {pass:.3} drifted too far from mip-0 {mip0_cov:.3}"
                );
            } else {
                assert!(pass > 0.15, "mip {m} ({mw}x{mh}) eroded to {pass:.3}");
            }
            off += sz;
            mw = (mw / 2).max(1);
            mh = (mh / 2).max(1);
        }
    }

    #[test]
    fn preserve_alpha_coverage_mips_works_on_rgba8_and_bc2() {
        // Rgba8: 32x32 with 1-in-8 vertical blades (12.5% coverage); box filter alone drops
        // mip 3 (4x4) to 0.125 (< 0.5 cutoff -> 0% pass). Coverage preservation keeps it alive.
        let (w, h, mips) = (32u32, 32u32, 5u32);
        let mut raw = Vec::new();
        let (mut mw, mut mh) = (w, h);
        for m in 0..mips {
            for _y in 0..mh {
                for x in 0..mw {
                    let a = if m == 0 && x % 8 == 0 { 255 } else { 0 };
                    raw.extend_from_slice(&[40, 90, 30, a]);
                }
            }
            mw = (mw / 2).max(1);
            mh = (mh / 2).max(1);
        }
        let mut img = checked_image(w, h, mips, TextureFormat::Rgba8UnormSrgb, raw).unwrap();
        preserve_alpha_coverage_mips(&mut img, 0.5);
        let data = img.data.as_ref().unwrap();
        // Check mip 3 (4x4) offset: 32*32*4 + 16*16*4 + 8*8*4 = 5376.
        let m3 = &data[5376..5376 + 16 * 4];
        let pass = m3.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128).count();
        assert!(pass >= 1, "Rgba8 mip 3 must retain opaque texels, got {pass}/16");
        // RGB untouched.
        assert!(m3.as_chunks::<4>().0.iter().all(|p| p[0] == 40 && p[1] == 90 && p[2] == 30));

        // BC2 (DXT3): 16x16 with 25% blades; wipe mip 1 & 2 alpha and confirm recovery.
        let mut bc2 = Vec::new();
        let (mut mw, mut mh) = (16u32, 16u32);
        for m in 0..3u32 {
            let bw = (mw as usize).div_ceil(4).max(1);
            let bh = (mh as usize).div_ceil(4).max(1);
            for _ in 0..(bw * bh) {
                let ablk = if m == 0 { [0x0F, 0x00, 0x0F, 0x00, 0x0F, 0x00, 0x0F, 0x00] } else { [0u8; 8] };
                bc2.extend_from_slice(&ablk);
                bc2.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
            }
            mw = (mw / 2).max(1);
            mh = (mh / 2).max(1);
        }
        let mut img2 = checked_image(16, 16, 3, TextureFormat::Bc2RgbaUnormSrgb, bc2).unwrap();
        preserve_alpha_coverage_mips(&mut img2, 0.5);
        let d2 = img2.data.as_ref().unwrap();
        let m1_off = 16 * 16; // mip 0: 4x4 blocks * 16 bytes = 256
        let m1_a = decode_bc2_alpha_plane(&d2[m1_off..m1_off + 64], 8, 8);
        let m1_pass = m1_a.iter().filter(|&&v| v >= 128).count();
        assert!(m1_pass >= 8, "BC2 mip 1 must recover alpha coverage, got {m1_pass}/64");
    }
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

#[inline]
fn rgb565_to_rgb(c: u16) -> [f32; 3] {
    let r = ((c >> 11) & 0x1F) as f32 / 31.0;
    let g = ((c >> 5) & 0x3F) as f32 / 63.0;
    let b = (c & 0x1F) as f32 / 31.0;
    [r, g, b]
}

fn mean_linear_rgb(image: &Image) -> Option<[f32; 3]> {
    if image.texture_descriptor.dimension != TextureDimension::D2
        || image.texture_descriptor.size.depth_or_array_layers != 1
    {
        return None;
    }
    let data = image.data.as_deref()?;
    let w = image.width();
    let h = image.height();
    let mips = image.texture_descriptor.mip_level_count.max(1);
    let format = image.texture_descriptor.format;
    let (bw, bh) = format.block_dimensions();
    let block_bytes = format.block_copy_size(None)? as usize;

    let mut offset = 0usize;
    for m in 0..(mips - 1) {
        let lw = (w >> m).max(1);
        let lh = (h >> m).max(1);
        let level_bytes = (lw.div_ceil(bw) * lh.div_ceil(bh)) as usize * block_bytes;
        offset = offset.checked_add(level_bytes)?;
    }
    let lw = (w >> (mips - 1)).max(1);
    let lh = (h >> (mips - 1)).max(1);
    let expected_last = (lw.div_ceil(bw) * lh.div_ceil(bh)) as usize * block_bytes;
    let slice = data.get(offset..offset.checked_add(expected_last)?)?;

    let is_srgb = matches!(
        format,
        TextureFormat::Rgba8UnormSrgb
            | TextureFormat::Bc1RgbaUnormSrgb
            | TextureFormat::Bc2RgbaUnormSrgb
            | TextureFormat::Bc3RgbaUnormSrgb
    );
    let to_lin = |v: [f32; 3]| -> [f32; 3] {
        if is_srgb {
            [srgb_to_linear(v[0]), srgb_to_linear(v[1]), srgb_to_linear(v[2])]
        } else {
            v
        }
    };

    let mut acc = [0.0f32; 3];
    let mut count = 0u32;
    match format {
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => {
            let total = (lw * lh) as usize;
            let step = (total / 64).max(1);
            for idx in (0..total).step_by(step) {
                let p = &slice[idx * 4..idx * 4 + 4];
                let rgb = to_lin([p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]);
                acc[0] += rgb[0];
                acc[1] += rgb[1];
                acc[2] += rgb[2];
                count += 1;
            }
        }
        TextureFormat::Bc1RgbaUnorm | TextureFormat::Bc1RgbaUnormSrgb => {
            let total = slice.len() / 8;
            let step = (total / 64).max(1);
            for idx in (0..total).step_by(step) {
                let b = &slice[idx * 8..idx * 8 + 8];
                let c0 = to_lin(rgb565_to_rgb(u16::from_le_bytes([b[0], b[1]])));
                let c1 = to_lin(rgb565_to_rgb(u16::from_le_bytes([b[2], b[3]])));
                acc[0] += 0.5 * (c0[0] + c1[0]);
                acc[1] += 0.5 * (c0[1] + c1[1]);
                acc[2] += 0.5 * (c0[2] + c1[2]);
                count += 1;
            }
        }
        TextureFormat::Bc2RgbaUnorm
        | TextureFormat::Bc2RgbaUnormSrgb
        | TextureFormat::Bc3RgbaUnorm
        | TextureFormat::Bc3RgbaUnormSrgb => {
            let total = slice.len() / 16;
            let step = (total / 64).max(1);
            for idx in (0..total).step_by(step) {
                let b = &slice[idx * 16..idx * 16 + 16];
                let c0 = to_lin(rgb565_to_rgb(u16::from_le_bytes([b[8], b[9]])));
                let c1 = to_lin(rgb565_to_rgb(u16::from_le_bytes([b[10], b[11]])));
                acc[0] += 0.5 * (c0[0] + c1[0]);
                acc[1] += 0.5 * (c0[1] + c1[1]);
                acc[2] += 0.5 * (c0[2] + c1[2]);
                count += 1;
            }
        }
        _ => return None,
    }
    if count == 0 {
        return None;
    }
    let inv = 1.0 / count as f32;
    Some([
        (acc[0] * inv).clamp(0.04, 0.92),
        (acc[1] * inv).clamp(0.04, 0.92),
        (acc[2] * inv).clamp(0.04, 0.92),
    ])
}

/// Decode the 8-byte BC3/BC4 alpha block at `blk[0..8]` into 16 row-major texels.
#[inline]
fn decode_bc3_alpha_block(blk: &[u8]) -> [u8; 16] {
    let a0 = blk[0] as u16;
    let a1 = blk[1] as u16;
    let mut pal = [0u8; 8];
    pal[0] = a0 as u8;
    pal[1] = a1 as u8;
    if a0 > a1 {
        for k in 1..=6u16 {
            pal[(k + 1) as usize] = (((7 - k) * a0 + k * a1) / 7) as u8;
        }
    } else {
        for k in 1..=4u16 {
            pal[(k + 1) as usize] = (((5 - k) * a0 + k * a1) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let mut bits: u64 = 0;
    for i in 0..6 {
        bits |= (blk[2 + i] as u64) << (8 * i);
    }
    let mut out = [0u8; 16];
    for (i, dst) in out.iter_mut().enumerate() {
        *dst = pal[((bits >> (3 * i)) & 7) as usize];
    }
    out
}

/// Encode 16 row-major alpha bytes into an 8-byte BC3/BC4 alpha block (8-entry ramp).
#[inline]
fn encode_bc3_alpha_block(vals: &[u8; 16]) -> [u8; 8] {
    let mut a_min = 255u8;
    let mut a_max = 0u8;
    for &v in vals {
        a_min = a_min.min(v);
        a_max = a_max.max(v);
    }
    if a_max == a_min {
        return [a_max, a_min, 0, 0, 0, 0, 0, 0];
    }
    let a0 = a_max as i32;
    let a1 = a_min as i32;
    let pal = [
        a0,
        a1,
        (6 * a0 + a1) / 7,
        (5 * a0 + 2 * a1) / 7,
        (4 * a0 + 3 * a1) / 7,
        (3 * a0 + 4 * a1) / 7,
        (2 * a0 + 5 * a1) / 7,
        (a0 + 6 * a1) / 7,
    ];
    let mut bits: u64 = 0;
    for (i, &v) in vals.iter().enumerate() {
        let vi = v as i32;
        let mut best_idx = 0u64;
        let mut best_err = (vi - pal[0]).abs();
        for (idx, &p) in pal.iter().enumerate().skip(1) {
            let err = (vi - p).abs();
            if err < best_err {
                best_err = err;
                best_idx = idx as u64;
            }
        }
        bits |= best_idx << (3 * i);
    }
    let b = bits.to_le_bytes();
    [a_max, a_min, b[0], b[1], b[2], b[3], b[4], b[5]]
}

fn decode_bc3_alpha_plane(slice: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let bw = wu.div_ceil(4).max(1);
    let bh = hu.div_ceil(4).max(1);
    let mut out = vec![0u8; wu * hu];
    for by in 0..bh {
        for bx in 0..bw {
            let off = (by * bw + bx) * 16;
            if off + 8 > slice.len() {
                break;
            }
            let blk = decode_bc3_alpha_block(&slice[off..off + 8]);
            for py in 0..4 {
                let y = by * 4 + py;
                if y >= hu {
                    break;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= wu {
                        break;
                    }
                    out[y * wu + x] = blk[py * 4 + px];
                }
            }
        }
    }
    out
}

fn encode_bc3_alpha_plane_in_place(slice: &mut [u8], alphas: &[u8], w: u32, h: u32) {
    let (wu, hu) = (w as usize, h as usize);
    let bw = wu.div_ceil(4).max(1);
    let bh = hu.div_ceil(4).max(1);
    for by in 0..bh {
        for bx in 0..bw {
            let off = (by * bw + bx) * 16;
            if off + 8 > slice.len() {
                break;
            }
            let mut vals = [0u8; 16];
            for py in 0..4 {
                let y = (by * 4 + py).min(hu - 1);
                for px in 0..4 {
                    let x = (bx * 4 + px).min(wu - 1);
                    vals[py * 4 + px] = alphas[y * wu + x];
                }
            }
            let enc = encode_bc3_alpha_block(&vals);
            slice[off..off + 8].copy_from_slice(&enc);
        }
    }
}

fn decode_bc2_alpha_plane(slice: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let bw = wu.div_ceil(4).max(1);
    let bh = hu.div_ceil(4).max(1);
    let mut out = vec![0u8; wu * hu];
    for by in 0..bh {
        for bx in 0..bw {
            let off = (by * bw + bx) * 16;
            if off + 8 > slice.len() {
                break;
            }
            let bits = u64::from_le_bytes(slice[off..off + 8].try_into().unwrap());
            for py in 0..4 {
                let y = by * 4 + py;
                if y >= hu {
                    break;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= wu {
                        break;
                    }
                    let nib = ((bits >> (4 * (py * 4 + px))) & 0xF) as u8;
                    out[y * wu + x] = nib * 17;
                }
            }
        }
    }
    out
}

fn encode_bc2_alpha_plane_in_place(slice: &mut [u8], alphas: &[u8], w: u32, h: u32) {
    let (wu, hu) = (w as usize, h as usize);
    let bw = wu.div_ceil(4).max(1);
    let bh = hu.div_ceil(4).max(1);
    for by in 0..bh {
        for bx in 0..bw {
            let off = (by * bw + bx) * 16;
            if off + 8 > slice.len() {
                break;
            }
            let mut bits: u64 = 0;
            for py in 0..4 {
                let y = (by * 4 + py).min(hu - 1);
                for px in 0..4 {
                    let x = (bx * 4 + px).min(wu - 1);
                    let nib = ((alphas[y * wu + x] as u16 + 8) / 17).min(15) as u64;
                    bits |= nib << (4 * (py * 4 + px));
                }
            }
            slice[off..off + 8].copy_from_slice(&bits.to_le_bytes());
        }
    }
}

/// Rebuild alpha of mip levels `1..N` in-place using local Castano alpha-coverage preservation
/// so alpha-tested grass keeps its mip-0 visual density across all distances (both in the
/// prepass and main pass, under DLSS/FSR/TAA 1x and MSAA alike) without increasing VRAM or
/// altering RGB blocks.
pub fn preserve_alpha_coverage_mips(image: &mut Image, alpha_cutoff: f32) {
    if image.texture_descriptor.dimension != TextureDimension::D2
        || image.texture_descriptor.size.depth_or_array_layers != 1
    {
        return;
    }
    let mips = image.texture_descriptor.mip_level_count;
    let (w, h) = (image.texture_descriptor.size.width, image.texture_descriptor.size.height);
    if mips <= 1 || w == 0 || h == 0 {
        return;
    }
    let format = image.texture_descriptor.format;
    #[derive(Clone, Copy)]
    enum AlphaLayout {
        Bc3,
        Bc2,
        Rgba8,
    }
    let layout = match format {
        TextureFormat::Bc3RgbaUnorm | TextureFormat::Bc3RgbaUnormSrgb => AlphaLayout::Bc3,
        TextureFormat::Bc2RgbaUnorm | TextureFormat::Bc2RgbaUnormSrgb => AlphaLayout::Bc2,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => AlphaLayout::Rgba8,
        _ => return,
    };
    let level_bytes = |lw: u32, lh: u32| -> usize {
        match layout {
            AlphaLayout::Bc3 | AlphaLayout::Bc2 => {
                (lw as usize).div_ceil(4).max(1) * (lh as usize).div_ceil(4).max(1) * 16
            }
            AlphaLayout::Rgba8 => (lw as usize) * (lh as usize) * 4,
        }
    };
    let Some(data) = image.data.as_mut() else { return };

    // Verify full mip chain fits in `data` before touching anything.
    let mut offsets = Vec::with_capacity(mips as usize);
    let mut total = 0usize;
    let (mut lw, mut lh) = (w, h);
    for _ in 0..mips {
        let sz = level_bytes(lw, lh);
        offsets.push((total, sz, lw, lh));
        total = total.saturating_add(sz);
        lw = (lw / 2).max(1);
        lh = (lh / 2).max(1);
    }
    if data.len() < total {
        return;
    }

    let cutoff = alpha_cutoff.clamp(0.05, 0.95);
    let mip0_slice = &data[offsets[0].0..offsets[0].0 + offsets[0].1];
    let a0_u8: Vec<u8> = match layout {
        AlphaLayout::Bc3 => decode_bc3_alpha_plane(mip0_slice, w, h),
        AlphaLayout::Bc2 => decode_bc2_alpha_plane(mip0_slice, w, h),
        AlphaLayout::Rgba8 => mip0_slice.as_chunks::<4>().0.iter().map(|p| p[3]).collect(),
    };
    let opaque0 = a0_u8.iter().filter(|&&v| (v as f32 / 255.0) >= cutoff).count();
    if opaque0 == 0 || opaque0 == a0_u8.len() {
        return;
    }

    // Measure mip-0 target coverage on a local region grid (up to 8x8) so mixed atlases with
    // both dense foliage tiles and sparse grass-blade tiles preserve each region accurately.
    let grid_x: usize = if w >= 32 { 8 } else if w >= 16 { 4 } else { 1 };
    let grid_y: usize = if h >= 32 { 8 } else if h >= 16 { 4 } else { 1 };
    let (wu, hu) = (w as usize, h as usize);
    let mut cur: Vec<f32> = a0_u8.iter().map(|&v| v as f32 / 255.0).collect();
    let mut tgt = vec![0.0f32; grid_x * grid_y];
    for ry in 0..grid_y {
        let y0 = ry * hu / grid_y;
        let y1 = ((ry + 1) * hu / grid_y).max(y0 + 1);
        for rx in 0..grid_x {
            let x0 = rx * wu / grid_x;
            let x1 = ((rx + 1) * wu / grid_x).max(x0 + 1);
            let mut hits = 0usize;
            let mut n = 0usize;
            for y in y0..y1 {
                let row = &cur[y * wu + x0..y * wu + x1];
                for &v in row {
                    if v >= cutoff {
                        hits += 1;
                    }
                }
                n += row.len();
            }
            tgt[ry * grid_x + rx] = if n > 0 { hits as f32 / n as f32 } else { 0.0 };
        }
    }

    let (mut prev_w, mut prev_h) = (wu, hu);
    for &(off, sz, mw_u32, mh_u32) in &offsets[1..] {
        let (mw, mh) = (mw_u32 as usize, mh_u32 as usize);
        let mut next = vec![0.0f32; mw * mh];
        for y in 0..mh {
            let sy0 = (y * 2).min(prev_h - 1);
            let sy1 = (y * 2 + 1).min(prev_h - 1);
            for x in 0..mw {
                let sx0 = (x * 2).min(prev_w - 1);
                let sx1 = (x * 2 + 1).min(prev_w - 1);
                let v = 0.25
                    * (cur[sy0 * prev_w + sx0]
                        + cur[sy0 * prev_w + sx1]
                        + cur[sy1 * prev_w + sx0]
                        + cur[sy1 * prev_w + sx1]);
                next[y * mw + x] = v;
            }
        }
        cur = next;
        prev_w = mw;
        prev_h = mh;

        // Keep at least 16x16 texels per coverage region so small mips have smooth
        // alpha histograms instead of coarse 16-texel quantization jumps.
        let mut gx = grid_x;
        while gx > 1 && mw < gx * 16 {
            gx /= 2;
        }
        let mut gy = grid_y;
        while gy > 1 && mh < gy * 16 {
            gy /= 2;
        }

        let mut scaled = vec![0u8; mw * mh];
        for ry in 0..gy {
            let y0 = ry * mh / gy;
            let y1 = ((ry + 1) * mh / gy).max(y0 + 1);
            let ty0 = ry * grid_y / gy;
            let ty1 = ((ry + 1) * grid_y / gy).max(ty0 + 1);
            for rx in 0..gx {
                let x0 = rx * mw / gx;
                let x1 = ((rx + 1) * mw / gx).max(x0 + 1);
                let tx0 = rx * grid_x / gx;
                let tx1 = ((rx + 1) * grid_x / gx).max(tx0 + 1);

                let mut t_sum = 0.0f32;
                let mut t_cnt = 0usize;
                for ty in ty0..ty1 {
                    for tx in tx0..tx1 {
                        t_sum += tgt[ty * grid_x + tx];
                        t_cnt += 1;
                    }
                }
                let t_cov = if t_cnt > 0 { t_sum / t_cnt as f32 } else { 0.0 };

                let mut sub_max = 0.0f32;
                let mut n_sub = 0usize;
                for y in y0..y1 {
                    for &v in &cur[y * mw + x0..y * mw + x1] {
                        sub_max = sub_max.max(v);
                        n_sub += 1;
                    }
                }

                let cutoff_u8 = (cutoff * 255.0).ceil().clamp(1.0, 255.0) as u8;
                let scale = if t_cov <= 1e-4 || sub_max <= 1e-4 || n_sub == 0 {
                    1.0f32
                } else {
                    let mut lo = 0.5f32;
                    let mut hi = 16.0f32;
                    let mut best_scale = 1.0f32;
                    let mut best_err = f32::MAX;
                    let eval = |s: f32| -> (usize, f32) {
                        let mut hits = 0usize;
                        for y in y0..y1 {
                            for &v in &cur[y * mw + x0..y * mw + x1] {
                                let q = ((v * s).clamp(0.0, 1.0) * 255.0).round() as u8;
                                if q >= cutoff_u8 {
                                    hits += 1;
                                }
                            }
                        }
                        (hits, hits as f32 / n_sub as f32)
                    };
                    for _ in 0..14 {
                        let mid = 0.5 * (lo + hi);
                        let (hits, cov) = eval(mid);
                        let err = (cov - t_cov).abs();
                        if hits > 0 && err < best_err {
                            best_err = err;
                            best_scale = mid;
                        }
                        if cov < t_cov {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    // If the region is completely uniform and binary search sat on the exact
                    // threshold cliff, ensure `hi` keeps non-zero coverage rather than snapping to 0.
                    if best_err == f32::MAX {
                        hi
                    } else {
                        best_scale
                    }
                };

                for y in y0..y1 {
                    for x in x0..x1 {
                        let v = (cur[y * mw + x] * scale).clamp(0.0, 1.0);
                        scaled[y * mw + x] = (v * 255.0).round() as u8;
                    }
                }
            }
        }

        let dst = &mut data[off..off + sz];
        match layout {
            AlphaLayout::Bc3 => encode_bc3_alpha_plane_in_place(dst, &scaled, mw_u32, mh_u32),
            AlphaLayout::Bc2 => encode_bc2_alpha_plane_in_place(dst, &scaled, mw_u32, mh_u32),
            AlphaLayout::Rgba8 => {
                for (i, &a) in scaled.iter().enumerate() {
                    dst[i * 4 + 3] = a;
                }
            }
        }
    }
}

#[cfg(test)]
mod mip_skip_tests {
    use super::bc5_tests::dds;
    use super::dx10_tests::dx10;
    use super::*;

    /// A DXT1 file of `side` x `side` with a full chain, each level's bytes its own index + 1.
    fn dxt1_chain(side: u32) -> (Vec<u8>, Vec<Vec<u8>>) {
        let count = 32 - side.leading_zeros();
        let levels: Vec<Vec<u8>> = (0..count)
            .map(|m| {
                let blocks = ((side >> m).max(1)).div_ceil(4) as usize;
                vec![m as u8 + 1; blocks * blocks * 8]
            })
            .collect();
        (dds(b"DXT1", side, side, count, &levels.concat()), levels)
    }

    fn load(bytes: &[u8], top_only: bool, skip: u8) -> Image {
        dds_image_unguarded(bytes, TextureUsage::Color, true, top_only, skip).unwrap().image
    }

    /// The levels of a block file of `w` x `h` (`block`: bytes per 4 x 4 block) with a full
    /// chain, each level's bytes its own index + 1.
    fn block_chain(w: u32, h: u32, block: usize) -> Vec<Vec<u8>> {
        let count = 32 - w.max(h).leading_zeros();
        (0..count)
            .map(|m| {
                let blocks = ((w >> m).max(1)).div_ceil(4) as usize * ((h >> m).max(1)).div_ceil(4) as usize;
                vec![m as u8 + 1; blocks * block]
            })
            .collect()
    }

    #[test]
    fn levels_left_out_keep_three_levels_and_sixty_four_texels() {
        assert_eq!(skip_levels(1024, 1024, 11, 0, false), 0);
        assert_eq!(skip_levels(1024, 1024, 11, 1, false), 1);
        assert_eq!(skip_levels(1024, 1024, 11, 2, false), 2);
        assert_eq!(skip_levels(1024, 1024, 11, 9, false), 2, "never more than a quarter");
        assert_eq!(skip_levels(128, 128, 8, 2, false), 1, "64 is the smallest new side");
        assert_eq!(skip_levels(64, 64, 7, 2, false), 0);
        assert_eq!(skip_levels(1024, 16, 11, 2, false), 2, "the longer side counts");
        assert_eq!(skip_levels(1024, 1024, 4, 2, false), 1, "three levels stay");
        assert_eq!(skip_levels(1024, 1024, 3, 2, false), 0);
        assert_eq!(skip_levels(1024, 1024, 1, 1, false), 0);
    }

    #[test]
    fn levels_left_out_of_a_block_file_stay_on_the_block_grid() {
        assert_eq!(skip_levels(1024, 1024, 11, 2, true), 2);
        assert_eq!(skip_levels(500, 500, 9, 1, true), 0, "250 is off the grid");
        assert_eq!(skip_levels(500, 500, 9, 1, false), 1, "a file decoded anyway may leave it out");
        assert_eq!(skip_levels(296, 296, 9, 2, true), 1, "148 is on the grid, 74 is not");
        assert_eq!(skip_levels(1024, 4, 11, 1, true), 0, "a strip's 2 texels are under a block");
        assert_eq!(skip_levels(1024, 16, 11, 2, true), 2, "1024 x 16 becomes 256 x 4");
    }

    #[test]
    fn a_block_file_whose_lower_level_is_off_the_grid_keeps_its_blocks() {
        // 500 x 500 at Half: 250 is not a multiple of 4, so the file goes up whole as blocks,
        // not decoded to RGBA (more memory than the full-size blocks).
        let levels = block_chain(500, 500, 8);
        let img = load(&dds(b"DXT1", 500, 500, levels.len() as u32, &levels.concat()), false, 1);
        assert_eq!((img.width(), img.height(), img.texture_descriptor.mip_level_count), (500, 500, levels.len() as u32));
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(img.data.as_deref(), Some(levels.concat().as_slice()));
        // 296 x 296 at Quarter: one level left out (148), not two (74).
        let levels = block_chain(296, 296, 8);
        let img = load(&dds(b"DXT1", 296, 296, levels.len() as u32, &levels.concat()), false, 2);
        assert_eq!((img.width(), img.texture_descriptor.mip_level_count), (148, levels.len() as u32 - 1));
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(img.data.as_deref(), Some(levels[1..].concat().as_slice()));
        // A 1024 x 4 strip at Half: its 512 x 2 level is under a block, so nothing is left out.
        let levels = block_chain(1024, 4, 8);
        let img = load(&dds(b"DXT1", 1024, 4, levels.len() as u32, &levels.concat()), false, 1);
        assert_eq!((img.width(), img.height(), img.texture_descriptor.format), (1024, 4, TextureFormat::Bc1RgbaUnormSrgb));
        assert_eq!(img.texture_descriptor.mip_level_count, levels.len() as u32);
    }

    #[test]
    fn a_bc7_file_left_smaller_stays_on_the_grid() {
        // BC7 has no CPU path: a level off the grid would not go up at all.
        let levels = block_chain(500, 500, 16);
        let img = load(&dx10(98, 0, 0, 500, 500, levels.len() as u32, &levels.concat()), false, 1);
        assert_eq!((img.width(), img.texture_descriptor.mip_level_count), (500, levels.len() as u32));
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc7RgbaUnormSrgb);
        let levels = block_chain(296, 296, 16);
        let img = load(&dx10(98, 0, 0, 296, 296, levels.len() as u32, &levels.concat()), false, 2);
        assert_eq!((img.width(), img.texture_descriptor.mip_level_count), (148, levels.len() as u32 - 1));
        assert_eq!(img.data.as_deref(), Some(levels[1..].concat().as_slice()));
    }

    #[test]
    fn the_file_size_is_the_files_own_after_levels_are_left_out() {
        // What an authored `_p` is judged by (`crate::authored::note_source`).
        let (bytes, _) = dxt1_chain(256);
        let t = dds_image_unguarded(&bytes, TextureUsage::Linear, true, false, 2).unwrap();
        assert_eq!((t.image.width(), t.file_size), (64, (256, 256)));
    }

    #[test]
    fn menu_pictures_keep_their_full_size() {
        assert!(keeps_full_size("textures\\interface\\main\\main_title.dds"));
        assert!(keeps_full_size("textures\\interface\\loading\\loading_a01.dds"));
        assert!(keeps_full_size("textures\\dlc04\\interface\\loading\\loading_a01.dds"));
        assert!(!keeps_full_size("textures\\architecture\\walls\\wall01.dds"));
        assert!(!keeps_full_size("textures\\landscape\\lod\\a.dds"));
    }

    #[test]
    fn half_size_uploads_the_files_lower_levels_unchanged() {
        let (bytes, levels) = dxt1_chain(256);
        let img = load(&bytes, false, 1);
        assert_eq!((img.width(), img.height()), (128, 128));
        assert_eq!(img.texture_descriptor.mip_level_count, levels.len() as u32 - 1);
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(img.data.as_deref(), Some(levels[1..].concat().as_slice()));
        let quarter = load(&bytes, false, 2);
        assert_eq!((quarter.width(), quarter.texture_descriptor.mip_level_count), (64, levels.len() as u32 - 2));
        assert_eq!(quarter.data.as_deref(), Some(levels[2..].concat().as_slice()));
    }

    #[test]
    fn full_size_is_the_whole_file() {
        let (bytes, levels) = dxt1_chain(256);
        let img = load(&bytes, false, 0);
        assert_eq!((img.width(), img.texture_descriptor.mip_level_count), (256, levels.len() as u32));
        assert_eq!(img.data.as_deref(), Some(levels.concat().as_slice()));
    }

    #[test]
    fn a_small_texture_and_a_top_only_sheet_leave_nothing_out() {
        let (small, levels) = dxt1_chain(64);
        let img = load(&small, false, 2);
        assert_eq!((img.width(), img.texture_descriptor.mip_level_count), (64, levels.len() as u32));
        let (sheet, levels) = dxt1_chain(256);
        let top = load(&sheet, true, 2);
        assert_eq!((top.width(), top.texture_descriptor.mip_level_count), (256, 1));
        assert_eq!(top.data.as_deref(), Some(levels[0].as_slice()));
    }

    #[test]
    fn levels_decoded_on_the_cpu_are_the_lower_ones_too() {
        let (bytes, levels) = dxt1_chain(256);
        let img = dds_image_unguarded(&bytes, TextureUsage::Color, false, false, 1).unwrap().image;
        assert_eq!((img.width(), img.texture_descriptor.mip_level_count), (128, levels.len() as u32 - 1));
        assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
        let texels: usize = (1..levels.len()).map(|m| ((256usize >> m).max(1)).pow(2)).sum();
        assert_eq!(img.data.as_ref().map(Vec::len), Some(texels * 4));
    }
}
/// Reading only the levels the Texture size setting keeps ([`read_kept_levels`],
/// [`load_file`]) gives the image the whole file gives, and falls back to the whole read when
/// it cannot be used.
#[cfg(test)]
mod kept_level_tests {
    use super::bc5_tests::dds;
    use super::*;

    /// A folder of loose texture files made here, mounted as the only source.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("nvf-kept-levels-{name}-{}-{stamp}", std::process::id()));
            std::fs::create_dir_all(dir.join("textures")).unwrap();
            Folder(dir)
        }

        fn write(&self, name: &str, bytes: &[u8]) {
            std::fs::write(self.0.join("textures").join(name), bytes).unwrap();
        }

        fn data(&self) -> GameData {
            GameData::new(Arc::new(fnv_vfs::Vfs::open(&self.0, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `n` bytes that differ from level to level and block to block, so a level read from the
    /// wrong place shows.
    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 131 + i / 251) as u8).collect()
    }

    /// A legacy block-compressed file of `w` x `h` with a full chain.
    fn blocks(tag: &[u8; 4], w: u32, h: u32, block: usize) -> Vec<u8> {
        let count = 32 - w.max(h).leading_zeros();
        let total: usize = (0..count).map(|m| ((w >> m).max(1).div_ceil(4) * (h >> m).max(1).div_ceil(4)) as usize * block).sum();
        dds(tag, w, h, count, &pattern(total))
    }

    /// An A8R8G8B8 file of `side` x `side` with a full chain.
    fn argb(side: u32) -> Vec<u8> {
        let count = 32 - side.leading_zeros();
        let total: usize = (0..count).map(|m| ((side >> m).max(1) as usize).pow(2) * 4).sum();
        let mut out = dds(&[0; 4], side, side, count, &pattern(total));
        for (at, v) in [(80, 0x41u32), (88, 32), (92, 0x00FF_0000), (96, 0xFF00), (100, 0xFF), (104, 0xFF00_0000)] {
            out[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// A DX10 BC7 file of `side` x `side` with a full chain (pixel data at 148).
    fn bc7(side: u32) -> Vec<u8> {
        let count = 32 - side.leading_zeros();
        let total: usize = (0..count).map(|m| ((side >> m).max(1).div_ceil(4) as usize).pow(2) * 16).sum();
        let mut out = dds(b"DX10", side, side, count, &[]);
        for v in [98u32, 3, 0, 1, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend(pattern(total));
        out
    }

    /// The same image, size, format, levels and classification.
    fn same(part: &DecodedTexture, whole: &DecodedTexture, what: &str) {
        let (p, w) = (&part.image, &whole.image);
        assert_eq!(p.texture_descriptor.size, w.texture_descriptor.size, "{what}");
        assert_eq!(p.texture_descriptor.format, w.texture_descriptor.format, "{what}");
        assert_eq!(p.texture_descriptor.mip_level_count, w.texture_descriptor.mip_level_count, "{what}");
        assert!(p.data == w.data, "{what}: the image bytes differ");
        assert_eq!(
            (part.lacks_alpha, part.srgb_code, part.source, part.file_levels, part.top_level),
            (whole.lacks_alpha, whole.srgb_code, whole.source, whole.file_levels, whole.top_level),
            "{what}"
        );
    }

    /// Half and Quarter read in part give the whole file's image for BC1, BC3, BC5, BC7 and
    /// A8R8G8B8, in every role they load in, with and without BC support; a thin normal map
    /// whose alpha is measured on a level above those kept reads that level too.
    #[test]
    fn levels_read_in_part_give_the_whole_files_image() {
        let dir = Folder::new("same");
        let files: [(&str, Vec<u8>, &[TextureUsage]); 6] = [
            ("dxt1.dds", blocks(b"DXT1", 256, 256, 8), &[TextureUsage::Color, TextureUsage::Linear]),
            ("dxt5.dds", blocks(b"DXT5", 256, 128, 16), &[TextureUsage::Color, TextureUsage::Normal]),
            ("thin_n.dds", blocks(b"DXT5", 1024, 8, 16), &[TextureUsage::Normal]),
            ("ati2_n.dds", blocks(b"ATI2", 256, 256, 16), &[TextureUsage::Normal, TextureUsage::NormalTwoChannel, TextureUsage::Linear]),
            ("argb.dds", argb(128), &[TextureUsage::Color, TextureUsage::Linear]),
            ("bc7.dds", bc7(256), &[TextureUsage::Color]),
        ];
        for (name, bytes, _) in &files {
            dir.write(name, bytes);
        }
        let data = dir.data();
        for (name, bytes, usages) in &files {
            let path = format!("textures\\{name}");
            for &usage in *usages {
                for bc in [true, false] {
                    if *name == "bc7.dds" && !bc {
                        continue;
                    }
                    for skip in [1u8, 2] {
                        let what = format!("{name} {usage:?} bc {bc} skip {skip}");
                        let whole = dds_image_unguarded(bytes, usage, bc, false, skip).unwrap();
                        assert!(whole.top_level > 0, "{what}: the setting leaves a level out");
                        let part = read_kept_levels(&data, &path, usage, bc, skip).unwrap_or_else(|| panic!("{what}: read whole"));
                        same(&part, &whole, &what);
                        let loaded = load_file(&data, &path, false, usage, bc, None, skip).unwrap();
                        same(&loaded, &whole, &what);
                        let residency = Residency {
                            path: path.clone(),
                            source: Some(fnv_vfs::SourceKind::Loose),
                            file_levels: whole.file_levels,
                            top_level: whole.top_level,
                            floor: u32::from(skip),
                            streamed: false,
                        };
                        assert_eq!(loaded.residency, Some(residency), "{what}");
                    }
                }
            }
        }
    }

    /// A file the read in part cannot use is read whole, and gives what the whole read gives:
    /// a chain cut short, a header that is not a DDS header, a file shorter than the headers
    /// fetched, and a texture too small to leave a level out; at Full nothing is read in part.
    #[test]
    fn a_read_in_part_that_cannot_be_used_falls_back_to_the_whole_read() {
        let dir = Folder::new("fallback");
        let good = blocks(b"DXT1", 256, 256, 8);
        let cut = good[..good.len() - 100].to_vec();
        let mut magic = good.clone();
        magic[..4].copy_from_slice(b"XDS ");
        let tiny = blocks(b"DXT1", 2, 2, 8);
        assert!(tiny.len() < fnv_dds::HEADER_FETCH_LEN);
        let small = blocks(b"DXT1", 32, 32, 8);
        let files = [("good.dds", &good), ("cut.dds", &cut), ("magic.dds", &magic), ("tiny.dds", &tiny), ("small.dds", &small)];
        for (name, bytes) in files {
            dir.write(name, bytes);
        }
        let data = dir.data();
        for (name, bytes) in files {
            let path = format!("textures\\{name}");
            let whole = dds_image_unguarded(bytes, TextureUsage::Color, true, false, 1);
            if name != "good.dds" {
                assert!(read_kept_levels(&data, &path, TextureUsage::Color, true, 1).is_none(), "{name}");
            }
            match (load_file(&data, &path, false, TextureUsage::Color, true, None, 1), whole) {
                (Ok(loaded), Ok(whole)) => same(&loaded, &whole, name),
                (Err(loaded), Err(whole)) => assert_eq!(loaded, whole, "{name}"),
                (loaded, whole) => panic!("{name}: {:?} where the whole read gives {:?}", loaded.err(), whole.err()),
            }
        }
        // Full: the whole file, with the file's own top level recorded.
        let full = load_file(&data, "textures\\good.dds", false, TextureUsage::Color, true, None, 0).unwrap();
        same(&full, &dds_image_unguarded(&good, TextureUsage::Color, true, false, 0).unwrap(), "full");
        assert_eq!(full.residency.map(|r| (r.top_level, r.floor, r.file_levels)), Some((0, 0, 9)));
        // A missing file is reported as before.
        assert_eq!(load_file(&data, "textures\\none.dds", false, TextureUsage::Color, true, None, 1).err().as_deref(), Some("not in any archive"));
    }

    /// The cache records each flat texture's residency, read in part or whole, and none for a
    /// cube map.
    #[test]
    fn the_cache_records_each_textures_residency() {
        let dir = Folder::new("cache");
        dir.write("wall.dds", &blocks(b"DXT1", 256, 256, 8));
        let data = dir.data();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        assert!(cache.get("wall.dds", true, &data, &mut images, None).is_some());
        let r = cache.residency("textures\\wall.dds", TextureUsage::Color).expect("recorded").clone();
        assert_eq!((r.path.as_str(), r.source, r.file_levels), ("textures\\wall.dds", Some(fnv_vfs::SourceKind::Loose), 9));
        // The run's setting (Full unless something set it).
        let skip = mip_skip();
        assert_eq!((r.top_level, r.floor), (skip_levels(256, 256, 9, skip, true) as u32, u32::from(skip)));
        assert!(cache.residency("textures\\wall.dds", TextureUsage::Linear).is_none(), "not loaded in that role");
    }

    /// Wait for the pending reloads to be read and put in; their outcomes.
    fn reloaded(cache: &mut TextureCache, images: &mut Assets<Image>) -> Vec<TextureReloaded> {
        let start = std::time::Instant::now();
        while cache.reloading() {
            cache.finish_reloads(images);
            assert!(start.elapsed() < std::time::Duration::from_secs(60), "the reloads were read");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        cache.take_reloaded()
    }

    fn formats(bc: bool) -> CompressedImageFormatSupport {
        CompressedImageFormatSupport(if bc { CompressedImageFormats::BC } else { CompressedImageFormats::empty() })
    }

    /// The image a reload puts in is the one a fresh load at that level gives, for BC1, BC3,
    /// BC5 (both normal roles), BC7 and A8R8G8B8, with and without BC support, down a level and
    /// back; the handle, its GPU label and its sampler stay, and the record follows.
    #[test]
    fn a_reload_gives_the_image_a_fresh_load_at_that_level_gives() {
        let dir = Folder::new("reload");
        let files: [(&str, Vec<u8>, &[TextureUsage]); 5] = [
            ("dxt1.dds", blocks(b"DXT1", 256, 256, 8), &[TextureUsage::Color]),
            ("dxt5.dds", blocks(b"DXT5", 256, 128, 16), &[TextureUsage::Color]),
            ("ati2_n.dds", blocks(b"ATI2", 256, 256, 16), &[TextureUsage::Normal, TextureUsage::NormalTwoChannel]),
            ("argb.dds", argb(128), &[TextureUsage::Linear]),
            ("bc7.dds", bc7(256), &[TextureUsage::Color]),
        ];
        for (name, bytes, _) in &files {
            dir.write(name, bytes);
        }
        let data = dir.data();
        for (name, bytes, usages) in &files {
            let path = fnv_vfs::normalize(&format!("textures\\{name}"));
            for &usage in *usages {
                for bc in [true, false] {
                    if *name == "bc7.dds" && !bc {
                        continue;
                    }
                    let what = format!("{name} {usage:?} bc {bc}");
                    let (mut cache, mut images) = (TextureCache::default(), Assets::<Image>::default());
                    let support = formats(bc);
                    let (handle, _) = cache.exact(&path, usage, &data, &mut images, Some(&support)).unwrap_or_else(|| panic!("{what}: loaded"));
                    let first = cache.residency(&path, usage).cloned().unwrap_or_else(|| panic!("{what}: a record"));
                    assert_eq!((first.top_level, first.floor), (0, 0), "{what}: the tests' setting is Full");
                    let label = images.get(&handle).unwrap().texture_descriptor.label;
                    let sampler = images.get(&handle).unwrap().sampler.clone();
                    for level in [1, 0] {
                        assert_eq!(cache.reload_at(&path, usage, level, &data, &images, Some(&support)), Ok(handle.id()), "{what} level {level}");
                        let done = reloaded(&mut cache, &mut images);
                        assert_eq!(done.len(), 1, "{what} level {level}");
                        assert!(done[0].result.is_ok(), "{what} level {level}: {:?}", done[0].result);
                        let fresh = dds_image_levels(bytes, usage, bc, false, LevelsOut::Exact(level)).unwrap().image;
                        let image = images.get(&handle).unwrap();
                        assert_eq!(image.texture_descriptor.size, fresh.texture_descriptor.size, "{what} level {level}");
                        assert_eq!(image.texture_descriptor.format, fresh.texture_descriptor.format, "{what} level {level}");
                        assert_eq!(image.texture_descriptor.mip_level_count, fresh.texture_descriptor.mip_level_count, "{what} level {level}");
                        assert!(image.data == fresh.data, "{what} level {level}: the image bytes differ");
                        assert_eq!(image.texture_descriptor.label, label, "{what} level {level}");
                        // The addressing is the old image's; the anisotropy is whatever the filtering
                        // setting is now (`filtering::publish`), which other tests change.
                        let addressing = |s: &ImageSampler| match s {
                            ImageSampler::Descriptor(d) => format!("{:?} {:?} {:?}", d.address_mode_u, d.address_mode_v, d.address_mode_w),
                            ImageSampler::Default => "default".to_string(),
                        };
                        assert_eq!(addressing(&image.sampler), addressing(&sampler), "{what} level {level}");
                        let r = cache.residency(&path, usage).unwrap();
                        assert_eq!((r.top_level, r.floor, r.file_levels), (level, 0, first.file_levels), "{what} level {level}");
                    }
                    // The way down and back asked the render world to watch the image twice.
                    let watched = cache.view_swaps.take_asks();
                    assert_eq!(watched, vec![view_swap::Ask::Watch(handle.id()); 2], "{what}");
                }
            }
        }
    }

    /// After a reload the record holds the new level and the GPU ledger the new size; the
    /// outcome says the bytes before and after.
    #[test]
    fn a_reload_moves_the_record_and_the_ledger() {
        use crate::release::{image_bytes, GpuLedger};
        let dir = Folder::new("reload-ledger");
        dir.write("wall.dds", &blocks(b"DXT1", 256, 256, 8));
        let data = dir.data();
        let (mut cache, mut images) = (TextureCache::default(), Assets::<Image>::default());
        let handle = cache.get("wall.dds", true, &data, &mut images, None).unwrap();
        let mut ledger = GpuLedger::default();
        ledger.count_textures(cache.handles(), &cache.worker_copies(), &images);
        let before = ledger.texture_bytes();
        assert_eq!(before, image_bytes(images.get(&handle).unwrap()));
        assert_eq!(ledger.textures_in_use, before, "the test holds the handle");

        let path = "textures\\wall.dds";
        cache.reload_at(path, TextureUsage::Color, 2, &data, &images, None).unwrap();
        assert!(cache.reload_at(path, TextureUsage::Color, 1, &data, &images, None).is_err(), "one reload at a time");
        let done = reloaded(&mut cache, &mut images);
        let after = image_bytes(images.get(&handle).unwrap());
        assert_eq!(done[0].result, Ok((before, after)));
        assert_eq!((done[0].path.as_str(), done[0].usage, done[0].level, done[0].id), (path, TextureUsage::Color, 2, handle.id()));
        // Two levels down: about a sixteenth.
        assert!(after * 15 < before && after * 17 > before, "{before} -> {after}");
        ledger.count_textures(cache.handles(), &cache.worker_copies(), &images);
        assert_eq!(ledger.texture_bytes(), after);
        let r = cache.residency(path, TextureUsage::Color).unwrap();
        assert_eq!((r.top_level, r.floor), (2, 0));
        assert_eq!((images.get(&handle).unwrap().width(), cache.len()), (64, 1));
    }

    /// A reload refused, or one that fails, leaves the texture, its image and its record as
    /// they were, and stops the render world's watch of it.
    #[test]
    fn a_refused_or_failed_reload_leaves_the_texture_as_it_was() {
        let dir = Folder::new("reload-fail");
        dir.write("wall.dds", &blocks(b"DXT1", 256, 256, 8));
        dir.write("grass.dds", &blocks(b"DXT1", 256, 256, 8));
        let data = dir.data();
        let (mut cache, mut images) = (TextureCache::default(), Assets::<Image>::default());
        let wall = cache.get("wall.dds", true, &data, &mut images, None).unwrap();
        let (path, usage) = ("textures\\wall.dds", TextureUsage::Color);
        let record = cache.residency(path, usage).cloned().unwrap();
        let image = images.get(&wall).unwrap().clone();
        let same = |cache: &TextureCache, images: &Assets<Image>, what: &str| {
            let now = images.get(&wall).unwrap();
            assert!(now.data == image.data && now.texture_descriptor == image.texture_descriptor, "{what}: the image changed");
            assert_eq!(cache.residency(path, usage), Some(&record), "{what}: the record changed");
        };

        // Refused: its own level, past the three levels kept (9 in the file: 6 at most), not
        // held, and a texture with a clamped copy.
        assert!(cache.reload_at(path, usage, 0, &data, &images, None).is_err());
        assert!(cache.reload_at(path, usage, 7, &data, &images, None).is_err());
        assert!(cache.reload_at(path, TextureUsage::Linear, 1, &data, &images, None).is_err());
        let _grass = cache.get_clamped("grass.dds", true, &data, &mut images, None).unwrap();
        let _grass_plain = cache.get("grass.dds", true, &data, &mut images, None).unwrap();
        assert!(cache.reload_at("textures\\grass.dds", usage, 1, &data, &images, None).is_err());
        assert!(!cache.reloading());
        assert!(cache.view_swaps.take_asks().is_empty(), "nothing watched");
        assert_eq!(cache.reload_candidates(&images).iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), vec![path]);
        same(&cache, &images, "refused");

        // Failed: the file is gone by the time it is read.
        std::fs::remove_file(dir.0.join("textures").join("wall.dds")).unwrap();
        cache.reload_at(path, usage, 1, &data, &images, None).unwrap();
        let done = reloaded(&mut cache, &mut images);
        assert!(done[0].result.is_err(), "{:?}", done[0].result);
        same(&cache, &images, "failed");
        assert_eq!(cache.view_swaps.take_asks(), vec![view_swap::Ask::Watch(wall.id()), view_swap::Ask::Unwatch(wall.id())]);
    }
}
