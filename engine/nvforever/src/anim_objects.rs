//! [design, #2685; docs/spec-notes/idles.md section 10] ANIO attachments use the
//! placed-model rig, material and particle players with the actor idle's external KF.
//! Attach at Prn (root fallback), remove on replacement, retain held CLAMP effects.

use crate::idles::{ActorIdle, IdleSlot, PlayerIdles, Playing};
use crate::limbs::ActorRig;
use crate::player_body::{arms_material, PlayerBody, PlayerThirdLayer};
use crate::world::WorldData;
use bevy::camera::visibility::RenderLayers;
use bevy::math::Affine3A;
use bevy::prelude::*;
use nvf_assets::actor::rigid_local;
use nvf_assets::anim_play::{BoundClip, Clip, Playing as ModelPlaying};
use nvf_assets::model::ModelCtx;
use std::collections::HashMap;
use std::sync::Arc;

/// [design] Player-held ANIO entities tracked per rig (first-person / third-person).
struct PlayerHeld {
    rig_root: Entity,
    serial: u32,
    entities: Vec<Entity>,
}

/// The animated objects by the IDLE they go with: (editor ID, model) of each.
#[derive(Resource, Default)]
pub struct AnimObjects {
    by_idle: HashMap<u32, Vec<(String, String)>>,
    player_first: Option<PlayerHeld>,
    player_third: Option<PlayerHeld>,
    stats: Stats,
    startup: Option<String>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Stats {
    /// Objects drawn on actors, idles that had objects, objects whose model did not load
    /// or whose bone the skeleton lacks.
    drawn: u32,
    idles: u32,
    failed: u32,
}

impl AnimObjects {
    pub fn build(world: &WorldData) -> AnimObjects {
        let mut issues = fnv_sim::extract::Issues::default();
        let all = fnv_actor::idle::anim_objects(world.lo, world.schema, &mut issues);
        let mut by_idle: HashMap<u32, Vec<(String, String)>> = HashMap::new();
        let mut usable = 0;
        for a in &all {
            if let (Some(idle), Some(model)) = (a.idle, a.model.clone()) {
                by_idle.entry(idle.0).or_default().push((a.edid.clone().unwrap_or_else(|| a.id.to_string()), model));
                usable += 1;
            }
        }
        let startup = format!("anim objects: {} records, {usable} with an idle and a model, for {} idles", all.len(), by_idle.len());
        AnimObjects { by_idle, player_first: None, player_third: None, stats: Stats::default(), startup: Some(startup) }
    }
}

/// [design, #2685] Complete attachment roots, owned by one idle slot serial.
#[derive(Component)]
pub struct HeldObjects {
    serial: u32,
    entities: Vec<Entity>,
}

/// [design, #2685] Sample the exact end as well as the start of a held CLAMP idle.
fn clip_time(p: &Playing<Arc<BoundClip>>) -> f32 {
    p.clip.clip.start + p.play.time().min(p.play.keys.length)
}

fn player_clip_time(p: &Playing<Arc<Clip>>) -> f32 {
    p.clip.start + p.play.time().min(p.play.keys.length)
}

/// [design, #2685] Keep outgoing props during the existing cross-fade, then remove
/// them when that idle disappears from the slot.
fn attachment_idle<'a>(idle: Option<&'a ActorIdle>, objects: &AnimObjects) -> Option<&'a Playing<Arc<BoundClip>>> {
    let has = |p: &&Playing<Arc<BoundClip>>| p.group.is_none() && objects.by_idle.contains_key(&p.idle);
    idle.and_then(|i| i.0.cur.as_ref().filter(has).or(i.0.prev.as_ref().filter(has)))
}

/// The player's idle an object is held for: from an idle slot, or furniture's clip.
struct HeldIdle<'a> {
    idle: u32,
    clip: &'a Arc<Clip>,
    time: f32,
    serial: u32,
}

/// Set in the key of an object held for furniture's clip, so it never equals an idle
/// slot's serial.
const FURNITURE_KEY: u32 = 1 << 31;

fn player_attachment_idle<'a>(slot: &'a IdleSlot<Arc<Clip>>, by_idle: &HashMap<u32, Vec<(String, String)>>) -> Option<&'a Playing<Arc<Clip>>> {
    let has = |p: &&Playing<Arc<Clip>>| p.group.is_none() && by_idle.contains_key(&p.idle);
    slot.cur.as_ref().filter(has).or(slot.prev.as_ref().filter(has))
}

#[derive(Clone)]
enum AttachLayer {
    World,
    PlayerFirst,
    PlayerThird(RenderLayers),
}

/// Read the records once the world data is there.
pub fn read(mut a: ResMut<AnimObjects>, world: Res<WorldData>) {
    *a = AnimObjects::build(&world);
    if let Some(line) = a.startup.take() {
        info!("{line}");
    }
}

/// The node an object whose `Prn` is `b` hangs from while the idle `clip` plays: when `b`
/// is the clip's accumulation root (`Bip01`), its `NonAccum` child (`Bip01 NonAccum`);
/// else `b`. The animator holds the accumulation root at the identity (anim_blend.rs,
/// actors.md §7.2) and the clip poses the body through `Bip01 NonAccum`, which in
/// `SitTableChairEatA.kf` is a constant 36.8 units up and turned; the root rotation of
/// `aogenericmeal.nif` is exactly that turn's inverse, so under `Bip01 NonAccum` the
/// plate lies flat, 41.5 units in front of the seated actor and 92.4 above his feet.
/// Under `Bip01`'s bind (#3626) it stood tilted 50° and 70 units out, off the edge of
/// the Prospector Saloon's booth tables (#6944) [observed: `fnvtool nif decode` of the
/// meal, the clip and `characters\_male\skeleton.nif`; observed in NVForever: Easy
/// Pete's booth; hypothesis: the original's `Bip01` is the two together, as an object
/// linked to the biped's root is posed in the authoring tool]. Mr House's
/// `Bip01 NonAccum` is the identity throughout `WakeUp.kf`, so the chamber effects do not
/// move.
fn hang_node(skel: &nvf_assets::actor::PreparedSkeleton, b: usize, clip: &nvf_assets::anim_play::Clip) -> usize {
    let name = skel.names.get(b).and_then(|n| n.as_deref());
    let held = clip.accum_root.as_deref().is_some_and(|r| name.is_some_and(|n| n.eq_ignore_ascii_case(r)));
    if !held {
        return b;
    }
    let want = format!("{} NonAccum", name.unwrap_or_default());
    (0..skel.names.len())
        .find(|&i| skel.parents.get(i).copied().flatten() == Some(b) && skel.names[i].as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&want)))
        .unwrap_or(b)
}

/// [design, #2685] Spawn one complete ANIO tree under Prn, falling back to root.
#[allow(clippy::too_many_arguments)]
fn attach_model(
    commands: &mut Commands, rig: &ActorRig, prepared: &nvf_assets::model::PreparedModel,
    model: &str, clip: &Arc<nvf_assets::anim_play::Clip>, prn: Option<&str>, time: f32,
    layer: AttachLayer, materials: Option<&mut Assets<nvf_assets::NifMaterial>>,
) -> Option<(Entity, HashMap<String, Entity>, String)> {
    let found = prn.and_then(|name| {
        rig.skel
            .by_name
            .get(name)
            .or_else(|| rig.skel.by_name.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v))
    }).copied();
    if let (Some(name), None) = (prn, found) {
        warn!("anim object: {model}: its parent node {name} is not in the skeleton; hung from the root");
    }
    let b = hang_node(&rig.skel, found.unwrap_or(0), clip);
    let &parent = rig.nodes.get(b)?;
    let bone_name = rig.skel.names[b].clone().unwrap_or_else(|| "<root>".into());
    let local = rigid_local(&rig.skel, b, &prepared.root, &Affine3A::IDENTITY);
    let part = prepared.rig.as_ref()?;
    // [design, #2685] Preparation also expands tracks to shapes sharing properties.
    let drawn_clip = part.idle.as_ref().unwrap_or(clip);
    let (root, _, nodes, all_entities) = part.spawn_indexed(commands, parent, Transform::from_matrix(Mat4::from(local)), model, 0.0, Some(drawn_clip));
    match layer {
        AttachLayer::World => {}
        AttachLayer::PlayerFirst => {
            let arms = RenderLayers::layer(crate::sky::ARMS_LAYER);
            for &entity in &all_entities {
                commands.entity(entity).insert(arms.clone());
            }
            if let Some(mats) = materials {
                for s in &part.shapes {
                    if let Some(&entity) = all_entities.get(s.node) {
                        let mat = arms_material(mats, &s.material);
                        commands.entity(entity).insert(MeshMaterial3d(mat));
                    }
                }
            }
        }
        AttachLayer::PlayerThird(third_layer) => {
            for &entity in &all_entities {
                commands.entity(entity).insert((third_layer.clone(), PlayerThirdLayer));
            }
        }
    }
    let mut player = ModelPlaying::new(model, drawn_clip, |name| nodes.get(name).copied());
    player.time = time;
    player.held = true;
    commands.entity(root).insert(player);
    if prepared.particles {
        commands.entity(root).insert((
            crate::particles::ModelEmitter::placed(model, rig.reference),
            crate::particles::IdleParticleRig { nodes: nodes.clone(), clip: clip.clone() },
        ));
    }
    Some((root, nodes, bone_name))
}

/// [design, #2685] Attach full model hierarchies and synchronize to the idle clock.
#[allow(clippy::too_many_arguments)]
pub fn hold(
    mut commands: Commands,
    mut objects: ResMut<AnimObjects>,
    mut models: ModelCtx,
    actors: Query<(Entity, &ActorRig, Option<&ActorIdle>, Option<&HeldObjects>)>,
    player_body: Option<Res<PlayerBody>>,
    (player_idles, player_seat): (Option<Res<PlayerIdles>>, Option<Res<crate::furniture::PlayerUse>>),
    mut players: Query<&mut ModelPlaying>,
    fallen: Query<(), crate::furniture::Fallen>,
) {
    for (e, rig, idle, held) in &actors {
        // Shown dead, or knocked out until it has got up: it holds nothing, whatever is
        // still in its idle slot (#7043).
        let playing = attachment_idle(idle, &objects).filter(|_| !fallen.contains(e));
        let want = playing.map(|p| (p.idle, p.serial));
        if held.map(|h| h.serial) == want.map(|w| w.1) {
            if let (Some(h), Some(p)) = (held, playing) {
                for &root in &h.entities {
                    if let Ok(mut player) = players.get_mut(root) {
                        player.time = clip_time(p);
                    }
                }
            }
            continue;
        }
        if let Some(h) = held {
            for &root in &h.entities {
                commands.entity(root).despawn();
            }
            commands.entity(e).remove::<HeldObjects>();
        }
        let (Some((idle, serial)), Some(p)) = (want, playing) else { continue };
        objects.stats.idles += 1;
        let mut entities = Vec::new();
        for (edid, model) in objects.by_idle[&idle].clone() {
            let clip = &p.clip.clip;
            let Some(prepared) = models.model_for_idle(&model, idle, clip) else {
                objects.stats.failed += 1;
                continue;
            };
            let Some(part) = &prepared.rig else {
                objects.stats.failed += 1;
                continue;
            };
            let strings = models.node_strings(&model, "Prn");
            let prn = part.nodes.first().and_then(|n| n.name.as_ref()).and_then(|name| strings.get(name));
            let Some((root, nodes, bone_name)) = attach_model(&mut commands, rig, &prepared, &model, clip, prn.map(String::as_str), clip_time(p), AttachLayer::World, None) else { continue };
            for (name, _) in clip.tracks.iter().filter(|(name, _)| nodes.contains_key(name)) {
                info!("anim object: {:08X} {edid} node {name} follows the idle's track", rig.reference);
            }
            entities.push(root);
            objects.stats.drawn += 1;
            info!("anim object: {:08X} holds {model} on {bone_name} ({edid}, idle {idle:08X})", rig.reference);
        }
        commands.entity(e).insert(HeldObjects { serial, entities });
    }
    // [design] Player ANIOs on both first-person and third-person rigs (`PlayerIdles`).
    let objects = &mut *objects;
    for first in [true, false] {
        let held = if first { &mut objects.player_first } else { &mut objects.player_third };
        let rig = player_body.as_deref().and_then(|b| b.script_rig(first));
        let playing = player_idles
            .as_deref()
            .and_then(|pi| {
                let slot = if first { &pi.first } else { &pi.third };
                player_attachment_idle(slot, &objects.by_idle)
            })
            .map(|p| HeldIdle { idle: p.idle, clip: &p.clip, time: player_clip_time(p), serial: p.serial })
            // Furniture's clip on the third-person body, which plays it (#8303): the dig
            // spots' shovel of Point Lookout. Its key is kept apart from the idle slots'.
            .or_else(|| {
                let f = player_seat.as_deref()?.playing_idle().filter(|_| !first)?;
                objects.by_idle.contains_key(&f.idle).then_some(HeldIdle { idle: f.idle, clip: f.clip, time: f.time, serial: f.key | FURNITURE_KEY })
            });
        let want = rig.as_ref().zip(playing.as_ref()).map(|((rig_root, _), p)| (*rig_root, p.idle, p.serial));
        if held.as_ref().map(|h| (h.rig_root, h.serial)) == want.map(|(r, _, s)| (r, s)) {
            if let (Some(h), Some(p)) = (held.as_ref(), playing.as_ref()) {
                for &root in &h.entities {
                    if let Ok(mut player) = players.get_mut(root) {
                        player.time = p.time;
                    }
                }
            }
            continue;
        }
        if let Some(h) = held.take() {
            for root in h.entities {
                commands.entity(root).try_despawn();
            }
        }
        let (Some((rig_root, rig)), Some(p)) = (rig, playing) else { continue };
        let idle = p.idle;
        let serial = p.serial;
        objects.stats.idles += 1;
        let mut entities = Vec::new();
        let layer = if first {
            AttachLayer::PlayerFirst
        } else {
            AttachLayer::PlayerThird(player_body.as_deref().map_or_else(|| RenderLayers::layer(crate::sky::BODY_LAYER), PlayerBody::third_person_layer))
        };
        for (edid, model) in objects.by_idle[&idle].clone() {
            let clip = p.clip;
            let Some(prepared) = models.model_for_idle(&model, idle, clip) else {
                objects.stats.failed += 1;
                continue;
            };
            let Some(part) = &prepared.rig else {
                objects.stats.failed += 1;
                continue;
            };
            let strings = models.node_strings(&model, "Prn");
            let prn = part.nodes.first().and_then(|n| n.name.as_ref()).and_then(|name| strings.get(name));
            let Some((root, nodes, bone_name)) = attach_model(
                &mut commands,
                &rig,
                &prepared,
                &model,
                clip,
                prn.map(String::as_str),
                p.time,
                layer.clone(),
                Some(&mut models.materials),
            ) else {
                continue;
            };
            for (name, _) in clip.tracks.iter().filter(|(name, _)| nodes.contains_key(name)) {
                info!("anim object: player ({}) {edid} node {name} follows the idle's track", if first { "first-person" } else { "third-person" });
            }
            entities.push(root);
            objects.stats.drawn += 1;
            info!("anim object: player ({}) holds {model} on {bone_name} ({edid}, idle {idle:08X})", if first { "first-person" } else { "third-person" });
        }
        *held = Some(PlayerHeld { rig_root, serial, entities });
    }
}

pub fn report(mut exit: MessageReader<AppExit>, objects: Res<AnimObjects>) {
    if exit.read().next().is_none() {
        return;
    }
    let s = objects.stats;
    info!("anim objects summary: {} objects drawn for {} idles played, {} could not be drawn", s.drawn, s.idles, s.failed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::{system::RunSystemOnce, world::CommandQueue};
    use fnv_actor::idle_play::{IdleKeys, IdlePlay};
    use fnv_nif::anim::{Channel, Sequence, Track, TrackData, ValueTrack};
    use nvf_assets::anim_play::Clip;
    use nvf_assets::model::{PreparedModel, Rig, RigNode, RigShape};

    /// #3610, #6944: a meal hung from `Bip01`, the accumulation root the animator holds
    /// at the identity, hangs from `Bip01 NonAccum`, which the eating clip poses; a
    /// hand's object and a clip without that root keep their bone.
    #[test]
    fn an_object_on_the_held_accumulation_root_hangs_from_its_non_accum_child() {
        let skel = nvf_assets::actor::PreparedSkeleton {
            names: vec![Some("Scene Root".into()), Some("Bip01".into()), Some("Bip01 NonAccum".into()), Some("Bip01 R Hand".into())],
            parents: vec![None, Some(0), Some(1), Some(2)],
            bind_world: vec![Affine3A::IDENTITY; 4],
            ..default()
        };
        let clip = |accum: Option<&str>| Clip::from_sequence(&Sequence {
            block: 0, name: Some("SitTableChairEatA".into()), start_time: 0.0, stop_time: 1.0,
            frequency: 1.0, cycle_type: 0, accum_root_name: accum.map(String::from), text_keys: Vec::new(), tracks: Vec::new(),
        });
        let eat = clip(Some("Bip01"));
        assert_eq!(hang_node(&skel, 1, &eat), 2);
        assert_eq!(hang_node(&skel, 3, &eat), 3);
        assert_eq!(hang_node(&skel, 1, &clip(None)), 1);
        let bare = nvf_assets::actor::PreparedSkeleton { names: skel.names[..2].to_vec(), parents: skel.parents[..2].to_vec(), ..default() };
        assert_eq!(hang_node(&bare, 1, &eat), 1, "no NonAccum node: the root itself");
        // The clip's constant `Bip01 NonAccum` pose and the meal's authored root and node
        // offset [observed: SitTableChairEatA.kf, aogenericmeal.nif]: the plate lies flat
        // in front of the seated actor at the table's height.
        let non_accum = Affine3A::from_rotation_translation(Quat::from_xyzw(0.318107, -0.286581, 0.650520, 0.627298).normalize(), Vec3::new(0.0, 0.0, 36.8496));
        let root = Affine3A::from_mat3(Mat3::from_cols_array(&[
            -0.010611, 0.633814, 0.773413, -0.998467, -0.048737, 0.026242, 0.054326, -0.771949, 0.633359,
        ]).transpose());
        let meal = Vec3::new(-1.215, 41.551, 55.598);
        let placed = non_accum * root;
        let at = placed.transform_point3(meal);
        assert!((at - Vec3::new(-1.2, 41.5, 92.4)).length() < 0.5, "{at}");
        let up = placed.transform_vector3(Vec3::Z);
        assert!(up.z > 0.999, "the plate lies flat: {up}");
    }

    #[test]
    fn idle_attaches_full_model_reaches_materials_holds_end_and_detaches_on_replacement() {
        let mut world = World::new();
        crate::particles::model_ctx_resources(&mut world);
        let bones: Vec<_> = (0..2).map(|_| world.spawn(Transform::IDENTITY).id()).collect();
        let skel = nvf_assets::actor::PreparedSkeleton {
            names: vec![Some("Root".into()), Some("OwnedBone".into())],
            by_name: HashMap::from([("Root".into(), 0), ("OwnedBone".into(), 1)]),
            bind_world: vec![Affine3A::IDENTITY; 2], ..default()
        };
        let rig = ActorRig { reference: 7, base: 8, body: 8, skeleton: "owned.nif".into(),
            skel: Arc::new(skel), nodes: bones.clone(), base_scale: 1.0 };
        let actor = world.spawn(rig.clone()).id();
        let mut seq = Sequence {
            block: 0, name: Some("OwnedIdle".into()), start_time: 0.0, stop_time: 2.0,
            frequency: 1.0, cycle_type: 2, accum_root_name: None, text_keys: Vec::new(),
            tracks: vec![Track {
                node_name: Some("OwnedGlow".into()), controller_type: Some("NiMaterialColorController".into()),
                controller_id: Some("SELF_ILLUM".into()), priority: Some(1), data: TrackData::Other("OwnedSynthetic".into()),
                bools: None, values: Some(ValueTrack::Point3(Channel::Static(Some([0.3, 0.5, 0.7])))), interpolator_id: None,
            }],
        };
        for (controller, id, value) in [
            ("NiAlphaController", "", 0.4),
            ("NiTextureTransformController", "0-0-TT_TRANSLATE_U", 0.25),
            ("NiTextureTransformController", "0-0-TT_TRANSLATE_V", 0.75),
            ("BSMaterialEmittanceMultController", "", 2.0),
        ] {
            seq.tracks.push(Track {
                node_name: Some("OwnedGlow".into()), controller_type: Some(controller.into()),
                controller_id: Some(id.into()), priority: Some(1), data: TrackData::Other("OwnedSynthetic".into()),
                bools: None, values: Some(ValueTrack::Float(Channel::Static(Some([value])))), interpolator_id: None,
            });
        }
        let clip = Arc::new(Clip::from_sequence(&seq));
        let prepared = PreparedModel { particles: true, root: Affine3A::IDENTITY, rig: Some(Rig {
            nodes: vec![
                RigNode { name: Some("Effects".into()), parent: None, local: Transform::IDENTITY, hidden: false, billboard: None },
                RigNode { name: Some("OwnedGlow".into()), parent: Some(0), local: Transform::IDENTITY, hidden: false, billboard: None },
            ],
            shapes: vec![RigShape { node: 1, mesh: default(), material: default(), skin: None, morph: None,
                look: ("OwnedGlow".into(), [0.0; 3], 1.0, 1.0), refraction: 0.0, animated: true, block: 0 }],
            idle: None, door: None, groups: Vec::new(), effect: None,
        }), ..default() };
        let mut queue = CommandQueue::default();
        let (root, nodes, bone) = attach_model(&mut Commands::new(&mut queue, &world), &rig, &prepared,
            "owned.nif", &clip, Some("OwnedBone"), 0.0, AttachLayer::World, None).unwrap();
        queue.apply(&mut world);
        assert_eq!(bone, "OwnedBone");
        assert_eq!(world.get::<ChildOf>(root).unwrap().parent(), bones[1]);
        assert!(world.get::<crate::particles::ModelEmitter>(root).is_some());
        let mats = world.get::<nvf_assets::material_anim::RigMaterials>(root).unwrap();
        let values = nvf_assets::material_anim::sample(&mats.slots, &mats.idle, 2.0, 2.0, false);
        assert_eq!(values[0].colour, [0.3, 0.5, 0.7]);
        assert_eq!(values[0].mult, 2.0);
        assert_eq!(values[0].alpha, 0.4);
        assert_eq!(values[0].uv, [0.25, 0.75]);
        let mut idle = ActorIdle::default();
        let bound = Arc::new(BoundClip::bind(clip.clone(), |_| None));
        let play = IdlePlay::new(IdleKeys::read(0.0, 2.0, &[]), Some(1)).clamped();
        let serial = idle.0.start_group(0, bound.clone(), play);
        let p = idle.0.cur.as_mut().unwrap();
        p.idle = 9;
        p.group = None;
        p.play.advance(100.0);
        world.insert_resource(AnimObjects { by_idle: HashMap::from([(9, vec![("Owned".into(), "owned.nif".into())])]), ..default() });
        world.entity_mut(actor).insert((idle, HeldObjects { serial, entities: vec![root] }));
        world.run_system_once(hold).unwrap();
        assert_eq!(world.get::<ModelPlaying>(root).unwrap().time, 2.0);
        world.get_mut::<ActorIdle>(actor).unwrap().0.start_group(1, bound, play);
        world.run_system_once(hold).unwrap();
        assert!(world.get_entity(root).is_err());
        assert!(world.get_entity(nodes["OwnedGlow"]).is_err());
        let (fallback, _, bone) = attach_model(&mut Commands::new(&mut queue, &world), &rig, &prepared,
            "owned.nif", &clip, Some("MissingBone"), 0.0, AttachLayer::World, None).unwrap();
        queue.apply(&mut world);
        assert_eq!(bone, "Root");
        assert_eq!(world.get::<ChildOf>(fallback).unwrap().parent(), bones[0]);
    }

    /// Shown dead (`Dying`) or lying as a ragdoll (`Corpse`): the objects its idle had it
    /// hold go, though the idle is still in its slot (#7043).
    #[test]
    fn a_dead_or_knocked_out_actor_lets_go_of_its_held_objects() {
        for corpse in [false, true] {
            let mut world = World::new();
            crate::particles::model_ctx_resources(&mut world);
            let bones: Vec<_> = (0..2).map(|_| world.spawn(Transform::IDENTITY).id()).collect();
            let skel = nvf_assets::actor::PreparedSkeleton {
                names: vec![Some("Root".into()), Some("OwnedBone".into())],
                by_name: HashMap::from([("Root".into(), 0), ("OwnedBone".into(), 1)]),
                bind_world: vec![Affine3A::IDENTITY; 2], ..default()
            };
            let rig = ActorRig { reference: 7, base: 8, body: 8, skeleton: "owned.nif".into(),
                skel: Arc::new(skel), nodes: bones, base_scale: 1.0 };
            let actor = world.spawn(rig.clone()).id();
            let seq = Sequence {
                block: 0, name: Some("OwnedIdle".into()), start_time: 0.0, stop_time: 2.0,
                frequency: 1.0, cycle_type: 2, accum_root_name: None, text_keys: Vec::new(),
                tracks: vec![Track {
                    node_name: Some("OwnedGlow".into()), controller_type: Some("NiMaterialColorController".into()),
                    controller_id: Some("SELF_ILLUM".into()), priority: Some(1), data: TrackData::Other("OwnedSynthetic".into()),
                    bools: None, values: Some(ValueTrack::Point3(Channel::Static(Some([0.3, 0.5, 0.7])))), interpolator_id: None,
                }],
            };
            let clip = Arc::new(Clip::from_sequence(&seq));
            let prepared = PreparedModel { particles: true, root: Affine3A::IDENTITY, rig: Some(Rig {
                nodes: vec![
                    RigNode { name: Some("Effects".into()), parent: None, local: Transform::IDENTITY, hidden: false, billboard: None },
                    RigNode { name: Some("OwnedGlow".into()), parent: Some(0), local: Transform::IDENTITY, hidden: false, billboard: None },
                ],
                shapes: vec![RigShape { node: 1, mesh: default(), material: default(), skin: None, morph: None,
                    look: ("OwnedGlow".into(), [0.0; 3], 1.0, 1.0), refraction: 0.0, animated: true, block: 0 }],
                idle: None, door: None, groups: Vec::new(), effect: None,
            }), ..default() };
            let mut queue = CommandQueue::default();
            let (root, ..) = attach_model(&mut Commands::new(&mut queue, &world), &rig, &prepared,
                "owned.nif", &clip, Some("OwnedBone"), 0.0, AttachLayer::World, None).unwrap();
            queue.apply(&mut world);
            let mut idle = ActorIdle::default();
            let bound = Arc::new(BoundClip::bind(clip, |_| None));
            let play = IdlePlay::new(IdleKeys::read(0.0, 2.0, &[]), Some(1)).clamped();
            let serial = idle.0.start_group(0, bound, play);
            let p = idle.0.cur.as_mut().unwrap();
            p.idle = 9;
            p.group = None;
            world.insert_resource(AnimObjects { by_idle: HashMap::from([(9, vec![("Owned".into(), "owned.nif".into())])]), ..default() });
            world.entity_mut(actor).insert((idle, HeldObjects { serial, entities: vec![root] }));
            world.run_system_once(hold).unwrap();
            assert!(world.get_entity(root).is_ok(), "held while it stands: corpse {corpse}");
            if corpse {
                world.entity_mut(actor).insert(crate::ragdoll::Corpse::default());
            } else {
                world.entity_mut(actor).insert(crate::locomotion::Dying { clip: None, t: 0.0 });
            }
            world.run_system_once(hold).unwrap();
            assert!(world.get_entity(root).is_err(), "corpse {corpse}");
            assert!(world.get::<HeldObjects>(actor).is_none(), "corpse {corpse}");
            assert!(world.get::<ActorIdle>(actor).unwrap().0.cur.is_some(), "the idle itself is idles.rs's to stop");
        }
    }

    #[test]
    fn player_anio_attaches_with_first_and_third_person_layers_case_insensitive_prn_and_detaches() {
        let mut world = World::new();
        crate::particles::model_ctx_resources(&mut world);
        let mat_handle = world.resource_mut::<Assets<nvf_assets::NifMaterial>>().add(nvf_assets::nif_material(StandardMaterial::default()));
        let make_rig = |world: &mut World| {
            let bones: Vec<_> = (0..2).map(|_| world.spawn(Transform::IDENTITY).id()).collect();
            let skel = nvf_assets::actor::PreparedSkeleton {
                names: vec![Some("Scene Root".into()), Some("Bip01 R Hand".into())],
                by_name: HashMap::from([("Scene Root".into(), 0), ("Bip01 R Hand".into(), 1)]),
                bind_world: vec![Affine3A::IDENTITY; 2], ..default()
            };
            (bones[0], ActorRig { reference: fnv_sim::FormId::PLAYER_REF.0, base: fnv_sim::FormId::PLAYER_BASE.0, body: fnv_sim::FormId::PLAYER_BASE.0, skeleton: "player.nif".into(), skel: Arc::new(skel), nodes: bones, base_scale: 1.0 })
        };
        let third = make_rig(&mut world);
        let first = make_rig(&mut world);
        let first_hand = first.1.nodes[1];
        let third_hand = third.1.nodes[1];
        let seq = Sequence {
            block: 0, name: Some("PlayerUseItem".into()), start_time: 0.0, stop_time: 1.5,
            frequency: 1.0, cycle_type: 2, accum_root_name: None, text_keys: Vec::new(), tracks: Vec::new(),
        };
        let clip = Arc::new(Clip::from_sequence(&seq));
        let prepared = PreparedModel { particles: false, root: Affine3A::IDENTITY, rig: Some(Rig {
            nodes: vec![
                RigNode { name: Some("AnimObjectRoot".into()), parent: None, local: Transform::IDENTITY, hidden: false, billboard: None },
                RigNode { name: Some("ItemShape".into()), parent: Some(0), local: Transform::IDENTITY, hidden: false, billboard: None },
            ],
            shapes: vec![RigShape { node: 1, mesh: default(), material: mat_handle.clone(), skin: None, morph: None,
                look: ("ItemShape".into(), [0.0; 3], 1.0, 1.0), refraction: 0.0, animated: false, block: 0 }],
            idle: None, door: None, groups: Vec::new(), effect: None,
        }), ..default() };

        // Case-insensitive Prn match + PlayerFirst layer + first_person/shade_light material flags.
        let mut queue = CommandQueue::default();
        let (first_root, first_nodes, bone) = {
            let mut mats = world.remove_resource::<Assets<nvf_assets::NifMaterial>>().unwrap();
            let res = attach_model(&mut Commands::new(&mut queue, &world), &first.1, &prepared,
                "item.nif", &clip, Some("bip01 r hand"), 0.5, AttachLayer::PlayerFirst, Some(&mut mats)).unwrap();
            world.insert_resource(mats);
            res
        };
        queue.apply(&mut world);
        assert_eq!(bone, "Bip01 R Hand");
        assert_eq!(world.get::<ChildOf>(first_root).unwrap().parent(), first_hand);
        let shape_e = first_nodes["ItemShape"];
        assert_eq!(world.get::<RenderLayers>(shape_e).unwrap(), &RenderLayers::layer(crate::sky::ARMS_LAYER));
        let shape_mat = world.get::<MeshMaterial3d<nvf_assets::NifMaterial>>(shape_e).unwrap().0.clone();
        let mat = world.resource::<Assets<nvf_assets::NifMaterial>>().get(&shape_mat).unwrap();
        assert!(mat.extension.first_person && mat.extension.shade_light, "1st-person ANIO must use arms_material flags");

        // PlayerThird layer + PlayerThirdLayer marker.
        let (third_root, third_nodes, _) = attach_model(&mut Commands::new(&mut queue, &world), &third.1, &prepared,
            "item.nif", &clip, Some("Bip01 R Hand"), 0.5, AttachLayer::PlayerThird(RenderLayers::layer(crate::sky::BODY_LAYER)), None).unwrap();
        queue.apply(&mut world);
        assert_eq!(world.get::<ChildOf>(third_root).unwrap().parent(), third_hand);
        assert_eq!(world.get::<RenderLayers>(third_nodes["ItemShape"]).unwrap(), &RenderLayers::layer(crate::sky::BODY_LAYER));
        assert!(world.get::<PlayerThirdLayer>(third_nodes["ItemShape"]).is_some());

        // Hold system updates ModelPlaying::time and despawns cleanly when PlayerIdles clears.
        let play = IdlePlay::new(IdleKeys::read(0.0, 1.5, &[]), Some(1));
        let mut pi = PlayerIdles::default();
        let serial1 = pi.first.start_clip(fnv_game::idles::IdleSource::Script, clip.clone(), play);
        pi.first.cur.as_mut().unwrap().idle = 42;
        pi.first.cur.as_mut().unwrap().play.advance(0.75);
        let serial3 = pi.third.start_clip(fnv_game::idles::IdleSource::Script, clip, play);
        pi.third.cur.as_mut().unwrap().idle = 42;
        pi.third.cur.as_mut().unwrap().play.advance(0.6);

        world.insert_resource(PlayerBody::synthetic_script_models(third.clone(), Some(first.clone())));
        world.insert_resource(pi);
        world.insert_resource(AnimObjects {
            by_idle: HashMap::from([(42, vec![("PlayerItem".into(), "item.nif".into())])]),
            player_first: Some(PlayerHeld { rig_root: first.0, serial: serial1, entities: vec![first_root] }),
            player_third: Some(PlayerHeld { rig_root: third.0, serial: serial3, entities: vec![third_root] }),
            ..default()
        });
        world.run_system_once(hold).unwrap();
        assert!((world.get::<ModelPlaying>(first_root).unwrap().time - 0.75).abs() < 1e-5);
        assert!((world.get::<ModelPlaying>(third_root).unwrap().time - 0.6).abs() < 1e-5);

        // Ending both player idles despawns both ANIO trees.
        world.resource_mut::<PlayerIdles>().first.cur = None;
        world.resource_mut::<PlayerIdles>().third.cur = None;
        world.run_system_once(hold).unwrap();
        assert!(world.get_entity(first_root).is_err());
        assert!(world.get_entity(third_root).is_err());
    }
}
