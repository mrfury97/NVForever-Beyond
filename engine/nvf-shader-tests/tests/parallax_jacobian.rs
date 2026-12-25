//! #8261: the parallax UV Jacobian's position derivatives come from the camera-relative
//! rebuild (`pbr_fragment.wesl` `parallax_camera_relative_position`) in the forward pass and
//! the prepass alike, called at the top level of `pbr_input_from_standard_material` (uniform
//! control flow); a forward decal, a depth-clamping pass and (#8437) a shader with the ray-traced
//! lighting compiled in keep `in.world_position` (that last gate: nvf-assets authored/tests.rs). Composed
//! through Bevy's cache and validated with Naga (support/mod.rs).
//!
//! The rebuild's numbers: a line-by-line f32 mirror of the WESL (pinned to the WESL text by
//! `the_mirror_copies_the_wesl_lines`) against the f64 ray-plane hit of each pixel's ray, for
//! the projections and views the engine draws with.

mod support;
use glam::camera::rh::proj::directx as proj;
use glam::{vec2, DMat4, DVec2, DVec3, DVec4, EulerRot, Mat4, Quat, Vec2, Vec3, Vec4, Vec4Swizzles};
use support::{Compiled, Compiler};

/// A prepass fragment that calls the shared material input, as the deferred pass does
/// (pbr.wesl under PREPASS_PIPELINE), without the deferred writer's own outputs.
const PREPASS_CALLER: &str = "import bevy_pbr::prepass::io::VertexOutput;
import bevy_pbr::render::pbr_fragment::pbr_input_from_standard_material;
@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    return pbr_input_from_standard_material(in, is_front).material.base_color;
}
";

/// Whether `pbr_input_from_standard_material` calls the rebuild among its own top-level
/// statements (not inside a branch).
fn calls_the_rebuild_at_top_level(compiled: &Compiled) -> bool {
    let named = |name: Option<&String>, needle: &str| name.is_some_and(|n| n.contains(needle));
    let (_, material) = compiled
        .module
        .functions
        .iter()
        .find(|(_, f)| named(f.name.as_ref(), "pbr_input_from_standard_material"))
        .expect("pbr_input_from_standard_material");
    material.body.iter().any(|statement| {
        matches!(statement, naga::Statement::Call { function, .. }
            if named(compiled.module.functions[*function].name.as_ref(), "parallax_camera_relative_position"))
    })
}

#[test]
fn the_jacobian_rebuild_runs_in_forward_and_prepass_but_not_for_decals_or_clamped_depth() {
    let mut compiler = Compiler::new(&[]);
    compiler.register("parallax_jacobian_test/prepass.wesl", PREPASS_CALLER.to_owned());
    // The harness gives VERTEX_UVS, VERTEX_UVS_A and (forward, or a normal/deferred prepass)
    // VERTEX_TANGENTS: every def the capture needs.
    for (shader, extra, rebuild) in [
        ("bevy_pbr/render/pbr.wesl", &[][..], true),
        ("bevy_pbr/render/pbr.wesl", &["FORWARD_DECAL", "DEPTH_PREPASS"][..], false),
        (
            "parallax_jacobian_test/prepass.wesl",
            &["PREPASS_PIPELINE", "NORMAL_PREPASS_OR_DEFERRED_PREPASS", "DEFERRED_PREPASS"][..],
            true,
        ),
        (
            "parallax_jacobian_test/prepass.wesl",
            &[
                "PREPASS_PIPELINE",
                "NORMAL_PREPASS_OR_DEFERRED_PREPASS",
                "UNCLIPPED_DEPTH_ORTHO_EMULATION",
            ][..],
            false,
        ),
    ] {
        let compiled = compiler.compile(shader, extra);
        assert_eq!(
            calls_the_rebuild_at_top_level(&compiled),
            rebuild,
            "{shader} {extra:?}: #8261's camera-relative position for the Jacobian"
        );
    }
}

/// The fields of Bevy's view uniform the rebuild reads (bevy_render view/mod.rs `ViewUniform`).
struct View {
    main_pass_viewport: Vec4,
    view_from_clip: Mat4,
    world_from_view: Mat4,
}

impl View {
    /// As bevy_render view/mod.rs fills the uniform: `view_from_clip` is the f32 inverse of the
    /// (jittered) `clip_from_view` the vertex stage projects with.
    fn new(main_pass_viewport: Vec4, clip_from_view: Mat4, world_from_view: Mat4) -> Self {
        Self { main_pass_viewport, view_from_clip: clip_from_view.inverse(), world_from_view }
    }
}

// The mirror, in f32: each function copies the WESL lines quoted above it, one Rust line per
// WESL line (`the_mirror_copies_the_wesl_lines` holds the WESL to these quotes).

// view_transformations.wesl:
//     fn uv_to_ndc(uv: vec2<f32>) -> vec2<f32> {
//         return uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
fn uv_to_ndc(uv: Vec2) -> Vec2 {
    uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0)
}

// view_transformations.wesl:
//     fn position_ndc_to_view(ndc_pos: vec3<f32>) -> vec3<f32> {
//         let view_pos = view_bindings::view.view_from_clip * vec4(ndc_pos, 1.0);
//         return view_pos.xyz / view_pos.w;
fn position_ndc_to_view(view: &View, ndc_pos: Vec3) -> Vec3 {
    let view_pos = view.view_from_clip * ndc_pos.extend(1.0);
    view_pos.xyz() / view_pos.w
}

// view_transformations.wesl:
//     fn direction_view_to_world(view_dir: vec3<f32>) -> vec3<f32> {
//         let world_dir = view_bindings::view.world_from_view * vec4(view_dir, 0.0);
//         return world_dir.xyz;
fn direction_view_to_world(view: &View, view_dir: Vec3) -> Vec3 {
    let world_dir = view.world_from_view * view_dir.extend(0.0);
    world_dir.xyz()
}

// pbr_fragment.wesl:
//     fn parallax_camera_relative_position(frag_coord: vec4<f32>) -> vec3<f32> {
//         let uv = (frag_coord.xy - view.main_pass_viewport.xy) / view.main_pass_viewport.zw;
//         return direction_view_to_world(position_ndc_to_view(vec3(uv_to_ndc(uv), frag_coord.z)));
fn parallax_camera_relative_position(view: &View, frag_coord: Vec4) -> Vec3 {
    let uv = (frag_coord.xy() - view.main_pass_viewport.xy()) / view.main_pass_viewport.zw();
    direction_view_to_world(view, position_ndc_to_view(view, uv_to_ndc(uv).extend(frag_coord.z)))
}

/// The WESL the mirror copies: file (under vendor/bevy_pbr/src/render), the function's first
/// line, and its body's lines.
const MIRRORED: [(&str, &str, &[&str]); 4] = [
    (
        "view_transformations.wesl",
        "fn uv_to_ndc(uv: vec2<f32>) -> vec2<f32> {",
        &["return uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0);"],
    ),
    (
        "view_transformations.wesl",
        "fn position_ndc_to_view(ndc_pos: vec3<f32>) -> vec3<f32> {",
        &["let view_pos = view_bindings::view.view_from_clip * vec4(ndc_pos, 1.0);", "return view_pos.xyz / view_pos.w;"],
    ),
    (
        "view_transformations.wesl",
        "fn direction_view_to_world(view_dir: vec3<f32>) -> vec3<f32> {",
        &["let world_dir = view_bindings::view.world_from_view * vec4(view_dir, 0.0);", "return world_dir.xyz;"],
    ),
    (
        "pbr_fragment.wesl",
        "fn parallax_camera_relative_position(frag_coord: vec4<f32>) -> vec3<f32> {",
        &[
            "let uv = (frag_coord.xy - view.main_pass_viewport.xy) / view.main_pass_viewport.zw;",
            "return direction_view_to_world(position_ndc_to_view(vec3(uv_to_ndc(uv), frag_coord.z)));",
        ],
    ),
];

#[test]
fn the_mirror_copies_the_wesl_lines() {
    for (file, signature, body) in MIRRORED {
        let path = format!("{}/../vendor/bevy_pbr/src/render/{file}", env!("CARGO_MANIFEST_DIR"));
        let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let lines: Vec<&str> = source.lines().map(str::trim).collect();
        let start = lines.iter().position(|l| *l == signature).unwrap_or_else(|| panic!("{file}: {signature}"));
        let found: Vec<&str> = lines[start + 1..].iter().take_while(|l| **l != "}").copied().collect();
        assert_eq!(found, body, "#8261: {file} `{signature}` changed; change the Rust mirror in this file with it");
    }
}

/// A camera for a case: its (jittered) projection, its world transform and its render size.
struct Camera {
    clip_from_view: Mat4,
    world_from_view: Mat4,
    main_pass_viewport: Vec4,
}

impl Camera {
    fn view(&self) -> View {
        View::new(self.main_pass_viewport, self.clip_from_view, self.world_from_view)
    }
}

/// The truth, in f64: the world position where the ray of the pixel at frame-buffer position
/// `frag` meets the plane through `point` with normal `normal`, and the depth the rasterizer
/// gives that point. The pixel's ray: WebGPU's viewport transform inverted (frame-buffer y
/// down, NDC y up), then the f64 inverse of the camera's matrices at two depths (reverse-Z:
/// 1 is the near plane, 0.5 lies beyond it for both projections).
fn ray_hit(camera: &Camera, point: DVec3, normal: DVec3, frag: DVec2) -> (DVec3, f64) {
    let clip_from_view = camera.clip_from_view.as_dmat4();
    let world_from_view = camera.world_from_view.as_dmat4();
    let world_from_clip: DMat4 = world_from_view * clip_from_view.inverse();
    let viewport = camera.main_pass_viewport.as_dvec4();
    let ndc = DVec2::new(
        2.0 * (frag.x - viewport.x) / viewport.z - 1.0,
        1.0 - 2.0 * (frag.y - viewport.y) / viewport.w,
    );
    let unproject = |z: f64| {
        let p = world_from_clip * DVec4::new(ndc.x, ndc.y, z, 1.0);
        p.truncate() / p.w
    };
    let (near, beyond) = (unproject(1.0), unproject(0.5));
    let along = beyond - near;
    let hit = near + along * ((point - near).dot(normal) / along.dot(normal));
    let clip = clip_from_view * world_from_view.inverse() * hit.extend(1.0);
    (hit, clip.z / clip.w)
}

/// Where on the render the checked pixels sit, as fractions of its width and height.
const GRID: [f64; 5] = [0.2, 0.35, 0.5, 0.65, 0.8];

/// The worst relative error of the rebuilt per-pixel position changes (as `dpdx`: the pixel to
/// the right minus this one, in f32; as `dpdy`: the pixel below) against the true ones, over
/// planes 50, 500 and 5,000 units ahead on the view axis, tilted 35 degrees about the view's x
/// axis, and a 5 x 5 grid of pixels, counting only hits 50 to 5,000 units from the camera that
/// the camera draws (depth in (0, 1]: the reflection camera's oblique near plane clips what
/// lies below the water); and how many pixels counted. `view` is what the shader reads;
/// `camera` is what drew the frame.
fn worst_error(camera: &Camera, view: &View) -> (f64, usize) {
    let world_from_view = camera.world_from_view.as_dmat4();
    let eye = world_from_view.w_axis.truncate();
    let viewport = camera.main_pass_viewport.as_dvec4();
    let tilt = 35f64.to_radians();
    let rebuilt = |x: f64, y: f64, depth: f64| {
        parallax_camera_relative_position(view, Vec4::new(x as f32, y as f32, depth as f32, 1.0))
    };
    let (mut worst, mut counted) = (0.0f64, 0);
    for distance in [50.0, 500.0, 5000.0] {
        // The plane in view space: through (0, 0, -distance), spanned by x and y tilted 35 deg.
        let point = world_from_view.transform_point3(DVec3::new(0.0, 0.0, -distance));
        let normal = world_from_view
            .transform_vector3(DVec3::X)
            .cross(world_from_view.transform_vector3(DVec3::new(0.0, tilt.cos(), -tilt.sin())));
        for across in GRID {
            for down in GRID {
                let x = (viewport.x + across * viewport.z).floor() + 0.5;
                let y = (viewport.y + down * viewport.w).floor() + 0.5;
                let (here, depth) = ray_hit(camera, point, normal, DVec2::new(x, y));
                if !(50.0..=5000.0).contains(&(here - eye).length()) || depth <= 0.0 || depth > 1.0 {
                    continue;
                }
                counted += 1;
                let at_here = rebuilt(x, y, depth);
                for (dx, dy) in [(1.0, 0.0), (0.0, 1.0)] {
                    let (there, there_depth) = ray_hit(camera, point, normal, DVec2::new(x + dx, y + dy));
                    let truth = there - here;
                    let derivative = (rebuilt(x + dx, y + dy, there_depth) - at_here).as_dvec3();
                    worst = worst.max((derivative - truth).length() / truth.length());
                }
            }
        }
    }
    (worst, counted)
}

/// bevy_render camera.rs `TemporalJitter::jitter_projection`: TAA's and the upscalers'
/// sub-pixel offset folded into the projection.
fn jittered(mut clip_from_view: Mat4, offset: Vec2, view_size: Vec2) -> Mat4 {
    let mut jitter = (offset * vec2(2.0, -2.0)) / view_size;
    if clip_from_view.w_axis.w == 1.0 {
        jitter *= vec2(clip_from_view.x_axis.x, clip_from_view.y_axis.y) * 0.5;
    }
    clip_from_view.z_axis.x += jitter.x;
    clip_from_view.z_axis.y += jitter.y;
    clip_from_view
}

/// An exterior camera position (no render origin: world coordinates in the tens of thousands).
const EYE: Vec3 = Vec3::new(70_000.0, 300.0, -40_000.0);
const FULL: Vec4 = Vec4::new(0.0, 0.0, 1920.0, 1080.0);
const RENDER: Vec4 = Vec4::new(0.0, 0.0, 960.0, 540.0);
/// A camera `Viewport` at (320, 180), 960x540, on a 1920x1080 target: bevy_render camera.rs
/// extracts the view's `viewport` as that origin and size (`main_pass_viewport` the same with no
/// resolution override), and camera_system gives the projection the viewport's own aspect.
const SUB: Vec4 = Vec4::new(320.0, 180.0, 960.0, 540.0);
const JITTER: Vec2 = Vec2::new(0.3125, -0.4375);

/// Bevy's `PerspectiveProjection` (bevy_camera projection.rs): reverse-Z, infinite far plane.
fn perspective(size: Vec4) -> Mat4 {
    proj::perspective_infinite_reverse(70f32.to_radians(), size.z / size.w, 0.1)
}

/// bevy_camera 0.20.1 projection.rs `PerspectiveProjection::adjust_perspective_matrix_for_clip_plane`
/// (private there), what a `near_clip_plane` does: the depth row replaced so that `plane` (view
/// space; normal towards what is kept, w the negative distance) is the near plane and the far
/// plane passes through the frustum's corner opposite it.
fn oblique(mut clip_from_view: Mat4, plane: Vec4) -> Mat4 {
    let q = clip_from_view.inverse() * Vec4::new(plane.x.signum(), plane.y.signum(), 0.0, 1.0);
    let a = -q.z / plane.dot(q);
    let row = Vec4::NEG_Z - plane * a;
    clip_from_view.x_axis.z = row.x;
    clip_from_view.y_axis.z = row.y;
    clip_from_view.z_axis.z = row.z;
    clip_from_view.w_axis.z = row.w;
    clip_from_view
}

#[test]
fn the_rebuild_gives_the_true_per_pixel_position_change() {
    let turned = Quat::from_euler(EulerRot::YXZ, (-37f32).to_radians(), (-12f32).to_radians(), 3f32.to_radians());
    let world_from_view = Mat4::from_rotation_translation(turned, EYE);
    // The water reflection's camera: the view mirrored in the plane y = 0.
    let mirrored = Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0)) * world_from_view;
    assert!(mirrored.determinant() < 0.0);
    // Bevy's `OrthographicProjection`: near and far swapped for reverse-Z.
    let half_height = 1000.0;
    let half_width = half_height * FULL.z / FULL.w;
    let orthographic = proj::orthographic(-half_width, half_width, -half_height, half_height, 6000.0, 0.0);
    let cases = [
        ("a: reverse-Z infinite perspective", Camera { clip_from_view: perspective(FULL), world_from_view, main_pass_viewport: FULL }),
        (
            "b: jittered perspective",
            Camera { clip_from_view: jittered(perspective(FULL), JITTER, FULL.zw()), world_from_view, main_pass_viewport: FULL },
        ),
        (
            "c: jittered perspective, render size 960x540 under a 1920x1080 viewport",
            Camera { clip_from_view: jittered(perspective(RENDER), JITTER, RENDER.zw()), world_from_view, main_pass_viewport: RENDER },
        ),
        (
            "d: jittered reverse-Z orthographic",
            Camera { clip_from_view: jittered(orthographic, JITTER, FULL.zw()), world_from_view, main_pass_viewport: FULL },
        ),
        ("e: mirrored perspective", Camera { clip_from_view: perspective(FULL), world_from_view: mirrored, main_pass_viewport: FULL }),
        (
            "f: jittered perspective, a 960x540 viewport at (320, 180) of a 1920x1080 target",
            Camera { clip_from_view: jittered(perspective(SUB), JITTER, SUB.zw()), world_from_view, main_pass_viewport: SUB },
        ),
    ];
    for (name, camera) in &cases {
        let (worst, counted) = worst_error(camera, &camera.view());
        assert!(counted >= 30, "#8261 {name}: only {counted} pixels hit 50 to 5,000 units away");
        assert!(worst < 1e-3, "#8261 {name}: the rebuilt per-pixel position change is off by {:.3} %", worst * 100.0);
    }
    // The cases tell the wrong rebuilds apart: the frag coord read against the 1920x1080
    // viewport instead of the 960x540 render size, and the mirrored camera's view-to-world step
    // taken as the rotation it was mirrored from instead of its whole linear part.
    let (_, render) = &cases[2];
    let against_viewport = View { main_pass_viewport: FULL, ..render.view() };
    assert!(worst_error(render, &against_viewport).0 > 0.1, "#8261: the render-size case cannot tell `viewport` from `main_pass_viewport`");
    let (_, reflection) = &cases[4];
    let rotation_only = View { world_from_view: Mat4::from_rotation_translation(turned, mirrored.w_axis.xyz()), ..reflection.view() };
    assert!(worst_error(reflection, &rotation_only).0 > 0.5, "#8261: the mirrored case cannot tell the linear part from a rotation");
    // And the viewport's origin dropped (`frag_coord.xy / main_pass_viewport.zw`) or added: a
    // constant shift of the pixel's NDC, so each pixel's ray is another pixel's, and under
    // perspective its per-pixel change along a tilted plane is off (about 55 % and 109 % here).
    let (_, sub) = &cases[5];
    for (origin, what) in [(Vec2::ZERO, "dropped"), (-SUB.xy(), "added")] {
        let wrong = View { main_pass_viewport: origin.extend(SUB.z).extend(SUB.w), ..sub.view() };
        assert!(worst_error(sub, &wrong).0 > 0.1, "#8261: the sub-viewport case cannot tell the viewport's origin {what}");
    }
}

/// The water reflection's camera as nvforever reflection.rs `update_reflection` builds it: the
/// main camera mirrored in the water plane y = h, its perspective given the oblique near plane
/// that keeps only what lies above h + CLIP_MARGIN (1 unit), the main camera's down in its view
/// space. `mirror * main` stands for the engine's `Transform::from_matrix` of it (the same
/// matrix to rounding), the scale (1, -1, 1) for `reflection_matrix(Vec3::Y)`. No jitter, no
/// viewport: the reflection camera has neither.
///
/// Its own tolerance, 1 % (the other cases: 0.1 %), over the same planes and the same 50 to
/// 5,000 units. The oblique near plane costs depth precision far away: depth no longer falls to
/// 0 with distance but to a value set by the direction (the far plane passes through the
/// frustum's corner), so the f32 frag z's steps are coarse against its change per unit
/// distance; every depth-to-position rebuild in this pass has that, not this one alone. An
/// independent numpy calculation of this case: worst 0.16 % (29 pixels; the planes 50 units
/// ahead lie under the water and are clipped), up to 0.45 % for cameras within 3 units of this
/// height, 2 degrees of this yaw and 1 of this pitch; out to 50,000 units 1.8 % (up to 3.6 %).
/// It grows as the camera nears the water: 1.4 % at 5,000 units 20 units above, 6 % 5 above.
#[test]
fn the_rebuild_holds_for_the_water_reflection_camera_with_its_oblique_near_plane() {
    const CLIP_MARGIN: f32 = 1.0;
    let looking_down = Quat::from_euler(EulerRot::YXZ, (-37f32).to_radians(), (-30f32).to_radians(), 3f32.to_radians());
    let main = Mat4::from_rotation_translation(looking_down, EYE);
    let h = EYE.y - 100.0;
    let mirror = Mat4::from_translation(Vec3::Y * h) * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0)) * Mat4::from_translation(Vec3::NEG_Y * h);
    let normal = (looking_down.inverse() * Vec3::NEG_Y).normalize();
    let reflection = Camera {
        clip_from_view: oblique(perspective(FULL), normal.extend(h - CLIP_MARGIN - EYE.y)),
        world_from_view: mirror * main,
        main_pass_viewport: FULL,
    };
    assert!(reflection.world_from_view.determinant() < 0.0);
    let (worst, counted) = worst_error(&reflection, &reflection.view());
    assert!(counted >= 20, "#8261 reflection camera: only {counted} pixels drawn 50 to 5,000 units away");
    assert!(worst < 1e-2, "#8261 reflection camera: the rebuilt per-pixel position change is off by {:.3} %", worst * 100.0);
    // The case tests the oblique depth row: the plain projection's inverse reads the depth wrong.
    let plain = View { view_from_clip: perspective(FULL).inverse(), ..reflection.view() };
    assert!(worst_error(&reflection, &plain).0 > 0.5, "#8261: the reflection case cannot tell the oblique projection from the plain one");
}

#[test]
fn a_pixel_right_moves_along_the_camera_right_and_a_pixel_down_along_its_down() {
    // Worked by hand: a camera turned +90 degrees about +Y has its right (view +X) on world
    // (0, 0, -1) and its down (view -Y) on world (0, -1, 0). A plane facing it 100 units ahead
    // has reverse-Z depth near / 100 everywhere; with a 90 degree vertical field of view and
    // 1080 rows one pixel spans 2 * 100 * tan(45 deg) / 1080 = 0.185185 units either way.
    let world_from_view = Mat4::from_rotation_translation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), EYE);
    assert!(world_from_view.x_axis.xyz().abs_diff_eq(Vec3::new(0.0, 0.0, -1.0), 1e-6));
    assert!((-world_from_view.y_axis.xyz()).abs_diff_eq(Vec3::new(0.0, -1.0, 0.0), 1e-6));
    let near = 0.1;
    let camera = Camera {
        clip_from_view: proj::perspective_infinite_reverse(std::f32::consts::FRAC_PI_2, FULL.z / FULL.w, near),
        world_from_view,
        main_pass_viewport: FULL,
    };
    let view = camera.view();
    let depth = near / 100.0;
    let step = 200.0 / 1080.0;
    let at = |x: f32, y: f32| parallax_camera_relative_position(&view, Vec4::new(x, y, depth, 1.0)).as_dvec3();
    for (dx, dy, expected) in [(1.0, 0.0, DVec3::new(0.0, 0.0, -step)), (0.0, 1.0, DVec3::new(0.0, -step, 0.0))] {
        let change = at(960.5 + dx, 540.5 + dy) - at(960.5, 540.5);
        assert!(
            (change - expected).length() < 1e-3 * step,
            "#8261: the pixel ({dx}, {dy}) away moves the rebuilt position by {change}, not {expected}"
        );
    }
}
