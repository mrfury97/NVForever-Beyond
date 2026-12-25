//! Photo mode's lights drawn (`nvf_play::photo_lights` holds their settings): each is one
//! of the engine's dynamic lights, a Bevy point or spot light with the game's attenuation
//! (`lights.rs`), its colour in display values and its brightness in the game's display
//! units ([`crate::lights::lumens`]), as a placed LIGH's. They live only while photo mode
//! is open and are despawned when it closes.
//!
//! Shadows: Bevy gives each shadow-casting point light a cube map and each spot light one
//! map, so [`nvf_play::photo_lights::MAX_LIGHTS`] (4) shadowed lights are well inside what
//! the renderer handles [observed: bevy_pbr 0.20.1 clusters up to 256 lights when storage
//! buffers are available]. A shadowed photo light carries the sun's render layers
//! (`sky::SHADOW_LAYER`, `sky::BODY_LAYER`), so the player's body casts its shadow too
//! (lights.rs's note on spot lights).
//!
//! The markers (a cone for a spot, its tip at the light and as wide as the beam; a sphere
//! for a point light; both in the light's colour) are gizmos drawn through walls while the
//! Lights tab is up or a light is edited, and never in the photo
//! (`PhotoMode::markers_shown`). They are on a layer of their own ([`MARKER_LAYER`]) that
//! only the main camera draws, whichever seamless doors place it is in [design, #7450].

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use nvf_play::photo_lights::{Kind, PhotoLight, PhotoLightSource};
use nvf_play::photo_mode::PhotoMode;
use nvf_play::space;

/// Gizmos for the markers, drawn in front of everything.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct PhotoLightGizmos;

/// The markers' render layer. Only the main camera has it (main.rs `setup`): the water's
/// mirror and the scene cube would draw them into reflections that a photo then shows. No
/// seamless doors place's layer, so [`crate::place_layers::twin`] keeps it in every slot.
pub const MARKER_LAYER: usize = 34;

/// Shadow near plane, game units.
const NEAR: f32 = 4.0;
/// The share of the spot's half angle that is fully lit (a soft rim).
const INNER: f32 = 0.75;
/// Marker sizes, game units: a point light's sphere (its radius) and a spot's cone (tip to
/// rim, along its side); the chosen light's are larger [design, #7450].
const BALL: f32 = 10.0;
const CONE: f32 = 60.0;
const CHOSEN: f32 = 1.5;
/// Lines from a cone's tip to its rim.
const SIDES: usize = 8;
/// How far off the eye must be, past the camera's near plane (main.rs, 5).
const EYE_ROOM: f32 = 6.0;

pub struct PhotoLightsPlugin;

impl Plugin for PhotoLightsPlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<PhotoLightGizmos>()
            .add_systems(Startup, through_walls)
            .add_systems(
                PostUpdate,
                (sync, markers)
                    .chain()
                    .before(bevy::transform::TransformSystems::Propagate)
                    .run_if(|p: Option<Res<PhotoMode>>| p.is_some_and(|p| p.on || p.is_changed())),
            );
    }
}

fn through_walls(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<PhotoLightGizmos>();
    config.render_layers = RenderLayers::layer(MARKER_LAYER);
    config.depth_bias = -1.0;
    config.line.width = 2.0;
}

/// The light's rotation (Bevy space; a spot shines down its -Z, as the camera looks).
fn rotation(l: &PhotoLight, cam_heading: f32, cam_pitch: f32) -> Quat {
    let (h, p) = l.aim(cam_heading, cam_pitch);
    space::look_rotation(h, p)
}

/// The spot's half angle in radians, kept short of a hemisphere.
pub fn half_angle(width_deg: f32) -> f32 {
    (width_deg * 0.5).clamp(1.0, 85.0).to_radians()
}

fn point(l: &PhotoLight) -> PointLight {
    PointLight {
        color: crate::lights::display_color(l.rgb()),
        intensity: crate::lights::lumens(l.brightness, crate::sky::light_unit()),
        range: l.range,
        shadow_maps_enabled: l.shadows,
        shadow_map_near_z: NEAR,
        ..default()
    }
}

fn spot(l: &PhotoLight) -> SpotLight {
    let a = half_angle(l.width);
    SpotLight {
        color: crate::lights::display_color(l.rgb()),
        intensity: crate::lights::lumens(l.brightness, crate::sky::light_unit()),
        range: l.range,
        outer_angle: a,
        inner_angle: a * INNER,
        shadow_maps_enabled: l.shadows,
        shadow_map_near_z: NEAR,
        ..default()
    }
}

/// A drawn photo light's parts.
type Drawn<'a> = (Entity, &'a PhotoLightSource, &'a mut Transform, Option<&'a mut PointLight>, Option<&'a mut SpotLight>, &'a mut Visibility);

/// Spawn, update and despawn the drawn lights to match photo mode's.
fn sync(mut commands: Commands, photo: Option<Res<PhotoMode>>, mut drawn: Query<Drawn>) {
    let Some(photo) = photo else { return };
    let lights = if photo.on { photo.lights.lights.as_slice() } else { &[] };
    let (_, ch, cp) = photo.camera_view();
    let mut have = [false; nvf_play::photo_lights::MAX_LIGHTS];
    for (e, src, mut t, pl, sl, mut vis) in &mut drawn {
        let Some(l) = lights.get(src.0) else {
            commands.entity(e).despawn();
            continue;
        };
        let want_spot = l.kind == Kind::Spot;
        // A light that changed kind is spawned again.
        if want_spot != sl.is_some() || want_spot == pl.is_some() {
            commands.entity(e).despawn();
            continue;
        }
        have[src.0] = true;
        let rot = rotation(l, ch, cp);
        let at = space::to_bevy(l.at);
        if t.translation != at || t.rotation != rot {
            (t.translation, t.rotation) = (at, rot);
        }
        vis.set_if_neq(if l.on { Visibility::Visible } else { Visibility::Hidden });
        if let Some(mut p) = pl {
            let want = point(l);
            if p.color != want.color || p.intensity != want.intensity || p.range != want.range || p.shadow_maps_enabled != want.shadow_maps_enabled {
                *p = want;
            }
        }
        if let Some(mut s) = sl {
            let want = spot(l);
            if s.color != want.color || s.intensity != want.intensity || s.range != want.range || s.outer_angle != want.outer_angle || s.shadow_maps_enabled != want.shadow_maps_enabled {
                *s = want;
            }
        }
    }
    for (i, l) in lights.iter().enumerate() {
        if have[i] {
            continue;
        }
        let t = Transform { translation: space::to_bevy(l.at), rotation: rotation(l, ch, cp), ..default() };
        let vis = if l.on { Visibility::Visible } else { Visibility::Hidden };
        let layers = RenderLayers::from_layers(&[0, crate::sky::SHADOW_LAYER, crate::sky::BODY_LAYER]);
        // On the current seamless doors place's slot, lighting and casting from its place
        // (place_layers.rs).
        let mut e = commands.spawn((Name::new("Photo light"), PhotoLightSource(i), t, vis, layers, crate::place_layers::SlotAware));
        match l.kind {
            Kind::Point => e.insert(point(l)),
            Kind::Spot => e.insert(spot(l)),
        };
        info!("photo lights: light {} drawn ({:?}, hue {:.0}, saturation {:.0}%, width {:.0}, direction {:+.0} tilt {:+.0}, shadows {})", i + 1, l.kind, l.hue, l.saturation * 100.0, l.width, l.yaw, l.pitch, if l.shadows { "on" } else { "off" });
    }
}

/// A spot's cone: the rim's centre as seen from the light, and the rim's radius. The side is
/// `side` long whatever the width, so a flood's cone opens wide without growing.
fn cone(l: &PhotoLight, rot: Quat, side: f32) -> (Vec3, f32) {
    let (sin, cos) = half_angle(l.width).sin_cos();
    (rot * Vec3::NEG_Z * side * cos, side * sin)
}

/// Whether a sphere or a cone's sides are drawn with the eye `eye` units from the light. A
/// new or pinned light is at the camera: from inside a sphere its circles are lines across
/// the view, and from a cone's tip its sides are points. A cone's rim is drawn all the same:
/// from its tip it lies on the edge of the beam.
fn body_seen(eye: f32, kind: Kind, size: f32) -> bool {
    match kind {
        Kind::Point => eye > BALL * size + EYE_ROOM,
        Kind::Spot => eye > EYE_ROOM,
    }
}

/// The markers: never in the photo.
fn markers(photo: Option<Res<PhotoMode>>, mut gizmos: Gizmos<PhotoLightGizmos>, mut said: Local<Option<(usize, usize)>>) {
    let Some(photo) = photo.filter(|p| p.markers_shown()) else {
        *said = None;
        return;
    };
    let (eye, ch, cp) = photo.camera_view();
    let eye = space::to_bevy(eye);
    let s = &photo.lights;
    let (mut cones, mut spheres) = (0, 0);
    for (i, l) in s.lights.iter().enumerate() {
        let size = if i == s.current { CHOSEN } else { 1.0 };
        let [r, g, b] = l.rgb();
        let col = if l.on { Color::srgb(r, g, b) } else { Color::srgb(0.4, 0.4, 0.4) };
        let at = space::to_bevy(l.at);
        let body = body_seen(at.distance(eye), l.kind, size);
        match l.kind {
            Kind::Point if body => {
                gizmos.sphere(Isometry3d::from_translation(at), BALL * size, col);
                spheres += 1;
            }
            Kind::Point => {}
            Kind::Spot => {
                let rot = rotation(l, ch, cp);
                let (centre, radius) = cone(l, rot, CONE * size);
                let rim = at + centre;
                gizmos.circle(Isometry3d::new(rim, rot), radius, col);
                for k in 0..if body { SIDES } else { 0 } {
                    let a = k as f32 * std::f32::consts::TAU / SIDES as f32;
                    gizmos.line(at, rim + rot * Vec3::new(a.cos(), a.sin(), 0.0) * radius, col);
                }
                cones += 1;
            }
        }
    }
    let now = (cones, spheres);
    if said.replace(now) != Some(now) {
        info!("photo lights: markers shown: {cones} cones, {spheres} spheres");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spot_points_where_the_player_aimed_it_not_at_the_camera() {
        let mut l = PhotoLight::new([0.0; 3], 0.0, 0.0);
        (l.yaw, l.pitch) = (90.0, -30.0);
        let fwd = rotation(&l, 2.0, 0.5) * Vec3::NEG_Z;
        let want = space::to_bevy(space::look_dir(90f32.to_radians(), (-30f32).to_radians()));
        assert!((fwd - want).length() < 1e-4, "{fwd} vs {want}: the camera's view does not turn a free light");
    }

    #[test]
    fn width_is_the_full_cone() {
        let mut l = PhotoLight::new([0.0; 3], 0.0, 0.0);
        l.width = 40.0;
        let s = spot(&l);
        assert!((s.outer_angle - 20f32.to_radians()).abs() < 1e-5);
        assert!(s.inner_angle < s.outer_angle);
        assert!(half_angle(170.0) < std::f32::consts::FRAC_PI_2, "a flood stays short of a hemisphere");
        l.shadows = false;
        assert!(!spot(&l).shadow_maps_enabled && !point(&l).shadow_maps_enabled);
    }

    #[test]
    fn a_spots_cone_points_along_the_beam_and_is_as_wide() {
        let mut l = PhotoLight::new([0.0; 3], 0.0, 0.0);
        (l.yaw, l.pitch) = (90.0, -30.0);
        let rot = rotation(&l, 0.0, 0.0);
        for width in [6.0, 40.0, 170.0] {
            l.width = width;
            let (centre, radius) = cone(&l, rot, CONE);
            assert!(centre.normalize().dot(rot * Vec3::NEG_Z) > 0.9999, "{width}: along the beam");
            assert!((radius.atan2(centre.length()) - half_angle(width)).abs() < 1e-4, "{width}: as wide as the beam");
            assert!((centre.length().hypot(radius) - CONE).abs() < 1e-3, "{width}: the side keeps its length");
        }
    }

    /// The marker lines `markers` made this frame (line ends and strip points).
    fn marker_points(app: &App) -> usize {
        let assets = app.world().resource::<Assets<GizmoAsset>>();
        assets.iter().map(|(_, a)| a.buffer().list_positions.len() + a.buffer().strip_positions.iter().filter(|p| p.is_finite()).count()).sum()
    }

    #[test]
    fn markers_are_drawn_for_the_main_camera_only_and_go_with_the_lights_tab() {
        let mut app = App::new();
        // The mesh stores are what the gizmo plugin's own systems ask for.
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), bevy::gizmos::GizmoPlugin))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .add_plugins(PhotoLightsPlugin);
        let mut photo = PhotoMode::default();
        photo.on = true;
        photo.lights.lights.push(PhotoLight::new([0.0, 300.0, 0.0], 0.0, 0.0));
        photo.lights.editing = Some(0);
        app.insert_resource(photo);
        app.update();
        app.update();
        assert!(marker_points(&app) > 2 * SIDES, "a cone's sides and its rim");
        let store = app.world().resource::<GizmoConfigStore>();
        assert_eq!(store.config::<PhotoLightGizmos>().0.render_layers, RenderLayers::layer(MARKER_LAYER));
        app.world_mut().resource_mut::<PhotoMode>().lights.editing = None;
        assert!(!app.world().resource::<PhotoMode>().markers_shown(), "the Camera tab is up");
        app.update();
        app.update();
        assert_eq!(marker_points(&app), 0, "gone with the edit");
    }

    #[test]
    fn a_light_at_the_camera_shows_no_lines_across_the_view() {
        for kind in [Kind::Point, Kind::Spot] {
            assert!(!body_seen(0.0, kind, CHOSEN), "{kind:?}: just added, or pinned");
            assert!(body_seen(100.0, kind, CHOSEN), "{kind:?}: moved off");
        }
    }
}
