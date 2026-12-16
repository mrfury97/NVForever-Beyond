//! The pose a designer left a placed jointed object in: clutter skeletons
//! (`meshes\clutter\skeleton\…`, MSTT) whose reference carries `XRGD` "Ragdoll Bones"
//! (docs/spec-notes/dead-on-spawn.md §5.1). Without it they stood in the file's own pose,
//! upright with the arms out, where the original shows them lying on the floor (playtest
//! list 5 item 71, the Goodsprings cave).
//!
//! What the entries mean here [observed: `fnvtool esm decode` and `nif decode` of the
//! Goodsprings cave's three skeletons, `skeletonfemale50scasual.nif` and
//! `skeletonmale50scasual.nif`, 17 bodies and 17 entries each]:
//!
//! - Entry k belongs to the file's k-th collision object (the order `fnv_collide` reads
//!   them in, the blocks' order).
//! - Each entry is its body node's transform under the node's parent, in the convention
//!   of a reference's rotation (`authored_pose`): for a node under another body node the
//!   positions repeat the file's own local translations (forearm under upper arm 23.81 in
//!   both, head under torso 45.09 against 45.10, right upper arm under torso (40.72, −11.59,
//!   −2.33) against (40.76, −11.68, −2.21)); for a node under the file's root, the root
//!   standing for the reference. Read so, the bodies of the three lie within 15 to 35 units
//!   of height of each other, scattered as a fallen skeleton's, the first entry at the
//!   reference's position [hypothesis for the root-level ones: the alternative, under the
//!   first body, put the thighs 30 units below the arm].
//! - Nodes without a body keep their place under their parent.
//! - A body on the model's root (the globe's stand, the hanging office light's ceiling
//!   plate): its entry is not used and the root stays where the reference puts it
//!   [observed: that entry repeats the reference's own world position and rotation on 115
//!   of 118 hanging lights and 80 of 84 globes in FalloutNV.esm, while the entries below
//!   the root are local transforms like the skeletons'; dead-on-spawn.md §5.4, issue
//!   #6068]. A model whose only body is on the root is the file's own pose.
//!
//! The collision is posed by the same rule from the same entries, on the physics side
//! (`crate::phys::prepare`, `fnv_collide::nif::NodeTree`), and held where it lies.
//!
//! Both drawing paths pose through [`drawn`] and [`shape_transform`]: render streaming
//! for references enabled at the start (nvforever `world.rs`) and `crate::script_draw`
//! for those a script, or a save, enables later (issue #2339: the Wild Wasteland
//! refrigerator skeleton stood upright, drawn by `script_draw` without its `XRGD`). Kept
//! here, in the crate both use, so the two cannot drift [design, #2339].

use bevy::math::{Affine3A, Mat3, Vec3};
use fnv_esm::LoadOrder;
use fnv_nif::scene::Decoded;
use fnv_nif::NifFile;
use nvf_assets::data::GameData;
use nvf_assets::model::{ModelNode, PreparedShape};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

/// The node a collision object hangs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyNode {
    /// The model's root, which the reference's own transform stands for (issue #6068).
    Root,
    /// A node below the root, by name (`None`: unnamed).
    Below(Option<String>),
}

impl BodyNode {
    /// A body on the node named `name`, below the root (tests, tools).
    pub fn named(name: &str) -> BodyNode {
        BodyNode::Below(Some(name.to_string()))
    }
}

/// The nodes a file's collision objects hang on, in body order.
pub type BodyNodes = Arc<Vec<BodyNode>>;

/// [`BodyNodes`] by archive path (`None`: no collision).
static BODIES: LazyLock<Mutex<HashMap<String, Option<BodyNodes>>>> = LazyLock::new(Default::default);

pub use fnv_world::xrgd::{matching, posable, stored, Bone};

/// The nodes the collision objects of the file at `path` hang on, in body order. A file
/// that breaks the reader (a panic, caught) counts as one without collision.
pub fn body_nodes(data: &GameData, path: &str) -> Option<BodyNodes> {
    let key = fnv_vfs::normalize(path);
    let mut cache = BODIES.lock().ok()?;
    cache
        .entry(key.clone())
        .or_insert_with(|| {
            let bytes = data.read(&key)?;
            let read = nvf_assets::guard::guarded(|| {
                let Ok(file) = NifFile::parse(&bytes, Some(&data.schema)) else { return Ok(None) };
                let dec = Decoded::new(&file, &bytes, &data.schema);
                let ex = fnv_collide::nif::extract_collision(&file, &dec);
                let root = file.footer.roots.first().and_then(|&r| usize::try_from(r).ok());
                let node = |o: &fnv_collide::nif::RawCollision| if Some(o.node_block) == root { BodyNode::Root } else { BodyNode::Below(o.node_name.clone()) };
                Ok((!ex.objects.is_empty()).then(|| Arc::new(ex.objects.iter().map(node).collect())))
            });
            read.unwrap_or_else(|e| {
                bevy::log::warn!("clutter pose: {key}: collision not read ({e}); left in the file's pose");
                None
            })
        })
        .clone()
}

/// Every node's transform from the model's root (game space, the root's own left out)
/// with the bodies' nodes put where `bones` says (module notes); a body on the root keeps
/// the root where the reference puts it, its entry unused (issue #6068: that entry holds
/// the reference's own world place, dead-on-spawn.md §5.4). `Err` with the reason when
/// the entries do not match the bodies (`xrgd::matching`), a body's node is missing, an
/// entry is not finite or a node's parent does not come before it (a broken record or
/// model).
pub fn pose(nodes: &[ModelNode], bodies: &[BodyNode], bones: &[Bone]) -> Result<Vec<Affine3A>, &'static str> {
    let n = matching(bones.len(), bodies.len(), matches!(bodies, [BodyNode::Root]))?;
    let bones = &bones[..n];
    if !bones.iter().all(|b| b.position.iter().chain(&b.angles).all(|v| v.is_finite())) {
        return Err("an entry is not finite");
    }
    let mut local: Vec<Affine3A> = nodes.iter().map(|n| n.local).collect();
    for (body, bone) in bodies.iter().zip(bones) {
        let name = match body {
            BodyNode::Root => continue,
            BodyNode::Below(name) => name.as_deref().ok_or("a body's node is unnamed")?,
        };
        let i = nodes.iter().position(|n| n.name.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(name))).ok_or("a body's node is not in the model")?;
        let scale = Vec3::new(local[i].matrix3.x_axis.length(), local[i].matrix3.y_axis.length(), local[i].matrix3.z_axis.length());
        // The entry's rotation in a reference's convention (row-major, `v' = M v`).
        let r: Mat3 = Mat3::from_cols_array(&bone.rotation()).transpose();
        local[i] = Affine3A::from_mat3_translation(r * Mat3::from_diagonal(scale), Vec3::from(bone.position));
    }
    // Parents come before their children (`model_nodes`).
    let mut world: Vec<Affine3A> = Vec::with_capacity(nodes.len());
    for (i, n) in nodes.iter().enumerate() {
        let parent = match n.parent {
            Some(p) => *world.get(p).ok_or("a node's parent comes after it")?,
            None => Affine3A::IDENTITY,
        };
        world.push(parent * local[i]);
    }
    Ok(world)
}

/// A reference drawn in its stored pose: every node's transform from the model's root
/// ([`pose`]) and how many bodies were posed.
#[derive(Debug, Clone)]
pub struct Posed {
    pub nodes: Vec<Affine3A>,
    pub bodies: usize,
}

/// The pose reference `r` (base type `sig`, model `path` with `nodes`) is drawn in, or
/// `None` when it is drawn in the file's own pose: not a [`posable`] type, no `XRGD`, a
/// model without collision, every body on the model's root (nothing for an entry to
/// move), or entries that do not fit (logged once per model,
/// [`log_refused`]). `bodies` gives the model's body nodes ([`body_nodes`], which reads
/// the file; asked for only when the reference is posable and has `XRGD`). The one rule
/// both drawing paths use (module notes).
pub fn drawn(lo: &LoadOrder, sig: &[u8; 4], r: u32, path: &str, nodes: &[ModelNode], bodies: impl FnOnce() -> Option<BodyNodes>) -> Option<Posed> {
    if !posable(sig) {
        return None;
    }
    let bones = stored(lo, r)?;
    let bodies = bodies()?;
    match pose(nodes, &bodies, &bones) {
        // Every body on the root (a lone body there, issue #6068): no entry moves a node,
        // so it is the file's own pose, drawn as an unposed model is.
        Ok(_) if bodies.iter().all(|b| *b == BodyNode::Root) => None,
        Ok(nodes) => Some(Posed { nodes, bodies: bodies.len() }),
        Err(why) => {
            log_refused(path, why, &bones, &bodies);
            None
        }
    }
}

/// Where a shape is drawn under the reference: posed, under its node's stored pose
/// (`p[n] * own`); otherwise, or for a shape on the root, the file's own transform.
pub fn shape_transform(posed: Option<&Posed>, s: &PreparedShape) -> Affine3A {
    match (posed, s.node) {
        (Some(p), Some(n)) => p.nodes.get(n).map_or(s.transform, |t| *t * s.own),
        _ => s.transform,
    }
}

/// Once per model, log why a reference's `XRGD` does not pose it (issue #1400). `why` is
/// [`matching`]'s count reason or [`pose`]'s model reason.
pub fn log_refused(path: &str, why: &str, bones: &[Bone], bodies: &[BodyNode]) {
    static TOLD: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    let key = fnv_vfs::normalize(path);
    if TOLD.lock().ok().map(|mut s| s.insert(key)).unwrap_or(false) {
        let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        bevy::log::warn!(
            "clutter pose: {path}: its XRGD does not fit ({why}; {}, {}); left in the file's pose",
            count(bones.len(), "entry", "entries"),
            count(bodies.len(), "body", "bodies"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, parent: Option<usize>, t: Vec3) -> ModelNode {
        ModelNode { name: Some(name.into()), parent, local: Affine3A::from_translation(t), billboard: None, addon: None, damage_stages: None }
    }

    #[test]
    fn bodies_take_their_entries_and_children_follow() {
        // Root → Torso (body 0) → Ribs (no body) and Head (body 1).
        let nodes = vec![node("Torso", None, Vec3::new(0.0, 0.0, 69.0)), node("Ribs", Some(0), Vec3::new(10.0, 0.0, 0.0)), node("Head", Some(0), Vec3::new(45.0, 0.0, 0.0))];
        let bodies = vec![BodyNode::named("Torso"), BodyNode::named("head")];
        // The torso lies at the reference turned 90° about z (a clockwise angle, as
        // references store it), the head 45 out along it, unturned.
        let bones = [Bone { position: [0.0; 3], angles: [0.0, 0.0, -std::f32::consts::FRAC_PI_2] }, Bone { position: [45.0, 0.0, 0.0], angles: [0.0; 3] }];
        let w = pose(&nodes, &bodies, &bones).unwrap();
        let at = |i: usize| w[i].translation;
        assert!((Vec3::from(at(0)) - Vec3::ZERO).length() < 1e-4);
        assert!((Vec3::from(at(2)) - Vec3::new(0.0, 45.0, 0.0)).length() < 1e-4, "{:?}", at(2));
        // The ribs keep their place under the torso.
        assert!((Vec3::from(at(1)) - Vec3::new(0.0, 10.0, 0.0)).length() < 1e-4, "{:?}", at(1));
        assert!(pose(&nodes, &bodies, &bones[..1]).is_err(), "fewer entries than bodies");
        assert!(pose(&nodes, &[BodyNode::named("Torso"), BodyNode::named("Tail")], &bones).is_err(), "a body's node must exist");
        assert_eq!(pose(&nodes, &[BodyNode::named("Torso"), BodyNode::Below(None)], &bones).unwrap_err(), "a body's node is unnamed");
        let nan = [bones[0], Bone { position: [f32::NAN, 0.0, 0.0], ..bones[1] }];
        assert_eq!(pose(&nodes, &bodies, &nan).unwrap_err(), "an entry is not finite");
        let looped = vec![node("Torso", Some(1), Vec3::ZERO), node("Head", Some(0), Vec3::ZERO)];
        assert_eq!(pose(&looped, &bodies, &bones).unwrap_err(), "a node's parent comes after it");
    }

    #[test]
    fn a_skeleton_part_poses_from_the_first_entries() {
        // A torso (five bodies: Torso, Head, RightUpArm, RightForeArm, RightHand) copied
        // with the whole clothed skeleton's 15-entry XRGD poses from the first five
        // entries; the ten extra entries are ignored (issue #1400).
        let nodes = vec![
            node("Torso", None, Vec3::ZERO),
            node("Head", Some(0), Vec3::new(45.0, 0.0, 0.0)),
            node("RightUpArm", Some(0), Vec3::new(40.0, -11.0, -2.0)),
            node("RightForeArm", Some(2), Vec3::new(23.0, 0.0, 0.0)),
            node("RightHand", Some(3), Vec3::new(18.0, 0.0, 0.0)),
        ];
        let bodies: Vec<BodyNode> = ["Torso", "Head", "RightUpArm", "RightForeArm", "RightHand"].iter().map(|n| BodyNode::named(n)).collect();
        let mut bones: Vec<Bone> = [0.0, 45.0, 40.0, 23.0, 18.0].iter().map(|&x| Bone { position: [x, 0.0, 0.0], angles: [0.0; 3] }).collect();
        while bones.len() < 15 {
            bones.push(Bone { position: [999.0; 3], angles: [0.0; 3] });
        }
        let w = pose(&nodes, &bodies, &bones).unwrap();
        // The hand sits at the end of its chain (Torso 0 → RightUpArm 40 → RightForeArm
        // 23 → RightHand 18): the first five entries posed it, the extras did not interfere.
        let hand = Vec3::from(w[4].translation);
        assert!((hand.x - 81.0).abs() < 1e-3, "{hand:?}");
        // One body below the root cannot stand for several entries.
        assert_eq!(pose(&nodes, &bodies[..1], &bones).unwrap_err(), "one body, but more XRGD entries than it can hold");
    }

    #[test]
    fn a_body_on_the_root_keeps_the_reference_place() {
        // The globe (issue #6068): body 0 on the root (`Globe01`, not among the nodes below
        // it), body 1 on the ball node `Globe01b` 17 up. Entry 0 holds the reference's own
        // world place, which must not move anything; entry 1 spins the ball a quarter turn.
        let nodes = vec![node("Globe01b", None, Vec3::new(0.0, 0.0, 17.0)), node("Axis", Some(0), Vec3::new(5.0, 0.0, 0.0))];
        let bodies = vec![BodyNode::Root, BodyNode::named("Globe01b")];
        let world = Bone { position: [1000.0, -2000.0, 500.0], angles: [0.0, 0.0, 0.7] };
        let spun = Bone { position: [0.0, 0.0, 17.0], angles: [0.0, 0.0, -std::f32::consts::FRAC_PI_2] };
        let w = pose(&nodes, &bodies, &[world, spun]).unwrap();
        assert!((Vec3::from(w[0].translation) - Vec3::new(0.0, 0.0, 17.0)).length() < 1e-4, "{:?}", w[0]);
        assert!((Vec3::from(w[1].translation) - Vec3::new(0.0, 5.0, 17.0)).length() < 1e-4, "the axis turns with the ball: {:?}", w[1]);

        // A lone body on the root with another model's extra entries (the unlit office light
        // carrying the hanging light's three): accepted, nothing moves.
        let light = vec![node("Lamp", None, Vec3::new(0.0, 0.0, -4.0))];
        let three = [world, Bone { position: [-40.0, 0.0, 5.0], angles: [0.0; 3] }, Bone { position: [2.0, 0.0, -30.0], angles: [0.0; 3] }];
        let w = pose(&light, &[BodyNode::Root], &three).unwrap();
        assert_eq!(w, vec![light[0].local]);
    }
}
