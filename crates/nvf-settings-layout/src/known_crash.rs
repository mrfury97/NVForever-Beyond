//! The ray-traced rows' known-crash rule (#8069, #8156) as the launcher can see it (#8367). The
//! game refuses the bounce light and what needs it on an AMD integrated adapter driven by AMD's
//! own Windows driver (`engine/nvforever/src/rtgi_volume/admit.rs` `driver_rule`) unless the
//! player's [`KEY`] is on, and greys the four [`ROWS`] with its reason. The launcher shows the
//! same rows from the game's menu file, which carries each row's registered note, not the one the
//! game sets at run time, so it says where the rule may apply ([`hint_applies`], [`HINT`]).
//!
//! The launcher lists the PC's cards by name and PCI vendor and device IDs, not whether a card
//! is integrated [design, #8367]: so the hint is a condition ("on AMD integrated graphics"), and it
//! also shows for a discrete AMD card that is the only card, where the game does not apply the
//! rule. The rows are not greyed.
//!
//! Blend meshes into ground has a rule of its own, with the same key: [`mesh_blend`] (#8607).

pub mod mesh_blend;

use crate::gpu::{self, Choice, Gpu};

/// The player's key that admits a named adapter anyway, at their own risk, from the next start
/// (`[Settings]` in NVForever.ini).
pub const KEY: &str = "rt-ignore-known-crash";

/// The four rows the rule refuses: Ray-traced bounce light, its outdoors row, its look and
/// Ray-traced lamp shadows (the game's `rt_settings.rs` keys, which are these).
pub const ROWS: [&str; 4] = ["rt-bounce-light", "rt-bounce-light-outdoors", "rt-bounce-look", "rt-lamp-shadows"];

/// AMD's PCI vendor ID (the game's rule compares wgpu's adapter vendor with it).
pub const AMD: u32 = 0x1002;

/// The line under each of [`ROWS`] where [`hint_applies`] (our words; `{key}` is [`KEY`]).
pub const HINT: &str = "On AMD integrated graphics under Windows the game keeps this off for a known crash. At your own risk, {key}=1 under [Settings] in NVForever.ini allows it.";

/// [`HINT`] with the key's name in it.
pub fn hint() -> String {
    HINT.replace("{key}", KEY)
}

/// Whether the launcher shows [`HINT`] on the rows: a Windows build (`windows`) not under Wine or
/// Proton (`wine`), the player's [`KEY`] not on (`key_on`), and the card the game will use is
/// AMD's: the one chosen on the GPU row (`choice`, as `gpu=` keeps it) when it is among `gpus`;
/// under Auto, or a chosen card not found (the game then starts on Auto), only when every listed
/// card is AMD's, since the renderer's own pick among cards of several makers is not known here.
pub fn hint_applies(windows: bool, wine: bool, key_on: bool, gpus: &[Gpu], choice: &str) -> bool {
    if !windows || wine || key_on {
        return false;
    }
    let list = gpu::choices(gpus);
    let all_amd = !list.is_empty() && list.iter().all(|g| g.vendor == AMD);
    match gpu::find(&Choice::parse(choice), &list) {
        Some(i) => list[i].vendor == AMD,
        None => all_amd,
    }
}

/// The line the launcher shows under row `key`, or none: [`hint`] on the ray-traced [`ROWS`],
/// [`mesh_blend::hint`] on Blend meshes into ground, each where its own rule may apply.
pub fn hint_for(key: &str, windows: bool, wine: bool, key_on: bool, gpus: &[Gpu], choice: &str) -> Option<String> {
    if ROWS.contains(&key) {
        return hint_applies(windows, wine, key_on, gpus, choice).then(hint);
    }
    (key == mesh_blend::ROW && mesh_blend::hint_applies(windows, wine, key_on, gpus, choice)).then(mesh_blend::hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn radeon() -> Gpu {
        Gpu::new("AMD Radeon(TM) 780M", AMD, 0x15bf)
    }
    fn rtx() -> Gpu {
        Gpu::new("NVIDIA GeForce RTX 4060 Laptop GPU", 0x10de, 0x28a0)
    }

    #[test]
    fn the_hint_shows_where_the_rule_may_apply() {
        // The issue's laptop: one AMD card, Windows, no Wine, no key: under Auto and chosen.
        assert!(hint_applies(true, false, false, &[radeon()], "Auto"));
        assert!(hint_applies(true, false, false, &[radeon()], ""));
        assert!(hint_applies(true, false, false, &[radeon(), rtx()], &radeon().stored()));
        // A chosen card not found: the game starts on Auto, every listed card AMD's.
        assert!(hint_applies(true, false, false, &[radeon()], &rtx().stored()));
    }

    #[test]
    fn no_hint_elsewhere() {
        // Another maker's card chosen, or beside the AMD one under Auto.
        assert!(!hint_applies(true, false, false, &[radeon(), rtx()], &rtx().stored()));
        assert!(!hint_applies(true, false, false, &[radeon(), rtx()], "Auto"));
        assert!(!hint_applies(true, false, false, &[rtx()], "Auto"));
        // Under Wine or Proton, on another build, or with the key on.
        assert!(!hint_applies(true, true, false, &[radeon()], "Auto"));
        assert!(!hint_applies(false, false, false, &[radeon()], "Auto"));
        assert!(!hint_applies(true, false, true, &[radeon()], "Auto"));
        // No card listed: nothing known.
        assert!(!hint_applies(true, false, false, &[], "Auto"));
    }

    /// The four rows are rows of the page (the launcher shows them from the same table).
    #[test]
    fn the_rows_are_on_the_page() {
        for key in ROWS {
            assert!(crate::SECTIONS.iter().any(|s| s.keys.contains(&key)), "{key} is not in SECTIONS");
        }
    }

    /// Each row has its own rule's line: a card the ray-traced rule alone may name (an RX 6600, which
    /// the launcher cannot tell from integrated graphics) has none on the blend's row.
    #[test]
    fn each_row_has_its_own_rules_line() {
        let on = |key: &str, gpu: Gpu| hint_for(key, true, false, false, &[gpu], "Auto");
        for key in ROWS {
            assert_eq!(on(key, radeon()), Some(hint()));
        }
        assert_eq!(on(mesh_blend::ROW, radeon()), Some(mesh_blend::hint()));
        assert_eq!(on(mesh_blend::ROW, Gpu::new("AMD Radeon RX 6600", AMD, 0x73ff)), None);
        assert_eq!(on(mesh_blend::ROW, rtx()), None);
        assert_eq!(on("terrain-parallax", radeon()), None, "no other row");
    }

    #[test]
    fn the_hint_names_the_key() {
        assert!(hint().contains("rt-ignore-known-crash=1") && !hint().contains('{'));
    }
}
