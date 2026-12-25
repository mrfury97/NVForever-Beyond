//! The DLSS files, shared by the game (`engine/nvforever/src/dlss/`, `dlss_download/`) and the
//! launcher (`crates/nvf-launcher`) so both run the one download (#2765):
//!
//! - [`download`]: Download DLSS… (#2250, #2409): the eight upscaling and frame generation
//!   files from NVIDIA's own Streamline release, only after the player accepted NVIDIA's
//!   licence ([`LICENCE`], [`download::LicenceAccepted`]), each pinned and checked, written only
//!   when all pass;
//! - [`security`] (Windows): the signature checks of `sl.interposer.dll` and NVIDIA's
//!   `nvngx_*.dll`, which the game's loader also runs before loading them;
//! - the DLSS folder ([`resolve_folder`]: `NVF_DLSS_DIR`, else `dlss` beside the program, else
//!   the other channel's install's, #8793), the files it must hold ([`FILES`], [`FG_FILES`]) and the release's pins ([`RELEASE_DLLS`]).
//!
//! Moved here unchanged from the game, apart from the paths: its log lines go through `tracing`
//! (the game's log collects them as before) and the developer-only test address of the
//! download is given by the caller ([`download::start`]). The FFI of [`security`] is translated
//! from Streamline's public headers under the MIT licence (`LICENSE-MIT`).

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

pub mod download;
pub mod ffx;
#[cfg(windows)]
pub mod security;

/// NVIDIA's licence for the downloaded `nvngx_*.dll`, as it comes in their archive
/// (`streamline-sdk-v2.14.16.zip`, `bin/x64/nvngx_dlss.license.txt`): NVIDIA's text, not under
/// NVForever's licence, here only so the player can read it before accepting (LEGAL.md). Never
/// edited; the game's test pins its SHA-256.
pub const LICENCE: &str = include_str!("nvngx_dlss.license.txt");

/// The folder holding the files instead of the one beside the program.
pub const ENV_DIR: &str = "NVF_DLSS_DIR";
/// The folder beside the program.
pub const FOLDER_NAME: &str = "dlss";
/// The files the folder must hold for upscaling, the interposer first.
pub const FILES: [&str; 4] = ["sl.interposer.dll", "sl.common.dll", "sl.dlss.dll", "nvngx_dlss.dll"];
/// DLSS Frame Generation's files beside [`FILES`] (#2317): the feature, its NGX model,
/// and Reflex and PCL, which DLSS-G requires through Streamline [documented:
/// `ProgrammingGuideDLSS_G.md` §8.0, `ProgrammingGuideReflex.md` §6.0;
/// fork-notes `fg-facts.md` §1].
pub const FG_FILES: [&str; 4] = ["sl.dlss_g.dll", "nvngx_dlssg.dll", "sl.reflex.dll", "sl.pcl.dll"];

/// NVIDIA's updater's name, which Streamline looks for beside the interposer [documented:
/// `src/ota.cpp:206`].
pub const UPDATER_NAME: &str = "nvngx_update.exe";

/// The DLLs of Streamline 2.14.16's release archive (`streamline-sdk-v2.14.16.zip`, `bin\x64`)
/// and their SHA-256 in hex [observed: the official release zip, 2026-11-12]. Its
/// `nvngx_dlss.dll` is left out on purpose: `nvngx_*.dll` are not pinned (the game's
/// `preflight.rs` module comment).
pub const RELEASE_DLLS: [(&str, &str); 12] = [
    ("NvLowLatencyVk.dll", "2a77dc3e1c724b7eea5755be0ae7423752e79a2459fae72181a9f00e3507e5d6"),
    ("sl.common.dll", "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75"),
    ("sl.deepdvc.dll", "2d493dccfefdc0580deb85afc65e70ae36adf77c6dd3c745c60623d9b8ac54f9"),
    ("sl.directsr.dll", "e3bbaf3e5eb906a63b3f00413c2d1c4c585ab3a2ee1946fcfa9ee2d804001c8e"),
    ("sl.dlss.dll", "18871eea87c90345da97d8109faa81ea7d5840e8d99b51b55b0e46cfa177f84e"),
    ("sl.dlss_d.dll", "8dff36fd063094eb1f659e8d4dcd52c7423859a9c4a3df3796084c48412d60ac"),
    ("sl.dlss_g.dll", "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f"),
    ("sl.interposer.dll", "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf"),
    ("sl.nis.dll", "f9f3873c00e2737b22df1bf7605d4fdc7978dbf2955df4e152c5b52aada13b79"),
    ("sl.nvperf.dll", "dc5a820b97943c4d697a9ddec59b0dcde86ecadc093b401cf55980f7f89be43b"),
    ("sl.pcl.dll", "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770"),
    ("sl.reflex.dll", "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122"),
];

/// 64 hex digits (either case) as 32 bytes; `None` for anything else. The one parser for the
/// listed hashes here, in [`security`] and in the game's preflight.
pub fn parse_sha256(hex: &str) -> Option<[u8; 32]> {
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if pairs.len() != 32 || !rest.is_empty() {
        return None;
    }
    let mut out = [0u8; 32];
    for (byte, [high, low]) in out.iter_mut().zip(pairs) {
        let high = char::from(*high).to_digit(16)?;
        let low = char::from(*low).to_digit(16)?;
        *byte = (high * 16 + low) as u8;
    }
    Some(out)
}

/// `path` opened for reading, sharing read access only on Windows: no one can write, delete or
/// rename the file while the handle is open (std's default shares all three; `share_mode`
/// replaces it) [documented: Microsoft Learn, "CreateFileW function (fileapi.h)", dwShareMode].
/// With `FILE_FLAG_OPEN_REPARSE_POINT`, a link is opened as itself, not followed ("normal reparse
/// point processing will not occur"; same page, dwFlagsAndAttributes); a link then holds no
/// file's bytes to hash or verify.
pub fn open_shared_read(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
        options.share_mode(FILE_SHARE_READ);
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(path)
}

/// Where the folder came from, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderSource {
    /// `NVF_DLSS_DIR`.
    EnvDir,
    /// `<program folder>\dlss`.
    BesideProgram,
    /// The `dlss` folder of the other channel's install (#8793): the stable install's, seen from
    /// the nightly in its `nightly` folder, or the nightly's, seen from the stable install.
    OtherChannel,
}

/// The nightly install's folder inside the stable install [documented:
/// docs/design/nightly-channel.md §5; the launcher's `channel::NIGHTLY_DIR`].
pub const NIGHTLY_DIR: &str = "nightly";

/// The game program's file name, by which a folder is known as an install.
fn game_program() -> String {
    format!("nvforever{}", std::env::consts::EXE_SUFFIX)
}

/// Whether `folder` holds the four upscaling files ([`FILES`]) as files: what the loader looks
/// for first (the game's `dlss::missing_files`); its own checks still decide.
pub fn holds_upscaling_files(folder: &Path) -> bool {
    FILES.iter().all(|name| folder.join(name).is_file())
}

/// The other channel's install, seen from the program folder `exe_dir` (#8793): the folder
/// above when `exe_dir` is named [`NIGHTLY_DIR`] (the nightly as the launcher installs it,
/// inside the stable install), else `exe_dir`'s own [`NIGHTLY_DIR`] folder; either only when it
/// holds the game program. A nightly unpacked by hand elsewhere has none, as in the launcher's
/// `channel::stable_dir`.
pub fn other_install(exe_dir: &Path) -> Option<PathBuf> {
    let other = if exe_dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case(NIGHTLY_DIR)) {
        exe_dir.parent()?.to_path_buf()
    } else {
        exe_dir.join(NIGHTLY_DIR)
    };
    other.join(game_program()).is_file().then_some(other)
}

/// The folder: `NVF_DLSS_DIR` when set (it must be absolute: Streamline wants absolute plugin
/// paths [documented: `sl_core_types.h:565`] and the signature check a full path
/// [documented: `sl_security.h:328-330`]), else `dlss` beside the program (`exe_dir`, the
/// folder of `nvforever.exe`; the launcher sits beside it in a release).
///
/// #8793: the stable and nightly installs share `NVForever.ini`, so a DLSS choice made in one
/// is asked for in the other. When the folder beside the program lacks the four upscaling
/// files and the other channel's install ([`other_install`]) has them in its `dlss` folder,
/// that folder is the one: both channels then use one set of files, downloaded once, and a
/// download that adds the frame generation files adds them there for both. Nothing is copied.
/// The loader checks that folder exactly as it checks its own (preflight, signatures).
pub fn resolve_folder(dir_var: Option<&std::ffi::OsStr>, exe_dir: Option<&Path>) -> Result<(PathBuf, FolderSource), String> {
    match dir_var.filter(|v| !v.is_empty()) {
        Some(v) => {
            let path = PathBuf::from(v);
            if path.is_absolute() {
                Ok((path, FolderSource::EnvDir))
            } else {
                Err(format!("{ENV_DIR}={} is not an absolute path", path.display()))
            }
        }
        None => {
            let dir = exe_dir.ok_or_else(|| "the program's own folder is unknown".to_string())?;
            let own = dir.join(FOLDER_NAME);
            if !holds_upscaling_files(&own) {
                if let Some(shared) = other_install(dir).map(|o| o.join(FOLDER_NAME)).filter(|f| holds_upscaling_files(f)) {
                    return Ok((shared, FolderSource::OtherChannel));
                }
            }
            Ok((own, FolderSource::BesideProgram))
        }
    }
}

/// Remove Nightly (the launcher, docs/design/nightly-channel.md §5) deletes the nightly
/// install; when its `dlss` folder holds the four upscaling files and the stable install has
/// no `dlss` folder, it is moved into the stable install first, so the files the stable game
/// may have been using through [`resolve_folder`] stay (#8793). Returns whether it moved them.
/// A rename within one folder tree, through the same write guard as the download.
pub fn keep_before_removing_nightly(stable: &Path) -> std::io::Result<bool> {
    let (from, to) = (stable.join(NIGHTLY_DIR).join(FOLDER_NAME), stable.join(FOLDER_NAME));
    if to.symlink_metadata().is_ok() || !holds_upscaling_files(&from) {
        return Ok(false);
    }
    fnv_install::guard_write(&to, None).map_err(std::io::Error::other)?;
    std::fs::rename(&from, &to)?;
    Ok(true)
}

/// The DLSS folder made, through the same write guard as the download (never inside the game
/// folder or the original game's user folder).
pub fn create_dlss_folder(folder: &Path) -> std::io::Result<()> {
    fnv_install::guard_write(folder, None).map_err(std::io::Error::other)?;
    std::fs::create_dir_all(folder)
}

/// Whether process `pid` is still running and is one of NVForever's programs (its image name
/// starts with `nvforever`: the game or the launcher), so a staging folder of a download still
/// going is never removed.
#[cfg(windows)]
pub fn still_running(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the handle is checked before use and closed once; the buffers outlive the calls.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let alive = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        let name = String::from_utf16_lossy(&buf[..len as usize]);
        alive && named && Path::new(&name).file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().starts_with("nvforever"))
    }
}

#[cfg(not(windows))]
pub fn still_running(_pid: u32) -> bool {
    false
}

/// The two Windows helpers [`security`] takes from Streamline's header translation (the game
/// keeps its own copy in `dlss/ffi.rs` for the loader).
#[cfg(windows)]
pub(crate) mod win_ffi {
    use std::ffi::{CStr, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;

    /// `s` as a NUL-terminated UTF-16 string for Windows.
    pub fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// `name`'s address in `module` as the function pointer type `T`.
    ///
    /// # Safety
    /// `module` is a loaded module and `T` is the function pointer type of `name`'s real signature.
    pub unsafe fn get_proc<T: Copy>(module: HMODULE, name: &CStr) -> Option<T> {
        const { assert!(size_of::<T>() == size_of::<usize>()) };
        // SAFETY: a loaded module and a NUL-terminated name.
        let found = unsafe { GetProcAddress(module, name.as_ptr().cast()) }?;
        // SAFETY: the caller names the export's signature; both are plain function pointers.
        Some(unsafe { std::mem::transmute_copy::<unsafe extern "system" fn() -> isize, T>(&found) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn the_folder_is_the_variables_or_beside_the_program() {
        let exe = std::env::temp_dir().join("nvf-dlss-files-exe");
        assert_eq!(resolve_folder(None, Some(&exe)), Ok((exe.join("dlss"), FolderSource::BesideProgram)));
        assert_eq!(resolve_folder(Some(OsStr::new("")), Some(&exe)), Ok((exe.join("dlss"), FolderSource::BesideProgram)), "empty counts as unset");
        let elsewhere = std::env::temp_dir().join("elsewhere-dlss");
        assert_eq!(resolve_folder(Some(elsewhere.as_os_str()), Some(&exe)), Ok((elsewhere.clone(), FolderSource::EnvDir)));
        assert_eq!(resolve_folder(Some(elsewhere.as_os_str()), None), Ok((elsewhere, FolderSource::EnvDir)));
        assert!(resolve_folder(Some(OsStr::new("relative\\dlss")), Some(&exe)).unwrap_err().contains("not an absolute path"));
        assert!(resolve_folder(None, None).is_err());
    }

    /// A made-up install: the game program and, when `files`, a `dlss` folder with the four
    /// upscaling files (empty stand-ins, no NVIDIA file).
    fn install(dir: &Path, files: bool) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(game_program()), b"").unwrap();
        if files {
            std::fs::create_dir_all(dir.join(FOLDER_NAME)).unwrap();
            for f in FILES {
                std::fs::write(dir.join(FOLDER_NAME).join(f), b"stand-in").unwrap();
            }
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-dlss-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// #8793: one set of files serves both channels' installs, whichever holds it.
    #[test]
    fn a_channel_without_the_files_uses_the_other_channels() {
        let d = scratch("channels");
        let (stable, nightly) = (d.join("NVForever"), d.join("NVForever").join(NIGHTLY_DIR));
        let beside = |dir: &Path| resolve_folder(None, Some(dir));
        // Files in the stable install only: the nightly uses them.
        install(&stable, true);
        install(&nightly, false);
        assert_eq!(other_install(&nightly).as_deref(), Some(stable.as_path()));
        assert_eq!(other_install(&stable).as_deref(), Some(nightly.as_path()));
        assert_eq!(beside(&nightly), Ok((stable.join("dlss"), FolderSource::OtherChannel)));
        assert_eq!(beside(&stable), Ok((stable.join("dlss"), FolderSource::BesideProgram)));
        // An empty or partial folder of its own does not hide the other's full one.
        std::fs::create_dir_all(nightly.join("dlss")).unwrap();
        std::fs::write(nightly.join("dlss").join(FILES[0]), b"stand-in").unwrap();
        assert_eq!(beside(&nightly), Ok((stable.join("dlss"), FolderSource::OtherChannel)));
        // Its own four files win.
        install(&nightly, true);
        assert_eq!(beside(&nightly), Ok((nightly.join("dlss"), FolderSource::BesideProgram)));
        // Files in the nightly only: the stable install uses them.
        std::fs::remove_dir_all(stable.join("dlss")).unwrap();
        assert_eq!(beside(&stable), Ok((nightly.join("dlss"), FolderSource::OtherChannel)));
        // Neither has them: its own folder, which the download fills and the reason names.
        std::fs::remove_dir_all(nightly.join("dlss")).unwrap();
        assert_eq!(beside(&nightly), Ok((nightly.join("dlss"), FolderSource::BesideProgram)));
        assert_eq!(beside(&stable), Ok((stable.join("dlss"), FolderSource::BesideProgram)));
        // NVF_DLSS_DIR still wins over both.
        install(&stable, true);
        let env = d.join("mine");
        assert_eq!(resolve_folder(Some(env.as_os_str()), Some(&nightly)), Ok((env, FolderSource::EnvDir)));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Only an install counts: a folder named `nightly` with no game in the folder above (a
    /// nightly unpacked by hand), or a `nightly` folder that holds no game, is not looked in.
    #[test]
    fn only_another_install_is_looked_in() {
        let d = scratch("not-installs");
        let unpacked = d.join("Downloads").join(NIGHTLY_DIR);
        install(&unpacked, false);
        std::fs::create_dir_all(d.join("Downloads").join("dlss")).unwrap();
        for f in FILES {
            std::fs::write(d.join("Downloads").join("dlss").join(f), b"stand-in").unwrap();
        }
        assert_eq!(other_install(&unpacked), None, "no game above");
        assert_eq!(resolve_folder(None, Some(&unpacked)), Ok((unpacked.join("dlss"), FolderSource::BesideProgram)));
        let stable = d.join("NVForever");
        install(&stable, false);
        install(&stable.join(NIGHTLY_DIR), true);
        std::fs::remove_file(stable.join(NIGHTLY_DIR).join(game_program())).unwrap();
        assert_eq!(other_install(&stable), None, "a nightly folder without the game");
        assert_eq!(resolve_folder(None, Some(&stable)), Ok((stable.join("dlss"), FolderSource::BesideProgram)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn removing_nightly_keeps_its_files_for_stable() {
        let d = scratch("remove");
        let stable = d.join("NVForever");
        install(&stable, false);
        install(&stable.join(NIGHTLY_DIR), true);
        assert!(keep_before_removing_nightly(&stable).unwrap());
        assert!(holds_upscaling_files(&stable.join("dlss")));
        assert!(!stable.join(NIGHTLY_DIR).join("dlss").exists());
        // Stable has a dlss folder of its own (even an empty one): left as it is.
        install(&stable.join(NIGHTLY_DIR), true);
        assert!(!keep_before_removing_nightly(&stable).unwrap());
        assert!(holds_upscaling_files(&stable.join(NIGHTLY_DIR).join("dlss")));
        std::fs::remove_dir_all(stable.join("dlss")).unwrap();
        std::fs::create_dir_all(stable.join("dlss")).unwrap();
        assert!(!keep_before_removing_nightly(&stable).unwrap(), "an empty folder of the player's stays");
        // The nightly without the files: nothing to keep.
        std::fs::remove_dir_all(stable.join("dlss")).unwrap();
        std::fs::remove_dir_all(stable.join(NIGHTLY_DIR).join("dlss")).unwrap();
        assert!(!keep_before_removing_nightly(&stable).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hashes_parse_strictly() {
        assert_eq!(parse_sha256(&"ab".repeat(32)), Some([0xab; 32]));
        assert_eq!(parse_sha256(&"AB".repeat(32)), Some([0xab; 32]));
        assert_eq!(parse_sha256("ab"), None);
        assert_eq!(parse_sha256(&"zz".repeat(32)), None);
        for (_, h) in RELEASE_DLLS {
            assert!(parse_sha256(h).is_some(), "{h}");
        }
    }

    #[test]
    fn the_licence_is_nvidias() {
        assert!(LICENCE.starts_with("NVIDIA RTX SDKs LICENSE"));
    }
}
