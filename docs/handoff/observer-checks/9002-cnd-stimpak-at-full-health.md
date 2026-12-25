# Does the CND page use a Stimpak on the body at full Health while a limb is hurt?

Priority: P2
Needs: any save outside Hardcore with a few Stimpaks, a console, a person at the keyboard;
one screenshot of the CND page before the press.
Spec: #9002; docs/spec-notes/pipboy.md (STATS, "Using them on CND"); aid-items.md §3.

What NVForever does now (`engine/nvf-play/src/pipboy/stats/model.rs` `refusal_with`):

- At full Health the CND page's Stimpak hint is dim, and S or a click on it does not use a
  Stimpak on the body, even when a limb is hurt or crippled ("health is full") [design:
  owner's request 2026-10-23; the player's Aid at Full Health tweak lifts it, after Stewie's
  Tweaks `bAllowAidAtMaxHealth`, whose name suggests the original refuses too
  (hypothesis)].
- The same Stimpak used from the ITEMS list at full Health is used, and gives every limb a
  sixth of what it restores (`fnv_game::aid::PARTS_LIMB_SHARE`, [design]).
- A Stimpak aimed at one hurt limb (keys 1-6 or a click on the limb) is used whatever the
  Health [design, #3431].

A player at full Health with the torso at 88 found the dim hint and wrote that no aid
heals (#9002). In the original, outside Hardcore:

1. `player.DamageAV EnduranceCondition 30`, Health full (`player.GetAV Health` equals the
   maximum). Open STATS > CND. Is the "(n) Stimpak" hint dim or lit? Press S (or click the
   hint): is a Stimpak used (count drops), and does the torso's bar rise?
2. The same with the torso crippled (`player.DamageAV EnduranceCondition 100`).
3. With Health full and every limb whole: is the hint dim, and does S do anything?
4. With Health full and the torso hurt, select the torso and press S: used or not?

Report dim or lit, used or not, and the torso's condition after (`player.GetAV
EnduranceCondition`) for each.
