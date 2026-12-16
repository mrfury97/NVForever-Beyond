//! The Display row GPU (#6636): which graphics card the game runs on, shown only on a machine
//! with two or more to choose between, Auto by default. One copy of the rules for both sides:
//! the game (`engine/nvforever/src/gpu_choice.rs`, which asks the renderer for the GPU) and the
//! launcher (`crates/nvf-launcher/src/gpu.rs`, which lists the GPUs itself).
//!
//! **Stored** in `[Settings] gpu=`: `Auto` (or nothing), or `<vendor>:<device>:<name>`, the
//! two IDs in hexadecimal, e.g. `10de:2786:NVIDIA GeForce RTX 4070` [design, #6636: by name
//! and vendor/device ID]. A value without the two IDs is read as a name alone, so a hand-written
//! `gpu=NVIDIA GeForce RTX 4070` works too.
//!
//! **The IDs**: wgpu gives an adapter's vendor and device ID, "generally a 16-bit PCI vendor
//! [device] ID in the least significant bytes", Vulkan's `vendorID`/`deviceID` on Vulkan
//! [documented: wgpu-types 30.0.1 `adapter.rs` 148-170, `AdapterInfo::vendor`/`device`]. The
//! launcher reads the PCI IDs of the display adapters (Windows' device setup, Linux's sysfs),
//! so the two meet on the IDs even where their names for a card differ; that Vulkan's
//! `deviceID` is the PCI device ID on the cards players have is [hypothesis], which is why the
//! name is matched too ([`find`]).
//!
//! **Listed**: the GPUs that can be chosen, once per vendor/device ID pair ([`choices`]):
//! two identical cards, or one card the system shows through two drivers, are one choice (the
//! shortest name labels it), so they do not make the row appear on their own.

/// The row's key, in `[Settings]`.
pub const KEY: &str = "gpu";

/// The first choice: the renderer's own pick, as before the row existed.
pub const AUTO: &str = "Auto";

/// A GPU as the renderer or the launcher names it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Gpu {
    pub name: String,
    /// The vendor ID (0: not known).
    pub vendor: u32,
    /// The device ID (0: not known).
    pub device: u32,
}

impl Gpu {
    pub fn new(name: impl Into<String>, vendor: u32, device: u32) -> Gpu {
        Gpu { name: name.into().trim().to_string(), vendor, device }
    }

    /// Both IDs are known.
    fn has_ids(&self) -> bool {
        self.vendor != 0 && self.device != 0
    }

    fn same_ids(&self, other: &Gpu) -> bool {
        self.has_ids() && self.vendor == other.vendor && self.device == other.device
    }

    fn same_name(&self, other: &Gpu) -> bool {
        !self.name.is_empty() && self.name.eq_ignore_ascii_case(&other.name)
    }

    /// The choice that picks this GPU, as `gpu=` keeps it.
    pub fn stored(&self) -> String {
        Choice::Gpu(self.clone()).stored()
    }

    /// For the log: the name and the IDs.
    pub fn describe(&self) -> String {
        format!("{} ({:04x}:{:04x})", self.name, self.vendor, self.device)
    }
}

/// What the row holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// The renderer's own pick.
    #[default]
    Auto,
    Gpu(Gpu),
}

impl Choice {
    /// The row's INI text ([`stored`](Self::stored)): `Auto` or nothing is Auto; a value
    /// without both IDs is a name alone.
    pub fn parse(text: &str) -> Choice {
        let t = text.trim();
        if t.is_empty() || t.eq_ignore_ascii_case(AUTO) {
            return Choice::Auto;
        }
        let mut parts = t.splitn(3, ':');
        let ids = (parts.next(), parts.next(), parts.next());
        if let (Some(v), Some(d), Some(name)) = ids {
            if let (Ok(vendor), Ok(device)) = (u32::from_str_radix(v.trim(), 16), u32::from_str_radix(d.trim(), 16)) {
                return Choice::Gpu(Gpu::new(name, vendor, device));
            }
        }
        Choice::Gpu(Gpu::new(t, 0, 0))
    }

    /// As `gpu=` keeps it.
    pub fn stored(&self) -> String {
        match self {
            Choice::Auto => AUTO.to_string(),
            Choice::Gpu(g) => format!("{:04x}:{:04x}:{}", g.vendor, g.device, g.name),
        }
    }
}

/// The GPUs that can be chosen among `gpus` (in their order): one per vendor/device ID pair,
/// labelled by the shortest name among those that share it; a GPU without IDs is one choice
/// per name.
pub fn choices(gpus: &[Gpu]) -> Vec<Gpu> {
    let mut out: Vec<Gpu> = Vec::new();
    for g in gpus {
        match out.iter_mut().find(|o| o.same_ids(g) || (!g.has_ids() && !o.has_ids() && o.same_name(g))) {
            Some(o) if g.name.len() < o.name.len() && !g.name.is_empty() => o.name = g.name.clone(),
            Some(_) => {}
            None => out.push(g.clone()),
        }
    }
    out
}

/// Whether the row is shown: two or more GPUs to choose between ([`choices`]) [design, #6636:
/// "only appear when two or more GPUs are available"].
pub fn shown(gpus: &[Gpu]) -> bool {
    choices(gpus).len() >= 2
}

/// The GPU among `gpus` that `choice` picks, by index; `None` for Auto and for a GPU that is
/// not there (the caller falls back to Auto and says so). In order, the first rule that finds
/// one decides: the same IDs and name, the same IDs, the same name (any case). Among several
/// that one rule finds, the shortest name, then the first.
pub fn find(choice: &Choice, gpus: &[Gpu]) -> Option<usize> {
    let Choice::Gpu(want) = choice else { return None };
    let rules: [&dyn Fn(&Gpu) -> bool; 3] = [&|g| want.same_ids(g) && want.same_name(g), &|g| want.same_ids(g), &|g| want.same_name(g)];
    rules.iter().find_map(|rule| gpus.iter().enumerate().filter(|(_, g)| rule(g)).min_by_key(|(i, g)| (g.name.len(), *i)).map(|(i, _)| i))
}

/// The row's words for a choice among `list` (the [`choices`]): Auto, or the GPU's name. Two
/// different GPUs of the same name are told apart by their IDs.
pub fn label(gpu: &Gpu, list: &[Gpu]) -> String {
    if list.iter().any(|o| o != gpu && o.same_name(gpu)) {
        format!("{} ({:04x}:{:04x})", gpu.name, gpu.vendor, gpu.device)
    } else {
        gpu.name.clone()
    }
}

/// The row's choices in words: Auto, then each of [`choices`] by its [`label`].
pub fn labels(gpus: &[Gpu]) -> Vec<String> {
    let list = choices(gpus);
    std::iter::once(AUTO.to_string()).chain(list.iter().map(|g| label(g, &list))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rtx() -> Gpu {
        Gpu::new("NVIDIA GeForce RTX 4070", 0x10de, 0x2786)
    }
    fn igpu() -> Gpu {
        Gpu::new("Intel(R) UHD Graphics 770", 0x8086, 0x4680)
    }

    #[test]
    fn stored_text_round_trips() {
        assert_eq!(Choice::parse(""), Choice::Auto);
        assert_eq!(Choice::parse(" auto "), Choice::Auto);
        assert_eq!(Choice::Auto.stored(), "Auto");
        assert_eq!(rtx().stored(), "10de:2786:NVIDIA GeForce RTX 4070");
        assert_eq!(Choice::parse(&rtx().stored()), Choice::Gpu(rtx()));
        // A name with a colon in it keeps it.
        assert_eq!(Choice::parse("1002:744c:Card: X"), Choice::Gpu(Gpu::new("Card: X", 0x1002, 0x744c)));
        // A name alone, written by hand.
        assert_eq!(Choice::parse("NVIDIA GeForce RTX 4070"), Choice::Gpu(Gpu::new("NVIDIA GeForce RTX 4070", 0, 0)));
    }

    #[test]
    fn auto_picks_nothing() {
        assert_eq!(find(&Choice::Auto, &[igpu(), rtx()]), None);
    }

    #[test]
    fn the_same_gpu_is_found_by_ids_and_name() {
        assert_eq!(find(&Choice::Gpu(rtx()), &[igpu(), rtx()]), Some(1));
        assert_eq!(find(&Choice::Gpu(igpu()), &[igpu(), rtx()]), Some(0));
    }

    #[test]
    fn another_name_for_the_same_ids_is_found() {
        // The launcher's name for the card is not the renderer's: the IDs decide.
        let launcher = Gpu::new("NVIDIA GeForce RTX 4070 (driver name)", 0x10de, 0x2786);
        assert_eq!(find(&Choice::Gpu(launcher), &[igpu(), rtx()]), Some(1));
    }

    #[test]
    fn a_name_alone_is_found_in_any_case() {
        assert_eq!(find(&Choice::parse("nvidia geforce rtx 4070"), &[igpu(), rtx()]), Some(1));
        // Other IDs, the same name (an ID the backend reports otherwise).
        assert_eq!(find(&Choice::Gpu(Gpu::new("NVIDIA GeForce RTX 4070", 0x10de, 0x9999)), &[igpu(), rtx()]), Some(1));
    }

    #[test]
    fn a_name_is_not_found_inside_a_longer_one() {
        let ti = Gpu::new("NVIDIA GeForce RTX 4070 Ti", 0x10de, 0x2782);
        assert_eq!(find(&Choice::parse("NVIDIA GeForce RTX 4070"), &[ti.clone(), rtx()]), Some(1));
        assert_eq!(find(&Choice::Gpu(ti), &[rtx(), igpu()]), None);
    }

    #[test]
    fn a_gpu_that_is_gone_falls_back() {
        // The discrete card was taken out (or its driver is off): nothing is picked.
        assert_eq!(find(&Choice::Gpu(rtx()), &[igpu()]), None);
        assert_eq!(find(&Choice::Gpu(rtx()), &[]), None);
        // A different card of the same maker is not the chosen one.
        assert_eq!(find(&Choice::Gpu(rtx()), &[igpu(), Gpu::new("NVIDIA GeForce RTX 5080", 0x10de, 0x2c02)]), None);
    }

    #[test]
    fn of_several_with_the_same_ids_the_shortest_name_is_taken() {
        let twin = Gpu::new("Layered (NVIDIA GeForce RTX 4070)", 0x10de, 0x2786);
        let other_name = Gpu::new("RTX 4070 by another name", 0x10de, 0x2786);
        assert_eq!(find(&Choice::Gpu(other_name), &[twin.clone(), igpu(), rtx()]), Some(2));
        assert_eq!(find(&Choice::Gpu(rtx()), &[twin, rtx()]), Some(1));
    }

    #[test]
    fn the_row_shows_with_two_different_gpus() {
        assert!(!shown(&[]));
        assert!(!shown(&[rtx()]));
        assert!(shown(&[igpu(), rtx()]));
        // Two identical cards, or one seen through two drivers: one choice, no row.
        assert!(!shown(&[rtx(), rtx()]));
        assert!(!shown(&[Gpu::new("Layered (NVIDIA GeForce RTX 4070)", 0x10de, 0x2786), rtx()]));
    }

    #[test]
    fn choices_are_labelled() {
        let twin = Gpu::new("Layered (NVIDIA GeForce RTX 4070)", 0x10de, 0x2786);
        assert_eq!(choices(&[twin, igpu(), rtx()]), vec![rtx(), igpu()]);
        assert_eq!(labels(&[igpu(), rtx()]), vec!["Auto", "Intel(R) UHD Graphics 770", "NVIDIA GeForce RTX 4070"]);
        // Two different cards of one name are told apart by their IDs.
        let a = Gpu::new("Card", 0x1002, 0x1);
        let b = Gpu::new("Card", 0x1002, 0x2);
        assert_eq!(labels(&[a, b]), vec!["Auto", "Card (1002:0001)", "Card (1002:0002)"]);
    }
}
