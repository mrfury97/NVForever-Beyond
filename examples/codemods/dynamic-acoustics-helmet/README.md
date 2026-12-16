# Dynamic Raycast Acoustics & Helmet Muffling (Code Mods 0.3.1 Showcase)

Demonstrates the Code Mods `0.3.1` Audio Control, Live Acoustics & Raycast-Batch stack in Luau:

1. **Acoustic raycast batch (`spatial.raycast_batch(rays, "sound")`)** — fires 16 rays around the listener at 5 Hz using NVForever's built-in `occlusion::sound_filter()` to measure enclosure ratio and mean wall distance.
2. **Custom 12-field I3DL2 listener reverb (`world_sim.set_listener_override`)** — synthesizes a room-sized reverb preset dynamically when enclosed, and clears cleanly to vanilla/zone reverb outdoors.
3. **Declarative host-side rule (`audio_live.set_category_rule`)** — shapes footsteps natively in Rust with zero Wasm calls per sound.
4. **Batched start hook (`audio_live.register_sound_hook` + `on_sounds_start`)** — adjusts combat shots and explosions before sample 0 reaches `AudioOut`.
5. **Lock-free live modulation (`on_audio_tick` / `on_sounds_stop`)** — eases wet send on active shots with `audio_live.set_send` and cleans up tracking state automatically when sounds stop or the mod unloads.

## Run

```bash
nvforever --codemod examples/codemods/dynamic-acoustics-helmet
```
