//! The putting together (assemble.rs) of made observations, through made files; no game data.

use super::assemble::*;
use bevy::render::render_resource::TextureFormat;
use bevy::shape::Aabb3d;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_esm::{LoadOrder, Plugin};
use fnv_nav::{NavMeshRecord, Triangle};
use nvf_assets::model::geometry::MeshSource;
use nvf_assets::texture::levels::{Drawn, ImageSource, Lost};
use nvf_assets::texture::TextureUsage;
use nvf_rtgi::{Directional, Level, Material, Mesh, Room, Texture, Wrap, V3};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

const NEVER: nvf_rtgi::Cancel = &|| false;

/// A square at height `y`, its corners `x` along.
fn quad(x: f32, y: f32) -> Mesh {
    Mesh { positions: vec![[0.0, y, 0.0], [x, y, 0.0], [x, y, x], [0.0, y, x]], indices: vec![0, 1, 2, 0, 2, 3], ..Mesh::default() }
}

fn block(path: &str, block: u32) -> MeshSeen {
    MeshSeen::Block { source: MeshSource { path: path.into(), block, name: format!("Shape:{block}") }, drawn: None }
}

fn drawn(format: TextureFormat, wrap: Wrap) -> Drawn {
    Drawn { format, width: 4, height: 4, mips: 1, wrap: [wrap, Wrap::Repeat] }
}

fn file(path: &str, format: TextureFormat) -> TextureSeen {
    TextureSeen::File(ImageSource { path: path.into(), usage: TextureUsage::Color, clamped: false }, drawn(format, Wrap::Repeat))
}

fn level(side: usize, value: u8) -> Level {
    Level { width: side, height: side, texels: vec![[value, 2, 3, 200]; side * side] }
}

fn at(x: f32) -> [[f32; 4]; 3] {
    [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
}

/// Files made for the test: meshes by (path, block), textures by path; what was asked of them.
#[derive(Default)]
struct Made {
    meshes: HashMap<(String, u32), Mesh>,
    textures: HashMap<String, Result<(), Lost>>,
    actors: HashSet<u32>,
    items: HashSet<u32>,
    /// References whose records the parts asked for.
    asked: RefCell<Vec<u32>>,
    files: RefCell<Vec<String>>,
    texture_files: RefCell<Vec<String>>,
    cancel_on_model: Option<String>,
    cancelled: std::sync::atomic::AtomicBool,
    tested: RefCell<Vec<(String, bool)>>,
}

impl Files for Made {
    type File = String;

    fn model_file(&self, path: &str, _: usize) -> Result<String, String> {
        if self.cancel_on_model.as_deref() == Some(path) {
            self.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.files.borrow_mut().push(path.into());
        Ok(path.into())
    }

    fn meshes(&self, path: &String, wanted: &[(u32, &str, Option<Aabb3d>)]) -> Result<Vec<Mesh>, String> {
        assert!(wanted.windows(2).all(|w| w[0].0 < w[1].0), "the blocks of a file in order, each once");
        wanted.iter().map(|(b, name, _)| self.meshes.get(&(path.to_string(), *b)).filter(|_| *name == format!("Shape:{b}")).cloned().ok_or_else(|| format!("block {b}: no shape"))).collect()
    }

    fn texture_file(&self, path: &str) -> Result<String, Lost> {
        self.texture_files.borrow_mut().push(path.into());
        Ok(path.into())
    }

    fn texture(&self, _: &String, from: &ImageSource, drawn: &Drawn, tested: bool) -> Result<Texture, Lost> {
        self.tested.borrow_mut().push((from.path.clone(), tested));
        self.textures.get(&from.path).cloned().unwrap_or(Err(Lost::Missing))?;
        // The alpha's level as well as the colour's where it is tested.
        let levels = if tested { vec![level(4, 7), level(1, 7)] } else { vec![level(1, 7)] };
        Ok(Texture { levels, srgb: drawn.format.is_srgb(), wrap: drawn.wrap })
    }

    fn actor(&self, reference: u32) -> bool {
        self.actors.contains(&reference)
    }

    fn takeable(&self, reference: u32) -> bool {
        self.asked.borrow_mut().push(reference);
        self.items.contains(&reference)
    }

    fn door(&self, reference: u32) -> bool {
        self.asked.borrow_mut().push(reference);
        reference == 0x11
    }
}

fn made() -> Made {
    let mut m = Made::default();
    for (path, b, x) in [(r"meshes\b.nif", 3, 1.0), (r"meshes\b.nif", 1, 2.0), (r"meshes\a.nif", 7, 3.0)] {
        m.meshes.insert((path.into(), b), quad(x, 0.0));
    }
    m.textures.insert(r"textures\wall.dds".into(), Ok(()));
    m.textures.insert(r"textures\bc7.dds".into(), Err(Lost::Undecoded(fnv_dds::Format::Bc7)));
    m
}

/// A room of every kind of thing: one block under two ids, a copied mesh twice, materials equal
/// under two ids, a texture that one material tests and one does not, twins and an equal place
/// with another material.
fn room() -> Observed {
    let wall = Material { base: [0.5, 0.4, 0.3, 1.0], texture: Some(0), ..Material::default() };
    let grate = Material { cutoff: 0.5, ..wall };
    let plain = Material { texture: None, ..wall };
    let instances = [(0x10, 0, 0, 0.0), (0x10, 1, 0, 0.0), (0x11, 2, 1, 5.0), (0x11, 2, 3, 5.0), (0x11, 2, 3, 5.0), (0x12, 3, 2, 1.0), (0x12, 4, 4, 1.0), (0x13, 5, 0, 2.0)];
    Observed {
        instances: instances.iter().map(|&(reference, mesh, material, x)| Seen { reference, mesh, material, world_from_local: at(x), part: PartSeen::default() }).collect(),
        emissive_blends: Vec::new(),
        source_phases: Default::default(),
        meshes: vec![block(r"meshes\b.nif", 3), block(r"meshes\b.nif", 3), block(r"meshes\a.nif", 7), MeshSeen::Live(quad(9.0, 1.0)), MeshSeen::Live(quad(9.0, 1.0)), block(r"meshes\b.nif", 1)],
        materials: vec![wall, grate, plain, wall, Material { texture: Some(1), ..wall }],
        textures: vec![file(r"textures\wall.dds", TextureFormat::Bc1RgbaUnormSrgb), file(r"textures\bc7.dds", TextureFormat::Bc7RgbaUnormSrgb)],
        lamps: vec![
            LampSeen { position: [1.0, 2.0, 3.0], display: [0.5; 3], range: 300.0, cone: None },
            LampSeen { position: [1.0, 2.0, 3.0], display: [0.5; 3], range: 300.0, cone: Some(([0.0, -1.0, 0.0], 0.3, 0.6)) },
            LampSeen { position: [-4.0, 2.0, 3.0], display: [0.25; 3], range: 200.0, cone: None },
        ],
        directionals: vec![Directional { display: V3([0.1; 3]), to_source: V3([0.0, 1.0, 0.0]) }],
        ambient: [0.2, 0.2, 0.25],
        rooms: vec![Room { center: V3([0.0, 50.0, 0.0]), axes: [V3([1.0, 0.0, 0.0]), V3([0.0, 1.0, 0.0]), V3([0.0, 0.0, 1.0])], half: [100.0, 50.0, 100.0] }],
    }
}

fn floor() -> Vec<[V3; 3]> {
    vec![[V3([-90.0, 0.0, -90.0]), V3([-90.0, 0.0, 90.0]), V3([90.0, 0.0, 90.0])]]
}

/// What is compared: every number of the input, as Rust prints it (the shortest that reads back).
fn printed(c: &Collected) -> String {
    format!("{:?} {:?} {:?} {:?} {:?}", c.scene, c.light, c.floor, c.rooms, c.seeds.points)
}

/// The same observation in another order, its ids renumbered.
fn shuffled(o: &Observed, seed: u64) -> Observed {
    let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let mut next = |n: usize| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 33) as usize % n
    };
    let mut perm = |n: usize| {
        let mut p: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            p.swap(i, next(i + 1));
        }
        p
    };
    let (meshes, materials, textures, instances, lamps) = (perm(o.meshes.len()), perm(o.materials.len()), perm(o.textures.len()), perm(o.instances.len()), perm(o.lamps.len()));
    let place = |p: &[usize], i: usize| p.iter().position(|x| *x == i).unwrap();
    Observed {
        instances: instances.iter().map(|i| o.instances[*i]).map(|s| Seen { mesh: place(&meshes, s.mesh), material: place(&materials, s.material), ..s }).collect(),
        emissive_blends: o.emissive_blends.iter().map(|s| Seen { mesh: place(&meshes, s.mesh), material: place(&materials, s.material), ..*s }).collect(),
        meshes: meshes.iter().map(|i| o.meshes[*i].clone()).collect(),
        materials: materials.iter().map(|i| o.materials[*i]).map(|m| Material { texture: m.texture.map(|t| place(&textures, t)), glow: m.glow.map(|t| place(&textures, t)), ..m }).collect(),
        textures: textures.iter().map(|i| o.textures[*i].clone()).collect(),
        lamps: lamps.iter().map(|i| o.lamps[*i]).collect(),
        ..o.clone()
    }
}

/// One room seen in 50 orders gives the same input to the bit; what is equal falls together but
/// for instances, which all stay: twins and an equal place with another material.
#[test]
fn the_order_does_not_depend_on_what_was_seen_first() {
    let files = made();
    let first = assemble(room(), floor(), &files, &Limits::default(), NEVER).unwrap();
    let s = &first.scene;
    // Two blocks of b, one of a, one copied mesh; three materials and a fourth with another texture.
    assert_eq!((s.meshes.len(), s.instances.len(), s.materials.len(), s.textures.len()), (4, 8, 4, 2));
    assert_eq!(*files.files.borrow(), [r"meshes\a.nif", r"meshes\b.nif"], "one file at a time, in path order");
    // By file and block: a 7, b 1, b 3, then the copy.
    assert_eq!(s.meshes.iter().map(|m| m.positions[1][0]).collect::<Vec<_>>(), [3.0, 2.0, 1.0, 9.0]);
    // The equal place with two materials: the twins, then the other material.
    let of_11: Vec<(usize, usize)> = s.instances[2..5].iter().map(|i| (i.mesh, i.material)).collect();
    assert!(of_11.iter().all(|(m, _)| *m == 0) && of_11[0] == of_11[1] && of_11[1].1 < of_11[2].1, "{of_11:?}");
    assert_eq!(first.tally, Tally { files: 2, live: 1, grey: 1, triangles: 16, bytes: first.tally.bytes, ..Tally::default() });
    assert_eq!(first.light.lamps.len(), 3);
    assert!(first.light.lamps[0].position.0[0] == -4.0 && first.light.lamps[1].cone.is_none() && first.light.lamps[2].cone.is_some());
    // The lamps as seen go in the same order, a cone's angles with them.
    assert_eq!(first.lamps.iter().map(|l| (l.position[0], l.cone.map(|c| c.1))).collect::<Vec<_>>(), [(-4.0, None), (1.0, None), (1.0, Some(0.3))]);
    assert_eq!(first.seeds.points.len(), 1);
    for seed in 0..50 {
        let again = assemble(shuffled(&room(), seed), floor(), &made(), &Limits::default(), NEVER).unwrap();
        assert_eq!(printed(&again), printed(&first), "order {seed}");
    }
}

/// A shared glow-only file takes one colour mip and the same texture and byte budgets as a base.
#[test]
fn glow_maps_are_charged_and_renumbered() {
    let mut seen = room();
    let mut files = made();
    let path = "screen-glow.dds";
    files.textures.insert(path.into(), Ok(()));
    seen.textures.push(file(path, TextureFormat::Bc1RgbaUnormSrgb));
    for i in [0, 3] {
        seen.materials[i].emission = [0.5; 3];
        seen.materials[i].glow = Some(2);
    }
    let limits = Limits::default();
    let c = assemble(seen.clone(), floor(), &files, &limits, NEVER).unwrap();
    assert_eq!((c.tally.emitters, c.tally.with_glow, c.tally.emitting_shapes), (1, 1, 5));
    let reads: Vec<_> = files.tested.borrow().iter().filter(|(p, _)| p == path).cloned().collect();
    assert_eq!(reads, [(path.to_owned(), false)]);
    assert_eq!(printed(&assemble(shuffled(&seen, 7), floor(), &files, &limits, NEVER).unwrap()), printed(&c));
    for limit in [Limits { bytes: c.tally.bytes - 1, ..limits }, Limits { textures: 2, ..limits }] {
        assert!(matches!(assemble(seen.clone(), floor(), &files, &limit, NEVER), Err(Stop::Refused(_))));
    }
    files.textures.remove(path);
    assert_eq!(assemble(seen, floor(), &files, &limits, NEVER).unwrap().tally.emitters, 0);
}

/// The alpha's level is read where any material that is drawn tests it; a texture that is not had
/// is one texel where nothing tests it (grey for BC7, white else), and refuses the visit where
/// something does.
#[test]
fn textures_by_what_tests_them() {
    let files = made();
    let c = assemble(room(), floor(), &files, &Limits::default(), NEVER).unwrap();
    let mut asked = files.tested.borrow().clone();
    asked.sort();
    assert_eq!(asked, [(r"textures\bc7.dds".into(), false), (r"textures\wall.dds".into(), true)]);
    let levels: Vec<Vec<usize>> = c.scene.textures.iter().map(|t| t.as_ref().unwrap().levels.iter().map(|l| l.width).collect()).collect();
    assert!(levels.contains(&vec![4, 1]) && levels.contains(&vec![1]));
    let grey = c.scene.textures.iter().flatten().find(|t| t.levels[0].texels[0] == [128, 128, 128, 255]);
    assert!(grey.is_some_and(|t| t.srgb && t.levels.len() == 1));

    // The tested one gone: refused; once nothing that is drawn tests it, white.
    let mut gone = made();
    gone.textures.remove(r"textures\wall.dds");
    let why = assemble(room(), floor(), &gone, &Limits::default(), NEVER).unwrap_err();
    assert!(matches!(&why, Stop::Refused(w) if w.contains("wall.dds") && w.contains("tests its alpha")), "{why:?}");
    let mut untested = room();
    untested.materials[1].cutoff = 0.0;
    let c = assemble(untested.clone(), floor(), &gone, &Limits::default(), NEVER).unwrap();
    assert_eq!((c.tally.white, c.tally.grey), (1, 1));
    // One not from the caches at all, likewise.
    untested.textures[0] = TextureSeen::Lost("not in the texture caches".into());
    assert_eq!(assemble(untested.clone(), floor(), &made(), &Limits::default(), NEVER).unwrap().tally.white, 1);
    untested.materials[1].cutoff = 0.5;
    assert!(matches!(assemble(untested, floor(), &made(), &Limits::default(), NEVER), Err(Stop::Refused(w)) if w.contains("not in the texture caches")));
}

/// Actors are left out by their records before a surface that is not had refuses the visit.
#[test]
fn actors_before_lost_surfaces() {
    let mut o = room();
    o.meshes[3] = MeshSeen::Lost;
    let why = assemble(o.clone(), floor(), &made(), &Limits::default(), NEVER).unwrap_err();
    assert_eq!(why, Stop::Refused("surfaces with no file and no arrays: references 0x00000012 (1 in all)".into()));
    let mut files = made();
    files.actors.insert(0x12);
    let c = assemble(o, floor(), &files, &Limits::default(), NEVER).unwrap();
    assert_eq!((c.tally.actors, c.scene.instances.len(), c.scene.meshes.len(), c.tally.live), (2, 6, 3, 0));
}

/// Every limit refuses before the work it bounds goes on; an error of a file names it; a cancel
/// is no refusal.
#[test]
fn limits_errors_and_cancel() {
    let try_with = |limits: Limits| assemble(room(), floor(), &made(), &limits, NEVER).unwrap_err();
    let d = Limits::default();
    let refusals = [
        (Limits { instances: 7, ..d }, "8 instances, more than the 7 allowed"),
        (Limits { files: 1, ..d }, "2 model files, more than the 1 allowed"),
        (Limits { textures: 1, ..d }, "2 textures, more than the 1 allowed"),
        (Limits { lamps: 3, ..d }, "4 lamps, more than the 3 allowed"),
        (Limits { rooms: 0, ..d }, "1 rooms, more than the 0 allowed"),
        (Limits { triangles: 15, ..d }, "16 triangles, more than the 15 allowed"),
        (Limits { bytes: 100, ..d }, "bytes of arrays and texels, more than the 100 allowed"),
    ];
    for (limits, says) in refusals {
        assert!(matches!(try_with(limits), Stop::Refused(w) if w.contains(says)), "{says}");
    }
    let mut broken = made();
    broken.meshes.remove(&(r"meshes\b.nif".into(), 1));
    assert_eq!(assemble(room(), floor(), &broken, &d, NEVER).unwrap_err(), Stop::Refused(r"meshes\b.nif: block 1: no shape".into()));
    assert_eq!(assemble(room(), floor(), &made(), &d, &|| true).unwrap_err(), Stop::Cancelled);
    let files = made();
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let later = || asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 1;
    assert_eq!(assemble(room(), floor(), &files, &d, &later).unwrap_err(), Stop::Cancelled);
    assert!(files.files.borrow().is_empty(), "asked before the first file");
}

/// Two meshes of one block that disagree on its name or drawn box refuse the visit, in whichever
/// order they were seen.
#[test]
fn the_meshes_of_one_block_agree() {
    let unit = Aabb3d { min: bevy::math::Vec3A::ZERO, max: bevy::math::Vec3A::ONE };
    let renamed = MeshSeen::Block { source: MeshSource { path: r"meshes\b.nif".into(), block: 3, name: "Other".into() }, drawn: None };
    let boxed = MeshSeen::Block { source: MeshSource { path: r"meshes\b.nif".into(), block: 3, name: "Shape:3".into() }, drawn: Some(unit) };
    for other in [renamed, boxed] {
        let mut o = room();
        o.meshes[1] = other;
        for seed in 0..8 {
            let why = assemble(shuffled(&o, seed), floor(), &made(), &Limits::default(), NEVER).unwrap_err();
            assert_eq!(why, Stop::Refused(r"meshes\b.nif block 3: two drawn meshes of it disagree on its name or box".into()), "order {seed}");
        }
    }
}

fn navmesh(form_id: u32, cell: u32, flags: u32, triangles: &[[u16; 3]]) -> NavMeshRecord {
    let vertices = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 20.0, 0.0], [0.0, 20.0, 5.0]];
    let triangles = triangles.iter().map(|v| Triangle { v: *v, edges: [-1; 3], flags: 0, cover: 0 }).collect();
    NavMeshRecord { form_id, cell: Some(cell), flags, vertices, triangles, ..NavMeshRecord::default() }
}

/// The floor: the winners whose own DATA names the cell, wherever they are stored, but those
/// initially disabled, in FormID and record order, in Bevy's space; a corner that is not there
/// refuses it.
#[test]
fn the_floor_of_a_cell() {
    const CELL: u32 = 0x0001_0000;
    let disabled = fnv_nav::record::NAVM_INITIALLY_DISABLED;
    let mut nav = BTreeMap::new();
    nav.insert(0x30, navmesh(0x30, CELL, 0, &[[1, 2, 3], [0, 1, 2]]));
    nav.insert(0x20, navmesh(0x20, CELL, 0, &[[0, 2, 3]]));
    nav.insert(0x25, navmesh(0x25, 0x0002_0000, 0, &[[0, 1, 2]]));
    nav.insert(0x28, navmesh(0x28, CELL, disabled, &[[0, 1, 2]]));
    let got = walked(&nav, CELL).unwrap();
    let firsts: Vec<[f32; 3]> = got.iter().map(|t| t[0].0).collect();
    // Game (x, y, z) is Bevy (x, z, -y).
    assert_eq!(firsts, [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.0, 0.0]]);
    let far = got[0][2].0;
    assert!(far[0].abs() + (far[1] - 5.0).abs() + (far[2] + 20.0).abs() < 1e-4, "{far:?}");
    nav.get_mut(&0x30).unwrap().triangles[1].v[2] = 9;
    assert_eq!(walked(&nav, CELL), Err("a corner of navmesh 0x00000030 is not there".into()));
}

/// A record of a plugin made here: header, then its fields.
fn record(sig: &[u8; 4], flags: u32, fid: u32, fields: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let subs: Vec<Subrecord> = fields.iter().map(|(sig, data)| Subrecord { sig: **sig, data: data.clone(), extended: false }).collect();
    let payload = write_subrecords(&subs);
    let head = [&sig[..], &(payload.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2]].concat();
    [head, payload].concat()
}

/// A plugin of these NAVM records, its masters named.
fn plugin(name: &str, masters: &[&str], navms: &[Vec<u8>]) -> Plugin {
    let mut fields: Vec<(&[u8; 4], Vec<u8>)> = vec![(b"HEDR", [&1.34f32.to_le_bytes()[..], &(navms.len() as i32).to_le_bytes(), &0x800u32.to_le_bytes()].concat())];
    for m in masters {
        fields.push((b"MAST", [m.as_bytes(), &[0]].concat()));
        fields.push((b"DATA", vec![0; 8]));
    }
    let body = navms.concat();
    let group = [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), b"NAVM", &0i32.to_le_bytes(), &[0; 8], &body].concat();
    Plugin::parse(&[record(b"TES4", u32::from(masters.is_empty()), 0, &fields), group].concat(), name.into()).unwrap()
}

/// A NAVM of one triangle at `x` (game units), in `cell` as its DATA says.
fn navm(fid: u32, flags: u32, cell: u32, x: f32) -> Vec<u8> {
    let data = [cell, 3, 1, 0, 0, 0].iter().flat_map(|c| c.to_le_bytes()).collect();
    let corners = [[x, 0.0, 0.0], [x + 10.0, 0.0, 0.0], [x, 10.0, 0.0]].iter().flatten().flat_map(|f: &f32| f.to_le_bytes()).collect();
    let triangle = [0u16, 1, 2, 0xFFFF, 0xFFFF, 0xFFFF, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(b"NAVM", flags, fid, &[(b"DATA", data), (b"NVVX", corners), (b"NVTR", triangle)])
}

/// The winners over a load order: a later plugin's definition moves a navmesh into the cell,
/// deletes another, and adds its own.
#[test]
fn the_floors_winners_over_plugins() {
    const A: u32 = 0x2000;
    const B: u32 = 0x2001;
    let master = plugin("Master.esm", &[], &[navm(0x1000, 0, A, 0.0), navm(0x1001, 0, B, 100.0), navm(0x1002, 0, B, 200.0)]);
    let later = plugin("Later.esp", &["Master.esm"], &[navm(0x1000, 0, B, 300.0), navm(0x1001, 0x20, B, 100.0), navm(0x0100_0003, 0, B, 400.0)]);
    let plugins = [master, later];
    let lo = LoadOrder::new(&plugins).unwrap();
    let records = fnv_nav::NavRecords::read(&lo);
    let firsts = |cell| walked(&records.navmeshes, cell).unwrap().iter().map(|t| t[0].0[0]).collect::<Vec<f32>>();
    assert_eq!(firsts(B), [300.0, 200.0, 400.0]);
    assert!(firsts(A).is_empty());
}

/// Each instance keeps its own part through the order (its entity, fixture mark and what moves it,
/// its place and its mesh's box), an item by its record where the capture saw nothing move it; the
/// scene, light, floor and rooms are what they are without any part (the bounce light's room is
/// unchanged by them).
#[test]
fn parts_follow_their_instances() {
    let mut files = made();
    files.items.extend([0x12, 0x13]);
    let mut o = room();
    for (n, s) in o.instances.iter_mut().enumerate() {
        let moves = if n == 5 { Moves::Door } else { Moves::No };
        s.part = PartSeen { entity: bevy::prelude::Entity::from_raw_u32(n as u32 + 1).unwrap(), reference: s.reference, fixture: n == 2, moves, door: false };
    }
    let plain = assemble(room(), floor(), &made(), &Limits::default(), NEVER).unwrap();
    let with = Limits { parts: true, ..Limits::default() };
    let c = assemble(shuffled(&o, 7), floor(), &files, &with, NEVER).unwrap();
    assert_eq!(printed(&c), printed(&plain));
    assert!(plain.parts.is_empty(), "without the RT effects' aid no part is made");
    files.asked.borrow_mut().clear();
    let off = assemble(shuffled(&o, 7), floor(), &files, &Limits::default(), NEVER).unwrap();
    assert!(off.parts.is_empty() && files.asked.borrow().is_empty(), "nor any record asked for one");
    assert_eq!(printed(&off), printed(&plain));
    assert_eq!(c.parts.len(), c.scene.instances.len());
    let mut entities = HashSet::new();
    for (part, inst) in c.parts.iter().zip(&c.scene.instances) {
        let n = part.seen.entity.index_u32() as usize - 1;
        let seen = o.instances[n];
        assert!(entities.insert(n), "each seen shape once");
        assert_eq!(part.world_from_local, seen.world_from_local);
        assert_eq!(inst.world_from_local, seen.world_from_local);
        assert_eq!(part.seen.fixture, n == 2);
        let moves = match (n, seen.reference) {
            (5, _) => Moves::Door,
            (_, 0x12 | 0x13) => Moves::Item,
            _ => Moves::No,
        };
        assert_eq!(part.seen.moves, moves, "shape {n}");
        assert_eq!((part.seen.reference, part.seen.door), (seen.reference, seen.reference == 0x11), "the reference kept, a DOOR by its record");
        let corners = &c.scene.meshes[inst.mesh].positions;
        let (lo, hi) = part.local_box.unwrap();
        assert!(corners.iter().all(|p| (0..3).all(|k| lo[k] <= p[k] && p[k] <= hi[k])));
        assert!((0..3).all(|k| corners.iter().any(|p| p[k] == lo[k]) && corners.iter().any(|p| p[k] == hi[k])));
    }
    assert_eq!(entities.len(), o.instances.len());
}

/// What may move a shape: its rig first, then physics, then a reference made while the game runs
/// (no placement record: a dropped item that has no dynamic body is still taken for one that moves).
#[test]
fn a_reference_made_while_the_game_runs_may_move() {
    assert_eq!(moves_of(Moves::Door, true, 0xFF00_0001), Moves::Door);
    assert_eq!(moves_of(Moves::No, true, 0x10), Moves::Physics);
    assert_eq!(moves_of(Moves::No, false, 0xFF00_0001), Moves::Item);
    assert_eq!(moves_of(Moves::No, false, 0x00FF_FFFF), Moves::No);
}

/// A file's block's box is its drawn box, found once for its mesh with no scan of its corners (the
/// read arrays match it bit for bit where the files are read, `Disk::meshes`); a copied mesh's is its
/// corners' box.
#[test]
fn a_blocks_box_is_its_drawn_box_without_a_scan() {
    let mut o = room();
    // The parts are found again by reference below: give each its instance's (room() leaves them 0).
    for s in &mut o.instances {
        s.part.reference = s.reference;
    }
    // Both ids of block 3 drawn with a box the made arrays do not have: only the drawn box can give it.
    let drawn = Aabb3d { min: bevy::math::Vec3A::new(-7.0, -8.0, -9.0), max: bevy::math::Vec3A::new(7.0, 8.0, 9.0) };
    for m in [0, 1] {
        if let MeshSeen::Block { drawn: d, .. } = &mut o.meshes[m] {
            *d = Some(drawn);
        }
    }
    let with = Limits { parts: true, ..Limits::default() };
    let c = assemble(o.clone(), floor(), &made(), &with, NEVER).unwrap();
    for (part, inst) in c.parts.iter().zip(&c.scene.instances) {
        let n = o.instances.iter().position(|s| s.world_from_local == inst.world_from_local && s.reference == part.seen.reference).unwrap();
        let mesh = o.instances[n].mesh;
        if mesh <= 1 {
            assert_eq!(part.local_box, Some(([-7.0, -8.0, -9.0], [7.0, 8.0, 9.0])), "the drawn box");
        } else {
            assert_eq!(part.local_box, local_box(&c.scene.meshes[inst.mesh]), "the corners' box");
        }
    }
}

#[test]
fn blended_emission_uses_world_area_and_alpha_without_changing_the_ray_scene() {
    let files = made();
    let original = room();
    let stock = assemble(original.clone(), floor(), &files, &Limits::default(), NEVER).unwrap();
    let mut seen = original;
    let material = seen.materials.len();
    seen.materials.push(Material {
        base: [0.5, 1.0, 1.0, 0.25],
        emission: [4.0, 0.5, 0.0],
        unlit: true,
        ..Material::default()
    });
    let mesh = seen.meshes.len();
    seen.meshes.push(MeshSeen::Live(quad(2.0, 0.0)));
    seen.emissive_blends.push(Seen {
        reference: 0xaa,
        mesh,
        material,
        part: PartSeen::default(),
        world_from_local: [[2.0, 0.0, 0.0, 50.0], [0.0, 1.0, 0.0, 10.0], [0.0, 0.0, 3.0, 0.0]],
    });
    let sampled = assemble(seen.clone(), floor(), &files, &Limits::default(), NEVER).unwrap();
    assert_eq!(printed(&stock), printed(&sampled));
    assert_eq!(sampled.tally.translucent_sources, 1);
    assert_eq!(sampled.tally.translucent_dropped, 0);
    assert_eq!(sampled.emission_samples.len(), 8);
    let area: f32 = sampled.emission_samples.iter().map(|s| s.area).sum();
    assert!((area - 24.0).abs() < 1e-4, "{area}");
    for s in &sampled.emission_samples {
        assert_eq!(s.radiance.0, [0.25, 0.125, 0.0]);
        assert_eq!(s.normal.0, [0.0, -1.0, 0.0]);
        let [x, y, z] = s.position.0;
        assert!((50.0..=54.0).contains(&x) && (0.0..=6.0).contains(&z) && y == 10.0);
    }
    let shuffled = assemble(shuffled(&seen, 123), floor(), &files, &Limits::default(), NEVER).unwrap();
    assert_eq!(format!("{:?}", sampled.emission_samples), format!("{:?}", shuffled.emission_samples));

    // The two held clips share the quad. Weight each sampled RGB after saturation and alpha
    // coverage, and count the geometry's area once.
    let blue = seen.materials.len();
    seen.materials.push(Material { emission: [0., 0., 2.], ..seen.materials[material] });
    seen.source_phases.insert(material, vec![(material, 0.25), (blue, 0.75)]);
    let averaged = sample_sources(&seen, &files, WINDOW_SAMPLING, NEVER).unwrap();
    assert_eq!(averaged.len(), sampled.emission_samples.len());
    assert!((averaged.iter().map(|s| s.area).sum::<f32>() - area).abs() < 1e-4);
    for s in &averaged {
        assert_eq!(s.radiance.0, [0.0625, 0.03125, 0.1875]);
    }

}

#[test]
fn coincident_blend_copies_share_energy_while_distinct_blocks_keep_their_colour() {
    let files = made();
    let mut seen = room();
    let mut blend = |block_id, rgb| {
        let mesh = seen.meshes.len();
        let material = seen.materials.len();
        seen.meshes.push(block(r"meshes\b.nif", block_id));
        seen.materials.push(Material { emission: rgb, ..Material::default() });
        Seen { reference: 0x123, mesh, material, world_from_local: at(100.0), part: PartSeen::default() }
    };
    let red = blend(1, [1.0, 0.0, 0.0]);
    let red_alias = blend(1, [1.0, 0.0, 0.0]);
    let green = blend(3, [0.0, 1.0, 0.0]);
    let shifted_green = Seen { world_from_local: at(112.0), ..green };
    seen.emissive_blends.extend([red, red_alias, green, shifted_green]);
    let sampled = assemble(seen, floor(), &files, &Limits::default(), NEVER).unwrap();
    assert_eq!(files.files.borrow().iter().filter(|path| *path == r"meshes\b.nif").count(), 1);
    assert_eq!(sampled.tally.translucent_sources, 1);
    assert_eq!(sampled.tally.translucent_dropped, 1);
    let energy = |channel| sampled.emission_samples.iter().map(|s| s.area * s.radiance.0[channel]).sum::<f32>();
    assert!((energy(0) - 4.0).abs() < 1e-5, "duplicate copies do not add power");
    assert!((energy(1) - 2.0).abs() < 1e-5, "the distinct block and its shifted copy both contribute");
    assert!(sampled.emission_samples.iter().any(|s| s.position.0[0] >= 112.0));
}

#[test]
fn the_sampler_timeout_logs_one_omission_and_keeps_the_room_but_a_cancelled_visit_stops() {
    use bevy::log::{tracing, tracing_subscriber};
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);
    impl Write for Log {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> { self.0.lock().unwrap().write(buf) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).finish();
    let mut files = made();
    let mut seen = room();
    let ordinary = assemble(seen.clone(), floor(), &files, &Limits::default(), NEVER).unwrap();
    let path = "bulb.nif";
    files.meshes.insert((path.into(), 0), quad(1.0, 0.0));
    seen.emissive_blends.push(Seen { mesh: seen.meshes.len(), material: seen.materials.len(), reference: 0xaa, world_from_local: at(2.0), part: PartSeen::default() });
    seen.meshes.push(block(path, 0));
    seen.materials.push(Material { emission: [1.0; 3], ..Material::default() });
    let limits = Limits { sampling: Some(SamplerBudget::Entry(std::time::Instant::now())), ..Limits::default() };
    let kept = tracing::subscriber::with_default(subscriber, || assemble(seen.clone(), floor(), &files, &limits, NEVER)).unwrap();
    assert_eq!(printed(&kept), printed(&ordinary));
    assert!(kept.emission_samples.is_empty());
    let bytes = log.0.lock().unwrap();
    let lines: Vec<_> = std::str::from_utf8(&bytes).unwrap().lines().filter(|l| l.contains("rtgi translucent:")).collect();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("sampler budget exhausted, 0 samples from 0 placed sources, 1 shapes omitted"));
    assert!(!files.files.borrow().iter().any(|p| p == path));

    files.cancel_on_model = Some(path.into());
    let cancel = || files.cancelled.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(assemble(seen, floor(), &files, &Limits::default(), &cancel).unwrap_err(), Stop::Cancelled);
}

#[test]
fn blended_texture_views_share_one_read_and_skip_over_budget_levels_before_decode() {
    let mut files = made();
    let mut seen = room();
    let mesh = seen.meshes.len();
    let mut surface = quad(2.0, 0.0);
    surface.uv0 = vec![[0.5; 2]; 4];
    seen.meshes.push(MeshSeen::Live(surface));
    let wall = r"textures\wall.dds";
    let too_large = "over.dds";
    files.textures.insert(too_large.into(), Ok(()));
    for (path, side, wrap) in [(wall, 4, Wrap::Repeat), (wall, 4, Wrap::Clamp), (too_large, 2048, Wrap::Repeat)] {
        let texture = seen.textures.len();
        let source = ImageSource { path: path.into(), usage: TextureUsage::Color, clamped: wrap == Wrap::Clamp };
        let view = Drawn { width: side, height: side, ..drawn(TextureFormat::Bc1RgbaUnormSrgb, wrap) };
        seen.textures.push(TextureSeen::File(source, view));
        seen.emissive_blends.push(Seen { mesh, material: seen.materials.len(), reference: texture as u32, world_from_local: at(0.0), part: PartSeen::default() });
        seen.materials.push(Material { texture: Some(texture), emission: [1.0; 3], ..Material::default() });
    }
    let room = assemble(seen, floor(), &files, &Limits::default(), NEVER).unwrap();
    assert_eq!(room.tally.translucent_sources, 2);
    assert_eq!(room.tally.translucent_dropped, 1);
    assert_eq!(files.texture_files.borrow().iter().filter(|p| *p == wall).count(), 1);
    assert!(!files.tested.borrow().iter().any(|(p, _)| p == too_large));
}
