# What do an Observe Combat onlooker's package and procedure read, and does it have to run first?

Priority: P3
Needs: a save near an NPC on an Observe Combat package; unattended (console reads sampled
every game loop) with a fight started by script, or a person at the keyboard to start it
Spec: #7376, [packages.md](../../spec-notes/packages.md) §7.6b

In the recordings, onlookers in procedure 9 OBSERVE_COMBAT read IsInCombat 0
[observed: npc-behaviour-compare.md §11, `hv_knights` and `geckos`, 606 samples]. Those
samples do not say what GetCurrentAIPackage read meanwhile, or whether the onlookers had
run from the fight before they read 9.

Ours since #7376: a spectator that runs from a fight within 600 units of it, or watches it
from the spot it ran to, reads GetCurrentAIProcedure 9 and IsInCombat 0
(`AiPhase::ObservingCombat`), and its GetCurrentAIPackage keeps the type of its own package
underneath. Only an actor that `social.fleeing` holds reads 9: one watching from 600 to
1,500 units that has not run reads its package's procedure [design]. Whether the original
reads 9 SPECTATOR as the package, and whether onlookers that have not run read
procedure 9, is not known [hypothesis].

In the original: find an NPC whose package allows Observe Combat (read
`GetCurrentPackage` first; Easy Pete had none at noon on 2026-11-01, see observer check 60
in [observer-checks.md](../observer-checks.md)). Start a fight with a placed creature
(`PlaceAtMe NVCrCazador`, the player in god mode) about 1,200 units from the NPC, then
bring it closer in steps of about 100 units every few seconds. Sample every game loop the
NPC's distance to each fighter, `GetCurrentAIProcedure`, `GetCurrentAIPackage`,
`IsInCombat` and its position.

Report:

1. what GetCurrentAIPackage reads while GetCurrentAIProcedure reads 9 (9 SPECTATOR, the
   package's own type, or something else);
2. whether the NPC reads procedure 9 while the fight is 600 to 1,500 units away and it has
   not moved, or only once it has run (and at what distance it set off).

Observer check 60 asks the distance and what the spectator does; the same run can answer
both.
