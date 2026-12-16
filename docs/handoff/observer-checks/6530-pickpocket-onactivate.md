# Does sneaking E on a living actor with an OnActivate block pickpocket, or run the block?

Priority: P2
Needs: a person at the keyboard; a save near Lucas Simms in Megaton (Tale of Two
Wastelands) or any living actor whose script has an OnActivate block; no add-on
Spec: #6530, [quick-loot.md](../../design/quick-loot.md)

Ours: sneaking, E on a living actor shows Steal and opens the pickpocket menu at once,
without running the actor's OnActivate block (`activate::activate` handles `Action::Steal`
before `script::activate_by_hand`); Quick Loot's pocket list follows that since #6530
[design]. Whether the original does the same, or runs OnActivate first (where a script that
withholds `Activate` would stop the theft), is not known [hypothesis].

In the original, crouch behind Lucas Simms (or another living actor whose script has
`Begin OnActivate`), press E, and report: the prompt shown, whether the pickpocket menu
opens, and whether anything the block does happens (a line, a greeting, a variable a
console `GetScriptVariable` can show). Repeat with a script that has no `Activate` in its
block if one is at hand. If the block runs first, `activate.rs`'s Steal branch and
`quick_loot::wanted` both change.
