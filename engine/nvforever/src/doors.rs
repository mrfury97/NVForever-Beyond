//! Drawing doors that open in place: a DOOR reference without XTEL whose model has
//! "Open" and "Close" sequences is spawned with its node hierarchy (world.rs) and posed
//! every frame its state changes from `nvf_play::doors::Doors`, the clock the physics
//! and waiting actors follow too (docs/design/navmesh.md §6.1, docs/spec-notes/doors.md).
//! At rest a door holds the end of "Open" when open, and its stored pose when closed,
//! which is the end of "Close" for 606 of 610 keyframed door bodies [observed, doors.md
//! §1]; the Lucky 38's outer door's "Close" holds it open (`DoorMotion::closed`, #1541).
//!
//! A load door (with XTEL) is drawn as one piece under a holder carrying
//! [`AjarLeaf`] only while the seamless-doors `FadeAjar` transition is on
//! (world.rs), whatever its model holds — sequences, a rig, or neither — and
//! [`ajar_leaf_pose`] swings that holder a little about one edge of the
//! crossing's frame while a crossing takes it [design, #8227]. It is never
//! in `nvf_play::doors::Doors`: its open state, bodies and the simulation
//! are untouched, and at rest it stands as the static mesh did. The swing
//! is outward, toward the player: the far room is not drawn yet, so an
//! inward crack would show black through the gap and clip the frame
//! [design, #8227; the owner, 2026-12-15].

use bevy::prelude::*;
use fnv_world::doorway::DoorFrame;
use nvf_assets::anim_play::{Clip, Playing};
use nvf_assets::model::{DoorClips, PreparedModel};
use nvf_play::doors::{initial_open, DoorTiming, Doors};
use nvf_play::seamless::{SeamlessSettings, Staged};
use nvf_play::sim::SimState;
use std::collections::HashMap;
use std::sync::Arc;

/// How far a load door stands ajar at progress 1, swinging as one piece
/// about its hinge edge ([`AjarLeaf`]): ~4 degrees, a small crack
/// [design, #8227; the owner, 2026-12-15: smaller than before].
pub const LEAF_ANGLE: f32 = 0.07;

/// Whether load doors are drawn under a holder for the ajar swing: seamless
/// doors on and the `FadeAjar` transition [design, #8227]. Read where references spawn
/// (world.rs): a door already drawn when the player picks FadeAjar keeps its static
/// mesh until its cell streams in again.
pub fn ajar_drawn(settings: Option<&SeamlessSettings>) -> bool {
    settings.is_some_and(|s| s.on && s.transition.ajar())
}

/// The swing angle at `progress` (0 closed, 1 as far as it goes): [`LEAF_ANGLE`]
/// times the progress clamped to 0..=1; a non-finite progress stands closed.
fn leaf_angle(progress: f32) -> f32 {
    let p = if progress.is_finite() { progress.clamp(0.0, 1.0) } else { 0.0 };
    p * LEAF_ANGLE
}

/// A crossing frame's hinge and free edges in Bevy space, at the opening's
/// bottom: the hinge is the `+u()` edge. Which edge carries a door's hinges
/// is a guess — nothing at spawn names it, and at pose time only the frame
/// is known; if a door's real hinge is the other edge the crack opens at the
/// hinge side instead, still a crack [design, #8227].
fn leaf_hinge_free(frame: &DoorFrame) -> (Vec3, Vec3) {
    let u = frame.u();
    let o = frame.origin;
    let hw = frame.half_width;
    let hinge = nvf_play::space::to_bevy([o[0] + u[0] * hw, o[1] + u[1] * hw, o[2]]);
    let free = nvf_play::space::to_bevy([o[0] - u[0] * hw, o[1] - u[1] * hw, o[2]]);
    (hinge, free)
}

/// The outward direction in Bevy space: toward the frame's front normal
/// `n` (the side arrivals stand on, where the player is), as a difference
/// of converted points [design, #8227; the owner, 2026-12-15: outward, not
/// inward -- the far room is not drawn yet, so an inward crack shows black
/// through the gap and clips the frame].
fn leaf_outward(frame: &DoorFrame) -> Vec3 {
    let o = frame.origin;
    nvf_play::space::to_bevy([o[0] + frame.n[0], o[1] + frame.n[1], o[2]]) - nvf_play::space::to_bevy(o)
}

/// The sign of the swing about the vertical through the hinge
/// ([`leaf_hinge_free`]) that moves the free edge outward, toward the
/// player's side (`+n`): the sign for which the RotY velocity at the free
/// edge, `Y x (free - hinge)`, has a positive dot with [`leaf_outward`].
/// Computed from the frame, not assumed, so the choice follows either
/// orientation of it [design, #8227].
#[cfg(test)]
fn leaf_sign(frame: &DoorFrame) -> f32 {
    let (hinge, free) = leaf_hinge_free(frame);
    leaf_sign_for(frame, hinge, free)
}

/// [`leaf_sign`] for a given hinge and free edge.
fn leaf_sign_for(frame: &DoorFrame, hinge: Vec3, free: Vec3) -> f32 {
    if Vec3::Y.cross(free - hinge).dot(leaf_outward(frame)) < 0.0 { -1.0 } else { 1.0 }
}

/// The hinge and free edges of a door whose model origin stands at `origin` (Bevy
/// world space): a door model's origin is at its hinge edge, and the handle is on the
/// other side, so the frame edge nearer the origin is the hinge [design, #8227; the
/// owner, 2026-12-15: doors with the handle on the right opened from the handle side].
fn leaf_hinge_free_at(frame: &DoorFrame, origin: Vec3) -> (Vec3, Vec3) {
    let (a, b) = leaf_hinge_free(frame);
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
    if flat(a - origin).length_squared() <= flat(b - origin).length_squared() { (a, b) } else { (b, a) }
}

/// `rest` turned `angle` about the vertical line through `hinge` (Bevy
/// space): `H + R·(rest − H)` for the translation, `R·rest.rotation` for the
/// rotation, the scale unchanged. At angle 0, `rest` exactly.
#[cfg(test)]
fn leaf_transform(rest: Transform, hinge: Vec3, angle: f32) -> Transform {
    leaf_transform_in(rest, bevy::math::Affine3A::IDENTITY, hinge, angle)
}

/// On the root of a drawn door that opens in place.
#[derive(Component)]
pub struct DoorRig {
    pub form_id: u32,
    model: Arc<PreparedModel>,
    source: String,
    /// The rig's node entities by name.
    nodes: HashMap<String, Entity>,
    /// ONAM "Open by Default" of the placement.
    open_by_default: bool,
    /// The sequence (true: "Open") and time last shown.
    shown: Option<(bool, f32)>,
}

impl DoorRig {
    pub fn new(form_id: u32, model: Arc<PreparedModel>, source: &str, nodes: HashMap<String, Entity>, open_by_default: bool) -> DoorRig {
        DoorRig { form_id, model, source: source.to_string(), nodes, open_by_default, shown: None }
    }

    fn timing(&self) -> Option<DoorTiming> {
        let d = self.model.rig.as_ref()?.door.as_ref()?;
        Some(DoorTiming::new((d.open.start, d.open.stop, &d.open.text_keys), (d.close.start, d.close.stop, &d.close.text_keys)))
    }
}

/// On the holder of a drawn load door (a DOOR reference with XTEL), drawn as
/// one piece only while the seamless-doors `FadeAjar` transition is on
/// (world.rs) so [`ajar_leaf_pose`] can swing the whole piece a little
/// while a crossing takes it, whatever its model holds [design, #8227].
///
/// The swing is taken from the crossing's own frame at pose time
/// (`crossing.link.near`, already correct in the current place): spawn knows
/// the placement but has no front point to build a frame from, and needs
/// none. It is outward, toward the player (`+n`, [`leaf_outward`]): the far
/// room is not drawn yet, so an inward crack would show black through the
/// gap and clip the frame [design, #8227; the owner, 2026-12-15]. Which
/// frame edge is the hinge is a guess (the `+u()` edge; see
/// [`leaf_hinge_free`]). Cosmetic only: the holder transform moves while a
/// crossing takes the door and is put back after, its collision and the
/// simulation are untouched, and it is never in `nvf_play::doors::Doors`. A
/// load door already drawn static when the player picks FadeAjar keeps the
/// static mesh until its cell streams in again (the flag is read at spawn).
#[derive(Component)]
pub struct AjarLeaf {
    pub form_id: u32,
    /// The root's transform as spawned, restored whenever no crossing of
    /// this door is under way.
    rest: Transform,
    /// The signed angle last applied (`None`: not posed yet).
    shown: Option<f32>,
    /// This crossing's log line has gone out.
    announced: bool,
    /// The model's handle ([`nvf_assets::model::PreparedModel::handle`]), in the
    /// root's own space: the hinge is the frame edge away from it.
    handle: Option<Vec3>,
}

impl AjarLeaf {
    pub fn new(form_id: u32, rest: Transform, handle: Option<Vec3>) -> AjarLeaf {
        AjarLeaf { form_id, rest, shown: None, announced: false, handle }
    }
}

/// Know newly drawn doors in [`Doors`] (as the simulation has them, else as placed).
pub fn register(rigs: Query<&DoorRig, Added<DoorRig>>, mut doors: ResMut<Doors>, sim: Option<Res<SimState>>) {
    for rig in &rigs {
        if let Some(t) = rig.timing() {
            doors.register(rig.form_id, initial_open(sim.as_deref(), rig.form_id, rig.open_by_default), t);
        }
    }
}

/// Test aid `--open-doors`: open each door once, when it is first drawn.
pub fn open_all(rigs: Query<&DoorRig, Added<DoorRig>>, mut doors: ResMut<Doors>) {
    for rig in &rigs {
        doors.set_open(rig.form_id, true);
    }
}

/// The stored (closed) pose in `transforms`: the locals of the nodes the door sequences
/// move, as a closed [`DoorRig`]'s rest (the end of "Close" is the stored pose for 606
/// of 610 keyframed door bodies [observed, docs/spec-notes/doors.md §1]).
fn pose_closed(model: &PreparedModel, nodes: &HashMap<String, Entity>, clips: &DoorClips, transforms: &mut Query<&mut Transform>) {
    let stored = model.rig.as_ref().map(|r| r.nodes.as_slice()).unwrap_or_default();
    for (name, &e) in nodes {
        let moved = [&clips.open, &clips.close].iter().any(|c| c.tracks.iter().any(|(n, _)| n == name));
        let Some(node) = stored.iter().find(|n| n.name.as_deref() == Some(name.as_str())).filter(|_| moved) else { continue };
        if let Ok(mut t) = transforms.get_mut(e) {
            *t = node.local;
        }
    }
}

/// `clip` posed `secs` after its start on the door's nodes.
fn pose_clip(source: &str, clip: &Clip, nodes: &HashMap<String, Entity>, secs: f32, transforms: &mut Query<&mut Transform>) {
    let mut p = Playing::new(source, clip, |n| nodes.get(n).copied());
    p.time = clip.start + secs;
    p.step(0.0, true, transforms);
}

/// Pose each drawn door whose state changed since it was last shown.
pub fn pose(doors: Res<Doors>, mut rigs: Query<&mut DoorRig>, mut transforms: Query<&mut Transform>) {
    for mut rig in &mut rigs {
        let Some(want) = doors.get(rig.form_id).map(|d| d.motion.pose()) else { continue };
        if rig.shown == Some(want) {
            continue;
        }
        let Some(clips) = rig.model.rig.as_ref().and_then(|r| r.door.as_ref()) else { continue };
        if doors.get(rig.form_id).is_some_and(|d| d.motion.closed()) {
            pose_closed(&rig.model, &rig.nodes, clips, &mut transforms);
        } else {
            let clip = if want.0 { &clips.open } else { &clips.close };
            pose_clip(&rig.source, clip, &rig.nodes, want.1, &mut transforms);
        }
        rig.shown = Some(want);
    }
}

/// Swing the load door a crossing takes a little open, outward toward the
/// player [design, #8227; the owner, 2026-12-15]: its holder turns about the
/// vertical through its frame's hinge edge ([`leaf_hinge_free`]) by its
/// signed [`leaf_angle`] ([`leaf_sign`]), the frame taken from the crossing
/// itself (`link.near`, already correct in the place left; spawn has no
/// front point to build one from, and needs none -- [`AjarLeaf`]). Outward
/// because the far room is not drawn yet: an inward crack shows black
/// through the gap and clips the frame. Before and after, and for every
/// other load door, the holder is at its rest transform exactly. The door's
/// open state, bodies and the simulation are untouched (an [`AjarLeaf`] is
/// in no `Doors`). Once a crossing, as the door first moves, the
/// `seamless: door ... opens a little` line; no `DoorSound` -- the
/// activation already played the DOOR record's open sound
/// (`nvf_play::world_sounds::objects` on `Activated`).
/// The hinge comes from the crossing's frame in world (Bevy) space, while the leaf's
/// `Transform` is relative to its parent (a cell placed away from the origin): the
/// hinge is taken into the parent's space first, or the turn becomes a slide
/// [owner playtest 2026-12-15: the door slid aside like a sliding door].
pub fn ajar_leaf_pose(staged: Option<Res<Staged>>, time: Res<Time<Real>>, mut leaves: Query<(&mut AjarLeaf, &mut Transform, Option<&ChildOf>)>, parents: Query<&GlobalTransform>) {
    let now = time.elapsed_secs();
    let staged = staged.as_deref();
    let ajar = staged.and_then(|s| s.ajar(now));
    let frame = match (ajar, staged.and_then(|s| s.crossing.as_ref())) {
        (Some(a), Some(c)) if c.link.door == a.door => Some(c.link.near),
        _ => None,
    };
    for (mut leaf, mut transform, parent) in &mut leaves {
        let here = ajar.filter(|a| a.door == leaf.form_id);
        if here.is_none() {
            leaf.announced = false;
        }
        if here.is_some_and(|a| a.progress > 0.0) && !leaf.announced {
            leaf.announced = true;
            info!("seamless: door 0x{:08X} opens a little", leaf.form_id);
        }
        let want_swing = match (here, frame, parent.and_then(|p| parents.get(p.parent()).ok())) {
            (Some(a), Some(f), parent_global) => {
                let world = |p: Vec3| parent_global.map_or(p, |g| g.affine().transform_point3(p));
                let (hinge, free) = match leaf.handle {
                    // The handle's edge is the free one [owner 2026-12-15: the
                    // schoolhouse's outer door, its origin at the leaf's middle].
                    Some(h) => {
                        let (near_handle, away) = leaf_hinge_free_at(&f, world(leaf.rest.transform_point(h)));
                        (away, near_handle)
                    }
                    None => leaf_hinge_free_at(&f, world(leaf.rest.translation)),
                };
                Some((hinge, leaf_sign_for(&f, hinge, free) * leaf_angle(a.progress)))
            }
            _ => None,
        };
        let want = want_swing.map_or(0.0, |s| s.1);
        if leaf.shown == Some(want) {
            continue;
        }
        let to_parent = parent.and_then(|p| parents.get(p.parent()).ok()).map_or(bevy::math::Affine3A::IDENTITY, |g| g.affine().inverse());
        *transform = match want_swing {
            Some((hinge, angle)) if angle != 0.0 => leaf_transform_in(leaf.rest, to_parent, hinge, angle),
            _ => leaf.rest,
        };
        leaf.shown = Some(want);
    }
}

/// [`leaf_transform`] with the world-space hinge and vertical axis taken into the
/// parent's space by `to_parent` (the inverse of the parent's global affine).
fn leaf_transform_in(rest: Transform, to_parent: bevy::math::Affine3A, hinge_world: Vec3, angle: f32) -> Transform {
    if angle == 0.0 {
        return rest;
    }
    let hinge = to_parent.transform_point3(hinge_world);
    let axis = to_parent.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
    let r = Quat::from_axis_angle(axis, angle);
    Transform { translation: hinge + r * (rest.translation - hinge), rotation: r * rest.rotation, scale: rest.scale }
}

#[cfg(test)]
mod parent_space_tests {
    use super::*;
    use bevy::math::Affine3A;

    /// A door under a cell placed far from the origin turns about its hinge, not
    /// slides: the hinge stays put in world space and the leaf moves only by the
    /// swing (owner playtest 2026-12-15: it slid aside).
    #[test]
    fn a_door_in_an_offset_cell_turns_about_its_world_hinge() {
        let parent = Affine3A::from_translation(Vec3::new(-67_000.0, 3_000.0, 8_000.0));
        let hinge_world = Vec3::new(-66_950.0, 3_050.0, 8_010.0);
        let hinge_local = parent.inverse().transform_point3(hinge_world);
        let rest = Transform::from_translation(hinge_local + Vec3::new(-64.0, 0.0, 0.0));
        let got = leaf_transform_in(rest, parent.inverse(), hinge_world, 0.07);
        let world_before = parent.transform_point3(rest.translation);
        let world_after = parent.transform_point3(got.translation);
        let moved = (world_after - world_before).length();
        assert!(moved < 64.0 * 0.07 * 1.01 && moved > 64.0 * 0.07 * 0.99, "moved {moved} units: a turn of 0.07 rad at 64 units, not a slide");
        assert!((parent.transform_point3(hinge_local) - hinge_world).length() < 1e-2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::seamless::DoorTransition;

    fn leaf_frame(n: [f32; 2]) -> DoorFrame {
        DoorFrame { origin: [100.0, 200.0, 10.0], n, half_width: 40.0, height: 90.0 }
    }

    #[test]
    fn leaf_angle_is_leaf_angle_of_the_progress_clamped() {
        assert_eq!(leaf_angle(0.0), 0.0);
        assert_eq!(leaf_angle(0.5), LEAF_ANGLE * 0.5);
        assert_eq!(leaf_angle(1.0), LEAF_ANGLE);
        assert_eq!(leaf_angle(3.0), LEAF_ANGLE);
        assert_eq!(leaf_angle(-1.0), 0.0);
        assert_eq!(leaf_angle(f32::NAN), 0.0);
    }

    #[test]
    fn leaf_swing_moves_the_free_edge_outward_toward_the_player() {
        for n in [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]] {
            let frame = leaf_frame(n);
            let (hinge, free) = leaf_hinge_free(&frame);
            let angle = leaf_sign(&frame) * leaf_angle(1.0);
            assert_eq!(angle.abs(), LEAF_ANGLE, "{n:?}");
            // The hinge edge itself does not move.
            let at_hinge = leaf_transform(Transform::from_translation(hinge), hinge, angle);
            assert_eq!(at_hinge.translation, hinge, "{n:?}");
            // The free edge moves outward, toward the player (+n), by the
            // chord's outward component: 2*half_width*sin(|angle|).
            let moved = leaf_transform(Transform::from_translation(free), hinge, angle);
            let along = (moved.translation - free).dot(leaf_outward(&frame).normalize());
            let want = 2.0 * frame.half_width * angle.abs().sin();
            assert!(along > 0.0, "{n:?}: free edge moves {along} outward");
            assert!((along - want).abs() < 1e-3, "{n:?}: {along} vs {want}");
        }
    }

    #[test]
    fn leaf_angle_displaces_a_128_wide_doors_free_edge_about_nine_units() {
        // Owner 2026-12-15: the crack is small -- 2*64*sin(LEAF_ANGLE) is
        // about nine game units at full progress for a 128-wide door.
        let frame = DoorFrame { origin: [100.0, 200.0, 10.0], n: [1.0, 0.0], half_width: 64.0, height: 90.0 };
        let (hinge, free) = leaf_hinge_free(&frame);
        let angle = leaf_sign(&frame) * leaf_angle(1.0);
        assert_eq!(angle.abs(), LEAF_ANGLE);
        let moved = leaf_transform(Transform::from_translation(free), hinge, angle);
        let along = (moved.translation - free).dot(leaf_outward(&frame).normalize());
        let want = 2.0 * 64.0 * LEAF_ANGLE.sin();
        assert!((along - want).abs() < 1e-3, "{along} vs {want}");
        assert!((along - 9.0).abs() < 0.1, "{along} is about nine units");
    }

    #[test]
    fn leaf_transform_at_rest_is_the_rest_transform() {
        let rest = Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation: Quat::from_rotation_y(0.7), scale: Vec3::new(1.0, 2.0, 1.0) };
        let hinge = Vec3::new(9.0, 0.0, 9.0);
        let got = leaf_transform(rest, hinge, 0.0);
        assert_eq!(got.translation, rest.translation);
        assert_eq!(got.rotation, rest.rotation);
        assert_eq!(got.scale, rest.scale);
        let swung = leaf_transform(rest, hinge, LEAF_ANGLE);
        assert_eq!(swung.scale, rest.scale);
        let want = Quat::from_rotation_y(LEAF_ANGLE) * rest.rotation;
        assert!(swung.rotation.dot(want).abs() > 1.0 - 1e-6);
    }

    #[test]
    fn ajar_drawn_needs_the_row_on_and_fade_ajar() {
        let settings = |on: bool, transition: DoorTransition| SeamlessSettings { on, transition };
        assert!(!ajar_drawn(None));
        assert!(!ajar_drawn(Some(&settings(false, DoorTransition::FadeAjar))));
        assert!(!ajar_drawn(Some(&settings(true, DoorTransition::Cut))));
        assert!(!ajar_drawn(Some(&settings(true, DoorTransition::Fade))));
        assert!(ajar_drawn(Some(&settings(true, DoorTransition::FadeAjar))));
    }

}

#[cfg(test)]
mod hinge_pick_tests {
    use super::*;

    /// The edge nearer the door's model origin is the hinge, whichever side that is,
    /// and the free edge still swings outward [owner 2026-12-15: handle-on-the-right
    /// doors opened from the handle side].
    #[test]
    fn the_edge_nearest_the_model_origin_is_the_hinge_and_the_free_edge_goes_outward() {
        let frame = DoorFrame { origin: [100.0, 200.0, 10.0], n: [0.0, 1.0], half_width: 40.0, height: 90.0 };
        let (a, b) = leaf_hinge_free(&frame);
        for (origin, want_hinge) in [(a, a), (b, b)] {
            let (hinge, free) = leaf_hinge_free_at(&frame, origin + Vec3::new(1.0, 0.0, 0.0));
            assert_eq!(hinge, want_hinge);
            let angle = leaf_sign_for(&frame, hinge, free) * 0.1;
            let t = leaf_transform(Transform::from_translation(free), hinge, angle);
            assert!((t.translation - free).dot(leaf_outward(&frame)) > 0.0, "the free edge moves outward");
        }
    }
}
