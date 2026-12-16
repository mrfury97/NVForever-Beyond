# Who meets the player at Nipton once Vulpes Inculta was killed on the Strip?

Priority: P3
Needs: a save on the Strip with Benny dead and the Platinum Chip carried, Nipton never visited (Vulpes not yet met anywhere); unattended runs can work for the console reads, a person at the keyboard or screenshots for who walks out at Nipton
Spec: #6064; docs/spec-notes/nipton-vulpes-greeting.md §4

NVForever now: the Strip's Vulpes (VVulpesIncultaStripRef) and Nipton's (vLegionaryVulpesIncultaREF 0x0013BF5B) are separate references; Nipton's code box (SCPT 0x0016B08D) enables 0x0013BF5B, or 0x001547C2 when global 0x001599CC is 2 or 3 [documented: FalloutNV.esm]. That the Strip Vulpes's death sets that global, and that 0x001547C2 is Gabban, is [hypothesis]. A player who killed Vulpes on the Strip met Vulpes at Nipton in NVForever [reported: #6064].

In the original:

1. Load the save. Before anything else, read `getglobalvalue 1599CC` (or `show` on its editor ID) and `getstage vMojaveGhost`.
2. Leave the Tops so the Strip's Vulpes walks up (VStreetEventStarterScript). Read `1599CC` again once he has spoken, then kill him (a weapon, or `VVulpesIncultaStripRef.kill` from the console). Read `1599CC` and `getstage vMojaveGhost` once more 5 s later.
3. Travel to Nipton by the south road (`coc` to the south road, or fast travel to the Mojave Outpost and walk). As the Legion comes out, `prid 1547C2` and `getdisabled`, then `prid 13BF5B` and `getdisabled`, and report the editor ID and name of 0x001547C2's base (`getbaseobject`).
4. Report who walks out and talks: Vulpes or another legionary, with a screenshot.

Report: the global's value at each step, the two references' disabled state at Nipton, 0x001547C2's base, and who greets the player.
