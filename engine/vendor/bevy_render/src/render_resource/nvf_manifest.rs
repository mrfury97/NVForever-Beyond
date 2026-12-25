//! NVForever pipeline list: every render and compute pipeline earlier runs asked for, kept
//! on disk so that a run compiles them in the background from its start, before and under
//! the first loading screen, and the pipelines the game then asks for are ready.
//!
//! **Why** [observed 2026-11-19, a Novac 22:00 start with every cache warm,
//! `NVF_PLAY_TEST_PIPELINE_LOG`]: of 260 pipelines 218 were asked under the loading screen and
//! 42 after it (pbr prepass and opaque, alpha blend, sun-shadow prepass), each 15-60 ms from
//! asked to ready, which shows as pop-in; and the screen waited 3.24 s for its pipelines
//! against 1.78 s for its cells, because each is asked only once its meshes and materials
//! are specialized. A pipeline is asked again by an identical descriptor in the next run,
//! so the descriptors themselves are kept.
//!
//! **What is kept** ([`Recipe`]): each pipeline's descriptor with its shaders named by their
//! `Shader::path` (an asset's id is not the same from run to run), its bind group layouts'
//! entries, vertex buffers and states, as serde's JSON of wgpu's own types. Mesh (task/mesh
//! shader) pipelines and pipelines whose shader has no path of its own are not kept.
//!
//! **How a run uses it:** `PipelineCache` feeds the pipelines asked for in the last
//! [`REBUILD_RUNS`] runs (at most [`MAX_REBUILT`]), the latest run's first, each run's in
//! the order it first asked for them, to a pool of its own (matching the
//! compile pool's default size), as their shaders load; each builds its modules (shared with the
//! game's pipelines through the shader cache) and creates the pipeline inside an error
//! scope, so a stale entry (a shader that changed so the old descriptor no longer fits) is
//! dropped, not a render error. When the game asks for a pipeline, its descriptor is
//! turned into the same recipe: one built from the list with the same shader modules is
//! handed over at once, one being built is waited for, and one not started yet is built by
//! the game's own task (the list's pool then skips it), so the game never waits behind the
//! list's queue.
//!
//! **The file** (`<cache>\pipelines\pipeline-list.bin`, nvforever `pipeline_disk_cache.rs`):
//! a header (a format line, the producing crate versions, this file's run count), then one
//! JSON line per pipeline with the run that last asked for it and its order in that run.
//! A pipeline no run asked for in [`KEEP_RUNS`] runs, or one that failed to build, is
//! dropped when the file is saved; past [`MAX_BYTES`] the ones asked longest ago go first.

use super::{BindGroupLayoutDescriptor, ComputePipelineDescriptor, Pipeline, RenderPipelineDescriptor};
use alloc::{borrow::Cow, collections::VecDeque, sync::Arc};
use bevy_asset::AssetId;
use bevy_platform::collections::HashMap;
use bevy_shader::{Shader, ShaderDefVal};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use serde::{Deserialize, Serialize};
use std::sync::{Condvar, Mutex, PoisonError};

/// A pipeline no run asked for in this many runs is dropped.
pub const KEEP_RUNS: u32 = 30;
/// Only pipelines asked for in the last this many runs are built ahead from the start of a
/// run; the rest stay listed (kept in the file, and matched when the game asks for one) but
/// are not built unasked. The list covers every place and setting of up to [`KEEP_RUNS`]
/// runs, and building all of it on every launch would keep cores busy behind gameplay and
/// hold driver memory for pipelines this run never asks for (review of #3079).
pub const REBUILD_RUNS: u32 = 3;
/// At most this many listed pipelines are built ahead in one run, the most recently asked
/// first [a Novac start with 12 s of play asked about 260, observed 2026-11-19].
pub const MAX_REBUILT: usize = 768;
/// The file is cut to this size, the pipelines asked longest ago first.
pub const MAX_BYTES: usize = 512 << 20;
/// Times an entry waits for its shaders' imports before it is given up for this run.
const MAX_RETRIES: u8 = 8;
/// Recipes that trace rays built ahead even where [`MAX_REBUILT`] ordinary ones fill the cap
/// (beyond it, so they displace none): a run with the RT effects always replays some.
pub const RAY_RESERVE: usize = 32;
const MAGIC: &str = "NVF pipeline list 1";
/// The prefix of every shader def under which a shader traces rays (`enable wgpu_ray_query;`
/// and its declarations; nvforever `rt_shadows`, nvf-assets `RT_SPIKE_DEF`).
pub const RAY_QUERY_DEF_PREFIX: &str = "NVF_RT_";

/// The producer line: entries from other crate versions are not used.
fn producer() -> String {
    format!("bevy_render {} wgpu 30", env!("CARGO_PKG_VERSION"))
}

/// One shader stage of a [`Recipe`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Stage {
    pub shader: String,
    pub defs: Vec<ShaderDefVal>,
    pub entry: Option<String>,
    pub constants: Vec<(String, f64)>,
}

/// A bind group layout of a [`Recipe`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Layout {
    pub label: String,
    pub entries: Vec<wgpu::BindGroupLayoutEntry>,
}

/// A vertex buffer layout of a [`Recipe`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Buffer {
    pub stride: u64,
    pub step: wgpu::VertexStepMode,
    pub attributes: Vec<wgpu::VertexAttribute>,
}

/// What a pipeline is made from, with its shaders named by path (module notes).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Recipe {
    Render {
        label: Option<String>,
        layout: Vec<Layout>,
        immediate_size: u32,
        vertex: Stage,
        buffers: Vec<Buffer>,
        primitive: wgpu::PrimitiveState,
        depth_stencil: Option<wgpu::DepthStencilState>,
        multisample: wgpu::MultisampleState,
        fragment: Option<(Stage, Vec<Option<wgpu::ColorTargetState>>)>,
        zero_init: bool,
    },
    Compute {
        label: Option<String>,
        layout: Vec<Layout>,
        immediate_size: u32,
        stage: Stage,
        zero_init: bool,
    },
}

fn stage(
    path: &impl Fn(AssetId<Shader>) -> Option<String>,
    shader: AssetId<Shader>,
    defs: &[ShaderDefVal],
    entry: &Option<Cow<'static, str>>,
    constants: &[(Cow<'static, str>, f64)],
) -> Option<Stage> {
    Some(Stage {
        shader: path(shader)?,
        defs: defs.to_vec(),
        entry: entry.as_ref().map(|e| e.to_string()),
        constants: constants.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
    })
}

fn layouts(layout: &[BindGroupLayoutDescriptor]) -> Vec<Layout> {
    layout
        .iter()
        .map(|l| Layout {
            label: l.label.to_string(),
            entries: l.entries.clone(),
        })
        .collect()
}

impl Recipe {
    /// The recipe of a render pipeline, or `None` when a shader has no path of its own.
    pub fn render(
        d: &RenderPipelineDescriptor,
        path: impl Fn(AssetId<Shader>) -> Option<String>,
    ) -> Option<Recipe> {
        let v = &d.vertex;
        Some(Recipe::Render {
            label: d.label.as_ref().map(|l| l.to_string()),
            layout: layouts(&d.layout),
            immediate_size: d.immediate_size,
            vertex: stage(&path, v.shader.id(), &v.shader_defs, &v.entry_point, &v.constants)?,
            buffers: v
                .buffers
                .iter()
                .map(|b| Buffer {
                    stride: b.array_stride,
                    step: b.step_mode,
                    attributes: b.attributes.clone(),
                })
                .collect(),
            primitive: d.primitive,
            depth_stencil: d.depth_stencil.clone(),
            multisample: d.multisample,
            fragment: match &d.fragment {
                Some(f) => Some((
                    stage(&path, f.shader.id(), &f.shader_defs, &f.entry_point, &f.constants)?,
                    f.targets.clone(),
                )),
                None => None,
            },
            zero_init: d.zero_initialize_workgroup_memory,
        })
    }

    /// The recipe of a compute pipeline, or `None` when its shader has no path of its own.
    pub fn compute(
        d: &ComputePipelineDescriptor,
        path: impl Fn(AssetId<Shader>) -> Option<String>,
    ) -> Option<Recipe> {
        Some(Recipe::Compute {
            label: d.label.as_ref().map(|l| l.to_string()),
            layout: layouts(&d.layout),
            immediate_size: d.immediate_size,
            stage: stage(&path, d.shader.id(), &d.shader_defs, &d.entry_point, &d.constants)?,
            zero_init: d.zero_initialize_workgroup_memory,
        })
    }

    /// Its bind group layouts as Bevy describes them (the same descriptors the game's give,
    /// so the bind group layout cache hands out the same layouts).
    pub fn layout_descriptors(&self) -> Vec<BindGroupLayoutDescriptor> {
        let (Recipe::Render { layout, .. } | Recipe::Compute { layout, .. }) = self;
        layout
            .iter()
            .map(|l| BindGroupLayoutDescriptor {
                label: Cow::Owned(l.label.clone()),
                entries: l.entries.clone(),
            })
            .collect()
    }

    /// Its stages' shaders, the vertex (or compute) one first.
    pub fn stages(&self) -> Vec<&Stage> {
        match self {
            Recipe::Render { vertex, fragment, .. } => {
                core::iter::once(vertex).chain(fragment.as_ref().map(|(f, _)| f)).collect()
            }
            Recipe::Compute { stage, .. } => vec![stage],
        }
    }

    fn key(&self) -> Option<Box<[u8]>> {
        serde_json::to_vec(self).ok().map(Vec::into_boxed_slice)
    }

    /// Whether it needs a device with ray queries (a bind group layout with an acceleration
    /// structure, or a stage with a def of [`RAY_QUERY_DEF_PREFIX`]): replayed only once
    /// [`PipelineManifest::admit_ray_queries`] says the device admitted them. Replay makes a recipe's bind group
    /// layouts before its validation scope, so on a device without the feature such a layout
    /// would be an error of the frame, not a stale entry.
    pub fn needs_ray_queries(&self) -> bool {
        let (Recipe::Render { layout, .. } | Recipe::Compute { layout, .. }) = self;
        let structure = layout.iter().flat_map(|l| &l.entries).any(|e| {
            matches!(e.ty, wgpu::BindingType::AccelerationStructure { .. })
        });
        let def = |d: &ShaderDefVal| {
            let name = match d {
                ShaderDefVal::Bool(n, _) | ShaderDefVal::Int(n, _) | ShaderDefVal::UInt(n, _) => n,
            };
            name.starts_with(RAY_QUERY_DEF_PREFIX)
        };
        structure || self.stages().iter().any(|s| s.defs.iter().any(def))
    }
}

/// Where one listed pipeline is.
enum Slot {
    Idle,
    Building,
    /// Built, with the shader modules it was built from (the game takes it only with the
    /// same modules: a shader replaced since makes it stale). Holding them keeps their
    /// addresses from being reused.
    Built(Pipeline, Vec<Module>),
    Failed,
}

/// One pipeline of the list.
pub struct Entry {
    pub recipe: Recipe,
    /// From the file (not first asked this run).
    listed: bool,
    meta: Mutex<Meta>,
    slot: Mutex<Slot>,
    changed: Condvar,
    /// A recipe that needs ray queries handed to the queue after the RT admission, idle then
    /// ([`PipelineManifest::admit_ray_queries`]): its outcome counts in [`RayStats`], once.
    released: AtomicBool,
    /// Its outcome counted.
    counted: AtomicBool,
}

/// A shader module, compared by address.
pub(crate) type Module = Arc<dyn core::any::Any + Send + Sync>;

fn same_modules(a: &[Module], b: &[Module]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| core::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b)))
}

#[derive(Clone, Copy)]
struct Meta {
    /// The last run that asked for it (this run's once `asked`).
    last_run: u32,
    /// Its place among the asks of that run.
    order: u32,
    asked: bool,
    retries: u8,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn same_pipeline(p: &Pipeline) -> Pipeline {
    match p {
        Pipeline::RenderPipeline(p) => Pipeline::RenderPipeline(p.clone()),
        Pipeline::ComputePipeline(p) => Pipeline::ComputePipeline(p.clone()),
        Pipeline::MeshPipeline(p) => Pipeline::MeshPipeline(p.clone()),
    }
}

impl Entry {
    fn new(recipe: Recipe, listed: bool, last_run: u32, order: u32) -> Self {
        Self {
            recipe,
            listed,
            meta: Mutex::new(Meta { last_run, order, asked: false, retries: 0 }),
            slot: Mutex::new(Slot::Idle),
            changed: Condvar::new(),
            released: AtomicBool::new(false),
            counted: AtomicBool::new(false),
        }
    }

    /// Marked as handed on after the admission where nothing has taken it yet (under its
    /// slot's lock, so that a game's ask is either before, and it is not released, or after);
    /// whether it was.
    fn release(&self) -> bool {
        let slot = lock(&self.slot);
        let idle = matches!(*slot, Slot::Idle);
        if idle {
            self.released.store(true, Relaxed);
        }
        idle
    }

    fn set(&self, slot: Slot) {
        *lock(&self.slot) = slot;
        self.changed.notify_all();
    }

    /// The list's pool takes it only while nothing else has.
    pub(crate) fn try_claim(self: &Arc<Self>) -> Option<Claim> {
        let mut slot = lock(&self.slot);
        matches!(*slot, Slot::Idle).then(|| {
            *slot = Slot::Building;
            Claim { entry: self.clone(), done: false }
        })
    }

    fn idle(&self) -> bool {
        matches!(*lock(&self.slot), Slot::Idle)
    }

    /// Its place in the list's queue: the latest run's first, then the order that run asked.
    fn queue_key(&self) -> (core::cmp::Reverse<u32>, u32) {
        let meta = lock(&self.meta);
        (core::cmp::Reverse(meta.last_run), meta.order)
    }
}

/// An entry being built by its holder; dropped unbuilt, it is free again.
pub(crate) struct Claim {
    entry: Arc<Entry>,
    done: bool,
}

impl Claim {
    pub(crate) fn built(mut self, pipeline: &Pipeline, modules: Vec<Module>) {
        self.entry.set(Slot::Built(same_pipeline(pipeline), modules));
        self.done = true;
    }

    pub(crate) fn failed(mut self) {
        self.entry.set(Slot::Failed);
        self.done = true;
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if !self.done {
            self.entry.set(Slot::Idle);
        }
    }
}

/// What a game pipeline's ask got.
pub(crate) enum Asked {
    /// Built from the list with the same modules.
    Ready(Pipeline),
    /// The asking task builds it (and hands it to the list).
    Build(Claim),
}

/// Counts of this run, for the log lines.
#[derive(Clone, Copy, Debug, Default)]
pub struct ManifestStats {
    /// Pipelines read from the file.
    pub listed: u32,
    /// Built by the list's pool, and failed there.
    pub replayed: u32,
    pub failed: u32,
    /// Game pipelines asked (render and compute), those handed over from the list, those
    /// in the list but built by the game's own task, and those not in the list.
    pub asked: u32,
    pub served: u32,
    pub claimed: u32,
    pub fresh: u32,
}

#[derive(Default)]
struct Queue {
    todo: VecDeque<Arc<Entry>>,
    /// Entries whose shaders are not all loaded, looked at again when shaders change.
    waiting: Vec<Arc<Entry>>,
    shaders_set: u64,
    /// Entries that need ray queries, held until [`PipelineManifest::admit_ray_queries`].
    held: Vec<Arc<Entry>>,
}

/// What became of the recipes that need ray queries in this run ([`Recipe::needs_ray_queries`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RayStats {
    /// Held at load, until the device admitted them (or for the whole run).
    pub held: u32,
    /// Handed to the list's pool once admitted.
    pub released: u32,
    /// Of those, built by the list's pool, failed there, taken over by the game's own task
    /// before the pool reached them, and given up waiting for their shaders.
    pub replayed: u32,
    pub failed: u32,
    pub claimed: u32,
    pub dropped: u32,
    /// The file was read (read with the counts under the queue's lock, which the releases
    /// take too).
    pub loaded: bool,
}

impl RayStats {
    /// Whether the file was read and every recipe handed on has its one outcome.
    pub fn complete(&self) -> bool {
        self.loaded && self.replayed + self.failed + self.claimed + self.dropped >= self.released
    }
}

/// The pipeline list of this run (module notes). Shared by `PipelineCache` and nvforever.
pub struct PipelineManifest {
    run: AtomicU32,
    entries: Mutex<HashMap<Box<[u8]>, Arc<Entry>>>,
    queue: Mutex<Queue>,
    loaded: AtomicBool,
    changed: AtomicBool,
    pub(crate) in_flight: AtomicU32,
    asks: AtomicU32,
    listed: AtomicU32,
    replayed: AtomicU32,
    failed: AtomicU32,
    asked: AtomicU32,
    served: AtomicU32,
    claimed: AtomicU32,
    fresh: AtomicU32,
    /// Recipes that need ray queries ([`Recipe::needs_ray_queries`]) are replayed: off until
    /// nvforever's RT effects were admitted on this device ([`Self::admit_ray_queries`]).
    ray_queries: AtomicBool,
    ray_held: AtomicU32,
    ray_released: AtomicU32,
    ray_replayed: AtomicU32,
    ray_failed: AtomicU32,
    ray_claimed: AtomicU32,
    ray_dropped: AtomicU32,
    /// NVForever (Metal): microseconds the render thread spent building the list's pipelines
    /// under loading screens (vendored `pipeline_cache.rs` `nvf_build_list_inline`).
    inline_us: core::sync::atomic::AtomicU64,
}

impl Default for PipelineManifest {
    fn default() -> Self {
        Self::new()
    }
}

impl PipelineManifest {
    pub fn new() -> Self {
        Self {
            run: AtomicU32::new(1),
            entries: Mutex::default(),
            queue: Mutex::default(),
            loaded: AtomicBool::new(false),
            changed: AtomicBool::new(false),
            in_flight: AtomicU32::new(0),
            asks: AtomicU32::new(0),
            listed: AtomicU32::new(0),
            replayed: AtomicU32::new(0),
            failed: AtomicU32::new(0),
            asked: AtomicU32::new(0),
            served: AtomicU32::new(0),
            claimed: AtomicU32::new(0),
            fresh: AtomicU32::new(0),
            ray_queries: AtomicBool::new(false),
            ray_held: AtomicU32::new(0),
            ray_released: AtomicU32::new(0),
            ray_replayed: AtomicU32::new(0),
            ray_failed: AtomicU32::new(0),
            ray_claimed: AtomicU32::new(0),
            ray_dropped: AtomicU32::new(0),
            inline_us: core::sync::atomic::AtomicU64::new(0),
        }
    }

    /// The device admitted nvforever's RT effects (their aid on, the feature there, every
    /// limit counted): recipes that need ray queries are built ahead from now on, those held
    /// at load handed to the queue. Before it, and in a run that never calls it, they stay
    /// listed and kept in the file but are never built ahead, because replay makes a recipe's
    /// layouts before its validation scope. Returns how many were handed on now; called again,
    /// none.
    pub fn admit_ray_queries(&self) -> u32 {
        let mut q = lock(&self.queue);
        if self.ray_queries.swap(true, Relaxed) {
            return 0;
        }
        let held = core::mem::take(&mut q.held);
        let n = held.iter().filter(|e| e.release()).count() as u32;
        q.todo.extend(held);
        q.todo.make_contiguous().sort_by_key(|e| e.queue_key());
        self.ray_released.fetch_add(n, Relaxed);
        n
    }

    /// The file's recipes held at load as needing ray queries in this run.
    pub fn held_back(&self) -> u32 {
        self.ray_held.load(Relaxed)
    }

    pub fn ray_stats(&self) -> RayStats {
        let _q = lock(&self.queue);
        RayStats {
            loaded: self.loaded.load(Relaxed),
            held: self.ray_held.load(Relaxed),
            released: self.ray_released.load(Relaxed),
            replayed: self.ray_replayed.load(Relaxed),
            failed: self.ray_failed.load(Relaxed),
            claimed: self.ray_claimed.load(Relaxed),
            dropped: self.ray_dropped.load(Relaxed),
        }
    }

    /// Take in what an earlier run saved (on a background thread; asks before it are kept).
    /// Returns the pipelines taken in; only the recent ones are queued to be built ahead
    /// ([`REBUILD_RUNS`], [`MAX_REBUILT`]).
    pub fn load(&self, bytes: &[u8]) -> u32 {
        let text = core::str::from_utf8(bytes).unwrap_or("");
        let mut lines = text.lines();
        let (Some(MAGIC), Some(made_by), Some(run)) = (lines.next(), lines.next(), lines.next())
        else {
            let _q = lock(&self.queue);
            self.loaded.store(true, Relaxed);
            return 0;
        };
        let run = run.strip_prefix("run ").and_then(|r| r.parse::<u32>().ok());
        let (true, Some(run)) = (made_by == producer(), run) else {
            let _q = lock(&self.queue);
            self.loaded.store(true, Relaxed);
            return 0;
        };
        let this_run = run + 1;
        let mut loaded = Vec::new();
        {
            let mut entries = lock(&self.entries);
            for line in lines {
                let Ok(saved) = serde_json::from_str::<Saved>(line) else { continue };
                let Some(key) = saved.p.key() else { continue };
                // Asked already this run (before the file was read): it stays as asked.
                if entries.contains_key(&key) {
                    continue;
                }
                let entry = Arc::new(Entry::new(saved.p, true, saved.r, saved.o));
                entries.insert(key, entry.clone());
                loaded.push(entry);
            }
            self.run.store(this_run, Relaxed);
        }
        let n = loaded.len() as u32;
        self.listed.store(n, Relaxed);
        // Built ahead: those asked in the last REBUILD_RUNS runs, at most MAX_REBUILT, the
        // latest run's first, each run's in the order they were asked (`order` counts within
        // one run, so sorting by it alone would interleave the runs).
        let last_run = |e: &Arc<Entry>| lock(&e.meta).last_run;
        loaded.retain(|e| this_run.saturating_sub(last_run(e)) <= REBUILD_RUNS);
        // The cap after the partition: the ordinary recipes built ahead are those a list without
        // any that trace rays would build (the latest MAX_REBUILT); those that trace rays take
        // only what room the ordinary ones leave, so they never displace one.
        let (mut rays, mut plain): (Vec<_>, Vec<_>) = loaded.into_iter().partition(|e| e.recipe.needs_ray_queries());
        plain.sort_by_key(|e| e.queue_key());
        plain.truncate(MAX_REBUILT);
        rays.sort_by_key(|e| e.queue_key());
        rays.truncate((MAX_REBUILT - plain.len()).max(RAY_RESERVE));
        {
            // Under the queue's lock: an admission at the same time either sees these held or
            // finds the flag set here.
            let mut q = lock(&self.queue);
            self.ray_held.store(rays.len() as u32, Relaxed);
            if self.ray_queries.load(Relaxed) {
                let released = rays.iter().filter(|e| e.release()).count() as u32;
                self.ray_released.fetch_add(released, Relaxed);
                q.todo.extend(rays);
                q.todo.extend(plain);
                q.todo.make_contiguous().sort_by_key(|e| e.queue_key());
            } else {
                q.held.extend(rays);
                q.todo.extend(plain);
            }
            // With the queue's lock held: `ray_stats` reads it with the releases.
            self.loaded.store(true, Relaxed);
        }
        n
    }

    /// The file to save: pruned and cut (module notes).
    pub fn to_bytes(&self) -> Vec<u8> {
        self.changed.store(false, Relaxed);
        let run = self.run.load(Relaxed);
        let mut kept: Vec<(Meta, Vec<u8>)> = lock(&self.entries)
            .values()
            .filter(|e| !matches!(*lock(&e.slot), Slot::Failed))
            .filter_map(|e| {
                let mut meta = *lock(&e.meta);
                if meta.asked {
                    meta.last_run = run;
                }
                (run.saturating_sub(meta.last_run) < KEEP_RUNS).then(|| {
                    let line = serde_json::to_vec(&SavedRef { r: meta.last_run, o: meta.order, p: &e.recipe });
                    (meta, line.unwrap_or_default())
                })
            })
            .collect();
        kept.sort_by_key(|(m, _)| (core::cmp::Reverse(m.last_run), m.order));
        let mut out = format!("{MAGIC}\n{}\nrun {run}\n", producer()).into_bytes();
        for (_, line) in kept {
            if line.is_empty() || out.len() + line.len() + 1 > MAX_BYTES {
                continue;
            }
            out.extend_from_slice(&line);
            out.push(b'\n');
        }
        out
    }

    /// Whether anything was asked for since the last save.
    pub fn changed(&self) -> bool {
        self.changed.load(Relaxed)
    }

    /// Milliseconds the render thread spent building the list's pipelines so far.
    pub fn inline_ms(&self) -> f64 {
        self.inline_us.load(Relaxed) as f64 / 1000.0
    }

    pub(crate) fn add_inline_time(&self, d: core::time::Duration) {
        self.inline_us.fetch_add(d.as_micros() as u64, Relaxed);
    }

    /// The list's entries left to try: what a loading screen waits for on Metal. Entries
    /// `next` found waiting for a shader are not counted until the loaded shaders
    /// change, so one this run never loads cannot hold a screen for good. The count is an upper
    /// bound: it also holds entries `next` has not looked at yet (their shaders may not be
    /// loaded), entries moved back from waiting when the shaders changed, and entries the game
    /// has built meanwhile; each leaves it when `next` reaches it. The overcount is bounded: the
    /// screen waits for this only while the list has time left under it
    /// (`NVF_LIST_SCREEN_BUDGET`, 3 s of the render thread's time), and nvf_play's
    /// `PIPELINE_CAP_SECS` ends a wait on pipelines that stops making progress.
    pub fn left_to_try(&self) -> usize {
        if !self.loaded() {
            return 0;
        }
        lock(&self.queue).todo.len()
    }

    /// Whether the file was read (or there was none).
    pub fn loaded(&self) -> bool {
        self.loaded.load(Relaxed)
    }

    pub fn stats(&self) -> ManifestStats {
        ManifestStats {
            listed: self.listed.load(Relaxed),
            replayed: self.replayed.load(Relaxed),
            failed: self.failed.load(Relaxed),
            asked: self.asked.load(Relaxed),
            served: self.served.load(Relaxed),
            claimed: self.claimed.load(Relaxed),
            fresh: self.fresh.load(Relaxed),
        }
    }

    /// The list's entries left to build or waiting for shaders.
    pub fn queued(&self) -> usize {
        let q = lock(&self.queue);
        q.todo.len() + q.waiting.len()
    }

    /// A game pipeline is asked: the list's pipeline when it was built from these modules,
    /// else the task builds it ([`Asked::Build`]); one the list's pool is building is waited
    /// for.
    pub(crate) fn ask(&self, recipe: Recipe, modules: &[Module]) -> Option<Asked> {
        self.asked.fetch_add(1, Relaxed);
        let key = recipe.key()?;
        let run = self.run.load(Relaxed);
        let entry = {
            let mut entries = lock(&self.entries);
            entries
                .entry(key)
                .or_insert_with(|| {
                    self.fresh.fetch_add(1, Relaxed);
                    Arc::new(Entry::new(recipe, false, run, u32::MAX))
                })
                .clone()
        };
        {
            let mut meta = lock(&entry.meta);
            if !meta.asked {
                meta.asked = true;
                meta.order = self.asks.fetch_add(1, Relaxed);
            }
        }
        self.changed.store(true, Relaxed);
        let mut slot = lock(&entry.slot);
        loop {
            match &*slot {
                Slot::Built(pipeline, built_from) if same_modules(built_from, modules) => {
                    if entry.listed {
                        self.served.fetch_add(1, Relaxed);
                    }
                    return Some(Asked::Ready(same_pipeline(pipeline)));
                }
                Slot::Building => {
                    slot = entry.changed.wait(slot).unwrap_or_else(PoisonError::into_inner);
                }
                _ => {
                    if entry.listed {
                        self.claimed.fetch_add(1, Relaxed);
                        if matches!(*slot, Slot::Idle) {
                            self.ray_outcome(&entry, &self.ray_claimed);
                        }
                    }
                    *slot = Slot::Building;
                    drop(slot);
                    return Some(Asked::Build(Claim { entry: entry.clone(), done: false }));
                }
            }
        }
    }

    /// Up to `room` entries whose shaders have all loaded, in order; entries the game has
    /// built meanwhile leave the queue. `resolvable` says whether a shader path has loaded.
    pub(crate) fn next(
        &self,
        room: usize,
        shaders_set: u64,
        resolvable: impl Fn(&str) -> bool,
    ) -> Vec<Arc<Entry>> {
        let mut out = Vec::new();
        if room == 0 || !self.loaded() {
            return out;
        }
        let mut q = lock(&self.queue);
        if q.shaders_set != shaders_set {
            q.shaders_set = shaders_set;
            let waiting = core::mem::take(&mut q.waiting);
            if !waiting.is_empty() {
                q.todo.extend(waiting);
                q.todo.make_contiguous().sort_by_key(|e| e.queue_key());
            }
        }
        let mut scanned = 0;
        while out.len() < room && scanned < 256 {
            let Some(entry) = q.todo.pop_front() else { break };
            scanned += 1;
            if !entry.idle() {
                continue;
            }
            // Allowed at load and taken back since: never replayed without the feature.
            if !self.ray_queries.load(Relaxed) && entry.recipe.needs_ray_queries() {
                continue;
            }
            if entry.recipe.stages().iter().all(|s| resolvable(&s.shader)) {
                out.push(entry);
            } else {
                q.waiting.push(entry);
            }
        }
        out
    }

    /// The list's pool could not build it yet (an import not loaded): wait for shaders.
    pub(crate) fn retry(&self, entry: Arc<Entry>) {
        let mut meta = lock(&entry.meta);
        meta.retries += 1;
        if meta.retries <= MAX_RETRIES {
            drop(meta);
            lock(&self.queue).waiting.push(entry);
        } else {
            self.ray_outcome(&entry, &self.ray_dropped);
        }
    }

    /// One outcome of a released recipe that traces rays, the first (a recipe given up waiting
    /// and later taken by the game counts once).
    fn ray_outcome(&self, entry: &Entry, counter: &AtomicU32) {
        if entry.released.load(Relaxed) && !entry.counted.swap(true, Relaxed) {
            counter.fetch_add(1, Relaxed);
        }
    }

    /// A game pipeline asked that cannot be listed (a shader without a path of its own).
    pub(crate) fn note_unlisted(&self) {
        self.asked.fetch_add(1, Relaxed);
    }

    pub(crate) fn note_replayed(&self, ok: bool, entry: &Entry) {
        if ok {
            self.replayed.fetch_add(1, Relaxed);
            self.ray_outcome(entry, &self.ray_replayed);
        } else {
            self.failed.fetch_add(1, Relaxed);
            self.ray_outcome(entry, &self.ray_failed);
        }
    }
}

#[derive(Deserialize)]
struct Saved {
    r: u32,
    o: u32,
    p: Recipe,
}

#[derive(Serialize)]
struct SavedRef<'a> {
    r: u32,
    o: u32,
    p: &'a Recipe,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe(label: &str, shader: &str) -> Recipe {
        Recipe::Compute {
            label: Some(label.into()),
            layout: vec![Layout {
                label: "group".into(),
                entries: vec![wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            }],
            immediate_size: 0,
            stage: Stage {
                shader: shader.into(),
                defs: vec![ShaderDefVal::UInt("N".into(), 3), "FLAG".into()],
                entry: None,
                constants: vec![("k".into(), 0.1)],
            },
            zero_init: true,
        }
    }

    #[test]
    fn a_recipe_round_trips_to_the_same_key() {
        let r = recipe("a", "shaders/a.wgsl");
        let line = serde_json::to_string(&r).unwrap();
        let back: Recipe = serde_json::from_str(&line).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.key(), r.key(), "the key the file gives is the key the game's ask gives");
    }

    #[test]
    fn a_saved_list_is_read_back_in_order_and_old_or_failed_ones_are_dropped() {
        let first = PipelineManifest::new();
        first.loaded.store(true, Relaxed);
        assert!(matches!(first.ask(recipe("b", "s/b"), &[]), Some(Asked::Build(_))));
        assert!(matches!(first.ask(recipe("a", "s/a"), &[]), Some(Asked::Build(_))));
        let Some(Asked::Build(claim)) = first.ask(recipe("bad", "s/bad"), &[]) else { panic!() };
        claim.failed();
        assert!(first.changed());
        let bytes = first.to_bytes();
        assert!(!first.changed());

        let second = PipelineManifest::new();
        assert_eq!(second.load(&bytes), 2, "the failed one is not kept");
        assert_eq!(second.run.load(Relaxed), 2);
        let next = second.next(10, 1, |_| true);
        let labels: Vec<_> = next
            .iter()
            .map(|e| match &e.recipe {
                Recipe::Compute { label, .. } => label.clone().unwrap(),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(labels, ["b", "a"], "in the order first asked");

        // Many runs later, never asked again: dropped.
        let mut bytes = second.to_bytes();
        for _ in 0..KEEP_RUNS {
            let later = PipelineManifest::new();
            later.load(&bytes);
            bytes = later.to_bytes();
        }
        assert_eq!(PipelineManifest::new().load(&bytes), 0);
    }

    #[test]
    fn only_pipelines_asked_in_recent_runs_are_built_ahead() {
        let first = PipelineManifest::new();
        first.loaded.store(true, Relaxed);
        first.ask(recipe("old", "s/old"), &[]);
        let mut bytes = first.to_bytes();
        // Runs that never ask for it again: listed all along, built ahead only at first.
        for later_run in 2..=REBUILD_RUNS + 2 {
            let later = PipelineManifest::new();
            assert_eq!(later.load(&bytes), 1, "still listed in run {later_run}");
            let ahead = later.queued();
            if later_run - 1 <= REBUILD_RUNS {
                assert_eq!(ahead, 1, "asked {} run(s) ago: built ahead", later_run - 1);
            } else {
                assert_eq!(ahead, 0, "asked {} runs ago: not built unasked", later_run - 1);
                // Asked again, it is matched as before.
                assert!(matches!(later.ask(recipe("old", "s/old"), &[]), Some(Asked::Build(_))));
                assert_eq!(later.stats().claimed, 1, "the listed entry, built by the game's task");
            }
            bytes = later.to_bytes();
        }
    }

    #[test]
    fn at_most_max_rebuilt_are_built_ahead_the_latest_first() {
        let first = PipelineManifest::new();
        first.loaded.store(true, Relaxed);
        for i in 0..MAX_REBUILT + 5 {
            first.ask(recipe(&format!("p{i}"), "s/p"), &[]);
        }
        let second = PipelineManifest::new();
        assert_eq!(second.load(&first.to_bytes()), (MAX_REBUILT + 5) as u32);
        assert_eq!(second.queued(), MAX_REBUILT);
    }

    #[test]
    fn recipes_that_trace_rays_never_displace_ordinary_ones_under_the_cap() {
        let first = PipelineManifest::new();
        first.loaded.store(true, Relaxed);
        for i in 0..MAX_REBUILT {
            first.ask(recipe(&format!("p{i}"), "s/p"), &[]);
        }
        let plain_only = first.to_bytes();
        // Asked last (so first in the old queue order): they would have pushed ordinary ones out.
        for i in 0..5 {
            first.ask(traced(&format!("t{i}"), true), &[]);
        }
        let labels = |m: &PipelineManifest| -> Vec<String> {
            // `next` looks at 256 entries a call at the most: called until the queue is empty.
            let mut v = Vec::new();
            loop {
                let got = m.next(usize::MAX, 1, |_| true);
                if got.is_empty() {
                    break;
                }
                v.extend(got.iter().map(|e| match &e.recipe {
                    Recipe::Compute { label, .. } => label.clone().unwrap(),
                    _ => unreachable!(),
                }));
            }
            v.sort();
            v
        };
        let without = PipelineManifest::new();
        without.load(&plain_only);
        let mixed = PipelineManifest::new();
        mixed.load(&first.to_bytes());
        assert_eq!(mixed.queued(), MAX_REBUILT);
        assert_eq!(mixed.admit_ray_queries(), 5, "the reserve beyond the cap: all five");
        let ordinary = |m: &PipelineManifest| -> Vec<String> { labels(m).into_iter().filter(|l| l.starts_with('p')).collect() };
        assert_eq!(ordinary(&mixed), labels(&without), "the same ordinary set as a list without them");
    }

    #[test]
    fn the_latest_runs_pipelines_are_built_first_each_run_in_its_order() {
        // A file of run 10: "old-0" and "old-1" asked first in run 8, "new-0" and "new-1"
        // in run 10. Each run counts its order from 0, so order alone would interleave them.
        let line = |label: &str, r: u32, o: u32| {
            serde_json::to_string(&SavedRef { r, o, p: &recipe(label, &format!("s/{label}")) }).unwrap()
        };
        let bytes = format!(
            "{MAGIC}\n{}\nrun 10\n{}\n{}\n{}\n{}\n",
            producer(),
            line("old-0", 8, 0),
            line("new-1", 10, 1),
            line("old-1", 8, 1),
            line("new-0", 10, 0)
        );
        let m = PipelineManifest::new();
        m.load(bytes.as_bytes());
        let labels = |entries: Vec<Arc<Entry>>| -> Vec<String> {
            entries
                .iter()
                .map(|e| match &e.recipe {
                    Recipe::Compute { label, .. } => label.clone().unwrap(),
                    _ => unreachable!(),
                })
                .collect()
        };
        assert_eq!(labels(m.next(10, 1, |p| p != "s/new-1")), ["new-0", "old-0", "old-1"]);
        assert_eq!(
            labels(m.next(10, 2, |_| true)),
            ["new-1"],
            "a waiting entry goes back in by the same order"
        );
    }

    #[test]
    fn another_producer_or_a_damaged_file_gives_an_empty_list() {
        let m = PipelineManifest::new();
        assert_eq!(m.load(b"NVF pipeline list 1\nbevy_render 0.0.0 wgpu 1\nrun 3\n{}\n"), 0);
        assert!(m.loaded());
        assert_eq!(PipelineManifest::new().load(b"\xff\xfe garbage"), 0);
        let good = PipelineManifest::new();
        good.ask(recipe("a", "s/a"), &[]);
        let mut bytes = good.to_bytes();
        bytes.extend_from_slice(b"{not json\n");
        assert_eq!(PipelineManifest::new().load(&bytes), 1, "a damaged line is skipped");
    }

    #[test]
    fn an_entry_is_claimed_once_and_free_again_when_dropped_unbuilt() {
        let m = PipelineManifest::new();
        let bytes = {
            let first = PipelineManifest::new();
            first.ask(recipe("a", "s/a"), &[]);
            first.to_bytes()
        };
        m.load(&bytes);
        let entry = m.next(1, 1, |_| true).pop().unwrap();
        let claim = entry.try_claim().unwrap();
        assert!(entry.try_claim().is_none(), "claimed once");
        drop(claim);
        assert!(entry.try_claim().is_some(), "free again when dropped unbuilt");
    }

    #[test]
    fn modules_are_the_same_only_by_address() {
        let a: Module = Arc::new(1u32);
        let b: Module = Arc::new(1u32);
        assert!(same_modules(&[a.clone()], &[a.clone()]));
        assert!(!same_modules(&[a.clone()], &[b]), "equal values, other modules");
        assert!(!same_modules(&[a.clone()], &[a.clone(), a]));
    }

    #[test]
    fn entries_wait_until_their_shaders_load() {
        let first = PipelineManifest::new();
        first.ask(recipe("a", "s/a"), &[]);
        first.ask(recipe("b", "s/b"), &[]);
        let m = PipelineManifest::new();
        m.load(&first.to_bytes());
        let got = m.next(10, 1, |p| p == "s/b");
        assert_eq!(got.len(), 1);
        assert!(m.next(10, 1, |_| true).is_empty(), "no shader set since: not looked at again");
        assert_eq!(m.next(10, 2, |_| true).len(), 1, "a shader was set: looked at again");
    }

    /// `recipe` with an acceleration structure in its layout, or with a def of the ray-query
    /// prefix (nvforever's RT effects).
    fn traced(label: &str, by_layout: bool) -> Recipe {
        let mut r = recipe(label, &format!("s/{label}"));
        let Recipe::Compute { layout, stage, .. } = &mut r else { unreachable!() };
        if by_layout {
            layout[0].entries.push(wgpu::BindGroupLayoutEntry {
                binding: 53,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
                count: None,
            });
        } else {
            stage.defs.push("NVF_RT_SPIKE".into());
        }
        r
    }

    #[test]
    fn a_recipe_needs_ray_queries_by_its_layout_or_its_defs() {
        assert!(!recipe("a", "s/a").needs_ray_queries());
        assert!(traced("l", true).needs_ray_queries(), "an acceleration structure");
        assert!(traced("d", false).needs_ray_queries(), "a def of the prefix");
        let mut rtgi = recipe("v", "s/v");
        let Recipe::Compute { stage, .. } = &mut rtgi else { unreachable!() };
        stage.defs.push("NVF_RTGI_VOLUME".into());
        assert!(!rtgi.needs_ray_queries(), "the bounce volume's def is not one");
    }

    #[test]
    fn ray_query_recipes_are_held_until_admitted_and_kept_in_the_file() {
        let first = PipelineManifest::new();
        first.ask(recipe("plain", "s/plain"), &[]);
        first.ask(traced("l", true), &[]);
        first.ask(traced("d", false), &[]);
        let bytes = first.to_bytes();

        let off = PipelineManifest::new();
        assert_eq!(off.load(&bytes), 3, "all listed");
        assert_eq!(off.held_back(), 2);
        assert_eq!(off.queued(), 1, "only the plain one is built ahead");
        let got = off.next(10, 1, |_| true);
        assert_eq!(got.len(), 1);
        assert!(!got[0].recipe.needs_ray_queries());
        assert_eq!(off.to_bytes().split(|b| *b == b'\n').filter(|l| !l.is_empty()).count(), 3 + 3, "header and three kept");

        let on = PipelineManifest::new();
        assert_eq!(on.load(&bytes), 3);
        assert_eq!(on.queued(), 1, "not admitted yet: held, whatever the aid");
        assert_eq!(on.admit_ray_queries(), 2, "admitted: the held ones handed on");
        assert_eq!(on.queued(), 3);
        assert_eq!(on.admit_ray_queries(), 0, "once");
        let stats = on.ray_stats();
        assert_eq!((stats.held, stats.released), (2, 2));

        let early = PipelineManifest::new();
        assert_eq!(early.admit_ray_queries(), 0, "admitted before the file was read");
        early.load(&bytes);
        assert_eq!((early.queued(), early.ray_stats().released), (3, 2), "then read: built ahead at once");
    }
}
