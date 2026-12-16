# What do ResurrectActor 0 and 1 do to a placed actor's items and to a leveled actor's picks?

Priority: P2 (steps 1 and 2 answered; step 3, the leveled actor, is open)
Needs: any save with a placed, unimportant NPC in reach (a Goodsprings settler, say);
unattended (console reads) or a person at the keyboard; a screenshot after each raise
for the leveled actor's looks
Spec: #7395, [resurrect.md](../../spec-notes/resurrect.md) §2 and §2a (items)

Ours since #7395:

- `ResurrectActor 0` gives a reference its record's items again, rolled anew, and what
  scripts gave it is gone, placed or created at run time alike [observed: steps 1 and 2,
  below]. rs1's Ringo, raised with 0, kept a given Stimpak; that stays unexplained.
- `ResurrectActor 1` rolls nothing: a leveled actor keeps the pick it had (record, sex,
  looks, items) [hypothesis]. Both captures raised `GSSettlerAAM` (no TPLT, no CNTO), so
  neither shows a leveled pick. The owner's 2026-10-17 note, "resurrect rerolls any level
  list", names no flag.
- The SetAV part of `ResurrectActor 0` is observed (steps 1 and 2). The AddSpell part
  rests on t4b_07, reported in #7395 and not committed [hypothesis].

In the original:

1. **Placed reference, flag 0.** On the placed NPC: `AddItem Caps 123`,
   `SetAV Variable05 1`, `AddSpell JasonBrightGlowSpell`, then `GetItemCount Caps`,
   `GetAV Variable05`, `IsSpellTarget JasonBrightGlowSpell`. `KillActor`,
   `ResurrectActor 0`, read the three again. Do it once more with an item of its own list
   taken from the corpse before the raise, and read that item's count.
2. **Created reference, flag 0.** The same on `PlaceAtMe GSSettlerAAM 1`.
3. **Leveled actor, both flags.** `PlaceAtMe LvlNCRTrooper 1` (or any leveled actor list).
   Read `GetBaseObject`, `GetIsSex Female`, `GetEquippedObject 5` and a screenshot of
   the face. Then `KillActor` and `ResurrectActor 1`, and read them again. Repeat the
   kill and raise five times with flag 1, then five times with flag 0.

Report every read. Step 1 against step 2 says whether the item reset depends on how the
reference came to be. Step 3 says whether flag 1 keeps the pick (base, sex, weapon and
face the same every time) and whether flag 0 rolls it again.

## Steps 1 and 2 answered; step 3 not (2026-12-13, batch o43, #7739)

[observed: console reads through nvf_capture, `tgm`]

1. Placed Easy Pete (EasyPeteRef 0x00104C80), flag 0: 3 caps and Variable05 0 at the
   start; 126 and 1 after `AddItem Caps 123` and `SetAV Variable05 1`; the same after
   `KillActor`; **4 caps and Variable05 0** after `ResurrectActor 0`. The gift and the
   SetAV are gone, and his own list was rolled again (3, then 4 caps).
2. `PlaceAtMe GSSettlerAAM`, flag 0: 3 and 0, then 126 and 1, the same while dead, then
   **0 caps and Variable05 0**. Its own 3 caps were not given back this time (a new roll
   of 0, or the list not made up again [hypothesis]).

So the reset does not depend on how the reference came to be; ours resets both alike
since this answer. `AddSpell JasonBrightGlowSpell` read `IsSpellTarget` 0 on Pete before
and after, so the spell part is not settled.

3. Not answered. `PlaceAtMe LvlNCRTrooper` raised five times with each flag read dead 1
   then 0 each time and `GetIsSex Female` 0 throughout, but the probe for
   `GetBaseObject` and `GetEquippedObject 5` did not compile in three tries, and the
   trooper stood behind the camera in the screenshots. A new try needs a probe that
   keeps the base form in a `ref` variable before formatting it, and the camera turned
   to the actor.

## Step 4, added 2026-12-14: rs1 again

rs1 (2026-10-17) raised placed Ringo (GSRingo, 0x00104C7D, GSGasStation) with
`ResurrectActor 0` and saw him keep given Stimpaks; o43 saw Easy Pete lose given caps under
the same flag. Ours follows o43, and the smoke scenario `resurrect-actor` marks its rs1
check KNOWN until this is read. Repeat rs1 as its scenario does: `RemoveAllItems`,
`AddItem 00015169 3`, `KillActor`, take one Stimpak from the corpse (`RemoveItem 00015169
1`), `ResurrectActor 0`, then `GetItemCount 00015169` and `GetItemCount Caps001`. Report
both counts, and whether Ringo's own record lists Stimpaks (`fnvtool esm decode`).
