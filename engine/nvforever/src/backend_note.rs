//! Why the renderer is not on Vulkan (#7294).
//!
//! NVForever sets no backends of its own (`dlss::render_plugin`): Bevy starts wgpu with every
//! backend `WGPU_BACKEND` allows, all of them without it [documented: vendored bevy_render
//! `settings.rs`, `WgpuSettings::default`], and takes the adapter wgpu picks among them. On
//! Windows a GPU with a working Vulkan driver gets Vulkan; when Vulkan has no adapter (no
//! driver or loader, or its instance could not be made) wgpu goes to DX12 without a word
//! [observed: two player logs quoted in #7294, an RTX 3060 on `backend: Dx12` with nothing
//! setting `WGPU_BACKEND` in the launcher or the engine]. DX12 costs the player DLSS, frame
//! generation and low latency (all Vulkan-only here, docs/dlss.md) and compiles shaders
//! much more slowly (no pipeline cache, `pipeline_disk_cache.rs`).
//!
//! So at start, when the adapter's backend is not Vulkan (on Windows and Linux, where Vulkan is
//! the expected one), one line says why:
//!
//! - `renderer: <backend>, not Vulkan: WGPU_BACKEND=<value> leaves Vulkan out`, or
//! - `renderer: <backend>, not Vulkan: Vulkan was among the backends but wgpu found no Vulkan
//!   adapter (…)`, or the Vulkan adapters it found when another was chosen; for that a
//!   Vulkan-only wgpu instance is made on a thread of its own and its adapters listed, so the
//!   start does not wait on a driver that hangs.
//!
//! On DX12 it adds which shader compiler wgpu was given, read as Bevy reads it
//! (`WGPU_DX12_COMPILER`, else DXC when `dxcompiler.dll` is in the working folder, else FXC)
//! [documented: vendored bevy_render `settings.rs`].

use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;

pub struct BackendNotePlugin;

impl Plugin for BackendNotePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, note);
    }
}

/// What the Vulkan-only probe found: the adapters' names, or none.
type Probe = Vec<String>;

/// The line for a renderer on `backend`, with `WGPU_BACKEND` as `env` (`None`: not set) and
/// `probe` listing the Vulkan adapters; `None` on Vulkan. `probe` is asked only when
/// `WGPU_BACKEND` did not leave Vulkan out.
fn explain(backend: wgpu::Backend, chosen: &str, env: Option<&str>, probe: impl FnOnce() -> Probe) -> Option<String> {
    if backend == wgpu::Backend::Vulkan {
        return None;
    }
    let head = format!("renderer: {backend:?} ({chosen}), not Vulkan");
    if let Some(v) = env {
        let allowed = wgpu::Backends::from_comma_list(v);
        if !allowed.contains(wgpu::Backends::VULKAN) {
            return Some(format!("{head}: WGPU_BACKEND={v} leaves Vulkan out"));
        }
    }
    let found = probe();
    let cost = "no DLSS, frame generation or low latency, and slower shader compiles";
    Some(if found.is_empty() {
        format!("{head}: Vulkan was among the backends but wgpu found no Vulkan adapter (no Vulkan driver or loader, or its instance could not be made: see wgpu's lines above); {cost}")
    } else {
        format!("{head}: Vulkan was among the backends and has {} adapter(s) ({}), but another was chosen; {cost}", found.len(), found.join(", "))
    })
}

/// The DX12 shader compiler wgpu was given, as Bevy chooses it (module notes).
fn dx12_compiler(env: Option<&str>, dxc_here: bool) -> String {
    match env {
        Some(v) => format!("WGPU_DX12_COMPILER={v}"),
        None if dxc_here => "DXC (dxcompiler.dll in the working folder)".into(),
        None => "FXC (no dxcompiler.dll in the working folder)".into(),
    }
}

/// The Vulkan adapters a Vulkan-only instance lists.
fn vulkan_adapters() -> Probe {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(desc);
    bevy::tasks::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN)).iter().map(|a| a.get_info().name).collect()
}

fn note(info: Option<Res<RenderAdapterInfo>>) {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let Some(info) = info else { return };
    let (backend, name) = (info.backend, info.name.clone());
    if backend == wgpu::Backend::Vulkan {
        return;
    }
    let env = std::env::var("WGPU_BACKEND").ok();
    let dx12 = (backend == wgpu::Backend::Dx12).then(|| dx12_compiler(std::env::var("WGPU_DX12_COMPILER").ok().as_deref(), std::fs::metadata("dxcompiler.dll").is_ok()));
    // On a thread: a driver that hangs must not hold the start.
    let spawned = std::thread::Builder::new().name("nvf-backend-note".into()).spawn(move || {
        if let Some(line) = explain(backend, &name, env.as_deref(), vulkan_adapters) {
            warn!("{line}");
        }
        if let Some(c) = dx12 {
            info!("renderer: DX12 shader compiler {c}");
        }
    });
    if let Err(e) = spawned {
        warn!("renderer: {backend:?}, not Vulkan; could not look for why ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vulkan_says_nothing() {
        assert_eq!(explain(wgpu::Backend::Vulkan, "GPU", None, || panic!("no probe")), None);
    }

    #[test]
    fn wgpu_backend_leaving_vulkan_out_is_named_without_a_probe() {
        let line = explain(wgpu::Backend::Dx12, "RTX", Some("dx12"), || panic!("no probe")).unwrap();
        assert_eq!(line, "renderer: Dx12 (RTX), not Vulkan: WGPU_BACKEND=dx12 leaves Vulkan out");
    }

    #[test]
    fn a_silent_fallback_says_whether_vulkan_had_an_adapter() {
        let none = explain(wgpu::Backend::Dx12, "RTX", None, Vec::new).unwrap();
        assert!(none.contains("wgpu found no Vulkan adapter"), "{none}");
        let listed = explain(wgpu::Backend::Dx12, "RTX", Some("vulkan,dx12"), || vec!["A".into(), "B".into()]).unwrap();
        assert!(listed.contains("has 2 adapter(s) (A, B), but another was chosen"), "{listed}");
    }

    #[test]
    fn the_dx12_compiler_is_read_as_bevy_reads_it() {
        assert_eq!(dx12_compiler(Some("dxc"), false), "WGPU_DX12_COMPILER=dxc");
        assert!(dx12_compiler(None, true).starts_with("DXC"));
        assert!(dx12_compiler(None, false).starts_with("FXC"));
    }
}
