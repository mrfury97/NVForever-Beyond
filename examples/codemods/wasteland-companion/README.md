# Wasteland Companion (`examples/codemods/wasteland-companion`)

Zero-ESP Code Mods `0.2` (Phase 2C) showcase written in Luau (`api = "0.2"`, `runtime = "luau"`):

- **Zero-ESP Content Registry (`content.define`):** Defines a custom faction (`mojave_scouts`), custom energy rifle (`vera_plasma_carbine`), custom companion NPC (`scout_vera`), and upright `.glb` camp supply beacon (`camp_supply_beacon`), plus an additive leveled-list injection and a non-destructive layered vanilla form patch with a `.glb` model swap (`assets/camp_beacon.glb`).
- **Live AI & Patrols (`ai.control`):** Registers Scout Vera as a companion (`set_companion` + `order_follow`) and deploys a 3-NPC looping patrol squad around the camp (`order_patrol`).
- **Voiced Skill-Check Dialogue & Custom `[E]` Activator (`dialogue.write`):** Wires a custom `[E] Tune Beacon` prompt on the camp beacon and a multi-branch programmatic dialogue tree with native `[Speech 50]`, `[Science 65]`, and `[Caps 200]` check badges plus voiced PCM lip-sync playback (`assets/vera_hello.wav`).

## Generating Audio & Validating

Binary `.wav` files are not tracked in git. Synthesize `assets/vera_hello.wav` locally before running in-game:

```sh
python examples/codemods/wasteland-companion/make_audio.py
cargo run -p fnvtool -- codemod check examples/codemods/wasteland-companion
```
## Procedural example mesh

The included mesh and its solid-color PNG texture are generated from original
box primitives by `tools/codemods/generate_example_meshes.py`; no game geometry
or textures were used. Generated for NVForever by its contributors with Codex
assistance, under GPL-3.0-or-later. Rebuild all three examples with:

```sh
python tools/codemods/generate_example_meshes.py --output-root examples/codemods
```
