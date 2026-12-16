//! A player-made theme's background picture in the window (phase 2 of #6949;
//! docs/design/launcher-custom-themes.md, "Background") [design]: which picture each slot wants,
//! loading it through [`crate::picture_loader`], and drawing it behind the see-through panels.

use super::*;
use crate::custom_theme::Custom;
use crate::picture_loader::{self as loader, Event, Loader, Request, Slot, Source};
use crate::readable::{self, Floor};
use crate::theme::Palette;
use crate::custom_theme::Fit;
use crate::theme_picture::{self as pic, Range, Reason, Stamp};

/// Where a slot's picture comes from.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Want {
    /// A file in a saved theme's folder, read in place.
    InFolder(PathBuf),
    /// A file the player picked, read from where it is and copied into the theme on Save.
    Picked(PathBuf),
}

impl Want {
    fn path(&self) -> &Path {
        match self {
            Want::InFolder(p) | Want::Picked(p) => p,
        }
    }

    /// The folder holding the picture: a switch to another theme drops the old picture at once,
    /// a new picture in the same theme keeps the old one drawn until the new one is ready.
    fn folder(&self) -> Option<&Path> {
        self.path().parent()
    }
}

/// How far a slot's picture has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Load {
    #[default]
    None,
    Loading,
    Ready,
    Failed(Reason),
}

/// One slot: the theme in use, or the editor's draft.
#[derive(Default)]
pub(super) struct SlotPic {
    /// What the slot shows: `Err` when theme.json names a file the rules refuse.
    want: Option<Result<Want, Reason>>,
    max_side: u32,
    generation: u64,
    pub(super) load: Load,
    /// The picture drawn (kept while a new picture of the same theme loads), and the colours it
    /// holds.
    texture: Option<egui::TextureHandle>,
    range: Range,
    /// A picked file's bytes, as read (Save writes them into the theme).
    pub(super) bytes: Option<Arc<Vec<u8>>>,
    /// The file's stamp when it was read.
    stamp: Option<Stamp>,
    /// The next load is the player's (Use, Refresh): a file a crash marker names is tried.
    pub(super) retry: bool,
}

impl SlotPic {
    /// Why the slot shows no picture, if it wants one.
    pub(super) fn reason(&self) -> Option<Reason> {
        match (&self.want, self.load) {
            (Some(Err(r)), _) => Some(*r),
            (_, Load::Failed(r)) => Some(r),
            _ => None,
        }
    }

    /// Ready to draw: the texture, its size in pixels and its colours.
    fn drawn(&self) -> Option<(&egui::TextureHandle, Vec2, Range)> {
        self.texture.as_ref().map(|t| {
            let [w, h] = t.size();
            (t, Vec2::new(w as f32, h as f32), self.range)
        })
    }
}

/// The background pictures.
#[derive(Default)]
pub(super) struct Pictures {
    loader: Option<Loader>,
    generation: u64,
    pub(super) in_use: SlotPic,
    pub(super) draft: SlotPic,
    /// The longest side a picture is drawn from (the card's largest texture, at most
    /// [`pic::TARGET`]); 0 until the first frame reads it (egui says 2048 before then).
    max_side: u32,
    /// The picture a crashed launcher's marker named, read once at start.
    skip: Option<Option<(PathBuf, Stamp)>>,
    /// The floor, worked out once per palette and picture colours.
    floor: Option<(Palette, Color32, Color32, Floor)>,
    /// The texture of the frame drawn, and why the picture of the theme on screen is hidden.
    pub(super) hidden: Option<Reason>,
}

impl Pictures {
    /// The readability floor of `palette` over a picture holding `range`, drawn with `fit`
    /// (Contain's bars are the background colour) over the opaque `bg` (cached).
    pub(super) fn floor(&mut self, palette: &Palette, range: Range, fit: Fit) -> Floor {
        let (mut dark, mut light) = range.over(palette.bg);
        if fit == Fit::Contain {
            let bg = palette.bg;
            dark = Color32::from_rgb(dark.r().min(bg.r()), dark.g().min(bg.g()), dark.b().min(bg.b()));
            light = Color32::from_rgb(light.r().max(bg.r()), light.g().max(bg.g()), light.b().max(bg.b()));
        }
        match self.floor {
            Some((p, d, l, f)) if p == *palette && d == dark && l == light => f,
            _ => {
                let f = readable::min_panel_alpha_over(palette, dark, light);
                self.floor = Some((*palette, dark, light, f));
                f
            }
        }
    }

    fn slot(&mut self, slot: Slot) -> &mut SlotPic {
        match slot {
            Slot::InUse => &mut self.in_use,
            Slot::Draft => &mut self.draft,
        }
    }

    /// Takes the loader's news.
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(l) = &self.loader else { return };
        let mut stale = Vec::new();
        for e in l.poll() {
            match e {
                Event::Read { slot, generation, bytes, stamp } => {
                    let s = self.slot(slot);
                    if s.generation == generation {
                        s.stamp = Some(stamp);
                        if matches!(s.want, Some(Ok(Want::Picked(_)))) {
                            s.bytes = Some(bytes);
                        }
                    }
                }
                Event::Done { slot, generation, result } => {
                    let s = self.slot(slot);
                    if s.generation != generation {
                        continue;
                    }
                    match result {
                        Ok(d) => {
                            let image = egui::ColorImage::from_rgba_premultiplied([d.width as usize, d.height as usize], &d.rgba);
                            let name = match slot {
                                Slot::InUse => "theme-picture-in-use",
                                Slot::Draft => "theme-picture-draft",
                            };
                            s.texture = Some(ctx.load_texture(name, image, texture_options()));
                            s.range = d.range;
                            s.load = Load::Ready;
                        }
                        Err(r) => {
                            s.texture = None;
                            s.load = Load::Failed(r);
                        }
                    }
                }
                Event::Stat { path, stamp } => {
                    for slot in [Slot::InUse, Slot::Draft] {
                        let s = self.slot(slot);
                        let same = matches!(&s.want, Some(Ok(w)) if w.path() == path);
                        if same && s.load != Load::Loading && stamp != s.stamp {
                            stale.push(slot);
                        }
                    }
                }
            }
        }
        for slot in stale {
            self.reload(slot, false);
        }
    }

    /// Sets what a slot wants; a change starts a load.
    fn want(&mut self, slot: Slot, want: Option<Result<Want, Reason>>, home: Option<&Path>, ctx: &egui::Context) {
        let max_side = self.max_side;
        let s = self.slot(slot);
        if s.want == want && (s.max_side == max_side || s.load != Load::Ready) {
            return;
        }
        // The old picture stays drawn until the new one is ready: for the draft whenever it
        // had one (a picture replaced while Show is on), for the theme in use within the same
        // theme (a switch to another theme drops it at once).
        let same_theme = match (&s.want, &want) {
            (Some(Ok(a)), Some(Ok(b))) => slot == Slot::Draft || a.folder() == b.folder(),
            _ => false,
        };
        let new_file = s.want != want;
        s.want = want;
        if new_file {
            s.bytes = None;
            s.stamp = None;
        }
        if !same_theme {
            s.texture = None;
        }
        match &s.want {
            None | Some(Err(_)) => {
                s.texture = None;
                s.load = Load::None;
                self.generation += 1;
                let g = self.generation;
                self.slot(slot).generation = g;
                if let Some(l) = &self.loader {
                    l.cancel(slot, g);
                }
            }
            Some(Ok(_)) => {
                self.start(home, ctx);
                let retry = std::mem::take(&mut self.slot(slot).retry);
                self.reload(slot, retry);
            }
        }
    }

    /// Gives the draft the in-use slot's picture when both want the same file and it is
    /// ready (no second decode); false when they differ.
    fn share(&mut self, draft: &Option<Result<Want, Reason>>) -> bool {
        let same = draft.is_some() && *draft == self.in_use.want && self.in_use.load == Load::Ready && self.in_use.max_side == self.max_side;
        if !same {
            return false;
        }
        if self.draft.want != *draft || self.draft.load != Load::Ready {
            self.generation += 1;
            let g = self.generation;
            if let Some(l) = &self.loader {
                l.cancel(Slot::Draft, g);
            }
            let s = &self.in_use;
            self.draft = SlotPic { want: s.want.clone(), max_side: s.max_side, generation: g, load: Load::Ready, texture: s.texture.clone(), range: s.range, bytes: None, stamp: s.stamp, retry: false };
        }
        true
    }

    fn start(&mut self, home: Option<&Path>, ctx: &egui::Context) {
        if self.loader.is_some() {
            return;
        }
        let skip = self.skip.get_or_insert_with(|| home.and_then(loader::left_marker)).clone();
        let ctx = ctx.clone();
        self.loader = Some(Loader::start(loader::Config::new(home.map(Path::to_path_buf)), skip, move || ctx.request_repaint()));
    }

    /// Loads the slot's picture again (`retry`: the player asked, a skipped file is tried).
    pub(super) fn reload(&mut self, slot: Slot, retry: bool) {
        self.generation += 1;
        let (g, max_side) = (self.generation, self.max_side);
        let s = self.slot(slot);
        let Some(Ok(want)) = s.want.clone() else { return };
        s.generation = g;
        s.max_side = max_side;
        s.load = Load::Loading;
        let source = match (&want, &s.bytes) {
            (Want::Picked(_), Some(b)) if !retry => Source::Bytes(b.clone()),
            (Want::Picked(p), _) => Source::File { path: p.clone(), in_place: false },
            (Want::InFolder(p), _) => Source::File { path: p.clone(), in_place: true },
        };
        if let Some(l) = &self.loader {
            l.load(Request { slot, generation: g, source, max_side, retry });
        }
    }

    /// Looks at the in-use picture's file again (the window regained focus, the dropdown
    /// opened): a changed file loads again, a file that did not answer is tried again.
    pub(super) fn recheck(&mut self) {
        if self.loader.is_none() {
            return;
        }
        for slot in [Slot::InUse, Slot::Draft] {
            let s = self.slot(slot);
            match (s.want.clone(), s.load) {
                (Some(Ok(_)), Load::Failed(Reason::NoAnswer)) => self.reload(slot, false),
                (Some(Ok(w)), Load::Ready) => {
                    if let Some(l) = &self.loader {
                        l.stat(w.path().to_path_buf(), matches!(w, Want::InFolder(_)));
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether a picture is still loading (the screenshot aid waits for it).
    pub(super) fn loading(&self) -> bool {
        self.in_use.load == Load::Loading || self.draft.load == Load::Loading
    }

    /// Whether a loader thread has a file under `folder` open (Windows cannot rename or bin it).
    #[cfg(windows)]
    pub(super) fn reading_under(&self, folder: &Path) -> bool {
        self.loader.as_ref().is_some_and(|l| l.reading_under(folder))
    }
}

fn texture_options() -> egui::TextureOptions {
    // Linear with mipmaps: a 3840 px picture drawn at 1080 px would shimmer without them.
    egui::TextureOptions {
        magnification: egui::TextureFilter::Linear,
        minification: egui::TextureFilter::Linear,
        wrap_mode: egui::TextureWrapMode::ClampToEdge,
        mipmap_mode: Some(egui::TextureFilter::Linear),
    }
}

/// The file theme.json's `picture` names in a saved theme's folder, or why it is refused.
pub(super) fn in_folder(themes: &Path, theme: &Custom) -> Option<Result<Want, Reason>> {
    let file = match &theme.picture {
        Some(p) => p.file(),
        // A `picture` this launcher could not read is kept, but shows nothing.
        None => return theme.extra.contains_key("picture").then_some(Err(Reason::Name)),
    };
    let Some(file) = file else { return Some(Err(Reason::Name)) };
    Some(pic::check_file(file).map(|()| Want::InFolder(themes.join(&theme.folder).join(file))))
}

/// The opacity the panels are drawn at over a picture: the player's request raised to the
/// floor, as a whole percent and as the alpha drawn.
pub(super) fn opacity(request: i64, floor: &Floor) -> (u8, u8) {
    let percent = readable::effective_percent(request, floor.alpha);
    (percent, readable::alpha_of(percent))
}

impl App {
    /// Once per frame, before anything is drawn: the loader's news, what each slot wants, then
    /// the frame's picture painted under everything and the panels' opacity set.
    pub(super) fn background_picture(&mut self, ctx: &egui::Context) {
        let max = ctx.input(|i| i.max_texture_side).min(pic::TARGET as usize) as u32;
        self.pictures.max_side = max.max(1);
        if ctx.input(|i| i.raw.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
            self.pictures.recheck();
        }
        self.pictures.poll(ctx);
        let home = self.home.as_ref().map(|h| h.root.clone());
        let themes = self.themes_dir();
        let in_use = match (&themes, self.custom_in_use()) {
            (Some(dir), Some(c)) => in_folder(dir, c),
            _ => None,
        };
        self.pictures.want(Slot::InUse, in_use, home.as_deref(), ctx);
        let draft = self.draft_picture();
        // Editing the theme in use: its picture is decoded once and drawn for both.
        if !self.pictures.share(&draft) {
            self.pictures.want(Slot::Draft, draft, home.as_deref(), ctx);
        }
        self.paint_background(ctx);
    }

    /// The frame's picture: the editor's while Show is on, else the theme in use's.
    fn paint_background(&mut self, ctx: &egui::Context) {
        let palette = theme::shown();
        let showing_draft = self.themes.editor.as_ref().is_some_and(|e| e.show);
        let draft = self.themes.editor.as_ref().and_then(|e| e.draft.picture.as_ref());
        let in_use = self.custom_in_use().and_then(|c| c.picture.as_ref());
        let (settings, slot) = frame_source(showing_draft, draft, in_use);
        let slot = match slot {
            Slot::Draft => &self.pictures.draft,
            Slot::InUse => &self.pictures.in_use,
        };
        let drawn = slot.drawn().map(|(t, size, range)| (t.clone(), size, range));
        let mut alpha = 255;
        let mut hidden = None;
        if let (Some(settings), Some((texture, size, range))) = (settings, drawn) {
            let floor = self.pictures.floor(&palette, range, settings.fit().0);
            let (_, a) = opacity(settings.request(), &floor);
            if floor.unreadable {
                hidden = Some(Reason::Hidden);
            } else if a == 255 {
                hidden = Some(Reason::Solid);
            } else {
                let screen = ctx.content_rect();
                let painter = ctx.layer_painter(egui::LayerId::background());
                // An opaque backdrop: the floor holds over a picture with see-through parts, and
                // Contain's bars are the background colour.
                painter.rect_filled(screen, 0.0, palette.bg);
                let (rect, uv) = pic::place(screen, size, settings.fit().0);
                painter.image(texture.id(), rect, uv, Color32::WHITE);
                alpha = a;
            }
        }
        self.pictures.hidden = hidden;
        theme::set_panel_alpha(alpha);
    }

    /// The dropdown's note on the theme in use's picture: why it is not shown, or hidden.
    pub(super) fn picture_note(&self) -> Option<String> {
        if let Some(r) = self.pictures.in_use.reason() {
            return Some(format!("Background picture not shown. {}", r.text()));
        }
        let showing_draft = self.themes.editor.as_ref().is_some_and(|e| e.show);
        self.pictures.hidden.filter(|_| !showing_draft).map(|r| r.text().to_string())
    }

    /// The picture the editor's draft wants.
    fn draft_picture(&self) -> Option<Result<Want, Reason>> {
        let ed = self.themes.editor.as_ref()?;
        if let Some(p) = &ed.pick {
            return Some(Ok(p.clone()));
        }
        let (dir, folder) = (self.themes_dir()?, ed.saved.as_ref()?);
        let mut t = ed.draft.clone();
        t.folder = folder.clone();
        in_folder(&dir, &t)
    }
}

/// What the editor's picture section asks of the App.
pub(super) enum PicAct {
    /// Use the path typed in the box.
    Typed,
    /// Windows' file picker.
    #[cfg(windows)]
    Choose,
    /// A picture already in the theme's folder, by name.
    List(String),
    Remove,
    /// Read the folder's list again and try the picture again.
    Refresh,
}

/// What the editor's picture section shows.
pub(super) struct PicView {
    pub(super) load: Load,
    pub(super) reason: Option<Reason>,
    pub(super) thumb: Option<egui::TextureHandle>,
    pub(super) floor: Floor,
}

/// A typed picture path: quotes from Windows' "Copy as path" taken off, `~` for the home
/// folder, `file://` addresses (with `%XX` escapes), and only full paths.
pub(super) fn typed_path(text: &str, home: Option<&Path>) -> Result<PathBuf, Reason> {
    let t = text.trim();
    let t = ['"', '\''].iter().find_map(|q| t.strip_prefix(*q).and_then(|t| t.strip_suffix(*q))).unwrap_or(t).trim();
    let decoded;
    let t = match t.strip_prefix("file://") {
        Some(rest) => {
            decoded = percent_decode(rest).ok_or(Reason::PlainPath)?;
            // file:///C:/x on Windows.
            let b = decoded.as_bytes();
            if b.len() > 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' { &decoded[1..] } else { decoded.as_str() }
        }
        None => t,
    };
    let path = match (t.strip_prefix('~'), home) {
        (Some(""), Some(h)) => h.to_path_buf(),
        (Some(rest), Some(h)) if rest.starts_with(['/', '\\']) => h.join(&rest[1..]),
        _ => PathBuf::from(t),
    };
    if t.is_empty() || !path.is_absolute() {
        return Err(Reason::Relative);
    }
    Ok(path)
}

/// `%XX` escapes decoded by hand (no crate for one line); an invalid one is refused.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The picture files in a theme's folder that theme.json may name: by name only (no file is
/// opened on the UI thread), regular files, sorted.
pub(super) fn folder_pictures(folder: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| pic::check_file(n).is_ok())
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// The extension a copied picture is saved under, from its first bytes.
pub(super) fn ext_of(bytes: &[u8]) -> Option<&'static str> {
    match pic::sniff(bytes).ok()? {
        image::ImageFormat::Png => Some("png"),
        image::ImageFormat::Jpeg => Some("jpg"),
        image::ImageFormat::WebP => Some("webp"),
        _ => None,
    }
}

impl Pictures {
    /// After Save & Apply: the draft's picture becomes the theme in use's, now at `path`, without
    /// loading it again (a renamed folder keeps it too).
    pub(super) fn promote(&mut self, path: Option<PathBuf>) {
        self.generation += 1;
        let g = self.generation;
        let Some(path) = path else {
            self.in_use = SlotPic::default();
            self.draft = SlotPic::default();
            return;
        };
        let want = Some(Ok(Want::InFolder(path.clone())));
        let stamp = pic::stamp(&path, true);
        let (texture, max_side, range) = (self.draft.texture.clone(), self.draft.max_side, self.draft.range);
        let load = if texture.is_some() { Load::Ready } else { self.draft.load };
        for s in [&mut self.in_use, &mut self.draft] {
            *s = SlotPic { want: want.clone(), max_side, generation: g, load, texture: texture.clone(), range, bytes: None, stamp, retry: false };
        }
        if let Some(l) = &self.loader {
            l.cancel(Slot::InUse, g);
            l.cancel(Slot::Draft, g);
        }
        if texture.is_none() {
            self.reload(Slot::InUse, false);
        }
    }

    /// The editor's section: the draft's picture and the floor of the edited colours over it
    /// (over any picture until it has loaded).
    pub(super) fn view(&mut self, palette: &Palette, fit: Fit) -> PicView {
        let range = if self.draft.texture.is_some() { self.draft.range } else { Range::ALL };
        let floor = self.floor(palette, range, fit);
        PicView { load: self.draft.load, reason: self.draft.reason(), thumb: self.draft.texture.clone(), floor }
    }
}

impl App {
    /// Uses a picture file the player gave (typed, chosen, dropped) in the editor's draft: in
    /// place when it is in the theme's own folder, else read from where it is and copied on Save.
    pub(super) fn use_picture(&mut self, path: PathBuf) {
        let folder = match (self.themes_dir(), self.themes.editor.as_ref().and_then(|e| e.saved.clone())) {
            (Some(d), Some(f)) => Some(d.join(f)),
            _ => None,
        };
        let parent = |p: &Path| p.parent().and_then(|d| std::fs::canonicalize(d).ok());
        if let (Some(folder), Some(name)) = (&folder, path.file_name().and_then(|n| n.to_str())) {
            if parent(&path).is_some() && parent(&path) == std::fs::canonicalize(folder).ok() && pic::check_file(name).is_ok() {
                self.pick_listed(name.to_string());
                return;
            }
        }
        let Some(ed) = self.themes.editor.as_mut() else { return };
        let mut settings = ed.draft.picture.take().unwrap_or_default();
        settings.0.insert("file".into(), "".into());
        settings.0.insert("copied".into(), false.into());
        for (k, v) in crate::custom_theme::Picture::new("", false).0 {
            settings.0.entry(k).or_insert(v);
        }
        ed.draft.extra.remove("picture");
        ed.draft.picture = Some(settings);
        ed.pick = Some(Want::Picked(path));
        self.pictures.draft.retry = true;
    }

    /// Uses a picture in the theme's own folder, by name: `copied` stays only for the file
    /// already in use.
    pub(super) fn pick_listed(&mut self, name: String) {
        let Some(dir) = self.themes_dir() else { return };
        let Some(ed) = self.themes.editor.as_mut() else { return };
        let Some(folder) = ed.saved.clone() else { return };
        let same = ed.draft.picture.as_ref().and_then(|p| p.file()) == Some(name.as_str());
        let copied = same && ed.draft.picture.as_ref().is_some_and(|p| p.copied());
        let mut settings = ed.draft.picture.take().unwrap_or_else(|| crate::custom_theme::Picture::new(&name, false));
        settings.0.insert("file".into(), name.clone().into());
        settings.0.insert("copied".into(), copied.into());
        ed.draft.extra.remove("picture");
        ed.draft.picture = Some(settings);
        ed.pick = Some(Want::InFolder(dir.join(folder).join(name)));
        self.pictures.draft.retry = true;
    }

    pub(super) fn picture_act(&mut self, act: PicAct) {
        match act {
            PicAct::Typed => {
                let text = self.themes.editor.as_ref().map(|e| e.path_text.clone()).unwrap_or_default();
                let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
                match typed_path(&text, home.as_deref()) {
                    Ok(p) => self.use_picture(p),
                    Err(r) => self.editor_said(r.text(), true),
                }
            }
            #[cfg(windows)]
            PicAct::Choose => {
                if let Some(p) = rfd::FileDialog::new().set_title("Background picture").add_filter("Pictures", &pic::EXTENSIONS).pick_file() {
                    self.use_picture(p);
                }
            }
            PicAct::List(name) => self.pick_listed(name),
            PicAct::Remove => {
                if let Some(ed) = self.themes.editor.as_mut() {
                    ed.draft.remove_picture();
                    ed.pick = None;
                }
            }
            PicAct::Refresh => {
                self.refresh_picture_list();
                self.pictures.reload(Slot::Draft, true);
            }
        }
    }

    /// Reads the edited theme's folder for its pictures again.
    pub(super) fn refresh_picture_list(&mut self) {
        let dir = self.themes_dir();
        let Some(ed) = self.themes.editor.as_mut() else { return };
        ed.files = match (dir, &ed.saved) {
            (Some(d), Some(f)) => folder_pictures(&d.join(f)),
            _ => Vec::new(),
        };
    }
}

/// The frame's picture settings and the slot that draws them: the editor's draft while Show is
/// on (none when the draft has none, even if the theme in use has one: Show shows the draft as
/// it is), else the theme in use's. With none, the frame's panels stay opaque.
fn frame_source(show: bool, draft: Option<&crate::custom_theme::Picture>, in_use: Option<&crate::custom_theme::Picture>) -> (Option<crate::custom_theme::Picture>, Slot) {
    if show {
        (draft.cloned(), Slot::Draft)
    } else {
        (in_use.cloned(), Slot::InUse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom_theme::Picture;
    use crate::theme::builtin;

    #[test]
    fn show_draws_the_draft_as_it_is() {
        let pic = Picture::new("background.png", true);
        // Show on, the draft without a picture: none drawn, though the theme in use has one.
        assert_eq!(frame_source(true, None, Some(&pic)), (None, Slot::Draft));
        assert_eq!(frame_source(true, Some(&pic), None), (Some(pic.clone()), Slot::Draft));
        // Show off: the theme in use's, whatever the draft holds.
        assert_eq!(frame_source(false, Some(&pic), None), (None, Slot::InUse));
        assert_eq!(frame_source(false, None, Some(&pic)), (Some(pic.clone()), Slot::InUse));
    }

    #[test]
    fn the_file_theme_json_names() {
        let dir = Path::new("/home/x/themes");
        let mut t = Custom::new("Pink", "classic", builtin("classic").palette);
        t.folder = "Pink".into();
        assert_eq!(in_folder(dir, &t), None);
        t.picture = Some(Picture::new("background.png", true));
        assert_eq!(in_folder(dir, &t), Some(Ok(Want::InFolder(dir.join("Pink").join("background.png")))));
        t.picture = Some(Picture::new("../escape.png", true));
        assert_eq!(in_folder(dir, &t), Some(Err(Reason::Name)));
        t.picture = Some(Picture::new("a.gif", true));
        assert_eq!(in_folder(dir, &t), Some(Err(Reason::Extension)));
        // A `picture` that is not an object is kept raw and shows nothing.
        t.picture = None;
        t.extra.insert("picture".into(), "background.png".into());
        assert_eq!(in_folder(dir, &t), Some(Err(Reason::Name)));
    }

    #[test]
    fn the_request_is_raised_to_the_floor() {
        let floor = Floor { alpha: 200, unreadable: false };
        // 200 / 255 is 78.4 %: the slider starts at 79.
        assert_eq!(opacity(50, &floor).0, 79);
        assert!(opacity(50, &floor).1 >= 200);
        assert_eq!(opacity(90, &floor), (90, 230));
        assert_eq!(opacity(150, &floor), (100, 255));
        assert_eq!(opacity(-5, &Floor { alpha: 0, unreadable: false }), (0, 0));
    }

    #[test]
    fn typed_paths() {
        let home = Path::new(if cfg!(windows) { "C:\\Users\\me" } else { "/home/me" });
        let abs = if cfg!(windows) { "C:\\Pictures\\a b.png" } else { "/pics/a b.png" };
        assert_eq!(typed_path(abs, Some(home)), Ok(PathBuf::from(abs)));
        assert_eq!(typed_path(&format!("  \"{abs}\" "), Some(home)), Ok(PathBuf::from(abs)));
        assert_eq!(typed_path("~/a.png", Some(home)), Ok(home.join("a.png")));
        assert_eq!(typed_path("a.png", Some(home)), Err(Reason::Relative));
        assert_eq!(typed_path("", Some(home)), Err(Reason::Relative));
        assert_eq!(typed_path("file:///x/%zz.png", None), Err(Reason::PlainPath));
        if cfg!(windows) {
            assert_eq!(typed_path("file:///C:/Pictures/a%20b.png", None), Ok(PathBuf::from("C:/Pictures/a b.png")));
        } else {
            assert_eq!(typed_path("file:///pics/a%20b.png", None), Ok(PathBuf::from("/pics/a b.png")));
        }
    }

    #[test]
    fn the_folder_list_holds_allowed_picture_names_only() {
        let d = std::env::temp_dir().join(format!("nvf-folder-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub.png")).unwrap();
        for n in ["b.png", "A.jpg", "theme.json", "c.gif", ".hidden.png"] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        assert_eq!(folder_pictures(&d), vec!["A.jpg".to_string(), "b.png".to_string()]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_theme_drops_the_old_picture_and_a_new_file_keeps_it() {
        let a = Want::InFolder("/t/A/background.png".into());
        let b = Want::InFolder("/t/A/background-2.png".into());
        let c = Want::InFolder("/t/B/background.png".into());
        assert_eq!(a.folder(), b.folder());
        assert_ne!(a.folder(), c.folder());
    }
}
