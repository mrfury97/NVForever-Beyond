//! What `nvse_jip_ccc` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use std::collections::HashMap;

/// Session state for JIP Companions Command & Control (`CCC*`) functions. Not saved.
#[derive(Debug, Default)]
pub struct CccState {
    /// Lowercase companion display name -> avatar texture stem (loaded from
    /// `config/ccc_avatars.ini` by `CCCOnLoad` or lazily on cold save load).
    pub avatars: HashMap<String, String>,
    /// Whether `config/ccc_avatars.ini` has been loaded in this session.
    pub avatars_loaded: bool,
}
