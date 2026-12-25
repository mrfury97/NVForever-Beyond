# A creature's weapon list (CREA LNAM)

Which of the weapons a creature carries it fights with. Issue #6656: young golden geckos
breathed fire in NVForever.

## 1. The field

- CREA `LNAM` is a FormID of a form list (FLST), named "Melee Weapon List" by xEdit
  [documented: xEdit wbDefinitionsFNV.pas CREA; `schemas/fnv/gameplay.json`]. Despite
  the name the lists hold guns too: `EmbeddedWeapons` (the robots', turrets', centaurs',
  lakelurks' and bloatflies' body weapons), `SupermutantWeapons` (miniguns, missile
  launchers, sledgehammers), `NVFireGeckoWeapons` (`WeapNVFireGeckoYoungFlame`,
  `WeapNVFireGeckoFlame`), `MS04FireAntWeapons`, `CentaurWeapons`, `BehemothWeapons`,
  `LaserCommanderWeaponsList`, `RexWeaponList`, `NVGojiraWeapons`,
  Dead Money's `NVDLC01GhostWeapons` [observed: FalloutNV.esm and the DLC masters].
- NPC_ `LNAM` is another field (the hair length); the list is a creature's only.

## 2. What the data says about it [observed: a survey of the ten masters, 2026-12-09]

The survey read every CREA of FalloutNV.esm, the four story DLCs, Gun Runners' Arsenal and
the four packs; followed TPLT through templates and leveled creature lists (the
inventory where the template flag "Inventory" is set; the list from the template where
the record has none); expanded leveled item lists in the inventory; and added the forms
the masters' scripts put into a list with `AddFormToFormList` (found in the scripts'
source text).

- **807 creature records carry an embedded weapon** (WEAP DNAM flag "Embedded Weapon").
  For 764 the list holds every one of them.
- **28 carry one with no list anywhere**: all golden geckos (`NVCrGoldenGecko`
  0x00118D61, `VCrTier2GoldenGeckoSmall` 0x0014F479, `CampSearchlightGoldenGecko` and the
  spawn records templated on them). The adult carries `WeapNVFireGeckoFlame` (0x00113248),
  the young one `WeapNVFireGeckoYoungFlame` (0x0014F474), the fire geckos' breath. The
  fire geckos (`NVCrFireGecko` 0x00113246, `NVCrFireGeckoRanged` 0x0016294E) carry the
  same weapons with LNAM `NVFireGeckoWeapons` (0x00113249).
- **15 carry one their list lacks**: the five fire ant queens (`VCrTier4FireAntQueen`
  0x0015E909 and its variants; one placed, `VSpawnSpecialTier4FireAntQueenSouthVegas`)
  with `MS04FireAntQueenFlame2HL` and the list `EmbeddedWeapons`, which holds
  `QueenAnt2HL` only; the two X-8 cyberdog records of Old World Blues
  (`NVDLC03SonicBark`, list `RexWeaponList`); `ARCHIMEDESTurret` (`ARCHIMEDESI`, fired by
  HELIOS One's scripts); Lonesome Road's ED-E (`NVDLC04WeapEDEUnlockZapper`) and its
  medical eyebots (`NVDLC04WeapUlyssesEyebotHealGun`), tools of their scripts;
  `LvlWastelandDog` through its golden gecko entries.
- **The DLCs add their creature weapons to the list in scripts**: Lonesome Road adds each
  of its sentry bot guns and turret lasers (`NVDLC04SentryBot…`, `NVDLC04TurretMark…`) to
  `EmbeddedWeapons`, Old World Blues the legendary bloatfly's dart, one form at a time.
  Their creatures carry the weapons in their inventories already, so the additions only
  make sense if a creature uses a weapon its list holds and no other.
- Non-embedded weapons follow the same pattern: the ghost people's list holds the
  `…Ghost1` to `…Ghost50` spears and bear-trap fists, not the playable spear and knife
  they drop; a behemoth's list holds its fire hydrant, not the 24 weapons of its loot.

## 3. The rule NVForever follows

A creature fights with a weapon it carries only when its weapon list, as scripts left it,
holds it; a creature with no list fights with none of its weapons, with its own attack
(CREA DATA damage and its unarmed effect) [hypothesis: fitted to §2; the original's code
is not read]. The list is read from the record that supplies the creature's inventory
(template flag "Inventory") [hypothesis: every templated weapon carrier in the data that
takes its list from a template sets that flag, apart from Old World Blues' Muggy].
NPCs are not limited by it.

Built in `fnv_game::creature_weapons` (`Game::creature_may_fight_with`,
`Game::may_fight_with`), applied to a creature's embedded weapons: its body arms
(`engine/nvforever/src/body_weapons.rs`) and the embedded gun a creature with nothing in
hand shoots with (`npc_combat::embedded_gun`). Weapons drawn in hand (super mutants'
guns, `outfits::arm_creatures`) are not limited yet.

A grenade one of the Ghost People takes up to throw (#8449, docs/design/combat-ai.md §20;
no other creature takes one up, owner decision 2026-12-19) must be in its list, and there
the list of the record that supplies its traits counts as well as the inventory record's
(`Game::weapon_list_holds` in `fnv_game::rearm`) [observed: DeadMoney.esm, `fnvtool esm
decode`: the Ghost Seekers' Gas Tank is in the inventory of `NVDLC01CrGhostSeeker`, which
has no LNAM and does not template its inventory; the list `NVDLC01GhostWeapons` that holds the tank is on
the `NVDLC01CrGhostSeekerHealthNN` records it takes Traits and Stats from. Hypothesis:
which template flag carries the list is still not documented here; this case says it is
not Inventory alone].

So golden geckos bite (with their radiation, `GoldenGeckoRadiation` 0x00133056) and do
not breathe fire; the South Vegas fire ant queen no longer breathes fire either, and the
X-8 cyberdogs do not bark with the sonic weapon. Observer check
`6656-golden-gecko-fire-breath` asks the original for the geckos and the queen.

## 4. What the golden gecko's data does not decide

- Its skeleton is the fire gecko's (`creatures\nvgecko\skeleton.nif`), which has
  `ProjectileNode_Fire`, the breath's node (WEAP NNAM) [observed: the file]; its folder
  has the breath's clips (`2hlaim.kf`, `2hlattackspin.kf`, `2hlequip.kf` …) beside the
  bites (`h2hattack….kf`), and no CREA KFFZ limits the clips [observed: Fallout -
  Meshes.bsa]. The animations would allow the breath.
- Its combat style `CSNVGoldenGecko` (0x0014F435) has Weapon Restrictions None, as the
  fire gecko's `CSNVFireGecko` (0x00113247); only `CSNVFireGeckoRanged` (0x0016294F) is
  Ranged Only [observed: FalloutNV.esm].
- The breath is flagged Can't Drop, Embedded Weapon, Non-Playable for the fire geckos
  too [observed]. The golden geckos have no script (no SCRI), their packages are the
  generic two of every gecko (0x00025482, 0x00074FE6), and no script's source names
  either breath (their Editor IDs occur in FalloutNV.esm only in their own records)
  [observed].
