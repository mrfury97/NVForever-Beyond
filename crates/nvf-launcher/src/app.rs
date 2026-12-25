//! The launcher's window: Home (news), Settings, Mods and Game folder pages beside a bar
//! that starts the game.

use crate::catalog::{self, Catalog, Kind, Row};
use crate::catalog::rule_holds;
use crate::channel::{self as chan, shown_version, Channel};
use crate::home_folder;
use crate::intro;
use crate::launch::{self, Start};
use crate::news::{self, Post, Source};
use crate::path_box::{self, PathBox, PathKind};
use crate::system_dialog;
use crate::theme;
use crate::tools::{self, Tool};
use crate::update::{self, Msg, Phase};

mod mods_warning;
mod pictures;
pub(crate) mod scan;
mod themes;
use nvf_settings_layout::menu;
use eframe::egui::{self, load::Bytes, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Vec2};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use fnv_install::{guard_write, ini_get, ini_set, plugins, write_whole, Config, EngineHome, GameInstall};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

const LOGO: &[u8] = include_bytes!("../assets/logo-256.png");
/// The launcher's own keys in the home's INI.
const LAUNCHER: &str = "Launcher";
/// How much of a long post shows before "Read more".
const PREVIEW_CHARS: usize = 700;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Settings,
    Mods,
    CodeMods,
    Game,
    /// Co-op: what it is and Play Co-Op (the game's main menu, where co-op is turned on).
    Coop,
    /// Benchmark (#5085): runs the engine's benchmark and shows the newest result.
    Benchmark,
}

enum NewsState {
    Off,
    Loading,
    Shown(Source),
    Failed(String),
}

/// The Game folder page's NVForever.ini keys (#3483): the keys this launcher reads that are not
/// rows of the game's menu, the new game's start among them (#4313). `[Game] Path` has its own
/// box and Save on that page.
#[derive(Debug, Clone, Default, PartialEq)]
struct IniForm {
    /// `[General] sCharGenQuest` and `sIntroMovie` (src/start.rs).
    start: crate::start::Fields,
    /// `[Launcher] Exe`; empty starts the program beside the launcher.
    exe: String,
    /// `[Launcher] News`.
    news: bool,
    /// `[Launcher] CloseOnPlay`.
    close: bool,
}

impl IniForm {
    /// The form as the INI `text` has it, with the launcher's defaults for keys it lacks.
    fn read(text: &str) -> IniForm {
        let flag = |key, default| ini_get(text, LAUNCHER, key).map_or(default, |v| v != "0");
        IniForm {
            start: crate::start::Fields::read(text),
            exe: ini_get(text, LAUNCHER, "Exe").unwrap_or_default(),
            news: flag("News", true),
            close: flag("CloseOnPlay", false),
        }
    }

    /// The form as it would be saved: the typed program without surrounding spaces.
    fn trimmed(&self) -> IniForm {
        IniForm { exe: self.exe.trim().to_string(), ..self.clone() }
    }

    /// Why this form cannot be saved over `was` (the INI as read), if it cannot. Only a
    /// changed program is checked, so a saved one that went missing (an unplugged drive) does
    /// not stop the other keys being saved. An empty program clears `Exe`.
    fn check(&self, was: &IniForm, is_file: impl Fn(&str) -> bool) -> Result<(), String> {
        let now = self.trimmed();
        if now.exe != was.exe && !now.exe.is_empty() && !is_file(&now.exe) {
            return Err(format!("{} is not a file.", now.exe));
        }
        Ok(())
    }

    /// `text` with the keys this form changed from `was` set, as the game tabs' Save writes
    /// only the rows that changed; every other line is kept.
    fn apply(&self, was: &IniForm, text: &str) -> String {
        let now = self.trimmed();
        let flag = |on: bool| if on { "1" } else { "0" };
        let mut t = text.to_string();
        if now.start != was.start {
            t = now.start.write(&t);
        }
        if now.exe != was.exe {
            t = ini_set(&t, LAUNCHER, "Exe", &now.exe);
        }
        if now.news != was.news {
            t = ini_set(&t, LAUNCHER, "News", flag(now.news));
        }
        if now.close != was.close {
            t = ini_set(&t, LAUNCHER, "CloseOnPlay", flag(now.close));
        }
        t
    }
}

type NewsResult = Result<(Vec<Post>, Source), String>;
type NextResult = Result<Option<news::NextRelease>, String>;
type LatestResult = Result<Option<news::Latest>, String>;
type NightlyList = Result<Vec<news::Latest>, String>;

/// Where the updater is (docs/design/launcher.md "Updater").
enum Upd {
    Idle,
    Working { phase: Phase, done: u64, total: u64 },
    /// Downloaded and checked; installs as soon as the game is not running.
    Ready(update::Ready),
    Installing,
    /// The swap is done and the new launcher was started: this window is closing (#3117).
    Closing,
    Failed(String),
}

impl Upd {
    /// Whether a close of the window is refused: only during the swap itself. The launcher's
    /// own close after the swap arrives as a close request one frame later, so the state has
    /// to have left `Installing` by then or the launcher cancels its own close (#3117).
    fn refuses_close(&self) -> bool {
        matches!(self, Upd::Installing)
    }

    /// The state once the swap went in, by whether the new launcher could be started.
    fn installed(restarted: &Result<(), String>) -> Upd {
        if restarted.is_ok() { Upd::Closing } else { Upd::Idle }
    }
}

/// Where Remove mod puts a mod folder, as the player knows it.
const BIN: &str = if cfg!(windows) { "the Recycle Bin" } else { "the Trash" };

/// The launcher's version: its build's, or `NVF_LAUNCHER_VERSION` (a test aid: a launcher
/// that takes itself for an older version offers the newest release as an update, so the
/// updater can be tried against a real release; docs/design/launcher.md). A nightly's is its
/// build id (`20261212.1`): what its updater compares, names kept versions by and shows
/// through [`shown_version`] (docs/design/nightly-channel.md §5, §7).
fn version() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let built = nvf_build::build_id().filter(|id| news::is_build_id(id)).unwrap_or(env!("CARGO_PKG_VERSION"));
        std::env::var("NVF_LAUNCHER_VERSION").ok().filter(|v| update::test_aids() && update::safe_component(v)).unwrap_or_else(|| built.to_string())
    })
}

/// At start, before any window opens (main.rs): when the INI wants the other channel and it
/// is installed, start its launcher and say so; this one then exits (docs/design/
/// nightly-channel.md §7). Not after the updater or the other launcher started this one.
pub fn hand_over_to_wanted_channel() -> bool {
    let started_by_us = |a: &str| [chan::HANDOFF_ARG, "--updated", "--rolled-back"].contains(&a);
    if std::env::args().skip(1).any(|a| started_by_us(&a)) {
        return false;
    }
    let Some(home) = EngineHome::user() else { return false };
    let text = std::fs::read_to_string(home.config_file()).unwrap_or_default();
    let Some(here) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) else { return false };
    let Some(dir) = chan::handoff(Channel::this(), chan::wanted(&text), &here, chan::installed) else { return false };
    std::process::Command::new(dir.join(update::launcher_exe()))
        .args(crate::protocol::channel_args(std::env::args_os().skip(1)))
        .current_dir(dir)
        .spawn()
        .is_ok()
}

/// The test aid `NVF_LAUNCHER_UPDATE=now` (debug builds and tests only, like the other updater
/// aids): the update dialog's Update now is pressed for the tester, so a whole update (download,
/// swap, the new launcher started, this one closed) runs without a hand on the window (#5453).
/// The launcher the update starts (`--updated`) inherits the variable but does not update again.
fn auto_update(aid: Option<&str>, test_aids: bool, mut args: impl Iterator<Item = String>) -> bool {
    test_aids && aid == Some("now") && !args.any(|a| a == "--updated" || a == "--rolled-back")
}

/// The message line while the game starts, cleared when it ends without an error.
const STARTING: &str = "The game is starting…";

/// Play listed hand-copied mod folders off instead of loading them, so say so where Play is
/// pressed (#8237 review): before this they loaded, now they wait ticked on the Mods page.
fn new_folders_listed_message(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 new mod folder was added to the list, off: tick it on the Mods page to load it.".into()),
        n => Some(format!("{n} new mod folders were added to the list, off: tick them on the Mods page to load them.")),
    }
}

/// On a start with no game folder set (#2938): at the launcher's start, and on Play.
const NEEDS_FOLDER: &str = "Set your Fallout: New Vegas folder here, then Save: the game needs it to start.";
const NEEDS_FOLDER_FIRST: &str = "Set your Fallout: New Vegas folder first (here, then Save): the game cannot start without it.";

#[derive(Clone)]
struct NewestSave {
    path: PathBuf,
    name: String,
    detail: String,
    shot: Option<Arc<[u8]>>,
}

pub struct App {
    page: Page,
    inbox: Option<crate::protocol::Inbox>,
    code_mods: crate::codemods::view::Browser,
    home: Option<EngineHome>,
    ini_text: String,
    message: Option<(String, bool)>,
    // Settings.
    /// The game's settings menu (src/catalog.rs): its rows, its tabs' names and the words shown.
    rows: Vec<Row>,
    tabs: Vec<String>,
    tab_labels: Vec<String>,
    tab: usize,
    /// The Game folder page's NVForever.ini keys as edited ([`IniForm`]).
    ini: IniForm,
    /// `[Launcher] Scanlines`: the terminal themes' scanlines (docs/design/launcher-themes.md).
    scanlines: theme::Scanlines,
    /// The [`theme::revision`] egui's style was last set for: [`theme::apply`] runs again
    /// when it changes.
    theme_applied: u64,
    /// The player's themes, the dropdown's state and the theme editor (src/app/themes.rs).
    themes: themes::Themes,
    pictures: pictures::Pictures,
    words: HashMap<&'static str, &'static [&'static str]>,
    lists: HashMap<&'static str, &'static [&'static str]>,
    stored: BTreeMap<String, String>,
    edits: BTreeMap<String, String>,
    // Game folder.
    game_edit: String,
    /// The Home folder row's move waiting for the player's Move or Cancel (#6080).
    home_pending: Option<home_folder::Pending>,
    /// A home move running off the UI thread: its target and its answer.
    home_job: Option<(PathBuf, Receiver<Result<fnv_install::home_location::CopyReport, String>>)>,
    /// The start card's Custom… window, open while `Some`: the quest and film as typed there,
    /// put into the NVForever.ini card's start by its OK (#4288, #4313).
    start_custom: Option<crate::start::Fields>,
    // Mods.
    mods: Option<plugins::PluginList>,
    mods_dirty: bool,
    /// The row being dragged in the load order.
    mods_drag: Option<usize>,
    /// How many load-order backups to keep. The cap, not how many exist now.
    backup_max: u32,
    /// A lower cap waiting on a yes before the oldest backups are deleted.
    backup_cut: Option<u32>,
    /// The backup Load backup writes into a profile (`plugins-<this>.txt`).
    backup_pick: Option<String>,
    /// The mod list. A lower ticked mod wins a loose file. Apply does not link into Data.
    mod_rows: Vec<ModRow>,
    /// The mod row being dragged. A locked row stays put.
    mod_drag: Option<usize>,
    /// Plugin names found when the mod list was opened or refreshed.
    mods_present: HashSet<String>,
    /// Listed mods (lower case) whose folder is not there. They stay listed until removed.
    mod_missing: HashSet<String>,
    /// Plugins (lower case) of the missing mods, kept in the load order.
    kept_plugins: HashSet<String>,
    /// The window had focus at the last frame.
    was_focused: bool,
    /// A refresh by itself is due (the window got focus back); it waits while something holds it.
    auto_wanted: bool,
    /// The scan a refresh by itself is running on a thread of its own.
    auto_scan: Option<Receiver<scan::Scan>>,
    /// `notes_gen` when that scan was started.
    auto_gen: u64,
    /// The Mods page was open at the last frame.
    was_mods: bool,
    /// Scans of a refresh by itself that failed in a row (a thread that sent nothing, or a
    /// mods folder that could not be read); at the limit the refresh waits for the next focus.
    auto_retries: u8,
    /// When a failed scan is tried again. A deadline, not a frame count: the launcher is
    /// idle between frames, so counting frames could leave the retry waiting for the next
    /// interaction instead of the pause (peer review on #8256).
    auto_retry_at: Option<std::time::Instant>,
    /// What the last scan put on the page said; a scan that says the same changes nothing.
    scan_print: u64,
    /// Plugin name, then the ticked mods that contain it, top of the mod list first.
    plugin_folders: HashMap<String, Vec<String>>,
    /// What the header of each plugin the game would open says about its masters, by
    /// lowercase name.
    plugin_masters: HashMap<String, plugins::Masters>,
    /// Lowercase names of the plugins with a file the game opens: the mod folders that are
    /// on, the top of the mods folder, or Data (`plugins::layered_plugin_files`).
    plugin_files: HashSet<String>,
    /// The enabled plugins' master checks (`modlist::check_masters`), made again only when
    /// [`App::master_fingerprint`] changes.
    master_checks: HashMap<String, crate::modlist::MasterCheck>,
    master_key: Option<u64>,
    /// The part of that fingerprint the plugin files come from (the folders and the scan),
    /// so a plugin moved or ticked does not walk the mod folders again.
    master_files_key: Option<u64>,
    /// The plugins in the game's Data folder, by lowercase name, from the last folder scan.
    data_plugins: HashMap<String, PathBuf>,
    /// What each plugin file's header said, by path, so a folder switched on or off does not
    /// read every header again. Emptied by each folder scan.
    master_cache: HashMap<PathBuf, plugins::Masters>,
    /// Counts [`App::refresh_plugin_notes`] runs: the folders and files behind the checks.
    notes_gen: u64,
    /// A start waiting for "Play anyway" while plugins would be left out for their masters.
    master_ask: Option<Start>,
    /// The next start skips that question once (the player said Play anyway).
    masters_waved: bool,
    /// Plugin name, then the mod it belongs to. A lower mod wins.
    plugin_home: HashMap<String, String>,
    /// Plugin name, then where under the mods folder it is read from, for the page's rows as
    /// they are this frame (`plugin_origins`). `plugin_origin` adds `Data`.
    origins: HashMap<String, Origin>,
    /// Each mod folder's plugins, lower case, from the last folder scan (`plugins_in_tree`).
    row_plugins: HashMap<String, Vec<String>>,
    /// Plugins loose at the top of the mods folder, from the last folder scan.
    loose_plugins: HashSet<String>,
    /// The plugin list's view: load order, or sorted by the Origin column.
    plugin_sort: PluginSort,
    /// How many plugins each mod contains.
    folder_counts: HashMap<String, usize>,
    /// Loose files and plugins in each mod, relative to its Data folder when it has one.
    folder_files: HashMap<String, Vec<String>>,
    /// What each mod folder holds: data, game-root or both (`modlist::folder_type`), or
    /// `linked` when the folder in `mods` is a link to where it really sits.
    folder_types: HashMap<String, &'static str>,
    /// Each mod's note, from the last folder scan, so a search does not read the files.
    mod_notes: HashMap<String, String>,
    /// Each mod's install source line, from the last folder scan: the row's tooltip.
    mod_sources: HashMap<String, String>,
    /// The `mod-order.txt` lines already logged as not a mod this run, so a reload does not
    /// write the same line into `mods.log` again.
    not_mods_logged: HashSet<String>,
    /// The mod table's optional columns: priority and plugin count. Both start hidden.
    mod_col_priority: bool,
    mod_col_plugins: bool,
    /// Loose-file clashes. A lower ticked mod wins.
    clashes: HashMap<String, Vec<Clash>>,
    /// The find box on the load order.
    plugin_find: String,
    /// The find box on the mod list.
    mod_find: String,
    /// The plugin last clicked, so its mod is marked in the mod list.
    picked_plugin: Option<String>,
    /// Scroll the mod list to that mod once.
    mod_jump: bool,
    /// The Conflicts tab shows only the selected mods' conflicts.
    conflicts_selected_only: bool,
    /// The share of the page's width the mod list takes (`[Launcher] ModsSplit`).
    mods_split: f32,
    warning: mods_warning::Warning,
    /// Ctrl+F asked for the mod search box this frame.
    find_focus: bool,
    /// The Log tab's text, read from `mods.log` when the tab opens or Reload is pressed.
    mod_log: Option<String>,
    /// The Overwrite tab's files, as paths below the folder and their sizes, read when the tab
    /// opens or Reload is pressed.
    overwrite_list: Option<Vec<(String, u64)>>,
    /// The Tools tab's outside programs, from the home's `tools.txt`.
    tools: Vec<Tool>,
    /// The name typed for a new tool.
    tool_name: String,
    /// The tool whose name, path, arguments, folder and close box are being
    /// edited in the tool editor window (`tool_edit_window`).
    tool_edit: Option<usize>,
    tool_edit_name: String,
    tool_edit_path: String,
    tool_edit_args: String,
    tool_edit_work: String,
    tool_edit_close: bool,
    /// Why the editor's last Save was refused, shown in the window until the next Save or the
    /// editor is opened again.
    tool_edit_error: Option<String>,
    /// The programs already started once after the notice that they may change `Data`, by stored
    /// path (`tools-ack.txt`).
    tool_acks: std::collections::BTreeSet<String>,
    /// The tool whose first Run is waiting on that notice: its row and its stored path, so a row
    /// removed or edited meanwhile drops the question instead of starting another program.
    tool_ask: Option<(usize, String)>,
    /// The open path box (off Windows, where there is no file picker) and what it is for.
    path_box: Option<PathBox<PathFor>>,
    /// The desktop's file dialog while one is open (off Windows, `system_dialog.rs`), on a thread
    /// of its own, with the path box to open instead when no dialog could be shown. Dropping it
    /// (the launcher closing) closes the dialog program too.
    path_dialog: Option<(system_dialog::Dialog, PathBox<PathFor>)>,
    /// The Downloads tab's archives, from the home's `downloads` folder.
    downloads_list: Option<Vec<(String, u64)>>,
    /// The download the Downloads tab is asking to remove.
    library_remove: Option<String>,
    /// Archive copies into Downloads still running off the UI thread (`keep_download`).
    keep_jobs: Vec<KeepJob>,
    /// The window was closed while a Downloads copy ran: asking whether to quit anyway.
    keep_quit_ask: bool,
    /// The player chose to quit with a Downloads copy still running.
    keep_quit_ok: bool,
    /// The launcher's own close (`close_self`) held while a Downloads copy runs.
    own_close: Option<OwnClose>,
    /// Why an install's archive was not copied into Downloads, shown after the install's own
    /// message (`keep_download` runs before `finish_import` writes that).
    keep_note: Option<String>,
    /// The install step running off the UI thread, if any (#5396).
    install_job: Option<InstallJob>,
    /// Quit anyway was chosen while an install ran: when, so the window closes once the install
    /// has stopped (an unpack waits at most `QUIT_UNPACK_WAIT`, a copy until its undo is done).
    install_quitting: Option<std::time::Instant>,
    /// Apply is asking before it writes the lists.
    apply_ask: bool,
    /// The name typed for a profile. It is saved under the launcher's profiles folder, next to mods.
    profile_name: String,
    /// Profile name, then the folder that holds its mod list and load order.
    profile_choices: Vec<(String, PathBuf)>,
    /// The profile chosen in the list.
    profile_pick: Option<String>,
    /// Delete is asking before it removes that profile. Mod folders stay.
    profile_delete_ask: bool,
    /// A mod waiting for a new folder name.
    mod_rename: Option<usize>,
    mod_rename_text: String,
    /// A mod waiting to be moved to the system's bin ([`BIN`]).
    mod_recycle: Option<usize>,
    /// The load order shows this mod's plugins only.
    plugin_only_folder: Option<String>,
    /// The note on the open profile.
    profile_note: String,
    /// Archive names stored with the profile. The mod list does not show them.
    profile_archives: Vec<String>,
    /// Mod list and load order last saved or loaded, so the page can show unsaved changes.
    saved_lists: String,
    /// Plugins that were ticked before a mod was unticked, so ticking it again can put them back.
    plugin_ticks: HashMap<String, HashSet<String>>,
    /// The mod list before the last drag.
    drag_undo: Option<Vec<ModRow>>,
    /// Mods in the multi-select and the anchor a Shift+click range grows from (click, Ctrl+click, Shift+click).
    mod_selected: crate::mod_select::ModSelection,
    /// Plugins in the multi-select. Ctrl-click adds one.
    plugin_selected: HashSet<String>,
    /// 0 all, 1 ticked, 2 unticked, 3 has an overwrite, 4 has a plugin.
    mod_filter: u8,
    /// Play is asking because the mod list or the load order is unsaved.
    play_dirty_ask: bool,
    /// Set when Add profile would replace a profile that already has a mod list.
    profile_replace: Option<String>,
    /// The mod a new separator sits under.
    separator_at: Option<usize>,
    /// True: the new separator is inserted above that mod. False: below it.
    separator_above: bool,
    /// A separator being renamed. The window uses `separator_name`.
    separator_edit: Option<usize>,
    separator_name: String,
    /// Each mod's tags, by name without case, from the home's `mod-tags.txt` (the same in
    /// every profile).
    mod_tags: HashMap<String, Vec<String>>,
    /// The mod whose tags are being edited.
    tags_for: Option<String>,
    /// The tags the Tags window edits, as typed.
    tags_edit: String,
    /// The tags the open mod's files suggest: shown grey until the player adds one.
    tags_suggested: Vec<&'static str>,
    /// The separator whose colour is being picked, by name (no case).
    sep_colour_for: Option<String>,
    /// The colour the picker holds while it is open.
    sep_colour_edit: [u8; 3],
    /// Focus the separator name once when the window opens.
    separator_focus: bool,
    /// Loose files a ticked mod already has. The install waits until the player decides.
    install_warn: Vec<String>,
    install_ready: Option<PathBuf>,
    /// Which mod's note is open.
    mod_note_for: Option<String>,
    mod_note: String,
    /// An install held until the loose-file clash list has been read.
    held: Option<HeldInstall>,
    /// An archive with more than one folder that could be the mod.
    root_ask: Option<RootAsk>,
    /// The archive the open FOMOD was staged from.
    install_source: Option<PathBuf>,
    /// The remembered profile was already loaded this run.
    profile_restored: bool,
    /// The tab open on the right of the Mods page (`TAB_*`).
    right_tab: u8,
    /// Used once by the next install, when a dropped archive supplies a mod name.
    install_name: String,
    /// Quick Install is open. Nothing is copied yet.
    quick: Option<QuickAsk>,
    /// Manual install is open. Nothing is copied until OK.
    manual: Option<ManualAsk>,
    /// The profile bar, so a drop there is not installed as a mod.
    profile_rect: egui::Rect,
    /// An open FOMOD. Nothing else is added until it is finished.
    wizard: Option<crate::fomod::Wizard>,
    /// Bottom bar height. Saved when the user lets go of the grip.
    bar_h: f32,
    /// The displays, for the Resolution and Monitor lists (asked once at start).
    monitors: Vec<crate::display::Monitor>,
    /// This PC's graphics cards, for the GPU row (asked once at start, src/gpu.rs, #6636).
    gpus: Vec<nvf_settings_layout::gpu::Gpu>,
    /// This Windows build runs under Wine or Proton (src/wine.rs), for the known-crash hints
    /// (#8367, #8607).
    under_wine: bool,
    /// The Language list (the language files found at start).
    languages: Vec<crate::display::Choice>,
    /// "Delete them now": asking first, then the request's answer.
    reports_confirm: bool,
    /// DLSS: what this PC has (read at start and after a download), and the licence open.
    dlss: crate::dlss::Status,
    dlss_licence: bool,
    default_network: bool,
    #[cfg(windows)]
    ffx_licence: bool,
    #[cfg(windows)]
    ffx_rx: Option<Receiver<std::io::Result<()>>>,
    reports_rx: Option<Receiver<Result<crate::reports::Deleted, String>>>,
    // News.
    news: Vec<(Post, Option<Arc<[u8]>>)>,
    news_state: NewsState,
    news_rx: Option<Receiver<NewsResult>>,
    next_rx: Option<Receiver<NextResult>>,
    next: Option<news::NextRelease>,
    latest_rx: Option<Receiver<LatestResult>>,
    /// A release newer than this launcher, when GitHub has one.
    latest: Option<news::Latest>,
    expanded: HashSet<usize>,
    md: CommonMarkCache,
    // The updater.
    upd: Upd,
    upd_rx: Option<Receiver<Msg>>,
    upd_cancel: Arc<AtomicBool>,
    upd_open: bool,
    /// The test aid `NVF_LAUNCHER_UPDATE=now`: press Update now as soon as the dialog offers
    /// it ([`auto_update`]).
    upd_auto: bool,
    // The Stable / Nightly switch (crate::channel, docs/design/nightly-channel.md §5-§7).
    /// The newest nightly, fetched when the first switch's dialog opens on the stable launcher.
    nightly_rx: Option<Receiver<LatestResult>>,
    nightly_latest: Option<news::Latest>,
    nightly_error: Option<String>,
    /// The first switch's dialog (the nightly is not installed yet).
    switch_open: bool,
    /// Its "Copy my saves to Nightly" box.
    switch_copy_saves: bool,
    /// The update under way is that first install, into `<install>/nightly`.
    upd_new_nightly: bool,
    /// Remove Nightly's question.
    remove_nightly_ask: bool,
    /// On a nightly: the picker of every published nightly (#8081), its list (fetched when it
    /// opens) and the one picked to install in place of this one, which the update dialog shows
    /// instead of the newest.
    pick_open: bool,
    pick_rx: Option<Receiver<NightlyList>>,
    pick_list: Option<NightlyList>,
    upd_pick: Option<news::Latest>,
    // Starting the game.
    newest: Option<NewestSave>,
    /// Saves in the home, newest first. Continue loads `newest`.
    saves: Vec<NewestSave>,
    exe: Option<PathBuf>,
    /// The INI's `[Launcher] Exe` is inside the game folder and so not used
    /// ([`launch::find_game`]).
    exe_in_game_folder: bool,
    /// The game started with Play, watched off the window's thread (src/watch.rs, #6520).
    child: Option<crate::watch::Watch>,
    // The Benchmark page (#5085, src/bench.rs).
    /// A press of Run while its runs go; `None` when no benchmark runs.
    bench: Option<BenchPress>,
    /// The look picked on the page: "My settings", else the fixed preset.
    bench_mine: bool,
    bench_preset: crate::bench::Preset,
    /// The fixed look's quality preset picked on the page (`None`: not picked, the page's
    /// default, `bench::chosen_tier`).
    bench_quality: Option<crate::bench::Tier>,
    /// The quality presets whose file the game folder has, read when the page is drawn first,
    /// when it opens and when the INI is read again (its game folder may have changed).
    bench_tiers: Option<Vec<crate::bench::Tier>>,
    /// The newest press's results, read when the page opens and after a press (`None`: not
    /// read yet).
    bench_results: Option<Vec<(crate::bench::Found, String)>>,
    /// How the last press ended, shown under Run.
    bench_said: Option<(String, bool)>,
    /// "Send the result" ticked (off at each start of the launcher; shown only with reports on).
    bench_upload: bool,
    /// The engine's `benchmark upload: …` line of each run of this session, by its folder,
    /// for the result card.
    bench_uploads: HashMap<PathBuf, String>,
    /// Test aid: `NVF_LAUNCHER_SHOT=<file.png>[;page]` saves the window once the news has
    /// settled and closes (`NVF_LAUNCHER_PAGE`: home, settings, mods, game, coop, benchmark, intro,
    /// nightly-pick).
    shot: Option<(PathBuf, u32)>,
    /// Frames the shot waited for a background picture.
    shot_wait: u32,
    /// The first-launch introduction while it is open (src/intro.rs, #6624).
    intro: Option<intro::Tour>,
}

/// One press of the Benchmark page's Run: what every run of it starts with, its runs and the
/// one going.
struct BenchPress {
    setup: BenchSetup,
    chain: crate::bench::Chain,
    run: BenchRun,
    /// The scenes the press's finished runs skipped, and why (`bench::skipped`).
    skips: Vec<(String, String)>,
}

/// What every run of a press starts with: the same program, mod folders, look and window.
struct BenchSetup {
    exe: PathBuf,
    layers: Vec<PathBuf>,
    look: crate::bench::Look,
    window: Vec<String>,
    /// `--benchmark-upload` for every run of the press.
    upload: bool,
    /// `<home>/benchmarks`.
    benchmarks: PathBuf,
    /// The press's folder name; each run's folder is made from it (`bench::out_dir`).
    id: String,
}

/// One driver process of a press.
struct BenchRun {
    child: Child,
    rx: Receiver<String>,
    /// The driver's lines so far (the newest 200).
    lines: Vec<String>,
    out: PathBuf,
    started: std::time::Instant,
    /// The driver's exit and when it was seen: the run then reads the rest of its lines over
    /// the next frames (`bench::drained`) before it ends, never blocking the window.
    ended: Option<(Result<std::process::ExitStatus, String>, std::time::Instant)>,
}

impl BenchSetup {
    /// Start the driver for `suite` into its own new folder.
    fn start(&self, suite: crate::bench::Suite) -> std::io::Result<BenchRun> {
        let out = crate::bench::out_dir(&self.benchmarks, &self.id, suite);
        let args = crate::bench::Request { suite, look: self.look, window: &self.window, out: &out, upload: self.upload }.args();
        let (child, rx) = crate::bench::spawn(&self.exe, &args, &self.layers)?;
        Ok(BenchRun { child, rx, lines: Vec::new(), out, started: std::time::Instant::now(), ended: None })
    }
}

/// A row of the mod list (`fnv_install::mod_order`): a mod folder or a separator. A locked
/// mod stays put when another row is dragged.
type ModRow = fnv_install::mod_order::ModLine;

/// The Mods page's tabs on the right.
const TAB_PLUGINS: u8 = 0;
const TAB_CONFLICTS: u8 = 1;
const TAB_OVERWRITE: u8 = 2;
const TAB_LIBRARY: u8 = 3;
const TAB_SAVES: u8 = 4;
const TAB_TOOLS: u8 = 5;
const TAB_PROFILE: u8 = 6;
const TAB_FAQ: u8 = 7;
const TAB_RESOURCES: u8 = 8;
const TAB_LOG: u8 = 9;
/// Each tab: its id, label and tooltip, in the order shown.
const MOD_TABS: &[(u8, &str, &str)] = &[
    (TAB_PLUGINS, "Plugins", "Load order. An ESM should sit above the plugins that need it."),
    (TAB_CONFLICTS, "Conflicts", "Which mod wins each file two enabled mods both have."),
    (TAB_OVERWRITE, "Overwrite", "Files written outside any mod."),
    (TAB_LIBRARY, "Downloads", "Archives kept from installs."),
    (TAB_SAVES, "Saves", "Pick the save Continue uses."),
    (TAB_TOOLS, "Tools", "Outside programs."),
    (TAB_PROFILE, "Profile", "Switch, add, duplicate and back up profiles."),
    (TAB_FAQ, "FAQ", "Short answers."),
    (TAB_RESOURCES, "Resources", "Guides and tools."),
    (TAB_LOG, "Log", "What this page changed."),
];
/// The mod list's share of the page's width: the default and the limits of the splitter.
const MODS_SPLIT_DEFAULT: f32 = 0.55;
const MODS_SPLIT_MIN: f32 = 0.25;
const MODS_SPLIT_MAX: f32 = 0.8;
/// The Log tab shows at most this many of the newest lines.
const LOG_LINES: usize = 500;
/// The Overwrite tab lists at most this many files; the header counts them all.
const OVERWRITE_LINES: usize = 500;
/// What the mod list's filter shows, in `mod_filter`'s order.
const MOD_FILTERS: &[&str] = &["All", "On", "Off", "Conflicts", "Has plugin"];
/// The mod table's columns, in points. The name column takes the room that is left.
const MOD_COL_GRIP: f32 = 14.0;
const MOD_COL_BOX: f32 = 18.0;
const MOD_COL_TYPE: f32 = 96.0;
const MOD_COL_TAGS: f32 = 88.0;
const MOD_COL_CONFLICTS: f32 = 124.0;
const MOD_COL_PRIORITY: f32 = 48.0;
const MOD_COL_PLUGINS: f32 = 52.0;
const MOD_COL_GAP: f32 = 6.0;
/// A row's inner margin at its sides (`Frame::inner_margin`), which the header lines up with.
const MOD_COL_MARGIN: f32 = 6.0;

/// The side file of a profile's locked mods, beside its `modlist.txt` (MO2 has no lock mark).
const PROFILE_LOCKS: &str = "locks.txt";
/// Each mod's tags, in the launcher home: the same file for every profile.
const MOD_TAGS: &str = "mod-tags.txt";
/// The Tools tab's outside programs, in the launcher home.
const TOOLS: &str = "tools.txt";
/// The tools whose first Run was confirmed, in the launcher home (`tools::read_acks`).
const TOOL_ACKS: &str = "tools-ack.txt";
/// The Downloads tab's archives, in the launcher home: a copy of each installed archive.
const DOWNLOADS: &str = "downloads";
/// The side file of the home list's locked mods, beside `mod-order.txt`.
const HOME_LOCKS: &str = "mod-locks.txt";

/// What a right-click on a mod row asked for. Applied after the row is drawn.
enum ModAct {
    Open(usize),
    Top(usize),
    Bottom(usize),
    Overwrites,
    Copied(usize),
    Rename(usize),
    Recycle(usize),
    Lock(usize),
    Note(usize),
    /// Name a separator and put it above (true) or below this row.
    Separator(usize, bool),
    /// Rename the separator on this row.
    RenameSeparator(usize),
    /// Turn Overwrite's loose files into a mod under this row.
    MakeBelow(usize),
    /// Edit this mod's tags.
    Tags(usize),
    /// Fold or open the separator on this row.
    Fold(usize),
    /// Collapse (true) or expand (false) every separator in the list, hidden ones too.
    FoldAll(bool),
    /// Pick the colour of the separator on this row.
    Colour(usize),
    /// Put the mod list back to how it was before the last drag.
    Undo,
    /// Show only this mod's plugins on the Plugins tab, or every plugin again.
    FilterPlugins(usize),
    /// Enable or disable every mod in the multi-select.
    SetSelected(bool),
    /// A dated copy of the mod list and the load order. Not a copy of the mod files.
    Backup,
}

/// What the file dialog's or the path box's answer is for: the action a picked file runs on Windows.
enum PathFor {
    InstallMod,
    AddTool,
    /// A tool row's Locate…: its row and its stored path, so a row removed or edited while the
    /// box is open drops the answer instead of moving another tool (as `tool_ask` does).
    LocateTool(usize, String),
    /// The tool editor's Program box, for the tool whose editor opened it: an answer after the
    /// editor closed or moved to another tool is dropped.
    ToolEditPath(usize),
    /// The tool editor's Start in box, guarded as `ToolEditPath`.
    ToolEditWorkdir(usize),
    /// The NVForever.ini card's Game program box.
    IniExe,
    /// The Game page's game folder box.
    GameFolder,
    /// The Game page's Home folder row: the folder to move the home to (#6080).
    HomeFolder,
    /// The Game page's program row: written to `[Launcher] Exe` at once.
    LauncherExe,
}

/// What a click on the Home folder row asked for (#6080). Applied after the card is drawn.
enum HomeAct {
    Change,
    Reset,
    Move,
    Cancel,
}

/// What a click on a Tools tab row asked for. Applied after the rows are drawn.
enum ToolAct {
    Run(usize),
    Locate(usize),
    Edit(usize),
    Remove(usize),
}

/// What the tool editor window ended a frame with.
enum ToolEditAct {
    Save,
    Cancel,
}

/// An install held back until the player has seen which loose files would lose.
enum HeldInstall {
    Tree { name: String, from: PathBuf, temp: Option<PathBuf>, source: PathBuf },
    Plan { plan: crate::fomod::Plan, source: PathBuf },
}

struct RootAsk {
    name: String,
    roots: Vec<PathBuf>,
    temp: Option<PathBuf>,
    source: PathBuf,
}

/// Quick Install. Nothing is written until OK or Manual.
struct QuickAsk {
    source: PathBuf,
    name: String,
    suggestions: Vec<String>,
}

/// Manual install. `<data>` is the folder that becomes the mod.
struct ManualAsk {
    source: PathBuf,
    temp: Option<PathBuf>,
    top: PathBuf,
    data_rel: PathBuf,
    tree: crate::fomod::ManFile,
    name: String,
}

/// Where the game reads a plugin from on a start through the launcher: the plugin list's
/// Origin column, "Open Origin in Explorer", and the mod a picked plugin marks
/// (docs/spec-notes/mod-manager.md, "The plugin list's Origin column").
#[derive(Clone, Debug, PartialEq, Eq)]
enum Origin {
    /// The highest-priority mod folder that is on and has the plugin.
    Mod(String),
    /// Loose at the top of the mods folder, outside every mod folder.
    ModsFolder,
    /// The game's `Data` folder.
    Data,
    /// Only in mod folders that are off, so the game does not read it: the highest of them.
    Off(String),
}

impl Origin {
    /// The column's text.
    fn label(&self) -> String {
        match self {
            Origin::Mod(name) => name.clone(),
            Origin::ModsFolder => "mods folder".into(),
            Origin::Data => "Data".into(),
            Origin::Off(name) => format!("{name} (off)"),
        }
    }

    /// Whether the game reads the plugin from here.
    fn read(&self) -> bool {
        !matches!(self, Origin::Off(_))
    }
}

/// The Origin column's hover text. `None` is a plugin with no file anywhere the column looks.
fn origin_tip(origin: Option<&Origin>) -> String {
    match origin {
        Some(Origin::Mod(name)) => format!("The game reads this plugin from the mod {name}."),
        Some(Origin::ModsFolder) => "The game reads this plugin from the top of the mods folder, outside every mod folder.".into(),
        Some(Origin::Data) => "The game reads this plugin from the game's Data folder.".into(),
        Some(Origin::Off(name)) => format!("Only in {name}, which is off. The game does not read this copy."),
        None => "No file for this plugin: not in a mod folder, the mods folder, or Data.".into(),
    }
}

/// How the plugin list is shown. Only the view changes: the load order stays as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PluginSort {
    #[default]
    Load,
    /// By the Origin column, A to Z.
    OriginUp,
    /// By the Origin column, Z to A.
    OriginDown,
}

impl PluginSort {
    /// What a click on the column's heading turns it into.
    fn next(self) -> Self {
        match self {
            PluginSort::Load => PluginSort::OriginUp,
            PluginSort::OriginUp => PluginSort::OriginDown,
            PluginSort::OriginDown => PluginSort::Load,
        }
    }
}

/// Plugins left loose at the top of the mods folder, outside every mod folder, lower case: the
/// files `plugins::layered_plugin_files` takes from `mods_top`.
fn loose_plugins(mods: &Path) -> HashSet<String> {
    let Ok(rd) = std::fs::read_dir(mods) else { return HashSet::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).filter(|n| plugins::is_plugin(n)).map(str::to_ascii_lowercase))
        .collect()
}

/// Where each plugin under the mods folder is read from on a start through the launcher, from
/// the last folder scan: `row_plugins` holds each mod folder's plugins as
/// `plugins::plugins_in_tree` lists that folder, `loose` the plugins at its top
/// (`loose_plugins`). The game's lookup (`plugins::layered_plugin_files`) searches the same
/// folders, so the order alone decides: the highest folder that is on and has the plugin, then
/// the top of the mods folder. A plugin none of those has gets the highest folder that is off
/// and has it (`Origin::Off`). `Data` comes after the layers and before a folder that is off;
/// `origin_of` adds it. No file is read here, so a folder turned on or off, or moved, costs
/// nothing.
fn plugin_origins(rows: &[ModRow], row_plugins: &HashMap<String, Vec<String>>, loose: &HashSet<String>) -> HashMap<String, Origin> {
    let mut found: HashMap<String, Origin> = HashMap::new();
    let folders = |on: bool| rows.iter().rev().filter(move |r| r.on == on && !r.separator);
    for row in folders(true) {
        for key in row_plugins.get(&row.name).into_iter().flatten() {
            found.entry(key.clone()).or_insert_with(|| Origin::Mod(row.name.clone()));
        }
    }
    for key in loose {
        found.entry(key.clone()).or_insert(Origin::ModsFolder);
    }
    for row in folders(false) {
        for key in row_plugins.get(&row.name).into_iter().flatten() {
            found.entry(key.clone()).or_insert_with(|| Origin::Off(row.name.clone()));
        }
    }
    found
}

/// One plugin's origin from `found` (`plugin_origins`) and whether the game's `Data` has it
/// (`in_data`): a layer or the top of the mods folder, then `Data`, then a folder that is off.
fn origin_of(key: &str, found: &HashMap<String, Origin>, in_data: bool) -> Option<Origin> {
    match found.get(key) {
        Some(origin) if origin.read() => Some(origin.clone()),
        _ if in_data => Some(Origin::Data),
        off => off.cloned(),
    }
}

/// The order the plugin list draws its entries in (indexes into the load order). Sorted by
/// origin, two plugins with the same origin keep their load order, and a plugin with no
/// origin comes last.
fn plugin_view_order(origins: &[Option<Origin>], sort: PluginSort) -> Vec<usize> {
    let mut order: Vec<usize> = (0..origins.len()).collect();
    if sort == PluginSort::Load {
        return order;
    }
    let text: Vec<Option<String>> = origins.iter().map(|o| o.as_ref().map(|o| o.label().to_lowercase())).collect();
    order.sort_by(|&a, &b| match (&text[a], &text[b]) {
        (Some(x), Some(y)) if sort == PluginSort::OriginDown => y.cmp(x),
        (Some(x), Some(y)) => x.cmp(y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    order
}

/// The plugins only mod folders that are off have, so the game opens none of them on a start
/// through the launcher (`plugins::layered_plugin_files`, then Data): `home` (the page's
/// `plugin_home`) names a folder in `off`, no folder that is on has one (`on_folders`, the
/// page's `plugin_folders`), and `elsewhere` (loose at the top of the mods folder, or in Data)
/// is false. `plugin_home` names one folder a plugin, the highest; a lower folder that is on, or
/// a loose copy, still serves it.
fn only_in_off_folders(home: &HashMap<String, String>, off: &HashSet<String>, on_folders: &HashMap<String, Vec<String>>, elsewhere: impl Fn(&str) -> bool) -> HashSet<String> {
    home.iter()
        .filter(|(plugin, folder)| off.contains(*folder) && !on_folders.contains_key(*plugin) && !elsewhere(plugin))
        .map(|(plugin, _)| plugin.clone())
        .collect()
}

/// What a right-click on a plugin row asked for.
enum PluginAct {
    /// Open the folder the Origin column names, and mark its mod in the mod list.
    Show(usize),
    Copy(String),
    /// Enable or disable the plugins in the multi-select. FalloutNV.esm stays.
    Selected(bool),
    /// Enable or disable every plugin except FalloutNV.esm.
    All(bool),
}

/// What a right-click on a profile asked for.
enum ProfileAct {
    Open,
    Duplicate,
    Rename,
    DeleteAsk,
}

pub(crate) struct Clash {
    pub(crate) other: String,
    pub(crate) files: Vec<String>,
    pub(crate) wins: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::fonts::install(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx);
        // Test aid: NVF_LAUNCHER_ZOOM=0.6 draws everything smaller (a whole page in one shot).
        if let Some(z) = std::env::var("NVF_LAUNCHER_ZOOM").ok().and_then(|z| z.parse::<f32>().ok()).filter(|z| (0.3..=3.0).contains(z)) {
            cc.egui_ctx.set_zoom_factor(z);
        }
        let home = EngineHome::user();
        let menu = Catalog::load(home.as_ref().map(EngineHome::config_file).as_deref());
        let backup_max = read_backup_max(home.as_ref());
        let mut app = App {
            page: Page::Home,
            inbox: None,
            code_mods: crate::codemods::view::Browser::default(),
            home,
            ini_text: String::new(),
            message: None,
            tabs: menu.tab_names(),
            tab_labels: menu.tabs.iter().map(|(_, l)| l.clone()).collect(),
            rows: menu.rows,
            tab: 0,
            ini: IniForm::default(),
            scanlines: theme::Scanlines::Strong,
            theme_applied: u64::MAX,
            themes: themes::Themes::default(),
            pictures: pictures::Pictures::default(),
            words: catalog::step_words(),
            lists: catalog::list_choices(),
            stored: BTreeMap::new(),
            edits: BTreeMap::new(),
            game_edit: String::new(),
            home_pending: None,
            home_job: None,
            start_custom: None,
            mods: None,
            mods_dirty: false,
            mods_drag: None,
            backup_max,
            backup_cut: None,
            backup_pick: None,
            mod_rows: Vec::new(),
            mod_drag: None,
            mods_present: HashSet::new(),
            mod_missing: HashSet::new(),
            kept_plugins: HashSet::new(),
            was_focused: true,
            auto_wanted: false,
            auto_scan: None,
            auto_gen: 0,
            was_mods: false,
            auto_retries: 0,
            auto_retry_at: None,
            scan_print: 0,
            plugin_folders: HashMap::new(),
            plugin_masters: HashMap::new(),
            plugin_files: HashSet::new(),
            master_checks: HashMap::new(),
            master_key: None,
            master_files_key: None,
            data_plugins: HashMap::new(),
            master_cache: HashMap::new(),
            notes_gen: 0,
            master_ask: None,
            masters_waved: false,
            plugin_home: HashMap::new(),
            origins: HashMap::new(),
            row_plugins: HashMap::new(),
            loose_plugins: HashSet::new(),
            plugin_sort: PluginSort::Load,
            folder_counts: HashMap::new(),
            folder_files: HashMap::new(),
            folder_types: HashMap::new(),
            mod_notes: HashMap::new(),
            mod_sources: HashMap::new(),
            not_mods_logged: HashSet::new(),
            mod_col_priority: false,
            mod_col_plugins: false,
            clashes: HashMap::new(),
            plugin_find: String::new(),
            mod_find: String::new(),
            picked_plugin: None,
            mod_jump: false,
            conflicts_selected_only: false,
            mods_split: MODS_SPLIT_DEFAULT,
            warning: Default::default(),
            find_focus: false,
            mod_log: None,
            overwrite_list: None,
            tools: Vec::new(),
            tool_name: String::new(),
            tool_edit: None,
            tool_edit_name: String::new(),
            tool_edit_path: String::new(),
            tool_edit_args: String::new(),
            tool_edit_work: String::new(),
            tool_edit_close: false,
            tool_edit_error: None,
            tool_acks: Default::default(),
            tool_ask: None,
            path_box: None,
            path_dialog: None,
            downloads_list: None,
            library_remove: None,
            keep_jobs: Vec::new(),
            keep_quit_ask: false,
            keep_quit_ok: false,
            own_close: None,
            keep_note: None,
            install_job: None,
            install_quitting: None,
            apply_ask: false,
            profile_name: String::new(),
            profile_choices: Vec::new(),
            profile_pick: None,
            profile_delete_ask: false,
            mod_rename: None,
            mod_rename_text: String::new(),
            mod_recycle: None,
            plugin_only_folder: None,
            profile_note: String::new(),
            profile_archives: Vec::new(),
            saved_lists: String::new(),
            plugin_ticks: HashMap::new(),
            drag_undo: None,
            mod_selected: crate::mod_select::ModSelection::default(),
            plugin_selected: HashSet::new(),
            mod_filter: 0,
            play_dirty_ask: false,
            profile_replace: None,
            separator_at: None,
            separator_above: false,
            separator_edit: None,
            separator_name: String::new(),
            mod_tags: HashMap::new(),
            tags_for: None,
            tags_edit: String::new(),
            tags_suggested: Vec::new(),
            sep_colour_for: None,
            sep_colour_edit: [0; 3],
            separator_focus: false,
            install_warn: Vec::new(),
            install_ready: None,
            mod_note_for: None,
            mod_note: String::new(),
            held: None,
            root_ask: None,
            install_source: None,
            profile_restored: false,
            right_tab: 0,
            install_name: String::new(),
            quick: None,
            manual: None,
            profile_rect: egui::Rect::NOTHING,
            wizard: None,
            bar_h: 56.0,
            monitors: crate::display::monitors(),
            gpus: crate::gpu::adapters(),
            under_wine: crate::wine::under_wine(),
            languages: crate::display::language_choices(&fnv_util::words::dirs(
                std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())).as_deref(),
                EngineHome::user().map(|h| h.root).as_deref(),
            )),
            reports_confirm: false,
            dlss: crate::dlss::Status::read(None),
            dlss_licence: false,
            default_network: !std::env::args_os().any(|arg| arg == "--no-default-network"),
            #[cfg(windows)]
            ffx_licence: false,
            #[cfg(windows)]
            ffx_rx: None,
            reports_rx: None,
            news: Vec::new(),
            news_state: NewsState::Off,
            news_rx: None,
            next_rx: None,
            next: None,
            latest_rx: None,
            latest: None,
            expanded: HashSet::new(),
            md: CommonMarkCache::default(),
            upd: Upd::Idle,
            upd_rx: None,
            upd_cancel: Arc::new(AtomicBool::new(false)),
            upd_open: false,
            upd_auto: auto_update(std::env::var("NVF_LAUNCHER_UPDATE").ok().as_deref(), update::test_aids(), std::env::args().skip(1)),
            nightly_rx: None,
            nightly_latest: None,
            nightly_error: None,
            switch_open: false,
            switch_copy_saves: true,
            upd_new_nightly: false,
            remove_nightly_ask: false,
            pick_open: false,
            pick_rx: None,
            pick_list: None,
            upd_pick: None,
            newest: None,
            saves: Vec::new(),
            exe: None,
            exe_in_game_folder: false,
            child: None,
            bench: None,
            bench_mine: false,
            bench_preset: crate::bench::Preset::Vanilla,
            bench_quality: None,
            bench_tiers: None,
            bench_results: None,
            bench_said: None,
            bench_upload: false,
            bench_uploads: HashMap::new(),
            shot: std::env::var_os("NVF_LAUNCHER_SHOT").map(|p| (PathBuf::from(p), 0)),
            shot_wait: 0,
            intro: None,
        };
        app.page = match std::env::var("NVF_LAUNCHER_PAGE").as_deref() {
            Ok("settings") => Page::Settings,
            Ok("mods") => Page::Mods,
            // `codemods:installed` and `codemods:details:<id>`: that tab, or that mod.
            Ok(p) if p == "codemods" || p.starts_with("codemods:") => {
                app.code_mods.aid(p.strip_prefix("codemods:").unwrap_or_default());
                Page::CodeMods
            }
            Ok("game") => Page::Game,
            Ok("coop") => Page::Coop,
            Ok("benchmark") => Page::Benchmark,
            Ok("update") => {
                app.upd_open = true;
                Page::Home
            }
            // The nightly picker, open (#8081; it fetches the list, installs nothing unasked).
            Ok("nightly-pick") => {
                app.open_pick();
                Page::Game
            }
            // The "Delete them now" question, open (nothing is sent without its button).
            Ok("delete-reports") => {
                app.reports_confirm = true;
                Page::Settings
            }
            // NVIDIA's licence before Download DLSS, open (nothing is fetched without I accept).
            Ok("dlss-licence") => {
                app.dlss_licence = true;
                app.tab = app.tabs.iter().position(|t| t == "Graphics").unwrap_or(0);
                Page::Settings
            }
            // `settings:<tab>`: that tab of the Settings page.
            Ok(p) if p.starts_with("settings:") => {
                let tab = &p["settings:".len()..];
                app.tab = app.tabs.iter().position(|t| t.eq_ignore_ascii_case(tab)).unwrap_or(0);
                Page::Settings
            }
            _ => Page::Home,
        };
        // The INI first: the mod list's sync needs its game folder.
        app.reload_ini();
        let mo2 = mods_warning::mo2_start(fnv_install::mo2::usvfs_loaded(), std::env::args_os().skip(1));
        app.warning = mods_warning::Warning::new(&app.ini_text, Channel::this(), version(), mo2, app.shot.is_some());
        app.theme_test_open();
        // Before anything reads the mods folder: finish what an install cut off by a crash left.
        app.recover_installs();
        app.mods_split = split_from_ini(ini_get(&app.ini_text, LAUNCHER, "ModsSplit").as_deref());
        app.bar_h = ini_get(&app.ini_text, LAUNCHER, "BottomBar").and_then(|s| s.parse::<f32>().ok()).filter(|h| h.is_finite()).unwrap_or(56.0).clamp(48.0, 160.0);
        if app.page == Page::Mods {
            app.enter_mods();
        }
        // No game folder yet (a first start): open on its page (#2938), unless a test aid
        // chose the page.
        if !app.folder_known() && std::env::var_os("NVF_LAUNCHER_PAGE").is_none() {
            app.page = Page::Game;
            app.message = Some((NEEDS_FOLDER.into(), false));
        }
        app.find_newest_save();
        // The introduction over the first window of a home that has not closed it yet; a test
        // aid that chose a page or a screenshot sees it only when it asks (`NVF_LAUNCHER_PAGE=intro`).
        let page_aid = std::env::var("NVF_LAUNCHER_PAGE").ok();
        let asked = page_aid.as_deref() == Some("intro");
        if asked || (page_aid.is_none() && app.shot.is_none() && intro::show_at_start(&app.ini_text)) {
            app.open_intro();
        }
        if let Some(h) = &app.home {
            app.news = news::load_cache(&h.cache()).into_iter().map(|p| (p, None)).collect();
            if !app.news.is_empty() {
                app.news_state = NewsState::Shown(Source::Cache);
            }
        }
        if app.default_network && app.launcher_flag("News", true) {
            app.fetch_news(&cc.egui_ctx);
        }
        // Every write of the launcher's (the INI, the updater's swap) is refused inside the game
        // folder the INI names (fnv_install::guard_write), even where no GameInstall is passed.
        if let Some(g) = app.game() {
            fnv_install::remember_game(&g);
        }
        // A swap cut short in its renames (the window closed, the power lost) is finished
        // first; a swap cut short before them leaves only files to tidy away.
        // The folder the launcher runs from, whether or not nvforever is still beside it.
        if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) {
            match update::resume_interrupted(&dir, app.game().as_ref()) {
                Some(Ok(v)) => app.message = Some((format!("An update to {} was interrupted; it has been finished.", shown_version(&v)), false)),
                Some(Err(e)) => app.message = Some((format!("An interrupted update could not be finished: {e}. Download the release from its page."), true)),
                None => {}
            }
        }
        // Started by the updater (update::restart): say what changed.
        for a in std::env::args_os().skip(1) {
            match a.to_str().unwrap_or_default() {
                home_folder::MOVED_ARG => {
                    if let Some(h) = &app.home {
                        app.message = Some((format!("NVForever's home folder is now {}.", h.root.display()), false));
                    }
                }
                "--updated" | "--rolled-back" => {
                    // The version the swap wrote (an archive without a launcher leaves this one).
                    let installed = install_dir(app.game().as_ref()).ok().and_then(|d| update::read_manifest(&d)).map_or_else(|| version().to_string(), |m| m.version);
                    app.message = Some(if a == "--updated" {
                        (format!("Updated to {}. Your saves, settings and mods are as they were.", shown_version(&installed)), false)
                    } else {
                        (format!("Rolled back to {}.", shown_version(&installed)), false)
                    });
                }
                chan::HANDOFF_ARG => {
                    app.message = Some((
                        match Channel::this() {
                            Channel::Nightly => format!("This is {}, the experimental build. Its saves are kept apart from Stable's; the Game folder page switches back.", shown_version(version())),
                            Channel::Stable => format!("This is NVForever {} (Stable).", shown_version(version())),
                        },
                        false,
                    ));
                }
                _ => {}
            }
        }
        // Downloads of releases no newer than this one are done with.
        if let Some(h) = &app.home {
            let cache = h.cache();
            std::thread::spawn(move || {
                for d in update::stale_staging(&cache, version()) {
                    let _ = std::fs::remove_dir_all(d);
                }
            });
        }
        // The temporary folders of installs a launcher stopped before they ended, and the
        // `.part` files of Downloads copies cut short (#5395).
        std::thread::spawn(|| crate::fomod::sweep_stale_temps(&std::env::temp_dir(), crate::fomod::process_alive));
        if let Some(h) = &app.home {
            let downloads = h.root.join(DOWNLOADS);
            std::thread::spawn(move || sweep_parts(&downloads, crate::fomod::process_alive));
        }
        // Test aid: NVF_LAUNCHER_PAGE=mods opens the mod page for a layout shot.
        if std::env::var("NVF_LAUNCHER_PAGE").ok().as_deref() == Some("mods") {
            app.page = Page::Mods;
            app.enter_mods();
        }
        if let Some(source) = crate::codemods::cli_source(std::env::args_os().skip(1)) {
            app.code_mods = crate::codemods::view::Browser::from_cli(source);
            app.page = Page::CodeMods;
        }
        app
    }

    fn restart_launcher(&mut self, dir: &Path, reason: &str) -> std::io::Result<()> {
        self.inbox = None;
        let result = update::restart(dir, reason);
        if result.is_err() {
            self.inbox = self.home.as_ref().and_then(crate::protocol::reacquire);
        }
        result
    }

    pub fn with_inbox(mut self, inbox: Option<crate::protocol::Inbox>) -> Self {
        self.inbox = inbox;
        self
    }

    // ---- The INI ----

    fn ini_path(&self) -> Option<PathBuf> {
        self.home.as_ref().map(EngineHome::config_file)
    }

    fn reload_ini(&mut self) {
        self.ini_text = self.ini_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        // As the game reads them: an older pair as the row that took it over (catalog::stored_rows).
        self.stored = catalog::stored_rows(&self.ini_text);
        self.edits.clear();
        self.reload_settings_menu();
        self.game_edit = Config::from_ini(&self.ini_text).game_dir.map(|p| p.display().to_string()).unwrap_or_default();
        self.ini = IniForm::read(&self.ini_text);
        self.resolve_theme();
        self.scanlines = theme::Scanlines::from_ini(ini_get(&self.ini_text, LAUNCHER, "Scanlines").as_deref());
        // None set: the box starts on Steam's usual folder when the game is there; it is
        // stored only by Save (#2938).
        if self.game_edit.is_empty() {
            let usual = launch::usual_game_folders(launch::user_home().as_deref(), cfg!(windows));
            if let Some(f) = launch::first_usable(&usual, |p| GameInstall::open(p).is_ok()) {
                self.game_edit = f.display().to_string();
            }
        }
        // The nightly always starts its own game: the shared INI's Exe is the stable one's.
        let configured = ini_get(&self.ini_text, LAUNCHER, "Exe").filter(|s| !s.is_empty() && Channel::this() == Channel::Stable).map(PathBuf::from);
        let game = self.game();
        self.exe_in_game_folder = configured.as_deref().is_some_and(|p| launch::in_game_folder(p, game.as_ref()));
        self.exe = launch::find_game(configured.as_deref(), game.as_ref());
        // The game folder may have changed: the Benchmark page looks for its quality presets again.
        self.bench_tiers = None;
        // The DLSS folder is beside the game this INI starts (crate::dlss::folder_for).
        self.dlss = crate::dlss::Status::read(self.exe.as_deref());
    }

    fn reload_settings_menu(&mut self) {
        let installed = crate::codemods::has_package_manifests(self.home.as_ref(), &self.ini_text);
        let menu = Catalog::load(self.ini_path().as_deref()).with_code_mods(installed);
        let on = self.tabs.get(self.tab).cloned();
        self.tabs = menu.tab_names();
        self.tab_labels = menu.tabs.iter().map(|(_, l)| l.clone()).collect();
        self.rows = menu.rows;
        self.tab = on.and_then(|on| self.tabs.iter().position(|t| *t == on)).unwrap_or(0);
    }

    fn launcher_flag(&self, key: &str, default: bool) -> bool {
        ini_get(&self.ini_text, LAUNCHER, key).map_or(default, |v| v != "0")
    }

    fn game(&self) -> Option<GameInstall> {
        launch::game_from_ini(&self.ini_text)
    }

    /// Whether the game would find its folder when started now ([`launch::folder_known`]).
    fn folder_known(&self) -> bool {
        launch::folder_known(self.game().is_some(), fnv_install::mo2::usvfs_loaded(), std::env::var_os("NVFOREVER_DATA").as_deref())
    }

    fn write_ini(&self, edit: impl FnOnce(String) -> String) -> Result<(), String> {
        let home = self.home.as_ref().ok_or("no home folder (Documents) found")?;
        launch::write_ini(home, true, edit)
    }

    fn set_launcher_key(&mut self, key: &str, value: &str) {
        let _ = self.try_set_launcher_key(key, value);
    }

    fn try_set_launcher_key(&mut self, key: &str, value: &str) -> Result<(), String> {
        let r = self.write_ini(|t| ini_set(&t, LAUNCHER, key, value));
        self.after_write(r.clone(), None);
        r
    }

    fn after_write(&mut self, r: Result<(), String>, done: Option<&str>) {
        let edits = std::mem::take(&mut self.edits);
        match r {
            Ok(()) => {
                self.reload_ini();
                if let Some(d) = done {
                    self.message = Some((d.to_string(), false));
                }
            }
            Err(e) => {
                self.edits = edits;
                self.message = Some((e, true));
            }
        }
    }

    // ---- Saves and news ----

    fn find_newest_save(&mut self) {
        let Some(h) = &self.home else { return };
        let keep = self.newest.as_ref().map(|s| s.path.clone());
        self.saves = fnv_save::list(&h.saves()).into_iter().map(|(path, hd)| {
            let shot = fnv_save::read_header(&path).ok().map(|s| s.shot).filter(|s| !s.is_empty()).map(Arc::from);
            let name = if hd.player_name.is_empty() { path.file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { hd.player_name.clone() };
            let hours = hd.play_seconds / 3600.0;
            let mut parts = vec![format!("Level {}", hd.level)];
            parts.extend(shown_place(&hd.location).map(str::to_string));
            parts.push(format!("{hours:.0} h played"));
            let detail = parts.join(" · ");
            NewestSave { path, name, detail, shot }
        }).collect();
        self.newest = keep.and_then(|p| self.saves.iter().find(|s| s.path == p).cloned()).or_else(|| self.saves.first().cloned());
    }

    fn fetch_news(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(news::fetch());
            c.request_repaint();
        });
        self.news_rx = Some(rx);
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(news::fetch_next_release());
            c.request_repaint();
        });
        self.next_rx = Some(rx);
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            // A nightly is offered the newest nightly; a stable launcher the newest release.
            let latest = match Channel::this() {
                Channel::Nightly => news::fetch_nightly_latest(),
                Channel::Stable => news::fetch_latest(),
            };
            let _ = tx.send(latest);
            c.request_repaint();
        });
        self.latest_rx = Some(rx);
        self.news_state = NewsState::Loading;
    }

    fn poll_news(&mut self) {
        if let Some(r) = self.next_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.next_rx = None;
            match r {
                Ok(n) => self.next = n,
                Err(e) => eprintln!("launcher: next release: {e}"),
            }
        }
        if let Some(r) = self.latest_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.latest_rx = None;
            match r {
                Ok(l) => self.latest = l.filter(|l| news::is_newer(&l.version, version())),
                Err(e) => eprintln!("launcher: latest release: {e}"),
            }
        }
        if let Some(r) = self.nightly_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.nightly_rx = None;
            match r {
                Ok(Some(l)) => self.nightly_latest = Some(l),
                Ok(None) => self.nightly_error = Some("No nightly has been published yet.".into()),
                Err(e) => self.nightly_error = Some(format!("The nightly could not be found: {e}")),
            }
        }
        let Some(rx) = &self.news_rx else { return };
        let Ok(r) = rx.try_recv() else { return };
        self.news_rx = None;
        match r {
            Ok((posts, source)) => {
                if let Some(h) = &self.home {
                    news::save_cache(&h.cache(), &posts);
                }
                self.news = posts
                    .into_iter()
                    .map(|mut p| {
                        let img = p.image_bytes.take().map(Arc::from);
                        (p, img)
                    })
                    .collect();
                self.expanded.clear();
                self.news_state = NewsState::Shown(source);
            }
            Err(e) => self.news_state = NewsState::Failed(e),
        }
    }

    // ---- Starting ----

    /// Whether the game or a benchmark runs: the starts, Apply, the updater and the reports'
    /// deletion wait for either.
    fn running(&mut self) -> bool {
        let game = self.game_running();
        let bench = self.poll_benchmark();
        self.code_mods.set_running(game || bench);
        game || bench
    }

    fn game_running(&mut self) -> bool {
        match &self.child {
            // Never waits: the watch's own threads wait for the game and read its output
            // (#6520: the window answered no more after the game ended for a lost device).
            Some(w) => match w.poll() {
                crate::watch::Poll::Running => true,
                crate::watch::Poll::Ended(ended) => {
                    self.child = None;
                    self.reload_ini();
                    self.find_newest_save();
                    // An error is said, with where the logs are (a lost graphics device in
                    // its own words); a clean exit only clears "The game is starting…" (#2938).
                    let said = ended.message(self.home.as_ref().map(EngineHome::logs).as_deref());
                    match said {
                        Some(m) => self.message = Some((m, true)),
                        None if self.message.as_ref().is_some_and(|(m, _)| m == STARTING) => self.message = None,
                        None => {}
                    }
                    false
                }
            },
            None => false,
        }
    }

    /// The checks before the game or a benchmark starts, shared by Play and the Benchmark
    /// page's Run: no update being installed, the Mods page's lists stored, the Settings page's
    /// edits saved (a "My settings" benchmark reads them), a game folder known (else its page
    /// asks), the program found. The program, when the start may go ahead.
    fn ready_to_start(&mut self, bench: bool) -> Option<PathBuf> {
        if matches!(self.upd, Upd::Installing | Upd::Closing) {
            let then = if bench { "run the benchmark" } else { "play" };
            self.message = Some((format!("The update is being installed: {then} once it is done."), true));
            return None;
        }
        if self.play_dirty_ask {
            self.play_dirty_ask = false;
        } else if self.page_unsaved() {
            self.remember_lists();
            if self.page_unsaved() {
                let what = if bench { "the benchmark" } else { "the game" };
                self.message = Some((format!("The mod list could not be stored, so {what} was not started."), true));
                return None;
            }
        }
        if !self.edits.is_empty() {
            let r = self.save_settings();
            if r.is_err() {
                self.after_write(r, None);
                return None;
            }
            self.after_write(r, None);
        }
        // No game folder: the game would only ask for one (Windows) or quit (elsewhere);
        // the launcher's own page asks instead (#2938).
        if !self.folder_known() {
            self.page = Page::Game;
            self.message = Some((NEEDS_FOLDER_FIRST.into(), true));
            return None;
        }
        let exe = self.exe.clone();
        if exe.is_none() {
            self.message = Some((format!("{} was not found beside the launcher: pick it on the Game folder page.", launch::GAME_EXE), true));
        }
        exe
    }

    /// The game loads a mod folder the list does not name. Lists such folders, off, before a
    /// start, so that what the page shows is what loads, and says so on the message line (the
    /// caller keeps that message over its starting one). Whether the message line was set.
    fn list_new_folders(&mut self) -> bool {
        let Some(home) = self.home.clone() else { return false };
        let Some((_, added)) = crate::modlist::list_with_new_folders(&home.root, &home.mods()) else { return false };
        // Read as the page reads it, so an older list's locks and the side file both carry over.
        let rows = load_mod_rows(&home);
        let mut said = false;
        for (file, body) in [("mod-order.txt", Self::modlist_text(&rows)), (HOME_LOCKS, Self::locks_text(&rows))] {
            let path = home.root.join(file);
            if let Err(e) = guard_write(&path, self.game().as_ref()).and_then(|()| write_whole(&path, body.as_bytes())) {
                self.message = Some((e.to_string(), true));
                said = true;
            }
        }
        if !said {
            if let Some(message) = new_folders_listed_message(added.len()) {
                self.message = Some((message, false));
                said = true;
            }
        }
        // The page's own rows are saved over the file, so they learn of the folders too.
        if !self.mod_rows.is_empty() {
            self.merge_found_mods(&home);
        }
        said
    }

    fn start(&mut self, ctx: &egui::Context, start: Start) {
        if self.bench.is_some() {
            return;
        }
        // Finishing an install writes the lists and plugins.txt: the game does not start between.
        if self.install_running() {
            self.message = Some(("An install is running. Play when it ends.".into(), true));
            return;
        }
        let listed_message = self.list_new_folders();
        let Some(exe) = self.ready_to_start(false) else { return };
        // Last, once the game folder and program are known and the lists are stored: ask
        // before a start the game would make without some plugins (their masters).
        if !std::mem::take(&mut self.masters_waved) {
            if self.mod_rows.is_empty() && self.data_plugins.is_empty() {
                self.master_checks_from_disk();
            } else {
                self.ensure_master_checks();
            }
            if crate::modlist::plugins_left_out(&self.master_checks) > 0 {
                self.master_ask = Some(start);
                return;
            }
        }
        let layers = self.home.as_ref().map(|h| plugins::mod_content_layers(&h.mods())).unwrap_or_default();
        let logs = self.home.as_ref().map(EngineHome::logs);
        let repaint = ctx.clone();
        let extra = self.home.as_ref().map(crate::codemods::launch_args).unwrap_or_default();
        let started = launch::spawn(&exe, &start, &extra, &layers).and_then(|c| crate::watch::Watch::start(c, logs, crate::watch::DRAIN_GRACE, move || repaint.request_repaint()));
        match started {
            Ok(w) => {
                self.child = Some(w);
                self.code_mods.set_running(true);
                self.code_mods.set_started_developer(extra.iter().any(|a| a == "--codemod-dev"));
                // The game started: a picture decode cut short from here on is not the picture's
                // fault (docs/design/install-layout.md, picture-loading).
                if let Some(h) = &self.home {
                    crate::picture_loader::clear_marker(&h.root);
                }
                if !listed_message {
                    self.message = Some((STARTING.into(), false));
                }
                if self.launcher_flag("CloseOnPlay", false) {
                    self.close_self(ctx, "The game started, and \"Close the launcher when the game starts\" is on.", false);
                }
            }
            Err(e) => self.message = Some((format!("{}: {e}", exe.display()), true)),
        }
    }

    /// Play Co-Op: the plain game at its main menu, as Play's main menu start. Co-op is part
    /// of the game itself (no separate co-op program), run in the game's own home with its
    /// saves, settings and mods; the game's Co-op switch (off by default) turns it on.
    fn start_coop(&mut self, ctx: &egui::Context) {
        self.start(ctx, COOP_START);
    }

    /// The Co-op page: what co-op is, how it is turned on, and Play Co-Op.
    fn coop_page(&mut self, ui: &mut egui::Ui) {
        ui.heading(theme::heading_text("Co-op"));
        ui.label(RichText::new(COOP_ABOUT).color(theme::p().weak));
        ui.add_space(8.0);
        let running = self.child.is_some() || self.bench.is_some();
        ui.add_enabled_ui(self.exe.is_some() && !running, |ui| {
            if big_button(ui, "Play Co-Op", "the main menu: then host or join", true, 58.0).clicked() {
                self.start_coop(ui.ctx());
            }
        });
        if self.exe.is_none() {
            ui.label(RichText::new(format!("{} was not found beside the launcher: pick it on the Game folder page.", launch::GAME_EXE)).color(theme::p().bad));
        }
        if let Some(home) = self.home.as_ref() {
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Co-op uses the game's own saves, settings, mods and logs, in {}", home.root.display())).small().color(theme::p().weak));
        }
    }

    // ---- The Benchmark page (#5085, src/bench.rs) ----

    fn bench_look(&mut self) -> crate::bench::Look {
        if self.bench_mine {
            crate::bench::Look::Mine
        } else {
            crate::bench::Look::Fixed(self.bench_preset, self.bench_tier())
        }
    }

    /// The preset files' tiers, read again when the list was cleared (`reload_ini`, which a
    /// save of the Settings page's edits just before a run also calls).
    fn bench_tiers(&mut self) -> Vec<crate::bench::Tier> {
        if self.bench_tiers.is_none() {
            self.bench_tiers = Some(self.game().map(|g| crate::bench::tiers_in(&crate::bench::quality_folder(&g.root))).unwrap_or_default());
        }
        self.bench_tiers.clone().unwrap_or_default()
    }

    /// The fixed look's quality preset: the one picked, else the page's default; none when the
    /// game folder has no preset file.
    fn bench_tier(&mut self) -> Option<crate::bench::Tier> {
        let found = self.bench_tiers();
        crate::bench::chosen_tier(self.bench_quality, &found)
    }

    /// Run: the New Vegas scenes, then the TTW scenes when TTW is on in the load order, with
    /// the page's look for both. The launcher stays open (CloseOnPlay is the game's) to show
    /// the result. There is no Stop: closing the benchmark's window stops it, as stopping the
    /// driver would leave its scene process running.
    fn start_benchmark(&mut self) {
        if self.bench.is_some() || self.child.is_some() {
            return;
        }
        if self.install_running() {
            self.message = Some(("An install is running. Start the benchmark when it ends.".into(), true));
            return;
        }
        let Some(exe) = self.ready_to_start(true) else { return };
        let Some(home) = self.home.clone() else {
            self.message = Some(("No home folder (Documents) was found, so the benchmark has nowhere to put its result.".into(), true));
            return;
        };
        let look = self.bench_look();
        // The INI as it is now: the Settings page's edits were saved just before.
        let ini = std::fs::read_to_string(home.config_file()).unwrap_or_else(|_| self.ini_text.clone());
        let window = if look == crate::bench::Look::Mine { crate::bench::window_args(&ini) } else { Vec::new() };
        // Only when ticked, and the box is shown only with reports on: the INI as it is now
        // still has them on. The engine decides the rest and says so.
        let upload = self.bench_upload && reports_on(&ini);
        let listed_message = self.list_new_folders();
        let setup = BenchSetup {
            exe,
            layers: plugins::mod_content_layers(&home.mods()),
            look,
            window,
            upload,
            benchmarks: home.root.join(crate::bench::RESULTS_DIR),
            id: uuid::Uuid::new_v4().to_string(),
        };
        let chain = crate::bench::Chain::new(self.ttw_benchmark());
        match setup.start(chain.suite()) {
            Ok(run) => {
                self.bench = Some(BenchPress { setup, chain, run, skips: Vec::new() });
                self.bench_said = None;
                if !listed_message {
                    self.message = Some((BENCH_STARTED.into(), false));
                }
            }
            Err(e) => self.message = Some((format!("{}: {e}", setup.exe.display()), true)),
        }
    }

    /// Follow the press: the driver's lines, and when a run ends, the next run or the press's
    /// end. Whether a benchmark still runs. Never waits: a run that ended reads the rest of
    /// its lines over the next frames.
    fn poll_benchmark(&mut self) -> bool {
        let Some(press) = &mut self.bench else { return false };
        let mut disconnected = false;
        loop {
            match press.run.rx.try_recv() {
                Ok(line) => push_bench_line(&mut press.run.lines, line),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        match &press.run.ended {
            None => {
                match press.run.child.try_wait() {
                    Ok(None) => return true,
                    Ok(Some(status)) => press.run.ended = Some((Ok(status), std::time::Instant::now())),
                    Err(e) => press.run.ended = Some((Err(e.to_string()), std::time::Instant::now())),
                }
                // The driver has ended, after its scene processes: the rest of its lines are in
                // the pipe or on their way, and the reader stops at the pipe's end.
                if !disconnected {
                    return true;
                }
            }
            Some((_, at)) if !crate::bench::drained(disconnected, at.elapsed()) => return true,
            Some(_) => {}
        }
        let Some(mut press) = self.bench.take() else { return false };
        let Some((ended, _)) = press.run.ended.take() else { return false };
        if let Some(line) = crate::bench::upload_line(&press.run.lines) {
            self.bench_uploads.insert(press.run.out.clone(), line.to_string());
        }
        let wrote = matches!(&ended, Ok(s) if s.success()) && press.run.out.join(crate::bench::RESULT_FILE).is_file();
        let total = press.chain.total();
        if wrote {
            press.skips.extend(crate::bench::skipped(&press.run.lines).into_iter().map(|(id, why)| (id.to_string(), why.to_string())));
        }
        let end = match press.chain.ended(wrote) {
            crate::bench::Next::Run(next) => match press.setup.start(next) {
                Ok(run) => {
                    press.run = run;
                    self.bench = Some(press);
                    return true;
                }
                Err(e) => (crate::bench::stopped_message(next, total, &format!("{} could not be started: {e}", press.setup.exe.display()), None), true),
            },
            crate::bench::Next::Finished => (crate::bench::finished_message(&press.skips), !press.skips.is_empty()),
            crate::bench::Next::Stopped(suite) => {
                let reason = match crate::bench::failure(&press.run.lines) {
                    Some(r) => crate::bench::stop_reason(r, &press.run.out),
                    None => match &ended {
                        Ok(s) => crate::bench::exit_reason(s.code(), s.success()),
                        Err(e) => e.clone(),
                    },
                };
                let kept = press.run.out.is_dir().then_some(press.run.out.as_path());
                (crate::bench::stopped_message(suite, total, &reason, kept), true)
            }
        };
        self.bench_said = Some(end.clone());
        self.message = Some(end);
        // Read the newest results again (this press's, when it wrote any).
        self.bench_results = None;
        false
    }

    /// The Benchmark page: what the benchmark does, Run with its look, and the newest result.
    fn benchmark_page(&mut self, ui: &mut egui::Ui) {
        if self.bench_results.is_none() {
            let found = self.home.as_ref().map(|h| crate::bench::last_press(&h.root.join(crate::bench::RESULTS_DIR))).unwrap_or_default();
            self.bench_results = Some(found.into_iter().filter_map(|f| crate::bench::read_result(&f.dir).map(|text| (f, text))).collect());
        }
        let ttw = self.ttw_benchmark();
        let suites = crate::bench::suites(ttw);
        let busy = self.child.is_some() || self.bench.is_some();
        ui.heading(theme::heading_text("Benchmark"));
        ui.label(RichText::new(BENCH_ABOUT).color(theme::p().weak));
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Run").strong());
            ui.label(bench_scenes_line(ttw));
            ui.add_space(6.0);
            ui.label(RichText::new("Settings").strong());
            ui.add_enabled_ui(self.bench.is_none(), |ui| {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.bench_mine, false, "Fixed look");
                    ui.add_enabled_ui(!self.bench_mine, |ui| {
                        for p in [crate::bench::Preset::Vanilla, crate::bench::Preset::Enhanced] {
                            ui.selectable_value(&mut self.bench_preset, p, p.label());
                        }
                    });
                });
                let tiers = self.bench_tiers();
                if !tiers.is_empty() {
                    let at = self.bench_tier();
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!self.bench_mine, |ui| {
                            ui.label("Quality");
                            for t in tiers {
                                if ui.selectable_label(at == Some(t), t.label()).clicked() {
                                    self.bench_quality = Some(t);
                                }
                            }
                        });
                    });
                }
                ui.label(RichText::new(BENCH_FIXED).small().color(theme::p().weak));
                if !self.bench_mine {
                    ui.label(RichText::new(if self.bench_tier().is_some() { BENCH_QUALITY } else { BENCH_NO_QUALITY }).small().color(theme::p().weak));
                }
                ui.radio_value(&mut self.bench_mine, true, "My settings");
                ui.label(RichText::new(BENCH_MINE).small().color(theme::p().weak));
            });
            ui.add_space(6.0);
            ui.label(RichText::new(BENCH_BASE_ONLY).small().color(theme::p().weak));
            if ttw {
                ui.label(RichText::new(BENCH_TTW_MODS).small().color(theme::p().weak));
            }
            let minutes: u64 = suites.iter().map(|s| s.minutes()).sum();
            ui.label(RichText::new(BENCH_TIME.replace("{n}", &minutes.to_string())).small().color(theme::p().weak));
            ui.add_space(6.0);
            if reports_on(&self.ini_text) {
                ui.add_enabled_ui(self.bench.is_none(), |ui| {
                    ui.checkbox(&mut self.bench_upload, BENCH_UPLOAD);
                });
                ui.label(RichText::new(BENCH_UPLOAD_NOTE).small().color(theme::p().weak));
            } else {
                ui.label(RichText::new(BENCH_UPLOAD_OFF).small().color(theme::p().weak));
            }
            ui.add_space(8.0);
            let names: Vec<&str> = suites.iter().map(|s| s.name()).collect();
            let sub = format!("{} · {}", names.join(" + "), self.bench_look().label());
            ui.add_enabled_ui(self.exe.is_some() && !busy, |ui| {
                if big_button(ui, "Run benchmark", &sub, true, 58.0).clicked() {
                    self.start_benchmark();
                }
            });
            if self.exe.is_none() {
                ui.label(RichText::new(format!("{} was not found beside the launcher: pick it on the Game folder page.", launch::GAME_EXE)).color(theme::p().bad));
            }
            if let Some(press) = &self.bench {
                let progress = press.run.lines.iter().rev().find_map(|l| crate::bench::progress(l));
                ui.add_space(4.0);
                ui.label(RichText::new(crate::bench::running_line(&press.chain, progress, press.run.started.elapsed())).color(theme::p().accent_text));
                ui.label(RichText::new(BENCH_STOP).small().color(theme::p().weak));
            } else if let Some((m, bad)) = &self.bench_said {
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(m).color(if *bad { theme::p().bad } else { theme::p().good })).wrap());
            }
        });
        ui.add_space(8.0);
        let benchmarks = self.home.as_ref().map(|h| h.root.join(crate::bench::RESULTS_DIR)).filter(|d| d.is_dir());
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Last result").strong());
                if let Some(dir) = &benchmarks {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("All results").on_hover_text(dir.display().to_string()).clicked() {
                            launch::open_folder(dir);
                        }
                    });
                }
            });
            let results = self.bench_results.as_deref().unwrap_or_default();
            if results.is_empty() {
                ui.label(RichText::new("No result yet.").color(theme::p().weak));
            }
            let now = std::time::SystemTime::now();
            for (i, (found, text)) in results.iter().enumerate() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(found.suite.name()).strong().color(theme::p().accent_text));
                    ui.label(RichText::new(crate::bench::age(now, found.when)).small().color(theme::p().weak));
                    if ui.small_button("Open folder").on_hover_text(found.dir.display().to_string()).clicked() {
                        launch::open_folder(&found.dir);
                    }
                });
                if let Some(line) = self.bench_uploads.get(&found.dir) {
                    ui.add(egui::Label::new(RichText::new(format!("Upload: {line}")).small().color(theme::p().weak)).wrap());
                }
                // The stats table is wide: it scrolls sideways inside the card.
                egui::ScrollArea::horizontal().id_salt(("bench-result", i)).show(ui, |ui| {
                    CommonMarkViewer::new().show(ui, &mut self.md, text);
                });
            }
        });
    }

    fn save_settings(&mut self) -> Result<(), String> {
        self.write_ini(|text| catalog::with_edits(text, &self.edits))
    }
}

/// Keep the newest 200 of a run's driver lines.
fn push_bench_line(lines: &mut Vec<String>, line: String) {
    if lines.len() >= 200 {
        lines.remove(0);
    }
    lines.push(line);
}

/// Whether the INI `text` has reports on (`[Reports] Send=1`), as far as the launcher knows:
/// the engine also checks the consent version, the install ID and its server.
fn reports_on(text: &str) -> bool {
    fnv_install::reports::Reports::from_ini(text).send == Some(true)
}

/// The Benchmark page's line on what Run measures: the New Vegas scenes, then the TTW scenes
/// when TTW is on (no TTW words when it is not).
fn bench_scenes_line(ttw: bool) -> String {
    use crate::bench::Suite;
    let nv = format!("The {} New Vegas scenes", Suite::NewVegas.scenes());
    if ttw {
        format!("{nv}, then the {} {} scenes: two runs, one after the other.", Suite::Ttw.scenes(), Suite::Ttw.name())
    } else {
        format!("{nv}.")
    }
}

impl eframe::App for App {
    /// A decode cut short by closing is not a crash: the background picture's marker goes.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(h) = &self.home {
            crate::picture_loader::clear_marker(&h.root);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let title = match &self.profile_pick {
            Some(name) if self.page == Page::Mods => format!("NVForever Launcher — {name}"),
            _ => "NVForever Launcher".into(),
        };
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(title));
        let ctx = &ui.ctx().clone();
        if self.theme_applied != theme::revision() {
            theme::apply(ctx);
            self.theme_applied = theme::revision();
        }
        if theme::p().scanlines {
            theme::scanlines(ctx, self.scanlines);
        }
        self.background_picture(ctx);
        if let Some(inbox) = &mut self.inbox {
            ctx.request_repaint_after(Duration::from_secs(1));
            if self.code_mods.can_receive_cli() {
                if let Some(repo) = inbox.poll() {
                    self.code_mods.receive_cli(repo);
                    self.page = Page::CodeMods;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
        }
        self.poll_news();
        self.poll_keeps(ctx);
        self.poll_install(ctx);
        self.auto_refresh(ctx);
        #[cfg(windows)]
        self.poll_ffx();
        let running = self.running();
        self.poll_update(ctx, running);
        self.poll_home_move(ctx);
        if self.upd.refuses_close() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.message = Some(("Installing the update: the launcher closes by itself when it is done.".into(), false));
        } else if self.bench.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            // Before the Downloads copy's question: a "Quit anyway" would not quit while a
            // benchmark runs.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.message = Some((BENCH_NO_CLOSE.into(), true));
        } else if self.jobs_busy() && !self.keep_quit_ok && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // While the launcher's own close is held, its window already offers Close now.
            if self.install_quitting.is_some() {
                self.message = Some(("Stopping the install: the launcher closes when it has stopped.".into(), false));
            } else if self.own_close.is_none() {
                self.keep_quit_ask = true;
            } else {
                self.message = Some(("The launcher closes when the work it is doing ends; Close now closes it sooner.".into(), false));
            }
        }
        if self.bench.as_ref().is_some_and(|b| b.run.ended.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if self.bench.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        // While only the game runs the window is not woken: the game's watch asks for a
        // repaint when it ends (src/watch.rs). A window drawing every second through a
        // graphics driver being reset for the game's lost device may stop answering
        // (#6520 [hypothesis]).
        self.top_bar(ui);
        self.bottom_bar(ui, ctx, running);
        self.nav(ui);
        self.test_shot(ctx);
        // A drop can be the first visit to Mods. Resolve it before scheduling dialogs.
        self.take_dropped(ctx);
        let pending = self.page == Page::Mods && self.warning.pending();
        let warning_first = pending && self.warning.ready(self.open_dialogs());
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Update) {
            self.update_window(ctx, running);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Switch) {
            self.switch_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::RemoveNightly) {
            self.remove_nightly_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Pick) {
            self.pick_window(ctx);
        }
        self.reports_window(ctx, running);
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Dlss) {
            self.dlss_licence_window(ctx);
        }
        #[cfg(windows)]
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Ffx) {
            self.ffx_licence_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Installer) {
            self.installer_window(ctx);
        }
        self.keep_quit_window(ctx);
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Editor) {
            self.theme_editor_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Popup) {
            self.theme_popup_window(ctx);
        }
        egui::CentralPanel::default().frame(Frame::new().fill(theme::clear(theme::p().bg)).inner_margin(Margin::symmetric(16, 8))).show(ui, |ui| theme::backed(ui, theme::p().bg, |ui| match self.page {
            Page::Home => self.home_page(ui),
            Page::Settings => self.settings_page(ui),
            Page::Mods if self.warning.pending() => {
                let rect = ui.available_rect_before_wrap();
                ui.add_enabled_ui(false, |ui| self.mods_page(ui));
                ui.painter().rect_filled(rect, 0.0, egui::Color32::from_black_alpha(115));
                if warning_first {
                    self.show_warning(ui.ctx(), rect);
                }
            }
            Page::Mods => self.mods_page(ui),
            Page::CodeMods => {
                self.code_mods.page(ui, self.home.as_ref(), &self.ini_text);
                // Read again for its text only: `reload_ini` would drop unsaved settings.
                if self.code_mods.take_ini_changed() {
                    if let Some(text) = self.ini_path().and_then(|p| std::fs::read_to_string(p).ok()) {
                        self.ini_text = text;
                    }
                }
            }
            Page::Game => {
                let w = ui.available_width();
                egui::ScrollArea::vertical().id_salt("game-page").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(w);
                    self.game_page(ui);
                });
            }
            Page::Coop => self.coop_page(ui),
            Page::Benchmark => {
                let w = ui.available_width();
                egui::ScrollArea::vertical().id_salt("benchmark-page").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(w);
                    self.benchmark_page(ui);
                });
            }
        }));
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Separator) {
            self.separator_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Quick) {
            self.quick_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Manual) {
            self.manual_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Backup) {
            self.backup_cut_window(ctx);
        }
        self.master_ask_window(ctx);
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Tool) {
            self.tool_edit_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Path) {
            self.path_box_window(ctx);
        }
        if !pending || self.warning.waiting_for(mods_warning::Dialog::Intro) {
            self.intro_window(ctx);
        }
        // Last, after everything that can draw a link (a post's Markdown is in the central
        // panel): egui's own link opening would skip the https rule.
        for url in take_links(ctx) {
            launch::open_url(&url);
        }
        self.remember_lists();
    }
}

/// The ticked rows of a manual install. A folder can be set as `<data>`.
fn manual_nodes(ui: &mut egui::Ui, node: &mut crate::fomod::ManFile, prefix: &str, pick: &mut Option<String>, depth: u8, shown: &mut usize) {
    for child in &mut node.children {
        if *shown > 400 {
            ui.label(RichText::new("The rest of the archive stays ticked.").small().color(theme::p().weak));
            return;
        }
        *shown += 1;
        let rel = if prefix.is_empty() { child.name.clone() } else { format!("{prefix}/{}", child.name) };
        let dir = child.dir;
        let row = ui.horizontal(|ui| {
            if ui.checkbox(&mut child.checked, "").changed() {
                let on = child.checked;
                crate::fomod::set_branch(child, on);
            }
            if dir {
                ui.label(RichText::new(&child.name).strong());
            } else {
                ui.label(&child.name);
            }
        });
        if dir {
            let rel_pick = rel.clone();
            row.response.context_menu(|ui| {
                if ui.button("Set as data folder").clicked() {
                    *pick = Some(rel_pick);
                    ui.close();
                }
            });
            if depth > 0 {
                ui.indent(rel.clone(), |ui| {
                    manual_nodes(ui, child, &rel, pick, depth - 1, shown);
                });
            }
        }
    }
}

pub(crate) fn fit_to_screen(ctx: &egui::Context) -> Vec2 {
    let size = ctx.viewport_rect().size();
    Vec2::new((size.x - 32.0).max(280.0), (size.y - 32.0).max(200.0))
}

/// The pages egui was asked to open this frame (links in a post's text), taken out of its
/// output so that only [`launch::open_url`] opens them.
fn take_links(ctx: &egui::Context) -> Vec<String> {
    ctx.output_mut(|o| {
        let mut urls = Vec::new();
        o.commands.retain(|c| match c {
            egui::OutputCommand::OpenUrl(u) => {
                urls.push(u.url.clone());
                false
            }
            _ => true,
        });
        urls
    })
}

impl App {
    fn test_shot(&mut self, ctx: &egui::Context) {
        let loading = self.pictures.loading();
        let sources = self.page == Page::CodeMods && self.code_mods.loading();
        let Some((path, frames)) = &mut self.shot else { return };
        // A background picture must be drawn before the shot; one that never loads fails it.
        if loading {
            self.shot_wait += 1;
            if self.shot_wait > 1200 {
                eprintln!("launcher: screenshot {}: the background picture did not load", path.display());
                std::process::exit(3);
            }
        } else if self.news_rx.is_none() && !sources {
            *frames += 1;
        }
        if *frames == 20 {
            let (path, ctx2) = (path.clone(), ctx.clone());
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.size;
                let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                match image::save_buffer(&path, &rgba, w as u32, h as u32, image::ColorType::Rgba8) {
                    Ok(()) => println!("launcher: screenshot saved to {}", path.display()),
                    Err(e) => eprintln!("launcher: screenshot {}: {e}", path.display()),
                }
                ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
                ctx2.request_repaint();
            })));
        }
        ctx.request_repaint();
    }
}

// ---- The frame around the pages ----

impl App {
    fn top_bar(&mut self, root: &mut egui::Ui) {
        egui::Panel::top("top").frame(Frame::new().fill(theme::clear(theme::p().panel)).inner_margin(Margin::symmetric(16, 8)).stroke(Stroke::new(1.0, theme::p().line))).show(root, |ui| theme::backed(ui, theme::p().panel, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Image::from_bytes("bytes://nvf-logo.png", LOGO).fit_to_exact_size(Vec2::splat(44.0)));
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    ui.label(RichText::new("NVForever").font(crate::fonts::title(22.0)).color(theme::p().accent_text));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Launcher").small().color(theme::p().weak));
                        self.theme_picker(ui);
                    });
                });
                self.countdown(ui);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(h) = &self.home {
                        if ui.small_button("Open folder").on_hover_text("Open NVForever's folder (settings, saves, logs)").clicked() {
                            launch::open_folder(&h.root);
                        }
                    }
                    if let Some(l) = &self.latest {
                        let b = egui::Button::new(RichText::new(format!("Update to {}", shown_version(&l.version))).strong().color(theme::p().on_gold)).fill(theme::p().gold);
                        if ui.add(b).on_hover_text(format!("{} is out (this is {})", shown_version(&l.version), shown_version(version()))).clicked() {
                            self.upd_open = true;
                        }
                    }
                });
            });
        }));
    }

    fn open_intro(&mut self) {
        self.intro = Some(intro::Tour::new(intro::pages().len()));
    }

    /// The first-launch introduction (src/intro.rs, #6624): one page at a time, Back and Next,
    /// Skip, and the page's buttons to the launcher's pages and the home's folders. Closing it
    /// remembers it as seen, or as shown again at the next start with that box ticked.
    fn intro_window(&mut self, ctx: &egui::Context) {
        let Some(tour) = self.intro.as_mut() else { return };
        let pages = intro::pages();
        let Some(page) = pages.get(tour.page) else {
            self.intro = None;
            return;
        };
        let mut step = None;
        let mut go = None;
        let modal = egui::Modal::new(egui::Id::unique("intro")).frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20))).show(ctx, |ui| {
            ui.set_width(520.0f32.min(fit_to_screen(ctx).x));
            ui.horizontal(|ui| {
                ui.label(RichText::new(page.title).size(20.0).strong().color(theme::p().accent_text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{} of {}", tour.page + 1, tour.count)).small().color(theme::p().weak));
                });
            });
            ui.add_space(8.0);
            for para in &page.body {
                ui.label(*para);
                ui.add_space(4.0);
            }
            if !page.goto.is_empty() || !page.folders.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for (to, label) in &page.goto {
                        if ui.button(*label).clicked() {
                            go = Some(*to);
                        }
                    }
                    if let Some(h) = &self.home {
                        for (folder, label) in &page.folders {
                            let dir = match folder {
                                intro::Folder::Logs => h.logs(),
                                intro::Folder::Screenshots => h.screenshots(),
                                intro::Folder::Photos => h.root.join("Photos"),
                            };
                            if ui.button(format!("Open {label}")).on_hover_text(dir.display().to_string()).clicked() {
                                let _ = std::fs::create_dir_all(&dir);
                                launch::open_folder(&dir);
                            }
                        }
                    }
                });
            }
            ui.add_space(12.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.checkbox(&mut tour.again, "Show this again at the next start");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let next = egui::Button::new(RichText::new(if tour.is_last() { "Done" } else { "Next" }).strong().color(theme::p().on_gold)).fill(theme::p().gold);
                    if ui.add(next).clicked() {
                        step = Some(intro::Step::Next);
                    }
                    if ui.add_enabled(tour.page > 0, egui::Button::new("Back")).clicked() {
                        step = Some(intro::Step::Back);
                    }
                    if !tour.is_last() && ui.button("Skip").clicked() {
                        step = Some(intro::Step::Close);
                    }
                });
            });
        });
        if modal.should_close() {
            step = Some(intro::Step::Close);
        }
        let again = tour.again;
        let closed = go.is_some() || step.is_some_and(|s| tour.step(s));
        if !closed {
            return;
        }
        self.intro = None;
        match self.write_ini(|t| intro::remember(&t, again)) {
            Ok(()) => self.ini_text = intro::remember(&self.ini_text, again),
            Err(e) => self.message = Some((format!("The launcher could not remember that the introduction was shown: {e}"), true)),
        }
        if let Some(to) = go {
            self.page = match to {
                intro::Goto::Settings => Page::Settings,
                intro::Goto::Mods => Page::Mods,
                intro::Goto::GameFolder => Page::Game,
                intro::Goto::Benchmark => Page::Benchmark,
            };
            self.message = None;
            match self.page {
                Page::Mods => self.enter_mods(),
                Page::Settings => self.reload_settings_menu(),
                _ => {}
            }
        }
    }

    /// Writes one theme key without [`App::after_write`]'s reload, which would drop the
    /// settings page's unsaved edits; the INI text in memory follows the file.
    fn save_theme_key(&mut self, key: &str, value: &str) {
        match self.write_ini(|t| ini_set(&t, LAUNCHER, key, value)) {
            Ok(()) => self.ini_text = ini_set(&self.ini_text, LAUNCHER, key, value),
            Err(e) => self.message = Some((format!("The theme was not saved: {e}"), true)),
        }
    }

    /// The site's next-release countdown in the middle of the top bar, as the site's own bar
    /// shows it; nothing when the site announces none or the moment has passed.
    fn countdown(&self, ui: &mut egui::Ui) {
        let Some(n) = &self.next else { return };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let (lead, time) = match n.at {
            Some(at) if at > now => (format!("NVForever {} releases in", n.version), Some(news::countdown_text(at - now))),
            Some(_) => return,
            None => (format!("NVForever {} is coming soon", n.version), None),
        };
        // The middle of the whole bar, not of what the row has left after the logo.
        let rect = ui.clip_rect();
        let p = ui.painter();
        let lead_g = p.layout_no_wrap(lead, egui::FontId::proportional(15.0), theme::p().weak);
        let time_g = time.map(|t| p.layout_no_wrap(t, egui::FontId::proportional(18.0), theme::p().accent_text));
        let w = lead_g.size().x + time_g.as_ref().map_or(0.0, |g| g.size().x + 12.0) + 40.0;
        let pill = egui::Rect::from_center_size(rect.center(), Vec2::new(w, 34.0));
        p.rect(pill, CornerRadius::same(theme::p().radius(17)), theme::p().selected, Stroke::new(1.0, theme::p().gold_dim), egui::StrokeKind::Inside);
        let lead_w = lead_g.size().x;
        p.galley(egui::pos2(pill.left() + 16.0, pill.center().y - lead_g.size().y / 2.0), lead_g, theme::p().weak);
        if let Some(g) = time_g {
            p.galley(egui::pos2(pill.left() + 28.0 + lead_w, pill.center().y - g.size().y / 2.0), g, theme::p().accent_text);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }

    fn nav(&mut self, root: &mut egui::Ui) {
        egui::Panel::left("nav").exact_size(210.0).resizable(false).frame(Frame::new().fill(theme::clear(theme::p().panel)).inner_margin(Margin::same(12))).show(root, |ui| theme::backed(ui, theme::p().panel, |ui| {
            egui::ScrollArea::vertical().id_salt("nav").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(4.0);
            for (page, name) in nav_pages() {
                if nav_button(ui, name, self.page == page).clicked() {
                    self.page = page;
                    self.message = None;
                    if page == Page::Mods {
                        self.enter_mods();
                    }
                    if page == Page::CodeMods {
                        self.code_mods.open();
                    }
                    if page == Page::Settings {
                        self.reload_settings_menu();
                    }
                    if page == Page::Benchmark {
                        // Read the results again: a run from the command line adds one too.
                        self.bench_results = None;
                        self.bench_tiers = None;
                    }
                }
            }
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            if nav_button(ui, "WEBSITE", false).on_hover_text(news::SITE).clicked() {
                launch::open_url(news::SITE);
            }
            if nav_button(ui, "GITHUB", false).on_hover_text(REPO).clicked() {
                launch::open_url(REPO);
            }
            if nav_button(ui, "INTRODUCTION", self.intro.is_some()).on_hover_text("What NVForever adds and where to find it").clicked() {
                self.open_intro();
            }
            });
        }));
    }

    fn bottom_bar(&mut self, root: &mut egui::Ui, ctx: &egui::Context, running: bool) {
        let pad_y: i8 = 4;
        let h = self.bar_h.clamp(48.0, 160.0);
        egui::Panel::bottom("bottom").exact_size(h).resizable(false).frame(Frame::new().fill(theme::clear(theme::p().panel)).inner_margin(Margin::symmetric(12, pad_y)).stroke(Stroke::new(1.0, theme::p().line))).show(root, |ui| theme::backed(ui, theme::p().panel, |ui| {
            // The top edge resizes the bar. There is no drawn grip; the buttons fill the rest.
            let (grip, grip_resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::drag());
            if grip_resp.hovered() || grip_resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            let _ = grip;
            if grip_resp.dragged() {
                self.bar_h = (self.bar_h - grip_resp.drag_delta().y).clamp(48.0, 160.0);
            }
            if grip_resp.double_clicked() {
                self.bar_h = 56.0;
                self.set_launcher_key("BottomBar", "56");
            } else if grip_resp.drag_stopped() {
                self.set_launcher_key("BottomBar", &format!("{:.0}", self.bar_h));
            }
            let bar_h = ui.available_height().clamp(36.0, 148.0);
            let status = self.message.clone();
            ui.horizontal(|ui| {
                ui.label(RichText::new(shown_version(version())).size((bar_h * 0.42).clamp(10.0, 22.0)).strong().color(theme::p().weak));
                if Channel::this() == Channel::Nightly {
                    nightly_badge(ui, (bar_h * 0.26).clamp(10.0, 18.0));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!running, |ui| {
                        ui.menu_button(RichText::new("More").size((bar_h * 0.26).clamp(10.0, 28.0)), |ui| {
                            if ui.button("New game").clicked() {
                                self.start(ctx, Start::NewGame);
                                ui.close();
                            }
                            if ui.button("Main menu").clicked() {
                                self.start(ctx, Start::MainMenu);
                                ui.close();
                            }
                            if ui.button("Explorer (free camera)").clicked() {
                                self.start(ctx, Start::Explorer);
                                ui.close();
                            }
                            ui.separator();
                            let mut close = self.launcher_flag("CloseOnPlay", false);
                            if ui.checkbox(&mut close, "Close the launcher when the game starts").changed() {
                                self.set_launcher_key("CloseOnPlay", if close { "1" } else { "0" });
                            }
                        });
                        let (title, sub, start) = match &self.newest {
                            _ if running && self.bench.is_some() => ("Benchmarking…".to_string(), "the benchmark window is open".to_string(), None),
                            _ if running => ("Running…".to_string(), "the game is open".to_string(), None),
                            _ if self.install_job.is_some() => ("Installing…".to_string(), "play when the install ends".to_string(), None),
                            Some(s) => ("Continue".to_string(), format!("{} · {}", s.name, s.detail), Some(Start::Load(s.path.clone()))),
                            None => ("Play".to_string(), "new game from the main menu".to_string(), Some(Start::MainMenu)),
                        };
                        if big_button(ui, &title, &sub, true, bar_h).clicked() {
                            if let Some(s) = start {
                                self.start(ctx, s);
                            }
                        }
                        if self.exe.is_some() && !running && self.install_job.is_none() && big_button(ui, "Play Co-Op", "the main menu: then host or join", false, bar_h).clicked() {
                            self.start_coop(ctx);
                        }
                        if self.newest.is_some() && !running && self.install_job.is_none() && big_button(ui, "Main menu", "load or start a game", false, bar_h).clicked() {
                            self.start(ctx, Start::MainMenu);
                        }
                        if let Some(s) = self.newest.clone() {
                            if let Some(shot) = s.shot.clone() {
                                let uri = format!("bytes://{}", s.path.file_name().and_then(|n| n.to_str()).unwrap_or("save"));
                                let resp = ui.add(egui::Image::from_bytes(uri, Bytes::Shared(shot)).fit_to_exact_size(Vec2::new(bar_h * 1.7, bar_h * 0.95)).corner_radius(3).sense(Sense::click())).on_hover_text("Load this save");
                                if resp.clicked() {
                                    self.start(ctx, Start::Load(s.path));
                                }
                            }
                        }
                    });
                    if let Some((m, bad)) = status {
                        let width = ui.available_width().max(32.0);
                        let color = if bad { theme::p().bad } else { theme::p().good };
                        ui.allocate_ui_with_layout(Vec2::new(width, ui.available_height().max(18.0)), Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(&m).small().color(color)).wrap()).on_hover_text(m);
                        });
                    }
                });
            });
        }));
    }
}

const REPO: &str = "https://github.com/LootJunkieAzza/NVForever";

/// A drop that did not come with a real path (the name only). The bytes are written
/// aside and installed from there, so a name alone never becomes an empty mod folder.
/// The folder is a new private one (`fomod::make_temp`), so no other user can have put a
/// link or another file there first.
fn write_dropped_bytes(name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let dir = crate::fomod::make_temp()?;
    let path = dir.join(name);
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// How Play Co-Op starts the game: the same program and main menu start as Play, nothing
/// co-op on the command line, so co-op stays as the game's own Co-op switch has it [design].
const COOP_START: Start = Start::MainMenu;

/// The Co-op page's text: the game's own menu names (nvf-play `lobby.rs`, `main_menu.rs`, `pause.rs`).
const COOP_ABOUT: &str = "Play the Mojave with friends: one player hosts a lobby and the others join it with its code. Co-op is off until you turn it on in the game's Settings, on the Co-op tab, with the Co-op row. The host then loads a game, opens the pause menu's Co-op and picks Create Lobby; friends (they turn Co-op on too) pick Join Lobby on their main menu and type the code.";

/// The Benchmark page's words (#5085): our own, in English as the rest of the launcher.
const BENCH_ABOUT: &str = "Measures how smoothly NVForever runs on this PC: a camera flies the same route through each scene while every frame's time is recorded. Close other programs first.";
/// The fixed look: the benchmark's own window (engine `--size`'s default, checked by a test).
const BENCH_FIXED: &str = "The same on every PC, in the benchmark's 1280×800 window: compare results between PCs and builds.";
/// The fixed look's Quality choice (engine `--benchmark-quality`): the game folder's quality
/// presets, the rows of the game's Quality preset row (quality.rs, Settings › Graphics ›
/// Quality); and the line instead of the choice when the folder has none of the files.
const BENCH_QUALITY: &str = "Quality applies one of the game folder's quality presets (low.ini to VeryHigh.ini) over the look: the rows the Quality preset row sets in Settings › Graphics. Results compare only at the same quality.";
const BENCH_NO_QUALITY: &str = "The game folder has no quality presets (low.ini to VeryHigh.ini), so the fixed look runs at its own settings.";
const BENCH_MINE: &str = "Your Graphics and Display settings from NVForever.ini, in a window of your window size, or, with Full screen on, filling the main display at its own resolution. Compares only with runs of the same settings.";
/// The stock scenes clear the mod folders and load the base game (engine `Job::builtin`).
const BENCH_BASE_ONLY: &str = "The New Vegas scenes load the base game only: your mods are not used.";
const BENCH_TTW_MODS: &str = "The Tale of Two Wastelands scenes use your load order and mods.";
const BENCH_TIME: &str = "Takes about {n} minutes. The benchmark opens its own window: leave the PC alone while it runs, and close that window to stop it.";
const BENCH_STOP: &str = "Close the benchmark's window to stop it.";
const BENCH_STARTED: &str = "The benchmark is starting…";
/// The launcher stays open while a benchmark runs: it shows the result and starts the TTW run.
/// Sending a result (#5090, engine `reports::bench_upload`): the checkbox, its note, and the
/// line instead of them while reports are off (the launcher's Settings page has the game's
/// Bug Reports rows under Gameplay; nvf-settings-layout).
const BENCH_UPLOAD: &str = "Send the result to NVForever's results";
const BENCH_UPLOAD_NOTE: &str = "For each run of the press, sent with your reports' install ID. A result from a build that is not an official release is stored as a modified build and kept out of the shared figures. The game decides at the end whether it can send, and what it says is shown with the result.";
const BENCH_UPLOAD_OFF: &str = "Sending a result needs reports turned on (Settings › Gameplay › Bug Reports).";
const BENCH_NO_CLOSE: &str = "A benchmark is running: close its window to stop it, then close the launcher.";

/// A page button of the left bar; the open page's has a gold edge and mark.
/// The Mods page's rows: `mod-order.txt` (and its locks) reconciled with the folders in
/// `mods`. A listed mod whose folder is gone keeps its row; a folder the order does not list
/// goes at the end.
pub(crate) fn load_mod_rows(home: &EngineHome) -> Vec<ModRow> {
    let found = crate::modlist::mod_folders(&home.mods()).unwrap_or_default();
    let listed = home.root.join("mod-order.txt");
    // With no list yet every folder is on. After that a folder put there by hand starts off.
    let first = !listed.is_file();
    let text = std::fs::read_to_string(listed).unwrap_or_default();
    let mut rows = fnv_install::mod_order::read_mod_order(&text);
    let locks = std::fs::read_to_string(home.root.join(HOME_LOCKS)).unwrap_or_default();
    fnv_install::mod_order::apply_side_file(&mut rows, &locks);
    let mut order: Vec<ModRow> = Vec::new();
    for row in rows {
        if row.separator {
            order.push(row);
            continue;
        }
        if crate::modlist::is_tool_dir(&row.name) || order.iter().any(|m| !m.separator && m.name.eq_ignore_ascii_case(&row.name)) {
            continue;
        }
        // A listed mod whose folder is gone keeps its row; the page marks it missing.
        let name = found.iter().find(|n| n.eq_ignore_ascii_case(&row.name)).cloned().unwrap_or_else(|| row.name.clone());
        order.push(ModRow { name, ..row });
    }
    for name in found {
        if !order.iter().any(|m| !m.separator && m.name.eq_ignore_ascii_case(&name)) {
            order.push(ModRow::module(name, first));
        }
    }
    order
}

/// The shared files of a mod's clash notes, one `file<TAB>used|skipped<TAB>other mod` line
/// each, sorted (the row menu's copy).
pub(crate) fn shared_paths_text(clashes: &HashMap<String, Vec<Clash>>, name: &str) -> String {
    let Some(notes) = clashes.get(name) else { return String::new() };
    let mut lines = Vec::new();
    for note in notes {
        let which = if note.wins { "used" } else { "skipped" };
        for file in &note.files {
            lines.push(format!("{file}\t{which}\t{}", note.other));
        }
    }
    lines.sort();
    lines.dedup();
    lines.join("\n")
}

pub(crate) fn mod_file_keys(folder: &Path) -> Vec<String> {
    let root = if folder.join("Data").is_dir() { folder.join("Data") } else { folder.to_path_buf() };
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_symlink() {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Ok(rel) = path.strip_prefix(&root) else { continue };
            let key = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
            // MO2's record of the mod at its top (`meta.ini`) is not a file for the game, so two
            // mods installed by MO2 do not conflict over it [observed: an MO2-installed mod's
            // folder holds one, docs/spec-notes/ext-jg-nif-camera.md]. One deeper down is kept.
            if !key.is_empty() && !crate::modlist::is_mo2_meta(&key) {
                out.push(key);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Every file below the overwrite folder: its path with forward slashes and the case it has on
/// disk, and its size in bytes. Symlinks are left out, as in [`mod_file_keys`].
fn overwrite_files(dir: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(folder) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&folder) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_symlink() {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Ok(rel) = path.strip_prefix(dir) else { continue };
            let name = rel.to_string_lossy().replace('\\', "/");
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((name, size));
        }
    }
    out.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    out
}

/// One archive copy into the Downloads folder running off the UI thread (`keep_download`).
struct KeepJob {
    /// The mod the archive was installed as, for the message when the copy fails.
    mod_name: String,
    /// Where the copy goes: `<home>/downloads/<archive name>`.
    dest: PathBuf,
    /// A different archive of that name was there before.
    replaced: bool,
    /// The copy's result: true when copied, false when an archive of that size was there.
    rx: Receiver<Result<bool, String>>,
    /// Bytes copied so far, written by the copy's thread.
    done: Arc<AtomicU64>,
    /// The archive's size, for the progress shown while it copies.
    total: u64,
}

impl KeepJob {
    /// The archive's file name.
    fn name(&self) -> String {
        self.dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// How far the copy is, from 0 to 1.
    fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.done.load(Ordering::Relaxed) as f64 / self.total as f64).clamp(0.0, 1.0) as f32
    }
}

/// One install step running off the UI thread (#5396): an archive unpacked, or a mod copied into
/// the mods folder. The thread only works out the result; what the page needs to go on with it
/// stays here (`step`).
struct InstallJob {
    /// The archive or mod, for the strip above the list.
    label: String,
    /// How far it is, and its Stop.
    progress: crate::fomod::Progress,
    rx: Receiver<InstallDone>,
    step: InstallStep,
}

/// What an install step was started from.
enum InstallStep {
    /// Quick Install's OK: the window comes back when the unpack fails.
    Unpack { quick: QuickAsk },
    /// Quick Install's Manual: unpacking so Manual can list the files.
    Open { quick: QuickAsk },
    /// A copy into the mods folder.
    Place { from: PlaceFrom, source: PathBuf },
}

/// Which installer a copy into the mods folder came from: each takes a failure its own way.
enum PlaceFrom {
    /// Quick Install, the loose-file question, the folder pick: a message.
    Quick,
    /// The FOMOD wizard: its error line; the wizard and its files stay for another try.
    Wizard,
    /// Manual: the window comes back with its ticks. Boxed: the other two carry nothing.
    Manual(Box<ManualAsk>),
}

/// An install step's result, sent by its thread. One a step, so its size does not matter
/// (`fomod::Staged` allows the same).
#[allow(clippy::large_enum_variant)]
enum InstallDone {
    Staged(Result<crate::fomod::Staged, String>),
    Opened(Result<(Option<PathBuf>, PathBuf, crate::fomod::ManFile), String>),
    /// The mod's folder name, or why not; and what removing the temporary folder left, if anything.
    Placed(Result<String, String>, Option<String>),
}

/// How long Quit anyway waits for a stopped unpack to remove its temporary folder.
const QUIT_UNPACK_WAIT: Duration = Duration::from_secs(3);

/// An archive's file name, for the strip above the list.
fn file_label(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// The temporary folder an unpacked archive is in.
fn staged_temp(staged: &crate::fomod::Staged) -> Option<PathBuf> {
    match staged {
        crate::fomod::Staged::Tree { temp, .. } | crate::fomod::Staged::ChooseRoot { temp, .. } => temp.clone(),
        crate::fomod::Staged::Plan(plan) => plan.temp.clone(),
        crate::fomod::Staged::Wizard(w) => w.temp_path(),
    }
}

/// The message for a stopped install: its own words when undoing it left something.
fn stopped_text(error: &str) -> String {
    if error == crate::fomod::STOPPED {
        "Install stopped. Nothing was added.".into()
    } else {
        error.to_string()
    }
}

/// The launcher's own close held while a Downloads copy runs (`close_self`).
enum OwnClose {
    /// Asking the player: close now, or when the copy ends. The text says why it closes.
    Ask { why: &'static str, other_open: bool },
    /// Closing when the last copy ends; `other_open` when another launcher already runs.
    Wait { other_open: bool },
}

/// `path` resolved as far as it exists: its nearest existing folder made canonical, with the
/// rest of the path after it. `None` when the rest climbs out (`..`) or nothing of it exists.
fn resolve_existing(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            if rest.iter().any(|c: &std::path::Component| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
                return None;
            }
            return Some(rest.iter().rev().fold(real, |p, c| p.join(c)));
        }
        rest.push(at.components().next_back()?);
        at = at.parent()?;
    }
}

/// Whether `path` is `root` or inside it, for refusing a write there. A path that does not
/// exist yet is judged by its nearest existing folder; one that cannot be judged (the rest
/// climbs out with `..`, or `root` cannot be resolved while the paths match as written)
/// counts as inside, so the write is refused (#4589, STRCMP-003).
fn dir_is_under(path: &Path, root: &Path) -> bool {
    if root.as_os_str().is_empty() {
        return false;
    }
    match (resolve_existing(path), root.canonicalize()) {
        (Some(path), Ok(root)) => path == root || path.starts_with(&root),
        (None, Ok(_)) => true,
        (_, Err(_)) => path.starts_with(root),
    }
}

/// `<dest>.nvf<pid>.part`: where a Downloads copy is written before it is renamed into place.
/// The launcher's process id in the name tells [`sweep_parts`] whose copy it is.
fn part_path(dest: &Path) -> PathBuf {
    let mut part = dest.as_os_str().to_owned();
    part.push(format!(".nvf{}.part", std::process::id()));
    PathBuf::from(part)
}

/// The launcher that writes a `.part` file: the pid in `<name>.nvf<pid>.part` ([`part_path`]),
/// `Some(None)` for a plain `<name>.part` (launchers before #5395's sweep), `None` for a name
/// that is no `.part` at all.
fn part_owner(name: &str) -> Option<Option<u32>> {
    let stem = name.strip_suffix(".part")?;
    let pid = stem.rsplit_once(".nvf").map(|(_, pid)| pid).filter(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())).and_then(|pid| pid.parse().ok());
    Some(pid)
}

/// On start (#5395): removes the `.part` files of Downloads copies cut short, in `dir` only
/// (not its subfolders): those of a launcher that is gone (`alive` says no), and plain ones
/// from launchers before the pid was in the name. Never this launcher's own, never a folder
/// or a link. Returns what was removed; each one is also said in a line.
fn sweep_parts(dir: &Path, alive: impl Fn(u32) -> bool) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut removed = Vec::new();
    for entry in rd.flatten() {
        let Some(owner) = entry.file_name().to_str().and_then(part_owner) else { continue };
        if owner.is_some_and(|pid| pid == std::process::id() || alive(pid)) {
            continue;
        }
        let path = entry.path();
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            eprintln!("launcher: removed a Downloads copy cut short: {}", path.display());
            removed.push(path);
        }
    }
    removed
}

/// Copies `src` to `dest` through `<dest>.part`, renamed into place once the copy is whole,
/// so a copy cut short is never taken for an archive; a failed copy's `.part` is removed.
/// A kept file of the same size is taken as the same archive: nothing is copied and the
/// result is false, even when its bytes differ. One of another size (a newer archive under
/// the same name) is replaced, so Install… installs what was installed last. The copy goes
/// 1 MiB at a time and adds each piece to `done`, so the window can show how far it is.
fn keep_copy(src: &Path, dest: &Path, done: &AtomicU64) -> Result<bool, String> {
    let same = dest.metadata().ok().zip(src.metadata().ok()).is_some_and(|(kept, new)| kept.len() == new.len());
    if same {
        return Ok(false);
    }
    let part = part_path(dest);
    copy_counted(src, &part, done).and_then(|_| std::fs::rename(&part, dest)).map(|_| true).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("{}: {e}", dest.display())
    })
}

/// Copies `src` to a new `dest`, 1 MiB at a time, adding each piece's size to `done`.
fn copy_counted(src: &Path, dest: &Path, done: &AtomicU64) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut from = std::fs::File::open(src)?;
    let mut to = std::fs::File::create(dest)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        to.write_all(&buf[..n])?;
        done.fetch_add(n as u64, Ordering::Relaxed);
    }
    to.sync_all()
}

/// Every file in a downloads folder, with its size, in name order. Only the folder itself is
/// read: a subfolder there is not an archive.
fn download_files(dir: &Path) -> Vec<(String, u64)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(String, u64)> = rd
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            if name.to_ascii_lowercase().ends_with(".part") {
                return None; // a copy cut short (`keep_copy`), not an archive
            }
            let size = entry.metadata().ok().filter(|m| m.is_file())?.len();
            Some((name, size))
        })
        .collect();
    out.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    out
}

/// The file a mod's install record names: `from <file> · <when>` ([`scan::source_line`]).
fn source_file(source: &str) -> Option<&str> {
    source.strip_prefix("from ")?.split(" · ").next()
}

/// A size in bytes, as the Overwrite and Downloads tabs show it.
fn byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
    }
}

/// The tags a mod's files suggest: `root` for files that sit beside the game's program,
/// `ini` for an `.ini`, and `engine` for a `.dll` or an `.exe`. The Tags window shows them
/// grey; only the player's click adds one.
fn suggested_tags(kind: &str, files: &[String], roots: &[String]) -> Vec<&'static str> {
    let has = |ends: &[&str]| {
        files.iter().chain(roots.iter()).any(|file| {
            let lower = file.to_ascii_lowercase();
            !crate::modlist::is_mo2_meta(&lower) && ends.iter().any(|end| lower.ends_with(end))
        })
    };
    let mut out = Vec::new();
    if kind == "game-root" || kind == "data+game-root" {
        out.push("root");
    }
    if has(&[".ini"]) {
        out.push("ini");
    }
    if has(&[".dll", ".exe"]) {
        out.push("engine");
    }
    out
}

/// A mod folder's own top-level names, for `modlist::folder_type`.
pub(crate) fn top_level_names(folder: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect();
    out.sort();
    out
}

fn note_files(files: &HashMap<String, Vec<String>>, folder: &str, plugin: &str) -> String {
    let key = plugin.to_ascii_lowercase();
    files.get(folder).and_then(|list| list.iter().find(|f| f.rsplit(['/', '\\']).next().unwrap_or(f).eq_ignore_ascii_case(&key)).cloned()).unwrap_or_else(|| plugin.to_string())
}

pub(crate) fn clash_notes(rows: &[(String, bool)], files: &HashMap<String, Vec<String>>) -> HashMap<String, Vec<Clash>> {
    let mut owners: HashMap<String, Vec<String>> = HashMap::new();
    for (name, on) in rows {
        if !on {
            continue;
        }
        let Some(list) = files.get(name) else { continue };
        for file in list {
            let who = owners.entry(file.clone()).or_default();
            if who.last().map(String::as_str) != Some(name.as_str()) {
                who.push(name.clone());
            }
        }
    }
    let mut grouped: HashMap<(String, String, bool), Vec<String>> = HashMap::new();
    for (file, who) in owners {
        if who.len() < 2 {
            continue;
        }
        let winner = who.last().cloned().unwrap_or_default();
        for loser in &who[..who.len() - 1] {
            grouped.entry((winner.clone(), loser.clone(), true)).or_default().push(file.clone());
            grouped.entry((loser.clone(), winner.clone(), false)).or_default().push(file.clone());
        }
    }
    let mut out: HashMap<String, Vec<Clash>> = HashMap::new();
    for ((folder, other, wins), mut found) in grouped {
        found.sort();
        out.entry(folder).or_default().push(Clash { other, files: found, wins });
    }
    for notes in out.values_mut() {
        notes.sort_by(|a, b| b.wins.cmp(&a.wins).then_with(|| a.other.cmp(&b.other)));
    }
    out
}

/// How a mod's clash notes read: the other mods it wins and loses shared files against, then
/// the shared files each way.
pub(crate) fn conflict_counts(notes: &[Clash]) -> (usize, usize, usize, usize) {
    let wins: Vec<&Clash> = notes.iter().filter(|n| n.wins).collect();
    let loses: Vec<&Clash> = notes.iter().filter(|n| !n.wins).collect();
    let files = |list: &[&Clash]| list.iter().flat_map(|n| n.files.iter()).collect::<HashSet<_>>().len();
    (wins.len(), loses.len(), files(&wins), files(&loses))
}

fn nav_button(ui: &mut egui::Ui, name: &str, on: bool) -> egui::Response {
    let text = RichText::new(theme::heading_text(name)).font(crate::fonts::title(15.0)).color(if on { theme::p().gold } else { theme::p().text });
    let b = egui::Button::new(text)
        .min_size(Vec2::new(ui.available_width(), 42.0))
        .fill(if on { theme::p().selected } else { theme::p().button })
        .stroke(Stroke::new(1.0, if on { theme::p().gold_dim } else { theme::p().line }));
    let r = ui.add(b);
    if on {
        theme::glow(ui.painter(), r.rect);
        let bar = egui::Rect::from_min_size(r.rect.left_top() + Vec2::new(0.0, 8.0), Vec2::new(3.0, r.rect.height() - 16.0));
        ui.painter().rect_filled(bar, CornerRadius::same(1), theme::p().gold);
    }
    r
}

/// A button in the site's primary style when `on` (gold, dark words, 9:1), else a plain one.
fn gold_button(text: &str, on: bool) -> egui::Button<'static> {
    let words = RichText::new(text.to_string()).strong();
    if on {
        egui::Button::new(words.color(theme::p().on_gold)).fill(theme::p().gold)
    } else {
        egui::Button::new(words)
    }
}

/// A large two-line button (title and a small line under it), gold when `primary`.
/// The plugin files the game would open, by lowercase name, for the master check: the mod
/// folders in `rows` that are on, highest first, then one loose at the top of `mods`
/// (`plugins::layered_plugin_files`, the game's own lookup), then `data`'s.
fn master_sources(mods: Option<&Path>, rows: &[ModRow], data: &HashMap<String, PathBuf>) -> HashMap<String, PathBuf> {
    let mut files: HashMap<String, PathBuf> = match mods {
        Some(mods) => {
            let layers: Vec<PathBuf> = rows.iter().filter(|r| r.on && !r.separator).map(|r| plugins::mod_content_root(&mods.join(&r.name))).collect();
            plugins::layered_plugin_files(&layers, Some(mods)).into_iter().collect()
        }
        None => HashMap::new(),
    };
    for (key, path) in data {
        files.entry(key.clone()).or_insert_with(|| path.clone());
    }
    files
}

/// The plugins directly in the game's `Data` folder (lower-case name to path), links left out.
fn data_plugin_files(data: &Path) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    for entry in std::fs::read_dir(data).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_symlink() || !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if plugins::is_plugin(name) {
            out.insert(name.to_ascii_lowercase(), path);
        }
    }
    out
}

/// A small warning triangle, painted, so no font has to carry the sign.
fn warn_mark(ui: &mut egui::Ui, colour: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
    let painter = ui.painter();
    let top = egui::pos2(rect.center().x, rect.top() + 1.0);
    let right = egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0);
    let left = egui::pos2(rect.left() + 1.0, rect.bottom() - 1.0);
    painter.add(egui::Shape::convex_polygon(vec![top, right, left], colour, Stroke::NONE));
    let c = rect.center();
    painter.line_segment([egui::pos2(c.x, c.y - 2.0), egui::pos2(c.x, c.y + 2.0)], Stroke::new(1.5, theme::p().bg));
    painter.circle_filled(egui::pos2(c.x, c.y + 4.5), 0.9, theme::p().bg);
    resp
}

/// A padlock, for a row a drag leaves where it is. Its tooltip says why.
fn lock_mark(ui: &mut egui::Ui, colour: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
    let painter = ui.painter();
    let body = egui::Rect::from_min_size(egui::pos2(rect.left() + 3.0, rect.top() + 6.0), Vec2::new(8.0, 7.0));
    painter.rect_filled(body, CornerRadius::same(1), colour);
    let c = egui::pos2(body.center().x, body.top() - 1.0);
    let mut points = Vec::with_capacity(9);
    for step in 0..=8 {
        let a = std::f32::consts::PI + std::f32::consts::PI * step as f32 / 8.0;
        points.push(egui::pos2(c.x + 3.0 * a.cos(), c.y + 3.0 * a.sin()));
    }
    painter.add(egui::Shape::line(points, Stroke::new(1.5, colour)));
    painter.circle_filled(body.center(), 1.0, theme::p().bg);
    resp
}

/// A separator's fold triangle: pointing right while the group is folded, down while it is
/// open. A click on it toggles the fold.
fn fold_mark(ui: &mut egui::Ui, folded: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(12.0, 12.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let c = rect.center();
    let colour = if resp.hovered() { theme::p().gold } else { theme::p().weak };
    let points = if folded {
        vec![egui::pos2(c.x - 2.0, c.y - 4.0), egui::pos2(c.x + 3.5, c.y), egui::pos2(c.x - 2.0, c.y + 4.0)]
    } else {
        vec![egui::pos2(c.x - 4.0, c.y - 2.0), egui::pos2(c.x + 4.0, c.y - 2.0), egui::pos2(c.x, c.y + 3.5)]
    };
    ui.painter().add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
    resp
}

/// One fixed-width cell of the mod table.
fn mod_cell(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(width, 18.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(width);
        add(ui);
    });
}

fn big_button(ui: &mut egui::Ui, title: &str, sub: &str, primary: bool, height: f32) -> egui::Response {
    let height = height.clamp(12.0, 180.0);
    let size = Vec2::new(if primary { height * 4.8 } else { height * 3.3 }, height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    let fill = match (primary, resp.hovered() && enabled) {
        (true, true) => theme::p().gold_hover,
        (true, false) => theme::p().gold,
        (false, true) => theme::p().button_hover,
        (false, false) => theme::p().button,
    };
    let fill = if enabled { fill } else { fill.gamma_multiply(0.5) };
    let ink = if primary { theme::p().on_gold } else { theme::p().text };
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(theme::p().radius(4)), fill, Stroke::new(1.0, if primary { theme::p().gold } else { theme::p().line }), egui::StrokeKind::Inside);
    let pad_x = (height * 0.14).clamp(6.0, 18.0);
    let icon = (height * 0.15).clamp(5.0, 13.0);
    let left = rect.left() + pad_x;
    let c = egui::pos2(left + icon, rect.center().y);
    p.add(egui::Shape::convex_polygon(
        vec![c + Vec2::new(-icon * 0.78, -icon), c + Vec2::new(icon, 0.0), c + Vec2::new(-icon * 0.78, icon)],
        ink,
        Stroke::NONE,
    ));
    let text_x = left + icon * 2.1 + (height * 0.06).clamp(3.0, 8.0);
    let max_w = (rect.right() - pad_x - text_x).max(8.0);
    let title_px = (height * 0.32).clamp(10.0, 30.0);
    let sub_px = (height * 0.18).clamp(8.0, 18.0);
    let (title_draw, title_font) = fit_button_line(p, title, crate::fonts::title(title_px), ink, max_w);
    let (sub_draw, sub_font) = fit_button_line(p, sub, egui::FontId::proportional(sub_px), ink, max_w);
    p.text(egui::pos2(text_x, rect.top() + height * 0.10), egui::Align2::LEFT_TOP, title_draw, title_font, ink);
    p.text(
        egui::pos2(text_x, rect.bottom() - height * 0.08),
        egui::Align2::LEFT_BOTTOM,
        sub_draw,
        sub_font,
        crate::readable::sub_line(ink, fill),
    );
    resp
}

/// Shrink `text` to `max_w`, then cut it only if the smallest size still does not fit.
fn fit_button_line(p: &egui::Painter, text: &str, mut font: egui::FontId, color: egui::Color32, max_w: f32) -> (String, egui::FontId) {
    let min = 8.0;
    while font.size > min && p.layout_no_wrap(text.to_owned(), font.clone(), color).size().x > max_w {
        font.size = (font.size - 0.5).max(min);
    }
    let mut chars: Vec<char> = text.chars().collect();
    let mut shown = text.to_owned();
    while !chars.is_empty() && p.layout_no_wrap(shown.clone(), font.clone(), color).size().x > max_w {
        chars.pop();
        let stem: String = chars.iter().collect();
        shown = format!("{}…", stem.trim_end());
        if chars.is_empty() {
            break;
        }
    }
    (shown, font)
}

/// An on/off switch.
fn toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let size = Vec2::new(44.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let bg = theme::p().button_active.lerp_to_gamma(theme::p().gold, t);
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(theme::p().radius(11)), bg);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    p.circle_filled(egui::pos2(x, rect.center().y), 8.0, theme::p().text);
    resp
}

/// The part of 0..1 that `text`, typed into a slider of the evenly spread `words`, stands
/// for, as the game's page reads it (`menu::Step::parse`, issue #6632): one of the words
/// (any case), else the word showing the number nearest the one typed, else (no word shows
/// a number) the number as the part; `None`: neither.
fn word_part(words: &[String], text: &str) -> Option<f64> {
    let n = words.len();
    let steps: Vec<menu::Step> = words.iter().enumerate().map(|(i, w)| menu::Step { value: if n > 1 { i as f32 / (n - 1) as f32 } else { 0.0 }, label: w.clone() }).collect();
    menu::Step::parse(&steps, text).map(f64::from)
}

/// Whether the INI's value `v` is one the game's row kind `kind` takes (else the page goes by
/// the value, as for a row with no kind).
fn menu_fits(kind: &menu::Kind, v: &str) -> bool {
    match kind {
        menu::Kind::Switch => matches!(v.trim(), "0" | "1"),
        menu::Kind::Slider { .. } => v.trim().parse::<f32>().is_ok(),
        menu::Kind::List { choices } => choices.iter().any(|c| c.name == v),
    }
}

/// The control for a row of kind `kind` (the game's menu file, src/catalog.rs), drawn as the
/// page draws the other rows; the new value when it changed.
fn menu_control(ui: &mut egui::Ui, key: &str, kind: &menu::Kind, v: &str, control_w: f32) -> Option<String> {
    match kind {
        menu::Kind::Switch => {
            let mut on = v.trim() == "1";
            toggle(ui, &mut on).changed().then(|| if on { "1" } else { "0" }.to_string())
        }
        menu::Kind::Slider { min, step, steps } => {
            // A part of 0..1 whatever the file says (a hand edit, a broken write).
            let min = &if min.is_finite() { min.clamp(0.0, 1.0) } else { 0.0 };
            let mut f: f32 = v.trim().parse().unwrap_or(*min);
            // No egui steps: egui counts them from the range's start, the game from 0
            // (`Slider::fit`), so a value of the game's would move by being drawn. A value the
            // player moves is fitted as the game fits it; one drawn stays as the INI has it.
            let s = egui::Slider::new(&mut f, *min..=1.0).clamping(egui::SliderClamping::Edits);
            let s = if steps.is_empty() {
                s.custom_formatter(|x, _| format!("{:.0}%", x * 100.0)).custom_parser(|s| menu::typed_percent(s).map(f64::from))
            } else {
                let (shown, typed) = (steps.clone(), steps.clone());
                // Typed into it: a step's words (any case), else a number.
                s.custom_formatter(move |x, _| menu::Step::nearest(&shown, x as f32).unwrap_or_default().to_string())
                    .custom_parser(move |t| menu::Step::parse(&typed, t).map(f64::from))
            };
            ui.add_sized([control_w, 20.0], s).changed().then(|| part_text(game_fit(f, *min, *step)))
        }
        menu::Kind::List { choices } => {
            let shown = choices.iter().find(|c| c.name == v).map_or(v.to_string(), |c| c.label.clone());
            let mut picked = None;
            egui::ComboBox::from_id_salt(key).width(control_w - 8.0).selected_text(shown).show_ui(ui, |ui| {
                for c in choices {
                    if ui.selectable_label(c.name == v, &c.label).clicked() && c.name != v {
                        picked = Some(c.name.clone());
                    }
                }
            });
            picked
        }
    }
}

/// `v` brought into `min..=1` and onto a step of `step` from 0, to the thousandth, as the game
/// fits a slider's value (engine/nvf-play/src/settings.rs, `Slider::fit`).
fn game_fit(v: f32, min: f32, step: f32) -> f32 {
    let step = step.max(1e-3);
    let v = (v.clamp(min, 1.0) / step).round() * step;
    ((v * 1000.0).round() / 1000.0).clamp(min, 1.0)
}

/// A slider part (`0.50`) as the INI keeps it: to the thousandth, at least two places.
fn part_text(v: f32) -> String {
    let s = format!("{:.3}", v.clamp(0.0, 1.0));
    if s.ends_with('0') {
        s[..s.len() - 1].to_string()
    } else {
        s
    }
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new().fill(theme::p().card).corner_radius(theme::p().radius(6)).stroke(Stroke::new(1.0, theme::p().line)).inner_margin(Margin::same(16)).show(ui, add).inner
}

// ---- The pages ----

impl App {
    fn home_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(theme::heading_text("News"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let on = self.launcher_flag("News", true);
                if on && !matches!(self.news_state, NewsState::Loading) && ui.small_button("Refresh").clicked() {
                    self.fetch_news(ui.ctx());
                }
                let mut fetch = on;
                if ui.checkbox(&mut fetch, RichText::new("Fetch news").small()).on_hover_text("Ask nv-forever.com (and GitHub) for the news when the launcher opens").changed() {
                    self.set_launcher_key("News", if fetch { "1" } else { "0" });
                    if fetch {
                        self.fetch_news(ui.ctx());
                    } else {
                        self.news_state = NewsState::Off;
                    }
                }
                let note = match &self.news_state {
                    NewsState::Off => "news fetching is off".to_string(),
                    NewsState::Loading => "fetching…".to_string(),
                    NewsState::Shown(Source::Site) => format!("{} posts from nv-forever.com", self.news.len()),
                    NewsState::Shown(Source::Releases) => format!("{} releases from GitHub", self.news.len()),
                    NewsState::Shown(Source::Cache) => "saved posts".to_string(),
                    NewsState::Failed(_) => "offline: showing saved posts".to_string(),
                };
                let l = ui.label(RichText::new(note).small().color(theme::p().weak));
                if let NewsState::Failed(e) = &self.news_state {
                    l.on_hover_text(e);
                }
            });
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if self.news.is_empty() {
                card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("No news yet").size(20.0).color(theme::p().accent_text));
                    ui.label("Posts from nv-forever.com and the release notes show here once the launcher has fetched them.");
                });
            }
            for i in 0..self.news.len() {
                let (post, img) = &self.news[i];
                let (post, img) = (post.clone(), img.clone());
                card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if let Some(bytes) = img {
                        let w = ui.available_width();
                        ui.add(egui::Image::from_bytes(format!("bytes://news/{i}/{}", post.title), Bytes::Shared(bytes)).max_width(w).max_height(360.0).corner_radius(4));
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&post.title).font(crate::fonts::title(24.0)).color(theme::p().accent_text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let by = [post.shown_date(), post.author.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                            ui.label(RichText::new(by).small().color(theme::p().weak));
                        });
                    });
                    let open = self.expanded.contains(&i);
                    let (text, cut) = preview(&post.body, open);
                    // Room between lines and paragraphs: a bigger body size (the font's own
                    // line height grows with it) and more space between blocks.
                    ui.scope(|ui| {
                        let s = ui.style_mut();
                        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(16.0));
                        s.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(14.0));
                        s.spacing.item_spacing.y = 10.0;
                        CommonMarkViewer::new().show(ui, &mut self.md, text);
                    });
                    ui.horizontal(|ui| {
                        if cut && ui.button(if open { "Show less" } else { "Read more" }).clicked() {
                            if open {
                                self.expanded.remove(&i);
                            } else {
                                self.expanded.insert(i);
                            }
                        }
                        if let Some(url) = &post.url {
                            if ui.link("Open in the browser").clicked() {
                                launch::open_url(url);
                            }
                        }
                    });
                });
                ui.add_space(12.0);
            }
        });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(theme::heading_text("Settings"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let dirty = !self.edits.is_empty();
                if ui.add_enabled(dirty, gold_button("Save", dirty)).clicked() {
                    let r = self.save_settings();
                    self.after_write(r, Some("Settings saved: the game uses them at its next start."));
                }
                if ui.add_enabled(dirty, egui::Button::new("Undo changes")).clicked() {
                    self.edits.clear();
                }
                if dirty {
                    ui.label(RichText::new(format!("{} changed", self.edits.len())).small().color(theme::p().accent_text));
                }
            });
        });
        ui.label(
            RichText::new("The game's own settings page, kept in NVForever.ini. A row the game has not written yet shows its default once you change it in the game.")
                .small()
                .color(theme::p().weak),
        );
        ui.horizontal_wrapped(|ui| {
            for (i, t) in self.tab_labels.clone().iter().enumerate() {
                let on = self.tab == i;
                let b = egui::Button::new(RichText::new(t).strong().color(if on { theme::p().on_gold } else { theme::p().text })).fill(if on { theme::p().gold } else { Color32::TRANSPARENT }).stroke(Stroke::NONE);
                let r = ui.add(b);
                if on {
                    theme::glow(ui.painter(), r.rect);
                }
                if r.clicked() {
                    self.tab = i;
                }
            }
        });
        ui.separator();
        let tab = self.tabs.get(self.tab).cloned();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(tab) = tab {
                if tab == "Graphics" {
                    self.dlss_card(ui);
                    #[cfg(windows)]
                    self.ffx_card(ui);
                }
                // A row with no words built in (a Tweaks row before the game wrote its menu) only
                // while the INI holds it.
                let rows: Vec<Row> = self.rows.iter().filter(|r| r.tab == tab && (!r.unlisted || self.stored.contains_key(&r.key))).cloned().collect();
                let mut heading: Option<Option<String>> = None;
                // The enabled mods' overlaps, found once for the page, not once per row.
                let overlaps = self.mod_overlaps();
                for r in rows {
                    // The game's rules: hidden while the row it goes with is not on its
                    // choice, greyed (with the game's reason) while a row it needs is off.
                    // No tab the launcher shows has only hidden rows (only the game's own
                    // Controls tab can), so a tab is never left empty by them.
                    if r.shown_with.as_ref().is_some_and(|rule| !self.holds(rule)) {
                        continue;
                    }
                    // The GPU row only with two or more cards to choose between (#6636), as the
                    // game hides it (a test of the PC, not of the INI's values).
                    if r.key == nvf_settings_layout::gpu::KEY && !nvf_settings_layout::gpu::shown(&self.gpus) {
                        continue;
                    }
                    let greyed = r.needs.iter().find(|rule| !self.holds(rule)).map(|rule| rule.why.clone());
                    if let Some(colour) = crate::display::colour_of_part(&r.key) {
                        if !self.current(colour).is_some_and(|c| c.eq_ignore_ascii_case(crate::display::CUSTOM)) {
                            continue;
                        }
                    }
                    if heading.as_ref() != Some(&r.heading) {
                        if let Some(h) = &r.heading {
                            ui.add_space(8.0);
                            ui.label(RichText::new(h.to_uppercase()).small().strong().color(theme::p().gold_text));
                        }
                        heading = Some(r.heading.clone());
                    }
                    // The rows a known-crash rule of the game's may refuse (#8367, #8607): a line
                    // under the note, the row not greyed.
                    // A row an enabled mod overlaps (#8682): its line under the note too.
                    let hints: Vec<String> = self.known_crash_hint(&r.key).into_iter().chain(Self::mod_overlap_hints(&overlaps, &r.key)).collect();
                    let note = [r.note.clone()].into_iter().chain(hints).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
                    self.setting_row(ui, &r.key, &r.label, &note, r.kind.as_ref(), greyed.as_deref());
                }
            }
        });
    }

    fn backup_max_picker(&mut self, ui: &mut egui::Ui) {
        let files = self.home.as_ref().map(plugin_backups).unwrap_or_default();
        egui::ComboBox::from_id_salt("plugin-backup-max").selected_text(self.backup_max.to_string()).show_ui(ui, |ui| {
            for n in BACKUP_MAX {
                if ui.selectable_label(self.backup_max == *n, n.to_string()).clicked() && self.backup_max != *n {
                    let extra = files.len().saturating_sub(*n as usize);
                    if *n < self.backup_max && extra > 0 {
                        self.backup_cut = Some(*n);
                    } else {
                        self.set_backup_max(*n);
                    }
                }
            }
        });
    }


    /// The NVForever.ini card's `[Launcher] Exe` box.
    fn exe_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Game program").small()).on_hover_text("[Launcher] Exe. Empty uses the program beside the launcher.");
            ui.add(egui::TextEdit::singleline(&mut self.ini.exe).hint_text("beside the launcher").desired_width((ui.available_width() - 160.0).max(120.0)));
            if ui.button("Choose…").clicked() {
                if cfg!(windows) {
                    if let Some(f) = pick_file("nvforever") {
                        self.ini.exe = f.display().to_string();
                    }
                } else {
                    self.ask_path(PathBox::new("Game program", PathKind::File, PathFor::IniExe).with_text(&self.ini.exe));
                }
            }
        });
        if self.exe_in_game_folder {
            ui.label(RichText::new("This program is inside the game folder: it is the original game's, which Steam refuses to start this way. The program beside the launcher starts instead; empty the box and Save.").small().color(theme::p().bad));
        }
    }

    /// The Game folder page's NVForever.ini card: the new game's start (#4313), the `[Launcher]`
    /// keys this launcher reads, the game-written input device, the file's place, and the
    /// card's Save.
    fn ini_card(&mut self, ui: &mut egui::Ui) {
        if self.home.is_none() {
            ui.label("No home folder was found, so NVForever.ini cannot be written.");
            return;
        }
        let ttw = self.ttw_active();
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            self.start_row(ui, ttw);
            ui.checkbox(&mut self.ini.news, "Fetch news").on_hover_text("[Launcher] News. Ask nv-forever.com (and GitHub) for the news when the launcher opens.");
            ui.checkbox(&mut self.ini.close, "Close the launcher when the game starts").on_hover_text("[Launcher] CloseOnPlay.");
            self.exe_row(ui);
            let device = ini_get(&self.ini_text, "Controls", "Input Device").filter(|s| !s.is_empty()).unwrap_or_else(|| "not set".into());
            ui.label(RichText::new(format!("Input device: {device}")).small().color(theme::p().weak)).on_hover_text("[Controls] Input Device. The game writes this. It is not changed here.");
            if let Some(path) = self.ini_path() {
                ui.label(RichText::new(path.display().to_string()).small().color(theme::p().weak)).on_hover_text("The file these values are saved in. Its folder is NVFOREVER_HOME when that is set, else Documents\\My Games\\NVForever on Windows, ~/Library/Application Support/NVForever on macOS, and ~/.local/share/nvforever (or $XDG_DATA_HOME/nvforever) on Linux.");
            }
            let dirty = self.ini_form_dirty();
            ui.horizontal(|ui| {
                if ui.add_enabled(dirty, gold_button("Save", dirty)).on_hover_text("Writes the values you changed into NVForever.ini.").clicked() {
                    let ctx = ui.ctx().clone();
                    self.save_ini_form(&ctx);
                }
                ui.label(RichText::new("Other lines in the file are left as they are.").small().color(theme::p().weak));
            });
        });
    }

    /// The card's first row, the new game's start (src/start.rs, #2945, moved here from the
    /// Mods page by #4313): the TTW on/off switch (on is TTW's start, off the base game's,
    /// quest `00102037` and `FNVIntro.bik`), a "custom" tag for another mod's start, and
    /// Custom…; #3229's warning under it while it applies. The card's Save writes it.
    fn start_row(&mut self, ui: &mut egui::Ui, ttw: Option<bool>) {
        use crate::start;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("New game start").strong()).on_hover_text("For mods that start somewhere else (their install guide gives the values). TTW off is the New Vegas opening and its film. Saved to NVForever.ini's [General].");
            let mut ttw_on = self.ini.start.is_ttw();
            let label = if ttw_on { "TTW on" } else { "TTW off" };
            if ui.checkbox(&mut ttw_on, label).on_hover_text("On: quest 001FFFF8 and no intro film. Off: the base game, quest 00102037 and FNVIntro.bik. Save to keep it.").changed() {
                self.ini.start = if ttw_on { start::Fields::ttw() } else { start::Fields::original() };
            }
            if self.ini.start.is_custom() {
                ui.label(RichText::new("custom").small().color(theme::p().accent_text)).on_hover_text("Another mod's start quest or intro film, set with Custom…");
            }
            if ui.small_button("Custom…").on_hover_text("Another mod's start quest or intro film (.bik)").clicked() {
                self.start_custom = Some(self.ini.start.clone());
            }
        });
        if let Some(why) = start::ttw_missing(&self.ini.start, ttw) {
            ui.label(RichText::new(why).small().color(theme::p().bad));
        }
        self.start_custom_window(ui.ctx());
    }

    /// Whether TTW's master is on in the load order (`None`: not in it). The Mods page's list
    /// when it has been read; else `plugins.txt` as it is on disk, read without the Mods page's
    /// sync, so opening the Game folder page writes nothing (#4313).
    fn ttw_active(&mut self) -> Option<bool> {
        if self.mods.is_none() {
            if let Some(home) = &self.home {
                // Read once: no file is an empty list (TTW not in it), not a read every frame.
                let text = std::fs::read_to_string(home.plugins_file()).unwrap_or_default();
                self.mods = Some(plugins::PluginList::parse(&text));
            }
        }
        let list = self.mods.as_ref()?;
        list.entries.iter().find(|e| e.name.eq_ignore_ascii_case(crate::start::TTW_PLUGIN)).map(|e| e.active)
    }

    /// Whether a benchmark press also runs the TTW scenes: `TaleOfTwoWastelands.esm` and
    /// `Fallout3.esm` both on in the load order, the masters the engine's TTW scenes need
    /// (engine `benchmark::ttw_loaded`); read as [`App::ttw_active`] reads the list.
    fn ttw_benchmark(&mut self) -> bool {
        if self.ttw_active() != Some(true) {
            return false;
        }
        self.mods.as_ref().is_some_and(|list| list.entries.iter().any(|e| e.active && e.name.eq_ignore_ascii_case(crate::bench::FO3_MASTER)))
    }

    fn ini_form_dirty(&self) -> bool {
        self.ini.trimmed() != IniForm::read(&self.ini_text)
    }

    /// The card's Save: the changed keys over the file as it is on disk ([`IniForm::apply`]).
    fn save_ini_form(&mut self, ctx: &egui::Context) {
        let was = IniForm::read(&self.ini_text);
        let form = self.ini.trimmed();
        if let Err(e) = form.check(&was, |f| PathBuf::from(f).is_file()) {
            self.message = Some((e, true));
            return;
        }
        let r = self.write_ini(|t| form.apply(&was, &t));
        let ok = r.is_ok();
        // Changes not saved yet stay: the Settings page's, and the game folder box above on this
        // page, which the reload after a write would otherwise drop unseen.
        let pending = self.edits.clone();
        let folder = self.game_edit.clone();
        self.after_write(r, Some("NVForever.ini saved."));
        if ok {
            self.edits = pending;
            self.game_edit = folder;
        }
        // As the News card's box does: on fetches the news now, off stops showing it.
        if ok && form.news != was.news {
            if form.news {
                self.fetch_news(ctx);
            } else {
                self.news_state = NewsState::Off;
            }
        }
    }

    fn setting_row(&mut self, ui: &mut egui::Ui, key: &str, label: &str, note: &str, kind: Option<&menu::Kind>, greyed: Option<&str>) {
        let stored = self.stored.get(key).cloned();
        let value = self.edits.get(key).cloned().or_else(|| stored.clone());
        Frame::new().fill(theme::p().card).corner_radius(theme::p().radius(4)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Greyed as the game greys it: shown, its value kept, not changed here.
                if greyed.is_some() {
                    ui.disable();
                }
                let control_w = 260.0;
                // Resolution's two lists carry their names to the left: room for them.
                let column_w = if key == "resolution" { control_w + 90.0 } else { control_w };
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - column_w - 16.0).max(200.0));
                    let changed = self.edits.contains_key(key);
                    ui.label(RichText::new(if changed { format!("{label}  •") } else { label.to_string() }).strong().color(if changed { theme::p().gold } else { theme::p().text }));
                    if !note.is_empty() {
                        ui.label(RichText::new(note).small().color(theme::p().weak));
                    }
                    if let Some(why) = greyed {
                        ui.label(RichText::new(format!("Greyed out: {why}")).small().color(theme::p().weak));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if key == "reports-delete" {
                        self.reports_control(ui);
                        return;
                    }
                    let Some(v) = value else {
                        ui.label(RichText::new("game default").small().color(theme::p().weak)).on_hover_text("Not in NVForever.ini yet: change it once on the game's settings page");
                        return;
                    };
                    // Not a value: the game shows what was sent and offers "Delete them now"; the
                    // INI only ever holds "kept". The launcher shows the state (the same file).
                    if key == "reports-delete" {
                        self.reports_control(ui);
                        return;
                    }
                    if crate::display::read_only(key) {
                        ui.label(RichText::new("set in the game").small().color(theme::p().weak))
                            .on_hover_text("The game works this out from the rows below; choosing one there sets them all (a preset from the game folder's files).");
                        ui.label(RichText::new(&v).strong());
                        return;
                    }
                    let new = if key == "resolution" {
                        self.resolution_control(ui, &v, control_w)
                    } else if key == nvf_settings_layout::gpu::KEY {
                        // This PC's cards, not the game's menu file's (those of its last start).
                        self.gpu_control(ui, &v, control_w)
                    } else if let Some(kind) = kind.filter(|k| menu_fits(k, &v)) {
                        // The game's own row (its menu file) whenever the INI's value is one it
                        // takes: before the launcher's lists below, which are copies that can
                        // drift (Frame Rate Limit became a list of names in the overhaul).
                        menu_control(ui, key, kind, &v, control_w)
                    } else if let Some(choices) = self.display_choices(key) {
                        let at = crate::display::chosen(key, &choices, &v);
                        // Monitor with nothing kept: the display the game takes then (#3334).
                        let at = at.or_else(|| {
                            let m = (key == "monitor" && v.trim().is_empty()).then(|| crate::display::chosen_monitor(&self.monitors, None)).flatten()?;
                            choices.iter().position(|c| c.stored == m.name)
                        });
                        let shown = at.map_or(v.clone(), |i| choices[i].label.clone());
                        let mut picked = None;
                        egui::ComboBox::from_id_salt(key).width(control_w - 8.0).selected_text(shown).show_ui(ui, |ui| {
                            for (i, c) in choices.iter().enumerate() {
                                if ui.selectable_label(at == Some(i), &c.label).clicked() {
                                    picked = Some(c.stored.clone());
                                }
                            }
                        });
                        picked.filter(|p| at.is_none_or(|i| &choices[i].stored != p))
                    } else if let Some(&list) = self.lists.get(key) {
                        // A list row before its value's kind: an older 1/0 it took over from
                        // shows as the choice it stands for (catalog::list_value).
                        let v = catalog::list_value(key, &v);
                        let mut t = v.clone();
                        egui::ComboBox::from_id_salt(key).width(control_w - 8.0).selected_text(t.clone()).show_ui(ui, |ui| {
                            for c in list.iter() {
                                ui.selectable_value(&mut t, c.to_string(), *c);
                            }
                        });
                        (t != v).then_some(t)
                    } else {
                        match Kind::of_value(&v) {
                        Kind::Switch => {
                            let mut on = v.trim() == "1";
                            toggle(ui, &mut on).changed().then(|| if on { "1" } else { "0" }.to_string())
                        }
                        Kind::Slider => {
                            let mut f: f32 = v.trim().parse().unwrap_or(0.0);
                            let words: Option<Vec<String>> = self.words.get(key).map(|w| w.iter().map(|s| s.to_string()).collect()).or_else(|| crate::display::steps(key));
                            let s = match words {
                                Some(words) => {
                                    let n = words.len();
                                    let typed = words.clone();
                                    egui::Slider::new(&mut f, 0.0..=1.0)
                                        .step_by(1.0 / (n - 1) as f64)
                                        .custom_formatter(move |x, _| words[((x * (n - 1) as f64).round() as usize).min(n - 1)].clone())
                                        .custom_parser(move |t| word_part(&typed, t))
                                }
                                None => egui::Slider::new(&mut f, 0.0..=1.0).custom_formatter(|x, _| format!("{:.0}%", x * 100.0)).custom_parser(|s| menu::typed_percent(s).map(f64::from)),
                            };
                            ui.add_sized([control_w, 20.0], s).changed().then(|| part_text(f))
                        }
                        Kind::Text => {
                            let mut t = v.clone();
                            ui.add_sized([control_w, 22.0], egui::TextEdit::singleline(&mut t)).changed().then_some(t)
                        }
                        }
                    };
                    if let Some(n) = new {
                        // A named colour writes its three parts too: the game reads the parts
                        // after the name, and a part read makes the colour Custom. A part moved
                        // makes it Custom here as in the game.
                        if let (Some(parts), Some(rgb)) = (crate::display::colour_parts(key), crate::display::preset_rgb(&n)) {
                            for (k, c) in parts.into_iter().zip(rgb) {
                                self.set_edit(k, part_text(f32::from(c) / 255.0));
                            }
                        }
                        if let Some(colour) = crate::display::colour_of_part(key) {
                            self.set_edit(colour, crate::display::CUSTOM.to_string());
                        }
                        self.set_edit(key, n);
                    }
                });
            });
        });
        ui.add_space(2.0);
    }

    /// Change `key` to `value` on the page (no change when it is the INI's value).
    fn set_edit(&mut self, key: &str, value: String) {
        if self.stored.get(key) == Some(&value) {
            self.edits.remove(key);
        } else {
            self.edits.insert(key.to_string(), value);
        }
    }

    /// "Reports already sent": what this PC sent, and "Delete them now" (asks first).
    fn reports_control(&mut self, ui: &mut egui::Ui) {
        let sent = self.home.as_ref().is_some_and(crate::reports::any_sent);
        if self.reports_rx.is_some() {
            ui.add(egui::Spinner::new());
            ui.label(RichText::new("Deleting…").small().color(theme::p().weak));
        } else if sent {
            if ui.button("Delete them now").clicked() {
                self.reports_confirm = true;
            }
            ui.label(RichText::new("Kept on the server").small().color(theme::p().weak));
        } else {
            ui.label(RichText::new("None sent from this PC").small().color(theme::p().weak));
        }
    }

    /// The question before deleting, and the request in the background.
    fn reports_window(&mut self, ctx: &egui::Context, running: bool) {
        if let Some(r) = self.reports_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.reports_rx = None;
            self.message = Some(match r {
                Ok(d) => {
                    let mut m = format!("The server was asked to delete the reports of {} install ID(s) from this PC (it removes them within 7 days). Later reports get a new ID.", d.ids);
                    // A report not sent yet that could not be removed would still be sent (#4591).
                    if d.left > 0 {
                        let dir = self.home.as_ref().map(|h| h.reports().join("pending").display().to_string()).unwrap_or_default();
                        m.push_str(&format!(" {} report(s) not sent yet could not be deleted. Delete them by hand from {dir}.", d.left));
                    }
                    (m, d.left > 0)
                }
                Err(e) => (format!("Could not delete the reports: {e}"), true),
            });
            self.reload_ini();
        }
        if !self.reports_confirm {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("reports-delete")).frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20))).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new("Delete your reports?").size(20.0).strong().color(theme::p().accent_text));
            ui.add_space(8.0);
            ui.label("NVForever's report server is asked to delete every report this PC sent; it removes them within 7 days. Reports not sent yet are deleted here. Later reports get a new ID, not linked to these.");
            ui.add_space(4.0);
            ui.label(RichText::new("This cannot be undone.").color(theme::p().bad));
            if running {
                let first = if self.bench.is_some() { "Wait for the benchmark to finish first" } else { "Close the game first" };
                ui.label(RichText::new(format!("{first}: it holds this PC's report ID while it runs.")).small().color(theme::p().weak));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let delete = egui::Button::new(RichText::new("Delete them").strong().color(theme::p().on_bad)).fill(theme::p().bad);
                if ui.add_enabled(!running, delete).clicked() {
                    if let Some(home) = self.home.clone() {
                        let (tx, rx) = channel();
                        let c = ctx.clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(crate::reports::delete_all(&home));
                            c.request_repaint();
                        });
                        self.reports_rx = Some(rx);
                    }
                    self.reports_confirm = false;
                }
                if ui.button("Cancel").clicked() {
                    self.reports_confirm = false;
                }
            });
        });
        if modal.should_close() {
            self.reports_confirm = false;
        }
    }

    /// The DLSS card (src/dlss.rs): what DLSS needs, what this PC has, and the download.
    fn dlss_card(&mut self, ui: &mut egui::Ui) {
        use nvf_dlss_files::download;
        let running = download::current().map(|h| h.progress()).filter(|p| !p.phase.finished());
        let last = download::current().map(|h| h.progress()).filter(|p| p.phase.finished());
        if matches!(last.as_ref().map(|p| &p.phase), Some(download::Phase::Done(_))) && !self.dlss.complete() {
            self.dlss = crate::dlss::Status::read(self.exe.as_deref());
        }
        let s = self.dlss.clone();
        let need = |ui: &mut egui::Ui, ok: bool, words: String| {
            ui.horizontal(|ui| {
                // A dot, green or red (the system font has no check marks).
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.5, if ok { theme::p().good } else { theme::p().bad });
                ui.label(RichText::new(words).small());
            });
        };
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("NVIDIA DLSS").strong().size(17.0));
            ui.label(RichText::new("An optional upscaler beside FSR 3.1 (and DLSS frame generation on RTX 40 or newer). NVForever ships no NVIDIA file: the four upscaling and four frame generation files come from NVIDIA's own Streamline release, under NVIDIA's licence.").small().color(theme::p().weak));
            ui.add_space(6.0);
            let os_words = if s.windows { "Windows".to_string() } else { "Windows. The DLSS files are the Windows build, so this stays off here.".to_string() };
            need(ui, s.windows, os_words);
            let gpu = if s.gpus.is_empty() {
                if s.windows { "no graphics card named by Windows".to_string() } else { "no card named in the NVIDIA driver".to_string() }
            } else {
                s.gpus.join(", ")
            };
            need(ui, s.rtx(), format!("An NVIDIA RTX graphics card with a current driver ({gpu})"));
            need(ui, s.upscaling == nvf_dlss_files::FILES.len(), format!("Upscaling files: {} of {}", s.upscaling, nvf_dlss_files::FILES.len()));
            need(ui, s.frame_generation == nvf_dlss_files::FG_FILES.len(), format!("Frame generation files: {} of {}", s.frame_generation, nvf_dlss_files::FG_FILES.len()));
            match &s.folder {
                Ok(f) => ui.label(RichText::new(format!("In {}", f.display())).small().color(theme::p().weak)),
                Err(e) => ui.label(RichText::new(e.clone()).small().color(theme::p().bad)),
            };
            ui.add_space(6.0);
            if let Some(p) = &running {
                let (words, part) = crate::dlss::progress_words(p);
                let bar = match part {
                    Some(f) => egui::ProgressBar::new(f).text(words),
                    None => egui::ProgressBar::new(0.0).animate(true).text(words),
                };
                ui.add(bar);
                if ui.button("Cancel download").clicked() {
                    if let Some(h) = download::current() {
                        h.cancel();
                    }
                }
                ui.ctx().request_repaint_after(Duration::from_millis(200));
                return;
            }
            if let Some(p) = &last {
                let (words, _) = crate::dlss::progress_words(p);
                let ok = matches!(p.phase, download::Phase::Done(_));
                ui.label(RichText::new(words).small().color(if ok { theme::p().good } else if matches!(p.phase, download::Phase::Cancelled) { theme::p().weak } else { theme::p().bad }));
                if ok {
                    ui.label(RichText::new("Choose DLSS as the Upscaler below (or in the game's settings).").small().color(theme::p().weak));
                }
            }
            ui.horizontal_wrapped(|ui| {
                if s.windows && s.folder.is_ok() && !s.complete() && ui.add(gold_button("Download DLSS…", true)).on_hover_text("Shows NVIDIA's licence first; nothing is downloaded before you accept it.").clicked() {
                    self.dlss_licence = true;
                }
                if let Ok(f) = &s.folder {
                    if ui.button("Open dlss folder").on_hover_text("To copy the files in by hand (docs/dlss.md).").clicked() {
                        match nvf_dlss_files::create_dlss_folder(f) {
                            Ok(()) => launch::open_folder(f),
                            Err(e) => self.message = Some((format!("{}: {e}", f.display()), true)),
                        }
                    }
                }
                if ui.button("NVIDIA's release page").clicked() {
                    launch::open_url(download::RELEASE_PAGE);
                }
                if ui.button("Check again").clicked() {
                    self.dlss = crate::dlss::Status::read(self.exe.as_deref());
                }
            });
        });
        ui.add_space(4.0);
    }

    /// NVIDIA's licence before the download: I accept takes a mouse click only (as the game's
    /// dialog: no key pressed by habit accepts a licence), Cancel closes with nothing done.
    fn dlss_licence_window(&mut self, ctx: &egui::Context) {
        if !self.dlss_licence {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("dlss-licence")).frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20))).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.label(RichText::new("NVIDIA's licence").size(20.0).strong().color(theme::p().accent_text));
            ui.add_space(6.0);
            ui.label("Download DLSS fetches eight files from NVIDIA's Streamline 2.14.16 release on GitHub: the six sl.* files (MIT licence) and nvngx_dlss.dll and nvngx_dlssg.dll, under the licence below. Each file is checked against its pinned SHA-256 and NVIDIA's signatures, and nothing is written unless all pass; a file already in the dlss folder is kept.");
            ui.add_space(6.0);
            Frame::new().fill(theme::p().bg).corner_radius(theme::p().radius(4)).inner_margin(Margin::same(10)).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new(nvf_dlss_files::LICENCE).small().monospace());
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let accept = ui.add(gold_button("I accept", true)).on_hover_text("A mouse click only.");
                if accept.clicked_by(egui::PointerButton::Primary) {
                    nvf_dlss_files::download::start_into(nvf_dlss_files::download::LicenceAccepted::by_player(), None, crate::dlss::folder_for(self.exe.as_deref()));
                    self.dlss_licence = false;
                }
                if ui.button("Cancel").clicked() {
                    self.dlss_licence = false;
                }
                if ui.button("Open on GitHub").clicked() {
                    launch::open_url(nvf_dlss_files::download::RELEASE_PAGE);
                }
            });
        });
        if modal.should_close() {
            self.dlss_licence = false;
        }
    }

    #[cfg(windows)]
    fn ffx_card(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("AMD FSR SDK").strong().size(17.0));
            ui.label(RichText::new("Optional FSR 4 upscaling on supported hardware with Vulkan. Use FSR 3.1 as the Upscaler and Game folder as the FSR library.").small().color(theme::p().weak));
            if self.ffx_rx.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Downloading and verifying the AMD files…");
                });
            } else {
                let available = self.default_network && self.exe.is_some();
                let hint = if !self.default_network {
                    "Disabled by --no-default-network."
                } else if self.exe.is_none() {
                    "Choose the NVForever executable in the Game tab first."
                } else {
                    "Review AMD's licence and confirm the download."
                };
                if ui.add_enabled(available, gold_button("Download AMD FSR SDK…", available)).on_disabled_hover_text(hint).on_hover_text(hint).clicked() {
                    self.ffx_licence = true;
                }
            }
        });
        ui.add_space(4.0);
    }

    #[cfg(windows)]
    fn ffx_licence_window(&mut self, ctx: &egui::Context) {
        use nvf_dlss_files::ffx;
        if !self.ffx_licence || !self.default_network || self.ffx_rx.is_some() {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("ffx-licence")).frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20))).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.label(RichText::new("AMD FSR SDK 2.4.0").size(20.0).strong().color(theme::p().accent_text));
            ui.add_space(6.0);
            ui.label("Download two Vulkan upscaling DLLs (about 35 MiB) from AMD's official GitHub repository. NVForever checks their SHA-256 hashes and AMD signatures before installing them in the ffx folder beside the selected NVForever executable.");
            ui.add_space(6.0);
            Frame::new().fill(theme::p().bg).corner_radius(theme::p().radius(4)).inner_margin(Margin::same(10)).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new(ffx::LICENCE).small().monospace());
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(gold_button("Accept and download", true)).clicked_by(egui::PointerButton::Primary) {
                    self.ffx_licence = false;
                    let result = self.exe.as_ref().ok_or_else(|| "Choose the NVForever executable first.".to_string()).and_then(|exe| {
                        let exe = std::path::absolute(exe).map_err(|e| e.to_string())?;
                        let dir = exe.parent().ok_or("The executable has no program folder.")?;
                        guard_write(&dir.join(ffx::FOLDER_NAME), self.game().as_ref()).map_err(|e| e.to_string())?;
                        Ok(dir.to_path_buf())
                    });
                    match result {
                        Ok(dir) => {
                            let (tx, rx) = channel();
                            let ctx = ctx.clone();
                            std::thread::spawn(move || {
                                let _ = tx.send(ffx::download(ffx::LicenceAccepted::by_player(), &dir));
                                ctx.request_repaint();
                            });
                            self.ffx_rx = Some(rx);
                        }
                        Err(why) => self.message = Some((why, true)),
                    }
                }
                if ui.button("Cancel").clicked() {
                    self.ffx_licence = false;
                }
                ui.hyperlink_to("Open on GitHub", ffx::LICENCE_URL);
            });
        });
        if modal.should_close() {
            self.ffx_licence = false;
        }
    }

    #[cfg(windows)]
    fn poll_ffx(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.ffx_rx else { return };
        self.message = Some(match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => ("The AMD FSR SDK download stopped.".into(), true),
            Ok(Err(why)) => (format!("The AMD FSR SDK download failed. {why}"), true),
            Ok(Ok(())) => ("AMD FSR SDK verified and installed. Restart NVForever if it is already running.".into(), false),
        });
        self.ffx_rx = None;
    }

    /// The value of `key` as the page shows it now: an unsaved change, else the INI's.
    /// The known-crash hint for row `key` (nvf_settings_layout `known_crash::hint_for`): one of the
    /// four ray-traced rows (#8367) or Blend meshes into ground (#8607), on a Windows build not
    /// under Wine, the player's key not on, and the card the game will use one its rule may name.
    fn known_crash_hint(&self, key: &str) -> Option<String> {
        use nvf_settings_layout::known_crash;
        let key_on = self.current(known_crash::KEY).as_deref().and_then(nvf_settings_layout::parse_switch) == Some(true);
        let choice = self.current(nvf_settings_layout::gpu::KEY).unwrap_or_default();
        known_crash::hint_for(key, cfg!(windows), self.under_wine, key_on, &self.gpus, &choice)
    }

    fn current(&self, key: &str) -> Option<String> {
        self.edits.get(key).or_else(|| self.stored.get(key)).cloned()
    }

    /// The enabled plugins that overlap one of NVForever's own features while it is on
    /// (nvf_settings_layout `mod_overlap`, #8682), from the plugin list and the values on the
    /// Settings page now ([`Self::row_on`]).
    fn mod_overlaps(&self) -> Vec<nvf_settings_layout::mod_overlap::Found> {
        let Some(list) = &self.mods else { return Vec::new() };
        nvf_settings_layout::mod_overlap::find(list.entries.iter().filter(|e| e.active).map(|e| e.name.as_str()), |key| self.row_on(key))
    }

    /// The lines under row `key` for the overlaps found on it (`overlaps`: [`Self::mod_overlaps`]).
    fn mod_overlap_hints(overlaps: &[nvf_settings_layout::mod_overlap::Found], key: &str) -> Vec<String> {
        overlaps.iter().filter(|f| f.rows_on.contains(&key)).map(|f| f.row_hint()).collect()
    }

    /// Whether switch `key` is on as the page stands: its value now, else the game's default
    /// for it (its menu file). Not known: on, so an overlap is shown rather than missed (a
    /// line of advice, nothing is changed).
    fn row_on(&self, key: &str) -> bool {
        let default = || self.rows.iter().find(|r| r.key == key).and_then(|r| r.default.clone());
        self.current(key).or_else(default).as_deref().and_then(nvf_settings_layout::parse_switch).unwrap_or(true)
    }

    /// Whether the game's rule `rule` holds for the values on the page now (the INI's, or the
    /// changes not saved yet): its row on, or on one of its choices. As the game: a switch on,
    /// a list past its first choice; the input device from `[Controls]`. A parent the INI does
    /// not hold yet is the game's default for it (its menu file); with none known, the rule
    /// holds: the launcher neither greys nor hides a row on a guess the game may not share.
    fn holds(&self, rule: &menu::Rule) -> bool {
        let parent = self.rows.iter().find(|r| r.key == rule.parent);
        let value = if rule.parent == nvf_settings_layout::DEVICE_ROW {
            ini_get(&self.ini_text, "Controls", "Input Device").unwrap_or_default()
        } else {
            match self.current(&rule.parent).or_else(|| parent.and_then(|r| r.default.clone())) {
                Some(v) => v,
                None => return true,
            }
        };
        let kind = parent.and_then(|r| r.kind.as_ref());
        // The choice's name: the INI keeps some lists by another word (frame generation
        // `dlss`), which the launcher's own list names.
        let name = match kind {
            Some(menu::Kind::List { choices }) if choices.iter().any(|c| c.name == value) => value.clone(),
            _ => self.display_choices(&rule.parent).and_then(|l| l.into_iter().find(|c| c.stored == value)).map_or(value.clone(), |c| c.label),
        };
        rule_holds(rule, kind, value.trim(), name.trim())
    }

    /// The list for a Display row the game keeps as a choice (src/display.rs); `None` for
    /// the other rows, and for Monitor when the displays could not be asked.
    fn display_choices(&self, key: &str) -> Option<Vec<crate::display::Choice>> {
        use crate::display;
        match key {
            "monitor" if !self.monitors.is_empty() => Some(display::monitor_choices(&self.monitors)),
            "language" => Some(self.languages.clone()),
            k => display::common_choices(k),
        }
    }

    /// GPU (#6636): Auto, then this PC's cards (src/gpu.rs); a saved card that is not here is
    /// shown by its name, as the game then starts on Auto. The new value when it changed.
    fn gpu_control(&self, ui: &mut egui::Ui, v: &str, control_w: f32) -> Option<String> {
        let choices = crate::gpu::choices(&self.gpus);
        let at = crate::gpu::chosen(&self.gpus, v);
        let shown = at.map_or_else(|| crate::gpu::missing_label(v), |i| choices[i].label.clone());
        let mut picked = None;
        egui::ComboBox::from_id_salt(nvf_settings_layout::gpu::KEY).width(control_w - 8.0).selected_text(shown).show_ui(ui, |ui| {
            for (i, c) in choices.iter().enumerate() {
                if ui.selectable_label(at == Some(i), &c.label).clicked() {
                    picked = Some(c.stored.clone());
                }
            }
        });
        picked.filter(|p| at.is_none_or(|i| &choices[i].stored != p))
    }

    /// Resolution: the window's size and full screen's, as two lists (the INI keeps both in
    /// one value). The sizes are those of the display chosen on the Monitor row.
    fn resolution_control(&mut self, ui: &mut egui::Ui, v: &str, width: f32) -> Option<String> {
        use crate::display;
        let (window, full) = display::split_resolution(v);
        let monitor_value = self.current("monitor");
        let m = display::chosen_monitor(&self.monitors, monitor_value.as_deref());
        let mut out = None;
        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Max), |ui| {
            for (name, now, choices, is_window) in [("Window", &window, display::window_choices(m, &window), true), ("Full screen", &full, display::full_choices(m, &full), false)] {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let at = display::chosen("resolution", &choices, now);
                        let shown = at.map_or(now.clone(), |i| choices[i].label.clone());
                        egui::ComboBox::from_id_salt(("resolution", name)).width(width - 8.0).selected_text(shown).show_ui(ui, |ui| {
                            for (i, c) in choices.iter().enumerate() {
                                if ui.selectable_label(at == Some(i), &c.label).clicked() && at != Some(i) {
                                    out = Some(if is_window { display::join_resolution(&c.stored, &full) } else { display::join_resolution(&window, &c.stored) });
                                }
                            }
                        });
                        ui.label(RichText::new(name).small().color(theme::p().weak));
                    });
                });
            }
        });
        out
    }

    fn load_mods(&mut self) {
        self.mods_dirty = false;
        self.mod_drag = None;
        let Some(home) = self.home.clone() else { return };
        if let Some(game) = self.game() {
            match plugins::sync(&home, &game) {
                Ok(synced) => {
                    self.mods_present = synced.present.into_iter().map(|s| s.to_ascii_lowercase()).collect();
                }
                Err(e) => {
                    self.message = Some((e.to_string(), true));
                    self.mods_present.clear();
                }
            }
        } else {
            self.mods_present.clear();
        }
        self.mods = std::fs::read_to_string(home.plugins_file()).ok().map(|t| plugins::PluginList::parse(&t));
        self.mod_rows = load_mod_rows(&home);
        let known: HashSet<String> = self.mod_rows.iter().map(|r| r.name.clone()).collect();
        self.mod_selected.retain_known(&known);
        let listed = std::fs::read_to_string(home.root.join("mod-order.txt")).unwrap_or_default();
        for name in Self::left_out_folders(&home.mods(), &listed, &self.not_mods_logged) {
            if self.not_mods_logged.insert(name.to_ascii_lowercase()) {
                self.log_mod(&format!("left {name} out of the mod list: a folder the game writes or an asset folder, not a mod"));
            }
        }
        self.mod_tags = std::fs::read_to_string(home.root.join(MOD_TAGS)).ok().map(|text| fnv_install::mod_tags::read_tags(&text)).unwrap_or_default();
        self.tools = std::fs::read_to_string(home.root.join(TOOLS)).ok().map(|text| tools::read_tools(&text)).unwrap_or_default();
        self.tool_acks = std::fs::read_to_string(home.root.join(TOOL_ACKS)).ok().map(|text| tools::read_acks(&text)).unwrap_or_default();
        self.refresh_plugin_notes();
        self.drop_gone_plugins();
        self.keep_data_plugins();
        self.drop_inactive_mod_plugins();
        self.saved_lists = self.lists_text();
    }

    /// The `mod-order.txt` lines (`listed`) left out of the mod list as not a mod
    /// (`not_a_mod_folder`) whose folder is in `mods`, skipping names already in `logged`
    /// (lower case). Names match folders ignoring ASCII case, as the layer logic in
    /// `mod_content_layers` does; a plain path join would miss `+Config` for a real `config`
    /// folder on Linux. The mods folder is read once, and only when a line is left to check.
    fn left_out_folders(mods: &Path, listed: &str, logged: &HashSet<String>) -> Vec<String> {
        let candidates: Vec<String> = fnv_install::mod_order::read_mod_order(listed)
            .into_iter()
            .filter(|row| !row.separator && fnv_install::plugins::not_a_mod_folder(&row.name) && !logged.contains(&row.name.to_ascii_lowercase()))
            .map(|row| row.name)
            .collect();
        if candidates.is_empty() {
            return candidates;
        }
        let folders: HashSet<String> = std::fs::read_dir(mods)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().to_str().map(str::to_ascii_lowercase))
            .collect();
        candidates.into_iter().filter(|name| folders.contains(&name.to_ascii_lowercase())).collect()
    }

    fn enter_mods(&mut self) {
        self.warning.enter(self.open_dialogs());
        self.load_mods();
        let gone = self.refresh_profile_list();
        self.refresh_owned_profiles();
        if let Some(name) = gone {
            self.message = Some((format!("Profile {name} is gone, so no profile is open."), false));
        }
        if !self.profile_restored {
            self.profile_restored = true;
            self.restore_remembered_profile();
        }
    }

    fn page_unsaved(&self) -> bool {
        self.mods_dirty || (!self.saved_lists.is_empty() && self.lists_text() != self.saved_lists)
    }

    /// Writes the mod list and the load order without a profile and without the Save button.
    /// The home's `plugins.txt` and `mod-order.txt` are the default. An open profile is updated
    /// too, and still overrides that default the next time it is opened.
    fn remember_lists(&mut self) {
        if !self.page_unsaved() || self.mods.is_none() {
            return;
        }
        if let Err(e) = self.save_mods() {
            if self.message.as_ref().map(|(m, _)| m != &e).unwrap_or(true) {
                self.message = Some((e, true));
            }
            return;
        }
        if let Some(dir) = self.picked_profile_dir() {
            if self.profile_owned(&dir) {
                let _ = Self::write_profile_lists(&dir, &self.mod_rows, self.mods.as_ref());
            }
        }
        self.mods_dirty = false;
        self.saved_lists = self.lists_text();
    }

    fn restore_remembered_profile(&mut self) {
        let Some(home) = self.home.clone() else { return };
        let Some(name) = ini_get(&self.ini_text, LAUNCHER, "Profile").filter(|s| !s.is_empty()) else { return };
        let parent = home.root.join("profiles");
        self.profile_choices = Self::profile_folders(&parent);
        if !self.profile_choices.iter().any(|(n, _)| n == &name) {
            return;
        }
        self.profile_pick = Some(name.clone());
        self.profile_name = name;
        self.load_chosen_profile();
    }

    /// Plugins that belong only to mods that are off stay in the load order, unticked
    /// ([`only_in_off_folders`]). Runs right after `refresh_plugin_notes`, so `plugin_folders`
    /// holds the folders that are on now.
    fn drop_inactive_mod_plugins(&mut self) {
        let off: HashSet<String> = self.mod_rows.iter().filter(|r| !r.on && !r.separator).map(|r| r.name.clone()).collect();
        if off.is_empty() {
            return;
        }
        let mods = self.home.as_ref().map(|h| h.mods());
        let game = self.game();
        let elsewhere = |plugin: &str| {
            mods.as_ref().and_then(|m| fnv_install::child_ci(m, plugin)).is_some_and(|p| p.is_file()) || game.as_ref().is_some_and(|g| g.data_file(plugin).is_some())
        };
        let owned = only_in_off_folders(&self.plugin_home, &off, &self.plugin_folders, elsewhere);
        let Some(list) = self.mods.as_mut() else { return };
        for entry in &mut list.entries {
            if entry.name.eq_ignore_ascii_case("FalloutNV.esm") {
                continue;
            }
            if owned.contains(&entry.name.to_ascii_lowercase()) {
                entry.active = false;
            }
        }
    }

    /// A folder that is off does not turn off a plugin already in the game Data folder.
    fn keep_data_plugins(&mut self) {
        let Some(game) = self.game() else { return };
        let off: HashSet<String> = self.mod_rows.iter().filter(|r| !r.on).map(|r| r.name.clone()).collect();
        if off.is_empty() {
            return;
        }
        let owned: Vec<String> = self.plugin_home.iter().filter(|(_, folder)| off.contains(*folder)).map(|(plugin, _)| plugin.clone()).collect();
        let Some(list) = self.mods.as_mut() else { return };
        let mut changed = false;
        for entry in &mut list.entries {
            let key = entry.name.to_ascii_lowercase();
            if entry.active || !owned.iter().any(|n| n == &key) {
                continue;
            }
            if game.data_file(&entry.name).is_some() {
                entry.active = true;
                changed = true;
            }
        }
        if changed {
            self.mods_dirty = true;
            self.message = Some(("Plugins already in the game Data folder were left on. Save to keep that.".into(), false));
        }
    }

    /// A plugin whose file is not in Data and not under the mods folder is taken off
    /// the list. FalloutNV.esm stays. An empty scan removes nothing.
    fn drop_gone_plugins(&mut self) {
        let unread = self.home.as_ref().is_some_and(|home| home.mods().exists() && crate::modlist::mod_folders(&home.mods()).is_none());
        if self.mods_present.is_empty() || unread {
            return;
        }
        let Some(list) = self.mods.as_mut() else { return };
        let before = list.entries.len();
        list.entries.retain(|e| {
            let key = e.name.to_ascii_lowercase();
            key == "falloutnv.esm" || self.mods_present.contains(&key) || self.kept_plugins.contains(&key) || self.plugin_home.contains_key(&key)
        });
        let gone = before - list.entries.len();
        if gone > 0 {
            self.mods_dirty = true;
            self.message = Some((format!("Removed {gone} plugins whose files are gone. Save to keep that."), false));
        }
    }

    fn refresh_plugin_notes(&mut self) {
        let Some(home) = self.home.clone() else {
            self.apply_scan(scan::Scan::default());
            return;
        };
        let found = scan::scan(&home, self.game().as_ref(), &self.scan_names(), false);
        self.apply_scan(found);
    }

    fn recompute_clashes(&mut self) {
        let rows: Vec<(String, bool)> = self.mod_rows.iter().map(|r| (r.name.clone(), r.on)).collect();
        self.clashes = clash_notes(&rows, &self.folder_files);
    }

    /// What the plugin files of the check come from: the folder scan and the mod folders'
    /// order and on/off.
    fn master_files_fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.notes_gen.hash(&mut h);
        for r in &self.mod_rows {
            r.name.hash(&mut h);
            (r.on, r.separator).hash(&mut h);
        }
        h.finish()
    }

    /// What the checks are made from: the plugin files' fingerprint, then the load order and
    /// each plugin's on/off.
    fn master_fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.master_files_fingerprint().hash(&mut h);
        for e in self.mods.iter().flat_map(|l| l.entries.iter()) {
            e.name.to_ascii_lowercase().hash(&mut h);
            e.active.hash(&mut h);
        }
        h.finish()
    }

    /// Makes the master checks again when the order, an on/off or the folders changed.
    /// The master check for a start made before the Mods page was opened this run (its rows
    /// and folder scan are still empty): the same check over the mod list, the load order and
    /// the folders as they are on disk. Reads files and writes nothing.
    fn master_checks_from_disk(&mut self) {
        let Some(home) = self.home.clone() else { return };
        let rows = load_mod_rows(&home);
        let data = self.game().map(|g| data_plugin_files(&g.data)).unwrap_or_default();
        let mods = home.mods();
        let files = master_sources(Some(&mods), &rows, &data);
        let masters: HashMap<String, plugins::Masters> = files.iter().map(|(key, path)| (key.clone(), plugins::read_masters(path))).collect();
        if self.mods.is_none() {
            let text = std::fs::read_to_string(home.plugins_file()).unwrap_or_default();
            self.mods = Some(plugins::PluginList::parse(&text));
        }
        let order: Vec<(String, bool)> = self.mods.iter().flat_map(|l| l.entries.iter()).map(|e| (e.name.clone(), e.active)).collect();
        let present: HashSet<String> = files.into_keys().collect();
        self.master_checks = crate::modlist::check_masters(&order, &present, &masters);
        // The Mods page works the check out again from its own scan once it is opened.
        self.master_key = None;
    }

    fn ensure_master_checks(&mut self) {
        let key = self.master_fingerprint();
        if self.master_key == Some(key) {
            return;
        }
        self.master_key = Some(key);
        // The files a master can come from are the ones the game opens: the mod folders that
        // are on, highest first, then one left loose at the top of the mods folder, then Data.
        // The game's own lookup gives them (`plugins::layered_plugin_files`), from this page's
        // rows, which Play saves before it starts the game.
        // Walked again only when the folders or the scan changed, not for a plugin moved.
        let files_key = self.master_files_fingerprint();
        if self.master_files_key != Some(files_key) {
            self.master_files_key = Some(files_key);
            let mods = self.home.as_ref().map(|h| h.mods());
            let files = master_sources(mods.as_deref(), &self.mod_rows, &self.data_plugins);
            self.plugin_files = files.keys().cloned().collect();
            self.plugin_masters = files.into_iter().map(|(key, path)| (key, self.master_cache.entry(path.clone()).or_insert_with(|| plugins::read_masters(&path)).clone())).collect();
        }
        let order: Vec<(String, bool)> = self.mods.iter().flat_map(|l| l.entries.iter()).map(|e| (e.name.clone(), e.active)).collect();
        self.master_checks = crate::modlist::check_masters(&order, &self.plugin_files, &self.plugin_masters);
    }

    /// Where the game reads plugin `key` (lower case) from. `in_data`: the game's `Data` has it.
    fn plugin_origin(&self, key: &str, in_data: bool) -> Option<Origin> {
        origin_of(key, &self.origins, in_data)
    }

    /// Open the folder an origin names with the system's file browser. Writes nothing.
    fn open_origin(&mut self, origin: &Origin) {
        let dir = match origin {
            Origin::Mod(name) | Origin::Off(name) => Self::one_name(name).ok().and_then(|_| self.home.as_ref().map(|h| h.mods().join(name))),
            Origin::ModsFolder => self.home.as_ref().map(|h| h.mods()),
            Origin::Data => self.game().map(|g| g.data),
        };
        match dir {
            Some(dir) if dir.is_dir() => launch::open_folder(&dir),
            _ => self.message = Some(("That folder was not opened.".into(), true)),
        }
    }

    fn mods_page(&mut self, ui: &mut egui::Ui) {
        // While an install runs, the strip shows it and the rest of the page waits.
        self.install_strip(ui);
        let busy = self.install_running();
        ui.add_enabled_ui(!busy, |ui| self.mods_page_body(ui));
    }

    /// The strip above the Mods page while an install runs off the UI thread: what it is, how far
    /// (a bar), and Stop.
    fn install_strip(&mut self, ui: &mut egui::Ui) {
        let Some(job) = &self.install_job else { return };
        let p = &job.progress;
        let stopping = p.stop.load(Ordering::Relaxed);
        let phase = p.phase.load(Ordering::Relaxed);
        let doing = if stopping {
            "Stopping…"
        } else {
            match phase {
                crate::fomod::PHASE_INNER => "Unpacking the archive inside",
                crate::fomod::PHASE_COPY => "Copying into the mods folder",
                _ => "Unpacking",
            }
        };
        let done = p.done.load(Ordering::Relaxed);
        let total = p.total.load(Ordering::Relaxed);
        let file = if phase == crate::fomod::PHASE_COPY { p.file.lock().map(|f| f.clone()).unwrap_or_default() } else { String::new() };
        let mut stop = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Installing {}", job.label)).strong());
            ui.label(RichText::new(doing).small().color(theme::p().weak));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!stopping, egui::Button::new("Stop")).on_hover_text("Ends the install. What it copied so far is removed, and a mod it was replacing is put back.").clicked() {
                    stop = true;
                }
            });
        });
        let bar = if total > 0 {
            let fraction = (done.min(total) as f64 / total as f64) as f32;
            egui::ProgressBar::new(fraction).text(format!("{} of {}", byte_size(done.min(total)), byte_size(total)))
        } else if done > 0 {
            egui::ProgressBar::new(0.0).animate(true).text(format!("{} so far", byte_size(done)))
        } else {
            egui::ProgressBar::new(0.0).animate(true)
        };
        ui.add(bar.desired_width(ui.available_width()));
        if !file.is_empty() {
            ui.add(egui::Label::new(RichText::new(file).small().color(theme::p().weak)).truncate());
        }
        ui.separator();
        if stop {
            p.stop.store(true, Ordering::Relaxed);
        }
    }

    fn mods_page_body(&mut self, ui: &mut egui::Ui) {
        // From the last folder scan and the rows as they are now: no file is read here.
        self.origins = plugin_origins(&self.mod_rows, &self.row_plugins, &self.loose_plugins);
        if ui.is_enabled() && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            self.find_focus = true;
        }
        self.mods_toolbar(ui);
        self.install_warn_row(ui);
        self.mod_overlap_row(ui);
        self.root_ask_row(ui);
        self.mod_note_row(ui);
        self.mod_tags_row(ui);
        ui.separator();
        let buttons_h = 32.0;
        let list_h = (ui.available_height() - buttons_h - ui.spacing().item_spacing.y).max(48.0);
        let full_w = ui.available_width();
        let handle_w = 8.0;
        ui.allocate_ui_with_layout(Vec2::new(full_w, list_h), Layout::left_to_right(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let total = (full_w - handle_w).max(1.0);
            let left_w = split_width(total, self.mods_split);
            ui.allocate_ui_with_layout(Vec2::new(left_w, list_h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.x = 8.0;
                self.mod_column(ui);
            });
            self.split_handle(ui, Vec2::new(handle_w, list_h), total);
            let right_w = ui.available_width().max(1.0);
            ui.allocate_ui_with_layout(Vec2::new(right_w, list_h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(right_w);
                ui.spacing_mut().item_spacing.x = 8.0;
                self.right_tabs(ui);
            });
        });
        self.mods_buttons(ui, buttons_h);
    }

    /// The line above the lists: the page's name and hint, then the profile switch, Save,
    /// Apply, Refresh and a menu.
    fn mods_toolbar(&mut self, ui: &mut egui::Ui) {
        let help = "Drag a row to change priority: a lower mod wins a file both have. Right-click a mod or a plugin. Drop a folder or an archive on the list to install it. Apply saves the lists. Nothing is copied into Data.";
        let unsaved = self.page_unsaved();
        let heading = match &self.profile_pick {
            Some(name) if unsaved => format!("Mods — {name} *"),
            Some(name) => format!("Mods — {name}"),
            None if unsaved => "Mods *".into(),
            None => "Mods".into(),
        };
        let running = self.running();
        let mut switch_to: Option<String> = None;
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(theme::heading_text(&heading)).heading()).truncate()).on_hover_text(help);
            ui.add(egui::Label::new(RichText::new("drag to reorder; lower mods win a shared file").small().color(theme::p().weak)).truncate()).on_hover_text(help);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button("…", |ui| {
                    if let Some(h) = &self.home {
                        if ui.button("Open mods folder").clicked() {
                            let _ = std::fs::create_dir_all(h.mods());
                            launch::open_folder(&h.mods());
                            ui.close();
                        }
                    }
                    if ui.button("Profiles…").on_hover_text("Add, load, duplicate, rename or delete a profile: opens the Profile tab.").clicked() {
                        self.right_tab = TAB_PROFILE;
                        ui.close();
                    }
                })
                .response
                .on_hover_text("More");
                if ui.button("Refresh").on_hover_text("Picks up new mod folders (they start off), their plugins and the profiles. The order is left as it is.").clicked() {
                    self.rescan_mods();
                }
                if let Some(job) = self.keep_jobs.first() {
                    let more = if self.keep_jobs.len() > 1 { format!(" (+{} more)", self.keep_jobs.len() - 1) } else { String::new() };
                    let words = format!("Keeping {} in Downloads… {:.0}%{more}", job.name(), job.fraction() * 100.0);
                    if ui.add(egui::Label::new(RichText::new(words).small().color(theme::p().weak)).truncate().sense(Sense::click())).on_hover_text("A copy of the installed archive, so it can be installed again. Click to open the Downloads tab.").clicked() {
                        self.right_tab = TAB_LIBRARY;
                    }
                }
                if self.apply_ask {
                    if ui.button("Cancel").clicked() {
                        self.apply_ask = false;
                    }
                    if ui.add_enabled(!running, egui::Button::new("Apply")).on_hover_text("Nothing is linked into Data.").clicked() {
                        self.apply_ask = false;
                        match self.apply_mods() {
                            Ok(()) => self.message = Some(("Mod list and load order saved. Nothing was copied into Data.".into(), false)),
                            Err(e) => self.message = Some((e, true)),
                        }
                    }
                } else if ui.add_enabled(!running, egui::Button::new("Apply")).on_hover_text("Saves the mod list and the load order. Does not copy or link files into Data.").clicked() {
                    self.apply_ask = true;
                }
                if ui.add_enabled(unsaved, gold_button("Save", unsaved)).on_hover_text("Writes the open profile's mod list and load order. With no profile open, writes the launcher's own lists. Nothing is copied into Data.").clicked() {
                    self.save_open_profile();
                }
                let shown = self.profile_pick.clone().unwrap_or_else(|| if self.profile_choices.is_empty() { "no profiles".into() } else { "choose a profile".into() });
                egui::ComboBox::from_id_salt("profile-switch")
                    .width(180.0)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for (name, _) in &self.profile_choices {
                            if ui.selectable_label(self.profile_pick.as_deref() == Some(name.as_str()), name).clicked() {
                                switch_to = Some(name.clone());
                            }
                        }
                    })
                    .response
                    .on_hover_text("Switch profile: puts its mod list and load order on the page. The Profile tab has the rest.");
            });
        });
        if let Some(name) = switch_to {
            self.profile_pick = Some(name.clone());
            self.profile_name = name;
            self.profile_delete_ask = false;
            self.load_chosen_profile();
        }
    }

    /// The bar between the mod list and the tabs. Dragging it moves the split; a double-click
    /// puts it back. The share is kept in `[Launcher] ModsSplit` when the drag ends.
    fn split_handle(&mut self, ui: &mut egui::Ui, size: Vec2, total: f32) {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        let c = if resp.hovered() || resp.dragged() { theme::p().gold } else { theme::p().line };
        ui.painter().line_segment([egui::pos2(rect.center().x, rect.top()), egui::pos2(rect.center().x, rect.bottom())], Stroke::new(1.0, c));
        if resp.dragged() {
            self.mods_split = (self.mods_split + resp.drag_delta().x / total.max(1.0)).clamp(MODS_SPLIT_MIN, MODS_SPLIT_MAX);
        }
        if resp.double_clicked() {
            self.mods_split = MODS_SPLIT_DEFAULT;
            self.set_launcher_key("ModsSplit", &format!("{:.0}", MODS_SPLIT_DEFAULT * 100.0));
        } else if resp.drag_stopped() {
            self.set_launcher_key("ModsSplit", &format!("{:.0}", self.mods_split * 100.0));
        }
    }

    /// The tabs on the right of the Mods page.
    fn right_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for &(id, label, tip) in MOD_TABS {
                if ui.selectable_label(self.right_tab == id, label).on_hover_text(tip).clicked() {
                    self.right_tab = id;
                    if id == TAB_LOG {
                        self.mod_log = None;
                    }
                    if id == TAB_OVERWRITE {
                        self.overwrite_list = None;
                    }
                    if id == TAB_LIBRARY {
                        self.downloads_list = None;
                        self.library_remove = None;
                    }
                }
            }
        });
        ui.separator();
        match self.right_tab {
            TAB_CONFLICTS => self.conflicts_tab(ui),
            TAB_SAVES => self.saves_tab(ui),
            TAB_LOG => self.log_tab(ui),
            TAB_OVERWRITE => self.overwrite_tab(ui),
            TAB_TOOLS => self.tools_tab(ui),
            TAB_LIBRARY => self.library_tab(ui),
            TAB_PROFILE => {
                egui::ScrollArea::vertical().id_salt("profile-tab").auto_shrink([false, false]).show(ui, |ui| self.profile_row(ui));
            }
            TAB_FAQ => coming_tab(ui, "Short answers about the mod list, load order and installs."),
            TAB_RESOURCES => coming_tab(ui, "Links to guides and tools for New Vegas mods."),
            _ => self.plugin_column(ui),
        }
    }

    /// Which mod wins each loose file both it and another enabled mod have. A lower mod wins.
    fn conflicts_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Winner").small().color(theme::p().winner));
            ui.label(RichText::new("beats").small().color(theme::p().weak)).on_hover_text("A lower mod in the list wins a loose file it shares with a higher one. Expand a line for the files.");
            ui.label(RichText::new("losers").small().color(theme::p().loser));
            ui.checkbox(&mut self.conflicts_selected_only, "Selected mods only").on_hover_text("Only the mods selected in the list (Ctrl-click adds one, Shift-click picks a range).");
        });
        let order: Vec<&str> = self.mod_rows.iter().map(|r| r.name.as_str()).collect();
        let place = |m: &str| order.iter().position(|n| *n == m).unwrap_or(usize::MAX);
        let mut winners: Vec<&String> = self.clashes.iter().filter(|(_, notes)| notes.iter().any(|n| n.wins)).map(|(name, _)| name).collect();
        winners.sort_by_key(|m| place(m));
        let only: Option<HashSet<String>> = self.conflicts_selected_only.then(|| {
            self.mod_selected.selected.clone()
        });
        let mut copied: Option<String> = None;
        egui::ScrollArea::both().id_salt("conflict-rows").auto_shrink([false, false]).show(ui, |ui| {
            let mut shown = 0usize;
            for winner in winners {
                let notes = &self.clashes[winner];
                let losers: Vec<&Clash> = {
                    let mut l: Vec<_> = notes.iter().filter(|n| n.wins).collect();
                    l.sort_by_key(|n| place(&n.other));
                    l
                };
                if let Some(only) = &only {
                    if !only.contains(winner) && !losers.iter().any(|n| only.contains(&n.other)) {
                        continue;
                    }
                }
                shown += 1;
                let names: Vec<&str> = losers.iter().map(|n| n.other.as_str()).collect();
                let files: usize = losers.iter().flat_map(|n| n.files.iter()).collect::<HashSet<_>>().len();
                let title = RichText::new(format!("{winner}  beats  {}", names.join(", "))).color(theme::p().winner);
                let head = egui::CollapsingHeader::new(title).id_salt(("conflict", winner)).show(ui, |ui| {
                    for n in &losers {
                        for f in &n.files {
                            ui.label(RichText::new(format!("{f}  (also in {})", n.other)).small().color(theme::p().weak));
                        }
                    }
                });
                head.header_response.on_hover_text(format!("{files} shared files. The copies in {} are not used.", names.join(", "))).context_menu(|ui| {
                    if ui.button("Copy file paths").clicked() {
                        let paths: Vec<String> = losers.iter().flat_map(|n| n.files.iter().cloned()).collect();
                        copied = Some(paths.join("\n"));
                        ui.close();
                    }
                });
            }
            if shown == 0 {
                ui.label(RichText::new("No conflicts between enabled mods.").small().color(theme::p().weak));
            }
        });
        if let Some(text) = copied {
            ui.ctx().copy_text(text);
        }
    }

    /// The mod manager's log (`mods.log` in the logs folder), newest last.
    fn log_tab(&mut self, ui: &mut egui::Ui) {
        if self.mod_log.is_none() {
            let text = self.home.as_ref().and_then(|h| std::fs::read_to_string(h.logs().join("mods.log")).ok()).unwrap_or_default();
            self.mod_log = Some(log_tail(&text, LOG_LINES));
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Mod manager log").small().color(theme::p().accent_text)).on_hover_text("Installs, removals and other changes this page made.");
            if ui.small_button("Reload").clicked() {
                self.mod_log = None;
            }
            if let Some(h) = &self.home {
                if ui.small_button("Open logs folder").clicked() {
                    launch::open_folder(&h.logs());
                }
            }
        });
        let text = self.mod_log.clone().unwrap_or_default();
        egui::ScrollArea::both().id_salt("mod-log").auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            if text.is_empty() {
                ui.label(RichText::new("Nothing logged yet.").small().color(theme::p().weak));
            } else {
                ui.label(RichText::new(text).small().monospace());
            }
        });
    }

    /// The overwrite folder: loose files the game or a tool wrote, outside any mod.
    fn overwrite_tab(&mut self, ui: &mut egui::Ui) {
        let Some(dir) = self.overwrite_dir() else {
            ui.label(RichText::new("Overwrite is off: its folder would be inside the game folder or the original game's Documents folder.").small().color(theme::p().weak));
            return;
        };
        if self.overwrite_list.is_none() {
            self.overwrite_list = Some(overwrite_files(&dir));
        }
        let files = self.overwrite_list.clone().unwrap_or_default();
        let total: u64 = files.iter().map(|(_, size)| *size).sum();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Overwrite").small().color(theme::p().accent_text)).on_hover_text("The launcher's overwrite folder. The game does not load it, so these files win over no mod until you make a mod from them.");
            let count = if files.len() == 1 { "1 file".to_string() } else { format!("{} files", files.len()) };
            ui.label(RichText::new(count).small().color(theme::p().weak));
            if total > 0 {
                ui.label(RichText::new(byte_size(total)).small().color(theme::p().weak));
            }
            if ui.small_button("Reload").clicked() {
                self.overwrite_list = None;
            }
            if ui.small_button("Open the folder").clicked() {
                // Made on first use: the system opener refuses a folder that is not there.
                let _ = std::fs::create_dir_all(&dir);
                launch::open_folder(&dir);
            }
            let running = self.running();
            let can_make = !running && !files.is_empty();
            let make = ui.add_enabled(can_make, egui::Button::new("Make a mod from it"));
            let make = if can_make {
                make.on_hover_text("Moves everything here into a new mod at the bottom of the list, where its files win.")
            } else if running {
                make.on_disabled_hover_text("The game is running.")
            } else {
                make.on_disabled_hover_text("Nothing to move yet: Overwrite is empty.")
            };
            if make.clicked() {
                self.make_mod_from_overwrite(None);
            }
        });
        egui::ScrollArea::both().id_salt("overwrite-files").auto_shrink([false, false]).show(ui, |ui| {
            if files.is_empty() {
                ui.label(RichText::new("Nothing here. The game and tools do not write here yet: a file put in this folder can be made into a mod.").small().color(theme::p().weak));
                return;
            }
            egui::Grid::new("overwrite-grid").striped(true).num_columns(2).spacing([16.0, 2.0]).show(ui, |ui| {
                for (rel, size) in files.iter().take(OVERWRITE_LINES) {
                    ui.add(egui::Label::new(RichText::new(rel).small().monospace()).truncate()).on_hover_text(format!("{rel}: {}", byte_size(*size)));
                    ui.label(RichText::new(byte_size(*size)).small().color(theme::p().weak));
                    ui.end_row();
                }
            });
            if files.len() > OVERWRITE_LINES {
                ui.label(RichText::new(format!("…and {} more files.", files.len() - OVERWRITE_LINES)).small().color(theme::p().weak));
            }
        });
    }

    /// The Tools tab: outside programs the player sets (plan item 33), each with its own
    /// arguments and folder. A tool sees the game folder's Data as it is; the mod list's
    /// layers are not visible to it.
    fn tools_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Programs started here see the game folder's Data as it is: files a mod adds are not visible to them yet.").small().color(theme::p().weak)).on_hover_text("Nothing is downloaded or bundled: every path is one the player picked.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 190.0).max(80.0);
            ui.add(egui::TextEdit::singleline(&mut self.tool_name).hint_text("Name the tool").desired_width(width));
            let hover = if cfg!(windows) { "Pick a program, a .sh file or an AppImage. Nothing is copied." } else { "Pick a program, a .sh file or an AppImage in a file dialog, or type its path when the system has none. Nothing is copied." };
            if ui.button("Add a tool…").on_hover_text(hover).clicked() {
                if cfg!(windows) {
                    if let Some(path) = pick_file("Add a tool") {
                        self.add_tool(&path);
                    }
                } else {
                    self.ask_path(PathBox::new("Add a tool", PathKind::File, PathFor::AddTool));
                }
            }
        });
        ui.add_space(6.0);
        if self.tools.is_empty() {
            ui.label(RichText::new("No tools yet. FNVEdit, BSArch, bsatool and an archive tool can be added here; each keeps its own arguments and folder.").small().color(theme::p().weak));
            return;
        }
        let mut act: Option<ToolAct> = None;
        let game_root = self.game().map(|g| g.root);
        egui::ScrollArea::vertical().id_salt("tools-list").auto_shrink([false, false]).show(ui, |ui| {
            for (index, tool) in self.tools.iter().enumerate() {
                let path = tools::resolved_path(&tool.path, game_root.as_deref());
                let found = path.is_file();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&tool.name).strong());
                    let shown = if tool.path.trim().is_empty() { path.display().to_string() } else { tool.path.clone() };
                    ui.add(egui::Label::new(RichText::new(shown).small().color(theme::p().weak)).truncate()).on_hover_text(path.display().to_string());
                    if !found {
                        ui.label(RichText::new("not found").small().color(theme::p().bad));
                    }
                    if ui.add_enabled(found, egui::Button::new("Run")).on_hover_text("Starts the program with the arguments on its row.").clicked() {
                        act = Some(ToolAct::Run(index));
                    }
                    let locate = if found { None } else { Some(ui.button("Locate…")) };
                    let locate = if cfg!(windows) { locate } else { locate.map(|b| b.on_hover_text("Pick where the program is now in a file dialog, or type its path when the system has none.")) };
                    if locate.is_some_and(|b| b.clicked()) {
                        act = Some(ToolAct::Locate(index));
                    }
                    if ui.button("Edit…").clicked() {
                        act = Some(ToolAct::Edit(index));
                    }
                    if ui.button("Remove").clicked() {
                        act = Some(ToolAct::Remove(index));
                    }
                });
                let mut parts = Vec::new();
                if !tool.args.trim().is_empty() {
                    parts.push(tool.args.trim().to_string());
                }
                if !tool.workdir.trim().is_empty() {
                    parts.push(format!("in {}", tool.workdir.trim()));
                }
                if tool.close {
                    parts.push("closes the launcher".to_string());
                }
                if !parts.is_empty() {
                    ui.label(RichText::new(parts.join(" · ")).small().color(theme::p().weak));
                }
                ui.separator();
            }
        });
        match act {
            Some(ToolAct::Run(index)) => self.ask_or_run_tool(ui.ctx(), index),
            Some(ToolAct::Locate(index)) => {
                if cfg!(windows) {
                    if let Some(path) = pick_file("Locate the tool") {
                        self.set_tool_path(index, &path);
                    }
                } else {
                    let stored = self.tools.get(index).map(|t| t.path.trim().to_string()).unwrap_or_default();
                    self.ask_path(PathBox::new("Locate the tool", PathKind::File, PathFor::LocateTool(index, stored)));
                }
            }
            Some(ToolAct::Edit(index)) => self.begin_tool_edit(index),
            Some(ToolAct::Remove(index)) => self.remove_tool(index),
            None => {}
        }
        self.tool_ask_window(ui.ctx());
    }

    /// The tool editor, its own window while a tool's Edit… is open: Name, Program, Arguments,
    /// Start in and the close box, with Save and Cancel at the bottom. Escape or
    /// the close button is Cancel (Escape only while no path box is open over it).
    fn tool_edit_window(&mut self, ctx: &egui::Context) {
        let Some(index) = self.tool_edit else { return };
        if index >= self.tools.len() {
            self.tool_edit = None;
            return;
        }
        let game_root = self.game().map(|g| g.root);
        let mut open = true;
        let mut act: Option<ToolEditAct> = None;
        let title = self.tools[index].name.clone();
        egui::Window::new(format!("Edit {title}"))
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .max_size(fit_to_screen(ctx))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(480.0);
                let field = 320.0;
                egui::Grid::new("tool-edit-grid").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label(RichText::new("Name").small().color(theme::p().weak));
                    ui.add(egui::TextEdit::singleline(&mut self.tool_edit_name).desired_width(field));
                    ui.end_row();

                    ui.label(RichText::new("Program").small().color(theme::p().weak));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.tool_edit_path).desired_width(field));
                        if ui.button("Locate…").clicked() {
                            if cfg!(windows) {
                                if let Some(path) = pick_file("Locate the tool") {
                                    self.tool_edit_path = tools::stored_path(&path, game_root.as_deref());
                                }
                            } else {
                                // The box takes full paths: a stored path relative to the game folder is shown resolved.
                                let shown = if self.tool_edit_path.trim().is_empty() { String::new() } else { tools::resolved_path(&self.tool_edit_path, game_root.as_deref()).display().to_string() };
                                self.ask_path(PathBox::new("Locate the tool", PathKind::File, PathFor::ToolEditPath(index)).with_text(&shown));
                            }
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new("Arguments").small().color(theme::p().weak));
                    ui.add(egui::TextEdit::singleline(&mut self.tool_edit_args).hint_text("for example -FNV -edit").desired_width(field));
                    ui.end_row();

                    ui.label(RichText::new("Start in").small().color(theme::p().weak));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.tool_edit_work).hint_text("the program's own folder when empty").desired_width(field));
                        if ui.button("Browse…").clicked() {
                            if cfg!(windows) {
                                if let Some(path) = pick_folder("Start the tool in") {
                                    self.tool_edit_work = tools::stored_path(&path, game_root.as_deref());
                                }
                            } else {
                                let shown = if self.tool_edit_work.trim().is_empty() { String::new() } else { tools::resolved_path(&self.tool_edit_work, game_root.as_deref()).display().to_string() };
                                self.ask_path(PathBox::new("Start the tool in", PathKind::Folder, PathFor::ToolEditWorkdir(index)).with_text(&shown));
                            }
                        }
                    });
                    ui.end_row();
                });
                ui.add_space(4.0);
                ui.checkbox(&mut self.tool_edit_close, "Close the launcher when it starts");
                if let Some(error) = &self.tool_edit_error {
                    ui.label(RichText::new(error).small().color(theme::p().bad));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(gold_button("Save", true)).clicked() {
                        act = Some(ToolEditAct::Save);
                    }
                    if ui.button("Cancel").clicked() {
                        act = Some(ToolEditAct::Cancel);
                    }
                });
            });
        if !open || (self.path_box.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
            act = Some(ToolEditAct::Cancel);
        }
        match act {
            Some(ToolEditAct::Save) => self.save_tool_edit(),
            Some(ToolEditAct::Cancel) => self.tool_edit = None,
            None => {}
        }
    }

    /// Adds a tool the player picked, under the typed name or the program's own.
    fn add_tool(&mut self, path: &Path) {
        let name = if self.tool_name.trim().is_empty() {
            path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Tool".to_string())
        } else {
            self.tool_name.trim().to_string()
        };
        let game_root = self.game().map(|g| g.root);
        self.tools.push(Tool { name: name.clone(), path: tools::stored_path(path, game_root.as_deref()), args: String::new(), workdir: String::new(), ..Tool::default() });
        self.tool_name.clear();
        self.after_tools(format!("Added {name}. Set its arguments on its row."));
    }

    fn begin_tool_edit(&mut self, index: usize) {
        let Some(tool) = self.tools.get(index).cloned() else { return };
        self.tool_edit_name = tool.name;
        self.tool_edit_path = tool.path;
        self.tool_edit_args = tool.args;
        self.tool_edit_work = tool.workdir;
        self.tool_edit_close = tool.close;
        self.tool_edit_error = None;
        self.tool_edit = Some(index);
    }

    fn save_tool_edit(&mut self) {
        let Some(index) = self.tool_edit else { return };
        let name = self.tool_edit_name.trim().to_string();
        let path = self.tool_edit_path.trim().to_string();
        if name.is_empty() || path.is_empty() {
            self.tool_edit_error = Some("A tool needs a name and a program.".into());
            return;
        }
        let Some(tool) = self.tools.get_mut(index) else {
            self.tool_edit = None;
            return;
        };
        tool.name = name.clone();
        tool.path = path;
        tool.args = self.tool_edit_args.trim().to_string();
        tool.workdir = self.tool_edit_work.trim().to_string();
        tool.close = self.tool_edit_close;
        self.tool_edit = None;
        self.after_tools(format!("Saved {name}."));
    }

    fn remove_tool(&mut self, index: usize) {
        if index >= self.tools.len() {
            return;
        }
        let tool = self.tools.remove(index);
        // The rows below the removed one move up by one: the editor and an open path box or file
        // dialog for a tool follow theirs, and close when it is the removed one.
        self.tool_edit = self.tool_edit.and_then(|i| row_after_remove(i, index));
        let path_row = match self.path_box.as_mut().map(|b| &mut b.purpose) {
            Some(PathFor::LocateTool(i, _) | PathFor::ToolEditPath(i) | PathFor::ToolEditWorkdir(i)) => Some(i),
            _ => None,
        };
        if let Some(i) = path_row {
            match row_after_remove(*i, index) {
                Some(moved) => *i = moved,
                None => self.path_box = None,
            }
        }
        let dialog_row = match self.path_dialog.as_mut().map(|(_, b)| &mut b.purpose) {
            Some(PathFor::LocateTool(i, _) | PathFor::ToolEditPath(i) | PathFor::ToolEditWorkdir(i)) => Some(i),
            _ => None,
        };
        if let Some(i) = dialog_row {
            match row_after_remove(*i, index) {
                Some(moved) => *i = moved,
                None => self.path_dialog = None,
            }
        }
        self.after_tools(format!("Removed {}. The program was not deleted.", tool.name));
    }

    fn set_tool_path(&mut self, index: usize, path: &Path) {
        let game_root = self.game().map(|g| g.root);
        let Some(tool) = self.tools.get_mut(index) else { return };
        tool.path = tools::stored_path(path, game_root.as_deref());
        let (name, path) = (tool.name.clone(), tool.path.clone());
        self.after_tools(format!("Found {name} at {path}."));
    }

    /// Run on a tool's row. A program not started from here before (by its stored path, so a
    /// moved or replaced one counts as new) first gets the notice that it may change files in
    /// the game's `Data` folder (owner's decision on #5315, 2026-12-07); a program that is not
    /// found is not asked about, `run_tool` says so.
    fn ask_or_run_tool(&mut self, ctx: &egui::Context, index: usize) {
        let Some(tool) = self.tools.get(index) else { return };
        let game_root = self.game().map(|g| g.root);
        let found = tools::resolved_path(&tool.path, game_root.as_deref()).is_file();
        if !found || self.tool_acks.contains(tool.path.trim()) {
            self.run_tool(ctx, index);
        } else {
            self.tool_ask = Some((index, tool.path.trim().to_string()));
        }
    }

    /// The notice before a tool's first Run. Run it starts the program and remembers it in
    /// `tools-ack.txt` once it started; Cancel or closing the window starts nothing.
    fn tool_ask_window(&mut self, ctx: &egui::Context) {
        let Some((index, asked)) = self.tool_ask.clone() else { return };
        let Some(tool) = self.tools.get(index).filter(|t| t.path.trim() == asked).cloned() else {
            self.tool_ask = None;
            return;
        };
        let mut open = true;
        let mut answer = None;
        egui::Window::new(format!("Before {} runs", tool.name))
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .max_size(fit_to_screen(ctx))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(380.0);
                ui.label(format!("{} may change files in the game's Data folder.", tool.name));
                ui.label(RichText::new("That is up to the program you picked: NVForever itself writes nothing there, and it cannot undo what the program changes. Keep a copy of Data if you want to go back.").small().color(theme::p().weak));
                ui.label(RichText::new("Asked once for each program. A tool moved to another path asks again.").small().color(theme::p().weak));
                ui.horizontal(|ui| {
                    if ui.button("Run it").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                });
            });
        if answer.is_some() || !open {
            self.tool_ask = None;
        }
        if answer == Some(true) && self.run_tool(ctx, index) {
            self.tool_acks.insert(tool.path.trim().to_string());
            if let Err(e) = self.write_tool_acks() {
                self.message = Some((format!("Started {}. Not remembered, so its next Run asks again: {e}", tool.name), true));
            }
        }
    }

    /// Writes `tools-ack.txt` whole, through a temporary file beside it, as `write_tools` does.
    fn write_tool_acks(&self) -> Result<(), String> {
        let Some(home) = self.home.clone() else { return Ok(()) };
        let path = home.root.join(TOOL_ACKS);
        guard_write(&path, self.game().as_ref()).map_err(|e| e.to_string())?;
        let temp = home.root.join(format!("{TOOL_ACKS}.tmp"));
        std::fs::write(&temp, tools::acks_text(&self.tool_acks)).map_err(|e| format!("{}: {e}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            format!("{}: {e}", path.display())
        })
    }

    /// Starts a tool with its arguments, in its folder or its own. Nothing waits on it: it keeps
    /// running beside the launcher, and a thread reaps it when it ends. A tool with its close box
    /// ticked closes the launcher once it started, as Play does with CloseOnPlay. Says whether it started.
    fn run_tool(&mut self, ctx: &egui::Context, index: usize) -> bool {
        let Some(tool) = self.tools.get(index).cloned() else { return false };
        let game_root = self.game().map(|g| g.root);
        let path = tools::resolved_path(&tool.path, game_root.as_deref());
        if !path.is_file() {
            self.message = Some((format!("{} is not at {}. Use Locate… to set it.", tool.name, path.display()), true));
            return false;
        }
        let workdir = tools::resolved_path(&tool.workdir, game_root.as_deref());
        let workdir = (!tool.workdir.trim().is_empty() && workdir.is_dir()).then_some(workdir);
        let mut command = tools::tool_command(&tool, &path, workdir.as_deref());
        match command.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                self.message = Some((format!("Started {}.", tool.name), false));
                if tool.close {
                    self.close_self(ctx, "A tool started, and its \"Close the launcher when it starts\" is on.", false);
                }
                true
            }
            Err(e) => {
                self.message = Some((format!("{}: {e}", path.display()), true));
                false
            }
        }
    }

    /// Writes the whole tools file: a temporary file beside it is renamed over it, so a failed
    /// write leaves the old list in place.
    fn write_tools(&self) -> Result<(), String> {
        let Some(home) = self.home.clone() else { return Ok(()) };
        let path = home.root.join(TOOLS);
        guard_write(&path, self.game().as_ref()).map_err(|e| e.to_string())?;
        let temp = home.root.join(format!("{TOOLS}.tmp"));
        std::fs::write(&temp, tools::tools_text(&self.tools)).map_err(|e| format!("{}: {e}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            format!("{}: {e}", path.display())
        })
    }

    /// Saves the tools file and says so, or reports why it was not saved.
    fn after_tools(&mut self, done: String) {
        match self.write_tools() {
            Ok(()) => self.message = Some((done, false)),
            Err(e) => self.message = Some((e, true)),
        }
    }

    /// The Downloads tab: the archives kept in the launcher's `downloads` folder (plan item 23).
    /// A copy of each archive is kept after it installs; nothing is downloaded here.
    fn library_tab(&mut self, ui: &mut egui::Ui) {
        let Some(home) = self.home.clone() else {
            ui.label(RichText::new("No launcher home folder, so no downloads.").small().color(theme::p().weak));
            return;
        };
        let dir = home.root.join(DOWNLOADS);
        if self.downloads_list.is_none() {
            self.downloads_list = Some(download_files(&dir));
        }
        let files = self.downloads_list.clone().unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Downloads").small().color(theme::p().accent_text)).on_hover_text("Archives that were installed, kept so they can be installed again. Nothing is downloaded from the internet.");
            let count = if files.len() == 1 { "1 archive".to_string() } else { format!("{} archives", files.len()) };
            ui.label(RichText::new(count).small().color(theme::p().weak));
            if ui.small_button("Reload").clicked() {
                self.downloads_list = None;
                self.library_remove = None;
            }
            if ui.small_button("Open the folder").clicked() {
                let _ = std::fs::create_dir_all(&dir);
                launch::open_folder(&dir);
            }
        });
        let copying: Vec<String> = self.keep_jobs.iter().map(KeepJob::name).collect();
        for job in &self.keep_jobs {
            let done = job.done.load(Ordering::Relaxed).min(job.total);
            ui.label(RichText::new(format!("Copying {}… {} of {}", job.name(), byte_size(done), byte_size(job.total))).small().color(theme::p().weak));
            ui.add(egui::ProgressBar::new(job.fraction()).desired_height(4.0));
        }
        if files.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new("Nothing kept yet. A copy of an archive is put here after it installs, so it can be installed again.").small().color(theme::p().weak));
            return;
        }
        // A mod's own record names the archive it came from (`note_install`).
        let installed: Vec<(String, String)> = self.mod_sources.iter().map(|(name, source)| (name.clone(), source.clone())).collect();
        let mut act: Option<(String, bool)> = None;
        egui::ScrollArea::vertical().id_salt("downloads-list").auto_shrink([false, false]).show(ui, |ui| {
            for (name, size) in &files {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(name).strong());
                    ui.label(RichText::new(byte_size(*size)).small().color(theme::p().weak));
                    let from = installed.iter().find(|(_, source)| source_file(source).is_some_and(|file| file.eq_ignore_ascii_case(name)));
                    match from {
                        Some((mod_name, _)) => {
                            ui.label(RichText::new(format!("installed as {mod_name}")).small().color(theme::p().good)).on_hover_text("Installing it again under the same name replaces that mod (the old one goes to recycle); under another name it adds a second one.");
                        }
                        None => {
                            ui.label(RichText::new("not installed").small().color(theme::p().weak));
                        }
                    }
                    if ui.add_enabled(!self.running(), egui::Button::new("Install…")).on_hover_text("Opens the installer with this archive. Nothing is written to Data.").clicked() {
                        act = Some((name.clone(), false));
                    }
                    if self.library_remove.as_deref() == Some(name.as_str()) {
                        if ui.add_enabled(!copying.contains(name), egui::Button::new("Remove it?")).on_hover_text("Deletes this archive from the downloads folder. Mods made from it stay.").on_disabled_hover_text("A copy of this archive is still being made.").clicked() {
                            act = Some((name.clone(), true));
                        }
                        if ui.small_button("Cancel").clicked() {
                            self.library_remove = None;
                        }
                    } else if ui.add_enabled(!copying.contains(name), egui::Button::new("Remove")).on_disabled_hover_text("A copy of this archive is still being made.").clicked() {
                        self.library_remove = Some(name.clone());
                    }
                });
                ui.separator();
            }
        });
        match act {
            Some((name, true)) => self.remove_download(&dir, &name),
            Some((name, false)) => self.begin_install(dir.join(&name)),
            None => {}
        }
    }

    /// Deletes one kept archive, after the row asked twice. Mods made from it are not touched.
    fn remove_download(&mut self, dir: &Path, name: &str) {
        let path = dir.join(name);
        if self.keep_jobs.iter().any(|job| job.dest == path) {
            self.message = Some((format!("{name} is still being copied into Downloads; remove it when the copy ends."), true));
            return;
        }
        if guard_write(&path, self.game().as_ref()).is_err() {
            self.message = Some((format!("{}: the launcher does not delete there.", path.display()), true));
            return;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {
                self.library_remove = None;
                self.downloads_list = None;
                self.message = Some((format!("Removed {name} from Downloads. Mods made from it stay."), false));
            }
            Err(e) => self.message = Some((format!("{}: {e}", path.display()), true)),
        }
    }

    /// Keeps a copy of an archive whose install succeeded, so the Downloads tab can install it
    /// again. The copy runs off the UI thread, so a large archive does not freeze the window;
    /// `poll_keeps` reports how it ended. A file already in the folder with the same size is
    /// left as it is. While a copy of the same name still runs, this one is skipped.
    fn keep_download(&mut self, mod_name: &str, path: &Path) {
        let Some(home) = self.home.clone() else { return };
        let dir = home.root.join(DOWNLOADS);
        if path.starts_with(&dir) {
            return;
        }
        let Some(name) = path.file_name() else { return };
        let dest = dir.join(name);
        if self.library_remove.as_deref() == name.to_str() {
            self.library_remove = None; // a Remove asked for the archive this copy replaces
        }
        if self.keep_jobs.iter().any(|job| job.dest == dest) {
            self.log_mod(&format!("{} not kept: a copy of that name is still running", name.to_string_lossy()));
            self.keep_note = Some(format!("{} was not kept in Downloads: a copy of that name is still running.", name.to_string_lossy()));
            return;
        }
        let replaced = dest.exists();
        let total = path.metadata().map(|m| m.len()).unwrap_or(0);
        let done = Arc::new(AtomicU64::new(0));
        let (tx, rx) = channel();
        let ready = guard_write(&dest, self.game().as_ref()).map_err(|e| e.to_string()).and_then(|_| std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display())));
        match ready {
            // Sent through the channel too, so the message comes after the install's own.
            Err(e) => {
                let _ = tx.send(Err(e));
            }
            Ok(()) => {
                let (src, to, counter) = (path.to_path_buf(), dest.clone(), done.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(keep_copy(&src, &to, &counter));
                });
            }
        }
        self.keep_jobs.push(KeepJob { mod_name: mod_name.to_string(), dest, replaced, rx, done, total });
    }

    /// Picks up the Downloads copies that ended (`keep_download`). A copy whose thread stopped
    /// without an answer counts as failed, and its `.part` file is removed.
    fn poll_keeps(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        if let Some(note) = self.keep_note.take() {
            self.message = Some(match self.message.take() {
                Some((said, bad)) => (format!("{said} {note}"), bad),
                None => (note, false),
            });
        }
        if self.keep_jobs.is_empty() {
            return;
        }
        let mut ended = Vec::new();
        self.keep_jobs.retain(|job| match job.rx.try_recv() {
            Ok(result) => {
                ended.push((job.mod_name.clone(), job.dest.clone(), job.replaced, result));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                let _ = std::fs::remove_file(part_path(&job.dest));
                ended.push((job.mod_name.clone(), job.dest.clone(), job.replaced, Err("the copy stopped before it finished".into())));
                false
            }
        });
        for (mod_name, dest, replaced, result) in ended {
            let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match result {
                Ok(true) => {
                    self.downloads_list = None;
                    self.log_mod(&format!("{} {name} in downloads", if replaced { "replaced" } else { "kept" }));
                }
                Ok(false) => {}
                Err(e) => {
                    self.log_mod(&format!("{name} not kept in downloads: {e}"));
                    self.message = Some((format!("Installed {mod_name}. Its archive was not kept in Downloads: {e}"), true));
                }
            }
        }
        if !self.keep_jobs.is_empty() {
            // Nothing else wakes the window when a copy ends.
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// Closes the window for the launcher's own reasons (Close the launcher when the game
    /// starts, an update or roll back that started the other launcher). With a Downloads copy
    /// running, `keep_quit_window` asks first: close now and lose the copy, or close when it
    /// ends. Without this the copy's question would cancel the launcher's own close (#3117).
    /// `other_open`: another launcher on this home is already running (update, roll back).
    fn close_self(&mut self, ctx: &egui::Context, why: &'static str, other_open: bool) {
        if !self.jobs_busy() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if !matches!(self.own_close, Some(OwnClose::Wait { .. })) {
            // Already waiting: the player chose, so a second own close keeps that choice.
            self.keep_quit_ask = false;
            self.own_close = Some(OwnClose::Ask { why, other_open });
        }
    }

    /// Asks before the window closes while a Downloads copy runs (`keep_download`). The install
    /// itself is done; quitting only loses the kept copy. The player's question goes away by
    /// itself when the copies end; a held own close (`close_self`) then closes the window.
    fn keep_quit_window(&mut self, ctx: &egui::Context) {
        // Quit anyway during an install: the window closes once the install has stopped (an
        // unpack waits at most QUIT_UNPACK_WAIT; a copy until its undo is done).
        if let Some(at) = self.install_quitting {
            let unpacking = self.install_job.as_ref().is_some_and(|job| !matches!(job.step, InstallStep::Place { .. }));
            if self.install_job.is_none() || (unpacking && at.elapsed() >= QUIT_UNPACK_WAIT) {
                self.install_quitting = None;
                self.drop_pending_install();
                self.keep_quit_ok = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            egui::Window::new("Stopping the install")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("The launcher closes when the install has stopped and removed what it copied.");
                });
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        if !self.jobs_busy() {
            self.keep_quit_ask = false;
            if self.own_close.take().is_some() {
                // A question the install left open (wizard, folder pick) is dropped with its files.
                self.drop_pending_install();
                self.keep_quit_ok = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        let installing = self.install_running();
        let progress = |ui: &mut egui::Ui, jobs: &[KeepJob], install: Option<&InstallJob>| {
            if let Some(job) = install {
                let (done, total) = (job.progress.done.load(Ordering::Relaxed), job.progress.total.load(Ordering::Relaxed));
                let how = if total > 0 { format!("{:.0}%", done.min(total) as f64 * 100.0 / total as f64) } else { "under way".into() };
                ui.label(RichText::new(format!("Installing {}: {how}", job.label)).small().color(theme::p().weak));
            }
            for job in jobs {
                ui.label(RichText::new(format!("{}: {:.0}%", job.name(), job.fraction() * 100.0)).small().color(theme::p().weak));
            }
        };
        let (title, running_text) = match (installing, self.keep_jobs.is_empty()) {
            (true, true) => ("An install is still running", "An install is still running."),
            (true, false) => ("An install is still running", "An install is still running. A copy of an archive into Downloads is too."),
            _ => ("A copy is still running", "A copy into Downloads is still running."),
        };
        let lost = if installing {
            "The install is stopped first: what it copied into the mods folder is removed, and a mod it was replacing is put back. A partly unpacked copy may stay in the system's temporary folder."
        } else {
            "The mod stays installed. Its archive is not kept in Downloads, and a partly copied file is left in the downloads folder."
        };
        let ends = if installing { "Close when it ends" } else { "Close when the copy ends" };
        let mut quit = false;
        match self.own_close {
            Some(OwnClose::Ask { why, other_open }) => {
                let mut wait = false;
                egui::Window::new(title)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .show(ctx, |ui| {
                        ui.set_min_width(340.0);
                        ui.label(why);
                        ui.label(format!("{running_text} If it ends before you choose, the launcher closes then."));
                        progress(ui, &self.keep_jobs, self.install_job.as_ref());
                        ui.horizontal(|ui| {
                            if ui.button("Close now").on_hover_text(lost).clicked() {
                                quit = true;
                            }
                            if ui.button(ends).on_hover_text("This window stays open until then.").clicked() {
                                wait = true;
                            }
                        });
                    });
                if wait {
                    self.own_close = Some(OwnClose::Wait { other_open });
                }
            }
            Some(OwnClose::Wait { other_open }) => {
                egui::Window::new("Closing when the work ends")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-12.0, -12.0))
                    .show(ctx, |ui| {
                        ui.label(RichText::new(if installing { "The launcher closes when the install ends." } else { "The launcher closes when the copy into Downloads ends." }).small());
                        if other_open {
                            ui.label(RichText::new("The other launcher is open on this home: change nothing here, or one may write over the other.").small().color(theme::p().bad));
                        }
                        progress(ui, &self.keep_jobs, self.install_job.as_ref());
                        if ui.button("Close now").on_hover_text(lost).clicked() {
                            quit = true;
                        }
                    });
            }
            None if self.keep_quit_ask => {
                let mut open = true;
                egui::Window::new(title)
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                    .open(&mut open)
                    .show(ctx, |ui| {
                        ui.set_min_width(340.0);
                        ui.label(format!("{running_text} Quit anyway?"));
                        ui.label(RichText::new(lost).small().color(theme::p().weak));
                        progress(ui, &self.keep_jobs, self.install_job.as_ref());
                        ui.horizontal(|ui| {
                            if ui.button("Quit anyway").clicked() {
                                quit = true;
                            }
                            if ui.button("Keep the launcher open").clicked() {
                                self.keep_quit_ask = false;
                            }
                        });
                    });
                if !open {
                    self.keep_quit_ask = false;
                }
            }
            None => {}
        }
        if quit {
            self.keep_quit_ask = false;
            self.own_close = None;
            match &self.install_job {
                // The install is stopped first; the window closes once it has (see the top).
                Some(job) => {
                    job.progress.stop.store(true, Ordering::Relaxed);
                    self.install_quitting = Some(std::time::Instant::now());
                }
                None => {
                    self.keep_quit_ok = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// Finish what an install that ended between its two renames left (a crash, a kill), and clear
    /// out dead installs' copies off the UI thread. True when something could not be put right:
    /// the message then says what and where.
    fn recover_installs(&mut self) -> bool {
        let Some(home) = self.home.clone() else { return false };
        let mods = home.mods().to_path_buf();
        if !mods.join(crate::fomod::STAGING).is_dir() {
            return false;
        }
        let recycle = self.recycle_dir().ok();
        let found = crate::fomod::recover_installs(&mods, recycle.as_deref());
        for line in &found.done {
            self.log_mod(line);
        }
        for line in &found.failed {
            self.log_mod(line);
        }
        let failed = !found.failed.is_empty();
        if failed {
            self.message = Some((found.failed.join(" "), true));
        }
        std::thread::spawn(move || crate::fomod::sweep_staging(&mods));
        failed
    }

    /// Drop an install that waits for the player (Quick Install, the wizard, Manual, the
    /// loose-file question, the folder pick) with its temporary files: the window is closing.
    fn drop_pending_install(&mut self) {
        self.quick = None;
        self.clear_held();
        if let Some(ask) = self.root_ask.take() {
            crate::fomod::discard(&ask.temp);
        }
        if let Some(w) = self.wizard.take() {
            w.discard();
        }
        if let Some(manual) = self.manual.take() {
            crate::fomod::discard(&manual.temp);
        }
    }

    fn mods_buttons(&mut self, ui: &mut egui::Ui, h: f32) {
        let running = self.running();
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), h), Layout::left_to_right(Align::Center), |ui| {
            let hover = if cfg!(windows) { "Pick an archive to install. Dropping a file or a folder on the list works too." } else { "Pick an archive to install in a file dialog, or type its path when the system has none. Dropping a file or a folder on the list works too." };
            if ui.add_enabled(!running, egui::Button::new("Install mod…")).on_hover_text(hover).clicked() {
                if cfg!(windows) {
                    if let Some(path) = pick_file("Install a mod") {
                        self.begin_install(path);
                    }
                } else {
                    self.ask_path(PathBox::new("Install a mod", PathKind::FileOrFolder, PathFor::InstallMod));
                }
            }
            ui.add_enabled(false, egui::Button::new("Add staged mod…")).on_disabled_hover_text("Adds a folder where it is, without copying it. Not built yet.");
            ui.add_enabled(false, egui::Button::new("Catch new files")).on_disabled_hover_text("Turns files a tool left in Data into a mod. Not built yet.");
        });
    }

    /// The room the mod table's fixed columns take, the name column aside.
    fn mod_fixed_width(&self) -> f32 {
        let mut w = MOD_COL_TYPE + MOD_COL_TAGS + MOD_COL_CONFLICTS + 3.0 * MOD_COL_GAP;
        if self.mod_col_priority {
            w += MOD_COL_PRIORITY + MOD_COL_GAP;
        }
        if self.mod_col_plugins {
            w += MOD_COL_PLUGINS + MOD_COL_GAP;
        }
        w
    }

    /// The room the name column gets in a table `width` points wide.
    fn mod_name_width(&self, width: f32) -> f32 {
        (width - MOD_COL_MARGIN * 2.0 - MOD_COL_GRIP - MOD_COL_BOX - 2.0 * MOD_COL_GAP - self.mod_fixed_width()).max(80.0)
    }

    /// The mod table's header: the column names, and the menu for the optional columns.
    fn mod_header(&mut self, ui: &mut egui::Ui, name_w: f32) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = MOD_COL_GAP;
            ui.add_space(MOD_COL_MARGIN + MOD_COL_GRIP + MOD_COL_BOX + 2.0 * MOD_COL_GAP);
            mod_cell(ui, name_w, |ui| {
                ui.label(RichText::new("Mod").small().color(theme::p().accent_text)).on_hover_text("Search matches a mod's name, type, tags and note.");
            });
            mod_cell(ui, MOD_COL_TYPE, |ui| {
                ui.label(RichText::new("Type").small().color(theme::p().accent_text));
            });
            mod_cell(ui, MOD_COL_TAGS, |ui| {
                ui.label(RichText::new("Tags").small().color(theme::p().accent_text));
            });
            // The columns menu sits inside the last fixed cell, so the header is no wider
            // than a row: a wider header widens the scroll area and every row after it.
            let last = !self.mod_col_priority && !self.mod_col_plugins;
            mod_cell(ui, MOD_COL_CONFLICTS, |ui| {
                ui.label(RichText::new("Conflicts").small().color(theme::p().accent_text));
                if last {
                    self.mod_columns_menu(ui);
                }
            });
            if self.mod_col_priority {
                let last = !self.mod_col_plugins;
                mod_cell(ui, MOD_COL_PRIORITY, |ui| {
                    ui.label(RichText::new("Priority").small().color(theme::p().accent_text));
                    if last {
                        self.mod_columns_menu(ui);
                    }
                });
            }
            if self.mod_col_plugins {
                mod_cell(ui, MOD_COL_PLUGINS, |ui| {
                    ui.label(RichText::new("Plugins").small().color(theme::p().accent_text));
                    self.mod_columns_menu(ui);
                });
            }
        });
        ui.separator();
    }

    /// The header's menu for the optional columns.
    fn mod_columns_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("…", |ui| {
            ui.checkbox(&mut self.mod_col_priority, "Priority");
            ui.checkbox(&mut self.mod_col_plugins, "Plugin count");
        })
        .response
        .on_hover_text("Columns. Priority and plugin count start hidden.");
    }

    fn mod_column(&mut self, ui: &mut egui::Ui) {
        let mods_on = self.mod_rows.iter().filter(|r| r.on).count();
        let mods_all = self.mod_rows.len();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Mod list").small().color(theme::p().accent_text)).on_hover_text("Right-click a mod. Double-click a separator to rename it.");
            ui.label(RichText::new(format!("{mods_on} on / {mods_all}")).small().color(theme::p().weak)).on_hover_text("Enabled mods, and every mod in the list.");
        });
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 140.0).max(80.0);
            let find = ui.add(egui::TextEdit::singleline(&mut self.mod_find).hint_text("Find a mod").desired_width(width));
            // Ctrl+F focused it (`mods_page` set the flag this frame).
            if std::mem::take(&mut self.find_focus) {
                find.request_focus();
            }
            egui::ComboBox::from_id_salt("mod-filter")
                .width(132.0)
                .selected_text(MOD_FILTERS.get(self.mod_filter as usize).copied().unwrap_or(MOD_FILTERS[0]))
                .show_ui(ui, |ui| {
                    for (id, label) in MOD_FILTERS.iter().enumerate() {
                        ui.selectable_value(&mut self.mod_filter, id as u8, *label);
                    }
                })
                .response
                .on_hover_text("Which mods the list shows.");
        });
        self.mod_rename_line(ui);
        self.mod_recycle_line(ui);
        self.sep_colour_line(ui);
        let mod_find = self.mod_find.trim().to_ascii_lowercase();
        // The mod the picked plugin's origin names (the Origin column), on or off.
        let marked = self.picked_plugin.clone().and_then(|key| {
            let in_data = self.game().is_some_and(|g| g.data_file(&key).is_some());
            match self.plugin_origin(&key, in_data) {
                Some(Origin::Mod(name) | Origin::Off(name)) => Some(name),
                _ => None,
            }
        });
        // One name width for the header and every row, from the room outside the scroll area:
        // inside it the width follows the last frame's content, so it drifts row to row.
        let name_w = self.mod_name_width(ui.available_width() - ui.spacing().scroll.allocated_width());
        egui::ScrollArea::both().id_salt("mod-folders").auto_shrink([false, false]).show(ui, |ui| {
            if self.mod_rows.is_empty() {
                ui.label(RichText::new("No mods in the mods folder.").small().color(theme::p().weak));
                return;
            }
            self.mod_header(ui, name_w);
            let n = self.mod_rows.len();
            let mut moved: Option<(usize, usize)> = None;
            let mut menu: Option<ModAct> = None;
            let mut rects = Vec::with_capacity(n);
            for i in 0..n {
                let name = self.mod_rows[i].name.clone();
                let separator = self.mod_rows[i].separator;
                let locked = self.mod_rows[i].locked;
                if !self.mod_row_visible(i, &mod_find) {
                    rects.push(egui::Rect::NOTHING);
                    continue;
                }
                let mut on = self.mod_rows[i].on;
                let dragged = self.mod_drag == Some(i);
                let shown = marked.as_deref() == Some(name.as_str());
                let selected = self.mod_selected.contains(&name);
                let fill = if dragged || shown || selected { theme::p().selected } else { theme::p().card };
                let stroke = if dragged || shown || selected { Stroke::new(1.0, if (shown || selected) && !dragged { theme::p().gold } else { theme::p().gold_dim }) } else { Stroke::NONE };
                let mut box_changed = false;
                let mut fold_toggle = false;
                let warning = crate::modlist::folder_kind(self.folder_files.get(&name).map(Vec::as_slice).unwrap_or(&[]));
                let kind = self.folder_types.get(&name).copied().unwrap_or("");
                let count = self.folder_counts.get(&name).copied().unwrap_or(0);
                let (wins, loses, won_files, lost_files) = self.clashes.get(&name).map(|notes| conflict_counts(notes)).unwrap_or((0, 0, 0, 0));
                let source = self.mod_sources.get(&name).cloned();
                let tags = self.mod_tags.get(&name.to_ascii_lowercase()).map(|tags| tags.join(", "));
                let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("mod-folder", i)).sense(Sense::click_and_drag()), |ui| {
                    Frame::new().fill(fill).stroke(stroke).corner_radius(theme::p().radius(4)).inner_margin(Margin::symmetric(MOD_COL_MARGIN as i8, 2)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.x = MOD_COL_GAP;
                        ui.horizontal(|ui| {
                            let (grip, _) = ui.allocate_exact_size(Vec2::new(MOD_COL_GRIP, 18.0), Sense::hover());
                            let c = if dragged { theme::p().gold } else { theme::p().weak };
                            for k in [-4.0, 0.0, 4.0] {
                                let y = grip.center().y + k;
                                ui.painter().line_segment([egui::pos2(grip.left() + 1.0, y), egui::pos2(grip.right() - 1.0, y)], Stroke::new(1.5, c));
                            }
                            if separator {
                                let folded = self.mod_rows[i].collapsed;
                                let colour = self.mod_rows[i].colour.map(|[red, green, blue]| Color32::from_rgb(red, green, blue)).unwrap_or(theme::p().separator);
                                let group = self.mod_rows[i + 1..].iter().take_while(|r| !r.separator).count();
                                mod_cell(ui, MOD_COL_BOX, |ui| {
                                    if fold_mark(ui, folded).clicked() {
                                        fold_toggle = true;
                                    }
                                });
                                let label = ui.add(egui::Label::new(RichText::new(format!("— {name}")).color(colour)).truncate());
                                label.on_hover_text("Separator. Not a mod. Double-click to rename it; drag it to move its group.");
                                if group > 0 {
                                    let text = if folded { format!("{group} collapsed") } else { format!("{group} mods") };
                                    let why = if folded { "The mods under this separator are hidden. Click the arrow to expand it." } else { "The mods under this separator. Click the arrow to collapse it." };
                                    ui.label(RichText::new(text).small().color(theme::p().weak)).on_hover_text(why);
                                }
                            } else {
                                if ui.checkbox(&mut on, "").changed() {
                                    box_changed = true;
                                }
                                mod_cell(ui, name_w, |ui| {
                                    let label = ui.add(egui::Label::new(RichText::new(&name).strong()).truncate());
                                    if let Some(from) = &source {
                                        label.on_hover_text(from.clone());
                                    }
                                    if locked {
                                        lock_mark(ui, theme::p().weak).on_hover_text("Locked: a drag leaves this row where it is.");
                                    }
                                    if self.mod_missing.contains(&name.to_ascii_lowercase()) {
                                        ui.label(RichText::new("missing").small().color(theme::p().bad)).on_hover_text("This mod's folder is not in the mods folder. It keeps its place and its plugins' places until you remove it.");
                                    } else if !warning.is_empty() {
                                        let why = if warning == "empty" { "This folder is empty." } else { "This folder has no game files." };
                                        warn_mark(ui, theme::p().bad).on_hover_text(why);
                                    }
                                    if shown {
                                        ui.label(RichText::new("clicked plugin").small().color(theme::p().accent_text)).on_hover_text("The plugin you clicked is in this mod.");
                                    }
                                });
                                mod_cell(ui, MOD_COL_TYPE, |ui| {
                                    if !kind.is_empty() {
                                        let why = match kind {
                                            "data" => "Files the game reads below Data.",
                                            "game-root" => "Files that sit beside the game's program (a .dll, an .ini, an .exe).",
                                            "data+game-root" => "Both: Data files, and files beside the game's program.",
                                            "linked" => "A folder the launcher reads where it is, not from the mods folder.",
                                            _ => "",
                                        };
                                        ui.label(RichText::new(kind).small().color(if kind == "linked" { theme::p().gold } else { theme::p().weak })).on_hover_text(why);
                                    }
                                });
                                mod_cell(ui, MOD_COL_TAGS, |ui| {
                                    if let Some(tags) = &tags {
                                        ui.add(egui::Label::new(RichText::new(tags.clone()).small().color(theme::p().weak)).truncate()).on_hover_text(tags.clone());
                                    }
                                });
                                mod_cell(ui, MOD_COL_CONFLICTS, |ui| {
                                    if wins + loses > 0 {
                                        let colour = if loses > 0 { theme::p().loser } else { theme::p().winner };
                                        ui.add(egui::Label::new(RichText::new(format!("wins {wins} · loses {loses}")).small().color(colour)).truncate())
                                            .on_hover_text(format!("{wins} other mods whose copy of a shared file is skipped for this one, {loses} whose copy is used instead of it. {won_files} files won, {lost_files} lost. The paths are in the Conflicts tab."));
                                    }
                                });
                                if self.mod_col_priority {
                                    let real_at = self.mod_rows.iter().take(i + 1).filter(|r| !r.separator).count();
                                    let prio = crate::modlist::priority(real_at.saturating_sub(1));
                                    mod_cell(ui, MOD_COL_PRIORITY, |ui| {
                                        ui.label(RichText::new(prio.to_string()).small().monospace().color(theme::p().weak)).on_hover_text("Priority. A higher number sits lower and wins a loose-file conflict.");
                                    });
                                }
                                if self.mod_col_plugins {
                                    mod_cell(ui, MOD_COL_PLUGINS, |ui| {
                                        if count > 0 {
                                            ui.label(RichText::new(count.to_string()).small().color(theme::p().weak)).on_hover_text("Plugins in this folder.");
                                        }
                                    });
                                }
                            }
                        });
                    });
                });
                if box_changed {
                    self.set_mod_on(i, on);
                }
                if fold_toggle {
                    self.mod_rows[i].collapsed = !self.mod_rows[i].collapsed;
                    self.mods_dirty = true;
                }
                let resp = row.response;
                let shared = self.shared_paths(&name);
                let folded = self.mod_rows[i].collapsed;
                let fold_all = (self.mod_rows.iter().any(|r| r.separator && !r.collapsed), self.mod_rows.iter().any(|r| r.separator && r.collapsed));
                resp.container_context_menu(|ui| {
                    Self::mod_row_menu(ui, on, i, n, !shared.is_empty(), locked, separator, folded, fold_all, self.plugin_only_folder.as_deref() == Some(name.as_str()), &shared, self.drag_undo.is_some(), &mut menu);
                });
                if resp.secondary_clicked() && !separator {
                    self.mod_selected.right_click(&name);
                }
                if separator && resp.double_clicked() {
                    menu = Some(ModAct::RenameSeparator(i));
                }
                if resp.clicked() && !separator {
                    let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
                    let visible: Vec<&str> = (0..n).filter(|&j| !self.mod_rows[j].separator && self.mod_row_visible(j, &mod_find)).map(|j| self.mod_rows[j].name.as_str()).collect();
                    self.mod_selected.click(crate::mod_select::ClickKind::from_modifiers(ctrl, shift), &name, &visible);
                }
                if resp.drag_started_by(egui::PointerButton::Primary) && mod_find.is_empty() && self.mod_filter == 0 && !locked {
                    self.mod_drag = Some(i);
                }
                if self.mod_jump && shown {
                    ui.scroll_to_rect(resp.rect, Some(Align::Center));
                    self.mod_jump = false;
                }
                let _ = resp.clone().on_hover_cursor(egui::CursorIcon::Grab);
                rects.push(resp.rect);
            }
            if mod_find.is_empty() && self.mod_filter == 0 { if let Some(from) = self.mod_drag {
                let ctx = ui.ctx().clone();
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                if let Some(pos) = ctx.pointer_latest_pos() {
                    // Only the rows on screen: a folded group's rows are not drawn, and a gap
                    // is the index of the row it lands above (or `n` at the end).
                    let shown: Vec<(usize, egui::Rect)> = rects.iter().copied().enumerate().filter(|(_, rect)| *rect != egui::Rect::NOTHING).collect();
                    let centers: Vec<f32> = shown.iter().map(|(_, rect)| rect.center().y).collect();
                    let at = insertion_index(&centers, pos.y);
                    let gap = shown.get(at).map_or(n, |(index, _)| *index);
                    if let (Some((_, first)), Some((_, last))) = (shown.first(), shown.last()) {
                        let y = if let Some((_, rect)) = shown.get(at) { rect.top() - ui.spacing().item_spacing.y / 2.0 } else { last.bottom() + ui.spacing().item_spacing.y / 2.0 };
                        ui.painter().line_segment([egui::pos2(first.left(), y), egui::pos2(first.right(), y)], Stroke::new(2.0, theme::p().gold));
                    }
                    let clip = ui.clip_rect();
                    let edge = 36.0;
                    if pos.y < clip.top() + edge {
                        ui.scroll_with_delta(Vec2::new(0.0, 8.0));
                    } else if pos.y > clip.bottom() - edge {
                        ui.scroll_with_delta(Vec2::new(0.0, -8.0));
                    }
                    ctx.request_repaint();
                    if !ctx.input(|i| i.pointer.any_down()) {
                        self.mod_drag = None;
                        moved = Some((from, gap));
                    }
                }
            }
            }
            if let Some((from, gap)) = moved {
                let prior = self.mod_rows.clone();
                // A separator takes its group with it; a mod goes alone.
                let next = if prior.get(from).is_some_and(|r| r.separator) { move_group(&prior, from, gap) } else { reorder_mods(&prior, from, move_target(from, gap)) };
                if next != prior {
                    self.drag_undo = Some(prior);
                    self.mod_rows = next;
                    self.mods_dirty = true;
                    self.recompute_clashes();
                }
            }
            if let Some(act) = menu {
                self.apply_mod_act(act);
            }
        });
    }

    fn plugin_column(&mut self, ui: &mut egui::Ui) {
        self.backup_row(ui);
        self.ensure_master_checks();
        let folders = self.plugin_folders.clone();
        let checks = self.master_checks.clone();
        let left_out = crate::modlist::plugins_left_out(&checks);
        let active = self.mods.as_ref().map(|l| l.entries.iter().filter(|e| e.active).count()).unwrap_or(0);
        // The number is how many plugins are on. There is no slot cap.
        ui.horizontal(|ui| {
            ui.label(RichText::new("Load order").small().color(theme::p().accent_text)).on_hover_text("Right-click a plugin. An ESM is a master and should sit above the plugins that need it.");
            ui.label(RichText::new(active.to_string()).small().color(theme::p().weak)).on_hover_text("Plugins that are enabled.");
            if left_out > 0 {
                warn_mark(ui, theme::p().bad);
                ui.label(RichText::new(format!("{left_out} left out for their masters")).small().color(theme::p().bad))
                    .on_hover_text("Enabled plugins whose masters are missing, off or loaded after them. The game starts without them. Hover a marked plugin for why.");
            }
        });
        let mut only_folder = self.plugin_only_folder.clone();
        if let Some(folder) = only_folder.clone() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Plugins in {folder}")).small().color(theme::p().weak));
                if ui.button("Show every plugin").clicked() {
                    only_folder = None;
                    self.plugin_only_folder = None;
                }
            });
        }
        let in_data: HashSet<String> = {
            let names: Vec<String> = self.mods.as_ref().map(|l| l.entries.iter().map(|e| e.name.clone()).collect()).unwrap_or_default();
            self.game().map(|g| names.into_iter().filter(|name| g.data_file(name).is_some()).map(|name| name.to_ascii_lowercase()).collect()).unwrap_or_default()
        };
        // Each entry's origin, in load order; the view order, which a sort changes and nothing else.
        let origins_now: Vec<Option<Origin>> = self
            .mods
            .as_ref()
            .map(|l| {
                l.entries
                    .iter()
                    .map(|e| {
                        let key = e.name.to_ascii_lowercase();
                        let here = in_data.contains(&key);
                        self.plugin_origin(&key, here)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let sorted = self.plugin_sort != PluginSort::Load;
        let view = plugin_view_order(&origins_now, self.plugin_sort);
        let origin_w = (ui.available_width() * 0.28).clamp(64.0, 200.0);
        let mut open_at: Option<Origin> = None;
        let Some(list) = &mut self.mods else {
            ui.label("No plugin list yet: set the game folder first, or start the game once.");
            return;
        };
        ui.add(egui::TextEdit::singleline(&mut self.plugin_find).hint_text("Find a plugin").desired_width(ui.available_width()));
        // The column headings, inset as the rows are. Origin sorts: A to Z, Z to A, load order.
        Frame::new().inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Plugin").small().color(theme::p().weak));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.allocate_ui_with_layout(Vec2::new(origin_w, 18.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(origin_w);
                        let text = match self.plugin_sort {
                            PluginSort::Load => "Origin",
                            PluginSort::OriginUp => "Origin A–Z",
                            PluginSort::OriginDown => "Origin Z–A",
                        };
                        let color = if sorted { theme::p().gold } else { theme::p().weak };
                        let head = ui
                            .add(egui::Label::new(RichText::new(text).small().color(color)).sense(Sense::click()))
                            .on_hover_text("Where the game reads each plugin from. Click to sort by it, again to reverse, and a third time for the load order. Sorting changes only the view, and a sorted list cannot be dragged.")
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if head.clicked() {
                            self.plugin_sort = self.plugin_sort.next();
                        }
                    });
                });
            });
        });
        let find = self.plugin_find.trim().to_ascii_lowercase();
        let present = self.mods_present.clone();
        let is_esm: Vec<bool> = list.entries.iter().map(|e| e.name.to_ascii_lowercase().ends_with(".esm")).collect();
        // Not loading: a master problem, no file the game can open (checked once the files are
        // known), or a header that cannot be read [hypothesis: the engine fails to open it too].
        let files_known = self.master_files_key.is_some();
        let left_out: Vec<bool> = list
            .entries
            .iter()
            .map(|e| {
                let key = e.name.to_ascii_lowercase();
                matches!(self.master_checks.get(&key), Some(crate::modlist::MasterCheck::Problems(_)))
                    || (files_known && !self.plugin_files.contains(&key))
                    || matches!(self.plugin_masters.get(&key), Some(plugins::Masters::Unreadable))
            })
            .collect();
        let active: Vec<bool> = list.entries.iter().map(|e| e.active).collect();
        let load_index = crate::modlist::load_indices(&active, &left_out);
        let n = list.entries.len();
        let is_base: Vec<bool> = list.entries.iter().map(|e| e.name.eq_ignore_ascii_case("FalloutNV.esm")).collect();
        let fixed = is_base.iter().take_while(|b| **b).count();
        let mut moved: Option<(usize, usize)> = None;
        let mut menu: Option<PluginAct> = None;
        egui::ScrollArea::both().id_salt("plugin-rows").auto_shrink([false, false]).show(ui, |ui| {
            let mut rects = Vec::with_capacity(n);
            let mut last_esm = false;
            let mut toggled = false;
            for &i in &view {
                let e = &mut list.entries[i];
                if !find.is_empty() && !e.name.to_ascii_lowercase().contains(&find) {
                    continue;
                }
                if let Some(only) = &only_folder {
                    let key = e.name.to_ascii_lowercase();
                    let in_folder = self.folder_files.get(only).is_some_and(|files| {
                        files.iter().any(|f| f.rsplit(['/', '\\']).next().unwrap_or(f).eq_ignore_ascii_case(&key))
                    });
                    if !in_folder {
                        continue;
                    }
                }
                if !sorted && last_esm && !is_esm[i] {
                    ui.separator();
                }
                last_esm = is_esm[i];
                let base = is_base[i];
                let dragged = self.mods_drag == Some(i);
                let picked = self.plugin_selected.contains(&e.name.to_ascii_lowercase());
                let fill = if dragged || picked { theme::p().selected } else { theme::p().card };
                let stroke = if dragged { Stroke::new(1.0, theme::p().gold_dim) } else { Stroke::NONE };
                let sense = if base { Sense::click() } else { Sense::click_and_drag() };
                let mut name_rect = egui::Rect::NOTHING;
                let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("mod-row", i)).sense(sense), |ui| {
                    let hot = !base && (dragged || ui.response().hovered());
                    Frame::new().fill(fill).stroke(stroke).corner_radius(theme::p().radius(4)).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (grip, _) = ui.allocate_exact_size(Vec2::new(14.0, 18.0), Sense::hover());
                            // No grip while sorted: that list cannot be dragged. The space stays, so the columns line up.
                            if !base && !sorted {
                                let c = if hot { theme::p().gold } else { theme::p().weak };
                                for k in [-4.0, 0.0, 4.0] {
                                    let y = grip.center().y + k;
                                    ui.painter().line_segment([egui::pos2(grip.left() + 1.0, y), egui::pos2(grip.right() - 1.0, y)], Stroke::new(1.5, c));
                                }
                            }
                            let place = if sorted { "Load position. A higher number loads later." } else { "Priority. A plugin lower in this list loads later." };
                            ui.label(RichText::new(format!("{i:02}")).small().monospace().color(theme::p().weak)).on_hover_text(place);
                            match load_index.get(i).copied().flatten() {
                                Some(index) => ui.label(RichText::new(format!("{index:02X}")).monospace().color(theme::p().weak)).on_hover_text("Mod index: the plugin's place among the plugins that load, the first two digits of its form IDs in a save."),
                                None => ui.label(RichText::new("—").monospace().color(theme::p().weak)).on_hover_text("No mod index: this plugin does not load (it is off, its file is not found or cannot be read, it is left out for its masters, or it is past the 255th)."),
                            };
                            if ui.add_enabled(!base, egui::Checkbox::without_text(&mut e.active)).changed() {
                                self.mods_dirty = true;
                                toggled = true;
                                self.picked_plugin = Some(e.name.to_ascii_lowercase());
                                self.mod_find.clear();
                                self.mod_jump = true;
                            }
                            let origin = origins_now[i].as_ref();
                            name_rect = {
                                let grey = !base && !origin.is_some_and(Origin::read);
                                let text = if grey { RichText::new(&e.name).color(theme::p().weak) } else { RichText::new(&e.name) };
                                let rest = (ui.available_width() - origin_w - ui.spacing().item_spacing.x).max(48.0);
                                ui.allocate_ui_with_layout(Vec2::new(rest, 18.0), Layout::top_down(Align::Min), |ui| {
                                    ui.set_width(rest);
                                    let lab = ui.add(egui::Label::new(text).wrap());
                                    if grey {
                                        lab.clone().on_hover_text("Not in a mod that is on, the mods folder, or Data.");
                                    }
                                    lab.rect
                                }).inner
                            };
                            ui.allocate_ui_with_layout(Vec2::new(origin_w, 18.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_width(origin_w);
                                let text = origin.map_or_else(|| "—".to_string(), Origin::label);
                                let shown = if origin.is_some_and(Origin::read) { RichText::new(text).small() } else { RichText::new(text).small().color(theme::p().weak) };
                                ui.add(egui::Label::new(shown).truncate()).on_hover_text(origin_tip(origin));
                            });
                            let key = e.name.to_ascii_lowercase();
                            if !present.is_empty() && !present.contains(&key) {
                                ui.label(RichText::new("missing").small().color(theme::p().bad));
                            }
                            if let Some(have) = folders.get(&key).filter(|v| v.len() > 1) {
                                if let Some(win) = have.last() {
                                    let lost: Vec<&str> = have[..have.len() - 1].iter().map(String::as_str).collect();
                                    let skipped = if lost.len() == 1 {
                                        format!("The copy in {} is skipped.", lost[0])
                                    } else {
                                        format!("The copies in these mods are skipped: {}.", lost.join(", "))
                                    };
                                    ui.label(RichText::new(format!("The copy in {win} is used.")).small().color(theme::p().good)).on_hover_text(note_files(&self.folder_files, win, &e.name));
                                    ui.label(RichText::new(skipped).small().color(theme::p().bad)).on_hover_text(lost.iter().map(|loser| note_files(&self.folder_files, loser, &e.name)).collect::<Vec<_>>().join("\n"));
                                }
                            }
                            if e.active {
                                match checks.get(&key) {
                                    Some(crate::modlist::MasterCheck::Problems(problems)) => {
                                        let names: Vec<&str> = problems.iter().map(|p| p.master()).collect();
                                        let lines: Vec<String> = problems.iter().map(|p| format!("• {}", p.line())).collect();
                                        let tip = format!("The game leaves this plugin out, and any plugin that needs it:\n{}", lines.join("\n"));
                                        warn_mark(ui, theme::p().bad).on_hover_text(&tip);
                                        ui.label(RichText::new(format!("needs {}", names.join(", "))).small().color(theme::p().bad)).on_hover_text(tip);
                                    }
                                    Some(crate::modlist::MasterCheck::CantCheck(why)) => {
                                        ui.label(RichText::new("masters not checked").small().color(theme::p().weak)).on_hover_text(*why);
                                    }
                                    None => {}
                                }
                            }
                        });
                    });
                });
                let resp = row.response;
                let plugin_name = e.name.clone();
                let plugin_on = e.active;
                let has_origin = origins_now[i].is_some();
                resp.container_context_menu(|ui| {
                    Self::plugin_row_menu(ui, &plugin_name, plugin_on, base, i, has_origin, &mut menu);
                });
                if resp.secondary_clicked() && !base {
                    let key = plugin_name.to_ascii_lowercase();
                    if !self.plugin_selected.contains(&key) {
                        self.plugin_selected.clear();
                        self.plugin_selected.insert(key);
                    }
                }
                if !base {
                    if !sorted && resp.drag_started_by(egui::PointerButton::Primary) {
                        self.mods_drag = Some(i);
                    }
                    if resp.clicked() {
                        let key = e.name.to_ascii_lowercase();
                        let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
                        if ctrl {
                            if !self.plugin_selected.insert(key.clone()) {
                                self.plugin_selected.remove(&key);
                            }
                        } else if !resp.interact_pointer_pos().is_some_and(|p| name_rect.contains(p)) {
                            self.plugin_selected.clear();
                            self.plugin_selected.insert(key.clone());
                            self.picked_plugin = Some(key);
                            self.mod_find.clear();
                            self.mod_jump = true;
                        }
                    }
                    if resp.clicked() && resp.interact_pointer_pos().is_some_and(|p| name_rect.contains(p)) {
                        e.active = !e.active;
                        self.mods_dirty = true;
                        toggled = true;
                    }
                    if !sorted {
                        let _ = resp.clone().on_hover_cursor(egui::CursorIcon::Grab);
                    }
                }
                rects.push(resp.rect);
            }
            if let Some(act) = menu.take() {
                match act {
                    PluginAct::Show(index) => {
                        if let Some(name) = list.entries.get(index).map(|e| e.name.to_ascii_lowercase()) {
                            self.picked_plugin = Some(name);
                            self.mod_find.clear();
                            self.mod_jump = true;
                        }
                        open_at = origins_now.get(index).cloned().flatten();
                    }
                    PluginAct::Copy(name) => self.message = Some((format!("Copied {name}."), false)),
                    PluginAct::Selected(on) => {
                        let names = self.plugin_selected.clone();
                        for entry in &mut list.entries {
                            if names.contains(&entry.name.to_ascii_lowercase()) && !entry.name.eq_ignore_ascii_case("FalloutNV.esm") && entry.active != on {
                                entry.active = on;
                                self.mods_dirty = true;
                                toggled = true;
                            }
                        }
                    }
                    PluginAct::All(on) => {
                        for entry in &mut list.entries {
                            if !entry.name.eq_ignore_ascii_case("FalloutNV.esm") && entry.active != on {
                                entry.active = on;
                                self.mods_dirty = true;
                                toggled = true;
                            }
                        }
                    }
                }
            }
            if toggled {
                let homes = self.plugin_home.clone();
                let active_now: HashSet<String> = list.entries.iter().filter(|e| e.active).map(|e| e.name.to_ascii_lowercase()).collect();
                for row in &mut self.mod_rows {
                    let has = homes.values().any(|folder| folder == &row.name);
                    if !has {
                        continue;
                    }
                    row.on = homes.iter().any(|(plugin, folder)| folder == &row.name && active_now.contains(plugin));
                }
                let rows: Vec<(String, bool)> = self.mod_rows.iter().map(|r| (r.name.clone(), r.on)).collect();
                self.clashes = clash_notes(&rows, &self.folder_files);
            }
            if !find.is_empty() || only_folder.is_some() || sorted {
                return;
            }
            let Some(from) = self.mods_drag else { return };
            let ctx = ui.ctx().clone();
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let Some(pos) = ctx.pointer_latest_pos() else { return };
            let centers: Vec<f32> = rects.iter().map(|r| r.center().y).collect();
            let gap = insertion_index(&centers, pos.y).max(fixed);
            if let (Some(first), Some(last)) = (rects.first(), rects.last()) {
                let y = if gap < rects.len() { rects[gap].top() - ui.spacing().item_spacing.y / 2.0 } else { last.bottom() + ui.spacing().item_spacing.y / 2.0 };
                ui.painter().line_segment([egui::pos2(first.left(), y), egui::pos2(first.right(), y)], Stroke::new(2.0, theme::p().gold));
            }
            let clip = ui.clip_rect();
            let edge = 36.0;
            if pos.y < clip.top() + edge {
                ui.scroll_with_delta(Vec2::new(0.0, 8.0));
            } else if pos.y > clip.bottom() - edge {
                ui.scroll_with_delta(Vec2::new(0.0, -8.0));
            }
            ctx.request_repaint();
            if !ctx.input(|i| i.pointer.any_down()) {
                self.mods_drag = None;
                let to = move_target(from, gap);
                if to != from {
                    moved = Some((from, to));
                }
            }
        });
        if let Some((from, to)) = moved {
            let e = list.entries.remove(from);
            list.entries.insert(to, e);
            self.mods_dirty = true;
        }
        if let Some(origin) = open_at {
            self.open_origin(&origin);
        }
    }

    /// Add a folder, a loose plugin, or an archive. An installer that needs a choice opens a window.
    fn installer_window(&mut self, ctx: &egui::Context) {
        // While the wizard's copy runs, the strip above the list shows it; the window comes back
        // if the copy fails.
        if self.install_running() {
            return;
        }
        let decision = {
            let Some(w) = self.wizard.as_mut() else { return };
            crate::fomod::draw(ctx, w)
        };
        match decision {
            Some(crate::fomod::Decision::Cancel) => {
                if let Some(w) = self.wizard.take() {
                    w.forget_images(ctx);
                    w.discard();
                }
            }
            Some(crate::fomod::Decision::Install) => {
                let Some(home) = self.home.clone() else { return };
                let mods = home.mods().to_path_buf();
                let recycle = self.recycle_dir().ok();
                let Some(w) = self.wizard.as_mut() else { return };
                let plan = match w.take_plan() {
                    Ok(plan) => plan,
                    Err(e) => {
                        w.error = Some(e);
                        return;
                    }
                };
                w.error = None;
                // The wizard and its files stay until the copy has worked: a failed one can be tried again.
                let source = self.install_source.clone().unwrap_or_default();
                let label = plan.name.clone();
                let step = InstallStep::Place { from: PlaceFrom::Wizard, source };
                self.spawn_install(label, step, move || {
                    let placed = match recycle {
                        Some(recycle) => crate::fomod::replace_plan(&mods, &plan, &recycle),
                        None => crate::fomod::place_plan(&mods, &plan),
                    };
                    InstallDone::Placed(placed, None)
                });
            }
            None => {}
        }
    }

    fn ask_new_profile(&mut self) {
        self.save_as_profile();
    }

    /// Asks for a path off Windows: the desktop's file dialog on a thread of its own, or `ask`
    /// itself (the path box) where there is none (macOS; `system_dialog.rs`). While a dialog is
    /// open the buttons start no second one.
    fn ask_path(&mut self, ask: PathBox<PathFor>) {
        if self.path_dialog.is_some() {
            return;
        }
        if cfg!(target_os = "macos") {
            self.path_box = Some(ask);
            return;
        }
        // The text the box would open with is where the dialog starts, when it is a full path.
        let start = Some(PathBuf::from(ask.text.trim())).filter(|p| p.is_absolute());
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let commands = system_dialog::dialog_commands(ask.kind, &ask.title, start.as_deref(), &desktop);
        match system_dialog::Dialog::start(commands) {
            Ok(dialog) => {
                self.path_box = None;
                self.path_dialog = Some((dialog, ask));
            }
            Err(_) => self.path_box = Some(ask),
        }
    }

    /// The file dialog's answer once it is in, and the path box while one is open: either answer
    /// runs what the picker's answer runs on Windows.
    fn path_box_window(&mut self, ctx: &egui::Context) {
        if let Some((dialog, _)) = &self.path_dialog {
            if !dialog.is_finished() {
                // Nothing else wakes the window when the dialog closes.
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            } else if let Some((dialog, ask)) = self.path_dialog.take() {
                match dialog.answer() {
                    system_dialog::Answer::Picked(path) => self.path_answer(ask.purpose, path),
                    system_dialog::Answer::Cancelled => {}
                    system_dialog::Answer::Failed => self.path_box = Some(ask),
                }
            }
        }
        let Some(open_box) = self.path_box.as_mut() else { return };
        match open_box.show(ctx) {
            path_box::Answer::Open => {}
            path_box::Answer::Cancel => self.path_box = None,
            path_box::Answer::Path(path) => {
                let Some(done) = self.path_box.take() else { return };
                self.path_answer(done.purpose, path);
            }
        }
    }

    /// Runs what a picked path is for, with the guards against a target that changed meanwhile.
    fn path_answer(&mut self, purpose: PathFor, path: PathBuf) {
        match purpose {
            PathFor::InstallMod => self.begin_install(path),
            PathFor::AddTool => self.add_tool(&path),
            PathFor::LocateTool(index, stored) => {
                if self.tools.get(index).is_some_and(|t| t.path.trim() == stored) {
                    self.set_tool_path(index, &path);
                }
            }
            PathFor::ToolEditPath(index) if self.tool_edit == Some(index) => {
                let game_root = self.game().map(|g| g.root);
                self.tool_edit_path = tools::stored_path(&path, game_root.as_deref());
            }
            PathFor::ToolEditPath(_) => {}
            PathFor::ToolEditWorkdir(index) if self.tool_edit == Some(index) => {
                let game_root = self.game().map(|g| g.root);
                self.tool_edit_work = tools::stored_path(&path, game_root.as_deref());
            }
            PathFor::ToolEditWorkdir(_) => {}
            PathFor::IniExe => self.ini.exe = path.display().to_string(),
            PathFor::GameFolder => self.game_edit = path.display().to_string(),
            PathFor::HomeFolder => self.home_pending = Some(home_folder::Pending { to: path, copy: true }),
            PathFor::LauncherExe => self.set_launcher_key("Exe", &path.display().to_string()),
        }
    }

    /// Names a separator in the mod list. A separator is not a mod and it is not installed.
    fn separator_window(&mut self, ctx: &egui::Context) {
        if self.separator_at.is_none() && self.separator_edit.is_none() {
            return;
        }
        let renaming = self.separator_edit.is_some();
        let mut open = true;
        egui::Window::new(if renaming { "Rename separator" } else { "Add separator" })
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .max_size(fit_to_screen(ctx))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(320.0);
                ui.label(RichText::new("A separator. Not a mod, and it holds no plugins or loose files.").small().color(theme::p().weak));
                let edit = ui.add(egui::TextEdit::singleline(&mut self.separator_name).hint_text("Separator name").desired_width(300.0));
                if self.separator_focus {
                    edit.request_focus();
                    self.separator_focus = false;
                }
                ui.horizontal(|ui| {
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.button(if renaming { "Rename" } else { "Add" }).clicked() || (enter && (edit.lost_focus() || edit.has_focus())) {
                        self.commit_separator();
                    }
                    if ui.button("Cancel").clicked() {
                        self.separator_at = None;
                        self.separator_edit = None;
                        self.separator_name.clear();
                    }
                });
            });
        if !open {
            self.separator_at = None;
            self.separator_edit = None;
            self.separator_name.clear();
        }
    }


    fn install_facts(&self) -> crate::fomod::FactsInput {
        let active = self.mods.as_ref().map(|l| l.entries.iter().filter(|e| e.active).map(|e| e.name.clone()).collect()).unwrap_or_default();
        let mut paths = HashSet::new();
        for files in self.folder_files.values() {
            for file in files {
                paths.insert(file.clone());
            }
        }
        crate::fomod::FactsInput { active, present: self.mods_present.clone(), paths }
    }

    /// Plugins of a folder just added get a line. A new folder is on, so those plugins are on.
    /// Without this the folder shows in Mod Order and the plugin list does not change.
    fn adopt_new_plugins(&mut self) {
        let Some(home) = self.home.clone() else { return };
        self.merge_found_mods(&home);
        let mods = home.mods();
        let mut found = Vec::new();
        for row in &self.mod_rows {
            if row.separator {
                continue;
            }
            for (plugin, _) in plugins::plugins_in_tree(&mods.join(&row.name)) {
                found.push((plugin, row.on));
            }
        }
        if self.mods.is_none() {
            let text = std::fs::read_to_string(home.plugins_file()).unwrap_or_default();
            self.mods = Some(plugins::PluginList::parse(&text));
        }
        if let Some(list) = &mut self.mods {
            let names: Vec<String> = found.iter().map(|(n, _)| n.clone()).collect();
            let added = list.add_new(&names);
            for (plugin, on) in &found {
                if *on && added.iter().any(|n| n.eq_ignore_ascii_case(plugin)) {
                    if let Some(e) = list.entries.iter_mut().find(|e| e.name.eq_ignore_ascii_case(plugin)) {
                        e.active = true;
                    }
                }
            }
        }
        for (plugin, _) in &found {
            self.mods_present.insert(plugin.to_ascii_lowercase());
        }
        self.refresh_plugin_notes();
        self.mods_dirty = true;
    }

    fn finish_import(&mut self, result: Result<String, String>) {
        match result {
            Ok(name) => {
                self.page = Page::Mods;
                // Added by the launcher, so on. A mod already listed keeps its tick.
                if !self.mod_rows.iter().any(|r| !r.separator && r.name.eq_ignore_ascii_case(&name)) {
                    self.mod_rows.push(ModRow::module(name.clone(), true));
                }
                self.adopt_new_plugins();
                self.message = Some((format!("Added {name}. Its plugins are in the list. Save to keep that."), false));
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    fn take_dropped(&mut self, ctx: &egui::Context) {
        let n = ctx.input(|i| i.raw.dropped_files.len());
        if n == 0 {
            return;
        }
        // While the theme editor is open, every drop goes to it (src/app/themes.rs).
        if self.drop_on_editor(ctx) {
            return;
        }
        // A folder dropped on the Profiles box is a profile folder, not a mod to install.
        let over_profile = ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| self.profile_rect.contains(p));
        if over_profile {
            let path = ctx.input(|i| {
                i.raw.dropped_files.iter().find_map(|f| {
                    let path = f.path();
                    path.exists().then(|| path.to_path_buf())
                })
            });
            match path {
                Some(_) => {
                    self.message = Some(("Profiles are saved next to the mods folder. That drop was not used as a save location.".into(), false));
                }
                None => self.message = Some(("That drop had no file path.".into(), true)),
            }
            return;
        }
        if let Some(why) = self.install_refused() {
            self.message = Some((why.into(), true));
            return;
        }
        // An install rewrites the lists from the page's rows, so they are read first.
        if self.page != Page::Mods {
            self.page = Page::Mods;
            self.enter_mods();
        }
        if self.warning.pending() {
            self.message = Some(("Dismiss the warning on Mods, then drop the files again.".into(), false));
            return;
        }
        let mut sources = Vec::new();
        for i in 0..n {
            let path = ctx.input(|input| input.raw.dropped_files.get(i).map(|f| f.path().to_path_buf()));
            let Some(path) = path else { continue };
            if path.exists() {
                sources.push(Ok(path));
                continue;
            }
            let loaded = ctx.input(|input| input.raw.dropped_files.get(i).and_then(|f| f.bytes().ok()));
            match loaded {
                Some(bytes) if !bytes.is_empty() => {
                    let name = path.file_name().and_then(|n| n.to_str()).filter(|s| !s.is_empty() && !s.contains("..") && !s.contains('/') && !s.contains('\\')).unwrap_or("dropped.mod");
                    sources.push(write_dropped_bytes(name, &bytes));
                }
                _ => sources.push(Err("That drop had no file path.".into())),
            }
        }
        let mut first = None;
        let mut extra = 0usize;
        let mut failed = None;
        for source in sources {
            match source {
                Ok(path) => {
                    if first.is_none() {
                        first = Some(path);
                    } else {
                        extra += 1;
                    }
                }
                Err(e) => failed = Some(e),
            }
        }
        if let Some(path) = first {
            self.page = Page::Mods;
            self.begin_install(path);
        }
        if extra > 0 {
            self.message = Some(("Install this one first. Drop the next after it.".into(), false));
        } else if let Some(e) = failed {
            self.message = Some((e, true));
        }
    }

    /// Opens Quick Install. OK and Manual are the only ways anything is copied; the archive is
    /// kept in Downloads only once its install succeeds (`note_install`).
    fn begin_install(&mut self, path: PathBuf) {
        if let Some(why) = self.install_refused() {
            self.message = Some((why.into(), true));
            return;
        }
        if path.as_os_str().is_empty() || !path.exists() {
            self.message = Some(("That path was not found.".into(), true));
            return;
        }
        let typed = std::mem::take(&mut self.install_name);
        let stem = path.file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or("mod").to_string();
        let name = if typed.trim().is_empty() { stem.clone() } else { typed.trim().to_string() };
        let mut suggestions = Vec::new();
        if !name.eq_ignore_ascii_case(&stem) {
            suggestions.push(name.clone());
        }
        suggestions.push(stem);
        self.quick = Some(QuickAsk { source: path, name, suggestions });
    }

    fn quick_window(&mut self, ctx: &egui::Context) {
        if self.quick.is_none() {
            return;
        }
        let mut open = true;
        let mut manual = false;
        let mut ok = false;
        let mut cancel = false;
        egui::Window::new("Quick Install")
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .max_size(fit_to_screen(ctx))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(420.0);
                let quick = self.quick.as_mut().unwrap();
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut quick.name).desired_width(300.0));
                });
                let suggestions = quick.suggestions.clone();
                let current = quick.name.clone();
                if suggestions.len() > 1 {
                    egui::ComboBox::from_id_salt("quick-name").width(300.0).selected_text(&current).show_ui(ui, |ui| {
                        for name in suggestions {
                            if ui.selectable_label(current == name, &name).clicked() {
                                self.quick.as_mut().unwrap().name = name;
                            }
                        }
                    });
                }
                ui.horizontal(|ui| {
                    if ui.button("Manual").on_hover_text("Shows the archive. You choose the data folder. Nothing is copied until OK.").clicked() {
                        manual = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                        if ui.button("OK").clicked() {
                            ok = true;
                        }
                    });
                });
            });
        if manual {
            self.open_manual_from_quick();
        } else if ok {
            self.accept_quick();
        } else if cancel || !open {
            self.quick = None;
        }
    }

    /// Quick Install's OK: the checks here, then the archive is unpacked off the UI thread
    /// (`after_stage` goes on with it).
    fn accept_quick(&mut self) {
        let Some(quick) = self.quick.take() else { return };
        let facts = match self.prepare_stage(&quick.source, &quick.name) {
            Ok(facts) => facts,
            Err(e) => {
                self.quick = Some(quick);
                self.message = Some((e, true));
                return;
            }
        };
        let src = quick.source.clone();
        let label = file_label(&src);
        self.spawn_install(label, InstallStep::Unpack { quick }, move || InstallDone::Staged(crate::fomod::stage(&src, facts)));
    }

    /// Quick Install's Manual: the archive is unpacked off the UI thread, then Manual opens.
    fn open_manual_from_quick(&mut self) {
        let Some(quick) = self.quick.take() else { return };
        let src = quick.source.clone();
        let label = file_label(&src);
        self.spawn_install(label, InstallStep::Open { quick }, move || InstallDone::Opened(crate::fomod::open_manual(&src)));
    }

    /// An install's work runs on a thread of its own; `poll_install` takes its result.
    fn spawn_install(&mut self, label: String, step: InstallStep, work: impl FnOnce() -> InstallDone + Send + 'static) {
        let progress = crate::fomod::Progress::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let theirs = progress.clone();
        std::thread::spawn(move || {
            let done = crate::fomod::with_progress(&theirs, work);
            let _ = tx.send(done);
        });
        self.install_job = Some(InstallJob { label, progress, rx, step });
    }

    /// An install step running off the UI thread.
    fn install_running(&self) -> bool {
        self.install_job.is_some()
    }

    /// An install is under way: running, or waiting for the player (Quick Install, the wizard,
    /// Manual, the loose-file question, the folder pick). A second one is not started meanwhile.
    fn install_pending(&self) -> bool {
        self.install_running() || self.quick.is_some() || self.manual.is_some() || self.wizard.is_some() || self.held.is_some() || self.root_ask.is_some()
    }

    /// Work off the UI thread that closing the window would cut short: an install, a Downloads copy.
    fn jobs_busy(&self) -> bool {
        !self.keep_jobs.is_empty() || self.install_running()
    }

    /// Why no install can start now, if one cannot.
    fn install_refused(&self) -> Option<&'static str> {
        if self.install_running() {
            Some("An install is running. Wait for it to end.")
        } else if self.install_pending() {
            Some("Finish the open installer first.")
        } else if self.upd.refuses_close() {
            Some("The launcher is installing its update. Install the mod when it is done.")
        } else {
            None
        }
    }

    /// Takes the result of the running install step, if it has ended, and goes on with it.
    fn poll_install(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let Some(job) = &self.install_job else {
            self.install_quitting = None;
            return;
        };
        let done = match job.rx.try_recv() {
            Ok(done) => Some(done),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                let job = self.install_job.take().expect("checked above");
                self.log_mod(&format!("install of {} stopped unexpectedly", job.label));
                // A copy that died may have been between its two renames: put things right now,
                // as a launcher start would (its lock went with the thread).
                let failed = self.recover_installs();
                let what = if failed { "The install stopped unexpectedly. See the message in the mods log.".to_string() } else { "The install stopped unexpectedly. Nothing was added.".to_string() };
                self.message = Some((what, true));
                return;
            }
        };
        let Some(done) = done else {
            // Nothing else wakes the window when the step ends; the bar moves meanwhile.
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        let job = self.install_job.take().expect("checked above");
        // Quit anyway was chosen: an unpack that ended anyway starts nothing more (no copy, no
        // wizard); its temporary folder goes and the window closes. A copy that ended is kept.
        if self.install_quitting.is_some() {
            match done {
                InstallDone::Staged(Ok(staged)) => crate::fomod::discard(&staged_temp(&staged)),
                InstallDone::Opened(Ok((temp, ..))) => crate::fomod::discard(&temp),
                InstallDone::Placed(result, left) => {
                    if let Some(left) = left {
                        self.log_mod(&left);
                    }
                    if let (InstallStep::Place { from, source, .. }, Ok(name)) = (job.step, &result) {
                        if let PlaceFrom::Manual(manual) = &from {
                            crate::fomod::discard(&manual.temp);
                        }
                        self.placed(name, &source);
                    }
                }
                InstallDone::Staged(Err(_)) | InstallDone::Opened(Err(_)) => {}
            }
            return;
        }
        match (job.step, done) {
            (InstallStep::Unpack { quick }, InstallDone::Staged(result)) => self.after_stage(quick, result),
            (InstallStep::Open { quick }, InstallDone::Opened(result)) => match result {
                Ok((temp, top, tree)) => {
                    self.manual = Some(ManualAsk { source: quick.source, temp, top, data_rel: PathBuf::new(), tree, name: quick.name });
                }
                Err(e) if crate::fomod::is_stopped(&e) => self.message = Some((stopped_text(&e), false)),
                Err(e) => {
                    self.quick = Some(quick);
                    self.message = Some((e, true));
                }
            },
            (InstallStep::Place { from, source, .. }, InstallDone::Placed(result, left)) => {
                if let Some(left) = left {
                    self.log_mod(&left);
                }
                self.after_place(ctx, from, source, result);
            }
            _ => self.message = Some(("The install ended in a way the launcher did not expect. Nothing was added.".into(), true)),
        }
    }

    /// The unpack ended: go on as the archive asks (a copy, the wizard, a question), or say why not.
    fn after_stage(&mut self, quick: QuickAsk, result: Result<crate::fomod::Staged, String>) {
        let staged = match result {
            Ok(staged) => staged,
            Err(e) if crate::fomod::is_stopped(&e) => {
                self.message = Some((stopped_text(&e), false));
                return;
            }
            Err(e) => {
                self.quick = Some(quick);
                self.message = Some((e, true));
                return;
            }
        };
        // An empty name keeps the archive's own, as before the install ran off the UI thread.
        let preferred = match quick.name.trim() {
            "" => Ok(String::new()),
            name => Self::one_name(name),
        };
        let preferred = match preferred {
            Ok(name) => name,
            Err(e) => {
                self.message = Some((e, true));
                crate::fomod::discard(&staged_temp(&staged));
                return;
            }
        };
        match self.use_staged(staged, preferred, quick.source) {
            Ok(()) => {
                if self.install_warn.is_empty() && self.root_ask.is_none() && self.wizard.is_some() {
                    self.message = Some(("Choose what to install.".into(), false));
                }
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    /// A copy into the mods folder ended.
    fn after_place(&mut self, ctx: &egui::Context, from: PlaceFrom, source: PathBuf, result: Result<String, String>) {
        match (from, result) {
            (PlaceFrom::Wizard, Ok(name)) => {
                if let Some(w) = self.wizard.take() {
                    if let Err(e) = self.store_choices(&w) {
                        eprintln!("launcher: the installer's choices were not kept: {e}");
                    }
                    w.forget_images(ctx);
                    w.discard();
                }
                self.install_source = None;
                self.placed(&name, &source);
            }
            (PlaceFrom::Wizard, Err(e)) => match self.wizard.as_mut() {
                Some(w) if crate::fomod::is_stopped(&e) => w.error = Some(stopped_text(&e)),
                Some(w) => w.error = Some(e),
                None => self.message = Some((e, true)),
            },
            (PlaceFrom::Manual(manual), Ok(name)) => {
                crate::fomod::discard(&manual.temp);
                self.placed(&name, &source);
            }
            (PlaceFrom::Manual(manual), Err(e)) => {
                let stopped = crate::fomod::is_stopped(&e);
                self.message = Some((if stopped { stopped_text(&e) } else { e }, !stopped));
                self.manual = Some(*manual);
            }
            (PlaceFrom::Quick, Ok(name)) => self.placed(&name, &source),
            (PlaceFrom::Quick, Err(e)) if crate::fomod::is_stopped(&e) => self.message = Some((stopped_text(&e), false)),
            (PlaceFrom::Quick, Err(e)) => self.message = Some((e, true)),
        }
    }

    /// A mod is in the mods folder: what every installer does then.
    fn placed(&mut self, name: &str, source: &Path) {
        if !source.as_os_str().is_empty() {
            self.note_install(name, source);
        }
        self.log_mod(&format!("installed {name}"));
        self.finish_import(Ok(name.to_string()));
    }

    fn manual_window(&mut self, ctx: &egui::Context) {
        if self.manual.is_none() {
            return;
        }
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        let mut pick: Option<String> = None;
        let mut up = false;
        let valid = self.manual.as_ref().is_some_and(|m| crate::fomod::data_valid(&m.tree));
        let can_up = self.manual.as_ref().is_some_and(|m| !m.data_rel.as_os_str().is_empty());
        let list_h = (ctx.viewport_rect().height() * 0.45).clamp(140.0, 420.0);
        egui::Window::new("Install Mods")
            .collapsible(false)
            .resizable(true)
            .constrain(true)
            .default_width(520.0)
            .max_size(fit_to_screen(ctx))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(460.0);
                ui.set_min_height(280.0);
                let manual = self.manual.as_mut().unwrap();
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut manual.name).desired_width(340.0));
                });
                ui.label(RichText::new("Content").small().color(theme::p().weak));
                egui::ScrollArea::vertical().id_salt("manual-files").max_height(list_h).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut manual.tree.checked, "").changed() {
                            let on = manual.tree.checked;
                            crate::fomod::set_branch(&mut manual.tree, on);
                        }
                        ui.label(RichText::new("<data>").strong());
                        if can_up && ui.small_button("Folder above").on_hover_text("Move <data> up one folder.").clicked() {
                            up = true;
                        }
                    });
                    let mut shown = 0usize;
                    manual_nodes(ui, &mut manual.tree, "", &mut pick, 4, &mut shown);
                });
                if valid {
                    ui.label(RichText::new("The content of <data> looks valid.").small().color(theme::p().good));
                } else {
                    ui.label(RichText::new("The content of <data> does not look valid.").small().color(theme::p().bad));
                }
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                        if ui.button("OK").on_hover_text("Copies the ticked files into the mods folder. The game Data folder is not used.").clicked() {
                            ok = true;
                        }
                    });
                });
            });
        if let Some(rel) = pick {
            self.set_manual_data(PathBuf::from(rel));
        } else if up {
            if let Some(manual) = self.manual.as_ref() {
                let parent = manual.data_rel.parent().map(|p| p.to_path_buf()).unwrap_or_default();
                self.set_manual_data(parent);
            }
        } else if ok {
            self.accept_manual();
        } else if cancel || !open {
            self.discard_manual();
        }
    }

    fn set_manual_data(&mut self, rel: PathBuf) {
        let Some(manual) = self.manual.as_mut() else { return };
        let dir = manual.top.join(&rel);
        if !dir.is_dir() {
            return;
        }
        manual.tree = crate::fomod::scan_manual(&dir);
        manual.data_rel = rel;
    }

    fn discard_manual(&mut self) {
        if let Some(manual) = self.manual.take() {
            crate::fomod::discard(&manual.temp);
        }
    }

    fn accept_manual(&mut self) {
        let Some(manual) = self.manual.take() else { return };
        if !manual.tree.children.iter().any(|c| c.checked) {
            self.message = Some(("Nothing was ticked, so nothing was copied.".into(), true));
            self.manual = Some(manual);
            return;
        }
        let name = match Self::one_name(&manual.name) {
            Ok(name) => name,
            Err(e) => {
                self.message = Some((e, true));
                self.manual = Some(manual);
                return;
            }
        };
        let Some(home) = self.home.clone() else {
            self.message = Some(("No launcher home, so nothing was copied.".into(), true));
            self.manual = Some(manual);
            return;
        };
        let mods = home.mods().to_path_buf();
        let dest = mods.join(&name);
        if dest.exists() {
            self.message = Some(("That folder is already in the mods folder.".into(), true));
            self.manual = Some(manual);
            return;
        }
        if let Err(e) = guard_write(&dest, None) {
            self.message = Some((e.to_string(), true));
            self.manual = Some(manual);
            return;
        }
        let data = manual.top.join(&manual.data_rel);
        let tree = manual.tree.clone();
        let source = manual.source.clone();
        let step = InstallStep::Place { from: PlaceFrom::Manual(Box::new(manual)), source };
        self.spawn_install(name.clone(), step, move || {
            // place_manual checks again that the folder is free: something may have made it since.
            InstallDone::Placed(crate::fomod::place_manual(&mods, &name, &data, &tree), None)
        });
    }

    /// The checks before an archive is unpacked (on the UI thread): the name, the path, not the
    /// game folder or the mods folder; and what the installer's conditions read.
    fn prepare_stage(&mut self, src: &Path, name: &str) -> Result<crate::fomod::FactsInput, String> {
        if self.wizard.is_some() || self.manual.is_some() {
            return Err("Finish the open installer first.".into());
        }
        if !name.trim().is_empty() {
            Self::one_name(name)?;
        }
        self.clear_held();
        if let Some(ask) = self.root_ask.take() {
            crate::fomod::discard(&ask.temp);
        }
        if src.as_os_str().is_empty() || !src.exists() {
            return Err("That path was not found.".into());
        }
        let home = self.home.clone().ok_or("no home folder")?;
        let mods = home.mods().to_path_buf();
        std::fs::create_dir_all(&mods).map_err(|e| format!("{}: {e}", mods.display()))?;
        if let Some(game) = self.game() {
            if let (Ok(s), Ok(g)) = (src.canonicalize(), game.root.canonicalize()) {
                if s == g || s.starts_with(&g) {
                    return Err("That path is in the game folder. It is not copied.".into());
                }
            }
        }
        if let Ok(mods_c) = mods.canonicalize() {
            if let Ok(s) = src.canonicalize() {
                if s == mods_c || s.starts_with(&mods_c) {
                    return Err("That folder is already in the mods folder.".into());
                }
            }
        }
        Ok(self.install_facts())
    }

    /// Go on with an unpacked archive: copy it (after the loose-file question, if it asks one),
    /// open the wizard, or ask which folder is the mod. `preferred` is the name Quick Install had.
    fn use_staged(&mut self, staged: crate::fomod::Staged, preferred: String, source: PathBuf) -> Result<(), String> {
        match staged {
            crate::fomod::Staged::Tree { name, from, temp } => {
                let name = if preferred.is_empty() { name } else { preferred };
                self.offer_tree(name, from, temp, source)
            }
            crate::fomod::Staged::Plan(mut plan) => {
                if !preferred.is_empty() {
                    plan.name = preferred;
                }
                self.offer_plan(plan, source)
            }
            crate::fomod::Staged::Wizard(mut w) => {
                if !preferred.is_empty() {
                    w.folder_name = preferred;
                }
                self.prime_wizard(&mut w);
                self.install_source = Some(source);
                self.wizard = Some(w);
                Ok(())
            }
            crate::fomod::Staged::ChooseRoot { name, roots, temp } => {
                let name = if preferred.is_empty() { name } else { preferred };
                self.root_ask = Some(RootAsk { name, roots, temp, source });
                self.message = Some(("That archive has more than one folder that could be the mod. Pick one.".into(), false));
                Ok(())
            }
        }
    }

    fn write_mod_order(&self) -> Result<(), String> {
        let home = self.home.as_ref().ok_or("no home folder")?;
        let game = self.game();
        std::fs::create_dir_all(&home.root).map_err(|e| format!("{}: {e}", home.root.display()))?;
        for (file, body) in [("mod-order.txt", Self::modlist_text(&self.mod_rows)), (HOME_LOCKS, Self::locks_text(&self.mod_rows))] {
            let path = home.root.join(file);
            guard_write(&path, game.as_ref()).map_err(|e| e.to_string())?;
            std::fs::write(&path, body).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }

    fn apply_mods(&mut self) -> Result<(), String> {
        self.save_mods()?;
        self.mods_dirty = false;
        Ok(())
    }

    fn set_mod_on(&mut self, index: usize, on: bool) {
        let Some(row) = self.mod_rows.get(index) else { return };
        if row.separator || row.on == on {
            return;
        }
        let folder = row.name.clone();
        self.mod_rows[index].on = on;
        let keys: HashSet<String> = self.plugin_home.iter().filter(|(_, owned)| *owned == &folder).map(|(key, _)| key.clone()).collect();
        // A plugin already in the game Data folder stays on when this folder is turned off.
        let in_data: HashSet<String> = self.game().map(|g| keys.iter().filter(|name| g.data_file(name).is_some()).cloned().collect()).unwrap_or_default();
        if on {
            let remembered = self.plugin_ticks.get(&folder).cloned();
            if let Some(home) = self.home.clone() {
                let mut names: Vec<String> = plugins::plugins_in_tree(&home.mods().join(&folder)).into_iter().map(|(n, _)| n).collect();
                let gone = self.mod_missing.contains(&folder.to_ascii_lowercase());
                if gone {
                    names = keys.iter().cloned().collect();
                }
                if let Some(list) = &mut self.mods {
                    // A missing mod's plugins have no file: only lines already there are ticked.
                    if !gone {
                        list.add_new(&names);
                    }
                    for entry in &mut list.entries {
                        let key = entry.name.to_ascii_lowercase();
                        if !names.iter().any(|n| n.eq_ignore_ascii_case(&key)) {
                            continue;
                        }
                        let restore = remembered.as_ref().is_none_or(|set| set.is_empty() || set.iter().any(|n| n.eq_ignore_ascii_case(&entry.name)));
                        entry.active = restore;
                    }
                }
            }
        } else if let Some(list) = &mut self.mods {
            // Unticking a mod unticks its plugins and leaves them in the load order.
            let mut remembered = HashSet::new();
            for entry in &mut list.entries {
                if entry.name.eq_ignore_ascii_case("FalloutNV.esm") {
                    continue;
                }
                let key = entry.name.to_ascii_lowercase();
                if keys.contains(&key) && !in_data.contains(&key) {
                    if entry.active {
                        remembered.insert(entry.name.clone());
                    }
                    entry.active = false;
                }
            }
            self.plugin_ticks.insert(folder.clone(), remembered);
        } else {
            self.plugin_ticks.insert(folder.clone(), HashSet::new());
        }
        self.mods_dirty = true;
        self.recompute_clashes();
    }

    fn shared_paths(&self, name: &str) -> String {
        shared_paths_text(&self.clashes, name)
    }

    #[allow(clippy::too_many_arguments)]
    fn mod_row_menu(ui: &mut egui::Ui, _on: bool, index: usize, count: usize, shared: bool, locked: bool, separator: bool, folded: bool, fold_all: (bool, bool), filtering: bool, paths: &str, can_undo: bool, act: &mut Option<ModAct>) {
        if can_undo && ui.button("Undo last drag").clicked() {
            *act = Some(ModAct::Undo);
            ui.close();
        }
        if separator {
            if ui.button("Separator above").on_hover_text("Puts a named separator above this row.").clicked() {
                *act = Some(ModAct::Separator(index, true));
                ui.close();
            }
            if ui.button("Separator below").on_hover_text("Puts a named separator below this row.").clicked() {
                *act = Some(ModAct::Separator(index, false));
                ui.close();
            }
            if ui.button("Make mod below").on_hover_text("Turns loose files in Overwrite into a mod under this row. The game folder is not used.").clicked() {
                *act = Some(ModAct::MakeBelow(index));
                ui.close();
            }
            if ui.button(if folded { "Expand separator" } else { "Collapse separator" }).on_hover_text("Or click the arrow on the row.").clicked() {
                *act = Some(ModAct::Fold(index));
                ui.close();
            }
            Self::fold_all_items(ui, fold_all, act);
            if ui.button("Colour…").on_hover_text("This separator's own colour. Default is the page's gold.").clicked() {
                *act = Some(ModAct::Colour(index));
                ui.close();
            }
            if ui.button("Rename…").on_hover_text("Or double-click the separator.").clicked() {
                *act = Some(ModAct::RenameSeparator(index));
                ui.close();
            }
            if ui.button("Remove…").clicked() {
                *act = Some(ModAct::Recycle(index));
                ui.close();
            }
            return;
        }
        if ui.button("Enable selected").clicked() {
            *act = Some(ModAct::SetSelected(true));
            ui.close();
        }
        if ui.button("Disable selected").clicked() {
            *act = Some(ModAct::SetSelected(false));
            ui.close();
        }
        if ui.button(if filtering { "Show all plugins" } else { "Show only its plugins" }).on_hover_text("Limits the Plugins tab to the plugins in this mod's folder.").clicked() {
            *act = Some(ModAct::FilterPlugins(index));
            ui.close();
        }
        if ui.button("Rename mod…").clicked() {
            *act = Some(ModAct::Rename(index));
            ui.close();
        }
        if ui.button("Remove mod…").clicked() {
            *act = Some(ModAct::Recycle(index));
            ui.close();
        }
        if ui.button("Create backup").on_hover_text("A dated copy of the mod list and the load order. The mod files stay.").clicked() {
            *act = Some(ModAct::Backup);
            ui.close();
        }
        if ui.button("Open in Explorer").clicked() {
            *act = Some(ModAct::Open(index));
            ui.close();
        }
        ui.separator();
        if ui.add_enabled(index > 0, egui::Button::new("Move to top")).clicked() {
            *act = Some(ModAct::Top(index));
            ui.close();
        }
        if ui.add_enabled(index + 1 < count, egui::Button::new("Move to bottom")).clicked() {
            *act = Some(ModAct::Bottom(index));
            ui.close();
        }
        if ui.button("Show conflicts").clicked() {
            *act = Some(ModAct::Overwrites);
            ui.close();
        }
        if ui.add_enabled(shared, egui::Button::new("Copy conflict paths")).clicked() {
            ui.ctx().copy_text(paths.to_string());
            *act = Some(ModAct::Copied(paths.lines().count()));
            ui.close();
        }
        if ui.button(if locked { "Unlock" } else { "Lock" }).on_hover_text("A locked row stays where it is when another row is dragged.").clicked() {
            *act = Some(ModAct::Lock(index));
            ui.close();
        }
        if ui.button("Note…").clicked() {
            *act = Some(ModAct::Note(index));
            ui.close();
        }
        if ui.button("Tags…").on_hover_text("This mod's own labels. They are kept by the launcher, in one file for every profile.").clicked() {
            *act = Some(ModAct::Tags(index));
            ui.close();
        }
        if ui.button("Make mod below").on_hover_text("Turns loose files in Overwrite into a mod under this row. The game folder is not used.").clicked() {
            *act = Some(ModAct::MakeBelow(index));
            ui.close();
        }
        if ui.button("Separator above").on_hover_text("A named line in the mod list. Not a mod.").clicked() {
            *act = Some(ModAct::Separator(index, true));
            ui.close();
        }
        if ui.button("Separator below").on_hover_text("A named line in the mod list. Not a mod.").clicked() {
            *act = Some(ModAct::Separator(index, false));
            ui.close();
        }
        ui.separator();
        Self::fold_all_items(ui, fold_all, act);
    }

    /// The menu's "Collapse all separators" and "Expand all separators". `can` says whether
    /// any separator is open (collapse) and whether any is collapsed (expand); an item that
    /// would change nothing is greyed. Both act on the whole list, filtered-out rows too.
    fn fold_all_items(ui: &mut egui::Ui, can: (bool, bool), act: &mut Option<ModAct>) {
        if ui.add_enabled(can.0, egui::Button::new("Collapse all separators")).on_hover_text("Every separator in the list, also the ones a filter hides.").clicked() {
            *act = Some(ModAct::FoldAll(true));
            ui.close();
        }
        if ui.add_enabled(can.1, egui::Button::new("Expand all separators")).on_hover_text("Every separator in the list, also the ones a filter hides.").clicked() {
            *act = Some(ModAct::FoldAll(false));
            ui.close();
        }
    }

    fn apply_mod_act(&mut self, act: ModAct) {
        match act {
            ModAct::Open(index) => self.open_mod_folder(index),
            ModAct::FilterPlugins(index) => {
                if let Some(name) = self.mod_rows.get(index).map(|r| r.name.clone()) {
                    self.plugin_only_folder = if self.plugin_only_folder.as_deref() == Some(name.as_str()) { None } else { Some(name) };
                }
            }
            ModAct::Top(index) => self.move_mod_row(index, 0),
            ModAct::Bottom(index) => {
                let last = self.mod_rows.len().saturating_sub(1);
                self.move_mod_row(index, last);
            }
            ModAct::Overwrites => {
                self.right_tab = TAB_CONFLICTS;
                self.conflicts_selected_only = true;
            }
            ModAct::Copied(n) => self.message = Some((format!("Copied {n} conflict paths."), false)),
            ModAct::Rename(index) => {
                if let Some(name) = self.mod_rows.get(index).map(|r| r.name.clone()) {
                    self.mod_rename_text = name;
                    self.mod_rename = Some(index);
                    self.mod_recycle = None;
                }
            }
            ModAct::Recycle(index) => {
                self.mod_recycle = Some(index);
                self.mod_rename = None;
            }
            ModAct::Lock(index) => {
                if let Some(row) = self.mod_rows.get_mut(index) {
                    if !row.separator {
                        row.locked = !row.locked;
                        self.mods_dirty = true;
                    }
                }
            }
            ModAct::Note(index) => {
                if let Some(name) = self.mod_rows.get(index).filter(|r| !r.separator).map(|r| r.name.clone()) {
                    self.mod_note = self.mod_note_path(&name).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
                    self.mod_note_for = Some(name);
                }
            }
            ModAct::Separator(index, above) => {
                self.separator_edit = None;
                self.separator_at = Some(index);
                self.separator_above = above;
                self.separator_name.clear();
                self.separator_focus = true;
            }
            ModAct::RenameSeparator(index) => {
                if let Some(name) = self.mod_rows.get(index).filter(|r| r.separator).map(|r| r.name.clone()) {
                    self.separator_at = None;
                    self.separator_edit = Some(index);
                    self.separator_name = name;
                    self.separator_focus = true;
                }
            }
            ModAct::MakeBelow(index) => self.make_mod_below(index),
            ModAct::Tags(index) => {
                if let Some(name) = self.mod_rows.get(index).filter(|r| !r.separator).map(|r| r.name.clone()) {
                    self.tags_edit = self.mod_tags.get(&name.to_ascii_lowercase()).map(|tags| tags.join(", ")).unwrap_or_default();
                    let files = self.folder_files.get(&name).cloned().unwrap_or_default();
                    let roots = self.home.as_ref().map(|home| top_level_names(&home.mods().join(&name))).unwrap_or_default();
                    let kind = self.folder_types.get(&name).copied().unwrap_or("");
                    self.tags_suggested = suggested_tags(kind, &files, &roots);
                    self.tags_for = Some(name);
                    self.mod_note_for = None;
                    self.mod_rename = None;
                    self.mod_recycle = None;
                }
            }
            ModAct::Fold(index) => {
                if let Some(row) = self.mod_rows.get_mut(index).filter(|r| r.separator) {
                    row.collapsed = !row.collapsed;
                    self.mods_dirty = true;
                }
            }
            ModAct::FoldAll(collapsed) => {
                if fold_all(&mut self.mod_rows, collapsed) {
                    self.mods_dirty = true;
                }
            }
            ModAct::Colour(index) => {
                if let Some(row) = self.mod_rows.get(index).filter(|r| r.separator) {
                    let [red, green, blue, _] = row.colour.map(|[r, g, b]| [r, g, b, 0xFF]).unwrap_or_else(|| theme::p().separator.to_srgba_unmultiplied());
                    self.sep_colour_edit = [red, green, blue];
                    self.sep_colour_for = Some(row.name.clone());
                }
            }
            ModAct::Undo => self.undo_last_drag(),
            ModAct::SetSelected(on) => self.set_selected_mods(on),
            ModAct::Backup => self.save_dated_backup(),
        }
    }

    fn move_mod_row(&mut self, from: usize, to: usize) {
        if from >= self.mod_rows.len() || to >= self.mod_rows.len() {
            return;
        }
        let prior = self.mod_rows.clone();
        let next = reorder_mods(&prior, from, to);
        if next.iter().map(|r| &r.name).eq(prior.iter().map(|r| &r.name)) {
            return;
        }
        self.drag_undo = Some(prior);
        self.mod_rows = next;
        self.mod_drag = None;
        self.mods_dirty = true;
        self.recompute_clashes();
    }

    fn open_mod_folder(&mut self, index: usize) {
        let Some(name) = self.mod_rows.get(index).map(|r| r.name.clone()) else { return };
        let Some(home) = &self.home else { return };
        if Self::one_name(&name).is_err() {
            self.message = Some(("That folder was not opened.".into(), true));
            return;
        }
        let dir = home.mods().join(&name);
        if dir.is_dir() {
            launch::open_folder(&dir);
        } else {
            self.message = Some((format!("{name} is not in the mods folder."), true));
        }
    }

    fn mod_rename_line(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.mod_rename else { return };
        let Some(current) = self.mod_rows.get(index).map(|r| r.name.clone()) else {
            self.mod_rename = None;
            return;
        };
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.mod_rename_text).hint_text(&current).desired_width(ui.available_width() - 150.0));
            if ui.button("Rename").clicked() {
                self.rename_mod_at(index);
            }
            if ui.button("Cancel").clicked() {
                self.mod_rename = None;
            }
        });
    }

    /// The colour picker for a separator, open from its Colour… menu item. A change takes
    /// effect on the row at once and is saved with the list.
    fn sep_colour_line(&mut self, ui: &mut egui::Ui) {
        let Some(name) = self.sep_colour_for.clone() else { return };
        let Some(index) = self.mod_rows.iter().position(|r| r.separator && r.name.eq_ignore_ascii_case(&name)) else {
            self.sep_colour_for = None;
            return;
        };
        let mut default = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Colour for {name}")).small().color(theme::p().weak));
            if ui.color_edit_button_srgb(&mut self.sep_colour_edit).changed() {
                self.mod_rows[index].colour = Some(self.sep_colour_edit);
                self.mods_dirty = true;
            }
            default = ui.button("Default colour").on_hover_text("Back to the page's gold.").clicked();
            if ui.button("Close").clicked() {
                self.sep_colour_for = None;
            }
        });
        if default {
            self.mod_rows[index].colour = None;
            let [red, green, blue, _] = theme::p().separator.to_srgba_unmultiplied();
            self.sep_colour_edit = [red, green, blue];
            self.mods_dirty = true;
        }
    }

    fn mod_recycle_line(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.mod_recycle else { return };
        let Some(name) = self.mod_rows.get(index).map(|r| r.name.clone()) else {
            self.mod_recycle = None;
            return;
        };
        ui.horizontal(|ui| {
            let many = self.mod_selected.len() > 1 && self.mod_selected.contains(&name);
            if many {
                ui.label(RichText::new(format!("Move {} selected mods to {BIN}?", self.mod_selected.len())).small().color(theme::p().bad));
                if ui.button("Move").clicked() {
                    self.remove_selected_mods();
                }
            } else {
                let gone = self.mod_missing.contains(&name.to_ascii_lowercase());
                let question = if gone { format!("Remove {name} from the list?") } else { format!("Move {name} to {BIN}?") };
                ui.label(RichText::new(question).small().color(theme::p().bad));
                if ui.button(if gone { "Remove" } else { "Move" }).clicked() {
                    self.recycle_mod_at(index);
                }
            }
            if ui.button("Cancel").clicked() {
                self.mod_recycle = None;
            }
        });
    }

    fn rename_mod_at(&mut self, index: usize) {
        let Some(from) = self.mod_rows.get(index).map(|r| r.name.clone()) else { return };
        let to = match Self::one_name(&self.mod_rename_text) {
            Ok(name) => name,
            Err(e) => {
                self.message = Some((e, true));
                return;
            }
        };
        // A folder by such a name is not listed as a mod, so the renamed mod would vanish.
        if fnv_install::plugins::not_a_mod_folder(&to) {
            self.message = Some((format!("{to} is a name the game uses for its own folders in the mods folder. Pick another name."), true));
            return;
        }
        if self.mod_rows.iter().enumerate().any(|(i, r)| i != index && !r.separator && r.name.eq_ignore_ascii_case(&to)) {
            self.message = Some((format!("The list already has a mod named {to}. Pick another name."), true));
            return;
        }
        let Some(home) = self.home.clone() else { return };
        // Windows does not rename a folder whose files are open [hypothesis: the game holds
        // mod files open while it runs]; refusing keeps a rename all-or-nothing.
        if self.running() {
            self.message = Some(("The game is running: rename the mod after it closes.".into(), true));
            return;
        }
        match Self::rename_mod_dir(&home.mods(), &from, &to) {
            Ok(()) => {
                // Its note, install source and installer choices follow it. If they cannot,
                // the folder gets its old name back, so nothing is split between two names.
                let recycle = home.root.join("recycle");
                if let Err(e) = crate::modlist::move_mod_meta(&home.root.join("mod-meta"), &recycle, &from, &to) {
                    let back = Self::rename_mod_dir(&home.mods(), &to, &from);
                    self.message = Some((
                        match back {
                            Ok(()) => format!("{from} was not renamed: its notes and install record could not move ({e})."),
                            Err(b) => format!("{from} was renamed to {to}, but its notes and install record could not move ({e}), and the old name could not be put back ({b})."),
                        },
                        true,
                    ));
                    return;
                }
                let not_rewritten = self.rename_in_saved_lists(&home, &from, &to);
                self.forget_mod_plugins(&from);
                self.mod_rows[index].name = to.clone();
                self.mod_selected.rename(&from, &to);
                if self.plugin_only_folder.as_deref() == Some(from.as_str()) {
                    self.plugin_only_folder = Some(to.clone());
                }
                if self.tags_for.as_deref() == Some(from.as_str()) {
                    self.tags_for = Some(to.clone());
                }
                self.mod_rename = None;
                self.mods_dirty = true;
                // The tags follow the folder, and the file is written now: a later scan of it
                // would otherwise find them under the old name.
                let had_tags = self.mod_tags.contains_key(&from.to_ascii_lowercase());
                rekey_tags(&mut self.mod_tags, &from, &to);
                let tags = if had_tags { self.write_mod_tags() } else { Ok(()) };
                self.refresh_plugin_notes();
                self.log_mod(&format!("renamed {from} to {to}"));
                let lists = if not_rewritten.is_empty() { String::new() } else { format!(" These lists could not be fully updated and may still name {from} (fix them by hand or rename back): {}.", not_rewritten.join(", ")) };
                match tags {
                    Ok(()) if not_rewritten.is_empty() => self.message = Some((format!("Renamed {from} to {to}."), false)),
                    Ok(()) => self.message = Some((format!("Renamed {from} to {to}.{lists}"), true)),
                    Err(e) => self.message = Some((format!("Renamed {from} to {to}, but its tags were not saved: {e}.{lists}"), true)),
                }
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    /// Writes the new name into every list kept on disk that names the old one: the home's
    /// `mod-order.txt` and `mod-locks.txt`, and each launcher profile's `modlist.txt` and
    /// `locks.txt` (an MO2 instance's profiles and the dated backups are left as they are).
    /// Otherwise a list opened later would show the old name as a missing mod.
    /// Returns the lists that could not be written. A list and its side file are two writes:
    /// when one of them fails the pair is reported, whichever it was, and nothing is undone
    /// (the folder and its `mod-meta` already carry the new name) [design].
    fn rename_in_saved_lists(&self, home: &EngineHome, from: &str, to: &str) -> Vec<String> {
        let mut failed = Vec::new();
        let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        let mut write_pair = |list: PathBuf, locks: PathBuf, rows: Vec<fnv_install::mod_order::ModLine>| {
            if let Some((list_text, locks_text)) = crate::modlist::rename_in_list(rows, &read(&locks), from, to) {
                let lock_write = if locks_text.is_empty() && !locks.exists() { Ok(()) } else { std::fs::write(&locks, locks_text) };
                if std::fs::write(&list, list_text).is_err() || lock_write.is_err() {
                    failed.push(list.display().to_string());
                }
            }
        };
        let order = home.root.join("mod-order.txt");
        if order.is_file() {
            write_pair(order.clone(), home.root.join(HOME_LOCKS), fnv_install::mod_order::read_mod_order(&read(&order)));
        }
        let profiles = home.root.join("profiles");
        for entry in std::fs::read_dir(&profiles).into_iter().flatten().flatten() {
            let dir = entry.path();
            let list = dir.join("modlist.txt");
            if !dir.is_dir() || !list.is_file() || !self.profile_owned(&dir) {
                continue;
            }
            write_pair(list.clone(), dir.join(PROFILE_LOCKS), fnv_install::mod_order::read_modlist(&read(&list)));
        }
        failed
    }

    /// Drops a removed mod's plugins from [`crate::modlist::MOD_PLUGINS`].
    fn forget_mod_plugins(&mut self, name: &str) {
        let Some(home) = &self.home else { return };
        let path = home.root.join(crate::modlist::MOD_PLUGINS);
        let mut record = crate::modlist::read_mod_plugins(&std::fs::read_to_string(&path).unwrap_or_default());
        if record.remove(&name.to_ascii_lowercase()).is_none() || guard_write(&path, self.game().as_ref()).is_err() {
            return;
        }
        if let Err(e) = write_whole(&path, crate::modlist::mod_plugins_text(&record).as_bytes()) {
            self.message = Some((e.to_string(), true));
        }
    }

    fn recycle_mod_at(&mut self, index: usize) {
        let Some(row) = self.mod_rows.get(index) else { return };
        if row.separator {
            let name = row.name.clone();
            self.mod_rows.remove(index);
            self.mod_selected.remove(&name);
            self.mod_recycle = None;
            self.mods_dirty = true;
            return;
        }
        let name = row.name.clone();
        let Some(home) = self.home.clone() else { return };
        if self.mod_missing.contains(&name.to_ascii_lowercase()) {
            if std::fs::read_dir(home.mods().join(&name)).is_ok() {
                self.merge_found_mods(&home);
                self.mod_recycle = None;
                self.message = Some((format!("{name} is back in the mods folder, so nothing was removed."), false));
                return;
            }
            self.forget_mod_plugins(&name);
            self.mod_rows.remove(index);
            self.mod_selected.remove(&name);
            self.mod_recycle = None;
            self.mod_rename = None;
            self.mods_dirty = true;
            self.refresh_plugin_notes();
            self.drop_gone_plugins();
            self.log_mod(&format!("removed the missing mod {name} from the list"));
            self.message = Some((format!("Removed {name} from the list."), false));
            return;
        }
        let recycle = home.root.join("recycle");
        if self.game().as_ref().is_some_and(|g| self.dir_is_under(&home.root, &g.root))
            || Self::under_original_documents(&home.root)
            || self.dir_is_under(&home.root, &home.mods())
        {
            self.message = Some(("Recycle was not used. The home is in the game folder, the original game's documents, or the mods folder.".into(), true));
            return;
        }
        // The system's bin first, where the player can restore it; the launcher's own recycle
        // folder when the bin refuses (no Trash on that drive, a policy), never a deletion.
        let moved = match Self::trash_mod(&home.mods(), &name) {
            Ok(()) => Ok(format!("Moved {name} to {BIN}.")),
            Err(bin) => Self::move_mod_aside(&home.mods(), &recycle, &name).map(|dest| format!("Could not move {name} to {BIN} ({bin}). Moved it to {} instead.", dest.display())),
        };
        match moved {
            Ok(said) => {
                self.set_mod_on(index, false);
                if self.mod_rows.get(index).is_some_and(|r| r.name == name) {
                    self.mod_rows.remove(index);
                }
                if self.plugin_only_folder.as_deref() == Some(name.as_str()) {
                    self.plugin_only_folder = None;
                }
                self.mod_recycle = None;
                self.mod_rename = None;
                self.forget_mod_plugins(&name);
                self.refresh_plugin_notes();
                self.mod_selected.remove(&name);
                self.log_mod(&format!("removed {name}"));
                self.message = Some((said, false));
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    fn plugin_row_menu(ui: &mut egui::Ui, name: &str, on: bool, base: bool, index: usize, has_origin: bool, act: &mut Option<PluginAct>) {
        let _ = on;
        if ui.add_enabled(!base, egui::Button::new("Enable selected")).clicked() {
            *act = Some(PluginAct::Selected(true));
            ui.close();
        }
        if ui.add_enabled(!base, egui::Button::new("Disable selected")).clicked() {
            *act = Some(PluginAct::Selected(false));
            ui.close();
        }
        if ui.add_enabled(!base, egui::Button::new("Enable all")).on_hover_text("Turns on every plugin except FalloutNV.esm.").clicked() {
            *act = Some(PluginAct::All(true));
            ui.close();
        }
        if ui.add_enabled(!base, egui::Button::new("Disable all")).on_hover_text("Turns off every plugin except FalloutNV.esm.").clicked() {
            *act = Some(PluginAct::All(false));
            ui.close();
        }
        if ui.add_enabled(has_origin, egui::Button::new("Open Origin in Explorer")).on_hover_text("Opens the folder the Origin column names.").clicked() {
            *act = Some(PluginAct::Show(index));
            ui.close();
        }
        ui.separator();
        if ui.button("Copy name").clicked() {
            ui.ctx().copy_text(name.to_string());
            *act = Some(PluginAct::Copy(name.to_string()));
            ui.close();
        }
    }

    fn profile_menu(ui: &mut egui::Ui, owned: bool, act: &mut Option<ProfileAct>) {
        if ui.button("Open folder").clicked() {
            *act = Some(ProfileAct::Open);
            ui.close();
        }
        if ui.add_enabled(owned, egui::Button::new("Duplicate")).on_hover_text("Copies the four list files. A dropped folder is left as it was.").clicked() {
            *act = Some(ProfileAct::Duplicate);
            ui.close();
        }
        if ui.add_enabled(owned, egui::Button::new("Rename to the typed name")).on_hover_text("Uses the name in the box. A dropped folder is left as it was.").clicked() {
            *act = Some(ProfileAct::Rename);
            ui.close();
        }
        if ui.add_enabled(owned, egui::Button::new("Delete…")).on_hover_text("Removes this profile folder. Mod folders stay.").clicked() {
            *act = Some(ProfileAct::DeleteAsk);
            ui.close();
        }
    }

    fn profile_owned(&self, dir: &Path) -> bool {
        let Some(home) = &self.home else { return false };
        Self::profile_is_under(dir, &home.root.join("profiles"))
    }

    fn run_profile_act(&mut self, act: ProfileAct) {
        match act {
            ProfileAct::Open => self.open_picked_profile(),
            ProfileAct::Duplicate => self.duplicate_picked_profile(),
            ProfileAct::Rename => self.rename_picked_profile(),
            ProfileAct::DeleteAsk => {
                if self.profile_pick.is_some() {
                    self.profile_delete_ask = true;
                }
            }
        }
    }

    fn picked_profile_dir(&self) -> Option<PathBuf> {
        let name = self.profile_pick.as_ref()?;
        self.profile_choices.iter().find(|(n, _)| n == name).map(|(_, p)| p.clone())
    }

    fn open_picked_profile(&mut self) {
        let Some(dir) = self.picked_profile_dir() else {
            self.message = Some(("Choose a profile.".into(), true));
            return;
        };
        if dir.is_dir() {
            launch::open_folder(&dir);
        } else {
            self.message = Some(("That profile folder was not found.".into(), true));
        }
    }

    fn duplicate_picked_profile(&mut self) {
        let Some(from) = self.picked_profile_dir() else {
            self.message = Some(("Choose a profile.".into(), true));
            return;
        };
        let Some(home) = self.home.clone() else { return };
        if !self.profile_owned(&from) {
            self.message = Some(("That profile is only read. It was not copied.".into(), true));
            return;
        }
        let current = self.profile_pick.clone().unwrap_or_default();
        let typed = Self::profile_folder_name(&self.profile_name).ok();
        let name = match typed.filter(|n| !n.eq_ignore_ascii_case(&current)) {
            Some(name) => name,
            None => match Self::profile_folder_name(&format!("{current} copy")) {
                Ok(name) => name,
                Err(_) => {
                    self.message = Some(("Type a new name for the copy.".into(), true));
                    return;
                }
            },
        };
        let dest = home.root.join("profiles").join(&name);
        if self.profile_dir_refused(&dest, &home) {
            return;
        }
        match Self::copy_profile_lists(&from, &dest) {
            Ok(()) => {
                let parent = home.root.join("profiles");
               self.profile_choices = Self::profile_folders(&parent);
                self.profile_pick = Some(name.clone());
                self.profile_name = name.clone();
                self.message = Some((format!("Copied the lists to {name}."), false));
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    fn rename_picked_profile(&mut self) {
        let Some(from) = self.picked_profile_dir() else {
            self.message = Some(("Choose a profile.".into(), true));
            return;
        };
        let Some(home) = self.home.clone() else { return };
        if !self.profile_owned(&from) {
            self.message = Some(("That profile is only read. It was not renamed.".into(), true));
            return;
        }
        let name = match Self::profile_folder_name(&self.profile_name) {
            Ok(name) => name,
            Err(e) => {
                self.message = Some((e, true));
                return;
            }
        };
        let current = self.profile_pick.clone().unwrap_or_default();
        if name.eq_ignore_ascii_case(&current) {
            self.message = Some(("Type a new name first.".into(), true));
            return;
        }
        let dest = home.root.join("profiles").join(&name);
        if self.profile_dir_refused(&dest, &home) {
            return;
        }
        if dest.exists() {
            self.message = Some(("That profile is already there.".into(), true));
            return;
        }
        match std::fs::rename(&from, &dest) {
            Ok(()) => {
                let parent = home.root.join("profiles");
               self.profile_choices = Self::profile_folders(&parent);
                self.profile_pick = Some(name.clone());
                self.profile_name = name.clone();
                self.message = Some((format!("Renamed the profile to {name}."), false));
            }
            Err(e) => self.message = Some((format!("{}: {e}", from.display()), true)),
        }
    }

    fn delete_picked_profile(&mut self) {
        let Some(dir) = self.picked_profile_dir() else {
            self.profile_delete_ask = false;
            self.message = Some(("Choose a profile.".into(), true));
            return;
        };
        let Some(home) = self.home.clone() else { return };
        self.profile_delete_ask = false;
        if !self.profile_owned(&dir) {
            self.message = Some(("That profile is only read. It was not deleted.".into(), true));
            return;
        }
        match Self::remove_profile_dir(&dir) {
            Ok(()) => {
                let parent = home.root.join("profiles");
               self.profile_choices = Self::profile_folders(&parent);
                self.profile_pick = None;
                self.message = Some(("Deleted that profile. Mod folders were left.".into(), false));
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    fn profile_row(&mut self, ui: &mut egui::Ui) {
        let rows: Vec<(String, bool)> = self.profile_choices.iter().map(|(n, p)| (n.clone(), self.profile_owned(p))).collect();
        let pick_owned = self.profile_pick.as_ref().and_then(|n| rows.iter().find(|(name, _)| name == n).map(|(_, owned)| *owned)).unwrap_or(false);
        let mut act: Option<ProfileAct> = None;
        let mut target: Option<String> = None;
        let block = ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            let heading = ui.add(egui::Label::new(RichText::new("Profiles").small().color(theme::p().accent_text)).sense(Sense::click()));
            heading.on_hover_text("Pick a profile in the list below; right-click one for the rest.").context_menu(|ui| Self::profile_menu(ui, pick_owned, &mut act));
            ui.horizontal_wrapped(|ui| {
                let name_w = (ui.available_width() - 120.0).clamp(80.0, 420.0);
                let name_edit = ui.add(egui::TextEdit::singleline(&mut self.profile_name).hint_text("Name this profile").desired_width(name_w));
                if name_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.ask_new_profile();
                }
                if ui.button("Add profile").on_hover_text("Saves this mod list and load order under that name, in the profiles folder next to mods. Nothing is copied into Data.").clicked() {
                    self.ask_new_profile();
                }
            });
            if let Some(name) = self.profile_replace.clone() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{name} already has a mod list.")).small().color(theme::p().bad));
                    if ui.button("Replace").clicked() {
                        self.write_profile_named(&name);
                    }
                    if ui.button("Cancel").clicked() {
                        self.profile_replace = None;
                    }
                });
            }
            // The Profile tab has the room for a list: a left click picks a profile, a double
            // click loads it, and the buttons under it act on the picked one (right-click too).
            if self.profile_choices.is_empty() {
                ui.label(RichText::new("No profiles yet. Name one above and press Add profile.").small().color(theme::p().weak));
            }
            let mut load = false;
            for (name, owned) in &rows {
                let resp = ui.selectable_label(self.profile_pick.as_deref() == Some(name.as_str()), name);
                if resp.clicked() {
                    self.profile_pick = Some(name.clone());
                    self.profile_name = name.clone();
                    self.profile_delete_ask = false;
                }
                if resp.double_clicked() {
                    load = true;
                }
                let item_name = name.clone();
                let item_owned = *owned;
                resp.on_hover_text("Click to pick, double-click to load. Right-click for the rest.").context_menu(|ui| {
                    target = Some(item_name);
                    Self::profile_menu(ui, item_owned, &mut act);
                });
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let picked = self.profile_pick.is_some();
                if ui.add_enabled(picked, egui::Button::new("Load")).on_hover_text("Puts that profile's mod list and load order on the page. Files stay in the mods folder.").clicked() {
                    load = true;
                }
                if ui.add_enabled(picked, egui::Button::new("Open folder")).clicked() {
                    act = Some(ProfileAct::Open);
                }
                if ui.add_enabled(pick_owned, egui::Button::new("Duplicate")).on_hover_text("Copies the four list files. A dropped folder is left as it was.").clicked() {
                    act = Some(ProfileAct::Duplicate);
                }
                if ui.add_enabled(pick_owned, egui::Button::new("Rename to the typed name")).on_hover_text("Uses the name in the box. A dropped folder is left as it was.").clicked() {
                    act = Some(ProfileAct::Rename);
                }
                if ui.add_enabled(pick_owned, egui::Button::new("Delete…")).on_hover_text("Removes this profile folder. Mod folders stay.").clicked() {
                    act = Some(ProfileAct::DeleteAsk);
                }
            });
            if load && target.is_none() && act.is_none() {
                self.load_chosen_profile();
            }
            if let Some(name) = target.take() {
                self.profile_pick = Some(name);
            }
            if let Some(act) = act.take() {
                self.run_profile_act(act);
            }
            if self.profile_delete_ask {
                let name = self.profile_pick.clone().unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Delete profile {name}?")).small().color(theme::p().bad));
                    if ui.button("Delete").clicked() {
                        self.delete_picked_profile();
                    }
                    if ui.button("Cancel").clicked() {
                        self.profile_delete_ask = false;
                    }
                });
            }
        });
        self.profile_rect = block.response.rect;
    }

    /// Lists profiles in the launcher's profiles folder, next to mods.
    fn refresh_owned_profiles(&mut self) {
        let Some(home) = self.home.clone() else { return };
        let parent = home.root.join("profiles");
        let _ = std::fs::create_dir_all(&parent);
        self.profile_choices = Self::profile_folders(&parent);
    }

    /// Writes the open profile when one is open. Otherwise only the launcher home lists. Data is not linked.
    fn save_open_profile(&mut self) {
        if let Some(dir) = self.picked_profile_dir() {
            if !self.profile_owned(&dir) {
                match self.save_mods() {
                    Ok(()) => {
                        self.mods_dirty = false;
                        self.saved_lists = self.lists_text();
                        self.message = Some(("That profile is only read. The home lists were saved. Nothing was linked into Data.".into(), false));
                    }
                    Err(e) => self.message = Some((e, true)),
                }
                return;
            }
        }
        let Some(name) = self.profile_pick.clone() else {
            match self.save_mods() {
                Ok(()) => {
                    self.mods_dirty = false;
                    self.saved_lists = self.lists_text();
                    self.message = Some(("Lists saved in the launcher home. No profile is open. Nothing was linked into Data.".into(), false));
                }
                Err(e) => self.message = Some((e, true)),
            }
            return;
        };
        self.write_profile_named(&name);
    }

    fn save_as_profile(&mut self) {
        let name = match Self::profile_folder_name(&self.profile_name) {
            Ok(name) => name,
            Err(e) => {
                self.message = Some((e, true));
                return;
            }
        };
        let Some(home) = self.home.clone() else {
            self.message = Some(("No home folder yet.".into(), true));
            return;
        };
        let dir = home.root.join("profiles").join(&name);
        if dir.join("modlist.txt").is_file() && self.profile_replace.as_deref() != Some(name.as_str()) {
            self.profile_replace = Some(name);
            return;
        }
        self.write_profile_named(&name);
    }

    fn write_profile_named(&mut self, name: &str) {
        let Some(home) = self.home.clone() else {
            self.message = Some(("No home folder yet.".into(), true));
            return;
        };
        if self.mod_rows.is_empty() && self.mods.as_ref().is_none_or(|list| list.entries.is_empty()) {
            self.message = Some(("Nothing to save.".into(), true));
            return;
        }
        let parent = home.root.join("profiles");
        let dir = parent.join(name);
        if self.profile_dir_refused(&dir, &home) {
            return;
        }
        if dir.exists() && !self.profile_owned(&dir) {
            self.message = Some(("That profile is only read. It was not written.".into(), true));
            return;
        }
        if self.mods.is_some() {
            if let Err(e) = self.save_mods() {
                self.message = Some((e, true));
                return;
            }
        }
        if dir.join("modlist.txt").is_file() {
            if let Err(e) = crate::modlist::keep_history(&dir, 5) {
                self.message = Some((e, true));
                return;
            }
        }
        if let Err(e) = Self::write_profile_lists(&dir, &self.mod_rows, self.mods.as_ref()) {
            self.message = Some((e, true));
            return;
        }
        if let Err(e) = self.write_profile_side(&dir) {
            self.message = Some((e, true));
            return;
        }
        self.profile_name = name.to_string();
        self.profile_choices = Self::profile_folders(&parent);
        self.profile_pick = Some(name.to_string());
        self.profile_replace = None;
        self.saved_lists = self.lists_text();
        self.mods_dirty = false;
        self.remember_profile(name);
        self.log_mod(&format!("saved profile {name}"));
        self.message = Some((format!("Saved profile {name} next to the mods folder. Nothing was copied into Data."), false));
    }

    fn write_profile_side(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(dir.join("note.txt"), &self.profile_note).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut archives = self.profile_archives.clone();
        archives.sort();
        archives.dedup();
        let body = if archives.is_empty() { String::new() } else { format!("{}\n", archives.join("\n")) };
        std::fs::write(dir.join("archives.txt"), body).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(())
    }

    fn profile_dir_refused(&mut self, dir: &Path, home: &EngineHome) -> bool {
        let game_root = self.game().map(|g| g.root);
        if game_root.as_ref().is_some_and(|root| self.dir_is_under(dir, root)) || Self::under_original_documents(dir) || self.dir_is_under(dir, &home.mods()) {
            self.message = Some(("That profile would be written in the game folder, the original game's documents, or the mods folder. It was not written.".into(), true));
            return true;
        }
        false
    }

    fn dir_is_under(&self, path: &Path, root: &Path) -> bool {
        dir_is_under(path, root)
    }

    /// True when `path` is the original game's documents folder, or inside it.
    fn under_original_documents(path: &Path) -> bool {
        let parts: Vec<String> = path.components().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase()).collect();
        parts.windows(2).any(|pair| pair[0] == "my games" && pair[1] == "falloutnv")
    }

    fn load_chosen_profile(&mut self) {
        let Some(name) = self.profile_pick.clone() else {
            self.message = Some(("Choose a profile.".into(), true));
            return;
        };
        let Some(dir) = self.profile_choices.iter().find(|(n, _)| n == &name).map(|(_, p)| p.clone()) else {
            self.message = Some(("Choose a profile.".into(), true));
            return;
        };
        let mods_text = std::fs::read_to_string(dir.join("modlist.txt")).unwrap_or_default();
        let plugins_text = std::fs::read_to_string(dir.join("plugins.txt")).unwrap_or_default();
        let order_text = std::fs::read_to_string(dir.join("loadorder.txt")).unwrap_or_default();
        if mods_text.trim().is_empty() && plugins_text.trim().is_empty() && order_text.trim().is_empty() {
            self.message = Some(("That profile has no mod list and no load order.".into(), true));
            return;
        }
        // A profile load only puts the lists on the page. It does not link or copy mod files.
        let locks_text = std::fs::read_to_string(dir.join(PROFILE_LOCKS)).unwrap_or_default();
        let profile_mods = Self::profile_page_rows(&mods_text, &locks_text);
        let mut placed = Vec::new();
        let mut missing = 0usize;
        let home_mods = self.home.as_ref().map(|h| h.mods());
        for row in &profile_mods {
            if row.separator {
                placed.push(row.clone());
                continue;
            }
            if Self::find_mod_dir(&dir, &row.name, home_mods.as_deref()).is_none() && home_mods.as_ref().is_none_or(|mods| !mods.join(&row.name).is_dir()) {
                missing += 1;
            }
            placed.push(row.clone());
        }
        let folders = placed.iter().filter(|r| !r.separator).count();
        if !placed.is_empty() {
            let mut rows = Vec::new();
            for row in &self.mod_rows {
                if !placed.iter().any(|p| p.name.eq_ignore_ascii_case(&row.name)) {
                    rows.push(ModRow { name: row.name.clone(), on: row.on, separator: row.separator, locked: row.locked, colour: row.colour, collapsed: row.collapsed });
                }
            }
            rows.extend(placed);
            self.mod_rows = rows;
        }
        let active = Self::profile_plugin_names(&plugins_text);
        let mut order = Self::profile_plugin_names(&order_text);
        if order.is_empty() {
            order = active.clone();
        }
        let active_keys: HashSet<String> = active.iter().map(|n| n.to_ascii_lowercase()).collect();
        if !order.is_empty() || !active.is_empty() {
            let mut entries = Vec::new();
            let mut seen = HashSet::new();
            if !order.iter().any(|n| n.eq_ignore_ascii_case("FalloutNV.esm")) {
                entries.push(plugins::PluginEntry { name: "FalloutNV.esm".into(), active: true });
                seen.insert("falloutnv.esm".to_string());
            }
            for plugin in &order {
                let key = plugin.to_ascii_lowercase();
                if !seen.insert(key.clone()) {
                    continue;
                }
                let on = plugin.eq_ignore_ascii_case("FalloutNV.esm") || active_keys.contains(&key);
                entries.push(plugins::PluginEntry { name: plugin.clone(), active: on });
            }
            if let Some(list) = &self.mods {
                for entry in &list.entries {
                    if seen.insert(entry.name.to_ascii_lowercase()) {
                        entries.push(plugins::PluginEntry { name: entry.name.clone(), active: false });
                    }
                }
            }
            self.mods = Some(plugins::PluginList { entries });
        }
        self.mods_dirty = true;
        self.refresh_plugin_notes();
        self.recompute_clashes();
        self.profile_note = std::fs::read_to_string(dir.join("note.txt")).unwrap_or_default();
        self.profile_archives = std::fs::read_to_string(dir.join("archives.txt")).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        self.saved_lists = self.lists_text();
        self.mods_dirty = false;
        self.remember_profile(&name);
        self.log_mod(&format!("loaded profile {name}"));
        self.message = Some((format!("Loaded {name}: {folders} mods in the list, {missing} missing from the mods folder. Nothing was linked or copied."), false));
    }

    /// The mod folder named `name`: beside the profile, in the mods folder, or inside a folder there.
    fn find_mod_dir(profile_dir: &Path, name: &str, home_mods: Option<&Path>) -> Option<PathBuf> {
        let mut found = Vec::new();
        if let Some(mods) = home_mods {
            found.push(mods.join(name));
            if let Ok(rd) = std::fs::read_dir(mods) {
                // A dot folder is never a mod or a group of mods (the install staging folder).
                for entry in rd.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')) {
                    found.push(entry.path().join(name));
                }
            }
        }
        if let Some(instance) = profile_dir.parent().and_then(|p| p.parent()) {
            if let Some(dir) = Self::instance_subdir(instance, "mod_directory", "mods") {
                found.push(dir.join(name));
            }
            found.push(instance.join("mods").join(name));
        }
        found.into_iter().find(|p| p.is_dir())
    }

    fn instance_subdir(instance: &Path, key: &str, default: &str) -> Option<PathBuf> {
        let rd = std::fs::read_dir(instance).ok()?;
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ini")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Some(raw) = Self::ini_setting(&text, "Settings", key) else { continue };
            let raw = raw.replace("%BASE_DIR%", &instance.to_string_lossy());
            let dir = PathBuf::from(&raw);
            let dir = if dir.is_absolute() { dir } else { instance.join(dir) };
            if dir.is_dir() {
                return Some(dir);
            }
        }
        let fallback = instance.join(default);
        fallback.is_dir().then_some(fallback)
    }

    fn profile_folders(root: &Path) -> Vec<(String, PathBuf)> {
        let mut dirs = vec![root.to_path_buf(), root.join("profiles")];
        if let Some(extra) = Self::profiles_dir_from_settings(root) {
            dirs.push(extra);
        }
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        for dir in dirs {
            if dir.join("modlist.txt").is_file() && seen.insert(dir.clone()) {
                let label = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "profile".into());
                found.push((label, dir));
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                let path = entry.path();
                if path.is_dir() && path.join("modlist.txt").is_file() && seen.insert(path.clone()) {
                    found.push((entry.file_name().to_string_lossy().into_owned(), path));
                }
            }
        }
        found.sort_by_key(|row| row.0.to_ascii_lowercase());
        found
    }

    fn profiles_dir_from_settings(root: &Path) -> Option<PathBuf> {
        let rd = std::fs::read_dir(root).ok()?;
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ini")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Some(raw) = Self::ini_setting(&text, "Settings", "profiles_directory") else { continue };
            let raw = raw.replace("%BASE_DIR%", &root.to_string_lossy());
            let dir = PathBuf::from(&raw);
            let dir = if dir.is_absolute() { dir } else { root.join(dir) };
            if dir.is_dir() {
                return Some(dir);
            }
        }
        None
    }

    fn ini_setting(text: &str, section: &str, key: &str) -> Option<String> {
        let mut here = false;
        for line in text.lines() {
            let t = line.trim();
            if let Some(name) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                here = name.eq_ignore_ascii_case(section);
                continue;
            }
            if !here {
                continue;
            }
            let Some((k, v)) = t.split_once('=') else { continue };
            if !k.trim().eq_ignore_ascii_case(key) {
                continue;
            }
            let v = v.trim();
            let v = v.strip_prefix("@ByteArray(").and_then(|s| s.strip_suffix(')')).unwrap_or(v);
            return Some(v.replace("\\\\", "\\"));
        }
        None
    }

    /// A profile's rows, separators included, the winning folder last on the page. `locks`
    /// is its lock side file's text.
    fn profile_page_rows(text: &str, locks: &str) -> Vec<ModRow> {
        let mut rows = fnv_install::mod_order::read_modlist(text);
        fnv_install::mod_order::apply_side_file(&mut rows, locks);
        rows
    }

    fn lists_text(&self) -> String {
        let mods = format!("{}{}", Self::modlist_text(&self.mod_rows), Self::locks_text(&self.mod_rows));
        let (plugins_text, order) = Self::plugin_list_text(self.mods.as_ref());
        let archives = self.profile_archives.join("\n");
        format!("{mods}\n{plugins_text}\n{order}\n{}\n{archives}", self.profile_note)
    }

    fn remember_profile(&mut self, name: &str) {
        self.set_launcher_key("Profile", name);
    }

    fn log_mod(&self, line: &str) {
        let Some(home) = &self.home else { return };
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = crate::modlist::append_log(&home.logs().join("mods.log"), &format!("{stamp} {line}"));
    }

    /// Picks up new mod folders, their plugins and the profile list, keeping the order of what
    /// is already listed and unsaved drags.
    fn rescan_mods(&mut self) {
        let Some(home) = self.home.clone() else { return };
        let before = self.mod_rows.len();
        let profile_gone = self.refresh_profile_list();
        self.merge_found_mods(&home);
        let new = self.mod_rows.len() - before;
        self.adopt_listed_plugins(&home);
        let mut said = format!("Mod list refreshed: {new} new, {} missing.", self.mod_missing.len());
        if let Some(name) = profile_gone {
            said = format!("Profile {name} is gone, so no profile is open. The lists are still on the page. {said}");
        }
        self.message = Some((said, false));
    }

    /// Gives every plugin the mods now hold a line, and drops the lines of plugins whose files
    /// are gone (not those of a missing mod).
    fn adopt_listed_plugins(&mut self, home: &EngineHome) {
        let present: Vec<String> = match self.game() {
            Some(game) => match plugins::sync(home, &game) {
                Ok(synced) => synced.present,
                Err(e) => {
                    self.message = Some((e.to_string(), true));
                    return;
                }
            },
            None => return,
        };
        self.adopt_present(Some(present));
    }

    /// Reads the profile folders again. Returns the open profile's name when its folder went
    /// away, after closing it so that nothing recreates it.
    fn refresh_profile_list(&mut self) -> Option<String> {
        let root = self.home.as_ref()?.root.join("profiles");
        // By the path as written: a folder that is gone cannot be resolved on disk.
        let mine = |path: &Path| path.starts_with(&root);
        // Lists read from a dropped folder are not the launcher's own: left as they are.
        if !self.profile_choices.is_empty() && !self.profile_choices.iter().any(|(_, path)| mine(path)) {
            return None;
        }
        let dir = self.picked_profile_dir().filter(|dir| mine(dir));
        self.refresh_owned_profiles();
        if dir?.join("modlist.txt").is_file() {
            return None;
        }
        self.profile_delete_ask = false;
        self.profile_replace = None;
        self.profile_pick.take()
    }

    fn merge_found_mods(&mut self, home: &EngineHome) {
        let first = !home.root.join("mod-order.txt").is_file();
        scan::add_found_rows(&mut self.mod_rows, &crate::modlist::mod_folders(&home.mods()).unwrap_or_default(), first);
        self.refresh_plugin_notes();
    }

    fn mod_row_visible(&self, index: usize, find: &str) -> bool {
        let Some(row) = self.mod_rows.get(index) else { return false };
        if row.separator {
            return find.is_empty() && self.mod_filter == 0;
        }
        // A folded separator hides the mods of its group, up to the next separator.
        if folded_below(&self.mod_rows, index) {
            return false;
        }
        if !find.is_empty() {
            let kind = self.folder_types.get(&row.name).copied().unwrap_or("");
            let note = self.mod_notes.get(&row.name).map(String::as_str).unwrap_or("");
            let tagged = self.mod_tags.get(&row.name.to_ascii_lowercase()).is_some_and(|tags| tags.iter().any(|tag| tag.to_ascii_lowercase().contains(find)));
            let hit = row.name.to_ascii_lowercase().contains(find) || kind.contains(find) || note.to_ascii_lowercase().contains(find) || tagged;
            if !hit {
                return false;
            }
        }
        match self.mod_filter {
            1 => row.on,
            2 => !row.on,
            3 => self.clashes.contains_key(&row.name),
            4 => self.folder_counts.get(&row.name).copied().unwrap_or(0) > 0,
            _ => true,
        }
    }

    fn commit_separator(&mut self) {
        let name = self.separator_name.trim();
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('%') {
            self.message = Some(("Type a separator name. No slash.".into(), true));
            return;
        }
        let name = name.to_string();
        if let Some(index) = self.separator_edit {
            if self.mod_rows.get(index).is_some_and(|r| r.separator) {
                self.mod_rows[index].name = name;
                self.mods_dirty = true;
            }
            self.separator_edit = None;
            self.separator_name.clear();
            return;
        }
        let Some(after) = self.separator_at else { return };
        let at = if self.separator_above { after } else { after.saturating_add(1) };
        let at = at.min(self.mod_rows.len());
        self.mod_rows.insert(at, ModRow { name, on: false, separator: true, locked: false, colour: None, collapsed: false });
        self.mods_dirty = true;
        self.separator_at = None;
        self.separator_name.clear();
    }

    fn undo_last_drag(&mut self) {
        if let Some(rows) = self.drag_undo.take() {
            self.mod_rows = rows;
            self.mods_dirty = true;
            self.recompute_clashes();
        }
    }

    /// Turns the selected mods on or off, in the list's order, so the same selection always
    /// ends the same way (#4589).
    fn set_selected_mods(&mut self, on: bool) {
        let indexes: Vec<usize> = self.mod_rows.iter().enumerate().filter(|(_, r)| !r.separator && self.mod_selected.contains(&r.name)).map(|(i, _)| i).collect();
        for index in indexes {
            self.set_mod_on(index, on);
        }
    }

    fn remove_selected_mods(&mut self) {
        let names = self.mod_selected.selected.clone();
        let indexes: Vec<usize> = self.mod_rows.iter().enumerate().filter(|(_, r)| names.contains(&r.name)).map(|(i, _)| i).collect();
        for index in indexes.into_iter().rev() {
            self.recycle_mod_at(index);
        }
        self.mod_selected.clear();
        self.mod_recycle = None;
    }

    fn install_warn_row(&mut self, ui: &mut egui::Ui) {
        if self.install_warn.is_empty() {
            return;
        }
        ui.label(RichText::new("These loose files are already in a ticked mod. The lower mod would win.").small().color(theme::p().bad));
        for line in self.install_warn.iter().take(8) {
            ui.label(RichText::new(line).small().color(theme::p().weak));
        }
        ui.horizontal(|ui| {
            if ui.button("Install anyway").clicked() {
                self.confirm_held();
            }
            if ui.button("Cancel install").clicked() {
                self.clear_held();
                self.message = Some(("Install cancelled. Nothing was copied.".into(), false));
            }
        });
    }

    /// Above the lists: each enabled plugin that does what an NVForever feature that is on does
    /// (#8682). A warning only: nothing is turned off.
    fn mod_overlap_row(&mut self, ui: &mut egui::Ui) {
        let found = self.mod_overlaps();
        if found.is_empty() {
            return;
        }
        let tip = "A mod for the original that does what one of NVForever's own features does. Both stay on; keeping only one avoids the two showing or acting at once. Report another on NVForever's GitHub (Issues, \"Mod overlaps a built-in feature\").";
        for f in &found {
            ui.add(egui::Label::new(RichText::new(f.line()).small().color(theme::p().bad)).wrap()).on_hover_text(tip);
        }
    }

    fn root_ask_row(&mut self, ui: &mut egui::Ui) {
        let Some(ask) = &self.root_ask else { return };
        let labels: Vec<String> = ask.roots.iter().map(|p| p.file_name().and_then(|n| n.to_str()).unwrap_or("folder").to_string()).collect();
        ui.label(RichText::new("Which folder holds the plugin or the meshes?").small().color(theme::p().weak));
        ui.horizontal_wrapped(|ui| {
            for (i, label) in labels.iter().enumerate() {
                if ui.button(label).clicked() {
                    self.pick_root(i);
                }
            }
            if ui.button("Cancel").clicked() {
                self.cancel_root();
            }
        });
    }

    fn mod_note_row(&mut self, ui: &mut egui::Ui) {
        let Some(name) = self.mod_note_for.clone() else { return };
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Note for {name}")).small().color(theme::p().weak));
            ui.add(egui::TextEdit::singleline(&mut self.mod_note).desired_width((ui.available_width() - 140.0).max(80.0)));
            if ui.button("Save note").clicked() {
                self.save_mod_note();
            }
            if ui.button("Close").clicked() {
                self.mod_note_for = None;
            }
        });
    }

    fn clear_held(&mut self) {
        if let Some(held) = self.held.take() {
            match held {
                HeldInstall::Tree { temp, .. } => crate::fomod::discard(&temp),
                HeldInstall::Plan { plan, .. } => crate::fomod::discard(&plan.temp),
            }
        }
        self.install_warn.clear();
        self.install_ready = None;
    }

    fn loose_clashes(&self, incoming: &[String]) -> Vec<String> {
        let enabled: Vec<(&str, &[String])> = self.mod_rows.iter().filter(|r| r.on && !r.separator).filter_map(|r| self.folder_files.get(&r.name).map(|files| (r.name.as_str(), files.as_slice()))).collect();
        crate::modlist::clashes_with(incoming, &enabled)
    }

    fn offer_tree(&mut self, name: String, from: PathBuf, temp: Option<PathBuf>, source: PathBuf) -> Result<(), String> {
        let warn = self.loose_clashes(&mod_file_keys(&from));
        if warn.is_empty() {
            self.commit_tree(name, from, temp, source)
        } else {
            self.install_warn = warn;
            self.install_ready = Some(source.clone());
            self.held = Some(HeldInstall::Tree { name, from, temp, source });
            self.message = Some(("Those loose files are already in a ticked mod. Install anyway to copy them, or cancel.".into(), true));
            Ok(())
        }
    }

    fn offer_plan(&mut self, plan: crate::fomod::Plan, source: PathBuf) -> Result<(), String> {
        let warn = self.loose_clashes(&crate::fomod::plan_loose_files(&plan));
        if warn.is_empty() {
            self.commit_plan(plan, source)
        } else {
            self.install_warn = warn;
            self.install_ready = Some(source.clone());
            self.held = Some(HeldInstall::Plan { plan, source });
            self.message = Some(("Those loose files are already in a ticked mod. Install anyway to copy them, or cancel.".into(), true));
            Ok(())
        }
    }

    fn confirm_held(&mut self) {
        let Some(held) = self.held.take() else { return };
        self.install_warn.clear();
        let ready = self.install_ready.take();
        let result = match held {
            HeldInstall::Tree { name, from, temp, source } => self.commit_tree(name, from, temp, source),
            HeldInstall::Plan { plan, source } => self.commit_plan(plan, source),
        };
        let _ = ready;
        if let Err(e) = result {
            self.message = Some((e, true));
        }
    }

    /// Copy an unpacked mod into the mods folder, off the UI thread. A folder of that name already
    /// there is moved to recycle first and put back when the copy fails or is stopped. The
    /// temporary folder goes either way.
    fn commit_tree(&mut self, name: String, from: PathBuf, temp: Option<PathBuf>, source: PathBuf) -> Result<(), String> {
        let (mods, recycle) = match self.place_dirs(&name) {
            Ok(dirs) => dirs,
            Err(e) => {
                crate::fomod::discard(&temp);
                return Err(e);
            }
        };
        let label = name.clone();
        let step = InstallStep::Place { from: PlaceFrom::Quick, source };
        self.spawn_install(label, step, move || {
            let placed = crate::fomod::replace_tree(&mods, &name, &from, &recycle);
            InstallDone::Placed(placed, crate::fomod::discard_checked(&temp).err())
        });
        Ok(())
    }

    /// [`commit_tree`] for an installer's plan.
    fn commit_plan(&mut self, plan: crate::fomod::Plan, source: PathBuf) -> Result<(), String> {
        let (mods, recycle) = match self.place_dirs(&plan.name) {
            Ok(dirs) => dirs,
            Err(e) => {
                crate::fomod::discard(&plan.temp);
                return Err(e);
            }
        };
        let label = plan.name.clone();
        let step = InstallStep::Place { from: PlaceFrom::Quick, source };
        self.spawn_install(label, step, move || {
            let placed = crate::fomod::replace_plan(&mods, &plan, &recycle);
            InstallDone::Placed(placed, crate::fomod::discard_checked(&plan.temp).err())
        });
        Ok(())
    }

    /// The mods folder and recycle for a copy named `name`, checked before it starts.
    fn place_dirs(&self, name: &str) -> Result<(PathBuf, PathBuf), String> {
        let home = self.home.clone().ok_or_else(|| "no home folder".to_string())?;
        let mods = home.mods();
        let dest = mods.join(name);
        if dest.exists() {
            Self::mod_dir_is_inside(&dest, &mods)?;
        }
        Ok((mods, self.recycle_dir()?))
    }

    fn recycle_dir(&self) -> Result<PathBuf, String> {
        let home = self.home.as_ref().ok_or_else(|| "no home folder".to_string())?;
        let recycle = home.root.join("recycle");
        if self.game().as_ref().is_some_and(|g| self.dir_is_under(&home.root, &g.root)) || Self::under_original_documents(&home.root) || self.dir_is_under(&home.root, &home.mods()) {
            return Err("Recycle was not used. The home is in the game folder, the original game's documents, or the mods folder.".into());
        }
        Ok(recycle)
    }

    fn note_install(&mut self, name: &str, source: &Path) {
        if Self::one_name(name).is_err() {
            return;
        }
        let Some(home) = &self.home else { return };
        let dir = home.root.join("mod-meta").join(name);
        let _ = std::fs::create_dir_all(&dir);
        let when = backup_stamp();
        let _ = std::fs::write(dir.join("source.txt"), format!("{}\n{when}\n", source.display()));
        if source.is_file() {
            self.keep_download(name, source);
        }
    }

    fn prime_wizard(&self, wizard: &mut crate::fomod::Wizard) {
        let Some(home) = &self.home else { return };
        if Self::one_name(&wizard.folder_name).is_err() {
            return;
        }
        let path = home.root.join("mod-meta").join(&wizard.folder_name).join("choices.txt");
        if let Ok(text) = std::fs::read_to_string(path) {
            wizard.apply_choices(&text);
        }
    }

    /// Keeps the installer's choices in `mod-meta/<mod>/choices.txt`, for the next install of
    /// the same mod. An error is only said in a line: the install itself is done (#4589).
    fn store_choices(&self, wizard: &crate::fomod::Wizard) -> Result<(), String> {
        if Self::one_name(&wizard.folder_name).is_err() {
            return Ok(());
        }
        let Some(home) = &self.home else { return Ok(()) };
        let dir = home.root.join("mod-meta").join(&wizard.folder_name);
        let path = dir.join("choices.txt");
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, wizard.choices_text())).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn mod_note_path(&self, name: &str) -> Option<PathBuf> {
        if Self::one_name(name).is_err() {
            return None;
        }
        Some(self.home.as_ref()?.root.join("mod-meta").join(name).join("note.txt"))
    }

    /// The Tags window of a mod: its tags as typed, and what its files suggest in grey.
    fn mod_tags_row(&mut self, ui: &mut egui::Ui) {
        let Some(name) = self.tags_for.clone() else { return };
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Tags for {name}")).small().color(theme::p().weak));
            ui.add(egui::TextEdit::singleline(&mut self.tags_edit).hint_text("tag, tag").desired_width((ui.available_width() - 220.0).max(80.0)));
            if ui.button("Save tags").clicked() {
                self.save_mod_tags();
            }
            if ui.button("Close").clicked() {
                self.tags_for = None;
            }
        });
        if self.tags_suggested.is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Suggested:").small().color(theme::p().weak));
            for tag in self.tags_suggested.clone() {
                if fnv_install::mod_tags::split_tags(&self.tags_edit).iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                    continue;
                }
                if ui.add(egui::Button::new(RichText::new(tag).small().color(theme::p().weak)).frame(false)).on_hover_text("This mod's files suggest the tag. Click to add it.").clicked() {
                    let mut tags = fnv_install::mod_tags::split_tags(&self.tags_edit);
                    tags.push(tag.to_string());
                    self.tags_edit = tags.join(", ");
                }
            }
        });
    }

    /// Writes the whole tags file, since one file holds every mod's tags: a temporary file
    /// beside it is renamed over it, so a failed write leaves the old tags in place.
    fn write_mod_tags(&self) -> Result<(), String> {
        let rows: Vec<(String, Vec<String>)> = self
            .mod_tags
            .iter()
            .map(|(key, tags)| {
                let name = self.mod_rows.iter().find(|r| !r.separator && r.name.eq_ignore_ascii_case(key)).map(|r| r.name.clone()).unwrap_or_else(|| key.clone());
                (name, tags.clone())
            })
            .collect();
        let text = fnv_install::mod_tags::tags_text(&rows);
        let Some(home) = self.home.clone() else { return Ok(()) };
        let path = home.root.join(MOD_TAGS);
        guard_write(&path, self.game().as_ref()).map_err(|e| e.to_string())?;
        let temp = home.root.join(format!("{MOD_TAGS}.tmp"));
        std::fs::write(&temp, text).map_err(|e| format!("{}: {e}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            format!("{}: {e}", path.display())
        })
    }

    fn save_mod_tags(&mut self) {
        let Some(name) = self.tags_for.clone() else { return };
        let tags = fnv_install::mod_tags::split_tags(&self.tags_edit);
        let key = name.to_ascii_lowercase();
        let whole = tags.is_empty() || fnv_install::mod_tags::writes_whole(&name, &tags);
        if tags.is_empty() {
            self.mod_tags.remove(&key);
        } else {
            self.mod_tags.insert(key, tags);
        }
        if self.home.is_none() {
            return;
        }
        match self.write_mod_tags() {
            Ok(()) if !whole => self.message = Some((format!("Tags for {name} were not saved: the tags file cannot hold a tab in a mod name or a tag."), true)),
            Ok(()) => self.message = Some((format!("Tags saved for {name}. One file holds every mod's tags, in every profile."), false)),
            Err(e) => self.message = Some((e, true)),
        }
    }

    fn save_mod_note(&mut self) {
        let Some(name) = self.mod_note_for.clone() else { return };
        let Some(path) = self.mod_note_path(&name) else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&path, &self.mod_note) {
            Ok(()) => {
                // The search reads the cached note, so it sees this one without another scan.
                self.mod_notes.insert(name.clone(), self.mod_note.clone());
                self.message = Some((format!("Note saved for {name}. It is kept by the launcher, not inside the mod."), false));
            }
            Err(e) => self.message = Some((format!("{}: {e}", path.display()), true)),
        }
    }



    fn saves_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Saves").small().color(theme::p().accent_text)).on_hover_text("The save Continue uses.");
        if self.saves.is_empty() {
            ui.label(RichText::new("No saves found.").small().color(theme::p().weak));
            return;
        }
        let current = self.newest.as_ref().map(|n| n.path.clone());
        let mut pick = None;
        egui::ScrollArea::both().id_salt("save-rows").auto_shrink([false, false]).show(ui, |ui| {
            for (i, save) in self.saves.iter().enumerate() {
                let on = current.as_ref().is_some_and(|p| p == &save.path);
                if ui.selectable_label(on, format!("{} · {}", save.name, save.detail)).clicked() {
                    pick = Some(i);
                }
            }
        });
        if let Some(i) = pick {
            self.newest = self.saves.get(i).cloned();
        }
    }

    fn pick_root(&mut self, index: usize) {
        let Some(ask) = self.root_ask.take() else { return };
        let Some(root) = ask.roots.get(index).cloned() else {
            crate::fomod::discard(&ask.temp);
            return;
        };
        if let Err(e) = self.offer_tree(ask.name, root, ask.temp, ask.source) {
            self.message = Some((e, true));
        }
    }

    fn cancel_root(&mut self) {
        if let Some(ask) = self.root_ask.take() {
            crate::fomod::discard(&ask.temp);
        }
        self.message = Some(("Install cancelled. Nothing was copied.".into(), false));
    }

    /// Unused from the page. The load-order button was removed. The rule stays for a later pass.
    #[allow(dead_code)]
    fn masters_first_plugins(&mut self) {
        let Some(list) = self.mods.clone() else { return };
        let names: Vec<String> = list.entries.iter().map(|e| e.name.clone()).collect();
        let locked: Vec<bool> = names.iter().map(|n| n.eq_ignore_ascii_case("FalloutNV.esm")).collect();
        let esm: Vec<bool> = names.iter().map(|n| n.to_ascii_lowercase().ends_with(".esm")).collect();
        let readable = names.iter().all(|name| self.plugin_file(name).is_some_and(|path| header_ok(&path)));
        match crate::modlist::masters_first(&names, &locked, &esm, readable) {
            Ok(order) => {
                let Some(list) = &mut self.mods else { return };
                let mut entries = std::mem::take(&mut list.entries);
                let mut next = Vec::new();
                for name in &order {
                    if let Some(i) = entries.iter().position(|e| &e.name == name) {
                        next.push(entries.remove(i));
                    }
                }
                next.append(&mut entries);
                list.entries = next;
                self.mods_dirty = true;
                self.message = Some(("Masters moved above the other unlocked plugins.".into(), false));
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    fn plugin_file(&self, name: &str) -> Option<PathBuf> {
        if let Some(folder) = self.plugin_home.get(&name.to_ascii_lowercase()) {
            if let Some(home) = &self.home {
                let root = home.mods().join(folder);
                let direct = root.join(name);
                if direct.is_file() {
                    return Some(direct);
                }
                if let Some((_, path)) = plugins::plugins_in_tree(&root).into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                    return Some(path);
                }
            }
        }
        self.game().and_then(|g| g.data_file(name))
    }

    fn overwrite_dir(&self) -> Option<PathBuf> {
        let home = self.home.as_ref()?;
        let dir = home.root.join("overwrite");
        if Self::under_original_documents(&dir) {
            return None;
        }
        if self.game().as_ref().is_some_and(|g| dir.starts_with(&g.root)) {
            return None;
        }
        Some(dir)
    }

    /// Loose files in Overwrite become a mod under the row that was right-clicked.
    fn make_mod_below(&mut self, index: usize) {
        if index >= self.mod_rows.len() {
            return;
        }
        self.make_mod_from_overwrite(Some(index));
    }

    /// Moves the overwrite folder into a new mod under the row `below`, or at the bottom of the
    /// list (the highest priority, where its files win) when `below` is `None`.
    fn make_mod_from_overwrite(&mut self, below: Option<usize>) {
        let Some(dir) = self.overwrite_dir() else {
            self.message = Some(("Overwrite is not available.".into(), true));
            return;
        };
        if !dir.is_dir() || mod_file_keys(&dir).is_empty() {
            self.message = Some(("Overwrite is empty.".into(), true));
            return;
        }
        let Some(home) = self.home.clone() else { return };
        let name = self.free_mod_name(&home, "Overwrite");
        let dest = home.mods().join(&name);
        if let Err(e) = guard_write(&dest, self.game().as_ref()) {
            self.message = Some((e.to_string(), true));
            return;
        }
        if dest.exists() {
            self.message = Some(("That mod is already there.".into(), true));
            return;
        }
        let _ = std::fs::create_dir_all(home.mods());
        match std::fs::rename(&dir, &dest) {
            Ok(()) => {
                let _ = std::fs::create_dir_all(&dir);
                let at = crate::modlist::new_mod_position(self.mod_rows.len(), below);
                let bottom = at == self.mod_rows.len();
                self.mod_rows.insert(at, ModRow::module(name.clone(), true));
                self.overwrite_list = None;
                self.adopt_new_plugins();
                self.log_mod(&format!("installed {name} from overwrite"));
                let where_ = if bottom { "at the bottom of the list" } else { "under this row" };
                self.message = Some((format!("Made {name} {where_}. The game folder was not used. Rename it from the menu if you want another name."), false));
            }
            Err(e) => self.message = Some((format!("{}: {e}", dir.display()), true)),
        }
    }

    fn free_mod_name(&self, home: &EngineHome, base: &str) -> String {
        let mods = home.mods();
        for n in 1..1000 {
            let name = if n == 1 { base.to_string() } else { format!("{base} {n}") };
            let taken = mods.join(&name).exists() || self.mod_rows.iter().any(|r| r.name.eq_ignore_ascii_case(&name));
            if !taken && Self::one_name(&name).is_ok() {
                return name;
            }
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        format!("{base} {stamp}")
    }

    fn save_dated_backup(&mut self) {
        let Some(home) = self.home.clone() else { return };
        if self.mods.is_none() && self.mod_rows.is_empty() {
            self.message = Some(("Nothing to save.".into(), true));
            return;
        }
        let stamp = backup_stamp();
        let dir = backup_dir(&home).join(format!("lists-{stamp}"));
        if self.profile_dir_refused(&dir, &home) {
            return;
        }
        if let Err(e) = Self::write_profile_lists(&dir, &self.mod_rows, self.mods.as_ref()) {
            self.message = Some((e, true));
            return;
        }
        let (plugins_text, _) = Self::plugin_list_text(self.mods.as_ref());
        let path = backup_dir(&home).join(format!("plugins-{stamp}.txt"));
        if let Err(e) = std::fs::write(&path, plugins_text) {
            self.message = Some((format!("{}: {e}", path.display()), true));
            return;
        }
        prune_plugin_backups(&home, self.backup_max);
        self.backup_pick = Some(stamp.clone());
        self.message = Some((format!("Saved a backup of the mod list and the load order ({stamp})."), false));
    }

    fn load_dated_backup(&mut self) {
        let Some(label) = self.backup_pick.clone() else { return };
        let Some(home) = self.home.clone() else { return };
        let plugins_path = backup_dir(&home).join(format!("plugins-{label}.txt"));
        let plugins_text = match std::fs::read_to_string(&plugins_path) {
            Ok(text) => text,
            Err(e) => {
                self.message = Some((format!("{}: {e}", plugins_path.display()), true));
                return;
            }
        };
        let lists = backup_dir(&home).join(format!("lists-{label}"));
        let mods_text = if lists.join("modlist.txt").is_file() {
            std::fs::read_to_string(lists.join("modlist.txt")).unwrap_or_default()
        } else {
            Self::modlist_text(&self.mod_rows)
        };
        let locks_text = if lists.join("modlist.txt").is_file() {
            std::fs::read_to_string(lists.join(PROFILE_LOCKS)).unwrap_or_default()
        } else {
            Self::locks_text(&self.mod_rows)
        };
        let order_text = if lists.join("loadorder.txt").is_file() {
            std::fs::read_to_string(lists.join("loadorder.txt")).unwrap_or_default()
        } else {
            let parsed = plugins::PluginList::parse(&plugins_text);
            Self::plugin_list_text(Some(&parsed)).1
        };
        let name = Self::profile_folder_name(&format!("backup {label}")).unwrap_or_else(|_| "backup".into());
        let dir = home.root.join("profiles").join(&name);
        if self.profile_dir_refused(&dir, &home) {
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.message = Some((format!("{}: {e}", dir.display()), true));
            return;
        }
        for (file, body) in [("modlist.txt", mods_text), ("plugins.txt", plugins_text), ("loadorder.txt", order_text), (PROFILE_LOCKS, locks_text)] {
            if let Err(e) = std::fs::write(dir.join(file), body) {
                self.message = Some((format!("{}: {e}", dir.display()), true));
                return;
            }
        }
        let parent = home.root.join("profiles");
        self.profile_choices = Self::profile_folders(&parent);
        self.profile_pick = Some(name.clone());
        self.profile_name = name.clone();
        self.load_chosen_profile();
        self.message = Some((format!("Restored {label} into profile {name}. Nothing was linked."), false));
    }

    /// A mod list as on and off folders. Separators are skipped. The test reads a saved profile this way.
    #[allow(dead_code)]
    fn profile_mod_rows(text: &str) -> Vec<(String, bool)> {
        fnv_install::mod_order::read_modlist(text).into_iter().filter(|r| !r.separator).map(|r| (r.name, r.on)).collect()
    }

    fn profile_plugin_names(text: &str) -> Vec<String> {
        let mut names = Vec::new();
        for line in text.lines() {
            let t = line.trim().trim_start_matches('\u{feff}');
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            let name = t.strip_prefix('*').unwrap_or(t).trim();
            if name.is_empty() || names.iter().any(|n: &String| n.eq_ignore_ascii_case(name)) {
                continue;
            }
            names.push(name.to_string());
        }
        names
    }

    /// A profile folder name: one plain name, not a path.
    fn profile_folder_name(raw: &str) -> Result<String, String> {
        let name = raw.trim();
        let bad = name.is_empty()
            || name.len() > 80
            || name.starts_with('.')
            || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
        if bad {
            return Err(if name.is_empty() { "Name the profile first.".into() } else { "That profile name cannot be used.".into() });
        }
        Ok(name.to_string())
    }

    /// True when `dir` is a real folder under `profiles_root`, not the root itself.
    fn profile_is_under(dir: &Path, profiles_root: &Path) -> bool {
        match (dir.canonicalize(), profiles_root.canonicalize()) {
            (Ok(dir), Ok(root)) => dir != root && dir.starts_with(&root),
            _ => false,
        }
    }

    /// One folder name. Not a path.
    fn one_name(raw: &str) -> Result<String, String> {
        let name = raw.trim();
        let bad = name.is_empty()
            || name.len() > 120
            || name.starts_with('.')
            || name.ends_with('.')
            || name == ".."
            || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
        if bad {
            Err("That name cannot be used.".into())
        } else {
            Ok(name.to_string())
        }
    }

    /// Copies the four list files (the three lists and the locks). Any other file stays where it was.
    fn copy_profile_lists(from: &Path, to: &Path) -> Result<(), String> {
        if to.exists() {
            return Err("That profile is already there.".into());
        }
        std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
        let mut any = false;
        for file_name in ["modlist.txt", "plugins.txt", "loadorder.txt", PROFILE_LOCKS] {
            let src = from.join(file_name);
            if !src.is_file() {
                continue;
            }
            std::fs::copy(&src, to.join(file_name)).map_err(|e| format!("{}: {e}", src.display()))?;
            any |= file_name != PROFILE_LOCKS;
        }
        if !any {
            let _ = std::fs::remove_dir_all(to);
            return Err("That profile has no lists.".into());
        }
        Ok(())
    }

    /// Removes a profile folder. A link is not followed.
    fn remove_profile_dir(dir: &Path) -> Result<(), String> {
        let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if meta.file_type().is_symlink() {
            return Err("That profile is a link. It was not deleted.".into());
        }
        std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
    }

    /// Renames a mod folder inside `mods`. A link outside that folder is left alone.
    fn rename_mod_dir(mods: &Path, from: &str, to: &str) -> Result<(), String> {
        let from = Self::one_name(from)?;
        let to = Self::one_name(to)?;
        if from.eq_ignore_ascii_case(&to) {
            return Err("That is already the name.".into());
        }
        let src = mods.join(&from);
        let dest = mods.join(&to);
        if dest.exists() {
            return Err("That folder is already in the mods folder.".into());
        }
        Self::mod_dir_is_inside(&src, mods)?;
        std::fs::rename(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))
    }

    /// Moves a mod folder to the system's bin ([`BIN`]): the Recycle Bin on Windows, the
    /// freedesktop Trash on Linux, where the player can restore it.
    fn trash_mod(mods: &Path, name: &str) -> Result<(), String> {
        let name = Self::one_name(name)?;
        let src = mods.join(&name);
        Self::mod_dir_is_inside(&src, mods)?;
        trash::delete(&src).map_err(|e| e.to_string())
    }

    /// Moves a mod folder into `recycle`. A real file in the game folder is not touched.
    fn move_mod_aside(mods: &Path, recycle: &Path, name: &str) -> Result<PathBuf, String> {
        let name = Self::one_name(name)?;
        let src = mods.join(&name);
        Self::mod_dir_is_inside(&src, mods)?;
        std::fs::create_dir_all(recycle).map_err(|e| format!("{}: {e}", recycle.display()))?;
        let mut dest = recycle.join(&name);
        if dest.exists() {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            dest = recycle.join(format!("{name} {stamp}"));
        }
        if dest.exists() {
            return Err("That folder is already in recycle.".into());
        }
        std::fs::rename(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))?;
        Ok(dest)
    }

    /// The mod folder is a direct child of `mods`. A link that points outside is refused.
    fn mod_dir_is_inside(src: &Path, mods: &Path) -> Result<(), String> {
        let meta = std::fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
        if meta.file_type().is_symlink() {
            let target = std::fs::canonicalize(src).map_err(|e| format!("{}: {e}", src.display()))?;
            let mods = mods.canonicalize().map_err(|e| format!("{}: {e}", mods.display()))?;
            if target.starts_with(&mods) {
                return Ok(());
            }
            return Err("That folder is a link outside the mods folder. It was not moved.".into());
        }
        let src = src.canonicalize().map_err(|e| format!("{}: {e}", src.display()))?;
        let mods = mods.canonicalize().map_err(|e| format!("{}: {e}", mods.display()))?;
        if src.parent() == Some(mods.as_path()) {
            Ok(())
        } else {
            Err("That folder is not in the mods folder.".into())
        }
    }

    /// Writes the three list files and the lock side file. An existing profile keeps every other file. Returns whether the lists replaced older ones.
    fn write_profile_lists(dir: &Path, rows: &[ModRow], list: Option<&plugins::PluginList>) -> Result<bool, String> {
        let replaced = dir.join("modlist.txt").is_file();
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let modlist = Self::modlist_text(rows);
        let (plugins_text, order_text) = Self::plugin_list_text(list);
        for (file_name, body) in [("modlist.txt", modlist), ("plugins.txt", plugins_text), ("loadorder.txt", order_text), (PROFILE_LOCKS, Self::locks_text(rows))] {
            let path = dir.join(file_name);
            std::fs::write(&path, body).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(replaced)
    }

    /// The rows in MO2's `modlist.txt` form (`fnv_install::mod_order`).
    fn modlist_text(rows: &[ModRow]) -> String {
        fnv_install::mod_order::modlist_text(rows)
    }

    /// The locked mods, for the side file beside a list.
    fn locks_text(rows: &[ModRow]) -> String {
        fnv_install::mod_order::locks_text(rows)
    }

    fn plugin_list_text(list: Option<&plugins::PluginList>) -> (String, String) {
        let mut active = String::new();
        let mut order = String::new();
        let Some(list) = list else { return (active, order) };
        for entry in &list.entries {
            if entry.name.is_empty() || entry.name.contains('/') || entry.name.contains('\\') {
                continue;
            }
            order.push_str(&entry.name);
            order.push('\n');
            if entry.active {
                active.push('*');
                active.push_str(&entry.name);
                active.push('\n');
            }
        }
        (active, order)
    }

    fn backup_row(&mut self, ui: &mut egui::Ui) {
        let Some(home) = self.home.clone() else { return };
        let files = plugin_backups(&home);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Backups").small().color(theme::p().weak)).on_hover_text("The most load-order copies to keep. Not how many exist now.");
            self.backup_max_picker(ui);
            let shown = self.backup_pick.clone().unwrap_or_else(|| if files.is_empty() { "no backups".into() } else { "choose a backup".into() });
            egui::ComboBox::from_id_salt("plugin-backup-which").selected_text(shown).show_ui(ui, |ui| {
                for path in &files {
                    let label = backup_label(path);
                    if ui.selectable_label(self.backup_pick.as_deref() == Some(label.as_str()), &label).clicked() {
                        self.backup_pick = Some(label);
                    }
                }
            });
            if ui.add_enabled(self.backup_pick.is_some(), egui::Button::new("Load backup")).on_hover_text("Writes a profile from this backup. Nothing is linked into Data.").clicked() {
                self.load_dated_backup();
            }
            let can_backup = self.mods.is_some() || !self.mod_rows.is_empty();
            if ui.add_enabled(can_backup, egui::Button::new("Save backup")).on_hover_text("Keeps a dated copy of the mod list and the load order.").clicked() {
                self.save_dated_backup();
            }
        });
    }

    fn set_backup_max(&mut self, n: u32) {
        let Some(home) = self.home.clone() else { return };
        match write_backup_max(&home, n) {
            Ok(()) => {
                self.backup_max = n;
                self.set_launcher_key("PluginBackups", &n.to_string());
                self.backup_pick = self.backup_pick.take().filter(|pick| plugin_backups(&home).iter().any(|p| backup_label(p) == *pick));
                self.message = Some((format!("At most {n} load-order backups are kept."), false));
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    /// Asks before a start while enabled plugins would be left out for their masters.
    fn master_ask_window(&mut self, ctx: &egui::Context) {
        let Some(start) = self.master_ask.clone() else { return };
        let mut rows: Vec<(String, Vec<String>)> = Vec::new();
        for e in self.mods.iter().flat_map(|l| l.entries.iter()) {
            if let Some(crate::modlist::MasterCheck::Problems(problems)) = self.master_checks.get(&e.name.to_ascii_lowercase()) {
                rows.push((e.name.clone(), problems.iter().map(|p| p.line()).collect()));
            }
        }
        let mut open = true;
        let mut answer = None;
        egui::Window::new("Plugins left out")
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .max_size(fit_to_screen(ctx))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(380.0);
                let n = rows.len();
                ui.label(if n == 1 { "1 enabled plugin will be left out by the game.".to_string() } else { format!("{n} enabled plugins will be left out by the game.") });
                ui.label(RichText::new("Their masters are missing, off or loaded after them. The game starts without them, and without any plugin that needs them.").small().color(theme::p().weak));
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for (name, lines) in &rows {
                        ui.label(RichText::new(name).strong());
                        for line in lines {
                            ui.label(RichText::new(format!("  {line}")).small().color(theme::p().bad));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("Play anyway").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                });
            });
        match answer {
            Some(true) => {
                self.master_ask = None;
                self.masters_waved = true;
                self.start(ctx, start);
            }
            Some(false) => self.master_ask = None,
            None if !open => self.master_ask = None,
            None => {}
        }
    }

    /// Lowering the cap asks first. Yes deletes the oldest backups. No leaves the cap alone.
    fn backup_cut_window(&mut self, ctx: &egui::Context) {
        let Some(n) = self.backup_cut else { return };
        let extra = self.home.as_ref().map(|h| plugin_backups(h).len().saturating_sub(n as usize)).unwrap_or(0);
        let mut open = true;
        let mut answer = None;
        egui::Window::new("Fewer backups")
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .max_size(fit_to_screen(ctx))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                ui.label(format!("Keep at most {n} backups?"));
                ui.label(RichText::new(format!("Delete the {extra} oldest backups? A backup is a copy of the mod list and the load order. The mods in the mods folder stay.")).small().color(theme::p().weak));
                ui.horizontal(|ui| {
                    if ui.button("Delete oldest").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Don't delete").clicked() {
                        answer = Some(false);
                    }
                });
            });
        if let Some(delete) = answer {
            self.answer_backup_cut(delete);
        } else if !open {
            self.backup_cut = None;
            self.message = Some(("The backup cap was left as it is. Nothing was deleted.".into(), false));
        }
    }

    fn answer_backup_cut(&mut self, delete: bool) {
        let Some(n) = self.backup_cut.take() else { return };
        if !delete {
            self.message = Some(("The backup cap was left as it is. Nothing was deleted.".into(), false));
            return;
        }
        let Some(home) = self.home.clone() else { return };
        let extra = plugin_backups(&home).len().saturating_sub(n as usize);
        match write_backup_max(&home, n) {
            Ok(()) => {
                self.backup_max = n;
                self.set_launcher_key("PluginBackups", &n.to_string());
                prune_plugin_backups(&home, n);
                self.backup_pick = self.backup_pick.take().filter(|pick| plugin_backups(&home).iter().any(|p| backup_label(p) == *pick));
                self.message = Some((format!("Deleted {extra} oldest backups. At most {n} are kept. The mods were not removed."), false));
            }
            Err(e) => self.message = Some((e, true)),
        }
    }


    /// The start's Custom… window (#4288): a mod's own start quest and intro film, for a start
    /// that is neither TTW's nor the base game's. OK puts them on the NVForever.ini card, whose
    /// Save writes them (#4313); Cancel, Escape or a click outside leaves the card as it was.
    fn start_custom_window(&mut self, ctx: &egui::Context) {
        let Some(draft) = self.start_custom.as_mut() else { return };
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("start-custom")).frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20))).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new("Custom start").size(20.0).strong().color(theme::p().accent_text));
            ui.label(RichText::new("For a mod whose install guide gives its own start quest or intro film.").small().color(theme::p().weak));
            ui.add_space(8.0);
            egui::Grid::new("start_custom_fields").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Start quest");
                ui.add(egui::TextEdit::singleline(&mut draft.quest).hint_text("FormID or editor ID; 00102037 is New Vegas").desired_width(300.0));
                ui.end_row();
                ui.label("Intro film");
                ui.add_enabled(!draft.no_film, egui::TextEdit::singleline(&mut draft.film).hint_text(r"a .bik file in Data\Video").desired_width(300.0));
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut draft.no_film, "No intro film");
                ui.end_row();
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.add(gold_button("OK", true)).clicked() {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if modal.should_close() && done.is_none() {
            done = Some(false);
        }
        match done {
            Some(true) => self.ini.start = self.start_custom.take().unwrap_or_default(),
            Some(false) => self.start_custom = None,
            None => {}
        }
    }

    fn save_mods(&mut self) -> Result<(), String> {
        // The live plugins.txt is written here. A dated backup is only made when the
        // player presses Save backup. Turning a mod on or off does not make one.
        let (Some(home), Some(list)) = (&self.home, &self.mods) else { return Err("no plugin list".into()) };
        let path = home.plugins_file();
        let body = list.to_text();
        guard_write(&path, self.game().as_ref()).map_err(|e| e.to_string())?;
        write_whole(&path, body.as_bytes()).map_err(|e| e.to_string())?;
        self.write_mod_order()
    }

    fn game_folders() -> Vec<(PathBuf, &'static str)> {
        fn add_game(path: &Path, store: &'static str, found: &mut Vec<(PathBuf, &'static str)>, seen: &mut HashSet<PathBuf>) {
            if GameInstall::open(path).is_err() {
                return;
            }
            let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            if seen.insert(key) {
                found.push((path.to_path_buf(), store));
            }
        }
        fn consider(path: &Path, store: &'static str, found: &mut Vec<(PathBuf, &'static str)>, seen: &mut HashSet<PathBuf>) {
            if !path.is_dir() {
                return;
            }
            if GameInstall::open(path).is_ok() {
                add_game(path, store, found, seen);
                return;
            }
            let Ok(rd) = std::fs::read_dir(path) else { return };
            for entry in rd.flatten() {
                let child = entry.path();
                if child.is_dir() {
                    add_game(&child, store, found, seen);
                }
            }
        }
        fn paths_in_json(text: &str) -> Vec<PathBuf> {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else { return Vec::new() };
            fn walk(value: &serde_json::Value, out: &mut Vec<PathBuf>) {
                match value {
                    serde_json::Value::Object(map) => {
                        for key in ["install_path", "installPath", "install_dir"] {
                            if let Some(serde_json::Value::String(path)) = map.get(key) {
                                if !path.is_empty() {
                                    out.push(PathBuf::from(path));
                                }
                            }
                        }
                        for child in map.values() {
                            walk(child, out);
                        }
                    }
                    serde_json::Value::Array(items) => {
                        for child in items {
                            walk(child, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut out = Vec::new();
            walk(&value, &mut out);
            out
        }
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let Some(home_os) = std::env::var_os("HOME") else { return found };
        let home = PathBuf::from(home_os);
        let mut parents: Vec<(PathBuf, &'static str)> = Vec::new();
        for rel in [".steam/steam", ".local/share/Steam", ".var/app/com.valvesoftware.Steam/data/Steam"] {
            let steam = home.join(rel);
            if !steam.is_dir() {
                continue;
            }
            parents.push((steam.join("steamapps/common"), "Steam"));
            if let Ok(text) = std::fs::read_to_string(steam.join("steamapps/libraryfolders.vdf")) {
                for line in text.lines() {
                    let Some(rest) = line.trim().strip_prefix("\"path\"") else { continue };
                    let rest = rest.trim().trim_matches('"');
                    if !rest.is_empty() {
                        parents.push((PathBuf::from(rest).join("steamapps/common"), "Steam"));
                    }
                }
            }
        }
        for rel in ["GOG Games", ".wine/drive_c/GOG Games", ".wine/drive_c/Program Files (x86)/GOG Galaxy/Games"] {
            parents.push((home.join(rel), "GOG"));
        }
        for rel in [".wine/drive_c/Program Files/Epic Games", ".wine/drive_c/Program Files (x86)/Epic Games"] {
            parents.push((home.join(rel), "Epic"));
        }
        for rel in ["Games", "Games/Heroic"] {
            let root = home.join(rel);
            let Ok(rd) = std::fs::read_dir(&root) else { continue };
            for entry in rd.flatten() {
                let child = entry.path();
                if !child.is_dir() {
                    continue;
                }
                let store = match child.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase() {
                    n if n.contains("epic") => "Epic",
                    n if n.contains("gog") => "GOG",
                    n if n.contains("steam") => "Steam",
                    _ => "Heroic",
                };
                parents.push((child, store));
            }
        }
        for (rel, store) in [
            (".config/legendary/installed.json", "Epic"),
            (".config/heroic/legendaryConfig/legendary/installed.json", "Epic"),
            (".var/app/com.heroicgameslauncher.hgl/config/heroic/legendaryConfig/legendary/installed.json", "Epic"),
            (".config/heroic/gog_store/installed.json", "GOG"),
            (".var/app/com.heroicgameslauncher.hgl/config/heroic/gog_store/installed.json", "GOG"),
            (".config/minigalaxy/config.json", "GOG"),
        ] {
            if let Ok(text) = std::fs::read_to_string(home.join(rel)) {
                for folder in paths_in_json(&text) {
                    parents.push((folder, store));
                }
            }
        }
        for (parent, store) in parents {
            consider(&parent, store, &mut found, &mut seen);
        }
        found
    }

    fn game_page(&mut self, ui: &mut egui::Ui) {
        ui.heading(theme::heading_text("Game folder"));
        ui.label(RichText::new("Your Fallout: New Vegas folder, the one holding Data. NVForever only reads it.").small().color(theme::p().weak));
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Browse… and Save everywhere; Find game folder off Windows too.
                let reserve = if cfg!(windows) { 190.0 } else { 450.0 };
                ui.add(egui::TextEdit::singleline(&mut self.game_edit).desired_width(ui.available_width() - reserve));
                if ui.button("Browse…").clicked() {
                    if cfg!(windows) {
                        if let Some(d) = pick_folder("Your Fallout: New Vegas folder") {
                            self.game_edit = d.display().to_string();
                        }
                    } else {
                        self.ask_path(PathBox::new("Your Fallout: New Vegas folder", PathKind::Folder, PathFor::GameFolder).with_text(&self.game_edit));
                    }
                }
                if !cfg!(windows) && ui.button("Find game folder").clicked() {
                    match Self::game_folders().as_slice() {
                        [] => self.message = Some(("No Fallout: New Vegas folder in Steam, GOG, or Epic.".into(), true)),
                        [one] => {
                            self.game_edit = one.0.display().to_string();
                            self.message = Some((format!("Filled in {} from {}.", one.0.display(), one.1), false));
                        }
                        many => {
                            let pick = many.iter().find(|p| {
                                p.0.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                                    let n = n.to_ascii_lowercase();
                                    n.contains("vegas") || n.contains("fallout")
                                })
                            }).unwrap_or(&many[0]);
                            self.game_edit = pick.0.display().to_string();
                            self.message = Some((format!("Found {}. Filled in {} from {}.", many.len(), pick.0.display(), pick.1), false));
                        }
                    }
                }
                if ui.button(RichText::new("Save").strong()).clicked() {
                    self.save_game_folder();
                }
            });
            match GameInstall::open(self.game_edit.trim()) {
                Ok(g) => {
                    let missing = g.missing_files();
                    if missing.is_empty() {
                        ui.label(RichText::new("Every game file NVForever needs is there.").color(theme::p().good));
                    } else {
                        ui.label(RichText::new(format!("Missing from Data: {}", missing.join(", "))).color(theme::p().bad));
                    }
                    let addons = g.addon_masters();
                    ui.label(RichText::new(format!("Add-ons found: {}", if addons.is_empty() { "none".to_string() } else { addons.join(", ") })).small().color(theme::p().weak));
                }
                Err(e) if !self.game_edit.trim().is_empty() => {
                    ui.label(RichText::new(e.to_string()).color(theme::p().bad));
                }
                Err(_) => {}
            }
        });
        ui.add_space(12.0);
        ui.label(RichText::new("PROGRAM").small().strong().color(theme::p().gold_text));
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            match &self.exe {
                Some(p) => ui.label(format!("Starts {}", p.display())),
                None => ui.label(RichText::new(format!("{} was not found beside the launcher.", launch::GAME_EXE)).color(theme::p().bad)),
            };
            if ui.button("Choose the game program…").clicked() {
                if cfg!(windows) {
                    if let Some(f) = pick_file("nvforever") {
                        self.set_launcher_key("Exe", &f.display().to_string());
                    }
                } else {
                    let shown = self.exe.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                    self.ask_path(PathBox::new("Game program", PathKind::File, PathFor::LauncherExe).with_text(&shown));
                }
            }
        });
        ui.add_space(12.0);
        ui.label(RichText::new("NVFOREVER.INI").small().strong().color(theme::p().gold_text));
        self.ini_card(ui);
        ui.add_space(12.0);
        ui.label(RichText::new("VERSION").small().strong().color(theme::p().gold_text));
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(format!("NVForever {}", shown_version(version())));
                if Channel::this() == Channel::Nightly {
                    nightly_badge(ui, 12.0);
                }
            });
            self.channel_row(ui);
            let install = install_dir(self.game().as_ref());
            let kept = install.as_ref().ok().and_then(|d| update::previous_version(d));
            match (&install, kept) {
                (Ok(dir), Some((v, _))) => {
                    let busy = !matches!(self.upd, Upd::Idle | Upd::Failed(_));
                    let b = ui.add_enabled(!busy, egui::Button::new(format!("Roll back to {}", shown_version(&v))));
                    if b.on_hover_text("Put the version the last update replaced back (this one is kept in its place). Saves, settings and mods are not touched.").clicked() {
                        self.roll_back(dir.clone(), ui.ctx());
                    }
                }
                (Ok(_), None) => {
                    ui.label(RichText::new("No earlier version is kept: an update keeps the one it replaces, to roll back to.").small().color(theme::p().weak));
                }
                (Err(e), _) => {
                    ui.label(RichText::new(format!("Updates: {e}")).small().color(theme::p().weak));
                }
            }
            if Channel::this() == Channel::Nightly && install.is_ok() {
                let busy = !matches!(self.upd, Upd::Idle | Upd::Failed(_));
                let b = ui.add_enabled(!busy, egui::Button::new("Choose a nightly…"));
                if b.on_hover_text("Any nightly still published (the newest 7): download it and run it in place of this one.").clicked() {
                    self.open_pick();
                }
            }
        });
        ui.add_space(12.0);
        ui.label(RichText::new("HOME FOLDER").small().strong().color(theme::p().gold_text));
        self.home_card(ui);
        ui.add_space(12.0);
        ui.label(RichText::new("FOLDERS").small().strong().color(theme::p().gold_text));
        if let Some(h) = self.home.clone() {
            ui.horizontal_wrapped(|ui| {
                for (name, dir) in [("Saves", h.saves()), ("Logs", h.logs()), ("Screenshots", h.screenshots()), ("Settings", h.root.clone())] {
                    if ui.button(name).clicked() {
                        let _ = std::fs::create_dir_all(&dir);
                        launch::open_folder(&dir);
                    }
                }
            });
        }
        // The profile row is on the Mods page's Profile tab (#4659); the new game's start is in
        // the NVForever.ini card above (#4313).
    }

    /// The Home folder row (#6080): where NVForever's settings, load order, saves, logs, mods
    /// and screenshots are, where that comes from, and Change… / Reset to default.
    fn home_card(&mut self, ui: &mut egui::Ui) {
        let Some(choice) = fnv_install::home_location::current() else {
            card(ui, |ui| {
                ui.label(RichText::new("No home folder could be found for this user.").color(theme::p().bad));
            });
            return;
        };
        let busy = self.home_job.is_some();
        let mut act: Option<HomeAct> = None;
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Where NVForever keeps its settings, load order, saves, logs, mods and screenshots.").small().color(theme::p().weak));
            ui.label(home_folder::source_line(&choice));
            if let Some(m) = home_folder::missing_line(&choice) {
                ui.label(RichText::new(m).color(theme::p().bad));
            }
            let env = choice.source == fnv_install::home_location::HomeSource::Env;
            ui.horizontal(|ui| {
                if ui.add_enabled(!env && !busy, egui::Button::new("Change…")).clicked() {
                    act = Some(HomeAct::Change);
                }
                let reset = choice.source == fnv_install::home_location::HomeSource::Chosen || choice.missing.is_some();
                if ui.add_enabled(!env && !busy && reset, egui::Button::new("Reset to default")).clicked() {
                    act = Some(HomeAct::Reset);
                }
            });
            if let Some((to, _)) = &self.home_job {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Moving the home folder to {}…", to.display()));
                });
            }
            if let Some(p) = &mut self.home_pending {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("Move the home folder to {}?", p.to.display())).strong());
                ui.radio_value(&mut p.copy, true, "Copy my settings, load order, saves and mods there (files already there are kept; the old folder is left as it is)");
                ui.radio_value(&mut p.copy, false, "Start empty there");
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, egui::Button::new(RichText::new("Move").strong())).clicked() {
                        act = Some(HomeAct::Move);
                    }
                    if ui.button("Cancel").clicked() {
                        act = Some(HomeAct::Cancel);
                    }
                });
                ui.label(RichText::new("The launcher starts again on the new folder when the move is done.").small().color(theme::p().weak));
            }
        });
        match act {
            Some(HomeAct::Change) => {
                if cfg!(windows) {
                    if let Some(d) = pick_folder("NVForever's home folder") {
                        self.home_pending = Some(home_folder::Pending { to: d, copy: true });
                    }
                } else {
                    let shown = choice.root.display().to_string();
                    self.ask_path(PathBox::new("NVForever's home folder", PathKind::Folder, PathFor::HomeFolder).with_text(&shown));
                }
            }
            Some(HomeAct::Reset) if choice.source == fnv_install::home_location::HomeSource::Chosen => {
                // Back to the default is a move like any other: copy or start empty there.
                match fnv_install::home_location::default_home() {
                    Some(d) => self.home_pending = Some(home_folder::Pending { to: d, copy: true }),
                    None => self.message = Some(("No default home folder could be found for this user.".into(), true)),
                }
            }
            Some(HomeAct::Reset) => {
                // The chosen folder is gone and the default is in use already: forget the choice.
                let r = fnv_install::home_location::location_file()
                    .ok_or_else(|| "no local data folder".to_string())
                    .and_then(|f| fnv_install::home_location::store_choice(&f, None, None).map_err(|e| e.to_string()));
                self.message = Some(match r {
                    Ok(()) => ("The home folder is back to the default.".into(), false),
                    Err(e) => (format!("The home folder could not be reset: {e}"), true),
                });
            }
            Some(HomeAct::Move) => self.begin_home_move(&choice, ui.ctx()),
            Some(HomeAct::Cancel) => self.home_pending = None,
            None => {}
        }
    }

    /// Checks the pending move and starts its copy (#6080).
    fn begin_home_move(&mut self, choice: &fnv_install::home_location::HomeChoice, ctx: &egui::Context) {
        let Some(p) = self.home_pending.clone() else { return };
        let running = self.running() || self.install_running();
        let game = self.game();
        if let Some(why) = home_folder::refusal(&p.to, choice, game.as_ref(), running) {
            self.message = Some((why, true));
            return;
        }
        let c = ctx.clone();
        match home_folder::start(choice.root.clone(), p.clone(), game, move || c.request_repaint()) {
            Ok(rx) => {
                self.home_pending = None;
                self.home_job = Some((p.to, rx));
            }
            Err(e) => self.message = Some((e, true)),
        }
    }

    /// A finished home move: say how it went, and start the launcher again on the new home.
    fn poll_home_move(&mut self, ctx: &egui::Context) {
        let Some((to, rx)) = &self.home_job else { return };
        let Ok(r) = rx.try_recv() else { return };
        let to = to.clone();
        self.home_job = None;
        match r {
            Ok(report) => {
                self.message = Some((home_folder::done_line(&to, &report), false));
                let again = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(home_folder::MOVED_ARG).spawn().map(|_| ()));
                match again {
                    Ok(()) => self.close_self(ctx, "The launcher has started again on the new home folder, so this one closes.", true),
                    Err(e) => self.message = Some((format!("{} Start the launcher again to use it ({e}).", home_folder::done_line(&to, &report)), false)),
                }
            }
            Err(e) => self.message = Some((format!("The home folder was not moved: {e}. The current one is still in use."), true)),
        }
    }

    fn save_game_folder(&mut self) {
        let dir = PathBuf::from(self.game_edit.trim());
        let r = match GameInstall::open(&dir) {
            Ok(_) => self.write_ini(|t| {
                Config {
                    game_dir: Some(dir.clone()),
                    ..Config::default()
                }
                .to_ini(&t)
            }),
            Err(e) => Err(e.to_string()),
        };
        // The NVForever.ini card's changes not saved yet stay, as its Save keeps this box's.
        let pending = self.ini.clone();
        let ok = r.is_ok();
        self.after_write(r, Some("Game folder saved."));
        if ok {
            self.ini = pending;
        }
    }
}

/// The folder the launcher runs from, when the updater may change it ([`update::check_install`]).
fn install_dir(game: Option<&GameInstall>) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("the launcher's folder is unknown")?.to_path_buf();
    update::check_install(&dir, game)?;
    Ok(dir)
}

fn megabytes(b: u64) -> String {
    format!("{:.1} MB", b as f64 / 1_048_576.0)
}

/// The NIGHTLY mark beside the version (docs/design/nightly-channel.md §7).
fn nightly_badge(ui: &mut egui::Ui, size: f32) {
    Frame::new().fill(theme::p().gold).corner_radius(CornerRadius::same(3)).inner_margin(Margin::symmetric(5, 1)).show(ui, |ui| {
        ui.label(RichText::new("NIGHTLY").size(size).strong().color(theme::p().on_gold));
    }).response.on_hover_text("An experimental build of the newest code, made every day and checked only by the automatic tests.");
}

// ---- The Stable / Nightly switch (crate::channel, docs/design/nightly-channel.md §5-§7) ----

impl App {
    /// The folder this launcher runs from, when it is a release the switch can work with.
    fn here(&self) -> Result<PathBuf, String> {
        install_dir(self.game().as_ref())
    }

    /// The Version card's Build row: Stable / Nightly (experimental), and Remove Nightly.
    fn channel_row(&mut self, ui: &mut egui::Ui) {
        let this = Channel::this();
        let here = self.here();
        let nightly = here.as_ref().ok().and_then(|h| chan::dir_of(Channel::Nightly, this, h));
        let nightly_installed = nightly.as_deref().is_some_and(chan::installed);
        let busy = !matches!(self.upd, Upd::Idle | Upd::Failed(_));
        ui.horizontal(|ui| {
            ui.label("Build:");
            ui.add_enabled_ui(here.is_ok() && !busy, |ui| {
                let mut pick = this;
                ui.radio_value(&mut pick, Channel::Stable, "Stable");
                ui.radio_value(&mut pick, Channel::Nightly, "Nightly (experimental)")
                    .on_hover_text("The newest code, built every day. It may crash or break saves; its saves are kept apart from Stable's.");
                if pick != this {
                    if pick == Channel::Nightly && !nightly_installed {
                        self.open_switch(ui.ctx());
                    } else {
                        self.switch_channel(pick, ui.ctx());
                    }
                }
            });
        });
        if let Err(e) = &here {
            ui.label(RichText::new(format!("Switching builds: {e}")).small().color(theme::p().weak));
        }
        if this == Channel::Stable && nightly_installed {
            let b = ui.add_enabled(!busy, egui::Button::new("Remove Nightly"));
            if b.on_hover_text("Delete the nightly build and its cache. Its saves stay in saves\\Nightly.").clicked() {
                self.remove_nightly_ask = true;
            }
        }
    }

    /// Write `[Launcher] Channel` and restart into that channel's launcher (installed).
    fn switch_channel(&mut self, to: Channel, ctx: &egui::Context) {
        if self.running() {
            self.message = Some(("Close the game first, then switch builds.".into(), true));
            return;
        }
        let dir = match self.here().map(|h| chan::dir_of(to, Channel::this(), &h)) {
            Ok(Some(d)) if chan::installed(&d) => d,
            Ok(_) => {
                self.message = Some((format!("The {} build is not installed beside this launcher.", to.ini_value()), true));
                return;
            }
            Err(e) => {
                self.message = Some((e, true));
                return;
            }
        };
        let r = self.write_ini(|t| ini_set(&t, LAUNCHER, chan::KEY, to.ini_value()));
        if let Err(e) = r {
            self.message = Some((format!("The switch could not be saved: {e}"), true));
            return;
        }
        match self.restart_launcher(&dir, chan::HANDOFF_ARG) {
            Ok(()) => self.close_self(ctx, "The other build's launcher is open, so this one closes.", true),
            Err(e) => self.message = Some((format!("Switched; start the launcher in {} ({e}).", dir.display()), true)),
        }
    }

    /// The first switch to Nightly: open its dialog and look up the newest nightly.
    fn open_switch(&mut self, ctx: &egui::Context) {
        self.switch_open = true;
        self.upd_open = false;
        if self.nightly_latest.is_none() && self.nightly_rx.is_none() {
            self.nightly_error = None;
            let (tx, rx) = channel();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(news::fetch_nightly_latest());
                c.request_repaint();
            });
            self.nightly_rx = Some(rx);
        }
    }

    /// The first switch's dialog: what nightlies are, the saves copy, the size, Install / Cancel,
    /// then the download's progress (the updater's, into `<install>/nightly`).
    fn switch_window(&mut self, ctx: &egui::Context) {
        if !self.switch_open {
            return;
        }
        let mut open = true;
        let width = (ctx.content_rect().width() - 160.0).clamp(320.0, 560.0);
        let modal = egui::Modal::new(egui::Id::unique("nightly-switch")).frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20))).show(ctx, |ui| {
                ui.set_width(width);
                ui.label(RichText::new("Nightly build").size(20.0).strong().color(theme::p().accent_text));
                ui.label(RichText::new("Experimental: built every day from the newest code.").small().color(theme::p().weak));
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                ui.label("Nightly builds are made every day from the newest code. They are checked only by the automatic tests, not played through, so they may crash or break saves.");
                ui.label("The nightly is installed beside this one, in its own folder; Stable stays as it is, and you can switch back on this page at any time. Its saves are kept apart from Stable's. Settings and mods are shared.");
                let latest = self.nightly_latest.clone();
                let size = latest.as_ref().and_then(|l| update::target().and_then(|t| update::choose_asset(&l.assets, &l.tag, t))).map(|(a, _)| a.size);
                match (&latest, &self.nightly_error) {
                    (Some(l), _) => {
                        ui.label(RichText::new(format!("{}{}", shown_version(&l.version), size.map_or(String::new(), |s| format!(" · download {}", megabytes(s))))).strong());
                    }
                    (None, Some(e)) => {
                        ui.label(RichText::new(e.clone()).color(theme::p().bad));
                    }
                    (None, None) => {
                        ui.add(egui::Spinner::new());
                    }
                }
                match &self.upd {
                    Upd::Idle => {
                        ui.checkbox(&mut self.switch_copy_saves, "Copy my saves to Nightly (the originals stay where they are)");
                        ui.horizontal(|ui| {
                            let ready = latest.is_some() && size.is_some();
                            if ui.add_enabled(ready, gold_button("Install", ready)).clicked() {
                                self.upd_new_nightly = true;
                                self.start_update(ui.ctx());
                            }
                            if ui.button("Cancel").clicked() {
                                self.switch_open = false;
                            }
                        });
                    }
                    Upd::Working { phase, done, total } => {
                        let (phase, done, total) = (*phase, *done, *total);
                        let bar = if phase == Phase::Downloading && total > 0 {
                            egui::ProgressBar::new(done as f32 / total as f32).text(format!("{} {} of {}", phase.words(), megabytes(done), megabytes(total)))
                        } else {
                            egui::ProgressBar::new(0.0).animate(true).text(phase.words())
                        };
                        ui.add(bar);
                        if phase == Phase::Downloading && ui.button("Cancel").clicked() {
                            self.upd_cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    Upd::Ready(_) => {
                        ui.label(RichText::new("Downloaded. It installs as soon as the game is closed.").color(theme::p().good));
                    }
                    Upd::Installing | Upd::Closing => {
                        ui.add(egui::ProgressBar::new(1.0).animate(true).text(Phase::Installing.words()));
                    }
                    Upd::Failed(e) => {
                        ui.label(RichText::new(format!("The nightly was not installed: {e}")).color(theme::p().bad));
                        if ui.button("Close").clicked() {
                            self.switch_open = false;
                        }
                    }
                }
            });
        if modal.should_close() {
            open = false;
        }
        if !open {
            self.switch_open = false;
        }
        if !self.switch_open && self.upd_new_nightly && matches!(self.upd, Upd::Working { .. }) {
            // Closed while downloading: stop it.
            self.upd_cancel.store(true, Ordering::Relaxed);
        }
        if !self.switch_open && matches!(self.upd, Upd::Failed(_) | Upd::Idle) && self.upd_new_nightly {
            self.upd_new_nightly = false;
            self.upd = Upd::Idle;
        }
    }

    /// Remove Nightly's question, then the removal: the nightly folder and its cache. Its saves
    /// stay (§5).
    fn remove_nightly_window(&mut self, ctx: &egui::Context) {
        if !self.remove_nightly_ask {
            return;
        }
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("nightly-remove")).frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20))).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new("Remove Nightly").size(20.0).strong().color(theme::p().accent_text));
                ui.label(RichText::new("Its saves stay in the saves folder's Nightly folder.").small().color(theme::p().weak));
                ui.add_space(8.0);
                ui.label("Delete the nightly build and its cache?");
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add(gold_button("Remove", true)).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                });
            });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        match answer {
            Some(true) => {
                self.remove_nightly_ask = false;
                self.remove_nightly();
            }
            Some(false) => self.remove_nightly_ask = false,
            None => {}
        }
    }

    /// The nightly picker (#8081): fetch the published nightlies and open the window.
    fn open_pick(&mut self) {
        self.pick_open = true;
        if self.pick_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(news::fetch_nightly_list());
        });
        self.pick_rx = Some(rx);
        self.pick_list = None;
    }

    /// Every nightly still published, newest first: this one marked, the one kept on disk rolled
    /// back to at once, any other downloaded and installed through the update dialog (the
    /// version it replaces is kept, as an update keeps it).
    fn pick_window(&mut self, ctx: &egui::Context) {
        if !self.pick_open {
            return;
        }
        if let Some(r) = self.pick_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pick_rx = None;
            self.pick_list = Some(r);
        }
        let install = install_dir(self.game().as_ref());
        let kept = install.as_ref().ok().and_then(|d| update::previous_version(d)).map(|(v, _)| v);
        let mut open = true;
        let mut chosen: Option<news::Latest> = None;
        let mut back = false;
        let modal = egui::Modal::new(egui::Id::unique("nightly-pick")).frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20))).show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(RichText::new("Choose a nightly").size(20.0).strong().color(theme::p().accent_text));
                ui.label(RichText::new("The nightlies still published, newest first.").small().color(theme::p().weak));
                ui.add_space(8.0);
                ui.label("Your saves, settings and mods are not touched, and the one you run now is kept, to roll back to.");
                ui.add_space(8.0);
                match &self.pick_list {
                    None => {
                        ui.add(egui::Spinner::new());
                        ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(format!("The list could not be fetched: {e}")).color(theme::p().bad));
                    }
                    Some(Ok(list)) if list.is_empty() => {
                        ui.label(RichText::new("No nightly is published yet.").color(theme::p().weak));
                    }
                    Some(Ok(list)) => {
                        egui::Grid::new("nightly-pick").num_columns(3).spacing([16.0, 8.0]).show(ui, |ui| {
                            for l in list {
                                ui.label(shown_version(&l.version));
                                ui.label(RichText::new(&l.version).small().monospace().color(theme::p().weak));
                                if l.version == version() {
                                    ui.label(RichText::new("Running now").small().color(theme::p().good));
                                } else if kept.as_deref() == Some(l.version.as_str()) {
                                    if ui.button("Roll back").on_hover_text("Kept on this computer: no download.").clicked() {
                                        back = true;
                                    }
                                } else if ui.button("Install").clicked() {
                                    chosen = Some(l.clone());
                                }
                                ui.end_row();
                            }
                        });
                    }
                }
                ui.add_space(12.0);
                if ui.button("Close").clicked() {
                    open = false;
                }
            });
        if modal.should_close() {
            open = false;
        }
        if back {
            open = false;
            if let Ok(dir) = install.clone() {
                self.roll_back(dir, ctx);
            }
        }
        if let Some(l) = chosen {
            open = false;
            self.upd_pick = Some(l);
            self.upd = Upd::Idle;
            self.upd_open = true;
        }
        if !open {
            self.pick_open = false;
        }
    }

    fn remove_nightly(&mut self) {
        let game = self.game();
        let dir = match self.here() {
            Ok(h) => chan::nightly_dir(&h),
            Err(e) => {
                self.message = Some((e, true));
                return;
            }
        };
        if let Some(p) = update::busy_program(&dir) {
            self.message = Some((format!("The nightly's {p} is running: close it, then remove Nightly."), true));
            return;
        }
        if let Err(e) = guard_write(&dir, game.as_ref()) {
            self.message = Some((e.to_string(), true));
            return;
        }
        // The DLSS files the stable game may use from the nightly's folder stay (#8793).
        if let Some(stable) = dir.parent() {
            if let Err(e) = nvf_dlss_files::keep_before_removing_nightly(stable) {
                self.message = Some((format!("The nightly's DLSS files could not be moved to Stable's dlss folder ({e}); nothing removed."), true));
                return;
            }
        }
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            self.message = Some((format!("{}: {e}", dir.display()), true));
            return;
        }
        if let Some(h) = &self.home {
            let _ = std::fs::remove_dir_all(h.for_channel(nvf_build::Channel::Nightly).cache());
        }
        let r = self.write_ini(|t| ini_set(&t, LAUNCHER, chan::KEY, Channel::Stable.ini_value()));
        self.after_write(r, Some("Nightly removed. Its saves are still in the saves folder's Nightly folder."));
    }
}

// ---- The updater ----

impl App {
    /// Download, check and unpack the newest release in the background.
    fn start_update(&mut self, ctx: &egui::Context) {
        // The first nightly downloads into the nightly's cache (§6), from the nightly repository.
        let latest = if self.upd_new_nightly { self.nightly_latest.clone() } else { self.upd_pick.clone().or_else(|| self.latest.clone()) };
        let home = self.home.as_ref().map(|h| if self.upd_new_nightly { h.for_channel(nvf_build::Channel::Nightly) } else { h.clone() });
        let (Some(latest), Some(home)) = (latest, home) else { return };
        let game = self.game();
        let (tx, rx) = channel();
        self.upd_cancel = Arc::new(AtomicBool::new(false));
        let (cancel, c) = (self.upd_cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let send = |m: Msg| {
                let _ = tx.send(m);
                c.request_repaint();
            };
            let r = update::prepare(&latest, &home.cache(), game.as_ref(), &send, &cancel);
            send(Msg::Ready(r));
        });
        self.upd_rx = Some(rx);
        self.upd = Upd::Working { phase: Phase::Checking, done: 0, total: 0 };
    }

    fn start_install(&mut self, ctx: &egui::Context, ready: update::Ready) {
        let game = self.game();
        let dir = match install_dir(game.as_ref()) {
            Ok(d) => d,
            Err(e) => {
                self.upd = Upd::Failed(e);
                return;
            }
        };
        let (tx, rx) = channel();
        let c = ctx.clone();
        if self.upd_new_nightly {
            // The first nightly: into `<install>/nightly`, then the saves copied if asked (§5, §6).
            let copy = self.switch_copy_saves.then(|| self.home.as_ref().map(|h| (h.for_channel(nvf_build::Channel::Stable).saves(), h.for_channel(nvf_build::Channel::Nightly).saves()))).flatten();
            std::thread::spawn(move || {
                let r = update::install_new(&chan::nightly_dir(&dir), &ready, game.as_ref()).and_then(|v| match &copy {
                    Some((from, to)) => chan::copy_saves(from, to).map(|_| v).map_err(|e| format!("the nightly is installed, but the saves could not be copied: {e}")),
                    None => Ok(v),
                });
                let _ = tx.send(Msg::Installed(r));
                c.request_repaint();
            });
            self.upd_rx = Some(rx);
            self.upd = Upd::Installing;
            return;
        }
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Installed(update::install(&dir, &ready, version(), game.as_ref())));
            c.request_repaint();
        });
        self.upd_rx = Some(rx);
        self.upd = Upd::Installing;
    }

    fn roll_back(&mut self, dir: PathBuf, ctx: &egui::Context) {
        if self.running() {
            let first = if self.bench.is_some() { "Wait for the benchmark to finish" } else { "Close the game first" };
            self.message = Some((format!("{first}, then roll back."), true));
            return;
        }
        match update::roll_back(&dir, version(), self.game().as_ref()) {
            Ok(v) => match self.restart_launcher(&dir, "--rolled-back") {
                Ok(()) => self.close_self(ctx, "The older version is back and its launcher is open, so this one closes.", true),
                Err(e) => self.message = Some((format!("Rolled back to {}; start the launcher again ({e}).", shown_version(&v)), false)),
            },
            Err(e) => self.message = Some((format!("Roll back failed, nothing was changed: {e}"), true)),
        }
    }

    fn poll_update(&mut self, ctx: &egui::Context, running: bool) {
        while let Some(m) = self.upd_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match m {
                Msg::Phase(p) => {
                    if let Upd::Working { phase, .. } = &mut self.upd {
                        *phase = p;
                    }
                }
                Msg::Bytes(n, t) => {
                    if let Upd::Working { done, total, .. } = &mut self.upd {
                        (*done, *total) = (n, t);
                    }
                }
                Msg::Ready(Ok(r)) => self.upd = Upd::Ready(r),
                Msg::Ready(Err(e)) => self.upd = Upd::Failed(e),
                Msg::Installed(Ok(_)) if self.upd_new_nightly => {
                    self.upd_rx = None;
                    self.upd_new_nightly = false;
                    self.upd = Upd::Idle;
                    self.switch_open = false;
                    self.switch_channel(Channel::Nightly, ctx);
                    return;
                }
                Msg::Installed(Ok(v)) => {
                    self.upd_rx = None;
                    let restarted = install_dir(self.game().as_ref()).and_then(|d| self.restart_launcher(&d, "--updated").map_err(|e| e.to_string()));
                    self.upd = Upd::installed(&restarted);
                    match restarted {
                        Ok(()) => self.close_self(ctx, "The update is in and the new launcher is open, so this one closes.", true),
                        Err(e) => {
                            self.latest = None;
                            self.message = Some((format!("Updated to {}; start the launcher again ({e}).", shown_version(&v)), false));
                        }
                    }
                    return;
                }
                Msg::Installed(Err(e)) => self.upd = Upd::Failed(e),
            }
        }
        // The new launcher does not start while an install writes into the mods folder.
        if matches!(self.upd, Upd::Ready(_)) && !running && !self.install_running() {
            if let Upd::Ready(r) = std::mem::replace(&mut self.upd, Upd::Idle) {
                self.start_install(ctx, r);
            }
        }
    }

    /// The update dialog: what is new, Update now / Later, then the progress.
    fn update_window(&mut self, ctx: &egui::Context, running: bool) {
        if !self.upd_open {
            return;
        }
        let picked = self.upd_pick.is_some();
        let Some(l) = self.upd_pick.clone().or_else(|| self.latest.clone()) else { return };
        let size = update::target().and_then(|t| update::choose_asset(&l.assets, &l.tag, t)).map(|(a, _)| a.size);
        let mut open = true;
        // A set width (most of the launcher's, at most 760): a window left to size itself
        // shrinks to its text and wraps the notes into a narrow column.
        let width = (ctx.content_rect().width() - 160.0).clamp(320.0, 760.0);
        let notes_h = (ctx.viewport_rect().height() * 0.4).clamp(80.0, 320.0);
        egui::Window::new(format!("NVForever {}", shown_version(&l.version)))
            .collapsible(false)
            .resizable(false)
            .constrain(true)
            .min_width(width)
            .max_width(width)
            .max_height((ctx.viewport_rect().height() - 48.0).max(200.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            // Room around the text and between the rows: the default window margin is tight.
            .frame(Frame::window(&ctx.global_style()).inner_margin(Margin::symmetric(24, 20)))
            // Our own heading and close button: egui's title bar does not reach across the
            // wider margin.
            .title_bar(false)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("NVForever {}", shown_version(&l.version))).size(22.0).strong().color(theme::p().accent_text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new("×").size(24.0).color(theme::p().weak)).frame(false)).on_hover_text("Close").clicked() {
                            open = false;
                        }
                    });
                });
                ui.separator();
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                ui.spacing_mut().button_padding = Vec2::new(14.0, 6.0);
                let download = size.map_or(String::new(), |s| format!(" Download: {}.", megabytes(s)));
                if picked {
                    ui.label(format!("Run {} in place of {}.{download}", shown_version(&l.version), shown_version(version())));
                } else {
                    ui.label(format!("{} is out; this is {}.{download}", shown_version(&l.version), shown_version(version())));
                }
                if !l.notes.trim().is_empty() {
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(notes_h).auto_shrink([false, true]).show(ui, |ui| {
                        CommonMarkViewer::new().show(ui, &mut self.md, &l.notes);
                    });
                }
                ui.add_space(14.0);
                let install = install_dir(self.game().as_ref());
                match &self.upd {
                    Upd::Idle => {
                        let note = match &install {
                            Ok(_) => "Your saves, settings and mods are not touched. The version you have now is kept, to roll back to from the Game folder page.".to_string(),
                            Err(e) => e.clone(),
                        };
                        ui.label(RichText::new(note).small().color(theme::p().weak));
                        ui.horizontal(|ui| {
                            let go = if picked { "Install it" } else { "Update now" };
                            if install.is_ok() && (ui.button(RichText::new(go).strong()).clicked() || (!picked && std::mem::take(&mut self.upd_auto))) {
                                self.start_update(ui.ctx());
                            }
                            if ui.button("Later").clicked() {
                                self.upd_open = false;
                            }
                            if ui.button("Release page").clicked() {
                                launch::open_url(&l.url);
                            }
                        });
                    }
                    Upd::Working { phase, done, total } => {
                        let (phase, done, total) = (*phase, *done, *total);
                        let bar = if phase == Phase::Downloading && total > 0 {
                            egui::ProgressBar::new(done as f32 / total as f32).text(format!("{} {} of {}", phase.words(), megabytes(done), megabytes(total)))
                        } else {
                            egui::ProgressBar::new(0.0).animate(true).text(phase.words())
                        };
                        ui.add(bar);
                        if phase == Phase::Downloading && ui.button("Cancel").clicked() {
                            self.upd_cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    Upd::Ready(_) => {
                        ui.label(RichText::new(match (running, self.bench.is_some()) {
                            (true, true) => "Downloaded. It installs as soon as the benchmark has finished.",
                            (true, false) => "Downloaded. It installs as soon as the game is closed.",
                            _ => "Downloaded.",
                        }).color(theme::p().good));
                    }
                    Upd::Installing | Upd::Closing => {
                        ui.add(egui::ProgressBar::new(1.0).animate(true).text(Phase::Installing.words()));
                    }
                    Upd::Failed(e) => {
                        ui.label(RichText::new(format!("The update did not go in: {e}")).color(theme::p().bad));
                        ui.label(RichText::new("Try again, or download it from the release page.").small().color(theme::p().weak));
                        ui.horizontal(|ui| {
                            if install.is_ok() && ui.button("Try again").clicked() {
                                self.start_update(ui.ctx());
                            }
                            if ui.button("Release page").clicked() {
                                launch::open_url(&l.url);
                            }
                        });
                    }
                }
            });
        // Closing the window while it works lets the download carry on; the Update button
        // shows it again.
        if !open {
            self.upd_open = false;
            if matches!(self.upd, Upd::Failed(_)) {
                self.upd = Upd::Idle;
            }
        }
        // A picked nightly not yet under way goes back to being the newest's dialog.
        if !self.upd_open && picked && matches!(self.upd, Upd::Idle) {
            self.upd_pick = None;
        }
    }
}

#[cfg(windows)]
fn pick_folder(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

#[cfg(windows)]
fn pick_file(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_file()
}

/// No picker library off Windows (Cargo.toml): the buttons start the desktop's file dialog
/// (`system_dialog.rs`), or open the path box (`path_box.rs`) when there is none.
#[cfg(not(windows))]
fn pick_folder(_: &str) -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
fn pick_file(_: &str) -> Option<PathBuf> {
    None
}

/// A save's place as the Continue button shows it: the cell's name when the save holds one
/// ("The Tops Presidential Suite"), else nothing. The game writes the cell's FULL name, else
/// its Editor ID (`StripFSGate`), else its worldspace and grid (`WastelandNV (-15, -13)`)
/// (`place_name` in engine/nvf-play/src/console.rs); the launcher has no data files to look
/// the last two up in, and an Editor ID is no name to show a player.
fn shown_place(location: &str) -> Option<&str> {
    let l = location.trim();
    let grid = l.ends_with(')') && l.rfind(" (").is_some_and(|i| l[i + 2..l.len() - 1].split(',').all(|n| n.trim().parse::<i32>().is_ok()));
    let editor_id = !l.contains(' ');
    (!l.is_empty() && !grid && !editor_id).then_some(l)
}

/// The gap a dragged row would drop into: the number of rows whose middle is above `y`
/// (0 = before the first row, `centers.len()` = after the last).
fn header_ok(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let mut head = [0u8; 4];
    std::io::Read::read_exact(&mut file, &mut head).is_ok() && &head == b"TES4"
}

/// Moves one row. A locked row stays at its index.
fn reorder_mods(rows: &[ModRow], from: usize, to: usize) -> Vec<ModRow> {
    if from >= rows.len() || to >= rows.len() || rows[from].locked {
        return rows.to_vec();
    }
    let mut moved = rows.to_vec();
    let row = moved.remove(from);
    moved.insert(to, row);
    let unlocked: Vec<ModRow> = moved.into_iter().filter(|r| !r.locked).collect();
    let mut unlocked = unlocked.into_iter();
    rows.iter().map(|row| if row.locked { row.clone() } else { unlocked.next().unwrap_or_else(|| row.clone()) }).collect()
}

/// A mod's tags moved to its new name, so a rename keeps them. Names are compared without
/// case; tags the new name already has are kept.
fn rekey_tags(all: &mut HashMap<String, Vec<String>>, from: &str, to: &str) {
    let (from, to) = (from.to_ascii_lowercase(), to.to_ascii_lowercase());
    if from == to {
        return;
    }
    if let Some(tags) = all.remove(&from) {
        all.entry(to).or_insert(tags);
    }
}

/// Whether a folded separator covers the row at `index`: the nearest separator above it is
/// folded. A separator itself is never covered.
fn folded_below(rows: &[ModRow], index: usize) -> bool {
    rows.get(index).is_some_and(|r| !r.separator) && rows[..index.min(rows.len())].iter().rev().find(|r| r.separator).is_some_and(|sep| sep.collapsed)
}

/// Collapses (`collapsed` true) or expands every separator in `rows`; mods are left as
/// they are. Whether any separator changed.
fn fold_all(rows: &mut [ModRow], collapsed: bool) -> bool {
    let mut changed = false;
    for row in rows.iter_mut().filter(|r| r.separator && r.collapsed != collapsed) {
        row.collapsed = collapsed;
        changed = true;
    }
    changed
}

/// `rows` with the separator at `from` and the mods under it moved to the gap before row
/// `gap` (0 to `rows.len()`, both taken from the list as it is on the page). A drop inside
/// its own group leaves the list as it is. Locked mods inside the group move with it: the
/// group is one row to the page.
fn move_group(rows: &[ModRow], from: usize, gap: usize) -> Vec<ModRow> {
    if rows.get(from).is_none_or(|r| !r.separator) {
        return rows.to_vec();
    }
    let end = rows[from + 1..].iter().position(|r| r.separator).map_or(rows.len(), |i| from + 1 + i);
    if gap > from && gap < end {
        return rows.to_vec();
    }
    let mut moved = rows.to_vec();
    let group: Vec<ModRow> = moved.drain(from..end).collect();
    let at = if gap >= end { gap - group.len() } else { gap }; // `gap <= from` lands above the group.
    let at = at.min(moved.len());
    for (i, row) in group.into_iter().enumerate() {
        moved.insert(at + i, row);
    }
    moved
}

fn insertion_index(centers: &[f32], y: f32) -> usize {
    centers.iter().filter(|c| **c < y).count()
}

/// The index row `from` ends at when dropped into gap `gap` (taken out first, so a gap below
/// it is one less).
fn move_target(from: usize, gap: usize) -> usize {
    if gap > from {
        gap - 1
    } else {
        gap
    }
}

/// `body` cut after the paragraph that passes [`PREVIEW_CHARS`], unless `open`; whether it
/// was long enough to cut.
fn preview(body: &str, open: bool) -> (&str, bool) {
    if body.len() <= PREVIEW_CHARS {
        return (body, false);
    }
    // A byte count can fall inside a character (`·`, `—`); start at the next whole one.
    let from = (PREVIEW_CHARS..=body.len()).find(|&i| body.is_char_boundary(i)).unwrap_or(body.len());
    let at = body[from..].find("\n\n").map(|i| i + from);
    match at {
        Some(at) if !open => (&body[..at], true),
        Some(_) => (body, true),
        None => (body, false),
    }
}

/// Where row `row` of a list is after row `removed` was taken out: one up when it was below,
/// gone when it was that row.
fn row_after_remove(row: usize, removed: usize) -> Option<usize> {
    match row.cmp(&removed) {
        std::cmp::Ordering::Less => Some(row),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(row - 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listed_mod_without_a_folder_keeps_its_row_and_a_new_folder_starts_off() {
        let root = std::env::temp_dir().join(format!("nvf-missing-rows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = fnv_install::EngineHome::new(&root);
        std::fs::create_dir_all(home.mods().join("Here")).unwrap();
        let seen = |home: &fnv_install::EngineHome| super::load_mod_rows(home).into_iter().map(|r| (r.name, r.on)).collect::<Vec<_>>();
        assert_eq!(seen(&home), [("Here".to_string(), true)], "no list yet: on");
        std::fs::write(root.join("mod-order.txt"), "+Here\r\n+Gone\r\n").unwrap();
        std::fs::create_dir_all(home.mods().join("Added")).unwrap();
        assert_eq!(seen(&home), [("Gone".to_string(), true), ("Here".to_string(), true), ("Added".to_string(), false)]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_rename_that_changes_only_the_case_is_refused() {
        let t = std::env::temp_dir().join(format!("nvf-app-rename-case-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("Some Mod")).unwrap();
        assert!(App::rename_mod_dir(&t, "Some Mod", "some mod").is_err());
        assert!(t.join("Some Mod").is_dir());
        // A real rename moves the folder.
        App::rename_mod_dir(&t, "Some Mod", "Other Mod").unwrap();
        assert!(t.join("Other Mod").is_dir() && !t.join("Some Mod").exists());
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn a_removed_tool_row_moves_the_rows_below_it_up() {
        assert_eq!(row_after_remove(0, 2), Some(0));
        assert_eq!(row_after_remove(2, 2), None);
        assert_eq!(row_after_remove(3, 2), Some(2));
        assert_eq!(row_after_remove(1, 0), Some(0));
    }

    #[test]
    fn mo2s_meta_ini_at_the_top_is_not_a_mod_file() {
        let t = std::env::temp_dir().join(format!("nvf-app-metaini-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("sound").join("fx")).unwrap();
        std::fs::create_dir_all(t.join("fomod")).unwrap();
        std::fs::write(t.join("meta.ini"), "[General]\n").unwrap();
        std::fs::write(t.join("sound").join("fx").join("meta.ini"), "").unwrap();
        std::fs::write(t.join("fomod").join("info.xml"), "").unwrap();
        std::fs::write(t.join("readme.txt"), "").unwrap();
        assert_eq!(mod_file_keys(&t), ["fomod/info.xml", "readme.txt", "sound/fx/meta.ini"]);
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn a_dot_folder_in_the_mods_folder_is_not_searched_for_mods() {
        let t = std::env::temp_dir().join(format!("nvf-app-dotdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let mods = t.join("mods");
        std::fs::create_dir_all(mods.join(crate::fomod::STAGING).join("Mod")).unwrap();
        let profile = t.join("profiles").join("Default");
        std::fs::create_dir_all(&profile).unwrap();
        assert_eq!(App::find_mod_dir(&profile, "Mod", Some(&mods)), None);
        std::fs::create_dir_all(mods.join("Group").join("Mod")).unwrap();
        assert_eq!(App::find_mod_dir(&profile, "Mod", Some(&mods)), Some(mods.join("Group").join("Mod")));
        let _ = std::fs::remove_dir_all(&t);
    }

    /// #7242 review: a `mod-order.txt` line left out as not a mod is logged only when its
    /// folder is in the mods folder (matched ignoring ASCII case), and only once.
    #[test]
    fn a_left_out_line_is_logged_only_when_its_folder_exists() {
        let t = std::env::temp_dir().join(format!("nvf-app-leftout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let mods = t.join("mods");
        std::fs::create_dir_all(mods.join("config")).unwrap();
        std::fs::create_dir_all(mods.join("MyMod")).unwrap();
        std::fs::write(mods.join("meshes"), b"").unwrap();
        let listed = "+Config\n+MyMod\n-Textures\n+Meshes\n";
        let none = HashSet::new();
        assert_eq!(App::left_out_folders(&mods, listed, &none), vec!["Config".to_string()]);
        let logged: HashSet<String> = ["config".to_string()].into();
        assert!(App::left_out_folders(&mods, listed, &logged).is_empty());
        assert!(App::left_out_folders(&t.join("no-mods"), listed, &none).is_empty());
        let _ = std::fs::remove_dir_all(&t);
    }

    /// Azza's review of #3723 item 10: Play Co-Op starts the plain game, as Play's main
    /// menu start does, with no co-op program and no co-op arguments.
    #[test]
    fn play_coop_starts_the_plain_game_at_its_main_menu() {
        assert_eq!(COOP_START.args(), Start::MainMenu.args());
        assert!(COOP_START.args().iter().all(|a| !a.contains("coop") && a != "--host" && a != "--join"));
        assert!(launch::GAME_EXE == "nvforever.exe" || launch::GAME_EXE == "nvforever");
    }

    /// #8237 review: Play lists hand-copied folders off, so it says so instead of starting
    /// quietly with them unloaded.
    #[test]
    fn new_folders_listed_message_names_the_count() {
        assert_eq!(new_folders_listed_message(0), None);
        assert_eq!(new_folders_listed_message(1).as_deref(), Some("1 new mod folder was added to the list, off: tick it on the Mods page to load it."));
        assert_eq!(new_folders_listed_message(2).as_deref(), Some("2 new mod folders were added to the list, off: tick them on the Mods page to load them."));
    }

    /// The page names the game's own menu entries, so a renamed entry shows up here.
    #[test]
    fn coop_page_names_the_games_menu_entries() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../engine/nvf-play/src/");
        let lobby = std::fs::read_to_string(format!("{root}lobby.rs")).unwrap();
        let menu = std::fs::read_to_string(format!("{root}main_menu.rs")).unwrap();
        for name in ["Create Lobby", "Join Lobby"] {
            assert!(COOP_ABOUT.contains(name) && (lobby.contains(&format!("\"{name}\"")) || menu.contains(&format!("\"{name}\""))), "{name}");
        }
        assert!(lobby.contains("const TITLE: &str = \"Co-op\";") && lobby.contains("key: COOP_KEY") && lobby.contains("label: \"Co-op\"") && lobby.contains("pub const COOP_KEY: &str = \"coop\";"));
        assert!(COOP_ABOUT.contains(nvf_settings_layout::COOP_TAB) && COOP_ABOUT.contains("Settings"));
        assert!(nvf_settings_layout::SECTIONS.iter().any(|s| s.placement.tab == nvf_settings_layout::COOP_TAB && s.keys.contains(&"coop")));
    }

    /// #5085: the Benchmark page names TTW only when it runs TTW's scenes, and its fixed look's
    /// window is the engine's benchmark window (`--size`'s default).
    #[test]
    fn benchmark_page_words() {
        assert_eq!(bench_scenes_line(false), "The 8 New Vegas scenes.");
        assert!(!bench_scenes_line(false).contains("Tale of Two") && !bench_scenes_line(false).contains("TTW"));
        assert_eq!(bench_scenes_line(true), "The 8 New Vegas scenes, then the 3 Tale of Two Wastelands scenes: two runs, one after the other.");
        let main = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../engine/nvforever/src/main.rs")).unwrap();
        let size = main.split_once("\n    size: String,").and_then(|(before, _)| before.lines().last()).and_then(|l| l.split('"').nth(1)).unwrap();
        assert!(size.contains('x') && BENCH_FIXED.contains(&size.replace('x', "×")), "{size}");
        assert!(BENCH_TIME.contains("{n}"));
        // The Quality choice names the game's own row, where it is, and the files the engine reads.
        let quality = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../engine/nvforever/src/quality.rs")).unwrap();
        assert!(quality.contains("label: \"Quality preset\",") && BENCH_QUALITY.contains("Quality preset row") && BENCH_QUALITY.contains("Settings › Graphics"));
        for t in [crate::bench::Tier::Low, crate::bench::Tier::VeryHigh] {
            assert!(BENCH_QUALITY.contains(t.file()) && BENCH_NO_QUALITY.contains(t.file()), "{}", t.file());
        }
        // Where reports are turned on: the Settings page's Gameplay tab, its Bug Reports rows.
        let layout = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../nvf-settings-layout/src/lib.rs")).unwrap();
        assert!(layout.contains("section(\"Gameplay\", Some(\"Bug Reports\"), &[\"send-reports\""));
        assert!(layout.contains("section(\"Graphics\", Some(\"Quality\"), &[\"quality\"])"));
        assert!(BENCH_UPLOAD_OFF.contains("Settings › Gameplay › Bug Reports"));
        // The box shows with `[Reports] Send=1` only.
        assert!(reports_on("[Reports]\nSend=1\n") && !reports_on("[Reports]\nSend=0\n") && !reports_on("") && !reports_on("[Settings]\nSend=1\n"));
    }

    /// #3117: the close guard holds the window only during the swap; once the new launcher
    /// was started the old one's own close goes through.
    #[test]
    fn the_update_aid_presses_update_now_once_and_not_in_the_new_launcher() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
        assert!(auto_update(Some("now"), true, args(&[])));
        assert!(!auto_update(Some("now"), false, args(&[])), "never in a release's launcher");
        assert!(!auto_update(None, true, args(&[])));
        assert!(!auto_update(Some("later"), true, args(&[])));
        assert!(!auto_update(Some("now"), true, args(&["--updated"])), "the started launcher does not update again");
        assert!(!auto_update(Some("now"), true, args(&["--rolled-back"])));
    }

    #[test]
    fn the_window_closes_once_the_new_launcher_started() {
        assert!(Upd::Installing.refuses_close());
        let after = Upd::installed(&Ok(()));
        assert!(matches!(after, Upd::Closing));
        assert!(!after.refuses_close());
        // The new launcher did not start: the window stays, usable and closable by hand.
        let after = Upd::installed(&Err("no such file".into()));
        assert!(matches!(after, Upd::Idle));
        assert!(!after.refuses_close());
        for u in [Upd::Idle, Upd::Working { phase: Phase::Checking, done: 0, total: 0 }, Upd::Failed(String::new())] {
            assert!(!u.refuses_close());
        }
    }

    /// #3483: the Game folder page's NVForever.ini card writes only the keys it changed, keeps
    /// every other line (`[Game] Path` among them), and checks only a changed program, so a
    /// saved one that went missing does not stop the other keys being saved.
    #[test]
    fn the_ini_card_writes_only_what_changed() {
        let text = "; mine\n[Game]\nPath=F:\\FNV\n\n[Launcher]\nExe=D:\\gone\\nvforever.exe\n\n[Settings]\nhud-colour=Amber\n";
        let was = IniForm::read(text);
        assert_eq!(was, IniForm { start: crate::start::Fields::original(), exe: "D:\\gone\\nvforever.exe".into(), news: true, close: false });
        let no = |_: &str| false;
        let yes = |_: &str| true;
        // Nothing changed: nothing checked, the text as it was.
        assert!(was.check(&was, no).is_ok());
        assert_eq!(was.apply(&was, text), text);
        // CloseOnPlay alone, though the saved program is not there now.
        let close = IniForm { close: true, ..was.clone() };
        assert!(close.check(&was, no).is_ok());
        assert_eq!(
            close.apply(&was, text),
            "; mine\n[Game]\nPath=F:\\FNV\n\n[Launcher]\nExe=D:\\gone\\nvforever.exe\nCloseOnPlay=1\n\n[Settings]\nhud-colour=Amber\n"
        );
        // A changed program must be a file; an empty one clears the key.
        let exe = IniForm { exe: " C:\\NVF\\nvforever.exe ".into(), ..was.clone() };
        assert!(exe.check(&was, no).is_err());
        assert!(exe.check(&was, yes).is_ok());
        assert!(exe.apply(&was, text).contains("\nExe=C:\\NVF\\nvforever.exe\n"));
        let cleared = IniForm { exe: String::new(), ..was.clone() };
        assert!(cleared.check(&was, no).is_ok());
        assert!(cleared.apply(&was, text).contains("\nExe=\n"));
        // A file without a [Launcher] section gets one at the end.
        let bare = "[Game]\nPath=F:\\FNV\n";
        let was = IniForm::read(bare);
        assert_eq!(IniForm { news: false, ..was.clone() }.apply(&was, bare), "[Game]\nPath=F:\\FNV\n\n[Launcher]\nNews=0\n");
    }

    /// A size reads in bytes below 1 KB, then KB, MB and GB with one decimal.
    #[test]
    fn a_size_reads_in_bytes_kb_mb_and_gb() {
        assert_eq!(byte_size(3), "3 B");
        assert_eq!(byte_size(1536), "1.5 KB");
        assert_eq!(byte_size(2 * 1024 * 1024), "2.0 MB");
        assert_eq!(byte_size(3 * 1024 * 1024 * 1024 + 512 * 1024 * 1024), "3.5 GB");
    }

    /// The Overwrite tab lists every file below the folder with its size, in path order, and says
    /// where the bytes are that it counted.
    #[test]
    fn the_overwrite_tab_lists_paths_and_sizes() {
        let dir = std::env::temp_dir().join(format!("nvforever-overwrite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Textures/Set")).unwrap();
        std::fs::write(dir.join("Mine.esp"), b"esp").unwrap();
        std::fs::write(dir.join("Textures/Set/Rock.dds"), vec![0u8; 2048]).unwrap();
        assert_eq!(
            overwrite_files(&dir),
            vec![("Mine.esp".to_string(), 3), ("Textures/Set/Rock.dds".to_string(), 2048)]
        );
        // A folder that is not there yet lists nothing rather than failing.
        assert!(overwrite_files(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A start before the Mods page was opened checks masters from disk: a master in the
    /// game's `Data` is found there, so the plugin is not left out; without the Data scan
    /// (the empty page caches a start used to check against) it would be.
    #[test]
    fn a_start_checks_masters_against_data_from_disk() {
        fn plugin(masters: &[&str]) -> Vec<u8> {
            let mut body = Vec::new();
            for m in masters {
                body.extend_from_slice(b"MAST");
                body.extend_from_slice(&((m.len() + 1) as u16).to_le_bytes());
                body.extend_from_slice(m.as_bytes());
                body.push(0);
            }
            let mut out = b"TES4".to_vec();
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&[0u8; 16]);
            out.extend(body);
            out
        }
        let root = std::env::temp_dir().join(format!("nvforever-master-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (mods, data) = (root.join("mods"), root.join("Data"));
        std::fs::create_dir_all(mods.join("ModA")).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(mods.join("ModA").join("ModA.esp"), plugin(&["FalloutNV.esm"])).unwrap();
        std::fs::write(data.join("FalloutNV.esm"), plugin(&[])).unwrap();
        std::fs::write(data.join("readme.txt"), b"not a plugin").unwrap();
        let data_files = data_plugin_files(&data);
        assert_eq!(data_files.keys().collect::<Vec<_>>(), vec!["falloutnv.esm"]);
        let rows = vec![ModRow::module("ModA", true)];
        let order = vec![("FalloutNV.esm".to_string(), true), ("ModA.esp".to_string(), true)];
        let check = |data: &HashMap<String, PathBuf>| {
            let files = master_sources(Some(&mods), &rows, data);
            let masters: HashMap<String, plugins::Masters> = files.iter().map(|(k, p)| (k.clone(), plugins::read_masters(p))).collect();
            let present: HashSet<String> = files.into_keys().collect();
            crate::modlist::plugins_left_out(&crate::modlist::check_masters(&order, &present, &masters))
        };
        assert_eq!(check(&data_files), 0);
        assert_eq!(check(&HashMap::new()), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The Downloads tab lists the archives kept in the folder, in name order, and reads an
    /// install record's archive name back out of its line.
    #[test]
    fn the_library_lists_kept_archives() {
        let dir = std::env::temp_dir().join(format!("nvforever-downloads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("Two.7z"), b"seven").unwrap();
        std::fs::write(dir.join("one.zip"), b"zip").unwrap();
        std::fs::write(dir.join("sub/inner.zip"), b"nested").unwrap();
        std::fs::write(dir.join("Big.7z.part"), b"cut").unwrap();
        assert_eq!(download_files(&dir), vec![("one.zip".to_string(), 3), ("Two.7z".to_string(), 5)]);
        assert!(download_files(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(source_file("from Quests.7z · 2026-11-27-101010"), Some("Quests.7z"));
        assert_eq!(source_file("from a · b · c"), Some("a"));
        assert_eq!(source_file("Quests.7z"), None);
    }

    /// #4313: the card's Save writes the new game's start only when it changed, as its other
    /// keys, and keeps every other line; switching TTW on and back off before Save writes nothing.
    #[test]
    fn the_ini_card_writes_the_start_only_when_it_changed() {
        use crate::start::Fields;
        let text = "[General]\nsCharGenQuest=001FFFF8\nsIntroMovie=\n\n[Launcher]\nNews=0\n\n[Settings]\nhud-colour=Amber\n";
        let was = IniForm::read(text);
        assert!(was.start.is_ttw());
        // TTW off: the base game's two lines, nothing else changed.
        let off = IniForm { start: Fields::original(), ..was.clone() };
        assert!(off.check(&was, |_| false).is_ok());
        assert_eq!(off.apply(&was, text), "[General]\nsCharGenQuest=00102037\nsIntroMovie=FNVIntro.bik\n\n[Launcher]\nNews=0\n\n[Settings]\nhud-colour=Amber\n");
        assert_eq!(IniForm::read(&off.apply(&was, text)), off);
        // Another mod's start, from the Custom… window.
        let custom = IniForm { start: Fields { quest: "MyStart".into(), film: "Mine.bik".into(), no_film: false }, ..was.clone() };
        let out = custom.apply(&was, text);
        assert_eq!(ini_get(&out, "General", "sCharGenQuest").as_deref(), Some("MyStart"));
        assert_eq!(ini_get(&out, "General", "sIntroMovie").as_deref(), Some("Mine.bik"));
        // News alone leaves the start's lines as they are.
        let news = IniForm { news: true, ..was.clone() };
        assert_eq!(news.apply(&was, text), "[General]\nsCharGenQuest=001FFFF8\nsIntroMovie=\n\n[Launcher]\nNews=1\n\n[Settings]\nhud-colour=Amber\n");
        // On and back off before Save: the form is as read, nothing to write.
        let back = IniForm { start: Fields::ttw(), ..was.clone() };
        assert_eq!(back, was);
        assert_eq!(back.apply(&was, text), text);
    }

    #[test]
    fn parts_as_the_ini_keeps_them() {
        assert_eq!(part_text(0.5), "0.50");
        assert_eq!(part_text(1.0 / 3.0), "0.333");
        assert_eq!(part_text(1.2), "1.00");
        assert_eq!(part_text(0.25), "0.25");
    }

    /// The launcher's controls drawn with no window (egui headless), the pointer driven by
    /// events as a player's mouse would: what each frame's control returned and where its
    /// words were drawn.
    struct Headless {
        ctx: egui::Context,
        time: f64,
    }

    type Words = Vec<(String, egui::Pos2)>;

    impl Headless {
        fn new() -> Headless {
            Headless { ctx: egui::Context::default(), time: 0.0 }
        }

        /// One frame with `events`: the control's answer and the frame's words with their middles.
        fn frame(&mut self, events: Vec<egui::Event>, kind: &menu::Kind, v: &str) -> (Option<String>, Words) {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut got = None;
            let out = self.ctx.run_ui(input, |ui| got = menu_control(ui, "row", kind, v, 260.0));
            let mut words = Vec::new();
            for c in &out.shapes {
                collect_words(&c.shape, &mut words);
            }
            out.drop_without_applying_deltas();
            (got, words)
        }

        /// Frames with no input until the layout settles; every answer they gave.
        fn idle(&mut self, kind: &menu::Kind, v: &str) -> Vec<String> {
            (0..3).filter_map(|_| self.frame(Vec::new(), kind, v).0).collect()
        }

        /// A press at `from`, a move to `to`, a release: every answer on the way.
        fn drag(&mut self, kind: &menu::Kind, v: &str, from: egui::Pos2, to: egui::Pos2) -> Vec<String> {
            let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let steps = [
                vec![egui::Event::PointerMoved(from)],
                vec![press(from, true)],
                vec![egui::Event::PointerMoved(from.lerp(to, 0.5))],
                vec![egui::Event::PointerMoved(to)],
                vec![press(to, false)],
                vec![],
            ];
            steps.into_iter().filter_map(|e| self.frame(e, kind, v).0).collect()
        }

        fn click(&mut self, kind: &menu::Kind, v: &str, at: egui::Pos2) -> Vec<String> {
            self.drag(kind, v, at, at)
        }

        /// The middle of the words `w` as drawn now.
        fn find(&mut self, kind: &menu::Kind, v: &str, w: &str) -> egui::Pos2 {
            let (_, words) = self.frame(Vec::new(), kind, v);
            words.iter().filter(|(t, _)| t == w).map(|(_, p)| *p).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap_or_else(|| panic!("{w:?} not drawn: {words:?}"))
        }
    }

    fn collect_words(s: &egui::Shape, out: &mut Words) {
        match s {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.rect.center().to_vec2())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect_words(s, out)),
            _ => {}
        }
    }

    fn slider(min: f32, step: f32, words: &[&str]) -> menu::Kind {
        let steps = words.iter().enumerate().map(|(i, w)| menu::Step { value: min + i as f32 * step, label: w.to_string() }).collect();
        menu::Kind::Slider { min, step, steps }
    }

    fn kill_camera() -> menu::Kind {
        let c = |name: &str, label: &str| menu::Choice { name: name.into(), label: label.into() };
        menu::Kind::List { choices: vec![c("Last enemy", "Last Enemy"), c("Every kill", "Every Kill"), c("Off", "Off")] }
    }

    /// Opening a tab changes nothing: no row's control answers without the player.
    #[test]
    fn a_drawn_row_changes_nothing() {
        let cases = [
            (menu::Kind::Switch, "1"),
            (menu::Kind::Switch, "0"),
            // Off the slider's own grid but on the game's (steps from 0): the bug of ee6450871.
            (menu::Kind::Slider { min: 0.1, step: 0.05, steps: vec![] }, "0.35"),
            (menu::Kind::Slider { min: 0.05, step: 1.0 / 30.0, steps: vec![] }, "0.333"),
            // Out of the range (an older build's value): kept, not clamped by drawing it.
            (menu::Kind::Slider { min: 0.2, step: 0.1, steps: vec![] }, "0.10"),
            (menu::Kind::Slider { min: 0.0, step: 0.1, steps: vec![] }, "1.50"),
            (slider(0.0, 0.25, &["Very Easy", "Easy", "Normal", "Hard", "Very Hard"]), "0.75"),
            (kill_camera(), "Last enemy"),
        ];
        for (kind, v) in cases {
            assert_eq!(Headless::new().idle(&kind, v), Vec::<String>::new(), "{kind:?} at {v}");
        }
    }

    #[test]
    fn a_slider_dragged_to_its_ends_is_the_games_first_and_last_value() {
        let kind = menu::Kind::Slider { min: 0.1, step: 0.05, steps: vec![] };
        let rail = egui::Pos2::new(20.0, 10.0);
        let mut h = Headless::new();
        h.idle(&kind, "0.35");
        assert_eq!(h.drag(&kind, "0.35", rail, egui::Pos2::new(2000.0, 10.0)).last().map(String::as_str), Some("1.00"));
        let mut h = Headless::new();
        h.idle(&kind, "0.35");
        assert_eq!(h.drag(&kind, "0.35", rail, egui::Pos2::new(-500.0, 10.0)).last().map(String::as_str), Some("0.10"), "its start, not 0");
        // Moved part of the way: onto a step of the game's (from 0), to the thousandth.
        let mut h = Headless::new();
        h.idle(&kind, "0.35");
        let got = h.drag(&kind, "0.35", rail, egui::Pos2::new(63.0, 10.0));
        let last = got.last().expect("moved");
        let v: f32 = last.parse().unwrap();
        assert!((0.1..=1.0).contains(&v) && ((v / 0.05).round() * 0.05 - v).abs() < 1e-4, "{last} is not on a step of 0.05");
    }

    #[test]
    fn a_slider_shows_the_games_words_for_its_steps() {
        let kind = slider(0.0, 0.25, &["Very Easy", "Easy", "Normal", "Hard", "Very Hard"]);
        let mut h = Headless::new();
        h.idle(&kind, "0.75");
        h.find(&kind, "0.75", "Hard");
        let got = h.drag(&kind, "0.75", egui::Pos2::new(20.0, 10.0), egui::Pos2::new(-500.0, 10.0));
        assert_eq!(got.last().map(String::as_str), Some("0.00"));
        h.find(&kind, "0.00", "Very Easy");
    }

    #[test]
    fn a_list_shows_the_games_words_and_keeps_the_choices_name() {
        let kind = kill_camera();
        let mut h = Headless::new();
        h.idle(&kind, "Last enemy");
        let shown = h.find(&kind, "Last enemy", "Last Enemy");
        assert!(h.click(&kind, "Last enemy", shown).is_empty(), "opening the list changes nothing");
        let every = h.find(&kind, "Last enemy", "Every Kill");
        assert_eq!(h.click(&kind, "Last enemy", every), ["Every kill"], "the INI keeps the name, not the words");
        // The chosen one picked again: no change.
        let mut h = Headless::new();
        h.idle(&kind, "Last enemy");
        let shown = h.find(&kind, "Last enemy", "Last Enemy");
        h.click(&kind, "Last enemy", shown);
        let item = h.find(&kind, "Last enemy", "Last Enemy");
        assert!(item.y > shown.y, "the open list's own line");
        assert!(h.click(&kind, "Last enemy", item).is_empty(), "the chosen one picked again");
    }

    #[test]
    fn a_switch_clicked_flips() {
        for (from, to) in [("0", "1"), ("1", "0")] {
            let mut h = Headless::new();
            h.idle(&menu::Kind::Switch, from);
            assert_eq!(h.click(&menu::Kind::Switch, from, egui::Pos2::new(20.0, 10.0)), [to]);
        }
    }

    /// A menu file the game did not write as it should (a hand edit, a broken write) draws
    /// and answers without a panic, and a moved slider stays a value the game reads.
    #[test]
    fn odd_rows_draw_and_answer_without_a_panic() {
        let c = |n: &str| menu::Choice { name: n.into(), label: n.into() };
        let kinds = [
            menu::Kind::Slider { min: 2.0, step: 0.1, steps: vec![] },
            menu::Kind::Slider { min: -1.0, step: -0.5, steps: vec![] },
            menu::Kind::Slider { min: 0.0, step: 0.0, steps: vec![] },
            menu::Kind::Slider { min: 0.0, step: 0.5, steps: vec![menu::Step { value: 0.0, label: String::new() }] },
            menu::Kind::List { choices: vec![] },
            menu::Kind::List { choices: vec![c("A"), c("A"), c("")] },
        ];
        for kind in &kinds {
            for v in ["0.5", "abc", "", "A", "1e9", "-3"] {
                let mut h = Headless::new();
                h.idle(kind, v);
                let got = h.drag(kind, v, egui::Pos2::new(20.0, 10.0), egui::Pos2::new(2000.0, 10.0));
                if let (menu::Kind::Slider { .. }, Some(n)) = (kind, got.last()) {
                    let x: f32 = n.parse().unwrap_or_else(|_| panic!("{kind:?} at {v}: {n} is not a number"));
                    assert!(x.is_finite() && (0.0..=1.0).contains(&x), "{kind:?} at {v}: {n} out of 0..1");
                }
            }
        }
    }

    #[test]
    fn the_games_rules_hold_as_the_game_has_them() {
        let rule = |parent: &str, choices: &[&str]| menu::Rule { parent: parent.into(), choices: choices.iter().map(|c| c.to_string()).collect(), why: String::new() };
        let c = |n: &str| menu::Choice { name: n.into(), label: n.into() };
        let shadows = menu::Kind::List { choices: vec![c("Off"), c("Performance"), c("Quality")] };
        // A row it needs on: a switch on, a list past its first choice.
        assert!(rule_holds(&rule("glow", &[]), Some(&menu::Kind::Switch), "1", "1"));
        assert!(!rule_holds(&rule("glow", &[]), Some(&menu::Kind::Switch), "0", "0"));
        assert!(!rule_holds(&rule("sun-shadows", &[]), Some(&shadows), "Off", "Off"));
        assert!(rule_holds(&rule("sun-shadows", &[]), Some(&shadows), "Quality", "Quality"));
        // Built in (no kind): by the value.
        assert!(!rule_holds(&rule("sun-shadows", &[]), None, "Off", "Off"));
        assert!(!rule_holds(&rule("glow", &[]), None, "", ""));
        assert!(rule_holds(&rule("glow", &[]), None, "1", "1"));
        // On one of its choices, by name (the frame generation's `dlss` named DLSS).
        assert!(rule_holds(&rule("frame-generation", &["DLSS"]), None, "dlss", "DLSS"));
        assert!(!rule_holds(&rule("upscaler", &["FSR 3.1", "DLSS"]), None, "Off", "Off"));
        assert!(rule_holds(&rule(nvf_settings_layout::DEVICE_ROW, &["Controller"]), None, "controller", "controller"));
        // A switch on one of its choices, On or Off, as the game names them (#3009).
        assert!(rule_holds(&rule("physical-pbr", &["Off"]), Some(&menu::Kind::Switch), "0", "0"));
        assert!(!rule_holds(&rule("physical-pbr", &["Off"]), Some(&menu::Kind::Switch), "1", "1"));
        assert!(rule_holds(&rule("physical-pbr", &["Off"]), None, "0", "0"));
        assert!(!rule_holds(&rule("physical-pbr", &["Off"]), None, "1", "1"));
        assert!(rule_holds(&rule("physical-pbr", &["On"]), None, "1", "1"));
        // A built-in switch written by hand as the game also reads it (true/false, on/off,
        // yes/no, any case): a switch all the same.
        for on in ["true", "On", "yes"] {
            assert!(!rule_holds(&rule("physical-pbr", &["Off"]), None, on, on), "{on}");
            assert!(rule_holds(&rule("physical-pbr", &["On"]), None, on, on), "{on}");
            assert!(rule_holds(&rule("glow", &[]), None, on, on), "{on}");
        }
        for off in ["false", "no", "FALSE"] {
            assert!(rule_holds(&rule("physical-pbr", &["Off"]), None, off, off), "{off}");
            assert!(!rule_holds(&rule("glow", &[]), None, off, off), "{off}");
            assert!(!rule_holds(&rule("glow", &[]), Some(&menu::Kind::Switch), off, off), "{off}");
        }
        // The shared rules of #3009's rows under Physical lighting (built in, by the value): the
        // lamp shadows and the bounce light outdoors greyed, the look not (it sets the bounce's
        // gain there).
        let live_under_physical = |key: &str| nvf_settings_layout::needs(key).into_iter().filter(|r| r.parent == "physical-pbr").all(|r| rule_holds(&menu::Rule::of(r, |w| w.to_string()), None, "1", "1"));
        assert!(!live_under_physical("rt-lamp-shadows"), "greyed under Physical lighting");
        assert!(!live_under_physical("rt-bounce-light-outdoors"), "greyed under Physical lighting");
        let live_without_physical = |key: &str| nvf_settings_layout::needs(key).into_iter().filter(|r| r.parent == "physical-pbr").all(|r| rule_holds(&menu::Rule::of(r, |w| w.to_string()), None, "0", "0"));
        assert!(live_without_physical("rt-lamp-shadows") && live_without_physical("rt-bounce-light-outdoors"), "live with Physical lighting off");
        assert!(live_under_physical("rt-bounce-look"), "live under Physical lighting");
        // A switch on one of its choices, On or Off, as the INI keeps it (#5135).
        for kind in [Some(&menu::Kind::Switch), None] {
            assert!(rule_holds(&rule("terrain-anti-tiling", &["Off"]), kind, "0", "0"));
            assert!(rule_holds(&rule("terrain-anti-tiling", &["Off"]), kind, "", ""), "not in the INI: off");
            assert!(!rule_holds(&rule("terrain-anti-tiling", &["Off"]), kind, "1", "1"));
            assert!(rule_holds(&rule("terrain-anti-tiling", &["On"]), kind, "1", "1"));
        }
        // Typed into a slider of words: the word's part, else a number.
        let words: Vec<String> = ["Low", "Medium", "High"].map(String::from).to_vec();
        assert_eq!((word_part(&words, " high "), word_part(&words, "medium"), word_part(&words, "0.25")), (Some(1.0), Some(0.5), Some(0.25)));
        assert_eq!((word_part(&words, "Ultra"), word_part(&["Only".to_string()], "only")), (None, Some(0.0)));
        // Issue #6632: a number typed where the words show numbers is the word showing the
        // nearest, held to the ends; a percentage slider takes "75" or "75%".
        let grid: Vec<String> = ["Off", "5 x 5", "7 x 7", "9 x 9"].map(String::from).to_vec();
        assert_eq!((word_part(&grid, "6"), word_part(&grid, "20"), word_part(&grid, "off")), (Some(f64::from(1.0f32 / 3.0)), Some(1.0), Some(0.0)));
        assert_eq!((menu::typed_percent("75"), menu::typed_percent(" 75 % "), menu::typed_percent("lots")), (Some(0.75), Some(0.75), None));
    }

    #[test]
    fn a_moved_slider_is_fitted_as_the_game_fits_it() {
        // Steps from 0 as the game counts them, not from the slider's start.
        assert_eq!(part_text(game_fit(0.52, 0.1, 0.05)), "0.50");
        assert_eq!(part_text(game_fit(0.01, 0.1, 0.05)), "0.10", "not below the start");
        assert_eq!(part_text(game_fit(0.34, 0.0, 1.0 / 30.0)), "0.333");
        assert_eq!(part_text(game_fit(2.0, 0.0, 0.25)), "1.00");
    }

    #[test]
    fn only_real_place_names_are_shown() {
        assert_eq!(shown_place("The Tops Presidential Suite"), Some("The Tops Presidential Suite"));
        assert_eq!(shown_place("Goodsprings"), None);
        assert_eq!(shown_place("StripFSGate"), None);
        assert_eq!(shown_place("WastelandNV (-15, -13)"), None);
        assert_eq!(shown_place(""), None);
        assert_eq!(shown_place("Prospector Saloon"), Some("Prospector Saloon"));
    }

    #[test]
    fn links_are_taken_from_egui() {
        let ctx = egui::Context::default();
        let mut taken = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.ctx().open_url(egui::OpenUrl::new_tab("https://nv-forever.com"));
            ui.ctx().copy_text("kept".into());
            taken = take_links(ui.ctx());
        });
        assert_eq!(taken, ["https://nv-forever.com"]);
        assert!(!out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::OpenUrl(_))));
        assert!(out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(_))));
        // The test never draws, so the font atlas is unused. egui panics if it is dropped dirty.
        out.textures_delta.clear();
    }

    #[test]
    fn a_saved_profile_reads_back_in_page_order() {
        let dir = std::env::temp_dir().join(format!("nvforever-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rows = vec![
            super::ModRow::module("A", false),
            super::ModRow::module("B", true),
            super::ModRow::module("C", true),
        ];
        let list = fnv_install::plugins::PluginList {
            entries: vec![
                fnv_install::plugins::PluginEntry { name: "FalloutNV.esm".into(), active: true },
                fnv_install::plugins::PluginEntry { name: "Off.esp".into(), active: false },
                fnv_install::plugins::PluginEntry { name: "On.esp".into(), active: true },
            ],
        };
        let saved = dir.join("Road");
        super::App::write_profile_lists(&saved, &rows, Some(&list)).unwrap();
        std::fs::write(saved.join("notes.txt"), "keep").unwrap();
        let replaced = super::App::write_profile_lists(&saved, &rows, Some(&list)).unwrap();
        assert!(replaced);
        assert_eq!(std::fs::read_to_string(saved.join("notes.txt")).unwrap(), "keep");
        let mods = std::fs::read_to_string(saved.join("modlist.txt")).unwrap();
        let plugins_text = std::fs::read_to_string(saved.join("plugins.txt")).unwrap();
        let order = std::fs::read_to_string(saved.join("loadorder.txt")).unwrap();
        assert_eq!(
            super::App::profile_mod_rows(&mods),
            vec![("A".into(), false), ("B".into(), true), ("C".into(), true)]
        );
        assert_eq!(super::App::profile_plugin_names(&order), vec!["FalloutNV.esm", "Off.esp", "On.esp"]);
        assert_eq!(super::App::profile_plugin_names(&plugins_text), vec!["FalloutNV.esm", "On.esp"]);
        assert!(mods.lines().next().unwrap().starts_with("+C"));
        assert!(super::App::profile_folder_name("").is_err());
        assert!(super::App::profile_folder_name("a/b").is_err());
        assert_eq!(super::App::profile_folder_name(" Road ").unwrap(), "Road");
        assert!(super::App::under_original_documents(std::path::Path::new("/home/me/Documents/My Games/FalloutNV/saves")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_profile_menu_copies_lists_and_a_mod_moves_aside() {
        let root = std::env::temp_dir().join(format!("nvforever-menu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let profiles = root.join("profiles");
        let saved = profiles.join("Road");
        std::fs::create_dir_all(&saved).unwrap();
        std::fs::write(saved.join("modlist.txt"), "+A\n").unwrap();
        std::fs::write(saved.join("plugins.txt"), "*On.esp\n").unwrap();
        std::fs::write(saved.join("loadorder.txt"), "On.esp\n").unwrap();
        std::fs::write(saved.join("notes.txt"), "keep").unwrap();
        let copy = profiles.join("Road copy");
        super::App::copy_profile_lists(&saved, &copy).unwrap();
        assert_eq!(std::fs::read_to_string(copy.join("modlist.txt")).unwrap(), "+A\n");
        assert!(!copy.join("notes.txt").exists());
        assert!(super::App::copy_profile_lists(&saved, &copy).is_err());
        assert!(super::App::profile_is_under(&saved, &profiles));
        assert!(!super::App::profile_is_under(&profiles, &profiles));
        assert!(super::App::one_name("a/b").is_err());
        let mods = root.join("mods");
        assert!(super::App::trash_mod(&mods, "a/b").is_err());
        assert!(super::App::trash_mod(&mods, "..").is_err());
        let recycle = root.join("recycle");
        std::fs::create_dir_all(mods.join("Bag")).unwrap();
        std::fs::write(mods.join("Bag").join("a.txt"), "x").unwrap();
        let dest = super::App::move_mod_aside(&mods, &recycle, "Bag").unwrap();
        assert!(dest.join("a.txt").is_file());
        assert!(!mods.join("Bag").exists());
        std::fs::create_dir_all(mods.join("Old")).unwrap();
        super::App::rename_mod_dir(&mods, "Old", "New").unwrap();
        assert!(mods.join("New").is_dir());
        #[cfg(unix)]
        {
            let outside = root.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, mods.join("Linked")).unwrap();
            assert!(super::App::move_mod_aside(&mods, &recycle, "Linked").is_err());
            assert!(mods.join("Linked").exists());
            // Refused before the bin is asked (the tests never write to the system's bin).
            assert!(super::App::trash_mod(&mods, "Linked").is_err());
            assert!(mods.join("Linked").exists());
            std::os::unix::fs::symlink(&saved, profiles.join("LinkedProfile")).unwrap();
            assert!(super::App::remove_profile_dir(&profiles.join("LinkedProfile")).is_err());
        }
        super::App::remove_profile_dir(&copy).unwrap();
        assert!(!copy.exists());
        assert!(saved.join("notes.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dragging_a_row() {
        let centers = [10.0, 30.0, 50.0, 70.0];
        assert_eq!(insertion_index(&centers, 0.0), 0);
        assert_eq!(insertion_index(&centers, 31.0), 2);
        assert_eq!(insertion_index(&centers, 99.0), 4);
        // Row 1 dropped below row 3 (gap 4) ends last; dropped at its own gaps it stays.
        assert_eq!(move_target(1, 4), 3);
        assert_eq!(move_target(1, 1), 1);
        assert_eq!(move_target(1, 2), 1);
        // Row 3 dropped into gap 1 ends second.
        assert_eq!(move_target(3, 1), 1);
        // The same move on a list.
        let mut v = vec!["a", "b", "c", "d"];
        let (from, to) = (0, move_target(0, insertion_index(&centers, 60.0)));
        let x = v.remove(from);
        v.insert(to, x);
        assert_eq!(v, ["b", "c", "a", "d"]);
    }

    #[test]
    fn a_locked_row_stays_put_and_a_separator_round_trips() {
        let rows = vec![
            super::ModRow { name: "A".into(), on: true, separator: false, locked: true, colour: None, collapsed: false },
            super::ModRow::module("B", true),
            super::ModRow { name: "Quests".into(), on: false, separator: true, locked: false, colour: None, collapsed: false },
            super::ModRow::module("C", false),
        ];
        let moved = super::reorder_mods(&rows, 3, 0);
        assert_eq!(moved[0].name, "A");
        assert!(moved[0].locked);
        assert!(moved.iter().any(|r| r.separator && r.name == "Quests"));
        let text = super::App::modlist_text(&rows);
        assert!(text.lines().all(|l| l.starts_with('+') || l.starts_with('-')), "only MO2's prefixes: {text:?}");
        assert!(text.contains("-Quests_separator"));
        let back = super::App::profile_page_rows(&text, &super::App::locks_text(&rows));
        assert!(back.iter().any(|r| r.separator && r.name == "Quests"));
        assert!(back.iter().any(|r| r.locked && r.name == "A"));
        assert_eq!(back.iter().filter(|r| !r.separator).map(|r| r.name.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
    }

    #[test]
    fn the_master_check_sees_the_files_the_game_opens() {
        let t = std::env::temp_dir().join(format!("nvf-master-sources-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (mods, data) = (t.join("mods"), t.join("Data"));
        for (dir, file) in [("Low", "Shared.esm"), ("High", "Shared.esm"), ("Off", "OnlyOff.esm"), ("Packed/Data", "Packed.esm")] {
            std::fs::create_dir_all(mods.join(dir)).unwrap();
            std::fs::write(mods.join(dir).join(file), dir).unwrap();
        }
        std::fs::write(mods.join("Loose.esp"), "top").unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("FalloutNV.esm"), "base").unwrap();
        let rows = vec![super::ModRow::module("Low", true), super::ModRow::module("High", true), super::ModRow::module("Off", false), super::ModRow::module("Packed", true)];
        let data_plugins: HashMap<String, PathBuf> = [("falloutnv.esm".to_string(), data.join("FalloutNV.esm"))].into_iter().collect();
        let files = super::master_sources(Some(&mods), &rows, &data_plugins);
        // The higher folder's copy, a mod's Data folder, the loose one, and Data.
        assert_eq!(files.get("shared.esm"), Some(&mods.join("High/Shared.esm")));
        assert_eq!(files.get("packed.esm"), Some(&mods.join("Packed/Data/Packed.esm")));
        assert_eq!(files.get("loose.esp"), Some(&mods.join("Loose.esp")));
        assert_eq!(files.get("falloutnv.esm"), Some(&data.join("FalloutNV.esm")));
        // A master only in a folder that is off is not a file the game opens: missing.
        assert!(!files.contains_key("onlyoff.esm"));
        // Turn that folder on: it is.
        let mut on = rows.clone();
        on[2].on = true;
        assert!(super::master_sources(Some(&mods), &on, &data_plugins).contains_key("onlyoff.esm"));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn previews_cut_at_a_paragraph() {
        assert_eq!(preview("short", false), ("short", false));
        let long = format!("{}\n\nrest", "a".repeat(PREVIEW_CHARS + 5));
        assert_eq!(preview(&long, false).0.len(), PREVIEW_CHARS + 5);
        // Byte PREVIEW_CHARS inside a two-byte `·`: no panic, cut at the paragraph after it.
        let wide = format!("{}·b\n\nrest", "a".repeat(PREVIEW_CHARS - 1));
        assert!(!wide.is_char_boundary(PREVIEW_CHARS));
        assert_eq!(preview(&wide, false), (&wide[..wide.len() - 6], true));
        let wide_end = format!("{}—", "a".repeat(PREVIEW_CHARS - 1));
        assert_eq!(preview(&wide_end, false), (wide_end.as_str(), false));
        assert_eq!(preview(&long, true), (long.as_str(), true));
    }

    #[test]
    fn the_origin_column_asks_the_games_own_lookup() {
        let root = std::env::temp_dir().join(format!("nvforever-origin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods");
        let put = |rel: &str| {
            let path = mods.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        };
        put("Low/Shared.esp");
        put("Low/LowOnly.esp");
        put("High/Shared.esp");
        put("WithData/Data/meshes/a.nif");
        put("WithData/Beside.esp");
        put("Nested/sub/Deep.esp");
        put("Off/Shared.esp");
        put("Off/OffOnly.esp");
        put("Off/InData.esp");
        put("OffLow/OffOnly.esp");
        put("Loose.esp");
        put("Low/Loose.esp");
        put("High/UPPER.ESM");
        put("Low/upper.esm");
        let row = |name: &str, on: bool| ModRow { name: name.into(), on, separator: false, locked: false, colour: None, collapsed: false };
        let sep = ModRow { name: "Quests".into(), on: false, separator: true, locked: false, colour: None, collapsed: false };
        // Lowest priority first, as the page keeps them: a lower row wins.
        let mut rows = vec![row("Low", true), sep, row("High", true), row("WithData", true), row("Nested", true), row("OffLow", false), row("Off", false)];
        // The page's folder scan (`refresh_plugin_notes`): each folder as plugins_in_tree lists
        // it, whether it is on or not, and the loose plugins.
        let listed: HashMap<String, Vec<String>> = rows
            .iter()
            .filter(|r| !r.separator)
            .map(|r| (r.name.clone(), plugins::plugins_in_tree(&mods.join(&r.name)).into_iter().map(|(n, _)| n.to_ascii_lowercase()).collect()))
            .collect();
        let loose = loose_plugins(&mods);
        assert_eq!(loose, HashSet::from(["loose.esp".to_string()]));
        // The game's own lookup opens every plugin from where the column says, and no other.
        let same_as_the_game = |rows: &[ModRow]| {
            let found = plugin_origins(rows, &listed, &loose);
            let layers: Vec<PathBuf> = rows.iter().filter(|r| r.on && !r.separator).map(|r| plugins::mod_content_root(&mods.join(&r.name))).collect();
            let game = plugins::layered_plugin_files(&layers, Some(&mods));
            for (key, path) in &game {
                let rel = path.strip_prefix(&mods).unwrap();
                let first = rel.components().next().unwrap().as_os_str().to_string_lossy().into_owned();
                let want = if rel.components().count() == 1 { Origin::ModsFolder } else { Origin::Mod(first) };
                assert_eq!(found.get(key), Some(&want), "{key}");
            }
            assert_eq!(found.values().filter(|o| o.read()).count(), game.len());
            found
        };
        let found = same_as_the_game(&rows);
        assert_eq!(found.get("shared.esp"), Some(&Origin::Mod("High".into())), "the highest folder that is on wins, not the off one above it");
        assert_eq!(found.get("upper.esm"), Some(&Origin::Mod("High".into())), "names match whatever their case");
        assert_eq!(found.get("lowonly.esp"), Some(&Origin::Mod("Low".into())));
        assert_eq!(found.get("beside.esp"), Some(&Origin::Mod("WithData".into())), "a plugin beside a mod's Data folder");
        assert_eq!(found.get("deep.esp"), Some(&Origin::Mod("Nested".into())), "a plugin in a subfolder of a mod");
        assert_eq!(found.get("loose.esp"), Some(&Origin::Mod("Low".into())), "a mod folder that is on beats the top of the mods folder");
        assert_eq!(found.get("offonly.esp"), Some(&Origin::Off("Off".into())), "a folder that is off is not a layer; the highest one off is named");

        assert_eq!(origin_of("offonly.esp", &found, false), Some(Origin::Off("Off".into())));
        assert_eq!(origin_of("indata.esp", &found, true), Some(Origin::Data), "Data comes before a folder that is off");
        assert_eq!(origin_of("shared.esp", &found, true), Some(Origin::Mod("High".into())), "a layer comes before Data");
        assert_eq!(origin_of("ghost.esp", &found, true), Some(Origin::Data));
        assert_eq!(origin_of("ghost.esp", &found, false), None);

        // Turning High off hands Shared.esp to Low; turning Low off too leaves Loose.esp to the top
        // of the mods folder, and Shared.esp only in folders that are off. Moving Low above High
        // hands it Shared.esp. The scan is not redone for any of these.
        rows[2].on = false;
        assert_eq!(same_as_the_game(&rows).get("shared.esp"), Some(&Origin::Mod("Low".into())));
        rows[0].on = false;
        let found = same_as_the_game(&rows);
        assert_eq!(found.get("loose.esp"), Some(&Origin::ModsFolder));
        assert_eq!(found.get("shared.esp"), Some(&Origin::Off("Off".into())));
        let moved = vec![row("High", true), row("Low", true)];
        assert_eq!(same_as_the_game(&moved).get("shared.esp"), Some(&Origin::Mod("Low".into())));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sorting_by_origin_changes_only_the_view() {
        let origins = vec![Some(Origin::Data), Some(Origin::Mod("b".into())), None, Some(Origin::Mod("A".into())), Some(Origin::Data), Some(Origin::Off("a".into()))];
        assert_eq!(plugin_view_order(&origins, PluginSort::Load), [0, 1, 2, 3, 4, 5]);
        // Case does not matter; the same origin keeps load order; no origin is last either way.
        assert_eq!(plugin_view_order(&origins, PluginSort::OriginUp), [3, 5, 1, 0, 4, 2]);
        assert_eq!(plugin_view_order(&origins, PluginSort::OriginDown), [0, 4, 1, 5, 3, 2]);
        assert_eq!(PluginSort::Load.next().next().next(), PluginSort::Load);
        assert_eq!(Origin::Off("Armor".into()).label(), "Armor (off)");
        assert!(!Origin::Off("Armor".into()).read() && Origin::ModsFolder.read() && Origin::Data.read());
    }

    #[test]
    fn a_plugin_the_game_still_reads_keeps_its_tick() {
        let owned = |pairs: &[(&str, &str)]| pairs.iter().map(|(p, f)| (p.to_string(), f.to_string())).collect::<HashMap<String, String>>();
        // The highest folder holding each plugin (`plugin_home`); "Old Weapons" is off.
        let home = owned(&[("shared.esp", "Old Weapons"), ("oldonly.esp", "Old Weapons"), ("loose.esp", "Old Weapons"), ("indata.esp", "Old Weapons"), ("weapons.esp", "Weapons")]);
        let off: HashSet<String> = HashSet::from(["Old Weapons".to_string()]);
        // Weapons is on and has Shared.esp too, lower than Old Weapons.
        let on: HashMap<String, Vec<String>> = [("shared.esp", "Weapons"), ("weapons.esp", "Weapons")].iter().map(|(p, f)| (p.to_string(), vec![f.to_string()])).collect();
        let elsewhere = |plugin: &str| plugin == "loose.esp" || plugin == "indata.esp";
        assert_eq!(only_in_off_folders(&home, &off, &on, elsewhere), HashSet::from(["oldonly.esp".to_string()]));
        // With nothing else serving them, every plugin of a folder that is off is unticked.
        assert_eq!(only_in_off_folders(&home, &off, &HashMap::new(), |_| false).len(), 4);
    }

    /// #5395: on start, the `.part` files of copies cut short go: a gone launcher's and old
    /// plain ones; a running launcher's, this one's, archives, folders and subfolders stay.
    #[test]
    fn sweep_parts_removes_only_cut_short_copies() {
        assert_eq!(part_owner("Mod.7z.nvf42.part"), Some(Some(42)));
        assert_eq!(part_owner("Mod.7z.part"), Some(None));
        assert_eq!(part_owner("Mod.nvf.part"), Some(None));
        assert_eq!(part_owner("Mod.nvfx1.part"), Some(None));
        assert_eq!(part_owner("Mod.7z"), None);
        assert_eq!(part_owner("Mod.part.7z"), None);
        let mine = part_path(Path::new("Mine.7z"));
        assert_eq!(part_owner(mine.to_str().unwrap()), Some(Some(std::process::id())));
        let dir = crate::fomod::make_temp().unwrap();
        let me = std::process::id();
        for name in ["Gone.7z.nvf7.part", "Old.7z.part", "Running.7z.nvf8.part", "Kept.7z", &format!("Mine.7z.nvf{me}.part")] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::create_dir_all(dir.join("Folder.part")).unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("Deep.7z.part"), b"x").unwrap();
        let mut removed: Vec<String> = sweep_parts(&dir, |pid| pid == 8).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        removed.sort();
        assert_eq!(removed, ["Gone.7z.nvf7.part", "Old.7z.part"]);
        for kept in ["Running.7z.nvf8.part", "Kept.7z", &format!("Mine.7z.nvf{me}.part"), "Folder.part", "sub/Deep.7z.part"] {
            assert!(dir.join(kept).exists(), "{kept}");
        }
        assert!(sweep_parts(&dir.join("missing"), |_| false).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #4589 (STRCMP-003): a profile folder not made yet is judged by its nearest existing
    /// folder, and one that climbs out with `..` counts as inside, so the write is refused.
    #[test]
    fn dir_is_under_judges_folders_not_made_yet() {
        let dir = crate::fomod::make_temp().unwrap();
        let game = dir.join("Game");
        let elsewhere = dir.join("Home");
        std::fs::create_dir_all(game.join("Data")).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert!(dir_is_under(&game, &game));
        assert!(dir_is_under(&game.join("Data"), &game));
        assert!(dir_is_under(&game.join("new").join("profile"), &game), "not made yet, still inside");
        assert!(!dir_is_under(&elsewhere.join("new").join("profile"), &game));
        assert!(dir_is_under(&elsewhere.join("new").join("..").join("..").join("Game"), &game), "climbs out: refused");
        assert!(!dir_is_under(&game, Path::new("")));
        assert!(dir_is_under(&dir.join("Gone").join("x"), &dir.join("Gone")), "root missing: judged as written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review of #5315: a Downloads copy goes through `.part`, skips a kept file of the same
    /// size, replaces one of another size, and leaves no `.part` when it fails.
    #[test]
    fn keep_copy_writes_through_part_and_cleans_up() {
        let dir = crate::fomod::make_temp().unwrap();
        let src = dir.join("Mod.7z");
        let dest = dir.join("downloads").join("Mod.7z");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&src, b"first").unwrap();
        let done = AtomicU64::new(0);
        assert_eq!(keep_copy(&src, &dest, &done), Ok(true), "a new archive is copied");
        assert_eq!(done.load(Ordering::Relaxed), 5, "every byte copied is counted");
        assert_eq!(std::fs::read(&dest).unwrap(), b"first");
        assert!(!part_path(&dest).exists());
        std::fs::write(&src, b"again").unwrap();
        assert_eq!(keep_copy(&src, &dest, &done), Ok(false), "same size: taken as the same archive");
        assert_eq!(std::fs::read(&dest).unwrap(), b"first");
        std::fs::write(&src, b"a newer one").unwrap();
        assert_eq!(keep_copy(&src, &dest, &done), Ok(true), "another size replaces it");
        assert_eq!(std::fs::read(&dest).unwrap(), b"a newer one");
        let missing = dir.join("gone.7z");
        let gone_dest = dir.join("downloads").join("gone.7z");
        assert!(keep_copy(&missing, &gone_dest, &done).is_err());
        assert!(!part_path(&gone_dest).exists(), "a failed copy leaves no .part");
        assert!(!gone_dest.exists());
        let big: Vec<u8> = (0..(3 << 20) + 17).map(|i| (i % 251) as u8).collect();
        let big_src = dir.join("Big.7z");
        let big_dest = dir.join("downloads").join("Big.7z");
        std::fs::write(&big_src, &big).unwrap();
        let counted = AtomicU64::new(0);
        assert_eq!(keep_copy(&big_src, &big_dest, &counted), Ok(true), "an archive of several pieces is copied");
        assert_eq!(std::fs::read(&big_dest).unwrap(), big, "piece by piece, byte for byte");
        assert_eq!(counted.load(Ordering::Relaxed), big.len() as u64);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// TOCTOU-001: dropped bytes go into a new private folder, not one whose name another user
    /// could guess and make first.
    #[test]
    fn dropped_bytes_go_into_a_new_private_folder() {
        let a = write_dropped_bytes("Mod.zip", b"PK").unwrap();
        let b = write_dropped_bytes("Mod.zip", b"PK").unwrap();
        let (da, db) = (a.parent().unwrap().to_path_buf(), b.parent().unwrap().to_path_buf());
        assert_ne!(da, db, "each drop gets its own folder");
        assert!(da.file_name().unwrap().to_string_lossy().starts_with("nvforever-import-"), "{}", da.display());
        assert_eq!(std::fs::read(&a).unwrap(), b"PK");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&da).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let _ = std::fs::remove_dir_all(&da);
        let _ = std::fs::remove_dir_all(&db);
    }

    #[test]
    fn the_split_leaves_each_side_its_floor() {
        // A wide page shows the share that was asked for.
        assert!((split_width(1000.0, 0.55) - 550.0).abs() < 0.01);
        // Each side keeps 240 points: a smaller share grows, a larger one shrinks.
        assert_eq!(split_width(1000.0, 0.1), 240.0);
        assert_eq!(split_width(1000.0, 0.95), 760.0);
        // A narrow page cannot fit 240 twice, so each side gets half of it.
        assert_eq!(split_width(400.0, 0.5), 200.0);
    }

    #[test]
    fn a_bad_split_key_is_the_default() {
        assert_eq!(split_from_ini(None), MODS_SPLIT_DEFAULT);
        assert!((split_from_ini(Some("55")) - 0.55).abs() < 0.001);
        assert_eq!(split_from_ini(Some("5")), MODS_SPLIT_MIN);
        assert_eq!(split_from_ini(Some("95")), MODS_SPLIT_MAX);
        // A value that is not a finite number is the default, never a NaN width.
        assert_eq!(split_from_ini(Some("NaN")), MODS_SPLIT_DEFAULT);
        assert_eq!(split_from_ini(Some("inf")), MODS_SPLIT_DEFAULT);
        assert_eq!(split_from_ini(Some("half")), MODS_SPLIT_DEFAULT);
    }

    #[test]
    fn a_rename_carries_the_mods_tags() {
        let mut tags = std::collections::HashMap::from([("weapons".to_string(), vec!["guns".to_string()])]);
        rekey_tags(&mut tags, "Weapons", "Firearms");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags.get("firearms"), Some(&vec!["guns".to_string()]));
        // Only the case changed: the entry stays as it is.
        rekey_tags(&mut tags, "FIREARMS", "Firearms");
        assert_eq!(tags.get("firearms"), Some(&vec!["guns".to_string()]));
        // A rename of a mod with no tags writes nothing.
        rekey_tags(&mut tags, "Plain", "Plain2");
        assert_eq!(tags.len(), 1);
    }

    #[test]
    fn a_mods_files_suggest_its_tags() {
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(suggested_tags("data", &names(&["meshes/a.nif"]), &names(&["meshes"])), Vec::<&str>::new());
        assert_eq!(suggested_tags("game-root", &[], &names(&["nvse_loader.exe"])), ["root", "engine"]);
        assert_eq!(suggested_tags("data+game-root", &names(&["config.ini"]), &names(&["d3d9.dll", "Data"])), ["root", "ini", "engine"]);
        assert!(suggested_tags("data", &names(&["meshes/a.nif"]), &names(&["meshes", "meta.ini"])).is_empty());
    }

    #[test]
    fn a_separator_takes_its_group_and_folds_it() {
        let sep = |name: &str, folded: bool| ModRow { name: name.into(), on: false, separator: true, locked: false, colour: None, collapsed: folded };
        let rows = vec![sep("Top", false), ModRow::module("A", true), ModRow::module("B", true), sep("Next", true), ModRow::module("C", true)];
        // Above C: the whole Top group lands between Next and C.
        let moved = move_group(&rows, 0, 4);
        assert_eq!(moved.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Next", "Top", "A", "B", "C"]);
        // Dropped inside its own group, or a mod rather than a separator: no move.
        assert_eq!(move_group(&rows, 0, 1), rows);
        assert_eq!(move_group(&rows, 1, 4), rows);
        // Next's group is folded: C is hidden, and only the rows above it are not.
        assert!(folded_below(&rows, 4));
        assert!(!folded_below(&rows, 3));
        assert!(!folded_below(&rows, 0));
        let shown = vec![sep("Top", false), ModRow::module("A", true), sep("Next", false), ModRow::module("C", true)];
        assert!(!folded_below(&shown, 3));
    }

    #[test]
    fn collapse_and_expand_all_touch_only_separators() {
        let sep = |name: &str, folded: bool| ModRow { name: name.into(), on: false, separator: true, locked: false, colour: None, collapsed: folded };
        // No separators: nothing to do either way.
        let mut mods = vec![ModRow::module("A", true), ModRow::module("B", false)];
        let before = mods.clone();
        assert!(!fold_all(&mut mods, true));
        assert!(!fold_all(&mut mods, false));
        assert_eq!(mods, before);
        // Mixed: collapse all changes only the open separator, mods and order stay.
        let mut rows = vec![sep("Top", false), ModRow::module("A", true), sep("Next", true), ModRow::module("C", false)];
        let before = rows.clone();
        assert!(fold_all(&mut rows, true));
        assert!(rows.iter().filter(|r| r.separator).all(|r| r.collapsed));
        assert_eq!(rows.iter().map(|r| (r.name.as_str(), r.on, r.locked)).collect::<Vec<_>>(), before.iter().map(|r| (r.name.as_str(), r.on, r.locked)).collect::<Vec<_>>());
        assert!(rows.iter().filter(|r| !r.separator).all(|r| !r.collapsed));
        // Already all collapsed: no change. Expand all then opens every one.
        assert!(!fold_all(&mut rows, true));
        assert!(fold_all(&mut rows, false));
        assert!(rows.iter().all(|r| !r.collapsed));
        assert!(!fold_all(&mut rows, false));
    }

    #[test]
    fn a_mods_conflicts_count_other_mods_and_files() {
        let notes = vec![
            Clash { other: "Low".into(), files: vec!["a.dds".into(), "b.dds".into()], wins: true },
            Clash { other: "High".into(), files: vec!["c.dds".into()], wins: false },
        ];
        assert_eq!(conflict_counts(&notes), (1, 1, 2, 1));
        assert_eq!(conflict_counts(&[]), (0, 0, 0, 0));
    }

    #[test]
    fn the_log_tail_keeps_the_newest_lines() {
        assert_eq!(log_tail("a\nb\nc", 2), "b\nc");
        assert_eq!(log_tail("a\nb\nc", 10), "a\nb\nc");
        assert_eq!(log_tail("", 3), "");
        assert_eq!(log_tail("a\nb", 0), "");
    }
}

#[allow(clippy::items_after_test_module)]
/// The mod list's share of the page from `[Launcher] ModsSplit` (a percent of the width): the
/// default when the key is missing, not a number, or not finite, and never past the limits.
fn split_from_ini(value: Option<&str>) -> f32 {
    value
        .and_then(|text| text.parse::<f32>().ok())
        .filter(|share| share.is_finite())
        .map(|share| share / 100.0)
        .unwrap_or(MODS_SPLIT_DEFAULT)
        .clamp(MODS_SPLIT_MIN, MODS_SPLIT_MAX)
}

/// The width of the mod list for a page `total` wide and a share `split`, leaving each side
/// at least 240 points when the page has room for both.
fn split_width(total: f32, split: f32) -> f32 {
    let floor = 240.0_f32.min(total * 0.5);
    (total * split).clamp(floor, (total - floor).max(floor))
}

/// The last `n` lines of `text`, in order.
fn log_tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// A tab whose feature has not landed yet: what it will hold, and that it is coming.
fn coming_tab(ui: &mut egui::Ui, what: &str) {
    ui.label(RichText::new(what).small().color(theme::p().weak));
    ui.label(RichText::new("Not built yet.").small().color(theme::p().weak));
}

const BACKUP_MAX: &[u32] = &[1, 3, 5, 10, 20];
const BACKUP_MAX_DEFAULT: u32 = 5;

fn backup_dir(home: &EngineHome) -> PathBuf {
    home.root.join("plugin-backups")
}

fn backup_label(path: &std::path::Path) -> String {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("backup").trim_start_matches("plugins-").trim_end_matches(".txt").to_string()
}

fn read_backup_max(home: Option<&EngineHome>) -> u32 {
    let Some(home) = home else { return BACKUP_MAX_DEFAULT };
    std::fs::read_to_string(backup_dir(home).join("max")).ok().and_then(|t| t.trim().parse().ok()).filter(|n| BACKUP_MAX.contains(n)).unwrap_or(BACKUP_MAX_DEFAULT)
}

fn write_backup_max(home: &EngineHome, max: u32) -> Result<(), String> {
    let dir = backup_dir(home);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("max");
    guard_write(&path, None).map_err(|e| e.to_string())?;
    write_whole(&path, max.to_string().as_bytes()).map_err(|e| e.to_string())
}

fn plugin_backups(home: &EngineHome) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(backup_dir(home)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("plugins-") && n.ends_with(".txt"))).collect();
    files.sort();
    files
}

fn prune_plugin_backups(home: &EngineHome, max: u32) {
    let files = plugin_backups(home);
    let keep = max as usize;
    if files.len() > keep {
        for path in &files[..files.len() - keep] {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn backup_stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400) as u32;
    let (h, min, sec) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 { y += 1; }
    format!("{y:04}-{m:02}-{d:02}-{h:02}{min:02}{sec:02}")
}

/// The left column's pages, in order. The CODE MODS page shows for everyone since #8194
/// (it was behind `NVF_LAUNCHER_CODEMODS_UI` until code mods ran in the game, #5957).
fn nav_pages() -> Vec<(Page, &'static str)> {
    vec![
        (Page::Home, "HOME"),
        (Page::Settings, "SETTINGS"),
        (Page::Mods, "MODS"),
        (Page::CodeMods, "CODE MODS"),
        (Page::Game, "GAME FOLDER"),
        (Page::Coop, "CO-OP"),
        (Page::Benchmark, "BENCHMARK"),
    ]
}

#[cfg(test)]
mod codemods_gate_tests {
    use super::*;

    #[test]
    fn code_mods_page_is_in_the_left_column_for_everyone() {
        let nav = nav_pages();
        assert!(nav.contains(&(Page::CodeMods, "CODE MODS")), "no environment switch hides it (#8194)");
        let at = |p: Page| nav.iter().position(|(page, _)| *page == p).unwrap();
        assert_eq!(at(Page::CodeMods), at(Page::Mods) + 1, "CODE MODS follows MODS");
    }
}
