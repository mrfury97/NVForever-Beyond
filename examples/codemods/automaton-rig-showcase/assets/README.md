# Automaton Showcase Rig Asset (`automaton.glb`)

`automaton.glb` is an original, procedurally generated clean-room primitive
glTF 2.0 showcase rig (9-joint hierarchy, box/cylinder primitive geometry,
flat PBR materials, and `idle_sway` / `arm_wave` keyframe clips) created
specifically for NVForever's Code Mods `0.3` Pillar 5 (`anim-ik`) showcase.

- **Provenance:** Generated procedurally from scratch by the committed
  generator `tools/codemods/generate_example_meshes.py` (`make_automaton`);
  contains zero game-derived geometry, skeletons, animations, or textures.
- **Regenerate** (from the repository root; deterministic, stdlib only):

  ```
  python tools/codemods/generate_example_meshes.py --output-root examples/codemods
  ```

  Regenerating reproduces the checked-in `automaton.glb` byte-for-byte
  (SHA-256 `9d533990cc45e1e9545963a67c743f5663e86131a530bd5150736d13000a17d7`);
  `tools/codemods/tests/test_example_meshes.py` enforces this.
- **License:** GPL-3.0-or-later (asset and generator).
