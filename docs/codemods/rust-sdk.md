# Rust SDK authoring

Use the `fnvtool` that ships with an NVForever build supporting the Rust SDK
and API `0.1`, `0.2`, `0.3`, or `0.3.1`.

## Create and build a project

1. Install stable Rust through rustup. On Windows, run
   `winget install --id Rustlang.Rustup -e` and open a fresh terminal. Run
   `fnvtool codemod doctor` to see toolchain and target status.
2. Run `fnvtool codemod doctor --install` to add `wasm32-wasip2`. This target
   builds a component directly.
3. Run `fnvtool codemod new my-mod` (or pass `--api <VERSION>` for `0.1`, `0.2`,
   `0.3`, or `0.3.1`; omitting `--api` selects the latest supported version,
   `0.3.1` [design]) and enter `my-mod`. The project contains
   a copy of the matching SDK. Edit the author, name, and description in
   `codemod.toml`. For the first run, keep the generated `function-prefix`
   of `Mod_my_mod_` and the registered function name `Mod_my_mod_Add`.
4. Run `fnvtool codemod build .`. The tool builds the Rust `cdylib`, writes
   `mod.wasm`, and checks the component's imports and lifecycle. To repeat just
   the check, run `fnvtool codemod check .`.
5. Start NVForever with `--codemod <absolute-project-folder>` for development,
   or install and enable the packaged mod. In the console, run
   `Mod_my_mod_Add 2 3` to get `5`.
6. Run `fnvtool codemod watch .` in a separate terminal while editing. After a
   successful rebuild, use `codemod reload my-mod` in the development game's
   console to try the result. `watch --once` performs one build and check.
7. Run `fnvtool codemod package .` to write `../my-mod.zip`, or pass
   `--out <path-outside-project>`. Install the ZIP in Mod Organizer 2.
   It makes no ZIP when a packed file is one of the game's own: every file is
   compared by content with the official game and add-on archives, the files in
   them, and the game's own loose music, radio songs, shaders, intro film and
   masters. Files under 128 bytes are not compared. The game is
   found from `--data`, then `NVFOREVER_DATA`, then `NVForever.ini`; without one
   it reports `game files not checked`. Edited or converted copies are not
   recognised. `codemod check --game-files` does the same over a whole folder:
   run it before committing to a public repository.
   Run `fnvtool codemod list --home <NVForever-home>` to inspect load order
   and disabled reasons.

After the starter works, adjust the permissions to match the guest's imports.
If you change `function-prefix` to `MyMod_`, register `MyMod_Add` in
`src/lib.rs`, rebuild, and run `MyMod_Add 2 3` in the console.

## Write a guest

Implement the callbacks you use and export them from your library.

```rust
use nvforever_codemod::{events, export_codemod, log, CodeMod, Event};

struct Greeting;

impl CodeMod for Greeting {
    fn init() -> Result<(), String> {
        events::subscribe(events::Filter {
            kind: events::Kind::GameLoaded,
            subject: None,
            form: None,
        }).map_err(|error| error.message)
    }

    fn on_event(event: Event) {
        if let Event::GameLoaded = event {
            log::write(log::Level::Info, "Greeting loaded");
        }
    }
}

export_codemod!(Greeting);
```

This guest requests `events` in the manifest. The SDK implements default
callbacks, so an event-only guest can leave function, hook, visual tick,
config change, and shutdown callbacks at their defaults.

Use `script::register` in `init` with a name starting with
`function-prefix` and request `script.functions`. Dispatch that ID in
`call_function`. Construct script values with `Value::from` and read them
with `as_int`, `as_number`, `as_text`, and `as_form`. Resolve plugin-local
IDs with `FormId::resolve` or `FormId::by_editor_id` per session. For
persistence, request `save` and write small byte strings with `storage::set`.
Use `cargo test` for native data and codec tests and the WebAssembly target
for imported host calls.

To register a hook, request `hooks` and use `hooks::register` in `init`.
Match on `HookInput` in `on_hook` and return the corresponding
`HookOutput` variant. For example, return
`Some(HookOutput::Damage(DamageOutput { damage: input.base * 1.5 }))` for
`HookInput::Damage(input)`. Return `None` to keep the value in the hook chain.
The remaining variants are `HitChance`, `BarterPrice`, `XpReward`,
`LootRoll`, and `FallDamage`. The codecs check the v1 payload layout and
the host's result bounds.

Use `on_config_changed` for settings updates and `on_visual_tick` for
visual-tier work. The [API design](../design/code-mods.md#8-the-api-version-01-nvforeverapi010)
lists the applicable permissions and stage rules.

## API 0.2 and 0.3 in Rust

API `0.1` is the frozen compatibility surface. APIs `0.2` and `0.3` are unstable
until a named release freezes them and may change between releases.

For `api = "0.2"`, implement `nvforever_codemod::v02::CodeModV02` and export
with `export_codemod_v02!(MyMod)`. For API 0.3 or 0.3.1, implement
`nvforever_codemod::v03::CodeModV03` (adding `on_event_v03` and
`on_interop_call`) and export with `export_codemod_v03!(MyMod)`. See the
[API 0.3 authoring guide](api-0.3.md) and
[`schemas/codemod/wit-v03/world.wit`](../../schemas/codemod/wit-v03/world.wit)
for all `0.3` interfaces and capability tokens.

## Build on GitHub

The [GitHub repository template](../../templates/codemod-rust-template/) uses
the same SDK. Once its contents are hosted as a template repository, select
**Use this template**, set your mod metadata, and tag a commit with `v0.1.0`.
The workflow builds the component, runs `fnvtool codemod check`, and attaches
the Mod Organizer 2 ZIP to your mod repository's release. Pin the SDK and
authoring tool checkout to the same tested revision for reproducible builds.
