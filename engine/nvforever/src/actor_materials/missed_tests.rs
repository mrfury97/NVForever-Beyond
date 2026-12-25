//! #7559 (PERF-0280): a shape name the actor does not have is not searched for again until
//! something comes into its hierarchy, and what comes is driven on the frame it comes.

use std::sync::Arc;

use bevy::ecs::schedule::SingleThreadedExecutor;
use bevy::prelude::*;
use fnv_nif::anim::{Channel, ValueTrack};
use nvf_assets::actor::ShapeName;
use nvf_assets::anim_play::{BlendPlayer, BoundClip, Clip, Layer, MaterialTarget, MaterialTrack};
use nvf_assets::material_anim::{Look, StoredLook};
use nvf_assets::NifMaterial;

use super::{pose, pose_player, watch_parts, ActorMaterials, PartArrivals, PlayerRigMaterials};
use crate::anim_probe::{take_here, K};

/// Frames an actor gets to settle; with the ones after them well below `RESCAN_FRAMES`, so
/// the look now and then is never what finds a part here.
const SETTLE: usize = 4;

struct Rig {
    app: App,
    actor: Entity,
    /// A chain of nodes below the actor; the last is the hand.
    bones: Vec<Entity>,
    shared: Handle<NifMaterial>,
}

fn clip(shapes: &[&str]) -> Arc<Clip> {
    let track = |shape: &&str| MaterialTrack {
        shape: (*shape).into(),
        target: MaterialTarget::SelfIllum,
        values: Arc::new(ValueTrack::Point3(Channel::Static(Some([0.5; 3])))),
        cycle: None,
        priority: 0,
    };
    Arc::new(Clip::from_controllers(shapes.iter().map(track).collect(), Vec::new(), Vec::new()))
}

fn skeleton(world: &mut World, actor: Entity) -> Vec<Entity> {
    let mut bones = vec![actor];
    for _ in 0..5 {
        let parent = *bones.last().unwrap();
        bones.push(world.spawn(ChildOf(parent)).id());
    }
    bones
}

impl Rig {
    /// An actor whose clip names `Lamp`, which it does not have, settled.
    fn new() -> Self {
        let mut app = App::new();
        app.init_resource::<Assets<NifMaterial>>().add_systems(Update, pose);
        // On this thread, whose counts are the test's own.
        app.edit_schedule(Update, |s| {
            s.set_executor(SingleThreadedExecutor::new());
        });
        watch_parts(&mut app);
        let shared = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(NifMaterial::default());
        let actor = app.world_mut().spawn(BlendPlayer::new(Vec::new(), Arc::new(Vec::new()))).id();
        let bones = skeleton(app.world_mut(), actor);
        let mut rig = Rig { app, actor, bones, shared };
        rig.play(rig.actor, &["Lamp"]);
        rig.settle();
        rig
    }

    fn play(&mut self, actor: Entity, shapes: &[&str]) {
        self.app.world_mut().get_mut::<BlendPlayer>(actor).unwrap().layers[0] =
            Some(Layer { clip: Arc::new(BoundClip::bind(clip(shapes), |_| None)), phase: 0.0, weight: 1.0 });
    }

    /// Run a frame: the nodes its searches visited.
    fn frame(&mut self) -> u64 {
        take_here();
        self.app.update();
        take_here()[K::MatVisited as usize]
    }

    /// Run the frames that may search, then see that they are over.
    fn settle(&mut self) {
        for _ in 0..SETTLE {
            self.frame();
        }
        assert_eq!(self.frame(), 0, "nothing came: nothing is searched");
    }

    fn drawn(&self, name: &str) -> impl Bundle {
        (ShapeName(name.into()), self.look())
    }

    fn look(&self) -> impl Bundle {
        (MeshMaterial3d(self.shared.clone()), StoredLook(Look::stored([0.0; 3], 1.0, 1.0)))
    }

    fn driven(&self, shape: Entity) -> bool {
        let worn = &self.app.world().get::<MeshMaterial3d<NifMaterial>>(shape).unwrap().0;
        let m = self.app.world().resource::<Assets<NifMaterial>>().get(worn).unwrap();
        *worn != self.shared && m.base.emissive == LinearRgba::rgb(0.5, 0.5, 0.5)
    }

    fn hand(&self) -> Entity {
        *self.bones.last().unwrap()
    }
}

#[test]
fn idle_frames_visit_no_nodes_for_a_shape_the_actor_lacks() {
    let mut rig = Rig::new();
    let visited: u64 = (0..40).map(|_| rig.frame()).sum();
    assert_eq!(visited, 0);
}

#[test]
fn every_name_is_still_looked_for_now_and_then() {
    let mut rig = Rig::new();
    let visited: Vec<u64> = (0..super::RESCAN_FRAMES).map(|_| rig.frame()).filter(|&n| n > 0).collect();
    assert_eq!(visited, [rig.bones.len() as u64], "one look at the actor and its bones");
}

#[test]
fn a_weapon_drawn_is_driven_on_that_frame() {
    let mut rig = Rig::new();
    let (weapon, hand) = (rig.drawn("lamp"), rig.hand());
    // Top down, as `weapons.rs` draws one: its node in the hand, then its shapes.
    let node = rig.app.world_mut().spawn(ChildOf(hand)).id();
    let shape = rig.app.world_mut().spawn((weapon, ChildOf(node))).id();
    assert!(rig.frame() > 0);
    assert!(rig.driven(shape));
    assert_eq!(rig.frame(), 0);
}

#[test]
fn armour_put_on_is_driven_on_that_frame() {
    let mut rig = Rig::new();
    let (armour, actor) = (rig.drawn("lamp"), rig.actor);
    let shape = rig.app.world_mut().spawn(armour).id();
    rig.app.world_mut().entity_mut(actor).add_child(shape);
    rig.frame();
    assert!(rig.driven(shape));
}

#[test]
fn a_part_built_earlier_and_attached_late_is_driven_on_that_frame() {
    let mut rig = Rig::new();
    let (part, hand) = (rig.drawn("lamp"), rig.hand());
    let top = rig.app.world_mut().spawn_empty().id();
    let middle = rig.app.world_mut().spawn(ChildOf(top)).id();
    let shape = rig.app.world_mut().spawn((part, ChildOf(middle))).id();
    assert_eq!(rig.frame(), 0, "not the actor's yet");
    assert!(!rig.driven(shape));
    // Only the top of it is touched: nothing on the shape or its parent changes.
    rig.app.world_mut().entity_mut(top).insert(ChildOf(hand));
    rig.frame();
    assert!(rig.driven(shape));
}

#[test]
fn a_part_moved_from_another_actor_is_driven_on_that_frame() {
    let mut rig = Rig::new();
    let (part, hand) = (rig.drawn("lamp"), rig.hand());
    let other = rig.app.world_mut().spawn_empty().id();
    let node = rig.app.world_mut().spawn(ChildOf(other)).id();
    let shape = rig.app.world_mut().spawn((part, ChildOf(node))).id();
    rig.frame();
    rig.app.world_mut().entity_mut(hand).replace_children(&[node]);
    rig.frame();
    assert!(rig.driven(shape));
}

#[test]
fn parts_attached_in_one_batch_are_driven_whatever_their_order() {
    let mut rig = Rig::new();
    let (part, hand) = (rig.drawn("lamp"), rig.hand());
    let shape = rig.app.world_mut().spawn(part).id();
    let node = rig.app.world_mut().spawn_empty().id();
    // Bevy lists the children only after the whole batch.
    rig.app.world_mut().insert_batch([(shape, ChildOf(node)), (node, ChildOf(hand))]);
    rig.frame();
    assert!(rig.driven(shape));
}

#[test]
fn a_model_that_finishes_loading_later_is_driven_on_that_frame() {
    let mut rig = Rig::new();
    let hand = rig.hand();
    let shape = rig.app.world_mut().spawn(ChildOf(hand)).id();
    rig.settle();
    // Its name comes first, its material some frames later.
    rig.app.world_mut().entity_mut(shape).insert(ShapeName("lamp".into()));
    for _ in 0..SETTLE {
        assert!(rig.frame() > 0, "found, but nothing to drive yet");
    }
    let look = rig.look();
    rig.app.world_mut().entity_mut(shape).insert(look);
    rig.frame();
    assert!(rig.driven(shape));
    rig.settle();
}

#[test]
fn a_part_taken_away_and_one_put_in_its_place() {
    let mut rig = Rig::new();
    let (first, second, hand) = (rig.drawn("lamp"), rig.drawn("lamp"), rig.hand());
    let shape = rig.app.world_mut().spawn((first, ChildOf(hand))).id();
    rig.frame();
    assert!(rig.driven(shape));
    rig.app.world_mut().despawn(shape);
    rig.settle();
    assert_eq!(rig.app.world().get::<ActorMaterials>(rig.actor).unwrap().shapes().count(), 0);
    let shape = rig.app.world_mut().spawn((second, ChildOf(hand))).id();
    rig.frame();
    assert!(rig.driven(shape));
}

#[test]
fn a_rebuilt_rig_is_driven_on_that_frame() {
    // New nodes under the same root.
    let mut rig = Rig::new();
    let (part, actor) = (rig.drawn("lamp"), rig.actor);
    rig.app.world_mut().entity_mut(actor).despawn_related::<Children>();
    rig.bones = skeleton(rig.app.world_mut(), actor);
    let hand = rig.hand();
    let shape = rig.app.world_mut().spawn((part, ChildOf(hand))).id();
    rig.frame();
    assert!(rig.driven(shape));

    // A new root, the old one gone.
    let mut rig = Rig::new();
    let (part, old) = (rig.drawn("lamp"), rig.actor);
    rig.app.world_mut().despawn(old);
    let actor = rig.app.world_mut().spawn(BlendPlayer::new(Vec::new(), Arc::new(Vec::new()))).id();
    rig.play(actor, &["Lamp"]);
    rig.bones = skeleton(rig.app.world_mut(), actor);
    let hand = rig.hand();
    let shape = rig.app.world_mut().spawn((part, ChildOf(hand))).id();
    rig.frame();
    assert!(rig.driven(shape));
}

#[test]
fn a_part_that_comes_right_after_the_first_miss_is_driven_on_that_frame() {
    // Frame by frame through the time the actor starts to be watched.
    for wait in 0..SETTLE {
        let mut rig = Rig::new();
        let (part, old) = (rig.drawn("lamp"), rig.actor);
        rig.app.world_mut().despawn(old);
        let actor = rig.app.world_mut().spawn(BlendPlayer::new(Vec::new(), Arc::new(Vec::new()))).id();
        rig.play(actor, &["Lamp"]);
        for _ in 0..wait {
            rig.frame();
        }
        let shape = rig.app.world_mut().spawn((part, ChildOf(actor))).id();
        rig.frame();
        assert!(rig.driven(shape), "after {wait} frames");
    }
}

#[test]
fn a_name_a_new_clip_brings_is_looked_for_at_once() {
    let mut rig = Rig::new();
    let (part, hand) = (rig.drawn("screen"), rig.hand());
    let shape = rig.app.world_mut().spawn((part, ChildOf(hand))).id();
    rig.settle();
    assert!(!rig.driven(shape));
    let actor = rig.actor;
    rig.play(actor, &["Lamp", "SCREEN"]);
    assert_eq!(rig.frame(), rig.bones.len() as u64 + 1, "the new name only");
    assert!(rig.driven(shape));
}

#[test]
fn what_comes_to_one_actor_makes_no_other_look_again() {
    let mut rig = Rig::new();
    let other = rig.app.world_mut().spawn_empty().id();
    rig.app.world_mut().spawn((ShapeName("lamp".into()), ChildOf(other)));
    assert_eq!(rig.frame(), 0);
}

#[test]
fn the_players_rig_remembers_and_looks_again_too() {
    let mut app = App::new();
    app.init_resource::<Assets<NifMaterial>>().init_resource::<PlayerRigMaterials>().add_systems(Update, pose_player);
    app.edit_schedule(Update, |s| {
        s.set_executor(SingleThreadedExecutor::new());
    });
    watch_parts(&mut app);
    let shared = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(NifMaterial::default());
    let root = app.world_mut().spawn_empty().id();
    let bones = skeleton(app.world_mut(), root);
    let actor = crate::limbs::ActorRig {
        reference: 0,
        base: 0,
        body: 0,
        skeleton: String::new(),
        skel: Arc::new(nvf_assets::actor::PreparedSkeleton::default()),
        nodes: bones.clone(),
        base_scale: 1.0,
    };
    let mut body = crate::player_body::PlayerBody::synthetic_script_models((root, actor), None);
    body.set_weapon_materials(false, Some((clip(&["Lamp"]), 0.0)));
    app.insert_resource(body);
    for _ in 0..SETTLE {
        app.update();
    }
    assert!(app.world().get::<PartArrivals>(root).is_some());
    take_here();
    app.update();
    let idle = take_here();
    assert_eq!((idle[K::MatPoses as usize], idle[K::MatVisited as usize]), (1, 0));

    let look = StoredLook(Look::stored([0.0; 3], 1.0, 1.0));
    let shape = app.world_mut().spawn((ShapeName("lamp".into()), MeshMaterial3d(shared.clone()), look, ChildOf(bones[5]))).id();
    app.update();
    assert_ne!(app.world().get::<MeshMaterial3d<NifMaterial>>(shape).unwrap().0, shared);
}
