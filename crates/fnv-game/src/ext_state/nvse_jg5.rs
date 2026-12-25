//! What `nvse_jg5` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::camera_paths::CameraShotDef;
use fnv_sim::FormId;
use std::collections::HashMap;

/// One alternate texture of a model (MODS, MO2S, MO3S, MO4S) [documented: schema
/// common.json AlternateTexture; docs/spec-notes/texture-swaps.md]: the shape's name, the
/// texture set put on it and the shape's 3D index.
#[derive(Debug, Clone, PartialEq)]
pub struct AltTexture {
    pub shape: String,
    pub texture_set: FormId,
    pub index: i32,
}

/// The session's changes of this batch.
#[derive(Debug, Default)]
pub struct Jg5State {
    /// A model's alternate textures a script changed, a whole copy of the record's, by
    /// form and subrecord (read through [`alt_textures`]).
    pub alt_textures: HashMap<(FormId, [u8; 4]), Vec<AltTexture>>,
    /// SetRegionMapName's map blocks: the name and the header's priority (read through
    /// [`region_map`]).
    pub region_maps: HashMap<FormId, (String, u8)>,
    /// The camera shots a script changed, whole copies of the record's (read through
    /// [`camera_shot`]).
    pub camera_shots: HashMap<FormId, CameraShotDef>,
    /// SetCameraShotTraitNumeric's codes for traits 0-2 as given, kept even when outside
    /// the field's table [observed: jg5, trait 1 set to 7 reads 7].
    pub shot_codes: HashMap<(FormId, i64), i64>,
}
