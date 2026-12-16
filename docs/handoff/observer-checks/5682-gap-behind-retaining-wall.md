# Is there a gap in the ground behind the retaining wall at WastelandNV (-26 900, 50 550)?

Priority: P3
Needs: unattended is enough (console `cow`/`setpos`, `setangle`, screenshots with the window in front); no particular save
Spec: #5682; [world.md](../../spec-notes/world.md) (landscape and placed meshes)

Two co-op players reported "a hole in the world" on top of a long concrete wall beside a
ditch, around (-26 800, 50 700, 4 335) in WastelandNV cell (-7, 12) (0x000DAC66); one
thought it vanilla.

What the data has there [observed: `fnvtool world refs`/`world land` on FalloutNV.esm,
`fnvtool nif decode` of the meshes; the walls' frame below is +x along the wall, +y
away from its face]:

- The wall is three retaining-wall pieces in a row, heading 75°, at z 3 792:
  `rwstraightstonenosidewalk02NV` 0x000EC9E0 at (-26 695, 49 190) and 0x000EC9DD at
  (-26 960, 50 179), then the end piece `RWCapR01` 0x000F7A57 at (-27 225, 51 166). The
  straight piece's mesh is 1 024 long and 128 deep: its face at y 0, its cap on top at
  z +564 (world 4 356) from y 37 to 101, and behind the cap an alpha-tested sidewalk strip
  (SidewalkQuad01) sloping from z +548 at y 101 to z +528..535 at y 128, where the mesh
  ends with no back face. The mesh's back edge is at world z 4 320..4 327.
- Behind it the LAND drops into the ditch: its vertices behind the wall are on the
  plateau (about 4 310..4 340) about 200 units from the face and on the slope (about
  4 040) about 80 units from it, so the stored triangles between the two lie below the
  sidewalk's back edge.
- Five `SWSingleRubble` squares (0x000F5FD2..D7, a flat 256 × 256 quad of
  rockcanyonrubble01 at z +16, placed at z 4 304, so drawn at 4 320) cover that strip,
  centred 227 units behind the face, from 0x000EC9DD's x = -255 southward. Between their
  north end and the end piece, 0x000EC9DD's x from -255 to about -470, i.e. from about
  (-26 900, 50 460) to (-26 960, 50 680), nothing covers it.
- There the ground at the mesh's back edge is 30 to 80 units below it (x -256: 4 263;
  x -320: 4 239; x -384: 4 272; x -448: 4 289) and back up to 4 320 only 180 to 245
  units behind the face. With the square's other diagonal the depth is 0 to 56 units, so
  it does not depend on how the original splits its squares. The reported spot is
  0x000EC9DD's (x -461, y 290), right behind this stretch.

NVForever now: draws a dark V-shaped slit between the wall's top and the ground along
that stretch, the same with Smooth terrain on and off and with Blend meshes into ground
on and off (smoothing moves the ground at most 8 units, the blend only colours meshes
near the ground) [observed: frames from (-26 664, 50 621, 4 345), heading 255, pitch
-30, 2026-12-11]. Since the gap is in the data, the engine is left as it is
[hypothesis: the original shows the same gap].

In the original:

1. `cow WastelandNV -7 12`, then `player.setpos x -26664`, `player.setpos y 50621`,
   `player.setpos z 4345`, `player.setangle z 255`, look about 30° down at the wall's
   top. Screenshot.
2. Walk north-west along the wall's back edge from (-26 900, 50 460) to (-26 960,
   50 680), looking down at the edge. Screenshot where it is deepest, near (-26 920,
   50 520).

Report whether the ground there has a slit or gap below the wall's top (and how deep it
looks) or meets the wall's back edge, with the screenshots. If the original has it too,
#5682 closes with nothing to change.
