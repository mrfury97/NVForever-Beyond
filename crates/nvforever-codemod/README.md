# NVForever Code Mod SDK

Rust guest API for NVForever code mods targeting `wasm32-wasip2`.

- **API `0.1` (`api = "0.1"`):** Define a `CodeMod`, implement the callbacks you
  use, and call `export_codemod!(YourType)` once from a library with
  `crate-type = ["cdylib"]`.
- **API `0.2` (unstable, `api = "0.2"`):** Use `nvforever_codemod::v02`: implement
  `v02::CodeModV02`, call `export_codemod_v02!(YourType)`, and use the
  `v02::mod_scope` / `v02::modifier_types` helpers (`BlendMode`, `LayerSpec`,
  `HandleKind`, `OwnedHandle`, `clear_layer`, `release_handle`) alongside the
  shared `0.1` modules (`events`, `hooks`, `script`, `storage`, etc.).
- **API `0.3.1` (`api = "0.3.1"`):** Enable `features = ["v031"]` on the SDK dependency,
  implement `v031::CodeModV031` and call `export_codemod_v031!(YourType)`. Leave
  this feature off in older guests so they do not import the 0.3.1 interfaces.
- **API stability:** APIs `0.2` and `0.3` are unstable until a named release
  freezes them; expect breaking changes between releases. API `0.1` is the
  frozen compatibility surface.

Compile with stable Rust for `wasm32-wasip2`. The data types, layer validators,
and hook codecs also work in native tests.

See the [Rust authoring guide](https://github.com/LootJunkieAzza/NVForever/blob/main/docs/codemods/rust-sdk.md)
and [Code Mods 0.2 design](https://github.com/LootJunkieAzza/NVForever/blob/main/docs/design/code-mods-0.2.md).
