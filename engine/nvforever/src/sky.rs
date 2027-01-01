//! Sky, sun, ambient light and fog from the worldspace's climate and weather at a time of
//! day (fnv_world::sky; hypotheses listed there, in docs/spec-notes/world.md §6 and in
//! docs/design/layer3.md).
//!
//! The sky is the game's own sky meshes around the camera [observed: `meshes\sky\`]:
//! - `atmosphere.nif`, a dome coloured by the weather's horizon, sky-lower and sky-upper
//!   colours, weighted by its vertex colours' red, green and blue, mixed as display (sRGB)
//!   values (`dome_color`) [observed 2026-11-16 against the original's dome at five
//!   elevations, docs/spec-notes/world.md §6 "Dome weights"].
//! - `clouds.nif`, four cloud shapes whose vertex alpha fades them towards the horizon.
//!   The weather's cloud layers 0-3 (WTHR DNAM, CNAM, ANAM, BNAM textures and PNAM
//!   colours) go on the four shapes in file order [hypothesis: layer 0 is the top dome,
//!   which the night weather fills with a starfield; layer 3 the low dome, which the
//!   clear day weather fills with `NVCloudlight.dds`].
//! - The sun: the climate's sun texture and glare texture spread over angular squares
//!   around the sun, coloured by the weather's "sun" colour and drawn into the dome (the
//!   disc, behind the clouds) and the clouds (the glare) by sky.wesl [hypothesis, fitted].
//! - The climate's night-sky model (CLMT MODL, `Sky\Stars.nif`, additive at
//!   `STAR_STRENGTH`, weighted by the star texture's alpha where its shader flags set
//!   Alpha_Texture),
//!   coloured by the weather's "stars" colour and faded in as the sun sinks from 0° to
//!   −12° (sunset to full dark) [hypothesis: the stars colour is white by day, so the
//!   weather alone does not hide them].
//! - A moon disc opposite the sun (where the night light comes from), textured
//!   `sky\masser_<phase>.dds` by the climate's phase length and the days passed, faded in
//!   as the sun goes from +5° to −6° [hypothesis].
//!
//! Every sky part uses `SkyMaterial` (sky.wesl): its colour is a display value, mapped
//! through the inverse of the camera's tonemapper so the image-space grade sees the
//! weather's colours as the game's grade does, scaled by the image space's "LUM Ramp No
//! Tex" (`SkyLight`, `SkyState::sky_scale`) [hypothesis, fitted to two worldspaces].
//!
//! Without those meshes the sky falls back to a sphere. The sun lights the world as a
//! directional light (colour "sunlight"), optionally with cascaded shadow maps. Ambient
//! light uses "ambient", fog "fog" with the weather's day/night distances; an unset range
//! (far not beyond near) takes the other one, and a weather with neither has no fog
//! [hypothesis, world.md §6].

use fnv_extender::traits::*;
use crate::fly::FlyCam;
use crate::world::{game_to_bevy, WorldData};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder, NotShadowCaster, NotShadowReceiver};
use bevy::math::Affine2;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::pbr::{DistanceFog, ExtendedMaterial, FogFalloff, MaterialExtension};
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use bevy::prelude::*;
use fnv_nif::scene::{mesh_data, scene_objects, Decoded};
use fnv_nif::NifFile;
use fnv_world::imagespace::{adapter, cinematic_at, image_space, weather_adapters, Adapter, Cinematic};
use std::collections::HashMap;
use fnv_world::sky::{
    climate, default_weather, eligible, global_value, moon_phase, roll, roll_due, smoothstep, sun_direction, weather, Climate, ColorType,
    RegionWeather, Weather, WeatherChoice, MOON_PHASES,
};
use nvf_assets::{GameData, TextureCache};
use std::f32::consts::PI;

#[path = "sky_ini.rs"]
pub mod ini;
pub use ini::{CloudUpgradeConfig, MoonlightConfig, CLOUD_UPGRADE_INI_PATH, MOONLIGHT_INI_PATH};

/// Dome radius in Bevy units (inside the camera's far plane).
const DOME_RADIUS: f32 = 350_000.0;
/// Radius of the game's sky meshes [observed: atmosphere.nif and clouds.nif span about
/// ±500 units horizontally].
const NIF_SKY_RADIUS: f32 = 500.0;
/// The atmosphere dome is flat: about 500 units across but only 250 high [observed], so
/// sky objects stay within half the dome radius to remain in front of it overhead.
const SKY_INNER: f32 = 0.5 * DOME_RADIUS;
/// Depth beyond this distance from the camera (game units) is the sky dome's (it is opaque
/// and in the depth prepass); nothing of the world is drawn this far (sun shafts,
/// `shafts.rs`).
pub const SKY_DEPTH_FROM: f32 = 0.9 * SKY_INNER;
/// Distance of the sun and moon discs and the sun's size [hypothesis: about 4 degrees
/// across].
pub(crate) const SUN_DISTANCE: f32 = 0.8 * SKY_INNER;
const SUN_SIZE: f32 = 0.07 * SUN_DISTANCE;
/// Angular size (full width, degrees) over which the sun texture is spread around the
/// sun and the factor on its colour, and the same for the glare texture [hypothesis,
/// fitted to the sun and its glow in screenshots of the original game,
/// docs/spec-notes/world.md §6 "Sun and glare"].
const SUN_SIZE_DEG: f32 = 20.0;
const SUN_STRENGTH: f32 = 1.8;
const GLARE_SIZE_DEG: f32 = 130.0;
const GLARE_STRENGTH: f32 = 0.12;
// Angular footprints of the same climate textures in clear daytime volume skies [design].
const FAIR_SUN_SIZE_DEG: f32 = 11.0;
const FAIR_GLARE_SIZE_DEG: f32 = 100.0;
const FAIR_GLARE_GAIN: f32 = 0.75;
// The sun there [design; judged by eye from stills and a play test, 2026-11-24]: the sun texture's
// halo widens to the plain sky's size as the sun sinks between these elevations (degrees), its
// bright middle, 16 of 512 texels across, is drawn as a disc this wide (degrees; the texture's
// own is 0.34 at 11), and the rest of the texture is dimmed by this factor so the disc shows
// against it.
const FAIR_SUN_LOW_FROM: f32 = 32.0;
const FAIR_SUN_LOW_TO: f32 = 14.0;
const FAIR_DISC_DEG: f32 = 1.5;
const FAIR_HALO: f32 = 0.6;

/// The sun over the fair volume sky [design]: the constants above, or what the debug aid
/// `NVF_PLAY_DEBUG_FAIR_SUN` says instead (pictures only): `size=<deg>,glare=<deg>,gain=<x>` for
/// the high sun and, where `from` is above `to`, `lowsize=`, `lowglare=`, `lowgain=` for a sun at
/// or below `to` degrees of elevation, eased in from `from` degrees; `disc=<deg>` (0: the
/// texture's own) and `halo=<x>`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FairSun {
    high: [f32; 3],
    low: [f32; 3],
    from: f32,
    to: f32,
    /// The bright middle's width in degrees, 0 for the texture's own; and the factor on the
    /// sun texture outside it.
    disc: f32,
    halo: f32,
}

/// Radius of the bright middle of the game's sun texture, in uv: it ends 8 texels from the
/// centre of 512 [observed, 2026-11-24: `textures\sky\sun.dds` of the Steam game's `Fallout -
/// Textures2.bsa`, extracted with `fnvtool bsa extract` and decoded, the mean of alpha over rings of one
/// texel around the centre: 255 to 4 texels, 135 at 8, 109 at 12, falling to 0 at 252].
const SUN_MIDDLE_UV: f32 = 8.0 / 512.0;

impl FairSun {
    const DEFAULT: FairSun = {
        let v = [FAIR_SUN_SIZE_DEG, FAIR_GLARE_SIZE_DEG, FAIR_GLARE_GAIN];
        FairSun { high: v, low: [SUN_SIZE_DEG, v[1], v[2]], from: FAIR_SUN_LOW_FROM, to: FAIR_SUN_LOW_TO, disc: FAIR_DISC_DEG, halo: FAIR_HALO }
    };

    /// The aid's value; a key it does not name, or one that is no finite number, keeps its
    /// default (the low glare the high one's value).
    #[cfg(any(test, debug_assertions, feature = "dev-aids"))]
    fn parse(text: &str) -> FairSun {
        let mut f = Self::DEFAULT;
        let mut low = [None; 3];
        for part in text.split(',') {
            let Some((k, v)) = part.split_once('=') else { continue };
            let Some(v) = v.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0) else { continue };
            match k.trim() {
                "size" => f.high[0] = v.clamp(1.0, 90.0),
                "glare" => f.high[1] = v.clamp(1.0, 160.0),
                "gain" => f.high[2] = v.min(8.0),
                "lowsize" => low[0] = Some(v.clamp(1.0, 90.0)),
                "lowglare" => low[1] = Some(v.clamp(1.0, 160.0)),
                "lowgain" => low[2] = Some(v.min(8.0)),
                "from" => f.from = v,
                "to" => f.to = v,
                "disc" => f.disc = v.min(20.0),
                "halo" => f.halo = v.min(8.0),
                _ => {}
            }
        }
        let default = [f.low[0], f.high[1], f.high[2]];
        f.low = std::array::from_fn(|i| low[i].unwrap_or(default[i]));
        f
    }

    /// [`FairSun::DEFAULT`], which a build without the developer aids (dev_aids.rs) always has.
    #[cfg(not(any(test, debug_assertions, feature = "dev-aids")))]
    #[inline]
    const fn get() -> FairSun {
        Self::DEFAULT
    }

    /// The aid, read once; its absence is [`FairSun::DEFAULT`].
    #[cfg(any(test, debug_assertions, feature = "dev-aids"))]
    fn get() -> FairSun {
        static AID: std::sync::OnceLock<FairSun> = std::sync::OnceLock::new();
        *AID.get_or_init(|| {
            let Some(text) = crate::dev_aids::var("NVF_PLAY_DEBUG_FAIR_SUN") else { return Self::DEFAULT };
            let f = Self::parse(&text);
            info!("sky: fair sun aid: {f:?}");
            f
        })
    }

    /// [`SkyLight::disc`] for a sun texture spread over `size` degrees, the disc drawn at
    /// `weight` (0..=1).
    fn disc_light(&self, size: f32, weight: f32) -> Vec4 {
        if self.disc <= 0.0 || weight <= 0.0 {
            return Vec4::ZERO;
        }
        // The texture lies on a plane facing the sun (sky.wesl `sun_texel`), hence the tangents.
        let half_tan = |deg: f32| (deg / 2.0).to_radians().tan();
        let k = 1.0 + (half_tan(self.disc) / (2.0 * SUN_MIDDLE_UV * half_tan(size)) - 1.0) * weight;
        Vec4::new(k.clamp(1.001, 0.2 / SUN_MIDDLE_UV), SUN_MIDDLE_UV, 1.0 + (self.halo - 1.0) * weight, 0.0)
    }

    /// Size and glare size (degrees) and glare gain at a sun elevation (degrees).
    fn at(&self, elevation: f32) -> [f32; 3] {
        let low = if self.from > self.to { 1.0 - smoothstep(self.to, self.from, elevation) } else { 0.0 };
        std::array::from_fn(|i| self.high[i] + (self.low[i] - self.high[i]) * low)
    }
}
/// Moon quad size at SUN_DISTANCE; the disc fills about 30% of the masser textures
/// [observed], so this draws it about 3.6 degrees across [tuned by eye].
const MOON_SIZE: f32 = 2.4 * SUN_SIZE;
/// Sun elevations (degrees) over which the stars and the moon fade in [hypothesis].
const STARS_FADE: (f32, f32) = (0.0, -12.0);
const MOON_FADE: (f32, f32) = (5.0, -6.0);
/// The moon disc is hidden while its direction's height (Bevy y) is below this
/// (`update_night_sky`; night_sky.rs follows the same rule).
pub(crate) const MOON_HIDDEN_Y: f32 = -0.1;
/// The weather's (or the interior's) direct and ambient light in display values, as the
/// display-value lighting gives them to the `Sun` light and `GlobalAmbientLight`: published by
/// [`update_sky`] where it writes those lights, under both lighting modes
/// ([`SkyState::display_lights`]). Under display lighting each field is bit for bit the
/// light's own; under Physical lighting the sun light takes a linear colour and the physical
/// gain, these do not. The light in the air's sunlit share is taken of them
/// (medium_air_light.rs `light_share`; medium_air.rs module doc, "What scaled_share's caller
/// passes"), because the air's constants were fitted to the display values [design].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayLights {
    /// The direct light's colour (its RGB display values: `lights::display_color`).
    pub sun_color: Color,
    /// The direct light's illuminance as display lighting sets it (lux, [`sun_illuminance`]
    /// without the physical gain).
    pub sun_illuminance: f32,
    /// The ambient colour (display values, the lightning flash added: `lights::display_ambient`).
    pub ambient_color: Color,
    /// The ambient brightness (`light_unit()` times the ambient share).
    pub ambient_brightness: f32,
}

impl Default for DisplayLights {
    /// No light yet (before [`update_sky`] first ran): black, 0.
    fn default() -> Self {
        Self { sun_color: Color::BLACK, sun_illuminance: 0.0, ambient_color: Color::BLACK, ambient_brightness: 0.0 }
    }
}

/// The volumetric clouds' daylight under Physical lighting ([`SkyState::physical_cloud_light`]):
/// linear RGB, in the physical dome's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CloudDaylight {
    pub sun: [f32; 3],
    pub upper: [f32; 3],
    pub horizon: [f32; 3],
    /// The sky light the ground under the clouds takes (their light from below): the dome's
    /// mean of overhead and horizon, in place of the weather's Ambient.
    pub ground: [f32; 3],
}

/// How far south of the east-west line the sun's path runs, in radians (9°) [hypothesis,
/// fitted to the original game's sun positions; fnv_world::sky::sun_direction].
const SUN_SOUTH: f32 = 9.0 * PI / 180.0;
/// Elevation (radians) below which the directional light fades out towards the horizon.
const HORIZON_FADE: f32 = 0.1;
/// Physical PBR daytime horizon fade (radians, ~2°): atmospheric transmittance already
/// attenuates low-angle sunlight smoothly toward the horizon, so golden hour keeps full
/// directional punch down to low elevations instead of fading out at ~6°.
const PHYSICAL_HORIZON_FADE: f32 = 0.035;
/// Game hours per real second at the default TimeScale of 30 [documented: GECK wiki
/// TimeScale]: a transition-time override, given in real seconds
/// (SetWeatherTransitionTimeOverride), fades over that many game hours. A weather's own
/// transition is in game hours already (`Weather::transition_hours`).
const GAME_HOURS_PER_SECOND: f32 = 30.0 / 3600.0;
/// The default TimeScale, game seconds per real second [documented: GECK wiki TimeScale]:
/// [`SkyState::time_scale_now`] without a game's own.
pub(crate) const DEFAULT_TIME_SCALE: f32 = 30.0;
/// Real seconds a faded weather change takes on top of the weather's own
/// (`Weather::transition_hours`, which follows game time) while the archetype clouds are drawn
/// ([`Look::stretched`]; the drawn fade alone, the game's keeps the record's): a change whose
/// record asks for L seconds at the TimeScale in force (1.2 to 30 at the default 30) takes
/// L + 90 s on screen, 91 to 120 s at TimeScale 30, and
/// at TimeScale 5 (some mods) 180 s + 90 s for a Trans Delta of 255, not twelve minutes [design,
/// #5492: decided from stills of a fair-to-rain fade, 13 Dec 2026; the whole sky (colours, fog,
/// light, wind, flat layers, precipitation thresholds) and the clouds change together, so the
/// light does not dim before the clouds have gathered; the 90 s are real seconds, decided
/// 13 Dec 2026]. With the volume not drawn (Volumetric clouds off, the default) a fade keeps the
/// original's length; a script's `SetWeatherTransitionTimeOverride` is taken as given either
/// way ([`fade_length_hours`]).
pub(crate) const VOLUME_FADE_EXTRA_SECS: f32 = 90.0;
/// A step of the game clock of at least this many game hours (3 game minutes, 6 real seconds
/// at TimeScale 30, in one frame: a wait, a sleep, a fast travel) is time skipped, not watched:
/// it moves a fade at the weather's own rate, without the [`VOLUME_FADE_EXTRA_SECS`], as it did
/// before (the threshold the clouds take a time jump at, cloud_archetypes.rs
/// `GAME_TIME_JUMP_HOURS`) [design, #5492].
pub(crate) const FADE_SKIP_HOURS: f32 = 0.05;

/// The least step of the game clock that counts as time skipped at TimeScale `time_scale`:
/// [`FADE_SKIP_HOURS`] up to the default TimeScale, and above it as many game hours as 6 real
/// seconds are (0.2 at TimeScale 120), so a hitch of a second and a half at a fast TimeScale is
/// watched time, not a wait that would move a stretched fade at the record's rate (a fifth of a
/// quarter-hour fade in one frame). Never less: below the default the half-minute steps of play
/// (1/120 game hours) must stay under it [design, #5492].
pub(crate) fn fade_skip_hours(time_scale: f32) -> f32 {
    if time_scale.is_finite() && time_scale > DEFAULT_TIME_SCALE { FADE_SKIP_HOURS * time_scale / DEFAULT_TIME_SCALE } else { FADE_SKIP_HOURS }
}

/// The game hours a fade to `w` takes at TimeScale `time_scale` (game seconds per real second):
/// a script's transition time `override_secs` (SetWeatherTransitionTimeOverride, real seconds
/// at TimeScale 30) as it asked, since a mod chose that time; otherwise the weather's own, with
/// [`VOLUME_FADE_EXTRA_SECS`] turned into game hours at `time_scale` added when `stretched` (the
/// archetype clouds are drawn, [`fade_cadence`]) [design, #5492]. A TimeScale that is not a positive number adds
/// nothing (game time then does not move the fade at all).
pub(crate) fn fade_length_hours(w: &Weather, override_secs: Option<f32>, stretched: bool, time_scale: f32) -> f32 {
    match override_secs {
        Some(secs) => secs * GAME_HOURS_PER_SECOND,
        None if stretched => {
            let scale = if time_scale.is_finite() && time_scale > 0.0 { time_scale } else { 0.0 };
            w.transition_hours() + VOLUME_FADE_EXTRA_SECS * scale / 3600.0
        }
        None => w.transition_hours(),
    }
}

/// The log's words for the real time a fade of `length` game hours takes at `time_scale` (game
/// seconds per real second): its seconds, or with the game's clock stopped (TimeScale 0, which
/// the game allows) that it waits for the clock, not an infinite or not-a-number count of seconds
/// (`fade_length_hours` holds the length itself finite there) [design, #5492].
fn fade_length_words(length: f32, time_scale: f32) -> String {
    if time_scale.is_finite() && time_scale > 0.0 {
        format!("{:.1} s at TimeScale {time_scale:.0}", length * 3600.0 / time_scale)
    } else {
        "waiting while the game's clock is stopped (TimeScale not above 0)".to_string()
    }
}

/// Transparent sky parts are drawn before everything else. Bevy sorts transparent meshes
/// by view-space z plus depth bias, ascending, and that value grows towards the camera
/// [documented: bevy_core_pipeline 0.19 Transparent3d], so a large negative bias draws the
/// sky (centred on the camera) first; blended world meshes write no depth and would
/// otherwise be painted over. Within the sky, lower biases are drawn first.
pub(crate) const SKY_SORT_BIAS: f32 = -1.0e6;
/// The cloud shapes' size against the atmosphere dome's. The dome is opaque and writes
/// depth, and the blended sky parts carry [`SKY_SORT_BIAS`], which Bevy also applies as the
/// pipeline's depth bias: with reversed depth that moves a part about 14 % farther off
/// (10^6 steps of a 2^-23 mantissa, a factor 0.88 on its depth) [hypothesis from the
/// figures below]. `clouds.nif`'s low shape (100 to 320 units from the centre) and its
/// horizon shapes (411 to 445) are well inside the dome (250 to 490) and passed; its first
/// shape, `CloudDome`, is 0 to 6 % *outside* the dome (461 to 446 units at 10 degrees up,
/// 300 to 284 at 50, 250 to 250 at the top) [observed: `fnvtool nif decode`] and was never
/// drawn, at 0.97 and 0.9 of its size either. So the urban weathers' clouds (NVUrbanClear,
/// NVTheStripWeather: cloud layer 0, `NV_WastelandUpperSky2.dds`) were missing, while the
/// same texture on layer 3 (NVWastelandHazy) showed [observed 2026-11-16/17 against the
/// original in Freeside]. At 0.75 every cloud shape is under 0.8 of the dome's distance.
/// The sky is centred on the camera, so the size changes nothing else.
const CLOUD_INSET: f32 = 0.75;

/// Whether a transparent item's sort key (view distance plus depth bias, as Bevy sorts
/// them) is one of the sky's blended or additive parts ([`SKY_SORT_BIAS`]: the cloud
/// layers, the night's starfield layer, the stars, the moon): above half again the bias and
/// up to the terrain layers' band (`nif_material::sorts_first`), which leaves room for
/// every view distance in the world (the stars sit at the world's origin, the moon
/// [`SUN_DISTANCE`] out). FSR draws these into its reactive reference (fsr.rs).
pub(crate) fn sorts_with_sky(sort_key: f32) -> bool {
    sort_key > SKY_SORT_BIAS * 1.5 && sort_key <= nvf_assets::nif_material::SORT_FIRST_BIAS * 1.5
}
/// How far the sun's shadows reach when they are switched on in a run started without
/// them (game units): the default of `--shadow-distance`. With the default cascades
/// [engineering choice, 2026-10-12, owner's playtest "shadow rendering seriously affects
/// performance"]: every cascade is a pass over its casters, and at Goodsprings by day the
/// earlier 16,000 in 4 cascades took the frame from about 7.6 ms without sun shadows to
/// 19.7 ms; 8,000 in 3 takes it to about 14.4 ms (docs/design/graphics-enhanced.md §2).
/// The original casts no sun shadows from the world, so shadows ending nearer are no
/// further from its look.
pub const DEFAULT_SHADOW_DISTANCE: f32 = 8_000.0;
/// How the sun's shadow cascades are laid out ([`shadow_cascade_layout`]): the Sun shadows
/// mode picks Quality or Performance (shadow_rate.rs `set_performance`); the test aid
/// `--graphics-cycle cascades=<n>` asks for a count spaced as before #2843.
///
/// The default, Quality's (see [`DEFAULT_SHADOW_DISTANCE`]): 4 cascades, laid out by [`shadow_cascade_layout`] [engineering choice: the contributor's proposal in
/// #2843, for the maintainer to decide; 3 from 2026-10-12 until then]. The 4 cascades of
/// before 2026-10-12 reached 16,000 units, and every cascade was drawn every frame (8,000 in
/// 4 then took 15.0-16.8 ms against 13.7-15.2 for 3: graphics-enhanced.md §5.3); now the
/// reach stays 8,000, the casters are culled to each cascade's slice
/// ([`sun_casters_over_slice`]) and the cascades are staggered (shadow_rate.rs
/// `STAGGERED_SCHEDULE`: two drawn in a frame while they are staggered, all four in the
/// frame after a change of bounds, map size or texture; 2 of 4 on average against
/// 1.75 of 3). [observed 2026-11-16: Goodsprings' start view at 09:00 standing still,
/// 2560 × 1440, RTX 5070 Ti, ambient occlusion, longer shadows (reach 12,000), light glow,
/// 16x anisotropic filtering, sun shafts, `--no-actors`; sun shadows off 2.81-2.85 ms a
/// frame] with 2048² maps, 3 cascades with far bounds 667, 2,828, 12,000 (texels 0.77,
/// 3.2, 13.8 units) 3.15-3.16 ms; 4 with 700, 2,000, 5,000, 12,000 (texels 0.80, 2.3, 5.7,
/// 13.8) 3.22 ms. With 4096² maps 4 with 1,500, 3,500, 7,000, 12,000 and a blend band of
/// 0.4 (texels 0.86, 2.0, 4.0, 6.9) 3.43-3.48 ms (docs/design/frame-rate-audit.md §12).
/// Without Longer shadows the 4096² layout is 1,500, 2,400, 4,800, 8,000, derived by
/// [`SHADOW_CAPS_QUALITY_WIDE`]'s rule; its cost was not measured.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CascadeLayout {
    /// Quality's 4 cascades (the default), their bounds following the shadow maps' size.
    #[default]
    Quality,
    /// Performance's 3 cascades (shadow_rate.rs, the Sun shadows row's middle choice).
    Performance,
    /// This many cascades in Bevy's geometric spacing from a first bound of a twelfth of
    /// the distance, as every count had it before #2843 (`--graphics-cycle cascades=<n>`,
    /// so that measurements of then still compare; 1 is the moon's single cascade).
    Spaced(usize),
}

impl CascadeLayout {
    /// The number of cascades.
    pub const fn count(self) -> usize {
        match self {
            CascadeLayout::Quality => SHADOW_SHARES_QUALITY.len() + 1,
            CascadeLayout::Performance => SHADOW_SHARES_PERFORMANCE.len() + 1,
            CascadeLayout::Spaced(n) => if n == 0 { 1 } else { n },
        }
    }
}

/// Shares of the weather's and the interior's light colours (display values) in the
/// display-value lighting sum (lights.rs `DISPLAY_HELPERS`; world.md §8 "Light on
/// surfaces in display values") [fitted to the original's frames: the lab's 15 L3 frames,
/// the effects audit's night frames and Dead Money's lantern]. Outdoors: the weather's
/// ambient colour, its sunlight by day (before the Sunlight Dimmer's scale) and its
/// night "sunlight" as moonlight. Interiors: XCLL's ambient and directional colours as
/// stored.
pub const AMBIENT_SHARE: f32 = 0.9;
pub const SUN_SHARE: f32 = 0.75;
pub const MOON_SHARE: f32 = 0.5;
pub const INTERIOR_AMBIENT_SHARE: f32 = 1.0;
pub const INTERIOR_DIRECTIONAL_SHARE: f32 = 1.0;
const PHYSICAL_SUN_GAIN: f32 = 11.2;
const PHYSICAL_MOON_GAIN: f32 = 1.2;
const PHYSICAL_INTERIOR_DIR_GAIN: f32 = 0.85;

/// The gain Physical lighting puts on the directional light's illuminance over the
/// display-value sum's (which has none): indoors `PHYSICAL_INTERIOR_DIR_GAIN`, outdoors
/// `PHYSICAL_SUN_GAIN` by day and `PHYSICAL_MOON_GAIN` by night. The one source of the gain
/// for [`aim_sun`] and the interior light (`update_sky`), and for reflection_sky.rs, which
/// divides it out again since its cube takes the light in display values (#5133).
pub(crate) fn physical_directional_gain(interior: bool, sun_up: bool) -> f32 {
    match (interior, sun_up) {
        (true, _) => PHYSICAL_INTERIOR_DIR_GAIN,
        (false, true) => PHYSICAL_SUN_GAIN,
        (false, false) => PHYSICAL_MOON_GAIN,
    }
}

/// Earth atmosphere constants (Hillaire EGSR 2020, km) shared with `atmo_luts.rs`.
const ATMO_RE: f32 = crate::atmo_luts::ATMO_RE;
const ATMO_RA: f32 = crate::atmo_luts::ATMO_RA;
const ATMO_H0: f32 = crate::atmo_luts::ATMO_H0;

/// Mojave aerosol Mie scattering coefficient (`/km`) modulated by weather clearness `[0, 1]`.
pub(crate) fn physical_mie_coeff(clearness: f32) -> f32 {
    crate::atmo_luts::mie_scattering(clearness)
}

/// Spherical Rayleigh + Mie + Chappuis ozone transmittance from radial altitude `r` (km) toward sun cosine `mu_s`.
pub(crate) fn physical_sun_transmittance(r: f32, mu_s: f32, beta_m_ext: f32) -> Vec3 {
    let mut earth_vis = 1.0f32;
    if mu_s < 0.0 {
        let min_r = r * (1.0 - mu_s * mu_s).max(0.0).sqrt();
        earth_vis = smoothstep(ATMO_RE - 6.0, ATMO_RE + 1.0, min_r);
        if earth_vis <= 1e-4 {
            return Vec3::ZERO;
        }
    }
    let t_max = crate::atmo_luts::ray_sphere_exit(r, mu_s, ATMO_RA);
    let steps = 16usize;
    let dt = t_max / steps as f32;
    let (mut od_r, mut od_m, mut od_o) = (0.0f32, 0.0f32, 0.0f32);
    for j in 0..steps {
        let mid_t = (j as f32 + 0.5) * dt;
        let h = ((r * r + mid_t * mid_t + 2.0 * r * mid_t * mu_s).max(0.0).sqrt() - ATMO_RE).max(0.0);
        let (rho_r, rho_m, rho_o) = crate::atmo_luts::medium_densities(h);
        od_r += rho_r * dt;
        od_m += rho_m * dt;
        od_o += rho_o * dt;
    }
    let tau = crate::atmo_luts::BETA_R * od_r + Vec3::splat(beta_m_ext * od_m) + crate::atmo_luts::BETA_O * od_o;
    Vec3::new((-tau.x).exp(), (-tau.y).exp(), (-tau.z).exp()) * earth_vis
}

/// 16-step Hillaire 2020 multi-scattering spherical sky radiance matching `sky.wesl` `eval_physical_sky`.
pub(crate) fn eval_physical_sky(dir: Vec3, sun_dir: Vec3, clearness: f32) -> Vec3 {
    crate::atmo_luts::eval_physical_sky(dir, sun_dir, clearness)
}

/// Developer aid (#8403; docs/design/graphics-enhanced.md, "The glow's timing at dawn and
/// dusk"), read once:
/// - `NVF_PLAY_DEBUG_SKY_STEPS=old`: the Physical sky's dawn and dusk terms that #8403 changed
///   are as before #8403 again, every CPU term bit for bit (the dawn hold on the clock, the
///   twilight gate's lower edge, the archetype clouds' turn to the moon, its fade and the
///   graze, and the horizon colour's night clause), so one executable shows before and after;
/// - `NVF_PLAY_DEBUG_SKY_STEPS=rise=<y>`: the #8403 terms with the dawn hold's rise
///   ([`DAWN_GLOW_RISE_Y`]) set to `<y>` for the run (a sun elevation sine from
///   [`DAWN_GLOW_RISE_RANGE`]), for comparison stills without a rebuild.
///
/// Unset, and in every build without the developer aids ([`crate::dev_aids`]), the #8403
/// terms with the shipped rise. Anything else warns and keeps the defaults.
pub(crate) const SKY_STEPS_AID: &str = "NVF_PLAY_DEBUG_SKY_STEPS";

/// The rises the developer aid's `rise=<y>` accepts ([`SKY_STEPS_AID`]).
pub(crate) const DAWN_GLOW_RISE_RANGE: std::ops::RangeInclusive<f32> = 0.005..=0.3;

/// Which of the two sets of dawn and dusk terms the Physical sky takes ([`SKY_STEPS_AID`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SkySteps {
    /// The terms as #8403 left them: the default.
    Smooth,
    /// The terms as they were before #8403 (the developer aid's `old`).
    Old,
}

#[cfg(test)]
thread_local! {
    /// A test's own choice of the aid ([`SkySteps::scoped`], [`SkyStepsAid::scoped`]), on its
    /// thread alone.
    static TEST_SKY_STEPS: std::cell::Cell<Option<SkyStepsAid>> = const { std::cell::Cell::new(None) };
}

/// What the developer aid [`SKY_STEPS_AID`] asked for: the set of terms and the dawn rise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SkyStepsAid {
    pub(crate) steps: SkySteps,
    pub(crate) rise: f32,
}

impl SkyStepsAid {
    /// The defaults: the #8403 terms with the shipped rise.
    pub(crate) const DEFAULT: Self = Self { steps: SkySteps::Smooth, rise: DAWN_GLOW_RISE_Y };

    /// The aid's text, strictly: `old` (any case, spaces round it trimmed), or `rise=` and a
    /// number within [`DAWN_GLOW_RISE_RANGE`] (nothing else after it); `Err` with the reason
    /// for anything else. Unset or empty is the default.
    pub(crate) fn parse(text: Option<&str>) -> Result<Self, String> {
        let Some(t) = text.map(str::trim).filter(|t| !t.is_empty()) else { return Ok(Self::DEFAULT) };
        if t.eq_ignore_ascii_case("old") {
            return Ok(Self { steps: SkySteps::Old, ..Self::DEFAULT });
        }
        let Some(number) = t.strip_prefix("rise=") else {
            return Err("only \"old\" and \"rise=<y>\" are known".to_string());
        };
        match number.parse::<f32>() {
            Ok(rise) if rise.is_finite() && DAWN_GLOW_RISE_RANGE.contains(&rise) => Ok(Self { rise, ..Self::DEFAULT }),
            Ok(_) => Err(format!("the rise is outside {DAWN_GLOW_RISE_RANGE:?}")),
            Err(e) => Err(format!("the rise is not a number ({e})")),
        }
    }

    /// The run's aid, read once from [`SKY_STEPS_AID`]. In tests the test's own
    /// ([`SkyStepsAid::scoped`], [`SkySteps::scoped`]) or the defaults, whatever the environment
    /// says.
    pub(crate) fn get() -> Self {
        #[cfg(test)]
        {
            TEST_SKY_STEPS.with(std::cell::Cell::get).unwrap_or(Self::DEFAULT)
        }
        #[cfg(not(test))]
        {
            static AID: std::sync::OnceLock<SkyStepsAid> = std::sync::OnceLock::new();
            *AID.get_or_init(|| {
                let text = crate::dev_aids::var(SKY_STEPS_AID);
                match Self::parse(text.as_deref()) {
                    Ok(aid) => {
                        if aid.steps == SkySteps::Old {
                            info!("{SKY_STEPS_AID}=old: the Physical sky's dawn and dusk terms as before #8403");
                        } else if aid.rise != DAWN_GLOW_RISE_Y {
                            info!("{SKY_STEPS_AID}: the dawn glow rises over a sun height of {} (shipped {DAWN_GLOW_RISE_Y})", aid.rise);
                        }
                        aid
                    }
                    Err(why) => {
                        warn!("{SKY_STEPS_AID}={:?}: {why}; the defaults are used", text.unwrap_or_default());
                        Self::DEFAULT
                    }
                }
            })
        }
    }
}

impl SkyStepsAid {
    /// `f` run with `aid` as this thread's aid.
    #[cfg(test)]
    pub(crate) fn scoped<R>(aid: Self, f: impl FnOnce() -> R) -> R {
        let before = TEST_SKY_STEPS.with(|c| c.replace(Some(aid)));
        let out = f();
        TEST_SKY_STEPS.with(|c| c.set(before));
        out
    }
}

impl SkySteps {
    /// The set this run takes ([`SkyStepsAid::get`]).
    pub(crate) fn get() -> Self {
        SkyStepsAid::get().steps
    }

    /// `f` run with `steps` as this thread's set, the rest of the aid at its defaults (tests
    /// compare both sets in one test).
    #[cfg(test)]
    pub(crate) fn scoped<R>(steps: Self, f: impl FnOnce() -> R) -> R {
        SkyStepsAid::scoped(SkyStepsAid { steps, ..SkyStepsAid::DEFAULT }, f)
    }
}

/// Game hours after the climate's sunrise begin over which the dawn glow came in before #8403
/// ([`dawn_glow_share`] with [`SkySteps::Old`]): a few minutes, so it did not switch on in one
/// sky step [design]. Kept for the developer aid [`SKY_STEPS_AID`] only.
pub(crate) const DAWN_GLOW_RAMP_HOURS: f32 = 0.05;

/// The sun's height (the Bevy y of the unit direction toward it) over which the morning glow
/// comes in after the climate's sunrise begins ([`dawn_hold`], a smoothstep from the sun's
/// height at sunrise begin, 0 there): about 3.4°, 06:00 to 06:16 in the Mojave [design,
/// #8403]. With the gate's own fall (atmo_luts.rs `TWILIGHT_GATE`) the glow then peaks at 0.647
/// of its full near 06:12:45 and moves at most 0.040 of it per half game minute.
///
/// The trade-off [design, #8403]: the sunrise glow is weaker than before #8403 in exchange for no
/// step. The clock hold before #8403 gave the full glow from 06:03 to about 06:06; over 05:30-07:00
/// the glow's time integral (gate times hold) falls from 0.257 to 0.152 gate-hours, 41 % less (the
/// curves' arithmetic in the Mojave sampled every 1/1200 h, as the test `sky_steps_table_8403`
/// prints them; the largest change per half game minute from samples half a minute apart). Smaller
/// rises keep more of it at the cost of a steeper rise (0.03: peak 0.938, 0.215 gate-hours, 0.092 a
/// step; 0.04: 0.851, 0.193, 0.067; 0.05: 0.749, 0.172, 0.051; the clock hold before #8403: 1.0,
/// 0.257, 0.167); the developer aid's `rise=<y>` ([`SKY_STEPS_AID`]) sets another for a run. For
/// timing, the original's red overtakes its blue only between 06:10 and 06:30 [observed in the
/// original, #8279, observer job o45x3_dawn_horizon_5857].
pub(crate) const DAWN_GLOW_RISE_Y: f32 = 0.06;

/// The sun's height (the Bevy y of the unit direction toward it) on the climate's own path at
/// `hour` ([`fnv_world::sky::sun_direction`], as [`SkyState::sun_dir`] gives it without a code
/// mod's override).
pub(crate) fn climate_sun_y(c: &fnv_world::sky::Climate, hour: f32) -> f32 {
    (game_to_bevy().rotation * Vec3::from_array(sun_direction(c, hour, SUN_SOUTH))).normalize_or(Vec3::Y).y
}

/// Whether `hour` lies in the half of the climate's sun path in which the sun climbs: from its
/// lowest point in the night to its highest at midday ([`fnv_world::sky::sun_direction`]'s
/// angle from 3π/2 round through 0 to π/2). The morning half: the dawn hold
/// ([`dawn_glow_share`]), the glow's sunrise colours and the gate's dawn edge
/// (`SkyState::twilight_colours`) belong to it, the rest to the evening [design, #8403]. At
/// both ends the sun stands 81° from the horizon for every climate (the path's tilt is 9°), so
/// the glow's gate is 0 there with either edge and the switch shows nothing for the climate's
/// own sun, whatever the climate's hours (until #8403 the switch was at 00:00 and 12:00,
/// inside the gate for a climate whose sunrise is near noon). Known limit: a code mod that
/// sets the sun's direction moves the gate's sun but not the halves, so a sun pinned between
/// heights -0.15 and -0.11 sees the gate step at the turning points (13:00 and 01:00 in the
/// Mojave), where it was 0 before #8403; such a sun stepped at 00:00 and 12:00 before #8403
/// already (the hold).
pub(crate) fn sun_climbing(c: &fnv_world::sky::Climate, hour: f32) -> bool {
    let (rise, set) = (c.sunrise.0, c.sunset.1);
    let day = (set - rise).clamp(1e-3, 24.0 - 1e-3);
    let t = (hour - rise).rem_euclid(24.0);
    t < 0.5 * day || t >= day + 0.5 * (24.0 - day)
}

/// The share of the physical sky's twilight glow shown at `hour` (`SkyState::twilight_colours`)
/// with the developer aid's set ([`SkySteps::get`]): [`dawn_hold`] with the run's rise, or with
/// `old` the share before #8403 (0 until the climate's sunrise begins, then rising on the clock
/// over [`DAWN_GLOW_RAMP_HOURS`]; 1 from noon).
pub(crate) fn dawn_glow_share(c: &fnv_world::sky::Climate, hour: f32) -> f32 {
    let aid = SkyStepsAid::get();
    match aid.steps {
        SkySteps::Smooth => dawn_hold(c, hour, aid.rise),
        SkySteps::Old => {
            let h = hour.rem_euclid(24.0);
            if h >= 12.0 || !h.is_finite() {
                return 1.0;
            }
            let begin = c.sunrise.0;
            if h < begin {
                return 0.0;
            }
            ((h - begin) / DAWN_GLOW_RAMP_HOURS).clamp(0.0, 1.0)
        }
    }
}

/// The dawn hold of the twilight glow at `hour` under climate `c`, the sun rising over the
/// height `rise` ([`DAWN_GLOW_RISE_Y`]): in the morning half of the sun's path
/// ([`sun_climbing`]) 0 until the climate's sunrise begins, then a smoothstep of the sun's
/// height on the climate's own path ([`climate_sun_y`]) from its height at sunrise begin up to
/// `rise`; 1 in the evening half, so the evening glow after sunset end is kept.
///
/// Continuous everywhere the glow can show: at sunrise begin it is 0 (the smoothstep starts
/// at the sun's height there, 0 in exact arithmetic for every climate and in f32 0 or within a
/// few 1e-8 of it after the turn into Bevy's axes); at the top of the sun's path, where the
/// evening half begins, the sun is 81° up, far above `rise`, so it is already 1; and where the
/// morning half begins, at the bottom of the path, it drops from 1 to 0 with the gate 0 there.
/// The sun's height is the climate's, not [`SkyState::sun_dir`]'s: a code mod that sets the
/// sun's direction does not move the hold (it would hold the glow at 0 all morning with the
/// sun pinned under the horizon).
///
/// Why a hold [documented: FalloutNV.esm CLMT NVDefaultClimate TNAM, sunrise begin 36 = 06:00;
/// observed: observer job o35_uw_dawn, world.md §6 "Night key beyond sunrise and sunset":
/// the original's sky 45° up over Lake Mead is (5, 6, 11) at night, (9, 10, 17) at 05:32 and
/// (66, 60, 77) at 06:02, while at dusk it is still (59, 51, 59) at 20:06, after sunset end].
/// The glow's gate (atmo_luts.rs `TWILIGHT_GATE`) opens with the sun well under the horizon,
/// and at 05:53 it drew a bright sunrise band along the whole horizon while the climate still
/// says night (#5857). Whether the original shows any glow in the minutes just before 06:00
/// is an observer check (docs/handoff/observer-checks/5857-dawn-horizon-before-sunrise.md)
/// [hypothesis: none].
///
/// Why on the sun's height and not the clock (#8403): the clock ramp put the whole glow in
/// over 06:00-06:03 while its gate was already fully open, a sixth of it per half game minute,
/// with the slope switching on and off at once; a developer build's time-lapse measured the
/// dawn sky's step starting at exactly 06:00 [observed, docs/design/graphics-enhanced.md].
pub(crate) fn dawn_hold(c: &fnv_world::sky::Climate, hour: f32, rise: f32) -> f32 {
    dawn_hold_with_arc(c, hour, rise, None, 0.0)
}

/// [`dawn_hold`] using `arc` when a physical solar arc is active so lowered arcs do not open
/// the dawn twilight glow before the sun actually reaches `rise`.
pub(crate) fn dawn_hold_with_arc(
    c: &fnv_world::sky::Climate,
    hour: f32,
    rise: f32,
    arc: Option<crate::physical_celestial::PhysicalSunArc>,
    days_passed: f32,
) -> f32 {
    if !hour.is_finite() || !sun_climbing(c, hour) {
        return 1.0;
    }
    let begin = c.sunrise.0;
    let day = (c.sunset.1 - begin).clamp(1e-3, 24.0 - 1e-3);
    if (hour - begin).rem_euclid(24.0) >= day {
        // The climbing part of the night: before sunrise begins.
        return 0.0;
    }
    let sun_y_at = |h: f32| match arc {
        Some(a) => (game_to_bevy().rotation * Vec3::from_array(a.sun_direction_game(c, h, days_passed))).normalize_or(Vec3::Y).y,
        None => climate_sun_y(c, h),
    };
    let at_begin = sun_y_at(begin);
    let from = if at_begin.is_finite() { at_begin.clamp(0.0, rise * 0.5) } else { 0.0 };
    smoothstep(from, rise, sun_y_at(hour))
}

/// How much of the night's floor ([`SkyState::physical_horizon_color`] kept at least the
/// weather's Fog colour) applies with the sun at height `sun_y`: none above
/// [`HORIZON_NIGHT_FLOOR_Y`]`[0]`, all below `[1]`, a smoothstep between, so the horizon colour
/// is continuous in value and slope where the floor comes and goes [design, #8403].
pub(crate) fn horizon_night_floor(sun_y: f32) -> f32 {
    let [from, to] = HORIZON_NIGHT_FLOOR_Y;
    smoothstep(from, to, sun_y)
}

/// The sun heights over which the horizon colour's night floor comes in ([`horizon_night_floor`]):
/// from -0.03 (none) to -0.08 (all), about 05:44-05:54 at dawn and 20:06-20:16 at dusk in the
/// Mojave, around the switch at -0.05 before #8403 (05:50, 20:10), which put the floor in or out in
/// one sky step [design, #8403].
pub(crate) const HORIZON_NIGHT_FLOOR_Y: [f32; 2] = [-0.03, -0.08];

/// The physical sky's twilight glow in the weather's colours (`atmo_luts::twilight_glow`,
/// sky.wesl `twilight_glow`), added to [`eval_physical_sky`].
pub(crate) fn twilight_glow(dir: Vec3, sun_dir: Vec3, clearness: f32, colours: crate::atmo_luts::TwilightColours) -> Vec3 {
    crate::atmo_luts::twilight_glow(dir, sun_dir, clearness, colours)
}

/// Light level that makes a colour of 1.0 light a white surface to 1.0 on screen: the
/// inverse of the camera's exposure (Bevy's default, EV100 9.7). The game's lighting is
/// treated as texture × (ambient + sunlight · N·L) in display units [hypothesis], so the
/// sun gets π times this (Lambert's 1/π) and ambient light this.
pub(crate) fn light_unit() -> f32 {
    1.0 / bevy::camera::Exposure::default().exposure()
}

/// Material of every sky part: unlit, with the colour mapped through the inverse of the
/// camera's tonemapper so the display value reaches the image-space grade (sky.wesl).
pub type SkyMaterial = ExtendedMaterial<StandardMaterial, SkyDisplay>;

/// Shared storage buffer carrying the live per-frame sun direction (`xyz`, `w = 1` active)
/// for every sky part (`SkyDisplay::smooth_sun`). Updated in place via `ShaderBuffer`
/// (`queue.write_buffer`) so the visible sun disc, glare, and moon glow glide every frame
/// without mutating `Assets<SkyMaterial>` or recreating GPU bind groups (#897, #6175).
#[derive(Resource, Clone)]
pub struct SmoothSkySun(pub Handle<ShaderBuffer>);

/// Pack a Bevy-space sun direction into the `smooth_sun` `vec4<f32>` (`w = 1` when valid).
pub(crate) fn smooth_sun_value(dir: Vec3) -> [f32; 4] {
    let d = dir.normalize_or_zero();
    if d == Vec3::ZERO { [0.0; 4] } else { [d.x, d.y, d.z, 1.0] }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct SkyDisplay {
    #[uniform(100)]
    pub light: SkyLight,
    /// The climate's sun texture (drawn on the dome only, so clouds pass in front).
    #[texture(101)]
    #[sampler(102)]
    pub sun_texture: Option<Handle<Image>>,
    /// The climate's sun glare texture (dome and clouds). No sampler of its own: sky.wesl reads
    /// it with the sun texture's (102), so the material keeps within 16 fragment samplers with
    /// the view's (Metal's and WebGPU's limit) [design]. On the dome that is the same descriptor
    /// (`TextureCache::get` with clamp: linear, clamp-to-edge). The cloud layers carry no sun
    /// texture, so theirs is the fallback image's (linear, repeat); `sun_texel` reads at level 0
    /// inside [0, 1], so only the bilinear taps at the outermost texels differ [observed].
    #[texture(103)]
    pub glare_texture: Option<Handle<Image>>,
    /// Packed 256×96 Rgba16Float Hillaire 2020 transmittance + multi-scattering LUT (atmo_luts.rs).
    #[texture(105)]
    #[sampler(106)]
    pub atmo_lut: Option<Handle<Image>>,
    /// Live per-frame sun direction (`xyz`, `w > 0.5` when active; [`SmoothSkySun`]).
    #[storage(107, read_only, visibility(fragment))]
    pub smooth_sun: Handle<ShaderBuffer>,
}

/// What the sky's parts take besides their own colour (sky.wesl): the sky level, linear
/// colour × `scale` ([`SkyState::sky_scale`]: the image space's "LUM Ramp No Tex")
/// [hypothesis, fitted to two worldspaces, docs/spec-notes/world.md §6 "Sky level"], and
/// the sun. `glow` adds nothing to the colour now (its fourth figure is still read).
///
/// The sun is drawn into the same colours, before the tonemapper inverse: the sun texture
/// and the glare texture spread over angular squares centred on the sun (SUN_SIZE_DEG,
/// GLARE_SIZE_DEG), added as colour × alpha (the textures' blend in the sky meshes) times
/// the weather's sun colour and a strength [hypothesis, fitted]. Adding them as separate
/// additive quads after the inverse could not reproduce the game's glow over a bright sky.
#[derive(Clone, Copy, Debug, ShaderType, Reflect)]
pub struct SkyLight {
    /// x: scale (`sky_scale`); y: `1` for additive parts weighted by texture alpha
    /// (`Alpha_Texture`) and `1` for the moon disc (`AlphaMode::Blend`, linearizing its
    /// sRGB-authored alpha halo and emitting direct HDR radiance under Tony McMapface),
    /// `0` otherwise; z: `1` for parts sky daylight applies to (the dome and clouds),
    /// `0` for stars and moon; w: `2` to draw the sun disc and glare (the dome), `1` the
    /// glare only (clouds), `0` neither.
    pub params: Vec4,
    /// Linear RGB added; w 1 when the view's tonemapper is the clip (lights.rs
    /// `display_clip`), 0 for Tony McMapface.
    pub glow: Vec4,
    /// xyz: direction to the sun (Bevy world space); w: physical sky clearness (`> 0` under
    /// physical PBR without `clip` tonemap override, `0` otherwise).
    pub sun_dir: Vec4,
    /// rgb: sun colour × strength (linear); w: tan of half the disc's angular size.
    pub sun: Vec4,
    /// rgb: sun colour × glare strength (linear); w: tan of half the glare's size.
    pub glare: Vec4,
    /// Night sky detail (night_sky.rs; zero with its switch off, and on every part it does not
    /// touch): xyz where the moon disc is drawn from the sky's centre (the main camera, which
    /// every sky part follows: the direction × [`SUN_DISTANCE`]), w the Henyey-Greenstein g of
    /// the moon's lobe (the dome's glow, the clouds' moonlight).
    pub moon: Vec4,
    /// Night sky detail, by part: on the stars x the twinkle's amplitude and y its lattice
    /// cells per unit of direction; on the dome and clouds rgb the moon term's gain and w its
    /// cap (0: none).
    pub night: Vec4,
    /// The sun's disc enlarged (the fair sun aid): x the magnification of the sun texture's
    /// middle (0: none), y that middle's radius in the texture (uv), z the factor on the rest.
    pub disc: Vec4,
    /// Physical lighting only (zero otherwise): rgb the twilight glow's horizon band colour
    /// ([`SkyState::twilight_colours`] `horizon`, sky.wesl `twilight_glow`); w the physical
    /// night's lunar scatter strength (`update_sky`; 0 by day and without a moon).
    pub twilight: Vec4,
    /// Physical lighting only (zero otherwise): rgb the twilight glow's arch colour
    /// ([`SkyState::twilight_colours`] `upper`); w the twilight gate's lower edge for the half of
    /// the day ([`SkyState::twilight_gate_low`], sky.wesl `twilight_glow`'s `gate_low`; #8403).
    pub twilight_upper: Vec4,
    /// Visual preset sky overrides (`tone_presets.rs`): x sky brightness scale (1 unchanged),
    /// y sky saturation multiplier (1 unchanged).
    pub preset: Vec4,
    /// Physical Moon angular star occlusion (`physical_celestial.rs`; zero when off):
    /// x `SUN_DISTANCE`, w `cos(moon_angular_radius)` (> 0 activates star masking behind the moon).
    pub moon_disc: Vec4,
    /// Physical Moon atmospheric sky aureole (`physical_celestial.rs`; zero when off):
    /// rgb lunar Rayleigh+Mie scatter radiance, w effective haze factor.
    pub moon_atmo: Vec4,
}

impl Default for SkyLight {
    fn default() -> Self {
        Self {
            params: Vec4::ZERO,
            glow: Vec4::ZERO,
            sun_dir: Vec4::ZERO,
            sun: Vec4::ZERO,
            glare: Vec4::ZERO,
            moon: Vec4::ZERO,
            night: Vec4::ZERO,
            disc: Vec4::ZERO,
            twilight: Vec4::ZERO,
            twilight_upper: Vec4::ZERO,
            preset: Vec4::new(1.0, 1.0, 0.0, 0.0),
            moon_disc: Vec4::ZERO,
            moon_atmo: Vec4::ZERO,
        }
    }
}

impl MaterialExtension for SkyDisplay {
    fn fragment_shader() -> ShaderRef {
        "embedded://nvforever/sky.wesl".into()
    }
}

/// Daylight (`SkyLight`) applies to every part but the additive ones; `sun` is the
/// `SkyLight::params.w` mode.
fn sky_material(base: StandardMaterial, sun: f32) -> SkyMaterial {
    let applies = if matches!(base.alpha_mode, AlphaMode::Add) { 0.0 } else { 1.0 };
    let light = SkyLight { params: Vec4::new(1.0, 0.0, applies, sun), ..default() };
    ExtendedMaterial {
        base: StandardMaterial { unlit: true, fog_enabled: false, cull_mode: None, ..base },
        extension: SkyDisplay { light, ..default() },
    }
}

/// Material for the moon disc: alpha-blended (`params.y = 1`) and unscaled by daytime
/// sky brightness (`params.z = 0`), so `sky.wesl` linearizes its sRGB-authored alpha halo
/// without amplifying DXT5 noise or shifting low-alpha colour through `tony_inverse`.
fn moon_material() -> SkyMaterial {
    let mut m = sky_material(
        StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            depth_bias: SKY_SORT_BIAS - 20.0,
            ..default()
        },
        0.0,
    );
    m.extension.light.params.y = 1.0;
    m.extension.light.params.z = 0.0;
    m
}

/// Live sky brightness & sun-vs-sky contrast tuning (defaults 1.0 keep calibrated baseline).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SkyTuning {
    pub brightness: f32,
    /// Clear-day physical sun-vs-sky contrast multiplier (0.4..=2.5, default 1.0).
    /// Scales direct sunlight by `sqrt(c)` and outdoor diffuse sky IBL by `1 / sqrt(c)`
    /// under Physical PBR so contrast adjusts cleanly without shifting midtone exposure.
    pub sun_sky_contrast: f32,
}

impl Default for SkyTuning {
    fn default() -> Self {
        Self { brightness: 1.0, sun_sky_contrast: 1.0 }
    }
}

pub struct SkyPlugin;

impl Plugin for SkyPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "sky.wesl");
        app.init_resource::<SkyTuning>()
            .init_resource::<crate::physical_celestial::PhysicalCelestialTuning>()
            .add_plugins(MaterialPlugin::<SkyMaterial>::default())
            .add_systems(Update, sync_smooth_sun.after(update_sky));
    }
}

/// Write the live per-frame sun direction into [`SmoothSkySun`] in place (zero material
/// mutation or bind-group recreation, #897, #6175), holding still indoors and while photo
/// mode holds the view.
pub fn sync_smooth_sun(
    sky: Option<Res<SkyState>>,
    smooth: Option<Res<SmoothSkySun>>,
    buffers: Option<ResMut<Assets<ShaderBuffer>>>,
    photo: Option<Res<nvf_play::photo_mode::PhotoMode>>,
    mut last: Local<Option<[f32; 4]>>,
) {
    if photo.as_deref().is_some_and(|p| p.holds_view()) {
        return;
    }
    let (Some(sky), Some(smooth), Some(mut buffers)) = (sky, smooth, buffers) else {
        return;
    };
    if sky.interior.is_some() {
        return;
    }
    let next = smooth_sun_value(sky.sun_light_dir());
    if *last == Some(next) {
        return;
    }
    if let Some(mut buf) = buffers.get_mut(&smooth.0) {
        buf.clear();
        buf.extend_from_slice(&[next]);
        *last = Some(next);
    };
}

/// Live session weather visual overrides synced from `fnv_game::Game` by
/// [`sync_weather_visuals`]: `SetWeatherRGBColor` (`NAM0` and `PNAM`),
/// `SetWeatherImageSpaceMod` (`0IAD..5IAD`), and `SetWeatherTransitionTimeOverride`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeatherVisualOverrides {
    /// `SetWeatherRGBColor` (`NAM0` colour types `0..=9`, excluding type 2) by weather FormID.
    pub colors: HashMap<u32, [[Option<[u8; 3]>; 6]; fnv_world::sky::COLOR_TYPES]>,
    /// `SetWeatherRGBColor` type-2 (`PNAM` lower cloud layers `0..=3`) by weather FormID.
    pub cloud_colors: HashMap<u32, [[Option<[u8; 3]>; 6]; 4]>,
    /// `SetWeatherImageSpaceMod` (`0IAD..5IAD`) resolved adapters by weather FormID.
    /// Outer `Some` overrides the authored slot; inner `None` explicitly clears it.
    pub adapters: HashMap<u32, [Option<Option<Adapter>>; 6]>,
    /// `SetWeatherTransitionTimeOverride` transition length in real seconds (`None`: weather's own).
    pub transition_seconds: Option<f32>,
}

/// The game calendar's date (GameYear, GameMonth from 0, GameDay from 1) as a count of days
/// from year 0: 365 a year and the months of `fnv_sim::clock::days_in_month`, so it goes up by
/// one at each day the simulation rolls (`Calendar::roll_days`), the ends of months and years
/// included [design, #7797]. The parts are read as the roll reads them (`as i64`), and a date a
/// script wrote that is not one counts as the roll goes on from it: a day past its month's end
/// as the month's last day, a month past 11 as December, a month below 0 as 31-day months.
pub(crate) fn calendar_day_count(year: i64, month: i64, day: i64) -> f64 {
    use fnv_sim::clock::days_in_month;
    let m = month.min(11);
    let before: i64 = if m < 0 { m.saturating_mul(31) } else { (0..m).map(|k| days_in_month(year, k)).sum() };
    year as f64 * 365.0 + before as f64 + day.min(days_in_month(year, m)) as f64 - 1.0
}

/// The game clock the clouds' time jumps read ([`SkyState::note_calendar`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct DayClock {
    /// `fnv_sim::World::instance_id` of the simulation's world it was read from.
    world: u64,
    /// [`calendar_day_count`] * 24 plus the hour.
    hours: f64,
}

/// What a change of the weather shown did to one fade ([`fade_change`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FadeChange {
    /// At once (ForceWeather, a jump): no fade.
    AtOnce,
    /// Back to the weather fading out: the fade turned round where it stood, keeping its stretch.
    TurnedRound,
    /// A fade from the start (from whichever of the two weathers shows more): it takes the stretch
    /// in force now.
    Started,
}

/// The rules of a change of the weather shown to the weather of FormID `to`, for one fade: the
/// fade's outgoing weather `prev` and fraction `fade` before it, and `old`, the weather that was
/// shown (fading in). At once: no fade. Back to the weather fading out: the fade turns round where
/// it stands. To a third weather: it fades from whichever of the two shows more (the one fading
/// out while the fade is under one half; crossing a region's edge and back mid-fade jumped the
/// whole way). Pure: the game's fade ([`SkyState::prev`], [`SkyState::fade`]) and the drawn one
/// ([`Look`]) take every change through it, so the two keep one set of rules [design, #5492].
pub(crate) fn fade_change(prev: Option<Weather>, fade: f32, old: &Weather, to: u32, instant: bool) -> (Option<Weather>, f32, FadeChange) {
    if instant {
        return (None, 1.0, FadeChange::AtOnce);
    }
    match prev {
        Some(p) if p.form_id == to => (Some(old.clone()), 1.0 - fade.clamp(0.0, 1.0), FadeChange::TurnedRound),
        Some(p) if fade < 0.5 => (Some(p), 0.0, FadeChange::Started),
        _ => (Some(old.clone()), 0.0, FadeChange::Started),
    }
}

/// The seconds in which the drawn fade eases to the game's when the Volumetric clouds row is
/// switched off in a stretched fade ([`Look::catch_up`]) [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
pub(crate) const LOOK_CATCH_UP_SECS: f32 = 1.0;

/// The weather fade as drawn (#5492): the same target as the game's ([`SkyState::weather`]), its
/// own outgoing weather and fraction. It takes every change the game's fade takes, at the same
/// moments and by the same rules ([`fade_change`]), each fade applying them to its own fraction.
/// While the archetype clouds are drawn it is the one stretched: 90 real seconds longer
/// ([`VOLUME_FADE_EXTRA_SECS`]), moved with every clock reading ([`SkyState::smooth_fade`]), its
/// rain's moment latched. The game's fade ([`SkyState::prev`], [`SkyState::fade`]) keeps the
/// record's length and the half-minute steps whatever the graphics settings, so what scripts and
/// Code Mods see does not change with them [design, #5492: a graphics setting does not change
/// what scripts see, the maintainer's decision of 15 Dec 2026]. The picture, the precipitation,
/// its sound and the lightning drawn, and the wind of the foliage, the grass and the dust follow
/// this fade; IsRaining and the rest of the scripts' view, the stealth light, GetCurrentSkyColor,
/// the tumbleweeds and the Code Mods' wind and snapshot follow the game's [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
/// Not saved: a load starts it settled with the game's. With the row off the two are the same
/// to the bit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Look {
    /// The weather being faded out on screen, while the drawn fade is under way.
    pub(crate) prev: Option<Weather>,
    /// Progress of the drawn fade from `prev` to the weather shown (1 = done).
    pub(crate) fade: f32,
    /// The drawn fade under way (or the last one) takes [`VOLUME_FADE_EXTRA_SECS`] longer and its
    /// cloud terms the shaped path (cloud_archetypes.rs `fade_curve_for`): decided once, when the
    /// fade starts ([`SkyState::fade_to`]), from [`SkyState::stretch_ready`]; a fade turned round
    /// keeps it, and only the Volumetric clouds row switched off ends it in a fade
    /// ([`fade_cadence`], which starts [`Look::catch_up`]) [design, #5492]. Never from the march
    /// drawn or the cloud amount: the stretch moves the amount, and the march follows it.
    pub(crate) stretched: bool,
    /// The shown weather's precipitation has begun in the lengthened drawn fade under way
    /// ([`Look::precipitation_begun`]): set once the fade crosses the weather's share, cleared
    /// when a fade starts or turns, so the drawn rain never turns back in a fade [design, #5492].
    pub(crate) latched: bool,
    /// The hours since the last half-minute step that smooth readings have given the drawn fade
    /// already; the next step gives it the rest, so switching [`SkyState::smooth_fade`] between
    /// two steps moves nothing by itself and counts no time twice or not at all.
    pub(crate) fade_given: f32,
    /// The drawn fade's length last logged ([`SkyState::advance_look`]); `None` until a new
    /// fade's first step.
    pub(crate) length_logged: Option<f32>,
    /// The Volumetric clouds row was switched off in a stretched fade: the seconds left in which
    /// the drawn fade eases to the game's ([`SkyState::catch_up_look`], [`LOOK_CATCH_UP_SECS`]),
    /// not moved by the clock meanwhile; no snap, and not counted as a change at once [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    pub(crate) catch_up: Option<f32>,
}

impl Default for Look {
    /// No fade under way.
    fn default() -> Self {
        Look { prev: None, fade: 1.0, stretched: false, latched: false, fade_given: 0.0, length_logged: None, catch_up: None }
    }
}

impl Look {
    /// Take a change of the weather shown from `old` to FormID `to` ([`fade_change`]): a fade from
    /// the start takes the stretch `stretch_ready`, a turned one keeps its own, a change at once
    /// leaves none. The caller ends a catch-up first ([`SkyState::end_catch_up`]).
    fn change(&mut self, old: &Weather, to: u32, instant: bool, stretch_ready: bool) {
        let (prev, fade, change) = fade_change(self.prev.take(), self.fade, old, to, instant);
        (self.prev, self.fade) = (prev, fade);
        match change {
            FadeChange::Started => self.stretched = stretch_ready,
            FadeChange::AtOnce => self.stretched = false,
            FadeChange::TurnedRound => {}
        }
        if !instant {
            self.length_logged = None;
            self.latched = false;
        }
    }

    /// The drawn fade is lengthened: stretched, with no script's transition time `override_secs`
    /// ([`SkyState::look_lengthened`]).
    fn lengthened(&self, override_secs: Option<f32>) -> bool {
        self.stretched && override_secs.is_none()
    }

    /// Move the drawn fade by `hours` over a fade of `length` game hours: the game's rule
    /// ([`SkyState::advance_fade`]) on the drawn fraction.
    fn advance_over(&mut self, hours: f32, length: f32) {
        self.fade = if length > 0.0 { (self.fade + hours / length).min(1.0) } else { 1.0 };
        if self.fade >= 1.0 {
            self.prev = None;
        }
    }

    /// Latch the shown weather's precipitation once a lengthened drawn fade has crossed its share
    /// `share`.
    fn note_precipitation(&mut self, share: f32, override_secs: Option<f32>) {
        if self.prev.is_some() && self.lengthened(override_secs) && self.fade >= share {
            self.latched = true;
        }
    }

    /// End the drawn fade at once; whether one was under way. No stretch is left on it, so the row
    /// switched off later eases nothing back ([`fade_cadence`]).
    fn finish(&mut self) -> bool {
        let fading = self.prev.take().is_some();
        if fading {
            self.fade = 1.0;
        }
        (self.stretched, self.catch_up) = (false, None);
        fading
    }

    /// The shown weather's precipitation has begun on screen: the drawn fade over, or under the
    /// stretch from the weather's precipitation "begin fade in" share, where `weather_fx` starts
    /// it, so the drawn rain and the ripples begin at one moment [design, #5492]. Once begun in a
    /// fade it stays begun to the fade's end.
    pub(crate) fn precipitation_begun(&self) -> bool {
        self.prev.is_none() || self.latched
    }
}

#[derive(Resource, Clone)]
#[cfg_attr(test, derive(Default))]
pub struct SkyState {
    pub climate: Climate,
    pub weather: Weather,
    pub hour: f32,
    /// Fog distances from the weather are used as stored unless this is set.
    pub fog_override: Option<(f32, f32)>,
    /// Interior mode: the cell's own lighting replaces sky, sun and weather.
    pub interior: Option<fnv_world::lighting::CellLighting>,
    /// Interior mode: the cell's own image space (CELL XCIM) grades the picture.
    pub interior_grade: Option<Cinematic>,
    /// The sun casts shadows (`--sun-shadows` with `--shadow-distance` above 0; the settings page:
    /// [`set_shadows`]).
    pub shadows: bool,
    /// Sun shadows reach this far from the camera (game units).
    pub shadow_distance: f32,
    /// The cascades reach this many times `shadow_distance` (1; more with the finer
    /// shadows of `graphics.rs`), the first cascade as near as without.
    pub shadow_reach: f32,
    /// How the sun's shadow cascades are laid out (their number and far bounds).
    pub shadow_layout: CascadeLayout,
    /// The picture is graded by the image space (`--no-grade` and the settings page turn
    /// it off).
    pub grade: bool,
    /// The settings page's No sun shadows indoors row ([`NO_INTERIOR_SUN_SHADOWS_KEY`],
    /// #5246): in an interior with lighting of its own the sun (the cell's directional
    /// light) casts no shadow maps. Off by default, the look before #5246 [design:
    /// maintainer 2026-12-13, until observer check #101 says what the original does].
    pub no_interior_sun_shadows: bool,
    /// Test aid: game hours per real second (0: time stands still).
    pub time_scale: f32,
    /// The time-lapse clock runs (set once the cells around the start are loaded).
    pub clock_running: bool,
    /// Game days passed at midnight of the current day (moon phase).
    pub days_passed: f32,
    /// The next change the sky would make is skipped (a short fast travel under the
    /// player's Improved Weather tweak, [`SkyState::keep_weather_once`]).
    keep_once: bool,
    /// The weather being faded out, while a change is in progress: the game's fade, the one
    /// scripts and Code Mods see (GetCurrentWeatherPercent, IsRaining, GetOutgoingWeather, the
    /// stealth light), at the record's length and the clock's half-minute steps whatever the
    /// graphics settings, as main. The picture follows [`Self::look`] [design, #5492].
    pub prev: Option<Weather>,
    /// Progress of the game's fade from `prev` to `weather` (1 = done).
    pub fade: f32,
    /// The fade as drawn ([`Look`]): the game's, stretched while the archetype clouds are drawn.
    pub(crate) look: Look,
    /// The climate's weathers with their gates, when the weather follows the climate
    /// (no --weather).
    choices: Vec<Choice>,
    /// The worldspace's base image space (WRLD INAM); without one there is no grade.
    pub image_space: Option<Cinematic>,
    /// The FormID of the worldspace's base image space (WRLD INAM or parent's), so live
    /// `SetImageSpaceTrait` edits can re-evaluate [`Self::image_space`].
    pub world_image_space_id: Option<u32>,
    /// Session `SetWeatherTraitNumeric` fog overrides (`15..=20`: day near/far, night
    /// near/far, day/night power) keyed by weather FormID, synced by [`sync_weather_fog`].
    pub weather_fog_overrides: HashMap<u32, [Option<f32>; 6]>,
    /// Session `SetWeatherRGBColor`, `SetWeatherImageSpaceMod`, and
    /// `SetWeatherTransitionTimeOverride` overrides synced by [`sync_weather_visuals`].
    pub weather_visual_overrides: WeatherVisualOverrides,
    /// Each weather's image space adapters per time of day, by weather form ID.
    adapters: HashMap<u32, [Option<Adapter>; 6]>,
    changed: bool,
    /// A script's weather (SetWeather, ForceWeather), while it lasts.
    script: Option<ScriptWeather>,
    /// The weather was given (`--weather`): it never changes by itself (the parity lab's
    /// frames and the reference views pass it).
    pinned: bool,
    /// The worldspace's overriding weather regions with their weathers.
    regions: Vec<RegionList>,
    /// The region whose list the weather follows (index into `regions`); `None`: the
    /// climate's.
    source: Option<usize>,
    /// The camera's place has been looked at once ([`weather_region`]); until then the
    /// weather is the one the start chose and no roll is made.
    placed: bool,
    /// Last sampled worldspace and exterior cell [design, #2531; `Self::place_outdoors`].
    region_cell: Option<(u32, (i32, i32))>,
    /// The game clock has moved the sky (fades take game time; without a clock a change
    /// is at once).
    pub(crate) clock_seen: bool,
    /// The game clock's hour as it is this frame (`--play`), which the sun light's
    /// direction follows; `hour` follows it in half-game-minute steps
    /// ([`Self::follow_game_clock`]), and turning the light by each step made every sun
    /// shadow jump about once a real second. `None` until the clock is seen, and again
    /// after the hour is set another way. [engineering choice]
    sun_hour: Option<f32>,
    /// `--play`: the game's clock from the calendar's date, which turns at midnight, and the
    /// hour ([`Self::note_calendar`], [`Self::clock_hours`]). `days_passed` is the whole part
    /// of GameDaysPassed there, which turns at whatever hour the game began (noon in a new
    /// game) [design, #7797]. `None` until the calendar is noted.
    day_clock: Option<DayClock>,
    /// The drawn weather fade ([`Look`]) moves with every clock reading, not with the half-minute
    /// steps: the volumetric clouds are drawn ([`fade_cadence`]). Off, the steps' cadence. The
    /// game's fade always takes the steps, so GetCurrentWeatherPercent reads the same with the rows
    /// on and off (on main it took this cadence too) [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    pub(crate) smooth_fade: bool,
    /// A drawn fade starting now would be stretched: the Volumetric clouds row on and the archetype
    /// march able to draw whatever the amount (cloud_archetypes.rs `CloudArchetypeReady`, last
    /// frame's), set by [`fade_cadence`] [design, #5492].
    pub(crate) stretch_ready: bool,
    /// The game's TimeScale as `sky_follows_game` last read it (`--play`); `None`: the default
    /// ([`Self::time_scale_now`]).
    pub(crate) game_time_scale: Option<f32>,
    /// Changes the drawn fade made at once (ForceWeather, also to the weather fading in under a
    /// lengthened drawn fade): counted so that the clouds snap with the sky
    /// (cloud_archetypes.rs `CloudAtmosphereState::step`).
    pub(crate) instant_changes: u64,
    /// The hours since the last half-minute step of the last clock reading, smooth or not.
    clock_ahead: f32,
    /// The list (region FormID, `None` for the climate) and its eligible weathers the
    /// last roll was made for.
    rolled_for: Option<(Option<u32>, Vec<u32>)>,
    /// The weather the last roll chose: shown unless a script's weather is.
    pick: u32,
    /// Rolls made so far.
    rolls: u64,
    /// The weather rolls' random state (splitmix64; `--weather-seed`, kept in saves).
    pub rng: u64,
    /// The whole game hour of the last volatility check on [`Self::clock_hours`], with the
    /// clock's source ([`Self::clock_source`]): hours of two sources are not compared
    /// [design, #7924].
    hour_index: Option<(Option<u64>, i64)>,
    /// `--play`: GameDaysPassed as it stood when [`Self::follow_game_clock`] last moved the
    /// sky's hour, for the whole-day wait. It runs on with the hours, so the turn of its whole
    /// part (`days_passed`, at the hour the game began) is no day passing [design, #7924].
    /// `None` until then, and while it is `days_passed` with the hour reads as before.
    days_at_step: Option<f32>,
    /// Gating globals' values as the simulation has them (`--play`).
    live_globals: HashMap<u32, f32>,
    /// A loaded game's weather: kept, without a roll, by the first list it is eligible in.
    resume: Option<u32>,
    /// A lightning flash's light now (linear RGB, added to the ambient light and the
    /// sky's glow; `crate::weather_fx`).
    pub(crate) flash: [f32; 3],
    /// The scripts' wind (SetWindDirection, `fnv_extender::nvse_jip12`): degrees from the
    /// game's +x toward +y; `None` leaves `crate::tree`'s fixed direction.
    pub script_wind: Option<f32>,
    /// The scripts' moon textures by phase (SetMoonTexture), under `textures\`; `None`
    /// leaves the phase's own.
    pub moon_textures: [Option<String>; 8],
    /// A script asked for a lightning flash (TriggerLightningFX); `crate::weather_fx`
    /// draws it.
    pub lightning_request: bool,
    /// Optional `Data\NVSE\Plugins\MoonlightNVSE.ini` configuration (`None` when absent,
    /// leaving nighttime directional light bit-for-bit unchanged).
    pub moonlight: Option<MoonlightConfig>,
    /// Optional `Data\NVSE\Plugins\CloudUpgrade.ini` configuration (`None` when absent,
    /// leaving cloud layer scrolling bit-for-bit unchanged).
    pub cloud_upgrade: Option<CloudUpgradeConfig>,
    /// The direct and ambient light in display values, as [`update_sky`] last wrote the lights
    /// (both lighting modes; [`DisplayLights`]).
    pub display_lights: DisplayLights,
    /// Active Code Mods 0.2 `weather-sky` folded override (`None` = empty-layer fast path).
    pub codemod_override: Option<Box<crate::codemod_weather::CodemodSkyOverride>>,
    /// Saved game clock while a live tool (the Visual Preset Editor) previews another time
    /// of day (`set_preview_hour` / `clear_preview_hour`) [design, #7524]. Never written back
    /// to the game simulation (`sky_follows_game`) or saves.
    preview_clock: Option<PreviewClock>,
    /// Active physical solar arc synced from [`crate::physical_celestial::PhysicalCelestialTuning`]
    /// (`None` uses vanilla's fixed 9°-south path).
    pub celestial_arc: Option<crate::physical_celestial::PhysicalSunArc>,
    /// Active below-horizon visual twilight continuity synced from `PhysicalCelestialTuning`.
    pub celestial_twilight: bool,
    /// Active outdoor ambient contrast multiplier synced from `PhysicalCelestialTuning`
    /// (`None` = neutral `1.0`; read by `physical_ibl.rs` so Physical PBR surfaces follow it too).
    pub celestial_ambient_mul: Option<f32>,
    /// Active nighttime moonlight irradiance multiplier synced from `PhysicalCelestialTuning`
    /// (`None` falls back to `MoonlightNVSE.ini`; read by volumetric clouds).
    pub celestial_moon_mul: Option<f32>,
}

/// Saved clock state during a live tool's temporary time-of-day preview [design, #7524].
#[derive(Clone, Copy, Debug, PartialEq)]
struct PreviewClock {
    hour: f32,
    sun_hour: Option<f32>,
    clock_running: bool,
}

/// An overriding weather region of the worldspace and its weathers.
#[derive(Clone)]
struct RegionList {
    region: RegionWeather,
    choices: Vec<Choice>,
}

/// The weather rolls' seed when `--weather-seed` is not given [engineering choice: a
/// fixed seed keeps every run the same, the smoke tests' included; a save keeps the state].
pub const DEFAULT_WEATHER_SEED: u64 = 0x4E56_5745_4154_4852;

/// The sky's part of a save (nvf_play::save): the weather shown (the start takes it from
/// the save's header), whether a script holds it against the climate and the rolls' random
/// state. All of it is taken as the sky is made ([`SkyState::restore_saved`]), so loading
/// the part later does nothing: by then the sky has rolled from that state and a load
/// script may have released or changed the weather.
pub const SAVE_HOOK: nvf_play::save::SaveHook = nvf_play::save::SaveHook {
    key: "sky",
    save: |w| {
        let s = w.get_resource::<SkyState>()?;
        Some(serde_json::json!({"weather": s.weather.edid, "held": s.script.is_some_and(|sw| sw.hold), "rng": s.rng.to_string()}))
    },
    load: |_, _| {},
    remap: None,
};

/// A weather a script set: held until ReleaseWeatherOverride, or kept until the
/// weather system's next roll after the one it was set under [documented: GECK wiki
/// SetWeather, "the weather will change back in the normal fashion according to the
/// weather system"; hypothesis: "in the normal fashion" is the next roll].
#[derive(Debug, Clone, Copy)]
struct ScriptWeather {
    hold: bool,
    /// [`SkyState::rolls`] when the script set it.
    roll: u64,
}

/// A weather list entry (climate or region) with its weather and gating global.
#[derive(Clone)]
struct Choice {
    weather: Weather,
    chance: i32,
    global: Option<Gate>,
}

/// A gating global: FormID, Editor ID and stored value.
#[derive(Clone)]
struct Gate {
    id: u32,
    edid: Option<String>,
    stored: Option<f32>,
}

impl Choice {
    fn entry(&self) -> WeatherChoice {
        WeatherChoice { weather: self.weather.form_id, chance: self.chance, global: self.global.as_ref().map(|g| g.id) }
    }
}

/// Whether the camera is indoors, the one rule of the outdoor sun's consumers (the sun visibility,
/// the cloud shadows, the volumetric clouds, the light in the air; #5077): the streamer holds an
/// interior cell, or the sky has interior lighting. world.rs sets `Streamer::interior` for every
/// interior but [`SkyState::interior`] only for a cell that brings lighting of its own, so the sky's
/// alone calls a cell without its own lighting outdoors [verified against the code]. Either
/// resource absent counts as not saying indoors; a caller that needs the sky to call it outdoors
/// checks that the sky is there.
pub fn indoors(streamer: Option<&crate::world::Streamer>, sky: Option<&SkyState>) -> bool {
    let streamer_vanilla_interior = streamer.is_some_and(|s| {
        s.interior.is_some_and(|id| {
            !(nvf_play::codemods::host_api::phase3b::CODEMOD_INTERIOR_CELL_FORM_BASE
                ..nvf_play::codemods::host_api::phase3b::CODEMOD_INTERIOR_CELL_FORM_END)
                .contains(&id)
        })
    });
    streamer_vanilla_interior || sky.is_some_and(|s| s.interior.is_some())
}

/// Value of a gating global at `hour`: the simulation's value when it runs, else the
/// stored one; VNight always by the hour, standing in for the one script that drives the
/// Mojave's weather gate: NightQuestScript (FalloutNV.esm) sets VNight to 1 when
/// `GetCurrentTime >= 21 || GetCurrentTime < 4.30`, else to 0 [observed: its source text,
/// SCTX] (the script runs every few seconds, the stand-in keeps runs without `--play` and
/// the hour's edge exact).
fn gate_value(edid: Option<&str>, value: Option<f32>, hour: f32) -> Option<f32> {
    match edid {
        Some(e) if e.eq_ignore_ascii_case("VNight") => Some(if !(4.3..21.0).contains(&hour) { 1.0 } else { 0.0 }),
        _ => value,
    }
}

/// The next number in 0..1 of a splitmix64 stream.
fn next_unit(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u64 << 24) as f32
}

/// One weather's part of the fog the sky draws ([`SkyState::weather_fogs`]): near, far, power
/// and strength (0..1, the share of the drawn fog colour's alpha it carries).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WeatherFog {
    pub near: f32,
    pub far: f32,
    pub power: f32,
    pub strength: f32,
}

impl SkyState {
    /// The worldspace's climate (or its parent's) and the weather: `pinned` (`--weather`)
    /// for good, else `start` (a loaded game's) or the climate's most likely, followed by
    /// the rolls from the first frame on ([`weather_region`]).
    pub fn new(world: &WorldData, pinned: Option<&str>, start: Option<&str>, hour: f32, seed: u64) -> Result<SkyState, String> {
        let ws = world.index.worldspaces.get(&world.world).ok_or("worldspace not in the world index")?;
        let clim_id = ws
            .climate
            .or_else(|| ws.parent.and_then(|p| world.index.worldspaces.get(&p)).and_then(|p| p.climate))
            .ok_or("worldspace has no climate")?;
        SkyState::with_climate(world, clim_id, pinned, start, hour, seed)
    }

    /// The sky of the start, when the start worldspace's own cannot be made (no climate,
    /// or one that is unreadable or lists no weather: a broken mod). Travel keeps the
    /// previous worldspace's sky then (worldspace.rs); at the start there is none, so the
    /// climate of another worldspace stands in: WastelandNV's, else the first (by FormID)
    /// that works [hypothesis: our fallback, not the original's behaviour].
    pub fn fallback(world: &WorldData, pinned: Option<&str>, start: Option<&str>, hour: f32, seed: u64) -> Result<SkyState, String> {
        let mut spaces: Vec<_> = world.index.worldspaces.values().filter_map(|w| Some((w.form_id, w.climate?, w.edid.as_deref()))).collect();
        spaces.sort_by_key(|&(id, _, edid)| (!edid.is_some_and(|e| e.eq_ignore_ascii_case("WastelandNV")), id));
        for (id, clim, _) in spaces {
            if let Ok(s) = SkyState::with_climate(world, clim, pinned, start, hour, seed) {
                info!("sky: the start uses worldspace {id:08X}'s climate");
                return Ok(s);
            }
        }
        Err("no worldspace in the load order has a usable climate".into())
    }

    /// [`SkyState::new`] with climate `clim_id`.
    pub fn with_climate(world: &WorldData, clim_id: u32, pinned: Option<&str>, start: Option<&str>, hour: f32, seed: u64) -> Result<SkyState, String> {
        let clim = climate(world.lo, world.schema, clim_id).ok_or("climate unreadable")?;
        let most_likely = || default_weather(&clim, |g| global_value(world.lo, world.schema, g)).ok_or("climate lists no weather");
        let wid = match (pinned, start) {
            (Some(n), _) => find_weather(world, n).ok_or_else(|| format!("no weather {n}"))?,
            (None, Some(n)) => match find_weather(world, n) {
                Some(id) => id,
                None => {
                    warn!("weather: the saved weather {n} is not in the load order; the climate's instead");
                    most_likely()?
                }
            },
            (None, None) => most_likely()?,
        };
        let load = |list: &[WeatherChoice]| -> Vec<Choice> {
            list.iter()
                .filter_map(|c| {
                    let global = c.global.map(|g| Gate { id: g, edid: global_edid(world, g), stored: global_value(world.lo, world.schema, g) });
                    Some(Choice { weather: weather(world.lo, world.schema, c.weather)?, chance: c.chance, global })
                })
                .collect()
        };
        let (choices, regions) = if pinned.is_some() {
            (Vec::new(), Vec::new())
        } else {
            let regions: Vec<RegionList> = world
                .weather_regions
                .iter()
                .filter(|r| r.overrides() && r.world == Some(world.world))
                .map(|r| RegionList { choices: load(&r.weathers), region: r.clone() })
                .filter(|r| !r.choices.is_empty())
                .collect();
            (load(&clim.weathers), regions)
        };
        let w = weather(world.lo, world.schema, wid).ok_or("weather unreadable")?;
        let world_image_space_id = worldspace_image_space_id(world);
        let image_space = world_image_space_id.and_then(|id| {
            let c = image_space(world.lo, world.schema, id);
            info!("image space {id:#010x}: {c:?}");
            c
        });
        let adapters = choices
            .iter()
            .chain(regions.iter().flat_map(|r| &r.choices))
            .map(|c| &c.weather)
            .chain(std::iter::once(&w))
            .map(|w| {
                let ids = weather_adapters(world.lo, world.schema, w);
                (w.form_id, ids.map(|id| id.and_then(|id| adapter(world.lo, world.schema, id))))
            })
            .collect();
        Ok(SkyState {
            climate: clim,
            weather: w,
            hour,
            fog_override: None,
            interior: None,
            interior_grade: None,
            shadows: false,
            shadow_distance: DEFAULT_SHADOW_DISTANCE,
            shadow_reach: 1.0,
            shadow_layout: CascadeLayout::Quality,
            no_interior_sun_shadows: false,
            grade: true,
            time_scale: 0.0,
            clock_running: false,
            days_passed: 0.0,
            keep_once: false,
            prev: None,
            fade: 1.0,
            look: Look::default(),
            choices,
            image_space,
            world_image_space_id,
            weather_fog_overrides: HashMap::new(),
            weather_visual_overrides: WeatherVisualOverrides::default(),
            adapters,
            changed: true,
            script: None,
            pinned: pinned.is_some(),
            regions,
            source: None,
            placed: false,
            region_cell: None,
            clock_seen: false,
            sun_hour: None,
            day_clock: None,
            smooth_fade: false,
            stretch_ready: false,
            game_time_scale: None,
            instant_changes: 0,
            clock_ahead: 0.0,
            rolled_for: None,
            pick: wid,
            rolls: 0,
            rng: seed,
            hour_index: None,
            days_at_step: None,
            live_globals: HashMap::new(),
            resume: start.map(|_| wid),
            flash: [0.0; 3],
            script_wind: None,
            moon_textures: Default::default(),
            lightning_request: false,
            moonlight: None,
            cloud_upgrade: None,
            display_lights: DisplayLights::default(),
            codemod_override: None,
            preview_clock: None,
            celestial_arc: None,
            celestial_twilight: false,
            celestial_ambient_mul: None,
            celestial_moon_mul: None,
        })
    }

    /// [documented: GECK wiki ForceWeather / SetWeather / ReleaseWeatherOverride]
    /// An override lasts until released. [hypothesis, #1997; observer check 209 in
    /// docs/handoff/observer-checks.md] This also holds across worldspace doors.
    /// [design: worldspace.rs::carry_sky] Keep override visuals and their adapters,
    /// including an unfinished fade, without importing the old climate's roll lists.
    pub(crate) fn carry_weather_from(&mut self, from: &SkyState) {
        // The clock goes on in the same step: what it has read of it, and given the fade.
        if self.hour == from.real_hour() {
            (self.clock_ahead, self.look.fade_given) = (from.clock_ahead, from.look.fade_given);
        }
        // What the renderer and the game's clock are doing goes on too: the fade's cadence (the
        // volume is still drawn: no false turn of the stretch), the TimeScale, and the count of
        // instant changes (a new count would snap the clouds) [design, #5492]. The drawn fade's
        // stretch goes on with it, below.
        (self.smooth_fade, self.stretch_ready, self.game_time_scale, self.instant_changes) = (from.smooth_fade, from.stretch_ready, from.game_time_scale, from.instant_changes);
        // A script's weather not held is the weather system's to change: into a worldspace
        // of another climate it does not come (#6097: Lonesome Road's forced weather
        // went on into the Mojave, whose volatility of 0 never rolls it away) [hypothesis].
        let unheld_elsewhere = from.script.is_some_and(|sw| !sw.hold) && from.climate.form_id != self.climate.form_id && !from.pinned;
        if unheld_elsewhere {
            info!("weather: {} ({:08X}), a script's and not held, stays behind in the other climate", from.weather.edid.as_deref().unwrap_or("?"), from.weather.form_id);
        }
        if (from.script.is_none() && !from.pinned) || unheld_elsewhere {
            // A fade under way is not carried: this sky shows its own weather at once, so a drawn
            // fade left behind is counted as a change at once and the clouds snap with it (a weather
            // of the same FormID as the fade's target would otherwise leave them easing from the
            // fade's blend), and no stretch is left on a sky that is not fading [design, #5492].
            if from.look.prev.is_some() {
                self.instant_changes = from.instant_changes.wrapping_add(1);
            }
            return;
        }
        self.pinned = from.pinned;
        self.resume = from.resume;
        self.script = from.script.map(|sw| ScriptWeather { roll: self.rolls, ..sw });
        self.weather = from.weather.clone();
        self.prev = from.prev.clone();
        self.fade = from.fade;
        // The drawn fade goes on with it; the clock's share given goes on only in the same step
        // (above).
        self.look = Look { fade_given: self.look.fade_given, ..from.look.clone() };
        for w in std::iter::once(&self.weather).chain(self.prev.iter()).chain(self.look.prev.iter()) {
            if let Some(a) = from.adapters.get(&w.form_id) {
                self.adapters.insert(w.form_id, *a);
            }
        }
        self.changed = true;
        if self.script.is_some_and(|sw| sw.hold) {
            info!("weather: {} ({:08X}) held after sky replacement", self.weather.edid.as_deref().unwrap_or("?"), self.weather.form_id);
        }
    }

    /// Preserve the sampled cell and region across a climate-only rebuild [design,
    /// #2531; `worldspace::script_sky`]. Rebind the source by FormID into the new list.
    /// An invalidated travel placement stays invalidated (`Self::set_interior`).
    /// The caller seeds current live gates before this selects weather [design, #2531;
    /// `worldspace::carry_climate_sky`].
    pub(crate) fn carry_region_placement(&mut self, from: &Self) {
        self.region_cell = from.region_cell;
        self.source = from.source.and_then(|i| self.regions.iter().position(|r| r.region.form_id == from.regions[i].region.form_id));
        self.placed = from.placed;
        if self.region_cell.is_some() {
            self.follow_climate(true);
        }
    }

    /// A loaded game's part of the sky ([`SAVE_HOOK`]), before the first look at the weather
    /// lists ([`SkyState::place`]): a hold set after that look would hold what its roll
    /// chose. Only the weather the save holds is held: the sky starts on another when that
    /// one is gone from the load order or `--weather` names one, and nothing asked to hold
    /// those.
    pub fn restore_saved(&mut self, saved: &serde_json::Value) {
        if let Some(r) = saved.get("rng").and_then(serde_json::Value::as_str).and_then(|r| r.parse().ok()) {
            self.rng = r;
        }
        let held = saved.get("held").and_then(serde_json::Value::as_bool) == Some(true);
        let showing = saved.get("weather").and_then(serde_json::Value::as_str).is_some_and(|w| self.weather.edid.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(w)));
        if held && showing {
            self.script = Some(ScriptWeather { hold: true, roll: self.rolls });
        }
    }

    /// Use the same unplaced sky and saved weather as a cold load. The display
    /// settings have already been applied to this worker's live sky.
    pub(crate) fn restore_pilot_start(&mut self, start: &Self, saved: Option<&serde_json::Value>) {
        let mut fresh = start.clone();
        fresh.shadows = self.shadows;
        fresh.shadow_distance = self.shadow_distance;
        fresh.shadow_reach = self.shadow_reach;
        fresh.shadow_layout = self.shadow_layout;
        fresh.grade = self.grade;
        fresh.celestial_arc = self.celestial_arc;
        fresh.celestial_twilight = self.celestial_twilight;
        fresh.celestial_ambient_mul = self.celestial_ambient_mul;
        fresh.celestial_moon_mul = self.celestial_moon_mul;
        if let Some(saved) = saved {
            fresh.restore_saved(saved);
        }
        // A cold load starts the clouds afresh; this sky replaces the live one in place, so its
        // change is counted as one at once and the clouds snap to it (`CloudAtmosphereState`
        // goes on) [design, #5492].
        fresh.instant_changes = self.instant_changes.wrapping_add(1);
        *self = fresh;
    }

    /// Follow the sampled region (FormID; `Some(None)`: climate), or keep the list
    /// indoors (`None`). Placement can snap without repeating startup [design, #2531].
    pub fn place(&mut self, at: Option<Option<u32>>, instant: bool) {
        let first = !self.placed;
        self.placed = true;
        // Said here, not in `new`, which runs before the log is set up.
        if first {
            let real_hour = self.real_hour();
            info!("weather: the sky starts on day {:.0} at {:02}:{:02}", self.days_passed, real_hour as u32 % 24, (real_hour.fract() * 60.0) as u32);
        }
        if first && !self.regions.is_empty() {
            let names: Vec<String> = self
                .regions
                .iter()
                .map(|r| format!("{} (priority {}, {} weathers)", r.region.edid.as_deref().unwrap_or("?"), r.region.priority, r.choices.len()))
                .collect();
            info!("weather: {} region(s) override the climate here: {}", self.regions.len(), names.join(", "));
        }
        if first && self.script.is_some_and(|sw| sw.hold) {
            info!("load: the weather stays held as a script left it");
        }
        if first {
            if let Some(ml) = self.moonlight {
                info!(
                    "sky: loaded {MOONLIGHT_INI_PATH} (bMoonPhaseBrightness={}, mults={:?})",
                    ml.phase_brightness, ml.phase_mults
                );
            }
            if let Some(cu) = self.cloud_upgrade {
                info!(
                    "sky: loaded {CLOUD_UPGRADE_INI_PATH} (Speed={}, MaxSpeed={}, Volatility={})",
                    cu.speed, cu.max_speed, cu.volatility
                );
            }
        }
        if let Some(region) = at {
            self.source = region.and_then(|f| self.regions.iter().position(|r| r.region.form_id == f));
        }
        self.follow_climate(instant || first || !self.clock_seen);
        // A release waits for the roll after this one, not for the start's own.
        if let Some(sw) = self.script.as_mut().filter(|_| first) {
            sw.roll = self.rolls;
        }
    }

    /// Sample the outline on exterior cell entry, holding the result within that cell
    /// [observed: captures run15b_w and run15b_w2, 2026-11-15; world.md §6, #2531].
    /// A fresh or invalidated placement snaps; walking across a cell border fades
    /// [observed: same captures, script MoveTo versus walking; hypothesis: other Travel].
    fn place_outdoors(&mut self, regions: &[RegionWeather], world: u32, x: f32, y: f32) {
        let cell = (world, fnv_world::cell_of(x, y));
        if self.region_cell == Some(cell) {
            return;
        }
        let instant = self.region_cell.is_none_or(|(previous_world, _)| previous_world != world);
        self.region_cell = Some(cell);
        let inside = fnv_world::sky::region_at(regions, world, x, y)
            .map(|r| r.form_id)
            .filter(|f| self.regions.iter().any(|r| r.region.form_id == *f));
        let now = self.source.map(|i| self.regions[i].region.form_id);
        if instant || !self.placed || inside != now {
            self.place(Some(inside), instant);
        }
    }

    /// The camera's region, if the place has been looked at.
    pub fn region(&self) -> Option<&str> {
        self.source.map(|i| self.regions[i].region.edid.as_deref().unwrap_or("?"))
    }

    /// The gating globals of the lists, to read from the simulation.
    pub fn gate_globals(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.choices.iter().chain(self.regions.iter().flat_map(|r| &r.choices)).filter_map(|c| c.global.as_ref().map(|g| g.id)).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// A gating global's value as the simulation has it; a change looks at the lists again.
    pub fn set_live_global(&mut self, id: u32, v: f32) {
        if self.live_globals.insert(id, v) != Some(v) {
            self.follow_climate(!self.clock_seen);
        }
    }

    /// The list followed now: the region's or the climate's, and its name.
    fn list(&self) -> (&[Choice], String) {
        match self.source {
            Some(i) => {
                let r = &self.regions[i].region;
                (&self.regions[i].choices, format!("region {} (priority {})", r.edid.as_deref().unwrap_or("?"), r.priority))
            }
            None => (&self.choices, format!("climate {}", self.climate.edid.as_deref().unwrap_or("?"))),
        }
    }

    /// The entries of the list followed that a roll draws from now.
    fn eligible_now(&self) -> Vec<WeatherChoice> {
        let (list, _) = self.list();
        let h = self.real_hour();
        let entries: Vec<WeatherChoice> = list.iter().map(Choice::entry).collect();
        eligible(&entries, |g| {
            let gate = list.iter().find_map(|c| c.global.as_ref().filter(|x| x.id == g))?;
            gate_value(gate.edid.as_deref(), self.live_globals.get(&g).copied().or(gate.stored), h)
        })
    }

    /// Follow the weather system (docs/spec-notes/world.md §6 "Choosing a weather"): roll
    /// again when the list followed or its eligible weathers change, or when the
    /// climate's volatility calls for it at a whole game hour; show the pick unless a
    /// script's weather holds. A change fades, or is at once with `instant`.
    fn follow_climate(&mut self, instant: bool) {
        if self.pinned || !self.placed {
            return;
        }
        let real_hour = self.real_hour();
        let src = self.source.map(|i| self.regions[i].region.form_id);
        let el = self.eligible_now();
        let key = (src, el.iter().map(|w| w.weather).collect::<Vec<u32>>());
        // The player's Improved Weather tweak: after a short fast travel nothing rolls,
        // the hours it took and a new region alike, and the weather shown stays
        // [design: docs/design/tweaks.md].
        if self.keep_once && self.clock_seen {
            self.keep_once = false;
            self.rolled_for = Some(key);
            self.hour_index = Some(self.hour_index_now());
            self.pick = self.weather.form_id;
            info!("weather: kept through a short fast travel (tweak)");
            return;
        }
        let mut why = None;
        if self.rolled_for.as_ref() != Some(&key) {
            why = Some(match &self.rolled_for {
                None => "at the start",
                Some((s, _)) if *s != src && src.is_some() => "on entering the region",
                Some((s, _)) if *s != src => "on leaving a weather region",
                _ => "as the weathers open to it changed",
            });
            if let Some(p) = self.resume.take().filter(|p| key.1.contains(p)) {
                self.pick = p;
                self.rolled_for = Some(key.clone());
                why = None;
                info!("weather: {} kept from the saved game ({})", self.name_of(p), self.list().1);
            }
        }
        let (source, idx) = self.hour_index_now();
        if why.is_none() && self.climate.volatility > 0 {
            if let Some((_, prev)) = self.hour_index.filter(|&(s, p)| s == source && idx > p) {
                for _ in prev..idx.min(prev + 24) {
                    if roll_due(self.climate.volatility, next_unit(&mut self.rng)) {
                        why = Some("by the climate's volatility");
                        break;
                    }
                }
            }
        }
        self.hour_index = Some((source, idx));
        if let Some(why) = why {
            let u = next_unit(&mut self.rng);
            if let Some(p) = roll(&el, u) {
                self.pick = p;
                self.rolls += 1;
                let total: i32 = el.iter().map(|w| w.chance.max(0)).sum();
                let chance = el.iter().find(|w| w.weather == p).map_or(0, |w| w.chance);
                info!(
                    "weather roll: {} ({chance} of {total} among {} eligible) from {} {why}, at {:02}:{:02}",
                    self.name_of(p),
                    el.len(),
                    self.list().1,
                    real_hour as u32 % 24,
                    (real_hour.fract() * 60.0) as u32
                );
            }
            self.rolled_for = Some(key);
        }
        if let Some(sw) = self.script {
            if sw.hold || sw.roll == self.rolls {
                return;
            }
            self.script = None;
            info!("weather: the climate takes over from the script's weather");
        }
        let pick = self.pick;
        if pick == self.weather.form_id {
            if instant {
                // A fade to the pick ended at once: the game's as main; the drawn one's end is
                // counted as a change at once, so the clouds snap with the sky
                // ([`Self::finish_look_fade`], #5492).
                self.prev = None;
                self.fade = 1.0;
                self.finish_look_fade();
                self.look.fade = 1.0;
            }
            return;
        }
        if let Some(next) = self.weather_by_id(pick) {
            self.switch_to(next, instant);
        }
    }

    /// A weather of the lists by FormID.
    fn weather_by_id(&self, id: u32) -> Option<Weather> {
        self.choices.iter().chain(self.regions.iter().flat_map(|r| &r.choices)).find(|c| c.weather.form_id == id).map(|c| c.weather.clone())
    }

    fn name_of(&self, id: u32) -> String {
        match self.choices.iter().chain(self.regions.iter().flat_map(|r| &r.choices)).find(|c| c.weather.form_id == id) {
            Some(c) => c.weather.edid.clone().unwrap_or_else(|| format!("{id:08X}")),
            None => format!("{id:08X}"),
        }
    }

    /// Show `w`: a fade from the weather shown, or at once. A change while a fade is under
    /// way starts from what the screen shows: back to the weather fading out, the fade
    /// turns round where it stands; to a third one, it fades from whichever of the two
    /// shows more (crossing a region's edge and back mid-fade jumped the whole way).
    fn switch_to(&mut self, w: Weather, instant: bool) {
        let h = self.real_hour();
        self.fade_to(w, instant);
        info!("weather: {} at {:02}:{:02}", self.weather.edid.as_deref().unwrap_or("?"), h as u32, (h.fract() * 60.0) as u32);
        self.changed = true;
    }

    /// Make `w` the weather and set the fade to it ([`SkyState::switch_to`]). The game's fade and
    /// the drawn one ([`Look`]) take the change by the same rules ([`fade_change`]), each on its
    /// own fraction: in a stretched fade the two stand apart, so a third weather may take a
    /// different outgoing weather for each, and the picture jump as on main [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    /// The game's fade is never stretched.
    fn fade_to(&mut self, w: Weather, instant: bool) {
        // A change in the second the drawn fade eases to the game's ends the ease: the drawn fade
        // takes the game's first, so with the row off the two stay the same [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
        self.end_catch_up();
        let old = std::mem::replace(&mut self.weather, w);
        let to = self.weather.form_id;
        (self.prev, self.fade, _) = fade_change(self.prev.take(), self.fade, &old, to, instant);
        // A drawn fade turned round where it stands keeps its stretch (and so its curve, which a
        // turn leaves continuous); one from the start takes the stretch in force now, and keeps it
        // to its end ([`Look::stretched`]).
        self.look.change(&old, to, instant, self.stretch_ready);
        if instant {
            self.instant_changes = self.instant_changes.wrapping_add(1);
        } else {
            // The drawn rain's moment is the new fade's (or the turned one's) to find again.
            self.note_look_precipitation();
        }
    }

    /// End the drawn fade under way at once (ForceWeather to the weather fading in under a
    /// lengthened drawn fade, a jump of the clock), counted as an instant change so the clouds
    /// snap with the sky. The game's fade is the caller's.
    fn finish_look_fade(&mut self) {
        if self.look.finish() {
            self.changed = true;
            self.instant_changes = self.instant_changes.wrapping_add(1);
        }
    }

    /// Test aid: put the game's fade and the drawn one at `prev` and `fade` together, as a fixture
    /// that sets `prev` and `fade` would have before the two were split (#5492).
    #[cfg(test)]
    pub(crate) fn set_fade_both(&mut self, prev: Option<Weather>, fade: f32) {
        (self.look.prev, self.look.fade) = (prev.clone(), fade);
        (self.prev, self.fade) = (prev, fade);
    }

    /// The game's TimeScale in force (game seconds per real second): the game's own under
    /// `--play`, else [`DEFAULT_TIME_SCALE`]. The time-lapse (`--time-scale`) keeps it too: its
    /// fast clock is game time, and the 90 real seconds of a stretched fade would be many game
    /// hours of it, a fade spanning days of a recording [design, #5492].
    pub(crate) fn time_scale_now(&self) -> f32 {
        self.game_time_scale.unwrap_or(DEFAULT_TIME_SCALE)
    }

    /// The game hours the drawn fade to the weather shown takes ([`fade_length_hours`]): a
    /// script's override, else the weather's own, lengthened by 90 real seconds at
    /// [`Self::time_scale_now`] while [`Look::stretched`]. The game's fade takes the same
    /// without the stretch ([`Self::advance_fade`]).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn look_fade_length_hours(&self) -> f32 {
        fade_length_hours(&self.weather, self.weather_visual_overrides.transition_seconds, self.look.stretched, self.time_scale_now())
    }

    /// The drawn fade under way is lengthened: stretched ([`Look::stretched`]) and with no
    /// script's transition time, which is taken as asked ([`fade_length_hours`]). The cloud terms
    /// take the shaped path only then (cloud_archetypes.rs `fade_curve_for`): on a script's 10 s
    /// fade the shaped clouds trailed the sky [design, #5492]. So too the drawn rain's one moment
    /// (the precipitation, the ripples, the outgoing rain), the lightning drawn waiting for the
    /// rain, the ground haze's blend and ForceWeather ending the drawn fade: a fade of a script's
    /// length keeps main's rules. The game's fade is never lengthened.
    pub(crate) fn look_lengthened(&self) -> bool {
        self.look.lengthened(self.weather_visual_overrides.transition_seconds)
    }

    /// The log's words for where [`Self::look_fade_length_hours`] comes from.
    fn fade_length_reason(&self) -> String {
        match (self.weather_visual_overrides.transition_seconds, self.look.stretched) {
            (Some(_), _) => "a script's transition time".to_string(),
            (None, true) => format!("the weather's own {:.4}, lengthened by 90 real seconds while the archetype clouds are drawn", self.weather.transition_hours()),
            (None, false) => "the weather's own".to_string(),
        }
    }

    /// A script's weather (SetWeather fades to it, ForceWeather is `instant`), held
    /// against the weather system with `hold` until [`SkyState::release_script_weather`].
    pub fn script_weather(&mut self, w: Weather, adapters: [Option<Adapter>; 6], instant: bool, hold: bool) {
        self.adapters.entry(w.form_id).or_insert(adapters);
        self.script = Some(ScriptWeather { hold, roll: self.rolls });
        info!(
            "weather: {} by a script ({}{})",
            w.edid.as_deref().unwrap_or("?"),
            if instant { "at once" } else { "fading in" },
            if hold { ", held until released" } else { "" }
        );
        if w.form_id == self.weather.form_id {
            // ForceWeather to the weather already fading in: the game's fade goes on, as main
            // (which returned here). A lengthened drawn fade ends at once (a minute and a half of it
            // left running would be no ForceWeather), counted so the clouds snap with it; a drawn
            // fade not lengthened goes on with the game's [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
            if instant && self.look_lengthened() {
                self.finish_look_fade();
            }
            return;
        }
        self.fade_to(w, instant);
        self.changed = true;
    }

    /// ReleaseWeatherOverride: a weather a script holds (the override flag) ends, and the
    /// climate's (or region's) pick shows again, fading in [documented: GECK wiki
    /// ReleaseWeatherOverride, "resume normal dynamic operation"; observed: the original
    /// changed back within 30 loops, capture o36f_weather2_6097]. A script's weather that
    /// was never held is left as it is: the original kept NVHooverDamWeather, forced
    /// without the flag, 2.3 game hours after a release; it gives way at the weather
    /// system's next roll (a MoveTo into another region ended it) [observed: same capture,
    /// world.md §6 "Choosing a weather", #6097].
    pub fn release_script_weather(&mut self) {
        match self.script {
            Some(sw) if !sw.hold => {
                info!("weather: a script releases the weather, which is not held: it stays until the next roll");
                return;
            }
            Some(_) => {
                self.script = None;
                info!("weather: a script releases its weather");
            }
            None => {}
        }
        self.follow_climate(false);
    }

    /// Light a lightning flash adds now (linear RGB; zero when none).
    pub fn set_flash(&mut self, flash: [f32; 3]) {
        if flash != self.flash {
            self.flash = flash;
            self.changed = true;
        }
    }

    /// The weather shown is rainy (WTHR DATA) and its change is over (IsRaining): the game's fade,
    /// as main, whatever is drawn; under a stretched drawn fade scripts may say rain up to 90 s
    /// before the picture shows it [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    pub fn raining(&self) -> bool {
        self.weather.rainy && self.prev.is_none()
    }

    /// Under a lengthened drawn fade, the weather fading out on screen is rainy and its rain still
    /// falls: the drawn fade is short of its precipitation "end fade out" share, where `weather_fx`
    /// stops that rain (`fade_share_on`, `Role::Outgoing`). So under the stretch the drawn rain's
    /// end is one moment: the rain and the ripples stop together; not lengthened, the ripples stop
    /// from the fade's start, as before. The scripts' IsRaining keeps main's rule ([`Self::raining`])
    /// [design, #5492].
    pub(crate) fn look_outgoing_rain_falls(&self) -> bool {
        self.look_lengthened() && self.look.prev.as_ref().is_some_and(|p| p.rainy && self.look.fade < f32::from(p.precipitation_fade.1) / 255.0)
    }

    /// Latch [`Look::precipitation_begun`] once a lengthened drawn fade has crossed the shown
    /// weather's precipitation share (after every move of the drawn fade and at its start).
    fn note_look_precipitation(&mut self) {
        let share = self.precipitation_share();
        self.look.note_precipitation(share, self.weather_visual_overrides.transition_seconds);
    }

    /// The share of the fade at which the shown weather's precipitation begins (its WTHR
    /// "precipitation begin fade in" byte over 255; `weather_fx::fade_share_on`).
    pub(crate) fn precipitation_share(&self) -> f32 {
        f32::from(self.weather.precipitation_fade.0) / 255.0
    }

    /// Rain falls on the water now (ripples.rs), by the drawn fade: the shown weather is rainy, from
    /// the fade's start as before, or under the stretch from [`Look::precipitation_begun`]. Under
    /// the stretch also while the outgoing weather's rain falls ([`Self::look_outgoing_rain_falls`])
    /// [design, #5492].
    pub(crate) fn rain_on_water(&self) -> bool {
        (self.weather.rainy && (!self.look_lengthened() || self.look.precipitation_begun())) || self.look_outgoing_rain_falls()
    }

    /// Set the hour; `instant` skips weather fades (a jump rather than time passing).
    pub fn set_hour(&mut self, hour: f32, instant: bool) {
        self.hour = hour.rem_euclid(24.0);
        self.sun_hour = None;
        (self.clock_ahead, self.look.fade_given) = (0.0, 0.0);
        self.follow_climate(instant);
        self.changed = true;
    }

    /// Loaded weathers (active, climate choices, and overriding region lists), sorted for UI selection.
    pub fn available_weathers(&self) -> Vec<(u32, String)> {
        let mut out: Vec<(u32, String)> = Vec::new();
        let mut push_w = |w: &Weather| {
            if !out.iter().any(|(id, _)| *id == w.form_id) {
                let name = w
                    .edid
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{:08X}", w.form_id));
                out.push((w.form_id, name));
            }
        };
        push_w(&self.weather);
        for c in &self.choices {
            push_w(&c.weather);
        }
        for r in &self.regions {
            for c in &r.choices {
                push_w(&c.weather);
            }
        }
        out.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// Select a loaded weather by FormID (or release back to climate/region rules when `None`).
    pub fn select_overlay_weather(&mut self, form_id: Option<u32>) {
        let Some(id) = form_id else {
            self.release_script_weather();
            return;
        };
        let found = self
            .choices
            .iter()
            .chain(self.regions.iter().flat_map(|r| &r.choices))
            .map(|c| &c.weather)
            .chain(std::iter::once(&self.weather))
            .find(|w| w.form_id == id)
            .cloned();
        if let Some(w) = found {
            let adapters = self.adapters.get(&id).copied().unwrap_or_default();
            self.script_weather(w, adapters, true, true);
        }
    }

    /// Whether a temporary live-tool time-of-day preview override is active [design, #7524].
    pub fn is_previewing_hour(&self) -> bool {
        self.preview_clock.is_some()
    }

    /// The original outdoor hour saved when the active temporary preview began, if any.
    pub fn preview_saved_hour(&self) -> Option<f32> {
        self.preview_clock.map(|c| c.hour)
    }

    /// The real (non-preview) game hour: the saved clock hour while a live tool previews
    /// another time of day, or [`Self::hour`] otherwise [design, #7524]. Non-visual
    /// observers (Code Mods weather ticks, cloud atmosphere jump tracking, worldspace
    /// rebuilds) read this so preview scrubbing never perturbs simulation state.
    pub fn real_hour(&self) -> f32 {
        self.preview_clock.map_or(self.hour, |c| c.hour)
    }

    /// Carry the real (non-preview) clock state from `from` onto a rebuilt [`SkyState`]
    /// (`worldspace.rs::carry_sky`) [design, #7524].
    pub(crate) fn carry_clock_from(&mut self, from: &SkyState) {
        self.clock_running = from.preview_clock.map_or(from.clock_running, |c| c.clock_running);
        if self.hour == from.real_hour() {
            self.sun_hour = from.preview_clock.map_or(from.sun_hour, |c| c.sun_hour);
        }
        // The game's clock as it stood, so a rebuild moves it by nothing [design, #7797].
        self.day_clock = from.day_clock;
        self.days_at_step = from.days_at_step;
    }

    /// `--play` (`sky_follows_game`): note the game's calendar, read from the simulation's
    /// world `world` (`fnv_sim::World::instance_id`), for [`Self::clock_hours`]: the date's
    /// [`calendar_day_count`] * 24 plus GameHour, so the same moment of a game gives the same
    /// clock in any session [design, #7797]. GameHour is taken as `FineClock::advance` (the
    /// clock of every frame) takes it: as stored, also outside 0..24 (a script can write 25 at
    /// 23:00, and the date rolls only at the next advance; -1 counts up to 0 with no roll), so
    /// the clock runs on through both; a GameHour that is not finite counts as 0, as there. A
    /// part beyond ±1e7 (only an absurd value a script wrote) is not noted, and the clock holds.
    pub(crate) fn note_calendar(&mut self, c: &fnv_sim::clock::Calendar, world: u64) {
        const LIMIT: i64 = 10_000_000;
        let (year, month, day) = (c.year as i64, c.month as i64, c.day as i64);
        let hour = if c.hour.is_finite() { f64::from(c.hour) } else { 0.0 };
        if [year, month, day].iter().any(|v| v.unsigned_abs() > LIMIT as u64) || hour.abs() > LIMIT as f64 {
            return;
        }
        self.day_clock = Some(DayClock { world, hours: calendar_day_count(year, month, day) * 24.0 + hour });
    }

    /// The game clock in hours for the clouds' time jumps (cloud_archetypes.rs
    /// `advance_cloud_atmosphere`), the climate's volatility hour ([`Self::follow_climate`])
    /// and the code mods' weather tick (codemod_anim.rs `weather_clock_quantum`): continuous through noon and midnight in ordinary play, a
    /// step for a wait, a sleep, a fast travel or a script setting the clock. From the noted
    /// calendar ([`Self::note_calendar`]); before any note (and in the time-lapse, whose clock,
    /// `update_sky`, turns `days_passed` at midnight itself) `days_passed` * 24 plus the hour
    /// [design, #7797].
    pub(crate) fn clock_hours(&self) -> f64 {
        self.day_clock.map_or_else(|| f64::from(self.days_passed) * 24.0 + f64::from(self.real_hour()), |d| d.hours)
    }

    /// Which clock [`Self::clock_hours`] reads: `None` for `days_passed` * 24 plus the hour,
    /// else the simulation world the calendar was noted from. Clocks of two sources are not
    /// compared (cloud_archetypes.rs `CloudAtmosphereState::follow_clock_source`): the first
    /// note, and a restored save, whose globals arrive in a new world under the loading screen
    /// (nvf-play script.rs `restore_save`), are no time jump [design, #7797].
    pub(crate) fn clock_source(&self) -> Option<u64> {
        self.day_clock.map(|d| d.world)
    }

    /// The clock the clouds' day keys follow (cloud_archetypes.rs `sky_cloud_day`), in days: once
    /// the calendar is noted ([`Self::note_calendar`]), [`Self::clock_hours`] over 24, the date's
    /// [`calendar_day_count`] plus the hour over 24, so a date is given the same number in any
    /// session and save; otherwise the whole part of `days_passed` plus the real hour over 24 (not a
    /// time-of-day preview), as [`Self::clock_hours`] reads it,
    /// which the time-lapse clock (`update_sky`) turns at midnight itself [design]. Continuous
    /// where [`Self::clock_hours`] is (an hour a script wrote outside 0..24 included).
    pub(crate) fn cloud_day_clock(&self) -> f64 {
        match self.day_clock {
            Some(_) => self.clock_hours() / 24.0,
            None => f64::from(self.days_passed).floor() + f64::from(self.real_hour()) / 24.0,
        }
    }

    /// The whole game hour the climate's volatility counts ([`Self::clock_hours`], which runs
    /// on through noon and midnight) and the clock's source [design, #7924].
    fn hour_index_now(&self) -> (Option<u64>, i64) {
        (self.clock_source(), self.clock_hours().floor() as i64)
    }

    /// Temporarily preview `hour` outdoors without rolling weather, advancing `days_passed`,
    /// or mutating the game simulation clock (`sky_follows_game` skips syncing while active)
    /// [design, #7524]. Returns `false` indoors or on non-finite input.
    pub fn set_preview_hour(&mut self, hour: f32) -> bool {
        if self.interior.is_some() || !hour.is_finite() {
            return false;
        }
        if self.preview_clock.is_none() {
            self.preview_clock = Some(PreviewClock { hour: self.hour, sun_hour: self.sun_hour, clock_running: self.clock_running });
            self.clock_running = false;
        }
        self.hour = hour.rem_euclid(24.0);
        self.sun_hour = None;
        self.changed = true;
        true
    }

    /// End any temporary time-of-day preview and restore the saved `(hour, sun_hour,
    /// clock_running)` [design, #7524]. Returns the restored hour if a preview was active.
    pub fn clear_preview_hour(&mut self) -> Option<f32> {
        let saved = self.preview_clock.take()?;
        self.hour = saved.hour;
        self.sun_hour = saved.sun_hour;
        self.clock_running = saved.clock_running;
        self.changed = true;
        Some(saved.hour)
    }

    /// Keep the weather through the next change the sky would make (the Improved Weather
    /// tweak's short trip).
    pub fn keep_weather_once(&mut self) {
        self.keep_once = true;
    }

    /// `--play`: the sky shows the game's time of day (GameHour, which the simulation
    /// advances at TimeScale). Steps of half a game minute, so the weather is not
    /// re-evaluated every frame. The fades' clock steps take the transition time in the sky now
    /// ([`Self::follow_game_clock_with`]). The play loop calls that one; this is the tests' and the
    /// tools' way.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn follow_game_clock(&mut self, hour: f32, days_passed: f32) {
        self.follow_game_clock_with(hour, days_passed, self.weather_visual_overrides.transition_seconds);
    }

    /// [`Self::follow_game_clock`], the clock's steps of both fades at the transition time
    /// `step_transition` (a script's SetWeatherTransitionTimeOverride, real seconds; `None`: the
    /// weathers' own). The play loop passes the one synced before this frame's chain, as main's
    /// chain order gave the clock (main.rs `sky_follows_game`), so a script pass that sets or
    /// clears a transition time times the fades from the next frame, as on main; the decisions
    /// taken when a weather changes (the drawn fade lengthened, its rain latched, ForceWeather) read
    /// the time in the sky now [design, #5492].
    pub fn follow_game_clock_with(&mut self, hour: f32, days_passed: f32, step_transition: Option<f32>) {
        self.clock_seen = true;
        let h_now = hour.rem_euclid(24.0);
        let day = days_passed.floor();
        let ahead = (hour - self.hour).rem_euclid(24.0);
        // The hours GameDaysPassed moved since the sky's last step: its whole part turns at
        // the hour the game began while the hour wraps at midnight, so without the last
        // step's GameDaysPassed (`days_at_step`) the two are added [design, #7924].
        let total_forward = self.days_at_step.map_or((day - self.days_passed) * 24.0 + (h_now - self.hour), |at| (days_passed - at) * 24.0);
        // An exact whole-day wait (24h, 48h, ...) repeats `GameHour` so `ahead < 1/120`
        // even though GameDaysPassed advanced by >= 1 full day [design, #5483].
        let whole_day_wait = ahead < 1.0 / 120.0 && total_forward >= 24.0 - 1.0 / 120.0;
        // While the volume is drawn the drawn fade ([`Look`]) also moves between the steps, by the
        // interval since the last clock reading, so the cloud field and its cached sunlight move
        // together. The game's fade takes the steps alone, as with the volume off, so
        // GetCurrentWeatherPercent reads the same with the rows on and off (main moved the game's
        // fade between the steps too) [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
        if ahead < 1.0 / 120.0 && !whole_day_wait {
            let give = (ahead - self.clock_ahead).min(ahead - self.look.fade_given);
            if self.smooth_fade && give > 0.0 && self.look.catch_up.is_none() {
                self.look.fade_given += give;
                self.advance_look_with(give, step_transition);
            }
            self.clock_ahead = ahead;
        }
        if whole_day_wait {
            self.days_passed = day;
            self.days_at_step = Some(days_passed);
            self.advance_fade_with(total_forward.max(0.0), step_transition);
            self.advance_look_skipped((total_forward - self.look.fade_given).max(0.0), step_transition);
            self.set_hour(hour, true);
        } else if (1.0 / 120.0..12.0).contains(&ahead) {
            self.days_passed = day;
            self.days_at_step = Some(days_passed);
            // The game's fade at its own rate, as main. The drawn one: a wait, a sleep or a fast
            // travel skips time at the weather's own rate; the half-minute steps of play are
            // watched, at the stretched one.
            self.advance_fade_with(ahead, step_transition);
            // Skipped or watched by the clock's step itself, not by what smooth readings left of it.
            let hours = (ahead - self.look.fade_given).max(0.0);
            if ahead >= fade_skip_hours(self.time_scale_now()) {
                self.advance_look_skipped(hours, step_transition);
            } else {
                self.advance_look_with(hours, step_transition);
            }
            self.set_hour(hour, false);
        } else if ahead >= 12.0 {
            // The game's clock was set back (or far on): a jump, not time passing.
            self.days_passed = day;
            self.days_at_step = Some(days_passed);
            self.set_hour(hour, true);
        }
        // Between the steps the sun light still moves with the clock (`sun_hour`).
        let ahead = (hour - self.hour).rem_euclid(24.0);
        self.sun_hour = (ahead < 1.0 / 120.0).then_some(h_now);
    }

    /// The hour the sun light's direction is taken from: the game clock's own between the
    /// sky's half-minute steps, otherwise the sky's.
    pub fn sun_light_hour(&self) -> f32 {
        self.sun_hour.unwrap_or(self.hour)
    }

    /// Direction towards the sun light, in Bevy's axes (also below the horizon), from
    /// [`Self::sun_light_hour`]: what `update_sky` hands [`aim_sun`].
    pub(crate) fn sun_light_dir(&self) -> Vec3 {
        if let Some(dir) = self.codemod_override.as_deref().and_then(|o| o.sun_direction_game) {
            return game_to_bevy().rotation * Vec3::from_array(dir);
        }
        game_to_bevy().rotation * Vec3::from_array(self.raw_sun_dir_game(self.sun_light_hour()))
    }

    /// Sun elevation above the horizon in degrees at [`Self::sun_light_hour`].
    pub(crate) fn sun_light_elevation(&self) -> f32 {
        self.sun_elevation_at(self.sun_light_hour())
    }

    /// Physical lighting's gain on the directional light as `update_sky` sets it now
    /// ([`physical_directional_gain`]): the interior's, else the sun's or the moon's by
    /// whether [`Self::sun_light_dir`] is above the horizon, the test [`aim_sun`] makes.
    pub(crate) fn physical_directional_gain(&self) -> f32 {
        physical_directional_gain(self.interior.is_some(), self.sun_light_dir().y >= 0.0)
    }

    /// Advance the game's weather fade by `hours` of game time at the weather's own rate or a
    /// script's transition time, as main: never stretched, whatever is drawn [design, #5492].
    fn advance_fade(&mut self, hours: f32) {
        self.advance_fade_with(hours, self.weather_visual_overrides.transition_seconds);
    }

    /// [`Self::advance_fade`] at the transition time `transition` ([`Self::follow_game_clock_with`]).
    fn advance_fade_with(&mut self, hours: f32, transition: Option<f32>) {
        if self.prev.is_some() {
            let length = fade_length_hours(&self.weather, transition, false, self.time_scale_now());
            self.fade = if length > 0.0 { (self.fade + hours / length).min(1.0) } else { 1.0 };
            if self.fade >= 1.0 {
                self.prev = None;
            }
            self.changed = true;
        }
    }

    /// Advance the drawn weather fade ([`Look`]) by `hours` of game time that were watched, at the
    /// rate of [`Self::look_fade_length_hours`] now: a turn of [`Look::stretched`], a script's
    /// override or a TimeScale change keeps the fraction and changes only the rate. A stretched
    /// fade's length is logged at its first step and again whenever it changes, so the line names
    /// the length really applied (a script setting an override and a weather in one frame
    /// included); a fade never stretched logs nothing, as before [design, #5492]. Still while it
    /// catches up with the game's ([`Look::catch_up`]).
    fn advance_look(&mut self, hours: f32) {
        self.advance_look_with(hours, self.weather_visual_overrides.transition_seconds);
    }

    /// [`Self::advance_look`] at the transition time `transition` ([`Self::follow_game_clock_with`]).
    fn advance_look_with(&mut self, hours: f32, transition: Option<f32>) {
        if self.look.prev.is_none() || self.look.catch_up.is_some() {
            return;
        }
        let length = fade_length_hours(&self.weather, transition, self.look.stretched, self.time_scale_now());
        if self.look.length_logged != Some(length) && (self.look.stretched || self.look.length_logged.is_some()) {
            let real = fade_length_words(length, self.time_scale_now());
            match self.look.length_logged {
                None => info!("weather: the drawn fade takes {length:.4} game hours, {real} ({})", self.fade_length_reason()),
                Some(_) => info!("weather: the drawn fade under way, {:.0} % done, now takes {length:.4} game hours, {real} ({})", self.look.fade * 100.0, self.fade_length_reason()),
            }
            self.look.length_logged = Some(length);
        }
        self.advance_look_over(hours, length);
    }

    /// Advance the drawn fade by `hours` of game time skipped (a wait, a sleep, a fast travel:
    /// [`fade_skip_hours`] or more in one step) at the weather's own rate, as the game's: the 90 s
    /// of the stretch are for watching, so a wait or a trip longer than the record's fade still
    /// ends it [design, #5492].
    /// A skip in the second the drawn fade eases to the game's ([`Look::catch_up`]) ends the ease
    /// instead: the screen is away for a wait, a sleep or a trip, and the drawn fade takes the
    /// game's, which the skip has moved already [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    fn advance_look_skipped(&mut self, hours: f32, transition: Option<f32>) {
        if self.look.catch_up.is_some() {
            self.end_catch_up();
        } else if self.look.prev.is_some() {
            let length = fade_length_hours(&self.weather, transition, false, self.time_scale_now());
            self.advance_look_over(hours, length);
        }
    }

    fn advance_look_over(&mut self, hours: f32, length: f32) {
        let name = |w: &Weather| w.edid.clone().unwrap_or_else(|| format!("{:08X}", w.form_id));
        // The outgoing weather's release, for placing what the clouds do at a stretched fade's
        // end (#5492).
        let released = self.look.prev.as_ref().filter(|_| self.look.stretched).map(name);
        self.look.advance_over(hours, length);
        if let (None, Some(p)) = (&self.look.prev, released) {
            info!("weather: the stretched drawn fade to {} is over, {p} released", name(&self.weather));
        }
        self.note_look_precipitation();
        self.changed = true;
    }

    /// The time-lapse clock's step (`update_sky`, `--time-scale`): `real_secs` of real time at
    /// [`Self::time_scale`] game hours a second moves the hour and both fades.
    fn time_lapse_step(&mut self, real_secs: f32) {
        self.clock_seen = true;
        let dt = real_secs * self.time_scale;
        let h = self.hour + dt;
        if h >= 24.0 {
            self.days_passed += (h / 24.0).floor();
        }
        self.advance_fade(dt);
        self.advance_look(dt);
        self.set_hour(h, false);
    }

    /// End a catch-up under way ([`Look::catch_up`]) at once: the drawn fade takes the game's to the
    /// bit. Nothing when none is under way.
    fn end_catch_up(&mut self) {
        if self.look.catch_up.is_some() {
            (self.look.prev, self.look.fade) = (self.prev.clone(), self.fade);
            (self.look.latched, self.look.length_logged, self.look.fade_given, self.look.catch_up) = (false, None, 0.0, None);
            self.changed = true;
        }
    }

    /// The Volumetric clouds row is off and the drawn fade differs from the game's ([`fade_cadence`]):
    /// ease the drawn fade to the game's over [`LOOK_CATCH_UP_SECS`], `dt` real seconds at a time,
    /// with no snap and no change counted at once [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    /// Possible without a jump while both fade from the same weather (the drawn fraction eases to
    /// the game's) and while only the drawn one fades (to 1); a drawn fade already over is left
    /// settled, never eased back towards the game's outgoing weather. When they fade from different weathers
    /// (a third weather taken in a stretched fade, each by its own fraction) no single drawn fade
    /// leads from one to the other without a jump: the drawn fade then goes on by itself at the
    /// weather's own rate, and the two meet when both are over [design, #5492: the pull request
    /// author's decision, 15 Dec 2026].
    pub(crate) fn catch_up_look(&mut self, dt: f32) {
        let Some(left) = self.look.catch_up else { return };
        let target = match (&self.look.prev, &self.prev) {
            (Some(l), Some(g)) if l.form_id == g.form_id => self.fade,
            (Some(_), None) => 1.0,
            // The drawn fade over (a skip, ForceWeather): settled, nothing to ease back.
            (None, _) => {
                self.look.catch_up = None;
                return;
            }
            (Some(_), Some(_)) => {
                info!("weather: the row is off and the drawn fade, from another weather than the game's, goes on by itself");
                self.look.catch_up = None;
                return;
            }
        };
        if dt >= left || left <= 0.0 || !dt.is_finite() {
            // Caught up: the game's fade to the bit from here on.
            self.end_catch_up();
        } else {
            let step = if dt > 0.0 { dt / left } else { 0.0 };
            self.look.fade += (target - self.look.fade) * step;
            self.look.catch_up = Some(left - dt);
        }
        self.changed = true;
    }

    /// Every colour type now as stored (0..255), for GetCurrentSkyColor
    /// (`fnv_extender::nvse_jg9`).
    pub fn all_color_bytes(&self) -> [[f32; 3]; 10] {
        use fnv_world::sky::ColorType::*;
        [SkyUpper, Fog, Unused, Ambient, Sunlight, Sun, Stars, SkyLower, Horizon, EffectLighting].map(|t| self.color_bytes(t))
    }

    /// A weather colour at the current hour, blended across a weather fade, with any
    /// live session `SetWeatherRGBColor` overrides applied.
    pub fn color(&self, ty: ColorType) -> [f32; 3] {
        if let Some(ov) = self.codemod_override.as_deref() {
            let overridden = match ty {
                ColorType::SkyUpper => ov.sky_zenith,
                ColorType::Horizon => ov.sky_horizon,
                ColorType::SkyLower => ov.sky_lower,
                ColorType::Sun => ov.sun_color,
                ColorType::Ambient => ov.ambient_color,
                ColorType::Sunlight => ov.directional_color,
                ColorType::Fog => ov.fog_color,
                _ => None,
            };
            if let Some(rgb) = overridden {
                return rgb;
            }
        }
        self.color_at(ty, self.hour)
    }

    /// Weather color at `hour` as drawn (the drawn fade, [`Look`]), including weather session
    /// overrides but excluding the current Code Mod layer. This also supplies the time-sampled sky
    /// lookup.
    pub fn color_at(&self, ty: ColorType, hour: f32) -> [f32; 3] {
        self.color_at_by(ty, hour, self.look.prev.as_ref(), self.look.fade)
    }

    /// The weather colour now by the game's fade, with no Code Mod layer: the Code Mods' fold
    /// starts from it, as from what a mod reads (codemod_weather.rs `VanillaWeatherBase`) [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    pub(crate) fn game_color(&self, ty: ColorType) -> [f32; 3] {
        self.color_at_by(ty, self.hour, self.prev.as_ref(), self.fade)
    }

    /// [`Self::color_at`] across the fade from `prev` at `fade`.
    fn color_at_by(&self, ty: ColorType, hour: f32, prev: Option<&Weather>, fade: f32) -> [f32; 3] {
        let of = |w: &Weather| w.color_with(&self.climate, ty, hour, self.weather_visual_overrides.colors.get(&w.form_id));
        let cur = of(&self.weather);
        match prev {
            Some(p) => {
                let old = of(p);
                std::array::from_fn(|i| old[i] + (cur[i] - old[i]) * fade)
            }
            None => cur,
        }
    }

    /// A colour type now as stored (0..255 per channel, blended on the bytes;
    /// `fnv_world::sky::Weather::color_bytes`), blended across the game's weather fade (never the
    /// drawn one: the stealth light and GetCurrentSkyColor are the game's, and may run up to 90 s
    /// ahead of the stretched picture [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079]), with any
    /// live session `SetWeatherRGBColor` overrides applied. Reads [`Self::real_hour`] so
    /// gameplay stealth detection and script `GetCurrentSkyColor` queries stay isolated from
    /// a live tool's temporary time-of-day preview [design, #7524].
    pub fn color_bytes(&self, ty: ColorType) -> [f32; 3] {
        let hour = self.real_hour();
        let of = |w: &Weather| w.color_bytes_with(&self.climate, ty, hour, self.weather_visual_overrides.colors.get(&w.form_id));
        let cur = of(&self.weather);
        match &self.prev {
            Some(p) => {
                let old = of(p);
                std::array::from_fn(|i| old[i] + (cur[i] - old[i]) * self.fade)
            }
            None => cur,
        }
    }

    /// Cloud layer `layer`'s colour for `w` at the current hour, with any live session
    /// `SetWeatherRGBColor` type-2 (`PNAM`) overrides applied.
    pub fn cloud_color_for(&self, w: &Weather, layer: usize) -> [f32; 3] {
        if let Some(tint) = self.codemod_override.as_deref().and_then(|o| o.cloud_tint) {
            return tint;
        }
        w.cloud_color_with(&self.climate, layer, self.hour, self.weather_visual_overrides.cloud_colors.get(&w.form_id))
    }

    /// Effective per-time-of-day image-space adapters for weather `weather_id`: authored
    /// `0IAD..5IAD` overlaid with any live session `SetWeatherImageSpaceMod` overrides.
    fn adapters_for(&self, weather_id: u32) -> [Option<Adapter>; 6] {
        let mut out = self.adapters.get(&weather_id).copied().unwrap_or([None; 6]);
        if let Some(ov) = self.weather_visual_overrides.adapters.get(&weather_id) {
            for (dst, val) in out.iter_mut().zip(ov) {
                if let Some(adapter) = val {
                    *dst = *adapter;
                }
            }
        }
        out
    }

    /// The image-space grade now: the base image space with the weather's adapters for
    /// the time of day, blended across a weather fade; none indoors yet [interim].
    pub fn cinematic(&self) -> Cinematic {
        if !self.grade {
            return Cinematic::default();
        }
        if self.interior.is_some() {
            return self.interior_grade.unwrap_or_default();
        }
        let Some(base) = self.image_space else { return Cinematic::default() };
        let at = |w: &Weather| {
            let adapters = self.adapters_for(w.form_id);
            cinematic_at(&base, &adapters, &self.climate, self.hour)
        };
        let cur = at(&self.weather);
        match &self.look.prev {
            Some(p) => at(p).lerp(&cur, self.look.fade),
            None => cur,
        }
    }

    /// How strong the outdoor sun and moon are against the Mojave's at this hour: the
    /// image space's Sunlight Dimmer with the weather's adapters, blended like the grade
    /// and across a weather fade, over the dimmer the Mojave's lighting was fitted under
    /// (`fnv_world::imagespace::sun_scale`; world.md §6). 1 without an image space. Kept
    /// when the grade is switched off: it is light, not a colour grade.
    pub fn sun_scale(&self) -> f32 {
        let Some(base) = self.image_space else { return 1.0 };
        let at = |w: &Weather| {
            let adapters = self.adapters_for(w.form_id);
            cinematic_at(&base, &adapters, &self.climate, self.hour).hdr.v[fnv_world::imagespace::HDR_SUNLIGHT_DIMMER]
        };
        let cur = at(&self.weather);
        let dimmer = match &self.look.prev {
            Some(p) => at(p) + (cur - at(p)) * self.look.fade,
            None => cur,
        };
        fnv_world::imagespace::sun_scale(dimmer, &self.climate, self.hour)
    }

    /// Fog near, far and strength (0..1) as drawn: [`Self::fog_by`] across the drawn fade
    /// ([`Look`]).
    pub fn fog(&self) -> Option<(f32, f32, f32)> {
        self.fog_by(self.look.prev.as_ref(), self.look.fade)
    }

    /// [`Self::fog`] across the game's fade: what a Code Mod reads (the weather snapshot's fog,
    /// the fold's base; codemod_weather.rs) [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    pub(crate) fn game_fog(&self) -> Option<(f32, f32, f32)> {
        self.fog_by(self.prev.as_ref(), self.fade)
    }

    /// Fog near, far and strength (0..1), blended across the fade from `prev` at `fade`; `None`
    /// when neither weather has fog. Fading to or from a weather without fog fades the
    /// strength and keeps the other weather's distances. Applies any live session
    /// `SetWeatherTraitNumeric` (`15..=20`) overrides stored in [`Self::weather_fog_overrides`],
    /// and the Code Mods' fog over it.
    fn fog_by(&self, prev: Option<&Weather>, fade: f32) -> Option<(f32, f32, f32)> {
        let fog_of = |w: &Weather| w.fog_at_with(&self.climate, self.hour, self.weather_fog_overrides.get(&w.form_id).copied());
        let cur = fog_of(&self.weather);
        let base = match prev {
            Some(p) => {
                let prev = fog_of(p);
                let t = fade;
                match (prev, cur) {
                    (Some((pn, pf)), Some((n, f))) => Some((pn + (n - pn) * t, pf + (f - pf) * t, 1.0)),
                    (Some((n, f)), None) => Some((n, f, 1.0 - t)),
                    (None, Some((n, f))) => Some((n, f, t)),
                    (None, None) => None,
                }
            }
            None => cur.map(|(n, f)| (n, f, 1.0)),
        };
        self.codemod_fog(base).or(base)
    }

    /// A code mod's fog (`fog_start`, `fog_end`, `fog_density`) laid over a fog's near, far
    /// and strength, `base` (500..10,000 at full strength when `None`); `None` when the code
    /// mod sets none of the three. The last step of [`Self::fog`].
    fn codemod_fog(&self, base: Option<(f32, f32, f32)>) -> Option<(f32, f32, f32)> {
        let ov = self.codemod_override.as_deref().filter(|ov| ov.fog_start.is_some() || ov.fog_end.is_some() || ov.fog_density.is_some())?;
        let (bn, bf, bs) = base.unwrap_or((500.0, 10_000.0, 1.0));
        let near = ov.fog_start.unwrap_or(bn);
        let far = ov.fog_end.unwrap_or(bf).max(near + 1.0);
        let strength = ov.fog_density.map_or(bs, |d| d.clamp(0.0, 1.0));
        Some((near, far, strength))
    }

    /// Each weather's fog as [`Self::fog`] and [`Self::fog_power`] draw it, for the readers
    /// that take a term per weather and blend the terms by the drawn fade, [`Look`] (heat haze's `sky_heat`, the
    /// physical sky's clearness): `(current, previous)`, the previous `None` outside a fade, a
    /// weather's `None` when it has no fog. `--fog` is not read here (each reader keeps its
    /// own rule for it). Each weather is read with its own session `SetWeatherTraitNumeric`
    /// fog values ([`Self::weather_fog_overrides`]), as [`Self::fog`] reads it.
    ///
    /// [design, #8598] A code mod's fog replaces the blended fog as a whole in [`Self::fog`];
    /// here it is laid over each weather's fog in turn, so that outside a fade the one term is
    /// exactly the drawn fog (near, far, strength; the power is [`Self::fog_power`]'s), and in
    /// a fade the two terms are the drawn fog at the fade's two ends, which the readers blend
    /// as they blend every other term. A distance or the density the code mod sets is then the
    /// same in both terms, as it is in the drawn fog all through the fade. A weather without
    /// fog of its own takes what [`Self::fog`]'s blend keeps for it: the other weather's range
    /// and power at strength 0 (the drawn strength fades to it), or with neither weather fogged
    /// the code mod's default range, at the power [`Self::fog_power`] then draws.
    pub(crate) fn weather_fogs(&self) -> (Option<WeatherFog>, Option<WeatherFog>) {
        let session = |w: &Weather| self.weather_fog_overrides.get(&w.form_id).copied();
        let power = |w: &Weather| w.fog_power_at_with(&self.climate, self.hour, session(w));
        let own = |w: &Weather| w.fog_at_with(&self.climate, self.hour, session(w)).map(|(near, far)| WeatherFog { near, far, power: power(w), strength: 1.0 });
        let cur = own(&self.weather);
        let prev = self.look.prev.as_ref().and_then(own);
        if self.codemod_fog(None).is_none() {
            return (cur, prev);
        }
        let unfogged_power = power(self.look.prev.as_ref().unwrap_or(&self.weather));
        let laid = |mine: Option<WeatherFog>, other: Option<WeatherFog>| {
            let (base, power) = match (mine, other) {
                (Some(f), _) => (Some((f.near, f.far, 1.0)), f.power),
                (None, Some(o)) => (Some((o.near, o.far, 0.0)), o.power),
                (None, None) => (None, unfogged_power),
            };
            self.codemod_fog(base).map(|(near, far, strength)| WeatherFog { near, far, power, strength })
        };
        (laid(cur, prev), self.look.prev.as_ref().and_then(|_| laid(prev, cur)))
    }

    /// Fog power now (the weather's FNAM day/night power, blended across a weather fade;
    /// see `fnv_world::sky::Weather::fog_power_at`). An overridden fog (`--fog`) is linear.
    pub fn fog_power(&self) -> f32 {
        if self.fog_override.is_some() {
            return 1.0;
        }
        let fog_of = |w: &Weather| w.fog_at_with(&self.climate, self.hour, self.weather_fog_overrides.get(&w.form_id).copied());
        let power_of = |w: &Weather| w.fog_power_at_with(&self.climate, self.hour, self.weather_fog_overrides.get(&w.form_id).copied());
        let cur = power_of(&self.weather);
        match &self.look.prev {
            Some(p) if fog_of(p).is_some() && fog_of(&self.weather).is_some() => {
                let prev = power_of(p);
                prev + (cur - prev) * self.look.fade
            }
            Some(p) if fog_of(&self.weather).is_none() => power_of(p),
            _ => cur,
        }
    }

    /// How much brighter emitted light is drawn under the image space now: its adapted
    /// Emissive Mult ("multiplier applied to the emittance of an object" [documented:
    /// GECK wiki ImageSpace, HDR tab]) over the worldspace base image space's own
    /// [hypothesis: the renderer's emissive light was judged under the Mojave's base
    /// value, 1.5, which its adapters leave alone; Dead Money's Villa adapter multiplies
    /// it by 3.5 and Puesta del Sol's by 2, and there the lanterns' glass burns near
    /// white in the original. world.md §6 "Emissive mult"]. 1 indoors and without a base.
    pub fn emissive_scale(&self) -> f32 {
        use fnv_world::imagespace::HDR_EMISSIVE_MULT;
        if self.interior.is_some() {
            return 1.0;
        }
        let Some(base) = self.image_space.as_ref().map(|c| c.hdr.v[HDR_EMISSIVE_MULT]).filter(|&v| v > 0.0) else { return 1.0 };
        let now = self.cinematic().hdr.v[HDR_EMISSIVE_MULT];
        if now > 0.0 { now / base } else { 1.0 }
    }

    /// Recompute sky, light and fog next frame (e.g. after something else changed the fog).
    pub fn refresh(&mut self) {
        self.changed = true;
    }

    /// The image-space grade of an interior cell (CELL XCIM), if it names one.
    pub fn cell_grade(lo: &fnv_esm::LoadOrder, schema: &fnv_esm::Schema, cell: u32) -> Option<Cinematic> {
        fnv_world::lighting::cell_image_space(lo, schema, cell).and_then(|f| fnv_world::imagespace::image_space(lo, schema, f))
    }

    /// Switch between interior lighting (`Some`) and the worldspace's sky (`None`).
    pub fn set_interior(&mut self, lighting: Option<fnv_world::lighting::CellLighting>) {
        if lighting.is_some() {
            self.clear_preview_hour();
        }
        self.interior = lighting;
        // Every Travel calls this, including same-cell exterior moves [design, #2531;
        // world.rs::travel]. Recheck the destination without repeating startup logs.
        self.region_cell = None;
        self.changed = true;
    }

    /// Clearness factor (`0.05..=1.0`) driving the physical Rayleigh/Mie desert sky model
    /// across weather classes, fog range, and non-blue stylized skies (e.g. Dead Money).
    /// Each weather's fog is the fog the sky draws for it ([`Self::weather_fogs`]: the
    /// session's fog values and a code mod's fog, #8598); `--fog` is not read here.
    pub(crate) fn physical_sky_clearness(&self) -> f32 {
        let sun_y = self.sun_dir().y;
        let (cur_fog, prev_fog) = self.weather_fogs();
        let weather_clearness = |w: &Weather, fog: Option<WeatherFog>| -> f32 {
            let class_factor = if w.rainy || (w.classification & 4) != 0 {
                0.25
            } else if (w.classification & 2) != 0 {
                0.55
            } else {
                1.0
            };
            // A fog drawn at part strength (a code mod's density, or the strength-0 side of a
            // fade under a code mod's fog) clears it that much toward none [design, #8598].
            let fog_factor = fog.map_or(1.0, |f| {
                let thick = smoothstep(4_000.0, 28_000.0, f.far).clamp(0.25, 1.0);
                let strength = if f.strength.is_finite() { f.strength.clamp(0.0, 1.0) } else { 1.0 };
                if strength == 1.0 { thick } else { 1.0 + (thick - 1.0) * strength }
            });
            let raw_blue = {
                let u = w.color(&self.climate, ColorType::SkyUpper, self.hour);
                let sum = u[0] + u[1] + u[2];
                if sum > 1e-4 {
                    (((u[2] - u[0] * 0.8) / sum) * 3.0 + 0.5).clamp(0.15, 1.0)
                } else {
                    1.0
                }
            };
            // Smoothly fade stylized-sky blueness dampening over 1.1°..8.0° sun elevation
            // instead of snapping at a hard threshold.
            let blueness = 1.0 + (raw_blue - 1.0) * smoothstep(0.02, 0.14, sun_y);
            class_factor * fog_factor * blueness
        };
        let cur = weather_clearness(&self.weather, cur_fog);
        let blended = match &self.look.prev {
            Some(p) => {
                let old = weather_clearness(p, prev_fog);
                old + (cur - old) * self.look.fade
            }
            None => cur,
        };
        blended.clamp(0.05, 1.0)
    }

    /// Physical solar spectral transmittance blended with weather sunlight attenuation.
    pub(crate) fn physical_sun_color(&self) -> [f32; 3] {
        let w_sun = Vec3::from_array(self.color(ColorType::Sunlight));
        let sun_dir = self.sun_dir().normalize_or(Vec3::Y);
        if sun_dir.y < 0.0 {
            return w_sun.to_array();
        }
        let clearness = self.physical_sky_clearness();
        let phys_weight = smoothstep(0.10, 0.85, clearness);
        let t_sun = physical_sun_transmittance(ATMO_RE + ATMO_H0, sun_dir.y, physical_mie_coeff(clearness) * 1.11);
        let w_luma = w_sun.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        let weather_atten = (w_luma / 0.75).clamp(0.20, 1.15);
        w_sun.lerp(t_sun * weather_atten, phys_weight).to_array()
    }

    /// The daylight the volumetric clouds take under Physical lighting (volumetric_clouds.rs
    /// `inputs`), in the physical dome's own units (linear light, no tonemapper inverse): the
    /// sun colour the surfaces' sun light has ([`Self::physical_sun_color`]), and the sky's
    /// colour overhead and at the horizon as sky.wesl draws the dome (the weather's, times its
    /// day level, blended toward `eval_physical_sky` by the clearness, as physical_ibl.rs does
    /// too). The sky colours are divided by the sky's display scale, which the clouds apply
    /// themselves, so the product is the dome's [design].
    ///
    /// The sun carries the surfaces' physical gain (`PHYSICAL_SUN_GAIN`, by night
    /// `PHYSICAL_MOON_GAIN`, as [`aim_sun`] gives the ground): without it the clouds were lit by
    /// about a seventh of the ground's sun and came out grey against the sky behind them, once
    /// the exposure followed the brighter ground [observed: Goodsprings at 17:30, 2026-11-26].
    pub(crate) fn physical_cloud_light(&self) -> CloudDaylight {
        let sun_dir = self.sun_dir().normalize_or(Vec3::Y);
        let horizon_ray = (Self::across_sun(sun_dir) * 0.9975 + Vec3::Y * 0.07).normalize();
        let gain = physical_directional_gain(false, sun_dir.y >= 0.0);
        let upper = self.physical_dome(self.color(ColorType::SkyUpper), Vec3::Y);
        let horizon = self.physical_dome(self.color(ColorType::Horizon), horizon_ray);
        CloudDaylight {
            sun: (Vec3::from_array(self.physical_sun_color()) * gain).to_array(),
            upper,
            horizon,
            ground: ((Vec3::from_array(upper) + Vec3::from_array(horizon)) * 0.5).to_array(),
        }
    }

    /// The dome's colour toward `dir` (Bevy axes) under Physical lighting, over the sky's display
    /// scale: `weather`, the weather's linear colour the dome mesh holds there (sky.rs `dome_color`
    /// of SkyLower, Horizon and SkyUpper by elevation), times its day level, blended toward
    /// `eval_physical_sky` over the scale by the clearness. Times [`Self::sky_scale`] it is the
    /// dome sky.wesl draws there (its sun-disc part, `sky.params.w > 1.5`, with the daylight
    /// scale on) in linear light, without the lightning flash's glow and the sun's disc and glare
    /// [design]. The clouds' daylight ([`Self::physical_cloud_light`]) and the haze toward which
    /// distant clouds fade (volumetric_clouds_air.rs `Dome::write`) are taken of it.
    pub(crate) fn physical_dome(&self, weather: [f32; 3], dir: Vec3) -> [f32; 3] {
        let sun_dir = self.sun_dir().normalize_or(Vec3::Y);
        let clearness = self.physical_sky_clearness();
        let phys_weight = smoothstep(0.10, 0.85, clearness);
        let day_vis = smoothstep(-0.04, 0.25, sun_dir.y);
        let scale = self.sky_scale().max(1e-6);
        let level = 0.45 + (1.35 - 0.45) * day_vis;
        let weather = Vec3::from_array(weather) * level;
        let phys = eval_physical_sky(dir, sun_dir, clearness) + twilight_glow(dir, sun_dir, clearness, self.twilight_colours());
        weather.lerp(phys / scale, phys_weight).to_array()
    }

    /// The colours of the physical sky's twilight glow (atmo_luts.rs `twilight_glow`; sky.wesl
    /// through [`SkyLight::twilight`] and [`SkyLight::twilight_upper`]; the IBL), each times
    /// the sky's display scale ([`Self::sky_scale`]) as the dome shows the weather's colours:
    /// the weather's own colours at its sunset key (mid-sunset) after noon, at its sunrise key
    /// (mid-sunrise) before, blended across a weather fade; `horizon` its Horizon colour,
    /// `upper` its Fog colour [design].
    ///
    /// Why the keys and not the colours now: the glow's gate peaks with the sun within a
    /// degree of the horizon (19:56-20:01 in the Mojave), when the weather's colours are
    /// already more than half way to their night key (20:40), so the glow took a pink-grey
    /// instead of the weather's sunset colours. Why Fog for the arch: NVWastelandClear's
    /// sunset colours (FalloutNV.esm WTHR NAM0, read 2026-12-04) are SkyUpper (73, 73, 122),
    /// SkyLower (94, 112, 174), Horizon (219, 192, 174), Fog (175, 163, 184); in a CPU
    /// simulation (AgX, preset sky 1.7, saturation 1.32) SkyUpper or SkyLower in the arch
    /// gives a blue upper sky (hue 226-242, saturation 0.26-0.39) and Fog a pale lilac one
    /// (hue 262-272, saturation 0.09-0.13) [hypothesis: worked from that simulation of our
    /// own shader].
    ///
    /// Before the climate's sunrise begins the glow is held off ([`dawn_glow_share`]), so the
    /// dawn sky shows no sunrise colours while the climate still says night (#5857); after it
    /// the glow comes in with the sun's height (#8403).
    ///
    /// Morning and evening are the halves of the sun's path ([`sun_climbing`]; until #8403 the
    /// split was at 00:00 and 12:00, which the developer aid's `old` keeps): the sunrise key, the
    /// hold and the gate's dawn edge in the half in which the sun climbs, the sunset key and the
    /// gate's evening edge in the other ([`Self::twilight_gate_low`]) [design, #8403].
    pub(crate) fn twilight_colours(&self) -> crate::atmo_luts::TwilightColours {
        let c = &self.climate;
        let morning = match SkySteps::get() {
            SkySteps::Smooth => sun_climbing(c, self.hour),
            SkySteps::Old => self.hour.rem_euclid(24.0) < 12.0,
        };
        let key = if morning { (c.sunrise.0 + c.sunrise.1) * 0.5 } else { (c.sunset.0 + c.sunset.1) * 0.5 };
        let dawn_share = match SkyStepsAid::get() {
            aid if aid.steps == SkySteps::Smooth && self.celestial_arc.is_some() => {
                dawn_hold_with_arc(c, self.hour, aid.rise, self.celestial_arc, self.days_passed)
            }
            _ => dawn_glow_share(c, self.hour),
        };
        let scale = self.sky_scale() * dawn_share;
        crate::atmo_luts::TwilightColours {
            horizon: Vec3::from_array(self.color_at(ColorType::Horizon, key)) * scale,
            upper: Vec3::from_array(self.color_at(ColorType::Fog, key)) * scale,
            gate_low: self.twilight_gate_low(),
        }
    }

    /// The twilight gate's lower edge now (atmo_luts.rs `twilight_gate`; the dome, the aerial
    /// perspective, the image-based light, the clouds' sky light and the log take it): in the
    /// evening half of the sun's path ([`sun_climbing`] false) `TWILIGHT_GATE[0]` (-0.15), so the
    /// dusk glow lasts to about 20:29 in the Mojave; in the morning half `TWILIGHT_GATE_LOW_DAWN`
    /// (-0.11, as before #8403), so the gate of the air's lean before sunrise is unchanged (the
    /// colour it leans toward, [`Self::physical_horizon_color`], still takes the night floor's
    /// blend over 05:44-05:54 and, from 06:00, the dawn hold's glow); with the developer aid's
    /// `old` -0.11 in both [design, #8403]. The switch falls where the climate's sun is 81° from
    /// the horizon, so the gate is 0 there with either edge (not for a code mod's pinned sun:
    /// [`sun_climbing`]).
    pub(crate) fn twilight_gate_low(&self) -> f32 {
        match SkySteps::get() {
            SkySteps::Old => crate::atmo_luts::TWILIGHT_GATE_LOW_BEFORE_8403,
            SkySteps::Smooth if sun_climbing(&self.climate, self.hour) => crate::atmo_luts::TWILIGHT_GATE_LOW_DAWN,
            SkySteps::Smooth => crate::atmo_luts::TWILIGHT_GATE[0],
        }
    }

    /// The physical sky's twilight glow at this hour, for the log (Physical lighting,
    /// outdoors): `twilight glow x<g> (gate <a> with the sun at <e>°, dawn hold <d>, sunrise
    /// begins hh:mm)`, g = a × d × the sky's clearness, the gate atmo_luts.rs
    /// `twilight_gate` and the hold [`dawn_glow_share`] (#5857).
    pub(crate) fn twilight_line(&self) -> String {
        let sun_y = self.sun_dir().normalize_or(Vec3::Y).y;
        let clearness = self.physical_sky_clearness();
        let gate = crate::atmo_luts::twilight_gate(self.twilight_gate_low(), sun_y, 1.0);
        let hold = dawn_glow_share(&self.climate, self.hour);
        let begin = self.climate.sunrise.0.rem_euclid(24.0);
        format!(
            "twilight glow x{:.2} (gate {gate:.2} with the sun at {:.1}°, dawn hold {hold:.2}, sunrise begins {:02}:{:02})",
            gate * hold * clearness.clamp(0.0, 1.0),
            self.sun_elevation(),
            begin as u32,
            (begin.fract() * 60.0).round() as u32 % 60
        )
    }

    /// The level direction at right angles to the sun's azimuth (Bevy axes; `sun_dir` the
    /// normalised direction toward the sun): where [`Self::physical_cloud_light`] and
    /// [`Self::physical_dome_at`] look at the physical sky, away from the sun's glow and its
    /// opposite side alike [design].
    fn across_sun(sun_dir: Vec3) -> Vec3 {
        Vec3::new(-sun_dir.z, 0.0, sun_dir.x).normalize_or(Vec3::X)
    }

    /// [`Self::physical_dome`] at the elevation whose sine is `sin_e`, across the sun
    /// ([`Self::across_sun`]): the dome's colour at one of its rings, whose `weather` colour is
    /// the same all round [design].
    pub(crate) fn physical_dome_at(&self, weather: [f32; 3], sin_e: f32) -> [f32; 3] {
        let sin_e = if sin_e.is_finite() { sin_e.clamp(-1.0, 1.0) } else { 0.0 };
        let across = Self::across_sun(self.sun_dir().normalize_or(Vec3::Y));
        self.physical_dome(weather, across * (1.0 - sin_e * sin_e).sqrt() + Vec3::Y * sin_e)
    }

    /// Horizon scattering colour matched to `sky.wesl` at 4° elevation (where distant ridges
    /// meet the sky without grazing-angle blue extinction) so distance fog, desert haze, aerial
    /// perspective and the physical sky dome meet seamlessly across day, sunset, overcast,
    /// lightning flashes and night.
    pub(crate) fn physical_horizon_color(&self) -> [f32; 3] {
        let sun_dir = self.sun_dir().normalize_or(Vec3::Y);
        let clearness = self.physical_sky_clearness();
        let phys_weight = smoothstep(0.10, 0.85, clearness);
        let day_vis = smoothstep(-0.04, 0.25, sun_dir.y);
        let perp = Self::across_sun(sun_dir);
        let horizon_ray = (perp * 0.9975 + Vec3::Y * 0.07).normalize();
        let phys_horizon = eval_physical_sky(horizon_ray, sun_dir, clearness) + twilight_glow(horizon_ray, sun_dir, clearness, self.twilight_colours());
        let weather_level = self.sky_scale() * (0.45 + 0.90 * day_vis);
        // Keep the weather floor through twilight. Under a clear sky at
        // astronomical night, let the physical dome take over instead of
        // lighting distant ridges with the daytime fog colour.
        let deep_night = smoothstep(-0.10, -0.31, sun_dir.y);
        let authored_fog = Vec3::from_array(self.color(ColorType::Fog));
        let weather_fog = authored_fog * weather_level;
        // The physical sky replaces the scaled weather contribution. Its
        // twilight floor uses the authored fog directly, without dimming it
        // a second time. Overcast skies retain their normal weather level.
        let floor = weather_fog.lerp(authored_fog * (1.0 - deep_night), phys_weight);
        let mut col = weather_fog.lerp(phys_horizon, phys_weight) + Vec3::from_array(self.flash);
        match SkySteps::get() {
            // Before #8403: the night's floor switched on at once at a sun height of -0.05.
            SkySteps::Old => {
                if sun_dir.y < -0.05 {
                    col = col.max(floor);
                }
            }
            SkySteps::Smooth => {
                let night = horizon_night_floor(sun_dir.y);
                if night > 0.0 {
                    col = col.lerp(col.max(floor), night);
                }
            }
        }
        col.max(Vec3::ZERO).to_array()
    }

    /// Physical forward-scattering horizon radiance toward the sun's azimuth (~2° elevation),
    /// in the same linear HDR space as [`Self::physical_horizon_color`] and `sky.wesl`. Used by
    /// aerial perspective and desert haze so distant ridges toward the sun match the physical
    /// Mie glow behind them.
    pub(crate) fn physical_horizon_sun_color(&self) -> [f32; 3] {
        let sun_dir = self.sun_dir().normalize_or(Vec3::Y);
        let clearness = self.physical_sky_clearness();
        let phys_weight = smoothstep(0.10, 0.85, clearness);
        let day_vis = smoothstep(-0.04, 0.25, sun_dir.y);
        let sun_horiz = Vec3::new(sun_dir.x, 0.0, sun_dir.z).normalize_or(Vec3::X);
        let sun_ray = (sun_horiz * 0.99939 + Vec3::Y * 0.035).normalize();
        let phys_sun_horizon = eval_physical_sky(sun_ray, sun_dir, clearness) + twilight_glow(sun_ray, sun_dir, clearness, self.twilight_colours());
        let weather_level = self.sky_scale() * (0.45 + 0.90 * day_vis);
        let weather_sun = Vec3::from_array(self.color(ColorType::Sun)) * weather_level;
        let col = weather_sun.lerp(phys_sun_horizon, phys_weight) + Vec3::from_array(self.flash);
        col.max(Vec3::ZERO).to_array()
    }

    /// How daylight changes the sky's display colours now (see [`SkyLight`]).
    fn light(&self, fair_sun: f32, fair_disc: f32) -> SkyLight {
        // The disc and glare fade out as the sun sets [hypothesis: the game shows no glare
        // once the sun is down]. Under Physical Twilight the visual disc sinks deeper below the
        // horizon smoothly while the shadow caster stays clamped.
        let fade = if self.interior.is_some() {
            0.0
        } else if self.celestial_twilight {
            smoothstep(-6.0, 2.5, self.sun_elevation())
        } else {
            smoothstep(-2.0, 3.0, self.sun_elevation())
        };
        let sun_col = Vec3::from_array(self.color(ColorType::Sun)) * fade;
        let dir = self.sun_dir();
        let half_tan = |deg: f32| (deg / 2.0).to_radians().tan();
        let fair_value = |base: f32, fair: f32| base + (fair - base) * fair_sun;
        let [fair_size, fair_glare, fair_gain] = FairSun::get().at(self.sun_elevation());
        // The weather's Sun Glare, blended across a weather fade.
        let glare = self.weather.glare_scale();
        let glare = self.look.prev.as_ref().map_or(glare, |p| p.glare_scale() + (glare - p.glare_scale()) * self.look.fade);
        let clearness = if nvf_assets::authored::physical_pbr() && !crate::lights::display_clip() {
            self.physical_sky_clearness()
        } else {
            0.0
        };
        let twilight = self.twilight_colours();
        SkyLight {
            params: Vec4::new(self.sky_scale(), 0.0, 1.0, 0.0),
            // w: the main view's tonemapper curve (lights.rs `ToneCurve::code`, 1 display
            // values clipped), which the sky maps its display values for (tone_input.wesl).
            glow: Vec3::ZERO.extend(crate::lights::tone_curve().code()),
            // w: the physical sky's clearness (sky.wesl, physical lighting; 0 otherwise).
            sun_dir: dir.extend(clearness),
            sun: (sun_col * SUN_STRENGTH).extend(half_tan(fair_value(SUN_SIZE_DEG, fair_size))),
            glare: (sun_col * GLARE_STRENGTH * glare * fair_value(1.0, fair_gain)).extend(half_tan(fair_value(GLARE_SIZE_DEG, fair_glare))),
            disc: FairSun::get().disc_light(fair_value(SUN_SIZE_DEG, fair_size), fair_disc),
            // Written by night_sky.rs alone (update_sky keeps them).
            moon: Vec4::ZERO,
            night: Vec4::ZERO,
            // The twilight glow's colours, only where the physical sky is drawn.
            twilight: if clearness > 0.0 { twilight.horizon.extend(0.0) } else { Vec4::ZERO },
            // w: the gate's lower edge, which the shader takes as a value (#8403).
            twilight_upper: if clearness > 0.0 { twilight.upper.extend(twilight.gate_low) } else { Vec4::ZERO },
            preset: Vec4::new(1.0, 1.0, 0.0, 0.0),
            moon_disc: Vec4::ZERO,
            moon_atmo: Vec4::ZERO,
        }
    }

    /// What the sky's display colours are scaled by: the image space's "LUM Ramp No Tex"
    /// with the weather's adapter on it (1 indoors and where it is not over 0) [hypothesis,
    /// fitted 2026-11-16 to the original's sky in two worldspaces, world.md §6 "Sky
    /// level": the sky is 0.88 of the weather's colours by day in the Mojave
    /// (NVDefaultExterior 1.1 × NVWastelandIS 0.8) and 1.55 in the Capital Wasteland
    /// (WastelandDayISFXDC sets it); the emissive mult, 1.5 and 1.4 there, does not fit].
    pub fn sky_scale(&self) -> f32 {
        if self.interior.is_some() {
            return 1.0;
        }
        let v = self.cinematic().hdr.v[fnv_world::imagespace::HDR_LUM_RAMP_NO_TEX];
        if v > 0.0 && v.is_finite() { v } else { 1.0 }
    }

    /// Sun direction in game axes for `hour`, following `celestial_arc` when enabled or vanilla
    /// `SUN_SOUTH` otherwise.
    fn raw_sun_dir_game(&self, hour: f32) -> [f32; 3] {
        if let Some(arc) = self.celestial_arc {
            arc.sun_direction_game(&self.climate, hour, self.days_passed)
        } else {
            sun_direction(&self.climate, hour, SUN_SOUTH)
        }
    }

    /// Direction towards the sun, in Bevy's axes (also below the horizon).
    pub fn sun_dir(&self) -> Vec3 {
        if let Some(dir) = self.codemod_override.as_deref().and_then(|o| o.sun_direction_game) {
            return game_to_bevy().rotation * Vec3::from_array(dir);
        }
        game_to_bevy().rotation * Vec3::from_array(self.raw_sun_dir_game(self.hour))
    }

    /// Direction towards the sun, in game axes (also below the horizon).
    pub fn sun_dir_game(&self) -> [f32; 3] {
        if let Some(dir) = self.codemod_override.as_deref().and_then(|o| o.sun_direction_game) {
            return dir;
        }
        self.raw_sun_dir_game(self.hour)
    }

    /// Direction towards the sun at [`Self::real_hour`], in game axes, so non-visual
    /// gameplay checks (`detection.rs`) stay isolated from a live tool's temporary
    /// time-of-day preview [design, #7524].
    pub fn real_sun_dir_game(&self) -> [f32; 3] {
        if let Some(dir) = self.codemod_override.as_deref().and_then(|o| o.sun_direction_game) {
            return dir;
        }
        self.raw_sun_dir_game(self.real_hour())
    }

    /// Compass heading of the sun in degrees (0 north, 90 east).
    pub fn sun_heading(&self) -> f32 {
        let d = self.raw_sun_dir_game(self.hour);
        d[0].atan2(d[1]).to_degrees().rem_euclid(360.0)
    }

    /// Sun elevation above the horizon in degrees.
    pub fn sun_elevation(&self) -> f32 {
        self.raw_sun_dir_game(self.hour)[2].clamp(-1.0, 1.0).asin().to_degrees()
    }

    /// Sun elevation in degrees at another `hour` of the same climate (any value; the
    /// heat haze's afternoon lag, `heat_haze.rs`).
    pub fn sun_elevation_at(&self, hour: f32) -> f32 {
        self.raw_sun_dir_game(hour)[2].clamp(-1.0, 1.0).asin().to_degrees()
    }

    /// Star and moon visibility (0..1) at this hour.
    pub fn night_visibility(&self) -> (f32, f32) {
        let e = self.sun_elevation();
        (smoothstep(STARS_FADE.0, STARS_FADE.1, e), smoothstep(MOON_FADE.0, MOON_FADE.1, e))
    }

    /// Index into MOON_PHASES for the current day.
    pub fn moon_phase(&self) -> usize {
        moon_phase(self.days_passed + self.hour / 24.0, self.climate.moon_phase_length())
    }

    /// Load optional `Data\NVSE\Plugins\MoonlightNVSE.ini` and
    /// `Data\NVSE\Plugins\CloudUpgrade.ini` configurations from `vfs` (case-insensitive).
    /// Absent files leave both fields `None` and vanilla sky behaviour unchanged.
    pub fn load_plugin_inis(&mut self, vfs: &fnv_vfs::Vfs) {
        self.moonlight = MoonlightConfig::load_from_vfs(vfs);
        self.cloud_upgrade = CloudUpgradeConfig::load_from_vfs(vfs);
    }

    /// Nighttime directional moonlight intensity multiplier from `MoonlightNVSE.ini`:
    /// returns `1.0` when the INI is absent, disabled (`bMoonPhaseBrightness=0`), indoors,
    /// or when the active climate has no moon [design].
    pub fn moon_brightness_multiplier(&self) -> f32 {
        if self.interior.is_some() || !self.climate.has_moon() {
            return 1.0;
        }
        match self.moonlight {
            Some(cfg) => cfg.multiplier_for_phase(self.moon_phase()),
            None => 1.0,
        }
    }

    /// Cloud layer scroll rate (texture repeats per real second): exact vanilla
    /// `Weather::cloud_scroll` when `CloudUpgrade.ini` is absent, otherwise modulated
    /// by `CloudUpgradeConfig`.
    pub fn cloud_scroll(&self, weather: &Weather, layer: usize) -> f32 {
        match self.cloud_upgrade {
            Some(cfg) => cfg.cloud_scroll(weather, layer),
            None => weather.cloud_scroll(layer),
        }
    }

    /// Cloud layer UV scroll offset (`0..1` repeats) at `secs` real seconds: exact vanilla
    /// `Weather::cloud_offset` when `CloudUpgrade.ini` is absent, otherwise modulated
    /// by `CloudUpgradeConfig`.
    pub fn cloud_offset(&self, weather: &Weather, layer: usize, secs: f64) -> f32 {
        if let Some(ov) = self.codemod_override.as_deref() {
            if ov.cloud_speed.is_some() {
                return ov.cloud_phase;
            }
        }
        match self.cloud_upgrade {
            Some(cfg) => cfg.cloud_offset(weather, layer, secs),
            None => weather.cloud_offset(layer, secs),
        }
    }

    /// The time, sun elevation and the luminance of the light and sky colours at this
    /// hour (for the time-lapse log).
    pub fn sample(&self) -> String {
        let h = self.hour;
        let lum = |ty| {
            let v = self.color(ty);
            0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]
        };
        let elevation = self.sun_elevation();
        let (stars, moon) = self.night_visibility();
        format!(
            "day {:.0} {:02}:{:02}  {}  sun elevation {elevation:6.1}°  stars {stars:.2} moon {moon:.2} ({})  luminance: sunlight {:.3} ambient {:.3} sky-upper {:.3} horizon {:.3} fog {:.3}",
            self.days_passed,
            h as u32 % 24,
            (h.fract() * 60.0) as u32,
            self.weather.edid.as_deref().unwrap_or("?"),
            MOON_PHASES[self.moon_phase()],
            lum(ColorType::Sunlight),
            lum(ColorType::Ambient),
            lum(ColorType::SkyUpper),
            lum(ColorType::Horizon),
            lum(ColorType::Fog)
        )
    }

    pub fn describe(&self) -> String {
        if self.interior.is_some() {
            return "interior lighting (XCLL / template)".into();
        }
        format!(
            "{:02}:{:02}  climate {}  weather {}{}",
            self.hour as u32 % 24,
            ((self.hour.fract()) * 60.0) as u32,
            self.climate.edid.as_deref().unwrap_or("?"),
            self.weather.edid.as_deref().unwrap_or("?"),
            self.region().map_or(String::new(), |r| format!("  region {r}"))
        )
    }
}

/// Sample weather regions at cell entry or placement, using the camera point
/// [design: `SkyState::place_outdoors`, #2531]. Indoors (checked via [`indoors`] so
/// interior cells without XCLL/template lighting do not sample exterior regions with
/// interior coordinates [design, #5483]) keep the list [hypothesis].
pub fn weather_region(
    world: Res<WorldData>,
    cam: Query<&Transform, With<FlyCam>>,
    mut sky: ResMut<SkyState>,
    streamer: Option<Res<crate::world::Streamer>>,
    start_sky: Option<Res<crate::pilot::batch::StartSky>>,
) {
    // A reused worker has restored the destination sky while the old world is
    // still drawn under the cover. Sample its region when that world switches.
    if start_sky.is_some_and(|start| start.awaiting_destination()) {
        return;
    }
    let Ok(t) = cam.single() else { return };
    if indoors(streamer.as_deref(), Some(&sky)) {
        if !sky.placed {
            sky.place(None, true);
        }
        return;
    }
    let g = crate::world::bevy_to_game(t.translation);
    sky.place_outdoors(world.weather_regions, world.world, g.x, g.y);
}

/// The FormID of the worldspace's image space (WRLD INAM), or its parent's.
pub(crate) fn worldspace_image_space_id(world: &WorldData) -> Option<u32> {
    let inam = |id: u32| {
        let (pi, r) = fnv_world::fields::winner(world.lo, id)?;
        let f = fnv_world::fields::Fields::new(r, pi, world.schema).ok()?;
        fnv_world::fields::global(world.lo, pi, fnv_world::fields::formid_of(&f.get(b"INAM")?)?)
    };
    let ws = world.index.worldspaces.get(&world.world)?;
    inam(world.world).or_else(|| ws.parent.and_then(inam))
}

/// Sync live session `SetWeatherTraitNumeric` fog overrides (`15..=20`) from `Game::traits`
/// into [`SkyState::weather_fog_overrides`]. Keyed on `(game_instance_id, weather_fog_revision)`
/// so unchanged frames do zero work and game-instance switches or runtime drops clear stale
/// session overrides cleanly. Explicit console/CLI `sky.fog_override` precedence stays
/// intact in [`apply_cell_fog`] and [`SkyState::fog_power`].
pub fn sync_weather_fog(
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut sky: ResMut<SkyState>,
    mut seen: Local<Option<Option<(u64, u64)>>>,
) {
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let token = game.map(|g| g.weather_fog_sync_token());
    if *seen == Some(token) {
        return;
    }
    *seen = Some(token);
    let next = game.map(|g| g.weather_fog_overrides()).unwrap_or_default();
    if sky.weather_fog_overrides != next {
        sky.weather_fog_overrides = next;
        sky.refresh();
    }
}

/// Sync live session `SetWeatherRGBColor`, `SetWeatherImageSpaceMod`, and
/// `SetWeatherTransitionTimeOverride` overrides from `Game` into
/// [`SkyState::weather_visual_overrides`]. Keyed on `(game_instance_id,
/// weather_visual_revision)` so unchanged frames do zero work and game-instance switches
/// or runtime drops clear stale session overrides cleanly.
pub fn sync_weather_visuals(
    world: Res<WorldData>,
    script: Option<Res<nvf_play::script::ScriptState>>,
    mut sky: ResMut<SkyState>,
    mut seen: Local<Option<Option<(u64, u64)>>>,
) {
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    let token = game.map(|g| g.weather_visual_sync_token());
    if *seen == Some(token) {
        return;
    }
    *seen = Some(token);
    let next = match game {
        Some(g) => {
            let adapters = g
                .weather_adapter_overrides()
                .into_iter()
                .map(|(wid, slots)| {
                    let resolved = slots.map(|slot| {
                        slot.map(|id| (id != 0).then(|| adapter(world.lo, world.schema, id)).flatten())
                    });
                    (wid, resolved)
                })
                .collect();
            WeatherVisualOverrides {
                colors: g.weather_color_overrides(),
                cloud_colors: g.weather_cloud_color_overrides(),
                adapters,
                transition_seconds: g.weather_transition_override().map(|s| s as f32).filter(|s| s.is_finite()),
            }
        }
        None => WeatherVisualOverrides::default(),
    };
    if sky.weather_visual_overrides != next {
        sky.weather_visual_overrides = next;
        sky.refresh();
    }
}

/// A global variable's Editor ID.
fn global_edid(world: &WorldData, fid: u32) -> Option<String> {
    let (pi, r) = fnv_world::fields::winner(world.lo, fid)?;
    fnv_world::fields::Fields::new(r, pi, world.schema).ok()?.string(b"EDID")
}

/// A global variable's value by Editor ID (e.g. `GameDaysPassed`).
pub fn find_global(world: &WorldData, edid: &str) -> Option<f32> {
    world.lo.records.iter().enumerate().find_map(|(pi, recs)| {
        recs.iter().filter(|r| &r.header.sig == b"GLOB").find_map(|r| {
            let f = fnv_world::fields::Fields::new(r, pi, world.schema).ok()?;
            f.string(b"EDID")?.eq_ignore_ascii_case(edid).then(|| f.get(b"FLTV")?.as_f64().map(|v| v as f32)).flatten()
        })
    })
}

pub(crate) fn find_weather(world: &WorldData, name: &str) -> Option<u32> {
    if let Some(hex) = name.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).ok();
    }
    world.lo.records.iter().enumerate().find_map(|(pi, recs)| {
        recs.iter().filter(|r| &r.header.sig == b"WTHR").find_map(|r| {
            let f = fnv_world::fields::Fields::new(r, pi, world.schema).ok()?;
            let e = f.string(b"EDID")?;
            e.eq_ignore_ascii_case(name).then(|| world.lo.to_global(pi, r.header.form_id)).flatten()
        })
    })
}

/// The atmosphere dome, with each vertex's weights of the horizon, sky-lower and sky-upper
/// colours (the mesh's vertex colour: red, green, blue) kept from creation: the colours
/// are recomputed from these ([`dome_color`]).
#[derive(Component)]
pub struct SkyDome(Vec<[f32; 3]>);

impl SkyDome {
    /// The weights per vertex, in the mesh's vertex order (aerial.rs reads the dome's own
    /// weights by elevation).
    pub fn weights(&self) -> &[[f32; 3]] {
        &self.0
    }
}

#[cfg(test)]
impl SkyDome {
    /// A dome without vertex weights (other modules' tests: night_sky.rs, the volumetric clouds).
    pub(crate) fn for_test() -> Self {
        SkyDome(Vec::new())
    }
}

/// One of the four cloud layers (WTHR layer index) in one of two sets: the set showing
/// the current weather and the one fading out the previous weather.
#[derive(Component)]
pub struct CloudLayer {
    layer: usize,
    set: usize,
    /// Form ID of the weather whose texture this layer shows.
    shows: Option<u32>,
}

impl CloudLayer {
    /// The WTHR cloud layer (0-3) this dome shape draws (cloud_shadows.rs).
    pub(crate) fn layer(&self) -> usize {
        self.layer
    }

    /// The texture this shape shows now: set 0 the current weather's layer, set 1 the layer of
    /// the weather fading out, as [`update_clouds`] picks them (volumetric_clouds.rs keeps a
    /// backdrop the volume's cover left out on the main view by it).
    pub(crate) fn texture<'a>(&self, sky: &'a SkyState) -> Option<&'a str> {
        let w = if self.set == 0 { Some(&sky.weather) } else { sky.look.prev.as_ref() }?;
        w.cloud_textures.get(self.layer)?.as_deref()
    }

    /// A layer of set 0 showing nothing yet, for other modules' tests.
    #[cfg(test)]
    pub(crate) fn for_test(layer: usize) -> Self {
        CloudLayer { layer, set: 0, shows: None }
    }

    /// A layer of the given set showing nothing yet, for other modules' tests.
    #[cfg(test)]
    pub(crate) fn for_test_in(layer: usize, set: usize) -> Self {
        CloudLayer { layer, set, shows: None }
    }
}

#[derive(Component)]
pub struct Sun;

/// Render layer of what casts a sun shadow without being seen: the sun casts from it and
/// from the world's layer 0, and no camera draws it (the player's body in first person,
/// `player_body.rs`). Layer 1 is the water's (`reflection::WATER_LAYER`).
pub const SHADOW_LAYER: usize = 2;

/// Render layer of the player's first-person arms and their weapon: seen by the cameras,
/// and the sun does not cast from it (`player_body.rs`).
pub const ARMS_LAYER: usize = 3;

/// Render layer of what the cameras see of the player's third-person body and its weapon:
/// the sun casts from it, the flashlight does not (`flashlight.rs`; owner 2026-10-22: the
/// player casts no flashlight shadow, as the arms did aiming in third person).
pub const BODY_LAYER: usize = 4;

/// Alpha_Texture in a BSShaderProperty's shader flags (bit 8) [documented: nif.xml BSShaderFlags].
const ALPHA_TEXTURE: i64 = 1 << 8;

/// What a star dome adds, as a share of its texture's display value × the weather's
/// stars colour [hypothesis, fitted 2026-10-23 to the original's clear Mojave night at
/// 23:00 (star peaks p50 39, p90 69, max 143 grey in a 1280 × 720 frame at FOV 75; this
/// value gives 40, 76, 130); the same value leaves the Big MT's stars about 1.7 × the
/// original's, as much as our grade lifts that sky's background (world.md §6 "Star
/// domes")]. The material's emissive multiplier (× 1 Mojave, × 10 Big MT) is not used.
const STAR_STRENGTH: f32 = 0.25;

/// The climate's star model.
#[derive(Component)]
pub struct Stars;

/// The moon disc with one texture per phase (MOON_PHASES order).
#[derive(Component)]
pub struct MoonDisc {
    phases: Vec<Option<Handle<Image>>>,
    shown: Option<usize>,
}

/// Geometry of one shape of a sky mesh, in game space (z up).
struct SkyShape {
    /// The SkyShaderProperty's texture (file_name), if any.
    texture: Option<String>,
    /// The SkyShaderProperty's shader flags set Alpha_Texture (bit 8).
    alpha_texture: bool,
    positions: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    uv: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

/// The triangle shapes of a sky NIF in file order (their transforms are the identity in
/// the game's sky meshes [observed]).
fn sky_shapes(data: &GameData, path: &str) -> Vec<SkyShape> {
    let Some(bytes) = data.read(path) else {
        warn!("{path}: not found; using the fallback sky");
        return Vec::new();
    };
    // A panic reading a broken file counts as a file with no shapes (the fallback sky).
    let read = nvf_assets::guard::guarded(|| Ok(read_sky_shapes(data, &bytes)));
    read.unwrap_or_else(|e| {
        warn!("{path}: not read ({e}); using the fallback sky");
        Vec::new()
    })
}

fn read_sky_shapes(data: &GameData, bytes: &[u8]) -> Vec<SkyShape> {
    let Ok(file) = NifFile::parse(bytes, Some(&data.schema)) else { return Vec::new() };
    let dec = Decoded::new(&file, bytes, &data.schema);
    scene_objects(&file, &dec)
        .iter()
        .filter(|o| !o.is_node)
        .filter_map(|o| {
            let shape = dec.blocks[o.block].as_ref().ok()?;
            let md = mesh_data(dec.get(shape.block_ref("data")?)?);
            let n = md.positions.len();
            if n == 0 || md.triangles.is_empty() {
                return None;
            }
            let colors = if md.colors.len() == n { md.colors } else { vec![[1.0; 4]; n] };
            let uv = md.uv_sets.into_iter().next().filter(|u| u.len() == n).unwrap_or_else(|| vec![[0.0; 2]; n]);
            let indices = md.triangles.iter().filter(|t| t.iter().all(|&i| (i as usize) < n)).flatten().copied().collect();
            let props: Vec<_> = shape.refs("properties").unwrap_or_default().iter().filter_map(|&r| dec.get(r)).collect();
            let texture = props.iter().find_map(|p| p.text("file_name").filter(|t| !t.is_empty()).map(str::to_string));
            let alpha_texture = props.iter().filter_map(|p| p.int("shader_flags")).any(|f| f & ALPHA_TEXTURE != 0);
            Some(SkyShape { texture, alpha_texture, positions: md.positions, colors, uv, indices })
        })
        .collect()
}

fn sky_mesh(s: &SkyShape, colors: Vec<[f32; 4]>) -> Mesh {
    let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, s.positions.clone());
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; s.positions.len()]);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, s.uv.clone());
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    m.insert_indices(Indices::U32(s.indices.clone()));
    m
}

/// A sky mesh for a blended or additive part, its bounds centred on its own origin.
/// Bevy sorts transparent meshes by the view depth of their bounding box's centre plus
/// the depth bias [documented: vendored bevy_pbr material.rs, `aabb_center`]. The sky
/// parts sit on the camera, but `clouds.nif`'s shapes have centres of their own, and at
/// the sky's scale (525 times for the clouds) those lie tens of thousands of units apart
/// in view depth: the camera's pitch, not the cloud layers' bias steps of 1, ordered the
/// blended layers, and a slight look up or down swapped them (the cloud flicker, #5340).
/// Bounds even about the origin put every such part at the camera's own depth, so only
/// [`SKY_SORT_BIAS`]'s steps order them. The box encloses the shape, so culling still
/// holds it (the vertices are not compressed, the only other use of these bounds).
fn sorted_sky_mesh(s: &SkyShape, colors: Vec<[f32; 4]>) -> Mesh {
    let mut m = sky_mesh(s, colors);
    let half = s.positions.iter().fold(bevy::math::Vec3A::ZERO, |h, p| h.max(bevy::math::Vec3A::from_array(*p).abs()));
    m.final_aabb = Some(bevy::shape::Aabb3d { min: -half, max: half });
    m
}

/// Fallback dome: a sphere (game space, z up) with weights from height, in the sky
/// mesh's channels (red horizon, green sky-lower, blue sky-upper): sky-lower to sky-upper
/// over the lower half of the upper hemisphere, sky-lower to the horizon colour just below
/// the horizon.
fn fallback_dome() -> SkyShape {
    let mut sphere = Sphere::new(NIF_SKY_RADIUS).mesh().uv(48, 24);
    let pos: Vec<[f32; 3]> = match sphere.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(p)) => p.iter().map(|v| [v[0], -v[2], v[1]]).collect(),
        _ => Vec::new(),
    };
    let colors = pos
        .iter()
        .map(|p| {
            let y = p[2] / NIF_SKY_RADIUS;
            if y >= 0.0 {
                let t = (y / 0.5).clamp(0.0, 1.0).sqrt();
                [0.0, 1.0 - t, t, 1.0]
            } else {
                // Sky-lower turns to the horizon colour over the first fifth below the horizon.
                let t = (-y / 0.2).clamp(0.0, 1.0);
                [t, 1.0 - t, 0.0, 1.0]
            }
        })
        .collect();
    let n = pos.len();
    let indices = match sphere.indices_mut() {
        Some(Indices::U32(i)) => i.clone(),
        Some(Indices::U16(i)) => i.iter().map(|&x| x as u32).collect(),
        None => Vec::new(),
    };
    SkyShape { texture: None, alpha_texture: false, positions: pos, colors, uv: vec![[0.0; 2]; n], indices }
}

/// Transform of a sky mesh around the camera: game space to Bevy, scaled to the dome.
fn sky_transform(at: Vec3) -> Transform {
    Transform { translation: at, rotation: game_to_bevy().rotation, scale: Vec3::splat(DOME_RADIUS / NIF_SKY_RADIUS) }
}

#[allow(clippy::too_many_arguments)]
pub fn setup_sky(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SkyMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut textures: ResMut<TextureCache>,
    data: Res<GameData>,
    sky: Res<SkyState>,
    map: Option<Res<bevy::light::DirectionalLightShadowMap>>,
    existing_smooth: Option<Res<SmoothSkySun>>,
) {
    let smooth_sun = match existing_smooth {
        Some(existing) => existing.0.clone(),
        None => {
            let handle = buffers.add(ShaderBuffer::new(
                vec![smooth_sun_value(sky.sun_light_dir())],
                RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
            ));
            commands.insert_resource(SmoothSkySun(handle.clone()));
            handle
        }
    };
    let sun_tex = sky.climate.sun_texture.as_deref().and_then(|t| textures.get(t, true, &data, &mut images, None));
    let glare_tex = sky.climate.sun_glare_texture.as_deref().and_then(|t| textures.get(t, true, &data, &mut images, None));
    let atmosphere = sky_shapes(&data, "meshes\\sky\\atmosphere.nif").into_iter().next().unwrap_or_else(fallback_dome);
    let weights = atmosphere.colors.clone();
    // Per vertex: the weights of the horizon, sky-lower and sky-upper colours (red,
    // green, blue).
    let dome: Vec<[f32; 3]> = weights.iter().map(|w| [w[0], w[1], w[2]]).collect();
    // The same weights by height, for the reflection cube's sky (reflection_sky.rs).
    commands.insert_resource(crate::reflection_sky::DomeProfile::from_vertices(&atmosphere.positions, &atmosphere.colors));
    commands.spawn((
        Name::new("Sky"),
        SkyDome(dome),
        Mesh3d(meshes.add(sky_mesh(&atmosphere, weights))),
        // Opaque, so it is drawn before every transparent part of the world.
        MeshMaterial3d(materials.add({
            let mut m = sky_material(StandardMaterial::default(), 2.0);
            m.extension.sun_texture = sun_tex;
            m.extension.glare_texture = glare_tex.clone();
            m.extension.smooth_sun = smooth_sun.clone();
            m
        })),
        sky_transform(Vec3::ZERO),
        NotShadowCaster,
        NotShadowReceiver,
    ));
    for (layer, shape) in sky_shapes(&data, "meshes\\sky\\clouds.nif").iter().take(4).enumerate() {
        // Vertex alpha fades the layer out; the colour comes from the weather.
        let colors: Vec<[f32; 4]> = shape.colors.iter().map(|c| [1.0, 1.0, 1.0, c[3]]).collect();
        let mesh = meshes.add(sorted_sky_mesh(shape, colors));
        for set in 0..2 {
            commands.spawn((
                Name::new(format!("Cloud layer {layer}.{set}")),
                CloudLayer { layer, set, shows: None },
                Mesh3d(mesh.clone()),
                MeshMaterial3d(materials.add({
                    let mut m = sky_material(
                        StandardMaterial { alpha_mode: AlphaMode::Blend, depth_bias: SKY_SORT_BIAS + (2 * layer + set) as f32, ..default() },
                        1.0,
                    );
                    m.extension.glare_texture = glare_tex.clone();
                    m.extension.smooth_sun = smooth_sun.clone();
                    m
                })),
                // Inside the atmosphere dome, which writes depth ([`CLOUD_INSET`]).
                sky_transform(Vec3::ZERO).with_scale(Vec3::splat(DOME_RADIUS / NIF_SKY_RADIUS * CLOUD_INSET)),
                Visibility::Hidden,
                NotShadowCaster,
                NotShadowReceiver,
            ));
        }
    }
    // Stars: inside the atmosphere dome, drawn before the moon, sun and clouds.
    if let Some(model) = sky.climate.model.as_deref() {
        let shapes = sky_shapes(&data, &format!("meshes\\{model}"));
        // The star sphere is about 16 units in radius [observed: Sky\Stars.nif].
        let radius = shapes
            .iter()
            .flat_map(|s| s.positions.iter())
            .map(|p| Vec3::from_array(*p).length())
            .fold(0.0f32, f32::max)
            .max(1.0);
        for shape in &shapes {
            let tex = shape.texture.as_deref().and_then(|t| textures.get(t, true, &data, &mut images, None));
            commands.spawn((
                Name::new("Stars"),
                Stars,
                Mesh3d(meshes.add(sorted_sky_mesh(shape, vec![[1.0; 4]; shape.positions.len()]))),
                MeshMaterial3d(materials.add({
                    let mut m = sky_material(StandardMaterial {
                        base_color: Color::LinearRgba(LinearRgba::new(0.0, 0.0, 0.0, 1.0)),
                        base_color_texture: tex,
                        alpha_mode: AlphaMode::Add,
                        depth_bias: SKY_SORT_BIAS - 30.0,
                        ..default()
                    }, 0.0);
                    // Additive (NiAlphaProperty ONE/ONE): the texture's alpha weighs the
                    // colour only where the shader flags set Alpha_Texture (sky.wesl).
                    m.extension.light.params.y = if shape.alpha_texture { 1.0 } else { 0.0 };
                    m.extension.smooth_sun = smooth_sun.clone();
                    m
                })),
                Transform { rotation: game_to_bevy().rotation, scale: Vec3::splat(0.9 * SKY_INNER / radius), ..default() },
                NotShadowCaster,
                NotShadowReceiver,
            ));
        }
    }
    if sky.climate.has_moon() {
        // A script's texture for a phase in place of the phase's own (SetMoonTexture).
        let phases = MOON_PHASES
            .iter()
            .zip(&sky.moon_textures)
            .map(|(p, set)| match set {
                Some(t) => textures.get(t, true, &data, &mut images, None),
                None => textures.get(&format!("sky\\masser_{p}.dds"), true, &data, &mut images, None),
            })
            .collect();
        commands.spawn((
            Name::new("Moon disc"),
            MoonDisc { phases, shown: None },
            Mesh3d(meshes.add(Mesh::from(Rectangle::new(MOON_SIZE, MOON_SIZE)))),
            MeshMaterial3d(materials.add({
                let mut m = moon_material();
                m.extension.smooth_sun = smooth_sun.clone();
                m
            })),
            Transform::from_scale(Vec3::ZERO),
            NotShadowCaster,
            NotShadowReceiver,
        ));
    }
    // Spawned indoors with the No sun shadows indoors row on (a load into an interior), the
    // sun starts without maps or cascades rather than waiting for graphics.rs
    // `sun_shadow_quality` to take them off (#5246).
    let casts = sky.shadows && !interior_sun_unshadowed(&sky);
    let mut sun = commands.spawn((
        Name::new("Sun"),
        Sun,
        DirectionalLight {
            illuminance: PI * light_unit(),
            shadow_maps_enabled: casts,
            shadow_depth_bias: SUN_DEPTH_BIAS,
            ..default()
        },
        Transform::IDENTITY,
        // A light's shadow casters are the entities on its layers; it lights the views
        // whose layers meet its own, so the main and the reflection camera as before.
        RenderLayers::from_layers(&[0, SHADOW_LAYER, BODY_LAYER]),
        // On the current seamless doors place's slot (place_layers.rs).
        crate::place_layers::SlotAware,
    ));
    if casts {
        sun.insert(shadow_cascades(sky.shadow_distance, sky.shadow_reach, sky.shadow_layout, map_side(map.as_deref())));
    }
}

/// Depth bias for the sun's directional light, game units (#6216; the first-person arms shade has
/// its own finer `player_body::ARMS_SHADE_DEPTH_BIAS`):
/// Bevy's metre-scale default (`0.02` m) scaled by [`crate::flashlight::UNITS_PER_METRE`]
/// (`70.0` units/m = `1.4` game units), matching `flashlight.rs` (`SPOT_DEPTH_BIAS`) [design].
/// The normal bias (`1.8`) already scales by `cascade.texel_size` in Bevy's shader.
pub const SUN_DEPTH_BIAS: f32 = DirectionalLight::DEFAULT_SHADOW_DEPTH_BIAS * crate::flashlight::UNITS_PER_METRE;

/// How far toward the sun each of the sun's shadow cascades reaches before its casters
/// are squashed onto its near plane, past the nearest of the view's slice (game units).
/// Bevy puts a cascade's near plane at the slice's corner nearest the sun, which with the
/// sun behind the camera lies just in front of the eye: the player's unseen body and a
/// wall behind it would both land on that plane, and the arms' shadows from beyond the
/// body (nif_material.wesl `shadow_past_body`) could not tell them apart. Pushed back by
/// this much the body keeps its true depth [engineering choice: well past the body's
/// reach behind the eye, about 100 units].
pub const SUN_REACH_BACK: f32 = 256.0;

/// Move the near plane of a directional light's cascade `extra` units further toward the
/// light, keeping its far plane: the depth range (reverse Z, near 1, far 0) is stretched
/// over the longer box. Its projection and view-projection change alike.
pub fn reach_toward_light(cascade: &mut bevy::light::cascade::Cascade, extra: f32) {
    // Bevy's projection maps the light-space depth z (0 at the near plane, -range at the
    // far) to r z + 1 with r = 1 / range; wanted is r' (z - extra) + 1 with
    // r' = 1 / (range + extra), so NDC depth d becomes s d + 1 - s - r' extra, s = r' / r.
    let r = cascade.clip_from_cascade.z_axis.z;
    if r <= 0.0 || extra <= 0.0 {
        return;
    }
    let r_new = 1.0 / (1.0 / r + extra);
    let s = r_new / r;
    let remap = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, s, 0.0), Vec4::new(0.0, 0.0, 1.0 - s - r_new * extra, 1.0));
    cascade.clip_from_cascade = remap * cascade.clip_from_cascade;
    cascade.clip_from_world = remap * cascade.clip_from_world;
}

/// Stretch the sun's shadow cascades [`SUN_REACH_BACK`] toward the sun (PostUpdate, after
/// Bevy builds them each frame and before their frusta and shadow views are made; after
/// they are anchored and before the held ones are given back: shadow_anchor.rs
/// `cascade_edits` says why).
pub fn reach_toward_sun(mut suns: Query<&mut bevy::light::Cascades, With<Sun>>) {
    for mut cascades in &mut suns {
        for view in cascades.cascades.values_mut() {
            for cascade in view.iter_mut() {
                reach_toward_light(cascade, SUN_REACH_BACK);
            }
        }
    }
}

/// Project a caster's local AABB onto the sun's light-space `(lx, ly)` axes, returning its
/// projected 2D centre and base half-extents (before adding any cascade-specific filter margin).
#[inline]
fn project_caster_bounds(
    aabb: &bevy::camera::primitives::Aabb,
    at: &GlobalTransform,
    lx: Vec3,
    ly: Vec3,
) -> (Vec2, Vec2) {
    let place = at.affine();
    let world_c = Vec3::from(place.transform_point3a(aabb.center));
    let centre = Vec2::new(lx.dot(world_c), ly.dot(world_c));
    let c0 = Vec3::from(place.matrix3.x_axis);
    let c1 = Vec3::from(place.matrix3.y_axis);
    let c2 = Vec3::from(place.matrix3.z_axis);
    let half = Vec3::from(aabb.half_extents);
    let base_reach = Vec2::new(
        Vec3::new(lx.dot(c0), lx.dot(c1), lx.dot(c2)).abs().dot(half),
        Vec3::new(ly.dot(c0), ly.dot(c1), ly.dot(c2)).abs().dot(half),
    );
    (centre, base_reach)
}

/// Precompute each active sun cascade's 2D light-space frustum-slice convex hull before
/// `SimulationLightSystems::CheckLightVisibility` so `check_dir_light_mesh_visibility`
/// rejects out-of-slice casters *before* marking them `ViewVisibility::VISIBLE` (preventing
/// ~5,500 trimmed meshes from flip-flopping visibility between drawn and held cascade
/// frames and churning GPU mesh instance buffers) [design].
#[allow(clippy::type_complexity)]
pub fn prepare_sun_slice_hulls(
    suns: Query<(Entity, &bevy::light::Cascades, &CascadeShadowConfig, &GlobalTransform), With<Sun>>,
    views: Query<(&GlobalTransform, &Projection)>,
    share: Option<Res<crate::shadow_rate::MirrorShadowShare>>,
    hold: Option<Res<bevy::pbr::HoldDirectionalShadowMaps>>,
    skip: Option<Res<bevy::light::NvfSkipDirLightShadowView>>,
    slice_hulls: Option<ResMut<bevy::light::NvfDirLightSliceHulls>>,
) {
    let Some(mut slice_hulls) = slice_hulls else { return };
    slice_hulls.entries.clear();
    let shared_mirror = share.as_ref().and_then(|s| s.0).map(|(_, mirror)| mirror);
    let held_mask = skip.as_ref().map_or(0, |s| s.held_mask) | hold.as_ref().map_or(0, |h| h.0);
    for (light_entity, cascades, config, light) in &suns {
        let light_from_world = Mat3::from_quat(light.rotation()).transpose();
        let lx = bevy::math::Vec3A::from(light_from_world.row(0));
        let ly = bevy::math::Vec3A::from(light_from_world.row(1));
        let lx3 = light_from_world.row(0);
        let ly3 = light_from_world.row(1);
        let near_bounds = std::iter::once(config.minimum_distance).chain(config.bounds.iter().map(|b| b * (1.0 - config.overlap_proportion)));
        let bounds: Vec<(f32, f32)> = near_bounds.zip(config.bounds.iter().copied()).collect();
        for (view, cs) in &cascades.cascades {
            if shared_mirror == Some(*view) || skip.as_ref().is_some_and(|s| s.skips(*view)) {
                continue;
            }
            let Ok((at, projection)) = views.get(*view) else { continue };
            let world_from_view = at.affine();
            let mut per_cascade = Vec::with_capacity(cs.len());
            for (cascade_idx, (c, &(near, far))) in cs.iter().zip(&bounds).enumerate() {
                if cascade_idx < 32 && (held_mask & (1u32 << cascade_idx)) != 0 {
                    per_cascade.push(None);
                    continue;
                }
                let outline = hull(projection.get_frustum_corners(-near, -far).map(|p| {
                    let wp = Vec3::from(world_from_view.transform_point3a(p));
                    Vec2::new(lx3.dot(wp), ly3.dot(wp))
                }));
                let edges = outline_edges(&outline);
                per_cascade.push(Some(bevy::light::NvfDirLightSliceHull {
                    lx,
                    ly,
                    margin: SLICE_MARGIN_TEXELS * c.texel_size,
                    edges,
                }));
            }
            slice_hulls.entries.push((light_entity, *view, per_cascade));
        }
    }
}

/// Drop the sun's casters that cannot shade anything a cascade covers. Seen from the sun,
/// a caster shades a receiver only if it covers it, and a cascade's receivers all lie in
/// the slice of the camera's view it was fitted to; Bevy draws everything in the square
/// around that slice's outline (`bevy_light` `calculate_cascade`), so the square's corners
/// hold casters for nothing. Kept: whatever comes within [`SLICE_MARGIN_TEXELS`] of the
/// outline, for the shadow filter's reach.
#[allow(clippy::type_complexity)]
pub fn sun_casters_over_slice(
    mut suns: Query<(Entity, &mut bevy::camera::visibility::CascadesVisibleEntities, &bevy::light::Cascades, &CascadeShadowConfig, &GlobalTransform), With<Sun>>,
    views: Query<(&GlobalTransform, &Projection)>,
    casters: Query<(&bevy::camera::primitives::Aabb, &GlobalTransform, Has<crate::grass::GrassChunk>)>,
    share: Option<Res<crate::shadow_rate::MirrorShadowShare>>,
    hold: Option<Res<bevy::pbr::HoldDirectionalShadowMaps>>,
    slice_hulls: Option<Res<bevy::light::NvfDirLightSliceHulls>>,
    mut projected_cache: Local<bevy::ecs::entity::EntityHashMap<Option<(Vec2, Vec2, bool)>>>,
) {
    let shared_mirror = share.as_ref().and_then(|s| s.0).map(|(_, mirror)| mirror);
    let held_mask = hold.as_ref().map_or(0, |h| h.0);
    let slice_hulls = slice_hulls.as_deref();
    for (light_entity, mut visible, cascades, config, light) in &mut suns {
        let light_from_world = Mat3::from_quat(light.rotation()).transpose();
        let lx = light_from_world.row(0);
        let ly = light_from_world.row(1);
        let near_bounds = std::iter::once(config.minimum_distance).chain(config.bounds.iter().map(|b| b * (1.0 - config.overlap_proportion)));
        let bounds: Vec<(f32, f32)> = near_bounds.zip(config.bounds.iter().copied()).collect();
        // Count active (non-shared, non-held, not already inline-culled) cascades so a
        // zero/single-cascade frame avoids hash table insertion overhead while multi-cascade
        // fallback frames reuse each caster's projected bounds across cascades [design].
        let active_cascades: usize = visible
            .entities
            .iter()
            .filter(|(view, _)| shared_mirror != Some(**view) && views.contains(**view))
            .filter_map(|(view, lists)| cascades.cascades.get(view).map(|cs| (view, lists, cs)))
            .map(|(view, lists, cs)| {
                let pre_culled = slice_hulls.and_then(|h| {
                    h.entries.iter().find(|(l, v, _)| *l == light_entity && *v == *view).map(|(_, _, list)| list.as_slice())
                });
                lists
                    .iter()
                    .zip(cs)
                    .zip(&bounds)
                    .enumerate()
                    .filter(|(idx, _)| {
                        !(*idx < 32 && (held_mask & (1u32 << *idx)) != 0)
                            && !pre_culled.and_then(|p| p.get(*idx)).is_some_and(Option::is_some)
                    })
                    .count()
            })
            .sum();
        let has_pre_culled_far = visible.entities.iter().any(|(view, lists)| {
            shared_mirror != Some(*view)
                && slice_hulls
                    .and_then(|h| h.entries.iter().find(|(l, v, _)| *l == light_entity && *v == *view))
                    .is_some_and(|(_, _, pre)| {
                        lists.iter().enumerate().skip(1).any(|(idx, list)| {
                            !list.entities.is_empty()
                                && !(idx < 32 && (held_mask & (1u32 << idx)) != 0)
                                && pre.get(idx).is_some_and(Option::is_some)
                        })
                    })
        });
        if active_cascades == 0 && !has_pre_culled_far {
            continue;
        }
        let use_cache = active_cascades > 1;
        if use_cache {
            projected_cache.clear();
        }
        for (view, lists) in visible.entities.iter_mut() {
            // `shadow_rate::share_mirror_casters` runs right after this system and replaces
            // the shared mirror's caster lists with the main camera's lists [design].
            if shared_mirror == Some(*view) {
                continue;
            }
            let pre_culled = slice_hulls.and_then(|h| {
                h.entries.iter().find(|(l, v, _)| *l == light_entity && *v == *view).map(|(_, _, list)| list.as_slice())
            });
            let (Ok((at, projection)), Some(cs)) = (views.get(*view), cascades.cascades.get(view)) else { continue };
            let world_from_view = at.affine();
            for (cascade_idx, ((list, c), (near, far))) in lists.iter_mut().zip(cs).zip(&bounds).enumerate() {
                // Held cascades are not redrawn this frame (`HoldDirectionalShadowMaps`) [design].
                if cascade_idx < 32 && (held_mask & (1u32 << cascade_idx)) != 0 {
                    continue;
                }
                // Already slice-culled inline during `check_dir_light_mesh_visibility` [design].
                // Still strip grass chunks from Cascade 1+ so foreground grass only casts in Cascade 0.
                if pre_culled.and_then(|p| p.get(cascade_idx)).is_some_and(Option::is_some) {
                    if cascade_idx > 0 {
                        list.entities.retain(|e| !casters.get(*e).is_ok_and(|(_, _, is_grass)| is_grass));
                    }
                    continue;
                }
                let outline = hull(projection.get_frustum_corners(-near, -far).map(|p| {
                    let wp = Vec3::from(world_from_view.transform_point3a(p));
                    Vec2::new(lx.dot(wp), ly.dot(wp))
                }));
                let edges = outline_edges(&outline);
                let margin = SLICE_MARGIN_TEXELS * c.texel_size;
                if use_cache {
                    list.entities.retain(|e| {
                        let projected = *projected_cache.entry(*e).or_insert_with(|| {
                            casters.get(*e).ok().map(|(aabb, at, is_grass)| {
                                let (centre, base_reach) = project_caster_bounds(aabb, at, lx, ly);
                                (centre, base_reach, is_grass)
                            })
                        });
                        let Some((centre, base_reach, is_grass)) = projected else { return true };
                        // Grass casts shadows only into near-field Cascade 0 (bounded shadow cost,
                        // crisp foreground tuft grounding under Physical lighting) [design, #6075].
                        if is_grass && cascade_idx > 0 {
                            return false;
                        }
                        overlaps_edges(&edges, centre, base_reach + Vec2::splat(margin))
                    });
                } else {
                    list.entities.retain(|e| {
                        let Ok((aabb, at, is_grass)) = casters.get(*e) else { return true };
                        // Grass casts shadows only into near-field Cascade 0 (bounded shadow cost,
                        // crisp foreground tuft grounding under Physical lighting) [design, #6075].
                        if is_grass && cascade_idx > 0 {
                            return false;
                        }
                        let (centre, base_reach) = project_caster_bounds(aabb, at, lx, ly);
                        overlaps_edges(&edges, centre, base_reach + Vec2::splat(margin))
                    });
                }
            }
        }
    }
}

/// How far past a slice's outline a caster still counts, in the cascade's shadow-map
/// texels [engineering choice: wider than the shadow filter's reach, a few texels].
const SLICE_MARGIN_TEXELS: f32 = 8.0;

/// Precomputed outward unit normal, its absolute value, and support offset `n · a` for
/// each edge of a convex hull so per-caster overlap tests avoid `sqrt` and division [design].
fn outline_edges(outline: &[Vec2]) -> Vec<(Vec2, Vec2, f32)> {
    (0..outline.len())
        .map(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
            let n = (-(b - a).perp()).normalize_or_zero();
            (n, n.abs(), n.dot(a))
        })
        .collect()
}

fn overlaps_edges(edges: &[(Vec2, Vec2, f32)], centre: Vec2, reach: Vec2) -> bool {
    edges.iter().all(|&(n, n_abs, limit)| n.dot(centre) - n_abs.dot(reach) <= limit)
}

#[cfg(test)]
#[path = "sky_slice_culling_tests.rs"]
mod sky_slice_culling_tests;

/// The convex hull of `points`, counter-clockwise (monotone chain).
fn hull<const N: usize>(mut points: [Vec2; N]) -> Vec<Vec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let mut out: Vec<Vec2> = Vec::with_capacity(2 * N);
    for pass in 0..2 {
        let start = out.len();
        for i in 0..N {
            let p = if pass == 0 { points[i] } else { points[N - 1 - i] };
            while out.len() >= start + 2 && (out[out.len() - 1] - out[out.len() - 2]).perp_dot(p - out[out.len() - 2]) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// Whether the rectangle `centre` ± `reach` overlaps the convex polygon `outline`
/// (counter-clockwise): separated only along one of the outline's edges (the rectangle's
/// own axes are the cascade's square, which Bevy has tested already).
#[cfg_attr(not(test), allow(dead_code))]
fn overlaps(outline: &[Vec2], centre: Vec2, reach: Vec2) -> bool {
    overlaps_edges(&outline_edges(outline), centre, reach)
}

/// Whether the sun casts shadows with its shadows switched `on` and a shadow distance of
/// `distance`: a distance of 0 (the Shadow distance row's 0%, the menu overhaul) casts none.
/// The one test for both [`set_shadows`] and graphics.rs `SunShadowKey::wanted`.
pub(crate) fn casts_sun_shadows(on: bool, distance: f32) -> bool {
    on && distance > 0.0
}

/// The settings page's No sun shadows indoors row (#5246; [`SkyState::no_interior_sun_shadows`]).
pub const NO_INTERIOR_SUN_SHADOWS_KEY: &str = "no-interior-sun-shadows";

/// Whether the sun (here the cell's directional light) casts no shadow maps because this is
/// an interior with lighting of its own and the No sun shadows indoors row is on (#5246).
/// With the row off (the default) the sun casts the day's shadows indoors, as before. The
/// one test for [`set_shadows`], the sun spawned in [`setup_sky`] and graphics.rs
/// `shadow_key_of`.
pub(crate) fn interior_sun_unshadowed(sky: &SkyState) -> bool {
    sky.no_interior_sun_shadows && sky.interior.is_some()
}

/// The sun's shadow cascades, in game units ([`shadow_cascade_layout`]), for shadow maps
/// `map` texels on a side.
pub(crate) fn shadow_cascades(distance: f32, reach: f32, layout: CascadeLayout, map: usize) -> CascadeShadowConfig {
    let (bounds, overlap_proportion) = shadow_cascade_layout(distance, reach, layout, map);
    CascadeShadowConfig { bounds, overlap_proportion, minimum_distance: SHADOW_MINIMUM_DISTANCE }
}

/// The side of the sun's shadow maps (texels): the resource's, or Bevy's default without
/// it (2048, graphics.rs `SHADOW_MAP` too).
pub(crate) fn map_side(map: Option<&bevy::light::DirectionalLightShadowMap>) -> usize {
    map.map_or_else(|| bevy::light::DirectionalLightShadowMap::default().size, |m| m.size)
}

/// Where the sun's cascades start (game units from the camera) and how far each overlaps
/// the one before it (a share of its far bound), as Bevy's builder was given them here
/// before; Quality with the larger maps blends over [`WIDE_SHADOW_OVERLAP`].
const SHADOW_MINIMUM_DISTANCE: f32 = 5.0;
const SHADOW_OVERLAP: f32 = 0.2;
/// The first cascade's far bound is no nearer than this (game units) at short shadow
/// distances, unless half the last bound is nearer still ([`shadow_cascade_layout`]).
const FIRST_CASCADE_FLOOR: f32 = 200.0;
/// The least step between two neighbouring far bounds, as a share of the room between the
/// first bound and the last ([`shadow_cascade_layout`]) [engineering choice: small enough
/// to leave every layout's shares alone at the usual distances; with at most 4
/// cascades the steps take at most 15 % of the room].
const MIN_CASCADE_STEP: f32 = 0.05;
/// The far bounds of all cascades but the last, as shares of the shadow distance
/// [engineering choice: the contributor's proposal in #2843, for the maintainer to decide.
/// The shadows were sharp only in a small radius around the player and coarse beyond,
/// worst on Performance, where everything past the first bound's 667 units lay on the last
/// cascade]. [observed 2026-11-16, the view and settings of [`CascadeLayout`]]
///
/// Performance's 3 cascades: at 8,000 units 1,500 and 4,500. With 2048² maps 3.09-3.11 ms
/// a frame against 3.05-3.10 for the 2 cascades of before (667, 12,000), and a telegraph
/// pole's crossarm past 667 units cast a clean shadow instead of a shapeless blob.
const SHADOW_SHARES_PERFORMANCE: [f32; 2] = [0.1875, 0.5625];
/// Quality's 4 cascades with maps smaller than [`WIDE_SHADOW_MAP`] (2048²): at 8,000 units
/// 700, 2,000, 5,000, 3.22 ms against 3.15-3.16 for the 3 of before. A farther first bound
/// costs sharpness at the player's feet with these maps (a wire's shadow crisp at 0.77
/// units a texel, soft at 1.15, blurred at 1.72), so their first bound stays near.
const SHADOW_SHARES_QUALITY: [f32; 3] = [0.0875, 0.25, 0.625];
/// Quality's 4 cascades with maps of [`WIDE_SHADOW_MAP`] or more (4096²): 0.1875, 0.4375
/// and 0.875 of the distance, the second and third capped at [`SHADOW_CAPS_QUALITY_WIDE`]
/// of the last bound, blended over [`WIDE_SHADOW_OVERLAP`]. With Longer shadows (reach
/// 1.5) at 8,000 units: 1,500, 3,500, 7,000, 12,000, the layout measured and pictured on
/// 2026-11-16: 3.43-3.48 ms against 3.38 for the 3 of before with these maps; the near
/// shadow stays crisp (0.86 units a texel) with the seams farther out.
const SHADOW_SHARES_QUALITY_WIDE: [f32; 3] = [0.1875, 0.4375, 0.875];
/// The caps of Quality's in-between bounds with the larger maps, as shares of the last
/// bound (none on the first) [engineering choice, #2843 review, for the maintainer to
/// decide: without Longer shadows (reach 1) the uncapped bounds end at 1,500, 3,500, 7,000
/// of 8,000, and with the 0.4 blend band the fourth cascade (4,200-8,000) would add almost
/// nothing beside the third (2,100-7,000) for a fourth draw]. At reach 1.5 they leave the
/// measured layout as it is (3,500 under 3,600, 7,000 under 7,200); at reach 1 they give
/// 1,500, 2,400, 4,800, 8,000, derived by this rule; its cost was not measured.
const SHADOW_CAPS_QUALITY_WIDE: [f32; 3] = [f32::INFINITY, 0.3, 0.6];
/// The shadow map side from which Quality takes [`SHADOW_SHARES_QUALITY_WIDE`].
const WIDE_SHADOW_MAP: usize = 4096;
/// The overlap (blend band) of Quality's cascades with the larger maps: seams farther out
/// are wider apart in texel size, and a wider band hides them [engineering choice, #2843].
const WIDE_SHADOW_OVERLAP: f32 = 0.4;

/// The far bounds of the sun's shadow cascades (game units from the camera, nearest
/// first) and their overlap, for `layout` and shadow maps `map` texels on a side. The last
/// bound is `distance` × `reach` (`reach` 1, or more with the longer shadows of
/// `graphics.rs`), so the Shadow distance slider and `--shadow-distance` move them all; the
/// others are not stretched by `reach`.
///
/// - Performance: the shares of `distance` in [`SHADOW_SHARES_PERFORMANCE`], whatever the
///   map size; overlap [`SHADOW_OVERLAP`].
/// - Quality: [`SHADOW_SHARES_QUALITY`] and [`SHADOW_OVERLAP`] with maps under
///   [`WIDE_SHADOW_MAP`]; from it [`SHADOW_SHARES_QUALITY_WIDE`], each in-between bound
///   capped at its [`SHADOW_CAPS_QUALITY_WIDE`] share of the last, and
///   [`WIDE_SHADOW_OVERLAP`].
/// - Spaced(n) (`--graphics-cycle cascades=<n>`): Bevy's geometric spacing from a first
///   bound of a twelfth of `distance`, as every count had it before #2843, so that
///   measurements of then still compare; overlap [`SHADOW_OVERLAP`].
/// - One cascade (the moon's, Spaced(1)): `distance` × `reach`.
///
/// At short distances (the Shadow distance row's least step above 0 % is a fifth of
/// `--shadow-distance`, and `--shadow-distance` itself may be short; at 0 the sun casts
/// none, [`casts_sun_shadows`], though the layout is still well formed there) the first bound stays at [`FIRST_CASCADE_FLOOR`] but under half the
/// last, and the last at four times the minimum distance at least. The floor on the first
/// bound (or a cap) can then push a share to or past its neighbour, so each in-between
/// bound `i` of `n` is its (capped) share held between `first + i × step` and
/// `last − (n − 1 − i) × step`, a step being [`MIN_CASCADE_STEP`] of the room between the
/// first bound and the last. Both limits rise by a step from one bound to the next and the
/// capped shares rise strictly (with a distance above 0; at 0 they are all 0 and the lower
/// limits decide), so the bounds always rise strictly, the first and the last included.
/// The limits only act when a share comes within a step of them: at 8,000 units, with or
/// without Longer shadows, every layout keeps its shares exactly (Quality with 4096² maps
/// at reach 1, for one, has its second bound 2,400 against a lower limit of 1,825 and its
/// third 4,800 against 2,150) [engineering choice].
pub(crate) fn shadow_cascade_layout(distance: f32, reach: f32, layout: CascadeLayout, map: usize) -> (Vec<f32>, f32) {
    let count = layout.count();
    let last = (distance * reach.max(1.0)).max(4.0 * SHADOW_MINIMUM_DISTANCE);
    let (shares, caps, overlap): (&[f32], &[f32], f32) = match layout {
        CascadeLayout::Performance => (&SHADOW_SHARES_PERFORMANCE[..], &[][..], SHADOW_OVERLAP),
        CascadeLayout::Quality if map >= WIDE_SHADOW_MAP => (&SHADOW_SHARES_QUALITY_WIDE[..], &SHADOW_CAPS_QUALITY_WIDE[..], WIDE_SHADOW_OVERLAP),
        CascadeLayout::Quality => (&SHADOW_SHARES_QUALITY[..], &[][..], SHADOW_OVERLAP),
        CascadeLayout::Spaced(_) => (&[][..], &[][..], SHADOW_OVERLAP),
    };
    if count == 1 {
        return (vec![last], overlap);
    }
    let first_share = shares.first().copied().unwrap_or(1.0 / 12.0);
    let first = (distance * first_share).max(FIRST_CASCADE_FLOOR).min(last / 2.0);
    if shares.is_empty() {
        let bounds = CascadeShadowConfigBuilder {
            num_cascades: count,
            minimum_distance: SHADOW_MINIMUM_DISTANCE,
            first_cascade_far_bound: first,
            maximum_distance: last,
            overlap_proportion: overlap,
        }
        .build()
        .bounds;
        return (bounds, overlap);
    }
    let step = MIN_CASCADE_STEP * (last - first);
    let bounds = std::iter::once(first)
        .chain(shares.iter().enumerate().skip(1).map(|(i, share)| {
            let cap = caps.get(i).map_or(f32::INFINITY, |c| c * last);
            let (low, high) = (first + i as f32 * step, last - (count - 1 - i) as f32 * step);
            (distance * share).min(cap).min(high).max(low)
        }))
        .chain(std::iter::once(last))
        .collect();
    (bounds, overlap)
}

/// Log the sun's cascades whenever their far bounds or the shadow maps' size change (the
/// first frame with cascades, the day's and the moon's, a change of mode, distance or
/// Shadow resolution): `sun shadows: cascades far bounds [..] texels [..] units`, with each
/// cascade's texel size as Bevy built it for the main camera. Runs after Bevy builds the
/// cascades and before the hold can give back a cascade of an earlier frame
/// (shadow_anchor.rs `cascade_edits`); a few floats compared a frame.
pub fn log_sun_cascades(
    suns: Query<(&DirectionalLight, &CascadeShadowConfig, &bevy::light::Cascades), With<Sun>>,
    cams: Query<Entity, With<FlyCam>>,
    map: Option<Res<bevy::light::DirectionalLightShadowMap>>,
    mut said: Local<(Vec<f32>, usize)>,
) {
    let Some(cam) = cams.iter().next() else { return };
    let side = map_side(map.as_deref());
    for (light, config, cascades) in &suns {
        if !light.shadow_maps_enabled || (config.bounds == said.0 && side == said.1) {
            continue;
        }
        // Wait for the cascades Bevy builds from this config.
        let Some(list) = cascades.cascades.get(&cam).filter(|l| l.len() == config.bounds.len()) else { continue };
        let bounds: Vec<String> = config.bounds.iter().map(|b| format!("{b:.0}")).collect();
        let texels: Vec<String> = list.iter().map(|c| format!("{:.3}", c.texel_size)).collect();
        info!("sun shadows: cascades far bounds [{}] texels [{}] units", bounds.join(", "), texels.join(", "));
        said.0.clone_from(&config.bounds);
        said.1 = side;
    }
}

/// Height of the sun's direction above the horizon (the sine of its elevation; below 0
/// the directional light is the moon, from the opposite side) and the share of its
/// strength the light has at that height (it fades out within [`HORIZON_FADE`]; [`update_sky`]).
pub fn sun_height_and_fade(sky: &SkyState) -> (f32, f32) {
    let y = sky.sun_dir().y;
    (y, (y.abs() / HORIZON_FADE.sin()).min(1.0))
}

/// Switch the sun's shadows on or off now (the settings page); they reach
/// [`SkyState::shadow_distance`].
pub fn set_shadows(world: &mut World, on: bool) {
    if let Some(mut work) = world.get_resource_mut::<crate::quality_probe::Work>() {
        work.shadow_updates += 1;
    }
    let (distance, indoors) = {
        let mut sky = world.resource_mut::<SkyState>();
        sky.shadows = on;
        ((sky.shadow_distance, sky.shadow_reach, sky.shadow_layout), interior_sun_unshadowed(&sky))
    };
    let map = map_side(world.get_resource::<bevy::light::DirectionalLightShadowMap>());
    // A shadow distance of 0% (the menu overhaul) casts none, and indoors with the No sun
    // shadows indoors row on the sun (the cell's directional light) casts none either
    // (#5246, graphics.rs `SunShadows::at`): the row's change waits for the way out.
    let on = casts_sun_shadows(on, distance.0) && !indoors;
    let mut suns = world.query_filtered::<(Entity, &mut DirectionalLight), With<Sun>>();
    let lit: Vec<Entity> = suns
        .iter_mut(world)
        .map(|(e, mut light)| {
            light.shadow_maps_enabled = on;
            e
        })
        .collect();
    if on {
        for e in lit {
            world.entity_mut(e).insert(shadow_cascades(distance.0, distance.1, distance.2, map));
        }
    }
}

/// Cloud layers follow the camera and drift with their ONAM speeds; the current set shows
/// the current weather's textures and colours at the fade's alpha, the other set the
/// previous weather's at the remaining alpha.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_clouds(
    sky: Res<SkyState>,
    time: Res<Time>,
    data: Res<GameData>,
    mut textures: ResMut<TextureCache>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<SkyMaterial>>,
    cam: Query<&Transform, (With<FlyCam>, Without<CloudLayer>)>,
    mut clouds: Query<(&mut CloudLayer, &MeshMaterial3d<SkyMaterial>, &mut Transform, &mut Visibility), Without<FlyCam>>,
    mut logged: Local<Option<u32>>,
    photo: Option<Res<nvf_play::photo_mode::PhotoMode>>,
) {
    let _probe = crate::profile::ProbeScope::enter("upd::sky_clouds");
    let Ok(cam_t) = cam.single() else { return };
    // Photo mode holding the view (co-op): the clouds follow the camera and stand still.
    if photo.is_some_and(|p| p.holds_view()) {
        for (_, _, mut t, _) in &mut clouds {
            if t.translation != cam_t.translation {
                t.translation = cam_t.translation;
            }
        }
        return;
    }
    // Elapsed seconds, or the frozen phase of NVF_PLAY_DEBUG_CLOUD_PHASE (cloud_shadows.rs).
    let secs = crate::cloud_shadows::cloud_seconds(&time);
    // Set 0 shows the current weather while no fade runs; during a fade the set whose
    // texture already shows the new weather keeps it.
    for (mut cl, m, mut t, mut vis) in &mut clouds {
        if t.translation != cam_t.translation {
            t.translation = cam_t.translation;
        }
        let (w, alpha) = match (&sky.look.prev, cl.set) {
            _ if sky.interior.is_some() => (None, 0.0),
            (None, 0) => (Some(&sky.weather), 1.0),
            (None, _) => (None, 0.0),
            (Some(_), 0) => (Some(&sky.weather), sky.look.fade),
            (Some(p), _) => (Some(p), 1.0 - sky.look.fade),
        };
        let Some(w) = w else {
            vis.set_if_neq(Visibility::Hidden);
            continue;
        };
        let new_texture = cl.shows != Some(w.form_id);
        let c = sky.cloud_color_for(w, cl.layer);
        let eff_alpha = if let Some(ov) = sky.codemod_override.as_deref() {
            let op = ov.cloud_opacity.unwrap_or(1.0);
            let cov = ov.cloud_coverage.unwrap_or(1.0);
            (alpha * op * cov).clamp(0.0, 1.0)
        } else {
            alpha
        };
        let color = LinearRgba::new(c[0], c[1], c[2], eff_alpha);
        // Each set scrolls at its own weather's ONAM speeds (modulated when
        // `CloudUpgrade.ini` is present), so a fade blends the two weathers' layers each
        // moving at its own rate (fnv_world::sky::Weather::cloud_scroll).
        let offset = sky.cloud_offset(w, cl.layer, secs);
        // The material is written only when it shows differently: a new texture, a colour
        // moved by more than a thousandth, or a scroll of more than 1/2048 of the texture
        // (under a texel; the scroll is a few thousandths of a repeat a second). Written
        // every frame, each cloud layer's material was made again on the GPU every frame,
        // GPU memory made and freed behind the night stalls (#897).
        let Some(was) = materials.get(&m.0) else { continue };
        let old = was.base.base_color.to_linear();
        let moved = (was.base.uv_transform.translation.x - offset).rem_euclid(1.0);
        let unchanged = !new_texture
            && [old.red - color.red, old.green - color.green, old.blue - color.blue, old.alpha - color.alpha].iter().all(|d| d.abs() <= 1e-3)
            && moved.min(1.0 - moved) <= 1.0 / 2048.0;
        let mut textured = was.base.base_color_texture.is_some();
        if !unchanged {
            let Some(mut mat) = materials.get_mut(&m.0) else { continue };
            if new_texture {
                mat.base.base_color_texture = w.cloud_textures[cl.layer].as_deref().and_then(|p| {
                    // A texture the base game's own weather names and no archive has is
                    // no fault to report (#2408): the layer stays without a texture.
                    let absent = official_plugin(w.plugin.as_deref()) && !data.vfs.exists(&nvf_assets::texture::resolved_path(p, |q| data.vfs.exists(q)));
                    if absent {
                        debug!("clouds: layer {} of {}: {p} is in no archive (named by {}): no texture", cl.layer, w.edid.as_deref().unwrap_or("?"), w.plugin.as_deref().unwrap_or("?"));
                        return None;
                    }
                    textures.get(p, true, &data, &mut images, None)
                });
                cl.shows = Some(w.form_id);
            }
            mat.base.base_color = Color::LinearRgba(color);
            mat.base.uv_transform = Affine2::from_translation(Vec2::new(offset, 0.0));
            textured = mat.base.base_color_texture.is_some();
        }
        vis.set_if_neq(if textured && alpha > 0.0 { Visibility::Inherited } else { Visibility::Hidden });
        if cl.set == 0 && cl.layer == 0 && *logged != Some(w.form_id) {
            *logged = Some(w.form_id);
            let rates = [0, 1, 2, 3].map(|i| format!("{:.5}", sky.cloud_scroll(w, i)));
            info!(
                "clouds: {} layer speeds {:?} (ONAM), scrolling {} texture repeats/s",
                w.edid.as_deref().unwrap_or("?"),
                w.cloud_speeds,
                rates.join(", ")
            );
        }
    }
}

/// Stars and moon follow the camera; their visibility, colour and the moon's phase and
/// position follow the hour.
#[allow(clippy::type_complexity)]
pub fn update_night_sky(
    sky: Res<SkyState>,
    cam: Query<&Transform, (With<FlyCam>, Without<Stars>, Without<MoonDisc>)>,
    mut stars: Query<(&mut Transform, &MeshMaterial3d<SkyMaterial>, &mut Visibility), (With<Stars>, Without<FlyCam>, Without<MoonDisc>)>,
    mut moon: Query<(&mut Transform, &MeshMaterial3d<SkyMaterial>, &mut MoonDisc), (Without<FlyCam>, Without<Stars>)>,
    mut materials: ResMut<Assets<SkyMaterial>>,
    mut last: Local<Option<(f32, f32)>>,
    (photo, mut last_cam, celestial_tuning, mut last_night_visual): (
        Option<Res<nvf_play::photo_mode::PhotoMode>>,
        Local<Option<Vec3>>,
        Option<Res<crate::physical_celestial::PhysicalCelestialTuning>>,
        Local<(Option<(f32, f32, u32)>, Option<([f32; 4], usize)>)>,
    ),
) {
    let _probe = crate::profile::ProbeScope::enter("upd::sky_night");
    let Ok(cam_t) = cam.single() else { return };
    let cam_pos = cam_t.translation;
    let moved = cam_pos - last_cam.unwrap_or(cam_pos);
    *last_cam = Some(cam_pos);
    // Photo mode holding the view (co-op): the stars and the moon follow the camera where
    // they stood; the hour's changes show when the view goes live again.
    if photo.is_some_and(|p| p.holds_view()) {
        for (mut t, _, _) in &mut stars {
            if t.translation != cam_pos {
                t.translation = cam_pos;
            }
        }
        if moved != Vec3::ZERO {
            for (mut t, _, _) in &mut moon {
                t.translation += moved;
            }
        }
        return;
    }
    let indoors = sky.interior.is_some();
    // Move the moon disc smoothly every frame with the game clock (`sun_light_dir`),
    // while keeping its texture/alpha material refresh on the sky's half-minute cadence (#6175)
    // plus smooth harvest-moon tint tracking when Physical Moon is active.
    let sun_dir = sky.sun_light_dir();
    let (star_vis, moon_vis) = if indoors { (0.0, 0.0) } else { sky.night_visibility() };
    let cel = celestial_tuning.as_deref().copied().unwrap_or_default();
    let cel_changed = celestial_tuning.as_ref().is_some_and(|t| t.is_changed());
    let time_changed = *last != Some((sky.hour, sky.days_passed));
    *last = Some((sky.hour, sky.days_passed));
    let star_mul = if cel.star_strength.is_finite() { cel.star_strength.clamp(0.0, 5.0) } else { 1.0 };
    let star_key = (sky.hour, sky.days_passed, star_mul.to_bits());
    let stars_visible = star_vis > 0.0 && star_mul > 0.0;
    let refresh_stars = time_changed || cel_changed || (stars_visible && last_night_visual.0 != Some(star_key));
    for (mut t, m, mut vis) in &mut stars {
        if t.translation != cam_pos {
            t.translation = cam_pos;
        }
        vis.set_if_neq(if stars_visible { Visibility::Inherited } else { Visibility::Hidden });
        if refresh_stars {
            let c = sky.color(ColorType::Stars);
            let v = star_vis * STAR_STRENGTH * star_mul;
            let color = Color::LinearRgba(LinearRgba::new(c[0] * v, c[1] * v, c[2] * v, 1.0));
            // Read first: taking the material mutably marks it changed, and by day (the
            // stars at 0) every half game minute wrote the same black again.
            if materials.get(&m.0).is_some_and(|mat| mat.base.base_color != color) {
                if let Some(mut mat) = materials.get_mut(&m.0) {
                    mat.base.base_color = color;
                }
            }
            if stars_visible {
                last_night_visual.0 = Some(star_key);
            } else {
                last_night_visual.0 = None;
            }
        }
    }
    let moon_bright = if cel.moon_brightness.is_finite() { cel.moon_brightness.clamp(0.0, 4.0) } else { 1.0 };
    let clearness_now = if cel.physical_moon { sky.physical_sky_clearness() } else { 1.0 };
    for (mut t, m, mut disc) in &mut moon {
        let moon_dir = -sun_dir;
        if indoors || moon_vis <= 0.0 || moon_dir.y < MOON_HIDDEN_Y {
            if t.scale != Vec3::ZERO {
                t.scale = Vec3::ZERO;
            }
            last_night_visual.1 = None;
            continue;
        }
        let target = Transform::from_translation(cam_pos + moon_dir * SUN_DISTANCE).looking_at(cam_pos, Vec3::Y);
        t.set_if_neq(target);
        let phase = sky.moon_phase();
        let tint = if cel.physical_moon {
            crate::physical_celestial::eval_moon_atmo_tint(moon_dir.y, clearness_now)
        } else {
            Vec3::ONE
        };
        let want_rgba = [tint.x * moon_bright, tint.y * moon_bright, tint.z * moon_bright, moon_vis];
        let moon_visual_moved = last_night_visual.1.is_none_or(|(prev_rgba, prev_phase)| {
            prev_phase != phase || prev_rgba.iter().zip(want_rgba).any(|(a, b)| (a - b).abs() > 1e-3)
        });
        if time_changed || cel_changed || disc.shown != Some(phase) || moon_visual_moved {
            let color = Color::LinearRgba(LinearRgba::new(want_rgba[0], want_rgba[1], want_rgba[2], want_rgba[3]));
            // Read first, as the stars.
            if materials.get(&m.0).is_some_and(|mat| mat.base.base_color_texture != disc.phases[phase] || mat.base.base_color != color) {
                if let Some(mut mat) = materials.get_mut(&m.0) {
                    mat.base.base_color_texture = disc.phases[phase].clone();
                    mat.base.base_color = color;
                }
            }
            disc.shown = Some(phase);
            last_night_visual.1 = Some((want_rgba, phase));
        }
    }
}

/// The dome mesh last coloured and the sky colours it was coloured with.
type DomeShown = (AssetId<Mesh>, [f32; 9]);

/// Whether the dome mesh `mesh` needs colouring for the sky colours `now`: a new dome (a
/// worldspace change spawns one whose vertex colours are still the atmosphere's weights,
/// drawn as a green-to-red sky, #1395) or colours that moved noticeably since `shown`.
fn dome_needs_colour(shown: Option<DomeShown>, mesh: AssetId<Mesh>, now: [f32; 9]) -> bool {
    shown.is_none_or(|(was_mesh, was)| was_mesh != mesh || was.iter().zip(now).any(|(a, b)| (a - b).abs() > 1e-3))
}

/// Colour of an atmosphere vertex whose colour is `w`, linear RGB: horizon × red plus
/// sky-lower × green plus sky-upper × blue, mixed as display (sRGB) values [observed
/// 2026-11-16, base game, FalloutNV.esm's WastelandClear at 09:09 (upper (40, 46, 255),
/// lower (123, 156, 242), horizon (162, 194, 204)), looking away from the sun: with the
/// grade taken out the original's red and green at 46°, 31° and 25° up are (52, 59),
/// (74, 93) and (84, 105); green as sky-lower gives (53, 65), (76, 93) and (81, 101),
/// green as the horizon colour (91, 108) at 31°. world.md §6 "Dome weights"].
pub(crate) fn dome_color(w: [f32; 3], lower: [f32; 3], horizon: [f32; 3], upper: [f32; 3]) -> [f32; 3] {
    use crate::lodgen::{linear_to_srgb as d, srgb_to_linear as l};
    std::array::from_fn(|i| l(w[0] * d(horizon[i]) + w[1] * d(lower[i]) + w[2] * d(upper[i])))
}

fn to_color(c: [f32; 3]) -> Color {
    Color::LinearRgba(LinearRgba::rgb(c[0], c[1], c[2]))
}

/// The explorer's `[` and `]`: the hour back or on (a quarter with left Shift). Not run
/// with `--play`: there they are the radio's stations, and the hour moved here became the
/// game's hour, schedules and timers shifted with it [#1988].
pub fn sky_keys(input: nvf_play::pad::ActionButtons<KeyCode>, mut sky: ResMut<SkyState>) {
    let input = input.snapshot();
    let step = if input.pressed(KeyCode::ShiftLeft) { 0.25 } else { 1.0 };
    if input.just_pressed(KeyCode::BracketRight) {
        let h = sky.hour + step;
        sky.set_hour(h, true);
    }
    if input.just_pressed(KeyCode::BracketLeft) {
        let h = sky.hour - step;
        sky.set_hour(h, true);
    }
}

/// The camera's far plane outdoors (and indoors without a clip distance), game units.
pub const OUTDOOR_FAR: f32 = 400_000.0;

/// Indoors the camera sees no farther than the cell's Fog Clip Distance (CELL XCLL, or
/// its lighting template's) [documented: GECK wiki SetClipDist, "overriding far clip
/// distance in interior cells"; GetInteriorLightingTraitNumeric "Fog clip distance";
/// docs/spec-notes/world.md §6 "Interior clip distance"]; 0 is no clip [hypothesis: 43
/// interiors store 0]. Outdoors, [`OUTDOOR_FAR`].
pub fn interior_clip(sky: Res<SkyState>, mut cam: Query<&mut Projection, With<FlyCam>>, mut last: Local<Option<f32>>) {
    let far = sky.interior.as_ref().map(|l| l.fog_clip_dist).filter(|&c| c > 0.0).unwrap_or(OUTDOOR_FAR);
    if *last == Some(far) {
        return;
    }
    for mut p in &mut cam {
        if let Projection::Perspective(pp) = &mut *p {
            pp.far = far;
            *last = Some(far);
            info!("sky: the camera's far plane at {far:.0} units{}", if sky.interior.is_some() && far < OUTDOOR_FAR { " (the cell's fog clip distance)" } else { "" });
        }
    }
}

/// Interior fog's far distance with the No Interior Fog tweak: farther than any room
/// [design: docs/design/tweaks.md].
const NO_FOG_FAR: f32 = 1_000_000.0;

/// Log where the outdoor light and grade come from (the climate, the weather, its adapters
/// and the worldspace's image space, each with the plugins that carry it) whenever one of
/// them changes outdoors: `sky: sources: ...` (`fnv_world::imagespace::grade_sources`). A
/// player's report (#6054) showed a mod's climate and a weather whose fog and grade were
/// not the record's, without the plugin that changed them.
pub fn tell_grade_sources(world: Option<Res<WorldData>>, sky: Option<Res<SkyState>>, mut told: Local<Option<(u32, u32, Option<u32>)>>) {
    let (Some(world), Some(sky)) = (world, sky) else { return };
    if sky.interior.is_some() {
        return;
    }
    let now = (sky.climate.form_id, sky.weather.form_id, sky.world_image_space_id);
    if *told == Some(now) {
        return;
    }
    *told = Some(now);
    let climate = Some(now.0).filter(|&c| c != 0);
    info!("sky: sources: {}", fnv_world::imagespace::grade_sources(world.lo, world.schema, climate, now.1, now.2));
}

/// The sky's colours now, for GetCurrentSkyColor (`fnv_extender::nvse_jg9`); populated in
/// interiors as well as exteriors [observed: `w6_t1_09_jg_sky_color_interior`,
/// `docs/spec-notes/ext-jg9.md` §6].
pub fn tell_sky_colors(sky: Res<SkyState>, mut script: Option<ResMut<nvf_play::script::ScriptState>>) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    rt.game.other.jg9.sky_colors = Some(sky.all_color_bytes());
}

/// Whether an interior cell's fog range is active.
///
/// Cells whose effective fog range has `fog_far <= fog_near.max(0.0)` (most commonly
/// `0..0` with black fog colour in interiors without a lighting template) have no active
/// distance fog, matching how exterior weathers treat unset fog ranges
/// (`fnv_world::sky::Weather::fog_at`).
pub(crate) fn interior_fog_active(l: fnv_world::lighting::CellLighting) -> bool {
    l.fog_near.is_finite() && l.fog_far.is_finite() && l.fog_far > l.fog_near.max(0.0)
}

/// Adjust linear sky dome colour by a visual preset's sky brightness and saturation
/// multipliers (`tone_presets.rs`). Neutral `(1.0, 1.0)` returns `rgb` bit-identically.
pub(crate) fn apply_sky_color_preset(rgb: [f32; 3], sky_scale: f32, saturation: f32) -> [f32; 3] {
    if sky_scale == 1.0 && saturation == 1.0 {
        return rgb;
    }
    let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    [
        ((luma + (rgb[0] - luma) * saturation).max(0.0)) * sky_scale,
        ((luma + (rgb[1] - luma) * saturation).max(0.0)) * sky_scale,
        ((luma + (rgb[2] - luma) * saturation).max(0.0)) * sky_scale,
    ]
}

/// Compose the current cell/weather fog for the main camera. Underwater fog uses
/// the same composition on exit, without waiting for the next weather refresh.
#[cfg(test)]
pub(crate) fn apply_cell_fog(sky: &SkyState, fog: &mut DistanceFog, emissive_mod: f32, no_interior_fog: bool) {
    apply_cell_fog_scaled(sky, fog, emissive_mod, no_interior_fog, 1.0, 1.0, 1.0);
}

/// [`apply_cell_fog`] with a visual preset's `fog_density` multiplier (`<= 1e-4` clears fog,
/// keeping the weather's near and far; `1.0` is bit-identical; otherwise near and far times
/// `1 / fog_density`, so `> 1.0` brings fog closer and denser) and physical horizon sky
/// scaling. The desert haze's reach does not follow the scaled far: haze.rs
/// `reach_far_alpha` hands the shader the weather's own far while `fog_density` is not 1.
/// Indoors a far scaled past the cell's fog clip distance (`interior_clip`) leaves the
/// clipped geometry's edge in view, as the No Interior Fog tweak does (not capped).
pub(crate) fn apply_cell_fog_scaled(
    sky: &SkyState,
    fog: &mut DistanceFog,
    emissive_mod: f32,
    no_interior_fog: bool,
    fog_density: f32,
    sky_scale: f32,
    sky_saturation: f32,
) {
    let cleared = !fog_density.is_finite() || fog_density <= 1e-4;
    let scale = if cleared || fog_density == 1.0 { 1.0 } else { 1.0 / fog_density };
    if let Some(l) = sky.interior {
        let color = to_color(l.fog_color.map(fnv_world::sky::srgb_to_linear));
        if interior_fog_active(l) && !cleared {
            fog.color = color;
            let near = if scale == 1.0 { l.fog_near.max(0.0) } else { l.fog_near.max(0.0) * scale };
            let far = if no_interior_fog {
                NO_FOG_FAR
            } else if scale == 1.0 {
                l.fog_far
            } else {
                (l.fog_far * scale).max(near + 1.0)
            };
            fog.falloff = crate::fog::falloff(near, far, crate::fog::interior_power(l.fog_power), false, 1.0);
        } else {
            // Unset interior fog range (e.g. 0..0) or preset cleared fog: disable fog via
            // alpha 0, matching exterior weathers (`Weather::fog_at`).
            fog.color = color.with_alpha(0.0);
            fog.falloff = crate::fog::falloff(0.0, NO_FOG_FAR, crate::fog::interior_power(l.fog_power), false, 1.0);
        }
    } else {
        let range = sky.fog_override.map(|(n, f)| (n, f, 1.0)).or_else(|| sky.fog());
        let (near, far, strength) = range.unwrap_or((0.0, 0.0, 0.0));
        // Under Physical lighting the game's fog fades far land linearly in HDR into the
        // physical dome's horizon colour, the sky behind it (graphics-enhanced.md §3.25).
        // Under display lighting with Tony McMapface (`NVF_TONEMAP=tony`), pre-invert fog
        // colour with `tony_inverse_rgb` so fully fogged terrain matches `sky.wesl`.
        // Apply the active preset's sky brightness and saturation to both physical and
        // non-physical fog so the horizon stays aligned with the scaled sky dome (exact no-op on
        // Default).
        let physical = nvf_assets::authored::physical_pbr();
        let fog_rgb = if physical {
            apply_sky_color_preset(sky.physical_horizon_color(), sky_scale, sky_saturation)
        } else {
            let scaled = apply_sky_color_preset(sky.color(ColorType::Fog), sky_scale, sky_saturation);
            if !crate::lights::display_clip() {
                nvf_assets::tone_input::tony_inverse_rgb(scaled)
            } else {
                scaled
            }
        };
        fog.color = to_color(fog_rgb).with_alpha(if cleared { 0.0 } else { strength });
        // Keep the weather's unscaled near/far when `cleared` (the fog's alpha 0 turns it off);
        // the desert haze takes its reach from the weather's far itself (haze.rs
        // `reach_far_alpha`), whatever `fog_density` does to `be.y` here.
        let near = if scale == 1.0 { near.max(0.0) } else { near.max(0.0) * scale };
        let far = if scale == 1.0 { far } else { (far * scale).max(near + 1.0) };
        fog.falloff = if physical {
            crate::fog::falloff_hdr(near, far, sky.fog_power(), sky.emissive_scale() * emissive_mod)
        } else {
            crate::fog::falloff(near, far, sky.fog_power(), true, sky.emissive_scale() * emissive_mod)
        };
    }
}

/// Before the sky follows the game's clock (main.rs): a weather fade moves between the sky's
/// half-minute steps only while the volumetric clouds are on and drawn. `CloudVolumeShown` is last
/// frame's, so the row itself is asked too: switched off, not one more reading moves the fade.
/// Whether a fade starting now is lengthened ([`SkyState::stretch_ready`], #5492): the row on and
/// the archetype march able to draw (`cloud_archetypes::CloudArchetypeReady`, last frame's:
/// Physical lighting with its bake and the aerial LUT, outdoors), whatever the cover; the decision
/// named the archetype clouds, and the refined march (Physical lighting off, which no longer
/// needs a material pack to be on) keeps the original's lengths [design, 2026-12-13: played under the
/// refined march the stretched fade collapsed the frame rate; its cost peaks with a broken sky in
/// the fade's middle, which the stretch held four times longer, and at a frame rate that low the
/// light volume's sweeps, counted in frames, outlasted the sun's 3 degrees and its sets were
/// dropped to the legacy light, costlier still]. The fade takes it when it starts
/// ([`SkyState::fade_to`]) and keeps it: the march drawn and the cloud amount it is chosen by do
/// not turn it, since the stretch's curve moves that amount (a fade from or to a weather of
/// almost no cover had the marches and the rate take turns). The row switched off ends a stretch,
/// and while it is off a drawn fade under way that is behind the game's (the row switched off in a
/// stretched fade, also again after the row was on for a moment) eases to it over
/// [`LOOK_CATCH_UP_SECS`] of `Time` ([`SkyState::catch_up_look`]; at once without a clock); a
/// settled one is left as it is, and the row back on within that second ends the ease where it
/// stands; one ahead (the smooth cadence's lead between two steps) waits for the next step [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079]. With the row off from the start the two fades are the same to the bit. After the
/// row is switched off in a fade the drawn one differs from the game's until both end in two
/// cases: a drawn fade ended by ForceWeather (to the weather fading in) while the game's still
/// runs, which is left settled; and fades from different outgoing weathers (a third weather taken
/// in a stretched fade), which are not eased. A SetWeather within the ease instead makes the drawn
/// fade take the game's at once (a jump), the same from there on.
/// The game's fade, the one scripts read, has no stretch and no cadence of its own here: it takes
/// the clock's half-minute steps. Run wherever the sky runs (main.rs: before a script's weather and the game's clock are
/// read under `--play`, so a fade started in the frame the row turns takes this frame's row,
/// before `update_sky` otherwise), so the time-lapse of `--explore` stretches as play does.
pub fn fade_cadence(
    mut sky: ResMut<SkyState>,
    graphics: Option<Res<crate::graphics::Graphics>>,
    shown: Option<Res<crate::volumetric_clouds::CloudVolumeShown>>,
    ready: Option<Res<crate::cloud_archetypes::CloudArchetypeReady>>,
    time: Option<Res<Time>>,
) {
    let row = graphics.is_some_and(|g| g.volumetric_clouds);
    let smooth = row && shown.is_some_and(|v| v.0);
    if sky.smooth_fade != smooth {
        sky.smooth_fade = smooth;
    }
    let stretch_ready = row && ready.is_some_and(|r| r.0);
    if sky.stretch_ready != stretch_ready {
        sky.stretch_ready = stretch_ready;
    }
    // The row off, the drawn fade under way and behind the game's (the row switched off in a
    // stretched fade, also again after it was on for a moment): the drawn fade eases to the game's
    // over a second ([`SkyState::catch_up_look`]). Only behind: a drawn fade ahead is the smooth
    // cadence's lead between two half-minute steps, which the next step settles by giving it only
    // the time it has not had (`Look::fade_given`); easing it would move the sky backwards. Only
    // where that has no jump: both fading from the
    // same weather, or the game's over; fades from different weathers are left to end by themselves
    // [design, #5492: the pull request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079]. Without a clock (a test's world) it is caught up at once.
    if !row && sky.look.stretched {
        sky.look.stretched = false;
    }
    if !row && sky.look.catch_up.is_none() {
        let apart = match (&sky.look.prev, &sky.prev) {
            (Some(l), Some(g)) => l.form_id == g.form_id && sky.look.fade < sky.fade,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if apart {
            sky.look.catch_up = Some(LOOK_CATCH_UP_SECS);
        }
    }
    if row && sky.look.catch_up.is_some() {
        sky.look.catch_up = None;
    }
    if sky.look.catch_up.is_some() {
        let dt = time.map_or(LOOK_CATCH_UP_SECS, |t| t.delta_secs());
        sky.catch_up_look(dt);
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_sky(
    mut sky: ResMut<SkyState>,
    time: Res<Time>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut clear: ResMut<ClearColor>,
    mut ambient: ResMut<GlobalAmbientLight>,
    cam: Query<(&Transform, &mut DistanceFog), (With<FlyCam>, Without<SkyDome>, Without<Sun>, Without<CloudLayer>)>,
    mut dome: Query<(&Mesh3d, &SkyDome, &mut Transform), (Without<FlyCam>, Without<Sun>, Without<CloudLayer>)>,
    mut sun: Query<(&mut DirectionalLight, &mut Transform), (With<Sun>, Without<FlyCam>, Without<SkyDome>, Without<CloudLayer>)>,
    mut materials: ResMut<Assets<SkyMaterial>>,
    mut flashed: Local<bool>,
    mut dome_shown: Local<Option<DomeShown>>,
    mut last_interior_fog: Local<Option<(f32, f32, f32)>>,
    screen: Option<Res<crate::imagespace::ScreenModifiers>>,
    (tweaks, fog_tuning, sky_tuning, light_shadow_tuning, celestial_tuning): (
        Option<Res<nvf_play::tweaks::TweakSettings>>,
        Option<Res<crate::fog::FogTuning>>,
        Option<Res<SkyTuning>>,
        Option<Res<crate::light_shadows::LightShadowTuning>>,
        Option<Res<crate::physical_celestial::PhysicalCelestialTuning>>,
    ),
    volume: (
        Option<Res<crate::volumetric_clouds::CloudVolumeShown>>,
        Option<Res<crate::cloud_shadows::CloudCoverPublished>>,
        Option<Res<crate::tone_presets::TonePresets>>,
        Option<Res<nvf_play::creator::CreatorMenu>>,
        Option<Res<nvf_play::photo_mode::PhotoMode>>,
    ),
    mut last_fair_sun: Local<([f32; 2], Option<[f32; 6]>, (Vec4, Vec4))>,
) {
    let _probe = crate::profile::ProbeScope::enter("upd::sky");
    let _timed = crate::codemod_probe::Timed::new(crate::codemod_probe::K::SkyNs);
    crate::codemod_probe::add(crate::codemod_probe::K::SkyPasses, 1);
    let cel = celestial_tuning.as_deref().copied().unwrap_or_default();
    let want_arc = cel.active_arc();
    let want_twilight = cel.physical_sun && cel.physical_twilight;
    let arc_changed = sky.celestial_arc != want_arc || sky.celestial_twilight != want_twilight;
    if arc_changed {
        sky.celestial_arc = want_arc;
        sky.celestial_twilight = want_twilight;
    }
    let tuning_changed = fog_tuning.as_ref().is_some_and(|t| t.is_changed())
        || sky_tuning.as_ref().is_some_and(|t| t.is_changed())
        || celestial_tuning.as_ref().is_some_and(|t| t.is_changed())
        || arc_changed;
    let mut cam = cam;
    // What the image space modifiers on the screen do to the Sunlight Dimmer and the
    // Emissive Mult (image-modifiers.md §11), on top of the image space's.
    let ratio = |i: usize| screen.as_deref().map_or(1.0, |s| s.hdr_ratio(i));
    let (sun_mod, emissive_mod) = (ratio(fnv_world::imagespace::HDR_SUNLIGHT_DIMMER), ratio(fnv_world::imagespace::HDR_EMISSIVE_MULT));
    let Ok((cam_t, mut fog)) = cam.single_mut() else { return };
    let cam_pos = cam_t.translation;
    let to_bevy = game_to_bevy();
    let unit = light_unit();
    if sky.time_scale > 0.0 && sky.clock_running && sky.interior.is_none() && !sky.is_previewing_hour() {
        sky.time_lapse_step(time.delta_secs());
    }
    // Photo mode holding the view (co-op): the hour and the weather go on, the sky drawn
    // stays as it was (it follows the camera), and what changed shows when the view goes
    // live again (`changed` is left set).
    if volume.4.as_deref().is_some_and(|p| p.holds_view()) {
        if let Ok((_, _, mut t)) = dome.single_mut() {
            if t.scale != Vec3::ZERO {
                t.translation = cam_pos;
            }
        }
        return;
    }
    let in_studio = volume.3.as_deref().is_some_and(nvf_play::creator::CreatorMenu::in_studio);
    let preset_vals = volume.2.as_deref().map_or_else(crate::tone_presets::SceneVisualValues::default, |t| t.effective_values(in_studio));
    let preset_light = preset_vals.lighting.resolve(sky.interior.is_some(), sky.sun_elevation());
    let preset_atmo = preset_vals.atmosphere.resolve(sky.interior.is_some(), sky.sun_elevation());
    let active_curve = crate::lights::active_tone_curve(volume.2.as_deref(), in_studio);
    // What the refresh below applies from the preset: sun (scales the exterior sun disc/glare
    // and the interior directional light), sky, ambient, fog_density, sky_saturation, and the
    // active tonemapping curve code (which selects the sky's inverse curve in `tone_input.wesl`).
    let preset_key = [preset_light.sun, preset_light.sky, preset_light.ambient, preset_atmo.fog_density, preset_atmo.sky_saturation, active_curve.code()];
    let preset_changed = last_fair_sun.1.is_none_or(|prev| {
        prev.iter().zip(preset_key.iter()).any(|(a, b)| (a - b).abs() > 1e-4 || (*a == 1.0) != (*b == 1.0))
    });
    if preset_changed {
        last_fair_sun.1 = Some(preset_key);
    }
    let changed = std::mem::take(&mut sky.changed) || tuning_changed || preset_changed;
    if changed {
        crate::codemod_probe::add(crate::codemod_probe::K::SkyChanged, 1);
    }
    if let Some(l) = sky.interior {
        sky.celestial_ambient_mul = None;
        sky.celestial_moon_mul = None;
        if !changed {
            return;
        }
        let c = |v: [u8; 3]| to_color(v.map(fnv_world::sky::srgb_to_linear));
        if let Ok((_, _, mut t)) = dome.single_mut() {
            t.scale = Vec3::ZERO;
        }
        clear.0 = c(l.fog_color);
        let shown = |v: [u8; 3]| v.map(|b| b as f32 / 255.0);
        ambient.color = crate::lights::display_ambient(shown(l.ambient));
        ambient.brightness = if preset_light.ambient == 1.0 { unit * INTERIOR_AMBIENT_SHARE } else { unit * INTERIOR_AMBIENT_SHARE * preset_light.ambient };
        (sky.display_lights.ambient_color, sky.display_lights.ambient_brightness) = (ambient.color, ambient.brightness);
        if let Ok((mut light, mut t)) = sun.single_mut() {
            let from = game_to_bevy().rotation * interior_light_from(l.directional_rotation_xy, l.directional_rotation_z);
            *t = Transform::IDENTITY.looking_to(-from, Vec3::Y);
            let physical = nvf_assets::authored::physical_pbr();
            let display_color = crate::lights::display_color(shown(l.directional));
            light.color = if physical { to_color(l.directional.map(fnv_world::sky::srgb_to_linear)) } else { display_color };
            let gain = if physical { physical_directional_gain(true, false) } else { 1.0 };
            let base_display = PI * unit * l.directional_fade.clamp(0.0, 1.0) * INTERIOR_DIRECTIONAL_SHARE;
            let display = if preset_light.sun == 1.0 { base_display } else { base_display * preset_light.sun };
            light.illuminance = display * gain;
            if light.soft_shadow_size.is_some() {
                light.soft_shadow_size = None;
            }
            (sky.display_lights.sun_color, sky.display_lights.sun_illuminance) = (display_color, display);
        }
        apply_cell_fog_scaled(&sky, &mut fog, emissive_mod, tweaks.as_ref().is_some_and(|t| t.no_interior_fog), preset_atmo.fog_density, 1.0, 1.0);
        let fog_key = (l.fog_near, l.fog_far, l.fog_power);
        if *last_interior_fog != Some(fog_key) {
            *last_interior_fog = Some(fog_key);
            if interior_fog_active(l) {
                info!("interior lighting: fog {:.0}..{:.0} power {:.2}", l.fog_near, l.fog_far, l.fog_power);
            } else {
                info!("interior lighting: fog none (stored {:.0}..{:.0} power {:.2})", l.fog_near, l.fog_far, l.fog_power);
            }
        }
        return;
    }
    *last_interior_fog = None;

    // Follow the camera every frame; clouds drift with their ONAM speeds. The dome is
    // shrunk to nothing in interiors: give it its size back (the sun disc and glare are
    // drawn on it, so after the first interior, e.g. a new game's Doc Mitchell's house,
    // neither showed again).
    if let Ok((_, _, mut t)) = dome.single_mut() {
        let want_scale = sky_transform(cam_pos).scale;
        if t.translation != cam_pos {
            t.translation = cam_pos;
        }
        if t.scale != want_scale {
            if t.scale == Vec3::ZERO {
                info!("sky: outdoors again, the sky dome (with the sun disc and glare) shown");
            }
            t.scale = want_scale;
        }
    }
    // The sun light turns with the game clock every frame, not with the sky's half-minute
    // steps (`SkyState::sun_light_hour`); its colour still changes with the sky below.
    let physical = nvf_assets::authored::physical_pbr();
    let light_dir = sky.sun_light_dir();
    let clearness_now = sky.physical_sky_clearness();
    let sun_eval = crate::physical_celestial::eval_physical_sun(&cel, light_dir.y, clearness_now, physical);
    let moon_eval = crate::physical_celestial::eval_physical_moon(
        &cel,
        light_dir.y,
        sky.night_visibility().1,
        sky.days_passed + sky.sun_light_hour() / 24.0,
        sky.climate.moon_phase_length(),
        sky.climate.has_moon(),
        clearness_now,
    );
    let moon_mult = if cel.physical_moon && sky.climate.has_moon() {
        moon_eval.illuminance_mul
    } else {
        sky.moon_brightness_multiplier()
    };
    let cel_amb_mul = sun_eval.ambient_mul * moon_eval.ambient_mul;
    sky.celestial_ambient_mul = if (cel_amb_mul - 1.0).abs() > 1e-4 { Some(cel_amb_mul) } else { None };
    sky.celestial_moon_mul = if cel.physical_moon && sky.climate.has_moon() { Some(moon_eval.illuminance_mul) } else { None };
    let flash = Vec3::from_array(sky.flash);
    let sunlight = sky.color(ColorType::Sunlight);
    if let Ok((mut light, mut t)) = sun.single_mut() {
        let dir_mult = sky
            .codemod_override
            .as_deref()
            .and_then(|o| o.directional_intensity)
            .unwrap_or(1.0);
        let base_full = PI * unit * sky.sun_scale() * sun_mod * dir_mult;
        let full = if preset_light.sun == 1.0 { base_full } else { base_full * preset_light.sun };
        let sun_contrast_mul = if physical && light_dir.y >= 0.0 {
            sky_tuning.as_deref().map_or(1.0, |t| t.sun_sky_contrast.clamp(0.4, 2.5)).sqrt()
        } else {
            1.0
        };
        let display_full = if light_dir.y >= 0.0 && cel.physical_sun {
            full * sun_eval.illuminance_mul
        } else {
            full
        };
        let full_effective = display_full * sun_contrast_mul;
        let pcss_on = light_shadow_tuning.as_deref().is_none_or(|t| t.pcss_sun_shadows);
        let pcss_softness = light_shadow_tuning.as_deref().map_or(1.0, |t| t.pcss_softness.clamp(0.1, 3.0));
        let axis = sky.celestial_arc.map_or_else(
            || to_bevy.rotation * Vec3::Y,
            |arc| to_bevy.rotation * Vec3::from_array(arc.rotation_axis_game(sky.days_passed)),
        );
        let min_shadow_y = if light_dir.y >= 0.0 && cel.physical_sun && cel.physical_twilight {
            Some(crate::physical_celestial::MIN_SUN_SHADOW_SIN_EL)
        } else if light_dir.y < 0.0 && cel.physical_moon {
            Some(crate::physical_celestial::MIN_MOON_SHADOW_SIN_EL)
        } else {
            None
        };
        aim_sun_with_clamp(&mut light, &mut t, light_dir, axis, full_effective, moon_mult, pcss_on, pcss_softness, min_shadow_y);
        // The display lighting's illuminance, whatever the mode (DisplayLights), kept unscaled
        // by physical sun/sky contrast so medium_air_light's display-calibrated share stays exact.
        sky.display_lights.sun_illuminance = sun_illuminance(light_dir.y, display_full, moon_mult, false);
        // Keep directional light colour synced with continuous `light_dir` every frame so sun↔moon
        // horizon flips and harvest-moon elevation shifts never lag behind the 30s sky step.
        let is_day = light_dir.y >= 0.0;
        let tinted_display_src = if is_day && cel.physical_sun && !physical {
            crate::physical_celestial::apply_tint(sunlight, sun_eval.display_tint)
        } else if !is_day && cel.physical_moon {
            crate::physical_celestial::apply_tint(sunlight, moon_eval.disc_tint)
        } else {
            sunlight
        };
        let display_color = crate::lights::display_color(tinted_display_src.map(crate::lights::linear_to_display));
        let want_color = if physical {
            if is_day {
                to_color(sky.physical_sun_color())
            } else if cel.physical_moon {
                // Use raw night Sunlight directly (never daytime `physical_sun_color`) so a
                // horizon-crossing frame never double-reddens moonlight.
                to_color(crate::physical_celestial::apply_tint(sunlight, moon_eval.disc_tint))
            } else {
                to_color(sunlight)
            }
        } else {
            display_color
        };
        if light.color != want_color {
            light.color = want_color;
        }
        sky.display_lights.sun_color = display_color;
    }
    // Keep outdoor ambient synced with continuous sun/moon ambient balance every frame.
    {
        let amb = sky.color(ColorType::Ambient);
        let amb_mult = sky
            .codemod_override
            .as_deref()
            .and_then(|o| o.ambient_intensity)
            .unwrap_or(1.0);
        let want_amb_color = crate::lights::display_ambient([amb[0] + flash.x, amb[1] + flash.y, amb[2] + flash.z].map(crate::lights::linear_to_display));
        let base_amb = if preset_light.ambient == 1.0 { unit * AMBIENT_SHARE * amb_mult } else { unit * AMBIENT_SHARE * preset_light.ambient * amb_mult };
        let want_amb_bright = if (cel_amb_mul - 1.0).abs() > 1e-4 { base_amb * cel_amb_mul } else { base_amb };
        if ambient.color != want_amb_color {
            ambient.color = want_amb_color;
        }
        if (ambient.brightness - want_amb_bright).abs() > 1e-4 {
            ambient.brightness = want_amb_bright;
        }
        (sky.display_lights.ambient_color, sky.display_lights.ambient_brightness) = (ambient.color, ambient.brightness);
    }
    let want_moon_disc = if moon_eval.star_occlusion_cos > 0.0 {
        Vec4::new(SUN_DISTANCE, 0.0, 0.0, moon_eval.star_occlusion_cos)
    } else {
        Vec4::ZERO
    };
    let want_moon_atmo = moon_eval.sky_atmo;
    let cel_moon_changed = (last_fair_sun.2 .0.w == 0.0) != (want_moon_disc.w == 0.0)
        || !last_fair_sun.2 .0.abs_diff_eq(want_moon_disc, 1e-3)
        || (last_fair_sun.2 .1.w == 0.0) != (want_moon_atmo.w == 0.0)
        || !last_fair_sun.2 .1.abs_diff_eq(want_moon_atmo, 1e-3);
    // Use the same authored cover and weather bias as the fair cumulus, before the
    // renderer splits low and high layers. A volume handover can occur at a frozen hour.
    // The disc's weight is the same without the sun's elevation: it stays to the horizon.
    let [fair_sun, fair_disc] = if volume.0.as_ref().is_some_and(|v| v.0) {
        volume.1.as_ref().and_then(|p| p.0.as_ref())
            .and_then(|c| crate::volumetric_clouds::blend_covers(c.contributors(&sky), &c.weathers))
            .map_or([0.0; 2], |c| {
                let bias = crate::volumetric_clouds::sky_bias(sky.weather.classification, sky.look.prev.as_ref().map(|w| w.classification), sky.look.fade);
                [sky.sun_elevation(), 90.0].map(|e| crate::volumetric_clouds::fair_daylight_weight(c.amount, bias, e))
            })
    } else {
        [0.0; 2]
    };
    // A weight that reached 0 is written whatever it was: without the fair volume sky the sun is
    // exactly the plain sky's.
    let ended = [(fair_sun, last_fair_sun.0[0]), (fair_disc, last_fair_sun.0[1])].iter().any(|&(now, was)| now == 0.0 && was != 0.0);
    if !changed && !ended && !cel_moon_changed && (fair_sun - last_fair_sun.0[0]).abs() < 1e-4 && (fair_disc - last_fair_sun.0[1]).abs() < 1e-4 {
        return;
    }
    last_fair_sun.0 = [fair_sun, fair_disc];
    last_fair_sun.2 = (want_moon_disc, want_moon_atmo);

    // Daylight on every sky part that takes it (see SkyLight).
    let mut light = sky.light(fair_sun, fair_disc);
    let sky_gain = sky_tuning.as_deref().map_or(1.0, |t| t.brightness.clamp(0.2, 2.5));
    light.disc.w = sky_gain;
    light.glow.w = active_curve.code();
    light.glow += flash.extend(0.0);
    // Align the sky dome's sun disc and sun glare with `[lighting] sun` (bit-identical at 1.0)
    // [design, #7524].
    if preset_light.sun != 1.0 {
        light.sun = (light.sun.truncate() * preset_light.sun).extend(light.sun.w);
        light.glare = (light.glare.truncate() * preset_light.sun).extend(light.glare.w);
    }
    // Physical lighting night lunar scatter strength (0 by day, on new/absent moon, outside
    // Physical lighting, or when superseded by Physical Moon's `moon_atmo` aureole).
    let phys_moon = if !cel.physical_moon && nvf_assets::authored::physical_pbr() && !crate::lights::display_clip() && sky.climate.has_moon() {
        let moon_y = (-sky.sun_dir().y).max(0.0);
        let moon_vis = sky.night_visibility().1;
        let lit = crate::night_sky::lit_share(sky.moon_phase());
        let elev = smoothstep(0.0, 0.22, moon_y);
        (moon_vis * (0.15 + 0.85 * lit) * elev * sky.moon_brightness_multiplier()).clamp(0.0, 2.0)
    } else {
        0.0
    };
    light.twilight.w = phys_moon;
    light.preset = Vec4::new(preset_light.sky, preset_atmo.sky_saturation, 0.0, 0.0);
    light.moon_disc = want_moon_disc;
    light.moon_atmo = want_moon_atmo;
    // Written only when the light moved noticeably: each write remakes the material's
    // uniform buffer on the GPU, and writing every frame (the sun creeps a little each
    // frame) made and freed GPU memory every frame, part of the night stalls (#897). A
    // thousandth is far below what shows; a lightning flash passes it at once.
    let ids: Vec<_> = materials.ids().collect();
    for id in ids {
        let Some(m) = materials.get(id) else { continue };
        let old = m.extension.light;
        // The night sky detail's fields are night_sky.rs's own: kept as they are.
        let new = SkyLight { params: light.params.with_y(old.params.y).with_z(old.params.z).with_w(old.params.w), moon: old.moon, night: old.night, ..light };
        let exact = ended || preset_changed || tuning_changed;
        let same = |a: Vec4, b: Vec4| if exact { a == b } else { a.abs_diff_eq(b, 1e-3) };
        let same_preset = |a: Vec4, b: Vec4| {
            if exact || (a.x == 1.0) != (b.x == 1.0) || (a.y == 1.0) != (b.y == 1.0) {
                a == b
            } else {
                a.abs_diff_eq(b, 1e-3)
            }
        };
        if same(old.params, new.params)
            && same(old.glow, new.glow)
            && same(old.sun_dir, new.sun_dir)
            && same(old.sun, new.sun)
            && same(old.glare, new.glare)
            && same(old.disc, new.disc)
            && same(old.twilight, new.twilight)
            && (old.twilight.w == 0.0) == (new.twilight.w == 0.0)
            && same(old.twilight_upper, new.twilight_upper)
            && same_preset(old.preset, new.preset)
            && same(old.moon_disc, new.moon_disc)
            && (old.moon_disc.w == 0.0) == (new.moon_disc.w == 0.0)
            && same(old.moon_atmo, new.moon_atmo)
            && (old.moon_atmo.w == 0.0) == (new.moon_atmo.w == 0.0)
        {
            continue;
        }
        if let Some(mut m) = materials.get_mut(id) {
            m.extension.light = new;
        }
    }
    let raw_upper = sky.color(ColorType::SkyUpper);
    let raw_lower = sky.color(ColorType::SkyLower);
    let raw_horizon = sky.color(ColorType::Horizon);
    let upper = apply_sky_color_preset(raw_upper, preset_light.sky, preset_atmo.sky_saturation);
    let lower = apply_sky_color_preset(raw_lower, preset_light.sky, preset_atmo.sky_saturation);
    let horizon = apply_sky_color_preset(raw_horizon, preset_light.sky, preset_atmo.sky_saturation);
    // The dome is coloured again only when its colours moved noticeably (as the sky
    // materials above): a changed mesh is sent to the GPU again, every frame before (#897).
    // Apply preset scaling *after* `dome_color` so `linear_to_srgb`'s [0..1] clamp never
    // clips saturated sky channels when sky > 1 or sky_saturation > 1.
    let shown = [upper[0], upper[1], upper[2], lower[0], lower[1], lower[2], horizon[0], horizon[1], horizon[2]];
    if let Some((m, weights, _)) = dome.single().ok().filter(|(m, _, _)| dome_needs_colour(*dome_shown, m.0.id(), shown)) {
        if dome_shown.is_none_or(|(was, _)| was != m.0.id()) {
            info!("sky: a new dome coloured from {}'s sky colours", sky.weather.edid.as_deref().unwrap_or("the weather"));
        }
        *dome_shown = Some((m.0.id(), shown));
        if let Some(mut mesh) = meshes.get_mut(&m.0) {
            let cols: Vec<[f32; 4]> = weights
                .0
                .iter()
                .map(|wt| {
                    let c = apply_sky_color_preset(dome_color(*wt, raw_lower, raw_horizon, raw_upper), preset_light.sky, preset_atmo.sky_saturation);
                    [c[0], c[1], c[2], 1.0]
                })
                .collect();
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, cols);
        }
    }
    let clear_rgb = if physical {
        apply_sky_color_preset(sky.physical_horizon_color(), preset_light.sky, preset_atmo.sky_saturation)
    } else {
        lower
    };
    clear.0 = to_color(clear_rgb.map(|c| c * sky_gain));

    // No fog: the fog colour's alpha scales the whole effect, so zero turns it off.
    let range = sky.fog_override.map(|(n, f)| (n, f, 1.0)).or_else(|| sky.fog());
    let (near, far, strength) = range.unwrap_or((0.0, 0.0, 0.0));
    let power = sky.fog_power();
    apply_cell_fog_scaled(&sky, &mut fog, emissive_mod, false, preset_atmo.fog_density, preset_light.sky, preset_atmo.sky_saturation);
    if let Some(ft) = fog_tuning.as_deref() {
        let density_scale = ft.density_scale.clamp(0.0, 2.0);
        let power_scale = ft.power_scale.clamp(0.25, 2.5);
        if (density_scale - 1.0).abs() > 1e-4 {
            let a = (fog.color.alpha() * density_scale).clamp(0.0, 1.0);
            fog.color = fog.color.with_alpha(a);
        }
        if (power_scale - 1.0).abs() > 1e-4 {
            let cleared = !preset_atmo.fog_density.is_finite() || preset_atmo.fog_density <= 1e-4;
            let scale = if cleared || preset_atmo.fog_density == 1.0 { 1.0 } else { 1.0 / preset_atmo.fog_density };
            let scaled_near = if scale == 1.0 { near.max(0.0) } else { near.max(0.0) * scale };
            let scaled_far = if scale == 1.0 { far } else { (far * scale).max(scaled_near + 1.0) };
            let scaled_power = power * power_scale;
            fog.falloff = if physical {
                crate::fog::falloff_hdr(scaled_near, scaled_far, scaled_power, sky.emissive_scale() * emissive_mod)
            } else {
                crate::fog::falloff(scaled_near, scaled_far, scaled_power, true, sky.emissive_scale() * emissive_mod)
            };
        }
    }
    // A lightning flash changes the light each frame it lasts: not worth a line each.
    let flashing = std::mem::replace(&mut *flashed, flash != Vec3::ZERO);
    if sky.time_scale <= 0.0 && flash == Vec3::ZERO && !flashing {
        let desc = match range {
            Some(_) if strength < 1.0 => format!("{near:.0}..{far:.0} power {power:.2} x{strength:.2}"),
            Some(_) => format!("{near:.0}..{far:.0} power {power:.2} ({:.0} % at 1,000 units)", 100.0 * crate::fog::share(near.max(0.0), far, power, 1_000.0)),
            None => "none".into(),
        };
        let g = sky.cinematic();
        info!(
            "sky: {}  fog {desc}  sun x{:.2}  grade: saturation {:.2} contrast {:.2} around {:.2} brightness {:.2} tint ({:.2}, {:.2}, {:.2}) x{:.2}",
            sky.describe(),
            sky.sun_scale(),
            g.saturation,
            g.contrast,
            g.contrast_avg_lum,
            g.brightness,
            g.tint[0],
            g.tint[1],
            g.tint[2],
            g.tint_amount
        );
        if nvf_assets::authored::physical_pbr() && sky.interior.is_none() {
            info!("sky: {}", sky.twilight_line());
        }
    }
}

pub fn initial_fog() -> DistanceFog {
    DistanceFog { color: Color::WHITE, falloff: FogFalloff::Linear { start: 8_000.0, end: 20_000.0 }, ..default() }
}

/// Aim the sun light along `sun_dir` (towards the sun, Bevy axes) and set its strength
/// from `full` (the light at full strength before the sun/moon share).
///
/// `axis` is the line the sun's path turns about (`fnv_world::sky::sun_direction` keeps
/// the game's north axis fixed). Taken as the light's up, the shadow maps turn rigidly
/// about it as the sun moves, instead of also rolling as they did with the world's up:
/// less crawl along the shadows' edges while the sun light follows the clock every frame
/// (`SkyState::sun_light_hour`). [engineering choice]
#[allow(clippy::too_many_arguments)]
pub(crate) fn aim_sun_with_clamp(
    light: &mut Mut<DirectionalLight>,
    t: &mut Mut<Transform>,
    sun_dir: Vec3,
    axis: Vec3,
    full: f32,
    moon_mult: f32,
    pcss_enabled: bool,
    pcss_softness: f32,
    min_shadow_y: Option<f32>,
) {
    // Below the horizon the light comes from the opposite side (moonlight colour is the
    // weather's night "sunlight") [hypothesis].
    let raw_from = if sun_dir.y >= 0.0 { sun_dir } else { -sun_dir };
    let from = match min_shadow_y {
        Some(min_y) => crate::physical_celestial::clamp_shadow_elevation(raw_from, min_y),
        None => raw_from,
    };
    let up = crate::physical_celestial::safe_light_up(from, axis);
    t.set_if_neq(Transform::IDENTITY.looking_to(-from, up));
    let physical = nvf_assets::authored::physical_pbr();
    let illuminance = sun_illuminance(sun_dir.y, full, moon_mult, physical);
    if light.illuminance != illuminance {
        light.illuminance = illuminance;
    }
    let pcss = physical_sun_pcss_size(sun_dir.y, physical && pcss_enabled).map(|s| s * pcss_softness);
    let pcss_changed = match (light.soft_shadow_size, pcss) {
        (Some(a), Some(b)) => (a - b).abs() > 1e-4,
        (None, None) => false,
        _ => true,
    };
    if pcss_changed {
        light.soft_shadow_size = pcss;
    }
}

/// Physical lighting contact-hardening PCSS penumbra slope (`tan(angular_radius)`) for the
/// outdoor sun/moon directional light: crisp at high noon (`0.018`), softer and more velvety
/// at low golden-hour elevations (`0.032`), a smoothstep of the elevation's sine from 0.18 to
/// 0.70 [design: look choices of ours, fitted by picture; docs/design/graphics-enhanced.md
/// §3.25]. Returns `None` outside Physical lighting so Default/Enhanced shadow filtering
/// stays bit-identical.
pub(crate) fn physical_sun_pcss_size(sun_y: f32, physical: bool) -> Option<f32> {
    if !physical {
        return None;
    }
    let elev = sun_y.abs().clamp(0.0, 1.0);
    let t = smoothstep(0.18, 0.70, elev);
    Some(0.032 + (0.018 - 0.032) * t)
}

/// The outdoor sun (or moon) light's illuminance for a direction toward the sun of height
/// `sun_y` (Bevy y), from `full` (the light at full strength before the sun/moon share),
/// under Physical lighting (`physical`, with its gain) or display lighting: [`aim_sun`] gives
/// it to the light, [`update_sky`] publishes the display one ([`DisplayLights`]).
pub(crate) fn sun_illuminance(sun_y: f32, full: f32, moon_mult: f32, physical: bool) -> f32 {
    // Fade out while the sun (or moon) is within HORIZON_FADE of the horizon, so the
    // switch between the two does not flip shadows at full strength [interim]. `full` is
    // scaled by the image space's Sunlight Dimmer against the Mojave's (the Big MT's sun
    // is about twice it, Dead Money's West Town's under half) [hypothesis].
    // When `MoonlightNVSE.ini` is absent or disabled `moon_mult` is 1.0 and nighttime
    // illuminance stays bit-for-bit identical to vanilla.
    // Physical lighting's gain, by the same test of the sun's height as the share's below
    // (`SkyState::physical_directional_gain` repeats it for the reflection cube).
    let gain = if physical { physical_directional_gain(false, sun_y >= 0.0) } else { 1.0 };
    let share = if sun_y >= 0.0 {
        SUN_SHARE * gain
    } else {
        let moon = MOON_SHARE * gain;
        if moon_mult == 1.0 { moon } else { moon * moon_mult }
    };
    let fade_rad = if physical && sun_y >= 0.0 { PHYSICAL_HORIZON_FADE } else { HORIZON_FADE };
    full * (sun_y.abs() / fade_rad.sin()).min(1.0) * share
}

/// The direction towards an interior's directional light, in game axes, from its XCLL
/// (or lighting template) rotation in degrees: `xy` an azimuth about z, `z` a pitch,
/// together the direction the light shines in (270 straight down) [hypothesis, world.md
/// §8 "Interior cells"; observer-checks 101].
pub fn interior_light_from(xy: i32, z: i32) -> Vec3 {
    let (az, el) = ((xy as f32).to_radians(), (z as f32).to_radians());
    -Vec3::new(az.sin() * el.cos(), az.cos() * el.cos(), el.sin())
}

/// Whether a record's plugin is the base game or one of its add-ons
/// (`crate::reports::OFFICIAL_PLUGINS`, by file name whatever its case). Their data is
/// the game's as shipped: FalloutNV.esm's NVWastelandClearNight names
/// `sky\NVWastelandStarfieldSky.dds` for its first cloud layer and no base archive has
/// it [observed: world.md, "Stars and moon"; `missing_asset` from 25 of 43 installs,
/// issue #2408], so a file such a record names and nobody has is not reported as missing.
fn official_plugin(name: Option<&str>) -> bool {
    name.is_some_and(|n| crate::reports::OFFICIAL_PLUGINS.iter().any(|o| o.eq_ignore_ascii_case(n)))
}

#[cfg(test)]
#[path = "sky_weather_percent_tests.rs"]
mod weather_percent_tests;

#[cfg(test)]
#[path = "sky_lighting_session_tests.rs"]
mod session_lighting_tests;

#[cfg(test)]
#[path = "cartographer_live_tests.rs"]
pub(crate) mod cartographer_live_tests;

#[cfg(test)]
pub(crate) fn authored_session_sky() -> SkyState {
    session_lighting_tests::sky()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #5340: the cloud layers sort in their bias order whatever way the camera
    /// looks, though their shapes' centres differ (a cap overhead, a ring at the horizon),
    /// as Bevy sorts them: the view depth of the bounding box's centre plus the bias.
    #[test]
    fn cloud_layers_sort_by_their_bias_at_any_pitch() {
        use bevy::camera::primitives::MeshAabb;
        let shape = |positions: Vec<[f32; 3]>| {
            let n = positions.len();
            SkyShape { texture: None, alpha_texture: false, positions, colors: vec![[1.0; 4]; n], uv: vec![[0.0; 2]; n], indices: vec![0, 1, 2] }
        };
        // Game space, z up: a cap 250 to 300 units up, a ring about the horizon.
        let cap = shape(vec![[-200.0, -200.0, 250.0], [200.0, 200.0, 250.0], [0.0, 0.0, 300.0], [200.0, -200.0, 260.0]]);
        let ring = shape(vec![[-440.0, 0.0, -10.0], [440.0, 0.0, 30.0], [0.0, 440.0, 0.0], [0.0, -440.0, 20.0]]);
        let t = sky_transform(Vec3::new(1.0e5, 2.0e3, -3.0e4)).with_scale(Vec3::splat(DOME_RADIUS / NIF_SKY_RADIUS * CLOUD_INSET));
        let key = |m: &Mesh, bias: f32, pitch: f32, yaw: f32| {
            let centre = t.compute_affine().transform_point3(m.get_aabb().unwrap().center.into());
            let cam = Transform::from_translation(t.translation).with_rotation(Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0));
            (cam.compute_affine().inverse().transform_point3(centre)).z + bias
        };
        let (b_cap, b_ring) = (SKY_SORT_BIAS, SKY_SORT_BIAS + 2.0);
        let mut swapped_before = false;
        for p in -40..=40 {
            for y in 0..8 {
                let (pitch, yaw) = ((p as f32 * 2.0).to_radians(), (y as f32 * 45.0).to_radians());
                let (cap_m, ring_m) = (sorted_sky_mesh(&cap, vec![[1.0; 4]; 4]), sorted_sky_mesh(&ring, vec![[1.0; 4]; 4]));
                assert!(key(&cap_m, b_cap, pitch, yaw) < key(&ring_m, b_ring, pitch, yaw), "pitch {p}, yaw {y}");
                let (cap_m, ring_m) = (sky_mesh(&cap, vec![[1.0; 4]; 4]), sky_mesh(&ring, vec![[1.0; 4]; 4]));
                swapped_before |= key(&cap_m, b_cap, pitch, yaw) > key(&ring_m, b_ring, pitch, yaw);
            }
        }
        assert!(swapped_before, "the shapes' own centres reorder the layers with the pitch");
        // The bounds still hold the whole shape.
        let aabb = sorted_sky_mesh(&ring, vec![[1.0; 4]; 4]).get_aabb().unwrap();
        assert!(ring.positions.iter().all(|p| Vec3::from_array(*p).abs().cmple(Vec3::from(aabb.half_extents) + 1e-3).all()));
    }

    /// Issue #2408: the base game's and its add-ons' weathers may name a cloud texture
    /// no archive has without a warning; a mod's weather, or one of no known file, may not.
    #[test]
    fn the_fair_sun_grows_as_it_sinks_and_has_a_disc() {
        let d = FairSun::parse("");
        assert_eq!(d, FairSun::DEFAULT);
        assert_eq!(d.at(40.0), [FAIR_SUN_SIZE_DEG, FAIR_GLARE_SIZE_DEG, FAIR_GLARE_GAIN]);
        assert_eq!(d.at(FAIR_SUN_LOW_FROM), d.at(90.0));
        for e in [FAIR_SUN_LOW_TO, 3.0, -5.0] {
            assert_eq!(d.at(e), [SUN_SIZE_DEG, FAIR_GLARE_SIZE_DEG, FAIR_GLARE_GAIN]);
        }
        let mut last = d.at(-5.0)[0];
        for e in 0..60 {
            let size = d.at(e as f32)[0];
            assert!(size <= last && (FAIR_SUN_SIZE_DEG..=SUN_SIZE_DEG).contains(&size), "{e}");
            last = size;
        }
        // The disc is as wide as asked whatever the halo's size; none at no weight, so a sky
        // that is not the fair volume sky keeps the texture's own sun.
        for size in [FAIR_SUN_SIZE_DEG, 15.0, SUN_SIZE_DEG] {
            assert_eq!(d.disc_light(size, 0.0), Vec4::ZERO);
            let l = d.disc_light(size, 1.0);
            let drawn = 2.0 * (l.x * 2.0 * SUN_MIDDLE_UV * (size / 2.0).to_radians().tan()).atan().to_degrees();
            assert!((drawn - FAIR_DISC_DEG).abs() < 1e-4 && (l.z - FAIR_HALO).abs() < 1e-6, "{size} {l}");
            // What the shader draws is inside the texture, before its warp ends (sky.wesl).
            assert!(l.x > 1.0 && l.x * l.y * 1.2 < (l.x * l.y * 4.0).min(0.48), "{size} {l}");
        }
        let f = FairSun::parse("size=11,gain=1,lowsize=20,from=20,to=8,glare=NaN,junk,disc=0");
        assert_eq!(f.at(30.0), [11.0, FAIR_GLARE_SIZE_DEG, 1.0]);
        assert_eq!(f.at(8.0), [20.0, FAIR_GLARE_SIZE_DEG, 1.0]);
        let mid = f.at(14.0)[0];
        assert!((mid - 15.5).abs() < 1e-3, "{mid}");
        assert_eq!(f.disc_light(11.0, 1.0), Vec4::ZERO);
    }

    /// The disc's warp (sky.wesl `sun_texel`, the same numbers): the radius read rises with the
    /// radius drawn, so no part of the texture is drawn twice, and is the texture's own outside.
    #[test]
    fn the_sun_discs_warp_never_folds() {
        for size in [FAIR_SUN_SIZE_DEG, 15.0, SUN_SIZE_DEG] {
            let l = FairSun::DEFAULT.disc_light(size, 1.0);
            let edge = l.x * l.y;
            let read = |r: f32| r * (1.0 / l.x + (1.0 - 1.0 / l.x) * smoothstep(edge * 1.2, (edge * 4.0).min(0.48), r));
            let mut last = 0.0;
            for i in 1..=500 {
                let r = i as f32 * 0.001;
                assert!(read(r) > last, "{size} {r}");
                last = read(r);
            }
            assert!((read(edge) - l.y).abs() < 1e-5 && (read(0.5) - 0.5).abs() < 1e-5);
        }
        let wesl = include_str!("sky.wesl");
        assert!(wesl.contains("smoothstep(edge * 1.2, min(edge * 4.0, 0.48), r)"));
    }

    #[test]
    fn only_the_games_own_plugins_are_excused_a_missing_cloud_texture() {
        for name in ["FalloutNV.esm", "falloutnv.esm", "DeadMoney.esm", "GunRunnersArsenal.esm", "CaravanPack.esm"] {
            assert!(official_plugin(Some(name)), "{name}");
        }
        for name in [Some("MyWeatherMod.esp"), Some("FalloutNV.esm.bak"), Some("TaleOfTwoWastelands.esm"), None] {
            assert!(!official_plugin(name), "{name:?}");
        }
    }

    /// The common template pitch (z = 270) puts the light straight overhead, and the Gas
    /// Station's (xy 180, z 250, #1645) puts it high above, not below the floor.
    #[test]
    fn interior_light_comes_from_above() {
        let overhead = interior_light_from(0, 270);
        assert!((overhead - Vec3::Z).length() < 1e-5, "{overhead:?}");
        let gas_station = interior_light_from(180, 250);
        assert!(gas_station.z > 0.9, "{gas_station:?}");
        assert!((gas_station.length() - 1.0).abs() < 1e-5);
        // In Bevy's axes (y up) the light shines downwards.
        let from = game_to_bevy().rotation * gas_station;
        let shines = Transform::IDENTITY.looking_to(-from, Vec3::Y).forward();
        assert!(shines.y < -0.9, "{shines:?}");
    }

    /// The rolls made once a sky that started on `sky_day` follows a restored game on day
    /// 25, half a game minute on from the save's noon, with a saved weather its list holds
    /// and a volatility that rolls at every whole hour passed.
    fn rolls_following_the_restored_game(sky_day: f32) -> u64 {
        const SAVED: u32 = 1;
        let weather = |id| Weather { form_id: id, ..Default::default() };
        let choice = |id| Choice { weather: weather(id), chance: 100, global: None };
        let mut sky = SkyState {
            climate: Climate { volatility: 255, ..Default::default() },
            weather: weather(SAVED),
            hour: 12.0,
            fog_override: None,
            interior: None,
            interior_grade: None,
            shadows: false,
            shadow_distance: DEFAULT_SHADOW_DISTANCE,
            shadow_reach: 1.0,
            shadow_layout: CascadeLayout::Quality,
            no_interior_sun_shadows: false,
            grade: true,
            time_scale: 0.0,
            clock_running: false,
            days_passed: sky_day,
            keep_once: false,
            prev: None,
            fade: 1.0,
            look: Look::default(),
            choices: vec![choice(SAVED), choice(2)],
            image_space: None,
            world_image_space_id: None,
            weather_fog_overrides: HashMap::new(),
            weather_visual_overrides: WeatherVisualOverrides::default(),
            adapters: HashMap::new(),
            changed: true,
            script: None,
            pinned: false,
            regions: Vec::new(),
            source: None,
            placed: false,
            region_cell: None,
            clock_seen: false,
            sun_hour: None,
            day_clock: None,
            smooth_fade: false,
            stretch_ready: false,
            game_time_scale: None,
            instant_changes: 0,
            clock_ahead: 0.0,
            rolled_for: None,
            pick: SAVED,
            rolls: 0,
            rng: DEFAULT_WEATHER_SEED,
            hour_index: None,
            days_at_step: None,
            live_globals: HashMap::new(),
            resume: Some(SAVED),
            flash: [0.0; 3],
            script_wind: None,
            moon_textures: Default::default(),
            lightning_request: false,
            moonlight: None,
            cloud_upgrade: None,
            display_lights: DisplayLights::default(),
            codemod_override: None,
            preview_clock: None,
            celestial_arc: None,
            celestial_twilight: false,
            celestial_ambient_mul: None,
            celestial_moon_mul: None,
        };
        sky.place(Some(None), false);
        assert_eq!((sky.rolls, sky.pick), (0, SAVED), "the first look keeps the saved weather");
        sky.follow_game_clock(12.0 + 1.0 / 60.0, 25.375);
        assert_eq!(sky.days_passed, 25.0);
        sky.rolls
    }

    #[test]
    fn a_sky_on_the_games_day_rolls_nothing_following_it() {
        assert_eq!(rolls_following_the_restored_game(25.0), 0);
        // On the plugins' day it counts the days between as hours passed (#1607).
        assert_eq!(rolls_following_the_restored_game(5.0), 1);
        // Ahead of the game: a step back, no roll.
        assert_eq!(rolls_following_the_restored_game(30.0), 0);
    }

    const HELD: u32 = 9;
    const LISTED: u32 = 1;
    const GATED: u32 = 2;
    const GATE: u32 = 77;

    /// A sky as the start makes it for a save showing `HELD`, which no list holds; the
    /// list's other entry waits for global `GATE`.
    fn sky_started_on_held() -> SkyState {
        let weather = |id| Weather { form_id: id, edid: Some(format!("W{id}")), ..Default::default() };
        let gate = Gate { id: GATE, edid: None, stored: Some(0.0) };
        SkyState {
            climate: Climate::default(),
            weather: weather(HELD),
            hour: 12.0,
            fog_override: None,
            interior: None,
            interior_grade: None,
            shadows: false,
            shadow_distance: DEFAULT_SHADOW_DISTANCE,
            shadow_reach: 1.0,
            shadow_layout: CascadeLayout::Quality,
            no_interior_sun_shadows: false,
            grade: true,
            time_scale: 0.0,
            clock_running: false,
            days_passed: 25.0,
            keep_once: false,
            prev: None,
            fade: 1.0,
            look: Look::default(),
            choices: vec![Choice { weather: weather(LISTED), chance: 100, global: None }, Choice { weather: weather(GATED), chance: 100, global: Some(gate) }],
            image_space: None,
            world_image_space_id: None,
            weather_fog_overrides: HashMap::new(),
            weather_visual_overrides: WeatherVisualOverrides::default(),
            adapters: HashMap::new(),
            changed: true,
            script: None,
            pinned: false,
            regions: Vec::new(),
            source: None,
            placed: false,
            region_cell: None,
            clock_seen: false,
            sun_hour: None,
            day_clock: None,
            smooth_fade: false,
            stretch_ready: false,
            game_time_scale: None,
            instant_changes: 0,
            clock_ahead: 0.0,
            rolled_for: None,
            pick: HELD,
            rolls: 0,
            rng: DEFAULT_WEATHER_SEED,
            hour_index: None,
            days_at_step: None,
            live_globals: HashMap::new(),
            resume: Some(HELD),
            flash: [0.0; 3],
            script_wind: None,
            moon_textures: Default::default(),
            lightning_request: false,
            moonlight: None,
            cloud_upgrade: None,
            display_lights: DisplayLights::default(),
            codemod_override: None,
            preview_clock: None,
            celestial_arc: None,
            celestial_twilight: false,
            celestial_ambient_mul: None,
            celestial_moon_mul: None,
        }
    }

    // Synthetic region and weather fixtures [design, #2531; no game data].
    fn region_test_sky() -> (SkyState, Vec<RegionWeather>) {
        let mut sky = sky_started_on_held();
        sky.clock_seen = true;
        let region = RegionWeather {
            form_id: 3,
            edid: Some("TestRegion".into()),
            world: Some(11),
            areas: vec![vec![[100.0, 100.0], [200.0, 100.0], [200.0, 200.0], [100.0, 200.0]]],
            flags: fnv_world::sky::REGION_WEATHER_OVERRIDE,
            ..Default::default()
        };
        sky.regions = vec![RegionList {
            region: region.clone(),
            choices: vec![Choice { weather: Weather { form_id: 4, ..Default::default() }, chance: 100, global: None }],
        }];
        (sky, vec![region])
    }

    #[test]
    fn weather_region_holds_across_outline_until_cell_entry() {
        let (mut sky, regions) = region_test_sky();
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        assert_eq!((sky.region(), sky.weather.form_id, sky.fade), (Some("TestRegion"), 4, 1.0));
        assert!(sky.prev.is_none());
        let rolls = sky.rolls;
        let rng = sky.rng;
        sky.place_outdoors(&regions, 11, 250.0, 150.0);
        assert_eq!((sky.region(), sky.weather.form_id, sky.rolls, sky.rng), (Some("TestRegion"), 4, rolls, rng));
        sky.place_outdoors(&regions, 11, 4096.0, 150.0);
        assert_eq!((sky.region(), sky.weather.form_id, sky.rolls), (None, LISTED, rolls + 1));
        assert_eq!(sky.prev.as_ref().map(|w| w.form_id), Some(4));
        assert_eq!(sky.fade, 0.0);

        sky.place_outdoors(&regions, 11, 300.0, 150.0);
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        assert_eq!((sky.region(), sky.weather.form_id, sky.rolls), (None, LISTED, rolls + 1));
    }

    #[test]
    fn weather_region_cell_entry_inside_outline_fades_on_either_axis() {
        for axis in 0..2 {
            let (mut sky, mut regions) = region_test_sky();
            for point in &mut regions[0].areas[0] {
                point[axis] -= 150.0;
            }
            let mut at = [150.0, 150.0];
            at[axis] = -100.0;
            sky.place_outdoors(&regions, 11, at[0], at[1]);
            assert_eq!(sky.weather.form_id, LISTED);
            let rolls = sky.rolls;
            at[axis] = -25.0;
            sky.place_outdoors(&regions, 11, at[0], at[1]);
            assert_eq!((sky.region(), sky.rolls), (None, rolls));
            at[axis] = 0.0;
            sky.place_outdoors(&regions, 11, at[0], at[1]);
            assert_eq!((sky.region(), sky.weather.form_id, sky.rolls), (Some("TestRegion"), 4, rolls + 1));
            assert_eq!(sky.prev.as_ref().map(|w| w.form_id), Some(LISTED));
            assert_eq!(sky.fade, 0.0);
        }
    }

    // Synthetic equivalent of with_climate's fresh state and retained start weather
    // [design, #2531; SkyState::with_climate, worldspace::script_sky].
    fn climate_rebuild_test_sky(from: &SkyState) -> SkyState {
        let (mut sky, _) = region_test_sky();
        sky.climate.form_id = 12;
        sky.choices = vec![Choice { weather: Weather { form_id: 5, ..Default::default() }, chance: 100, global: None }];
        sky.weather = from.weather.clone();
        sky.pick = from.weather.form_id;
        sky.resume = Some(from.weather.form_id);
        sky.rng = from.rng;
        sky
    }

    #[test]
    fn weather_region_climate_rebuild_keeps_sample_outside_outline() {
        let (mut sky, regions) = region_test_sky();
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        sky.place_outdoors(&regions, 11, 250.0, 150.0);
        let mut rebuilt = climate_rebuild_test_sky(&sky);
        // A rebuilt list may have a different order [design: synthetic fixture].
        rebuilt.regions.insert(0, RegionList { region: RegionWeather { form_id: 13, ..Default::default() }, choices: Vec::new() });
        crate::worldspace::carry_climate_sky(&sky, &mut rebuilt, |_| None);
        assert_eq!(rebuilt.source, Some(1));
        assert!(rebuilt.placed);
        assert_eq!(rebuilt.region_cell, sky.region_cell);
        rebuilt.place_outdoors(&regions, 11, 250.0, 150.0);
        rebuilt.set_hour(12.1, false);
        assert_eq!((rebuilt.region(), rebuilt.weather.form_id, rebuilt.rolls, rebuilt.rng), (Some("TestRegion"), 4, 0, sky.rng));
        assert!(rebuilt.prev.is_none());
        assert_eq!(rebuilt.fade, 1.0);

        rebuilt.place_outdoors(&regions, 11, 4096.0, 150.0);
        assert_eq!((rebuilt.region(), rebuilt.weather.form_id, rebuilt.rolls), (None, 5, 1));
        assert_eq!(rebuilt.prev.as_ref().map(|w| w.form_id), Some(4));
        assert_eq!(rebuilt.fade, 0.0);
    }

    #[test]
    fn weather_region_climate_rebuild_seeds_current_gates_before_selecting() {
        for previous_value in [None, Some(0.0), Some(1.0)] {
            let gated_region = |sky: &mut SkyState| {
                sky.regions[0].choices.push(Choice {
                    weather: Weather { form_id: GATED, ..Default::default() },
                    chance: 100,
                    global: Some(Gate { id: GATE, edid: None, stored: Some(0.0) }),
                });
            };
            let (mut sky, regions) = region_test_sky();
            gated_region(&mut sky);
            sky.set_live_global(GATE, 1.0);
            sky.place_outdoors(&regions, 11, 150.0, 150.0);
            assert_eq!(sky.weather.form_id, GATED);
            // The old cache may lag a script's current gate [design: synthetic fixture].
            sky.live_globals = previous_value.map(|v| (GATE, v)).into_iter().collect();
            let mut rebuilt = climate_rebuild_test_sky(&sky);
            gated_region(&mut rebuilt);
            crate::worldspace::carry_climate_sky(&sky, &mut rebuilt, |id| {
                assert_eq!(id, GATE);
                Some(1.0)
            });
            let assert_retained = |s: &SkyState| {
                assert_eq!((s.region(), s.weather.form_id, s.pick), (Some("TestRegion"), GATED, GATED));
                assert_eq!((s.rolls, s.rng), (0, sky.rng), "previous gate: {previous_value:?}");
                assert!(s.prev.is_none());
                assert_eq!(s.fade, 1.0);
            };
            assert_retained(&rebuilt);
            rebuilt.set_live_global(GATE, 1.0);
            rebuilt.place_outdoors(&regions, 11, 250.0, 150.0);
            rebuilt.set_hour(12.1, false);
            assert_retained(&rebuilt);
        }
    }

    #[test]
    fn weather_region_climate_rebuild_keeps_sample_inside_outline() {
        let (mut sky, regions) = region_test_sky();
        sky.place_outdoors(&regions, 11, 250.0, 150.0);
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        let mut rebuilt = climate_rebuild_test_sky(&sky);
        crate::worldspace::carry_climate_sky(&sky, &mut rebuilt, |_| None);
        rebuilt.place_outdoors(&regions, 11, 150.0, 150.0);
        assert_eq!((rebuilt.region(), rebuilt.weather.form_id, rebuilt.rolls), (None, 5, 1));
        assert!(rebuilt.placed);
        assert_eq!(rebuilt.region_cell, sky.region_cell);
        assert!(rebuilt.prev.is_none());
        assert_eq!(rebuilt.fade, 1.0);
    }

    #[test]
    fn weather_region_climate_rebuild_preserves_travel_invalidation() {
        for travel_before_rebuild in [true, false] {
            let (mut sky, regions) = region_test_sky();
            sky.place_outdoors(&regions, 11, 150.0, 150.0);
            if travel_before_rebuild {
                sky.set_interior(None);
            }
            let mut rebuilt = climate_rebuild_test_sky(&sky);
            crate::worldspace::carry_climate_sky(&sky, &mut rebuilt, |_| None);
            if !travel_before_rebuild {
                rebuilt.set_interior(None);
            }
            assert!(rebuilt.region_cell.is_none());
            rebuilt.place_outdoors(&regions, 11, 250.0, 150.0);
            assert_eq!((rebuilt.region(), rebuilt.weather.form_id), (None, 5));
            assert!(rebuilt.prev.is_none());
            assert_eq!(rebuilt.fade, 1.0);
        }

        let (mut sky, regions) = region_test_sky();
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        let mut rebuilt = climate_rebuild_test_sky(&sky);
        crate::worldspace::carry_climate_sky(&sky, &mut rebuilt, |_| None);
        rebuilt.place_outdoors(&regions, 22, 150.0, 150.0);
        assert_eq!((rebuilt.region(), rebuilt.weather.form_id), (None, 5));
        assert!(rebuilt.prev.is_none());
        assert_eq!(rebuilt.fade, 1.0);
    }

    #[test]
    fn weather_region_same_cell_travel_rechecks_and_snaps() {
        let (mut sky, regions) = region_test_sky();
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        let rolls = sky.rolls;
        sky.set_interior(None);
        sky.place_outdoors(&regions, 11, 250.0, 150.0);
        assert_eq!((sky.region(), sky.weather.form_id, sky.rolls), (None, LISTED, rolls + 1));
        assert!(sky.prev.is_none());
        assert_eq!(sky.fade, 1.0);
        sky.set_interior(Some(Default::default()));
        sky.set_interior(None);
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        assert_eq!((sky.region(), sky.weather.form_id), (Some("TestRegion"), 4));
        assert!(sky.prev.is_none());
        assert_eq!(sky.fade, 1.0);
    }

    #[test]
    fn weather_region_world_change_rechecks_same_grid_and_snaps() {
        let (mut sky, regions) = region_test_sky();
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        sky.place_outdoors(&regions, 22, 150.0, 150.0);
        assert_eq!((sky.region(), sky.weather.form_id), (None, LISTED));
        assert!(sky.prev.is_none());
        assert_eq!(sky.fade, 1.0);
    }

    #[test]
    fn weather_region_negative_cell_entry_uses_floor() {
        let (mut sky, mut regions) = region_test_sky();
        for point in &mut regions[0].areas[0] {
            point[0] -= 300.0;
        }
        sky.place_outdoors(&regions, 11, -150.0, 150.0);
        sky.place_outdoors(&regions, 11, -0.5, 150.0);
        assert_eq!(sky.region(), Some("TestRegion"));
        sky.place_outdoors(&regions, 11, 0.0, 150.0);
        assert_eq!(sky.region(), None);
        assert_eq!(sky.fade, 0.0);
    }

    #[test]
    fn weather_region_travel_preserves_script_hold() {
        let (mut sky, regions) = region_test_sky();
        sky.restore_saved(&saved_held());
        sky.place_outdoors(&regions, 11, 150.0, 150.0);
        sky.set_interior(None);
        sky.place_outdoors(&regions, 11, 250.0, 150.0);
        assert_eq!((sky.weather.form_id, sky.pick), (HELD, LISTED));
        assert!(sky.script.is_some_and(|sw| sw.hold));
    }

    #[test]
    fn stepping_back_out_of_a_region_mid_fade_turns_the_fade_round() {
        const REGION: u32 = 500;
        const CAMP: u32 = 3;
        let mut sky = sky_started_on_held();
        sky.resume = None;
        sky.clock_seen = true;
        let camp = Weather { form_id: CAMP, edid: Some("Camp".into()), ..Default::default() };
        sky.regions = vec![RegionList {
            region: RegionWeather { form_id: REGION, ..Default::default() },
            choices: vec![Choice { weather: camp, chance: 100, global: None }],
        }];
        sky.place(Some(None), false);
        assert_eq!((sky.weather.form_id, sky.prev.as_ref().map(|p| p.form_id)), (LISTED, None));
        // Into the region: a fade from the climate's weather (30 s, a quarter game hour).
        sky.place(Some(Some(REGION)), false);
        assert_eq!((sky.weather.form_id, sky.prev.as_ref().map(|p| p.form_id), sky.fade), (CAMP, Some(LISTED), 0.0));
        sky.follow_game_clock(12.1, 25.0);
        assert!((sky.fade - 0.4).abs() < 1e-3, "{}", sky.fade);
        // Back out before it ends: the screen shows 40 % camp, and stays there to fade back
        // (it went to the whole camp look and faded from there).
        sky.place(Some(None), false);
        assert_eq!((sky.weather.form_id, sky.prev.as_ref().map(|p| p.form_id)), (LISTED, Some(CAMP)));
        assert!((sky.fade - 0.6).abs() < 1e-3, "{}", sky.fade);
        // A third weather mid-fade fades from the one showing more.
        sky.fade_to(Weather { form_id: 4, ..Default::default() }, false);
        assert_eq!((sky.weather.form_id, sky.prev.as_ref().map(|p| p.form_id), sky.fade), (4, Some(LISTED), 0.0));
        sky.fade = 0.3;
        sky.fade_to(Weather { form_id: 5, ..Default::default() }, false);
        assert_eq!((sky.weather.form_id, sky.prev.as_ref().map(|p| p.form_id), sky.fade), (5, Some(LISTED), 0.0));
    }

    /// A fade of a quarter game hour from noon, the sky just made at 12.0.
    fn fading_sky() -> SkyState {
        let mut sky = sky_started_on_held();
        sky.set_hour(12.0, true);
        let weather = Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() };
        sky.script_weather(weather, [None; 6], false, true);
        sky
    }

    /// A weather of Trans Delta 0 is not at once: it fades over 0.01 game hours, 1.2 s at
    /// TimeScale 30 [observed: #5491].
    #[test]
    fn a_trans_delta_0_weather_fades_over_a_hundredth_of_an_hour() {
        let mut sky = sky_started_on_held();
        sky.set_hour(12.0, true);
        sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(0), ..Default::default() }, [None; 6], false, true);
        assert!(sky.prev.is_some());
        sky.advance_fade(0.005);
        assert!((sky.fade - 0.5).abs() < 1e-4, "{}", sky.fade);
        sky.advance_fade(0.005);
        assert!(sky.prev.is_none());
    }

    /// Real seconds a fade to a weather of Trans Delta `delta` takes at `time_scale` (game hours
    /// per real hour, 30 by default), the clock read every tenth of a second as `update_sky`
    /// reads it (so the answer is up to 0.1 s long).
    fn real_seconds_of_fade(delta: u8, time_scale: f32, stretched: bool) -> f32 {
        let mut sky = sky_started_on_held();
        sky.set_hour(12.0, true);
        sky.stretch_ready = stretched;
        sky.game_time_scale = Some(time_scale);
        sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(delta), ..Default::default() }, [None; 6], false, true);
        let dt = 0.1;
        let mut frames = 0u32;
        while sky.look.prev.is_some() {
            sky.advance_look(dt * time_scale / 3600.0);
            frames += 1;
            assert!(frames < 100_000, "the fade never ends");
        }
        frames as f32 * dt
    }

    /// #5492: while the volumetric clouds are drawn a faded change takes 90 real seconds more than
    /// the record's own length at the TimeScale in force: 91.2 s at Trans Delta 0 and 120 s at 255
    /// at TimeScale 30; at TimeScale 10 the record's 90 s plus 90; at 5 (some mods) 180 s plus 90,
    /// not twelve minutes.
    #[test]
    fn the_stretched_fade_takes_90_real_seconds_more() {
        let quick = Weather { trans_delta: Some(0), ..Default::default() };
        let slow = Weather { trans_delta: Some(255), ..Default::default() };
        assert!((fade_length_hours(&quick, None, true, 30.0) - 0.76).abs() < 1e-6);
        assert!((fade_length_hours(&slow, None, true, 30.0) - 1.0).abs() < 1e-6);
        assert!((fade_length_hours(&slow, None, true, 5.0) - 0.375).abs() < 1e-6);
        assert_eq!(fade_length_hours(&slow, None, false, 5.0), slow.transition_hours());
        assert_eq!(fade_length_hours(&slow, None, true, 0.0), slow.transition_hours(), "time standing still adds nothing");
        assert_eq!(fade_length_hours(&slow, None, true, f32::NAN), slow.transition_hours());
        // The answers are counted in tenths of a second: at most one tenth long.
        let near = |got: f32, want: f32| got >= want - 0.01 && got <= want + 0.15;
        for (delta, plain, stretched) in [(0u8, 1.2, 91.2), (255, 30.0, 120.0)] {
            let (p, s) = (real_seconds_of_fade(delta, 30.0, false), real_seconds_of_fade(delta, 30.0, true));
            assert!(near(p, plain), "{delta} plain: {p}");
            assert!(near(s, stretched), "{delta} stretched: {s}");
        }
        let s = real_seconds_of_fade(255, 10.0, true);
        assert!((s - 180.0).abs() < 0.3, "TimeScale 10: {s}");
        let p = real_seconds_of_fade(255, 10.0, false);
        assert!(near(p, 90.0), "{p}");
        let s = real_seconds_of_fade(255, 5.0, true);
        assert!((s - 270.0).abs() < 0.3, "TimeScale 5: {s}");
        let s = real_seconds_of_fade(0, 120.0, true);
        assert!(near(s, 90.3), "TimeScale 120: {s}");
    }

    /// #5492: a TimeScale change in a stretched fade keeps its fraction; the rest goes at the new
    /// length (the record's part by game time, the 90 s by real time).
    #[test]
    fn a_timescale_change_in_a_stretched_fade_keeps_its_fraction() {
        let mut sky = fading_sky();
        sky.look.stretched = true;
        sky.advance_look(0.5);
        assert!((sky.look.fade - 0.5).abs() < 1e-5, "half of the hour at TimeScale 30: {}", sky.look.fade);
        sky.game_time_scale = Some(5.0);
        sky.advance_look(0.0);
        assert!((sky.look.fade - 0.5).abs() < 1e-5, "the change alone: {}", sky.look.fade);
        // 0.375 game hours at TimeScale 5: a tenth of it is 0.0375 hours, 27 real seconds.
        sky.advance_look(0.0375);
        assert!((sky.look.fade - 0.6).abs() < 1e-5, "{}", sky.look.fade);
    }

    /// #5492: every step of the game's fade is main's, bit for bit, whatever is drawn: the fade
    /// plus the hours over the weather's own length, or over a script's override. With the volume
    /// not drawn the drawn fade takes the same steps, to the bit; stretched, only the drawn one is
    /// slower.
    #[test]
    fn a_fade_without_the_volume_advances_as_before_bit_for_bit() {
        for (override_secs, stretched) in [(None, false), (Some(10.0f32), false), (None, true), (Some(10.0), true)] {
            let mut sky = fading_sky();
            sky.weather_visual_overrides.transition_seconds = override_secs;
            sky.look.stretched = stretched;
            let mut expected = sky.fade;
            for hours in [0.0001f32, 0.0037, 1.0 / 120.0, 0.00002, 0.031, 0.002] {
                let length = override_secs.map_or_else(|| sky.weather.transition_hours(), |secs| secs * GAME_HOURS_PER_SECOND);
                expected = (expected + hours / length).min(1.0);
                sky.advance_fade(hours);
                sky.advance_look(hours);
                assert_eq!(sky.fade.to_bits(), expected.to_bits(), "the game's: {override_secs:?} {hours}");
                if stretched && override_secs.is_none() {
                    assert!(sky.look.fade < sky.fade, "the drawn one stretched: {} against {}", sky.look.fade, sky.fade);
                } else {
                    assert_eq!(sky.look.fade.to_bits(), expected.to_bits(), "the drawn one: {override_secs:?} {hours}");
                }
            }
        }
    }

    /// #5492: a script's SetWeatherTransitionTimeOverride is taken as it asked, the volume drawn
    /// or not: 10 s is half done after 5 s.
    #[test]
    fn a_scripts_transition_time_is_not_stretched() {
        for stretched in [false, true] {
            let mut sky = fading_sky();
            sky.look.stretched = stretched;
            sky.weather_visual_overrides.transition_seconds = Some(10.0);
            assert!((sky.look_fade_length_hours() - 10.0 * GAME_HOURS_PER_SECOND).abs() < 1e-9);
            sky.advance_look(5.0 * GAME_HOURS_PER_SECOND);
            assert!((sky.look.fade - 0.5).abs() < 1e-5, "{stretched}: {}", sky.look.fade);
        }
    }

    /// #5492: the stretch turned on or off in a fade (the row switched, the volume dropped) moves
    /// nothing by itself; the fade goes on from where it stood at the new rate.
    #[test]
    fn turning_the_stretch_in_a_fade_keeps_its_fraction() {
        let mut sky = fading_sky();
        sky.advance_look(0.1);
        assert!((sky.look.fade - 0.4).abs() < 1e-5);
        sky.look.stretched = true;
        sky.advance_look(0.0);
        assert!((sky.look.fade - 0.4).abs() < 1e-5, "the turn alone: {}", sky.look.fade);
        sky.advance_look(0.1);
        assert!((sky.look.fade - 0.5).abs() < 1e-5, "a tenth of an hour of the stretched hour: {}", sky.look.fade);
        sky.look.stretched = false;
        sky.advance_look(0.025);
        assert!((sky.look.fade - 0.6).abs() < 1e-5, "back to the quarter hour's rate: {}", sky.look.fade);
    }

    /// #5492: the instant paths stay instant under the stretch: ForceWeather, and a wait longer
    /// than the stretched fade (two game hours in one step) finishes a fade under way.
    #[test]
    fn instant_changes_stay_instant_under_the_stretch() {
        let mut sky = sky_started_on_held();
        sky.set_hour(12.0, true);
        sky.look.stretched = true;
        sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() }, [None; 6], true, true);
        assert_eq!((sky.weather.form_id, sky.look.prev.is_none(), sky.look.fade), (0x1234, true, 1.0), "ForceWeather");
        let mut sky = fading_sky();
        sky.look.stretched = true;
        sky.follow_game_clock(14.0, 25.0);
        assert!(sky.look.prev.is_none(), "{}", sky.look.fade);
    }

    /// #5492: ForceWeather in a stretched drawn fade is at once on screen: to a third weather, and
    /// to the weather already fading in (whose game fade goes on, as main); both counted, so the
    /// clouds snap with the sky.
    #[test]
    fn force_weather_in_a_fade_ends_it_and_is_counted() {
        let mut sky = fading_sky();
        sky.look.stretched = true;
        sky.advance_look(0.3);
        let before = sky.instant_changes;
        sky.script_weather(Weather { form_id: 0x5678, trans_delta: Some(255), ..Default::default() }, [None; 6], true, true);
        assert_eq!((sky.weather.form_id, sky.look.prev.is_none(), sky.look.fade), (0x5678, true, 1.0), "a third weather");
        assert_eq!((sky.prev.is_none(), sky.fade), (true, 1.0), "the game's too");
        assert_eq!(sky.instant_changes, before + 1);
        let mut sky = fading_sky();
        sky.look.stretched = true;
        sky.advance_look(0.3);
        let before = sky.instant_changes;
        sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() }, [None; 6], true, true);
        assert_eq!((sky.weather.form_id, sky.look.prev.is_none(), sky.look.fade), (0x1234, true, 1.0), "the weather fading in");
        assert!(sky.prev.is_some() && sky.fade == 0.0, "the game's fade goes on, as main: {}", sky.fade);
        assert_eq!(sky.instant_changes, before + 1);
        // Not stretched: as main, ForceWeather to the weather fading in leaves the fade running.
        let mut sky = fading_sky();
        sky.advance_look(0.1);
        let before = sky.instant_changes;
        sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() }, [None; 6], true, true);
        assert!(sky.look.prev.is_some() && (sky.look.fade - 0.4).abs() < 1e-5 && sky.instant_changes == before, "not stretched: {}", sky.look.fade);
        // SetWeather (not at once) to the weather fading in changes nothing.
        let mut sky = fading_sky();
        sky.advance_look(0.1);
        sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() }, [None; 6], false, true);
        assert!(sky.look.prev.is_some() && (sky.look.fade - 0.4).abs() < 1e-5);
    }

    /// #5492: skipped time (a wait, a fast travel) moves a stretched fade at the weather's own
    /// rate: a 30-minute trip ends a quarter-hour fade, a half-minute step of play is watched.
    /// A jump of 12 hours or more keeps main's rule (sky_weather_percent_tests
    /// `same_day_12h_jump_preserves_main_jump_behaviour_without_advancing_held_fade`): a held
    /// script's fade is neither advanced nor ended by it, stretched or not.
    #[test]
    fn waits_and_trips_end_a_fade_they_outlast() {
        let mut sky = fading_sky();
        sky.look.stretched = true;
        sky.follow_game_clock(12.5, 25.0);
        assert!(sky.look.prev.is_none() && sky.prev.is_none(), "a 30-minute trip: {}", sky.look.fade);
        let mut sky = fading_sky();
        sky.look.stretched = true;
        sky.follow_game_clock(12.004, 25.0);
        sky.follow_game_clock(12.009, 25.0);
        assert!((sky.look.fade - 0.009).abs() < 5e-5, "a half-minute step of play is watched, at the stretched rate: {}", sky.look.fade);
        assert!((sky.fade - 0.036).abs() < 5e-5, "the game's at the record's: {}", sky.fade);
        let mut sky = fading_sky();
        sky.look.stretched = true;
        assert!(sky.script.is_some_and(|s| s.hold));
        let held = sky.look.fade;
        sky.follow_game_clock(3.0, 25.0);
        assert!(sky.look.prev.is_some() && sky.look.fade == held, "a 15-hour jump leaves the held fade as main does: {}", sky.look.fade);
    }

    /// #5492: the skip threshold is 6 real seconds' worth at a fast TimeScale: at 120 a step of 0.1
    /// game hours (a 3 s hitch) is watched, at the stretched rate; at 30 it is a wait.
    #[test]
    fn a_hitch_at_a_fast_timescale_is_watched() {
        assert_eq!((fade_skip_hours(30.0), fade_skip_hours(5.0), fade_skip_hours(f32::NAN)), (FADE_SKIP_HOURS, FADE_SKIP_HOURS, FADE_SKIP_HOURS));
        assert!((fade_skip_hours(120.0) - 0.2).abs() < 1e-6);
        for (scale, skipped) in [(30.0f32, true), (120.0, false)] {
            let mut sky = fading_sky();
            sky.look.stretched = true;
            sky.game_time_scale = Some(scale);
            let before = sky.look.fade;
            sky.follow_game_clock(12.1, 25.0);
            let moved = sky.look.fade - before;
            let at_own_rate = 0.1 / sky.weather.transition_hours();
            assert_eq!((moved - at_own_rate).abs() < 1e-4, skipped, "TimeScale {scale}: moved {moved}");
        }
    }

    /// #5492: one moment for the drawn rain through a stretched fade: the precipitation drawn and
    /// the rain on the water from the weather's precipitation share; with the fade not stretched
    /// exactly as before (the ripples from the start). IsRaining is the game's, main's rule: true
    /// once the game's fade, the record's length, is over, which under the stretch is before the
    /// drawn rain has begun or long after [design, #5492: the pull request author's decisions,
    /// 15 Dec 2026, after the maintainer's decision on #8079].
    #[test]
    fn the_rain_begins_at_one_moment_under_the_stretch() {
        let mut sky = sky_started_on_held();
        sky.set_hour(12.0, true);
        sky.script_weather(Weather { form_id: 0x1234, rainy: true, trans_delta: Some(255), precipitation_fade: (51, 200), ..Default::default() }, [None; 6], false, true);
        sky.advance_look(0.025);
        assert!((sky.look.fade - 0.1).abs() < 1e-5);
        assert!(!sky.raining() && !sky.look.precipitation_begun() && sky.rain_on_water(), "not stretched: as before");
        sky.look.stretched = true;
        assert!(!sky.look.precipitation_begun() && !sky.rain_on_water(), "stretched, before the 51 / 255 share");
        sky.advance_look(0.15);
        assert!(sky.look.fade > 0.2 && sky.look.precipitation_begun() && sky.rain_on_water(), "stretched, past it: {}", sky.look.fade);
        assert!(!sky.raining(), "IsRaining: the game's fade is not over");
        sky.advance_fade(0.25);
        assert!(sky.prev.is_none() && sky.raining() && sky.look.prev.is_some(), "IsRaining at the game's fade's end, the drawn one under way");
        // Begun is begun to the fade's end: the stretch ended does not turn the drawn rain back.
        sky.look.stretched = false;
        assert!(sky.rain_on_water(), "latched");
        sky.advance_look(1.0);
        assert!(sky.look.precipitation_begun() && sky.raining());
        // A new fade finds its own moment: a stretched one from the start at a share of 0 at once.
        sky.stretch_ready = true;
        sky.script_weather(Weather { form_id: 0x5678, rainy: true, trans_delta: Some(255), precipitation_fade: (0, 200), ..Default::default() }, [None; 6], false, true);
        assert!(sky.look.stretched && sky.look.precipitation_begun() && sky.rain_on_water(), "share 0: begun at the start");
        assert!(!sky.raining(), "IsRaining waits for the game's fade, as main");
        // A third weather under a drawn fade of less than one half fades from 0x1234, whose rain
        // still falls to its end share (200 / 255, `look_outgoing_rain_falls`); the new weather's
        // own has not begun.
        sky.script_weather(Weather { form_id: 0x9ABC, rainy: true, trans_delta: Some(255), precipitation_fade: (128, 200), ..Default::default() }, [None; 6], false, true);
        assert!(!sky.look.precipitation_begun(), "a new fade clears the latch");
        assert!(sky.look_outgoing_rain_falls() && sky.rain_on_water(), "the outgoing rain still falls");
        sky.advance_look(0.6);
        assert!(sky.look.precipitation_begun() && sky.rain_on_water());
        sky.script_weather(Weather { form_id: 0x1234, rainy: true, trans_delta: Some(255), precipitation_fade: (220, 200), ..Default::default() }, [None; 6], false, true);
        assert!((sky.look.fade - 0.4).abs() < 1e-4, "{}", sky.look.fade);
        assert!(!sky.look.precipitation_begun(), "turned round (fade 0.4 of a share 0.86): not begun");
        assert!(sky.look_outgoing_rain_falls() && sky.rain_on_water(), "0x9ABC's rain falls to its 200 / 255");
        // Between the outgoing rain's end (0.78) and the incoming's beginning (0.86) no rain falls
        // (`weather_fx::fade_share_on` draws none there either).
        sky.advance_look(0.42);
        assert!(!sky.rain_on_water(), "between the shares: {}", sky.look.fade);
        sky.advance_look(0.08);
        assert!(sky.look.precipitation_begun() && sky.rain_on_water(), "past 0.86: {}", sky.look.fade);
    }

    /// #5492: a script's transition time is not lengthened, so its fade keeps main's rules though
    /// the stretch was decided: IsRaining at the end, the ripples from the start, and ForceWeather
    /// to the weather fading in leaves the fade going. The sky's own rule, the override set by hand
    /// before the weather; that the play loop puts a script's override of the same pass into the
    /// sky before its weather is taken is the real chain's test
    /// (cartographer_live_tests `a_scripts_override_and_weather_in_one_pass_keep_mains_rules_in_the_play_chain`).
    #[test]
    fn a_scripts_transition_time_keeps_the_rain_as_before() {
        let mut sky = sky_started_on_held();
        sky.set_hour(12.0, true);
        sky.weather_visual_overrides.transition_seconds = Some(10.0);
        sky.stretch_ready = true;
        let rain = Weather { form_id: 0x1234, rainy: true, trans_delta: Some(255), precipitation_fade: (0, 200), ..Default::default() };
        sky.script_weather(rain.clone(), [None; 6], false, true);
        assert!(sky.look.stretched && !sky.look_lengthened());
        assert!(!sky.raining() && !sky.look.precipitation_begun() && sky.rain_on_water(), "as before");
        sky.script_weather(rain, [None; 6], true, true);
        assert!(sky.look.prev.is_some() && sky.prev.is_some(), "ForceWeather to the weather fading in: both fades go on");
    }

    /// #5492: the drawn rain (the ripples, `rain_on_water`, as the precipitation drawn) under a
    /// stretched fade turned round and cut short by ForceWeather (the sequences a run can be
    /// compared against): no turn flaps it, ForceWeather settles it at once. IsRaining is the
    /// game's (main's rule), not moved by the drawn fade.
    #[test]
    fn the_rain_through_turns_and_force_weather_under_the_stretch() {
        let clear = || Weather { form_id: HELD, trans_delta: Some(255), ..Default::default() };
        let rain = || Weather { form_id: 0x1234, rainy: true, trans_delta: Some(255), precipitation_fade: (51, 200), ..Default::default() };
        let started = || {
            let mut sky = sky_started_on_held();
            sky.set_hour(12.0, true);
            sky.stretch_ready = true;
            sky
        };
        // Clear to rain, clear asked back at two thirds: the rain begun at 0.2 falls out to the
        // turned fade's 0.78.
        let mut sky = started();
        sky.script_weather(rain(), [None; 6], false, true);
        let length = sky.look_fade_length_hours();
        sky.advance_look(0.1 * length);
        assert!(sky.look.stretched && !sky.rain_on_water(), "before 51 / 255");
        sky.advance_look(0.57 * length);
        assert!(sky.rain_on_water(), "past it: {}", sky.look.fade);
        sky.script_weather(clear(), [None; 6], false, true);
        assert!(sky.look.stretched && (sky.look.fade - 0.33).abs() < 1e-4 && sky.rain_on_water(), "turned round: the rain falls out, {}", sky.look.fade);
        sky.advance_look(0.5 * length);
        assert!(!sky.rain_on_water(), "past 200 / 255: {}", sky.look.fade);
        // Rain to clear, rain asked back half way: true throughout.
        let mut sky = started();
        sky.script_weather(rain(), [None; 6], true, true);
        sky.script_weather(clear(), [None; 6], false, true);
        assert!(sky.look.stretched && sky.rain_on_water(), "the fade's start");
        sky.advance_look(0.5 * length);
        assert!(sky.rain_on_water(), "half way, short of 200 / 255");
        sky.script_weather(rain(), [None; 6], false, true);
        assert!(sky.look.precipitation_begun() && sky.rain_on_water(), "turned round at 0.5, past 51 / 255");
        sky.advance_look(length);
        assert!(sky.look.prev.is_none() && sky.rain_on_water());
        // ForceWeather in a fade to rain, before its share: raining at once.
        let mut sky = started();
        sky.script_weather(rain(), [None; 6], false, true);
        sky.advance_look(0.1 * length);
        assert!(!sky.rain_on_water());
        sky.script_weather(rain(), [None; 6], true, true);
        assert!(sky.look.prev.is_none() && sky.rain_on_water(), "ForceWeather to the weather fading in");
        assert!(sky.prev.is_some() && !sky.raining(), "IsRaining: the game's fade goes on, as main");
        // ForceWeather to clear in a fade from rain: dry at once.
        sky.script_weather(clear(), [None; 6], false, true);
        sky.advance_look(0.1 * length);
        assert!(sky.rain_on_water(), "the outgoing rain");
        sky.script_weather(Weather { form_id: 0x5678, trans_delta: Some(255), ..Default::default() }, [None; 6], true, true);
        assert!(sky.look.prev.is_none() && !sky.rain_on_water(), "ForceWeather to a third, dry weather");
    }

    /// #5492: rain to clear under a stretched fade: the drawn rain fading out and the ripples stop
    /// together at the rainy weather's precipitation "end fade out" share; not stretched, the
    /// ripples stop from the fade's start, as before. IsRaining (the game's) is false from the
    /// fade's start either way, as main.
    #[test]
    fn the_rain_ends_at_one_moment_under_the_stretch() {
        for stretched in [false, true] {
            let mut sky = sky_started_on_held();
            sky.set_hour(12.0, true);
            sky.script_weather(Weather { form_id: 0x1234, rainy: true, trans_delta: Some(255), precipitation_fade: (0, 200), ..Default::default() }, [None; 6], true, true);
            assert!(sky.raining());
            sky.stretch_ready = stretched;
            sky.script_weather(Weather { form_id: 0x5678, trans_delta: Some(255), ..Default::default() }, [None; 6], false, true);
            assert_eq!(sky.look.stretched, stretched);
            let length = sky.look_fade_length_hours();
            sky.advance_look(0.5 * length);
            assert_eq!((sky.raining(), sky.rain_on_water()), (false, stretched), "half way (the rain to 200 / 255), stretched {stretched}");
            sky.advance_look(0.4 * length);
            assert!(!sky.raining() && !sky.rain_on_water(), "past the share: {}", sky.look.fade);
        }
    }

    /// #5492: the fade's length in the log reads as seconds at a running TimeScale (the smoke
    /// scenario's words) and never as an infinite or not-a-number count with the clock stopped.
    #[test]
    fn the_fade_length_words_hold_at_timescale_0() {
        assert_eq!(fade_length_words(1.0, 30.0), "120.0 s at TimeScale 30");
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let words = fade_length_words(1.0, scale);
            assert!(!words.contains("inf") && !words.contains(" s at") && words.contains("stopped"), "{scale}: {words}");
        }
    }

    /// #5492: a sky made again in a fade (a door, a climate change) takes over the fade's
    /// cadence, stretch, TimeScale, logged length and count of instant changes, so it logs no
    /// false turn and snaps no clouds.
    #[test]
    fn a_rebuilt_sky_carries_the_stretch() {
        let mut sky = fading_sky();
        (sky.smooth_fade, sky.look.stretched, sky.game_time_scale) = (true, true, Some(10.0));
        sky.advance_look(0.01);
        sky.instant_changes = 7;
        let logged = sky.look.length_logged;
        assert_eq!(logged, Some(sky.look_fade_length_hours()), "logged at the first step");
        let mut next = sky_started_on_held();
        next.set_hour(sky.hour, true);
        next.carry_weather_from(&sky);
        assert_eq!((next.smooth_fade, next.look.stretched, next.game_time_scale, next.instant_changes), (true, true, Some(10.0), 7));
        assert_eq!((next.look.length_logged, next.look.fade), (logged, sky.look.fade));
    }

    /// #5492: a fade that ends at once without a ForceWeather is counted as a change at once, so
    /// the clouds snap with the sky: a sky made again that does not carry the fade (the weather
    /// system's, not a script's), which also leaves no stretch on a sky not fading, and the clock
    /// set at once with the fade's target the climate's pick. A sky with no fade counts nothing.
    #[test]
    fn a_fade_ended_at_once_is_counted_and_leaves_no_stretch() {
        let region_fade = || {
            let (mut sky, mut regions) = region_test_sky();
            for point in &mut regions[0].areas[0] {
                point[0] -= 150.0;
            }
            for x in [-100.0, -25.0, 0.0] {
                sky.place_outdoors(&regions, 11, x, 150.0);
            }
            assert_eq!((sky.weather.form_id, sky.look.prev.as_ref().map(|w| w.form_id)), (4, Some(LISTED)), "a region's fade");
            assert!(sky.script.is_none() && !sky.pinned, "the weather system's, no script's");
            sky.look.stretched = true;
            sky.instant_changes = 7;
            sky
        };
        // Made again (a door, a climate change) without the fade.
        let from = region_fade();
        let mut next = sky_started_on_held();
        next.carry_weather_from(&from);
        assert!(next.look.prev.is_none() && !next.look.stretched, "the fade and its stretch stay behind");
        assert_eq!(next.instant_changes, 8, "counted: the clouds snap to the new sky");
        let mut settled = sky_started_on_held();
        settled.instant_changes = 7;
        let mut next = sky_started_on_held();
        next.carry_weather_from(&settled);
        assert_eq!(next.instant_changes, 7, "no fade to leave behind: nothing counted");
        // The clock set at once, the fade's target the pick: ended at once, counted once.
        let mut sky = region_fade();
        sky.set_hour(sky.hour, true);
        assert!(sky.look.prev.is_none() && sky.look.fade == 1.0 && sky.prev.is_none() && sky.fade == 1.0);
        assert!(!sky.look.stretched, "no stretch left");
        assert_eq!(sky.instant_changes, 8);
        sky.set_hour(sky.hour, true);
        assert_eq!(sky.instant_changes, 8, "no fade under way: nothing counted");
    }

    /// The fade's cadence follows the row and the drawn volume; whether a fade is stretched is
    /// decided when it starts, from the row and the archetype march's readiness (not the march
    /// drawn, not the amount), and kept to its end; only the row switched off ends it (#5492).
    #[test]
    fn the_stretch_is_decided_when_a_fade_starts() {
        use crate::cloud_archetypes::CloudArchetypeReady;
        use crate::graphics::{Graphics, Preset};
        use crate::volumetric_clouds::CloudVolumeShown;
        let mut held = sky_started_on_held();
        held.set_hour(12.0, true);
        let mut app = App::new();
        app.insert_resource(Graphics { volumetric_clouds: true, ..Graphics::preset(Preset::Vanilla) })
            .insert_resource(CloudVolumeShown(false))
            .insert_resource(CloudArchetypeReady(true))
            .insert_resource(held)
            .add_systems(Update, fade_cadence);
        let flags = |app: &App| {
            let s = app.world().resource::<SkyState>();
            (s.smooth_fade, s.stretch_ready, s.look.stretched)
        };
        let start_fade = |app: &mut App, id: u32| {
            app.world_mut().resource_mut::<SkyState>().script_weather(Weather { form_id: id, trans_delta: Some(255), ..Default::default() }, [None; 6], false, true);
        };
        app.update();
        assert_eq!(flags(&app), (false, true, false), "ready with no volume drawn yet (an empty cover): a fade would be stretched");
        start_fade(&mut app, 0x1234);
        assert!(app.world().resource::<SkyState>().look.stretched, "the fade takes it at its start");
        // The volume drawn or not, the archetype march not ready (the amount at the cut, the
        // cover gone): the fade keeps its stretch.
        app.world_mut().resource_mut::<CloudVolumeShown>().0 = true;
        app.update();
        assert_eq!(flags(&app), (true, true, true));
        app.world_mut().resource_mut::<CloudArchetypeReady>().0 = false;
        app.world_mut().resource_mut::<CloudVolumeShown>().0 = false;
        app.update();
        assert_eq!(flags(&app), (false, false, true), "kept to the fade's end");
        // Turned round where it stands: kept; a fade from the start takes the readiness now.
        start_fade(&mut app, HELD);
        assert!(app.world().resource::<SkyState>().look.stretched, "turned round: kept");
        start_fade(&mut app, 0x5678);
        assert!(!app.world().resource::<SkyState>().look.stretched, "a new fade with the march not ready: not stretched");
        app.world_mut().resource_mut::<CloudArchetypeReady>().0 = true;
        app.update();
        assert!(!app.world().resource::<SkyState>().look.stretched, "nor turned on in it");
        // The row switched off ends a stretch in a fade.
        start_fade(&mut app, 0x9ABC);
        assert!(app.world().resource::<SkyState>().look.stretched);
        app.world_mut().resource_mut::<Graphics>().volumetric_clouds = false;
        app.update();
        assert_eq!(flags(&app), (false, false, false), "the row off");
        let s = app.world().resource::<SkyState>();
        assert!(s.look.catch_up.is_none() && s.look.prev == s.prev && s.look.fade == s.fade, "no clock in this world: caught up with the game's at once");
        // No archetype clouds at all (not Physical lighting): never ready.
        app.world_mut().resource_mut::<Graphics>().volumetric_clouds = true;
        app.world_mut().remove_resource::<CloudArchetypeReady>();
        app.world_mut().resource_mut::<CloudVolumeShown>().0 = true;
        app.update();
        assert_eq!(flags(&app), (true, false, false), "the refined march only: smooth, not stretched");
    }

    /// The game's fade of the sky with the graphics rows on (`on`) and of the one with them off
    /// (`off`) the same to the bit, the weather and IsRaining with it; and the drawn fade of `off`
    /// the game's to the bit, nothing of it stretched (#5492).
    fn lockstep(on: &SkyState, off: &SkyState, what: &str) {
        assert_eq!(on.prev, off.prev, "{what}: the game's outgoing weather");
        assert_eq!(on.fade.to_bits(), off.fade.to_bits(), "{what}: the game's fade, {} against {}", on.fade, off.fade);
        assert_eq!((on.weather.form_id, on.raining()), (off.weather.form_id, off.raining()), "{what}: the weather and IsRaining");
        let l = &off.look;
        assert_eq!(l.prev, off.prev, "{what}: rows off, the drawn outgoing weather");
        assert_eq!(l.fade.to_bits(), off.fade.to_bits(), "{what}: rows off, the drawn fade, {} against {}", l.fade, off.fade);
        assert!(!l.stretched && !l.latched && l.fade_given == 0.0 && l.catch_up.is_none(), "{what}: rows off, nothing stretched");
    }

    /// Two skies at noon, the Volumetric clouds row on, the volume drawn and the archetype march
    /// ready in the first (so a fade is stretched), the row off in the second, each in its own world
    /// with the real `fade_cadence`.
    fn lockstep_apps() -> (App, App) {
        use crate::cloud_archetypes::CloudArchetypeReady;
        use crate::graphics::{Graphics, Preset};
        use crate::volumetric_clouds::CloudVolumeShown;
        let app = |row: bool| {
            let mut held = sky_started_on_held();
            held.set_hour(12.0, true);
            let mut app = App::new();
            app.insert_resource(Graphics { volumetric_clouds: row, ..Graphics::preset(Preset::Vanilla) })
                .insert_resource(CloudVolumeShown(row))
                .insert_resource(CloudArchetypeReady(true))
                .insert_resource(held)
                .add_systems(Update, fade_cadence);
            app.update();
            app
        };
        (app(true), app(false))
    }

    /// One event on both skies, then [`lockstep`].
    fn both(apps: &mut (App, App), what: &str, event: impl Fn(&mut SkyState)) {
        event(&mut apps.0.world_mut().resource_mut::<SkyState>());
        event(&mut apps.1.world_mut().resource_mut::<SkyState>());
        lockstep(apps.0.world().resource::<SkyState>(), apps.1.world().resource::<SkyState>(), what);
    }

    /// `n` clock readings of play on both skies, 0.003 game hours apart (smooth readings between
    /// the half-minute steps while the volume is drawn, and the steps).
    fn watch_both(apps: &mut (App, App), hour: &mut f32, days: f32, n: u32, what: &str) {
        for k in 0..n {
            *hour += 0.003;
            let h = *hour;
            both(apps, &format!("{what}, reading {k}"), |s| s.follow_game_clock(h, days));
        }
    }

    /// #5492: the drawn fade ([`Look`]) stretches, the game's does not: through SetWeather, a turn,
    /// a third weather under and over half way, a script's transition time, TimeScale changes, a
    /// hitch, a wait, a whole-day wait, ForceWeather to a third weather and to the weather fading
    /// in, the row switched off in a fade, the time-lapse clock, a release, a rebuilt sky and a
    /// pilot's restore, the game's fade with the rows on is the one with them off to the bit after
    /// every event, and with the rows off the drawn fade is the game's to the bit [design, #5492:
    /// a graphics setting does not change what scripts see, the maintainer's decision of
    /// 15 Dec 2026].
    #[test]
    fn the_look_stretches_the_game_does_not() {
        let rainy = |id: u32, share: u8| Weather { form_id: id, edid: Some(format!("W{id:X}")), rainy: true, trans_delta: Some(255), precipitation_fade: (share, 200), ..Default::default() };
        let mut apps = lockstep_apps();
        let apps = &mut apps;
        let on = |apps: &(App, App)| apps.0.world().resource::<SkyState>().clone();
        let (mut hour, mut days) = (12.0f32, 25.0f32);
        lockstep(&on(apps), apps.1.world().resource::<SkyState>(), "made");
        // SetWeather, watched: the drawn fade stretched and smooth, the game's at the record's rate
        // in half-minute steps.
        both(apps, "SetWeather", |s| s.script_weather(rainy(0xA, 51), [None; 6], false, true));
        assert!(on(apps).look.stretched, "the row on: the drawn fade stretched");
        watch_both(apps, &mut hour, days, 12, "the first fade");
        let s = on(apps);
        assert!(s.look.prev.is_some() && s.look.fade < s.fade, "the drawn fade behind the game's: {} against {}", s.look.fade, s.fade);
        // Back to the weather fading out: each fade turned round where it stands.
        both(apps, "a turn", |s| {
            let back = s.prev.clone().expect("a fade under way");
            s.script_weather(back, [None; 6], false, true);
        });
        watch_both(apps, &mut hour, days, 4, "the turned fade");
        // A third weather under half way (from the weather fading out), its rain at once.
        both(apps, "a fixture under half way", |s| {
            let prev = s.prev.clone();
            s.set_fade_both(prev, 0.3);
        });
        both(apps, "a third weather under half way", |s| s.script_weather(rainy(0xC, 0), [None; 6], false, true));
        assert!(on(apps).look.latched, "the drawn rain latched at a share of 0");
        watch_both(apps, &mut hour, days, 3, "the third weather");
        both(apps, "a fixture over half way", |s| {
            let prev = s.prev.clone();
            s.set_fade_both(prev, 0.6);
        });
        both(apps, "a third weather over half way", |s| s.script_weather(rainy(0xD, 128), [None; 6], false, true));
        watch_both(apps, &mut hour, days, 3, "the fourth weather");
        // A script's transition time, then none again.
        both(apps, "a transition time", |s| s.weather_visual_overrides.transition_seconds = Some(10.0));
        watch_both(apps, &mut hour, days, 3, "at a script's length");
        both(apps, "no transition time", |s| s.weather_visual_overrides.transition_seconds = None);
        watch_both(apps, &mut hour, days, 3, "at the weather's length");
        // TimeScale changes: 5, then 120 with a hitch of 0.1 game hours (watched), then 30.
        both(apps, "TimeScale 5", |s| s.game_time_scale = Some(5.0));
        watch_both(apps, &mut hour, days, 3, "at TimeScale 5");
        both(apps, "TimeScale 120", |s| s.game_time_scale = Some(120.0));
        hour += 0.1;
        let h = hour;
        both(apps, "a hitch at TimeScale 120", |s| s.follow_game_clock(h, days));
        both(apps, "TimeScale 30", |s| s.game_time_scale = None);
        // A wait of half an hour: skipped time ends both fades.
        hour += 0.5;
        let h = hour;
        both(apps, "a wait", |s| s.follow_game_clock(h, days));
        assert!(on(apps).prev.is_none() && on(apps).look.prev.is_none(), "the wait ended both fades");
        // A whole-day wait in a fade.
        both(apps, "a fade before a day's wait", |s| s.script_weather(rainy(0xE, 51), [None; 6], false, true));
        watch_both(apps, &mut hour, days, 2, "before the day's wait");
        days += 1.0;
        hour = apps.1.world().resource::<SkyState>().hour;
        let (h, d) = (hour, days);
        both(apps, "a whole day's wait", |s| s.follow_game_clock(h, d));
        // ForceWeather to a third weather in a fade, then to the weather fading in: the game's fade
        // goes on (main), the stretched drawn one ends, counted for the clouds.
        both(apps, "a fade before ForceWeather", |s| s.script_weather(rainy(0xF, 51), [None; 6], false, true));
        watch_both(apps, &mut hour, days, 3, "before ForceWeather");
        both(apps, "ForceWeather to a third weather", |s| s.script_weather(rainy(0x10, 51), [None; 6], true, true));
        both(apps, "a fade to force", |s| s.script_weather(rainy(0x11, 51), [None; 6], false, true));
        watch_both(apps, &mut hour, days, 3, "before ForceWeather to it");
        let counted = on(apps).instant_changes;
        both(apps, "ForceWeather to the weather fading in", |s| s.script_weather(rainy(0x11, 51), [None; 6], true, true));
        let s = on(apps);
        assert!(s.prev.is_some() && s.look.prev.is_none() && s.instant_changes == counted + 1, "the game's goes on, the drawn one ends at once");
        watch_both(apps, &mut hour, days, 3, "after ForceWeather to it");
        // A wait settles both before the next fade, so both fade from the same weather.
        hour += 0.5;
        let h = hour;
        both(apps, "a second wait", |s| s.follow_game_clock(h, days));
        // The row switched off in a stretched fade (no clock in these worlds: caught up at once),
        // and on again.
        both(apps, "a fade before the row is switched", |s| s.script_weather(rainy(0x12, 51), [None; 6], false, true));
        watch_both(apps, &mut hour, days, 3, "before the row is switched");
        let counted = on(apps).instant_changes;
        apps.0.world_mut().resource_mut::<crate::graphics::Graphics>().volumetric_clouds = false;
        apps.0.update();
        let s = on(apps);
        assert!(s.look.prev == s.prev && s.look.fade.to_bits() == s.fade.to_bits() && s.instant_changes == counted, "the row off: the drawn fade is the game's, not counted");
        lockstep(&s, apps.1.world().resource::<SkyState>(), "the row off");
        watch_both(apps, &mut hour, days, 3, "the row off");
        apps.0.world_mut().resource_mut::<crate::graphics::Graphics>().volumetric_clouds = true;
        apps.0.update();
        lockstep(&on(apps), apps.1.world().resource::<SkyState>(), "the row back");
        // The time-lapse clock (`update_sky`) in a fade.
        both(apps, "a fade under the time-lapse", |s| {
            s.script_weather(rainy(0x13, 51), [None; 6], false, true);
            s.time_scale = 0.01;
        });
        for k in 0..5 {
            both(apps, &format!("time-lapse {k}"), |s| s.time_lapse_step(0.1));
        }
        both(apps, "the time-lapse stopped", |s| s.time_scale = 0.0);
        hour = apps.1.world().resource::<SkyState>().hour;
        // A release: the climate's pick fades in.
        both(apps, "a release", SkyState::release_script_weather);
        watch_both(apps, &mut hour, days, 3, "after the release");
        // A sky made again in a fade (a door), and a pilot's restore of it.
        both(apps, "a fade before the sky is made again", |s| s.script_weather(rainy(0x14, 51), [None; 6], false, true));
        watch_both(apps, &mut hour, days, 4, "before the sky is made again");
        let rebuild = |app: &mut App| {
            let live = app.world().resource::<SkyState>().clone();
            let mut rebuilt = sky_started_on_held();
            rebuilt.set_hour(live.hour, true);
            rebuilt.carry_weather_from(&live);
            assert_eq!((&rebuilt.look.prev, rebuilt.look.fade.to_bits()), (&live.look.prev, live.look.fade.to_bits()), "the drawn fade carried");
            app.insert_resource(rebuilt);
            live
        };
        let (live_on, live_off) = (rebuild(&mut apps.0), rebuild(&mut apps.1));
        lockstep(&on(apps), apps.1.world().resource::<SkyState>(), "the sky made again");
        assert!(apps.1.world().resource::<SkyState>().prev.is_some(), "the fade carried");
        watch_both(apps, &mut hour, days, 4, "the sky made again");
        apps.0.world_mut().resource_mut::<SkyState>().restore_pilot_start(&live_on, None);
        apps.1.world_mut().resource_mut::<SkyState>().restore_pilot_start(&live_off, None);
        lockstep(&on(apps), apps.1.world().resource::<SkyState>(), "a pilot's restore");
        watch_both(apps, &mut hour, days, 2, "after a pilot's restore");
    }

    /// #5492: the Volumetric clouds row switched off in a stretched fade: the drawn fade eases to
    /// the game's over a second ([`LOOK_CATCH_UP_SECS`]), rising every frame and never past it,
    /// not snapped and not counted as a change at once; then it is the game's to the bit. With the
    /// game's fade under way (the same outgoing weather) and with it over [design, #5492: the pull
    /// request author's decisions, 15 Dec 2026, after the maintainer's decision on #8079].
    #[test]
    fn the_row_off_eases_the_drawn_fade_to_the_games_in_a_second() {
        for game_over in [false, true] {
            let (mut app, _) = lockstep_apps();
            app.insert_resource(Time::<()>::default());
            {
                let mut sky = app.world_mut().resource_mut::<SkyState>();
                sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() }, [None; 6], false, true);
                // Half-minute steps of play: 0.099 game hours (the game's fade 0.4, the drawn one
                // 0.1) or 0.297 (the game's over).
                for k in 1..=if game_over { 33 } else { 11 } {
                    sky.follow_game_clock(12.0 + 0.009 * k as f32, 25.0);
                }
                assert!(sky.look.stretched && sky.look.prev.is_some() && sky.look.fade < 0.35, "{}", sky.look.fade);
                assert_eq!(sky.prev.is_none(), game_over, "{}", sky.fade);
            }
            let (counted, target) = {
                let s = app.world().resource::<SkyState>();
                (s.instant_changes, if game_over { 1.0 } else { s.fade })
            };
            let mut last = app.world().resource::<SkyState>().look.fade;
            app.world_mut().resource_mut::<crate::graphics::Graphics>().volumetric_clouds = false;
            for frame in 0..4 {
                app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(250));
                app.update();
                let s = app.world().resource::<SkyState>();
                assert_eq!(s.instant_changes, counted, "not counted as a change at once");
                if frame < 3 {
                    assert!(s.look.catch_up.is_some() && s.look.fade > last && s.look.fade < target, "frame {frame}: eases, {last} to {}", s.look.fade);
                    last = s.look.fade;
                } else {
                    assert!(s.look.catch_up.is_none() && s.look.prev == s.prev && s.look.fade.to_bits() == s.fade.to_bits(), "a second on: the game's, {} against {}", s.look.fade, s.fade);
                }
            }
        }
    }

    /// A row-on sky of [`lockstep_apps`] with `Time`, in a stretched fade to 0x1234 that `steps`
    /// half-minute steps of 0.009 game hours have moved (the game's fade 0.036 a step, the drawn
    /// one 0.009).
    fn stretched_app(steps: u32) -> App {
        let (mut app, _) = lockstep_apps();
        app.insert_resource(Time::<()>::default());
        let mut sky = app.world_mut().resource_mut::<SkyState>();
        sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() }, [None; 6], false, true);
        for k in 1..=steps {
            sky.follow_game_clock(12.0 + 0.009 * k as f32, 25.0);
        }
        assert!(sky.look.stretched && sky.look.prev.is_some());
        app
    }

    /// Switch the row of `app` and run `frames` frames of `secs` real seconds each.
    fn row_frames(app: &mut App, row: bool, frames: u32, secs: f32) {
        app.world_mut().resource_mut::<crate::graphics::Graphics>().volumetric_clouds = row;
        for _ in 0..frames {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(secs));
            app.update();
        }
    }

    /// #5492: a drawn fade ended at once (ForceWeather to the weather fading in under the stretch)
    /// keeps no stretch, so the row switched off later eases nothing back towards the game's fade;
    /// a settled drawn fade (its stretched fade over) arms no ease and marks nothing changed.
    #[test]
    fn the_row_off_eases_nothing_once_the_drawn_fade_is_over() {
        let mut app = stretched_app(5);
        app.world_mut().resource_mut::<SkyState>().script_weather(Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() }, [None; 6], true, true);
        {
            let s = app.world().resource::<SkyState>();
            assert!(s.look.prev.is_none() && !s.look.stretched && s.prev.is_some(), "the drawn fade ended, the game's goes on");
        }
        row_frames(&mut app, false, 3, 0.25);
        let s = app.world().resource::<SkyState>();
        assert!(s.look.catch_up.is_none() && s.look.prev.is_none() && s.look.fade == 1.0, "settled, not eased back");
        // A stretched fade over by itself: the row off arms nothing.
        let mut app = stretched_app(5);
        app.world_mut().resource_mut::<SkyState>().follow_game_clock(13.5, 25.0);
        {
            let mut s = app.world_mut().resource_mut::<SkyState>();
            assert!(s.look.prev.is_none() && s.prev.is_none() && s.look.stretched, "both over, the stretch kept for the clouds' tail");
            s.changed = false;
        }
        row_frames(&mut app, false, 1, 0.25);
        let s = app.world().resource::<SkyState>();
        assert!(s.look.catch_up.is_none() && !s.look.stretched && !s.changed, "no ease, nothing changed");
    }

    /// #5492: in the second the drawn fade eases to the game's, a weather change, a skip (a wait)
    /// and the row back on end the ease: the change and the skip with the drawn fade taking the
    /// game's first (so with the row off the two stay the same), the row on where it stands.
    #[test]
    fn a_change_a_skip_or_the_row_on_ends_the_ease() {
        let eased = || {
            let mut app = stretched_app(5);
            row_frames(&mut app, false, 1, 0.25);
            let s = app.world().resource::<SkyState>();
            assert!(s.look.catch_up.is_some() && s.look.fade < s.fade, "easing");
            app
        };
        let same = |app: &App, what: &str| {
            let s = app.world().resource::<SkyState>();
            assert!(s.look.catch_up.is_none() && s.look.prev == s.prev && s.look.fade.to_bits() == s.fade.to_bits(), "{what}: the game's fade, {} against {}", s.look.fade, s.fade);
        };
        let mut app = eased();
        app.world_mut().resource_mut::<SkyState>().script_weather(Weather { form_id: 0x5678, trans_delta: Some(255), ..Default::default() }, [None; 6], false, true);
        same(&app, "a change");
        let mut app = eased();
        app.world_mut().resource_mut::<SkyState>().follow_game_clock(12.2, 25.0);
        same(&app, "a skip");
        let mut app = eased();
        let before = app.world().resource::<SkyState>().look.fade;
        row_frames(&mut app, true, 1, 0.25);
        let s = app.world().resource::<SkyState>();
        assert!(s.look.catch_up.is_none() && s.look.fade == before && s.look.fade < s.fade, "the row on: where it stands");
    }

    /// #5492: the row off, on and off again in a stretched fade, with `Time` running between the
    /// switches and with it standing still (as in a pause menu): the second switch off eases the
    /// drawn fade to the game's again, and a second later the two are the same to the bit.
    #[test]
    fn the_row_off_on_off_still_eases_the_drawn_fade() {
        for between in [0.25f32, 0.0] {
            let mut app = stretched_app(5);
            row_frames(&mut app, false, 1, between);
            row_frames(&mut app, true, 1, between);
            {
                let s = app.world().resource::<SkyState>();
                assert!(s.look.catch_up.is_none() && !s.look.stretched && s.look.fade < s.fade, "{between}: the row on, behind the game's");
            }
            row_frames(&mut app, false, 1, between);
            assert!(app.world().resource::<SkyState>().look.catch_up.is_some(), "{between}: off again, easing");
            row_frames(&mut app, false, 4, 0.25);
            let s = app.world().resource::<SkyState>();
            assert!(s.look.catch_up.is_none() && s.look.prev == s.prev && s.look.fade.to_bits() == s.fade.to_bits(), "{between}: the game's, {} against {}", s.look.fade, s.fade);
        }
    }

    /// #5492: whether the clock's step is a skip is the step's own length, not what smooth
    /// readings left of it: a step of 0.052 game hours after 0.008 given smoothly is skipped
    /// (record's rate), though only 0.044 is left to give.
    #[test]
    fn a_skip_after_smooth_readings_is_the_steps_own_length() {
        let mut sky = fading_sky();
        (sky.smooth_fade, sky.look.stretched) = (true, true);
        sky.follow_game_clock(12.008, 25.0);
        assert!((sky.look.fade - 0.008).abs() < 1e-5, "smooth, stretched: {}", sky.look.fade);
        sky.follow_game_clock(12.052, 25.0);
        assert!(0.052 >= fade_skip_hours(30.0) && 0.044 < fade_skip_hours(30.0));
        assert!((sky.look.fade - (0.008 + 0.044 / 0.25)).abs() < 1e-4, "the rest at the record's rate: {}", sky.look.fade);
        assert!((sky.fade - 0.052 / 0.25).abs() < 1e-4, "the game's: {}", sky.fade);
    }

    /// #5492: the drawn fade's ease to the game's when they fade from different weathers (a third
    /// weather taken in a stretched fade, each fade by its own fraction) has no way without a jump:
    /// the ease is dropped and the drawn fade goes on by itself at the weather's own rate (an open
    /// case, listed as a known limit).
    #[test]
    fn the_row_off_with_different_outgoing_weathers_leaves_the_drawn_fade_on_its_own() {
        let (mut app, _) = lockstep_apps();
        app.insert_resource(Time::<()>::default());
        {
            let mut sky = app.world_mut().resource_mut::<SkyState>();
            sky.script_weather(Weather { form_id: 0x1234, trans_delta: Some(255), ..Default::default() }, [None; 6], false, true);
            for k in 1..=17 {
                sky.follow_game_clock(12.0 + 0.009 * k as f32, 25.0);
            }
            // The game's at 0.61 takes the weather shown as its outgoing one, the drawn one at 0.15
            // keeps the weather fading out.
            sky.script_weather(Weather { form_id: 0x5678, trans_delta: Some(255), ..Default::default() }, [None; 6], false, true);
            assert_eq!((sky.prev.as_ref().map(|p| p.form_id), sky.look.prev.as_ref().map(|p| p.form_id)), (Some(0x1234), Some(HELD)));
        }
        app.world_mut().resource_mut::<crate::graphics::Graphics>().volumetric_clouds = false;
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(250));
        app.update();
        let s = app.world().resource::<SkyState>();
        assert!(s.look.catch_up.is_none() && !s.look.stretched && s.look.prev.as_ref().map(|p| p.form_id) == Some(HELD), "on its own");
    }

    #[test]
    fn a_smooth_weather_fade_follows_each_clock_interval_once() {
        let mut sky = fading_sky();
        sky.smooth_fade = true;
        // The game's fade takes the half-minute steps alone, as with the volume off (#5492).
        for (offset, stepped) in [(0.002, 0.0), (0.004, 0.0), (0.004, 0.0), (0.009, 0.009), (0.011, 0.009)] {
            sky.follow_game_clock(12.0 + offset, 25.0);
            assert!((sky.look.fade - offset / 0.25).abs() < 1e-5);
            assert!((sky.fade - stepped / 0.25).abs() < 5e-5, "the game's at {offset}: {}", sky.fade);
        }
    }

    /// Without the volume a fade moves with the half-minute steps alone, by the whole step, and
    /// the readings between them change nothing the sky draws.
    #[test]
    fn a_weather_fade_moves_with_the_half_minute_steps() {
        let mut sky = fading_sky();
        sky.changed = false;
        // What the fade is after each reading: only a step of a half game minute moves it.
        for (offset, faded) in [(0.002, 0.0), (0.004, 0.0), (0.009, 0.009), (0.011, 0.009), (0.0175, 0.0175)] {
            let before = sky.fade;
            sky.follow_game_clock(12.0 + offset, 25.0);
            assert!((sky.fade - faded / 0.25).abs() < 5e-5, "{offset}: {}", sky.fade);
            assert_eq!(sky.look.fade.to_bits(), sky.fade.to_bits(), "the drawn fade the same, the volume off");
            assert_eq!(std::mem::take(&mut sky.changed), sky.fade != before, "{offset}");
        }
    }

    /// The volume switched on or off between two steps: the switch moves nothing, and the next
    /// step gives the drawn fade exactly the time it has not had.
    #[test]
    fn switching_the_volume_in_a_fade_neither_jumps_nor_loses_time() {
        // On in the middle of a step: smooth from here, the time before it paid at the step.
        let mut sky = fading_sky();
        sky.follow_game_clock(12.004, 25.0);
        assert_eq!(sky.look.fade, 0.0);
        sky.smooth_fade = true;
        sky.follow_game_clock(12.004, 25.0);
        assert_eq!(sky.look.fade, 0.0);
        sky.follow_game_clock(12.006, 25.0);
        assert!((sky.look.fade - 0.002 / 0.25).abs() < 5e-5, "{}", sky.look.fade);
        sky.follow_game_clock(12.009, 25.0);
        assert!((sky.look.fade - 0.009 / 0.25).abs() < 5e-5, "{}", sky.look.fade);
        // Off in the middle of a step: it holds, and the step does not count the smooth part twice.
        sky.follow_game_clock(12.012, 25.0);
        let held = sky.look.fade;
        assert!((held - 0.012 / 0.25).abs() < 5e-5, "{held}");
        sky.smooth_fade = false;
        sky.follow_game_clock(12.015, 25.0);
        assert_eq!(sky.look.fade, held);
        sky.follow_game_clock(12.018, 25.0);
        assert!((sky.look.fade - 0.018 / 0.25).abs() < 5e-5, "{}", sky.look.fade);
    }

    /// A sky made by a worldspace door in the middle of a step takes over the last clock reading
    /// and what the drawn fade was given of the step: read again at the same hour the fade stays,
    /// and the step gives it the rest once, whether all or only a part of the step was given before.
    #[test]
    fn a_door_in_a_step_counts_no_time_of_a_fade_twice() {
        for smooth_from_the_start in [true, false] {
            let mut sky = fading_sky();
            sky.smooth_fade = smooth_from_the_start;
            sky.follow_game_clock(12.004, 25.0);
            sky.smooth_fade = true;
            sky.follow_game_clock(12.006, 25.0);
            let given = if smooth_from_the_start { 0.006 } else { 0.002 };
            assert!((sky.look.fade - given / 0.25).abs() < 5e-5, "{}", sky.look.fade);
            let mut next = sky_started_on_held();
            next.set_hour(sky.hour, true);
            next.carry_weather_from(&sky);
            next.smooth_fade = true;
            next.follow_game_clock(12.006, 25.0);
            assert!((next.look.fade - given / 0.25).abs() < 5e-5, "the same reading again: {}", next.look.fade);
            next.follow_game_clock(12.007, 25.0);
            assert!((next.look.fade - (given + 0.001) / 0.25).abs() < 5e-5, "{}", next.look.fade);
            next.follow_game_clock(12.009, 25.0);
            assert!((next.look.fade - 0.009 / 0.25).abs() < 5e-5, "the step pays the rest: {}", next.look.fade);
        }
    }

    /// The row switched off: `CloudVolumeShown` still says drawn when the clock is read in that
    /// frame (it is written in `PostUpdate`), and the reading moves no fade all the same.
    #[test]
    fn the_fade_is_smooth_no_more_in_the_frame_the_row_goes_off() {
        use crate::graphics::{Graphics, Preset};
        use crate::volumetric_clouds::CloudVolumeShown;
        #[derive(Resource)]
        struct Clock(f32);
        let mut app = App::new();
        app.insert_resource(Graphics { volumetric_clouds: true, ..Graphics::preset(Preset::Vanilla) })
            .insert_resource(CloudVolumeShown(true))
            .insert_resource(fading_sky())
            .insert_resource(Clock(12.002))
            .add_systems(Update, (fade_cadence, |mut sky: ResMut<SkyState>, clock: Res<Clock>| sky.follow_game_clock(clock.0, 25.0)).chain())
            // As `show_volume` and the rest of the volume leave it at the frame's end.
            .add_systems(PostUpdate, |g: Res<Graphics>, mut shown: ResMut<CloudVolumeShown>| shown.0 = g.volumetric_clouds);
        // The drawn fade's cadence (the game's takes the steps alone, #5492).
        let fade = |app: &App| app.world().resource::<SkyState>().look.fade;
        app.update();
        assert!((fade(&app) - 0.002 / 0.25).abs() < 5e-5, "on and drawn: every reading");
        app.world_mut().resource_mut::<Graphics>().volumetric_clouds = false;
        app.world_mut().resource_mut::<Clock>().0 = 12.004;
        assert!(app.world().resource::<CloudVolumeShown>().0, "last frame's");
        app.update();
        assert!((fade(&app) - 0.002 / 0.25).abs() < 5e-5, "off: {}", fade(&app));
        app.world_mut().resource_mut::<Clock>().0 = 12.009;
        app.update();
        assert!((fade(&app) - 0.009 / 0.25).abs() < 5e-5, "the step gives the rest");
        // On again and not drawn yet: the steps alone.
        app.world_mut().resource_mut::<Graphics>().volumetric_clouds = true;
        app.world_mut().resource_mut::<Clock>().0 = 12.011;
        app.update();
        assert!((fade(&app) - 0.009 / 0.25).abs() < 5e-5);
        // The game's chain asks before it reads the clock (`sky_follows_game`), and before a
        // script's weather starts a fade (`script_weather`), so that fade takes this frame's row.
        let chain = include_str!("main.rs").lines().find(|l| l.contains(".chain().before(codemod_weather::sync_and_fold)")).expect("the play chain");
        let at = |name: &str| chain.find(name).unwrap_or_else(|| panic!("{name} in the play chain: {chain}"));
        assert!(at("sky::fade_cadence") < at("script_weather") && at("sky::fade_cadence") < at("sky_follows_game"), "{chain}");
    }

    #[test]
    fn the_sun_light_follows_the_clock_between_the_skys_steps() {
        let mut sky = sky_started_on_held();
        sky.set_hour(12.0, true);
        assert_eq!(sky.sun_light_hour(), 12.0);
        // Less than the sky's half-minute step: the sky holds, the sun light moves.
        let a_little = 12.0 + 1.0 / 600.0;
        sky.follow_game_clock(a_little, 25.0);
        assert_eq!((sky.hour, sky.sun_light_hour()), (12.0, a_little));
        // A whole step: both at the clock.
        let a_step = 12.0 + 1.0 / 100.0;
        sky.follow_game_clock(a_step, 25.0);
        assert_eq!((sky.hour, sky.sun_light_hour()), (a_step, a_step));
        // An hour set another way wins over the last clock reading.
        sky.follow_game_clock(a_step + 1.0 / 600.0, 25.0);
        sky.set_hour(18.0, true);
        assert_eq!(sky.sun_light_hour(), 18.0);
    }

    fn saved_held() -> serde_json::Value {
        serde_json::json!({"weather": format!("W{HELD}"), "held": true, "rng": "123"})
    }

    #[test]
    fn held_weather_survives_sky_replacement_and_releases_to_the_new_climate() {
        let mut from = sky_started_on_held();
        from.place(Some(None), false);
        from.rolls = 41;
        from.script_weather(Weather { form_id: HELD, ..Default::default() }, [None; 6], true, true);
        let mut to = sky_started_on_held();
        to.climate.form_id = 100;
        to.resume = None;
        to.weather = to.choices[0].weather.clone();

        to.carry_weather_from(&from);
        assert_eq!((to.weather.form_id, to.climate.form_id), (HELD, 100));
        assert_eq!(to.script.unwrap().roll, to.rolls);
        assert!(to.script.unwrap().hold);
        assert!(!to.pinned);
        to.place(Some(None), false);
        assert_eq!((to.weather.form_id, to.pick), (HELD, LISTED));
        // The release hands the sky back to the destination's pick at once (#6097).
        to.release_script_weather();
        assert_eq!(to.weather.form_id, LISTED);
        assert!(to.script.is_none());
        to.set_live_global(GATE, 1.0);
        assert_eq!(to.weather.form_id, GATED);
    }

    /// #6097: Lonesome Road's finale forces its weather without the override flag; one not
    /// held stays behind at a door into another climate, while in the same climate it goes
    /// on until the next roll.
    #[test]
    fn a_script_weather_not_held_stays_behind_in_another_climate() {
        let mut from = sky_started_on_held();
        from.place(Some(None), false);
        from.script_weather(Weather { form_id: HELD, ..Default::default() }, [None; 6], true, false);
        let mut to = sky_started_on_held();
        to.climate.form_id = 100;
        to.resume = None;
        to.weather = to.choices[0].weather.clone();
        to.carry_weather_from(&from);
        assert!(to.script.is_none());
        to.place(Some(None), false);
        assert_eq!(to.weather.form_id, LISTED);

        let mut same = sky_started_on_held();
        same.resume = None;
        same.weather = same.choices[0].weather.clone();
        same.carry_weather_from(&from);
        assert_eq!(same.weather.form_id, HELD);
        assert!(same.script.is_some_and(|sw| !sw.hold));
    }

    /// #6097: a release leaves a script's weather that was never held (the original kept
    /// it 2.3 game hours after the release, capture o36f_weather2_6097); the next roll,
    /// entering another region, ends it.
    #[test]
    fn a_release_leaves_a_script_weather_not_held_until_the_next_roll() {
        let mut sky = sky_started_on_held();
        sky.place(Some(None), false);
        assert_eq!(sky.weather.form_id, LISTED);
        sky.script_weather(Weather { form_id: HELD, ..Default::default() }, [None; 6], true, false);
        assert_eq!(sky.weather.form_id, HELD);
        sky.follow_game_clock(14.0, 25.0);
        assert_eq!(sky.weather.form_id, HELD, "no volatility: nothing rolls it away");
        sky.release_script_weather();
        assert!(sky.script.is_some_and(|sw| !sw.hold));
        assert_eq!(sky.weather.form_id, HELD, "the release leaves it");
        sky.set_live_global(GATE, 1.0);
        assert!(sky.script.is_none(), "a roll ends it");
        assert_eq!(sky.weather.form_id, GATED);
    }

    /// #6097: a game saved with another climate's forced weather on screen (not held)
    /// loads on the climate's own weather.
    #[test]
    fn a_saved_weather_not_held_and_not_in_the_lists_gives_way_on_load() {
        let mut sky = sky_started_on_held();
        sky.restore_saved(&serde_json::json!({"weather": "NVDLC04WastelandClear", "held": false, "rng": "123"}));
        sky.place(Some(None), false);
        assert_eq!(sky.weather.form_id, LISTED);
        assert!(sky.script.is_none());
    }

    #[test]
    fn held_weather_carries_its_fade_and_both_weathers_adapters() {
        let mut from = sky_started_on_held();
        from.place(Some(None), false);
        let old_adapters = [Some(Adapter { tint: Some(([0.1, 0.2, 0.3], 0.4)), ..Default::default() }); 6];
        let held_adapters = [Some(Adapter { tint: Some(([0.5, 0.6, 0.7], 0.8)), ..Default::default() }); 6];
        from.adapters.insert(LISTED, old_adapters);
        from.script_weather(Weather { form_id: HELD, ..Default::default() }, held_adapters, false, true);
        from.fade = 0.375;
        let mut to = sky_started_on_held();
        to.adapters.clear();

        to.carry_weather_from(&from);
        to.place(Some(None), false);
        assert_eq!((to.weather.form_id, to.prev.as_ref().unwrap().form_id, to.fade), (HELD, LISTED, 0.375));
        assert_eq!(to.adapters.get(&HELD), Some(&held_adapters));
        assert_eq!(to.adapters.get(&LISTED), Some(&old_adapters));
        to.script_weather(Weather { form_id: GATED, ..Default::default() }, [None; 6], true, false);
        assert_eq!(to.weather.form_id, GATED);
        assert!(!to.script.unwrap().hold);
        assert!(to.prev.is_none());
    }

    #[test]
    fn natural_weather_does_not_gain_an_override_on_sky_replacement() {
        let mut from = sky_started_on_held();
        from.place(Some(None), false);
        let mut to = sky_started_on_held();
        to.weather = to.choices[1].weather.clone();
        to.resume = None;
        to.carry_weather_from(&from);
        assert_eq!(to.weather.form_id, GATED);
        assert!(to.script.is_none());
        assert!(!to.pinned);
        assert!(to.resume.is_none());
        to.place(Some(None), false);
        assert_eq!(to.weather.form_id, LISTED);

        // [design: worldspace.rs::script_sky] A climate rebuild's own start weather
        // remains resumable when there is no override to carry.
        let mut climate = sky_started_on_held();
        climate.weather = climate.choices[0].weather.clone();
        climate.resume = Some(LISTED);
        climate.carry_weather_from(&from);
        assert_eq!(climate.resume, Some(LISTED));
        climate.place(Some(None), false);
        assert_eq!((climate.weather.form_id, climate.rolls), (LISTED, 0));
    }

    #[test]
    fn a_command_line_pin_and_resume_survive_sky_replacement() {
        let mut from = sky_started_on_held();
        from.pinned = true;
        let mut to = sky_started_on_held();
        to.weather = to.choices[0].weather.clone();
        to.resume = None;
        to.carry_weather_from(&from);
        assert!(to.pinned);
        assert_eq!(to.resume, Some(HELD));
        assert!(to.script.is_none());
        to.place(Some(None), false);
        assert_eq!(to.weather.form_id, HELD);
    }

    #[test]
    fn a_held_weather_saved_after_sky_replacement_loads_held() {
        let mut from = sky_started_on_held();
        from.script_weather(from.weather.clone(), [None; 6], true, true);
        let mut to = sky_started_on_held();
        to.resume = None;
        to.weather = to.choices[0].weather.clone();
        to.carry_weather_from(&from);
        to.place(Some(None), false);

        let mut world = World::new();
        world.insert_resource(to);
        let saved = (SAVE_HOOK.save)(&world).unwrap();
        assert_eq!(saved["held"], true);
        assert_eq!(saved["weather"], format!("W{HELD}"));
        let saved: serde_json::Value = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        let mut loaded = sky_started_on_held();
        loaded.restore_saved(&saved);
        loaded.place(Some(None), false);
        loaded.set_live_global(GATE, 1.0);
        assert_eq!(loaded.weather.form_id, HELD);
        assert!(loaded.script.unwrap().hold);
        loaded.release_script_weather();
        loaded.set_live_global(GATE, 0.0);
        assert_eq!(loaded.weather.form_id, LISTED);
    }

    #[test]
    fn pilot_batch_restores_saved_weather_after_a_chains_weather_change() {
        let start = sky_started_on_held();
        let saved = saved_held();
        let mut cold = start.clone();
        cold.restore_saved(&saved);
        cold.place(Some(None), false);

        let mut reused = cold.clone();
        let other = reused.choices[0].weather.clone();
        reused.script_weather(other, [None; 6], true, false);
        reused.rng = 456;
        reused.grade = false;
        assert_ne!(reused.weather.form_id, cold.weather.form_id);

        let counted = reused.instant_changes;
        reused.restore_pilot_start(&start, Some(&saved));
        assert_eq!(reused.instant_changes, counted.wrapping_add(1), "counted as a change at once: the clouds snap to the restored sky (#5492)");
        reused.place(Some(None), false);
        assert_eq!(reused.weather.form_id, cold.weather.form_id);
        assert_eq!(reused.rng, cold.rng);
        assert_eq!(reused.rolls, cold.rolls);
        assert!(reused.script.unwrap().hold);
        assert!(reused.prev.is_none());
        assert!(!reused.grade);

        // An unheld save must also clear a scripted hold from the previous chain.
        let other = reused.choices[0].weather.clone();
        reused.script_weather(other, [None; 6], true, true);
        let mut unheld = saved;
        unheld["held"] = serde_json::Value::Bool(false);
        reused.restore_pilot_start(&start, Some(&unheld));
        assert_eq!(reused.weather.form_id, cold.weather.form_id);
        assert!(reused.script.is_none());
    }

    #[test]
    fn a_saved_hold_outlasts_the_first_look_and_what_follows() {
        let mut sky = sky_started_on_held();
        sky.restore_saved(&saved_held());
        sky.place(Some(None), false);
        // The climate still rolls under the hold; what it picks waits for a release.
        assert_eq!((sky.weather.form_id, sky.rolls, sky.pick), (HELD, 1, LISTED));
        let mut rng = 123;
        next_unit(&mut rng);
        assert_eq!(sky.rng, rng, "the roll comes from the saved random state");
        sky.follow_game_clock(12.0 + 1.0 / 60.0, 25.0);
        assert_eq!(sky.weather.form_id, HELD);
        sky.set_live_global(GATE, 1.0);
        assert_eq!((sky.weather.form_id, sky.rolls, sky.pick), (HELD, 2, GATED));
        assert!(sky.prev.is_none());
    }

    #[test]
    fn a_release_after_the_load_stands_and_the_next_roll_takes_over() {
        let mut sky = sky_started_on_held();
        sky.restore_saved(&saved_held());
        sky.place(Some(None), false);
        // A load script releases it before the engine's part of the save is put back.
        sky.release_script_weather();
        assert_eq!(sky.weather.form_id, LISTED, "the climate's pick at once (#6097)");
        let rng = sky.rng;
        let mut world = World::new();
        world.insert_resource(sky);
        (SAVE_HOOK.load)(&mut world, &saved_held());
        let mut sky = world.remove_resource::<SkyState>().unwrap();
        assert_eq!(sky.rng, rng, "the hook does not put the random state back");
        sky.set_live_global(GATE, 1.0);
        assert_eq!(sky.weather.form_id, GATED, "the hook did not hold it again");
        assert!(sky.script.is_none());
    }

    #[test]
    fn only_the_saved_held_weather_is_held() {
        // Not held in the save, and held in a save whose weather the sky could not start
        // on: the first look's roll shows.
        for saved in [serde_json::json!({"weather": format!("W{HELD}"), "held": false}), serde_json::json!({"weather": "Gone", "held": true})] {
            let mut sky = sky_started_on_held();
            sky.restore_saved(&saved);
            sky.place(Some(None), false);
            assert_eq!(sky.weather.form_id, LISTED, "{saved}");
            assert!(sky.script.is_none());
        }
    }

    #[test]
    fn a_new_dome_is_coloured_even_when_the_sky_colours_stay() {
        // #1395: on a worldspace change the colours were recorded against the old dome in
        // the frame before the new one spawned; the new one kept its raw weights.
        let colours = [0.2, 0.4, 0.5, 0.5, 0.6, 0.6, 0.6, 0.7, 0.7];
        let (old, new) = (AssetId::<Mesh>::from(bevy::asset::uuid::Uuid::from_u128(1)), AssetId::<Mesh>::from(bevy::asset::uuid::Uuid::from_u128(2)));
        assert!(dome_needs_colour(None, old, colours));
        assert!(!dome_needs_colour(Some((old, colours)), old, colours));
        assert!(dome_needs_colour(Some((old, colours)), new, colours));
        let mut moved = colours;
        moved[0] += 0.01;
        assert!(dome_needs_colour(Some((old, colours)), old, moved));
    }

    #[test]
    fn a_caster_counts_only_near_the_slice_outline() {
        // A diamond with a point inside it; the hull keeps the four corners.
        let outline = hull([Vec2::new(0.0, -10.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), Vec2::new(-10.0, 0.0), Vec2::new(1.0, 1.0)]);
        assert_eq!(outline.len(), 4);
        // Inside, and touching an edge.
        assert!(overlaps(&outline, Vec2::ZERO, Vec2::splat(1.0)));
        assert!(overlaps(&outline, Vec2::new(6.0, 6.0), Vec2::splat(1.0)));
        // In the diamond's bounding square but past its edge: Bevy would draw it, nothing
        // in the slice is under it.
        assert!(!overlaps(&outline, Vec2::new(8.0, 8.0), Vec2::splat(1.0)));
        // The same with the margin added to its reach.
        assert!(overlaps(&outline, Vec2::new(8.0, 8.0), Vec2::splat(1.0 + 5.0)));
    }

    #[test]
    fn cascade_reaches_further_toward_the_light() {
        // A light shining straight down; a box 100 units deep whose near plane is at y = 50.
        let range = 100.0;
        let near_y = 50.0;
        let clip_from_cascade = Mat4::from_cols(Vec4::new(0.01, 0.0, 0.0, 0.0), Vec4::new(0.0, 0.01, 0.0, 0.0), Vec4::new(0.0, 0.0, 1.0 / range, 0.0), Vec4::new(0.0, 0.0, 1.0, 1.0));
        // Light space: z points up toward the light, origin on the near plane.
        let cascade_from_world = Mat4::from_cols(Vec4::X, Vec4::new(0.0, 0.0, 1.0, 0.0), Vec4::new(0.0, -1.0, 0.0, 0.0), Vec4::new(0.0, 0.0, -near_y, 1.0));
        let mut cascade = bevy::light::cascade::Cascade {
            world_from_cascade: cascade_from_world.inverse(),
            clip_from_cascade,
            clip_from_world: clip_from_cascade * cascade_from_world,
            texel_size: 1.0,
        };
        let depth = |c: &bevy::light::cascade::Cascade, y: f32| c.clip_from_world.project_point3(Vec3::new(3.0, y, 4.0)).z;
        assert!((depth(&cascade, near_y) - 1.0).abs() < 1e-6);
        assert!(depth(&cascade, near_y - range).abs() < 1e-6);
        reach_toward_light(&mut cascade, 200.0);
        // The far plane stays, the near plane moves 200 units toward the light.
        assert!(depth(&cascade, near_y - range).abs() < 1e-6);
        assert!((depth(&cascade, near_y + 200.0) - 1.0).abs() < 1e-6);
        assert!((depth(&cascade, near_y) - 1.0 / 3.0).abs() < 1e-6);
        // Projection and view-projection agree.
        let both = cascade.clip_from_cascade * cascade_from_world;
        assert!(both.abs_diff_eq(cascade.clip_from_world, 1e-6));
        // Nothing to stretch.
        let before = cascade.clip_from_world;
        reach_toward_light(&mut cascade, 0.0);
        assert_eq!(before, cascade.clip_from_world);
    }

    /// The far bounds and overlap of each layout at the default 8,000 units, without and
    /// with the longer shadows' reach: only the last bound takes the reach.
    #[test]
    fn cascade_layouts_at_the_default_distance() {
        use CascadeLayout::{Performance, Quality, Spaced};
        let near = |(got, overlap): (Vec<f32>, f32), want: &[f32], want_overlap: f32| {
            assert_eq!(got.len(), want.len(), "{got:?} against {want:?}");
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.5), "{got:?} against {want:?}");
            assert_eq!(overlap, want_overlap, "{got:?}");
        };
        for map in [2048, 4096] {
            // Performance, whatever the maps: 1,500, 4,500, then the distance times the reach.
            near(shadow_cascade_layout(8000.0, 1.0, Performance, map), &[1500.0, 4500.0, 8000.0], 0.2);
            near(shadow_cascade_layout(8000.0, 1.5, Performance, map), &[1500.0, 4500.0, 12000.0], 0.2);
            // 3 spaced as before (`--graphics-cycle cascades=3`): geometric from a twelfth
            // of the distance (667, 2,828, 12,000 with the reach, as measured on 2026-11-16).
            near(shadow_cascade_layout(8000.0, 1.0, Spaced(3), map), &[666.7, 2309.4, 8000.0], 0.2);
            near(shadow_cascade_layout(8000.0, 1.5, Spaced(3), map), &[666.7, 2828.4, 12000.0], 0.2);
            // The moon's single cascade.
            near(shadow_cascade_layout(3000.0, 1.0, Spaced(1), map), &[3000.0], 0.2);
            near(shadow_cascade_layout(8000.0, 1.5, Spaced(1), map), &[12000.0], 0.2);
        }
        // Quality with 2048² maps: 700, 2,000, 5,000, overlap 0.2.
        near(shadow_cascade_layout(8000.0, 1.0, Quality, 2048), &[700.0, 2000.0, 5000.0, 8000.0], 0.2);
        near(shadow_cascade_layout(8000.0, 1.5, Quality, 2048), &[700.0, 2000.0, 5000.0, 12000.0], 0.2);
        // Quality with 4096² maps, overlap 0.4: with Longer shadows 1,500, 3,500, 7,000 (the
        // layout measured); without, the middle two capped at 0.3 and 0.6 of the last.
        near(shadow_cascade_layout(8000.0, 1.5, Quality, 4096), &[1500.0, 3500.0, 7000.0, 12000.0], 0.4);
        near(shadow_cascade_layout(8000.0, 1.0, Quality, 4096), &[1500.0, 2400.0, 4800.0, 8000.0], 0.4);
        near(shadow_cascade_layout(16000.0, 1.0, Quality, 4096), &[3000.0, 4800.0, 9600.0, 16000.0], 0.4);
        // The shares follow the distance (the Shadow distance slider).
        near(shadow_cascade_layout(16000.0, 1.0, Quality, 2048), &[1400.0, 4000.0, 10000.0, 16000.0], 0.2);
        near(shadow_cascade_layout(16000.0, 1.0, Performance, 2048), &[3000.0, 9000.0, 16000.0], 0.2);
        // The counts.
        assert_eq!((Quality.count(), Performance.count(), Spaced(3).count(), Spaced(0).count()), (4, 3, 3, 1));
        // The config carries them with the layout's overlap and the minimum distance of before.
        let config = shadow_cascades(8000.0, 1.0, Quality, 4096);
        assert_eq!((config.bounds.clone(), config.overlap_proportion), shadow_cascade_layout(8000.0, 1.0, Quality, 4096));
        assert_eq!(config.minimum_distance, 5.0);
        // Without the map resource: Bevy's default side, the smaller maps' layout.
        assert_eq!(map_side(None), 2048);
    }

    /// Over the Shadow distance row's whole range and below (from 0 to twice the default
    /// distance, every 25 units, and the row's steps), the bounds rise strictly and the
    /// first stays past the minimum distance, for every layout, reach and map size. At 0 the
    /// sun casts none (`casts_sun_shadows`), but the layout stays well formed.
    #[test]
    fn cascade_bounds_rise_at_short_distances() {
        use CascadeLayout::{Performance, Quality, Spaced};
        let layouts = [Quality, Performance, Spaced(1), Spaced(2), Spaced(3), Spaced(4), Spaced(5)];
        let sweep = (0..=640).map(|k| k as f32 * 25.0);
        let steps = crate::settings::SHADOW_DISTANCES.map(|v| DEFAULT_SHADOW_DISTANCE * v);
        for distance in sweep.chain(steps).chain([DEFAULT_SHADOW_DISTANCE * crate::draw_distance::MIN, 10.0, 3.0, 0.5]) {
            for reach in [1.0, 1.5] {
                for layout in layouts {
                    for map in [2048, 4096] {
                        let (b, _) = shadow_cascade_layout(distance, reach, layout, map);
                        assert_eq!(b.len(), layout.count());
                        assert!(b[0] > SHADOW_MINIMUM_DISTANCE, "{distance} x {reach}, {layout:?} {map}: {b:?}");
                        assert!(b.windows(2).all(|w| w[1] > w[0]), "{distance} x {reach}, {layout:?} {map}: {b:?}");
                    }
                }
            }
        }
        // The Shadow distance row's least step above 0 % (a fifth of 8,000): 1,600, a step
        // of the room 70 (65 from a first bound of 300); every share and cap stays as it is.
        assert_eq!(crate::settings::SHADOW_DISTANCES[1], 0.2);
        near_eq(&shadow_cascade_layout(1600.0, 1.0, Quality, 2048).0, &[200.0, 400.0, 1000.0, 1600.0]);
        near_eq(&shadow_cascade_layout(1600.0, 1.0, Quality, 4096).0, &[300.0, 480.0, 960.0, 1600.0]);
        near_eq(&shadow_cascade_layout(1600.0, 1.0, Performance, 2048).0, &[300.0, 900.0, 1600.0]);
        // At a tenth of the default distance (the slider's low end before the overhaul; a
        // short `--shadow-distance` at 20 %) the first bound is held at 200 and the room to
        // the last is 600 (a step 30): Quality's second share (200) is lifted one step above
        // the first; the 4096 caps (240, 480) and the other shares stay as they are.
        near_eq(&shadow_cascade_layout(800.0, 1.0, Quality, 2048).0, &[200.0, 230.0, 500.0, 800.0]);
        near_eq(&shadow_cascade_layout(800.0, 1.0, Quality, 4096).0, &[200.0, 240.0, 480.0, 800.0]);
        near_eq(&shadow_cascade_layout(800.0, 1.0, Performance, 2048).0, &[200.0, 450.0, 800.0]);
        // With no distance at all (the row's 0 %, which casts none: `casts_sun_shadows`):
        // the last at 20, the first at half of it, the rest a step apart above it.
        near_eq(&shadow_cascade_layout(0.0, 1.0, Quality, 2048).0, &[10.0, 10.5, 11.0, 20.0]);
        fn near_eq(got: &[f32], want: &[f32]) {
            assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.5), "{got:?} against {want:?}");
        }
        assert!(!casts_sun_shadows(true, 0.0) && !casts_sun_shadows(false, 1600.0) && casts_sun_shadows(true, 1600.0));
    }

    #[test]
    fn dome_mixes_display_values() {
        let (lower, horizon, upper) = ([0.1, 0.2, 0.3], [0.7, 0.8, 0.9], [0.03, 0.06, 0.25]);
        // Each channel of the vertex colour gives one colour: red the horizon's, green
        // sky-lower, blue sky-upper.
        for (w, want) in [([1.0, 0.0, 0.0], horizon), ([0.0, 1.0, 0.0], lower), ([0.0, 0.0, 1.0], upper)] {
            let c = dome_color(w, lower, horizon, upper);
            assert!(c.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4), "{w:?}");
        }
        // Half of a colour as display values is darker than half in linear light.
        assert!(dome_color([0.0, 0.0, 0.5], lower, horizon, upper)[2] < 0.5 * upper[2]);
    }

    #[test]
    fn moon_material_preserves_alpha_and_sky_scale_flags() {
        let mat = moon_material();
        assert!(matches!(mat.base.alpha_mode, AlphaMode::Blend));
        let old = mat.extension.light;
        assert_eq!(old.params.y, 1.0);
        assert_eq!(old.params.z, 0.0);
        assert_eq!(old.params.w, 0.0);

        let updated = Vec4::new(1.87, 0.0, 1.0, 0.0)
            .with_y(old.params.y)
            .with_z(old.params.z)
            .with_w(old.params.w);
        assert_eq!(updated, Vec4::new(1.87, 1.0, 0.0, 0.0));
    }

    #[test]
    fn physical_sky_and_sun_transmittance_match_desert_optics() {
        let afternoon_sun = Vec3::new(0.0, 0.50, -0.866_025_4).normalize();
        let zenith = eval_physical_sky(Vec3::Y, afternoon_sun, 1.0);
        let horizon = eval_physical_sky(Vec3::new(1.0, 0.08, 0.0).normalize(), afternoon_sun, 1.0);
        assert!(zenith.z > zenith.y * 2.0 && zenith.y > zenith.x * 2.0 && zenith.z > zenith.x * 4.0, "clear desert zenith is deep cobalt: {zenith}");
        let luma = |v: Vec3| v.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        assert!(luma(zenith) < luma(horizon), "zenith darker than horizon: zenith={zenith} horizon={horizon}");

        let sunset_sun = Vec3::new(0.0, 0.0, -1.0);
        let sunset_horizon = eval_physical_sky(Vec3::new(0.0, 0.05, -1.0).normalize(), sunset_sun, 1.0);
        let sunset_zenith = eval_physical_sky(Vec3::Y, sunset_sun, 1.0);
        assert!(sunset_horizon.x > sunset_horizon.z * 2.0, "sunset horizon scatters warm orange/red: {sunset_horizon}");
        assert!(luma(sunset_zenith) < luma(sunset_horizon));

        let t_high = physical_sun_transmittance(ATMO_RE + ATMO_H0, 0.75, physical_mie_coeff(1.0) * 1.11);
        let t_low = physical_sun_transmittance(ATMO_RE + ATMO_H0, 0.04, physical_mie_coeff(1.0) * 1.11);
        assert!(luma(t_high) > luma(t_low));
        assert!(t_low.x > t_low.y && t_low.y > t_low.z, "low-sun transmittance reddens: {t_low}");

        let night = eval_physical_sky(Vec3::Y, Vec3::new(0.0, -0.5, 0.866).normalize(), 1.0);
        assert!(night.x > 0.0 && night.z > night.x && night.x < 0.01, "night sky is dim cool blue: {night}");
    }

    /// The clouds' physical daylight is the dome's: on a clear day the physical sky (over the
    /// sky's display scale, which the clouds apply), under rain the weather's at its day level,
    /// and the sun the surfaces' sun light has.
    #[test]
    fn physical_cloud_light_is_the_domes() {
        let mut s = authored_session_sky();
        s.climate.sunrise = (5.0, 7.0);
        s.climate.sunset = (18.0, 20.0);
        s.hour = 13.0;
        let mut cols = vec![vec![[0, 0, 0]; 4]; 10];
        cols[ColorType::SkyUpper as usize] = vec![[40, 46, 255]; 4];
        cols[ColorType::Horizon as usize] = vec![[200, 180, 160]; 4];
        cols[ColorType::Sunlight as usize] = vec![[255, 240, 220]; 4];
        s.weather = Weather { classification: 1, fog: [5_000.0, 120_000.0, 0.0, 0.0, 1.0, 1.0], colors: cols, ..default() };
        let near = |a: [f32; 3], b: Vec3| (Vec3::from_array(a) - b).abs().max_element() < 1e-4 * (1.0 + b.max_element());
        let clear = s.physical_cloud_light();
        let sun = s.sun_dir().normalize();
        let w = smoothstep(0.10, 0.85, s.physical_sky_clearness());
        let level = 0.45 + 0.9 * smoothstep(-0.04, 0.25, sun.y);
        let want = (Vec3::from_array(s.color(ColorType::SkyUpper)) * level).lerp(eval_physical_sky(Vec3::Y, sun, s.physical_sky_clearness()) / s.sky_scale(), w);
        assert!(w > 0.9 && near(clear.upper, want), "{:?} {want}", clear.upper);
        let gained = (Vec3::from_array(s.physical_sun_color()) * PHYSICAL_SUN_GAIN).to_array();
        assert_eq!(clear.sun, gained, "the ground's sun gain, so clouds and land are lit alike");
        assert!(near(clear.ground, (Vec3::from_array(clear.upper) + Vec3::from_array(clear.horizon)) * 0.5));

        s.weather.classification = 4;
        s.weather.rainy = true;
        let rain = s.physical_cloud_light();
        let w = smoothstep(0.10, 0.85, s.physical_sky_clearness());
        let weather = Vec3::from_array(s.color(ColorType::SkyUpper)) * level;
        let want = weather.lerp(eval_physical_sky(Vec3::Y, sun, s.physical_sky_clearness()) / s.sky_scale(), w);
        assert!(w < 0.5 && near(rain.upper, want), "rain keeps most of the weather's own sky: {w} {:?} {want}", rain.upper);
    }

    /// The dome blend factored out of `physical_cloud_light` (LootJunkieAzza/NVForever#5080) gives its
    /// values bit for bit as the closure inside it did, by day, at dusk, by night and under rain; and
    /// `physical_dome_at` is the blend across the sun at the elevation given.
    #[test]
    fn physical_cloud_light_is_unchanged_by_the_dome_blend() {
        // physical_cloud_light as it was before #5080.
        let before = |s: &SkyState| -> CloudDaylight {
            let sun_dir = s.sun_dir().normalize_or(Vec3::Y);
            let clearness = s.physical_sky_clearness();
            let phys_weight = smoothstep(0.10, 0.85, clearness);
            let day_vis = smoothstep(-0.04, 0.25, sun_dir.y);
            let scale = s.sky_scale().max(1e-6);
            let perp = Vec3::new(-sun_dir.z, 0.0, sun_dir.x).normalize_or(Vec3::X);
            let horizon_ray = (perp * 0.9975 + Vec3::Y * 0.07).normalize();
            let level = 0.45 + (1.35 - 0.45) * day_vis;
            let dome = |weather: [f32; 3], dir: Vec3| -> [f32; 3] {
                let weather = Vec3::from_array(weather) * level;
                weather.lerp(eval_physical_sky(dir, sun_dir, clearness) / scale, phys_weight).to_array()
            };
            let gain = if sun_dir.y >= 0.0 { PHYSICAL_SUN_GAIN } else { PHYSICAL_MOON_GAIN };
            let upper = dome(s.color(ColorType::SkyUpper), Vec3::Y);
            let horizon = dome(s.color(ColorType::Horizon), horizon_ray);
            CloudDaylight {
                sun: (Vec3::from_array(s.physical_sun_color()) * gain).to_array(),
                upper,
                horizon,
                ground: ((Vec3::from_array(upper) + Vec3::from_array(horizon)) * 0.5).to_array(),
            }
        };
        let mut s = authored_session_sky();
        s.climate.sunrise = (5.0, 7.0);
        s.climate.sunset = (18.0, 20.0);
        let mut cols = vec![vec![[0, 0, 0]; 4]; 10];
        cols[ColorType::SkyUpper as usize] = vec![[40, 46, 255]; 4];
        cols[ColorType::Horizon as usize] = vec![[200, 180, 160]; 4];
        cols[ColorType::Sunlight as usize] = vec![[255, 240, 220]; 4];
        s.weather = Weather { classification: 1, fog: [5_000.0, 120_000.0, 0.0, 0.0, 1.0, 1.0], colors: cols, ..default() };
        let bits = |d: CloudDaylight| [d.sun, d.upper, d.horizon, d.ground].map(|c| c.map(f32::to_bits));
        for (rain, hour) in [(false, 13.0), (false, 17.5), (false, 6.2), (false, 23.0), (true, 13.0)] {
            s.weather.classification = if rain { 4 } else { 1 };
            s.weather.rainy = rain;
            s.hour = hour;
            assert_eq!(bits(s.physical_cloud_light()), bits(before(&s)), "rain {rain}, {hour}");
            // At a ring's elevation, across the sun.
            let sun = s.sun_dir().normalize_or(Vec3::Y);
            let across = Vec3::new(-sun.z, 0.0, sun.x).normalize_or(Vec3::X);
            let weather = s.color(ColorType::Horizon);
            assert_eq!(s.physical_dome_at(weather, 0.0), s.physical_dome(weather, across), "{hour}: the horizon");
            let e = 20.0_f32.to_radians();
            let want = Vec3::from_array(s.physical_dome(weather, across * e.cos() + Vec3::Y * e.sin()));
            assert!(Vec3::from_array(s.physical_dome_at(weather, e.sin())).abs_diff_eq(want, 1e-6 * (1.0 + want.max_element())), "{hour}: 20 degrees");
            assert!(s.physical_dome_at(weather, f32::NAN).iter().all(|v| v.is_finite()), "a broken elevation is the horizon");
        }
    }

    #[test]
    fn physical_sky_clearness_separates_clear_cloudy_and_stylized_skies() {
        let mut s = authored_session_sky();
        s.climate.sunrise = (5.0, 7.0);
        s.climate.sunset = (18.0, 20.0);
        s.hour = 13.0;
        let sky_colors = |rgb: [u8; 3]| {
            let mut cols = vec![vec![[0, 0, 0]; 4]; 10];
            cols[ColorType::SkyUpper as usize] = vec![rgb; 4];
            cols
        };
        s.weather = Weather {
            classification: 1,
            fog: [5_000.0, 120_000.0, 0.0, 0.0, 1.0, 1.0],
            colors: sky_colors([40, 46, 255]),
            ..default()
        };
        assert!(s.physical_sky_clearness() > 0.9, "clear desert weather");

        s.weather.classification = 4;
        s.weather.rainy = true;
        assert!(s.physical_sky_clearness() <= 0.3, "rainy weather lowers clearness");

        s.weather.classification = 2;
        s.weather.rainy = false;
        s.weather.fog[1] = 10_000.0;
        assert!(s.physical_sky_clearness() < 0.5, "foggy overcast weather lowers clearness");

        s.weather = Weather {
            classification: 1,
            fog: [5_000.0, 120_000.0, 0.0, 0.0, 1.0, 1.0],
            colors: sky_colors([180, 35, 25]),
            ..default()
        };
        assert!(s.physical_sky_clearness() <= 0.3, "stylized crimson sky stays faithful: {}", s.physical_sky_clearness());

        // Stylized non-blue sky clearness transitions continuously across low sun elevations
        // (no hard snap at sun_y == 0.08).
        let mut last = s.physical_sky_clearness();
        for step in 0..=40 {
            s.hour = 17.0 + step as f32 * 0.05;
            let now = s.physical_sky_clearness();
            assert!((now - last).abs() < 0.15, "clearness jumped at hour {}: {last} -> {now}", s.hour);
            last = now;
        }
    }

    #[test]
    fn physical_horizon_color_is_continuous_and_matches_night_sky() {
        let mut s = authored_session_sky();
        s.climate.sunrise = (5.0, 7.0);
        s.climate.sunset = (18.0, 20.0);
        let mut cols = vec![vec![[0, 0, 0]; 4]; 10];
        cols[ColorType::SkyUpper as usize] = vec![[40, 46, 255]; 4];
        cols[ColorType::Horizon as usize] = vec![[162, 194, 204]; 4];
        cols[ColorType::Fog as usize] = vec![[150, 168, 190]; 4];
        cols[ColorType::Sun as usize] = vec![[255, 220, 180]; 4];
        s.weather = Weather { classification: 1, fog: [0.0, 200_000.0, 0.0, 0.0, 0.6, 0.6], colors: cols, ..default() };
        // At clear midnight, physical horizon fog matches the dark physical night sky (no bright
        // weather-fog floor spike that makes distant hills glow against the night dome).
        s.hour = 23.0;
        let night_fog = s.physical_horizon_color();
        assert!(night_fog.iter().all(|&v| v < 0.02), "clear night horizon fog stays dark: {night_fog:?}");
        // Smooth across twilight (no snap at sun_dir.y == -0.05).
        let mut prev = Vec3::from_array({
            s.hour = 18.8;
            s.physical_horizon_color()
        });
        for k in 1..=20 {
            s.hour = 18.8 + k as f32 * 0.05;
            let cur = Vec3::from_array(s.physical_horizon_color());
            assert!((cur - prev).abs().max_element() < 0.15, "horizon jump at hour {}: {prev} -> {cur}", s.hour);
            prev = cur;
        }
        // Forward-scattering sun horizon at sunset is warmer/brighter than perpendicular horizon.
        s.hour = 18.7;
        let perp = Vec3::from_array(s.physical_horizon_color());
        let sun_h = Vec3::from_array(s.physical_horizon_sun_color());
        assert!(sun_h.x > perp.x, "sunset forward Mie horizon ({sun_h}) brighter in red than perp ({perp})");
    }

    /// [`SkyState::physical_sky_clearness`] as it was before #8598 (each weather's record fog),
    /// copied here to hold the change bit for bit while no script and no code mod changes the fog.
    fn old_physical_sky_clearness(s: &SkyState) -> f32 {
        let sun_y = s.sun_dir().y;
        let weather_clearness = |w: &Weather| -> f32 {
            let class_factor = if w.rainy || (w.classification & 4) != 0 {
                0.25
            } else if (w.classification & 2) != 0 {
                0.55
            } else {
                1.0
            };
            let fog_factor = w.fog_at(&s.climate, s.hour).map_or(1.0, |(_, far)| smoothstep(4_000.0, 28_000.0, far).clamp(0.25, 1.0));
            let blueness = if sun_y > 0.08 {
                let u = w.color(&s.climate, ColorType::SkyUpper, s.hour);
                let sum = u[0] + u[1] + u[2];
                if sum > 1e-4 { (((u[2] - u[0] * 0.8) / sum) * 3.0 + 0.5).clamp(0.15, 1.0) } else { 1.0 }
            } else {
                1.0
            };
            class_factor * fog_factor * blueness
        };
        let cur = weather_clearness(&s.weather);
        let blended = match &s.look.prev {
            Some(p) => {
                let old = weather_clearness(p);
                old + (cur - old) * s.look.fade
            }
            None => cur,
        };
        blended.clamp(0.05, 1.0)
    }

    /// Weathers for the clearness's fog: a clear one, a near-fogged one, one without fog and a
    /// rainy one, each with a blue upper sky and a form id of its own (made-up values).
    fn clearness_weathers() -> Vec<Weather> {
        let mut cols = vec![vec![[0, 0, 0]; 4]; 10];
        cols[ColorType::SkyUpper as usize] = vec![[50, 60, 250]; 4];
        let w = |form_id: u32, fog: [f32; 6]| Weather { form_id, classification: 1, fog, colors: cols.clone(), ..default() };
        vec![
            w(0x10, [4_000.0, 110_000.0, 0.0, 0.0, 1.0, 1.0]),
            w(0x11, [1_500.0, 9_000.0, 700.0, 21_000.0, 0.65, 0.85]),
            w(0x12, [0.0; 6]),
            Weather { rainy: true, classification: 4, ..w(0x13, [-200.0, 55_000.0, -200.0, 55_000.0, 0.45, 0.45]) },
        ]
    }

    /// A sky at 13:00 under a climate with made-up sunrise and sunset, outside a fade.
    fn clearness_sky() -> SkyState {
        let mut s = SkyState::default();
        s.climate.sunrise = (5.0, 7.0);
        s.climate.sunset = (18.0, 20.0);
        s.hour = 13.0;
        s.look.prev = None;
        s.look.fade = 1.0;
        s
    }

    #[test]
    fn physical_sky_clearness_without_a_scripts_or_a_code_mods_fog_is_unchanged_bit_for_bit() {
        let weathers = clearness_weathers();
        let mut s = clearness_sky();
        s.weather_fog_overrides.insert(0x99, [Some(1_500.0), Some(9_000.0), None, None, None, None]);
        // A code mod that sets no fog field (an ambient strength, a cloud opacity) changes nothing.
        let no_fog_mod = crate::codemod_weather::CodemodSkyOverride { ambient_intensity: Some(1.3), cloud_opacity: Some(0.5), ..Default::default() };
        for (codemod, fog_override) in [(None, None), (None, Some((300.0, 9_000.0))), (Some(no_fog_mod.clone()), None), (Some(no_fog_mod), Some((300.0, 9_000.0)))] {
            s.codemod_override = codemod.map(Box::new);
            s.fog_override = fog_override;
            for hour in [0.0, 5.5, 6.0, 9.25, 13.0, 18.5, 19.75, 22.0] {
                s.hour = hour;
                for cur in &weathers {
                    s.weather = cur.clone();
                    s.look.prev = None;
                    s.look.fade = 1.0;
                    assert_eq!(s.physical_sky_clearness().to_bits(), old_physical_sky_clearness(&s).to_bits(), "{hour} {:x}", cur.form_id);
                    for prev in &weathers {
                        s.look.prev = Some(prev.clone());
                        for fade in [0.0, 0.3, 0.5, 1.0] {
                            s.look.fade = fade;
                            assert_eq!(s.physical_sky_clearness().to_bits(), old_physical_sky_clearness(&s).to_bits(), "{hour} {fade}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn physical_sky_clearness_reads_a_scripts_and_a_code_mods_fog() {
        let clear = clearness_weathers()[0].clone();
        let near_fogged = Weather { fog: [4_000.0, 9_000.0, 0.0, 0.0, 1.0, 1.0], ..clear.clone() };
        let mut s = clearness_sky();
        s.weather = near_fogged.clone();
        let fogged = s.physical_sky_clearness();
        s.weather = clear.clone();
        let open = s.physical_sky_clearness();
        assert!(fogged < open, "{fogged} {open}");
        // A script's fog far of 9,000 on the clear weather: the near-fogged weather's clearness.
        s.weather_fog_overrides.insert(clear.form_id, [None, Some(9_000.0), None, None, None, None]);
        assert_eq!(s.physical_sky_clearness(), fogged);
        s.weather_fog_overrides.clear();
        // A code mod's fog end of 9,000 does the same; its density 0 clears it as no fog does.
        s.codemod_override = Some(Box::new(crate::codemod_weather::CodemodSkyOverride { fog_end: Some(9_000.0), ..Default::default() }));
        assert_eq!(s.physical_sky_clearness(), fogged);
        s.codemod_override.as_mut().unwrap().fog_density = Some(0.0);
        let mut none = clearness_sky();
        none.weather = Weather { fog: [0.0; 6], ..clear.clone() };
        assert_eq!(s.physical_sky_clearness(), none.physical_sky_clearness());
        s.codemod_override.as_mut().unwrap().fog_density = Some(0.5);
        let half = s.physical_sky_clearness();
        assert!(fogged < half && half < none.physical_sky_clearness(), "{fogged} {half}");
    }

    #[test]
    fn physical_sky_clearness_in_a_fade_reads_a_scripts_fog_for_the_changed_weather_only() {
        let plain = clearness_weathers()[0].clone();
        let scripted = Weather { form_id: 0x20, ..plain.clone() };
        let mut alone = clearness_sky();
        alone.weather = plain.clone();
        let open = alone.physical_sky_clearness();
        alone.weather = Weather { fog: [4_000.0, 9_000.0, 0.0, 0.0, 1.0, 1.0], ..plain.clone() };
        let fogged = alone.physical_sky_clearness();
        let mut s = clearness_sky();
        s.weather_fog_overrides.insert(0x20, [None, Some(9_000.0), None, None, None, None]);
        for (from, to, want_from, want_to) in [(&plain, &scripted, open, fogged), (&scripted, &plain, fogged, open)] {
            s.look.prev = Some(from.clone());
            s.weather = to.clone();
            for fade in [0.0, 0.25, 0.5, 1.0] {
                s.look.fade = fade;
                let want = (want_from + (want_to - want_from) * fade).clamp(0.05, 1.0);
                assert!((s.physical_sky_clearness() - want).abs() < 1e-6, "{fade}: {} {want}", s.physical_sky_clearness());
            }
        }
    }

    fn assert_fog_falloff(actual: &FogFalloff, expected: &FogFalloff) {
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    }

    /// #5330: an interior of Calvert Mansion's kind (made-up values: fog 0..2,000, power 0.5,
    /// no template) gets a straight-line fog from 0 to 2,000; the stored power is not drawn.
    #[test]
    fn interior_fog_draws_a_straight_line_with_a_stored_power_under_one() {
        let room = fnv_world::lighting::CellLighting {
            fog_color: [80, 64, 40],
            fog_near: 0.0,
            fog_far: 2000.0,
            fog_power: 0.5,
            directional_fade: 1.0,
            ..Default::default()
        };
        let mut sky = SkyState::default();
        sky.set_interior(Some(room));
        let mut fog = DistanceFog::default();
        apply_cell_fog(&sky, &mut fog, 1.0, false);
        assert_eq!(fog.color.alpha(), 1.0);
        assert_fog_falloff(&fog.falloff, &crate::fog::falloff(0.0, 2000.0, 1.0, false, 1.0));
        match fog.falloff {
            FogFalloff::Atmospheric { extinction, .. } => assert_eq!(extinction, Vec3::new(0.0, 2000.0, 1.0)),
            FogFalloff::Linear { start, end } => assert_eq!((start, end), (0.0, 2000.0)),
            other => panic!("unexpected fog falloff {other:?}"),
        }
    }

    #[test]
    fn interior_zero_fog_range_disables_fog_instead_of_clamping_to_one_unit() {
        // Synthetic reproduction of #3038: an interior cell with no lighting template and
        // stored fog range 0..0 with black fog colour must not saturate the room at >=1 unit.
        let cell = fnv_world::lighting::CellLighting {
            ambient: [55, 50, 45],
            fog_color: [0, 0, 0],
            fog_near: 0.0,
            fog_far: 0.0,
            fog_power: 1.0,
            ..Default::default()
        };
        assert!(!interior_fog_active(cell));
        let mut sky = SkyState::default();
        sky.set_interior(Some(cell));
        for no_interior_fog in [false, true] {
            // Start from an opaque underwater-like fog to also cover exiting water into a 0..0 cell.
            let mut fog = DistanceFog {
                color: Color::srgba(0.2, 0.4, 0.3, 1.0),
                falloff: crate::fog::falloff(0.0, 700.0, 1.0, false, 1.0),
                ..default()
            };
            apply_cell_fog(&sky, &mut fog, 1.0, no_interior_fog);
            assert_eq!(fog.color.alpha(), 0.0, "unset 0..0 interior fog must disable fog via alpha 0");
            assert_fog_falloff(&fog.falloff, &crate::fog::falloff(0.0, NO_FOG_FAR, 1.0, false, 1.0));
            for dist in [1.0_f32, 10.0, 500.0] {
                let effective_share = crate::fog::share(0.0, NO_FOG_FAR, 1.0, dist) * fog.color.alpha();
                assert_eq!(effective_share, 0.0, "effective fog share at {dist} units");
            }
        }
    }

    #[test]
    fn interior_degenerate_and_inverted_fog_ranges_disable_fog() {
        for (near, far) in [(500.0, 500.0), (500.0, 100.0), (-50.0, 0.0), (0.0, -10.0), (f32::NAN, 100.0), (0.0, f32::NAN)] {
            let cell = fnv_world::lighting::CellLighting {
                fog_color: [10, 20, 30],
                fog_near: near,
                fog_far: far,
                fog_power: 1.0,
                ..Default::default()
            };
            assert!(!interior_fog_active(cell), "range {near}..{far} should be inactive");
            let mut sky = SkyState::default();
            sky.set_interior(Some(cell));
            let mut fog = DistanceFog::default();
            apply_cell_fog(&sky, &mut fog, 1.0, false);
            assert_eq!(fog.color.alpha(), 0.0, "range {near}..{far}");
            assert_fog_falloff(&fog.falloff, &crate::fog::falloff(0.0, NO_FOG_FAR, 1.0, false, 1.0));
        }
    }

    #[test]
    fn interior_active_fog_range_preserves_opaque_fog_and_no_interior_fog_tweak() {
        // Template-inherited interior range (e.g. 64..6500): remains opaque and active.
        let active = fnv_world::lighting::CellLighting {
            fog_color: [134, 134, 128],
            fog_near: 64.0,
            fog_far: 6500.0,
            fog_power: 1.0,
            ..Default::default()
        };
        assert!(interior_fog_active(active));
        let mut sky = SkyState::default();
        sky.set_interior(Some(active));
        let mut fog = DistanceFog::default();
        apply_cell_fog(&sky, &mut fog, 1.0, false);
        assert_eq!(fog.color.alpha(), 1.0);
        assert_fog_falloff(&fog.falloff, &crate::fog::falloff(64.0, 6500.0, 1.0, false, 1.0));

        // Negative near with positive far stays active with near clamped to 0.
        let neg_near = fnv_world::lighting::CellLighting {
            fog_color: [80, 90, 100],
            fog_near: -100.0,
            fog_far: 2000.0,
            fog_power: 1.2,
            ..Default::default()
        };
        assert!(interior_fog_active(neg_near));
        sky.set_interior(Some(neg_near));
        apply_cell_fog(&sky, &mut fog, 1.0, false);
        assert_eq!(fog.color.alpha(), 1.0);
        // The stored power 1.2 is not drawn indoors (#5330, fog.rs `interior_power`).
        assert_fog_falloff(&fog.falloff, &crate::fog::falloff(0.0, 2000.0, 1.0, false, 1.0));

        // No Interior Fog tweak on an active interior range keeps opaque colour with NO_FOG_FAR.
        let tweaked = fnv_world::lighting::CellLighting {
            fog_color: [120, 40, 20],
            fog_near: 27.0,
            fog_far: 1900.0,
            fog_power: 1.7,
            ..Default::default()
        };
        sky.set_interior(Some(tweaked));
        apply_cell_fog(&sky, &mut fog, 1.0, true);
        assert_eq!(fog.color.alpha(), 1.0);
        assert_fog_falloff(&fog.falloff, &crate::fog::falloff(27.0, NO_FOG_FAR, 1.0, false, 1.0));
    }
    #[test]
    fn physical_sun_pcss_size_is_none_off_physical_and_softens_at_golden_hour() {
        assert_eq!(physical_sun_pcss_size(0.5, false), None);
        assert_eq!(physical_sun_pcss_size(0.1, false), None);
        let low = physical_sun_pcss_size(0.15, true).expect("physical low sun");
        let mid = physical_sun_pcss_size(0.45, true).expect("physical mid sun");
        let high = physical_sun_pcss_size(0.85, true).expect("physical noon sun");
        assert!(low > mid && mid > high, "golden hour penumbra softens smoothly: {low} > {mid} > {high}");
        assert!((low - 0.032).abs() < 1e-5 && (high - 0.018).abs() < 1e-5);
        // Moon (negative sun_y) uses symmetric elevation magnitude.
        assert_eq!(physical_sun_pcss_size(-0.5, true), physical_sun_pcss_size(0.5, true));
    }

    /// #6076: the Fast shadow filter row takes the plain filter under Physical lighting, not the
    /// soft (contact-hardening) sun shadow path, though the sun keeps its soft size. The row is
    /// `Hardware2x2`, whose view key gives the shader `SHADOW_FILTER_METHOD_HARDWARE_2X2`, which
    /// compiles the soft branch of `sample_directional_cascade` out.
    #[test]
    fn fast_shadow_filter_row_removes_the_soft_sun_shadow_path() {
        let fast = crate::graphics::SHADOW_FILTERS.iter().find(|(name, _)| *name == "Fast").expect("the Fast row");
        assert_eq!(fast.1, bevy::light::ShadowFilteringMethod::Hardware2x2);
        assert!(physical_sun_pcss_size(0.5, true).is_some(), "the sun keeps its soft size; the shader drops the path");

        let mesh = include_str!("../../vendor/bevy_pbr/src/render/mesh.rs");
        assert!(
            mesh.contains("if shadow_filter_method == MeshPipelineKey::SHADOW_FILTER_METHOD_HARDWARE_2X2 {\n            shader_defs.push(\"SHADOW_FILTER_METHOD_HARDWARE_2X2\".into());")
                || mesh.contains("if shadow_filter_method == MeshPipelineKey::SHADOW_FILTER_METHOD_HARDWARE_2X2 {\r\n            shader_defs.push(\"SHADOW_FILTER_METHOD_HARDWARE_2X2\".into());"),
            "Hardware2x2 views get the SHADOW_FILTER_METHOD_HARDWARE_2X2 shader def"
        );

        let shadows = include_str!("../../vendor/bevy_pbr/src/render/shadows.wesl");
        let start = shadows.find("fn sample_directional_cascade(").expect("sample_directional_cascade");
        let body = &shadows[start..];
        let body = &body[..body.find("\nfn ").unwrap_or(body.len())];
        let soft = body.find("if ((*light).soft_shadow_size > 0.0 && cascade_index < 2u)").expect("the soft sun shadow branch");
        let guard = body[..soft].trim_end().lines().last().map(str::trim);
        assert_eq!(guard, Some("@if(!SHADOW_FILTER_METHOD_HARDWARE_2X2)"), "the soft branch is compiled out under the Fast filter");
        assert_eq!(body.matches("nvf_sample_directional_pcss(").count(), 1, "the guarded branch is the only soft path");
    }

    /// #6076 review: where the soft sun shadow's search taps find no blocker the fragment takes
    /// the camera's plain filter, never lit at once, so thin casters between the taps keep
    /// their shadow (as Bevy's own PCSS still filters there).
    #[test]
    fn soft_sun_shadow_without_a_blocker_takes_the_plain_filter() {
        let src = include_str!("../../vendor/bevy_pbr/src/render/shadow_sampling.wesl");
        let start = src.find("fn nvf_sample_directional_pcss(").expect("nvf_sample_directional_pcss");
        let body = &src[start..];
        let body = &body[..body.find("\nfn ").unwrap_or(body.len())];
        let no_blocker = body.find("if (blocker_count <= 0.0) {").expect("the no-blocker branch");
        let branch = &body[no_blocker..];
        let branch = &branch[..branch.find('}').expect("the branch's end")];
        assert!(
            branch.contains("return sample_shadow_map(light_local, depth, array_index, frag_coord_xy, texel_size, false);"),
            "the no-blocker branch filters: {branch}"
        );
        assert!(!branch.contains("return 1.0"), "never lit at once: {branch}");
    }

    #[test]
    fn visual_preset_sky_color_and_fog_density_keep_default_exact() {
        let c = [0.25, 0.5, 0.8];
        assert_eq!(apply_sky_color_preset(c, 1.0, 1.0), c);
        let grey = apply_sky_color_preset(c, 1.0, 0.0);
        let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        assert!((grey[0] - luma).abs() < 1e-6 && (grey[1] - luma).abs() < 1e-6 && (grey[2] - luma).abs() < 1e-6);
        let bright = apply_sky_color_preset(c, 1.5, 1.0);
        assert!((bright[0] - c[0] * 1.5).abs() < 1e-6 && (bright[2] - c[2] * 1.5).abs() < 1e-6);

        let active = fnv_world::lighting::CellLighting {
            fog_color: [100, 110, 120],
            fog_near: 100.0,
            fog_far: 2000.0,
            fog_power: 1.0,
            ..Default::default()
        };
        let mut sky = SkyState::default();
        sky.set_interior(Some(active));
        let mut fog = DistanceFog::default();
        apply_cell_fog_scaled(&sky, &mut fog, 1.0, false, 2.0, 1.0, 1.0);
        assert_eq!(fog.color.alpha(), 1.0);
        assert_fog_falloff(&fog.falloff, &crate::fog::falloff(50.0, 1000.0, 1.0, false, 1.0));
        apply_cell_fog_scaled(&sky, &mut fog, 1.0, false, 0.0, 1.0, 1.0);
        assert_eq!(fog.color.alpha(), 0.0);
        // A tiny positive fog_density (1e-35) is under the clear threshold (1e-4): cleared like 0,
        // never 1 / 1e-35 (which would overflow to INF).
        apply_cell_fog_scaled(&sky, &mut fog, 1.0, false, 1e-35, 1.0, 1.0);
        assert_eq!(fog.color.alpha(), 0.0);
        // Just above the threshold (2e-4) the fog is kept and scaled about 5,000 times farther:
        // finite near and far, the cell's alpha.
        apply_cell_fog_scaled(&sky, &mut fog, 1.0, false, 2e-4, 1.0, 1.0);
        assert_eq!(fog.color.alpha(), 1.0);
        let s = 1.0 / 2e-4_f32;
        assert!(s.is_finite() && (s - 5_000.0).abs() < 1.0);
        assert_fog_falloff(&fog.falloff, &crate::fog::falloff(100.0 * s, (2000.0 * s).max(100.0 * s + 1.0), 1.0, false, 1.0));
        // Outdoors the same: kept, finite, the weather's strength.
        let out = SkyState { fog_override: Some((300.0, 90_000.0)), ..Default::default() };
        let mut fog = DistanceFog::default();
        apply_cell_fog_scaled(&out, &mut fog, 1.0, false, 2e-4, 1.0, 1.0);
        assert_eq!(fog.color.alpha(), 1.0);
        let (near, far) = match fog.falloff {
            FogFalloff::Atmospheric { extinction, .. } => (extinction.x, extinction.y),
            FogFalloff::Linear { start, end } => (start, end),
            other => panic!("{other:?}"),
        };
        assert!(near.is_finite() && far.is_finite() && far > near && far > 90_000.0 * 4_000.0, "{near} {far}");
        apply_cell_fog_scaled(&out, &mut fog, 1.0, false, 1e-35, 1.0, 1.0);
        assert_eq!(fog.color.alpha(), 0.0);
    }

    #[test]
    fn sun_depth_bias_and_temporal_filter_are_scaled_to_game_units() {
        const SPOT_SHADOW_TEXEL_SIZE: f32 = 0.013_427_734;
        assert!((SUN_DEPTH_BIAS - 1.4).abs() < 1e-5, "0.02 m * 70 u/m = 1.4 u: {SUN_DEPTH_BIAS}");
        const {
            assert!(SUN_DEPTH_BIAS > DirectionalLight::DEFAULT_SHADOW_DEPTH_BIAS * 10.0);
            assert!(
                crate::player_body::ARMS_SHADE_DEPTH_BIAS > DirectionalLight::DEFAULT_SHADOW_DEPTH_BIAS * 5.0
                    && crate::player_body::ARMS_SHADE_DEPTH_BIAS < SUN_DEPTH_BIAS * 0.5
            );
        }
        // A Rust copy of the maths of `calculate_uv_offset_scale_jimenez_fourteen` in
        // engine/vendor/bevy_pbr/src/render/shadow_sampling.wesl (#6216), with `blur_size` 1
        // and the result in texels (not divided by the map's side). The maths is not compiled
        // or run from the shader here, so a change to that function must be repeated in this
        // closure by hand; `the_temporal_filter_takes_the_light_kind_from_its_caller` below
        // reads the shader's source for the flag. Since #7061 the caller passes `is_spot`.
        let temporal_texels = |texel_size: f32, world_view: bool, is_spot: bool| {
            let is_world_dir = world_view && !is_spot;
            let texel_m = if is_world_dir { (texel_size / crate::flashlight::UNITS_PER_METRE).max(0.00390625) } else { texel_size };
            let f = 0.015 + (texel_m - 0.00390625) / (0.022949219 - 0.00390625) * (0.035 - 0.015);
            f / texel_m
        };
        // Cascade 0 @ 2048 (~0.7 u/texel): restores Bevy's ~2.1 texel radius instead of ~1.05.
        let c0 = temporal_texels(0.7, true, false);
        assert!(c0 > 1.8 && c0 < 2.5, "C0 temporal radius: {c0}");
        // Fine cascades (ArmsShade @ 4096 ~0.11 u/texel, zoomed ~0.05 u/texel) stay capped at ~3.84 texels.
        for fine in [0.22, 0.11, 0.05] {
            let r = temporal_texels(fine, true, false);
            assert!((r - 3.84).abs() < 0.01, "fine cascade {fine} capped at Bevy max: {r}");
        }
        // Spot light and non-world views stay unchanged.
        assert!(
            (temporal_texels(SPOT_SHADOW_TEXEL_SIZE, true, true) - temporal_texels(SPOT_SHADOW_TEXEL_SIZE, false, true)).abs()
                < 1e-6
        );
        // #7061: a cascade 55 units across on a 4096 map has the spot constant's texel size
        // bit for bit [checked by arithmetic: 55/4096 = 0.013427734375]; it is filtered as a
        // directional cascade (metres, clamped: ~3.84 texels), not as a spot light (~1.9).
        let cascade_55 = 55.0_f32 / 4096.0;
        assert_eq!(cascade_55, SPOT_SHADOW_TEXEL_SIZE);
        let as_cascade = temporal_texels(cascade_55, true, false);
        let as_spot = temporal_texels(cascade_55, true, true);
        assert!((as_cascade - 3.84).abs() < 0.01, "55-unit cascade filtered as a cascade: {as_cascade}");
        assert!(as_spot < 2.0, "the spot light's radius stays Bevy's: {as_spot}");
    }

    /// #7061: `calculate_uv_offset_scale_jimenez_fourteen` takes the light's kind from its
    /// caller (`is_spot`), never from comparing `texel_size` with `SPOT_SHADOW_TEXEL_SIZE`,
    /// and every spot call site passes `true`, every cascade call site `false`.
    #[test]
    fn the_temporal_filter_takes_the_light_kind_from_its_caller() {
        // A Windows checkout may have CRLF line endings.
        let sampling = include_str!("../../vendor/bevy_pbr/src/render/shadow_sampling.wesl").replace("\r\n", "\n");
        let start = sampling.find("fn calculate_uv_offset_scale_jimenez_fourteen(").expect("the function");
        let body = &sampling[start..];
        let body = &body[..body.find("\nfn ").unwrap_or(body.len())];
        assert!(body.contains("is_spot: bool"), "{body}");
        assert!(body.contains("&& !is_spot;"), "{body}");
        assert!(!body.contains("abs(texel_size - SPOT_SHADOW_TEXEL_SIZE)"), "{body}");

        let shadows = include_str!("../../vendor/bevy_pbr/src/render/shadows.wesl").replace("\r\n", "\n");
        let fog = include_str!("../../vendor/bevy_pbr/src/volumetric_fog/volumetric_fog.wesl").replace("\r\n", "\n");
        let nif = include_str!("../../nvf-assets/src/nif_material.wesl").replace("\r\n", "\n");
        // Spot lights: both of `shadows.wesl`'s spot calls and the volumetric fog's.
        assert_eq!(shadows.matches("SPOT_SHADOW_TEXEL_SIZE,\n            (*light).soft_shadow_size,\n            true,").count(), 1);
        assert_eq!(shadows.matches("SPOT_SHADOW_TEXEL_SIZE,\n        true,\n    );").count(), 1);
        assert_eq!(fog.matches("SPOT_SHADOW_TEXEL_SIZE,\n        true,\n    );").count(), 1);
        // Directional cascades.
        assert_eq!(shadows.matches("        texel_size,\n        false,\n    );").count(), 1);
        assert_eq!(nif.matches("(*cascade).texel_size, false);").count(), 1);
        assert_eq!(sampling.matches("frag_coord_xy, texel_size, false);").count(), 2);
    }

    #[test]
    fn smooth_sun_tracks_sub_step_clock_and_holds_in_photo_mode() {
        let mut app = App::new();
        app.init_resource::<Assets<ShaderBuffer>>();
        let mut sky = SkyState::default();
        sky.climate.sunrise = (6.0, 7.0);
        sky.climate.sunset = (18.0, 19.0);
        sky.set_hour(10.0, true);
        let init = smooth_sun_value(sky.sun_light_dir());
        let handle = app.world_mut().resource_mut::<Assets<ShaderBuffer>>().add(ShaderBuffer::new(
            vec![init],
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        ));
        app.insert_resource(sky)
            .insert_resource(SmoothSkySun(handle.clone()))
            .insert_resource(nvf_play::photo_mode::PhotoMode::default())
            .add_systems(Update, sync_smooth_sun);

        app.update();
        let at_start = app.world().resource::<Assets<ShaderBuffer>>().get(&handle).unwrap().cast_slice::<[f32; 4]>().unwrap()[0];
        assert_eq!(at_start, init);

        // Advance less than a half-minute step: `sky.hour` stays at 10.0, `smooth_sun` advances.
        // The day stays the sky's own (0): a later day would read as a whole-day wait (#5483)
        // and step the sky's hour.
        let sub_step = 10.0 + 1.0 / 360.0;
        app.world_mut().resource_mut::<SkyState>().follow_game_clock(sub_step, 0.0);
        assert_eq!(app.world().resource::<SkyState>().hour, 10.0);
        let expected = smooth_sun_value(app.world().resource::<SkyState>().sun_light_dir());
        assert_ne!(expected, at_start);
        app.update();
        let after_sub = app.world().resource::<Assets<ShaderBuffer>>().get(&handle).unwrap().cast_slice::<[f32; 4]>().unwrap()[0];
        assert_eq!(after_sub, expected);

        // Holding the view in photo mode freezes the smooth sun buffer until released.
        {
            let mut photo = app.world_mut().resource_mut::<nvf_play::photo_mode::PhotoMode>();
            photo.on = true;
            photo.coop = true;
        }
        let held_step = 10.0 + 2.0 / 360.0;
        app.world_mut().resource_mut::<SkyState>().follow_game_clock(held_step, 0.0);
        app.update();
        let while_held = app.world().resource::<Assets<ShaderBuffer>>().get(&handle).unwrap().cast_slice::<[f32; 4]>().unwrap()[0];
        assert_eq!(while_held, expected);

        // Releasing photo mode catches up to the live clock immediately.
        app.world_mut().resource_mut::<nvf_play::photo_mode::PhotoMode>().on = false;
        let expected_released = smooth_sun_value(app.world().resource::<SkyState>().sun_light_dir());
        assert_ne!(expected_released, expected);
        app.update();
        let after_release = app.world().resource::<Assets<ShaderBuffer>>().get(&handle).unwrap().cast_slice::<[f32; 4]>().unwrap()[0];
        assert_eq!(after_release, expected_released);
    }

    #[test]
    fn update_night_sky_moves_moon_between_half_minute_steps() {
        let mut app = App::new();
        app.init_resource::<Assets<SkyMaterial>>();
        let mut sky = SkyState::default();
        sky.climate.sunrise = (6.0, 7.0);
        sky.climate.sunset = (18.0, 19.0);
        sky.climate.moons = 64;
        sky.set_hour(22.0, true);
        let dir0 = -sky.sun_light_dir();
        assert!(dir0.y > MOON_HIDDEN_Y);
        let moon_mat = app.world_mut().resource_mut::<Assets<SkyMaterial>>().add(moon_material());
        app.insert_resource(sky)
            .insert_resource(nvf_play::photo_mode::PhotoMode::default())
            .add_systems(Update, update_night_sky);
        app.world_mut().spawn((FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 }, Transform::IDENTITY));
        let moon = app
            .world_mut()
            .spawn((
                MoonDisc { phases: vec![None; MOON_PHASES.len()], shown: None },
                MeshMaterial3d(moon_mat),
                Transform::IDENTITY,
            ))
            .id();

        app.update();
        let pos0 = app.world().entity(moon).get::<Transform>().unwrap().translation;
        assert!((pos0 - dir0 * SUN_DISTANCE).length() < 1e-2);

        // Sub-step advance (< 1/120 h): moon transform moves smoothly while `sky.hour` holds.
        // Same day as the sky's (0), so it is not read as a whole-day wait (#5483).
        app.world_mut().resource_mut::<SkyState>().follow_game_clock(22.0 + 1.0 / 360.0, 0.0);
        assert_eq!(app.world().resource::<SkyState>().hour, 22.0);
        let dir1 = -app.world().resource::<SkyState>().sun_light_dir();
        app.update();
        let pos1 = app.world().entity(moon).get::<Transform>().unwrap().translation;
        assert!((pos1 - dir1 * SUN_DISTANCE).length() < 1e-2);
        assert!((pos1 - pos0).length() > 1.0, "moon disc must advance between half-minute steps");
    }

    /// #5857: the Mojave's climate (NVDefaultClimate TNAM: sunrise 06:00-08:00, sunset
    /// 18:00-20:00) with NVWastelandClear's Horizon and Fog columns (FalloutNV.esm WTHR NAM0,
    /// sunrise, day, sunset, night, high noon, midnight).
    fn mojave_dawn_sky(hour: f32) -> SkyState {
        let mut colors = vec![vec![[0u8; 3]; 6]; fnv_world::sky::COLOR_TYPES];
        colors[ColorType::Fog as usize] = vec![[137, 119, 150], [150, 168, 190], [175, 163, 184], [13, 11, 17], [150, 168, 190], [0, 0, 0]];
        colors[ColorType::Horizon as usize] = vec![[184, 156, 157], [221, 233, 236], [219, 192, 174], [71, 71, 88], [221, 233, 236], [43, 200, 213]];
        SkyState {
            climate: Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() },
            weather: Weather { colors, ..Default::default() },
            hour,
            ..Default::default()
        }
    }

    /// A sky with climate `c` at `hour`, for its twilight gate's edge.
    fn sky_at(c: &Climate, hour: f32) -> SkyState {
        SkyState { climate: c.clone(), hour, ..Default::default() }
    }

    /// The twilight gate (clearness 1) at `hour` under `c`, with the edge the sky takes then.
    fn gate_at(c: &Climate, hour: f32) -> f32 {
        crate::atmo_luts::twilight_gate(sky_at(c, hour).twilight_gate_low(), climate_sun_y(c, hour), 1.0)
    }

    /// [`dawn_glow_share`] as it was before #8403, copied: the developer aid's `old` must give it.
    fn hold_before_8403(c: &Climate, hour: f32) -> f32 {
        let h = hour.rem_euclid(24.0);
        if h >= 12.0 || !h.is_finite() {
            return 1.0;
        }
        let begin = c.sunrise.0;
        if h < begin {
            return 0.0;
        }
        ((h - begin) / 0.05).clamp(0.0, 1.0)
    }

    /// The hours from `from` to `to` (both included) half a game minute apart, the steps the
    /// normal clock and the issue's time-lapse samples take (#8403).
    fn half_minutes(from: f64, to: f64) -> Vec<f32> {
        let n = ((to - from) * 120.0).round() as usize;
        (0..=n).map(|i| (from + i as f64 / 120.0) as f32).collect()
    }

    /// `hh:mm:ss` of a game hour, for messages.
    fn clock(h: f32) -> String {
        let s = (f64::from(h).rem_euclid(24.0) * 3600.0).round() as u32;
        format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }

    /// The largest change from one sample to the next and the largest change of that change
    /// (a kink), with the hours they fall at: `(|d|, hour, |dd|, hour)`; `dd` at the middle sample.
    fn steps_of(hours: &[f32], v: &[f32]) -> (f32, f32, f32, f32) {
        let d: Vec<f32> = v.windows(2).map(|w| w[1] - w[0]).collect();
        let (mut big, mut big_at, mut kink, mut kink_at) = (0.0f32, hours[0], 0.0f32, hours[0]);
        for (i, x) in d.iter().enumerate() {
            if x.abs() > big {
                (big, big_at) = (x.abs(), hours[i + 1]);
            }
            if i > 0 && (x - d[i - 1]).abs() > kink {
                (kink, kink_at) = ((x - d[i - 1]).abs(), hours[i]);
            }
        }
        (big, big_at, kink, kink_at)
    }

    /// The hour of the top (`top`) or bottom of the climate's sun path, where the morning and
    /// evening halves meet ([`sun_climbing`]).
    fn turning_hour(c: &Climate, top: bool) -> f32 {
        let day = (c.sunset.1 - c.sunrise.0).clamp(1e-3, 24.0 - 1e-3);
        let t = if top { 0.5 * day } else { day + 0.5 * (24.0 - day) };
        (c.sunrise.0 + t).rem_euclid(24.0)
    }

    /// #5857: the dawn glow is held off until the climate's sunrise begins (05:53 showed a
    /// bright band along the horizon while TNAM still said night); since #8403 it comes in with
    /// the sun's height over [`DAWN_GLOW_RISE_Y`] (06:00 to about 06:16 in the Mojave), and the
    /// evening's glow after sunset end is left as it was. Morning and evening are the halves of
    /// the sun's path (the bottom at 01:00, the top at 13:00 in the Mojave).
    #[test]
    fn dawn_glow_waits_for_the_climates_sunrise() {
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        assert_eq!((turning_hour(&c, false), turning_hour(&c, true)), (1.0, 13.0));
        for h in [1.0, 4.5, 5.65, 5.883, 5.999, 6.0] {
            assert_eq!(dawn_glow_share(&c, h), 0.0, "{h}");
        }
        for h in [6.3, 6.5, 7.0, 11.9, 12.0, 13.5, 19.0, 20.0, 20.2, 23.9, 0.5, 24.0 + 20.1] {
            assert_eq!(dawn_glow_share(&c, h), 1.0, "{h}");
        }
        assert_eq!(dawn_glow_share(&c, 5.883 - 24.0), 0.0, "the hour taken round the clock");
        assert_eq!(dawn_glow_share(&c, f32::NAN), 1.0, "no hour: the glow's own gate decides");
        // Half way up the rise, half the glow.
        let mut a = 6.0f32;
        while climate_sun_y(&c, a) < DAWN_GLOW_RISE_Y / 2.0 {
            a += 1e-4;
        }
        assert!((dawn_glow_share(&c, a) - 0.5).abs() < 0.01, "{}", dawn_glow_share(&c, a));
        // Rising: never a step back while the dawn comes in.
        let mut last = 0.0;
        for i in 0..=400 {
            let v = dawn_glow_share(&c, 5.9 + i as f32 * 0.001);
            assert!(v >= last, "{v} after {last}");
            last = v;
        }
        // The developer aid's old hold: on the clock over three minutes, 0 from midnight.
        SkySteps::scoped(SkySteps::Old, || {
            assert!((dawn_glow_share(&c, 6.0 + DAWN_GLOW_RAMP_HOURS / 2.0) - 0.5).abs() < 1e-4);
            assert_eq!(dawn_glow_share(&c, 6.0 + DAWN_GLOW_RAMP_HOURS), 1.0);
            assert_eq!(dawn_glow_share(&c, 0.5), 0.0);
        });
        // The sky's glow colours: black at 05:53, the weather's sunrise colours from 06:18
        // and its sunset colours at 20:10 (after sunset end, as the original's dusk sky).
        let at = |h: f32| mojave_dawn_sky(h).twilight_colours();
        assert_eq!(at(5.883).horizon, Vec3::ZERO);
        assert_eq!(at(5.883).upper, Vec3::ZERO);
        for h in [6.3, 20.17] {
            assert!(at(h).horizon.min_element() > 0.1 && at(h).upper.min_element() > 0.05, "{h}: {:?}", at(h));
        }
        // So the physical sky draws no glow toward the dawn horizon at 05:53 (the sun 3° under
        // it, inside the glow's own gate).
        let sky = mojave_dawn_sky(5.883);
        let sun = sky.sun_dir().normalize();
        assert!(crate::atmo_luts::twilight_gate(sky.twilight_gate_low(), sun.y, 1.0) > 0.5, "the gate alone would draw it: {}", sun.y);
        let east = Vec3::new(sun.x, 0.0, sun.z).normalize() + Vec3::Y * 0.02;
        assert_eq!(twilight_glow(east, sun, 1.0, sky.twilight_colours()), Vec3::ZERO);
        assert!(twilight_glow(east, sun, 1.0, mojave_dawn_sky(20.17).twilight_colours()).max_element() > 0.0);
        // The log line the smoke scenarios read.
        let line = sky.twilight_line();
        assert!(line.starts_with("twilight glow x0.00 (gate 0.") && line.ends_with(", dawn hold 0.00, sunrise begins 06:00)"), "{line}");
        let dusk = mojave_dawn_sky(20.17).twilight_line();
        assert!(dusk.contains(", dawn hold 1.00, sunrise begins 06:00)") && !dusk.contains("(gate 0.00"), "{dusk}");
    }

    /// #8403: the sun stands at the horizon when the climate's sunrise begins, whatever the
    /// climate (fnv_world::sky::sun_direction: the path's angle is 0 there), so the hold on the
    /// sun's height starts from nothing there; from the bottom of the sun's path to sunrise
    /// begin the hold is 0 in both sets of terms; and at both ends of the morning half the sun
    /// is far from the horizon, so the gate is 0 there with either edge and gate times hold has
    /// no step where the halves meet.
    #[test]
    fn dawn_hold_starts_at_sunrise_begin_for_any_climate() {
        // Sunset end at 17:00 puts the path's lowest point before midnight (23:30).
        assert_eq!(turning_hour(&Climate { sunrise: (6.0, 7.5), sunset: (15.5, 17.0), ..Default::default() }, false), 23.5);
        use crate::atmo_luts::{twilight_gate, TWILIGHT_GATE, TWILIGHT_GATE_LOW_DAWN};
        for (rise, set) in [((6.0, 8.0), (18.0, 20.0)), ((5.5, 7.0), (18.5, 21.0)), ((4.75, 6.5), (19.0, 20.5)), ((7.0, 9.0), (17.0, 19.0)), ((11.75, 13.0), (20.0, 22.0)), ((2.0, 3.0), (22.0, 23.5)), ((6.0, 7.5), (15.5, 17.0))] {
            let c = Climate { sunrise: rise, sunset: set, ..Default::default() };
            let begin = rise.0;
            let y0 = climate_sun_y(&c, begin);
            assert!(y0.abs() < 1e-6, "{rise:?}: the sun's height at sunrise begin is {y0:e}");
            assert_eq!(dawn_glow_share(&c, begin), 0.0, "{rise:?}: nothing at sunrise begin");
            let tick = 1.0 / 7200.0;
            assert!(dawn_glow_share(&c, begin + tick) < 1e-4, "{rise:?}: half a game second later {}", dawn_glow_share(&c, begin + tick));
            let bottom = turning_hour(&c, false);
            let night_to = if begin >= bottom { f64::from(begin) } else { f64::from(begin) + 24.0 };
            for h in half_minutes(f64::from(bottom) + 1.0 / 120.0, night_to - 1.0 / 120.0) {
                assert_eq!(dawn_glow_share(&c, h), 0.0, "{rise:?}: {}", clock(h));
            }
            // Where the halves meet the sun is 81 degrees from the horizon: the gate is 0 there
            // with either edge, so neither the hold's nor the edge's switch shows.
            for top in [false, true] {
                let h = turning_hour(&c, top);
                for t in [h - 1.0 / 120.0, h, h + 1.0 / 120.0] {
                    let y = climate_sun_y(&c, t);
                    assert!(y.abs() > 0.95, "{rise:?} {}: {y}", clock(t));
                    for low in [TWILIGHT_GATE[0], TWILIGHT_GATE_LOW_DAWN] {
                        assert_eq!(twilight_gate(low, y, 1.0), 0.0, "{rise:?} {}", clock(t));
                    }
                }
            }
        }
        // The Mojave at noon and midnight, as main split them: the gate is 0 with both edges.
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        for h in [0.0, 12.0] {
            for low in [TWILIGHT_GATE[0], TWILIGHT_GATE_LOW_DAWN] {
                assert_eq!(twilight_gate(low, climate_sun_y(&c, h), 1.0), 0.0, "{}", clock(h));
            }
        }
        // Main's set: 0 from midnight to sunrise begin.
        SkySteps::scoped(SkySteps::Old, || {
            for h in half_minutes(0.0, 6.0 - 1.0 / 120.0) {
                assert_eq!(dawn_glow_share(&c, h), 0.0, "old {}", clock(h));
            }
        });
    }

    /// #8403: the hold follows the climate's own sun path, not a code mod's sun direction (a
    /// sun pinned under the horizon held the glow at 0 all morning and let it jump to 1 at
    /// noon); and a climate whose sunrise begins at 11:45 has no step at 12:00 in the hold, the
    /// glow's colours or the gate, half a game minute at a time from 11:30 to 13:30.
    #[test]
    fn dawn_hold_ignores_a_mods_sun_and_has_no_noon_step() {
        let mut sky = mojave_dawn_sky(7.0);
        let plain = sky.twilight_colours();
        sky.codemod_override = Some(Box::new(crate::codemod_weather::CodemodSkyOverride { sun_direction_game: Some([1.0, 0.0, -0.05]), ..Default::default() }));
        assert!(sky.sun_dir().normalize().y < 0.0, "the mod's sun is under the horizon");
        let pinned = sky.twilight_colours();
        assert_eq!((pinned.horizon, pinned.upper), (plain.horizon, plain.upper), "the mod's sun does not move the hold");
        assert_eq!(dawn_glow_share(&sky.climate, 7.0), 1.0);

        // Sunrise begins at 11:45 (the hold has reached 1 before noon) and at 11:54 (it is
        // still rising at noon).
        for (begin, rising_at_noon) in [(11.75f32, false), (11.9, true)] {
            let c = Climate { sunrise: (begin, 13.0), sunset: (20.0, 22.0), ..Default::default() };
            let hours = half_minutes(11.5, 13.5);
            let hold: Vec<f32> = hours.iter().map(|&h| dawn_glow_share(&c, h)).collect();
            let product: Vec<f32> = hours.iter().map(|&h| gate_at(&c, h) * dawn_glow_share(&c, h)).collect();
            let colours: Vec<f32> = hours
                .iter()
                .map(|&h| {
                    let mut s = mojave_dawn_sky(h);
                    s.climate = c.clone();
                    s.twilight_colours().horizon.x
                })
                .collect();
            let noon = hours.iter().position(|&h| (h - 12.0).abs() < 1e-4).unwrap();
            for (name, v) in [("hold", &hold), ("gate x hold", &product), ("glow colour", &colours)] {
                let (big, big_at, _, _) = steps_of(&hours, v);
                let d = |i: usize| (v[i + 1] - v[i]).abs();
                let at_noon = d(noon - 1).max(d(noon));
                let around = d(noon - 2).max(d(noon + 1));
                assert!(at_noon <= 1.5 * around + 1e-6, "{begin} {name}: {at_noon} at noon against {around} either side");
                let top = v.iter().copied().fold(0.0f32, f32::max).max(1.0);
                assert!(big <= 0.08 * top, "{begin} {name}: {big} at {}", clock(big_at));
            }
            assert_eq!(hold[noon] < 1.0, rising_at_noon, "{begin}: the hold at noon {}", hold[noon]);
            assert_eq!(*hold.last().unwrap(), 1.0);
        }
    }

    /// #8403: half a game minute at a time through 05:30-06:45 and 19:45-20:45 (the steps the
    /// normal clock and the issue's time-lapse take), the twilight glow's gate times the dawn
    /// hold changes by at most 0.05 of the full glow per step and that change by at most 0.01
    /// (no kink). The hold on the clock before #8403 (the developer aid's `old`) broke both at
    /// 06:00 and 06:03, a sixth of the glow per step switched on and off at once.
    #[test]
    fn dawn_glow_comes_in_without_a_step_or_a_kink() {
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        let product = |hours: &[f32]| -> Vec<f32> { hours.iter().map(|&h| gate_at(&c, h) * dawn_glow_share(&c, h)).collect() };
        for (from, to) in [(5.5, 6.75), (19.75, 20.75)] {
            let hours = half_minutes(from, to);
            let (big, big_at, kink, kink_at) = steps_of(&hours, &product(&hours));
            assert!(big <= 0.05, "{} to {}: {big} in the step to {}", clock(hours[0]), clock(to as f32), clock(big_at));
            assert!(kink <= 0.01, "{} to {}: a kink of {kink} at {}", clock(hours[0]), clock(to as f32), clock(kink_at));
        }
        // The dawn's glow peaks after sunrise, under its full (0.647 at the shipped rise, against
        // 1.0 from 06:03 to 06:06 before #8403: a weaker sunrise glow).
        let dawn = product(&half_minutes(5.5, 6.75));
        let peak = dawn.iter().copied().fold(0.0f32, f32::max);
        assert!((0.6..0.7).contains(&peak), "the dawn's peak {peak}");
        assert_eq!(dawn[..=60].iter().copied().fold(0.0f32, f32::max), 0.0, "nothing before 06:00");
        // The old hold: a sixth of the glow in the step after 06:00, the slope's switch at 06:00
        // and again at 06:03.
        let hours = half_minutes(5.5, 6.75);
        let old = SkySteps::scoped(SkySteps::Old, || product(&hours));
        let (big, _, kink, _) = steps_of(&hours, &old);
        assert!(big > 0.15 && kink > 0.15, "old: {big} {kink}");
        let at = |h: f64| hours.iter().position(|&x| (f64::from(x) - h).abs() < 1e-4).unwrap();
        for h in [6.0, 6.05] {
            let i = at(h);
            let kink = (old[i + 1] - old[i]) - (old[i] - old[i - 1]);
            assert!(kink.abs() > 0.15, "old: the slope switches at {}: {kink}", clock(h as f32));
        }
    }

    /// #8403: in the evening the twilight gate's lower edge is -0.15: the dusk glow fades over
    /// 20:02-20:29 in the Mojave by at most 0.03 of the glow per half game minute (the old edge,
    /// -0.11, took 0.039 and ended at 20:21), a quarter of it is left at 20:20 and none at 20:30
    /// (the original still has western light at 20:20 and is near night by 20:30, #8279). In the
    /// morning the edge stays as before #8403, so the whole morning's gate (which the aerial
    /// perspective's lean takes without a hold) is the old set's bit for bit, 05:20-06:00 among it.
    /// Only the gate: the colour the air leans toward still takes the night floor's blend
    /// (05:44-05:54) and, from 06:00, the dawn hold's glow.
    #[test]
    fn dusk_glow_fades_by_20_30() {
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        let gate = |h: f32| gate_at(&c, h);
        let hours = half_minutes(20.0, 20.0 + 35.0 / 60.0);
        let new: Vec<f32> = hours.iter().map(|&h| gate(h)).collect();
        let old: Vec<f32> = SkySteps::scoped(SkySteps::Old, || hours.iter().map(|&h| gate(h)).collect());
        let (big, big_at, _, _) = steps_of(&hours, &new);
        assert!(big <= 0.03, "{big} in the step to {}", clock(big_at));
        let (old_big, _, _, _) = steps_of(&hours, &old);
        assert!(old_big > 0.035, "the old edge: {old_big}");
        assert!(gate(20.5) < 0.02 && gate(20.0 + 20.0 / 60.0) > 0.2, "20:30 {} 20:20 {}", gate(20.5), gate(20.0 + 20.0 / 60.0));
        assert!(SkySteps::scoped(SkySteps::Old, || gate(20.0 + 20.0 / 60.0)) < 0.05, "the old edge left almost nothing at 20:20");
        for h in half_minutes(5.0 + 20.0 / 60.0, 6.0) {
            assert_eq!(sky_at(&c, h).twilight_gate_low(), crate::atmo_luts::TWILIGHT_GATE_LOW_DAWN);
            assert_eq!(gate(h).to_bits(), SkySteps::scoped(SkySteps::Old, || gate(h)).to_bits(), "the gate of the air's lean at {}", clock(h));
        }
        for h in half_minutes(1.0 + 1.0 / 120.0, 13.0 - 1.0 / 120.0) {
            assert_eq!(gate(h).to_bits(), SkySteps::scoped(SkySteps::Old, || gate(h)).to_bits(), "the morning at {}", clock(h));
        }
        assert_eq!(sky_at(&c, 20.2).twilight_gate_low(), crate::atmo_luts::TWILIGHT_GATE[0]);
    }

    /// [`mojave_dawn_sky`] with the colours the clouds' Physical light reads too: SkyUpper a
    /// deep blue at every hour (so the clearness stays 1 and its blueness switch at a sun height
    /// of 0.08 stays out of the measurement) and Sunlight warm by day, cool at night. Both are
    /// stand-ins for the test, not NVWastelandClear's values: the tests measure steps, not
    /// colours (#8403).
    fn mojave_full_sky(hour: f32) -> SkyState {
        let mut sky = mojave_dawn_sky(hour);
        sky.weather.colors[ColorType::SkyUpper as usize] = vec![[40, 46, 255]; 6];
        sky.weather.colors[ColorType::Sunlight as usize] = vec![[255, 200, 150], [255, 240, 220], [255, 190, 130], [60, 70, 110], [255, 240, 220], [40, 50, 90]];
        sky.weather.colors[ColorType::Sun as usize] = sky.weather.colors[ColorType::Sunlight as usize].clone();
        sky
    }

    /// Rec. 709 luminance of a linear colour.
    fn lum(c: [f32; 3]) -> f32 {
        Vec3::from_array(c).dot(Vec3::new(0.2126, 0.7152, 0.0722))
    }

    /// #8403: the archetype clouds' light turns from the sun's side to the moon's at a sun height
    /// of -0.085 with nothing shown there; the moon's side now comes in over 0.06 of height
    /// (20:16.5-20:28.1 in the Mojave; at dawn it leaves over 05:31.9-05:43.5), so its light (the
    /// moon branch: the clouds' night sun colour times the turn) changes by at most 0.07 of its
    /// largest value per half game minute and the turn's change by at most 0.02 (no kink), at dusk
    /// and at dawn. The old range, 0.03, broke both. The sun's side and the old set are bit for bit
    /// as before.
    #[test]
    fn cloud_moonlight_turns_in_without_a_step() {
        use crate::cloud_archetypes::{cloud_turn_fade, CLOUD_TURN_Y};
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        assert_eq!(cloud_turn_fade(CLOUD_TURN_Y), 0.0, "nothing at the flip");
        assert_eq!(SkySteps::scoped(SkySteps::Old, || cloud_turn_fade(CLOUD_TURN_Y)), 0.0);
        for i in 0..=3000 {
            let y = -0.2 + i as f32 * 1e-4;
            let main = smoothstep(0.0, 0.03, (y + 0.085).abs());
            assert_eq!(SkySteps::scoped(SkySteps::Old, || cloud_turn_fade(y)).to_bits(), main.to_bits(), "old at {y}");
            if y >= CLOUD_TURN_Y {
                assert_eq!(cloud_turn_fade(y).to_bits(), main.to_bits(), "the sun's side at {y}");
            }
        }
        let moon_side = |hours: &[f32]| -> Vec<f32> {
            hours
                .iter()
                .map(|&h| {
                    let y = climate_sun_y(&c, h);
                    if y < CLOUD_TURN_Y { cloud_turn_fade(y) } else { 0.0 }
                })
                .collect()
        };
        for (from, to) in [(20.0 + 10.0 / 60.0, 20.0 + 35.0 / 60.0), (5.0 + 25.0 / 60.0, 5.0 + 50.0 / 60.0)] {
            let hours = half_minutes(from, to);
            let (big, big_at, kink, kink_at) = steps_of(&hours, &moon_side(&hours));
            assert!(big <= 0.07 && kink <= 0.02, "{}: {big} at {}, a kink of {kink} at {}", clock(hours[0]), clock(big_at), clock(kink_at));
            let (big, _, kink, _) = steps_of(&hours, &SkySteps::scoped(SkySteps::Old, || moon_side(&hours)));
            assert!(big > 0.1 && kink > 0.03, "old {}: {big} {kink}", clock(hours[0]));
        }
        // The moon branch: the clouds' night sun colour (the weather's Sunlight below the
        // horizon, times the moon's gain) times the turn.
        let hours = half_minutes(20.0 + 10.0 / 60.0, 20.0 + 35.0 / 60.0);
        let moon = |steps: SkySteps| -> (Vec<f32>, f32) {
            SkySteps::scoped(steps, || {
                let mut biggest = 0.0f32;
                let v = hours
                    .iter()
                    .map(|&h| {
                        let sky = mojave_full_sky(h);
                        let y = sky.sun_dir().normalize_or(Vec3::Y).y;
                        if y >= CLOUD_TURN_Y {
                            return 0.0;
                        }
                        let light = lum(sky.physical_cloud_light().sun);
                        biggest = biggest.max(light);
                        cloud_turn_fade(y) * light
                    })
                    .collect();
                (v, biggest)
            })
        };
        let (new, full) = moon(SkySteps::Smooth);
        assert!(full > 0.0);
        let (big, big_at, _, _) = steps_of(&hours, &new);
        assert!(big <= 0.07 * full, "{} of the moonlight at {}", big / full, clock(big_at));
        let (old, full) = moon(SkySteps::Old);
        let (big, _, _, _) = steps_of(&hours, &old);
        assert!(big > 0.09 * full, "old: {}", big / full);
    }

    /// #8403: the archetype clouds' light direction is unchanged, bit for bit, at every hour of the
    /// dusk and dawn windows and in both sets (it flips by 180 degrees at the turn, sun height
    /// -0.085: a known limit, see cloud_archetypes.rs `cloud_light_dir`); the march's
    /// `sunset_graze`, as the shader computes it from the direction's height times the uniform's
    /// `wind.w` (clamped as the shader clamps it), has no step: 0 at the turn from both sides,
    /// at most 0.012 per half game second and 0.3 per half game minute, where the old set jumps
    /// from 0.38 to 0.54.
    #[test]
    fn cloud_light_direction_is_unchanged_and_the_graze_has_no_step() {
        use crate::cloud_archetypes::{cloud_graze_fade, cloud_light_dir, CLOUD_TURN_Y};
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        let sun = |h: f32| sky_at(&c, h).sun_dir().normalize_or(Vec3::Y);
        // The march's graze (cloud_archetype_march.wesl `sunset_graze`; the lab's `sunset` 1).
        let graze = |h: f32| {
            let ly = cloud_light_dir(sun(h)).y;
            smoothstep(0.18, 0.0, ly) * smoothstep(-0.085, -0.025, ly) * (1.0 * cloud_graze_fade(sun(h).y)).clamp(0.0, 2.5)
        };
        // Main's direction, copied.
        let main_dir = |s: Vec3| {
            if s.y >= -0.085 {
                Vec3::new(s.x, s.y.max(-0.06), s.z).normalize()
            } else {
                Vec3::new(-s.x, (-s.y).max(0.05), -s.z).normalize()
            }
        };
        let bits = |v: Vec3| v.to_array().map(f32::to_bits);
        for (from, to) in [(20.0 + 5.0 / 60.0, 20.0 + 35.0 / 60.0), (5.0 + 25.0 / 60.0, 5.0 + 55.0 / 60.0)] {
            for (steps_per_hour, graze_bound) in [(7200.0, 0.012f32), (120.0, 0.3)] {
                let n = ((to - from) * steps_per_hour) as usize;
                let hours: Vec<f32> = (0..=n).map(|i| (from + i as f64 / steps_per_hour) as f32).collect();
                for &h in &hours {
                    let s = sun(h);
                    assert_eq!(bits(cloud_light_dir(s)), bits(main_dir(s)), "{}", clock(h));
                    assert_eq!(bits(SkySteps::scoped(SkySteps::Old, || cloud_light_dir(s))), bits(main_dir(s)), "old at {}", clock(h));
                }
                let g: Vec<f32> = hours.iter().map(|&h| graze(h)).collect();
                let (big, big_at, _, _) = steps_of(&hours, &g);
                assert!(big <= graze_bound, "graze every {} h: {big} at {}", 1.0 / steps_per_hour, clock(big_at));
            }
        }
        // At the turn the graze is 0 from both sides; the old set jumps there.
        let mut a = 20.25f32;
        while sun(a).y >= CLOUD_TURN_Y {
            a += 1.0 / 72000.0;
        }
        let (before, after) = (a - 2.0 / 72000.0, a + 1.0 / 72000.0);
        assert!(graze(before) < 1e-3 && graze(after) < 1e-3, "{} {}", graze(before), graze(after));
        let old_jump = SkySteps::scoped(SkySteps::Old, || (graze(after) - graze(before)).abs());
        assert!(old_jump > 0.1, "the old set's graze jump {old_jump}");
    }

    /// `physical_horizon_color` without its night floor: the weather's Fog blended toward the
    /// physical sky 4 degrees up across the sun plus its twilight glow; and the Fog itself.
    fn horizon_without_floor(sky: &SkyState) -> (Vec3, Vec3) {
        let sun = sky.sun_dir().normalize_or(Vec3::Y);
        let clearness = sky.physical_sky_clearness();
        let w = smoothstep(0.10, 0.85, clearness);
        let perp = Vec3::new(-sun.z, 0.0, sun.x).normalize_or(Vec3::X);
        let ray = (perp * 0.9975 + Vec3::Y * 0.07).normalize();
        let phys = eval_physical_sky(ray, sun, clearness) + twilight_glow(ray, sun, clearness, sky.twilight_colours());
        let level = sky.sky_scale() * (0.45 + 0.90 * smoothstep(-0.04, 0.25, sun.y));
        let fog = Vec3::from_array(sky.color(ColorType::Fog));
        let floor = (fog * level).lerp(fog * (1.0 - smoothstep(-0.10, -0.31, sun.y)), w);
        ((fog * level).lerp(phys, w), floor)
    }

    /// #8403: the horizon colour's night floor (at least the weather's Fog) comes in over sun
    /// heights -0.03 to -0.08 instead of switching at -0.05 in one sky step: continuous where
    /// main's switched (05:50:18 and 20:09:42 in the Mojave), and over 05:30-06:00 and
    /// 20:00-20:30 its change per half game minute and that change's change stay within what
    /// the colour's own parts move plus a small share of the floor's gap. The developer aid's
    /// `old` is main's switch, bit for bit. Prints the floor's gap at the switch.
    #[test]
    fn horizon_colour_night_floor_has_no_step() {
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        let colour = |h: f32| Vec3::from_array(mojave_full_sky(h).physical_horizon_color());
        // Each set against its own formula, bit for bit.
        for steps in [SkySteps::Smooth, SkySteps::Old] {
            SkySteps::scoped(steps, || {
                for h in half_minutes(5.5, 6.0).into_iter().chain(half_minutes(20.0, 20.5)) {
                    let sky = mojave_full_sky(h);
                    let (bare, fog) = horizon_without_floor(&sky);
                    let y = sky.sun_dir().normalize_or(Vec3::Y).y;
                    let want = match steps {
                        SkySteps::Old if y < -0.05 => bare.max(fog),
                        SkySteps::Old => bare,
                        SkySteps::Smooth if horizon_night_floor(y) > 0.0 => bare.lerp(bare.max(fog), horizon_night_floor(y)),
                        SkySteps::Smooth => bare,
                    };
                    assert_eq!(colour(h).to_array().map(f32::to_bits), want.to_array().map(f32::to_bits), "{steps:?} {}", clock(h));
                }
            });
        }
        // Where main switched: the hour the sun crosses -0.05 (bisected to the f32 hour's
        // resolution), compared 0.036 game seconds either side.
        for (lo, hi) in [(5.75f32, 5.95f32), (20.05, 20.25)] {
            let (mut a, mut b) = (lo, hi);
            for _ in 0..40 {
                let m = 0.5 * (a + b);
                if (climate_sun_y(&c, m) < -0.05) == (climate_sun_y(&c, a) < -0.05) {
                    a = m;
                } else {
                    b = m;
                }
            }
            let (before, after) = (a - 1e-5, b + 1e-5);
            let jump = (colour(after) - colour(before)).abs().max_element();
            assert!(jump < 1e-4, "{}: {jump}", clock(a));
            let old_jump = SkySteps::scoped(SkySteps::Old, || (colour(after) - colour(before)).abs().max_element());
            let (bare, fog) = SkySteps::scoped(SkySteps::Old, || horizon_without_floor(&mojave_full_sky(a)));
            let gap = (fog - bare).max(Vec3::ZERO).max_element();
            println!("horizon night floor at {}: main's switch moved the colour by {old_jump:.5} (the floor's gap {gap:.5}), now {jump:.6}", clock(a));
            assert!((old_jump - gap).abs() < 1e-3 + 0.02 * gap, "main's switch is the gap: {old_jump} {gap}");
        }
        // Half a game minute at a time.
        for (from, to) in [(5.5, 6.0), (20.0, 20.5)] {
            let hours = half_minutes(from, to);
            let parts: Vec<(Vec3, Vec3)> = hours.iter().map(|&h| horizon_without_floor(&mojave_full_sky(h))).collect();
            let mut own = 0.0f32;
            let mut gap = 0.0f32;
            for (i, (bare, fog)) in parts.iter().enumerate() {
                gap = gap.max((*fog - *bare).max(Vec3::ZERO).max_element());
                if i > 0 {
                    own = own.max((*bare - parts[i - 1].0).abs().max_element() + (*fog - parts[i - 1].1).abs().max_element());
                }
            }
            println!("horizon night floor {} to {}: the floor's largest gap {gap:.5}, the parts' largest step {own:.6}", clock(hours[0]), clock(to as f32));
            // At dawn the glow is held off, so the bare physical horizon is under the Fog and the
            // floor has something to blend: the bounds below are not met by an empty floor. (At
            // dusk the glow keeps the horizon above the Fog, so the gap there may be nothing.)
            if from < 12.0 {
                assert!(gap > 0.01, "the dawn floor's gap {gap}: the test would pass without a floor");
            }
            for ch in 0..3 {
                let v: Vec<f32> = hours.iter().map(|&h| colour(h)[ch]).collect();
                let (big, big_at, kink, kink_at) = steps_of(&hours, &v);
                assert!(big <= 2.0 * own + 0.1 * gap + 1e-6, "{} ch {ch}: {big} at {} (own {own}, gap {gap})", clock(hours[0]), clock(big_at));
                assert!(kink <= 5.0 * own + 0.05 * gap + 1e-6, "{} ch {ch}: a kink of {kink} at {} (own {own}, gap {gap})", clock(hours[0]), clock(kink_at));
            }
        }
    }

    /// #8403: a table for reading, not a check (it asserts only that every value is finite).
    /// Run it with
    /// `cargo test -p nvforever --release --lib sky_steps_table_8403 -- --nocapture`.
    /// Per half game minute through 05:30-06:45 (the issue's dawn camera, heading 97 pitch 9)
    /// and 19:30-20:45 (its dusk camera, heading 278 pitch 10), on the Mojave test sky (clearness
    /// 1): the sun's height; the twilight gate, the dawn hold and their product; along the
    /// camera's centre and 15 degrees above it (inside the upper rows the issue metered) the
    /// physical sky's luminance split into single scattering, multiple scattering (the
    /// multi-scatter table's share) and the night floor, the change of ln of the whole and of the
    /// multiple part from the row before, and the twilight glow's luminance there; the clouds'
    /// Physical light (horizon, overhead, their sun) with the turn and the moon branch (turn
    /// times their sun, below the turn); the horizon colour's luminance; and the gate x hold and
    /// the centre's glow with the developer aid's `old`. The multi-scatter table's knots (sun
    /// height ±0.0323, ±0.0968) fall at 05:41.3, 05:53.8, 06:08.7, 06:26.2 and 19:51.3, 20:06.2,
    /// 20:18.7, 20:31.3 in the Mojave: a kink in the `dlnMS` column there says the table's
    /// interpolation shows.
    #[test]
    fn sky_steps_table_8403() {
        use crate::cloud_archetypes::{cloud_turn_fade, CLOUD_TURN_Y};
        let cam = |heading: f32, pitch: f32| Quat::from_euler(EulerRot::YXZ, -heading.to_radians(), pitch.to_radians(), 0.0) * Vec3::NEG_Z;
        for (name, from, to, heading, pitch) in [("dawn", 5.5, 6.75, 97.0f32, 9.0f32), ("dusk", 19.5, 20.75, 278.0, 10.0)] {
            let dirs = [cam(heading, pitch), cam(heading, pitch + 15.0)];
            println!("\n#8403 {name}: heading {heading} pitch {pitch} (centre) and pitch {} (above); luminances linear", pitch + 15.0);
            println!(
                "{:>8} {:>8} | {:>5} {:>5} {:>5} | {:>9} {:>9} {:>9} {:>9} {:>7} {:>7} {:>8} | {:>9} {:>9} {:>9} {:>8} | {:>8} {:>8} {:>8} {:>5} {:>8} | {:>8} | {:>5} {:>8}",
                "time", "sun_y", "gate", "hold", "g*h", "L", "L_ss", "L_ms", "L_night", "dlnL", "dlnMS", "glow", "L+15", "ss+15", "ms+15", "glow+15", "c_hor", "c_up", "c_sun", "turn", "moon", "horizon", "o_g*h", "o_glow"
            );
            let mut last: Option<(f32, f32)> = None;
            for h in half_minutes(from, to) {
                let sky = mojave_full_sky(h);
                let sun = sky.sun_dir().normalize_or(Vec3::Y);
                let clearness = sky.physical_sky_clearness();
                let gate = crate::atmo_luts::twilight_gate(sky.twilight_gate_low(), sun.y, 1.0);
                let hold = dawn_glow_share(&sky.climate, h);
                let parts = |d: Vec3| crate::atmo_luts::eval_physical_sky_parts(d, sun, clearness).map(|v| lum(v.to_array()));
                let glow = |d: Vec3, colours| lum(twilight_glow(d, sun, clearness, colours).to_array());
                let [ss, ms, night] = parts(dirs[0]);
                let whole = ss + ms + night;
                let [ss_up, ms_up, night_up] = parts(dirs[1]);
                let (dln, dln_ms) = last.map_or((0.0, 0.0), |(l, m)| ((whole / l).ln(), (ms / m.max(1e-12)).ln()));
                last = Some((whole, ms.max(1e-12)));
                let light = sky.physical_cloud_light();
                let turn = cloud_turn_fade(sun.y);
                let moon = if sun.y < CLOUD_TURN_Y { turn * lum(light.sun) } else { 0.0 };
                let horizon = lum(sky.physical_horizon_color());
                let colours = sky.twilight_colours();
                let (old_gh, old_glow) = SkySteps::scoped(SkySteps::Old, || {
                    (crate::atmo_luts::twilight_gate(sky.twilight_gate_low(), sun.y, 1.0) * dawn_glow_share(&sky.climate, h), glow(dirs[0], sky.twilight_colours()))
                });
                let row = [
                    sun.y, gate, hold, gate * hold, whole, ss, ms, night, dln, dln_ms, glow(dirs[0], colours), ss_up + ms_up + night_up, ss_up, ms_up, glow(dirs[1], colours),
                    lum(light.horizon), lum(light.upper), lum(light.sun), turn, moon, horizon, old_gh, old_glow,
                ];
                assert!(row.iter().all(|v| v.is_finite()), "{}: {row:?}", clock(h));
                println!(
                    "{:>8} {:>8.4} | {:>5.3} {:>5.3} {:>5.3} | {:>9.3e} {:>9.3e} {:>9.3e} {:>9.3e} {:>7.4} {:>7.4} {:>8.4} | {:>9.3e} {:>9.3e} {:>9.3e} {:>8.4} | {:>8.4} {:>8.4} {:>8.4} {:>5.3} {:>8.4} | {:>8.4} | {:>5.3} {:>8.4}",
                    clock(h), row[0], row[1], row[2], row[3], row[4], row[5], row[6], row[7], row[8], row[9], row[10], row[11], row[12], row[13], row[14], row[15], row[16], row[17], row[18], row[19], row[20], row[21], row[22]
                );
            }
        }
        // The dawn glow's strength by rise: gate x hold's peak, when, its time integral over
        // 05:30-07:00 (gate-hours, 1/1200 h steps) and its largest change per half game minute;
        // main's clock hold for comparison.
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        println!("\n#8403 dawn glow by rise (gate x hold, Mojave): peak, at, integral 05:30-07:00 in gate-hours, largest step per half minute");
        let main_c = c.clone();
        type Row = (String, Box<dyn Fn(f32) -> f32>);
        let mut rows: Vec<Row> = vec![("main (clock)".to_string(), Box::new(move |h| SkySteps::scoped(SkySteps::Old, || gate_at(&main_c, h) * dawn_glow_share(&main_c, h))))];
        for rise in [0.03f32, 0.04, 0.05, 0.06] {
            let c = c.clone();
            rows.push((format!("rise {rise:.2}"), Box::new(move |h| gate_at(&c, h) * dawn_hold(&c, h, rise))));
        }
        for (name, f) in &rows {
            let fine: Vec<f32> = (0..=1800).map(|i| (5.5 + f64::from(i) / 1200.0) as f32).collect();
            let v: Vec<f32> = fine.iter().map(|&h| f(h)).collect();
            let integral: f32 = v.iter().sum::<f32>() / 1200.0;
            let (i, peak) = v.iter().copied().enumerate().fold((0, 0.0f32), |a, (i, x)| if x > a.1 { (i, x) } else { a });
            let steps = half_minutes(5.5, 7.0);
            let (big, _, _, _) = steps_of(&steps, &steps.iter().map(|&h| f(h)).collect::<Vec<f32>>());
            assert!(peak.is_finite() && integral.is_finite() && big.is_finite());
            println!("{name:>14}: peak {peak:.3} at {}, integral {integral:.4}, largest step {big:.4}", clock(fine[i]));
        }
    }

    /// #8403: the developer aid's `old` gives the hold and the glow's colours as they were computed
    /// them before #8403, bit for bit, at dawn and dusk and through the whole day (its
    /// 00:00/12:00 key split); the evening's colours (20:17) are the same in both sets.
    #[test]
    fn sky_steps_old_gives_the_hold_and_colours_as_before() {
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        let bits = |t: crate::atmo_luts::TwilightColours| [t.horizon.to_array(), t.upper.to_array()].map(|v| v.map(f32::to_bits));
        // The dawn and dusk half minute by half minute, and the whole day every quarter hour
        // (main's morning and evening keys split at 00:00 and 12:00).
        let day = (0..96).map(|i| i as f32 * 0.25);
        for h in half_minutes(5.5, 6.75).into_iter().chain(half_minutes(19.75, 20.75)).chain(day).chain([11.999, 12.0, 23.999]) {
            let sky = mojave_dawn_sky(h);
            SkySteps::scoped(SkySteps::Old, || {
                assert_eq!(dawn_glow_share(&c, h).to_bits(), hold_before_8403(&c, h).to_bits(), "{}", clock(h));
                let key = if h < 12.0 { 7.0 } else { 19.0 };
                let scale = sky.sky_scale() * hold_before_8403(&c, h);
                let want = crate::atmo_luts::TwilightColours {
                    horizon: Vec3::from_array(sky.color_at(ColorType::Horizon, key)) * scale,
                    upper: Vec3::from_array(sky.color_at(ColorType::Fog, key)) * scale,
                    gate_low: crate::atmo_luts::TWILIGHT_GATE_LOW_BEFORE_8403,
                };
                assert_eq!(bits(sky.twilight_colours()), bits(want), "{}", clock(h));
                assert_eq!(sky.twilight_colours().gate_low, want.gate_low);
            });
        }
        let dusk = mojave_dawn_sky(20.0 + 17.0 / 60.0);
        let old = SkySteps::scoped(SkySteps::Old, || dusk.twilight_colours());
        let new = SkySteps::scoped(SkySteps::Smooth, || dusk.twilight_colours());
        assert_eq!(bits(old), bits(new), "the evening's glow colours at 20:17");
        assert!(new.horizon.min_element() > 0.1, "{new:?}");
    }

    /// The developer aid's text, strictly: `old` (any case, spaces round it trimmed) or
    /// `rise=<y>` with `<y>` a number in range; anything else is an error and the run keeps the
    /// defaults.
    #[test]
    fn sky_steps_aid_reads_old_and_rise() {
        assert_eq!(SKY_STEPS_AID, "NVF_PLAY_DEBUG_SKY_STEPS", "the name the docs and the time-lapse commands use");
        let parse = SkyStepsAid::parse;
        let old = SkyStepsAid { steps: SkySteps::Old, ..SkyStepsAid::DEFAULT };
        let smooth = |rise: f32| SkyStepsAid { steps: SkySteps::Smooth, rise };
        assert_eq!(parse(None), Ok(SkyStepsAid::DEFAULT));
        assert_eq!(parse(Some("")), Ok(SkyStepsAid::DEFAULT));
        assert_eq!(parse(Some("  ")), Ok(SkyStepsAid::DEFAULT));
        assert_eq!(parse(Some(" OLD ")), Ok(old));
        assert_eq!(parse(Some("old")), Ok(old));
        assert_eq!(parse(Some("rise=0.04")), Ok(smooth(0.04)));
        assert_eq!(parse(Some(" rise=0.3 ")), Ok(smooth(0.3)));
        assert_eq!(parse(Some("rise=0.005")), Ok(smooth(0.005)));
        for bad in ["1", "new", "rise", "rise=", "rise=x", "rise=0.04x", "rise= 0.04", "RISE=0.04", "rise=0", "rise=-0.04", "rise=0.31", "rise=NaN", "rise=inf", "old,rise=0.04", "rise=0.04,old",
            "rise=0.04,0.05", "rise=0.04;", "rise=0.04,rise=0.05"] {
            assert!(parse(Some(bad)).is_err(), "{bad:?} must be refused");
        }
        assert_eq!(SkyStepsAid::get(), SkyStepsAid::DEFAULT, "tests take the defaults");
        // The rise moves the hold: a smaller rise brings the glow in sooner.
        let c = Climate { sunrise: (6.0, 8.0), sunset: (18.0, 20.0), ..Default::default() };
        assert!(dawn_hold(&c, 6.1, 0.04) > dawn_hold(&c, 6.1, DAWN_GLOW_RISE_Y));
        assert_eq!(dawn_hold(&c, 6.1, DAWN_GLOW_RISE_Y).to_bits(), dawn_glow_share(&c, 6.1).to_bits());
    }

    /// #7797: the calendar's day count goes up by exactly one at every midnight the simulation
    /// rolls: every real date (month and year ends included), and dates a script could write
    /// that are not dates, NaN and infinite parts among them, read as the roll reads them.
    #[test]
    fn calendar_day_count_steps_one_at_every_midnight() {
        use fnv_sim::clock::{days_in_month, Calendar};
        let count = |c: &Calendar| calendar_day_count(c.year as i64, c.month as i64, c.day as i64);
        let real = (0..12).flat_map(|m| (1..=days_in_month(2281, m)).map(move |d| (2281.0, m as f32, d as f32)));
        let odd = [
            (2281.0, 1.0, 31.0),
            (2281.0, 11.0, 40.0),
            (2281.0, 0.0, 0.0),
            (2281.0, 12.0, 31.0),
            (2281.0, -1.0, 31.0),
            (2281.0, 9.0, f32::NAN),
            (2281.0, f32::INFINITY, 18.0),
            (2281.0, 9.0, f32::INFINITY),
            (f32::NAN, 9.0, 18.0),
        ];
        for (year, month, day) in real.chain(odd) {
            let c = Calendar { year, month, day, hour: 23.0, days_passed: 5.0 };
            let n = c.advance(2.0);
            assert_eq!(count(&n) - count(&c), 1.0, "{year} {month} {day} -> {} {} {}", n.year, n.month, n.day);
        }
        assert_eq!(calendar_day_count(2282, 0, 1) - calendar_day_count(2281, 11, 31), 1.0, "the end of a year");
    }

    /// #7797: the clock takes GameHour as the frame's `FineClock::advance` does: set to 25 at
    /// 23:00 (the date rolls at the next advance) or to -1 (counted up to 0, no roll), it moves
    /// by what was set and then by the frames' time only; an hour that is not finite counts as
    /// 0; absurd parts are not noted.
    #[test]
    fn day_clock_takes_the_hour_as_the_frame_clock_does() {
        use fnv_sim::clock::{Calendar, FineClock};
        let at_23 = Calendar { year: 2281.0, month: 9.0, day: 18.0, hour: 23.0, days_passed: 5.0 };
        let base = calendar_day_count(2281, 9, 18) * 24.0;
        for set in [25.0f32, -1.0] {
            let mut sky = SkyState::default();
            sky.note_calendar(&at_23, 1);
            assert_eq!(sky.clock_hours(), base + 23.0);
            let mut c = Calendar { hour: set, ..at_23 };
            sky.note_calendar(&c, 1);
            assert_eq!(sky.clock_hours(), base + f64::from(set), "GameHour set to {set}");
            let mut fine = FineClock::default();
            for _ in 0..400 {
                let prev = sky.clock_hours();
                c = fine.advance(c, 0.005);
                sky.note_calendar(&c, 1);
                assert!((sky.clock_hours() - prev - 0.005).abs() < 1e-3, "set to {set}: {prev} -> {} at {} h on day {}", sky.clock_hours(), c.hour, c.day);
            }
            assert_eq!(c.day, if set > 24.0 { 19.0 } else { 18.0 }, "25 rolls the date at the next advance, -1 does not");
        }
        for hour in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut sky = SkyState::default();
            sky.note_calendar(&at_23, 1);
            assert_eq!(sky.clock_hours(), base + 23.0);
            sky.note_calendar(&Calendar { hour, ..at_23 }, 1);
            assert_eq!(sky.clock_hours(), base, "a GameHour of {hour} counts as 0");
        }
        let mut sky = SkyState::default();
        sky.note_calendar(&at_23, 1);
        sky.note_calendar(&Calendar { hour: 0.0, ..at_23 }, 1);
        sky.note_calendar(&Calendar { year: 1e12, ..at_23 }, 1);
        sky.note_calendar(&Calendar { hour: 1e12, ..at_23 }, 1);
        assert_eq!(sky.clock_hours(), base, "absurd parts are not noted");
    }

    #[test]
    fn preview_hour_saves_and_restores_without_rolling_weather() {
        let mut sky = SkyState {
            climate: Climate { volatility: 255, ..Default::default() },
            hour: 12.25,
            sun_hour: Some(12.26),
            clock_running: true,
            days_passed: 7.0,
            rng: DEFAULT_WEATHER_SEED,
            ..Default::default()
        };
        assert!(!sky.is_previewing_hour());
        assert_eq!(sky.clear_preview_hour(), None);

        // Non-finite input is rejected without entering preview mode.
        assert!(!sky.set_preview_hour(f32::NAN));
        assert!(!sky.is_previewing_hour());

        // Outdoors preview scrubs live without rolling weather or mutating days_passed/rng.
        assert!(sky.set_preview_hour(18.5));
        assert!(sky.is_previewing_hour());
        assert_eq!(sky.preview_saved_hour(), Some(12.25));
        assert_eq!(sky.hour, 18.5);
        assert_eq!(sky.sun_light_hour(), 18.5);
        assert!(!sky.clock_running);
        assert_eq!((sky.days_passed, sky.rolls, sky.rng), (7.0, 0, DEFAULT_WEATHER_SEED));

        // Second scrub updates hour while preserving the original saved hour.
        assert!(sky.set_preview_hour(23.25));
        assert_eq!(sky.preview_saved_hour(), Some(12.25));
        assert_eq!(sky.hour, 23.25);

        // Clearing restores exact saved (hour, sun_hour, clock_running).
        assert_eq!(sky.clear_preview_hour(), Some(12.25));
        assert!(!sky.is_previewing_hour());
        assert_eq!((sky.hour, sky.sun_hour, sky.clock_running), (12.25, Some(12.26), true));

        // Rebuilding a sky mid-preview (`worldspace.rs::carry_sky`) keeps the real clock,
        // sub-step `sun_hour`, and `(clock_ahead, fade_given)` intact.
        sky.clock_ahead = 0.004;
        sky.look.fade_given = 0.002;
        assert!(sky.set_preview_hour(19.0));
        assert_eq!(sky.real_hour(), 12.25);
        let mut rebuilt = SkyState { hour: sky.real_hour(), ..Default::default() };
        rebuilt.carry_weather_from(&sky);
        rebuilt.carry_clock_from(&sky);
        assert_eq!((rebuilt.clock_running, rebuilt.sun_hour, rebuilt.clock_ahead, rebuilt.look.fade_given), (true, Some(12.26), 0.004, 0.002));
        assert!(rebuilt.set_preview_hour(sky.hour));
        assert_eq!(rebuilt.clear_preview_hour(), Some(12.25));
        assert_eq!((rebuilt.hour, rebuilt.sun_hour, rebuilt.clock_running), (12.25, Some(12.26), true));

        // Entering an interior clears any active preview and refuses new ones.
        assert!(sky.set_preview_hour(6.5));
        sky.set_interior(Some(fnv_world::lighting::CellLighting::default()));
        assert!(!sky.is_previewing_hour());
        assert_eq!(sky.hour, 12.25);
        assert!(!sky.set_preview_hour(20.0));
        assert_eq!(sky.hour, 12.25);

        // `follow_climate` / `eligible_now` read `real_hour()` during preview, so scrubbing
        // daytime -> night never flips `VNight`-gated weathers or triggers volatility rolls.
        let mut gated = SkyState {
            climate: Climate { volatility: 255, ..Default::default() },
            weather: Weather { form_id: 1, ..Default::default() },
            hour: 12.25,
            days_passed: 7.0,
            choices: vec![
                Choice { weather: Weather { form_id: 1, ..Default::default() }, chance: 100, global: None },
                Choice {
                    weather: Weather { form_id: 2, ..Default::default() },
                    chance: 100,
                    global: Some(Gate { id: 99, edid: Some("VNight".into()), stored: Some(0.0) }),
                },
            ],
            pick: 1,
            rng: DEFAULT_WEATHER_SEED,
            ..Default::default()
        };
        gated.place(Some(None), true);
        let (rolls_before, rng_before, idx_before) = (gated.rolls, gated.rng, gated.hour_index);
        assert!(gated.set_preview_hour(23.0));
        gated.set_live_global(100, 1.0);
        gated.release_script_weather();
        assert_eq!(
            (gated.rolls, gated.rng, gated.hour_index, gated.pick),
            (rolls_before, rng_before, idx_before, 1),
            "previewing night must not flip VNight gates or advance volatility hour_index"
        );

        // Gameplay stealth detection & `GetCurrentSkyColor` read `real_hour()` during preview.
        let mut lit = mojave_dawn_sky(12.25);
        let day_sun_dir = lit.real_sun_dir_game();
        let day_fog = lit.color_bytes(ColorType::Fog);
        assert!(lit.set_preview_hour(23.0));
        assert_eq!(lit.real_sun_dir_game(), day_sun_dir, "real_sun_dir_game stays at real hour");
        assert_ne!(lit.sun_dir_game(), day_sun_dir, "visual sun_dir_game moves to preview hour");
        assert_eq!(lit.color_bytes(ColorType::Fog), day_fog, "color_bytes stays at real hour");
    }
}
