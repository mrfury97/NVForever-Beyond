//! The ray-traced lighting rows (#3009) [design]: the player's switches for what was, until now,
//! behind developer aids alone, an engineering choice of NVForever's, not the original game's.
//! Four rows under Graphics > Lighting and Effects, **off in every preset** (the maintainer's
//! defaults do not change), each read once at the start like Physical lighting
//! (`settings::physical_pbr_asked`): the command line's (`--graphics-only`), then the INI's
//! stored row ([`decide`]).
//!
//! - **Ray-traced bounce light** (`rt-bounce-light`): the bounce light solved under each interior's
//!   loading screen with live updates and the Pip-Boy light's bounce (rtgi_volume/entry.rs, the
//!   full transient lane), and outdoors the sky-visibility window (rtgi_window.rs) while its own
//!   row is on.
//! - **Bounce light outdoors** (`rt-bounce-light-outdoors`): the exterior part alone, opt-in: off
//!   in every preset and left off when the bounce light is turned on, until the player turns it on
//!   [owner decision 2026-12-11 on #4992: outdoor bounce light is opt-in]. Not under Physical
//!   lighting (greyed there, the window not made: rtgi_window.rs `wanted_of`).
//! - **Bounce light look** (`rt-bounce-look`): Faithful (the fit and look as tuned first), Softer or
//!   Pronounced, the two tested presets of [`LOOKS`]' display column. Their contact rays need the
//!   RT effects' structure and visibility pass (rt_shadows.rs), which then run without lamp
//!   shadows unless that row is on as well (the hard arm with its mode at off: the pass dispatches
//!   for the contact rays alone, the lamp loop takes nothing of it, ALC keeps its lamps). Under
//!   Physical lighting the look sets the physical column alone, the gain on the bounce the
//!   physical hook adds ([`physical`]); none of the display column acts there ([`tuning`]).
//! - **Ray-traced lamp shadows** (`rt-lamp-shadows`): the RT effects' hard arm.
//!
//! **The developer aids still win** in a build with them (dev_aids.rs): an aid that is set
//! decides its own value whatever the row says, as before; one that is not set leaves it to the
//! row ([`aid_or`], [`tuning`]). In a build without them every aid reads as not set, so the rows
//! alone decide. The developer keys (F6, F7, F8) and the debug line exist only in a build with
//! the aids.
//!
//! **The device's answer** comes late, once the renderer can ask it (the entry's stage one, the
//! window's, the RT effects'): each is kept here for the run ([`heard`]), never written, and the
//! page greys a row whose feature the device refused, with a short reason ([`status_of`]), **while
//! the row is off** ([`refused_status`]): it cannot be turned on on that device. A row the device
//! refused while it is on stays live, so it can always be turned off from the menu (a greyed row
//! takes no edit), and its note says the refusal ([`refused_note`]); once off it greys. Before an
//! answer (the row off at this start, or not asked yet) the row is live.

use crate::graphics::Graphics;
use bevy::prelude::*;
use bevy::render::renderer::{RenderAdapterInfo, RenderDevice};
use nvf_play::settings::{add_choice_list, add_setting, set_disabled_status, set_note_now, ChoiceList, GivenSwitches, Setting};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

/// The rows' keys: the four the known-crash rule refuses, from the list the launcher reads
/// too (nvf_settings_layout `known_crash::ROWS`, #8367).
pub(crate) const BOUNCE_KEY: &str = nvf_play::settings_layout::known_crash::ROWS[0];
pub(crate) const OUTDOORS_KEY: &str = nvf_play::settings_layout::known_crash::ROWS[1];
pub(crate) const LOOK_KEY: &str = nvf_play::settings_layout::known_crash::ROWS[2];
pub(crate) const LAMP_SHADOWS_KEY: &str = nvf_play::settings_layout::known_crash::ROWS[3];
/// The command-line switch every row weighs against the INI at the start.
pub(crate) const SWITCHES: &str = "--graphics-only";

/// The rows' notes (within the page's budget, `nvf_play::settings::NOTE_BUDGET`).
/// The bounce and outdoors notes hold in both lightings: the exterior window is not made under
/// Physical lighting (rtgi_window.rs `wanted_of`), which they say.
pub(crate) const BOUNCE_NOTE: &str = "On: light bounces around rooms; outdoors only with its own row on (not with Physical lighting yet). Needs ray tracing. Takes effect at the next start.";
pub(crate) const OUTDOORS_NOTE: &str = "On: alleys, porches and spots under roofs get less of the sky's light. Not with Physical lighting yet. Takes effect at the next start.";
pub(crate) const LOOK_NOTE: &str = "Softer and Pronounced deepen the shade under ledges; with Physical lighting they make the bounce stronger instead. Takes effect at the next start.";
pub(crate) const LAMP_SHADOWS_NOTE: &str = "On: up to four lamps in view cast sharp shadows indoors, traced on the GPU. Actors do not cast them yet. Takes effect at the next start. Not in the original.";

/// The bounce light's look (the Bounce light look row).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// The fit and the light as tuned first: no look of [`LOOKS`].
    #[default]
    Faithful,
    Softer,
    Pronounced,
}

impl Look {
    /// The row's choices, in its order.
    pub const ALL: [Look; 3] = [Look::Faithful, Look::Softer, Look::Pronounced];

    /// The name the row shows and the INI keeps.
    pub fn name(self) -> &'static str {
        match self {
            Look::Faithful => "Faithful",
            Look::Softer => "Softer",
            Look::Pronounced => "Pronounced",
        }
    }

    /// The look of this name (any case, spaces around it ignored).
    pub fn of(text: &str) -> Option<Look> {
        let t = text.trim();
        Look::ALL.into_iter().find(|l| l.name().eq_ignore_ascii_case(t))
    }

    /// Its words for the log's list of improvements (`Graphics::describe`).
    pub fn describe(self) -> &'static str {
        match self {
            Look::Faithful => "faithful bounce light look",
            Look::Softer => "softer bounce light look",
            Look::Pronounced => "pronounced bounce light look",
        }
    }

    /// Its display values ([`LOOKS`]); none for Faithful.
    pub(crate) fn preset(self) -> Option<Tuning> {
        LOOKS.iter().find(|(l, ..)| *l == self).and_then(|(_, t, _)| *t)
    }

    /// Its values under Physical lighting ([`LOOKS`]).
    pub(crate) fn physical(self) -> PhysicalLook {
        LOOKS.iter().find(|(l, ..)| *l == self).map_or(FAITHFUL_PHYSICAL, |(.., p)| *p)
    }
}

/// What a look sets: the fit's three weights (nvf_rtgi `FitConfig`: share, least, pull) and the
/// directional spill, read by the entry's solve (rtgi_volume/entry.rs); the short overhead contact
/// rays (on, at half resolution in the effects' scene, strength, spread in degrees, range in units,
/// pairs of side rays), read by the RT effects (rt_shadows/render.rs); and the Pip-Boy light's
/// bounce gain, read by the live updates (rtgi_volume/entry/live.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tuning {
    pub(crate) share: f32,
    pub(crate) least: f32,
    pub(crate) pull: f32,
    pub(crate) direction: f32,
    pub(crate) contact: bool,
    pub(crate) half: bool,
    pub(crate) strength: f32,
    pub(crate) spread: f32,
    pub(crate) range: f32,
    pub(crate) pairs: f32,
    pub(crate) gain: f32,
}

/// What a look sets under Physical lighting, read by the physical hook (rtgi_volume.wesl
/// `nvf_rtgi_physical`, the uniform's `physical`): the gain on the volume's bounce (`physical.y`),
/// and the floor, the share of the environment cube's diffuse light kept where the volume has
/// support (`physical.x`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PhysicalLook {
    pub(crate) gain: f32,
    pub(crate) floor: f32,
}

/// [design] Faithful's physical column: the single bounce as the physical source solves it, the
/// floor as the hook was first tuned.
const FAITHFUL_PHYSICAL: PhysicalLook = PhysicalLook { gain: 1.0, floor: 0.1 };

/// The looks, one row each, in two columns: the display loop's values and the physical loop's.
///
/// The display column [design]: the two looks as tested in the play test of 2026-11-28 (the
/// user's launchers `pr-pictures/rtgi-overnight-play/2 Pronounced.bat` and `3 Softer.bat`, a local
/// folder kept out of the repository): exactly their aids' values, the one table of them. Softer is
/// the overnight run's gentle variant (`soft3`), with no gain of its own (its launcher sets none).
/// Faithful sets none.
///
/// The physical column ([`PhysicalLook`]): the gain on the bounce the physical hook adds, the floor
/// 0.1 in all three [design]. Faithful 1.0, the single bounce as solved. Softer 2.0 [design]: about
/// what the further bounces would add for surfaces that reflect 30-50 % of the light, the sum of
/// the geometric series 1/(1-a) being 1.4-2 for a reflectance a of 0.3-0.5 (an estimate the gain
/// is chosen by, not a measured fact). Pronounced 4.0 [design]: a style choice. What the gains do
/// [observed: three rooms, 2026-11-28, Prospector Saloon, Doc Mitchell's house, the Goodsprings
/// general store; stills in the local folder `pr-pictures/rtgi-physical-proto/round3`]: at gain 1
/// the bounce changes the picture by 0.5-1.1 steps of 255 on average, at 3 by 1.4-3.6, at 8 by
/// 4.1-8.5.
pub(crate) const LOOKS: [(Look, Option<Tuning>, PhysicalLook); 3] = [
    (Look::Faithful, None, FAITHFUL_PHYSICAL),
    (
        Look::Softer,
        Some(Tuning { share: 0.93, least: 0.72, pull: 0.25, direction: 0.16, contact: true, half: true, strength: 0.52, spread: 23.0, range: 44.0, pairs: 1.0, gain: 1.0 }),
        PhysicalLook { gain: 2.0, floor: 0.1 },
    ),
    (
        Look::Pronounced,
        Some(Tuning { share: 0.95, least: 0.8, pull: 0.15, direction: 0.0, contact: true, half: true, strength: 0.63, spread: 23.0, range: 47.0, pairs: 2.0, gain: 1.4 }),
        PhysicalLook { gain: 4.0, floor: 0.1 },
    ),
];

/// Each look's openness of the exterior window's bounce [design, the project lead's call of
/// 2026-11-28]: the weight on the window's bounce is mix(1 - V, 1, open), V the sky the surface sees
/// (rtgi_volume.wesl `nvf_rtgi_sky_light`). Faithful 0: the bounce only gives back what the sky's
/// shadowing took, so open ground and open walls keep the stock light; Softer 0.5; Pronounced 1, the
/// street's light on the walls in the open too. Read by the window's driver (rtgi_window/driver.rs
/// `sun_open`, where its aid wins).
pub(crate) const SUN_OPEN: [(Look, f32); 3] = [(Look::Faithful, 0.0), (Look::Softer, 0.5), (Look::Pronounced, 1.0)];

impl Look {
    /// Its openness of the exterior window's bounce ([`SUN_OPEN`]).
    pub(crate) fn sun_open(self) -> f32 {
        SUN_OPEN.iter().find(|(l, _)| *l == self).map_or(0.0, |(_, o)| *o)
    }
}

/// The values the aids fall back on where `NVF_PLAY_DEBUG_RTGI_LOOK=pronounced` asks for the look
/// by hand: the code's defaults from before the rows (the contact rays only with their own aid on),
/// so a developer's run with the aids is what it was.
const AID_BASE: Tuning = Tuning { share: 0.95, least: 0.80, pull: 0.15, direction: 0.0, contact: false, half: false, strength: 0.55, spread: 32.0, range: 42.0, pairs: 2.0, gain: 1.0 };

/// The look's developer aids.
pub(crate) const LOOK_AID: &str = "NVF_PLAY_DEBUG_RTGI_LOOK";
const SHARE_AID: &str = "NVF_PLAY_DEBUG_RTGI_FIT_SHARE";
const LEAST_AID: &str = "NVF_PLAY_DEBUG_RTGI_FIT_LEAST";
const PULL_AID: &str = "NVF_PLAY_DEBUG_RTGI_FIT_PULL";
const DIRECTION_AID: &str = "NVF_PLAY_DEBUG_RTGI_DIRECTION";
const CONTACT_AID: &str = "NVF_PLAY_DEBUG_RTGI_CONTACT";
const CONTACT_AO_AID: &str = "NVF_PLAY_DEBUG_RTGI_CONTACT_AO";
const PATH_AID: &str = "NVF_PLAY_DEBUG_RTGI_CONTACT_PATH";
const STRENGTH_AID: &str = "NVF_PLAY_DEBUG_RTGI_CONTACT_STRENGTH";
const SPREAD_AID: &str = "NVF_PLAY_DEBUG_RTGI_CONTACT_SPREAD";
const RANGE_AID: &str = "NVF_PLAY_DEBUG_RTGI_CONTACT_RANGE";
const PAIRS_AID: &str = "NVF_PLAY_DEBUG_RTGI_CONTACT_PAIRS";
/// The physical column's developer aids: the gain (0..8) and the floor (0..1).
pub(crate) const PHYSICAL_GAIN_AID: &str = "NVF_PLAY_DEBUG_RTGI_PHYSICAL_GAIN";
pub(crate) const PHYSICAL_FLOOR_AID: &str = "NVF_PLAY_DEBUG_RTGI_PHYSICAL_FLOOR";

// Look development for #7082 (docs/design/rtgi-volume.md "Look development aids") [design]: three
// developer aids for the shoot that settles the look. Unset, the knee and the bounce scale leave the
// light as it is to the bit and the kept scale is [`KEPT_SCALE`]. Display lighting only (the
// physical hook reads none of the display fit).
/// The fit's knee (nvf_rtgi `FitConfig::knee`, a factor on the fitted `pay`, 1/16..16): how soon
/// the light around takes the whole share. On the look's fit, or on the default (Faithful) one.
pub(crate) const KNEE_AID: &str = "NVF_PLAY_DEBUG_RTGI_FIT_KNEE";
/// After the fit, a factor on a room's bounce gain g (0..4): the bounce steps back (or forward)
/// while the ambient it was fitted against stays; the room's mean is not kept.
pub(crate) const BOUNCE_SCALE_AID: &str = "NVF_PLAY_DEBUG_RTGI_BOUNCE_SCALE";
/// After the fit, a factor on a room's b, the share of the flat ambient that stays where the
/// bounce is around (0..1), in place of [`KEPT_SCALE`]: 1 is the light as fitted, the look before
/// #7082's decision; the mean is not kept.
pub(crate) const KEPT_SCALE_AID: &str = "NVF_PLAY_DEBUG_RTGI_KEPT_SCALE";
/// The factor on a room's b after the fit (`RtgiRequest::uniform`, rtgi_volume.rs `scaled`): with
/// the bounce light on, the share of the cell's flat ambient that stays where the bounce is around
/// steps back to half [design, decided from stills, 13 Dec 2026, #7082 question 2 (the ambient and
/// the bounce added up, or one steps back while the other is on): the ambient steps back, the
/// bounce stays].
/// Every look row alike (Faithful's b is 1 - 0.75 = 0.25, Softer's 0.07, Pronounced's 0.05 where
/// uncapped: each keeps half of its own); rooms under the display light only (the exterior window's
/// constants and a Physical room's uniform are left as they are, rtgi_volume.rs `factors`); the
/// room's mean is not kept (the fit is not run again). [`KEPT_SCALE_AID`] wins where set.
pub(crate) const KEPT_SCALE: f32 = 0.5;

/// The knee where its aid is set (a number within 1/16..16; one outside or not a number keeps 1
/// with a warning, as [`crate::dev_aids::bounded`] does), else none: the fit's own.
/// Read once for the run.
pub(crate) fn knee() -> Option<f32> {
    static KNEE: OnceLock<Option<f32>> = OnceLock::new();
    *KNEE.get_or_init(|| knee_with(crate::dev_aids::var))
}

/// [`knee`] of the variables `var` gives.
fn knee_with(var: impl Fn(&str) -> Option<String>) -> Option<f32> {
    let text = var(KNEE_AID)?;
    Some(crate::dev_aids::bounded_text(KNEE_AID, Some(&text), 1.0, nvf_rtgi::MOST_KNEE.recip()..=nvf_rtgi::MOST_KNEE))
}

/// The factors on a room's bounce gain and on its kept ambient after the fit (rtgi_volume.rs
/// `RtgiRequest::uniform`): 1 and [`KEPT_SCALE`] where their aids are not set; read once for the
/// run (the first display room's uniform: a Physical room takes none of them), and said once where
/// either aid is set.
pub(crate) fn room_scales() -> (f32, f32) {
    static SCALES: OnceLock<(f32, f32)> = OnceLock::new();
    *SCALES.get_or_init(|| {
        let scales = room_scales_with(crate::dev_aids::var);
        if let Some(words) = room_scales_words(scales, crate::dev_aids::var) {
            info!("{words}");
        }
        scales
    })
}

/// [`room_scales`] of the variables `var` gives: each aid a number within its range (bounce 0..4,
/// kept 0..1), else its default with a warning, as [`crate::dev_aids::bounded`] does.
pub(crate) fn room_scales_with(var: impl Fn(&str) -> Option<String>) -> (f32, f32) {
    let bounce = crate::dev_aids::bounded_text(BOUNCE_SCALE_AID, var(BOUNCE_SCALE_AID).as_deref(), 1.0, 0.0..=4.0);
    let kept = crate::dev_aids::bounded_text(KEPT_SCALE_AID, var(KEPT_SCALE_AID).as_deref(), KEPT_SCALE, 0.0..=1.0);
    (bounce, kept)
}

/// The line [`room_scales`] says once where either aid is set; none where neither is.
fn room_scales_words((bounce, kept): (f32, f32), var: impl Fn(&str) -> Option<String>) -> Option<String> {
    (var(BOUNCE_SCALE_AID).is_some() || var(KEPT_SCALE_AID).is_some()).then(|| {
        format!("rtgi: test aids after the fit: a room's bounce x {bounce:.3} ({BOUNCE_SCALE_AID}), its kept ambient b x {kept:.3} ({KEPT_SCALE_AID}; the default {KEPT_SCALE:.3}); the room's mean is not kept")
    })
}

/// The run's choice of the four rows, fixed at the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) bounce: bool,
    pub(crate) outdoors: bool,
    pub(crate) look: Look,
    pub(crate) lamp_shadows: bool,
}

impl Default for Choice {
    /// Every preset's: nothing ray-traced, the outdoors row off too (opt-in).
    fn default() -> Self {
        Choice { bounce: false, outdoors: false, look: Look::Faithful, lamp_shadows: false }
    }
}

impl Choice {
    /// The choice the rows' values stand for.
    pub(crate) fn of(g: &Graphics) -> Choice {
        Choice { bounce: g.rt_bounce_light, outdoors: g.rt_bounce_outdoors, look: g.rt_bounce_look, lamp_shadows: g.rt_lamp_shadows }
    }

    /// Whether anything ray-traced runs for it: the bounce light. The other three rows need it
    /// (the shared rules grey them while it is off; the RT effects trace the room it keeps,
    /// rt_shadows.rs `arm`), so a look or lamp shadows left on with it off run nothing.
    pub(crate) fn any(&self) -> bool {
        self.bounce
    }

    /// For the start's line.
    pub(crate) fn words(&self) -> String {
        if !self.any() {
            return "off".into();
        }
        format!(
            "bounce light on{}, look {}, lamp shadows {}",
            if self.outdoors { "" } else { " (indoors only)" },
            self.look.name(),
            if self.lamp_shadows { "on" } else { "off" }
        )
    }
}

static CHOICE: OnceLock<Choice> = OnceLock::new();

/// Fix the run's choice (main.rs, before any of the features is added). A second call with
/// another choice is said and ignored: the rows take effect at the next start.
pub(crate) fn set(choice: Choice) {
    if CHOICE.set(choice).is_ok() {
        nvf_assets::nif_material::set_rtgi_surface_weather(choice.look != Look::Faithful);
    } else if CHOICE.get() != Some(&choice) {
        warn!("ray-traced lighting: already fixed for this run; the setting takes effect at the next start");
    }
}

/// The run's choice; nothing ray-traced before [`set`] (tests, a run without play).
pub(crate) fn choice() -> Choice {
    CHOICE.get().copied().unwrap_or_default()
}

/// The run's choice from the rows' command-line values (`g`, `--graphics-only`) and the INI's
/// stored rows, by the settings' own precedence (`nvf_play::settings::after_ini`, as
/// `apply_stored` decides at PostStartup). `given`: the switches a `--play` run was given (`None`:
/// no settings page, the INI is not read).
pub(crate) fn decide(g: &Graphics, given: Option<&GivenSwitches>) -> Choice {
    let line = Choice::of(g);
    let Some(given) = given else { return line };
    let switch = |key: &str, now: bool| {
        let stored = crate::settings::stored_at_start(key).and_then(|v| nvf_play::settings::parse_switch(&v));
        nvf_play::settings::switch_after_ini(now, stored, given, SWITCHES)
    };
    let stored_look = crate::settings::stored_at_start(LOOK_KEY).and_then(|v| Look::of(&v));
    Choice {
        bounce: switch(BOUNCE_KEY, line.bounce),
        outdoors: switch(OUTDOORS_KEY, line.outdoors),
        look: nvf_play::settings::after_ini(line.look, stored_look, given, SWITCHES),
        lamp_shadows: switch(LAMP_SHADOWS_KEY, line.lamp_shadows),
    }
}

/// The look whose contact rays the RT effects trace, as their start line names it
/// (rt_shadows/render.rs): `pronounced` where the look aid is set (its base is the pronounced
/// look's, whatever the value aids change: the play test's Softer launcher is so), else the row's.
pub(crate) fn contact_look_word() -> &'static str {
    contact_look_word_of(crate::dev_aids::var(LOOK_AID).is_some(), choice().look)
}

fn contact_look_word_of(aid: bool, look: Look) -> &'static str {
    match (aid, look) {
        (true, _) | (false, Look::Pronounced) => "pronounced",
        (false, Look::Softer) => "softer",
        (false, Look::Faithful) => "faithful",
    }
}

/// A switch decided by its aid where it is set (on when it reads `on`, as the aid always did),
/// else by the row's value.
pub(crate) fn aid_or(aid: Option<String>, on: &str, row: bool) -> bool {
    aid.map_or(row, |v| v == on)
}

/// The look in effect, with its display values; none for the faithful look. `NVF_PLAY_DEBUG_RTGI_LOOK`
/// set decides it (pronounced, else the faithful look) on the aids' older defaults; else the row's
/// look ([`LOOKS`]), none under Physical lighting ([`base_of`]). Each value's own aid, where set,
/// wins over either.
pub(crate) fn tuning() -> Option<Tuning> {
    let base = base_of(crate::dev_aids::var(LOOK_AID).as_deref(), choice().look, nvf_assets::authored::physical_pbr())?;
    Some(with_aids(base, crate::dev_aids::var, crate::dev_aids::bounded))
}

/// Read once at startup for a half-resolution contact look.
pub(crate) fn contact_ao(var: impl FnOnce(&str) -> Option<String>) -> nvf_assets::nif_material::ContactAo {
    use nvf_assets::nif_material::ContactAo;
    match var(CONTACT_AO_AID).as_deref() {
        None | Some("darker") => ContactAo::Darker,
        Some("replace") => ContactAo::Replace,
        Some("stack") => ContactAo::Stack,
        Some(value) => {
            warn!("{CONTACT_AO_AID}={value:?} is unknown, using darker");
            ContactAo::Darker
        }
    }
}

/// The display values a run starts from: the look aid's where it is set (pronounced: [`AID_BASE`],
/// else none), in either lighting, so a developer's run is what it was; else the row's `look`, and
/// none under Physical lighting (`physical`), where the row's look sets the physical column alone
/// ([`physical`]): no display fit (the physical source fits no constants anyway, nvf_rtgi
/// `PHYSICAL_FITTED`), no directional spill, no contact rays (the physical hook reads none, so the
/// RT effects are not started for them: [`effects_wanted`]), and the Pip-Boy light's bounce at 1
/// (the physical gain already scales the whole bounce, the Pip-Boy light's with it).
fn base_of(look_aid: Option<&str>, look: Look, physical: bool) -> Option<Tuning> {
    match look_aid {
        Some(v) => (v == "pronounced").then_some(AID_BASE),
        None if physical => None,
        None => look.preset(),
    }
}

/// Under Physical lighting, the gain and the floor the physical hook takes: the row's look's
/// physical column ([`LOOKS`]), each value's aid where it is set ([`PHYSICAL_GAIN_AID`] 0..8,
/// [`PHYSICAL_FLOOR_AID`] 0..1). The look aid speaks for the display look alone.
pub(crate) fn physical() -> PhysicalLook {
    physical_with(choice().look.physical(), crate::dev_aids::bounded)
}

/// `base` with each value's aid (a number within its range, read by `bounded`) where set.
fn physical_with(base: PhysicalLook, bounded: fn(&str, f32, std::ops::RangeInclusive<f32>) -> f32) -> PhysicalLook {
    PhysicalLook { gain: bounded(PHYSICAL_GAIN_AID, base.gain, 0.0..=8.0), floor: bounded(PHYSICAL_FLOOR_AID, base.floor, 0.0..=1.0) }
}

/// The run's line of the physical column in use (said once, rtgi_volume.rs `physical_look`): the
/// gain and the floor, the gain with what set it (the look, or its aid), the floor its aid where set.
pub(crate) fn physical_words(look: Look, p: PhysicalLook, gain_aid: bool, floor_aid: bool) -> String {
    let gain_by = if gain_aid { format!("test aid {PHYSICAL_GAIN_AID}") } else { format!("look {}", look.name()) };
    let floor_by = if floor_aid { format!(" (test aid {PHYSICAL_FLOOR_AID})") } else { String::new() };
    format!("rtgi: under Physical lighting the bounce's gain is {:.2} ({gain_by}), floor {:.2}{floor_by}", p.gain, p.floor)
}

/// [`physical_words`] for this run's `p` ([`physical`]).
pub(crate) fn physical_line(p: PhysicalLook) -> String {
    let set = |name: &str| crate::dev_aids::var(name).is_some();
    physical_words(choice().look, p, set(PHYSICAL_GAIN_AID), set(PHYSICAL_FLOOR_AID))
}

/// `base` with each value's aid (read by `var`, a number within its range by `bounded`) where set.
fn with_aids(base: Tuning, var: fn(&str) -> Option<String>, bounded: fn(&str, f32, std::ops::RangeInclusive<f32>) -> f32) -> Tuning {
    Tuning {
        share: bounded(SHARE_AID, base.share, 0.0..=1.0),
        least: bounded(LEAST_AID, base.least, 0.0..=1.0),
        pull: bounded(PULL_AID, base.pull, 0.0..=1.0),
        direction: bounded(DIRECTION_AID, base.direction, 0.0..=1.0),
        contact: var(CONTACT_AID).map_or(base.contact, |v| v == "1"),
        half: var(PATH_AID).map_or(base.half, |v| v == "half"),
        strength: bounded(STRENGTH_AID, base.strength, 0.0..=1.0),
        spread: bounded(SPREAD_AID, base.spread, 0.0..=60.0),
        range: bounded(RANGE_AID, base.range, 2.0..=255.0),
        pairs: bounded(PAIRS_AID, base.pairs, 1.0..=4.0),
        gain: base.gain,
    }
}

/// Whether the rows (no aid of the RT effects set) ask for the RT effects: the lamp shadows, or
/// a look's contact rays (rt_shadows.rs `arm`).
pub(crate) fn effects_wanted() -> bool {
    effects_wanted_of(choice().lamp_shadows, nvf_assets::authored::physical_pbr(), tuning())
}

/// [`effects_wanted`] for the lamp shadows row, Physical lighting (`physical`) and the look's
/// display values. The lamp shadows row asks only without Physical lighting, as the shared rule
/// that greys it there says (nvf_settings_layout `NEEDS_CHOICE`; its stored value is kept while
/// greyed): their hook edits the display-value lamp loop and is not made under Physical
/// lighting (lights.rs), so the hard arm would start, check the device and run its systems for
/// nothing. The look gives no display values there ([`base_of`]).
fn effects_wanted_of(lamp_shadows: bool, physical: bool, look: Option<Tuning>) -> bool {
    (lamp_shadows && !physical) || look.is_some_and(|t| t.contact)
}

/// A feature's device answer, as the page greys it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Not asked in this run (the row off at the start, the renderer not there yet), or the
    /// refusal is not the device's (the lighting hook): the row live.
    Unknown = 0,
    Admitted = 1,
    /// The device has no ray queries.
    NoRayTracing = 2,
    /// A limit, the layout or a format short (or a test aid's refusal).
    Short = 3,
    /// The known-crash rule (#8069, rtgi_volume/admit.rs `driver_rule`): the device has ray queries
    /// (asked first: a device without them is [`Answer::NoRayTracing`]), but the rule names its
    /// adapter and driver, known to lose the device with the bounce light. Asked before the
    /// device's limits, so nothing is said of those. Heard once at the start whether or not the rows
    /// are on ([`hear_known_crash`]), and again by each feature that starts.
    KnownCrash = 4,
}

impl Answer {
    fn of(v: u8) -> Answer {
        match v {
            1 => Answer::Admitted,
            2 => Answer::NoRayTracing,
            3 => Answer::Short,
            4 => Answer::KnownCrash,
            _ => Answer::Unknown,
        }
    }

    /// A refusal of `device` (`Err`): no ray tracing where it has no ray queries, else short.
    pub(crate) fn of_result(answer: &Result<(), impl Sized>, ray_queries: bool) -> Answer {
        match (answer, ray_queries) {
            (Ok(()), _) => Answer::Admitted,
            (Err(_), false) => Answer::NoRayTracing,
            (Err(_), true) => Answer::Short,
        }
    }
}

/// Whose answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feature {
    /// The entry's stage one (rtgi_volume/entry/device.rs).
    Bounce = 0,
    /// The exterior window's (rtgi_window/render.rs).
    Outdoors = 1,
    /// The RT effects' bindings (rt_shadows/render.rs).
    Effects = 2,
}

static ANSWERS: [AtomicU8; 3] = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];

/// Keep `feature`'s device answer for the run's page (nothing is written).
pub(crate) fn heard(feature: Feature, answer: Answer) {
    ANSWERS[feature as usize].store(answer as u8, Ordering::Relaxed);
}

fn answer(feature: Feature) -> Answer {
    Answer::of(ANSWERS[feature as usize].load(Ordering::Relaxed))
}

/// The answer a row that needs the bounce light (outdoors, lamp shadows) goes by: its own feature's
/// where that was heard, else the bounce light's refusal (#8342): a child cannot run where the
/// entry it draws on was refused, so it is greyed with the same reason rather than left live
/// while its own feature was never asked.
pub(crate) fn child_answer(own: Answer, bounce: Answer) -> Answer {
    match (own, bounce) {
        (Answer::Unknown, Answer::NoRayTracing | Answer::Short | Answer::KnownCrash) => bounce,
        _ => own,
    }
}

/// [`child_answer`] of `feature` as heard in this run.
fn child_heard(feature: Feature) -> Answer {
    child_answer(answer(feature), answer(Feature::Bounce))
}

/// [design, #8069] The known-crash rule needs only the adapter, not a started feature: once, as
/// soon as the renderer is there, every ray-traced row's feature is refused on an adapter it names
/// ([`known_crash_at_start`]), so the rows are greyed with the reason from the first start whether
/// or not they are on, and a row off cannot be turned on to learn it at the next start. Every other
/// answer still comes from the feature's own start (the entry's stage one, the window's, the RT
/// effects').
fn hear_known_crash(info: Option<Res<RenderAdapterInfo>>, device: Option<Res<RenderDevice>>, mut done: Local<bool>) {
    if *done {
        return;
    }
    let (Some(info), Some(device)) = (info, device) else { return };
    *done = true;
    if let Some(line) = hear_at_start(crate::rtgi_volume::driver_rule(&info), has_ray_queries(device.wgpu_device())) {
        info!("{line}");
    }
}

/// What [`hear_known_crash`] does with the rule's answer for the adapter (`rule`) and whether the
/// device has ray queries (`rays`): where the rule refuses ([`known_crash_at_start`]) every
/// ray-traced row's feature is heard refused; where the developer aid or the player's key
/// (`rt-ignore-known-crash`) admits the adapter nothing is heard, so the rows are not greyed for
/// the rule. The line to log, if any: the refusal, or by which the adapter was admitted.
fn hear_at_start(rule: crate::rtgi_volume::DriverRule, rays: bool) -> Option<String> {
    // No ray queries: what each feature's own ray-query check says when it starts, heard at once
    // (#8342), so a row off is greyed from the first start rather than after it is turned on and
    // the game started again.
    if !rays {
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::NoRayTracing);
        }
        return Some("ray-traced lighting: no ray queries on this device; the rows are greyed".to_string());
    }
    if known_crash_at_start(rule, rays) {
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::KnownCrash);
        }
        return Some("ray-traced lighting: off on this graphics driver for a known crash (AMD integrated graphics on Windows, issue #8069); the rows are greyed".to_string());
    }
    rule.admitted_anyway().filter(|_| rays).map(|line| format!("ray-traced lighting: {line}; the rows are not greyed for it"))
}

/// Whether [`hear_known_crash`] refuses the rows: the rule names the adapter (not overridden by its
/// developer aid or the player's key, `rt-ignore-known-crash`) and the device has ray queries
/// (without them every row is heard as no ray tracing instead, [`hear_at_start`]).
fn known_crash_at_start(rule: crate::rtgi_volume::DriverRule, ray_queries: bool) -> bool {
    rule == crate::rtgi_volume::DriverRule::KnownCrash && ray_queries
}

/// What a row says in place of its value while the device refused its feature; none while it was
/// admitted or not asked.
pub(crate) fn status_of(answer: Answer) -> Option<&'static str> {
    match answer {
        Answer::NoRayTracing => Some("No ray tracing on this GPU"),
        Answer::Short => Some("Not supported on this GPU"),
        Answer::KnownCrash => Some("Off on this graphics driver (known crash)"),
        Answer::Unknown | Answer::Admitted => None,
    }
}

/// What a row of a refused feature says in place of its value ([`status_of`]), greying it: only
/// while the row is off (`on` false), so a player cannot turn it on on a device that refused it.
/// While it is on the row stays live: a greyed row takes no edit (nvf_play `settings::pick`,
/// `flip`), and a row stored on would otherwise stay on, refused again at every start, with no
/// way to turn it off in the game. Its note says the refusal then ([`refused_note`]).
pub(crate) fn refused_status(answer: Answer, on: bool) -> Option<&'static str> {
    if on { None } else { status_of(answer) }
}

/// The note of a row that is on while the device refused its feature ([`refused_status`]):
/// the reason, and that the row can be turned off but not on again (our words).
pub(crate) const REFUSED_NOTE: &str = "{why}, so this does nothing. It can be turned off, not on again.";

/// The note of a row the known-crash rule (#8069) greys ([`Answer::KnownCrash`], off): the reason
/// and the player's way back, the file key that admits the adapter anyway at their own risk
/// (rtgi_volume/admit.rs `KNOWN_CRASH_KEY`; no row of the page) [design: the pull request
/// author's (spooknik's) decision, 15 Dec 2026]. Our words, within the notes' budget.
pub(crate) const KNOWN_CRASH_NOTE: &str = "Off for a known crash on this graphics driver. At your own risk (the game may crash), {key}=1 under [Settings] in NVForever.ini allows it from the next start.";

/// The note of a row stored on while the known-crash rule refuses its feature, in place of
/// [`REFUSED_NOTE`]: its "not on again" would be untrue, since the player's key admits the adapter
/// at the next start, so the key is named here too (as [`KNOWN_CRASH_NOTE`]). Our words, within
/// the notes' budget.
pub(crate) const KNOWN_CRASH_ON_NOTE: &str = "Off on this graphics driver (known crash), so this does nothing. At your own risk, {key}=1 under [Settings] in NVForever.ini allows it from the next start.";

/// [`REFUSED_NOTE`] for a refused row that is `on`, in the language shown, or `None` (the row's
/// own note) while it is off or the feature was not refused. The known-crash rule's own notes,
/// with its key, in place of both: [`KNOWN_CRASH_ON_NOTE`] while on, [`KNOWN_CRASH_NOTE`] while off.
pub(crate) fn refused_note(answer: Answer, on: bool) -> Option<String> {
    if answer == Answer::KnownCrash {
        let note = if on { KNOWN_CRASH_ON_NOTE } else { KNOWN_CRASH_NOTE };
        return Some(fnv_util::words::trf(note, &[("key", &crate::rtgi_volume::KNOWN_CRASH_KEY)]));
    }
    let why = status_of(answer).filter(|_| on)?;
    Some(fnv_util::words::trf(REFUSED_NOTE, &[("why", &fnv_util::words::tr(why))]))
}

/// Whether the four rows are on in `w` (a look past Faithful counts as on); off where the
/// graphics state is not there.
fn bounce_on(w: &World) -> bool {
    w.get_resource::<Graphics>().is_some_and(|g| g.rt_bounce_light)
}
fn outdoors_on(w: &World) -> bool {
    w.get_resource::<Graphics>().is_some_and(|g| g.rt_bounce_outdoors)
}
fn look_on(w: &World) -> bool {
    w.get_resource::<Graphics>().is_some_and(|g| g.rt_bounce_look != Look::Faithful)
}
fn lamp_shadows_on(w: &World) -> bool {
    w.get_resource::<Graphics>().is_some_and(|g| g.rt_lamp_shadows)
}

/// The bounce light row set to `on`. Turned off while the device refused the bounce light, the rows
/// that need it are settled with it (the outdoors row and the lamp shadows off, the look Faithful):
/// the shared rule then greys them (nvf_settings_layout `NEEDS`), a greyed row takes no edit, and
/// a refused bounce light cannot be turned on again, so a child left on would stay on, greyed by
/// that rule, with no way to turn it off, against its note ([`REFUSED_NOTE`]). None of them runs
/// without the bounce light anyway (the window is its exterior part, the look its tuning, the RT
/// effects trace the room it keeps). Admitted or not asked, the children keep their values, as
/// before.
fn set_bounce(w: &mut World, on: bool) {
    let refused = status_of(answer(Feature::Bounce)).is_some();
    let mut g = w.resource_mut::<Graphics>();
    g.rt_bounce_light = on;
    if !on && refused {
        g.rt_bounce_outdoors = false;
        g.rt_bounce_look = Look::Faithful;
        g.rt_lamp_shadows = false;
    }
}

/// Whether `device` was made with ray queries (the refusal's kind).
pub(crate) fn has_ray_queries(device: &wgpu::Device) -> bool {
    device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
}

/// The four rows, in the Graphics group (settings.rs), each greyed while it is off and the device
/// refused its feature in this run ([`refused_status`], the reason in its note while on,
/// [`refused_note`]); the shared rules (nvf_settings_layout `NEEDS`, `NEEDS_CHOICE`) grey the
/// last three while the bounce light is off, and the outdoors row and the lamp shadows while
/// Physical lighting is on.
pub(crate) fn add_rows(app: &mut App, group: &'static str) {
    add_setting(
        app,
        Setting {
            key: BOUNCE_KEY,
            group,
            label: "Ray-traced bounce light",
            note: BOUNCE_NOTE,
            switches: SWITCHES,
            get: |w| w.resource::<Graphics>().rt_bounce_light,
            set: set_bounce,
            slider: None,
        },
    );
    app.add_systems(Update, hear_known_crash);
    // All four are read once at the start ([`set`], the run's [`choice`]): a change takes effect
    // at the next start, as their notes say.
    for key in [BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY] {
        nvf_play::settings::set_applies_at_start(app, key);
    }
    set_disabled_status(app, BOUNCE_KEY, |w| refused_status(answer(Feature::Bounce), bounce_on(w)));
    set_note_now(app, BOUNCE_KEY, |w| refused_note(answer(Feature::Bounce), bounce_on(w)));
    add_setting(
        app,
        Setting {
            key: OUTDOORS_KEY,
            group,
            label: "Bounce light outdoors",
            note: OUTDOORS_NOTE,
            switches: SWITCHES,
            get: |w| w.resource::<Graphics>().rt_bounce_outdoors,
            set: |w, on| w.resource_mut::<Graphics>().rt_bounce_outdoors = on,
            slider: None,
        },
    );
    set_disabled_status(app, OUTDOORS_KEY, |w| refused_status(child_heard(Feature::Outdoors), outdoors_on(w)));
    set_note_now(app, OUTDOORS_KEY, |w| refused_note(child_heard(Feature::Outdoors), outdoors_on(w)));
    add_choice_list(
        app,
        Setting { key: LOOK_KEY, group, label: "Bounce light look", note: LOOK_NOTE, switches: SWITCHES, get: |_| false, set: |_, _| {}, slider: None },
        ChoiceList { names: |_| look_names(), chosen: look_chosen, pick: take_look, save: look_chosen, load: take_look, ask_keep: false },
    );
    set_disabled_status(app, LOOK_KEY, |w| refused_status(answer(Feature::Bounce), look_on(w)));
    set_note_now(app, LOOK_KEY, |w| refused_note(answer(Feature::Bounce), look_on(w)));
    add_setting(
        app,
        Setting {
            key: LAMP_SHADOWS_KEY,
            group,
            label: "Ray-traced lamp shadows (experimental)",
            note: LAMP_SHADOWS_NOTE,
            switches: SWITCHES,
            get: |w| w.resource::<Graphics>().rt_lamp_shadows,
            set: |w, on| w.resource_mut::<Graphics>().rt_lamp_shadows = on,
            slider: None,
        },
    );
    set_disabled_status(app, LAMP_SHADOWS_KEY, |w| refused_status(child_heard(Feature::Effects), lamp_shadows_on(w)));
    set_note_now(app, LAMP_SHADOWS_KEY, |w| refused_note(child_heard(Feature::Effects), lamp_shadows_on(w)));
}

fn look_names() -> Vec<String> {
    Look::ALL.iter().map(|l| l.name().to_string()).collect()
}

fn look_chosen(w: &World) -> String {
    w.resource::<Graphics>().rt_bounce_look.name().to_string()
}

/// The look `text` names (any case; an older slider's number as the nearest choice).
fn take_look(w: &mut World, text: &str) -> bool {
    match nvf_play::settings::choice_of(text, &look_names(), |v| nvf_play::settings::choice_index(v, Look::ALL.len())) {
        Some(i) => {
            w.resource_mut::<Graphics>().rt_bounce_look = Look::ALL[i];
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::Preset;

    /// The launchers' values of 2026-11-28 (`2 Pronounced.bat`, `3 Softer.bat`), written out again
    /// here: the table must keep them exactly.
    #[test]
    fn the_looks_are_the_tested_launchers_values() {
        let pronounced = Look::Pronounced.preset().expect("a preset");
        assert_eq!(
            (pronounced.share, pronounced.least, pronounced.pull, pronounced.direction),
            (0.95, 0.8, 0.15, 0.0),
            "FIT_SHARE 0.95, FIT_LEAST 0.8, FIT_PULL 0.15, DIRECTION 0"
        );
        assert!(pronounced.contact && pronounced.half, "CONTACT=1, CONTACT_PATH=half");
        assert_eq!((pronounced.strength, pronounced.spread, pronounced.range, pronounced.pairs), (0.63, 23.0, 47.0, 2.0), "CONTACT_STRENGTH 0.63, SPREAD 23, RANGE 47, PAIRS 2");
        assert_eq!(pronounced.gain, 1.4, "LIVE_GAIN 1.4");
        let softer = Look::Softer.preset().expect("a preset");
        assert_eq!((softer.share, softer.least, softer.pull, softer.direction), (0.93, 0.72, 0.25, 0.16), "FIT_SHARE 0.93, FIT_LEAST 0.72, FIT_PULL 0.25, DIRECTION 0.16");
        assert!(softer.contact && softer.half, "CONTACT=1, CONTACT_PATH=half");
        assert_eq!((softer.strength, softer.spread, softer.range, softer.pairs), (0.52, 23.0, 44.0, 1.0), "CONTACT_STRENGTH 0.52, SPREAD 23, RANGE 44, PAIRS 1");
        assert_eq!(softer.gain, 1.0, "no LIVE_GAIN: the bounce as it is");
        assert_eq!(Look::Faithful.preset(), None, "Faithful sets nothing");
        // Each value within its aid's range, so an aid of the same value reads the same.
        for (_, t, p) in LOOKS {
            if let Some(t) = t {
                assert_eq!(with_aids(t, |_| None, |_, d, r| if r.contains(&d) { d } else { f32::NAN }), t);
            }
            assert_eq!(physical_with(p, |_, d, r| if r.contains(&d) { d } else { f32::NAN }), p);
        }
    }

    /// #8367: the rows the known-crash rule greys and its key are the ones the launcher hints on
    /// (nvf_settings_layout `known_crash`), so neither can drift from the other.
    #[test]
    fn the_known_crash_rows_are_the_launchers() {
        use nvf_play::settings_layout::known_crash;
        assert_eq!([BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY], known_crash::ROWS);
        assert_eq!(crate::rtgi_volume::KNOWN_CRASH_KEY, known_crash::KEY);
        // The rule's answer greys a row while it is off.
        assert!(refused_status(Answer::KnownCrash, false).is_some());
    }

    /// The table's two columns, every look in it once, in the row's order.
    #[test]
    fn the_looks_table_has_both_columns() {
        assert_eq!(LOOKS.map(|(l, ..)| l), Look::ALL);
        assert_eq!(LOOKS.map(|(_, t, _)| t.is_some()), [false, true, true], "Faithful has no display values");
        assert_eq!(LOOKS.map(|(.., p)| p.gain), [1.0, 2.0, 4.0], "the physical gains [design]");
        assert_eq!(LOOKS.map(|(.., p)| p.floor), [0.1; 3], "the floor the same in all three");
        for (l, t, p) in LOOKS {
            assert_eq!((l.preset(), l.physical()), (t, p), "{l:?}");
        }
    }

    /// The physical column per look, with no aid set and with each aid set (the aid wins).
    #[test]
    fn the_physical_look_takes_the_look_unless_its_aid_is_set() {
        let none: fn(&str, f32, std::ops::RangeInclusive<f32>) -> f32 = |_, d, _| d;
        let gain: fn(&str, f32, std::ops::RangeInclusive<f32>) -> f32 = |n, d, _| if n == PHYSICAL_GAIN_AID { 6.0 } else { d };
        let floor: fn(&str, f32, std::ops::RangeInclusive<f32>) -> f32 = |n, d, _| if n == PHYSICAL_FLOOR_AID { 0.3 } else { d };
        for (look, g) in [(Look::Faithful, 1.0), (Look::Softer, 2.0), (Look::Pronounced, 4.0)] {
            assert_eq!(physical_with(look.physical(), none), PhysicalLook { gain: g, floor: 0.1 }, "{look:?}");
            assert_eq!(physical_with(look.physical(), gain), PhysicalLook { gain: 6.0, floor: 0.1 }, "{look:?}: the gain aid wins");
            assert_eq!(physical_with(look.physical(), floor), PhysicalLook { gain: g, floor: 0.3 }, "{look:?}: the floor aid wins");
        }
        // The run's line, as the smoke test reads it.
        let p = physical_with(Look::Pronounced.physical(), none);
        assert_eq!(physical_words(Look::Pronounced, p, false, false), "rtgi: under Physical lighting the bounce's gain is 4.00 (look Pronounced), floor 0.10");
        let p = physical_with(Look::Softer.physical(), gain);
        assert_eq!(
            physical_words(Look::Softer, p, true, false),
            "rtgi: under Physical lighting the bounce's gain is 6.00 (test aid NVF_PLAY_DEBUG_RTGI_PHYSICAL_GAIN), floor 0.10"
        );
        let p = physical_with(Look::Faithful.physical(), floor);
        assert_eq!(
            physical_words(Look::Faithful, p, false, true),
            "rtgi: under Physical lighting the bounce's gain is 1.00 (look Faithful), floor 0.30 (test aid NVF_PLAY_DEBUG_RTGI_PHYSICAL_FLOOR)"
        );
    }

    /// The variables of a run that has these set, and no other.
    fn vars<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| set.iter().find(|(n, _)| *n == name).map(|(_, v)| (*v).to_string())
    }

    /// #7082's room scales and knee of the variables given: the defaults (1 and [`KEPT_SCALE`], no
    /// knee); each aid wins where set, within its bounds, both ends taken; anything else (out of
    /// range, no number, not finite) keeps the default. The line is said only where an aid is set.
    #[test]
    fn the_look_aids_take_their_defaults_bounds_and_overrides() {
        assert_eq!(KEPT_SCALE, 0.5, "decided from stills, 13 Dec 2026 (#7082)");
        assert_eq!(room_scales_with(vars(&[])), (1.0, KEPT_SCALE));
        assert_eq!(knee_with(vars(&[])), None);
        assert_eq!(room_scales_words((1.0, KEPT_SCALE), vars(&[])), None);
        // Set, they win over the defaults; the other keeps its own.
        assert_eq!(room_scales_with(vars(&[(KEPT_SCALE_AID, "1")])), (1.0, 1.0), "the aid at 1: the light as fitted");
        assert_eq!(room_scales_with(vars(&[(KEPT_SCALE_AID, " 0.25 ")])), (1.0, 0.25));
        assert_eq!(room_scales_with(vars(&[(BOUNCE_SCALE_AID, "2.5")])), (2.5, KEPT_SCALE));
        assert_eq!(room_scales_with(vars(&[(BOUNCE_SCALE_AID, "0"), (KEPT_SCALE_AID, "0")])), (0.0, 0.0));
        assert_eq!(knee_with(vars(&[(KNEE_AID, "4")])), Some(4.0));
        // Bounds: both ends taken, past them or no finite number the default.
        let kept = |t: &str| room_scales_with(vars(&[(KEPT_SCALE_AID, t)])).1;
        let bounce = |t: &str| room_scales_with(vars(&[(BOUNCE_SCALE_AID, t)])).0;
        let knee = |t: &str| knee_with(vars(&[(KNEE_AID, t)]));
        assert_eq!(["0", "1", "1.01", "-0.1", "half", "NaN", "inf", ""].map(kept), [0.0, 1.0, KEPT_SCALE, KEPT_SCALE, KEPT_SCALE, KEPT_SCALE, KEPT_SCALE, KEPT_SCALE]);
        assert_eq!(["0", "4", "4.01", "-1", "x", "NaN", "-inf"].map(bounce), [0.0, 4.0, 1.0, 1.0, 1.0, 1.0, 1.0]);
        assert_eq!(["0.0625", "16", "0.06", "16.5", "0", "x", "NaN", "inf"].map(knee), [0.0625, 16.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0].map(Some), "a set knee is never none");
        assert_eq!(nvf_rtgi::MOST_KNEE.recip(), 0.0625);
        // The line, where either aid is set.
        let words = room_scales_words((1.0, 1.0), vars(&[(KEPT_SCALE_AID, "1")])).expect("said where set");
        assert_eq!(words, "rtgi: test aids after the fit: a room's bounce x 1.000 (NVF_PLAY_DEBUG_RTGI_BOUNCE_SCALE), its kept ambient b x 1.000 (NVF_PLAY_DEBUG_RTGI_KEPT_SCALE; the default 0.500); the room's mean is not kept");
        assert!(room_scales_words((0.5, KEPT_SCALE), vars(&[(BOUNCE_SCALE_AID, "0.5")])).is_some());
    }

    /// Under Physical lighting the row's look sets no display values: no contact rays (so the RT
    /// effects are not started for them), no fit, no spill, the Pip-Boy bounce at 1. The look aid
    /// still decides where it is set, in either lighting.
    #[test]
    fn under_physical_the_look_asks_for_no_contact() {
        for look in Look::ALL {
            assert_eq!(base_of(None, look, true), None, "{look:?}");
            assert!(!effects_wanted_of(false, true, base_of(None, look, true)), "{look:?}: no RT effects for the look alone");
            assert!(!effects_wanted_of(true, true, base_of(None, look, true)), "{look:?}: the lamp shadows row, kept on while greyed, does not ask either");
            assert!(effects_wanted_of(true, false, base_of(None, look, false)), "{look:?}: the lamp shadows row asks without Physical lighting");
            // The Pip-Boy light's bounce as live.rs takes it: the look's gain, else 1.
            assert_eq!(base_of(None, look, true).map_or(1.0, |t| t.gain), 1.0, "{look:?}: the Pip-Boy bounce not scaled twice");
        }
        for look in [Look::Softer, Look::Pronounced] {
            assert_eq!(base_of(None, look, false), look.preset(), "{look:?}: the display look");
            assert!(effects_wanted_of(false, false, base_of(None, look, false)), "{look:?}: its contact rays");
        }
        assert_eq!(base_of(None, Look::Faithful, false), None);
        for physical in [false, true] {
            assert_eq!(base_of(Some("pronounced"), Look::Faithful, physical), Some(AID_BASE), "the aid, as before");
            assert_eq!(base_of(Some("0"), Look::Pronounced, physical), None, "the aid set to anything else: faithful");
            assert!(!effects_wanted_of(false, physical, base_of(Some("pronounced"), Look::Faithful, physical)), "the aid's base has no contact rays");
        }
    }

    /// No preset turns anything ray-traced on: the bounce light, its outdoors part, its look, the
    /// lamp shadows (the outdoors row is opt-in: owner decision 2026-12-11 on #4992).
    #[test]
    fn every_preset_keeps_the_rows_off() {
        for p in [Preset::Vanilla, Preset::Enhanced] {
            let g = Graphics::preset(p);
            let c = Choice::of(&g);
            assert!(!c.bounce && !c.lamp_shadows && c.look == Look::Faithful, "{p:?}");
            assert!(!c.outdoors, "{p:?}: the outdoors row off, opt-in");
            assert!(!c.any(), "{p:?}");
            assert_eq!(c, Choice::default(), "{p:?}");
            for key in [BOUNCE_KEY, OUTDOORS_KEY, LAMP_SHADOWS_KEY] {
                assert_eq!(Graphics::preset(p).switch(key).map(|b| *b), Some(false), "{p:?} {key}");
            }
        }
        // The quality presets set none of them.
        for (_, row, _) in crate::quality::OWN {
            assert!(![BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY].contains(&row));
        }
        for m in crate::quality::MAPPED {
            assert!(![BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY].contains(&m.row));
        }
        // And the effects' arm follows the rows alone where no aid is set.
        assert!(!Choice::default().lamp_shadows && Look::Faithful.preset().is_none());
    }

    #[test]
    fn the_command_line_names_each_row() {
        // The bounce light named alone leaves the outdoors row off (opt-in: owner decision
        // 2026-12-11 on #4992).
        let g = Graphics::only(&["rt-bounce-light".into(), "rt-bounce-look-pronounced".into(), "rt-lamp-shadows".into()]).expect("keys");
        assert_eq!(Choice::of(&g), Choice { bounce: true, outdoors: false, look: Look::Pronounced, lamp_shadows: true });
        assert!(!g.describe().contains("bounce light outdoors"), "{}", g.describe());
        let g = Graphics::only(&["rt-bounce-light".into(), "rt-bounce-light-outdoors".into()]).expect("keys");
        assert_eq!(Choice::of(&g), Choice { bounce: true, outdoors: true, look: Look::Faithful, lamp_shadows: false }, "named, the outdoors row on");
        assert!(g.describe().contains("ray-traced bounce light outdoors"), "{}", g.describe());
        // The older word for off is still taken, and changes nothing.
        let g = Graphics::only(&["rt-bounce-light".into(), "no-rt-bounce-light-outdoors".into(), "rt-bounce-look-pronounced".into(), "rt-bounce-look-softer".into()]).expect("keys");
        assert_eq!(Choice::of(&g), Choice { bounce: true, outdoors: false, look: Look::Softer, lamp_shadows: false }, "the last look named wins");
        assert!(g.describe().contains("ray-traced bounce light") && g.describe().contains("softer bounce light look"));
        // No play: the command line's alone.
        assert_eq!(decide(&g, None), Choice::of(&g));
    }

    /// The start line and the contact rays' line name the look only with the bounce light on, and
    /// the look in use.
    #[test]
    fn the_lines_name_the_look_in_use() {
        let c = |bounce, outdoors, look, lamp_shadows| Choice { bounce, outdoors, look, lamp_shadows };
        assert_eq!(c(false, true, Look::Softer, false).words(), "off", "a look left on without the bounce light runs nothing");
        assert_eq!(c(false, true, Look::Pronounced, true).words(), "off", "nor the lamp shadows");
        assert_eq!(c(true, true, Look::Faithful, false).words(), "bounce light on, look Faithful, lamp shadows off");
        assert_eq!(c(true, false, Look::Softer, true).words(), "bounce light on (indoors only), look Softer, lamp shadows on");
        assert_eq!(contact_look_word_of(false, Look::Softer), "softer");
        assert_eq!(contact_look_word_of(false, Look::Pronounced), "pronounced");
        for look in Look::ALL {
            assert_eq!(contact_look_word_of(true, look), "pronounced", "{look:?}: the look aid's base");
        }
        // The graphics line: the look only with the bounce light.
        let mut g = Graphics::preset(Preset::Vanilla);
        g.rt_bounce_look = Look::Softer;
        assert!(!g.describe().contains("bounce light look"), "{}", g.describe());
        g.rt_lamp_shadows = true;
        assert!(!g.describe().contains("lamp shadows"), "{}", g.describe());
        g.rt_bounce_light = true;
        assert!(g.describe().contains("softer bounce light look") && g.describe().contains("ray-traced lamp shadows"), "{}", g.describe());
    }

    #[test]
    fn indoor_contact_ao_parses_the_developer_override() {
        use nvf_assets::nif_material::ContactAo::{Darker, Replace, Stack};
        for (value, expected) in [(None, Darker), (Some("replace"), Replace), (Some("darker"), Darker), (Some("stack"), Stack), (Some("unknown"), Darker)] {
            let actual = contact_ao(|key| {
                assert_eq!(key, CONTACT_AO_AID);
                value.map(str::to_owned)
            });
            assert_eq!(actual.name(), expected.name());
        }
    }

    #[test]
    fn an_aid_that_is_set_wins() {
        assert!(aid_or(Some("1".into()), "1", false));
        assert!(!aid_or(Some("0".into()), "1", true), "an aid set to anything else is off");
        assert!(aid_or(None, "1", true) && !aid_or(None, "1", false), "no aid: the row");
        // The look's values: each aid set wins; the rest are the base's.
        let base = Look::Pronounced.preset().unwrap();
        let var: fn(&str) -> Option<String> = |n| (n == CONTACT_AID).then(|| "0".to_string());
        let bounded: fn(&str, f32, std::ops::RangeInclusive<f32>) -> f32 = |n, d, _| if n == STRENGTH_AID { 0.2 } else { d };
        let t = with_aids(base, var, bounded);
        assert_eq!((t.contact, t.strength, t.share, t.half), (false, 0.2, base.share, true));
    }

    /// The look's contact rays without the lamp shadows row: the RT effects' hard arm with its
    /// mode off, so no lamp is taken from ALC (rt_shadows.rs).
    #[test]
    fn the_look_alone_runs_the_effects_without_lamp_shadows() {
        use crate::rt_shadows::{slots_acting, start_mode_of, Mode};
        assert_eq!(start_mode_of(true, false), Mode::Hard, "the aid: as before");
        assert_eq!(start_mode_of(false, true), Mode::Hard, "the lamp shadows row");
        assert_eq!(start_mode_of(false, false), Mode::Off, "the contact rays alone");
        assert!(!slots_acting(Mode::Off, true), "ALC keeps every lamp");
    }

    /// A row that needs the bounce light goes by its own answer where its feature was asked, else
    /// by the bounce light's refusal (#8342): the bounce row on but refused, a child off and never
    /// asked is greyed with the same reason, not left live.
    #[test]
    fn a_child_row_takes_the_bounce_lights_refusal() {
        let refusals = [Answer::NoRayTracing, Answer::Short, Answer::KnownCrash];
        for bounce in refusals {
            assert_eq!(child_answer(Answer::Unknown, bounce), bounce, "never asked: the parent's refusal");
            assert_eq!(status_of(child_answer(Answer::Unknown, bounce)), status_of(bounce));
            for own in [Answer::Admitted, Answer::NoRayTracing, Answer::Short, Answer::KnownCrash] {
                assert_eq!(child_answer(own, bounce), own, "its own answer heard");
            }
        }
        for bounce in [Answer::Unknown, Answer::Admitted] {
            for own in [Answer::Unknown, Answer::Admitted, Answer::Short] {
                assert_eq!(child_answer(own, bounce), own, "nothing refused above it");
            }
        }
    }

    #[test]
    fn a_refusal_greys_with_its_reason() {
        assert_eq!(status_of(Answer::Unknown), None, "not known: live");
        assert_eq!(status_of(Answer::Admitted), None);
        assert_eq!(status_of(Answer::of_result(&Err::<(), _>("no"), false)), Some("No ray tracing on this GPU"));
        assert_eq!(status_of(Answer::of_result(&Err::<(), _>("no"), true)), Some("Not supported on this GPU"));
        assert_eq!(Answer::of_result(&Ok::<(), ()>(()), false), Answer::Admitted);
        assert_eq!(status_of(Answer::KnownCrash), Some("Off on this graphics driver (known crash)"), "#8069: the driver, not the GPU");
        for a in [Answer::Unknown, Answer::Admitted, Answer::NoRayTracing, Answer::Short, Answer::KnownCrash] {
            assert_eq!(Answer::of(a as u8), a);
        }
    }

    /// Tests that set the run's device answers ([`heard`], kept for the process) or read rows they
    /// grey, one at a time.
    static ANSWERS_HELD: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A refused row greys only while it is off; while on it stays live with the reason in its
    /// note, so it can be turned off and then not on again.
    #[test]
    fn a_refused_row_can_always_be_turned_off() {
        for a in [Answer::NoRayTracing, Answer::Short, Answer::KnownCrash] {
            assert_eq!(refused_status(a, false), status_of(a), "{a:?}: off, greyed with the reason");
            assert_eq!(refused_status(a, true), None, "{a:?}: on, live");
            let note = refused_note(a, true).expect("a note while on");
            assert!(note.starts_with(status_of(a).unwrap()) && note.len() <= nvf_play::settings::NOTE_BUDGET, "{note}");
            if a != Answer::KnownCrash {
                assert_eq!(refused_note(a, false), None, "{a:?}: off, the row's own note");
            }
        }
        for a in [Answer::Unknown, Answer::Admitted] {
            for on in [false, true] {
                assert_eq!((refused_status(a, on), refused_note(a, on)), (None, None), "{a:?} on {on}");
            }
        }
        assert_eq!(refused_note(Answer::NoRayTracing, true).as_deref(), Some("No ray tracing on this GPU, so this does nothing. It can be turned off, not on again."));
        assert_eq!(
            refused_note(Answer::KnownCrash, true).as_deref(),
            Some("Off on this graphics driver (known crash), so this does nothing. At your own risk, rt-ignore-known-crash=1 under [Settings] in NVForever.ini allows it from the next start."),
            "#8069: no \"not on again\": the player's key admits it at the next start"
        );

        // The page on a GPU without ray queries, every row stored on.
        let _held = ANSWERS_HELD.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = App::new();
        let mut g = Graphics::preset(Preset::Vanilla);
        (g.rt_bounce_light, g.rt_bounce_outdoors, g.rt_bounce_look, g.rt_lamp_shadows) = (true, true, Look::Pronounced, true);
        app.insert_resource(g);
        add_rows(&mut app, "Graphics");
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::NoRayTracing);
        }
        let world = app.world_mut();
        let row = |w: &World, key: &str| w.resource::<nvf_play::settings::Settings>().index(key).expect(key);
        let status = |w: &World, key: &str| w.resource::<nvf_play::settings::Settings>().disabled_status(w, row(w, key));
        let note = |w: &World, key: &str| w.resource::<nvf_play::settings::Settings>().note_now(w, row(w, key));
        for key in [BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY] {
            assert_eq!(status(world, key), None, "{key}: on, so live");
            assert!(note(world, key).is_some_and(|n| n.starts_with("No ray tracing on this GPU")), "{key}: the reason in the note");
        }
        // Each turned off, then greyed: it cannot be turned on again on this GPU.
        for key in [OUTDOORS_KEY, LAMP_SHADOWS_KEY, BOUNCE_KEY] {
            let i = row(world, key);
            assert_eq!(nvf_play::settings::flip(world, i), Some(false), "{key}: turned off");
            assert_eq!(status(world, key), Some("No ray tracing on this GPU"), "{key}: off, greyed");
            assert_eq!(note(world, key), None, "{key}: its own note");
            assert_eq!(nvf_play::settings::flip(world, i), None, "{key}: not on again");
        }
        let i = row(world, LOOK_KEY);
        // The bounce light turned off while refused settled the look with it (`set_bounce`), so
        // it is not left on behind the shared rule's greying: Faithful, and with the bounce light
        // on again (as stored) greyed with the reason. (A look turned back by the player while the
        // bounce light is on: a_known_crash_keeps_the_stored_rows_and_says_why.)
        assert_eq!(world.resource::<Graphics>().rt_bounce_look, Look::Faithful, "the look settled with the bounce light");
        world.resource_mut::<Graphics>().rt_bounce_light = true;
        assert_eq!(status(world, LOOK_KEY), Some("No ray tracing on this GPU"));
        assert!(!nvf_play::settings::pick(world, i, "Pronounced"), "not past Faithful again");
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::Unknown);
        }
    }

    /// #8069: on an adapter the known-crash rule refuses (the bounce light's, the window's and the
    /// RT effects' answers), every row a player stored on keeps its value and stays live with the
    /// reason in its note; each can be turned off in either order, the bounce light first (which
    /// settles the rows that need it, `set_bounce`) or last, and none can be turned on again.
    /// Admitted, turning the bounce light off leaves the other rows as stored, as before.
    #[test]
    fn a_known_crash_keeps_the_stored_rows_and_says_why() {
        let _held = ANSWERS_HELD.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = App::new();
        app.insert_resource(Graphics::preset(Preset::Vanilla));
        add_rows(&mut app, "Graphics");
        let world = app.world_mut();
        let all_on = |w: &mut World| {
            let mut g = w.resource_mut::<Graphics>();
            g.rt_bounce_light = true;
            g.rt_bounce_outdoors = true;
            g.rt_bounce_look = Look::Pronounced;
            g.rt_lamp_shadows = true;
        };
        let stored = |w: &World| {
            let g = w.resource::<Graphics>();
            (g.rt_bounce_light, g.rt_bounce_outdoors, g.rt_bounce_look, g.rt_lamp_shadows)
        };
        let row = |w: &World, key: &str| w.resource::<nvf_play::settings::Settings>().index(key).expect(key);
        let status = |w: &World, key: &str| w.resource::<nvf_play::settings::Settings>().disabled_status(w, row(w, key));
        let note = |w: &World, key: &str| w.resource::<nvf_play::settings::Settings>().note_now(w, row(w, key));
        let why = "Off on this graphics driver (known crash)";
        let children = [OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY];

        // Admitted: the bounce light off leaves the rest as stored (greyed by the shared rule).
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::Admitted);
        }
        all_on(world);
        let i = row(world, BOUNCE_KEY);
        assert_eq!(nvf_play::settings::flip(world, i), Some(false));
        assert_eq!(stored(world), (false, true, Look::Pronounced, true), "admitted: nothing settled");

        // Refused by the rule, every row stored on: kept, live, the reason in each note.
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::KnownCrash);
        }
        all_on(world);
        for key in [BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY] {
            assert_eq!(status(world, key), None, "{key}: stored on, so live");
            assert!(note(world, key).is_some_and(|n| n.starts_with(why)), "{key}: the reason in the note");
        }
        assert_eq!(stored(world), (true, true, Look::Pronounced, true), "the stored values are kept");

        // Top-down: the bounce light off first settles the rest; every row then greys with the
        // reason, and none takes an edit back on.
        let i = row(world, BOUNCE_KEY);
        assert_eq!(nvf_play::settings::flip(world, i), Some(false), "the bounce light turned off");
        assert_eq!(stored(world), (false, false, Look::Faithful, false), "the rows that need it settled");
        for key in [BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY] {
            assert_eq!(status(world, key), Some(why), "{key}: off, greyed with the reason");
            assert!(note(world, key).is_some_and(|n| n.contains(crate::rtgi_volume::KNOWN_CRASH_KEY)), "{key}: the note names the player's key");
        }
        for key in [BOUNCE_KEY, OUTDOORS_KEY, LAMP_SHADOWS_KEY] {
            let i = row(world, key);
            assert_eq!(nvf_play::settings::flip(world, i), None, "{key}: not on again");
        }
        let look = row(world, LOOK_KEY);
        assert!(!nvf_play::settings::pick(world, look, "Pronounced"), "the look not past Faithful again");

        // Bottom-up: each row that needs the bounce light turned off (the look back to Faithful)
        // while it is still on, then the bounce light; each greys with the reason as it goes.
        all_on(world);
        for key in [OUTDOORS_KEY, LAMP_SHADOWS_KEY] {
            let i = row(world, key);
            assert_eq!(nvf_play::settings::flip(world, i), Some(false), "{key}: turned off");
            assert_eq!(status(world, key), Some(why), "{key}: off, greyed with the reason");
        }
        assert!(nvf_play::settings::pick(world, look, "Faithful"), "the look back to Faithful");
        assert_eq!(status(world, LOOK_KEY), Some(why));
        let i = row(world, BOUNCE_KEY);
        assert_eq!(nvf_play::settings::flip(world, i), Some(false), "the bounce light turned off last");
        assert_eq!(stored(world), (false, false, Look::Faithful, false));
        for key in children {
            assert_eq!(status(world, key), Some(why), "{key}: greyed with the reason, not the shared rule's");
        }
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::Unknown);
        }
    }

    /// #8069: the start's answer ([`hear_known_crash`]) refuses the rows only where the rule names
    /// the adapter and the device has ray queries; overridden by the developer aid or the player's
    /// key, or without ray queries (the features say no ray tracing when they start), nothing is
    /// heard at the start, so the rows are not greyed for the rule.
    #[test]
    fn the_known_crash_is_heard_at_the_start_only_where_the_rule_names_the_adapter() {
        use crate::rtgi_volume::{rule_of, DriverRule, AMD};
        use wgpu::DeviceType::{DiscreteGpu, IntegratedGpu};
        // The 780M on Windows (not under Wine), by the aid and the player's key.
        let the_780m = |aid, key| rule_of(AMD, IntegratedGpu, true, false, aid, key);
        assert!(known_crash_at_start(the_780m(false, false), true));
        assert!(!known_crash_at_start(the_780m(false, false), false), "no ray queries: no ray tracing, as before");
        assert!(!known_crash_at_start(the_780m(true, false), true), "the aid admits it");
        assert!(!known_crash_at_start(the_780m(false, true), true), "the player's key admits it");
        assert!(!known_crash_at_start(rule_of(AMD, DiscreteGpu, true, false, false, false), true), "an adapter the rule does not name");
        assert!(!known_crash_at_start(DriverRule::Clear, true));
    }

    /// #8069, the player's override (15 Dec 2026): a row the known-crash rule greys names the file
    /// key that admits the adapter anyway from the next start, at the player's own risk, within
    /// the notes' budget (no command-line switch in it); while on, the row gets its own note
    /// ([`KNOWN_CRASH_ON_NOTE`], a_known_crash_row_stored_on_names_the_players_key); other refusals
    /// keep the row's own note while off. With the key set the rule is not heard at the start
    /// ([`known_crash_at_start`]), so the rows are not greyed for it, whatever they store.
    #[test]
    fn a_known_crash_note_names_the_players_key() {
        let key = crate::rtgi_volume::KNOWN_CRASH_KEY;
        let note = refused_note(Answer::KnownCrash, false).expect("a greyed row's note");
        assert_eq!(
            note,
            "Off for a known crash on this graphics driver. At your own risk (the game may crash), rt-ignore-known-crash=1 under [Settings] in NVForever.ini allows it from the next start."
        );
        assert!(note.contains(&format!("{key}=1")) && note.contains("NVForever.ini") && note.contains("own risk"), "{note}");
        assert_eq!(nvf_play::settings::note_over_budget(&note), None, "{note}");
        assert!(refused_note(Answer::KnownCrash, true).is_some_and(|n| n.starts_with("Off on this graphics driver (known crash)")), "on: the refusal's note");
        for a in [Answer::NoRayTracing, Answer::Short, Answer::Unknown, Answer::Admitted] {
            assert!(refused_note(a, false).is_none_or(|n| !n.contains(key)), "{a:?}: the key named only for the rule");
        }

        // The page at the start on the 780M under Windows, the key not set (`hear_at_start`, as
        // `hear_known_crash` asks it): every row off greys with the reason and names the key.
        use crate::rtgi_volume::{rule_of, AMD};
        use wgpu::DeviceType::IntegratedGpu;
        let _held = ANSWERS_HELD.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = App::new();
        app.insert_resource(Graphics::preset(Preset::Vanilla));
        add_rows(&mut app, "Graphics");
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::Unknown);
        }
        // No ray queries: what every feature's own check says, heard at the start (#8342).
        let line = hear_at_start(rule_of(AMD, IntegratedGpu, true, false, false, false), false).expect("the no-ray-queries line");
        assert!(line.contains("no ray queries") && line.contains("greyed"), "{line}");
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            assert_eq!(answer(f), Answer::NoRayTracing, "{f:?}: no ray queries, heard at the start");
        }
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::Unknown);
        }
        let line = hear_at_start(rule_of(AMD, IntegratedGpu, true, false, false, false), true).expect("the refusal's line");
        assert!(line.contains("#8069") && line.contains("greyed"), "{line}");
        let world = app.world_mut();
        let settings = world.resource::<nvf_play::settings::Settings>();
        for k in [BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY] {
            let i = settings.index(k).expect(k);
            assert_eq!(settings.disabled_status(world, i), Some("Off on this graphics driver (known crash)"), "{k}: greyed");
            assert_eq!(settings.note_now(world, i).as_deref(), Some(note.as_str()), "{k}: the note names the key");
        }
        // The same start with the player's key set: nothing is heard, so the rows stay as not
        // asked, live and with their own notes, and the line says the key admitted the adapter.
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::Unknown);
        }
        let line = hear_at_start(rule_of(AMD, IntegratedGpu, true, false, false, true), true).expect("the key's line");
        assert!(line.contains(key) && line.contains("not greyed"), "{line}");
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            assert_eq!(answer(f), Answer::Unknown, "{f:?}: nothing heard with the key set");
        }
        let settings = world.resource::<nvf_play::settings::Settings>();
        for k in [BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY] {
            let i = settings.index(k).expect(k);
            assert_ne!(settings.disabled_status(world, i), Some("Off on this graphics driver (known crash)"), "{k}: not greyed for the rule");
            assert!(settings.note_now(world, i).is_none_or(|n| !n.contains(key)), "{k}: its own note");
        }
    }

    /// #8069: a row stored on while the known-crash rule refuses it stays live, says it does
    /// nothing and names the player's key (no "not on again": the key admits it at the next start),
    /// within the notes' budget.
    #[test]
    fn a_known_crash_row_stored_on_names_the_players_key() {
        let key = crate::rtgi_volume::KNOWN_CRASH_KEY;
        let note = refused_note(Answer::KnownCrash, true).expect("a live row's note");
        assert!(note.starts_with("Off on this graphics driver (known crash), so this does nothing."), "{note}");
        assert!(note.contains(&format!("{key}=1")) && note.contains("NVForever.ini") && note.contains("own risk"), "{note}");
        assert!(!note.contains("not on again"), "{note}");
        assert_eq!(nvf_play::settings::note_over_budget(&note), None, "{note}");
        assert_ne!(Some(note), refused_note(Answer::KnownCrash, false), "on and off say it apart");
        assert_eq!(refused_status(Answer::KnownCrash, true), None, "on: live, so it can be turned off");
    }

    #[test]
    fn the_rows_register_with_their_notes_and_choices() {
        let _held = ANSWERS_HELD.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = App::new();
        app.insert_resource(Graphics::preset(Preset::Vanilla));
        add_rows(&mut app, "Graphics");
        // The Physical lighting row the shared rules name (settings.rs registers it in the game).
        add_setting(
            &mut app,
            Setting {
                key: "physical-pbr",
                group: "Graphics",
                label: "Physical lighting",
                note: "",
                switches: SWITCHES,
                get: |w| w.resource::<Graphics>().physical_pbr,
                set: |w, on| w.resource_mut::<Graphics>().physical_pbr = on,
                slider: None,
            },
        );
        let s = app.world().resource::<nvf_play::settings::Settings>();
        for (key, label, note) in [
            (BOUNCE_KEY, "Ray-traced bounce light", BOUNCE_NOTE),
            (OUTDOORS_KEY, "Bounce light outdoors", OUTDOORS_NOTE),
            (LOOK_KEY, "Bounce light look", LOOK_NOTE),
            (LAMP_SHADOWS_KEY, "Ray-traced lamp shadows (experimental)", LAMP_SHADOWS_NOTE),
        ] {
            let i = s.index(key).expect(key);
            let row = s.list()[i];
            assert_eq!((row.label, row.note, row.switches), (label, note, SWITCHES), "{key}");
            assert!(row.note.chars().count() <= 200 && row.note.len() <= nvf_play::settings::NOTE_BUDGET, "{key}: {} characters", row.note.len());
            assert!(!row.note.contains("--"), "{key}: no switch in the note");
            assert!(row.note.ends_with("Takes effect at the next start.") || row.note.contains("Takes effect at the next start. "), "{key}: read at the start, as the note says");
            assert!(s.applies_at_start(key), "{key}: marked as read at the start");
            // A switch but the look, which is a list.
            assert_eq!(s.choices(i).is_some(), key == LOOK_KEY, "{key}: a list only for the look");
        }
        // What the notes say holds in both lightings: the outdoors part is not made under
        // Physical lighting, which both notes say; the look's says what it does there.
        for note in [BOUNCE_NOTE, OUTDOORS_NOTE] {
            assert!(note.contains("not with Physical lighting yet") || note.contains("Not with Physical lighting yet"), "{note}");
        }
        assert!(LOOK_NOTE.contains("with Physical lighting they make the bounce stronger"));
        assert!(LAMP_SHADOWS_NOTE.contains("Actors do not cast them yet"));
        // The greying rules (nvf_settings_layout NEEDS, NEEDS_CHOICE) as the page reads them,
        // with no device answer in this run.
        for f in [Feature::Bounce, Feature::Outdoors, Feature::Effects] {
            heard(f, Answer::Unknown);
        }
        let status = |app: &App, key: &str| {
            let s = app.world().resource::<nvf_play::settings::Settings>();
            s.disabled_status(app.world(), s.index(key).unwrap())
        };
        let needs = Some("Needs Ray-traced bounce light.");
        let physical = Some("Not with Physical lighting yet.");
        // Every row off (a vanilla start): the three need the bounce light.
        assert_eq!(status(&app, BOUNCE_KEY), None);
        for key in [OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY] {
            assert_eq!(status(&app, key), needs, "{key}");
        }
        // The bounce light turned on from the page: all live, the outdoors row still off until
        // the player turns it on (opt-in: owner decision 2026-12-11 on #4992).
        let bounce = app.world().resource::<nvf_play::settings::Settings>().index(BOUNCE_KEY).unwrap();
        assert_eq!(nvf_play::settings::flip(app.world_mut(), bounce), Some(true), "the bounce light turned on");
        for key in [BOUNCE_KEY, OUTDOORS_KEY, LOOK_KEY, LAMP_SHADOWS_KEY] {
            assert_eq!(status(&app, key), None, "{key}");
        }
        assert!(!app.world().resource::<Graphics>().rt_bounce_outdoors, "the outdoors row left off");
        // Physical lighting on as well: the outdoors part and the lamp shadows greyed, the look
        // live (it sets the bounce's gain there).
        app.world_mut().resource_mut::<Graphics>().physical_pbr = true;
        assert_eq!((status(&app, BOUNCE_KEY), status(&app, LOOK_KEY)), (None, None));
        assert_eq!((status(&app, OUTDOORS_KEY), status(&app, LAMP_SHADOWS_KEY)), (physical, physical));
        // Both off again: the bounce light's need named first.
        app.world_mut().resource_mut::<Graphics>().rt_bounce_light = false;
        assert_eq!((status(&app, OUTDOORS_KEY), status(&app, LAMP_SHADOWS_KEY), status(&app, LOOK_KEY)), (needs, needs, needs));
        app.world_mut().resource_mut::<Graphics>().physical_pbr = false;
        let s = app.world().resource::<nvf_play::settings::Settings>();
        let i = s.index(LOOK_KEY).unwrap();
        let list = s.choices(i).expect("a list");
        assert_eq!((list.names)(app.world()), ["Faithful", "Softer", "Pronounced"]);
        assert_eq!((list.chosen)(app.world()), "Faithful", "Faithful in a vanilla start");
        assert!(take_look(app.world_mut(), " pronounced "));
        assert_eq!(app.world().resource::<Graphics>().rt_bounce_look, Look::Pronounced);
        assert!(!take_look(app.world_mut(), "dramatic"));
        assert_eq!(app.world().resource::<Graphics>().rt_bounce_look, Look::Pronounced, "a value not taken changes nothing");
    }
}
