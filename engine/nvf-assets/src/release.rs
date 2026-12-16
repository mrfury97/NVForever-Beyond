//! Letting go of prepared models, actor parts and textures nothing uses any more.
//!
//! The caches ([`ModelCache`], [`ActorParts`], [`TextureCache`]) hold strong handles to
//! every mesh, material and image they ever made, so without this the GPU assets of every
//! cell ever visited stay alive after the cell unloads [observed: the stress tour
//! (docs/design/stress-tests.md), meshes 816 → 4,726 and images 618 → 2,962 at the same
//! place a lap later, cells and entities back to their start].
//!
//! Every [`SWEEP_SECS`] an entry is *unused* when nothing outside the cache holds it: its
//! `Arc` has no other owner and no handle in it has a strong holder besides the cache's own
//! copies (spawned entities hold clones in `Mesh3d` / `MeshMaterial3d`, rigs and other
//! caches hold the `Arc`). An unused entry stays for [`KEEP_UNUSED_SECS`] (a quick return
//! through a door, a reload or the cell buffer's next cell finds it still prepared), and at
//! most [`KEEP_UNUSED_MAX`] unused entries of each cache stay, the longest unused going
//! first; both are the [`KeepLimits`] resource, which the game scales from the machine's
//! RAM and GPU memory budget. Dropping the cache's handles lets Bevy free the assets; asking again prepares the
//! file again. Remembered failures (`None`) are kept: they hold nothing.
//!
//! **A travel trim** ([`TravelTrim`], #5439): when the game asks for one (nvforever
//! `world::travel`, only when the load's peak would come near the GPU budget,
//! `memory_budget::at_travel`),
//! the next sweep runs at once and drops every unused entry whatever its age (the keep
//! limits [`TRIM`] for that sweep alone; the [`KeepLimits`] resource is not touched), and
//! the sweep of the frame after drops the textures that the models dropped let go of. One
//! log line says what went and the texture cache's bytes before and after ([`GpuLedger`]).
//! Entries in use are kept, as in every sweep. The texture cache's worker list lets go of
//! its entries already in the store, and the game's material copies (terrain, emittance,
//! texture swaps) sweep on the trim's frames whatever their timer
//! ([`TravelTrim::sweep_due`]). Copies the caches keep for the worker threads are their
//! own, never a holder: the worker list's ([`TextureCache::worker_copies`]) and the
//! snapshot a running task keeps (weak, `texture::TextureSnapshot`).
//!
//! **A byte bound on unused textures** ([`TextureByteBound`]): the entry count says nothing
//! of bytes (2,048 unused textures may be a few MB or a few GB), so when the game sets one
//! (nvforever `memory_budget.rs`, from the GPU budget) each sweep, after its regular drops,
//! lets the longest unused textures go while the unused ones hold more than the bound,
//! never one unused for less than [`BYTE_BOUND_MIN_AGE_SECS`]. Off by default. What it let
//! go is counted on the [`GpuLedger`] (`bound_released`, `bound_released_bytes`), which
//! its log text and the stress samples carry.

use crate::actor::ActorParts;
use crate::model::ModelCache;
use crate::texture::TextureCache;
use bevy::prelude::*;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// Seconds between sweeps.
pub const SWEEP_SECS: f32 = 2.0;
/// Seconds an unused entry stays cached [our choice: five minutes, so turning back
/// towards cells left behind finds their models and textures still prepared; memory is
/// plentiful (owner, 2026-10-22: about 4.7 GB used of 48 GB). It was 60 s and 256
/// entries; docs/design/streaming-hitches.md].
pub const KEEP_UNUSED_SECS: f64 = 300.0;
/// Unused entries each cache keeps at most [our choice: models read ahead for the cells
/// around the loaded ones wait unused until those cells load, a few hundred at a time].
pub const KEEP_UNUSED_MAX: usize = 2048;

/// How long unused entries stay and how many each cache keeps: [`KEEP_UNUSED_SECS`] and
/// [`KEEP_UNUSED_MAX`] unless the game sets them from the machine's memory (nvforever
/// `memory_budget.rs`, #1170: less RAM or GPU memory keeps fewer for less long, and near
/// the GPU budget the longest unused go first).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct KeepLimits {
    pub secs: f64,
    pub max: usize,
}

impl Default for KeepLimits {
    fn default() -> Self {
        KeepLimits { secs: KEEP_UNUSED_SECS, max: KEEP_UNUSED_MAX }
    }
}

/// Seconds a texture stays unused before the byte bound ([`TextureByteBound`]) may let it
/// go [design: a few sweeps, so nothing goes on the frame it goes unused or soon after; an
/// earlier attempt dropped entries at once and re-preparing them took the 1 % low from 35
/// to 95 ms (streaming-hitches.md §5); a door turned back through within this finds its
/// textures still prepared]. Counted as the keep time is, from when the entry went unused
/// (backdated to its model's, [`ImageHints`]).
pub const BYTE_BOUND_MIN_AGE_SECS: f64 = 10.0;

/// A bound in bytes on the texture cache's unused images, beside the [`KeepLimits`]: when
/// the unused textures hold more, the sweep lets the longest unused go until they hold no
/// more than this, none unused for less than [`BYTE_BOUND_MIN_AGE_SECS`]. `None` (the
/// default): no bound, the sweep as before. The game sets it from the GPU budget when one
/// is known (nvforever `memory_budget.rs`, `texture_bound_for`). An image's bytes are
/// [`image_bytes`]; one not in the image store (yet) counts none.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureByteBound(pub Option<u64>);

/// Adds the sweep (the game; the viewer keeps everything it loaded).
pub struct AssetReleasePlugin;

impl Plugin for AssetReleasePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sweeps>().init_resource::<KeepLimits>().init_resource::<GpuLedger>().init_resource::<TravelTrim>().init_resource::<TextureByteBound>().add_systems(Last, release_unused);
    }
}

/// When each unused entry was first seen unused (real seconds), by key.
#[derive(Debug, Default)]
pub struct Unused<K> {
    since: HashMap<K, f64>,
}

impl<K: Hash + Eq + Clone> Unused<K> {
    /// The keys to drop now, given every cached entry with whether it is in use. An entry
    /// in use forgets its time; an unused one goes after `keep_secs`, or sooner when more
    /// than `keep_max` are unused (the longest unused first).
    pub fn sweep(&mut self, now: f64, entries: impl IntoIterator<Item = (K, bool)>, keep_secs: f64, keep_max: usize) -> Vec<K> {
        self.sweep_timed(now, entries, keep_secs, keep_max, |_| None).into_iter().map(|(k, _)| k).collect()
    }

    /// [`Self::sweep`], with the time each dropped key was first seen unused. `since`
    /// backdates a key seen unused for the first time: it counts as unused from then
    /// (no later than `now`), as a texture does from when the model that held it went
    /// unused ([`ImageHints`]).
    pub fn sweep_timed(
        &mut self,
        now: f64,
        entries: impl IntoIterator<Item = (K, bool)>,
        keep_secs: f64,
        keep_max: usize,
        mut since: impl FnMut(&K) -> Option<f64>,
    ) -> Vec<(K, f64)> {
        let mut seen = HashMap::new();
        for (k, used) in entries {
            if used {
                self.since.remove(&k);
            } else {
                let t = match self.since.get(&k) {
                    Some(&t) => t,
                    None => {
                        let t = since(&k).map_or(now, |t| t.min(now));
                        self.since.insert(k.clone(), t);
                        t
                    }
                };
                seen.insert(k, t);
            }
        }
        // Keys no longer cached (dropped elsewhere) are forgotten.
        self.since.retain(|k, _| seen.contains_key(k));
        let mut idle: Vec<(K, f64)> = seen.into_iter().collect();
        idle.sort_by(|a, b| a.1.total_cmp(&b.1));
        let over = idle.len().saturating_sub(keep_max);
        let drop: Vec<(K, f64)> = idle.into_iter().enumerate().filter(|(i, (_, t))| *i < over || now - *t >= keep_secs).map(|(_, e)| e).collect();
        for (k, _) in &drop {
            self.since.remove(k);
        }
        drop
    }

    /// The unused keys to drop so that what they hold comes to `bound` bytes or less, the
    /// longest unused first, with each one's bytes; `bytes` gives a key's size. Keys unused
    /// for less than `min_age` seconds stay whatever the bytes (so the bound may stay
    /// exceeded until they age). Call after [`Self::sweep_timed`]: the keys it knows are
    /// then exactly the unused entries still cached; entries in use are never among them.
    /// One pass over the unused keys when under the bound; sorting only when over it.
    pub fn over_bytes(&mut self, now: f64, bound: u64, min_age: f64, mut bytes: impl FnMut(&K) -> u64) -> Vec<(K, u64)> {
        let mut total: u64 = self.since.keys().map(&mut bytes).sum();
        if total <= bound {
            return Vec::new();
        }
        let mut sized: Vec<(&K, f64, u64)> = self.since.iter().filter(|e| now - *e.1 >= min_age).map(|(k, &t)| (k, t, bytes(k))).collect();
        sized.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut drop = Vec::new();
        for (k, _, b) in sized {
            if total <= bound {
                break;
            }
            total = total.saturating_sub(b);
            drop.push((k.clone(), b));
        }
        for (k, _) in &drop {
            self.since.remove(k);
        }
        drop
    }

    pub fn len(&self) -> usize {
        self.since.len()
    }

    pub fn is_empty(&self) -> bool {
        self.since.is_empty()
    }
}

/// When the images of dropped models and actor parts started to go unused: the time the
/// model (or part) was first seen unused, by image. A texture that the drop leaves unused
/// counts as unused from that time, not from the sweep that first sees it so: otherwise it
/// waited out [`KEEP_UNUSED_SECS`] twice, once inside its model and once on its own
/// (issue #904). A note no texture sweep takes within [`HINT_SECS`] (the texture is still
/// held elsewhere, or by no cache) is forgotten.
#[derive(Default)]
pub struct ImageHints(HashMap<AssetId<Image>, (f64, f64)>);

/// Seconds an [`ImageHints`] note waits for the texture sweep: the dropped materials
/// let go of their images when Bevy next frees assets, after the sweep that dropped them.
pub const HINT_SECS: f64 = 10.0 * SWEEP_SECS as f64;

impl ImageHints {
    /// The images of a dropped material went unused at `since`.
    pub fn note(&mut self, materials: &Assets<crate::NifMaterial>, h: &Handle<crate::NifMaterial>, since: f64, now: f64) {
        if let Some(m) = materials.get(h) {
            for i in material_images(m) {
                self.note_image(i.id(), since, now);
            }
        }
    }

    pub fn note_image(&mut self, id: AssetId<Image>, since: f64, now: f64) {
        // Two models let go of one image: it went unused when the later of them did.
        let e = self.0.entry(id).or_insert((since, now));
        *e = (e.0.max(since), now);
    }

    /// When the image went unused, if a dropped model's note says.
    pub fn since(&self, id: AssetId<Image>) -> Option<f64> {
        self.0.get(&id).map(|e| e.0)
    }

    /// Forget the notes older than [`HINT_SECS`].
    pub fn prune(&mut self, now: f64) {
        self.0.retain(|_, (_, at)| now - *at < HINT_SECS);
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The strong handles inside one cached entry: per handle, the copies in the entry and the
/// strong holders all told. The entry is in use when any handle has a holder beyond its
/// own copies.
#[derive(Default)]
pub struct Holders(HashMap<usize, (usize, usize)>);

impl Holders {
    pub fn add<A: Asset>(&mut self, h: &Handle<A>) {
        if let Handle::Strong(a) = h {
            let e = self.0.entry(Arc::as_ptr(a) as usize).or_insert((0, Arc::strong_count(a)));
            e.0 += 1;
        }
    }

    pub fn held_elsewhere(&self) -> bool {
        self.0.values().any(|&(own, all)| all > own)
    }
}

/// Drop the material copies (or other assets) of a map that nothing holds besides the
/// map's `own` copies of each handle: the copies made from a material for one look
/// (emittance, see-through actors, swapped textures). Made again on the next ask, from
/// the cached original, without reading a file; dropping them lets the textures they
/// hold go with their models (issue #904). The number dropped.
pub fn retain_held<K, A: Asset>(map: &mut HashMap<K, Handle<A>>, own: usize) -> usize {
    let before = map.len();
    map.retain(|_, h| held_beyond(h, own));
    before - map.len()
}

/// Whether a handle has a strong holder besides `own` copies (a weak or UUID handle: no).
pub fn held_beyond<A: Asset>(h: &Handle<A>, own: usize) -> bool {
    matches!(h, Handle::Strong(a) if Arc::strong_count(a) > own)
}

/// The images a material samples (the fields the game's materials set; nif_material.rs,
/// nif_spawn.rs), and those its legacy look keeps to put back (the game's normal map,
/// specular mask and height map, out of the base slots while a set is on: #5134).
pub fn material_images(m: &crate::NifMaterial) -> impl Iterator<Item = &Handle<Image>> {
    let b = &m.base;
    let legacy = m.extension.legacy.iter().flat_map(|l| [&l.normal, &l.specular, &l.parallax.depth_map]);
    [
        &b.base_color_texture,
        &b.emissive_texture,
        &b.normal_map_texture,
        &b.metallic_roughness_texture,
        &b.occlusion_texture,
        &b.specular_texture,
        &b.depth_map,
        &m.extension.holes_texture,
        &m.extension.facegen_offset,
    ]
    .into_iter()
    .chain(legacy)
    .flatten()
}

/// The GPU bytes of an image with its mip chain, from its descriptor (the pixels may be
/// gone from the main world once uploaded): whole blocks per level for a compressed
/// format, every layer of an array or cube at every level, and a 3D image's depth halving
/// with its levels as its width and height do. The data's size, not the driver's: row
/// alignment and allocation granularity are left out [design].
pub fn image_bytes(i: &Image) -> u64 {
    let d = &i.texture_descriptor;
    let (bw, bh) = d.format.block_dimensions();
    let block = u64::from(d.format.block_copy_size(None).unwrap_or(4));
    let depth = d.size.depth_or_array_layers.max(1);
    let volume = d.dimension == bevy::render::render_resource::TextureDimension::D3;
    (0..d.mip_level_count.max(1))
        .map(|level| {
            let w = d.size.width.checked_shr(level).unwrap_or(0).max(1).div_ceil(bw);
            let h = d.size.height.checked_shr(level).unwrap_or(0).max(1).div_ceil(bh);
            let layers = if volume { depth.checked_shr(level).unwrap_or(0).max(1) } else { depth };
            u64::from(w) * u64::from(h) * block * u64::from(layers)
        })
        .sum()
}

/// The keep limits of a travel trim's sweep: every unused entry goes, whatever its age
/// [design, #5439: behind a travel's loading screen re-preparing what was dropped is not
/// seen; the place left is gone, so what it alone used is not asked for again soon].
pub const TRIM: KeepLimits = KeepLimits { secs: 0.0, max: 0 };

/// A travel trim asked for and not yet done (module notes, #5439). The game asks
/// ([`TravelTrim::request`]) once the travel has despawned the place left's cells; the
/// release sweep does it in two passes on two frames.
#[derive(Resource, Debug, Default)]
pub struct TravelTrim {
    /// Asked for, with why (the share of the GPU budget held), for the log.
    asked: Option<String>,
    /// The first pass is done: the textures pass is due on the next frame.
    follow: Option<TrimTally>,
}

/// What a travel trim's first pass did, for the one log line the second pass writes.
#[derive(Debug)]
struct TrimTally {
    why: String,
    /// The texture cache's bytes before the first pass dropped anything.
    before: GpuLedger,
    /// Models, actor parts, part materials and textures dropped.
    dropped: [usize; 4],
}

/// Which sweep runs now.
enum TrimPass {
    /// Models, actor parts and textures, every unused one.
    All(String),
    /// The textures the first pass's models let go of: Bevy frees their materials between
    /// the two passes (`Assets::track_assets`, `PreUpdate`, `AssetTrackingSystems`, in
    /// bevy_asset 0.20.1; only the `AssetEvent` messages are written in `PostUpdate`).
    Textures(TrimTally),
}

impl TravelTrim {
    /// Ask for a trim; `why` goes into the log line. A trim still between its passes is
    /// replaced (the new one's first pass covers the textures too).
    pub fn request(&mut self, why: String) {
        self.asked = Some(why);
        self.follow = None;
    }

    /// A trim is asked for or between its passes.
    pub fn busy(&self) -> bool {
        self.asked.is_some() || self.follow.is_some()
    }

    /// Whether a sweep beside the release sweep is due, on its own timer `since` (the
    /// game's material copies: terrain, emittance, texture swaps): every [`SWEEP_SECS`],
    /// and on every frame a trim is asked for or between its passes (`trim` busy), so what
    /// those copies held is let go of in time for the trim's textures pass (#5439).
    pub fn sweep_due(since: &mut f32, delta: f32, trim: Option<&TravelTrim>) -> bool {
        *since += delta;
        if *since < SWEEP_SECS && !trim.is_some_and(TravelTrim::busy) {
            return false;
        }
        *since = 0.0;
        true
    }

    fn next_pass(&mut self) -> Option<TrimPass> {
        match self.asked.take() {
            Some(why) => Some(TrimPass::All(why)),
            None => self.follow.take().map(TrimPass::Textures),
        }
    }
}

/// The GPU ledger: the engine's own count of the bytes it has asked the GPU to hold, by
/// category, from what the caches know. The driver's figure (nvforever `memory_budget.rs`,
/// the Vulkan budget extension) does not fall when memory is freed, as the allocator
/// keeps its blocks; this one does. Measurement only: nothing reads it to decide anything.
/// Counted at each release sweep ([`SWEEP_SECS`]), after the sweep's drops.
///
/// First slice: the [`TextureCache`]'s images only. Not counted yet: the model cache's
/// meshes (their vertex data is gone from the main world once uploaded and the cache keeps
/// no size), render targets, generated LOD images, FaceGen and terrain atlases.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuLedger {
    /// Bytes of the texture cache's images something besides the cache holds (a material
    /// that is drawn or cached elsewhere).
    pub textures_in_use: u64,
    /// Bytes of those only the cache holds, waiting out their keep time.
    pub textures_idle: u64,
    /// The texture cache's images, each counted once.
    pub texture_count: usize,
    /// Of those, the images not in the image store (yet): counted, without bytes.
    pub textures_unsized: usize,
    /// Texture entries the byte bound ([`TextureByteBound`]) let go since the start, and
    /// their bytes. Kept across recounts ([`Self::count_textures`]).
    pub bound_released: usize,
    pub bound_released_bytes: u64,
}

impl GpuLedger {
    /// The texture cache's bytes all told.
    pub fn texture_bytes(&self) -> u64 {
        self.textures_in_use + self.textures_idle
    }

    /// Count a texture cache's images from its handles: an image two keys share counts
    /// once, in use when it has a strong holder beyond the cache's own copies of it. `extra`:
    /// more copies the cache holds of an image beside `handles` (its worker list's,
    /// [`TextureCache::worker_copies`]), counted as its own; images only there are not counted.
    pub fn count_textures<'a>(&mut self, handles: impl IntoIterator<Item = &'a Handle<Image>>, extra: &HashMap<AssetId<Image>, usize>, images: &Assets<Image>) {
        let mut own: HashMap<AssetId<Image>, (usize, &Handle<Image>)> = HashMap::new();
        for h in handles {
            own.entry(h.id()).or_insert((extra.get(&h.id()).copied().unwrap_or(0), h)).0 += 1;
        }
        let (mut used, mut idle, mut no_size) = (0u64, 0u64, 0usize);
        for &(copies, h) in own.values() {
            let Some(bytes) = images.get(h.id()).map(image_bytes) else {
                no_size += 1;
                continue;
            };
            if held_beyond(h, copies) {
                used += bytes;
            } else {
                idle += bytes;
            }
        }
        *self = GpuLedger { textures_in_use: used, textures_idle: idle, texture_count: own.len(), textures_unsized: no_size, ..*self };
    }

    /// `textures <MB> MB in use, <MB> MB idle, in <n> images`, for the log, and what the
    /// byte bound let go so far when it let anything go.
    pub fn text(&self) -> String {
        const MB: f64 = 1024.0 * 1024.0;
        let bound = if self.bound_released > 0 {
            format!("; the byte bound let {} go so far ({:.1} MB)", self.bound_released, self.bound_released_bytes as f64 / MB)
        } else {
            String::new()
        };
        format!(
            "textures {:.1} MB in use, {:.1} MB idle, in {} images ({} not sized){bound}",
            self.textures_in_use as f64 / MB,
            self.textures_idle as f64 / MB,
            self.texture_count,
            self.textures_unsized
        )
    }
}

/// What one cache holds, for the stress tests' `stress caches:` line: its entries, those
/// nothing outside it holds, and the images its materials sample.
#[derive(Default)]
pub struct CacheShare {
    pub entries: usize,
    pub idle: usize,
    pub images: std::collections::HashSet<AssetId<Image>>,
}

impl CacheShare {
    /// One entry: a material the cache holds `own` handles of.
    pub fn material(&mut self, materials: &Assets<crate::NifMaterial>, h: &Handle<crate::NifMaterial>, own: usize) {
        self.entries += 1;
        self.idle += usize::from(!held_beyond(h, own));
        self.images_of(materials, h);
    }

    /// The images of a material counted under an entry already counted.
    pub fn images_of(&mut self, materials: &Assets<crate::NifMaterial>, h: &Handle<crate::NifMaterial>) {
        if let Some(m) = materials.get(h) {
            self.images.extend(material_images(m).map(Handle::id));
        }
    }

    /// `<entries> (<idle> idle, <n> images <MB> MB)`.
    pub fn text(&self, images: &Assets<Image>) -> String {
        let bytes: u64 = self.images.iter().filter_map(|&id| images.get(id)).map(image_bytes).sum();
        format!("{} ({} idle, {} images {:.0} MB)", self.entries, self.idle, self.images.len(), bytes as f64 / (1024.0 * 1024.0))
    }
}

/// The model cache's unused times: models, billboards and particle definitions.
#[derive(Default)]
pub struct ModelSweeps {
    pub models: Unused<String>,
    pub billboards: Unused<u32>,
    pub particles: Unused<String>,
}

#[derive(Resource, Default)]
struct Sweeps {
    since: f32,
    models: ModelSweeps,
    hints: ImageHints,
    parts: Unused<String>,
    part_materials: Unused<(String, usize, String)>,
    textures: Unused<(String, crate::texture::TextureUsage, bool)>,
}

/// What a sweep counts and is told beside the caches: the keep limits, the images (for
/// the ledger's sizes and the byte bound's), the ledger, a travel trim asked for and the
/// byte bound on unused textures.
type SweepAsks<'w> = (
    Option<Res<'w, KeepLimits>>,
    Option<Res<'w, Assets<Image>>>,
    Option<ResMut<'w, GpuLedger>>,
    Option<ResMut<'w, TravelTrim>>,
    Option<Res<'w, TextureByteBound>>,
);

fn release_unused(
    time: Res<Time<Real>>,
    mut s: ResMut<Sweeps>,
    mut models: Option<ResMut<ModelCache>>,
    mut parts: Option<ResMut<ActorParts>>,
    mut textures: Option<ResMut<TextureCache>>,
    materials: Option<Res<Assets<crate::NifMaterial>>>,
    (limits, images, mut ledger, mut trim, bound): SweepAsks,
) {
    s.since += time.delta_secs();
    // A travel trim's pass runs at once, whatever the time since the last sweep.
    let pass = trim.as_deref_mut().and_then(TravelTrim::next_pass);
    if pass.is_none() && s.since < SWEEP_SECS {
        return;
    }
    s.since = 0.0;
    let now = time.elapsed_secs_f64();
    let s = &mut *s;
    let none = Assets::default();
    let materials = materials.as_deref().unwrap_or(&none);
    // A trim's limits hold for this sweep only: the resource keeps the normal ones.
    let keep = if pass.is_some() { TRIM } else { limits.as_deref().copied().unwrap_or_default() };
    let count = |t: Option<&TextureCache>| {
        let mut l = GpuLedger::default();
        if let (Some(t), Some(i)) = (t, images.as_deref()) {
            l.count_textures(t.handles(), &t.worker_copies(), i);
        }
        l
    };
    let before = matches!(pass, Some(TrimPass::All(_))).then(|| count(textures.as_deref()));
    let mut dropped = [0usize; 4];
    // Models before textures: a dropped model's materials let go of their images, which
    // the texture sweep sees from the next sweep on, as unused since the model was.
    s.hints.prune(now);
    // A trim's textures pass leaves the models and parts alone: what the place entered
    // has prepared since the first pass may wait unused for its cells, and stays.
    if !matches!(pass, Some(TrimPass::Textures(_))) {
        if let Some(m) = models.as_deref_mut() {
            dropped[0] = m.release(&mut s.models, &mut s.hints, materials, now, keep);
        }
        if let Some(p) = parts.as_deref_mut() {
            (dropped[1], dropped[2]) = p.release(&mut s.parts, &mut s.part_materials, &mut s.hints, materials, now, keep);
        }
    }
    if let Some(t) = textures.as_deref_mut() {
        dropped[3] = t.release(&mut s.textures, &s.hints, now, keep);
    }
    // The byte bound, after the regular drops: the longest unused textures past their
    // least age, while the unused ones hold over it. No bound: nothing more.
    let mut over = (0usize, 0u64);
    if let (Some(t), Some(i), Some(b)) = (textures.as_deref_mut(), images.as_deref(), bound.as_deref().and_then(|b| b.0)) {
        over = t.release_over_bytes(&mut s.textures, i, now, b, BYTE_BOUND_MIN_AGE_SECS);
        dropped[3] += over.0;
    }
    // The ledger counts what the caches hold after the drops (measurement only).
    if let (Some(t), Some(i), Some(l)) = (textures.as_deref(), images.as_deref(), ledger.as_deref_mut()) {
        l.count_textures(t.handles(), &t.worker_copies(), i);
    }
    if let Some(l) = ledger.as_deref_mut() {
        l.bound_released += over.0;
        l.bound_released_bytes += over.1;
    }
    match pass {
        Some(TrimPass::All(why)) => {
            if let Some(t) = trim.as_deref_mut() {
                t.follow = Some(TrimTally { why, before: before.unwrap_or_default(), dropped });
            }
        }
        Some(TrimPass::Textures(tally)) => {
            let d = tally.dropped;
            info!(
                "assets released at a travel ({}): {} models, {} actor parts, {} part materials, {} textures; before: {}; after: {}",
                tally.why,
                d[0],
                d[1],
                d[2],
                d[3] + dropped[3],
                tally.before.text(),
                count(textures.as_deref()).text()
            );
        }
        None => {
            if dropped.iter().any(|&n| n > 0) {
                debug!(
                    "assets released: {} models, {} actor parts, {} part materials, {} textures ({} of them over the byte bound, {:.1} MB)",
                    dropped[0],
                    dropped[1],
                    dropped[2],
                    dropped[3],
                    over.0,
                    over.1 as f64 / (1024.0 * 1024.0)
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #5134: a material wearing a set yields its legacy look's images too (the game's normal
    /// map, specular mask and height map, in no base slot while the set is on).
    #[test]
    fn material_images_include_the_legacy_looks() {
        use crate::authored::{LegacyLook, Parallax};
        let mut images = Assets::<Image>::default();
        let mut add = || images.add(Image::default());
        let (base, orm, set_n, game_n, mask, height) = (add(), add(), add(), add(), add(), add());
        let mut m = crate::NifMaterial::default();
        m.base.base_color_texture = Some(base.clone());
        m.base.metallic_roughness_texture = Some(orm.clone());
        m.base.normal_map_texture = Some(set_n.clone());
        m.extension.legacy = Some(LegacyLook {
            normal: Some(game_n.clone()),
            specular: Some(mask.clone()),
            roughness: 0.5,
            reflectance: 0.5,
            metallic: 0.0,
            tangents: true,
            specular_tint: Color::WHITE,
            parallax: Parallax::game(height.clone()),
            scripted_tint: None,
        });
        let got: std::collections::HashSet<_> = material_images(&m).map(Handle::id).collect();
        for h in [&base, &orm, &set_n, &game_n, &mask, &height] {
            assert!(got.contains(&h.id()));
        }
        assert_eq!(got.len(), 6);
    }

    /// An image of the given size, format, levels and dimension, without pixels (as one
    /// is in the main world once uploaded).
    fn described(w: u32, h: u32, layers: u32, mips: u32, format: bevy::render::render_resource::TextureFormat, dim: bevy::render::render_resource::TextureDimension) -> Image {
        let size = bevy::render::render_resource::Extent3d { width: w, height: h, depth_or_array_layers: layers };
        let mut i = Image::new_uninit(size, dim, format, bevy::asset::RenderAssetUsages::RENDER_WORLD);
        i.texture_descriptor.mip_level_count = mips;
        i
    }

    /// Sizes worked by hand: a level's bytes are its blocks (4x4 texels for BC, whole
    /// blocks down to the 1x1 level) times the block's bytes (BC1 8, BC3 and BC7 16, RGBA8
    /// 4 per texel), times the layers.
    #[test]
    fn image_bytes_count_whole_blocks_every_level_and_every_layer() {
        use bevy::render::render_resource::{TextureDimension::*, TextureFormat::*};
        // 256x256, 9 levels: 64x64 + 32x32 + 16x16 + 8x8 + 4x4 + 2x2 + 1 + 1 + 1 = 5,463 blocks.
        assert_eq!(image_bytes(&described(256, 256, 1, 9, Bc1RgbaUnormSrgb, D2)), 5_463 * 8);
        assert_eq!(image_bytes(&described(256, 256, 1, 9, Bc3RgbaUnormSrgb, D2)), 5_463 * 16);
        assert_eq!(image_bytes(&described(256, 256, 1, 9, Bc7RgbaUnorm, D2)), 5_463 * 16);
        // 64x64 RGBA8, 7 levels: 4,096 + 1,024 + 256 + 64 + 16 + 4 + 1 = 5,461 texels.
        assert_eq!(image_bytes(&described(64, 64, 1, 7, Rgba8UnormSrgb, D2)), 5_461 * 4);
        // A BC1 cube of 128x128 faces, 8 levels: 1,024 + 256 + 64 + 16 + 4 + 1 + 1 + 1 =
        // 1,367 blocks a face, six faces.
        assert_eq!(image_bytes(&described(128, 128, 6, 8, Bc1RgbaUnorm, D2)), 1_367 * 8 * 6);
        // Sides that are no multiple of 4: 100x60 is 25x15 blocks, its next level 50x30 13x8.
        assert_eq!(image_bytes(&described(100, 60, 1, 2, Bc1RgbaUnorm, D2)), (375 + 104) * 8);
        // A 3D image's depth halves with its levels: 4x4x4 + 2x2x2 + 1 texels.
        assert_eq!(image_bytes(&described(4, 4, 4, 3, Rgba8Unorm, D3)), (64 + 8 + 1) * 4);
    }

    #[test]
    fn the_ledger_sums_images_once_split_by_whether_held() {
        use bevy::render::render_resource::{TextureDimension::D2, TextureFormat::*};
        let mut images = Assets::<Image>::default();
        let drawn = images.add(described(256, 256, 1, 9, Bc1RgbaUnorm, D2));
        let idle = images.add(described(64, 64, 1, 7, Rgba8Unorm, D2));
        let twice = images.add(described(128, 128, 6, 8, Bc1RgbaUnorm, D2));
        // Reserved, not in the store yet: counted without bytes.
        let waiting = images.get_handle_provider().reserve_handle().typed::<Image>();
        let material = drawn.clone();
        // The cache's own copies: one of each, two of `twice` (two keys, one image).
        let cache = [drawn.clone(), idle.clone(), twice.clone(), twice.clone(), waiting.clone()];
        drop((drawn, idle, twice, waiting));
        let none = HashMap::new();
        let mut l = GpuLedger::default();
        l.count_textures(&cache, &none, &images);
        assert_eq!(l, GpuLedger { textures_in_use: 5_463 * 8, textures_idle: 5_461 * 4 + 1_367 * 8 * 6, texture_count: 4, textures_unsized: 1, ..Default::default() });
        assert_eq!(l.texture_bytes(), 5_463 * 8 + 5_461 * 4 + 1_367 * 8 * 6);
        // The material let go: every byte is idle, and a recount replaces the last.
        drop(material);
        l.count_textures(&cache, &none, &images);
        assert_eq!((l.textures_in_use, l.textures_idle), (0, 5_463 * 8 + 5_461 * 4 + 1_367 * 8 * 6));
        // A copy in the cache's worker list is the cache's own, not a holder (#5439).
        let worker = cache[1].clone();
        l.count_textures(&cache, &none, &images);
        assert_eq!(l.textures_in_use, 5_461 * 4, "counted apart, the worker's copy holds it");
        l.count_textures(&cache, &HashMap::from([(worker.id(), 1)]), &images);
        assert_eq!((l.textures_in_use, l.textures_idle), (0, 5_463 * 8 + 5_461 * 4 + 1_367 * 8 * 6));
        drop(worker);
        l.count_textures(std::iter::empty(), &none, &images);
        assert_eq!(l, GpuLedger::default());
    }

    #[test]
    fn a_travel_trim_runs_its_two_passes_and_a_new_ask_starts_over() {
        let mut t = TravelTrim::default();
        assert!(!t.busy());
        assert!(t.next_pass().is_none());
        t.request("one".into());
        assert!(t.busy());
        assert!(matches!(t.next_pass(), Some(TrimPass::All(w)) if w == "one"));
        // The sweep sets the follow-up after its first pass.
        t.follow = Some(TrimTally { why: "one".into(), before: GpuLedger::default(), dropped: [0; 4] });
        t.request("two".into());
        assert!(matches!(t.next_pass(), Some(TrimPass::All(w)) if w == "two"));
        assert!(t.next_pass().is_none(), "the old follow-up went with the new ask");
    }

    /// The material caches' sweeps run on their timer, and at once on the frames of a trim.
    #[test]
    fn side_sweeps_follow_their_timer_and_every_trim_frame() {
        let mut since = 0.0;
        let mut t = TravelTrim::default();
        assert!(!TravelTrim::sweep_due(&mut since, 0.5, Some(&t)));
        assert!(!TravelTrim::sweep_due(&mut since, 0.5, None));
        t.request("travel".into());
        assert!(TravelTrim::sweep_due(&mut since, 0.01, Some(&t)), "asked: due at once");
        assert_eq!(since, 0.0, "the timer starts over");
        t.next_pass();
        t.follow = Some(TrimTally { why: "travel".into(), before: GpuLedger::default(), dropped: [0; 4] });
        assert!(TravelTrim::sweep_due(&mut since, 0.01, Some(&t)), "between the passes: due");
        t.next_pass();
        assert!(!TravelTrim::sweep_due(&mut since, 0.01, Some(&t)), "done: the timer again");
        assert!(TravelTrim::sweep_due(&mut since, SWEEP_SECS, None));
    }

    /// #5439: a travel trim drops the unused textures whatever their age and at once (no
    /// waiting for the 2 s sweep), keeps those in use, takes on the next frame what was let
    /// go of between its passes, and leaves the keep limits as they were: the next regular
    /// sweep keeps a texture gone unused for its full time.
    #[test]
    fn a_travel_trim_drops_every_unused_entry_once_and_keeps_the_limits() {
        use bevy::ecs::system::RunSystemOnce;
        let owned = crate::texture::bc5_tests::OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let drawn = cache.get("old.dds", true, &owned.data, &mut images, None).unwrap();
        let left = cache.get("painted.dds", true, &owned.data, &mut images, None).unwrap();
        let material = cache.get("old.dds", false, &owned.data, &mut images, None).unwrap();
        drop(left);
        let mut world = World::new();
        world.insert_resource(Time::<Real>::default());
        world.init_resource::<Sweeps>();
        world.init_resource::<GpuLedger>();
        world.init_resource::<TravelTrim>();
        world.insert_resource(KeepLimits::default());
        world.insert_resource(cache);
        world.insert_resource(images);
        let len = |w: &World| w.resource::<TextureCache>().len();
        // No time has passed and no trim is asked: no sweep.
        world.run_system_once(release_unused).unwrap();
        assert_eq!(len(&world), 3);
        world.resource_mut::<TravelTrim>().request("a test".into());
        // The first pass: the unused texture goes though first seen unused just now.
        world.run_system_once(release_unused).unwrap();
        assert_eq!(len(&world), 2);
        assert!(world.resource::<TravelTrim>().busy(), "the textures pass is due");
        // A material freed between the passes lets go of its texture: the second pass takes it.
        drop(material);
        world.run_system_once(release_unused).unwrap();
        assert_eq!(len(&world), 1, "the texture in use stays");
        assert!(!world.resource::<TravelTrim>().busy());
        assert_eq!(*world.resource::<KeepLimits>(), KeepLimits::default(), "the limits are untouched");
        // A regular sweep after it keeps a newly unused texture for its keep time.
        drop(drawn);
        world.resource_mut::<Sweeps>().since = SWEEP_SECS;
        world.run_system_once(release_unused).unwrap();
        assert_eq!(len(&world), 1);
        assert_eq!(world.resource::<GpuLedger>().textures_in_use, 0, "the ledger saw it go unused");
    }

    #[test]
    fn unused_entries_go_after_the_grace_time() {
        let mut u = Unused::default();
        assert!(u.sweep(0.0, [("a", false), ("b", true)], 60.0, 10).is_empty());
        assert!(u.sweep(30.0, [("a", false), ("b", false)], 60.0, 10).is_empty());
        // Used again: its time starts over.
        assert!(u.sweep(50.0, [("a", true), ("b", false)], 60.0, 10).is_empty());
        assert_eq!(u.sweep(90.0, [("a", false), ("b", false)], 60.0, 10), ["b"]);
        assert_eq!(u.sweep(150.0, [("a", false)], 60.0, 10), ["a"]);
        assert!(u.is_empty());
    }

    #[test]
    fn at_most_keep_max_unused_stay_the_longest_unused_going_first() {
        let mut u = Unused::default();
        u.sweep(0.0, [(1, false)], 60.0, 2);
        u.sweep(1.0, [(1, false), (2, false)], 60.0, 2);
        let mut d = u.sweep(2.0, [(1, false), (2, false), (3, false), (4, false)], 60.0, 2);
        d.sort();
        assert_eq!(d, [1, 2]);
        assert_eq!(u.len(), 2);
    }

    #[test]
    fn a_backdated_entry_counts_as_unused_from_its_hint() {
        let mut u = Unused::default();
        // Its model went unused at 0; the texture is first seen unused at 250.
        assert!(u.sweep_timed(250.0, [("t", false), ("u", false)], 300.0, 10, |k| (*k == "t").then_some(0.0)).is_empty());
        assert_eq!(u.sweep_timed(302.0, [("t", false), ("u", false)], 300.0, 10, |_| None), [("t", 0.0)]);
        // A hint later than now counts from now; one used again starts over.
        assert!(u.sweep_timed(310.0, [("u", true), ("v", false)], 300.0, 10, |_| Some(900.0)).is_empty());
        assert_eq!(u.sweep_timed(610.0, [("u", false), ("v", false)], 300.0, 10, |_| None), [("v", 310.0)]);
    }

    /// The byte bound: over it, the longest unused go first until the rest fit; entries in
    /// use are never among them; under it nothing changes.
    #[test]
    fn over_the_byte_bound_the_longest_unused_go_until_under_it() {
        let size = |k: &&str| match *k {
            "a" => 40,
            "b" => 30,
            "c" => 20,
            _ => 1000,
        };
        let mut u = Unused::default();
        u.sweep(0.0, [("a", false), ("used", true)], 300.0, 100);
        u.sweep(1.0, [("a", false), ("b", false), ("used", true)], 300.0, 100);
        u.sweep(2.0, [("a", false), ("b", false), ("c", false), ("used", true)], 300.0, 100);
        // 90 bytes unused: a bound of 90 or more lets nothing go.
        assert!(u.over_bytes(20.0, 90, 10.0, size).is_empty());
        assert_eq!(u.len(), 3);
        // A bound of 25: a (40) then b (30) go, the longest unused first; c (20) fits.
        assert_eq!(u.over_bytes(20.0, 25, 10.0, size), [("a", 40), ("b", 30)]);
        assert_eq!(u.len(), 1);
        // The entry in use (1000 bytes) is never counted nor let go, whatever the bound.
        assert_eq!(u.over_bytes(20.0, 0, 10.0, size), [("c", 20)]);
        assert!(u.is_empty());
    }

    /// Entries unused for less than the least age stay over the bound, and go once they reach it.
    #[test]
    fn the_byte_bound_keeps_entries_younger_than_the_least_age() {
        let size = |_: &&str| 100;
        let mut u = Unused::default();
        u.sweep(0.0, [("old", false)], 300.0, 100);
        u.sweep(5.0, [("old", false), ("new", false)], 300.0, 100);
        assert!(u.over_bytes(9.0, 0, 10.0, size).is_empty(), "both younger than 10 s");
        assert_eq!(u.over_bytes(12.0, 0, 10.0, size), [("old", 100)], "the new one, 7 s unused, stays");
        assert!(u.over_bytes(14.9, 0, 10.0, size).is_empty());
        assert_eq!(u.over_bytes(15.0, 0, 10.0, size), [("new", 100)]);
    }

    /// The sweep with the texture cache: no bound keeps every unused texture its keep time
    /// (as before the bound); a bound lets the unused ones past the least age go and counts
    /// them on the ledger; the one in use stays, and one gone unused just now stays too.
    #[test]
    fn the_sweep_applies_the_byte_bound_only_when_set() {
        use bevy::ecs::system::RunSystemOnce;
        let owned = crate::texture::bc5_tests::OwnedData::new();
        let mut cache = TextureCache::default();
        let mut images = Assets::<Image>::default();
        let drawn = cache.get("old.dds", true, &owned.data, &mut images, None).unwrap();
        let left = cache.get("painted.dds", true, &owned.data, &mut images, None).unwrap();
        let linear = cache.get("old.dds", false, &owned.data, &mut images, None).unwrap();
        let idle_bytes = image_bytes(images.get(&left).unwrap()) + image_bytes(images.get(&linear).unwrap());
        assert!(idle_bytes > 0);
        drop((left, linear));
        let mut world = World::new();
        world.insert_resource(Time::<Real>::default());
        world.init_resource::<Sweeps>();
        world.init_resource::<GpuLedger>();
        world.init_resource::<TravelTrim>();
        world.init_resource::<TextureByteBound>();
        world.insert_resource(KeepLimits::default());
        world.insert_resource(cache);
        world.insert_resource(images);
        let len = |w: &World| w.resource::<TextureCache>().len();
        let sweep_after = |w: &mut World, secs: f64| {
            w.resource_mut::<Time<Real>>().update_with_duration(std::time::Duration::from_secs_f64(secs));
            w.resource_mut::<Sweeps>().since = SWEEP_SECS;
            w.run_system_once(release_unused).unwrap();
        };
        // The two unused textures are first seen unused, then wait well past the least age:
        // with no bound they stay (their keep time is five minutes).
        sweep_after(&mut world, 0.5);
        sweep_after(&mut world, 2.0 * BYTE_BOUND_MIN_AGE_SECS);
        assert_eq!(len(&world), 3, "no bound: as before");
        assert_eq!(world.resource::<GpuLedger>().bound_released, 0);
        // A bound of nothing: both unused go; the drawn one stays.
        world.insert_resource(TextureByteBound(Some(0)));
        sweep_after(&mut world, SWEEP_SECS as f64);
        assert_eq!(len(&world), 1, "the texture in use stays");
        let l = *world.resource::<GpuLedger>();
        assert_eq!((l.bound_released, l.bound_released_bytes), (2, idle_bytes));
        assert_eq!(l.textures_idle, 0);
        // Gone unused just now: it stays, bound or not, until it is old enough.
        drop(drawn);
        sweep_after(&mut world, SWEEP_SECS as f64);
        assert_eq!(len(&world), 1, "younger than the least age");
        sweep_after(&mut world, BYTE_BOUND_MIN_AGE_SECS);
        assert_eq!(len(&world), 0);
        assert_eq!(world.resource::<GpuLedger>().bound_released, 3, "the tally adds up across sweeps");
    }

    #[test]
    fn image_hints_keep_the_later_drop_and_are_forgotten() {
        let mut h = ImageHints::default();
        let id = AssetId::<Image>::default();
        h.note_image(id, 5.0, 10.0);
        h.note_image(id, 2.0, 12.0);
        assert_eq!(h.since(id), Some(5.0));
        h.prune(12.0 + HINT_SECS - 1.0);
        assert_eq!(h.len(), 1);
        h.prune(12.0 + HINT_SECS);
        assert!(h.is_empty());
    }

    #[test]
    fn entries_dropped_elsewhere_are_forgotten() {
        let mut u = Unused::default();
        u.sweep(0.0, [("a", false)], 60.0, 10);
        u.sweep(1.0, std::iter::empty::<(&str, bool)>(), 60.0, 10);
        assert!(u.is_empty());
    }

    #[test]
    fn copies_nothing_else_holds_are_dropped() {
        let mut meshes = Assets::<Mesh>::default();
        let (a, b) = (meshes.add(Mesh::from(Cuboid::default())), meshes.add(Mesh::from(Cuboid::default())));
        let drawn = a.clone();
        let mut map = HashMap::from([(1, a), (2, b)]);
        assert_eq!(retain_held(&mut map, 1), 1);
        assert!(map.contains_key(&1));
        drop(drawn);
        assert_eq!(retain_held(&mut map, 1), 1);
        assert!(map.is_empty());
    }

    #[test]
    fn a_handle_is_held_when_a_clone_lives_outside_the_cache() {
        let mut meshes = Assets::<Mesh>::default();
        let h = meshes.add(Mesh::from(Cuboid::default()));
        let mut own = Holders::default();
        own.add(&h);
        assert!(!own.held_elsewhere());
        let spawned = h.clone();
        let mut own = Holders::default();
        own.add(&h);
        assert!(own.held_elsewhere());
        assert!(held_beyond(&h, 1));
        drop(spawned);
        assert!(!held_beyond(&h, 1));
    }
}
