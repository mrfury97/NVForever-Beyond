//! The Graphics row Texture size (#3780): Full, Half or Quarter. Half and Quarter leave the
//! largest one or two mip levels of each world texture out as it loads
//! (`nvf_assets::texture::set_mip_skip`), so the texture takes about a quarter or a sixteenth
//! of the video memory. [design: the row and its three sizes are our own; the original's
//! `iTexMipMapSkip` is not read]
//!
//! **The run's size is fixed at the start** ([`wanted`]): the test aid `NVF_TEXTURE_SIZE`
//! (`Full`, `Half`, `Quarter`, or `0`, `1`, `2`) when set, else the row's saved value in
//! `NVForever.ini`, else Full. Textures are cut as they load and the cache keeps them, so a
//! change in the page would leave a mix of sizes: the row keeps the next start's choice
//! ([`TextureSizeRow`]), as Occlusion culling does.
//!
//! What keeps every level: interface pictures and fonts (laid out by the file's size; the
//! cache's textures in an `interface` folder too, nvf-assets texture.rs `keeps_full_size`),
//! cube maps, textures of 64 texels or fewer a side and those of three levels or fewer. A
//! block-compressed texture leaves out only levels that keep its largest one on the 4-texel
//! grid (`skip_levels`). Distant (LOD) textures read from files are cut like world textures.

use bevy::prelude::*;
use std::sync::OnceLock;

/// The settings key of the Texture size row.
pub const KEY: &str = "texture-size";

/// The row's label.
pub const LABEL: &str = "Texture size";

/// The row's note (at most 200 characters, settings-page.md §0 rule 7).
pub const NOTE: &str = "Half or Quarter: world textures load smaller and use less video memory. Menus keep full size. Takes effect at the next start.";

/// The test aid that overrides the saved row for a run (a choice's name, or `0`, `1`, `2`).
pub const ENV: &str = "NVF_TEXTURE_SIZE";

/// The choices; a choice's place is the number of mip levels left out.
pub const CHOICES: [&str; 3] = ["Full", "Half", "Quarter"];

/// The run's size (module notes), decided once: the mip levels left out.
static RUN: OnceLock<u8> = OnceLock::new();

fn names() -> Vec<String> {
    CHOICES.map(String::from).to_vec()
}

/// A choice's place from its name (any case) or its number.
fn parse(text: &str) -> Option<u8> {
    nvf_play::settings::choice_of(text, &names(), |v| v.round().clamp(0.0, 2.0) as usize).map(|i| i as u8)
}

/// [`wanted`]'s rule: the test aid first, then the saved row, then the platform default
/// (`Half` on Android to cut RGBA8 texture memory 4× under unified RAM, `Full` on Desktop)
/// [design, #7981].
fn decide_for(aid: Option<&str>, stored: Option<u8>, is_android: bool) -> u8 {
    aid.and_then(parse).or(stored).unwrap_or(u8::from(is_android))
}

fn decide(aid: Option<&str>, stored: Option<u8>) -> u8 {
    decide_for(aid, stored, cfg!(target_os = "android"))
}

/// How many mip levels this run's world textures leave out: the test aid when set, else the
/// saved row (only for a `--play` run, `read_ini`, as for Occlusion culling), else none.
/// Decided at the first call.
pub fn wanted(read_ini: bool) -> u8 {
    *RUN.get_or_init(|| {
        let stored = if read_ini { crate::settings::stored_at_start(KEY).and_then(|v| parse(&v)) } else { None };
        decide(std::env::var(ENV).ok().as_deref(), stored)
    })
}

/// The start's log line for a size.
pub fn describe(skip: u8) -> &'static str {
    match skip {
        0 => "Full",
        1 => "Half (largest mip level left out)",
        _ => "Quarter (two largest mip levels left out)",
    }
}

/// The row's value: the next start's choice (module notes).
#[derive(Resource, Default)]
pub struct TextureSizeRow(pub u8);

fn chosen(w: &World) -> String {
    CHOICES[usize::from(w.resource::<TextureSizeRow>().0.min(2))].to_string()
}

fn take(w: &mut World, text: &str) -> bool {
    let Some(skip) = parse(text) else { return false };
    w.resource_mut::<TextureSizeRow>().0 = skip;
    true
}

/// Registers the Texture size row (Graphics › Detail and Distance; nvf-settings-layout places
/// it). Its value before the INI is read is the default (Full, or the test aid's): what
/// Defaults puts back. The INI's saved value replaces it at PostStartup.
pub fn add_row(app: &mut App, group: &'static str) {
    app.insert_resource(TextureSizeRow(decide(std::env::var(ENV).ok().as_deref(), None)));
    nvf_play::settings::add_choice_list(
        app,
        nvf_play::settings::Setting { key: KEY, group, label: LABEL, note: NOTE, switches: "", get: |_| false, set: |_, _| {}, slider: None },
        nvf_play::settings::ChoiceList { names: |_| names(), chosen, pick: take, save: chosen, load: take, ask_keep: false },
    );
    // Read once at the start ([`wanted`]): the row keeps the next start's choice.
    nvf_play::settings::set_applies_at_start(app, KEY);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_aid_wins_then_the_saved_row_then_full() {
        assert_eq!(decide(Some("Half"), Some(2)), 1);
        assert_eq!(decide(Some("quarter"), None), 2);
        assert_eq!(decide(Some("0"), Some(2)), 0);
        assert_eq!(decide(None, Some(1)), 1);
        assert_eq!(decide(None, None), 0, "Full by default");
        assert_eq!(decide_for(None, None, false), 0, "Desktop defaults to Full");
        assert_eq!(decide_for(None, None, true), 1, "Android defaults to Half");
        assert_eq!(decide_for(Some("Full"), None, true), 0, "aid overrides Android Half default");
        assert_eq!(decide_for(None, Some(0), true), 0, "stored INI overrides Android Half default");
        assert_eq!(decide(Some("huge"), Some(1)), 1, "an aid value that is no choice leaves the row's");
    }

    #[test]
    fn a_choice_is_read_by_name_or_number() {
        assert_eq!(parse("Full"), Some(0));
        assert_eq!(parse(" half "), Some(1));
        assert_eq!(parse("2"), Some(2));
        assert_eq!(parse("9"), Some(2), "a number past the list is its last choice");
        assert_eq!(parse("tiny"), None);
    }

    #[test]
    fn the_note_fits_and_says_when_it_applies() {
        assert!(NOTE.chars().count() <= 200, "{} characters", NOTE.chars().count());
        assert!(NOTE.ends_with("Takes effect at the next start."));
    }

    #[test]
    fn picking_in_the_page_keeps_the_choice_for_the_next_start() {
        let mut world = World::new();
        world.insert_resource(TextureSizeRow(0));
        assert!(take(&mut world, "Quarter"));
        assert_eq!(chosen(&world), "Quarter");
        assert!(!take(&mut world, "tiny"));
        assert_eq!(chosen(&world), "Quarter");
    }
}
