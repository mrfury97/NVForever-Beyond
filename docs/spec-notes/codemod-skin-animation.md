# Code Mod skin and animation input

- [documented: Khronos glTF 2.0 sections 3.7.3 and 3.11] A skin lists its joints and can supply inverse bind matrices. Joint and weight attributes associate vertices with those joints. Animation channels select target nodes and properties, while samplers supply times, values and an interpolation mode. [Khronos glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#skins).
- [design] The loader limits supported attribute combinations, counts and weights. Clip bookkeeping, joint controls, IK limits, ragdoll switches and ownership cleanup are NVForever policy. See [0.3 design](../design/code-mods-0.3.md).
