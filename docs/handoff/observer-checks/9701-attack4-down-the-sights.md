# Which clip does the original play for a shot down the sights with Attack4 on a rifle?

Priority: P3
Needs: a person at the keyboard, video; a mod that gives the Laser Rifle iron sights (a
first-person model with a `##SightingNode`), or a plugin of one's own for the Laser Rifle
0x00004336. Either way the tester's plugin sets "Don't Use 1st Person IS Animations" to off
Spec: #9701, [animation.md](../../spec-notes/animation.md) §9.5

`_1stperson` has `2hraimis.kf` and a down-the-sights form of every `2hr` attack but
`2hrattack4.kf`, the Laser Rifle's [observed: the file list of `Fallout - Meshes.bsa`].
NVForever plays the hip clip's motion of the gun over the sights' hold, so the gun kicks and
stays at the sights [design]. What the original does without the file is not known.

With that plugin loaded, aim (the arms go to the `2hraimis.kf` pose) and fire single
shots. Report whether, during a shot, the gun:

- goes to the hip pose and back (the hip clip as it is);
- stays at the sights and kicks (and how: compare with the Hunting Rifle's `2hrattack3is.kf`
  and the Varmint Rifle's `2hrattack8is.kf`);
- stays at the sights without moving.
