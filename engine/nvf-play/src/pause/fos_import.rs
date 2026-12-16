//! On-demand, read-only discovery and conversion for the Load Game page.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::SystemTime;

use super::{
    at, boxed, color, fit_text, from_right, right_entry_look, sm_text, BoxLook, ChildSpawnerCommands, Face, LoadList,
    PauseButton, PauseView, Pressed, SaveMenu, Shade, COLUMN, ITEM, LOAD_WIDTH, RIGHT,
};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
#[cfg(any(windows, target_os = "macos"))]
use bevy::window::PrimaryWindow;
#[cfg(windows)]
use bevy::window::RawHandleWrapper;

use fnv_game::fos_convert::{convert_fos, ConvertOptions};
use fnv_save::fos::{self, Fos, FosHeader};
use fnv_util::words::{tr, trf};

const SAVE_PATH: &str = "My Games/FalloutNV/Saves";

fn standard_dirs() -> Vec<PathBuf> {
    let user = directories::UserDirs::new();
    let home = user.as_ref().map(|u| u.home_dir());
    let documents = user.as_ref().and_then(|u| u.document_dir());
    if cfg!(windows) {
        let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
        let mut documents: Vec<PathBuf> = documents.map(Path::to_path_buf).into_iter().collect();
        if let Some(profile) = profile {
            documents.extend([profile.join("Documents"), profile.join("OneDrive/Documents")]);
        }
        for key in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
            if let Some(root) = std::env::var_os(key) {
                documents.push(PathBuf::from(root).join("Documents"));
            }
        }
        return documents.into_iter().map(|path| path.join(SAVE_PATH)).collect();
    }
    home.map_or_else(Vec::new, |home| {
        let wine = std::env::var_os("WINEPREFIX").map(PathBuf::from);
        unix_dirs(home, documents, wine.as_deref())
    })
}

/// The smoke runner supplies an isolated directory, or "off" to scan no directories.
#[cfg(not(test))]
fn scan_dirs() -> Vec<PathBuf> {
    match std::env::var_os("NVF_PLAY_TEST_ORIGINAL_SAVE_DIR") {
        Some(dir) if dir == "off" || dir.is_empty() => {
            info!("save import: test aid disabled directory scanning");
            Vec::new()
        }
        Some(dir) => vec![PathBuf::from(dir)],
        None => standard_dirs(),
    }
}

fn unix_dirs(home: &Path, documents: Option<&Path>, wine: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![documents
        .map_or_else(|| home.join("Documents"), Path::to_path_buf)
        .join(SAVE_PATH)];
    for steam in [
        ".local/share/Steam",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "Library/Application Support/Steam",
    ] {
        dirs.push(
            home.join(steam)
                .join("steamapps/compatdata/22380/pfx/drive_c/users/steamuser/Documents")
                .join(SAVE_PATH),
        );
    }
    let mut prefixes = vec![home.join(".wine")];
    prefixes.extend(wine.map(Path::to_path_buf));
    // Lutris and Heroic place per-game prefixes under these roots by default.
    for root in [
        "Games",
        "Games/Heroic/Prefixes/default",
        "Games/Heroic/Prefixes",
        ".local/share/lutris/runners/wine/prefixes",
        // CrossOver's bottles on macOS, each a prefix of its own.
        "Library/Application Support/CrossOver/Bottles",
    ] {
        prefixes.extend(children(&home.join(root)));
    }
    for prefix in prefixes {
        for profile in children(&prefix.join("drive_c/users")) {
            for documents in ["Documents", "My Documents"] {
                dirs.push(profile.join(documents).join(SAVE_PATH));
            }
        }
    }
    dirs
}

/// Where the picker starts in smoke runs: the same isolated directory the scan uses.
#[cfg(any(windows, target_os = "macos"))]
fn test_picker_dir() -> Option<std::ffi::OsString> {
    std::env::var_os("NVF_PLAY_TEST_ORIGINAL_SAVE_DIR").filter(|dir| dir != "off" && !dir.is_empty())
}

fn children(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
}

fn is_fos(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("fos"))
}

#[derive(Debug)]
pub(super) struct Original {
    pub path: PathBuf,
    pub header: FosHeader,
    pub modified: Option<SystemTime>,
}

fn scan(dirs: &[PathBuf]) -> Vec<Original> {
    let mut seen = HashSet::new();
    let mut saves: Vec<_> = dirs
        .iter()
        .flat_map(|dir| children(dir))
        .filter_map(|path| {
            if !is_fos(&path) {
                return None;
            }
            let meta = fs::metadata(&path).ok()?;
            if !meta.is_file() || !seen.insert(path.canonicalize().ok()?) {
                return None;
            }
            let header = fos::read_header(&path).ok()?;
            Some(Original {
                path,
                header,
                modified: meta.modified().ok(),
            })
        })
        .collect();
    saves.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
    saves
}

struct Context {
    pub data: &'static fnv_game::GameData,
    pub forms: &'static fnv_sim::FormStore,
    pub refs: &'static fnv_sim::RefTable,
    pub plugins: Vec<fnv_save::PluginEntry>,
}

fn context(
    play: &crate::PlayWorld,
    sim: &crate::sim::SimState,
    scripts: &crate::script::ScriptState,
) -> Option<Context> {
    Some(Context {
        data: scripts.rt.as_ref()?.game.data,
        forms: sim.forms,
        refs: sim.refs,
        plugins: crate::save::plugin_list(&play.0),
    })
}

#[derive(Debug, PartialEq, Eq)]
struct Imported {
    pub path: PathBuf,
    pub limited: bool,
    /// The player's inventory (and the perks after it) could not be read (#6235).
    pub lost_inventory: bool,
    pub missing_plugins: usize,
    pub ignored_cosave: bool,
}

fn convert(source: &Path, dir: &Path, context: Context) -> Result<Imported, Box<dyn std::error::Error>> {
    if !is_fos(source) || !fs::metadata(source)?.is_file() {
        return Err(io::Error::other("source must be a .fos file").into());
    }
    let resolved = source.canonicalize()?;
    let original_dirs = standard_dirs();
    let protected = original_dirs
        .iter()
        .filter_map(|saves| saves.parent())
        .chain([source.parent(), resolved.parent()].into_iter().flatten());
    // Guard the directory before creating it or any temporary file. In particular,
    // a saves-folder junction must not send writes back to the original.
    fnv_install::guard_write(dir, None)?;
    if protected.into_iter().any(|root| fnv_install::is_within(dir, root)) {
        return Err(io::Error::other("destination is inside a source or original game directory").into());
    }

    let fos = Fos::parse(&fs::read(source)?)?;
    let options = ConvertOptions {
        plugins: context.plugins,
        cosave_present: source.with_extension("nvse").is_file(),
        ..Default::default()
    };
    let converted = convert_fos(&fos, context.data, context.forms, context.refs, &options)?;
    let body = serde_json::to_vec(&converted.body)?;
    let verified: fnv_save::SaveBody<fnv_game::game::GameSnapshot> = serde_json::from_slice(&body)?;
    verified.game.check()?;

    let report = converted.report;
    let path = publish(
        dir,
        source,
        &fnv_save::encode(&converted.header, &converted.shot, &body),
    )?;
    bevy::log::info!(
        "save import: copied {} to {}; warnings: {:?}; skipped: {:?}",
        source.display(),
        path.display(),
        report.warnings,
        report.skipped,
    );
    Ok(Imported {
        path,
        limited: !report.skipped.is_empty() || !report.warnings.is_empty(),
        lost_inventory: lost_inventory(&report.skipped),
        missing_plugins: report.missing_plugins.len(),
        ignored_cosave: report.cosave_ignored,
    })
}

/// Whether the conversion report skipped the player's whole inventory: the import screen
/// says so plainly, since the player would otherwise start with nothing (#6235).
fn lost_inventory<V>(skipped: &std::collections::BTreeMap<String, V>) -> bool {
    skipped.keys().any(|k| k.starts_with("player_inventory: not read"))
}

fn publish(dir: &Path, source: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let stem: String = source
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ' ') {
                ch
            } else {
                '_'
            }
        })
        .take(39)
        .collect();
    let name = format!("Imported {}", stem.trim()).trim_end().to_owned();
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    for slot in 1..=u32::MAX {
        let name = if slot == 1 {
            name.clone()
        } else {
            format!("{name} - {slot}")
        };
        let path = fnv_save::path_of(dir, &name).map_err(io::Error::other)?;
        match file.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => file = e.file,
            Err(e) => return Err(e.error),
        }
    }
    Err(io::Error::other("no free imported save slots"))
}

#[derive(Default)]
pub(super) struct Import {
    pub originals: Option<Vec<Original>>,
    pub selected: usize,
    pub first: usize,
    pub status: Option<Status>,
    job: Option<JoinHandle<Outcome>>,
    #[cfg(test)]
    pub test_scan_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Status {
    Scanning,
    #[cfg(any(windows, target_os = "macos"))]
    Picking,
    Converting,
    Unavailable,
    ContextUnavailable,
    Failed,
    Done {
        limited: bool,
        lost_inventory: bool,
        missing_plugins: usize,
        ignored_cosave: bool,
    },
}

impl Status {
    fn lines(&self) -> Vec<String> {
        let line = match self {
            Self::Scanning => tr("Looking for original saves…"),
            #[cfg(any(windows, target_os = "macos"))]
            Self::Picking => tr("Waiting for file selection…"),
            Self::Converting => tr("Importing save…"),
            Self::Unavailable => tr("The file picker is unavailable in this session."),
            Self::ContextUnavailable => tr("Save import requires loaded game data and a saves folder."),
            Self::Failed => tr("Could not import the save. See the log for details."),
            Self::Done { .. } => tr("Save imported. It is ready to load."),
        };
        let mut lines = vec![line.to_string()];
        if let Self::Done {
            limited,
            lost_inventory,
            missing_plugins,
            ignored_cosave,
        } = self
        {
            if *lost_inventory {
                lines.push(tr("Your items and perks could not be read and were not carried over.").to_string());
            }
            if *limited {
                lines.push(tr("Some original data may be missing. See the log for details.").to_string());
            }
            if *missing_plugins > 0 {
                lines.push(trf("Missing plugins: {count}", &[("count", missing_plugins)]));
            }
            if *ignored_cosave {
                lines.push(tr("The xNVSE co-save was skipped.").to_string());
            }
        }
        lines
    }

    pub(super) fn draw_in_thumbnail(&self, root: &mut ChildSpawnerCommands, face: &Face, frame: Node) {
        root.spawn(frame).with_children(|p| {
            let mut baseline = 25.0;
            for (i, text) in self.lines().iter().enumerate() {
                let shade = if i == 0 { Shade::Bright } else { Shade::Dim };
                for line in super::note_wrapped(&face.font, text, super::THUMB_DRAWN.x - 20.0) {
                    crate::interface::set_line(p, face, &line, 10.0, baseline, color(shade));
                    baseline += 27.0;
                }
            }
        });
    }
}

enum Outcome {
    Scanned(Vec<Original>),
    #[cfg(any(windows, target_os = "macos", test))]
    Picked(Option<PathBuf>),
    Converted(Imported),
    Failed,
}

impl Import {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn start(&mut self, status: Status, work: impl FnOnce() -> Outcome + Send + 'static) {
        match std::thread::Builder::new().name("nvf-save-import".into()).spawn(work) {
            Ok(job) => {
                self.job = Some(job);
                self.status = Some(status);
            }
            Err(e) => {
                bevy::log::warn!("save import: {e}");
                self.status = Some(Status::Failed);
            }
        }
    }

    fn open(&mut self) {
        self.originals = Some(Vec::new());
        self.selected = 0;
        self.first = 0;
        #[cfg(test)]
        let source_dirs = self.test_scan_dir.iter().cloned().collect::<Vec<_>>();
        self.start(Status::Scanning, move || {
            #[cfg(not(test))]
            let source_dirs = scan_dirs();
            Outcome::Scanned(scan(&source_dirs))
        });
    }

    fn close_panel(&mut self) {
        self.originals = None;
        self.status = None;
    }

    #[cfg(windows)]
    fn browse(&mut self, window: Option<&RawHandleWrapper>) {
        let Some(window) = window.cloned() else {
            self.status = Some(Status::Unavailable);
            return;
        };
        self.start(Status::Picking, move || {
            // Win32 accepts an owner HWND from another thread. Keep Bevy's window
            // reference alive until the modal dialog has closed.
            let owner = unsafe { window.get_handle() };
            let mut dialog = rfd::FileDialog::new()
                .set_parent(&owner)
                .set_title(tr("Browse for save file..."))
                .add_filter(tr("Fallout: New Vegas Save"), &["fos"]);
            if let Some(dir) = test_picker_dir() {
                dialog = dialog.set_directory(dir);
            }
            Outcome::Picked(dialog.pick_file())
        });
    }

    /// macOS: AppKit's open panel as a sheet on the game's window, so it opens in the game's
    /// full-screen Space and the game keeps drawing behind it. An application-modal panel
    /// (rfd's blocking `pick_file`) opened on the desktop's Space instead, outside the game's,
    /// and left the player there after Open [observed: macOS 27.2, borderless full screen].
    /// rfd begins the sheet on the main thread, which runs winit's event loop, from this
    /// worker, on the application's main window when no parent is given [documented: rfd
    /// 0.15 `backend/macos/modal_future.rs` `ModalFuture::new`]; the worker waits for it.
    #[cfg(target_os = "macos")]
    fn browse(&mut self, window: bool) {
        if !window {
            self.status = Some(Status::Unavailable);
            return;
        }
        self.start(Status::Picking, move || {
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title(tr("Browse for save file..."))
                .add_filter(tr("Fallout: New Vegas Save"), &["fos"]);
            if let Some(dir) = test_picker_dir() {
                dialog = dialog.set_directory(dir);
            }
            let picked = bevy::tasks::block_on(dialog.pick_file());
            Outcome::Picked(picked.map(|file| file.path().to_path_buf()))
        });
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn browse(&mut self) {
        self.status = Some(Status::Unavailable);
    }

    fn convert(&mut self, source: PathBuf, dir: Option<PathBuf>, context: Option<Context>) {
        let (Some(dir), Some(context)) = (dir, context) else {
            self.status = Some(Status::ContextUnavailable);
            return;
        };
        self.start(Status::Converting, move || match convert(&source, &dir, context) {
            Ok(imported) => Outcome::Converted(imported),
            Err(e) => {
                bevy::log::warn!("save import: could not import {}: {e}", source.display());
                Outcome::Failed
            }
        });
    }

    fn poll(&mut self) -> Option<Outcome> {
        if !self.job.as_ref().is_some_and(JoinHandle::is_finished) {
            return None;
        }
        self.job.take().map(|job| job.join().unwrap_or(Outcome::Failed))
    }
}

const ROWS: usize = 8;
const ROW_HEIGHT: f32 = 84.0;
const ACTION_TOP: f32 = 28.0;

#[derive(SystemParam)]
pub(super) struct Inputs<'w, 's> {
    #[cfg(windows)]
    windows: Query<'w, 's, &'static RawHandleWrapper, With<PrimaryWindow>>,
    #[cfg(target_os = "macos")]
    windows: Query<'w, 's, (), With<PrimaryWindow>>,
    #[cfg(not(any(windows, target_os = "macos")))]
    _state: std::marker::PhantomData<&'s ()>,
    play: Option<Res<'w, crate::PlayWorld>>,
    sim: Option<Res<'w, crate::sim::SimState>>,
    scripts: Option<Res<'w, crate::script::ScriptState>>,
}

impl Inputs<'_, '_> {
    fn context(&self) -> Option<Context> {
        context(self.play.as_deref()?, self.sim.as_deref()?, self.scripts.as_deref()?)
    }
}

impl Import {
    pub fn contains_row(&self, row: usize) -> bool {
        self.originals
            .as_ref()
            .is_some_and(|saves| row < saves.len() && (self.first..self.first + ROWS).contains(&row))
    }
}

/// The picker callback and the converter share this path with clicks in the import list.
fn finish(
    list: &mut LoadList,
    selected: &mut usize,
    outcome: Outcome,
    dir: Option<&Path>,
    _context: impl FnOnce() -> Option<Context>,
) -> bool {
    match outcome {
        Outcome::Scanned(saves) => {
            if saves.is_empty() {
                info!("save import: no original saves found");
            } else {
                info!("save import: {} original save(s) found", saves.len());
            }
            list.import.originals = Some(saves);
            list.import.status = None;
        }
        #[cfg(any(windows, target_os = "macos", test))]
        Outcome::Picked(Some(source)) => list.import.convert(source, dir.map(Path::to_owned), _context()),
        #[cfg(any(windows, target_os = "macos", test))]
        Outcome::Picked(None) => list.import.status = None,
        Outcome::Failed => list.import.status = Some(Status::Failed),
        Outcome::Converted(result) => {
            list.import.close_panel();
            list.refresh(dir);
            *selected = list
                .saves
                .iter()
                .position(|(path, _)| path == &result.path)
                .unwrap_or(0);
            list.import.status = Some(Status::Done {
                limited: result.limited,
                lost_inventory: result.lost_inventory,
                missing_plugins: result.missing_plugins,
                ignored_cosave: result.ignored_cosave,
            });
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(super) fn choose(
    menu: &mut SaveMenu,
    view: &mut PauseView,
    selected: &mut usize,
    clicked: Option<PauseButton>,
    pressed: &Pressed,
    act: &impl Fn(&str) -> bool,
    inputs: &Inputs,
    commands: &mut Commands,
    tab_back: bool,
) -> bool {
    if let Some(outcome) = menu.list.import.poll() {
        if finish(&mut menu.list, selected, outcome, menu.cfg.dir.as_deref(), || {
            inputs.context()
        }) {
            view.scroll = crate::menu::model::keep_in_view(0, *selected, menu.list.saves.len(), super::LOAD_ROWS);
            commands.queue(|world: &mut World| {
                world.resource_scope(|world, list: Mut<LoadList>| {
                    if let Some(mut main) = world.get_resource_mut::<crate::main_menu::MainMenu>() {
                        main.update_saves(&list.saves);
                    }
                });
            });
        }
        view.drawn = None;
        return true;
    }
    let import = &mut menu.list.import;
    if import.busy() {
        return true;
    }
    if clicked == Some(PauseButton::BrowseImport) {
        #[cfg(windows)]
        import.browse(inputs.windows.single().ok());
        #[cfg(target_os = "macos")]
        import.browse(inputs.windows.single().is_ok());
        #[cfg(not(any(windows, target_os = "macos")))]
        import.browse();
    } else if clicked == Some(PauseButton::OpenImport) || (import.originals.is_none() && act("import")) {
        import.open();
        info!("save import: opened");
    } else if let Some(saves) = &import.originals {
        if pressed.any([KeyCode::Escape, KeyCode::Backspace])
            || tab_back
            || clicked == Some(PauseButton::Back)
            || act("back")
        {
            import.close_panel();
            info!("save import: back to Load Game");
        } else {
            let row = match clicked {
                Some(PauseButton::ImportRow(row)) => Some(row),
                _ if pressed.any([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) => Some(import.selected),
                _ => None,
            };
            if let Some(source) = row.and_then(|row| saves.get(row)) {
                import.convert(source.path.clone(), menu.cfg.dir.clone(), inputs.context());
            } else {
                let wheel = menu.scroll.as_ref().map_or(0.0, |scroll| scroll.delta.y);
                let step = if wheel > 0.0 || pressed.any([KeyCode::ArrowUp, KeyCode::KeyW]) {
                    -1
                } else if wheel < 0.0 || pressed.any([KeyCode::ArrowDown, KeyCode::KeyS]) {
                    1
                } else {
                    return true;
                };
                import.selected = import
                    .selected
                    .saturating_add_signed(step)
                    .min(saves.len().saturating_sub(1));
                import.first = crate::menu::model::keep_in_view(import.first, import.selected, saves.len(), ROWS);
            }
        }
    } else {
        return false;
    }
    view.drawn = None;
    true
}

pub(super) fn draw(
    root: &mut ChildSpawnerCommands,
    faces: &super::Faces,
    import: &Import,
    confirming_delete: bool,
    glyphs: &crate::pad::PadGlyphs,
) -> bool {
    let panel = |top, height| from_right(RIGHT + COLUMN, top, LOAD_WIDTH, height);
    let active = import.originals.is_some();
    let busy = import.busy();
    let face = &faces.small;
    if !confirming_delete {
        let title = tr("Import original game save");
        let browse = tr("Browse for save file...");
        let pad = 2.0 * super::ENTRY_BOX_PAD;
        let gap = 12.0;
        let required = |label| crate::pad::hint_width(face, label, glyphs) + pad;
        let browse_width = required(browse);
        let title_width = required(title).max(LOAD_WIDTH - gap - browse_width);
        let shade = if busy { Shade::Dim } else { Shade::Bright };
        if active {
            let node = from_right(RIGHT + COLUMN + browse_width + gap, ACTION_TOP, title_width, ITEM);
            root.spawn(node).with_children(|p| {
                line(
                    p,
                    face,
                    title,
                    title_width,
                    crate::start_menu::entry_base(face),
                    Shade::Bright,
                );
            });
        }
        let mut action = |offset, width, label: &str, button| {
            let node = from_right(RIGHT + COLUMN + offset, ACTION_TOP, width, ITEM);
            right_entry_look(root, face, label, node, width, shade, BoxLook::Outline, button, glyphs);
        };
        if !active {
            action(browse_width + gap, title_width, title, PauseButton::OpenImport);
        }
        action(0.0, browse_width, browse, PauseButton::BrowseImport);
    }

    if let Some(status) = import.status.as_ref().filter(|_| active && !confirming_delete) {
        root.spawn(panel(104.0, 112.0)).with_children(|p| {
            for (i, text) in status.lines().iter().enumerate() {
                line(
                    p,
                    face,
                    text,
                    LOAD_WIDTH,
                    25.0 + i as f32 * 27.0,
                    if i == 0 { Shade::Bright } else { Shade::Dim },
                );
            }
        });
    }

    let Some(saves) = &import.originals else {
        return false;
    };
    if saves.is_empty() && !busy {
        root.spawn(panel(220.0, ITEM)).with_children(|p| {
            line(
                p,
                face,
                tr("No original saves found. You can browse for a save file."),
                LOAD_WIDTH,
                30.0,
                Shade::Dim,
            );
        });
    }
    for (i, save) in saves.iter().enumerate().skip(import.first).take(ROWS) {
        let top = 230.0 + (i - import.first) as f32 * ROW_HEIGHT;
        root.spawn((
            super::Button,
            BackgroundColor(Color::BLACK.with_alpha(0.45)),
            PauseButton::ImportRow(i),
            boxed(panel(top, ROW_HEIGHT), i == import.selected),
        ))
        .with_children(|p| {
            let header = &save.header;
            let name = trf(
                "{name}, level {level}",
                &[("name", &header.player_name), ("level", &header.level)],
            );
            let timestamp = save
                .modified
                .and_then(|time| jiff::Timestamp::try_from(time).ok())
                .map(|time| {
                    time.to_zoned_datetime(jiff::tz::TimeZone::system())
                        .strftime("%Y-%m-%d %H:%M %Z")
                        .to_string()
                })
                .unwrap_or_else(|| tr("Unknown date").to_string());
            let date_width = face.font.width(&timestamp) + 22.0;
            line(p, &faces.entry, &name, LOAD_WIDTH - date_width, 29.0, Shade::Bright);
            p.spawn(at(LOAD_WIDTH - date_width, 0.0, date_width, 32.0))
                .with_children(|p| {
                    line(p, face, &timestamp, date_width, 29.0, Shade::Bright);
                });
            line(p, face, &header.location, LOAD_WIDTH, 52.0, Shade::Bright);
            let file = save.path.file_name().unwrap_or_default().to_string_lossy();
            let slot = trf(
                "Save {number} · {file}",
                &[("number", &header.save_number), ("file", &file)],
            );
            line(p, face, &slot, LOAD_WIDTH, 75.0, Shade::Bright);
        });
    }
    true
}

fn line(p: &mut ChildSpawnerCommands, face: &Face, text: &str, width: f32, baseline: f32, shade: Shade) {
    let words = fit_text(|s| face.font.width(s), text, width - 20.0);
    sm_text(p, face, &words, 10.0, baseline, color(shade));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// An authored header and empty form tables, following save-files.md §§3–5.
    fn minimal_fos() -> Vec<u8> {
        fn number(b: &mut Vec<u8>, n: u32) {
            b.extend(n.to_le_bytes());
            b.push(b'|');
        }
        fn string(b: &mut Vec<u8>, s: &str, end_bar: bool) {
            b.extend((s.len() as u16).to_le_bytes());
            b.push(b'|');
            b.extend(s.bytes());
            if end_bar {
                b.push(b'|');
            }
        }
        let mut header = Vec::new();
        number(&mut header, 0x30);
        header.extend([0; 64]);
        header.push(b'|');
        for n in [0, 0, 12] {
            number(&mut header, n);
        }
        string(&mut header, "Test Courier", true);
        string(&mut header, "Drifter", true);
        number(&mut header, 5);
        string(&mut header, "Test Room", true);
        string(&mut header, "001.02.03", false);

        let mut file = b"FO3SAVEGAME".to_vec();
        file.extend((header.len() as u32).to_le_bytes());
        file.extend(header);
        file.extend([27, 2, 0, 0, 0, 0, b'|']); // Form version and empty plugin list.
        let empty_tables = (file.len() + 110) as u32;
        for n in [
            empty_tables,
            empty_tables,
            empty_tables,
            empty_tables,
            empty_tables,
            0,
            0,
            0,
        ] {
            file.extend(n.to_le_bytes());
        }
        file.extend([0; 78]);
        file.extend([0; 8]); // Empty form ID and visited worldspace arrays.
        file
    }

    fn test_context() -> Context {
        let game = crate::script::ScriptState::over_no_plugins().rt.unwrap().game;
        Context {
            data: game.data,
            forms: game.world.forms,
            refs: game.world.placed,
            plugins: Vec::new(),
        }
    }

    #[test]
    fn discovers_standard_prefixes_and_sorts_readable_headers_newest_first() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let steam = h
            .join(".local/share/Steam/steamapps/compatdata/22380/pfx/drive_c/users/steamuser/Documents")
            .join(SAVE_PATH);
        let wine = h.join(".wine/drive_c/users/courier/My Documents").join(SAVE_PATH);
        let custom = h
            .join("Games/Heroic/Prefixes/default/FNV/drive_c/users/courier/Documents")
            .join(SAVE_PATH);
        let bottle = h
            .join("Library/Application Support/CrossOver/Bottles/Fallout NV/drive_c/users/crossover/Documents")
            .join(SAVE_PATH);
        for dir in [&steam, &wine, &custom, &bottle] {
            fs::create_dir_all(dir).unwrap();
        }
        let older = steam.join("old.fos");
        let newer = wine.join("new.FOS");
        let bytes = minimal_fos();
        fs::write(&older, &bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&older)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
            .unwrap();
        // The header reader needs no valid body, unlike the converter.
        fs::write(&newer, &bytes[..bytes.len() - 8]).unwrap();
        fs::write(custom.join("broken.fos"), b"broken").unwrap();
        fs::write(custom.join("ignore.nvse"), bytes).unwrap();
        fs::create_dir(custom.join("directory.fos")).unwrap();
        let mut dirs = unix_dirs(h, None, None);
        assert!(dirs.contains(&steam) && dirs.contains(&wine) && dirs.contains(&custom) && dirs.contains(&bottle));
        dirs.push(steam);
        let saves = scan(&dirs);
        assert_eq!(saves.iter().map(|s| &s.path).collect::<Vec<_>>(), [&newer, &older]);
        assert_eq!(saves[0].header.player_name, "Test Courier");
        assert_eq!(saves[0].header.level, 5);
        assert_eq!(saves[0].header.location, "Test Room");
        assert_eq!(saves[0].header.save_number, 12);
    }

    #[test]
    fn picker_callback_copies_original_and_refreshes_load_list_without_replacing() {
        let temp = tempfile::tempdir().unwrap();
        let source_dir = temp.path().join("original");
        let dest = temp.path().join("saves");
        fs::create_dir(&source_dir).unwrap();
        fs::create_dir(&dest).unwrap();
        let source = source_dir.join("Test.fos");
        let bytes = minimal_fos();
        fs::write(&source, &bytes).unwrap();
        let changed = fs::metadata(&source).unwrap().modified().unwrap();
        fs::write(source.with_extension("nvse"), b"authored cosave").unwrap();
        let occupied = dest.join("Imported Test.nvfsave");
        fs::write(&occupied, b"occupied").unwrap();

        let mut list = LoadList::default();
        let mut selected = 3;
        assert!(!finish(
            &mut list,
            &mut selected,
            Outcome::Picked(Some(source.clone())),
            Some(&dest),
            || Some(test_context())
        ));
        assert_eq!(list.import.status, Some(Status::Converting));
        let result = list.import.job.take().unwrap().join().unwrap();
        assert!(finish(&mut list, &mut selected, result, Some(&dest), || None));
        assert_eq!(selected, 0);
        let path = &list.saves[0].0;
        assert_eq!(path, &dest.join("Imported Test - 2.nvfsave"));
        assert_eq!(fs::read(&occupied).unwrap(), b"occupied");
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert_eq!(fs::metadata(&source).unwrap().modified().unwrap(), changed);
        assert_eq!(fs::read(source.with_extension("nvse")).unwrap(), b"authored cosave");
        let (_, _, body) = fnv_save::read_body::<fnv_save::SaveBody<fnv_game::game::GameSnapshot>>(path).unwrap();
        body.game.check().unwrap();
        assert!(matches!(
            list.import.status,
            Some(Status::Done {
                ignored_cosave: true,
                ..
            })
        ));
        assert!(list.import.originals.is_none());
        let err = convert(&source, &source_dir.join("uncreated"), test_context()).unwrap_err();
        assert!(err.to_string().contains("inside a source"));
        assert!(!source_dir.join("uncreated").exists());
    }

    #[test]
    fn an_unread_inventory_is_named_on_the_import_screen() {
        let mut skipped = std::collections::BTreeMap::new();
        skipped.insert("player_perk: form of a plugin not loaded".to_string(), 3usize);
        assert!(!lost_inventory(&skipped));
        skipped.insert(
            "player_inventory: not read, inventory and perks not carried over: unknown item extra type 0x99".to_string(),
            1,
        );
        assert!(lost_inventory(&skipped));
        let done = |lost_inventory| Status::Done { limited: true, lost_inventory, missing_plugins: 0, ignored_cosave: false };
        let said = "Your items and perks could not be read and were not carried over.";
        assert!(done(true).lines().iter().any(|l| l == said));
        assert!(!done(false).lines().iter().any(|l| l == said));
    }

    #[test]
    fn picker_cancellation_and_conversion_failure_leave_the_import_panel_open() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("bad.fos");
        fs::write(&source, b"bad").unwrap();
        let output = tempfile::tempdir().unwrap();
        let dest = output.path().join("saves");
        let mut list = LoadList::default();
        list.import.originals = Some(Vec::new());
        let mut selected = 0;
        assert!(!finish(
            &mut list,
            &mut selected,
            Outcome::Picked(None),
            Some(&dest),
            || panic!("cancel has no work")
        ));
        assert!(list.import.originals.is_some());
        assert_eq!(list.import.status, None);
        assert!(!finish(
            &mut list,
            &mut selected,
            Outcome::Picked(Some(source)),
            Some(&dest),
            || Some(test_context())
        ));
        let result = list.import.job.take().unwrap().join().unwrap();
        assert!(!finish(&mut list, &mut selected, result, Some(&dest), || None));
        assert_eq!(list.import.status, Some(Status::Failed));
        assert!(list.import.originals.is_some());
        assert!(!dest.exists());
    }
}
