//! Which meshes name a texture: one the base game's own archives hold, or another (#6069).
//!
//! The base game's meshes name textures that no base archive holds: the Yangtze war
//! memorial's `nv_yangtze_war-memorial01_em.dds`, `textures\grey.bmp`, a few landscape LOD
//! and add-on textures [observed: player reports of build 0.9.1; `fnvtool nif textures`
//! over the base install's archives, 2,607 of 137,936 texture references resolve to no
//! file; issue #6069]. Such a texture is the data's own dangling name, not a fault of the
//! player's install, as the base game's dangling model names are (nvforever
//! `reports/asset_sources.rs`, #3045). Records name models, not textures, so the textures
//! are known only from the meshes as they load: each model or actor part decoded notes
//! the textures it names here, with whether the mesh came from a base archive.
//!
//! The player reports ask [`named_by`] when a texture fails to load: a texture that only
//! base-archive meshes named is not reported. One a loose mesh or a mod's archive named is.

use std::collections::HashMap;
use std::sync::Mutex;

use fnv_nif::scene::Decoded;
use fnv_nif::NifFile;

/// What has named a texture so far this session.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Namers {
    /// A mesh a base archive supplied.
    pub base: bool,
    /// A mesh from anywhere else: a mod's archive or a loose file.
    pub other: bool,
}

impl Namers {
    /// Only the base game's own meshes have named it.
    pub fn base_only(self) -> bool {
        self.base && !self.other
    }
}

static NAMERS: Mutex<Option<HashMap<String, Namers>>> = Mutex::new(None);

/// A texture path as it is kept and asked: the archive path of a NIF's texture name
/// (`fnv_vfs::texture_path`), a cube map's key (`#cube`, texture.rs) left off.
fn key(texture: &str) -> String {
    let texture = texture.trim();
    let texture = texture.strip_suffix("#cube").unwrap_or(texture);
    fnv_vfs::texture_path(texture)
}

/// Whether an archive (by its name or path, whatever its case) is one of the base game's
/// own: the ones the game's ini lists (`fnv_vfs::DEFAULT_ARCHIVE_LIST`), `Update.bsa`, and
/// the add-ons' archives, which carry their plugin's name (`DeadMoney - Main.bsa`; the
/// plugins are `fnv_vfs::DEFAULT_PLUGINS`).
pub fn base_archive(name: &str) -> bool {
    let file = name.rsplit(['\\', '/']).next().unwrap_or(name).to_ascii_lowercase();
    if fnv_vfs::DEFAULT_ARCHIVE_LIST.iter().any(|a| a.eq_ignore_ascii_case(&file)) || file == "update.bsa" {
        return true;
    }
    file.ends_with(".bsa")
        && fnv_vfs::DEFAULT_PLUGINS.iter().filter_map(|p| p.strip_suffix(".esm")).any(|stem| {
            let stem = stem.to_ascii_lowercase();
            file == format!("{stem}.bsa") || file.starts_with(&format!("{stem} - "))
        })
}

/// Note that a mesh named `textures` (NIF texture names, as stored): `base` when a base
/// archive supplied it.
pub fn note(textures: impl IntoIterator<Item = impl AsRef<str>>, base: bool) {
    let mut m = NAMERS.lock().unwrap_or_else(|e| e.into_inner());
    let m = m.get_or_insert_with(HashMap::new);
    for t in textures {
        let t = t.as_ref();
        if t.trim().is_empty() {
            continue;
        }
        let n = m.entry(key(t)).or_default();
        if base {
            n.base = true;
        } else {
            n.other = true;
        }
    }
}

/// What has named `texture` (a texture path or a texture cache's key) this session.
pub fn named_by(texture: &str) -> Namers {
    NAMERS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&key(texture)).copied()).unwrap_or_default()
}

/// The texture names a decoded NIF holds: its texture sets' slots, its source textures'
/// and its unlit shaders' files.
pub fn texture_names(file: &NifFile, dec: &Decoded) -> Vec<String> {
    let mut out = Vec::new();
    for (i, b) in file.blocks.iter().enumerate() {
        let Some(Ok(s)) = dec.blocks.get(i) else { continue };
        match b.type_name.as_str() {
            "BSShaderTextureSet" => out.extend(crate::nif_spawn::text_list(s, "textures")),
            "NiSourceTexture" | "BSShaderNoLightingProperty" => out.extend(s.text("file_name").map(str::to_string)),
            _ => {}
        }
    }
    out.retain(|t| !t.trim().is_empty());
    out
}

/// Note the textures of the mesh at `path`, decoded, by where `data` supplies it from.
pub fn note_mesh(data: &crate::GameData, path: &str, file: &NifFile, dec: &Decoded) {
    let base = data.vfs.source_of(path).is_some_and(base_archive);
    note(texture_names(file, dec), base);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_base_games_archives_are_known_by_name() {
        for a in ["Fallout - Meshes.bsa", "fallout - textures2.BSA", "Update.bsa", "DeadMoney - Main.bsa", "HonestHearts - Sounds.bsa", "CaravanPack - Main.bsa", "C:\\Games\\FNV\\Data\\OldWorldBlues - Main.bsa"] {
            assert!(base_archive(a), "{a}");
        }
        for a in ["loose", "TaleOfTwoWastelands - Main.bsa", "Mod.bsa", "DeadMoneyFixes.bsa", "Fallout - Meshes.bsa.bak"] {
            assert!(!base_archive(a), "{a}");
        }
    }

    /// #6069: a texture only base meshes name is theirs; one a mod's mesh names too, or
    /// only, is not.
    #[test]
    fn a_texture_named_only_by_base_meshes_is_the_games_own() {
        note(["architecture\\YangtzeWarMemorial\\nv_yangtze_war-memorial01_em.dds", "", "textures\\t6069\\shared.dds"], true);
        note(["Textures/T6069/Shared.DDS", "t6069\\modonly.dds"], false);
        note(["textures\\t6069\\chromedull_e.nif"], true);
        assert!(named_by("textures\\architecture\\yangtzewarmemorial\\nv_yangtze_war-memorial01_em.dds").base_only());
        assert!(named_by("textures\\t6069\\chromedull_e.nif#cube").base_only(), "a cube map's key");
        assert_eq!(named_by("textures\\t6069\\shared.dds"), Namers { base: true, other: true });
        assert!(!named_by("textures\\t6069\\shared.dds").base_only());
        assert_eq!(named_by("textures\\t6069\\modonly.dds"), Namers { base: false, other: true });
        assert_eq!(named_by("textures\\t6069\\never.dds"), Namers::default());
        assert!(!Namers::default().base_only(), "named by nothing seen: not the game's own");
    }
}
