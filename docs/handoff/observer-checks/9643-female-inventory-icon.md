# Does a female player see an armour's female inventory icon, and an icon set by script?

Priority: P3
Needs: any save, a person at the keyboard, screenshots of the Pip-Boy, xNVSE and JohnnyGuitarNVSE
Spec: #9643, [item-fields.md](../../spec-notes/item-fields.md) §2.1

Ours shows a female player the armour's `ICO2` in every item menu, falling back to `ICON`
when it has none [hypothesis]. A path from `SetTexturePath` replaces `ICON` only, so an
armour with an `ICO2` keeps that for a female player [hypothesis]. A path from
`SetBipedIconPathAlt` replaces the icon of the sex it names.

`GamblerFHat01` (0010EA80) has different pictures in the two fields; the Cue Ball
(0002B41F) is a misc item.

1. As a male player: `player.additem 0010EA80 1`, `player.additem 0002B41F 1`. Screenshot
   both in the Pip-Boy's ITEMS.
2. `player.SexChange 1`, open the Pip-Boy again: the hat's icon? Repeat with a save whose
   player was made female, in case SexChange alone does not reach the menu.
3. Female: the hat in a container's list, in barter and (damaged) in the repair menu: the
   same icon as in 2?
4. `SetTexturePath` with the Stimpak's icon path (`GetTexturePath 00015169`) on the Cue
   Ball and on the hat: which of the two change, for a female and for a male player? Does
   an open Pip-Boy change at once or when opened again?
5. `SetBipedIconPathAlt` with that path, sex 1, on the hat: the icon for each sex? Then with
   an empty path: the male icon, or none?
6. Save, load in the same run, and load after a restart: which set icons are left?

Report the icon seen at each step.
