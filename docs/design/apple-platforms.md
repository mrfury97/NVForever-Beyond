# Apple platforms: what macOS and iPadOS share

[design] macOS and iPadOS are one Metal target with two sub-targets. The renderer is wgpu and
the same on both; what differs is the window, input and the app's folders, which the vendored
winit and bevy_winit already split between AppKit and UIKit.

## The names `build.rs` sets

| Name | Set on | Used for |
|---|---|---|
| `apple_metal` | macOS, iOS (Mac Catalyst too) | MetalFX (`src/apple/metalfx.rs`), FSR's Metal checks, the bindless slab limits of the materials (`nif_material.rs`, `nif_surface_blend.rs`, `terrain.rs`; Bevy's own Apple limit, `bevy_render` `bindless.rs`), the render schedule kept on the main thread (`main.rs`) |
| `uikit` | iOS but not Mac Catalyst | keyboard and mouse (`src/apple/ios_input.rs`, `ios_input.m`), GameController pads (`src/apple/gamepad.rs`, `gamepad.m`), the app sandbox's data folder and the native full-screen window (`main.rs`, `window_mode.rs`) |

`engine/nvforever/build.rs` and `engine/nvf-assets/build.rs` set them; another crate that
needs one adds the same lines. Cargo's target tables cannot read them, so
`engine/nvforever/Cargo.toml` spells the platforms out (`any(target_os = "macos",
target_os = "ios")` for the objc2 Metal crates). `frame_pace.rs` keeps `target_vendor =
"apple"`, the gate bevy_render uses for the same surface code.

## What stays per platform

- macOS: the GPU and memory readings through IOKit and `kern.memorystatus_level`
  (`perf_overlay/usage.rs`, `memory_budget.rs`), the keyboard layout through Carbon
  (`nvf-play/src/os_key_layout.rs`), desktop display modes, the launcher.
- iPadOS: UIKit input and pointer lock (`apple/ios_input.*`, `nvf-play/src/player.rs`,
  which has no `build.rs` and spells `target_os = "ios"`), sysinfo left out of the reports
  (`reports/mod.rs`, tied to its Cargo target table).

[hypothesis] The Mach CPU ticks, `hw.memsize` and the Darwin file checks in `fnv-vfs`
(`anchored.rs`) could serve iPadOS too; that needs a check on a device before they move.
tvOS would join `apple_metal` and `uikit` once the vendored winit has a tvOS backend.
