# Code Mod mesh input

- [documented: Khronos glTF 2.0 sections 3.4, 4.4 and 5] glTF uses metres and +Y up. GLB uses a little-endian header with magic `0x46546C67` and version 2, a JSON chunk `0x4E4F534A` and optional binary chunk `0x004E4942`. Accessor component identifiers used by the loader are 5121 (unsigned byte), 5123 (unsigned short), 5125 (unsigned int) and 5126 (float). Mode 4 means triangles and is the default when omitted. [Khronos glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html).
- [design] NVForever confines files to the mod package, limits geometry, textures and hierarchy depth, and supports a subset of glTF. See the [0.2 design](../design/code-mods-0.2.md) and [mesh authoring guide](../codemods/blender-glb-workflow.md).
