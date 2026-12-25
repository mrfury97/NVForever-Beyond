# Which way do JIP's RotateAroundPoint and SetAngleEx turn a reference?

Priority: P3
Needs: any save in an interior, xNVSE and JIP LN, unattended (console output only).
Spec: #9109, docs/spec-notes/jip-physics-13.md §4.

NVForever takes the angles as a reference keeps its own: clockwise from above for a
positive Z, the order of docs/spec-notes/world.md §4 [hypothesis]. RotateAroundPoint turns
the place and what is drawn as one body, SetAngleEx's method 2 turns about the axes the
reference is drawn with and method 3 about the world's.

Steps, on an XMarker placed for the test (positions and angles read back with GetPos and
GetAngle after each):

1. At (100, 0, z), angles 0: `RotateAroundPoint 0 0 z 0 0 90`. NVForever: (0, -100, z),
   angle Z 90. This is the first part of the probe `w4c_b4_07_jip13_move_rotate`
   (`tools/capture/nvse/catalogs/wave4c_extenders.json`), whose answer is not recorded.
2. At (100, 0, z): `SetAngleEx 10 20 30`, then `RotateAroundPoint 0 0 z 0 40 75`.
3. `SetAngleEx 10 20 30`, then `SetAngleEx 0 40 75 2`; the same with 3.
4. `SetAngleEx 0 0 90 1`, then GetAngle Z and `GetAngleEx x y z 1`: does method 1 take the
   angles GetAngleEx's local form gives (the sign reversed), or the stored ones? NVForever
   stores Z 90.

Report every value read back.
