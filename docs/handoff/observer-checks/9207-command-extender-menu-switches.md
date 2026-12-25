# What do ToggleItemQuantitySuffix and ToggleContainerMenuItemTransfer do to the menus?

Priority: P3
Needs: any save with the console; Command Extender installed; a person at the keyboard;
screenshots of the container, barter and inventory lists
Spec: #9207, [ext-small.md](../../spec-notes/ext-small.md) (§3, the row for the two
commands and the paragraph "[design, #9207]" below the table)

The two commands take a `state`; NVForever reads 1 as off and 0 as on [hypothesis: their
pages name the state, not which value is which]. Ours (`crate::menu::sync_ext_switches`,
`MenuModel::quantity_suffix`, `MenuModel::transfer_off` in nvf-play):

- ToggleItemQuantitySuffix 1: every item list (container, barter, inventory, the Pip-Boy's
  items) shows names without the "(n)" count [design: all lists alike].
- ToggleContainerMenuItemTransfer 1: in the container menu nothing moves either way, no
  "How many?" prompt opens and no message is shown [design: silent]; barter and the
  inventory are not affected [design].

In the original, from the console: `ToggleItemQuantitySuffix 1`, then open a container,
the Pip-Boy's items and a merchant's barter menu, each with a stack of more than one.
Then `ToggleItemQuantitySuffix 0` and `ToggleContainerMenuItemTransfer 1`, open a
container and try to take one item, a whole stack, Take All, and to store an item; try a
barter too. Then `ToggleContainerMenuItemTransfer 0`.

Report: with each value, whether each list shows the "(n)" counts (a screenshot of each);
with the transfer off, whether anything moved, whether a prompt or a message showed (its
words), and whether barter was affected. Also whether 1 or 0 is the value that turns each
off.
