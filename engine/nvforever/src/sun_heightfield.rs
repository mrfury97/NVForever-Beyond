//! The sun heightfield (#2671, stage T0 of `terrain-shadows`): a world-aligned height map
//! of the landscape around the camera, kept up to date as the camera moves, the height
//! source for terrain shadows beyond the sun's cascades. Nothing here draws or binds it: a
//! later stage computes a shadow-height map S(x, y) from it on the GPU
//! ([`shadow_height_reference`] is the CPU reference for that).
//!
//! **Layout** [engineering choice, #2671 plan; game space, as every terrain module here]:
//! - [`SIDE`] × [`SIDE`] texels of [`TEXEL`] world units (512 × 256 = 131,072 units, 32 × 32
//!   cells of `fnv_world::CELL_SIZE` = 4,096). Texel (col, row) covers game x from
//!   `origin.x + col · TEXEL` and game y (north) from `origin.y + row · TEXEL`; row 0 is the
//!   southernmost, as the LAND grid's rows run south to north (`fnv_world::land::Land`).
//!   Bevy world space has x = game x, y = up and z = −game y (`world::bevy_to_game`), so a
//!   Bevy position (bx, by, bz) reads texel ((bx − origin.x) / TEXEL, (−bz − origin.y) /
//!   TEXEL) and compares by with the height there.
//! - Texel edges lie on multiples of [`TEXEL`] and cell edges (a cell is 16 texels), and the
//!   window moves by whole cells, so the map does not swim: it is placed around the
//!   camera's cell (16 cells west and south of it, 15 east and north) and moved only when
//!   the camera is more than [`RECENTRE_CELLS`] cells from its centre cell. On a move the
//!   cells kept are copied to their new place; only the new ones are loaded.
//! - [`HeightGrid`] takes the texel size and side as values (any multiple of the LAND
//!   spacing that divides a cell, any side that is a multiple of the texels per cell), so a
//!   later stage can add a finer inner level beside this one.
//!
//! **Heights** [documented: land.rs, land_surface.rs]: LAND heights, 33 × 33 vertices per
//! cell, 128 units apart (`land::SIDE`, `land::SPACING`), read with `LandParts::HEIGHTS`
//! through the world index as `lodgen.rs` (`GenJob::gather`) reads them. A texel holds the
//! **maximum** of the LAND vertices on its closed square (3 × 3 at 256 units, the edge
//! vertices shared with the neighbours): the stored surface is triangles over those
//! vertices (`land_surface::grid_height_at`), so this is exactly the highest point of the
//! stored surface over the texel, and a ridge one vertex wide is never lost
//! ([`downsample_max`]). No minimum or mean is kept: the shadow-height producer needs the
//! highest occluder per texel; its self-shadowing on slopes comes from the texel's extent,
//! which a second value would not remove (module tests; report to T1).
//!
//! The heights are the **stored** LAND, not the smoothed surface drawn near the camera
//! (#2149): the smoothed surface stays within `Surface::bound` of the stored triangles
//! (`land_surface::DEFAULT_MAX_DEVIATION` = 8 units by default, at most
//! `land_surface::MAX_BOUND` = 16) [documented: land_surface.rs module notes]. A texel's
//! value is at least the stored surface anywhere over it, so it is at least the drawn
//! surface minus that bound: it may sit at most 16 units (8 by default) under a smoothed
//! crest, and above the drawn ground wherever the ground inside the texel is not at its
//! highest point (by up to the relief inside one texel). The distant terrain drawn from the
//! game's own LOD meshes is simplified and may differ from LAND by more [hypothesis].
//!
//! **Object occluders** (Physical lighting, #6074): each cell's tile is raised by its Level-4
//! object LOD stand-ins ([`run_request`]), but never in the cells the sun's cascades reach
//! (#6482): the grid keeps the LAND tile beside the merged one, and a publication takes the
//! LAND alone in the cells an [`ObjectCut`] covers (docs/design/terrain-shadows.md).
//!
//! **The far map** (docs/design/far-shadows.md): a second heightfield of the same kind
//! ([`FarSunHeightfield`], [`far_spec`]): the near map's side, [`FAR_TEXEL_RATIO`] times its
//! texel (128 × 128 cells), moved past [`FAR_RECENTRE_CELLS`], its own loader thread and block
//! cache, raised by the object blocks in both lighting modes and published under an
//! [`ObjectRule`] that also keeps them within the blocks' drawn reach ([`far_object_rings`]).
//! Behind [`FarHeightfieldWanted`] (the Terrain shadows row alone); its publications log at
//! debug level, and one line once per build: `sun heightfield (far): built: span …`.
//!
//! **Placed statics** (docs/design/far-shadows.md §9): with the Terrain shadows row on
//! ([`StaticsWanted`]), the near map's cells are also raised by the full models of their
//! placed STAT and SCOL references (and their neighbours' reaching in), read from the records
//! on the loader threads ([`RecordSource::cell_statics_tiles`], [`rasterize_casters`]); those
//! not "visible when distant" are kept only within their drawn reach ([`ObjectRule::statics`],
//! [`statics_drawn_rings`]), all of them out of the cascades' cells. One line once per build:
//! `sun heightfield: statics: …`.
//!
//! **Validity**: a texel is valid only when its cell's LAND was read and has heights. A cell
//! with no LAND, not loaded yet, or outside the worldspace (no cell record in its grid) is
//! invalid: its heights are [`INVALID_HEIGHT`], far below any terrain, and `valid` is 0, so
//! a reader that forgets the mask sees no occluder rather than a wall at 0 or sea level.
//! Water is not terrain and is not read. Negative cell coordinates are handled with floor
//! division throughout (`fnv_world::cell_of`).
//!
//! **Loading** [engineering choice]: [`LOADER_THREADS`] thread(s) of their own at the lowest
//! priority (as the generated-LOD bakes, `lodgen::Baker`, and for the same reason: Bevy's
//! task pools are shared with pipeline compilation), nearest cells first. The main thread
//! takes at most [`RESULTS_PER_FRAME`] finished cells a frame (each a copy of 256 heights;
//! that bounds the taking of results, not the frame's cost: a recentring copies the grid,
//! a publication writes mip 0 or dirty cell patches in place and triggers GPU max-mip
//! generation, and the shadow producer then dispatches its whole map in one frame) and publishes at most once per [`PUBLISH_INTERVAL_SECS`] while cells keep arriving, and
//! at once when the last pending cell is in. Every request carries a generation, bumped
//! when the worldspace changes: results of an earlier worldspace are dropped, never shown.
//! Fast travel inside a worldspace moves the window; cells left outside it are dropped when
//! their results arrive. Interiors: nothing loaded, nothing kept (the loader stops and the
//! published map is emptied).
//!
//! **Output**: [`SunHeightfield`], a snapshot whose `version` is bumped only when its
//! contents change, whose `generation` is bumped on every emptying (a worldspace change,
//! always; an interior; switched off), so a reader can tell new heights of the same terrain
//! from another world's even when the emptying and the next publication fall in one update,
//! and a persistent `Rg32Float` image of it (R = height, G = 1 valid / 0 invalid), whose
//! mip 0 is updated in place via `queue.write_texture` (full or dirty cell sub-rectangles)
//! and whose max-height mip chain is rebuilt on the GPU when the version changes. `Rg32Float` is a core sampled format in WebGPU and
//! wgpu (sample type unfilterable float: read with `textureLoad` or a non-filtering sampler)
//! on every backend the game runs on (Vulkan by default, DX12 by `WGPU_BACKEND`; docs/dlss.md)
//! [documented: WebGPU texture format capabilities]. Height and validity in one texel make
//! one load per sample. It is bound to no pipeline yet.
//!
//! Everything is behind [`SunHeightfieldWanted`], false by default; `NVF_PLAY_DEBUG_SUN_HEIGHTFIELD=1`
//! turns it on. While false: no thread, no allocation, nothing per frame beyond the run
//! condition. Each publication logs `sun heightfield: origin (x,z) texel … side … valid …% min
//! … max … version … in … ms` (origin in game x, y; the time is the publication's own cost),
//! followed by the cells still pending and the time since the footprint was placed or moved.

use crate::world::{bevy_to_game, Streamer, WorldData};
use bevy::asset::{AssetId, RenderAssetUsages, StrongHandle};
use bevy::image::ImageSampler;
use bevy::light::CascadeShadowConfig;
use bevy::math::Affine3A;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{texture_2d, texture_storage_2d};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor,
    Extent3d, Origin3d, PipelineCache, ShaderStages, StorageTextureAccess, TexelCopyBufferLayout, TextureAspect, TextureDimension, TextureFormat, TextureId,
    TextureSampleType, TextureUsages, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{ExtractSchedule, RenderApp};
use fnv_esm::{LoadOrder, Schema};
use fnv_world::land::{load_land, LandParts, SIDE as LAND_SIDE, SPACING};
use fnv_world::{cell_of, WorldIndex, CELL_SIZE};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Instant;

/// World units per texel [engineering choice: two LAND vertex steps, 16 texels a cell].
pub const TEXEL: f32 = 256.0;
/// Texels per side [engineering choice: 32 × 32 cells, 131,072 units across].
pub const SIDE: usize = 512;
/// Finer heightfield resolution under Physical lighting [design]: one LAND vertex step per
/// texel (`128` units, 32 texels/cell) over the same 32 × 32 cell (`131,072`-unit) footprint,
/// halving slope bias and sharpening distant cliff/mesa/building shadow edges.
pub const PHYSICAL_TEXEL: f32 = 128.0;
pub const PHYSICAL_SIDE: usize = 1024;
/// Loader threads under Physical lighting (LAND + cached Level-4 object LOD block rasterization).
pub const PHYSICAL_LOADER_THREADS: usize = 2;
/// The window moves when the camera's cell is more than this many cells from its centre
/// cell (Chebyshev distance) [engineering choice: at least 11 cells, 45,056 units, of map
/// beyond the camera on every side, while a move happens at most every 4 cells].
pub const RECENTRE_CELLS: i32 = 4;
/// Finished cells taken per frame [engineering choice; each is a 256-height copy]. Only cells
/// with heights accepted into the window count; answers with no heights (no LAND, outside the
/// worldspace) and answers refused (another worldspace's, a cell the window left) cost no copy
/// and are taken beside them, up to [`RESULTS_SCANNED_PER_FRAME`] in all (review of the far
/// map, finding 3: refused answers counted against the 64 held a worldspace change or a fast
/// travel up for seconds behind the far map's thousands of quick empty answers).
pub const RESULTS_PER_FRAME: usize = 64;
/// The most loader answers looked at in a frame, refused and empty ones included [design].
pub const RESULTS_SCANNED_PER_FRAME: usize = 4_096;
/// While cells keep arriving, a publication at most this often (seconds) [engineering
/// choice; each uploads dirty mip-0 patches, rebuilds GPU max-mips, and re-marches].
pub const PUBLISH_INTERVAL_SECS: f32 = 0.5;
/// Threads reading LAND [engineering choice: one, at the lowest priority].
pub const LOADER_THREADS: usize = 1;
/// The far map's texel as a multiple of the near map's, in both lighting modes, its side the
/// near map's: 1,024 units (display value) or 512 (Physical), 128 cells across
/// (docs/design/far-shadows.md §4) [design: the receivers find the far map from the near
/// map's uniform alone].
pub const FAR_TEXEL_RATIO: u32 = 4;
/// The far window moves when the camera's cell is more than this many cells from its centre
/// cell [design: the camera stays at least 55 cells, 225,280 units, from the far map's edge (63 cells east and north of the centre cell less 8)].
pub const FAR_RECENTRE_CELLS: i32 = 8;
/// Threads reading the far map's cells [design: one, at the lowest priority].
pub const FAR_LOADER_THREADS: usize = 1;
/// Squares the far map's block cache keeps [design: its 128 × 128-cell window touches at most
/// 33 × 33 = 1,089 Level-4 squares; at 4 or 8 texels a cell a square is 16² or 32² heights].
pub const FAR_LOD_BLOCK_CACHE_SQUARES: usize = 1_200;
/// A placed static casts into the maps only when its placed bounds are at least this tall
/// ... (docs/design/far-shadows.md §9) [design: about 3.7 m at 70 units a metre; clutter,
/// signs and small rocks cast nothing at 128- to 1,024-unit texels that the cascades do not
/// already draw near the camera] ...
pub const STATICS_MIN_HEIGHT: f32 = 256.0;
/// ... and at least this wide along one horizontal axis [design: poles, posts, fences and
/// thin signs would cast a stripe a whole texel wide].
pub const STATICS_MIN_WIDTH: f32 = 256.0;
/// The statics' model cache holds at most this many triangles; past it the least-recently-used
/// models are evicted [design: 1,000,000 indexed triangles, ~20 MiB].
pub const STATICS_MODEL_CACHE_TRIS: usize = 1_000_000;
/// Conservative margin (game units) subtracted from [`STATICS_MIN_HEIGHT`] /
/// [`STATICS_MIN_WIDTH`] when pre-filtering placed statics against ESM `OBND` bounds before
/// reading their `.nif` [design: `OBND` stores integer `i16` bounds, so rounding can be a
/// couple of units below the mesh's exact extent; exact solid mesh bounds are checked once
/// the mesh is loaded].
const STATICS_OBND_MARGIN: f32 = 4.0;
/// Safety bound on parent-chain depth in [`nif_indexed_with`] (matches
/// `nvf_assets::nif_spawn::shape_props`).
const NIF_PARENT_CAP: usize = 512;
/// The statics' model cache holds at most this many models [design: a bound on its entries,
/// models without triangles included].
pub const STATICS_MODELS: usize = 16_384;
/// The bases' answers kept (a STAT's or SCOL's model, or none); past it they start over
/// [design: a worldspace's distinct bases, with room; about 100 bytes each].
pub const STATICS_BASES: usize = 65_536;
/// The statics' per-cell caster lists kept; past it the lists start over [design: the near
/// window's 32 × 32 cells and their neighbours, 34 × 34 = 1,156, with room].
pub const STATICS_LIST_CELLS: usize = 2_048;
/// Grid steps from the camera's cell the loaded cells reach (the 5 × 5 loaded grid)
/// [documented: world.rs streams the 5 × 5 cells around the camera's cell by default].
pub const LOADED_RINGS: i32 = 2;
/// Height of an invalid texel: no terrain is anywhere near it, and it is finite, so a
/// march subtracting distances from it stays finite (no infinities in shaders).
pub const INVALID_HEIGHT: f32 = -1.0e30;
/// The published image's format: R height, G validity (1 or 0).
pub const IMAGE_FORMAT: TextureFormat = TextureFormat::Rg32Float;

/// A cell's grid square (game x, y steps of `CELL_SIZE`).
pub type Cell = (i32, i32);

/// Where a cell of the window stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellState {
    /// Asked for, not answered yet: invalid.
    Pending,
    /// Loaded without near-only statics (valid heights kept in place), awaiting an upgraded
    /// load with near-only statics included.
    Upgrading,
    /// No LAND or no heights there (or outside the worldspace): invalid for good.
    Empty,
    /// Its heights are in.
    Loaded,
}

/// Per-cell `(min, max)` bounds for each publishable layer so [`HeightGrid::stats_for_rule`]
/// computes `(valid_texels, min, max)` in O(`cells²`) without scanning or copying `side²` texels.
#[derive(Clone, Copy, Debug)]
struct CellStats {
    land: (f32, f32),
    objects: (f32, f32),
    all: (f32, f32),
}

impl Default for CellStats {
    fn default() -> CellStats {
        CellStats { land: (0.0, 0.0), objects: (0.0, 0.0), all: (0.0, 0.0) }
    }
}

fn slice_min_max(vals: &[f32]) -> (f32, f32) {
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for &v in vals {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if lo <= hi { (lo, hi) } else { (0.0, 0.0) }
}

/// The texel window and its contents (module notes).
pub struct HeightGrid {
    texel: f32,
    side: usize,
    /// LAND vertex steps per texel.
    step: usize,
    /// Texels per cell side.
    per_cell: usize,
    /// Cells per window side.
    cells: usize,
    /// The window's south-west cell; `None` until placed.
    origin_cell: Option<Cell>,
    heights: Vec<f32>,
    /// The LAND heights alone, without the object occluders merged into `heights`
    /// ([`run_request`]); equal to `heights` wherever no occluder rose above LAND.
    land: Vec<f32>,
    valid: Vec<u8>,
    state: Vec<CellState>,
    /// Per cell: its tile was raised by object occluders (`land` differs from `heights`).
    raised: Vec<bool>,
    /// The heights without the placed statics that are drawn only near the camera (LAND,
    /// the object LOD blocks and the "visible when distant" statics: docs/design/far-shadows.md
    /// §9); empty until a cell whose statics raised it arrives (`split`).
    objects: Vec<f32>,
    /// Per cell: `objects` differs from `heights` there.
    split: Vec<bool>,
    /// Per cell: loaded with near-only statics included (`Request::near_statics`).
    near_loaded: Vec<bool>,
    /// Per cell: `(min, max)` per layer for fast O(`cells²`) publication stats.
    cell_stats: Vec<CellStats>,
    /// True after placement, window shift (`move_to`), or `clear`: next publish uploads full mip 0.
    full_dirty: bool,
    /// Cell slots modified since the last [`HeightGrid::mark_published`] (when `!full_dirty`).
    dirty_slots: Vec<usize>,
    /// Contents (or the origin) changed since the last [`HeightGrid::mark_published`].
    changed: bool,
    /// The window moves when the camera's cell is more than this many cells from its centre
    /// ([`RECENTRE_CELLS`]; the far map's [`FAR_RECENTRE_CELLS`]).
    recentre: i32,
}

impl HeightGrid {
    /// A window of `side` × `side` texels of `texel` units. `texel` must be a whole number
    /// of LAND vertex steps that divides a cell; `side` a multiple of the texels per cell.
    pub fn new(texel: f32, side: usize) -> HeightGrid {
        let step = (texel / SPACING).round() as usize;
        assert!(step >= 1 && (step as f32 * SPACING - texel).abs() < 1e-3, "texel {texel} is not a whole number of LAND steps");
        assert_eq!((LAND_SIDE - 1) % step, 0, "texel {texel} does not divide a cell");
        let per_cell = (LAND_SIDE - 1) / step;
        assert_eq!(side % per_cell, 0, "side {side} is not a whole number of cells");
        let cells = side / per_cell;
        HeightGrid {
            texel,
            side,
            step,
            per_cell,
            cells,
            origin_cell: None,
            heights: vec![INVALID_HEIGHT; side * side],
            land: vec![INVALID_HEIGHT; side * side],
            valid: vec![0; side * side],
            state: vec![CellState::Pending; cells * cells],
            raised: vec![false; cells * cells],
            objects: Vec::new(),
            split: vec![false; cells * cells],
            near_loaded: vec![false; cells * cells],
            cell_stats: vec![CellStats::default(); cells * cells],
            full_dirty: true,
            dirty_slots: Vec::new(),
            changed: false,
            recentre: RECENTRE_CELLS,
        }
    }

    /// The same grid moving when the camera is more than `cells` cells from its centre.
    pub fn with_recentre(mut self, cells: i32) -> HeightGrid {
        self.recentre = cells.max(0);
        self
    }

    /// Cells per window side.
    pub fn cells(&self) -> usize {
        self.cells
    }

    pub fn texel(&self) -> f32 {
        self.texel
    }

    pub fn side(&self) -> usize {
        self.side
    }

    /// LAND vertex steps per texel (for [`downsample_max`]).
    pub fn step(&self) -> usize {
        self.step
    }

    /// Game x, y of texel (0, 0)'s south-west corner; `None` until placed.
    pub fn origin(&self) -> Option<Vec2> {
        self.origin_cell.map(|(x, y)| Vec2::new(x as f32 * CELL_SIZE, y as f32 * CELL_SIZE))
    }

    /// The cell the window is centred on.
    pub fn centre(&self) -> Option<Cell> {
        let half = (self.cells / 2) as i32;
        self.origin_cell.map(|(x, y)| (x + half, y + half))
    }

    #[cfg_attr(not(test), allow(dead_code))] // published through `heights_cut` since #6482
    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    pub fn valid(&self) -> &[u8] {
        &self.valid
    }

    fn slot(&self, cell: Cell) -> Option<usize> {
        self.slot_in(self.origin_cell?, cell)
    }

    /// The slot of `cell` in a window whose south-west cell is `origin`.
    fn slot_in(&self, (ox, oy): Cell, (x, y): Cell) -> Option<usize> {
        let (dx, dy) = (x - ox, y - oy);
        let n = self.cells as i32;
        ((0..n).contains(&dx) && (0..n).contains(&dy)).then(|| (dy * n + dx) as usize)
    }

    fn cell_of_slot(&self, origin: Cell, slot: usize) -> Cell {
        (origin.0 + (slot % self.cells) as i32, origin.1 + (slot / self.cells) as i32)
    }

    /// Index of the first texel of each of the cell's texel rows, south to north.
    fn rows_of_slot(&self, slot: usize) -> impl Iterator<Item = usize> + '_ {
        let (cx, cy) = (slot % self.cells, slot / self.cells);
        (0..self.per_cell).map(move |r| (cy * self.per_cell + r) * self.side + cx * self.per_cell)
    }

    /// The texel holding game position (`x`, `y`), if inside the window.
    #[cfg_attr(not(test), allow(dead_code))] // for the shadow-height producer (#2671 T1)
    pub fn texel_index(&self, x: f32, y: f32) -> Option<usize> {
        let o = self.origin()?;
        let (fx, fy) = (((x - o.x) / self.texel).floor(), ((y - o.y) / self.texel).floor());
        let n = self.side as f32;
        ((0.0..n).contains(&fx) && (0.0..n).contains(&fy)).then(|| fy as usize * self.side + fx as usize)
    }

    /// Follow the camera's cell `at`: place the window around it, or move it there when
    /// `at` is more than [`RECENTRE_CELLS`] cells (the grid's own count,
    /// [`HeightGrid::with_recentre`]) from the centre. True when it was placed or moved (new
    /// cells are pending).
    pub fn follow(&mut self, at: Cell) -> bool {
        let half = (self.cells / 2) as i32;
        if self.centre().is_some_and(|c| (at.0 - c.0).abs().max((at.1 - c.1).abs()) <= self.recentre) {
            return false;
        }
        self.move_to((at.0 - half, at.1 - half));
        true
    }

    /// Put the window's south-west cell at `origin`, keeping what overlaps.
    fn move_to(&mut self, origin: Cell) {
        let n = self.side * self.side;
        let mut heights = vec![INVALID_HEIGHT; n];
        let mut land = vec![INVALID_HEIGHT; n];
        let mut valid = vec![0u8; n];
        let mut state = vec![CellState::Pending; self.cells * self.cells];
        let mut raised = vec![false; self.cells * self.cells];
        let mut split = vec![false; self.cells * self.cells];
        let mut near_loaded = vec![false; self.cells * self.cells];
        let mut cell_stats = vec![CellStats::default(); self.cells * self.cells];
        let mut objects = if self.objects.is_empty() { Vec::new() } else { vec![INVALID_HEIGHT; n] };
        if let Some(old) = self.origin_cell {
            let per = self.per_cell;
            for (slot, &st) in self.state.iter().enumerate() {
                if st == CellState::Pending {
                    continue;
                }
                let Some(to) = self.slot_in(origin, self.cell_of_slot(old, slot)) else { continue };
                // An in-flight upgrade keeps its valid heights; if the cell still needs
                // near-only statics after the shift, `upgrade_near_statics` re-queues it.
                state[to] = if st == CellState::Upgrading { CellState::Loaded } else { st };
                raised[to] = self.raised[slot];
                split[to] = self.split[slot];
                near_loaded[to] = self.near_loaded[slot];
                cell_stats[to] = self.cell_stats[slot];
                for (from, dst) in self.rows_of_slot(slot).zip(self.rows_of_slot(to)) {
                    heights[dst..dst + per].copy_from_slice(&self.heights[from..from + per]);
                    land[dst..dst + per].copy_from_slice(&self.land[from..from + per]);
                    valid[dst..dst + per].copy_from_slice(&self.valid[from..from + per]);
                    if !objects.is_empty() {
                        objects[dst..dst + per].copy_from_slice(&self.objects[from..from + per]);
                    }
                }
            }
        }
        self.objects = objects;
        self.split = split;
        self.near_loaded = near_loaded;
        self.cell_stats = cell_stats;
        self.full_dirty = true;
        self.dirty_slots.clear();
        self.origin_cell = Some(origin);
        self.heights = heights;
        self.land = land;
        self.valid = valid;
        self.state = state;
        self.raised = raised;
        self.changed = true;
    }

    /// The window's cells not answered yet (including in-flight near-statics upgrades),
    /// nearest the centre first.
    pub fn pending_cells(&self) -> Vec<Cell> {
        let (Some(origin), Some(c)) = (self.origin_cell, self.centre()) else { return Vec::new() };
        let mut out: Vec<Cell> = self
            .state
            .iter()
            .enumerate()
            .filter(|(_, &s)| matches!(s, CellState::Pending | CellState::Upgrading))
            .map(|(i, _)| self.cell_of_slot(origin, i))
            .collect();
        out.sort_by_key(|&(x, y)| {
            let (dx, dy) = (x - c.0, y - c.1);
            (dx.abs().max(dy.abs()), dx * dx + dy * dy, y, x)
        });
        out
    }

    /// Cells of the window not answered yet (including in-flight near-statics upgrades).
    pub fn pending(&self) -> usize {
        self.state.iter().filter(|&&s| matches!(s, CellState::Pending | CellState::Upgrading)).count()
    }

    /// Mark any loaded cell that `rule` publishes with [`Layer::All`] and that has not yet
    /// loaded its near-only statics as [`CellState::Upgrading`] (keeping its valid heights
    /// visible until the upgraded tile arrives), returning those cells nearest-first.
    pub fn upgrade_near_statics(&mut self, rule: ObjectRule) -> Vec<Cell> {
        let (Some(origin), Some(c)) = (self.origin_cell, self.centre()) else { return Vec::new() };
        if !rule.wants_near_statics() {
            return Vec::new();
        }
        let mut out = Vec::new();
        match rule.statics {
            Some(s) => {
                for dy in -s.rings..=s.rings {
                    for dx in -s.rings..=s.rings {
                        let cell = (s.at.0 + dx, s.at.1 + dy);
                        let Some(slot) = self.slot_in(origin, cell) else { continue };
                        if self.state[slot] == CellState::Loaded && !self.near_loaded[slot] && rule.layer(cell) == Layer::All {
                            self.state[slot] = CellState::Upgrading;
                            out.push(cell);
                        }
                    }
                }
            }
            None => {
                for slot in 0..self.state.len() {
                    if self.state[slot] == CellState::Loaded && !self.near_loaded[slot] {
                        let cell = self.cell_of_slot(origin, slot);
                        if rule.layer(cell) == Layer::All {
                            self.state[slot] = CellState::Upgrading;
                            out.push(cell);
                        }
                    }
                }
            }
        }
        out.sort_by_key(|&(x, y)| {
            let (dx, dy) = (x - c.0, y - c.1);
            (dx.abs().max(dy.abs()), dx * dx + dy * dy, y, x)
        });
        out
    }

    /// Take a cell's answer: its downsampled tile (`per_cell²` heights, rows south to
    /// north), or `None` for no LAND. False (and nothing changes) when the cell is not in
    /// the window or not pending.
    #[cfg_attr(not(test), allow(dead_code))] // the loader uses `apply_layers` since the statics
    pub fn apply(&mut self, cell: Cell, tile: Option<&[f32]>) -> bool {
        self.apply_tiles(cell, tile, None)
    }

    /// [`HeightGrid::apply`] with the cell's LAND-only tile beside it (`land`, the same
    /// size), when object occluders raised `tile` above LAND ([`CellResult::land`]).
    #[cfg_attr(not(test), allow(dead_code))] // the loader uses `apply_layers` since the statics
    pub fn apply_tiles(&mut self, cell: Cell, tile: Option<&[f32]>, land: Option<&[f32]>) -> bool {
        self.apply_layers(cell, tile, land, None)
    }

    /// [`HeightGrid::apply_tiles`] with the cell's tile without its near-only statics beside it
    /// (`objects`, the same size), when those statics raised `tile` ([`CellResult::objects`]).
    pub fn apply_layers(&mut self, cell: Cell, tile: Option<&[f32]>, land: Option<&[f32]>, objects: Option<&[f32]>) -> bool {
        self.apply_layers_with(cell, tile, land, objects, true)
    }

    /// [`HeightGrid::apply_layers`], recording whether near-only statics were included in the
    /// load (`near_statics`). An [`CellState::Upgrading`] slot ignores results without them.
    pub fn apply_layers_with(&mut self, cell: Cell, tile: Option<&[f32]>, land: Option<&[f32]>, objects: Option<&[f32]>, near_statics: bool) -> bool {
        let Some(slot) = self.slot(cell) else { return false };
        match self.state[slot] {
            CellState::Pending => {}
            CellState::Upgrading if near_statics => {}
            _ => return false,
        }
        let Some(tile) = tile.filter(|t| t.len() == self.per_cell * self.per_cell) else {
            self.state[slot] = CellState::Empty;
            self.near_loaded[slot] = near_statics;
            return true;
        };
        let land = land.filter(|l| l.len() == tile.len());
        let objects = objects.filter(|o| o.len() == tile.len() && land.is_some());
        if objects.is_some() && self.objects.is_empty() {
            self.objects = vec![INVALID_HEIGHT; self.side * self.side];
        }
        let per = self.per_cell;
        let (cx, cy) = (slot % self.cells, slot / self.cells);
        for (r, src) in tile.chunks_exact(per).enumerate() {
            let dst = (cy * per + r) * self.side + cx * per;
            self.heights[dst..dst + per].copy_from_slice(src);
            self.land[dst..dst + per].copy_from_slice(land.map_or(src, |l| &l[r * per..(r + 1) * per]));
            if let Some(o) = objects {
                self.objects[dst..dst + per].copy_from_slice(&o[r * per..(r + 1) * per]);
            }
            self.valid[dst..dst + per].fill(1);
        }
        let all_mm = slice_min_max(tile);
        let land_mm = land.map_or(all_mm, slice_min_max);
        let objects_mm = objects.map_or(all_mm, slice_min_max);
        self.cell_stats[slot] = CellStats { land: land_mm, objects: objects_mm, all: all_mm };
        self.state[slot] = CellState::Loaded;
        self.raised[slot] = land.is_some();
        self.split[slot] = objects.is_some();
        self.near_loaded[slot] = near_statics;
        if !self.full_dirty {
            self.dirty_slots.push(slot);
        }
        self.changed = true;
        true
    }

    /// Valid texels, and the lowest and highest valid height under `rule` (0, 0 when none),
    /// computed in O(`cells²`) from per-cell bounds without copying `side²` texels.
    pub fn stats_for_rule(&self, rule: ObjectRule) -> (usize, f32, f32) {
        let Some(origin) = self.origin_cell else { return (0, 0.0, 0.0) };
        let cell_texels = self.per_cell * self.per_cell;
        let mut valid_texels = 0usize;
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for (slot, &st) in self.state.iter().enumerate() {
            if !matches!(st, CellState::Loaded | CellState::Upgrading) {
                continue;
            }
            // Assumes a loaded cell has no invalid texel (a tile is applied whole), where
            // `height_stats` counts them one by one.
            valid_texels += cell_texels;
            let cs = self.cell_stats[slot];
            let (clo, chi) = if !self.raised[slot] {
                cs.all
            } else {
                match self.layer_of(rule, origin, slot) {
                    Layer::Land => cs.land,
                    Layer::Objects => cs.objects,
                    Layer::All => cs.all,
                }
            };
            lo = lo.min(clo);
            hi = hi.max(chi);
        }
        if valid_texels == 0 { (0, 0.0, 0.0) } else { (valid_texels, lo, hi) }
    }

    /// The height slice to publish for `slot` under `rule`.
    fn layer_slice(&self, rule: ObjectRule, origin: Cell, slot: usize) -> &[f32] {
        if !self.raised[slot] {
            return &self.heights;
        }
        match self.layer_of(rule, origin, slot) {
            Layer::Land => &self.land,
            Layer::Objects => &self.objects,
            Layer::All => &self.heights,
        }
    }

    /// Pack mip 0 (`Rg32Float`, `side² × 8` bytes, rows south to north) directly under `rule`
    /// without cloning `side²` heights or building a CPU mip pyramid.
    pub fn pack_mip0_for_rule(&self, rule: ObjectRule) -> Vec<u8> {
        let n = self.side * self.side;
        let mut out = vec![0u8; n * 8];
        for (i, (&h, &v)) in self.heights.iter().zip(&self.valid).enumerate() {
            let dst = i * 8;
            out[dst..dst + 4].copy_from_slice(&h.to_le_bytes());
            out[dst + 4..dst + 8].copy_from_slice(&(if v != 0 { 1.0f32 } else { 0.0 }).to_le_bytes());
        }
        let Some(origin) = self.origin_cell else { return out };
        if rule == ObjectRule::default() {
            return out;
        }
        let per = self.per_cell;
        for slot in (0..self.raised.len()).filter(|&s| self.raised[s]) {
            let from = match self.layer_of(rule, origin, slot) {
                Layer::Land => &self.land,
                Layer::Objects => &self.objects,
                Layer::All => continue,
            };
            for row in self.rows_of_slot(slot) {
                for k in 0..per {
                    let dst = (row + k) * 8;
                    out[dst..dst + 4].copy_from_slice(&from[row + k].to_le_bytes());
                }
            }
        }
        out
    }

    /// Pack one cell `slot`'s `per_cell × per_cell` mip-0 patch (`Rg32Float`, `per_cell² × 8`
    /// bytes) under `rule` for `queue.write_texture`.
    fn pack_cell_patch(&self, slot: usize, rule: ObjectRule) -> Option<CellPatch> {
        let origin = self.origin_cell?;
        let per = self.per_cell;
        let (cx, cy) = (slot % self.cells, slot / self.cells);
        let from = self.layer_slice(rule, origin, slot);
        let mut data = vec![0u8; per * per * 8];
        let mut dst = 0usize;
        for row in self.rows_of_slot(slot) {
            for k in 0..per {
                data[dst..dst + 4].copy_from_slice(&from[row + k].to_le_bytes());
                let vf = if self.valid[row + k] != 0 { 1.0f32 } else { 0.0 };
                data[dst + 4..dst + 8].copy_from_slice(&vf.to_le_bytes());
                dst += 8;
            }
        }
        Some(CellPatch { x: (cx * per) as u32, y: (cy * per) as u32, data })
    }

    /// Deduplicated list of cell slots whose published mip-0 texels changed since the last
    /// publication (newly loaded slots plus raised slots whose layer changed from `old_rule` to
    /// `new_rule`).
    fn dirty_cells_for_rule(&self, old_rule: ObjectRule, new_rule: ObjectRule) -> Vec<usize> {
        let mut slots = self.dirty_slots.clone();
        if old_rule != new_rule {
            if let Some(origin) = self.origin_cell {
                for slot in 0..self.raised.len() {
                    if self.raised[slot] && self.layer_of(old_rule, origin, slot) != self.layer_of(new_rule, origin, slot) {
                        slots.push(slot);
                    }
                }
            }
        }
        slots.sort_unstable();
        slots.dedup();
        slots
    }

    /// Valid texels, and the lowest and highest valid height (0, 0 when none).
    #[cfg_attr(not(test), allow(dead_code))] // published through `heights_cut` since #6482
    pub fn stats(&self) -> (usize, f32, f32) {
        height_stats(&self.heights, &self.valid)
    }

    /// The heights to publish, into `out`: [`HeightGrid::heights`], except that every cell
    /// `cut` covers holds its LAND heights alone, without the object occluders (#6482:
    /// the cascades already shade the objects there).
    #[cfg_attr(not(test), allow(dead_code))] // published through `heights_rule` since the far map
    pub fn heights_cut(&self, cut: Option<ObjectCut>, out: &mut Vec<f32>) {
        self.heights_rule(ObjectRule { cut, ..ObjectRule::default() }, out);
    }

    /// The heights to publish under `rule`, into `out`: [`HeightGrid::heights`], except that
    /// every cell the rule leaves without objects ([`ObjectRule::land_only`]) holds its LAND
    /// heights alone, and every cell the rule leaves without its near-only statics
    /// ([`Layer::Objects`]) holds its heights without them.
    pub fn heights_rule(&self, rule: ObjectRule, out: &mut Vec<f32>) {
        out.clear();
        out.extend_from_slice(&self.heights);
        let Some(origin) = self.origin_cell else { return };
        if rule == ObjectRule::default() {
            return;
        }
        let per = self.per_cell;
        for slot in (0..self.raised.len()).filter(|&s| self.raised[s]) {
            let from = match self.layer_of(rule, origin, slot) {
                Layer::Land => &self.land,
                Layer::Objects => &self.objects,
                Layer::All => continue,
            };
            for row in self.rows_of_slot(slot) {
                out[row..row + per].copy_from_slice(&from[row..row + per]);
            }
        }
    }

    /// The layer `rule` publishes for the cell in `slot` (window south-west cell `origin`):
    /// [`ObjectRule::layer`], with [`Layer::Objects`] the whole tile where the cell has no
    /// near-only statics.
    fn layer_of(&self, rule: ObjectRule, origin: Cell, slot: usize) -> Layer {
        match rule.layer(self.cell_of_slot(origin, slot)) {
            Layer::Objects if !self.split[slot] || self.objects.is_empty() => Layer::All,
            layer => layer,
        }
    }

    /// Whether publishing with cut `b` instead of `a` changes any height: a cell raised by
    /// object occluders is covered by one and not the other.
    #[cfg_attr(not(test), allow(dead_code))] // compared through `rule_differs` since the far map
    pub fn cut_differs(&self, a: Option<ObjectCut>, b: Option<ObjectCut>) -> bool {
        self.rule_differs(ObjectRule { cut: a, ..ObjectRule::default() }, ObjectRule { cut: b, ..ObjectRule::default() })
    }

    /// Whether publishing with rule `b` instead of `a` changes any height: a cell raised by
    /// object occluders keeps them under one and not the other.
    pub fn rule_differs(&self, a: ObjectRule, b: ObjectRule) -> bool {
        let Some(origin) = self.origin_cell else { return false };
        a != b && (0..self.raised.len()).any(|s| self.raised[s] && self.layer_of(a, origin, s) != self.layer_of(b, origin, s))
    }

    /// Whether contents or origin changed since the last publication.
    pub fn changed(&self) -> bool {
        self.changed
    }

    pub fn mark_published(&mut self) {
        self.changed = false;
        self.full_dirty = false;
        self.dirty_slots.clear();
    }

    /// Unplace the window: nothing valid, nothing pending, nothing to publish.
    pub fn clear(&mut self) {
        self.origin_cell = None;
        self.heights.fill(INVALID_HEIGHT);
        self.land.fill(INVALID_HEIGHT);
        self.valid.fill(0);
        self.state.fill(CellState::Pending);
        self.raised.fill(false);
        self.objects = Vec::new();
        self.split.fill(false);
        self.near_loaded.fill(false);
        self.cell_stats.fill(CellStats::default());
        self.full_dirty = true;
        self.dirty_slots.clear();
        self.changed = false;
    }
}

/// Valid texels of `heights`, and the lowest and highest valid height (0, 0 when none).
#[cfg_attr(not(test), allow(dead_code))]
pub fn height_stats(heights: &[f32], valid: &[u8]) -> (usize, f32, f32) {
    let mut n = 0;
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for (&h, _) in heights.iter().zip(valid).filter(|(_, &v)| v != 0) {
        n += 1;
        lo = lo.min(h);
        hi = hi.max(h);
    }
    if n == 0 {
        (0, 0.0, 0.0)
    } else {
        (n, lo, hi)
    }
}

/// The cells whose object occluders are left out of the published map (#6482; design
/// note `terrain-shadows.md`, "object occluders"): those within `rings` cells (Chebyshev)
/// of `at`, the camera's cell. The sun's cascades shade the objects there, so the coarse
/// Level-4 stand-ins would shade them a second time (`Vsolid = min(C, T)`); their LAND stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectCut {
    pub at: Cell,
    pub rings: i32,
}

impl ObjectCut {
    pub fn covers(&self, cell: Cell) -> bool {
        (cell.0 - self.at.0).abs().max((cell.1 - self.at.1).abs()) <= self.rings
    }
}

/// Which cells of a publication keep their object occluders: not those `cut` covers (#6482,
/// the cascades' cells), and, when `reach` is set, only those it covers (the far map: the
/// object blocks' drawn reach, docs/design/far-shadows.md §4); and, when `statics` is set,
/// the placed statics drawn only near the camera (not "visible when distant") only in the
/// cells it covers (their drawn reach, docs/design/far-shadows.md §9) [design].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObjectRule {
    pub cut: Option<ObjectCut>,
    pub reach: Option<ObjectCut>,
    pub statics: Option<ObjectCut>,
}

/// A cell's layer in a publication: LAND alone, LAND with the objects drawn at any distance
/// (the LOD blocks and the "visible when distant" statics), or everything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Land,
    Objects,
    All,
}

impl ObjectRule {
    /// Whether `cell` is published with its LAND heights alone.
    pub fn land_only(&self, cell: Cell) -> bool {
        self.cut.is_some_and(|c| c.covers(cell)) || self.reach.is_some_and(|r| !r.covers(cell))
    }

    /// The layer `cell` is published with.
    pub fn layer(&self, cell: Cell) -> Layer {
        if self.land_only(cell) {
            Layer::Land
        } else if self.statics.is_some_and(|s| !s.covers(cell)) {
            Layer::Objects
        } else {
            Layer::All
        }
    }

    /// Whether any cell can publish [`Layer::All`] (near-only statics visible outside `cut`).
    /// False when `statics` sits entirely inside `cut` (e.g. default `full_detail = Off` under
    /// 8,000-unit sun shadows, where `statics_drawn_rings(0) == 2 <= cut_rings == 2`).
    pub fn wants_near_statics(&self) -> bool {
        match (self.statics, self.cut) {
            (Some(s), Some(c)) if s.at == c.at => s.rings > c.rings,
            _ => true,
        }
    }
}

/// The rings of cells around the camera's cell that hold every point within `reach` units
/// (the last cascade's far bound) of the camera wherever it stands in its cell:
/// ⌈reach / CELL_SIZE⌉ [design: whole cells, so the cut changes only when the camera's
/// cell or the cascades do]. `None` when nothing is in reach (no sun shadow maps).
pub fn object_cut_rings(reach: f32) -> Option<i32> {
    (reach.is_finite() && reach > 0.0).then(|| (reach / CELL_SIZE).ceil().min(1024.0) as i32)
}

/// A cell's texels from its LAND heights (`land::SIDE²`, rows south to north): each texel
/// the maximum of the (`step` + 1)² vertices on its closed square (module notes).
pub fn downsample_max(land: &[f32], step: usize) -> Vec<f32> {
    assert_eq!(land.len(), LAND_SIDE * LAND_SIDE);
    let per = (LAND_SIDE - 1) / step;
    let mut out = Vec::with_capacity(per * per);
    for ty in 0..per {
        for tx in 0..per {
            let mut m = f32::NEG_INFINITY;
            for r in ty * step..=(ty + 1) * step {
                for c in tx * step..=(tx + 1) * step {
                    m = m.max(land[r * LAND_SIDE + c]);
                }
            }
            out.push(m);
        }
    }
    out
}

/// One cell asked of the loader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub generation: u64,
    pub world: u32,
    pub cell: Cell,
    /// Whether to include near-only placed statics (not "visible when distant") in this load.
    pub near_statics: bool,
}

/// The loader's answer: the cell's texels, `None` for no LAND.
#[derive(Clone, Debug, PartialEq)]
pub struct CellResult {
    pub generation: u64,
    pub cell: Cell,
    pub tile: Option<Vec<f32>>,
    /// The cell's LAND texels alone, when object occluders raised `tile` above them.
    pub land: Option<Vec<f32>>,
    /// The cell's texels without its near-only statics (not "visible when distant"), when
    /// those raised `tile` above them (docs/design/far-shadows.md §9).
    pub objects: Option<Vec<f32>>,
    /// Whether this load included near-only placed statics.
    pub near_statics: bool,
}

/// Where LAND heights come from (the records; synthetic grids in tests).
pub trait HeightSource: Send + Sync {
    /// The `land::SIDE²` LAND heights of `cell` in worldspace `world`; `None` when it has
    /// no cell record, no LAND or no heights.
    fn cell_heights(&self, world: u32, cell: Cell) -> Option<Vec<f32>>;

    /// Optional static cliff/mesa/building maximum heights (`per_cell × per_cell`, rows south
    /// to north) rasterized from Level-4 object LOD blocks under Physical lighting [design].
    /// `None` leaves the cell purely `LAND`-driven (display-value mode and synthetic tests).
    fn cell_occluder_tile(&self, _world: u32, _cell: Cell, _per_cell: usize) -> Option<Vec<f32>> {
        None
    }

    /// Optional placed statics' maximum heights over the cell (docs/design/far-shadows.md §9):
    /// the "visible when distant" statics' `per_cell × per_cell` tile (rows south to north),
    /// and when `include_near` is true, optionally the near-only statics' tile beside it.
    /// `None`: no statics (switched off, the far map, synthetic tests).
    fn cell_statics_tiles(&self, _world: u32, _cell: Cell, _per_cell: usize, _include_near: bool) -> Option<(Vec<f32>, Option<Vec<f32>>)> {
        None
    }
}

/// Cached metadata for a worldspace's Level-4 object LOD blocks.
#[derive(Clone)]
struct LodWorldMeta {
    /// The LOD world's name (`lod::lod_world_name`).
    name: String,
    /// Its object blocks' grid origin (`lod::LodGrids::blocks`).
    origin: Cell,
}

/// The south-west cell of the Level-4 object LOD square holding `cell`, on the LOD grid
/// starting at `origin` (`lod::LodGrids::blocks`; not always a multiple of 4: Freeside's is
/// (-10, -8)).
pub fn lod_square_of(cell: Cell, origin: Cell) -> Cell {
    (crate::lod::align(cell.0, origin.0, crate::lod::LEVEL), crate::lod::align(cell.1, origin.1, crate::lod::LEVEL))
}

/// Cell `cell`'s `per_cell × per_cell` tile (rows south to north) out of the rasterised
/// heights of the Level-4 square whose south-west cell is `square` (`block`: `LEVEL ·
/// per_cell` texels a side, rows south to north). `None` when the cell is not in that
/// square or `block` is not that size.
pub fn slice_cell_tile(block: &[f32], square: Cell, cell: Cell, per_cell: usize) -> Option<Vec<f32>> {
    let level = crate::lod::LEVEL as usize;
    let block_side = per_cell * level;
    if block.len() != block_side * block_side {
        return None;
    }
    let dx = usize::try_from(cell.0 - square.0).ok().filter(|&d| d < level)?;
    let dy = usize::try_from(cell.1 - square.1).ok().filter(|&d| d < level)?;
    let mut out = Vec::with_capacity(per_cell * per_cell);
    for r in 0..per_cell {
        let start = (dy * per_cell + r) * block_side + dx * per_cell;
        out.extend_from_slice(&block[start..start + per_cell]);
    }
    Some(out)
}

/// Rasterised Level-4 object LOD squares kept by [`RecordSource`]: at most
/// [`LOD_BLOCK_CACHE_SQUARES`]. The window of 32 × 32 cells touches at most 9 × 9 = 81
/// squares (8 × 8 when it lines up with the LOD grid), so the cap keeps the whole window
/// with room to spare. At Physical lighting's 32 texels a cell a square is 128 × 128 heights
/// (64 KiB), so a full cache holds at most 8 MiB; squares without a block cost only their
/// entry.
pub const LOD_BLOCK_CACHE_SQUARES: usize = 128;

/// A square's key: worldspace, then the square's south-west cell.
type BlockKey = (u32, i32, i32);
/// A square's rasterised heights, `None` where it has no block (or none could be read).
type BlockHeights = Option<Arc<Vec<f32>>>;

/// The cache behind [`RecordSource::cell_occluder_tile`] [engineering choice]: an entry
/// answers only for the texel size it was made at (another is a miss and is made again),
/// and when full, the entry evicted is one of another worldspace if any, otherwise the
/// one farthest (Chebyshev, in cells) from the square being added, so the squares around
/// the camera stay. It holds at most `cap` squares ([`LOD_BLOCK_CACHE_SQUARES`] by default;
/// the far map's [`FAR_LOD_BLOCK_CACHE_SQUARES`]).
struct BlockCache {
    entries: HashMap<BlockKey, (usize, BlockHeights)>,
    cap: usize,
}

impl Default for BlockCache {
    fn default() -> BlockCache {
        BlockCache::with_cap(LOD_BLOCK_CACHE_SQUARES)
    }
}

impl BlockCache {
    /// An empty cache of at most `cap` squares (at least one).
    fn with_cap(cap: usize) -> BlockCache {
        BlockCache { entries: HashMap::new(), cap: cap.max(1) }
    }

    /// The square's rasterised heights made at `side` texels a side: `Some(None)` for a
    /// square known to have no block, `None` when not cached at that side.
    pub fn get(&self, key: BlockKey, side: usize) -> Option<BlockHeights> {
        self.entries.get(&key).filter(|(s, _)| *s == side).map(|(_, h)| h.clone())
    }

    /// Keep a square's heights (`None`: no block there), evicting first when full.
    pub fn insert(&mut self, key: BlockKey, side: usize, heights: BlockHeights) {
        if !self.entries.contains_key(&key) && self.entries.len() >= self.cap {
            let (world, x, y) = key;
            let victim = self
                .entries
                .keys()
                .copied()
                .max_by_key(|&(w, kx, ky)| (w != world, (kx - x).abs().max((ky - y).abs()), kx, ky, w));
            if let Some(victim) = victim {
                self.entries.remove(&victim);
            }
        }
        self.entries.insert(key, (side, heights));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn contains(&self, key: BlockKey) -> bool {
        self.entries.contains_key(&key)
    }
}

fn nif_affine(t: &fnv_nif::scene::Transform) -> Affine3A {
    let m = Mat3::from_cols_array(&t.rotation).transpose();
    Affine3A::from_mat3_translation(m * t.scale, Vec3::from_array(t.translation))
}

/// Rasterize one world-space triangle `(v0, v1, v2)` (game axes: x east, y north, z up) into a
/// top-down max-height grid `out` (`side × side`, `texel` world units per texel, south-west
/// corner at `origin_xy`). Skips vertical/paper-thin cards (trees, fences, lattice billboards)
/// whose horizontal projection or upward normal is tiny so only solid cliffs, mesas, canyons,
/// roofs, and buildings cast heightfield shadows [design].
pub fn rasterize_triangle_max(
    v0: Vec3,
    v1: Vec3,
    v2: Vec3,
    origin_xy: Vec2,
    texel: f32,
    side: usize,
    out: &mut [f32],
) {
    if !v0.is_finite() || !v1.is_finite() || !v2.is_finite() || side == 0 || texel <= 0.0 {
        return;
    }
    let min_x = v0.x.min(v1.x).min(v2.x);
    let max_x = v0.x.max(v1.x).max(v2.x);
    let min_y = v0.y.min(v1.y).min(v2.y);
    let max_y = v0.y.max(v1.y).max(v2.y);
    let span = side as f32 * texel;
    // Reject triangles wholly outside the grid before computing cross products or stamping.
    if max_x < origin_xy.x || min_x > origin_xy.x + span || max_y < origin_xy.y || min_y > origin_xy.y + span {
        return;
    }
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let normal = e1.cross(e2);
    let n_len = normal.length();
    // Twice the signed horizontal (XY) area of the triangle in game units².
    let area2 = normal.z;
    // Skip near-vertical billboards (crossed tree/bush cards, fences) and sub-pixel slivers.
    if n_len <= 1e-4 || area2.abs() < 64.0 || normal.z.abs() < 0.14 * n_len {
        return;
    }
    let inv_texel = 1.0 / texel;
    let max_idx = (side - 1) as i32;

    // Also stamp each finite vertex's own texel so narrow cliff crests/spires are never missed
    // between texel centres.
    for v in [v0, v1, v2] {
        if !(-100_000.0..=100_000.0).contains(&v.z) {
            continue;
        }
        let ix = ((v.x - origin_xy.x) * inv_texel).floor() as i32;
        let iy = ((v.y - origin_xy.y) * inv_texel).floor() as i32;
        if (0..=max_idx).contains(&ix) && (0..=max_idx).contains(&iy) {
            let idx = iy as usize * side + ix as usize;
            if v.z > out[idx] {
                out[idx] = v.z;
            }
        }
    }

    let raw_x0 = ((min_x - origin_xy.x) * inv_texel).floor() as i32;
    let raw_x1 = ((max_x - origin_xy.x) * inv_texel).floor() as i32;
    let raw_y0 = ((min_y - origin_xy.y) * inv_texel).floor() as i32;
    let raw_y1 = ((max_y - origin_xy.y) * inv_texel).floor() as i32;
    if raw_x1 < 0 || raw_x0 > max_idx || raw_y1 < 0 || raw_y0 > max_idx {
        return;
    }
    let x0 = raw_x0.max(0);
    let x1 = raw_x1.min(max_idx);
    let y0 = raw_y0.max(0);
    let y1 = raw_y1.min(max_idx);

    // Ensure positive orientation for barycentric inside test.
    let (a, b, c, inv_area2) = if area2 > 0.0 {
        (v0, v1, v2, 1.0 / area2)
    } else {
        (v0, v2, v1, -1.0 / area2)
    };
    let eps = -1e-4 * area2.abs();
    for iy in y0..=y1 {
        let py = origin_xy.y + (iy as f32 + 0.5) * texel;
        let row = iy as usize * side;
        for ix in x0..=x1 {
            let px = origin_xy.x + (ix as f32 + 0.5) * texel;
            let w0 = (b.x - px) * (c.y - py) - (b.y - py) * (c.x - px);
            let w1 = (c.x - px) * (a.y - py) - (c.y - py) * (a.x - px);
            let w2 = (a.x - px) * (b.y - py) - (a.y - py) * (b.x - px);
            if w0 >= eps && w1 >= eps && w2 >= eps {
                let z = (w0 * a.z + w1 * b.z + w2 * c.z) * inv_area2;
                if (-100_000.0..=100_000.0).contains(&z) {
                    let idx = row + ix as usize;
                    if z > out[idx] {
                        out[idx] = z;
                    }
                }
            }
        }
    }
}

/// Parse a Level-4 object LOD block `.nif` and rasterize its solid cliff/mesa/structure
/// triangles into a `side × side` top-down max-height grid (`INVALID_HEIGHT` where empty).
///
/// A shape's vertices go to game space through every node above it, its tree's root
/// included, the same product as `lod.rs` draws blocks with (`PreparedModel::root ∘
/// PreparedShape::transform`, nvf_assets model.rs) for a file with one root. Shapes hidden
/// in the file (flag bit 0 on the shape or a node above it) are left out, as the drawn model
/// leaves them out; unlike the model loader, it keeps editor markers and helper shapes, and
/// gives a shape under a second root its own root's transform rather than the first's. (The
/// shapes kept and the triangles stamped are the same as before the triangles were read by
/// [`nif_triangles`]: the same objects, transforms, order and hidden test.)
pub fn rasterize_lod_block_heights(
    bytes: &[u8],
    schema: &fnv_nif::Schema,
    origin_xy: Vec2,
    texel: f32,
    side: usize,
) -> Option<Vec<f32>> {
    let (verts, indices) = nif_indexed_with(bytes, schema, false)?;
    if indices.is_empty() {
        return None;
    }
    let mut grid = vec![INVALID_HEIGHT; side * side];
    for &[i0, i1, i2] in &indices {
        rasterize_triangle_max(verts[i0 as usize], verts[i1 as usize], verts[i2 as usize], origin_xy, texel, side, &mut grid);
    }
    Some(grid)
}

/// Walk `start` up through `parent` links, stopping on a cycle or past [`NIF_PARENT_CAP`]
/// hops (defense-in-depth matching `nvf_assets::nif_spawn::shape_props`).
fn ancestor_chain(start: usize, parent_of: impl Fn(usize) -> Option<usize>) -> Vec<usize> {
    let mut chain = Vec::with_capacity(8);
    let mut cur = Some(start);
    while let Some(b) = cur {
        if chain.len() >= NIF_PARENT_CAP || chain.contains(&b) {
            break;
        }
        chain.push(b);
        cur = parent_of(b);
    }
    chain
}

/// Extract a `.nif`'s solid shapes as indexed vertices and triangle indices in the file's
/// own space. `None` when the file does not parse or holds no scene object.
///
/// When `statics` is true (placed static models, docs/design/far-shadows.md §9), also leaves
/// out shapes that cast nothing solid [design, from the shape data]:
/// - under a node named `EditorMarker…` [documented: nif.xml BSXFlags bit 5 "EditorMarkers
///   present"; `nvf_assets::nif_spawn::is_editor_marker`];
/// - under a `NiBillboardNode` [documented: nif.xml: a camera-facing card];
/// - whose effective `NiAlphaProperty` (inherited from ancestors down to the shape, matching
///   `nvf_assets::nif_spawn::shape_props`) resolves through `nvf_assets::nif_spawn::alpha_mode`
///   to a translucent mode (`Blend`, `Add`, `Multiply`; opaque and alpha-tested `Mask`
///   cut-outs, including blended+tested shapes above `BLEND_TEST_CUT`, are kept).
pub fn nif_indexed_with(bytes: &[u8], schema: &fnv_nif::Schema, statics: bool) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    let nif = fnv_nif::NifFile::parse(bytes, Some(schema)).ok()?;
    let dec = fnv_nif::scene::Decoded::new(&nif, bytes, schema);
    let objects = fnv_nif::scene::scene_objects(&nif, &dec);
    if objects.is_empty() {
        return None;
    }
    let by_block: HashMap<usize, &fnv_nif::scene::SceneObject> = objects.iter().map(|o| (o.block, o)).collect();
    let parent_of = |b: usize| by_block.get(&b).and_then(|obj| obj.parent);
    let mut world_xforms: HashMap<usize, Affine3A> = HashMap::with_capacity(objects.len());
    for o in &objects {
        let mut chain = Vec::new();
        let mut cur = Some(o.block);
        while let Some(b) = cur {
            if let Some(&cached) = world_xforms.get(&b) {
                let mut acc = cached;
                for &node in chain.iter().rev() {
                    if let Some(obj) = by_block.get(&node) {
                        acc *= nif_affine(&obj.transform);
                        world_xforms.insert(node, acc);
                    }
                }
                chain.clear();
                break;
            }
            if chain.len() >= NIF_PARENT_CAP || chain.contains(&b) {
                break;
            }
            chain.push(b);
            cur = parent_of(b);
        }
        if !chain.is_empty() {
            let mut acc = Affine3A::IDENTITY;
            for &node in chain.iter().rev() {
                if let Some(obj) = by_block.get(&node) {
                    acc *= nif_affine(&obj.transform);
                    world_xforms.insert(node, acc);
                }
            }
        }
    }

    let mut verts = Vec::new();
    let mut indices = Vec::new();
    for o in &objects {
        if o.is_node {
            continue;
        }
        let chain = ancestor_chain(o.block, parent_of);
        // Hidden in the file (flags bit 0, on the shape or a node above it): the drawn model
        // leaves these out (nvf_assets model.rs), so they cast nothing here either.
        if chain.iter().any(|&n| dec.get(n as i32).and_then(|s| s.int("flags")).unwrap_or(0) & 1 != 0) {
            continue;
        }
        if statics {
            let mut non_solid = false;
            let mut alpha: Option<(i64, i64)> = None;
            // Walk root-to-shape so child NiAlphaProperty overrides an ancestor's, matching
            // `nvf_assets::nif_spawn::shape_props`.
            for &n in chain.iter().rev() {
                if let Some(obj) = by_block.get(&n) {
                    if nvf_assets::nif_spawn::is_editor_marker(obj.name.as_deref()) || dec.is_a(n, "NiBillboardNode") {
                        non_solid = true;
                        break;
                    }
                }
                if let Some(refs) = dec.get(n as i32).and_then(|s| s.refs("properties")) {
                    for &r in refs {
                        if nif.blocks.get(r as usize).is_some_and(|p| p.type_name == "NiAlphaProperty") {
                            if let Some(a) = dec.get(r) {
                                alpha = Some((a.int("flags").unwrap_or(0), a.int("threshold").unwrap_or(128)));
                            }
                        }
                    }
                }
            }
            if non_solid
                || alpha.is_some_and(|(flags, threshold)| {
                    !matches!(nvf_assets::nif_spawn::alpha_mode(flags, threshold), AlphaMode::Opaque | AlphaMode::Mask(_))
                })
            {
                continue;
            }
        }
        let Some(shape) = dec.get(o.block as i32) else { continue };
        let Some(data_ref) = shape.int("data") else { continue };
        let Some(data) = dec.get(data_ref as i32) else { continue };
        let mesh = fnv_nif::scene::mesh_data(data);
        if mesh.positions.is_empty() || mesh.triangles.is_empty() {
            continue;
        }
        let Ok(base) = u32::try_from(verts.len()) else { continue };
        let count = mesh.positions.len();
        let xform = world_xforms.get(&o.block).copied().unwrap_or(Affine3A::IDENTITY);
        verts.extend(mesh.positions.iter().map(|&p| xform.transform_point3(Vec3::from_array(p))));
        for [i0, i1, i2] in mesh.triangles {
            let (u0, u1, u2) = (i0 as usize, i1 as usize, i2 as usize);
            if u0 < count && u1 < count && u2 < count {
                indices.push([base + i0, base + i1, base + i2]);
            }
        }
    }
    Some((verts, indices))
}

/// Parse a `.nif` into an indexed [`ModelMesh`] using [`nif_indexed_with`].
pub fn nif_mesh_with(bytes: &[u8], schema: &fnv_nif::Schema, statics: bool) -> Option<ModelMesh> {
    let (verts, indices) = nif_indexed_with(bytes, schema, statics)?;
    ModelMesh::from_indexed(verts, indices)
}

/// A `.nif`'s triangles in the file's own space: every shape's vertices through every node
/// above it, shapes hidden in the file (flag bit 0 on the shape or a node above it) left out
/// ([`rasterize_lod_block_heights`]'s rules; also the placed statics' models, §9 of
/// docs/design/far-shadows.md). `None` when the file does not parse or holds no scene object.
#[cfg_attr(not(test), allow(dead_code))]
pub fn nif_triangles(bytes: &[u8], schema: &fnv_nif::Schema) -> Option<Vec<[Vec3; 3]>> {
    nif_triangles_with(bytes, schema, false)
}

/// [`nif_triangles`] for a placed static's model (`statics`, docs/design/far-shadows.md §9),
/// backed by [`nif_indexed_with`].
#[cfg_attr(not(test), allow(dead_code))]
pub fn nif_triangles_with(bytes: &[u8], schema: &fnv_nif::Schema, statics: bool) -> Option<Vec<[Vec3; 3]>> {
    let (verts, indices) = nif_indexed_with(bytes, schema, statics)?;
    Some(indices.into_iter().map(|[i0, i1, i2]| [verts[i0 as usize], verts[i1 as usize], verts[i2 as usize]]).collect())
}

/// LAND heights (and under Physical lighting, cached Level-4 object LOD cliff/structure
/// heights) through the world index and VFS.
pub struct RecordSource {
    pub lo: &'static LoadOrder<'static>,
    pub schema: &'static Schema,
    pub index: &'static WorldIndex,
    game: Option<nvf_assets::GameData>,
    /// Whether the Level-4 object LOD blocks raise the cells (`GridSpec::objects`).
    blocks: bool,
    lod_worlds: Mutex<HashMap<u32, Option<LodWorldMeta>>>,
    lod_blocks: Mutex<BlockCache>,
    /// The placed statics (docs/design/far-shadows.md §9), while wanted for this map.
    statics: Option<StaticsSource>,
}

/// Validate ESM `OBND` bounds `(min, max)` in model space: finite, ordered (`lo <= hi`),
/// and non-degenerate (`lo != hi`). Absent or all-zero OBND returns `None`, falling back to
/// parsed mesh bounds.
pub fn valid_obnd(bounds: Option<([f32; 3], [f32; 3])>) -> Option<(Vec3, Vec3)> {
    let (lo, hi) = bounds?;
    let (lo, hi) = (Vec3::from_array(lo), Vec3::from_array(hi));
    if !lo.is_finite() || !hi.is_finite() || lo.x > hi.x || lo.y > hi.y || lo.z > hi.z || lo == hi {
        return None;
    }
    Some((lo, hi))
}

/// Conservative OBND size pre-filter before reading a `.nif`: allows [`STATICS_OBND_MARGIN`]
/// units for `i16` OBND rounding; exact solid mesh bounds are verified with
/// [`caster_size_passes`] once the mesh is loaded.
pub fn obnd_may_pass(lo: Vec3, hi: Vec3) -> bool {
    hi.z - lo.z >= STATICS_MIN_HEIGHT - STATICS_OBND_MARGIN
        && (hi.x - lo.x).max(hi.y - lo.y) >= STATICS_MIN_WIDTH - STATICS_OBND_MARGIN
}

/// Cached static-base metadata resolved from ESM records (and VFS LOD presence check).
#[derive(Clone, Debug)]
struct StaticBase {
    /// Preferred mesh path: `<model>_lod.nif` (or `<model>_lod_0.nif`) when present beside
    /// the full model, else the full model path [design: #8226].
    path: String,
    /// Full model fallback when `path` is a `_lod` mesh (used if the LOD mesh fails to parse
    /// or has no solid triangles).
    fallback: Option<String>,
    /// Model-space bounds `(lo, hi)` from ESM `OBND` (`from_obnd = true`) or from a previous
    /// mesh parse (`from_obnd = false`), `None` when not yet known.
    bounds: Option<(Vec3, Vec3)>,
    from_obnd: bool,
}

impl RecordSource {
    /// The persistent references of worldspace `world` by the cell they stand in (as
    /// world.rs `WorldData::set_world` indexes them), made once per worldspace. Holds the
    /// mutex across the one-time scan so concurrent loader threads never duplicate it.
    fn persistent_refs(&self, st: &StaticsSource, world: u32) -> Arc<HashMap<Cell, Vec<u32>>> {
        let mut guard = st.persistent.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((w, map)) = guard.as_ref() {
            if *w == world {
                return map.clone();
            }
        }
        let mut map: HashMap<Cell, Vec<u32>> = HashMap::new();
        let pc = self.index.worldspaces.get(&world).and_then(|w| w.persistent_cell).and_then(|c| self.index.cells.get(&c));
        for &r in pc.map_or(&[][..], |c| &c.refs) {
            if let Some(p) = self.index.placement(self.lo, self.schema, r) {
                map.entry(cell_of(p.position[0], p.position[1])).or_default().push(r);
            }
        }
        let map = Arc::new(map);
        *guard = Some((world, map.clone()));
        map
    }

    /// The model and bounds a base shows when it may cast as a placed static: a STAT or SCOL
    /// (not a SpeedTree), with a model that is not a marker or an effect [design: actors,
    /// items, doors, activators, moveable and havok clutter, lights, trees and grass are other
    /// records and never cast here; effect meshes by their folder, a hypothesis]. Prefers
    /// `<model>_lod.nif` (or `<model>_lod_0.nif`) when present beside the full model [design].
    fn static_base(&self, st: &StaticsSource, game: &nvf_assets::GameData, base: u32, markers: u64) -> Option<StaticBase> {
        {
            let mut mc = st.marker_caches.lock().unwrap_or_else(PoisonError::into_inner);
            if mc.sync(markers) {
                if let Some(found) = mc.bases.get(&base) {
                    return found.clone();
                }
            }
        }
        let entry = fnv_world::placed::base_object(self.lo, self.schema, base).and_then(|b| {
            if !matches!(&b.sig, b"STAT" | b"SCOL") || b.is_speedtree() {
                return None;
            }
            let full = b.world_model_path()?;
            if crate::world::is_drawn_marker(b.form_id, &full) || full.starts_with("meshes\\effects\\") {
                return None;
            }
            let (path, fallback) = match crate::distant_objects::lod_model(&full, |p| game.vfs.exists(p)) {
                Some(lod) => (lod, Some(full)),
                None => (full, None),
            };
            let bounds = valid_obnd(b.bounds);
            Some(StaticBase { path, fallback, from_obnd: bounds.is_some(), bounds })
        });
        let mut mc = st.marker_caches.lock().unwrap_or_else(PoisonError::into_inner);
        if mc.sync(markers) {
            if mc.bases.len() >= STATICS_BASES {
                mc.bases.clear();
            }
            mc.bases.insert(base, entry.clone());
        }
        entry
    }

    /// Read and parse a static mesh (trying `path`, then `fallback` if `path` is a LOD model
    /// that failed to parse or yielded no solid triangles) without touching `ModelCache`.
    fn parse_static_mesh(game: &nvf_assets::GameData, path: &str, fallback: Option<&str>) -> Option<Arc<ModelMesh>> {
        let parse = |p: &str| game.read(p).and_then(|bytes| nif_mesh_with(&bytes, &game.schema, true)).map(Arc::new);
        parse(path).or_else(|| fallback.and_then(parse))
    }

    /// A model's indexed mesh, parsed once and kept in the LRU cache
    /// ([`STATICS_MODEL_CACHE_TRIS`]).
    ///
    /// The cache is the only long-lived holder of a mesh (the caster lists keep paths, not
    /// meshes), so its bound is the memory's: at most [`STATICS_MODEL_CACHE_TRIS`] triangles,
    /// plus one model larger than that alone, plus what each loader thread holds while it
    /// rasterises one cell. Two threads that parse the same model at once keep the first one
    /// stored and count it once (review of the far map, finding 2).
    fn static_mesh(&self, st: &StaticsSource, game: &nvf_assets::GameData, path: &str, fallback: Option<&str>) -> Option<Arc<ModelMesh>> {
        if let Some(found) = st.models.lock().unwrap_or_else(PoisonError::into_inner).get(path) {
            return found;
        }
        let mesh = Self::parse_static_mesh(game, path, fallback);
        let mut cache = st.models.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(stored) = cache.get(path) {
            return stored;
        }
        st.stats.models.fetch_add(1, Ordering::Relaxed);
        cache.store(path, mesh.clone());
        mesh
    }

    /// The casters of cell `cell`: its references and the persistent ones standing in it that
    /// pass the filters (not deleted, drawn with the cell, enabled at the start of a game, a
    /// static's model, at least [`STATICS_MIN_HEIGHT`] tall and [`STATICS_MIN_WIDTH`] wide),
    /// made once per cell (single-flight across loader threads) and kept
    /// ([`STATICS_LIST_CELLS`]).
    fn caster_list(&self, st: &StaticsSource, game: &nvf_assets::GameData, world: u32, cell: Cell, markers: u64) -> Arc<Vec<ListedCaster>> {
        let slot = {
            let mut mc = st.marker_caches.lock().unwrap_or_else(PoisonError::into_inner);
            if mc.sync(markers) {
                if !mc.lists.contains_key(&(world, cell)) && mc.lists.len() >= STATICS_LIST_CELLS {
                    mc.lists.clear();
                }
                Some(mc.lists.entry((world, cell)).or_insert_with(|| Arc::new(OnceLock::new())).clone())
            } else {
                None
            }
        };
        let build = || {
            let own = self.index.worldspaces.get(&world).and_then(|w| w.grid.get(&cell)).and_then(|id| self.index.cells.get(id)).map_or(&[][..], |c| &c.refs[..]);
            let persistent = self.persistent_refs(st, world);
            let mut out = Vec::new();
            for &r in own.iter().chain(persistent.get(&cell).into_iter().flatten()) {
                let Some(p) = self.index.placement(self.lo, self.schema, r) else { continue };
                if p.deleted() || !crate::world::drawn_with_cell(&p) || !crate::world::enabled(self.lo, self.schema, &p, 0) {
                    continue;
                }
                let Some(base_id) = p.base else { continue };
                let Some(base) = self.static_base(st, game, base_id, markers) else { continue };
                let xform = crate::world::ref_affine(&p);
                let (lo, hi, from_obnd) = if let Some((b_lo, b_hi)) = base.bounds {
                    let (lo, hi) = transform_bounds(b_lo, b_hi, xform);
                    let passes = if base.from_obnd { obnd_may_pass(lo, hi) } else { caster_size_passes(lo, hi) };
                    if !passes {
                        continue;
                    }
                    // Pad OBND XY slightly so integer OBND rounding never misses a cell boundary.
                    let pad = if base.from_obnd { Vec3::new(2.0, 2.0, 0.0) } else { Vec3::ZERO };
                    (lo - pad, hi + pad, base.from_obnd)
                } else {
                    // No valid OBND on this base: parse the mesh once to learn its bounds,
                    // store the 24-byte bounds on the base, and only insert the mesh into
                    // `ModelCache` if this placement actually passes the size filter.
                    let cached = st.models.lock().unwrap_or_else(PoisonError::into_inner).get(&base.path);
                    let (mesh, from_cache) = match cached {
                        Some(m) => (m, true),
                        None => (Self::parse_static_mesh(game, &base.path, base.fallback.as_deref()), false),
                    };
                    let Some(mesh) = mesh else {
                        if !from_cache {
                            let mut cache = st.models.lock().unwrap_or_else(PoisonError::into_inner);
                            if cache.get(&base.path).is_none() {
                                st.stats.models.fetch_add(1, Ordering::Relaxed);
                                cache.store(&base.path, None);
                            }
                        }
                        let mut mc = st.marker_caches.lock().unwrap_or_else(PoisonError::into_inner);
                        if mc.sync(markers) {
                            mc.bases.insert(base_id, None);
                        }
                        continue;
                    };
                    {
                        let mut mc = st.marker_caches.lock().unwrap_or_else(PoisonError::into_inner);
                        if mc.sync(markers) {
                            if let Some(Some(entry)) = mc.bases.get_mut(&base_id) {
                                entry.bounds = Some((mesh.lo, mesh.hi));
                                entry.from_obnd = false;
                            }
                        }
                    }
                    let (lo, hi) = world_bounds(&mesh, xform);
                    if !caster_size_passes(lo, hi) {
                        continue;
                    }
                    if !from_cache {
                        let mut cache = st.models.lock().unwrap_or_else(PoisonError::into_inner);
                        if cache.get(&base.path).is_none() {
                            st.stats.models.fetch_add(1, Ordering::Relaxed);
                            cache.store(&base.path, Some(mesh));
                        }
                    }
                    (lo, hi, false)
                };
                let distant = fnv_world::placed::placement_visible_when_distant(self.lo, &p);
                out.push(ListedCaster { xform, path: base.path, fallback: base.fallback, lo, hi, distant, from_obnd });
            }
            Arc::new(out)
        };
        match slot {
            Some(slot) => slot.get_or_init(build).clone(),
            None => build(),
        }
    }
    fn lod_meta(&self, world: u32) -> Option<LodWorldMeta> {
        let game = self.game.as_ref()?;
        let mut cache = self.lod_worlds.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cached) = cache.get(&world) {
            return cached.clone();
        }
        let name = crate::lod::lod_world_name(self.index, world);
        let meta = (!name.is_empty()).then(|| {
            let origin = crate::lod::named_lod_grids(game, &name).blocks;
            LodWorldMeta { name, origin }
        });
        cache.insert(world, meta.clone());
        meta
    }
}

impl HeightSource for RecordSource {
    fn cell_heights(&self, world: u32, cell: Cell) -> Option<Vec<f32>> {
        let id = self.index.worldspaces.get(&world)?.grid.get(&cell)?;
        let land = self.index.cells.get(id)?.land?;
        load_land(self.lo, self.schema, land, LandParts::HEIGHTS)?.heights
    }

    fn cell_statics_tiles(&self, world: u32, cell: Cell, per_cell: usize, include_near: bool) -> Option<(Vec<f32>, Option<Vec<f32>>)> {
        let (st, game) = (self.statics.as_ref()?, self.game.as_ref()?);
        let started = Instant::now();
        // The cell's own casters and its eight neighbours': a static standing in the next cell
        // can reach into this one (each is rasterised only where its bounds meet the cell).
        // A script's SetInternalMarker changes which bases are markers: sync generation under
        // the marker-caches lock so bases and lists clear atomically and stale in-flight
        // threads never poison the cleared maps.
        let markers = crate::world::script_markers_generation();
        st.marker_caches.lock().unwrap_or_else(PoisonError::into_inner).sync(markers);
        let lists: Vec<Arc<Vec<ListedCaster>>> =
            (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (cell.0 + dx, cell.1 + dy))).map(|c| self.caster_list(st, game, world, c, markers)).collect();
        // Only the casters that are needed (`include_near || c.distant`) and whose bounds meet
        // the cell fetch their mesh from the LRU cache.
        let mut casters = Vec::new();
        let (mut own_casters, mut own_distant) = (0u64, 0u64);
        for (list_idx, list) in lists.iter().enumerate() {
            let own_cell = list_idx == 4;
            for c in list.iter() {
                if (!include_near && !c.distant) || !c.meets(cell) {
                    continue;
                }
                let Some(mesh) = self.static_mesh(st, game, &c.path, c.fallback.as_deref()) else { continue };
                let (lo, hi) = if c.from_obnd {
                    let (lo, hi) = world_bounds(&mesh, c.xform);
                    if !caster_size_passes(lo, hi) || !bounds_meet_cell(lo, hi, cell) {
                        continue;
                    }
                    (lo, hi)
                } else {
                    (c.lo, c.hi)
                };
                if own_cell {
                    own_casters += 1;
                    if c.distant {
                        own_distant += 1;
                    }
                }
                casters.push(Caster { xform: c.xform, mesh, lo, hi, distant: c.distant });
            }
        }
        st.stats.casters.fetch_add(own_casters, Ordering::Relaxed);
        st.stats.distant.fetch_add(own_distant, Ordering::Relaxed);
        let tiles = rasterize_casters_with(casters.iter(), cell, per_cell, include_near);
        st.stats.nanos.fetch_add(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
        tiles
    }

    fn cell_occluder_tile(&self, world: u32, cell: Cell, per_cell: usize) -> Option<Vec<f32>> {
        if !self.blocks {
            return None;
        }
        let game = self.game.as_ref()?;
        let meta = self.lod_meta(world)?;
        let square = lod_square_of(cell, meta.origin);
        let block_side = per_cell * crate::lod::LEVEL as usize;
        let key = (world, square.0, square.1);

        // The lock is taken only to look up and to store, never across the file read and
        // the parse below. Two loader threads asking for cells of the same square at once
        // may both miss and both make it; the second store replaces the first with the same
        // heights, which costs one parse and nothing else [engineering choice].
        let cached = self.lod_blocks.lock().unwrap_or_else(PoisonError::into_inner).get(key, block_side);
        let block_heights = match cached {
            Some(found) => found,
            None => {
                let path = crate::lod::block_path(&meta.name, square.0, square.1);
                let origin_xy = Vec2::new(square.0 as f32 * CELL_SIZE, square.1 as f32 * CELL_SIZE);
                let texel = CELL_SIZE / per_cell as f32;
                let parsed = game
                    .read(&path)
                    .and_then(|bytes| rasterize_lod_block_heights(&bytes, &game.schema, origin_xy, texel, block_side))
                    .map(Arc::new);
                self.lod_blocks.lock().unwrap_or_else(PoisonError::into_inner).insert(key, block_side, parsed.clone());
                parsed
            }
        }?;
        slice_cell_tile(&block_heights, square, cell, per_cell)
    }
}

/// Raise `dst` to `src` texel by texel (the larger wins); whether any texel rose. A tile of
/// another length changes nothing.
fn max_into(dst: &mut [f32], src: &[f32]) -> bool {
    if dst.len() != src.len() {
        return false;
    }
    let mut rose = false;
    for (d, &s) in dst.iter_mut().zip(src) {
        if s > *d {
            *d = s;
            rose = true;
        }
    }
    rose
}

/// Answer one request (what a loader thread does): the LAND tile, raised by the object LOD
/// blocks and the "visible when distant" statics (their full models; the block holds their
/// LOD stand-in, and the maximum of the two counts the higher of them once, never both), then
/// by the near-only statics; with the LAND tile and the tile before the near-only statics
/// kept beside it where they differ.
pub fn run_request(source: &dyn HeightSource, step: usize, req: Request) -> CellResult {
    let (mut land, mut objects) = (None, None);
    let tile = source.cell_heights(req.world, req.cell).filter(|h| h.len() == LAND_SIDE * LAND_SIDE).map(|h| {
        let mut t = downsample_max(&h, step);
        let per = (LAND_SIDE - 1) / step;
        let base = t.clone();
        let mut raised = false;
        if let Some(occ) = source.cell_occluder_tile(req.world, req.cell, per) {
            raised |= max_into(&mut t, &occ);
        }
        if let Some((distant, near)) = source.cell_statics_tiles(req.world, req.cell, per, req.near_statics) {
            raised |= max_into(&mut t, &distant);
            if let Some(near) = near {
                let before = t.clone();
                if max_into(&mut t, &near) {
                    raised = true;
                    objects = Some(before);
                }
            }
        }
        if raised {
            land = Some(base);
        }
        t
    });
    CellResult { generation: req.generation, cell: req.cell, tile, land, objects, near_statics: req.near_statics }
}

/// A model's indexed geometry in its own space ([`nif_indexed_with`]) and its bounds.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelMesh {
    pub verts: Vec<Vec3>,
    pub indices: Vec<[u32; 3]>,
    pub lo: Vec3,
    pub hi: Vec3,
}

impl ModelMesh {
    /// Build an indexed mesh from `verts` and `indices`, dropping out-of-bounds or non-finite
    /// triangles and computing bounds over referenced vertices. `None` without a valid triangle.
    pub fn from_indexed(verts: Vec<Vec3>, indices: Vec<[u32; 3]>) -> Option<ModelMesh> {
        let mut clean = Vec::with_capacity(indices.len());
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for tri in indices {
            let (Some(&v0), Some(&v1), Some(&v2)) = (verts.get(tri[0] as usize), verts.get(tri[1] as usize), verts.get(tri[2] as usize)) else {
                continue;
            };
            if !v0.is_finite() || !v1.is_finite() || !v2.is_finite() {
                continue;
            }
            lo = lo.min(v0).min(v1).min(v2);
            hi = hi.max(v0).max(v1).max(v2);
            clean.push(tri);
        }
        if clean.is_empty() {
            return None;
        }
        Some(ModelMesh { verts, indices: clean, lo, hi })
    }

    /// The mesh of unindexed `tris` with their bounds; `None` without a finite triangle.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(tris: Vec<[Vec3; 3]>) -> Option<ModelMesh> {
        let mut verts = Vec::with_capacity(tris.len() * 3);
        let mut indices = Vec::with_capacity(tris.len());
        for [a, b, c] in tris {
            if !a.is_finite() || !b.is_finite() || !c.is_finite() {
                continue;
            }
            let base = u32::try_from(verts.len()).ok()?;
            verts.extend([a, b, c]);
            indices.push([base, base + 1, base + 2]);
        }
        ModelMesh::from_indexed(verts, indices)
    }

    /// Triangle count (for [`ModelCache`] accounting).
    pub fn tri_count(&self) -> usize {
        self.indices.len()
    }
}

/// A placed static as the maps rasterise it (game space: x east, y north, z up).
#[derive(Debug, Clone)]
pub struct Caster {
    /// Model to game space: the reference's place, rotation and scale (world.rs `ref_affine`).
    pub xform: Affine3A,
    pub mesh: Arc<ModelMesh>,
    /// Its bounds in game space.
    pub lo: Vec3,
    pub hi: Vec3,
    /// "Visible when distant" (its own flag or its base's): drawn at any distance, as its LOD
    /// block stand-in beyond the loaded cells.
    pub distant: bool,
}

/// A cell's caster as its list keeps it: the model's path, not its mesh, so the lists never
/// hold meshes the model cache let go ([`Caster`] is made from it when a cell is rasterised).
#[derive(Debug, Clone)]
pub struct ListedCaster {
    pub xform: Affine3A,
    pub path: String,
    pub fallback: Option<String>,
    pub lo: Vec3,
    pub hi: Vec3,
    pub distant: bool,
    /// True when `(lo, hi)` came from ESM `OBND` pre-filtering; exact solid mesh bounds are
    /// re-checked once the mesh is loaded.
    pub from_obnd: bool,
}

/// Whether game-space bounds `lo..hi` meet cell `cell`'s square.
pub fn bounds_meet_cell(lo: Vec3, hi: Vec3, cell: Cell) -> bool {
    let origin = Vec2::new(cell.0 as f32 * CELL_SIZE, cell.1 as f32 * CELL_SIZE);
    !(hi.x < origin.x || hi.y < origin.y || lo.x > origin.x + CELL_SIZE || lo.y > origin.y + CELL_SIZE)
}

impl ListedCaster {
    /// Whether its bounds meet cell `cell`'s square.
    pub fn meets(&self, cell: Cell) -> bool {
        bounds_meet_cell(self.lo, self.hi, cell)
    }
}

/// Transform model-space bounds `lo..hi` into game space through `xform` (all eight corners).
pub fn transform_bounds(lo_in: Vec3, hi_in: Vec3, xform: Affine3A) -> (Vec3, Vec3) {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for i in 0..8 {
        let c = Vec3::new(
            if i & 1 == 0 { lo_in.x } else { hi_in.x },
            if i & 2 == 0 { lo_in.y } else { hi_in.y },
            if i & 4 == 0 { lo_in.z } else { hi_in.z },
        );
        let w = xform.transform_point3(c);
        lo = lo.min(w);
        hi = hi.max(w);
    }
    (lo, hi)
}

/// The game-space bounds of `mesh` placed by `xform` (its bounds' eight corners).
pub fn world_bounds(mesh: &ModelMesh, xform: Affine3A) -> (Vec3, Vec3) {
    transform_bounds(mesh.lo, mesh.hi, xform)
}

/// Whether a static with game-space bounds `lo..hi` casts into the maps: at least
/// [`STATICS_MIN_HEIGHT`] tall and [`STATICS_MIN_WIDTH`] wide along x or y.
pub fn caster_size_passes(lo: Vec3, hi: Vec3) -> bool {
    hi.z - lo.z >= STATICS_MIN_HEIGHT && (hi.x - lo.x).max(hi.y - lo.y) >= STATICS_MIN_WIDTH
}

/// Rasterise `casters` into cell `cell`'s tile(s) (`per_cell × per_cell`, rows south to
/// north, [`INVALID_HEIGHT`] where nothing stands): the "visible when distant" statics and,
/// when `include_near` is true, optionally the near-only statics. Each mesh's shared vertices
/// are transformed once per caster before triangle rasterisation. `None` when nothing rose
/// above [`INVALID_HEIGHT`].
pub fn rasterize_casters_with<'a>(
    casters: impl Iterator<Item = &'a Caster>,
    cell: Cell,
    per_cell: usize,
    include_near: bool,
) -> Option<(Vec<f32>, Option<Vec<f32>>)> {
    let origin = Vec2::new(cell.0 as f32 * CELL_SIZE, cell.1 as f32 * CELL_SIZE);
    let texel = CELL_SIZE / per_cell as f32;
    let tile_len = per_cell * per_cell;
    let mut distant: Option<Vec<f32>> = None;
    let mut near: Option<Vec<f32>> = None;
    let mut xformed = Vec::new();
    for c in casters {
        if (!include_near && !c.distant) || !bounds_meet_cell(c.lo, c.hi, cell) {
            continue;
        }
        xformed.clear();
        xformed.extend(c.mesh.verts.iter().map(|&v| c.xform.transform_point3(v)));
        let out = if c.distant {
            distant.get_or_insert_with(|| vec![INVALID_HEIGHT; tile_len])
        } else {
            near.get_or_insert_with(|| vec![INVALID_HEIGHT; tile_len])
        };
        for &[i0, i1, i2] in &c.mesh.indices {
            rasterize_triangle_max(xformed[i0 as usize], xformed[i1 as usize], xformed[i2 as usize], origin, texel, per_cell, out);
        }
    }
    let has_distant = distant.as_ref().is_some_and(|v| v.iter().any(|&h| h > INVALID_HEIGHT));
    let has_near = near.as_ref().is_some_and(|v| v.iter().any(|&h| h > INVALID_HEIGHT));
    if !has_distant && !has_near {
        return None;
    }
    let distant_tile = if has_distant { distant.unwrap() } else { vec![INVALID_HEIGHT; tile_len] };
    let near_tile = has_near.then(|| near.unwrap());
    Some((distant_tile, near_tile))
}

/// [`rasterize_casters_with`] with `include_near = true`, returning both tiles.
#[cfg_attr(not(test), allow(dead_code))]
pub fn rasterize_casters<'a>(casters: impl Iterator<Item = &'a Caster>, cell: Cell, per_cell: usize) -> Option<(Vec<f32>, Vec<f32>)> {
    let (distant, near) = rasterize_casters_with(casters, cell, per_cell, true)?;
    Some((distant, near.unwrap_or_else(|| vec![INVALID_HEIGHT; per_cell * per_cell])))
}

/// What the statics' loading did since it was last read (the build line).
#[derive(Default)]
pub struct StaticsStats {
    /// Casters rasterised (each cell's own casters counted once), and those "visible when
    /// distant".
    pub casters: AtomicU64,
    pub distant: AtomicU64,
    /// Models read and parsed (each distinct model counted once when stored).
    pub models: AtomicU64,
    /// Time in the statics' loading, summed over the loader threads (nanoseconds).
    pub nanos: AtomicU64,
}

/// One node in [`ModelCache`]'s intrusive LRU doubly-linked list.
struct ModelNode {
    path: String,
    mesh: Option<Arc<ModelMesh>>,
    tris: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

/// LRU cache for parsed static [`ModelMesh`]es bounded by both entry count (`max_models`) and
/// total triangle count (`max_tris`). Evicts the least-recently-used entries one by one
/// instead of clearing the whole cache on overflow.
struct ModelCache {
    index: HashMap<String, usize>,
    nodes: Vec<Option<ModelNode>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    tris: usize,
    max_models: usize,
    max_tris: usize,
}

impl Default for ModelCache {
    fn default() -> ModelCache {
        ModelCache::with_caps(STATICS_MODELS, STATICS_MODEL_CACHE_TRIS)
    }
}

impl ModelCache {
    fn with_caps(max_models: usize, max_tris: usize) -> ModelCache {
        ModelCache {
            index: HashMap::new(),
            nodes: Vec::new(),
            free: Vec::new(),
            head: None,
            tail: None,
            tris: 0,
            max_models: max_models.max(1),
            max_tris,
        }
    }

    fn detach(&mut self, id: usize) {
        let (prev, next) = {
            let n = self.nodes[id].as_ref().unwrap();
            (n.prev, n.next)
        };
        if let Some(p) = prev {
            self.nodes[p].as_mut().unwrap().next = next;
        } else {
            self.head = next;
        }
        if let Some(nx) = next {
            self.nodes[nx].as_mut().unwrap().prev = prev;
        } else {
            self.tail = prev;
        }
        let n = self.nodes[id].as_mut().unwrap();
        n.prev = None;
        n.next = None;
    }

    fn push_front(&mut self, id: usize) {
        let old_head = self.head;
        {
            let n = self.nodes[id].as_mut().unwrap();
            n.prev = None;
            n.next = old_head;
        }
        if let Some(h) = old_head {
            self.nodes[h].as_mut().unwrap().prev = Some(id);
        } else {
            self.tail = Some(id);
        }
        self.head = Some(id);
    }

    fn evict_lru(&mut self) -> bool {
        let Some(id) = self.tail else { return false };
        self.detach(id);
        if let Some(node) = self.nodes[id].take() {
            self.index.remove(&node.path);
            self.tris = self.tris.saturating_sub(node.tris);
            self.free.push(id);
        }
        true
    }

    /// Look up `path`, promoting it to most-recently-used on hit.
    fn get(&mut self, path: &str) -> Option<Option<Arc<ModelMesh>>> {
        let &id = self.index.get(path)?;
        if self.head != Some(id) {
            self.detach(id);
            self.push_front(id);
        }
        Some(self.nodes[id].as_ref().unwrap().mesh.clone())
    }

    /// Store `mesh` for `path`, evicting least-recently-used entries until within `max_tris`
    /// and `max_models`. A single model larger than `max_tris` is stored alone.
    fn store(&mut self, path: &str, mesh: Option<Arc<ModelMesh>>) {
        let tris = mesh.as_ref().map_or(0, |m| m.tri_count());
        if let Some(&id) = self.index.get(path) {
            let old_tris = self.nodes[id].as_ref().unwrap().tris;
            self.tris = self.tris.saturating_sub(old_tris);
            {
                let n = self.nodes[id].as_mut().unwrap();
                n.mesh = mesh;
                n.tris = tris;
            }
            self.tris += tris;
            if self.head != Some(id) {
                self.detach(id);
                self.push_front(id);
            }
            while self.index.len() > 1 && self.tris > self.max_tris {
                if self.tail == Some(id) {
                    break;
                }
                self.evict_lru();
            }
            return;
        }
        while !self.index.is_empty() && (self.tris + tris > self.max_tris || self.index.len() >= self.max_models) {
            self.evict_lru();
        }
        let key = path.to_string();
        let node = ModelNode { path: key.clone(), mesh, tris, prev: None, next: None };
        let id = if let Some(slot) = self.free.pop() {
            self.nodes[slot] = Some(node);
            slot
        } else {
            let slot = self.nodes.len();
            self.nodes.push(Some(node));
            slot
        };
        self.index.insert(key, id);
        self.tris += tris;
        self.push_front(id);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.index.len()
    }

    #[cfg(test)]
    fn contains(&self, path: &str) -> bool {
        self.index.contains_key(path)
    }
}

/// Marker-generation-scoped caches (`bases` and single-flight per-cell `lists`). Kept under
/// one lock so a `SetInternalMarker` generation bump clears both atomically and stale threads
/// cannot insert outdated entries after a clear.
#[derive(Default)]
struct MarkerCaches {
    generation: u64,
    bases: HashMap<u32, Option<StaticBase>>,
    lists: CasterLists,
}

impl MarkerCaches {
    /// Advance to `markers` if newer (clearing `bases` and `lists` atomically). Returns true
    /// iff `markers` is still the current generation.
    fn sync(&mut self, markers: u64) -> bool {
        if markers > self.generation {
            self.generation = markers;
            self.bases.clear();
            self.lists.clear();
        }
        self.generation == markers
    }
}

/// The placed statics' caches behind [`RecordSource::cell_statics_tiles`] [design]: the
/// bases' models, the models' indexed meshes, each cell's casters and the worldspace's
/// persistent references by cell. Locks are taken to look up and to store, never across a
/// NIF read or parse.
#[derive(Default)]
struct StaticsSource {
    marker_caches: Mutex<MarkerCaches>,
    models: Mutex<ModelCache>,
    persistent: Mutex<Option<PersistentRefs>>,
    stats: Arc<StaticsStats>,
}

/// Each cell's casters, by worldspace and cell, single-flight via [`OnceLock`].
type CasterLists = HashMap<(u32, Cell), Arc<OnceLock<Arc<Vec<ListedCaster>>>>>;
/// A worldspace's persistent references by the cell they stand in.
type PersistentRefs = (u32, Arc<HashMap<Cell, Vec<u32>>>);

/// The rings of cells around the camera's cell whose placed statics that are not "visible
/// when distant" are surely drawn: the loaded cells and the full-detail ring (`ring`: 0, 3 or
/// 4), whichever reaches further [design: docs/design/far-shadows.md §9; no shadow without its
/// caster]. The Distant objects row's band is left out: it draws a static by its size against
/// its distance, its triangle budget and the blocks' answers (distant_objects.rs `choose`,
/// `fit_budget`), which a cell's tile made once cannot follow (review of the far map, finding 5).
pub fn statics_drawn_rings(ring: i32) -> i32 {
    LOADED_RINGS.max(ring)
}

/// The grid with the worldspace and generation its requests belong to.
pub struct HeightTracker {
    generation: u64,
    world: Option<u32>,
    pub grid: HeightGrid,
}

impl HeightTracker {
    #[cfg_attr(not(test), allow(dead_code))] // the game makes its trackers with `with_recentre`
    pub fn new(texel: f32, side: usize) -> HeightTracker {
        HeightTracker { generation: 0, world: None, grid: HeightGrid::new(texel, side) }
    }

    /// [`HeightTracker::new`] with a grid that moves past `recentre` cells.
    pub fn with_recentre(texel: f32, side: usize, recentre: i32) -> HeightTracker {
        HeightTracker { generation: 0, world: None, grid: HeightGrid::new(texel, side).with_recentre(recentre) }
    }

    pub fn world(&self) -> Option<u32> {
        self.world
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Start over in worldspace `world`: a new generation, nothing valid or placed; results
    /// of earlier generations are refused from now on.
    pub fn begin(&mut self, world: u32) {
        self.generation += 1;
        self.world = Some(world);
        self.grid.clear();
    }

    /// Follow the camera's cell; when the window was placed or moved, the requests for all
    /// its pending cells, nearest first (they replace the loader's queue).
    #[cfg_attr(not(test), allow(dead_code))] // production callers use `follow_for_rule`
    pub fn follow(&mut self, at: Cell) -> Option<Vec<Request>> {
        self.follow_for_rule(at, ObjectRule::default())
    }

    /// [`HeightTracker::follow`], marking each request `near_statics = true` only when `rule`
    /// publishes that cell with [`Layer::All`].
    pub fn follow_for_rule(&mut self, at: Cell, rule: ObjectRule) -> Option<Vec<Request>> {
        let world = self.world?;
        if !self.grid.follow(at) {
            return None;
        }
        let generation = self.generation;
        Some(
            self.grid
                .pending_cells()
                .into_iter()
                .map(|cell| Request { generation, world, cell, near_statics: rule.layer(cell) == Layer::All })
                .collect(),
        )
    }

    /// Request upgraded loads (with near-only statics) for any already-loaded cell that `rule`
    /// now publishes with [`Layer::All`] and that was previously loaded without them.
    pub fn upgrade_near_statics(&mut self, rule: ObjectRule) -> Option<Vec<Request>> {
        let world = self.world?;
        let cells = self.grid.upgrade_near_statics(rule);
        if cells.is_empty() {
            return None;
        }
        let generation = self.generation;
        Some(cells.into_iter().map(|cell| Request { generation, world, cell, near_statics: true }).collect())
    }

    /// Take a loader result; false when it is of an earlier generation or no longer wanted.
    pub fn accept(&mut self, r: CellResult) -> bool {
        r.generation == self.generation && self.grid.apply_layers_with(r.cell, r.tile.as_deref(), r.land.as_deref(), r.objects.as_deref(), r.near_statics)
    }
}

struct LoaderShared {
    state: Mutex<LoaderQueue>,
    wake: Condvar,
}

#[derive(Default)]
struct LoaderQueue {
    waiting: VecDeque<Request>,
    done: VecDeque<CellResult>,
    closed: bool,
}

/// Threads answering [`Request`]s from a [`HeightSource`], at the lowest priority.
pub struct Loader {
    shared: Arc<LoaderShared>,
}

impl Loader {
    pub fn new(source: Arc<dyn HeightSource>, step: usize, threads: usize) -> Loader {
        let shared = Arc::new(LoaderShared { state: Mutex::new(LoaderQueue::default()), wake: Condvar::new() });
        for i in 0..threads.max(1) {
            let (shared, source) = (shared.clone(), source.clone());
            let spawned = std::thread::Builder::new().name(format!("sun heightfield {i}")).spawn(move || {
                crate::lodgen::lowest_thread_priority();
                while let Some(req) = shared.next() {
                    let result = run_request(source.as_ref(), step, req);
                    shared.queue().done.push_back(result);
                }
            });
            if let Err(e) = spawned {
                warn!("sun heightfield: cannot start a loader thread: {e}");
            }
        }
        Loader { shared }
    }

    /// Make `want` (the first to load first) the waiting requests.
    pub fn schedule(&self, want: Vec<Request>) {
        self.shared.queue().waiting = want.into();
        self.shared.wake.notify_all();
    }

    /// Push `want` ahead of any waiting requests (preserving `want`'s own priority order).
    pub fn prepend(&self, want: Vec<Request>) {
        if want.is_empty() {
            return;
        }
        let mut q = self.shared.queue();
        for req in want.into_iter().rev() {
            q.waiting.push_front(req);
        }
        drop(q);
        self.shared.wake.notify_all();
    }

    /// A finished request, if any.
    pub fn try_recv(&self) -> Option<CellResult> {
        self.shared.queue().done.pop_front()
    }

    /// Drop every finished request not taken yet (a worldspace change: all of them are of
    /// the earlier one).
    pub fn clear_done(&self) {
        self.shared.queue().done.clear();
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        let mut s = self.shared.queue();
        s.closed = true;
        s.waiting.clear();
        drop(s);
        self.shared.wake.notify_all();
    }
}

impl LoaderShared {
    /// The queue, also after a thread panicked while holding it: the queue is two lists and
    /// a flag, each left whole by any one statement, so a poisoned lock is taken over instead
    /// of panicking every other loader thread and the main thread's `schedule`/`try_recv`.
    fn queue(&self) -> MutexGuard<'_, LoaderQueue> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next request, waiting for one; `None` once the loader is dropped.
    fn next(&self) -> Option<Request> {
        let mut s = self.queue();
        loop {
            if s.closed {
                return None;
            }
            if let Some(r) = s.waiting.pop_front() {
                return Some(r);
            }
            s = self.wake.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Whether the sun heightfield is built. Off by default; the `terrain-shadows` settings row
/// turns it on (terrain_shadows.rs `follow_wanted`), as does `NVF_PLAY_DEBUG_SUN_HEIGHTFIELD=1`.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SunHeightfieldWanted(pub bool);

/// The last published heightfield (module notes). Empty (no image, `side == 0`) while off,
/// indoors, and between a worldspace change and its first publication.
#[derive(Resource, Default)]
pub struct SunHeightfield {
    /// `side²` heights (world units), rows south to north; [`INVALID_HEIGHT`] where invalid.
    /// Populated only when [`KeepHeightfieldCpu`] is on (the dump debug aid) or in tests;
    /// empty in normal runs and always empty on [`FarSunHeightfield`].
    pub heights: Vec<f32>,
    /// `side²`, 1 where the height is terrain, 0 where unknown (same retention as `heights`).
    pub valid: Vec<u8>,
    /// Game x, y of texel (0, 0)'s south-west corner (Bevy x, −z).
    pub origin: Vec2,
    /// World units per texel.
    pub texel: f32,
    /// Texels per side (0 while empty).
    pub side: usize,
    /// Bumped whenever the contents (or origin) change, emptying included.
    pub version: u64,
    /// The discontinuity generation: bumped on every emptying ([`SunHeightfield::clear`]: a
    /// worldspace change, always, even with nothing published; an interior; switched off),
    /// never by a publication. Heights of two generations are not the same terrain:
    /// whatever was computed from an earlier one is dropped (terrain_shadows.rs, review of
    /// f8d532cca finding 2). Not the loader's [`HeightTracker::generation`], which restarts
    /// with every new loader; this one only grows.
    pub generation: u64,
    /// Lowest and highest valid height (0, 0 when none is valid).
    pub min: f32,
    pub max: f32,
    pub valid_texels: usize,
    /// Persistent [`IMAGE_FORMAT`] GPU texture (`side` × `side` with full max-height mip chain,
    /// row 0 southernmost; `TEXTURE_BINDING | STORAGE_BINDING | COPY_DST`). Created once per
    /// layout; each publication writes mip 0 (full or dirty cell sub-rects) in place via
    /// `queue.write_texture` and rebuilds mips `1..=max_mip` in [`update_heightfield_mips`].
    pub image: Option<Handle<Image>>,
}

impl SunHeightfield {
    pub fn is_empty(&self) -> bool {
        self.side == 0
    }

    /// The valid height at game (`x`, `y`), if any (requires CPU `heights`/`valid` to be kept).
    #[cfg_attr(not(test), allow(dead_code))] // for the shadow-height producer (#2671 T1)
    pub fn height_at(&self, x: f32, y: f32) -> Option<f32> {
        if self.is_empty() || self.heights.len() < self.side * self.side || self.valid.len() < self.side * self.side {
            return None;
        }
        let (fx, fy) = (((x - self.origin.x) / self.texel).floor(), ((y - self.origin.y) / self.texel).floor());
        let n = self.side as f32;
        if !(0.0..n).contains(&fx) || !(0.0..n).contains(&fy) {
            return None;
        }
        let i = fy as usize * self.side + fx as usize;
        (self.valid[i] != 0).then(|| self.heights[i])
    }

    /// Empty it (worldspace change, interior, switched off): a new version and a new
    /// generation, image dropped.
    fn clear(&mut self) {
        let (version, generation) = (self.version + 1, self.generation + 1);
        *self = SunHeightfield { version, generation, ..default() };
    }
}

/// Texel size, texels per side and loader threads: Physical lighting's finer grid, or the
/// display-value one.
fn grid_layout(physical: bool) -> (f32, usize, usize) {
    if physical {
        (PHYSICAL_TEXEL, PHYSICAL_SIDE, PHYSICAL_LOADER_THREADS)
    } else {
        (TEXEL, SIDE, LOADER_THREADS)
    }
}

/// What a heightfield is built as: the near map's layout ([`grid_layout`]) or the far map's
/// (docs/design/far-shadows.md §4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridSpec {
    pub texel: f32,
    pub side: usize,
    pub threads: usize,
    /// [`HeightGrid::with_recentre`].
    pub recentre: i32,
    /// Whether the Level-4 object LOD blocks raise the cells.
    pub objects: bool,
    /// The block cache's size in squares.
    pub cache_squares: usize,
    /// The far map: its log lines are tagged, its objects kept within the blocks' drawn reach.
    pub far: bool,
}

/// The near map's spec: [`grid_layout`], objects under Physical lighting only.
pub fn near_spec(physical: bool) -> GridSpec {
    let (texel, side, threads) = grid_layout(physical);
    GridSpec { texel, side, threads, recentre: RECENTRE_CELLS, objects: physical, cache_squares: LOD_BLOCK_CACHE_SQUARES, far: false }
}

/// The far map's spec [design: docs/design/far-shadows.md §4]: the near map's side, its texel
/// times [`FAR_TEXEL_RATIO`] (1,024 units display value, 512 Physical, 128 cells across), its
/// own recentring, one loader thread, and the object blocks in both lighting modes.
pub fn far_spec(physical: bool) -> GridSpec {
    let (texel, side, _) = grid_layout(physical);
    GridSpec {
        texel: texel * FAR_TEXEL_RATIO as f32,
        side,
        threads: FAR_LOADER_THREADS,
        recentre: FAR_RECENTRE_CELLS,
        objects: true,
        cache_squares: FAR_LOD_BLOCK_CACHE_SQUARES,
        far: true,
    }
}

impl GridSpec {
    /// The log lines' tag.
    fn tag(&self) -> &'static str {
        if self.far {
            "sun heightfield (far)"
        } else {
            "sun heightfield"
        }
    }
}

/// The far map keeps its object occluders within this many cells (Chebyshev) of the camera's
/// cell: the object blocks' drawn reach, `fBlockLoadDistance` (`lod::DEFAULT_FAR`, 125,000
/// units: 31 cells) [design: no shadow without its caster; a changed `--lod-distance` is not
/// followed].
pub fn far_object_rings() -> Option<i32> {
    object_cut_rings(crate::lod::DEFAULT_FAR)
}

/// What runs while wanted outdoors.
struct Work {
    spec: GridSpec,
    tracker: HeightTracker,
    loader: Loader,
    /// Address of the world index the loader reads (a new one restarts it).
    index: usize,
    /// When the footprint was placed or last moved (for the log).
    placed: Instant,
    last_publish: Option<Instant>,
    /// The cells published without their object occluders ([`ObjectRule`]).
    rule: ObjectRule,
    /// The far map's "built" line (the statics' line, for the near map) was logged since the
    /// footprint was placed or moved.
    built_told: bool,
    /// The placed statics are loaded (docs/design/far-shadows.md §9), and what their loading did.
    statics: bool,
    stats: Option<Arc<StaticsStats>>,
}

impl Work {
    fn new(world: &WorldData, game: Option<nvf_assets::GameData>, far: bool, statics: bool) -> Work {
        let physical = nvf_assets::authored::physical_pbr();
        let spec = if far { far_spec(physical) } else { near_spec(physical) };
        let tracker = HeightTracker::with_recentre(spec.texel, spec.side, spec.recentre);
        let statics_source = statics.then(StaticsSource::default);
        let stats = statics_source.as_ref().map(|s| s.stats.clone());
        let source = Arc::new(RecordSource {
            lo: world.lo,
            schema: world.schema,
            index: world.index,
            game: if spec.objects || statics { game } else { None },
            blocks: spec.objects,
            lod_worlds: Mutex::new(HashMap::new()),
            lod_blocks: Mutex::new(BlockCache::with_cap(spec.cache_squares)),
            statics: statics_source,
        });
        let loader = Loader::new(source, tracker.grid.step(), spec.threads);
        Work {
            spec,
            tracker,
            loader,
            index: world.index as *const WorldIndex as usize,
            placed: Instant::now(),
            last_publish: None,
            rule: ObjectRule::default(),
            built_told: false,
            statics,
            stats,
        }
    }
}

/// Whether the near map loads the placed statics (docs/design/far-shadows.md §9): the Terrain
/// shadows row (never the light in the air alone) unless the developer aid
/// `NVF_PLAY_DEBUG_TERRAIN_SHADOWS_STATICS=off` says no; set by terrain_shadows.rs `follow_far`.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StaticsWanted(pub bool);

#[derive(Resource, Default)]
pub(crate) struct HeightWork(Option<Work>);

/// Whether the far map's heightfield is built (docs/design/far-shadows.md): off by default;
/// terrain_shadows.rs `follow_far` sets it from the Terrain shadows row (never from the light
/// in the air alone) unless the developer aid `NVF_PLAY_DEBUG_TERRAIN_SHADOWS_FAR=off` says no.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FarHeightfieldWanted(pub bool);

/// The far map's last published heightfield: a [`SunHeightfield`] of the far layout
/// ([`far_spec`]), with its own version and generation. Empty while off.
#[derive(Resource, Default)]
pub struct FarSunHeightfield(pub SunHeightfield);

#[derive(Resource, Default)]
pub(crate) struct FarHeightWork(Option<Work>);

/// The near map published in this frame: the far map then waits a frame, so full mip-0
/// uploads (on placement or recentring) never fall in the same frame (review of the far map,
/// finding 6) [design].
#[derive(Resource, Default)]
pub(crate) struct NearPublishedThisFrame(bool);

/// Whether [`SunHeightfield`] retains CPU copies of `heights` and `valid` on publication
/// (only true when `NVF_PLAY_DEBUG_TERRAIN_SHADOW_DUMP` is set). [`FarSunHeightfield`] never
/// keeps CPU copies.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeepHeightfieldCpu(pub bool);

/// One cell-sized mip-0 sub-rectangle (`per_cell × per_cell` `Rg32Float` texels) for
/// `queue.write_texture`.
#[derive(Clone, Debug)]
struct CellPatch {
    x: u32,
    y: u32,
    data: Vec<u8>,
}

/// Mip-0 upload queued by [`publish`] on the main world and applied in place on the render
/// world by [`update_heightfield_mips`] before generating mips `1..=max_mip` on the GPU.
#[derive(Clone, Debug)]
struct HeightUpload {
    image: AssetId<Image>,
    side: u32,
    version: u64,
    payload: UploadPayload,
    owner: ImageOwner,
}

/// Whether the main world still holds an upload's image. It keeps no image alive itself.
#[derive(Clone, Debug)]
struct ImageOwner(Option<Weak<StrongHandle>>);

impl ImageOwner {
    fn of(handle: &Handle<Image>) -> Self {
        match handle {
            Handle::Strong(strong) => Self(Some(Arc::downgrade(strong))),
            Handle::Uuid(..) => Self(None),
        }
    }

    /// False once every handle is gone: the map was cleared, or published into a new image.
    fn holds_image(&self) -> bool {
        self.0.as_ref().is_none_or(|w| w.strong_count() > 0)
    }
}

#[derive(Clone, Debug)]
enum UploadPayload {
    Full(Vec<u8>),
    Patches { per_cell: u32, patches: Vec<CellPatch> },
}

/// Main-world -> render-world mip-0 upload queue (shared `Arc<Mutex<_>>` so uploads move once
/// with zero `ExtractResource` cloning).
#[derive(Resource, Clone, Default)]
pub(crate) struct HeightfieldUploadQueue(Arc<Mutex<Vec<HeightUpload>>>);

impl HeightfieldUploadQueue {
    fn push(&self, upload: HeightUpload) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(upload);
    }

    fn drain_into(&self, dst: &mut Vec<HeightUpload>) {
        let mut q = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        dst.append(&mut *q);
    }
}

/// Uploads drained from [`HeightfieldUploadQueue`] during [`ExtractSchedule`] so frame `N`'s
/// [`update_heightfield_mips`] only ever sees heightfield versions from frame `<= N` (matching
/// `terrain_shadows::ShadowJob`'s extraction boundary under pipelined rendering).
#[derive(Resource, Default)]
pub(crate) struct ExtractedHeightUploads(Vec<HeightUpload>);

fn extract_heightfield_uploads(uploads: Res<HeightfieldUploadQueue>, mut extracted: ResMut<ExtractedHeightUploads>) {
    uploads.drain_into(&mut extracted.0);
}

/// Render-world readiness state: the latest heightfield `version` whose mip-0 upload AND GPU
/// max-height mip pyramid have been recorded for each persistent heightfield `AssetId<Image>`.
#[derive(Resource, Default)]
pub(crate) struct HeightfieldMipState {
    ready: HashMap<AssetId<Image>, u64>,
    tracked: HashMap<AssetId<Image>, u64>,
}

impl HeightfieldMipState {
    /// True when `image` has its GPU max-mip pyramid built for the exact requested `version`
    /// (or when `image` was never managed by [`HeightfieldUploadQueue`], e.g. external/test
    /// textures). Exact matching prevents a stale shadow job from marching against a persistent
    /// texture that has already been overwritten in place with a newer version.
    pub(crate) fn is_ready(&self, image: AssetId<Image>, version: u64) -> bool {
        if version == 0 {
            return true;
        }
        match self.ready.get(&image) {
            Some(&v) => v == version,
            None => !self.tracked.contains_key(&image),
        }
    }
}

/// Cached per-mip bind groups for one persistent heightfield GPU texture.
struct MipChain {
    texture_id: TextureId,
    side: u32,
    mips: u32,
    /// `(bind_group, dispatch_groups)` for each mip step `m = 1..mips`.
    steps: Vec<(BindGroup, u32)>,
}

/// Render-world compute pipeline and cached per-mip bind groups for GPU max-height mipmaps.
#[derive(Resource, Default)]
pub(crate) struct MipPipeline {
    layout: Option<BindGroupLayoutDescriptor>,
    id: Option<CachedComputePipelineId>,
    pending: Vec<HeightUpload>,
    needs_mips: HashMap<AssetId<Image>, u64>,
    chains: HashMap<AssetId<Image>, MipChain>,
}

impl MipPipeline {
    /// Take the uploads whose GPU image is `prepared`, in order. The others stay pending for as
    /// long as the main world holds their image, however many frames that takes: `publish` has
    /// already marked its grid published, so a dropped full upload would leave mip 0 empty until
    /// the next recentre.
    fn take_prepared(&mut self, prepared: impl Fn(AssetId<Image>) -> bool) -> Vec<HeightUpload> {
        let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|u| prepared(u.image));
        self.pending = waiting.into_iter().filter(|u| u.owner.holds_image()).collect();
        ready
    }
}

const MIP_WORKGROUP: u32 = 8;

fn mip_layout_descriptor() -> BindGroupLayoutDescriptor {
    BindGroupLayoutDescriptor::new(
        "sun_heightfield_mips_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_storage_2d(IMAGE_FORMAT, StorageTextureAccess::WriteOnly),
            ),
        ),
    )
}

/// Render-world system (runs in `RenderGraphSystems::Begin` before `produce_terrain_shadows`):
/// applies pending mip-0 uploads via `queue.write_texture` into each persistent heightfield
/// texture and dispatches `sun_heightfield_mips.wesl` to rebuild mips `1..=max_mip` on the GPU.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_heightfield_mips(
    mut extracted: ResMut<ExtractedHeightUploads>,
    mut mip_state: ResMut<HeightfieldMipState>,
    mut pipe: ResMut<MipPipeline>,
    cache: Res<PipelineCache>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    (device, queue): (Res<RenderDevice>, Res<RenderQueue>),
    assets: Res<AssetServer>,
    mut ctx: RenderContext,
) {
    pipe.pending.append(&mut extracted.0);

    // Record every seen image so `HeightfieldMipState::is_ready` holds terrain_shadows back
    // until both its mip-0 upload and its GPU max-mip pyramid are recorded.
    for u in &pipe.pending {
        mip_state.tracked.entry(u.image).and_modify(|v| *v = (*v).max(u.version)).or_insert(u.version);
    }

    // If a later Full upload exists for an image, drop all earlier uploads for that same image.
    let mut latest_full: HashMap<AssetId<Image>, usize> = HashMap::new();
    for (idx, u) in pipe.pending.iter().enumerate() {
        if matches!(u.payload, UploadPayload::Full(_)) {
            latest_full.insert(u.image, idx);
        }
    }
    if !latest_full.is_empty() {
        let mut idx = 0usize;
        pipe.pending.retain(|u| {
            let keep = latest_full.get(&u.image).is_none_or(|&f| idx >= f);
            idx += 1;
            keep
        });
    }

    // Apply mip-0 uploads whose GpuImage is prepared; the others wait for theirs.
    for u in pipe.take_prepared(|id| gpu_images.get(id).is_some()) {
        let Some(gpu) = gpu_images.get(u.image) else { continue };
        if gpu.texture.width() != u.side
            || gpu.texture.height() != u.side
            || gpu.texture.format() != IMAGE_FORMAT
            || !gpu.texture.usage().contains(TextureUsages::COPY_DST)
        {
            continue;
        }
        match &u.payload {
            UploadPayload::Full(data) => {
                if data.len() == (u.side as usize) * (u.side as usize) * 8 {
                    let mut dst = gpu.texture.as_image_copy();
                    dst.mip_level = 0;
                    queue.write_texture(
                        dst,
                        data,
                        TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(u.side * 8), rows_per_image: Some(u.side) },
                        Extent3d { width: u.side, height: u.side, depth_or_array_layers: 1 },
                    );
                }
            }
            UploadPayload::Patches { per_cell, patches } => {
                let expected = (*per_cell as usize) * (*per_cell as usize) * 8;
                for p in patches {
                    if p.data.len() != expected || p.x + *per_cell > u.side || p.y + *per_cell > u.side {
                        continue;
                    }
                    let mut dst = gpu.texture.as_image_copy();
                    dst.mip_level = 0;
                    dst.origin = Origin3d { x: p.x, y: p.y, z: 0 };
                    queue.write_texture(
                        dst,
                        &p.data,
                        TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(*per_cell * 8), rows_per_image: Some(*per_cell) },
                        Extent3d { width: *per_cell, height: *per_cell, depth_or_array_layers: 1 },
                    );
                }
            }
        }
        pipe.needs_mips.entry(u.image).and_modify(|v| *v = (*v).max(u.version)).or_insert(u.version);
    }

    // Prune cached mip chains and readiness entries for dropped/cleared heightfield images.
    let pipe = &mut *pipe;
    let pending_ids = &pipe.pending;
    let is_live = |id: &AssetId<Image>| gpu_images.get(*id).is_some() || pending_ids.iter().any(|u| u.image == *id);
    pipe.chains.retain(|id, _| is_live(id));
    pipe.needs_mips.retain(|id, _| is_live(id));
    mip_state.ready.retain(|id, _| is_live(id));
    mip_state.tracked.retain(|id, _| is_live(id));

    if pipe.needs_mips.is_empty() {
        return;
    }

    let id = match pipe.id {
        Some(id) => id,
        None => {
            let layout = mip_layout_descriptor();
            let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some("sun_heightfield_mips_pipeline".into()),
                layout: vec![layout.clone()],
                shader: assets.load("embedded://nvforever/sun_heightfield_mips.wesl"),
                entry_point: Some("downsample".into()),
                zero_initialize_workgroup_memory: false,
                ..default()
            });
            pipe.layout = Some(layout);
            pipe.id = Some(id);
            id
        }
    };
    let (Some(pipeline), Some(layout_desc)) = (cache.get_compute_pipeline(id), pipe.layout.as_ref()) else {
        return;
    };
    let layout = cache.get_bind_group_layout(layout_desc);
    let jobs: Vec<(AssetId<Image>, u64)> = pipe.needs_mips.drain().collect();
    let mut dispatches: Vec<AssetId<Image>> = Vec::with_capacity(jobs.len());
    for (asset_id, version) in jobs {
        let Some(gpu) = gpu_images.get(asset_id) else { continue };
        let mips = gpu.texture.mip_level_count();
        let side = gpu.texture.width();
        if mips <= 1 || !gpu.texture.usage().contains(TextureUsages::STORAGE_BINDING) {
            mip_state.ready.insert(asset_id, version);
            continue;
        }
        let tex_id = gpu.texture.id();
        let needs_rebuild = pipe.chains.get(&asset_id).is_none_or(|c| c.texture_id != tex_id || c.side != side || c.mips != mips);
        if needs_rebuild {
            let views: Vec<_> = (0..mips)
                .map(|level| {
                    gpu.texture.create_view(&TextureViewDescriptor {
                        label: Some("sun_heightfield_mip_view"),
                        format: Some(IMAGE_FORMAT),
                        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2),
                        usage: None,
                        aspect: TextureAspect::All,
                        base_mip_level: level,
                        mip_level_count: Some(1),
                        base_array_layer: 0,
                        array_layer_count: Some(1),
                    })
                })
                .collect();
            let mut steps = Vec::with_capacity(mips as usize - 1);
            for m in 1..mips {
                let dst_side = (side >> m).max(1);
                let group = device.create_bind_group(
                    "sun_heightfield_mip_step",
                    &layout,
                    &BindGroupEntries::sequential((&views[m as usize - 1], &views[m as usize])),
                );
                steps.push((group, dst_side.div_ceil(MIP_WORKGROUP)));
            }
            pipe.chains.insert(asset_id, MipChain { texture_id: tex_id, side, mips, steps });
        }
        dispatches.push(asset_id);
        mip_state.ready.insert(asset_id, version);
    }
    if dispatches.is_empty() {
        return;
    }
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("sun_heightfield_mips"), timestamp_writes: None });
    pass.set_pipeline(pipeline);
    for asset_id in dispatches {
        if let Some(chain) = pipe.chains.get(&asset_id) {
            for (group, groups) in &chain.steps {
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(*groups, *groups, 1);
            }
        }
    }
}

pub struct SunHeightfieldPlugin;

impl Plugin for SunHeightfieldPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "sun_heightfield_mips.wesl");
        if nvf_play::dialogue::debug_switch(std::env::var("NVF_PLAY_DEBUG_SUN_HEIGHTFIELD").ok().as_deref()) {
            app.insert_resource(SunHeightfieldWanted(true));
        } else {
            app.init_resource::<SunHeightfieldWanted>();
        }
        let keep_cpu = std::env::var_os("NVF_PLAY_DEBUG_TERRAIN_SHADOW_DUMP").is_some_and(|v| !v.is_empty());
        let uploads = HeightfieldUploadQueue::default();
        app.insert_resource(KeepHeightfieldCpu(keep_cpu))
            .insert_resource(uploads.clone())
            .init_resource::<SunHeightfield>()
            .init_resource::<HeightWork>()
            .add_systems(
                Update,
                (stop_heightfield.run_if(|w: Res<SunHeightfieldWanted>| w.is_changed() && !w.0), update_heightfield.run_if(|w: Res<SunHeightfieldWanted>| w.0))
                    .chain()
                    .after(crate::world::stream),
            );
        app.init_resource::<StaticsWanted>().init_resource::<NearPublishedThisFrame>();
        app.init_resource::<FarHeightfieldWanted>().init_resource::<FarSunHeightfield>().init_resource::<FarHeightWork>().add_systems(
            Update,
            (
                stop_far_heightfield.run_if(|w: Res<FarHeightfieldWanted>| w.is_changed() && !w.0),
                update_far_heightfield.run_if(|w: Res<FarHeightfieldWanted>| w.0),
            )
                .chain()
                .after(update_heightfield),
        );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .insert_resource(uploads)
            .init_resource::<ExtractedHeightUploads>()
            .init_resource::<HeightfieldMipState>()
            .init_resource::<MipPipeline>()
            .add_systems(ExtractSchedule, extract_heightfield_uploads)
            .add_systems(RenderGraph, update_heightfield_mips.in_set(RenderGraphSystems::Begin));
    }
}

/// Switched off: stop the loader, free everything.
pub(crate) fn stop_heightfield(mut work: ResMut<HeightWork>, mut field: ResMut<SunHeightfield>) {
    if work.0.take().is_some() || !field.is_empty() {
        field.clear();
        info!("sun heightfield: off");
    }
}

/// The far map switched off: stop its loader, free everything.
pub(crate) fn stop_far_heightfield(mut work: ResMut<FarHeightWork>, mut field: ResMut<FarSunHeightfield>) {
    if work.0.take().is_some() || !field.0.is_empty() {
        field.0.clear();
        info!("sun heightfield (far): off");
    }
}

/// What a heightfield's update reads of the frame.
struct Frame<'a> {
    world: &'a WorldData,
    game: Option<&'a nvf_assets::GameData>,
    interior: bool,
    /// The camera's cell (the arrival's while travelling).
    at: Option<Cell>,
    /// The last cascade's far bound while the sun casts shadow maps.
    reach: Option<f32>,
    /// The near-only statics' drawn reach in rings ([`statics_drawn_rings`]), from the settings.
    statics_rings: Option<i32>,
    /// Hold a due publication back this frame (the far map, after the near map published).
    hold: bool,
    /// Retain CPU copies of `heights` and `valid` on [`SunHeightfield`] (only for `DumpAid`).
    keep_cpu: bool,
}

/// The camera's cell and the sun's cascade reach for this frame.
fn frame_inputs(streamer: &Streamer, camera: &Query<&GlobalTransform, crate::fly::WorldCamera>, suns: &Query<(&DirectionalLight, &CascadeShadowConfig), With<crate::sky::Sun>>) -> (Option<Cell>, Option<f32>) {
    let at = streamer.arrival.or_else(|| {
        camera.single().ok().map(|cam| {
            let g = bevy_to_game(cam.translation());
            cell_of(g.x, g.y)
        })
    });
    let reach = suns.iter().find(|(light, _)| light.shadow_maps_enabled).and_then(|(_, config)| config.bounds.last().copied());
    (at, reach)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update_heightfield(
    world: Option<Res<WorldData>>,
    game: Option<Res<nvf_assets::GameData>>,
    streamer: Option<Res<Streamer>>,
    camera: Query<&GlobalTransform, crate::fly::WorldCamera>,
    suns: Query<(&DirectionalLight, &CascadeShadowConfig), With<crate::sky::Sun>>,
    mut work: ResMut<HeightWork>,
    mut field: ResMut<SunHeightfield>,
    mut images: ResMut<Assets<Image>>,
    (statics, graphics): (Option<Res<StaticsWanted>>, Option<Res<crate::graphics::Graphics>>),
    (mut published, keep_cpu, uploads): (
        ResMut<NearPublishedThisFrame>,
        Option<Res<KeepHeightfieldCpu>>,
        Option<Res<HeightfieldUploadQueue>>,
    ),
) {
    published.0 = false;
    let (Some(world), Some(streamer)) = (world, streamer) else { return };
    let (at, reach) = frame_inputs(&streamer, &camera, &suns);
    let statics_rings = graphics.map(|g| statics_drawn_rings(g.full_detail.radius()));
    let frame = Frame {
        world: &world,
        game: game.as_deref(),
        interior: streamer.interior.is_some(),
        at,
        reach,
        statics_rings,
        hold: false,
        keep_cpu: keep_cpu.is_some_and(|k| k.0),
    };
    let statics = statics.is_some_and(|s| s.0);
    published.0 = drive(&mut work.0, &mut field, &mut images, uploads.as_deref(), (false, statics), &frame);
}

/// The far map's heightfield (docs/design/far-shadows.md): [`update_heightfield`]'s rules on
/// the far layout.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_far_heightfield(
    world: Option<Res<WorldData>>,
    game: Option<Res<nvf_assets::GameData>>,
    streamer: Option<Res<Streamer>>,
    camera: Query<&GlobalTransform, crate::fly::WorldCamera>,
    suns: Query<(&DirectionalLight, &CascadeShadowConfig), With<crate::sky::Sun>>,
    mut work: ResMut<FarHeightWork>,
    mut field: ResMut<FarSunHeightfield>,
    mut images: ResMut<Assets<Image>>,
    (near, uploads): (Option<ResMut<NearPublishedThisFrame>>, Option<Res<HeightfieldUploadQueue>>),
) {
    // Read and cleared, so a frame without the near map's update holds nothing back.
    let hold = near.is_some_and(|mut n| std::mem::take(&mut n.0));
    let (Some(world), Some(streamer)) = (world, streamer) else { return };
    let (at, reach) = frame_inputs(&streamer, &camera, &suns);
    let frame = Frame { world: &world, game: game.as_deref(), interior: streamer.interior.is_some(), at, reach, statics_rings: None, hold, keep_cpu: false };
    drive(&mut work.0, &mut field.0, &mut images, uploads.as_deref(), (true, false), &frame);
}

/// One heightfield's update (the near map's or the far map's, `far`; with the placed statics,
/// `statics`): interiors empty it, a new world index or the statics switched restarts the
/// loader, a worldspace change starts over, the window follows the camera, finished cells are
/// taken and the grid is published when due (and not held back, `Frame::hold`). True when it
/// published.
fn drive(
    slot: &mut Option<Work>,
    field: &mut SunHeightfield,
    images: &mut Assets<Image>,
    uploads: Option<&HeightfieldUploadQueue>,
    (far, statics): (bool, bool),
    f: &Frame,
) -> bool {
    let tag = if far { "sun heightfield (far)" } else { "sun heightfield" };
    if slot.as_ref().is_some_and(|w| w.statics != statics) {
        // Its heights are other heights now: start over, as for another worldspace.
        *slot = None;
        field.clear();
        info!("{tag}: placed statics {}, starting over", if statics { "on" } else { "off" });
    }
    if f.interior {
        if slot.take().is_some() || !field.is_empty() {
            field.clear();
            info!("{tag}: interior, nothing kept");
        }
        return false;
    }
    let index = f.world.index as *const WorldIndex as usize;
    if slot.as_ref().is_none_or(|w| w.index != index) {
        *slot = Some(Work::new(f.world, f.game.cloned(), far, statics));
    }
    let Some(w) = slot.as_mut() else { return false };
    if w.tracker.world() != Some(f.world.world) {
        w.tracker.begin(f.world.world);
        w.loader.schedule(Vec::new());
        w.loader.clear_done();
        w.last_publish = None;
        w.built_told = false;
        // Always, even when nothing was published: the new generation tells the shadow
        // producer that whatever it holds or computes was of another worldspace, and this
        // same update can publish the new world's first heights before it runs.
        field.clear();
        info!("{tag}: worldspace {:08X}, generation {}", f.world.world, w.tracker.generation());
    }
    // The object occluders stay out of the cells the sun's cascades reach (#6482): the
    // last cascade's far bound, while the sun casts shadow maps. The far map keeps them only
    // within the object blocks' drawn reach.
    let cut = f.at.zip(f.reach.and_then(object_cut_rings)).map(|(at, rings)| ObjectCut { at, rings });
    let reach = if w.spec.far { f.at.zip(far_object_rings()).map(|(at, rings)| ObjectCut { at, rings }) } else { None };
    // The statics drawn only near the camera stay within their drawn reach (§9 of
    // docs/design/far-shadows.md); without statics loaded there are none to leave out.
    let statics_reach = if w.statics { f.at.zip(f.statics_rings).map(|(at, rings)| ObjectCut { at, rings }) } else { None };
    let rule = ObjectRule { cut, reach, statics: statics_reach };
    if let Some(requests) = f.at.and_then(|at| w.tracker.follow_for_rule(at, rule)) {
        w.placed = Instant::now();
        w.built_told = false;
        w.loader.schedule(requests);
    }
    if w.statics {
        if let Some(upgrades) = w.tracker.upgrade_near_statics(rule) {
            w.loader.prepend(upgrades);
        }
    }
    let mut taken = 0;
    for _ in 0..RESULTS_SCANNED_PER_FRAME {
        if taken >= RESULTS_PER_FRAME {
            break;
        }
        let Some(r) = w.loader.try_recv() else { break };
        let heights = r.tile.is_some();
        if w.tracker.accept(r) && heights {
            taken += 1;
        }
    }
    let pending = w.tracker.grid.pending();
    let due = pending == 0 || w.last_publish.is_none_or(|t| t.elapsed().as_secs_f32() >= PUBLISH_INTERVAL_SECS);
    if (w.tracker.grid.changed() || w.tracker.grid.rule_differs(w.rule, rule)) && due && !f.hold {
        publish(w, pending, rule, f.keep_cpu, field, images, uploads);
        return true;
    }
    false
}

/// Publish the grid into [`SunHeightfield`]: updates metadata in O(`cells²`), reuses the
/// persistent `Rg32Float` GPU texture, queues a full mip-0 upload or dirty cell sub-rect
/// patches for [`update_heightfield_mips`], and logs it.
fn publish(
    w: &mut Work,
    pending: usize,
    rule: ObjectRule,
    keep_cpu: bool,
    field: &mut SunHeightfield,
    images: &mut Assets<Image>,
    uploads: Option<&HeightfieldUploadQueue>,
) {
    let started = Instant::now();
    let tag = w.spec.tag();
    let g = &mut w.tracker.grid;
    let Some(origin) = g.origin() else { return };
    let (valid_texels, min, max) = g.stats_for_rule(rule);
    if keep_cpu {
        g.heights_rule(rule, &mut field.heights);
        field.valid.clear();
        field.valid.extend_from_slice(g.valid());
    } else if !field.heights.is_empty() || !field.valid.is_empty() {
        field.heights = Vec::new();
        field.valid = Vec::new();
    }
    let side = g.side();
    let mips = max_mip_level(side) + 1;
    let recreated = field.image.is_none() || field.side != side;
    if recreated {
        field.image = Some(images.add(uninit_heightfield_image(side, mips)));
    }
    field.origin = origin;
    field.texel = g.texel();
    field.side = side;
    field.min = min;
    field.max = max;
    field.valid_texels = valid_texels;
    field.version += 1;
    if let (Some(uploads), Some(handle)) = (uploads, field.image.as_ref()) {
        let cells_total = g.cells() * g.cells();
        let payload = if recreated || g.full_dirty {
            UploadPayload::Full(g.pack_mip0_for_rule(rule))
        } else {
            let dirty = g.dirty_cells_for_rule(w.rule, rule);
            if dirty.len() * 4 > cells_total {
                UploadPayload::Full(g.pack_mip0_for_rule(rule))
            } else {
                let patches: Vec<CellPatch> = dirty.into_iter().filter_map(|s| g.pack_cell_patch(s, rule)).collect();
                UploadPayload::Patches { per_cell: g.per_cell as u32, patches }
            }
        };
        uploads.push(HeightUpload { image: handle.id(), side: side as u32, version: field.version, payload, owner: ImageOwner::of(handle) });
    }
    let cells = g.cells();
    g.mark_published();
    w.rule = rule;
    w.last_publish = Some(Instant::now());
    let percent = 100.0 * field.valid_texels as f32 / (field.side * field.side) as f32;
    let line = format!(
        "{tag}: origin ({:.0},{:.0}) texel {} side {} valid {:.1}% min {:.0} max {:.0} version {} in {:.2} ms; {} cells pending, {:.0} ms since the footprint was placed{}{}",
        field.origin.x,
        field.origin.y,
        field.texel,
        field.side,
        percent,
        field.min,
        field.max,
        field.version,
        started.elapsed().as_secs_f64() * 1000.0,
        pending,
        w.placed.elapsed().as_secs_f64() * 1000.0,
        rule.cut.map_or(String::new(), |c| format!("; no object occluders within {} cells of ({},{})", c.rings, c.at.0, c.at.1)),
        rule.reach.map_or(String::new(), |r| format!("; object occluders only within {} cells", r.rings))
    );
    if !w.spec.far {
        info!("{line}");
        // The placed statics: one line once per build (§9 of docs/design/far-shadows.md).
        if let Some(stats) = w.stats.as_ref().filter(|_| pending == 0 && !w.built_told) {
            w.built_told = true;
            info!(
                "{tag}: statics: {} references rasterised ({} visible when distant) from {} models in {:.0} ms of the loader threads, {:.0} ms since the footprint was placed{}",
                stats.casters.swap(0, Ordering::Relaxed),
                stats.distant.swap(0, Ordering::Relaxed),
                stats.models.swap(0, Ordering::Relaxed),
                stats.nanos.swap(0, Ordering::Relaxed) as f64 / 1.0e6,
                w.placed.elapsed().as_secs_f64() * 1000.0,
                rule.statics.map_or(String::new(), |s| format!("; near-only statics within {} cells", s.rings))
            );
        }
        return;
    }
    // The far map: every publication at debug level, and one line once per build (the
    // footprint placed or moved and every cell in) [design: docs/design/far-shadows.md §4].
    debug!("{line}");
    if pending == 0 && !w.built_told {
        w.built_told = true;
        info!(
            "{tag}: built: span {:.0} units ({} cells), texel {}, side {}, valid {:.1}%, {:.0} ms since placed",
            field.texel * field.side as f32,
            cells,
            field.texel,
            field.side,
            percent,
            w.placed.elapsed().as_secs_f64() * 1000.0
        );
    }
}

/// Maximum exact power-of-two mip index for a `side x side` heightfield (`side >> max_mip` is exact).
/// For 512 this is 9 (10 mip levels: 512..=1); for 96 this is 5 (6 mip levels: 96..=3).
pub fn max_mip_level(side: usize) -> u32 {
    if side == 0 { 0 } else { side.trailing_zeros() }
}

/// Build the Tevs 2008 maximum-height mip pyramid on the CPU (reference for tests and CPU
/// shadow-height mirrors): each level `m` stores `(max_valid_height, any_valid)` over the
/// `2^m x 2^m` footprint in `heights` [documented: Tevs, Ihrke & Seidel, "Maximum Mipmaps for
/// Fast, Accurate, and Scalable Dynamic Height Field Rendering", I3D 2008].
#[cfg_attr(not(test), allow(dead_code))]
pub fn build_max_mip_pyramid(heights: &[f32], valid: &[u8], side: usize) -> Vec<(usize, Vec<f32>, Vec<u8>)> {
    let levels = max_mip_level(side) as usize + 1;
    let mut pyramid = Vec::with_capacity(levels);
    pyramid.push((side, heights.to_vec(), valid.to_vec()));
    for _ in 1..levels {
        let (prev_side, prev_h, prev_v) = pyramid.last().unwrap();
        let next_side = prev_side / 2;
        let mut next_h = vec![INVALID_HEIGHT; next_side * next_side];
        let mut next_v = vec![0u8; next_side * next_side];
        for y in 0..next_side {
            let sy = y * 2;
            for x in 0..next_side {
                let sx = x * 2;
                let mut best = INVALID_HEIGHT;
                let mut any = 0u8;
                for dy in 0..2 {
                    let row = (sy + dy) * prev_side;
                    for dx in 0..2 {
                        let idx = row + sx + dx;
                        if prev_v[idx] != 0 {
                            if any == 0 || prev_h[idx] > best {
                                best = prev_h[idx];
                            }
                            any = 1;
                        }
                    }
                }
                let dst = y * next_side + x;
                next_h[dst] = best;
                next_v[dst] = any;
            }
        }
        pyramid.push((next_side, next_h, next_v));
    }
    pyramid
}

/// CPU mirror of `sun_heightfield_mips.wesl` (`downsample`): reduces one `prev_side × prev_side`
/// `(height, valid_f32)` mip level into `(prev_side / 2)²` texels.
#[cfg_attr(not(test), allow(dead_code))]
pub fn downsample_mip_step(prev: &[(f32, f32)], prev_side: usize) -> Vec<(f32, f32)> {
    let dst_side = prev_side / 2;
    let mut out = Vec::with_capacity(dst_side * dst_side);
    for y in 0..dst_side {
        let sy = y * 2;
        for x in 0..dst_side {
            let sx = x * 2;
            let a = prev[sy * prev_side + sx];
            let b = prev[sy * prev_side + sx + 1];
            let c = prev[(sy + 1) * prev_side + sx];
            let d = prev[(sy + 1) * prev_side + sx + 1];
            let mut best = INVALID_HEIGHT;
            let mut any = 0.0f32;
            for (h, v) in [a, b, c, d] {
                if v > 0.5 {
                    if any < 0.5 || h > best {
                        best = h;
                    }
                    any = 1.0;
                }
            }
            out.push((best, any));
        }
    }
    out
}

/// The [`IMAGE_FORMAT`] texels: height, then 1.0 valid / 0.0 invalid, little-endian.
#[cfg_attr(not(test), allow(dead_code))]
pub fn image_bytes(heights: &[f32], valid: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(heights.len() * 8);
    for (&h, &v) in heights.iter().zip(valid) {
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&(if v != 0 { 1.0f32 } else { 0.0 }).to_le_bytes());
    }
    out
}

/// Uninitialized persistent `Rg32Float` GPU texture with `mips` levels (`TEXTURE_BINDING |
/// STORAGE_BINDING | COPY_DST`): mip 0 is written in place via `queue.write_texture` and mips
/// `1..mips` are generated on the GPU by [`update_heightfield_mips`].
fn uninit_heightfield_image(side: usize, mips: u32) -> Image {
    let mut image = Image {
        data: None,
        texture_descriptor: bevy::render::render_resource::TextureDescriptor {
            label: Some("nvf_sun_heightfield"),
            size: Extent3d { width: side as u32, height: side as u32, depth_or_array_layers: 1 },
            mip_level_count: mips.max(1),
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: IMAGE_FORMAT,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        },
        sampler: ImageSampler::nearest(),
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..default()
    };
    image.data_order = bevy::render::render_resource::TextureDataOrder::LayerMajor;
    image
}

/// CPU reference for the shadow-height producer (T1): for every texel centre p,
/// S(p) = max over t > 0 of [H(p + t·d) − t·tan(e)], where `light_dir` points towards
/// the light (game space: x east, y north, z up), d is its horizontal direction and e its
/// elevation. H is the texel's height, constant over its square, so along the ray the
/// maximum over a texel is where the ray enters it: the march visits every texel the ray
/// crosses (a grid traversal, a texel touched at a corner included) and is exact for that
/// H. The receiver's own texel is left out (its maximum includes the receiver's own ground,
/// so it would shadow every slope; T1 must make the same choice or bias for it). Invalid
/// texels cast nothing; no occluder (or the light at or below the horizon, or straight
/// overhead) gives [`INVALID_HEIGHT`]. A receiver at height z is shadowed when z < S
/// ([`shadowed`]).
#[cfg_attr(not(test), allow(dead_code))] // the reference T1's GPU producer is tested against
pub fn shadow_height_reference(heights: &[f32], valid: &[u8], side: usize, texel: f32, light_dir: Vec3) -> Vec<f32> {
    assert_eq!(heights.len(), side * side);
    assert_eq!(valid.len(), side * side);
    let mut out = vec![INVALID_HEIGHT; side * side];
    let flat = light_dir.truncate();
    let horizontal = flat.length();
    if light_dir.z <= 0.0 || horizontal <= 1e-6 {
        return out;
    }
    let dir = flat / horizontal;
    let rise = light_dir.z / horizontal * texel;
    let Some(top) = heights.iter().zip(valid).filter(|(_, &v)| v != 0).map(|(&h, _)| h).reduce(f32::max) else { return out };
    for (i, s) in out.iter_mut().enumerate() {
        *s = march(heights, valid, side, (i % side, i / side), dir, rise, top);
    }
    out
}

/// One receiver texel's S: `rise` is the height lost per texel of horizontal distance.
fn march(heights: &[f32], valid: &[u8], side: usize, (col, row): (usize, usize), dir: Vec2, rise: f32, top: f32) -> f32 {
    let axis = |d: f32| -> (i64, f32) {
        if d == 0.0 {
            (0, f32::INFINITY)
        } else {
            (if d > 0.0 { 1 } else { -1 }, 1.0 / d.abs())
        }
    };
    let ((step_x, delta_x), (step_y, delta_y)) = (axis(dir.x), axis(dir.y));
    // From the texel centre the first edge on each axis is half a texel away.
    let (mut next_x, mut next_y) = (0.5 * delta_x, 0.5 * delta_y);
    let (mut x, mut y) = (col as i64, row as i64);
    let n = side as i64;
    let mut best = INVALID_HEIGHT;
    loop {
        let t = if next_x < next_y {
            x += step_x;
            let t = next_x;
            next_x += delta_x;
            t
        } else {
            y += step_y;
            let t = next_y;
            next_y += delta_y;
            t
        };
        if x < 0 || y < 0 || x >= n || y >= n {
            break;
        }
        let fall = t * rise;
        if top - fall <= best {
            break;
        }
        let i = (y * n + x) as usize;
        if valid[i] != 0 {
            best = best.max(heights[i] - fall);
        }
    }
    best
}

/// Whether a receiver at height `z` lies in the shadow of shadow height `s`.
#[cfg_attr(not(test), allow(dead_code))] // the reference T1's GPU producer is tested against
pub fn shadowed(z: f32, s: f32) -> bool {
    z < s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LAND grids from a function of world and cell (flat at its value; `None`: no LAND).
    struct Synthetic(fn(u32, Cell) -> Option<f32>);

    impl HeightSource for Synthetic {
        fn cell_heights(&self, world: u32, cell: Cell) -> Option<Vec<f32>> {
            (self.0)(world, cell).map(|h| vec![h; LAND_SIDE * LAND_SIDE])
        }
    }

    fn per_cell() -> usize {
        (CELL_SIZE / TEXEL) as usize
    }

    /// Index of texel (`tx`, `ty`) of the cell `slot` cells east and north of the origin.
    fn texel_of(cell: (usize, usize), (tx, ty): (usize, usize)) -> usize {
        (cell.1 * per_cell() + ty) * SIDE + cell.0 * per_cell() + tx
    }

    #[test]
    fn height_tiles_negative_coordinates() {
        let mut g = HeightGrid::new(TEXEL, SIDE);
        assert!(g.follow((-3, -2)));
        assert_eq!(g.centre(), Some((-3, -2)));
        assert_eq!(g.origin(), Some(Vec2::new(-19.0 * CELL_SIZE, -18.0 * CELL_SIZE)));
        let tile: Vec<f32> = (0..256).map(|i| -500.0 + i as f32).collect();
        assert!(g.apply((-1, -1), Some(&tile)));
        // Cell (-1, -1) is 18 cells east and 17 north of (-19, -18).
        let last = g.texel_index(-1.0, -1.0).unwrap();
        assert_eq!(last, texel_of((18, 17), (15, 15)));
        assert_eq!((g.heights()[last], g.valid()[last]), (tile[255], 1));
        let first = g.texel_index(-CELL_SIZE, -CELL_SIZE).unwrap();
        assert_eq!(first, texel_of((18, 17), (0, 0)));
        assert_eq!(g.heights()[first], tile[0]);
        // Texel (3, 2) of the cell: rows run south to north.
        let i = g.texel_index(-CELL_SIZE + 3.5 * TEXEL, -CELL_SIZE + 2.5 * TEXEL).unwrap();
        assert_eq!(g.heights()[i], tile[2 * 16 + 3]);
        // Game (0, 0) is in cell (0, 0), not loaded.
        let origin = g.texel_index(0.0, 0.0).unwrap();
        assert_eq!(origin, texel_of((19, 18), (0, 0)));
        assert_eq!(g.valid()[origin], 0);
        // The window's edges: its south-west corner is in, one unit west of it is not.
        assert_eq!(g.texel_index(-19.0 * CELL_SIZE, -18.0 * CELL_SIZE), Some(0));
        assert_eq!(g.texel_index(-19.0 * CELL_SIZE - 1.0, 0.0), None);
        assert_eq!(g.texel_index(13.0 * CELL_SIZE, 0.0), None);
        assert!(!g.apply((13, 0), Some(&tile)), "outside the window");
    }

    #[test]
    fn height_missing_is_invalid() {
        let src = Synthetic(|_, c| match c {
            (0, 0) => None,
            (1, 0) => Some(0.0),
            _ => Some(50.0),
        });
        let mut t = HeightTracker::new(TEXEL, SIDE);
        t.begin(7);
        let reqs = t.follow((0, 0)).unwrap();
        assert_eq!(reqs.len(), 32 * 32);
        assert_eq!(reqs[0].cell, (0, 0), "nearest first");
        for r in reqs.iter().filter(|r| r.cell == (0, 0) || r.cell == (1, 0)) {
            assert!(t.accept(run_request(&src, t.grid.step(), *r)));
        }
        let g = &t.grid;
        // (0, 0) has no LAND, (2, 0) is not answered: invalid, never height 0.
        for cell in [(16, 16), (18, 16)] {
            for ty in 0..16 {
                for tx in 0..16 {
                    let i = texel_of(cell, (tx, ty));
                    assert_eq!((g.valid()[i], g.heights()[i]), (0, INVALID_HEIGHT));
                }
            }
        }
        // (1, 0) is land at height 0, which is valid.
        let i = texel_of((17, 16), (5, 5));
        assert_eq!((g.valid()[i], g.heights()[i]), (1, 0.0));
        assert_eq!(g.stats(), (256, 0.0, 0.0));
        assert_eq!(g.pending(), 32 * 32 - 2);
        // A cell with no LAND is answered for good, not asked again.
        assert!(!g.pending_cells().contains(&(0, 0)));
        // Image texels carry the mask.
        let bytes = image_bytes(g.heights(), g.valid());
        let at = |i: usize| f32::from_le_bytes(bytes[i * 8 + 4..i * 8 + 8].try_into().unwrap());
        assert_eq!((at(texel_of((16, 16), (0, 0))), at(texel_of((17, 16), (0, 0)))), (0.0, 1.0));
    }

    #[test]
    fn height_world_switch_discards_old_jobs() {
        let src = Synthetic(|w, _| Some(if w == 1 { 100.0 } else { 200.0 }));
        let mut t = HeightTracker::new(TEXEL, SIDE);
        t.begin(1);
        let reqs = t.follow((0, 0)).unwrap();
        let step = t.grid.step();
        let old: Vec<CellResult> = reqs.iter().take(10).map(|r| run_request(&src, step, *r)).collect();
        t.begin(2);
        assert_eq!(t.grid.origin(), None);
        assert!(!t.grid.changed(), "nothing to publish until the new world loads");
        let reqs = t.follow((0, 0)).unwrap();
        assert!(reqs.iter().all(|r| r.world == 2 && r.generation == t.generation()));
        for r in old {
            assert!(!t.accept(r), "a result of the earlier worldspace is dropped");
        }
        assert_eq!(t.grid.stats().0, 0);
        for r in reqs.iter().take(10) {
            assert!(t.accept(run_request(&src, step, *r)));
        }
        assert_eq!(t.grid.stats(), (10 * 256, 200.0, 200.0));
    }

    #[test]
    fn height_downsample_keeps_ridge() {
        let mut land = vec![0.0f32; LAND_SIDE * LAND_SIDE];
        // A ridge one vertex wide inside texel column 2 (vertices 4..=6) ...
        for r in 0..LAND_SIDE {
            land[r * LAND_SIDE + 5] = 900.0;
        }
        // ... and one on vertex row 20, the edge between texel rows 9 and 10.
        for c in 0..LAND_SIDE {
            land[20 * LAND_SIDE + c] = 700.0;
        }
        let t = downsample_max(&land, 2);
        assert_eq!(t.len(), 256);
        for ty in 0..16 {
            for tx in 0..16 {
                let want = if tx == 2 {
                    900.0
                } else if ty == 9 || ty == 10 {
                    700.0
                } else {
                    0.0
                };
                assert_eq!(t[ty * 16 + tx], want, "texel ({tx}, {ty})");
            }
        }
        // At 128 units (one step) the ridge column stays one texel wide: texels 4 and 5
        // share vertex 5.
        let fine = downsample_max(&land, 1);
        assert_eq!((fine[3], fine[4], fine[5], fine[6]), (0.0, 900.0, 900.0, 0.0));
    }

    #[test]
    fn height_recentre_shifts_not_reloads() {
        let src = Synthetic(|_, (x, y)| Some(10.0 * x as f32 + y as f32));
        let mut t = HeightTracker::new(TEXEL, SIDE);
        t.begin(1);
        let step = t.grid.step();
        for r in t.follow((0, 0)).unwrap() {
            assert!(t.accept(run_request(&src, step, r)));
        }
        assert_eq!(t.grid.pending(), 0);
        t.grid.mark_published();
        // Within RECENTRE_CELLS of the centre: no move.
        assert!(t.follow((4, 0)).is_none());
        assert!(t.follow((-4, 4)).is_none());
        assert!(!t.grid.changed());
        // Five cells east: the window moves five cells; only the new column strip loads.
        let reqs = t.follow((5, 0)).unwrap();
        assert!(t.grid.changed());
        assert_eq!(t.grid.origin(), Some(Vec2::new(-11.0 * CELL_SIZE, -16.0 * CELL_SIZE)));
        assert_eq!(reqs.len(), 5 * 32);
        assert!(reqs.iter().all(|r| (16..=20).contains(&r.cell.0) && (-16..=15).contains(&r.cell.1)));
        // The cells kept carry their heights at their new place.
        for (x, y) in [(-11, -16), (0, 0), (15, 15), (-3, 7)] {
            let p = Vec2::new(x as f32 * CELL_SIZE + 100.0, y as f32 * CELL_SIZE + 3000.0);
            let i = t.grid.texel_index(p.x, p.y).unwrap();
            assert_eq!((t.grid.valid()[i], t.grid.heights()[i]), (1, 10.0 * x as f32 + y as f32), "cell ({x}, {y})");
        }
        // The new strip is invalid until loaded.
        let i = t.grid.texel_index(16.0 * CELL_SIZE + 1.0, 0.0).unwrap();
        assert_eq!(t.grid.valid()[i], 0);
        assert_eq!(t.grid.stats().0, 27 * 32 * 256);
    }

    #[test]
    fn height_loader_threads_return_every_request() {
        let src: Arc<dyn HeightSource> = Arc::new(Synthetic(|_, (x, _)| (x != 3).then_some(5.0)));
        let loader = Loader::new(src, 2, 1);
        let reqs: Vec<Request> = (0..8).map(|x| Request { generation: 4, world: 1, cell: (x, -1), near_statics: true }).collect();
        loader.schedule(reqs);
        let mut got = Vec::new();
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        while got.len() < 8 && Instant::now() < deadline {
            match loader.try_recv() {
                Some(r) => got.push(r),
                None => std::thread::yield_now(),
            }
        }
        assert_eq!(got.len(), 8);
        assert!(got.iter().all(|r| r.generation == 4 && r.tile.is_some() == (r.cell.0 != 3)));
    }

    /// `side` × `side` texels at height 0 with a ridge column `col` of height `h`.
    fn ridge(side: usize, col: usize, h: f32) -> (Vec<f32>, Vec<u8>) {
        let heights = (0..side * side).map(|i| if i % side == col { h } else { 0.0 }).collect();
        (heights, vec![1; side * side])
    }

    #[test]
    fn ridge_shadow_matches_analytic() {
        // Sun in the west, tan(elevation) = 0.25: a 500-unit ridge shades 2,000 units east of it.
        let (side, col, h, tan_e) = (64, 20, 500.0f32, 0.25f32);
        let (heights, valid) = ridge(side, col, h);
        let s = shadow_height_reference(&heights, &valid, side, TEXEL, Vec3::new(-1.0, 0.0, tan_e));
        let reach = h / tan_e;
        let ground = -0.5 * TEXEL * tan_e; // the flat texel next door, entered half a texel away
        for row in [0, 10, side - 1] {
            for i in 0..side {
                let got = s[row * side + i];
                let want = if i == 0 {
                    INVALID_HEIGHT // nothing west of the map's first column
                } else if i <= col {
                    ground
                } else {
                    // The ray enters the ridge texel at its east edge.
                    let d = (i as f32 - col as f32 - 0.5) * TEXEL;
                    (h - d * tan_e).max(ground)
                };
                assert!((got - want).abs() < 1e-2, "column {i}: {got} against {want}");
                let d = (i as f32 - col as f32 - 0.5) * TEXEL;
                assert_eq!(shadowed(0.0, got), i > col && d < reach, "column {i}");
            }
        }
        // Columns 21..=28 are shaded (d = 128 … 1,920 < 2,000), 29 (2,176) is not.
        assert!(shadowed(0.0, s[10 * side + 28]) && !shadowed(0.0, s[10 * side + 29]));
    }

    #[test]
    fn peak_shadow_on_the_diagonal() {
        // A one-texel peak, the sun to the south-west: the ray from each texel on the
        // diagonal passes through texel corners and enters the peak at its north-east corner.
        let (side, peak, h, tan_e) = (48usize, 10usize, 1000.0f32, 0.2f32);
        let mut heights = vec![0.0; side * side];
        heights[peak * side + peak] = h;
        let valid = vec![1; side * side];
        let dir = Vec3::new(-1.0, -1.0, 0.0).normalize() + Vec3::Z * tan_e;
        let s = shadow_height_reference(&heights, &valid, side, TEXEL, dir);
        // The ground next door is entered at the first corner, half a diagonal away.
        let ground = -0.5 * std::f32::consts::SQRT_2 * TEXEL * tan_e;
        let mut shaded = 0;
        for k in 1..20 {
            let i = (peak + k) * side + peak + k;
            let d = (k as f32 - 0.5) * std::f32::consts::SQRT_2 * TEXEL;
            let want = (h - d * tan_e).max(ground);
            assert!((s[i] - want).abs() < 0.05, "k {k}: {} against {want}", s[i]);
            shaded += usize::from(shadowed(0.0, s[i]));
        }
        // 1,000 / 0.2 = 5,000 units: k = 14 (4,887) is shaded, k = 15 (5,250) is not.
        assert_eq!(shaded, 14);
    }

    #[test]
    fn raised_receiver_above_shadow() {
        let (side, col, h, tan_e) = (64, 20, 500.0f32, 0.25f32);
        let (heights, valid) = ridge(side, col, h);
        let s = shadow_height_reference(&heights, &valid, side, TEXEL, Vec3::new(-1.0, 0.0, tan_e));
        // Four columns east of the ridge: S = 500 − 3.5 · 256 · 0.25 = 276.
        let at = s[5 * side + 24];
        assert!((at - 276.0).abs() < 1e-2);
        assert!(shadowed(0.0, at), "the ground is shaded");
        assert!(shadowed(250.0, at), "a roof under the ridge's line is shaded");
        assert!(!shadowed(300.0, at), "a roof above it is lit");
    }

    #[test]
    fn flat_ground_unshadowed() {
        let side = 32;
        let heights = vec![100.0; side * side];
        let valid = vec![1; side * side];
        for dir in [Vec3::new(-1.0, 0.0, 0.25), Vec3::new(1.0, 1.0, 0.1), Vec3::new(-0.3, 0.8, 0.05), Vec3::new(0.0, -1.0, 2.0)] {
            let s = shadow_height_reference(&heights, &valid, side, TEXEL, dir);
            assert!(s.iter().all(|&s| !shadowed(100.0, s)), "light {dir}");
        }
        // The light overhead or below the horizon: no occluder anywhere.
        for dir in [Vec3::Z, Vec3::new(1.0, 0.0, -0.1)] {
            assert!(shadow_height_reference(&heights, &valid, side, TEXEL, dir).iter().all(|&s| s == INVALID_HEIGHT));
        }
    }

    #[test]
    fn snapshot_reads_valid_heights_only() {
        let mut g = HeightGrid::new(TEXEL, SIDE);
        g.follow((-1, 0));
        g.apply((-1, 0), Some(&[42.0; 256]));
        let field = SunHeightfield { heights: g.heights().to_vec(), valid: g.valid().to_vec(), origin: g.origin().unwrap(), texel: TEXEL, side: SIDE, ..default() };
        assert_eq!(field.height_at(-10.0, 10.0), Some(42.0));
        assert_eq!(field.height_at(10.0, 10.0), None, "cell (0, 0) not loaded");
        assert_eq!(field.height_at(-1.0e7, 0.0), None, "outside");
        assert_eq!(SunHeightfield::default().height_at(0.0, 0.0), None, "empty");
    }

    #[test]
    fn invalid_texels_cast_nothing() {
        let (side, col) = (32, 10);
        let (heights, mut valid) = ridge(side, col, 5000.0);
        for row in 0..side {
            valid[row * side + col] = 0;
        }
        let s = shadow_height_reference(&heights, &valid, side, TEXEL, Vec3::new(-1.0, 0.0, 0.1));
        assert!(s.iter().all(|&s| !shadowed(0.0, s)));
    }

    #[test]
    fn rasterize_triangle_max_captures_mesas_and_skips_vertical_billboards() {
        let side = 8;
        let texel = 128.0;
        let origin = Vec2::ZERO;
        let mut grid = vec![INVALID_HEIGHT; side * side];

        // Vertical crossed-card billboard (tree/fence): zero horizontal area -> skipped.
        rasterize_triangle_max(
            Vec3::new(256.0, 256.0, 0.0),
            Vec3::new(384.0, 256.0, 0.0),
            Vec3::new(320.0, 256.0, 900.0),
            origin,
            texel,
            side,
            &mut grid,
        );
        assert!(grid.iter().all(|&h| h == INVALID_HEIGHT), "vertical billboard must not stamp heightfield");

        // Horizontal mesa top at z = 640 covering texels (2..5, 2..5).
        rasterize_triangle_max(
            Vec3::new(256.0, 256.0, 640.0),
            Vec3::new(640.0, 256.0, 640.0),
            Vec3::new(256.0, 640.0, 640.0),
            origin,
            texel,
            side,
            &mut grid,
        );
        assert_eq!(grid[2 * side + 2], 640.0);
        assert_eq!(grid[3 * side + 2], 640.0);
        assert_eq!(grid[0], INVALID_HEIGHT);
    }

    /// The slope z = y over the grid's south-west: (0, 0), (1,024, 0), (0, 1,024, 1,024).
    const SLOPE: [Vec3; 3] = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1024.0, 0.0, 0.0), Vec3::new(0.0, 1024.0, 1024.0)];

    #[test]
    fn rasterize_triangle_max_interpolates_a_slope() {
        let (side, texel) = (8, 128.0);
        let mut grid = vec![INVALID_HEIGHT; side * side];
        rasterize_triangle_max(SLOPE[0], SLOPE[1], SLOPE[2], Vec2::ZERO, texel, side, &mut grid);
        // Texel (1, 2): centre (192, 320), inside (x + y < 1,024): the height there is 320.
        assert!((grid[2 * side + 1] - 320.0).abs() < 1e-3, "{}", grid[2 * side + 1]);
        // Texel (3, 3): centre (448, 448), inside: 448.
        assert!((grid[3 * side + 3] - 448.0).abs() < 1e-3, "{}", grid[3 * side + 3]);
        // Texel (5, 5): centre (704, 704), outside (x + y > 1,024): untouched.
        assert_eq!(grid[5 * side + 5], INVALID_HEIGHT);
        // Texel (0, 0) holds vertex (0, 0, 0) and its centre's height 64: the larger.
        assert!((grid[0] - 64.0).abs() < 1e-3, "{}", grid[0]);
    }

    #[test]
    fn rasterize_triangle_max_winding_does_not_matter() {
        let (side, texel) = (8, 128.0);
        let mut ccw = vec![INVALID_HEIGHT; side * side];
        let mut cw = vec![INVALID_HEIGHT; side * side];
        rasterize_triangle_max(SLOPE[0], SLOPE[1], SLOPE[2], Vec2::ZERO, texel, side, &mut ccw);
        rasterize_triangle_max(SLOPE[0], SLOPE[2], SLOPE[1], Vec2::ZERO, texel, side, &mut cw);
        assert_eq!(ccw, cw);
        assert!(ccw.iter().any(|&h| h != INVALID_HEIGHT));
    }

    #[test]
    fn rasterize_triangle_max_clamps_to_the_grid() {
        let (side, texel) = (4, 128.0);
        // A flat triangle far larger than the 512-unit grid, reaching past it on every side
        // but the north-east: every texel centre (x + y ≤ 896) is inside.
        let mut grid = vec![INVALID_HEIGHT; side * side];
        let big = [Vec3::new(-1000.0, -1000.0, 50.0), Vec3::new(2000.0, -1000.0, 50.0), Vec3::new(-1000.0, 2000.0, 50.0)];
        rasterize_triangle_max(big[0], big[1], big[2], Vec2::ZERO, texel, side, &mut grid);
        assert!(grid.iter().all(|&h| (h - 50.0).abs() < 1e-3), "{grid:?}");
        // Wholly outside the grid: nothing changes, nothing panics.
        let mut grid = vec![INVALID_HEIGHT; side * side];
        let away = [Vec3::new(5000.0, 5000.0, 9.0), Vec3::new(6000.0, 5000.0, 9.0), Vec3::new(5000.0, 6000.0, 9.0)];
        rasterize_triangle_max(away[0], away[1], away[2], Vec2::ZERO, texel, side, &mut grid);
        let below = [Vec3::new(-6000.0, -6000.0, 9.0), Vec3::new(-5000.0, -6000.0, 9.0), Vec3::new(-6000.0, -5000.0, 9.0)];
        rasterize_triangle_max(below[0], below[1], below[2], Vec2::ZERO, texel, side, &mut grid);
        assert!(grid.iter().all(|&h| h == INVALID_HEIGHT));
    }

    #[test]
    fn rasterize_triangle_max_ignores_non_finite_input() {
        let (side, texel) = (4, 128.0);
        let mut grid = vec![INVALID_HEIGHT; side * side];
        for bad in [Vec3::new(f32::NAN, 0.0, 0.0), Vec3::new(0.0, f32::INFINITY, 0.0), Vec3::new(0.0, 0.0, f32::NEG_INFINITY)] {
            rasterize_triangle_max(bad, Vec3::new(512.0, 0.0, 100.0), Vec3::new(0.0, 512.0, 100.0), Vec2::ZERO, texel, side, &mut grid);
            rasterize_triangle_max(Vec3::new(0.0, 0.0, 100.0), Vec3::new(512.0, 0.0, 100.0), bad, Vec2::ZERO, texel, side, &mut grid);
        }
        // A zero or negative texel size, or an empty grid: nothing.
        rasterize_triangle_max(Vec3::ZERO, Vec3::new(512.0, 0.0, 0.0), Vec3::new(0.0, 512.0, 0.0), Vec2::ZERO, 0.0, side, &mut grid);
        rasterize_triangle_max(Vec3::ZERO, Vec3::new(512.0, 0.0, 0.0), Vec3::new(0.0, 512.0, 0.0), Vec2::ZERO, -128.0, side, &mut grid);
        rasterize_triangle_max(Vec3::ZERO, Vec3::new(512.0, 0.0, 0.0), Vec3::new(0.0, 512.0, 0.0), Vec2::ZERO, texel, 0, &mut []);
        assert!(grid.iter().all(|&h| h == INVALID_HEIGHT));
    }

    #[test]
    fn rasterize_triangle_max_stamps_a_thin_spire() {
        let (side, texel) = (4, 128.0);
        let mut grid = vec![INVALID_HEIGHT; side * side];
        // A small steep face inside texel (1, 1) that misses its centre (192, 192): only its
        // vertices mark it, the highest (300) kept. Its horizontal area (2,496 doubled) and
        // slope (normal z 0.16 of its length) pass the billboard test.
        let spire = [Vec3::new(130.0, 130.0, 0.0), Vec3::new(180.0, 132.0, 0.0), Vec3::new(132.0, 180.0, 300.0)];
        rasterize_triangle_max(spire[0], spire[1], spire[2], Vec2::ZERO, texel, side, &mut grid);
        for (i, &h) in grid.iter().enumerate() {
            assert_eq!(h, if i == side + 1 { 300.0 } else { INVALID_HEIGHT }, "texel {i}");
        }
    }

    /// Flat LAND at `land` and a fixed occluder tile (`None`: the trait's default answer).
    struct WithOccluders {
        land: Option<f32>,
        occ: Option<Vec<f32>>,
    }

    impl HeightSource for WithOccluders {
        fn cell_heights(&self, _: u32, _: Cell) -> Option<Vec<f32>> {
            self.land.map(|h| vec![h; LAND_SIDE * LAND_SIDE])
        }

        fn cell_occluder_tile(&self, world: u32, cell: Cell, per_cell: usize) -> Option<Vec<f32>> {
            match &self.occ {
                Some(t) => Some(t.clone()),
                None => Synthetic(|_, _| None).cell_occluder_tile(world, cell, per_cell),
            }
        }
    }

    #[test]
    fn run_request_max_merges_occluders() {
        let req = Request { generation: 3, world: 1, cell: (-2, 5), near_statics: true };
        let step = 2;
        let per = (LAND_SIDE - 1) / step;
        // Raises above LAND, lower ones and invalid texels leave LAND alone.
        let mut occ = vec![INVALID_HEIGHT; per * per];
        occ[0] = 500.0;
        occ[1] = 50.0;
        occ[per * per - 1] = 100.5;
        let got = run_request(&WithOccluders { land: Some(100.0), occ: Some(occ) }, step, req);
        assert_eq!((got.generation, got.cell), (3, (-2, 5)));
        let tile = got.tile.unwrap();
        assert_eq!(tile.len(), per * per);
        assert_eq!((tile[0], tile[1], tile[2], tile[per * per - 1]), (500.0, 100.0, 100.0, 100.5));
        assert!(tile[2..per * per - 1].iter().all(|&h| h == 100.0));
        // The LAND-only tile comes along, for the cells the cascades shade (#6482).
        assert_eq!(got.land, Some(vec![100.0; per * per]));
        // Occluders nowhere above LAND: no second tile.
        let got = run_request(&WithOccluders { land: Some(100.0), occ: Some(vec![50.0; per * per]) }, step, req);
        assert_eq!((got.tile, got.land), (Some(vec![100.0; per * per]), None));
        // A tile of the wrong length is ignored.
        let got = run_request(&WithOccluders { land: Some(100.0), occ: Some(vec![900.0; per * per - 1]) }, step, req);
        assert_eq!((got.tile, got.land), (Some(vec![100.0; per * per]), None));
        // No occluders (the trait's default): exactly the LAND-only result.
        let plain = run_request(&Synthetic(|_, _| Some(100.0)), step, req);
        assert_eq!(run_request(&WithOccluders { land: Some(100.0), occ: None }, step, req), plain);
        assert_eq!(plain.tile, Some(downsample_max(&[100.0; LAND_SIDE * LAND_SIDE], step)));
        // No LAND: no tile, whatever the occluders.
        assert_eq!(run_request(&WithOccluders { land: None, occ: Some(vec![900.0; per * per]) }, step, req).tile, None);
    }

    #[test]
    fn object_cut_rings_hold_the_cascades_reach() {
        assert_eq!(object_cut_rings(0.0), None, "no sun shadow maps: nothing cut");
        assert_eq!(object_cut_rings(f32::NAN), None);
        assert_eq!(object_cut_rings(4096.0), Some(1));
        // The default 8,000 units, and 12,000 with Longer sun shadows.
        assert_eq!(object_cut_rings(8000.0), Some(2));
        assert_eq!(object_cut_rings(12000.0), Some(3));
        // Wherever the camera stands in its cell, every point within the reach is in a cut cell.
        for reach in [700.0, 4096.0, 8000.0, 12000.0] {
            let cut = ObjectCut { at: (-1, 2), rings: object_cut_rings(reach).unwrap() };
            for (fx, fy) in [(0.0, 0.0), (0.999, 0.999), (0.5, 0.0), (0.0, 0.999), (0.999, 0.0)] {
                let cam = Vec2::new((-1.0 + fx) * CELL_SIZE, (2.0 + fy) * CELL_SIZE);
                for k in 0..64 {
                    let a = k as f32 * std::f32::consts::TAU / 64.0;
                    let p = cam + Vec2::new(a.cos(), a.sin()) * reach * 0.999;
                    assert!(cut.covers(cell_of(p.x, p.y)), "reach {reach}, camera {cam}, point {p}");
                }
            }
        }
    }

    /// #6482: the published map holds the LAND alone in the cells the sun's cascades reach
    /// (the cascades shade the objects there; `Vsolid = min(C, T)` would shade them again
    /// with the coarse Level-4 stand-in) and keeps the object occluders beyond them.
    #[test]
    fn object_occluders_stay_out_of_the_cascades_cells() {
        let mut t = HeightTracker::new(PHYSICAL_TEXEL, PHYSICAL_SIDE);
        t.begin(1);
        let reqs = t.follow((0, 0)).unwrap();
        let step = t.grid.step();
        let per = (LAND_SIDE - 1) / step;
        // Flat LAND at 100 and a stand-in 400 units above it on every cell's first texel.
        let mut occ = vec![INVALID_HEIGHT; per * per];
        occ[0] = 500.0;
        let src = WithOccluders { land: Some(100.0), occ: Some(occ) };
        for r in &reqs {
            assert!(t.accept(run_request(&src, step, *r)));
        }
        let first = |g: &HeightGrid, (x, y): Cell| g.texel_index(x as f32 * CELL_SIZE + 1.0, y as f32 * CELL_SIZE + 1.0).unwrap();
        let mut out = Vec::new();
        // No cut (no sun shadow maps): the stand-ins everywhere, the camera's cell included.
        t.grid.heights_cut(None, &mut out);
        assert_eq!(out, t.grid.heights());
        assert_eq!(out[first(&t.grid, (0, 0))], 500.0);
        let cut = ObjectCut { at: (0, 0), rings: object_cut_rings(8000.0).unwrap() };
        t.grid.heights_cut(Some(cut), &mut out);
        for (cell, want) in [((0, 0), 100.0), ((2, -2), 100.0), ((-2, 1), 100.0), ((3, 0), 500.0), ((-3, 3), 500.0), ((15, -16), 500.0)] {
            assert_eq!(out[first(&t.grid, cell)], want, "cell {cell:?}");
        }
        // Only the stand-ins' texels differ, and only in the 5 x 5 cells.
        let changed = out.iter().zip(t.grid.heights()).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 25);
        assert!(out.iter().all(|&h| h == 100.0 || h == 500.0));
        // A new publication is due when the camera's cell or the reach moves the cut.
        assert!(t.grid.cut_differs(None, Some(cut)));
        assert!(!t.grid.cut_differs(Some(cut), Some(cut)));
        assert!(t.grid.cut_differs(Some(cut), Some(ObjectCut { at: (1, 0), ..cut })));
        assert!(t.grid.cut_differs(Some(cut), Some(ObjectCut { rings: 3, ..cut })));
        // The cut follows the window when it recentres.
        assert!(t.follow((5, 0)).is_some());
        t.grid.heights_cut(Some(ObjectCut { at: (5, 0), ..cut }), &mut out);
        for (cell, want) in [((5, 0), 100.0), ((3, 0), 100.0), ((2, 0), 500.0), ((8, 0), 500.0)] {
            assert_eq!(out[first(&t.grid, cell)], want, "after the move, cell {cell:?}");
        }
        // Without occluders (display-value lighting) the cut changes nothing.
        let mut plain = HeightTracker::new(TEXEL, SIDE);
        plain.begin(1);
        let reqs = plain.follow((0, 0)).unwrap();
        for r in &reqs {
            assert!(plain.accept(run_request(&Synthetic(|_, _| Some(100.0)), plain.grid.step(), *r)));
        }
        assert!(!plain.grid.cut_differs(None, Some(cut)));
        plain.grid.heights_cut(Some(cut), &mut out);
        assert_eq!(out, plain.grid.heights());
    }

    #[test]
    fn lod_squares_follow_the_lod_origin() {
        // WastelandNV's origin (-64, -64), a multiple of 4.
        assert_eq!(lod_square_of((-1, -1), (-64, -64)), (-4, -4));
        assert_eq!(lod_square_of((0, 0), (-64, -64)), (0, 0));
        assert_eq!(lod_square_of((3, -5), (-64, -64)), (0, -8));
        // Freeside's (-10, -8), not a multiple of 4 (lod.rs tests).
        assert_eq!(lod_square_of((-3, -6), (-10, -8)), (-6, -8));
        assert_eq!(lod_square_of((-10, -8), (-10, -8)), (-10, -8));
        assert_eq!(lod_square_of((-11, -9), (-10, -8)), (-14, -12));
        assert_eq!(lod_square_of((0, 0), (-10, -8)), (-2, 0));
    }

    #[test]
    fn slice_cell_tile_takes_one_cells_rows() {
        // Two texels a cell: the square is 8 × 8, rows south to north, texel i holding i.
        let per = 2;
        let block: Vec<f32> = (0..64).map(|i| i as f32).collect();
        let square = (-6, -8);
        // The square's south-west cell: rows 0 and 1, columns 0 and 1.
        assert_eq!(slice_cell_tile(&block, square, (-6, -8), per), Some(vec![0.0, 1.0, 8.0, 9.0]));
        // One east, two north: rows 4 and 5, columns 2 and 3.
        assert_eq!(slice_cell_tile(&block, square, (-5, -6), per), Some(vec![34.0, 35.0, 42.0, 43.0]));
        // The north-east cell.
        assert_eq!(slice_cell_tile(&block, square, (-3, -5), per), Some(vec![54.0, 55.0, 62.0, 63.0]));
        // Every texel goes to exactly one of the 16 cells.
        let b: &[f32] = &block;
        let mut seen: Vec<f32> = (0..4).flat_map(move |y| (0..4).flat_map(move |x| slice_cell_tile(b, square, (square.0 + x, square.1 + y), per).unwrap())).collect();
        seen.sort_by(f32::total_cmp);
        assert_eq!(seen, block);
        // Outside the square (west, south, east, north) or a block of the wrong size: none.
        for cell in [(-7, -8), (-6, -9), (-2, -8), (-6, -4)] {
            assert_eq!(slice_cell_tile(&block, square, cell, per), None, "{cell:?}");
        }
        assert_eq!(slice_cell_tile(&block[..63], square, square, per), None);
    }

    #[test]
    fn block_cache_misses_on_another_side() {
        let mut c = BlockCache::default();
        let key = (1, -6, -8);
        let heights = Arc::new(vec![7.0; 128 * 128]);
        c.insert(key, 128, Some(heights.clone()));
        assert_eq!(c.get(key, 128), Some(Some(heights)));
        assert_eq!(c.get(key, 64), None, "made at another texel size: made again");
        c.insert(key, 64, None);
        assert_eq!(c.get(key, 64), Some(None), "known to have no block");
        assert_eq!(c.get(key, 128), None);
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn block_cache_keeps_the_squares_near_the_camera() {
        let mut c = BlockCache::default();
        c.insert((2, 0, 0), 128, None);
        for i in 0..LOD_BLOCK_CACHE_SQUARES as i32 - 1 {
            c.insert((1, 4 * i, 0), 128, None);
        }
        assert_eq!(c.len(), LOD_BLOCK_CACHE_SQUARES);
        // Full: another worldspace's square goes first.
        c.insert((1, 0, 4), 128, None);
        assert!(!c.contains((2, 0, 0)));
        assert_eq!(c.len(), LOD_BLOCK_CACHE_SQUARES);
        // Then the one farthest from the square added.
        let far = (1, 4 * (LOD_BLOCK_CACHE_SQUARES as i32 - 2), 0);
        assert!(c.contains(far));
        c.insert((1, 0, 8), 128, None);
        assert!(!c.contains(far));
        assert!(c.contains((1, 0, 0)) && c.contains((1, 0, 4)) && c.contains((1, 0, 8)));
        assert_eq!(c.len(), LOD_BLOCK_CACHE_SQUARES);
        // Replacing a cached square evicts nothing.
        c.insert((1, 0, 8), 64, None);
        assert_eq!(c.len(), LOD_BLOCK_CACHE_SQUARES);
        assert!(c.contains((1, 4, 0)));
    }

    #[test]
    fn display_value_grid_keeps_its_layout() {
        assert_eq!(grid_layout(false), (TEXEL, SIDE, LOADER_THREADS));
        assert_eq!(grid_layout(true), (PHYSICAL_TEXEL, PHYSICAL_SIDE, PHYSICAL_LOADER_THREADS));
        // Both cover the same 32 × 32 cells.
        for physical in [false, true] {
            let (texel, side, _) = grid_layout(physical);
            assert_eq!(texel * side as f32, 32.0 * CELL_SIZE);
            assert_eq!(HeightTracker::new(texel, side).grid.side(), side);
        }
    }

    /// The far map (docs/design/far-shadows.md §4): the near map's side, four times its texel,
    /// 128 × 128 cells (524,288 units) in both lighting modes, the object blocks in both, its
    /// own recentring and block cache.
    #[test]
    fn far_grid_spans_the_vista() {
        for physical in [false, true] {
            let near = near_spec(physical);
            let far = far_spec(physical);
            assert_eq!((far.side, far.texel), (near.side, near.texel * FAR_TEXEL_RATIO as f32), "physical {physical}");
            assert_eq!(far.texel * far.side as f32, 128.0 * CELL_SIZE);
            assert!(far.objects && far.far && !near.far);
            assert_eq!((far.recentre, far.threads, far.cache_squares), (FAR_RECENTRE_CELLS, FAR_LOADER_THREADS, FAR_LOD_BLOCK_CACHE_SQUARES));
            assert_eq!(near.objects, physical, "the near map keeps its rule: objects under Physical lighting only");
            assert_eq!((near.texel, near.side, near.threads, near.recentre), {
                let (t, s, n) = grid_layout(physical);
                (t, s, n, RECENTRE_CELLS)
            });
            let t = HeightTracker::with_recentre(far.texel, far.side, far.recentre);
            assert_eq!(t.grid.cells(), 128);
            assert_eq!(t.grid.texel(), far.texel);
        }
        // 1,024 units (display value) and 512 (Physical): whole LAND steps that divide a cell.
        assert_eq!(far_spec(false).texel, 1024.0);
        assert_eq!(far_spec(true).texel, 512.0);
        // The block cache holds the whole far window's squares (33 × 33 at most).
        const { assert!(FAR_LOD_BLOCK_CACHE_SQUARES >= 33 * 33) };
        // The object reach: lod::DEFAULT_FAR, 125,000 units, 31 cells.
        assert_eq!(far_object_rings(), Some(31));
    }

    /// The far window's recentring: placed around the camera's cell, kept while the camera is
    /// within FAR_RECENTRE_CELLS cells of its centre, moved past that; so the camera stays at
    /// least 55 cells (225,280 units, about 3.2 km) from the edge on every side.
    #[test]
    fn far_window_recentres_with_hysteresis() {
        let far = far_spec(false);
        let mut g = HeightGrid::new(far.texel, far.side).with_recentre(far.recentre);
        assert!(g.follow((-3, 7)), "placed");
        assert_eq!(g.centre(), Some((-3, 7)));
        // 64 cells west and south of the camera's cell, 63 east and north.
        assert_eq!(g.origin(), Some(Vec2::new(-67.0 * CELL_SIZE, -57.0 * CELL_SIZE)));
        // Inside the hysteresis on every side: no move.
        for at in [(-3 + 8, 7), (-3 - 8, 7), (-3, 7 + 8), (-3 + 8, 7 - 8)] {
            assert!(!g.follow(at), "{at:?} is within 8 cells");
            let o = g.origin().unwrap();
            let c = g.cells() as f32 * CELL_SIZE;
            // The camera's cell's nearest point to the edge (anywhere in its cell).
            let (x0, y0) = (at.0 as f32 * CELL_SIZE, at.1 as f32 * CELL_SIZE);
            let gap = (x0 - o.x).min(o.x + c - (x0 + CELL_SIZE)).min(y0 - o.y).min(o.y + c - (y0 + CELL_SIZE));
            assert!(gap >= 55.0 * CELL_SIZE, "{at:?}: {gap} units to the edge");
        }
        // One cell further: moved, centred on the camera again, the overlap kept.
        assert!(g.follow((-3 + 9, 7)));
        assert_eq!(g.centre(), Some((6, 7)));
        // The near grid keeps its own 4 cells.
        let mut near = HeightGrid::new(TEXEL, SIDE);
        near.follow((0, 0));
        assert!(near.follow((5, 0)));
    }

    /// The far map's object rule: no objects in the cascades' cells (#6482's cut, kept) and
    /// none beyond the object blocks' drawn reach; LAND alone there, the stand-ins between.
    #[test]
    fn far_objects_stay_within_the_blocks_reach() {
        let rule = ObjectRule { cut: Some(ObjectCut { at: (0, 0), rings: 2 }), reach: Some(ObjectCut { at: (0, 0), rings: 31 }), statics: None };
        assert!(rule.land_only((0, 0)) && rule.land_only((2, -2)), "the cascades' cells");
        assert!(!rule.land_only((3, 0)) && !rule.land_only((-31, 31)), "between the cut and the reach");
        assert!(rule.land_only((32, 0)) && rule.land_only((0, -40)), "beyond the drawn reach");
        assert!(!ObjectRule::default().land_only((100, 100)), "no rule: objects everywhere");
        let far = far_spec(true);
        let mut t = HeightTracker::with_recentre(far.texel, far.side, far.recentre);
        t.begin(1);
        let reqs = t.follow((0, 0)).unwrap();
        let step = t.grid.step();
        let per = (LAND_SIDE - 1) / step;
        let mut occ = vec![INVALID_HEIGHT; per * per];
        occ[0] = 500.0;
        let src = WithOccluders { land: Some(100.0), occ: Some(occ) };
        for r in &reqs {
            assert!(t.accept(run_request(&src, step, *r)));
        }
        let first = |g: &HeightGrid, (x, y): Cell| g.texel_index(x as f32 * CELL_SIZE + 1.0, y as f32 * CELL_SIZE + 1.0).unwrap();
        let mut out = Vec::new();
        t.grid.heights_rule(rule, &mut out);
        for (cell, want) in [((0, 0), 100.0), ((3, 0), 500.0), ((31, -31), 500.0), ((32, 0), 100.0), ((-64, 63), 100.0)] {
            assert_eq!(out[first(&t.grid, cell)], want, "cell {cell:?}");
        }
        // 63 × 63 cells within the reach less the 5 × 5 cut keep their stand-in.
        let kept = out.iter().filter(|&&h| h == 500.0).count();
        assert_eq!(kept, 63 * 63 - 25);
        // The rule moves with the camera's cell: a new publication is due.
        let moved = ObjectRule { cut: Some(ObjectCut { at: (1, 0), rings: 2 }), reach: Some(ObjectCut { at: (1, 0), rings: 31 }), statics: None };
        assert!(t.grid.rule_differs(rule, moved));
        assert!(!t.grid.rule_differs(rule, rule));
        // The near rule (no reach) is heights_cut's, word for word.
        let mut cut_out = Vec::new();
        t.grid.heights_cut(rule.cut, &mut cut_out);
        t.grid.heights_rule(ObjectRule { cut: rule.cut, ..ObjectRule::default() }, &mut out);
        assert_eq!(out, cut_out);
    }

    #[test]
    fn far_block_cache_holds_its_cap() {
        let mut c = BlockCache::with_cap(FAR_LOD_BLOCK_CACHE_SQUARES);
        for i in 0..(FAR_LOD_BLOCK_CACHE_SQUARES as i32 + 10) {
            c.insert((1, i * 4, 0), 32, None);
        }
        assert_eq!(c.len(), FAR_LOD_BLOCK_CACHE_SQUARES);
        // The default is the near map's cap.
        assert_eq!(BlockCache::default().cap, LOD_BLOCK_CACHE_SQUARES);
    }

    /// A box `lo..hi` (game space) as a model at the origin: its top and its four sides (the
    /// sides are vertical, so the rasteriser skips them; the top and the corners cast).
    fn box_mesh(lo: Vec3, hi: Vec3) -> ModelMesh {
        let c = |x: bool, y: bool, z: bool| Vec3::new(if x { hi.x } else { lo.x }, if y { hi.y } else { lo.y }, if z { hi.z } else { lo.z });
        let quad = |a: Vec3, b: Vec3, d: Vec3, e: Vec3| [[a, b, d], [a, d, e]];
        let mut tris = Vec::new();
        tris.extend(quad(c(false, false, true), c(true, false, true), c(true, true, true), c(false, true, true)));
        tris.extend(quad(c(false, false, false), c(true, false, false), c(true, false, true), c(false, false, true)));
        tris.extend(quad(c(true, false, false), c(true, true, false), c(true, true, true), c(true, false, true)));
        tris.extend(quad(c(true, true, false), c(false, true, false), c(false, true, true), c(true, true, true)));
        tris.extend(quad(c(false, true, false), c(false, false, false), c(false, false, true), c(false, true, true)));
        ModelMesh::new(tris).unwrap()
    }

    fn caster(lo: Vec3, hi: Vec3, distant: bool) -> Caster {
        let mesh = Arc::new(box_mesh(lo, hi));
        let (blo, bhi) = world_bounds(&mesh, Affine3A::IDENTITY);
        Caster { xform: Affine3A::IDENTITY, mesh, lo: blo, hi: bhi, distant }
    }

    /// A placed static of known height casts h / tan(e) on flat ground (§9 of
    /// docs/design/far-shadows.md): a box 1,000 units tall, rasterised into a cell at 128-unit
    /// texels, shades the ground from its west face to within one texel of h / tan(e) under a
    /// sun in the east, by the brute-force reference.
    #[test]
    fn static_box_casts_h_over_tan_e() {
        let per = 32usize;
        let texel = CELL_SIZE / per as f32;
        let h = 1_000.0f32;
        let b = caster(Vec3::new(3_584.0, 1_920.0, 0.0), Vec3::new(3_840.0, 2_176.0, h), false);
        let (distant, near) = rasterize_casters([&b].into_iter(), (0, 0), per).expect("the box casts");
        assert!(distant.iter().all(|&v| v == INVALID_HEIGHT), "not visible when distant: the near-only tile");
        assert_eq!(near[15 * per + 28], h, "the top over its texels");
        assert_eq!(near[15 * per + 20], INVALID_HEIGHT, "nothing beside it");
        let heights: Vec<f32> = near.iter().map(|&v| v.max(0.0)).collect();
        let valid = vec![1u8; per * per];
        let e = 20.0f32.to_radians();
        let light = Vec3::new(e.cos(), 0.0, e.sin());
        let s = shadow_height_reference(&heights, &valid, per, texel, light);
        let first = (0..28).find(|&c| shadowed(0.0, s[15 * per + c])).expect("a shadow");
        let reach = (28.0 - (first as f32 + 0.5)) * texel;
        let length = h / e.tan();
        assert!((reach - length).abs() <= texel, "{reach} against {length}");
        // A pole as tall but under STATICS_MIN_WIDTH is no caster at all.
        let (plo, phi) = world_bounds(&box_mesh(Vec3::ZERO, Vec3::new(40.0, 40.0, 600.0)), Affine3A::IDENTITY);
        assert!(!caster_size_passes(plo, phi));
        assert!(caster_size_passes(b.lo, b.hi));
        assert!(!caster_size_passes(Vec3::ZERO, Vec3::new(2_000.0, 2_000.0, 50.0)), "a flat slab");
    }

    /// A static standing across a cell edge casts in both cells (each cell gathers its
    /// neighbours' casters); one whose bounds miss the cell adds nothing; "visible when distant"
    /// statics go to the first tile.
    #[test]
    fn statics_reach_across_cell_edges() {
        let per = 32usize;
        let b = caster(Vec3::new(4_000.0, 1_000.0, 0.0), Vec3::new(4_300.0, 1_300.0, 800.0), true);
        let (west, _) = rasterize_casters([&b].into_iter(), (0, 0), per).unwrap();
        let (east, _) = rasterize_casters([&b].into_iter(), (1, 0), per).unwrap();
        // 4,000..4,096 is the west cell's last texel, 4,096..4,300 the east cell's first two.
        assert_eq!(west[8 * per + 31], 800.0);
        assert_eq!(east[8 * per], 800.0);
        assert_eq!(east[8 * per + 1], 800.0);
        assert!(rasterize_casters([&b].into_iter(), (3, 3), per).is_none(), "bounds miss the cell");
        // A rotated placement: the box turned a quarter about z stands at its turned place.
        let turned = Caster { xform: Affine3A::from_rotation_z(std::f32::consts::FRAC_PI_2), ..caster(Vec3::new(1_000.0, -3_000.0, 0.0), Vec3::new(1_300.0, -2_700.0, 500.0), false) };
        let (lo, hi) = world_bounds(&turned.mesh, turned.xform);
        assert!((lo.x - 2_700.0).abs() < 1.0 && (hi.y - 1_300.0).abs() < 1.0, "{lo} {hi}");
        let turned = Caster { lo, hi, ..turned };
        let (_, near) = rasterize_casters([&turned].into_iter(), (0, 0), per).unwrap();
        assert_eq!(near[(1_100.0 / 128.0) as usize * per + (2_800.0 / 128.0) as usize], 500.0);
    }

    /// LAND, an object block and placed statics for the loader (`run_request`).
    struct WithStatics {
        occ: Option<Vec<f32>>,
        distant: Vec<f32>,
        near: Vec<f32>,
    }

    impl HeightSource for WithStatics {
        fn cell_heights(&self, _: u32, _: Cell) -> Option<Vec<f32>> {
            Some(vec![100.0; LAND_SIDE * LAND_SIDE])
        }

        fn cell_occluder_tile(&self, _: u32, _: Cell, _: usize) -> Option<Vec<f32>> {
            self.occ.clone()
        }

        fn cell_statics_tiles(&self, _: u32, _: Cell, _: usize, include_near: bool) -> Option<(Vec<f32>, Option<Vec<f32>>)> {
            Some((self.distant.clone(), include_near.then(|| self.near.clone())))
        }
    }

    /// An object both in its LOD block and placed as a "visible when distant" static casts
    /// once (the maximum of the two, never their sum or a second copy); the near-only statics
    /// rise above that and keep the tile without them beside it.
    #[test]
    fn statics_and_blocks_do_not_double() {
        let req = Request { generation: 1, world: 1, cell: (0, 0), near_statics: true };
        let step = 1;
        let per = (LAND_SIDE - 1) / step;
        let none = vec![INVALID_HEIGHT; per * per];
        let mut rock = none.clone();
        rock[5] = 900.0;
        // The same rock from its block and from its placed full model.
        let got = run_request(&WithStatics { occ: Some(rock.clone()), distant: rock.clone(), near: none.clone() }, step, req);
        let tile = got.tile.unwrap();
        assert_eq!(tile[5], 900.0);
        assert!(tile.iter().enumerate().all(|(i, &h)| i == 5 || h == 100.0));
        assert_eq!(got.land, Some(vec![100.0; per * per]));
        assert_eq!(got.objects, None, "no near-only statics");
        // The full model a little higher than its stand-in: the higher, once.
        let mut full = rock.clone();
        full[5] = 950.0;
        let got = run_request(&WithStatics { occ: Some(rock.clone()), distant: full, near: none.clone() }, step, req);
        assert_eq!(got.tile.unwrap()[5], 950.0);
        // A near-only static (a building not visible when distant) beside it.
        let mut house = none.clone();
        house[40] = 600.0;
        let got = run_request(&WithStatics { occ: Some(rock.clone()), distant: none.clone(), near: house }, step, req);
        let (tile, objects) = (got.tile.unwrap(), got.objects.expect("the tile without the near-only statics"));
        assert_eq!((tile[5], tile[40], objects[5], objects[40]), (900.0, 600.0, 900.0, 100.0));
        // Nothing above LAND: one tile, as before the statics.
        let got = run_request(&WithStatics { occ: None, distant: none.clone(), near: none.clone() }, step, req);
        assert_eq!((got.land, got.objects), (None, None));
    }

    /// The publication's layers (§9): LAND alone in the cascades' cells (#6482's cut, statics
    /// included), everything within the near-only statics' drawn reach, and beyond it the LAND
    /// with the blocks and the "visible when distant" statics.
    #[test]
    fn statics_follow_their_drawn_reach_and_the_cut() {
        let mut t = HeightTracker::new(PHYSICAL_TEXEL, PHYSICAL_SIDE);
        t.begin(1);
        let reqs = t.follow((0, 0)).unwrap();
        let step = t.grid.step();
        let per = (LAND_SIDE - 1) / step;
        let none = vec![INVALID_HEIGHT; per * per];
        let (mut rock, mut house) = (none.clone(), none.clone());
        rock[0] = 900.0;
        house[1] = 600.0;
        let src = WithStatics { occ: None, distant: rock, near: house };
        for r in &reqs {
            assert!(t.accept(run_request(&src, step, *r)));
        }
        let at = |g: &HeightGrid, (x, y): Cell, k: f32| g.texel_index(x as f32 * CELL_SIZE + 1.0 + k * PHYSICAL_TEXEL, y as f32 * CELL_SIZE + 1.0).unwrap();
        let rule = ObjectRule { cut: Some(ObjectCut { at: (0, 0), rings: 2 }), reach: None, statics: Some(ObjectCut { at: (0, 0), rings: 4 }) };
        let mut out = Vec::new();
        t.grid.heights_rule(rule, &mut out);
        for (cell, rock, house) in [((0, 0), 100.0, 100.0), ((2, -2), 100.0, 100.0), ((3, 0), 900.0, 600.0), ((-4, 4), 900.0, 600.0), ((5, 0), 900.0, 100.0), ((-16, 15), 900.0, 100.0)] {
            assert_eq!((out[at(&t.grid, cell, 0.0)], out[at(&t.grid, cell, 1.0)]), (rock, house), "cell {cell:?}");
        }
        // The reach moves with the settings (the ring) and the camera.
        assert!(t.grid.rule_differs(rule, ObjectRule { statics: Some(ObjectCut { at: (0, 0), rings: 12 }), ..rule }));
        assert!(!t.grid.rule_differs(rule, rule));
        // Without a statics reach, everything outside the cut (the rule before the statics).
        t.grid.heights_rule(ObjectRule { statics: None, ..rule }, &mut out);
        assert_eq!(out[at(&t.grid, (10, 0), 1.0)], 600.0);
        // The drawn reach: the loaded cells, the full-detail ring (not the distant objects' band).
        assert_eq!(statics_drawn_rings(0), LOADED_RINGS);
        assert_eq!(statics_drawn_rings(3), 3);
        assert_eq!(statics_drawn_rings(4), 4);
    }

    /// Review of the far map, finding 3: a worldspace change drops the finished answers not
    /// taken yet, so the new world's cells are not held up behind them.
    #[test]
    fn worldspace_change_drops_finished_answers() {
        let src: Arc<dyn HeightSource> = Arc::new(Synthetic(|_, _| None));
        let loader = Loader::new(src, 2, 1);
        loader.schedule((0..64).map(|x| Request { generation: 1, world: 1, cell: (x, 0), near_statics: true }).collect());
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        while loader.shared.queue().done.len() < 64 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(loader.shared.queue().done.len(), 64);
        loader.clear_done();
        assert!(loader.try_recv().is_none());
    }

    #[test]
    fn rasterize_triangle_max_culls_off_grid_triangles_before_clamping() {
        let (side, texel) = (4, 128.0);
        let span = side as f32 * texel;
        let origin = Vec2::new(1024.0, 2048.0);
        // Triangles outside each of the four grid edges, including right past the edge:
        // none may touch any texel.
        let outside = [
            [Vec3::new(origin.x - 300.0, origin.y + 50.0, 500.0), Vec3::new(origin.x - 10.0, origin.y + 50.0, 500.0), Vec3::new(origin.x - 10.0, origin.y + 300.0, 500.0)],
            [Vec3::new(origin.x + span + 1.0, origin.y + 50.0, 500.0), Vec3::new(origin.x + span + 300.0, origin.y + 50.0, 500.0), Vec3::new(origin.x + span + 1.0, origin.y + 300.0, 500.0)],
            [Vec3::new(origin.x + 50.0, origin.y - 300.0, 500.0), Vec3::new(origin.x + 300.0, origin.y - 300.0, 500.0), Vec3::new(origin.x + 50.0, origin.y - 1.0, 500.0)],
            [Vec3::new(origin.x + 50.0, origin.y + span + 1.0, 500.0), Vec3::new(origin.x + 300.0, origin.y + span + 1.0, 500.0), Vec3::new(origin.x + 50.0, origin.y + span + 300.0, 500.0)],
            // Touching `origin.x + span` exactly: `floor(span / texel) == side > max_idx`, outside.
            [Vec3::new(origin.x + span, origin.y + 50.0, 500.0), Vec3::new(origin.x + span + 300.0, origin.y + 50.0, 500.0), Vec3::new(origin.x + span, origin.y + 300.0, 500.0)],
        ];
        let mut grid = vec![INVALID_HEIGHT; side * side];
        for [a, b, c] in outside {
            rasterize_triangle_max(a, b, c, origin, texel, side, &mut grid);
        }
        assert!(grid.iter().all(|&h| h == INVALID_HEIGHT), "off-grid triangles must not stamp any texel");

        // A triangle whose corner touches `origin` itself still stamps texel (0, 0).
        rasterize_triangle_max(
            Vec3::new(origin.x - 200.0, origin.y - 200.0, 300.0),
            Vec3::new(origin.x, origin.y - 200.0, 300.0),
            Vec3::new(origin.x, origin.y, 450.0),
            origin,
            texel,
            side,
            &mut grid,
        );
        assert_eq!(grid[0], 450.0);
        assert!(grid[1..].iter().all(|&h| h == INVALID_HEIGHT));
    }

    #[test]
    fn model_mesh_indexed_matches_unindexed_rasterization() {
        let lo = Vec3::new(200.0, 300.0, 0.0);
        let hi = Vec3::new(700.0, 800.0, 650.0);
        let unindexed = box_mesh(lo, hi);
        let verts = vec![
            Vec3::new(lo.x, lo.y, lo.z),
            Vec3::new(hi.x, lo.y, lo.z),
            Vec3::new(hi.x, hi.y, lo.z),
            Vec3::new(lo.x, hi.y, lo.z),
            Vec3::new(lo.x, lo.y, hi.z),
            Vec3::new(hi.x, lo.y, hi.z),
            Vec3::new(hi.x, hi.y, hi.z),
            Vec3::new(lo.x, hi.y, hi.z),
        ];
        let indices = vec![
            [4, 5, 6], [4, 6, 7],
            [0, 1, 5], [0, 5, 4],
            [1, 2, 6], [1, 6, 5],
            [2, 3, 7], [2, 7, 6],
            [3, 0, 4], [3, 4, 7],
            // Bad triangles (out-of-bounds index) are silently filtered out.
            [0, 1, 99],
        ];
        let indexed = ModelMesh::from_indexed(verts, indices).unwrap();
        assert_eq!(indexed.verts.len(), 8);
        assert_eq!(indexed.tri_count(), 10);
        assert_eq!((indexed.lo, indexed.hi), (unindexed.lo, unindexed.hi));

        let xform = Affine3A::from_rotation_z(0.4) * Affine3A::from_translation(Vec3::new(1000.0, 1000.0, 0.0));
        let (blo, bhi) = world_bounds(&indexed, xform);
        assert_eq!((blo, bhi), world_bounds(&unindexed, xform));
        let c_idx = Caster { xform, mesh: Arc::new(indexed), lo: blo, hi: bhi, distant: true };
        let c_uni = Caster { xform, mesh: Arc::new(unindexed), lo: blo, hi: bhi, distant: true };
        assert_eq!(
            rasterize_casters([&c_idx].into_iter(), (0, 0), 32),
            rasterize_casters([&c_uni].into_iter(), (0, 0), 32),
        );
        // With `include_near = false`, near-only casters are skipped and return None.
        let near_only = Caster { distant: false, ..c_idx };
        assert!(rasterize_casters_with([&near_only].into_iter(), (0, 0), 32, false).is_none());
    }

    #[test]
    fn model_cache_lru_evicts_least_recently_used_and_respects_caps() {
        let mk = |n: usize| {
            let tri = [Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0), Vec3::new(0.0, 100.0, 100.0)];
            Arc::new(ModelMesh::new(vec![tri; n]).unwrap())
        };
        let mut cache = ModelCache::with_caps(3, 10);
        cache.store("a.nif", Some(mk(4)));
        cache.store("b.nif", Some(mk(4)));
        assert_eq!((cache.len(), cache.tris), (2, 8));
        // Touching "a.nif" promotes it to MRU so "b.nif" becomes the LRU victim.
        assert!(cache.get("a.nif").is_some());
        cache.store("c.nif", Some(mk(4)));
        assert!(cache.contains("a.nif") && cache.contains("c.nif") && !cache.contains("b.nif"));
        assert_eq!((cache.len(), cache.tris), (2, 8));

        // Entry-count cap: three 1-tri models fill cap=3; a 4th evicts the LRU only.
        let mut by_count = ModelCache::with_caps(3, 100);
        by_count.store("1.nif", Some(mk(1)));
        by_count.store("2.nif", Some(mk(1)));
        by_count.store("3.nif", Some(mk(1)));
        assert!(by_count.get("1.nif").is_some()); // LRU order: 2 (oldest), 3, 1 (newest)
        by_count.store("4.nif", Some(mk(1)));
        assert_eq!(by_count.len(), 3);
        assert!(!by_count.contains("2.nif") && by_count.contains("1.nif") && by_count.contains("3.nif") && by_count.contains("4.nif"));

        // Re-storing an existing key does not double-count triangles.
        by_count.store("4.nif", Some(mk(5)));
        assert_eq!((by_count.len(), by_count.tris), (3, 7));

        // A single model larger than `max_tris` evicts everything else and is stored alone.
        cache.store("huge.nif", Some(mk(25)));
        assert_eq!((cache.len(), cache.tris), (1, 25));
        assert!(cache.contains("huge.nif") && !cache.contains("a.nif") && !cache.contains("c.nif"));
    }

    #[test]
    fn obnd_pre_filter_and_fallback_rules() {
        assert_eq!(valid_obnd(None), None);
        assert_eq!(valid_obnd(Some(([0.0; 3], [0.0; 3]))), None, "all-zero unset OBND falls back");
        assert_eq!(valid_obnd(Some(([5.0; 3], [5.0; 3]))), None, "zero-volume point OBND falls back");
        assert_eq!(valid_obnd(Some(([10.0, 0.0, 0.0], [5.0, 10.0, 10.0]))), None, "inverted OBND falls back");
        assert_eq!(valid_obnd(Some(([f32::NAN, 0.0, 0.0], [10.0; 3]))), None);
        let ok = valid_obnd(Some(([-100.0, -100.0, 0.0], [200.0, 200.0, 300.0]))).unwrap();
        assert_eq!(ok, (Vec3::new(-100.0, -100.0, 0.0), Vec3::new(200.0, 200.0, 300.0)));

        // Small clutter / poles rejected without reading NIF; borderline 253 passes margin.
        assert!(!obnd_may_pass(Vec3::ZERO, Vec3::new(80.0, 80.0, 80.0)));
        assert!(!obnd_may_pass(Vec3::ZERO, Vec3::new(40.0, 40.0, 500.0)), "thin pole");
        assert!(!obnd_may_pass(Vec3::ZERO, Vec3::new(500.0, 500.0, 40.0)), "flat slab");
        assert!(obnd_may_pass(Vec3::ZERO, Vec3::new(253.0, 100.0, 253.0)), "within 4-unit OBND rounding margin");
        let (slo, shi) = transform_bounds(Vec3::ZERO, Vec3::new(100.0, 100.0, 100.0), Affine3A::from_scale(Vec3::splat(3.0)));
        assert!(obnd_may_pass(slo, shi), "3x scaled static passes");
    }

    #[test]
    fn near_statics_skipped_when_inside_cut_and_upgraded_on_demand() {
        let default_day = ObjectRule {
            cut: Some(ObjectCut { at: (0, 0), rings: 2 }),
            reach: None,
            statics: Some(ObjectCut { at: (0, 0), rings: 2 }),
        };
        assert!(!default_day.wants_near_statics(), "default full_detail=Off sits inside 8,000-unit cut");
        let full_detail = ObjectRule {
            cut: Some(ObjectCut { at: (0, 0), rings: 2 }),
            reach: None,
            statics: Some(ObjectCut { at: (0, 0), rings: 4 }),
        };
        assert!(full_detail.wants_near_statics());
        let no_sun_shadows = ObjectRule { cut: None, reach: None, statics: Some(ObjectCut { at: (0, 0), rings: 2 }) };
        assert!(no_sun_shadows.wants_near_statics());

        let mut t = HeightTracker::new(PHYSICAL_TEXEL, PHYSICAL_SIDE);
        t.begin(1);
        let step = t.grid.step();
        let per = (LAND_SIDE - 1) / step;
        let none = vec![INVALID_HEIGHT; per * per];
        let (mut rock, mut house) = (none.clone(), none.clone());
        rock[0] = 900.0;
        house[1] = 600.0;
        let src = WithStatics { occ: None, distant: rock, near: house };

        // Under default daytime rule, no cell asks for near-only statics and `objects` is never allocated.
        let reqs = t.follow_for_rule((0, 0), default_day).unwrap();
        assert!(reqs.iter().all(|r| !r.near_statics));
        for r in reqs {
            assert!(t.accept(run_request(&src, step, r)));
        }
        assert!(t.grid.objects.is_empty(), "HeightGrid::objects stays unallocated when near statics are skipped");
        assert!(t.upgrade_near_statics(default_day).is_none());

        // Switching to full_detail = 9x9 upgrades only the 9x9 - 5x5 = 56 cells in rings 3..=4,
        // keeping their valid heights in place while Upgrading.
        let upgrades = t.upgrade_near_statics(full_detail).unwrap();
        assert_eq!(upgrades.len(), 9 * 9 - 5 * 5);
        assert!(upgrades.iter().all(|r| r.near_statics));
        let sample = upgrades[0];
        let idx_rock = t.grid.texel_index(sample.cell.0 as f32 * CELL_SIZE + 1.0, sample.cell.1 as f32 * CELL_SIZE + 1.0).unwrap();
        assert_eq!((t.grid.valid()[idx_rock], t.grid.heights()[idx_rock]), (1, 900.0), "valid heights stay visible during upgrade");
        // A stale non-near result arriving during Upgrading is ignored.
        assert!(!t.accept(run_request(&src, step, Request { near_statics: false, ..sample })));
        for r in upgrades {
            assert!(t.accept(run_request(&src, step, r)));
        }
        assert!(!t.grid.objects.is_empty());
        let mut out = Vec::new();
        t.grid.heights_rule(full_detail, &mut out);
        let idx_house = t.grid.texel_index(sample.cell.0 as f32 * CELL_SIZE + 1.0 + PHYSICAL_TEXEL, sample.cell.1 as f32 * CELL_SIZE + 1.0).unwrap();
        assert_eq!((out[idx_rock], out[idx_house]), (900.0, 600.0));
        // Second call has nothing left to upgrade.
        assert!(t.upgrade_near_statics(full_detail).is_none());
    }

    #[test]
    fn marker_generation_guards_stale_cache_inserts() {
        let mut mc = MarkerCaches::default();
        assert!(mc.sync(0));
        mc.bases.insert(1, None);
        mc.lists.insert((1, (0, 0)), Arc::new(OnceLock::new()));
        // Bumping generation clears both maps atomically.
        assert!(mc.sync(2));
        assert!(mc.bases.is_empty() && mc.lists.is_empty());
        // A stale thread from generation 1 sees `sync(1) == false` and cannot poison gen 2.
        assert!(!mc.sync(1));
        assert_eq!(mc.generation, 2);
    }

    #[test]
    fn ancestor_chain_stops_on_cycle_and_depth_cap() {
        // Explicit 2-node cycle: 1 -> 2 -> 1.
        let cycle = |b: usize| match b {
            1 => Some(2),
            2 => Some(1),
            _ => None,
        };
        assert_eq!(ancestor_chain(1, cycle), vec![1, 2]);
        // Deep acyclic chain capped at NIF_PARENT_CAP.
        let deep = |b: usize| (b < 10_000).then_some(b + 1);
        assert_eq!(ancestor_chain(0, deep).len(), NIF_PARENT_CAP);
    }

    // Minimal synthetic NIF 20.2.0.7 (BS version 34) builder for testing `nif_triangles_with`
    // without game data, following `crates/fnv-nif/tests/synthetic.rs`.
    mod syn_nif {
        fn w32(out: &mut Vec<u8>, vals: &[u32]) {
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        fn f32s(out: &mut Vec<u8>, vals: &[f32]) {
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        pub fn av_object(name: u32, flags: u32, properties: &[u32]) -> Vec<u8> {
            let mut out = Vec::new();
            w32(&mut out, &[name, 0, u32::MAX, flags]);
            f32s(&mut out, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
            w32(&mut out, &[properties.len() as u32]);
            w32(&mut out, properties);
            w32(&mut out, &[u32::MAX]);
            out
        }
        pub fn node(name: u32, flags: u32, properties: &[u32], children: &[u32]) -> Vec<u8> {
            let mut out = av_object(name, flags, properties);
            w32(&mut out, &[children.len() as u32]);
            w32(&mut out, children);
            w32(&mut out, &[0]); // effects
            out
        }
        pub fn billboard(name: u32, children: &[u32]) -> Vec<u8> {
            let mut out = node(name, 14, &[], children);
            out.extend_from_slice(&0u16.to_le_bytes()); // billboard_mode
            out
        }
        pub fn strips(name: u32, flags: u32, properties: &[u32], data: u32) -> Vec<u8> {
            let mut out = av_object(name, flags, properties);
            w32(&mut out, &[data, u32::MAX, 0, u32::MAX]);
            out.push(0);
            out
        }
        pub fn alpha(flags: u16, threshold: u8) -> Vec<u8> {
            let mut out = Vec::new();
            w32(&mut out, &[u32::MAX, 0, u32::MAX]);
            out.extend_from_slice(&flags.to_le_bytes());
            out.push(threshold);
            out
        }
        pub fn square(z: f32) -> Vec<u8> {
            let mut out = Vec::new();
            w32(&mut out, &[0]);
            out.extend_from_slice(&4u16.to_le_bytes());
            out.extend_from_slice(&[0, 0, 1]);
            f32s(&mut out, &[0.0, 0.0, z, 300.0, 0.0, z, 0.0, 300.0, z, 300.0, 300.0, z]);
            out.extend_from_slice(&1u16.to_le_bytes());
            out.push(0);
            f32s(&mut out, &[150.0, 150.0, z, 213.0]);
            out.push(0);
            f32s(&mut out, &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
            out.extend_from_slice(&0u16.to_le_bytes());
            w32(&mut out, &[u32::MAX]);
            for v in [2u16, 1, 4] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.push(1);
            for v in [0u16, 1, 2, 3] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        }
        pub fn build(blocks: &[(&str, Vec<u8>)], strings: &[&str]) -> Vec<u8> {
            let mut types: Vec<&str> = Vec::new();
            for (t, _) in blocks {
                if !types.contains(t) {
                    types.push(t);
                }
            }
            let mut out = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
            w32(&mut out, &[0x1402_0007]);
            out.push(1);
            w32(&mut out, &[11, blocks.len() as u32, 34]);
            for s in ["test", "test", "test"] {
                out.push(s.len() as u8 + 1);
                out.extend_from_slice(s.as_bytes());
                out.push(0);
            }
            out.extend_from_slice(&(types.len() as u16).to_le_bytes());
            for t in &types {
                w32(&mut out, &[t.len() as u32]);
                out.extend_from_slice(t.as_bytes());
            }
            for (t, _) in blocks {
                let idx = types.iter().position(|x| x == t).unwrap() as u16;
                out.extend_from_slice(&idx.to_le_bytes());
            }
            for (_, b) in blocks {
                w32(&mut out, &[b.len() as u32]);
            }
            let max_str = strings.iter().map(|s| s.len()).max().unwrap_or(0) as u32;
            w32(&mut out, &[strings.len() as u32, max_str]);
            for s in strings {
                w32(&mut out, &[s.len() as u32]);
                out.extend_from_slice(s.as_bytes());
            }
            w32(&mut out, &[0]); // groups
            for (_, b) in blocks {
                out.extend_from_slice(b);
            }
            w32(&mut out, &[1, 0]); // one root: block 0
            out
        }
    }

    #[test]
    fn nif_triangles_with_filters_shapes_and_inherits_alpha() {
        let schema = fnv_nif::Schema::load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/nif")).unwrap();
        let strings = [
            "Root",              // 0
            "Solid",             // 1
            "Hidden",            // 2
            "EditorMarkerBox",   // 3
            "Card",              // 4
            "GlassDirect",       // 5
            "GlassParent",       // 6
            "GlassChild",        // 7
            "MaskCutout",        // 8
            "BlendAndMask",      // 9
            "OverrideOpaque",    // 10
        ];
        // Blend flags: 0x00ED (SRC_ALPHA / INV_SRC_ALPHA, blend bit 0 on, test off) -> AlphaMode::Blend.
        // Mask flags: 0x0200 (test bit 9 on, blend off), threshold 128 -> AlphaMode::Mask.
        // Blend+Test flags: 0x12ED (blend + test, threshold 128 >= BLEND_TEST_CUT) -> AlphaMode::Mask (kept!).
        // Opaque flags: 0x0000 -> AlphaMode::Opaque.
        let bytes = syn_nif::build(
            &[
                ("BSFadeNode", syn_nif::node(0, 14, &[], &[1, 2, 3, 5, 7, 8, 12, 14])), // 0
                ("NiTriStrips", syn_nif::strips(1, 14, &[], 18)),                        // 1: solid (z=10)
                ("NiTriStrips", syn_nif::strips(2, 15, &[], 19)),                        // 2: hidden (flags bit 0, z=20)
                ("NiNode", syn_nif::node(3, 14, &[], &[4])),                             // 3: EditorMarker ancestor
                ("NiTriStrips", syn_nif::strips(1, 14, &[], 20)),                        // 4: under EditorMarker (z=30)
                ("NiBillboardNode", syn_nif::billboard(4, &[6])),                        // 5: NiBillboardNode
                ("NiTriStrips", syn_nif::strips(1, 14, &[], 21)),                        // 6: under Billboard (z=40)
                ("NiTriStrips", syn_nif::strips(5, 14, &[16], 22)),                      // 7: direct Blend (z=50)
                ("NiNode", syn_nif::node(6, 14, &[16], &[9, 10])),                       // 8: Blend ancestor
                ("NiTriStrips", syn_nif::strips(7, 14, &[], 23)),                        // 9: inherits Blend (z=60)
                ("NiTriStrips", syn_nif::strips(10, 14, &[11], 24)),                     // 10: overrides ancestor Blend with Opaque (z=70)
                ("NiAlphaProperty", syn_nif::alpha(0x0000, 0)),                          // 11: Opaque
                ("NiTriStrips", syn_nif::strips(8, 14, &[13], 25)),                      // 12: pure Mask (z=80)
                ("NiAlphaProperty", syn_nif::alpha(0x0200, 128)),                        // 13: Mask
                ("NiTriStrips", syn_nif::strips(9, 14, &[15], 26)),                      // 14: Blend+Mask above cut (z=90)
                ("NiAlphaProperty", syn_nif::alpha(0x12ED, 128)),                        // 15: Blend+Mask -> Mask
                ("NiAlphaProperty", syn_nif::alpha(0x00ED, 0)),                          // 16: pure Blend
                ("NiNode", syn_nif::node(0, 14, &[], &[17])),                            // 17: self-cyclic orphan node (must not hang)
                ("NiTriStripsData", syn_nif::square(10.0)),                              // 18
                ("NiTriStripsData", syn_nif::square(20.0)),                              // 19
                ("NiTriStripsData", syn_nif::square(30.0)),                              // 20
                ("NiTriStripsData", syn_nif::square(40.0)),                              // 21
                ("NiTriStripsData", syn_nif::square(50.0)),                              // 22
                ("NiTriStripsData", syn_nif::square(60.0)),                              // 23
                ("NiTriStripsData", syn_nif::square(70.0)),                              // 24
                ("NiTriStripsData", syn_nif::square(80.0)),                              // 25
                ("NiTriStripsData", syn_nif::square(90.0)),                              // 26
            ],
            &strings,
        );
        let zs = |statics: bool| -> Vec<i32> {
            let tris = nif_triangles_with(&bytes, &schema, statics).expect("valid synthetic NIF");
            let mut out: Vec<i32> = tris.iter().map(|t| t[0].z.round() as i32).collect();
            out.sort_unstable();
            out.dedup();
            out
        };
        // Non-statics (LOD blocks): excludes only hidden (z=20).
        assert_eq!(zs(false), vec![10, 30, 40, 50, 60, 70, 80, 90]);
        assert_eq!(nif_triangles(&bytes, &schema), nif_triangles_with(&bytes, &schema, false));
        // Statics: keeps solid (10), child-opaque override (70), pure Mask (80), and
        // Blend+Mask cutout (90); excludes hidden (20), EditorMarker (30), Billboard (40),
        // direct Blend (50), and inherited Blend (60).
        assert_eq!(zs(true), vec![10, 70, 80, 90]);
        // Indexed mesh extraction agrees on bounds.
        let mesh = nif_mesh_with(&bytes, &schema, true).expect("indexed mesh");
        assert_eq!((mesh.lo.z, mesh.hi.z), (10.0, 90.0));
        assert_eq!(mesh.tri_count(), 4 * 2);
    }

    #[test]
    fn mip_shader_is_valid_wgsl() {
        use wgpu::naga;
        let source = include_str!("sun_heightfield_mips.wesl");
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        let binding = |name: &str| {
            let (_, v) = module.global_variables.iter().find(|(_, v)| v.name.as_deref() == Some(name)).unwrap_or_else(|| panic!("{name}"));
            let b = v.binding.as_ref().unwrap();
            (b.group, b.binding)
        };
        assert_eq!(binding("src_mip"), (0, 0));
        assert_eq!(binding("dst_mip"), (0, 1));
        assert!(module.entry_points.iter().any(|ep| ep.name == "downsample"));
    }

    #[test]
    fn gpu_mip_step_matches_cpu_max_mip_pyramid() {
        let side = 32usize;
        let mut heights = vec![INVALID_HEIGHT; side * side];
        let mut valid = vec![0u8; side * side];
        // Mix of invalid cells, negative heights, flat plains, and isolated high spires.
        for y in 0..side {
            for x in 0..side {
                let i = y * side + x;
                if (x + y) % 5 == 0 {
                    continue; // invalid
                }
                valid[i] = 1;
                heights[i] = -250.0 + (x as f32 * 13.0) - (y as f32 * 7.0);
            }
        }
        valid[3 * side + 17] = 1;
        heights[3 * side + 17] = 4_200.0;
        valid[29 * side + 2] = 1;
        heights[29 * side + 2] = -9_500.0;

        let cpu = build_max_mip_pyramid(&heights, &valid, side);
        let mut level_gpu: Vec<(f32, f32)> = heights.iter().zip(&valid).map(|(&h, &v)| (h, if v != 0 { 1.0 } else { 0.0 })).collect();
        let mut cur_side = side;
        for (mip, (cpu_side, cpu_h, cpu_v)) in cpu.iter().enumerate() {
            assert_eq!(*cpu_side, cur_side);
            for (idx, (&ch, &cv)) in cpu_h.iter().zip(cpu_v).enumerate() {
                let (gh, gv) = level_gpu[idx];
                assert_eq!(gv > 0.5, cv != 0, "mip {mip} idx {idx} validity mismatch");
                assert_eq!(gh.to_bits(), ch.to_bits(), "mip {mip} idx {idx} height mismatch: gpu {gh} vs cpu {ch}");
            }
            if cur_side > 1 {
                level_gpu = downsample_mip_step(&level_gpu, cur_side);
                cur_side /= 2;
            }
        }
    }

    #[test]
    fn stats_for_rule_and_patches_match_full_grid() {
        let mut g = HeightGrid::new(TEXEL, SIDE);
        g.follow((0, 0));
        let per = g.per_cell;
        let base_tile = vec![100.0f32; per * per];
        let mut obj_tile = base_tile.clone();
        obj_tile[3] = 500.0;
        let mut all_tile = obj_tile.clone();
        all_tile[7] = 900.0;

        // Populate a ring of cells around (0, 0).
        for dy in -4..=4 {
            for dx in -4..=4 {
                g.apply_layers_with((dx, dy), Some(&all_tile), Some(&base_tile), Some(&obj_tile), true);
            }
        }
        let rule_a = ObjectRule {
            cut: Some(ObjectCut { at: (0, 0), rings: 2 }),
            reach: None,
            statics: Some(ObjectCut { at: (0, 0), rings: 3 }),
        };
        let mut ref_heights = Vec::new();
        g.heights_rule(rule_a, &mut ref_heights);
        assert_eq!(g.stats_for_rule(rule_a), height_stats(&ref_heights, g.valid()));
        let mut gpu_buf = g.pack_mip0_for_rule(rule_a);
        assert_eq!(gpu_buf, image_bytes(&ref_heights, g.valid()));
        g.mark_published();
        assert!(!g.full_dirty && g.dirty_slots.is_empty());

        // Cross one cell east AND load one more cell: apply ONLY dirty cell patches to `gpu_buf`
        // and verify byte-for-byte parity with a full `pack_mip0_for_rule`.
        let rule_b = ObjectRule {
            cut: Some(ObjectCut { at: (1, 0), rings: 2 }),
            reach: None,
            statics: Some(ObjectCut { at: (1, 0), rings: 3 }),
        };
        let mut far_tile = vec![250.0f32; per * per];
        far_tile[0] = 1_250.0;
        assert!(g.apply_layers_with((5, 0), Some(&far_tile), None, None, false));
        let dirty = g.dirty_cells_for_rule(rule_a, rule_b);
        assert!(!dirty.is_empty() && dirty.len() < 32, "only border + new cell dirty, got {}", dirty.len());
        for slot in dirty {
            let patch = g.pack_cell_patch(slot, rule_b).unwrap();
            for row in 0..per {
                let dst = ((patch.y as usize + row) * SIDE + patch.x as usize) * 8;
                let src = row * per * 8;
                gpu_buf[dst..dst + per * 8].copy_from_slice(&patch.data[src..src + per * 8]);
            }
        }
        g.heights_rule(rule_b, &mut ref_heights);
        assert_eq!(g.stats_for_rule(rule_b), height_stats(&ref_heights, g.valid()));
        assert_eq!(gpu_buf, image_bytes(&ref_heights, g.valid()), "incremental patches must match full mip 0 byte-for-byte");
    }

    #[test]
    fn persistent_image_and_cpu_buffer_elision() {
        let mut images = Assets::<Image>::default();
        let uploads = HeightfieldUploadQueue::default();
        let src: Arc<dyn HeightSource> = Arc::new(Synthetic(|_, _| Some(123.0)));
        let mut grid = HeightGrid::new(TEXEL, SIDE);
        grid.follow((0, 0));
        let tile = vec![123.0f32; grid.per_cell * grid.per_cell];
        grid.apply((0, 0), Some(&tile));
        let mut work = Work {
            spec: near_spec(false),
            tracker: HeightTracker { generation: 1, world: Some(1), grid },
            loader: Loader::new(src, 2, 1),
            index: 0,
            placed: Instant::now(),
            last_publish: None,
            rule: ObjectRule::default(),
            built_told: false,
            statics: false,
            stats: None,
        };
        let mut field = SunHeightfield::default();
        assert!(field.is_empty());

        // Publish with keep_cpu = false: persistent image created, CPU heights/valid stay empty,
        // is_empty() is false, Full upload queued.
        publish(&mut work, 1, ObjectRule::default(), false, &mut field, &mut images, Some(&uploads));
        assert!(!field.is_empty());
        assert!(field.heights.is_empty() && field.valid.is_empty(), "CPU buffers elided when keep_cpu=false");
        let first_handle = field.image.clone().expect("persistent handle");
        let img = images.get(&first_handle).unwrap();
        assert!(img.data.is_none());
        assert_eq!(img.texture_descriptor.mip_level_count, max_mip_level(SIDE) + 1);
        assert!(img.texture_descriptor.usage.contains(TextureUsages::STORAGE_BINDING | TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING));

        // Second publish after one more cell loads: SAME Handle<Image> reused, Patches upload queued!
        work.tracker.grid.apply((1, 0), Some(&tile));
        publish(&mut work, 0, ObjectRule::default(), false, &mut field, &mut images, Some(&uploads));
        assert_eq!(field.image.as_ref().map(Handle::id), Some(first_handle.id()), "persistent texture reused in place");
        let mut drained = Vec::new();
        uploads.drain_into(&mut drained);
        assert_eq!(drained.len(), 2);
        assert!(matches!(drained[0].payload, UploadPayload::Full(_)));
        assert!(matches!(drained[1].payload, UploadPayload::Patches { ref patches, .. } if patches.len() == 1));

        // Publish with keep_cpu = true (DumpAid): populates CPU heights/valid.
        work.tracker.grid.apply((2, 0), Some(&tile));
        publish(&mut work, 0, ObjectRule::default(), true, &mut field, &mut images, Some(&uploads));
        assert_eq!(field.heights.len(), SIDE * SIDE);
        assert_eq!(field.valid.len(), SIDE * SIDE);
        assert_eq!(field.height_at(10.0, 10.0), Some(123.0));

        // HeightfieldMipState gates readiness on tracked images until mip pass runs, and
        // requires exact version equality so stale jobs never read an overwritten texture.
        let mut mip_state = HeightfieldMipState::default();
        assert!(mip_state.is_ready(first_handle.id(), 1), "untracked image passes");
        mip_state.tracked.insert(first_handle.id(), 2);
        assert!(!mip_state.is_ready(first_handle.id(), 2), "tracked image waits for GPU mip pass");
        mip_state.ready.insert(first_handle.id(), 2);
        assert!(mip_state.is_ready(first_handle.id(), 2));
        assert!(!mip_state.is_ready(first_handle.id(), 3), "newer version waits");
        assert!(!mip_state.is_ready(first_handle.id(), 1), "stale job version refused after overwrite");
        // Extract boundary moves queued uploads once without leaking later main-world pushes.
        let mut extract_app = App::new();
        let queue = HeightfieldUploadQueue::default();
        queue.push(HeightUpload { image: first_handle.id(), side: SIDE as u32, version: 4, payload: UploadPayload::Full(Vec::new()), owner: ImageOwner::of(&first_handle) });
        extract_app
            .insert_resource(queue.clone())
            .init_resource::<ExtractedHeightUploads>()
            .add_systems(Update, extract_heightfield_uploads);
        extract_app.update();
        assert_eq!(extract_app.world().resource::<ExtractedHeightUploads>().0.len(), 1);
        assert_eq!(extract_app.world().resource::<ExtractedHeightUploads>().0[0].version, 4);
        // A push after extraction stays queued until the next extraction boundary.
        queue.push(HeightUpload { image: first_handle.id(), side: SIDE as u32, version: 5, payload: UploadPayload::Full(Vec::new()), owner: ImageOwner::of(&first_handle) });
        assert_eq!(extract_app.world().resource::<ExtractedHeightUploads>().0.len(), 1);
    }

    /// A GPU image that comes late (pipelined rendering, a busy first frame) must not cost the map
    /// its full mip 0: later publications send only patches.
    #[test]
    fn an_upload_waits_for_its_gpu_image_and_goes_with_the_map() {
        let mut images = Assets::<Image>::default();
        let mut handle = images.add(uninit_heightfield_image(SIDE, max_mip_level(SIDE) + 1));
        let upload = |h: &Handle<Image>, version, payload| HeightUpload { image: h.id(), side: SIDE as u32, version, payload, owner: ImageOwner::of(h) };
        let patch = || UploadPayload::Patches { per_cell: 1, patches: Vec::new() };
        let mut pipe = MipPipeline::default();
        pipe.pending.push(upload(&handle, 1, UploadPayload::Full(Vec::new())));
        for frame in 0..10u64 {
            assert!(pipe.take_prepared(|_| false).is_empty());
            assert!(matches!(pipe.pending[0].payload, UploadPayload::Full(_)), "the full upload still waits after frame {frame}");
            pipe.pending.push(upload(&handle, frame + 2, patch()));
        }

        // The image arrives: everything goes out, the full upload first, the patches in order.
        let ready = pipe.take_prepared(|id| id == handle.id());
        assert!(matches!(ready[0].payload, UploadPayload::Full(_)));
        assert_eq!(ready.iter().map(|u| u.version).collect::<Vec<_>>(), (1..=11).collect::<Vec<_>>());
        assert!(pipe.pending.is_empty());

        // The main world replaces its image before the GPU had it: only the new one's upload stays.
        pipe.pending.push(upload(&handle, 12, UploadPayload::Full(Vec::new())));
        handle = images.add(uninit_heightfield_image(SIDE, max_mip_level(SIDE) + 1));
        pipe.pending.push(upload(&handle, 13, UploadPayload::Full(Vec::new())));
        assert!(pipe.take_prepared(|_| false).is_empty());
        assert_eq!(pipe.pending.iter().map(|u| u.version).collect::<Vec<_>>(), [13]);
        drop(handle);
        assert!(pipe.take_prepared(|_| false).is_empty());
        assert!(pipe.pending.is_empty(), "a cleared map's upload is let go");
    }
}
