# Spec notes: deferred present (the window's image off the render thread)

Not a behaviour of the original game: how a finished frame reaches the window. Neon's 0.9
plan, item 5. Tags: **[documented]** cites a crate or API source, **[observed]** was
measured on this machine, **[hypothesis]** needs checking, **[design]** is our choice.
Code: `engine/nvforever/src/deferred_present.rs`, the row in
`engine/nvforever/src/settings.rs`; the surface's `COPY_DST` in vendored
`engine/vendor/bevy_render/src/view/window/mod.rs`; the stand-ins in the same file
(`DeferredSwapchain`, `SharedSurface`).

## 1. The wait this removes

- Bevy's `prepare_windows` calls `surface.get_current_texture()` on the render thread and
  waits for the driver to hand back a free window image [observed: bevy_render 0.20.1
  `view/window/mod.rs` `prepare_windows`; the wait is timed into `SWAPCHAIN_WAITS` and shown
  as the acquire part of the render span]. On this machine it was 0.94 ms in `strip-night`
  and 3.92 ms in `goodsprings-day`, the largest single wait of the render span on the
  GPU-bound scene.
- The window is instead given a [`DeferredSwapchain`] stand-in: the frame is drawn into a
  texture of the surface's size and format, and a thread of its own locks the shared surface,
  acquires the image, copies the stand-in into it and presents [design].
- One frame in flight: the render thread hands the stand-in over on a `sync_channel(0)`, so
  it waits only until the presenter has taken it, not until the image is free [design].

## 2. The image is not touched

- The copy is `copy_texture_to_texture` from the stand-in into the window image: same format,
  same size, no sampling, no colour conversion, alpha kept. The surface is configured with
  `COPY_DST` where the device offers it [documented: wgpu 30 `TextureUsages::COPY_DST`; the
  usage is added in `create_surfaces` only when the surface's capabilities list it].
- Where a surface does not offer `COPY_DST`, the presenter falls back to the same 1:1
  nearest-sampled blit through sRGB views (`frame_gen::Blit`) [design: the fallback keeps the
  path working at the cost of a colour-space round trip, which no device here needed].
- Screenshots read the render target, not the window, so they capture the frame itself.

## 3. Measured

Reference machine: Ryzen 7 7800X3D, Radeon RX 9070 XT (Vulkan), 1920 × 1080,
`AutoNoVsync`, release build; the same binary with `NVF_TEST_DEFERRED_PRESENT=1`/`=0`,
three runs per arm, ABBA, warm-up discarded (`target/bench/exp6`).

| Scene | Off FPS | On FPS | Off render ms | On render ms | Off acquire ms | On acquire ms | GPU ms off/on |
|---|---:|---:|---:|---:|---:|---:|---:|
| strip-night | 303.7 | 317.7 (+4.6%) | 3.02 | 2.24 | 0.94 | 0.04 | 2.31 / 2.27 |
| goodsprings-day | 151.7 | 263.8 | 6.32 | 2.48 | 3.92 | 0.04 | 5.33 / 3.30 |

[observed: 2026-12-03, `target/bench/neon-plan-090-execution.md`]. In the strip the GPU work
is unchanged, so +4.6% is the render-thread win alone. Goodsprings also gains because the GPU
was being starved between frames and ran at a lower clock; fed nonstop it clocks higher, which
its falling GPU time shows (same passes). Window captures with and without the path showed
the same frame after the copy change (`target/bench/window-on-2.png`, `window-off-2.png`)
[observed].

## 4. What it does not do

- Off while frame generation runs: its presenter copies generated frames into the same
  stand-ins, so two presenters would show the same frame twice. Off while latency reduction
  (Reflex/Anti-Lag) is on: its markers describe the render thread's own present, which this
  path does not make. Both are guards in code and greyed rows (`nvf-settings-layout`
  `NEEDS`/`NEEDS_CHOICE`).
- Not bypassed while the primary window presents without vsync (`AutoNoVsync`, `Immediate`,
  `Mailbox`; Display sync off). #6865 reasoned that `acquire()` has no vertical-blank wait to
  hide there, but §3's numbers were taken with `AutoNoVsync` through the test aid and showed
  a gain (acquire wait 3.92 ms to 0.04 ms), so a bypass waits for an A/B on the reference
  machine under both kinds of mode [design: #6865 review, 2026-12-13]. Latency reduction wins
  over the aid, the aid over the row. The log names the path taken and why, with the primary
  window's present mode, at start-up and on each change (`decide` in the code, with its tests).
- The second window of split screen keeps Bevy's path; one presenter per window is not built.
- Desktop only: the Android loading screen presents the window itself and would not draw while
  the window is deferred, so the aid and its row are not built into the Android game.
- A frame from before a resize or format change is dropped rather than scaled or flashed;
  the window keeps its last image until the next frame.
- Up to one frame of added input delay is the trade [design: the owner, 2026-12-06: the row
  ships experimental and off by default, so the delay is the player's choice when they turn
  it on].

## 5. Review and open points

- Neon's review (Gemini API CLI, `gemini-4-neon`) asked for the bit-exact copy (done), the env
  aid to take `=1` only (done), and raised the Outdated/Lost surface: `SurfaceGuard::acquire`
  marks the shared surface outdated and `need_surface_configuration` reconfigures it on the
  next frame, so the window does not freeze [documented: `window/mod.rs` `acquire`,
  `need_surface_configuration`].
- Shutdown joins the presenter on drop, as the frame-generation presenter does.
- Not yet run in the game through the settings row (the numbers above use the test aid);
  smoke and the in-game check are in the PR that adds it [hypothesis: same behaviour with the
  row, same code path].
