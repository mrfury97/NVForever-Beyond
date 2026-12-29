// Grass (grass.rs): vertex shader for the main pass and the prepass (depth), so both see
// the same motion, and the main pass's fragment shader.
//
// A grass mesh holds every plant of one type in a quarter of a cell. UV_1 holds, per
// vertex, the sway weight (the model's vertex alpha: 0 at the foot, more towards the
// tips) and the height above the plant's foot (game units).
//
// Wind: a vertex moves along the wind by its sway weight × the wind's magnitude, in waves
// that travel across the ground, so neighbouring plants move nearly together and distant
// ones do not. The wave speed comes from the grass type's wave period and the magnitude
// from the weather's wind speed (grass.md §5).
//
// Distance: beyond the grass distance the plants sink into the ground, each vertex by its
// own height (so the plant flattens) and a little more, over the fade range. The game
// fades its grass out over that range; how it does so is not known (grass.md §5).
//
// Edges (fragment, GRASS_COVERAGE: the view is multisampled): the texture's alpha is cut
// at the model's alpha-test threshold, as in the depth prepass, but texels below the
// threshold are not dropped: they cover a share of the pixel's samples, alpha / threshold
// (alpha to coverage). Strands end softly instead of in hard steps, and thin strands
// whose alpha the smaller mip levels have averaged down stay visible at a distance. The
// share is 1 wherever the prepass wrote depth, so nothing behind is wrongly hidden.
// Without multisampling the alpha is tested as before.
//
// Light (fragment): lit with the ground's normal (grass.rs), but with the ambient light
// and the sun weighted by `light` (grass.md §5).
//
// Burning (nvf_play grass_fire, docs/design/grass-fire.md): the burn map holds a byte per
// 64-unit patch of the ground, wrapping every 512 patches: 0 untouched, up to 0.5 while
// the patch burns, 0.5 to 1 once it has burnt. A plant turns black over the first half
// (its vertex colour), glows like embers while it burns (fragment), and over the second
// half sinks into the ground the way distant grass does.

import bevy_pbr::{
    render::mesh_functions,
    render::mesh_view_bindings::view,
    render::view_transformations::position_world_to_clip,
};
import bevy_render::globals::Globals;
@if(PREPASS_PIPELINE) import bevy_pbr::prepass::io::VertexOutput;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::forward_io::{VertexOutput, FragmentOutput};
@if(!PREPASS_PIPELINE) import bevy_pbr::render::mesh_view_bindings::globals;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::pbr_fragment::pbr_input_from_standard_material;
@if(!PREPASS_PIPELINE) import bevy_pbr::render::pbr_functions::{nvf_apply_pbr_lighting, main_pass_post_lighting_processing};
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS) import bevy_pbr::render::mesh_view_bindings::lights;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS) import bevy_pbr::render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS) import bevy_pbr::render::shadows::fetch_directional_shadow;
// The scrub translucency's sun takes what the surface's own sun takes in the lighting loop
// (pbr_functions.wesl): the contact shadow S, then the sun visibility V = K * min(C, T)
// (sun_visibility.wesl) [design, #6075]. With Ambient occlusion on it also takes the
// occlusion pass's sun contact shadow (ssao_lighting.wesl `nvf_physical_occlusion` .z), as
// the loop's ssao_lighting/hook.rs `PHYSICAL_CONTACT_SHADOW_TEXT` gives the first light.
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && NVF_AMBIENT_OCCLUSION && !NVF_BEND_SHADOWS) import nvforever::ssao_lighting::nvf_physical_occlusion;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH) import nvforever::bend_shadows_lighting::nvf_bend_shadow;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && CONTACT_SHADOWS && DEPTH_PREPASS) import bevy_pbr::render::pbr_functions::calculate_contact_shadow;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && CONTACT_SHADOWS && DEPTH_PREPASS) import bevy_pbr::render::mesh_view_bindings::contact_shadows_settings;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && CONTACT_SHADOWS && DEPTH_PREPASS) import bevy_pbr::render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_CONTACT_SHADOWS_ENABLED_BIT;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && (NVF_SUN_VISIBILITY || (NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH))) import bevy_pbr::render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT;
@if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS && NVF_SUN_VISIBILITY) import nvforever::sun_visibility::nvf_sun_visibility;
@if(!PREPASS_PIPELINE && VISIBILITY_RANGE_DITHER) import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(!PREPASS_PIPELINE && NVF_PHYSICAL_PBR && NVF_SKYLIGHTING) import nvforever::skylighting_sample::nvf_foliage_specular_strength;
@if(!PREPASS_PIPELINE && NVF_SURFACE_BUFFER) import nvf_assets::surface_buffer::{
    nvf_surface_0, nvf_surface_1_with_flags, nvf_surface_2,
    MARK_NONE, FLAG_VALID, FLAG_FOLIAGE,
};
@if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) import bevy_pbr::prepass::bindings::previous_view_uniforms;
// The prepass view bind group holds the globals at binding 1 (the main pass at 11).
@if(PREPASS_PIPELINE) @group(0) @binding(1) var<uniform> globals: Globals;

struct GrassParams {
    // xyz: wind direction (world, horizontal, unit); w: how far a vertex with sway
    // weight 1 moves (game units).
    wind: vec4<f32>,
    // x: wave angular speed (rad/s); y: distance at which the grass starts to go; z:
    // distance over which it goes; w: tuft height before plant scale (game units).
    motion: vec4<f32>,
    // x: factor on the ambient light; y: factor on every other light (the sun);
    // z: tuft horizontal radius before plant scale (game units); w: >0.5 uses canopy normals.
    light: vec4<f32>,
    previous_wind: vec4<f32>,
    previous_motion: vec4<f32>,
    // xyz: player camera position (Bevy world space), w: >0.5 valid (so shadow cascade 0
    // sinks fading grass at the exact same distance as the main camera).
    camera_pos: vec4<f32>,
    previous_camera_pos: vec4<f32>,
    // x: rendered frame of wind/motion change; y: >0 when any grass fire/burn patch is active;
    // z: scrub translucency enabled (>0); w: unused.
    change_frame: vec4<u32>,
}

// Compact 24-byte packed plant instance matching `grass_scatter.wgsl::GrassPlant`.
struct GrassPlant {
    pos_x: f32,
    pos_y: f32,
    pos_z: f32,
    scale_xy: u32,
    normal_xy: u32,
    yaw_shade_fit: u32,
}

const TAU_GRASS: f32 = 6.28318530718;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> grass: GrassParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var burn_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var<storage, read> plants: array<GrassPlant>;

// The burn map's patch size (game units) and size (patches); nvf_play grass_fire PATCH, MAP.
const BURN_PATCH: f32 = 64.0;
const BURN_MAP: i32 = 512;
// How dark burnt grass gets (a factor on its colour) [chosen].
const CHARRED: f32 = 0.05;

// Rotate `v` by the shortest arc mapping +Z to `ground` (matches Quat::from_rotation_arc(Z, ground)).
fn lean_onto_slope(v: vec3<f32>, ground: vec3<f32>) -> vec3<f32> {
    let g_len = length(ground);
    let g = select(vec3<f32>(0.0, 0.0, 1.0), ground / g_len, g_len > 1e-6);
    if g.z >= 0.99999 {
        return v;
    }
    if g.z <= -0.99999 {
        return vec3<f32>(v.x, -v.y, -v.z);
    }
    let q_xyz = vec3<f32>(-g.y, g.x, 0.0);
    let q_w = 1.0 + g.z;
    let inv_len = inverseSqrt(dot(q_xyz, q_xyz) + q_w * q_w);
    let qv = q_xyz * inv_len;
    let qw = q_w * inv_len;
    let t = 2.0 * cross(qv, v);
    return v + qw * t + cross(qv, t);
}

// Canopy normal (Physical lighting): upright at the dense root, tilting radially outward at the tips.
fn grass_canopy_normal(w: vec3<f32>, foot: vec3<f32>, ground: vec3<f32>, max_h: f32, max_r: f32) -> vec3<f32> {
    let g_len = length(ground);
    let g = select(vec3<f32>(0.0, 0.0, 1.0), ground / g_len, g_len > 1e-6);
    let offset = w - foot;
    let proj = dot(offset, g);
    let height = max(proj, 0.0);
    let horiz = offset - g * proj;
    let tip = clamp(height / max(max_h, 1.0), 0.0, 1.0);
    let rad = clamp(length(horiz) / max(max_r, 1.0), 0.0, 1.0);
    let horiz_scale = 0.55 + 0.65 * max(tip, rad * 0.7);
    let up_scale = max(0.85 - 0.30 * tip, 0.40) * max(max_r, 6.0);
    let combined = horiz * horiz_scale + g * up_scale;
    let c_len = length(combined);
    return select(g, combined / c_len, c_len > 1e-6);
}

// The burn map's value at a point (Bevy world space): game (x, y) is Bevy (x, -z)
// (nvforever world.rs `bevy_to_game`).
fn burn_at(world: vec3<f32>) -> f32 {
    // (`patch` is a reserved word in WGSL.)
    let square = vec2<i32>(floor(vec2<f32>(world.x, -world.z) / BURN_PATCH));
    let t = ((square % BURN_MAP) + BURN_MAP) % BURN_MAP;
    return textureLoad(burn_map, t, 0).r;
}

// How far below the ground a plant's foot ends up once it is gone (game units).
const SINK: f32 = 24.0;
// Wave length of the wind's waves along and across the wind (game units) [chosen].
const WAVE_ALONG: f32 = 900.0;
const WAVE_ACROSS: f32 = 2300.0;

// Evaluate the identical deformation at either frame's model, time and camera.
// `distance_sink` is disabled in orthographic shadow prepasses where `view.world_position`
// is the shadow cascade camera origin rather than the player camera.
fn deform(base: vec3<f32>, uv_b: vec2<f32>, wind: vec4<f32>, motion: vec4<f32>, time: f32, camera: vec3<f32>, burn: f32, distance_sink: bool) -> vec3<f32> {
    var world = base;
    let along = wind.xyz;
    let across = vec3<f32>(-along.z, 0.0, along.x);
    let phase = 6.2831853 * (dot(world, along) / WAVE_ALONG + dot(world, across) / WAVE_ACROSS);
    let t = time * motion.x;
    let swing = 0.5 + 0.35 * sin(t - phase) + 0.15 * sin(2.31 * t - 1.7 * phase);
    world += along * (wind.w * uv_b.x * swing);
    let far = select(0.0, clamp((distance(camera, world) - motion.y) / motion.z, 0.0, 1.0), distance_sink);
    let gone = max(far, saturate(burn * 2.0 - 1.0));
    world.y -= gone * (uv_b.y + SINK);
    return world;
}

@vertex
fn vertex(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(7) bevy_mesh_index: u32,
    @builtin(instance_index) instance_index: u32,
) -> VertexOutput {
    var out: VertexOutput;
    let pl = plants[instance_index];

    let foot_game = vec3<f32>(pl.pos_x, pl.pos_y, pl.pos_z);
    let n_xy = unpack2x16snorm(pl.normal_xy);
    let ground_game = vec3<f32>(n_xy.x, n_xy.y, sqrt(max(0.0, 1.0 - dot(n_xy, n_xy))));
    let scale_x = (f32(pl.scale_xy & 0xFFFFu) / 65535.0) * 8.0;
    let scale_y = (f32((pl.scale_xy >> 16u) & 0xFFFFu) / 65535.0) * 8.0;
    let yaw = (f32(pl.yaw_shade_fit & 0xFFFFu) / 65535.0) * TAU_GRASS;
    let shade = f32((pl.yaw_shade_fit >> 16u) & 0xFFu) / 255.0;
    let fit_to_slope = (pl.yaw_shade_fit & (1u << 24u)) != 0u;
    let is_far_lod = (pl.yaw_shade_fit & (1u << 25u)) != 0u;

    let scaled = position * vec3<f32>(scale_x, scale_x, scale_y);
    let cy = cos(yaw);
    let sy = sin(yaw);
    var rotated = vec3<f32>(scaled.x * cy - scaled.y * sy, scaled.x * sy + scaled.y * cy, scaled.z);
    if fit_to_slope {
        rotated = lean_onto_slope(rotated, ground_game);
    }
    let pos_game = foot_game + rotated;
    let uv_b = vec2<f32>(color.a, max(pos_game.z - foot_game.z, 0.0));

    // Game-world (x, y, z) -> Bevy world (x, z, -y) (`world.rs::game_to_bevy`).
    let foot = vec3<f32>(foot_game.x, foot_game.z, -foot_game.y);
    let base_world = vec3<f32>(pos_game.x, pos_game.z, -pos_game.y);
    var burn = 0.0;
    if grass.change_frame.y != 0u {
        burn = burn_at(foot);
    }
    let cam_pos = select(view.world_position.xyz, grass.camera_pos.xyz, grass.camera_pos.w > 0.5);
    @if(PREPASS_PIPELINE && VIEW_PROJECTION_ORTHOGRAPHIC) let distance_sink = grass.camera_pos.w > 0.5;
    @if(!PREPASS_PIPELINE || !VIEW_PROJECTION_ORTHOGRAPHIC) let distance_sink = true;
    let world = deform(base_world, uv_b, grass.wind, grass.motion, globals.time, cam_pos, burn, distance_sink);
    @if(VERTEX_UVS_B) out.uv_b = uv_b;

    out.world_position = vec4<f32>(world, 1.0);
    out.position = position_world_to_clip(world);
    @if(VERTEX_UVS_A) out.uv = uv;

    var local_normal = ground_game;
    if grass.light.w > 0.5 {
        let max_h = max(grass.motion.w * scale_y, 6.0);
        let max_r = max(grass.light.z * scale_x, 4.0);
        local_normal = grass_canopy_normal(pos_game, foot_game, ground_game, max_h, max_r);
    }
    // Game-world normal (nx, ny, nz) -> Bevy world normal (nx, nz, -ny).
    let world_normal_base = vec3<f32>(local_normal.x, local_normal.z, -local_normal.y);

    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) out.unclipped_depth = out.position.z;
    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) out.position.z = min(out.position.z, 1.0);
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && VERTEX_NORMALS) out.world_normal = world_normal_base;
    @if(PREPASS_PIPELINE && NORMAL_PREPASS_OR_DEFERRED_PREPASS && !VERTEX_NORMALS) out.world_normal = view.world_from_view[2].xyz;
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) {
        // Distant non-sinking tufts have sub-pixel wind sway (<0.3 px at >2200u): skip the
        // second sin() wind evaluation and reuse `world` as `previous_world_position`.
        // Keep a 64u hysteresis margin below `fade_start` and bypass on wind/fade change frames.
        let skip_prev_deform = is_far_lod
            && burn <= 0.0
            && globals.frame_count != grass.change_frame.x
            && distance(cam_pos, base_world) < grass.motion.y - 64.0;
        if skip_prev_deform {
            out.previous_world_position = vec4(world, 1.0);
        } else {
            var prev_cam = grass.previous_camera_pos.xyz;
            if grass.previous_camera_pos.w <= 0.5 {
                // Fallback: recover previous camera from rigid previous_view_uniforms.
                let v = previous_view_uniforms.view_from_world;
                let rotation = transpose(mat3x3(v[0].xyz, v[1].xyz, v[2].xyz));
                prev_cam = -(rotation * v[3].xyz);
            }
            let changed = globals.frame_count == grass.change_frame.x;
            let wind = select(grass.wind, grass.previous_wind, changed);
            let motion = select(grass.motion, grass.previous_motion, changed);
            let previous_time_unwrapped = globals.time - globals.delta_time;
            let previous_time = select(previous_time_unwrapped, previous_time_unwrapped + 3600.0, previous_time_unwrapped < 0.0);
            let previous_world = deform(base_world, uv_b, wind, motion, previous_time, prev_cam, burn, distance_sink);
            out.previous_world_position = vec4(previous_world, 1.0);
        }
    }
    @if(!PREPASS_PIPELINE && VERTEX_NORMALS) {
        var wn = world_normal_base;
        // Canopy shading (Physical lighting): the tuft's normal leans with the wind's push.
        @if(!PREPASS_PIPELINE && NVF_CANOPY) {
            let bend = saturate(uv_b.x * grass.wind.w / 60.0) * 0.25;
            wn = normalize(wn + grass.wind.xyz * bend);
        }
        out.world_normal = wn;
    }

    @if(!PREPASS_PIPELINE && VERTEX_COLORS) {
        var vc = (color.rgb * shade) * mix(1.0, CHARRED, saturate(burn * 2.0));
        // Canopy shading: each plant's brightness and hue varied a little by its foot
        // [design, tuned by eye on #3828's branch].
        @if(!PREPASS_PIPELINE && NVF_CANOPY) {
            let h1 = fract(sin(dot(foot.xz, vec2<f32>(12.9898, 78.233))) * 43758.5453);
            let h2 = fract(sin(dot(foot.xz, vec2<f32>(39.3468, 11.135))) * 24634.6345);
            let luma_var = mix(0.86, 1.14, h1);
            let hue_var = mix(vec3<f32>(1.06, 1.01, 0.90), vec3<f32>(0.93, 1.02, 0.96), h2);
            vc *= hue_var * luma_var;
        }
        out.color = vec4<f32>(vc, 1.0);
    }
    @if(VERTEX_OUTPUT_INSTANCE_INDEX) out.instance_index = bevy_mesh_index;
    @if(VISIBILITY_RANGE_DITHER) {
        let world_from_local = mesh_functions::get_world_from_local(bevy_mesh_index);
        out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
            bevy_mesh_index, world_from_local[3]);
    }
    return out;
}

@if(!PREPASS_PIPELINE) @fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    @if(!PREPASS_PIPELINE && VISIBILITY_RANGE_DITHER) visibility_range_dither(in.position, in.visibility_range_dither);
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    let cutoff = max(pbr_input.material.alpha_cutoff, 0.01);
    let alpha = pbr_input.material.base_color.a;
    @if(!PREPASS_PIPELINE && GRASS_COVERAGE) let coverage = saturate(alpha / cutoff);
    @if(!PREPASS_PIPELINE && GRASS_COVERAGE) if coverage < 0.03 {
        discard;
    }
    @if(!PREPASS_PIPELINE && !GRASS_COVERAGE) let coverage = 1.0;
    // PREPASS_COVERAGE (nvf_assets `grass_edges`) and GRASS_DEPTH_EQUAL (1x MSAA / DLSS / FSR /
    // TAA with DepthPrepass + DepthCompare::Equal): the depth prepass already tested alpha < cutoff
    // and settled the exact front blade, so omitting `discard` re-enables hardware Early-Z in the
    // main pass with zero visual change.
    @if(!PREPASS_PIPELINE && !GRASS_COVERAGE && !PREPASS_COVERAGE && !GRASS_DEPTH_EQUAL) if alpha < cutoff {
        discard;
    }
    pbr_input.material.base_color.a = 1.0;
    // Preserve vanilla matte grass in Display mode; under Physical PBR use waxy cuticle PBR
    // scaled by live `foliage_specular_strength` + Kaplanyan Specular AA (Phase M2).
    @if(!NVF_PHYSICAL_PBR) {
        pbr_input.material.perceptual_roughness = 1.0;
        pbr_input.material.reflectance = vec3<f32>(0.0);
    }
    @if(NVF_PHYSICAL_PBR) {
        @if(NVF_SKYLIGHTING) let g_fol_spec = nvf_foliage_specular_strength();
        @if(!NVF_SKYLIGHTING) let g_fol_spec = 1.0;
        let g_fol_w = saturate(g_fol_spec);
        let g_fol_boost = max(g_fol_spec - 1.0, 0.0);
        let g_r0 = clamp(mix(0.92, pbr_input.material.perceptual_roughness, g_fol_w) - 0.14 * g_fol_boost, 0.34, 0.96);
        pbr_input.material.reflectance = vec3<f32>(clamp(mix(0.08, pbr_input.material.reflectance.x, g_fol_w) + 0.14 * g_fol_boost, 0.08, 0.62));
        let g_dndx = dpdx(pbr_input.N);
        let g_dndy = dpdy(pbr_input.N);
        let g_n_var = dot(g_dndx, g_dndx) + dot(g_dndy, g_dndy);
        let g_a = g_r0 * g_r0;
        let g_af = sqrt(clamp(g_a * g_a + clamp(0.25 * g_n_var, 0.0, 0.14), 0.002, 1.0));
        pbr_input.material.perceptual_roughness = clamp(sqrt(g_af), g_r0, 0.98);
    }
    // Canopy shading: the dense root darker (occlusion and colour), the tips open.
    @if(!PREPASS_PIPELINE && NVF_CANOPY) var canopy_tip = 0.5;
    @if(!PREPASS_PIPELINE && NVF_CANOPY) {
        @if(VERTEX_UVS_B) canopy_tip = saturate(max(in.uv_b.x, in.uv_b.y / max(grass.motion.w, 6.0)));
        let root_ao = mix(0.32, 1.0, pow(canopy_tip, 0.65));
        pbr_input.diffuse_occlusion *= vec3<f32>(root_ao);
        let root_grounding = mix(0.68, 1.0, smoothstep(0.0, 0.28, canopy_tip));
        pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb * root_grounding, pbr_input.material.base_color.a);
    }
    var out: FragmentOutput;
    // Grass weighs the ambient light and the sun differently from other surfaces
    // (grass.md §5): the two parts of the display-value lighting sum (nvforever lights.rs
    // DISPLAY_HELPERS) are scaled, each by its factor's display value, so that either part
    // alone is scaled by the factor as light. Under Physical lighting the sun keeps its whole
    // light and the canopy's root shading grounds the tuft instead [design, #3828's branch].
    @if(NVF_PHYSICAL_PBR) let grass_weights = vec2<f32>(1.0, 1.0);
    @if(!NVF_PHYSICAL_PBR) let grass_weights = pow(max(grass.light.xy, vec2(0.0)), vec2(1.0 / 2.2));
    var lit = nvf_apply_pbr_lighting(pbr_input, grass_weights).rgb;
    // Backlit desert scrub translucency fallback under Physical lighting when SSS is off
    // (when SSS is on, GrassSway::specialize enables NVF_FOLIAGE_SSS for full multi-light
    // foliage transmission inside nvf_apply_pbr_lighting). Its sun is shaded as the light
    // loop shades the surface's own: the cascade shadow C (read past the blade, toward the
    // light), the contact shadows S (the occlusion pass's, Bevy's), then V = K * min(C, T)
    // for the outdoor sun [design, #6075].
    @if(!PREPASS_PIPELINE && NVF_CANOPY && !NVF_FOLIAGE_SSS) if grass.change_frame.z != 0u {
        let view_z = dot(vec4<f32>(view.view_from_world[0].z, view.view_from_world[1].z, view.view_from_world[2].z, view.view_from_world[3].z), in.world_position);
        let albedo = pbr_input.material.base_color.rgb;
        let tip_weight = mix(0.35, 1.0, canopy_tip);
        let ndotv = max(abs(dot(pbr_input.N, pbr_input.V)), 0.0001);
        let rim_grazing = pow(1.0 - saturate(ndotv), 2.5);
        @if(NVF_AMBIENT_OCCLUSION && !NVF_BEND_SHADOWS) let sun_contact = nvf_physical_occlusion(in.position.xy, -view_z).z;
        for (var i = 0u; i < lights.n_directional_lights; i += 1u) {
            let light = lights.directional_lights[i];
            let L = light.direction_to_light;
            if L.y <= -0.05 {
                continue;
            }
            var sh = 1.0;
            if (light.flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
                let back_pos = in.world_position + vec4<f32>(L * 6.0, 0.0);
                let back_n = select(pbr_input.world_normal, -pbr_input.world_normal, dot(pbr_input.N, L) < 0.0);
                sh = fetch_directional_shadow(i, back_pos, back_n, view_z, in.position.xy);
                // The occlusion pass's sun contact on the first light of a world view
                // (replaced by full-res Bend SSS when active).
                @if(NVF_AMBIENT_OCCLUSION && !NVF_BEND_SHADOWS)
                if i == 0u && lights.ambient_color.a < 0.0 {
                    sh *= sun_contact;
                }
            }
            @if(CONTACT_SHADOWS && DEPTH_PREPASS)
            if contact_shadows_settings.linear_steps > 0u && sh > 0.0
                    && (light.flags & DIRECTIONAL_LIGHT_FLAGS_CONTACT_SHADOWS_ENABLED_BIT) != 0u {
                sh *= calculate_contact_shadow(in.world_position.xyz, in.position.xy, L, contact_shadows_settings.linear_steps);
            }
            @if(NVF_SUN_VISIBILITY)
            if (light.flags & DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
                sh = nvf_sun_visibility(in.world_position.xyz, L, sh, view_z);
            }
            @if(NVF_BEND_SHADOWS && !FIRST_PERSON_DEPTH)
            if (light.flags & DIRECTIONAL_LIGHT_FLAGS_NVF_OUTDOOR_SUN_BIT) != 0u {
                sh *= nvf_bend_shadow(in.position.xy);
            }
            if sh <= 0.001 {
                continue;
            }
            let back_wrap = saturate((-dot(pbr_input.N, L) + 0.42) / 1.42);
            let path_len = 0.42 / max(back_wrap, 0.30);
            // Phase M2: chlorophyll-adaptive Beer-Lambert transmission (dry amber scrub vs emerald-gold leaves).
            let green_w = saturate((albedo.g - albedo.r) * 4.0);
            let sigma_dry = vec3<f32>(0.18, 0.20, 1.15);
            let sigma_green = vec3<f32>(0.85, 0.12, 1.35);
            let beer = exp(-mix(sigma_dry, sigma_green, green_w) * path_len);
            let cos_a = dot(pbr_input.V, -L);
            let g = 0.58;
            let denom = max(1.0 + g * g - 2.0 * g * cos_a, 0.05);
            let hg = (1.0 - g * g) / (2.0 * denom * sqrt(denom));
            let phase = mix(0.65, min(hg, 3.2), 0.58);
            let transmission = albedo * (0.32 * back_wrap * phase * sh * tip_weight) * beer;
            let forward_rim = pow(saturate(cos_a * 0.5 + 0.5), 3.0);
            let sheen_tint = mix(vec3<f32>(1.15, 1.02, 0.78), vec3<f32>(0.95, 1.18, 0.72), green_w);
            let sheen = albedo * (rim_grazing * (0.12 + 0.32 * forward_rim) * sh * tip_weight) * sheen_tint;
            lit += (transmission + sheen) * light.color.rgb * (view.exposure / 3.14159265);
        }
    }
    // Embers while the patch burns, flickering, brighter at the foot [chosen].
    // Skip burn_map textureLoad completely when no grass fire is active anywhere in the world.
    if grass.change_frame.y != 0u {
        let burn = burn_at(in.world_position.xyz);
        if burn > 0.004 && burn < 0.5 {
            let p = in.world_position.xyz;
            let flicker = 0.65 + 0.35 * sin(globals.time * 9.0 + p.x * 0.11 + p.z * 0.07);
            var low = 1.0;
            @if(VERTEX_UVS_B) low = 1.0 - saturate(in.uv_b.y / 60.0) * 0.6;
            lit += vec3<f32>(1.0, 0.32, 0.06) * (0.9 * flicker * low);
        }
    }
    out.color = vec4(lit, 1.0);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    out.color.a = coverage;
    @if(!PREPASS_PIPELINE && NVF_SURFACE_BUFFER) {
        out.nvf_surface_0 = nvf_surface_0(pbr_input.N, pbr_input.material.perceptual_roughness, MARK_NONE);
        out.nvf_surface_1 = nvf_surface_1_with_flags(vec3<f32>(0.0), FLAG_VALID | FLAG_FOLIAGE);
        out.nvf_surface_2 = nvf_surface_2(pbr_input.material.base_color.rgb, 0.0);
    }
    return out;
}
