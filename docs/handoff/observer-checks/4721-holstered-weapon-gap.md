# Does a holstered pistol or stick of dynamite hang clear of the right thigh in the original?

Priority: P3
Needs: a save with the player in the open (Goodsprings, outside the Prospector Saloon, in
daylight); a person at the keyboard; screenshots from the side and from behind; no add-on
Spec: #4721, [actors.md](../../spec-notes/actors.md) §9.2, [animation.md](../../spec-notes/animation.md) §9.3

A player saw, in NVForever's third person, a holstered pistol and a holstered stick of
dynamite hang beside the right thigh with a short gap out from the body, the same in
underwear and in leather armour [observed in NVForever: #4721, screenshots]. The holster
clips put the `Weapon` node there: `1hpholster.kf` holds it at (1.7, −2.2, −15.6) under
`Bip01 Pelvis`, `1gtholster.kf` at (2.4, 0.2, −14.6); posed with `mtidle.kf` that is about
8 units off the right thigh bone's line (pistol 8.8, dynamite 7.5), where NVForever draws
it [observed: #4721, Fallout - Meshes.bsa, `hand_probe`]. NVForever hangs the model at
holster bone ∘ the holster clip's `Weapon` place ∘ the model root's own transform ∘ the
shape (`player_body::held_model_root`, `weapons::spawn_model`) [hypothesis: the original
attaches the model the same way, and shows the same gap; unmodded New Vegas has no holster
models].

In the original, third person, unarmed then with each weapon equipped and holstered
(`player.additem` and equip, then put it away):

1. the 9mm Pistol, in the Vault 21 jumpsuit or underwear and in Leather
   Armor;
2. a stick of Dynamite, the same two outfits;
3. one rifle (the Varmint Rifle), for the back.

For each, a screenshot straight from the right side at the hip's height (`tfc` and the
free camera, or the third-person camera swung round), and one from behind. Report whether
the weapon touches the hip or thigh, and if not, how wide the gap is against the weapon's
own size in the frame. Then take the same shots in
NVForever at the same spot with the same items; the two sets side by side settle whether the
gap is the data's (no engine change) or ours.
