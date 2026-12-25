//! Impact decals (docs/spec-notes/impact-decals.md): the mark a shot leaves where it
//! lands, a bullet hole in a wall, a scorch on the ground, blood on a body. Every
//! [`ImpactFx`] whose IPCT has a texture set and decal data (the IPCT's own `DODT`, else
//! the texture set's: `fnv_combat::fx::FxForms::decal`) leaves one.
//!
//! - **Drawn as a forward decal** (Bevy's `ForwardDecal`): a square lying on the surface
//!   at the point, facing along the surface's normal, that shows on whatever the depth
//!   prepass holds within the decal data's depth of its plane, fading towards that depth
//!   [hypothesis: "Depth: How far from the point of impact the decal renders",
//!   documented: GECK wiki ImpactData]. Only the main camera draws it ([`DECAL_LAYER`]):
//!   it needs the camera's depth prepass.
//! - **Its look**: one quarter of the texture set's base image, picked at random (the
//!   decal textures hold four marks in a 2 × 2 grid) [hypothesis, impact-decals.md §2];
//!   times the decal colour; the texture set's normal map; specular exponent the decal's
//!   shininess, none with "No Specular Map". Turned about the normal at random [design].
//! - **Its size**: a square, its side between the decal data's min and max width
//!   (`DecalData::side`) [design, impact-decals.md §2].
//! - **On an actor** it lies on the drawn body, not where the shot met the actor's hit
//!   volume: the shot's line is cast against the actor's drawn shapes as they are posed
//!   now (skinned on the CPU, [`ray_shape`]), and the decal goes where the line first
//!   meets one, facing along that triangle's normal [design: the owner's playtest list 7
//!   item 27, the decals floated off the bodies and turned wrong, as they lay on the hit
//!   capsules]. A line that meets no drawn shape leaves no decal. It hangs from the
//!   actor's skeleton bone nearest that point, so it moves with the body
//!   (Fallout_default.ini `bDecalsOnSkinnedGeometry=1`); with no skeleton drawn (the player
//!   in first person) there is none. Fewer than the game's [design: the owner, "tone
//!   down"]: at most [`MAX_PER_ACTOR`] alive on one actor, one each [`ACTOR_GAP`]
//!   seconds, no wider than [`ACTOR_MAX_SIDE`] and thin ([`ACTOR_DEPTH`]) so a flat mark
//!   does not show past a limb's curve. Elsewhere it hangs from the drawn cell it lies
//!   in, none outside the drawn cells.
//! - **Blood on the world behind a shot actor** ([`ImpactFx::splatter`], combat's
//!   `world_blood`, impact-decals.md §4a) is a world decal like a bullet hole's, counted
//!   on its own in the log.
//! - **Not kept** (the owner, 2026-10-20: "make sure the scorch marks and bullet holes
//!   arent persistent i dont want to jam up the engine remembering all these"): decals
//!   are only drawn entities, never saved nor remembered by a cell; they go with their
//!   cell when it unloads (or their actor), bounded by the world limit and hard ceiling.
//! - **How many and how long** (impact-decals.md §3, #3776): at most [`MAX_DECALS_PER_FRAME`]
//!   new ones a frame; a decal on the world stays until more than [`DecalConfig::world_limit`]
//!   non-fading world decals are alive (default [`MAX_DECALS`] = 100, matching `uMaxDecals`
//!   observed in the original's `FalloutPrefs.ini`), at which point the oldest start counting
//!   down [`DECAL_LIFETIME`] (10 s, `fDecalLifetime`) and fade out over the last
//!   [`DECAL_FADE`] (1 s), with a hard ceiling ([`hard_ceiling`]) bounding bursts; decals on
//!   bodies always count down from placement (capped globally at [`MAX_SKIN_DECALS`] = 24
//!   and per actor at [`MAX_PER_ACTOR`] = 3, matching `uMaxSkinDecals` and
//!   `uMaxSkinDecalPerActor` [documented: GECK wiki "INI Settings", revision 41216]); none
//!   within the IPCT's placement radius of a live decal of the same texture set [hypothesis:
//!   "Placement Radius: Affects the distance between decals"].
//! - Not built: the angle threshold, parallax, alpha testing (every decal is blended),
//!   the height range, decals on water.

use bevy::camera::visibility::RenderLayers;
use bevy::math::{Affine2, Affine3A};
use bevy::pbr::decal::{ForwardDecal, ForwardDecalMaterial, ForwardDecalMaterialExt};
use bevy::prelude::*;
use fnv_combat::rng::SplitMix;
use fnv_sim::FormId;
use nvf_assets::model::ModelCtx;
use nvf_play::combat::{Combat, ImpactFx};
use nvf_play::phys::PhysState;
use nvf_play::sfx::Sfx;
use bevy::mesh::skinning::SkinnedMesh;
use nvf_assets::actor::{skin_weights, LimbShape};
use nvf_play::RefVisual;
use std::collections::{HashMap, HashSet, VecDeque};

use crate::limbs::ActorRig;
use crate::world::{CellEntity, Streamer, WorldRoot};

/// The render layer of decals: drawn by the main camera only, the one with a depth
/// prepass (main.rs `setup`).
pub const DECAL_LAYER: usize = 12;

/// Default world decal limit (`uMaxDecals` = 100 in `FalloutPrefs.ini` [observed 2026-11-24:
/// base game + xNVSE 6.4.9 + JIP LN, Goodsprings General Store]; GECK wiki "INI Settings"
/// revision 41216 gives 50 as the engine default), per-frame placement cap
/// (`iMaxDecalsPerFrame` = 10), countdown once a decal begins fading (`fDecalLifetime` = 10 s),
/// and fade-out duration ([design] 1 s).
pub const MAX_DECALS: usize = 100;
/// Choices offered by the Graphics › Detail and Distance `decal-limit` row ([design, #3776]:
/// <= 7 choices so it stays a dropdown list under settings-page.md §0 rule 5).
pub const DECAL_LIMIT_CHOICES: [usize; 4] = [100, 200, 300, 500];
/// Minimum burst headroom above [`DecalConfig::world_limit`] for decals currently counting
/// down their 10 s fade-out ([design, #3776]).
pub const DECAL_HARD_EXTRA: usize = 32;
/// Global limit on skinned decals on actors (`uMaxSkinDecals` = 24 [documented: GECK wiki
/// "INI Settings", revision 41216; observed 2026-11-24]).
pub const MAX_SKIN_DECALS: usize = 24;
pub const MAX_DECALS_PER_FRAME: usize = 10;
pub const DECAL_LIFETIME: f32 = 10.0;
pub const DECAL_FADE: f32 = 1.0;

/// Settings key, label and note for the World decal limit row (Graphics › Detail and
/// Distance; note <= 200 chars, settings-page.md §0 rule 7) [design, #3776].
pub const KEY: &str = "decal-limit";
pub const LABEL: &str = "World decal limit";
/// The median and brightest grey of a greyscale blood texture where it is opaque (alpha
/// above 200) [observed: `FXBloodSplatterDecals01.dds` from `Fallout - Textures.bsa`,
/// 2026-12-03: grey 38 to 74, median 49, every blood IPCT's splatter but the robot's uses
/// it]. The 2026-12-03 measurement did not record its command; re-measured 2026-12-05 by
/// `fnvtool bsa extract "<Data>/Fallout - Textures.bsa" textures\decals\fxbloodsplatterdecals01.dds
/// blood.dds`, then decoding it to RGBA with Python's Pillow (`Image.open(..).convert("RGBA")`)
/// and taking the min, max and median of the red channel over the texels with alpha > 200:
/// 38, 74, 49 (green 37, 73, 49; blue 38, 74, 49), 4864 opaque texels of 256 x 256. Kept
/// here: the brightest opaque grey.
const GREY_BLOOD_TEXTURES: &[(&str, u8)] = &[("decals\\fxbloodsplatterdecals01.dds", 74)];

/// The decal's base colour: its DODT colour ("Multiplies the texture by the selected
/// color", impact-decals.md §2). A blood splatter on a greyscale texture
/// ([`GREY_BLOOD_TEXTURES`]) reads the texture as shading up to its brightest opaque
/// grey, which shows the DODT colour itself; every other texel is darker by its grey over
/// that brightest one (the median 49 of 74: 0.45 in linear light, `BloodSpoutRedData`'s
/// (170, 0, 4) at about sRGB (118, 0, 3)). Multiplied plainly, that red over grey 49 came
/// out near black, and the insects' near-white colours as grey dust [design, #5447: the
/// owner's playtest saw the blood on walls as soot]; read about the median (PR #5658)
/// the median showed the colour itself and every brighter texel above it, a flat,
/// saturated "ketchup" red in daylight [design, #6939: player reports R-UVSVRP4Y,
/// R-HHBBXSFA, R-2KT3HLHS]. No texel is brighter than the DODT colour, and the base colour
/// (not clamped in PBR) stays at 1 or below.
///
/// No blood is lighter than the human blood: the brightest texel's strongest channel is
/// at most [`BLOOD_PEAK`], the hue and saturation stay the DODT colour's. The insects'
/// colours are near white (`BloodSpoutBugData` (241, 255, 193), `BloodSpoutAntData`
/// (255, 245, 176) [observed: `fnvtool esm decode`, FalloutNV.esm IPCT 0x000B549D and
/// 0x00031DE6, each one's own DODT colour]); shown at full strength they came out a
/// pale grey-white under the sun, next to the bugs' pale green spray [design, #6976:
/// player report R-AJLWGHB8]. Darkened to the human blood's lightness they read as an
/// olive or khaki goo. The original's look is observer checks 5447-blood-decal-colour
/// and 6976-radscorpion-decal-colour.
///
/// The brightest texel then shows that colour at [`WORLD_BLOOD_LIGHT`] of its linear
/// light, so the blood lies darker than the ground it soaks into.
///
/// `world` is a decal on the world (a splatter behind a shot actor or a dismembered
/// limb's blood), not on a body.
fn decal_tint(color: [u8; 3], diffuse: &str, world: bool) -> Color {
    let [r, g, b] = color;
    let tint = Color::srgb_u8(r, g, b);
    match grey_blood(diffuse, world) {
        Some((_, brightest)) => {
            let l = tint.to_linear();
            let peak = l.red.max(l.green).max(l.blue);
            let cap = Color::srgb_u8(BLOOD_PEAK, 0, 0).to_linear().red;
            let lighten = if peak > cap { cap / peak } else { 1.0 };
            let gain = WORLD_BLOOD_LIGHT * lighten / Color::srgb_u8(brightest, brightest, brightest).to_linear().red;
            Color::LinearRgba(LinearRgba::new(l.red * gain, l.green * gain, l.blue * gain, 1.0))
        }
        None => tint,
    }
}

/// The grey blood texture's brightest opaque grey when `diffuse` is one of
/// [`GREY_BLOOD_TEXTURES`] and the decal lies on the world.
fn grey_blood(diffuse: &str, world: bool) -> Option<(&'static str, u8)> {
    let key = diffuse.replace('/', "\\").to_ascii_lowercase();
    GREY_BLOOD_TEXTURES.iter().find(|(path, _)| key.ends_with(path)).filter(|_| world).copied()
}

/// How much of its DODT colour's linear light the brightest texel of grey blood on the
/// world shows ([`decal_tint`]) [design, #5447: player reports R-UVSVRP4Y and R-HHBBXSFA
/// on 0.9.2, and a Goodsprings road check at noon on main after #6939]. At 1 the blood on
/// sunlit gravel came out about sRGB (145, 40, 25) with the sheen off, as light as the
/// ground round it and flat, as paint; at 0.35 it is about (95, 40, 25), a dark red the
/// texture's grey shading still shows through. The median texel's base colour is about
/// sRGB (71, 0, 2) for `BloodSpoutRedData`. The original's look is observer check
/// 5447-blood-decal-colour.
const WORLD_BLOOD_LIGHT: f32 = 0.35;

/// The specular of grey blood on the world: Bevy's default reflectance (F0 4%), unmasked
/// [design, #5447]. The normal map's alpha (180 to 255 inside the blood) masking a
/// reflectance of 2.0 gave F0 about 0.16, four times a plain surface: in sunlight that
/// white sheen washed the red out to a salmon pink (about sRGB (157, 70, 48) where the
/// same spot is (144, 41, 24) without it), and it shifted as the camera moved (the
/// owner's "iridescent" look).
const WORLD_BLOOD_REFLECTANCE: f32 = 0.5;

/// The strongest channel of the human blood's DODT colour, `BloodSpoutRedData`
/// (0x0002ED48) (170, 0, 4) [observed: `fnvtool esm decode`, FalloutNV.esm IPCT
/// 0x0002ED48, its own DODT colour]: the lightest any blood splatter on
/// the grey blood texture is drawn ([`decal_tint`]) [design, #6976].
const BLOOD_PEAK: u8 = 170;

pub const NOTE: &str = "Bullet holes, scorch marks and blood splatters kept on the world before the oldest fade out over 10 seconds. Higher limits cost GPU time.";

/// Hard ceiling on total live world decals (non-fading plus currently fading) for a given
/// `limit`, keeping rapid bursts bounded while giving displaced oldest decals room to fade
/// [design, #3776].
pub fn hard_ceiling(limit: usize) -> usize {
    limit.saturating_add((limit / 4).max(DECAL_HARD_EXTRA))
}

/// Configured world decal limit (`decal-limit` setting, default [`MAX_DECALS`]).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecalConfig {
    pub world_limit: usize,
}

impl Default for DecalConfig {
    fn default() -> Self {
        Self { world_limit: MAX_DECALS }
    }
}

fn decal_limit_names() -> Vec<String> {
    DECAL_LIMIT_CHOICES.iter().map(usize::to_string).collect()
}

fn decal_limit_chosen(w: &World) -> String {
    let cur = w.get_resource::<DecalConfig>().map_or(MAX_DECALS, |c| c.world_limit);
    let idx = DECAL_LIMIT_CHOICES.iter().enumerate().min_by_key(|(_, &v)| v.abs_diff(cur)).map_or(0, |(i, _)| i);
    DECAL_LIMIT_CHOICES[idx].to_string()
}

fn take_decal_limit(w: &mut World, text: &str) -> bool {
    let names = decal_limit_names();
    let Some(i) = nvf_play::settings::choice_of(text, &names, |v| {
        (v.clamp(0.0, 1.0) * (DECAL_LIMIT_CHOICES.len() - 1) as f32).round() as usize
    }) else {
        return false;
    };
    w.get_resource_or_insert_with(DecalConfig::default).world_limit = DECAL_LIMIT_CHOICES[i];
    true
}

/// Registers the `decal-limit` row (Graphics › Detail and Distance; `nvf-settings-layout`
/// places it) [design, #3776].
pub fn add_row(app: &mut App, group: &'static str) {
    app.init_resource::<DecalConfig>();
    nvf_play::settings::add_choice_list(
        app,
        nvf_play::settings::Setting {
            key: KEY,
            group,
            label: LABEL,
            note: NOTE,
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        nvf_play::settings::ChoiceList {
            names: |_| decal_limit_names(),
            chosen: decal_limit_chosen,
            pick: take_decal_limit,
            save: decal_limit_chosen,
            load: take_decal_limit,
            ask_keep: false,
        },
    );
}

/// The thinnest depth a decal shows within, units [design: a decal whose depth is 1
/// (`BloodSpoutRobotData`) would show nowhere on a bumpy surface].
const MIN_DEPTH: f32 = 4.0;

/// How far in front of a world decal's plane (on the side its normal faces) a surface may
/// stand and still show it, units: the decal fades out over this, where behind the plane
/// it fades over its whole depth [design, #6939]. A body that falls onto blood on the
/// ground, or a box or plant standing on it, rises in front of the plane; read over the
/// decal's whole depth (`BloodSpoutRedData`'s 24, the scorches' 96) they were painted
/// with it, a ground-flat mark lying across a corpse so it looked see-through (player
/// report R-2KT3HLHS). The original lays a decal on the surfaces it was shot onto
/// [hypothesis], so what comes after keeps its own look. A few units still cover a bump of
/// uneven ground across the mark.
pub const WORLD_FRONT_FADE: f32 = 3.0;

/// The front fade of a decal (see [`WORLD_FRONT_FADE`]): none of its own on an actor,
/// whose decal is already thin ([`ACTOR_DEPTH`]) both ways round a limb's curve.
pub fn front_fade(on_actor: bool) -> Option<f32> {
    (!on_actor).then_some(WORLD_FRONT_FADE)
}

/// On actors (module notes) [design]: the most decals alive on one actor, the least time
/// between two on it (seconds), the deepest a decal shows within (units), the widest one
/// is (units), and how far back along the shot and past the hit the line is cast against
/// the drawn body (units).
pub const MAX_PER_ACTOR: usize = 3;
pub const ACTOR_GAP: f32 = 0.3;
pub const ACTOR_DEPTH: f32 = 4.0;
pub const ACTOR_MAX_SIDE: f32 = 16.0;
const ACTOR_REACH: f32 = 48.0;
/// Hits that met no drawn shape logged one by one, at most.
const MISSES_LOGGED: u32 = 8;

#[derive(Component)]
struct Decal {
    age: f32,
    /// True once this decal is counting down [`DECAL_LIFETIME`] to fade out: true from spawn
    /// for actor (skinned) decals, false for world decals until displaced above
    /// [`DecalConfig::world_limit`] (#3776).
    fading: bool,
    material: Handle<ForwardDecalMaterial<StandardMaterial>>,
}

/// A live decal: its entity, texture set and where it was put (game space).
struct Live {
    entity: Entity,
    texture_set: FormId,
    point: Vec3,
    /// The actor it lies on (`None` for world decals).
    actor: Option<u32>,
    /// Mirrors [`Decal::fading`].
    fading: bool,
}

#[derive(Resource)]
struct Decals {
    live: VecDeque<Live>,
    rng: SplitMix,
    /// IPCTs whose first decal was reported.
    reported: HashSet<FormId>,
    placed: u32,
    on_actors: u32,
    near_another: u32,
    /// On an actor flagged No Blood Decal (docs/spec-notes/actor-flags.md §2).
    no_decal: u32,
    over_frame_cap: u32,
    no_body: u32,
    /// Outside the drawn cells.
    no_cell: u32,
    over_cap: u32,
    faded: u32,
    /// Gone with their cell or actor before their time.
    unloaded: u32,
    /// The most alive at once.
    peak: usize,
    /// Seconds since start, and when each actor last had one.
    clock: f32,
    last_on: HashMap<u32, f32>,
    /// Hits on actors whose line met no drawn shape, and those left out by the actor
    /// limits.
    off_body: u32,
    actor_limit: u32,
    /// Blood splatters on the world behind shot actors ([`ImpactFx::splatter`]): sent, and
    /// placed.
    splatters: u32,
    splatters_placed: u32,
}

impl Default for Decals {
    fn default() -> Self {
        Decals {
            live: VecDeque::new(),
            rng: SplitMix(0xDEC0),
            reported: HashSet::new(),
            placed: 0,
            on_actors: 0,
            near_another: 0,
            no_decal: 0,
            over_frame_cap: 0,
            no_body: 0,
            no_cell: 0,
            over_cap: 0,
            faded: 0,
            unloaded: 0,
            peak: 0,
            clock: 0.0,
            last_on: HashMap::new(),
            off_body: 0,
            actor_limit: 0,
            splatters: 0,
            splatters_placed: 0,
        }
    }
}

pub struct DecalsPlugin;

impl Plugin for DecalsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DecalConfig>()
            .init_resource::<Decals>()
            .add_systems(Update, (place, fade).chain().after(crate::shot_fx::ShotFxSet).run_if(resource_exists::<Combat>))
            .add_systems(Last, report);
    }
}

/// The texture path as the texture cache takes it.
fn texture_path(t: &str) -> String {
    let path = t.replace('/', "\\").to_ascii_lowercase();
    if path.starts_with("textures\\") {
        path
    } else {
        format!("textures\\{path}")
    }
}

/// The UV transform showing quarter `k` (0..4) of a 2 × 2 grid.
pub fn quarter(k: u32) -> Affine2 {
    Affine2::from_scale_angle_translation(Vec2::splat(0.5), 0.0, Vec2::new((k % 2) as f32 * 0.5, (k / 2 % 2) as f32 * 0.5))
}

/// An actor's drawn shape, for the line cast onto the body.
type DrawnShape = (&'static RefVisual, &'static LimbShape, &'static Mesh3d, Option<&'static SkinnedMesh>, &'static GlobalTransform, &'static InheritedVisibility);

#[allow(clippy::too_many_arguments)]
fn place(
    mut commands: Commands,
    mut landed: MessageReader<ImpactFx>,
    phys: Option<Res<PhysState>>,
    sfx: Option<Res<Sfx>>,
    cfg: Option<Res<DecalConfig>>,
    mut models: ModelCtx,
    mut materials: ResMut<Assets<ForwardDecalMaterial<StandardMaterial>>>,
    mut st: ResMut<Decals>,
    root: Query<(Entity, &GlobalTransform), With<WorldRoot>>,
    (rigs, nodes): (Query<&ActorRig>, Query<&GlobalTransform>),
    (streamer, cells): (Option<Res<Streamer>>, Query<&Transform, With<CellEntity>>),
    shapes: Query<DrawnShape>,
) {
    let (Some(sfx), Ok((world_root, root_place))) = (sfx, root.single()) else {
        landed.clear();
        return;
    };
    let world_limit = cfg.as_deref().map_or(MAX_DECALS, |c| c.world_limit);
    let ceiling = hard_ceiling(world_limit);
    let st = &mut *st;
    let mut this_frame = 0;
    for hit in landed.read() {
        if hit.no_decal {
            st.no_decal += 1;
            continue;
        }
        st.splatters += u32::from(hit.splatter);
        let Some(impact) = sfx.forms.impacts.get(&hit.impact) else { continue };
        let Some((set, data)) = sfx.forms.decal(impact) else { continue };
        let Some(set_id) = impact.texture_set else { continue };
        let mut point = Vec3::from_array(hit.point);
        let mut normal_game = Vec3::from_array(hit.normal);
        if let Some(actor) = hit.actor {
            let live_on = st.live.iter().filter(|l| l.actor == Some(actor)).count();
            if live_on >= MAX_PER_ACTOR || st.last_on.get(&actor).is_some_and(|t| st.clock - t < ACTOR_GAP) {
                st.actor_limit += 1;
                continue;
            }
            // Onto the drawn body, along the shot (module notes).
            let place = root_place.affine();
            let to_game = place.inverse();
            let shot = place.transform_vector3(Vec3::from_array(hit.dir)).normalize_or_zero();
            let dir = if shot == Vec3::ZERO { -place.transform_vector3(normal_game).normalize_or(Vec3::NEG_Z) } else { shot };
            let from = place.transform_point3(point) - dir * ACTOR_REACH;
            let mut best: Option<(f32, Vec3)> = None;
            let (mut tried, mut nearest) = (0u32, f32::INFINITY);
            let at = place.transform_point3(point);
            let (meshes, binds) = (&models.meshes, &models.bindposes);
            for (r, shape, mesh3d, skin, g, seen) in &shapes {
                if r.0 != actor || !seen.get() {
                    continue;
                }
                // Only a mesh still held in the main world can be read (one extracted to
                // the render world panics on access): else the shape's own CPU copy.
                let drawn = meshes.get(&mesh3d.0).filter(|m| m.asset_usage.contains(bevy::asset::RenderAssetUsages::MAIN_WORLD));
                // A shape drawn without triangles (an exploded part's) is not there.
                if drawn.is_some_and(|m| m.indices().is_some_and(|i| i.is_empty())) {
                    continue;
                }
                let mats: Option<Vec<Mat4>> = match skin {
                    Some(sk) => {
                        let Some(inv) = binds.get(&sk.inverse_bindposes) else { continue };
                        sk.joints.iter().zip(inv.iter()).map(|(&j, ib)| nodes.get(j).ok().map(|jg| jg.to_matrix() * *ib)).collect()
                    }
                    None => Some(vec![g.to_matrix()]),
                };
                let Some(mats) = mats else { continue };
                let mesh = drawn.filter(|m| m.attribute(Mesh::ATTRIBUTE_POSITION).is_some()).unwrap_or(&shape.cpu);
                tried += 1;
                if st.off_body < MISSES_LOGGED {
                    nearest = nearest.min(nearest_vertex(mesh, skin.is_some(), &mats, at).unwrap_or(f32::INFINITY));
                }
                if let Some(h) = ray_shape(mesh, skin.is_some(), &mats, from, dir, 2.0 * ACTOR_REACH) {
                    if best.is_none_or(|b| h.0 < b.0) {
                        best = Some(h);
                    }
                }
            }
            match best {
                Some((t, n)) => {
                    point = to_game.transform_point3(from + dir * t);
                    normal_game = to_game.transform_vector3(n).normalize_or(normal_game);
                }
                // No drawn shape at all (the player in first person): no body, as before.
                None if tried == 0 => {
                    st.no_body += 1;
                    continue;
                }
                None => {
                    if st.off_body < MISSES_LOGGED {
                        info!("decals: a hit on actor {actor:08X} meets none of its {tried} drawn shapes along the shot; the nearest posed vertex is {nearest:.1} from the hit point");
                    }
                    st.off_body += 1;
                    continue;
                }
            }
        }
        if impact.placement_radius > 0.0 && st.live.iter().any(|l| l.texture_set == set_id && l.point.distance(point) < impact.placement_radius) {
            st.near_another += 1;
            continue;
        }
        if this_frame >= MAX_DECALS_PER_FRAME {
            st.over_frame_cap += 1;
            continue;
        }
        // On an actor: its bone nearest the point.
        let bone = match hit.actor {
            None => None,
            Some(actor) => {
                let near = rigs.iter().filter(|r| r.reference == actor).flat_map(|r| {
                    r.nodes.iter().enumerate().filter(|(i, _)| r.skel.names.get(*i).and_then(|n| n.as_deref()).is_some_and(|n| n.to_ascii_lowercase().starts_with("bip01"))).map(|(_, &e)| e)
                });
                let at = root_place.transform_point(point);
                let nearest = near.filter_map(|e| Some((e, nodes.get(e).ok()?))).min_by(|a, b| a.1.translation().distance_squared(at).total_cmp(&b.1.translation().distance_squared(at)));
                match nearest {
                    Some((e, g)) => Some((e, *g)),
                    None => {
                        st.no_body += 1;
                        continue;
                    }
                }
            }
        };
        // Elsewhere: the drawn cell it lies in (exterior by its grid square), which takes
        // it away when it unloads.
        let cell = match (&bone, streamer.as_deref()) {
            (Some(_), _) => None,
            (None, Some(s)) => {
                let key = if s.interior.is_some() { (i32::MIN, i32::MIN) } else { fnv_world::cell_of(point.x, point.y) };
                match s.loaded.get(&key).and_then(|&e| Some((e, cells.get(e).ok()?.translation))) {
                    Some(c) => Some(c),
                    None => {
                        st.no_cell += 1;
                        continue;
                    }
                }
            }
            (None, None) => None,
        };
        let Some(diffuse) = set.diffuse.as_deref() else { continue };
        let a = &mut models;
        let Some(base) = a.textures.get(&texture_path(diffuse), true, &a.data, &mut a.images, a.formats.as_deref()) else {
            if st.reported.insert(hit.impact) {
                warn!("decals: {}: texture {diffuse} not found", impact.edid.as_deref().unwrap_or("?"));
            }
            continue;
        };
        let normal = set.normal.as_deref().and_then(|n| a.textures.normal(&texture_path(n), &a.data, &mut a.images, a.formats.as_deref()));
        let (normal, unmasked) = normal.map_or((None, false), |(h, no_alpha)| (Some(h), no_alpha));
        // Specular as a NIF shape's: masked by the normal map's alpha unless it has none
        // (nvf_assets::nif_spawn::specular); none with "No Specular Map".
        let (reflectance, masked) = match (&normal, set.no_specular) {
            (Some(_), false) if unmasked => (nvf_assets::nif_spawn::UNMASKED_SPECULAR, false),
            (Some(_), false) => (2.0, true),
            _ => (0.0, false),
        };
        let (reflectance, masked) = if grey_blood(diffuse, hit.actor.is_none()).is_some() && reflectance > 0.0 { (WORLD_BLOOD_REFLECTANCE, false) } else { (reflectance, masked) };
        let material = materials.add(ForwardDecalMaterial {
            base: StandardMaterial {
                base_color: decal_tint(data.color, diffuse, hit.actor.is_none()),
                base_color_texture: Some(base),
                specular_texture: normal.clone().filter(|_| masked),
                normal_map_texture: normal,
                // As the NIF shapes' normal maps (nif_spawn::shape_material).
                flip_normal_map_y: true,
                perceptual_roughness: nvf_assets::nif_spawn::gloss_roughness(data.shininess),
                metallic: 0.0,
                reflectance,
                uv_transform: quarter((st.rng.next_f32() * 4.0) as u32),
                alpha_mode: AlphaMode::Blend,
                ..default()
            },
            extension: ForwardDecalMaterialExt {
                depth_fade_factor: if hit.actor.is_some() { data.depth.clamp(1.0, ACTOR_DEPTH) } else { data.depth.max(MIN_DEPTH) },
                front_fade_factor: front_fade(hit.actor.is_some()),
                // A placed pool can have a thin physics volume above its bed. Its
                // visible surface still refracts marks deeper than the volume [design].
                before_transmission: hit.actor.is_none()
                    && phys.as_ref().and_then(|p| p.world.water_surface_at(point.x, point.y)).is_some_and(|height| point.z < height),
            },
        });
        let side = data.side(st.rng.next_f32());
        let side = if hit.actor.is_some() { side.min(ACTOR_MAX_SIDE) } else { side };
        let normal_dir = normal_game.normalize_or(Vec3::Z);
        let spin = st.rng.next_f32() * std::f32::consts::TAU;
        // The decal's quad lies in its xz plane, facing +y.
        let game_place = Transform { translation: point, rotation: Quat::from_rotation_arc(Vec3::Y, normal_dir) * Quat::from_rotation_y(spin), scale: Vec3::new(side, 1.0, side) };
        let (parent, place) = match bone {
            None => match cell {
                Some((e, origin)) => (e, Transform { translation: point - origin, ..game_place }),
                None => (world_root, game_place),
            },
            Some((e, g)) => {
                let world: Affine3A = root_place.affine() * game_place.compute_affine();
                (e, Transform::from_matrix(Mat4::from(g.affine().inverse() * world)))
            }
        };
        let is_actor = bone.is_some();
        let entity = commands
            .spawn((ForwardDecal, MeshMaterial3d(material.clone()), place, Visibility::default(), RenderLayers::layer(DECAL_LAYER), Decal { age: 0.0, fading: is_actor, material }, ChildOf(parent)))
            .id();
        if hit.splatter && st.splatters_placed == 0 {
            info!(
                "decals: {} splatters blood ({}) on the world behind a shot actor at ({:.0}, {:.0}, {:.0}), facing ({:.2}, {:.2}, {:.2}): side {side:.0}, front fade {WORLD_FRONT_FADE:.0}",
                impact.edid.as_deref().unwrap_or("?"),
                set.edid.as_deref().unwrap_or("?"),
                point.x,
                point.y,
                point.z,
                normal_dir.x,
                normal_dir.y,
                normal_dir.z
            );
        }
        st.splatters_placed += u32::from(hit.splatter);
        if !hit.splatter && st.reported.insert(hit.impact) {
            info!(
                "decals: {} leaves {} ({}) on {}: side {side:.0} of {:.0}-{:.0}, depth {:.0}",
                impact.edid.as_deref().unwrap_or("?"),
                set.edid.as_deref().unwrap_or("?"),
                diffuse,
                hit.actor.map_or("the world".to_string(), |a| format!("actor {a:08X}")),
                data.min_width.min(data.max_width),
                data.min_width.max(data.max_width),
                data.depth
            );
        }
        this_frame += 1;
        st.placed += 1;
        if is_actor {
            st.on_actors += 1;
        }
        if let Some(a) = hit.actor {
            st.last_on.insert(a, st.clock);
        }
        st.live.push_back(Live { entity, texture_set: set_id, point, actor: hit.actor.filter(|_| is_actor), fading: is_actor });
        if is_actor {
            let mut total_actor = st.live.iter().filter(|l| l.actor.is_some()).count();
            while total_actor > MAX_SKIN_DECALS {
                let Some(pos) = st.live.iter().position(|l| l.actor.is_some()) else { break };
                let old = st.live.remove(pos).unwrap();
                commands.entity(old.entity).try_despawn();
                st.over_cap += 1;
                total_actor -= 1;
            }
        } else {
            // World decals stay until more than `world_limit` non-fading world decals are
            // alive; only then do the oldest start their 10 s countdown (#3776).
            let mut non_fading = st.live.iter().filter(|l| l.actor.is_none() && !l.fading).count();
            while non_fading > world_limit {
                let Some(old) = st.live.iter_mut().find(|l| l.actor.is_none() && !l.fading) else { break };
                old.fading = true;
                // A parent cell may have unloaded earlier in the same frame before `fade`
                // prunes dead entries from `st.live`; `queue_silenced` avoids stray-entity
                // command errors on already-despawned decals.
                commands.entity(old.entity).queue_silenced(|mut e: EntityWorldMut| {
                    if let Some(mut d) = e.get_mut::<Decal>() {
                        d.fading = true;
                    }
                });
                non_fading -= 1;
            }
            // Hard ceiling keeps rapid bursts bounded while displaced decals count down.
            let mut total_world = st.live.iter().filter(|l| l.actor.is_none()).count();
            while total_world > ceiling {
                let Some(pos) = st.live.iter().position(|l| l.actor.is_none()) else { break };
                let old = st.live.remove(pos).unwrap();
                commands.entity(old.entity).try_despawn();
                st.over_cap += 1;
                total_world -= 1;
            }
        }
        st.peak = st.peak.max(st.live.len());
    }
}

/// Age the fading decals: fade them out over their last [`DECAL_FADE`] seconds, then remove
/// them (their material goes with its last handle). World decals under the limit do not age;
/// a decal whose cell unloaded or whose actor went is forgotten.
fn fade(
    mut commands: Commands,
    time: Res<Time>,
    mut st: ResMut<Decals>,
    mut decals: Query<(Entity, &mut Decal)>,
    mut materials: ResMut<Assets<ForwardDecalMaterial<StandardMaterial>>>,
) {
    let dt = time.delta_secs();
    st.clock += dt;
    let clock = st.clock;
    st.last_on.retain(|_, t| clock - *t < ACTOR_GAP);
    let mut gone = Vec::new();
    for (e, mut d) in &mut decals {
        if !d.fading {
            continue;
        }
        d.age += dt;
        let left = DECAL_LIFETIME - d.age;
        if left <= 0.0 {
            commands.entity(e).try_despawn();
            gone.push(e);
        } else if left < DECAL_FADE {
            if let Some(mut m) = materials.get_mut(&d.material) {
                m.base.base_color.set_alpha(left / DECAL_FADE);
            }
        }
    }
    st.faded += gone.len() as u32;
    let alive: HashSet<Entity> = decals.iter().map(|(e, _)| e).collect();
    let before = st.live.len();
    st.live.retain(|l| alive.contains(&l.entity));
    st.unloaded += (before - st.live.len()) as u32;
    st.live.retain(|l| !gone.contains(&l.entity));
}

fn report(mut exit: MessageReader<AppExit>, st: Res<Decals>, cfg: Option<Res<DecalConfig>>) {
    let exit_seen = exit.read().last().is_some();
    let limit = cfg.as_deref().map_or(MAX_DECALS, |c| c.world_limit);
    let ceiling = hard_ceiling(limit);
    if exit_seen && st.placed + st.near_another + st.no_body + st.no_cell > 0 {
        info!(
            "decals summary: {} placed ({} on actors), at most {} alive (limit {limit}, ceiling {ceiling}), {} still alive; {} within the placement radius of another, {} over the {MAX_DECALS_PER_FRAME} a frame, {} on actors without a skeleton drawn, {} outside the drawn cells; {} removed at the ceiling, {} faded out after {DECAL_LIFETIME} s, {} gone with their cell or actor",
            st.placed, st.on_actors, st.peak, st.live.len(), st.near_another, st.over_frame_cap, st.no_body, st.no_cell, st.over_cap, st.faded, st.unloaded
        );
    }
    if exit_seen && st.off_body + st.actor_limit > 0 {
        info!(
            "decals: on actors, {} hits whose line met no drawn shape left none, {} were left out by the actor limits ({MAX_PER_ACTOR} alive, one each {ACTOR_GAP} s)",
            st.off_body, st.actor_limit
        );
    }
    if exit_seen && st.splatters > 0 {
        info!("decals: blood on the world behind shot actors: {} splatters sent, {} placed", st.splatters, st.splatters_placed);
    }
    if exit_seen && st.no_decal > 0 {
        info!("decals: {} hits on actors flagged No Blood Decal left none", st.no_decal);
    }
}

/// Where the line from `from` along unit `dir` first meets a drawn shape within `reach`
/// (Bevy world space): the distance along it and the met triangle's normal, turned
/// against the line. A skinned shape is posed by `mats` (each joint's world matrix times
/// its inverse bind pose), one without skin by `mats[0]` (its world matrix).
pub fn ray_shape(mesh: &Mesh, skinned: bool, mats: &[Mat4], from: Vec3, dir: Vec3, reach: f32) -> Option<(f32, Vec3)> {
    let posed = posed(mesh, skinned, mats)?;
    let mut best: Option<(f32, Vec3)> = None;
    let mut tri = |a: usize, b: usize, c: usize| {
        let (Some(&a), Some(&b), Some(&c)) = (posed.get(a), posed.get(b), posed.get(c)) else { return };
        if let Some(t) = ray_triangle(from, dir, a, b, c).filter(|t| *t >= 0.0 && *t <= reach) {
            if best.is_none_or(|x| t < x.0) {
                let n = (b - a).cross(c - a).normalize_or_zero();
                best = Some((t, if n.dot(dir) > 0.0 { -n } else { n }));
            }
        }
    };
    match mesh.indices() {
        Some(ix) => {
            let ix: Vec<usize> = ix.iter().collect();
            for &[a, b, c] in ix.as_chunks::<3>().0 {
                tri(a, b, c);
            }
        }
        None => {
            for i in (0..posed.len().saturating_sub(2)).step_by(3) {
                tri(i, i + 1, i + 2);
            }
        }
    }
    best
}

/// A shape's vertices as posed (see [`ray_shape`]), Bevy world space.
fn posed(mesh: &Mesh, skinned: bool, mats: &[Mat4]) -> Option<Vec<Vec3>> {
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    let weights = if skinned { Some(skin_weights(mesh)?) } else { None };
    let posed: Vec<Vec3> = pos
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let p = Vec3::from_array(*p);
            match &weights {
                Some((j, w)) => {
                    let (j, w) = (j[i], w[i]);
                    let mut out = Vec3::ZERO;
                    for c in 0..4 {
                        if w[c] > 0.0 {
                            if let Some(m) = mats.get(j[c] as usize) {
                                out += m.transform_point3(p) * w[c];
                            }
                        }
                    }
                    out
                }
                None => mats.first().map_or(p, |m| m.transform_point3(p)),
            }
        })
        .collect();
    Some(posed)
}

/// How far the nearest posed vertex of a shape lies from `p` (the log of a missed body).
pub fn nearest_vertex(mesh: &Mesh, skinned: bool, mats: &[Mat4], p: Vec3) -> Option<f32> {
    posed(mesh, skinned, mats)?.iter().map(|v| v.distance(p)).min_by(f32::total_cmp)
}

/// The distance along the line from `o` along `d` to triangle `a b c`, either side
/// (Moller-Trumbore).
fn ray_triangle(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-8 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(e2.dot(q) * inv)
}

#[cfg(test)]
#[path = "bc5_normal_fixture.rs"]
pub(crate) mod bc5_fixture;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_meets_the_posed_shape() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
        // A square at z = 0 in its own space, skinned to one joint that lifts it to z = 10.
        let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[-5.0f32, -5.0, 0.0], [5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [-5.0, 5.0, 0.0]]);
        m.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 4]));
        m.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0f32, 0.0, 0.0, 0.0]; 4]);
        m.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
        let mats = [Mat4::from_translation(Vec3::new(0.0, 0.0, 10.0))];
        let (t, n) = ray_shape(&m, true, &mats, Vec3::new(1.0, 1.0, 50.0), Vec3::NEG_Z, 100.0).expect("met");
        assert!((t - 40.0).abs() < 1e-4);
        assert!((n - Vec3::Z).length() < 1e-4, "{n}");
        // Beside it: nothing.
        assert!(ray_shape(&m, true, &mats, Vec3::new(9.0, 0.0, 50.0), Vec3::NEG_Z, 100.0).is_none());
        // Out of reach.
        assert!(ray_shape(&m, true, &mats, Vec3::new(0.0, 0.0, 50.0), Vec3::NEG_Z, 30.0).is_none());
    }

    #[test]
    fn quarters_cover_the_four_cells() {
        let corners: Vec<Vec2> = (0..4).map(|k| quarter(k).transform_point2(Vec2::ZERO)).collect();
        assert_eq!(corners, vec![Vec2::new(0.0, 0.0), Vec2::new(0.5, 0.0), Vec2::new(0.0, 0.5), Vec2::new(0.5, 0.5)]);
        assert_eq!(quarter(3).transform_point2(Vec2::ONE), Vec2::ONE);
    }
    fn owned_sfx() -> Sfx {
        // Real public plugin startup; no audio output plugin or game update runs.
        let data = crate::outfits::tests::empty_world_data();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default(), nvf_play::sfx::SfxPlugin));
        app.insert_resource(nvf_play::PlayWorld(nvf_play::PlayData {
            lo: data.lo, schema: data.schema, index: data.index, world: 0, interior: None,
            eye: [0.0; 3], heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0,
            start_at_cell_spot: false, packages: false,
        }));
        app.finish();
        app.cleanup();
        app.world_mut().run_schedule(Startup);
        app.world_mut().remove_resource::<Sfx>().unwrap()
    }

    fn emit_decal(world: &mut World, normal: Option<&str>, no_specular: bool) -> StandardMaterial {
        emit(world, normal, no_specular, false)
    }

    /// One impact through `place`; `splatter`: a blood splatter on the world behind a shot
    /// actor (nvf_play::combat::world_blood), decal only.
    fn emit(world: &mut World, normal: Option<&str>, no_specular: bool, splatter: bool) -> StandardMaterial {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_combat::fx::{DecalData, Impact, TextureSet};
        let set = FormId(0x101);
        let impact = FormId(0x102);
        let data = DecalData { color: [12, 34, 56], min_width: 4.0, max_width: 4.0, shininess: 20.0, depth: 9.0, ..default() };
        let mut sfx = world.resource_mut::<Sfx>();
        sfx.forms.texture_sets.insert(set, TextureSet { diffuse: Some("old.dds".into()), normal: normal.map(str::to_string), no_specular, decal: Some(data), ..default() });
        sfx.forms.impacts.insert(impact, Impact { texture_set: Some(set), ..default() });
        let before = world.resource::<Decals>().placed;
        let mut hits = world.resource_mut::<Messages<ImpactFx>>();
        hits.clear();
        hits.write(ImpactFx { impact, shooter: FormId(0), point: [5.0, 6.0, 7.0], normal: [0.0, 0.0, 1.0], dir: [0.0, 0.0, -1.0], actor: None, no_spray: splatter, no_decal: false, splatter, shot: None });
        world.run_system_once(place).unwrap();
        assert_eq!(world.resource::<Decals>().placed, before + 1, "actual impact producer must create the recipient");
        let entity = world.resource::<Decals>().live.back().unwrap().entity;
        assert!(world.get::<ForwardDecal>(entity).is_some());
        assert_eq!(world.get::<Transform>(entity).unwrap().translation, Vec3::new(5.0, 6.0, 7.0));
        let handle = &world.get::<MeshMaterial3d<ForwardDecalMaterial<StandardMaterial>>>(entity).unwrap().0;
        let material = world.resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>().get(handle).unwrap();
        assert_eq!(material.extension.depth_fade_factor, 9.0);
        // #6939: what stands in front of a world decal's plane (a body fallen onto blood on
        // the ground) shows it only within a few units, not over its whole depth.
        assert_eq!(material.extension.front_fade_factor, Some(WORLD_FRONT_FADE));
        assert!(WORLD_FRONT_FADE < material.extension.depth_fade_factor);
        material.base.clone()
    }

    #[test]
    fn submerged_world_hits_are_included_in_the_refraction_source() {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use fnv_phys::{RefPose, WaterArea};

        let (_inputs, mut world) = bc5_fixture::inputs();
        world.insert_resource(owned_sfx());
        world.init_resource::<Decals>();
        world.init_resource::<Messages<ImpactFx>>();
        world.init_resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>();
        world.init_resource::<PhysState>();
        world.spawn((WorldRoot, GlobalTransform::IDENTITY));

        let routes_before_water = |world: &mut World| {
            emit_decal(world, None, false);
            let entity = world.resource::<Decals>().live.back().unwrap().entity;
            let handle = &world.get::<Decal>(entity).unwrap().material;
            let material = world.resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>().get(handle).unwrap();
            material.extension.before_transmission
        };
        // The receiver is at (5, 6, 7). Equality leaves it in the ordinary pass.
        for (surface, before_water) in [(Some(7.0), false), (Some(8.0), true), (None, false)] {
            world.resource_mut::<PhysState>().world.set_water(WaterArea::Exterior(0, 0), surface);
            assert_eq!(routes_before_water(&mut world), before_water);
        }

        let pool = CollisionObject {
            node: None, node_block: 0, node_transform: Iso::IDENTITY, body_transform: Iso::IDENTITY,
            motion: Motion::Static, layer: fnv_phys::layers::WATER, mass: 0.0, friction: 0.0, restitution: 0.0,
            shape: Shape::Box { half_extents: [4.0, 4.0, 0.5] }.into(), shell: 0.0, material: None, wind: false,
        };
        // The bed is below the phantom bottom at 9.5. Moving the same pool off
        // the receiver distinguishes its footprint from an unbounded water plane.
        for (x, before_water) in [(5.0, true), (25.0, false)] {
            let pose = RefPose { form_id: 0x11, position: [x, 6.0, 10.0], rotation: Iso::IDENTITY.rotation, scale: 1.0 };
            world.resource_mut::<PhysState>().world.add_placed_water(&pose, std::slice::from_ref(&pool));
            assert_eq!(routes_before_water(&mut world), before_water);
        }
    }

    #[test]
    fn a_blood_splatter_is_placed_as_a_world_decal() {
        let (_inputs, mut world) = bc5_fixture::inputs();
        world.insert_resource(owned_sfx());
        world.init_resource::<Decals>();
        world.init_resource::<Messages<ImpactFx>>();
        world.init_resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>();
        let root = world.spawn((WorldRoot, GlobalTransform::IDENTITY)).id();
        // `emit` asserts the ForwardDecal entity, its place and depth.
        let material = emit(&mut world, Some("old.dds"), false, true);
        assert!(material.base_color_texture.is_some());
        let st = world.resource::<Decals>();
        assert_eq!((st.splatters, st.splatters_placed, st.on_actors), (1, 1, 0));
        let live = st.live.back().unwrap();
        assert_eq!(live.actor, None);
        assert_eq!(world.get::<ChildOf>(live.entity).unwrap().parent(), root);
        // A plain impact is not counted as one.
        emit(&mut world, Some("old.dds"), false, false);
        let st = world.resource::<Decals>();
        assert_eq!((st.splatters, st.splatters_placed, st.placed), (1, 1, 2));
    }

    #[test]
    fn bc5_actual_impact_producer_uses_normal_role_and_original_alpha() {
        use bevy::ecs::system::SystemState;
        use bevy::render::render_resource::TextureFormat;
        let (_inputs, mut world) = bc5_fixture::inputs();
        world.insert_resource(owned_sfx());
        world.init_resource::<Decals>();
        world.init_resource::<Messages<ImpactFx>>();
        world.init_resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>();
        let root = world.spawn((WorldRoot, GlobalTransform::IDENTITY)).id();
        for (name, size) in [("signed.dds", UVec2::splat(4)), ("partial.dds", UVec2::new(3, 5)), ("unsigned.dds", UVec2::splat(4))] {
            let (linear, old_linear) = {
                let mut state = SystemState::<ModelCtx>::new(&mut world);
                let mut a = state.get_mut(&mut world).unwrap();
                let h = a.textures.get(name, false, &a.data, &mut a.images, None).unwrap();
                let image = a.images.get(&h).unwrap().clone();
                (h, image)
            };
            let material = emit_decal(&mut world, Some(name), false);
            let h = material.normal_map_texture.as_ref().unwrap();
            bc5_fixture::normal(world.resource::<Assets<Image>>(), h, size, name == "unsigned.dds");
            assert_ne!(h, &linear);
            assert_eq!(material.reflectance, nvf_assets::nif_spawn::UNMASKED_SPECULAR);
            assert!(material.specular_texture.is_none(), "synthesized alpha is not a decal mask");
            assert!(material.flip_normal_map_y);
            assert!(material.base_color_texture.is_some());
            let again = emit_decal(&mut world, Some(name), true);
            assert_eq!(again.normal_map_texture.as_ref(), Some(h));
            assert_eq!(again.reflectance, 0.0);
            assert!(again.specular_texture.is_none());
            assert_eq!(again.base_color_texture, material.base_color_texture);
            let image = world.resource::<Assets<Image>>().get(&linear).unwrap();
            assert_eq!(image.data, old_linear.data);
            let expected_linear = match name { "partial.dds" => TextureFormat::Rg8Snorm, "unsigned.dds" => TextureFormat::Bc5RgUnorm, _ => TextureFormat::Bc5RgSnorm };
            assert_eq!(image.texture_descriptor.format, expected_linear);
            assert_eq!(world.get::<ChildOf>(world.resource::<Decals>().live.back().unwrap().entity).unwrap().parent(), root);
        }
        let old = emit_decal(&mut world, Some("painted.dds"), false);
        assert_eq!(old.reflectance, 2.0);
        assert_eq!(old.specular_texture, old.normal_map_texture);
        let image = world.resource::<Assets<Image>>().get(old.normal_map_texture.as_ref().unwrap()).unwrap();
        assert_eq!(image.texture_descriptor.format, TextureFormat::Bc3RgbaUnorm);
        assert_eq!(image.data.as_deref(), Some(bc5_fixture::PAINTED.as_slice()));
        for path in [None, Some("missing.dds")] {
            let missing = emit_decal(&mut world, path, false);
            assert!(missing.normal_map_texture.is_none());
            assert!(missing.specular_texture.is_none());
            assert_eq!(missing.reflectance, 0.0);
            assert!(missing.base_color_texture.is_some());
        }
    }

    fn decal_world(limit: usize) -> (bc5_fixture::Inputs, World) {
        let (inputs, mut world) = bc5_fixture::inputs();
        world.insert_resource(owned_sfx());
        world.insert_resource(DecalConfig { world_limit: limit });
        world.init_resource::<Decals>();
        world.init_resource::<Time>();
        world.init_resource::<Messages<ImpactFx>>();
        world.init_resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>();
        world.spawn((WorldRoot, GlobalTransform::IDENTITY));
        {
            use fnv_combat::fx::{DecalData, Impact, TextureSet};
            let set = FormId(0x201);
            let impact = FormId(0x202);
            let data = DecalData { color: [200, 10, 10], min_width: 4.0, max_width: 4.0, shininess: 20.0, depth: 9.0, ..default() };
            let mut sfx = world.resource_mut::<Sfx>();
            sfx.forms.texture_sets.insert(set, TextureSet { diffuse: Some("old.dds".into()), normal: None, no_specular: true, decal: Some(data), ..default() });
            sfx.forms.impacts.insert(impact, Impact { texture_set: Some(set), placement_radius: 0.0, ..default() });
        }
        (inputs, world)
    }

    fn spawn_test_actor(world: &mut World, actor_id: u32) {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};
        use nvf_assets::actor::PreparedSkeleton;
        use std::sync::Arc;
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[-5.0f32, -5.0, 0.0], [5.0, -5.0, 0.0], [5.0, 5.0, 0.0], [-5.0, 5.0, 0.0]]);
        mesh.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
        let cpu = Arc::new(mesh.clone());
        let handle = world.resource_mut::<Assets<Mesh>>().add(mesh);
        world.spawn((
            RefVisual(actor_id),
            LimbShape { cap: false, partitions: Arc::new(Vec::new()), cpu, bones: Vec::new(), binds: None },
            Mesh3d(handle),
            GlobalTransform::IDENTITY,
            InheritedVisibility::VISIBLE,
        ));
        let bone = world.spawn(GlobalTransform::IDENTITY).id();
        let skel = Arc::new(PreparedSkeleton {
            names: vec![Some("Bip01 Spine".into())],
            parents: vec![None],
            locals: vec![Transform::IDENTITY],
            bind_world: vec![Affine3A::IDENTITY],
            by_name: HashMap::from([("bip01 spine".into(), 0)]),
            bbx_half_width: None,
        });
        world.spawn(ActorRig { reference: actor_id, base: 1, body: 1, skeleton: String::new(), skel, nodes: vec![bone], base_scale: 1.0 });
    }

    fn place_hits(world: &mut World, hits: Vec<ImpactFx>) {
        use bevy::ecs::system::RunSystemOnce;
        let mut msgs = world.resource_mut::<Messages<ImpactFx>>();
        msgs.clear();
        for h in hits {
            msgs.write(h);
        }
        world.run_system_once(place).unwrap();
        world.flush();
    }

    fn tick_fade(world: &mut World, secs: f32) {
        use bevy::ecs::system::RunSystemOnce;
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(secs));
        world.run_system_once(fade).unwrap();
        world.flush();
    }

    fn hit_world(x: f32) -> ImpactFx {
        ImpactFx { impact: FormId(0x202), shooter: FormId(0), point: [x, 0.0, 0.0], normal: [0.0, 0.0, 1.0], dir: [0.0, 0.0, -1.0], actor: None, no_spray: false, no_decal: false, splatter: false, shot: None }
    }

    fn hit_actor(actor: u32) -> ImpactFx {
        ImpactFx { impact: FormId(0x202), shooter: FormId(0), point: [0.0, 0.0, 0.0], normal: [0.0, 0.0, 1.0], dir: [0.0, 0.0, -1.0], actor: Some(actor), no_spray: false, no_decal: false, splatter: false, shot: None }
    }

    /// #3776: A world decal under the limit stays indefinitely (well past `DECAL_LIFETIME`),
    /// whereas a body (skinned) decal always counts down `DECAL_LIFETIME` and fades out.
    #[test]
    fn world_decal_stays_past_lifetime_under_limit_while_body_decal_fades_out() {
        let (_inputs, mut world) = decal_world(MAX_DECALS);
        spawn_test_actor(&mut world, 0x100);
        place_hits(&mut world, vec![hit_world(10.0), hit_actor(0x100)]);
        assert_eq!(world.resource::<Decals>().live.len(), 2);
        let world_ent = world.resource::<Decals>().live[0].entity;
        let body_ent = world.resource::<Decals>().live[1].entity;
        assert!(!world.get::<Decal>(world_ent).unwrap().fading);
        assert!(world.get::<Decal>(body_ent).unwrap().fading);
        // #6939: a world decal fades out over a few units in front of its plane; a decal on
        // a body keeps its thin depth both ways round the limb.
        let fronts = [world_ent, body_ent].map(|e| {
            let m = world.get::<Decal>(e).unwrap().material.clone();
            world.resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>().get(&m).unwrap().extension.front_fade_factor
        });
        assert_eq!(fronts, [Some(WORLD_FRONT_FADE), None]);

        // At 9.5 s: body decal is halfway through its 1 s fade; world decal is untouched.
        tick_fade(&mut world, 9.5);
        assert!(world.get_entity(world_ent).is_ok());
        assert!(world.get_entity(body_ent).is_ok());
        let body_mat = world.get::<Decal>(body_ent).unwrap().material.clone();
        let world_mat = world.get::<Decal>(world_ent).unwrap().material.clone();
        assert!((world.resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>().get(&body_mat).unwrap().base.base_color.alpha() - 0.5).abs() < 1e-3);
        assert!((world.resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>().get(&world_mat).unwrap().base.base_color.alpha() - 1.0).abs() < 1e-3);

        // After 1.0 s more (10.5 s total): body decal is gone; world decal stays.
        tick_fade(&mut world, 1.0);
        assert!(world.get_entity(body_ent).is_err());
        assert!(world.get_entity(world_ent).is_ok());
        assert_eq!(world.resource::<Decals>().faded, 1);

        // Even 45 s later (55.5 s total): world decal under the limit is still alive at full alpha.
        tick_fade(&mut world, 45.0);
        assert!(world.get_entity(world_ent).is_ok());
        assert!((world.resource::<Assets<ForwardDecalMaterial<StandardMaterial>>>().get(&world_mat).unwrap().base.base_color.alpha() - 1.0).abs() < 1e-3);
        assert_eq!(world.resource::<Decals>().live.len(), 1);
    }

    /// #3776: Once more than `world_limit` world decals are placed, only the oldest excess
    /// decals start their `DECAL_LIFETIME` countdown and fade out; the newest `world_limit`
    /// decals stay alive well past `DECAL_LIFETIME`.
    #[test]
    fn world_decals_over_limit_start_fading_oldest_only() {
        let (_inputs, mut world) = decal_world(3);
        place_hits(&mut world, vec![hit_world(1.0), hit_world(2.0), hit_world(3.0)]);
        let e1 = world.resource::<Decals>().live[0].entity;
        let e2 = world.resource::<Decals>().live[1].entity;
        let e3 = world.resource::<Decals>().live[2].entity;
        tick_fade(&mut world, 20.0);
        assert_eq!(world.resource::<Decals>().live.len(), 3, "at the limit, none fade");

        // 4th and 5th world decals push e1 and e2 into fading; e3..e5 stay permanent.
        place_hits(&mut world, vec![hit_world(4.0), hit_world(5.0)]);
        let e4 = world.resource::<Decals>().live[3].entity;
        let e5 = world.resource::<Decals>().live[4].entity;
        assert!(world.get::<Decal>(e1).unwrap().fading);
        assert!(world.get::<Decal>(e2).unwrap().fading);
        assert!(!world.get::<Decal>(e3).unwrap().fading);
        assert!(!world.get::<Decal>(e4).unwrap().fading);
        assert!(!world.get::<Decal>(e5).unwrap().fading);

        // 9.5 s after displacement: e1 and e2 are fading (not yet despawned).
        tick_fade(&mut world, 9.5);
        assert_eq!(world.resource::<Decals>().live.len(), 5);
        // 1.0 s later (10.5 s): e1 and e2 are gone; e3, e4, e5 remain even after 30 s more.
        tick_fade(&mut world, 1.0);
        tick_fade(&mut world, 30.0);
        assert!(world.get_entity(e1).is_err());
        assert!(world.get_entity(e2).is_err());
        assert!(world.get_entity(e3).is_ok());
        assert!(world.get_entity(e4).is_ok());
        assert!(world.get_entity(e5).is_ok());
        assert_eq!(world.resource::<Decals>().live.len(), 3);
        assert_eq!(world.resource::<Decals>().faded, 2);
        assert_eq!(world.resource::<Decals>().over_cap, 0);
    }

    /// #3776: A rapid burst past `hard_ceiling(limit)` despawns the oldest world decals at
    /// the ceiling so total live decals stay strictly bounded.
    #[test]
    fn world_decal_burst_is_bounded_by_hard_ceiling() {
        let limit = 4;
        let ceiling = hard_ceiling(limit);
        assert_eq!(ceiling, 4 + DECAL_HARD_EXTRA);
        let (_inputs, mut world) = decal_world(limit);
        // Place 50 decals in batches of MAX_DECALS_PER_FRAME without advancing 10 s.
        for batch in 0..5 {
            let hits = (0..MAX_DECALS_PER_FRAME).map(|k| hit_world((batch * 10 + k) as f32 * 20.0)).collect();
            place_hits(&mut world, hits);
        }
        let st = world.resource::<Decals>();
        assert_eq!(st.placed, 50);
        assert_eq!(st.live.len(), ceiling, "live count stays at the hard ceiling");
        assert_eq!(st.peak, ceiling);
        assert_eq!(st.over_cap, (50 - ceiling) as u32);

        // Once 10.5 s pass with no new decals, the fading burst decals finish fading out,
        // leaving exactly `limit` newest world decals alive.
        tick_fade(&mut world, DECAL_LIFETIME + 0.5);
        assert_eq!(world.resource::<Decals>().live.len(), limit);
        assert_eq!(world.resource::<Decals>().faded, (ceiling - limit) as u32);
    }

    /// #3776: Actor (skinned) decals enforce `MAX_SKIN_DECALS` (24) globally in addition to
    /// `MAX_PER_ACTOR` (3) per actor, and always count down and fade out.
    #[test]
    fn skin_decals_enforce_global_limit_and_always_fade() {
        let (_inputs, mut world) = decal_world(MAX_DECALS);
        for actor in 1..=30u32 {
            spawn_test_actor(&mut world, actor);
        }
        for batch in 0..3u32 {
            let hits = (1..=10u32).map(|k| hit_actor(batch * 10 + k)).collect();
            place_hits(&mut world, hits);
        }
        let st = world.resource::<Decals>();
        assert_eq!(st.on_actors, 30);
        assert_eq!(st.live.len(), MAX_SKIN_DECALS);
        assert_eq!(st.over_cap, (30 - MAX_SKIN_DECALS) as u32);
        tick_fade(&mut world, DECAL_LIFETIME + 0.5);
        assert_eq!(world.resource::<Decals>().live.len(), 0);
        assert_eq!(world.resource::<Decals>().faded, MAX_SKIN_DECALS as u32);
    }

    /// #3776: The `decal-limit` setting row registers as a 4-choice list under Graphics,
    /// satisfies the note budget, raises the world decal limit live, and lowering it removes
    /// nothing immediately.
    #[test]
    fn decal_limit_setting_row_raises_limit_and_lowering_removes_nothing() {
        let mut app = App::new();
        add_row(&mut app, "Graphics");
        let settings = app.world().resource::<nvf_play::settings::Settings>();
        let i = settings.index(KEY).expect("decal-limit registered");
        let s = settings.list()[i];
        assert_eq!((s.group, s.label), ("Graphics", LABEL));
        assert_eq!(nvf_play::settings::note_over_budget(s.note), None);
        assert!(s.note.len() <= 200);
        assert_eq!(decal_limit_chosen(app.world()), "100");
        assert_eq!(app.world().resource::<DecalConfig>().world_limit, 100);
        assert_eq!(hard_ceiling(100), 132);
        assert_eq!(hard_ceiling(500), 625);

        assert!(nvf_play::settings::pick(app.world_mut(), i, "500"));
        assert_eq!(app.world().resource::<DecalConfig>().world_limit, 500);
        assert_eq!(decal_limit_chosen(app.world()), "500");

        // Lowering mid-game via the setting does not immediately remove live decals.
        let (_inputs, mut world) = decal_world(200);
        for batch in 0..12 {
            let hits = (0..10).map(|k| hit_world((batch * 10 + k) as f32 * 20.0)).collect();
            place_hits(&mut world, hits);
        }
        assert_eq!(world.resource::<Decals>().live.len(), 120);
        assert!(take_decal_limit(&mut world, "100"));
        assert_eq!(world.resource::<DecalConfig>().world_limit, 100);
        tick_fade(&mut world, 20.0);
        assert_eq!(world.resource::<Decals>().live.len(), 120, "lowering mid-game removes nothing immediately");
    }

    /// #3776: If a decal's parent cell unloaded earlier in the same frame (so the entity is
    /// already despawned while `st.live` still holds it before `fade` runs), crossing the
    /// world limit (`queue_silenced`) and crossing the hard ceiling (`try_despawn`) must not
    /// trigger a stray-entity error or panic.
    #[test]
    fn despawned_world_decal_in_live_queue_does_not_panic_when_marked_or_evicted() {
        let limit = 2;
        let ceiling = hard_ceiling(limit);
        let (_inputs, mut world) = decal_world(limit);
        place_hits(&mut world, vec![hit_world(1.0), hit_world(2.0)]);
        let dead = world.resource::<Decals>().live[0].entity;
        let alive = world.resource::<Decals>().live[1].entity;
        // Simulate parent cell unloading earlier in the same frame before `fade` prunes `st.live`.
        world.despawn(dead);
        assert!(world.get_entity(dead).is_err());

        // 3rd placement exceeds `limit` and marks `dead` via `queue_silenced` without panicking.
        place_hits(&mut world, vec![hit_world(3.0)]);
        assert!(world.resource::<Decals>().live[0].fading);
        assert!(!world.get::<Decal>(alive).unwrap().fading);

        // Exceeding `hard_ceiling` evicts `dead` via `try_despawn` without panicking.
        for batch in 0..4 {
            let hits = (0..MAX_DECALS_PER_FRAME).map(|k| hit_world(100.0 + (batch * 10 + k) as f32 * 20.0)).collect();
            place_hits(&mut world, hits);
        }
        assert_eq!(world.resource::<Decals>().live.len(), ceiling);
        assert!(!world.resource::<Decals>().live.iter().any(|l| l.entity == dead));
    }
    #[test]
    fn blood_on_a_grey_texture_shows_the_records_colour() {
        // #5447 and #6939: BloodSpoutRedData's (170, 0, 4) over FXBloodSplatterDecals01
        // (opaque greys 38 to 74, median 49): the brightest texel shows the colour at
        // WORLD_BLOOD_LIGHT of its linear light (#5447, 0.9.2 reports: a flat bright red).
        let red = decal_tint([170, 0, 4], r"Decals\FXBloodSplatterDecals01.dds", true).to_linear();
        let lin = |g: u8| Color::srgb_u8(g, g, g).to_linear().red;
        let want = Color::srgb_u8(170, 0, 4).to_linear();
        assert!((red.red * lin(74) - want.red * WORLD_BLOOD_LIGHT).abs() < 1e-4, "the brightest texel shows the colour, darkened: {red:?}");
        assert!(red.green.abs() < 1e-6 && red.blue * lin(74) < 0.01);
        // #6939: the median texel is darker than the colour (not the flat "ketchup" red of
        // PR #5658, where it showed the colour and brighter texels went above it), but
        // #5447: still red, not the near-black plain multiply (red 0.012 in linear light).
        let median = Color::LinearRgba(LinearRgba::new(red.red * lin(49), 0.0, red.blue * lin(49), 1.0)).to_srgba();
        assert!(median.red > 60.0 / 255.0 && median.red < 85.0 / 255.0, "the median texel, a dark red: {median:?}");
        assert!(want.red * lin(49) < 0.02, "the plain multiply is near black");
        // #6976: insect blood (255, 245, 176), (241, 255, 193) and the glowing ones'
        // (215, 255, 94) keep their hue, but no lighter than the human blood: the brightest
        // texel's strongest channel is the red's 170, not near white.
        for colour in [[255, 245, 176], [241, 255, 193], [215, 255, 94]] {
            let t = decal_tint(colour, r"Decals\FXBloodSplatterDecals01.dds", true).to_linear();
            let want = Color::srgb_u8(colour[0], colour[1], colour[2]).to_linear();
            let top = [t.red, t.green, t.blue].map(|c| c * lin(74));
            let peak = top.iter().fold(0.0f32, |a, &c| a.max(c));
            assert!((peak - want.red.max(want.green).max(want.blue) * lin(170) * WORLD_BLOOD_LIGHT).abs() < 1e-4, "{colour:?} gives {t:?}");
            assert!((peak - Color::srgb_u8(170, 170, 170).to_linear().red * WORLD_BLOOD_LIGHT).abs() < 1e-4, "{colour:?}: as light as the red");
            for (c, w) in top.iter().zip([want.red, want.green, want.blue]) {
                assert!((c / peak - w / want.red.max(want.green).max(want.blue)).abs() < 1e-4, "{colour:?} keeps its hue: {t:?}");
            }
        }
        // The bug blood's median texel reads as an olive green, not near white (it was
        // about sRGB (167, 180, 135)).
        let bug = decal_tint([241, 255, 193], r"Decals\FXBloodSplatterDecals01.dds", true).to_linear();
        let median = Color::LinearRgba(LinearRgba::new(bug.red * lin(49), bug.green * lin(49), bug.blue * lin(49), 1.0)).to_srgba();
        assert!(median.green < 130.0 / 255.0 && median.green > median.red && median.red > median.blue, "the bug blood's median texel: {median:?}");
        // On a body, or another texture: the plain multiply.
        assert_eq!(decal_tint([170, 0, 4], r"Decals\FXBloodSplatterDecals01.dds", false), Color::srgb_u8(170, 0, 4));
        assert_eq!(decal_tint([255, 255, 255], r"Decals\ImpactDecalBallistic01.dds", true), Color::srgb_u8(255, 255, 255));
        // #5447: no strong sheen on world blood (it washed the red to pink in sunlight).
        assert!(grey_blood(r"Decals/FXBloodSplatterDecals01.dds", true).is_some());
        assert!(grey_blood(r"Decals\FXBloodSplatterDecals01.dds", false).is_none());
    }
}
