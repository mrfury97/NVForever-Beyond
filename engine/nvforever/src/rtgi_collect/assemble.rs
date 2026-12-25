//! What the bounce light's solver takes ([`nvf_rtgi`]) of what a room was seen to draw in one frame
//! ([`Observed`]): the meshes read again by their NIF block or copied as they were, the textures'
//! levels that rays read, the materials, instances, lamps and rooms in one order that does not depend
//! on the order they were seen in, and the floor's seeds (docs/design/rtgi-collect.md "Putting it
//! together") [design]. Pure: the files come through [`Files`], and nothing is kept between calls.

use bevy::shape::Aabb3d;
use fnv_nav::NavMeshRecord;
use nvf_assets::model::geometry::MeshSource;
use nvf_assets::texture::levels::{Drawn, ImageSource, Lost};
use nvf_rtgi::{Cancel, Cone, Cull, Directional, Failed, Floor, FloorLimits, Instance, Lamp, Level, LightState, Material, Mesh, Room, SceneInput, Seeds, Texture, V3};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

mod translucent;

/// What a room drew in one frame, as plain data; indices are into its own lists.
#[derive(Clone, Debug, Default)]
pub(crate) struct Observed {
    pub instances: Vec<Seen>,
    /// Emissive blended shapes. These never become ray geometry or RT-effect parts.
    pub emissive_blends: Vec<Seen>,
    /// Dwell fractions for cycling exterior sources, indexed by captured material.
    pub source_phases: BTreeMap<usize, Vec<(usize, f32)>>,
    pub meshes: Vec<MeshSeen>,
    /// Their textures are indices into `textures`.
    pub materials: Vec<Material>,
    pub textures: Vec<TextureSeen>,
    pub lamps: Vec<LampSeen>,
    pub directionals: Vec<Directional>,
    pub ambient: [f32; 3],
    pub rooms: Vec<Room>,
}

/// A drawn shape: its reference, mesh, material and place, and what the capture saw of it beside
/// (its entity, whether it is a light's fixture, what may move it).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    pub reference: u32,
    pub mesh: usize,
    pub material: usize,
    pub world_from_local: [[f32; 4]; 3],
    pub part: PartSeen,
}

/// What may move a drawn shape while the visit lasts, as the capture and the records tell; the RT
/// effects take such shapes out of their static copy of the room and place them anew as they move
/// (rt_shadows/split.rs) [design]. The bounce light's room takes every shape alike: none of this
/// changes its scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Moves {
    #[default]
    No,
    /// Under a door that opens in place (doors.rs `DoorRig`: a DOOR reference without XTEL whose
    /// model has "Open" and "Close" sequences, posed whenever its state changes).
    Door,
    /// Under another rig whose nodes are posed while the game runs: an activator's sequences
    /// (activators.rs), a swing trap (swing_traps.rs), a wreck's loose parts (wrecks.rs), a group a
    /// script plays (object_anims.rs), an idle (nvf_assets `Playing`).
    Rig,
    /// The reference's collision is one dynamic body, which physics moves (nvf_play phys.rs: placed
    /// clutter, `placed_dynamic`; a dropped item, `created` with a dynamic body).
    Physics,
    /// The reference's base is a record a reference can pick up (world.rs `is_item`): taken, it goes.
    Item,
}

/// What the capture saw of a shape beside its surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PartSeen {
    pub entity: bevy::prelude::Entity,
    pub reference: u32,
    /// A light fixture's shape (light_shadows.rs `LightFixture`: a lamp's model or a light's own).
    pub fixture: bool,
    pub moves: Moves,
    /// The reference's base is a DOOR record (told on the worker).
    pub door: bool,
}

impl Default for PartSeen {
    fn default() -> PartSeen {
        PartSeen { entity: bevy::prelude::Entity::PLACEHOLDER, reference: 0, fixture: false, moves: Moves::No, door: false }
    }
}

/// What may move a shape, as the capture sees it: a rig above it first, then physics (one dynamic
/// body), then a reference made while the game runs (its FormID from `fnv_sim::FormId::FIRST_DYNAMIC`,
/// a dropped or placed item that has no placement record and may be taken; nvf_play dropped.rs).
pub(crate) fn moves_of(rig: Moves, physics: bool, reference: u32) -> Moves {
    if rig != Moves::No {
        rig
    } else if physics {
        Moves::Physics
    } else if reference >= fnv_sim::FormId::FIRST_DYNAMIC.0 {
        Moves::Item
    } else {
        Moves::No
    }
}

/// A shape of the room as the RT effects take it, one an instance of the scene, in its order: what
/// the capture saw ([`PartSeen`]; an item by its record), where it was then, and its mesh's box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Part {
    pub seen: PartSeen,
    pub world_from_local: [[f32; 4]; 3],
    /// The mesh's corners' box in its own space (none for a mesh without corners).
    pub local_box: Option<([f32; 3], [f32; 3])>,
}

/// Where a drawn mesh's arrays are had from.
#[derive(Clone, Debug)]
pub(crate) enum MeshSeen {
    /// A shape of a model's file, read again by its block; its box as drawn.
    Block { source: MeshSource, drawn: Option<Aabb3d> },
    /// Arrays the main world still had in the frame (a morph, a private copy), copied then.
    Live(Mesh),
    /// Neither: a surface that cannot be had, which refuses the visit unless only actors draw it.
    Lost,
}

/// A drawn base colour or glow texture: its file as drawn, or why it is not had.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TextureSeen {
    File(ImageSource, Drawn),
    Lost(String),
}

impl TextureSeen {
    fn path(&self) -> Option<&str> {
        match self {
            Self::File(source, _) => Some(&source.path),
            Self::Lost(_) => None,
        }
    }
}

/// A lamp that shines, in display values; a spot's direction (unit) and half angles (radians).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LampSeen {
    pub position: [f32; 3],
    pub display: [f32; 3],
    pub range: f32,
    pub cone: Option<([f32; 3], f32, f32)>,
}

/// The files of the game as the assembly reads them.
pub(crate) trait Files {
    type File: AsRef<[u8]>;
    fn model_file(&self, path: &str, max_bytes: usize) -> Result<Self::File, String>;
    fn texture_file(&self, path: &str) -> Result<Self::File, Lost>;
    /// The arrays of these shapes of a model's file (block, name and the drawn mesh's box), in
    /// that order; an error for the file as a whole.
    fn meshes(&self, file: &Self::File, wanted: &[(u32, &str, Option<Aabb3d>)]) -> Result<Vec<Mesh>, String>;
    /// The levels of a texture that rays read (`texture::levels::read`).
    fn texture(&self, file: &Self::File, from: &ImageSource, drawn: &Drawn, tested: bool) -> Result<Texture, Lost>;
    /// Whether a placed reference's base is an actor or a creature.
    fn actor(&self, reference: u32) -> bool;
    /// Whether a placed reference's base is an item a reference can pick up (the RT effects' parts
    /// alone; nothing of the bounce light's scene).
    fn takeable(&self, _reference: u32) -> bool {
        false
    }
    /// Whether a placed reference's base is a DOOR record (the RT effects' door check alone).
    fn door(&self, _reference: u32) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum SamplerBudget {
    /// The sampler gets one eighth of the time left before the visit gives up.
    Entry(Instant),
    Window(Duration),
}

/// Outdoor workers have no loading-screen deadline. Allow one source-watch poll (500 ms)
/// from sampler start. A new window proceeds without glow cards on expiry. An in-place
/// relight keeps the installed samples until the driver's next retry.
pub(crate) const WINDOW_SAMPLING: SamplerBudget = SamplerBudget::Window(Duration::from_millis(500));

/// [design] The most of what is put together, each looked at before the work it bounds; the
/// capture has its own (capture.rs).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub sampling: Option<SamplerBudget>,
    pub instances: usize,
    pub files: usize,
    pub textures: usize,
    pub lamps: usize,
    pub rooms: usize,
    /// Of all the instances.
    pub triangles: usize,
    /// Arrays and texels.
    pub bytes: usize,
    /// The RT effects' parts are made (their aid's hard arm): the records asked and the meshes'
    /// boxes found; else `Collected::parts` is empty and none of that work is done.
    pub parts: bool,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { sampling: None, instances: 20_000, files: 4096, textures: 4096, lamps: 4096, rooms: 1024, triangles: 1_000_000, bytes: 64 << 20, parts: false }
    }
}

/// Why there is no result: asked to stop, or a reason for the stock light.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Stop {
    Cancelled,
    Refused(String),
}

fn refused<T>(why: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Refused(why.into()))
}

fn stop(f: Failed) -> Stop {
    match f {
        Failed::Cancelled => Stop::Cancelled,
        Failed::Unavailable(reason) => Stop::Refused(format!("the floor: {reason}")),
        other => Stop::Refused(format!("the floor: {other:?}")),
    }
}

/// What the putting together found, for the aid's line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Tally {
    /// Instances left out as an actor's by their reference's record.
    pub actors: usize,
    pub files: usize,
    /// Meshes copied in the frame.
    pub live: usize,
    /// Opaque textures that are not had, as one texel: those without a decoder here (BC7, BC4,
    /// BC5; grey) and the rest (white).
    pub grey: usize,
    pub white: usize,
    pub triangles: usize,
    pub bytes: usize,
    pub emitters: usize,
    pub with_glow: usize,
    pub emitting_shapes: usize,
    pub translucent_sources: usize,
    pub translucent_samples: usize,
    pub translucent_dropped: usize,
    pub translucent_folded: usize,
    pub translucent_zero_area: usize,
    pub translucent_clamp_radius: f32,
    pub translucent_timed_out: bool,
}

impl Tally {
    fn translucent_line(&self) -> Option<String> {
        if self.translucent_timed_out {
            return Some(format!("rtgi translucent: sampler budget exhausted, 0 samples from 0 placed sources, {} shapes omitted; continuing room solve", self.translucent_dropped));
        }
        if self.translucent_samples == 0 && self.translucent_dropped == 0 {
            return None;
        }
        let mut line = format!("rtgi translucent: {} samples from {} placed sources, {} shapes omitted, {} zero-area samples omitted",
            self.translucent_samples, self.translucent_sources, self.translucent_dropped, self.translucent_zero_area);
        if self.translucent_folded > 0 {
            use std::fmt::Write;
            let _ = write!(line, ", {} octants folded; half-sphere cap can clip folded samples within {:.3} units", self.translucent_folded, self.translucent_clamp_radius);
        }
        Some(line)
    }
}

/// The solver's input for one visit (`nvf_rtgi::prepare`, `solve`, `fit`).
#[derive(Clone, Debug)]
pub(crate) struct Collected {
    pub scene: SceneInput,
    /// Alpha-weighted surface emission in the same world space as the captured shapes.
    pub emission_samples: Vec<nvf_rtgi::EmissionSample>,
    pub light: LightState,
    /// The lamps as seen, in the light's order: a cone's angles, which `Cone` keeps to itself.
    pub lamps: Vec<LampSeen>,
    /// The floor's triangles in the order they were read; `Floor::new` sorts its own.
    pub floor: Vec<[V3; 3]>,
    pub rooms: Vec<Room>,
    pub seeds: Seeds,
    pub tally: Tally,
    /// Of each of the scene's instances, in its order, the shape as the RT effects take it.
    pub parts: Vec<Part>,
}

/// The shapes wanted of one file by block: name and drawn box.
type Shapes<'a> = BTreeMap<u32, (&'a str, Option<Aabb3d>)>;

/// Whether two drawn boxes are the same, bit for bit (none is the same as none).
fn same_box(a: Option<Aabb3d>, b: Option<Aabb3d>) -> bool {
    let bits = |x: Option<Aabb3d>| x.map(|x| [x.min, x.max].map(|p| p.to_array().map(f32::to_bits)));
    bits(a) == bits(b)
}

/// A float as an integer of the same order as `total_cmp`.
fn bits(f: f32) -> u32 {
    let b = f.to_bits();
    if (b >> 31) == 1 {
        !b
    } else {
        b | (1 << 31)
    }
}

fn all_bits<'a>(fs: impl IntoIterator<Item = &'a f32>) -> Vec<u32> {
    fs.into_iter().map(|f| bits(*f)).collect()
}

/// A mesh's order among those not of a file: by its lengths, then its bits.
fn content(m: &Mesh) -> (Vec<usize>, Vec<u32>) {
    let lengths = vec![m.positions.len(), m.normals.len(), m.uv0.len(), m.colors.len(), m.indices.len()];
    let floats = m.positions.iter().flatten().chain(m.normals.iter().flatten()).chain(m.uv0.iter().flatten()).chain(m.colors.iter().flatten());
    (lengths, all_bits(floats).into_iter().chain(m.indices.iter().copied()).collect())
}

fn mesh_bytes(m: &Mesh) -> usize {
    12 * m.positions.len() + 12 * m.normals.len() + 8 * m.uv0.len() + 16 * m.colors.len() + 4 * m.indices.len()
}

fn texture_bytes(t: &Texture) -> usize {
    t.levels.iter().map(|l| 4 * l.texels.len()).sum()
}

/// One texel for an opaque texture that is not had.
fn texel(value: u8, srgb: bool, wrap: [nvf_rtgi::Wrap; 2]) -> Texture {
    Texture { levels: vec![Level { width: 1, height: 1, texels: vec![[value, value, value, 255]] }], srgb, wrap }
}

/// Every 256 items `cancel` is asked.
fn go_on(i: usize, cancel: Cancel) -> Result<(), Stop> {
    if i.is_multiple_of(256) && cancel() {
        return Err(Stop::Cancelled);
    }
    Ok(())
}

fn most(what: &str, n: usize, most: usize) -> Result<(), Stop> {
    if n > most {
        return refused(format!("{n} {what}, more than the {most} allowed"));
    }
    Ok(())
}

/// The first three of a list and how many there are.
fn named(items: &[String]) -> String {
    let first: Vec<&str> = items.iter().take(3).map(String::as_str).collect();
    format!("{} ({} in all)", first.join(", "), items.len())
}

/// The solver's input of what was seen, `floor` the navmesh's triangles of the cell ([`walked`]).
/// Actors are left out by their records first; then a surface that is not had, a file that is not,
/// a texture that is not had where a surface tests its alpha, and any limit refuse the visit.
/// `cancel` is asked before every file and texture and every 256 references or items.
pub(crate) fn assemble(seen: Observed, floor: Vec<[V3; 3]>, files: &impl Files, limits: &Limits, cancel: Cancel) -> Result<Collected, Stop> {
    let mut tally = Tally::default();
    most("instances", seen.instances.len(), limits.instances)?;
    most("lamps", seen.lamps.len() + seen.directionals.len(), limits.lamps)?;
    most("rooms", seen.rooms.len(), limits.rooms)?;

    // Actors by their records, each reference asked once.
    let mut actor = BTreeMap::new();
    for (i, s) in seen.instances.iter().enumerate() {
        go_on(i, cancel)?;
        actor.entry(s.reference).or_insert_with(|| files.actor(s.reference));
    }
    let kept: Vec<Seen> = seen.instances.iter().filter(|s| !actor[&s.reference]).copied().collect();
    tally.actors = seen.instances.len() - kept.len();
    let lost: Vec<String> = kept.iter().filter(|s| matches!(seen.meshes[s.mesh], MeshSeen::Lost)).map(|s| format!("{:#010x}", s.reference)).collect();
    if !lost.is_empty() {
        return refused(format!("surfaces with no file and no arrays: references {}", named(&lost)));
    }

    // Meshes: of files by path and block, one file open at a time; copied ones by content.
    let mut is_used = vec![false; seen.meshes.len()];
    for s in &kept {
        is_used[s.mesh] = true;
    }
    let used = |m: usize| is_used[m];
    let mut by_file: BTreeMap<&str, Shapes> = BTreeMap::new();
    for seen_mesh in seen.meshes.iter().enumerate().filter(|(m, _)| used(*m)).map(|(_, s)| s) {
        if let MeshSeen::Block { source, drawn } = seen_mesh {
            // Every mesh of one block must say the same of it, whichever was seen first.
            match by_file.entry(&source.path).or_default().entry(source.block) {
                std::collections::btree_map::Entry::Vacant(v) => {
                    v.insert((&source.name, *drawn));
                }
                std::collections::btree_map::Entry::Occupied(o) if o.get().0 == source.name && same_box(o.get().1, *drawn) => {}
                std::collections::btree_map::Entry::Occupied(_) => return refused(format!("{} block {}: two drawn meshes of it disagree on its name or box", source.path, source.block)),
            }
        }
    }
    most("model files", by_file.len(), limits.files)?;
    let mut read: BTreeMap<(&str, u32), Mesh> = BTreeMap::new();
    let mut shared = translucent::Shared::new(&seen);
    for (path, shapes) in &by_file {
        if cancel() {
            return Err(Stop::Cancelled);
        }
        let wanted: Vec<(u32, &str, Option<Aabb3d>)> = shapes.iter().map(|(block, (name, drawn))| (*block, *name, *drawn)).collect();
        let file = files.model_file(path, usize::MAX).map_err(|e| Stop::Refused(format!("{path}: {e}")))?;
        let arrays = files.meshes(&file, &wanted).map_err(|e| Stop::Refused(format!("{path}: {e}")))?;
        shared.keep(path, Some(file));
        if arrays.len() != wanted.len() {
            return refused(format!("{path}: {} shapes read for {}", arrays.len(), wanted.len()));
        }
        for ((block, ..), mesh) in wanted.iter().zip(arrays) {
            tally.bytes += mesh_bytes(&mesh);
            most("bytes of arrays and texels", tally.bytes, limits.bytes)?;
            read.insert((path, *block), mesh);
        }
    }
    tally.files = by_file.len();
    let mut live: BTreeMap<(Vec<usize>, Vec<u32>), &Mesh> = BTreeMap::new();
    for seen_mesh in seen.meshes.iter().enumerate().filter(|(m, _)| used(*m)).map(|(_, s)| s) {
        if let MeshSeen::Live(mesh) = seen_mesh {
            if live.insert(content(mesh), mesh).is_none() {
                tally.bytes += mesh_bytes(mesh);
            }
        }
    }
    tally.live = live.len();
    most("bytes of arrays and texels", tally.bytes, limits.bytes)?;
    // Numbered in that order: files' first, by path and block, then the copied ones by content.
    let file_number: BTreeMap<(&str, u32), usize> = read.keys().enumerate().map(|(n, k)| (*k, n)).collect();
    let live_number: BTreeMap<&(Vec<usize>, Vec<u32>), usize> = live.keys().enumerate().map(|(n, k)| (k, read.len() + n)).collect();
    let mesh_number = |m: usize| match &seen.meshes[m] {
        MeshSeen::Block { source, .. } => file_number[&(source.path.as_str(), source.block)],
        MeshSeen::Live(mesh) => live_number[&content(mesh)],
        MeshSeen::Lost => unreachable!("refused above"),
    };
    let numbers: Vec<Option<usize>> = (0..seen.meshes.len()).map(|m| used(m).then(|| mesh_number(m))).collect();
    let meshes: Vec<Mesh> = read.into_values().chain(live.into_values().cloned()).collect();

    // Textures: the levels read where any material that is drawn tests the alpha.
    let materials_used: Vec<usize> = {
        let mut m: Vec<usize> = kept.iter().map(|s| s.material).collect();
        m.sort_unstable();
        m.dedup();
        m
    };
    let mut tested = vec![false; seen.textures.len()];
    let mut wanted_textures = vec![false; seen.textures.len()];
    for m in &materials_used {
        if let Some(t) = seen.materials[*m].glow {
            wanted_textures[t] = true;
        }
        if let Some(t) = seen.materials[*m].texture {
            wanted_textures[t] = true;
            tested[t] |= seen.materials[*m].cutoff > 0.0;
        }
    }
    most("textures", wanted_textures.iter().filter(|w| **w).count(), limits.textures)?;
    let mut missing = vec![false; seen.textures.len()];
    // Each texture with its file and usage; its order's key borrows its texels rather than
    // copying them (#8341: a copy in the key and another in the list held three times the bytes).
    let mut textures: BTreeMap<usize, (&str, u8, Texture)> = BTreeMap::new();
    let mut wanted: Vec<_> = seen.textures.iter().enumerate().filter(|(t, _)| wanted_textures[*t]).collect();
    if !seen.emissive_blends.is_empty() {
        wanted.sort_by_key(|(_, t)| t.path());
    }
    for views in wanted.chunk_by(|(_, a), (_, b)| a.path() == b.path()) {
        if cancel() {
            return Err(Stop::Cancelled);
        }
        let path = views[0].1.path();
        let file = path.map(|path| files.texture_file(path));
        for &(t, from) in views {
            if cancel() {
                return Err(Stop::Cancelled);
            }
            let (got, path, usage) = match from {
                TextureSeen::File(source, drawn) => {
                    let got = file.as_ref().expect("file view").as_ref().map_err(Clone::clone)
                        .and_then(|f| files.texture(f, source, drawn, tested[t]));
                    (got, source.path.as_str(), source.usage as u8)
                }
                TextureSeen::Lost(why) => (Err(Lost::Broken(why.clone())), "", 0),
            };
            let wrap = match from {
                TextureSeen::File(_, d) => d.wrap,
                TextureSeen::Lost(_) => [nvf_rtgi::Wrap::Repeat; 2],
            };
            let srgb = matches!(from, TextureSeen::File(_, d) if d.format.is_srgb());
            missing[t] = got.is_err();
            let texture = match got {
                Ok(texture) => texture,
                Err(why) if tested[t] => return refused(format!("texture {path}: {why:?}, and a surface tests its alpha")),
                Err(Lost::Undecoded(_)) => {
                    tally.grey += 1;
                    texel(128, srgb, wrap)
                }
                Err(_) => {
                    tally.white += 1;
                    texel(255, srgb, wrap)
                }
            };
            tally.bytes += texture_bytes(&texture);
            most("bytes of arrays and texels", tally.bytes, limits.bytes)?;
            textures.insert(t, (path, usage, texture));
        }
        if let Some((path, file)) = path.zip(file) {
            shared.keep(path, file.ok());
        }
    }
    let tex_numbers = texture_numbers(textures.iter().map(|(t, (path, usage, texture))| (*t, TextureKey::of(path, *usage, texture))));
    let texture_number = |t: usize| tex_numbers.of[&t];
    // Moved, not copied: the first of equal ones (they are equal to the texel) kept.
    let mut texture_list: Vec<Option<Texture>> = (0..tex_numbers.count).map(|_| None).collect();
    for (t, (_, _, texture)) in textures {
        texture_list[tex_numbers.of[&t]].get_or_insert(texture);
    }

    // Materials, merged only when all of it is equal.
    let renumbered = |m: usize| {
        let mut m = seen.materials[m];
        // A white fallback in a glow slot would turn an unreadable screen into a luminous panel.
        if m.glow.is_some_and(|t| missing[t]) {
            m.emission = [0.0; 3];
            m.glow = None;
        }
        m.texture = m.texture.map(texture_number);
        m.glow = m.glow.map(texture_number);
        m
    };
    let mut material_keys: Vec<(MaterialKey, usize)> = materials_used.iter().map(|m| (MaterialKey::of(&renumbered(*m)), *m)).collect();
    material_keys.sort();
    material_keys.dedup_by(|a, b| a.0 == b.0);
    let material_number = |m: usize| material_keys.binary_search_by(|(k, _)| k.cmp(&MaterialKey::of(&renumbered(m)))).expect("a key of its own");
    let materials: Vec<Material> = material_keys.iter().map(|(_, m)| renumbered(*m)).collect();

    // Instances by reference, mesh, place and material; equal ones both stay. Each keeps what the
    // capture saw of its shape beside it, for the RT effects (an item by its record, each reference
    // asked once); none of that is in the order or the scene.
    let mut records: BTreeMap<u32, (bool, bool)> = BTreeMap::new();
    let mut instances: Vec<(u32, Instance, PartSeen)> = Vec::with_capacity(kept.len());
    for (n, s) in kept.iter().enumerate() {
        go_on(n, cancel)?;
        let mut part = s.part;
        if limits.parts {
            let (item, door) = *records.entry(s.reference).or_insert_with(|| (files.takeable(s.reference), files.door(s.reference)));
            if part.moves == Moves::No && item {
                part.moves = Moves::Item;
            }
            part.door = door;
        }
        instances.push((s.reference, Instance { mesh: numbers[s.mesh].expect("used"), material: material_number(s.material), world_from_local: s.world_from_local }, part));
    }
    instances.sort_by_key(|(r, i, _)| (*r, i.mesh, all_bits(i.world_from_local.iter().flatten()), i.material));
    tally.emitters = materials.iter().filter(|m| m.emits()).count();
    tally.with_glow = materials.iter().filter(|m| m.emits() && m.glow.is_some()).count();
    tally.emitting_shapes = instances.iter().filter(|(_, i, _)| materials[i.material].emits()).count();
    tally.triangles = instances.iter().map(|(_, i, _)| meshes[i.mesh].indices.len() / 3).sum();
    most("triangles", tally.triangles, limits.triangles)?;

    // The light and the rooms, each by all that the solver sees of it.
    let (light, lamps) = light_of(seen.ambient, seen.lamps.clone(), seen.directionals.clone());
    let mut rooms = seen.rooms.clone();
    rooms.sort_by_key(|r| (all_bits(&r.center.0), all_bits(r.axes.iter().flat_map(|a| &a.0)), all_bits(&r.half)));

    let seeds = Seeds::of(Floor::new(&floor, &rooms, &FloorLimits::default(), cancel).map_err(stop)?);
    let parts = if limits.parts { parts_of(&instances, &meshes, &seen.meshes, &numbers) } else { Vec::new() };
    let scene = SceneInput { meshes, instances: instances.into_iter().map(|(_, i, _)| i).collect(), materials, textures: texture_list };
    let emission_samples = translucent::sample(&seen, files, shared, &mut tally, limits.sampling, cancel)?;
    if let Some(line) = tally.translucent_line() {
        bevy::log::info!("{line}");
    }
    Ok(Collected { scene, emission_samples, light, lamps, floor, rooms, seeds, tally, parts })
}

/// A source-only worker has no ordinary scene pass to seed its file cache.
pub(crate) fn sample_sources(seen: &Observed, files: &impl Files, budget: SamplerBudget, cancel: Cancel) -> Result<Vec<nvf_rtgi::EmissionSample>, Stop> {
    let mut tally = Tally::default();
    let emission_samples = translucent::sample(seen, files, translucent::Shared::default(), &mut tally, Some(budget), cancel)?;
    if tally.translucent_timed_out {
        return refused(format!("sampler budget exhausted, {} shapes omitted", tally.translucent_dropped));
    }
    if let Some(line) = tally.translucent_line() {
        bevy::log::info!("{line}");
    }
    Ok(emission_samples)
}

/// A mesh's box in its own space: least and greatest corner.
type LocalBox = ([f32; 3], [f32; 3]);

/// Each instance's part (the RT effects'), with its mesh's box found once a mesh: a file's block's from
/// its drawn box, which the read arrays match bit for bit (`Files::meshes` refuses one that does not),
/// with no scan; a copied mesh's by one scan of its corners.
fn parts_of(instances: &[(u32, Instance, PartSeen)], meshes: &[Mesh], seen: &[MeshSeen], numbers: &[Option<usize>]) -> Vec<Part> {
    // Per mesh: not found yet (None), or found: its box, if it has one.
    let mut boxes: Vec<Option<Option<LocalBox>>> = vec![None; meshes.len()];
    for (m, s) in seen.iter().enumerate() {
        if let (Some(n), MeshSeen::Block { drawn: Some(d), .. }) = (numbers[m], s) {
            boxes[n].get_or_insert(Some((bevy::math::Vec3::from(d.min).to_array(), bevy::math::Vec3::from(d.max).to_array())));
        }
    }
    instances
        .iter()
        .map(|(_, i, seen)| {
            let local_box = *boxes[i.mesh].get_or_insert_with(|| local_box(&meshes[i.mesh]));
            Part { seen: *seen, world_from_local: i.world_from_local, local_box }
        })
        .collect()
}

/// The box of a mesh's corners in its own space; none without corners or with one that is no number.
pub(crate) fn local_box(m: &Mesh) -> Option<([f32; 3], [f32; 3])> {
    let first = *m.positions.first()?;
    let (mut lo, mut hi) = (first, first);
    for p in &m.positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    lo.iter().chain(&hi).all(|c| c.is_finite()).then_some((lo, hi))
}

/// The light as the solver takes it, in one order that does not depend on the order it was seen
/// in: the lamps and the directionals each by all that the solver sees of them, equal ones both
/// kept; and the lamps as seen in that order. The entry's light and the live updates' are made
/// here alike, so that the same lamps give the same light.
pub(crate) fn light_of(ambient: [f32; 3], mut lamps: Vec<LampSeen>, mut directionals: Vec<Directional>) -> (LightState, Vec<LampSeen>) {
    lamps.sort_by_key(|l| {
        let cone = l.cone.map(|(d, inner, outer)| (all_bits(&d), bits(inner), bits(outer)));
        (all_bits(&l.position), all_bits(&l.display), bits(l.range), cone)
    });
    let lit = lamps.iter().map(|l| Lamp { position: V3(l.position), display: V3(l.display), range: l.range, cone: l.cone.map(|(d, inner, outer)| Cone::new(V3(d), inner, outer)) }).collect();
    directionals.sort_by_key(|d| (all_bits(&d.to_source.0), all_bits(&d.display.0)));
    (LightState { ambient: V3(ambient), directionals, lamps: lit, source: crate::rtgi_volume::light_source() }, lamps)
}

/// A texture's order: its file, usage, colour space, both wrap axes and its levels, the texels
/// borrowed from the texture (#8341).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct TextureKey<'a> {
    path: &'a str,
    usage: u8,
    srgb: bool,
    wrap: [u8; 2],
    levels: Vec<(usize, usize, &'a [[u8; 4]])>,
}

impl<'a> TextureKey<'a> {
    pub(super) fn of(path: &'a str, usage: u8, t: &'a Texture) -> TextureKey<'a> {
        let levels = t.levels.iter().map(|l| (l.width, l.height, l.texels.as_slice())).collect();
        TextureKey { path, usage, srgb: t.srgb, wrap: t.wrap.map(|w| w as u8), levels }
    }
}

/// The scene's numbers of the textures seen: equal keys one number, in the keys' order.
pub(super) struct TextureNumbers {
    pub(super) of: BTreeMap<usize, usize>,
    pub(super) count: usize,
}

/// [`TextureNumbers`] of the textures seen (by their number as seen) with their keys.
pub(super) fn texture_numbers<'a>(keyed: impl Iterator<Item = (usize, TextureKey<'a>)>) -> TextureNumbers {
    let keyed: Vec<(usize, TextureKey<'a>)> = keyed.collect();
    let mut keys: Vec<&TextureKey<'a>> = keyed.iter().map(|(_, k)| k).collect();
    keys.sort();
    keys.dedup();
    let of = keyed.iter().map(|(t, k)| (*t, keys.binary_search(&k).expect("a key of its own"))).collect();
    TextureNumbers { of, count: keys.len() }
}

/// A material's order: its texture, its flags and all its numbers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MaterialKey {
    texture: Option<usize>,
    glow: Option<usize>,
    flags: [u8; 4],
    numbers: Vec<u32>,
}

impl MaterialKey {
    fn of(m: &Material) -> MaterialKey {
        let cull = match m.cull {
            Cull::None => 0,
            Cull::Back => 1,
            Cull::Front => 2,
        };
        let numbers = all_bits(m.base.iter().chain([&m.cutoff]).chain(m.uv.iter().flatten()).chain(&m.emission));
        MaterialKey { texture: m.texture, glow: m.glow, flags: [cull, m.double_sided.into(), m.unlit.into(), m.display_colors.into()], numbers }
    }
}

/// The triangles that can be walked on in `cell`, in Bevy's world space: of the winning navmeshes
/// (`fnv_nav::NavRecords`: the last definition of each FormID over the whole load order, deleted
/// winners left out) whose own DATA names the cell, wherever they are stored, but those initially
/// disabled, in FormID and record order as they are stored [documented: docs/spec-notes/navmesh.md
/// §2]. A triangle with a corner that is not there refuses the floor.
pub(crate) fn walked(navmeshes: &BTreeMap<u32, NavMeshRecord>, cell: u32) -> Result<Vec<[V3; 3]>, String> {
    let to_world = crate::world::game_to_bevy();
    let mut out = Vec::new();
    for n in navmeshes.values().filter(|n| n.cell == Some(cell) && !n.initially_disabled()) {
        for t in &n.triangles {
            let corner = |i: u16| n.vertices.get(usize::from(i)).map(|p| V3(to_world.transform_point(bevy::math::Vec3::from(*p)).to_array()));
            let [a, b, c] = t.v.map(corner);
            let (Some(a), Some(b), Some(c)) = (a, b, c) else { return Err(format!("a corner of navmesh {:#010x} is not there", n.form_id)) };
            out.push([a, b, c]);
        }
    }
    Ok(out)
}
