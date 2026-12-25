# Surface Weather Field Trip

This asset-free Luau example paints a local surface study around your outdoor position. It starts **off**. It never sets the sky, moves the player, or requires an ESP. Use a build with the surface_weather guest extension and surface simulation. The manifest requests API 0.3.1 for the player position query.

## Run a pass

From the checkout root, with the tools on PATH, run

```sh
fnvtool codemod check examples/codemods/surface-weather-demo
nvforever --play --codemod examples/codemods/surface-weather-demo
```

1. Find open ground outdoors. Flat dirt with a nearby metal surface makes a useful comparison. Start with dry weather if possible.
2. Under **Settings → Code Mods → Surface Weather Field Trip**, optionally turn on **flash_flood**, then turn on **enabled**. The log prints the starting cell and mask coordinates in game XY units. The origin snaps to the nearest 96-unit cell center.
3. Stay near the starting point for about 25 simulation seconds. The rain front starts 576 units west and moves east at 48 units per second. Its center reaches you after about 12 seconds. Watch for darkening, puddles, and drying behind the front. The script requests one ripple impulse when the player first samples a pool of at least 0.15.
4. Walk the stops below. Toggle **enabled** off and on to replay at a new location. Changing **flash_flood** also restarts the pass. Turning **debug_samples** off only silences the periodic reports.

## Field stops

Offsets are relative to the logged origin. All patches stay fixed except the front.

- **Origin** — Dirt absorbs more water and retains less standing water than metal. With flash flooding on, a small basin overrides both responses here. Flooding needs sustained pooling. It can fail to develop under cover or on steep ground.
- **288 east (+X)** — The authored mask sets pooling and mask influence to zero at the center. The effect fades over 224 units. Existing water takes time to drain or evaporate. Compare this sample with the basin as rain passes.
- **480 north (+Y)** — Walk through the snow patch to look for tracks. Return after the front passes to compare accumulation.
- **480 south (−Y)** — Walk through the dust patch. Rain washes dust away where the two overlap.
- **Nearby roof or slope** — Compare exposure and runoff. Cover, drainage, material recognition, and footfalls depend on the scene and host probes.

Every 120 ticks the log reports player, basin, and mask samples. Look for rain, exposure, wetness, pool, runoff, flood, mud, snow, dust, track and wind. A missing sample can mean a position is outside the camera's active grid. The host controls tick timing and rendering. This example supplies surface layers, so falling rain particles or a sky change are not required for a successful pass.

Disabling the demo or entering an interior removes its layers. Loading a game or returning outdoors while enabled starts a new pass. Unloading retires the layers through host ownership. Previously accumulated surface state can persist. Use the console command `codemod reload surface-weather-demo` after editing the script.
