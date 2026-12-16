# Do companions take up a coward's scripted fight, and does console reputation undo the Powder Gangers' enmity?

Priority: P2
Needs: (a) a game where VMS29a (Birds of a Feather) has not started, with Boone and ED-E hired, at the Silver Rush door (FreesideSilverRush); (b) a save after Ghost Town Gunfight (VMS16) done on Goodsprings' side, ED-E hired, near the NCR Correctional Facility; console
Spec: #6091; `crates/fnv-game/src/awareness.rs` `Game::harmless_scripted_foe` and the teammate rule in `Game::hostility`; docs/design/followers.md §3

NVForever now (since #6091): a teammate leaves alone an actor whose only fight with the
player is a StartCombat on a player it would otherwise leave alone (no grudge, no hit by
the player, its records and the player's crimes leave the player alone) and that flees
from every fight (Cowardly). That fight is not extended to the teammates either
[design: the Silver Rush intro's customer, given a StartCombat on the player by INFO
0x0012423E only so that he runs out (#2520); before, Boone and ED-E shot him and then fought the Van
Graffs who took up his fight, observed in a player report and reproduced on main by the
smoke scenario `companion-silver-rush-intro-calm`]. A brave actor a script sets
on the player (General Oliver, observer-checks.md question 217) is still fought.

The Powder Gangers [observed: FalloutNV.esm, `fnvtool script decompile`]:
VFreeformNCRCFScript (SCPT 0x000D704B) makes the NCRCF and Powder Ganger factions
(NCRCFPowderGangerFaction, PowderGangerFactionNV) enemies of the player once, when the
Powder Ganger reputation (RepNVPowderGanger) reaches Vilified, and never undoes it (a
script variable remembers it was done); Ghost Town Gunfight's (VMS16) stage 70 does the
same for the Goodsprings gang (GoodspringsPowderGangFaction). Nothing in the masters turns either back
when the reputation rises, so NVForever keeps both enmities after a console
`SetReputation`, and ED-E (Unaggressive; EyebotFaction, DontTazeMeBroFaction) fights the
gangers only because they would attack the player. Whether the original does more is
not known.

In the original:

1. Silver Rush, Boone and ED-E following, VMS29a not started: stand still inside the
   door and watch the intro to its end (the customer `00124121` runs out after his
   `startcombat player`). Does Boone or ED-E fire at the customer? Does any Van Graff
   (Jean-Baptiste `0010D8E5`, a thug) turn on Boone, ED-E or the player? `GetStage VMS29a`
   afterwards.
2. Repeat with only Boone, then with only ED-E.
3. Powder Gangers: in a save where `GetReputationThreshold 001558E6 2` reads 6 and the
   NCRCF gangers attack on sight, `SetReputation 001558E6 0 0` and `SetReputation 001558E6
   1 <scale>` (fame high, infamy 0). Wait an hour. Do the NCRCF gangers (and a named one
   inside, e.g. the doctor) still attack the player? `GetFactionRelation` of a ganger
   towards the player (console `prid <ganger>`, `GetFactionRelation player`).
4. In a fresh Goodsprings game, kill Joe Cobb's gang during Ghost Town Gunfight while
   seen, and note `GetReputation 001558E6 0` (infamy) before and after each kill: how much
   infamy does one kill of a hostile ganger give?

Report: for 1 and 2, who shot whom and the stage; for 3, whether the gangers stay hostile;
for 4, the infamy per kill. If companions do shoot the customer in the original, drop the
`harmless_scripted_foe` exception in `Game::hostility`.
