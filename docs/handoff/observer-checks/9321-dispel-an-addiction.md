# Does Dispel take an addiction off for good?

Priority: P2
Needs: unattended; any save with the player out of menus and not addicted
Spec: #9321, [aid-items.md](../../spec-notes/aid-items.md) §5.4

Tale of Two Wastelands' doctors cure addictions with nothing but `player.Dispel` on each
addiction spell of a form list [observed: its script's source, #9321]. Ours since #9321:
Dispel of a spell of type Addiction ends its effects and takes it out of the actor's spell
list, as RemoveSpell does [hypothesis]. Other permanent effects stay [hypothesis].

In the original, with the console closed and the game running between the steps:

1. `player.AddSpell WithdrawalJet`. After a few seconds log `player.IsSpellTarget
   WithdrawalJet`, the Agility and Charisma (`GetAV`), and `player.HasSpell WithdrawalJet`
   where an extender has it.
2. `player.Dispel WithdrawalJet`; log the same values at once and after about five seconds.
3. Look at the Pip-Boy's STATUS, Effects page: is the addiction still listed?
4. Save, load that save, and log the values again: does the withdrawal come back?
5. The same from step 1 with `player.DispelAllSpells` in place of Dispel.
6. The same with a radiation sickness stage's actor effect (a spell of type Disease that
   the engine gives) and Dispel: does it end, and does it come back?

Adding the first addiction by taking a chem opens a message box, which pauses the game;
AddSpell avoids it [hypothesis]. Report each value before and after.
