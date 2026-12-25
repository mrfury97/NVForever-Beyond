//! The game's distance fog (docs/spec-notes/world.md §6 "Fog power"). Weathers and
//! interior lighting store a fog near, far and power; Bevy's distance fog has no curve
//! with a power. [`FogPlugin`] gives Bevy's fog shader (`bevy_pbr::fog`, which every
//! world shader reaches through `main_pass_post_lighting_processing`: NIF materials,
//! terrain, trees, grass, water) a curve of the game's kind, the share of fog colour
//! being ((distance − near) / (far − near))^power, clamped to 0..1 [hypothesis, fitted
//! to Dead Money's frames]; indoors the curve is a straight line whatever power the cell
//! stores ([`interior_power`], #5330). It takes the place of Bevy's atmospheric fog, which nothing
//! here uses: [`falloff`] packs near, far and power where that fog keeps its extinction.

use crate::sky::SkyState;
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use bevy::shader::Shader;
use std::sync::atomic::{AtomicBool, Ordering};

/// The embedded asset path under which bevy_pbr registers `bevy_pbr::fog`.
const PBR_FOG: &str = "embedded://bevy_pbr/render/fog.wesl";

/// Bevy's atmospheric fog factors [observed: bevy_pbr 0.20.1 `fog.wesl`].
const BEVY_ATMOSPHERIC: &str = "    let extinction_factor = 1.0 - 1.0 / exp(distance * fog_params.be);
    let inscattering_factor = 1.0 - 1.0 / exp(distance * fog_params.bi);
    return vec4<f32>(
        input_color.rgb * (1.0 - extinction_factor * fog_color.a)
            + fog_color.rgb * inscattering_factor * fog_color.a,
        input_color.a
    );";

/// The game's fog: near, far and power in `be` (the atmospheric fog's extinction). With
/// `bi.x` 1 the colour is blended in display values (gamma 2.2), else in linear light.
/// Outdoors the desert haze (haze.rs, an enhanced-look switch) arrives as `scattering`
/// (x its share, y its sun weight; Bevy's own use of the argument needs a directional light
/// alpha above 0, which is never set): the two are blended once, as transmittances, the
/// haze seen through the weather's fog. Without haze (`scattering.x` 0) the old two lines
/// run unchanged [design, #2675]. The aerial perspective (aerial.rs, an enhanced-look switch)
/// comes first: only when aerial.rs `nvf_aerial` resolved this fragment's in-scatter colour
/// into the uniform's copy (`nvf_params[0]`, display values, alpha -2, which the CPU never
/// writes (its lobe strength is within -1..1); `nvf_params[1].rgb` the channel weights,
/// `nvf_params[2]` the sun colour in display values and the sun lobe's weight) the weather's
/// share becomes one per channel, 1 - (1 - fog)^w, still one blend with the haze over it, and
/// the sun lobe moves the finished pixel (linear light) toward the same blend with the sun
/// colour as the in-scatter colour, by the lobe's weight times their luminance contrast, so
/// it only ever brightens the pixel shown; otherwise the lines below run as before
/// [design, #2993].
const GAME_FOG: &str = "    let fog_t = clamp((distance - fog_params.be.x) / max(fog_params.be.y - fog_params.be.x, 1.0), 0.0, 1.0);
    let fog_share = select(0.0, pow(select(1.0, fog_t, fog_t > 0.0), max(fog_params.be.z, 1e-6)), fog_t > 0.0) * fog_color.a;
    if fog_params.bi.x > 0.5 {
        let linear_hdr = fog_params.bi.x > 1.5;
        if fog_params.nvf_params[0].w < -1.5 {
            // NVForever aerial perspective (aerial.rs): per-channel shares, the in-scatter colour,
            // the sun lobe on the finished pixel. When bi.x > 1.5 (physical-pbr), blend directly in
            // linear HDR radiance; otherwise in pow(1/2.2) display values.
            let kept = 1.0 - clamp(fog_share, 0.0, 1.0);
            var air_share = vec3<f32>(1.0);
            if kept > 0.0 {
                air_share = vec3<f32>(1.0) - pow(vec3<f32>(kept), max(fog_params.nvf_params[1].rgb, vec3<f32>(0.0)));
            }
            let air = fog_params.nvf_params[0].rgb;
            let sun = fog_params.nvf_params[2].rgb;
            var veil_share = air_share;
            var veil = air;
            var sun_veil = sun;
            if scattering.x > 0.0 && fog_params.directional_light_color.a <= 0.0 {
                let haze_share = clamp(scattering.x, 0.0, 1.0);
                let haze_colour = max(mix(fog_color.rgb, fog_params.directional_light_color.rgb, clamp(scattering.y, 0.0, 1.0)), vec3<f32>(0.0));
                veil_share = vec3<f32>(1.0) - (vec3<f32>(1.0) - air_share) * (1.0 - haze_share);
                let haze_enc = select(pow(haze_colour, vec3<f32>(1.0 / 2.2)), haze_colour, linear_hdr);
                let haze_part = haze_enc * (haze_share * (vec3<f32>(1.0) - air_share));
                veil = (air * air_share + haze_part) / max(veil_share, vec3<f32>(1e-6));
                sun_veil = (sun * air_share + haze_part) / max(veil_share, vec3<f32>(1e-6));
            }
            let inp = max(input_color.rgb, vec3<f32>(0.0));
            let shown = select(pow(inp, vec3<f32>(1.0 / 2.2)), inp, linear_hdr);
            let mixed = mix(shown, veil, veil_share);
            var aerial = select(pow(mixed, vec3<f32>(2.2)), mixed, linear_hdr);
            let lobe_weight = fog_params.nvf_params[2].w;
            if lobe_weight > 0.0 {
                let toward_mixed = mix(shown, sun_veil, veil_share);
                let toward = select(pow(toward_mixed, vec3<f32>(2.2)), toward_mixed, linear_hdr);
                let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
                let toward_luma = dot(toward, luma);
                let brightening = clamp((toward_luma - dot(aerial, luma)) / max(toward_luma, 1e-4), 0.0, 1.0);
                aerial = mix(aerial, toward, clamp(lobe_weight * brightening, 0.0, 1.0));
            }
            return vec4<f32>(aerial, input_color.a);
        }
        if scattering.x > 0.0 && fog_params.directional_light_color.a <= 0.0 {
            // NVForever desert haze (haze.rs): total share 1 - (1 - fog)(1 - haze), one blend.
            let haze_share = clamp(scattering.x, 0.0, 1.0);
            let haze_colour = max(mix(fog_color.rgb, fog_params.directional_light_color.rgb, clamp(scattering.y, 0.0, 1.0)), vec3<f32>(0.0));
            let veil_share = 1.0 - (1.0 - fog_share) * (1.0 - haze_share);
            if linear_hdr {
                let fog_c = max(fog_color.rgb, vec3<f32>(0.0));
                let veil = (fog_c * fog_share + haze_colour * (haze_share * (1.0 - fog_share))) / max(veil_share, 1e-6);
                return vec4<f32>(mix(input_color.rgb, veil, veil_share), input_color.a);
            }
            let veil = (pow(max(fog_color.rgb, vec3(0.0)), vec3(1.0 / 2.2)) * fog_share + pow(haze_colour, vec3(1.0 / 2.2)) * (haze_share * (1.0 - fog_share))) / max(veil_share, 1e-6);
            let hazy = mix(pow(max(input_color.rgb, vec3(0.0)), vec3(1.0 / 2.2)), veil, veil_share);
            return vec4<f32>(pow(hazy, vec3(2.2)), input_color.a);
        }
        if linear_hdr {
            return vec4<f32>(mix(input_color.rgb, fog_color.rgb, fog_share), input_color.a);
        }
        let shown = mix(pow(max(input_color.rgb, vec3(0.0)), vec3(1.0 / 2.2)), pow(max(fog_color.rgb, vec3(0.0)), vec3(1.0 / 2.2)), fog_share);
        return vec4<f32>(pow(shown, vec3(2.2)), input_color.a);
    }
    return vec4<f32>(mix(input_color.rgb, fog_color.rgb, fog_share), input_color.a);";

/// Set once the patched shader is in place; until then (or if Bevy's shader changed)
/// [`falloff`] gives Bevy's linear fog.
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Whether the game's fog curve is in place (the fog uniform then carries its numbers and
/// the desert haze's, haze.rs).
pub fn installed() -> bool {
    INSTALLED.load(Ordering::Relaxed)
}

/// The systems that write into the main camera's fog after the sky does (haze.rs, aerial.rs):
/// the cameras that copy that fog (the 3D scope's lens) run after them.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FogWriters;

/// Live outdoor fog tuning (default 1.0, 1.0 leaves every distance and curve untouched).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct FogTuning {
    pub density_scale: f32,
    pub power_scale: f32,
}

impl Default for FogTuning {
    fn default() -> Self {
        Self { density_scale: 1.0, power_scale: 1.0 }
    }
}

pub struct FogPlugin;

impl Plugin for FogPlugin {
    fn build(&self, app: &mut App) {
        let handle: Handle<Shader> = app.world().resource::<AssetServer>().load(PBR_FOG);
        app.init_resource::<FogTuning>()
            .insert_resource(FogShader { handle, patched: false })
            .add_systems(PreUpdate, patch_fog);
    }
}

#[derive(Resource)]
struct FogShader {
    handle: Handle<Shader>,
    patched: bool,
}

/// Once bevy_pbr's fog shader has loaded, swap its atmospheric fog for the game's curve.
/// Pipelines that already use it are rebuilt; the sky system is told to set the fog again.
fn patch_fog(mut state: ResMut<FogShader>, mut shaders: ResMut<Assets<Shader>>, sky: Option<ResMut<crate::sky::SkyState>>) {
    if state.patched {
        return;
    }
    let Some(shader) = shaders.get(&state.handle) else { return };
    state.patched = true;
    let bevy::shader::Source::Wesl(source) = &shader.source else {
        warn!("{PBR_FOG}: not WESL; the fog stays linear");
        return;
    };
    let source = crate::lights::unix_lines(source);
    if !source.contains(BEVY_ATMOSPHERIC) {
        warn!("{PBR_FOG}: atmospheric fog not found (Bevy changed?); the fog stays linear");
        return;
    }
    let patched = with_source(shader, source.replace(BEVY_ATMOSPHERIC, GAME_FOG));
    let _ = shaders.insert(&state.handle, patched);
    INSTALLED.store(true, Ordering::Relaxed);
    if let Some(mut sky) = sky {
        sky.refresh();
    }
    info!("fog: the game's fog curve installed");
}

/// `shader` with its source replaced by `source` (a patched copy of it): the import
/// path, the imports and the shader defs stay, since the patches add no imports.
pub fn with_source(shader: &Shader, source: String) -> Shader {
    let mut out = shader.clone();
    out.source = bevy::shader::Source::Wesl(source.into());
    out
}

/// The fog falloff for a near, far and power (a power not above 0 is 1, linear); with
/// `display` the fog colour is blended in display values (outdoors), else in linear
/// light (indoors) [hypothesis, fitted: world.md §6 "Fog power"]. `emissive_scale` rides
/// along for the NIF material shader (`view_emissive_scale`, world.md §6 "Emissive
/// mult"): the fog is the one per-view value the world shaders all read.
pub fn falloff(near: f32, far: f32, power: f32, display: bool, emissive_scale: f32) -> FogFalloff {
    let far = far.max(near + 1.0);
    let power = if power > 0.0 { power } else { 1.0 };
    if INSTALLED.load(Ordering::Relaxed) {
        FogFalloff::Atmospheric { extinction: Vec3::new(near, far, power), inscattering: Vec3::new(if display { 1.0 } else { 0.0 }, emissive_scale.max(0.0), 0.0) }
    } else {
        FogFalloff::Linear { start: near, end: far }
    }
}

/// Convert an FNV display-space fog power into an equivalent smooth linear-HDR exponent.
/// FNV weathers store `power < 1` (e.g. 0.40, 0.51) authored for gamma-2.2 display-space
/// blending, where dark surfaces scale linearly as `f^2.2 = t^(2.2 * power)`. In linear HDR
/// blending, raw `t^p` with `p < 1` has infinite derivative at `distance = fog_near`, creating
/// a hard curved fog wall across dark hillsides. Flooring at `1.35` guarantees C1-smooth onset
/// at `fog_near` while matching display-space fog density at mid/far distances.
pub fn linear_hdr_power(power: f32) -> f32 {
    let p = if power.is_finite() && power > 0.0 { power } else { 1.0 };
    (p * 2.2).clamp(1.35, p.max(1.8))
}

/// Outdoor fog falloff in linear HDR radiance (`bi.x = 2.0`), used under Physical lighting
/// so distance fog, desert haze, aerial perspective and volumetric light blend in linear
/// Beer-Lambert light with a smooth C1 onset at `near`.
pub fn falloff_hdr(near: f32, far: f32, power: f32, emissive_scale: f32) -> FogFalloff {
    let far = far.max(near + 1.0);
    let power = linear_hdr_power(power);
    if INSTALLED.load(Ordering::Relaxed) {
        FogFalloff::Atmospheric { extinction: Vec3::new(near, far, power), inscattering: Vec3::new(2.0, emissive_scale.max(0.0), 0.0) }
    } else {
        FogFalloff::Linear { start: near, end: far }
    }
}

/// The power the interior fog's curve takes for a cell's stored fog power (XCLL, or its
/// lighting template's): 1, a straight line from near to far, whatever is stored
/// [hypothesis, #5330; world.md §6 "Fog power"]. The power curve was fitted on exterior
/// frames only (Dead Money's Villa, the Mojave); no interior with a power other than 1 was
/// compared with the original, and the first one seen, Calvert Mansion (DLC04Mansion01:
/// 0..3,000, power 0.5), drew a third of its brown fog on walls 300 units away where the
/// original shows far less. The stored power stays readable (GetInteriorLightingTraitNumeric)
/// and in the log; only the drawn curve ignores it.
/// Contested rule, docs/handoff/contested-rules.md (#7902): change it only with newer evidence there.
/// contested-rule: interior-fog-power [observed: #5330, NVForever's Calvert Mansion against a tester's account of the original] [hypothesis: a straight line indoors; the power curve was fitted outdoors only]
pub fn interior_power(_stored: f32) -> f32 {
    1.0
}

/// The share of fog colour at `distance`, as the patched shader computes it.
pub fn share(near: f32, far: f32, power: f32, distance: f32) -> f32 {
    let power = if power > 0.0 { power } else { 1.0 };
    power_step(span_t(near, far, distance), power)
}

/// The normalised distance at `distance` on a fog from `near` to `far`, as [`GAME_FOG`]'s
/// `fog_t`: (distance − near) / max(far − near, 1), clamped to 0..1 [documented: `GAME_FOG`
/// above]. A value that is not a number stays one (`f32::clamp` keeps NaN, as inf / inf
/// gives): what that means is each reader's own guard (heat_haze.rs reads it as thick fog,
/// [`power_step`] as none).
pub fn span_t(near: f32, far: f32, distance: f32) -> f32 {
    ((distance - near) / (far - near).max(1.0)).clamp(0.0, 1.0)
}

/// The curve's step for a normalised distance `t` ([`span_t`]): t^power above 0, else 0 (a
/// NaN t too). The power is taken as given; each reader guards it first ([`share`]: a power
/// not above 0 is 1).
pub fn power_step(t: f32, power: f32) -> f32 {
    if t > 0.0 { t.powf(power) } else { 0.0 }
}

/// A fog curve in game units: near, far and power as [`falloff`] packs them, and strength,
/// the fog colour's alpha. The share of fog colour at a distance is [`power_step`] of
/// [`span_t`], times the strength [documented: `GAME_FOG` above]. The one curve type of the
/// CPU readers (#6469, slice D1): medium_air.rs's `AirFog` is this type. Each reader keeps
/// its own guards around the shared steps, bit for bit as before [design, #6469;
/// docs/design/graphics-enhanced.md, "One fog curve on the CPU"].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogCurve {
    pub near: f32,
    pub far: f32,
    pub power: f32,
    pub strength: f32,
}

impl FogCurve {
    /// No fog: strength 0 (a camera without the game's fog or Bevy's linear one).
    pub const NONE: Self = Self { near: 0.0, far: 0.0, power: 1.0, strength: 0.0 };

    /// The normalised distance at `distance` ([`span_t`]).
    pub fn t(&self, distance: f32) -> f32 {
        span_t(self.near, self.far, distance)
    }

    /// The curve a camera's fog draws (as [`falloff`] packs it): the game's curve
    /// (`Atmospheric`: extinction near, far and power; `inscattering.x` above 0.5 the
    /// display-value blend), Bevy's linear fallback (power 1, blended in linear light),
    /// anything else [`Self::NONE`]. The strength is the colour's alpha; with the curve come
    /// the colour's linear rgb and whether the blend is in display values.
    pub fn from_distance_fog(fog: &DistanceFog) -> (Self, Vec3, bool) {
        let colour = fog.color.to_linear();
        let rgb = Vec3::new(colour.red, colour.green, colour.blue);
        let strength = colour.alpha;
        match fog.falloff {
            FogFalloff::Atmospheric { extinction, inscattering } => (Self { near: extinction.x, far: extinction.y, power: extinction.z, strength }, rgb, inscattering.x > 0.5),
            FogFalloff::Linear { start, end } => (Self { near: start, far: end, power: 1.0, strength }, rgb, false),
            _ => (Self::NONE, rgb, false),
        }
    }
}

/// The weather's fog curve as the sky hands it to the fog uniform this frame (sky.rs
/// `update_sky`), before sky.rs `apply_cell_fog_scaled` applies a visual preset's
/// `fog_density` (other than 1: the near, held at 0 or above, and the far times
/// 1 / `fog_density`, the far kept at least 1 beyond the near; at or below 1e-4, or not a
/// number: the fog cleared by an alpha of 0, the weather's near and far kept): `--fog` (near
/// and far at full strength) in place of the weather's, else [`SkyState::fog`] (the fade, the
/// scripts' SetWeatherTraitNumeric fog and a code mod's fog applied there); the power
/// [`SkyState::fog_power`] (1 under `--fog`). `None` without fog [documented: sky.rs].
/// The decode of aerial.rs, haze.rs, night_sky.rs and shafts.rs; sky.rs keeps its own two
/// copies until slice D2 (#6469).
pub fn weather_curve(sky: &SkyState) -> Option<FogCurve> {
    let (near, far, strength) = sky.fog_override.map(|(n, f)| (n, f, 1.0)).or_else(|| sky.fog())?;
    Some(FogCurve { near, far, power: sky.fog_power(), strength })
}

/// [`weather_curve`] for the readers that take the power with or without fog (aerial.rs,
/// haze.rs, night_sky.rs): near, far and strength (`None` without fog), and the power
/// [`SkyState::fog_power`] gives either way. Transitional: it exists only because those three
/// take the power when there is no fog today; slice D2 folds it into the air's description
/// (#6469). It decodes nothing itself: read the weather's fog through [`weather_curve`], never
/// a second way.
pub fn weather_parts(sky: &SkyState) -> (Option<(f32, f32, f32)>, f32) {
    match weather_curve(sky) {
        Some(c) => (Some((c.near, c.far, c.strength)), c.power),
        None => (None, sky.fog_power()),
    }
}

/// The readers give the same bits as before the one curve (#6469, slice D1).
#[cfg(test)]
#[path = "fog_parity_tests.rs"]
mod parity_tests;

/// The vendored bevy_pbr `fog.wesl` with [`GAME_FOG`] in place, as [`patch_fog`] makes it
/// (for the shader tests here and in haze.rs).
#[cfg(test)]
pub(crate) fn patched_vendored_fog() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bevy_pbr/src/render/fog.wesl");
    let source = crate::lights::unix_lines(&std::fs::read_to_string(path).expect("vendored fog.wesl"));
    assert_eq!(source.matches(BEVY_ATMOSPHERIC).count(), 1, "the atmospheric fog's body, once");
    source.replace(BEVY_ATMOSPHERIC, GAME_FOG)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_fog_replaces_bevys_atmospheric_fog_once() {
        let patched = patched_vendored_fog();
        assert_eq!(patched.matches("let fog_share = ").count(), 1);
        assert!(!patched.contains("extinction_factor"));
        // The haze's branch comes first and the old display-value lines stay as they were.
        let haze = patched.find("if scattering.x > 0.0").expect("the haze branch");
        let old = patched.find("        let shown = mix(pow(max(input_color.rgb, vec3(0.0)), vec3(1.0 / 2.2)), pow(max(fog_color.rgb, vec3(0.0)), vec3(1.0 / 2.2)), fog_share);").expect("the old blend");
        assert!(haze < old);
    }

    #[test]
    fn share_follows_the_power() {
        // NVDLC01VillaWeather: 0..75,000, power 0.35: a wall 1,000 units away 22 % fogged.
        assert!((share(0.0, 75_000.0, 0.35, 1_000.0) - 0.22).abs() < 0.01);
        // Power 1 is Bevy's linear fog.
        assert!((share(1_000.0, 5_000.0, 1.0, 2_000.0) - 0.25).abs() < 1e-6);
        assert_eq!(share(350.0, 15_000.0, 0.21, 100.0), 0.0);
        assert_eq!(share(0.0, 100.0, 0.5, 1e6), 1.0);
    }

    #[test]
    fn linear_hdr_power_eliminates_infinite_slope_at_fog_near() {
        // Every FNV weather power maps to > 1.0 so d/dt (t^p) = 0 at distance == fog_near.
        for p in [0.0, -1.0, f32::NAN, 0.21, 0.35, 0.40, 0.51, 0.60, 0.80, 1.0, 2.5] {
            let lp = linear_hdr_power(p);
            assert!(lp.is_finite() && lp >= 1.35, "power {p} -> {lp}");
        }
        assert!((linear_hdr_power(0.40) - 1.35).abs() < 1e-6);
        assert!((linear_hdr_power(1.00) - 1.80).abs() < 1e-6);
        assert!((linear_hdr_power(2.50) - 2.50).abs() < 1e-6);
        // WastelandClear2 (3000..170000, p=0.40): smooth near fog_near instead of jumping to 5%+ in 100u.
        let lp = linear_hdr_power(0.40);
        assert!(share(3000.0, 170_000.0, lp, 3100.0) < 0.001);
        assert!(share(3000.0, 170_000.0, lp, 3500.0) < 0.002);
    }

    /// #5330: indoors the stored fog power does not shape the curve. A made-up interior of
    /// the kind seen (fog 0..2,000, power 0.5): a wall 200 units away takes a tenth of the fog
    /// colour, not a third; powers above 1 are a straight line too.
    /// Contested rule, docs/handoff/contested-rules.md (#7902): change it only with newer evidence there.
    /// contested-rule: interior-fog-power [observed: #5330, NVForever's Calvert Mansion against a tester's account of the original] [hypothesis: a straight line indoors; the power curve was fitted outdoors only]
    #[test]
    fn interior_fog_is_a_straight_line_whatever_the_stored_power() {
        for stored in [0.5, 0.6, 1.0, 1.5, 2.0, 0.0, -1.0] {
            assert_eq!(interior_power(stored), 1.0, "stored power {stored}");
        }
        let room = |d: f32| share(0.0, 2_000.0, interior_power(0.5), d);
        assert!((room(200.0) - 0.1).abs() < 1e-6);
        assert!((room(1_000.0) - 0.5).abs() < 1e-6);
        assert_eq!(room(2_000.0), 1.0);
        // The curve as it was drawn before: about a third of the fog at 200 units.
        assert!((share(0.0, 2_000.0, 0.5, 200.0) - 0.316).abs() < 0.001);
    }
}
