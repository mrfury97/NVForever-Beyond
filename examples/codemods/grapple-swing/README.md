# Grapple Swing & Parkour (Code Mods 0.2 Zero-ESP Example)

A self-contained **Zero-ESP** NVForever Code Mod (`api = "0.2"`, `runtime = "luau"`) demonstrating mechanical grapple-launcher pendulum swinging, ledge-mantle parkour, and layered time dilation with zero `.esp`/`.esm` files.

## What It Demonstrates

- **`physics-movement` (`physics.write`):** Real-time pendulum tether (`physics.attach_tether` / `physics.detach_tether`), air-control layer (`physics.set_air_control`), launch impulses (`physics.add_impulse`), 4-stage ledge detection (`physics.find_ledge`), and layered world/player time dilation (`physics.set_time_scale`).
- **`spatial-query` (`game.read`):** Live gameplay-tier `spatial.raycast` to latch grapple lines onto Goodsprings structures and terrain.
- **`input-camera` (`input.bind`):** Dynamic namespaced actions (`grapple_swing`, `mantle`, `time_dilation`) via `input.register_action`, `events_v02.subscribe("input-action")`, and dynamic swing camera FOV boost + banking roll + trauma shake (`camera.set_layer` / `camera.clear_layer`).
- **`vfx-render` (`vfx.draw`) & `audio-3d` (`audio.play`):** Crisp 3D grapple cable (`vfx.set_rope`), slow-motion post-process tint (`vfx.set_post_process_layer`), and package-confined procedural WAV `assets/audio/grapple_fire.wav` (`audio.play_sound_3d`).
- **`hooks` (`fall-damage`):** Zeroes fall damage while actively swinging on a grapple tether.
- **Clean Revert:** Disabling, unloading, or running `codemod reload grapple-swing` in the console cleanly retires every tether, rope, camera layer, time-scale layer, and input binding.

## Checking & Running

Synthesize the optional procedural WAV audio asset locally (binary `.wav` files are not tracked in git):

```sh
python examples/codemods/grapple-swing/make_audio.py
```

```sh
cargo run -p fnvtool -- codemod check examples/codemods/grapple-swing
nvforever --play --codemod examples/codemods/grapple-swing
```

Trigger a live showcase swing from the in-game console (`~`):

```text
GrappleSwing_DemoSwing
```
