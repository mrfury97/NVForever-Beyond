# The drinking contest in the world

NVForever's own mini-game [design; the original game has no drinking contest], one of the Extra
co-op games. The rules and the stake are in [the spec note](../spec-notes/drinking-contest.md);
this page covers where its pieces stand in the Prospector Saloon (`goodsprings`).

**Code.** Rules `crates/fnv-game/src/drink_contest.rs`, prop `drink_table.rs`; screen
`engine/nvf-play/src/drink_contest.rs`, world side `drink_world.rs`, stake page, invitation and
the host's rules `drink_coop.rs` and `engine/nvforever/src/coop/drink.rs`; the win shot's camera
and light `engine/nvforever/src/drink_stage.rs`.

**The prop.** A whiskey bottle stands on a $100 NCR bill on the bar counter, at the counter's
short end by the side wall, a hand's width in from the wall [design].
- The counter is the saloon's reception desk pieces and its curve, which meets a wall at the end
  [observed: `fnvtool world refs --cell GSProspectorSaloonInterior` for the placed reception
  desk pieces, and `fnvtool nif decode` of their models, 2026-11-12].
- Its top, from `fnvtool phys cell` rays, 2026-11-12 [observed]: the rays hit the curve's collision
  at 3528.1 over the end; the wall's face is at x -19.8; the customers' face of the counter is at
  y -562.4.
- The bill lies at (-38, -515), 0.15 over the top. The bottle stands 0.1 over the bill.
- The pieces are made under fixed numbers when the saloon is loaded and the row is on; with it
  off they are disabled.

**The marks.** Up to four drinkers stand a step back from the counter, facing across it toward the
bottle [design: like standing at a bar]. Slot 0 stands by the straight run; slots 1 to 3 stand
round the curve, slot 3 clear of the stool at the curve's far side.

| slot | feet (x, y) | heading |
| ---- | ----------- | ------- |
| 0 | (-125, -620) | 0.42 (24 deg) |
| 1 | (-205, -570) | 0.89 (51 deg) |
| 2 | (-245, -510) | 1.40 (80 deg) |
| 3 | (-300, -470) | 1.05 (60 deg) |

Marks by the side wall pulled the third-person camera, 40 right of the shoulder, in against the wall
and the view ran along it [observed: a test frame, 2026-11-13]. `fnvtool phys cell`, 2026-11-13
[observed]: a character dropped on each mark stands on the floor at 3456.7; the camera's two legs
from each mark meet nothing; the level ray along the heading first meets a wall 339 to 468 away.
The unit test `the_contest_view_sees_every_drinker_across_the_counter_and_none_faces_a_wall`
(`drink_world.rs`) checks these against the counter's outline.

**Passing out.** A drinker who passes out is tipped straight backwards, away from the counter, onto
open floor [design].

**The win stage.** The winner dances at (-60, -700), south-east of the marks, facing the one win
camera [design]: the camera stands 150 out and 160 up, looking at the chest, with a soft fill
light between. The stage is more than 60 from every mark and from where each body falls;
`fnvtool phys cell`, 2026-11-13 [observed]: at the stage a character stands on the floor at 3456.7,
nothing is within 60 at the waist but the wall's end, and the line from the chest to the camera is
clear.

**Smoke tests.** `drink-contest-solo` (the gate, the stake page, a contest against the NPCs, the
win shot) and `drink-contest-coop-invite` (an invitation in a session, answered by nobody),
in `tools/smoke/scenarios/`.

**Caps.** [design] A contest led by a guest may include the host only at stake 0: the host's game
declines a guest's invitation with a stake above 0, and the host's guard drops a guest leader's
`Snap` and `Over` for a contest above stake 0 that includes the host, so no guest decides who
wins the host's caps. The pot is the stake of every player in the contest; an NPC puts nothing in
and a player whose caps do not cover the stake does not take part [design].
