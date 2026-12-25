//! Render isolation of the two live places of seamless doors (#5771,
//! docs/design/seamless-doors.md §4): each place owns a fixed layer slot for its
//! lifetime; entities under a slot-B or slot-C root get twin layers.
//!
//! | Slot | Place layer | Water layer | Decal layer |
//! |---|---|---|---|
//! | A | 0 | 1 | 12 |
//! | B | 5 | 6 | 24 |
//! | C | 27 | 32 | 33 |
//!
//! The exterior place is always slot A; with the row off there is one place, slot A, as
//! before [design, #5771].
//!
//! - [`tag`] gives what is drawn under a slot-B or slot-C root its place's twin layers
//!   ([`twin`], [`PlaceLayered`]); slot-A entities keep theirs and get no component.
//! - [`follow`] keeps the cameras and lights that go with the player ([`SlotAware`]) on the
//!   current place's slot.
//! - The systems that set layers on what is drawn keep a twin entity on its slot: the lamps'
//!   shadows (light_shadows.rs `set_casting`) and the rooms' culling ([`plain`],
//!   [`restored`], [`in_current`]).

use bevy::camera::visibility::{RenderLayers, VisibilitySystems};
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;

/// A place's layer slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Slot {
    #[default]
    A,
    B,
    C,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Slot::A, Slot::B, Slot::C];

    /// (place, water, decal) layers.
    pub const fn layers(self) -> (usize, usize, usize) {
        match self {
            Slot::A => (0, 1, 12),
            Slot::B => (5, 6, 24),
            Slot::C => (27, 32, 33),
        }
    }

    pub const fn place(self) -> usize {
        self.layers().0
    }
}

/// On the two world roots: the slot of the place under it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaceRoot {
    pub slot: Slot,
}

/// The slots of the current and staged places (mirrors the roots' [`PlaceRoot`]).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlaceSlots {
    pub current: Slot,
    pub staged: Option<Slot>,
}

/// The layer `layer` is in `slot`: every slot's place, water and decal layer is `slot`'s
/// own; any other layer is itself.
fn twin_layer(slot: Slot, layer: usize) -> usize {
    let (place, water, decal) = slot.layers();
    for s in Slot::ALL {
        let (p, w, d) = s.layers();
        if layer == p {
            return place;
        } else if layer == w {
            return water;
        } else if layer == d {
            return decal;
        }
    }
    layer
}

/// `layers` as an entity of a place in `slot` has them: the world's layer 0 becomes the
/// slot's place layer, the water's 1 its water layer, the decals' 12 its decal layer, and
/// the other slots' twins of those too, so an entity of a re-slotted place ([`Retag`]) goes
/// through it as well and slot A gives the plain layers back; other layers are kept
/// [design, #5771].
pub fn twin(slot: Slot, layers: &RenderLayers) -> RenderLayers {
    layers.iter().map(|l| twin_layer(slot, l)).collect()
}

/// On an entity under a slot-B or slot-C root whose layers [`tag`] made its place's twins.
/// Slot-A entities get none, so with the row off nothing does [design, #5771].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaceLayered(pub Slot);

/// On the cameras and lights that go with the player, and so see or light the current
/// place whichever slot it holds: the main camera, the water's mirror, the scope's lens,
/// JIP's extra cameras, the minimap's camera, the sun, the arms' shade light, the flashlight
/// (the Pip-Boy light) and photo mode's lights. [`follow`] re-slots their own layers; no copy
/// of them is kept, so what other systems set on them stays (the mirror's flat clouds,
/// reflection/clouds.rs; the creator's studio, creator_view.rs) [design, #5771].
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct SlotAware;

/// The slot of the place `e` is drawn in: its nearest [`PlaceRoot`] ancestor's; `None`
/// outside both roots.
pub fn slot_of(e: Entity, parents: &Query<&ChildOf>, roots: &Query<&PlaceRoot>) -> Option<Slot> {
    parents.iter_ancestors(e).find_map(|a| roots.get(a).ok()).map(|r| r.slot)
}

/// Whether `e` (with its [`PlaceLayered`], `placed`) is drawn in the current place. Its
/// slot says, as the two live places never share one; but an entity [`tag`] has not seen
/// yet reads as slot A, which is ambiguous while the current place holds A and a slot-B or
/// slot-C place is staged: then its root says (none: as before the row).
pub fn in_current(e: Entity, placed: Option<&PlaceLayered>, slots: &PlaceSlots, parents: &Query<&ChildOf>, roots: &Query<&PlaceRoot>) -> bool {
    match placed {
        Some(p) => p.0 == slots.current,
        None if slots.current != Slot::A => false,
        None => slots.staged.is_none() || slot_of(e, parents, roots).is_none_or(|s| s == Slot::A),
    }
}

/// Whether `e` is in the current place by the slot [`tag`] gives it: its [`PlaceLayered`]
/// slot until a [`Retag`] marks it (`retag`), else its root's (none: slot A). Unlike
/// [`in_current`], what a [`retag`] re-slotted this frame counts by its root's new slot
/// before [`tag`] runs, so the reflection's lamps (reflection_sky.rs) do not drop out for a
/// frame when an interior started in moves to B [design, #8334].
pub fn in_current_by_root(e: Entity, placed: Option<&PlaceLayered>, retag: bool, slots: &PlaceSlots, parents: &Query<&ChildOf>, roots: &Query<&PlaceRoot>) -> bool {
    let slot = match placed {
        Some(p) if !retag => Some(p.0),
        _ => slot_of(e, parents, roots),
    };
    slot.unwrap_or(Slot::A) == slots.current
}

/// Whether an entity has no layers of its own: none, or only its place's twin of the world's
/// layer 0 (slot B or C, `placed`). Only such meshes are hidden by rooms.rs, which leaves a
/// mesh with layers of its own alone in every slot as it did before the row.
pub fn plain(placed: Option<&PlaceLayered>, layers: Option<&RenderLayers>) -> bool {
    match (layers, placed) {
        (None, _) => true,
        (Some(l), Some(p)) => *l == RenderLayers::layer(p.0.place()),
        (Some(_), None) => false,
    }
}

/// The layers a mesh another system hid gets back (rooms.rs): those it had (`before`;
/// `None`: none of its own) as its place's slot wants them now, which a [`Retag`] may have
/// changed while it was hidden; `None` for none of its own again (slot A, the plain layer 0).
pub fn restored(placed: Option<&PlaceLayered>, before: Option<&RenderLayers>) -> Option<RenderLayers> {
    match (placed, before) {
        (Some(p), b) => Some(twin(p.0, b.unwrap_or_default())),
        (None, Some(b)) => Some(twin(Slot::A, b)).filter(|l| *l != RenderLayers::default()),
        (None, None) => None,
    }
}

/// The slots of the ancestors [`tag`] went up through this frame: a cell's shapes share most
/// of their way to its root.
#[derive(Default)]
pub struct Ancestry {
    known: EntityHashMap<Option<Slot>>,
    path: Vec<Entity>,
}

impl Ancestry {
    /// [`slot_of`], remembering the answer for each ancestor on the way.
    fn slot(&mut self, e: Entity, parents: &Query<&ChildOf>, roots: &Query<&PlaceRoot>) -> Option<Slot> {
        self.path.clear();
        let mut at = e;
        let slot = loop {
            let Ok(parent) = parents.get(at).map(ChildOf::parent) else { break None };
            if let Some(&slot) = self.known.get(&parent) {
                break slot;
            }
            if let Ok(root) = roots.get(parent) {
                break Some(root.slot);
            }
            self.path.push(parent);
            at = parent;
        };
        for &p in &self.path {
            self.known.insert(p, slot);
        }
        slot
    }
}

/// What [`tag`] looks at: new shapes and lights, changed layers, and what [`Retag`] marks.
type Fresh = Or<(Added<Mesh3d>, Added<PointLight>, Added<SpotLight>, Changed<RenderLayers>, With<Retag>)>;

/// Give what is drawn under a slot-B or slot-C root its place's twin layers ([`twin`] of its
/// own, or of the default layer 0) and [`PlaceLayered`]; under a slot-A root the plain layers
/// and no [`PlaceLayered`] (what a [`Retag`] moved back to A). An entity keeps the slot of its
/// [`PlaceLayered`] until a [`Retag`] marks it, so a released place's shapes, despawned over
/// frames under a root already back in A, stay off the current place's layers; the mark
/// goes once looked at. Layers already right are not written, so a change another system
/// makes (the lamps' shadows, the rooms' culling) is looked at once. Nothing is looked at
/// while every root is slot A and nothing is marked or twinned: always so with the row off
/// [design, #5771].
#[allow(clippy::type_complexity)]
pub fn tag(
    mut commands: Commands,
    roots: Query<&PlaceRoot>,
    parents: Query<&ChildOf>,
    marked: Query<(), Or<(With<Retag>, With<PlaceLayered>)>>,
    fresh: Query<(Entity, Option<&RenderLayers>, Option<&PlaceLayered>, Has<Retag>), (Fresh, Without<SlotAware>, Without<PlaceRoot>)>,
    mut ancestry: Local<Ancestry>,
) {
    if roots.iter().all(|r| r.slot == Slot::A) && marked.is_empty() {
        return;
    }
    ancestry.known.clear();
    for (e, layers, placed, retag) in &fresh {
        let mut c = commands.entity(e);
        // Its own slot until marked; else its root's (outside both roots, the sky or the
        // interface: left alone).
        let slot = match placed {
            Some(p) if !retag => Some(p.0),
            _ => ancestry.slot(e, &parents, &roots),
        };
        if let Some(slot) = slot {
            let have = layers.unwrap_or_default();
            let want = twin(slot, have);
            if want != *have {
                if slot == Slot::A && want == RenderLayers::default() {
                    c.try_remove::<RenderLayers>();
                } else {
                    c.try_insert(want);
                }
            }
            let twinned = (slot != Slot::A).then_some(PlaceLayered(slot));
            if placed.copied() != twinned {
                match twinned {
                    Some(p) => c.try_insert(p),
                    None => c.try_remove::<PlaceLayered>(),
                };
            }
        }
        if retag {
            c.try_remove::<Retag>();
        }
    }
}

/// Keep the [`SlotAware`] cameras and lights on the current place's slot ([`twin`] of their
/// own layers). Written only when that changes: with the row off every place is slot A and
/// nothing is [design, #5771].
pub fn follow(mut commands: Commands, slots: Res<PlaceSlots>, mut aware: Query<(Entity, Option<&mut RenderLayers>), With<SlotAware>>) {
    for (e, layers) in &mut aware {
        let have = layers.as_deref().unwrap_or_default();
        let want = twin(slots.current, have);
        if want == *have {
            continue;
        }
        match layers {
            Some(mut l) => *l = want,
            None => {
                commands.entity(e).insert(want);
            }
        }
    }
}

/// [`tag`] and [`follow`], before Bevy's visibility checks read the layers.
pub struct PlaceLayersPlugin;

impl Plugin for PlaceLayersPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlaceSlots>().add_systems(PostUpdate, (tag, follow).before(VisibilitySystems::CheckVisibility));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decals::DECAL_LAYER;
    use crate::reflection::{MIRROR_CLOUD_LAYER, WATER_LAYER};
    use crate::sky::{ARMS_LAYER, BODY_LAYER, SHADOW_LAYER};

    fn layers(l: &[usize]) -> RenderLayers {
        RenderLayers::from_layers(l)
    }

    /// The main camera's layers (main.rs `setup`).
    fn main_camera() -> RenderLayers {
        layers(&[0, WATER_LAYER, ARMS_LAYER, BODY_LAYER, DECAL_LAYER, crate::camera_overlay::OVERLAY_PRE_IS_LAYER, crate::volumetric_clouds::VOLUME_LAYER, crate::photo_lights::MARKER_LAYER])
    }

    #[test]
    fn twins_move_the_place_water_and_decal_layers_and_keep_the_rest() {
        let main = main_camera();
        let (overlay, volume, markers) = (crate::camera_overlay::OVERLAY_PRE_IS_LAYER, crate::volumetric_clouds::VOLUME_LAYER, crate::photo_lights::MARKER_LAYER);
        assert_eq!(twin(Slot::A, &main), main, "slot A: as before the row");
        assert_eq!(twin(Slot::B, &main), layers(&[5, 6, ARMS_LAYER, BODY_LAYER, 24, overlay, volume, markers]));
        assert_eq!(twin(Slot::C, &main), layers(&[27, 32, ARMS_LAYER, BODY_LAYER, 33, overlay, volume, markers]));
        // From any slot's twins to any other's, slot A giving the plain layers back.
        for from in Slot::ALL {
            for to in Slot::ALL {
                assert_eq!(twin(to, &twin(from, &main)), twin(to, &main), "{from:?} to {to:?}");
            }
        }
        assert_eq!(twin(Slot::B, &layers(&[SHADOW_LAYER])), layers(&[SHADOW_LAYER]), "the unseen body's layer is no place's");
        assert_eq!(twin(Slot::C, &RenderLayers::none()), RenderLayers::none());
    }

    #[test]
    fn what_is_drawn_under_a_slot_b_or_c_root_gets_its_twin_layers() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems(tag);
        let current = world.spawn(PlaceRoot { slot: Slot::A }).id();
        let staged = world.spawn(PlaceRoot { slot: Slot::B }).id();
        let cell = world.spawn(ChildOf(staged)).id();
        let shape = world.spawn((Mesh3d::default(), ChildOf(cell))).id();
        let water = world.spawn((Mesh3d::default(), RenderLayers::layer(WATER_LAYER), ChildOf(cell))).id();
        let decal = world.spawn((Mesh3d::default(), RenderLayers::layer(DECAL_LAYER), ChildOf(cell))).id();
        let body = world.spawn((Mesh3d::default(), RenderLayers::layer(BODY_LAYER), ChildOf(cell))).id();
        let lamp = world.spawn((PointLight::default(), ChildOf(cell))).id();
        let here = world.spawn((Mesh3d::default(), ChildOf(current))).id();
        let sky = world.spawn(Mesh3d::default()).id();
        let follower = world.spawn((Mesh3d::default(), SlotAware, ChildOf(staged))).id();
        schedule.run(&mut world);
        let of = |world: &World, e: Entity| (world.get::<RenderLayers>(e).cloned(), world.get::<PlaceLayered>(e).copied());
        let (b, c) = (Some(PlaceLayered(Slot::B)), Some(PlaceLayered(Slot::C)));
        assert_eq!(of(&world, shape), (Some(RenderLayers::layer(5)), b));
        assert_eq!(of(&world, water), (Some(RenderLayers::layer(6)), b));
        assert_eq!(of(&world, decal), (Some(RenderLayers::layer(24)), b));
        assert_eq!(of(&world, body), (Some(RenderLayers::layer(BODY_LAYER)), b), "a layer of no place's is kept");
        assert_eq!(of(&world, lamp), (Some(RenderLayers::layer(5)), b), "lights too");
        assert_eq!(of(&world, here), (None, None), "slot A: nothing new");
        assert_eq!(of(&world, sky), (None, None), "outside the roots");
        assert_eq!(of(&world, follower), (None, None), "follow's, not tag's");
        // Another system sets plain layers again: twinned again.
        world.entity_mut(shape).insert(layers(&[0, SHADOW_LAYER]));
        schedule.run(&mut world);
        assert_eq!(of(&world, shape), (Some(layers(&[5, SHADOW_LAYER])), b));
        // The staged place re-slotted to C (`retag`): what is marked moves, the mark goes.
        world.entity_mut(staged).insert(PlaceRoot { slot: Slot::C });
        for e in [shape, water, lamp] {
            world.entity_mut(e).insert(Retag);
        }
        schedule.run(&mut world);
        assert_eq!(of(&world, shape), (Some(layers(&[27, SHADOW_LAYER])), c));
        assert_eq!(of(&world, water), (Some(RenderLayers::layer(32)), c));
        assert_eq!(of(&world, lamp), (Some(RenderLayers::layer(27)), c));
        assert!(world.get::<Retag>(shape).is_none());
        assert_eq!(of(&world, decal), (Some(RenderLayers::layer(24)), b), "not marked: left as it was");
        // Every root back to A (the staged place released; its cells despawn over frames):
        // what is not marked keeps its place's slot whatever sets its layers...
        world.entity_mut(staged).insert(PlaceRoot { slot: Slot::A });
        world.entity_mut(decal).insert(RenderLayers::layer(DECAL_LAYER));
        schedule.run(&mut world);
        assert_eq!(of(&world, decal), (Some(RenderLayers::layer(24)), b), "a released place's shape keeps its slot until marked");
        // ...and what is marked gets the plain layers, none where there were none, and no
        // component (a travel with the row off).
        for e in [shape, water, decal, body, lamp] {
            world.entity_mut(e).insert(Retag);
        }
        schedule.run(&mut world);
        assert_eq!(of(&world, shape), (Some(layers(&[0, SHADOW_LAYER])), None));
        assert_eq!(of(&world, water), (Some(RenderLayers::layer(WATER_LAYER)), None));
        assert_eq!(of(&world, decal), (Some(RenderLayers::layer(DECAL_LAYER)), None));
        assert_eq!(of(&world, body), (Some(RenderLayers::layer(BODY_LAYER)), None));
        assert_eq!(of(&world, lamp), (None, None));
        let mut marks = world.query_filtered::<Entity, With<Retag>>();
        assert_eq!(marks.iter(&world).count(), 0);
    }

    #[test]
    fn what_goes_with_the_player_follows_the_current_slot() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems(follow);
        world.insert_resource(PlaceSlots::default());
        let main = main_camera();
        let camera = world.spawn((main.clone(), SlotAware)).id();
        let flashlight = world.spawn(SlotAware).id();
        // Row off, one place in slot A: nothing written, nothing added.
        schedule.run(&mut world);
        assert_eq!(world.get::<RenderLayers>(camera), Some(&main));
        assert_eq!(world.get::<RenderLayers>(flashlight), None);
        // The current place in slot B; the mirror's flat clouds were taken off by
        // reflection/clouds.rs.
        world.insert_resource(PlaceSlots { current: Slot::B, staged: Some(Slot::A) });
        let mirror = world.spawn((layers(&[0, ARMS_LAYER, BODY_LAYER, MIRROR_CLOUD_LAYER]), SlotAware)).id();
        schedule.run(&mut world);
        assert_eq!(world.get::<RenderLayers>(camera), Some(&twin(Slot::B, &main)));
        assert_eq!(world.get::<RenderLayers>(mirror), Some(&layers(&[5, ARMS_LAYER, BODY_LAYER, MIRROR_CLOUD_LAYER])), "what another system took off stays off");
        assert_eq!(world.get::<RenderLayers>(flashlight), Some(&RenderLayers::layer(5)));
        // The creator's studio, which draws no place: left as it is.
        let studio = layers(&[BODY_LAYER, crate::creator_view::STUDIO_LAYER]);
        world.entity_mut(camera).insert(studio.clone());
        schedule.run(&mut world);
        assert_eq!(world.get::<RenderLayers>(camera), Some(&studio));
        // The studio closes after a crossing into slot A: the layers it put back follow the
        // current slot.
        world.insert_resource(PlaceSlots { current: Slot::A, staged: None });
        world.entity_mut(camera).insert(twin(Slot::B, &main));
        schedule.run(&mut world);
        assert_eq!(world.get::<RenderLayers>(camera), Some(&main));
        assert_eq!(world.get::<RenderLayers>(flashlight), Some(&RenderLayers::default()));
    }

    #[test]
    fn rooms_cull_the_current_place_alone_and_give_back_the_slot_wanted_now() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        let current = world.spawn(PlaceRoot { slot: Slot::A }).id();
        let staged = world.spawn(PlaceRoot { slot: Slot::B }).id();
        let here = world.spawn(ChildOf(current)).id();
        let there = world.spawn(ChildOf(staged)).id();
        let mut state: SystemState<(Query<&ChildOf>, Query<&PlaceRoot>)> = SystemState::new(&mut world);
        let (parents, roots) = state.get(&world).expect("plain queries");
        let in_a = PlaceSlots { current: Slot::A, staged: Some(Slot::B) };
        let in_b = PlaceSlots { current: Slot::B, staged: Some(Slot::A) };
        let b = PlaceLayered(Slot::B);
        // Not tagged yet while the current place holds A: its root says.
        assert!(in_current(here, None, &in_a, &parents, &roots));
        assert!(!in_current(there, None, &in_a, &parents, &roots));
        assert!(in_current(there, Some(&b), &in_b, &parents, &roots));
        assert!(!in_current(here, None, &in_b, &parents, &roots), "the staged exterior");
        assert!(in_current(there, None, &PlaceSlots::default(), &parents, &roots), "one place: as before the row");
        // Hidden only with no layers of its own; given back what its slot wants now.
        let five = RenderLayers::layer(5);
        assert!(plain(None, None) && plain(Some(&b), Some(&five)));
        assert!(!plain(None, Some(&RenderLayers::layer(WATER_LAYER))) && !plain(Some(&b), Some(&RenderLayers::layer(6))), "layers of its own");
        assert_eq!(restored(None, None), None);
        assert_eq!(restored(Some(&b), Some(&five)), Some(five.clone()));
        assert_eq!(restored(Some(&b), None), Some(five.clone()), "moved from A to B while hidden");
        assert_eq!(restored(None, Some(&five)), None, "moved from B to A while hidden");
    }
}

// --- roots and slots (RenderWorld) ---
//
// Which slot each place takes (world.rs sets it on the roots when staging starts, at a
// crossing and at a classic travel) and the slot change of a place already drawn
// ([`retag`]).

/// On a drawn entity whose place changed slot after it was given its layers: [`retag`]
/// (or a body moved to the other root) marks it, and the propagation (`tag`) gives it the
/// twin layers of its root's slot from the ones it has, then removes the mark. A slot
/// change cannot insert `RenderLayers` on what has none (that would change which cameras
/// see it), so the entities are marked instead [design, #5771].
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Retag;

/// What the propagation gives layers to, and so what [`retag`] marks: meshes and lights.
pub type Layered = Or<(With<Mesh3d>, With<PointLight>, With<SpotLight>)>;

/// Give the place under `root` the slot `to` (it held `from`): the root's [`PlaceRoot`] is
/// set and, when the slot changes, everything drawn below it is marked [`Retag`]
/// ([`mark_retag`]), but for the subtrees `skip` names (cells about to be despawned). A
/// walk of the place's entities at a slot change only: an interior started in with the
/// row on holds A when an exterior is staged, and a classic travel moves the current root
/// to its destination's slot with the player's body still under it [design, #5771].
pub fn retag(commands: &mut Commands, root: Entity, from: Slot, to: Slot, children: &Query<&Children>, layered: &Query<(), Layered>, skip: impl Fn(Entity) -> bool) {
    commands.entity(root).insert(PlaceRoot { slot: to });
    if from == to {
        return;
    }
    for &e in children.get(root).map_or(&[][..], |c| &c[..]) {
        if !skip(e) {
            mark_retag(commands, e, children, layered);
        }
    }
}

/// Mark `top` and everything below it that is drawn ([`Layered`]) [`Retag`]: a subtree
/// that changed place slot (moved under the other root, or its root's slot changed).
/// `try_insert`: an entity the commands before these despawn is left alone.
pub fn mark_retag(commands: &mut Commands, top: Entity, children: &Query<&Children>, layered: &Query<(), Layered>) {
    let mut stack = vec![top];
    while let Some(e) = stack.pop() {
        if layered.contains(e) {
            commands.entity(e).try_insert(Retag);
        }
        if let Ok(c) = children.get(e) {
            stack.extend(c.iter());
        }
    }
}

/// The slot of a place being staged, and the slot the current place moves to first
/// (`Some` only when it holds the one wanted). The exterior is always A (links join an
/// exterior to interiors only, so `current` is then an interior's): an interior started in
/// holds A and moves to B. An interior takes B, or C when the current place holds B. So
/// the two live places never share a slot [design, #5771].
pub fn stage_slots(exterior: bool, current: Slot) -> (Slot, Option<Slot>) {
    match (exterior, current) {
        (true, Slot::A) => (Slot::A, Some(Slot::B)),
        (true, _) => (Slot::A, None),
        (false, Slot::B) => (Slot::C, None),
        (false, _) => (Slot::B, None),
    }
}

/// The current place's slot after a classic travel (behind a loading screen): the
/// exterior A; an interior B while the row is on, so an exterior can be staged from it
/// with no [`retag`]; A with the row off, as before the row [design, #5771].
pub fn travel_slot(interior: bool, row_on: bool) -> Slot {
    if interior && row_on {
        Slot::B
    } else {
        Slot::A
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;

    /// Staging never gives the staged place the current one's slot, the exterior is
    /// always A, and with the row off a travel keeps everything in A.
    #[test]
    fn live_places_never_share_a_slot_and_the_exterior_is_a() {
        for current in [Slot::A, Slot::B, Slot::C] {
            for exterior in [true, false] {
                let (staged, moved) = stage_slots(exterior, current);
                assert_ne!(staged, moved.unwrap_or(current), "{exterior} from {current:?}");
                assert_eq!(staged == Slot::A, exterior, "{exterior} from {current:?}");
            }
        }
        assert_eq!(stage_slots(true, Slot::A), (Slot::A, Some(Slot::B)));
        assert_eq!(stage_slots(false, Slot::B), (Slot::C, None));
        assert_eq!(stage_slots(false, Slot::C), (Slot::B, None));
        assert_eq!([travel_slot(true, false), travel_slot(false, true), travel_slot(true, true)], [Slot::A, Slot::A, Slot::B]);
    }
}
