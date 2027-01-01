//! The Graphics tab's two rows over other rows (#1966; docs/spec-notes/quality-presets.md):
//!
//! - **Quality preset**: Low, Medium, High, Very High from the install's own preset files,
//!   `low.ini`, `medium.ini`, `high.ini` and `VeryHigh.ini` beside `Fallout_default.ini`
//!   [documented: the install's files; docs/spec-notes/quality-presets.md]. Taking one sets
//!   the rows its keys map to ([`MAPPED`]) to the file's values, each through the row's own
//!   setter, as a change on the page would. The row reads the first preset whose values
//!   all the mapped rows hold, else Custom [design: #1966]: a change to one of those rows
//!   shows Custom at once, and moving it back shows the preset again. Custom is what the
//!   row reads, not a choice to take; the list offers it only while the rows match no
//!   preset (as the colour lists' Custom, `nvf_play::ui_colour`, it is then the one chosen)
//!   [design].
//! - **The Look by Quality table** ([`TABLE`], #6473): every other Graphics row is in it or
//!   in [`LEFT_OUT`] with its reason (a test holds it). Beside the files' rows it gives each
//!   row the most a tier allows, in each look (Vanilla, Enhanced): taking a tier lowers a row
//!   above it and never turns one up, and the row reads a tier only while each is at or
//!   under it. In the Vanilla look every effect's most is Off, so the vanilla picture does
//!   not change. **Slice 1 lowers no row** (owner decision 2026-12-13): every most is `Free`
//!   until slice 2 sets the caps written beside each line.
//! - The **Enhanced effects** row that set every effect switch at once (#1966) is gone [design:
//!   owner 2026-11-15, the menu overhaul: "no need to have it twice"]; the effects keep
//!   their own rows. The files' rows and the effects never overlap (a files' row is the
//!   same in both looks, `enhanced_keys`), so a preset turns no effect on.
//!
//! **Read at run time, never written.** The values come from the player's install each run
//! (`fnv_install::GameInstall::open(--data)`'s root folder, matched without case); nothing
//! from the files is in NVForever. A file that is missing or unreadable leaves its preset
//! out of the list, said once in the log; with none of the four the Quality row is not
//! registered (the issue: "Without the files the row is not shown"). Test aid
//! [`PRESETS_ENV`] reads them from another folder (the smoke fixtures' made-up files).
//!
//! **Kept in `NVForever.ini`** like the other lists, as the name the row reads
//! (`quality=Custom`). The rows are kept on their own and are the truth: the stored name
//! sets nothing at the start, so a test run's command line still wins over the INI row by
//! row (#1382) [design: #1966 review]. The row names no command-line switch, so the INI read
//! never says one was overridden. Rows that are lists now (Sun Shadows, Shadow Filtering,
//! Shadow Distance) take a preset's value as the choice nearest it.
//!
//! **Defaults unchanged**: nothing here changes a row until the player takes a choice; the
//! game starts with today's values and the maintainer's vanilla look
//! (`graphics::PLAY_DEFAULT`), and the Quality row reads whichever preset they match
//! [design: #1966 point 4].

use crate::graphics;
#[cfg(test)]
use crate::graphics::{Graphics, Preset as Look};
use crate::Args;
use bevy::prelude::*;
use nvf_play::settings::{self, add_choice_list, choice_index, choice_part, ChoiceList, Setting, Settings};
use std::path::{Path, PathBuf};

/// The settings key of the Quality row.
pub const QUALITY_KEY: &str = "quality";
/// What the row reads when the rows match no preset.
pub const CUSTOM: &str = "Custom";
/// The Quality row's note.
const QUALITY_NOTE: &str = "Uses the game folder's low.ini to VeryHigh.ini, plus Smooth terrain (Off at Low, Medium, Deck). Steam Deck: High, no sun shadows. Custom: none match.";

/// Test aid: the folder the preset files are read from instead of the game folder (smoke
/// scenarios use made-up files; a folder without them shows the row missing).
pub const PRESETS_ENV: &str = "NVF_PLAY_TEST_QUALITY_PRESETS";

/// The presets: the name the row shows (our own words: the load order has no game setting
/// for them [documented: FalloutNV.esm holds no "Very High" string, searched 2026-11-09])
/// and the file beside `Fallout_default.ini` [documented: the install's files].
pub const PRESETS: [(&str, &str); 4] = [("Low", "low.ini"), ("Medium", "medium.ini"), ("High", "high.ini"), ("Very High", "VeryHigh.ini")];

/// How a preset key's value becomes a row's value [design: #1966].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Map {
    /// A switch row: on when the number is not 0.
    Switch,
    /// A slider row's part: the number against the largest number the preset files found
    /// give that key (the fullest preset draws at 100%), brought onto the slider's range
    /// and steps by the row.
    Part,
    /// The Shadow filtering row: 0 is Fast, any other number Smooth (the vanilla filter);
    /// Temporal is NVForever's own and no preset takes it [design; what the original does
    /// with each number is not known: hypothesis].
    ShadowFilter,
}

/// A preset key and the row it sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapped {
    pub section: &'static str,
    pub key: &'static str,
    pub row: &'static str,
    pub map: Map,
}

const fn mapped(section: &'static str, key: &'static str, row: &'static str, map: Map) -> Mapped {
    Mapped { section, key, row, map }
}

/// The preset keys that set a row, in the files' order [design: #1966; which key means
/// what is read from its name, docs/spec-notes/quality-presets.md]. Anti-aliasing (the
/// files' multisampling) and FSR are left to their own rows until the maintainer says
/// otherwise (#1966's question), and the anisotropy to the enhanced effects.
pub const MAPPED: [Mapped; 9] = [
    mapped("Display", "fShadowLODStartFade", "shadow-distance", Map::Part),
    mapped("Display", "bDrawShadows", "sun-shadows", Map::Switch),
    mapped("Display", "iShadowFilter", "shadow-filter", Map::ShadowFilter),
    mapped("LOD", "fLODFadeOutMultActors", "actor-distance", Map::Part),
    mapped("LOD", "fLODFadeOutMultObjects", "object-distance", Map::Part),
    mapped("LOD", "fLODFadeOutMultItems", "item-distance", Map::Part),
    mapped("Grass", "fGrassStartFadeDistance", "grass-distance", Map::Part),
    mapped("Water", "bUseWaterReflections", "water-mirror", Map::Switch),
    mapped("BlurShaderHDR", "bDoHighDynamicRange", "glow", Map::Switch),
];

/// The preset files' other keys: no NVForever row counts for them, so a preset leaves them
/// unused (docs/spec-notes/quality-presets.md says why for each) [design: #1966].
pub const UNUSED: [(&str, &str); 32] = [
    ("Display", "iMultiSample"),
    ("Display", "iWaterMultisamples"),
    ("Display", "bTransparencyMultisampling"),
    ("Display", "iMaxDecalsPerFrame"),
    ("Display", "iMaxAnisotropy"),
    ("Display", "iTexMipMapSkip"),
    ("Display", "iTexMipMapMinimum"),
    ("Display", "fDecalLOD1"),
    ("Display", "fDecalLOD2"),
    ("Display", "iActorShadowCountInt"),
    ("Display", "iActorShadowCountExt"),
    ("Display", "fSpecularLODStartFade"),
    ("Display", "fLightLODStartFade"),
    ("Display", "iShadowMapResolution"),
    ("TerrainManager", "fTreeLoadDistance"),
    ("TerrainManager", "fBlockLoadDistanceLow"),
    ("TerrainManager", "fBlockLoadDistance"),
    ("TerrainManager", "fSplitDistanceMult"),
    ("TerrainManager", "fHighBlockLoadDistanceLow"),
    ("Grass", "b30GrassVS"),
    ("Imagespace", "bDoDepthOfField"),
    ("Imagespace", "iRadialBlurLevel"),
    ("Water", "bUseWaterRefractions"),
    ("Water", "bUseWaterReflectionBlur"),
    ("Water", "bUseWaterDisplacements"),
    ("Water", "bUseWaterDepth"),
    ("Water", "iWaterReflectWidth"),
    ("Water", "iWaterReflectHeight"),
    ("Water", "bReflectExplosions"),
    ("Water", "iWaterBlurAmount"),
    ("Water", "bAutoWaterSilhouetteReflections"),
    ("Water", "bForceHighDetailReflections"),
];

/// NVForever's own rows a preset sets beside the files' keys: (preset, row, the choice it
/// takes) [design, #2864]. Smooth terrain is not in the original, so no preset file names
/// it; on an integrated GPU (Intel N150, 1920x1080, the Low preset's rows, Goodsprings at
/// noon) 4 x 4 costs 9 ms of a 73 ms frame and 2 x 2 3 ms [observed: #2864], so the two
/// lower presets turn it off and the two upper ones keep the default. The row applies at
/// the next start (`nvf_play::smooth_terrain`), and so does a preset's change to it.
pub const OWN: [(&str, &str, &str); 5] = [
    ("Low", nvf_play::smooth_terrain::KEY, "Off"),
    ("Medium", nvf_play::smooth_terrain::KEY, "Off"),
    ("High", nvf_play::smooth_terrain::KEY, "4 x 4"),
    ("Very High", nvf_play::smooth_terrain::KEY, "4 x 4"),
    (STEAM_DECK, nvf_play::smooth_terrain::KEY, "Off"),
];

/// NVForever's own preset for the Steam Deck (#3909), our own name [design]: the install's
/// High (its file's rows, read as for the others, so no value of the file is here) with the
/// two additions of NVForever that cost the most on the Deck's GPU turned off, as the
/// original draws: no sun shadows (the original casts none from the world, docs/spec-notes/
/// world.md §6) and no smooth terrain (not in the original, [`OWN`]). Offered only while
/// High is: it is made from High's file.
pub const STEAM_DECK: &str = "Steam Deck";

/// The rows the Steam Deck preset takes from High with another value: (row, value as
/// `Setting::value` gives it) [design, #3909: measured on a Steam Deck LCD at 1280x800,
/// SMAA, Goodsprings, Novac and Primm at noon: sun shadows and smooth terrain off took 59.3,
/// 52.5 and 54.6 frames a second to 67.6, 62.3 and 68.1].
pub const STEAM_DECK_ROWS: [(&str, f32); 1] = [("sun-shadows", 0.0)];

/// The Steam Deck preset from High ([`STEAM_DECK`]): High's rows with [`STEAM_DECK_ROWS`]
/// in their place, and its own rows' choices ([`OWN`]).
pub fn steam_deck_from(high: &QualityPreset) -> QualityPreset {
    let rows = high.rows.iter().map(|&(k, v)| (k, STEAM_DECK_ROWS.iter().find(|(r, _)| *r == k).map_or(v, |(_, d)| *d))).collect();
    QualityPreset { label: STEAM_DECK, rows, choices: own_choices(STEAM_DECK) }
}

/// The tiers of the Look by Quality table ([`TABLE`]), in the order of its columns: the four
/// files' presets ([`PRESETS`]) and the Steam Deck's ([`STEAM_DECK`]).
pub const TIERS: [&str; 5] = ["Low", "Medium", "High", "Very High", STEAM_DECK];

/// The most a tier allows one row ([`TABLE`]) [design: #6473].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    /// No limit: taking the tier leaves the row as it is, as every pick did before the table.
    Free,
    /// At most this choice, in the row's order (a list's choices, a switch's `Off` then `On`):
    /// a row above it is lowered to it, one at or under it is left as it is. A tier never
    /// turns a row up.
    At(&'static str),
}

/// What a tier does with one Graphics row ([`TABLE`]) [design: #6473].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// Set to its value, the same in both looks: a preset file's ([`MAPPED`], read at run
    /// time, so no value of the files is here) or NVForever's own choice ([`OWN`]).
    Files,
    /// The most each tier allows ([`TIERS`]' order), the same in both looks: a row the
    /// original's picture has too, or a cost both looks share.
    AtMost([Cap; 5]),
    /// An addition of NVForever's (an effect: off in the Vanilla look): the most each tier
    /// allows in each look. Vanilla's is `Off` at every tier (a test holds it), so taking a
    /// tier in the Vanilla look turns no effect on and leaves the vanilla picture as it is.
    Effect { vanilla: [Cap; 5], enhanced: [Cap; 5] },
}

use Cap::{At, Free};

const OFF: Cap = At("Off");
/// No limit at any tier.
const FREE: [Cap; 5] = [Free; 5];
/// The Vanilla look of every effect: off at every tier.
const VANILLA: [Cap; 5] = [OFF; 5];

/// An effect off in the Vanilla look whose Enhanced look each tier caps at `enhanced`.
const fn effect(enhanced: [Cap; 5]) -> Entry {
    Entry::Effect { vanilla: VANILLA, enhanced }
}

/// The Look by Quality table [design: #6473, step 2 of #5197]: for each Graphics row, what
/// each tier ([`TIERS`]) does with it in each look (`graphics::Preset`). Every Graphics row
/// is here or in [`LEFT_OUT`] with its reason, and a test fails while one is in neither, so a
/// new row has to say what the tiers do with it. The page's order.
///
/// **Slice 1 lowers no row** (owner decision 2026-12-13 on #7813): every tier's most is
/// `Free` in the Enhanced look, so taking a tier sets the files' rows and NVForever's own
/// rows ([`Entry::Files`]) as before the table and leaves every other row as it is. The
/// table, the every-row test and the lowering ([`apply_preset`]) are in place so that slice 2
/// changes only values; the caps slice 2 is to weigh are beside each line ("Slice 2: …"),
/// chosen thus [design]:
/// - **High and Very High limit nothing**: they do what they did before the table.
/// - **Low, Medium and Steam Deck** cap a row at the value a fresh install has in that look
///   (today's default) where its cost is not measured; rows off in both looks (the
///   experimental additions) are therefore off at those tiers.
/// - **Below the default** only where the cost is measured on more than one machine class:
///   the GTX 1050 at 1920x1080 (docs/design/frame-rate-audit.md §14, #4949) and the Radeon
///   780M at 1280x800 (#5229's sweep, posted on #5197 2026-12-10, whose RTX 4080 runs
///   separate few rows) [observed: both]. Two rows: the full-detail ring and ambient
///   occlusion at Low and Steam Deck.
/// - **Steam Deck** takes Low's caps: its GPU is of the 780M's class, and its rows are
///   High's file values ([`steam_deck_from`]).
///
/// **The Vanilla look** caps every effect at Off, in slice 1 too: a look is Vanilla only
/// while every effect row is Off ([`current_look`]), so that lowers nothing either.
///
/// A row whose cost was measured cites it beside its line; the others say "unmeasured". The
/// costs are each row against a fresh install's value, the rest of the picture unchanged.
pub const TABLE: [(&str, Entry); 56] = [
    // Shadows.
    ("sun-shadows", Entry::Files),
    ("shadow-filter", Entry::Files),
    // 4096: +4.3 ms frame (GTX 1050), +3.9 ms GPU (780M) [observed]; 2048 is the default.
    // Slice 2: 2048 at most at Low, Medium and Steam Deck.
    ("shadow-resolution", Entry::AtMost(FREE)),
    ("shadow-distance", Entry::Files),
    // On in Enhanced, unmeasured: kept.
    ("fine-shadows", effect(FREE)),
    // Off in both looks; with terrain shadows +1.8 ms (GTX 1050) [observed].
    // Slice 2, each: Off at Low, Medium and Steam Deck.
    ("cloud-shadows", effect(FREE)),
    ("terrain-shadows", effect(FREE)),
    ("screen-space-shadows", effect(FREE)),
    // Off in both looks; Quality +1.7 ms (GTX 1050) [observed].
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("light-shadows", effect(FREE)),
    // Lighting and Effects.
    // Quality in Enhanced; Quality +5.1 ms and Performance +4.0 ms (GTX 1050), Performance
    // +2.4 ms GPU (780M) [observed].
    // Slice 2: Performance at most at Low and Steam Deck in Enhanced.
    ("ambient-occlusion", effect(FREE)),
    // Off in both looks; High +21.6 ms, Performance +7.3 ms (GTX 1050), High +2.8 ms GPU
    // (780M) [observed].
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("volumetric-clouds", effect(FREE)),
    // How high the archetype clouds stand (greyed unless Volumetric clouds and Physical lighting
    // draw them): no cost of its own beyond the moved plane, unmeasured; no tier changes it.
    ("cloud-height", Entry::AtMost(FREE)),
    // On in Enhanced, unmeasured: kept.
    ("light-shafts", effect(FREE)),
    // Off in both looks; heat haze, desert haze and aerial perspective together +3.5 ms
    // (GTX 1050) [observed].
    // Slice 2, each: Off at Low, Medium and Steam Deck.
    ("heat-haze", effect(FREE)),
    ("desert-haze", effect(FREE)),
    // Off in both looks; +4.9 ms (GTX 1050), +2.3 ms GPU (780M) [observed].
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("volumetric-light", effect(FREE)),
    // A strength of Volumetric light (greyed while it is off): its cost is that row's.
    ("volumetric-light-strength", Entry::AtMost(FREE)),
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("aerial-perspective", effect(FREE)),
    // Off in both looks, unmeasured.
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("night-sky-detail", effect(FREE)),
    // A lighting model more than a cost: Max with it ran 9.7, 11.1 and 8.4 fps against
    // Max's 10, 13 and 9 (GTX 1050) [observed], within two launches' spread; no tier
    // changes it. Off in both looks, so off in the Vanilla look as every effect.
    ("physical-pbr", effect(FREE)),
    // Off in both looks, unmeasured.
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("subsurface-scattering", effect(FREE)),
    // Off in both looks; +3.4 ms GPU (780M) [observed].
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("ssgi", effect(FREE)),
    // Off in both looks, need ray tracing, unmeasured.
    // Slice 2, each: Off at Low, Medium and Steam Deck.
    ("rt-bounce-light", effect(FREE)),
    ("rt-bounce-light-outdoors", effect(FREE)),
    ("rt-lamp-shadows", effect(FREE)),
    // On in Enhanced, unmeasured: kept.
    ("bloom", effect(FREE)),
    ("glow", Entry::Files),
    // On in both looks (the original's picture), unmeasured: kept.
    ("eye-adaptation", Entry::AtMost(FREE)),
    ("neon-glow", Entry::AtMost(FREE)),
    // Water. On in Enhanced, unmeasured: kept.
    ("water-reflections", effect(FREE)),
    ("water-mirror", Entry::Files),
    ("water-effects", effect(FREE)),
    // Detail and Distance.
    // On in both looks (the original's picture): Off saved 2.0 ms GPU (780M) [observed], but
    // the world then ends at the loaded cells; no tier turns it off.
    ("distant-lod", Entry::AtMost(FREE)),
    // 7 x 7 in Enhanced; 9 x 9 +9.1 ms (GTX 1050), +5.4 ms GPU (780M), +0.26 ms GPU (RTX 4080);
    // 7 x 7 +2.0 ms GPU (780M) [observed].
    // Slice 2: Off at Low and Steam Deck, 7 x 7 at most at Medium, in Enhanced.
    ("full-detail", effect(FREE)),
    // Off in both looks; 12 cells +2.1 ms (GTX 1050), +0.5 ms frame (RTX 4080) [observed].
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("distant-objects", effect(FREE)),
    // On in both looks (the original's picture), unmeasured: kept.
    ("grass", Entry::AtMost(FREE)),
    // Full by default; video memory rather than frame time, and it applies at the next start,
    // unmeasured: kept. Its choices run largest first (Full, Half, Quarter), so a most here
    // would hold it smaller, not larger.
    ("texture-size", Entry::AtMost(FREE)),
    // On in Enhanced, not measured by the short sweep: kept.
    ("anisotropic", effect(FREE)),
    // Sky and room in both looks; Scene draws the scene again, unmeasured.
    // Slice 2: Sky and room at most at Low, Medium and Steam Deck.
    ("authored-reflections", Entry::AtMost(FREE)),
    // Off in both looks; an addition, so an effect. Its cost is unmeasured on the machine
    // classes the caps are weighed on.
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("screen-space-reflections", effect(FREE)),
    // A strength of Screen-space reflections (no cost while it is off): unmeasured, kept.
    ("screen-space-reflections-reach", Entry::AtMost(FREE)),
    // Off in both looks; parallax +0.7 ms (GTX 1050, within noise) [observed], the others
    // unmeasured.
    // Slice 2, each: Off at Low, Medium and Steam Deck.
    ("terrain-height-blend", effect(FREE)),
    ("terrain-anti-tiling", effect(FREE)),
    ("terrain-parallax", effect(FREE)),
    // Strengths of Terrain parallax (no cost while it is off): unmeasured, kept.
    ("terrain-parallax-depth", Entry::AtMost(FREE)),
    ("terrain-parallax-contrast", Entry::AtMost(FREE)),
    // Off in both looks; +8.6 ms (GTX 1050), +2.2 ms GPU (780M) [observed].
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("mesh-terrain-blend", effect(FREE)),
    // Saves GPU time where the GPU holds the frame and costs the processor some: no tier
    // changes it.
    ("occlusion-culling", Entry::AtMost(FREE)),
    ("smooth-terrain", Entry::Files),
    // 100 by default; higher limits cost GPU time, unmeasured.
    // Slice 2: 100 at most at Low, Medium and Steam Deck.
    ("decal-limit", Entry::AtMost(FREE)),
    ("object-distance", Entry::Files),
    ("actor-distance", Entry::Files),
    ("item-distance", Entry::Files),
    ("grass-distance", Entry::Files),
    // A slider, unmeasured: kept (the table names choices, not parts).
    ("tree-distance", Entry::AtMost(FREE)),
    // Off in both looks, unmeasured.
    // Slice 2: Off at Low, Medium and Steam Deck.
    ("distant-lights", effect(FREE)),
];

/// The table the tiers read: [`TABLE`]. A unit test may lay its own on its thread
/// (the unit tests): slice 1's table lowers nothing, and the lowering is still tested.
fn table() -> &'static [(&'static str, Entry)] {
    #[cfg(test)]
    if let Some(t) = TEST_TABLE.with(std::cell::Cell::get) {
        return t;
    }
    &TABLE
}

#[cfg(test)]
thread_local! {
    static TEST_TABLE: std::cell::Cell<Option<&'static [(&'static str, Entry)]>> = const { std::cell::Cell::new(None) };
}

/// The Graphics rows no tier sets, each with its reason [design: #6473]. The Quality row
/// itself is not a row it sets.
pub const LEFT_OUT: [(&str, &str); 6] = [
    ("rt-bounce-look", "a look of the bounce light, not a cost"),
    ("tonemap-preset", "a look (tonemapping and grading), not a cost"),
    ("grade", "a look (the image space's grade, Off for comparisons), not a cost"),
    ("authored-materials", "content: whether a material pack's maps are used"),
    ("texture-streaming", "read once at the start, on by default: it moves video memory to what is on screen, not a cost"),
    ("no-interior-sun-shadows", "a look (no sun shadows in interiors with their own lighting, #5246), not a cost"),
];

/// Row `key`'s place now and the place of choice `name` in the row's order (a list's
/// choices, a switch's `Off` then `On`); `None`: the row is not registered this run, is a
/// slider, or has no choice of that name.
fn places(world: &World, settings: &Settings, key: &str, name: &str) -> Option<(usize, usize)> {
    let i = settings.index(key)?;
    if let Some(c) = settings.choices(i) {
        let names = (c.names)(world);
        let now = (c.chosen)(world);
        return Some((names.iter().position(|n| *n == now)?, names.iter().position(|n| n == name)?));
    }
    let s = settings.list()[i];
    if s.slider.is_some() {
        return None;
    }
    Some((usize::from((s.get)(world)), ["Off", "On"].iter().position(|n| *n == name)?))
}

/// The look the rows are in now [design: #6473]: Enhanced while any effect row of the table
/// ([`Entry::Effect`]) is above Off, else Vanilla. No row holds the look since the Look row
/// went (#5814); `--graphics` and each effect's row set it.
pub fn current_look(world: &World) -> graphics::Preset {
    let Some(settings) = world.get_resource::<Settings>() else { return graphics::Preset::Vanilla };
    let on = table().iter().any(|(key, e)| matches!(e, Entry::Effect { .. }) && places(world, settings, key, "Off").is_some_and(|(now, off)| now > off));
    if on {
        graphics::Preset::Enhanced
    } else {
        graphics::Preset::Vanilla
    }
}

/// The most tier `label` allows each row in `look` ([`TABLE`]): (row, choice), the rows it
/// does not limit left out; none for a name not in [`TIERS`].
pub fn caps(label: &str, look: graphics::Preset) -> Vec<(&'static str, &'static str)> {
    let Some(t) = TIERS.iter().position(|n| n.eq_ignore_ascii_case(label.trim())) else { return Vec::new() };
    table()
        .iter()
        .filter_map(|(key, e)| {
            let cap = match e {
                Entry::Files => return None,
                Entry::AtMost(c) => c[t],
                Entry::Effect { vanilla, enhanced } => match look {
                    graphics::Preset::Vanilla => vanilla[t],
                    graphics::Preset::Enhanced => enhanced[t],
                },
            };
            match cap {
                At(name) => Some((*key, name)),
                Free => None,
            }
        })
        .collect()
}

/// Whether row `key` is at or under `name` now; `None`: not asked (not registered, a slider,
/// a choice it lacks, or greyed: what a greyed row holds draws nothing, and it takes no
/// edit).
fn within(world: &World, settings: &Settings, key: &str, name: &str) -> Option<bool> {
    let i = settings.index(key)?;
    if settings.disabled_status(world, i).is_some() {
        return None;
    }
    places(world, settings, key, name).map(|(now, cap)| now <= cap)
}

/// A preset as rows: its name, each mapped row's value, as `Setting::value` gives it
/// (a switch 1 or 0, a slider its part), and the choices of NVForever's own rows ([`OWN`]).
#[derive(Clone, Debug, PartialEq)]
pub struct QualityPreset {
    pub label: &'static str,
    pub rows: Vec<(&'static str, f32)>,
    pub choices: Vec<(&'static str, &'static str)>,
}

/// [`OWN`]'s rows for the preset named `label`.
pub fn own_choices(label: &str) -> Vec<(&'static str, &'static str)> {
    OWN.iter().filter(|(p, _, _)| *p == label).map(|(_, row, choice)| (*row, *choice)).collect()
}

/// The presets offered this run (those whose file was read), in [`PRESETS`]' order, and
/// the folder they came from.
#[derive(Resource, Clone, Debug, Default)]
pub struct QualityPresets {
    pub dir: PathBuf,
    pub presets: Vec<QualityPreset>,
}

/// Preset names, each with a text: a file's contents, or why it was not read.
pub type Named = Vec<(&'static str, String)>;

/// The preset files of `dir`: (name, text) for each read, (name, why) for each not.
pub fn read_files(dir: &Path) -> (Named, Named) {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for (label, file) in PRESETS {
        let Some(path) = fnv_install::child_ci(dir, file).filter(|p| p.is_file()) else {
            missing.push((label, format!("{file} not found")));
            continue;
        };
        match std::fs::read(&path) {
            Ok(bytes) => found.push((label, decode(&bytes))),
            Err(e) => missing.push((label, format!("{file} not read: {e}"))),
        }
    }
    (found, missing)
}

/// A preset file's text [design: #1966 review]. The install's files are plain 8-bit text,
/// keys and numbers ASCII [documented: the four files]; a file saved again by an editor may
/// carry a byte order mark, which would hide the first `[Display]` heading from the INI
/// reader. So: a UTF-8 mark is dropped; a UTF-16 mark (FF FE little end first, FE FF big
/// end first) decodes the rest as UTF-16; anything else is read as UTF-8, a byte that is
/// not (the code page's letters, only ever in comments or values) becoming U+FFFD, which no
/// key or number holds. A file in UTF-16 without its mark reads as no keys at all, and
/// [`build`] then says its preset sets no row.
pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], le: bool| {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|&pair| if le { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) }).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `[section] key` of `text` as a finite number.
fn number(text: &str, section: &str, key: &str) -> Option<f32> {
    fnv_install::ini_get(text, section, key)?.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// The Shadow filtering row's part for a preset's number ([`Map::ShadowFilter`]).
fn shadow_filter_part(v: f32) -> f32 {
    use bevy::light::ShadowFilteringMethod as M;
    let method = if v.round() == 0.0 { M::Hardware2x2 } else { M::Gaussian };
    let i = graphics::SHADOW_FILTERS.iter().position(|&(_, m)| m == method).unwrap_or(1);
    choice_part(i, graphics::SHADOW_FILTERS.len())
}

/// The presets of the files read (`files`: name and text, in [`PRESETS`]' order), and what
/// in them is not taken: a mapped key whose value is not a number, a scaled key no file
/// gives a number above 0, a key that is neither mapped nor known as unused. A key a file
/// lacks leaves its row out of that preset.
pub fn build(files: &[(&'static str, String)]) -> (Vec<QualityPreset>, Vec<String>) {
    let mut problems = Vec::new();
    // The largest number of each scaled key over the files.
    let most: Vec<Option<f32>> = MAPPED
        .iter()
        .map(|m| {
            (m.map == Map::Part).then(|| files.iter().filter_map(|(_, t)| number(t, m.section, m.key)).fold(f32::MIN, f32::max)).filter(|v| *v > 0.0)
        })
        .collect();
    for (m, top) in MAPPED.iter().zip(&most) {
        let given = files.iter().any(|(_, t)| fnv_install::ini_get(t, m.section, m.key).is_some());
        if m.map == Map::Part && top.is_none() && given {
            problems.push(format!("[{}] {} is above 0 in no preset file, so {} is not set by any", m.section, m.key, m.row));
        }
    }
    let presets = files
        .iter()
        .map(|(label, text)| {
            let mut rows = Vec::new();
            for (m, top) in MAPPED.iter().zip(&most) {
                let Some(raw) = fnv_install::ini_get(text, m.section, m.key) else { continue };
                let Some(v) = raw.trim().parse::<f32>().ok().filter(|v| v.is_finite()) else {
                    problems.push(format!("{label}: [{}] {}={} is not a number; {} is left out", m.section, m.key, raw.trim(), m.row));
                    continue;
                };
                let value = match m.map {
                    Map::Switch => f32::from(u8::from(v != 0.0)),
                    Map::ShadowFilter => shadow_filter_part(v),
                    Map::Part => match top {
                        Some(top) => (v / top).clamp(0.0, 1.0),
                        None => continue,
                    },
                };
                rows.push((m.row, value));
            }
            for (section, key) in keys(text) {
                let known = MAPPED.iter().any(|m| m.section.eq_ignore_ascii_case(&section) && m.key.eq_ignore_ascii_case(&key))
                    || UNUSED.iter().any(|(s, k)| s.eq_ignore_ascii_case(&section) && k.eq_ignore_ascii_case(&key));
                if !known {
                    problems.push(format!("{label}: [{section}] {key} is not a key the presets are known to set; not used"));
                }
            }
            if rows.is_empty() {
                problems.push(format!("{label}: none of the keys that set a row is in it (not an INI of the presets, or an encoding not read); it sets no row"));
            }
            QualityPreset { label, rows, choices: own_choices(label) }
        })
        .collect::<Vec<_>>();
    let mut presets = presets;
    if let Some(deck) = presets.iter().find(|p| p.label == "High").map(steam_deck_from) {
        presets.push(deck);
    }
    (presets, problems)
}

/// Every `[section] key` of an INI text, in order.
fn keys(text: &str) -> Vec<(String, String)> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with(';') || t.starts_with('#') {
            continue;
        }
        if let Some(s) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim().to_string();
        } else if let Some((k, _)) = t.split_once('=') {
            out.push((section.clone(), k.trim().to_string()));
        }
    }
    out
}

/// Whether row `key` holds `target` now: a slider by its value on its steps, a switch by
/// on or off; `None` when the row is not registered this run.
fn holds(world: &World, settings: &Settings, key: &str, target: f32) -> Option<bool> {
    let i = settings.index(key)?;
    let s = settings.list()[i];
    // A list (a row that was a slider, the menu overhaul): its choice the value's.
    if let Some(c) = settings.choices(i) {
        let names = (c.names)(world);
        let now = (c.chosen)(world);
        return Some(names.get(choice_index(target, names.len())).is_some_and(|n| *n == now));
    }
    Some(match s.slider {
        Some(sl) => sl.fit((sl.get)(world)) == sl.fit(target),
        None => (s.get)(world) == (target > 0.5),
    })
}

/// Whether list row `key` shows the choice `name` now; `None` when the row is not
/// registered this run.
fn holds_choice(world: &World, settings: &Settings, key: &str, name: &str) -> Option<bool> {
    let c = settings.choices(settings.index(key)?)?;
    Some((c.chosen)(world) == name)
}

/// Whether `preset` leaves row `key` greyed: one of the rows it needs to be on
/// (`nvf_play::settings_layout::NEEDS`: Shadow Filtering and Shadow Distance need Sun
/// Shadows) is a row of the preset that the preset turns off. A row counts as on as the
/// page counts it (`Settings::disabled_status`): a switch on, a list past its first choice.
fn greyed_by(world: &World, settings: &Settings, preset: &QualityPreset, key: &str) -> bool {
    nvf_play::settings_layout::NEEDS.iter().filter(|(child, _, _)| *child == key).any(|(_, parent, _)| {
        preset.rows.iter().filter(|(k, _)| k == parent).any(|(_, v)| {
            let Some(i) = settings.index(parent) else { return false };
            match settings.choices(i) {
                Some(c) => choice_index(*v, (c.names)(world).len()) == 0,
                None => *v < 0.5,
            }
        })
    })
}

/// What the Quality row reads: the first preset whose rows (those registered) all hold its
/// values, its own rows' choices ([`OWN`]) included, and whose rows of the Look by Quality
/// table are each at or under the tier's most in the look the rows are in ([`caps`],
/// [`current_look`]), else [`CUSTOM`]. A preset none of whose rows is registered matches
/// nothing.
///
/// A row the preset itself leaves greyed is not asked ([`greyed_by`]) [design, #3357]: with
/// Sun Shadows already off, taking a preset that keeps them off cannot set Shadow Filtering
/// or Shadow Distance (a greyed row takes no edit), so whatever they held before stayed and
/// the row read Custom straight after Low was taken [observed: smoke
/// `quality-main-menu-measure`, which passed once and failed on every run after, as its
/// first run leaves Sun Shadows off in its home]. What a greyed row holds draws nothing;
/// the next preset that turns its parent on sets it ([`pick_quality`]'s second pass).
pub fn quality_reading(world: &World) -> &'static str {
    let (Some(settings), Some(p)) = (world.get_resource::<Settings>(), world.get_resource::<QualityPresets>()) else { return CUSTOM };
    let look = current_look(world);
    p.presets
        .iter()
        .find(|preset| {
            let mut held: Vec<bool> = preset.rows.iter().filter(|(k, _)| !greyed_by(world, settings, preset, k)).filter_map(|(k, v)| holds(world, settings, k, *v)).collect();
            held.extend(preset.choices.iter().filter_map(|(k, name)| holds_choice(world, settings, k, name)));
            held.extend(caps(preset.label, look).iter().filter_map(|(k, name)| within(world, settings, k, name)));
            !held.is_empty() && held.iter().all(|h| *h)
        })
        .map_or(CUSTOM, |preset| preset.label)
}

fn quality_names(world: &World) -> Vec<String> {
    let mut names: Vec<String> = world.get_resource::<QualityPresets>().map_or(Vec::new(), |p| p.presets.iter().map(|p| p.label.to_string()).collect());
    if quality_reading(world) == CUSTOM {
        names.push(CUSTOM.to_string());
    }
    names
}

fn quality_chosen(world: &World) -> String {
    quality_reading(world).to_string()
}

/// Take preset `name`: each of its rows set through `nvf_play::settings` as a change on
/// the page would (logged `settings: <key> <value>`, kept in the INI, a renderer row's
/// pipelines waited for on resume). False: not a preset offered (Custom is not taken).
pub fn pick_quality(world: &mut World, name: &str) -> bool {
    apply_preset(world, name, |_, _| false, false).is_some()
}

/// [`pick_quality`]'s work, with the rows `keep` names left as they are (a benchmark's
/// command-line switches, `--benchmark-quality` [design: #5085]): each other row of preset
/// `name` set as a change on the page would, the preset's rows that need another
/// (`NEEDS`) first and twice over, then NVForever's own rows ([`OWN`]), then each row of the
/// Look by Quality table above the tier's most in the look the rows were in lowered to it
/// ([`caps`], [`current_look`]; rows that need another first, so each still takes the
/// edit). `this_run`: the
/// run's smooth terrain is fixed after this (a benchmark's start), so the log does not say
/// the next start takes it. The rows kept, by key; `None`: not a preset offered.
pub fn apply_preset(world: &mut World, name: &str, keep: impl Fn(&World, &str) -> bool, this_run: bool) -> Option<Vec<&'static str>> {
    let p = world.get_resource::<QualityPresets>()?;
    let preset = p.presets.iter().find(|p| p.label.eq_ignore_ascii_case(name.trim())).cloned()?;
    let dir = p.dir.clone();
    let look = current_look(world);
    let mut set = 0;
    let mut kept = Vec::new();
    // A row that needs another (`nvf_play::settings_layout::NEEDS`: Shadow Filtering needs
    // Sun Shadows) before it, so it takes its value while its parent is still on; and twice
    // over, so one whose parent was off takes it once the parent is on.
    let mut rows = preset.rows.clone();
    rows.sort_by_key(|(k, _)| !nvf_play::settings_layout::NEEDS.iter().any(|(child, _, _)| child == k));
    for pass in 0..2 {
        for (key, v) in &rows {
            let Some(i) = world.resource::<Settings>().index(key) else { continue };
            if keep(world, key) {
                if pass == 0 {
                    kept.push(*key);
                }
                continue;
            }
            let s = world.resource::<Settings>().list()[i];
            if let Some(c) = world.resource::<Settings>().choices(i) {
                let names = (c.names)(world);
                if let Some(name) = names.get(choice_index(*v, names.len())) {
                    settings::pick(world, i, name);
                }
            } else if s.slider.is_some() {
                settings::set_slider(world, i, *v);
            } else if (s.get)(world) != (*v > 0.5) {
                settings::flip(world, i);
            }
            if pass == 0 {
                set += 1;
            }
        }
    }
    // NVForever's own rows ([`OWN`]): each takes its choice as a pick on the page would.
    for (key, name) in &preset.choices {
        let Some(i) = world.resource::<Settings>().index(key) else { continue };
        if keep(world, key) {
            kept.push(*key);
            continue;
        }
        set += 1;
        if settings::pick(world, i, name) && *key == nvf_play::smooth_terrain::KEY {
            if this_run {
                info!("quality presets: {}: Smooth terrain {name}, for this run", preset.label);
            } else {
                info!("quality presets: {}: Smooth terrain {name}, from the next start", preset.label);
            }
        }
    }
    // The Look by Quality table's caps ([`TABLE`]): a row above the tier's most comes down
    // to it, as a pick on the page would; none is turned up.
    let mut capped = caps(preset.label, look);
    capped.sort_by_key(|(k, _)| nvf_play::settings_layout::needs(k).is_empty());
    let mut lowered = Vec::new();
    for (key, name) in capped {
        let Some(i) = world.resource::<Settings>().index(key) else { continue };
        if keep(world, key) {
            kept.push(key);
            continue;
        }
        let settings = world.resource::<Settings>();
        if !places(world, settings, key, name).is_some_and(|(now, cap)| now > cap) {
            continue;
        }
        let done = if settings.choices(i).is_some() { settings::pick(world, i, name) } else { settings::flip(world, i).is_some() };
        if done {
            lowered.push(format!("{key} {name}"));
        }
    }
    if !lowered.is_empty() {
        info!("quality presets: {} ({look:?} look): lowered {}", preset.label, lowered.join(", "));
    }
    info!("quality presets: {} from {}: {set} row(s) set, {} lowered", preset.label, dir.display(), lowered.len());
    Some(kept)
}

/// A stored name: one the row can read is taken as it is and sets nothing (the rows are
/// kept on their own; module notes).
fn load_quality(_world: &mut World, text: &str) -> bool {
    let t = text.trim();
    PRESETS.iter().any(|(label, _)| label.eq_ignore_ascii_case(t)) || t.eq_ignore_ascii_case(STEAM_DECK) || t.eq_ignore_ascii_case(CUSTOM)
}

/// The switches `--graphics enhanced` turns on and `vanilla` leaves off, by settings key
/// (`graphics::KEYS` that are switches and differ between the two looks).
#[cfg(test)]
pub fn enhanced_keys() -> Vec<&'static str> {
    let (mut on, mut off) = (Graphics::preset(Look::Enhanced), Graphics::preset(Look::Vanilla));
    graphics::KEYS
        .into_iter()
        .filter(|k| match (on.switch(k).map(|b| *b), off.switch(k).map(|b| *b)) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        })
        .collect()
}

/// Test aid: `NVF_PLAY_TEST_STEAM_DECK=1` runs as on a Steam Deck, `0` as on any other
/// machine ([`steam_deck`]); `first` as on a Steam Deck whose INI does not exist yet, though
/// it may ([`deck_first_start`]: a smoke home keeps its INI from run to run).
pub const STEAM_DECK_ENV: &str = "NVF_PLAY_TEST_STEAM_DECK";

/// Whether this machine is a Steam Deck: the DMI system and board vendor both read `Valve`
/// [observed: a Steam Deck LCD under SteamOS, `sys_vendor` and `board_vendor` `Valve`,
/// `product_name` `Jupiter`]; the test aid [`STEAM_DECK_ENV`] wins. Elsewhere than Linux it
/// is not known (false) [design, #3909].
pub fn steam_deck() -> bool {
    if let Some(v) = std::env::var(STEAM_DECK_ENV).ok().filter(|v| !v.trim().is_empty()) {
        return matches!(v.trim(), "1" | "first");
    }
    let read = |f: &str| std::fs::read_to_string(Path::new("/sys/class/dmi/id").join(f)).map(|t| t.trim().to_string()).unwrap_or_default();
    cfg!(target_os = "linux") && read("sys_vendor") == "Valve" && read("board_vendor") == "Valve"
}

/// Whether this run is on a Steam Deck ([`steam_deck`], found once at registration), and
/// whether the test aid's `first` makes its start a first start.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct SteamDeck(pub bool, pub bool);

/// The anti-aliasing a Steam Deck's first start takes ([`deck_first_start`]) [design, #3909:
/// at 1280x800 on the Deck 4x multisampling cost 3-4 ms a frame more than SMAA].
pub const STEAM_DECK_AA: &str = "SMAA";

/// Whether a run's command line names a switch of the row `key` (its `Setting::switches`,
/// `--a, --b`): that row keeps the command line's value.
fn given_for(world: &World, settings: &Settings, key: &str) -> bool {
    let Some(i) = settings.index(key) else { return false };
    let Some(given) = world.get_resource::<settings::GivenSwitches>() else { return false };
    settings.list()[i].switches.split(',').map(str::trim).filter(|s| !s.is_empty()).any(|s| given.given.iter().any(|g| g == s))
}

/// Whether the run's command line names a switch of row `key` ([`given_for`]): a benchmark's
/// quality preset leaves that row at the command line's state (#1382's rule) [design: #5085].
pub fn given(world: &World, key: &str) -> bool {
    world.get_resource::<Settings>().is_some_and(|settings| given_for(world, settings, key))
}

/// Whether this start is the first with the INI at `path`: there is none yet, or it is
/// marked as not started with (`fnv_install::FIRST_START_KEY`: the first start, `fnvtool
/// setup` and the launcher mark the INI they make). An INI without the mark was made
/// before it, by a player who has started the game [design, #3909: a player who never
/// changed a setting keeps an INI with no settings in it, and an update must not change
/// their rows]. The second: the INI is there and marked.
fn first_start(path: &Path) -> (bool, bool) {
    match std::fs::read_to_string(path) {
        Ok(t) => (fnv_install::first_start_pending(&t), fnv_install::first_start_pending(&t)),
        Err(e) => (e.kind() == std::io::ErrorKind::NotFound, false),
    }
}

/// The INI at `path` marked as started with (`fnv_install::FIRST_START_KEY`), on every
/// machine, so only the first start counts.
fn mark_started(path: &Path) {
    let done = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| fnv_install::guard_write(path, None).map(|_| t).map_err(|e| e.to_string()))
        .and_then(|t| fnv_install::write_whole(path, fnv_install::after_first_start(&t).as_bytes()).map_err(|e| e.to_string()));
    if let Err(e) = done {
        warn!("first start: {} not marked as started with: {e}", path.display());
    }
}

/// A Steam Deck's first start ([`first_start`], [`steam_deck`]): the Steam Deck preset and
/// [`STEAM_DECK_AA`], each taken as a pick on the page would (so written to the INI, and
/// the next start reads them as the player's). After the INI is applied and before the
/// run's smooth terrain is fixed, so it takes effect in this run [design, #3909]. A row
/// whose switch the command line gives keeps the command line's value, and a command line
/// that names any row the preset sets leaves the preset untaken. So does an INI that already
/// holds such a row or the Quality row, and one holding Anti-aliasing keeps it (the
/// launcher marks the INI it makes, and a player may set rows there before the first start);
/// a row the Look by Quality table caps that either sets keeps its value. On every machine the INI's
/// first-start mark is cleared afterwards.
pub fn deck_first_start(world: &mut World) {
    let Some(path) = world.get_resource::<settings::SettingsFile>().and_then(|f| f.0.clone()) else { return };
    let deck = world.get_resource::<SteamDeck>().copied().unwrap_or_default();
    let (first, marked) = first_start(&path);
    if deck.0 && (first || deck.1) {
        take_deck_settings(world, &path, first, marked);
    }
    if marked {
        mark_started(&path);
    }
}

/// [`deck_first_start`]'s picks, once it is a Deck's first start.
fn take_deck_settings(world: &mut World, path: &Path, first: bool, marked: bool) {
    let Some(settings) = world.get_resource::<Settings>() else { return };
    let preset = world.get_resource::<QualityPresets>().and_then(|p| p.presets.iter().find(|p| p.label == STEAM_DECK).cloned());
    let ini = std::fs::read_to_string(path).unwrap_or_default();
    let held = |k: &str| fnv_install::ini_get(&ini, "Settings", k).is_some();
    let named: Vec<&str> = preset.iter().flat_map(|p| p.rows.iter().map(|(k, _)| *k).chain(p.choices.iter().map(|(k, _)| *k))).filter(|k| given_for(world, settings, k)).collect();
    let kept: Vec<&str> = preset.iter().flat_map(|p| p.rows.iter().map(|(k, _)| *k).chain(p.choices.iter().map(|(k, _)| *k))).chain([QUALITY_KEY]).filter(|k| held(k)).collect();
    let aa_given = given_for(world, settings, "anti-aliasing") || held("anti-aliasing");
    let aa_row = settings.index("anti-aliasing");
    let mut took = Vec::new();
    // A row the table caps ([`caps`]) that the command line or the INI already sets keeps
    // its value; the others the preset lowers as a pick would.
    let keep = |w: &World, k: &str| fnv_install::ini_get(&ini, "Settings", k).is_some() || given(w, k);
    if preset.is_some() && named.is_empty() && kept.is_empty() && apply_preset(world, STEAM_DECK, keep, false).is_some() {
        took.push(format!("the {STEAM_DECK} quality preset"));
    } else if !named.is_empty() {
        info!("steam deck: first start; the {STEAM_DECK} preset not taken: the command line sets {}", named.join(", "));
    } else if !kept.is_empty() {
        info!("steam deck: first start; the {STEAM_DECK} preset not taken: {} already sets {}", path.display(), kept.join(", "));
    }
    if let (Some(i), false) = (aa_row, aa_given) {
        // Taken, or held already (a pick of the chosen name takes nothing).
        let held = |w: &World| w.resource::<Settings>().choices(i).is_some_and(|c| (c.chosen)(w) == STEAM_DECK_AA);
        if settings::pick(world, i, STEAM_DECK_AA) || held(world) {
            took.push(format!("anti-aliasing {STEAM_DECK_AA}"));
        }
    }
    let why = match (first, marked) {
        (false, _) => format!("the test aid's, {} kept", path.display()),
        (true, true) => format!("{} not started with yet", path.display()),
        (true, false) => format!("no {} yet", path.display()),
    };
    info!("steam deck: first start ({why}): {}", if took.is_empty() { "nothing taken".to_string() } else { took.join(" and ") });
}

/// The test aid's folder ([`PRESETS_ENV`]), when it is set.
pub fn aid_folder() -> Option<PathBuf> {
    std::env::var_os(PRESETS_ENV).filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// The folder a benchmark's driver reads the presets from (`--benchmark-quality`): the test
/// aid's, else the game folder `root` (the install's root) [design: #5085].
pub fn preset_folder(root: &Path) -> PathBuf {
    aid_folder().unwrap_or_else(|| root.to_path_buf())
}

/// The folder the presets are read from: the test aid's, else the game folder (the
/// install's root, `--data`'s parent).
fn presets_dir(args: &Args) -> PathBuf {
    if let Some(d) = aid_folder() {
        info!("test aid {PRESETS_ENV}: the quality presets from {}", d.display());
        return d;
    }
    let data = args.data();
    fnv_install::GameInstall::open(data).map(|g| g.root).unwrap_or_else(|_| data.parent().unwrap_or(data).to_path_buf())
}

/// What the Quality row reads, last logged.
#[derive(Resource, Default)]
struct LastReading(Option<&'static str>);

/// Log what the rows read when it changes (at the start, then while the pause menu is
/// open): `quality presets: the Quality row reads Custom`.
fn log_reading(world: &mut World) {
    let quality = world.contains_resource::<QualityPresets>().then(|| quality_reading(world));
    let mut last = world.get_resource_or_insert_with(LastReading::default);
    if let Some(q) = quality.filter(|q| last.0 != Some(*q)) {
        last.0 = Some(q);
        info!("quality presets: the Quality row reads {q}");
    }
}

fn paused(p: Option<Res<nvf_play::pause::Paused>>) -> bool {
    p.is_some_and(|p| p.0)
}

/// Register, when the install has its preset files, the Quality row (`group`: the Graphics
/// rows' group), after the rows it sets so the start can tell what it reads. The Enhanced
/// effects row that set the effect rows at once is gone: the owner, 2026-11-15, "no need to
/// have it twice" (the menu overhaul); each effect keeps its own row.
pub fn register(app: &mut App, group: &'static str) {
    app.add_systems(PostStartup, log_reading.after(settings::apply_stored).after(deck_first_start));
    let first_aid = std::env::var(STEAM_DECK_ENV).is_ok_and(|v| v.trim() == "first");
    if let Ok(v) = std::env::var(STEAM_DECK_ENV) {
        info!("test aid {STEAM_DECK_ENV}: {}", v.trim());
    }
    app.insert_resource(SteamDeck(steam_deck(), first_aid));
    app.add_systems(PostStartup, deck_first_start.after(settings::apply_stored).before(nvf_play::settings::fix_smooth_terrain));
    app.add_systems(Update, log_reading.run_if(paused));
    let dir = presets_dir(app.world().resource::<Args>());
    let (files, missing) = read_files(&dir);
    if files.is_empty() {
        let names: Vec<&str> = PRESETS.iter().map(|(_, f)| *f).collect();
        info!("quality presets: none of {} in {}: the Quality row is not shown", names.join(", "), dir.display());
        return;
    }
    for (label, why) in &missing {
        info!("quality presets: {label} is not offered: {why} in {}", dir.display());
    }
    let (presets, problems) = build(&files);
    for p in &problems {
        warn!("quality presets: {p}");
    }
    let offered: Vec<&str> = presets.iter().map(|p| p.label).collect();
    info!("quality presets: {} from {}; {} key(s) set rows, {} not used", offered.join(", "), dir.display(), MAPPED.len(), UNUSED.len());
    info!("quality presets: the Look by Quality table gives {} Graphics row(s) a value or a most per tier; {} left out", TABLE.len(), LEFT_OUT.len());
    app.insert_resource(QualityPresets { dir, presets });
    add_choice_list(
        app,
        Setting {
            key: QUALITY_KEY,
            group,
            label: "Quality preset",
            note: QUALITY_NOTE,
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        ChoiceList { names: quality_names, chosen: quality_chosen, pick: pick_quality, save: quality_chosen, load: load_quality, ask_keep: false },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::settings::{add_setting, Slider};

    // Made-up preset files for the tests: not any install's values.
    const LOW: &str = "[Display]\nbDrawShadows=0\niShadowFilter=0\nfShadowLODStartFade=250\niMaxAnisotropy=3\n[LOD]\nfLODFadeOutMultActors=1\nfLODFadeOutMultObjects=2\n[Grass]\nfGrassStartFadeDistance=0\n[Water]\nbUseWaterReflections=0\n[BlurShaderHDR]\nbDoHighDynamicRange=0\n";
    const HIGH: &str = "[Display]\nbDrawShadows=1\niShadowFilter=3\nfShadowLODStartFade=1000\n[LOD]\nfLODFadeOutMultActors=4\nfLODFadeOutMultObjects=8\nfLODFadeOutMultItems=6\n[Grass]\nfGrassStartFadeDistance=2000\n[Water]\nbUseWaterReflections=1\n[BlurShaderHDR]\nbDoHighDynamicRange=1\n";

    #[test]
    fn the_mapped_and_unused_keys_are_41_each_once_and_no_effect_is_a_quality_row() {
        let mut all: Vec<(String, String)> = MAPPED.iter().map(|m| (m.section.to_ascii_lowercase(), m.key.to_ascii_lowercase())).collect();
        all.extend(UNUSED.iter().map(|(s, k)| (s.to_ascii_lowercase(), k.to_ascii_lowercase())));
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!((n, all.len()), (41, 41));
        let effects = enhanced_keys();
        assert_eq!(effects, ["ambient-occlusion", "fine-shadows", "bloom", "sharpen", "anisotropic", "light-shafts", "water-reflections", "water-effects", "screen-space-shadows"]);
        for m in MAPPED {
            assert!(!effects.contains(&m.row), "{} is an enhanced effect", m.row);
            let (mut a, mut b) = (Graphics::preset(Look::Enhanced), Graphics::preset(Look::Vanilla));
            assert_eq!(a.switch(m.row).map(|x| *x), b.switch(m.row).map(|x| *x), "{} is the same in both looks", m.row);
        }
    }

    #[test]
    fn each_key_maps_to_its_row_and_a_slider_by_the_fullest_preset() {
        let (presets, problems) = build(&[("Low", LOW.into()), ("High", HIGH.into())]);
        let low = &presets[0];
        let get = |p: &QualityPreset, k: &str| p.rows.iter().find(|(r, _)| *r == k).map(|(_, v)| *v);
        assert_eq!(get(low, "sun-shadows"), Some(0.0));
        assert_eq!(get(low, "shadow-filter"), Some(0.0), "0: Fast");
        assert_eq!(get(&presets[1], "shadow-filter"), Some(0.5), "any other number: Smooth");
        assert_eq!(get(low, "shadow-distance"), Some(0.25), "250 of the fullest preset's 1000");
        assert_eq!(get(low, "actor-distance"), Some(0.25));
        assert_eq!(get(low, "object-distance"), Some(0.25));
        assert_eq!(get(low, "item-distance"), None, "a key the file lacks leaves its row alone");
        assert_eq!(get(low, "grass-distance"), Some(0.0), "the row brings it onto its range");
        assert_eq!(get(low, "water-mirror"), Some(0.0));
        assert_eq!(get(low, "glow"), Some(0.0));
        assert!(presets[1].rows.iter().filter(|(r, _)| r.ends_with("-distance")).all(|(_, v)| *v == 1.0), "the fullest is 100%");
        assert!(problems.is_empty(), "iMaxAnisotropy is known, not used: {problems:?}");
        // A key no list knows, and a value that is not a number, are said and left out.
        let odd = format!("{LOW}[Madeup]\nfNothing=1\n").replace("bDrawShadows=0", "bDrawShadows=maybe");
        let (presets, problems) = build(&[("Low", odd)]);
        assert_eq!(get(&presets[0], "sun-shadows"), None);
        assert!(problems.iter().any(|p| p.contains("bDrawShadows=maybe is not a number")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("[Madeup] fNothing is not a key")), "{problems:?}");
        // Alone, the low file is its own fullest; a scaled key at 0 everywhere sets nothing.
        let (presets, problems) = build(&[("Low", LOW.into())]);
        assert_eq!(get(&presets[0], "shadow-distance"), Some(1.0));
        assert_eq!(get(&presets[0], "grass-distance"), None);
        assert!(problems.iter().any(|p| p.contains("fGrassStartFadeDistance is above 0 in no preset file")), "{problems:?}");
    }

    #[test]
    fn a_missing_file_leaves_its_preset_out_and_none_leaves_the_row_out() {
        let dir = std::env::temp_dir().join(format!("nvf-quality-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (found, missing) = read_files(&dir);
        assert!(found.is_empty());
        assert_eq!(missing.iter().map(|(l, _)| *l).collect::<Vec<_>>(), ["Low", "Medium", "High", "Very High"]);
        // Matched without case, as a copy on a case-sensitive file system may name it.
        std::fs::write(dir.join("LOW.INI"), LOW).unwrap();
        std::fs::write(dir.join("VeryHigh.ini"), HIGH).unwrap();
        let (found, missing) = read_files(&dir);
        assert_eq!(found.iter().map(|(l, _)| *l).collect::<Vec<_>>(), ["Low", "Very High"]);
        assert_eq!(missing, [("Medium", "medium.ini not found".to_string()), ("High", "high.ini not found".to_string())]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1966 review: a byte order mark before the first heading must not hide `[Display]`.
    #[test]
    fn a_byte_order_mark_does_not_hide_the_first_section() {
        let dir = std::env::temp_dir().join(format!("nvf-quality-bom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(LOW.as_bytes());
        std::fs::write(dir.join("low.ini"), bom).unwrap();
        let (found, _) = read_files(&dir);
        assert!(found[0].1.starts_with("[Display]"), "the mark is dropped");
        let (presets, problems) = build(&found);
        let rows: Vec<&str> = presets[0].rows.iter().map(|(r, _)| *r).collect();
        for r in ["shadow-distance", "sun-shadows", "shadow-filter"] {
            assert!(rows.contains(&r), "[Display]'s {r} is read: {rows:?}");
        }
        // Read as the same file without the mark: the same rows and the same remarks (the
        // low file alone has grass at 0, so its grass is said to be set by none either way).
        let (plain, plain_problems) = build(&[("Low", LOW.into())]);
        assert_eq!(presets[0].rows, plain[0].rows);
        assert_eq!(problems, plain_problems);
        assert!(!problems.iter().any(|p| p.contains("[Display]") || p.contains("sets no row")), "{problems:?}");
        let _ = std::fs::remove_dir_all(&dir);
        // UTF-16 with its mark, either end first, reads the same; code-page letters in a
        // comment cost nothing.
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain(LOW.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(LOW.encode_utf16().flat_map(u16::to_be_bytes)).collect();
        assert_eq!((decode(&le), decode(&be)), (LOW.to_string(), LOW.to_string()));
        let mut cp = b"; caf\xE9\n".to_vec();
        cp.extend_from_slice(LOW.as_bytes());
        assert_eq!(build(&[("Low", decode(&cp))]).0[0].rows, build(&[("Low", LOW.into())]).0[0].rows);
        // UTF-16 without a mark reads as no keys, and the log says the preset sets nothing.
        let bare: Vec<u8> = LOW.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let (presets, problems) = build(&[("Low", decode(&bare))]);
        assert!(presets[0].rows.is_empty());
        assert!(problems.iter().any(|p| p.contains("it sets no row")), "{problems:?}");
    }

    #[derive(Resource, Default)]
    struct Rows {
        shadows: bool,
        glow: bool,
        mirror: bool,
        filter: f32,
        parts: [f32; 5],
    }

    fn switch(key: &'static str, get: fn(&World) -> bool, set: fn(&mut World, bool)) -> Setting {
        Setting { key, group: "Graphics", label: key, note: "", switches: "", get, set, slider: None }
    }

    fn part(key: &'static str, n: usize) -> Setting {
        let gets: [fn(&World) -> f32; 5] = [|w| w.resource::<Rows>().parts[0], |w| w.resource::<Rows>().parts[1], |w| w.resource::<Rows>().parts[2], |w| w.resource::<Rows>().parts[3], |w| w.resource::<Rows>().parts[4]];
        let get = gets[n];
        let sets: [fn(&mut World, f32); 5] = [
            |w: &mut World, v| w.resource_mut::<Rows>().parts[0] = v,
            |w: &mut World, v| w.resource_mut::<Rows>().parts[1] = v,
            |w: &mut World, v| w.resource_mut::<Rows>().parts[2] = v,
            |w: &mut World, v| w.resource_mut::<Rows>().parts[3] = v,
            |w: &mut World, v| w.resource_mut::<Rows>().parts[4] = v,
        ];
        let set = sets[n];
        Setting::slider(key, "Graphics", key, "", Slider { get, set, min: 0.1, step: 0.05, shown: None })
    }

    /// The test's Smooth terrain row: a list of the row's own names.
    #[derive(Resource)]
    struct Smooth(&'static str);

    const SMOOTH_NAMES: [&str; 4] = ["Off", "2 x 2", "4 x 4", "4 x 4 near"];

    fn pick_smooth(w: &mut World, name: &str) -> bool {
        let Some(n) = SMOOTH_NAMES.iter().find(|n| **n == name) else { return false };
        w.resource_mut::<Smooth>().0 = n;
        true
    }

    /// The mapped rows at today's defaults (all on, Smooth, every distance 100%, Smooth
    /// terrain 4 x 4) with the Quality row over made-up presets.
    fn app(files: &[(&'static str, &str)]) -> App {
        let mut app = App::new();
        app.insert_resource(Smooth("4 x 4"));
        add_choice_list(
            &mut app,
            Setting { key: nvf_play::smooth_terrain::KEY, group: "Graphics", label: "s", note: "", switches: "", get: |_| false, set: |_, _| {}, slider: None },
            ChoiceList {
                names: |_| SMOOTH_NAMES.iter().map(|n| n.to_string()).collect(),
                chosen: |w| w.resource::<Smooth>().0.to_string(),
                pick: pick_smooth,
                save: |w| w.resource::<Smooth>().0.to_string(),
                load: pick_smooth,
                ask_keep: false,
            },
        );
        app.insert_resource(Rows { shadows: true, glow: true, mirror: true, filter: 0.5, parts: [1.0; 5] });
        add_setting(&mut app, switch("sun-shadows", |w| w.resource::<Rows>().shadows, |w, on| w.resource_mut::<Rows>().shadows = on));
        add_setting(&mut app, switch("glow", |w| w.resource::<Rows>().glow, |w, on| w.resource_mut::<Rows>().glow = on));
        add_setting(&mut app, switch("water-mirror", |w| w.resource::<Rows>().mirror, |w, on| w.resource_mut::<Rows>().mirror = on));
        add_setting(
            &mut app,
            Setting::slider("shadow-filter", "Graphics", "shadow-filter", "", Slider::choice(3, |w| w.resource::<Rows>().filter, |w, v| w.resource_mut::<Rows>().filter = v, |v| format!("{v}"))),
        );
        for (n, key) in ["object-distance", "actor-distance", "item-distance", "shadow-distance", "grass-distance"].into_iter().enumerate() {
            add_setting(&mut app, part(key, n));
        }
        let files: Vec<(&'static str, String)> = files.iter().map(|(l, t)| (*l, t.to_string())).collect();
        let (presets, _) = build(&files);
        app.insert_resource(QualityPresets { dir: PathBuf::from("made-up"), presets });
        add_choice_list(
            &mut app,
            Setting { key: QUALITY_KEY, group: "Graphics", label: "q", note: "", switches: "", get: |_| false, set: |_, _| {}, slider: None },
            ChoiceList { names: quality_names, chosen: quality_chosen, pick: pick_quality, save: quality_chosen, load: load_quality, ask_keep: false },
        );
        app
    }

    #[test]
    fn a_preset_sets_its_rows_and_any_change_to_one_reads_custom() {
        let mut app = app(&[("Low", LOW), ("Very High", HIGH)]);
        let w = app.world_mut();
        assert_eq!(quality_reading(w), "Very High", "today's defaults match the fullest made-up preset");
        assert_eq!(quality_names(w), ["Low", "Very High"], "Custom is offered only while it is read");
        let row = w.resource::<Settings>().index(QUALITY_KEY).unwrap();
        assert!(settings::pick(w, row, "Low"));
        let r = w.resource::<Rows>();
        assert_eq!((r.shadows, r.glow, r.mirror, r.filter), (false, false, false, 0.0));
        assert_eq!(r.parts, [0.25, 0.25, 1.0, 0.25, 0.1], "item-distance is not in the low file; grass is on the slider's least");
        assert_eq!(quality_reading(w), "Low");
        // A covered row changed: Custom, offered as the one chosen; back again: Low.
        let obj = w.resource::<Settings>().index("object-distance").unwrap();
        settings::set_slider(w, obj, 0.5);
        assert_eq!(quality_reading(w), CUSTOM);
        assert_eq!(quality_names(w), ["Low", "Very High", "Custom"]);
        assert!(!settings::pick(w, row, CUSTOM), "Custom is read, not taken");
        settings::set_slider(w, obj, 0.25);
        assert_eq!(quality_reading(w), "Low");
        // #3357: Low leaves Sun Shadows off, which greys Shadow Filtering and Shadow
        // Distance; what those hold then (left from before, as a greyed row takes no edit)
        // does not make the row read Custom, and Low can be taken again over it.
        w.resource_mut::<Rows>().filter = 0.5;
        w.resource_mut::<Rows>().parts[3] = 0.75;
        assert_eq!(quality_reading(w), "Low", "greyed rows are not asked");
        assert!(!settings::pick(w, row, "Low"), "it is the choice already");
        // With Sun Shadows on they are asked again.
        w.resource_mut::<Rows>().shadows = true;
        assert_eq!(quality_reading(w), CUSTOM);
        // A preset that turns Sun Shadows on sets them (the second pass), from that state too.
        w.resource_mut::<Rows>().shadows = false;
        assert!(settings::pick(w, row, "Very High"));
        let r = w.resource::<Rows>();
        assert_eq!((r.shadows, r.filter, r.parts[3]), (true, 0.5, 1.0));
        assert_eq!(quality_reading(w), "Very High");
        assert!(settings::pick(w, row, "Low"));
        assert_eq!(quality_reading(w), "Low");
        // A row no preset covers changes nothing.
        let sun = w.resource::<Settings>().index("sun-shadows").unwrap();
        settings::flip(w, sun);
        assert_eq!(quality_reading(w), CUSTOM, "sun-shadows is covered");
        settings::flip(w, sun);
        assert!(settings::pick(w, row, "very high"), "a name in any case");
        assert_eq!(w.resource::<Rows>().parts, [1.0; 5]);
        assert_eq!(quality_reading(w), "Very High");
        assert!(!settings::pick(w, row, "Medium"), "a preset without its file is not offered");
    }

    /// #5085: a benchmark's preset leaves the rows its `keep` names (the command line's
    /// switches) as they are and sets the rest; with nothing kept it is `pick_quality`.
    #[test]
    fn a_preset_applied_with_kept_rows_leaves_them_and_sets_the_rest() {
        let mut kept_app = app(&[("Low", LOW), ("Very High", HIGH)]);
        let w = kept_app.world_mut();
        let kept = apply_preset(w, "Low", |_, key| key == "sun-shadows" || key == nvf_play::smooth_terrain::KEY, true);
        assert_eq!(kept, Some(vec!["sun-shadows", nvf_play::smooth_terrain::KEY]));
        let r = w.resource::<Rows>();
        assert!(r.shadows, "kept at the command line's state");
        assert_eq!((r.glow, r.mirror, r.filter), (false, false, 0.0), "the others take Low's values");
        assert_eq!(r.parts, [0.25, 0.25, 1.0, 0.25, 0.1]);
        assert_eq!(w.resource::<Smooth>().0, "4 x 4", "kept too");
        assert_eq!(apply_preset(w, "Medium", |_, _| false, true), None, "not a preset offered");
        // Nothing kept: what the Quality row's pick does.
        let mut picked = app(&[("Low", LOW), ("Very High", HIGH)]);
        let p = picked.world_mut();
        assert!(pick_quality(p, "Low"));
        let mut applied = app(&[("Low", LOW), ("Very High", HIGH)]);
        let a = applied.world_mut();
        assert_eq!(apply_preset(a, "Low", |_, _| false, true), Some(Vec::new()));
        let (rp, ra) = (p.resource::<Rows>(), a.resource::<Rows>());
        assert_eq!((rp.shadows, rp.glow, rp.mirror, rp.filter, rp.parts), (ra.shadows, ra.glow, ra.mirror, ra.filter, ra.parts));
        assert_eq!(p.resource::<Smooth>().0, a.resource::<Smooth>().0);
    }

    /// #3909: Steam Deck is High with sun shadows and smooth terrain off, offered only with
    /// High, and taken and read back like the file presets.
    #[test]
    fn the_steam_deck_preset_is_high_without_sun_shadows_or_smooth_terrain() {
        let mut deck_app = app(&[("Low", LOW), ("High", HIGH)]);
        let w = deck_app.world_mut();
        let presets = w.resource::<QualityPresets>().presets.clone();
        assert_eq!(presets.iter().map(|p| p.label).collect::<Vec<_>>(), ["Low", "High", STEAM_DECK], "after the files' presets");
        let (high, deck) = (&presets[1], &presets[2]);
        assert_eq!(deck.rows.len(), high.rows.len());
        for ((k, d), (hk, h)) in deck.rows.iter().zip(&high.rows) {
            assert_eq!(k, hk);
            assert_eq!(*d, if *k == "sun-shadows" { 0.0 } else { *h }, "{k}");
        }
        assert_eq!(deck.choices, vec![(nvf_play::smooth_terrain::KEY, "Off")]);
        let row = w.resource::<Settings>().index(QUALITY_KEY).unwrap();
        assert!(settings::pick(w, row, STEAM_DECK));
        assert!(!w.resource::<Rows>().shadows);
        assert_eq!(w.resource::<Smooth>().0, "Off");
        assert_eq!(quality_reading(w), STEAM_DECK);
        assert!(settings::pick(w, row, "High"));
        assert_eq!(quality_reading(w), "High");
        assert!(load_quality(w, "steam deck"), "the stored name is read");
        // Without High's file there is nothing to make it from.
        let mut low_only = app(&[("Low", LOW)]);
        assert!(!low_only.world_mut().resource::<QualityPresets>().presets.iter().any(|p| p.label == STEAM_DECK));
    }

    /// #3909: a Steam Deck's first start (no INI yet, or one marked as not started with)
    /// takes the preset and writes it; an INI from before the mark (a player who never
    /// changed a setting), a start with settings kept, or another machine takes nothing.
    /// Every machine clears the mark.
    #[test]
    fn a_steam_decks_first_start_takes_the_preset_once() {
        let dir = std::env::temp_dir().join(format!("nvf-quality-deck-{}", std::process::id()));
        let path = dir.join("NVForever.ini");
        let marked = "[Game]\nPath=/games/FNV\nFirstStart=1\n";
        // (Deck, the INI's text before the start, taken)
        for (deck, ini, taken) in [
            (true, None, true),
            (false, None, false),
            (true, Some("[Settings]\nquality=High\n"), false),
            (true, Some("[Game]\nPath=/games/FNV\n"), false),
            (true, Some(marked), true),
            (false, Some(marked), false),
        ] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            if let Some(text) = ini {
                std::fs::write(&path, text).unwrap();
            }
            let mut app = app(&[("Low", LOW), ("High", HIGH)]);
            app.insert_resource(settings::SettingsFile(Some(path.clone()))).init_resource::<settings::StoreAttempts>().insert_resource(SteamDeck(deck, false));
            let w = app.world_mut();
            assert_eq!(quality_reading(w), "High", "the rows start as High's");
            deck_first_start(w);
            assert_eq!(quality_reading(w) == STEAM_DECK, taken, "deck {deck}, INI {ini:?}");
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            assert_eq!(text.contains("quality=Steam Deck"), taken, "{text}");
            assert!(!fnv_install::first_start_pending(&text), "the mark is cleared: {text}");
            if ini == Some(marked) {
                assert!(text.contains("Path=/games/FNV"), "the rest of the INI is kept: {text}");
                // The next start is not a first start.
                deck_first_start(app.world_mut());
                assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "deck {deck}: nothing more");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[derive(Resource)]
    struct Aa(&'static str);

    const AA_NAMES: [&str; 3] = ["Off", "SMAA", "MSAA 4x"];

    fn pick_aa(w: &mut World, name: &str) -> bool {
        let Some(n) = AA_NAMES.iter().find(|n| **n == name) else { return false };
        let changed = w.resource::<Aa>().0 != *n;
        w.resource_mut::<Aa>().0 = n;
        changed
    }

    /// #3909 review: rows a player set in the launcher before the first start (the launcher
    /// marks the INI it makes) are kept. Any row the preset sets, or the Quality row, leaves
    /// the preset untaken; Anti-aliasing keeps its own value.
    #[test]
    fn a_steam_decks_first_start_keeps_the_launchers_rows() {
        let dir = std::env::temp_dir().join(format!("nvf-quality-deck-launcher-{}", std::process::id()));
        let path = dir.join("NVForever.ini");
        let head = "[Game]\nPath=/games/FNV\nFirstStart=1\n";
        // (the launcher's [Settings] lines, preset taken, anti-aliasing after the start)
        for (rows, taken, aa) in [
            ("", true, "SMAA"),
            ("quality=High\n", false, "SMAA"),
            ("sun-shadows=1\n", false, "SMAA"),
            ("anti-aliasing=MSAA 4x\n", true, "MSAA 4x"),
            ("quality=High\nanti-aliasing=Off\n", false, "Off"),
        ] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let ini = if rows.is_empty() { head.to_string() } else { format!("{head}[Settings]\n{rows}") };
            std::fs::write(&path, &ini).unwrap();
            let mut app = app(&[("Low", LOW), ("High", HIGH)]);
            let start_aa = fnv_install::ini_get(&ini, "Settings", "anti-aliasing").map(|v| AA_NAMES.into_iter().find(|n| *n == v).unwrap()).unwrap_or("Off");
            app.insert_resource(Aa(start_aa));
            add_choice_list(
                &mut app,
                Setting { key: "anti-aliasing", group: "Display", label: "a", note: "", switches: "", get: |_| false, set: |_, _| {}, slider: None },
                ChoiceList {
                    names: |_| AA_NAMES.iter().map(|n| n.to_string()).collect(),
                    chosen: |w| w.resource::<Aa>().0.to_string(),
                    pick: pick_aa,
                    save: |w| w.resource::<Aa>().0.to_string(),
                    load: pick_aa,
                    ask_keep: false,
                },
            );
            app.insert_resource(settings::SettingsFile(Some(path.clone()))).init_resource::<settings::StoreAttempts>().insert_resource(SteamDeck(true, false));
            let w = app.world_mut();
            deck_first_start(w);
            assert_eq!(quality_reading(w) == STEAM_DECK, taken, "INI rows {rows:?}");
            assert_eq!(w.resource::<Aa>().0, aa, "INI rows {rows:?}");
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(!fnv_install::first_start_pending(&text), "the mark is cleared: {text}");
            for line in rows.lines() {
                assert!(text.contains(line), "the launcher's {line} is kept: {text}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2248: a preset sets its nine rows and writes `NVForever.ini` once, not once per row
    /// (each write cost ~27 ms on the main thread in the measured run).
    #[test]
    fn a_preset_writes_the_ini_once() {
        let dir = std::env::temp_dir().join(format!("nvf-quality-writes-{}", std::process::id()));
        let path = dir.join("NVForever.ini");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = app(&[("Low", LOW), ("Very High", HIGH)]);
        app.insert_resource(settings::SettingsFile(Some(path.clone()))).init_resource::<settings::StoreAttempts>();
        let w = app.world_mut();
        let writes = |w: &World| w.resource::<settings::StoreAttempts>().0.load(std::sync::atomic::Ordering::Relaxed);
        let row = w.resource::<Settings>().index(QUALITY_KEY).unwrap();
        assert!(settings::pick(w, row, "Low"));
        assert_eq!(writes(w), 1, "one write for the preset and every row it set");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("quality=Low") && text.contains("sun-shadows=0") && text.contains("object-distance=0.25"), "{text}");
        let obj = w.resource::<Settings>().index("object-distance").unwrap();
        settings::set_slider(w, obj, 0.5);
        assert_eq!(writes(w), 2, "a row alone: one write");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2864: the presets set Smooth terrain, a row of NVForever's own that no preset file
    /// names: Off at Low and Medium, 4 x 4 at High and Very High; changed by hand, Custom.
    #[test]
    fn the_presets_set_smooth_terrain() {
        // The table: every preset names the row once, with a choice the row offers.
        for (preset, _) in PRESETS {
            let own = own_choices(preset);
            assert_eq!(own.len(), 1, "{preset}");
            assert_eq!(own[0].0, nvf_play::smooth_terrain::KEY);
            assert!(SMOOTH_NAMES.contains(&own[0].1), "{preset}: {}", own[0].1);
        }
        let choice = |p: &str| own_choices(p)[0].1;
        assert_eq!((choice("Low"), choice("Medium"), choice("High"), choice("Very High")), ("Off", "Off", "4 x 4", "4 x 4"));
        for n in SMOOTH_NAMES {
            assert!(nvf_play::smooth_terrain::Smoothing::parse(&n.replace(' ', "").replace("4x4near", "4x4-near").to_ascii_lowercase()).is_some(), "{n} is one of the row's levels");
        }
        // On the page.
        let mut app = app(&[("Low", LOW), ("Very High", HIGH)]);
        let w = app.world_mut();
        let row = w.resource::<Settings>().index(QUALITY_KEY).unwrap();
        assert_eq!(quality_reading(w), "Very High");
        assert!(settings::pick(w, row, "Low"));
        assert_eq!(w.resource::<Smooth>().0, "Off");
        assert_eq!(quality_reading(w), "Low");
        // The row changed by hand: Custom; back: Low; the fullest preset brings 4 x 4 back.
        let smooth = w.resource::<Settings>().index(nvf_play::smooth_terrain::KEY).unwrap();
        assert!(settings::pick(w, smooth, "2 x 2"));
        assert_eq!(quality_reading(w), CUSTOM);
        assert!(settings::pick(w, smooth, "Off"));
        assert_eq!(quality_reading(w), "Low");
        assert!(settings::pick(w, row, "Very High"));
        assert_eq!(w.resource::<Smooth>().0, "4 x 4");
        assert_eq!(quality_reading(w), "Very High");
    }

    #[test]
    fn the_stored_name_is_kept_and_sets_nothing_custom_included() {
        let mut app = app(&[("Low", LOW), ("Very High", HIGH)]);
        let w = app.world_mut();
        for t in ["Low", "Custom", "very high", "Medium"] {
            assert!(load_quality(w, t), "{t}");
        }
        assert!(!load_quality(w, "Ultra"));
        assert_eq!(w.resource::<Rows>().parts, [1.0; 5], "a stored name sets no row: they are kept on their own");
        assert_eq!(quality_chosen(w), "Very High");
    }

    /// The Graphics tab's rows (the page's table), the Quality row left out: what the Look by
    /// Quality table answers for.
    fn graphics_rows() -> Vec<&'static str> {
        nvf_play::settings_layout::SECTIONS.iter().filter(|s| s.placement.tab == "Graphics").flat_map(|s| s.keys.iter().copied()).filter(|k| *k != QUALITY_KEY).collect()
    }

    #[test]
    fn every_graphics_row_is_in_the_table_or_left_out_with_its_reason() {
        let rows = graphics_rows();
        for key in &rows {
            let tabled = TABLE.iter().filter(|(k, _)| k == key).count();
            let left = LEFT_OUT.iter().filter(|(k, _)| k == key).count();
            assert_eq!(
                tabled + left,
                1,
                "{key}: a Graphics row has to be in quality::TABLE (what each tier does with it) or in quality::LEFT_OUT with its reason, once"
            );
        }
        for (key, _) in &TABLE {
            assert!(rows.contains(key), "{key} is in the table but not a Graphics row");
        }
        for (key, why) in &LEFT_OUT {
            assert!(rows.contains(key), "{key} is left out but not a Graphics row");
            assert!(!why.trim().is_empty(), "{key} is left out without a reason");
        }
    }

    #[test]
    fn the_table_sets_the_files_rows_and_keeps_effects_off_in_vanilla() {
        // The files' rows are the mapped keys' rows and NVForever's own rows, nothing else.
        let mut files: Vec<&str> = TABLE.iter().filter(|(_, e)| *e == Entry::Files).map(|(k, _)| *k).collect();
        let mut want: Vec<&str> = MAPPED.iter().map(|m| m.row).chain(OWN.iter().map(|(_, k, _)| *k)).collect();
        files.sort_unstable();
        want.sort_unstable();
        want.dedup();
        assert_eq!(files, want);
        // Every enhanced effect on the Graphics tab is an effect of the table.
        let rows = graphics_rows();
        for key in enhanced_keys().into_iter().filter(|k| rows.contains(k)) {
            assert!(TABLE.iter().any(|(k, e)| *k == key && matches!(e, Entry::Effect { .. })), "{key} differs between the looks: an effect");
        }
        let high = TIERS.iter().position(|t| *t == "High").unwrap();
        let very_high = TIERS.iter().position(|t| *t == "Very High").unwrap();
        for (key, e) in &TABLE {
            let tiers = match e {
                Entry::Files => continue,
                Entry::AtMost(c) => vec![c],
                Entry::Effect { vanilla, enhanced } => {
                    assert_eq!(*vanilla, VANILLA, "{key}: every effect is off in the Vanilla look at every tier");
                    vec![vanilla, enhanced]
                }
            };
            if matches!(e, Entry::Effect { .. }) {
                assert_ne!(Graphics::preset(Look::Vanilla).switch(key).map(|b| *b), Some(true), "{key}: an effect is off in the Vanilla look");
            }
            // High and Very High limit nothing in the Enhanced look (they do what they did).
            assert_eq!((tiers.last().unwrap()[high], tiers.last().unwrap()[very_high]), (Free, Free), "{key}");
            // Slice 1 lowers no row (owner decision 2026-12-13, #7813): no tier sets a most
            // in the Enhanced look.
            assert_eq!(*tiers.last().unwrap(), &FREE, "{key}: slice 1 sets no most in the Enhanced look");
        }
        for tier in TIERS {
            assert_eq!(caps(tier, Look::Enhanced), [], "{tier}: slice 1 turns nothing down");
        }
        assert_eq!(caps("Ultra", Look::Enhanced), [], "not a tier");
    }

    /// The game's own Graphics rows (`settings::register_graphics`, the decal limit's) over
    /// `look`'s fresh install.
    fn real_rows(look: Look) -> App {
        let mut app = App::new();
        app.insert_resource(Graphics::preset(look)).insert_resource(graphics::MsaaSetting(Msaa::Off));
        crate::settings::register_graphics(&mut app);
        crate::decals::add_row(&mut app, "Graphics");
        app
    }

    #[test]
    fn each_cap_is_a_choice_of_its_row_and_a_fresh_install_is_within_them() {
        let _offer_probe = crate::dlss_download::TestOfferProbe::new(Some(false));
        let app = real_rows(Look::Enhanced);
        let w = app.world();
        let settings = w.resource::<Settings>();
        let mut asked = 0;
        for (key, e) in &TABLE {
            let Some(i) = settings.index(key) else { continue };
            let caps: Vec<Cap> = match e {
                Entry::Files => continue,
                Entry::AtMost(c) => c.to_vec(),
                Entry::Effect { vanilla, enhanced } => vanilla.iter().chain(enhanced).copied().collect(),
            };
            let s = settings.list()[i];
            for cap in caps {
                let At(name) = cap else { continue };
                assert!(s.slider.is_none(), "{key}: a slider takes no cap (the table names choices)");
                assert!(places(w, settings, key, name).is_some(), "{key}: {name} is not one of its choices");
                asked += 1;
            }
            if let (Entry::Effect { .. }, Some(c)) = (e, settings.choices(i)) {
                assert_eq!((c.names)(w).first().map(String::as_str), Some("Off"), "{key}: an effect list starts at Off");
            }
        }
        assert!(asked > 20, "the game's rows were registered ({asked} caps asked)");
        // A fresh install is within every tier's caps: slice 1 lowers no row.
        for look in [Look::Vanilla, Look::Enhanced] {
            let _offer_probe = crate::dlss_download::TestOfferProbe::new(Some(false));
            let app = real_rows(look);
            let w = app.world();
            let settings = w.resource::<Settings>();
            assert_eq!(current_look(w), look, "a fresh install's look is read back");
            for tier in TIERS {
                let over: Vec<&str> = caps(tier, look).into_iter().filter(|(k, n)| places(w, settings, k, n).is_some_and(|(now, cap)| now > cap)).map(|(k, _)| k).collect();
                assert_eq!(over, Vec::<&str>::new(), "{look:?} {tier}");
            }
        }
    }

    #[derive(Resource)]
    struct Extra {
        ring: &'static str,
        maps: &'static str,
        bloom: bool,
    }

    const RING: [&str; 3] = ["Off", "7 x 7", "9 x 9"];
    const MAPS: [&str; 2] = ["2048", "4096"];

    fn pick_ring(w: &mut World, name: &str) -> bool {
        let Some(n) = RING.iter().find(|n| **n == name) else { return false };
        w.resource_mut::<Extra>().ring = n;
        true
    }

    fn pick_maps(w: &mut World, name: &str) -> bool {
        let Some(n) = MAPS.iter().find(|n| **n == name) else { return false };
        w.resource_mut::<Extra>().maps = n;
        true
    }

    /// [`app`] with three rows of the Look by Quality table: the full-detail ring (an
    /// effect), shadow resolution (a cost of both looks) and bloom (an effect no tier limits).
    fn app_with_table_rows(files: &[(&'static str, &str)]) -> App {
        let mut app = app(files);
        app.insert_resource(Extra { ring: "Off", maps: "2048", bloom: false });
        let list = |key: &'static str| Setting { key, group: "Graphics", label: key, note: "", switches: "", get: |_| false, set: |_, _| {}, slider: None };
        add_choice_list(
            &mut app,
            list("full-detail"),
            ChoiceList { names: |_| RING.iter().map(|n| n.to_string()).collect(), chosen: |w| w.resource::<Extra>().ring.to_string(), pick: pick_ring, save: |w| w.resource::<Extra>().ring.to_string(), load: pick_ring, ask_keep: false },
        );
        add_choice_list(
            &mut app,
            list("shadow-resolution"),
            ChoiceList { names: |_| MAPS.iter().map(|n| n.to_string()).collect(), chosen: |w| w.resource::<Extra>().maps.to_string(), pick: pick_maps, save: |w| w.resource::<Extra>().maps.to_string(), load: pick_maps, ask_keep: false },
        );
        add_setting(&mut app, switch("bloom", |w| w.resource::<Extra>().bloom, |w, on| w.resource_mut::<Extra>().bloom = on));
        app
    }

    /// Slice 2's caps for [`app_with_table_rows`]' three rows ([`TABLE`]'s "Slice 2" lines):
    /// slice 1's table lowers nothing, so the lowering is tested on this one.
    const SLICE_2_ROWS: [(&str, Entry); 3] = [
        ("full-detail", Entry::Effect { vanilla: VANILLA, enhanced: [OFF, At("7 x 7"), Free, Free, OFF] }),
        ("shadow-resolution", Entry::AtMost([At("2048"), At("2048"), Free, Free, At("2048")])),
        ("bloom", Entry::Effect { vanilla: VANILLA, enhanced: FREE }),
    ];

    /// Lays `rows` as the table the tiers read on this thread ([`table`]) until dropped.
    struct LaidTable;

    impl LaidTable {
        fn new(rows: &'static [(&'static str, Entry)]) -> Self {
            TEST_TABLE.with(|t| t.set(Some(rows)));
            LaidTable
        }
    }

    impl Drop for LaidTable {
        fn drop(&mut self) {
            TEST_TABLE.with(|t| t.set(None));
        }
    }

    #[test]
    fn slice_one_lowers_no_row_at_any_tier() {
        let mut app = app_with_table_rows(&[("Low", LOW), ("Medium", HIGH), ("Very High", HIGH)]);
        let w = app.world_mut();
        let row = w.resource::<Settings>().index(QUALITY_KEY).unwrap();
        let maps = w.resource::<Settings>().index("shadow-resolution").unwrap();
        let ring = w.resource::<Settings>().index("full-detail").unwrap();
        let bloom = w.resource::<Settings>().index("bloom").unwrap();
        let state = |w: &World| {
            let e = w.resource::<Extra>();
            (e.ring, e.maps, e.bloom, w.resource::<Smooth>().0)
        };
        // Everything turned up, in the Enhanced look: Low sets its files' rows only.
        assert!(settings::pick(w, maps, "4096"));
        assert!(settings::pick(w, ring, "9 x 9"));
        assert!(settings::flip(w, bloom).is_some());
        assert_eq!(current_look(w), Look::Enhanced);
        for tier in ["Low", "Medium", "Very High"] {
            assert!(settings::pick(w, row, tier));
            let smooth = if tier == "Very High" { "4 x 4" } else { "Off" };
            assert_eq!(state(w), ("9 x 9", "4096", true, smooth), "{tier} lowers no row");
            assert_eq!(quality_reading(w), tier);
        }
    }

    #[test]
    fn a_tier_lowers_what_is_above_its_most_and_never_turns_a_row_up() {
        let _table = LaidTable::new(&SLICE_2_ROWS);
        // The made-up Medium is the high file (only Smooth terrain sets it apart: Off).
        let mut app = app_with_table_rows(&[("Low", LOW), ("Medium", HIGH), ("Very High", HIGH)]);
        let w = app.world_mut();
        let row = w.resource::<Settings>().index(QUALITY_KEY).unwrap();
        let maps = w.resource::<Settings>().index("shadow-resolution").unwrap();
        let ring = w.resource::<Settings>().index("full-detail").unwrap();
        let bloom = w.resource::<Settings>().index("bloom").unwrap();
        let state = |w: &World| {
            let e = w.resource::<Extra>();
            (e.ring, e.maps, e.bloom, w.resource::<Smooth>().0)
        };
        // The Vanilla look: Very High limits nothing, so 4096 maps still read Very High.
        assert_eq!(current_look(w), Look::Vanilla);
        assert!(settings::pick(w, maps, "4096"));
        assert_eq!(quality_reading(w), "Very High");
        // Low lowers the maps (a cost of both looks) and turns no effect on.
        assert!(settings::pick(w, row, "Low"));
        assert_eq!(state(w), ("Off", "2048", false, "Off"));
        assert_eq!(quality_reading(w), "Low");
        // Above Low's most again: Custom; Very High turns nothing down or up.
        assert!(settings::pick(w, maps, "4096"));
        assert_eq!(quality_reading(w), CUSTOM);
        assert!(settings::pick(w, row, "Very High"));
        assert_eq!(state(w), ("Off", "4096", false, "4 x 4"));
        assert_eq!(quality_reading(w), "Very High");
        // The Enhanced look (an effect on): Medium keeps the ring at 7 x 7 at most and leaves
        // bloom, which no tier limits; Low turns the ring off.
        assert!(settings::pick(w, ring, "9 x 9"));
        assert!(settings::flip(w, bloom).is_some());
        assert_eq!(current_look(w), Look::Enhanced);
        assert_eq!(quality_reading(w), "Very High");
        assert!(settings::pick(w, row, "Medium"));
        assert_eq!(state(w), ("7 x 7", "2048", true, "Off"));
        assert_eq!(quality_reading(w), "Medium");
        assert!(settings::pick(w, ring, "9 x 9"));
        assert_eq!(quality_reading(w), CUSTOM, "the ring above Medium's most");
        assert!(settings::pick(w, row, "Low"));
        assert_eq!(state(w), ("Off", "2048", true, "Off"));
        assert_eq!(quality_reading(w), "Low");
        // A row the caller keeps (a benchmark's command line) is left above the most.
        assert!(settings::pick(w, maps, "4096"));
        let kept = apply_preset(w, "Low", |_, k| k == "shadow-resolution", false).unwrap();
        assert_eq!(kept, ["shadow-resolution"]);
        assert_eq!(state(w).1, "4096");
    }
}
