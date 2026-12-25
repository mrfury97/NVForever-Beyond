//! The editor's panel, drawn with the tool kit (`nvf_play::tool_kit`, docs/design/live-tools.md)
//! on the tool panel (`crate::tool_panel`): the presets, the tabs' sliders, the buttons and
//! the three dialogs. It changes nothing itself: every press and slider is an [`Intent`] for
//! `apply_intents` [design].
//!
//! Utilitarian New Vegas look (`Surface::Framed`) in the HUD colour, anchored at the view's
//! top right, 36 units from the top so the Grading tab stays clear of the bottom-right AP
//! bar at 720p [design]. The window and the dialogs have fixed ids, so a translated title
//! does not move them.

use super::{draft, rows, Intent, Modal, PresetEditor, Tab, TABS};
use crate::sky::SkyState;
use crate::tone_presets::{PresetCurve, TonePresets};
use crate::tool_panel::ToolPanel;
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts};
use fnv_util::words::{tr, trf};
use nvf_play::tool_kit::{Density, RowInfo, Surface, Tone, ToolModal, ToolWindow};

const CURVES: [PresetCurve; 4] = [PresetCurve::Default, PresetCurve::TonyMcMapface, PresetCurve::AgX, PresetCurve::BlenderFilmic];

/// The window's width in units: utilitarian inspector width, leaving the rest of the frame
/// clear for judging exposure and colour [design].
const WIDTH: f32 = 460.0;
/// The window's distance from the view's top in units: keeps the Grading tab clear of the
/// bottom-right AP bar at 720p [design].
const TOP: f32 = 36.0;

/// A curve as the list shows it: the mode's own (`Default`) in the player's language, the
/// others by their proper names.
fn curve_name(c: PresetCurve) -> &'static str {
    match c {
        PresetCurve::Default => tr("Default"),
        PresetCurve::TonyMcMapface => "Tony McMapface",
        PresetCurve::AgX => "AgX",
        PresetCurve::BlenderFilmic => "Blender Filmic",
    }
}

/// Slider cap slightly below 24.0 so dragging to the far right end does not wrap to 0.0.
const PREVIEW_HOUR_MAX: f32 = 23.95;

/// Outdoor time-of-day preview state shown by [`ui`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct PreviewHour {
    hour: f32,
    outdoors: bool,
    active: bool,
}

fn format_hour(hour: f32) -> String {
    let mins = (hour.rem_euclid(24.0) * 60.0).round() as u32 % (24 * 60);
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

pub(super) fn draw(
    mut contexts: EguiContexts,
    tool: Res<ToolPanel>,
    mut editor: ResMut<PresetEditor>,
    presets: Option<Res<TonePresets>>,
    sky: Option<Res<SkyState>>,
) -> Result {
    let Some(presets) = presets else { return Ok(()) };
    if !tool.ready() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let preview = sky.as_deref().map(|s| PreviewHour {
        hour: s.hour,
        outdoors: s.interior.is_none(),
        active: s.is_previewing_hour(),
    });
    ui(ctx, &mut editor, &presets, crate::lights::linear_tonemap_active(), preview);
    Ok(())
}

/// Draws the panel (and the dialog up, if any) and pushes what was pressed onto
/// `e.intents`. The rows drawn, the window's then the dialog's (for the tests).
fn ui(ctx: &egui::Context, e: &mut PresetEditor, presets: &TonePresets, linear: bool, preview: Option<PreviewHour>) -> Vec<RowInfo> {
    let mut out = Vec::new();
    let dirty = presets.is_dirty();
    let active = presets.active_preset_ref();
    let names = presets.names();
    let chosen = names.iter().position(|n| n.eq_ignore_ascii_case(&presets.active));
    let tabs: Vec<&str> = TABS.iter().map(|t| t.label()).collect();
    let tab = TABS.iter().position(|t| *t == e.tab).unwrap_or(0);
    // While a dialog is up the window answers nothing (not even in the dialog's first
    // frame, or to a key on a focused slider) and its presets list closes.
    let shown = ToolWindow::new("nvf-preset-editor", tr("Visual Preset Editor"))
        .surface(Surface::Framed)
        .width(WIDTH)
        .top(TOP)
        .density(Density::Compact)
        .enabled(e.modal == Modal::None)
        .show(ctx, |s| {
            s.rows(|r| {
                // One row: < and > step through the presets, the name opens the whole list. An
                // active preset whose name is gone shows none chosen.
                let options: Vec<&str> = names.iter().map(String::as_str).collect();
                let picked = r.enabled(!dirty, Some(tr("Save or revert first.")), |r| r.choice(tr("Presets"), &options, chosen.unwrap_or(usize::MAX)));
                if let Some(k) = picked {
                    out.push(Intent::Pick(names[k].clone()));
                }
                if let Some(p) = preview {
                    let mut hour = p.hour.clamp(0.0, PREVIEW_HOUR_MAX);
                    let moved = r.enabled(p.outdoors, Some(tr("Available outdoors only.")), |r| {
                        r.slider(tr("Preview Hour"), &mut hour, 0.0..=PREVIEW_HOUR_MAX)
                    });
                    if moved && (hour - p.hour).abs() > 1e-4 {
                        out.push(Intent::PreviewHour { hour, log: false });
                    }
                    if p.active && r.button(tr("Reset Time"), true) {
                        out.push(Intent::ResetPreviewHour);
                    }
                }
            });
            if let Some(t) = s.tabs(&tabs, tab) {
                out.push(Intent::Tab(TABS[t]));
            }
            let mut edit = active.clone();
            s.rows(|r| {
                if e.tab == Tab::Tone {
                    let curves = CURVES.map(curve_name);
                    let at = CURVES.iter().position(|c| *c == edit.curve).unwrap_or(0);
                    if let Some(k) = r.choice(tr("Curve"), &curves, at) {
                        edit.curve = CURVES[k];
                    }
                    if edit.curve.held_by_display_mode(linear) {
                        r.line(tr("Applies under Physical lighting."), Tone::Dim);
                    }
                }
                for row in rows(e.tab) {
                    if let Some(h) = row.heading {
                        r.heading(h);
                    }
                    if let Some((v, (lo, hi))) = draft::field_mut(&mut edit, row.key) {
                        r.slider(row.label, v, lo..=hi);
                    }
                }
            });
            if edit != *active {
                out.push(Intent::Edit(Box::new(edit)));
            }
            s.rule();
            // Save is on whenever there are edits, built-in preset or not: on a built-in one
            // it opens the notice (`Modal::BuiltIn`) rather than sitting greyed with no
            // reason given (#7667).
            s.rows(|r| match r.buttons(&[(tr("Save"), dirty), (tr("Duplicate"), true), (tr("Revert"), presets.draft.is_some()), (tr("Close"), true)]) {
                Some(0) => out.push(Intent::Save),
                Some(1) => out.push(Intent::AskName),
                Some(2) => out.push(Intent::Revert),
                Some(3) => out.push(Intent::Close),
                _ => {}
            });
            if presets.bypassed {
                s.status(tr("Showing Default"), Tone::Dim);
            }
            if let Some(p) = preview.filter(|p| p.active) {
                s.status(&trf("Previewing {time} (resets on close)", &[("time", &format_hour(p.hour))]), Tone::Dim);
            }
            if dirty {
                s.status(tr("Unsaved changes"), Tone::Normal);
            }
            if let Some(line) = &e.status {
                s.status(line, Tone::Bright);
            }
        });
    let mut drawn = shown.rows;
    match e.modal {
        Modal::None => {}
        Modal::Name => {
            let asked = ToolModal::new("nvf-preset-editor-name").title(tr("Duplicate")).surface(Surface::Framed).show(ctx, |r| {
                r.text_field(tr("Name"), &mut e.name);
                if let Some(line) = &e.status {
                    r.line(line, Tone::Bright);
                }
                match r.buttons(&[(tr("Save"), true), (tr("Cancel"), true)]) {
                    Some(0) => out.push(Intent::Duplicate(e.name.clone())),
                    Some(1) => out.push(Intent::Back),
                    _ => {}
                }
            });
            drawn.extend(asked.rows);
        }
        Modal::CloseAsk => {
            let asked = ToolModal::new("nvf-preset-editor-close").title(tr("Unsaved changes")).surface(Surface::Framed).show(ctx, |r| {
                match r.buttons(&[(tr("Save"), true), (tr("Discard"), true), (tr("Back"), true)]) {
                    Some(0) => out.push(Intent::SaveAndClose),
                    Some(1) => out.push(Intent::Discard),
                    Some(2) => out.push(Intent::Back),
                    _ => {}
                }
            });
            drawn.extend(asked.rows);
        }
        Modal::BuiltIn => {
            let asked = ToolModal::new("nvf-preset-editor-built-in").title(tr("Built-in preset")).surface(Surface::Framed).show(ctx, |r| {
                r.line(tr("Built-in looks cannot be overwritten: use Duplicate."), Tone::Normal);
                match r.buttons(&[(tr("Duplicate"), true), (tr("Cancel"), true)]) {
                    Some(0) => out.push(Intent::AskName),
                    Some(1) => out.push(Intent::Back),
                    _ => {}
                }
            });
            drawn.extend(asked.rows);
        }
    }
    // egui may lay a frame out more than once (the tool kit asks for it when a size it
    // measured changed); a held slider then asks for the same edit again in the later pass,
    // with no new input. The same edit twice in a row is one edit.
    for intent in out {
        if matches!(intent, Intent::Edit(_) | Intent::PreviewHour { .. }) && e.intents.last() == Some(&intent) {
            continue;
        }
        e.intents.push(intent);
    }
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tone_presets::{TonePreset, MOJAVE_FILMIC_NAME};
    use nvf_play::tool_kit::headless::Headless;
    use nvf_play::tool_kit::RowKind;

    /// The panel on a headless egui context, with the presets it shows and every intent it
    /// sent; an edit is laid as the draft at once, as `apply_intents` would between frames.
    struct Bench {
        h: Headless,
        e: PresetEditor,
        p: TonePresets,
        preview: Option<PreviewHour>,
        sent: Vec<Intent>,
    }

    impl Bench {
        fn new() -> Self {
            let mut p = TonePresets::default();
            assert!(p.pick(MOJAVE_FILMIC_NAME));
            Bench { h: Headless::new(), e: PresetEditor { open: true, ..Default::default() }, p, preview: None, sent: Vec::new() }
        }

        fn take(&mut self) {
            for i in std::mem::take(&mut self.e.intents) {
                match &i {
                    Intent::Edit(p) => {
                        self.p.draft = (**p != *self.p.base_preset_ref()).then(|| (**p).clone());
                    }
                    Intent::PreviewHour { hour, .. } => {
                        if let Some(p) = self.preview.as_mut().filter(|p| p.outdoors) {
                            p.hour = *hour;
                            p.active = true;
                        }
                    }
                    Intent::ResetPreviewHour => {
                        if let Some(p) = self.preview.as_mut() {
                            p.active = false;
                        }
                    }
                    _ => {}
                }
                self.sent.push(i);
            }
        }

        fn pass(&mut self, events: Vec<egui::Event>) -> Vec<RowInfo> {
            let (e, p, preview) = (&mut self.e, &self.p, self.preview);
            let rows = self.h.pass(events, |ctx| ui(ctx, e, p, false, preview));
            self.take();
            rows
        }

        /// A few quiet frames; the rows of the last. Nothing sent so far is kept.
        fn settle(&mut self) -> Vec<RowInfo> {
            for _ in 0..4 {
                self.pass(Vec::new());
            }
            let rows = self.pass(Vec::new());
            self.sent.clear();
            rows
        }

        fn click(&mut self, at: egui::Pos2) -> Vec<Intent> {
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.pass(vec![egui::Event::PointerMoved(at), press(true)]);
            self.pass(vec![press(false)]);
            std::mem::take(&mut self.sent)
        }

        /// A drag from `from` to `to` over three frames, the button still held; what it
        /// sent. The release is the caller's (`release`).
        fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) -> Vec<Intent> {
            let press = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
            self.pass(vec![egui::Event::PointerMoved(from), press]);
            self.pass(vec![egui::Event::PointerMoved(from + (to - from) / 2.0)]);
            self.pass(vec![egui::Event::PointerMoved(to)]);
            std::mem::take(&mut self.sent)
        }

        fn release(&mut self, at: egui::Pos2) -> Vec<Intent> {
            self.pass(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
            std::mem::take(&mut self.sent)
        }
    }

    /// A bench whose active preset is a file's (not built in, so Save may write it), with
    /// unsaved edits.
    fn dirty_file_preset() -> Bench {
        let mut b = Bench::new();
        b.p = TonePresets { presets: vec![TonePreset { name: "Look".into(), ..TonePreset::default_preset() }], ..Default::default() };
        assert!(b.p.pick("Look"));
        b.p.draft = Some(TonePreset { exposure: b.p.base_preset_ref().exposure + 0.5, ..b.p.base_preset_ref().clone() });
        assert!(b.p.is_dirty());
        b
    }

    fn find<'a>(rows: &'a [RowInfo], label: &str) -> &'a RowInfo {
        rows.iter().find(|r| r.label == label).unwrap_or_else(|| panic!("no row {label:?} in {rows:?}"))
    }

    fn bar(rows: &[RowInfo]) -> &RowInfo {
        rows.iter().rev().find(|r| matches!(r.kind, RowKind::Buttons(_))).expect("a button bar")
    }

    #[test]
    fn clean_preset_click_save_does_nothing() {
        let mut b = Bench::new();
        let rows = b.settle();
        let save = bar(&rows).parts[0];
        assert!(b.click(save.center()).is_empty(), "Save is off while nothing changed");
        // Close is always on.
        let close = bar(&b.settle()).parts[3];
        assert_eq!(b.click(close.center()), vec![Intent::Close]);
    }

    #[test]
    fn a_slider_drag_sends_edits_that_follow_the_pointer() {
        let mut b = Bench::new();
        let base = b.p.base_preset_ref().clone();
        let track = find(&b.settle(), tr("Exposure")).parts[0];
        let at = |share: f32| egui::pos2(track.left() + track.width() * share, track.center().y);
        let sent = b.drag(at(0.2), at(0.9));
        assert!(sent.len() >= 2, "{sent:?}");
        let exposures: Vec<f32> = sent
            .iter()
            .map(|i| match i {
                Intent::Edit(p) => {
                    assert_eq!(TonePreset { exposure: base.exposure, ..(**p).clone() }, base, "only the dragged value moves");
                    p.exposure
                }
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(exposures.windows(2).all(|w| w[1] > w[0]), "rising with the pointer: {exposures:?}");
        assert!(b.release(at(0.9)).is_empty(), "letting go where it was sends nothing more");
    }

    #[test]
    fn presets_step_with_the_arrows() {
        let mut b = Bench::new();
        let names = b.p.names();
        let n = names.len();
        let at = names.iter().position(|x| x == MOJAVE_FILMIC_NAME).unwrap();
        let row = find(&b.settle(), tr("Presets")).clone();
        assert_eq!(row.kind, RowKind::Choice);
        assert!(row.enabled);
        assert_eq!(b.click(row.parts[2].center()), vec![Intent::Pick(names[(at + 1) % n].clone())]);
        b.settle();
        assert_eq!(b.click(row.parts[0].center()), vec![Intent::Pick(names[(at + n - 1) % n].clone())]);
    }

    #[test]
    fn presets_list_picks_by_name() {
        let mut b = Bench::new();
        let names = b.p.names();
        let at = names.iter().position(|x| x == MOJAVE_FILMIC_NAME).unwrap();
        let other = (at + 1) % names.len();
        let value = find(&b.settle(), tr("Presets")).parts[1];
        assert!(b.click(value.center()).is_empty(), "the name opens the list");
        let parts = find(&b.settle(), tr("Presets")).parts.clone();
        assert_eq!(parts.len(), 3 + names.len(), "every preset in the list");
        assert!(parts[3..].iter().all(|r| r.is_positive()), "every preset in view, none scrolled out");
        assert!(b.click(parts[3 + at].center()).is_empty(), "the chosen one: nothing to pick");
        b.click(value.center());
        let pick = find(&b.settle(), tr("Presets")).target(3 + other).expect("the other preset in view");
        assert_eq!(b.click(pick.center()), vec![Intent::Pick(names[other].clone())]);
    }

    #[test]
    fn presets_wait_while_dirty() {
        let mut b = Bench::new();
        b.p.draft = Some(TonePreset { exposure: b.p.base_preset_ref().exposure + 0.5, ..b.p.base_preset_ref().clone() });
        let row = find(&b.settle(), tr("Presets")).clone();
        assert!(!row.enabled);
        for part in &row.parts {
            assert!(b.click(part.center()).is_empty(), "dirty: the presets wait");
            b.settle();
        }
        assert_eq!(find(&b.settle(), tr("Presets")).parts.len(), 3, "and the list does not open");
    }

    #[test]
    fn presets_list_closes_when_edits_start() {
        let mut b = Bench::new();
        let names = b.p.names();
        let at = names.iter().position(|x| x == MOJAVE_FILMIC_NAME).unwrap();
        let other = (at + 1) % names.len();
        let value = find(&b.settle(), tr("Presets")).parts[1];
        b.click(value.center());
        let item = find(&b.settle(), tr("Presets")).target(3 + other).expect("the other preset in view");
        // Edits begin while the list is open (a value set some other way than a click).
        b.p.draft = Some(TonePreset { exposure: b.p.base_preset_ref().exposure + 0.5, ..b.p.base_preset_ref().clone() });
        assert_eq!(find(&b.settle(), tr("Presets")).parts.len(), 3, "the list closes");
        // What lies under the closed list's place may answer (a tab); no pick may come.
        let sent = b.click(item.center());
        assert!(!sent.iter().any(|i| matches!(i, Intent::Pick(_))), "its items send nothing: {sent:?}");
    }

    #[test]
    fn presets_behind_the_name_dialog_send_nothing() {
        let mut b = Bench::new();
        let parts = find(&b.settle(), tr("Presets")).parts.clone();
        b.e.modal = Modal::Name;
        b.settle();
        for part in [parts[2], parts[1], parts[0]] {
            assert!(b.click(part.center()).is_empty(), "a click at {part:?} went through the dialog");
            b.settle();
        }
    }

    #[test]
    fn save_and_revert_on_a_file_preset() {
        let mut b = dirty_file_preset();
        let parts = bar(&b.settle()).parts.clone();
        assert_eq!(b.click(parts[0].center()), vec![Intent::Save], "dirty and not built in: Save is on");
        b.settle();
        assert_eq!(b.click(parts[2].center()), vec![Intent::Revert]);
        b.settle();
        assert_eq!(b.click(parts[1].center()), vec![Intent::AskName], "Duplicate asks for a name");
        b.p.draft = None;
        b.settle();
        assert!(b.click(parts[2].center()).is_empty(), "no draft: Revert is off");
    }

    #[test]
    fn close_ask_saves_and_closes_a_file_preset() {
        let mut b = dirty_file_preset();
        b.e.modal = Modal::CloseAsk;
        let save = bar(&b.settle()).parts[0];
        assert_eq!(b.click(save.center()), vec![Intent::SaveAndClose]);
    }

    #[test]
    fn nothing_behind_an_open_dialog_answers() {
        let mut b = dirty_file_preset();
        b.e.modal = Modal::CloseAsk;
        let rows = b.settle();
        let window_bar = rows.iter().find(|r| matches!(r.kind, RowKind::Buttons(4))).expect("the window's bar").parts.clone();
        let tabs = rows.iter().find(|r| r.kind == RowKind::Tabs).expect("tabs").parts.clone();
        let track = find(&rows, tr("Exposure")).parts[0];
        for at in [window_bar[3].center(), window_bar[0].center(), tabs[1].center(), track.center()] {
            assert!(b.click(at).is_empty(), "a click at {at:?} went through the dialog");
            b.settle();
        }
    }

    #[test]
    fn a_click_in_a_dialogs_first_frame_stays_out_of_the_window() {
        let mut b = dirty_file_preset();
        let rows = b.settle();
        let close = rows.iter().find(|r| matches!(r.kind, RowKind::Buttons(4))).expect("the window's bar").parts[3];
        // The dialog comes up (Esc with unsaved edits) and a click lands in its first frame.
        b.e.modal = Modal::CloseAsk;
        assert!(b.click(close.center()).is_empty(), "the window answered in the dialog's first frame");
    }

    #[test]
    fn a_press_on_a_slider_in_a_dialogs_first_frame_moves_nothing() {
        let mut b = Bench::new();
        let track = find(&b.settle(), tr("Exposure")).parts[0];
        let at = |share: f32| egui::pos2(track.left() + track.width() * share, track.center().y);
        // The dialog comes up and, in its first frame, a press lands on the track behind
        // it (hit-tested on the pass before, when the window was usable) and drags.
        b.e.modal = Modal::Name;
        assert!(b.drag(at(0.1), at(0.9)).is_empty(), "the slider behind the dialog moved");
        assert!(b.release(at(0.9)).is_empty());
        assert!(b.p.draft.is_none(), "no edit was laid");
    }

    #[test]
    fn a_dialogs_first_frame_is_already_drawn_in_place() {
        let mut b = Bench::new();
        b.settle();
        b.e.modal = Modal::CloseAsk;
        let first = b.pass(Vec::new());
        let settled = b.settle();
        assert_eq!(bar(&first).parts, bar(&settled).parts, "the dialog's buttons are where they settle from its first frame");
    }

    #[test]
    fn tab_click_emits_tab() {
        let mut b = Bench::new();
        let rows = b.settle();
        let tabs = rows.iter().find(|r| r.kind == RowKind::Tabs).expect("tabs");
        assert_eq!(tabs.parts.len(), TABS.len());
        assert_eq!(b.click(tabs.parts[1].center()), vec![Intent::Tab(Tab::Grading)]);
        b.settle();
        assert!(b.click(tabs.parts[0].center()).is_empty(), "the tab shown");
    }

    #[test]
    fn curve_choice_emits_edit_with_curve() {
        let mut b = Bench::new();
        let curve = b.p.active_preset_ref().curve;
        let next = CURVES[(CURVES.iter().position(|c| *c == curve).unwrap() + 1) % CURVES.len()];
        let step = find(&b.settle(), tr("Curve")).parts[2];
        let sent = b.click(step.center());
        assert_eq!(sent.len(), 1, "{sent:?}");
        let Intent::Edit(p) = &sent[0] else { panic!("{sent:?}") };
        assert_eq!(p.curve, next);
        assert_eq!(p.exposure, b.p.base_preset_ref().exposure);
    }

    #[test]
    fn save_on_a_built_in_preset_is_on() {
        // #7667: with edits, Save is pressable on a built-in preset (apply_intents answers
        // it with the notice), and off still while nothing changed.
        let mut b = Bench::new();
        assert!(TonePreset::is_builtin_name(&b.p.active));
        b.p.draft = Some(TonePreset { exposure: b.p.base_preset_ref().exposure + 0.5, ..b.p.base_preset_ref().clone() });
        let save = bar(&b.settle()).parts[0];
        assert_eq!(b.click(save.center()), vec![Intent::Save]);
    }

    #[test]
    fn built_in_notice_offers_duplicate_or_cancel() {
        let mut b = Bench::new();
        b.p.draft = Some(TonePreset { exposure: b.p.base_preset_ref().exposure + 0.5, ..b.p.base_preset_ref().clone() });
        b.e.modal = Modal::BuiltIn;
        let rows = b.settle();
        assert!(rows.iter().any(|r| r.label == tr("Built-in looks cannot be overwritten: use Duplicate.")), "the notice says why: {rows:?}");
        let ask = bar(&rows);
        assert_eq!(ask.kind, RowKind::Buttons(2));
        let parts = ask.parts.clone();
        assert_eq!(b.click(parts[0].center()), vec![Intent::AskName], "Duplicate opens the name dialog");
        b.settle();
        assert_eq!(b.click(parts[1].center()), vec![Intent::Back]);
    }

    #[test]
    fn close_ask_buttons_map_to_intents() {
        let mut b = Bench::new();
        b.e.modal = Modal::CloseAsk;
        let rows = b.settle();
        let ask = bar(&rows);
        assert_eq!(ask.kind, RowKind::Buttons(3));
        let parts = ask.parts.clone();
        assert_eq!(b.click(parts[0].center()), vec![Intent::SaveAndClose], "a built-in preset: Save is on (it opens the notice)");
        b.settle();
        assert_eq!(b.click(parts[1].center()), vec![Intent::Discard]);
        b.settle();
        assert_eq!(b.click(parts[2].center()), vec![Intent::Back]);
    }

    #[test]
    fn name_dialog_save_sends_the_typed_name() {
        let mut b = Bench::new();
        b.e.modal = Modal::Name;
        let rows = b.settle();
        let field = find(&rows, tr("Name")).parts[0];
        let save = bar(&rows).parts[0];
        assert!(b.click(field.center()).is_empty());
        b.pass(vec![egui::Event::Text("My Look".into())]);
        assert_eq!(b.e.name, "My Look");
        assert_eq!(b.click(save.center()), vec![Intent::Duplicate("My Look".into())]);
        let cancel = bar(&b.settle()).parts[1];
        assert_eq!(b.click(cancel.center()), vec![Intent::Back]);
    }

    #[test]
    fn preview_hour_slider_emits_intents_outdoors_and_is_disabled_indoors() {
        assert_eq!(format_hour(12.5), "12:30");
        assert_eq!(format_hour(6.0), "06:00");
        assert_eq!(format_hour(23.95), "23:57");

        // Outdoors: dragging Preview Hour emits PreviewHour intents and reveals Reset Time.
        let mut b = Bench::new();
        b.preview = Some(PreviewHour { hour: 12.0, outdoors: true, active: false });
        let rows = b.settle();
        assert!(rows.iter().all(|r| r.label != tr("Reset Time")), "Reset Time hidden until preview is active");
        let row = find(&rows, tr("Preview Hour")).clone();
        assert!(row.enabled);
        let track = row.parts[0];
        let at = |share: f32| egui::pos2(track.left() + track.width() * share, track.center().y);
        let sent = b.drag(at(0.2), at(0.8));
        assert!(sent.len() >= 2, "{sent:?}");
        let hours: Vec<f32> = sent
            .iter()
            .map(|i| match i {
                Intent::PreviewHour { hour, log: false } => *hour,
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(hours.windows(2).all(|w| w[1] > w[0]), "rising with pointer: {hours:?}");
        let _ = b.release(at(0.8));

        // Reset Time button appears while active and emits ResetPreviewHour.
        let reset = find(&b.settle(), tr("Reset Time")).parts[0];
        assert_eq!(b.click(reset.center()), vec![Intent::ResetPreviewHour]);

        // Indoors: Preview Hour is disabled and ignores drags.
        b.preview = Some(PreviewHour { hour: 12.0, outdoors: false, active: false });
        let row = find(&b.settle(), tr("Preview Hour")).clone();
        assert!(!row.enabled);
        let track = row.parts[0];
        let at = |share: f32| egui::pos2(track.left() + track.width() * share, track.center().y);
        assert!(b.drag(at(0.2), at(0.8)).is_empty());
        assert!(b.release(at(0.8)).is_empty());
    }
}
