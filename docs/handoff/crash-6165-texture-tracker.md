# Crash #6165: wgpu-core texture tracker panic on a compute thread (analysis, 2026-12-14)

Crash signature `panic-3168f88ae8ad2b80` (0.9.1, Vulkan, NVIDIA RTX 40-series, Goodsprings):
`range start index 52 out of range for slice of length 11` at
`wgpu-core-30.0.1/src/track/texture.rs:1226`, thread "Compute Task Pool (3)". The two panics
after it (`finishing a command encoder failed on a compute thread`, the swapchain semaphore)
follow from the first one. This note records what the code shows about the first panic, what
it rules out, and what still has to be found. It was written in a cloud session with no game
data and no GPU, so nothing here was reproduced.

## Where the panic is

- [documented: wgpu-core 30.0.1 `src/track/texture.rs` 1176-1240] Line 1226 is in `merge`, in the
  branch where the scope already holds one simple state for the texture and the incoming state
  is per-subresource ("many"). It builds a `ComplexTextureState` of the texture's full range
  (`texture.full_range`, here 11 mips: a full chain for a 1024-2047 texel texture) and slices
  its `mips` with the incoming selector's `mips.start..mips.end`. The incoming selector started
  at mip 52.
- [documented: same file, `merge_bind_group`, `merge_single`, `get_state`] With no render
  bundles, the incoming "many" state is a single selector: a texture view's `selector`
  (bind groups and render attachments) or a `TextureTransition`'s selector.
- [documented: `src/command/render.rs`, `src/command/compute.rs`] In wgpu 30, passes are
  replayed and tracked inside `CommandEncoder::finish`. [documented:
  `engine/vendor/bevy_render/src/renderer/render_context.rs`, "NVForever early finish",
  #1427] Our early-finish patch runs `finish` on the compute threads, which is why a
  render-pass or compute-pass tracking panic shows up on "Compute Task Pool".

## What it rules out

- **A view whose range exceeds its texture.** [documented: wgpu-core 30.0.1
  `src/device/resource.rs` 1833-2125, `create_texture_view`] Every view's mip and layer
  ranges are checked against its own texture at creation (`TooManyMipLevels`, the
  `array_layer_end > layer_end` check), and the selector is built from those checked values.
  [documented: same file, `create_texture`] No texture has more than 16 mips
  (`InvalidMipLevelCount`; `ComplexTextureState::mips` is an `ArrayVec` of
  `hal::MAX_MIP_LEVELS`). A selector starting at mip 52 therefore cannot come from a view or
  texture that wgpu validated, whatever the engine does with sizes, resizes or recreated
  textures.
- **A mip chain kept across a resize, or a stale view used against a replacement texture.**
  [documented: `TextureView::parent` is an `Arc<Texture>`] A view holds its own texture alive,
  and the tracker indexes by that parent's tracker index and full range. A view made for an
  old texture stays tied to that texture.
- **Our texture transitions.** [documented: `nvforever/src/{fsr.rs,ffx_api.rs,dlss/evaluate.rs,
  dlss/frame_gen.rs}`] Every `TextureTransition` the engine records passes `selector: None`
  (the full range). wgpu-core does not validate a transition's selector, but we never pass
  one.
- **A usage flag colliding with the tracker's internal markers.** [documented: wgpu-types
  30.0.1 `TextureUses`] `COMPLEX` (1 << 13) and `UNKNOWN` (1 << 14) are distinct from every
  real usage bit, so a merged state cannot read as "complex" by accident.

## What is left

[hypothesis] A selector of mip 52 means the tracker read memory that is not a valid
selector: corrupted heap memory (a view's `selector`, or a scope's complex-state map), or
undefined behaviour in an unchecked tracker access. wgpu-core's trackers use
`get_unchecked`/`unwrap_unchecked` throughout, with their checks only under
`strict_asserts`. Candidates, none confirmed:

1. Our own unsafe code that writes memory wgpu-core owns or shares a heap with: the raw
   Vulkan/FFI paths (`dlss/`, `ffx_api.rs`, `nv_low_latency.rs`, `anti_lag.rs`), which are
   the ones likely to be active on an RTX 40-series card.
2. A wgpu-core 30.0.1 tracker bug. [documented: wgpu CHANGELOG, gfx-rs/wgpu#10212]
   Upstream has since rewritten the start-state recording in the same file
   (`backfill_start_state`, which replaces an `unwrap_unchecked` path in `update`). That
   fix is described as a wrong-start-state bug, not memory corruption, and it is not shown to
   be this crash.
3. The early-finish patch makes `finish` run concurrently with the render thread creating
   and dropping resources. wgpu supports that [documented: wgpu-core guards shared device
   state with locks], but upstream Bevy finishes on the render thread, so our use is less
   tested.

## What this change does (#6165)

The slot now carries the render system's name. If `finish` panics on a compute thread, the
log names the system whose encoder it was, and so do the submission's panic and the next
crash report. With that, the pass can be found from a player report without a debug build.
See `engine/vendor/README.md` (bevy_render, early finishing).

Running those tests: `engine/vendor/bevy_render` is not a workspace member (`cargo test -p
bevy_render` refuses it), so copy the crate out, append `[workspace]` and the engine's
`[patch.crates-io]` entries for `gpu-allocator`, `bevy_shader`, `bevy_transform`, `wgpu-hal`
and `naga` (absolute paths to `engine/vendor/…`), copy `engine/Cargo.lock` beside it, and
run `cargo test --release --lib renderer::render_context`.

## Next steps

- The next report with this signature names the system. Look at that system's passes and at
  any raw-Vulkan or FFI code that touches the textures they bind.
- With the owner's machine near Goodsprings (WastelandNV -18,0): run a build with wgpu's
  `strict_asserts` feature on (a tracker index or selector out of bounds then fails at its
  first bad access, not later) and with the Vulkan validation layer, and see whether it
  reproduces with DLSS/FSR/low-latency off.
- If it is wgpu-core, link the upstream issue and carry the fix in a vendored copy (the
  issue's second "Done when").
