//! Reading and building a physics cell away from the world: the plugin records (cell,
//! placements, LAND), the models' collision (archive read, NIF parse, collision blocks
//! to `fnv_collide` objects) and the rapier shapes. All of it is pure, so it runs on the
//! loader thread ([`super::loader`]) as well as inline; only inserting the result
//! ([`super::PhysState::load`], `stream`) touches the world.
//!
//! Whether a reference is in the world is not decided here: the simulation can change
//! that while a cell is being prepared, so every reference is prepared and the check is
//! made when the cell is inserted.

use super::cells::PhysCell;
use super::drawn::DrawnFloors;
use super::LoadTimes;
use crate::PlayData;
use fnv_collide::anim::ModelAnim;
use fnv_collide::nif::NodeTree;
use fnv_collide::{CollisionObject, Iso};
use fnv_nif::file::NifFile;
use fnv_nif::scene::Decoded;
use fnv_phys::{ref_collision_with, ModelCollision, PhysParams, PreparedRef, PreparedTerrain, RefCollisionOptions, RefPose};
use fnv_world::land_surface::{block_of, load_heights, LandIds, Surface, SurfaceSpec};
use fnv_world::placed::base_object;
use fnv_world::Placement;
use nvf_assets::GameData;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

pub(super) fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

type Objects = Arc<Vec<CollisionObject>>;

/// What a model contributes: its solid collision objects, its water volumes (phantoms
/// on the Water layer, physics.md §6.6), its animation when its sequences move a node
/// of a keyframed collision object or it is a door model with "Open" and "Close"
/// sequences (`crate::doors`, [`AnimatedBodies`]), and for a model with collision the floors
/// of its drawn geometry ([`DrawnFloors`]) and its node tree (to pose the objects,
/// [`pose_stored`]), and its trigger volumes (phantoms on the Trigger layer, the traps'
/// pressure boxes, `crate::script_trigger`, and on the Gas Trap layer, the gas clouds,
/// `crate::gas_traps`); or why it could not be read.
type ModelResult = Result<(Objects, Objects, Option<Arc<ModelAnim>>, Option<Arc<DrawnFloors>>, Option<Arc<NodeTree>>, Objects), String>;

/// Collision per model path (lower case), shared by the loader thread and the main
/// thread. A model is read once: a second caller waits for the first.
#[derive(Default)]
pub struct ModelCache {
    map: Mutex<HashMap<String, Arc<OnceLock<ModelResult>>>>,
}

impl ModelCache {
    fn slot(&self, path: &str) -> Arc<OnceLock<ModelResult>> {
        use crate::perf_probe::{add, on, K};
        let started = on().then(std::time::Instant::now);
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let before = started.map(|_| map.len());
        let slot = map.entry(path.to_ascii_lowercase()).or_default().clone();
        if let (Some(t), Some(n)) = (started, before) {
            // The lower-case key is made on every lookup, hit or miss (#7557).
            add(K::ModelLookups, 1);
            add(K::ModelKeys, 1);
            add(K::ModelNew, (map.len() > n) as u64);
            drop(map);
            add(K::ModelLockNs, t.elapsed().as_nanos() as u64);
        }
        slot
    }

    fn read(&self, data: &GameData, path: &str, times: &mut LoadTimes) -> ModelResult {
        self.slot(path)
            .get_or_init(|| {
                let r = read_model(data, path, times);
                if let Err(e) = &r {
                    bevy::log::debug!("collision of {path}: {e}");
                }
                r
            })
            .clone()
    }

    /// A model's solid collision objects (empty when it has none), read through
    /// `fnv_collide::nif` once.
    pub fn objects(&self, data: &GameData, path: &str, times: &mut LoadTimes) -> Result<Objects, String> {
        self.read(data, path, times).map(|(solid, ..)| solid)
    }

    /// The floors of a model's drawn geometry, when it was read (by
    /// [`ModelCache::objects`]) and has collision and floors.
    pub fn drawn(&self, path: &str) -> Option<Arc<DrawnFloors>> {
        match self.slot(path).get() {
            Some(Ok((_, _, _, drawn, ..))) => drawn.clone(),
            _ => None,
        }
    }

    /// A door model's animation (read through the cache), when it has "Open" and
    /// "Close" sequences that move its nodes.
    pub fn door_anim(&self, data: &GameData, path: &str, times: &mut LoadTimes) -> Option<Arc<ModelAnim>> {
        self.anim(data, path, times).filter(|a| a.door().is_some())
    }

    /// A model's animation (read through the cache), when its sequences move a node of a
    /// keyframed collision object (or it is a door's).
    pub fn anim(&self, data: &GameData, path: &str, times: &mut LoadTimes) -> Option<Arc<ModelAnim>> {
        self.read(data, path, times).ok().and_then(|(_, _, anim, ..)| anim)
    }

    /// The node tree of a model with collision (read through the cache).
    pub fn tree(&self, data: &GameData, path: &str, times: &mut LoadTimes) -> Option<Arc<NodeTree>> {
        self.read(data, path, times).ok().and_then(|(_, _, _, _, tree, _)| tree)
    }

    /// A model's trigger volumes (phantoms on the Trigger and Gas Trap layers), when it was read
    /// already (by the cell loader); `None` while it was not.
    pub fn triggers(&self, path: &str) -> Option<Objects> {
        match self.slot(path).get() {
            Some(Ok((.., triggers))) => Some(triggers.clone()),
            Some(Err(_)) => Some(Arc::default()),
            None => None,
        }
    }
}

/// Collision objects read from the archives through the shared cache.
struct Models<'a> {
    data: &'a GameData,
    cache: &'a ModelCache,
    times: &'a mut LoadTimes,
}

impl ModelCollision for Models<'_> {
    fn objects(&mut self, path: &str) -> Result<Objects, String> {
        self.cache.objects(self.data, path, self.times)
    }

    fn water(&mut self, path: &str) -> Objects {
        match self.cache.slot(path).get() {
            Some(Ok((_, water, ..))) => water.clone(),
            _ => Arc::default(),
        }
    }
}

/// A panic while building a model's collision is that model's failure (no collision),
/// not the game's (`nvf_assets::guard`).
fn read_model(data: &GameData, path: &str, times: &mut LoadTimes) -> ModelResult {
    nvf_assets::guard::guarded(|| read_model_unguarded(data, path, times))
}

fn read_model_unguarded(data: &GameData, path: &str, times: &mut LoadTimes) -> ModelResult {
    let schema = &*data.schema;
    // Beside `times`: the same parts for the exit's summary of both readers (#3149).
    let mut timed = nvf_assets::load_times::Timed::start(&nvf_assets::load_times::COLLISION);
    let t = Instant::now();
    let read = data.vfs.read(path);
    times.read += ms_since(t);
    timed.read();
    let bytes = match read {
        None => return Err("not found".to_string()),
        Some(Err(e)) => return Err(e.to_string()),
        Some(Ok(bytes)) => bytes,
    };
    let t = Instant::now();
    let file = NifFile::parse(&bytes, Some(schema)).map_err(|e| e.to_string());
    timed.parsed();
    let dec = file.as_ref().ok().map(|file| Decoded::new(file, &bytes, schema));
    timed.decoded();
    times.parse += ms_since(t);
    let file = file?;
    let t = Instant::now();
    let (solid, phantoms, _) = fnv_collide::nif::collision_and_phantoms(&file, dec.as_ref().expect("decoded with the file"));
    let (water, rest): (Vec<CollisionObject>, Vec<CollisionObject>) = phantoms.into_iter().partition(|o| o.layer == fnv_phys::layers::WATER);
    // The Gas Trap layer's phantoms are the gas clouds' volumes (`TrapGasFire01.NIF`: a
    // sphere phantom on layer 24 and nothing solid [observed: `fnvtool nif decode`]):
    // kept with the triggers, so walking in, shots and blasts reach their scripts
    // (`crate::gas_traps`, #2687).
    let triggers: Vec<CollisionObject> = rest.into_iter().filter(|o| o.layer == fnv_phys::layers::TRIGGER || o.layer == fnv_phys::layers::GAS_TRAP).collect();
    let dec = dec.expect("decoded with the file");
    // Only a model with embedded sequences and a body physics does not move itself can
    // have collision that follows an animation.
    let sequenced = file.blocks.iter().any(|b| b.type_name == "NiControllerSequence");
    let anim = (sequenced && solid.iter().any(|o| o.motion != fnv_collide::Motion::Dynamic)).then(|| ModelAnim::new(&file, &dec));
    let anim = anim.filter(|a| a.door().is_some() || solid.iter().any(|o| moved_by(a, o))).map(Arc::new);
    // Only what can be stood on needs its drawn floors.
    let drawn = if solid.is_empty() { None } else { DrawnFloors::from_nif(&file, &dec).map(Arc::new) };
    let tree = (!solid.is_empty()).then(|| Arc::new(NodeTree::new(&file, &dec)));
    times.convert += ms_since(t);
    Ok((Arc::new(solid), Arc::new(water), anim, drawn, tree, Arc::new(triggers)))
}

/// What preparing needs: the plugins, the archives and the world's parameters. Cheap to
/// clone (references and `Arc`s).
#[derive(Clone)]
pub struct Source {
    pub d: PlayData,
    /// Without archives only terrain and collision primitives load.
    pub data: Option<GameData>,
    pub models: Arc<ModelCache>,
    pub params: PhysParams,
}

/// One cell to prepare.
#[derive(Debug, Clone)]
pub struct Job {
    pub cell: PhysCell,
    /// The cell's references and, outdoors, the worldspace's persistent references
    /// standing in the square: sorted by FormID, no duplicates.
    pub refs: Vec<u32>,
    /// The cell's LAND record (exterior squares with terrain).
    pub land: Option<u32>,
    /// The LAND records of the cell and the eight around it (`fnv_world::land_surface::LandIds`):
    /// a smoothed surface reads the neighbours' along its edges.
    pub lands: LandIds,
    /// The surface the terrain is built on (`crate::smooth_terrain::spec`, fixed for the
    /// run and taken when the job is made: the worker never reads the settings).
    pub surface: SurfaceSpec,
    /// References the simulation holds at another pose than their placement (position,
    /// Euler angles; `SimState::moved_pose`), by FormID: their collision is built there.
    pub poses: Vec<(u32, [f32; 3], [f32; 3])>,
    /// References a script scaled (SetScale; `SimState::script_scale`), by FormID: their
    /// collision is built at that scale, none below `crate::sim::MIN_DRAWN_SCALE`.
    pub scales: Vec<(u32, f32)>,
    /// Destroyed references' destruction models (`PhysState::destruction_models`), by
    /// FormID: their collision is built from it.
    pub models: Vec<(u32, String)>,
}

impl Job {
    /// The simulation's pose of `r`, when it overrides the placement.
    pub(crate) fn pose_of(&self, r: u32) -> Option<([f32; 3], [f32; 3])> {
        self.poses.binary_search_by_key(&r, |p| p.0).ok().map(|i| (self.poses[i].1, self.poses[i].2))
    }

    /// The scale a script set on `r`, when it overrides the placement's.
    pub(crate) fn scale_of(&self, r: u32) -> Option<f32> {
        self.scales.binary_search_by_key(&r, |p| p.0).ok().map(|i| self.scales[i].1)
    }

    /// The destruction model `r` collides as, when it has one.
    pub(crate) fn model_of(&self, r: u32) -> Option<&str> {
        self.models.binary_search_by_key(&r, |p| p.0).ok().map(|i| self.models[i].1.as_str())
    }
}

/// A placement at the simulation's pose `pose` (position, Euler angles), when given.
pub fn at_pose(mut pl: Placement, pose: Option<([f32; 3], [f32; 3])>) -> Placement {
    if let Some((position, rotation)) = pose {
        pl.position = position;
        pl.rotation = rotation;
    }
    pl
}

/// A reference's collision, prepared.
pub struct RefShapes {
    /// The `refs.counts` outcomes `ref_collision` reported, in order.
    pub tallies: Vec<&'static str>,
    /// Water volumes of the model in the reference's frame (`RefCollision::water`).
    pub water: Vec<CollisionObject>,
    /// The shapes, when the reference has collision objects.
    pub prepared: Option<PreparedRef>,
    /// The collision object's node and body transforms, when the model has exactly one
    /// object and it is dynamic: physics can move the reference, and the body's pose
    /// gives the reference's (`crate::dropped::ref_pose_from_body`).
    pub dynamic_local: Option<fnv_collide::Iso>,
    /// A door that opens in place: its keyframed bodies follow its animation.
    pub door: Option<DoorBodies>,
    /// Any other reference whose model's sequences move its keyframed bodies (a gate, a
    /// lift, a drawbridge built as an activator): they follow the group its drawn model
    /// plays (`super::pose_groups`; issue #1396).
    pub animated: Option<AnimatedBodies>,
    /// The floors of the model's drawn geometry, for a reference whose collision stays
    /// where it was placed (not dynamic, not a door that opens in place).
    pub drawn: Option<Arc<DrawnFloors>>,
    /// The destruction model the collision was built from (`Job::models`).
    pub model: Option<String>,
}

/// The keyframed bodies of a door that opens in place (`crate::doors`), posed from its
/// model's "Open" and "Close" sequences.
#[derive(Clone)]
pub struct DoorBodies {
    pub anim: Arc<ModelAnim>,
    /// (object index in the reference's collision objects, node block, body transform)
    /// of each keyframed object.
    pub objects: Vec<(u16, usize, fnv_collide::Iso)>,
}

/// The keyframed bodies of a reference that is not a door opening in place, posed from
/// whichever of its model's sequences plays on it (`PlayGroup`, an idle, an activator's
/// Open and Close): the same shape as [`DoorBodies`], only the bodies a sequence moves.
pub type AnimatedBodies = DoorBodies;

/// Whether some sequence of `anim` moves the node of object `o`, which physics does not
/// move itself (keyframed or fixed: a dynamic body falls and is pushed on its own).
fn moved_by(anim: &ModelAnim, o: &CollisionObject) -> bool {
    o.motion != fnv_collide::Motion::Dynamic && anim.moves_block(o.node_block)
}

/// The model of a DOOR reference without XTEL (a door that opens in place).
fn in_place_door_model(src: &Source, pl: &Placement) -> Option<String> {
    if pl.teleport {
        return None;
    }
    let base = base_object(src.d.lo, src.d.schema, pl.base?)?;
    (&base.sig == b"DOOR").then(|| base.model_path()).flatten()
}

/// A reference of a prepared cell.
pub struct Entry {
    pub form_id: u32,
    /// `None` when its record could not be read.
    pub placement: Option<Placement>,
    pub shapes: Option<RefShapes>,
}

/// A cell ready to insert.
pub struct Prepared {
    pub cell: PhysCell,
    /// The landscape surface the terrain collider was built on (exterior squares with
    /// terrain): the LAND grid as stored or smoothed, as the renderer draws it.
    pub surface: Option<Surface>,
    pub terrain: Option<PreparedTerrain>,
    /// The job's references, in its (FormID) order.
    pub refs: Vec<Entry>,
    /// Time spent preparing, per part (on whichever thread prepared it).
    pub times: LoadTimes,
}

impl Prepared {
    /// A cell with nothing to insert: no terrain, no references.
    pub fn skipped(cell: PhysCell) -> Prepared {
        Prepared { cell, surface: None, terrain: None, refs: Vec::new(), times: LoadTimes::default() }
    }
}

/// Run `prepare` (a cell's preparation); a panic in it skips the cell instead of ending
/// the game (#6655: a panic inside the physics library while a cell was prepared stopped
/// the loader thread, and the same cell prepared again on the main thread ended the run).
/// The skipped cell counts as loaded with nothing in it, so it is not asked for again
/// until it unloads; the warning names it.
pub fn guarded_cell(cell: PhysCell, prepare: impl FnOnce() -> Prepared) -> Prepared {
    nvf_assets::guard::guarded(|| Ok(prepare())).unwrap_or_else(|e| {
        bevy::log::warn!("physics cell {cell:?} not prepared ({e}): skipped, it has no collision until it loads again");
        Prepared::skipped(cell)
    })
}

/// The terrain collider of an exterior cell on `surface`, built by `build`. A panic while
/// building it on a smoothed surface (#6655) falls back to the LAND grid as stored
/// (`stored`, the centre cell's heights: a mesh of another size, far fewer triangles), so
/// the cell keeps its ground; a panic on that too leaves the cell without terrain. Returns
/// the surface the collider was built on with it, logged when it is not `surface`.
pub(super) fn terrain_guarded(
    cell: PhysCell,
    surface: Surface,
    stored: Option<&[f32]>,
    build: impl Fn(&Surface) -> PreparedTerrain,
) -> (Option<Surface>, Option<PreparedTerrain>) {
    let first = nvf_assets::guard::guarded(|| Ok(build(&surface)));
    let e = match first {
        Ok(t) => return (Some(surface), Some(t)),
        Err(e) => e,
    };
    let fallback = stored.filter(|_| surface.side() != fnv_world::land::SIDE).map(Surface::stored);
    let Some(fallback) = fallback else {
        bevy::log::warn!("physics cell {cell:?}: terrain collider not built ({e}); the cell has no ground");
        return (None, None);
    };
    match nvf_assets::guard::guarded(|| Ok(build(&fallback))) {
        Ok(t) => {
            bevy::log::warn!("physics cell {cell:?}: terrain collider not built on the smoothed surface ({e}); built on the LAND grid as stored");
            (Some(fallback), Some(t))
        }
        Err(e2) => {
            bevy::log::warn!("physics cell {cell:?}: terrain collider not built ({e}; as stored: {e2}); the cell has no ground");
            (None, None)
        }
    }
}

/// Queue the whole support ring before waiting for it. Return results in the original
/// order so the caller can keep Rapier's cell and body insertion order.
pub(super) fn arrival(work: Vec<super::loader::Work>) -> impl Iterator<Item = Prepared> {
    let pool = nvf_assets::read_pool::read_pool();
    let jobs: Vec<_> = work.into_iter().map(|work| pool.spawn(async move { work() })).collect();
    jobs.into_iter().map(bevy::tasks::block_on)
}

/// Prepare a cell: terrain, then every reference's collision (in the world or not).
pub fn cell(src: &Source, job: &Job) -> Prepared {
    let mut times = LoadTimes::default();
    let d = &src.d;
    let mut out =
        Prepared { cell: job.cell, surface: None, terrain: None, refs: Vec::with_capacity(job.refs.len()), times: LoadTimes::default() };
    if let (PhysCell::Exterior(x, y), Some(land)) = (job.cell, job.land) {
        let t = Instant::now();
        let mut ids = job.lands;
        ids[1][1] = Some(land);
        let heights = load_heights(d.lo, d.schema, &ids, job.surface.is_smoothed());
        times.records += ms_since(t);
        let t = Instant::now();
        if let Some(s) = Surface::new(&block_of(&heights), job.surface) {
            (out.surface, out.terrain) =
                terrain_guarded(job.cell, s, heights[1][1].as_deref(), |s| PreparedTerrain::from_surface(&src.params, (x, y), s));
        }
        times.shapes += ms_since(t);
    }
    for &r in &job.refs {
        let t = Instant::now();
        let mut pl = d.index.placement(d.lo, d.schema, r).map(|pl| at_pose(pl, job.pose_of(r)));
        if let Some(s) = job.scale_of(r) {
            pl = pl.filter(|_| s > crate::sim::MIN_DRAWN_SCALE).map(|mut pl| {
                pl.scale = s;
                pl
            });
        }
        times.records += ms_since(t);
        let shapes = pl.as_ref().map(|pl| reference(src, pl, job.model_of(r), &mut times));
        out.refs.push(Entry { form_id: r, placement: pl, shapes });
    }
    out.times = times;
    out
}

/// A placed reference with more than one dynamic collision object (a hanging lamp and its
/// chain, a globe on its stand, a bucket and its handle: the parts the model's constraints
/// join) keeps them keyframed where it was placed (physics.md §4.3.1): the constraints are
/// not modelled, so the parts fell apart, and the reference is drawn where it was placed
/// whatever its bodies do. Tallied as `jointed_held`. A destroyed car's hulk
/// (`vehicles\carhulk01.nif`: doors, hood, trunk, chassis, no constraints) is held so
/// too, until the drawing lets its parts fall (nvforever `wrecks.rs`), and so is a
/// moveable static of loose parts a script enables (Calvert Mansion's ceiling planks,
/// #7224: `script_draw::ScriptDrawnLoose`), let go awake once its collision is in.
fn hold_jointed(objects: &mut [fnv_collide::CollisionObject], tallies: &mut Vec<&'static str>) {
    use fnv_collide::Motion;
    if objects.iter().filter(|o| o.motion == Motion::Dynamic).count() < 2 {
        return;
    }
    for o in objects.iter_mut().filter(|o| o.motion == Motion::Dynamic) {
        o.motion = Motion::Keyframed;
    }
    tallies.push("jointed_held");
}

/// The record types of the things the player carries [design: as the world's drawing
/// counts items, nvforever `world.rs`].
fn is_item_base(sig: &[u8; 4]) -> bool {
    matches!(sig, b"WEAP" | b"ARMO" | b"AMMO" | b"MISC" | b"ALCH" | b"BOOK" | b"KEYM" | b"NOTE" | b"IMOD" | b"CHIP" | b"CMNY" | b"CCRD")
}

/// A placed item whose model is several dynamic bodies (a teddy bear: six on five limited
/// hinges) is joined into one rigid body as a dropped one is ([`super::one_dynamic_body`]),
/// instead of being held by [`hold_jointed`]: held, the grab key found no loose body on it,
/// and shots and blasts could not move it (#3428). It moves as one piece in the pose its
/// file draws [design: the hinges are not simulated]. Fixtures (a hanging lamp) are not
/// items and stay held. One posed from its XRGD is joined in that pose. Tallied as
/// `jointed_item_joined` (an item) or `jointed_pair_joined` (a moveable static, below).
///
/// A moveable static of exactly two dynamic bodies and nothing else is joined too (#9037):
/// the bucket and its handle (`clutter\junk\bucket01.nif`), the flat mop, the globe on its
/// stand. Held, TTW's Jury Street bucket stayed in the air once the pot under it was taken,
/// and the trap's balls could not knock it over. Moveable statics of three or more (the
/// skeletons' and gore's ragdolls), and any with a fixed part (a hanging lamp's mount),
/// stay held [design; observed: `fnvtool collide objects` over the base game's and
/// Fallout 3's meshes, every placed moveable static of FalloutNV.esm and TTW's interiors
/// whose model is two or more dynamic bodies and nothing else: bucket01, flatmop01,
/// globe01 and gorycorpseparts(02) have two, the skeletons and gore three or more].
pub(super) fn join_jointed_item(base_sig: Option<[u8; 4]>, objects: &mut Vec<CollisionObject>, tallies: &mut Vec<&'static str>) {
    let item = base_sig.as_ref().is_some_and(is_item_base);
    let loose_pair = base_sig == Some(*b"MSTT") && objects.len() == 2;
    if !item && !loose_pair {
        return;
    }
    if let Some(one) = super::one_dynamic_body(objects) {
        *objects = vec![one];
        tallies.push(if item { "jointed_item_joined" } else { "jointed_pair_joined" });
    }
}

/// A jointed clutter object its designer left posed (`XRGD`, a fallen skeleton: dead-on-spawn.md
/// §5.1): its collision objects put where the drawing puts their nodes
/// (`nvforever::clutter_pose`), entry k on object k's node under its parent, the other nodes
/// as in the file. The same count rule as the drawing (`fnv_world::xrgd::matching`, so a
/// skeleton part copied with a whole skeleton's `XRGD` poses from the first entries, and
/// a lone body on the mesh root from its first, issue #6068). A body on the mesh root
/// keeps the reference's place (`NodeTree::pose_objects`). `false` (objects untouched)
/// when the entries do not fit, or when every body is on the root (nothing to move: the
/// file's own pose, as the drawing's `clutter_pose::drawn` leaves it).
pub(super) fn pose_stored(tree: &NodeTree, bones: &[fnv_world::xrgd::Bone], objects: &mut [CollisionObject]) -> bool {
    if objects.iter().all(|o| tree.is_root(o.node_block)) {
        return false;
    }
    let lone_on_root = matches!(objects, [one] if tree.is_root(one.node_block));
    let Ok(n) = fnv_world::xrgd::matching(bones.len(), objects.len(), lone_on_root) else { return false };
    let bones = &bones[..n];
    if !bones.iter().all(|b| b.position.iter().chain(&b.angles).all(|v| v.is_finite())) {
        return false;
    }
    let locals: Vec<Iso> = bones.iter().map(|b| Iso { translation: b.position, rotation: b.rotation() }).collect();
    tree.pose_objects(objects, &locals)
}

/// A placed static (base STAT, or a static collection SCOL) never moves, whatever its
/// model's Havok data says: its dynamic bodies are made fixed (physics.md §4.3.2;
/// playtest list 5 item 59). Tallied as `static_base_fixed`.
///
/// [observed: the three motorcycles outside the Goodsprings saloon are STAT
/// `Motorcycle01Static` references whose model, `vehicles\motorcycle01.nif`, has one dynamic
/// body (Props layer, 600 kg), the same model as the MSTT `Motorcycle01`; the owner reports
/// they do not move in the game. 1,131 STAT and 19 SCOL references placed in FalloutNV.esm use a
/// model with dynamic bodies, most of them `1stPerson…` weapon statics; hypothesis: the
/// game simulates Havok only for the moveable record types]
pub(super) fn fix_static_base(base_sig: Option<[u8; 4]>, objects: &mut [fnv_collide::CollisionObject], tallies: &mut Vec<&'static str>) {
    use fnv_collide::Motion;
    if !matches!(base_sig.as_ref(), Some(b"STAT" | b"SCOL")) || !objects.iter().any(|o| o.motion == Motion::Dynamic) {
        return;
    }
    for o in objects.iter_mut().filter(|o| o.motion == Motion::Dynamic) {
        o.motion = Motion::Static;
    }
    tallies.push("static_base_fixed");
}

/// Prepare one placed reference's collision (`fnv_phys::ref_collision`, the rule
/// `fnvtool phys cell` uses), its dynamic bodies asleep, a static's fixed
/// ([`fix_static_base`]), a posed one's put in its stored pose ([`pose_stored`]) and a
/// jointed object's held ([`hold_jointed`]). A panic while preparing it (bad data met by
/// a bug of ours, `nvf_assets::guard`) leaves that reference without collision, logged.
pub fn reference(src: &Source, pl: &Placement, model: Option<&str>, times: &mut LoadTimes) -> RefShapes {
    nvf_assets::guard::guarded(|| Ok(reference_unguarded(src, pl, model, times))).unwrap_or_else(|e| {
        bevy::log::warn!("phys: 0x{:08X}: collision not prepared ({e}); the reference has none", pl.form_id);
        RefShapes { tallies: vec!["prepare_failed"], water: Vec::new(), prepared: None, dynamic_local: None, door: None, animated: None, drawn: None, model: None }
    })
}

fn reference_unguarded(src: &Source, pl: &Placement, model: Option<&str>, times: &mut LoadTimes) -> RefShapes {
    let t0 = Instant::now();
    let before = *times;
    let mut tallies = Vec::new();
    // A door with an animation keeps its moving parts even when it starts open: they are
    // posed from the animation (`fnv_phys::RefCollisionOptions::posed_doors`).
    let anim = match (&src.data, in_place_door_model(src, pl)) {
        (Some(data), Some(path)) => src.models.door_anim(data, &path, times),
        _ => None,
    };
    let in_place_door = anim.is_some();
    let options = RefCollisionOptions { posed_doors: in_place_door, model };
    let mut models = src.data.as_ref().map(|data| Models { data, cache: &src.models, times: &mut *times });
    let rc = ref_collision_with(
        src.d.lo,
        src.d.schema,
        pl,
        models.as_mut().map(|m| m as &mut dyn ModelCollision),
        &mut |what| tallies.push(what),
        options,
    );
    let in_models = (times.read - before.read) + (times.parse - before.parse) + (times.convert - before.convert);
    times.records += ms_since(t0) - in_models;
    let mut rc = rc;
    let model_path = match model {
        Some(m) => fnv_world::placed::archive_path(m),
        None => pl.base.and_then(|b| base_object(src.d.lo, src.d.schema, b)).and_then(|b| b.world_model_path()),
    };
    fix_static_base(rc.base_sig, &mut rc.objects, &mut tallies);
    let posed = match (&src.data, rc.base_sig, &model_path) {
        (Some(data), Some(sig), Some(path)) if fnv_world::xrgd::posable(&sig) && !rc.objects.is_empty() => fnv_world::xrgd::stored(src.d.lo, pl.form_id)
            .zip(src.models.tree(data, path, times))
            .is_some_and(|(bones, tree)| pose_stored(&tree, &bones, &mut rc.objects)),
        _ => false,
    };
    if posed {
        tallies.push("xrgd_posed");
        bevy::log::info!("phys: 0x{:08X} {}: collision posed from XRGD ({} bodies)", pl.form_id, model_path.as_deref().unwrap_or(""), rc.objects.len());
    }
    // After the pose: an item its designer left posed (a teddy bear lying on its side,
    // XRGD) is joined in that pose, as its drawing shows it.
    join_jointed_item(rc.base_sig, &mut rc.objects, &mut tallies);
    hold_jointed(&mut rc.objects, &mut tallies);
    // Not a door that opens in place, nor an actor: its bodies that a sequence moves
    // follow what its drawn model plays (issue #1396), keyframed (a fixed one under a
    // moving node is made keyframed: it would stay where the file stores it). Read from
    // the model it collides with (a destruction model's own, when it has one).
    let animated = match (&src.data, &model_path) {
        (Some(data), Some(path)) if !in_place_door && !posed && !rc.base_sig.is_some_and(|s| fnv_phys::placed::is_actor_base(&s)) => {
            src.models.anim(data, path, times).and_then(|anim| {
                let objects: Vec<_> = rc
                    .objects
                    .iter_mut()
                    .enumerate()
                    .filter(|(_, o)| moved_by(&anim, o))
                    .map(|(i, o)| {
                        o.motion = fnv_collide::Motion::Keyframed;
                        (i as u16, o.node_block, o.body_transform)
                    })
                    .collect();
                (!objects.is_empty()).then_some(AnimatedBodies { anim, objects })
            })
        }
        _ => None,
    };
    if let Some(a) = &animated {
        tallies.push("animated_collision");
        bevy::log::debug!("phys: 0x{:08X} {}: {} collision bodies follow its sequences", pl.form_id, model_path.as_deref().unwrap_or(""), a.objects.len());
    }
    // Clutter starts asleep (physics.md §4.3.1).
    let prepared = (!rc.objects.is_empty()).then(|| {
        let t = Instant::now();
        let p = PreparedRef::new(&src.params, &RefPose::from_placement(pl), &rc.objects).asleep();
        times.shapes += ms_since(t);
        p
    });
    let dynamic_local = match rc.objects.as_slice() {
        [o] if o.motion == fnv_collide::Motion::Dynamic => Some(o.node_transform.compose(&o.body_transform)),
        _ => None,
    };
    let door = anim.map(|anim| DoorBodies {
        anim,
        objects: rc
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.motion == fnv_collide::Motion::Keyframed)
            .map(|(i, o)| (i as u16, o.node_block, o.body_transform))
            .collect(),
    });
    // A posed object's drawn floors would be the file's unposed geometry; so would an
    // animated one's once it moves.
    let fixed = prepared.is_some() && dynamic_local.is_none() && door.is_none() && animated.is_none() && !posed;
    let drawn = match (&src.data, model_path) {
        (Some(_), Some(path)) if fixed => src.models.drawn(&path),
        _ => None,
    };
    RefShapes { tallies, water: rc.water, prepared, dynamic_local, door, animated, drawn, model: model.map(str::to_string) }
}
