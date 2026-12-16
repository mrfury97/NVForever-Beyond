# How does fGameplayImpulseMultBiped change the distance a body travels?

Priority: P2
Needs: a person at the keyboard, console, video and a save before a repeatable fatal hit on an NPC on level ground
Spec: #7844, [projectile-biped-impulse.md](../../spec-notes/projectile-biped-impulse.md)

[design] NVForever scales the push in proportion to the setting at impact.
At zero it skips the push. The stock value alone does not establish that rule.

1. In the original game, load the save and enter
   `SetNumericGameSetting fGameplayImpulseMultBiped 0`. Check the value
   with `GetNumericGameSetting fGameplayImpulseMultBiped`.
2. Record the same NPC falling after the same shot. Measure how far the
   body travels from the starting point against fixed landmarks.
3. Reload and repeat with 0.04 and 0.4. Keep the weapon, hit location,
   viewpoint and distance fixed. Repeat each trial to check variation.

Report:
- the value read back and distance travelled in each trial, with video;
- whether there is any push beyond the fall at zero and whether larger
  values consistently move the body farther.
