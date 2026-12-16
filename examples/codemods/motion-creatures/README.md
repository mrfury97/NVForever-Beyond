# Motion Creatures

An API 0.4 example that the motion tier serves creatures as well as people
([docs/design/code-mods-0.4-animation.md](../../../docs/design/code-mods-0.4-animation.md) §21).

- **Gameplay instance:** once a second it looks for actors within 2,000 units of the
  player and claims the pose of each new one (all bones, the game's pose as input) and
  asks for its physical rig. It never claims movement: the game's own walking and AI
  stay in charge.
- **Motion instance:** logs each skeleton it is sent (its file, so a gecko's is told from
  a person's, and its bone count), then nods the first bone whose name contains `Head`
  slowly on top of the game's pose, writing only that bone, and logs the first attack and
  reload events it is sent. Its per-actor state is the
  nod's phase.

The engine knows nothing of a creature's anatomy: a mod finds its bones by name in the
skeleton it is sent.

## Build

From this directory, with Rust's `wasm32-wasip2` target installed:

```sh
cargo build --release --locked --target wasm32-wasip2
```

Copy `target/wasm32-wasip2/release/motion_creatures.wasm` as `mod.wasm` next to
`codemod.toml`, then start the game with `--codemod <this folder>`.
