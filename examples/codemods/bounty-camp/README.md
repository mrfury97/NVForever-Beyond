# Mojave Bounty Camp (`examples/codemods/bounty-camp/`)

Zero-ESP Code Mods `0.2` Phase 2C.1 mini-DLC showcase in Luau.

## Features Demonstrated
- **Zero-ESP Quests & Fast-Travel Map Markers (`quests-world`):**
  - Discoverable **Mojave Bounty Camp** map marker in Goodsprings (`DATA -> World Map` & fast travel).
  - Pip-Boy tracked **Mojave Bounty: Goodsprings Outpost** quest (`DATA -> Quests`) with active objective and HUD compass pip.
- **Crafting Recipes, Vendors, Holotapes & Interactive Terminals (`rpg-economy`):**
  - Procedural box-primitive `.glb` **Bounty Contract Terminal & Supply Kiosk** (`assets/bounty_kiosk.glb`) with custom `[E]` prompt opening a multi-page interactive CRT terminal (`on-event-v02("terminal-choice")`).
  - Custom Workbench recipe (`Bounty Hunter Stimpak Kit`) merged additively without `.esp` edits.
  - Traveling **Bounty Quartermaster** vendor with stock, caps, and timed restocking (`open-barter`).
  - Voiced holotape note (`Mojave Bounty Briefing`, `assets/audio/bounty_briefing.wav`) readable in Pip-Boy `DATA -> Misc -> Notes`.
- **Custom Timed Status Effects (`status-effects`):**
  - **Mojave Overdrive** (`+15 AP`, `+2 Luck`, `+10% SpeedMult`, 180s) displayed live in Pip-Boy `STAT -> EFF` and folded non-destructively onto player temporary actor values.

## Generating Audio & Validating

Binary `.wav` files are not tracked in git. Synthesize `assets/audio/bounty_briefing.wav` locally before running in-game:

```sh
python examples/codemods/bounty-camp/make_audio.py
cargo run -p fnvtool -- codemod check examples/codemods/bounty-camp
```

## Console Commands (In-Game)
- `Bc_SpawnCamp` — spawn the Bounty Camp kiosk, quartermaster, map marker, quest objective, and Mojave Overdrive buff near the player.
- `Bc_OpenTerminal` — open the interactive Mojave Bounty Board terminal UI.
- `codemod reload bounty-camp` — hot-reload and cleanly retire all spawned objects, quests, markers, recipes, vendors, terminals, and status effects.
## Procedural example mesh

The included mesh and its solid-color PNG texture are generated from original
box primitives by `tools/codemods/generate_example_meshes.py`; no game geometry
or textures were used. Generated for NVForever by its contributors with Codex
assistance, under GPL-3.0-or-later. Rebuild all three examples with:

```sh
python tools/codemods/generate_example_meshes.py --output-root examples/codemods
```
