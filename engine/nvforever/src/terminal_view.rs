//! The terminal's monitor (`nvf_play::terminal`, docs/spec-notes/hacking.md §7): the
//! game's model `meshes\terminals\terminalinterface01.nif`, drawn by a camera of its own
//! into a picture shown over the darkened world ([`nvf_play::terminal::MonitorView`]),
//! with the terminal's screen on its glass and its power button leaving the terminal.
//!
//! - The parts, by shape name [observed: the file's nodes]: the case
//!   `TerminalInterface01:0`; the glass `screen:0` (textured `pipboy3000\pipboy.dds`, the
//!   rendered screen's stand-in) and over it `glare:0` (`TerminalScreenGlare.dds`, alpha
//!   blended); the power button `PowerButton:0` and its glow `Plane01:0`, under the screen
//!   on the right; three point lights (`Omni02`, `03`, `05`), not read.
//! - The screen's picture (`nvf_play::terminal::TerminalImage`) goes on `screen:0` unlit,
//!   as a lit display [hypothesis], spanning `screen::TEXTURE_UNITS` of the canvas.
//!   [design] Keep `glare:0`, added in linear light at a per-channel scale (§7), which
//!   gives the top-right streak [observed: owner's 2026-10-31 reference] without the
//!   floor the display-value add puts over the textured glass.
//! - The camera looks at the front (along +Y) with the field of view
//!   `fRenderedTerminalFOV` 0.15 [documented: Fallout_default.ini `[RenderedTerminal]`;
//!   hypothesis: radians, vertical], looking `fRenderedTerminalVPos` 0.38 below the
//!   model's origin [documented; hypothesis: model units; observed: the owner's
//!   screenshot puts the origin 0.37 above the middle of the view], from [`DISTANCE`] in
//!   front [observed: fitted to the same screenshot, where the glass is 0.735 of the view's
//!   height; `fRenderedTerminalZoom` 36 is not that distance as such]. Lights of its
//!   own on a render layer of its own [design], as the lockpicking view's
//!   (`lockpick_view.rs`).
//! - The window's pointer is followed onto the glass and the button on CPU copies of
//!   their shapes: where it lies on the glass goes to the screen
//!   (`nvf_play::terminal::TerminalPointer`), and a left click on the button leaves the
//!   terminal (the owner, 2026-10-16).

use crate::pipboy_arm::Posed;
pub(crate) mod projection;
mod dialogue;
pub(crate) use dialogue::DialogueTerminalPlugin;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraProjection, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::AmbientLight;
use bevy::math::Affine3A;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::window::PrimaryWindow;
use nvf_assets::model::ModelCtx;
use nvf_assets::NifMaterial;
use nvf_play::terminal::screen::{CANVAS, TEXTURE_UNITS};
use nvf_play::terminal::{MonitorView, PowerAid, ProjectedGlassScale, TerminalImage, TerminalInput, TerminalPointer, TerminalScreen, TARGET};

pub const MONITOR_MODEL: &str = "meshes\\terminals\\terminalinterface01.nif";
/// The render layer of the monitor, its lights and its camera.
pub const MONITOR_LAYER: usize = 8;
/// Where the monitor is put, far from the world and the lockpicking lock (Bevy space)
/// [design].
const PLACE: Vec3 = Vec3::new(0.0, -210_000.0, 0.0);
/// The camera's field of view, radians, and how far below the model's origin it looks
/// [documented: `[RenderedTerminal]`; hypothesis: their units, module docs].
const FOV: f32 = 0.15;
const DROP: f32 = 0.38;
/// The camera's distance in front of the model's origin, model units [observed, module
/// docs].
pub const DISTANCE: f32 = 38.5;

/// [design] The glare is added in linear light, as a plain unlit additive material on
/// the model's own texture, not through `nif_material.wesl`'s display-value add. The
/// shape is additive in the model (NiAlphaProperty flags 4109: blend on, SRC_ALPHA /
/// ONE; `TerminalScreenGlare.dds` DXT1, alpha 1 throughout, 4 to 15 in its dark parts
/// and (90, 110, 112) at the streak's peak [observed: fnvtool nif decode, PIL,
/// 2026-10-31]). [observed: in game, 1280 x 720, 2026-10-31, hacking.md §7] Through the
/// display-value add the dark texels put a floor of (13-26, 13-24, 7-22) over the whole
/// glass and (+30, 0, +25) on the attempt blocks, and the original shows no such floor
/// (corners (8, 11, 5), blocks (59-65, 255, 148-152) under a streak of +80); added in
/// linear light the same texels put 1 to 4 units on the glass and the streak where the
/// original has it. [hypothesis] A counter-example to nif.md §6's display-value add
/// for this one shape; the engine's rule for every other additive shape is untouched.
/// The linear scale on the texture, per channel: the original's peak (100, 125, 95)
/// less its glass (21, 44, 26), over the texture's peak, in linear light.
/// Recipe: on the hacking smoke shot measure the 10x10 streak peak; scale a channel
/// by (linear(target) - linear(glass beside it)) / (linear(measured) - linear(glass)).
const GLARE_LINEAR_SCALE: Vec3 = Vec3::new(1.19, 1.14, 0.64);

pub struct TerminalViewPlugin;

impl Plugin for TerminalViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                sync_monitor.before(follow_pointer),
                follow_pointer.before(nvf_play::PlaySet::Ui),
                show.after(nvf_play::PlaySet::Ui).before(nvf_play::PlaySet::Sync),
            ),
        );
    }
}

/// The monitor as drawn: its entities, its camera, and the glass and the button posed
/// where they are drawn.
#[derive(Default)]
struct Drawn {
    entities: Vec<Entity>,
    picture_id: Option<AssetId<Image>>,
    glass_material: Option<Handle<NifMaterial>>,
    warned: bool,
    failed: bool,
}

#[derive(Resource)]
struct Monitor {
    camera: Entity,
    glass: Posed,
    button: Option<Posed>,
    size: Extent3d,
}

/// A shape's name as one of the monitor's parts.
fn is_glass(name: &str) -> bool {
    name.eq_ignore_ascii_case("screen:0")
}

fn is_button(name: &str) -> bool {
    name.eq_ignore_ascii_case("PowerButton:0")
}

/// [design] Compute the physical-to-logical pixel scale needed for [`TerminalImage`] to
/// match the monitor glass's projected physical pixels on `viewport`, clamped to `[1.0, MAX_SCALE]`.
pub(crate) fn projected_glass_scale(glass: &Posed, viewport: Extent3d) -> f32 {
    if viewport.width == 0 || viewport.height == 0 || glass.triangles.is_empty() {
        return 1.0;
    }
    let aspect = viewport.width as f32 / viewport.height as f32;
    let place = Affine3A::from_translation(PLACE) * Affine3A::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let to = |p: Vec3| place.transform_point3(p);
    let eye = to(Vec3::new(0.0, -DISTANCE, -DROP));
    let aim = to(Vec3::new(0.0, 0.0, -DROP));
    let view = Transform::from_translation(eye).looking_at(aim, Vec3::Y).to_matrix().inverse();
    let proj = PerspectiveProjection { fov: FOV, near: 1.0, far: 200.0, aspect_ratio: aspect, ..default() }.get_clip_from_view();
    let view_proj = proj * view;
    let vp_size = Vec2::new(viewport.width as f32, viewport.height as f32);

    let project_px = |p: Vec3| -> Option<Vec2> {
        let clip = view_proj * p.extend(1.0);
        (clip.is_finite() && clip.w > 1e-5).then(|| {
            let ndc = clip.truncate() / clip.w;
            Vec2::new((ndc.x * 0.5 + 0.5) * vp_size.x, (0.5 - ndc.y * 0.5) * vp_size.y)
        })
    };

    let mut max_ratio = 0.0f32;
    for &[a, b, c] in &glass.triangles {
        if a >= glass.points.len() || b >= glass.points.len() || c >= glass.points.len()
            || a >= glass.uvs.len() || b >= glass.uvs.len() || c >= glass.uvs.len()
        {
            continue;
        }
        let (Some(sa), Some(sb), Some(sc)) = (project_px(glass.points[a]), project_px(glass.points[b]), project_px(glass.points[c])) else {
            continue;
        };
        let ta = glass.uvs[a] * TEXTURE_UNITS;
        let tb = glass.uvs[b] * TEXTURE_UNITS;
        let tc = glass.uvs[c] * TEXTURE_UNITS;
        // Compare each edge's projected physical pixel length against its logical
        // 1350x960 UV span length so neither axis is undersampled.
        for ((p0, p1), (u0, u1)) in [((sa, sb), (ta, tb)), ((sb, sc), (tb, tc)), ((sc, sa), (tc, ta))] {
            let u_len = u0.distance(u1);
            if u_len > 1.0 && u_len.is_finite() {
                let p_len = p0.distance(p1);
                if p_len.is_finite() {
                    max_ratio = max_ratio.max(p_len / u_len);
                }
            }
        }
    }
    if max_ratio <= 0.0 || !max_ratio.is_finite() {
        return 1.0;
    }
    nvf_play::terminal::target_scale_for_pixels(max_ratio)
}

fn window_monitor_extent(window: Option<&Window>) -> Extent3d {
    window
        .map(|w| Extent3d { width: w.physical_width().max(1), height: w.physical_height().max(1), depth_or_array_layers: 1 })
        .unwrap_or(Extent3d { width: 1280, height: 720, depth_or_array_layers: 1 })
}

fn publish_projected_scale(projected: Option<&mut ProjectedGlassScale>, next: ProjectedGlassScale) {
    if let Some(p) = projected {
        if *p != next {
            *p = next;
        }
    }
}

/// Resize an active monitor's backing image in-place and synchronize its camera viewport
/// and perspective aspect ratio immediately so pointer hit-testing and `image_scale` see
/// the new window geometry on the very first resize frame.
fn resize_monitor_target(
    monitor: &mut Monitor,
    view: &MonitorView,
    size: Extent3d,
    images: &mut Assets<Image>,
    cameras: &mut Query<(&mut Camera, &mut Projection, &mut RenderTarget)>,
    projected: Option<&mut ProjectedGlassScale>,
) -> bool {
    let Some(mut img) = images.get_mut(&view.image) else {
        return false;
    };
    img.resize(size);
    if let Ok((mut cam, mut projection, mut target)) = cameras.get_mut(monitor.camera) {
        *target = RenderTarget::Image(ImageRenderTarget::from(view.image.clone()));
        let physical_size = UVec2::new(size.width, size.height);
        cam.computed.target_info = Some(bevy::camera::RenderTargetInfo { physical_size, scale_factor: 1.0 });
        if let Projection::Perspective(ref mut persp) = *projection {
            persp.aspect_ratio = size.width as f32 / size.height as f32;
            cam.computed.clip_from_view = persp.get_clip_from_view();
        }
    }
    let scale = projected_glass_scale(&monitor.glass, size);
    let viewport = UVec2::new(size.width, size.height);
    publish_projected_scale(projected, ProjectedGlassScale::for_viewport(viewport, scale));
    monitor.size = size;
    info!("terminal view: monitor resized to {}x{} (projected glass scale {scale:.3})", size.width, size.height);
    true
}

/// Synchronize an already-mounted monitor's viewport, projection, and [`ProjectedGlassScale`]
/// before [`follow_pointer`] and `nvf_play::terminal::image_scale` run on the same update.
#[allow(clippy::too_many_arguments)]
fn sync_monitor(
    screen: Res<TerminalScreen>,
    picture: Option<Res<TerminalImage>>,
    view: Option<Res<MonitorView>>,
    mut monitor: Option<ResMut<Monitor>>,
    projected: Option<ResMut<ProjectedGlassScale>>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut images: ResMut<Assets<Image>>,
    mut cameras: Query<(&mut Camera, &mut Projection, &mut RenderTarget)>,
) {
    if screen.0.is_none() || picture.is_none() {
        return;
    }
    let Some(current) = monitor.as_deref() else { return };
    let size = window_monitor_extent(window.single().ok());
    if current.size == size {
        return;
    }
    let (Some(view), Some(monitor)) = (view.as_deref(), monitor.as_deref_mut()) else { return };
    let mut projected = projected;
    resize_monitor_target(monitor, view, size, &mut images, &mut cameras, projected.as_deref_mut());
}

#[allow(clippy::too_many_arguments)]
fn show(
    mut commands: Commands,
    screen: Res<TerminalScreen>,
    picture: Option<Res<TerminalImage>>,
    view: Option<Res<MonitorView>>,
    mut monitor: Option<ResMut<Monitor>>,
    mut projected: Option<ResMut<ProjectedGlassScale>>,
    mut cameras: Query<(&mut Camera, &mut Projection, &mut RenderTarget)>,
    mut models: ModelCtx,
    mut plain: ResMut<Assets<StandardMaterial>>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut drawn: Local<Drawn>,
) {
    let Some(picture) = picture.filter(|_| screen.0.is_some()) else {
        let was_failed = drawn.failed;
        if !drawn.entities.is_empty() || view.is_some() || drawn.failed {
            for e in drawn.entities.drain(..) {
                commands.entity(e).despawn();
            }
            *drawn = Drawn { warned: drawn.warned, ..default() };
            commands.remove_resource::<MonitorView>();
            commands.remove_resource::<Monitor>();
        }
        if was_failed {
            publish_projected_scale(projected.as_deref_mut(), ProjectedGlassScale::default());
        }
        return;
    };
    if drawn.failed {
        return;
    }
    let size = window_monitor_extent(window.single().ok());
    let picture_id = picture.image.id();
    if !drawn.entities.is_empty() {
        if drawn.picture_id != Some(picture_id) {
            if let Some(mut mat) = drawn.glass_material.as_ref().and_then(|h| models.materials.get_mut(h)) {
                mat.base.base_color_texture = Some(picture.image.clone());
                drawn.picture_id = Some(picture_id);
            }
        }
        if drawn.picture_id == Some(picture_id) {
            if let (Some(view), Some(monitor)) = (view.as_deref(), monitor.as_deref_mut()) {
                if monitor.size == size || resize_monitor_target(monitor, view, size, &mut models.images, &mut cameras, projected.as_deref_mut()) {
                    return;
                }
            }
        }
        for e in drawn.entities.drain(..) {
            commands.entity(e).despawn();
        }
        drawn.picture_id = None;
        drawn.glass_material = None;
    }
    let Some(model) = models.model_with_cpu_pinned(MONITOR_MODEL) else {
        if !drawn.warned {
            warn!("terminal view: {MONITOR_MODEL} not loaded; the screen is drawn flat");
            drawn.warned = true;
        }
        return;
    };
    let Some(view) = spawn_monitor(&mut commands, &mut models, &mut plain, &model,
        &picture.image, TARGET, size, MONITOR_LAYER, "Terminal", false, -4, false, true, PLACE) else {
        if !drawn.warned {
            warn!("terminal view: {MONITOR_MODEL} has no usable screen:0 shape; the screen is drawn flat");
            drawn.warned = true;
        }
        drawn.failed = true;
        publish_projected_scale(projected.as_deref_mut(), ProjectedGlassScale::default());
        return;
    };
    let scale = projected_glass_scale(&view.glass, size);
    let viewport = UVec2::new(size.width, size.height);
    publish_projected_scale(projected.as_deref_mut(), ProjectedGlassScale::for_viewport(viewport, scale));
    info!("terminal view: the monitor drawn ({} shapes, power button {}, {}x{}, projected glass scale {scale:.3}), the camera {DISTANCE} in front", view.shapes, if view.button.is_some() { "found" } else { "missing" }, size.width, size.height);
    commands.insert_resource(Monitor { camera: view.camera, glass: view.glass, button: view.button, size });
    commands.insert_resource(MonitorView { image: view.image });
    drawn.entities = view.entities;
    drawn.picture_id = Some(picture_id);
    drawn.glass_material = Some(view.glass_material);
}

/// Fit every actual model-bound corner, including the housing, into a requested
/// aspect. The original terminal caller retains its measured camera unchanged.
fn fitted_camera((min,max): (Vec3,Vec3), aspect: f32) -> Option<(Vec3,Vec3,f32)> {
    if !min.is_finite() || !max.is_finite() || !min.cmplt(max).all()
        || !aspect.is_finite() || aspect<=0.0 { return None; }
    let center = (min+max)*0.5;
    let half = (max-min)*0.5;
    let tangent = (FOV*0.5).tan();
    let distance = half.y + (half.z/tangent).max(half.x/(tangent*aspect)).max(1.1)/0.95;
    let eye = center-Vec3::Y*distance;
    let far = distance+half.y+1.0;
    (eye.is_finite() && far.is_finite()).then_some((eye,center,far))
}

/// The existing monitor renderer shared by the terminal and an independent dialogue.
/// Neither construction nor projection opens a terminal or sends terminal input.
struct RenderedMonitor {
    entities: Vec<Entity>,
    camera: Entity,
    image: Handle<Image>,
    glass_material: Handle<NifMaterial>,
    glass: Posed,
    button: Option<Posed>,
    blockers: Vec<std::sync::Arc<Posed>>,
    shapes: usize,
}

/// [design: docs/design/android.md] Fit the Retro Console dialogue camera straight-on
/// and tightly around the screen glass + power button (ignoring rear CRT tube depth)
/// so the console fills almost the full height and side width of the screen.
fn fitted_dialogue_camera(
    glass: &Posed,
    button: Option<&Posed>,
    model_bounds: (Vec3, Vec3),
    place_inv: Affine3A,
    aspect: f32,
) -> Option<(Vec3, Vec3, f32)> {
    if !aspect.is_finite() || aspect <= 0.0 { return None; }
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for &p in &glass.points {
        let local = place_inv.transform_point3(p);
        min = min.min(local);
        max = max.max(local);
    }
    if let Some(btn) = button {
        for &p in &btn.points {
            let local = place_inv.transform_point3(p);
            min = min.min(local);
            max = max.max(local);
        }
    }
    if !min.is_finite() || !max.is_finite() {
        return fitted_camera(model_bounds, aspect);
    }
    let center = (min + max) * 0.5;
    let half = (max - min) * 0.5;
    let tangent = (FOV * 0.5).tan();
    let frame_x = half.x * 1.12;
    let frame_z = half.z * 1.08;
    let front_y = (center.y - min.y).max(0.0);
    let distance = front_y + (frame_z / tangent).max(frame_x / (tangent * aspect)).max(1.1) * 1.01;
    let eye = center - Vec3::Y * distance;
    let back_y = (model_bounds.1.y - center.y).max(half.y).max(1.0);
    let far = distance + back_y + 2.0;
    (eye.is_finite() && far.is_finite()).then_some((eye, center, far))
}

#[allow(clippy::too_many_arguments)]
fn spawn_monitor(
    commands: &mut Commands,
    models: &mut ModelCtx,
    plain: &mut Assets<StandardMaterial>,
    model: &nvf_assets::PreparedModel,
    picture: &Handle<Image>,
    target: UVec2,
    size: Extent3d,
    layer_index: usize,
    label: &str,
    block_housing: bool,
    camera_order: isize,
    fit_model: bool,
    with_glare: bool,
    placement: Vec3,
) -> Option<RenderedMonitor> {
    let model_bounds = if fit_model { Some(model.bounds?) } else { None };
    // Game space (Z up) into Bevy's (Y up), as the world root does.
    let place = Affine3A::from_translation(placement) * Affine3A::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    // Validate glass, power button, blockers, and camera fit BEFORE allocating any
    // render-target image or spawning shape entities, so failures leak nothing.
    let mut glass = None;
    let mut button = None;
    let mut blockers = Vec::new();
    for s in &model.shapes {
        let name = s.name.as_deref().unwrap_or("");
        if !with_glare && name.eq_ignore_ascii_case("glare:0") {
            continue;
        }
        let world = place * model.root * s.transform;
        if is_glass(name) {
            glass = s.cpu.as_deref().and_then(|m| Posed::new(m, None, Mat4::from(world)));
        } else if is_button(name) {
            button = s.cpu.as_deref().and_then(|m| Posed::new(m, None, Mat4::from(world)));
        }
        if block_housing && !is_glass(name) && !name.eq_ignore_ascii_case("glare:0") {
            if let Some(posed) = s.cpu.as_deref().and_then(|m| Posed::new(m, None, Mat4::from(world))) {
                blockers.push(std::sync::Arc::new(posed));
            }
        }
    }
    let glass = glass?;
    let (eye, aim, far) = if let Some(bounds) = model_bounds {
        fitted_dialogue_camera(&glass, button.as_ref(), bounds, place.inverse(), size.width as f32 / size.height as f32)?
    } else {
        (Vec3::new(0.0, -DISTANCE, -DROP), Vec3::new(0.0, 0.0, -DROP), 200.0)
    };

    let mut image = Image::new_fill(size, TextureDimension::D2, &[0, 0, 0, 0], TextureFormat::Bgra8UnormSrgb, RenderAssetUsages::default());
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    let image = models.images.add(image);
    let layer = RenderLayers::layer(layer_index);
    let mut entities = Vec::new();
    let mut glass_material = None;
    for s in &model.shapes {
        let name = s.name.as_deref().unwrap_or("");
        if !with_glare && name.eq_ignore_ascii_case("glare:0") {
            continue;
        }
        let world = place * model.root * s.transform;
        let mut material = s.material.clone();
        let mut glare = None;
        if is_glass(name) {
            let mut m = models.materials.get(&s.material).cloned().unwrap_or_default();
            m.base.base_color = Color::WHITE;
            m.base.base_color_texture = Some(picture.clone());
            // [design] Preserve the measured texels instead of applying the model's
            // emissive colour to an already lit display (nif_material.wesl).
            m.base.emissive_texture = None;
            m.base.emissive = LinearRgba::BLACK;
            m.base.normal_map_texture = None;
            m.base.unlit = true;
            m.base.alpha_mode = AlphaMode::Opaque;
            m.base.uv_transform = bevy::math::Affine2::from_scale(TEXTURE_UNITS / target.as_vec2());
            // An unlit copy carries nothing of an authored set (#2981), as the Pip-Boy's.
            nvf_assets::authored::clear_for_unlit_copy(&mut m);
            let glass_mat = models.materials.add(m);
            glass_material = Some(glass_mat.clone());
            material = glass_mat;
        } else if name.eq_ignore_ascii_case("glare:0") {
            // [design] The model's texture on Bevy's own additive material: its colour,
            // texel × GLARE_LINEAR_SCALE, is added in linear light (GLARE_LINEAR_SCALE).
            let m = models.materials.get(&s.material).map(glare_material).unwrap_or_else(|| glare_material(&NifMaterial::default()));
            glare = Some(plain.add(m));
        }
        let mut shape = commands.spawn((Name::new(format!("{label} monitor {name}")), Mesh3d(s.mesh.clone()), Transform::from_matrix(Mat4::from(world)), layer.clone()));
        match glare {
            Some(plain) => shape.insert(MeshMaterial3d(plain)),
            None => shape.insert(MeshMaterial3d(material)),
        };
        entities.push(shape.id());
    }
    let shapes = entities.len();
    let to = |p: Vec3| place.transform_point3(p);
    let camera = commands
        .spawn((
            Name::new(format!("{label} monitor camera")),
            Camera3d::default(),
            Camera { order: camera_order, clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
            RenderTarget::Image(ImageRenderTarget::from(image.clone())),
            Projection::Perspective(PerspectiveProjection { fov: FOV, near: 1.0, far, ..default() }),
            Tonemapping::Linear,
            Msaa::Sample4,
            AmbientLight { color: Color::WHITE, brightness: 150.0, ..default() },
            Transform::from_translation(to(eye)).looking_at(to(aim), Vec3::Y),
            layer.clone(),
        ))
        .id();
    // A key light from the upper left in front and a fill from the right [design: as
    // bright as makes the case about the owner's screenshot's, (29, 28, 18)].
    let key = commands
        .spawn((DirectionalLight { illuminance: 2400.0, ..default() }, Transform::from_translation(to(Vec3::new(-20.0, -30.0, 25.0))).looking_at(to(Vec3::ZERO), Vec3::Y), layer.clone()))
        .id();
    let fill = commands
        .spawn((DirectionalLight { illuminance: 600.0, ..default() }, Transform::from_translation(to(Vec3::new(30.0, -20.0, -5.0))).looking_at(to(Vec3::ZERO), Vec3::Y), layer.clone()))
        .id();
    let glass_material = glass_material?;
    entities.extend([camera, key, fill]);
    Some(RenderedMonitor { entities, camera, image, glass_material, glass, button, blockers, shapes })
}

/// Where a spot of the glass's texture lies on the canvas.
pub fn canvas_point(uv: Vec2) -> Option<Vec2> {
    let p = uv * TEXTURE_UNITS;
    (p.x >= 0.0 && p.y >= 0.0 && p.x < CANVAS.x && p.y < CANVAS.y).then_some(p)
}

type MonitorTouchContext<'w> = (
    Option<Res<'w, Monitor>>,
    Option<Res<'w, nvf_play::terminal::touch::Settings>>,
    Option<Res<'w, TerminalScreen>>,
);

fn map_cursor_to_viewport(cursor: Vec2, window: &Window, cam: &Camera) -> Option<Vec2> {
    let win_size = Vec2::new(window.physical_width() as f32, window.physical_height() as f32);
    let vp = cam.logical_viewport_rect()?;
    if !win_size.is_finite() || win_size.x <= 0.0 || win_size.y <= 0.0 || vp.size().min_element() <= 0.0 {
        return None;
    }
    Some(vp.min + (cursor / win_size) * vp.size())
}

/// Follow the window's pointer onto the monitor: on the glass it goes to the screen, a
/// left click on the power button leaves the terminal. The test aid `power` clicks the
/// button's middle.
fn follow_pointer(
    (monitor, touch, screen): MonitorTouchContext<'_>,
    cams: Query<(&Camera, &GlobalTransform)>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mouse: nvf_play::pad::ActionButtons<MouseButton>,
    mut aid: ResMut<PowerAid>,
    mut pointer: ResMut<TerminalPointer>,
    mut out: MessageWriter<TerminalInput>,
) {
    if touch.as_deref().zip(screen.as_deref())
        .is_some_and(|(settings, screen)| nvf_play::terminal::touch::captures(settings, screen)) {
        pointer.canvas = None;
        aid.0 = false;
        return;
    }
    let mouse = mouse.snapshot();
    let Some(m) = monitor else { return };
    let Ok((cam, at)) = cams.get(m.camera) else { return };
    let Ok(window) = windows.single() else { return };
    let aimed = aid.0.then(|| m.button.as_ref().and_then(Posed::middle).and_then(|p| cam.world_to_viewport(at, p).ok())).flatten();
    if aid.0 && aimed.is_none() {
        warn!("test aid: the terminal's power button is not in view");
        aid.0 = false;
    }
    // Map physical cursor coordinates from the current window into the camera's viewport
    // so resize frames never feed unscaled cursor coordinates into a stale viewport.
    let cursor = aimed.or_else(|| window.physical_cursor_position().and_then(|c| map_cursor_to_viewport(c, window, cam)));
    let ray = cursor.and_then(|c| cam.viewport_to_world(at, c).ok());
    pointer.canvas = None;
    let Some(ray) = ray else { return };
    let (origin, dir) = (ray.origin, Vec3::from(ray.direction));
    let glass = m.glass.hit(origin, dir);
    let button = m.button.as_ref().and_then(|b| b.hit(origin, dir));
    match (glass, button) {
        (Some((t, uv)), b) if b.is_none_or(|(bt, _)| t < bt) => pointer.canvas = canvas_point(uv),
        (_, Some(_)) if mouse.just_pressed(MouseButton::Left) || aid.0 => {
            info!("terminal: the power button pressed");
            out.write(TerminalInput::Exit);
            aid.0 = false;
        }
        _ => {}
    }
}

/// The glare's material on Bevy's own additive material, from the model's: its colour,
/// texel x GLARE_LINEAR_SCALE, added in linear light. The source's authored set comes off
/// first (#2981, `clear_for_unlit_copy`, as for the glass): no ORM, no depth map, and a height
/// overlay's depth, method and layers back to the legacy look's.
fn glare_material(source: &NifMaterial) -> StandardMaterial {
    let mut own = source.clone();
    nvf_assets::authored::clear_for_unlit_copy(&mut own);
    let mut m = own.base;
    m.base_color = Color::linear_rgb(GLARE_LINEAR_SCALE.x, GLARE_LINEAR_SCALE.y, GLARE_LINEAR_SCALE.z);
    m.emissive = LinearRgba::BLACK;
    m.emissive_texture = None;
    m.normal_map_texture = None;
    m.metallic_roughness_texture = None;
    m.occlusion_texture = None;
    m.depth_map = None;
    m.unlit = true;
    m.alpha_mode = AlphaMode::Add;
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2981 review H3: the glare copy of a material wearing a height overlay keeps nothing of
    /// it: no depth map, and the legacy look's depth, method and layer count.
    #[test]
    fn the_glare_copy_drops_a_height_overlay_whole() {
        use nvf_assets::authored::{LegacyLook, Parallax};
        let mut images = Assets::<Image>::default();
        let mut source = nvf_assets::nif_material(StandardMaterial::default());
        let baseline = Parallax::default();
        source.extension.legacy = Some(LegacyLook { normal: None, specular: None, roughness: 0.7, reflectance: 0.3, metallic: 0.0, tangents: true, specular_tint: Color::WHITE, parallax: baseline.clone(), scripted_tint: None });
        let mut overlay = Parallax::height(images.add(Image::default()), 0.07);
        overlay.method = bevy::pbr::ParallaxMappingMethod::DEFAULT_RELIEF_MAPPING;
        overlay.put(&mut source.base);
        source.extension.height_overlay = true;
        let glare = glare_material(&source);
        assert_eq!(Parallax::of(&glare), baseline, "depth map, depth, method and layers as without the overlay");
        assert!(glare.unlit && matches!(glare.alpha_mode, AlphaMode::Add));
        assert!(source.base.depth_map.is_some(), "the source left alone");
    }

    #[test]
    fn the_canvas_starts_at_the_glass_corner() {
        assert_eq!(canvas_point(Vec2::ZERO), Some(Vec2::ZERO));
        // The glass's far corner (0.767, 0.755) is past the canvas's right edge.
        assert_eq!(canvas_point(Vec2::new(0.767, 0.755)), None);
        assert!(canvas_point(Vec2::new(0.7, 0.7)).is_some());
    }
    #[test]
    fn flat_terminal_capture_clears_stale_monitor_pointer_and_power_aid_without_exit() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::input::InputPlugin))
            .init_resource::<nvf_play::bindings::Bindings>()
            .init_resource::<nvf_play::terminal::touch::Settings>()
            .insert_resource(PowerAid(true))
            .insert_resource(TerminalPointer { canvas: Some(Vec2::ONE) })
            .insert_resource(TerminalScreen(Some(nvf_play::terminal::Session {
                reference: fnv_sim::FormId(1), base: fnv_sim::FormId(2),
                page: nvf_play::terminal::Page::LockedOut(["Synthetic".into(), "Fixture".into()]),
            })))
            .add_message::<TerminalInput>()
            .add_systems(Update, follow_pointer);
        app.world_mut().resource_mut::<nvf_play::terminal::touch::Settings>().enabled = true;
        app.update();
        assert!(app.world().resource::<TerminalPointer>().canvas.is_none());
        assert!(!app.world().resource::<PowerAid>().0);
        assert_eq!(app.world().resource::<Messages<TerminalInput>>().len(), 0);
    }

    #[test]
    fn spawn_monitor_missing_bounds_or_glass_leaks_zero_entities_and_images() {
        use nvf_assets::model::{ModelCtx, PreparedModel, PreparedShape};
        use nvf_assets::NifMaterial;
        let (mut app, _files) = crate::outfits::tests::asset_fixture();
        app.init_resource::<Assets<StandardMaterial>>();
        let mesh_handle = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        ));
        let mat_handle = app.world_mut().resource_mut::<Assets<NifMaterial>>().add(NifMaterial::default());
        let picture = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
        let initial_images = app.world().resource::<Assets<Image>>().len();
        let initial_entities = app.world().entities().len();

        let model_without_bounds = PreparedModel {
            root: Affine3A::IDENTITY,
            shapes: vec![PreparedShape {
                name: Some("screen:0".into()),
                mesh: mesh_handle,
                material: mat_handle,
                transform: Affine3A::IDENTITY,
                ancestors: Vec::new(),
                node: None,
                own: Affine3A::IDENTITY,
                cpu: None,
                static_cpu: None,
                trans_cpu: None,
                segments: Vec::new(),
                external_emittance: false,
                look: nvf_assets::material_anim::Look::stored([0.0; 3], 1.0, 1.0),
                missing_diffuse: None,
                block: 0,
            }],
            bounds: None,
            ..Default::default()
        };

        let mut system_state = bevy::ecs::system::SystemState::<(
            Commands,
            ModelCtx,
            ResMut<Assets<StandardMaterial>>,
        )>::new(app.world_mut());
        let (mut commands, mut models, mut plain) = system_state.get_mut(app.world_mut()).unwrap();
        // fit_model=true with bounds=None must bail out BEFORE spawning any shape or allocating any image.
        let res = spawn_monitor(
            &mut commands,
            &mut models,
            &mut plain,
            &model_without_bounds,
            &picture,
            TARGET,
            Extent3d { width: 640, height: 480, depth_or_array_layers: 1 },
            MONITOR_LAYER,
            "Dialogue terminal",
            true,
            -3,
            true,
            false,
            Vec3::ZERO,
        );
        assert!(res.is_none());
        // fit_model=false with missing cpu glass must also bail out with zero leaks.
        let res_no_glass = spawn_monitor(
            &mut commands,
            &mut models,
            &mut plain,
            &model_without_bounds,
            &picture,
            TARGET,
            Extent3d { width: 640, height: 480, depth_or_array_layers: 1 },
            MONITOR_LAYER,
            "Terminal",
            false,
            -4,
            false,
            true,
            PLACE,
        );
        assert!(res_no_glass.is_none());
        system_state.apply(app.world_mut());

        assert_eq!(app.world().entities().len(), initial_entities, "no leaked monitor entities");
        assert_eq!(app.world().resource::<Assets<Image>>().len(), initial_images, "no leaked full-display images");
    }

    /// Build a posed flat monitor glass matching `TerminalInterface01.nif`'s `0.735` view-height
    /// coverage and `screen:0` UV extent `(0..0.767, 0..0.755)` in `1350x960` logical space.
    fn posed_monitor_glass() -> Posed {
        let place = Affine3A::from_translation(PLACE) * Affine3A::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        // At DISTANCE = 38.5 and FOV = 0.15, full view height at y = 0 is 2 * 38.5 * tan(0.075).
        let view_h = 2.0 * DISTANCE * (FOV * 0.5).tan();
        let glass_h = 0.735 * view_h;
        let glass_w = glass_h * (0.767 * TEXTURE_UNITS.x) / (0.755 * TEXTURE_UNITS.y);
        let z_mid = -DROP;
        let (hx, hz) = (glass_w * 0.5, glass_h * 0.5);
        // Game space: X right, Y depth, Z up.
        let pts = [
            Vec3::new(-hx, 0.0, z_mid + hz),
            Vec3::new(hx, 0.0, z_mid + hz),
            Vec3::new(-hx, 0.0, z_mid - hz),
            Vec3::new(hx, 0.0, z_mid - hz),
        ]
        .map(|p| place.transform_point3(p));
        Posed {
            points: pts.to_vec(),
            uvs: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(0.767, 0.0),
                Vec2::new(0.0, 0.755),
                Vec2::new(0.767, 0.755),
            ],
            triangles: vec![[0, 2, 1], [1, 2, 3]],
        }
    }

    #[test]
    fn projected_glass_scale_tracks_viewport_resolution_and_caps_at_max_scale() {
        let glass = posed_monitor_glass();
        let ext = |w, h| Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        assert_eq!(projected_glass_scale(&glass, ext(1280, 720)), 1.0);
        assert_eq!(projected_glass_scale(&glass, ext(1920, 1080)), 1.125);
        assert_eq!(projected_glass_scale(&glass, ext(2560, 1440)), 1.5);
        assert_eq!(projected_glass_scale(&glass, ext(3840, 2160)), 2.25);
        assert_eq!(projected_glass_scale(&glass, ext(7680, 4320)), nvf_play::terminal::MAX_SCALE);
    }

    fn terminal_view_test_app(
        width: u32,
        height: u32,
        glass_height_fraction: f32,
        with_power_button: bool,
        has_screen_glass: bool,
    ) -> (App, crate::outfits::tests::TestFiles) {
        use bevy::asset::{AssetEventSystems, AssetPlugin};
        use bevy::camera::{CameraPlugin, CameraUpdateSystems};
        use bevy::mesh::MeshPlugin;
        use bevy::window::{ExitCondition, WindowPlugin};

        let (mut app, files) = crate::outfits::tests::asset_fixture();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::image::ImagePlugin::default(),
            MeshPlugin,
            CameraPlugin,
            bevy::transform::TransformPlugin,
            bevy::input::InputPlugin,
            WindowPlugin {
                primary_window: Some(Window {
                    resolution: bevy::window::WindowResolution::new(width, height),
                    ..default()
                }),
                exit_condition: ExitCondition::DontExit,
                ..default()
            },
        ))
        .init_asset::<NifMaterial>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<bevy::render::texture::ManualTextureViews>()
        .init_resource::<nvf_play::bindings::Bindings>()
        .configure_sets(Update, (nvf_play::PlaySet::Ui, nvf_play::PlaySet::Sync).chain())
        .add_systems(PostStartup, bevy::render::camera::camera_system.in_set(CameraUpdateSystems))
        .add_systems(
            PostUpdate,
            bevy::render::camera::camera_system
                .in_set(CameraUpdateSystems)
                .before(AssetEventSystems)
                .before(bevy::camera::visibility::update_frusta),
        )
        .add_plugins(TerminalViewPlugin);
        nvf_play::terminal::register_raster_target(&mut app);

        let view_h = 2.0 * DISTANCE * (FOV * 0.5).tan();
        let hz = glass_height_fraction * view_h * 0.5;
        let hx = hz * (0.767 * TEXTURE_UNITS.x) / (0.755 * TEXTURE_UNITS.y);
        let z_mid = -DROP;
        let nif_bytes = {
            let push_shape = |name_idx: u32, data_idx: u32| -> Vec<u8> {
                let mut s = Vec::new();
                s.extend([name_idx, 0, u32::MAX, 14].into_iter().flat_map(u32::to_le_bytes));
                s.extend([0.0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1.].into_iter().flat_map(f32::to_le_bytes));
                s.extend([0u32, u32::MAX, data_idx, u32::MAX, 0, u32::MAX].into_iter().flat_map(u32::to_le_bytes));
                s.push(0);
                s
            };
            let push_quad = |bounds: [f32; 4], y: f32, uv: [f32; 2]| -> Vec<u8> {
                let [left, bottom, right, top] = bounds;
                let mut d = Vec::new();
                d.extend(0u32.to_le_bytes());
                d.extend(4u16.to_le_bytes());
                d.extend([0, 0, 1]);
                d.extend([left, y, top, right, y, top, left, y, bottom, right, y, bottom].into_iter().flat_map(f32::to_le_bytes));
                d.extend(1u16.to_le_bytes());
                d.push(0);
                d.extend([0.0f32, 0., 0., 8.].into_iter().flat_map(f32::to_le_bytes));
                d.push(0);
                d.extend([0.0f32, 0., uv[0], 0., 0., uv[1], uv[0], uv[1]].into_iter().flat_map(f32::to_le_bytes));
                d.extend(0u16.to_le_bytes());
                d.extend(u32::MAX.to_le_bytes());
                for v in [2u16, 1, 4] { d.extend(v.to_le_bytes()); }
                d.push(1);
                for v in [0u16, 1, 2, 3] { d.extend(v.to_le_bytes()); }
                d
            };
            let mut root_full = Vec::new();
            root_full.extend([0u32, 0, u32::MAX, 14].into_iter().flat_map(u32::to_le_bytes));
            root_full.extend([0.0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1.].into_iter().flat_map(f32::to_le_bytes));
            let mut blocks = Vec::new();
            let mut block_type_idx = vec![0u16, 1, 2];
            let screen_name = if has_screen_glass { "screen:0" } else { "case:0" };
            let mut names = vec!["Root", screen_name];
            if with_power_button {
                root_full.extend([0u32, u32::MAX, 2, 1, 3, 0].into_iter().flat_map(u32::to_le_bytes));
                blocks.push(root_full);
                blocks.push(push_shape(1, 2));
                blocks.push(push_quad([-hx, z_mid - hz, hx, z_mid + hz], 0.0, [0.767, 0.755]));
                blocks.push(push_shape(2, 4));
                blocks.push(push_quad([hx + 0.1, z_mid - hz, hx + 0.45, z_mid - hz + 0.35], -0.10, [1.0, 1.0]));
                block_type_idx.extend([1, 2]);
                names.push("PowerButton:0");
            } else {
                root_full.extend([0u32, u32::MAX, 1, 1, 0].into_iter().flat_map(u32::to_le_bytes));
                blocks.push(root_full);
                blocks.push(push_shape(1, 2));
                blocks.push(push_quad([-hx, z_mid - hz, hx, z_mid + hz], 0.0, [0.767, 0.755]));
            }
            let block_types = ["NiNode", "NiTriStrips", "NiTriStripsData"];
            let mut out = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
            out.extend(0x1402_0007u32.to_le_bytes());
            out.push(1);
            out.extend([11u32, blocks.len() as u32, 34].into_iter().flat_map(u32::to_le_bytes));
            out.extend([1, 0, 1, 0, 1, 0]);
            out.extend((block_types.len() as u16).to_le_bytes());
            for kind in block_types {
                out.extend((kind.len() as u32).to_le_bytes());
                out.extend(kind.as_bytes());
            }
            for idx in block_type_idx { out.extend(idx.to_le_bytes()); }
            for b in &blocks { out.extend((b.len() as u32).to_le_bytes()); }
            out.extend([names.len() as u32, names.iter().map(|s| s.len() as u32).max().unwrap()].into_iter().flat_map(u32::to_le_bytes));
            for n in names {
                out.extend((n.len() as u32).to_le_bytes());
                out.extend(n.as_bytes());
            }
            out.extend(0u32.to_le_bytes());
            for b in blocks { out.extend(b); }
            out.extend([1u32, 0].into_iter().flat_map(u32::to_le_bytes));
            out
        };
        let nif_dir = files.path().join("meshes/terminals");
        std::fs::create_dir_all(&nif_dir).unwrap();
        std::fs::write(nif_dir.join("terminalinterface01.nif"), nif_bytes).unwrap();
        let schema = app.world().resource::<nvf_assets::GameData>().schema.clone();
        app.insert_resource(nvf_assets::GameData::new(
            std::sync::Arc::new(fnv_vfs::Vfs::open(files.path(), &[]).unwrap()),
            schema,
        ));
        (app, files)
    }

    fn test_terminal_session(label: &str) -> nvf_play::terminal::Session {
        nvf_play::terminal::Session {
            reference: fnv_sim::FormId(1),
            base: fnv_sim::FormId(2),
            page: nvf_play::terminal::Page::LockedOut([label.into(), "Test".into()]),
        }
    }

    fn terminal_glass_material_id(app: &mut App) -> AssetId<NifMaterial> {
        let mut mat_q = app.world_mut().query::<(&Name, &MeshMaterial3d<NifMaterial>)>();
        mat_q
            .iter(app.world())
            .find(|(n, _)| n.as_str() == "Terminal monitor screen:0")
            .unwrap()
            .1
             .0
            .id()
    }

    #[test]
    fn monitor_preserves_logical_1350x960_uv_and_pointer_hit_testing_across_resolutions_and_resize() {
        let (mut app, _files) = terminal_view_test_app(1280, 720, 0.735, true, true);

        // Open a terminal at 720p -> stays 1280x960 (1.0x).
        app.world_mut().resource_mut::<TerminalScreen>().0 = Some(nvf_play::terminal::Session {
            reference: fnv_sim::FormId(1),
            base: fnv_sim::FormId(2),
            page: nvf_play::terminal::Page::LockedOut(["Locked".into(), "Out".into()]),
        });
        app.update();
        app.update();

        let expected_uv = bevy::math::Affine2::from_scale(TEXTURE_UNITS / TARGET.as_vec2());
        let initial_mv_handle = app.world().resource::<MonitorView>().image.clone();
        let initial_mon_camera = app.world().resource::<Monitor>().camera;
        let initial_image_count = app.world().resource::<Assets<Image>>().len();
        let glass_mat_id = {
            let mut mat_q = app.world_mut().query::<(&Name, &MeshMaterial3d<NifMaterial>)>();
            mat_q.iter(app.world()).find(|(n, _)| n.as_str() == "Terminal monitor screen:0").unwrap().1.0.id()
        };
        let win_entity = {
            let mut wq = app.world_mut().query_filtered::<Entity, With<PrimaryWindow>>();
            wq.single(app.world()).unwrap()
        };

        // Project a world-space point onto a target `(w, h)` physical viewport using the
        // monitor camera's exact placement and perspective math so we can test clicks on the
        // very first resize frame before `PostUpdate` camera_system runs.
        let project_at = |world_pt: Vec3, w: u32, h: u32| -> Vec2 {
            let place = Affine3A::from_translation(PLACE) * Affine3A::from_rotation_x(-std::f32::consts::FRAC_PI_2);
            let eye = place.transform_point3(Vec3::new(0.0, -DISTANCE, -DROP));
            let aim = place.transform_point3(Vec3::new(0.0, 0.0, -DROP));
            let view = Transform::from_translation(eye).looking_at(aim, Vec3::Y).to_matrix().inverse();
            let proj = PerspectiveProjection {
                fov: FOV,
                near: 1.0,
                far: 200.0,
                aspect_ratio: w as f32 / h as f32,
                ..default()
            }
            .get_clip_from_view();
            let clip = proj * view * world_pt.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            Vec2::new((ndc.x * 0.5 + 0.5) * w as f32, (0.5 - ndc.y * 0.5) * h as f32)
        };

        let assert_state = |app: &mut App, w: u32, h: u32, expected_scale: f32| -> AssetId<Image> {
            let ti = app.world().resource::<TerminalImage>();
            assert_eq!(ti.scale, expected_scale);
            let expected_px = UVec2::new((1280.0 * expected_scale) as u32, (960.0 * expected_scale) as u32);
            assert_eq!(ti.pixel_size(), expected_px);
            let ti_id = ti.image.id();
            let ti_img = app.world().resource::<Assets<Image>>().get(ti_id).unwrap();
            assert_eq!(ti_img.width(), expected_px.x);
            assert_eq!(ti_img.height(), expected_px.y);
            let RenderTarget::Image(rt) = app.world().get::<RenderTarget>(ti.camera).unwrap() else {
                panic!("expected Image render target");
            };
            assert_eq!(rt.handle.id(), ti_id);
            assert_eq!(rt.scale_factor, expected_scale);
            let ti_cam = app.world().get::<Camera>(ti.camera).unwrap();
            let ti_info = ti_cam.computed.target_info.as_ref().expect("TerminalImage camera target_info");
            assert_eq!(ti_info.scale_factor, expected_scale);
            assert_eq!(ti_info.physical_size, expected_px);

            let mv = app.world().resource::<MonitorView>();
            assert_eq!(mv.image, initial_mv_handle, "MonitorView handle must stay stable");
            let mv_img = app.world().resource::<Assets<Image>>().get(&mv.image).unwrap();
            assert_eq!(mv_img.width(), w);
            assert_eq!(mv_img.height(), h);
            let mon = app.world().resource::<Monitor>();
            assert_eq!(mon.camera, initial_mon_camera, "monitor stays mounted without respawning");
            let mon_cam = app.world().get::<Camera>(mon.camera).unwrap();
            assert_eq!(mon_cam.physical_viewport_size(), Some(UVec2::new(w, h)));

            let mat = app.world().resource::<Assets<NifMaterial>>().get(glass_mat_id).unwrap();
            assert_eq!(mat.base.base_color_texture.as_ref().map(Handle::id), Some(ti_id), "glass NifMaterial must rebind to the active TerminalImage handle");
            assert_eq!(mat.base.uv_transform, expected_uv, "logical 1350x960 UV transform must stay invariant");
            ti_id
        };

        let handle_720 = assert_state(&mut app, 1280, 720, 1.0);
        let glass_center_world = app.world().resource::<Monitor>().glass.at_uv(Vec2::new(480.0, 360.0) / TEXTURE_UNITS).unwrap();

        // 1. Single-update resize: 720p -> 1440p with 1.25 fractional DPI + pointer hit on first frame.
        //    Verify TerminalImage swaps to a fresh AssetId and screen:0's NifMaterial emits Modified
        //    so bindless slabs / non-bindless bind groups rebind to the new GPU TextureView.
        app.world_mut().resource_mut::<Messages<AssetEvent<NifMaterial>>>().clear();
        {
            let res = &mut app.world_mut().get_mut::<Window>(win_entity).unwrap().resolution;
            res.set_scale_factor_override(Some(1.25));
            res.set_physical_resolution(2560, 1440);
        }
        let p_1440 = project_at(glass_center_world, 2560, 1440);
        app.world_mut().get_mut::<Window>(win_entity).unwrap().set_physical_cursor_position(Some(p_1440.as_dvec2()));
        app.update();
        let handle_1440 = assert_state(&mut app, 2560, 1440, 1.5);
        assert_ne!(handle_1440, handle_720, "scale change must swap to a fresh TerminalImage AssetId");
        let mat_events: Vec<_> = app.world_mut().resource_mut::<Messages<AssetEvent<NifMaterial>>>().drain().collect();
        assert!(mat_events.contains(&AssetEvent::Modified { id: glass_mat_id }), "glass NifMaterial must emit Modified on raster swap, got {mat_events:?}");
        let hit_1440 = app.world().resource::<TerminalPointer>().canvas.expect("pointer hits on first resize frame");
        assert!(hit_1440.distance(Vec2::new(480.0, 360.0)) < 3.0, "got {hit_1440:?}");

        // 2. Steady frame: zero reallocation, zero leaked images, and zero change flags on
        //    TerminalImage / RenderTarget / ProjectedGlassScale / NifMaterial.
        let ti_cam_entity = app.world().resource::<TerminalImage>().camera;
        app.update();
        assert_eq!(assert_state(&mut app, 2560, 1440, 1.5), handle_1440);
        assert_eq!(app.world().resource::<Assets<Image>>().len(), initial_image_count, "superseded 720p image freed");
        assert!(app.world_mut().resource_mut::<Messages<AssetEvent<NifMaterial>>>().drain().next().is_none(), "no steady-frame NifMaterial thrash");
        assert!(!app.world().resource_ref::<ProjectedGlassScale>().is_changed(), "no steady-frame ProjectedGlassScale thrash");
        assert!(!app.world().resource_ref::<TerminalImage>().is_changed(), "no steady-frame TerminalImage thrash");
        let mut rt_q = app.world_mut().query::<Ref<RenderTarget>>();
        assert!(!rt_q.get(app.world(), ti_cam_entity).unwrap().is_changed(), "no steady-frame RenderTarget thrash");

        // 3. Single-update aspect-ratio change (16:9 -> 4:3, 1600x1200) + selectable entry boundary checks.
        let entry_0_world = app.world().resource::<Monitor>().glass.at_uv(Vec2::new(152.5, 212.0) / TEXTURE_UNITS).unwrap();
        app.world_mut().get_mut::<Window>(win_entity).unwrap().resolution.set_physical_resolution(1600, 1200);
        app.world_mut().get_mut::<Window>(win_entity).unwrap().set_physical_cursor_position(Some(project_at(entry_0_world, 1600, 1200).as_dvec2()));
        app.update();
        let handle_1200 = assert_state(&mut app, 1600, 1200, 1.25);
        assert_ne!(handle_1200, handle_1440);
        let hit_entry_0 = app.world().resource::<TerminalPointer>().canvas.expect("entry 0 hit on single 4:3 resize update");
        assert_eq!(nvf_play::terminal::screen::canvas_index(hit_entry_0), Some(0));

        // Verify `canvas_index` on both sides of selectable entry boundaries via monitor raycasts.
        for (canvas_pt, expected_idx) in [
            (Vec2::new(150.0, 212.0), None),
            (Vec2::new(152.5, 212.0), Some(0)),
            (Vec2::new(353.5, 212.0), Some(11)),
            (Vec2::new(356.5, 212.0), None),
            (Vec2::new(491.5, 212.0), None),
            (Vec2::new(494.5, 212.0), Some(204)),
            (Vec2::new(152.5, 194.0), None),
            (Vec2::new(152.5, 202.0), Some(0)),
        ] {
            let world_pt = app.world().resource::<Monitor>().glass.at_uv(canvas_pt / TEXTURE_UNITS).unwrap();
            app.world_mut().get_mut::<Window>(win_entity).unwrap().set_physical_cursor_position(Some(project_at(world_pt, 1600, 1200).as_dvec2()));
            app.update();
            let got = app.world().resource::<TerminalPointer>().canvas.expect("boundary point on glass");
            assert_eq!(nvf_play::terminal::screen::canvas_index(got), expected_idx, "canvas_index mismatch at {canvas_pt:?} (got {got:?})");
        }
        assert_eq!(app.world().resource::<Assets<Image>>().len(), initial_image_count, "no leaked images after aspect-ratio resize");

        // 4. Single-update 8K resize hits exact 3.0x VRAM cap (3840x2880) and rebinds glass material.
        app.world_mut().get_mut::<Window>(win_entity).unwrap().resolution.set_physical_resolution(7680, 4320);
        app.world_mut().get_mut::<Window>(win_entity).unwrap().set_physical_cursor_position(Some(project_at(glass_center_world, 7680, 4320).as_dvec2()));
        app.update();
        let handle_8k = assert_state(&mut app, 7680, 4320, nvf_play::terminal::MAX_SCALE);
        assert_ne!(handle_8k, handle_1200);
        let hit_5k = app.world().resource::<TerminalPointer>().canvas.expect("pointer hits at 3.0x cap");
        assert!(hit_5k.distance(Vec2::new(480.0, 360.0)) < 3.0, "got {hit_5k:?}");

        // 5. Single-update aspect-ratio change (16:9 -> 21:9 ultrawide 2560x1080, 1.5 fractional DPI)
        //    with a left-click on `PowerButton:0` on the VERY FIRST resize update.
        let button_world = app.world().resource::<Monitor>().button.as_ref().and_then(Posed::middle).expect("PowerButton:0 posed");
        {
            let res = &mut app.world_mut().get_mut::<Window>(win_entity).unwrap().resolution;
            res.set_scale_factor_override(Some(1.5));
            res.set_physical_resolution(2560, 1080);
        }
        app.world_mut().get_mut::<Window>(win_entity).unwrap().set_physical_cursor_position(Some(project_at(button_world, 2560, 1080).as_dvec2()));
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            button: MouseButton::Left,
            state: bevy::input::ButtonState::Pressed,
            window: win_entity,
        });
        app.update();
        let handle_21_9 = assert_state(&mut app, 2560, 1080, 1.125);
        assert_ne!(handle_21_9, handle_8k);
        let inputs: Vec<_> = app.world_mut().resource_mut::<Messages<TerminalInput>>().drain().collect();
        assert!(inputs.contains(&TerminalInput::Exit), "power button click must hit on first aspect-ratio resize update, got {inputs:?}");
        // One cleanup update drops the superseded 8K image with zero leaks.
        app.update();
        assert_eq!(app.world().resource::<Assets<Image>>().len(), initial_image_count, "no leaked images after all resizes");
    }

    #[test]
    fn direct_high_res_open_rebinds_glass_material_when_projected_scale_supersedes_window_fallback() {
        // Glass covering ~0.82 of view height so projected_glass_scale at 3840x2160 (2.5x)
        // strictly exceeds window_target_scale (2.25x), mirroring Frame 0 -> Frame 1 promotion.
        let (mut app, _files) = terminal_view_test_app(3840, 2160, 0.82, false, true);

        // Open directly at 4K: Frame 0 uses window fallback (2.25x) and mounts the monitor,
        // publishing projected_glass_scale (2.5x).
        app.world_mut().resource_mut::<TerminalScreen>().0 = Some(test_terminal_session("Direct"));
        app.update();
        let id_frame0 = app.world().resource::<TerminalImage>().image.id();
        assert_eq!(app.world().resource::<TerminalImage>().scale, 2.25);
        assert_eq!(
            app.world().resource::<ProjectedGlassScale>().scale_for_viewport(UVec2::new(3840, 2160)),
            Some(2.5),
        );
        let mon_cam_frame0 = app.world().resource::<Monitor>().camera;
        let glass_mat_id = terminal_glass_material_id(&mut app);
        assert_eq!(
            app.world().resource::<Assets<NifMaterial>>().get(glass_mat_id).unwrap().base.base_color_texture.as_ref().map(Handle::id),
            Some(id_frame0),
        );

        // Frame 1: image_scale promotes to projected scale (2.5x = 3200x2400) with a brand-new
        // AssetId<Image>, and `show` updates the glass NifMaterial in-place and emits Modified.
        app.world_mut().resource_mut::<Messages<AssetEvent<NifMaterial>>>().clear();
        app.update();
        let id_frame1 = app.world().resource::<TerminalImage>().image.id();
        assert_eq!(app.world().resource::<TerminalImage>().scale, 2.5);
        assert_ne!(id_frame1, id_frame0, "promotion must allocate a fresh image handle");
        assert_eq!(app.world().resource::<Monitor>().camera, mon_cam_frame0, "monitor stays mounted");
        let mat = app.world().resource::<Assets<NifMaterial>>().get(glass_mat_id).unwrap();
        assert_eq!(mat.base.base_color_texture.as_ref().map(Handle::id), Some(id_frame1), "glass material must bind the promoted 2.5x texture");
        let mat_events: Vec<_> = app.world_mut().resource_mut::<Messages<AssetEvent<NifMaterial>>>().drain().collect();
        assert!(mat_events.contains(&AssetEvent::Modified { id: glass_mat_id }), "glass material must emit Modified on Frame 1 promotion, got {mat_events:?}");

        // Frame 2: steady state emits zero NifMaterial events and frees the superseded 2.25x image.
        app.update();
        assert!(app.world_mut().resource_mut::<Messages<AssetEvent<NifMaterial>>>().drain().next().is_none());
        assert!(app.world().resource::<Assets<Image>>().get(id_frame0).is_none(), "superseded 2.25x fallback image freed");
    }

    #[test]
    fn mounted_monitor_close_fade_reopen_reuses_projected_scale_and_updates_on_resize() {
        // Glass covering 0.805 of view height produces 2.375x (3040x2280) at 3840x2160
        // (differing from 2.25x window fallback) and 1.25x (1600x1200) at 1920x1080.
        let (mut app, _files) = terminal_view_test_app(3840, 2160, 0.805, false, true);
        let win_entity = {
            let mut wq = app.world_mut().query_filtered::<Entity, With<PrimaryWindow>>();
            wq.single(app.world()).unwrap()
        };

        // 1. First open at 3840x2160 promotes from 2.25x fallback to 2.375x (3040x2280).
        app.world_mut().resource_mut::<TerminalScreen>().0 = Some(test_terminal_session("First"));
        app.update();
        assert_eq!(app.world().resource::<TerminalImage>().scale, 2.25);
        assert_eq!(
            app.world().resource::<ProjectedGlassScale>().scale_for_viewport(UVec2::new(3840, 2160)),
            Some(2.375),
        );
        app.update();
        let id_2375 = app.world().resource::<TerminalImage>().image.id();
        assert_eq!(app.world().resource::<TerminalImage>().scale, 2.375);
        assert_eq!(app.world().resource::<TerminalImage>().pixel_size(), UVec2::new(3040, 2280));
        let img_2375 = app.world().resource::<Assets<Image>>().get(id_2375).unwrap();
        assert_eq!((img_2375.width(), img_2375.height()), (3040, 2280));
        app.update();

        // 2. Close + fade updates preserve 2.375x, the exact AssetId<Image>, and cached ProjectedGlassScale.
        let open_glass_mat_id = terminal_glass_material_id(&mut app);
        app.world_mut().resource_mut::<TerminalScreen>().0 = None;
        for frame in 0..2 {
            app.update();
            assert!(app.world().get_resource::<MonitorView>().is_none(), "MonitorView removed while closed");
            assert!(app.world().get_resource::<Monitor>().is_none(), "Monitor despawned while closed");
            // `Assets::track_assets` runs in `PreUpdate`, so the handles dropped in `Update`
            // during frame 0 are collected on frame 1.
            if frame == 1 {
                assert!(
                    app.world().resource::<Assets<NifMaterial>>().get(open_glass_mat_id).is_none(),
                    "glass NifMaterial handle must be released while closed",
                );
            }
            assert_eq!(app.world().resource::<TerminalImage>().scale, 2.375);
            assert_eq!(app.world().resource::<TerminalImage>().image.id(), id_2375);
            assert_eq!(
                app.world().resource::<ProjectedGlassScale>().scale_for_viewport(UVec2::new(3840, 2160)),
                Some(2.375),
            );
        }

        // 3. Reopen at unchanged 3840x2160: Frame 0 and Frame 1 cause ZERO image handle reallocations.
        let ti_tick = app.world().resource_ref::<TerminalImage>().last_changed();
        app.world_mut().resource_mut::<TerminalScreen>().0 = Some(test_terminal_session("Reopen"));
        app.update();
        assert_eq!(app.world().resource::<TerminalImage>().scale, 2.375);
        assert_eq!(app.world().resource::<TerminalImage>().image.id(), id_2375);
        assert_eq!(app.world().resource_ref::<TerminalImage>().last_changed(), ti_tick, "zero reallocation on reopen Frame 0");
        let reopen_glass_mat_id = terminal_glass_material_id(&mut app);
        assert_eq!(
            app.world().resource::<Assets<NifMaterial>>().get(reopen_glass_mat_id).unwrap().base.base_color_texture.as_ref().map(Handle::id),
            Some(id_2375),
        );
        app.world_mut().resource_mut::<Messages<AssetEvent<NifMaterial>>>().clear();
        app.update();
        assert_eq!(app.world().resource::<TerminalImage>().scale, 2.375);
        assert_eq!(app.world().resource::<TerminalImage>().image.id(), id_2375);
        assert_eq!(app.world().resource_ref::<TerminalImage>().last_changed(), ti_tick, "zero reallocation on reopen Frame 1");
        assert!(
            app.world_mut().resource_mut::<Messages<AssetEvent<NifMaterial>>>().drain().next().is_none(),
            "no NifMaterial rebind needed on reopen Frame 1",
        );

        // 4. Close, resize window to 1920x1080 while closed, and reopen -> cleanly updates to 1.25x (1600x1200).
        app.world_mut().resource_mut::<TerminalScreen>().0 = None;
        app.update();
        app.world_mut()
            .get_mut::<Window>(win_entity)
            .unwrap()
            .resolution
            .set_physical_resolution(1920, 1080);
        app.world_mut().resource_mut::<TerminalScreen>().0 = Some(test_terminal_session("Resized"));
        app.update();
        let id_1080_f0 = app.world().resource::<TerminalImage>().image.id();
        assert_ne!(id_1080_f0, id_2375);
        assert_eq!(app.world().resource::<TerminalImage>().scale, 1.125);
        assert_eq!(
            app.world().resource::<ProjectedGlassScale>().scale_for_viewport(UVec2::new(1920, 1080)),
            Some(1.25),
        );
        app.update();
        let id_1080_f1 = app.world().resource::<TerminalImage>().image.id();
        assert_ne!(id_1080_f1, id_1080_f0);
        assert_eq!(app.world().resource::<TerminalImage>().scale, 1.25);
        assert_eq!(app.world().resource::<TerminalImage>().pixel_size(), UVec2::new(1600, 1200));
        let img_125 = app.world().resource::<Assets<Image>>().get(id_1080_f1).unwrap();
        assert_eq!((img_125.width(), img_125.height()), (1600, 1200));
        let glass_mat_1080 = terminal_glass_material_id(&mut app);
        let mat_1080 = app.world().resource::<Assets<NifMaterial>>().get(glass_mat_1080).unwrap();
        assert_eq!(mat_1080.base.base_color_texture.as_ref().map(Handle::id), Some(id_1080_f1));
        app.update();
        assert!(app.world().resource::<Assets<Image>>().get(id_1080_f0).is_none(), "superseded 1080p fallback freed");
    }

    #[test]
    fn flat_fallback_clears_cached_projected_scale() {
        let (mut app, _files) = terminal_view_test_app(3840, 2160, 0.805, false, false);
        *app.world_mut().resource_mut::<ProjectedGlassScale>() =
            ProjectedGlassScale::for_viewport(UVec2::new(3840, 2160), 2.375);
        app.world_mut().resource_mut::<TerminalScreen>().0 = Some(test_terminal_session("Flat"));
        // Frame 0: `show` discovers missing screen:0, sets drawn.failed, and clears the cache.
        app.update();
        assert_eq!(*app.world().resource::<ProjectedGlassScale>(), ProjectedGlassScale::default());
        // Frame 1: `image_scale` reverts to window fallback (2.25x).
        app.update();
        assert_eq!(app.world().resource::<TerminalImage>().scale, 2.25);
        app.world_mut().resource_mut::<TerminalScreen>().0 = None;
        app.update();
        assert_eq!(*app.world().resource::<ProjectedGlassScale>(), ProjectedGlassScale::default());
    }
}
