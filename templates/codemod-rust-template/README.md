# My Code Mod

This GitHub template builds a WebAssembly component with NVForever's Rust SDK
and attaches a Mod Organizer 2 ZIP to every `v*` tag. It uses NVForever API
`0.1`. For a standalone repository, copy the contents of this template folder
to the repository root and enable GitHub Actions.

1. Set the mod ID, author, and prefix in `codemod.toml`. Change `MyMod_Add`
   in `src/lib.rs` to start with the same prefix.
2. For local development, install Rust and run `fnvtool codemod doctor --install`,
   `fnvtool codemod build .`, and `fnvtool codemod package .`. Run
   `fnvtool codemod watch .` to rebuild on changes and use the game's
   `codemod reload <id>` console command to try a new build.
3. Commit the generated `Cargo.lock` and push a tag such as `v0.1.0` to your
   **mod repository**. Set the manifest version before tagging. GitHub Actions
   builds and checks the guest and attaches the ZIP to that tag's release.
4. Install the ZIP with Mod Organizer 2 and enable the mod in NVForever.
   Run the function you registered in step 1 (for example `MyMod_Add 2 3` if
   you kept the default prefix) in the console to try the example.

The SDK and tool checkout track the NVForever's `main` branch. Pin them to
the same tested NVForever revision for a repeatable release.

See the [Rust SDK guide](https://github.com/LootJunkieAzza/NVForever/blob/main/docs/codemods/rust-sdk.md).
