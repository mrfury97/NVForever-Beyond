//! Code other programs put into the game from its own folder (#6058): a DLL loaded from the
//! program folder (or a folder under it) that NVForever does not ship, such as an upscaler
//! mod's proxy `dxgi.dll` and its `OptiScaler\` folder. Such code runs inside the game, so
//! a crash in it reads like the game's; one line names it in the run log, so a report shows
//! at once what else was running. Checked every [`EVERY`] seconds, as injected code loads
//! late (OptiScaler's runtime once the renderer asks for it); each module is named once.
//!
//! NVForever's own: the program, the Streamline and DLSS files `nvf-dlss-files` lists
//! (`RELEASE_DLLS`, `FILES`, `FG_FILES`), NVIDIA's `nvngx_*.dll` (not pinned, preflight.rs)
//! and FidelityFX's Vulkan DLLs (`amd_fidelityfx_*_vk.dll`, ffx_api.rs) [design: the files
//! the release and the downloads put there]. A foreign file named as a Windows DLL that
//! games load ([`STAND_INS`]) is said to stand in for it: that is how such mods get loaded
//! [design: a proxy DLL is found in the program's folder before System32's].
//!
//! Only names under the program folder are written, never the folder itself (crash.rs,
//! Privacy). Of the code loaded from elsewhere only the known overlays are named (crash.rs
//! `KNOWN_OVERLAYS`: ReShade, RivaTuner), each once in a line of its own (#9767): a crash they
//! cause in the driver or in the game has no frame of theirs, and a report's log can be cut
//! short before its crash lines. That one is loaded does not say it draws anything.
//!
//! Log: `foreign modules: <n> loaded from the program folder that NVForever does not ship:
//! <name>[ (stands in for Windows' own)], …` and `overlay loaded in the game: <name>, in
//! <module>. <advice>`.

use bevy::prelude::*;
use std::collections::HashSet;
use std::path::Path;

/// How often the loaded modules are looked at, seconds [design: cheap, a few hundred
/// modules; late loaders show within this].
pub const EVERY: f32 = 10.0;

/// Names listed in one line at most; the rest are counted [design].
const LIST_AT_MOST: usize = 12;

/// Windows DLLs a mod puts a file of the same name beside a program to be loaded in their
/// place, lower case [design: the graphics, input, sound and system DLLs such loaders use].
const STAND_INS: &[&str] = &[
    "dxgi.dll", "d3d9.dll", "d3d10.dll", "d3d11.dll", "d3d12.dll", "dinput8.dll", "dsound.dll", "version.dll", "winmm.dll", "winhttp.dll",
    "xinput1_3.dll", "xinput1_4.dll", "opengl32.dll", "vulkan-1.dll", "dbghelp.dll", "nvngx.dll",
];

pub struct ForeignModulesPlugin;

impl Plugin for ForeignModulesPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Last, watch);
    }
}

/// Whether a module of this file name is one NVForever ships (module notes).
pub fn ours(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let listed = nvf_dlss_files::RELEASE_DLLS.iter().map(|(f, _)| *f).chain(nvf_dlss_files::FILES).chain(nvf_dlss_files::FG_FILES).any(|f| f.eq_ignore_ascii_case(&n));
    listed
        || n == "nvforever.exe"
        || n == "nvf-viewer.exe"
        || n.starts_with("nvngx_")
        || n.eq_ignore_ascii_case(nvf_dlss_files::ffx::LOADER_NAME)
        || (n.starts_with("amd_fidelityfx_") && n.ends_with("_vk.dll"))
}

/// `path` as a path under `dir` (case ignored, `\` between parts), when it is one.
pub fn under(dir: &Path, path: &Path) -> Option<String> {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
    let (d, p) = (norm(dir), path.to_string_lossy().replace('/', "\\"));
    let rest = p.get(d.len()..)?;
    (p.to_ascii_lowercase().starts_with(&d) && rest.starts_with('\\')).then(|| rest.trim_start_matches('\\').to_string())
}

/// The foreign modules among `paths` (module notes), as written in the line: each one's
/// path under `dir`, with a note when it stands in for a Windows DLL.
pub fn foreign(dir: &Path, paths: &[std::path::PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|p| under(dir, p))
        .filter(|rel| !ours(rel.rsplit('\\').next().unwrap_or(rel)))
        .map(|rel| {
            let stands_in = !rel.contains('\\') && STAND_INS.iter().any(|s| s.eq_ignore_ascii_case(&rel));
            if stands_in { format!("{rel} (stands in for Windows' own)") } else { rel }
        })
        .collect()
}

/// Whether this run has written a `foreign modules` line (the native crash lines point at
/// it only then, crash.rs, #9503).
static WRITTEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a `foreign modules` line is in this run's log.
pub fn line_written() -> bool {
    WRITTEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// The run log's line for newly seen foreign modules.
pub fn line(names: &[String]) -> String {
    let shown = names.iter().take(LIST_AT_MOST).cloned().collect::<Vec<_>>().join(", ");
    let more = names.len().saturating_sub(LIST_AT_MOST);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("foreign modules: {} loaded from the program folder that NVForever does not ship: {shown}{more}", names.len())
}

/// The run log's lines for the known overlays among `paths` not in `seen` yet (by module).
fn overlay_lines(paths: &[std::path::PathBuf], seen: &mut HashSet<&'static str>) -> Vec<String> {
    paths
        .iter()
        .filter_map(|p| crate::crash::overlay_of(&p.to_string_lossy()))
        .filter(|o| seen.insert(o.module))
        .map(|o| format!("overlay loaded in the game: {}, in {}. {}", o.name, o.module, o.advice))
        .collect()
}

fn watch(time: Res<Time<Real>>, mut next: Local<f32>, mut seen: Local<HashSet<String>>, mut overlays: Local<HashSet<&'static str>>) {
    let now = time.elapsed_secs();
    if now < *next {
        return;
    }
    *next = now + EVERY;
    let loaded = loaded();
    for l in overlay_lines(&loaded, &mut overlays) {
        info!("{l}");
    }
    let Some(dir) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf())) else { return };
    let new: Vec<String> = foreign(&dir, &loaded).into_iter().filter(|n| seen.insert(n.clone())).collect();
    if !new.is_empty() {
        warn!("{}", line(&new));
        WRITTEN.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The paths of the modules loaded in this process.
#[cfg(windows)]
fn loaded() -> Vec<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows_sys::Win32::System::ProcessStatus::K32EnumProcessModules;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut modules: Vec<HMODULE> = vec![std::ptr::null_mut(); 1024];
    let mut needed = 0u32;
    let size = (modules.len() * std::mem::size_of::<HMODULE>()) as u32;
    // SAFETY: the buffer holds `size` bytes of handles; `needed` is written.
    if unsafe { K32EnumProcessModules(GetCurrentProcess(), modules.as_mut_ptr(), size, &mut needed) } == 0 {
        return Vec::new();
    }
    modules.truncate((needed as usize / std::mem::size_of::<HMODULE>()).min(modules.len()));
    let mut name = [0u16; 1024];
    modules
        .into_iter()
        .filter_map(|m| {
            // SAFETY: `name` holds its length in UTF-16 units, the size passed.
            let len = unsafe { GetModuleFileNameW(m, name.as_mut_ptr(), name.len() as u32) } as usize;
            (len > 0).then(|| std::ffi::OsString::from_wide(&name[..len.min(name.len())]).into())
        })
        .collect()
}

#[cfg(not(windows))]
fn loaded() -> Vec<std::path::PathBuf> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_files_nvforever_ships_are_its_own() {
        for n in ["nvforever.exe", "sl.interposer.dll", "SL.COMMON.DLL", "NvLowLatencyVk.dll", "nvngx_dlss.dll", "nvngx_dlssg.dll", "amd_fidelityfx_loader_vk.dll", "amd_fidelityfx_upscaler_vk.dll"] {
            assert!(ours(n), "{n}");
        }
        for n in ["dxgi.dll", "MochizukiNrRuntime.dll", "amd_fidelityfx_upscaler_dx12.dll", "libxess.dll"] {
            assert!(!ours(n), "{n}");
        }
    }

    #[test]
    fn the_optiscaler_install_of_6058_is_named_and_nothing_outside_the_folder() {
        let dir = PathBuf::from(r"C:\Games\NVForever");
        let paths: Vec<PathBuf> = [
            r"C:\Games\NVForever\nvforever.exe",
            r"C:\Games\NVForever\dlss\sl.interposer.dll",
            r"C:\Games\NVForever\dxgi.dll",
            r"C:\Windows\System32\dxgi.dll",
            r"c:\games\nvforever\OptiScaler\libxess.dll",
            r"C:\Games\NVForever\OptiScaler\amd_fidelityfx_upscaler_dx12.dll",
            r"C:\Games\NVForever\MochizukiNrRuntime.dll",
            r"C:\Games\NVForever2\other.dll",
            r"C:\Program Files\RivaTuner Statistics Server\RTSSHooks64.dll",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(
            foreign(&dir, &paths),
            ["dxgi.dll (stands in for Windows' own)", r"OptiScaler\libxess.dll", r"OptiScaler\amd_fidelityfx_upscaler_dx12.dll", "MochizukiNrRuntime.dll"]
        );
        // A file of a Windows DLL's name in a folder under it stands in for nothing.
        assert_eq!(foreign(&dir, &[PathBuf::from(r"C:\Games\NVForever\mods\dxgi.dll")]), [r"mods\dxgi.dll"]);
    }

    #[test]
    fn a_known_overlay_is_named_once_without_its_folder() {
        let paths: Vec<PathBuf> = [r"C:\Windows\System32\dxgi.dll", r"C:\ProgramData\ReShade\ReShade64.dll", r"C:\Users\name\RTSS\RTSSHooks64.dll"].iter().map(PathBuf::from).collect();
        let mut seen = HashSet::new();
        let lines = overlay_lines(&paths, &mut seen);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("overlay loaded in the game: ReShade, in reshade64.dll. NVForever does not support ReShade"), "{lines:?}");
        assert!(lines[1].contains("RivaTuner Statistics Server"), "{lines:?}");
        assert!(lines.iter().all(|l| !l.contains("Users") && !l.contains("ProgramData")), "{lines:?}");
        assert!(overlay_lines(&paths, &mut seen).is_empty(), "each once");
    }

    #[test]
    fn a_long_list_is_cut_and_counted() {
        let names: Vec<String> = (0..15).map(|i| format!("m{i}.dll")).collect();
        let l = line(&names);
        assert!(l.starts_with("foreign modules: 15 loaded from the program folder") && l.ends_with("m11.dll and 3 more"), "{l}");
    }
}
