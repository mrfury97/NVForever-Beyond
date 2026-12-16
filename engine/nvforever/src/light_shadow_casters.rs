//! The lamp shadows' grid of shadow casters (light_shadows.rs; docs/design/graphics-enhanced.md
//! §3.17 "Performance pass"). Bevy finds a shadowed point or spot light's casters by testing
//! every shadow caster in the world against it, in parallel, for each light that draws
//! (bevy_light `check_point_light_mesh_visibility`: in Primm 0.4 ms a frame at the median
//! and 7.6 ms in the worst frames of the main session's profile, 2026-11-18). This keeps
//! every mesh in a grid by where its bounds are, and hands the patched bevy_light the
//! meshes of the cells a drawing lamp's light reaches (`NvfShadowCasterCandidates`,
//! engine/vendor/README.md "shadow caster candidates"); Bevy then tests only those.
//!
//! - A mesh is filed by its bounds' centre in a cell of [`CELL`] units; one whose bounding
//!   sphere is larger than [`MARGIN`] (a building, the landscape), or that has no bounds or
//!   [`NoFrustumCulling`], is listed for every light. A light's candidates are the cells its
//!   sphere grown by the margin overlaps, and those: every mesh whose bounds can reach it.
//! - Every mesh is filed, casters or not (a superset: Bevy skips what is not a caster), so
//!   one that becomes a caster later without moving is in the grid.
//! - Kept up to date from the meshes that moved, had their bounds or culling changed, or
//!   went this frame; built anew from every mesh when the lamp shadows are switched on.
//! - Serves the game's slotted lamps (`HoldLightShadowMaps`) and active shadowed player /
//!   co-op flashlights (`PlayerFlashlight`, `PeerFlashlight`, #6218); menu scenes' lights
//!   keep Bevy's search.
//! - Grass (`grass::GrassChunk`, a caster under Physical lighting) is not filed: it casts
//!   for the sun and the moon only. Its `NvfDirectionalShadowOnly` keeps it out of Bevy's
//!   search too (the flashlight, the grid off) [design, #6075].
//! - Test aid `NVF_LIGHT_SHADOW_CASTER_GRID=0`: no grid; Bevy searches every caster, as
//!   before 2026-11-18.

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{NoFrustumCulling, VisibilitySystems};
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::light::{NvfShadowCasterCandidates, SimulationLightSystems};
use bevy::pbr::HoldLightShadowMaps;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::flashlight::{PeerFlashlight, PlayerFlashlight};
use crate::light_shadows::{LightShadows, LightShadowsIdle};

/// A grid cell's side, game units (about 15 m) [engineering choice: a lamp's light (300 to
/// 1,000 units) reaches a few cells each way; a cell of a town holds some hundreds of meshes].
pub const CELL: f32 = 1024.0;

/// A mesh whose bounding sphere is larger than this (game units) is listed for every light;
/// a smaller one only in the cell its centre is in, which lights reaching within this of the
/// cell look at [engineering choice: nearly every placed shape is smaller].
pub const MARGIN: f32 = 512.0;

/// Where a mesh is filed: a grid cell (`radius <= MARGIN`), the bounded large-caster list
/// (`radius > MARGIN`, sphere-tested per lamp), or the unbounded list for every light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Cell(IVec3),
    Large(usize),
    Everywhere,
}

/// The shadow-casting meshes by cell ([`CELL`]), bounded large casters (`radius > MARGIN`),
/// and truly unbounded casters (`NoFrustumCulling` or missing `Aabb`) listed for every light.
#[derive(Debug, Default)]
pub struct CasterGrid {
    cells: HashMap<IVec3, Vec<Entity>>,
    large: Vec<(Entity, Vec3, f32)>,
    everywhere: EntityHashSet,
    at: EntityHashMap<Place>,
}

/// The cell a point lies in.
pub fn cell_of(p: Vec3) -> IVec3 {
    (p / CELL).floor().as_ivec3()
}

impl CasterGrid {
    /// File a mesh by its bounds' centre and bounding radius; `bounded` false (no bounds, or
    /// not culled) lists it for every light. Moving within its cell costs a lookup.
    pub fn place(&mut self, e: Entity, centre: Vec3, radius: f32, bounded: bool) {
        if bounded && radius > MARGIN {
            if let Some(&Place::Large(idx)) = self.at.get(&e) {
                self.large[idx] = (e, centre, radius);
                return;
            }
            self.remove(e);
            let idx = self.large.len();
            self.large.push((e, centre, radius));
            self.at.insert(e, Place::Large(idx));
            return;
        }
        let place = if bounded { Place::Cell(cell_of(centre)) } else { Place::Everywhere };
        if self.at.get(&e) == Some(&place) {
            return;
        }
        self.remove(e);
        match place {
            Place::Cell(c) => self.cells.entry(c).or_default().push(e),
            Place::Everywhere => {
                self.everywhere.insert(e);
            }
            Place::Large(_) => unreachable!(),
        }
        self.at.insert(e, place);
    }

    /// Take a mesh out.
    pub fn remove(&mut self, e: Entity) {
        match self.at.remove(&e) {
            Some(Place::Cell(c)) => {
                if let Some(v) = self.cells.get_mut(&c) {
                    if let Some(i) = v.iter().position(|x| *x == e) {
                        v.swap_remove(i);
                    }
                    if v.is_empty() {
                        self.cells.remove(&c);
                    }
                }
            }
            Some(Place::Large(idx)) => {
                self.large.swap_remove(idx);
                if let Some(&(moved, _, _)) = self.large.get(idx) {
                    self.at.insert(moved, Place::Large(idx));
                }
            }
            Some(Place::Everywhere) => {
                self.everywhere.remove(&e);
            }
            None => {}
        }
    }

    /// Every mesh whose bounds may reach a light's sphere at `centre` with `range`, into
    /// `out` (each once).
    pub fn candidates(&self, centre: Vec3, range: f32, out: &mut Vec<Entity>) {
        out.extend(self.everywhere.iter().copied());
        for &(e, c, r) in &self.large {
            let reach = range + r;
            if c.distance_squared(centre) <= reach * reach {
                out.push(e);
            }
        }
        let reach = range + MARGIN;
        let (lo, hi) = (cell_of(centre - reach), cell_of(centre + reach));
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    if let Some(v) = self.cells.get(&IVec3::new(x, y, z)) {
                        out.extend_from_slice(v);
                    }
                }
            }
        }
    }

    /// Meshes filed, and those of them listed unconditionally for every light (`everywhere`).
    pub fn counts(&self) -> (usize, usize) {
        (self.at.len(), self.everywhere.len())
    }
}

/// `NVF_LIGHT_SHADOW_CASTER_GRID=0` (a measuring aid): no grid, Bevy searches every caster
/// for each drawing lamp.
pub fn grid_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let off = std::env::var("NVF_LIGHT_SHADOW_CASTER_GRID").is_ok_and(|v| v.trim() == "0");
        if off {
            info!("light shadows: NVF_LIGHT_SHADOW_CASTER_GRID=0, Bevy searches every shadow caster");
        }
        !off
    })
}

/// The grid's counts since the last summary: lamps served, their candidates, and the
/// meshes filed (and listed everywhere) when last seen.
static SERVED: AtomicU64 = AtomicU64::new(0);
static CANDIDATES: AtomicU64 = AtomicU64::new(0);
static FILED: AtomicU64 = AtomicU64::new(0);
static EVERYWHERE: AtomicU64 = AtomicU64::new(0);

/// The grid's counts for the summary: (lamps served, candidates over them, meshes filed,
/// of them listed for every light); the first two start anew.
pub fn take_grid_counts() -> (u64, u64, u64, u64) {
    (SERVED.swap(0, Relaxed), CANDIDATES.swap(0, Relaxed), FILED.load(Relaxed), EVERYWHERE.load(Relaxed))
}

type FlashlightFilter = Or<(With<PlayerFlashlight>, With<PeerFlashlight>)>;

/// Whether any player or co-op flashlight currently has shadow maps enabled (#6218).
fn has_shadowed_flashlight(flashlights: &Query<(Option<&PointLight>, Option<&SpotLight>), FlashlightFilter>) -> bool {
    flashlights.iter().any(|(p, s)| p.is_some_and(|l| l.shadow_maps_enabled) || s.is_some_and(|l| l.shadow_maps_enabled))
}

/// Run the caster grid whenever lamp shadows are live, a shadowed player/co-op flashlight
/// exists, or stale candidates remain to clear (#6218). Unshadowed flashlights never wake
/// or build the grid.
fn casters_needed(
    settings: Res<LightShadows>,
    idle: Res<LightShadowsIdle>,
    flashlights: Query<(Option<&PointLight>, Option<&SpotLight>), FlashlightFilter>,
    out: Res<NvfShadowCasterCandidates>,
) -> bool {
    crate::light_shadows::live(settings, idle) || has_shadowed_flashlight(&flashlights) || !out.lights.is_empty()
}

pub struct LightShadowCastersPlugin;

impl Plugin for LightShadowCastersPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NvfShadowCasterCandidates>().add_systems(
            PostUpdate,
            caster_candidates
                .after(crate::light_shadows::ChooseLamps)
                .after(TransformSystems::Propagate)
                .after(VisibilitySystems::CalculateBounds)
                .before(SimulationLightSystems::CheckLightVisibility)
                // Runs while lamp shadows are active or a flashlight is spawned (and once
                // after both turn off to clear candidates so bevy_light culls as upstream).
                .run_if(casters_needed),
        );
    }
}

type Meshes<'a> = (Entity, &'a GlobalTransform, Option<&'a Aabb>, Has<NoFrustumCulling>);

type ChangedMeshes = (
    With<Mesh3d>,
    Without<bevy::light::NotShadowCaster>,
    Without<crate::grass::GrassChunk>,
    Without<crate::static_shadows_gpu::GpuStaticShadowCaster>,
    Or<(Changed<GlobalTransform>, Changed<Aabb>, Added<NoFrustumCulling>)>,
);

type NewlyNonCasters = (
    With<Mesh3d>,
    Or<(
        Added<bevy::light::NotShadowCaster>,
        Added<crate::static_shadows_gpu::GpuStaticShadowCaster>,
    )>,
);

type FlashlightLights<'a> = (Entity, &'a GlobalTransform, Option<&'a PointLight>, Option<&'a SpotLight>);

/// A mesh's bounds' centre and bounding radius in the world, and whether it is bounded
/// (culled by its bounds).
fn bounds(t: &GlobalTransform, aabb: Option<&Aabb>, no_culling: bool) -> (Vec3, f32, bool) {
    match aabb {
        Some(a) if !no_culling => {
            let m = t.affine().matrix3;
            let scale = m.x_axis.length().max(m.y_axis.length()).max(m.z_axis.length());
            (t.transform_point(Vec3::from(a.center)), Vec3::from(a.half_extents).length() * scale, true)
        }
        _ => (t.translation(), 0.0, false),
    }
}

/// Keep the grid up to date and give each drawing lamp its candidates.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn caster_candidates(
    settings: Res<LightShadows>,
    hold: Res<HoldLightShadowMaps>,
    mut out: ResMut<NvfShadowCasterCandidates>,
    mut grid: Local<Option<CasterGrid>>,
    all: Query<
        Meshes,
        (
            With<Mesh3d>,
            Without<bevy::light::NotShadowCaster>,
            Without<crate::grass::GrassChunk>,
            Without<crate::static_shadows_gpu::GpuStaticShadowCaster>,
        ),
    >,
    changed: Query<Meshes, ChangedMeshes>,
    newly_non_casters: Query<Entity, NewlyNonCasters>,
    (mut gone, mut unbounded, mut culled, mut re_cast, mut re_cpu_shadow): (
        RemovedComponents<Mesh3d>,
        RemovedComponents<Aabb>,
        RemovedComponents<NoFrustumCulling>,
        RemovedComponents<bevy::light::NotShadowCaster>,
        RemovedComponents<crate::static_shadows_gpu::GpuStaticShadowCaster>,
    ),
    lights: Query<(&GlobalTransform, Option<&PointLight>, Option<&SpotLight>)>,
    flashlights: Query<FlashlightLights, FlashlightFilter>,
) {
    let shadowed_flashlight = flashlights
        .iter()
        .any(|(_, _, p, s)| p.is_some_and(|l| l.shadow_maps_enabled) || s.is_some_and(|l| l.shadow_maps_enabled));
    let want_grid = (settings.choice != 0 || shadowed_flashlight) && grid_on();
    if !want_grid {
        // Off: no grid; switched on again it is built anew.
        *grid = None;
        if !out.lights.is_empty() {
            out.lights.clear();
        }
        gone.clear();
        unbounded.clear();
        culled.clear();
        re_cast.clear();
        re_cpu_shadow.clear();
        return;
    }
    if let Some(g) = grid.as_mut() {
        for e in gone.read() {
            g.remove(e);
        }
        for e in &newly_non_casters {
            g.remove(e);
        }
        for (e, t, aabb, no_culling) in &changed {
            let (c, r, b) = bounds(t, aabb, no_culling);
            g.place(e, c, r, b);
        }
        // Bounds/culling changed or entity became a CPU shadow caster again: re-file it.
        for e in unbounded
            .read()
            .chain(culled.read())
            .chain(re_cast.read())
            .chain(re_cpu_shadow.read())
        {
            if let Ok((e, t, aabb, no_culling)) = all.get(e) {
                let (c, r, b) = bounds(t, aabb, no_culling);
                g.place(e, c, r, b);
            }
        }
    } else {
        gone.clear();
        unbounded.clear();
        culled.clear();
        re_cast.clear();
        re_cpu_shadow.clear();
        let mut g = CasterGrid::default();
        for (e, t, aabb, no_culling) in &all {
            let (c, r, b) = bounds(t, aabb, no_culling);
            g.place(e, c, r, b);
        }
        *grid = Some(g);
    }
    let Some(grid) = grid.as_ref() else { return };
    let (filed, everywhere) = grid.counts();
    FILED.store(filed as u64, Relaxed);
    EVERYWHERE.store(everywhere as u64, Relaxed);
    // The lamps drawing this frame (shadows switched on, a slot of the game's): looked up by
    // the slots (a few dozen), not by going over every entity with a place.
    let out = &mut *out;
    out.lights.clear();
    if settings.choice != 0 {
        // (The far texture's lamps too: left out until 2026-11-25, they fell back to the search
        // of every caster on each draw.)
        for &e in hold.slots.keys().chain(hold.far_slots.keys()).chain(hold.spot_slots.keys()) {
            let Ok((t, point, spot)) = lights.get(e) else { continue };
            let (on, range) = match (point, spot) {
                (Some(p), _) if hold.slots.contains_key(&e) || hold.far_slots.contains_key(&e) => (p.shadow_maps_enabled, p.range),
                (None, Some(s)) if hold.spot_slots.contains_key(&e) => (s.shadow_maps_enabled, s.range),
                _ => continue,
            };
            if !on {
                continue;
            }
            let mut list = Vec::new();
            grid.candidates(t.translation(), range, &mut list);
            SERVED.fetch_add(1, Relaxed);
            CANDIDATES.fetch_add(list.len() as u64, Relaxed);
            out.lights.insert(e, list);
        }
    }
    // #6218: player and co-op flashlights also use the spatial caster grid so Bevy does not
    // scan every loaded world caster against the flashlight frustum(s) every frame.
    for (e, t, point, spot) in &flashlights {
        if out.lights.contains_key(&e) {
            continue;
        }
        let (on, range) = match (point, spot) {
            (Some(p), _) => (p.shadow_maps_enabled, p.range),
            (None, Some(s)) => (s.shadow_maps_enabled, s.range),
            _ => continue,
        };
        if !on {
            continue;
        }
        let mut list = Vec::new();
        grid.candidates(t.translation(), range, &mut list);
        SERVED.fetch_add(1, Relaxed);
        CANDIDATES.fetch_add(list.len() as u64, Relaxed);
        out.lights.insert(e, list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::primitives::Sphere;

    fn e(n: u32) -> Entity {
        Entity::from_raw_u32(n).unwrap()
    }

    #[test]
    fn a_lamp_gets_every_mesh_whose_bounds_can_reach_its_light() {
        let mut g = CasterGrid::default();
        // A lattice of small meshes, a building and an unbounded mesh.
        let mut meshes = Vec::new();
        let mut n = 1;
        for x in (-6000..=6000).step_by(300) {
            for z in (-3000..=3000).step_by(300) {
                let c = Vec3::new(x as f32, 50.0, z as f32);
                let r = if n % 7 == 0 { MARGIN } else { 20.0 };
                g.place(e(n), c, r, true);
                meshes.push((e(n), c, r));
                n += 1;
            }
        }
        g.place(e(90_000), Vec3::new(9000.0, 0.0, 0.0), 2000.0, true);
        g.place(e(90_001), Vec3::ZERO, 0.0, false);
        assert_eq!(g.counts(), (meshes.len() + 2, 1), "only the unbounded mesh is unconditionally everywhere");
        for (light, range) in [(Vec3::new(100.0, 200.0, -50.0), 600.0), (Vec3::new(-5100.0, 0.0, 2900.0), 1000.0), (Vec3::new(3000.0, 900.0, 0.0), 300.0)] {
            let mut list = Vec::new();
            g.candidates(light, range, &mut list);
            let sphere = Sphere { center: light.into(), radius: range };
            for (m, c, r) in &meshes {
                if Vec3::from(sphere.center).distance(*c) <= range + r {
                    assert!(list.contains(m), "{m} at {c} missed by the light at {light}");
                }
            }
            assert!(!list.contains(&e(90_000)), "distant bounded large mesh (9000u away, r=2000) is sphere-culled");
            assert!(list.contains(&e(90_001)), "unbounded mesh still reaches every light");
            let mut unique = list.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), list.len(), "each once");
            assert!(list.len() < meshes.len() / 4, "only the cells around: {} of {}", list.len(), meshes.len());
        }
        // A lamp near the large bounded building DOES receive it.
        let mut near_building = Vec::new();
        g.candidates(Vec3::new(7500.0, 0.0, 0.0), 600.0, &mut near_building);
        assert!(near_building.contains(&e(90_000)));
    }

    #[test]
    fn a_mesh_moved_removed_or_grown_is_filed_again() {
        let mut g = CasterGrid::default();
        g.place(e(1), Vec3::new(10.0, 0.0, 10.0), 5.0, true);
        g.place(e(1), Vec3::new(20.0, 0.0, 10.0), 5.0, true);
        assert_eq!(g.counts(), (1, 0), "moved within its cell: still one");
        g.place(e(1), Vec3::new(5000.0, 0.0, 10.0), 5.0, true);
        let mut near = Vec::new();
        g.candidates(Vec3::ZERO, 500.0, &mut near);
        assert!(near.is_empty(), "moved away");
        g.place(e(1), Vec3::new(5000.0, 0.0, 10.0), MARGIN + 1.0, true);
        g.candidates(Vec3::ZERO, 500.0, &mut near);
        assert!(near.is_empty(), "bounded large mesh 5000u away does not reach origin lamp");
        g.candidates(Vec3::new(4200.0, 0.0, 10.0), 500.0, &mut near);
        assert_eq!(near, vec![e(1)], "bounded large mesh reaches overlapping lamp");
        g.remove(e(1));
        assert_eq!(g.counts(), (0, 0));
        g.remove(e(1));
        assert_eq!(g.counts(), (0, 0), "removing twice is harmless");
        assert_eq!(cell_of(Vec3::new(-1.0, 0.0, CELL)), IVec3::new(-1, 0, 1));
    }

    #[test]
    fn not_shadow_caster_toggle_updates_caster_grid() {
        let mut app = App::new();
        app.insert_resource(LightShadows { choice: 1 });
        let mut hold = HoldLightShadowMaps::default();
        let lamp = app
            .world_mut()
            .spawn((
                GlobalTransform::from(Transform::from_xyz(0.0, 100.0, 0.0)),
                PointLight { shadow_maps_enabled: true, range: 600.0, ..default() },
            ))
            .id();
        hold.slots.insert(lamp, 0);
        app.insert_resource(hold);
        app.init_resource::<NvfShadowCasterCandidates>();
        app.add_systems(Update, caster_candidates);

        let prop = app
            .world_mut()
            .spawn((
                Mesh3d::default(),
                GlobalTransform::from(Transform::from_xyz(50.0, 0.0, 0.0)),
                Aabb::from_min_max(Vec3::splat(-20.0), Vec3::splat(20.0)),
            ))
            .id();
        let non_caster = app
            .world_mut()
            .spawn((
                Mesh3d::default(),
                bevy::light::NotShadowCaster,
                GlobalTransform::from(Transform::from_xyz(60.0, 0.0, 0.0)),
                Aabb::from_min_max(Vec3::splat(-2000.0), Vec3::splat(2000.0)),
            ))
            .id();

        app.update();
        let list = app.world().resource::<NvfShadowCasterCandidates>().lights.get(&lamp).unwrap();
        assert!(list.contains(&prop));
        assert!(!list.contains(&non_caster), "NotShadowCaster excluded on initial build");

        // Adding NotShadowCaster removes `prop`; removing it from `non_caster` adds it in.
        app.world_mut().entity_mut(prop).insert(bevy::light::NotShadowCaster);
        app.world_mut().entity_mut(non_caster).remove::<bevy::light::NotShadowCaster>();
        app.update();
        let list = app.world().resource::<NvfShadowCasterCandidates>().lights.get(&lamp).unwrap();
        assert!(!list.contains(&prop), "newly NotShadowCaster removed from grid");
        assert!(list.contains(&non_caster), "re-enabled shadow caster filed into grid");
    }

    #[test]
    fn bounds_follow_the_mesh_and_unculled_meshes_are_unbounded() {
        let t = GlobalTransform::from(Transform::from_xyz(100.0, 0.0, 0.0).with_scale(Vec3::splat(2.0)));
        let aabb = Aabb::from_min_max(Vec3::new(-1.0, -1.0, -1.0), Vec3::new(3.0, 1.0, 1.0));
        let (c, r, b) = bounds(&t, Some(&aabb), false);
        assert!((c - Vec3::new(102.0, 0.0, 0.0)).length() < 1e-4 && (r - 2.0 * 6f32.sqrt()).abs() < 1e-4 && b);
        assert!(!bounds(&t, Some(&aabb), true).2, "NoFrustumCulling");
        assert!(!bounds(&t, None, false).2, "no bounds");
    }

    #[test]
    fn flashlight_gets_grid_candidates_even_with_lamp_shadows_off() {
        let mut app = App::new();
        app.insert_resource(LightShadows { choice: 0 });
        app.init_resource::<LightShadowsIdle>();
        app.init_resource::<HoldLightShadowMaps>();
        app.init_resource::<NvfShadowCasterCandidates>();
        app.add_systems(Update, caster_candidates.run_if(casters_needed));

        let near_mesh = app
            .world_mut()
            .spawn((Mesh3d::default(), GlobalTransform::from_xyz(100.0, 0.0, 0.0), Aabb::from_min_max(Vec3::splat(-10.0), Vec3::splat(10.0))))
            .id();
        let far_mesh = app
            .world_mut()
            .spawn((Mesh3d::default(), GlobalTransform::from_xyz(9000.0, 0.0, 0.0), Aabb::from_min_max(Vec3::splat(-10.0), Vec3::splat(10.0))))
            .id();
        let flashlight = app
            .world_mut()
            .spawn((PlayerFlashlight, SpotLight { range: 1200.0, shadow_maps_enabled: true, ..default() }, GlobalTransform::from_xyz(0.0, 0.0, 0.0)))
            .id();

        app.update();
        let out = app.world().resource::<NvfShadowCasterCandidates>();
        let list = out.lights.get(&flashlight).expect("flashlight receives candidates");
        assert!(list.contains(&near_mesh), "near caster included");
        assert!(!list.contains(&far_mesh), "far caster excluded");

        // Despawning the flashlight with ALCS off runs one wind-down pass to clear candidates.
        app.world_mut().despawn(flashlight);
        app.update();
        assert!(app.world().resource::<NvfShadowCasterCandidates>().lights.is_empty());

        // An unshadowed Pip-Boy light never wakes the grid when ALCS is off.
        let unshadowed = app
            .world_mut()
            .spawn((PlayerFlashlight, PointLight { range: 1200.0, shadow_maps_enabled: false, ..default() }, GlobalTransform::from_xyz(0.0, 0.0, 0.0)))
            .id();
        app.update();
        assert!(app.world().resource::<NvfShadowCasterCandidates>().lights.is_empty());
        app.world_mut().despawn(unshadowed);
    }

    #[test]
    fn grass_chunks_are_excluded_from_local_lamp_caster_candidates() {
        let mut app = App::new();
        app.insert_resource(LightShadows { choice: 1 });
        let mut hold = HoldLightShadowMaps::default();
        let lamp = app
            .world_mut()
            .spawn((
                GlobalTransform::from(Transform::from_xyz(0.0, 100.0, 0.0)),
                PointLight { shadow_maps_enabled: true, range: 600.0, ..default() },
            ))
            .id();
        hold.slots.insert(lamp, 0);
        app.insert_resource(hold);
        app.init_resource::<NvfShadowCasterCandidates>();
        app.add_systems(Update, caster_candidates);

        let prop = app
            .world_mut()
            .spawn((
                Mesh3d::default(),
                GlobalTransform::from(Transform::from_xyz(50.0, 0.0, 0.0)),
                Aabb::from_min_max(Vec3::splat(-20.0), Vec3::splat(20.0)),
            ))
            .id();
        let grass = app
            .world_mut()
            .spawn((
                Mesh3d::default(),
                crate::grass::GrassChunk::test_stub(),
                GlobalTransform::from(Transform::from_xyz(0.0, 0.0, 0.0)),
                Aabb::from_min_max(Vec3::splat(-1024.0), Vec3::splat(1024.0)),
            ))
            .id();

        // Initial grid build (`all` query).
        app.update();
        let out = app.world().resource::<NvfShadowCasterCandidates>();
        let list = out.lights.get(&lamp).expect("lamp candidates populated");
        assert!(list.contains(&prop), "normal mesh within lamp range is included");
        assert!(!list.contains(&grass), "GrassChunk must stay out of local lamp shadow cubemaps");

        // Incremental update (`changed` query) after spawning another GrassChunk.
        let grass2 = app
            .world_mut()
            .spawn((
                Mesh3d::default(),
                crate::grass::GrassChunk::test_stub(),
                GlobalTransform::from(Transform::from_xyz(20.0, 0.0, 20.0)),
                Aabb::from_min_max(Vec3::splat(-1024.0), Vec3::splat(1024.0)),
            ))
            .id();
        app.update();
        let list = app.world().resource::<NvfShadowCasterCandidates>().lights.get(&lamp).unwrap();
        assert!(list.contains(&prop));
        assert!(!list.contains(&grass) && !list.contains(&grass2), "incremental GrassChunk updates stay excluded");
    }

    /// A prop and a grass chunk beside a light, both casters bevy_light's
    /// `check_point_light_mesh_visibility` takes without its frustum tests
    /// (`NoFrustumCulling`), so only which casters it may consider decides.
    fn prop_and_grass(world: &mut World) -> (Entity, Entity) {
        bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let caster = |x: f32| {
            (
                Mesh3d::default(),
                InheritedVisibility::VISIBLE,
                ViewVisibility::default(),
                GlobalTransform::from(Transform::from_xyz(x, 0.0, 0.0)),
                Aabb::from_min_max(Vec3::splat(-20.0), Vec3::splat(20.0)),
                NoFrustumCulling,
            )
        };
        let prop = world.spawn(caster(50.0)).id();
        let grass = world.spawn((caster(0.0), crate::grass::GrassChunk::test_stub())).id();
        (prop, grass)
    }

    #[test]
    fn grass_stays_out_of_the_flashlights_shadow_map() {
        use bevy::ecs::system::RunSystemOnce;
        use bevy::light::{check_point_light_mesh_visibility, NvfShadowLightsShown};
        // The flashlight: a shadowed spot light with no lamp slot, so no candidates; bevy_light
        // searches every caster for it (`NvfShadowLightsShown` stands in for a camera seeing it).
        let mut world = World::new();
        let (prop, grass) = prop_and_grass(&mut world);
        let flashlight = world
            .spawn((GlobalTransform::from(Transform::from_xyz(0.0, 100.0, 0.0)), SpotLight { shadow_maps_enabled: true, range: 1400.0, ..default() }))
            .id();
        world.init_resource::<NvfShadowCasterCandidates>();
        world.insert_resource(NvfShadowLightsShown { lights: [flashlight].into_iter().collect() });
        world.run_system_once(check_point_light_mesh_visibility).unwrap();
        let seen = &world.get::<bevy::camera::visibility::VisibleMeshEntities>(flashlight).unwrap().entities;
        assert!(seen.contains(&prop), "a prop by the flashlight casts into its map: {seen:?}");
        assert!(!seen.contains(&grass), "grass casts for the sun and the moon only (#6075): {seen:?}");
    }

    #[test]
    fn grass_stays_out_of_lamp_maps_with_the_grid_off_or_listed() {
        use bevy::camera::visibility::CubemapVisibleEntities;
        use bevy::ecs::system::RunSystemOnce;
        use bevy::light::{check_point_light_mesh_visibility, NvfShadowLightsShown};
        for listed in [false, true] {
            let mut world = World::new();
            let (prop, grass) = prop_and_grass(&mut world);
            let lamp = world
                .spawn((GlobalTransform::from(Transform::from_xyz(0.0, 100.0, 0.0)), PointLight { shadow_maps_enabled: true, range: 600.0, ..default() }))
                .id();
            // `NVF_LIGHT_SHADOW_CASTER_GRID=0` leaves the candidates empty (bevy_light's search
            // of every caster); a list naming the grass anyway must not bring it in either.
            let mut candidates = NvfShadowCasterCandidates::default();
            if listed {
                candidates.lights.insert(lamp, vec![prop, grass]);
            }
            world.insert_resource(candidates);
            world.insert_resource(NvfShadowLightsShown { lights: [lamp].into_iter().collect() });
            world.run_system_once(check_point_light_mesh_visibility).unwrap();
            let faces = world.get::<CubemapVisibleEntities>(lamp).unwrap();
            assert!(faces.iter().all(|f| f.entities.contains(&prop)), "listed={listed}: the prop casts on every face");
            assert!(faces.iter().all(|f| !f.entities.contains(&grass)), "listed={listed}: grass casts into no lamp map (#6075)");
        }
    }
}
