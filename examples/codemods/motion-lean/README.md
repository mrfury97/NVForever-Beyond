# Motion Lean

The smallest complete use of the code-mod API 0.4 motion tier
([docs/design/code-mods-0.4-animation.md](../../../docs/design/code-mods-0.4-animation.md)).

- **Gameplay instance, `init`:** claims the player's pose (all bones, the game's pose as
  input) and movement (`mod-displacement`).
- **Motion instance, `on-motion-prepare`:** moves the player by the velocity the keys ask
  for, with no acceleration curve, and works out a lean from the sideways change of
  that velocity. The lean and the last velocity are the per-actor state the host keeps.
  The frame's ground sample says whether the player stands on the ground.
- **Motion instance, `on-pose-finalize`:** takes the game's own pose and turns the spine
  bones (names containing `Spine`) by the lean, writing only those bones.

It shows the player in third person only; in first person the body it poses is not
drawn.

## Build

From this directory, with Rust's `wasm32-wasip2` target installed:

```sh
cargo build --release --locked --target wasm32-wasip2
```

Copy `target/wasm32-wasip2/release/motion_lean.wasm` as `mod.wasm` next to
`codemod.toml`, then start the game with `--codemod <this folder>` and switch to third
person. With the mod off the player moves and looks exactly as before.
