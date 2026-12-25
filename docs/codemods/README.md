# Author an NVForever code mod

Choose the [Script Host](script-host.md) to write Luau/Lua with
a text editor and the shipped tools. Use the [Rust SDK](rust-sdk.md) to build a
WebAssembly component with typed access to API `0.1`, `0.2`, `0.3`, or `0.3.1`,
including the visual tier. API `0.1` is frozen; APIs `0.2`, `0.3` and `0.3.1` are
unstable until a named release freezes them and may change between releases.
See [Surface weather](surface-weather.md) for the opt-in Luau extension for
rain, puddles, snow, dust, moving fronts and local samples.
See the [API 0.3 authoring guide](api-0.3.md) for
the eight `0.3` pillars (co-op sync, world builder, render FX, mod interop,
skinned rigs/IK, interactive UI menus, opt-in Code Mod DevTools, and off-screen world
simulation).

Each code mod has a `codemod.toml` with a unique ID, API version (`"0.1"`,
`"0.2"`, `"0.3"`, or `"0.3.1"`), permissions, and function prefix. A package contains either
a `.wasm` component or the Luau sources listed in the manifest (with
`script-permissions` declaring its needed capability tokens for load/check
admission against `permissions`, plus per-call enforcement at runtime). Install
it in the NVForever home's `codemods/<id>/` folder, or package it for Mod
Organizer 2 under `NVForever/CodeMods/<id>/` in the mod's Data tree. New mods
start disabled. Enable the mod in NVForever and review its permission prompt
(toggles while in-game apply live without a save reload).

## API 0.1

- Guests can log, read deterministic game time, and use a per-mod random stream.
- Gameplay permissions cover game reads and writes, events, function
  registration, save storage, settings, and UI. Request only the permissions
  used by your mod.
- The six gameplay hooks are damage, hit chance, barter price, XP reward, loot
  roll, and fall damage.
- Rust guests can use the visual tier for bone overrides, NIF extra data, and
  static-world queries. The Lua host exposes gameplay callbacks.
- Guests receive bounded memory and execution budgets. They have no game
  filesystem or network access.

The [design specification](../design/code-mods.md) describes the package, API,
and execution model. The [WIT schema](../../schemas/codemod/wit/world.wit)
defines the component interface. The SDK and WIT are MIT OR Apache-2.0.
The `LICENSE` and `LEGAL.md` linking-exception text awaits owner approval
under [§17 item 1](../design/code-mods.md#17-owner-decisions-items-1-7-ruled-2026-11-02-item-8-ruled-2026-12-10).

The character motion tier (API 0.4: pose and movement claims, physical rigs on living
actors, motion kernels) is designed in [code-mods-0.4-animation](../design/code-mods-0.4-animation.md);
its smoke example is [motion-lean](../../examples/codemods/motion-lean/README.md).
