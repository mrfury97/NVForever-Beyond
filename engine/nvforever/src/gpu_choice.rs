//! The Display row GPU (#6636): which graphics card the game runs on, for a machine with two or
//! more (an integrated GPU beside a discrete one, a laptop's switchable graphics, a workstation).
//! The stored form, the list and the matching are shared with the launcher
//! (`nvf_settings_layout::gpu`); this module reads the choice at the start, hands the renderer
//! its pick and registers the row.
//!
//! **The run's choice is fixed at the start** ([`at_start`]): the row's saved value in
//! `NVForever.ini` for a run that reads it (`--play`, a benchmark with stored settings), else
//! Auto. A change takes effect at the next start: the GPU is chosen once, when the renderer is
//! made.
//!
//! **Auto** is the renderer's own pick, as before the row: Bevy's `request_adapter`, or the GPU
//! the DLSS loader pinned (dlss/ "Adapter pin"). The pick function ([`adapter_choice`]) is
//! still asked, to note the GPUs for the row; it returns none and the pick is wgpu's as before.
//!
//! **A chosen GPU** is found among the adapters that can draw to the window by its IDs and
//! name (`gpu::find`) and handed to Bevy (the vendored `WgpuSettings::adapter_choice`,
//! engine/vendor/README.md). The DLSS loader then pins nothing: the player's choice stands, as
//! with `WGPU_ADAPTER_NAME` (dlss/win.rs). When the chosen GPU is gone (taken out, its driver
//! off, or unable to show the window) the log says so in one line, with what the player can
//! do ([`MISSING_HINT`]), and the run starts on Auto; the saved choice is kept for a start
//! where it is back.
//!
//! **Switchable graphics** (#9135): on a laptop the driver decides per program whether the
//! discrete GPU is used, and one kept on the integrated GPU may not see the discrete one at
//! all, so the row could not find it. `nvforever.exe` exports `NvOptimusEnablement` and
//! `AmdPowerXpressRequestHighPerformance` as 1 (src/bin/nvforever.rs, build.rs), the drivers'
//! requests for the discrete GPU (NVIDIA's documented, AMD's a hypothesis), as the launcher
//! does (#7986).
//!
//! **`WGPU_ADAPTER_NAME`**, when set, wins over the row: Bevy reads it before anything else
//! [documented: vendor/bevy_render/src/renderer/mod.rs, `initialize_renderer`].
//!
//! **Shown** only while the renderer saw two or more GPUs to choose between (`gpu::shown`;
//! `nvf_play::settings::set_shown_when`, a test the INI cannot say, settings-page.md §0 rule
//! 6); the launcher lists the GPUs itself and hides the row by the same rule
//! (crates/nvf-launcher/src/gpu.rs). A software renderer (wgpu's `DeviceType::Cpu`) is not a
//! choice.

use bevy::prelude::*;
use bevy::render::settings::AdapterChoice;
use nvf_play::settings_layout::gpu::{self, Choice, Gpu};
use std::sync::{Arc, Mutex, OnceLock};

/// The row's label.
pub const LABEL: &str = "GPU";

/// The row's note (at most 200 characters, settings-page.md §0 rule 7).
pub const NOTE: &str = "The graphics card the game runs on. Auto: the game picks, as before. Takes effect at the next start.";

/// The run's choice (module notes), decided once.
static RUN: OnceLock<Choice> = OnceLock::new();

/// The GPUs the renderer could draw with at the start, in its order (software renderers left
/// out), noted by [`adapter_choice`]'s function: the row's list.
static SEEN: Mutex<Vec<Gpu>> = Mutex::new(Vec::new());

/// This run's choice: the saved row for a run that reads the INI (`read_ini`), else Auto.
/// Decided at the first call; `main` makes it before the DLSS loader and the renderer start.
pub fn at_start(read_ini: bool) -> &'static Choice {
    RUN.get_or_init(|| if read_ini { crate::settings::stored_at_start(gpu::KEY).map(|t| Choice::parse(&t)).unwrap_or_default() } else { Choice::Auto })
}

/// The GPU the row chose (none for Auto), for the DLSS loader, which then pins nothing
/// (dlss/win.rs).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn chosen() -> Option<&'static Gpu> {
    match RUN.get() {
        Some(Choice::Gpu(g)) => Some(g),
        _ => None,
    }
}

/// The function Bevy asks for the adapter ([`decide`] on this run's choice), noting the GPUs
/// for the row.
pub fn adapter_choice() -> AdapterChoice {
    Arc::new(|infos: &[wgpu::AdapterInfo]| {
        let listed: Vec<(Gpu, bool)> = infos.iter().map(|i| (Gpu::new(i.name.clone(), i.vendor, i.device), i.device_type == wgpu::DeviceType::Cpu)).collect();
        *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = listed.iter().filter(|(_, cpu)| !cpu).map(|(g, _)| g.clone()).collect();
        let choice = RUN.get().cloned().unwrap_or_default();
        let (pick, line) = decide(&choice, &listed);
        match pick {
            None if choice != Choice::Auto => warn!("{line}"),
            _ => info!("{line}"),
        }
        pick
    })
}

/// The adapter `choice` picks among `listed` (each GPU, and whether it is a software
/// renderer, in the renderer's order), by index, and the log's line. `None`: wgpu's own pick
/// (Auto, or the chosen GPU is gone).
pub fn decide(choice: &Choice, listed: &[(Gpu, bool)]) -> (Option<usize>, String) {
    let hardware: Vec<usize> = (0..listed.len()).filter(|&i| !listed[i].1).collect();
    let gpus: Vec<Gpu> = hardware.iter().map(|&i| listed[i].0.clone()).collect();
    let names = if gpus.is_empty() { "none".to_string() } else { gpus.iter().map(Gpu::describe).collect::<Vec<_>>().join(", ") };
    match choice {
        Choice::Auto => (None, format!("gpu: Auto, the renderer picks (GPUs that can draw: {names})")),
        Choice::Gpu(want) => match gpu::find(choice, &gpus) {
            Some(at) => (Some(hardware[at]), format!("gpu: the renderer is asked for {} (the GPU row chose {})", gpus[at].describe(), want.describe())),
            None => (None, format!("gpu: the chosen GPU {} is not among the GPUs that can draw ({names}); starting on Auto, the choice is kept. {MISSING_HINT}", want.describe())),
        },
    }
}

/// What the player can do when the chosen GPU is not listed (#9135), after the fallback line.
/// On a laptop with switchable graphics the driver can hide the discrete GPU from a program it
/// keeps on the integrated one [hypothesis: player report R-82Q3PKF3, an RTX 3050 Laptop GPU
/// absent from the game's Vulkan list while the launcher listed it]; nvforever.exe asks for it
/// itself (`NvOptimusEnablement`, src/bin/nvforever.rs), and where that is not enough the
/// system's own per-program setting decides [design: the wording].
#[cfg(windows)]
pub const MISSING_HINT: &str = "If that GPU is in this computer, set nvforever.exe to High performance in Windows Settings > System > Display > Graphics (or the NVIDIA Control Panel's preferred graphics processor) and start again";
/// As above, off Windows: the driver is the usual cause [design].
#[cfg(not(windows))]
pub const MISSING_HINT: &str = "If that GPU is in this computer, check that its Vulkan driver is installed and start again";

/// The row's value: the next start's choice (module notes).
#[derive(Resource, Default)]
pub struct GpuRow(pub Choice);

/// The row's choices: Auto, then each GPU the renderer saw.
fn names(_: &World) -> Vec<String> {
    gpu::labels(&seen())
}

/// The chosen one's name: the saved GPU while the renderer saw it, else Auto.
fn chosen_name(world: &World) -> String {
    let list = gpu::choices(&seen());
    let at = gpu::find(&world.resource::<GpuRow>().0, &list);
    at.map_or_else(|| gpu::AUTO.to_string(), |i| gpu::label(&list[i], &list))
}

/// Choose by name; false: not one of the list's.
fn pick(world: &mut World, label: &str) -> bool {
    if label == gpu::AUTO {
        world.resource_mut::<GpuRow>().0 = Choice::Auto;
        return true;
    }
    let list = gpu::choices(&seen());
    let Some(g) = list.iter().find(|g| gpu::label(g, &list) == label).cloned() else { return false };
    world.resource_mut::<GpuRow>().0 = Choice::Gpu(g);
    true
}

/// As the INI keeps it: the saved choice, whether or not the GPU is here now.
fn save(world: &World) -> String {
    world.resource::<GpuRow>().0.stored()
}

fn load(world: &mut World, text: &str) -> bool {
    world.resource_mut::<GpuRow>().0 = Choice::parse(text);
    true
}

fn seen() -> Vec<Gpu> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether the row is shown: two or more GPUs to choose between.
fn shown(_: &World) -> bool {
    gpu::shown(&seen())
}

/// Registers the GPU row (Display › Screen, after Monitor; nvf-settings-layout places it),
/// read once at the start; hidden with fewer than two GPUs, Monitor standing for it then.
pub fn add_row(app: &mut App, group: &'static str) {
    app.init_resource::<GpuRow>();
    nvf_play::settings::add_choice_list(
        app,
        nvf_play::settings::Setting { key: gpu::KEY, group, label: LABEL, note: NOTE, switches: "", get: |_| false, set: |_, _| {}, slider: None },
        nvf_play::settings::ChoiceList { names, chosen: chosen_name, pick, save, load, ask_keep: false },
    );
    nvf_play::settings::set_applies_at_start(app, gpu::KEY);
    nvf_play::settings::set_shown_when(app, gpu::KEY, "monitor", shown);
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
    fn cpu() -> Gpu {
        Gpu::new("llvmpipe (LLVM 17.0.6, 256 bits)", 0x10005, 0)
    }

    #[test]
    fn auto_leaves_the_pick_to_the_renderer() {
        let (pick, line) = decide(&Choice::Auto, &[(igpu(), false), (rtx(), false)]);
        assert_eq!(pick, None);
        assert_eq!(line, "gpu: Auto, the renderer picks (GPUs that can draw: Intel(R) UHD Graphics 770 (8086:4680), NVIDIA GeForce RTX 4070 (10de:2786))");
    }

    #[test]
    fn a_chosen_gpu_is_asked_for_by_its_index_among_all() {
        // The software renderer before it does not shift the index the renderer gets.
        let (pick, line) = decide(&Choice::Gpu(rtx()), &[(cpu(), false), (igpu(), false), (rtx(), false)]);
        assert_eq!(pick, Some(2));
        assert!(line.starts_with("gpu: the renderer is asked for NVIDIA GeForce RTX 4070 (10de:2786)"), "{line}");
        let (pick, _) = decide(&Choice::Gpu(rtx()), &[(cpu(), true), (igpu(), false), (rtx(), false)]);
        assert_eq!(pick, Some(2));
    }

    #[test]
    fn a_gpu_that_is_gone_falls_back_to_auto_with_a_line() {
        let (pick, line) = decide(&Choice::Gpu(rtx()), &[(igpu(), false)]);
        assert_eq!(pick, None);
        assert_eq!(line, format!("gpu: the chosen GPU NVIDIA GeForce RTX 4070 (10de:2786) is not among the GPUs that can draw (Intel(R) UHD Graphics 770 (8086:4680)); starting on Auto, the choice is kept. {MISSING_HINT}"));
        // The line tells the player what to do (#9135).
        assert!(MISSING_HINT.contains("start again"), "{MISSING_HINT}");
        #[cfg(windows)]
        assert!(MISSING_HINT.contains("nvforever.exe") && MISSING_HINT.contains("High performance"), "{MISSING_HINT}");
        // A software renderer is never the chosen GPU.
        let (pick, _) = decide(&Choice::Gpu(cpu()), &[(cpu(), true), (igpu(), false)]);
        assert_eq!(pick, None);
        let (_, line) = decide(&Choice::Gpu(rtx()), &[]);
        assert!(line.contains("can draw (none)"), "{line}");
    }

    #[test]
    fn the_launchers_name_for_a_card_finds_it_by_its_ids() {
        let launcher = Choice::parse("10de:2786:NVIDIA GeForce RTX 4070 Laptop GPU");
        assert_eq!(decide(&launcher, &[(igpu(), false), (rtx(), false)]).0, Some(1));
    }

    #[test]
    fn the_note_fits_the_page() {
        assert!(NOTE.chars().count() <= 200);
    }
}
