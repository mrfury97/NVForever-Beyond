//! Tangents for normal maps read from the model files instead of generated
//! (`Mesh::generate_tangents`, mikktspace), for the static models (`crate::model`) and the
//! actor parts (`crate::actor`): the generator was about 80 % of the static models'
//! preparation [observed: `NVF_LOADING_PROBE`, Novac start, 2.6-3.8 s of the read pool's
//! time and 0.33-0.46 s on the main thread under the loading screen]. docs/spec-notes/nif.md
//! §6 "Stored tangents".
//!
//! - A shape-data block whose flags have bit 12 set stores, after its normals, an array of
//!   "Tangents" and one of "Bitangents", a vector per vertex each [documented: nif.xml
//!   NiGeometryData, BSGeometryDataFlags bit 12 "Has Tangents"; `schemas/nif/core.json`].
//!   nif.xml says nothing of their axes or handedness.
//! - The files' "bitangents" run along increasing u and their "tangents" along increasing
//!   v, the other way round from the usual names [observed: nif.md §6, against the
//!   triangles' texture gradients]. Bevy's tangent (xyz, along increasing u) is the stored
//!   "bitangent" made orthogonal to the normal, as the generator's are; its sign w (Bevy's
//!   bitangent is w × cross(normal, tangent), `pbr_functions.wesl`
//!   `calculate_tbn_mikktspace`, and points up the image, towards decreasing v) is the one
//!   that turns that bitangent towards minus the stored "tangent" [observed: nif.md §6,
//!   97.8 % of 13.65 million vertices within 25 degrees of the generator's, sign included].
//! - Where the stored tangent lies along the stored bitangent (the texture squeezed to a
//!   line there), the sign is the one the tiny remainder gives, + when there is none
//!   [engineering choice: such vertices are 0.1 % of those of the shapes that store
//!   tangents, and the generator's own sign there agreed with it at 72 %; generating the
//!   whole shape's for them left a fifth of the vertices to the generator; nif.md §6].
//! - A shape whose arrays are missing, of another length than its vertices, not finite or
//!   degenerate (a zero vector, a bitangent along the normal) at a vertex a triangle uses
//!   gets generated tangents, as before [design]. Vertices no triangle uses are not drawn,
//!   so they take any unit tangent.
//! - Actor parts (`crate::actor::prepare_part_into`) ask for them too ([`Shapes::ActorParts`]).
//!   Their mesh is the one the static models make (`nif_spawn::NumericRejections::admit`,
//!   `build_mesh`), one vertex per vertex of the shape-data block, and its tangents are
//!   added before anything else touches it: the skin only adds joint attributes
//!   (`nif_spawn::Skin::insert_into`), the partitions only pick triangles of the same
//!   vertices (`actor::shape_partitions`, `dismember_mesh`), and a cut body copies every
//!   attribute of a vertex with it (`actor::sever_mesh`, `Mesh::duplicate_vertices`); FaceGen
//!   moves a head's positions only and keeps its normals and tangents (`nvforever`
//!   `facegen::FaceGenCache::morph`) [design]. That the files of characters, armour and
//!   creatures store their arrays in the frame nif.md §6 observed on static models is a
//!   [hypothesis]: the same block and flag, not part of that sample.
//!
//! Test aid `NVF_STORED_TANGENTS=0`: every shape's tangents are generated, as before, the
//! actor parts' too. [`summary`] (static models) and [`actor_summary`] give the run's
//! counts (`nvforever` logs them at exit).

use bevy::mesh::{Mesh, VertexAttributeValues};
use bevy::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// Where a shape's tangents come from when its normal map needs them.
#[derive(Clone, Copy, Debug)]
pub enum Tangents<'a> {
    /// Generated (mikktspace).
    Generate,
    /// The mesh's own when it has them (a copy of a mesh that had them generated before),
    /// generated otherwise.
    Keep,
    /// Those stored in the shape-data block (module notes) when usable and the test aid
    /// allows them, generated otherwise; counted with `Shapes`' kind.
    Stored(&'a StoredArrays, Shapes),
}

/// Whose shape asks for its stored tangents: the run's counts are kept apart
/// ([`summary`], [`actor_summary`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shapes {
    /// The static models' (`crate::model`).
    Models,
    /// The actor parts' (`crate::actor`).
    ActorParts,
}

impl Shapes {
    fn counters(self) -> &'static Counters {
        match self {
            Shapes::Models => &MODELS,
            Shapes::ActorParts => &ACTOR_PARTS,
        }
    }
}

/// The tangent arrays a shape-data block stores, one vector per vertex each, as
/// `fnv_nif::scene::mesh_data` decodes them (`crate::nif_spawn::build_mesh` hands them on);
/// empty when the block stores none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredArrays {
    /// The file's "Tangents" (along increasing v, module notes).
    pub tangents: Vec<[f32; 3]>,
    /// The file's "Bitangents" (along increasing u).
    pub bitangents: Vec<[f32; 3]>,
}

impl Tangents<'_> {
    /// Give `mesh` its tangents; whether it has them.
    pub(crate) fn add_to(self, mesh: &mut Mesh) -> bool {
        let counts = match self {
            Tangents::Stored(_, shapes) => shapes.counters(),
            _ => &MODELS,
        };
        self.add(mesh, enabled(), counts)
    }

    /// [`Self::add_to`], stored tangents allowed or not (the test aid, [`enabled`]), the
    /// stored ones' outcome counted in `counts`.
    fn add(self, mesh: &mut Mesh, stored_allowed: bool, counts: &Counters) -> bool {
        match self {
            Tangents::Keep if mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some() => true,
            Tangents::Stored(data, _) if stored_allowed => match for_mesh(data, mesh) {
                Ok(s) => {
                    count(&counts.stored, 1);
                    count(&counts.stored_vertices, s.tangents.len() as u64);
                    count(&counts.open_signs, s.open_signs as u64);
                    mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, s.tangents);
                    true
                }
                Err(why) => {
                    count(counts.unusable(why), 1);
                    generate(mesh)
                }
            },
            Tangents::Stored(..) => {
                count(&counts.generated_aid, 1);
                generate(mesh)
            }
            _ => generate(mesh),
        }
    }
}

/// Shapes [`generate`] gave no tangents for their non-finite input, and generator panics
/// it caught (#9499).
static GENERATOR_SKIPPED: AtomicU64 = AtomicU64::new(0);
static GENERATOR_PANICS: AtomicU64 = AtomicU64::new(0);

/// `Mesh::generate_tangents`, unable to take the model down (#9499): a mesh whose
/// positions, normals or texture coordinates are not all finite gets none, and a panic
/// inside the generator (bevy_mikktspace 1.0 unwraps on some geometry [observed: a
/// regenerated distant-land block's `mikktspace.rs:518` in a 0.10.0 player log]) leaves
/// the shape without them. Either way the shape is drawn, its normal map flat [design].
fn generate(mesh: &mut Mesh) -> bool {
    if !finite_for_tangents(mesh) {
        count(&GENERATOR_SKIPPED, 1);
        return false;
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mesh.generate_tangents())) {
        Ok(r) => r.is_ok(),
        Err(_) => {
            count(&GENERATOR_PANICS, 1);
            warn!("tangents: the generator failed on a shape of {} vertices; it is drawn without generated tangents", mesh.count_vertices());
            false
        }
    }
}

/// Whether every position, normal and texture coordinate the generator reads is finite.
fn finite_for_tangents(mesh: &Mesh) -> bool {
    let finite = |a: Option<&VertexAttributeValues>| match a {
        Some(VertexAttributeValues::Float32x3(v)) => v.iter().flatten().all(|x| x.is_finite()),
        Some(VertexAttributeValues::Float32x2(v)) => v.iter().flatten().all(|x| x.is_finite()),
        _ => true,
    };
    finite(mesh.attribute(Mesh::ATTRIBUTE_POSITION)) && finite(mesh.attribute(Mesh::ATTRIBUTE_NORMAL)) && finite(mesh.attribute(Mesh::ATTRIBUTE_UV_0))
}

/// Why a shape's stored tangents are not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unusable {
    /// The block stores none (or the mesh has no normals).
    Absent,
    /// An array's length is not one vector per vertex.
    Count,
    /// A used vertex has a value that is not finite.
    NotFinite,
    /// A used vertex has a zero vector or a bitangent along its normal.
    Degenerate,
}

/// Whether stored tangents are used: unless the test aid `NVF_STORED_TANGENTS=0`.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = aid_allows(std::env::var("NVF_STORED_TANGENTS").ok().as_deref());
        if on {
            info!("models: normal-map tangents of static models and actor parts read from their files where stored and usable (NVF_STORED_TANGENTS=0 generates them all)");
        } else {
            info!("test aid NVF_STORED_TANGENTS=0: every model's and actor part's normal-map tangents generated (mikktspace), none read from the files");
        }
        on
    })
}

/// The test aid's value read: anything but `0` leaves stored tangents on.
fn aid_allows(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("0")
}

/// A shape's Bevy tangents read from its file.
#[derive(Clone, Debug, PartialEq)]
pub struct Stored {
    /// Per vertex: unit xyz, w = ±1.
    pub tangents: Vec<[f32; 4]>,
    /// Used vertices whose sign the arrays leave open (module notes).
    pub open_signs: usize,
}

/// Bevy tangents for `mesh` from the arrays stored in its shape-data block
/// ([`from_stored`] over the mesh's normals and the vertices its triangles use).
pub fn for_mesh(stored: &StoredArrays, mesh: &Mesh) -> Result<Stored, Unusable> {
    if stored.tangents.is_empty() || stored.bitangents.is_empty() {
        return Err(Unusable::Absent);
    }
    let (tangents, bitangents) = (stored.tangents.as_flattened(), stored.bitangents.as_flattened());
    let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { return Err(Unusable::Absent) };
    let mut used = vec![false; normals.len()];
    if let Some(indices) = mesh.indices() {
        for i in indices.iter() {
            if let Some(u) = used.get_mut(i) {
                *u = true;
            }
        }
    }
    from_stored(normals, tangents, bitangents, &used)
}

/// Bevy tangents (unit xyz, w = ±1) from per-vertex `normals` and a shape's stored
/// `tangents` and `bitangents` (three floats a vertex each), the vertices of `used` checked
/// (module notes): xyz is the stored bitangent with its part along the normal taken out,
/// w the sign that turns w × cross(normal, xyz) towards minus the stored tangent.
pub fn from_stored(normals: &[[f32; 3]], tangents: &[f32], bitangents: &[f32], used: &[bool]) -> Result<Stored, Unusable> {
    let n = normals.len();
    if tangents.len() != 3 * n || bitangents.len() != 3 * n || used.len() != n {
        return Err(Unusable::Count);
    }
    let mut out = Stored { tangents: Vec::with_capacity(n), open_signs: 0 };
    for (i, normal) in normals.iter().enumerate() {
        let at = |a: &[f32]| Vec3::new(a[3 * i], a[3 * i + 1], a[3 * i + 2]);
        match vertex(Vec3::from_array(*normal), at(tangents), at(bitangents)) {
            Ok((t, open)) => {
                out.tangents.push(t);
                out.open_signs += usize::from(open && used[i]);
            }
            Err(_) if !used[i] => out.tangents.push([1.0, 0.0, 0.0, 1.0]),
            Err(why) => return Err(why),
        }
    }
    Ok(out)
}

/// Smallest length of the bitangent once its part along the normal is taken out, and of
/// the tangent's part across the normal and that bitangent, both as a share of unit
/// vectors [engineering choice: about 0.06 degrees from the normal (or from the
/// bitangent); closer, the direction or the sign is noise].
const MIN_PART: f32 = 1e-3;

/// One vertex's Bevy tangent ([`from_stored`]), and whether its sign is left open (the
/// stored tangent along the bitangent, module notes).
fn vertex(normal: Vec3, tangent: Vec3, bitangent: Vec3) -> Result<([f32; 4], bool), Unusable> {
    if !(normal.is_finite() && tangent.is_finite() && bitangent.is_finite()) {
        return Err(Unusable::NotFinite);
    }
    let (Some(n), Some(t), Some(b)) = (normal.try_normalize(), tangent.try_normalize(), bitangent.try_normalize()) else { return Err(Unusable::Degenerate) };
    let across = b - n * n.dot(b);
    if across.length() < MIN_PART {
        return Err(Unusable::Degenerate);
    }
    let x = across.normalize();
    let side = n.cross(x).dot(-t);
    Ok(([x.x, x.y, x.z, if side < 0.0 { -1.0 } else { 1.0 }], side.abs() < MIN_PART))
}

/// The run's counts of one kind of shape ([`Shapes`]) whose normal map asked for stored
/// tangents, by where they came from.
struct Counters {
    stored: AtomicU64,
    stored_vertices: AtomicU64,
    open_signs: AtomicU64,
    absent: AtomicU64,
    count: AtomicU64,
    not_finite: AtomicU64,
    degenerate: AtomicU64,
    generated_aid: AtomicU64,
}

impl Counters {
    const fn new() -> Self {
        Self {
            stored: AtomicU64::new(0),
            stored_vertices: AtomicU64::new(0),
            open_signs: AtomicU64::new(0),
            absent: AtomicU64::new(0),
            count: AtomicU64::new(0),
            not_finite: AtomicU64::new(0),
            degenerate: AtomicU64::new(0),
            generated_aid: AtomicU64::new(0),
        }
    }

    fn unusable(&self, why: Unusable) -> &AtomicU64 {
        match why {
            Unusable::Absent => &self.absent,
            Unusable::Count => &self.count,
            Unusable::NotFinite => &self.not_finite,
            Unusable::Degenerate => &self.degenerate,
        }
    }

    /// The counts as a line headed `what` ([`summary`]).
    fn line(&self, what: &str) -> String {
        let g = |c: &AtomicU64| c.load(Ordering::Relaxed);
        let generated = g(&self.absent) + g(&self.count) + g(&self.not_finite) + g(&self.degenerate) + g(&self.generated_aid);
        format!(
            "{what}: normal-map tangents of {} shapes read from their files ({} vertices, {} signs left open), {generated} generated (none stored {}, wrong length {}, not finite {}, degenerate {}, test aid {})",
            g(&self.stored),
            g(&self.stored_vertices),
            g(&self.open_signs),
            g(&self.absent),
            g(&self.count),
            g(&self.not_finite),
            g(&self.degenerate),
            g(&self.generated_aid)
        )
    }
}

static MODELS: Counters = Counters::new();
static ACTOR_PARTS: Counters = Counters::new();

fn count(c: &AtomicU64, n: u64) {
    c.fetch_add(n, Ordering::Relaxed);
}

/// The run's static-model shapes whose normal map needed tangents, by where they came
/// from: `models: normal-map tangents of 812 shapes read from their files (95310
/// vertices, 41 signs left open), 3 generated (none stored 1, wrong length 0, not finite 0,
/// degenerate 2, test aid 0)`. The actor parts' are [`actor_summary`].
pub fn summary() -> String {
    MODELS.line("models")
}

/// [`summary`] for the actor parts' shapes (`crate::actor`), counted apart: `actor parts:
/// normal-map tangents of 140 shapes read from their files (…), 2 generated (…)`. A shape
/// is counted each time its part is prepared (`actor::prepare_part_into`; prepared parts
/// are kept in `actor::ActorParts`), not per actor that wears it.
pub fn actor_summary() -> String {
    ACTOR_PARTS.line("actor parts")
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Indices, PrimitiveTopology};

    /// A quad in the XY plane facing +Z, its texture's u along +X and v along -Y (the
    /// image's rows down the screen) or, `mirrored`, along +Y.
    fn quad(mirrored: bool) -> Mesh {
        let v = |y: f32| if mirrored { y } else { 1.0 - y };
        let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::all());
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
        m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4]);
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, v(0.0)], [1.0, v(0.0)], [1.0, v(1.0)], [0.0, v(1.0)]]);
        m.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
        m
    }

    /// The arrays a file stores for a shape (module notes, nif.md §6): "bitangents" along
    /// increasing u, "tangents" along increasing v (`texture_gradients`).
    fn stored_like_the_files(mesh: &Mesh) -> (Vec<f32>, Vec<f32>) {
        let (du, dv) = texture_gradients(mesh);
        (dv.iter().flat_map(|v| v.to_array()).collect(), du.iter().flat_map(|v| v.to_array()).collect())
    }

    /// Per vertex, the sum over its triangles of the position's change along u and v.
    fn texture_gradients(mesh: &Mesh) -> (Vec<Vec3>, Vec<Vec3>) {
        let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
        let idx: Vec<usize> = mesh.indices().unwrap().iter().collect();
        let (mut du, mut dv) = (vec![Vec3::ZERO; p.len()], vec![Vec3::ZERO; p.len()]);
        for t in idx.chunks(3) {
            let (p0, p1, p2) = (Vec3::from(p[t[0]]), Vec3::from(p[t[1]]), Vec3::from(p[t[2]]));
            let (w0, w1, w2) = (Vec2::from(uv[t[0]]), Vec2::from(uv[t[1]]), Vec2::from(uv[t[2]]));
            let (e1, e2, s1, s2) = (p1 - p0, p2 - p0, w1 - w0, w2 - w0);
            let r = 1.0 / (s1.x * s2.y - s2.x * s1.y);
            let (gu, gv) = ((e1 * s2.y - e2 * s1.y) * r, (e2 * s1.x - e1 * s2.x) * r);
            for &k in t {
                du[k] += gu;
                dv[k] += gv;
            }
        }
        (du, dv)
    }

    #[test]
    fn degenerate_and_non_finite_shapes_pass_tangent_generation_without_a_panic() {
        // #9499: a zero-area triangle, a repeated index and a triangle with no texture
        // stretch, beside an ordinary one: generated, no panic.
        let mut m = quad(false);
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        m.insert_indices(Indices::U32(vec![0, 1, 2, 0, 0, 3, 0, 1, 3]));
        assert!(generate(&mut m));
        // NaN texture coordinates and a NaN position: no tangents, the mesh kept as it was.
        for (attr, nan) in [(Mesh::ATTRIBUTE_UV_0, true), (Mesh::ATTRIBUTE_POSITION, false)] {
            let mut m = quad(false);
            if nan {
                m.insert_attribute(attr, vec![[f32::NAN, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, f32::NAN]]);
            } else {
                m.insert_attribute(attr, vec![[0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
            }
            let before = GENERATOR_SKIPPED.load(Ordering::Relaxed);
            assert!(!generate(&mut m));
            assert!(m.attribute(Mesh::ATTRIBUTE_TANGENT).is_none());
            assert!(GENERATOR_SKIPPED.load(Ordering::Relaxed) > before);
        }
    }

    fn generated(mut mesh: Mesh) -> Vec<[f32; 4]> {
        mesh.generate_tangents().unwrap();
        let Some(VertexAttributeValues::Float32x4(t)) = mesh.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        t.clone()
    }

    fn data(tangents: Vec<f32>, bitangents: Vec<f32>) -> StoredArrays {
        StoredArrays { tangents: tangents.as_chunks::<3>().0.to_vec(), bitangents: bitangents.as_chunks::<3>().0.to_vec() }
    }

    fn assert_close(ours: &[[f32; 4]], theirs: &[[f32; 4]]) {
        assert_eq!(ours.len(), theirs.len());
        for (a, b) in ours.iter().zip(theirs) {
            assert!(Vec3::from_slice(a).dot(Vec3::from_slice(b)) > 0.999, "{a:?} against {b:?}");
            assert_eq!(a[3], b[3], "the sign: {a:?} against {b:?}");
        }
    }

    #[test]
    fn stored_arrays_give_the_generators_frame() {
        for mirrored in [false, true] {
            let mesh = quad(mirrored);
            let (t, b) = stored_like_the_files(&mesh);
            let used = vec![true; 4];
            let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { panic!() };
            let ours = from_stored(normals, &t, &b, &used).unwrap();
            assert_eq!(ours.open_signs, 0);
            let ours = ours.tangents;
            assert_close(&ours, &generated(mesh.clone()));
            // The image's rows down the screen (v along -Y): Bevy's bitangent is up it, +Y,
            // the same side as cross(normal, tangent).
            assert_eq!(ours[0][3], if mirrored { -1.0 } else { 1.0 }, "mirrored {mirrored}");
        }
    }

    #[test]
    fn the_bitangent_loses_its_part_along_the_normal() {
        let (t, open) = vertex(Vec3::Z, Vec3::Y, Vec3::new(1.0, 0.0, 0.5)).unwrap();
        assert!((Vec3::from_slice(&t) - Vec3::X).length() < 1e-6, "{t:?}");
        assert_eq!((t[3], open), (-1.0, false));
        assert_eq!(vertex(Vec3::Z, -Vec3::Y, Vec3::X).unwrap().0[3], 1.0);
    }

    #[test]
    fn a_tangent_along_the_bitangent_leaves_the_sign_to_its_remainder() {
        // The tangent a hair off the bitangent towards -Y: the sign of that remainder.
        let (t, open) = vertex(Vec3::Z, Vec3::new(1.0, -1e-5, 0.0), Vec3::X).unwrap();
        assert_eq!((t, open), ([1.0, 0.0, 0.0, 1.0], true));
        let (t, open) = vertex(Vec3::Z, Vec3::new(1.0, 1e-5, 0.0), Vec3::X).unwrap();
        assert_eq!((t, open), ([1.0, 0.0, 0.0, -1.0], true));
        // None at all: +.
        assert_eq!(vertex(Vec3::Z, Vec3::X, Vec3::X).unwrap(), ([1.0, 0.0, 0.0, 1.0], true));
        // Counted at the vertices triangles use only.
        let normals = [[0.0, 0.0, 1.0]; 2];
        let along_u = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        assert_eq!(from_stored(&normals, &along_u, &along_u, &[true, true]).unwrap().open_signs, 2);
        assert_eq!(from_stored(&normals, &along_u, &along_u, &[false, true]).unwrap().open_signs, 1);
    }

    #[test]
    fn unusable_arrays_are_named() {
        let normals = [[0.0, 0.0, 1.0]; 2];
        let used = [true, true];
        let good = [0.0, 1.0, 0.0, 0.0, 1.0, 0.0];
        let along_u = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        assert!(from_stored(&normals, &good, &along_u, &used).is_ok());
        assert_eq!(from_stored(&normals, &good[..3], &along_u, &used), Err(Unusable::Count));
        assert_eq!(from_stored(&normals, &good, &along_u[..3], &used), Err(Unusable::Count));
        let nan = [f32::NAN, 1.0, 0.0, 0.0, 1.0, 0.0];
        assert_eq!(from_stored(&normals, &nan, &along_u, &used), Err(Unusable::NotFinite));
        let zero = [0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(from_stored(&normals, &zero, &along_u, &used), Err(Unusable::Degenerate));
        // A bitangent along the normal has no direction across it.
        let up = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        assert_eq!(from_stored(&normals, &good, &up, &used), Err(Unusable::Degenerate));
        // A vertex no triangle uses does not count.
        let t = from_stored(&normals, &nan, &along_u, &[false, true]).unwrap().tangents;
        assert_eq!(t[0], [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(t[1], [1.0, 0.0, 0.0, -1.0]);
    }

    #[test]
    fn a_shape_without_usable_arrays_gets_generated_tangents() {
        let mesh = quad(false);
        let want = generated(mesh.clone());
        let mut none = mesh.clone();
        assert!(Tangents::Stored(&StoredArrays::default(), Shapes::Models).add(&mut none, true, &Counters::new()));
        let Some(VertexAttributeValues::Float32x4(got)) = none.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        assert_close(got, &want);
        assert_eq!(for_mesh(&StoredArrays::default(), &mesh), Err(Unusable::Absent));
        let (t, b) = stored_like_the_files(&mesh);
        assert_eq!(for_mesh(&data(t[..9].to_vec(), b.clone()), &mesh), Err(Unusable::Count));
        let mut broken = mesh.clone();
        let mut nan = t.clone();
        nan[0] = f32::NAN;
        assert!(Tangents::Stored(&data(nan, b.clone()), Shapes::Models).add(&mut broken, true, &Counters::new()));
        let Some(VertexAttributeValues::Float32x4(got)) = broken.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        assert_close(got, &want);
        let mut no_normals = mesh.clone();
        no_normals.remove_attribute(Mesh::ATTRIBUTE_NORMAL);
        assert_eq!(for_mesh(&data(t, b), &no_normals), Err(Unusable::Absent));
    }

    #[test]
    fn a_shape_with_usable_arrays_takes_them() {
        let mesh = quad(true);
        // Stored tangents a little off the generator's: the result is the stored ones.
        let (mut t, mut b) = stored_like_the_files(&mesh);
        b[1] = 0.2;
        t[0] = 0.1;
        let mut ours = mesh.clone();
        assert!(Tangents::Stored(&data(t.clone(), b.clone()), Shapes::Models).add(&mut ours, true, &Counters::new()));
        let Some(VertexAttributeValues::Float32x4(got)) = ours.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { panic!() };
        assert_eq!(got, &from_stored(normals, &t, &b, &[true; 4]).unwrap().tangents);
        assert!(Vec3::from_slice(&got[0]).dot(Vec3::from_slice(&b[..3]).normalize()) > 0.9999);
        // The test aid (`NVF_STORED_TANGENTS=0`): the same arrays, generated tangents.
        let mut aid = mesh.clone();
        assert!(Tangents::Stored(&data(t, b), Shapes::Models).add(&mut aid, false, &Counters::new()));
        let Some(VertexAttributeValues::Float32x4(got)) = aid.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        assert_close(got, &generated(mesh));
    }

    /// `build_mesh` hands on the arrays the shape-data block's decoding (`mesh_data`)
    /// already read, so they are not read from the block a second time.
    #[test]
    fn the_mesh_comes_with_the_blocks_decoded_arrays() {
        use fnv_nif::{Struct, Value};
        let list = |data: Vec<f32>| Value::FloatList { dim: 3, data };
        let block = |stored: bool| {
            let mut fields = vec![
                ("vertices".into(), list(vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0])),
                ("normals".into(), list(vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0])),
                ("triangles".into(), Value::IntList(vec![0, 1, 2])),
            ];
            if stored {
                fields.push(("tangents".into(), list(vec![0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0])));
                fields.push(("bitangents".into(), list(vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0])));
            }
            Struct { fields }
        };
        let (mesh, _, stored) = crate::nif_spawn::build_mesh(&block(true)).unwrap().unwrap();
        assert_eq!(stored, StoredArrays { tangents: vec![[0.0, 1.0, 0.0]; 3], bitangents: vec![[1.0, 0.0, 0.0]; 3] });
        assert_eq!(for_mesh(&stored, &mesh).unwrap().tangents, vec![[1.0, 0.0, 0.0, -1.0]; 3]);
        let (mesh, _, none) = crate::nif_spawn::build_mesh(&block(false)).unwrap().unwrap();
        assert_eq!(none, StoredArrays::default());
        assert_eq!(for_mesh(&none, &mesh), Err(Unusable::Absent));
    }

    #[test]
    fn keep_and_generate_ignore_the_files() {
        let mesh = quad(false);
        let mut kept = mesh.clone();
        kept.insert_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[0.0, 1.0, 0.0, 1.0]; 4]);
        assert!(Tangents::Keep.add(&mut kept, true, &Counters::new()));
        let Some(VertexAttributeValues::Float32x4(k)) = kept.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        assert_eq!(k[0], [0.0, 1.0, 0.0, 1.0]);
        let mut fresh = mesh.clone();
        assert!(Tangents::Generate.add(&mut fresh, true, &Counters::new()));
        let Some(VertexAttributeValues::Float32x4(g)) = fresh.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        assert_close(g, &generated(mesh));
    }

    /// An actor part's shape (`actor::prepare_part_into`) asks with its skin weights
    /// already read: they change nothing of the tangents, and the outcome is counted with
    /// the actor parts, apart from the static models.
    #[test]
    fn a_skinned_part_takes_them_and_is_counted_apart() {
        assert!(std::ptr::eq(Shapes::Models.counters(), &MODELS));
        assert!(std::ptr::eq(Shapes::ActorParts.counters(), &ACTOR_PARTS));
        let mesh = quad(true);
        let (t, b) = stored_like_the_files(&mesh);
        let mut skinned = mesh.clone();
        skinned.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0, 1, 0, 0]; 4]));
        skinned.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[0.5f32, 0.5, 0.0, 0.0]; 4]);
        let counts = Counters::new();
        assert!(Tangents::Stored(&data(t.clone(), b.clone()), Shapes::ActorParts).add(&mut skinned, true, &counts));
        let Some(VertexAttributeValues::Float32x4(got)) = skinned.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        assert_close(got, &generated(mesh.clone()));
        let mut nan = t.clone();
        nan[0] = f32::NAN;
        assert!(Tangents::Stored(&data(nan, b.clone()), Shapes::ActorParts).add(&mut mesh.clone(), true, &counts));
        assert!(Tangents::Stored(&data(t, b), Shapes::ActorParts).add(&mut mesh.clone(), false, &counts));
        assert!(Tangents::Generate.add(&mut mesh.clone(), true, &counts));
        assert_eq!(
            counts.line("actor parts"),
            "actor parts: normal-map tangents of 1 shapes read from their files (4 vertices, 0 signs left open), 2 generated (none stored 0, wrong length 0, not finite 1, degenerate 0, test aid 1)"
        );
        // The static models' line keeps its head (the smoke scenarios read it); the actor
        // parts' does not carry it.
        assert!(Counters::new().line("models").starts_with("models: normal-map tangents of 0 shapes read from their files ("));
        assert!(!counts.line("actor parts").contains("models:"));
    }

    #[test]
    fn the_test_aid_turns_them_off_with_0_only() {
        assert!(aid_allows(None));
        assert!(aid_allows(Some("1")));
        assert!(aid_allows(Some("")));
        assert!(!aid_allows(Some("0")));
        assert!(!aid_allows(Some(" 0 ")));
    }
}
