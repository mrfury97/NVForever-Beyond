# Authoring Custom 3D Meshes (`.glb` / `.gltf`) for Code Mods 0.2

Code Mods `0.2` (`vfx-render` `spawn-mesh-instance`) loads sandboxed,
package-local **glTF 2.0 (`.glb` / `.gltf`)** meshes directly from your mod's
`assets/` folder — no `.esp`/`.esm` plugins and no 2008 `.nif` conversion
required.

## Why `.glb` / `.gltf` (and not `.fbx`) at Runtime?

- **glTF 2.0 (`.glb`)** is an open, self-contained binary standard with native
  metallic-roughness PBR materials, predictable node hierarchies, and strict
  memory/bounds validation suitable for sandboxed mods.
- **FBX (`.fbx`)** is a proprietary, multi-version interchange format with
  complex legacy quirks; shipping a runtime FBX parser would bloat the engine
  and widen the attack surface. Instead, convert `.fbx` models to `.glb` at
  authoring time using Blender or `FBX2glTF`.

## Recommended Blender Export Settings (`.glb`)

1. Apply object transforms in Blender (`Ctrl+A -> All Transforms`) before
   exporting so scale and pivot match what you expect in-game.
2. **File -> Export -> glTF 2.0 (`.glb/.gltf`)**:
   - **Format:** `glTF Binary (.glb)` (single self-contained file; preferred
     over multi-file `.gltf` + `.bin` + `.png`).
   - **Include:** enable `Selected Objects` if exporting one prop from a scene.
   - **Transform:** enable `+Y Up` (standard glTF / Bevy convention).
   - **Geometry:** enable `Apply Modifiers`, `UVs`, `Normals` (if omitted,
     NVForever computes smooth normals automatically), and `Triangulate`.
   - **Materials:** `Export` using **Principled BSDF** (`Base Color`,
     `Metallic`, `Roughness`, `Emission`, `Alpha` mode `OPAQUE`/`MASK`/`BLEND`,
     `Double Sided`).
   - **Textures:** use **PNG** textures (`<= 2048x2048`).
   - **Compression:** leave **Draco mesh compression OFF** (uncompressed glTF
     buffers only).

## Converting `.fbx` -> `.glb`

### Option A: Blender CLI (headless batch conversion)

```bash
blender --background --python-expr "
import bpy
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.fbx(filepath='input.fbx')
bpy.ops.export_scene.gltf(filepath='assets/meshes/output.glb', export_format='GLB', export_yup=True)
"
```

### Option B: `FBX2glTF`

```bash
FBX2glTF --binary --input input.fbx --output assets/meshes/output.glb
```

## Scale & Axis Conventions

- **NVForever mesh authoring scale [design]:** use **`70` game units per metre**.
  See [Code Mod mesh input](../spec-notes/codemod-mesh-input.md).
- **Interior shells and door portals [design]:** For `define_interior_cell`
  (`shell_asset`) and `register_door_portal` (`visual_asset`), bake **70 game
  units per metre** into the exported geometry. A two-metre door should
  measure 140 units. In Blender, scale metre-sized geometry by 70, apply
  scale, and export at 1.0. The [world builder](../../engine/nvforever/src/codemod_world_builder.rs)
  uses `Transform::IDENTITY` for the shell and translation only for the
  portal. Neither performs a metre conversion.
- **Mesh instances [design]:** If you model in meters in Blender (`1.0` Blender unit = `1 m`), either scale
  the mesh by `70.0` before exporting OR pass `scale = 70.0` in
  `spawn_mesh_instance`'s `transform` (note `transform.scale` is validated in
  `(0, 100]`, so `70.0` fits cleanly). Use `scale = 1.0` for geometry already in game units.
- **World coordinates in `spawn-mesh-instance`:** `transform.translation` is in
  standard Fallout game coordinates (`+X` East, `+Y` North, `+Z` Up). Inside
  the `.glb` file itself, standard glTF `+Y` up is mapped automatically onto
  the engine's Bevy coordinate frame.

## Package Layout & Sandbox Rules

Place `.glb` (or `.gltf` + sibling `.bin`/`.png`) inside your mod's `assets/`
folder:

```text
my-mod/
  codemod.toml
  main.luau
  assets/
    meshes/
      beacon.glb
```

Every `.glb`/`.gltf` load enforces strict sandbox & resource budgets:

| Budget / Rule | Limit |
| --- | --- |
| Path confinement | Must start with `assets/`, forward slashes only, no `..`, no drive letters, no symlink escapes |
| External URIs | `http:`, `https:`, `file:` URIs rejected; only package-local relative `.bin`/`.png` or bounded `data:...;base64,...` |
| File size | `<= 16 MiB` per file |
| Cumulative buffers | `<= 16 MiB` per asset |
| Nodes / hierarchy depth | `<= 256` nodes, depth `<= 32` (cycles rejected) |
| Primitives | `<= 256` triangle primitives (`mode = 4` TRIANGLES) |
| Vertices / indices | `<= 200,000` vertices, `<= 600,000` indices |
| Textures | `<= 32` PNG textures, `<= 2048 x 2048` px each |
| Cleanup | Despawning the handle or unloading/reloading the mod automatically despawns the entire node hierarchy and frees GPU assets |

## Quick Luau Example

```lua
local h, err = vfx.spawn_mesh_instance({
    asset = "assets/meshes/beacon.glb",
    transform = {
        translation = { x = player_x + 140, y = player_y, z = player_z + 40 },
        scale = 1.0,
    },
    tint = { r = 0.8, g = 1.0, b = 1.0 },
    visible = true,
})
```
