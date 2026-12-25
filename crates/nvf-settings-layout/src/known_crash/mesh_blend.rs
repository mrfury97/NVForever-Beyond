//! The known-crash rule of Blend meshes into ground (`mesh-terrain-blend`, #8607): the cards and
//! driver versions the game refuses the row on (`engine/nvforever/src/mesh_blend_rule.rs`), and the
//! launcher's hint. One copy for both sides, as the ray-traced rows' rule (the parent module),
//! with the same player's key ([`super::KEY`]).
//!
//! **The evidence** [observed: #8607, its body and its comments of 17 and 22 Dec 2026]: with the
//! row on outdoors the graphics device was lost, on Windows under AMD's own Vulkan driver, on
//!
//! | Card | PCI device | Generation | Driver |
//! |---|---|---|---|
//! | RX 9070 XT | 7550 | RDNA4 | 26.10.44, 26.11.2 (LLPC) |
//! | RX 7900 GRE | 744c | RDNA3 | 26.11.2 (LLPC) |
//! | RX 7600 | 7480 | RDNA3 | 26.12.1 (LLPC) |
//! | Radeon 780M | 15bf or 1900 | RDNA3 | 26.11.2 (LLPC) |
//!
//! and not on an RX 6600 (RDNA2), an RX 5600 XT (RDNA1) or NVIDIA cards. The 780M lost it with
//! this row alone on, and ran clean with the reporter's other rows and this one off.
//!
//! **What the rule adds to it** [hypothesis]: that the other cards of the two generations
//! ([`DEVICES`]) and the versions between the lowest and the highest seen ([`FIRST_DRIVER`],
//! [`LAST_DRIVER`]) fail alike, and that the 26.10.44 run was LLPC too (its compiler is not
//! written in the issue).
//!
//! **Left out**, for want of evidence: a driver below or above those versions; RDNA 3.5 (Strix,
//! Krackan); and Linux, where the one loss (an RX 6800 XT, RDNA2, Mesa's RADV 26.3.2) came after
//! minutes with the blend on and other effects running, so that its link to the row is weak.

use super::AMD;
use crate::gpu::{self, Choice, Gpu};

/// The row the rule refuses.
pub const ROW: &str = "mesh-terrain-blend";

/// The PCI device IDs of the RDNA3 and RDNA4 cards [documented: the PCI ID Repository's
/// `pci.ids`, version 2026.12.20, vendor 1002, by chip name; that the chips of one line are one
/// generation: the Linux kernel's `Documentation/gpu/amdgpu/dgpu-asic-info-table.csv` and
/// `apu-asic-info-table.csv`, graphics version 11.0.x (RDNA3) and 12.0.x (RDNA4), where Strix and
/// Krackan are 11.5.x]. A card made since is not here until it is added.
pub const DEVICES: [u32; 27] = [
    // Navi 31 (RX 7900 series, Radeon Pro W7800 and W7900).
    0x7448, 0x7449, 0x744a, 0x744b, 0x744c, 0x745e,
    // Navi 32 (RX 7700 XT and 7800 XT, Radeon Pro W7700 and V710).
    0x7460, 0x7461, 0x7470, 0x747e,
    // Navi 33 (RX 7300 to 7700S, Radeon Pro W7400 to W7600).
    0x73f0, 0x7480, 0x7481, 0x7483, 0x7487, 0x7489, 0x748b, 0x7499, 0x749f,
    // Phoenix and Hawk Point (Radeon 740M, 760M and 780M).
    0x15bf, 0x15c8, 0x164f, 0x1900, 0x1901,
    // Navi 48 and Navi 44 (RX 9000 series, Radeon AI Pro R9700).
    0x7550, 0x7551, 0x7590,
];

/// A driver version as AMD writes it, `26.11.2`: compared part by part.
pub type Version = (u32, u32, u32);

/// The lowest and the highest driver version the device was lost on (the module's table): the rule
/// holds from the one to the other, both included. A later version is admitted until a loss is
/// seen on it.
pub const FIRST_DRIVER: Version = (26, 10, 44);
pub const LAST_DRIVER: Version = (26, 12, 1);

/// The line under [`ROW`] in the launcher where [`hint_applies`] (our words; the launcher does not
/// know the driver's version, so the line names the versions).
pub const HINT: &str = "On AMD RX 7000 and 9000 series cards and Radeon 700M graphics with AMD driver {first} to {last} under Windows, the game keeps this off for a known crash. At your own risk, {key}=1 under [Settings] in NVForever.ini allows it.";

/// [`HINT`] with its versions and the key's name in it.
pub fn hint() -> String {
    let text = |(a, b, c): Version| format!("{a}.{b}.{c}");
    HINT.replace("{first}", &text(FIRST_DRIVER)).replace("{last}", &text(LAST_DRIVER)).replace("{key}", super::KEY)
}

/// Whether the card is of the two generations ([`DEVICES`]), by its PCI IDs.
pub fn listed(vendor: u32, device: u32) -> bool {
    vendor == AMD && DEVICES.contains(&device)
}

/// Whether `driver_info` (the renderer's text for the driver, `26.11.2 (LLPC)` [observed: #8607])
/// names AMD's LLPC compiler and a version the rule holds for. Any other text is not named.
pub fn driver_named(driver_info: &str) -> bool {
    let Some((version, rest)) = driver_info.trim().split_once(' ') else { return false };
    rest.contains("LLPC") && version_of(version).is_some_and(|v| (FIRST_DRIVER..=LAST_DRIVER).contains(&v))
}

fn version_of(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|p| p.parse::<u32>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Whether the launcher shows [`HINT`]: as [`super::hint_applies`] (a Windows build not under Wine,
/// the player's key not on), and the card the game will use a [`listed`] one: the one chosen on
/// the GPU row; under Auto, or a chosen card not found, a listed card among AMD's alone (a listed
/// Radeon beside the processor's own graphics counts, one beside another maker's card does not,
/// since the renderer's pick is not known here).
pub fn hint_applies(windows: bool, wine: bool, key_on: bool, gpus: &[Gpu], choice: &str) -> bool {
    let list = gpu::choices(gpus);
    let is_listed = |g: &Gpu| listed(g.vendor, g.device);
    super::hint_applies(windows, wine, key_on, gpus, choice)
        && match gpu::find(&Choice::parse(choice), &list) {
            Some(i) => is_listed(&list[i]),
            None => list.iter().any(is_listed),
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, device: u32) -> Gpu {
        Gpu::new(name, AMD, device)
    }

    #[test]
    fn the_cards_of_the_evidence_are_listed_and_the_clean_ones_are_not() {
        // Lost: RX 9070 XT, RX 7900 GRE, RX 7600, Radeon 780M (Phoenix and Hawk Point).
        for device in [0x7550, 0x744c, 0x7480, 0x15bf, 0x1900] {
            assert!(listed(AMD, device), "{device:04x}");
        }
        // Clean: RX 6600 and RX 5600 XT; the RX 6800 XT's one loss was on Linux. Strix (RDNA 3.5): not seen.
        for device in [0x73ff, 0x731f, 0x73bf, 0x150e, 0] {
            assert!(!listed(AMD, device), "{device:04x}");
        }
        // The same number from another maker is another card.
        assert!(!listed(0x10de, 0x7550) && !listed(0x8086, 0x744c));
        let mut ids = DEVICES.to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), DEVICES.len(), "each once");
    }

    #[test]
    fn the_driver_is_named_from_the_first_version_seen_to_the_last() {
        for info in ["26.10.44 (LLPC)", "26.11.1 (LLPC)", "26.11.2 (LLPC)", "26.12.1 (LLPC)"] {
            assert!(driver_named(info), "{info}");
        }
        // Outside the versions seen, on each side.
        for info in ["26.10.43 (LLPC)", "26.10.1 (LLPC)", "25.30.44 (LLPC)", "26.12.2 (LLPC)", "27.1.1 (LLPC)"] {
            assert!(!driver_named(info), "{info}");
        }
        // Another compiler or driver, and texts that are no version.
        for info in ["26.11.2", "26.11.2 (another compiler)", "Mesa 26.3.2", "616.56", "26.11 (LLPC)", "26.11.2.1 (LLPC)", "x.y.z (LLPC)", "(LLPC)", "?", ""] {
            assert!(!driver_named(info), "{info}");
        }
    }

    #[test]
    fn the_hint_shows_where_the_rule_may_apply() {
        let gre = card("AMD Radeon RX 7900 GRE", 0x744c);
        let own = card("AMD Radeon(TM) Graphics", 0x164e);
        let rx6600 = card("AMD Radeon RX 6600", 0x73ff);
        let rtx = Gpu::new("NVIDIA GeForce RTX 4060 Laptop GPU", 0x10de, 0x28a0);
        let shows = |gpus: &[Gpu], choice: &str| hint_applies(true, false, false, gpus, choice);
        assert!(shows(std::slice::from_ref(&gre), "Auto"));
        assert!(shows(&[own.clone(), gre.clone()], "Auto"), "beside the processor's own graphics");
        assert!(shows(&[rtx.clone(), gre.clone()], &gre.stored()), "chosen");
        // Another card chosen, or another maker's beside it under Auto.
        assert!(!shows(&[own.clone(), gre.clone()], &own.stored()));
        assert!(!shows(&[rtx.clone(), gre.clone()], "Auto"));
        // Cards the rule does not list.
        assert!(!shows(&[rx6600, own], "Auto") && !shows(&[rtx], "Auto") && !shows(&[], "Auto"));
        // Under Wine, another build, the key on.
        for (windows, wine, key) in [(true, true, false), (false, false, false), (true, false, true)] {
            assert!(!hint_applies(windows, wine, key, std::slice::from_ref(&gre), "Auto"));
        }
    }

    #[test]
    fn the_hint_names_the_versions_and_the_key() {
        let hint = hint();
        assert!(hint.contains("26.10.44 to 26.12.1") && hint.contains("rt-ignore-known-crash=1") && !hint.contains('{'), "{hint}");
        assert!(crate::SECTIONS.iter().any(|s| s.keys.contains(&ROW)), "a row of the page");
    }
}
