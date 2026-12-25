//! WorldStreamingPlugin: load the cells around the camera and spawn their terrain and
//! references; unload cells that fall out of range.

use fnv_extender::traits::*;
use crate::fade::CellFade;
use crate::place_layers::{self, Layered, PlaceRoot, PlaceSlots, Slot};
use crate::terrain::{prepare_terrain, TerrainCtx, TerrainMaterials, TerrainPrep};
use crate::water::{cell_water_center, water_material, WaterCtx};
use bevy::math::Affine3A;
use bevy::prelude::*;
use bevy::tasks::{futures::check_ready, Task};
use fnv_esm::{LoadOrder, Plugin as EsmPlugin, Schema as EsmSchema};
use fnv_world::imposter::ImposterRegions;
use fnv_world::placed::{base_object, placement, BaseObject, Placement};
use fnv_world::transform::ref_rotation;
use fnv_world::alt_textures::AltTexture;
use fnv_world::{cell_of, WorldIndex, CELL_SIZE};
use nvf_assets::actor::{ActorCtx, ActorParts};
use nvf_assets::model::{ModelCtx, PreparedModel, ReadyKey};
use nvf_assets::read_pool::{ReadClass, ReadPriority, ReadTicket};
use nvf_assets::{nif_material, NifMaterial};
use nvf_play::pause::left_out_notice::{LeftOut, Why};
use nvf_play::{RefVisual, RenderCell};
use nvf_play::seamless::{PlaceSwap, StageEvent, StagedRender};
use std::collections::{HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;
use std::path::{Path, PathBuf};

/// Base object types drawn as static models. NPCs and creatures are assembled from parts
/// (`actors.rs`); sounds and idle markers have no model. PROJ: placed mines and charges
/// (PGRE), drawn with their projectile's model (`nvf_play::mines`).
const DRAWN: [&[u8; 4]; 25] = [
    b"STAT", b"SCOL", b"MSTT", b"TREE", b"FURN", b"DOOR", b"CONT", b"ACTI", b"TACT", b"TERM", b"LIGH", b"MISC",
    b"WEAP", b"AMMO", b"ARMO", b"ALCH", b"BOOK", b"NOTE", b"KEYM", b"PWAT", b"IMOD", b"CHIP", b"CCRD", b"CMNY", b"PROJ",
];

#[derive(Resource)]
pub struct WorldData {
    /// Leaked (they live for the whole run) so `nvf-play` can share them.
    pub lo: &'static LoadOrder<'static>,
    pub schema: &'static EsmSchema,
    pub index: &'static WorldIndex,
    pub world: u32,
    /// The worldspace's persistent references by the grid square they stand in.
    pub persistent_by_grid: HashMap<(i32, i32), Vec<u32>>,
    /// Regions with imposter lists (imposters.rs).
    pub imposters: &'static ImposterRegions,
    /// Regions with weather lists (sky.rs `weather_region`).
    pub weather_regions: &'static [fnv_world::sky::RegionWeather],
    /// Plugins left out of the load order, one line each ([`open_plugins`]); logged once
    /// the log is up.
    pub dropped_plugins: Vec<String>,
}

/// The plugins of a load order, opened, and a line for each one left out.
pub struct OpenedPlugins {
    pub plugins: Vec<EsmPlugin>,
    pub dropped: Vec<String>,
    /// The same plugins for the notice in the game (`left_out.rs`, #9500).
    pub left_out: Vec<LeftOut>,
}

/// Open the plugins `names` (load order) for the game, each from the file `file_of` names
/// (main: the enabled mod layers then Data, or `--mo2`'s folders then Data). A plugin that cannot
/// be read or parsed (a truncated or broken mod) is left out, and then every plugin the
/// load order would refuse: a missing master, a master that loads after it, a second
/// copy, past the 255th (`fnv_esm::loadorder::drop_unloadable`). The game goes on without
/// them; a line for each is printed now (the log is not up yet) and kept for the log.
pub fn open_plugins(names: &[String], file_of: impl Fn(&str) -> PathBuf) -> OpenedPlugins {
    let mut dropped = Vec::new();
    let mut left_out = Vec::new();
    let mut plugins = Vec::with_capacity(names.len());
    for n in names {
        // The file whatever its case on disk (a case-sensitive copy may hold
        // `deadmoney.esm`; #995); the plugin keeps the name the load order gives it.
        let path = file_of(n);
        match EsmPlugin::open(path) {
            Ok(mut p) => {
                p.name = n.clone();
                plugins.push(p)
            }
            Err(e) => {
                dropped.push(format!("plugin {n} left out: cannot be read: {e}"));
                left_out.push(LeftOut { plugin: n.clone(), why: Why::Unreadable });
            }
        }
    }
    let (plugins, refused) = fnv_esm::loadorder::drop_unloadable(plugins);
    crate::left_out::add_refused(&mut left_out, &refused);
    dropped.extend(refused.into_iter().map(|d| format!("plugin {} left out: {}", d.plugin, d.reason)));
    for d in &dropped {
        eprintln!("warning: {d}");
    }
    OpenedPlugins { plugins, dropped, left_out }
}

/// Per-session random seed for Base Object Swapper `chanceR(...)` rolls [design].
/// Combines OS-seeded `RandomState` entropy with wall-clock nanoseconds and process ID so
/// each run starts with an independent `chanceR` seed while `build_bos_table` /
/// `BosTable::with_random_seed` preserve deterministic control in tests.
fn bos_session_seed() -> u64 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut h = RandomState::new().build_hasher();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0u128, |d| d.as_nanos());
    h.write_u128(nanos);
    h.write_u32(std::process::id());
    h.finish()
}

fn build_bos_table(lo: &LoadOrder, bos_sources: &[(String, String)], random_seed: u64) -> fnv_world::BosTable {
    fnv_world::BosTable::load_from_sources(
        lo,
        bos_sources.iter().map(|(name, text)| (name.as_str(), text.as_str())),
    )
    .with_random_seed(random_seed)
}

impl WorldData {
    pub fn open(
        schema_dir: &Path,
        opened: OpenedPlugins,
        world: &str,
        bos_sources: Vec<(String, String)>,
        merge_region_lists: bool,
        bos_seed: Option<u64>,
    ) -> Result<WorldData, String> {
        let schema: &'static EsmSchema =
            Box::leak(Box::new(EsmSchema::load_dir(schema_dir).map_err(|e| format!("{}: {e}", schema_dir.display()))?));
        let OpenedPlugins { plugins, dropped: dropped_plugins, left_out: _ } = opened;
        let plugins: &'static [EsmPlugin] = Box::leak(plugins.into_boxed_slice());
        let lo: &'static LoadOrder<'static> = Box::leak(Box::new(LoadOrder::new(plugins).map_err(|e| e.to_string())?));
        let mut built = WorldIndex::build(lo, schema);
        if merge_region_lists {
            built.set_merge_region_lists(true);
            info!("hNVSE: bMergeRegionLists=1 enabled (merging exterior CELL XCLR region lists across overrides)");
        }
        if !bos_sources.is_empty() {
            let bos = build_bos_table(lo, &bos_sources, bos_seed.unwrap_or_else(bos_session_seed));
            let rep = bos.report();
            if rep.files_loaded > 0 {
                info!(
                    "base object swapper: {} file(s), {} form rule(s), {} reference rule(s), {} skipped",
                    rep.files_loaded,
                    rep.form_rules,
                    rep.reference_rules,
                    rep.total_skipped(),
                );
            }
            built.apply_bos(bos);
        }
        let index: &'static WorldIndex = Box::leak(Box::new(built));
        let w = index.world_by_name(world).ok_or_else(|| format!("no worldspace {world}"))?;
        let imposters: &'static ImposterRegions = Box::leak(Box::new(ImposterRegions::build(lo, schema)));
        let weather_regions: &'static [fnv_world::sky::RegionWeather] = Box::leak(fnv_world::sky::region_weathers(lo, schema).into_boxed_slice());
        let mut data = WorldData { lo, schema, index, world: w.form_id, persistent_by_grid: HashMap::new(), imposters, weather_regions, dropped_plugins };
        data.set_world(w.form_id);
        Ok(data)
    }

    /// Draw worldspace `world` (FormID): index its persistent references by grid square.
    pub fn set_world(&mut self, world: u32) {
        self.world = world;
        self.persistent_by_grid.clear();
        let pc = self.index.worldspaces.get(&world).and_then(|w| w.persistent_cell).and_then(|c| self.index.cells.get(&c));
        for &r in pc.map_or(&[][..], |c| &c.refs) {
            if let Some(p) = placement(self.lo, self.schema, r) {
                self.persistent_by_grid.entry(cell_of(p.position[0], p.position[1])).or_default().push(r);
            }
        }
    }

    pub fn grid_cell(&self, g: (i32, i32)) -> Option<&fnv_world::Cell> {
        let w = self.index.worldspaces.get(&self.world)?;
        self.index.cells.get(w.grid.get(&g)?)
    }

    /// The LAND of grid square `g` and of the eight around it
    /// (`fnv_world::land_surface::LandIds`): a cell's texture layers are stitched to its
    /// side neighbours' ([`crate::terrain::NEIGHBOURS`]) and its smoothed surface reads
    /// their heights along its edges (#2149).
    pub fn land_ids(&self, g: (i32, i32)) -> fnv_world::land_surface::LandIds {
        fnv_world::land_surface::land_ids(g, |n| self.grid_cell(n).and_then(|c| c.land))
    }

    /// The landscape surface of grid square `g` as this run draws and collides it (smoothed
    /// or as stored, `nvf_play::smooth_terrain::spec`); `None` without landscape.
    pub fn land_surface(&self, g: (i32, i32)) -> Option<fnv_world::land_surface::Surface> {
        fnv_world::land_surface::load_surface(self.lo, self.schema, &self.land_ids(g), nvf_play::smooth_terrain::spec())
    }

    /// Whether a reference is enabled at the start of a game: not deleted, and its enable
    /// parent in the required state, or with no parent not initially disabled [documented:
    /// XESP; the parent chain is followed, cycles count as disabled]. Under a parent its
    /// own flag does not count, as `fnv_sim::World::is_enabled` has it (simulation.md §1).
    pub fn enabled(&self, p: &Placement, depth: usize) -> bool {
        enabled(self.lo, self.schema, p, depth)
    }
}

/// [`WorldData::enabled`] from the load order (for worker threads).
pub fn enabled(lo: &LoadOrder, schema: &EsmSchema, p: &Placement, depth: usize) -> bool {
    if p.deleted() {
        return false;
    }
    match p.enable_parent {
        None => !p.initially_disabled(),
        Some(_) if depth > 16 => false,
        Some((parent, opposite)) => match placement(lo, schema, parent) {
            Some(pp) => enabled(lo, schema, &pp, depth + 1) != opposite,
            None => !opposite && !p.initially_disabled(),
        },
    }
}

/// Marks the root that maps game space (Z up) to Bevy space (Y up).
#[derive(Component)]
pub struct WorldRoot;

/// [design, #5771] The second world root, seamless doors': the staged place (the far side
/// of the door near the player, drawn ahead) hangs under it as the current place hangs
/// under [`WorldRoot`]. A crossing trades the two markers ([`apply_place_swap`]): every
/// system that looks the world root up each frame follows the current place, and each
/// place's entities stay where they are.
#[derive(Component)]
pub struct StagedRoot;

/// [design, #5771] What tells the staged place's entities from the current place's: the
/// staged root while it holds anything, and the links up to it ([`in_staged_place`]).
pub(crate) type StagedHold<'w, 's> = (Query<'w, 's, Entity, (With<StagedRoot>, With<Children>)>, Query<'w, 's, &'static ChildOf>);

/// [design, #5771] Whether `e` hangs under the staged root: the far side of a seamless door,
/// drawn ahead, where the player is not. Unloaded, as without seamless doors, its actors
/// would be measured, fought and heard by nobody here and its lights would light nobody
/// here; drawn ahead, they stand at their own place's coordinates, which another place's
/// can share (the Bison Steve hotel's two floors), so what measures who is here leaves
/// them out (`detection.rs`, `npc_combat.rs`, `use_weapon.rs`, `anim_sounds.rs`).
pub(crate) fn in_staged_place((root, parents): &StagedHold, e: Entity) -> bool {
    root.single().is_ok_and(|s| crate::particles::under(e, parents, s))
}

/// The key of an interior's one cell in [`Streamer::loaded`].
pub(crate) const INTERIOR_KEY: (i32, i32) = (i32::MIN, i32::MIN);

#[derive(Component)]
pub struct CellEntity;

/// A SpeedTree reference drawn as a billboard; `face_billboards` keeps it facing the camera.
#[derive(Component)]
pub struct TreeBillboard;

#[derive(Resource)]
pub struct Streamer {
    /// Cells within this many grid steps of the camera's cell are loaded.
    pub radius: i32,
    /// Cells drawn, including exterior cells still fading out.
    pub loaded: HashMap<(i32, i32), Entity>,
    /// Exterior cells fading in or out (fade.rs); loaded cells not in here are fully drawn.
    pub fades: HashMap<(i32, i32), CellFade>,
    /// Seconds a cell takes to fade in or out; 0 switches cells at once.
    pub fade_secs: f32,
    /// The cells around the start (or a door's destination) are in: cells loaded from now
    /// on fade in (the first ones appear at once, as behind a loading screen).
    pub settled: bool,
    /// The grid square a door's travel arrives in, outdoors: the cells are loaded around
    /// it, not around the camera, until they are all in (`settled`). The frame of the
    /// travel still has the camera's transform of the place left: around it, cells
    /// of empty land far away loaded at once and counted as the destination's, so the
    /// loading screen came down with the arrival's own cells still to load, and they
    /// faded in in front of the player (playtest 2026-10-12, items 9 and 10).
    pub arrival: Option<(i32, i32)>,
    /// Cells started per frame (spawned whole before the start square is in, over frames
    /// after it: [`CellSpawn`]).
    pub per_frame: usize,
    /// Cells whose references are being spawned, hidden until all are in.
    pub spawning: HashMap<(i32, i32), CellSpawn>,
    /// Cells gone, hidden, despawned a slice a frame.
    pub dying: Vec<Entity>,
    /// The cells around the loaded ones read ahead on worker threads.
    pub ahead: ReadAhead,
    /// Model path fragments not to draw (diagnostics).
    pub hide: Vec<String>,
    /// Interior mode: this one cell instead of the exterior grid.
    pub interior: Option<u32>,
    /// Multiplier on every LIGH light's brightness (1 = as stored).
    pub light_scale: f32,
    /// References another system draws (NPCs travelling on the navmesh, nav.rs): cells
    /// do not spawn them.
    pub managed: std::collections::HashSet<u32>,
    /// Every placed actor and creature is another system's (`residents.rs`, with
    /// `--npc-packages all`): cells spawn none.
    pub manage_actors: bool,
    pub stats: StreamStats,
    /// The cells drawn most recently, for the AI's process levels (`cell_buffer.rs`).
    pub buffer: crate::cell_buffer::CellBuffer,
    /// The exterior cell the loaded grid is around (the camera's, or a travel's arrival).
    pub centre: Option<(i32, i32)>,
    /// Placed actors of loaded cells whose parts are still being read on a worker thread
    /// (`readahead::ready_to_draw`), drawn by [`draw_waiting_actors`] once they are in.
    pub waiting: Vec<WaitingActor>,
    /// Destroyed references drawn with their destruction stage's replacement model
    /// (`destroyed.rs`): kept here so a cell drawn again draws them so.
    pub model_overrides: HashMap<u32, String>,
    /// Co-op replication, the host's: its guests' surroundings, away from the host's own
    /// (`coop::replication`). Not drawn here; their residents run in the high process as
    /// those drawn do (`residents::simulated`).
    pub coop_areas: Vec<fnv_ai::LoadedArea>,
    /// Door travels so far ([`travel`]): what drew the place left must go (the full-detail
    /// ring, full_detail.rs, clears itself when it changes).
    pub travels: u64,
}

/// [design, #5771] The staged place's streamer (seamless doors): its place fields hold
/// the place drawn ahead under [`StagedRoot`] ([`stream_staged`]); a crossing trades them
/// with the current [`Streamer`]'s ([`Streamer::swap_place`]).
#[derive(Resource)]
pub struct StagedStreamer(pub Streamer);

/// `base` drawn with the model `path` (a DMDL replacement model) instead of its own.
pub fn base_object_with_model(base: BaseObject, path: &str) -> BaseObject {
    BaseObject { world_model: Some(path.to_string()), ..base }
}

/// A placed actor or creature of a loaded cell, drawn once its parts are read.
pub struct WaitingActor {
    cell: Entity,
    rt: Affine3A,
    at: Vec3,
    reference: u32,
    base: u32,
    creature: bool,
    hidden: bool,
}

impl Streamer {
    /// How much of an exterior cell is drawn: 0 not loaded … 1 fully drawn.
    pub fn cell_level(&self, c: (i32, i32)) -> f32 {
        match self.fades.get(&c) {
            Some(f) => f.level,
            None if self.loaded.contains_key(&c) => 1.0,
            None => 0.0,
        }
    }

    /// Cells around the camera, or a door's arrival outdoors, still to draw: 0 once settled;
    /// an interior not loaded yet is 1.
    pub fn cells_to_draw(&self) -> u32 {
        if self.settled {
            return 0;
        }
        if self.interior.is_some() {
            return u32::from(self.loaded.is_empty());
        }
        let Some(c) = self.arrival.or(self.centre) else { return 1 };
        let r = self.radius;
        let missing = (-r..=r).flat_map(|dx| (-r..=r).map(move |dy| (c.0 + dx, c.1 + dy))).filter(|k| !self.loaded.contains_key(k)).count();
        u32::try_from(missing).unwrap_or(u32::MAX)
    }

    /// [design, #5771] A streamer for the staged place: this one's settings (radius, fade
    /// time, cells per frame, hidden models, light scale, the references other systems
    /// draw, destroyed references' models, the travel count) and no place: nothing loaded,
    /// fading, spawning or dying, a fresh read-ahead, not settled, no interior, centre or
    /// arrival, no actor waiting, an empty cell buffer, no co-op area, counts at zero.
    pub fn staged_copy(&self) -> Streamer {
        Streamer {
            radius: self.radius,
            loaded: HashMap::new(),
            fades: HashMap::new(),
            fade_secs: self.fade_secs,
            settled: false,
            arrival: None,
            per_frame: self.per_frame,
            spawning: HashMap::new(),
            dying: Vec::new(),
            ahead: ReadAhead::default(),
            hide: self.hide.clone(),
            interior: None,
            light_scale: self.light_scale,
            managed: self.managed.clone(),
            manage_actors: self.manage_actors,
            stats: StreamStats::default(),
            buffer: Default::default(),
            centre: None,
            waiting: Vec::new(),
            model_overrides: self.model_overrides.clone(),
            coop_areas: Vec::new(),
            travels: self.travels,
        }
    }

    /// [design, #5771] Trade places with `other` at a seamless crossing: the fields that
    /// hold the place drawn (those [`Streamer::staged_copy`] leaves empty) are swapped; the
    /// settings and counts stay with each streamer. The cells waiting for their models start
    /// their wait again: the staged place waits by the real clock ([`stream_staged`]), the
    /// current place by the game's.
    pub fn swap_place(&mut self, other: &mut Streamer) {
        use std::mem::swap;
        swap(&mut self.loaded, &mut other.loaded);
        swap(&mut self.fades, &mut other.fades);
        swap(&mut self.settled, &mut other.settled);
        swap(&mut self.arrival, &mut other.arrival);
        swap(&mut self.spawning, &mut other.spawning);
        swap(&mut self.dying, &mut other.dying);
        swap(&mut self.ahead, &mut other.ahead);
        self.ahead.waiting.clear();
        other.ahead.waiting.clear();
        swap(&mut self.interior, &mut other.interior);
        swap(&mut self.buffer, &mut other.buffer);
        swap(&mut self.centre, &mut other.centre);
        swap(&mut self.waiting, &mut other.waiting);
        swap(&mut self.coop_areas, &mut other.coop_areas);
    }
}

/// Which cell to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CellKey {
    Exterior((i32, i32)),
    Interior(u32),
}

#[derive(Debug, Default, Clone)]
pub struct StreamStats {
    /// Cumulative cell construction and reference spawn attempts, including work that
    /// produces no visual [design, #2248: begin_cell, spawn_ref; quality_probe.rs].
    pub cell_starts: u64,
    pub reference_attempts: u64,
    pub cells_loaded: usize,
    pub refs_drawn: usize,
    pub refs_skipped_disabled: usize,
    pub refs_skipped_type: usize,
    pub refs_no_model: usize,
    /// References whose model failed to load, drawn as the game's error marker.
    pub refs_error_marker: usize,
    /// TREE references (SpeedTree, generated or as billboards).
    pub refs_speedtree: usize,
    /// References drawn with their own node hierarchy, playing an Idle sequence.
    pub refs_animated: usize,
    /// Of those, references whose base has "Random Anim Start" (a spread start phase).
    pub refs_random_start: usize,
    /// Doors that open in place, drawn with their node hierarchy (`crate::doors`).
    pub refs_doors: usize,
    /// Drawn references whose model has named sequences scripts can play (object_anims.rs).
    pub refs_group_rigs: usize,
    /// References drawn in the pose their `XRGD` stores (clutter skeletons, `nvf_play::clutter_pose`).
    pub refs_posed: usize,
    /// `NiBillboardNode`s of placed models drawn turning to the camera (`face_camera`,
    /// #2549), on both paths, and the references they belong to.
    pub billboards: usize,
    pub refs_billboards: usize,
    /// Imposters met in loaded cells, left to `crate::imposters`.
    pub refs_imposters: usize,
    pub water_planes: usize,
    pub lights: usize,
    /// Light sources of references not enabled at the start, spawned hidden.
    pub lights_hidden: usize,
    pub actors: crate::actors::ActorStats,
    pub shapes: usize,
    pub load_ms: f64,
    /// Frames the cells loaded took to spawn, all told.
    pub spawn_frames: usize,
    /// Cells that waited for their read-ahead, and cells drawn before it was done.
    pub cells_waited: usize,
    pub cells_forced: usize,
    pub skipped_types: HashMap<String, usize>,
    /// Frames [`stream`] found the main view's camera and the world root and went on
    /// ([`note_other_cameras`] reads it).
    pub frames: u64,
}

/// Game space → Bevy space.
pub fn game_to_bevy() -> Transform {
    Transform::from_rotation(Quat::from_rotation_x(-FRAC_PI_2))
}

/// Bevy-space position → game-space position.
pub fn bevy_to_game(p: Vec3) -> Vec3 {
    Vec3::new(p.x, -p.z, p.y)
}

/// `World`, with a parent above it (issue #1387). Bevy assigns the `GlobalTransform` of a root
/// whose tree is dirty, which marks it changed even with the same value, and then has to
/// recompute every direct child; a child's goes through `set_if_neq`, so with this parent
/// `World`'s stays unchanged when only something under it moves, and its clean direct
/// children stop at their test [design: bevy_transform 0.20.1 `src/systems.rs` :529, :707-718].
///
/// The parent has only `World` under it and stays identity: particles.rs and shot_fx.rs read
/// `World`'s local matrix as the game-to-Bevy conversion. What is directly under `World` stays
/// so (nav.rs `show_actor` finds a driven body by its parent being `World`).
///
/// `Staged world` under `Staged world parent` is the second root, the same way
/// ([`StagedRoot`], seamless doors, #5771). Each root carries the layer slot of the place
/// under it ([`PlaceRoot`]): A for both until a place is staged.
pub fn setup_root(mut commands: Commands) {
    let parent = commands.spawn((Name::new("World parent"), Transform::IDENTITY, Visibility::default(), bevy::camera::visibility::NoCpuCulling)).id();
    commands.spawn((Name::new("World"), WorldRoot, PlaceRoot { slot: Slot::A }, game_to_bevy(), Visibility::default(), bevy::camera::visibility::NoCpuCulling, ChildOf(parent)));
    let parent = commands.spawn((Name::new("Staged world parent"), Transform::IDENTITY, Visibility::default(), bevy::camera::visibility::NoCpuCulling)).id();
    commands.spawn((Name::new("Staged world"), StagedRoot, PlaceRoot { slot: Slot::A }, game_to_bevy(), Visibility::default(), bevy::camera::visibility::NoCpuCulling, ChildOf(parent)));
}

#[derive(Resource, Default)]
pub struct LoadedCellsGen(pub u64);

#[inline]
fn bump_loaded_gen(gen: Option<&mut LoadedCellsGen>) {
    if let Some(g) = gen {
        g.0 = g.0.wrapping_add(1);
    }
}

/// Optional Phase 3 GPU static shadow registration context threaded through cell streaming.
type ShadowGpuCtx<'a> = (
    &'a mut crate::outer_world_gpu::OuterWorldGpuState,
    &'a mut crate::static_shadows_gpu::ActiveShadowCellTracker,
    Option<&'a nvf_play::sim::SimState>,
);

/// [`stream`]'s actor resources and the frame's pace, as one parameter (a system takes at
/// most 16).
type StreamActors<'w> = (
    Option<Res<'w, crate::actors::ActorWorld>>,
    Option<Res<'w, nvf_play::sim::SimState>>,
    ResMut<'w, crate::readahead::ReadAhead>,
    Res<'w, crate::stream_pace::StreamPace>,
    Option<Res<'w, nvf_play::seamless::SeamlessSettings>>,
    Option<ResMut<'w, LoadedCellsGen>>,
    Option<ResMut<'w, crate::outer_world_gpu::OuterWorldGpuState>>,
    Option<ResMut<'w, crate::static_shadows_gpu::ActiveShadowCellTracker>>,
);

#[allow(clippy::too_many_arguments)]
pub fn stream(
    mut commands: Commands,
    world: Res<WorldData>,
    mut streamer: ResMut<Streamer>,
    root: Query<Entity, With<WorldRoot>>,
    camera: Query<&GlobalTransform, crate::fly::WorldCamera>,
    mut models: ModelCtx,
    mut terrain: TerrainMaterials,
    mut water: WaterCtx,
    mut trees: crate::tree::TreeCtx,
    mut grass: crate::grass::GrassCtx,
    mut emittance: ResMut<crate::emittance::EmittanceState>,
    time: Res<Time>,
    (actor_world, sim, mut ahead, pace, seamless, mut loaded_gen, mut outer_gpu, mut shadow_cells): StreamActors,
    mut actor_parts: ResMut<ActorParts>,
    loading: Option<Res<nvf_play::loading::Loading>>,
    children: Query<&Children>,
) {
    let _probe = crate::profile::ProbeScope::enter("upd::world_stream");
    // A handoff's new run loads nothing while the old run still holds its game.
    if !crate::handoff::old_run_gone() {
        return;
    }
    let (Ok(root), Ok(cam)) = (root.single(), camera.single()) else { return };
    streamer.stats.frames += 1;
    let before = (streamer.stats.actors.equipment_spawns, streamer.stats.actors.record_spawns);
    let frame_start = std::time::Instant::now();
    // Under the start's screen the cells wait for their read-ahead on the read pool
    // ([`start_pool_prep`]), unless a travel has gone out under it ([`start_pool_cells`]).
    let pool_prep = start_pool_prep();
    let pool_start = loading.as_deref().is_some_and(|l| start_pool_cells(pool_prep, l.starting(), l.travelling()));
    // Behind a travel's screen they wait for it too, counted apart ([`travel_pool_cells`]).
    let pool_travel = loading.as_deref().is_some_and(|l| travel_pool_cells(stream_pool_wait(), l.travelling()));
    let behind_screen = loading.is_some_and(|l| l.unseen_frames());
    let mut actors = actor_world.as_deref().map(|w| (w, &mut *actor_parts, sim.as_deref().map(|s| &s.world), &mut *ahead));
    let mut shadow_gpu: Option<ShadowGpuCtx<'_>> = match (outer_gpu.as_deref_mut(), shadow_cells.as_deref_mut()) {
        (Some(g), Some(t)) if g.static_shadows_enabled() => Some((g, t, sim.as_deref())),
        _ => None,
    };
    let ajar_doors = crate::doors::ajar_drawn(seamless.as_deref());
    // Before the start square is in, and behind a loading screen, the budgets are whole.
    let paced = streamer.settled && !behind_screen;
    let despawn_cap = despawn_per_frame(cfg!(target_os = "android"));
    despawn_dying_up_to(&mut commands, &mut streamer.dying, &children, if paced { pace.count(despawn_cap) } else { despawn_cap });
    if let Some(id) = streamer.interior {
        let s = &mut *streamer;
        let deadline = frame_start + INTERIOR_LOAD_SLICE;
        s.ahead.interior_deadline = Some(deadline);
        if s.loaded.is_empty() {
            let mut spawn = if let Some(mut spawn) = s.spawning.remove(&INTERIOR_KEY) {
                spawn.frames += 1;
                spawn
            } else {
                if !interior_ready(&world, &mut s.ahead, id, &s.hide, &mut models) {
                    return;
                }
                let tile = terrain.settings.tile;
                let (entity, refs, origin, start) = begin_cell(
                    &mut commands, &world, CellKey::Interior(id), None, tile,
                    &mut models, &mut terrain, &mut water, true, s,
                );
                commands.entity(root).add_child(entity);
                CellSpawn {
                    entity,
                    refs,
                    origin,
                    start,
                    next: 0,
                    ms: 0.0,
                    frames: 1,
                    grass: None,
                    active_batch_items: Vec::new(),
                    active_batch_task: None,
                }
            };
            let (entity, origin) = (spawn.entity, spawn.origin);
            spawn_until(&spawn.refs, &mut spawn.next, Some(deadline), |r| {
                spawn_ref(&mut commands, &world, entity, origin, r, &mut models, &mut water, &mut trees, &mut emittance, &mut actors, &mut shadow_gpu, None, s, ajar_doors);
            });
            spawn.ms += frame_start.elapsed().as_secs_f64() * 1000.0;
            if spawn.next == spawn.refs.len() {
                finish_cell(&mut commands, s, INTERIOR_KEY, spawn, false, loaded_gen.as_deref_mut());
                s.ahead.interior = None;
            } else {
                s.spawning.insert(INTERIOR_KEY, spawn);
            }
        }
        s.settled = interior_settled(s.loaded.get(&INTERIOR_KEY).copied(), s.waiting.iter().map(|actor| actor.cell));
        crate::profile::actor_spawns(streamer.stats.actors.equipment_spawns - before.0, streamer.stats.actors.record_spawns - before.1);
        return;
    }
    let g = bevy_to_game(cam.translation());
    let centre = streamer.arrival.unwrap_or_else(|| cell_of(g.x, g.y));
    // Before the start square is in (or behind a loading screen) cells are drawn whole in
    // the frame they load, as before; after it, over frames within a time budget, hidden
    // until all their references are in, then faded in (module docs of `CellSpawn`).
    let deadline = frame_start + if paced { pace.time(SPAWN_BUDGET) } else { LOADING_SCREEN_FRAME };
    let frame = CellFrame { start: frame_start, deadline, budgeted: paced, behind_screen, pool_start, pool_travel };
    let radius = streamer.radius;
    stream_cells(&mut commands, &world, &mut streamer, root, (centre, radius), frame, &time, &mut models, &mut terrain, &mut water, &mut trees, &mut grass, &mut emittance, &mut actors, &mut shadow_gpu, loaded_gen.as_deref_mut(), ajar_doors);
    if paced {
        pace.spent(frame_start.elapsed());
    }
    crate::profile::actor_spawns(streamer.stats.actors.equipment_spawns - before.0, streamer.stats.actors.record_spawns - before.1);
}

/// What [`stream_cells`] may spend of the frame: from `start`, until `deadline` when
/// `budgeted` (after the start square is in, not behind a loading screen; otherwise cells
/// are drawn whole in the frame they load); `behind_screen`: a loading screen hides the
/// frame (as many cells as fit in its loading time); `pool_start`: the cells are the
/// start's, which wait for the read pool ([`start_pool_cells`]).
#[derive(Clone, Copy)]
struct CellFrame {
    start: std::time::Instant,
    deadline: std::time::Instant,
    budgeted: bool,
    behind_screen: bool,
    pool_start: bool,
    pool_travel: bool,
}

/// The exterior cells within `r` steps of `centre` drawn by `streamer` under `root`: those
/// beyond one more step unloaded (faded out first), the ring beyond read ahead
/// ([`read_ahead`]), the cells under way spawned on and the missing ones begun once their
/// models are prepared (or after waiting [`MAX_WAIT_SECS`]), nearest first, as `frame`
/// allows; settled once every cell wanted is in. [`stream`] runs it for the current place
/// around the camera (or a travel's arrival), [`stream_staged`] for the staged place
/// around the far door's arrival (#5771).
#[allow(clippy::too_many_arguments)]
fn stream_cells(
    commands: &mut Commands,
    world: &WorldData,
    streamer: &mut Streamer,
    root: Entity,
    (centre, r): ((i32, i32), i32),
    frame: CellFrame,
    time: &Time,
    models: &mut ModelCtx,
    terrain: &mut TerrainMaterials,
    water: &mut WaterCtx,
    trees: &mut crate::tree::TreeCtx,
    grass: &mut crate::grass::GrassCtx,
    emittance: &mut crate::emittance::EmittanceState,
    actors: &mut Option<ActorDraw<'_, '_>>,
    shadow_gpu: &mut Option<ShadowGpuCtx<'_>>,
    mut loaded_gen: Option<&mut LoadedCellsGen>,
    ajar_doors: bool,
) {
    let CellFrame { start: frame_start, deadline, budgeted, behind_screen, pool_start, pool_travel } = frame;
    streamer.centre = Some(centre);
    let want: HashSet<(i32, i32)> =
        (-r..=r).flat_map(|dx| (-r..=r).map(move |dy| (centre.0 + dx, centre.1 + dy))).collect();
    let steps = |c: &(i32, i32)| (c.0 - centre.0).abs().max((c.1 - centre.1).abs());

    // Unload with one cell of hysteresis, fading out first (fade.rs). A cell still being
    // spawned is dropped at once: it has not been shown.
    let far: Vec<(i32, i32)> = streamer.loaded.keys().filter(|c| steps(c) > r + 1).copied().collect();
    let fading = streamer.fade_secs > 0.0;
    for c in far {
        if fading {
            streamer.fades.entry(c).or_insert(CellFade::new(1.0, true)).leaving = true;
        } else if let Some(e) = streamer.loaded.remove(&c) {
            bump_loaded_gen(loaded_gen.as_deref_mut());
            retire(commands, &mut streamer.dying, e);
        }
    }
    let gone: Vec<(i32, i32)> = streamer.spawning.keys().filter(|c| steps(c) > r + 1).copied().collect();
    for c in gone {
        if let Some(sp) = streamer.spawning.remove(&c) {
            retire(commands, &mut streamer.dying, sp.entity);
        }
    }
    // Cells wanted again while fading out fade back in.
    for c in &want {
        if let Some(f) = streamer.fades.get_mut(c) {
            f.leaving = false;
        }
    }
    let rate = if fading { time.delta_secs() / streamer.fade_secs } else { 1.0 };
    let mut gone = Vec::new();
    for (c, f) in &mut streamer.fades {
        f.level = (f.level + if f.leaving { -rate } else { rate }).clamp(0.0, 1.0);
        if f.leaving && f.level <= 0.0 {
            gone.push(*c);
        }
    }
    for c in gone {
        streamer.fades.remove(&c);
        if let Some(e) = streamer.loaded.remove(&c) {
            bump_loaded_gen(loaded_gen.as_deref_mut());
            retire(commands, &mut streamer.dying, e);
        }
    }

    // Read ahead the cells up to one step beyond the loaded ones (worker threads); while
    // settling behind a loading screen, dedicate the pool to the wanted square first so
    // arrival cells are not queued behind the outer ring [design].
    let now = time.elapsed_secs_f64();
    let tile = terrain.settings.tile;
    let ahead_ring = if streamer.settled { r + 1 } else { r };
    {
        let _span = info_span!("world::cell_read_ahead").entered();
        read_ahead(world, streamer, centre, (r, ahead_ring), tile, models);
    }

    // In play, cells are spawned over frames within `SPAWN_BUDGET`, hidden until all
    // references are in, then faded in. Behind a loading screen with pool wait active,
    // slice exterior spawns to `COVERED_LOAD_SLICE` so no single frame freezes the screen
    // [design].
    let sliced = budgeted || (behind_screen && (pool_start || pool_travel || cfg!(target_os = "android")));
    let deadline = if budgeted {
        deadline
    } else if sliced {
        frame_start + COVERED_LOAD_SLICE
    } else {
        deadline
    };

    // Cells under way first, nearest first.
    let mut order: Vec<(i32, i32)> = streamer.spawning.keys().copied().collect();
    order.sort_by_key(|c| steps(c) * 1000 + (c.0 - centre.0).abs() + (c.1 - centre.1).abs());
    for c in order {
        if sliced && std::time::Instant::now() >= deadline {
            break;
        }
        let Some(mut sp) = streamer.spawning.remove(&c) else { continue };
        let t0 = std::time::Instant::now();
        let s = &mut *streamer;
        // What is left of its start first (terrain quadrants, grass), then its references.
        let started = sp.start(commands, world, models, terrain, grass, &mut water.buffers, sliced, || sliced && std::time::Instant::now() >= deadline);
        if started {
            let _span = info_span!("world::cell_refs").entered();
            let (e, origin) = (sp.entity, sp.origin);
            let batch_on = crate::static_batch::active_static_batch_enabled();
            spawn_until(&sp.refs, &mut sp.next, sliced.then_some(deadline), |r| {
                spawn_ref(
                    commands,
                    world,
                    e,
                    origin,
                    r,
                    models,
                    water,
                    trees,
                    emittance,
                    actors,
                    shadow_gpu,
                    batch_on.then_some(&mut sp.active_batch_items),
                    s,
                    ajar_doors,
                )
            });
        }
        // All in but its grass / active static batch merge, still on a read thread: the cell waits.
        let done = started
            && sp.next >= sp.refs.len()
            && sp.grown(commands, grass, models, &mut water.buffers)
            && sp.finish_active_batches(commands, &mut models.meshes, sliced);
        sp.ms += t0.elapsed().as_secs_f64() * 1000.0;
        sp.frames += 1;
        if !done {
            streamer.spawning.insert(c, sp);
        } else {
            finish_cell(commands, streamer, c, sp, fading, loaded_gen.as_deref_mut());
        }
    }

    let mut missing: Vec<(i32, i32)> =
        want.iter().filter(|c| !streamer.loaded.contains_key(c) && !streamer.spawning.contains_key(c)).copied().collect();
    missing.sort_by_key(|c| steps(c) * 1000 + (c.0 - centre.0).abs() + (c.1 - centre.1).abs());
    for (started, c) in missing.into_iter().enumerate() {
        // Behind a loading screen: as many cells as fit in the frame's loading slice.
        if !budgeted && started >= streamer.per_frame && !(behind_screen && std::time::Instant::now() < deadline) {
            break;
        }
        if sliced && !budgeted && std::time::Instant::now() >= deadline {
            break;
        }
        if budgeted && (started >= streamer.per_frame || std::time::Instant::now() >= deadline) {
            break;
        }
        // Drawn once its models are prepared (read ahead), or after waiting long enough. The
        // cell waited for is needed now: what it still waits for moves up the read pool's
        // queue.
        let now_priority = ReadPriority::new(ReadClass::Now, cell_priority(c, centre, r).rank);
        let ready = cell_ready(world, &mut streamer.ahead, c, models, now_priority);
        let since = *streamer.ahead.waiting.entry(c).or_insert(now);
        let on_pool = (!budgeted && (pool_start || pool_travel)).then_some(pool_start);
        let done = pool_progress(models);
        let pool_wait = on_pool.map(|start| streamer.ahead.screen(start).pool_wait(frame_start, done, stream_pool_wait()));
        let forced = !ready && wait_over(budgeted, now - since, pool_wait);
        if !ready && !forced {
            // Nearer cells first: a farther one does not jump the queue.
            break;
        }
        if let Some(start) = on_pool {
            streamer.ahead.screen(start).drawn(ready);
        }
        streamer.ahead.waiting.remove(&c);
        streamer.stats.cells_waited += usize::from(now > since);
        streamer.stats.cells_forced += usize::from(forced && budgeted);
        let t0 = std::time::Instant::now();
        let prep = streamer.ahead.listed.remove(&c).and_then(|a| a.terrain);
        let s = &mut *streamer;
        let (e, refs, origin, start) = {
            let _span = info_span!("world::cell_start").entered();
            begin_cell(commands, world, CellKey::Exterior(c), prep, tile, models, terrain, water, sliced, s)
        };
        commands.entity(root).add_child(e);
        let mut sp = CellSpawn {
            entity: e,
            refs,
            next: 0,
            origin,
            ms: 0.0,
            frames: 1,
            start,
            grass: None,
            active_batch_items: Vec::new(),
            active_batch_task: None,
        };
        let started = sp.start(commands, world, models, terrain, grass, &mut water.buffers, sliced, || sliced && std::time::Instant::now() >= deadline);
        if started {
            let _span = info_span!("world::cell_refs").entered();
            let batch_on = crate::static_batch::active_static_batch_enabled();
            spawn_until(&sp.refs, &mut sp.next, sliced.then_some(deadline), |r| {
                spawn_ref(
                    commands,
                    world,
                    e,
                    origin,
                    r,
                    models,
                    water,
                    trees,
                    emittance,
                    actors,
                    shadow_gpu,
                    batch_on.then_some(&mut sp.active_batch_items),
                    s,
                    ajar_doors,
                )
            });
        }
        let done = started
            && sp.next >= sp.refs.len()
            && sp.grown(commands, grass, models, &mut water.buffers)
            && sp.finish_active_batches(commands, &mut models.meshes, sliced);
        sp.ms = t0.elapsed().as_secs_f64() * 1000.0;
        if !done {
            streamer.spawning.insert(c, sp);
        } else {
            finish_cell(commands, streamer, c, sp, fading, loaded_gen.as_deref_mut());
        }
    }
    if !streamer.settled && want.iter().all(|c| streamer.loaded.contains_key(c)) {
        streamer.settled = true;
        streamer.arrival = None;
        if let Some(line) = streamer.ahead.start.settled_line() {
            info!("{line}");
        }
        if let Some(line) = streamer.ahead.travel.travel_line() {
            info!("{line}");
        }
    }
}

/// [design, #5771] The staged place's cells outdoors: those within this many steps of the
/// far door's arrival (3 x 3), what a cut shows first around the player; the cells beyond
/// stream in once it is the current place.
const STAGED_RADIUS: i32 = 1;

/// [design, #5771] Draw the staged place (seamless doors) under [`StagedRoot`]: outdoors
/// its cells within [`STAGED_RADIUS`] of the far door's arrival, as the current place's
/// are drawn ([`stream_cells`]); an interior over frames ([`stream_staged_interior`]).
/// Always budgeted, each cell hidden until it is all in, with half the frame's spawn
/// budget, and only while the current place is settled and spawns nothing (it comes
/// first), no loading screen is up and the render side took the staging
/// ([`stage_events`]); while a crossing holds the screen black for it, with the whole budget
/// whatever the current place does (nothing of it is seen then). What a release retired is
/// despawned in slices meanwhile. Its clock is real time, as the crossing's: a held black
/// stops the game's clock (nvf-play `pause::freeze_picture`), and the place it waits for
/// must still come in.
#[allow(clippy::too_many_arguments)]
pub fn stream_staged(
    mut commands: Commands,
    world: Res<WorldData>,
    (streamer, mut staged, place, render): (Res<Streamer>, ResMut<StagedStreamer>, Res<nvf_play::seamless::Staged>, Res<StagedRender>),
    root: Query<Entity, With<StagedRoot>>,
    mut models: ModelCtx,
    mut terrain: TerrainMaterials,
    mut water: WaterCtx,
    mut trees: crate::tree::TreeCtx,
    mut grass: crate::grass::GrassCtx,
    mut emittance: ResMut<crate::emittance::EmittanceState>,
    time: Res<Time<Real>>,
    (actor_world, sim, mut ahead, pace, seamless, _loaded_gen, mut outer_gpu, mut shadow_cells): StreamActors,
    mut actor_parts: ResMut<ActorParts>,
    loading: Option<Res<nvf_play::loading::Loading>>,
    children: Query<&Children>,
) {
    let s = &mut staged.0;
    despawn_dying_up_to(&mut commands, &mut s.dying, &children, (pace.count(DESPAWN_PER_FRAME) / 2).max(1));
    let (Some(p), Ok(root)) = (place.place.as_ref(), root.single()) else { return };
    let holding = place.crossing.is_some_and(|c| c.swapped.is_none());
    if render.dest != Some(p.link.dest) || (!holding && (!streamer.settled || !streamer.spawning.is_empty())) || loading.is_some_and(|l| l.active()) {
        return;
    }
    let frame_start = std::time::Instant::now();
    let deadline = frame_start + if holding { pace.time(SPAWN_BUDGET) } else { pace.time(SPAWN_BUDGET) / 2 };
    let before = (s.stats.actors.equipment_spawns, s.stats.actors.record_spawns);
    let mut actors = actor_world.as_deref().map(|w| (w, &mut *actor_parts, sim.as_deref().map(|s| &s.world), &mut *ahead));
    let mut shadow_gpu: Option<ShadowGpuCtx<'_>> = match (outer_gpu.as_deref_mut(), shadow_cells.as_deref_mut()) {
        (Some(g), Some(t)) if g.static_shadows_enabled() => Some((g, t, sim.as_deref())),
        _ => None,
    };
    let ajar_doors = crate::doors::ajar_drawn(seamless.as_deref());
    match s.interior {
        Some(id) => stream_staged_interior(&mut commands, &world, s, root, id, (deadline, time.elapsed_secs_f64()), &mut models, &mut terrain, &mut water, &mut trees, &mut emittance, &mut actors, &mut shadow_gpu, ajar_doors),
        None => {
            let [x, y, _] = p.link.arrival.0;
            let frame = CellFrame { start: frame_start, deadline, budgeted: true, behind_screen: false, pool_start: false, pool_travel: false };
            stream_cells(&mut commands, &world, s, root, (cell_of(x, y), STAGED_RADIUS), frame, &time.as_generic(), &mut models, &mut terrain, &mut water, &mut trees, &mut grass, &mut emittance, &mut actors, &mut shadow_gpu, None, ajar_doors);
        }
    }
    pace.spent(frame_start.elapsed());
    crate::profile::actor_spawns(s.stats.actors.equipment_spawns - before.0, s.stats.actors.record_spawns - before.1);
}

/// [design, #5771] [`stream_staged`] for interior `id`: its references' models read ahead
/// first ([`read_ahead_interior`], or waited for [`MAX_WAIT_SECS`]), then its one cell
/// begun hidden under [`INTERIOR_KEY`] and its references spawned until `deadline` each
/// frame; shown and settled once all are in. Never [`load_cell`], whose whole cell in one
/// frame would be a hitch in play. `now`: real seconds ([`stream_staged`]).
#[allow(clippy::too_many_arguments)]
fn stream_staged_interior(
    commands: &mut Commands,
    world: &WorldData,
    s: &mut Streamer,
    root: Entity,
    id: u32,
    (deadline, now): (std::time::Instant, f64),
    models: &mut ModelCtx,
    terrain: &mut TerrainMaterials,
    water: &mut WaterCtx,
    trees: &mut crate::tree::TreeCtx,
    emittance: &mut crate::emittance::EmittanceState,
    actors: &mut Option<ActorDraw<'_, '_>>,
    shadow_gpu: &mut Option<ShadowGpuCtx<'_>>,
    ajar_doors: bool,
) {
    if s.settled {
        return;
    }
    let t0 = std::time::Instant::now();
    let mut sp = match s.spawning.remove(&INTERIOR_KEY) {
        Some(sp) => sp,
        None => {
            let ready = read_ahead_interior(world, &mut s.ahead, id, &s.hide, models);
            let since = *s.ahead.waiting.entry(INTERIOR_KEY).or_insert(now);
            let forced = !ready && wait_over(true, now - since, None);
            if !ready && !forced {
                return;
            }
            s.ahead.waiting.remove(&INTERIOR_KEY);
            s.ahead.listed.remove(&INTERIOR_KEY);
            s.stats.cells_waited += usize::from(now > since);
            s.stats.cells_forced += usize::from(forced);
            let tile = terrain.settings.tile;
            // An interior has no landscape or grass: no start to take.
            let (e, refs, origin, start) = begin_cell(commands, world, CellKey::Interior(id), None, tile, models, terrain, water, true, s);
            commands.entity(root).add_child(e);
            CellSpawn {
                entity: e,
                refs,
                next: 0,
                origin,
                ms: 0.0,
                frames: 0,
                start,
                grass: None,
                active_batch_items: Vec::new(),
                active_batch_task: None,
            }
        }
    };
    let (e, origin) = (sp.entity, sp.origin);
    spawn_until(&sp.refs, &mut sp.next, Some(deadline), |r| {
        spawn_ref(commands, world, e, origin, r, models, water, trees, emittance, actors, shadow_gpu, None, s, ajar_doors)
    });
    sp.ms += t0.elapsed().as_secs_f64() * 1000.0;
    sp.frames += 1;
    if sp.next < sp.refs.len() {
        s.spawning.insert(INTERIOR_KEY, sp);
        return;
    }
    finish_cell(commands, s, INTERIOR_KEY, sp, false, None);
    s.settled = true;
}

/// Spawn the references `refs[*next..]` one at a time with `spawn`, until all are in or,
/// with a `deadline`, the deadline has passed (checked before each one).
pub(crate) fn spawn_until(refs: &[u32], next: &mut usize, deadline: Option<std::time::Instant>, mut spawn: impl FnMut(u32)) {
    while *next < refs.len() && !deadline.is_some_and(|d| std::time::Instant::now() >= d) {
        let r = refs[*next];
        *next += 1;
        spawn(r);
    }
}

/// Main-thread time a frame spends spawning cells once the start square is in
/// [engineering choice: about a fifth of a 60 fps frame; a town cell's few thousand
/// references take a few frames, which the cell fade and the read-ahead ring cover].
/// Above 60 fps a frame gets the same share of itself (stream_pace.rs), as it does of
/// [`DESPAWN_PER_FRAME`] and [`TAKE_IN_BUDGET`].
const SPAWN_BUDGET: std::time::Duration = std::time::Duration::from_micros(1500);

/// Seconds a cell waits for its read-ahead before it is drawn anyway, preparing what is
/// missing on the main thread [engineering choice]. Behind a loading screen: seconds the
/// read pool may go without finishing any work ([`PoolWait::over`]).
const MAX_WAIT_SECS: f64 = 1.5;

/// [design] Per-frame main-thread slice for covered exterior cell spawns while a loading
/// screen waits on the read pool, so draining prepared cells never freezes a frame.
const COVERED_LOAD_SLICE: std::time::Duration = std::time::Duration::from_millis(20);

/// [design] The longest a loading screen's cells wait for the read pool while it is still
/// finishing work ([`PoolWait::over`]): a safety cap after which the rest is prepared on
/// the main thread as before.
const POOL_WAIT_CAP_SECS: f64 = 30.0;

/// How long a loading screen's cells have waited for the read pool ([`StartPrep::pool_wait`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct PoolWait {
    /// Real seconds since the screen's first cell was asked for.
    total: f64,
    /// Real seconds since the read pool last finished any work ([`pool_progress`]).
    idle: f64,
    /// [`stream_pool_wait`]: the wait ends when the pool stalls; otherwise (the test aid)
    /// after [`MAX_WAIT_SECS`] in all.
    by_progress: bool,
}

impl PoolWait {
    /// [design] Whether the cells stop waiting and the rest is prepared on the main
    /// thread: once the pool has finished nothing for [`MAX_WAIT_SECS`] (stalled, or one
    /// file far slower than the rest), or after [`POOL_WAIT_CAP_SECS`] in all. A pool still
    /// finishing work prepares the cells' models and textures on its threads, in parallel,
    /// while the main thread keeps the screen drawn.
    fn over(self) -> bool {
        if self.by_progress {
            self.idle >= MAX_WAIT_SECS || self.total >= POOL_WAIT_CAP_SECS
        } else {
            self.total >= MAX_WAIT_SECS
        }
    }
}

/// Whether a cell whose models are not all prepared is drawn now, the rest prepared on the
/// main thread: in play once it has waited [`MAX_WAIT_SECS`] (`waited`, game seconds);
/// before the start square is in or behind a screen at once, except under the start's
/// screen ([`start_pool_prep`]) or a travel's ([`travel_pool_cells`]) (`pool_wait`),
/// where the cells wait for the read pool until [`PoolWait::over`]. The screen stays up
/// until they are all drawn either way.
fn wait_over(budgeted: bool, waited: f64, pool_wait: Option<PoolWait>) -> bool {
    if budgeted {
        waited >= MAX_WAIT_SECS
    } else {
        pool_wait.is_none_or(PoolWait::over)
    }
}

/// Work the read pool has finished for the world so far: models prepared
/// (`ModelCache::pool_completions`) and cell listings and texture warms
/// ([`POOL_CELL_WORK`]). Grows while the pool is making progress.
fn pool_progress(models: &ModelCtx) -> u64 {
    models.cache.pool_completions() + POOL_CELL_WORK.load(std::sync::atomic::Ordering::Relaxed)
}

/// Cell listings and texture warms the read pool has finished ([`pool_progress`]).
static POOL_CELL_WORK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// [design] Whether a travel's cells wait for the read pool under its screen
/// ([`travel_pool_cells`]) and loading screens wait for the pool while it makes progress
/// ([`PoolWait::over`]). Test aid `NVF_STREAM_POOL_WAIT=0`: as before, a travel's cells drawn
/// at once with their models and textures read on the main thread, and the start's wait for
/// the read pool capped at [`MAX_WAIT_SECS`] in all (to compare).
fn stream_pool_wait() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("NVF_STREAM_POOL_WAIT").ok().as_deref().map(str::trim) != Some("0");
        if !on {
            info!("test aid NVF_STREAM_POOL_WAIT=0: a travel's cells are drawn at once, their models and textures prepared on the main thread; the start's wait for the read pool is capped at {MAX_WAIT_SECS} s");
        }
        on
    })
}

/// [design] Whether the cells asked for this frame are a travel's, which wait for the
/// read pool behind its screen ([`wait_over`]) and are counted in the travel's line
/// (`ReadAhead::travel`): with the wait `on` ([`stream_pool_wait`]) and a travel's screen
/// up, a travel sent under the start's screen included (its own count: the start's is
/// [`start_pool_cells`]'s).
fn travel_pool_cells(on: bool, travelling: bool) -> bool {
    on && travelling
}

/// Whether the cells asked for this frame are the start's, which wait for the read pool
/// ([`wait_over`]) and are counted in the start's line ([`StartPrep`]): with the pool
/// preparation `on` ([`start_pool_prep`]), under the start's screen, and not for a travel
/// that went out under it, whose cells wait as behind any travel's screen
/// ([`travel_pool_cells`]) with counts of their own, not the start's `StartPrep::since`.
fn start_pool_cells(on: bool, starting: bool, travelling: bool) -> bool {
    on && starting && !travelling
}

/// Direct children of retired cells despawned per frame (each with everything below it)
/// [engineering choice: a town cell's references go in a few frames].
const DESPAWN_PER_FRAME: usize = 200;
/// Lower per-frame cell teardown cap on Android so retiring heavy exterior cells spreads
/// across frames without spiking near mobile GPU watchdog limits [design, #7981].
const ANDROID_DESPAWN_PER_FRAME: usize = 64;

fn despawn_per_frame(is_android: bool) -> usize {
    if is_android { ANDROID_DESPAWN_PER_FRAME } else { DESPAWN_PER_FRAME }
}

/// A cell whose references are being spawned over frames (after the start square is in:
/// [`stream`]). Its entity is hidden until the last reference is in; then it joins
/// `Streamer::loaded` and fades in as a cell loaded in one frame did, so nothing reads it
/// half drawn (the LOD stands in for it meanwhile).
#[derive(Debug)]
pub struct CellSpawn {
    /// The cell's entity (also read by terrain_lod.rs: a cell being spawned is alive).
    pub entity: Entity,
    refs: Vec<u32>,
    /// Index of the next reference to spawn.
    next: usize,
    /// The cell's origin (game space).
    origin: Vec3,
    /// Main-thread time spent on it so far, and the frames it took.
    ms: f64,
    frames: u32,
    /// What is left of its start (terrain, grass) before its references.
    start: Option<CellStart>,
    /// Its grass being grown on a read thread (grass.rs `GrassCtx::begin`); the cell is
    /// shown once it is in ([`CellSpawn::grown`]), so the grass appears with it.
    grass: Option<crate::grass::GrassGrowth>,
    /// Strictly static exterior `STAT`/`SCOL` shapes queued for per-cell static batching.
    active_batch_items: Vec<crate::static_batch::BatchItem>,
    /// Background merge task on `nvf_assets::read_pool` for [`Self::active_batch_items`].
    active_batch_task: Option<crate::static_batch::BatchTask>,
}

/// [design] What is left of a cell's start before its references are spawned
/// (docs/design/streaming-hitches.md §3.4). A cell's terrain and grass used to be spawned in
/// one piece when the cell was begun, whatever was left of the frame's spawn budget (up to
/// 4.6 ms against a budget of 1.5 ms at 120 fps [observed 2026-11-20]). They are steps now:
/// each of the terrain's four quadrants, then the grass, and [`stream`] stops between two of
/// them when its budget is spent. The cell is hidden until its last reference is in, so a
/// cell part-way through its start is not seen; a cell loaded whole (the start's square,
/// behind a loading screen) takes every step at once, as before.
enum CellStart {
    Terrain { spawn: Box<crate::terrain::TerrainSpawn>, land_id: u32, water: Option<f32> },
    Grass { land: Box<fnv_world::land::Land>, surface: Box<fnv_world::land_surface::Surface>, land_id: u32, grid: (i32, i32), water: Option<f32> },
}

impl std::fmt::Debug for CellStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Terrain { .. } => "CellStart::Terrain",
            Self::Grass { .. } => "CellStart::Grass",
        })
    }
}

impl CellStart {
    /// Take the next step; `None` when the start is done. With `growth` the grass is grown
    /// on a read thread and left there to be taken in ([`CellSpawn::grown`]); without, it
    /// is grown here.
    #[allow(clippy::too_many_arguments)]
    fn step(self, commands: &mut Commands, cell: Entity, world: &WorldData, models: &mut ModelCtx, terrain: &mut TerrainMaterials, grass: &mut crate::grass::GrassCtx, buffers: &mut Assets<bevy::render::storage::ShaderBuffer>, growth: Option<&mut Option<crate::grass::GrassGrowth>>) -> Option<Self> {
        match self {
            Self::Terrain { mut spawn, land_id, water } => {
                let _span = info_span!("world::cell_terrain").entered();
                let tm = &mut TerrainCtx { tm: terrain, assets: models };
                if !spawn.step(commands, cell, world, tm) {
                    return Some(Self::Terrain { spawn, land_id, water });
                }
                let grid = spawn.grid();
                let (land, surface) = spawn.finish(commands, cell, tm);
                Some(Self::Grass { land: Box::new(land), surface: Box::new(surface), land_id, grid, water })
            }
            Self::Grass { land, surface, land_id, grid, water } => {
                let _span = info_span!("world::cell_grass").entered();
                match growth {
                    Some(growth) => *growth = grass.begin(commands, cell, world, land_id, *land, *surface, grid, water, models, buffers),
                    None => grass.spawn(commands, cell, world, land_id, &land, &surface, grid, water, models, buffers),
                }
                None
            }
        }
    }
}

/// Whether a cell's start is taken in steps (`NVF_CELL_START_STEPS=0`: whole, in the frame
/// the cell is begun, as before; to compare).
fn start_in_steps() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("NVF_CELL_START_STEPS").is_ok_and(|v| v.trim() == "0"))
}

impl CellSpawn {
    /// The cell's start, as far as `stop` allows (asked before each step); `true` when it
    /// is done and the references can follow. `over_frames`: the cell is spawned over
    /// frames (hidden meanwhile), so its grass can be grown on a read thread; a cell
    /// loaded whole grows it here.
    #[allow(clippy::too_many_arguments)]
    fn start(&mut self, commands: &mut Commands, world: &WorldData, models: &mut ModelCtx, terrain: &mut TerrainMaterials, grass: &mut crate::grass::GrassCtx, buffers: &mut Assets<bevy::render::storage::ShaderBuffer>, over_frames: bool, stop: impl Fn() -> bool) -> bool {
        let steps = start_in_steps();
        let apart = over_frames && crate::stream_pace::on_read_threads();
        while let Some(start) = self.start.take() {
            if steps && stop() {
                self.start = Some(start);
                return false;
            }
            self.start = start.step(commands, self.entity, world, models, terrain, grass, buffers, apart.then_some(&mut self.grass));
        }
        true
    }

    /// Whether the cell's grass is in: taken in now if the read thread is done with it
    /// (`true` also when none is being grown).
    fn grown(&mut self, commands: &mut Commands, grass: &mut crate::grass::GrassCtx, models: &mut ModelCtx, buffers: &mut Assets<bevy::render::storage::ShaderBuffer>) -> bool {
        let Some(mut growth) = self.grass.take() else { return true };
        match growth.ready() {
            Some(grown) => {
                let _span = info_span!("world::cell_grass").entered();
                grass.finish(commands, self.entity, growth.grid, grown, models, buffers);
                true
            }
            None => {
                self.grass = Some(growth);
                false
            }
        }
    }

    /// Finish merging and spawning active exterior static batches once all refs have been
    /// walked. When `over_frames` is true, merges asynchronously on `read_pool` so cell
    /// streaming incurs zero main-thread merge hitch; when false, merges synchronously.
    fn finish_active_batches(
        &mut self,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        over_frames: bool,
    ) -> bool {
        if !self.active_batch_items.is_empty() && self.active_batch_task.is_none() {
            let items = std::mem::take(&mut self.active_batch_items);
            if over_frames && crate::stream_pace::on_read_threads() {
                self.active_batch_task = Some(crate::static_batch::spawn_active_merge_task(items));
            } else {
                let _span = info_span!("world::active_static_batch").entered();
                let built = crate::static_batch::build_active_cell_batches(items);
                crate::static_batch::spawn_active_batches(commands, self.entity, built, meshes);
                return true;
            }
        }
        let Some(mut task) = self.active_batch_task.take() else {
            return true;
        };
        match bevy::tasks::futures::check_ready(&mut task) {
            Some(built) => {
                let _span = info_span!("world::active_static_batch").entered();
                crate::static_batch::spawn_active_batches(commands, self.entity, built, meshes);
                true
            }
            None => {
                self.active_batch_task = Some(task);
                false
            }
        }
    }
}

/// The cell `c` is all in: shown, loaded, faded in.
fn finish_cell(commands: &mut Commands, streamer: &mut Streamer, c: (i32, i32), sp: CellSpawn, fading: bool, loaded_gen: Option<&mut LoadedCellsGen>) {
    commands.entity(sp.entity).insert((Visibility::Inherited, bevy::camera::visibility::NoCpuCulling));
    streamer.loaded.insert(c, sp.entity);
    bump_loaded_gen(loaded_gen);
    if fading && streamer.settled {
        // Only cells streamed in after the start square fade in; initial cells appear at
        // full opacity without `VisibilityRange` so they keep hardware Early-Z.
        streamer.fades.insert(c, CellFade::new(0.0, false));
    }
    let s = &mut streamer.stats;
    s.cells_loaded += 1;
    s.load_ms += sp.ms;
    s.spawn_frames += sp.frames as usize;
}

/// Hide a cell that has gone and queue it for despawning in slices ([`despawn_dying`]). It
/// is no `RenderCell` from now on, so nvf-play no longer draws into it.
fn retire(commands: &mut Commands, dying: &mut Vec<Entity>, e: Entity) {
    commands.entity(e).insert(Visibility::Hidden).remove::<RenderCell>();
    dying.push(e);
}

/// Despawn up to [`DESPAWN_PER_FRAME`] children of retired cells, and the cells left
/// empty.
pub(crate) fn despawn_dying(commands: &mut Commands, dying: &mut Vec<Entity>, children: &Query<&Children>) {
    despawn_dying_up_to(commands, dying, children, DESPAWN_PER_FRAME);
}

/// [`despawn_dying`] with `per_frame` children at most (the loaded cells' count follows
/// the frame rate, stream_pace.rs).
fn despawn_dying_up_to(commands: &mut Commands, dying: &mut Vec<Entity>, children: &Query<&Children>, per_frame: usize) {
    let mut left = per_frame;
    dying.retain(|&cell| {
        if left == 0 {
            return true;
        }
        let kids = children.get(cell).map(|c| &c[..]).unwrap_or(&[]);
        let n = kids.len().min(left);
        for &k in &kids[..n] {
            commands.entity(k).try_despawn();
        }
        left -= n;
        if n == kids.len() {
            commands.entity(cell).try_despawn();
            return false;
        }
        true
    });
}

/// Despawn retired cells at once (behind a loading screen).
fn despawn_all_dying(commands: &mut Commands, dying: &mut Vec<Entity>) {
    for e in dying.drain(..) {
        commands.entity(e).try_despawn();
    }
}

/// What is read ahead for one exterior cell on a worker thread: the models its
/// references draw, and its landscape.
pub struct CellAhead {
    /// (model path, alternate textures) of the references drawn as static models, with
    /// their cache keys made once on the read pool ([`ahead_keys`]): a cell waiting for its
    /// models asks for them every frame ([`cell_ready`]). The list is fixed when the
    /// listing is made, so the keys never go stale [design].
    models: Vec<ReadyKey>,
    terrain: Option<TerrainPrep>,
    /// Its models were found all prepared.
    ready: bool,
    /// Its landscape and water textures being decoded on the read pool
    /// ([`warm_cell_textures`]), with the ticket to move them up ([`cell_ready`]); `None`
    /// once done or with none to decode.
    warm: Option<(Task<()>, ReadTicket)>,
}

/// The read-ahead of the cells around the loaded ones (docs/design/streaming-hitches.md).
#[derive(Default)]
pub struct ReadAhead {
    /// The worldspace the cells are of.
    world: u32,
    /// The cells being listed on the read pool, each with the ticket to move its listing up
    /// ([`cell_ready`]).
    listing: HashMap<(i32, i32), (Task<CellAhead>, ReadTicket)>,
    listed: HashMap<(i32, i32), CellAhead>,
    /// When each cell wanted for drawing was first found not ready (seconds).
    waiting: HashMap<(i32, i32), f64>,
    /// The start's cells read ahead on the read pool ([`start_pool_prep`]).
    start: StartPrep,
    /// The last travel's cells, waiting for the read pool behind its screen
    /// ([`travel_pool_cells`]); made anew by each travel.
    travel: StartPrep,
    interior: Option<InteriorAhead>,
    /// Shared by reference spawning and waiting actor admission in one interior frame.
    interior_deadline: Option<std::time::Instant>,
}

/// [design] Main-thread target for one slice of a covered interior's spawn.
const INTERIOR_LOAD_SLICE: std::time::Duration = std::time::Duration::from_millis(33);

struct InteriorAhead {
    started: std::time::Instant,
    listing: Option<Task<Vec<ReadyKey>>>,
    pending: Vec<ReadyKey>,
    reserved: Vec<std::sync::Arc<PreparedModel>>,
}

/// How the start's cells came in ([`start_pool_prep`]), for the line logged when they are
/// all drawn.
#[derive(Default)]
struct StartPrep {
    /// Cells read ahead under the picture hold ([`read_ahead_under_hold`]).
    held: usize,
    /// When the start's cells were first asked for, after the hold (real time).
    since: Option<std::time::Instant>,
    /// Cells drawn with every model prepared, and drawn before (the rest prepared on the
    /// main thread).
    ready: usize,
    forced: usize,
    /// The real seconds from `since` to the last cell drawn.
    waited: f64,
    /// The line has been logged.
    logged: bool,
    /// The read pool's work finished when it was last seen to change ([`pool_progress`]),
    /// and when that was.
    progress: Option<(u64, std::time::Instant)>,
}

impl StartPrep {
    /// The real seconds the start's cells have waited for the read pool by `now`.
    fn waited(&mut self, now: std::time::Instant) -> f64 {
        now.saturating_duration_since(*self.since.get_or_insert(now)).as_secs_f64()
    }

    /// How long the cells have waited for the read pool by `now`, in all and since it last
    /// finished work (`done`: [`pool_progress`] now); `by_progress`: [`stream_pool_wait`].
    fn pool_wait(&mut self, now: std::time::Instant, done: u64, by_progress: bool) -> PoolWait {
        let total = self.waited(now);
        let at = match self.progress {
            Some((d, at)) if d == done => at,
            _ => {
                self.progress = Some((done, now));
                now
            }
        };
        PoolWait { total, idle: now.saturating_duration_since(at).as_secs_f64(), by_progress }
    }

    /// One of the start's cells is drawn, its models all `ready` or not.
    fn drawn(&mut self, ready: bool) {
        if ready {
            self.ready += 1;
        } else {
            self.forced += 1;
        }
        if let Some(since) = self.since {
            self.waited = since.elapsed().as_secs_f64();
        }
    }

    /// The line logged once the start's cells are all drawn, the first time only.
    fn settled_line(&mut self) -> Option<String> {
        if self.logged || self.since.is_none() {
            return None;
        }
        self.logged = true;
        Some(format!(
            "world: the start's cells drawn: {} with their models prepared on the read pool, {} before (the rest prepared on the main thread); {} cells read ahead under the picture hold, {:.2} s from the first cell to the last",
            self.ready, self.forced, self.held, self.waited
        ))
    }

    /// [design] The line logged once a travel's cells are all drawn, once a travel.
    fn travel_line(&mut self) -> Option<String> {
        if self.logged || self.since.is_none() {
            return None;
        }
        self.logged = true;
        Some(format!(
            "world: the travel's cells drawn: {} with their models and textures prepared on the read pool, {} before (the rest prepared on the main thread), {:.2} s from the first cell to the last",
            self.ready, self.forced, self.waited
        ))
    }
}

impl ReadAhead {
    fn switch_world(&mut self, world: u32) {
        if self.world != world {
            *self = Self { world, ..default() };
        }
    }

    /// The count of the start's cells (`start`) or the last travel's.
    fn screen(&mut self, start: bool) -> &mut StartPrep {
        if start { &mut self.start } else { &mut self.travel }
    }

    /// A travel has gone out: its cells are counted anew ([`travel_pool_cells`]).
    fn travelled(&mut self) {
        self.travel = StartPrep::default();
    }

    /// Cells still being read on worker threads.
    pub(crate) fn busy(&self) -> bool {
        !self.listing.is_empty()
    }

    /// The landscape read ahead for cell `c`, taken (the cell's reading is done with).
    pub(crate) fn take_terrain(&mut self, c: (i32, i32)) -> Option<TerrainPrep> {
        self.waiting.remove(&c);
        self.listed.remove(&c).and_then(|a| a.terrain)
    }
}

/// Which references' models a cell's read-ahead prepares: the load order, the placement
/// and its base (enabled, not an imposter or primitive, [`cell_plan`]).
pub(crate) type ModelFilter = fn(&LoadOrder, &Placement, &BaseObject) -> bool;

/// The models the loaded cells draw as static models ([`spawn_model`]).
fn loaded_models(_: &LoadOrder, _: &Placement, base: &BaseObject) -> bool {
    DRAWN.contains(&&base.sig) && !base.is_speedtree()
}

fn interior_settled(cell: Option<Entity>, mut waiting_cells: impl Iterator<Item = Entity>) -> bool {
    cell.is_some_and(|loaded| !waiting_cells.any(|cell| cell == loaded))
}

/// Prepare the interior's models on the same workers as exterior read-ahead.
fn interior_ready(world: &WorldData, ahead: &mut ReadAhead, id: u32, hide: &[String], models: &mut ModelCtx) -> bool {
    let Some(cell) = world.index.cells.get(&id) else { return true };
    let ahead = ahead.interior.get_or_insert_with(|| {
        let (lo, schema, index, hide, refs) = (world.lo, world.schema, world.index, hide.to_vec(), cell.refs.clone());
        InteriorAhead {
            started: std::time::Instant::now(),
            listing: Some(nvf_assets::read_pool::spawn_at(ReadPriority::NOW, async move {
                ahead_keys(cell_plan(lo, schema, index, &refs, &hide, None, loaded_models).0)
            }).0),
            pending: Vec::new(),
            reserved: Vec::new(),
        }
    });
    // Use the exterior's existing fallback if the read pool cannot prepare a model in time.
    if ahead.started.elapsed().as_secs_f64() >= MAX_WAIT_SECS {
        return true;
    }
    if let Some(task) = &mut ahead.listing {
        let Some(paths) = check_ready(task) else { return false };
        ahead.listing = None;
        ahead.pending = paths;
    }
    models.reserve_models(&mut ahead.pending, &mut ahead.reserved)
}

/// Start reading ahead the cells within `ring` steps of `centre` that are not drawn or
/// read yet; take in the readings done and send their models to be prepared; forget
/// cells far beyond the ring, giving up what they still wait for. `near`: the loaded
/// radius, the cells read in the near class ([`cell_priority`]).
fn read_ahead(world: &WorldData, streamer: &mut Streamer, centre: (i32, i32), (near, ring): (i32, i32), tile: f32, models: &mut ModelCtx) {
    let Streamer { ahead, loaded, spawning, hide, model_overrides, .. } = streamer;
    let area = AheadArea { centre, inner: 0, ring, near, give_up: true, start: true, deadline: None };
    read_ahead_cells_with(world, ahead, area, |c| loaded.contains_key(c) || spawning.contains_key(c), hide, Some(model_overrides), loaded_models, tile, models);
}

/// [design, #5771] [`read_ahead`] for interior `id`, whose one cell a staged place spawns
/// over frames: its references' models and water textures listed on the read pool under
/// [`INTERIOR_KEY`], then asked of the worker threads; whether they are all prepared
/// ([`cell_ready`]). A cell missing from the index has nothing to read.
pub(crate) fn read_ahead_interior(world: &WorldData, ahead: &mut ReadAhead, id: u32, hide: &[String], models: &mut ModelCtx) -> bool {
    if !ahead.listing.contains_key(&INTERIOR_KEY) && !ahead.listed.contains_key(&INTERIOR_KEY) {
        let Some(cell) = world.index.cells.get(&id) else { return true };
        let refs = cell.refs.clone();
        let (lo, schema, index, hide) = (world.lo, world.schema, world.index, hide.to_vec());
        let cell_water = cell.has_water().then_some(cell.water_type).flatten();
        let warmer = models.texture_warmer();
        // The place being entered: needed now.
        let listing = nvf_assets::read_pool::spawn_at(ReadPriority::NOW, async move {
            let (models, mut waters) = cell_plan(lo, schema, index, &refs, &hide, None, loaded_models);
            if let Some(w) = cell_water.filter(|w| !waters.contains(w)) {
                waters.push(w);
            }
            let warm = warm_cell_textures(warmer, lo, schema, None, waters, ReadPriority::NOW);
            POOL_CELL_WORK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            CellAhead { models: ahead_keys(models), terrain: None, ready: false, warm }
        });
        ahead.listing.insert(INTERIOR_KEY, listing);
    }
    if let Some(a) = ahead.listing.get_mut(&INTERIOR_KEY).and_then(|(task, _)| check_ready(task)) {
        ahead.listing.remove(&INTERIOR_KEY);
        ahead.listed.insert(INTERIOR_KEY, a);
    }
    cell_ready(world, ahead, INTERIOR_KEY, models, ReadPriority::NOW)
}

/// The cells a read-ahead covers: those `inner` to `ring` steps from `centre`; `near`: those
/// within it are read in the near class, the rest beyond the centre's cell in the far one
/// ([`cell_priority`]); `give_up`: what the cells it forgets still wait for on the read pool
/// is given up (`ModelCache::give_up_keyed`);
/// `start`: new readings may begin (otherwise only finished ones are taken in);
/// `deadline`: no new reading begins and no finished one is looked at past it (the rest
/// wait for a later frame).
#[derive(Clone, Copy, Debug)]
pub(crate) struct AheadArea {
    pub centre: (i32, i32),
    pub inner: i32,
    pub ring: i32,
    pub near: i32,
    pub give_up: bool,
    pub start: bool,
    pub deadline: Option<std::time::Instant>,
}

/// [design] How soon the read pool is to read for cell `c` (`nvf_assets::read_pool`): the
/// cell around `centre` (the player's) now, the cells within `near` steps near, the rest
/// far; within a class nearer first, in the order the read-ahead lists them
/// ([`read_ahead_order`]).
pub(crate) fn cell_priority(c: (i32, i32), centre: (i32, i32), near: i32) -> ReadPriority {
    let (dx, dy) = (c.0.abs_diff(centre.0), c.1.abs_diff(centre.1));
    let steps = dx.max(dy);
    let class = if steps == 0 {
        ReadClass::Now
    } else if steps <= near.max(0) as u32 {
        ReadClass::Near
    } else {
        ReadClass::Far
    };
    ReadPriority::new(class, steps.saturating_mul(1000).saturating_add(dx.saturating_add(dy)))
}

/// Grid coordinates within `inner..=ring` Chebyshev steps of `centre`, ordered nearest
/// first (Chebyshev ring then Manhattan distance, matching `stream`'s admission order) so
/// arrival and inner cells are listed and their models queued ahead of outer rings.
fn read_ahead_order(centre: (i32, i32), inner: i32, ring: i32) -> Vec<(i32, i32)> {
    let steps = |c: &(i32, i32)| (c.0 - centre.0).abs().max((c.1 - centre.1).abs());
    let mut cells: Vec<(i32, i32)> = (-ring..=ring)
        .flat_map(|dx| (-ring..=ring).map(move |dy| (centre.0 + dx, centre.1 + dy)))
        .filter(|c| steps(c) >= inner)
        .collect();
    cells.sort_by_key(|c| steps(c) * 1000 + (c.0 - centre.0).abs() + (c.1 - centre.1).abs());
    cells
}

/// [`read_ahead`] over any [`ReadAhead`]: start reading the cells of `area` that `skip`
/// does not leave out and that are not read or being read, their references' models as
/// `filter` chooses them; take in the readings done and send their models to be
/// prepared; forget cells far beyond the ring.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_ahead_cells(world: &WorldData, ahead: &mut ReadAhead, area: AheadArea, skip: impl Fn(&(i32, i32)) -> bool, hide: &[String], filter: ModelFilter, tile: f32, models: &mut ModelCtx) {
    read_ahead_cells_with(world, ahead, area, skip, hide, None, filter, tile, models);
}

#[allow(clippy::too_many_arguments)]
fn read_ahead_cells_with(
    world: &WorldData,
    ahead: &mut ReadAhead,
    area: AheadArea,
    skip: impl Fn(&(i32, i32)) -> bool,
    hide: &[String],
    overrides: Option<&HashMap<u32, String>>,
    filter: ModelFilter,
    tile: f32,
    models: &mut ModelCtx,
) {
    let AheadArea { centre, inner, ring, near, give_up, start, deadline } = area;
    let late = || deadline.is_some_and(|d| std::time::Instant::now() >= d);
    if ahead.world != world.world && give_up {
        // Another worldspace: no cell read for the last one is wanted any more.
        models.cache.give_up_keyed(ahead.listed.values().flat_map(|a| &a.models), std::iter::empty::<&ReadyKey>());
    }
    ahead.switch_world(world.world);
    let steps = |c: &(i32, i32)| (c.0 - centre.0).abs().max((c.1 - centre.1).abs());
    // A listing dropped before it began never runs (its task's drop gives it up on the read
    // pool, `nvf_assets::read_pool::spawn_at`).
    ahead.listing.retain(|c, _| steps(c) <= ring + 1);
    // [design] #3082: what a cell left behind was read ahead for (its landscape, the
    // smoothed surface and every quadrant's meshes, all CPU data, no asset handles) is
    // freed on a worker thread. A crossing leaves a row of the outer ring's cells, mostly
    // never loaded; freeing them here took 9-16 ms of the frame [observed 2026-11-19,
    // `profile hitch` spans, stress tour Goodsprings-Primm at --step 2048].
    let far: Vec<(i32, i32)> = ahead.listed.keys().filter(|c| steps(c) > ring + 1).copied().collect();
    let left: Vec<CellAhead> = far.iter().filter_map(|c| ahead.listed.remove(c)).collect();
    if !left.is_empty() {
        // [design] The models the cells left behind asked for and that are still waiting
        // for a read-pool thread are given up, unless a cell still read ahead wants them:
        // a far cell's work no longer runs ahead of the cells the player walks into. Their
        // texture decodes go with them (their tasks are dropped with the cells).
        if give_up {
            models.cache.give_up_keyed(left.iter().flat_map(|a| &a.models), ahead.listed.values().flat_map(|a| &a.models));
        }
        nvf_assets::read_pool::read_pool().spawn(async move { drop(left) }).detach();
    }
    ahead.waiting.retain(|c, _| steps(c) <= ring);
    // Made for the first cell begun here, shared by the rest (`warm_cell_textures`).
    let mut warmer: Option<nvf_assets::TextureWarmer> = None;
    // [design] The model overrides copied once for the listings begun here, and only when
    // one begins: most frames begin none, and copying the map each frame was wasted.
    let mut shared_overrides: Option<Option<std::sync::Arc<HashMap<u32, String>>>> = None;
    if start {
        for c in read_ahead_order(centre, inner, ring) {
            if skip(&c) || ahead.listing.contains_key(&c) || ahead.listed.contains_key(&c) || late() {
                continue;
            }
            let Some(cell) = world.grid_cell(c) else { continue };
            let mut refs = cell.refs.clone();
            refs.extend(world.persistent_by_grid.get(&c).into_iter().flatten());
            let land = cell.land;
            let around = world.land_ids(c);
            let (spec, draw) = (nvf_play::smooth_terrain::spec(), crate::terrain_lod::first_draw());
            let (lo, schema, index, hide) = (world.lo, world.schema, world.index, hide.to_vec());
            // The water type its surface is drawn with (`spawn_water`), before any remap.
            let cell_water = cell.has_water().then(|| cell.water_type.or(world.index.worldspaces.get(&world.world).and_then(|w| w.water))).flatten();
            let warmer = warmer.get_or_insert_with(|| models.texture_warmer()).clone();
            let cell_overrides = shared_overrides.get_or_insert_with(|| overrides.filter(|m| !m.is_empty()).map(|m| std::sync::Arc::new(m.clone()))).clone();
            let priority = cell_priority(c, centre, near);
            // Its ticket kept with it: a cell the streamer comes to wait on moves its listing up
            // (`cell_ready`).
            let listing = nvf_assets::read_pool::spawn_at(priority, async move {
                let (models, mut waters) = cell_plan(lo, schema, index, &refs, &hide, cell_overrides.as_deref(), filter);
                if let Some(w) = cell_water.filter(|w| !waters.contains(w)) {
                    waters.push(w);
                }
                let terrain = land.and_then(|l| prepare_terrain(lo, schema, l, c, tile, around, spec, draw));
                let warm = warm_cell_textures(warmer, lo, schema, terrain.as_ref(), waters, priority);
                POOL_CELL_WORK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                CellAhead { models: ahead_keys(models), terrain, ready: false, warm }
            });
            ahead.listing.insert(c, listing);
        }
    }
    let mut done = Vec::new();
    ahead.listing.retain(|c, (task, _)| match (!late()).then(|| check_ready(task)).flatten() {
        Some(a) => {
            done.push((*c, a));
            false
        }
        None => true,
    });
    done.sort_by_key(|(c, _)| steps(c) * 1000 + (c.0 - centre.0).abs() + (c.1 - centre.1).abs());
    for (c, mut a) in done {
        // Past the deadline its models are asked for when the cell is (`cell_ready`).
        if !late() {
            a.ready = models.models_ready_keyed_at(&a.models, cell_priority(c, centre, near));
        }
        ahead.listed.insert(c, a);
    }
}

/// The cache keys of a cell's models ([`cell_plan`]), in their order, made on the read pool
/// with the listing so the frames the cell waits ask with them instead of building them
/// anew ([`cell_ready`]).
fn ahead_keys(models: Vec<(String, Vec<AltTexture>)>) -> Vec<ReadyKey> {
    models.into_iter().map(|(path, swaps)| ReadyKey::new(&path, swaps)).collect()
}

/// Whether the cell `c`'s models are all prepared and its landscape and water textures
/// decoded ([`warm_cell_textures`]), so it can be drawn without reading a model or texture
/// file on this thread. A grid square without a cell has nothing to read. `priority`: how
/// soon the cell is needed; its listing, texture warm and models still waiting on the read
/// pool move up to it, so a cell read ahead as far that the streamer now waits on does not
/// wait behind nearer cells' work for its listing or textures [design].
pub(crate) fn cell_ready(world: &WorldData, ahead: &mut ReadAhead, c: (i32, i32), models: &mut ModelCtx, priority: ReadPriority) -> bool {
    match ahead.listed.get_mut(&c) {
        Some(a) => {
            if let Some((task, ticket)) = a.warm.as_mut() {
                if check_ready(task).is_some() {
                    a.warm = None;
                } else {
                    ticket.raise(priority);
                }
            }
            // Asked again: a model read ahead long ago may have been released since.
            a.ready = models.models_ready_keyed_at(&a.models, priority);
            a.ready && a.warm.is_none()
        }
        None => match ahead.listing.get(&c) {
            Some((_, ticket)) => {
                ticket.raise(priority);
                false
            }
            None => world.grid_cell(c).is_none(),
        },
    }
}

/// [design] Decode on the read pool the textures a cell draws outside its models: its
/// landscape's layers (`TerrainPrep::textures`: diffuse in colour, normal, and terrain height
/// maps when Authored materials are on) and its cell/placed water noise textures (linear, as
/// `water::water_material` loads them), into the list the main thread's loads take from
/// (`nvf_assets::TextureWarmer`). The cell waits for it ([`cell_ready`]); a texture still
/// missing then (e.g. a water type remapped since) is loaded on the main thread as before.
/// `None` with nothing to decode. Runs on the read pool, from the cell's listing, and takes
/// its turn there with the listing's `priority`; its task and ticket (moved up by
/// [`cell_ready`]).
fn warm_cell_textures(
    warmer: nvf_assets::TextureWarmer,
    lo: &'static LoadOrder<'static>,
    schema: &'static EsmSchema,
    terrain: Option<&TerrainPrep>,
    waters: Vec<u32>,
    priority: ReadPriority,
) -> Option<(Task<()>, ReadTicket)> {
    let land = terrain.map(|t| t.textures(lo, schema)).unwrap_or_default();
    if land.is_empty() && waters.is_empty() {
        return None;
    }
    Some(nvf_assets::read_pool::spawn_at(priority, async move {
        for (diffuse, normal) in &land {
            warmer.colour(diffuse);
            if let Some(n) = normal.as_deref() {
                warmer.normal(n);
            }
            warmer.terrain_heights(diffuse);
        }
        for wid in waters {
            if let Some(noise) = fnv_world::sky::water(lo, schema, wid).and_then(|w| w.noise_texture) {
                warmer.linear(&noise);
            }
        }
        POOL_CELL_WORK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }))
}

/// The distinct models (path, alternate textures) and placed-water (`PWAT`) water types the
/// references `refs` draw as `filter` chooses them: what a cell's read-ahead prepares.
/// Respects destroyed-reference `overrides` so replacement models are prepared instead of
/// unused base models. Runs on a worker thread.
fn cell_plan(
    lo: &LoadOrder,
    schema: &EsmSchema,
    index: &WorldIndex,
    refs: &[u32],
    hide: &[String],
    overrides: Option<&HashMap<u32, String>>,
    filter: ModelFilter,
) -> (Vec<(String, Vec<AltTexture>)>, Vec<u32>) {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut waters = Vec::new();
    for &r in refs {
        let Some(p) = index.placement(lo, schema, r) else { continue };
        if !drawn_with_cell(&p) || !enabled(lo, schema, &p, 0) {
            continue;
        }
        let Some(base) = p.base.and_then(|b| base_object(lo, schema, b)) else { continue };
        if !filter(lo, &p, &base) {
            continue;
        }
        if &base.sig == b"PWAT" {
            if let Some(wid) = fnv_world::sky::placeable_water_type(lo, schema, base.form_id) {
                if !waters.contains(&wid) {
                    waters.push(wid);
                }
            }
        }
        let base = match overrides.and_then(|m| m.get(&r)) {
            Some(m) => base_object_with_model(base, m),
            None => base,
        };
        if base.worn_only {
            continue;
        }
        let Some(path) = base.world_model_path() else { continue };
        if is_drawn_marker(base.form_id, &path) || hide.iter().any(|h| path.contains(h.as_str())) {
            continue;
        }
        if seen.insert((path.clone(), base.world_alt_textures.clone())) {
            out.push((path, base.world_alt_textures));
        }
    }
    (out, waters)
}

/// Main-thread time a frame spends putting models prepared on worker threads into the
/// asset stores, once the start square is in [engineering choice].
const TAKE_IN_BUDGET: std::time::Duration = std::time::Duration::from_micros(1250);

/// Bytes of meshes and textures sent to the GPU a frame while playing (Bevy's
/// `RenderAssetBytesPerFrame`; behind a loading screen, no limit on desktop) [engineering
/// choice: a cell's new textures and meshes reach the GPU over a few frames instead of
/// one; Bevy sends whole assets and stops after the first one over the limit].
const UPLOAD_BYTES_PER_FRAME: usize = 24 << 20;

/// Android GPU upload byte budget per frame behind loading screens (#7981): prevents a
/// single-frame exterior mesh/texture upload burst from exhausting unified RAM or stalling
/// mobile GPU submission. Desktop stays unbounded while covered.
pub(crate) const ANDROID_COVERED_UPLOAD_BYTES_PER_FRAME: usize = 8 << 20;

/// Maximum per-frame `LateMeshes` respecialization marks on Android (#7981): spreads
/// thousands of late-mesh retry marks across frames without dropping any entity.
pub(crate) const ANDROID_LATE_MESH_MARKS_PER_FRAME: usize = 128;

fn upload_bytes_limit(free: bool, is_android: bool, playing_limit: usize) -> Option<usize> {
    if !free {
        Some(playing_limit)
    } else if is_android {
        Some(ANDROID_COVERED_UPLOAD_BYTES_PER_FRAME)
    } else {
        None
    }
}

fn late_mesh_mark_budget(is_android: bool) -> Option<usize> {
    is_android.then_some(ANDROID_LATE_MESH_MARKS_PER_FRAME)
}

/// The upload limit while playing: [`UPLOAD_BYTES_PER_FRAME`], or the test aid
/// `NVF_PLAY_TEST_UPLOAD_BYTES=<bytes>` (a small limit makes every model wait for its
/// meshes as large mod textures do, [`respecialize_late_meshes`]).
fn upload_bytes_per_frame() -> usize {
    static BYTES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| match std::env::var("NVF_PLAY_TEST_UPLOAD_BYTES").map(|v| v.trim().parse::<usize>()) {
        Ok(Ok(n)) => {
            info!("test aid NVF_PLAY_TEST_UPLOAD_BYTES: {n} bytes sent to the GPU a frame while playing");
            n
        }
        Ok(Err(e)) => {
            warn!("NVF_PLAY_TEST_UPLOAD_BYTES: {e}");
            UPLOAD_BYTES_PER_FRAME
        }
        Err(_) => UPLOAD_BYTES_PER_FRAME,
    })
}

/// Take in what worker threads prepared for the cells read ahead
/// (`ModelCtx::take_fetched`), and set the GPU upload limit: both without limit behind a
/// loading screen and before the start square is in.
pub fn take_cell_work(
    mut models: ModelCtx,
    time: Res<Time<Real>>,
    streamer: Res<Streamer>,
    loading: Option<Res<nvf_play::loading::Loading>>,
    bytes: Option<ResMut<bevy::render::render_asset::RenderAssetBytesPerFrame>>,
    pace: Res<crate::stream_pace::StreamPace>,
) {
    let unseen = loading.is_some_and(|l| l.unseen_frames());
    let free = !streamer.settled || unseen;
    let started = std::time::Instant::now();
    let budget = if streamer.interior.is_some() && !streamer.settled {
        Some(INTERIOR_LOAD_SLICE / 4)
    } else if !free {
        Some(pace.time(TAKE_IN_BUDGET))
    } else if stream_pool_wait() && unseen {
        // Behind a loading screen: bound per-frame asset insertions so draining a large
        // read-pool burst never freezes a frame [design].
        Some(COVERED_LOAD_SLICE / 4)
    } else {
        None
    };
    models.take_fetched(time.elapsed_secs_f64(), budget);
    if !free {
        pace.spent(started.elapsed());
    }
    let limit = upload_bytes_limit(free, cfg!(target_os = "android"), upload_bytes_per_frame());
    if let Some(mut b) = bytes.filter(|b| b.max_bytes != limit) {
        b.max_bytes = limit;
    }
}

/// Frames after an entity is given its mesh under the upload limit at which its `Mesh3d`
/// is marked changed again ([`respecialize_late_meshes`]): about 2 s at 60 frames a
/// second [engineering choice: the limit holds back at most a few frames' worth of
/// assets, and each mark costs the entity one more pipeline lookup].
const LATE_MESH_FRAMES: [u32; 7] = [2, 4, 8, 16, 32, 64, 128];

#[derive(Clone, Copy)]
struct LateMeshEntry {
    entity: Entity,
    at: u32,
    next_step: u8,
}

/// Entities given a mesh while the upload limit was on, with the frame they got it.
#[derive(Resource, Default)]
pub struct LateMeshes {
    frame: u32,
    waiting: Vec<LateMeshEntry>,
    /// Marks made, for the exit summary.
    marked: u64,
    peak_waiting: usize,
    peak_marked_in_frame: u64,
    deferred_frames: u64,
    /// The upload limit was on at this frame's start ([`respecialize_late_meshes`]).
    limited: bool,
    /// Entities given a new mesh in place of their own ([`Self::replaced`]) and watched.
    replaced: u64,
}

impl LateMeshes {
    pub(crate) fn waiting_len(&self) -> usize {
        self.waiting.len()
    }

    pub(crate) fn total_marked(&self) -> u64 {
        self.marked
    }

    pub(crate) fn peak_waiting(&self) -> usize {
        self.peak_waiting
    }

    pub(crate) fn peak_marked_in_frame(&self) -> u64 {
        self.peak_marked_in_frame
    }

    pub(crate) fn deferred_frames(&self) -> u64 {
        self.deferred_frames
    }

    /// Entity `e` had its `Mesh3d` replaced by a mesh just added (its own entity, not a new
    /// one: `Added<Mesh3d>` does not see it): while the upload limit is on, it is marked
    /// changed again over the next frames as a new entity is. Bevy chose its pipeline again
    /// for the new mesh and skipped it for good if that mesh was not on the GPU yet, so it
    /// was not drawn at all until something else changed its mesh or material (#8177: the
    /// shapes of a body cut apart at death, redrawn while the gore's models and textures
    /// took the frame's upload, vanished with the whole corpse). Whether it is watched.
    pub fn replaced(&mut self, e: Entity) -> bool {
        if !self.limited {
            return false;
        }
        if !self.waiting.iter().any(|w| w.entity == e && w.at == self.frame) {
            self.waiting.push(LateMeshEntry { entity: e, at: self.frame, next_step: 0 });
            self.replaced += 1;
        }
        true
    }
}

/// Maximum wall-clock time `AndroidLoadDrain` waits after `streamer.settled` before
/// force-latching even if work keeps trickling in (#7981).
const ANDROID_DRAIN_MAX_SECS: f32 = 8.0;
/// Maximum wall-clock time without forward progress in `(pending_uploads, prewarm_pending,
/// models_in_flight)` or `PrewarmPending::visited` before force-latching (#7981, #8433).
const ANDROID_DRAIN_STALL_SECS: f32 = 3.0;
/// Completed render frames observed after `streamer.settled && models_in_flight == 0`
/// before trusting `PipelineGate::pending_uploads() == 0` [design, #8433]: with pipelined
/// rendering, the render thread may still be finishing frame `M - 1` when main-world frame
/// `M` inserts the last assets, so 2 completed render frames guarantee frame `M`'s
/// `ExtractSchedule` and `PrepareAssets` have both run and published any deferred uploads.
const ANDROID_DRAIN_OBSERVE_RENDER_FRAMES: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AndroidDrainCap {
    TotalTimeout,
    StalledNoProgress,
}

/// Latched once Android's loading drain (`streamer.settled`, active model read-pool work,
/// `pipeline_prewarm`, and deferred GPU uploads in `PrepareNextFrameAssets`) completes while
/// a loading screen is up (`loading.starting() || loading.travelling()`)—or hits a bounded
/// progress-aware fallback cap—and reset whenever no loading screen is up or
/// `!streamer.settled` [design, #7981, #8433].
///
/// Intentionally does not wait for `LateMeshes::waiting` to empty: under Android's covered
/// `8 MiB/frame` upload cap, every `Added<Mesh3d>` enters `LateMeshes` and stays queued
/// across all 7 `LATE_MESH_FRAMES` retries (up to 128 frames, ~6–8 s at loading cadence).
/// Waiting on that 128-frame retry tail forced every exterior start and travel into
/// `TotalTimeout` (#8433); `LateMeshes` only re-marks `Mesh3d` for Bevy respecialization and
/// continues safely in the background at `<= ANDROID_LATE_MESH_MARKS_PER_FRAME` per frame
/// after the loading screen drops.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub(crate) struct AndroidLoadDrain {
    pub(crate) drained: bool,
    elapsed_secs: f32,
    stalled_secs: f32,
    settle_render_frame: Option<u32>,
    last_pending: Option<(u32, bool, usize)>,
    last_prewarm_visited: u64,
    last_render_frames: Option<u32>,
}

impl AndroidLoadDrain {
    /// Advance the post-settle drain state by `dt` real seconds while a loading screen is up
    /// (`screen_up`). Returns `Some(cap)` on the frame a bounded fallback force-latches
    /// `drained = true`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step(
        &mut self,
        screen_up: bool,
        settled: bool,
        dt: f32,
        render_frames: u32,
        pending_uploads: u32,
        prewarm_pending: bool,
        prewarm_visited: u64,
        models_in_flight: usize,
    ) -> Option<AndroidDrainCap> {
        if !screen_up || !settled {
            *self = Self::default();
            return None;
        }
        if self.drained {
            return None;
        }
        if models_in_flight > 0 {
            self.settle_render_frame = None;
        } else if self.settle_render_frame.is_none() {
            self.settle_render_frame = Some(render_frames);
        }
        let uploads_observed = self
            .settle_render_frame
            .is_some_and(|start| render_frames.wrapping_sub(start) >= ANDROID_DRAIN_OBSERVE_RENDER_FRAMES);
        if uploads_observed && pending_uploads == 0 && !prewarm_pending && models_in_flight == 0 {
            self.drained = true;
            return None;
        }
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let waiting_for_observe_only =
            !uploads_observed && pending_uploads == 0 && !prewarm_pending && models_in_flight == 0;
        let render_advanced = self.last_render_frames.is_some_and(|prev| render_frames != prev);
        let progressed = match self.last_pending {
            None => true,
            Some((prev_uploads, prev_prewarm, prev_models)) => {
                pending_uploads < prev_uploads
                    || (!prewarm_pending && prev_prewarm)
                    || (prewarm_pending && prewarm_visited > self.last_prewarm_visited)
                    || models_in_flight < prev_models
                    || (waiting_for_observe_only && render_advanced)
            }
        };
        self.last_pending = Some((pending_uploads, prewarm_pending, models_in_flight));
        self.last_prewarm_visited = prewarm_visited;
        self.last_render_frames = Some(render_frames);
        self.elapsed_secs += dt;
        if progressed {
            self.stalled_secs = 0.0;
        } else {
            self.stalled_secs += dt;
        }
        if self.elapsed_secs >= ANDROID_DRAIN_MAX_SECS {
            self.drained = true;
            return Some(AndroidDrainCap::TotalTimeout);
        }
        if self.stalled_secs >= ANDROID_DRAIN_STALL_SECS {
            self.drained = true;
            return Some(AndroidDrainCap::StalledNoProgress);
        }
        None
    }
}

fn loading_render_busy(settled: bool, is_android: bool, screen_up: bool, drained: bool) -> bool {
    !settled || (is_android && screen_up && !drained)
}

/// Mark the meshes of new entities changed again over the next frames while the upload
/// limit is on. Bevy 0.19 never draws an entity whose mesh was not on the GPU yet when it
/// first chose the entity's pipeline [design: bevy_pbr 0.19.1 `specialize_material_meshes`
/// skips such an entity without putting it in its pending queue, which it does for a
/// material not ready; only a change to `Mesh3d` or `MeshMaterial3d` or their assets
/// tries it again]. Under the limit a mesh can wait behind large textures: with 4096x4096
/// mod textures (VRP 4X) the Vigor Tester's menu model lost all 275 meshes that way and
/// showed only its glows (owner report 2026-10-26). A mark makes Bevy try again.
#[allow(clippy::type_complexity)]
pub fn respecialize_late_meshes(
    late: ResMut<LateMeshes>,
    bytes: Option<Res<bevy::render::render_asset::RenderAssetBytesPerFrame>>,
    meshes: ParamSet<(Query<Entity, Added<Mesh3d>>, Query<&mut Mesh3d>)>,
) {
    respecialize_late_meshes_with_budget(late, bytes, meshes, late_mesh_mark_budget(cfg!(target_os = "android")));
}

#[allow(clippy::type_complexity)]
fn respecialize_late_meshes_with_budget(
    mut late: ResMut<LateMeshes>,
    bytes: Option<Res<bevy::render::render_asset::RenderAssetBytesPerFrame>>,
    mut meshes: ParamSet<(Query<Entity, Added<Mesh3d>>, Query<&mut Mesh3d>)>,
    budget: Option<usize>,
) {
    let late = &mut *late;
    late.frame = late.frame.wrapping_add(1);
    late.limited = bytes.is_some_and(|b| b.max_bytes.is_some());
    if late.limited {
        let frame = late.frame;
        late.waiting.extend(meshes.p0().iter().map(|entity| LateMeshEntry { entity, at: frame, next_step: 0 }));
    }
    late.peak_waiting = late.peak_waiting.max(late.waiting.len());
    let mut meshes = meshes.p1();
    let now = late.frame;
    let mut marked = 0usize;
    let mut deferred_any = false;
    late.waiting.retain_mut(|entry| {
        let Some(&due_age) = LATE_MESH_FRAMES.get(entry.next_step as usize) else {
            return false;
        };
        let age = now.wrapping_sub(entry.at);
        if age >= due_age {
            if budget.is_some_and(|cap| marked >= cap) {
                deferred_any = true;
                return true;
            }
            let Ok(mut m) = meshes.get_mut(entry.entity) else { return false };
            m.set_changed();
            marked += 1;
            entry.next_step += 1;
            return (entry.next_step as usize) < LATE_MESH_FRAMES.len();
        }
        true
    });
    let marked_u64 = marked as u64;
    late.marked += marked_u64;
    late.peak_marked_in_frame = late.peak_marked_in_frame.max(marked_u64);
    if deferred_any {
        late.deferred_frames += 1;
    }
}

/// Log what streaming did at the exit (stress runs read it).
pub fn report(mut exit: MessageReader<AppExit>, streamer: Res<Streamer>, models: Res<nvf_assets::ModelCache>, late: Res<LateMeshes>, terrain: Option<Res<crate::terrain::TerrainCache>>) {
    if exit.read().last().is_none() {
        return;
    }
    let s = &streamer.stats;
    info!(
        "streaming summary: {} cells loaded ({:.0} ms on the main thread), spread over {} frames; {} waited for their read-ahead, {} drawn before it was done; {} models cached, {} in flight; {} late-mesh marks ({} meshes replaced under the upload limit watched; peak_waiting={}, peak_per_frame={}, deferred_frames={}, remaining={})",
        s.cells_loaded, s.load_ms, s.spawn_frames, s.cells_waited, s.cells_forced, models.held(), models.in_flight(), late.total_marked(), late.replaced, late.peak_waiting(), late.peak_marked_in_frame(), late.deferred_frames(), late.waiting_len()
    );
    // How long the streaming reads waited for a read-pool thread since the last such line
    // (the cell listings, read-ahead and model reads: `read_pool::spawn_at`).
    let pool = nvf_assets::read_pool::take_stats();
    info!(
        "read pool: {} streaming reads began, waited {:.1} ms on average and {:.1} ms at worst; at most {} queued, {} now; {}; {}",
        pool.started, pool.wait_ms_mean, pool.wait_ms_worst, pool.queued_peak, pool.queued_now,
        // From a model being asked for to its being prepared, wait included.
        nvf_assets::read_pool::take_ready().summary(),
        // The jobs given up before a thread took them, and each class's jobs and waits.
        pool.class_summary()
    );
    info!("{}", nvf_assets::tangents::summary());
    // The textures whose larger levels the Texture size setting left unread on disk.
    info!("{}", nvf_assets::texture::ranged_summary());
    info!("{}", nvf_assets::tangents::actor_summary());
    // Shapes that asked to be blended and are drawn opaque (#3230).
    info!("{}", nvf_assets::nif_spawn::blend_opaque_summary());
    // Unlit shapes without a NiAlphaProperty that are blended all the same (#3443).
    info!("{}", nvf_assets::nif_spawn::vertex_alpha_blended_summary());
    // What the two readers of each model file cost (#3149).
    info!("{}", nvf_assets::load_times::summary());
    // The smoke scenario `terrain-smoothing` reads it (#2149).
    if let Some(t) = terrain {
        // Cell draws counted over the run (a cell drawn again after it unloaded counts
        // again), not the cells loaded now.
        // Under 4 x 4 near, after the recipe: its redraws (terrain_lod.rs, #2676).
        let levels = t.lod.as_ref().map_or(String::new(), |l| format!("; {}", l.summary()));
        info!("terrain summary: {} cells drawn smoothed, {} on the stored triangles ({}){levels}", t.smoothed_cells, t.stored_cells, nvf_play::smooth_terrain::spec().describe());
    }
    if s.billboards > 0 {
        info!("world: {} placed billboard nodes turn to the camera ({} references)", s.billboards, s.refs_billboards);
    }
}

/// Behind a loading screen (`nvf_play::loading`) cells are loaded one after another for
/// this long each frame instead of `Streamer::per_frame` at a time [engineering choice:
/// the window still answers, and fewer frames are drawn while the screen is up].
const LOADING_SCREEN_FRAME: std::time::Duration = std::time::Duration::from_millis(200);

/// Whether cells and actors may start loading: not yet under the start's screen until it
/// has been drawn (`nvf_play::loading::Loading::world_held`). Before its first frame the
/// screen is only asked for.
pub fn world_not_held(loading: Option<Res<nvf_play::loading::Loading>>, cover: Option<Res<nvf_play::loading::StartCover>>) -> bool {
    cover.is_none() && !loading.is_some_and(|l| l.world_held())
}

/// Whether the start's models are prepared on the read pool (docs/design/loading-screen.md
/// §1a): the cells around the camera are read ahead under the picture hold
/// ([`read_ahead_under_hold`]) and, under the start's screen, wait for that read-ahead
/// ([`wait_over`]) instead of having their models prepared on the main thread in the first
/// frame after the hold. Test aid `NVF_START_POOL_PREP=0`: as before, nothing read under
/// the hold and the start's cells drawn at once.
pub fn start_pool_prep() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("NVF_START_POOL_PREP").ok().as_deref().map(str::trim) != Some("0");
        if !on {
            info!("test aid NVF_START_POOL_PREP=0: the start's cells are read ahead after the picture hold and drawn at once, their models prepared on the main thread");
        }
        on
    })
}

/// Under the start's picture hold ([`world_not_held`], so [`stream`] does not run yet),
/// read ahead the cells around the camera as [`stream`] would in its first frame: their
/// lists, landscape and models are prepared on the read pool while the screen's picture
/// comes up, and [`take_cell_work`] takes the models in, so the cells find them ready
/// once the hold is let go [design] ([`start_pool_prep`]). Interiors prepare their one
/// cell's models through the same read pool.
pub fn read_ahead_under_hold(
    world: Res<WorldData>,
    mut streamer: ResMut<Streamer>,
    camera: Query<&GlobalTransform, crate::fly::WorldCamera>,
    mut models: ModelCtx,
    terrain: Option<Res<crate::terrain::TerrainSettings>>,
    loading: Option<Res<nvf_play::loading::Loading>>,
) {
    let held = loading.is_some_and(|l| l.starting() && l.world_held());
    if !held || !start_pool_prep() {
        return;
    }
    let streamer = &mut *streamer;
    if let Some(id) = streamer.interior {
        interior_ready(&world, &mut streamer.ahead, id, &streamer.hide, &mut models);
        return;
    }
    let (Some(terrain), Ok(cam)) = (terrain, camera.single()) else { return };
    let g = bevy_to_game(cam.translation());
    let centre = streamer.arrival.unwrap_or_else(|| cell_of(g.x, g.y));
    let ring = if streamer.settled { streamer.radius + 1 } else { streamer.radius };
    let near = streamer.radius;
    read_ahead(&world, streamer, centre, (near, ring), terrain.tile, &mut models);
    let ahead = &mut streamer.ahead;
    let cells = ahead.listing.len() + ahead.listed.len();
    if ahead.start.held == 0 && cells > 0 {
        info!("world: the start's read-ahead begins under the loading screen's picture hold: {cells} cells around ({}, {}) read on the read pool", centre.0, centre.1);
    }
    ahead.start.held = ahead.start.held.max(cells);
}

/// Whether the pipelines a loading screen waits for made progress this frame: fewer of them
/// busy than the frame before (`last`, cleared while no screen is up), which only a
/// pipeline made ready (or no longer wanted) does; newly asked ones add to the count. So the
/// screen's [`nvf_play::loading::PIPELINE_CAP_SECS`] counts from the last pipeline made: a
/// cold driver cache that compiles steadily keeps the screen up until the world is drawn,
/// and a pipeline that never comes still lets it down a cap after the last one made [design,
/// #7331: with Physical lighting and Volumetric light on a cold driver cache, a Goodsprings
/// start compiled for about 40 s and the 15 s cap took the screen down with 101 pipelines
/// left, the world's opaque ones among them, so the view showed the clear colour (the physical
/// horizon colour, pale pink at dawn and dusk) where the world was not drawn yet].
fn pipeline_progress(last: &mut Option<u32>, busy: u32, screen_up: bool) -> bool {
    if !screen_up {
        *last = None;
        return false;
    }
    last.replace(busy).is_some_and(|l| busy < l)
}

/// Tell the loading screen whether cells around the camera are still to be drawn (runs
/// after [`stream`]; `travel` has run before it, so a travel sent this frame counts), and a
/// seamless crossing's black what the place entered still waits for
/// (`nvf_play::seamless::RenderWait`: the same counts).
#[allow(clippy::too_many_arguments)]
pub fn loading_gate(
    streamer: Res<Streamer>,
    loading: ResMut<nvf_play::loading::Loading>,
    gate: Res<crate::pipeline_gate::PipelineGate>,
    wait: ResMut<nvf_play::seamless::RenderWait>,
    time: Option<Res<Time<Real>>>,
    late: Option<Res<LateMeshes>>,
    prewarm: Option<Res<crate::pipeline_prewarm::PrewarmPending>>,
    models: Option<Res<nvf_assets::ModelCache>>,
    drain: Option<ResMut<AndroidLoadDrain>>,
    fallback_drain: Local<AndroidLoadDrain>,
    last_busy: Local<Option<u32>>,
) {
    loading_gate_with(
        streamer,
        loading,
        gate,
        wait,
        time,
        late,
        prewarm,
        models,
        drain,
        fallback_drain,
        last_busy,
        cfg!(target_os = "android"),
    );
}

#[allow(clippy::too_many_arguments)]
fn loading_gate_with(
    streamer: Res<Streamer>,
    mut loading: ResMut<nvf_play::loading::Loading>,
    gate: Res<crate::pipeline_gate::PipelineGate>,
    mut wait: ResMut<nvf_play::seamless::RenderWait>,
    time: Option<Res<Time<Real>>>,
    late: Option<Res<LateMeshes>>,
    prewarm: Option<Res<crate::pipeline_prewarm::PrewarmPending>>,
    models: Option<Res<nvf_assets::ModelCache>>,
    mut drain: Option<ResMut<AndroidLoadDrain>>,
    mut fallback_drain: Local<AndroidLoadDrain>,
    mut last_busy: Local<Option<u32>>,
    is_android: bool,
) {
    let screen_up = loading.starting() || loading.travelling();
    // macOS: the render thread spreads pipeline creates over a loading screen's frames
    // (vendored bevy_render `nvf_set_loading_screen`), so the screen keeps drawing.
    if cfg!(target_os = "macos") {
        bevy::render::render_resource::nvf_set_loading_screen(screen_up);
    }
    let now = nvf_play::seamless::RenderWait { frames: gate.frames(), pipelines: gate.busy_for_travel(), cells: streamer.cells_to_draw() };
    if *wait != now {
        *wait = now;
    }
    let drain_state = match drain.as_deref_mut() {
        Some(d) => d,
        None => &mut *fallback_drain,
    };
    if is_android {
        let dt = time.as_deref().map_or(0.0, Time::delta_secs);
        let late_waiting = late.as_deref().map_or(0, LateMeshes::waiting_len);
        let render_frames = gate.frames();
        let pending_uploads = gate.pending_uploads();
        let (prewarm_pending, prewarm_visited) = prewarm.as_deref().map_or((false, 0), |p| (p.pending, p.visited));
        let models_in_flight = models.as_deref().map_or(0, nvf_assets::ModelCache::in_flight);
        let cap = drain_state.step(
            screen_up,
            streamer.settled,
            dt,
            render_frames,
            pending_uploads,
            prewarm_pending,
            prewarm_visited,
            models_in_flight,
        );
        if let Some(cap) = cap {
            warn!(
                "world: android load drain cap reached ({cap:?} after {:.2}s total, {:.2}s stalled; pending_uploads={pending_uploads}, prewarm_pending={prewarm_pending}, models_in_flight={models_in_flight}, late_meshes={late_waiting}); continuing",
                drain_state.elapsed_secs,
                drain_state.stalled_secs,
            );
        }
    }
    let busy = loading_render_busy(streamer.settled, is_android, screen_up, drain_state.drained);
    if loading.render_busy != busy {
        loading.render_busy = busy;
    }
    // Pipelines not ready: what they would draw is missing from the view, which keeps the
    // clear colour (`pipeline_gate`). Before the first render frame nothing has asked yet.
    // The start's screen waits for all of them, a travel under it included.
    let busy_now = if loading.travelling() && !loading.starting() { gate.busy_for_travel() } else { gate.busy() };
    let pipelines = gate.frames() == 0 || busy_now > 0;
    // A screen still compiling is not stuck: progress restarts its pipeline cap, on every
    // platform (#7331; macOS's render thread spreads its creates over the screen's frames).
    if pipeline_progress(&mut last_busy, busy_now, loading.active()) {
        loading.pipelines_progressed();
    }
    if loading.pipelines_busy != pipelines {
        loading.pipelines_busy = pipelines;
    }
    if loading.pipelines_waiting != busy_now {
        loading.pipelines_waiting = busy_now;
    }
    if std::mem::take(&mut loading.pipeline_cap_note) {
        gate.list_busy();
    }
    loading.release_picture_hold(gate.frames() >= nvf_play::loading::PICTURE_FRAMES && gate.screen_busy() == 0, std::time::Instant::now());
    // Actors around the player not drawn yet: a loading screen waits for them too, so
    // they are not seen appearing after it comes down (`readahead::actors_waiting`).
    let actors = crate::readahead::actors_waiting() > 0;
    if loading.actors_busy != actors {
        loading.actors_busy = actors;
    }
}

/// Turn every tree billboard about its vertical (game Z) axis so that its face (local
/// +X) points at the camera. Billboards are children of cells, which only translate, and
/// the cells of the world root, so a yaw about game Z in the billboard's own transform
/// is a yaw about the world's up axis.
pub fn face_billboards(
    camera: Query<&GlobalTransform, crate::fly::WorldCamera>,
    mut trees: Query<(&mut Transform, &GlobalTransform), With<TreeBillboard>>,
) {
    let _probe = crate::profile::ProbeScope::enter("upd::face_billboards");
    let Ok(cam) = camera.single() else { return };
    let eye = bevy_to_game(cam.translation());
    for (t, g) in &mut trees {
        let d = eye - bevy_to_game(g.translation());
        if d.x * d.x + d.y * d.y > 1e-6 {
            // Written only when it differs: a write marks the transform changed, which
            // dirties the billboard's cell for propagation and sends it over the cell's
            // children [design: bevy_transform's `mark_dirty_trees` and
            // `propagate_parent_transforms`]. An exact compare: the same eye and place give
            // the same bits, any turn differs.
            t.map_unchanged(|t| &mut t.rotation).set_if_neq(Quat::from_rotation_z(d.y.atan2(d.x)));
        }
    }
}

/// Turn every `NiBillboardNode` drawn as an entity ([`Billboard`]: placed models' glow
/// cards, whether their node hierarchy is spawned or their shapes baked, and the effect
/// models of `shot_fx`) to the camera, each frame before transforms propagate
/// (docs/spec-notes/billboard-nodes.md): about the node's own y axis for the "rotate
/// about up" modes (1, 9: about the node's y; 5, BSROTATE_ABOUT_UP: about its z, +y
/// shown), its +z straight at the camera for the others [documented: nif.xml
/// BillboardMode names; hypothesis: the axes, docs/spec-notes/billboard-nodes.md §1].
pub fn face_camera(
    camera: Query<Entity, crate::fly::WorldCamera>,
    boards: Query<(Entity, &nvf_assets::model::Billboard, &ChildOf)>,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
) {
    let _probe = crate::profile::ProbeScope::enter("upd::face_camera");
    let Ok(cam) = camera.single() else { return };
    // An entity's place in the world from this frame's transforms: the propagated ones
    // are a frame old (the camera has moved since) and missing for what was spawned
    // this frame.
    let world = |transforms: &Query<&mut Transform>, e: Entity| {
        let mut m = Affine3A::IDENTITY;
        let mut at = Some(e);
        while let Some(p) = at {
            if let Ok(t) = transforms.get(p) {
                m = t.compute_affine() * m;
            }
            at = parents.get(p).ok().map(ChildOf::parent);
        }
        m
    };
    let eye = Vec3::from(world(&transforms, cam).translation);
    for (e, b, parent) in &boards {
        let m = world(&transforms, parent.parent());
        let Ok(mut t) = transforms.get_mut(e) else { continue };
        // The way to the camera in the node's own frame as the file has it.
        let d = b.bind.inverse() * (m.inverse().transform_point3(eye) - t.translation);
        let turn = match b.mode {
            1 | 9 => Quat::from_rotation_y(d.x.atan2(d.z)),
            // About the node's z, its +y towards the camera (#2549: the torch's flame
            // stands along +z under a mode-5 node).
            5 => Quat::from_rotation_z((-d.x).atan2(d.y)),
            _ => Quat::from_rotation_arc(Vec3::Z, d.normalize_or(Vec3::Z)),
        };
        let rotation = b.bind * turn;
        if t.rotation != rotation {
            t.rotation = rotation;
        }
    }
}

/// What [`note_other_cameras`] remembers between frames.
#[derive(Default)]
pub struct OtherCameras {
    /// `StreamStats::frames` the frame before.
    last: u64,
    /// The other camera's name while one is active, once streaming has run beside it.
    open: Option<String>,
    /// Frames streaming ran while that camera was active.
    frames: u64,
}

impl OtherCameras {
    /// One frame: `frames` the streaming counter now, `other` the name of an active 3D
    /// camera beside the main view's (a menu's or a scope's), if any. Returns the line to
    /// log: when streaming first runs beside such a camera, and when the camera is gone.
    pub fn step(&mut self, frames: u64, other: Option<&str>) -> Option<String> {
        let ran = frames != std::mem::replace(&mut self.last, frames);
        match other {
            // Another camera took over with no frame between: close the first one's count.
            Some(name) if ran && self.open.as_deref().is_some_and(|o| o != name) => {
                let line = self.open.replace(name.to_string()).map(|prev| format!("world: streaming kept running behind another 3D camera ({prev}): {} frames", self.frames));
                self.frames = 1;
                line
            }
            Some(name) if ran => {
                self.frames += 1;
                if self.open.is_none() {
                    self.open = Some(name.to_string());
                    return Some(format!("world: streaming runs with another 3D camera active ({name}), the main view's camera found by its marker"));
                }
                None
            }
            Some(_) => None,
            None => self.open.take().map(|name| format!("world: streaming kept running behind another 3D camera ({name}): {} frames", std::mem::take(&mut self.frames))),
        }
    }
}

/// The 3D cameras beside the main view's (a menu's, a scope's), the water reflection's and
/// the scene cube's left out (both draw the world the main view is in, for it), with their
/// names.
type OtherCameraQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Camera, Option<&'static Name>),
    (With<Camera3d>, Without<crate::fly::FlyCam>, Without<crate::reflection::ReflectionCamera>, Without<crate::scene_cube::SceneCubeCamera>),
>;

/// Log that streaming keeps running while a menu's or a scope's own 3D camera is active
/// beside the main view's: once when it first runs beside one, and for how many frames
/// when the camera is gone. Before, every system that took "the one `Camera3d`" stopped
/// while such a camera existed [design: issue #1753, `fly::WorldCamera`]. The water
/// reflection's camera does not count, nor the scene cube's (scene_cube.rs, #6035: it drew
/// two info lines a capture before).
pub fn note_other_cameras(
    streamer: Res<Streamer>,
    others: OtherCameraQuery,
    mut state: Local<OtherCameras>,
) {
    let other = others.iter().find(|(c, _)| c.is_active).map(|(_, n)| n.map_or("unnamed", Name::as_str));
    if let Some(line) = state.step(streamer.stats.frames, other) {
        info!("{line}");
    }
}

/// [`travel`]'s part in the layer slots (seamless doors, #5771): the row, the slots, the
/// current root with its slot, and what a retag walks.
type TravelSlots<'w, 's> = (
    Option<Res<'w, nvf_play::seamless::SeamlessSettings>>,
    Option<ResMut<'w, PlaceSlots>>,
    Query<'w, 's, (Entity, &'static PlaceRoot), With<WorldRoot>>,
    Query<'w, 's, &'static Children>,
    Query<'w, 's, (), Layered>,
);

/// [`travel`]'s part in the GPU memory budget (#5439, #7877): the budget, the release
/// sweep's travel trim and the caches' keep limits.
type TravelMemory<'w> = (Option<ResMut<'w, crate::memory_budget::MemoryBudget>>, Option<ResMut<'w, nvf_assets::release::TravelTrim>>, Option<ResMut<'w, nvf_assets::KeepLimits>>);

/// `nvf_play::Travel` (door teleports): drop the loaded cells, switch between the
/// worldspace and an interior; streaming reloads around the camera, which the player
/// systems have moved to the destination. With `--play` this happens behind a loading
/// screen, which stays until `Streamer::settled` ([`loading_gate`]). The current root takes
/// its destination's layer slot ([`place_layers::travel_slot`], seamless doors, #5771: A
/// with the row off, as before).
#[allow(clippy::too_many_arguments)]
pub fn travel(
    mut commands: Commands,
    mut msgs: MessageReader<nvf_play::Travel>,
    world: Res<WorldData>,
    mut streamer: ResMut<Streamer>,
    mut sky: ResMut<crate::sky::SkyState>,
    mut lod: ResMut<crate::lod::LodState>,
    args: Res<crate::Args>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut loaded_gen: Option<ResMut<LoadedCellsGen>>,
    (seamless, slots, current, children, layered): TravelSlots,
    (mut budget, mut trim, mut limits): TravelMemory,
    p3b: Option<Res<nvf_play::codemod_p3b::Phase3bBridge>>,
    mut saved_climate_res: Option<ResMut<ZeroEspClimateBackup>>,
    mut saved_climate_local: Local<Option<SavedZeroEspClimate>>,
) {
    let Some(t) = msgs.read().last().copied() else { return };
    streamer.travels += 1;
    streamer.ahead.interior = None;
    streamer.ahead.interior_deadline = None;
    streamer.waiting.clear();
    streamer.ahead.travelled();
    // [design, #5771] What stays under the root (the player's body) is retagged for its new
    // slot; the cells despawned below are left out of the walk.
    if let (Some(mut slots), Ok((root, place))) = (slots, current.single()) {
        let to = place_layers::travel_slot(t.interior.is_some(), seamless.is_some_and(|s| s.on));
        if to != place.slot {
            let cells: HashSet<Entity> = streamer.loaded.values().copied().chain(streamer.spawning.values().map(|sp| sp.entity)).chain(streamer.dying.iter().copied()).collect();
            place_layers::retag(&mut commands, root, place.slot, to, &children, &layered, |e| cells.contains(&e));
            slots.current = to;
        }
    }
    for (_, e) in streamer.loaded.drain() {
        commands.entity(e).despawn();
    }
    bump_loaded_gen(loaded_gen.as_deref_mut());
    for (_, sp) in streamer.spawning.drain() {
        commands.entity(sp.entity).despawn();
    }
    despawn_all_dying(&mut commands, &mut streamer.dying);
    // [design, #5439, #7877] When the load's peak would come near the GPU budget, the
    // caches are pressed and the release sweep (`Last`, this frame: the despawns above are
    // applied at the end of `Update`) drops what the place left alone used, behind the
    // loading screen, before the place entered loads; the load is then watched.
    crate::memory_budget::at_travel(budget.as_deref_mut(), trim.as_deref_mut(), limits.as_deref_mut());
    // The destination appears at once, as after a loading screen.
    streamer.fades.clear();
    streamer.settled = false;
    streamer.interior = t.interior;
    streamer.arrival = t.interior.is_none().then(|| cell_of(t.feet[0], t.feet[1]));
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    sky.set_interior(t.interior.and_then(|id| {
        effective_cell_lighting(&world, game, id)
            .or_else(|| p3b.as_deref().and_then(|b| crate::codemod_world_builder::zero_esp_cell_lighting(b, id)))
    }));
    let backup = saved_climate_res
        .as_deref_mut()
        .map_or(&mut *saved_climate_local, |r| &mut r.0);
    sync_zero_esp_cell_climate(&world, &mut sky, p3b.as_deref(), t.interior, backup);
    sky.interior_grade = t.interior.and_then(|id| crate::sky::SkyState::cell_grade(world.lo, world.schema, id));
    lod.set_enabled(&mut commands, t.interior.is_none() && !args.no_lod);
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SavedZeroEspClimate {
    pub(crate) world: u32,
    pub(crate) climate: fnv_world::sky::Climate,
}

#[derive(Resource, Default)]
pub(crate) struct ZeroEspClimateBackup(pub(crate) Option<SavedZeroEspClimate>);

fn sync_zero_esp_cell_climate(
    world: &WorldData,
    sky: &mut crate::sky::SkyState,
    p3b: Option<&nvf_play::codemod_p3b::Phase3bBridge>,
    interior: Option<u32>,
    saved_climate: &mut Option<SavedZeroEspClimate>,
) {
    let target_climate_id = interior.and_then(|id| p3b.and_then(|b| b.environment_of(id).climate));
    if let Some(clim_id) = target_climate_id {
        if let Some(clim) = fnv_world::sky::climate(world.lo, world.schema, clim_id) {
            if saved_climate.is_none() {
                *saved_climate = Some(SavedZeroEspClimate {
                    world: world.world,
                    climate: sky.climate.clone(),
                });
            }
            if sky.climate != clim {
                sky.climate = clim;
                sky.refresh();
            }
            return;
        }
    }
    if let Some(orig) = saved_climate.take() {
        // Only restore the entry climate when returning to the same worldspace;
        // leaving a Code Mod interior for another exterior worldspace drops the old backup.
        if orig.world == world.world {
            sky.climate = orig.climate;
            sky.refresh();
        }
    }
}

/// The actual cell-lighting reader shared by startup/travel and authored
/// headless camera controls. No ScriptState testing constructor is needed.
pub(crate) fn effective_cell_lighting(world: &WorldData, game: Option<&fnv_game::Game<'_>>, cell: u32) -> Option<fnv_world::lighting::CellLighting> {
    match game {
        Some(game) => game.session_cell_lighting(world.lo, world.schema, fnv_sim::FormId(cell)),
        None => fnv_world::lighting::cell_lighting(world.lo, world.schema, cell),
    }
}

type CellLightingKey = (Option<u32>, Option<(u64, u64)>, Option<u64>);

/// Reapply interior cell lighting on travel or a seamless crossing (#5771), runtime
/// availability/replacement changes, or live session lighting edits (`Game::lighting_token`
/// bumped by `SetCellLightingTemplate`, `SetCellFlag` 8..=16,
/// `SetLightingTemplateTraitNumeric`, and `SetInteriorLightingTraitNumeric`). Unchanged
/// frames neither resolve fields nor allocate; edits to unrelated cells/templates leave
/// `SkyState` untouched.
#[allow(clippy::too_many_arguments)]
pub fn cell_lighting(
    mut travels: MessageReader<nvf_play::Travel>,
    swaps: Option<MessageReader<PlaceSwap>>,
    streamer: Res<Streamer>,
    world: Res<WorldData>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    p3b: Option<Res<nvf_play::codemod_p3b::Phase3bBridge>>,
    mut sky: ResMut<crate::sky::SkyState>,
    mut saved_climate_res: Option<ResMut<ZeroEspClimateBackup>>,
    mut saved_climate_local: Local<Option<SavedZeroEspClimate>>,
    mut seen: Local<Option<CellLightingKey>>,
) {
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let p3b_gen = p3b.as_deref().map(|b| b.snapshot_interiors().0);
    let key = (streamer.interior, game.map(fnv_game::Game::lighting_token), p3b_gen);
    let swapped = swaps.is_some_and(|mut s| s.read().count() > 0);
    let travelled = travels.read().count() > 0 || swapped;
    if *seen == Some(key) && !travelled {
        return;
    }
    *seen = Some(key);
    let light = streamer.interior.and_then(|cell| {
        effective_cell_lighting(&world, game, cell)
            .or_else(|| p3b.as_deref().and_then(|b| crate::codemod_world_builder::zero_esp_cell_lighting(b, cell)))
    });
    if sky.interior != light {
        sky.set_interior(light);
    }
    let backup = saved_climate_res
        .as_deref_mut()
        .map_or(&mut *saved_climate_local, |r| &mut r.0);
    sync_zero_esp_cell_climate(&world, &mut sky, p3b.as_deref(), streamer.interior, backup);
}

/// Resolve the active exterior worldspace's base image-space FormID (`WRLD INAM`):
/// live session `SetWorldspaceImagespace` override (following `WNAM` + `PNAM` Use Image
/// Space Data inheritance in `fnv_game`) first, else authored `WRLD INAM` / parent's.
pub(crate) fn effective_worldspace_image_space_id(
    world: &WorldData,
    game: Option<&fnv_game::Game<'_>>,
) -> Option<u32> {
    game.and_then(|g| g.worldspace_image_space_override(fnv_sim::FormId(world.world)))
        .map(|f| f.0)
        .or_else(|| crate::sky::worldspace_image_space_id(world))
}

/// Resolve an IMGS record with any live `SetImageSpaceTrait` session overrides from `game`.
pub(crate) fn effective_image_space(
    world: &WorldData,
    game: Option<&fnv_game::Game<'_>>,
    space: u32,
) -> Option<fnv_world::imagespace::Cinematic> {
    match game {
        Some(g) => fnv_world::imagespace::image_space_with_traits(
            world.lo,
            world.schema,
            space,
            g.image_space_trait_overrides(fnv_sim::FormId(space)),
        ),
        None => fnv_world::imagespace::image_space(world.lo, world.schema, space),
    }
}

/// Cell-load identity for [`CellImageSpaceState`]: `(interior_cell, exterior_cell,
/// worldspace, game_instance_id)`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct CellImageSpaceLoadKey {
    interior: Option<u32>,
    exterior: Option<u32>,
    world: u32,
    instance_id: Option<u64>,
}

/// Cached cell-load and live trait-revision state for [`cell_image_space`] so unchanged
/// frames do zero work and a pending `SetCellImageSpace` waits until the next cell load.
#[derive(Default)]
pub struct CellImageSpaceState {
    /// Last cell/worldspace/game-instance identity at which the active cell's image space
    /// FormID was bound.
    load_key: Option<CellImageSpaceLoadKey>,
    /// The `IMGS` FormID bound when the current interior cell loaded (from
    /// `SetCellImageSpace` at load time, else authored `CELL XCIM`). Held fixed until the
    /// cell next loads so a `SetCellImageSpace` call on the active cell does not switch
    /// early when `SetImageSpaceTrait` refreshes traits.
    active_interior_space: Option<u32>,
    /// Explicit `SetCellImageSpace` FormID bound when the current exterior cell loaded
    /// (`None` when no script set one, leaving vanilla exterior cells on worldspace `INAM`).
    active_exterior_cell_space: Option<u32>,
    /// Last `SetImageSpaceTrait` / `SetWorldspaceImagespace` revision applied to the active
    /// image space.
    trait_rev: Option<u64>,
}

/// SetCellImageSpace (`fnv_game::game::FormChanges::cell_image_spaces`), live
/// `SetWorldspaceImagespace` (`WRLD INAM/`), and live `SetImageSpaceTrait`
/// (`fnv_extender::nvse_traits::TraitState`):
/// - A cell's `SetCellImageSpace` assignment is bound when the cell loads (on travel,
///   cell entry, or when the script runtime with a loaded save's changes becomes ready):
///   the original shows a `SetCellImageSpace` change to the cell the player is already
///   in only when the cell next loads [documented: GECK wiki SetCellImageSpace, notes].
///   Outdoors, only explicit `SetCellImageSpace` assignments override the worldspace
///   image space, leaving unmodded exterior cells unchanged.
/// - Session `SetWorldspaceImagespace` edits (with `WNAM` + `PNAM` inheritance) and
///   `SetImageSpaceTrait` edits (`0..=32`) on the active image space refresh immediately
///   when `Game::image_space_sync_token()` advances [hypothesis: docs/spec-notes/world.md §6].
/// - Does zero work on unchanged frames and resets cleanly on game-instance switches.
///
/// Runs after [`travel`]; a seamless crossing (#5771) rebinds as a travel does.
pub fn cell_image_space(
    mut travels: MessageReader<nvf_play::Travel>,
    swaps: Option<MessageReader<PlaceSwap>>,
    streamer: Res<Streamer>,
    world: Res<WorldData>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut sky: ResMut<crate::sky::SkyState>,
    mut state: Local<CellImageSpaceState>,
) {
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let token = game.map(|g| g.image_space_sync_token());
    let instance_id = token.map(|(id, _)| id);
    let trait_rev = token.map(|(_, rev)| rev);
    let ext_cell = if streamer.interior.is_none() {
        streamer
            .centre
            .and_then(|g| world.grid_cell(g))
            .map(|c| c.form_id)
            .or_else(|| {
                game.and_then(|g| {
                    g.cell_of(fnv_sim::FormId::PLAYER_REF)
                        .filter(|&c| g.world.placed.world_of(c) == Some(fnv_sim::FormId(world.world)))
                        .map(|c| c.0)
                })
            })
    } else {
        None
    };
    let load_key = CellImageSpaceLoadKey {
        interior: streamer.interior,
        exterior: ext_cell,
        world: world.world,
        instance_id,
    };
    let swapped = swaps.is_some_and(|mut s| s.read().count() > 0);
    let travelled = travels.read().count() > 0 || swapped;
    let rebind = state.load_key != Some(load_key) || travelled;
    if !rebind && state.trait_rev == trait_rev {
        return;
    }
    state.load_key = Some(load_key);
    state.trait_rev = trait_rev;
    if let Some(cell) = streamer.interior {
        state.active_exterior_cell_space = None;
        let mut scripted = false;
        let space = if rebind {
            let assigned = game.and_then(|g| g.forms.cell_image_spaces.get(&fnv_sim::FormId(cell)).map(|f| f.0));
            scripted = assigned.is_some();
            let bound = assigned.or_else(|| fnv_world::lighting::cell_image_space(world.lo, world.schema, cell));
            state.active_interior_space = bound;
            bound
        } else {
            state.active_interior_space
        };
        match space {
            Some(id) => match effective_image_space(&world, game, id) {
                Some(grade) => {
                    if sky.interior_grade != Some(grade) {
                        if scripted {
                            info!("cell image space: {cell:#010x} graded with {id:#010x} (SetCellImageSpace)");
                        }
                        sky.interior_grade = Some(grade);
                    }
                }
                None => warn!("cell image space: {id:#010x} for {cell:#010x} is not an image space the grade reads"),
            },
            None => sky.interior_grade = None,
        }
        return;
    }
    state.active_interior_space = None;
    if rebind {
        state.active_exterior_cell_space = ext_cell.and_then(|cell| {
            game.and_then(|g| g.forms.cell_image_spaces.get(&fnv_sim::FormId(cell)).map(|f| f.0))
        });
    }
    let world_space = state
        .active_exterior_cell_space
        .or_else(|| effective_worldspace_image_space_id(&world, game));
    let id_changed = sky.world_image_space_id != world_space;
    sky.world_image_space_id = world_space;
    let next = world_space.and_then(|id| effective_image_space(&world, game, id));
    if id_changed || sky.image_space != next {
        sky.image_space = next;
        sky.refresh();
    }
}

/// [design, #5771] The render side of seamless doors (`--play` only: the messages are
/// nvf-play's): the staged place drawn under [`StagedRoot`] ([`stream_staged`]), its life
/// followed ([`stage_events`], [`release_on_travel`]), what it reports
/// ([`staged_render`]) and a crossing's swap ([`apply_place_swap`]).
pub struct SeamlessWorldPlugin;

impl Plugin for SeamlessWorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlaceSlots>()
            .init_resource::<nvf_play::seamless::RenderWait>()
            .add_systems(Startup, init_staged_streamer)
            // The same frame as nvf-play's swap (`seamless::swap`, at the end of
            // PlaySet::Physics) and its staging, before this frame's streaming. Before the sky's
            // region and light (sky.rs `weather_region`, then `update_sky`), as `travel` is: the
            // sky of the swap's frame is the place entered's (#8339).
            .add_systems(Update, (apply_place_swap, stage_events).chain().after(nvf_play::PlaySet::Physics).before(stream).before(crate::sky::weather_region))
            // The frame `nvf_play::loading` sends the travel (PlaySet::Input), before `travel`.
            .add_systems(Update, release_on_travel.after(nvf_play::PlaySet::Input).before(travel))
            .add_systems(Update, (stream_staged.run_if(world_not_held), staged_render).chain().after(stream).after(stage_events))
            // Once every body of the frame is in and the roots are traded, for the next
            // frame's hit volumes (nvf-play `hitvol`).
            .add_systems(PostUpdate, staged_actors);
    }
}

/// The staged streamer, empty, with the current one's settings.
fn init_staged_streamer(mut commands: Commands, streamer: Res<Streamer>) {
    commands.insert_resource(StagedStreamer(streamer.staged_copy()));
}

/// [design, #5771] A seamless crossing (`nvf_play::seamless::PlaceSwap`) on the render
/// side, the frame nvf-play applies it: the streamers trade places
/// ([`Streamer::swap_place`]), the travel count moves on (what drew the place left goes:
/// the full-detail ring, the distant objects), the two roots trade [`WorldRoot`] and
/// [`StagedRoot`] (each keeping its place's entities and slot) and [`PlaceSlots`] follows
/// them, and the sky's interior lighting and grade and the distant LOD follow the new
/// current place as [`travel`] sets them. Nothing is despawned, nothing loads.
#[allow(clippy::too_many_arguments)]
pub fn apply_place_swap(
    mut commands: Commands,
    mut swaps: MessageReader<PlaceSwap>,
    world: Res<WorldData>,
    (mut streamer, mut staged): (ResMut<Streamer>, ResMut<StagedStreamer>),
    mut sky: ResMut<crate::sky::SkyState>,
    mut lod: ResMut<crate::lod::LodState>,
    args: Res<crate::Args>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut slots: ResMut<PlaceSlots>,
    current: Query<(Entity, &PlaceRoot), With<WorldRoot>>,
    staged_root: Query<(Entity, &PlaceRoot), With<StagedRoot>>,
) {
    let Some(swap) = swaps.read().last().copied() else { return };
    let (Ok((left, left_place)), Ok((entered, entered_place))) = (current.single(), staged_root.single()) else { return };
    streamer.swap_place(&mut staged.0);
    streamer.travels += 1;
    // Behind a held crossing's black (nvf-play `seamless::fade`, which waits for these cells)
    // the exterior's cells around the arrival that were not drawn ahead load whole, as behind
    // a loading screen; after a cut they come in as the player walks, fading in.
    if swap.mode == nvf_play::seamless::SwapMode::Held && streamer.interior.is_none() {
        (streamer.settled, streamer.arrival) = (false, Some(cell_of(swap.feet[0], swap.feet[1])));
    }
    commands.entity(left).remove::<WorldRoot>().insert(StagedRoot);
    commands.entity(entered).remove::<StagedRoot>().insert(WorldRoot);
    *slots = PlaceSlots { current: entered_place.slot, staged: Some(left_place.slot) };
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let interior = streamer.interior;
    sky.set_interior(interior.and_then(|id| effective_cell_lighting(&world, game, id)));
    sky.interior_grade = interior.and_then(|id| crate::sky::SkyState::cell_grade(world.lo, world.schema, id));
    lod.set_enabled(&mut commands, interior.is_none() && !args.no_lod);
    info!("seamless: {:?} drawn as the current place (slot {:?}), {:?} kept as the staged place (slot {:?})", swap.to, slots.current, swap.from, slots.staged);
}

/// [design, #5771] Follow the staged place's life on the render side
/// (`nvf_play::seamless::StageEvent`, after this frame's swap):
/// - `Stage`: what was staged goes ([`release_staged`]); the staged root takes the slot of
///   the place staged ([`place_layers::stage_slots`]: an interior the session started in
///   holds A and moves to B first, [`place_layers::retag`]) and the staged streamer its
///   interior; [`StagedRender`] starts over. An exterior of another worldspace than the one
///   drawn is not drawn ahead (its sky, LOD and landscape are another world's; nvf-play never
///   stages one): it is reported back (`StagedRender::declined`), and nvf-play releases it
///   and sends its doors behind black (`nvf_play::seamless::stage::declined`). The place
///   staged already, through another of its doors (a building's second door): what is drawn
///   stays, and outdoors the cells around the new arrival are waited for again.
/// - `Restaged`: a crossing left the roots and the staged streamer holding the place left
///   already; only [`StagedRender`] follows.
/// - `Release`: the staged place goes ([`release_staged`]), the staged root back to A.
#[allow(clippy::too_many_arguments)]
pub fn stage_events(
    mut commands: Commands,
    mut events: MessageReader<StageEvent>,
    world: Res<WorldData>,
    streamer: Res<Streamer>,
    mut staged: ResMut<StagedStreamer>,
    mut render: ResMut<StagedRender>,
    mut slots: ResMut<PlaceSlots>,
    current: Query<Entity, With<WorldRoot>>,
    staged_root: Query<Entity, With<StagedRoot>>,
    (children, layered): (Query<&Children>, Query<(), Layered>),
) {
    let (Ok(current), Ok(staged_root)) = (current.single(), staged_root.single()) else { return };
    for ev in events.read() {
        match *ev {
            StageEvent::Stage(link) if render.dest == Some(link.dest) => {
                if link.dest.interior.is_none() {
                    staged.0.settled = false;
                    render.settled = false;
                }
            }
            StageEvent::Stage(link) => {
                release_staged(&mut commands, &mut staged.0, &streamer);
                let exterior = link.dest.interior.is_none();
                if exterior && link.dest.world != world.world {
                    info!("seamless: {:?} is outdoors in another worldspace than the one drawn: not drawn ahead (door 0x{:08X})", link.dest, link.door);
                    unstage(&mut commands, staged_root, &mut slots, &mut render);
                    render.declined = Some(link.dest);
                    continue;
                }
                let (slot, moved) = place_layers::stage_slots(exterior, slots.current);
                if let Some(to) = moved {
                    place_layers::retag(&mut commands, current, slots.current, to, &children, &layered, |_| false);
                    slots.current = to;
                }
                commands.entity(staged_root).insert(PlaceRoot { slot });
                slots.staged = Some(slot);
                staged.0.interior = link.dest.interior;
                *render = StagedRender { dest: Some(link.dest), ..default() };
            }
            StageEvent::Restaged(link) => *render = StagedRender { dest: Some(link.dest), settled: staged.0.settled, declined: None },
            StageEvent::Release { .. } => {
                release_staged(&mut commands, &mut staged.0, &streamer);
                unstage(&mut commands, staged_root, &mut slots, &mut render);
            }
        }
    }
}

/// [design, #5771] Any travel behind a loading screen drops the staged place at once (both
/// doors stay behind): its cells despawned now, as [`travel`] despawns the current
/// place's, the staged streamer emptied, the staged root back to A. Before [`travel`].
pub fn release_on_travel(
    mut commands: Commands,
    mut travels: MessageReader<nvf_play::Travel>,
    streamer: Res<Streamer>,
    mut staged: ResMut<StagedStreamer>,
    mut render: ResMut<StagedRender>,
    mut slots: ResMut<PlaceSlots>,
    staged_root: Query<Entity, With<StagedRoot>>,
) {
    if travels.read().count() == 0 {
        return;
    }
    let s = &staged.0;
    if slots.staged.is_none() && s.loaded.is_empty() && s.spawning.is_empty() && s.dying.is_empty() {
        return;
    }
    release_staged(&mut commands, &mut staged.0, &streamer);
    despawn_all_dying(&mut commands, &mut staged.0.dying);
    if let Ok(root) = staged_root.single() {
        unstage(&mut commands, root, &mut slots, &mut render);
    }
}

/// Drop the staged place from `staged`: its cells retired ([`retire`]: hidden now,
/// despawned in slices by [`stream_staged`]), its read-ahead freed on the read pool
/// (#3082: freeing what was read for a cell took milliseconds of the frame), the rest of
/// its place emptied with `config`'s settings ([`Streamer::staged_copy`]).
fn release_staged(commands: &mut Commands, staged: &mut Streamer, config: &Streamer) {
    for (_, e) in staged.loaded.drain() {
        retire(commands, &mut staged.dying, e);
    }
    for (_, sp) in staged.spawning.drain() {
        retire(commands, &mut staged.dying, sp.entity);
    }
    let ahead = std::mem::take(&mut staged.ahead);
    if ahead.busy() || !ahead.listed.is_empty() {
        nvf_assets::read_pool::read_pool().spawn(async move { drop(ahead) }).detach();
    }
    let dying = std::mem::take(&mut staged.dying);
    *staged = config.staged_copy();
    staged.dying = dying;
}

/// Nothing staged on the render side: the staged root back to slot A (both roots are A
/// with the row off), [`PlaceSlots`] and [`StagedRender`] empty.
fn unstage(commands: &mut Commands, staged_root: Entity, slots: &mut PlaceSlots, render: &mut StagedRender) {
    commands.entity(staged_root).insert(PlaceRoot { slot: Slot::A });
    slots.staged = None;
    *render = StagedRender::default();
}

/// [design, #5771] The actors whose bodies are drawn in the staged place
/// (`nvf_play::seamless::StagedActors`, which nvf-play keeps out of the current physics
/// world's hit volumes and blocks): bodies directly under [`StagedRoot`] (the residents',
/// residents.rs) or under one of the staged streamer's cells (a cell's own actors). A
/// crossing trades the sets by itself: the roots traded, the bodies stay.
/// Written only when it changes; nothing to look at while the staged root is empty.
pub fn staged_actors(
    rigs: Query<(&crate::limbs::ActorRig, &ChildOf)>,
    staged_root: Query<(Entity, Has<Children>), With<StagedRoot>>,
    staged: Res<StagedStreamer>,
    mut out: ResMut<nvf_play::seamless::StagedActors>,
    mut now: Local<HashSet<u32>>,
) {
    now.clear();
    if let Ok((root, true)) = staged_root.single() {
        let s = &staged.0;
        let staged_cell = |e: Entity| s.loaded.values().any(|&c| c == e) || s.spawning.values().any(|sp| sp.entity == e);
        now.extend(rigs.iter().filter(|(_, p)| p.parent() == root || staged_cell(p.parent())).map(|(r, _)| r.reference));
    }
    if out.0 != *now {
        std::mem::swap(&mut out.0, &mut *now);
    }
}

/// [design, #5771] What the render side reports of the staged place (`StagedRender`, read
/// by nvf-play's staging): settled once its cells are in.
pub fn staged_render(staged: Res<StagedStreamer>, place: Res<nvf_play::seamless::Staged>, mut render: ResMut<StagedRender>) {
    let Some(link) = place.place.as_ref().map(|p| p.link).filter(|l| render.dest == Some(l.dest)) else { return };
    let s = &staged.0;
    if render.settled != s.settled {
        render.settled = s.settled;
        if s.settled {
            info!("seamless: {:?} drawn ahead behind door 0x{:08X}: {} cells in {:.0} ms of the main thread over {} frames", link.dest, link.door, s.stats.cells_loaded, s.stats.load_ms, s.stats.spawn_frames);
        }
    }
}

pub fn ref_affine(p: &Placement) -> Affine3A {
    let m = Mat3::from_cols_array(&ref_rotation(p.rotation)).transpose(); // row-major
    Affine3A::from_mat3_translation(m * p.scale, Vec3::from_array(p.position))
}

/// Resources shared by a cell's actor spawns, including readiness refreshes.
type ActorDraw<'a, 'w> = (&'a crate::actors::ActorWorld, &'a mut ActorParts, Option<&'a fnv_sim::World<'w>>, &'a mut crate::readahead::ReadAhead);

/// Spawn a cell's entity with its water and begin its landscape (from `prep`, read ahead,
/// or read here); returns it with the references to spawn into it, its origin (game space)
/// and what is left of its start: the terrain's quadrants and the grass ([`CellStart`]).
/// `hidden`: spawned hidden, to be shown when its references are all in.
#[allow(clippy::too_many_arguments)]
fn begin_cell(
    commands: &mut Commands,
    world: &WorldData,
    key: CellKey,
    prep: Option<TerrainPrep>,
    tile: f32,
    models: &mut ModelCtx,
    terrain: &mut TerrainMaterials,
    water: &mut WaterCtx,
    hidden: bool,
    streamer: &mut Streamer,
) -> (Entity, Vec<u32>, Vec3, Option<CellStart>) {
    let stats = &mut streamer.stats;
    stats.cell_starts += 1;
    let (origin, cell, name) = match key {
        CellKey::Exterior(g) => {
            (Vec3::new(g.0 as f32 * CELL_SIZE, g.1 as f32 * CELL_SIZE, 0.0), world.grid_cell(g), format!("Cell {},{}", g.0, g.1))
        }
        CellKey::Interior(id) => (Vec3::ZERO, world.index.cells.get(&id), format!("Interior {id:08X}")),
    };
    let visibility = if hidden { Visibility::Hidden } else { Visibility::default() };
    let cell_e = commands.spawn((Name::new(name), CellEntity, Transform::from_translation(origin), visibility)).id();
    // Hook for nvf-play: it draws the references the simulation created (dropped items)
    // in this cell as children of this entity.
    commands.entity(cell_e).insert(match key {
        CellKey::Exterior((x, y)) => RenderCell::Exterior { world: world.world, x, y },
        CellKey::Interior(id) => RenderCell::Interior(id),
    });
    let mut refs: Vec<u32> = cell.map(|c| c.refs.clone()).unwrap_or_default();
    let mut start = None;
    if let CellKey::Exterior(g) = key {
        if let Some((c, land_id)) = cell.and_then(|c| Some((c, c.land?))) {
            let prep = prep.or_else(|| {
                let _span = info_span!("world::cell_terrain_unprepared").entered();
                prepare_terrain(world.lo, world.schema, land_id, g, tile, world.land_ids(g), nvf_play::smooth_terrain::spec(), crate::terrain_lod::first_draw())
            });
            if let Some(prep) = prep {
                // Grass grows on the landscape's textures (grass.rs), once the terrain is
                // in; the water surface is the one drawn below (`spawn_water`).
                let ws = world.index.worldspaces.get(&world.world);
                let water = c.has_water().then(|| c.water_surface(ws.and_then(|w| w.default_water_height))).flatten();
                let spawn = crate::terrain::TerrainSpawn::begin(world, prep, &mut TerrainCtx { tm: terrain, assets: models });
                start = Some(CellStart::Terrain { spawn: Box::new(spawn), land_id, water });
            }
        }
        if let Some(p) = world.persistent_by_grid.get(&g) {
            refs.extend(p);
        }
    }
    if let Some(c) = cell {
        spawn_water(commands, cell_e, world, c, models, water, stats);
    }
    (cell_e, refs, origin, start)
}

/// The landscape of exterior grid square `g` (its cell `c`) spawned under `cell_e`: from
/// `prep` (read ahead) or read here; with `draw_only` drawn only, as the full-detail ring
/// draws it (`crate::terrain::spawn_terrain_draw_only`). The LAND's FormID, the landscape and
/// the surface drawn, for the grass; `None` without landscape.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_cell_terrain(
    commands: &mut Commands,
    world: &WorldData,
    cell_e: Entity,
    g: (i32, i32),
    c: &fnv_world::Cell,
    prep: Option<TerrainPrep>,
    tile: f32,
    models: &mut ModelCtx,
    terrain: &mut TerrainMaterials,
    draw_only: bool,
) -> Option<(u32, fnv_world::land::Land, fnv_world::land_surface::Surface)> {
    let land_id = c.land?;
    let prep = prep.or_else(|| prepare_terrain(world.lo, world.schema, land_id, g, tile, world.land_ids(g), nvf_play::smooth_terrain::spec(), crate::terrain_lod::first_draw()))?;
    let tm = &mut TerrainCtx { tm: terrain, assets: models };
    let (land, surface) = if draw_only { crate::terrain::spawn_terrain_draw_only(commands, cell_e, world, prep, tm) } else { crate::terrain::spawn_terrain(commands, cell_e, world, prep, tm) };
    Some((land_id, land, surface))
}

/// What a reference is, for drawing it ([`classify_ref`]): the record-type decision of
/// [`spawn_ref`], with nothing spawned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefKind {
    /// Drawn by the regions the camera is in (imposters.rs), not by its cell.
    Imposter,
    /// A primitive: a trigger volume, room bounds, a portal (level-design.md §4.1).
    Primitive,
    /// Not enabled at the start of a game (deleted, or its enable state).
    Disabled,
    /// A placed NPC or creature (actors.rs).
    Actor,
    /// A base type not drawn as a model (sounds, idle markers, …), or no base.
    Skipped,
    /// Drawn: with its light source (`light`, a LIGH), as `how` says.
    Drawn { light: bool, how: DrawnAs },
}

/// How a drawn reference is drawn ([`RefKind::Drawn`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DrawnAs {
    /// A SpeedTree (tree.rs, or its billboard).
    Tree,
    /// Placeable water, drawn as its water type's surface when it has one, else a model.
    PlacedWater,
    /// Its model ([`spawn_model`]).
    Model,
}

/// The record-type decision of [`spawn_ref`] for placement `p` with its base `base`;
/// `enabled` is asked only for references past the imposter and primitive tests. Whether
/// the reference is drawn with its cell at all is [`drawn_with_cell`]'s rule, the one
/// every drawing path shares; when it is not, the kind says why (an imposter before a
/// primitive).
pub(crate) fn classify_ref(p: &Placement, base: Option<&BaseObject>, enabled: impl FnOnce() -> bool) -> RefKind {
    if !drawn_with_cell(p) {
        return if p.imposter { RefKind::Imposter } else { RefKind::Primitive };
    }
    if !enabled() {
        return RefKind::Disabled;
    }
    let Some(base) = base else { return RefKind::Skipped };
    if is_actor(&base.sig) {
        return RefKind::Actor;
    }
    if !DRAWN.contains(&&base.sig) {
        return RefKind::Skipped;
    }
    let how = if base.is_speedtree() {
        DrawnAs::Tree
    } else if &base.sig == b"PWAT" {
        DrawnAs::PlacedWater
    } else {
        DrawnAs::Model
    };
    RefKind::Drawn { light: &base.sig == b"LIGH", how }
}

/// Whether a base record type is a placed NPC's or creature's.
fn is_actor(sig: &[u8; 4]) -> bool {
    matches!(sig, b"NPC_" | b"CREA")
}

/// Spawn reference `r` into the cell `cell_e` whose origin is `origin` (game space).
#[allow(clippy::too_many_arguments)]
fn spawn_ref(
    commands: &mut Commands,
    world: &WorldData,
    cell_e: Entity,
    origin: Vec3,
    r: u32,
    models: &mut ModelCtx,
    water: &mut WaterCtx,
    trees: &mut crate::tree::TreeCtx,
    emittance: &mut crate::emittance::EmittanceState,
    actors: &mut Option<ActorDraw<'_, '_>>,
    shadow_gpu: &mut Option<ShadowGpuCtx<'_>>,
    active_batch: Option<&mut Vec<crate::static_batch::BatchItem>>,
    streamer: &mut Streamer,
    ajar_doors: bool,
) {
    // Once the start's cells are in, an actor whose parts are not read yet is drawn when
    // they are (`draw_waiting_actors`). Covered interiors also queue unfinished actors.
    streamer.stats.reference_attempts += 1;
    let waits = streamer.settled || streamer.ahead.interior_deadline.is_some();
    let override_model = streamer.model_overrides.get(&r).cloned();
    let (hide, light_scale, managed, stats, waiting) = (&streamer.hide, streamer.light_scale, &streamer.managed, &mut streamer.stats, &mut streamer.waiting);
    let manage_actors = streamer.manage_actors;
    let to_cell = Affine3A::from_translation(-origin);
    if managed.contains(&r) {
        return;
    }
    let Some(p) = world.index.placement(world.lo, world.schema, r) else { return };
    let base: Option<BaseObject> = p.base.and_then(|b| base_object(world.lo, world.schema, b));
    let skip_type = |stats: &mut StreamStats| {
        stats.refs_skipped_type += 1;
        *stats.skipped_types.entry(base_type_name(base.as_ref())).or_default() += 1;
    };
    let (light, how) = match classify_ref(&p, base.as_ref(), || world.enabled(&p, 0)) {
        // Imposters are drawn by the regions the camera is in, not by their cell
        // (imposters.rs).
        RefKind::Imposter => {
            stats.refs_imposters += 1;
            return;
        }
        // A primitive (a trigger volume, room bounds, a portal) is seen only in the editor,
        // even where its activator was copied from one with a model (level-design.md §4.1).
        RefKind::Primitive => {
            stats.refs_skipped_type += 1;
            *stats.skipped_types.entry("primitive".into()).or_default() += 1;
            return;
        }
        _ if manage_actors && base.as_ref().is_some_and(|b| is_actor(&b.sig)) => return,
        RefKind::Disabled => {
            // Actors, creatures and light sources are spawned hidden, so a script's
            // Enable can show them (actors.rs `SpawnedDisabled`); other models are
            // nvf-play's (`script_draw.rs`).
            if !p.deleted() {
                spawn_dormant(commands, cell_e, world, &p, r, to_cell, models, actors, light_scale, emittance, stats, waits.then_some(&mut *waiting));
            }
            stats.refs_skipped_disabled += 1;
            return;
        }
        RefKind::Actor => {
            // Placed NPCs and creatures (actors.rs `spawn`, `spawn_creature`, actors.md §10).
            if let (Some((aw, parts, sim, ahead)), Some(b)) = (actors.as_mut(), base.as_ref()) {
                let w = WaitingActor { cell: cell_e, rt: to_cell * ref_affine(&p), at: Vec3::from_array(p.position), reference: r, base: b.form_id, creature: &b.sig == b"CREA", hidden: false };
                if spawn_or_wait(commands, w, aw, *sim, ahead, &mut ActorCtx { cache: parts, models }, waits.then_some(&mut *waiting), &mut stats.actors) {
                    return;
                }
            }
            skip_type(stats);
            return;
        }
        RefKind::Skipped => {
            skip_type(stats);
            return;
        }
        RefKind::Drawn { light, how } => (light, how),
    };
    let Some(base) = base else { return };
    if light
        && crate::lights::spawn_light(
            commands,
            cell_e,
            world,
            base.form_id,
            base.model.as_deref(),
            models,
            to_cell * ref_affine(&p),
            light_scale,
            &p,
            emittance,
        ).is_some_and(|light| light.emitting)
    {
        stats.lights += 1;
    }
    if how == DrawnAs::Tree {
        // Geometry generated from the .spt parameters (tree.rs); without it, the
        // tree's billboard as one upright quad turned towards the camera. The
        // billboard drops the reference's rotation: it has no facing of its own.
        if let Some(v) = trees.visual(world, base.form_id, models) {
            let rt_aff = to_cell * ref_affine(&p);
            let mut handled_gpu = false;
            if p.enable_parent.is_none()
                && hide.is_empty()
                && !p.deleted()
                && crate::outer_world_gpu::active_world_gpu_enabled()
            {
                if let (Some((outer_gpu, tracker, _)), Some(submit_items)) = (
                    shadow_gpu.as_mut(),
                    crate::tree::gpu_submit_items(r, &v, rt_aff, true),
                ) {
                    if let Some(cid) = tracker.get_or_alloc(commands, cell_e, outer_gpu) {
                        let fb = outer_gpu.add_active_cell_items(
                            cid,
                            origin,
                            &submit_items,
                            &models.materials,
                        );
                        let rt = Mat4::from(rt_aff);
                        for fi in fb {
                            crate::tree::spawn_part(commands, cell_e, &v, fi, rt, RefVisual(r));
                        }
                        stats.shapes += v.parts.len();
                        handled_gpu = true;
                    }
                }
            }
            if !handled_gpu {
                let rt = Mat4::from(rt_aff);
                stats.shapes += crate::tree::spawn(commands, cell_e, &v, rt, RefVisual(r));
            }
            stats.refs_speedtree += 1;
            return;
        }
        if let Some((mesh, mat)) = billboard(world, base.form_id, models) {
            let at = Vec3::from_array(p.position) - origin;
            let t = Transform::from_translation(at).with_scale(Vec3::splat(p.scale));
            commands.entity(cell_e).with_child((Mesh3d(mesh), MeshMaterial3d(mat), t, TreeBillboard, RefVisual(r)));
            stats.shapes += 1;
        }
        stats.refs_speedtree += 1;
        return;
    }
    // Placeable water: its model's shapes drawn as its water type's surface.
    if how == DrawnAs::PlacedWater && spawn_placed_water(commands, cell_e, world, &base, r, streamer.interior.is_none().then(|| Vec3::from_array(p.position)), to_cell * ref_affine(&p), models, water, stats) {
        return;
    }
    // Phase 3 + Active Static Batching: collect strictly-whitelisted active-cell / interior
    // static shapes once.
    //   1) Strict `try_collect_static_ref` (`STAT`/`SCOL`, non-persistent): eligible for BOTH
    //      Phase 3 GPU shadow offload AND Phase 1 active-cell per-quadrant mesh batching.
    //   2) Broadened `try_collect_static_shadow_ref` (persistent `STAT`/`SCOL`, plus static
    //      non-animated `CONT`/`FURN`): eligible for Phase 3 GPU shadow offload only, keeping
    //      full ECS `RefVisual` entities with O(1) `Changed<Visibility>` GPU shadow sync.
    let rt = to_cell * ref_affine(&p);
    let mut gpu_shadow_offloaded: Option<Vec<bool>> = None;
    let mut skip_shapes: Option<Vec<bool>> = None;
    if override_model.is_none()
        && (shadow_gpu.is_some() || active_batch.is_some())
        && !base.worn_only
        && (matches!(&base.sig, b"STAT" | b"SCOL" | b"CONT" | b"FURN" | b"MSTT" | b"ACTI")
            || (&base.sig == b"DOOR" && p.teleport))
    {
        if let Some(path) = base.world_model_path() {
            if !is_drawn_marker(base.form_id, &path) {
                let sim_state = shadow_gpu.as_ref().and_then(|(_, _, s)| *s);
                let mut collected = Vec::new();
                let mut batch_eligible = false;
                let collected_res = if matches!(&base.sig, b"STAT" | b"SCOL") {
                    let try_active = if active_batch.is_some() {
                        crate::static_batch::try_collect_active_static_ref(
                            world,
                            &p,
                            r,
                            &base,
                            &path,
                            &base.world_alt_textures,
                            true,
                            rt,
                            sim_state,
                            hide,
                            models,
                            emittance,
                            true,
                            &mut collected,
                        )
                    } else {
                        crate::static_batch::try_collect_static_ref(
                            world,
                            &p,
                            r,
                            &base,
                            &path,
                            &base.world_alt_textures,
                            true,
                            rt,
                            sim_state,
                            hide,
                            models,
                            emittance,
                            true,
                            &mut collected,
                        )
                    };
                    if let Some(res) = try_active {
                        batch_eligible = true;
                        Some(res)
                    } else if shadow_gpu.is_some() {
                        crate::static_batch::try_collect_static_shadow_ref(
                            world,
                            &p,
                            r,
                            &base,
                            &path,
                            &base.world_alt_textures,
                            true,
                            rt,
                            sim_state,
                            hide,
                            models,
                            emittance,
                            true,
                            &mut collected,
                        )
                    } else {
                        None
                    }
                } else if shadow_gpu.is_some() {
                    crate::static_batch::try_collect_static_shadow_ref(
                        world,
                        &p,
                        r,
                        &base,
                        &path,
                        &base.world_alt_textures,
                        true,
                        rt,
                        sim_state,
                        hide,
                        models,
                        emittance,
                        true,
                        &mut collected,
                    )
                } else {
                    None
                };

                if let Some(res) = collected_res {
                    let mut offloaded_collected = vec![false; collected.len()];
                    let mut main_gpu_handled = vec![false; collected.len()];
                    if let Some((outer_gpu, tracker, _)) = shadow_gpu.as_mut() {
                        // Both strict static refs (`batch_eligible`) and witness-backed rigid
                        // props (`CONT`/`FURN`/`MSTT`/`ACTI` and persistent/`enable_parent`
                        // `STAT`/`SCOL`) offload eligible opaque main+shadow draws to
                        // `OuterWorldGpu`. Witness-backed refs spawn one lightweight headless
                        // `(RefVisual, Aabb, Visibility, NoCpuCulling, GpuOffloadedMainRef)`
                        // entity so picking, visibility toggles, and move/fade/texture fallbacks
                        // remain 100% intact.
                        let use_active_main_gpu =
                            crate::outer_world_gpu::active_world_gpu_enabled();
                        let mut main_submit = Vec::new();
                        let mut main_submit_map = Vec::new();
                        let mut shadow_submit = Vec::new();
                        let mut shadow_submit_map = Vec::new();
                        static CONTINUITY_AID: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                        let continuity_aid = *CONTINUITY_AID.get_or_init(|| {
                            std::env::var_os("NVF_PLAY_TEST_MESH_BLEND_CONTINUITY").is_some()
                        });
                        for (ci, item) in collected.iter().enumerate() {
                            if item.is_transparent {
                                continue;
                            }
                            let gpu_blend = item.blend_eligible && active_batch.is_some();
                            let submit_item = crate::outer_world_gpu::OuterSubmitItem {
                                ref_id: r,
                                mesh_id: item.mesh.id(),
                                geom: item.geom.clone(),
                                material: item.material.clone(),
                                transform: item.transform,
                                // Active 5x5 / interior static shapes cast at all radii;
                                // directional small-caster texel culling runs on GPU.
                                cast_shadow: true,
                                blend_eligible: gpu_blend,
                                tree: None,
                            };
                            // Keep ECS `BlendShape` road witnesses only when the ECS continuity
                            // probe test aid (`NVF_PLAY_TEST_MESH_BLEND_CONTINUITY`) is active;
                            // otherwise active exterior statics stay entity-less on `OuterWorldGpu`
                            // and perform identical terrain blending via `@group(3)`.
                            let keep_ecs_for_continuity = continuity_aid
                                && gpu_blend
                                && crate::mesh_terrain_blend::recording();
                            if use_active_main_gpu
                                && !keep_ecs_for_continuity
                                && models
                                    .materials
                                    .get(&item.material)
                                    .is_some_and(crate::outer_world_gpu::OuterWorldGpuState::material_eligible)
                            {
                                main_submit.push(submit_item);
                                main_submit_map.push(ci);
                            } else {
                                shadow_submit.push(submit_item);
                                shadow_submit_map.push(ci);
                            }
                        }
                        if !main_submit.is_empty() || !shadow_submit.is_empty() {
                            if let Some(cid) = tracker.get_or_alloc(commands, cell_e, outer_gpu) {
                                if !main_submit.is_empty() {
                                    let fb = outer_gpu.add_active_cell_items(
                                        cid,
                                        origin,
                                        &main_submit,
                                        &models.materials,
                                    );
                                    for &ci in &main_submit_map {
                                        main_gpu_handled[ci] = true;
                                        offloaded_collected[ci] = true;
                                    }
                                    for fi in fb {
                                        if let Some(&ci) = main_submit_map.get(fi) {
                                            main_gpu_handled[ci] = false;
                                            offloaded_collected[ci] = false;
                                            // Fall back failed main-GPU items to shadow-only GPU offload.
                                            let item = &collected[ci];
                                            shadow_submit.push(crate::outer_world_gpu::OuterSubmitItem {
                                                ref_id: r,
                                                mesh_id: item.mesh.id(),
                                                geom: item.geom.clone(),
                                                material: item.material.clone(),
                                                transform: item.transform,
                                                cast_shadow: true,
                                                blend_eligible: false,
                                                tree: None,
                                            });
                                            shadow_submit_map.push(ci);
                                        }
                                    }
                                }
                                if !shadow_submit.is_empty() {
                                    let fallback = outer_gpu.add_shadow_only_cell_items(
                                        cid,
                                        origin,
                                        &shadow_submit,
                                        &models.materials,
                                    );
                                    for &ci in &shadow_submit_map {
                                        offloaded_collected[ci] = true;
                                    }
                                    for fi in fallback {
                                        if let Some(&ci) = shadow_submit_map.get(fi) {
                                            offloaded_collected[ci] = false;
                                        }
                                    }
                                }
                                let mut by_shape = vec![false; res.total_shapes];
                                for (&shape_idx, &is_off) in
                                    res.shape_indices.iter().zip(offloaded_collected.iter())
                                {
                                    if let Some(slot) = by_shape.get_mut(shape_idx) {
                                        *slot = is_off;
                                    }
                                }
                                gpu_shadow_offloaded = Some(by_shape);
                            }
                        }
                    }

                    if batch_eligible {
                        if let Some(batch_buf) = active_batch {
                            for (i, mut item) in collected.into_iter().enumerate() {
                                if main_gpu_handled[i] {
                                    continue;
                                }
                                if item.is_transparent {
                                    item.gpu_shadow = false;
                                    item.cast_shadow = false;
                                } else {
                                    let offloaded = offloaded_collected.get(i).copied().unwrap_or(false);
                                    item.gpu_shadow = offloaded;
                                    // Active cells cast at all radii when CPU shadows handle them;
                                    // when offloaded to Phase 3 GPU shadows, suppress CPU shadows.
                                    item.cast_shadow = !offloaded;
                                }
                                batch_buf.push(item);
                            }
                            stats.shapes += res.collected;
                            if res.all_handled() {
                                stats.refs_drawn += 1;
                                return;
                            }
                            // Mixed NIF: spawn only the remaining transparent/billboard/addon/rig parts.
                            skip_shapes = Some(res.mask);
                        } else if main_gpu_handled.iter().any(|&h| h) {
                            // Interior cell without CPU `active_batch`: skip shapes drawn by entity-less GPU.
                            let mut handled_mask = vec![false; res.total_shapes];
                            let mut handled_count = 0usize;
                            for (&shape_idx, &is_main) in
                                res.shape_indices.iter().zip(main_gpu_handled.iter())
                            {
                                if is_main {
                                    if let Some(slot) = handled_mask.get_mut(shape_idx) {
                                        if !*slot {
                                            *slot = true;
                                            handled_count += 1;
                                        }
                                    }
                                }
                            }
                            stats.shapes += handled_count;
                            if handled_count == res.total_shapes && !res.has_addon {
                                stats.refs_drawn += 1;
                                return;
                            }
                            skip_shapes = Some(handled_mask);
                        }
                    } else if main_gpu_handled.iter().any(|&h| h) {
                        // Witness-backed rigid prop (`CONT`/`FURN`/`MSTT`/`ACTI` or persistent /
                        // `enable_parent` `STAT`/`SCOL`): spawn 1 lightweight headless witness
                        // entity (with `NoCpuCulling` and merged cell-local `Aabb`) for picking,
                        // `Enable`/`Disable` visibility sync, and move/fade/texture fallbacks,
                        // then skip spawning CPU `Mesh3d` entities for GPU-handled shapes.
                        let mut min_p = Vec3::splat(f32::INFINITY);
                        let mut max_p = Vec3::splat(f32::NEG_INFINITY);
                        let mut handled_mask = vec![false; res.total_shapes];
                        let mut handled_count = 0usize;
                        for (ci, (&shape_idx, &is_main)) in
                            res.shape_indices.iter().zip(main_gpu_handled.iter()).enumerate()
                        {
                            if !is_main {
                                continue;
                            }
                            let item = &collected[ci];
                            for &pos in &item.geom.positions {
                                let wp = item.transform.transform_point3(Vec3::from_array(pos));
                                min_p = min_p.min(wp);
                                max_p = max_p.max(wp);
                            }
                            if let Some(slot) = handled_mask.get_mut(shape_idx) {
                                if !*slot {
                                    *slot = true;
                                    handled_count += 1;
                                }
                            }
                        }
                        if min_p.x.is_finite() {
                            let witness_aabb = bevy::camera::primitives::Aabb::from_min_max(min_p, max_p);
                            commands.spawn((
                                RefVisual(r),
                                witness_aabb,
                                Transform::IDENTITY,
                                Visibility::Inherited,
                                bevy::camera::visibility::NoCpuCulling,
                                crate::static_shadows_gpu::GpuStaticShadowCaster,
                                crate::static_shadows_gpu::GpuOffloadedMainRef,
                                ChildOf(cell_e),
                            ));
                        }
                        stats.shapes += handled_count;
                        if handled_count == res.total_shapes && !res.has_addon {
                            stats.refs_drawn += 1;
                            return;
                        }
                        skip_shapes = Some(handled_mask);
                    }
                }
            }
        }
    }
    // A destroyed reference: its destruction stage's replacement model (destroyed.rs).
    let base = match override_model {
        Some(m) => base_object_with_model(base, &m),
        None => base,
    };
    // The reference transform replaces the model root's own (world.md §4).
    spawn_model_inner(
        commands,
        cell_e,
        world,
        &p,
        r,
        &base,
        rt,
        models,
        emittance,
        hide,
        stats,
        SpawnMode::Full,
        gpu_shadow_offloaded.as_deref(),
        skip_shapes.as_deref(),
        false,
        ajar_doors,
    );
}

/// A placeable water reference (PWAT): the shapes of its model (a flat square, e.g.
/// `water_placeable\waterp512x512.nif`, whose one shape has a `WaterShaderProperty` and
/// no texture) drawn with the water material of the PWAT's water type, as a cell's water
/// plane is (water.rs) [hypothesis: that the game draws them with the WATR's look; drawn
/// as an ordinary model they were untextured and pure white: the Goodsprings cave's
/// pools, owner's playtest list 5 item 70; world.md §6]. False when it has no water type
/// or model, to be drawn as a model.
#[allow(clippy::too_many_arguments)]
fn spawn_placed_water(
    commands: &mut Commands,
    cell_e: Entity,
    world: &WorldData,
    base: &BaseObject,
    r: u32,
    exterior_position: Option<Vec3>,
    rt: Affine3A,
    models: &mut ModelCtx,
    water: &mut WaterCtx,
    stats: &mut StreamStats,
) -> bool {
    let Some(wid) = fnv_world::sky::placeable_water_type(world.lo, world.schema, base.form_id) else { return false };
    let Some(path) = base.world_model_path() else { return false };
    let Some(model) = models.model(&path) else { return false };
    let reflects = fnv_world::sky::placeable_water_reflects(world.lo, world.schema, base.form_id);
    let Some(mat) = water_material(world, wid, reflects, true, exterior_position, models, water) else { return false };
    if !reflects {
        info!("placed water {r:08X}: its PWAT {:08X} does not set Reflects, drawn without reflection", base.form_id);
    }
    for s in &model.shapes {
        commands.entity(cell_e).with_child((
            Mesh3d(s.mesh.clone()),
            MeshMaterial3d(mat.clone()),
            bevy::mesh::MeshTag::new(r),
            Transform::from_matrix(Mat4::from(rt * s.transform)),
            bevy::camera::visibility::RenderLayers::layer(crate::reflection::WATER_LAYER),
            bevy::light::NotShadowCaster,
            RefVisual(r),
        ));
    }
    stats.water_planes += 1;
    true
}

/// How [`spawn_model`] draws a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnMode {
    /// As the loaded cells draw it: rigs for what moves, stored poses, emitters, the mesh
    /// terrain blend's census, the error marker for a model that did not load.
    Full,
    /// Drawn only, for the full-detail ring (full_detail.rs, #2701): the static model's
    /// shapes baked as the file stores them (billboard nodes still turn, damage stages
    /// still follow the game), a moveable static's idle sequence playing, every entity
    /// marked `nvf_play::DrawOnly`; no other rig, pose, emitter, census, mine light or
    /// error marker, and nothing logged [design].
    Scenery,
}

/// Draw a reference's model as children of `parent`, `rt` being the reference's
/// transform in the parent's space: an exterior or interior cell, or the world root for
/// imposters (`imposters.rs`); `mode`: [`SpawnMode`]. Whether a shape of the model was
/// spawned (false: no model, hidden, a marker, a model that did not load or has no shape;
/// the full-detail ring's Scenery mode then spawns nothing at all). `ajar_doors`: whether
/// every load door with bounds swings as one piece under a holder for the seamless ajar pose (doors.rs).
#[allow(clippy::too_many_arguments)]
pub fn spawn_model(
    commands: &mut Commands,
    parent: Entity,
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    rt: Affine3A,
    models: &mut ModelCtx,
    emittance: &mut crate::emittance::EmittanceState,
    hide: &[String],
    stats: &mut StreamStats,
    mode: SpawnMode,
    ajar_doors: bool,
) -> bool {
    spawn_model_inner(commands, parent, world, p, r, base, rt, models, emittance, hide, stats, mode, None, None, false, ajar_doors)
}

/// Like [`spawn_model`], skipping any shape index where `skip_shapes[i]` is `true` (used
/// when static opaque/mask shapes of a mixed NIF were already batched or sent to the GPU).
#[allow(clippy::too_many_arguments)]
pub fn spawn_model_filtered(
    commands: &mut Commands,
    parent: Entity,
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    rt: Affine3A,
    models: &mut ModelCtx,
    emittance: &mut crate::emittance::EmittanceState,
    hide: &[String],
    stats: &mut StreamStats,
    mode: SpawnMode,
    skip_shapes: Option<&[bool]>,
) -> bool {
    spawn_model_inner(commands, parent, world, p, r, base, rt, models, emittance, hide, stats, mode, None, skip_shapes, false, false)
}

/// Like [`spawn_model`] in `SpawnMode::Full`, tagging every spawned shape `NotShadowCaster`
/// for far-horizon skyline/mountain imposters (`imposters.rs`).
#[allow(clippy::too_many_arguments)]
pub fn spawn_model_imposter(
    commands: &mut Commands,
    parent: Entity,
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    rt: Affine3A,
    models: &mut ModelCtx,
    emittance: &mut crate::emittance::EmittanceState,
    hide: &[String],
    stats: &mut StreamStats,
    ajar_doors: bool,
) -> bool {
    spawn_model_inner(commands, parent, world, p, r, base, rt, models, emittance, hide, stats, SpawnMode::Full, None, None, true, ajar_doors)
}

#[allow(clippy::too_many_arguments)]
fn spawn_model_inner(
    commands: &mut Commands,
    parent: Entity,
    world: &WorldData,
    p: &Placement,
    r: u32,
    base: &BaseObject,
    rt: Affine3A,
    models: &mut ModelCtx,
    emittance: &mut crate::emittance::EmittanceState,
    hide: &[String],
    stats: &mut StreamStats,
    mode: SpawnMode,
    gpu_shadow_offloaded: Option<&[bool]>,
    skip_shapes: Option<&[bool]>,
    force_no_shadows: bool,
    ajar_doors: bool,
) -> bool {
    let scenery = mode == SpawnMode::Scenery;
    // Armour only ever worn (Non-Playable, no world model): its biped model would hang in
    // the air at the reference (the Fort's slave backpacks, #2439; `fnv_world::placed::worn_only`).
    if base.worn_only {
        stats.refs_no_model += 1;
        if scenery {
            return false;
        }
        info!("world: 0x{r:08X} {}: armour only ever worn (Non-Playable, no world model), not drawn on its own", base.edid.as_deref().unwrap_or("?"));
        return false;
    }
    let Some(path) = base.world_model_path() else {
        stats.refs_no_model += 1;
        return false;
    };
    if hide.iter().any(|h| path.contains(h.as_str())) {
        return false;
    }
    if is_drawn_marker(base.form_id, &path) {
        stats.refs_skipped_type += 1;
        *stats.skipped_types.entry("marker".into()).or_default() += 1;
        return false;
    }
    // With the base's alternate textures on the shapes they name (texture-swaps.md §4).
    let Some(model) = models.model_swapped(&path, false, &base.world_alt_textures) else {
        stats.refs_no_model += 1;
        if !scenery && spawn_error_marker(commands, parent, r, rt, models) {
            stats.refs_error_marker += 1;
            // Once per model: a broken mod can place hundreds of one missing model.
            static TOLD: std::sync::Mutex<Option<HashSet<String>>> = std::sync::Mutex::new(None);
            if TOLD.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(HashSet::new).insert(path.clone()) {
                info!("world: 0x{r:08X} {path}: its model did not load; drawn as the error marker (each reference of it)");
            }
        }
        return false;
    };
    // A door that opens in place, a container or terminal timed as one, or an activator
    // with Open/Close or an idle (a radio, a jukebox): the rule script-drawn references
    // are rigged by too (`nvf_play::script_draw::rig_role`, placed_rigs.rs).
    let role = model.rig.as_ref().and_then(|rig| nvf_play::script_draw::rig_role(&base.sig, rig, p.teleport));
    // Every load door with bounds swings as one piece outward while a crossing
    // takes it (`AjarLeaf`, doors.rs) [design, #8227; the owner, 2026-12-15].
    // Bounds are the base record's OBND (`base.bounds`, the same source
    // `fnv_world::doorway::door_frame` is fed in nvf-play), falling back to the
    // prepared model's own bounds for a door record without OBND. No rig is
    // required: a model without one (the Goodsprings house doors) still gets the
    // crack.
    let ajar_leaf = ajar_doors && &base.sig == b"DOOR" && p.teleport && (base.bounds.is_some() || model.bounds.is_some());
    // A sequence only scripts play (PlayGroup Forward, Left, …): its own node hierarchy
    // too, so a script can play it (object_anims.rs).
    let scripted = model.rig.as_ref().is_some_and(|rig| rig.has_script_groups());
    // An item lying in the world (a gun, a hat) keeps its stored pose: the controllers of
    // its own that move parts (a slide, a magazine) are there for the clips of the actor
    // holding it [design; hypothesis: the game leaves them still on the ground,
    // effects-animation-audit.md §3].
    let idle = model.rig.as_ref().and_then(|rig| rig.idle.as_ref()).filter(|c| !(c.only_free_motion() && is_item(&base.sig)));
    // An activator whose model joins its bodies (a swinging trap): its nodes, for its
    // bodies to move once it is let go (swing_traps.rs).
    let jointed = model.jointed && &base.sig == b"ACTI";
    // A destroyed reference drawn with its destruction model (destroyed.rs: not its base
    // object's model) whose bodies are loose parts, a car's hulk: its nodes, for the
    // bodies to move once they fall (wrecks.rs). Any other model in place of the base's
    // passes this test too; wrecks.rs lets the parts fall only when the game has the
    // reference destroyed to that model and physics built its collision from it.
    let wreck = model.loose && p.base.and_then(|b| base_object(world.lo, world.schema, b)).and_then(|b| b.world_model_path()).is_some_and(|m| m != path);
    // A lamp's housing, shade or bulb (or a light's own model): casts no lamp shadows
    // (light_shadows.rs `LightFixture`).
    let fixture = &base.sig == b"LIGH" || crate::light_shadows::is_fixture_model(&path);
    // Drawn only (the full-detail ring): a moveable static's idle alone, nothing else rigged.
    let rigged = |rig: &&nvf_assets::model::Rig| match scenery {
        true => &base.sig == b"MSTT" && rig.idle.is_some() && idle.is_some() && !rig.shapes.is_empty(),
        false => (rig.idle.is_some() && idle.is_some()) || role.is_some() || scripted || jointed || wreck,
    };
    if let Some(rig) = model.rig.as_ref().filter(rigged) {
        // Animated (Idle sequence): its own node hierarchy per reference.
        // "Random Anim Start" bases start their idle at a phase spread by reference
        // (fnv_actor::anims::random_anim_start; animation.md §8).
        let phase = if random_anim_start(world, base.form_id) { crate::actors::clip_phase(r) } else { 0.0 };
        stats.refs_random_start += usize::from(phase > 0.0 && rig.idle.is_some());
        let skip_blocks: Option<HashSet<u32>> = skip_shapes.map(|skip| {
            model
                .shapes
                .iter()
                .enumerate()
                .filter(|(i, _)| skip.get(*i).copied().unwrap_or(false))
                .map(|(_, s)| s.block)
                .collect()
        });
        let shadow_blocks: Option<HashSet<u32>> = gpu_shadow_offloaded.map(|flags| {
            model
                .shapes
                .iter()
                .enumerate()
                .filter(|(i, _)| flags.get(*i).copied().unwrap_or(false))
                .map(|(_, s)| s.block)
                .collect()
        });
        let (root, drawn_pairs, nodes) = rig.spawn_nodes_filtered(
            commands,
            parent,
            Transform::from_matrix(Mat4::from(rt)),
            &path,
            phase,
            skip_blocks.as_ref(),
        );
        let drawn: Vec<Entity> = drawn_pairs.iter().map(|&(e, _)| e).collect();
        commands.entity(root).insert(RefVisual(r));
        for &(e, block) in &drawn_pairs {
            commands.entity(e).insert(RefVisual(r));
            if fixture {
                commands.entity(e).insert(crate::light_shadows::LightFixture);
            }
            if force_no_shadows {
                commands.entity(e).insert(bevy::light::NotShadowCaster);
            } else if shadow_blocks.as_ref().is_some_and(|sb| sb.contains(&block)) {
                commands.entity(e).insert((
                    bevy::light::NotShadowCaster,
                    crate::static_shadows_gpu::GpuStaticShadowCaster,
                ));
            }
        }
        // Drawn only: its idle plays, and that is all (no door, group, emitter, light or
        // node map; `object_anims::publish_poses` leaves it out).
        if scenery {
            for e in std::iter::once(root).chain(drawn.iter().copied()) {
                commands.entity(e).insert(nvf_play::DrawOnly);
            }
            // Still while its ring cell is hidden (full_detail.rs `fade_ring` wakes it).
            commands.entity(root).insert(crate::full_detail::RingDormant);
            stats.shapes += drawn.len();
            stats.refs_drawn += 1;
            stats.refs_animated += 1;
            return !drawn.is_empty();
        }
        // [design] Census while the blend is on (#2661): a rigged STAT's or SCOL's shapes
        // are tracked, never converted.
        commands.entity(root).insert(crate::codemod_visual::ModelExtras::placed(r, &model.extra_data));
        if let Some(census) = blend_census(world, p, r, base, &path, &model, false) {
            for (index, e) in drawn.iter().enumerate() {
                commands.entity(*e).insert(crate::mesh_terrain_blend::BlendCensus { shape: index, ..census.clone() });
            }
        }
        if let Some(role) = role {
            let rigged = crate::placed_rigs::Rigged { role, reference: r, base: base.form_id, model: model.clone(), path: &path, nodes: nodes.clone(), open_by_default: p.open_by_default };
            crate::placed_rigs::attach(commands, root, rigged);
            stats.refs_doors += usize::from(role == nvf_play::script_draw::RigRole::Door);
        }
        if ajar_leaf {
            // A load door rigged for another reason (an idle, script groups): its
            // rig root is the holder, swung as one piece while a crossing takes
            // it (doors.rs). No `Doors` registration, no stats door count; at
            // rest until then. The rest is the root's own transform, as
            // `spawn_nodes` roots it above.
            commands.entity(root).insert(crate::doors::AjarLeaf::new(r, Transform::from_matrix(Mat4::from(rt)), model.handle));
        }
        // Its particle systems and add-on nodes emit from its own nodes.
        if model.particles {
            let start = rig.idle.as_ref().map_or(0.0, |c| phase * (c.stop - c.start));
            commands.entity(root).insert(crate::particles::ModelEmitter::placed_from(path.clone(), r, start));
        }
        for (i, n) in model.nodes.iter().enumerate() {
            if let Some((index, &e)) = n.addon.zip(n.name.as_ref().and_then(|k| nodes.get(k))) {
                crate::particles::place_addon(commands, e, r, &model.nodes, i, index);
            }
        }
        // A light whose model's sequences drive it: the reference's light hangs from the
        // node holding it and takes its keys (lights.rs, docs/spec-notes/model-lights.md).
        if let Some(l) = model.light.as_ref().filter(|_| &base.sig == b"LIGH") {
            let anchor = l.parent.as_ref().and_then(|n| nodes.get(n)).copied().unwrap_or(root);
            commands.entity(root).insert(crate::lights::LightRig { reference: r, anchor });
        }
        if jointed {
            commands.entity(root).insert(crate::swing_traps::TrapRig { form_id: r, path: path.clone(), nodes: nodes.clone() });
        }
        if wreck {
            commands.entity(root).insert(crate::wrecks::WreckRig { form_id: r, path: path.clone(), nodes: nodes.clone(), kind: crate::wrecks::LooseKind::Destroyed });
        }
        if !rig.groups.is_empty() {
            commands.entity(root).insert(crate::object_anims::GroupRig::new(r, model.clone(), &path, nodes.clone()));
            stats.refs_group_rigs += 1;
        }
        // Its nodes by name, for what follows one (`nvf_play::RefNodes`, ui_attach.rs): the
        // map spawn_nodes made, kept rather than dropped here (copied only when a GroupRig
        // took it above, as before).
        commands.entity(root).insert(nvf_play::RefNodes { reference: r, nodes });
        let boards = rig.nodes.iter().skip(1).filter(|n| n.billboard.is_some()).count();
        stats.billboards += boards;
        stats.refs_billboards += usize::from(boards > 0);
        stats.shapes += drawn.len();
        stats.refs_drawn += 1;
        stats.refs_animated += 1;
        return true;
    }
    // A jointed object left posed by its designer (`XRGD`, `nvf_play::clutter_pose`).
    // Whether it poses is decided by `clutter_pose::drawn` (the matching rule and every
    // body on a named node below the model's root), the same condition the collision
    // uses and the same function `nvf_play::script_draw` draws references enabled later
    // with (issue #2339).
    let posed = if scenery { None } else { nvf_play::clutter_pose::drawn(world.lo, &base.sig, r, &path, &model.nodes, || nvf_play::clutter_pose::body_nodes(&models.data, &path)) };
    if let Some(p) = &posed {
        info!("clutter pose: 0x{r:08X} {path} drawn in its stored pose ({} bodies)", p.bodies);
    }
    stats.refs_posed += usize::from(posed.is_some());
    // [design] Census of every STAT and SCOL shape while the blend is on, before any
    // selection (#2661).
    let census = if scenery { None } else { blend_census(world, p, r, base, &path, &model, posed.is_some()) };
    // Shapes below a billboard node go under an entity for it that turns to the camera
    // (#2549: a torch's glow card, else a flat sheet); a posed model stays as posed. Its
    // holder carries the reference's RefVisual, so moving and redrawing it take them along.
    // A load door under FadeAjar (`ajar_leaf`): every shape (billboard boards and
    // damage-stage holders included) hangs under a holder of its own at `rt`,
    // carrying `AjarLeaf`, with its transform relative to the holder (`shape`, or
    // the billboard's `below`), so the whole piece swings outward as one while a
    // crossing takes it and stands exactly as before at rest (doors.rs)
    // [design, #8227; the owner, 2026-12-15].
    let ajar_holder = if ajar_leaf && !scenery {
        let holder = commands.spawn((Transform::from_matrix(Mat4::from(rt)), Visibility::Inherited, RefVisual(r), ChildOf(parent))).id();
        commands.entity(holder).insert(crate::doors::AjarLeaf::new(r, Transform::from_matrix(Mat4::from(rt)), model.handle));
        Some(holder)
    } else {
        None
    };
    let mut boards = nvf_assets::model::BakedBillboards::default();
    for (index, s) in model.shapes.iter().enumerate() {
        if skip_shapes.is_some_and(|skip| skip.get(index).copied().unwrap_or(false)) {
            continue;
        }
        let shape = nvf_play::clutter_pose::shape_transform(posed.as_ref(), s);
        // Under the ajar holder the billboard's above-holder is relative to it:
        // `rt` becomes the identity, the holder carrying `rt` itself.
        let (board_parent, board_rt) = ajar_holder.map_or((parent, rt), |h| (h, Affine3A::IDENTITY));
        let board = match posed.is_none().then_some(scenery) {
            None => None,
            Some(false) => boards.place(commands, board_parent, &model, board_rt, s, RefVisual(r)),
            Some(true) => boards.place(commands, board_parent, &model, board_rt, s, (RefVisual(r), nvf_play::DrawOnly)),
        };
        let (parent, m, billboard) = match board {
            Some((board, below)) => (board, Mat4::from(below), true),
            None => (
                ajar_holder.unwrap_or(parent),
                Mat4::from(if ajar_holder.is_some() { shape } else { rt * shape }),
                false,
            ),
        };
        // External emittance: the reference's XEMI source drives the colour.
        let material = p
            .emittance
            .filter(|_| s.external_emittance)
            .and_then(|x| emittance.material(world, &mut models.materials, &s.material, x))
            .unwrap_or_else(|| s.material.clone());
        // A shape below a damage-stage node: under a holder of its own, shown at its stages
        // only (destroyed.rs); the holder's RefVisual follows the reference's presence.
        let stages = s.node.and_then(|n| nvf_assets::model::damage_stages_of(&model.nodes, n));
        // [design] Morphing meshes are registered independently of rigs (nvf-assets/src/morph.rs).
        // Only shapes without reference or shape reasons may be converted (BlendShape).
        // [design] A shape turned to the camera under a billboard holder (#2549) is counted
        // but never blends, as the backfill (`blend_backfill`) leaves it out.
        let blend = census.as_ref().map(|c| {
            let mut tracked = shape_census(c, index, s, models);
            tracked.reasons |= crate::mesh_terrain_blend::billboard_reason(billboard);
            (tracked, material.clone())
        });
        let e = match stages {
            Some(st) => {
                let holder = commands
                    .spawn((
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        bevy::camera::visibility::NoCpuCulling,
                        RefVisual(r),
                        ChildOf(parent),
                    ))
                    .id();
                if scenery {
                    commands.entity(holder).insert(nvf_play::DrawOnly);
                }
                commands.spawn((Mesh3d(s.mesh.clone()), MeshMaterial3d(material), Transform::from_matrix(m), Visibility::Hidden, crate::destroyed::StagedShape::new(r, st), ChildOf(holder))).id()
            }
            None => commands.spawn((Mesh3d(s.mesh.clone()), MeshMaterial3d(material), Transform::from_matrix(m), RefVisual(r), ChildOf(parent))).id(),
        };
        // In the same command as the spawn: no system sees the entity without its mark.
        if scenery {
            commands.entity(e).insert(nvf_play::DrawOnly);
        }
        if !scenery {
            commands.entity(e).insert(crate::codemod_visual::ModelExtras::placed(r, &model.extra_data));
        }
        #[cfg(any(test, debug_assertions, feature = "dev-aids"))]
        if s.external_emittance && !scenery && !billboard && posed.is_none()
            && crate::room_beam_census::enabled()
            && !models.cache.morphs.ids().any(|id| id == s.mesh.id())
        {
            commands.entity(e).insert(crate::room_beam_census::RaySource::new(r, p.emittance, &path, s.block, rt * shape));
        }
        if let Some((tracked, original)) = blend {
            if tracked.reasons == 0 {
                commands.entity(e).insert(crate::mesh_terrain_blend::BlendShape::new(original));
            }
            commands.entity(e).insert(tracked);
        }
        // A mine's light parts: shown and hidden by its state (`nvf_play::mines`).
        if let Some(l) = nvf_play::mines::MineLight::of(s.name.as_deref(), &s.ancestors).filter(|_| !scenery) {
            commands.entity(e).insert(l);
        }
        if fixture {
            commands.entity(e).insert(crate::light_shadows::LightFixture);
        }
        if force_no_shadows {
            commands.entity(e).insert(bevy::light::NotShadowCaster);
        } else if gpu_shadow_offloaded.is_some_and(|flags| flags.get(index).copied().unwrap_or(false)) {
            commands.entity(e).insert((
                bevy::light::NotShadowCaster,
                crate::static_shadows_gpu::GpuStaticShadowCaster,
            ));
        } else if !scenery
            && matches!(
                &base.sig,
                b"MISC" | b"ALCH" | b"AMMO" | b"BOOK" | b"KEYM" | b"NOTE" | b"INGR" | b"WEAP"
            )
        {
            // Tiny clutter (<18 u world radius for cans/bottles/boxes/books/cutlery, <12 u
            // for small weapons) is sub-texel in directional cascades and bloats CPU shadow
            // visibility walks without contributing visible shadows.
            let min_radius = if &base.sig == b"WEAP" { 12.0 } else { 18.0 };
            if let Some(geom) = s.static_cpu.as_ref() {
                let xform = rt * shape;
                let max_scale = xform
                    .matrix3
                    .x_axis
                    .length()
                    .max(xform.matrix3.y_axis.length())
                    .max(xform.matrix3.z_axis.length());
                if geom.radius * max_scale < min_radius {
                    commands.entity(e).insert(bevy::light::NotShadowCaster);
                }
            }
        }
        stats.shapes += 1;
    }
    stats.billboards += boards.len();
    stats.refs_billboards += usize::from(!boards.is_empty());
    if !scenery {
        // Under the ajar holder its emitters hang at the identity, relative to it.
        match ajar_holder {
            Some(holder) => spawn_emitters(commands, holder, r, &model, &path, Affine3A::IDENTITY),
            None => spawn_emitters(commands, parent, r, &model, &path, rt),
        }
    }
    // A model without shapes draws nothing (counted as drawn by the loaded cells, as
    // before; not by the full-detail ring).
    stats.refs_drawn += usize::from(!scenery || !model.shapes.is_empty());
    !model.shapes.is_empty()
}

/// [design] The mesh terrain blend's census of a STAT or SCOL reference (#2661;
/// mesh_terrain_blend.rs) while the blend is on: its reference reasons from the actual
/// spawn path and prepared model, before any selection; `None` while the blend is off or
/// for another record type. Record presence follows fnv-game/src/data.rs (DEST); no
/// asset-name selection. The shape index and shape reasons are the caller's.
fn blend_census(world: &WorldData, p: &Placement, r: u32, base: &BaseObject, path: &str, model: &PreparedModel, posed: bool) -> Option<crate::mesh_terrain_blend::BlendCensus> {
    if !crate::mesh_terrain_blend::recording() {
        return None;
    }
    census_of(world, p, r, base, path, model, posed)
}

/// [`blend_census`] whether or not the blend records spawns now (the backfill's).
fn census_of(world: &WorldData, p: &Placement, r: u32, base: &BaseObject, path: &str, model: &PreparedModel, posed: bool) -> Option<crate::mesh_terrain_blend::BlendCensus> {
    let base_type = crate::mesh_terrain_blend::BaseType::of(&base.sig)?;
    let exterior = world.index.refs.get(&r).and_then(|r| world.index.cells.get(&r.cell))
        .is_some_and(|c| !c.is_interior() && c.world == Some(world.world));
    let destructible = fnv_world::fields::winner(world.lo, base.form_id)
        .and_then(|(pi, record)| fnv_world::fields::Fields::new(record, pi, world.schema).ok())
        .is_some_and(|f| f.raw(b"DEST").is_some());
    let facts = crate::mesh_terrain_blend::ReferenceFacts {
        exterior,
        rigged: model.rig.is_some() || model.skinned != 0,
        particles: model.particles,
        posed: model.jointed || model.loose || posed,
        damage_stages: model.nodes.iter().any(|n| n.damage_stages.is_some()),
        destructible,
        distant: p.imposter,
    };
    Some(crate::mesh_terrain_blend::BlendCensus {
        reference: r,
        base: base.form_id,
        base_type,
        model: path.into(),
        shape: 0,
        reasons: crate::mesh_terrain_blend::reference_reasons(facts),
    })
}

/// [design] Shape `index` of a reference's census: its shape reasons (external emittance,
/// a registered morph mesh, nvf-assets/src/morph.rs) added to the reference's.
fn shape_census(c: &crate::mesh_terrain_blend::BlendCensus, index: usize, s: &nvf_assets::model::PreparedShape, models: &ModelCtx) -> crate::mesh_terrain_blend::BlendCensus {
    let morph = models.cache.morphs.ids().any(|id| id == s.mesh.id());
    let reasons = c.reasons | crate::mesh_terrain_blend::shape_reasons(s.external_emittance, morph);
    crate::mesh_terrain_blend::BlendCensus { shape: index, reasons, ..c.clone() }
}

/// The shapes drawn while the blend was off: no census yet, the ordinary material on.
type Untracked<'w, 's> = Query<'w, 's, (Entity, &'static RefVisual, &'static Mesh3d, &'static MeshMaterial3d<NifMaterial>, &'static ChildOf), Without<crate::mesh_terrain_blend::BlendCensus>>;

/// [design] The blend turned on while cells were drawn (#2661, the settings row): the
/// census and selection of every STAT and SCOL shape already drawn directly under a cell
/// as `spawn_model` draws a static one, once per switch (`BlendState::shapes_pending`).
/// The same rules as at spawn: the reference's placement, base (a destroyed reference's
/// replacement model, destroyed.rs), prepared model and stored pose decide its reasons
/// ([`census_of`]); a shape is matched to its model's shape by its mesh, which gives its
/// index and shape reasons ([`shape_census`]); the material it draws with now is its
/// source. Shapes under a rig's nodes (animated models), under a damage stage's holder,
/// under a billboard holder (#2549) or drawn as an imposter have no cell for a parent and
/// are left out; those can never blend anyway.
pub(crate) fn blend_backfill(
    mut commands: Commands,
    world: Res<WorldData>,
    streamer: Res<Streamer>,
    mut state: ResMut<crate::mesh_terrain_blend::BlendState>,
    mut models: ModelCtx,
    shapes: Untracked,
    cells: Query<(), With<CellEntity>>,
) {
    if !std::mem::take(&mut state.shapes_pending) {
        return;
    }
    let mut by_ref = HashMap::<u32, Vec<_>>::new();
    for (e, r, mesh, material, parent) in &shapes {
        if cells.contains(parent.parent()) {
            by_ref.entry(r.0).or_default().push((e, &mesh.0, &material.0));
        }
    }
    let (mut tracked, mut convertible) = (0, 0);
    for (r, drawn) in by_ref {
        let Some(p) = world.index.placement(world.lo, world.schema, r) else { continue };
        let Some(base) = p.base.and_then(|b| base_object(world.lo, world.schema, b)) else { continue };
        if crate::mesh_terrain_blend::BaseType::of(&base.sig).is_none() {
            continue;
        }
        let base = match streamer.model_overrides.get(&r) {
            Some(m) => base_object_with_model(base, m),
            None => base,
        };
        let Some(path) = base.world_model_path() else { continue };
        let Some(model) = models.model_swapped(&path, false, &base.world_alt_textures) else { continue };
        let posed = nvf_play::clutter_pose::drawn(world.lo, &base.sig, r, &path, &model.nodes, || nvf_play::clutter_pose::body_nodes(&models.data, &path)).is_some();
        let Some(census) = census_of(&world, &p, r, &base, &path, &model, posed) else { continue };
        for (e, mesh, material) in drawn {
            let Some((index, s)) = model.shapes.iter().enumerate().find(|(_, s)| &s.mesh == mesh) else { continue };
            let shape = shape_census(&census, index, s, &models);
            if shape.reasons == 0 {
                commands.entity(e).try_insert(crate::mesh_terrain_blend::BlendShape::new(material.clone()));
                convertible += 1;
            }
            commands.entity(e).try_insert(shape);
            tracked += 1;
        }
    }
    info!("mesh terrain blend: backfill tracked-shapes={tracked} convertible-shapes={convertible}");
}

/// A placed model's own particle systems (a fire's flames: Gomorrah's roof,
/// `nvfiregomorrah01.nif`) and its add-on nodes (`BSValueNode`, the ADDN fire beside
/// them): emitted from a holder at the reference with its nodes below it, which a
/// static model's baked shapes do not have. Under `RefVisual(r)`, so a disabled
/// reference does not burn (`particles::emit`).
pub(crate) fn spawn_emitters(commands: &mut Commands, parent: Entity, r: u32, model: &PreparedModel, path: &str, rt: Affine3A) {
    let addons = model.nodes.iter().any(|n| n.addon.is_some());
    if !model.particles && !addons {
        return;
    }
    let holder = commands
        .spawn((
            Transform::from_matrix(Mat4::from(rt)),
            Visibility::Inherited,
            bevy::camera::visibility::NoCpuCulling,
            RefVisual(r),
            ChildOf(parent),
        ))
        .id();
    if model.particles {
        commands.entity(holder).insert(crate::particles::ModelEmitter::placed(path, r));
    }
    if !addons {
        return;
    }
    let nodes: Vec<Entity> = model
        .nodes
        .iter()
        .map(|n| {
            commands
                .spawn((
                    Transform::from_matrix(Mat4::from(n.local)),
                    Visibility::Inherited,
                    bevy::camera::visibility::NoCpuCulling,
                ))
                .id()
        })
        .collect();
    for (i, (n, &e)) in model.nodes.iter().zip(&nodes).enumerate() {
        commands.entity(n.parent.map_or(holder, |p| nodes[p])).add_child(e);
        if let Some(index) = n.addon {
            crate::particles::place_addon(commands, e, r, &model.nodes, i, index);
        }
    }
}

/// Whether a base record type is an item a reference can pick up.
pub(crate) fn is_item(sig: &[u8; 4]) -> bool {
    matches!(sig, b"WEAP" | b"ARMO" | b"AMMO" | b"MISC" | b"ALCH" | b"BOOK" | b"KEYM" | b"NOTE" | b"IMOD" | b"CHIP" | b"CMNY" | b"CCRD")
}

/// Whether base form `fid` has the "Random Anim Start" record flag (fnv_actor::anims).
fn random_anim_start(world: &WorldData, fid: u32) -> bool {
    let Some(d) = world.lo.index.get(&fid).and_then(|d| d.last()) else { return false };
    let h = &world.lo.records[d.plugin as usize][d.ordinal as usize].header;
    fnv_actor::anims::random_anim_start(&h.sig, h.flags)
}

/// A reference not enabled at the start of a game: an NPC or creature is spawned
/// hidden, and a light's light source hidden under a `RefVisual` holder, so that
/// `RefVisual` sync shows them when a script enables the reference (actors.rs
/// `SpawnedDisabled`; docs/design/layer5-play.md §4). The light's model is drawn by
/// nvf-play's `script_draw.rs` when enabled.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_dormant(
    commands: &mut Commands,
    cell_e: Entity,
    world: &WorldData,
    p: &Placement,
    r: u32,
    to_cell: Affine3A,
    models: &mut ModelCtx,
    actors: &mut Option<ActorDraw<'_, '_>>,
    light_scale: f32,
    emittance: &mut crate::emittance::EmittanceState,
    stats: &mut StreamStats,
    waiting: Option<&mut Vec<WaitingActor>>,
) {
    let Some(base) = p.base.and_then(|b| base_object(world.lo, world.schema, b)) else { return };
    let rt = to_cell * ref_affine(p);
    match (&base.sig, actors.as_mut()) {
        (b"NPC_" | b"CREA", Some((aw, parts, sim, ahead))) => {
            let w = WaitingActor { cell: cell_e, rt, at: Vec3::from_array(p.position), reference: r, base: base.form_id, creature: &base.sig == b"CREA", hidden: true };
            spawn_or_wait(commands, w, aw, *sim, ahead, &mut ActorCtx { cache: parts, models }, waiting, &mut stats.actors);
        }
        (b"LIGH", _) => {
            let holder = commands
                .spawn((
                    Transform::IDENTITY,
                    Visibility::Inherited,
                    bevy::camera::visibility::NoCpuCulling,
                    RefVisual(r),
                    ChildOf(cell_e),
                ))
                .id();
            if let Some(light) = crate::lights::spawn_light(commands, holder, world, base.form_id, base.model.as_deref(), models, rt, light_scale, p, emittance) {
                crate::actors::spawn_hidden(commands, holder, r);
                if light.emitting { stats.lights_hidden += 1; }
            } else {
                commands.entity(holder).despawn();
            }
        }
        _ => {}
    }
}

/// Draw a placed actor or creature of a loaded cell (`actors::spawn`, `spawn_creature`),
/// or with `waiting` put it there when its parts are still to be read on a worker thread
/// (`readahead::ready_to_draw`) [engineering choice: it appears a few frames after its cell,
/// at the edge of the loaded cells, instead of stalling the frame]. Whether it was drawn
/// or put to wait.
#[allow(clippy::too_many_arguments)]
fn spawn_or_wait(
    commands: &mut Commands,
    w: WaitingActor,
    aw: &crate::actors::ActorWorld,
    sim: Option<&fnv_sim::World<'_>>,
    ahead: &mut crate::readahead::ReadAhead,
    ctx: &mut ActorCtx,
    waiting: Option<&mut Vec<WaitingActor>>,
    stats: &mut crate::actors::ActorStats,
) -> bool {
    if let Some(waiting) = waiting {
        if !crate::readahead::ready_to_draw(aw, sim, ctx, ahead, w.reference, w.base, w.creature) {
            waiting.push(w);
            return true;
        }
    }
    crate::readahead::clocked(|| {
        if w.creature {
            crate::actors::spawn_creature(commands, w.cell, w.rt, w.reference, w.base, aw, ctx, stats, w.hidden)
        } else {
            crate::actors::spawn(commands, w.cell, w.rt, w.at, w.reference, w.base, aw, sim, ctx, stats, w.hidden)
        }
    })
}

/// Draw the placed actors waiting for their parts ([`Streamer::waiting`]) whose parts
/// are in, the staged place's too (#5771); those of cells gone since are dropped.
#[allow(clippy::too_many_arguments)]
pub fn draw_waiting_actors(
    mut commands: Commands,
    mut streamer: ResMut<Streamer>,
    staged: Option<ResMut<StagedStreamer>>,
    actor_world: Option<Res<crate::actors::ActorWorld>>,
    mut ahead: ResMut<crate::readahead::ReadAhead>,
    sim: Option<Res<nvf_play::sim::SimState>>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
) {
    let _probe = crate::profile::ProbeScope::enter("upd::waiting_actors");
    let mut staged = staged.filter(|s| !s.0.waiting.is_empty());
    if streamer.waiting.is_empty() && staged.is_none() {
        return;
    }
    let Some(aw) = actor_world.as_deref() else { return };
    let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
    for (is_primary, s) in std::iter::once((true, &mut *streamer)).chain(staged.as_deref_mut().map(|s| (false, &mut s.0))) {
        let before = (s.stats.actors.equipment_spawns, s.stats.actors.record_spawns);
        let deadline = if is_primary && s.interior.is_some() {
            let Some(deadline) = s.ahead.interior_deadline.take() else { continue };
            Some(deadline)
        } else {
            None
        };
        let mut candidates = std::mem::take(&mut s.waiting).into_iter();
        let mut admitted = false;
        while let Some(w) = candidates.next() {
            // Even an exhausted reference slice must admit the first ready actor.
            if admitted && deadline.is_some_and(|until| std::time::Instant::now() >= until) {
                s.waiting.push(w);
                s.waiting.extend(candidates);
                break;
            }
            if !s.loaded.values().any(|&e| e == w.cell) {
                if s.interior.is_some() && s.spawning.get(&INTERIOR_KEY).is_some_and(|spawn| spawn.entity == w.cell) {
                    s.waiting.push(w);
                }
                continue;
            }
            if !crate::readahead::ready_to_draw(aw, sim.as_deref().map(|s| &s.world), &mut ctx, &mut ahead, w.reference, w.base, w.creature) {
                s.waiting.push(w);
                continue;
            }
            admitted |= spawn_or_wait(&mut commands, w, aw, sim.as_deref().map(|s| &s.world), &mut ahead, &mut ctx, None, &mut s.stats.actors);
        }
        if is_primary && s.interior.is_some() {
            s.settled = interior_settled(s.loaded.get(&INTERIOR_KEY).copied(), s.waiting.iter().map(|actor| actor.cell));
        }
        crate::profile::actor_spawns(s.stats.actors.equipment_spawns - before.0, s.stats.actors.record_spawns - before.1);
    }
}

/// Water surface of a cell: exterior cells flagged "has water" get a plane at XCLW, or at
/// the worldspace's default water height when XCLW is absent or the 3.4e38 sentinel
/// [hypothesis, world.md §1]; the water type is CELL XCWT, else the worldspace's NAM2.
/// An interior's XCLW draws nothing: its water is the placed water references
/// [hypothesis, #8305, world.md §8 "Interior XCLW is not water": the original swims only
/// in placed water indoors (physics.md §6.6), and Point Lookout's Bog Entrance, whose
/// placed swamp water lies at its XCLW, showed the plane as a dark sheet over the cave
/// path where the floor dips below it].
fn spawn_water(
    commands: &mut Commands,
    cell_e: Entity,
    world: &WorldData,
    c: &fnv_world::Cell,
    models: &mut ModelCtx,
    water: &mut WaterCtx,
    stats: &mut StreamStats,
) {
    if !c.has_water() {
        return;
    }
    if c.is_interior() {
        if c.water_surface(None).is_some() {
            info!("water: interior {:08X}: its XCLW plane is not drawn (the placed water is its water)", c.form_id);
        }
        return;
    }
    // A worldspace missing from the index (not expected): the cell's own XCLW and XCWT.
    let ws = world.index.worldspaces.get(&world.world);
    // The same surface the physics swims in (`Cell::water_surface`, physics.md §6.6).
    let Some(height) = c.water_surface(ws.and_then(|w| w.default_water_height)) else { return };
    let Some(wid) = c.water_type.or(ws.and_then(|w| w.water)) else { return };
    let Some(mat) = water_material(world, wid, true, false, c.grid.map(|grid| cell_water_center(grid, height)), models, water) else { return };
    let s = CELL_SIZE;
    let mesh = water.plane(&mut models.meshes);
    commands.entity(cell_e).with_child((
        Mesh3d(mesh),
        MeshMaterial3d(mat),
        Transform::from_xyz(s / 2.0, s / 2.0, height),
        bevy::camera::visibility::RenderLayers::layer(crate::reflection::WATER_LAYER),
        bevy::light::NotShadowCaster,
    ));
    stats.water_planes += 1;
}

/// Billboard quad mesh and material for a TREE base (cached per base).
pub(crate) fn billboard(world: &WorldData, tree: u32, models: &mut ModelCtx) -> Option<(Handle<Mesh>, Handle<NifMaterial>)> {
    if let Some(b) = models.cache.billboard(tree) {
        return b;
    }
    let made = (|| {
        let ([w, h], tex) = fnv_world::placed::tree_billboard(world.lo, world.schema, tree)?;
        let a = &mut *models;
        let image = a.textures.get(&tex, true, &a.data, &mut a.images, a.formats.as_deref())?;
        let hw = w / 2.0;
        // One vertical quad in the local YZ plane facing +X, bottom at z = 0 (game space);
        // `face_billboards` turns +X towards the camera. Normals point up, so the
        // pre-shaded billboard picture is lit like the ground under it rather than
        // darkening when seen against the sun [hypothesis: chosen by eye].
        // Counter-clockwise seen from +X (local +Y is to the viewer's right), so the front
        // face is the one shown: double-sided materials flip the normal on back faces.
        let pos = vec![[0.0, -hw, 0.0], [0.0, hw, 0.0], [0.0, hw, h], [0.0, -hw, h]];
        let nor = vec![[0.0, 0.0, 1.0]; 4];
        let uv = vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nor);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
        mesh.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2, 0, 2, 3]));
        let mat = a.materials.add(nif_material(StandardMaterial {
            base_color_texture: Some(image),
            alpha_mode: AlphaMode::Mask(0.5),
            double_sided: true,
            cull_mode: None,
            perceptual_roughness: 0.9,
            ..default()
        }));
        Some((a.meshes.add(mesh), mat))
    })();
    models.cache.set_billboard(tree, made.clone());
    made
}

/// The game's own marker for a model it could not load: a big red sign with an
/// exclamation mark [observed: owner's screenshot of the original with a mod's model
/// missing; observed: `meshes\marker_error.nif` in Fallout - Meshes.bsa, one unlit
/// shape; hypothesis: the original draws this file in the missing model's place].
pub const ERROR_MARKER: &str = "meshes\\marker_error.nif";

/// Draw [`ERROR_MARKER`] where reference `r`'s model would be (its transform `rt` in
/// `parent`'s space), so a broken mod shows where it is broken; whether it was drawn
/// (the marker itself can be missing from a stripped install).
fn spawn_error_marker(commands: &mut Commands, parent: Entity, r: u32, rt: Affine3A, models: &mut ModelCtx) -> bool {
    let Some(marker) = models.model(ERROR_MARKER) else { return false };
    for s in &marker.shapes {
        let m = Mat4::from(rt * s.transform);
        commands.spawn((Mesh3d(s.mesh.clone()), MeshMaterial3d(s.material.clone()), Transform::from_matrix(m), RefVisual(r), ChildOf(parent)));
    }
    true
}

fn base_type_name(b: Option<&BaseObject>) -> String {
    b.map_or("none".into(), |b| String::from_utf8_lossy(&b.sig).into_owned())
}

/// The base forms SetInternalMarker changed (`fnv_extender::nvse_jip12`): drawn (false) or
/// not (true), for the references drawn from then on. Kept here, filled by
/// [`script_markers`], because every drawing path reads [`spawn_model`]'s marker test.
static SCRIPT_MARKERS: std::sync::RwLock<std::collections::BTreeMap<u32, bool>> = std::sync::RwLock::new(std::collections::BTreeMap::new());

/// Moved on each time [`SCRIPT_MARKERS`] changes, for what keeps lists classified by
/// [`is_drawn_marker`] (distant_lights.rs) to list them again.
static SCRIPT_MARKERS_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many times the scripts' marker changes changed (0 at the start).
pub fn script_markers_generation() -> u64 {
    SCRIPT_MARKERS_GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

/// Whether the base `base` with model `path` is an editor marker, not drawn (a script's
/// SetInternalMarker first): [`spawn_model`]'s test, for callers that decide before it.
pub fn is_drawn_marker(base: u32, path: &str) -> bool {
    script_marker(base).unwrap_or_else(|| is_marker(path))
}

fn script_marker(base: u32) -> Option<bool> {
    SCRIPT_MARKERS.read().ok()?.get(&base).copied()
}

/// Take the scripts' marker changes from the game when they change.
pub fn script_markers(script: Option<Res<nvf_play::script::ScriptState>>) {
    let Some(g) = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game) else { return };
    let changes = g.internal_marker_changes();
    let same = SCRIPT_MARKERS.read().is_ok_and(|m| m.len() == changes.len() && m.iter().all(|(k, v)| changes.get(&fnv_sim::FormId(*k)) == Some(v)));
    if !same {
        if let Ok(mut m) = SCRIPT_MARKERS.write() {
            *m = changes.iter().map(|(k, v)| (k.0, *v)).collect();
            // Moved on while the write lock is held: a reader that sees the new generation
            // reads the new markers.
            SCRIPT_MARKERS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            info!("render: {} base form(s) made markers or drawn by a script (SetInternalMarker)", m.len());
        }
    }
}

/// Whether a placed reference is drawn with its cell: not an imposter (drawn by the regions
/// the camera is in, imposters.rs) and not a primitive (a trigger volume, room bounds, a
/// portal: seen only in the editor, even where its activator was copied from one with a
/// model, level-design.md §4.1). Every drawing path asks this.
pub fn drawn_with_cell(p: &Placement) -> bool {
    !p.imposter && p.draws_base_model()
}

/// Editor-only marker meshes [hypothesis: the game hides them; models named marker*].
fn is_marker(path: &str) -> bool {
    let file = path.rsplit('\\').next().unwrap_or(path);
    file.starts_with("marker") || path.contains("\\markers\\")
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn covered_interior_admits_one_ready_actor_even_when_its_reference_slice_is_spent() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::outfits::tests::{asset_fixture, empty_world_data, OTHER};
        use nvf_play::loading::Loading;

        let (mut app, _files) = asset_fixture();
        app.world_mut().resource_mut::<crate::actors::ActorWorld>().pose = crate::actors::ActorPose::Bind;
        app.insert_resource(empty_world_data())
            .insert_resource(crate::terrain::TerrainSettings { tile: 256.0 })
            .insert_resource(crate::grass::GrassConfig {
                enabled: false, fade_start: 0.0, fade_range: 0.0, light: (1.0, 1.0), generate: default(),
            })
            .insert_resource(Loading::starting_for_test(false))
            .init_resource::<crate::terrain::TerrainCache>()
            .init_resource::<Assets<crate::terrain::TerrainMaterial>>()
            .init_resource::<crate::water::WaterCache>()
            .init_resource::<Assets<crate::water::WaterMaterial>>()
            .init_resource::<Assets<bevy::render::storage::ShaderBuffer>>()
            .init_resource::<crate::tree::TreeCache>()
            .init_resource::<Assets<crate::tree::LeafMaterial>>()
            .init_resource::<Assets<crate::tree::BarkMaterial>>()
            .init_resource::<crate::grass::GrassCache>()
            .insert_resource(crate::grass_gpu::GrassGpuState::new(Handle::default(), Handle::default()))
            .init_resource::<Assets<crate::grass::GrassMaterial>>()
            .init_resource::<crate::grass::GrassBurn>()
            .init_resource::<crate::emittance::EmittanceState>()
            .init_resource::<crate::readahead::ReadAhead>()
            .init_resource::<crate::stream_pace::StreamPace>()
            .init_resource::<crate::pipeline_gate::PipelineGate>()
            .init_resource::<nvf_play::seamless::RenderWait>()
            .init_resource::<Time>();

        let w = app.world_mut();
        w.spawn(WorldRoot);
        w.spawn((Camera3d::default(), crate::fly::FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }));
        let cell = w.spawn_empty().id();
        let mut streamer = crate::sky::cartographer_live_tests::test_streamer(Some(1));
        streamer.settled = false;
        streamer.spawning.insert(INTERIOR_KEY, CellSpawn {
            entity: cell, refs: Vec::new(), next: 0, origin: Vec3::ZERO,
            ms: 0.0, frames: 1, start: None, grass: None,
            active_batch_items: Vec::new(), active_batch_task: None,
        });
        let references = [0x101, 0x102, 0x103];
        streamer.waiting = references.into_iter().map(|reference| WaitingActor {
            cell, rt: Affine3A::IDENTITY, at: Vec3::ZERO, reference,
            base: OTHER.0, creature: false, hidden: false,
        }).collect();
        w.insert_resource(streamer);

        // Set the read-ahead system's covered-frame policy, as on a preceding update.
        w.run_system_once(crate::readahead::read_ahead).unwrap();
        // Prepare the actual readiness plan, including parts that a bind-pose draw
        // would skip. Verify that these actors could all be admitted this frame.
        w.run_system_once(move |aw: Res<crate::actors::ActorWorld>, mut ahead: ResMut<crate::readahead::ReadAhead>, mut parts: ResMut<ActorParts>, mut models: ModelCtx| {
            let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
            for reference in references {
                let plan = crate::readahead::actor_plan(&aw, None, reference, OTHER.0, false).unwrap();
                assert!(ctx.skeleton(&plan.skeleton).is_some());
                for part in &plan.parts {
                    let _ = ctx.part(part);
                }
                assert!(crate::readahead::ready_to_draw(&aw, None, &mut ctx, &mut ahead, reference, OTHER.0, false));
            }
        }).unwrap();
        w.run_system_once(stream).unwrap();
        assert_eq!(w.resource::<Streamer>().loaded[&INTERIOR_KEY], cell);
        // Deterministically consume the rest of the shared slice before actor work.
        w.resource_mut::<Streamer>().ahead.interior_deadline = Some(std::time::Instant::now());
        w.run_system_once(draw_waiting_actors).unwrap();
        w.run_system_once(loading_gate).unwrap();
        assert_eq!(w.resource::<Streamer>().waiting.iter().map(|a| a.reference).collect::<Vec<_>>(), references[1..]);
        assert_eq!(w.resource::<Streamer>().stats.actors.record_spawns, 1);
        assert!(w.resource::<Loading>().starting() && w.resource::<Loading>().render_busy);

        for admitted in 2..=references.len() {
            w.run_system_once(stream).unwrap();
            w.resource_mut::<Streamer>().ahead.interior_deadline = Some(std::time::Instant::now());
            w.run_system_once(draw_waiting_actors).unwrap();
            w.run_system_once(loading_gate).unwrap();
            assert_eq!(w.resource::<Streamer>().stats.actors.record_spawns, admitted);
        }
        let streamer = w.resource::<Streamer>();
        assert!(streamer.waiting.is_empty() && streamer.settled);
        assert_eq!(streamer.stats.actors.record_spawns, references.len());
        assert!(!w.resource::<Loading>().render_busy);
    }

    #[test]
    fn interior_cover_waits_for_the_loaded_cell_and_its_actors() {
        let mut world = World::new();
        let current = world.spawn_empty().id();
        let previous = world.spawn_empty().id();
        assert!(!interior_settled(None, std::iter::empty()));
        assert!(!interior_settled(Some(current), [previous, current].into_iter()));
        assert!(interior_settled(Some(current), std::iter::once(previous)));
    }

    #[test]
    fn same_grid_read_ahead_is_invalidated_on_world_switch() {
        let grid = (-1, -6);
        let mut ahead = ReadAhead { world: 1, ..Default::default() };
        ahead.listed.insert(grid, CellAhead { models: Vec::new(), terrain: None, ready: true, warm: None });
        ahead.waiting.insert(grid, 1.0);
        ahead.switch_world(1);
        assert!(ahead.listed.contains_key(&grid));
        ahead.switch_world(2);
        assert_eq!(ahead.world, 2);
        assert!(ahead.listed.is_empty());
        assert!(ahead.waiting.is_empty());
    }

    #[test]
    fn an_expired_spawn_slice_leaves_references_for_the_next_frame() {
        let mut next = 1;
        let refs = [7, 8, 9];
        let mut drawn = Vec::new();
        spawn_until(&refs, &mut next, Some(std::time::Instant::now()), |r| drawn.push(r));
        assert_eq!(next, 1);
        assert!(drawn.is_empty());
        spawn_until(&refs, &mut next, None, |r| drawn.push(r));
        assert_eq!(next, refs.len());
        assert_eq!(drawn, [8, 9]);
    }

    use super::*;

    /// #7331: a screen still compiling restarts its pipeline cap whenever a pipeline is made
    /// (fewer busy than the frame before), on every platform; more asked, or none made, does not.
    #[test]
    fn pipeline_progress_is_a_pipeline_made_while_a_screen_is_up() {
        let mut last = None;
        assert!(!pipeline_progress(&mut last, 0, true), "the first count is the start, not progress");
        assert!(!pipeline_progress(&mut last, 101, true), "asked");
        assert!(pipeline_progress(&mut last, 90, true), "made");
        assert!(!pipeline_progress(&mut last, 90, true), "standing still");
        assert!(!pipeline_progress(&mut last, 120, true), "more asked");
        assert!(pipeline_progress(&mut last, 95, true), "made again, though more than at the fewest");
        assert!(!pipeline_progress(&mut last, 0, false), "no screen: nothing to restart");
        assert_eq!(last, None, "and the next screen starts its own count");
        assert!(!pipeline_progress(&mut last, 40, true));
        assert!(pipeline_progress(&mut last, 0, true));
    }

    /// A synthetic placed reference with the two drawing flags; no game data.
    pub(crate) fn flagged_placement(imposter: bool, primitive: bool) -> Placement {
        Placement {
            form_id: 0x100, sig: *b"REFR", flags: 0, base: Some(0x200), position: [0.0; 3], rotation: [0.0; 3], scale: 1.0,
            enable_parent: None, open_by_default: false, teleport: false, emittance: None, imposter, primitive,
        }
    }

    /// The ring's `classify_ref` takes "drawn with its cell" from `drawn_with_cell`, the
    /// rule every drawing path shares: a reference that rule turns away is an imposter or
    /// a primitive (an imposter first, `enabled` never asked), one it keeps goes on to the
    /// enabled and record-type tests.
    #[test]
    fn classify_ref_shares_drawn_with_cell() {
        let stat = BaseObject {
            form_id: 0x200, sig: *b"STAT", edid: None, model: Some("synthetic.nif".into()), world_model: None, world_alt_textures: vec![], worn_only: false, flags: 0, bounds: None,
        };
        for (imposter, primitive, want) in [
            (true, false, RefKind::Imposter),
            (true, true, RefKind::Imposter),
            (false, true, RefKind::Primitive),
            (false, false, RefKind::Drawn { light: false, how: DrawnAs::Model }),
        ] {
            let p = flagged_placement(imposter, primitive);
            let mut asked = false;
            let kind = classify_ref(&p, Some(&stat), || {
                asked = true;
                true
            });
            assert_eq!(kind, want, "imposter {imposter}, primitive {primitive}");
            assert_eq!(asked, drawn_with_cell(&p), "enabled is asked exactly for the references drawn with their cell");
            assert_eq!(drawn_with_cell(&p), !matches!(kind, RefKind::Imposter | RefKind::Primitive));
        }
    }

    #[test]
    fn spaces() {
        let t = game_to_bevy();
        let g = Vec3::new(1.0, 2.0, 3.0);
        let b = t.transform_point(g);
        assert!((bevy_to_game(b) - g).length() < 1e-5);
        // Game up (z) is Bevy up (y).
        assert!((t.transform_point(Vec3::Z) - Vec3::Y).length() < 1e-5);
    }

    /// A cell not ready: in play it waits `MAX_WAIT_SECS`; before the start square is in it
    /// is drawn at once, unless under the start's or a travel's screen with the pool wait on,
    /// where it waits for the read pool while the pool finishes work, or up to
    /// `MAX_WAIT_SECS` in all with the test aid `NVF_STREAM_POOL_WAIT=0`.
    #[test]
    fn cells_wait_for_the_read_pool_under_a_loading_screen_only() {
        let wait = |total: f64, idle: f64| Some(PoolWait { total, idle, by_progress: true });
        let before = |total: f64| Some(PoolWait { total, idle: total, by_progress: false });
        assert!(!wait_over(true, 0.5, None));
        assert!(wait_over(true, MAX_WAIT_SECS, None));
        // In play the pool wait plays no part.
        assert!(!wait_over(true, 0.5, wait(9.0, 9.0)));
        // Behind a screen with no pool wait (NVF_START_POOL_PREP=0, no screen): at once.
        assert!(wait_over(false, 0.0, None));
        // With the aid off: up to MAX_WAIT_SECS in all, as before.
        assert!(!wait_over(false, 0.0, before(0.0)));
        assert!(!wait_over(false, 0.0, before(MAX_WAIT_SECS - 0.01)));
        assert!(wait_over(false, 0.0, before(MAX_WAIT_SECS)));
        // Past MAX_WAIT_SECS in all while the pool keeps finishing work, still waiting...
        assert!(!wait_over(false, 0.0, wait(MAX_WAIT_SECS * 4.0, 0.2)));
        assert!(!wait_over(false, 0.0, wait(POOL_WAIT_CAP_SECS - 0.01, MAX_WAIT_SECS - 0.01)));
        // ...drawn once it stalls, or at the cap.
        assert!(wait_over(false, 0.0, wait(2.0, MAX_WAIT_SECS)));
        assert!(wait_over(false, 0.0, wait(POOL_WAIT_CAP_SECS, 0.0)));
    }

    /// The pool's wait clock restarts each time it finishes work, and not otherwise;
    /// the total counts from the first cell asked for.
    #[test]
    fn the_pool_wait_counts_from_the_pools_last_finished_work() {
        let mut s = StartPrep::default();
        let t0 = std::time::Instant::now();
        let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
        assert_eq!(s.pool_wait(t0, 7, true), PoolWait { total: 0.0, idle: 0.0, by_progress: true });
        let w = s.pool_wait(at(1000), 7, true);
        assert!((w.total - 1.0).abs() < 1e-9 && (w.idle - 1.0).abs() < 1e-9, "{w:?}");
        // Work finished: idle again from here.
        let w = s.pool_wait(at(1400), 9, true);
        assert!((w.total - 1.4).abs() < 1e-9 && w.idle == 0.0, "{w:?}");
        let w = s.pool_wait(at(3000), 9, true);
        assert!((w.idle - 1.6).abs() < 1e-9 && w.over(), "stalled for more than MAX_WAIT_SECS: {w:?}");
        assert!(s.pool_wait(at(3000), 9, false).over(), "with the aid off: MAX_WAIT_SECS in all");
        assert!(!s.pool_wait(at(1000), 9, false).over());
    }

    /// A travel's cells wait for the read pool behind its screen (a travel under the
    /// start's included), not in play nor with the aid off; each travel counts anew and logs
    /// its own line once.
    #[test]
    fn a_travels_cells_wait_for_the_read_pool_and_are_counted_apart() {
        assert!(travel_pool_cells(true, true));
        assert!(!travel_pool_cells(false, true), "NVF_STREAM_POOL_WAIT=0");
        assert!(!travel_pool_cells(true, false), "in play or under the start's screen alone");
        let mut ahead = ReadAhead::default();
        assert_eq!(ahead.travel.travel_line(), None, "no travel cell counted");
        let t0 = std::time::Instant::now();
        ahead.screen(false).pool_wait(t0, 0, true);
        ahead.screen(false).drawn(true);
        ahead.screen(false).drawn(false);
        assert_eq!(ahead.start.ready + ahead.start.forced, 0, "the start's count is not the travel's");
        let line = ahead.travel.travel_line().unwrap();
        assert!(line.contains("the travel's cells drawn: 1 with their models and textures prepared on the read pool, 1 before"), "{line}");
        assert_eq!(ahead.travel.travel_line(), None, "once");
        ahead.travelled();
        assert_eq!((ahead.travel.ready, ahead.travel.forced, ahead.travel.logged), (0, 0, false), "the next travel counts anew");
    }

    /// A listed cell is ready only once its texture warm is done, as well as its models.
    #[test]
    fn a_cell_waits_for_its_texture_warm() {
        use bevy::ecs::system::RunSystemOnce;
        #[derive(Resource)]
        struct Ahead(ReadAhead);
        let (mut app, _files) = crate::outfits::tests::asset_fixture();
        app.insert_resource(crate::outfits::tests::empty_world_data());
        let grid = (3, 4);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let gate = std::sync::Mutex::new(rx);
        let warm = nvf_assets::read_pool::spawn_at(ReadPriority::NOW, async move {
            let _ = gate.lock().unwrap().recv();
        });
        let mut ahead = ReadAhead::default();
        ahead.listed.insert(grid, CellAhead { models: Vec::new(), terrain: None, ready: false, warm: Some(warm) });
        app.insert_resource(Ahead(ahead));
        let ready = |app: &mut App| {
            app.world_mut().run_system_once(move |world: Res<WorldData>, mut ahead: ResMut<Ahead>, mut models: ModelCtx| cell_ready(&world, &mut ahead.0, grid, &mut models, ReadPriority::NOW)).unwrap()
        };
        assert!(!ready(&mut app), "its textures are still being decoded");
        tx.send(()).unwrap();
        let start = std::time::Instant::now();
        while !ready(&mut app) {
            assert!(start.elapsed() < std::time::Duration::from_secs(10), "the warm never finished");
            std::thread::yield_now();
        }
        assert!(app.world().resource::<Ahead>().0.listed[&grid].warm.is_none(), "the finished warm is dropped");
    }

    /// A cell the streamer comes to wait on moves its listing and its texture warm up on the
    /// read pool, as it does its models: neither waits behind nearer cells' work.
    #[test]
    fn a_waited_cell_moves_its_listing_and_warm_up() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_assets::read_pool::{read_pool, spawn_at};
        #[derive(Resource)]
        struct Ahead(ReadAhead);
        let (mut app, _files) = crate::outfits::tests::asset_fixture();
        app.insert_resource(crate::outfits::tests::empty_world_data());
        // Every turn of the pool held by older jobs needed now, so the far jobs below wait.
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let gate = std::sync::Arc::new(std::sync::Mutex::new(gate));
        let blockers: Vec<_> = (0..read_pool().thread_num())
            .map(|_| {
                let gate = gate.clone();
                spawn_at(ReadPriority::NOW, async move {
                    let _ = gate.lock().unwrap().recv();
                })
                .0
            })
            .collect();
        let far = ReadPriority::new(ReadClass::Far, 5000);
        let (listed, listing) = ((3, 4), (5, 6));
        let warm = spawn_at(far, async {});
        let list = spawn_at(far, async { CellAhead { models: Vec::new(), terrain: None, ready: false, warm: None } });
        let (warm_ticket, list_ticket) = (warm.1, list.1);
        assert_eq!((warm_ticket.priority(), list_ticket.priority()), (Some(far), Some(far)), "both wait as far");
        let mut ahead = ReadAhead::default();
        ahead.listed.insert(listed, CellAhead { models: Vec::new(), terrain: None, ready: false, warm: Some(warm) });
        ahead.listing.insert(listing, list);
        app.insert_resource(Ahead(ahead));
        for c in [listed, listing] {
            let ready = app
                .world_mut()
                .run_system_once(move |world: Res<WorldData>, mut ahead: ResMut<Ahead>, mut models: ModelCtx| cell_ready(&world, &mut ahead.0, c, &mut models, ReadPriority::NOW))
                .unwrap();
            assert!(!ready, "{c:?} still waits for the read pool");
        }
        assert_eq!(warm_ticket.priority(), Some(ReadPriority::NOW), "the warm moved up");
        assert_eq!(list_ticket.priority(), Some(ReadPriority::NOW), "the listing moved up");
        for _ in &blockers {
            go.send(()).unwrap();
        }
        for task in blockers {
            bevy::tasks::block_on(task);
        }
    }

    /// Read-ahead lists arrival and inner-ring cells before outer rings so the pool
    /// never starves the centre cell behind outer-ring work.
    #[test]
    fn read_ahead_order_queues_centre_and_inner_rings_first() {
        let centre = (-10, 5);
        let order = read_ahead_order(centre, 0, 2);
        assert_eq!(order.len(), 25);
        assert_eq!(order[0], centre, "centre cell queued first");
        let dist = |c: (i32, i32)| {
            let s = (c.0 - centre.0).abs().max((c.1 - centre.1).abs());
            (s, (c.0 - centre.0).abs() + (c.1 - centre.1).abs())
        };
        for pair in order.windows(2) {
            assert!(dist(pair[0]) <= dist(pair[1]), "out of order: {:?} before {:?}", pair[0], pair[1]);
        }
        // Ring-only slice (inner = 2, ring = 2): only the 16 ring-2 cells.
        let outer = read_ahead_order(centre, 2, 2);
        assert_eq!(outer.len(), 16);
        assert!(outer.iter().all(|&c| dist(c).0 == 2));
    }

    /// Only the start's own cells wait for the read pool and are counted: not with the aid
    /// off, not behind a travel's screen, and not for a travel sent under the start's.
    #[test]
    fn a_travel_under_the_start_screen_is_not_the_starts() {
        assert!(start_pool_cells(true, true, false));
        assert!(!start_pool_cells(false, true, false), "NVF_START_POOL_PREP=0");
        assert!(!start_pool_cells(true, false, true), "a travel's screen");
        assert!(!start_pool_cells(true, true, true), "a travel under the start's screen");
        assert!(!start_pool_cells(true, false, false), "in play");
    }

    /// The start's line: once, after its cells were counted, with how they came in.
    #[test]
    fn the_start_line_counts_its_cells_once() {
        let mut s = StartPrep { held: 34, ..default() };
        assert_eq!(s.settled_line(), None, "no start cell counted (a travel's screen, or the aid off)");
        let t0 = std::time::Instant::now();
        assert_eq!(s.waited(t0), 0.0);
        assert!(s.waited(t0 + std::time::Duration::from_millis(250)) >= 0.25);
        s.drawn(true);
        s.drawn(true);
        s.drawn(false);
        let line = s.settled_line().unwrap();
        assert!(line.starts_with("world: the start's cells drawn: 2 with their models prepared on the read pool, 1 before"), "{line}");
        assert!(line.contains("34 cells read ahead under the picture hold"), "{line}");
        assert_eq!(s.settled_line(), None, "once");
    }

    /// Issue #1753: with a menu's own `Camera3d` beside the main view's (and the water
    /// reflection's), a world system follows the main view's camera (`fly::WorldCamera`)
    /// instead of stopping or taking the menu's.
    #[test]
    fn billboards_face_the_main_view_beside_a_menu_camera() {
        let mut app = App::new();
        app.add_systems(Update, face_billboards);
        let at = |p: Vec3| GlobalTransform::from(Transform::from_translation(p));
        // The menu's camera, spawned first, 1000 units along game +X (Bevy +X).
        app.world_mut().spawn((Name::new("Lockpicking camera"), Camera3d::default(), at(Vec3::new(1000.0, 0.0, 0.0))));
        // The main view, 1000 units along game +Y (Bevy -Z).
        let main = app.world_mut().spawn((Camera3d::default(), at(Vec3::new(0.0, 0.0, -1000.0)), crate::fly::FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 })).id();
        // The reflection, 1000 units along game -X.
        app.world_mut().spawn((Camera3d::default(), at(Vec3::new(-1000.0, 0.0, 0.0)), crate::reflection::ReflectionCamera));
        let tree = app.world_mut().spawn((TreeBillboard, Transform::from_rotation(Quat::from_rotation_z(-1.0)), GlobalTransform::IDENTITY)).id();
        app.update();
        let r = app.world().get::<Transform>(tree).unwrap().rotation;
        assert!(r.abs_diff_eq(Quat::from_rotation_z(FRAC_PI_2), 1e-5), "faces the main view (game +Y), not the menu's camera: {r:?}");
        // The main view moves; the tree follows it.
        app.world_mut().entity_mut(main).insert(at(Vec3::new(0.0, 0.0, 1000.0)));
        app.update();
        let r = app.world().get::<Transform>(tree).unwrap().rotation;
        assert!(r.abs_diff_eq(Quat::from_rotation_z(-FRAC_PI_2), 1e-5), "follows the main view to game -Y: {r:?}");
    }

    /// A tree billboard already facing a camera that did not move keeps its transform
    /// unchanged, so it does not dirty its cell for transform propagation.
    #[test]
    fn a_still_camera_leaves_tree_billboards_unchanged() {
        #[derive(Resource, Default)]
        struct Turned(usize);
        let mut app = App::new();
        app.init_resource::<Turned>().add_systems(Update, (
            face_billboards,
            |changed: Query<(), (With<TreeBillboard>, Changed<Transform>)>, mut turned: ResMut<Turned>| turned.0 = changed.iter().count(),
        ).chain());
        let at = |p: Vec3| GlobalTransform::from(Transform::from_translation(p));
        let main = app.world_mut().spawn((Camera3d::default(), at(Vec3::new(0.0, 0.0, -1000.0)), crate::fly::FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 })).id();
        let tree = app.world_mut().spawn((TreeBillboard, Transform::IDENTITY, GlobalTransform::IDENTITY)).id();
        app.update();
        app.update();
        assert!(app.world().get::<Transform>(tree).unwrap().rotation.abs_diff_eq(Quat::from_rotation_z(FRAC_PI_2), 1e-5));
        for _ in 0..2 {
            app.update();
            assert_eq!(app.world().resource::<Turned>().0, 0);
        }
        app.world_mut().entity_mut(main).insert(at(Vec3::new(0.0, 0.0, 1000.0)));
        app.update();
        assert_eq!(app.world().resource::<Turned>().0, 1);
    }

    /// The log of `note_other_cameras`: once when streaming first runs beside another
    /// camera, nothing while it stays or while streaming does not run, the count at the end.
    #[test]
    fn other_camera_lines() {
        let mut s = OtherCameras::default();
        assert_eq!(s.step(1, None), None);
        assert_eq!(s.step(2, None), None);
        let opened = s.step(3, Some("Lockpicking camera")).expect("the first frame beside it");
        assert!(opened.starts_with("world: streaming runs with another 3D camera active (Lockpicking camera)"), "{opened}");
        assert_eq!(s.step(4, Some("Lockpicking camera")), None);
        // Streaming held (a loading screen): not counted.
        assert_eq!(s.step(4, Some("Lockpicking camera")), None);
        assert_eq!(s.step(5, Some("Lockpicking camera")), None);
        assert_eq!(s.step(6, None).as_deref(), Some("world: streaming kept running behind another 3D camera (Lockpicking camera): 3 frames"));
        assert_eq!(s.step(7, None), None);
        // A camera beside the main view while streaming never runs logs nothing.
        assert_eq!(s.step(7, Some("Scope camera")), None);
        assert_eq!(s.step(7, None), None);
        // One camera taking over from another with no frame between: each its own count.
        assert!(s.step(8, Some("Terminal camera")).is_some());
        assert_eq!(s.step(9, Some("Terminal camera")), None);
        assert_eq!(s.step(10, Some("Lockpicking camera")).as_deref(), Some("world: streaming kept running behind another 3D camera (Terminal camera): 2 frames"));
        assert_eq!(s.step(11, None).as_deref(), Some("world: streaming kept running behind another 3D camera (Lockpicking camera): 1 frames"));
    }

    #[test]
    fn markers() {
        assert!(is_marker("meshes\\marker_x.nif"));
        assert!(!is_marker("meshes\\clutter\\junk\\can.nif"));
    }

    /// Issue #1620, over a synthetic plugin (`nvf_play::script_draw`'s copy of the rule is
    /// tested the same way): under an enable parent a reference's own Initially Disabled
    /// flag does not count.
    #[test]
    fn under_an_enable_parent_a_references_own_flag_does_not_count() {
        use fnv_esm::raw::{write_subrecords, Subrecord};
        const FLAGGED: u32 = 0x800;
        const DELETED: u32 = 0x20;
        const ON: u32 = 0x301;
        const OFF: u32 = 0x302;
        const CELL: u32 = 0x200;
        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let record = |sig: &[u8; 4], flags: u32, fid: u32, subs: &[Subrecord]| {
            let payload = write_subrecords(subs);
            [&sig[..], &(payload.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
        };
        let group = |label: [u8; 4], kind: i32, body: &[u8]| [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat();
        let refr = |fid: u32, flags: u32, parent: Option<(u32, bool)>| {
            let mut subs = vec![sub(b"NAME", 0x100u32.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])];
            if let Some((p, opposite)) = parent {
                subs.push(sub(b"XESP", [&p.to_le_bytes()[..], &[opposite as u8, 0, 0, 0]].concat()));
            }
            record(b"REFR", flags, fid, &subs)
        };
        // (reference, its flags, its parent, enabled at the start)
        let cases = [
            (ON, 0, None, true),
            (OFF, FLAGGED, None, false),
            (0x310, FLAGGED, Some((ON, false)), true),
            (0x311, FLAGGED, Some((ON, true)), false),
            (0x312, FLAGGED, Some((OFF, false)), false),
            (0x313, FLAGGED, Some((OFF, true)), true),
            (0x314, 0, Some((ON, false)), true),
            (0x315, 0, Some((OFF, false)), false),
            (0x316, 0, Some((OFF, true)), true),
            // Two deep, flagged all the way down.
            (0x317, FLAGGED, Some((0x310, false)), true),
            // Deleted stays out; a parent that does not exist leaves the flag as it was.
            (0x318, DELETED | FLAGGED, Some((ON, false)), false),
            (0x319, FLAGGED, Some((0x999, false)), false),
            (0x31A, 0, Some((0x999, false)), true),
            (0x31B, 0, Some((0x999, true)), false),
        ];
        let refs: Vec<u8> = cases.iter().flat_map(|&(id, flags, parent, _)| refr(id, flags, parent)).collect();
        let label = CELL.to_le_bytes();
        let children = group(label, 6, &group(label, 9, &refs));
        let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", b"TestCell\0".to_vec())]);
        let cells = group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat())));
        let hedr = [&1.34f32.to_le_bytes()[..], &0i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
        let bytes = [record(b"TES4", 1, 0, &[sub(b"HEDR", hedr)]), cells].concat();
        let plugins = vec![EsmPlugin::parse(&bytes, "Test.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let schema = EsmSchema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
        for (id, _, _, want) in cases {
            let p = placement(&lo, &schema, id).unwrap();
            assert_eq!(enabled(&lo, &schema, &p, 0), want, "0x{id:X}");
        }
    }

    #[test]
    fn bos_engine_session_seed_varies_chance_r_while_keeping_chance_s_identical() {
        use fnv_esm::raw::{write_subrecords, Subrecord};
        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let z = |s: &str| {
            let mut v = s.as_bytes().to_vec();
            v.push(0);
            v
        };
        let record = |sig: &[u8; 4], flags: u32, fid: u32, subs: &[Subrecord]| {
            let payload = write_subrecords(subs);
            [&sig[..], &(payload.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
        };
        let group = |label: [u8; 4], kind: i32, body: &[u8]| [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat();
        let hedr = [&1.34f32.to_le_bytes()[..], &0i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
        let stat_body = [
            record(b"STAT", 0, 0x1001, &[sub(b"EDID", z("SynOrigA"))]),
            record(b"STAT", 0, 0x1002, &[sub(b"EDID", z("SynSwapA"))]),
            record(b"STAT", 0, 0x1003, &[sub(b"EDID", z("SynOrigB"))]),
            record(b"STAT", 0, 0x1004, &[sub(b"EDID", z("SynSwapB"))]),
        ]
        .concat();
        let bytes = [record(b"TES4", 1, 0, &[sub(b"HEDR", hedr)]), group(*b"STAT", 0, &stat_body)].concat();
        let plugins = vec![EsmPlugin::parse(&bytes, "TestBos.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let sources = vec![(
            "baseobjectswapper\\session_test.ini".to_string(),
            "[Forms]\nSynOrigA|SynSwapA|NONE|chanceS(50)\nSynOrigB|SynSwapB|NONE|chanceR(50)\n".to_string(),
        )];

        // Two engine sessions with distinct seeds vary chanceR while keeping chanceS identical.
        let s1 = build_bos_table(&lo, &sources, 0xA1B2_C3D4_E5F6_0708);
        let s2 = build_bos_table(&lo, &sources, 0x0102_0304_0506_0708);
        for rid in 0x0001_0000u32..0x0001_0100 {
            assert_eq!(s1.resolve(rid, 0x1001), s2.resolve(rid, 0x1001), "chanceS must stay identical");
        }
        let diffs = (0x0001_0000u32..0x0001_0100)
            .filter(|&rid| s1.resolve(rid, 0x1003) != s2.resolve(rid, 0x1003))
            .count();
        assert!(diffs > 20, "chanceR should vary across session seeds, got {diffs} diffs");

        // Fresh OS-backed session seeds should not collapse to a fixed constant.
        let seeds: HashSet<u64> = (0..4).map(|_| bos_session_seed()).collect();
        assert!(seeds.len() > 1, "expected varying session seeds, got {seeds:?}");
    }

    /// Issue #2549: a placed torch's glow card (`oasistorch01.nif`'s `GlowMesh`, a
    /// mode-4 `NiBillboardNode` whose one quad lies in its XY plane, +z its face) faces a
    /// camera at its side after one update, whether its shapes are baked (the static
    /// path, `BakedBillboards`) or its node hierarchy spawned (`Rig::spawn_playing`, the
    /// animated path); drawn unturned it is a flat sheet seen edge-on.
    #[test]
    fn placed_billboard_nodes_face_a_camera_at_their_side() {
        use nvf_assets::model::{BakedBillboards, Billboard, ModelNode, PreparedModel, PreparedShape, Rig, RigNode};
        let glow_at = Vec3::new(0.0, 0.0, 106.3);
        let node = |name: &str, parent, local, billboard| ModelNode { name: Some(name.into()), parent, local, billboard, addon: None, damage_stages: None };
        let nodes = vec![node("Torch", None, Affine3A::IDENTITY, None), node("GlowMesh", Some(0), Affine3A::from_translation(glow_at), Some(4))];
        let own = Affine3A::from_translation(Vec3::new(0.0, 0.0, 9.2));
        let shape = |node: Option<usize>, transform| PreparedShape {
            mesh: Handle::default(),
            material: Handle::default(),
            transform,
            name: None,
            ancestors: Vec::new(),
            node,
            own,
            cpu: None,
            static_cpu: None,
            trans_cpu: None,
            segments: Vec::new(),
            external_emittance: false,
            look: nvf_assets::material_anim::Look::stored([0.0; 3], 1.0, 1.0),
            missing_diffuse: None,
            block: 0,
        };
        let glow = shape(Some(1), Affine3A::from_translation(glow_at) * own);
        let stick = shape(Some(0), Affine3A::IDENTITY);
        let model = PreparedModel { nodes, shapes: vec![glow, stick], ..Default::default() };
        let rt = Affine3A::from_translation(Vec3::new(500.0, -300.0, 20.0));
        let world_of = |w: &World, e: Entity| {
            let mut m = Affine3A::IDENTITY;
            let mut at = Some(e);
            while let Some(p) = at {
                m = w.get::<Transform>(p).unwrap().compute_affine() * m;
                at = w.get::<ChildOf>(p).map(ChildOf::parent);
            }
            m
        };
        // A camera level with the glow, off to the reference's side and a little behind.
        let eye = Vec3::from(rt.translation) + Vec3::new(800.0, -200.0, 115.5);
        let faces = |w: &World, e: Entity| {
            let m = world_of(w, e);
            let to_eye = (eye - Vec3::from(m.translation)).normalize();
            m.transform_vector3(Vec3::Z).normalize().dot(to_eye)
        };

        for animated in [false, true] {
            let mut app = App::new();
            app.add_systems(Update, face_camera);
            app.world_mut().spawn((Camera3d::default(), Transform::from_translation(eye), crate::fly::FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }));
            let cell = app.world_mut().spawn(Transform::IDENTITY).id();
            let card = if animated {
                let rig_node = |name: &str, parent, local: Vec3, billboard| RigNode { name: Some(name.into()), parent, local: Transform::from_translation(local), hidden: false, billboard };
                let rig = Rig { nodes: vec![rig_node("Torch", None, Vec3::ZERO, None), rig_node("GlowMesh", Some(0), glow_at, Some(4))], shapes: Vec::new(), idle: None, door: None, groups: Vec::new(), effect: None };
                let (_, _, by_name) = rig.spawn_nodes(&mut app.world_mut().commands(), cell, Transform::from_matrix(Mat4::from(rt)), "test", 0.0);
                app.world_mut().flush();
                by_name["GlowMesh"]
            } else {
                let mut boards = BakedBillboards::default();
                let mut commands = app.world_mut().commands();
                let (board, below) = boards.place(&mut commands, cell, &model, rt, &model.shapes[0], RefVisual(7)).expect("the glow is under a billboard node");
                assert!(boards.place(&mut commands, cell, &model, rt, &model.shapes[1], ()).is_none(), "the torch's stick stays baked");
                let card = commands.spawn((Transform::from_matrix(Mat4::from(below)), ChildOf(board))).id();
                app.world_mut().flush();
                // Where the file puts it, before any turn.
                let at = Vec3::from(world_of(app.world(), card).translation);
                // The holder, a child of the cell, is the reference's: moved.rs and
                // destroyed.rs move and redraw it with the rest of the reference.
                let holder = app.world().get::<ChildOf>(board).unwrap().parent();
                assert_eq!((app.world().get::<RefVisual>(holder).map(|v| v.0), app.world().get::<ChildOf>(holder).map(|c| c.parent())), (Some(7), Some(cell)));
                assert!((at - Vec3::from((rt * model.shapes[0].transform).translation)).length() < 1e-3, "{at}");
                card
            };
            let node = if animated { card } else { app.world().get::<ChildOf>(card).unwrap().parent() };
            assert_eq!(app.world().get::<Billboard>(node).map(|b| b.mode), Some(4), "animated {animated}");
            assert!(faces(app.world(), card) < 0.2, "unturned, the card lies flat (seen edge-on): {}", faces(app.world(), card));
            app.update();
            assert!(faces(app.world(), card) > 0.999, "animated {animated}: the card faces the camera: {}", faces(app.world(), card));
        }
    }

    /// Issue #2549: the torch's flame stands along +z under a mode-5 node; turned, it
    /// stays upright (about its z) with its +y towards the camera.
    #[test]
    fn a_mode_5_billboard_turns_about_its_z() {
        let mut app = App::new();
        app.add_systems(Update, face_camera);
        let eye = Vec3::new(300.0, -300.0, 500.0);
        app.world_mut().spawn((Camera3d::default(), Transform::from_translation(eye), crate::fly::FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }));
        let holder = app.world_mut().spawn(Transform::IDENTITY).id();
        let flame = app.world_mut().spawn((Transform::from_xyz(0.0, 0.0, 100.0), nvf_assets::model::Billboard { mode: 5, bind: Quat::IDENTITY }, ChildOf(holder))).id();
        app.update();
        let r = app.world().get::<Transform>(flame).unwrap().rotation;
        assert!((r * Vec3::Z).abs_diff_eq(Vec3::Z, 1e-5), "upright: {}", r * Vec3::Z);
        let level = Vec3::new(eye.x, eye.y, 0.0).normalize();
        assert!((r * Vec3::Y).dot(level) > 0.9999, "+y to the camera: {}", r * Vec3::Y);
    }

    /// #5771: the staged streamer starts with the current one's settings and no place, and
    /// a crossing trades the place fields only: each streamer keeps its settings and counts.
    #[test]
    fn a_staged_copy_has_no_place_and_a_swap_trades_places_only() {
        let e = |n: u32| Entity::from_raw_u32(n).unwrap();
        let mut here = Streamer {
            radius: 3,
            loaded: HashMap::from([((1, 2), e(1))]),
            fades: HashMap::from([((1, 2), CellFade::new(0.5, false))]),
            fade_secs: 0.5,
            settled: true,
            arrival: Some((1, 2)),
            per_frame: 2,
            spawning: HashMap::new(),
            dying: vec![e(2)],
            ahead: ReadAhead::default(),
            hide: vec!["marker".into()],
            interior: None,
            light_scale: 1.5,
            managed: HashSet::from([7]),
            manage_actors: true,
            stats: StreamStats { cells_loaded: 9, ..default() },
            buffer: Default::default(),
            centre: Some((1, 2)),
            waiting: Vec::new(),
            model_overrides: HashMap::from([(8, "meshes\\wreck.nif".to_string())]),
            coop_areas: Vec::new(),
            travels: 4,
        };
        let mut staged = here.staged_copy();
        assert_eq!((staged.radius, staged.fade_secs, staged.per_frame, staged.light_scale, staged.manage_actors, staged.travels), (3, 0.5, 2, 1.5, true, 4));
        assert_eq!((&staged.hide, &staged.managed, &staged.model_overrides), (&here.hide, &here.managed, &here.model_overrides));
        assert!(staged.loaded.is_empty() && staged.fades.is_empty() && staged.dying.is_empty() && staged.waiting.is_empty(), "no place yet");
        assert_eq!((staged.settled, staged.arrival, staged.centre, staged.interior, staged.stats.cells_loaded), (false, None, None, None, 0));
        // The staged place: an interior, drawn; its streamer's own setting changed.
        staged.interior = Some(0x10);
        staged.loaded.insert(INTERIOR_KEY, e(3));
        staged.settled = true;
        staged.radius = 1;
        here.swap_place(&mut staged);
        assert_eq!((here.interior, here.loaded.get(&INTERIOR_KEY), here.loaded.len(), here.centre, here.arrival), (Some(0x10), Some(&e(3)), 1, None, None));
        assert!(here.settled && here.dying.is_empty() && here.fades.is_empty(), "the staged place came over whole");
        assert_eq!((staged.interior, staged.loaded.get(&(1, 2)), staged.centre, staged.arrival, staged.dying.as_slice(), staged.fades.len()), (None, Some(&e(1)), Some((1, 2)), Some((1, 2)), &[e(2)][..], 1));
        assert!(staged.settled, "the place left stays settled");
        assert_eq!((here.radius, here.travels, here.stats.cells_loaded, staged.radius, staged.stats.cells_loaded), (3, 4, 9, 1, 0), "settings and counts stay");
    }

    /// #5771: an actor under the staged root, its body directly or a part of it (a light on
    /// its lamp) further down, is the staged place's; one under the world root is not.
    #[test]
    fn what_hangs_under_the_staged_root_is_the_staged_places() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let current = world.spawn(WorldRoot).id();
        let staged = world.spawn(StagedRoot).id();
        let body = world.spawn(ChildOf(staged)).id();
        let lamp = world.spawn(ChildOf(staged)).id();
        let light = world.spawn(ChildOf(lamp)).id();
        let here = world.spawn(ChildOf(current)).id();
        let lit_here = world.spawn(ChildOf(here)).id();
        let check = |world: &mut World, e: Entity| world.run_system_once(move |hold: StagedHold| in_staged_place(&hold, e)).unwrap();
        assert!(check(&mut world, body) && check(&mut world, light), "the staged place's body and light");
        assert!(!check(&mut world, here) && !check(&mut world, lit_here), "the current place's");
    }

    // Seamless doors' render side (#5771): staging and the swap over the two roots and the
    // two streamers. No game data.

    use crate::sky::cartographer_live_tests::test_streamer;
    use nvf_play::seamless::{DoorLink, SwapMode};
    use nvf_play::Location;

    /// The worldspace drawn.
    const WORLD: u32 = 0x3C;
    const OUTSIDE: Location = Location { world: WORLD, interior: None };
    const SALOON: Location = Location { world: WORLD, interior: Some(0x50) };
    /// The interior the player is in while staging.
    const SHACK: u32 = 0x60;

    /// A door `door` into `dest`, from the place the player is in.
    fn door_link(door: u32, dest: Location) -> DoorLink {
        let frame = |origin| fnv_world::doorway::DoorFrame { origin, n: [0.0, 1.0], half_width: 45.0, height: 140.0 };
        let kind = if dest.interior.is_some() { fnv_sim::refs::LinkKind::ExteriorInterior } else { fnv_sim::refs::LinkKind::InteriorExterior };
        DoorLink { door, partner: door + 1, kind, near: frame([0.0; 3]), far: frame([4200.0, 9000.0, 0.0]), dest, cell: dest.interior.unwrap_or(0xE1), arrival: ([4200.0, 9060.0, 0.0], 15.0) }
    }

    /// `WORLD` drawn, with a worldspace record of its own (the distant LOD looks it up).
    fn world_data() -> WorldData {
        static INDEX: std::sync::LazyLock<WorldIndex> = std::sync::LazyLock::new(|| {
            let mut index = WorldIndex::default();
            index.worldspaces.insert(WORLD, Default::default());
            index
        });
        WorldData { world: WORLD, index: &INDEX, ..crate::outfits::tests::empty_world_data() }
    }

    /// The roots and streamers of seamless doors: the current place in slot `current` drawn
    /// by `here`, the staged one in `staged` (nothing staged: slot A) drawn by `there`.
    /// Returns the app with the current and the staged root.
    fn places(current: Slot, staged: Option<Slot>, here: Streamer, there: Streamer) -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_message::<StageEvent>()
            .add_message::<PlaceSwap>()
            .insert_resource(world_data())
            .insert_resource(here)
            .insert_resource(StagedStreamer(there))
            .init_resource::<StagedRender>()
            .insert_resource(PlaceSlots { current, staged });
        let world = app.world_mut();
        let roots = (world.spawn((WorldRoot, PlaceRoot { slot: current })).id(), world.spawn((StagedRoot, PlaceRoot { slot: staged.unwrap_or(Slot::A) })).id());
        (app, roots.0, roots.1)
    }

    /// [`places`] following the staging's messages.
    fn staging(current: Slot, staged: Option<Slot>, here: Streamer, there: Streamer) -> (App, Entity, Entity) {
        let (mut app, current, staged) = places(current, staged, here, there);
        app.add_systems(Update, stage_events);
        (app, current, staged)
    }

    /// A cell entity drawn by the staged streamer at `key`.
    fn staged_cell(app: &mut App, key: (i32, i32)) -> Entity {
        let e = app.world_mut().spawn(Visibility::Visible).id();
        app.world_mut().resource_mut::<StagedStreamer>().0.loaded.insert(key, e);
        e
    }

    fn slot(app: &App, root: Entity) -> Slot {
        app.world().get::<PlaceRoot>(root).expect("a root's slot").slot
    }

    fn report(app: &App) -> (Option<Location>, bool, Option<Location>) {
        let r = app.world().resource::<StagedRender>();
        (r.dest, r.settled, r.declined)
    }

    /// #5771: staging an interior from an interior in slot B gives the staged root C, never
    /// the current place's slot (the two places' meshes would draw into each other); the
    /// staged streamer takes the interior, what was staged before goes (hidden, to be
    /// despawned), and the report starts over: the new place, not settled, not declined.
    #[test]
    fn staging_an_interior_gives_it_a_slot_of_its_own_and_starts_its_report_over() {
        let (mut app, current, root) = staging(Slot::B, Some(Slot::A), test_streamer(Some(SHACK)), test_streamer(None));
        // The street was staged and drawn, its report settled.
        let street = staged_cell(&mut app, (1, 2));
        *app.world_mut().resource_mut::<StagedRender>() = StagedRender { dest: Some(OUTSIDE), settled: true, declined: None };
        app.world_mut().write_message(StageEvent::Stage(door_link(0x10, SALOON)));
        app.update();
        assert_eq!((slot(&app, current), slot(&app, root)), (Slot::B, Slot::C));
        assert_eq!(*app.world().resource::<PlaceSlots>(), PlaceSlots { current: Slot::B, staged: Some(Slot::C) });
        let s = &app.world().resource::<StagedStreamer>().0;
        assert_eq!(s.interior, SALOON.interior);
        assert!(s.loaded.is_empty() && s.dying == [street], "the street goes");
        assert_eq!(app.world().get::<Visibility>(street), Some(&Visibility::Hidden));
        assert_eq!(report(&app), (Some(SALOON), false, None));
    }

    /// #5771: staging the exterior from an interior the session started in (slot A, as the
    /// exterior always is) moves the interior to B first, its meshes marked to take B's
    /// layers, so the two places never share a slot.
    #[test]
    fn staging_the_exterior_from_an_interior_in_slot_a_moves_the_interior_to_b() {
        let (mut app, current, root) = staging(Slot::A, None, test_streamer(Some(SHACK)), test_streamer(None));
        let shape = app.world_mut().spawn((Mesh3d(Handle::default()), ChildOf(current))).id();
        app.world_mut().write_message(StageEvent::Stage(door_link(0x10, OUTSIDE)));
        app.update();
        assert_eq!((slot(&app, current), slot(&app, root)), (Slot::B, Slot::A));
        assert_eq!(*app.world().resource::<PlaceSlots>(), PlaceSlots { current: Slot::B, staged: Some(Slot::A) });
        assert!(app.world().get::<place_layers::Retag>(shape).is_some(), "the interior's meshes take B's layers");
        assert_eq!(app.world().resource::<StagedStreamer>().0.interior, None);
        assert_eq!(report(&app), (Some(OUTSIDE), false, None));
    }

    /// #5771: an exterior of another worldspace than the one drawn is not drawn ahead: what
    /// was staged goes, the staged root is back in A with nothing staged, and the report
    /// names the place declined (nvf-play then sends its doors behind black), not as staged.
    #[test]
    fn an_exterior_of_another_worldspace_is_declined_not_staged() {
        let (mut app, _, root) = staging(Slot::B, Some(Slot::C), test_streamer(Some(SHACK)), test_streamer(Some(0x70)));
        let back_room = staged_cell(&mut app, INTERIOR_KEY);
        let strip = Location { world: 0x99, interior: None };
        app.world_mut().write_message(StageEvent::Stage(door_link(0x10, strip)));
        app.update();
        assert_eq!(report(&app), (None, false, Some(strip)));
        assert_eq!((slot(&app, root), *app.world().resource::<PlaceSlots>()), (Slot::A, PlaceSlots { current: Slot::B, staged: None }));
        let s = &app.world().resource::<StagedStreamer>().0;
        assert!(s.loaded.is_empty() && s.interior.is_none() && s.dying == [back_room], "what was staged goes");
    }

    /// #5771: staging the place staged already through another of its doors keeps what is
    /// drawn; outdoors (only the cells around an arrival are drawn ahead) the staged streamer
    /// and the report are not settled again until the new arrival's cells are in, while an
    /// interior, drawn whole, stays settled.
    #[test]
    fn staging_the_place_staged_through_another_door_keeps_it_and_outdoors_waits_again() {
        for (dest, settled) in [(OUTSIDE, false), (SALOON, true)] {
            let (mut app, _, root) = staging(Slot::B, Some(Slot::A), test_streamer(Some(SHACK)), test_streamer(dest.interior));
            let cell = staged_cell(&mut app, if dest.interior.is_some() { INTERIOR_KEY } else { (1, 2) });
            app.world_mut().resource_mut::<StagedStreamer>().0.settled = true;
            *app.world_mut().resource_mut::<StagedRender>() = StagedRender { dest: Some(dest), settled: true, declined: None };
            app.world_mut().write_message(StageEvent::Stage(door_link(0x30, dest)));
            app.update();
            let s = &app.world().resource::<StagedStreamer>().0;
            assert_eq!(s.loaded.values().copied().collect::<Vec<_>>(), [cell], "{dest:?}: what is drawn stays");
            assert!(s.dying.is_empty() && s.interior == dest.interior, "{dest:?}");
            assert_eq!(s.settled, settled, "{dest:?}");
            assert_eq!(report(&app), (Some(dest), settled, None));
            assert_eq!(slot(&app, root), Slot::A, "{dest:?}");
        }
    }

    /// #5771: a release empties the staged streamer (its cells hidden, to be despawned), puts
    /// the staged root back in A with nothing staged and clears the report.
    #[test]
    fn a_release_empties_the_staged_place_and_puts_its_root_back_in_a() {
        let (mut app, current, root) = staging(Slot::B, Some(Slot::C), test_streamer(Some(SHACK)), test_streamer(Some(0x70)));
        let back_room = staged_cell(&mut app, INTERIOR_KEY);
        let dest = Location { world: WORLD, interior: Some(0x70) };
        *app.world_mut().resource_mut::<StagedRender>() = StagedRender { dest: Some(dest), settled: true, declined: None };
        app.world_mut().write_message(StageEvent::Release { dest });
        app.update();
        let s = &app.world().resource::<StagedStreamer>().0;
        assert!(s.loaded.is_empty() && s.interior.is_none() && !s.settled && s.dying == [back_room]);
        assert_eq!(app.world().get::<Visibility>(back_room), Some(&Visibility::Hidden));
        assert_eq!((slot(&app, current), slot(&app, root)), (Slot::B, Slot::A));
        assert_eq!(*app.world().resource::<PlaceSlots>(), PlaceSlots { current: Slot::B, staged: None });
        assert_eq!(report(&app), (None, false, None));
    }

    /// [`places`] following the crossings: the shack drawn in slot B (`INTERIOR_KEY`), the
    /// street staged in A around (1, 2) and settled, the sky, the distant LOD (off indoors)
    /// and no `--no-lod`. Returns the app, the roots and the two places' cells.
    fn swapping() -> (App, [Entity; 4]) {
        use clap::Parser;
        let (mut app, current, staged) = places(Slot::B, Some(Slot::A), Streamer { travels: 2, ..test_streamer(Some(SHACK)) }, test_streamer(None));
        let street = staged_cell(&mut app, (1, 2));
        let room = app.world_mut().spawn(Visibility::Visible).id();
        app.world_mut().resource_mut::<Streamer>().loaded.insert(INTERIOR_KEY, room);
        let lod = crate::lod::LodState::new(app.world().resource::<WorldData>(), crate::lod::LodSettings::default(), false, None);
        app.insert_resource(lod).insert_resource(crate::sky::SkyState::default()).insert_resource(crate::Args::parse_from(["nvforever"])).add_systems(Update, apply_place_swap);
        (app, [current, staged, room, street])
    }

    /// The crossing out of the shack onto the street at (4200, 9060), cell (1, 2).
    fn out_of_the_shack(mode: SwapMode) -> PlaceSwap {
        let link = door_link(0x10, OUTSIDE);
        PlaceSwap { from: Location { world: WORLD, interior: Some(SHACK) }, to: OUTSIDE, door: link.door, partner: link.partner, cell: link.cell, feet: link.arrival.0, heading_deg: link.arrival.1, mode }
    }

    /// #5771: a crossing trades the roots' markers (each keeping its place's entities and
    /// slot), the slots and the streamers' places, and counts a travel (what drew the place
    /// left goes); the distant LOD follows the place entered. Nothing is despawned. Crossing
    /// back trades them back.
    #[test]
    fn a_crossing_trades_the_roots_slots_and_streamers() {
        let (mut app, [shack, street_root, room, street]) = swapping();
        app.world_mut().write_message(out_of_the_shack(SwapMode::Cut));
        app.update();
        let w = app.world();
        assert!(w.get::<WorldRoot>(street_root).is_some() && w.get::<StagedRoot>(street_root).is_none(), "the street is the current place");
        assert!(w.get::<StagedRoot>(shack).is_some() && w.get::<WorldRoot>(shack).is_none(), "the shack is the staged place");
        assert_eq!((slot(&app, street_root), slot(&app, shack)), (Slot::A, Slot::B), "each keeps its slot");
        assert_eq!(*w.resource::<PlaceSlots>(), PlaceSlots { current: Slot::A, staged: Some(Slot::B) });
        let (here, there) = (w.resource::<Streamer>(), &w.resource::<StagedStreamer>().0);
        assert_eq!((here.interior, here.loaded.get(&(1, 2)), here.loaded.len()), (None, Some(&street), 1));
        assert_eq!((there.interior, there.loaded.get(&INTERIOR_KEY), there.loaded.len()), (Some(SHACK), Some(&room), 1));
        assert_eq!(here.travels, 3, "a travel counted");
        assert!(w.resource::<crate::lod::LodState>().enabled, "outdoors: the distant LOD on");
        assert!(w.get_entity(room).is_ok() && w.get_entity(street).is_ok(), "nothing despawned");
        // Back into the shack.
        let back = PlaceSwap { from: OUTSIDE, to: Location { world: WORLD, interior: Some(SHACK) }, door: 0x11, partner: 0x10, cell: SHACK, feet: [0.0; 3], heading_deg: 0.0, mode: SwapMode::Cut };
        app.world_mut().write_message(back);
        app.update();
        let w = app.world();
        assert!(w.get::<WorldRoot>(shack).is_some() && w.get::<StagedRoot>(street_root).is_some());
        assert_eq!(*w.resource::<PlaceSlots>(), PlaceSlots { current: Slot::B, staged: Some(Slot::A) });
        assert_eq!((w.resource::<Streamer>().interior, w.resource::<StagedStreamer>().0.loaded.get(&(1, 2))), (Some(SHACK), Some(&street)));
        assert_eq!(w.resource::<Streamer>().travels, 4);
        assert!(!w.resource::<crate::lod::LodState>().enabled, "indoors: the distant LOD off");
    }

    /// #5771: behind a held crossing's black, the exterior entered is waited for around the
    /// arrival's cell (its cells not drawn ahead load whole, as behind a loading screen); a
    /// cut keeps what was drawn ahead settled, the rest fading in as the player walks.
    #[test]
    fn a_held_crossing_outdoors_waits_for_the_cells_around_the_arrival_and_a_cut_does_not() {
        for (mode, settled, arrival) in [(SwapMode::Held, false, Some(cell_of(4200.0, 9060.0))), (SwapMode::Cut, true, None)] {
            let (mut app, _) = swapping();
            app.world_mut().write_message(out_of_the_shack(mode));
            app.update();
            let here = app.world().resource::<Streamer>();
            assert_eq!((here.interior, here.settled, here.arrival), (None, settled, arrival), "{mode:?}");
        }
        assert_eq!(cell_of(4200.0, 9060.0), (1, 2), "the arrival's cell is the one drawn ahead");
    }
}

#[cfg(test)]
mod blend_census_tests {
    use super::*;
    use crate::mesh_terrain_blend::{reason, BaseType};

    /// #2661 round 7: a SCOL reference is taken into the census as a STAT is, under the
    /// same reference rules and labelled by its base type; other record types are not.
    /// Synthetic index and records; no game data.
    #[test]
    fn scol_references_get_the_census_of_a_stat_and_other_records_none() {
        let mut world = crate::outfits::tests::empty_world_data();
        let mut index = WorldIndex::default();
        index.cells.insert(0x10, fnv_world::Cell { form_id: 0x10, world: Some(0), grid: Some((-16, -2)), ..default() });
        index.cells.insert(0x11, fnv_world::Cell { form_id: 0x11, data_flags: 1, ..default() });
        index.refs.insert(0x100, fnv_world::index::RefEntry { cell: 0x10, sig: *b"REFR", persistent: false });
        index.refs.insert(0x101, fnv_world::index::RefEntry { cell: 0x11, sig: *b"REFR", persistent: false });
        world.index = Box::leak(Box::new(index));
        let placement = |imposter: bool| Placement {
            form_id: 0x100, sig: *b"REFR", flags: 0, base: Some(0x200), position: [0.0; 3], rotation: [0.0; 3], scale: 1.0,
            enable_parent: None, open_by_default: false, teleport: false, emittance: None, imposter, primitive: false,
        };
        let base = |sig: [u8; 4]| BaseObject {
            form_id: 0x200, sig, edid: None, model: Some("scol/synthetic_road.nif".into()), world_model: None, world_alt_textures: vec![], worn_only: false, flags: 0, bounds: None,
        };
        let model = PreparedModel::default();
        let path = "scol/synthetic_road.nif";
        let scol = census_of(&world, &placement(false), 0x100, &base(*b"SCOL"), path, &model, false).expect("a SCOL is tracked");
        assert_eq!((scol.base_type, scol.reasons, scol.reference, scol.base), (BaseType::Scol, 0, 0x100, 0x200));
        assert_eq!(&*scol.model, path);
        let stat = census_of(&world, &placement(false), 0x100, &base(*b"STAT"), path, &model, false).expect("a STAT is tracked");
        assert_eq!((stat.base_type, stat.reasons), (BaseType::Stat, 0));
        // The same reference rules: an imposter, an interior, a stored pose.
        assert_eq!(census_of(&world, &placement(true), 0x100, &base(*b"SCOL"), path, &model, false).unwrap().reasons, reason::DISTANT);
        assert_eq!(census_of(&world, &placement(false), 0x101, &base(*b"SCOL"), path, &model, false).unwrap().reasons, reason::WORLD);
        assert_eq!(census_of(&world, &placement(false), 0x100, &base(*b"SCOL"), path, &model, true).unwrap().reasons, reason::POSED);
        for sig in [*b"MSTT", *b"DOOR", *b"ACTI", *b"TREE", *b"MISC"] {
            assert!(census_of(&world, &placement(false), 0x100, &base(sig), path, &model, false).is_none(), "{}", String::from_utf8_lossy(&sig));
        }
    }
}

#[cfg(test)]
mod late_mesh_tests {
    use super::*;

    #[test]
    fn respecialize_late_meshes_retries_a_late_spawn_with_an_old_asset() {
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_resource::<LateMeshes>()
            .insert_resource(bevy::render::render_asset::RenderAssetBytesPerFrame { max_bytes: Some(24 << 20) })
            .add_systems(PreUpdate, respecialize_late_meshes);

        let cached = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::default()));
        // Allow the asset-added message to arrive before aging out the old mesh.
        let max_retry_age = *LATE_MESH_FRAMES.last().unwrap();
        for _ in 0..(2 * max_retry_age) {
            app.update();
        }

        // An asset's age does not tell us whether it made it through the render upload queue.
        let entity = app.world_mut().spawn(Mesh3d(cached)).id();
        app.update();
        for _ in 0..LATE_MESH_FRAMES[0] {
            app.update();
        }

        let late = app.world().resource::<LateMeshes>();
        assert!(late.waiting.iter().any(|entry| entry.entity == entity));
        assert_eq!(late.total_marked(), 1);
    }

    #[test]
    fn android_loading_screen_bounds_uploads_teardown_and_drain_latch() {
        assert_eq!(upload_bytes_limit(true, false, 24 << 20), None);
        assert_eq!(upload_bytes_limit(true, true, 24 << 20), Some(ANDROID_COVERED_UPLOAD_BYTES_PER_FRAME));
        assert_eq!(upload_bytes_limit(false, false, 16 << 20), Some(16 << 20));
        assert_eq!(upload_bytes_limit(false, true, 16 << 20), Some(16 << 20));
        assert_eq!(late_mesh_mark_budget(false), None);
        assert_eq!(late_mesh_mark_budget(true), Some(ANDROID_LATE_MESH_MARKS_PER_FRAME));
        assert_eq!(despawn_per_frame(false), DESPAWN_PER_FRAME);
        assert_eq!(despawn_per_frame(true), ANDROID_DESPAWN_PER_FRAME);

        // Drain latch stays false until screen_up + settled + read-pool + prewarm + deferred GPU
        // uploads finish across the pipelined render-frame observation window.
        let mut drain = AndroidLoadDrain::default();
        assert_eq!(drain.step(false, true, 0.5, 10, 0, false, 0, 0), None);
        assert!(!drain.drained, "in-play without a loading screen does not run or latch the drain");
        assert!(!loading_render_busy(true, true, false, drain.drained), "settled world in play is never held render_busy");
        assert_eq!(drain.step(true, false, 0.5, 10, 0, false, 0, 0), None);
        assert!(!drain.drained);
        // Settled with models still in flight resets the render-frame observation anchor.
        assert_eq!(drain.step(true, true, 0.05, 10, 0, false, 0, 2), None);
        assert!(!drain.drained);
        // Models finish on render_frame 10; requires ANDROID_DRAIN_OBSERVE_RENDER_FRAMES completed
        // render frames before trusting pending_uploads == 0.
        assert_eq!(drain.step(true, true, 0.05, 10, 0, false, 0, 0), None);
        assert!(!drain.drained);
        assert_eq!(drain.step(true, true, 0.05, 11, 0, false, 0, 0), None);
        assert!(!drain.drained);
        // Render frame 12 observes deferred GPU uploads still queued: stays unlatched.
        assert_eq!(drain.step(true, true, 0.05, 12, 5, false, 0, 0), None);
        assert!(!drain.drained);
        // Uploads clear, but pipeline prewarm still active: stays unlatched.
        assert_eq!(drain.step(true, true, 0.05, 13, 0, true, 64, 0), None);
        assert!(!drain.drained);
        // All real load work done: latches immediately.
        assert_eq!(drain.step(true, true, 0.05, 14, 0, false, 64, 0), None);
        assert!(drain.drained);
        // Once latched while screen_up, stray work cannot deadlock dismissal; unsettled or screen drop resets it.
        assert_eq!(drain.step(true, true, 0.05, 15, 12, true, 64, 1), None);
        assert!(drain.drained);
        assert_eq!(drain.step(true, false, 0.05, 15, 0, false, 64, 0), None);
        assert!(!drain.drained);
        assert_eq!(drain.step(true, true, 0.05, 15, 0, false, 64, 0), None);
        assert!(!drain.drained);
        assert_eq!(drain.step(true, true, 0.05, 15 + ANDROID_DRAIN_OBSERVE_RENDER_FRAMES, 0, false, 64, 0), None);
        assert!(drain.drained);
        assert_eq!(drain.step(false, true, 0.05, 18, 0, false, 64, 0), None);
        assert!(!drain.drained, "dropping the loading screen resets AndroidLoadDrain");
    }

    #[allow(clippy::too_many_arguments)]
    fn run_android_loading_gate(
        streamer: Res<Streamer>,
        loading: ResMut<nvf_play::loading::Loading>,
        gate: Res<crate::pipeline_gate::PipelineGate>,
        wait: ResMut<nvf_play::seamless::RenderWait>,
        time: Option<Res<Time<Real>>>,
        late: Option<Res<LateMeshes>>,
        prewarm: Option<Res<crate::pipeline_prewarm::PrewarmPending>>,
        models: Option<Res<nvf_assets::ModelCache>>,
        drain: Option<ResMut<AndroidLoadDrain>>,
        fallback_drain: Local<AndroidLoadDrain>,
        last_busy: Local<Option<u32>>,
    ) {
        loading_gate_with(streamer, loading, gate, wait, time, late, prewarm, models, drain, fallback_drain, last_busy, true);
    }

    #[allow(clippy::too_many_arguments)]
    fn run_desktop_loading_gate(
        streamer: Res<Streamer>,
        loading: ResMut<nvf_play::loading::Loading>,
        gate: Res<crate::pipeline_gate::PipelineGate>,
        wait: ResMut<nvf_play::seamless::RenderWait>,
        time: Option<Res<Time<Real>>>,
        late: Option<Res<LateMeshes>>,
        prewarm: Option<Res<crate::pipeline_prewarm::PrewarmPending>>,
        models: Option<Res<nvf_assets::ModelCache>>,
        drain: Option<ResMut<AndroidLoadDrain>>,
        fallback_drain: Local<AndroidLoadDrain>,
        last_busy: Local<Option<u32>>,
    ) {
        loading_gate_with(streamer, loading, gate, wait, time, late, prewarm, models, drain, fallback_drain, last_busy, false);
    }

    fn test_streamer(settled: bool) -> Streamer {
        Streamer {
            radius: 1,
            loaded: HashMap::new(),
            fades: HashMap::new(),
            fade_secs: 0.0,
            settled,
            arrival: None,
            per_frame: 1,
            spawning: HashMap::new(),
            dying: Vec::new(),
            ahead: ReadAhead::default(),
            hide: Vec::new(),
            interior: None,
            light_scale: 1.0,
            managed: std::collections::HashSet::new(),
            manage_actors: false,
            stats: StreamStats::default(),
            buffer: crate::cell_buffer::CellBuffer::default(),
            centre: None,
            waiting: Vec::new(),
            model_overrides: HashMap::new(),
            coop_areas: Vec::new(),
            travels: 0,
        }
    }

    #[test]
    fn android_load_drain_hits_bounded_fallback_on_stalled_or_trickling_work_and_unblocks_loading_gate() {
        // 1. Stalled pending work (no forward progress in pending_uploads, prewarm, or model reads)
        //    must hit StalledNoProgress at ANDROID_DRAIN_STALL_SECS even while render frames tick.
        for (uploads, prewarm, models) in [(4u32, false, 0usize), (0, true, 0), (0, false, 1), (3, true, 2)] {
            let mut drain = AndroidLoadDrain::default();
            // Frame 0 establishes the initial pending baseline (counts as initial sample, stalled=0).
            assert_eq!(drain.step(true, true, 0.1, 10, uploads, prewarm, 0, models), None);
            assert!(loading_render_busy(true, true, true, drain.drained));
            assert!(!loading_render_busy(true, false, true, drain.drained), "desktop never waits on AndroidLoadDrain");
            assert!(!loading_render_busy(true, true, false, drain.drained), "in-play without loading screen never waits on AndroidLoadDrain");

            // Advance just shy of the stall cap with render frames advancing: still waiting.
            assert_eq!(drain.step(true, true, ANDROID_DRAIN_STALL_SECS - 0.2, 20, uploads, prewarm, 0, models), None);
            assert!(!drain.drained);
            assert!(loading_render_busy(true, true, true, drain.drained));

            // Crossing the stall cap force-latches with StalledNoProgress and unblocks loading_gate.
            assert_eq!(
                drain.step(true, true, 0.25, 25, uploads, prewarm, 0, models),
                Some(AndroidDrainCap::StalledNoProgress),
                "persistent ({uploads}, {prewarm}, {models}) must trip stall cap"
            );
            assert!(drain.drained);
            assert!(!loading_render_busy(true, true, true, drain.drained));
        }

        // 2. Continuously trickling work (prewarm_visited advancing every frame so stalled_secs resets)
        //    must not falsely trip StalledNoProgress at 3 s, yet still hit TotalTimeout at ANDROID_DRAIN_MAX_SECS.
        let mut trickle = AndroidLoadDrain::default();
        let mut visited = 0u64;
        let mut cap = None;
        for step_idx in 0..20 {
            visited += 64;
            cap = trickle.step(true, true, 0.5, 10 + step_idx, 16, true, visited, 1);
            if cap.is_some() {
                assert!(step_idx >= 15, "total cap should not fire before {ANDROID_DRAIN_MAX_SECS}s");
                break;
            }
            assert!(!trickle.drained);
            assert!(loading_render_busy(true, true, true, trickle.drained));
        }
        assert_eq!(cap, Some(AndroidDrainCap::TotalTimeout));
        assert!(trickle.drained);
        assert!(!loading_render_busy(true, true, true, trickle.drained));

        // 3. Full ECS `loading_gate` integration check: while a loading screen is up
        //    (`starting()`), persistent PrewarmPending gates `render_busy` and advances
        //    `AndroidLoadDrain` via `Time<Real>` until force-latched.
        let mut app = App::new();
        let mut time = Time::<Real>::default();
        time.advance_by(std::time::Duration::from_secs_f32(0.1));
        app.insert_resource(time)
            .init_resource::<LateMeshes>()
            .insert_resource(crate::pipeline_prewarm::PrewarmPending { pending: true, visited: 0 })
            .init_resource::<AndroidLoadDrain>()
            .insert_resource(nvf_play::loading::Loading::starting_for_test(false))
            .init_resource::<crate::pipeline_gate::PipelineGate>()
            .init_resource::<nvf_play::seamless::RenderWait>()
            .insert_resource(test_streamer(true))
            .add_systems(Update, run_android_loading_gate);

        app.update();
        assert!(!app.world().resource::<AndroidLoadDrain>().drained);
        assert!(
            app.world().resource::<nvf_play::loading::Loading>().render_busy,
            "Android loading screen must stay render_busy while drain is pending"
        );

        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(std::time::Duration::from_secs_f32(ANDROID_DRAIN_STALL_SECS + 0.1));
        app.update();
        assert!(
            app.world().resource::<AndroidLoadDrain>().drained,
            "loading_gate must force-latch AndroidLoadDrain after bounded stall window"
        );
        assert!(!app.world().resource::<nvf_play::loading::Loading>().render_busy);
    }

    /// #8433 regression: ~390 queued `LateMeshes` entries waiting on their 128-frame
    /// `LATE_MESH_FRAMES` respecialize tail must NOT stall Android loading-screen dismissal
    /// or hit `TotalTimeout` once cell streaming, model reads, prewarm, and actual GPU
    /// uploads (`PrepareNextFrameAssets`) finish; meanwhile `LateMeshes` continues draining
    /// its background respecialize marks at `<= ANDROID_LATE_MESH_MARKS_PER_FRAME` per frame.
    #[test]
    fn android_load_drain_ignores_late_meshes_tail_once_real_uploads_and_prewarm_finish() {
        type AddedMeshQuery<'w, 's> = Query<'w, 's, Entity, Added<Mesh3d>>;
        type MutMeshQuery<'w, 's, 'a> = Query<'w, 's, &'a mut Mesh3d>;

        fn run_respecialize(
            late: ResMut<LateMeshes>,
            bytes: Option<Res<bevy::render::render_asset::RenderAssetBytesPerFrame>>,
            meshes: ParamSet<(AddedMeshQuery<'_, '_>, MutMeshQuery<'_, '_, '_>)>,
        ) {
            respecialize_late_meshes_with_budget(late, bytes, meshes, late_mesh_mark_budget(true));
        }

        let mut app = App::new();
        let mut time = Time::<Real>::default();
        time.advance_by(std::time::Duration::from_millis(50));
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()))
            .init_asset::<Mesh>()
            .insert_resource(time)
            .init_resource::<LateMeshes>()
            .insert_resource(bevy::render::render_asset::RenderAssetBytesPerFrame {
                max_bytes: Some(ANDROID_COVERED_UPLOAD_BYTES_PER_FRAME),
            })
            .insert_resource(crate::pipeline_prewarm::PrewarmPending { pending: false, visited: 390 })
            .init_resource::<AndroidLoadDrain>()
            .insert_resource(nvf_play::loading::Loading::starting_for_test(false))
            .init_resource::<crate::pipeline_gate::PipelineGate>()
            .init_resource::<nvf_play::seamless::RenderWait>()
            .insert_resource(test_streamer(true))
            .add_systems(PreUpdate, run_respecialize)
            .add_systems(Update, run_android_loading_gate);

        let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::default()));
        for _ in 0..390 {
            app.world_mut().spawn(Mesh3d(mesh.clone()));
        }

        // Render frame 10: settle anchor recorded; real GPU uploads still pending (12 deferred).
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(10, 12);
        app.update();
        assert_eq!(app.world().resource::<LateMeshes>().waiting_len(), 390);
        assert!(!app.world().resource::<AndroidLoadDrain>().drained);
        assert!(app.world().resource::<nvf_play::loading::Loading>().render_busy);

        // Render frame 11: real uploads shrinking (4 deferred) -> still waiting.
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(11, 4);
        app.update();
        assert!(!app.world().resource::<AndroidLoadDrain>().drained);
        assert!(app.world().resource::<nvf_play::loading::Loading>().render_busy);

        // Render frame 12 (2 render frames after settle anchor): real uploads reach 0.
        // Drain latches immediately even though all 390 LateMeshes entries remain in their 128-frame tail!
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(12, 0);
        app.update();
        assert!(
            app.world().resource::<LateMeshes>().waiting_len() > 300,
            "LateMeshes still has its 128-frame respecialize tail queued"
        );
        assert!(
            app.world().resource::<AndroidLoadDrain>().drained,
            "AndroidLoadDrain must latch once real uploads and prewarm finish, without waiting on LateMeshes"
        );
        assert!(
            !app.world().resource::<nvf_play::loading::Loading>().render_busy,
            "loading screen must unblock without hitting the 8s TotalTimeout cap"
        );

        // Loading screen drops; LateMeshes continues draining cleanly in the background under the 128/frame cap.
        *app.world_mut().resource_mut::<nvf_play::loading::Loading>() = nvf_play::loading::Loading::default();
        for _ in 0..200 {
            app.update();
            assert!(
                app.world().resource::<LateMeshes>().peak_marked_in_frame() <= ANDROID_LATE_MESH_MARKS_PER_FRAME as u64
            );
        }
        assert_eq!(app.world().resource::<LateMeshes>().waiting_len(), 0);
        assert_eq!(app.world().resource::<LateMeshes>().total_marked(), (390 * LATE_MESH_FRAMES.len()) as u64);
    }

    #[test]
    fn android_load_drain_resets_observation_anchor_on_post_settle_models_in_flight_spike() {
        let mut drain = AndroidLoadDrain::default();
        // Frame 10: settled with models_in_flight == 0 establishes observation anchor at 10.
        assert_eq!(drain.step(true, true, 0.05, 10, 0, false, 0, 0), None);
        assert!(!drain.drained);
        // Frame 11: 1 render frame elapsed (still shy of ANDROID_DRAIN_OBSERVE_RENDER_FRAMES = 2).
        assert_eq!(drain.step(true, true, 0.05, 11, 0, false, 0, 0), None);
        assert!(!drain.drained);
        // Frame 12: post-settle models_in_flight spike (e.g., outer ring read-ahead) must clear
        // the old anchor even though render_frames - 10 == 2.
        assert_eq!(drain.step(true, true, 0.05, 12, 0, false, 0, 3), None);
        assert!(!drain.drained);
        // Frame 13: models finish again -> records a fresh anchor at 13.
        assert_eq!(drain.step(true, true, 0.05, 13, 0, false, 0, 0), None);
        assert!(!drain.drained);
        // Frame 14: only 1 render frame since the new anchor -> must NOT latch yet.
        assert_eq!(drain.step(true, true, 0.05, 14, 0, false, 0, 0), None);
        assert!(!drain.drained);
        // Frame 15: 2 render frames since new anchor, but newly extracted assets are deferred -> wait.
        assert_eq!(drain.step(true, true, 0.05, 15, 4, false, 0, 0), None);
        assert!(!drain.drained);
        // Frame 16: deferred uploads drain to 0 -> latches now.
        assert_eq!(drain.step(true, true, 0.05, 16, 0, false, 0, 0), None);
        assert!(drain.drained);
    }

    #[test]
    fn android_load_drain_resets_completely_across_second_loading_screen_lifecycle() {
        let mut app = App::new();
        let mut time = Time::<Real>::default();
        time.advance_by(std::time::Duration::from_millis(50));
        let mut late = LateMeshes::default();
        late.waiting.push(LateMeshEntry { entity: Entity::PLACEHOLDER, at: 1, next_step: 0 });
        app.insert_resource(time)
            .insert_resource(late)
            .insert_resource(crate::pipeline_prewarm::PrewarmPending { pending: false, visited: 200 })
            .init_resource::<AndroidLoadDrain>()
            .insert_resource(nvf_play::loading::Loading::starting_for_test(false))
            .init_resource::<crate::pipeline_gate::PipelineGate>()
            .init_resource::<nvf_play::seamless::RenderWait>()
            .insert_resource(test_streamer(true))
            .add_systems(Update, run_android_loading_gate);

        // First loading screen: anchor at render frame 10, drains by frame 12.
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(10, 6);
        app.update();
        assert!(!app.world().resource::<AndroidLoadDrain>().drained);
        assert!(app.world().resource::<nvf_play::loading::Loading>().render_busy);

        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(11, 2);
        app.update();
        assert!(!app.world().resource::<AndroidLoadDrain>().drained);

        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(12, 0);
        app.update();
        assert!(app.world().resource::<AndroidLoadDrain>().drained);
        assert!(!app.world().resource::<nvf_play::loading::Loading>().render_busy);

        // First screen drops (in play): AndroidLoadDrain must reset completely to default.
        *app.world_mut().resource_mut::<nvf_play::loading::Loading>() = nvf_play::loading::Loading::default();
        app.update();
        assert_eq!(*app.world().resource::<AndroidLoadDrain>(), AndroidLoadDrain::default());
        assert!(!app.world().resource::<nvf_play::loading::Loading>().render_busy);

        // Second loading screen comes up later at render frame 50 (with prewarm.visited unchanged
        // at 200 and pending_uploads == 0 initially): must NOT reuse stale frame-10 anchor!
        *app.world_mut().resource_mut::<nvf_play::loading::Loading>() = nvf_play::loading::Loading::starting_for_test(false);
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(50, 0);
        app.update();
        assert!(!app.world().resource::<AndroidLoadDrain>().drained, "second load must establish a fresh observation anchor");
        assert!(app.world().resource::<nvf_play::loading::Loading>().render_busy);

        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(51, 0);
        app.update();
        assert!(!app.world().resource::<AndroidLoadDrain>().drained, "second load still requires full observation window");
        assert!(app.world().resource::<nvf_play::loading::Loading>().render_busy);

        // Frame 52 observes deferred uploads from the second destination -> keeps waiting.
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(52, 5);
        app.update();
        assert!(!app.world().resource::<AndroidLoadDrain>().drained);
        assert!(app.world().resource::<nvf_play::loading::Loading>().render_busy);

        // Frame 53 finishes second destination's uploads -> latches and clears render_busy.
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(53, 0);
        app.update();
        assert!(app.world().resource::<AndroidLoadDrain>().drained);
        assert!(!app.world().resource::<nvf_play::loading::Loading>().render_busy);

        // Second screen drops: resets cleanly back to default again.
        *app.world_mut().resource_mut::<nvf_play::loading::Loading>() = nvf_play::loading::Loading::default();
        app.update();
        assert_eq!(*app.world().resource::<AndroidLoadDrain>(), AndroidLoadDrain::default());
        assert!(!app.world().resource::<nvf_play::loading::Loading>().render_busy);
    }

    #[test]
    fn desktop_loading_gate_is_unaffected_by_android_load_drain_or_pending_uploads() {
        let mut app = App::new();
        let mut time = Time::<Real>::default();
        time.advance_by(std::time::Duration::from_millis(50));
        let mut late = LateMeshes::default();
        late.waiting.push(LateMeshEntry { entity: Entity::PLACEHOLDER, at: 1, next_step: 0 });
        let gate = crate::pipeline_gate::PipelineGate::default();
        gate.set_upload_state_for_test(10, 25);
        app.insert_resource(time)
            .insert_resource(late)
            .insert_resource(crate::pipeline_prewarm::PrewarmPending { pending: true, visited: 0 })
            .init_resource::<AndroidLoadDrain>()
            .insert_resource(nvf_play::loading::Loading::starting_for_test(false))
            .insert_resource(gate)
            .init_resource::<nvf_play::seamless::RenderWait>()
            .insert_resource(test_streamer(true))
            .add_systems(Update, run_desktop_loading_gate);

        app.update();
        assert!(!app.world().resource::<nvf_play::loading::Loading>().render_busy);
        assert_eq!(*app.world().resource::<AndroidLoadDrain>(), AndroidLoadDrain::default());
    }

    #[test]
    fn android_settled_world_in_play_is_not_held_render_busy_even_after_settled_toggles() {
        let mut app = App::new();
        let mut time = Time::<Real>::default();
        time.advance_by(std::time::Duration::from_secs_f32(0.1));
        let mut late = LateMeshes::default();
        late.waiting.push(LateMeshEntry { entity: Entity::PLACEHOLDER, at: 1, next_step: 0 });
        app.insert_resource(time)
            .insert_resource(late)
            .insert_resource(crate::pipeline_prewarm::PrewarmPending { pending: true, visited: 0 })
            .init_resource::<AndroidLoadDrain>()
            .init_resource::<nvf_play::loading::Loading>()
            .init_resource::<crate::pipeline_gate::PipelineGate>()
            .init_resource::<nvf_play::seamless::RenderWait>()
            .insert_resource(test_streamer(true))
            .add_systems(Update, run_android_loading_gate);

        // Settled in play (no loading screen up): never held render_busy even with pending LateMeshes/prewarm.
        app.update();
        assert!(!app.world().resource::<nvf_play::loading::Loading>().render_busy);
        assert!(!app.world().resource::<AndroidLoadDrain>().drained);

        // Seamless swap or interior waiting actor briefly clears `settled`: busy only while `!settled`.
        app.world_mut().resource_mut::<Streamer>().settled = false;
        app.update();
        assert!(app.world().resource::<nvf_play::loading::Loading>().render_busy);

        // Once settled again in play, render_busy clears immediately without waiting for drain/caps.
        app.world_mut().resource_mut::<Streamer>().settled = true;
        app.update();
        assert!(
            !app.world().resource::<nvf_play::loading::Loading>().render_busy,
            "settled world in play must clear render_busy immediately after seamless/interior transition"
        );
    }

    #[test]
    fn android_late_meshes_are_throttled_per_frame_and_drain_without_dropping() {
        type AddedMeshQuery<'w, 's> = Query<'w, 's, Entity, Added<Mesh3d>>;
        type MutMeshQuery<'w, 's, 'a> = Query<'w, 's, &'a mut Mesh3d>;

        fn run_respecialize(
            late: ResMut<LateMeshes>,
            bytes: Option<Res<bevy::render::render_asset::RenderAssetBytesPerFrame>>,
            meshes: ParamSet<(AddedMeshQuery<'_, '_>, MutMeshQuery<'_, '_, '_>)>,
        ) {
            respecialize_late_meshes_with_budget(late, bytes, meshes, late_mesh_mark_budget(true));
        }

        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_resource::<LateMeshes>()
            .insert_resource(bevy::render::render_asset::RenderAssetBytesPerFrame {
                max_bytes: Some(ANDROID_COVERED_UPLOAD_BYTES_PER_FRAME),
            })
            .add_systems(PreUpdate, run_respecialize);

        let cached = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::default()));
        let count = ANDROID_LATE_MESH_MARKS_PER_FRAME * 3 + 17;
        for _ in 0..count {
            app.world_mut().spawn(Mesh3d(cached.clone()));
        }

        for _ in 0..200 {
            app.update();
            let late = app.world().resource::<LateMeshes>();
            assert!(
                late.peak_marked_in_frame() <= ANDROID_LATE_MESH_MARKS_PER_FRAME as u64,
                "single-frame late-mesh marks {} exceeded cap {}",
                late.peak_marked_in_frame(),
                ANDROID_LATE_MESH_MARKS_PER_FRAME
            );
        }

        let late = app.world().resource::<LateMeshes>();
        assert_eq!(late.peak_waiting(), count);
        assert_eq!(late.waiting_len(), 0);
        assert!(late.deferred_frames() > 0);
        assert_eq!(late.total_marked(), (count * LATE_MESH_FRAMES.len()) as u64);
    }

    /// Frames after which `e`'s `Mesh3d` was last marked changed, by a system that runs
    /// after `respecialize_late_meshes` and reads `Changed<Mesh3d>`.
    #[derive(Resource, Default)]
    struct Seen(Vec<u32>);

    fn seen(mut seen: ResMut<Seen>, late: Res<LateMeshes>, changed: Query<(), Changed<Mesh3d>>) {
        if !changed.is_empty() {
            seen.0.push(late.frame);
        }
    }

    fn app(limit: Option<usize>) -> App {
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_resource::<LateMeshes>()
            .init_resource::<Seen>()
            .insert_resource(bevy::render::render_asset::RenderAssetBytesPerFrame { max_bytes: limit })
            .add_systems(PreUpdate, respecialize_late_meshes)
            .add_systems(Update, seen);
        app
    }

    /// #8177: an entity whose mesh another system replaced (a body cut apart at death,
    /// `dismember::apply_skins`) is not new, so `Added<Mesh3d>` misses it; watched with
    /// `LateMeshes::replaced`, it is marked changed again as a new one is, so Bevy chooses
    /// its pipeline again once the new mesh is on the GPU.
    #[test]
    fn a_mesh_replaced_under_the_upload_limit_is_marked_again() {
        let mut app = app(Some(24 << 20));
        let first = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::default()));
        let e = app.world_mut().spawn(Mesh3d(first)).id();
        // Past the new entity's own marks.
        for _ in 0..(2 * LATE_MESH_FRAMES[LATE_MESH_FRAMES.len() - 1]) {
            app.update();
        }
        assert!(app.world().resource::<LateMeshes>().waiting.is_empty());
        app.world_mut().resource_mut::<Seen>().0.clear();

        // The mesh replaced in Update, as dismember does it, and watched.
        let cut = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::new(2.0, 1.0, 1.0)));
        app.world_mut().get_mut::<Mesh3d>(e).unwrap().0 = cut;
        let at = app.world().resource::<LateMeshes>().frame;
        assert!(app.world_mut().resource_mut::<LateMeshes>().replaced(e));
        assert!(app.world_mut().resource_mut::<LateMeshes>().replaced(e), "twice in a frame: watched once");
        for _ in 0..LATE_MESH_FRAMES[2] {
            app.update();
        }
        let late = app.world().resource::<LateMeshes>();
        assert_eq!(late.replaced, 1);
        let marks: Vec<u32> = app.world().resource::<Seen>().0.iter().map(|f| f - at).collect();
        // The replacement itself (seen the next frame), then the marks at the ages a new
        // entity gets them.
        let want: Vec<u32> = std::iter::once(1).chain(LATE_MESH_FRAMES[..3].iter().copied()).collect();
        assert_eq!(marks, want, "marked again at the same ages as a new entity");
    }

    /// Without the upload limit (behind a loading screen) every mesh is sent the frame it
    /// is added: nothing is watched.
    #[test]
    fn without_the_upload_limit_a_replaced_mesh_is_not_watched() {
        let mut app = app(None);
        let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::default()));
        let e = app.world_mut().spawn(Mesh3d(mesh)).id();
        app.update();
        assert!(!app.world_mut().resource_mut::<LateMeshes>().replaced(e));
        assert!(app.world().resource::<LateMeshes>().waiting.is_empty());
    }
}

#[cfg(test)]
mod zero_esp_climate_tests {
    use super::*;
    use crate::authored_test_records::{record, sub, tes4, top, z};
    use nvf_play::codemod_p3b::{EnvironmentKind, EnvironmentSpec, Phase3bBridge};
    use nvf_play::codemods::host_api::owned_handles::HandleToken;
    use nvf_play::codemods::host_api::phase2b1::Rgba;
    use nvf_play::codemods::host_api::phase3b::{
        InteriorCellSpec, Phase3bAction, Phase3bCommand, Phase3bHost, SpawnPoint,
    };
    use nvf_play::codemods::host_api::modifiers::{
        InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
    };

    #[test]
    fn zero_esp_climate_backup_restores_same_worldspace_and_clears_on_different_worldspace() {
        const WRLD_A: u32 = 0x0010_0001;
        const WRLD_B: u32 = 0x0010_0002;
        const CLMT_MOD: u32 = 0x0010_0010;
        const CLMT_A: u32 = 0x0010_0011;
        const CLMT_B: u32 = 0x0010_0012;

        let tnam = |sr_b: u8, sr_e: u8, ss_b: u8, ss_e: u8| vec![sr_b, sr_e, ss_b, ss_e, 24, 5];
        let clmts = [
            record(b"CLMT", 0, CLMT_MOD, &[sub(b"EDID", z("ModClmt")), sub(b"TNAM", tnam(30, 36, 108, 114))]),
            record(b"CLMT", 0, CLMT_A, &[sub(b"EDID", z("WorldAClmt")), sub(b"TNAM", tnam(36, 42, 114, 120))]),
            record(b"CLMT", 0, CLMT_B, &[sub(b"EDID", z("WorldBClmt")), sub(b"TNAM", tnam(42, 48, 120, 126))]),
        ]
        .concat();
        let bytes = [tes4(), top(b"CLMT", &clmts)].concat();
        let plugins = Box::leak(
            vec![fnv_esm::Plugin::parse(&bytes, "ZeroEspClimate.esm".into()).unwrap()]
                .into_boxed_slice(),
        );
        let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
        let schema = Box::leak(Box::new(
            fnv_esm::Schema::load_dir(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv"),
            )
            .unwrap(),
        ));
        let mut world = WorldData {
            world: WRLD_A,
            lo,
            schema,
            ..crate::outfits::tests::empty_world_data()
        };

        let clmt_mod = fnv_world::sky::climate(lo, schema, CLMT_MOD).unwrap();
        let clmt_a = fnv_world::sky::climate(lo, schema, CLMT_A).unwrap();
        let clmt_b = fnv_world::sky::climate(lo, schema, CLMT_B).unwrap();

        let bridge = Phase3bBridge::new();
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "mod.climate",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let tok = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[Phase3bAction::Command {
            owner: owner.clone(),
            command: Phase3bCommand::DefineInteriorCell {
                token: tok,
                spec: InteriorCellSpec {
                    cell_key: "clmt_int".into(),
                    name: "clmt_int".into(),
                    bounds_min: [-512.0, -512.0, -64.0],
                    bounds_max: [512.0, 512.0, 512.0],
                    ambient_color: Rgba { r: 0.2, g: 0.2, b: 0.2, a: 1.0 },
                    ambient_intensity: 0.5,
                    fog_color: Rgba { r: 0.1, g: 0.1, b: 0.1, a: 1.0 },
                    fog_near: 10.0,
                    fog_far: 200.0,
                    ambient_audio: None,
                    default_spawn: SpawnPoint { pos: [0.0, 0.0, 10.0], yaw: 0.0 },
                    shell_asset: None,
                    allow_fast_travel: false,
                },
            },
        }]);
        bridge
            .set_cell_environment(
                &owner,
                tok,
                EnvironmentSpec {
                    kind: EnvironmentKind::Exterior,
                    climate: Some(CLMT_MOD),
                },
            )
            .unwrap();
        let cell_id = bridge.snapshot_interiors().1[0].form_id;

        let mut sky = crate::sky::authored_session_sky();
        sky.climate = clmt_a.clone();
        let mut backup = ZeroEspClimateBackup::default();

        // Enter Code Mod interior from WRLD_A: saves (WRLD_A, CLMT_A) and applies CLMT_MOD.
        sync_zero_esp_cell_climate(&world, &mut sky, Some(&bridge), Some(cell_id), &mut backup.0);
        assert_eq!(sky.climate, clmt_mod);
        assert_eq!(backup.0.as_ref().map(|b| b.world), Some(WRLD_A));

        // Return to the same exterior worldspace (WRLD_A): restores CLMT_A and clears backup.
        sync_zero_esp_cell_climate(&world, &mut sky, Some(&bridge), None, &mut backup.0);
        assert_eq!(sky.climate, clmt_a);
        assert!(backup.0.is_none());

        // Re-enter from WRLD_A, then switch worldspace to WRLD_B (simulating worldspace::switch
        // before world::travel) and leave to WRLD_B exterior: backup clears without restoring CLMT_A.
        sync_zero_esp_cell_climate(&world, &mut sky, Some(&bridge), Some(cell_id), &mut backup.0);
        assert_eq!(sky.climate, clmt_mod);
        assert_eq!(backup.0.as_ref().map(|b| b.world), Some(WRLD_A));

        world.set_world(WRLD_B);
        sky.climate = clmt_b.clone();
        sync_zero_esp_cell_climate(&world, &mut sky, Some(&bridge), None, &mut backup.0);
        assert_eq!(sky.climate, clmt_b);
        assert!(backup.0.is_none());
    }
}
