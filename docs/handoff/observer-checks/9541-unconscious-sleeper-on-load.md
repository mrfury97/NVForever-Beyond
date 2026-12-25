# Does an actor its OnLoad block makes unconscious lie on the furniture of its Sleep package?

Priority: P3

Needs: Tale of Two Wastelands (or Fallout 3 with Broken Steel) for (a), a save before the
end of the main quest; any Fallout: New Vegas save and a small test plugin for (b) to (d).
Unattended, with a screenshot of each.

Spec: #9541, [unconscious.md §5.2 rule 6a](../../spec-notes/unconscious.md).

What NVForever does now [hypothesis]: an actor whose own OnLoad block calls
`SetUnconscious 1`, and whose current package is a Sleep on furniture within 256 units, is on
that furniture from the first frame, without walking there, and again after a load. An actor
made unconscious in any other way stays where it stands. How the original orders the
package's furniture and OnLoad is not known.

In the original:

- (a) Start Broken Steel (`DLC03BS1`) and wake in the Citadel. Does `DLC03SarahREF` lie on
  her bed in the first frame shown? Read `GetSleeping`, `GetSitting`, `GetUnconscious`,
  `GetCurrentAIPackage` and `GetPos` X, Y and Z on her, then save, load and read them again.
- (b) An NPC placed 45 units from a bed, with one Sleep package near that bed (radius 0) and
  an OnLoad block that calls `SetUnconscious 1`. Enter the cell through a door: the same
  readings, in the first second and after 30 s.
- (c) As (b), the NPC placed 200, 400 and 1000 units from the bed: from what distance does
  it stay standing, if from any?
- (d) As (b), but unconscious from a GameMode block 1 s after the load, and from another
  reference's script, before it has reached the bed: does it stand, or go to the bed?

What to report: if (b) shows the NPC standing, the rule goes and Sarah's case needs another
cause; if (c) shows it lying from any distance, the 256 units go; if (d) shows it lying, the
rule covers every unconscious actor with such a package, not only OnLoad's.
