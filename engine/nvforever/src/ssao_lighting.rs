//! Ambient occlusion inside the lighting (#2897 stage two, docs/design/graphics-enhanced.md
//! §3.1.2; the switch's default placement): instead of multiplying the finished picture
//! (ssao.rs's post passes, now the fallback), the occlusion factor scales the display-value
//! ambient term of the patched `apply_pbr_lighting` (lights/display_shader.rs `nvf_ambient`)
//! and the light of lamps that cast no shadow ([`LAMPS`]), so the sun and the moon stay as
//! they are; the lamps' highlights and the environment map's light take the highlights'
//! factor (`nvf_ao_spec`, [`HIGHLIGHTS`]). An engineering choice, not the original game's.
//!
//! The parts, built the way the sun visibility's are (sun_visibility.rs):
//! - bevy_pbr's view component `NvfAmbientOcclusionBindings` (vendored, engine/vendor/README.md):
//!   a uniform ([`AmbientOcclusionLightingUniform`]) and the half-resolution occlusion at
//!   mesh view bindings 43-44, which gives the view's depth-writing pipelines the shader def
//!   `NVF_AMBIENT_OCCLUSION`; ssao.rs inserts and removes it during extraction, fills the
//!   texture in its `ao_lighting_pass` between the prepass and the main pass, and writes the
//!   uniform;
//! - ssao_lighting.wesl, imported as `nvforever::ssao_lighting` under that def:
//!   `nvf_ambient_visibility`, a depth-aware 2 x 2 upsample of the half-resolution texels;
//! - the hook in the vendored `pbr_functions.wesl`, which the run's light loop def turns on
//!   (`NVF_LIGHTS_DISPLAY` or `NVF_LIGHTS_PHYSICAL`, lights.rs; #6219): every statement it
//!   adds is under `@if(NVF_AMBIENT_OCCLUSION)`, and each line it replaces is kept word for
//!   word under `@if(!NVF_AMBIENT_OCCLUSION)`, so without the def the shader text a pipeline
//!   compiles is what it was before.
//!
//! Who reads it (the def's default is the vendored rule: pipelines that write depth): water
//! and refracting NIF shapes opt out (in no prepass: they would take the bed's or the
//! wall's occlusion behind them), the landscape's blended layers, NIF surface decals
//! (`nif_material.rs`; not multiply-blended ones, a factor on the occluded surface behind) and Bevy forward decals (`decal/forward.rs`) opt in (they project
//! onto the prepass's surface; blended hair/cut-out `depth_write` shapes stay out because
//! Bevy excludes blended draws from the depth prepass), and grass and leaf cards read it
//! unless their constants say otherwise (grass.rs `GRASS_READS_AMBIENT_OCCLUSION`, tree.rs
//! `LEAVES_READ_AMBIENT_OCCLUSION`).

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::pbr::NvfPrimaryKeyLight;
use bevy::prelude::*;
use bevy::render::render_resource::ShaderType;
use bevy::render::sync_world::RenderEntity;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::shader::Shader;
use std::sync::atomic::{AtomicU8, Ordering};


/// ssao_lighting.wesl, imported by the patched `apply_pbr_lighting` as
/// `nvforever::ssao_lighting`.
const SHADER: Handle<Shader> = uuid_handle!("8d1e6a2c-3f47-4b9e-a5c1-6e02d7f4b318");

/// The exponent the factor is raised to before it scales the display-value sum (the ambient
/// term, and the lamps' by [`LAMPS`]). The sum is a display value: the light is the texture
/// times its 2.2nd power (lights/display_shader.rs) and the shown value comes back as about
/// the sum itself, so with exponent 1 the shown value of a surface lit by what the factor
/// reaches falls by the factor itself, as the picture placement (stage one) multiplies the
/// shown picture by it. The first value, 1/2.2, scaled the linear light by the factor instead,
/// so the shown value fell by only about f^0.45, less than half the picture placement's
/// darkening at the same strength; its comment's claim that it kept stage one's meaning was
/// wrong, stage one multiplying the tonemapped, multisample-resolved picture. At exponent 1
/// the Goodsprings street changes as many pixels as stage one (20.3 % against 20.9 % by more
/// than 2 levels of 255 at strength 0.8, mean darkening 1.85 against 2.34 levels) [observed
/// 2026-11-18, the main session's pictures] [engineering choice: 1; the aid
/// `NVF_PLAY_DEBUG_AO_EXPONENT` (ssao.rs `AoDebug`) replaces it for comparisons].
pub const EXPONENT: f32 = 1.0;

/// How much of the factor reaches the light of lamps (point and spot lights) that cast no
/// shadow at the surface: all of it. #2897 asked for the ambient term only, but interiors are
/// lit almost wholly by such lamps (in the sum's direct part), and on the ambient alone the
/// occlusion all but vanished there: Doc Mitchell's house changed 0.7 % of its pixels against
/// stage one's 9.7 %, with the lamps at 1 as well 5.1 % (the Prospector Saloon 5.9 % against
/// 7.4 %) [observed 2026-11-18, the main session's pictures at exponent 1, strength 0.8]. A
/// lamp casting no shadow lights a crease as fully as open floor, so nothing else keeps its
/// light out; the sun, the moon and an interior's directional light are never touched
/// [engineering choice: 1, the player's, judged in play on 2026-11-18;
/// `NVF_PLAY_DEBUG_AO_LAMPS` replaces it, 0 for the ambient term alone].
pub const LAMPS: f32 = 1.0;

/// Whether the ambient's factor takes the multi-bounce fit by the surface's colour
/// (ssao_lighting.wesl `nvf_ao_multibounce_display` on the display-value sum,
/// `nvf_ao_multibounce_linear` on Physical lighting's linear light; Jimenez et al. 2016, the "later multibounce"
/// #2897 left open): a light surface's creases keep the light it bounces into them, a dark
/// one's stay dark, and coloured surfaces keep their colour in the shade [engineering
/// choice: on; `NVF_PLAY_DEBUG_AO_MULTIBOUNCE=0` gives the plain factor, for comparing]. The
/// lamps' factor stays plain.
pub const MULTIBOUNCE: bool = true;

/// The share of the fragment's distance (plus one unit) within which a texel's distance
/// counts as the same surface: stage one's fallback tolerance (ssao.wesl
/// `FALLBACK_TOLERANCE`) [engineering choice].
pub const DISTANCE_TOLERANCE: f32 = 0.05;

/// The share of the lamps' factor ([`LAMPS`]) that also reaches the light of a lamp whose
/// shadow is looked up at the fragment (the ALC shadows row's lamps, the flashlight): 0..1
/// [engineering choice, 2026-11-24: half. At 0, as it was, a room lit by casting lamps kept
/// its occlusion on the ambient light alone (0.7% of pixels changed by the occlusion in Doc
/// Mitchell's house against 2.5% with the lamps casting none); at 1 a crease the lamp's
/// shadow already darkens is darkened twice]. `NVF_PLAY_DEBUG_AO_SHADOWED=<0..1>` gives
/// another for a run.
pub const SHADOWED_LAMPS: f32 = 0.5;

/// [`SHADOWED_LAMPS`], or the test aid's (since #5170 read only in builds with the developer
/// aids).
pub fn shadowed_lamps() -> f32 {
    static SHARE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SHARE.get_or_init(|| match crate::dev_aids::var("NVF_PLAY_DEBUG_AO_SHADOWED").and_then(|v| v.trim().parse::<f32>().ok()) {
        Some(v) => {
            bevy::log::info!("ambient occlusion: NVF_PLAY_DEBUG_AO_SHADOWED={v}");
            v.clamp(0.0, 1.0)
        }
        None => SHADOWED_LAMPS,
    })
}

/// The weight of the occlusion on the lamps' highlights (the specular part of point and spot
/// lights; ssao_lighting.wesl `nvf_specular_visibility`): 0..1 [engineering choice,
/// 2026-11-24: in full, the published specular occlusion as it is]. Not the sun's or the
/// moon's, as their diffuse light takes none; not the ambient highlight, which the NIF and
/// terrain shaders take back with the un-occluded factor (the hook in pbr_functions.wesl).
/// `NVF_PLAY_DEBUG_AO_HIGHLIGHTS=<0..1>` (dev-aids) gives another for a run.
pub const HIGHLIGHTS: f32 = 1.0;

/// [`HIGHLIGHTS`], or the test aid's (since #5170 read only in builds with the developer aids).
pub fn highlights() -> f32 {
    static WEIGHT: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *WEIGHT.get_or_init(|| match crate::dev_aids::var("NVF_PLAY_DEBUG_AO_HIGHLIGHTS").and_then(|v| v.trim().parse::<f32>().ok()) {
        Some(v) => {
            bevy::log::info!("ambient occlusion: NVF_PLAY_DEBUG_AO_HIGHLIGHTS={v}");
            v.clamp(0.0, 1.0)
        }
        None => HIGHLIGHTS,
    })
}

/// ssao_lighting.wesl `nvf_specular_visibility` on the CPU, for the tests: a highlight's
/// factor from the ambient's factor `g`, the cosine between normal and view, the roughness
/// and the weight.
#[cfg_attr(not(test), allow(dead_code))]
pub fn specular_visibility(g: f32, n_dot_v: f32, roughness: f32, weight: f32) -> f32 {
    let w = weight.clamp(0.0, 1.0);
    if w <= 0.0 {
        return 1.0;
    }
    let exponent = (-16.0 * roughness.clamp(0.0, 1.0) - 1.0).exp2();
    let open = ((n_dot_v.max(0.0) + g).powf(exponent) - 1.0 + g).clamp(0.0, 1.0);
    1.0 + (open - 1.0) * w
}

/// `NvfAmbientOcclusion` of ssao_lighting.wesl (field for field).
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct AmbientOcclusionLightingUniform {
    /// Exponent, debug view (1 on), fade end (game units), distance tolerance.
    pub params: Vec4,
    /// Strength, the lamps' weight (0..1), the multi-bounce fit (1 on), and 1 when Physical
    /// PBR's sky visibility (.b) and sun contact shadow (.a) are packed in `nvf_ao_texture`.
    pub extra: Vec4,
    /// The share of the lamps' factor on lamps whose shadow is looked up ([`SHADOWED_LAMPS`]),
    /// the weight of the factor on the lamps' highlights ([`HIGHLIGHTS`]); z, w unused.
    pub more: Vec4,
}

impl AmbientOcclusionLightingUniform {
    /// Physical PBR's channels (sky visibility in .b, the sun's contact shadow in .a) are in
    /// the occlusion texture (ssao.rs `physical_occlusion_vectors`).
    pub fn with_physical(mut self, physical: bool) -> Self {
        self.extra.w = if physical { 1.0 } else { 0.0 };
        self
    }

    /// The uniform for an occlusion raised to `exponent`, faded out at `fade_end` (game
    /// units), made with `strength`, on lamps without a shadow by `lamps` (held to 0..1), the
    /// ambient's factor with or without the multi-bounce fit ([`MULTIBOUNCE`]), with or
    /// without the debug view.
    pub fn new(exponent: f32, fade_end: f32, strength: f32, lamps: f32, multibounce: bool, debug: bool) -> Self {
        AmbientOcclusionLightingUniform {
            params: Vec4::new(exponent, if debug { 1.0 } else { 0.0 }, fade_end, DISTANCE_TOLERANCE),
            extra: Vec4::new(strength, lamps.clamp(0.0, 1.0), if multibounce { 1.0 } else { 0.0 }, 0.0),
            more: Vec4::new(shadowed_lamps(), highlights(), 0.0, 0.0),
        }
    }
}

/// Whether lights.rs has put the hook into `pbr_functions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookState {
    /// Bevy's `pbr_functions` has not loaded yet.
    Pending,
    Installed,
    /// The source was not as expected: the occlusion stays on the picture.
    Failed,
}

static HOOK_STATE: AtomicU8 = AtomicU8::new(0);

/// Record what became of the hook (lights.rs `patch_display_sum`).
pub(crate) fn set_hook_state(state: HookState) {
    HOOK_STATE.store(
        match state {
            HookState::Pending => 0,
            HookState::Installed => 1,
            HookState::Failed => 2,
        },
        Ordering::Relaxed,
    );
}

/// What became of the hook; the occlusion goes into the lighting only once it is in place.
pub(crate) fn hook_state() -> HookState {
    match HOOK_STATE.load(Ordering::Relaxed) {
        0 => HookState::Pending,
        1 => HookState::Installed,
        _ => HookState::Failed,
    }
}

pub struct SsaoLightingPlugin;

impl Plugin for SsaoLightingPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "ssao_lighting.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/ssao_lighting.wesl"));
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(ExtractSchedule, extract_primary_key_light);
        }
    }
}

/// Extract [`NvfPrimaryKeyLight`] onto the render-world entity of [`crate::sky::Sun`]
/// (the outdoor sun/moon or interior key light, never `ArmsShade` or auxiliary directional
/// lights) so Physical lighting's screen-space contact shadow selects it by GPU flag bit
/// rather than assuming index 0 (#6217).
fn extract_primary_key_light(
    mut commands: Commands,
    suns: Extract<Query<RenderEntity, With<crate::sky::Sun>>>,
    marked: Query<Entity, With<NvfPrimaryKeyLight>>,
) {
    for e in &marked {
        if !suns.iter().any(|s| s == e) {
            commands.entity(e).try_remove::<NvfPrimaryKeyLight>();
        }
    }
    for e in &suns {
        if !marked.contains(e) {
            commands.entity(e).try_insert(NvfPrimaryKeyLight);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights::unix_lines;
    use crate::sun_visibility::tests::{balanced, block_after, code, resolve_known};

    /// ssao_lighting.wesl's `NVF_AO_MIN_WEIGHT`: below it the factor is 1.
    const MIN_WEIGHT: f32 = 0.001;

    fn vendored(file: &str) -> String {
        let path = format!("{}/../vendor/bevy_pbr/src/render/{file}", env!("CARGO_MANIFEST_DIR"));
        unix_lines(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")))
    }

    /// The vendored `pbr_functions.wesl` as the display-value sum's run has it (#6219).
    fn hooked() -> String {
        crate::lights::hook_text::display()
    }

    fn wesl() -> String {
        unix_lines(include_str!("ssao_lighting.wesl"))
    }

    /// Bevy's lines the hook replaces on the display-value sum: (line, indent).
    const KEPT_LINES: [&str; 4] = [
        "        let nvf_ambient = view_bindings::lights.ambient_color.rgb * view_bindings::view.exposure * diffuse_occlusion;\n",
        "        if nvf_display { nvf_direct += nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow; }\n",
        "        if nvf_display { nvf_direct += nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow; }\n",
        "    let environment_light = environment_map::environment_map_light(\n",
    ];

    /// Without the def nothing of the hook is left: each line it replaces is kept word for
    /// word under the def's negation, with its twin under the def, and resolved without the
    /// def no name of the hook is in the code, with the sun's def on or off.
    #[test]
    fn hook_identity_without_the_def() {
        let hooked = hooked();
        for line in KEPT_LINES {
            let indent = &line[..line.len() - line.trim_start().len()];
            assert_eq!(hooked.matches(&format!("{indent}@if(!NVF_AMBIENT_OCCLUSION)\n{line}")).count(), 1, "the line kept word for word under the negation: {line}");
        }
        for sun in [false, true] {
            let got = resolve_known(&hooked, &[("NVF_AMBIENT_OCCLUSION", false), ("NVF_SUN_VISIBILITY", sun)]);
            for line in KEPT_LINES {
                assert_eq!(got.matches(line).count(), 1, "sun {sun}: {line}");
            }
            for name in ["nvf_ambient_visibility", "nvf_ao_debug", "nvf_ao_multibounce", "nvf_lamp_visibility", "nvf_ao_lamps"] {
                assert!(!code(&got).contains(name), "sun {sun}: {name}");
            }
        }
    }

    /// Bevy's ambient light, diffuse occlusion and environment light lines are there once,
    /// as Bevy wrote them.
    #[test]
    fn bevy_ambient_and_diffuse_occlusion_untouched() {
        let hooked = hooked();
        for wanted in [
            "ambient::ambient_light(in.world_position, in.N, in.V, NdotV,",
            "    let diffuse_occlusion = in.diffuse_occlusion;\n",
            "    indirect_light += environment_light.diffuse * diffuse_occlusion;\n",
            "        indirect_light += environment_light.specular * specular_occlusion;\n",
        ] {
            let lines = hooked.lines().filter(|l| l.contains(wanted.trim_end_matches('\n'))).count();
            assert_eq!(lines, 1, "{wanted} once");
        }
    }

    /// With the def the occlusion reaches the ambient line and the debug view alone: once
    /// in the ambient (after `view_z` is declared), once in the debug view at the end of
    /// `main_pass_post_lighting_processing`, the import before the function; brackets close in
    /// every variant; the names imported are the WESL's.
    #[test]
    fn hook_resolves_with_and_without_the_def() {
        let hooked = hooked();
        assert!(balanced(&hooked));
        for on in [false, true] {
            for sun in [false, true] {
                let known = [("NVF_AMBIENT_OCCLUSION", on), ("NVF_SUN_VISIBILITY", sun), ("NVF_RTGI_VOLUME", false)];
                let r = resolve_known(&hooked, &known);
                let case = format!("ambient occlusion {on}, sun {sun}");
                assert!(!code(&r).contains("NVF_AMBIENT_OCCLUSION"), "{case}: every condition resolved");
                assert!(balanced(&r), "{case}");
                let lighting = block_after(&r, "fn nvf_apply_pbr_lighting(");
                assert!(!lighting.contains("\nfn "), "{case}: the lighting function ends where it should");
                assert_eq!(lighting.matches("let nvf_ambient = ").count(), 1, "{case}: one ambient line");
                assert_eq!(lighting.matches("nvf_ambient_visibility(in.frag_coord.xy, -view_z)").count(), usize::from(on), "{case}: the ambient alone");
                assert!(!lighting.contains("nvf_ao_debug"), "{case}: no debug view in the lighting itself");
                // The lamps: the factor formed once, then taken by the point and spot lights
                // without a shadow, never by the directional lights.
                assert_eq!(lighting.matches("let nvf_ao_lamps = nvf_ao_multibounce_display(nvf_lamp_visibility(nvf_ao_ambient), diffuse_color);").count(), usize::from(on), "{case}");
                // The display-value sum takes the display version of the fit, never the
                // plain linear one (that is Physical lighting's and the RTGI bounce's).
                assert!(!lighting.contains("nvf_ao_multibounce_linear("), "{case}: no linear fit on the display sum");
                assert_eq!(lighting.matches("nvf_ao_multibounce_display(").count(), if on { 2 } else { 0 }, "{case}: the ambient and the lamps");
                assert_eq!(lighting.matches("let nvf_ao_ambient = nvf_ambient_visibility(in.frag_coord.xy, -view_z);").count(), usize::from(on), "{case}: the texels are read once a fragment");
                assert_eq!(lighting.matches("* mix(nvf_ao_lamps, nvf_ao_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id),").count(), if on { 2 } else { 0 }, "{case}");
                assert_eq!(lighting.matches("if nvf_display { nvf_direct += nvf_point_display(").count(), 1, "{case}: one point line");
                assert_eq!(lighting.matches("if nvf_display { nvf_direct += nvf_spot_display(").count(), 1, "{case}: one spot line");
                assert_eq!(lighting.matches("environment_light.diffuse *= nvf_ao_spec;").count(), usize::from(on), "{case}: environment map multi-scatter specular AO");
                assert_eq!(lighting.matches("environment_light.specular *= nvf_ao_spec;").count(), usize::from(on), "{case}: environment map specular AO");
                let directional = block_after(lighting, "for (var i: u32 = 0u; i < n_directional_lights; i = i + 1u) {");
                assert!(!directional.contains("nvf_ao_lamps"), "{case}: the directional lights keep their light");
                let post = block_after(&r, "fn main_pass_post_lighting_processing(");
                assert!(!post.contains("\nfn "), "{case}");
                assert_eq!(post.matches("if nvf_ao_debug() {").count(), usize::from(on), "{case}: the debug view at the end");
                if on {
                    let at = |s: &str| lighting.find(s).unwrap_or_else(|| panic!("{case}: {s}"));
                    assert!(at("let view_z") < at("= nvf_ambient_visibility("), "{case}: view_z before the factor is read");
                    assert!(at("= nvf_ambient_visibility(") < at("* nvf_ao_multibounce_display(nvf_ao_ambient, diffuse_color);"), "{case}: the factor is read before the ambient line takes it");
                    assert!(at("let diffuse_color") < at("* nvf_ao_multibounce_display("), "{case}: the diffuse colour exists where the ambient line takes it");
                    assert!(at("* nvf_ao_multibounce_display(nvf_ao_ambient, diffuse_color);") < at("    // Total light\n"), "{case}");
                    assert!(at("let view_z") < at("let nvf_ao_lamps") && at("let nvf_ao_lamps") < at("    // Point lights (direct)\n"), "{case}: formed after view_z, before the loops");
                    let point = at("nvf_point_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(");
                    let spot = at("nvf_spot_display(light_id, in.world_position.xyz, in.N) * shadow * mix(nvf_ao_lamps, nvf_ao_shadowed, select(");
                    assert!(point < at("    // Spot lights (direct)\n"), "{case}: in the point loop");
                    assert!(at("    // Spot lights (direct)\n") < spot && spot < at("    // directional lights (direct)\n"), "{case}: in the spot loop");
                    // Only where bevy_pbr leaves the light's shadow unread.
                    assert_eq!(lighting.matches("(in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u)").count(), 4, "{case}: each lamp line's diffuse and highlight");
                    // The highlights: what Bevy's line added is taken back by the factor, for
                    // the point and the spot lights, from the one factor read above.
                    assert_eq!(lighting.matches("if nvf_display { direct_light -= light_contrib * (max(shadow, 0.0) * (1.0 - mix(nvf_ao_spec, nvf_ao_spec_shadowed, select(0.0, shadows::nvf_shadow_fade(light_id),").count(), 2, "{case}");
                    assert_eq!(lighting.matches("let nvf_ao_spec = nvf_specular_visibility(nvf_ao_ambient, NdotV, roughness);").count(), 1, "{case}");
                    assert!(at("let nvf_ao_spec =") < at("environment_light.diffuse *= nvf_ao_spec;"), "{case}: env map AO after nvf_ao_spec");
                    assert!(at("environment_light.specular *= nvf_ao_spec;") < at("indirect_light += environment_light.diffuse * diffuse_occlusion;"), "{case}: env map AO before accumulation");
                    let p = |s: &str| post.find(s).unwrap_or_else(|| panic!("{case}: {s}"));
                    // After the fog (and the dither), before the alpha is premultiplied; the
                    // same position and distance as the ambient line's.
                    assert!(p("apply_fog(") < p("if nvf_ao_debug()") && p("if nvf_ao_debug()") < p("premultiply_alpha(pbr_input.material.flags"), "{case}");
                    assert!(post.contains("nvf_ambient_visibility(pbr_input.frag_coord.xy, -nvf_view_z)"));
                    assert!(r.find("import nvforever::ssao_lighting::{nvf_ambient_visibility, nvf_ao_debug, nvf_ao_multibounce_display, nvf_ao_multibounce_linear, nvf_lamp_visibility, nvf_shadowed_lamp_visibility, nvf_specular_visibility};").expect("import") < r.find("fn nvf_apply_pbr_lighting(").unwrap());
                }
            }
        }
        // The debug view's distance is the lighting's `view_z`, written out the same way.
        let lighting_view_z = &hooked[hooked.find("    let view_z = dot(vec4<f32>(").unwrap()..];
        let lighting_view_z = &lighting_view_z[..lighting_view_z.find("in.world_position);").unwrap()];
        let debug_view_z = &hooked[hooked.find("        let nvf_view_z = dot(vec4<f32>(").unwrap()..];
        let debug_view_z = &debug_view_z[..debug_view_z.find("pbr_input.world_position);").unwrap()];
        fn rows(t: &str) -> Vec<&str> {
            t.lines().skip(1).map(str::trim).collect()
        }
        assert_eq!(rows(lighting_view_z), rows(debug_view_z));
        let wesl = wesl();
        for f in [
            "fn nvf_ambient_visibility(frag: vec2<f32>, dist: f32) -> f32",
            "fn nvf_ao_debug() -> bool",
            "fn nvf_ao_multibounce_display(visibility: f32, albedo: vec3<f32>) -> vec3<f32>",
            "fn nvf_ao_multibounce_linear(visibility: f32, albedo: vec3<f32>) -> vec3<f32>",
            "fn nvf_lamp_visibility(g: f32) -> f32",
        ] {
            assert!(wesl.contains(f), "ssao_lighting.wesl has {f}");
        }
        // No unqualified `nvf_ao_multibounce` is left: each caller names the space it is in.
        assert!(!wesl.contains("fn nvf_ao_multibounce("), "no fit without its colour space in the name");
        // The shadow condition the lamps' lines test is bevy_pbr's own for looking the
        // shadow up (both light loops).
        let functions = vendored("pbr_functions.wesl");
        assert_eq!(functions.matches("if ((in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u\n                && (view_bindings::clustered_lights.data[light_id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {").count(), 1, "the point loop's");
        assert_eq!(functions.matches("if ((in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u\n                && (view_bindings::clustered_lights.data[light_id].flags &\n                    mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {").count(), 1, "the spot loop's");
    }

    /// The WESL's bindings are the vendored layout's (mesh_view_bindings.rs 43-44, nobody
    /// else's in group 0), and its uniform the Rust struct, field for field.
    #[test]
    fn bindings_and_uniform_match() {
        let wesl = wesl();
        let bindings = vendored("mesh_view_bindings.rs");
        assert!(wesl.contains("@group(0) @binding(43) var<uniform> nvf_ao: NvfAmbientOcclusion;"));
        assert!(wesl.contains("@group(0) @binding(44) var nvf_ao_texture: texture_2d<f32>;"));
        assert!(wesl.contains("@group(0) @binding(56) var nvf_bent_normal_texture: texture_2d<f32>;"));
        assert!(bindings.contains("(43, uniform_buffer_sized(false, None)),"), "binding 43 a uniform");
        assert!(bindings.contains("                44,\n                texture_2d(TextureSampleType::Float { filterable: false }),"), "binding 44 an unfilterable float 2D texture");
        assert!(bindings.contains("                56,\n                texture_2d(TextureSampleType::Float { filterable: false }),"), "binding 56 an unfilterable float 2D texture");
        assert!(bindings.contains("(43, ao.uniform.as_entire_binding()),\n                    (44, &ao.texture),\n                    (56, &ao.bent_normal),"), "the bind group's entries");
        // 43, 44 and 56 are used once each in the layout (no other feature has them).
        for n in ["(43,", "                44,\n", "                56,\n"] {
            assert_eq!(bindings.matches(n).count(), if n.starts_with('(') { 2 } else { 1 }, "{n:?}");
        }
        // The uniform: three vec4s in the Rust order.
        let fields: Vec<usize> = ["params: vec4<f32>,", "extra: vec4<f32>,", "more: vec4<f32>,"].iter().map(|f| wesl.find(f).unwrap_or_else(|| panic!("{f}"))).collect();
        assert!(fields.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(AmbientOcclusionLightingUniform::min_size().get(), 48, "three vec4s, as ssao_lighting.wesl's struct");
        let u = AmbientOcclusionLightingUniform::new(EXPONENT, 7000.0, 0.4, 0.0, false, true);
        assert_eq!(u.params, Vec4::new(EXPONENT, 1.0, 7000.0, DISTANCE_TOLERANCE));
        assert_eq!(u.extra, Vec4::new(0.4, 0.0, 0.0, 0.0));
        assert_eq!(AmbientOcclusionLightingUniform::new(0.5, 7000.0, 0.4, 0.0, false, false).params, Vec4::new(0.5, 0.0, 7000.0, DISTANCE_TOLERANCE));
        assert_eq!(AmbientOcclusionLightingUniform::new(EXPONENT, 7000.0, 0.4, 0.5, false, false).extra, Vec4::new(0.4, 0.5, 0.0, 0.0));
        assert_eq!(AmbientOcclusionLightingUniform::new(EXPONENT, 7000.0, 0.4, 3.0, false, false).extra.y, 1.0, "held to 1");
        // The defaults built in (the player's choice, docs/design/graphics-enhanced.md §3.1.2).
        assert_eq!((EXPONENT, LAMPS), (1.0, 1.0));
        assert!(wesl.contains(&format!("const NVF_AO_MIN_WEIGHT: f32 = {MIN_WEIGHT};")), "the WESL's minimum weight is the Rust mirror's");
        // A zeroed uniform (fade end 0) reads as open everywhere.
        assert_eq!(upsample(&Texels::plane(4, 4, 0.5, 100.0), Vec2::new(2.5, 2.5), 100.0, &AmbientOcclusionLightingUniform::default()), 1.0);
    }

    /// ssao_lighting.wesl is valid WGSL by itself (it imports nothing, so no stand-ins are
    /// needed): naga parses and validates it, and both functions are there.
    #[test]
    fn the_shader_is_valid_wgsl() {
        use wgpu::naga;
        let source = wesl();
        assert!(!source.lines().any(|l| l.starts_with("import ") || l.trim_start().starts_with("@if")), "nothing for the test to resolve");
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        for f in ["nvf_ambient_visibility", "nvf_ao_debug", "nvf_ao_multibounce_display", "nvf_ao_multibounce_linear", "nvf_ao_display_to_linear", "nvf_ao_linear_to_display", "nvf_lamp_visibility", "nvf_physical_occlusion", "nvf_physical_bent_normal"] {
            assert!(module.functions.iter().any(|(_, func)| func.name.as_deref() == Some(f)), "{f}");
        }
    }

    /// Each multi-bounce call site takes the fit of its own colour space (#5169, the
    /// maintainer's review): the display-value hook's ambient line and lamps the display
    /// version (the factor decoded by the sRGB curve, fitted, encoded back); Physical
    /// lighting's lamps, sky light and fallback ambient (#4287) and the RTGI volume's bounce,
    /// all linear light, the plain fit. Neither hook imports or calls the other's.
    #[test]
    fn each_light_path_takes_the_multibounce_fit_of_its_colour_space() {
        let display = crate::lights::hook_text::display();
        let physical = crate::lights::hook_text::physical();
        let lighting = |t: &str| block_after(t, "fn nvf_apply_pbr_lighting(").to_string();
        let calls = |text: &str, name: &str| text.matches(&format!("{name}(")).count();
        // The display-value sum: the ambient line and the lamps take the display fit; the RTGI
        // bounce (display-value lighting, but linear light) the plain fit, which the display
        // hook's import brings in for it.
        let (d, p) = (lighting(&display), lighting(&physical));
        assert_eq!(calls(&d, "nvf_ao_multibounce_display"), 2, "the ambient line and the lamps");
        assert_eq!(calls(&d, "nvf_ao_multibounce_linear"), 1, "the RTGI bounce alone");
        assert!(d.contains("* nvf_ao_multibounce_display(nvf_ao_ambient, diffuse_color);"));
        assert!(d.contains("let nvf_ao_lamps = nvf_ao_multibounce_display(nvf_lamp_visibility(nvf_ao_ambient), diffuse_color);"));
        assert!(d.contains("let nvf_rtgi_occlusion = diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient, diffuse_color);"));
        assert!(display.contains("import nvforever::ssao_lighting::{nvf_ambient_visibility, nvf_ao_debug, nvf_ao_multibounce_display, nvf_ao_multibounce_linear,"), "the display hook imports the plain fit for the RTGI bounce");
        // Physical lighting's lamps, sky light and fallback ambient (#4287): the plain fit.
        assert_eq!(calls(&p, "nvf_ao_multibounce_linear"), 5, "lamps, IBL and three fallback ambient variants");
        assert_eq!(calls(&physical, "nvf_ao_multibounce_display"), 0, "no display fit on linear light, nor in the physical import");
        assert!(p.contains("let nvf_ao_lamps = nvf_ao_multibounce_linear(nvf_lamp_visibility(nvf_ao_ambient), diffuse_color);"));
        assert!(p.contains("let nvf_ibl_diff_ao = diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * nvf_ibl_sky_factor, diffuse_color);"));
        assert!(p.contains("* diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * mix(0.28, 1.0, clamp(nvf_sky_vis, 0.0, 1.0)), diffuse_color);"));
        for sample in ["in.world_position.xyz, in.N", "view_bindings::view.world_position.xyz, vec3<f32>(0.0, 1.0, 0.0)"] {
            assert!(p.contains(&format!("* diffuse_occlusion * nvf_ao_multibounce_linear(nvf_ao_ambient * nvf_combine_sky_vis(nvf_sky_vis, {sample}), diffuse_color);")));
        }
        // No caller of an unqualified name is left (it is no longer in the WESL).
        for text in [&display, &physical] {
            assert!(!text.contains("nvf_ao_multibounce(") && !text.contains("nvf_ao_multibounce,"));
        }
    }

    /// A half-resolution texture for the mirror: (how open, distance) per texel.
    struct Texels {
        size: (i32, i32),
        data: Vec<(f32, f32)>,
    }

    impl Texels {
        fn plane(w: i32, h: i32, open: f32, dist: f32) -> Self {
            Texels { size: (w, h), data: vec![(open, dist); (w * h) as usize] }
        }

        fn load(&self, x: i32, y: i32) -> (f32, f32) {
            self.data[(y * self.size.0 + x) as usize]
        }

        fn set(&mut self, x: i32, y: i32, v: (f32, f32)) {
            self.data[(y * self.size.0 + x) as usize] = v;
        }
    }

    /// ssao_lighting.wesl `nvf_ambient_visibility`, step for step.
    fn upsample(tex: &Texels, frag: Vec2, dist: f32, u: &AmbientOcclusionLightingUniform) -> f32 {
        // The shader's `!(dist > 0.0)`: NaN too.
        if dist.is_nan() || dist <= 0.0 || dist >= u.params.z {
            return 1.0;
        }
        let t = (frag - 0.5) * 0.5;
        let center = (t + 0.5).floor();
        let center_i = (center.x as i32, center.y as i32);
        let tolerance = u.params.w * dist + 1.0;
        let (mut total, mut weight) = (0.0, 0.0);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let offset = (center_i.0 + dx, center_i.1 + dy);
                let q = (offset.0.clamp(0, tex.size.0 - 1), offset.1.clamp(0, tex.size.1 - 1));
                let (open, d) = tex.load(q.0, q.1);
                let dxy = Vec2::new(offset.0 as f32 - t.x, offset.1 as f32 - t.y);
                let spatial = (-2.0 * dxy.length_squared()).exp2();
                let surface = if d > 0.0 { (1.0 - (d - dist).abs() / tolerance).max(0.0) } else { 0.0 };
                let w = spatial * surface;
                total += open * w;
                weight += w;
            }
        }
        if weight.is_nan() || weight < MIN_WEIGHT {
            return 1.0;
        }
        let open = total / weight;
        let safe = if open >= 0.0 { open.clamp(0.0001, 1.0) } else { 1.0 };
        safe.powf(u.params.x)
    }

    fn uniform() -> AmbientOcclusionLightingUniform {
        AmbientOcclusionLightingUniform::new(EXPONENT, 7000.0, 0.4, 0.0, false, false)
    }

    /// On a plane every fragment gets the plane's factor exactly (at the exponent built in,
    /// 1, the factor itself), at even and odd pixels and at the borders.
    #[test]
    fn a_plane_gives_its_factor() {
        let tex = Texels::plane(8, 6, 0.7, 500.0);
        for frag in [Vec2::new(4.5, 4.5), Vec2::new(5.5, 4.5), Vec2::new(5.5, 5.5), Vec2::new(0.5, 0.5), Vec2::new(15.5, 11.5), Vec2::new(16.5, 12.5)] {
            let g = upsample(&tex, frag, 500.0, &uniform());
            assert!((g - 0.7).abs() < 1e-6, "{frag}: {g}");
        }
        // A slightly different distance on the same plane (a slope) still matches.
        let g = upsample(&tex, Vec2::new(5.5, 5.5), 510.0, &uniform());
        assert!((g - 0.7).abs() < 1e-6);
    }

    /// Across a depth edge each side keeps its own texels: the background beside a near
    /// box ignores the box's dark texels, and the box ignores the background's.
    #[test]
    fn across_an_edge_each_surface_keeps_its_own() {
        // Columns 0-1 a box at 200 units, closed (0.2); columns 2-3 a wall at 2000, open (1).
        let mut tex = Texels::plane(4, 4, 1.0, 2000.0);
        for y in 0..4 {
            for x in 0..2 {
                tex.set(x, y, (0.2, 200.0));
            }
        }
        // Full pixel 3.5 lies between texel 1 (box) and texel 2 (wall).
        let edge = Vec2::new(3.5, 3.5);
        let wall = upsample(&tex, edge, 2000.0, &uniform());
        assert_eq!(wall, 1.0, "the wall's fragment ignores the box");
        let boxed = upsample(&tex, edge, 200.0, &uniform());
        assert!((boxed - 0.2).abs() < 1e-6, "the box's fragment ignores the wall: {boxed}");
    }

    /// Where no texel holds the fragment's surface (something the depth prepass does not
    /// have: water over the bed) the factor is 1, not a neighbour's. On an even pixel whose
    /// own sample-0 texel holds another surface (e.g. an MSAA cut-out edge), surrounding
    /// same-surface texels in the 3 x 3 neighbourhood supply the surface's factor instead of
    /// popping to 1 (a bright outline halo).
    #[test]
    fn no_match_gives_one() {
        let tex = Texels::plane(4, 4, 0.1, 3000.0);
        assert_eq!(upsample(&tex, Vec2::new(3.5, 3.5), 300.0, &uniform()), 1.0);
        // An even pixel (2.5, 2.5 -> texel (1, 1)) whose own texel holds another surface
        // still picks up its surrounding same-surface neighbours instead of falling back to 1.
        let mut tex = Texels::plane(4, 4, 0.35, 300.0);
        tex.set(1, 1, (0.9, 3000.0));
        let g = upsample(&tex, Vec2::new(2.5, 2.5), 300.0, &uniform());
        assert!((g - 0.35).abs() < 1e-6, "even MSAA edge pixel takes surrounding surface AO: {g}");
        // And the shader holds the 3 x 3 upsample formula.
        let src = wesl();
        assert!(src.contains("let center = vec2<i32>(floor(t + 0.5));"));
        assert!(src.contains("let spatial = exp2(-2.0 * dot(dxy, dxy));"));
    }

    /// From the fade's end on (where the occlusion pass writes 1 anyway) nothing is read.
    #[test]
    fn beyond_the_fade_gives_one() {
        let tex = Texels::plane(4, 4, 0.1, 7000.0);
        assert_eq!(upsample(&tex, Vec2::new(2.5, 2.5), 7000.0, &uniform()), 1.0);
        assert_eq!(upsample(&tex, Vec2::new(2.5, 2.5), 60000.0, &uniform()), 1.0);
        let tex = Texels::plane(4, 4, 0.1, 6999.0);
        assert!(upsample(&tex, Vec2::new(2.5, 2.5), 6999.0, &uniform()) < 1.0, "just inside the fade it is read");
        // No distance (or not a number) reads as open too.
        assert_eq!(upsample(&tex, Vec2::new(2.5, 2.5), 0.0, &uniform()), 1.0);
        assert_eq!(upsample(&tex, Vec2::new(2.5, 2.5), f32::NAN, &uniform()), 1.0);
    }

    /// A texture never written (all zero: distance 0) darkens nothing, even for a fragment
    /// right in front of the camera.
    #[test]
    fn zero_texels_give_one() {
        let tex = Texels::plane(4, 4, 0.0, 0.0);
        for dist in [0.5, 1.0, 5.0, 100.0, 6000.0] {
            assert_eq!(upsample(&tex, Vec2::new(3.5, 2.5), dist, &uniform()), 1.0, "{dist}");
        }
    }

    /// The exponent sets how the shown value falls. The display-value sum is shown as about
    /// itself (the texture's display value × the sum, lights/display_shader.rs; `shown` below
    /// stands in for it with a 2.2 power both ways), so with the exponent built in,
    /// 1, the shown value of a surface lit by what the factor reaches falls by the factor
    /// itself, as the picture placement multiplies the shown picture by it; with the first
    /// value, 1/2.2, it was the light that fell by the factor and the shown value only by
    /// f^(1/2.2).
    #[test]
    fn the_exponent_sets_how_the_shown_value_falls() {
        let tex = |f: f32| Texels::plane(4, 4, f, 300.0);
        let at = |f: f32, e: f32| upsample(&tex(f), Vec2::new(2.5, 2.5), 300.0, &AmbientOcclusionLightingUniform::new(e, 7000.0, 0.8, 0.0, false, false));
        let shown = |sum: f32| (sum.powf(2.2)).powf(1.0 / 2.2);
        for i in 1..=20 {
            let f = i as f32 / 20.0;
            // A pixel lit by the ambient alone (sum = A): shown A × g against A.
            assert!((shown(0.5 * at(f, EXPONENT)) / shown(0.5) - f).abs() < 1e-4, "exponent 1: the shown value falls by f = {f}");
            assert!((shown(0.5 * at(f, 1.0 / 2.2)) / shown(0.5) - f.powf(1.0 / 2.2)).abs() < 1e-4, "exponent 1/2.2: only by f^0.45, f = {f}");
            assert!(((0.5 * at(f, 1.0 / 2.2)).powf(2.2) / 0.5f32.powf(2.2) - f).abs() < 1e-4, "exponent 1/2.2: the light falls by f = {f}");
        }
    }

    /// ssao_lighting.wesl `nvf_lamp_visibility`, step for step.
    fn lamps(tex: &Texels, frag: Vec2, dist: f32, u: &AmbientOcclusionLightingUniform) -> f32 {
        let w = u.extra.y.clamp(0.0, 1.0);
        if w.is_nan() || w <= 0.0 {
            return 1.0;
        }
        1.0 + (upsample(tex, frag, dist, u) - 1.0) * w
    }

    /// The lamps' factor: exactly 1 with weight 0 (today's light, bit for bit), the
    /// ambient's factor with weight 1, in between linearly; on a lamp-lit crease with weight
    /// 1 the light scales by the occlusion itself, as the ambient's does.
    #[test]
    fn the_lamps_take_the_ambient_factor_by_their_weight() {
        let wesl = wesl();
        assert!(wesl.contains("let w = clamp(nvf_ao.extra.y, 0.0, 1.0);") && wesl.contains("return mix(1.0, g, w);"));
        let tex = Texels::plane(4, 4, 0.6, 300.0);
        let at = |w: f32| lamps(&tex, Vec2::new(2.5, 2.5), 300.0, &AmbientOcclusionLightingUniform::new(EXPONENT, 7000.0, 0.4, w, false, false));
        let g = upsample(&tex, Vec2::new(2.5, 2.5), 300.0, &uniform());
        assert_eq!(at(0.0), 1.0);
        assert!((at(1.0) - g).abs() < 1e-6);
        assert!((at(1.0) - 0.6).abs() < 1e-6, "a lamp-only crease: its shown value falls by the factor");
        assert!((at(0.5) - (1.0 + g) * 0.5).abs() < 1e-6);
        assert!(at(0.0) > at(0.5) && at(0.5) > at(1.0));
    }

    /// ssao_lighting.wesl `nvf_ao_multibounce_linear` for one channel, step for step.
    fn multibounce_linear(x: f32, albedo: f32, on: bool) -> f32 {
        if !on {
            return x;
        }
        let a = albedo.clamp(0.0, 1.0);
        let (k2, k1, k0) = (2.0404 * a - 0.3324, -4.7951 * a + 0.6417, 2.7552 * a + 0.6903);
        x.max(((x * k2 + k1) * x + k0) * x).clamp(0.0, 1.0)
    }

    /// ssao_lighting.wesl `nvf_ao_display_to_linear`, the sRGB decode.
    fn display_to_linear(c: f32) -> f32 {
        let x = c.max(0.0);
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    }

    /// ssao_lighting.wesl `nvf_ao_linear_to_display`, the sRGB encode, for one channel.
    fn linear_to_display(c: f32) -> f32 {
        let x = c.max(0.0);
        if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
    }

    /// ssao_lighting.wesl `nvf_ao_multibounce_display` for one channel, step for step.
    fn multibounce_display(x: f32, albedo: f32, on: bool) -> f32 {
        if !on {
            return x;
        }
        let x = x.clamp(0.0, 1.0);
        if x >= 1.0 {
            return 1.0;
        }
        linear_to_display(multibounce_linear(display_to_linear(x), albedo, true)).max(x).clamp(0.0, 1.0)
    }

    /// The multi-bounce fit on linear light (Physical lighting, the RTGI bounce): the plain
    /// factor while off; never below it; an open surface stays open and a closed one closed;
    /// a lighter surface keeps more of its ambient in the same crease; the shader holds the
    /// same constants.
    #[test]
    fn the_multibounce_fit_lifts_light_surfaces_more_than_dark_ones() {
        let wesl = wesl();
        for c in ["2.0404 * a - 0.3324", "-4.7951 * a + 0.6417", "2.7552 * a + 0.6903", "max(vec3(x), ((x * k2 + k1) * x + k0) * x)"] {
            assert!(wesl.contains(c), "{c}");
        }
        const { assert!(MULTIBOUNCE) };
        for x in [0.0f32, 0.3, 0.6, 0.9, 1.0] {
            assert_eq!(multibounce_linear(x, 0.7, false), x);
            for a in [0.0f32, 0.2, 0.5, 0.8, 1.0] {
                assert!(multibounce_linear(x, a, true) >= x - 1e-6, "never below the factor ({x}, {a})");
            }
        }
        assert!((multibounce_linear(1.0, 0.5, true) - 1.0).abs() < 1e-3, "open stays open");
        assert_eq!(multibounce_linear(0.0, 0.9, true), 0.0, "closed stays closed");
        let (dark, light) = (multibounce_linear(0.5, 0.1, true), multibounce_linear(0.5, 0.9, true));
        assert!(light > dark + 0.1, "a light surface keeps more: {light} against {dark}");
        assert!((dark - 0.5).abs() < 0.03, "a dark one about the factor itself: {dark}");
    }

    /// The display-value sum's fit (`nvf_ao_multibounce_display`): the factor decoded by the
    /// sRGB curve, the plain fit on that linear light, encoded back; the plain factor while
    /// off; never below it; 1 stays 1 and 0 stays 0; a lighter surface keeps more. The
    /// shader's sRGB pair is the display sum's own (`nvf_display_to_linear` and
    /// `nvf_linear_to_display` in the vendored `pbr_functions.wesl`), constant for constant.
    #[test]
    fn the_display_multibounce_fits_the_linear_light_of_the_display_factor() {
        let wesl = wesl();
        for c in [
            "let lin = nvf_ao_multibounce_linear(nvf_ao_display_to_linear(x), albedo);",
            "select(clamp(max(vec3(x), nvf_ao_linear_to_display(lin)), vec3(0.0), vec3(1.0)), vec3(1.0), x >= 1.0)",
        ] {
            assert!(wesl.contains(c), "{c}");
        }
        // The same sRGB pair as the display sum's (the scalar decode spelled for an f32).
        let display = crate::lights::hook_text::vendored();
        let decode = "select(pow((x + 0.055) / 1.055, vec3(2.4)), x / 12.92, x <= vec3(0.04045))";
        let encode = "select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308))";
        assert!(display.contains(decode) && display.contains(encode), "the display sum's pair moved");
        assert!(wesl.contains(&decode.replace("vec3(2.4)", "2.4").replace("vec3(0.04045)", "0.04045")), "the decode");
        assert!(wesl.contains(encode), "the encode");
        for x in [0.0f32, 0.02, 0.3, 0.5, 0.6, 0.9, 1.0] {
            assert_eq!(multibounce_display(x, 0.7, false), x, "off: the factor itself");
            for a in [0.0f32, 0.2, 0.5, 0.8, 1.0] {
                let d = multibounce_display(x, a, true);
                assert!(d >= x, "never below the factor ({x}, {a})");
                assert!((0.0..=1.0).contains(&d), "bounded ({x}, {a}): {d}");
                // Its linear light is the plain fit of the factor's linear light, where the
                // floor at the factor does not hold it.
                let want = multibounce_linear(display_to_linear(x), a, true);
                if linear_to_display(want) >= x {
                    assert!((display_to_linear(d) - want).abs() < 1e-5, "({x}, {a}): {d}");
                }
            }
        }
        assert_eq!(multibounce_display(1.0, 0.5, true), 1.0, "open stays open");
        assert_eq!(multibounce_display(0.0, 0.9, true), 0.0, "closed stays closed");
        let (dark, light) = (multibounce_display(0.5, 0.1, true), multibounce_display(0.5, 0.9, true));
        assert!(light > dark + 0.1, "a light surface keeps more: {light} against {dark}");
        assert!((dark - 0.5).abs() < 0.03, "a dark one about the factor itself: {dark}");
        // Not the plain fit on the display value: the decode changes the result.
        assert!((multibounce_display(0.5, 0.8, true) - multibounce_linear(0.5, 0.8, true)).abs() > 0.01);
    }

    #[test]
    fn a_highlight_in_a_crease_dims_and_an_open_one_does_not() {
        // Open: whole, whatever the view or the roughness.
        for (v, r) in [(1.0, 0.0), (0.3, 0.5), (0.05, 1.0)] {
            assert_eq!(specular_visibility(1.0, v, r, 1.0), 1.0);
        }
        // A rough surface's highlight falls as its diffuse light does.
        assert!((specular_visibility(0.5, 0.7, 1.0, 1.0) - 0.5).abs() < 1e-3);
        // A smooth one keeps more looked at straight on, and loses it at a grazing view.
        let (straight, grazing) = (specular_visibility(0.5, 1.0, 0.0, 1.0), specular_visibility(0.5, 0.1, 0.0, 1.0));
        assert!(straight > 0.7 && grazing < 0.3 && grazing > 0.0, "{straight} {grazing}");
        // Never brighter, never negative; the weight scales it and 0 leaves the highlight whole.
        for g in [0.0, 0.2, 0.6, 1.0] {
            for v in [0.0, 0.4, 1.0] {
                for r in [0.0, 0.3, 1.0] {
                    let f = specular_visibility(g, v, r, 1.0);
                    assert!((0.0..=1.0).contains(&f), "{g} {v} {r}: {f}");
                    assert_eq!(specular_visibility(g, v, r, 0.0), 1.0);
                    assert!((specular_visibility(g, v, r, 0.5) - (1.0 + f) * 0.5).abs() < 1e-6);
                }
            }
        }
        assert_eq!(HIGHLIGHTS, 1.0);
    }

    /// WGSL's `smoothstep`.
    fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// The occlusion texture (r open, g distance, b sky visibility, a contact) and the bent
    /// normal texture (xyz world normal, w confidence) side by side, for the mirror below.
    struct BentTexels {
        size: (i32, i32),
        ao: Vec<Vec4>,
        bent: Vec<Vec4>,
    }

    impl BentTexels {
        fn plane(w: i32, h: i32, ao: Vec4, bent: Vec4) -> Self {
            BentTexels { size: (w, h), ao: vec![ao; (w * h) as usize], bent: vec![bent; (w * h) as usize] }
        }
    }

    /// ssao_lighting.wesl `nvf_physical_bent_normal`, step for step (WGSL's `round` rounds
    /// half to even). `occlusion_weight` false gives the pull before the occlusion weight
    /// (#6076 review), for comparison.
    fn bent_normal(tex: &BentTexels, frag: Vec2, dist: f32, shading_n: Vec3, u: &AmbientOcclusionLightingUniform, occlusion_weight: bool) -> Vec3 {
        if u.extra.w <= 0.5 || dist.is_nan() || dist <= 0.0 || dist >= u.params.z {
            return shading_n;
        }
        let t = (frag - 0.5) * 0.5;
        let center = (t.x.round_ties_even() as i32, t.y.round_ties_even() as i32);
        let dist_blur = smoothstep(110.0, 420.0, dist);
        let tol_near = (0.08 + 0.30 * dist_blur) * dist + 10.0;
        let tol_soft = 0.60 * dist + 110.0;
        let (mut sum_near, mut weight_near, mut sum_soft, mut weight_soft) = (Vec4::ZERO, 0.0, Vec4::ZERO, 0.0);
        let (mut occ_near, mut occ_soft, mut tent_sum) = (0.0f32, 0.0f32, 0.0f32);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let q = ((center.0 + dx).clamp(0, tex.size.0 - 1), (center.1 + dy).clamp(0, tex.size.1 - 1));
                let i = (q.1 * tex.size.0 + q.0) as usize;
                let ao = tex.ao[i];
                let off = (Vec2::new(q.0 as f32, q.1 as f32) - t).abs();
                let tent = (1.5 - off.x).max(0.0) * (1.5 - off.y).max(0.0);
                tent_sum += tent;
                if ao.y <= 0.0 || ao.y >= 59000.0 {
                    continue;
                }
                let bent = tex.bent[i];
                if bent.w <= 0.01 {
                    continue;
                }
                let gap = (ao.y - dist).abs();
                let wn = tent * (1.0 - gap / tol_near).max(0.0);
                let ws = tent * (1.0 - gap / tol_soft).max(0.0);
                let occ = (1.0 - ao.x.min(ao.z)).clamp(0.0, 1.0);
                sum_near += bent * wn;
                weight_near += wn;
                occ_near += occ * wn;
                sum_soft += bent * ws;
                weight_soft += ws;
                occ_soft += occ * ws;
            }
        }
        if weight_soft.is_nan() || weight_soft < MIN_WEIGHT {
            return shading_n;
        }
        let avg_soft = sum_soft / weight_soft;
        let avg_near = if weight_near >= MIN_WEIGHT { sum_near / weight_near } else { avg_soft };
        let vol_blend = (dist_blur * 0.85).max(1.0 - smoothstep(0.35, 0.90, weight_near / tent_sum.max(1e-4)));
        let chosen = avg_near.lerp(avg_soft, vol_blend);
        let occ_soft_avg = occ_soft / weight_soft;
        let occ_near_avg = if weight_near >= MIN_WEIGHT { occ_near / weight_near } else { occ_soft_avg };
        let occlusion = occ_near_avg + (occ_soft_avg - occ_near_avg) * vol_blend;
        let len2 = chosen.truncate().length_squared();
        if len2.is_nan() || len2 <= 1e-4 {
            return shading_n;
        }
        let bent_dir = chosen.truncate() / len2.sqrt();
        let edge_conf = smoothstep(MIN_WEIGHT, 0.12, weight_soft);
        let conf = chosen.w.clamp(0.0, 1.0) * edge_conf;
        let align = smoothstep(-0.15, 0.35, bent_dir.dot(shading_n));
        let pull = if occlusion_weight { 0.65 * conf * align * occlusion } else { 0.65 * conf * align };
        if pull.is_nan() || pull <= 0.0 {
            return shading_n;
        }
        let blended = shading_n.lerp(bent_dir, pull);
        let b_len2 = blended.length_squared();
        if b_len2 > 1e-5 { blended / b_len2.sqrt() } else { shading_n }
    }

    /// The WESL's bent-normal pull is the occlusion-weighted one the mirror follows (#6076
    /// review): the occlusion from the larger of the texel's local (.r) and sky (.b)
    /// occlusion, upsampled with the bent normal's weights, and no blend at zero pull.
    #[test]
    fn the_bent_normal_pull_is_weighted_by_the_occlusion_in_the_wesl() {
        let wesl = wesl();
        let start = wesl.find("fn nvf_physical_bent_normal(").expect("nvf_physical_bent_normal");
        let body = &wesl[start..];
        let body = &body[..body.find("\n}\n").expect("its end")];
        for line in [
            "let occ = clamp(1.0 - min(ao_texel.r, ao_texel.b), 0.0, 1.0);",
            "occ_near += occ * wn;",
            "occ_soft += occ * ws;",
            "let occlusion = occ_near_avg + (occ_soft_avg - occ_near_avg) * vol_blend;",
            "let pull = 0.65 * conf * align * occlusion;",
            "if !(pull > 0.0) {\n        return shading_n;\n    }\n    let blended = mix(shading_n, bent_dir, pull);",
        ] {
            assert!(body.contains(line), "{line}");
        }
        assert_eq!(body.matches("textureLoad(nvf_ao_texture").count(), 1, "no new read of the occlusion texture");
        assert!(!body.contains("0.65 * conf * align)"), "the unweighted pull is gone");
    }

    /// Physical lighting's uniform with the bent normal's channels on.
    fn physical_uniform() -> AmbientOcclusionLightingUniform {
        uniform().with_physical(true)
    }

    /// A tilted normal-mapped normal and a bent normal pointing up: the two the tests blend.
    fn shading_and_bent() -> (Vec3, Vec4) {
        (Vec3::new(0.3, 0.9, 0.1).normalize(), Vec4::new(0.0, 1.0, 0.0, 1.0))
    }

    /// #6076 review: on an open surface (local and sky occlusion both 1) the shading normal,
    /// and so its normal map, is kept bit for bit, however confident the bent normal is.
    #[test]
    fn an_open_surface_keeps_its_shading_normal_bit_for_bit() {
        let (n, bent) = shading_and_bent();
        let tex = BentTexels::plane(8, 6, Vec4::new(1.0, 500.0, 1.0, 1.0), bent);
        for frag in [Vec2::new(4.5, 4.5), Vec2::new(5.5, 4.5), Vec2::new(5.5, 5.5), Vec2::new(0.5, 0.5), Vec2::new(15.5, 11.5)] {
            for dist in [60.0, 500.0, 2000.0] {
                let got = bent_normal(&tex, frag, dist, n, &physical_uniform(), true);
                assert_eq!(got.to_array().map(f32::to_bits), n.to_array().map(f32::to_bits), "{frag} {dist}");
            }
        }
        // Before the weight the same surface was pulled toward the bent normal.
        let old = bent_normal(&tex, Vec2::new(5.5, 5.5), 500.0, n, &physical_uniform(), false);
        assert!(old.dot(Vec3::Y) > n.dot(Vec3::Y) + 0.01, "{old}");
    }

    /// Fully occluded texels (either channel closed) give exactly the old pull; half
    /// occluded ones a pull in between.
    #[test]
    fn an_occluded_surface_takes_the_full_pull_and_a_half_one_less() {
        let (n, bent) = shading_and_bent();
        let u = physical_uniform();
        let frag = Vec2::new(5.5, 5.5);
        for ao in [Vec4::new(0.0, 500.0, 1.0, 1.0), Vec4::new(1.0, 500.0, 0.0, 1.0), Vec4::new(0.0, 500.0, 0.0, 1.0)] {
            let tex = BentTexels::plane(8, 6, ao, bent);
            let got = bent_normal(&tex, frag, 500.0, n, &u, true);
            let old = bent_normal(&tex, frag, 500.0, n, &u, false);
            assert_eq!(got.to_array().map(f32::to_bits), old.to_array().map(f32::to_bits), "{ao}");
            assert!(got.dot(Vec3::Y) > n.dot(Vec3::Y) + 0.01, "{ao}: {got}");
        }
        let full = bent_normal(&BentTexels::plane(8, 6, Vec4::new(0.0, 500.0, 1.0, 1.0), bent), frag, 500.0, n, &u, true);
        let half = bent_normal(&BentTexels::plane(8, 6, Vec4::new(0.5, 500.0, 0.8, 1.0), bent), frag, 500.0, n, &u, true);
        let (up_n, up_half, up_full) = (n.dot(Vec3::Y), half.dot(Vec3::Y), full.dot(Vec3::Y));
        assert!(up_n < up_half && up_half < up_full, "{up_n} {up_half} {up_full}");
        // Without Physical lighting's channels nothing bends.
        assert_eq!(bent_normal(&BentTexels::plane(8, 6, Vec4::new(0.0, 500.0, 0.0, 1.0), bent), frag, 500.0, n, &uniform(), true), n);
    }

    #[test]
    fn primary_key_contact_shadow_uses_flag_bit_not_index_zero() {
        let types = vendored("mesh_view_types.wesl");
        let light_rs = vendored("light.rs");
        assert!(types.contains("const DIRECTIONAL_LIGHT_FLAGS_NVF_PRIMARY_KEY_BIT: u32"), "WGSL primary key flag defined");
        assert!(types.contains("= 1u << 5u;"), "WGSL primary key flag is bit 5");
        assert!(light_rs.contains("const NVF_PRIMARY_KEY") && light_rs.contains("= 1 << 5;"), "Rust bitflag matches bit 5");
        let physical = crate::lights::hook_text::physical();
        let contact = &physical[physical.find("// NVForever sun contact shadow").expect("the physical contact shadow")..];
        let contact = &contact[..contact.find("shadow *= nvf_sun_contact;").expect("its product")];
        assert!(contact.contains("DIRECTIONAL_LIGHT_FLAGS_NVF_PRIMARY_KEY_BIT"));
        assert!(!contact.contains("i == 0u"));
    }
}
