//! Clips that drive the materials of actors' parts: the Securitron's Idle (`mtidle.kf`)
//! flickers its screen's glow, scales and rolls the face now and then and scrolls the
//! white noise over it; `Talking` and the screen-change idle flash the screen
//! (docs/spec-notes/effects-animation-audit.md §2). The tracks name the parts' shapes
//! (`Screen01:0`, `ScreenStatic:0`), which carry their name (`ShapeName`) and stored look
//! (`StoredLook`), as do the shapes of the weapon it holds (`weapons.rs`: the glowing
//! bulbs of energy weapons in `1hpattack3.kf`).
//!
//! Each frame the values come from the playing layers of the actor's `BlendPlayer`, the
//! strongest layer per member (`nvf_assets::material_anim::actor_material_values`); a
//! member no layer drives any more goes back to what the model stores [hypothesis: the
//! game may leave it where the clip left it; the idle's values sit at the stored ones
//! most of the time]. Only the members a track drives are written, so a texture swap
//! (`SetSecuritronExpression`, `texture_swap.rs`), SetActorAlpha or a fade keep theirs.
//!
//! A shape gets its own copy of the material it wears when first driven; when another
//! system gives it a new one (a swapped texture), that is copied in turn. A shape drawn
//! see-through for a fade (`Fading`) already wears a private copy, written in place.
//! [design, #2557; nif_material::plain_material] Shared actor-alpha copies are cloned
//! privately before animation writes. Actor stealth fields are derived over the plain
//! material; animation writes and resets never target the cloak. Cached values are
//! reapplied when the plain handle changes.
//!
//! A clip often names shapes its actor does not have (#7559, PERF-0280). Such a miss is
//! remembered and the actor's hierarchy walked again only once something came into it
//! ([`PartArrivals`]). [design] A shape becomes findable below a root in two ways only: it
//! gets its name, or it or a node above it is attached. Both are an insert of an immutable
//! component (`ShapeName`, Bevy's `ChildOf`), so [`part_arrived`] observes every one. It
//! walks up from the entity at the insert: at the last insert that completes the path from
//! root to shape, the rest of the path is there, so that walk reaches the root. Parts that
//! leave, or change otherwise, cannot turn a miss into a find.

use bevy::camera::primitives::{Frustum, Sphere};
use bevy::prelude::*;
use nvf_assets::actor::ShapeName;
use nvf_assets::anim_play::BlendPlayer;
use bevy::ecs::system::SystemParam;
use bevy::image::CompressedImageFormatSupport;
use nvf_assets::anim_play::MaterialTarget;
use nvf_assets::material_anim::{actor_material_values, animator_material_values, pose_actor_material, Driven, Look, StoredLook};
use std::collections::HashMap;
use nvf_assets::{GameData, NifMaterial, TextureCache};
use nvf_play::fade::Fading;
use nvf_play::RefVisual;

/// Frames between looks for named shapes that appeared on an actor since.
const RESCAN_FRAMES: u32 = 60;

/// On an actor whose clips drive materials of its shapes.
#[derive(Component, Default)]
pub struct ActorMaterials {
    slots: Vec<Slot>,
    /// Shape names the clips have named so far.
    searched: Vec<Searched>,
}

struct Searched {
    /// Lower case, as `ShapeName`.
    shape: String,
    /// The rig's [`PartArrivals`] when the last look found no such shape: no need to look
    /// again while it stands there.
    missed_at: Option<u32>,
}

/// On the root of a rig that lacks a shape its clips name: how many times something was
/// attached or named below it (or it itself) since this was put on.
#[derive(Component, Default)]
pub struct PartArrivals(u32);

/// A shape got its name, or an entity its parent: every rig above it that remembers misses
/// looks again (the module's rules). It counts on the rig, so nothing is lost while the
/// posing systems do not run (photo mode).
fn part_arrived(ev: On<Insert<(ShapeName, ChildOf)>>, parents: Query<&ChildOf>, mut rigs: Query<&mut PartArrivals>) {
    if rigs.is_empty() {
        return;
    }
    let mut at = ev.event().entity;
    loop {
        if let Ok(mut n) = rigs.get_mut(at) {
            n.0 = n.0.wrapping_add(1);
        }
        let Ok(parent) = parents.get(at) else { return };
        at = parent.parent();
    }
}

/// Watch for parts that come to a rig. The posing systems need it: without it a missed
/// shape is only looked for every [`RESCAN_FRAMES`].
fn watch_parts(app: &mut App) {
    app.add_observer(part_arrived);
}

/// The posing systems and what they need.
pub fn plugin(app: &mut App) {
    watch_parts(app);
    app.init_resource::<PlayerRigMaterials>()
        // Clips that drive actors' part materials (the Securitron screens), once posed.
        .add_systems(Update, pose.after(crate::locomotion::drive).run_if(nvf_play::photo_mode::view_live))
        .add_systems(Update, pose_own.run_if(nvf_play::photo_mode::view_live))
        .add_systems(Update, pose_player.after(nvf_play::player::BodySet));
}

impl ActorMaterials {
    /// The shapes the clips drive and the copy of its own each was given, if any (the
    /// profile aid's `profile change sources:` line). Posing writes the material a shape
    /// wears: its own copy, or, while it fades or is drawn faded, the see-through copy it
    /// wears then (`Posing::pose`), so the profile reads each shape's worn material too.
    pub fn shapes(&self) -> impl Iterator<Item = (Entity, Option<AssetId<NifMaterial>>)> + '_ {
        self.slots.iter().map(|s| (s.entity, s.mine.as_ref().map(Handle::id)))
    }

    /// One driven shape, nothing written yet (tests).
    #[cfg(test)]
    pub(crate) fn with_shape(entity: Entity) -> Self {
        ActorMaterials { slots: vec![Slot { shape: String::new(), entity, mine: None, last: None, posed_on: None }], searched: Vec::new() }
    }
}

/// The driven materials of the player's rigs (the body, the first-person arms with the
/// weapon in hand), by rig root: `pose_player`'s, kept as a resource so the profile aid
/// can see them.
#[derive(Resource, Default)]
pub struct PlayerRigMaterials(pub(crate) HashMap<Entity, ActorMaterials>);

struct Slot {
    /// Lower case, as `ShapeName`.
    shape: String,
    entity: Entity,
    /// The copy of the material this shape wears that is written.
    mine: Option<Handle<NifMaterial>>,
    /// What was written last, and which members.
    last: Option<(Look, Driven)>,
    /// [design, #2557] Cached values apply only to this plain material.
    posed_on: Option<AssetId<NifMaterial>>,
}

/// Find the drawn shapes named `name` (lower case) below `root`.
fn find(root: Entity, name: &str, children: &Query<&Children>, names: &Query<&ShapeName>, out: &mut Vec<Entity>) {
    let mut stack = vec![root];
    let mut visited = 0u64;
    let before = out.len();
    while let Some(e) = stack.pop() {
        visited += 1;
        if names.get(e).is_ok_and(|n| n.0 == name) {
            out.push(e);
        }
        if let Ok(c) = children.get(e) {
            stack.extend(c.iter());
        }
    }
    use crate::anim_probe::{add, K};
    add(K::MatSearches, 1);
    add(K::MatVisited, visited);
    add(K::MatMisses, (out.len() == before) as u64);
}

/// A driven shape: what it wears, what its model stores, and whether it is drawn
/// see-through (wearing a copy of its own already).
type DrivenShape = (&'static MeshMaterial3d<NifMaterial>, &'static StoredLook, Has<Fading>, Option<&'static nvf_assets::nif_material::MaterialOverride>);

#[derive(SystemParam)]
struct GlowTextures<'w> {
    // GameData is installed when the game archives are mounted.
    data: Option<Res<'w, GameData>>,
    cache: Option<ResMut<'w, TextureCache>>,
    images: Option<ResMut<'w, Assets<Image>>>,
    formats: Option<Res<'w, CompressedImageFormatSupport>>,
}

impl GlowTextures<'_> {
    fn load(&mut self, path: &str) -> Option<Handle<Image>> {
        self.cache.as_deref_mut()?.get(path, true, self.data.as_deref()?,
            self.images.as_deref_mut()?, self.formats.as_deref())
    }
}

/// What posing the driven materials of an actor needs.
#[derive(SystemParam)]
pub struct Posing<'w, 's> {
    commands: Commands<'w, 's>,
    children: Query<'w, 's, &'static Children>,
    names: Query<'w, 's, &'static ShapeName>,
    shapes: Query<'w, 's, DrivenShape>,
    materials: ResMut<'w, Assets<NifMaterial>>,
    glow: GlowTextures<'w>,
    refs: Query<'w, 's, &'static RefVisual>,
    arrivals: Query<'w, 's, &'static PartArrivals>,
    found: Local<'s, Vec<Entity>>,
    frame: Local<'s, u32>,
}

impl Posing<'_, '_> {
    /// Write `values` (from [`actor_material_values`]) into the shapes below `actor`
    /// that `am` tracks, finding newly named ones (names not found yet once something
    /// came to the actor since, now and then all: a weapon drawn or put on since).
    fn pose(&mut self, actor: Entity, am: &mut ActorMaterials, values: &[(&str, MaterialTarget, [f32; 3], f32)], look_again: bool) {
        {
            use crate::anim_probe::{add, K};
            add(K::MatPoses, 1);
            add(K::MatLookAgain, look_again as u64);
            add(K::MatNames, values.len() as u64);
            add(K::MatNameBytes, values.iter().map(|(s, ..)| s.len() as u64).sum());
        }
        for (shape, ..) in values {
            if !am.searched.iter().any(|s| s.shape.eq_ignore_ascii_case(shape)) {
                am.searched.push(Searched { shape: shape.to_ascii_lowercase(), missed_at: None });
            }
        }
        // None until the rig is watched: nothing is remembered before that.
        let arrivals = self.arrivals.get(actor).ok().map(|a| a.0);
        let mut missed = false;
        for Searched { shape, missed_at } in &mut am.searched {
            let known = am.slots.iter().any(|s| &s.shape == shape) || (arrivals.is_some() && *missed_at == arrivals);
            if known && !look_again {
                continue;
            }
            self.found.clear();
            find(actor, shape, &self.children, &self.names, &mut self.found);
            *missed_at = arrivals.filter(|_| self.found.is_empty());
            missed |= self.found.is_empty();
            for &entity in self.found.iter() {
                if !am.slots.iter().any(|s| s.entity == entity) {
                    am.slots.push(Slot { shape: shape.clone(), entity, mine: None, last: None, posed_on: None });
                    let r = self.refs.get(actor).map_or(0, |r| r.0);
                    info!("actor materials: reference {r:08X} shape {shape} driven by its clips");
                }
            }
        }
        if missed && arrivals.is_none() {
            self.commands.entity(actor).try_insert_if_new(PartArrivals::default());
        }
        let mut gone = false;
        for slot in &mut am.slots {
            let Ok((current, stored, fading, drawing)) = self.shapes.get(slot.entity) else {
                gone = true;
                continue;
            };
            let source = nvf_assets::nif_material::plain_material(&current.0, drawing);
            let mut look = stored.0;
            let mut driven = Driven::default();
            for (_, target, v, _) in values.iter().filter(|(s, ..)| s.eq_ignore_ascii_case(&slot.shape)) {
                look.take(*target, *v);
                driven = driven.or(Driven::of(*target));
            }
            let write = match slot.last {
                None if !driven.any() => continue,
                Some(last) if last == (look, driven) && slot.posed_on == Some(source.id()) => continue,
                Some((_, before)) => driven.or(before),
                None => driven,
            };
            slot.last = driven.any().then_some((look, driven));
            // [design, #2557] Write animation and resets to the plain private source.
            // Installing it also tells the top layer to derive its cloak again.
            let handle = if fading || slot.mine.as_ref() == Some(source) {
                if let Some(mut m) = self.materials.get_mut(source) {
                    pose_actor_material(&mut m, &look, stored.0.mult, write, driven, |path| self.glow.load(path));
                }
                source.clone()
            } else if let Some(mut m) = self.materials.get(source).cloned() {
                pose_actor_material(&mut m, &look, stored.0.mult, write, driven, |path| self.glow.load(path));
                let h = self.materials.add(m);
                slot.mine = Some(h.clone());
                h
            } else {
                continue;
            };
            slot.posed_on = Some(handle.id());
            self.commands.entity(slot.entity).insert(MeshMaterial3d(handle));
        }
        if gone {
            // A part or weapon was taken away.
            let shapes = &self.shapes;
            am.slots.retain(|s| shapes.contains(s.entity));
        }
    }

    /// Count a frame; whether this one looks again for every named shape.
    fn tick(&mut self) -> bool {
        *self.frame = self.frame.wrapping_add(1);
        self.frame.is_multiple_of(RESCAN_FRAMES)
    }
}

/// Pose the driven materials of every animated actor (after its skeleton is posed).
pub fn pose(
    camera: Query<(&GlobalTransform, Option<&Frustum>), crate::fly::WorldCamera>,
    globals: Query<&GlobalTransform>,
    mut actors: Query<(Entity, &BlendPlayer, Option<&mut ActorMaterials>)>,
    mut posing: Posing,
) {
    let cam = camera.single().ok();
    let look_again = posing.tick();
    for (actor, player, am) in &mut actors {
        if am.is_none() && !nvf_assets::material_anim::drives_materials(player) {
            continue;
        }
        if let (Some((cam_gt, frustum)), Ok(gt)) = (cam, globals.get(actor)) {
            let pos = gt.translation();
            if pos.distance_squared(cam_gt.translation()) > 2500.0 * 2500.0 {
                continue;
            }
            if frustum.is_some_and(|f| !f.intersects_sphere(&Sphere { center: (pos + Vec3::new(0.0, 64.0, 0.0)).into(), radius: 140.0 }, false)) {
                continue;
            }
        }
        let mut values = Vec::new();
        actor_material_values(player, &mut values);
        match am {
            Some(mut am) => posing.pose(actor, &mut am, &values, look_again),
            None if values.is_empty() => {}
            None => {
                let mut fresh = ActorMaterials::default();
                posing.pose(actor, &mut fresh, &values, look_again);
                posing.commands.entity(actor).insert(fresh);
            }
        }
    }
}

/// Append values from a held weapon model's own idle/free material tracks (such as
/// `shishkebab.nif`'s looping `NiTextureTransformController`s on `FlameEffectMesh`) for
/// any `(shape, target)` not already driven by a playing actor clip [design].
pub(crate) fn append_weapon_material_values<'a>(
    clip: &'a nvf_assets::anim_play::Clip,
    clock: f32,
    out: &mut Vec<(&'a str, MaterialTarget, [f32; 3], f32)>,
) {
    let clip_t = nvf_assets::anim_play::cycle_time(clip.start + clock, clip.start, clip.stop, clip.cycle_type);
    for tr in &clip.materials {
        let t = tr.cycle.map_or(clip_t, |c| c.time(clock));
        let Some(v) = tr.values.at(t) else { continue };
        if out.iter().any(|(s, target, ..)| *target == tr.target && s.eq_ignore_ascii_case(&tr.shape)) {
            continue;
        }
        out.push((tr.shape.as_str(), tr.target, v, 0.0));
    }
}

/// Play the controllers of their own of worn models (armour, headgear, any part of an
/// actor) on the shapes they drive (`OwnMaterialTracks`, put on by
/// `nvf_assets::actor::spawn_parts`): the Valence Radii-Accentuator's ring scrolls round
/// the head, the Tesla armours' arcs flicker (#6515). They loop on their own cycles from
/// when the shape is drawn, as a placed model's do from load [hypothesis: as for placed
/// objects, docs/spec-notes/nif.md §6 "Controllers outside sequences"]. Each shape is
/// posed as an actor's clips pose theirs (its own copy of its material, fades and
/// stealth fields kept), with the shape as its own root.
pub fn pose_own(time: Res<Time>, mut shapes: Query<(Entity, &mut nvf_assets::actor::OwnMaterialTracks, Option<&mut ActorMaterials>)>, mut posing: Posing) {
    let look_again = posing.tick();
    let dt = time.delta_secs();
    for (shape, mut own, am) in &mut shapes {
        own.clock += dt;
        let own = own.into_inner();
        let mut values = Vec::new();
        own.values(&mut values);
        match am {
            Some(mut am) => posing.pose(shape, &mut am, &values, look_again),
            None if values.is_empty() => {}
            None => {
                let mut fresh = ActorMaterials::default();
                posing.pose(shape, &mut fresh, &values, look_again);
                posing.commands.entity(shape).insert(fresh);
            }
        }
    }
}

/// The same for the player's rigs (the body, and the first-person arms with the weapon
/// in hand), whose clips an `Animator` plays (`player_body.rs`), plus any idle/free
/// material tracks authored on the held weapon model itself.
pub fn pose_player(body: Option<Res<crate::player_body::PlayerBody>>, mut posing: Posing, mut kept: ResMut<PlayerRigMaterials>) {
    let Some(body) = body else { return };
    let kept = &mut kept.0;
    let look_again = posing.tick();
    let rigs = body.material_rigs();
    kept.retain(|e, _| rigs.iter().any(|r| r.root == *e));
    for rig in rigs {
        let mut values = Vec::new();
        animator_material_values(rig.animator, &mut values);
        if let Some((clip, clock)) = rig.weapon_materials {
            append_weapon_material_values(clip, clock, &mut values);
        }
        if values.is_empty() && !kept.contains_key(&rig.root) {
            continue;
        }
        let am = kept.entry(rig.root).or_default();
        posing.pose(rig.root, am, &values, look_again);
    }
}

#[cfg(test)]
#[path = "actor_materials/missed_tests.rs"]
mod missed_tests;

#[cfg(test)]
#[path = "actor_materials/weapon_idle_tests.rs"]
mod weapon_idle_tests;

#[cfg(test)]
#[path = "actor_materials/worn_own_tests.rs"]
mod worn_own_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_nif::anim::{Channel, ValueTrack};
    use nvf_assets::anim_play::{BoundClip, Clip, Layer, MaterialTrack};
    use std::sync::Arc;

    #[test]
    fn actor_emissive_clip_binds_glow_only_on_the_driven_shape() {
        let mut app = App::new();
        app.init_resource::<Assets<NifMaterial>>().add_systems(Update, pose);
        let (_inputs, mut fixture) = crate::decals::bc5_fixture::inputs();
        app.insert_resource(fixture.remove_resource::<GameData>().unwrap())
            .init_resource::<TextureCache>()
            .init_resource::<Assets<Image>>();
        let mut material = NifMaterial::default();
        material.extension.actor_clip_glow_path = Some(Arc::from("textures/old.dds"));
        let shared = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(material);
        let root = app.world_mut().spawn(BlendPlayer::new(Vec::new(), Arc::new(Vec::new()))).id();
        let mut spawn = |name: &str| app.world_mut().spawn((
            MeshMaterial3d(shared.clone()), ShapeName(name.into()),
            StoredLook(Look::stored([0.0; 3], 1.0, 1.0)), ChildOf(root),
        )).id();
        let lamp = spawn("lamp");
        let body = spawn("body");
        let track = MaterialTrack {
            shape: "LAMP".into(), target: MaterialTarget::SelfIllum,
            values: Arc::new(ValueTrack::Point3(Channel::Static(Some([0.5; 3])))),
            cycle: None, priority: 0,
        };
        let clip = Arc::new(Clip::from_controllers(vec![track], Vec::new(), Vec::new()));
        app.world_mut().get_mut::<BlendPlayer>(root).unwrap().layers[0] =
            Some(Layer { clip: Arc::new(BoundClip::bind(clip, |_| None)), phase: 0.0, weight: 1.0 });
        assert!(app.world().resource::<Assets<Image>>().is_empty());
        app.update();

        let bound = |app: &App, entity| app.world().get::<MeshMaterial3d<NifMaterial>>(entity).unwrap().0.clone();
        let posed = bound(&app, lamp);
        assert_ne!(posed, shared);
        assert_eq!(bound(&app, body), shared);
        let materials = app.world().resource::<Assets<NifMaterial>>();
        let lit = materials.get(&posed).unwrap();
        assert_eq!(lit.base.emissive, LinearRgba::rgb(0.5, 0.5, 0.5));
        let images = app.world().resource::<Assets<Image>>();
        assert_eq!(images.len(), 1);
        assert!(images.get(lit.base.emissive_texture.as_ref().unwrap()).is_some());
        assert!(materials.get(&shared).unwrap().base.emissive_texture.is_none());

        app.world_mut().get_mut::<BlendPlayer>(root).unwrap().layers[0] = None;
        app.update();
        let restored = app.world().resource::<Assets<NifMaterial>>().get(&posed).unwrap();
        assert_eq!(restored.base.emissive, LinearRgba::BLACK);
        assert!(restored.base.emissive_texture.is_none());
    }
}
