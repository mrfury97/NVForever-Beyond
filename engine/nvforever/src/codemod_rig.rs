//! Code Mods 0.4 `physical-rig` on the engine side (powered bodies on living
//! actors). docs/design/code-mods-0.4-animation.md §6.5, §14.
//!
//! - **Built** for every actor a mod holds a rig on
//!   ([`Phase4aBridge::rig_actors`]): the skeleton's own ragdoll with the worn
//!   armour's Ragdoll Templates laid over it, as its corpse would have
//!   ([`Ragdolls::corpse`]), every body kinematic and on the living hit layer
//!   (`PhysWorld::add_living_ragdoll`). Its layout (bones, joint parents) is
//!   published for the mod's `layout` read.
//! - **Each frame, after the transforms are propagated**: the frame's rig
//!   commands ([`MotionFrame::rig`]) are applied in order (modes, motor
//!   targets, impulses), then every kinematic body is moved to its bone as the
//!   animation (and the mods' poses) left it. They take effect at the next
//!   physics step: a frame late [design]. The bodies' states after the step
//!   are published for `body-states`.
//! - **Bones follow the bodies that are not kinematic**: after the bone
//!   overrides are written and before the transforms are propagated, each such
//!   body's bone is set where the body is drawn.
//! - **Stunned** while the rig's root body (the pelvis) is not kinematic: the
//!   mods see the actor `ragdolled`, it does not walk and it does not attack
//!   ([`MotionFrame::stunned`]). When the root body is made kinematic again the
//!   actor's character is moved under the pelvis (the get-up's place; the clip
//!   is the mod's).
//! - **Handed over**: an actor that gets a corpse (dies, is knocked out) leaves
//!   its rig to the engine's ragdoll, which is built again from the pose its
//!   bones have then; a released or destroyed rig leaves the physics world.
//!   Nothing of a rig is saved: a save made during it loads the actor standing.
//! - **Impacts hurt** a stunned actor (design §6.5, §24): the root body's
//!   velocity lost between frames beyond what gravity gave it is an impact of
//!   that speed, charged as the landing of a fall reaching it
//!   (`nvf_play::falls::Fell`, height `v²/2g`): the fall-damage rule, its
//!   leg damage, god mode and its hook. A frame a mod's impulse moved the
//!   rig counts no impact.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use fnv_collide::Iso;
use fnv_phys::{BodyMode as PhysMode, MotorTarget as PhysTarget, RagdollStart};
use nvf_assets::bone_overrides::BoneOverrideSystems;
use nvf_assets::data::GameData;
use nvf_play::codemod_p4a::fnv_codemod::phase4a::{BodyMode, RigBalance, RigBodyState, RigCommand, RigContact, RigInfo};
use nvf_play::codemod_p4a::{MotionFrame, Phase4aBridge, PLAYER};
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::DrawOnly;

use crate::limbs::{ActorRig, LimbRig};
use crate::player_body::PlayerBody;
use crate::ragdoll::{body_parts, game_iso, worn_templates, write_bones, Corpse, Ragdolls};

pub struct CodemodRigPlugin;

impl Plugin for CodemodRigPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PoweredRigs>()
            .add_systems(
                PostUpdate,
                drive_rigs
                    .after(bevy::transform::TransformSystems::Propagate)
                    .run_if(resource_exists::<PhysState>),
            )
            .add_systems(
                PostUpdate,
                pose_rigs
                    .after(BoneOverrideSystems::Apply)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .run_if(resource_exists::<PhysState>),
            );
    }
}

/// The living actors' rigs in the physics world, by reference.
#[derive(Resource, Default)]
pub struct PoweredRigs {
    rigs: HashMap<u32, Powered>,
    /// Actors whose rig could not be built (no ragdoll for the skeleton, no
    /// body built): not tried again while the mod holds the rig.
    failed: HashSet<u32>,
    pub built: usize,
    pub handed_over: usize,
}

impl PoweredRigs {
    /// Whether `actor`'s ragdoll is a living rig of this system's (no corpse's).
    pub fn holds(&self, actor: u32) -> bool {
        self.rigs.contains_key(&actor)
    }
}

struct Powered {
    rig: ActorRig,
    /// The skeleton's ragdoll and its bones, as a corpse holds them.
    corpse: Corpse,
    modes: Vec<BodyMode>,
    /// The body with no joint parent the actor stands on: the pelvis.
    root: usize,
    /// The engine plays its hit reactions on the actor (`set-hit-reactions`).
    engine_reactions: bool,
    /// Seconds a killing hit leaves the rig the mod's (`set-death-hold`; 0 none).
    death_hold: f32,
    /// The root body's velocity last frame while stunned (none the frame it
    /// went limp or a mod's impulse moved it): impacts are measured from it.
    last_root_vel: Option<[f32; 3]>,
    /// Whether skipped motor targets were logged (once an actor).
    motors_told: bool,
    /// Seconds since the rig was last stunned (its root not kinematic), up to
    /// [`RISE_GRACE`]: the mod's get-up after a fall.
    since_stunned: f32,
    /// Per body, the seconds left of its bone's ease back into the pose after
    /// it turned kinematic, and the bone's world transform as physics last
    /// drew it (where the ease starts). World, not local: the get-up moves and
    /// turns the actor's root and the pose changes the bones above the body's
    /// (`Bip01`) in the same frame, and a local start drew the body where it lay
    /// moved and turned with them for the ease's first frames [observed: owner
    /// 2026-12-12, Easy Pete getting up "from a different pose ... a frame or two"].
    ease: Vec<(f32, Option<bevy::math::Affine3A>)>,
}

/// Seconds over which a body set kinematic again eases from where physics
/// left its bone to the animated pose, rather than jumping there: the pose
/// the motors reach can be some way off the one they were sent (joint limits,
/// a joint's pivot apart from the bone's) [design; observed 10 to 35 degrees
/// on the forearms, hands and neck, 2026-12-11, motion-flinch smoke].
const EASE_BACK: f32 = 0.2;

/// The speed of the impact a body took between frames: the velocity it lost
/// beyond what `gravity` (units/s², downward) gave it over `dt`, when it
/// slowed; 0 when it kept or gained speed (a push, a fall) [design §24].
pub(crate) fn impact_speed(last: [f32; 3], now: [f32; 3], gravity: f32, dt: f32) -> f32 {
    let free = [last[0], last[1], last[2] - gravity * dt];
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len(now) >= len(free) {
        return 0.0;
    }
    len([free[0] - now[0], free[1] - now[1], free[2] - now[2]])
}

/// The fall height whose landing has the impact's speed: `v²/2g`.
pub(crate) fn impact_height(speed: f32, gravity: f32) -> f32 {
    if gravity <= 0.0 {
        return 0.0;
    }
    speed * speed / (2.0 * gravity)
}

impl Powered {
    fn stunned(&self) -> bool {
        self.modes.get(self.root).is_some_and(|m| *m != BodyMode::Kinematic)
    }
}

/// Seconds after a rig stops being stunned during which the actor still counts as
/// getting up from the mod's fall (`nvf_play::codemod_p4a::MotionFrame::rising`): the engine's own
/// idles do not take its pose (a cower started as it fell held a settler down for its
/// 12 s; observed: owner, 2026-12-13, a Goodsprings settler that never got up)
/// [design: longer than the mod's get-up clips, at most 2.5 s].
pub(crate) const RISE_GRACE: f32 = 3.0;

/// Impacts faster than this are logged (units/s; about the speed of a
/// 120-unit fall) [design].
const IMPACT_LOG_SPEED: f32 = 400.0;

/// Each body's bone name and its joint parent body (-1 for none).
pub(crate) fn layout_of(ragdoll: &fnv_collide::ragdoll::Ragdoll) -> RigInfo {
    let names = ragdoll.bodies.iter().map(|b| b.object.node.clone().unwrap_or_default()).collect();
    let joints: Vec<(usize, usize)> = ragdoll.joints.iter().map(|j| (j.a, j.b)).collect();
    layout(names, &joints)
}

/// [`layout_of`] from the bodies' bone names and the joints' (body, parent).
fn layout(bodies: Vec<String>, joints: &[(usize, usize)]) -> RigInfo {
    let parents = (0..bodies.len())
        .map(|i| joints.iter().find(|j| j.0 == i).map_or(-1, |j| j.1 as i32))
        .collect();
    RigInfo { bodies, parents, masses: Vec::new() }
}

/// The body the actor stands on: the pelvis's, else the first with no parent.
pub(crate) fn root_body(layout: &RigInfo) -> usize {
    let parentless = |i: &usize| layout.parents.get(*i) == Some(&-1);
    (0..layout.bodies.len())
        .find(|i| parentless(i) && layout.bodies[*i].eq_ignore_ascii_case("Bip01 Pelvis"))
        .or_else(|| (0..layout.bodies.len()).find(parentless))
        .unwrap_or(0)
}

fn phys_mode(m: BodyMode) -> PhysMode {
    match m {
        BodyMode::Kinematic => PhysMode::Kinematic,
        BodyMode::Powered => PhysMode::Powered,
        BodyMode::Limp => PhysMode::Limp,
    }
}

/// A game-space row-major rotation as a quaternion `[x, y, z, w]`.
pub(crate) fn quat_of(r: &[f32; 9]) -> [f32; 4] {
    Quat::from_mat3(&Mat3::from_cols_array(r).transpose()).normalize().to_array()
}

/// The data a rig is built from: the game's files, the armour, the player's body.
type Sources<'w> = (
    Option<Res<'w, GameData>>,
    Option<Res<'w, crate::actors::ActorWorld>>,
    Option<Res<'w, PlayerBody>>,
    Option<ResMut<'w, Player>>,
);

type Living<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ActorRig, Option<&'static crate::outfits::Dressed>, Has<Corpse>),
    Without<DrawOnly>,
>;

/// Build, drop, command and move the rigs (module notes).
#[allow(clippy::too_many_arguments)]
fn drive_rigs(
    bridge: Option<Res<Phase4aBridge>>,
    frame: Option<ResMut<MotionFrame>>,
    mut phys: ResMut<PhysState>,
    mut rigs: ResMut<PoweredRigs>,
    mut ragdolls: ResMut<Ragdolls>,
    (data, actor_world, body, mut player): Sources,
    actors: Living,
    player_corpse: Query<(), With<Corpse>>,
    limbs: Query<&LimbRig>,
    globals: Query<&GlobalTransform>,
    (time, mut fell): (Res<Time>, Option<ResMut<bevy::ecs::message::Messages<nvf_play::falls::Fell>>>),
) {
    let Some(mut frame) = frame else { return };
    let dt = time.delta_secs();
    let wanted: HashSet<u32> = bridge.as_deref().map(|b| b.rig_actors().into_iter().collect()).unwrap_or_default();
    if wanted.is_empty() && rigs.rigs.is_empty() {
        frame.stunned.clear();
        frame.own_reactions.clear();
        frame.death_holds.clear();
        rigs.failed.clear();
        return;
    }
    // Who each wanted actor is now: its rig, armour and whether it is a corpse.
    let mut found: HashMap<u32, (ActorRig, Vec<fnv_sim::FormId>, bool)> = HashMap::new();
    for (_, rig, dressed, corpse) in &actors {
        if wanted.contains(&rig.reference) {
            found.insert(rig.reference, (rig.clone(), dressed.map(|d| d.worn.clone()).unwrap_or_default(), corpse));
        }
    }
    if wanted.contains(&PLAYER) {
        if let Some((root, rig)) = body.as_deref().and_then(PlayerBody::third_rig) {
            let worn = body.as_deref().map(|b| b.worn().to_vec()).unwrap_or_default();
            found.insert(PLAYER, (rig, worn, player_corpse.contains(root)));
        }
    }
    // Drop rigs no longer wanted, handed over, or taken out of the world.
    let ids: Vec<u32> = rigs.rigs.keys().copied().collect();
    for id in ids {
        let state = found.get(&id);
        let same_body = state.is_some_and(|(rig, _, _)| rigs.rigs[&id].rig.nodes.first() == rig.nodes.first());
        let corpse = state.is_some_and(|s| s.2);
        let has_ragdoll = phys.world.has_ragdoll(id);
        if wanted.contains(&id) && same_body && !corpse && has_ragdoll {
            continue;
        }
        let why = if !wanted.contains(&id) {
            "released"
        } else if corpse {
            "a corpse now"
        } else if state.is_none() {
            "out of the world"
        } else if !same_body {
            "its body was built again"
        } else {
            "its ragdoll was taken out of the physics world"
        };
        info!("codemod rig: actor {id:08X}: dropped, {why}");
        rigs.rigs.remove(&id);
        if corpse {
            // The engine's ragdoll takes over from the bones' pose (`ragdoll.rs`).
            rigs.handed_over += 1;
        } else {
            phys.world.remove_ragdoll(id);
        }
        if let Some(b) = bridge.as_deref() {
            b.set_rig_layout(id, None);
        }
    }
    rigs.failed.retain(|id| wanted.contains(id));
    // Build the new ones.
    for &id in &wanted {
        if rigs.rigs.contains_key(&id) || rigs.failed.contains(&id) {
            continue;
        }
        let Some((rig, worn, false)) = found.get(&id) else { continue };
        // Another system's ragdoll (a corpse being handed back): not ours to replace.
        if phys.world.has_ragdoll(id) {
            continue;
        }
        let Some(data) = data.as_deref() else { continue };
        let templates = worn_templates(actor_world.as_deref(), worn);
        let Some(corpse) = ragdolls.corpse(data, rig, &templates) else {
            info!("codemod rig: actor {id:08X}: its skeleton has no ragdoll; no rig");
            rigs.failed.insert(id);
            continue;
        };
        let Some(root_global) = globals.get(rig.nodes[0]).ok() else { continue };
        let scale = root_global.affine().matrix3.x_axis.length();
        let nodes: Option<Vec<Iso>> = corpse.body_bones().iter().map(|&b| globals.get(rig.nodes[b]).ok().map(|g| game_iso(&g.affine()))).collect();
        let Some(nodes) = nodes.filter(|n| !n.is_empty()) else { continue };
        if !phys.ready_at(nodes[0].translation) {
            continue;
        }
        let parts = body_parts(rig, &corpse, limbs.get(rig.nodes[0]).ok());
        let start = RagdollStart { form_id: id, ragdoll: &corpse.data, scale, nodes: &nodes, velocity: [0.0; 3], parts: &parts, asleep: false };
        let report = phys.world.add_living_ragdoll(&start);
        if report.bodies == 0 {
            phys.world.remove_ragdoll(id);
            warn!("codemod rig: actor {id:08X}: no body built ({} shape errors); no rig", report.errors.len());
            rigs.failed.insert(id);
            continue;
        }
        let mut layout = layout_of(&corpse.data);
        layout.masses = phys.world.ragdoll_masses(id).unwrap_or_default();
        let root = root_body(&layout);
        info!("codemod rig: actor {id:08X}: {} bodies, {} joints, kinematic", report.bodies, report.joints);
        if let Some(b) = bridge.as_deref() {
            b.set_rig_layout(id, Some(layout));
        }
        let modes = vec![BodyMode::Kinematic; corpse.data.bodies.len()];
        rigs.rigs.insert(id, Powered { rig: rig.clone(), corpse, modes, root, engine_reactions: true, death_hold: 0.0, last_root_vel: None, motors_told: false, ease: Vec::new(), since_stunned: RISE_GRACE });
        rigs.built += 1;
    }
    // The frame's commands, in order.
    for (_, command) in std::mem::take(&mut frame.rig) {
        match command {
            RigCommand::SetModes { actor, modes } => {
                let Some(p) = rigs.rigs.get_mut(&actor) else { continue };
                let was_stunned = p.stunned();
                for (body, mode) in modes {
                    let body = usize::from(body);
                    if body < p.modes.len() && phys.world.set_ragdoll_body_mode(actor, body, phys_mode(mode)) {
                        if mode == BodyMode::Kinematic && p.modes[body] != BodyMode::Kinematic {
                            p.ease.resize(p.modes.len(), (0.0, None));
                            p.ease[body].0 = EASE_BACK;
                        }
                        p.modes[body] = mode;
                    }
                }
                if was_stunned && !p.stunned() {
                    stand_up(&mut phys, player.as_deref_mut(), actor, p.root);
                }
            }
            RigCommand::SetTargets { actor, targets } => {
                if !rigs.rigs.contains_key(&actor) {
                    continue;
                }
                let targets: Vec<PhysTarget> = targets
                    .iter()
                    .map(|t| PhysTarget { body: usize::from(t.body), rel: t.rot, stiffness: t.stiffness, damping: t.damping, max_torque: t.max_torque })
                    .collect();
                let set = phys.world.set_ragdoll_motors(actor, &targets);
                if let Some(p) = rigs.rigs.get_mut(&actor).filter(|p| !p.motors_told && set < targets.len()) {
                    p.motors_told = true;
                    info!("codemod rig: actor {actor:08X}: {set} of {} motor targets set (the others' bodies are not powered or their joints have no frames to turn)", targets.len());
                }
            }
            RigCommand::Impulse { actor, body, point, impulse } => {
                if let Some(p) = rigs.rigs.get_mut(&actor) {
                    phys.world.ragdoll_impulse(actor, usize::from(body), point, impulse);
                    p.last_root_vel = None;
                }
            }
            RigCommand::HitReactions { actor, engine } => {
                if let Some(p) = rigs.rigs.get_mut(&actor) {
                    p.engine_reactions = engine;
                }
            }
            RigCommand::DeathHold { actor, seconds } => {
                if let Some(p) = rigs.rigs.get_mut(&actor) {
                    if p.death_hold != seconds {
                        info!("codemod rig: actor {actor:08X}: a killing hit leaves the rig the mod's for {seconds:.1} s");
                    }
                    p.death_hold = seconds;
                }
            }
        }
    }
    // Kinematic bodies to their bones; the states for the mods; who is stunned.
    frame.stunned.clear();
    frame.rising.clear();
    frame.own_reactions = rigs.rigs.iter().filter(|(_, p)| !p.engine_reactions).map(|(&id, _)| id).collect();
    frame.death_holds = rigs.rigs.iter().filter(|(_, p)| p.death_hold > 0.0).map(|(&id, p)| (id, p.death_hold)).collect();
    let gravity = phys.world.params.gravity;
    for (&id, p) in &mut rigs.rigs {
        for (i, &b) in p.corpse.body_bones().iter().enumerate() {
            if p.modes.get(i) != Some(&BodyMode::Kinematic) {
                continue;
            }
            if let Some(g) = p.rig.nodes.get(b).and_then(|&e| globals.get(e).ok()) {
                phys.world.set_ragdoll_kinematic_pose(id, i, &game_iso(&g.affine()));
            }
        }
        p.since_stunned = if p.stunned() { 0.0 } else { (p.since_stunned + dt).min(RISE_GRACE) };
        if p.since_stunned < RISE_GRACE {
            frame.rising.insert(id);
        }
        if p.stunned() {
            frame.stunned.insert(id);
            let root = phys.world.ragdoll_nodes(id).and_then(|n| n.get(p.root).copied().flatten());
            if let (Some(last), Some(now)) = (p.last_root_vel, root) {
                let speed = impact_speed(last, now.linvel, gravity, dt);
                let height = impact_height(speed, gravity);
                if let Some(fell) = fell.as_deref_mut().filter(|_| height > 0.0 && dt > 0.0) {
                    if speed > IMPACT_LOG_SPEED {
                        info!("codemod rig: actor {id:08X} hits at {speed:.0} units/s (a fall of {height:.0} units)");
                    }
                    fell.write(nvf_play::falls::Fell { actor: fnv_sim::FormId(id), height, air_time: 0.0, feet: now.translation });
                }
            }
            p.last_root_vel = root.map(|r| r.linvel);
        } else {
            p.last_root_vel = None;
        }
        if let (Some(b), Some(nodes)) = (bridge.as_deref(), phys.world.ragdoll_nodes(id)) {
            let spins = phys.world.ragdoll_spins(id).unwrap_or_default();
            b.set_rig_body_states(id, body_states(&nodes, &spins));
            if let Some((center, velocity, mass)) = phys.world.ragdoll_mass_center(id) {
                let contacts = phys.world.ragdoll_touches(id).into_iter().filter_map(rig_contact).collect();
                b.set_rig_balance(id, RigBalance { center, velocity, mass, contacts });
            }
        }
    }
}

/// A body's touch as a mod reads it (none past the 65 535th body).
fn rig_contact(t: fnv_phys::RigTouch) -> Option<RigContact> {
    Some(RigContact { body: u16::try_from(t.body).ok()?, point: t.point, normal: t.normal, impulse: t.impulse, other: t.other })
}

/// The published state of each built body.
pub(crate) fn body_states(nodes: &[Option<fnv_phys::BodyState>], spins: &[Option<[f32; 3]>]) -> Vec<RigBodyState> {
    nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let n = n.as_ref()?;
            Some(RigBodyState {
                body: u16::try_from(i).ok()?,
                pos: n.translation,
                rot: quat_of(&n.rotation),
                lin_vel: n.linvel,
                ang_vel: spins.get(i).copied().flatten().unwrap_or([0.0; 3]),
            })
        })
        .collect()
}

/// The root body is the animation's again: the character stands under it.
fn stand_up(phys: &mut PhysState, player: Option<&mut Player>, actor: u32, root: usize) {
    let Some(pelvis) = phys.world.ragdoll_nodes(actor).and_then(|n| n.get(root).copied().flatten()).map(|b| b.translation) else { return };
    let Some(ground) = phys.ground_below(pelvis, 0.0, 256.0) else { return };
    let spot = [pelvis[0], pelvis[1], ground.point[2]];
    if actor == PLAYER {
        let Some(player) = player else { return };
        phys.place_player(spot, 32.0, 64.0);
        player.feet = phys.player.as_ref().map_or(spot, |c| c.feet);
    } else if let Ok(feet) = phys.npc_spot(actor, spot) {
        phys.place_npc(actor, feet);
    }
    info!("codemod rig: actor {actor:08X} stands up at ({:.0}, {:.0}, {:.0})", spot[0], spot[1], spot[2]);
}

/// Bones of bodies that are not kinematic, where the bodies are drawn; bones
/// of bodies just set kinematic eased from there into the pose ([`EASE_BACK`]).
pub(crate) fn pose_rigs(mut rigs: ResMut<PoweredRigs>, time: Res<Time>, phys: Res<PhysState>, globals: Query<&GlobalTransform>, mut transforms: Query<&mut Transform>, parents: Query<&ChildOf>) {
    let dt = time.delta_secs();
    for (&id, p) in &mut rigs.rigs {
        ease_back(p, dt, &mut transforms, &parents);
        if p.modes.iter().all(|m| *m == BodyMode::Kinematic) {
            continue;
        }
        let Some(mut bodies) = phys.world.drawn_ragdoll_nodes(id, phys.draw_alpha()) else { continue };
        for (i, b) in bodies.iter_mut().enumerate() {
            if p.modes.get(i) == Some(&BodyMode::Kinematic) {
                *b = None;
            }
        }
        write_bones(&p.rig, &p.corpse, &bodies, &globals, &mut transforms);
        // Where physics drew each bone, in the world: an ease back starts there.
        p.ease.resize(p.modes.len(), (0.0, None));
        let world = rig_world(&p.rig, &transforms, &parents);
        for (bone, body) in p.corpse.body_of.iter().enumerate() {
            let Some(b) = *body else { continue };
            if p.modes.get(b).is_some_and(|m| *m != BodyMode::Kinematic) {
                p.ease[b].1 = world.get(bone).copied();
            }
        }
    }
}

/// An entity's world transform from the local transforms up its parents, as
/// this frame's propagation will make it (`GlobalTransform` is the last
/// frame's until then).
fn world_now(entity: Entity, transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>) -> bevy::math::Affine3A {
    let mut world = bevy::math::Affine3A::IDENTITY;
    let mut at = Some(entity);
    for _ in 0..128 {
        let Some(e) = at else { break };
        if let Ok(t) = transforms.get(e) {
            world = t.compute_affine() * world;
        }
        at = parents.get(e).ok().map(ChildOf::parent);
    }
    world
}

/// Each bone of the rig in the world, from this frame's local transforms.
fn rig_world(rig: &ActorRig, transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>) -> Vec<bevy::math::Affine3A> {
    let n = rig.nodes.len().min(rig.skel.parents.len());
    let mut world = Vec::with_capacity(n);
    if n == 0 {
        return world;
    }
    world.push(world_now(rig.nodes[0], transforms, parents));
    for i in 1..n {
        let parent = world[rig.skel.parents[i].filter(|&p| p < i).unwrap_or(0)];
        world.push(parent * transforms.get(rig.nodes[i]).map_or(bevy::math::Affine3A::IDENTITY, |t| t.compute_affine()));
    }
    world
}

/// Blend the bones of bodies easing back from where physics left them, in
/// the world, toward the animated pose already in their transforms: the
/// start is turned into each bone's parent as it stands this frame.
fn ease_back(p: &mut Powered, dt: f32, transforms: &mut Query<&mut Transform>, parents: &Query<&ChildOf>) {
    let easing = |b: usize| matches!((p.ease.get(b), p.modes.get(b)), (Some(&(left, Some(_))), Some(BodyMode::Kinematic)) if left > 0.0);
    if p.corpse.body_of.iter().flatten().any(|&b| easing(b)) {
        let n = p.rig.nodes.len().min(p.rig.skel.parents.len());
        let mut world: Vec<bevy::math::Affine3A> = Vec::with_capacity(n);
        for i in 0..n {
            let parent = if i == 0 {
                let node = p.rig.nodes[0];
                let local = transforms.get(node).map_or(bevy::math::Affine3A::IDENTITY, |t| t.compute_affine());
                world_now(node, transforms, parents) * local.inverse()
            } else {
                world[p.rig.skel.parents[i].filter(|&q| q < i).unwrap_or(0)]
            };
            let body = p.corpse.body_of.get(i).copied().flatten().filter(|&b| easing(b));
            if let (Some(b), Ok(mut t)) = (body, transforms.get_mut(p.rig.nodes[i])) {
                let (left, from) = (p.ease[b].0, p.ease[b].1.unwrap_or_default());
                let (_, rotation, translation) = (parent.inverse() * from).to_scale_rotation_translation();
                if rotation.is_finite() && translation.is_finite() {
                    let w = ease_weight(left);
                    t.rotation = t.rotation.slerp(rotation.normalize(), w).normalize();
                    t.translation = t.translation.lerp(translation, w);
                }
            }
            world.push(parent * transforms.get(p.rig.nodes[i]).map_or(bevy::math::Affine3A::IDENTITY, |t| t.compute_affine()));
        }
    }
    for e in &mut p.ease {
        e.0 = (e.0 - dt).max(0.0);
    }
}

/// How much of physics' pose a bone easing back still shows with `left`
/// seconds to go: 1 at the start, 0 at the end, smoothly.
fn ease_weight(left: f32) -> f32 {
    let t = (left / EASE_BACK).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ragdoll(names: &[&str], joints: &[(usize, usize)]) -> RigInfo {
        layout(names.iter().map(|n| (*n).to_owned()).collect(), joints)
    }

    #[test]
    fn the_layout_follows_the_joints_and_the_pelvis_is_the_root() {
        let r = ragdoll(&["Bip01 Spine", "Bip01 Pelvis", "Bip01 Head"], &[(0, 1), (2, 0)]);
        let l = r;
        assert_eq!(l.bodies, vec!["Bip01 Spine", "Bip01 Pelvis", "Bip01 Head"]);
        assert_eq!(l.parents, vec![1, -1, 0]);
        assert_eq!(root_body(&l), 1);
        let loose = ragdoll(&["A", "B"], &[(1, 0)]);
        assert_eq!(root_body(&loose), 0, "no pelvis: the first without a parent");
    }

    #[test]
    fn rotations_become_quaternions_in_game_space() {
        // 90° about +Z, row-major: x → y.
        let r = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let q = quat_of(&r);
        let v = Quat::from_array(q) * Vec3::X;
        assert!((v - Vec3::Y).length() < 1e-5, "{v:?}");
        let states = body_states(
            &[None, Some(fnv_phys::BodyState { translation: [1.0, 2.0, 3.0], rotation: r, linvel: [4.0, 0.0, 0.0], sleeping: false })],
            &[None, Some([0.0, 0.0, 2.0])],
        );
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].body, 1);
        assert_eq!(states[0].ang_vel, [0.0, 0.0, 2.0]);
    }

    #[test]
    fn a_bone_eases_back_from_physics_smoothly() {
        assert_eq!(ease_weight(EASE_BACK), 1.0);
        assert_eq!(ease_weight(0.0), 0.0);
        let half = ease_weight(EASE_BACK * 0.5);
        assert!((half - 0.5).abs() < 1e-6, "{half}");
        assert!(ease_weight(EASE_BACK * 0.9) > ease_weight(EASE_BACK * 0.1));
    }

    #[test]
    fn stunned_follows_the_root_body() {
        let mut p = Powered { rig: test_rig(), corpse: Corpse::default(), modes: vec![BodyMode::Kinematic; 3], root: 1, engine_reactions: true, death_hold: 0.0, last_root_vel: None, motors_told: false, ease: Vec::new(), since_stunned: RISE_GRACE };
        assert!(!p.stunned());
        p.modes[0] = BodyMode::Powered;
        assert!(!p.stunned(), "an arm powered: still on its feet");
        p.modes[1] = BodyMode::Limp;
        assert!(p.stunned());
    }

    #[test]
    fn impacts_are_the_speed_lost_beyond_gravity() {
        let g = 685.0;
        let dt = 1.0 / 60.0;
        // Falling freely: no impact.
        let falling = [0.0, 0.0, -500.0];
        let next = [0.0, 0.0, -500.0 - g * dt];
        assert_eq!(impact_speed(falling, next, g, dt), 0.0);
        // Stopped by the ground: the speed it had, gravity's share added.
        let hit = impact_speed(falling, [0.0; 3], g, dt);
        assert!((hit - (500.0 + g * dt)).abs() < 1e-3, "{hit}");
        // Pushed faster sideways: no impact.
        assert_eq!(impact_speed([100.0, 0.0, 0.0], [400.0, 0.0, -g * dt], g, dt), 0.0);
        // A wall: the sideways speed lost.
        let wall = impact_speed([900.0, 0.0, 0.0], [0.0, 0.0, -g * dt], g, dt);
        assert!((wall - 900.0).abs() < 1e-3, "{wall}");
        // The fall that lands at that speed: v²/2g; 600 units (fJumpFallHeightMin) at about 907.
        assert!((impact_height((2.0 * g * 600.0f32).sqrt(), g) - 600.0).abs() < 1e-2);
        assert_eq!(impact_height(900.0, 0.0), 0.0);
    }

    fn test_rig() -> ActorRig {
        ActorRig {
            reference: 7,
            base: 0,
            body: 0,
            skeleton: String::new(),
            skel: std::sync::Arc::new(Default::default()),
            nodes: Vec::new(),
            base_scale: 1.0,
        }
    }
}
