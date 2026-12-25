//! Render-stage adapter for code mods (code-mods.md, sections 8.11 and 9.1).

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    ptr::NonNull,
    sync::{Arc, Mutex},
    time::Duration,
};

use bevy::{
    ecs::{
        entity::{EntityHashMap, EntityHashSet},
        lifecycle::HookContext,
        world::DeferredWorld,
    },
    prelude::*,
};
use fnv_sim::FormId;
use nvf_assets::{
    NifExtraData,
    actor::{LiveSkeleton, PartUse, SpawnedActor},
    bone_overrides::{BoneOverridePlugin, BoneOverrideSystems, BoneOverrides},
};
use nvf_play::codemods::host_api::{
    BoneRotation, BoneTransform, ErrorCode, GuestError, Host, NifDataHost, RaycastHit,
    VisualBonesHost, VisualSkeletonView, VisualVec3, WorldQueryHost,
};
use nvf_play::{
    DrawOnly, PlayerCamera, control::PlayerControl, phys::PhysState, script::ScriptState, space,
};

use crate::{limbs::ActorRig, player_body::PlayerBody, ragdoll::Corpse, sky::SkyState};

const PLAYER: u32 = FormId::PLAYER_REF.0;

#[derive(Resource)]
pub(crate) struct VisualRuntime {
    adapter: Adapter,
    order: HashMap<String, usize>,
    budget: Duration,
    host: Option<Arc<Mutex<Host>>>,
}

impl VisualRuntime {
    /// The load order after developer mode's refresh (#8186).
    pub(crate) fn set_order(&mut self, ids: &[String]) {
        self.order = ids.iter().cloned().enumerate().map(|(i, id)| (id, i)).collect();
    }
}

pub(crate) fn install(app: &mut App, launch: &mut nvf_play::codemods::Launch) {
    let Some((ordered_ids, budget)) = launch.visual_plan() else {
        return;
    };
    let adapter = Adapter::default();
    let order = ordered_ids
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();
    launch.set_visual_host(Arc::new(adapter.clone()));
    // The 0.4 motion plugin may have added it already.
    if !app.is_plugin_added::<BoneOverridePlugin>() {
        app.add_plugins(BoneOverridePlugin);
    }
    install_systems(
        app,
        VisualRuntime {
            adapter,
            order,
            budget,
            host: None,
        },
    );
    #[cfg(any(test, debug_assertions, feature = "dev-aids"))]
    cape_probe::install(app);
}

fn install_systems(app: &mut App, runtime: VisualRuntime) {
    app.insert_resource(runtime)
        .init_resource::<VisualActors>()
        .init_resource::<ModelIndex>()
        .init_resource::<BaseGlobals>()
        .add_systems(PreUpdate, restore_base_globals)
        .add_systems(
            PostUpdate,
            prepare_frame
                .after(crate::nif_mirror::MirrorSystems)
                .in_set(BoneOverrideSystems::BeforeRecord),
        )
        .add_systems(PostUpdate, visual_frame.in_set(BoneOverrideSystems::Visual));
}

#[derive(Resource, Default)]
struct VisualActors {
    by_ref: HashMap<u32, Entity>,
    next: HashMap<u32, Entity>,
    camera: Option<Entity>,
}

type LiveRigs<'w, 's> =
    Query<'w, 's, (Entity, &'static ActorRig), (With<LiveSkeleton>, Without<DrawOnly>)>;

fn prepare_frame(
    mut runtime: ResMut<VisualRuntime>,
    script: Option<Res<ScriptState>>,
    rigs: LiveRigs,
    player: (Option<Res<PlayerBody>>, Query<Entity, With<PlayerCamera>>),
    skeletons: Query<(), With<LiveSkeleton>>,
    mut actors: ResMut<VisualActors>,
    poses: (ResMut<BoneOverrides>, ResMut<BaseGlobals>),
) {
    let (mut overrides, mut globals) = poses;
    let host = script.as_deref().and_then(nvf_play::codemods::visual_host);

    runtime.host = host.filter(|host| {
        let host = host.lock().unwrap();
        runtime.order.keys().any(|id| host.visual_active(id))
    });
    runtime.adapter.clear_stopped(&mut overrides);
    if runtime.host.is_none() {
        for (_, root) in actors.by_ref.drain() {
            overrides.clear_actor(root);
        }
        actors.next.clear();
        actors.camera = None;
        globals.touched.clear();
        return;
    }

    actors.next.clear();
    actors
        .next
        .extend(rigs.iter().map(|(root, rig)| (rig.reference, root)));
    if let Some(root) = player
        .0
        .as_deref()
        .and_then(PlayerBody::third_person_root)
        .filter(|&root| skeletons.contains(root))
    {
        actors.next.insert(PLAYER, root);
    }
    actors.camera = player.1.single().ok();

    let VisualActors { by_ref, next, .. } = &mut *actors;
    for (&reference, &root) in by_ref.iter() {
        if next.get(&reference) != Some(&root) {
            overrides.clear_actor(root);
        }
    }
    for (&reference, &root) in next.iter() {
        if by_ref.get(&reference) != Some(&root) {
            overrides.track_actor(root);
        }
    }
    std::mem::swap(by_ref, next);
}

fn visual_frame(world: &mut World) {
    let runtime = world.resource::<VisualRuntime>();
    let Some(host) = runtime.host.clone() else {
        return;
    };
    let adapter = runtime.adapter.clone();
    let budget = runtime.budget;
    if let Some(dt) = world
        .get_resource::<Time>()
        .map(Time::delta_secs)
        .filter(|dt| *dt > 0.0)
    {
        adapter.with_frame(world, || {
            if let Err(error) = host.lock().unwrap().visual_frame(dt, budget) {
                error!("codemod[host]: visual frame: {error:#}");
            }
        });
        adapter.clear_stopped(&mut world.resource_mut::<BoneOverrides>());
    }
    world.resource_scope(snapshot_base_globals);
}

// MirrorSystems publishes previous-frame global bounds as well as current
// local channels. Keep the unoverlaid globals for the previous frame so its
// bounds never read the rendered cape or descendants moved through inheritance.
#[derive(Resource, Default)]
pub(crate) struct BaseGlobals {
    touched: EntityHashSet,
    prior: EntityHashMap<GlobalTransform>,
    pending: Vec<(Entity, GlobalTransform)>,
}

impl BaseGlobals {
    pub(crate) fn get(&self, entity: Entity) -> Option<&GlobalTransform> {
        self.prior.get(&entity)
    }
}

fn live_global(world: &World, mut node: Entity) -> Option<GlobalTransform> {
    let mut global = GlobalTransform::from(*world.get::<Transform>(node)?);
    while let Some(parent) = world.get::<ChildOf>(node).map(ChildOf::parent) {
        global = GlobalTransform::from(*world.get::<Transform>(parent)?) * global;
        node = parent;
    }
    Some(global)
}

fn snapshot_base_globals(world: &mut World, mut globals: Mut<BaseGlobals>) {
    let BaseGlobals {
        touched,
        prior,
        pending,
    } = &mut *globals;
    touched.retain(|&entity| world.get_entity(entity).is_ok());
    for &root in touched.iter() {
        if prior.contains_key(&root) {
            continue;
        }
        if let Some(global) = live_global(world, root) {
            pending.push((root, global));
        }
        while let Some((entity, global)) = pending.pop() {
            prior.insert(entity, global);
            for &child in world.get::<Children>(entity).into_iter().flatten() {
                if let Some(&local) = world.get::<Transform>(child) {
                    pending.push((child, global.mul_transform(local)));
                }
            }
        }
    }
}

fn restore_base_globals(
    mut globals: ResMut<BaseGlobals>,
    mut transforms: Query<&mut GlobalTransform>,
) {
    for (entity, base) in globals.prior.drain() {
        if let Ok(mut transform) = transforms.get_mut(entity) {
            transform.set_if_neq(base);
        }
    }
}

#[derive(Clone, Default)]
struct Adapter {
    stopped: Arc<Mutex<Vec<String>>>,
}

struct RenderFrame {
    adapter: Adapter,
    world: NonNull<World>,
}

thread_local! {
    static FRAME: RefCell<Option<RenderFrame>> = const { RefCell::new(None) };
}

struct EndFrame;

impl Drop for EndFrame {
    fn drop(&mut self) {
        FRAME.with(|frame| frame.borrow_mut().take());
    }
}

impl Adapter {
    fn with_frame(&self, world: &mut World, call: impl FnOnce()) {
        FRAME.with(|frame| {
            let mut frame = frame.borrow_mut();
            assert!(frame.is_none(), "nested code mod visual frame");
            *frame = Some(RenderFrame {
                adapter: self.clone(),
                world: NonNull::from(world),
            });
        });
        let _end = EndFrame;
        call();
    }

    fn with_world<T>(&self, call: impl FnOnce(&mut World) -> Option<T>) -> Option<T> {
        FRAME.with(|frame| {
            // A mutable TLS borrow prevents a nested callback while World is borrowed.
            let mut frame = frame.try_borrow_mut().ok()?;
            let frame = frame
                .as_mut()
                .filter(|frame| Arc::ptr_eq(&self.stopped, &frame.adapter.stopped))?;
            // SAFETY: with_frame holds exclusive access to this World for the
            // synchronous guest call. It clears the same thread's slot on unwind.
            // Every borrow ends here, and neither guests nor skeleton handles
            // can retain a Rust reference into the world.
            call(unsafe { frame.world.as_mut() })
        })
    }

    fn clear_stopped(&self, overrides: &mut BoneOverrides) {
        for id in self.stopped.lock().unwrap().drain(..) {
            overrides.clear_mod(&id);
        }
    }
}

fn actor_root(world: &World, actor: u32) -> Option<Entity> {
    world.resource::<VisualActors>().by_ref.get(&actor).copied()
}

struct SkeletonView {
    adapter: Adapter,
    root: Entity,
}

impl SkeletonView {
    fn read<T>(&self, read: impl FnOnce(&LiveSkeleton) -> Option<T>) -> Option<T> {
        self.adapter
            .with_world(|world| read(world.get::<LiveSkeleton>(self.root)?))
    }
}

impl VisualSkeletonView for SkeletonView {
    fn bone(&self, name: &str) -> Option<u32> {
        self.read(|skel| skel.bone(name))
    }

    fn bone_names(&self) -> Vec<String> {
        self.read(|skel| Some(skel.bone_names().map(str::to_owned).collect()))
            .unwrap_or_default()
    }

    fn parent(&self, bone: u32) -> Option<u32> {
        self.read(|skel| skel.parent(bone))
    }

    fn local_transform(&self, bone: u32) -> Option<BoneTransform> {
        self.adapter.with_world(|world| {
            let pose = world
                .resource::<BoneOverrides>()
                .local_transform(self.root, bone)?;
            Some(wit_pose(pose))
        })
    }

    fn world_transform(&self, bone: u32) -> Option<BoneTransform> {
        self.adapter.with_world(|world| {
            let mut pose = world
                .resource::<BoneOverrides>()
                .world_transform(self.root, bone)?;
            // WorldRoot maps game Z-up to Bevy Y-up. Local bone channels are
            // already in their parent's NIF axes and require no conversion.
            pose.translation = Vec3::from(space::to_game(pose.translation));
            pose.rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2) * pose.rotation;
            Some(wit_pose(pose))
        })
    }
}

fn wit_vec(v: Vec3) -> VisualVec3 {
    VisualVec3 {
        x: v.x,
        y: v.y,
        z: v.z,
    }
}

fn wit_pose(pose: Transform) -> BoneTransform {
    let [x, y, z, w] = pose.rotation.to_array();
    BoneTransform {
        translation: wit_vec(pose.translation),
        rotation: BoneRotation { x, y, z, w },
        scale: pose.scale.x,
    }
}

impl VisualBonesHost for Adapter {
    fn skeleton_of(&self, actor: u32) -> Result<Box<dyn VisualSkeletonView>, GuestError> {
        let root = self
            .with_world(|world| actor_root(world, actor))
            .ok_or_else(|| GuestError {
                code: ErrorCode::NotLoaded,
                message: "actor has no loaded skeleton".into(),
            })?;
        Ok(Box::new(SkeletonView {
            adapter: self.clone(),
            root,
        }))
    }

    fn velocity(&self, actor: u32) -> VisualVec3 {
        wit_vec(
            self.with_world(|world| {
                let phys = world.get_resource::<PhysState>()?;
                let character = if actor == PLAYER {
                    phys.player.as_ref()?
                } else {
                    &phys.npcs.get(&actor)?.ch
                };
                Some(Vec3::new(
                    character.velocity[0],
                    character.velocity[1],
                    character.vertical_speed,
                ))
            })
            .unwrap_or_default(),
        )
    }

    fn is_first_person(&self, actor: u32) -> bool {
        actor == PLAYER
            && self
                .with_world(|world| {
                    Some(!world.get_resource::<PlayerControl>()?.third_person_view())
                })
                .unwrap_or(false)
    }

    fn camera_distance(&self, actor: u32) -> f32 {
        self.with_world(|world| {
            let actor = world
                .resource::<BoneOverrides>()
                .world_transform(actor_root(world, actor)?, 0)?;
            let camera = world.resource::<VisualActors>().camera?;
            Some(
                live_global(world, camera)?
                    .translation()
                    .distance(actor.translation),
            )
        })
        .unwrap_or(f32::INFINITY)
    }

    fn is_ragdolled(&self, actor: u32) -> bool {
        self.with_world(|world| Some(world.get::<Corpse>(actor_root(world, actor)?).is_some()))
            .unwrap_or(false)
    }

    fn set_local_override(&self, mod_id: &str, actor: u32, bone: u32, transform: BoneTransform) {
        self.with_world(|world| {
            let root = actor_root(world, actor)?;
            let order = *world.resource::<VisualRuntime>().order.get(mod_id)?;
            let entity = world.get::<LiveSkeleton>(root)?.get(bone)?.entity;
            world.resource_mut::<BaseGlobals>().touched.insert(entity);
            let t = transform.translation;
            let q = transform.rotation;
            world.resource_mut::<BoneOverrides>().set_local_override(
                mod_id,
                order,
                root,
                bone,
                Transform {
                    translation: Vec3::new(t.x, t.y, t.z),
                    rotation: Quat::from_xyzw(q.x, q.y, q.z, q.w),
                    scale: Vec3::splat(transform.scale),
                },
            );
            Some(())
        });
    }

    fn clear_override(&self, mod_id: &str, actor: u32, bone: u32) {
        self.with_world(|world| {
            let root = actor_root(world, actor)?;
            world
                .resource_mut::<BoneOverrides>()
                .clear_override(mod_id, root, bone);
            Some(())
        });
    }

    fn clear_mod_overrides(&self, mod_id: &str) {
        self.stopped.lock().unwrap().push(mod_id.to_owned());
    }
}

#[derive(Component)]
#[component(on_add = add_model, on_remove = remove_model)]
pub(crate) struct ModelExtras {
    reference: u32,
    worn_form: Option<u32>,
    data: Arc<NifExtraData>,
}

impl ModelExtras {
    pub(crate) fn placed(reference: u32, data: &Arc<NifExtraData>) -> Self {
        Self {
            reference,
            worn_form: None,
            data: Arc::clone(data),
        }
    }
}

pub(crate) fn worn_model_extras(
    commands: &mut Commands,
    actor: &SpawnedActor,
    reference: u32,
    uses: &[PartUse],
    form: impl Fn(usize) -> Option<FormId>,
) {
    for (&entity, &part) in actor.drawn.iter().zip(&actor.part_of) {
        if let Some(form) = form(part) {
            commands.entity(entity).insert(ModelExtras {
                reference,
                worn_form: Some(form.0),
                data: Arc::clone(&uses[part].part.extra_data),
            });
        }
    }
}

#[derive(Resource, Default)]
struct ModelIndex(HashMap<u32, BTreeSet<Entity>>);

fn index_model(mut world: DeferredWorld, context: HookContext, add: bool) {
    let Some(model) = world.get::<ModelExtras>(context.entity) else {
        return;
    };
    let ids = [Some(model.reference), model.worn_form];
    let Some(mut index) = world.get_resource_mut::<ModelIndex>() else {
        return;
    };
    for id in ids.into_iter().flatten() {
        if add {
            index.0.entry(id).or_default().insert(context.entity);
        } else if let Some(entities) = index.0.get_mut(&id) {
            entities.remove(&context.entity);
            if entities.is_empty() {
                index.0.remove(&id);
            }
        }
    }
}

fn add_model(world: DeferredWorld, context: HookContext) {
    index_model(world, context, true);
}

fn remove_model(world: DeferredWorld, context: HookContext) {
    index_model(world, context, false);
}

impl Adapter {
    fn extra<T>(&self, id: u32, read: impl Fn(&NifExtraData) -> Option<T>) -> Option<T> {
        self.with_world(|world| {
            world
                .resource::<ModelIndex>()
                .0
                .get(&id)?
                .iter()
                .find_map(|&entity| {
                    let model = world.get::<ModelExtras>(entity)?;
                    read(&model.data)
                })
        })
    }
}

impl NifDataHost for Adapter {
    fn string_data(&self, model: u32, node: Option<&str>, name: &str) -> Option<String> {
        self.extra(model, |data| {
            data.string_data(node, name).map(str::to_owned)
        })
    }

    fn float_data(&self, model: u32, node: Option<&str>, name: &str) -> Option<f32> {
        self.extra(model, |data| data.float_data(node, name))
    }

    fn int_data(&self, model: u32, node: Option<&str>, name: &str) -> Option<i32> {
        self.extra(model, |data| data.int_data(node, name))
    }
}

impl WorldQueryHost for Adapter {
    fn raycast(&self, from: VisualVec3, to: VisualVec3) -> Option<RaycastHit> {
        self.with_world(|world| {
            let mut phys = world.get_resource_mut::<PhysState>()?;
            let origin = Vec3::new(from.x, from.y, from.z);
            let delta = Vec3::new(to.x, to.y, to.z) - origin;
            let filter = fnv_phys::Filter {
                no_actors: true,
                no_dynamic: true,
                ..default()
            };
            let distance = delta.length();
            if !distance.is_finite() || distance == 0.0 {
                return None;
            }
            let is_static = |phys: &PhysState, hit: &fnv_phys::RayHit| match hit.owner {
                fnv_phys::Owner::Ref {
                    form_id, object, ..
                } => !phys.world.ref_object_keyframed(form_id, object),
                fnv_phys::Owner::Terrain { .. } => true,
                _ => false,
            };
            let mut hit = phys.ray(
                origin.to_array(),
                delta.to_array(),
                distance,
                filter.clone(),
            )?;
            if !is_static(&phys, &hit) {
                hit = phys
                    .ray_all(origin.to_array(), delta.to_array(), distance, filter)
                    .into_iter()
                    .find(|hit| is_static(&phys, hit))?;
            }
            Some(RaycastHit {
                point: wit_vec(Vec3::from(hit.point)),
                normal: wit_vec(Vec3::from(hit.normal)),
                distance: hit.distance,
            })
        })
    }

    fn wind(&self) -> VisualVec3 {
        wit_vec(
            self.with_world(|world| {
                let sky = world.get_resource::<SkyState>()?;
                // The game's weather fade, as the weather snapshot (#5492).
                let wind = crate::wind_dust::game_wind_velocity(sky)?;
                Some(Vec3::new(wind.x, -wind.y, 0.0))
            })
            .unwrap_or_default(),
        )
    }

    fn water_height_at(&self, point: VisualVec3) -> Option<f32> {
        self.with_world(|world| {
            world
                .get_resource::<PhysState>()?
                .world
                .water_surface_for([point.x, point.y, point.z])
        })
    }
}

#[cfg(any(test, debug_assertions, feature = "dev-aids"))]
mod cape_probe;
#[cfg(test)]
mod tests;
