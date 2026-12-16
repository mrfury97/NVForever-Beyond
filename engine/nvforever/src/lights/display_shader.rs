//! Production PBR source preparation shared by LightsPlugin and CPU shader checks.

/// Bevy's attenuation: windowed inverse square [observed: bevy_pbr 0.20.1].
pub(crate) const BEVY_ATTENUATION: &str = "return getRangeFalloff(distanceSquare, inverseRangeSquared) * 1.0 / max(distanceSquare, 0.0001);";

/// The game's attenuation: 1 − (d / radius)², clamped [hypothesis: shape to calibrate
/// against in-game captures; the LIGH falloff exponent, 1 for most lights, is not used].
pub(crate) const GAME_ATTENUATION: &str = "return saturate(1.0 - distanceSquare * inverseRangeSquared);";

/// Physical windowed inverse-square attenuation (the Physical lighting row): Frostbite/Karis
/// $1/d^2$ falloff with finite bulb core radius $(0.30 R)$ and $(1 - (d/R)^4)_+^2$ edge
/// windowing, normalized so $d \approx 0.35 R$ matches room-scale luminaire calibration.
pub(crate) const PHYSICAL_ATTENUATION: &str = "let u = distanceSquare * inverseRangeSquared;\n    let w = saturate(1.0 - u * u);\n    return (w * w) * (0.22 / (u + 0.09));";

/// Desktop Filament perceptual roughness floor (the Physical lighting row) replacing mobile `0.089`.
const ROUGHNESS_FLOOR_EDIT: (&str, &str) = (
    "    let clampedPerceptualRoughness = clamp(perceptualRoughness, 0.089, 1.0);",
    "    let clampedPerceptualRoughness = clamp(perceptualRoughness, 0.045, 1.0);",
);

/// The Fresnel factor of direct lights' isotropic highlight in a world view stays at F0
/// in display-value lighting (`lights.rs`).
pub(crate) const FRESNEL_EDIT: (&str, &str) = (
    "    let F = fresnel(F0, LdotH);",
    "    // NVForever (nvforever lights.rs FRESNEL_EDIT): F = F0 in a world view.
    let F = select(fresnel(F0, LdotH), F0, view_bindings::lights.ambient_color.a < 0.0);",
);

/// Distance from the player's flashlight, game units, from which it lights at its full
/// brightness (about 5.7 m) [design, #5647]. Nearer, [`flashlight_near_factor`] takes it down.
pub const FLASHLIGHT_NEAR_FULL: f32 = 400.0;
/// What is left of the flashlight's brightness on a surface right at the light [design, #5647]:
/// a wall a step away is still lit.
pub const FLASHLIGHT_NEAR_FLOOR: f32 = 0.15;

/// The player's flashlight's near ramp (#5647), the factor on its display-value brightness at
/// `distance` game units from the light: [`FLASHLIGHT_NEAR_FLOOR`] at the light, rising by a
/// smoothstep to 1 at [`FLASHLIGHT_NEAR_FULL`] and 1 beyond. The game's falloff
/// ([`GAME_ATTENUATION`]) over the flashlight's 2800 units is flat near the light (99.5 % at
/// 200 units), so a face at dialogue range took the full brightness 2.0 head-on, on top of
/// the sun and ambient, and the display sum clipped skin channel by channel to flat orange
/// and white; its highlight, taken as linear light (`nvf_light_colour`, brightness^2.2), went
/// to white spots. CPU mirror of `nvf_flashlight_near` in [`SPECULAR_EDITS`] [design].
#[cfg_attr(not(test), allow(dead_code))]
pub fn flashlight_near_factor(distance: f32) -> f32 {
    let x = (distance.max(0.0) / FLASHLIGHT_NEAR_FULL).clamp(0.0, 1.0);
    FLASHLIGHT_NEAR_FLOOR + (1.0 - FLASHLIGHT_NEAR_FLOOR) * (x * x * (3.0 - 2.0 * x))
}

/// The game's falloff ([`GAME_ATTENUATION`]) at `distance` from a light of `range`; CPU mirror.
#[cfg_attr(not(test), allow(dead_code))]
pub fn game_attenuation(distance: f32, range: f32) -> f32 {
    (1.0 - (distance * distance) / (range * range).max(1e-6)).clamp(0.0, 1.0)
}

/// The display-value attenuation of a point or spot light on a world surface (not a
/// first-person shape): the game's falloff, times [`flashlight_near_factor`] for the player's
/// flashlight. CPU mirror of `nvf_point_display`'s attenuation.
#[cfg_attr(not(test), allow(dead_code))]
pub fn display_attenuation(distance: f32, range: f32, flashlight: bool) -> f32 {
    game_attenuation(distance, range) * if flashlight { flashlight_near_factor(distance) } else { 1.0 }
}

/// Bevy's point and directional lights convert display-space light colour uniforms into linear
/// light in world views. The player's flashlight (`flashlight.rs`, known by its mark) takes its
/// near ramp ([`flashlight_near_factor`]) on its display-value colour first, so its highlight
/// falls with it as brightness^2.2; first-person shapes keep their own share instead (#3121).
pub(crate) const SPECULAR_EDITS: [(&str, &str); 4] = [
    (
        "    render::mesh_view_types::{POINT_LIGHT_FLAGS_SPOT_LIGHT_Y_NEGATIVE, RectLight},",
        "    render::mesh_view_types::{POINT_LIGHT_FLAGS_SPOT_LIGHT_Y_NEGATIVE, POINT_LIGHT_FLAGS_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE_BIT, RectLight},",
    ),
    (
        "fn getDistanceAttenuation(",
        "// NVForever (nvforever lights.rs SPECULAR_EDITS): a light's colour uniform as linear light;
// in a world view it holds display values (scaled by pi and the light unit).
fn nvf_light_colour(c: vec3<f32>) -> vec3<f32> {
    if view_bindings::lights.ambient_color.a >= 0.0 {
        return c;
    }
    let k = view_bindings::view.exposure / PI;
    return pow(max(c * k, vec3(0.0)), vec3(2.2)) / k;
}

// NVForever (nvforever lights/display_shader.rs flashlight_near_factor, #5647): the player's
// flashlight (the one light with the lightmapped-diffuse flag cleared) at 0.15 of its
// brightness at the light, rising by a smoothstep to full at 400 units; 1 for every other
// light, and on first-person shapes, which take their own share (#3121).
fn nvf_flashlight_near(light_id: u32, distance_square: f32) -> f32 {
    @if(FIRST_PERSON_DEPTH)
    let nvf_fp = true;
    @if(!FIRST_PERSON_DEPTH)
    let nvf_fp = false;
    let flashlight = (view_bindings::clustered_lights.data[light_id].flags & POINT_LIGHT_FLAGS_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE_BIT) == 0u;
    if nvf_fp || !flashlight {
        return 1.0;
    }
    let x = saturate(sqrt(max(distance_square, 0.0)) / 400.0);
    return 0.15 + 0.85 * (x * x * (3.0 - 2.0 * x));
}

fn getDistanceAttenuation(",
    ),
    (
        "    return color_times_NdotL * (*light).color_inverse_square_range.rgb *
        rangeAttenuation * texture_sample;",
        "    return color_times_NdotL * nvf_light_colour((*light).color_inverse_square_range.rgb * nvf_flashlight_near(light_id, distance_square)) *
        rangeAttenuation * texture_sample;",
    ),
    ("color *= (*light).color.rgb * texture_sample;", "color *= nvf_light_colour((*light).color.rgb) * texture_sample;"),
];

/// Exact IEC 61966-2-1 HDR-preserving sRGB decode for physical PBR clustered light
/// uniforms (the Physical lighting row); directional lights receive pure linear RGB directly.
const PHYSICAL_SPECULAR_EDITS: [(&str, &str); 2] = [
    (
        "fn getDistanceAttenuation(",
        "// NVForever (nvforever lights.rs PHYSICAL_SPECULAR_EDITS): the sRGB decode, kept above 1.
// nvf_display_to_linear is the display-value sum's own (DISPLAY_HELPERS), put here by
// `lighting_patched`; pbr_functions' physical helpers read nvf_srgb_to_linear_hdr from here.
NVF_DISPLAY_TO_LINEAR
fn nvf_srgb_to_linear_hdr(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    let m = max(max(x.r, max(x.g, x.b)), 1.0);
    return nvf_display_to_linear(x / m) * m;
}

fn nvf_light_colour(c: vec3<f32>) -> vec3<f32> {
    if view_bindings::lights.ambient_color.a >= 0.0 {
        return c;
    }
    let k = view_bindings::view.exposure / PI;
    return nvf_srgb_to_linear_hdr(c * k) / k;
}

fn getDistanceAttenuation(",
    ),
    (
        "    return color_times_NdotL * (*light).color_inverse_square_range.rgb *
        rangeAttenuation * texture_sample;",
        "    return color_times_NdotL * (nvf_light_colour((*light).color_inverse_square_range.rgb) * 1.10) *
        rangeAttenuation * texture_sample;",
    ),
];

const OREN_NAYAR_FN: &str = "/// Single-scattering directional albedo factor G(mu) for OpenPBR EON (Portsmith JCGT 2025).
fn nvf_eon_G(mu: f32) -> f32 {
    let x = 1.0 - saturate(mu);
    return x * (0.0571085289 + x * (0.491881867 + x * (-0.332181442 + x * 0.0714429953)));
}

/// Directional dielectric specular albedo E_spec from a precomputed F_AB(r, mu) pair.
fn nvf_dielectric_E_from_fab(F0: vec3<f32>, fab: vec2<f32>) -> vec3<f32> {
    let Fss = F0 * fab.x + vec3(fab.y);
    let Ems = max(1.0 - (fab.x + fab.y), 0.0);
    let Favg = F0 + (vec3(1.0) - F0) * (1.0 / 21.0);
    let Fms = Fss * Favg / max(vec3(1.0) - Ems * Favg, vec3(1e-4)) * Ems;
    return min(Fss + Fms, vec3(0.999));
}

/// Directional dielectric specular albedo E_spec(mu) including GGX multiscatter.
fn nvf_dielectric_E(F0: vec3<f32>, perceptual_roughness: f32, mu: f32) -> vec3<f32> {
    return nvf_dielectric_E_from_fab(F0, F_AB(perceptual_roughness, max(mu, 0.0001)));
}

/// 3-point Gauss-Legendre on mu in [0, 1] for 2*mu*E_spec(mu).
fn nvf_eon_spec_avg(F0_dielectric: vec3<f32>, r: f32) -> vec3<f32> {
    return (5.0 / 18.0) * (2.0 * 0.11270167) * nvf_dielectric_E(F0_dielectric, r, 0.11270167)
        + (8.0 / 18.0) * (2.0 * 0.5) * nvf_dielectric_E(F0_dielectric, r, 0.5)
        + (5.0 / 18.0) * (2.0 * 0.88729833) * nvf_dielectric_E(F0_dielectric, r, 0.88729833);
}

/// View-invariant EON dielectric transmission scale `(1 - E_spec_o) / max(1 - E_spec_avg, 1e-4)`
/// computed once per fragment before the light loops, reusing the already-computed `F_ab` [design].
fn nvf_eon_precompute(F0_dielectric: vec3<f32>, perceptual_roughness: f32, F_ab: vec2<f32>) -> vec3<f32> {
    let r = saturate(perceptual_roughness);
    let E_spec_o = nvf_dielectric_E_from_fab(F0_dielectric, F_ab);
    let E_spec_avg = nvf_eon_spec_avg(F0_dielectric, r);
    return (vec3(1.0) - E_spec_o) / max(vec3(1.0) - E_spec_avg, vec3(1e-4));
}

/// OpenPBR / Blender 4.3+ Energy-Conserving Oren-Nayar (EON) diffuse BRDF
/// coupled with reciprocal multi-scatter dielectric Fresnel transmission.
fn nvf_diffuse_brdf_with_eon(
    diffuse_color: vec3<f32>,
    perceptual_roughness: f32,
    roughness: f32,
    F0_dielectric: vec3<f32>,
    NdotV_in: f32,
    NdotL_in: f32,
    NdotH: f32,
    LdotH: f32,
    eon_o_over_avg: vec3<f32>,
) -> vec3<f32> {
    let r = saturate(perceptual_roughness);
    let NdotV = max(NdotV_in, 0.0001);
    let NdotL = max(NdotL_in, 0.0001);

    // Fujii-improved qualitative Oren-Nayar single-scatter (trig-free via V.L = 2*(L.H)^2 - 1).
    let VdotL = clamp(2.0 * LdotH * LdotH - 1.0, -1.0, 1.0);
    let s = VdotL - NdotL * NdotV;
    let t = select(1.0, 1.0 / max(NdotL, NdotV), s > 0.0);
    let c1 = 0.28779341; // 1/2 - 2/(3*pi)
    let c2 = 0.07248821; // 2/3 - 28/(15*pi)
    let AF = 1.0 / (1.0 + c1 * r);
    let f_ss = diffuse_color * (AF * (1.0 + r * s * t) * (1.0 / PI));

    // Analytic multi-scattering interreflection bounce (Portsmith JCGT 2025 / OpenPBR).
    let E_i = AF * (1.0 + r * nvf_eon_G(NdotL));
    let E_o = AF * (1.0 + r * nvf_eon_G(NdotV));
    let E_avg = AF * (1.0 + r * c2);
    let rho = saturate(diffuse_color);
    let rho_ms = (rho * rho * E_avg) / max(vec3(1.0) - rho * (1.0 - E_avg), vec3(1e-5));
    let ms_factor = select(0.0, (1.0 - E_i) * (1.0 - E_o) / max(1.0 - E_avg, 1e-5), r > 1e-5);
    let f_eon = f_ss + rho_ms * (ms_factor * (1.0 / PI));

    // Opaque base lighting has the per-fragment factor. Skin, hair and
    // transmissive inputs use their own F0, roughness and view cosine.
    let E_spec_i = nvf_dielectric_E(F0_dielectric, r, NdotL);
    if eon_o_over_avg.x > 0.0 {
        return f_eon * ((vec3(1.0) - E_spec_i) * eon_o_over_avg);
    }
    let E_spec_o = nvf_dielectric_E(F0_dielectric, r, NdotV);
    let E_spec_avg = nvf_eon_spec_avg(F0_dielectric, r);
    let T_d = ((vec3(1.0) - E_spec_i) * (vec3(1.0) - E_spec_o)) / max(vec3(1.0) - E_spec_avg, vec3(1e-4));
    return f_eon * T_d;
}

fn nvf_diffuse_brdf(
    diffuse_color: vec3<f32>,
    perceptual_roughness: f32,
    roughness: f32,
    F0_dielectric: vec3<f32>,
    NdotV_in: f32,
    NdotL_in: f32,
    NdotH: f32,
    LdotH: f32,
) -> vec3<f32> {
    return nvf_diffuse_brdf_with_eon(
        diffuse_color, perceptual_roughness, roughness, F0_dielectric,
        NdotV_in, NdotL_in, NdotH, LdotH, vec3(0.0),
    );
}

fn Fd_OrenNayar(
    input: ptr<function, LightingInput>,
    derived_input: ptr<function, DerivedLightingInput>,
    diffuse_color: vec3<f32>,
) -> vec3<f32> {
    return nvf_diffuse_brdf_with_eon(
        diffuse_color,
        (*input).layers[LAYER_BASE].perceptual_roughness,
        (*input).layers[LAYER_BASE].roughness,
        (*input).F0_dielectric,
        (*input).layers[LAYER_BASE].NdotV,
        (*derived_input).NdotL,
        (*derived_input).NdotH,
        (*derived_input).LdotH,
        (*input).nvf_eon_o_over_avg,
    );
}

";

const ENV_BRDF_ANCHOR: &str = "fn EnvBRDFApprox(";
const BURLEY_CALL: &str = "        diffuse = diffuse_color * Fd_Burley(input, &derived_input);";
const OREN_NAYAR_CALL: &str = "        // NVForever (NVF_PHYSICAL_PBR): Energy-Conserving Oren-Nayar (EON) with reciprocal dielectric coupling.
        diffuse = Fd_OrenNayar(input, &derived_input, diffuse_color);";

/// `pbr_lighting.wesl` with `Fd_OrenNayar` (EON + reciprocal dielectric coupling) added after
/// `F_AB` and both `Fd_Burley` call sites (`point_light` and `directional_light`) swapped to it.
pub(crate) fn oren_nayar_patched(source: &str) -> Option<String> {
    if source.matches(ENV_BRDF_ANCHOR).count() != 1 || source.matches(BURLEY_CALL).count() != 2 {
        return None;
    }
    let at = source.find(ENV_BRDF_ANCHOR)?;
    let mut out = String::with_capacity(source.len() + OREN_NAYAR_FN.len() + 256);
    out.push_str(&source[..at]);
    out.push_str(OREN_NAYAR_FN);
    out.push_str(&source[at..]);
    Some(out.replace(BURLEY_CALL, OREN_NAYAR_CALL))
}

/// The display-value sum's `nvf_display_to_linear` ([`DISPLAY_HELPERS`]), one copy of the
/// sRGB decode for both looks: Physical lighting's light colours and ambient read it from
/// `pbr_lighting` (prepass shaders included, so without its `PREPASS_FRAGMENT` gate).
fn display_to_linear_fn() -> Option<String> {
    let start = DISPLAY_HELPERS.find("fn nvf_display_to_linear(")?;
    let end = start + DISPLAY_HELPERS[start..].find("\n}\n")? + 3;
    Some(DISPLAY_HELPERS[start..end].to_string())
}

/// Patches `bevy_pbr/render/pbr_lighting.wesl` for either physical PBR (`physical = true`)
/// or display-value lighting (`physical = false`). Shared by `lights::tests` and
/// `nvf-shader-tests`.
#[allow(dead_code)]
pub(crate) fn lighting_patched(source: &str, physical: bool) -> Option<String> {
    let source = unix_lines(source);
    if !source.contains(BEVY_ATTENUATION) {
        return None;
    }
    let attenuation = if physical { PHYSICAL_ATTENUATION } else { GAME_ATTENUATION };
    let mut patched = source.replace(BEVY_ATTENUATION, attenuation);
    let edits: &[(&str, &str)] = if physical { &PHYSICAL_SPECULAR_EDITS } else { &SPECULAR_EDITS };
    if !edits.iter().all(|(from, _)| patched.matches(from).count() == 1) {
        return None;
    }
    for (from, to) in edits {
        patched = patched.replace(from, to);
    }
    if physical {
        patched = patched.replace("NVF_DISPLAY_TO_LINEAR\n", &display_to_linear_fn()?);
        if patched.matches(ROUGHNESS_FLOOR_EDIT.0).count() != 1 {
            return None;
        }
        patched = patched.replace(ROUGHNESS_FLOOR_EDIT.0, ROUGHNESS_FLOOR_EDIT.1);
        oren_nayar_patched(&patched)
    } else {
        if patched.matches(FRESNEL_EDIT.0).count() != 1 {
            return None;
        }
        Some(patched.replace(FRESNEL_EDIT.0, FRESNEL_EDIT.1))
    }
}

/// Diffuse and specular scales applied to the player's flashlight (`flashlight.rs`), spot
/// or point, with shadows or without, on first-person shapes (`FIRST_PERSON_DEPTH`: arms,
/// held weapon, Pip-Boy) [design, #3121, #3280]. The shader knows the flashlight by Bevy's
/// lightmapped-diffuse flag, which only the flashlight clears (`flashlight::made`; NVForever
/// draws no lightmaps). World geometry, third-person body/weapon (`BODY_LAYER`), and the
/// world's lights (`LIGH`) keep 1.0.
pub const FIRST_PERSON_FLASHLIGHT_DIFFUSE: f32 = 0.15;
pub const FIRST_PERSON_FLASHLIGHT_SPECULAR: f32 = 0.10;

/// CPU mirror of the diffuse scale `nvf_first_person_diffuse` gives a point or spot light.
#[cfg_attr(not(test), allow(dead_code))]
pub const fn flashlight_display_scale(first_person: bool, flashlight: bool) -> f32 {
    if first_person && flashlight { FIRST_PERSON_FLASHLIGHT_DIFFUSE } else { 1.0 }
}

/// CPU mirror of the specular scale `nvf_apply_pbr_lighting` gives a point or spot light.
#[cfg_attr(not(test), allow(dead_code))]
pub const fn flashlight_specular_scale(first_person: bool, flashlight: bool) -> f32 {
    if first_person && flashlight { FIRST_PERSON_FLASHLIGHT_SPECULAR } else { 1.0 }
}

/// The display-value lighting sum (docs/spec-notes/world.md §8 "Light on surfaces in
/// display values") [hypothesis, fitted to the original's frames]: the game adds its
/// lights as display values (colour bytes / 255) — ambient + Σ sun and lights × fade ×
/// attenuation × N·L — and multiplies the texture by the sum, where Bevy adds linear
/// light. In a world view (marked by a negative ambient alpha, `lights::display_ambient`) the
/// patched `apply_pbr_lighting` leaves Bevy's diffuse terms out (diffuse colour 0 for the
/// lights and the ambient light, so only their specular parts stay), forms the sum from
/// the same lights' colours, which hold display values there (`lights::display_color`), and
/// adds, as light, the linear colour of the diffuse colour's display value × the sum, held
/// to 1: both ways by the sRGB curve, the one the texture was read through and the frame is
/// shown through, so the shown value is that product. (Until 2026-11-25 it added diffuse
/// colour × sum^2.2. A 2.2 power and the sRGB curve part ways in the dark: a floor of display
/// value 0.4 under an interior's ambient of 40 / 255 was shown as 8 / 255 where the product is
/// 16 / 255, world.md §8 "Dark values of the sum".) Views without the mark
/// (the minigame views) keep Bevy's sum. `nvf_apply_pbr_lighting` takes weights for the
/// ambient and the direct part of the sum (grass.wesl); `apply_pbr_lighting` is it with
/// weights 1. Each helper carries the condition Bevy puts on `apply_pbr_lighting`
/// (`@if(!PREPASS_FRAGMENT)`), whose line the first edit takes in.
const DISPLAY_HELPERS: &str = "// NVForever (nvforever lights.rs DISPLAY_HELPERS): the game's lighting sum in display values.
@if(!PREPASS_FRAGMENT)
fn nvf_display_lighting() -> bool {
    return view_bindings::lights.ambient_color.a < 0.0;
}

// The sRGB transfer, both ways (the texture's and the frame's own curve, IEC 61966-2-1):
// the display value of a linear colour, and back.
@if(!PREPASS_FRAGMENT)
fn nvf_linear_to_display(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308));
}

@if(!PREPASS_FRAGMENT)
fn nvf_display_to_linear(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(pow((x + 0.055) / 1.055, vec3(2.4)), x / 12.92, x <= vec3(0.04045));
}

// Whether a clustered light is the player's flashlight: the one light with Bevy's
// lightmapped-diffuse flag cleared (nvforever flashlight.rs `made`; no lightmaps are drawn).
@if(!PREPASS_FRAGMENT)
fn nvf_is_flashlight(light_id: u32) -> bool {
    return (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_AFFECTS_LIGHTMAPPED_MESH_DIFFUSE_BIT) == 0u;
}

// First-person shapes (`FIRST_PERSON_DEPTH`: arms, weapon, Pip-Boy) sit inside the
// flashlight's inner core when aimed in; the flashlight, spot or point, with shadows or
// without, is scaled down there so bright weapons and hands do not wash out to white
// (#3121, #3280). The diffuse scale for a light; 1 elsewhere.
@if(!PREPASS_FRAGMENT)
fn nvf_first_person_diffuse(light_id: u32) -> f32 {
    @if(!FIRST_PERSON_DEPTH)
    let nvf_fp_scale = 1.0;
    @if(FIRST_PERSON_DEPTH)
    let nvf_fp_scale = select(1.0, 0.15, nvf_is_flashlight(light_id));
    return nvf_fp_scale;
}

// The player's flashlight's near ramp on the display sum's diffuse (#5647), the same as
// `lighting::nvf_flashlight_near` on its highlight (nvforever lights/display_shader.rs
// `flashlight_near_factor`): 0.15 of its brightness at the light, rising by a smoothstep to
// full at 400 units; 1 for every other light, and on first-person shapes, which take
// their own share (`nvf_first_person_diffuse`). Kept here so the sum does not depend on
// the lighting module's patch.
@if(!PREPASS_FRAGMENT)
fn nvf_flashlight_near_diffuse(light_id: u32, distance_square: f32) -> f32 {
    @if(FIRST_PERSON_DEPTH)
    let nvf_fp = true;
    @if(!FIRST_PERSON_DEPTH)
    let nvf_fp = false;
    if nvf_fp || !nvf_is_flashlight(light_id) {
        return 1.0;
    }
    let x = saturate(sqrt(max(distance_square, 0.0)) / 400.0);
    return 0.15 + 0.85 * (x * x * (3.0 - 2.0 * x));
}

// A clustered point or spot light's diffuse light on a surface at P facing N, as display
// values: colour × fade × attenuation × N.L (the uniform holds colour × fade × pi × light
// unit, nvforever lights.rs `lumens`), the flashlight's taken down near the light
// (`nvf_flashlight_near_diffuse`, #5647) and scaled on first-person shapes
// (`nvf_first_person_diffuse`).
@if(!PREPASS_FRAGMENT)
fn nvf_point_display(light_id: u32, P: vec3<f32>, N: vec3<f32>) -> vec3<f32> {
    let light = &view_bindings::clustered_lights.data[light_id];
    let to_light = (*light).position_radius.xyz - P;
    let d2 = dot(to_light, to_light);
    let attenuation = lighting::getDistanceAttenuation(d2, (*light).color_inverse_square_range.w) * nvf_flashlight_near_diffuse(light_id, d2);
    let n_dot_l = saturate(dot(N, to_light * inverseSqrt(max(d2, 0.0001))));
    return (*light).color_inverse_square_range.rgb * (attenuation * n_dot_l * nvf_first_person_diffuse(light_id) * view_bindings::view.exposure / 3.14159265);
}

// The same for a spot light, with Bevy's cone falloff (bevy_pbr::lighting::spot_light).
@if(!PREPASS_FRAGMENT)
fn nvf_spot_display(light_id: u32, P: vec3<f32>, N: vec3<f32>) -> vec3<f32> {
    let light = &view_bindings::clustered_lights.data[light_id];
    var spot_dir = vec3<f32>((*light).light_custom_data.x, 0.0, (*light).light_custom_data.y);
    spot_dir.y = sqrt(max(0.0, 1.0 - spot_dir.x * spot_dir.x - spot_dir.z * spot_dir.z));
    if ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SPOT_LIGHT_Y_NEGATIVE) != 0u {
        spot_dir.y = -spot_dir.y;
    }
    let cd = dot(-spot_dir, normalize((*light).position_radius.xyz - P));
    let cone = saturate(cd * (*light).light_custom_data.z + (*light).light_custom_data.w);
    return nvf_point_display(light_id, P, N) * (cone * cone);
}

// What is left of Bevy's ambient light in a world view, its highlight, takes the ambient
// colour as linear light: the factor from the display value to it (a^2.2 / a).
@if(!PREPASS_FRAGMENT)
fn nvf_ambient_ratio() -> vec3<f32> {
    return pow(max(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure, vec3(1e-6)), vec3(1.2));
}

// A directional light's diffuse light on a surface facing N, as display values.
@if(!PREPASS_FRAGMENT)
fn nvf_directional_display(i: u32, N: vec3<f32>) -> vec3<f32> {
    let light = &view_bindings::lights.directional_lights[i];
    return (*light).color.rgb * (saturate(dot(N, (*light).direction_to_light.xyz)) * view_bindings::view.exposure / 3.14159265);
}

@if(!PREPASS_FRAGMENT)
fn apply_pbr_lighting(
    in: pbr_types::PbrInput,
) -> vec4<f32> {
    return nvf_apply_pbr_lighting(in, vec2(1.0));
}

@if(!PREPASS_FRAGMENT)
fn nvf_apply_pbr_lighting(
    in: pbr_types::PbrInput,
    nvf_weights: vec2<f32>,
) -> vec4<f32> {";

/// Replacements in `apply_pbr_lighting` [observed: bevy_pbr 0.20.1 `pbr_functions.wesl`],
/// in order; the light loops' line occurs three times (point, spot, directional). A point
/// or spot light's `shadow` may be under 0 (a held lamp's weight past 1, bevy_pbr
/// shadows.wesl `nvf_weigh_shadow`): the display sum takes it as it is, Bevy's own sum
/// (the highlights, in a world view) `max(shadow, 0.0)`.
const DISPLAY_EDITS: [(&str, &str); 7] = [
    ("@if(!PREPASS_FRAGMENT)\nfn apply_pbr_lighting(\n    in: pbr_types::PbrInput,\n) -> vec4<f32> {", DISPLAY_HELPERS),
    (
        "    lighting_input.diffuse_color = diffuse_color;",
        "    let nvf_display = nvf_display_lighting();
    var nvf_direct = vec3(0.0);
    lighting_input.diffuse_color = select(diffuse_color, vec3(0.0), nvf_display);",
    ),
    (
        "        direct_light += light_contrib * shadow;",
        "        @if(!FIRST_PERSON_DEPTH)
        direct_light += light_contrib * max(shadow, 0.0);
        @if(FIRST_PERSON_DEPTH)
        direct_light += light_contrib * (max(shadow, 0.0) * select(1.0, 0.10, nvf_is_flashlight(light_id)));
        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow; }",
    ),
    (
        "        direct_light += light_contrib * shadow;",
        "        @if(!FIRST_PERSON_DEPTH)
        direct_light += light_contrib * max(shadow, 0.0);
        @if(FIRST_PERSON_DEPTH)
        direct_light += light_contrib * (max(shadow, 0.0) * select(1.0, 0.10, nvf_is_flashlight(light_id)));
        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow; }",
    ),
    (
        "        direct_light += light_contrib * shadow;",
        "        direct_light += light_contrib * shadow;
        if nvf_display { nvf_direct += nvf_directional_display(i, in.N) * shadow; }",
    ),
    (
        "        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, diffuse_color, F0, perceptual_roughness, diffuse_occlusion);",
        "        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, select(diffuse_color, vec3(0.0), nvf_display), F0, perceptual_roughness, diffuse_occlusion) * select(vec3(1.0), nvf_ambient_ratio(), nvf_display);",
    ),
    (
        "    // Total light\n",
        "    if nvf_display {
        let nvf_ambient = view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure * diffuse_occlusion;
        let nvf_sum = max(nvf_weights.x * nvf_ambient + nvf_weights.y * nvf_direct, vec3(0.0));
        // Held to 1 per channel, as the original's lit colour is (lights.rs GAME_CLIP).
        direct_light += nvf_display_to_linear(min(nvf_linear_to_display(diffuse_color) * nvf_sum, vec3(1.0))) / view_bindings::view.exposure;
    }

    // Total light\n",
    ),
];

const PHYSICAL_HELPERS: &str = "// NVForever (nvforever lights.rs PHYSICAL_HELPERS): linear EON + Cook-Torrance PBR.
@if(!PREPASS_FRAGMENT)
fn nvf_display_lighting() -> bool {
    return view_bindings::lights.ambient_color.a < 0.0;
}

// What is left of Bevy's ambient light in a fallback view without an environment cubemap,
// taking the ambient colour as exact IEC sRGB linear light.
@if(!PREPASS_FRAGMENT)
fn nvf_ambient_ratio() -> vec3<f32> {
    let scaled = max(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure, vec3(1e-6));
    return lighting::nvf_srgb_to_linear_hdr(scaled) / scaled;
}

// Lagarde & de Rousiers (2014) Frostbite roughness-dependent specular AO.
@if(!PREPASS_FRAGMENT)
fn nvf_specular_ao(NdotV: f32, ao: f32, roughness: f32) -> f32 {
    return saturate(pow(max(NdotV + ao, 1e-4), exp2(-16.0 * roughness - 1.0)) - 1.0 + ao);
}

NVF_FIRST_PERSON_HELPERS
@if(!PREPASS_FRAGMENT)
fn apply_pbr_lighting(
    in: pbr_types::PbrInput,
) -> vec4<f32> {
    return nvf_apply_pbr_lighting(in, vec2(1.0));
}

@if(!PREPASS_FRAGMENT)
fn nvf_apply_pbr_lighting(
    in: pbr_types::PbrInput,
    nvf_weights: vec2<f32>,
) -> vec4<f32> {";

/// Replacements in `apply_pbr_lighting` for Physical lighting: keeps Bevy's linear direct
/// diffuse and specular loops active, routes world indirect lighting through procedural sky
/// `ENVIRONMENT_MAP` IBL (without double-counting flat `ambient::ambient_light`), and keeps a
/// fallback linear ambient path when `ENVIRONMENT_MAP` is absent.
const PHYSICAL_EDITS: [(&str, &str); 8] = [
    ("@if(!PREPASS_FRAGMENT)\nfn apply_pbr_lighting(\n    in: pbr_types::PbrInput,\n) -> vec4<f32> {", PHYSICAL_HELPERS),
    (
        "    lighting_input.diffuse_color = diffuse_color;",
        "    let nvf_display = nvf_display_lighting();
    lighting_input.diffuse_color = diffuse_color;",
    ),
    (
        "    lighting_input.F_ab = F_ab;",
        "    lighting_input.F_ab = F_ab;
    lighting_input.nvf_eon_o_over_avg = lighting::nvf_eon_precompute(lighting_input.F0_dielectric, perceptual_roughness, F_ab);",
    ),
    (
        "        direct_light += light_contrib * shadow;",
        "        @if(!FIRST_PERSON_DEPTH)
        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_point
        @if(FIRST_PERSON_DEPTH)
        var nvf_fp_contrib = light_contrib;
        @if(FIRST_PERSON_DEPTH)
        if nvf_is_flashlight(light_id) {
            nvf_fp_contrib = nvf_first_person_physical(light_id, light_contrib, lighting::point_light(light_id, &lighting_input, false, true));
        }
        @if(FIRST_PERSON_DEPTH)
        direct_light += nvf_fp_contrib * max(shadow, 0.0); // nvf_physical_point",
    ),
    (
        "        direct_light += light_contrib * shadow;",
        "        @if(!FIRST_PERSON_DEPTH)
        direct_light += light_contrib * max(shadow, 0.0); // nvf_physical_spot
        @if(FIRST_PERSON_DEPTH)
        var nvf_fp_contrib = light_contrib;
        @if(FIRST_PERSON_DEPTH)
        if nvf_is_flashlight(light_id) {
            nvf_fp_contrib = nvf_first_person_physical(light_id, light_contrib, lighting::spot_light(light_id, &lighting_input, false));
        }
        @if(FIRST_PERSON_DEPTH)
        direct_light += nvf_fp_contrib * max(shadow, 0.0); // nvf_physical_spot",
    ),
    (
        "    indirect_light += environment_light.diffuse * diffuse_occlusion;
    if (!use_ssr) {
        indirect_light += environment_light.specular * specular_occlusion;
    }",
        "    let nvf_ibl_diff_ao = diffuse_occlusion; // nvf_physical_ibl_diff_ao
    let nvf_ibl_spec_ao = specular_occlusion; // nvf_physical_ibl_spec_ao
    indirect_light += environment_light.diffuse * nvf_ibl_diff_ao;
    if (!use_ssr) {
        indirect_light += environment_light.specular * nvf_ibl_spec_ao;
    }",
    ),
    (
        "    if (enable_ambient) {
        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, diffuse_color, F0, perceptual_roughness, diffuse_occlusion);
    }",
        "@if(ENVIRONMENT_MAP)
    if (enable_ambient && !nvf_display) {
        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, diffuse_color, F0, perceptual_roughness, diffuse_occlusion);
    }
@if(!ENVIRONMENT_MAP)
    if (enable_ambient) {
        indirect_light += ambient::ambient_light(in.world_position, in.N, in.V, NdotV, select(diffuse_color, vec3(0.0), nvf_display), F0, perceptual_roughness, diffuse_occlusion) * select(vec3(1.0), nvf_ambient_ratio(), nvf_display);
    }",
    ),
    (
        "    // Total light\n",
        "    if nvf_display {
        let nvf_w = pow(max(nvf_weights, vec2(0.0)), vec2(2.2));
        direct_light *= nvf_w.y;
        @if(ENVIRONMENT_MAP) {
            indirect_light *= nvf_w.x;
            if (view_bindings::light_probes.view_cubemap_index < 0) {
                let nvf_env_fallback_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion;
                indirect_light += diffuse_color * nvf_env_fallback_lin * nvf_w.x / max(view_bindings::view.exposure, 1e-6);
            }
        }
        @if(!ENVIRONMENT_MAP) {
            let nvf_ambient_lin = lighting::nvf_srgb_to_linear_hdr(view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure) * diffuse_occlusion; // nvf_physical_fallback_ambient
            indirect_light = indirect_light * nvf_w.x + diffuse_color * nvf_ambient_lin * nvf_w.x / max(view_bindings::view.exposure, 1e-6);
        }
    }

    // Total light\n",
    ),
];

fn apply_sequential(source: &str, edits: &[(&str, &str)], extra_cap: usize) -> Option<String> {
    let mut out = String::with_capacity(source.len() + extra_cap);
    let mut rest = source;
    for &(from, to) in edits {
        let at = rest.find(from)?;
        out.push_str(&rest[..at]);
        out.push_str(to);
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    Some(out)
}

/// `source` with [`DISPLAY_EDITS`] made, each to the first occurrence after the last
/// edit; `None` when one is missing (Bevy changed).
pub(crate) fn display_patched(source: &str) -> Option<String> {
    apply_sequential(source, &DISPLAY_EDITS, 4096)
}

/// `source` with [`PHYSICAL_EDITS`] made, each to the first occurrence after the last edit,
/// and the display sum's first-person flashlight helpers ([`first_person_helpers`]) put in
/// for `PHYSICAL_HELPERS`' mark; `None` when one is missing (Bevy changed).
pub(crate) fn physical_patched(source: &str) -> Option<String> {
    let patched = apply_sequential(source, &PHYSICAL_EDITS, 4096)?;
    if patched.matches(FIRST_PERSON_MARK).count() != 1 {
        return None;
    }
    Some(patched.replace(FIRST_PERSON_MARK, &first_person_helpers()?))
}

/// Where [`first_person_helpers`] go in `PHYSICAL_HELPERS`.
const FIRST_PERSON_MARK: &str = "NVF_FIRST_PERSON_HELPERS\n";

/// The display sum's `nvf_is_flashlight` and `nvf_first_person_diffuse` ([`DISPLAY_HELPERS`],
/// with their comments and `PREPASS_FRAGMENT` gates): one copy of the flashlight's mark and
/// its first-person diffuse scale for both looks; then Physical lighting's
/// `nvf_first_person_physical`, its specular scale [`FIRST_PERSON_FLASHLIGHT_SPECULAR`]
/// (#5133).
fn first_person_helpers() -> Option<String> {
    let start = DISPLAY_HELPERS.find("// Whether a clustered light is the player's flashlight")?;
    let func = start + DISPLAY_HELPERS[start..].find("fn nvf_first_person_diffuse(")?;
    let end = func + DISPLAY_HELPERS[func..].find("\n}\n")? + 3;
    Some(format!(
        "{}
// The player's flashlight on first-person shapes takes the display sum's share (#3121,
// #3280, #5133): Bevy's light_contrib holds a light's diffuse and specular light together
// here, so the flashlight's specular part is evaluated again alone (`specular`, diffuse
// off) and the diffuse part takes nvf_first_person_diffuse, the specular part {specular:.2},
// as DISPLAY_EDITS give them. 1 for every other light and shape.
@if(!PREPASS_FRAGMENT)
fn nvf_first_person_physical(light_id: u32, light_contrib: vec3<f32>, specular: vec3<f32>) -> vec3<f32> {{
    @if(!FIRST_PERSON_DEPTH)
    let nvf_fp_specular = 1.0;
    @if(FIRST_PERSON_DEPTH)
    let nvf_fp_specular = select(1.0, {specular:.2}, nvf_is_flashlight(light_id));
    return max(light_contrib - specular, vec3(0.0)) * nvf_first_person_diffuse(light_id) + specular * nvf_fp_specular;
}}

",
        &DISPLAY_HELPERS[start..end],
        specular = FIRST_PERSON_FLASHLIGHT_SPECULAR,
    ))
}

/// Bevy's shader text with Windows line ends made `\n`: the patches' anchors are written
/// with `\n`. A checkout with git's `core.autocrlf` gave the bevy_pbr vendored until #939
/// `\r\n` (issue #946: no patch matched, so grass lost `nvf_apply_pbr_lighting`); Bevy
/// now comes from crates.io as published, and this stays as a guard for any patched copy.
pub fn unix_lines(source: &str) -> String {
    source.replace("\r\n", "\n")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The flashlight's reach, brightness and colour (`flashlight.rs` `RANGE`, `BRIGHTNESS`,
    /// `COLOUR_RGB`, which its tests hold to these; this file is also compiled alone, by
    /// nvf-shader-tests, so it names no other module).
    pub(crate) const RANGE: f32 = 2800.0;
    pub(crate) const BRIGHTNESS: f32 = 2.0;
    pub(crate) const COLOUR_RGB: [u8; 3] = [255, 242, 219];

    #[test]
    fn the_near_ramp_runs_from_its_floor_to_full() {
        assert_eq!(flashlight_near_factor(0.0), FLASHLIGHT_NEAR_FLOOR);
        assert_eq!(flashlight_near_factor(-5.0), FLASHLIGHT_NEAR_FLOOR, "a distance under 0 is the light's own");
        assert_eq!(flashlight_near_factor(FLASHLIGHT_NEAR_FULL), 1.0);
        for d in [FLASHLIGHT_NEAR_FULL + 1.0, 700.0, 1400.0, RANGE, 1.0e6] {
            assert_eq!(flashlight_near_factor(d), 1.0, "{d}: full past the ramp");
        }
        // Rising, and smooth at both ends (a smoothstep: flat where it meets the floor and 1).
        let mut last = flashlight_near_factor(0.0);
        for i in 1..=400 {
            let n = flashlight_near_factor(i as f32);
            assert!(n >= last && n <= 1.0, "{i}: {n} after {last}");
            assert!(n - last < 0.005, "{i}: no step ({last} to {n})");
            last = n;
        }
        assert!(flashlight_near_factor(1.0) - FLASHLIGHT_NEAR_FLOOR < 1e-4);
        assert!(1.0 - flashlight_near_factor(FLASHLIGHT_NEAR_FULL - 1.0) < 1e-4);
    }

    #[test]
    fn the_game_falloff_is_the_shaders_and_flat_near_the_light() {
        assert_eq!(GAME_ATTENUATION, "return saturate(1.0 - distanceSquare * inverseRangeSquared);");
        assert_eq!(game_attenuation(0.0, RANGE), 1.0);
        assert_eq!(game_attenuation(RANGE, RANGE), 0.0);
        assert_eq!(game_attenuation(2.0 * RANGE, RANGE), 0.0);
        assert!((game_attenuation(RANGE * 0.5, RANGE) - 0.75).abs() < 1e-6);
        // The cause of #5647: over the flashlight's reach a face at dialogue range gets
        // all but the whole of its brightness.
        assert!(game_attenuation(150.0, RANGE) > 0.997);
    }

    #[test]
    fn other_lights_keep_the_game_falloff() {
        for range in [200.0, 512.0, RANGE] {
            for d in [0.0, 50.0, 150.0, 300.0, 600.0, 1500.0] {
                assert_eq!(display_attenuation(d, range, false), game_attenuation(d, range), "{range} {d}");
            }
        }
    }

    #[test]
    fn the_flashlight_is_as_bright_as_before_from_five_metres_out() {
        // The issue's normal range, 5 to 20 m ahead (350 to 1400 units), and on to its reach.
        for d in [350.0f32, 400.0, 500.0, 700.0, 1000.0, 1400.0, 2000.0, 2700.0] {
            let before = game_attenuation(d, RANGE);
            let after = display_attenuation(d, RANGE, true);
            assert!(after <= before && after >= 0.95 * before, "{d}: {after} against {before}");
            if d >= FLASHLIGHT_NEAR_FULL {
                assert_eq!(after, before, "{d}: unchanged past the ramp");
            }
        }
    }

    /// The display value a surface of display albedo `albedo` (red, green, blue) shows under
    /// `ambient` (sun and sky, display values) and the flashlight `distance` units away,
    /// head-on, in the beam's lit core: the shader's sum, held to 1 per channel.
    fn lit(albedo: [f32; 3], ambient: f32, distance: f32) -> [f32; 3] {
        let colour = COLOUR_RGB.map(|c| f32::from(c) / 255.0);
        let flash = BRIGHTNESS * display_attenuation(distance, RANGE, true);
        [0, 1, 2].map(|c| (albedo[c] * (ambient + flash * colour[c])).min(1.0))
    }

    #[test]
    fn a_face_at_dialogue_range_keeps_its_skin_tone_at_night() {
        // Skin in display values, red over green over blue [hypothesis: a light face texture],
        // a night's ambient, a face 100 to 150 units from the light (talking range: the
        // 0.9.1 report activated Joe Cobb at 148).
        let skin = [0.72, 0.52, 0.42];
        for d in [100.0, 125.0, 150.0] {
            let old = [0, 1, 2].map(|c| (skin[c] * (0.25 + BRIGHTNESS * game_attenuation(d, RANGE))).min(1.0));
            assert_eq!(old[0], 1.0, "{d}: before, red clipped (the report)");
            let now = lit(skin, 0.25, d);
            assert!(now.iter().all(|&v| v < 1.0), "{d}: no channel clipped: {now:?}");
            assert!(now[0] > now[1] && now[1] > now[2], "{d}: skin keeps its order: {now:?}");
            assert!(now[0] > skin[0] * 0.25, "{d}: still lit by it");
        }
        // Farther out the ramp eases off toward the light's full strength, where a light face
        // clips as it did before (as a bright wall 5 to 20 m ahead does): dimmer than before
        // on the way.
        for d in [200.0, 300.0] {
            let old = [0, 1, 2].map(|c| (skin[c] * (0.25 + BRIGHTNESS * game_attenuation(d, RANGE))).min(1.0));
            let now = lit(skin, 0.25, d);
            assert!(now[1] < old[1] && now[2] < old[2], "{d}: {now:?} against {old:?}");
        }
    }

    #[test]
    fn the_highlight_falls_with_the_brightness() {
        // The highlight takes the light's display colour as linear light (nvf_light_colour,
        // a 2.2 power): at talking range it is a small part of what it was.
        let before = (BRIGHTNESS * game_attenuation(150.0, RANGE)).powf(2.2);
        let after = (BRIGHTNESS * flashlight_near_factor(150.0)).powf(2.2) * game_attenuation(150.0, RANGE);
        assert!(after < 0.25 * before, "{after} against {before}");
    }

    #[test]
    fn the_shader_carries_the_ramps_constants() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bevy_pbr/src/render/pbr_lighting.wesl");
        let source = unix_lines(&std::fs::read_to_string(path).expect("vendored pbr_lighting.wesl"));
        let display = lighting_patched(&source, false).expect("display lighting patches");
        let ramp = format!(
            "    let x = saturate(sqrt(max(distance_square, 0.0)) / {:.1});\n    return {:.2} + {:.2} * (x * x * (3.0 - 2.0 * x));",
            FLASHLIGHT_NEAR_FULL,
            FLASHLIGHT_NEAR_FLOOR,
            1.0 - FLASHLIGHT_NEAR_FLOOR,
        );
        assert_eq!(display.matches(&ramp).count(), 1, "{ramp}");
        assert_eq!(display.matches("fn nvf_flashlight_near(").count(), 1);
        assert_eq!(display.matches("nvf_flashlight_near(light_id, distance_square)").count(), 1, "point_light's highlight, which spot_light goes through");
        // Physical lighting is left as it was.
        let physical = lighting_patched(&source, true).expect("physical lighting patches");
        assert!(!physical.contains("nvf_flashlight_near"));
        // The display sum's diffuse takes it too.
        let functions = unix_lines(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bevy_pbr/src/render/pbr_functions.wesl")).expect("vendored pbr_functions.wesl"));
        let sum = display_patched(&functions).expect("display sum patches");
        assert_eq!(sum.matches("* nvf_flashlight_near_diffuse(light_id, d2);").count(), 1);
        assert_eq!(sum.matches(&ramp).count(), 1, "the sum's own copy of the ramp: {ramp}");
        assert!(!sum.contains("lighting::nvf_flashlight_near("), "the sum composes with an unpatched lighting module");
    }
}
