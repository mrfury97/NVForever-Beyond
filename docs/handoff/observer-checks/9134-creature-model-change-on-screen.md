# Does a creature on screen change its body when SetCRESkeletonModel or ToggleCreatureModel runs?

Priority: P3
Needs: any save with a creature in view (a gecko near Goodsprings); JIP LN NVSE
installed; a person at the keyboard; the console; screenshots before and after
Spec: #9134, [actors.md](../../spec-notes/actors.md) §10.7

Replacer mods call these from script-runner files before the world loads, and there the
new skeleton and model list are drawn (#9134). Ours: a creature already drawn keeps the
body it was drawn with until it is drawn again (its cell loaded anew, a load)
[design; hypothesis: the original builds the 3D from the base when the reference loads].

In the original, with a gecko in view: `ToggleCreatureModel "<one of its NIFZ models>" 0
<its base>` (the console's `GetCreatureModels <base>` lists them; the base from
`GetBaseObject` on the picked reference). Screenshot. Then leave the cell and come back
(or save and load), screenshot again. Repeat with `SetCRESkeletonModel <base>
"creatures\<another creature's folder>\skeleton.nif"` and watch whether its idle changes.

Report whether the part disappeared (and the skeleton changed) at once, only after the
cell reload, or only after the load.
