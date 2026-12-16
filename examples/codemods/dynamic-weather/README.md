# Dynamic Wasteland Weather (Code Mods 0.2 Zero-ESP Example)

A self-contained **Zero-ESP** NVForever Code Mod (`api = "0.2"`, `runtime = "luau"`) that drives a Mojave dust storm and rad-lightning cycle using layered weather overrides, post-processing, dynamic lights, and spatial/music audio with zero `.esp`/`.esm` files.

## What It Demonstrates

- **`weather-sky` (`weather.write`):** Layered amber sky/fog/cloud overrides, gusting unified wind (feeding trees, dust, and cloth), bounded camera-relative `sandstorm` precipitation, interior awareness via `weather.get_state()`, and bounded `weather.trigger_lightning(...)` without disturbing vanilla weather RNG.
- **`vfx-render` (`vfx.draw`):** Layered dust vignette & color grade (`vfx.set_post_process_layer`), jagged forked sky-to-ground rad-lightning bolts (`vfx.draw_beam`), ground dust bursts (`vfx.burst_particles`), and transient emerald rad-lightning dynamic point lights (`vfx.spawn_dynamic_light` / `mod_scope.release_handle`).
- **`audio-3d` (`audio.play`):** Package-confined procedural WAV spatial thunder SFX (`audio.play_sound_3d`) and a looping howling wind ambient music layer (`audio.set_music_layer`) that honors Pip-Boy radio ducking and auto-fades back to live vanilla music when indoors or unloaded.
- **Settings -> Code Mods (`config.toml`):** User-tunable `storm_intensity`, `dust_density`, `lightning_frequency`, and `storm_music` sliders/toggles updated live via `on_config_changed`.
- **Clean Revert:** Disabling, unloading, or running `codemod reload dynamic-weather` in the console retires every weather layer, post-process layer, dynamic light, sound, and music layer cleanly.

## Checking & Running

Validate the package with `fnvtool`:

```sh
cargo run -p fnvtool -- codemod check examples/codemods/dynamic-weather
```

Synthesize the optional procedural WAV audio assets locally (binary `.wav` files are not tracked in git):

```sh
python examples/codemods/dynamic-weather/make_audio.py
```

Run live with NVForever:

```sh
nvforever --play --codemod examples/codemods/dynamic-weather
```

Hot-reload from the in-game console (`~`):

```text
codemod reload dynamic-weather
```
