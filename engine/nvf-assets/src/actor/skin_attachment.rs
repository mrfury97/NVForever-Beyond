//! Skin joints supplied by a worn part's NIF. Each part owns its own extra bones.

use super::{PartShape, PreparedPart, PreparedSkeleton};
use bevy::{
    ecs::{lifecycle::HookContext, world::DeferredWorld},
    prelude::*,
};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone)]
pub struct PreparedSkinNode {
    pub name: Option<String>,
    pub parent_block: Option<usize>,
    /// A placeholder matching a base bone needs no usable part-local bind pose.
    pub local: Option<Transform>,
}

#[derive(Debug)]
pub struct LiveBone {
    pub name: Option<String>,
    pub entity: Entity,
    pub parent: Option<u32>,
    pub bind: Transform,
}

/// Attached to the actor's skeleton root. Base indices match [`PreparedSkeleton`];
/// removed part indices are retired so a stale index cannot address a new outfit.
#[derive(Component, Debug)]
pub struct LiveSkeleton {
    base: Vec<LiveBone>,
    extra: BTreeMap<u32, LiveBone>,
    next_index: u32,
    parts: HashMap<Entity, WornBones>,
}

#[derive(Debug)]
struct WornBones {
    owners: usize,
    indices: Vec<u32>,
    roots: Vec<Entity>,
}

impl LiveSkeleton {
    pub(super) fn new(skel: &PreparedSkeleton, nodes: &[Entity]) -> Self {
        let base = nodes
            .iter()
            .enumerate()
            .map(|(i, &entity)| LiveBone {
                name: skel.names.get(i).cloned().flatten(),
                entity,
                parent: (i > 0).then(|| skel.parents.get(i).copied().flatten().unwrap_or(0) as u32),
                bind: skel.locals[i],
            })
            .collect();
        Self {
            base,
            extra: BTreeMap::new(),
            next_index: nodes.len() as u32,
            parts: HashMap::new(),
        }
    }

    pub fn bones(&self) -> impl Iterator<Item = (u32, &LiveBone)> {
        self.base
            .iter()
            .enumerate()
            .map(|(i, bone)| (i as u32, bone))
            .chain(self.extra.iter().map(|(&i, bone)| (i, bone)))
    }

    /// A base bone takes precedence over part bones. Duplicate part names resolve
    /// to the first attached instance here; skinning uses each joint's block identity.
    pub fn bone(&self, name: &str) -> Option<u32> {
        self.bones()
            .find_map(|(i, b)| (b.name.as_deref() == Some(name)).then_some(i))
    }

    /// Names in index order, omitting unnamed and removed bones.
    pub fn bone_names(&self) -> impl Iterator<Item = &str> {
        self.bones().filter_map(|(_, b)| b.name.as_deref())
    }

    pub fn get(&self, index: u32) -> Option<&LiveBone> {
        self.base
            .get(index as usize)
            .or_else(|| self.extra.get(&index))
    }

    pub fn parent(&self, index: u32) -> Option<u32> {
        self.get(index)?.parent
    }

    /// A count that changes whenever bones are attached: with the number of bones, it
    /// tells one set of attached bones from another of the same size.
    pub fn generation(&self) -> u32 {
        self.next_index
    }

    fn attach(&mut self, key: Entity, bones: Vec<(Entity, LiveBone)>, owners: usize) {
        let mut part = WornBones {
            owners,
            indices: Vec::with_capacity(bones.len()),
            roots: Vec::new(),
        };
        let mut indices = HashMap::new();
        for (parent, mut bone) in bones {
            bone.parent = indices.get(&parent).copied().or_else(|| {
                part.roots.push(bone.entity);
                self.base
                    .iter()
                    .position(|b| b.entity == parent)
                    .map(|i| i as u32)
            });
            let index = self.next_index;
            self.next_index += 1;
            indices.insert(bone.entity, index);
            self.extra.insert(index, bone);
            part.indices.push(index);
        }
        self.parts.insert(key, part);
    }

    fn remove_owner(&mut self, key: Entity) -> Option<Vec<Entity>> {
        let part = self.parts.get_mut(&key)?;
        part.owners -= 1;
        if part.owners != 0 {
            return None;
        }
        let part = self.parts.remove(&key)?;
        for index in part.indices {
            self.extra.remove(&index);
        }
        Some(part.roots)
    }
}

/// Register a held model's nodes on an actor's skeleton (the weapon in hand, the
/// Animator's extra nodes: `##Slide`, `##Crank`; #8910), so whatever reads the
/// skeleton by name or index (code mods' `visual-bones`, bone overrides) finds them
/// after the skeleton's own bones and any worn part's. Each entry is the node's parent
/// entity and the node; list parents before their children. A parent that is not an
/// earlier entry must be a base bone, else the node becomes a root without a parent.
/// `holder` is the model's top entity: when it is despawned the nodes are dropped
/// again (and their indices retired), while the entities themselves go with it.
pub fn attach_held_nodes(
    commands: &mut Commands,
    actor: Entity,
    holder: Entity,
    bones: Vec<(Entity, LiveBone)>,
) {
    if bones.is_empty() {
        return;
    }
    commands.entity(holder).insert(HeldNodesOwner { actor });
    commands.queue(move |world: &mut World| {
        if let Some(mut skeleton) = world.get_mut::<LiveSkeleton>(actor) {
            skeleton.attach(holder, bones, 1);
        }
    });
}

#[derive(Component)]
#[component(on_remove = remove_held_owner)]
struct HeldNodesOwner {
    actor: Entity,
}

fn remove_held_owner(mut world: DeferredWorld, ctx: HookContext) {
    let Some(&HeldNodesOwner { actor }) = world.get::<HeldNodesOwner>(ctx.entity) else {
        return;
    };
    let holder = ctx.entity;
    world.commands().queue(move |world: &mut World| {
        if let Some(mut skeleton) = world.get_mut::<LiveSkeleton>(actor) {
            // The holder's despawn takes the node entities with it.
            skeleton.remove_owner(holder);
        }
    });
}

// Outfit replacement already despawns a part's meshes. Keep the hierarchy alive
// until its last skinned mesh (including any second material layer) goes away.
#[derive(Component)]
#[component(on_remove = remove_skin_owner)]
struct SkinOwner {
    actor: Entity,
    part: Entity,
}

fn remove_skin_owner(mut world: DeferredWorld, ctx: HookContext) {
    let Some(&SkinOwner { actor, part }) = world.get::<SkinOwner>(ctx.entity) else {
        return;
    };
    world.commands().queue(move |world: &mut World| {
        let Some(roots) = world
            .get_mut::<LiveSkeleton>(actor)
            .and_then(|mut s| s.remove_owner(part))
        else {
            return;
        };
        for root in roots {
            if let Ok(entity) = world.get_entity_mut(root) {
                entity.despawn();
            }
        }
    });
}

#[derive(Default)]
pub(super) struct SkinAttachment {
    joints: HashMap<usize, Entity>,
    bones: Vec<(Entity, LiveBone)>,
    pub(super) owners: Vec<Entity>,
}

impl SkinAttachment {
    /// Resolve a path before spawning anything. Only a match on the base skeleton
    /// ends a part-local walk by name; the NIF's parent links identify every other node.
    fn path(
        &self,
        mut block: usize,
        base: &PreparedSkeleton,
        nodes: &[Entity],
        extra: &HashMap<usize, PreparedSkinNode>,
    ) -> Option<(Entity, Vec<usize>)> {
        let mut path = Vec::new();
        loop {
            let joint = extra.get(&block)?;
            if let Some(entity) = joint
                .name
                .as_ref()
                .and_then(|name| base.by_name.get(name))
                .map(|&i| nodes[i])
                .or_else(|| self.joints.get(&block).copied())
            {
                return Some((entity, path));
            }
            if path.len() >= extra.len() {
                return None;
            }
            joint.local?;
            path.push(block);
            block = joint.parent_block?;
        }
    }

    pub(super) fn bind(
        &mut self,
        commands: &mut Commands,
        base: &PreparedSkeleton,
        nodes: &[Entity],
        part: &PreparedPart,
        shape: &PartShape,
        partial: bool,
    ) -> Option<(Vec<Entity>, bool)> {
        let (_, names) = shape.skin.as_ref()?;
        let extra = &part.skin_nodes;
        if let Some(joints) = names
            .iter()
            .map(|name| base.by_name.get(name).map(|&i| nodes[i]))
            .collect()
        {
            return Some((joints, false));
        }
        let paths: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                if let Some(&index) = base.by_name.get(name) {
                    return Some((nodes[index], Vec::new()));
                }
                self.path(*shape.skin_blocks.get(i)?, base, nodes, extra)
            })
            .collect();
        if paths.iter().any(Option::is_none) && (!partial || paths.iter().all(Option::is_none)) {
            return None;
        }
        let mut has_extra = false;
        let joints = names
            .iter()
            .zip(paths)
            .map(|(name, path)| {
                let Some((mut parent, chain)) = path else {
                    return nodes[0];
                };
                has_extra |= !base.by_name.contains_key(name);
                for block in chain.into_iter().rev() {
                    // Another joint of this mesh may already have spawned this ancestor.
                    parent = *self.joints.entry(block).or_insert_with(|| {
                        let joint = &extra[&block];
                        let bind = joint.local.expect("validated part-local bind");
                        let mut entity =
                            commands.spawn((bind, Visibility::Inherited, ChildOf(parent)));
                        if let Some(name) = &joint.name {
                            entity.insert(Name::new(name.clone()));
                        }
                        let entity = entity.id();
                        self.bones.push((
                            parent,
                            LiveBone {
                                name: joint.name.clone(),
                                entity,
                                parent: None,
                                bind,
                            },
                        ));
                        entity
                    });
                }
                parent
            })
            .collect();
        Some((joints, has_extra))
    }

    pub(super) fn finish(
        self,
        commands: &mut Commands,
        actor: Entity,
        base: &PreparedSkeleton,
        nodes: &[Entity],
    ) {
        let Some(&owner) = self.owners.first() else {
            return;
        };
        let count = self.owners.len();
        let bones = self.bones;
        let fallback = LiveSkeleton::new(base, nodes);
        commands.queue(move |world: &mut World| {
            let Ok(mut root) = world.get_entity_mut(actor) else {
                return;
            };
            if !root.contains::<LiveSkeleton>() {
                root.insert(fallback);
            }
            root.get_mut::<LiveSkeleton>()
                .expect("skeleton registered")
                .attach(owner, bones, count);
        });
        for shape in self.owners {
            commands
                .entity(shape)
                .insert(SkinOwner { actor, part: owner });
        }
    }
}
