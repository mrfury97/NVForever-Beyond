# Do loose objects stop on CollisionMarkers, with and without a layer?

Priority: P3
Needs: a save next to a CollisionMarker without XTRI (the Goodsprings box 0x00176AD0) and
one with XTRI Actor Zone (Point Lookout's 0x0100DD79 in `DLC04Mansion01`, Fallout 3 GOTY or
TTW); a person at the keyboard; screenshots.
Spec: #7227; docs/spec-notes/physics.md §4.1.1.

**What NVForever does now.** A CollisionMarker without XTRI is on the Invisible Wall layer
and stops loose bodies as well as actors [hypothesis, physics.md §4.1]. One with XTRI
Actor Zone stops the character controller and no loose body [documented: GECK wiki
"Collision layer", ACTOR ZONE, "Actors cannot go through this, but everything else can",
as quoted in #7227].

**Steps.** For each marker: stand beside it, drop a light clutter item (a tin can) and a
heavier one (a crate) so it falls onto the marker's top or against its face (grab and
release, or `PlaceAtMe` above it). Report whether each one stops on the marker or passes
through, and whether the player can walk through it.
