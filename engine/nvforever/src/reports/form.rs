//! The hand report (docs/design/player-reports.md §3.3; #2151): **Report a bug** at the
//! pause menu's bottom left, over the version (`nvf_play::pause::ReportEntry`; owner
//! 2026-11-12), opens a form over the pause menu, for any player, reports on or off.
//!
//! - **What it holds**: a description (required) and a category (bug, crash, differs from
//!   the original, performance: the issue forms' four); ticked at first: this session so far
//!   (its summary and the world snapshot), the run log's last [`LOG_LINES`] lines with the
//!   flight recorder, and a screenshot of the world as it was before the form opened (shown
//!   as a thumbnail); unticked: a save written for the report (never the player's own
//!   files: `<home>\reports\form\`, deleted once sent; at most [`MAX_SAVE`]) and a contact
//!   name, for us to reply on an issue. It shows each part's size and the total before Send.
//!   "This session so far" is there only with reports on (the summary is theirs).
//! - **Consent**: sending is consent for that one report only; `[Reports] Send` stays as it
//!   is. With reports on, the report carries the install ID (so "Delete my reports" covers
//!   it); off, it carries none.
//! - **Where it goes**: as sessions (§8): `NVF_REPORTS_ENDPOINT`; never from a developer or
//!   test run without it; `[Reports] Endpoint`; the project's server only from an official
//!   build (or `NVF_REPORTS_PRODUCTION=1`). Otherwise the form says why and Send is off.
//! - **Keys**: type into the description (Enter: a new line); Tab moves between the
//!   description and the contact name; Ctrl+Enter sends; Esc closes. Each field has a caret
//!   (#6975): Left/Right move it a character, Up/Down a line of the description (by its
//!   lines, not as they wrap), Home/End to the line's start or end (with Ctrl, the field's);
//!   typing, Enter and Backspace act at it, Delete takes the character after it. It is drawn
//!   as a lit block over the character it stands before. A click on a category, a
//!   tick box, a field, Send or Cancel takes it. While the form is up the pause menu takes
//!   no key or click (`nvf_play::pause::FormOver`).
//! - **The answer**: the server's reference (`R-…`) is shown; a refusal or no answer says why and keeps the form to try again.
//!
//! The screenshot is taken the way a save takes its picture (`nvf_play::save`): the
//! interface hidden for the frame. The menus' sharp font draws the form, and Chinese and
//! Korean letters come from the interface's fallback fonts (`form_font`).
//!
//! Test aid `NVF_PLAY_TEST_REPORT_FORM=<description>[|save][|contact=<name>][|category=<id>]`:
//! once the form is open, it is filled so and sent.
//!
//! Log lines: `report form: open (…)`, `report form: sending to <url> (…)`, `report form:
//! sent, reference R-…`, `report form: could not send: …`, `report form: closed`.

use super::upload;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use fnv_install::reports::Reports;
use fnv_install::EngineHome;
use fnv_util::words::{tr, trf};
use nvf_play::interface::{amber, font_units, u};
use nvf_play::pause::{FormOver, FormTextInput, Paused, ReportEntry};
use nvf_play::ui_pointer::{Button as UiButton, PointerState};
use nvf_play::vector_font::FallbackText;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The categories: the server's name and the form's [the issue forms' four, §3.3].
pub const CATEGORIES: [(&str, &str); 4] = [("bug", "Bug"), ("crash", "Crash"), ("differs", "Differs from the original"), ("performance", "Performance")];
/// The run log's last lines sent [§3.3].
pub const LOG_LINES: usize = 2000;
/// The description's length in characters (the server takes 16 KiB of UTF-16).
pub const MAX_DESCRIPTION: usize = 8000;
/// The contact name's length (a GitHub name is at most 39).
pub const MAX_CONTACT: usize = 50;
/// The save's cap [§3.3, §5.1].
pub const MAX_SAVE: usize = 20 * 1024 * 1024;
/// The screenshot's width at most, and the thumbnail's [our choice].
pub const SHOT_WIDTH: u32 = 1280;
/// The screenshot's size at most: halved until it fits [our choice: well under the
/// server's 2 MiB].
pub const MAX_SHOT: usize = 1536 * 1024;
const THUMB_WIDTH: u32 = 320;
/// Frames the screenshot is waited for before the form opens without one.
const SHOT_WAIT_FRAMES: u32 = 10;
/// Seconds the save is waited for before the report goes without it.
const SAVE_WAIT_SECS: f64 = 30.0;

/// The form wants a fresh world snapshot now (mod.rs `refresh_snapshot`).
static SNAPSHOT_NOW: AtomicBool = AtomicBool::new(false);
/// The form is up (the snapshot is kept while it is, reports on or off).
static OPEN: AtomicBool = AtomicBool::new(false);

/// The snapshot is wanted though reports are off: the form is up or about to be.
pub fn wants_snapshot() -> bool {
    OPEN.load(Ordering::Relaxed) || SNAPSHOT_NOW.load(Ordering::Relaxed)
}

/// Take the form's ask for a snapshot this frame.
pub fn snapshot_now() -> bool {
    SNAPSHOT_NOW.swap(false, Ordering::Relaxed)
}

/// The tick boxes, in the form's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tick {
    Session,
    Log,
    Screenshot,
    Save,
    Contact,
}
const TICKS: [Tick; 5] = [Tick::Session, Tick::Log, Tick::Screenshot, Tick::Save, Tick::Contact];

#[derive(Default, Debug)]
enum Phase {
    #[default]
    Closed,
    /// The screenshot was asked for on this frame.
    Shooting(u32),
    Open,
    /// The save is being written to this path (since these real seconds).
    Saving(PathBuf, f64),
    Sending,
    /// Sent (the reference is in the status line and the settings row).
    Sent,
}

/// What the form sends besides its fields, gathered as it opens.
#[derive(Default)]
struct Gathered {
    summary: Option<Vec<u8>>,
    snapshot: Option<Vec<u8>>,
    log: Option<Vec<u8>>,
    log_lines: usize,
    recorder: Option<Vec<u8>>,
    screenshot: Option<Vec<u8>>,
    shot_size: (u32, u32),
}

/// Where the report goes, or why it cannot ([`endpoint`]).
#[derive(Debug, Clone)]
struct Dest(Result<String, String>);

impl Default for Dest {
    fn default() -> Self {
        Dest(Err(String::new()))
    }
}

#[derive(Resource, Default)]
struct Form {
    phase: Phase,
    category: usize,
    description: String,
    contact: String,
    ticks: [bool; 5],
    /// The keys type into the contact name (else the description).
    on_contact: bool,
    /// The carets: byte offsets into `description` and `contact`, on a character boundary.
    description_caret: usize,
    contact_caret: usize,
    hidden: Vec<(Entity, Visibility)>,
    captured: Arc<Mutex<Option<Image>>>,
    thumb: Option<Handle<Image>>,
    parts: Gathered,
    save: Option<Vec<u8>>,
    endpoint: Dest,
    /// The line over the buttons: what happened last.
    status: String,
    result: Arc<Mutex<Option<Result<String, String>>>>,
    opened_at: f64,
    aid_done: bool,
    dirty: bool,
    /// Closed this frame: [`FormOver`] is cleared next frame.
    closing: bool,
}

impl Form {
    fn reset(&mut self) {
        let captured = self.captured.clone();
        let result = self.result.clone();
        *self = Form { captured, result, ticks: [true, true, true, false, false], ..Default::default() };
    }

    /// The field the keys type into, its caret and its length at most.
    fn field(&mut self) -> (&mut String, &mut usize, usize) {
        if self.on_contact {
            (&mut self.contact, &mut self.contact_caret, MAX_CONTACT)
        } else {
            (&mut self.description, &mut self.description_caret, MAX_DESCRIPTION)
        }
    }

    /// Focus a field from a click: its caret goes to its end.
    fn focus(&mut self, contact: bool) {
        self.on_contact = contact;
        let (text, caret, _) = self.field();
        *caret = text.len();
    }

    fn ticked(&self, t: Tick) -> bool {
        self.ticks[t as usize] && self.available(t)
    }

    fn available(&self, t: Tick) -> bool {
        match t {
            Tick::Session => self.parts.summary.is_some() || self.parts.snapshot.is_some(),
            Tick::Log => self.parts.log.is_some() || self.parts.recorder.is_some(),
            Tick::Screenshot => self.parts.screenshot.is_some(),
            Tick::Save | Tick::Contact => true,
        }
    }

    fn size(&self, t: Tick) -> usize {
        let len = |b: &Option<Vec<u8>>| b.as_ref().map_or(0, Vec::len);
        match t {
            Tick::Session => len(&self.parts.summary) + len(&self.parts.snapshot),
            Tick::Log => len(&self.parts.log) + len(&self.parts.recorder),
            Tick::Screenshot => len(&self.parts.screenshot),
            Tick::Save => len(&self.save),
            Tick::Contact => self.contact.len(),
        }
    }

    fn total(&self) -> usize {
        self.description.len() + TICKS.iter().filter(|t| self.ticked(**t)).map(|t| self.size(*t)).sum::<usize>()
    }

    fn label(&self, t: Tick) -> String {
        let kb = |n: usize| size_text(n);
        match t {
            Tick::Session if self.parts.summary.is_none() => trf("Where you are: the world snapshot (your character, quests, people nearby) ({size})", &[("size", &kb(self.size(t)))]),
            Tick::Session => trf("This session so far: its summary and the world snapshot ({size})", &[("size", &kb(self.size(t)))]),
            Tick::Log => trf("The game's log: the last {lines} lines and the last minute's events ({size})", &[("lines", &self.parts.log_lines), ("size", &kb(self.size(t)))]),
            Tick::Screenshot => {
                let (w, h) = self.parts.shot_size;
                trf("A screenshot of the game before this form opened, {w}x{h} ({size})", &[("w", &w), ("h", &h), ("size", &kb(self.size(t)))])
            }
            Tick::Save => tr("A save of the game as it is now (written for this report; it holds your character's name)").to_string(),
            Tick::Contact => tr("Your GitHub name, so we can reply on an issue").to_string(),
        }
    }
}

/// A size as the form shows it.
fn size_text(n: usize) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", n.div_ceil(1024))
    }
}

/// Where a hand report goes, or why it cannot go (module notes).
fn endpoint() -> Result<String, String> {
    let env = std::env::var("NVF_REPORTS_ENDPOINT").ok();
    let ini = EngineHome::user().and_then(|h| Reports::load(&h).endpoint);
    super::hand_destination(env.as_deref(), super::forced_off(super::developer_data()), ini.as_deref(), super::OFFICIAL_BUILD, super::production_allowed())
}

pub fn add(app: &mut App) {
    // The pause menu's "Report a bug" entry is drawn while the form is there to open.
    app.insert_resource(ReportEntry { shown: true, asked: false })
        .init_resource::<Form>()
        // Only where the pause menu and saves are (a played game): a menu-only or viewer
        // run has neither.
        .add_systems(PreUpdate, clear_form_over.run_if(in_play))
        .add_systems(Update, (open, shoot, keys, clicks, test_aid, progress, draw).chain().run_if(in_play));
}

/// The pause menu and the save messages exist (a played game).
fn in_play(over: Option<Res<FormOver>>, saves: Option<Res<Messages<nvf_play::save::SaveRequest>>>, done: Option<Res<Messages<nvf_play::save::SaveDone>>>) -> bool {
    over.is_some() && saves.is_some() && done.is_some()
}

/// The pause menu is up over a running game.
fn in_game(paused: Option<&Paused>, script: Option<&nvf_play::script::ScriptState>) -> bool {
    paused.is_some_and(|p| p.0) && script.is_some_and(|s| s.rt.is_some())
}

fn clear_form_over(mut form: ResMut<Form>, mut over: ResMut<FormOver>, text_input: Option<ResMut<FormTextInput>>) {
    if form.closing {
        form.closing = false;
        over.set_if_neq(FormOver(false));
        if let Some(mut text) = text_input {
            text.set_if_neq(FormTextInput(false));
        }
    }
}

#[derive(Component)]
struct FormRoot;

/// What a click on a node of the form does.
#[derive(Component, Clone, Copy, Debug)]
enum FormAct {
    Category(usize),
    Tick(Tick),
    Description,
    Contact,
    Send,
    Close,
}

/// The root nodes drawn on the window (not the Pip-Boy's screen, drawn by its own camera),
/// hidden for the screenshot as a save hides them (`nvf_play::save`).
type WindowRoots = (With<Node>, Without<ChildOf>, Without<bevy::ui::UiTargetCamera>);

/// "Report a bug" was clicked: hide the interface for a frame and take the screenshot.
#[allow(clippy::too_many_arguments)]
fn open(
    mut commands: Commands,
    mut entry: ResMut<ReportEntry>,
    mut form: ResMut<Form>,
    mut over: ResMut<FormOver>,
    text_input: Option<ResMut<FormTextInput>>,
    frame: Res<bevy::diagnostic::FrameCount>,
    roots: Query<(Entity, &Visibility), WindowRoots>,
    paused: Option<Res<Paused>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
) {
    if !std::mem::take(&mut entry.asked) || !matches!(form.phase, Phase::Closed) {
        return;
    }
    if !in_game(paused.as_deref(), script.as_deref()) {
        info!("report form: only from the pause menu in a game");
        return;
    }
    SNAPSHOT_NOW.store(true, Ordering::Relaxed);
    form.reset();
    over.set_if_neq(FormOver(true));
    if let Some(mut text) = text_input {
        text.set_if_neq(FormTextInput(true));
    }
    OPEN.store(true, Ordering::Relaxed);
    form.hidden = roots.iter().filter(|(_, v)| **v != Visibility::Hidden).map(|(e, v)| (e, *v)).collect();
    for (e, _) in &form.hidden {
        commands.entity(*e).insert(Visibility::Hidden);
    }
    *form.captured.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let slot = form.captured.clone();
    commands.spawn(Screenshot::primary_window()).observe(move |ev: On<ScreenshotCaptured>| {
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(ev.image.clone());
    });
    form.phase = Phase::Shooting(frame.0);
}

/// Show the interface again, and once the screenshot is in (or did not come), gather the
/// parts and open the form.
#[allow(clippy::too_many_arguments)]
fn shoot(
    mut commands: Commands,
    mut form: ResMut<Form>,
    frame: Res<bevy::diagnostic::FrameCount>,
    real: Res<Time<Real>>,
    mut images: ResMut<Assets<Image>>,
    collector: Option<ResMut<super::Collector>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
) {
    let Phase::Shooting(asked) = form.phase else { return };
    if frame.0 > asked {
        for (e, v) in std::mem::take(&mut form.hidden) {
            if let Ok(mut ent) = commands.get_entity(e) {
                ent.insert(v);
            }
        }
    }
    let shot = form.captured.lock().unwrap_or_else(|e| e.into_inner()).take();
    if shot.is_none() && frame.0.saturating_sub(asked) <= SHOT_WAIT_FRAMES {
        return;
    }
    let _inside = nvf_play::waits::REPORT_FORM.enter();
    let mut parts = Gathered::default();
    if let Some(img) = shot {
        match picture(&img) {
            Some((png, (w, h), thumb)) => {
                parts.screenshot = Some(png);
                parts.shot_size = (w, h);
                form.thumb = thumb.and_then(|(tw, th, rgba)| {
                    let format = bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb;
                    let mut i = nvf_assets::texture::checked_image(tw, th, 1, format, rgba).ok()?;
                    i.asset_usage = bevy::asset::RenderAssetUsages::default();
                    Some(images.add(i))
                });
            }
            None => warn!("report form: the screenshot could not be read; the report goes without it"),
        }
    } else {
        warn!("report form: no screenshot within {SHOT_WAIT_FRAMES} frames; the report goes without it");
    }
    if let Some(mut c) = collector {
        super::bring_up_to_date(&mut c, script.as_deref(), false);
        parts.summary = Some(upload::gzip(&c.summary.to_bytes(super::redact)));
    }
    let snap = super::snapshot::latest();
    if !snap.is_empty() {
        parts.snapshot = Some(upload::gzip(super::redact(&snap).as_bytes()));
    }
    if let Some(text) = crate::crash::run_log_path().and_then(|p| std::fs::read_to_string(p).ok()) {
        let (tail, n) = last_lines(&text, LOG_LINES);
        parts.log_lines = n;
        parts.log = Some(upload::gzip(super::redact(tail).as_bytes()));
    }
    let recorder: String = super::anomaly::recorder_lines().into_iter().map(|l| super::redact(&l) + "\n").collect();
    if !recorder.is_empty() {
        parts.recorder = Some(upload::gzip(recorder.as_bytes()));
    }
    form.parts = parts;
    form.endpoint = Dest(endpoint());
    form.opened_at = real.elapsed_secs_f64();
    form.phase = Phase::Open;
    form.dirty = true;
    let f = &*form;
    let have: Vec<String> = TICKS.iter().filter(|t| f.available(**t) && !matches!(t, Tick::Save | Tick::Contact)).map(|t| format!("{t:?} {}", size_text(f.size(*t)))).collect();
    info!(
        "report form: open ({}; {})",
        if have.is_empty() { "nothing to attach".to_string() } else { have.join(", ") },
        match &f.endpoint.0 {
            Ok(url) => format!("sends to {url}"),
            Err(why) => format!("cannot send: {why}"),
        }
    );
}

/// The last `n` lines of `text` and how many there are.
fn last_lines(text: &str, n: usize) -> (&str, usize) {
    let body = text.trim_end_matches('\n');
    let mut start = body.len();
    let mut count = 0;
    while count < n {
        match body[..start].rfind('\n') {
            Some(i) => {
                start = i;
                count += 1;
            }
            None => {
                start = 0;
                count += 1;
                break;
            }
        }
    }
    let from = if start == 0 { 0 } else { start + 1 };
    (&body[from..], count.min(body.lines().count()))
}

/// The screenshot as a PNG at most [`SHOT_WIDTH`] wide, its size, and a thumbnail (RGBA).
/// HDR output's fp16 window (and a 10-bit one) is brought to 8-bit sRGB first (#8616).
#[allow(clippy::type_complexity)]
fn picture(img: &Image) -> Option<(Vec<u8>, (u32, u32), Option<(u32, u32, Vec<u8>)>)> {
    picture_of(img.data.as_ref()?, img.width(), img.height(), img.texture_descriptor.format, nvf_play::window_shot::HdrScale::now())
}

/// [`picture`] of `px` (`w`×`h` pixels of `format`), with the window blit's HDR scale `hdr`.
#[allow(clippy::type_complexity)]
fn picture_of(
    px: &[u8],
    w: u32,
    h: u32,
    format: bevy::render::render_resource::TextureFormat,
    hdr: nvf_play::window_shot::HdrScale,
) -> Option<(Vec<u8>, (u32, u32), Option<(u32, u32, Vec<u8>)>)> {
    let rgb = match nvf_play::window_shot::rgb8(px, w, h, format, hdr) {
        Ok(rgb) => rgb,
        Err(e) => {
            warn!("report form: screenshot {w}x{h} {format:?}: {e}");
            return None;
        }
    };
    let mut max_w = SHOT_WIDTH;
    let (png, sw, sh) = loop {
        let (sw, sh, small) = scaled_rgb(w, h, &rgb, max_w)?;
        let png = encode_png(&small, sw, sh)?;
        if png.len() <= MAX_SHOT || sw <= THUMB_WIDTH {
            break (png, sw, sh);
        }
        max_w = sw / 2;
    };
    let thumb = scaled_rgb(w, h, &rgb, THUMB_WIDTH).map(|(tw, th, t)| (tw, th, t.as_chunks::<3>().0.iter().flat_map(|[r, g, b]| [*r, *g, *b, 255]).collect()));
    Some((png, (sw, sh), thumb))
}

/// `rgb` (`w`×`h`, tight RGB) shrunk by a whole factor (the mean of each block) to at most
/// `max_w` wide.
fn scaled_rgb(w: u32, h: u32, rgb: &[u8], max_w: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || rgb.len() < w * h * 3 {
        return None;
    }
    let f = w.div_ceil(max_w.max(1) as usize).max(1);
    let (nw, nh) = (w / f, h / f);
    if nw == 0 || nh == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(nw * nh * 3);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 3];
            for dy in 0..f {
                let row = (y * f + dy) * w;
                for dx in 0..f {
                    let i = (row + x * f + dx) * 3;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u32::from(rgb[i + c]);
                    }
                }
            }
            let n = (f * f) as u32;
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    Some((nw as u32, nh as u32, out))
}

fn encode_png(rgb: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    let mut wr = e.write_header().ok()?;
    wr.write_image_data(rgb).ok()?;
    wr.finish().ok()?;
    Some(out)
}

/// The keys while the form is open.
fn keys((mut typed, switching): (MessageReader<KeyboardInput>, Option<Res<nvf_play::pad::SwitchingInput>>), held: nvf_play::pad::ActionButtons<KeyCode>, mut form: ResMut<Form>, mut commands: Commands, mut saves: MessageWriter<nvf_play::save::SaveRequest>, real: Res<Time<Real>>) {
    let held = held.snapshot();
    let events: Vec<KeyboardInput> = typed.read().filter(|k| k.state.is_pressed() && switching.as_ref().is_none_or(|s| s.allows(k))).cloned().collect();
    let ctrl = held.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let other_mods = held.any_pressed([KeyCode::AltLeft, KeyCode::AltRight, KeyCode::SuperLeft, KeyCode::SuperRight]);
    // AltGr types letters (`@` on a Spanish keyboard, `Ñ` on US-International); Windows
    // reports it as the right Alt with a left Ctrl held (#9028).
    let alt_gr = held.pressed(KeyCode::AltRight) && !held.any_pressed([KeyCode::SuperLeft, KeyCode::SuperRight]);
    for k in events {
        match (&form.phase, &k.logical_key) {
            (Phase::Open | Phase::Sent, Key::Escape) => {
                close(&mut form, &mut commands);
                return;
            }
            (Phase::Open, Key::Enter) if ctrl => {
                send(&mut form, &mut saves, real.elapsed_secs_f64());
            }
            (Phase::Open, Key::Tab) => {
                form.on_contact = !form.on_contact && form.ticks[Tick::Contact as usize];
                form.dirty = true;
            }
            (Phase::Open, Key::Backspace) => {
                let (text, caret, _) = form.field();
                if caret::backspace(text, caret) {
                    form.dirty = true;
                }
            }
            (Phase::Open, Key::Delete) => {
                let (text, caret, _) = form.field();
                if caret::delete(text, caret) {
                    form.dirty = true;
                }
            }
            (Phase::Open, Key::Enter) if !form.on_contact => {
                let (text, caret, cap) = form.field();
                if caret::insert(text, caret, "\n", cap) {
                    form.dirty = true;
                }
            }
            (Phase::Open, key @ (Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End)) => {
                let key = key.clone();
                let (text, caret, _) = form.field();
                let to = caret::moved(text, *caret, &key, ctrl);
                if to != *caret {
                    *caret = to;
                    form.dirty = true;
                }
            }
            (Phase::Open, _) if alt_gr || (!ctrl && !other_mods) => {
                let Some(t) = k.text.as_deref().filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control())) else { continue };
                let (text, caret, cap) = form.field();
                if caret::insert(text, caret, t, cap) {
                    form.dirty = true;
                }
            }
            _ => {}
        }
    }
    // A controller's B (or Start) is Esc only as a pressed key (`nvf_play::pad::menu_keys`),
    // with no typed event: it closes the form too ([design]: the controller backs
    // out of every page of the pause menu). A real Esc has closed it above.
    if held.just_pressed(KeyCode::Escape) {
        close(&mut form, &mut commands);
    }
}

/// A click on the form.
fn clicks(pressed: Query<(&PointerState, &FormAct), Changed<PointerState>>, mut form: ResMut<Form>, mut commands: Commands, mut saves: MessageWriter<nvf_play::save::SaveRequest>, real: Res<Time<Real>>) {
    let Some(act) = pressed.iter().find(|(s, _)| **s == PointerState::Pressed).map(|(_, a)| *a) else { return };
    match (act, &form.phase) {
        (FormAct::Close, Phase::Open | Phase::Sent) => close(&mut form, &mut commands),
        (FormAct::Send, Phase::Open) => send(&mut form, &mut saves, real.elapsed_secs_f64()),
        (FormAct::Category(i), Phase::Open) => form.category = i,
        (FormAct::Tick(t), Phase::Open) if form.available(t) => {
            form.ticks[t as usize] = !form.ticks[t as usize];
            if t == Tick::Contact {
                let on = form.ticks[t as usize];
                form.focus(on);
            }
        }
        (FormAct::Description, Phase::Open) => form.focus(false),
        (FormAct::Contact, Phase::Open) => form.focus(true),
        _ => return,
    }
    form.dirty = true;
}

/// The test aid's filling and sending (module notes).
fn test_aid(mut form: ResMut<Form>, real: Res<Time<Real>>, mut saves: MessageWriter<nvf_play::save::SaveRequest>) {
    if form.aid_done || !matches!(form.phase, Phase::Open) || real.elapsed_secs_f64() - form.opened_at < 1.0 {
        return;
    }
    let Ok(v) = std::env::var("NVF_PLAY_TEST_REPORT_FORM") else { return };
    form.aid_done = true;
    let mut items = v.split('|');
    form.description = items.next().unwrap_or_default().to_string();
    for item in items {
        match item.trim() {
            "save" => form.ticks[Tick::Save as usize] = true,
            i if i.starts_with("contact=") => {
                form.ticks[Tick::Contact as usize] = true;
                form.contact = i["contact=".len()..].to_string();
            }
            i if i.starts_with("category=") => {
                if let Some(n) = CATEGORIES.iter().position(|(id, _)| *id == &i["category=".len()..]) {
                    form.category = n;
                }
            }
            other => warn!("test aid NVF_PLAY_TEST_REPORT_FORM: {other:?} is not save, contact=<name> or category=<id>"),
        }
    }
    form.description_caret = form.description.len();
    form.contact_caret = form.contact.len();
    info!("test aid NVF_PLAY_TEST_REPORT_FORM: the form filled and sent");
    send(&mut form, &mut saves, real.elapsed_secs_f64());
}

fn close(form: &mut Form, commands: &mut Commands) {
    if !matches!(form.phase, Phase::Open | Phase::Sent) {
        return;
    }
    info!("report form: closed");
    form.phase = Phase::Closed;
    form.closing = true;
    form.dirty = true;
    OPEN.store(false, Ordering::Relaxed);
    commands.queue(|w: &mut World| {
        let roots: Vec<Entity> = w.query_filtered::<Entity, With<FormRoot>>().iter(w).collect();
        for e in roots {
            w.despawn(e);
        }
    });
}

/// Send was chosen: write the save first if it is ticked, else send now.
fn send(form: &mut Form, saves: &mut MessageWriter<nvf_play::save::SaveRequest>, now: f64) {
    form.dirty = true;
    if form.description.trim().is_empty() {
        form.status = tr("Write what went wrong first.").into();
        return;
    }
    if let Err(why) = &form.endpoint.0 {
        form.status = why.clone();
        return;
    }
    form.save = None;
    if form.ticked(Tick::Save) {
        let dir = EngineHome::user().map(|h| h.reports().join("form"));
        let made = dir.as_ref().is_some_and(|d| fnv_install::guard_write(d, None).is_ok() && std::fs::create_dir_all(d).is_ok());
        if let (Some(dir), true) = (dir, made) {
            let stamp = crate::crash::stamp(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
            let path = dir.join(format!("report-{stamp}-{}.{}", std::process::id(), fnv_save::EXTENSION));
            saves.write(nvf_play::save::SaveRequest { name: path.to_string_lossy().into_owned(), kind: fnv_save::SaveKind::Manual });
            form.status = tr("Writing the save...").into();
            form.phase = Phase::Saving(path, now);
            return;
        }
        form.status = tr("The save could not be written; sending without it.").into();
    }
    start_sending(form);
}

/// The form's fields that say which nightly or profiler build `build` is, as the session summary does: the
/// bare build id (`20261210.1`), left out when the nightly was built without one; nothing
/// at all on a stable build.
fn build_fields(build: &nvf_build::Build) -> Vec<(&'static str, String)> {
    if build.channel == nvf_build::Channel::Stable {
        return Vec::new();
    }
    let mut fields = vec![("channel", build.channel.as_str().to_string())];
    if let Some(id) = build.id.as_deref().filter(|i| !i.is_empty()) {
        fields.push(("build_id", id.to_string()));
    }
    fields
}

fn start_sending(form: &mut Form) {
    let Ok(url) = form.endpoint.0.clone() else { return };
    let identity = super::active().map(super::identity);
    let mut fields: Vec<(&'static str, String)> = vec![
        ("description", super::redact(&form.description)),
        ("category", CATEGORIES[form.category].0.to_string()),
        ("build", env!("CARGO_PKG_VERSION").to_string()),
    ];
    // A nightly says which one (docs/design/nightly-channel.md §8); a stable report is as before.
    fields.extend(build_fields(nvf_build::this()));
    if form.ticked(Tick::Contact) && !form.contact.trim().is_empty() {
        fields.push(("contact", form.contact.trim().to_string()));
    }
    if let Some((id, _)) = &identity {
        fields.push(("install_id", id.clone()));
    }
    let mut files: Vec<(&'static str, &'static str, &'static str, Vec<u8>)> = Vec::new();
    let p = &form.parts;
    if form.ticked(Tick::Session) {
        if let Some(b) = &p.summary {
            files.push(("summary", "summary.json.gz", "application/gzip", b.clone()));
        }
        if let Some(b) = &p.snapshot {
            files.push(("snapshot", "snapshot.json.gz", "application/gzip", b.clone()));
        }
    }
    if form.ticked(Tick::Log) {
        if let Some(b) = &p.log {
            files.push(("log", "log.txt.gz", "application/gzip", b.clone()));
        }
        if let Some(b) = &p.recorder {
            files.push(("recorder", "recorder.jsonl.gz", "application/gzip", b.clone()));
        }
    }
    if form.ticked(Tick::Screenshot) {
        if let Some(b) = &p.screenshot {
            files.push(("screenshot", "screenshot.png", "image/png", b.clone()));
        }
    }
    if let Some(b) = form.save.take() {
        files.push(("save", "report.nvfsave", "application/octet-stream", b));
    }
    let names: Vec<String> = files.iter().map(|(n, _, _, b)| format!("{n} {}", size_text(b.len()))).collect();
    info!(
        "report form: sending to {url} ({}, description {} characters{}{})",
        CATEGORIES[form.category].0,
        form.description.chars().count(),
        if fields.iter().any(|(n, _)| *n == "contact") { ", contact" } else { "" },
        if names.is_empty() { String::new() } else { format!(", {}", names.join(", ")) }
    );
    form.status = tr("Sending...").into();
    form.phase = Phase::Sending;
    let out = form.result.clone();
    *out.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let spawned = std::thread::Builder::new().name("nvf-report-form".into()).spawn(move || {
        let mut parts: Vec<(&str, &str, &str, &[u8])> = fields.iter().map(|(n, v)| (*n, "", "", v.as_bytes())).collect();
        parts.extend(files.iter().map(|(n, f, t, b)| (*n, *f, *t, b.as_slice())));
        let (body, ctype) = upload::multipart(&parts);
        let answer = upload::http::post_for(&format!("{url}/v1/report"), &body, &ctype, identity.as_ref().map(|(_, t)| t.as_str()));
        *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(answer_of(answer));
    });
    if spawned.is_err() {
        *form.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(Err(tr("Could not start sending.").into()));
    }
}

/// The server's answer to a hand report: its reference, or what to tell the player (§5.1).
fn answer_of(answer: Option<(u16, Vec<u8>)>) -> Result<String, String> {
    let Some((status, body)) = answer else { return Err(tr("No answer from the server (offline?). Try again later.").into()) };
    let text = String::from_utf8_lossy(&body);
    match status {
        200..=299 => serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("ref").and_then(|r| r.as_str()).map(str::to_string))
            .ok_or_else(|| trf("The server took it but sent no reference ({status})", &[("status", &status)])),
        413 => Err(tr("Too large for the server: untick the save or the screenshot.").into()),
        429 => Err(tr("This PC has sent as many reports today as the server takes. Try again tomorrow.").into()),
        503 => Err(tr("Reports are switched off on the server for now.").into()),
        403 => Err(tr("This build can no longer send reports; update NVForever.").into()),
        _ => Err(trf("The server refused it ({status}): {answer}", &[("status", &status), ("answer", &text.chars().take(200).collect::<String>())])),
    }
}

/// The save written, the answer come.
fn progress(mut form: ResMut<Form>, mut done: MessageReader<nvf_play::save::SaveDone>, real: Res<Time<Real>>) {
    match &form.phase {
        Phase::Saving(path, since) => {
            let path = path.clone();
            let mut finished = None;
            for d in done.read() {
                if d.path == path {
                    finished = Some(d.result.clone());
                }
            }
            let timed_out = real.elapsed_secs_f64() - since > SAVE_WAIT_SECS;
            if finished.is_none() && !timed_out {
                return;
            }
            match finished {
                Some(Ok(())) => match std::fs::read(&path) {
                    Ok(b) if b.len() <= MAX_SAVE => {
                        info!("report form: save written for the report ({})", size_text(b.len()));
                        form.save = Some(b);
                    }
                    Ok(b) => {
                        warn!("report form: the save is {} (over {}); sent without it", size_text(b.len()), size_text(MAX_SAVE));
                        form.status = tr("The save is too large to send; sending without it.").into();
                    }
                    Err(e) => warn!("report form: the save could not be read: {e}"),
                },
                Some(Err(e)) => {
                    warn!("report form: no save for the report: {e}");
                    form.status = trf("No save ({why}); sending without it.", &[("why", &e)]);
                }
                None => warn!("report form: the save did not come within {SAVE_WAIT_SECS} s; sent without it"),
            }
            let _ = std::fs::remove_file(&path);
            start_sending(&mut form);
            form.dirty = true;
        }
        Phase::Sending => {
            let Some(r) = form.result.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
            match r {
                Ok(reference) => {
                    info!("report form: sent, reference {reference}");
                    form.status = trf("Sent. Thank you! Your reference is {reference}; quote it if you open an issue.", &[("reference", &reference)]);
                    form.phase = Phase::Sent;
                }
                Err(why) => {
                    warn!("report form: could not send: {why}");
                    form.status = why;
                    form.phase = Phase::Open;
                }
            }
            form.dirty = true;
        }
        _ => {}
    }
}

const PANEL_WIDTH: f32 = 1000.0;
const TEXT: f32 = 17.0;

fn text_bundle(s: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(s), form_font(size), TextColor(color), FallbackText)
}

/// The form's letters: the menus' sharp font (`nvf_play::vector_font`; Latin with its
/// accented letters, and Cyrillic), in every language. Bevy's own font has only the 95
/// ASCII letters [observed: bevy_text 0.20.1 `FiraMono-subset.ttf`, its `cmap`], so a typed
/// `ñ`, `é` or `ß` was kept but not drawn (#9028). The sharp font has no Chinese or Korean
/// letters: every text of the form is a [`FallbackText`], which adds a font that has (#9748).
fn form_font(size: f32) -> TextFont {
    TextFont { font_size: font_units(size), ..default() }.with_font(nvf_play::vector_font::FONT_HANDLE)
}

/// Draw the form again when it changed.
fn draw(mut commands: Commands, mut form: ResMut<Form>, roots: Query<Entity, With<FormRoot>>, fonts: Option<ResMut<Assets<bevy::text::Font>>>) {
    if !std::mem::take(&mut form.dirty) {
        return;
    }
    if let Some(mut fonts) = fonts {
        nvf_play::vector_font::ensure_font(&mut fonts);
    }
    for e in &roots {
        commands.entity(e).despawn();
    }
    if matches!(form.phase, Phase::Closed | Phase::Shooting(_)) {
        return;
    }
    let f = &*form;
    let (bright, dim, faint) = (amber(255.0), amber(170.0), amber(90.0));
    let open = matches!(f.phase, Phase::Open);
    let full = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() };
    commands.spawn((FormRoot, full, nvf_play::pause::form_shade(), GlobalZIndex(nvf_play::pause::FORM_Z))).with_children(|root| {
        let panel = Node {
            width: u(PANEL_WIDTH),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(u(18.0)),
            row_gap: u(8.0),
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        };
        root.spawn((panel, nvf_play::pause::form_panel(), BorderColor::all(dim))).with_children(|p| {
            p.spawn(text_bundle(tr("Send a report"), TEXT * 1.6, bright));
            p.spawn(text_bundle(tr("What went wrong? What did you do, what happened, and what did you expect?"), TEXT, dim));
            // The description.
            let focused = open && !f.on_contact;
            let shown = caret::window(&f.description, f.description_caret, SHOWN_BEFORE, SHOWN);
            p.spawn((
                UiButton,
                FormAct::Description,
                Node { min_height: u(130.0), max_height: u(300.0), overflow: Overflow::clip(), padding: UiRect::all(u(8.0)), border: UiRect::all(Val::Px(1.0)), ..default() },
                BorderColor::all(if open && !f.on_contact { bright } else { faint }),
            ))
            .with_children(|d| {
                if f.description.is_empty() && !focused {
                    d.spawn((text_bundle(tr("Click here and type"), TEXT, faint), Node { width: Val::Percent(100.0), ..default() }));
                } else {
                    field_text(d, Node { width: Val::Percent(100.0), ..default() }, shown, focused, bright);
                }
            });
            // The category.
            p.spawn(Node { flex_direction: FlexDirection::Row, column_gap: u(10.0), align_items: AlignItems::Center, ..default() }).with_children(|r| {
                r.spawn(text_bundle(tr("Category:"), TEXT, dim));
                for (i, (_, name)) in CATEGORIES.iter().enumerate() {
                    let chosen = i == f.category;
                    r.spawn((
                        UiButton,
                        FormAct::Category(i),
                        Node { padding: UiRect::axes(u(8.0), u(3.0)), border: UiRect::all(Val::Px(1.0)), ..default() },
                        BorderColor::all(if chosen { bright } else { faint }),
                        BackgroundColor(if chosen { amber(40.0) } else { Color::NONE }),
                    ))
                    .with_children(|b| {
                        b.spawn(text_bundle(tr(name), TEXT, if chosen { bright } else { dim }));
                    });
                }
            });
            // The tick boxes.
            for t in TICKS {
                if !f.available(t) {
                    continue;
                }
                p.spawn(Node { flex_direction: FlexDirection::Column, row_gap: u(4.0), ..default() }).with_children(|row| {
                    row.spawn((UiButton, FormAct::Tick(t), Node { flex_direction: FlexDirection::Row, column_gap: u(8.0), ..default() })).with_children(|b| {
                        b.spawn(text_bundle(if f.ticked(t) { "[x]" } else { "[ ]" }, TEXT, bright));
                        b.spawn(text_bundle(f.label(t), TEXT, if f.ticked(t) { bright } else { dim }));
                    });
                    if t == Tick::Screenshot && f.ticked(t) {
                        if let Some(h) = &f.thumb {
                            row.spawn((ImageNode::new(h.clone()), Node { width: u(240.0), height: u(135.0), margin: UiRect::left(u(34.0)), ..default() }));
                        }
                    }
                    if t == Tick::Contact && f.ticked(t) {
                        let focused = open && f.on_contact;
                        row.spawn((
                            UiButton,
                            FormAct::Contact,
                            Node { margin: UiRect::left(u(34.0)), width: u(360.0), padding: UiRect::all(u(4.0)), border: UiRect::all(Val::Px(1.0)), ..default() },
                            BorderColor::all(if focused { bright } else { faint }),
                        ))
                        .with_children(|c| {
                            field_text(c, Node::default(), caret::window(&f.contact, f.contact_caret, MAX_CONTACT, MAX_CONTACT), focused, bright);
                        });
                    }
                });
            }
            p.spawn(text_bundle(
                tr("Sending this is your consent for this report only; it does not turn reports on. The report is kept private and used only to fix bugs."),
                TEXT * 0.85,
                dim,
            ));
            let total = if f.ticked(Tick::Save) && f.save.is_none() {
                trf("To send: about {size} and the save", &[("size", &size_text(f.total()))])
            } else {
                trf("To send: about {size}", &[("size", &size_text(f.total()))])
            };
            p.spawn(text_bundle(total, TEXT, dim));
            if let Err(why) = &f.endpoint.0 {
                p.spawn(text_bundle(why.clone(), TEXT, bright));
            }
            if !f.status.is_empty() {
                p.spawn(text_bundle(f.status.clone(), TEXT, bright));
            }
            // The buttons.
            p.spawn(Node { flex_direction: FlexDirection::Row, column_gap: u(16.0), justify_content: JustifyContent::FlexEnd, ..default() }).with_children(|r| {
                let mut button = |act: FormAct, label: &str, on: bool| {
                    r.spawn((
                        UiButton,
                        act,
                        Node { padding: UiRect::axes(u(14.0), u(5.0)), border: UiRect::all(Val::Px(1.0)), ..default() },
                        BorderColor::all(if on { bright } else { faint }),
                        BackgroundColor(if on { amber(40.0) } else { Color::NONE }),
                    ))
                    .with_children(|b| {
                        b.spawn(text_bundle(label, TEXT, if on { bright } else { faint }));
                    });
                };
                match f.phase {
                    Phase::Sent => button(FormAct::Close, &trf("Close  {key}", &[("key", &"Esc")]), true),
                    Phase::Open => {
                        button(FormAct::Send, &trf("Send  {key}", &[("key", &"Ctrl+Enter")]), f.endpoint.0.is_ok() && !f.description.trim().is_empty());
                        button(FormAct::Close, &trf("Cancel  {key}", &[("key", &nvf_play::pad::hint_name(&[KeyCode::Escape], nvf_play::pad::PAUSE_AT))]), true);
                    }
                    _ => button(FormAct::Close, tr("Sending..."), false),
                }
            });
        });
    });
}

/// The description's characters shown at most, and how many of them before the caret
/// [our choice: the box holds about this much].
const SHOWN: usize = 1200;
const SHOWN_BEFORE: usize = 900;

/// A field's text with its caret: the text before it, the character it stands before (a
/// space at a line's end) lit, then the rest. Unfocused, the text alone.
fn field_text(p: &mut ChildSpawnerCommands, node: Node, (before, under, after): (String, String, String), focused: bool, color: Color) {
    if !focused {
        p.spawn((text_bundle(format!("{before}{under}{after}"), TEXT, color), node));
        return;
    }
    let font = form_font(TEXT);
    let under = if under.is_empty() || under == "\n" { format!(" {under}") } else { under };
    let mut chars = under.chars();
    let lit = chars.next().map(String::from).unwrap_or_default();
    let rest: String = chars.collect();
    p.spawn((text_bundle(before, TEXT, color), node)).with_children(|t| {
        t.spawn((TextSpan::new(lit), font.clone(), TextColor(Color::BLACK), bevy::text::TextBackgroundColor(color), FallbackText));
        t.spawn((TextSpan::new(format!("{rest}{after}")), font, TextColor(color), FallbackText));
    });
}

/// Editing a field at its caret: a byte offset into the text, kept on a character boundary.
mod caret {
    use bevy::input::keyboard::Key;

    /// `at` on a character boundary of `s`, at most its end.
    pub fn clamp(s: &str, at: usize) -> usize {
        let mut at = at.min(s.len());
        while !s.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    /// Put `text` in at the caret, while the field is under `cap` characters; the caret
    /// follows it. Whether anything went in.
    pub fn insert(s: &mut String, at: &mut usize, text: &str, cap: usize) -> bool {
        *at = clamp(s, *at);
        let room = cap.saturating_sub(s.chars().count());
        let mut changed = false;
        for c in text.chars().take(room) {
            s.insert(*at, c);
            *at += c.len_utf8();
            changed = true;
        }
        changed
    }

    /// Take the character before the caret.
    pub fn backspace(s: &mut String, at: &mut usize) -> bool {
        *at = clamp(s, *at);
        let Some(c) = s[..*at].chars().next_back() else { return false };
        *at -= c.len_utf8();
        s.remove(*at);
        true
    }

    /// Take the character after the caret.
    pub fn delete(s: &mut String, at: &mut usize) -> bool {
        *at = clamp(s, *at);
        if *at >= s.len() {
            return false;
        }
        s.remove(*at);
        true
    }

    fn line_start(s: &str, at: usize) -> usize {
        s[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(s: &str, at: usize) -> usize {
        s[at..].find('\n').map_or(s.len(), |i| at + i)
    }

    /// The offset `col` characters into the line starting at `start`, or its end.
    fn column(s: &str, start: usize, col: usize) -> usize {
        let end = line_end(s, start);
        s[start..end].char_indices().nth(col).map_or(end, |(i, _)| start + i)
    }

    /// Where a movement key takes the caret (Ctrl with Home/End: the field's start/end).
    /// Up on the first line goes to the start, Down on the last to the end.
    pub fn moved(s: &str, at: usize, key: &Key, ctrl: bool) -> usize {
        let at = clamp(s, at);
        match key {
            Key::ArrowLeft => s[..at].chars().next_back().map_or(at, |c| at - c.len_utf8()),
            Key::ArrowRight => s[at..].chars().next().map_or(at, |c| at + c.len_utf8()),
            Key::Home if ctrl => 0,
            Key::End if ctrl => s.len(),
            Key::Home => line_start(s, at),
            Key::End => line_end(s, at),
            Key::ArrowUp => {
                let start = line_start(s, at);
                if start == 0 {
                    return 0;
                }
                column(s, line_start(s, start - 1), s[start..at].chars().count())
            }
            Key::ArrowDown => {
                let end = line_end(s, at);
                if end == s.len() {
                    return s.len();
                }
                column(s, end + 1, s[line_start(s, at)..at].chars().count())
            }
            _ => at,
        }
    }

    /// What of `s` is shown, around the caret: at most `shown` characters, `before` of them
    /// before it when the text is long ("..." marks a cut end). The text before the caret,
    /// the character it stands before (empty at the end), and the rest.
    pub fn window(s: &str, at: usize, before: usize, shown: usize) -> (String, String, String) {
        let at = clamp(s, at);
        let count = s.chars().count();
        let caret = s[..at].chars().count();
        let first = caret.saturating_sub(before).min(count.saturating_sub(shown));
        let byte = |n: usize| s.char_indices().nth(n).map_or(s.len(), |(i, _)| i);
        let (b0, b1) = (byte(first), byte(first + shown));
        let under_end = s[at..].chars().next().map_or(at, |c| at + c.len_utf8());
        let end = b1.max(under_end);
        let lead = if first > 0 { "..." } else { "" };
        let tail = if end < s.len() { "..." } else { "" };
        (format!("{lead}{}", &s[b0..at]), s[at..under_end].to_string(), format!("{}{tail}", &s[under_end..end]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::TextureFormat;
    use nvf_play::window_shot::HdrScale;

    #[test]
    fn a_nightly_report_sends_the_bare_build_id() {
        let stable = nvf_build::Build::from_vars("0.9.2", None, Some("20261210.1"));
        assert!(build_fields(&stable).is_empty());
        let nightly = nvf_build::Build::from_vars("0.9.2", Some("nightly"), Some("20261210.1"));
        assert_eq!(build_fields(&nightly), vec![("channel", "nightly".to_string()), ("build_id", "20261210.1".to_string())]);
        // A nightly built without an id says it is one and sends no id.
        let bare = nvf_build::Build::from_vars("0.9.2", Some("nightly"), None);
        assert_eq!(build_fields(&bare), vec![("channel", "nightly".to_string())]);
        let profiler = nvf_build::Build::from_vars("0.9.2", Some("profiler"), Some("20261210.1"));
        assert_eq!(build_fields(&profiler), vec![("channel", "profiler".to_string()), ("build_id", "20261210.1".to_string())]);
    }

    #[test]
    fn switching_escape_keeps_the_report_open_until_a_fresh_escape() {
        use bevy::input::ButtonState;
        use nvf_play::bindings::{Bindings, InputDevice};
        let mut bindings = Bindings::default();
        bindings.device = InputDevice::Controller;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::input::InputPlugin, nvf_play::pad::InputSwitchPlugin))
            .insert_resource(bindings)
            .insert_resource(Form { phase: Phase::Open, ..default() })
            .add_message::<nvf_play::save::SaveRequest>().add_systems(Update, keys);
        let escape = KeyboardInput { key_code: KeyCode::Escape, logical_key: Key::Escape, state: ButtonState::Pressed, text: None, repeat: false, window: Entity::PLACEHOLDER };
        app.world_mut().write_message(escape.clone());
        app.update();
        assert_eq!(app.world().resource::<Bindings>().device, InputDevice::KeyboardMouse);
        assert!(matches!(app.world().resource::<Form>().phase, Phase::Open));
        app.world_mut().write_message(KeyboardInput { state: ButtonState::Released, ..escape.clone() });
        app.update();
        app.world_mut().write_message(escape);
        app.update();
        assert!(matches!(app.world().resource::<Form>().phase, Phase::Closed));
    }

    #[test]
    fn a_controllers_b_closes_the_report() {
        // B is Esc as a pressed key only (`nvf_play::pad::menu_keys`): no typed event. The
        // key state is set by hand (no InputPlugin, which clears a press made between two
        // updates at the start of the next).
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<KeyboardInput>()
            .insert_resource(Form { phase: Phase::Open, ..default() })
            .add_message::<nvf_play::save::SaveRequest>()
            .add_systems(Update, keys);
        app.update();
        assert!(matches!(app.world().resource::<Form>().phase, Phase::Open));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
        app.update();
        assert!(matches!(app.world().resource::<Form>().phase, Phase::Closed));
    }

    #[test]
    fn the_last_lines_of_a_log() {
        assert_eq!(last_lines("a\nb\nc\n", 2), ("b\nc", 2));
        assert_eq!(last_lines("a\nb\nc", 5), ("a\nb\nc", 3));
        assert_eq!(last_lines("", 3).0, "");
    }

    #[test]
    fn a_screenshot_is_shrunk_by_whole_blocks_and_swapped_to_rgb() {
        // 4x2 BGRA: blue pixels.
        let px: Vec<u8> = (0..8).flat_map(|_| [255, 0, 0, 255]).collect();
        let rgb = nvf_play::window_shot::rgb8(&px, 4, 2, TextureFormat::Bgra8UnormSrgb, HdrScale::default()).unwrap();
        let (w, h, rgb) = scaled_rgb(4, 2, &rgb, 2).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgb, vec![0, 0, 255, 0, 0, 255]);
        assert!(encode_png(&rgb, w, h).is_some_and(|p| p.starts_with(b"\x89PNG")));
    }

    /// The PNG's pixels, decoded.
    fn png_rgb(png: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        (info.width, info.height, buf)
    }

    /// HDR output on (#8616): the window is fp16 scRGB, the picture's white scaled to the
    /// HUD's 200 nits (x2.5) and its 0..1 decoded with gamma 2.2; the report still gets a
    /// PNG, and it shows the SDR picture (made-up pixels).
    #[test]
    fn an_hdr_fp16_window_gives_a_screenshot() {
        let hdr = HdrScale { scale: 2.5, gamma22: true };
        let f16 = |v: f32| -> [u8; 2] {
            // Exact binary16 of the made-up values below (normal, 10-bit fraction).
            let b = v.to_bits();
            ((((b >> 23) & 0xFF) as u16 + 15 - 127) << 10 | ((b >> 13) & 0x3FF) as u16).to_le_bytes()
        };
        // White (1.0 x 2.5) and mid-grey (0.5^2.2 x 2.5, rounded to binary16) side by side, 2x1.
        let px: Vec<u8> = [[2.5, 2.5, 2.5, 1.0], [0.5441, 0.5441, 0.5441, 1.0]].iter().flat_map(|p| p.iter().flat_map(|&c| f16(c))).collect();
        let (png, size, thumb) = picture_of(&px, 2, 1, TextureFormat::Rgba16Float, hdr).expect("a picture");
        assert_eq!(size, (2, 1));
        let (_, _, rgb) = png_rgb(&png);
        assert_eq!(&rgb[..3], &[255, 255, 255]);
        assert!(rgb[3..].iter().all(|&c| c.abs_diff(128) <= 1), "{rgb:?}");
        assert!(thumb.is_some());
    }

    /// A 10-bit window (`Rgb10a2Unorm`) gives a PNG too.
    #[test]
    fn a_ten_bit_window_gives_a_screenshot() {
        let word = |r: u32, g: u32, b: u32| (r | (g << 10) | (b << 20) | (3 << 30)).to_le_bytes();
        let px: Vec<u8> = [word(1023, 0, 0), word(0, 1023, 512)].concat();
        let (png, size, _) = picture_of(&px, 2, 1, TextureFormat::Rgb10a2Unorm, HdrScale::default()).expect("a picture");
        assert_eq!(size, (2, 1));
        assert_eq!(png_rgb(&png).2, vec![255, 0, 0, 0, 255, 128]);
    }

    #[test]
    fn an_unreadable_format_goes_without() {
        assert!(picture_of(&[0; 4], 1, 1, TextureFormat::R32Float, HdrScale::default()).is_none());
    }

    #[test]
    fn the_server_answer_becomes_a_reference_or_a_reason() {
        assert_eq!(answer_of(Some((202, br#"{"id":"x","ref":"R-K7Q2M9TB"}"#.to_vec()))), Ok("R-K7Q2M9TB".to_string()));
        assert!(answer_of(Some((429, Vec::new()))).unwrap_err().contains("as many reports today"));
        assert!(answer_of(Some((413, Vec::new()))).unwrap_err().contains("untick"));
        assert!(answer_of(None).unwrap_err().contains("No answer"));
        assert!(answer_of(Some((400, b"description required".to_vec()))).unwrap_err().contains("description required"));
    }

    #[test]
    fn a_long_description_shows_around_the_caret() {
        let w = |s: &str, at, b, n| caret::window(s, at, b, n);
        assert_eq!(w("abc", 3, 4, 5), ("abc".into(), "".into(), "".into()));
        // At the end: its last characters, as before the caret.
        assert_eq!(w("abcdef", 6, 2, 3), ("...def".into(), "".into(), "".into()));
        assert_eq!(w("abcdef", 0, 2, 3), ("".into(), "a".into(), "bc...".into()));
        assert_eq!(w("abcdefgh", 4, 2, 4), ("...cd".into(), "e".into(), "f...".into()));
        assert_eq!(w("añb", 1, 4, 5), ("a".into(), "ñ".into(), "b".into()));
    }

    /// Run `keys` with these presses (Ctrl held when `ctrl`) on the form.
    fn press(form: Form, keys_down: &[(Key, Option<&str>)], ctrl: bool) -> Form {
        press_holding(form, keys_down, if ctrl { &[KeyCode::ControlLeft] } else { &[] })
    }

    /// Run `keys` with these presses, `held` held, on the form.
    fn press_holding(form: Form, keys_down: &[(Key, Option<&str>)], held: &[KeyCode]) -> Form {
        use bevy::input::ButtonState;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins).init_resource::<ButtonInput<KeyCode>>().add_message::<KeyboardInput>().insert_resource(form).add_message::<nvf_play::save::SaveRequest>().add_systems(Update, keys);
        for k in held {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(*k);
        }
        for (key, text) in keys_down {
            app.world_mut().write_message(KeyboardInput { key_code: KeyCode::Unidentified(bevy::input::keyboard::NativeKeyCode::Unidentified), logical_key: key.clone(), state: ButtonState::Pressed, text: text.map(Into::into), repeat: false, window: Entity::PLACEHOLDER });
        }
        app.update();
        app.world_mut().remove_resource::<Form>().unwrap()
    }

    fn typed(s: &str) -> (Key, Option<&str>) {
        (Key::Character(s.into()), Some(s))
    }

    #[test]
    fn alt_gr_types_and_ctrl_alone_does_not() {
        // AltGr is the right Alt with a left Ctrl on Windows (#9028).
        let f = Form { phase: Phase::Open, ..default() };
        let f = press_holding(f, &[typed("Ñ"), typed("@")], &[KeyCode::ControlLeft, KeyCode::AltRight]);
        assert_eq!(f.description, "Ñ@");
        let f = press_holding(f, &[typed("x")], &[KeyCode::ControlLeft]);
        assert_eq!(f.description, "Ñ@");
        let f = press_holding(f, &[typed("ñ")], &[]);
        assert_eq!(f.description, "Ñ@ñ");
    }

    #[test]
    fn the_form_draws_in_a_font_with_accented_letters() {
        assert_eq!(form_font(TEXT).font, bevy::text::FontSource::Handle(nvf_play::vector_font::FONT_HANDLE));
    }

    #[test]
    fn every_text_of_the_form_takes_the_chinese_and_korean_fallback() {
        // #9748: the sharp font has none of their letters.
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Form { phase: Phase::Open, description: "한글 中文".into(), ticks: [true; 5], dirty: true, ..default() })
            .add_systems(Update, draw);
        app.update();
        let world = app.world_mut();
        let texts = world.query_filtered::<(), Or<(With<Text>, With<TextSpan>)>>().iter(world).count();
        let marked = world.query_filtered::<(), (With<FallbackText>, With<TextFont>)>().iter(world).count();
        assert!(texts > 10);
        assert_eq!(marked, texts);
    }

    #[test]
    fn typing_in_the_middle_of_the_description() {
        let mut f = Form { phase: Phase::Open, description: "héllo wörld".into(), ..default() };
        f.description_caret = f.description.len();
        // Four left: before the "ö".
        let f = press(f, &[(Key::ArrowLeft, None), (Key::ArrowLeft, None), (Key::ArrowLeft, None), (Key::ArrowLeft, None), typed("ß"), typed("!")], false);
        assert_eq!(f.description, "héllo wß!örld");
        let f = press(f, &[(Key::Backspace, None), (Key::Delete, None)], false);
        assert_eq!(f.description, "héllo wßrld");
        let f = press(f, &[(Key::Home, None), (Key::ArrowRight, None), (Key::ArrowRight, None), (Key::Delete, None), (Key::Enter, None)], false);
        assert_eq!(f.description, "hé\nlo wßrld");
        assert_eq!(&f.description[f.description_caret..], "lo wßrld");
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let s = "abcd\nxy\nñpqrs";
        // From "c" (column 2) down: "xy" is shorter, its end; down again: column 2 of the last line.
        let at = caret::moved(s, 2, &Key::ArrowDown, false);
        assert_eq!(at, 7);
        let at2 = caret::moved(s, at, &Key::ArrowDown, false);
        assert_eq!(&s[at2..], "qrs");
        assert_eq!(caret::moved(s, at2, &Key::ArrowUp, false), 7);
        assert_eq!(caret::moved(s, 7, &Key::ArrowUp, false), 2);
        assert_eq!(caret::moved(s, 2, &Key::ArrowUp, false), 0);
        assert_eq!(caret::moved(s, at2, &Key::ArrowDown, false), s.len());
        assert_eq!(caret::moved(s, 6, &Key::End, false), 7);
        assert_eq!(caret::moved(s, 6, &Key::Home, false), 5);
        assert_eq!(caret::moved(s, 6, &Key::Home, true), 0);
        assert_eq!(caret::moved(s, 6, &Key::End, true), s.len());
    }

    #[test]
    fn each_field_keeps_its_caret_and_cap() {
        let mut f = Form { phase: Phase::Open, description: "abc".into(), contact: "zoë".into(), on_contact: true, ..default() };
        f.ticks[Tick::Contact as usize] = true;
        f.contact_caret = 2;
        f.description_caret = 1;
        let f = press(f, &[typed("ŭ"), (Key::Enter, None), (Key::Tab, None), typed("X")], false);
        assert_eq!(f.contact, "zoŭë");
        assert_eq!(f.description, "aXbc");
        let mut f = Form { phase: Phase::Open, on_contact: true, contact: "a".repeat(MAX_CONTACT - 1), ..default() };
        f.contact_caret = 0;
        let f = press(f, &[typed("éé")], false);
        assert_eq!(f.contact.chars().count(), MAX_CONTACT);
        assert!(f.contact.starts_with('é') && f.contact_caret == 'é'.len_utf8());
        // Ctrl+Home: the field's start.
        let mut f = Form { phase: Phase::Open, description: "a\nb".into(), ..default() };
        f.description_caret = 3;
        let f = press(f, &[(Key::Home, None)], true);
        assert_eq!(f.description_caret, 0);
        assert_eq!(f.description, "a\nb");
    }

    #[test]
    fn editing_past_the_ends_does_nothing() {
        let mut s = String::from("ñ");
        let mut at = 0;
        assert!(!caret::backspace(&mut s, &mut at));
        at = s.len();
        assert!(!caret::delete(&mut s, &mut at));
        assert_eq!(caret::clamp(&s, 1), 0);
        assert_eq!(caret::moved(&s, 0, &Key::ArrowLeft, false), 0);
        assert_eq!(caret::moved(&s, 2, &Key::ArrowRight, false), 2);
    }
}
