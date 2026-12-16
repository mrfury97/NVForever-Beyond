# Do the Atomic Wrangler's dealers stay on their dealer markers?

Priority: P3
Needs: any save that can `coc FreesideAtomicWrangler`; unattended runs work. For the open part: a save that can reach The Tops' casino floor or Red Rock Canyon.
Spec: #7147; docs/spec-notes/packages.md §Patrol

The two dealers run repeatable Patrol packages of two points [observed: FalloutNV.esm, `fnvtool esm decode`]:

- roulette, `AtomicWranglerDealer2REF` (0x00161506) on `VWranglerRouletteDealerDealPackage` (0x0017B41C): from NVRouletteDealerMarker01 reference 0x00161507 (FURN 0x0011FC5D, no XPRD) linked to the Roulette Table 0x00119E7E (ACTI). His own script (NVRouletteDealerScript2) adds RouletteDealerPackage0, then RouletteDealerPackage1 (Travel to his linked reference, the marker) 10 s apart and returns him to his list with `evp` 60 s later;
- blackjack, `AtomicWranglerDealerREF` (0x0011A4EC) on `VWranglerBlackjackDealerDealPackage` (0x00173988): from XMarkerHeading 0x00173987 linked to DealerMarker01 reference 0x00161504 (FURN 0x0011905E, no XPRD).

## Answered 2026-12-11

Observer run o38 (#7381, campaign `o38_wrangler_dealers`, save `nvftest`, `coc FreesideAtomicWrangler`, both dealers sampled every 30 game loops for one game hour, 09:24-10:24 at TimeScale 30, 240 samples; PR #7161's comments have the whole report) [observed]:

- **Blackjack dealer**: goes round, slowly. He sits on DealerMarker01 (GetSitting 4, under a package made at run time, FF001312, type 21) for about **0.32 game hours**, then takes his Patrol package again, stands, walks about 35 units to the heading marker, turns back and sits down on the marker 2-3 s later. Seen three times in the hour.
- **Roulette dealer**: never moves from (2681, 3241), his marker's point, and never sits (GetSitting 0 throughout). His package changes between the Patrol package and the two Travel packages about every 0.1 h (his script).

NVForever now (PR #7161, `fnv_ai::carry::Ai::arrived`, `PATROL_FURNITURE_STAY_HOURS`): a Patrol that goes round (repeatable, or a chain that loops) and reaches a furniture point with no XPRD holds there for 0.32 game hours [observed: this run], then goes on round; it gets on the furniture only when the point is the chain's last [hypothesis]. The census of 2026-12-11 (FalloutNV.esm and the DLCs) finds 27 such chains on 18 packages; the furniture is the last point in 24 of them (the casino dealers of The Tops, Gomorrah, the Ultra-Luxe, the Wrangler and Dead Money's hologram dealer; White Glove waiters' CounterLean; the Great Khans' WarmUpNearFire at Red Rock Canyon; the Legate's camp's push-ups and grinding wheels; the Fort's blacksmith). The other three: the roulette dealer, a Fiend's WallMarker and a Powder Ganger's DinerStool01L on DefaultPatrolWeaponDrawn.

## Still open

Whether the chain's last point is what decides that the actor gets on the furniture, and where the 0.32 h comes from (no field of the package, the references or the furniture holds it).

1. `coc` to The Tops' casino floor; `prid` vTopsBlackjackDealer01Ref. Report `getsitting`, `getcurrentaipackage` and `getpos x`/`getpos y` every 10 s for one game hour: does he hold on TopsDealerMarker01 about 0.32 h, as the Wrangler's blackjack dealer does?
2. At Red Rock Canyon, one of the Great Khans on VRRCCampKhan2Patrol or VRRCPatrolKhan1Patrol (their chains end at WarmUpNearFire 0x0014ED79): the same for one game hour. How long does he stay at the fire, and does he use it?
3. If the stay differs between them, report each figure.
