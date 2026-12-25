//! A `Data` folder shaped like a Vortex deployment (#7951): Vortex keeps each mod in its
//! own staging folder and puts the mod's files into `Data` as hard links, or as symbolic
//! links when the staging folder is on another drive [documented: Vortex's deployment
//! methods, docs/design/vortex.md]. The base archives must mount from such a folder as
//! from a stock one, whatever kind of link each archive or folder is, and a `Data` that is
//! itself a link to the game's real folder (a moved install) must mount the same.

use fnv_bsa::{encode_block, flags, write_archive, WriteFile, WriteFolder};
use fnv_vfs::{Vfs, DEFAULT_ARCHIVE_LIST};
use std::path::{Path, PathBuf};

/// A small archive holding `files` (game path → contents), each under its own folder.
fn archive(path: &Path, files: &[(&str, &str)]) {
    let mut folders: Vec<WriteFolder> = Vec::new();
    for (game_path, text) in files {
        let (folder, name) = game_path.rsplit_once('\\').unwrap();
        let file = WriteFile { name: name.as_bytes().to_vec(), size_flag_bits: 0, data: encode_block(text.as_bytes(), false, None) };
        match folders.iter_mut().find(|f| f.name == folder.as_bytes()) {
            Some(f) => f.files.push(file),
            None => folders.push(WriteFolder { name: folder.as_bytes().to_vec(), files: vec![file] }),
        }
    }
    let mut bytes = Vec::new();
    write_archive(&mut bytes, flags::DIR_NAMES | flags::FILE_NAMES, 0x1, 0, &folders).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// A symbolic link to a file, where the platform lets a test make one.
fn link_file(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link).is_ok();
    // Windows needs developer mode or elevation for a file symlink: tried, not required.
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(target, link).is_ok();
    #[cfg(not(any(unix, windows)))]
    return false;
}

/// A link to a folder: a symbolic link on Unix, a directory junction on Windows (what
/// Vortex's symlink deployment and a moved install leave).
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link).is_ok();
    // `mklink` is cmd's own command, and cmd reads a `/` inside a path as a switch.
    #[cfg(windows)]
    let native = |p: &Path| p.to_str().expect("a UTF-8 path").replace('/', "\\");
    #[cfg(windows)]
    return std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(native(link)).arg(native(target)).output().is_ok_and(|o| o.status.success());
    #[cfg(not(any(unix, windows)))]
    return false;
}

struct Setup {
    root: PathBuf,
    data: PathBuf,
    mods: PathBuf,
    symlinks: bool,
}

/// The game's folder with the six base archives and `Update.bsa`, a Vortex staging folder
/// with a TTW-like mod (its master, its own archives and loose meshes), and that mod
/// deployed into `Data`: the base archives hard-linked out of a "decompressed" copy (as a
/// BSA rewriting tool installed as a mod leaves them), the mod's archive and plugin
/// symbolically linked, its loose folder a linked folder.
fn vortex_data(tag: &str) -> Setup {
    let root = std::env::temp_dir().join(format!("nvf-vfs-vortex-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = root.join("game/Data");
    let staging = root.join("staging");
    let mods = root.join("home/mods");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&mods).unwrap();
    std::fs::write(data.join("FalloutNV.esm"), b"TES4").unwrap();
    // The base archives, each with one file of its own, as a rewritten copy staged by
    // Vortex and hard-linked into Data (hard links work on every platform the tests run).
    let base_mod = staging.join("BSA Decompressor output");
    for (i, name) in DEFAULT_ARCHIVE_LIST.iter().enumerate() {
        let staged = base_mod.join(name);
        archive(&staged, &[(&format!("meshes\\base\\b{i}.nif"), name)]);
        std::fs::hard_link(&staged, data.join(name)).unwrap();
    }
    archive(&data.join("Update.bsa"), &[("meshes\\base\\b2.nif", "update")]);
    // The TTW-like mod: master, two archives named after it, loose meshes.
    let ttw = staging.join("Tale of Two Wastelands");
    put(&ttw, "TaleOfTwoWastelands.esm", "TES4");
    archive(&ttw.join("TaleOfTwoWastelands - Main.bsa"), &[("meshes\\ttw\\main.nif", "ttw main")]);
    archive(&ttw.join("TaleOfTwoWastelands - Meshes.bsa"), &[("meshes\\ttw\\meshes.nif", "ttw meshes")]);
    put(&ttw, "Meshes/TTWLoose/loose.nif", "ttw loose");
    let mut symlinks = true;
    for n in ["TaleOfTwoWastelands.esm", "TaleOfTwoWastelands - Main.bsa"] {
        symlinks &= link_file(&ttw.join(n), &data.join(n));
    }
    // Where a file symlink cannot be made (Windows without developer mode), Vortex's
    // default: a hard link.
    if !symlinks {
        for n in ["TaleOfTwoWastelands.esm", "TaleOfTwoWastelands - Main.bsa"] {
            let _ = std::fs::remove_file(data.join(n));
            std::fs::hard_link(ttw.join(n), data.join(n)).unwrap();
        }
    }
    std::fs::hard_link(ttw.join("TaleOfTwoWastelands - Meshes.bsa"), data.join("TaleOfTwoWastelands - Meshes.bsa")).unwrap();
    std::fs::create_dir_all(data.join("Meshes")).unwrap();
    let linked = link_dir(&ttw.join("Meshes/TTWLoose"), &data.join("Meshes/TTWLoose"));
    #[cfg(any(unix, windows))]
    assert!(linked, "a folder link can be made on unix and windows");
    Setup { root, data, mods, symlinks }
}

const PLUGINS: [&str; 2] = ["FalloutNV.esm", "TaleOfTwoWastelands.esm"];

/// What the mount of `data` must show for the Vortex setup, whichever way it was opened.
fn check_mount(vfs: &Vfs) {
    let names: Vec<&str> = vfs.archives().collect();
    let mut want: Vec<&str> = DEFAULT_ARCHIVE_LIST.to_vec();
    want.extend(["Update.bsa", "TaleOfTwoWastelands - Main.bsa", "TaleOfTwoWastelands - Meshes.bsa"]);
    assert_eq!(names, want, "every base archive, then Update.bsa, then the mod's own archives");
    assert!(vfs.skipped().is_empty(), "{:?}", vfs.skipped());
    assert!(vfs.broken_archives().is_empty(), "{:?}", vfs.broken_archives());
    for (i, name) in DEFAULT_ARCHIVE_LIST.iter().enumerate() {
        let path = format!("meshes\\base\\b{i}.nif");
        let want = if i == 2 { "update".to_string() } else { name.to_string() };
        assert_eq!(vfs.read(&path).unwrap().unwrap(), want.as_bytes(), "{path}");
    }
    assert_eq!(vfs.read("meshes/ttw/main.nif").unwrap().unwrap(), b"ttw main");
    assert_eq!(vfs.read("meshes/ttw/meshes.nif").unwrap().unwrap(), b"ttw meshes");
    assert_eq!(vfs.read("MESHES/TTWLOOSE/loose.nif").unwrap().unwrap(), b"ttw loose");
    assert_eq!(vfs.archive_file_count("Fallout - Meshes.bsa"), Some(1));
    assert_eq!(vfs.archive_file_count("not mounted.bsa"), None);
}

#[test]
fn base_and_mod_archives_mount_from_a_vortex_deployed_data_folder() {
    let s = vortex_data("deployed");
    // The player's start: the launcher's mods folder over Data (here empty).
    let vfs = Vfs::open_launcher_mods(&s.data, &s.mods, &[], &PLUGINS).unwrap();
    check_mount(&vfs);
    // `--mo2`'s path and the plain one see the same.
    check_mount(&Vfs::open_for_plugins_layered(&s.data, &[], &PLUGINS).unwrap());
    check_mount(&Vfs::open_for_plugins(&s.data, &PLUGINS).unwrap());
    // Nothing was written into the game's folder: Data holds what the setup put there.
    let mut in_data: Vec<String> = std::fs::read_dir(&s.data).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    in_data.sort();
    assert_eq!(in_data.len(), DEFAULT_ARCHIVE_LIST.len() + 6, "{in_data:?}");
    eprintln!("file symlinks made: {}", s.symlinks);
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The game's `Data` reached through a link (an install moved to another drive and linked
/// back, or a modlist's copy of the game): the same archives and files mount.
#[test]
fn a_data_folder_reached_through_a_link_mounts_the_same() {
    let s = vortex_data("moved");
    let elsewhere = s.root.join("linked-game");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let data = elsewhere.join("Data");
    if link_dir(&s.data, &data) {
        check_mount(&Vfs::open_launcher_mods(&data, &s.mods, &[], &PLUGINS).unwrap());
        let _ = std::fs::remove_dir(&data);
    }
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The plugin-named archives follow the load order NVForever was given, not what Vortex
/// deployed: with TTW off, its archives stay unmounted and the base ones are all there.
/// (Vortex's own load order is not read: docs/design/vortex.md.)
#[test]
fn a_deployed_mod_off_in_the_load_order_leaves_the_base_archives_whole() {
    let s = vortex_data("off");
    let vfs = Vfs::open_launcher_mods(&s.data, &s.mods, &[], &["FalloutNV.esm"]).unwrap();
    let names: Vec<&str> = vfs.archives().collect();
    let mut want: Vec<&str> = DEFAULT_ARCHIVE_LIST.to_vec();
    want.push("Update.bsa");
    assert_eq!(names, want);
    assert!(!vfs.exists("meshes/ttw/main.nif"));
    // Its loose files, linked into Data, are still Data's (as the original game sees them).
    assert!(vfs.exists("meshes/ttwloose/loose.nif"));
    let _ = std::fs::remove_dir_all(&s.root);
}
