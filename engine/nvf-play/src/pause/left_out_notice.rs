//! The notice that plugins were left out at the start (#9500; docs/design/broken-files.md §4).
//!
//! A plugin whose master is missing or loads after it is left out and the game goes on
//! without it (`fnv_esm::loadorder::drop_unloadable`; the owner's rule). The launcher marks
//! such plugins before Play, but a game started from Mod Organizer 2, Vortex or a shortcut
//! never passes that check, and the log alone does not reach the player. So a panel over the
//! main menu names each plugin, why it was left out and the master it needs [design]:
//!
//! - **When**: the main menu is up with nothing over it (no loading screen, form or message
//!   box); in a run that starts in a game (`--load`), the first time the pause menu is
//!   opened. nvforever gives the list ([`LeftOutNotice`]) only in a run a player watches
//!   (`left_out.rs`), so an unattended run never shows it.
//! - **Once per set**: closing it writes the set to a small file ([`LeftOutNotice::record`],
//!   in NVForever's cache folder), and the same set is not shown again; another plugin, reason
//!   or master shows it again ([`due`]). A start with nothing left out forgets the set, so a
//!   problem that comes back is told again.
//! - **A long list** is cut at [`SHOWN`] plugins, with how many more and where the log is.
//!
//! Enter, Space, Esc or a click on OK closes it. The menu under it takes no key or click
//! meanwhile ([`FormOver`]). The words are our own.
//! Log: `left-out plugins: told the player (<n>)`, `left-out plugins: notice closed`.

use super::{form_panel, form_shade, FormOver, Page, PauseLook, PauseView, Paused, FORM_Z};
use crate::interface::{amber, set_line, u, units_at, Face};
use crate::ui_pointer::{Button as UiButton, PointerState};
use bevy::prelude::*;
use fnv_util::words::{tr, trf};
use std::path::{Path, PathBuf};

/// The most plugins the panel names; the log names them all [design].
pub const SHOWN: usize = 8;
/// The most characters of a file name on the panel [design].
const NAME_CHARS: usize = 60;
/// The panel's width and its text's, interface units (the view is 960 high) [design].
const PANEL_WIDTH: f32 = 1000.0;
const TEXT_WIDTH: f32 = PANEL_WIDTH - 48.0;

/// Why a plugin was left out of the load order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Its master is not in the load order.
    Missing { master: String },
    /// Its master loads after it.
    Later { master: String },
    /// Its master is in the load order and was itself left out.
    MasterLeftOut { master: String },
    /// Its file is not there, or cannot be read.
    Unreadable,
    /// Another copy of it is loaded already.
    Twice,
    /// It is past the 255th.
    TooMany,
}

/// A plugin left out of the load order at the start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub plugin: String,
    pub why: Why,
}

/// The plugins to tell the player about, given by nvforever when there are any ([`due`]).
#[derive(Resource, Debug, Clone)]
pub struct LeftOutNotice {
    pub left_out: Vec<LeftOut>,
    /// The run's log as shown to the player, if there is one.
    pub log: Option<String>,
    /// Where the set is kept once the player has closed the notice.
    pub record: Option<PathBuf>,
}

/// A set of left-out plugins as its record holds it: a line each, sorted, so the same set in
/// another order is the same set.
pub fn signature(left_out: &[LeftOut]) -> String {
    let mut lines: Vec<String> = left_out
        .iter()
        .map(|l| {
            let (why, master) = match &l.why {
                Why::Missing { master } => ("missing", master.as_str()),
                Why::Later { master } => ("later", master.as_str()),
                Why::MasterLeftOut { master } => ("master left out", master.as_str()),
                Why::Unreadable => ("unreadable", ""),
                Why::Twice => ("twice", ""),
                Why::TooMany => ("too many", ""),
            };
            format!("{}\t{why}\t{}\n", l.plugin.to_lowercase(), master.to_lowercase())
        })
        .collect();
    lines.sort();
    lines.concat()
}

/// Whether the notice is due at this start: some plugin is left out, and the player has not
/// closed the notice of this very set (`record`). With nothing left out the record goes.
pub fn due(left_out: &[LeftOut], record: Option<&Path>) -> bool {
    let told = record.and_then(|p| std::fs::read_to_string(p).ok());
    if left_out.is_empty() {
        if let Some(p) = record.filter(|_| told.is_some()) {
            if let Err(e) = std::fs::remove_file(p) {
                warn!("left-out plugins: {}: {e}", p.display());
            }
        }
        return false;
    }
    told.is_none_or(|t| t != signature(left_out))
}

/// Keep the set the player was told of (never in the game's folders: `guard_write`).
fn keep(record: &Path, left_out: &[LeftOut]) -> Result<(), String> {
    fnv_install::guard_write(record, None).map_err(|e| e.to_string())?;
    if let Some(dir) = record.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fnv_install::write_whole(record, signature(left_out).as_bytes()).map_err(|e| e.to_string())
}

/// A file name cut to [`NAME_CHARS`].
fn short(name: &str) -> String {
    if name.chars().count() <= NAME_CHARS {
        return name.to_string();
    }
    format!("{}...", name.chars().take(NAME_CHARS - 3).collect::<String>())
}

/// The line of one plugin: its name, why, and the master.
fn line(l: &LeftOut) -> String {
    let plugin = short(&l.plugin);
    let with = |text: &'static str, master: &str| trf(text, &[("plugin", &plugin), ("master", &short(master))]);
    match &l.why {
        Why::Missing { master } => with("{plugin}: needs {master}, which is not installed or not turned on.", master),
        Why::Later { master } => with("{plugin}: needs {master}, which loads after it.", master),
        Why::MasterLeftOut { master } => with("{plugin}: needs {master}, which was left out too.", master),
        Why::Unreadable => trf("{plugin}: its file is missing or cannot be read.", &[("plugin", &plugin)]),
        Why::Twice => trf("{plugin}: it is in the load order twice.", &[("plugin", &plugin)]),
        Why::TooMany => trf("{plugin}: more than 255 plugins are turned on.", &[("plugin", &plugin)]),
    }
}

/// What the notice says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub title: String,
    pub intro: String,
    /// A line per plugin, at most [`SHOWN`].
    pub plugins: Vec<String>,
    /// How many more there are and where they are named, when the list is cut.
    pub more: Option<String>,
    pub advice: String,
}

/// The notice's words for `left_out`; none when nothing was left out.
pub fn words(left_out: &[LeftOut], log: Option<&str>) -> Option<Words> {
    if left_out.is_empty() {
        return None;
    }
    let more = left_out.len().saturating_sub(SHOWN);
    Some(Words {
        title: tr("Plugins Left Out").to_string(),
        intro: tr("The game started without these plugins, so what they add or change is missing:").to_string(),
        plugins: left_out.iter().take(SHOWN).map(line).collect(),
        more: (more > 0).then(|| match log {
            Some(log) => trf("And {n} more. The log names them all: {log}", &[("n", &more), ("log", &log)]),
            None => trf("And {n} more.", &[("n", &more)]),
        }),
        advice: tr("To load them, install or turn on what they need, or move them below it in the load order, then start NVForever again. This is not shown again until the list changes.").to_string(),
    })
}

/// The panel's state.
#[derive(Resource, Default, Debug)]
struct Panel {
    open: bool,
    dirty: bool,
    /// Closed this frame: [`FormOver`] is cleared next frame, so the key that closed it does
    /// nothing in the menu under it.
    closing: bool,
}

#[derive(Component)]
struct NoticeRoot;

#[derive(Component)]
struct OkButton;

pub(super) fn add(app: &mut App) {
    app.init_resource::<Panel>()
        .add_systems(PreUpdate, clear_form_over.run_if(resource_exists::<LeftOutNotice>))
        .add_systems(Update, (close, open, draw).chain().after(crate::PlaySet::Ui).run_if(resource_exists::<LeftOutNotice>));
}

/// The frame after it closed: the menu under it has its keys again, and the notice is over
/// for this run.
fn clear_form_over(mut commands: Commands, mut p: ResMut<Panel>, over: Option<ResMut<FormOver>>) {
    if std::mem::take(&mut p.closing) {
        commands.remove_resource::<LeftOutNotice>();
        if let Some(mut over) = over {
            over.set_if_neq(FormOver(false));
        }
    }
}

/// Open once a menu's column is up and nothing else covers it or asks.
#[allow(clippy::too_many_arguments)]
fn open(
    notice: Res<LeftOutNotice>,
    mut p: ResMut<Panel>,
    over: Option<ResMut<FormOver>>,
    paused: Option<Res<Paused>>,
    page: Option<Res<Page>>,
    view: Option<Res<PauseView>>,
    loading: Option<Res<crate::loading::Loading>>,
    script: Option<Res<crate::script::ScriptState>>,
    look: Option<Res<PauseLook>>,
) {
    let Some(mut over) = over else { return };
    let menu_up = paused.is_some_and(|p| p.0) && page.is_some_and(|p| *p == Page::Main) && look.is_some();
    let covered = over.0
        || view.is_some_and(|v| v.confirm.is_some() || v.delete_ask.is_some() || v.overwrite_ask.is_some())
        || loading.is_some_and(|l| l.active())
        || script.is_some_and(|s| s.pause_message_has_input());
    if p.open || p.closing || !menu_up || covered {
        return;
    }
    p.open = true;
    p.dirty = true;
    over.0 = true;
    info!("left-out plugins: told the player ({})", notice.left_out.len());
}

/// Enter, Space, Esc or a click on OK closes it, and the set is kept.
fn close(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    clicks: Query<&PointerState, (With<OkButton>, Changed<PointerState>)>,
    notice: Res<LeftOutNotice>,
    mut p: ResMut<Panel>,
) {
    let key = keys.is_some_and(|k| k.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space, KeyCode::Escape]));
    if !p.open || !(key || clicks.iter().any(|s| *s == PointerState::Pressed)) {
        return;
    }
    p.open = false;
    p.closing = true;
    p.dirty = true;
    info!("left-out plugins: notice closed");
    if let Some(Err(e)) = notice.record.as_deref().map(|r| keep(r, &notice.left_out)) {
        warn!("left-out plugins: that the player was told could not be kept, so the next start tells it again: {e}");
    }
}

/// Lines of `text` wrapped at the panel's width, as a node of their height.
fn block(p: &mut ChildSpawnerCommands, face: &Face, text: &str, color: Color) {
    let lines = face.font.lines(text, Some(TEXT_WIDTH));
    let step = face.font.size;
    p.spawn(Node { width: u(TEXT_WIDTH), height: u(step * lines.len() as f32), flex_shrink: 0.0, ..default() }).with_children(|b| {
        for (i, line) in lines.iter().enumerate() {
            set_line(b, face, line, 0.0, step * (i as f32 + 0.8), color);
        }
    });
}

fn draw(mut commands: Commands, notice: Res<LeftOutNotice>, mut p: ResMut<Panel>, roots: Query<Entity, With<NoticeRoot>>, look: Option<Res<PauseLook>>) {
    if !std::mem::take(&mut p.dirty) {
        return;
    }
    for e in &roots {
        commands.entity(e).despawn();
    }
    let (true, Some(look), Some(words)) = (p.open, look, words(&notice.left_out, notice.log.as_deref())) else { return };
    // A full list takes most of the view's height: never drawn larger than the original's size.
    let _units = units_at(crate::interface::menu_scale().min(1.0));
    let (title, small) = (&look.faces.entry, &look.faces.small);
    let (bright, dim) = (amber(255.0), amber(170.0));
    let full = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() };
    let panel = Node { width: u(PANEL_WIDTH), flex_direction: FlexDirection::Column, padding: UiRect::all(u(24.0)), row_gap: u(8.0), border: UiRect::all(Val::Px(2.0)), ..default() };
    commands.spawn((NoticeRoot, full, form_shade(), GlobalZIndex(FORM_Z))).with_children(|root| {
        root.spawn((panel, form_panel(), BorderColor::all(dim))).with_children(|p| {
            block(p, title, &words.title, bright);
            block(p, small, &words.intro, dim);
            for line in &words.plugins {
                block(p, small, line, bright);
            }
            if let Some(more) = &words.more {
                block(p, small, more, bright);
            }
            block(p, small, &words.advice, dim);
            let ok = small.font.lines(tr("OK"), None).into_iter().next().unwrap_or_default();
            let h = small.font.size;
            p.spawn(Node { justify_content: JustifyContent::FlexEnd, margin: UiRect::top(u(6.0)), ..default() }).with_children(|r| {
                r.spawn((
                    Node { padding: UiRect::axes(u(28.0), u(4.0)), border: UiRect::all(Val::Px(1.0)), ..default() },
                    BorderColor::all(bright),
                    BackgroundColor(amber(40.0)),
                    UiButton,
                    OkButton,
                ))
                .with_children(|b| {
                    b.spawn(Node { width: u(ok.width), height: u(h), ..default() }).with_children(|t| set_line(t, small, &ok, 0.0, h * 0.8, bright));
                });
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing(plugin: &str, master: &str) -> LeftOut {
        LeftOut { plugin: plugin.into(), why: Why::Missing { master: master.into() } }
    }

    fn many(n: usize) -> Vec<LeftOut> {
        (0..n).map(|i| missing(&format!("Mod{i}.esp"), "Base.esm")).collect()
    }

    #[test]
    fn each_plugin_is_named_with_its_master_and_why() {
        let list = [
            missing("A.esp", "Gone.esm"),
            LeftOut { plugin: "B.esp".into(), why: Why::Later { master: "Late.esm".into() } },
            LeftOut { plugin: "C.esp".into(), why: Why::MasterLeftOut { master: "A.esp".into() } },
            LeftOut { plugin: "D.esp".into(), why: Why::Unreadable },
        ];
        let w = words(&list, Some("log.txt")).unwrap();
        assert_eq!(
            w.plugins,
            [
                "A.esp: needs Gone.esm, which is not installed or not turned on.",
                "B.esp: needs Late.esm, which loads after it.",
                "C.esp: needs A.esp, which was left out too.",
                "D.esp: its file is missing or cannot be read.",
            ]
        );
        assert_eq!(w.more, None, "a list shown whole points at no log");
        assert_eq!(words(&[], Some("log.txt")), None, "nothing left out, nothing said");
    }

    #[test]
    fn a_long_list_is_cut_and_points_at_the_log() {
        let w = words(&many(SHOWN), Some("log.txt")).unwrap();
        assert_eq!((w.plugins.len(), w.more), (SHOWN, None));
        let w = words(&many(SHOWN + 4), Some("log.txt")).unwrap();
        assert_eq!(w.plugins.len(), SHOWN);
        assert_eq!(w.more.as_deref(), Some("And 4 more. The log names them all: log.txt"));
        assert_eq!(words(&many(SHOWN + 1), None).unwrap().more.as_deref(), Some("And 1 more."));
        let long = words(&[missing(&"x".repeat(200), "M.esm")], None).unwrap();
        assert!(long.plugins[0].starts_with(&format!("{}...: needs M.esm", "x".repeat(NAME_CHARS - 3))), "{}", long.plugins[0]);
    }

    #[test]
    fn a_full_list_fits_the_view() {
        let faces = crate::start_menu::Faces::plain();
        let list: Vec<LeftOut> = (0..99).map(|_| missing(&"m".repeat(200), &"n".repeat(200))).collect();
        let w = words(&list, Some(&format!("%USERPROFILE%\\{}.log", "l".repeat(60)))).unwrap();
        let small = &faces.small.font;
        let texts: Vec<&str> = std::iter::once(&w.intro).chain(&w.plugins).chain(&w.more).chain([&w.advice]).map(String::as_str).collect();
        let lines: usize = texts.iter().map(|t| small.lines(t, Some(TEXT_WIDTH)).len()).sum();
        assert!(texts.iter().flat_map(|t| small.lines(t, Some(TEXT_WIDTH))).all(|l| l.width <= TEXT_WIDTH));
        // The title, the lines, the gaps between the blocks, the button's row and the padding.
        let height = faces.entry.font.size + small.size * lines as f32 + 8.0 * (texts.len() + 1) as f32 + (small.size + 16.0) + 52.0;
        assert!(height <= 960.0, "{height}");
    }

    #[test]
    fn the_same_set_is_told_once_and_another_again() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("cache").join("left-out-plugins.txt");
        let (a, b) = (missing("A.esp", "M.esm"), missing("B.esp", "M.esm"));
        let set = [a.clone(), b.clone()];
        assert!(due(&set, Some(&record)));
        keep(&record, &set).unwrap();
        assert!(!due(&set, Some(&record)));
        assert!(!due(&[b.clone(), a.clone()], Some(&record)), "the order does not matter");
        assert!(due(std::slice::from_ref(&a), Some(&record)), "a smaller set is another");
        let later = LeftOut { plugin: "B.esp".into(), why: Why::Later { master: "M.esm".into() } };
        assert!(due(&[a.clone(), later], Some(&record)), "another reason is another");
        // Nothing left out: nothing due, and the set is told again when it comes back.
        assert!(!due(&[], Some(&record)));
        assert!(!record.exists());
        assert!(due(&set, Some(&record)));
        assert!(due(&set, None) && !due(&[], None));
    }

    fn app_with(notice: Option<LeftOutNotice>) -> App {
        let mut app = App::new();
        app.init_resource::<FormOver>().init_resource::<ButtonInput<KeyCode>>().insert_resource(PauseLook::plain()).insert_resource(Paused(false)).insert_resource(Page::Main);
        add(&mut app);
        if let Some(n) = notice {
            app.insert_resource(n);
        }
        app
    }

    fn shown(app: &mut App) -> bool {
        let over = app.world().resource::<FormOver>().0;
        let drawn = app.world_mut().query_filtered::<(), With<NoticeRoot>>().iter(app.world()).count() == 1;
        assert_eq!(over, drawn, "the menu under it takes no key while it is drawn");
        drawn
    }

    #[test]
    fn it_shows_over_the_menu_and_a_key_closes_it_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("left-out-plugins.txt");
        let left_out = many(2);
        let mut app = app_with(Some(LeftOutNotice { left_out: left_out.clone(), log: None, record: Some(record.clone()) }));
        app.update();
        assert!(!shown(&mut app), "no menu is up yet");
        app.world_mut().resource_mut::<Paused>().0 = true;
        *app.world_mut().resource_mut::<Page>() = Page::Settings { selected: None };
        app.update();
        assert!(!shown(&mut app), "a page is over the column");
        *app.world_mut().resource_mut::<Page>() = Page::Main;
        // The key that opened the menu does not close the notice.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
        app.update();
        assert!(shown(&mut app));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        app.update();
        assert!(shown(&mut app) && !record.exists());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        assert!(app.world().resource::<FormOver>().0, "the closing key stays the notice's this frame");
        assert!(!due(&left_out, Some(&record)), "the set is kept");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        for _ in 0..3 {
            app.update();
            assert!(!shown(&mut app), "closed for this run");
        }
        assert!(!app.world().contains_resource::<LeftOutNotice>());
    }

    #[test]
    fn a_click_on_ok_closes_it_and_another_form_holds_it_back() {
        let mut app = app_with(Some(LeftOutNotice { left_out: many(1), log: None, record: None }));
        app.world_mut().resource_mut::<Paused>().0 = true;
        app.world_mut().resource_mut::<FormOver>().0 = true;
        app.update();
        assert!(!app.world().resource::<Panel>().open, "another form is up");
        app.world_mut().resource_mut::<FormOver>().0 = false;
        app.update();
        assert!(shown(&mut app));
        let ok = app.world_mut().query_filtered::<Entity, With<OkButton>>().single(app.world()).unwrap();
        app.world_mut().entity_mut(ok).insert(PointerState::Pressed);
        app.update();
        app.update();
        assert!(!shown(&mut app));
    }

    #[test]
    fn without_a_notice_nothing_shows() {
        let mut app = app_with(None);
        app.world_mut().resource_mut::<Paused>().0 = true;
        app.update();
        assert!(!shown(&mut app));
    }
}
