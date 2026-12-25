//! ArchivePlugin: the game's virtual file system and the NIF schema as resources.

use bevy::prelude::*;
use fnv_nif::Schema;
use fnv_vfs::Vfs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

#[derive(Resource, Clone)]
pub struct GameData {
    /// The mounted VFS. Read it freely, but replace it only through [`GameData::set_vfs`]
    /// (or a whole [`GameData::new`]): the lazy authored-material index belongs to the
    /// mount it was built from, and assigning this field directly would leave the previous
    /// mount's index attached. (Public because it is read in many places.)
    pub vfs: Arc<Vfs>,
    pub schema: Arc<Schema>,
    /// The authored material sets under `textures\pbr\` (#2981), built from `vfs` the
    /// first time [`GameData::pbr_index`] is asked, and the sets' scalar files read once
    /// ([`GameData::pbr_scalars`]); clones share both, as they share `vfs`. Private, so it is
    /// only ever made together with its VFS and renewed with it.
    pbr: Arc<PbrMount>,
}

/// What belongs to one mount's authored sets: the index and the scalar files read.
#[derive(Default)]
struct PbrMount {
    index: OnceLock<fnv_pbr::PbrIndex>,
    scalars: crate::authored::ScalarCache,
}

impl GameData {
    /// `vfs` and `schema` with an authored-material index of their own, not yet built.
    pub fn new(vfs: Arc<Vfs>, schema: Arc<Schema>) -> GameData {
        GameData { vfs, schema, pbr: Arc::default() }
    }

    /// Mount another VFS: the authored-material index starts afresh with it. Clones made
    /// before keep the old VFS and its index together. Only tests call it: materials made
    /// under the old mount (role exclusions skipped where it had no authored set,
    /// `crate::authored::mount_has_sets`) would have to be made again for a new one.
    pub fn set_vfs(&mut self, vfs: Arc<Vfs>) {
        self.vfs = vfs;
        self.pbr = Arc::default();
    }

    /// The sets of authored material maps the VFS supplies (docs/spec-notes/pbr-materials.md),
    /// built on first use from the VFS's paths under `textures\pbr\` (no file is read) and
    /// logged in one line. Asked for only while the run's Authored materials setting is on
    /// (`crate::authored`).
    pub fn pbr_index(&self) -> &fnv_pbr::PbrIndex {
        self.pbr.index.get_or_init(|| {
            let index = fnv_pbr::PbrIndex::build(self.vfs.paths(|k| k.starts_with(fnv_pbr::PBR_DIR)));
            info!("{}", index.summary());
            index
        })
    }

    /// Whether the VFS holds a material pack: any file under `textures\pbr\` (what
    /// `fnv_pbr::PbrIndex::is_empty` says of the index), asked of the built index when there
    /// is one, else of the VFS's paths without building it (Physical lighting's start line,
    /// nvforever settings.rs `physical_pbr_start`, asks with Authored materials off too, when
    /// the index is never built).
    pub fn has_material_pack(&self) -> bool {
        match self.pbr.index.get() {
            Some(index) => !index.is_empty(),
            None => !self.vfs.paths(|k| k.starts_with(fnv_pbr::PBR_DIR)).is_empty(),
        }
    }

    /// Whether [`GameData::pbr_index`] has been built (the setting off never asks: tests and
    /// the field, `pbr_field.rs`).
    pub(crate) fn pbr_index_built(&self) -> bool {
        self.pbr.index.get().is_some()
    }

    /// The scalars of the set file at `path` (a `.toml` the index names), read, parsed and
    /// warned about once per mount, whichever thread asks first; the others wait for that
    /// one read (`crate::authored::scalars_cached`). A new mount ([`GameData::set_vfs`])
    /// reads them afresh.
    pub(crate) fn pbr_scalars(&self, path: &str) -> fnv_pbr::Scalars {
        crate::authored::scalars_cached(&self.pbr.scalars, path, || self.read(path))
    }

    /// Open the default archive set of `data_dir` (read-only) and load the schemas.
    pub fn open(data_dir: &Path, schema_dir: &Path) -> Result<GameData, String> {
        GameData::open_for_plugins(data_dir, &fnv_vfs::DEFAULT_PLUGINS, schema_dir)
    }

    /// [`GameData::open`] with the archives of `plugins` (load order): mods' archives
    /// over the base game's, loose files over both.
    pub fn open_for_plugins<S: AsRef<str>>(data_dir: &Path, plugins: &[S], schema_dir: &Path) -> Result<GameData, String> {
        GameData::open_for_plugins_in(data_dir, None, plugins, schema_dir)
    }

    /// [`GameData::open_for_plugins`] with the archives beside the plugins in NVForever's
    /// mods folder `mods` too (`fnv_vfs::Vfs::archive_order_in`).
    pub fn open_for_plugins_in<S: AsRef<str>>(data_dir: &Path, mods: Option<&Path>, plugins: &[S], schema_dir: &Path) -> Result<GameData, String> {
        let vfs = Vfs::open_for_plugins_in(data_dir, mods, plugins).map_err(|e| e.to_string())?;
        let schema = Schema::load_dir(schema_dir).map_err(|e| e.to_string())?;
        Ok(GameData::new(Arc::new(vfs), Arc::new(schema)))
    }

    /// [`GameData::open_for_plugins_in`] with the loose folders `over` indexed over every other
    /// layer for this run only, the last highest (`fnv_vfs::Vfs::add_loose_root`): the test
    /// aids' fixture folders (`crate::seed_mount_pack`, `crate::seed_ground_pack`). Nothing is
    /// written.
    pub fn open_for_plugins_in_over<S: AsRef<str>>(data_dir: &Path, mods: Option<&Path>, over: &[PathBuf], plugins: &[S], schema_dir: &Path) -> Result<GameData, String> {
        let mut vfs = Vfs::open_for_plugins_in(data_dir, mods, plugins).map_err(|e| e.to_string())?;
        for root in over {
            vfs.add_loose_root(root);
        }
        let schema = Schema::load_dir(schema_dir).map_err(|e| e.to_string())?;
        Ok(GameData::new(Arc::new(vfs), Arc::new(schema)))
    }

    /// The launcher's mods folder: `layers` over `Data`, lowest priority first.
    /// A file in `data_dir` is still read. The same relative path in a later layer wins.
    pub fn open_launcher_mods<S: AsRef<str>>(data_dir: &Path, mods_dir: &Path, layers: &[PathBuf], plugins: &[S], schema_dir: &Path) -> Result<GameData, String> {
        let vfs = Vfs::open_launcher_mods(data_dir, mods_dir, layers, plugins).map_err(|e| e.to_string())?;
        let schema = Schema::load_dir(schema_dir).map_err(|e| e.to_string())?;
        Ok(GameData::new(Arc::new(vfs), Arc::new(schema)))
    }

    /// [`GameData::open_for_plugins`] with loose files of the mods folders `roots` layered
    /// over `Data`, lowest precedence first (#1526, Mod Organizer 2's profile).
    pub fn open_for_plugins_layered<S: AsRef<str>>(data_dir: &Path, roots: &[PathBuf], plugins: &[S], schema_dir: &Path) -> Result<GameData, String> {
        let vfs = Vfs::open_for_plugins_layered(data_dir, roots, plugins).map_err(|e| e.to_string())?;
        let schema = Schema::load_dir(schema_dir).map_err(|e| e.to_string())?;
        Ok(GameData::new(Arc::new(vfs), Arc::new(schema)))
    }

    /// [`GameData::read`] of a file of at most this size, stored and decoded
    /// (`Vfs::read_at_most`), for reading one a second time: an error is given back, not logged.
    pub fn read_at_most(&self, path: &str, stored: usize, contents: usize) -> Option<std::io::Result<Vec<u8>>> {
        match self.vfs.read_at_most(path, stored, contents)? {
            Ok(bytes) => test_broken(path, bytes).map(Ok),
            Err(e) => Some(Err(e)),
        }
    }

    /// [`Vfs::read_range`] for a reader that falls back to [`GameData::read`]: `None` when no
    /// source has the file, and also when the test aid [`broken_files`] names it, so the whole
    /// read garbles, drops or panics on it as the aid says rather than a part read going round
    /// it. An error is given back, not logged.
    pub fn read_range(&self, path: &str, offset: u64, len: usize) -> Option<std::io::Result<(Vec<u8>, fnv_vfs::SourceKind)>> {
        let lower = path.to_ascii_lowercase();
        if broken_files().iter().any(|(_, part)| lower.contains(part.as_str())) {
            return None;
        }
        self.vfs.read_range(path, offset, len)
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let broken = broken_files().iter().find(|(_, part)| path.to_ascii_lowercase().contains(part.as_str()));
        if let Some((Broken::Missing, _)) = broken {
            return None;
        }
        let bytes = match self.vfs.read(path)? {
            Ok(d) => d,
            Err(e) => {
                warn!("{path}: {e}");
                return None;
            }
        };
        test_broken(path, bytes)
    }
}

/// Say once per archive, in plain words, that a base archive lacks a file the game asked
/// for: `path` was not found, and the highest archive with its folder is one of the run's
/// base archives ([`fnv_vfs::archive_list`]). A base archive with the folder but not the
/// file was damaged or cut down, for example by a BSA decompressor that stopped part way
/// [hypothesis, #6139]; the per-file warnings alone do not say where to look. Gives the
/// archive's name when this call is the one that said it.
///
/// A texture only the base game's own meshes name is not counted (#8611): the stock
/// archives lack some files their meshes name (the Yangtze memorial's `_em` map,
/// `metalarmor\farmor_em.dds`; [observed: `fnvtool bsa list` over every archive of a stock
/// Steam install, #8611 and #6069]), so such a gap says nothing about the player's archive,
/// and saying it would also use up the one note a damaged archive gets later in the run.
///
/// Nor is one any mod's mesh names (#9485): a mod's mesh or material asks for maps the mod
/// did not ship (`metallamp01_m.dds`, `nv_noso_ranchhouse01_m.dds`), which a stock archive
/// with that folder never held [observed: `fnvtool bsa list` over a stock install's
/// `Fallout - Textures.bsa` and `Textures2.bsa`, #9485]. Such a texture gets only its
/// per-file line. What is left is a texture no mesh named so far (a record's, an
/// interface's), which the stock archives are expected to hold [hypothesis]. A list of the
/// stock archives' files would tell more, but is the game's data and is not shipped.
pub fn note_absent(data: &GameData, path: &str) -> Option<String> {
    note_lacking(data.vfs.archive_lacking(path)?, path)
}

/// [`note_absent`] once the archive that has `path`'s folder but not the file is known.
fn note_lacking(archive: &str, path: &str) -> Option<String> {
    if !fnv_vfs::archive_list().iter().any(|a| a.eq_ignore_ascii_case(archive)) {
        return None;
    }
    // A mesh path is never a texture's key (`texture_namers` keeps `textures\…` paths), so
    // only textures are passed over here.
    let named = crate::texture_namers::named_by(path);
    if named.base_only() || named.other {
        return None;
    }
    static SAID: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if said.iter().any(|a| a == archive) {
        return None;
    }
    said.push(archive.to_string());
    warn!(
        "{archive} lacks files the base game uses (first: {path}): it holds that folder but not the file. Reinstall the archive, or redo the BSA decompression your mod setup asked for"
    );
    Some(archive.to_string())
}

/// `bytes` of the file at `path` as the test aid [`broken_files`] has them: unchanged,
/// missing, garbled, or a panic. For readers that do not go through [`GameData::read`]
/// (the voice bank).
pub fn test_broken(path: &str, mut bytes: Vec<u8>) -> Option<Vec<u8>> {
    let broken = broken_files().iter().find(|(_, part)| path.to_ascii_lowercase().contains(part.as_str()));
    match broken.map(|b| b.0) {
        Some(Broken::Missing) => return None,
        Some(Broken::Corrupt) => corrupt(&mut bytes),
        Some(Broken::Panic) => panic!("test panic reading {path} (NVF_PLAY_TEST_BROKEN_FILES)"),
        None => {}
    }
    Some(bytes)
}

/// How a file named in the test aid is broken.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Broken {
    /// As if a mod left it out.
    Missing,
    /// Its header kept, the rest garbled.
    Corrupt,
    /// Reading it panics (a bug of ours met by a bad file).
    Panic,
}

/// Test aid `NVF_PLAY_TEST_BROKEN_FILES="missing:<part>;corrupt:<part>;panic:<part>"`:
/// files whose archive path contains `<part>` (any case) read as missing, garbled or
/// panicking, to check the game goes on (guard.rs). A test aid: nothing is changed on
/// disk.
fn broken_files() -> &'static [(Broken, String)] {
    static FILES: std::sync::OnceLock<Vec<(Broken, String)>> = std::sync::OnceLock::new();
    FILES.get_or_init(|| std::env::var("NVF_PLAY_TEST_BROKEN_FILES").map(|v| parse_broken(&v)).unwrap_or_default())
}

fn parse_broken(v: &str) -> Vec<(Broken, String)> {
    v.split(';')
        .filter_map(|e| {
            let (kind, part) = e.trim().split_once(':')?;
            let kind = match kind.trim() {
                "missing" => Broken::Missing,
                "corrupt" => Broken::Corrupt,
                "panic" => Broken::Panic,
                _ => return None,
            };
            let part = part.trim().replace('/', "\\").to_ascii_lowercase();
            (!part.is_empty()).then_some((kind, part))
        })
        .collect()
}

/// Garble every byte after the first 64 (a NIF or DDS header stays readable, so the
/// parsers get past it into the broken part). Fixed, so runs repeat.
fn corrupt(bytes: &mut [u8]) {
    for (i, b) in bytes.iter_mut().enumerate().skip(64) {
        *b ^= (i as u8).wrapping_mul(151).wrapping_add(0x5A);
    }
}

pub struct ArchivePlugin(pub GameData);

impl Plugin for ArchivePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(crate::nif_material::NifMaterialPlugin)
            .insert_resource(self.0.clone())
            .init_resource::<crate::texture::TextureCache>()
            .init_resource::<crate::model::ModelCache>()
            // Materials follow a texture reloaded in place (texture/view_swap.rs; idle unless
            // a reload is asked for).
            .add_plugins(crate::texture::view_swap::TextureViewSwapPlugin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_file_list() {
        assert_eq!(
            parse_broken("missing: Meshes/Clutter/ ; corrupt:mtidle.kf;bogus:x;panic:"),
            vec![(Broken::Missing, "meshes\\clutter\\".to_string()), (Broken::Corrupt, "mtidle.kf".to_string())]
        );
        let mut b = vec![0u8; 70];
        corrupt(&mut b);
        assert!(b[..64].iter().all(|&x| x == 0) && b[64..].iter().any(|&x| x != 0));
    }

    /// #8611: a texture only the base game's meshes name, missing from a stock archive that
    /// has its folder, does not draw the "Reinstall the archive" note, nor use up the one
    /// note per archive; nor (#9485) does one a mod's mesh names; one no mesh named (a
    /// record's) does.
    #[test]
    fn a_texture_only_base_meshes_name_does_not_blame_the_archive() {
        let base_only = "textures\\t8611\\memorial\\memorial01_em.dds";
        let mod_named = "textures\\t8611\\armor\\farmor_em.dds";
        let unnamed = "textures\\t8611\\landscape\\bark_lod.dds";
        crate::texture_namers::note(["t8611\\memorial\\memorial01_em.dds"], true);
        crate::texture_namers::note([mod_named], true);
        crate::texture_namers::note([mod_named], false);
        assert_eq!(note_lacking("Fallout - Textures.bsa", base_only), None, "the base game's own dangling name");
        assert_eq!(note_lacking("Fallout - Textures.bsa", mod_named), None, "a mod's mesh names it (#9485)");
        let mod_only = "textures\\t8611\\clutter\\metallamp01_m.dds";
        crate::texture_namers::note([mod_only], false);
        assert_eq!(note_lacking("Fallout - Textures.bsa", mod_only), None, "only a mod's mesh names it (#9485)");
        assert_eq!(note_lacking("Fallout - Textures.bsa", unnamed).as_deref(), Some("Fallout - Textures.bsa"), "named by no mesh, not used up by the gaps above");
        assert_eq!(note_lacking("Fallout - Textures.bsa", "textures\\t8611\\other.dds"), None, "once per archive");
        assert_eq!(note_lacking("Mod.bsa", mod_named), None, "not a base archive");
    }

    /// The authored-material index is built from the VFS on first use, shared by clones,
    /// and fresh for a `GameData` over another VFS (#2981).
    #[test]
    fn pbr_index_is_lazy_shared_and_per_vfs() {
        let dir = std::env::temp_dir().join(format!("nvf-assets-pbr-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let other = dir.join("other");
        for (root, rel) in [(&dir, "textures/pbr/walls/brick07_orm.dds"), (&dir, "textures/pbr/walls/brick07_n.dds"), (&other, "textures/walls/brick07.dds")] {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        let data = GameData::new(Arc::new(Vfs::open(&dir, &[]).unwrap()), Arc::new(Schema::default()));
        assert!(data.pbr.index.get().is_none(), "built before it was asked for");
        assert!(data.has_material_pack(), "files under textures\\pbr\\: a pack");
        assert!(data.pbr.index.get().is_none(), "asking for a pack builds no index");
        let clone = data.clone();
        assert_eq!(data.pbr_index().counts().authored, 1);
        assert!(data.has_material_pack());
        assert!(clone.pbr.index.get().is_some(), "a clone shares the built index");
        assert!(data.pbr_index().lookup(r"textures\walls\brick07.dds").is_some());
        let fresh = GameData::new(Arc::new(Vfs::open(&other, &[]).unwrap()), data.schema.clone());
        assert!(fresh.pbr.index.get().is_none());
        assert!(!fresh.has_material_pack(), "no file under textures\\pbr\\: no pack");
        assert!(fresh.pbr.index.get().is_none(), "asking for a pack builds no index");
        assert!(fresh.pbr_index().is_empty());
        assert!(!fresh.has_material_pack(), "the built index says the same");
        // Mounting another VFS in place renews the index; the clone keeps the old pair.
        let mut moved = data.clone();
        moved.set_vfs(Arc::new(Vfs::open(&other, &[]).unwrap()));
        assert!(moved.pbr.index.get().is_none());
        assert!(moved.pbr.scalars.lock().unwrap().is_empty(), "the scalar files are read afresh for the new mount");
        assert!(moved.pbr_index().is_empty());
        assert_eq!(clone.pbr_index().counts().authored, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
