# Does the original play a weapon's Hand Grip clip in first person?

Priority: P2 (every weapon with a non-default Hand Grip, about 31 in the masters, is held
by it at the hip)
Needs: a save with the pre-order Grenade Rifle (WeapPreordGrenadeRifle 0x001735E4) and one
other weapon with a non-default Hand Grip (any `2hr`/`2ha` weapon whose WEAP DNAM Hand Grip
is HandGrip1–3), a person at the keyboard, screenshots at the default fields of view.
Spec: #5443; docs/spec-notes/weapon-data-fields.md §7, animation.md §9.11.

## What NVForever does now

Since #5443 the first-person arms rig plays the weapon's grip clip
(`_1stperson\<prefix>handgrip<n>[_<name>].kf`) over its aim, as the third-person body does
(`player_body.rs` `grip_clip`). [documented: GECK wiki Weapons calls the field "a hand pose
animation for 3rd person"] [observed: the `_1stperson` folder ships the same grip clips as
`_male`; the frag mine's first-person frames match `_1stperson\1lmhandgrip1.kf` played over
`1lmaim.kf`, animation.md §9.11] [hypothesis: the original plays every weapon's grip clip in
first person, not only the Land Mine type's].

## Steps in the original

1. Equip the Grenade Rifle (pre-order) in first person, stand still, hip pose. Screenshot.
2. The same for a second weapon with a non-default Hand Grip, and for a weapon of the same
   type with the DEFAULT grip (for comparison).
3. In NVForever, the same frames:
   `NVF_PLAY_TEST_EQUIP=001735E4 NVF_PLAY_TEST_CONTROL=3:weapon NVF_PLAY_TEST_SHOTS=7:gr_hip.png --cell Goodsprings --pos=-61000,4500,8500 --play`,
   and the log line `player First rig: hand grip …` naming the clip played.

## What to report

Whether the left hand and forearm sit as NVForever's do with the grip clip (then the
hypothesis holds), or as its type's default hold (then the grip is third-person only, and
#5443's cause is elsewhere: the field of view, the first-person model).
