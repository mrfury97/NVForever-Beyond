# Cyberware Core Showcase Asset (`cyberware_core.glb`)

`cyberware_core.glb` is an original, procedurally generated clean-room primitive
glTF 2.0 showcase mesh (titanium chassis, cyan neuro core, and amber trim
primitive geometry with flat PBR materials) created specifically for NVForever's
Code Mods `0.3` Pillar 6 (`ui-menus`) 3D turntable preview showcase.

- **Provenance:** Generated procedurally from scratch by the committed
  generator `tools/codemods/generate_example_meshes.py` (`make_cyberware`);
  contains zero game-derived geometry or textures.
- **Regenerate** (from the repository root; deterministic, stdlib only):

  ```
  python tools/codemods/generate_example_meshes.py --output-root examples/codemods
  ```

  Regenerating reproduces the checked-in `cyberware_core.glb` byte-for-byte
  (SHA-256 `25ffbcb383452c0139efd6706ee11c0c14378ccde054e150e6ebc4ca5cc6cf3e`);
  `tools/codemods/tests/test_example_meshes.py` enforces this.
- **License:** GPL-3.0-or-later (asset and generator).
