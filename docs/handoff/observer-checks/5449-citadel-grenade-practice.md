# What does a Use Weapon package with target 1 "Weapons: None" (object type 23) make its actor use: the Citadel's grenade practice?

Priority: P3
Needs: Tale of Two Wastelands on the original (or Fallout 3 itself), the Citadel courtyard
(CitadelWorld, The Citadel Courtyard) at midday; video or screenshots; a person at the
keyboard or the console
Spec: #5449, #3668, [use-weapon.md](../../spec-notes/use-weapon.md) "Target 1 weapon-type
codes (21, 22; 23 left open)"

Object type 23 ("Weapons: None", xEdit's label) is target 1 of 32 of the 52 vanilla Use
Weapon packages whose target 1 is an object type. It covers the Citadel initiates' rifle,
handgun and grenade practice. NVForever reads 23 as "no weapon named": the actor uses the
gun it draws [open: use-weapon.md]. On main (2026-12-03, TTW 3.4, 45 s at 12:00)
[observed: our run log]:

- CitadelBrotherhoodInitiate02REF (`CitInitiatePracticeRifleBASE`) fires its Laser Rifle
  at its target, and CitadelBrotherhoodInitiate01REF (`CitInitiatePracticeHandgunB0x24`)
  fires its Plasma Pistol at its target.
- FragPracticeRef 0x0A023178 (`CitInitiatePracticeGrenade0x24`, target 2 0x0A03D358,
  Always Hit, Do No Damage) fires its **Assault Rifle** at the grenade target. Its object
  script 0x0A023175 keeps one Frag Grenade (WeapGrenadeFrag 0x00004330) in its inventory
  every frame [documented: the script's compiled text]. The practice's name and that
  script suggest it throws grenades in the original [hypothesis].

In the original, watch the courtyard for a few minutes at midday:

1. Does FragPracticeRef (the initiate at the grenade range, near KnightTrainGrenadeMARKER01)
   throw Frag Grenades at the target, fire a gun, or do nothing? If it throws, do the
   grenades explode, and how often does it throw?
2. Do the rifle and pistol initiates fire at their targets (bolts or tracers seen), and
   with which weapon each? Do they stop after a few volleys, or go on round after round,
   and how long is the pause between the end of one round and the next? (NVForever
   starts the package over at the next package choice, about 10 s; use-weapon.md §5.)
3. If the console is at hand: click FragPracticeRef and `GetEquippedObject 5` while it
   practises, to see the equipped weapon.

Report what each initiate holds and does. If FragPracticeRef throws, the 23 reading
becomes "the weapon the package's location and the actor's inventory suit" or similar,
and the answer goes into use-weapon.md.
