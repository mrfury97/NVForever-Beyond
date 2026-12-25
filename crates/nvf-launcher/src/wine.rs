//! Whether the launcher (a Windows build) runs under Wine or Proton, for the ray-traced rows'
//! known-crash hint (#8367): under Wine the game's rule does not apply (the driver beneath is
//! Linux's), as the game decides by the same test (`engine/nvforever/src/wine.rs`).
//!
//! Wine's `ntdll.dll` exports `wine_get_version`, which Windows' does not [documented: WineHQ
//! Developer FAQ, "How can I detect Wine?"]. Proton is Wine underneath, so it answers the same.

/// Whether this Windows build runs under Wine or Proton; `false` on Windows itself and on
/// every other build.
#[cfg(windows)]
#[allow(unsafe_code)] // Win32 calls; the lint denies it elsewhere (Cargo.toml).
pub fn under_wine() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<u16> = "ntdll.dll".encode_utf16().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated wide string; ntdll is loaded in every Windows process, and the
    // handle is not freed (GetModuleHandleW takes no reference).
    let ntdll = unsafe { GetModuleHandleW(name.as_ptr()) };
    if ntdll.is_null() {
        return false;
    }
    // SAFETY: a valid module handle and a NUL-terminated ANSI name; only looked up, not called.
    unsafe { GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()) }.is_some()
}

#[cfg(not(windows))]
pub fn under_wine() -> bool {
    false
}
