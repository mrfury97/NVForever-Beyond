//! The bounce light of a probe volume on an interior's NIF surfaces (#3009,
//! docs/design/rtgi-volume.md) [design], an engineering choice, not the original game's, and a
//! home-grown one. What is here is the shader that reads a volume and what puts one on the GPU
//! for it. **Nothing in the game asks for one**: there is no setting, only the developer aid
//! `NVF_PLAY_DEBUG_RTGI_MADE=1` ([`made`]). Without a request no view has the bindings, no
//! pipeline reads them, and nothing is made, written, bound or dispatched.
//!
//! The parts, built the way the ambient occlusion's are (ssao_lighting.rs): bevy_pbr's view
//! component `NvfRtgiVolumeBindings` (vendored, engine/vendor/README.md), the NIF surfaces that
//! read it (nvf_assets nif_material.rs `reads_rtgi_volume`), rtgi_volume.wesl, and the hook in
//! the vendored `pbr_functions.wesl` under `NVF_RTGI_VOLUME`, which the run's light loop def
//! turns on (lights.rs; #6219).
//!
//! The way of a volume: the main world's [`RtgiRequest`], for one [`Place`]; what each extraction
//! makes of it ([`plan`], a pure function), asked of the device first ([`admit`]) and carried out
//! in [`gpu`], the only code that makes one of its GPU objects or changes the component. A request
//! of a volume solved on the GPU as a room is entered comes from [`entry`], behind its own aid.

use fnv_extender::traits::*;
use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::pbr::{NVF_RTGI_VIEW_BIND_GROUPS, NVF_RT_EFFECTS_VIEW_BIND_GROUPS, NVF_VIEW_BIND_GROUPS};
use bevy::prelude::*;
use bevy::render::render_resource::ShaderType;
use bevy::render::RenderApp;
use bevy::shader::Shader;
use nvf_rtgi::SolvedVolume;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

mod admit;
pub(crate) mod budget;
pub(crate) mod entry;
mod gpu;
mod made;
mod plan;
pub(crate) use gpu::{Held, RtgiGpu};
pub(crate) use admit::{DriverRule, Override, KNOWN_CRASH_AID, KNOWN_CRASH_KEY, KNOWN_CRASH_WHY};
#[cfg(test)]
pub(crate) use admit::{driver_rule as rule_of, AMD};

/// rtgi_volume.wesl, imported by the patched `apply_pbr_lighting` and by nvf_assets
/// nif_material.wesl as `nvforever::rtgi_volume`.
const SHADER: Handle<Shader> = uuid_handle!("3c0a7e14-91d2-4d86-b2f5-07c6ea51d9b4");

/// The fullest view key with a volume, the light volume's arrays bound (admit.rs `view_key`):
/// the RT effects' admission adds its bindings to it (rt_shadows/admit.rs).
pub(crate) fn admit_view_key() -> bevy::pbr::MeshPipelineViewLayoutKey {
    admit::view_key(true)
}

/// Whether lights.rs has put the hook into `pbr_functions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookState {
    /// Bevy's `pbr_functions` has not loaded yet.
    Pending,
    Installed,
    /// The source was not as expected: no view may get a volume.
    Failed,
}

static HOOK_STATE: AtomicU8 = AtomicU8::new(HookState::Pending as u8);

/// Record what became of the hook (lights.rs `patch_display_sum`).
pub(crate) fn set_hook_state(state: HookState) {
    HOOK_STATE.store(state as u8, Ordering::Relaxed);
}

/// What became of the hook; a volume may be bound only once it is in place.
pub(crate) fn hook_state() -> HookState {
    match HOOK_STATE.load(Ordering::Relaxed) {
        0 => HookState::Pending,
        1 => HookState::Installed,
        _ => HookState::Failed,
    }
}

/// A visit of an interior, or of the exterior (the window's, [`exterior_place`]): what a volume is
/// for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// The interior cell's FormID; outdoors the worldspace's, which no cell has [design]: the two
    /// kinds of visit never meet.
    pub(crate) cell: u32,
    /// `Streamer::travels`: a travel into the same cell is another visit.
    pub(crate) travels: u64,
    /// The running game's instance, another after a load; none before the scripts run.
    pub(crate) game: Option<u64>,
}

/// The running game's instance (`Place::game`).
fn game_of(script: Option<&nvf_play::script::ScriptState>) -> Option<u64> {
    script.and_then(|s| s.rt.as_ref()).map(|rt| rt.game.image_space_sync_token().0)
}

/// Where the player is; none outdoors.
pub(crate) fn place(streamer: Option<&crate::world::Streamer>, script: Option<&nvf_play::script::ScriptState>) -> Option<Place> {
    let streamer = streamer?;
    Some(Place { cell: streamer.interior?, travels: streamer.travels, game: game_of(script) })
}

/// The exterior's visit, for the window's volume (#3009 exterior S3) [design]: the worldspace drawn,
/// the travels so far and the running game, so walking from cell to cell stays one visit and a door's
/// travel, a load or another worldspace makes another. None indoors.
pub(crate) fn exterior_place(streamer: Option<&crate::world::Streamer>, script: Option<&nvf_play::script::ScriptState>, world: Option<&crate::world::WorldData>) -> Option<Place> {
    let streamer = streamer.filter(|s| s.interior.is_none())?;
    Some(Place { cell: world?.world, travels: streamer.travels, game: game_of(script) })
}

/// The visit the player's view is in, indoors ([`place`]) or out ([`exterior_place`]): what a request
/// is bound for.
pub(crate) fn here(streamer: Option<&crate::world::Streamer>, script: Option<&nvf_play::script::ScriptState>, world: Option<&crate::world::WorldData>) -> Option<Place> {
    place(streamer, script).or_else(|| exterior_place(streamer, script, world))
}

/// The bounce light's GPU ceiling in this run (nvf_rtgi_live `Budget`): one for the entry (and the
/// live updates and RT effects that draw on its budget) and for the exterior window's driver
/// (#3009 exterior S4), so that what one still holds counts against the other.
pub(crate) fn shared_budget() -> nvf_rtgi_live::Budget {
    static BUDGET: std::sync::OnceLock<nvf_rtgi_live::Budget> = std::sync::OnceLock::new();
    BUDGET.get_or_init(nvf_rtgi_live::Budget::default).clone()
}

/// The known-crash rule (#8069, admit.rs [`admit::driver_rule`]) for the adapter `info` describes
/// in this build: a Windows build, under Wine or not (wine.rs), the developer aid
/// [`KNOWN_CRASH_AID`] and the player's key [`KNOWN_CRASH_KEY`] ([`known_crash_key`]). Asked by
/// the entry's stage one (entry/device.rs), the exterior window's (rtgi_window/render.rs) and the
/// RT effects' (rt_shadows/render.rs `prepare`), each after its ray-query check, and once at the
/// start for the settings page (rt_settings.rs `hear_known_crash`), so that every ray-traced row
/// is refused (or admitted by the key) alike.
pub(crate) fn driver_rule(info: &wgpu::AdapterInfo) -> DriverRule {
    let windows = cfg!(windows);
    let wine = windows && crate::wine::version().is_some();
    admit::driver_rule(info.vendor, info.device_type, windows, wine, crate::dev_aids::var(KNOWN_CRASH_AID).as_deref() == Some("1"), known_crash_key())
}

/// The player's [`KNOWN_CRASH_KEY`] for the run ([`known_crash_key_at_start`]).
static KNOWN_CRASH_KEY_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Read the player's [`KNOWN_CRASH_KEY`] once, before the renderer starts (main.rs, beside the GPU
/// row's `gpu_choice::at_start`): from the INI this run reads (`settings::settings_text_at_start`)
/// only for a run that reads the INI (`read_ini`: a `--play` run, or a benchmark with stored
/// settings), as the GPU row and occlusion culling; any other run leaves it off. Never written: a
/// key of the file alone, no row [design: the pull request author's (spooknik's) decision, 15 Dec
/// 2026]. The warning to log once the log is up (main.rs, at `Startup`) for a value that is no
/// switch word ([`key_of`]); none at a later call.
pub(crate) fn known_crash_key_at_start(read_ini: bool) -> Option<String> {
    let (on, warning) = if read_ini { key_of(crate::settings::settings_text_at_start().as_deref()) } else { (false, None) };
    KNOWN_CRASH_KEY_ON.set(on).ok().and(warning)
}

/// Whether the player's [`KNOWN_CRASH_KEY`] is on for this run; off before
/// [`known_crash_key_at_start`] (tests, a run without play).
pub(crate) fn known_crash_key() -> bool {
    KNOWN_CRASH_KEY_ON.get().copied().unwrap_or(false)
}

/// Whether [`KNOWN_CRASH_KEY`] is on in `[Settings]` of `ini` (an INI's text; none: no file), and
/// the warning for a value that is no switch word (`parse_switch`), worded as cpu_placement.rs's
/// for its key: on with a switch word for on; off when absent, under another section, a word for
/// off, or no switch word (then warned of).
fn key_of(ini: Option<&str>) -> (bool, Option<String>) {
    let Some(v) = ini.and_then(|t| fnv_install::ini_get(t, nvf_play::settings::SECTION, KNOWN_CRASH_KEY)) else { return (false, None) };
    match nvf_play::settings::parse_switch(&v) {
        Some(on) => (on, None),
        None => (false, Some(format!("ray-traced lighting: [Settings] {KNOWN_CRASH_KEY}={v} not understood (1 or 0); off"))),
    }
}

/// Whether the exterior window's driver (#3009 exterior S4) may work on this device: the entry's
/// stage one (ray queries, the kernels' limits, the fullest view's layout, the format) and what live
/// updates ask of the texture's format and usages (the window's kernel writes it as theirs does).
pub(crate) fn window_device(device: &bevy::render::renderer::RenderDevice, adapter: &bevy::render::renderer::RenderAdapter, layouts: &bevy::pbr::MeshPipelineViewLayouts) -> Result<(), String> {
    admit::stage_one(device, adapter, layouts)?;
    let features = adapter.get_texture_format_features(admit::FORMAT);
    nvf_rtgi_live::live_writes(features, &device.limits())?;
    if !features.allowed_usages.contains(admit::LIVE_USAGE) {
        return Err(format!("{:?} is not allowed {:?}", admit::FORMAT, admit::LIVE_USAGE));
    }
    Ok(())
}

/// F8's view of the window (`NVF_PLAY_DEBUG_RTGI_SKY_VIEW`, a developer's), the made window's aid.
pub(crate) fn sky_view() -> f32 {
    made::sky_view()
}

/// How a room's bounce light is solved ([design], docs/design/rtgi-solver.md "The physical source"): under the
/// Physical lighting row (`nvf_assets::authored::physical_pbr`, what lights.rs patches the light loop by) the lamps
/// and the directional are lit as the physical light loop draws them, the light the physical hook
/// (`nvf_rtgi_physical`) adds at gain 1; else the display-value sum's, which the display hook's fit scales. The
/// entry's light and the live updates' take it alike (rtgi_collect/assemble.rs `light_of`).
pub(crate) fn light_source() -> nvf_rtgi::Source {
    if nvf_assets::authored::physical_pbr() {
        nvf_rtgi::Source::Physical
    } else {
        nvf_rtgi::Source::Display
    }
}

/// The developer aid of the window's strength (rtgi-volume.md "The exterior window").
pub(crate) const SKY_STRENGTH_AID: &str = "NVF_PLAY_DEBUG_RTGI_SKY_STRENGTH";
/// Its default [design].
pub(crate) const SKY_STRENGTH: f32 = 0.6;

/// The share of the ambient light the sky takes away where none of it is seen: `NVF_PLAY_DEBUG_RTGI_SKY_STRENGTH`,
/// clamped to 0..1, else 0.6 [design].
pub(crate) fn sky_strength() -> f32 {
    let Some(text) = crate::dev_aids::var(SKY_STRENGTH_AID) else { return SKY_STRENGTH };
    strength_of(&text).unwrap_or_else(|| {
        warn!("{SKY_STRENGTH_AID}={text:?} is no number; using {SKY_STRENGTH}");
        SKY_STRENGTH
    })
}

/// The developer aid of the gain on the window's bounce (rtgi-volume.md "The exterior window: the
/// sun").
pub(crate) const SUN_GAIN_AID: &str = "NVF_PLAY_DEBUG_RTGI_SUN_GAIN";
/// Its default and its bounds [design]: the bounce as solved.
pub(crate) const SUN_GAIN: f32 = 1.0;
const MOST_SUN_GAIN: f32 = 4.0;

/// The gain on the window's bounce irradiance (the sun's and the lamps' alike, the uniform's `sky.z`,
/// rtgi_volume.wesl `nvf_rtgi_sky_light`): `NVF_PLAY_DEBUG_RTGI_SUN_GAIN`, clamped to 0..4, else 1
/// [design]. Read once for the run.
pub(crate) fn sun_gain() -> f32 {
    static GAIN: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *GAIN.get_or_init(|| {
        let Some(text) = crate::dev_aids::var(SUN_GAIN_AID) else { return SUN_GAIN };
        text.trim().parse::<f32>().ok().filter(|g| g.is_finite()).map(|g| g.clamp(0.0, MOST_SUN_GAIN)).unwrap_or_else(|| {
            warn!("{SUN_GAIN_AID}={text:?} is no number; using {SUN_GAIN}");
            SUN_GAIN
        })
    })
}

/// A strength from its text, clamped to 0..1; none of what is no finite number.
fn strength_of(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().filter(|s| s.is_finite()).map(|s| s.clamp(0.0, 1.0))
}

/// V(n), the CPU's twin of rtgi_volume.wesl `nvf_rtgi_sky_visibility` [design]: the sky a surface
/// facing up by `n_up` (Bevy's world, Y up) sees, of the point's open share `s0` (rays that met
/// nothing) and its upward moment `s_up`, relative to open flat ground (`s0` = `s_up` = 1/2), so an
/// open street keeps the stock light: 1 there, 0 where nothing of the sky is seen.
// The window's driver (#3009 exterior S4) is its caller; until it lands, the tests are.
#[allow(dead_code)]
pub(crate) fn sky_visibility(s0: f32, s_up: f32, n_up: f32) -> f32 {
    ((s0 + s_up * n_up) / (0.5 + 0.5 * n_up).max(0.25)).clamp(0.0, 1.0)
}

/// The light's constants, which no volume has in it (rtgi-volume.md "The light").
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    b: f32,
    g: f32,
    pay: f32,
    least: f32,
    pull: f32,
    /// An optional display-only adjustment after the room gain was fitted.
    direction: f32,
}

impl From<&nvf_rtgi::Fitted> for Fit {
    fn from(f: &nvf_rtgi::Fitted) -> Fit {
        Fit { b: f.b, g: f.g, pay: f.pay, least: f.least, pull: f.pull, direction: 0.0 }
    }
}

/// A solved volume, as it is to be shown.
#[derive(Clone)]
struct Solved {
    volume: Arc<SolvedVolume>,
    fit: Fit,
    /// 0 the stock light, 1 all of the new one.
    share: f32,
    /// F8's view (a developer's, entry.rs `Mode::number`): 0 the light, 1 the bounce alone, 2 k.
    view: f32,
    /// What its bytes are charged to (the entry's budget, [`entry`]): held by whoever holds the
    /// texture made of it, until the GPU is done with that (gpu.rs).
    charge: Option<Charge>,
    /// Live updates write its texture (the entry kept its room, [`entry::live`]): made with the
    /// usages they need.
    live: bool,
    /// The exterior window's (#3009 exterior S3): the strength of the sky's removal, the gain on
    /// its bounce (the sun's, [`sun_gain`]) and the look's openness of the bounce (0..1, the
    /// window's driver's), and its light in the place of the room's fit (`fit` is then
    /// [`WINDOW_FIT`]). None: a room's.
    sky: Option<[f32; 3]>,
    /// Its texture, made and filled off the main and render threads (the entry's worker,
    /// [`RtgiRequest::premade`]), which the extraction binds as it is in place of making one: so a
    /// volume published in play (late admission, rtgi-entry.md) costs the render thread no upload.
    premade: Option<gpu::Premade>,
}

/// An allowance let go when the last holder is.
pub(crate) type Charge = Arc<dyn std::any::Any + Send + Sync>;

/// The window's constants in the uniform's rows [design]: the shader's window light reads none of a
/// room's fit (b, pay, least, pull) but the bounce's gain, 1 (the solved irradiance as it is); b 1,
/// pay 0, least 0, pull 0 are what a room's light would take as no change, should anything read them.
const WINDOW_FIT: Fit = Fit { b: 1.0, g: 1.0, pay: 0.0, least: 0.0, pull: 0.0, direction: 0.0 };

/// Main world: the volume the player's view is to have. Not there by default.
#[derive(Resource, Clone)]
pub(crate) struct RtgiRequest {
    place: Place,
    /// Counts the results of a place: an older one than the one shown is not shown.
    revision: u64,
    /// None: the empty texture, with the stock light's uniform.
    solved: Option<Solved>,
    /// Of the exterior window (its place an [`exterior_place`]), for the log; the light goes by
    /// `Solved::sky`.
    exterior: bool,
}

/// Whether an interior RTGI probe volume is currently solved and contributing bounce light. The
/// exterior window's never counts (#8342): SSGI's narrowing beside a solved volume is for rooms
/// (graphics-enhanced.md §3.27 "With RTGI"), and outdoors it would cut SSGI everywhere.
pub(crate) fn is_active(req: Option<&RtgiRequest>) -> bool {
    req.is_some_and(|r| !r.exterior && r.solved.as_ref().is_some_and(|s| s.share > 0.01))
}

/// The sides of the empty texture: one point and its shell.
const EMPTY: [u32; 3] = [3, 3, 12];

impl RtgiRequest {
    /// Whether this visit's diffuse bounce is visible in the current F8 mode.
    pub(crate) fn shows_bounce(&self, current: Option<Place>) -> bool {
        self.shows_bounce_of(current, light_source(), crate::rt_settings::room_scales)
    }

    /// [`RtgiRequest::shows_bounce`] by the g the uniform takes ([`factors`]): a bounce scaled to 0
    /// (`NVF_PLAY_DEBUG_RTGI_BOUNCE_SCALE=0`, a developer aid) shows none, so the contact rays that
    /// shade it are not traced for it. Unset (1), and under Physical lighting, the fitted g as it is.
    fn shows_bounce_of(&self, current: Option<Place>, source: nvf_rtgi::Source, room: impl FnOnce() -> (f32, f32)) -> bool {
        current == Some(self.place) && self.solved.as_ref().is_some_and(|s| s.share > 0.0 && s.view < 1.5 && s.fit.g * factors(s, source, room).0 > 0.0)
    }

    /// The stock light through the bindings.
    fn empty(place: Place, revision: u64) -> Self {
        RtgiRequest { place, revision, solved: None, exterior: false }
    }

    /// Of a volume that is what it says (`nvf_rtgi::Reader`).
    fn solved(place: Place, revision: u64, volume: Arc<SolvedVolume>, fit: Fit, share: f32) -> Result<Self, String> {
        nvf_rtgi::Reader::new(&volume)?;
        Ok(RtgiRequest { place, revision, solved: Some(Solved { volume, fit, share, view: 0.0, charge: None, live: false, sky: None, premade: None }), exterior: false })
    }

    /// Of a volume whose fit came to constants: the fit read it whole with the same reader
    /// (`nvf_rtgi::fit`, `Reader::scanned`), and refuses one that is not what it says, so it is
    /// not scanned again. `charge` goes with it to the texture's holder.
    fn fitted(place: Place, revision: u64, volume: Arc<SolvedVolume>, fit: Fit, share: f32, charge: Charge) -> Self {
        RtgiRequest { place, revision, solved: Some(Solved { volume, fit, share, view: 0.0, charge: Some(charge), live: false, sky: None, premade: None }), exterior: false }
    }

    // -----------------------------------------------------------------------------------
    // The exterior window's (#3009 exterior S3, rtgi-volume.md "The exterior window"): what the
    // window's driver publishes, as the resource, for an [`exterior_place`].

    /// The stock light through the bindings outdoors: what a visit of the exterior is to have under
    /// its screen, so that the pipelines that read are the ones made (the first binding of a visit
    /// comes only then, plan.rs).
    pub(crate) fn window_empty(place: Place, revision: u64) -> Self {
        RtgiRequest { exterior: true, ..RtgiRequest::empty(place, revision) }
    }

    /// The window's volume (alphas of slabs 2 and 3 the sky moments m S0 and m S_up), with the
    /// strength of the sky's removal (0..1, [`sky_strength`]) and the share (0 the stock light, 1 all
    /// of the new one); refused where it is not what it says ([`window_check`]).
    pub(crate) fn window(place: Place, revision: u64, volume: Arc<SolvedVolume>, strength: f32, share: f32) -> Result<Self, String> {
        window_check(&volume)?;
        Ok(Self::window_of(place, revision, volume, strength, share))
    }

    /// The window's volume with nothing solved in it yet (every texel 0: m = 0, the stock light),
    /// given without its bytes (`rgba16f_le` empty): its frame is checked ([`window_frame`]) but no
    /// texel is made or read on the main thread, and its texture is made with no upload (gpu.rs
    /// `make_texture`: wgpu zero-initialises a texture before its first use). The window's driver's
    /// (rtgi_window/driver.rs), at each recentre.
    pub(crate) fn window_cleared(place: Place, revision: u64, volume: Arc<SolvedVolume>, strength: f32, share: f32) -> Result<Self, String> {
        if !volume.rgba16f_le.is_empty() {
            return Err(format!("the cleared window: {} bytes given", volume.rgba16f_le.len()));
        }
        window_frame(&volume)?;
        Ok(Self::window_of(place, revision, volume, strength, share))
    }

    fn window_of(place: Place, revision: u64, volume: Arc<SolvedVolume>, strength: f32, share: f32) -> Self {
        let (strength, share) = (strength.clamp(0.0, 1.0), share.clamp(0.0, 1.0));
        let solved = Solved { volume, fit: WINDOW_FIT, share, view: 0.0, charge: None, live: false, sky: Some([strength, SUN_GAIN, 0.0]), premade: None };
        RtgiRequest { place, revision, solved: Some(solved), exterior: true }
    }

    /// A window's with this gain on its bounce (clamped to 0..4; [`sun_gain`]); a room's as it is.
    pub(crate) fn with_sun_gain(mut self, gain: f32) -> Self {
        if let Some(sky) = self.solved.as_mut().and_then(|s| s.sky.as_mut()) {
            sky[1] = if gain.is_finite() { gain.clamp(0.0, MOST_SUN_GAIN) } else { SUN_GAIN };
        }
        self
    }

    /// A window's with this openness of its bounce (clamped to 0..1, 0 for what is no number: the
    /// uniform's `sky.w`, rtgi_volume.wesl `nvf_rtgi_sky_light`); a room's as it is.
    pub(crate) fn with_sun_open(mut self, open: f32) -> Self {
        if let Some(sky) = self.solved.as_mut().and_then(|s| s.sky.as_mut()) {
            sky[2] = if open.is_finite() { open.clamp(0.0, 1.0) } else { 0.0 };
        }
        self
    }

    /// With an allowance its texture's holder lets go once the GPU is done with it.
    pub(crate) fn with_charge(mut self, charge: Charge) -> Self {
        if let Some(s) = self.solved.as_mut() {
            s.charge = Some(charge);
        }
        self
    }

    /// With F8's view (a developer's): 0 the light, 1 the bounce alone, 2 the share of the ambient
    /// taken away, 3 the window's V.
    pub(crate) fn viewed(mut self, view: f32) -> Self {
        if let Some(s) = self.solved.as_mut() {
            s.view = view;
        }
        self
    }

    pub(crate) fn place(&self) -> Place {
        self.place
    }

    // The window's driver (#3009 exterior S4) keeps its own count; the tests read it.
    #[allow(dead_code)]
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// One whose texture live updates write: made with their usages ([`admit::LIVE_USAGE`]).
    pub(crate) fn written_live(mut self) -> Self {
        if let Some(s) = self.solved.as_mut() {
            s.live = true;
        }
        self
    }

    /// With its texture made and filled now, on the calling thread (the entry's worker, each driver
    /// call under the device's gate as its others are), with the usages [`RtgiRequest::live`] asks
    /// for; the extraction binds it as it is. Done last: after [`RtgiRequest::written_live`].
    /// Refused, with nothing made, where the device cannot have its texture (gpu.rs `premake`).
    pub(crate) fn premade(mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, String> {
        let made = self.solved.as_ref().map(|_| gpu::premake(device, queue, self.atlas(), self.live())).transpose()?;
        if let (Some(s), Some(made)) = (self.solved.as_mut(), made) {
            s.premade = Some(made);
        }
        Ok(self)
    }

    /// Whether its texture is made for live updates.
    fn live(&self) -> bool {
        self.solved.as_ref().is_some_and(|s| s.live)
    }

    fn key(&self) -> plan::Key {
        plan::Key { place: self.place, revision: self.revision, solved: self.solved.is_some() }
    }

    /// The texture's sides and bytes.
    fn atlas(&self) -> ([u32; 3], &[u8]) {
        match &self.solved {
            Some(s) => (s.volume.atlas, &s.volume.rgba16f_le),
            None => (EMPTY, &[0; 8 * (EMPTY[0] * EMPTY[1] * EMPTY[2]) as usize]),
        }
    }

    fn uniform(&self) -> RtgiVolumeUniform {
        self.uniform_of(light_source(), crate::rt_settings::room_scales)
    }

    /// The uniform, a solved volume's g and b times its [`factors`]: a display room's `room` (the
    /// run's, rt_settings.rs `room_scales`, read only here), else 1 and 1, its constants as they
    /// are. The empty texture's is the stock light's.
    fn uniform_of(&self, source: nvf_rtgi::Source, room: impl FnOnce() -> (f32, f32)) -> RtgiVolumeUniform {
        self.solved.as_ref().map_or_else(RtgiVolumeUniform::empty, |s| {
            let uniform = RtgiVolumeUniform::new(&s.volume, scaled(s.fit, factors(s, source, room)), s.share).viewed(s.view);
            s.sky.map_or(uniform, |[strength, gain, open]| uniform.sky(strength, gain).with_open(open))
        })
    }
}

/// The factors on a solved volume's g and b as the uniform takes them [design]: a room's under the
/// display light, `room` (rt_settings.rs `room_scales`: 1 and `KEPT_SCALE`, the developer aids of
/// #7082 where set; called only then); 1 and 1 for the exterior window (its bounce has its own gain,
/// `sky.z`) and for a room under Physical lighting (the physical hook reads no b or g, so its
/// uniform stays as fitted, and no aid is read or said for it).
fn factors(s: &Solved, source: nvf_rtgi::Source, room: impl FnOnce() -> (f32, f32)) -> (f32, f32) {
    if s.sky.is_none() && source == nvf_rtgi::Source::Display {
        room()
    } else {
        (1.0, 1.0)
    }
}

/// A room's constants with its bounce gain g times `bounce` and its kept ambient b times `kept`
/// ([`factors`]) [design]. At 1 and 1 it is `fit` to the bit: a product with 1 is exact.
fn scaled(fit: Fit, (bounce, kept): (f32, f32)) -> Fit {
    Fit { g: fit.g * bounce, b: fit.b * kept, ..fit }
}

/// How far a window's alphas may go past their bounds, for half floats' rounding.
const WINDOW_SLACK: f32 = 1.0 / 512.0;

/// [`window_check`]'s part that reads no texel: a spacing and the origin on its multiples, the
/// atlas of its dimensions (four slabs, a texel of shell all around), no side past 2048.
fn window_frame(v: &SolvedVolume) -> Result<(), String> {
    let origin = v.low.map(|c| c as f32 * v.spacing);
    if !(v.spacing.is_finite() && v.spacing > 0.0 && v.offset.is_finite() && v.origin == origin && origin.iter().all(|c| c.is_finite())) {
        return Err("the window: the spacing, the offset or the origin".into());
    }
    let padded = v.dimensions.map(|d| d.saturating_add(2));
    let atlas = [padded[0], padded[1], padded[2].saturating_mul(nvf_rtgi::SLABS as u32)];
    if v.dimensions.contains(&0) || v.atlas != atlas || atlas.iter().any(|s| *s > 2048) {
        return Err(format!("the window: the dimensions {:?} or the atlas {:?}", v.dimensions, v.atlas));
    }
    Ok(())
}

/// Whether a window's volume is what it says [design]: a spacing and the origin on its multiples, the
/// atlas of its dimensions (four slabs, a texel of shell all around) and as many bytes, finite texels,
/// the shell zero, and at each point m in 0..1, m v at least 0, m S0 in 0..m and m S_up in -m..m (a
/// room's [`nvf_rtgi::Reader`] refuses the last two alphas, which are 0 in a room's).
pub(crate) fn window_check(v: &SolvedVolume) -> Result<(), String> {
    window_frame(v)?;
    let padded = v.dimensions.map(|d| d.saturating_add(2));
    let atlas = [padded[0], padded[1], padded[2].saturating_mul(nvf_rtgi::SLABS as u32)];
    let [w, h, deep] = padded.map(|s| s as usize);
    if v.rgba16f_le.len() != 8 * w * h * deep * nvf_rtgi::SLABS {
        return Err(format!("the window: {} bytes for an atlas of {atlas:?}", v.rgba16f_le.len()));
    }
    let texel = |i: usize| -> [f32; 4] { std::array::from_fn(|k| half::f16::from_le_bytes([v.rgba16f_le[8 * i + 2 * k], v.rgba16f_le[8 * i + 2 * k + 1]]).to_f32()) };
    for z in 0..deep {
        for y in 0..h {
            for x in 0..w {
                let t: [[f32; 4]; nvf_rtgi::SLABS] = std::array::from_fn(|s| texel(((z + s * deep) * h + y) * w + x));
                let shell = x == 0 || y == 0 || z == 0 || x == w - 1 || y == h - 1 || z == deep - 1;
                let m = t[0][3];
                let fine = t.iter().flatten().all(|c| c.is_finite())
                    && if shell {
                        t.iter().flatten().all(|c| *c == 0.0)
                    } else {
                        (0.0..=1.0).contains(&m) && t[1][3] >= 0.0 && (-WINDOW_SLACK..=m + WINDOW_SLACK).contains(&t[2][3]) && t[3][3].abs() <= m + WINDOW_SLACK
                    };
                if !fine {
                    return Err(format!("the window: the texel [{x}, {y}, {z}] (of the shell: {shell}): {t:?}"));
                }
            }
        }
    }
    Ok(())
}

/// `NvfRtgiVolume` of rtgi_volume.wesl, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct RtgiVolumeUniform {
    origin: Vec4,
    dimensions: Vec4,
    atlas: Vec4,
    fit: Vec4,
    light: Vec4,
    direction: f32,
    /// The exterior window's (#3009 exterior S3): on (0 or 1), strength, the gain on its bounce, the
    /// look's openness of the bounce.
    sky: Vec4,
    /// Under Physical lighting, the last field (rtgi_volume.wesl `nvf_rtgi_physical`): floor, gain, 0, 0
    /// ([`physical_look`]).
    physical: Vec4,
}

/// The physical hook's constants [design], fixed once for the run: the floor, the part of the
/// environment cube's diffuse light kept where the volume has support, and the gain on the
/// volume's bounce, the Bounce light look's physical column (rt_settings.rs `LOOKS`: 0.1, and the
/// gain 1, 2 or 4) or each one's developer aid where set (`NVF_PLAY_DEBUG_RTGI_PHYSICAL_FLOOR`
/// 0..1, `NVF_PLAY_DEBUG_RTGI_PHYSICAL_GAIN` 0..8; rt_settings.rs `physical`). Only the physical
/// light loop reads them (pbr_functions.wesl, `NVF_LIGHTS_PHYSICAL && NVF_RTGI_VOLUME`); under Physical
/// lighting the run says them once (the entry's start asks first).
fn physical_look() -> Vec4 {
    static LOOK: std::sync::OnceLock<Vec4> = std::sync::OnceLock::new();
    *LOOK.get_or_init(|| {
        let p = crate::rt_settings::physical();
        if light_source() == nvf_rtgi::Source::Physical {
            info!("{}", crate::rt_settings::physical_line(p));
        }
        Vec4::new(p.floor, p.gain, 0.0, 0.0)
    })
}

impl RtgiVolumeUniform {
    fn new(v: &SolvedVolume, fit: Fit, share: f32) -> Self {
        RtgiVolumeUniform {
            origin: Vec3::from(v.origin).extend(1.0 / v.spacing),
            dimensions: UVec3::from(v.dimensions).as_vec3().extend(v.offset),
            atlas: UVec3::from(v.atlas).as_vec3().recip().extend((v.dimensions[2] + 2) as f32),
            fit: Vec4::new(fit.pay, fit.least, nvf_rtgi::THIN, fit.pull),
            light: Vec4::new(fit.b, fit.g, share, 0.0),
            direction: fit.direction,
            sky: Vec4::ZERO,
            physical: physical_look(),
        }
    }

    /// With F8's view (`light.w`, a developer's): 0 the light as it is.
    fn viewed(mut self, view: f32) -> Self {
        self.light.w = view;
        self
    }

    /// The window's light (rtgi_volume.wesl `nvf_rtgi_sky_light`), with this strength and this gain
    /// on its bounce.
    fn sky(mut self, strength: f32, gain: f32) -> Self {
        self.sky = Vec4::new(1.0, strength, gain, 0.0);
        self
    }

    /// With the window's openness of its bounce (`sky.w`).
    fn with_open(mut self, open: f32) -> Self {
        self.sky.w = open;
        self
    }

    /// The stock light's, whatever is read: b 1, g 0, pull 0, share 0 (and so, under Physical
    /// lighting, the cube's light whatever the floor and gain).
    fn empty() -> Self {
        RtgiVolumeUniform {
            origin: Vec3::ZERO.extend(1.0),
            dimensions: Vec3::ONE.extend(0.0),
            atlas: UVec3::from(EMPTY).as_vec3().recip().extend(3.0),
            fit: Vec4::new(0.0, 0.0, nvf_rtgi::THIN, 0.0),
            light: Vec4::new(1.0, 0.0, 0.0, 0.0),
            direction: 0.0,
            sky: Vec4::ZERO,
            physical: Vec4::ZERO,
        }
    }
}

/// What was done on the GPU in this run; a clone lives in each world.
#[derive(Resource, Clone, Default)]
struct RtgiCounts(Arc<[AtomicU64; 4]>);

/// 8L's whole-frame GPU aid (entry/live/frame_gpu.rs): GPU work other code puts on the queue where
/// the aid's markers do not hold it (the terrain atlas's submit in the render schedule's cleanup,
/// the sun visibility's uploads at extraction), counted, so that the frames it touches count as
/// frames without a timestamp. A count alone: nothing waits on it or reads it otherwise.
pub(crate) static FRAME_GPU_OUTSIDE: AtomicU64 = AtomicU64::new(0);

/// One more of [`FRAME_GPU_OUTSIDE`].
pub(crate) fn outside_frame_gpu() {
    FRAME_GPU_OUTSIDE.fetch_add(1, Ordering::Relaxed);
}

/// What [`RtgiCounts`] counts.
#[derive(Clone, Copy)]
enum Did {
    /// A texture, buffer or sampler made.
    Allocation,
    /// The texture's or the uniform's bytes sent.
    Upload,
    /// A view given the component, or another texture in it.
    Bind,
    /// The readback's compute pass ([`made`]).
    Dispatch,
}

impl RtgiCounts {
    fn add(&self, what: Did, n: u64) {
        self.0[what as usize].fetch_add(n, Ordering::Relaxed);
    }

    fn all(&self) -> [u64; 4] {
        std::array::from_fn(|i| self.0[i].load(Ordering::Relaxed))
    }
}

pub struct RtgiVolumePlugin;

impl Plugin for RtgiVolumePlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SHADER, "rtgi_volume.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/rtgi_volume.wesl"));
        let counts = RtgiCounts::default();
        if crate::dev_aids::ON {
            app.insert_resource(counts.clone()).add_systems(Last, report);
        }
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app.insert_resource(counts);
        gpu::add(render_app);
        if made::wanted() {
            app.add_plugins(made::MadePlugin);
        }
    }
}

/// The run's last line of it (with the developer aids): the bind groups as bevy_pbr made them.
fn report(mut exit: MessageReader<AppExit>, counts: Res<RtgiCounts>) {
    if exit.read().last().is_none() {
        return;
    }
    let [allocations, uploads, binds, dispatches] = counts.all();
    info!(
        "rtgi: {allocations} allocations, {uploads} uploads, {binds} binds, {dispatches} dispatches; view bind groups {}, with RTGI entries {}",
        NVF_VIEW_BIND_GROUPS.load(Ordering::Relaxed),
        NVF_RTGI_VIEW_BIND_GROUPS.load(Ordering::Relaxed)
    );
    // The RT effects' bindings (rt_shadows.rs), on a line of their own: none without their aid.
    info!("rt effects: view bind groups with RT entries {}", NVF_RT_EFFECTS_VIEW_BIND_GROUPS.load(Ordering::Relaxed));
}

#[cfg(test)]
mod made_tests;
#[cfg(test)]
mod owner_tests;
#[cfg(test)]
mod sky_tests;
#[cfg(test)]
mod tests;
