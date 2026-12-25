//! The visual preset editor (#5831, slice 1; the presets themselves:
//! docs/design/tonemapping-presets.md): a panel over the running game that edits the
//! active visual preset live, saves it to its file or as a new one, and reverts it. An
//! addition of NVForever's, not the original game's [design].
//!
//! - **One look, no second path** [design]: the edits are a draft in
//!   [`TonePresets::draft`], which every lookup returns in the active preset's place, so
//!   each consumer (grading, bloom, post) shows them as it shows a preset. Revert drops the
//!   draft and the look is the saved one again, to the bit. Picking a preset drops it too;
//!   the editor's presets row waits while there are unsaved edits.
//! - **Save** writes the active preset's own file in place (`draft::save`); built-in
//!   presets, a file with keys this build does not read and a file changed on disk since it
//!   was read are refused (Duplicate keeps them). Save is on whenever there are edits: on a
//!   built-in preset it opens a notice that says why and offers Duplicate (#7667). **Duplicate** writes a new file in the
//!   Tonemapping folder under a new name and makes it active through the Graphics row, so
//!   the pick is kept as the row keeps it.
//! - **The panel** (`panel`, drawn with `nvf_play::tool_kit` on the tool panel,
//!   `crate::tool_panel`) only asks: it pushes [`Intent`]s, which [`apply_intents`]
//!   carries out at the next frame's `Update`, so every consumer sees a change in the same
//!   frame. Its tabs come from one table ([`Tab`], [`rows`], `draft::field_mut` by the
//!   files' key paths).
//! - **Opening** (the Visual Preset Editor binding, unbound until the player binds it): only
//!   in the world with no menu, console, loading screen, camera of its own, photo mode or
//!   fight [our choice: not in combat]; a refused open is dropped, never kept. While open,
//!   the editor holds the play controls and frees the pointer (`nvf_play::live_tool`).
//!   The binding, Esc and Close close it; a close waits while a dialog is up or a text
//!   field has the keys, and with unsaved edits it asks first. When something else takes
//!   the screen (a conversation, a menu, the console, a fight) it closes at once and the
//!   draft is kept for the next open.
//! - **Not yet**: the panel's font is the HUD's Roboto Condensed only (`crate::tool_panel`),
//!   so Chinese labels show as boxes; the world goes on under the panel (#6016's shared
//!   tool base holds it).
//! - Test aid `NVF_PLAY_TEST_PRESET_EDITOR` (`aid`). Logs `visual preset editor: open
//!   (active <name>)`, `... closed`, `... <key> <value> (draft)`, `... saved <name> to
//!   <file>; read back: <summary>`, `... save refused (<why>)`, `... reverted <name>`.

mod aid;
mod draft;
mod panel;

use crate::sky::SkyState;
use crate::tone_presets::{PresetCurve, TonePreset, TonePresets};
use crate::tool_panel::ToolPanel;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_egui::input::EguiWantsInput;
use bevy_egui::EguiPrimaryContextPass;
use fnv_util::words::{tr, trf};
use nvf_play::bindings::{Control, ModeInput};
use nvf_play::live_tool::LiveTool;
use nvf_play::PlayState;
use std::path::PathBuf;

/// The editor's name on [`LiveTool`].
const WHO: &str = "visual preset editor";

/// A tab of the panel. Slice C adds Lighting, Adaptation, Atmosphere and LUT.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Tone,
    Grading,
    Bloom,
    Post,
}

/// The tabs in the panel's order.
pub const TABS: [Tab; 4] = [Tab::Tone, Tab::Grading, Tab::Bloom, Tab::Post];

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Tab::Tone => tr("Tone"),
            Tab::Grading => tr("Grading"),
            Tab::Bloom => tr("Bloom"),
            Tab::Post => tr("Post"),
        }
    }

    /// The test aid's name for it.
    fn key(self) -> &'static str {
        match self {
            Tab::Tone => "tone",
            Tab::Grading => "grading",
            Tab::Bloom => "bloom",
            Tab::Post => "post",
        }
    }
}

/// A slider of a tab: the preset file's key path (`draft::field_mut`), its label, and the
/// heading shown above it, if it starts a group.
pub struct Row {
    pub key: &'static str,
    pub label: &'static str,
    pub heading: Option<&'static str>,
}

/// The sliders of `tab`, in order (the curve's choice sits above the Tone tab's).
pub fn rows(tab: Tab) -> Vec<Row> {
    let row = |key, label| Row { key, label, heading: None };
    match tab {
        Tab::Tone => vec![
            row("exposure", tr("Exposure")),
            row("contrast", tr("Contrast")),
            row("highlights", tr("Highlight Roll-off")),
            row("temperature", tr("Temperature")),
            row("tint", tr("Tint")),
            row("post_saturation", tr("Post Saturation")),
        ],
        Tab::Grading => {
            let labels = [tr("Saturation"), tr("Gamma"), tr("Gain"), tr("Lift")];
            let sections: [(&'static str, [&'static str; 4]); 3] = [
                (tr("Shadows"), ["grade.shadows.saturation", "grade.shadows.gamma", "grade.shadows.gain", "grade.shadows.lift"]),
                (tr("Midtones"), ["grade.midtones.saturation", "grade.midtones.gamma", "grade.midtones.gain", "grade.midtones.lift"]),
                (tr("Highlights"), ["grade.highlights.saturation", "grade.highlights.gamma", "grade.highlights.gain", "grade.highlights.lift"]),
            ];
            sections
                .into_iter()
                .flat_map(|(heading, keys)| keys.into_iter().zip(labels).enumerate().map(move |(i, (key, label))| Row { key, label, heading: (i == 0).then_some(heading) }))
                .collect()
        }
        Tab::Bloom => vec![row("bloom.intensity", tr("Intensity")), row("bloom.threshold", tr("Threshold")), row("bloom.halation", tr("Halation"))],
        Tab::Post => vec![row("post.sharpening", tr("Sharpening")), row("post.warmth", tr("Warmth")), row("post.vignette", tr("Vignette")), row("post.film_grain", tr("Film Grain"))],
    }
}

/// A dialog over the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Modal {
    #[default]
    None,
    /// Duplicate's name.
    Name,
    /// Closing with unsaved edits: Save, Discard or Back.
    CloseAsk,
    /// Save pressed on a built-in preset (#7667): it cannot be overwritten; Duplicate or
    /// Cancel.
    BuiltIn,
}

/// What the panel (or the test aid) asks of the editor.
#[derive(Clone, Debug, PartialEq)]
pub enum Intent {
    /// Judged by [`toggle`] in the frame it arrives.
    Open,
    Close,
    Tab(Tab),
    Pick(String),
    /// The active preset as the panel shows it after a slider moved.
    Edit(Box<TonePreset>),
    /// The test aid's `set=<key>=<value>` (`curve` takes a curve's name).
    Set(String, String),
    Save,
    SaveAndClose,
    Revert,
    /// Open Duplicate's name dialog.
    AskName,
    Duplicate(String),
    /// Drop the edits and close.
    Discard,
    /// Leave a dialog.
    Back,
    /// Temporarily preview another outdoor time of day (`log` logs every change from the
    /// test aid; interactive slider drags log once on activation) [design, #7524].
    PreviewHour { hour: f32, log: bool },
    /// Restore the saved game clock from an active time-of-day preview [design, #7524].
    ResetPreviewHour,
}

/// The editor's state.
#[derive(Resource, Default)]
pub struct PresetEditor {
    pub open: bool,
    pub tab: Tab,
    pub modal: Modal,
    /// Duplicate's name as typed.
    pub name: String,
    /// The panel's last line (saved, refused), in the player's language.
    pub status: Option<String>,
    pub intents: Vec<Intent>,
    /// The presets' folder in NVForever's home (`tone_presets::presets_dir`).
    dir: Option<PathBuf>,
}

pub struct PresetEditorPlugin;

impl Plugin for PresetEditorPlugin {
    fn build(&self, app: &mut App) {
        let dir = fnv_install::EngineHome::default_root().map(|h| crate::tone_presets::presets_dir(&h));
        app.insert_resource(PresetEditor { dir, ..default() })
            .add_systems(
                Update,
                (toggle, apply_intents.run_if(has_intents))
                    .chain()
                    .before(crate::tool_panel::attach)
                    .before(crate::imagespace::update_grade)
                    .before(crate::sky_follows_game)
                    .before(crate::sky::update_sky),
            )
            .add_systems(First, note_typing)
            .add_systems(EguiPrimaryContextPass, panel::draw.after(crate::tool_panel::draw).run_if(editor_open));
        aid::add(app);
    }
}

fn editor_open(editor: Res<PresetEditor>) -> bool {
    editor.open
}

fn has_intents(editor: Res<PresetEditor>) -> bool {
    !editor.intents.is_empty()
}

/// A text field of the panel has the keys (egui's last pass): the game's own text-field
/// hold (`KeyboardCapture`, set from it by `nvf_play::pause`) then keeps typed keys from the
/// console, the radio and the other raw-key readers. Runs in `First`, before that hold is
/// worked out.
fn note_typing(egui_input: Option<Res<EguiWantsInput>>, mut live: ResMut<LiveTool>) {
    let typing = live.who() == Some(WHO) && egui_input.is_some_and(|e| e.wants_keyboard_input());
    if live.typing() != typing {
        live.set_typing(typing);
    }
}

/// A draft equal to the saved preset is dropped, so it does not keep the file watcher
/// waiting.
fn drop_clean_draft(p: &mut impl std::ops::DerefMut<Target = TonePresets>) {
    if p.draft.is_some() && !p.is_dirty() {
        p.draft = None;
    }
}

// TEMPORARY (#6016): the editor's own frame, until the shared live-tool base replaces it:
// when it may open, what takes the screen from it, the open and the close. No world hold,
// no free camera; the HUD stays.
//
// Photo Mode's binding (read through its own `PhotoInput`) opens nothing while the editor holds
// the controls or a panel text field has the keys (`photo_mode::PhotoInput`); the editor
// still refuses to open while photo mode is on, and photo mode taking the screen closes it.

/// What holds the screen, as the editor's open test sees it.
#[derive(SystemParam)]
struct Screen<'w> {
    state: Option<Res<'w, State<PlayState>>>,
    console: Option<Res<'w, nvf_play::console::Console>>,
    paused: Option<Res<'w, nvf_play::pause::Paused>>,
    menu: Option<Res<'w, nvf_play::menu::ActiveMenu>>,
    loading: Option<Res<'w, nvf_play::loading::Loading>>,
    free_cam: Option<Res<'w, nvf_play::free_cam::FreeCam>>,
    kill_cam: Option<Res<'w, nvf_play::kill_cam::KillCam>>,
    photo: Option<Res<'w, nvf_play::photo_mode::PhotoMode>>,
    combat: Option<Res<'w, nvf_play::after_combat::AfterCombat>>,
    wheel: Option<Res<'w, nvf_play::weapon_wheel::WeaponWheel>>,
    glance: Option<Res<'w, nvf_play::pipboy::glance::Glance>>,
    emotes: Option<Res<'w, nvf_play::emotes::EmoteWheel>>,
    capture: Option<Res<'w, nvf_play::bindings::KeyboardCapture>>,
}

/// Why the editor may not have the screen now, and whether a refused press says so on
/// screen: only in the world, for what the player may not see at once (a fight, photo
/// mode, a camera of its own), and not while a text field has the keys [our choice].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Taken {
    why: &'static str,
    tell: bool,
}

impl Screen<'_> {
    /// What has the screen instead of the editor, or `None`: it may be open.
    fn taken_by(&self, live: &LiveTool) -> Option<Taken> {
        let quiet = |why| Some(Taken { why, tell: false });
        let told = |why| Some(Taken { why, tell: !self.capture.as_deref().is_some_and(|c| c.0) });
        if self.state.as_deref().is_none_or(|s| *s.get() != PlayState::Playing) {
            quiet("not in the world: a conversation, a menu or a loading screen")
        } else if self.console.as_deref().is_some_and(|c| c.open) {
            quiet("the console")
        } else if self.paused.as_deref().is_some_and(|p| p.0) || self.menu.as_deref().is_some_and(|m| m.0.is_some()) {
            quiet("a menu")
        } else if self.loading.as_deref().is_some_and(|l| l.active()) {
            quiet("a loading screen")
        } else if self.wheel.as_deref().is_some_and(|w| w.holds_input()) || self.emotes.as_deref().is_some_and(|e| e.is_open()) {
            quiet("a wheel")
        } else if self.glance.as_deref().is_some_and(|g| g.open()) {
            quiet("the Pip-Boy glance")
        } else if self.free_cam.as_deref().is_some_and(|f| f.on) || self.kill_cam.as_deref().is_some_and(|k| k.active()) {
            told("a camera of its own")
        } else if self.photo.as_deref().is_some_and(|p| p.on) {
            told("photo mode")
        } else if self.combat.as_deref().is_some_and(|c| c.fighting) {
            told("a fight")
        } else if live.who().is_some_and(|w| w != WHO) {
            quiet("another tool")
        } else {
            None
        }
    }
}

fn open_editor(editor: &mut PresetEditor, live: &mut LiveTool, panel: &mut ToolPanel) {
    editor.open = true;
    editor.modal = Modal::None;
    editor.status = None;
    live.open(WHO);
    panel.open = true;
}

fn clear_preview(sky: Option<&mut SkyState>) {
    if let Some(saved) = sky.and_then(SkyState::clear_preview_hour) {
        info!("visual preset editor: preview hour restored ({saved:.2})");
    }
}

/// Every close: the screen let go (held to the end of this frame), the panel off, any
/// dialog, pending ask and temporary time-of-day preview dropped. The draft stays as it is.
fn close_editor(editor: &mut PresetEditor, live: &mut LiveTool, panel: &mut ToolPanel, sky: Option<&mut SkyState>) {
    editor.open = false;
    editor.modal = Modal::None;
    editor.intents.clear();
    live.close();
    panel.open = false;
    clear_preview(sky);
}

/// Opens and closes the editor: its binding, Esc, the panel's Close and the test aid's
/// `open` / `close`, each judged in the frame it comes and then forgotten.
#[allow(clippy::too_many_arguments)]
fn toggle(
    input: ModeInput,
    screen: Screen,
    egui_input: Option<Res<EguiWantsInput>>,
    mut presets: Option<ResMut<TonePresets>>,
    mut sky: Option<ResMut<SkyState>>,
    mut editor: ResMut<PresetEditor>,
    mut live: ResMut<LiveTool>,
    mut panel: ResMut<ToolPanel>,
    mut notes: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
) {
    if (!editor.open || sky.as_deref().is_some_and(|s| s.interior.is_some())) && sky.as_deref().is_some_and(SkyState::is_previewing_hour) {
        clear_preview(sky.as_deref_mut());
    }
    let pressed = input.just_pressed(Control::VisualPresetEditor);
    let esc = editor.open && input.key_just_pressed(KeyCode::Escape);
    let (mut asked_open, mut asked_close) = (false, false);
    if editor.intents.iter().any(|i| matches!(i, Intent::Open | Intent::Close)) {
        editor.intents.retain(|i| match i {
            Intent::Open => {
                asked_open = true;
                false
            }
            Intent::Close => {
                asked_close = true;
                false
            }
            _ => true,
        });
    }
    let taken = screen.taken_by(&live);
    let active = presets.as_deref().map_or("", |p| p.active.as_str());
    if !editor.open {
        if !(pressed || asked_open) {
            return;
        }
        if let Some(Taken { why, tell }) = taken {
            info!("visual preset editor: not now ({why})");
            editor.intents.clear();
            if let (true, true, Some(n)) = (pressed, tell, notes.as_mut()) {
                n.push(nvf_play::script_events::Note { text: tr("The Visual Preset Editor cannot open right now.").into(), seconds: Some(2.5), ..Default::default() });
            }
            return;
        }
        open_editor(&mut editor, &mut live, &mut panel);
        info!("visual preset editor: open (active {active})");
        return;
    }
    if let Some(Taken { why, .. }) = taken {
        if let Some(p) = presets.as_mut() {
            drop_clean_draft(p);
        }
        let kept = if presets.as_deref().is_some_and(|p| p.draft.is_some()) { "; the draft is kept" } else { "" };
        info!("visual preset editor: closed ({why} took the screen){kept}");
        close_editor(&mut editor, &mut live, &mut panel, sky.as_deref_mut());
        return;
    }
    if esc && editor.modal != Modal::None {
        editor.modal = Modal::None;
        return;
    }
    if !(pressed || esc || asked_close) || editor.modal != Modal::None || egui_input.is_some_and(|e| e.wants_keyboard_input()) {
        return;
    }
    if presets.as_deref().is_some_and(TonePresets::is_dirty) {
        editor.modal = Modal::CloseAsk;
        return;
    }
    if let Some(p) = presets.as_mut() {
        drop_clean_draft(p);
    }
    close_editor(&mut editor, &mut live, &mut panel, sky.as_deref_mut());
    info!("visual preset editor: closed");
}

// End of the TEMPORARY (#6016) frame.

/// Carries out the panel's and the test aid's asks, in order.
fn apply_intents(world: &mut World) {
    let (open, intents) = {
        let mut e = world.resource_mut::<PresetEditor>();
        (e.open, std::mem::take(&mut e.intents))
    };
    if !open {
        info!("visual preset editor: {} ask(s) dropped (closed)", intents.len());
        return;
    }
    if !world.contains_resource::<TonePresets>() {
        return;
    }
    for intent in intents {
        if !world.resource::<PresetEditor>().open {
            break;
        }
        apply(world, intent);
    }
}

fn status(world: &mut World, line: Option<String>) {
    world.resource_mut::<PresetEditor>().status = line;
}

fn summary(p: &TonePreset) -> String {
    p.log_summary(crate::lights::linear_tonemap_active())
}

/// Makes `name` active as the Graphics row does (and keeps it in the INI); the presets'
/// own pick where no settings page is registered.
fn pick(world: &mut World, name: &str) {
    match world.get_resource::<nvf_play::settings::Settings>().and_then(|s| s.index("tonemap-preset")) {
        Some(i) => {
            nvf_play::settings::pick(world, i, name);
        }
        None => {
            world.resource_mut::<TonePresets>().pick(name);
        }
    }
}

fn close_in(world: &mut World) {
    world.resource_scope(|world, mut editor: Mut<PresetEditor>| {
        world.resource_scope(|world, mut live: Mut<LiveTool>| {
            world.resource_scope(|world, mut panel: Mut<ToolPanel>| {
                let mut sky = world.get_resource_mut::<SkyState>();
                close_editor(&mut editor, &mut live, &mut panel, sky.as_deref_mut());
            });
        });
    });
    if let Some(mut p) = world.get_resource_mut::<TonePresets>() {
        drop_clean_draft(&mut p);
    }
    info!("visual preset editor: closed");
}

/// Lays `p`, the active preset as edited, as the draft; none when it is the saved preset
/// again, so a clean draft never keeps the watcher waiting. An edit while the A/B
/// comparison shows Default turns the comparison off, so the edit shows [our choice].
fn lay_draft(world: &mut World, p: TonePreset) {
    let mut s = world.resource_mut::<TonePresets>();
    // A pick in between makes it stale.
    if p.name != s.active || *s.active_preset_ref() == p {
        return;
    }
    let was_bypassed = std::mem::take(&mut s.bypassed);
    let clean = p == *s.base_preset_ref();
    s.draft = (!clean).then_some(p);
    if was_bypassed {
        info!("visual preset editor: the comparison with Default is off, so the edit shows");
        status(world, Some(tr("Comparison with Default off: your edit shows.").into()));
    }
}

fn apply(world: &mut World, intent: Intent) {
    match intent {
        // Taken by `toggle` earlier in the frame.
        Intent::Open | Intent::Close => {}
        Intent::Tab(t) => world.resource_mut::<PresetEditor>().tab = t,
        Intent::Back => world.resource_mut::<PresetEditor>().modal = Modal::None,
        Intent::Pick(name) => {
            if world.resource::<TonePresets>().is_dirty() {
                info!("visual preset editor: pick of {name} refused (unsaved edits)");
                return status(world, Some(tr("Save or revert first.").into()));
            }
            pick(world, &name);
            let s = world.resource::<TonePresets>();
            if s.active.eq_ignore_ascii_case(&name) {
                info!("visual preset editor: active {}", s.active);
            } else {
                info!("visual preset editor: no preset {name}");
            }
            status(world, None);
        }
        Intent::Edit(p) => lay_draft(world, *p),
        Intent::Set(key, value) => {
            let mut p = world.resource::<TonePresets>().active_preset_ref().clone();
            let shown = if key == "curve" {
                match PresetCurve::parse(&value) {
                    Ok(c) => {
                        p.curve = c;
                        c.as_str().to_string()
                    }
                    Err(e) => {
                        warn!("visual preset editor: set {key}: {e}");
                        return;
                    }
                }
            } else {
                let (Some((v, (lo, hi))), Ok(n)) = (draft::field_mut(&mut p, &key), value.trim().parse::<f32>()) else {
                    warn!("visual preset editor: set {key}={value}: not a value of the editor");
                    return;
                };
                *v = n.clamp(lo, hi);
                v.to_string()
            };
            lay_draft(world, p);
            info!("visual preset editor: {key} {shown} (draft)");
        }
        Intent::Save | Intent::SaveAndClose => {
            let close = intent == Intent::SaveAndClose;
            let done = draft::save(&mut world.resource_mut::<TonePresets>());
            match done {
                Ok(w) => {
                    info!("visual preset editor: saved {} to {}; read back: {}", w.read_back.name, w.path.display(), summary(&w.read_back));
                    status(world, Some(trf("Saved {name}.", &[("name", &w.read_back.name)])));
                    if close {
                        close_in(world);
                    }
                }
                Err(draft::Refused::BuiltIn) => {
                    // Save stays pressable on a built-in preset, so the refusal says why and
                    // offers Duplicate in a dialog rather than a greyed button (#7667).
                    info!("visual preset editor: save refused ({}); offering Duplicate", draft::Refused::BuiltIn.why());
                    let mut e = world.resource_mut::<PresetEditor>();
                    (e.modal, e.status) = (Modal::BuiltIn, None);
                }
                Err(r) => {
                    info!("visual preset editor: save refused ({})", r.why());
                    let line = match r {
                        draft::Refused::UnknownKeys(_) => tr("This file has settings this build does not read: use Duplicate.").into(),
                        draft::Refused::Changed => tr("The file changed on disk: revert, or use Duplicate.").into(),
                        other => trf("Could not save: {why}", &[("why", &other.why())]),
                    };
                    world.resource_mut::<PresetEditor>().modal = Modal::None;
                    status(world, Some(line));
                }
            }
        }
        Intent::Revert | Intent::Discard => {
            let mut s = world.resource_mut::<TonePresets>();
            if s.draft.take().is_some() {
                info!("visual preset editor: reverted {}", s.active);
            }
            status(world, None);
            if intent == Intent::Discard {
                close_in(world);
            }
        }
        Intent::AskName => {
            let name = format!("{} 2", world.resource::<TonePresets>().active);
            let mut e = world.resource_mut::<PresetEditor>();
            (e.name, e.modal, e.status) = (name, Modal::Name, None);
        }
        Intent::Duplicate(name) => {
            let Some(dir) = world.resource::<PresetEditor>().dir.clone() else {
                return status(world, Some(trf("Could not save: {why}", &[("why", &"no NVForever home")])));
            };
            let done = draft::duplicate(&mut world.resource_mut::<TonePresets>(), &dir, &name);
            match done {
                Ok(w) => {
                    info!("visual preset editor: duplicated as {} to {}; read back: {}", w.read_back.name, w.path.display(), summary(&w.read_back));
                    pick(world, &w.read_back.name);
                    let mut s = world.resource_mut::<TonePresets>();
                    if !s.active.eq_ignore_ascii_case(&w.read_back.name) {
                        // The Graphics row did not take it (greyed, or out of reach now): the
                        // presets' own pick, so the new file is what the panel shows.
                        info!("visual preset editor: the Graphics row did not take {}; picked directly (the Graphics row saves it as the choice)", w.read_back.name);
                        s.pick(&w.read_back.name);
                    }
                    world.resource_mut::<PresetEditor>().modal = Modal::None;
                    status(world, Some(trf("Saved {name}.", &[("name", &w.read_back.name)])));
                }
                Err(r) => {
                    info!("visual preset editor: duplicate refused ({})", r.why());
                    let line = match r {
                        draft::Refused::Taken => tr("That name is taken.").into(),
                        draft::Refused::BadName => tr("Enter a name of up to 80 characters.").into(),
                        other => trf("Could not save: {why}", &[("why", &other.why())]),
                    };
                    status(world, Some(line));
                }
            }
        }
        Intent::PreviewHour { hour, log } => {
            let Some(mut sky) = world.get_resource_mut::<SkyState>() else { return };
            if sky.interior.is_some() {
                if log {
                    info!("visual preset editor: preview hour ignored (indoors)");
                }
                return;
            }
            let was_active = sky.is_previewing_hour();
            if sky.set_preview_hour(hour) {
                let shown = sky.hour;
                let saved = sky.preview_saved_hour().unwrap_or(shown);
                if log || !was_active {
                    info!("visual preset editor: preview hour {shown:.2} (saved {saved:.2})");
                }
            }
        }
        Intent::ResetPreviewHour => {
            if let Some(mut sky) = world.get_resource_mut::<SkyState>() {
                clear_preview(Some(&mut sky));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::bindings::{Binding, Bindings};

    fn app() -> App {
        let mut app = App::new();
        let mut b = Bindings::game_defaults();
        b.set(Control::VisualPresetEditor, Binding { key: Some(KeyCode::F10), mouse: None });
        app.insert_resource(b)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<PresetEditor>()
            .init_resource::<LiveTool>()
            .init_resource::<ToolPanel>()
            .insert_resource(TonePresets::default())
            .insert_resource(State::new(PlayState::Playing))
            .add_systems(PreUpdate, nvf_play::live_tool::settle)
            .add_systems(Update, (toggle, apply_intents.run_if(has_intents)).chain());
        assert!(app.world_mut().resource_mut::<TonePresets>().pick(crate::tone_presets::MOJAVE_FILMIC_NAME));
        app
    }

    fn press(app: &mut App, k: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release_all();
        keys.clear();
        keys.press(k);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
    }

    fn ask(app: &mut App, i: Intent) {
        app.world_mut().resource_mut::<PresetEditor>().intents.push(i);
        app.update();
    }

    fn open(app: &App) -> bool {
        app.world().resource::<PresetEditor>().open
    }

    fn edit_exposure(app: &mut App, v: f32) {
        let p = app.world().resource::<TonePresets>().active_preset();
        ask(app, Intent::Edit(Box::new(TonePreset { exposure: v, ..p })));
    }

    #[test]
    fn a_refused_open_leaves_nothing_behind() {
        let mut app = app();
        app.insert_resource(nvf_play::after_combat::AfterCombat { fighting: true, quiet: 0.0 });
        app.world_mut().resource_mut::<PresetEditor>().intents.extend([Intent::Pick("AgX Neutral".into())]);
        press(&mut app, KeyCode::F10);
        assert!(!open(&app) && app.world().resource::<PresetEditor>().intents.is_empty());
        assert!(!app.world().resource::<LiveTool>().holds() && !app.world().resource::<ToolPanel>().open);
        // The aid's open, refused in the fight, is not kept for later either.
        app.world_mut().resource_mut::<PresetEditor>().intents.push(Intent::Open);
        app.update();
        assert!(!open(&app) && app.world().resource::<PresetEditor>().intents.is_empty());
        // The fight ends: neither earlier ask opens it now.
        app.insert_resource(nvf_play::after_combat::AfterCombat::default());
        app.update();
        app.update();
        assert!(!open(&app));
        press(&mut app, KeyCode::F10);
        assert!(open(&app) && app.world().resource::<LiveTool>().is_open() && app.world().resource::<ToolPanel>().open);
    }

    #[test]
    fn a_close_waits_for_an_open_dialog() {
        let mut app = app();
        press(&mut app, KeyCode::F10);
        ask(&mut app, Intent::AskName);
        assert_eq!(app.world().resource::<PresetEditor>().modal, Modal::Name);
        assert_eq!(app.world().resource::<PresetEditor>().name, "Mojave Filmic 2");
        press(&mut app, KeyCode::F10);
        ask(&mut app, Intent::Close);
        assert!(open(&app), "neither the binding nor Close closes it behind the dialog");
    }

    #[test]
    fn esc_closes_the_dialog_first() {
        let mut app = app();
        press(&mut app, KeyCode::F10);
        ask(&mut app, Intent::AskName);
        press(&mut app, KeyCode::Escape);
        assert!(open(&app) && app.world().resource::<PresetEditor>().modal == Modal::None);
        press(&mut app, KeyCode::Escape);
        assert!(!open(&app));
        assert!(app.world().resource::<LiveTool>().holds(), "held to the end of the closing frame");
        app.update();
        assert!(!app.world().resource::<LiveTool>().holds());
    }

    #[test]
    fn closing_dirty_asks_and_discard_restores() {
        let mut app = app();
        let base = app.world().resource::<TonePresets>().active_preset();
        press(&mut app, KeyCode::F10);
        edit_exposure(&mut app, 1.5);
        assert!(app.world().resource::<TonePresets>().is_dirty());
        press(&mut app, KeyCode::Escape);
        assert!(open(&app) && app.world().resource::<PresetEditor>().modal == Modal::CloseAsk);
        ask(&mut app, Intent::Back);
        assert!(open(&app) && app.world().resource::<PresetEditor>().modal == Modal::None);
        ask(&mut app, Intent::Close);
        ask(&mut app, Intent::SaveAndClose);
        assert!(open(&app), "a built-in preset is not saved, so it stays open");
        assert_eq!(app.world().resource::<PresetEditor>().modal, Modal::BuiltIn, "and the notice says why");
        ask(&mut app, Intent::Discard);
        assert!(!open(&app));
        assert_eq!(app.world().resource::<TonePresets>().active_preset_ref(), &base);
    }

    #[test]
    fn a_forced_close_keeps_the_draft_and_reopening_resumes_it() {
        let mut app = app();
        press(&mut app, KeyCode::F10);
        edit_exposure(&mut app, -0.5);
        app.insert_resource(State::new(PlayState::Dialogue));
        app.update();
        assert!(!open(&app));
        assert_eq!(app.world().resource::<TonePresets>().active_preset_ref().exposure, -0.5);
        app.insert_resource(State::new(PlayState::Playing));
        press(&mut app, KeyCode::F10);
        assert!(open(&app) && app.world().resource::<TonePresets>().is_dirty());
        // The list waits while there are unsaved edits.
        ask(&mut app, Intent::Pick("Default".into()));
        assert_eq!(app.world().resource::<TonePresets>().active, crate::tone_presets::MOJAVE_FILMIC_NAME);
        ask(&mut app, Intent::Revert);
        ask(&mut app, Intent::Pick("Default".into()));
        assert_eq!(app.world().resource::<TonePresets>().active, "Default");
    }

    #[test]
    fn same_value_edits_and_tab_changes_never_mark_presets_changed() {
        #[derive(Resource, Default)]
        struct Changes(u32);
        let mut app = app();
        app.init_resource::<Changes>().add_systems(Last, |s: Res<TonePresets>, mut c: ResMut<Changes>| c.0 += u32::from(s.is_changed()));
        app.update();
        press(&mut app, KeyCode::F10);
        let before = app.world().resource::<Changes>().0;
        // The panel sends nothing while nothing moves; an edit to the same value changes nothing.
        let p = app.world().resource::<TonePresets>().active_preset();
        for _ in 0..3 {
            ask(&mut app, Intent::Tab(Tab::Bloom));
        }
        ask(&mut app, Intent::Edit(Box::new(p)));
        ask(&mut app, Intent::Set("bloom.halation".into(), "0.15".into()));
        assert_eq!(app.world().resource::<Changes>().0, before);
        assert!(app.world().resource::<TonePresets>().draft.is_none());
    }

    #[test]
    fn an_edit_while_comparing_turns_the_comparison_off() {
        let mut app = app();
        press(&mut app, KeyCode::F10);
        assert!(app.world_mut().resource_mut::<TonePresets>().toggle_bypass().is_some());
        edit_exposure(&mut app, 0.75);
        let s = app.world().resource::<TonePresets>();
        assert!(!s.bypassed && s.effective_preset_ref().exposure == 0.75, "the edit shows");
        assert!(app.world().resource::<PresetEditor>().status.is_some());
        // The aid's set does the same.
        assert!(app.world_mut().resource_mut::<TonePresets>().toggle_bypass().is_some());
        ask(&mut app, Intent::Set("contrast".into(), "1.2".into()));
        let s = app.world().resource::<TonePresets>();
        assert!(!s.bypassed && s.effective_preset_ref().contrast == 1.2);
    }

    #[test]
    fn a_draft_back_at_the_saved_look_is_dropped_and_the_watcher_reads_again() {
        let dir = std::env::temp_dir().join(format!("nvf-preset-editor-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("look.toml");
        std::fs::write(&file, "format = 1\nname = \"Look\"\nexposure = 0.5\n").unwrap();
        let loaded = crate::tone_presets::read_dir_with_sources(&dir);
        let mut app = app();
        app.insert_resource(TonePresets { presets: loaded.presets, sources: loaded.sources, ..Default::default() });
        assert!(app.world_mut().resource_mut::<TonePresets>().pick("Look"));
        press(&mut app, KeyCode::F10);
        // Dragged away and back: no draft.
        edit_exposure(&mut app, 1.0);
        assert!(app.world().resource::<TonePresets>().draft.is_some());
        edit_exposure(&mut app, 0.5);
        assert!(app.world().resource::<TonePresets>().draft.is_none());
        // A clean draft left some other way goes at the close.
        let base = app.world().resource::<TonePresets>().active_preset();
        app.world_mut().resource_mut::<TonePresets>().draft = Some(base);
        press(&mut app, KeyCode::Escape);
        assert!(!open(&app) && app.world().resource::<TonePresets>().draft.is_none());
        std::fs::write(&file, "format = 1\nname = \"Look\"\nexposure = 1.25\ncontrast = 1.1\n").unwrap();
        let reloaded = app.world_mut().resource_mut::<TonePresets>().reload_active_from_disk();
        assert!(matches!(reloaded, crate::tone_presets::ReloadOutcome::Reloaded { .. }), "{reloaded:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_makes_the_new_preset_active() {
        let dir = std::env::temp_dir().join(format!("nvf-preset-editor-mod-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = app();
        app.world_mut().resource_mut::<PresetEditor>().dir = Some(dir.clone());
        press(&mut app, KeyCode::F10);
        edit_exposure(&mut app, 0.4);
        ask(&mut app, Intent::AskName);
        ask(&mut app, Intent::Duplicate("My Mojave".into()));
        let s = app.world().resource::<TonePresets>();
        assert_eq!(s.active, "My Mojave");
        assert!(s.draft.is_none() && s.active_preset_ref().exposure == 0.4);
        assert_eq!(app.world().resource::<PresetEditor>().modal, Modal::None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_on_a_built_in_preset_offers_duplicate() {
        // #7667: Save on a built-in preset writes nothing and opens the notice; its
        // Duplicate goes on to the name dialog, which keeps the edits as a new preset.
        let dir = std::env::temp_dir().join(format!("nvf-preset-editor-mod-builtin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = app();
        app.world_mut().resource_mut::<PresetEditor>().dir = Some(dir.clone());
        press(&mut app, KeyCode::F10);
        edit_exposure(&mut app, 0.7);
        ask(&mut app, Intent::Save);
        let e = app.world().resource::<PresetEditor>();
        assert_eq!(e.modal, Modal::BuiltIn);
        assert!(e.status.is_none(), "the notice says it, not the status line");
        assert!(app.world().resource::<TonePresets>().draft.is_some(), "the edits are kept");
        ask(&mut app, Intent::Back);
        assert_eq!(app.world().resource::<PresetEditor>().modal, Modal::None, "Cancel leaves the draft as it was");
        assert!(app.world().resource::<TonePresets>().draft.is_some());
        ask(&mut app, Intent::Save);
        ask(&mut app, Intent::AskName);
        assert_eq!(app.world().resource::<PresetEditor>().modal, Modal::Name);
        ask(&mut app, Intent::Duplicate("Kept Look".into()));
        let s = app.world().resource::<TonePresets>();
        assert_eq!(s.active, "Kept Look");
        assert!(s.draft.is_none() && s.active_preset_ref().exposure == 0.7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_some_refusals_say_so_on_screen() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        world.insert_resource(State::new(PlayState::Playing));
        world.insert_resource(nvf_play::after_combat::AfterCombat { fighting: true, quiet: 0.0 });
        let mut sys = SystemState::<Screen>::new(&mut world);
        let live = LiveTool::default();
        assert_eq!(sys.get(&world).unwrap().taken_by(&live), Some(Taken { why: "a fight", tell: true }));
        world.insert_resource(nvf_play::bindings::KeyboardCapture(true));
        assert!(sys.get(&world).unwrap().taken_by(&live).is_some_and(|t| !t.tell), "a text field has the keys");
        world.insert_resource(nvf_play::bindings::KeyboardCapture(false));
        world.insert_resource(State::new(PlayState::Dialogue));
        assert!(sys.get(&world).unwrap().taken_by(&live).is_some_and(|t| !t.tell), "a conversation");
        world.insert_resource(State::new(PlayState::Playing));
        world.insert_resource(nvf_play::after_combat::AfterCombat::default());
        assert_eq!(sys.get(&world).unwrap().taken_by(&live), None);
    }

    #[test]
    fn the_tabs_are_one_table() {
        let mut keys: Vec<&str> = TABS.iter().flat_map(|&t| rows(t)).map(|r| r.key).collect();
        let n = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), n, "every key on one tab only");
        assert_eq!(n, 6 + 12 + 3 + 4);
        assert_eq!(rows(Tab::Grading).iter().filter(|r| r.heading.is_some()).count(), 3);
        assert_eq!(TABS.map(Tab::key), ["tone", "grading", "bloom", "post"]);
    }

    #[test]
    fn preview_hour_scrubs_outdoors_and_always_restores_on_close_or_interrupt() {
        let mut app = app();
        let mut sky = SkyState::default();
        sky.hour = 12.5;
        sky.clock_running = true;
        sky.days_passed = 4.0;
        app.insert_resource(sky);

        // Open editor and scrub preview hour to sunset, then night.
        press(&mut app, KeyCode::F10);
        ask(&mut app, Intent::PreviewHour { hour: 18.5, log: true });
        {
            let sky = app.world().resource::<SkyState>();
            assert!(sky.is_previewing_hour());
            assert_eq!(sky.hour, 18.5);
            assert_eq!(sky.preview_saved_hour(), Some(12.5));
            assert!(!sky.clock_running);
        }
        ask(&mut app, Intent::PreviewHour { hour: 23.0, log: false });
        assert_eq!(app.world().resource::<SkyState>().hour, 23.0);

        // Explicit reset restores clock while keeping the editor open.
        ask(&mut app, Intent::ResetPreviewHour);
        assert!(open(&app));
        assert!(!app.world().resource::<SkyState>().is_previewing_hour());
        assert_eq!(app.world().resource::<SkyState>().hour, 12.5);
        assert!(app.world().resource::<SkyState>().clock_running);

        // Plain close (Esc) restores clock.
        ask(&mut app, Intent::PreviewHour { hour: 19.25, log: false });
        assert_eq!(app.world().resource::<SkyState>().hour, 19.25);
        press(&mut app, KeyCode::Escape);
        assert!(!open(&app));
        assert!(!app.world().resource::<SkyState>().is_previewing_hour());
        assert_eq!(app.world().resource::<SkyState>().hour, 12.5);

        // Forced close (dialogue taking the screen) restores clock even while draft is kept.
        press(&mut app, KeyCode::F10);
        edit_exposure(&mut app, 0.5);
        ask(&mut app, Intent::PreviewHour { hour: 6.25, log: false });
        app.insert_resource(State::new(PlayState::Dialogue));
        app.update();
        assert!(!open(&app));
        assert!(!app.world().resource::<SkyState>().is_previewing_hour());
        assert_eq!(app.world().resource::<SkyState>().hour, 12.5);
        assert!(app.world().resource::<TonePresets>().is_dirty(), "draft is kept while clock restores");

        // Discard-and-close restores both draft and clock.
        app.insert_resource(State::new(PlayState::Playing));
        press(&mut app, KeyCode::F10);
        ask(&mut app, Intent::PreviewHour { hour: 21.0, log: false });
        ask(&mut app, Intent::Discard);
        assert!(!open(&app));
        assert!(!app.world().resource::<SkyState>().is_previewing_hour());
        assert_eq!(app.world().resource::<SkyState>().hour, 12.5);
        assert!(!app.world().resource::<TonePresets>().is_dirty());

        // Indoors ignores preview hour requests and leaves hour untouched.
        press(&mut app, KeyCode::F10);
        app.world_mut().resource_mut::<SkyState>().set_interior(Some(fnv_world::lighting::CellLighting::default()));
        ask(&mut app, Intent::PreviewHour { hour: 18.0, log: true });
        assert!(!app.world().resource::<SkyState>().is_previewing_hour());
        assert_eq!(app.world().resource::<SkyState>().hour, 12.5);
    }
}
