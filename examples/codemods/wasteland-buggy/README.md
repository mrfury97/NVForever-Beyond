# Wasteland Buggy (Code Mods 0.2 Phase 2D Showcase)

Zero-ESP drivable 4-wheel Mojave Desert Buggy built on NVForever Code Mods `0.2`
(`vehicles.control`, `vfx.draw`, `audio.play`, `input.bind`, `ui.overlay`).

## Features
- **Procedural multi-node `.glb` (`assets/mojave_buggy.glb`):** A box-based
  chassis, four independently named wheel nodes, and a steering-wheel node.
- **Unified Rapier `0.36.1` 4-Wheel Suspension:** Raycast spring-damper suspension,
  combined-traction tire solver, anti-roll stabilization, and collision impact sparks
  (`events-v02::vehicle-impact`).
- **Live Audio, VFX & 2D HUD:** RPM-modulated procedural V8 engine hum
  (generated locally via `make_audio.py` -> `assets/audio/engine_hum.wav`),
  dynamic headlights, additive tire dust, chase camera, and 2D HUD speedometer
  & RPM gauge.
- **Persistent Vehicle Trunk:** Press `T` (or call `Buggy_Trunk`) to open the
  vehicle's persistent trunk container; pose and trunk contents persist across
  `.nvfsave` save/load and clean up completely on unload/reload.

## Generating Local Audio Asset
Repository guard rules forbid tracking binary `.wav` files in git. Generate the
procedural engine hum clip locally before testing in-game:
```sh
python examples/codemods/wasteland-buggy/make_audio.py
```

## Controls
- **`E`** — Enter / exit driver seat (when nearby or seated)
- **`W` / `S` / `A` / `D`** — Throttle, brake/reverse, and steer
- **`Space`** — Handbrake
- **`T`** — Open vehicle trunk container

## Validation
```sh
fnvtool codemod check examples/codemods/wasteland-buggy
```
## Procedural example mesh

The included mesh and its solid-color PNG texture are generated from original
box primitives by `tools/codemods/generate_example_meshes.py`; no game geometry
or textures were used. Generated for NVForever by its contributors with Codex
assistance, under GPL-3.0-or-later. Rebuild all three examples with:

```sh
python tools/codemods/generate_example_meshes.py --output-root examples/codemods
```
