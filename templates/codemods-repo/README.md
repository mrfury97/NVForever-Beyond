
# NVForever Code Mods source template

Use GitHub's **Use this template → Create a new repository** once this scaffold is
published as a template repository. For a repository created by hand, copy the
contents of this directory to its root and enable **Settings → General →
Template repository** to make your own copyable template.

## Publish a catalog

1. Give your public repository a name. Edit `source.toml` if you want the catalog
   to use a different name, identifier or HTTPS homepage.
2. Put one or more code mods in `mods/<id>/`: Rust (`Cargo.toml` with one `cdylib`
   target, a committed `Cargo.lock`, and a `component` path in `codemod.toml`; the
   component must fit in 32 MiB after extraction) or Luau scripts (`runtime = "luau"`
   (or `"script-host"`), `scripts = [...]` listing 1–32 `.lua`/`.luau` files of at most
   128 KiB each and 512 KiB in total, and optional `script-permissions` naming the subset
   of `permissions` the scripts exercise; an `api` up to `"0.4"` without motion-tier
   permissions; no Cargo project — `--build` skips script mods). Each folder needs a
   `codemod.toml` with the same ID as the folder. A package may also contain `config.toml`, `ui/`, `assets/`
   (the mod's own models, textures and sounds; hidden files, OS clutter and
   `.blend`/`.blend1`/`.psd`/`.bak` working files are left out and reported), a
   `README.md` and license files. `[dependencies]` that aren't
   optional are listed as required code mods. Use forward slashes in the manifest's
   `component` and `scripts` paths. List expected
   plugins by their portable .esp or .esm filenames.
3. Set **Settings → Secrets and variables → Actions → Variables** →
   `NVFOREVER_TOOL_REF` to the full commit SHA of the public NVForever revision
   that supplies `fnvtool codemod check` for your API version. It must be a revision
   whose `check` takes `--game-files`.
4. Push a new tag such as `v1.0.0`. Actions builds the components for
   `wasm32-wasip2`, checks each staged package with `fnvtool codemod check`, then
   attaches the ZIPs, `codemods-index.json` and `SHA256SUMS.txt` to the tagged
   release. The build job uses a read-only token. The publish job uploads the
   checked files and marks the release latest after upload.

Use ASCII letters, digits, dots, underscores and hyphens in release tags. Keep
older release assets online so players can still pin or roll back. A launcher
offers the newest release it can use and skips the ones it can't read or run (a
newer API, an unknown field), so an older release stays useful to players on an
older NVForever [design]. Increment a mod's SemVer version whenever its package
bytes change: the launcher does not
update a mod whose source lists other files under the version a player has, so
they get the new files once the number rises (or by uninstalling and installing
again). A suggestion, not a rule: raise only the last number for a fix (players see
a hotfix) and a bigger one for anything else (they see an update). Each release carries
forward the version history of the mods in the previous catalog. Leave
`release.toml` out to use the inferred tier and an empty changelog, or add one
next to a mod's manifest with these fields.

```toml
tier = "visual" # or "gameplay"
changelog = "Adds a new effect."
```

Run the generator locally with Python 3.11 or later. Provide staged components
at the paths declared in their manifests, or add `--build --fnvtool /path/to/fnvtool`
to compile and check them. The output directory must be new.

```sh
python3 scripts/generate_index.py --repo OWNER/REPO --tag v1.0.0 \
  --timestamp "$(git log -1 --format=%ct)" --output release
python3 -m unittest discover -s scripts -p 'test_*.py'
```

## No game files

A package must not hold files from Fallout: New Vegas or its add-ons. Run this **before
committing** (a file in a public repository is already published). A compiled (Rust) mod
needs `fnvtool codemod build mods/<id>` first, which writes its component into the folder;
a script mod needs no build:

```sh
fnvtool codemod build mods/<id>   # Rust mods only
fnvtool codemod check mods/<id> --game-files
```

It compares every file in the folder, apart from its `target/` and `.git/`, with the
official game and add-on archives by content, whatever the file is called, and lists each
match. Replace a match with your own file, or use a built-in shape; there is no override.
`fnvtool codemod package` and a release made with `--fnvtool` refuse the same way.

The game is found from `--data <folder>`, then `NVFOREVER_DATA`, then the game path in
`NVForever.ini`; the output names the folder and the number of archives compared.

Not caught:

- edited or converted copies of a game file;
- anything on a machine without the game, such as the GitHub Actions release build: it
  reports `game files not checked` and carries on.

## Share an Add Source link

In the NVForever launcher, open **Code Mods → Manage sources…** and enter
`OWNER/REPO`, then press Check and Add. Share a link with readers who have a protocol handler registered.

- Launcher link `nvforever://add-source?github=OWNER/REPO`
- Web handoff `https://your-site.example/add-source?github=OWNER/REPO`

On a web directory, make the HTTPS page show the repository and offer the
launcher link as a button. Where a platform installer provides a protocol
handler, configure it to invoke the launcher with `--add-source` and the full
URL as one argument. A terminal can invoke
`nvforever-launcher --add-source OWNER/REPO` or pass either link to the same flag.
The launcher shows the exact GitHub source and asks the player to confirm.

Releases installed through the browser are disabled until the player reviews
their permissions and enables them. Show the permissions you request, required
code mods and expected game plugins in your `codemod.toml` so players can review
them before downloading.
