# Does the original turn a replacement Pip-Boy arm's needle, tab knob and scroll wheel?

Priority: P3
Needs: the original with the console; a mod that remeshes `meshes\pipboy3000\pipboyarm.nif`
(note which, and its version); screenshots; a person at the keyboard
Spec: #9502, [pipboy.md](../../spec-notes/pipboy.md) §2, "The needle and knobs"

Ours: a replacement's `RadNeedle`, `TabKnob` and `ScrollKnob` shapes turn as the game's own do
when they are rigid and their vertices lie about the same pivot and turning axis; a skinned
shape, or one off its pivot or on another axis, stays still. That the original turns a
replacement's controls at all, by their nodes' names whatever the mesh, is a [hypothesis].

**In the original**, with the replacer:

1. `player.setav radiationrads 0`, raise the Pip-Boy, shoot; the same at 500 and 900. Does the
   needle move, and to the same places on the dial as without the mod?
2. On STATS, go through the five tabs, one shot each. Does the tab knob turn, and about its own
   middle?
3. On ITEMS with a long list, hold the down key and shoot a few times. Does the wheel turn?
4. If you can, the same with a replacer for which NVForever's log says "left still": does the
   original turn that control, and about which point? The answer says whether the original
   turns the named node rather than the shape.

**In NVForever**: the same steps, with the log's "pipboy: … bound at …" and "pipboy: … left
still: …" lines, which name the model's file and the archive or mod folder it is from.
