//! Provides component types for lighting a bevy scene. This includes the usual
//! directional, point, and spot lights, as well as light probes, atmosphere,
//! other volumetrics, and shadow configuration.

extern crate alloc;

use bevy_app::{App, Plugin, PostUpdate, Update};
use bevy_asset::{AssetApp, AssetEventSystems};
use bevy_camera::{
    primitives::{Aabb, CascadesFrusta, CubemapFrusta, Frustum, Sphere},
    visibility::{
        CascadesVisibleEntities, CubemapVisibleEntities, InheritedVisibility, NoCpuCulling,
        NoFrustumCulling, RenderLayers, ViewVisibility, VisibilityRange, VisibilitySystems,
        VisibleEntities, VisibleEntityRanges, VisibleMeshEntities,
    },
    Camera, Camera3d, CameraUpdateSystems, RenderTarget, ShadowLodOrigin,
};
use bevy_ecs::{entity::EntityHashSet, prelude::*, system::QueryLens};
#[cfg(feature = "bevy_gizmos")]
use bevy_gizmos::frustum::FrustumGizmoSystems;
use bevy_log::warn_once;
use bevy_math::Vec3A;
use bevy_mesh::Mesh3d;
use bevy_reflect::prelude::*;
use bevy_transform::{components::GlobalTransform, TransformSystems};
use bevy_utils::Parallel;
use core::any::TypeId;
use smallvec::{smallvec, SmallVec};

pub mod cluster;
use cluster::assign::assign_objects_to_clusters;
pub use cluster::ClusteredDecal;
mod ambient_light;
pub use ambient_light::{AmbientLight, GlobalAmbientLight};
use bevy_camera::visibility::SetViewVisibility;

mod probe;
pub use probe::{
    automatically_add_parallax_correction_components, AtmosphereEnvironmentMapLight,
    EnvironmentMapLight, GeneratedEnvironmentMapLight, IrradianceVolume, LightProbe,
    ParallaxCorrection, Skybox,
};
pub mod atmosphere;
pub use atmosphere::Atmosphere;
mod volumetric;
pub use volumetric::{FogVolume, VolumetricFog, VolumetricLight};
pub mod cascade;
use cascade::build_directional_light_cascades;
pub use cascade::{CascadeShadowConfig, CascadeShadowConfigBuilder, Cascades};
mod point_light;
pub use point_light::{
    update_point_light_frusta, PointLight, PointLightShadowMap, PointLightTexture,
};
mod spot_light;
pub use spot_light::{
    orthonormalize, spot_light_clip_from_view, spot_light_world_from_view,
    update_spot_light_frusta, SpotLight, SpotLightTexture,
};
mod directional_light;
pub use directional_light::{
    update_directional_light_frusta, DirectionalLight, DirectionalLightShadowMap,
    DirectionalLightTexture, SunDisk,
};
mod rect_light;
pub use rect_light::RectLight;
/// Provides gizmo drawing for visualizing light positions.
#[cfg(feature = "bevy_gizmos")]
pub mod gizmos;

/// The light prelude.
///
/// This includes the most common types in this crate, re-exported for your convenience.
pub mod prelude {
    #[doc(hidden)]
    pub use crate::{
        light_consts, AmbientLight, DirectionalLight, EnvironmentMapLight,
        GeneratedEnvironmentMapLight, GlobalAmbientLight, LightProbe, PointLight, RectLight,
        SpotLight,
    };

    #[doc(hidden)]
    #[cfg(feature = "bevy_gizmos")]
    pub use crate::gizmos::{LightGizmoColor, LightGizmoConfigGroup, ShowLightGizmo};
}

use crate::{
    atmosphere::{extract_chromatic_phase_textures, ScatteringMedium},
    cluster::{add_light_probe_and_decal_aabbs, ClusterVisibilityClass, Clusters},
    directional_light::validate_shadow_map_size,
    point_light::update_point_light_bounding_spheres,
    spot_light::update_spot_light_bounding_spheres,
};

/// Constants for operating with the light units: lumens, and lux.
pub mod light_consts {
    /// Approximations for converting the wattage of lamps to lumens.
    ///
    /// The **lumen** (symbol: **lm**) is the unit of [luminous flux], a measure
    /// of the total quantity of [visible light] emitted by a source per unit of
    /// time, in the [International System of Units] (SI).
    ///
    /// For more information, see [wikipedia](https://en.wikipedia.org/wiki/Lumen_(unit))
    ///
    /// [luminous flux]: https://en.wikipedia.org/wiki/Luminous_flux
    /// [visible light]: https://en.wikipedia.org/wiki/Visible_light
    /// [International System of Units]: https://en.wikipedia.org/wiki/International_System_of_Units
    pub mod lumens {
        /// The conversion factor used to determine how many lumens a typical LED light of a given wattage produces.
        pub const LUMENS_PER_LED_WATTS: f32 = 90.0;
        /// The conversion factor used to determine how many lumens a typical incandescent light of a given wattage produces.
        pub const LUMENS_PER_INCANDESCENT_WATTS: f32 = 13.8;
        /// The conversion factor used to determine how many lumens a typical halogen light of a given wattage produces.
        pub const LUMENS_PER_HALOGEN_WATTS: f32 = 19.8;
        /// 1,000,000 lumens is a very large "cinema light" capable of registering brightly at Bevy's
        /// default [`bevy_camera::Exposure::BLENDER`] exposure level. For "indoor lighting" with a lower exposure,
        /// this would be way too bright.
        pub const VERY_LARGE_CINEMA_LIGHT: f32 = 1_000_000.0;
    }

    /// Predefined for lux values in several locations.
    ///
    /// The **lux** (symbol: **lx**) is the unit of [illuminance], or [luminous flux] per unit area,
    /// in the [International System of Units] (SI). It is equal to one lumen per square meter.
    ///
    /// For more information, see [wikipedia](https://en.wikipedia.org/wiki/Lux)
    ///
    /// [illuminance]: https://en.wikipedia.org/wiki/Illuminance
    /// [luminous flux]: https://en.wikipedia.org/wiki/Luminous_flux
    /// [International System of Units]: https://en.wikipedia.org/wiki/International_System_of_Units
    pub mod lux {
        /// The amount of light (lux) in a moonless, overcast night sky. (starlight)
        pub const MOONLESS_NIGHT: f32 = 0.0001;
        /// The amount of light (lux) during a full moon on a clear night.
        pub const FULL_MOON_NIGHT: f32 = 0.05;
        /// The amount of light (lux) during the dark limit of civil twilight under a clear sky.
        pub const CIVIL_TWILIGHT: f32 = 3.4;
        /// The amount of light (lux) in family living room lights.
        pub const LIVING_ROOM: f32 = 50.;
        /// The amount of light (lux) in an office building's hallway/toilet lighting.
        pub const HALLWAY: f32 = 80.;
        /// The amount of light (lux) in very dark overcast day
        pub const DARK_OVERCAST_DAY: f32 = 100.;
        /// The amount of light (lux) in an office.
        pub const OFFICE: f32 = 320.;
        /// The amount of light (lux) during sunrise or sunset on a clear day.
        pub const CLEAR_SUNRISE: f32 = 400.;
        /// The amount of light (lux) on an overcast day; typical TV studio lighting
        pub const OVERCAST_DAY: f32 = 1000.;
        /// The amount of light (lux) from ambient daylight (not direct sunlight).
        /// This is the default for [`DirectionalLight`](crate::DirectionalLight)s in Bevy.
        pub const AMBIENT_DAYLIGHT: f32 = 10_000.;
        /// The amount of light (lux) in full daylight (not direct sun).
        pub const FULL_DAYLIGHT: f32 = 20_000.;
        /// The amount of light (lux) in direct sunlight.
        pub const DIRECT_SUNLIGHT: f32 = 100_000.;
        /// The amount of light (lux) of raw sunlight, not filtered by the atmosphere.
        pub const RAW_SUNLIGHT: f32 = 130_000.;
    }
}

/// Sets up all the light visibility and clustering infrastructure needed for rendering lights.
#[derive(Default)]
pub struct LightPlugin;

impl Plugin for LightPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GlobalAmbientLight>()
            .init_resource::<DirectionalLightShadowMap>()
            .init_resource::<PointLightShadowMap>()
            .init_asset::<ScatteringMedium>()
            .register_required_components::<Camera3d, Clusters>()
            .configure_sets(
                PostUpdate,
                SimulationLightSystems::CheckLightVisibility
                    .ambiguous_with(SimulationLightSystems::CheckLightVisibility),
            )
            .configure_sets(
                PostUpdate,
                SimulationLightSystems::AssignLightsToClusters
                    .before(bevy_app::TransformGizmoRenderStep),
            )
            .add_systems(Update, automatically_add_parallax_correction_components)
            .add_systems(
                PostUpdate,
                (
                    validate_shadow_map_size.before(build_directional_light_cascades),
                    assign_objects_to_clusters
                        .in_set(SimulationLightSystems::AssignLightsToClusters)
                        .after(TransformSystems::Propagate)
                        .after(VisibilitySystems::CheckVisibility)
                        .after(CameraUpdateSystems),
                    update_directional_light_frusta
                        .in_set(SimulationLightSystems::UpdateLightFrusta)
                        // This must run after CheckVisibility because it relies on `ViewVisibility`
                        .after(VisibilitySystems::CheckVisibility)
                        .after(TransformSystems::Propagate)
                        .after(SimulationLightSystems::UpdateDirectionalLightCascades)
                        // We assume that no entity will be both a directional light and a spot light,
                        // so these systems will run independently of one another.
                        // FIXME: Add an archetype invariant for this https://github.com/bevyengine/bevy/issues/1481.
                        .ambiguous_with(update_spot_light_frusta),
                    update_point_light_frusta
                        .in_set(SimulationLightSystems::UpdateLightFrusta)
                        .after(TransformSystems::Propagate)
                        .after(SimulationLightSystems::AssignLightsToClusters),
                    #[cfg(feature = "bevy_gizmos")]
                    update_spot_light_frusta
                        .in_set(SimulationLightSystems::UpdateLightFrusta)
                        .before(FrustumGizmoSystems)
                        .after(TransformSystems::Propagate)
                        .after(SimulationLightSystems::AssignLightsToClusters),
                    #[cfg(not(feature = "bevy_gizmos"))]
                    update_spot_light_frusta
                        .in_set(SimulationLightSystems::UpdateLightFrusta)
                        .after(TransformSystems::Propagate)
                        .after(SimulationLightSystems::AssignLightsToClusters),
                    (
                        check_dir_light_mesh_visibility,
                        check_point_light_mesh_visibility,
                    )
                        .in_set(SimulationLightSystems::CheckLightVisibility)
                        .after(VisibilitySystems::CalculateBounds)
                        .after(TransformSystems::Propagate)
                        .after(SimulationLightSystems::UpdateLightFrusta)
                        // Lights can "see" entities and mark them as visible. This is done to
                        // correctly render shadows for entities that are not in view of a camera,
                        // but must be renderable to cast shadows. Because of this, we need to check
                        // entity visibility and mark as visible before they can be hidden.
                        .after(VisibilitySystems::CheckVisibility)
                        .before(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
                    (
                        update_point_light_bounding_spheres.after(TransformSystems::Propagate),
                        update_spot_light_bounding_spheres.after(TransformSystems::Propagate),
                        add_light_probe_and_decal_aabbs,
                    )
                        .in_set(SimulationLightSystems::UpdateBounds)
                        .before(VisibilitySystems::UpdateFrusta),
                    build_directional_light_cascades
                        .in_set(SimulationLightSystems::UpdateDirectionalLightCascades)
                        .after(TransformSystems::Propagate)
                        .before(bevy_app::TransformGizmoRenderStep)
                        .after(CameraUpdateSystems),
                    extract_chromatic_phase_textures.after(AssetEventSystems),
                ),
            );

        #[cfg(feature = "bevy_gizmos")]
        app.add_plugins(gizmos::LightGizmoPlugin);
    }
}

/// A convenient alias for `Or<(With<PointLight>, With<SpotLight>,
/// With<DirectionalLight>, With<RectLight>)>`, for use with [`bevy_camera::visibility::VisibleEntities`].
pub type WithLight = Or<(
    With<PointLight>,
    With<SpotLight>,
    With<DirectionalLight>,
    With<RectLight>,
)>;

/// Add this component to make a [`Mesh3d`] not cast shadows.
#[derive(Debug, Component, Reflect, Default, Clone, PartialEq)]
#[reflect(Component, Default, Debug, Clone, PartialEq)]
pub struct NotShadowCaster;
/// Add this component to make a [`Mesh3d`] not receive shadows.
///
/// **Note:** If you're using diffuse transmission, setting [`NotShadowReceiver`] will
/// cause both “regular” shadows as well as diffusely transmitted shadows to be disabled,
/// even when [`TransmittedShadowReceiver`] is being used.
#[derive(Debug, Component, Reflect, Default, Clone)]
#[reflect(Component, Default, Debug)]
pub struct NotShadowReceiver;
/// Add this component to make a [`Mesh3d`] using a PBR material with `StandardMaterial::diffuse_transmission > 0.0`
/// receive shadows on its diffuse transmission lobe. (i.e. its “backside”)
///
/// Not enabled by default, as it requires carefully setting up `StandardMaterial::thickness`
/// (and potentially even baking a thickness texture!) to match the geometry of the mesh, in order to avoid self-shadow artifacts.
///
/// **Note:** Using [`NotShadowReceiver`] overrides this component.
#[derive(Debug, Component, Reflect, Default, Clone)]
#[reflect(Component, Default, Debug)]
pub struct TransmittedShadowReceiver;

/// Add this component to a [`Camera3d`]
/// to control how to anti-alias shadow edges.
///
/// The different modes use different approaches to
/// [Percentage Closer Filtering](https://developer.nvidia.com/gpugems/gpugems/part-ii-lighting-and-shadows/chapter-11-shadow-map-antialiasing).
#[derive(Debug, Component, Reflect, Clone, Copy, PartialEq, Eq, Default)]
#[reflect(Component, Default, Debug, PartialEq, Clone)]
pub enum ShadowFilteringMethod {
    /// Hardware 2x2.
    ///
    /// Fast but poor quality.
    Hardware2x2,
    /// Approximates a fixed Gaussian blur, good when TAA isn't in use.
    ///
    /// Good quality, good performance.
    ///
    /// For directional and spot lights, this uses a [method by Ignacio Castaño
    /// for *The Witness*] using 9 samples and smart filtering to achieve the same
    /// as a regular 5x5 filter kernel.
    ///
    /// [method by Ignacio Castaño for *The Witness*]: https://web.archive.org/web/20230210095515/http://the-witness.net/news/2013/09/shadow-mapping-summary-part-1/
    #[default]
    Gaussian,
    /// A randomized filter that varies over time, good when TAA is in use.
    ///
    /// Good quality when used with `TemporalAntiAliasing`
    /// and good performance.
    ///
    /// For directional and spot lights, this uses a [method by Jorge Jimenez for
    /// *Call of Duty: Advanced Warfare*] using 8 samples in spiral pattern,
    /// randomly-rotated by interleaved gradient noise with spatial variation.
    ///
    /// [method by Jorge Jimenez for *Call of Duty: Advanced Warfare*]: https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare/
    Temporal,
}

/// System sets used to run light-related systems.
#[derive(Debug, Hash, PartialEq, Eq, Clone, SystemSet)]
pub enum SimulationLightSystems {
    /// The set that adds AABBs and bounding spheres to clustered objects.
    UpdateBounds,
    /// After this set, all lights have been clustered.
    AssignLightsToClusters,
    /// After this set, all directional light cascades are up to date.
    UpdateDirectionalLightCascades,
    /// After this set, the frusta of shadow-casting point lights, spot lights, and directional lights are up to date.
    UpdateLightFrusta,
    /// System order ambiguities between systems in this set are ignored:
    /// the order of systems within this set is irrelevant, as the various visibility-checking systems
    /// assumes that their operations are irreversible during the frame.
    CheckLightVisibility,
}

/// NVForever small casters (graphics pass 2026-11-23): a sun shadow caster whose bounding
/// radius is below this many texels of a cascade's map is left out of that cascade. With
/// the Smooth filter's 3x3 kernel such a shadow is a faint smudge of a few texels at most.
/// `NVF_SMALL_CASTER_TEXELS=<n>` (0 turns it off); default 1.
pub fn nvf_small_caster_texels() -> f32 {
    static TEXELS: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *TEXELS.get_or_init(|| std::env::var("NVF_SMALL_CASTER_TEXELS").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0f32).max(0.0))
}

/// NVForever: when secondary cameras (water mirror and/or B42 Optics extra cameras) share
/// the main camera's directional shadow maps this frame, `share_mirror_casters` overwrites
/// their caster lists right after `check_dir_light_mesh_visibility`, and held cascades
/// (`HoldDirectionalShadowMaps`) keep their previous frame's caster lists intact instead of
/// re-culling 10k+ meshes [design].
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvfSkipDirLightShadowView {
    /// Views whose directional shadow caster lists are overwritten by `share_mirror_casters`.
    pub views: [Option<Entity>; 4],
    /// Bitmask of held directional shadow cascades whose previous caster lists stay intact.
    pub held_mask: u32,
}

impl NvfSkipDirLightShadowView {
    /// Whether the view receives the donor cascade lists.
    pub fn skips(&self, view: Entity) -> bool {
        self.views.contains(&Some(view))
    }

    /// Whether there are any donor cascade recipients.
    pub fn any_views(&self) -> bool {
        self.views.iter().any(Option::is_some)
    }

    /// Clear the recipients for the next frame.
    pub fn clear_views(&mut self) {
        self.views = [None; 4];
    }

    /// Register a recipient if a slot is available.
    pub fn push_view(&mut self, view: Entity) {
        if self.skips(view) {
            return;
        }
        if let Some(slot) = self.views.iter_mut().find(|s| s.is_none()) {
            *slot = Some(view);
        }
    }
}

/// NVForever: per-cascade 2D light-space convex hull of the camera frustum slice
/// (`sky::prepare_sun_slice_hulls`). Checking it inside `check_dir_light_mesh_visibility`
/// before pushing to `defer_visible_entities_queue` prevents thousands of shadow casters
/// outside the slice hull from being marked `ViewVisibility::VISIBLE` on drawn frames and
/// then flipped back to `HIDDEN` on held cascade frames (avoiding GPU mesh instance churn)
/// [design].
#[derive(Clone, Debug)]
pub struct NvfDirLightSliceHull {
    /// Light-space X basis axis in world coordinates.
    pub lx: Vec3A,
    /// Light-space Y basis axis in world coordinates.
    pub ly: Vec3A,
    /// Conservative margin in world units around the slice outline for shadow filtering.
    pub margin: f32,
    /// Precomputed convex-hull edges `(outward_normal, abs_normal, support_limit)`.
    pub edges: Vec<(bevy_math::Vec2, bevy_math::Vec2, f32)>,
}

/// Resource storing per-`(light, view)` cascade slice hulls for [`check_dir_light_mesh_visibility`].
#[derive(Resource, Default, Clone, Debug)]
pub struct NvfDirLightSliceHulls {
    /// `(light_entity, view_entity, per_cascade_hulls)` entries for the current frame.
    pub entries: Vec<(Entity, Entity, Vec<Option<NvfDirLightSliceHull>>)>,
}

/// Updates the visibility for [`DirectionalLight`]s so that shadow map
/// rendering can work.
///
/// This only processes entities without [`NoCpuCulling`]. Entities with
/// [`NoCpuCulling`] receive no view-specific processing in the main world.
pub fn check_dir_light_mesh_visibility(
    mut directional_lights: Query<
        (
            Entity,
            &DirectionalLight,
            &CascadesFrusta,
            &mut CascadesVisibleEntities,
            Option<&RenderLayers>,
            &ViewVisibility,
            // NVForever small casters: each cascade's texel size.
            Option<&Cascades>,
        ),
        Without<SpotLight>,
    >,
    mut mesh_queries: ParamSet<(
        Query<
            (
                Entity,
                &InheritedVisibility,
                Option<&ViewVisibility>,
                Option<&RenderLayers>,
                Option<&Aabb>,
                Option<&GlobalTransform>,
                Has<VisibilityRange>,
                Has<NoFrustumCulling>,
            ),
            (
                Without<NotShadowCaster>,
                Without<DirectionalLight>,
                Without<NoCpuCulling>,
                With<Mesh3d>,
            ),
        >,
        Query<&mut ViewVisibility, (Without<DirectionalLight>, With<Mesh3d>)>,
    )>,
    visible_entity_ranges: Option<Res<VisibleEntityRanges>>,
    skip_shadow_view: Option<Res<NvfSkipDirLightShadowView>>,
    slice_hulls: Option<Res<NvfDirLightSliceHulls>>,
    mut defer_visible_entities_queue: Local<Parallel<Vec<Entity>>>,
    mut view_visible_entities_queue: Local<Parallel<Vec<Vec<Entity>>>>,
) {
    let visible_entity_ranges = visible_entity_ranges.as_deref();
    let skip_shadow_view = skip_shadow_view.as_deref();
    let held_mask = skip_shadow_view.map_or(0, |s| s.held_mask);
    let slice_hulls = slice_hulls.as_deref();

    let small_texels = nvf_small_caster_texels();
    for (
        light_entity,
        directional_light,
        frusta,
        mut visible_entities,
        maybe_view_mask,
        light_view_visibility,
        cascades,
    ) in &mut directional_lights
    {
        let mut had_matching_view = Vec::with_capacity(visible_entities.entities.len());
        let mut views_to_remove = Vec::new();
        for (view, cascade_view_entities) in &mut visible_entities.entities {
            match frusta.frusta.get(view) {
                Some(view_frusta) => {
                    if cascade_view_entities.len() == view_frusta.len() {
                        had_matching_view.push(*view);
                    }
                    cascade_view_entities.resize(view_frusta.len(), Default::default());
                }
                None => views_to_remove.push(*view),
            };
        }
        for (view, frusta) in &frusta.frusta {
            visible_entities
                .entities
                .entry(*view)
                .or_insert_with(|| vec![VisibleMeshEntities::default(); frusta.len()]);
        }

        for v in views_to_remove {
            visible_entities.entities.remove(&v);
        }

        // NOTE: If shadow mapping is disabled for the light then it must have no visible entities
        if !directional_light.shadow_maps_enabled || !light_view_visibility.get() {
            visible_entities.entities.clear();
            continue;
        }

        let view_mask = maybe_view_mask.unwrap_or_default();

        for (view, view_frusta) in &frusta.frusta {
            if skip_shadow_view.is_some_and(|s| s.skips(*view)) {
                continue;
            }
            let view_held_mask = if held_mask != 0 && had_matching_view.contains(view) {
                held_mask
            } else {
                0
            };
            let active_cascades: SmallVec<[usize; 8]> = (0..view_frusta.len())
                .filter(|&c| c >= 32 || (view_held_mask & (1u32 << c)) == 0)
                .collect();
            if !active_cascades.is_empty() {
                // NVForever small casters: per cascade, squared bounding radius below which a
                // caster is left out of its map (0: none), avoiding 4 sqrts per mesh [design].
                let mut min_radius_sq = [0.0f32; 8];
                // NVForever fast ortho X/Y pre-reject: light-space orthographic rows 0 and 1
                // from `Cascade::clip_from_world` so far meshes reject in 4 SIMD dots before
                // full 6-plane OBB frustum intersection [design].
                let mut ortho_xy: [Option<(Vec3A, f32, Vec3A, f32)>; 8] =
                    [None; 8];
                if let Some(cs) = cascades.and_then(|c| c.cascades.get(view)) {
                    for (idx, c) in cs.iter().enumerate().take(8) {
                        let r = small_texels * c.texel_size;
                        min_radius_sq[idx] = r * r;
                        let m = c.clip_from_world;
                        let r3 = m.row(3);
                        if r3 == bevy_math::Vec4::W {
                            let r0 = m.row(0);
                            let r1 = m.row(1);
                            let r0_xyz = Vec3A::new(r0.x, r0.y, r0.z);
                            let r1_xyz = Vec3A::new(r1.x, r1.y, r1.z);
                            if r0_xyz.length_squared() > 0.0 && r1_xyz.length_squared() > 0.0 {
                                ortho_xy[idx] = Some((r0_xyz, r0.w, r1_xyz, r1.w));
                            }
                        }
                    }
                }
                let min_active_radius_sq = active_cascades
                    .iter()
                    .map(|&c| min_radius_sq.get(c).copied().unwrap_or(0.0))
                    .fold(f32::INFINITY, f32::min);
                let min_active_radius_sq = if min_active_radius_sq.is_finite() {
                    min_active_radius_sq
                } else {
                    0.0
                };
                // Conservative 2D light-space (X/Y, invariant along the infinite sun ray so
                // casters behind the near plane are never rejected) union envelope across
                // all active orthographic cascades.
                let union_envelope = build_active_ortho_envelope(&active_cascades, &ortho_xy);
                let view_slice_hulls: Option<&[Option<NvfDirLightSliceHull>]> = slice_hulls
                    .and_then(|h| {
                        h.entries
                            .iter()
                            .find(|(l, v, _)| *l == light_entity && *v == *view)
                            .map(|(_, _, list)| list.as_slice())
                    });
                // Resize any per-thread buffer left at a stale state from a prior frame.
                // Threads receiving no work this frame won't run the `init` closure from `par_iter`, and without this
                // their buffer might be indexed out-of-bounds during collection if the number of cascades has increased.
                for thread_queue in view_visible_entities_queue.iter_mut() {
                    thread_queue.resize(view_frusta.len(), Vec::default());
                }

                let visible_entity_query = mesh_queries.p0();
                visible_entity_query.par_iter().for_each_init(
                    || {
                        let mut entities = view_visible_entities_queue.borrow_local_mut();
                        entities.resize(view_frusta.len(), Vec::default());
                        (defer_visible_entities_queue.borrow_local_mut(), entities)
                    },
                    |(defer_visible_entities_local_queue, view_visible_entities_local_queue),
                     (
                        entity,
                        inherited_visibility,
                        maybe_view_visibility,
                        maybe_entity_mask,
                        maybe_aabb,
                        maybe_transform,
                        has_visibility_range,
                        has_no_frustum_culling,
                    )| {
                        if !inherited_visibility.get() {
                            return;
                        }

                        let entity_mask = maybe_entity_mask.unwrap_or_default();
                        if !view_mask.intersects(entity_mask) {
                            return;
                        }

                        // Check visibility ranges.
                        if has_visibility_range
                            && visible_entity_ranges.is_some_and(|visible_entity_ranges| {
                                !visible_entity_ranges.entity_is_in_range_of_view(entity, *view)
                            })
                        {
                            return;
                        }

                        let already_visible = maybe_view_visibility.is_some_and(|v| v.get());

                        if let (Some(aabb), Some(transform)) = (maybe_aabb, maybe_transform) {
                            // NVForever small casters: squared world bounding radius, hoisted affine.
                            let affine = transform.affine();
                            let ax = affine.matrix3.x_axis;
                            let ay = affine.matrix3.y_axis;
                            let az = affine.matrix3.z_axis;
                            let scale_sq = ax
                                .length_squared()
                                .max(ay.length_squared())
                                .max(az.length_squared());
                            let radius_sq = aabb.half_extents.length_squared() * scale_sq;
                            if !has_no_frustum_culling && radius_sq < min_active_radius_sq {
                                return;
                            }
                            let world_c = affine.transform_point3a(aabb.center);
                            if !has_no_frustum_culling
                                && let Some(env) = union_envelope
                                && !env.intersects_sphere(
                                    world_c, enclosing_radius_sq(ax, ay, az, aabb.half_extents),
                                )
                            {
                                return;
                            }
                            let h = aabb.half_extents;
                            let mut visible = false;
                            for &cascade in &active_cascades {
                                let frustum = &view_frusta[cascade];
                                let frustum_visible_entities =
                                    &mut view_visible_entities_local_queue[cascade];
                                // NVForever small casters: under about a texel of this cascade's
                                // map, a caster's shadow is filtered away; it is left out.
                                if !has_no_frustum_culling
                                    && radius_sq < min_radius_sq.get(cascade).copied().unwrap_or(0.0)
                                {
                                    continue;
                                }
                                // NVForever fast ortho X/Y pre-reject before 6-plane OBB test [design].
                                if !has_no_frustum_culling
                                    && let Some(Some((r0_xyz, r0_w, r1_xyz, r1_w))) =
                                        ortho_xy.get(cascade)
                                {
                                    let cx = r0_xyz.dot(world_c) + *r0_w;
                                    let rx = r0_xyz.dot(ax).abs() * h.x
                                        + r0_xyz.dot(ay).abs() * h.y
                                        + r0_xyz.dot(az).abs() * h.z;
                                    if cx.abs() > 1.0001 + rx {
                                        continue;
                                    }
                                    let cy = r1_xyz.dot(world_c) + *r1_w;
                                    let ry = r1_xyz.dot(ax).abs() * h.x
                                        + r1_xyz.dot(ay).abs() * h.y
                                        + r1_xyz.dot(az).abs() * h.z;
                                    if cy.abs() > 1.0001 + ry {
                                        continue;
                                    }
                                }
                                // Disable near-plane culling, as a shadow caster could lie before the near plane.
                                if !has_no_frustum_culling
                                    && !frustum.intersects_obb(aabb, &affine, false, true)
                                {
                                    continue;
                                }
                                if let Some(Some(hull)) =
                                    view_slice_hulls.and_then(|list| list.get(cascade))
                                {
                                    let centre = bevy_math::Vec2::new(
                                        hull.lx.dot(world_c),
                                        hull.ly.dot(world_c),
                                    );
                                    let reach = bevy_math::Vec2::new(
                                        hull.lx.dot(ax).abs() * h.x
                                            + hull.lx.dot(ay).abs() * h.y
                                            + hull.lx.dot(az).abs() * h.z
                                            + hull.margin,
                                        hull.ly.dot(ax).abs() * h.x
                                            + hull.ly.dot(ay).abs() * h.y
                                            + hull.ly.dot(az).abs() * h.z
                                            + hull.margin,
                                    );
                                    if hull.edges.iter().any(|&(n, n_abs, limit)| {
                                        let support = n_abs.dot(reach);
                                        let tolerance = 8.0 * f32::EPSILON
                                            * (n_abs.dot(centre.abs()) + support + limit.abs());
                                        n.dot(centre) - support > limit + tolerance
                                    }) {
                                        continue;
                                    }
                                }
                                visible = true;

                                frustum_visible_entities.push(entity);
                            }
                            if visible && !already_visible {
                                defer_visible_entities_local_queue.push(entity);
                            }
                        } else {
                            if !already_visible {
                                defer_visible_entities_local_queue.push(entity);
                            }
                            for &cascade in &active_cascades {
                                view_visible_entities_local_queue[cascade].push(entity);
                            }
                        }
                    },
                );
            }
            // collect entities from parallel queue (keeping held cascades' lists intact)
            let mut held_defer = defer_visible_entities_queue.borrow_local_mut();
            for (view_dest_index, view_dest) in visible_entities
                .entities
                .get_mut(view)
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                if view_dest_index < 32 && (view_held_mask & (1u32 << view_dest_index)) != 0 {
                    // The texture is held, but its backing entities can leave this frame.
                    let meshes = mesh_queries.p0();
                    view_dest.entities.retain(|&entity| {
                        meshes.get(entity).is_ok_and(|(_, visibility, _, layers, ..)| {
                            visibility.get() && view_mask.intersects(layers.unwrap_or_default())
                        })
                    });
                    held_defer.extend_from_slice(&view_dest.entities);
                    continue;
                }
                view_dest.entities.clear();
                for thread_entity_queue in view_visible_entities_queue.iter_mut() {
                    view_dest
                        .entities
                        .append(&mut thread_entity_queue[view_dest_index]);
                }
                view_dest.shrink();
                view_dest.entities.sort_unstable();
            }
        }
    }

    let mut mesh_view_visibility = mesh_queries.p1();
    for entities in defer_visible_entities_queue.iter_mut() {
        let mut iter = mesh_view_visibility.iter_many_mut(entities.iter().copied());
        while let Some(item) = iter.fetch_next() {
            if let Ok(mut view_visibility) = item {
                view_visibility.set_visible();
            }
        }
        entities.clear();
    }
}

#[derive(Clone, Copy)]
struct ActiveOrthoEnvelope {
    lx: Vec3A,
    ly: Vec3A,
    cx: f32,
    hx: f32,
    cy: f32,
    hy: f32,
}

impl ActiveOrthoEnvelope {
    #[inline]
    fn intersects_sphere(self, world_c: Vec3A, radius_sq: f32) -> bool {
        let tolerance_x = 8.0 * f32::EPSILON * (self.lx.abs().dot(world_c.abs()) + self.cx.abs() + self.hx);
        let tolerance_y = 8.0 * f32::EPSILON * (self.ly.abs().dot(world_c.abs()) + self.cy.abs() + self.hy);
        let dx = (self.lx.dot(world_c) - self.cx).abs() - self.hx - tolerance_x;
        if dx > 0.0 && dx * dx > radius_sq {
            return false;
        }
        let dy = (self.ly.dot(world_c) - self.cy).abs() - self.hy - tolerance_y;
        !(dy > 0.0 && dy * dy > radius_sq)
    }
}

// A hierarchy can shear the affine basis. Componentwise absolute support encloses
// every transformed corner even when the basis columns are not orthogonal.
#[inline]
fn enclosing_radius_sq(ax: Vec3A, ay: Vec3A, az: Vec3A, half: Vec3A) -> f32 {
    let reach = ax.abs() * half.x + ay.abs() * half.y + az.abs() * half.z;
    reach.length_squared()
}

fn build_active_ortho_envelope(
    active_cascades: &[usize],
    ortho_xy: &[Option<(Vec3A, f32, Vec3A, f32)>],
) -> Option<ActiveOrthoEnvelope> {
    let &first = active_cascades.first()?;
    let (r0_xyz, r0_w, r1_xyz, r1_w) = (*ortho_xy.get(first)?)?;
    let inv_x = 1.0 / r0_xyz.length();
    let inv_y = 1.0 / r1_xyz.length();
    if !inv_x.is_finite() || !inv_y.is_finite() {
        return None;
    }
    let lx = r0_xyz * inv_x;
    let ly = r1_xyz * inv_y;
    let cx0 = -r0_w * inv_x;
    let hx0 = 1.0002 * inv_x;
    let cy0 = -r1_w * inv_y;
    let hy0 = 1.0002 * inv_y;
    let mut min_x = cx0 - hx0;
    let mut max_x = cx0 + hx0;
    let mut min_y = cy0 - hy0;
    let mut max_y = cy0 + hy0;

    for &cascade in &active_cascades[1..] {
        let (r0_xyz, r0_w, r1_xyz, r1_w) = (*ortho_xy.get(cascade)?)?;
        let inv_x = 1.0 / r0_xyz.length();
        let inv_y = 1.0 / r1_xyz.length();
        if !inv_x.is_finite() || !inv_y.is_finite() {
            return None;
        }
        // A tilted cascade can reach beyond this envelope arbitrarily far along
        // the sun ray. Use the per-cascade tests when the axes differ.
        if r0_xyz * inv_x != lx || r1_xyz * inv_y != ly {
            return None;
        }
        let cxi = -r0_w * inv_x;
        let hxi = 1.0002 * inv_x;
        let cyi = -r1_w * inv_y;
        let hyi = 1.0002 * inv_y;
        min_x = min_x.min(cxi - hxi);
        max_x = max_x.max(cxi + hxi);
        min_y = min_y.min(cyi - hyi);
        max_y = max_y.max(cyi + hyi);
    }

    Some(ActiveOrthoEnvelope {
        lx,
        ly,
        cx: 0.5 * (min_x + max_x),
        hx: 0.5 * (max_x - min_x),
        cy: 0.5 * (min_y + max_y),
        hy: 0.5 * (max_y - min_y),
    })
}

/// Updates the visibility for [`PointLight`]s and [`SpotLight`]s so that shadow
/// map rendering can work.
///
/// This only processes entities without [`NoCpuCulling`]. Entities with
/// [`NoCpuCulling`] receive no view-specific processing in the main world.
pub fn check_point_light_mesh_visibility(
    visible_point_lights: Query<&VisibleEntities>,
    mut point_lights: Query<(
        &PointLight,
        &GlobalTransform,
        &CubemapFrusta,
        &mut CubemapVisibleEntities,
        Option<&RenderLayers>,
    )>,
    mut spot_lights: Query<(
        &SpotLight,
        &GlobalTransform,
        &Frustum,
        &mut VisibleMeshEntities,
        Option<&RenderLayers>,
    )>,
    mut visible_entity_query: Query<
        (
            Entity,
            &InheritedVisibility,
            &mut ViewVisibility,
            Option<&RenderLayers>,
            Option<&Aabb>,
            Option<&GlobalTransform>,
            Has<VisibilityRange>,
            Has<NoFrustumCulling>,
        ),
        (
            Without<NotShadowCaster>,
            // NVForever directional shadow only: no point or spot light's caster.
            Without<NvfDirectionalShadowOnly>,
            Without<DirectionalLight>,
            Without<NoCpuCulling>,
            With<Mesh3d>,
        ),
    >,
    mut camera_query: Query<(Entity, &RenderTarget), With<Camera>>,
    mut shadow_lod_origin_query: Query<Entity, With<ShadowLodOrigin>>,
    mut point_and_spot_light_query: Query<Entity, Or<(With<PointLight>, With<SpotLight>)>>,
    visible_entity_ranges: Option<Res<VisibleEntityRanges>>,
    mut cubemap_visible_entities_queue: Local<Parallel<[Vec<Entity>; 6]>>,
    mut spot_visible_entities_queue: Local<Parallel<Vec<Entity>>>,
    mut checked_lights: Local<EntityHashSet>,
    // NVForever shadow caster candidates.
    nvf_candidates: Option<Res<NvfShadowCasterCandidates>>,
    // NVForever shown shadow lights: the lights shown, and their visibility.
    nvf_shown: Option<Res<NvfShadowLightsShown>>,
    mut nvf_light_visibility: Query<
        &mut ViewVisibility,
        (Or<(With<PointLight>, With<SpotLight>)>, Without<Mesh3d>),
    >,
) {
    checked_lights.clear();

    let shadow_lod_origin = get_shadow_lod_origin(
        camera_query.transmute_lens_filtered(),
        shadow_lod_origin_query.transmute_lens_filtered(),
        point_and_spot_light_query.transmute_lens_filtered(),
    );

    let visible_entity_ranges = visible_entity_ranges.as_deref();
    // NVForever shown shadow lights: after the lights the cameras see, those shown (made
    // visible here, so their shadow maps are extracted and drawn too).
    let nvf_shown = nvf_shown.as_deref().map(|shown| &shown.lights);
    let nvf_lights = visible_point_lights
        .iter()
        .flat_map(|visible_lights| visible_lights.get(TypeId::of::<ClusterVisibilityClass>()).iter().copied())
        .chain(nvf_shown.into_iter().flat_map(|shown| shown.iter().copied()));
    {
        for light_entity in nvf_lights {
            if !checked_lights.insert(light_entity) {
                continue;
            }
            if nvf_shown.is_some_and(|shown| shown.contains(&light_entity)) {
                if let Ok(mut view_visibility) = nvf_light_visibility.get_mut(light_entity) {
                    view_visibility.set_visible();
                }
            }

            // Point lights
            if let Ok((
                point_light,
                transform,
                cubemap_frusta,
                mut cubemap_visible_entities,
                maybe_view_mask,
            )) = point_lights.get_mut(light_entity)
            {
                // NOTE: If shadow mapping is disabled for the light then it must have no visible entities
                if !point_light.shadow_maps_enabled {
                    continue;
                }

                let view_mask = maybe_view_mask.unwrap_or_default();
                let light_sphere = Sphere {
                    center: Vec3A::from(transform.translation()),
                    radius: point_light.range,
                };

                // NVForever shadow caster candidates: only the light's candidates, with the
                // same tests, instead of every shadow caster in the world.
                if let Some(candidates) = nvf_candidates.as_ref().and_then(|c| c.lights.get(&light_entity)) {
                    let mut faces: [Vec<Entity>; 6] = Default::default();
                    let mut iter = visible_entity_query.iter_many_mut(candidates.iter().copied());
                    while let Some(item) = iter.fetch_next() {
                        // An entity the query does not match (not a caster) is skipped.
                        let Ok((entity, inherited, mut view_visibility, mask, aabb, transform, has_range, no_culling)) = item else {
                            continue;
                        };
                        let caster = NvfCaster { entity, inherited, mask, aabb, transform, has_range, no_culling };
                        let reached = nvf_caster_faces(&caster, view_mask, &light_sphere, &cubemap_frusta.frusta, visible_entity_ranges, shadow_lod_origin);
                        if reached != 0 {
                            view_visibility.set_visible();
                            for (i, face) in faces.iter_mut().enumerate() {
                                if reached & (1 << i) != 0 {
                                    face.push(entity);
                                }
                            }
                        }
                    }
                    for (dest, face) in cubemap_visible_entities.iter_mut().zip(faces) {
                        dest.entities.clear();
                        dest.entities.extend(face);
                        dest.shrink();
                        dest.entities.sort_unstable();
                        dest.entities.dedup();
                    }
                    continue;
                }

                visible_entity_query.par_iter_mut().for_each_init(
                    || cubemap_visible_entities_queue.borrow_local_mut(),
                    |cubemap_visible_entities_local_queue,
                     (
                        entity,
                        inherited_visibility,
                        mut view_visibility,
                        maybe_entity_mask,
                        maybe_aabb,
                        maybe_transform,
                        has_visibility_range,
                        has_no_frustum_culling,
                    )| {
                        if !inherited_visibility.get() {
                            return;
                        }
                        let entity_mask = maybe_entity_mask.unwrap_or_default();
                        if !view_mask.intersects(entity_mask) {
                            return;
                        }
                        if has_visibility_range
                            && visible_entity_ranges.is_some_and(|visible_entity_ranges| {
                                shadow_lod_origin.is_none_or(|shadow_lod_origin| {
                                    !visible_entity_ranges
                                        .entity_is_in_range_of_view(entity, shadow_lod_origin)
                                })
                            })
                        {
                            return;
                        }

                        // If we have an aabb and transform, do frustum culling
                        if let (Some(aabb), Some(transform)) = (maybe_aabb, maybe_transform) {
                            let model_to_world = transform.affine();
                            // Do a cheap sphere vs obb test to prune out most meshes outside the sphere of the light
                            if !has_no_frustum_culling
                                && !light_sphere.intersects_obb(aabb, &model_to_world)
                            {
                                return;
                            }

                            for (frustum, visible_entities) in cubemap_frusta
                                .iter()
                                .zip(cubemap_visible_entities_local_queue.iter_mut())
                            {
                                if has_no_frustum_culling
                                    || frustum.intersects_obb(aabb, &model_to_world, true, true)
                                {
                                    view_visibility.set_visible();
                                    visible_entities.push(entity);
                                }
                            }
                        } else {
                            view_visibility.set_visible();
                            for visible_entities in cubemap_visible_entities_local_queue.iter_mut()
                            {
                                visible_entities.push(entity);
                            }
                        }
                    },
                );

                // Collect the entities from each parallel queue.
                for (view_dest_index, view_dest) in cubemap_visible_entities.iter_mut().enumerate()
                {
                    view_dest.entities.clear();
                    for thread_entity_queue in cubemap_visible_entities_queue.iter_mut() {
                        view_dest
                            .entities
                            .append(&mut thread_entity_queue[view_dest_index]);
                    }
                    view_dest.shrink();
                    view_dest.entities.sort_unstable();
                }
            }

            // Spot lights
            if let Ok((point_light, transform, frustum, mut visible_entities, maybe_view_mask)) =
                spot_lights.get_mut(light_entity)
            {
                // NOTE: If shadow mapping is disabled for the light then it must have no visible entities
                if !point_light.shadow_maps_enabled {
                    continue;
                }

                let view_mask = maybe_view_mask.unwrap_or_default();
                let light_sphere = Sphere {
                    center: Vec3A::from(transform.translation()),
                    radius: point_light.range,
                };

                // NVForever shadow caster candidates: as for the point lights, one frustum.
                if let Some(candidates) = nvf_candidates.as_ref().and_then(|c| c.lights.get(&light_entity)) {
                    let mut seen: Vec<Entity> = Vec::new();
                    let mut iter = visible_entity_query.iter_many_mut(candidates.iter().copied());
                    while let Some(item) = iter.fetch_next() {
                        // An entity the query does not match (not a caster) is skipped.
                        let Ok((entity, inherited, mut view_visibility, mask, aabb, transform, has_range, no_culling)) = item else {
                            continue;
                        };
                        let caster = NvfCaster { entity, inherited, mask, aabb, transform, has_range, no_culling };
                        if nvf_caster_faces(&caster, view_mask, &light_sphere, core::slice::from_ref(&*frustum), visible_entity_ranges, shadow_lod_origin) != 0 {
                            view_visibility.set_visible();
                            seen.push(entity);
                        }
                    }
                    visible_entities.entities.clear();
                    visible_entities.entities.extend(seen);
                    visible_entities.shrink();
                    visible_entities.entities.sort_unstable();
                    visible_entities.entities.dedup();
                    continue;
                }

                visible_entity_query.par_iter_mut().for_each_init(
                    || spot_visible_entities_queue.borrow_local_mut(),
                    |spot_visible_entities_local_queue,
                     (
                        entity,
                        inherited_visibility,
                        mut view_visibility,
                        maybe_entity_mask,
                        maybe_aabb,
                        maybe_transform,
                        has_visibility_range,
                        has_no_frustum_culling,
                    )| {
                        if !inherited_visibility.get() {
                            return;
                        }

                        let entity_mask = maybe_entity_mask.unwrap_or_default();
                        if !view_mask.intersects(entity_mask) {
                            return;
                        }
                        // Check visibility ranges.
                        if has_visibility_range
                            && visible_entity_ranges.is_some_and(|visible_entity_ranges| {
                                shadow_lod_origin.is_none_or(|shadow_lod_origin| {
                                    !visible_entity_ranges
                                        .entity_is_in_range_of_view(entity, shadow_lod_origin)
                                })
                            })
                        {
                            return;
                        }

                        if let (Some(aabb), Some(transform)) = (maybe_aabb, maybe_transform) {
                            let model_to_world = transform.affine();
                            // Do a cheap sphere vs obb test to prune out most meshes outside the sphere of the light
                            if !has_no_frustum_culling
                                && !light_sphere.intersects_obb(aabb, &model_to_world)
                            {
                                return;
                            }

                            if has_no_frustum_culling
                                || frustum.intersects_obb(aabb, &model_to_world, true, true)
                            {
                                view_visibility.set_visible();
                                spot_visible_entities_local_queue.push(entity);
                            }
                        } else {
                            view_visibility.set_visible();
                            spot_visible_entities_local_queue.push(entity);
                        }
                    },
                );

                visible_entities.entities.clear();
                for thread_entity_queue in spot_visible_entities_queue.iter_mut() {
                    visible_entities.entities.append(thread_entity_queue);
                }
                visible_entities.shrink();
                visible_entities.entities.sort_unstable();
            }
        }
    }
}

/// NVForever shadow caster candidates (2026-11-18, engine/vendor/README.md): for a point
/// or spot light listed here, [`check_point_light_mesh_visibility`] tests only the entities
/// given for it (with the same tests, one thread) instead of every shadow caster in the
/// world, which it does in parallel for each shadowed light. Whoever fills it must list
/// every caster whose bounds may reach the light's sphere (a superset is fine; entities that
/// are not casters are skipped). Bevy inserts none; without it, or for a light not listed,
/// nothing changes.
#[derive(Resource, Default, Debug, Clone)]
pub struct NvfShadowCasterCandidates {
    /// The entities to test, by light.
    pub lights: bevy_ecs::entity::EntityHashMap<Vec<Entity>>,
}

/// NVForever shown shadow lights (2026-11-19, engine/vendor/README.md): the point and spot
/// lights [`check_point_light_mesh_visibility`] treats as seen though no camera sees them: it
/// finds their shadow casters after the cameras' lights and marks the lights themselves
/// visible (`ViewVisibility`), so `bevy_pbr` extracts them and draws their shadow maps. Such
/// a light lights nothing on screen (it lies in no cluster of a view). The game shows its
/// lamps this way under a loading screen, to draw their maps before play. Bevy inserts none;
/// without it, or empty, nothing changes.
#[derive(Resource, Default, Debug, Clone)]
pub struct NvfShadowLightsShown {
    /// The lights shown this frame.
    pub lights: EntityHashSet,
}

/// NVForever directional shadow only (2026-12-07, engine/vendor/README.md): a mesh with this
/// casts shadows for directional lights only. [`check_point_light_mesh_visibility`] leaves it
/// out of every point and spot light's casters, in its search of every caster and for the
/// candidates of [`NvfShadowCasterCandidates`] alike; directional lights cast it as any
/// other caster. Bevy inserts none; without it nothing changes.
#[derive(Component, Default, Debug, Clone, Copy)]
pub struct NvfDirectionalShadowOnly;

/// NVForever shadow caster candidates: a caster as the visibility query gives it.
struct NvfCaster<'a> {
    entity: Entity,
    inherited: &'a InheritedVisibility,
    mask: Option<&'a RenderLayers>,
    aabb: Option<&'a Aabb>,
    transform: Option<&'a GlobalTransform>,
    has_range: bool,
    no_culling: bool,
}

/// NVForever shadow caster candidates: which of `frusta` (bit `i` for frustum `i`) a caster
/// lies in for a light of `view_mask` and `light_sphere`: the tests of the parallel pass
/// above (visibility, render layers, visibility ranges, the sphere, the frusta).
fn nvf_caster_faces(
    c: &NvfCaster,
    view_mask: &RenderLayers,
    light_sphere: &Sphere,
    frusta: &[Frustum],
    visible_entity_ranges: Option<&VisibleEntityRanges>,
    shadow_lod_origin: Option<Entity>,
) -> u8 {
    if !c.inherited.get() || !view_mask.intersects(c.mask.unwrap_or_default()) {
        return 0;
    }
    if c.has_range
        && visible_entity_ranges.is_some_and(|ranges| {
            shadow_lod_origin.is_none_or(|origin| !ranges.entity_is_in_range_of_view(c.entity, origin))
        })
    {
        return 0;
    }
    let all = ((1u32 << frusta.len()) - 1) as u8;
    let (Some(aabb), Some(transform)) = (c.aabb, c.transform) else {
        return all;
    };
    let model_to_world = transform.affine();
    if c.no_culling {
        return all;
    }
    if !light_sphere.intersects_obb(aabb, &model_to_world) {
        return 0;
    }
    frusta.iter().enumerate().fold(0, |m, (i, f)| if f.intersects_obb(aabb, &model_to_world, true, true) { m | 1 << i } else { m })
}

/// Determines the LOD origin for spot and point light shadow maps.
///
/// The selection priority is, from highest to lowest:
///
/// 1. An entity explicitly marked with the [`ShadowLodOrigin`] component.
///
/// 2. A camera that renders to a window.
///
/// 3. Any camera.
pub fn get_shadow_lod_origin(
    mut camera_query: QueryLens<(Entity, &RenderTarget), With<Camera>>,
    mut shadow_lod_origin_query: QueryLens<Entity, With<ShadowLodOrigin>>,
    mut lights_query: QueryLens<Entity, Or<(With<PointLight>, With<SpotLight>)>>,
) -> Option<Entity> {
    let (camera_query, shadow_lod_origin_query) =
        (camera_query.query(), shadow_lod_origin_query.query());

    let mut entities: SmallVec<[Entity; 4]> = smallvec![];
    entities.extend(shadow_lod_origin_query.iter());
    if let Some(lod_origin) = entities.iter().min() {
        return Some(*lod_origin);
    }

    entities.extend(
        camera_query
            .iter()
            .filter_map(|(main_entity, render_target)| match *render_target {
                RenderTarget::Window(_) => Some(main_entity),
                _ => None,
            }),
    );
    if let Some(lod_origin) = entities.iter().min() {
        return Some(*lod_origin);
    };

    entities.extend(camera_query.iter().map(|(main_entity, _)| main_entity));
    if let Some(lod_origin) = entities.iter().min() {
        if !lights_query.query().is_empty() {
            warn_once!(
                "Point lights and/or spot lights are present, but no entity has \
                 `ShadowLodOrigin`, and no camera that renders to the window has been found. \
                 Consider using the `ShadowLodOrigin` component to set a LOD origin."
            );
        }

        return Some(*lod_origin);
    };

    None
}

#[cfg(test)]
mod active_ortho_envelope_tests {
    use super::*;

    #[test]
    fn envelope_accepts_casters_behind_near_plane_and_rejects_far_off_axis() {
        // Two aligned orthographic cascades along Z:
        // cascade 0 covers X in [-10, 10], Y in [-10, 10]
        // cascade 1 covers X in [-50, 50], Y in [-40, 40]
        let ortho_xy = [
            Some((Vec3A::new(0.1, 0.0, 0.0), 0.0, Vec3A::new(0.0, 0.1, 0.0), 0.0)),
            Some((Vec3A::new(0.02, 0.0, 0.0), 0.0, Vec3A::new(0.0, 0.025, 0.0), 0.0)),
        ];
        // Active only cascade 0 (cascade 1 held).
        let env0 = build_active_ortho_envelope(&[0], &ortho_xy).unwrap();
        assert!(env0.intersects_sphere(Vec3A::new(0.0, 0.0, 100_000.0), 1.0));
        assert!(env0.intersects_sphere(Vec3A::new(10.5, 0.0, -50_000.0), 1.0));
        assert!(!env0.intersects_sphere(Vec3A::new(20.0, 0.0, 0.0), 1.0));

        // Both cascades active.
        let env01 = build_active_ortho_envelope(&[0, 1], &ortho_xy).unwrap();
        assert!(env01.intersects_sphere(Vec3A::new(20.0, 0.0, 100_000.0), 1.0));
        assert!(!env01.intersects_sphere(Vec3A::new(60.0, 0.0, 0.0), 1.0));
    }

    #[test]
    fn sheared_partial_intersection_survives_sphere_prefilter() {
        let rows = [Some((Vec3A::X, 0.0, Vec3A::Y, 0.0))];
        let envelope = build_active_ortho_envelope(&[0], &rows).unwrap();
        let radius_sq = enclosing_radius_sq(Vec3A::X, Vec3A::new(1.0, 0.1, 0.0), Vec3A::Z, Vec3A::new(1.0, 1.0, 0.0));
        assert!(envelope.intersects_sphere(Vec3A::new(2.75, 0.0, 0.0), radius_sq));
    }

    #[test]
    fn tilted_cascade_uses_per_cascade_culling() {
        let rows = [
            Some((Vec3A::X, 0.0, Vec3A::Y, 0.0)),
            Some((Vec3A::new(1.0, 0.0, 0.001), 0.0, Vec3A::Y, 0.0)),
        ];
        assert!(build_active_ortho_envelope(&[0, 1], &rows).is_none());
    }
}
