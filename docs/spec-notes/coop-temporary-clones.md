# Co-op temporary clones (#9436)

Temporary clones and the record a retired one leaves in a save are described in
[temporary scene bases](temporary-scene-bases.md).

- Every game numbers its own clones, so a clone's number means another form, or none, in
  another game. References, items, looks, drops and destruction of a clone stay in the game
  that made it [design].
- Created references of two games can have the same number. While this game's own clone is
  live at a number, the other game's changes, poses and carries for that number leave it
  alone. A pickup refusal that names a clone takes nothing from this player [design].
- A reference placed at a retired clone's number replaces that record, only once it is
  placed. A clone deleted since the game was started or loaded counts as retired for the
  other game's new reference, and for nothing else it sends. The guest's kept solo world is not touched, so a save still holds the record
  ([co-op saves](../design/coop-save.md)) [design].
