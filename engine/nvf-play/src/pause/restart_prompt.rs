//! The restart question on leaving Settings (#5091; docs/design/settings-page.md §11).
//!
//! Some rows are read once, when NVForever starts: a change takes effect at the next start
//! (`crate::settings::set_applies_at_start`, the rows whose note says "next start" or
//! "restart"). With the row **Offer a restart after changes** on (`restart-prompt`,
//! Display › Interface; off by default, an improvement over the original, which keeps such
//! options in its launcher), leaving the settings page after changing one of them asks
//! once, over the pause menu's column (or the main menu), whether to start NVForever again
//! now [design: #5091]:
//!
//! - **Save to a new slot and restart** (in a game that can be saved now): a manual save
//!   under the next free `Save <n>` name (`pause::new_save_name`, never an existing file),
//!   then, once it is written, a load of it (`crate::save::LoadRequest`): nvforever's
//!   hand-over (`handoff.rs`) starts the program again with this run's arguments (`--data`
//!   and the rest; `restart_args`) and `--load`, behind a loading screen, and the new run
//!   reads the INI the change was written to. A save that fails says why and the question
//!   stays, without that choice.
//! - **Restart without saving** (at the main menu: **Restart now**): the return to the main
//!   menu (`pause::MainMenuRequest`), which starts the program again the same way with
//!   `--menu`. In a game, the note says what is lost.
//! - **Later** (Esc): nothing; the same changes do not ask again, a further change does.
//!
//! What counts: the rows read at the start, their values when the settings page was first
//! opened this run (the values the run was started with) against their values on leaving
//! it. A row changed and changed back asks nothing. The page left by closing the pause
//! menu (Continue) asks when the column is next shown. Nothing here writes a file: the
//! save goes to the saves folder (`save::SaveConfig`), the hand-over's marker to the
//! temporary folder; never the game folder or the original's `My Games` folder.
//!
//! Keys: Up/Down or Left/Right choose, Enter or Space take, Esc is Later; the pointer
//! chooses, a click takes. The pause menu takes no key or click meanwhile ([`FormOver`]).
//! Log: `restart prompt: asked (<keys>)`, `restart prompt: <choice>`, `restart prompt:
//! saved <path>; loading it in a new run`, `restart prompt: the save failed: <why>`.

use super::{form_panel, form_shade, FormOver, MainMenuRequest, Page, PauseLook, PauseView, Paused, FORM_Z};
use crate::interface::{amber, set_line, u, Face};
use crate::settings::{add_setting, Setting, Settings};
use crate::ui_pointer::{Button as UiButton, PointerState};
use bevy::prelude::*;
use fnv_util::words::{tr, trf};
use std::path::PathBuf;

/// The row's key.
pub const KEY: &str = "restart-prompt";

/// The panel's width and its text's, interface units (the view is 960 high) [design].
const PANEL_WIDTH: f32 = 900.0;
const TEXT_WIDTH: f32 = PANEL_WIDTH - 48.0;

/// The row's state: ask or not.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartPromptSwitch(pub bool);

/// The rows read at the start and their values ([`Settings::values`]: a list's index).
pub type Snapshot = Vec<(&'static str, f32)>;

/// The rows read at the start, and their values now.
pub fn snapshot(world: &World) -> Snapshot {
    let Some(settings) = world.get_resource::<Settings>() else { return Vec::new() };
    let values = settings.values(world);
    settings.list().iter().zip(values).filter(|(row, _)| settings.applies_at_start(row.key)).map(|(row, v)| (row.key, v)).collect()
}

/// The rows of `now` whose value differs from `before`'s (a row `before` lacks counts as
/// changed), in `now`'s order.
pub fn changed_rows(before: &[(&'static str, f32)], now: &[(&'static str, f32)]) -> Vec<&'static str> {
    now.iter().filter(|(key, v)| before.iter().find(|(k, _)| k == key).is_none_or(|(_, b)| b != v)).map(|(key, _)| *key).collect()
}

/// What the settings page did this run, for the question (module notes).
#[derive(Resource, Default, Debug)]
pub struct Watch {
    /// The rows' values when the page was first opened this run.
    baseline: Option<Snapshot>,
    /// The values the player last answered Later to.
    answered: Option<Snapshot>,
    /// The page was up last frame.
    on_page: bool,
    /// The rows changed since the baseline, when the question is due.
    due: Option<Vec<&'static str>>,
}

impl Watch {
    /// One frame: whether the settings page is up, and the rows' values (asked for only when
    /// the page opens or closes).
    pub fn step(&mut self, on_page: bool, now: impl FnOnce() -> Snapshot) {
        if on_page == self.on_page {
            return;
        }
        self.on_page = on_page;
        let now = now();
        if on_page {
            self.baseline.get_or_insert(now);
            self.due = None;
            return;
        }
        self.due = self.due_after(&now);
    }

    /// The rows changed on leaving the page with `now`, if the question is due: some row
    /// differs from the baseline, and the player has not answered Later to these values.
    fn due_after(&self, now: &Snapshot) -> Option<Vec<&'static str>> {
        let changed = changed_rows(self.baseline.as_deref()?, now);
        (!changed.is_empty() && self.answered.as_ref() != Some(now)).then_some(changed)
    }

    /// The rows the question names, while it is due.
    pub fn due(&self) -> Option<&[&'static str]> {
        self.due.as_deref()
    }

    /// The question was shown: it is not due again until the page is left again.
    fn taken(&mut self) -> Option<Vec<&'static str>> {
        self.due.take()
    }

    /// Later: these values do not ask again.
    pub fn later(&mut self, now: Snapshot) {
        self.answered = Some(now);
        self.due = None;
    }
}

/// Where the question is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// The main menu: no game to keep.
    MainMenu,
    /// A game; `no_save` says why it cannot be saved now, if it cannot.
    Game { no_save: Option<String> },
}

/// A choice of the question.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    SaveAndRestart,
    Restart,
    Later,
}

/// The choices the question offers at `place`, the first one chosen at first.
pub fn choices(place: &Place) -> Vec<Choice> {
    match place {
        Place::Game { no_save: None } => vec![Choice::SaveAndRestart, Choice::Restart, Choice::Later],
        _ => vec![Choice::Restart, Choice::Later],
    }
}

/// What a choice does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Save as `name` (to `path`), then load it in a new run.
    SaveThenLoad { name: String, path: PathBuf },
    /// Start again at the main menu.
    ToMainMenu,
    /// Nothing now.
    Nothing,
}

/// What `choice` does at `place`; `new_save` is the new slot's name and file, or why there
/// is none (no saves folder).
pub fn outcome(choice: Choice, place: &Place, new_save: Result<(String, PathBuf), String>) -> Result<Outcome, String> {
    match (choice, place) {
        (Choice::Later, _) => Ok(Outcome::Nothing),
        (Choice::Restart, _) => Ok(Outcome::ToMainMenu),
        (Choice::SaveAndRestart, Place::Game { no_save: None }) => new_save.map(|(name, path)| Outcome::SaveThenLoad { name, path }),
        (Choice::SaveAndRestart, Place::Game { no_save: Some(why) }) => Err(why.clone()),
        (Choice::SaveAndRestart, Place::MainMenu) => Err("there is no game to save".into()),
    }
}

/// The question's words for a choice.
fn label(choice: Choice, place: &Place) -> &'static str {
    match (choice, place) {
        (Choice::SaveAndRestart, _) => tr("Save to a new slot and restart"),
        (Choice::Restart, Place::MainMenu) => tr("Restart now"),
        (Choice::Restart, Place::Game { .. }) => tr("Restart without saving"),
        (Choice::Later, _) => tr("Later"),
    }
}

/// Where the question is.
#[derive(Debug, Default)]
enum Stage {
    #[default]
    Closed,
    Asking {
        place: Place,
        choices: Vec<Choice>,
        selected: usize,
        /// The changed rows' labels.
        rows: Vec<String>,
        /// The new slot's name, for the note.
        new_save: Option<String>,
        /// Why the last save did not happen.
        failed: Option<String>,
    },
    /// The save is being written; then it is loaded. `rows` as when asking.
    Saving { path: PathBuf, rows: Vec<String> },
}

/// The question (module notes).
#[derive(Resource, Default, Debug)]
struct Prompt {
    stage: Stage,
    dirty: bool,
    /// Closed this frame: [`FormOver`] is cleared next frame, so the key that closed it does
    /// nothing in the menu under it.
    closing: bool,
}

#[derive(Component)]
struct PromptRoot;

pub(super) fn add(app: &mut App) {
    app.init_resource::<RestartPromptSwitch>()
        .init_resource::<Watch>()
        .init_resource::<Prompt>()
        .add_systems(PreUpdate, clear_form_over)
        .add_systems(Update, (keys, clicks, follow_save, watch, draw).chain().after(crate::PlaySet::Ui));
    add_setting(
        app,
        Setting {
            key: KEY,
            group: super::GROUP_MENUS,
            label: "Offer a restart after changes",
            note: "On leaving Settings after changing a row that takes effect at the next start, asks to restart NVForever now, in a game saving to a new slot first.",
            switches: "",
            get: |w| w.resource::<RestartPromptSwitch>().0,
            set: |w, on| w.resource_mut::<RestartPromptSwitch>().0 = on,
            slider: None,
        },
    );
}

fn clear_form_over(mut p: ResMut<Prompt>, over: Option<ResMut<FormOver>>) {
    if p.closing {
        p.closing = false;
        if let Some(mut over) = over {
            over.set_if_neq(FormOver(false));
        }
    }
}

/// Where the question would be asked now.
fn place_now(world: &World) -> Place {
    if world.get_resource::<crate::main_menu::MainMenu>().is_some_and(|m| m.open) {
        return Place::MainMenu;
    }
    Place::Game { no_save: crate::save::not_now(world).or_else(|| world.get_resource::<crate::save::SaveConfig>().is_none().then(|| "saving is not set up in this run".into())) }
}

/// Whether the question may come up now: the pause menu's column (or the main menu) is
/// up, and nothing else asks or covers it.
fn free_to_ask(world: &World) -> bool {
    world.get_resource::<Paused>().is_some_and(|p| p.0)
        && world.get_resource::<Page>().is_some_and(|p| *p == Page::Main)
        && !world.get_resource::<FormOver>().is_some_and(|f| f.0)
        && !world.get_resource::<PauseView>().is_some_and(|v| v.confirm.is_some() || v.delete_ask.is_some() || v.overwrite_ask.is_some())
        && !world.get_resource::<crate::loading::Loading>().is_some_and(|l| l.active())
}

/// Follow the settings page, and ask when the question is due.
fn watch(world: &mut World) {
    let on_page = world.get_resource::<Paused>().is_some_and(|p| p.0) && world.get_resource::<Page>().is_some_and(|p| matches!(p, Page::Settings { .. }));
    if world.resource::<Watch>().on_page != on_page {
        let now = snapshot(world);
        world.resource_mut::<Watch>().step(on_page, || now);
    }
    if !world.resource::<RestartPromptSwitch>().0 || world.resource::<Watch>().due().is_none() || !matches!(world.resource::<Prompt>().stage, Stage::Closed) || !free_to_ask(world) {
        return;
    }
    let Some(keys) = world.resource_mut::<Watch>().taken() else { return };
    let place = place_now(world);
    let settings = world.resource::<Settings>();
    let rows: Vec<String> = keys.iter().filter_map(|k| settings.list().iter().find(|r| r.key == *k)).map(|r| super::on_page(r.label)).collect();
    let new_save = match &place {
        Place::Game { no_save: None } => world.get_resource::<crate::save::SaveConfig>().map(super::new_save_name),
        _ => None,
    };
    info!("restart prompt: asked ({})", keys.join(", "));
    let choices = choices(&place);
    let mut p = world.resource_mut::<Prompt>();
    p.stage = Stage::Asking { place, choices, selected: 0, rows, new_save, failed: None };
    p.dirty = true;
    world.resource_mut::<FormOver>().set_if_neq(FormOver(true));
}

/// Take `choice` (module notes).
fn take(world: &mut World, choice: Choice) {
    let Stage::Asking { place, .. } = &world.resource::<Prompt>().stage else { return };
    let place = place.clone();
    let new_save = world.get_resource::<crate::save::SaveConfig>().ok_or_else(|| "saving is not set up in this run".to_string()).and_then(|cfg| {
        let name = super::new_save_name(cfg);
        fnv_save::check_manual_name(&name).map_err(|e| e.to_string())?;
        cfg.path_of(&name).map(|path| (name, path))
    });
    info!("restart prompt: {choice:?}");
    match outcome(choice, &place, new_save) {
        Ok(Outcome::Nothing) => {
            let now = snapshot(world);
            world.resource_mut::<Watch>().later(now);
            close(&mut world.resource_mut::<Prompt>());
        }
        // The hand-over's loading screen comes over the menu; if the new run cannot start,
        // the menu is the player's again (`handoff.rs`).
        Ok(Outcome::ToMainMenu) => {
            world.write_message(MainMenuRequest);
            close(&mut world.resource_mut::<Prompt>());
        }
        Ok(Outcome::SaveThenLoad { name, path }) => {
            info!("restart prompt: saving as {name:?} before the restart");
            world.write_message(crate::save::SaveRequest { name, kind: fnv_save::SaveKind::Manual });
            let mut p = world.resource_mut::<Prompt>();
            let rows = match std::mem::take(&mut p.stage) {
                Stage::Asking { rows, .. } => rows,
                _ => Vec::new(),
            };
            p.stage = Stage::Saving { path, rows };
            p.dirty = true;
        }
        Err(why) => failed(&mut world.resource_mut::<Prompt>(), why),
    }
}

/// The save did not happen: the question stays, without the save.
fn failed(p: &mut Prompt, why: String) {
    warn!("restart prompt: the save failed: {why}");
    let failed = Some(why.clone());
    let place = Place::Game { no_save: Some(why) };
    let rows = match std::mem::take(&mut p.stage) {
        Stage::Asking { rows, .. } | Stage::Saving { rows, .. } => rows,
        Stage::Closed => Vec::new(),
    };
    p.stage = Stage::Asking { choices: choices(&place), place, selected: 0, rows, new_save: None, failed };
    p.dirty = true;
}

fn close(p: &mut Prompt) {
    p.stage = Stage::Closed;
    p.closing = true;
    p.dirty = true;
}

/// The question's keys.
fn keys(world: &mut World) {
    let Some(keys) = world.get_resource::<ButtonInput<KeyCode>>() else { return };
    let up = keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::ArrowLeft]);
    let down = keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::ArrowRight]);
    let pick = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]);
    let esc = keys.just_pressed(KeyCode::Escape);
    let mut p = world.resource_mut::<Prompt>();
    let Stage::Asking { choices, selected, .. } = &mut p.stage else { return };
    let n = choices.len();
    let chosen = *selected;
    let (step, choice) = (if up { n - 1 } else { usize::from(down) }, choices[chosen]);
    if step != 0 {
        *selected = (chosen + step) % n;
        p.dirty = true;
    }
    if esc {
        take(world, Choice::Later);
    } else if pick {
        take(world, choice);
    }
}

fn clicks(world: &mut World) {
    let mut q = world.query_filtered::<(&PointerState, &Choice), Changed<PointerState>>();
    let mut pressed = None;
    let mut hovered = None;
    for (s, c) in q.iter(world) {
        match s {
            PointerState::Pressed => pressed = Some(*c),
            PointerState::Hovered => hovered = Some(*c),
            _ => {}
        }
    }
    if let Some(c) = hovered {
        let mut p = world.resource_mut::<Prompt>();
        if let Stage::Asking { choices, selected, .. } = &mut p.stage {
            if let Some(i) = choices.iter().position(|x| *x == c).filter(|i| i != selected) {
                *selected = i;
                p.dirty = true;
            }
        }
    }
    if let Some(c) = pressed {
        take(world, c);
    }
}

/// The save written: load it in a new run; failed: say why.
fn follow_save(mut done: MessageReader<crate::save::SaveDone>, mut p: ResMut<Prompt>, mut loads: MessageWriter<crate::save::LoadRequest>) {
    let Stage::Saving { path, .. } = &p.stage else {
        done.clear();
        return;
    };
    let path = path.clone();
    let Some(d) = done.read().filter(|d| d.path == path).last().cloned() else { return };
    match d.result {
        Ok(()) => {
            info!("restart prompt: saved {}; loading it in a new run", path.display());
            loads.write(crate::save::LoadRequest { path });
            close(&mut p);
        }
        Err(why) => failed(&mut p, why),
    }
}

/// Lines of `text` wrapped at `width`, as a node of their height.
fn block(p: &mut ChildSpawnerCommands, face: &Face, text: &str, color: Color) {
    let lines = face.font.lines(text, Some(TEXT_WIDTH));
    let step = face.font.size;
    p.spawn(Node { width: u(TEXT_WIDTH), height: u(step * lines.len() as f32), flex_shrink: 0.0, ..default() }).with_children(|b| {
        for (i, line) in lines.iter().enumerate() {
            set_line(b, face, line, 0.0, step * (i as f32 + 0.8), color);
        }
    });
}

/// A choice's button, bright with its box filled when chosen.
fn button(p: &mut ChildSpawnerCommands, face: &Face, text: &str, choice: Choice, on: bool) {
    let (bright, dim) = (amber(255.0), amber(170.0));
    let line = face.font.lines(text, None).into_iter().next().unwrap_or_default();
    let h = face.font.size;
    p.spawn((
        Node { padding: UiRect::axes(u(14.0), u(4.0)), border: UiRect::all(Val::Px(1.0)), ..default() },
        BorderColor::all(if on { bright } else { dim }),
        BackgroundColor(if on { amber(40.0) } else { Color::NONE }),
        UiButton,
        choice,
    ))
    .with_children(|b| {
        b.spawn(Node { width: u(line.width), height: u(h), ..default() }).with_children(|t| set_line(t, face, &line, 0.0, h * 0.8, if on { bright } else { dim }));
    });
}

/// The question's notes under the rows.
fn notes(place: &Place, new_save: Option<&str>, failed: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(why) = failed {
        out.push(trf("The game was not saved: {why}.", &[("why", &why)]));
    }
    match place {
        Place::Game { no_save: None } => {
            if let Some(name) = new_save {
                out.push(trf("Saving first writes a new save, \"{name}\", and loads it once NVForever has started again; no save is written over.", &[("name", &name)]));
            }
            out.push(tr("Restarting without saving opens the main menu: what was not saved is lost.").to_string());
        }
        Place::Game { no_save: Some(why) } => {
            if failed.is_none() {
                out.push(trf("The game cannot be saved now ({why}).", &[("why", why)]));
            }
            out.push(tr("Restarting without saving opens the main menu: what was not saved is lost.").to_string());
        }
        Place::MainMenu => {}
    }
    out
}

fn draw(mut commands: Commands, mut p: ResMut<Prompt>, roots: Query<Entity, With<PromptRoot>>, look: Option<Res<PauseLook>>) {
    if !std::mem::take(&mut p.dirty) {
        return;
    }
    for e in &roots {
        commands.entity(e).despawn();
    }
    let Some(look) = look else { return };
    let (title, small) = (&look.faces.entry, &look.faces.small);
    let (bright, dim) = (amber(255.0), amber(170.0));
    let full = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() };
    let panel = Node { width: u(PANEL_WIDTH), flex_direction: FlexDirection::Column, padding: UiRect::all(u(24.0)), row_gap: u(10.0), border: UiRect::all(Val::Px(2.0)), ..default() };
    match &p.stage {
        Stage::Closed => {}
        Stage::Saving { .. } => {
            commands.spawn((PromptRoot, full, form_shade(), GlobalZIndex(FORM_Z))).with_children(|root| {
                root.spawn((panel, form_panel(), BorderColor::all(dim))).with_children(|p| {
                    block(p, title, tr("Restart NVForever"), bright);
                    block(p, small, tr("Saving..."), dim);
                });
            });
        }
        Stage::Asking { place, choices, selected, rows, new_save, failed } => {
            commands.spawn((PromptRoot, full, form_shade(), GlobalZIndex(FORM_Z))).with_children(|root| {
                root.spawn((panel, form_panel(), BorderColor::all(dim))).with_children(|p| {
                    block(p, title, tr("Restart NVForever?"), bright);
                    block(p, small, &trf("These changes take effect when NVForever starts again: {rows}.", &[("rows", &rows.join(", "))]), bright);
                    for line in notes(place, new_save.as_deref(), failed.as_deref()) {
                        block(p, small, &line, dim);
                    }
                    p.spawn(Node { flex_direction: FlexDirection::Row, column_gap: u(16.0), justify_content: JustifyContent::FlexEnd, margin: UiRect::top(u(6.0)), ..default() }).with_children(|r| {
                        for (i, c) in choices.iter().enumerate() {
                            let text = if *c == Choice::Later { format!("{}  Esc", label(*c, place)) } else { label(*c, place).to_string() };
                            button(r, small, &text, *c, i == *selected);
                        }
                    });
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_row_read_at_the_start_is_found() {
        let before = vec![("texture-size", 2.0), ("ui-scale", 1.0)];
        assert!(changed_rows(&before, &before).is_empty());
        assert_eq!(changed_rows(&before, &[("texture-size", 1.0), ("ui-scale", 1.0)]), ["texture-size"]);
        // A row registered since counts as changed.
        assert_eq!(changed_rows(&before[..1], &before), ["ui-scale"]);
    }

    #[test]
    fn leaving_the_page_asks_only_after_a_real_change() {
        let start = vec![("texture-size", 2.0)];
        let changed = vec![("texture-size", 1.0)];
        let mut w = Watch::default();
        // Opened and left with nothing changed.
        w.step(true, || start.clone());
        w.step(false, || start.clone());
        assert!(w.due().is_none());
        // Changed and changed back: nothing.
        w.step(true, || changed.clone());
        w.step(false, || start.clone());
        assert!(w.due().is_none(), "a row changed back asks nothing");
        // Changed: due, naming the row; still due across frames off the page.
        w.step(true, || start.clone());
        w.step(false, || changed.clone());
        assert_eq!(w.due(), Some(&["texture-size"][..]));
        w.step(false, || unreachable!("no snapshot while nothing moves"));
        assert!(w.due().is_some());
        // Opening the page again holds it back until it is left again.
        w.step(true, || changed.clone());
        assert!(w.due().is_none());
        w.step(false, || changed.clone());
        assert!(w.due().is_some(), "the baseline is the first opening's");
    }

    #[test]
    fn later_holds_the_same_changes_but_not_a_further_one() {
        let mut w = Watch::default();
        w.step(true, || vec![("a", 0.0), ("b", 0.0)]);
        w.step(false, || vec![("a", 1.0), ("b", 0.0)]);
        assert!(w.taken().is_some());
        w.later(vec![("a", 1.0), ("b", 0.0)]);
        w.step(true, || vec![("a", 1.0), ("b", 0.0)]);
        w.step(false, || vec![("a", 1.0), ("b", 0.0)]);
        assert!(w.due().is_none(), "Later: the same values ask nothing");
        w.step(true, || vec![("a", 1.0), ("b", 0.0)]);
        w.step(false, || vec![("a", 1.0), ("b", 1.0)]);
        assert_eq!(w.due(), Some(&["a", "b"][..]), "a further change asks, naming every changed row");
    }

    #[test]
    fn the_choices_fit_the_place() {
        assert_eq!(choices(&Place::Game { no_save: None }), [Choice::SaveAndRestart, Choice::Restart, Choice::Later]);
        assert_eq!(choices(&Place::Game { no_save: Some("in combat".into()) }), [Choice::Restart, Choice::Later]);
        assert_eq!(choices(&Place::MainMenu), [Choice::Restart, Choice::Later]);
        assert_eq!(label(Choice::Restart, &Place::MainMenu), "Restart now");
        assert_eq!(label(Choice::Restart, &Place::Game { no_save: None }), "Restart without saving");
    }

    #[test]
    fn each_choice_does_what_it_says() {
        let game = Place::Game { no_save: None };
        let slot = || Ok(("Save 4".to_string(), PathBuf::from("saves/Save 4.nvfsave")));
        assert_eq!(outcome(Choice::SaveAndRestart, &game, slot()), Ok(Outcome::SaveThenLoad { name: "Save 4".into(), path: PathBuf::from("saves/Save 4.nvfsave") }));
        assert_eq!(outcome(Choice::Restart, &game, slot()), Ok(Outcome::ToMainMenu));
        assert_eq!(outcome(Choice::Restart, &Place::MainMenu, slot()), Ok(Outcome::ToMainMenu));
        assert_eq!(outcome(Choice::Later, &game, slot()), Ok(Outcome::Nothing));
        // No saves folder, or a game that cannot be saved now: the save says why, nothing restarts.
        assert_eq!(outcome(Choice::SaveAndRestart, &game, Err("no folder".into())), Err("no folder".into()));
        assert_eq!(outcome(Choice::SaveAndRestart, &Place::Game { no_save: Some("in combat".into()) }, slot()), Err("in combat".into()));
        assert!(outcome(Choice::SaveAndRestart, &Place::MainMenu, slot()).is_err());
    }

    #[test]
    fn a_failed_save_keeps_the_question_without_the_save() {
        let mut p = Prompt { stage: Stage::Saving { path: PathBuf::from("x"), rows: vec!["Texture Size".into()] }, ..default() };
        failed(&mut p, "disk full".into());
        let Stage::Asking { choices, failed, place, rows, .. } = &p.stage else { panic!("{:?}", p.stage) };
        assert_eq!(choices, &[Choice::Restart, Choice::Later]);
        assert_eq!(rows, &["Texture Size"], "the question still names the rows");
        assert_eq!(failed.as_deref(), Some("disk full"));
        assert_eq!(notes(place, None, failed.as_deref())[0], "The game was not saved: disk full.");
    }

    #[derive(Resource, Default)]
    struct Size(bool);

    /// A world with the question's row on and one row read at the start (`size`), the pause
    /// menu up on the settings page.
    fn world_on_settings() -> App {
        let mut app = App::new();
        app.add_message::<MainMenuRequest>().add_message::<crate::save::SaveRequest>().init_resource::<FormOver>().init_resource::<Size>();
        add(&mut app);
        add_setting(&mut app, Setting { key: "size", group: "Graphics", label: "Texture size", note: "From the next start.", switches: "", get: |w| w.resource::<Size>().0, set: |w, on| w.resource_mut::<Size>().0 = on, slider: None });
        crate::settings::set_applies_at_start(&mut app, "size");
        app.world_mut().resource_mut::<RestartPromptSwitch>().0 = true;
        app.insert_resource(Paused(true)).insert_resource(Page::Settings { selected: None });
        watch(app.world_mut());
        app
    }

    fn leave_settings(app: &mut App) {
        *app.world_mut().resource_mut::<Page>() = Page::Main;
        watch(app.world_mut());
    }

    fn asking(app: &App) -> Option<(Vec<Choice>, Vec<String>)> {
        match &app.world().resource::<Prompt>().stage {
            Stage::Asking { choices, rows, .. } => Some((choices.clone(), rows.clone())),
            _ => None,
        }
    }

    #[test]
    fn leaving_settings_after_a_start_time_change_asks_and_each_choice_answers() {
        // Nothing changed: no question.
        let mut app = world_on_settings();
        leave_settings(&mut app);
        assert!(asking(&app).is_none());
        // Changed: asked over the column, the row named; no saves folder here, so no save offered.
        let mut app = world_on_settings();
        app.world_mut().resource_mut::<Size>().0 = true;
        leave_settings(&mut app);
        let (choices, rows) = asking(&app).expect("asked");
        assert_eq!(choices, [Choice::Restart, Choice::Later]);
        assert_eq!(rows, ["Texture Size"]);
        assert!(app.world().resource::<FormOver>().0, "the pause menu takes no key meanwhile");
        // Restart: the hand-over's return to the main menu, and the question closes.
        take(app.world_mut(), Choice::Restart);
        assert_eq!(app.world().resource::<Messages<MainMenuRequest>>().len(), 1);
        assert!(asking(&app).is_none());
        // Later on another world: nothing asked of the hand-over, and the same values do not ask again.
        let mut app = world_on_settings();
        app.world_mut().resource_mut::<Size>().0 = true;
        leave_settings(&mut app);
        take(app.world_mut(), Choice::Later);
        assert!(app.world().resource::<Messages<MainMenuRequest>>().is_empty());
        *app.world_mut().resource_mut::<Page>() = Page::Settings { selected: None };
        watch(app.world_mut());
        leave_settings(&mut app);
        assert!(asking(&app).is_none(), "Later holds");
    }

    #[test]
    fn the_row_off_asks_nothing() {
        let mut app = world_on_settings();
        app.world_mut().resource_mut::<RestartPromptSwitch>().0 = false;
        app.world_mut().resource_mut::<Size>().0 = true;
        leave_settings(&mut app);
        assert!(asking(&app).is_none());
        assert!(!app.world().resource::<FormOver>().0);
    }

    #[test]
    fn the_row_is_off_by_default_and_its_note_fits() {
        assert!(!RestartPromptSwitch::default().0);
        let mut app = App::new();
        add(&mut app);
        let settings = app.world().resource::<Settings>();
        let row = settings.list().iter().find(|r| r.key == KEY).expect("registered");
        assert!(row.note.chars().count() <= 200, "{}", row.note.len());
        assert!(!(row.get)(app.world()));
        assert!(!settings.applies_at_start(KEY), "the question's own row takes effect at once");
    }
}
