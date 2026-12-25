# Dismemberment: severed and exploded limbs

Status: first version built 2026-10-20 (branch `claude/dismemberment`). Sources: the GECK wiki
(owner's local export, pages Body Part, BodyPartData, Weapons, Debris, KillActor, IsLimbGone,
GetKillingBlowLimb, Bloody Mess perk text), the masters read with `fnvtool esm decode`
(FalloutNV.esm), the models read with `fnvtool nif decode`, and the owner's play of the original
(2026-10-20, quoted below as **[observed: owner]**).

## 1. What the original does, as seen by the owner [observed: owner, 2026-10-20]

The measured odds are in §4.1: overkill turned out not to matter there.

- Overkill damage is what makes a limb explode.
- Some calibres never dismember; .308 and .50 BMG are very likely to explode a limb.
- An exploded limb leaves broken pieces of that part (leg bits; skull bits and eyeballs from a
  head) that start where the part was and fly all over the place.
- Knives and swords are more likely to cut a part off.
- The pieces left over are lootable: activating one opens the dead actor's inventory.
- Bodies and armour carry meat caps that cover the stump where an arm or leg was; some models
  may lack them.

## 2. The data

### 2.1 The weapon's On Hit choice

WEAP `DNAM` `on_hit` [documented: GECK wiki Weapons]: *Normal formula behavior* (the weapon
rolls to sever and to explode), *Dismember Only* (sever only), *Explode Only* (explode only),
*No Dismember/Explode* (limbs stay whole).

In FalloutNV.esm's 261 weapons [observed: `fnvtool esm decode`, every WEAP]: Normal 112,
Dismember Only 43, Explode Only 52, No Dismember/Explode 54. This is what the owner's
"calibres" are:

| Weapons | On Hit |
|---|---|
| sniper rifle, hunting rifle, anti-materiel rifle, Boone's and Oliver's rifles, hunting revolver, hunting shotgun, sledgehammer, super sledge | Explode Only |
| knife, combat knife, machete (all five), cleaver, mantis gauntlet, Ratslayer | Dismember Only |
| varmint rifle, baseball bat, fists, 11 of 12 grenades, all 8 mines | No Dismember/Explode |
| 9mm and 10mm pistols and SMGs, cowboy repeater, chainsaw, ripper, power fist, Legate's blade | Normal |

### 2.2 The body part (BPTD part, `BPND`)

Per part [documented: GECK wiki Body Part; xEdit layout in `schemas/fnv/combat.json`]:

- **Severable**: the part can be severed. Severing has an explosion, a generic debris and its
  count and scale, a blood spurt / decal impact data set, and a decal count. It has **no
  chance field**.
- **Explodable**: the part can explode, with an explosion chance (percent), a limb replacement
  model (`NAM1`) and its scale, an explosion, a generic debris (count, scale), an impact data set
  and a decal count.
- **Gore effects positioning**: a target bone (`NAM4`) and a translation and rotation from it.
  The blood spout starts there.
- Flag bit 6, "To Hit Chance - Absolute" in xEdit, is "Absolute" under Explodable in the GECK
  dialog [documented: GECK wiki Body Part]. No part of `DefaultBodyPartData` sets it [observed].
  In FalloutNV.esm [observed: all 49 BPTD records decoded with `fnvtool esm decode`], 12 parts set
  both Explodable and Absolute, all with `explodable_explosion_chance_percent = 100`:
  - non-severable torso: `NVraven02` (`0x167346`, `NVCrRaven`/`VCrTier0Raven`, `LimbExplosion` +
    `GoreBits01 × 3` + `BloodSpoutRedDataSet`), `EyebotBodypartdata` (`0x2F870`, Armor),
    `TurretCeilingBodyPartData` (`0xA6452`, Hull), `NVTumbleweed` (`0x163CF3`, Branches);
  - non-severable head: `NVCRHouseBodyPartData` (`0x13808B`), `NVBigHorner` (`0x108021`);
  - severable + explodable head/brain: `AntBodyPartData` (`0x14C03`), `QueenAntBodyPartData`
    (`0x2F86F`), `MirelurkBodyPartData` (`0x354E3`), `NVMantis` (`0x1040B0`),
    `NVSecuritronBodyPartData` (`0x10699E`), `RexBodyPartData` (`0x17626D`).
  The official add-ons likewise set Explodable + Absolute + 100 % on Dead Money's Ghost People
  limbs (`NVDLC01GhostBodyPartData`) and Old World Blues' robo-scorpion brain/chassis and cyberdog
  head (`NVDLC03BrainBotbodypartdata`, `NVDLC03CyberDogBodyPartData`) [observed: `DeadMoney.esm`,
  `OldWorldBlues.esm`].
- When a part is dismembered, every severable or explodable part sharing its actor value goes
  too (Head 1 and Brain share Perception Condition). A part not flagged Explodable never
  explodes, even when a part sharing its actor value does [documented: GECK wiki KillActor
  notes].

`DefaultBodyPartData` (0x1D, people) [observed]:

| Part | Flags | Explode % | Debris × count | Replacement model | Gore bone, offset |
|---|---|---|---|---|---|
| Head (Head 1) | Severable, Explodable | 30 | GoreBits01 × 3 | `Gore\HeadBits01.NIF` | Bip01 Neck1 |
| Torso | Explodable | 50 | GoreBits01 × 4 | `Gore\GoreTorsoGore.NIF` | Bip01 Pelvis |
| Left / Right Arm | Severable, Explodable | 10 | GoreBits01 × 4 (right: 3) | `Gore\GoreArmGore01.NIF` | the upper arm, x 15–16 |
| Left / Right Leg | Severable, Explodable | 10 | GoreBits01 × 4 | `Gore\GoreLegGore01.NIF` | the thigh, x 16–18 |

Every part's explosion is `LimbExplosion` (0x1540D: model `Gore\FXGorePopHead01.NIF`, a sound,
radius 55, force 8, damage 0, impact data set 0x2ED47). Severing names no explosion and no
debris. Decal counts are 4 (sever) and 6 (explode).

### 2.3 Debris (DEBR)

`DATA` is repeated, one per model: a percentage (u8), the model path ended by NUL, then a
"has collision" byte [observed: the bytes of GoreBits01, which match combat-data.md §1.7].
GoreBits01 (0x1B2BF): `Gore\MeatBit02.NIF` 90 %, `Gore\MeatBit01.NIF` 70 %,
`Gore\MeatBit03.NIF` 40 %, each with collision 1. "The chance that this particular kind of
debris will appear" [documented: GECK wiki Debris]; spawned debris starts at a random rotation;
it goes when the cell unloads or `iDebrisMaxCount` is exceeded [documented: same]. The masters
have six DEBR records (gore, insect and robot bits, two effects, vertibird parts) [observed].

### 2.4 The gore models [observed: `fnvtool nif decode`]

Each replacement model holds several pieces, each a node with its own `bhkRigidBody` and
geometry:

- `HeadBits01.NIF`: Eyeball, Eyeball01, JawBoneBloody01, SkullChunk01, SpinePart01,
  SkullStemPart01, and one ragdoll constraint between two of them.
- `GoreLegGore01.NIF`: LegUpper, LegLower, Foot.
- `GoreArmGore01.NIF`: Hand, ArmLower, ArmGoreMidLow02.

### 2.5 Body and armour skins: partitions and caps

Body and armour shapes use `BSDismemberSkinInstance`. Every skin partition names a body part
(nif.xml `BSDismemberBodyPartType`, documentation only) [documented]. In
`characters\_male\upperbody.nif` [observed]:

- `Arms:0`: BP_TORSO, BP_TORSOSECTION_LEFTARM, _RIGHTARM, _LEFTLEG, _RIGHTLEG.
- `Arms:1`: BP_RIGHTARM, BP_LEFTLEG, BP_LEFTARM, BP_RIGHTLEG and the four torso sections.
- `bodycaps`: BP_TORSOCAP_LEFTLEG, _RIGHTLEG, _LEFTARM, _RIGHTARM.
- `limbcaps`: BP_SECTIONCAP_RIGHTARM, _LEFTARM, _LEFTLEG, _RIGHTLEG.
- `meatneck01`: BP_TORSOCAP_HEAD. `meathead01`: BP_SECTIONCAP_HEAD.

Cap partitions have part-flag bit 0 (editor visible) clear; the others have it set. Caps are
not drawn on an intact actor (actors.md §1). A shape all of whose partitions clear bit 0 is a
cap shape, hidden whole. In a shape with drawn partitions, a partition of a cap body part
(section caps 1xx, torso caps 2xx) with bit 0 clear is hidden by itself; any other partition is
drawn, whatever its flag [hypothesis: the original shows no caps on an intact radscorpion, owner
2026-10-30, #1075]. Over the 205 creature meshes and the 845 `characters\` and `armor\`
meshes of `Fallout - Meshes.bsa` (skeletons and gore left out; the add-ons' archives not
surveyed), the shapes mixing the two [observed: `fnvtool nif decode`, 2026-10-31]:

- `creatures\radscorpion\radscorpion.nif` `meatcapbody` and `barkscorpion.nif`
  `meatcapbody:0`: torso caps 201, 203–212 (bit 0 clear) and one partition of BP_TORSO (0)
  with bit 0 set, holding a single triangle. Hidden by whole shape, the caps showed on every
  leg root, claw and the stinger of an intact radscorpion. Its section caps sit alone in
  `meatcaplimbs` (101, 103–112, all clear).
- `creatures\mistergutsy\mistergutsy.nif` and `misterhandy.nif` `Object01:0`: BP_TORSO (set)
  with one torso cap 213 (clear) in the same shape.
- `armor\combatranger\combatranger.nif`, `combatranger_f.nif` and
  `armor\bigbattle\crangerbattlearmor.nif` `GorecapsBody:0`: BP_TORSO (set) with torso caps
  203, 205, 207, 210 (clear); `armor\boone\boone02.nif` `Meatcaparms_body:1`: BP_TORSO with
  torso cap 205. Their caps showed on intact wearers the same way.
- `armor\wastelandchild02\outfitf.nif` `Arms`: body parts 0–4 (set) and one partition of
  body part 65535 (clear); `armor\1950stylechild\outfitf.nif` `UpperBody`: 0 (set) and 65533
  (clear). Not cap body parts: drawn, which is why the rule asks for 1xx/2xx.

Every other creature shape keeps caps and drawn partitions in shapes of their own, and no
editor-visible partition names a cap (1xx/2xx) or a hidden one a non-cap. Partition flags seen:
0 or 256 for caps, 1 or 257 for the rest (bit 8's meaning is not known).

Meanings [hypothesis, from the names and the geometry below]:
- A *torso cap* covers the body's side of the cut. It is drawn on the body once the part is gone.
- A *section cap* covers the severed piece's end. It is drawn on the piece.
- A *torso section* (`BP_TORSOSECTION_X`, numbered X × 1000) is the stump part X leaves on the
  body: it stays when the part goes. The cut runs between the part and its torso section, and
  both caps sit on it [observed: `fnvtool nif decode`, bind-space vertices, 2026-11-15]:
  - `characters\_male\upperbody.nif`: right leg 10 at z 0.8–24.3, its torso section 10000 at
    z 22.6–59.8 (thigh and hip), torso cap 210 at z 18.4–31.4; left leg 7 at z 0.8–48.1,
    7000 at z 47.0–59.8, cap 207 at z 40.7–54.8; right arm 5 centred at x 39.7, 5000 at x 27.2,
    cap 205 at x 34.7.
  - `armor\republicans\republican_02.nif`: right leg 10 at z −0.4–40.9, 10000 at z 40.7–76.8,
    torso cap 210 at z 35.7–52.7 and section cap 110 at z 34.8–48.1.
  - `characters\head\headold.nif` and `headhuman.nif`: the head 1 above the neck ring 1000.

  Taking the torso section away with the part (as built until 2026-11-15) left the hip or
  shoulder open and the torso cap floating at the end of the missing stump: the corpse showed
  a see-through hole (owner, 2026-11-15, Easy Pete and a Goodsprings settler).
- A torso cap is a cup: its open rim lies about 5 units inside the stump and its closed end
  about 3 units past the cut (`upperbody.nif` cap 205: open rim at x 30.2, the stump's cut at
  x 35.0). Its rim meets the stump's with the same skin weights (difference ≤ 0.06 over the
  four limb caps) [observed: `fnvtool nif decode`, 2026-11-15].
- Every cap shape uses `textures\gore\MeatCapGore01.dds` (DXT3) with NiAlphaProperty 0x12EC,
  alpha test GREATER 127, and no NiStencilProperty (one-sided) [observed]. The texture's alpha
  cuts the cap: of cap 205's area 0–5 % is drawn 3–6 units inside the stump, 23–68 % near the
  cut and 51–96 % past it (210: 4 %, 44–85 %, 51–100 %) [observed: DXT3 alpha sampled over the
  cap's UVs]. Through the cuts, one-sided, the hollow limb and the cap's far side are not
  drawn, so the stump showed the ground (owner, 2026-11-15). NVForever draws caps from both
  sides [design; whether the original hides the cuts some other way is not observed].

### 2.6 Creatures [observed: the 49 BPTD records of FalloutNV.esm; creature meshes in `Fallout - Meshes.bsa`]

A creature uses its own body part data (CREA `PNAM`) under the same rules. Of the 49 records, 43
have parts that can go. Examples (S: severable, E: explodable, explode chance; * names a limb
replacement model):

| Creature | Parts that can go |
|---|---|
| NVGecko, NVGiantRat, MoleRat | head S E 50 (no model); legs (and the rat's tail) S only |
| Dog, DogMeat (coyotes, mongrels) | head and legs S only: never explode |
| Rex | head S E 100; legs S only |
| NVNightStalker | head E 100 (no model); legs S only |
| NVCazador | head, wings, legs S E, mostly 0–50 %; no models, no debris |
| RadScorpion, ants, NVMantis, mirelurks | every leg, claw, stinger and head S E 30–100, insect limb models (`GoreInsectLimb.NIF`) |
| Feral ghouls, super mutants, aliens | as people: head S E 95, limbs S E 40–50, torso E 10, human gore models |
| NVBigHorner | head E 100*, legs S E 50 |
| Protectron, Robobrain, Mr. Gutsy, Sentry Bot, Securitron | heads, arms, legs S E 30–100, robot limb models (`GoreRobotLimb.NIF`, `RoboBit0N.NIF`) |
| Eyebot, ceiling turrets, NVTumbleweed, NVraven | torso E 100 (the whole thing) |
| Bloatfly, Liberty Prime, floor turrets, spore plant, Void, Zax eye | nothing |

A killed turret (ceiling or floor) does not take these rules: it blows up whole and is gone,
its body part data's explodable torso's explosion and debris or else the robots'
([turret-death.md](turret-death.md), #8149); its hits roll no dismemberment.

- Debris is per kind:
  - GoreBits01 (flesh: geckos, rats, ghouls, people);
  - InsectGoreBits01 (0xB5B9E: scorpions, ants, mantises);
  - RobotGoreBits01 (0xB8FF4: robots).
- Explosions are per kind:
  - LimbExplosion (flesh);
  - LimbExplosionBug (0xB67B9, `Gore\FXGorePopHeadBug01.NIF`);
  - LimbExplosionRobot (0xBB636, `Effects\ExplosionRobotLimb01.NIF`);
  - LimbExplosionGlow (0xA18F5, glowing ones).

  Several creatures' severable parts name an explosion too (0x31CF9), so a cut spurts.
- The skins are split as people's are: every creature mesh looked at has
  `BSDismemberSkinInstance` partitions by body part and meat-cap shapes (torso caps 2xx,
  section caps 1xx). This holds for the gecko, dogs, the giant rat, radscorpions, ghouls, the
  mantis, the cazador, the nightstalker, the mole rat, deathclaws, the bighorner, brahmin,
  mirelurks, centaurs, super mutants, the Securitron, ants, the radroach, Mr. Gutsy, robobrains
  and sentry bots. The bloatfly and the eyebot have partitions but no caps.

So for a gecko, a giant rat or a mole rat an exploded head is GoreBits01 meat bits and a neck
cap, with no limb model. Their legs, and every part of a dog, can only be cut off.

## 3. Game settings [observed: FalloutNV.esm GMST values]

| Setting | Value |
|---|---|
| iCombatDismemberPartChance | 50 |
| iCombatExplodePartChance | 75 |
| iMessIntactLimbDismemberChance | 15 |
| iMessIntactLimbExplodeBonus | 25 |
| iMessCrippledLimbExplodeBonus | 25 |
| iMessTargetedLimbExplodeBonus | 0 |
| iMessTorsoExplodeChance | 10 |
| fExplodeLimbRemovalDelay | 0.03 |
| fExplodeLimbRemovalDelayVATS | 0 |

The wiki export has no page for any of them. The names tie them to Bloody Mess ("Mess"),
intact, crippled and targeted limbs, and the torso.

Bloody Mess (PERK 0x94EBA) gives the ability `PerkBloodyMess` (SPEL 0x79AE3, effect
`BloodyMessEffect`), and there is an actor value `Bloody Mess` (AVIF 0x5E5) [observed]. "Characters and creatures you kill will often explode" [documented: the perk's DESC].
That the effect raises the actor value, and that the value is what the rule reads, is a
**[hypothesis]**.

## 4. How often a kill dismembers

### 4.1 Measured in the original [observed: capture campaign `dismember_odds`, 2026-10-25]

`tools/capture/observe/dismember_odds.campaign.json`, save `nvfairport` (the Searchlight Airport
runway, its creatures killed), 23:00, player at level 50 with god mode and Sneak 100. A
Wastelander (WastelanderAM 0x0002E29D) with its items taken, restrained and turned away is
placed 300 units north of the player (the missile launcher 600); its health is set to 25, 75, 125
and 175 in turn, so the overkill runs from about 5 to 400. The player is turned to its head
(120 units above its feet) or its torso (85) every game loop and fires once a second with
`player.FireWeapon` and the equipped weapon (TapControl does nothing while the game is not in
front; JIP `TogglePlayerSneaking` and `SetWeaponOut` set the posture). The kills read as the
player's: sneaking, every hit carried JIP's Sneak Attack and Critical Hit flags, and Lucky's head
shot did 190.2 (30 × 2 head × 2 sneak, + 30 critical, + the skill bonus). Melee could not be
driven this way (JIP `FireWeaponEx` with a machete killed nothing), so blades and hammers are
not measured.

Per kill, at the first sample the target is dead: GetHitLocation (the part hit), IsLimbGone 0–14
within 10 samples, JIP GetHitExtendedFlag (1 critical, 3 dismembered, 4 exploded, 5 crippled,
7 sneak attack), GetHitHealthDamage, GetHitLimbDamage, and the health before and after
(health stays below 0 on a corpse: 25 − 91.1 read as −66.1, so overkill = −health after).

**Exploded or severed.** IsLimbGone does not tell them apart, and JIP's Limb Exploded flag
is unreliable (set on kills where nothing went, clear on heads that went). What separates
them: a part gone **with** the Dismembered flag never came with a new live explosion, and a
part gone **without** it came with one (GetNumRefs 81, the LimbExplosion of §2.2) in 7 of 7
trial kills and in most campaign kills (the count misses when an earlier explosion ends in the
same sample). So: gone + Dismembered = severed, gone otherwise = exploded. GetKillingBlowLimb
answers −1 on kills where nothing went, so kills are filed by GetHitLocation.

Counts: exploded + severed / kills, by the part the killing hit landed on (sneaking: every
kill a sneak attack critical, about 2,000 kills):


| Weapon | On Hit | Dmg | Head | Torso | Head, Bloody Mess | Torso, Bloody Mess |
|---|---|---|---|---|---|---|
| 9mm pistol | Normal | 16 | 16+6/39 | 0+0/29 | 19+10/29 | 24+2/35 |
| .357 revolver | Normal | 26 | 15+3/23 | 0+0/23 | 20+5/25 | 8+2/30 |
| Lucky | Normal | 30 | 18+4/29 | 0+0/28 | 19+8/27 | 15+1/32 |
| This Machine | Normal | 55 | 18+7/32 | 0+0/90 | 19+10/29 | 32+4/61 |
| Plasma rifle | Normal | 47 | 23+9/35 | 1+0/38 | 21+8/29 | 27+1/33 |
| Missile launcher | Normal | 125 | 13+4/17 | 7+1/10 | 13+5/18 | 16+2/18 |
| Hunting revolver | Explode Only | 58 | 19+0/25 | 0+0/34 | 33+0/33 | 19+0/30 |
| Hunting rifle | Explode Only | 52 | 22+0/27 | 0+0/32 | 34+0/34 | 22+0/28 |
| Sniper rifle | Explode Only | 45 | 17+0/26 | 0+0/34 | 38+0/38 | 19+0/29 |
| Anti-materiel rifle | Explode Only | 110 | 20+0/24 | 0+0/38 | 37+0/39 | 22+0/26 |
| Hunting shotgun | Explode Only | 70 | 7+0/8 | 1+0/32 | 30+0/30 | 14+0/15 |
| Laser rifle | Dismember Only | 22 | 11+9/31 | 0+0/35 | 18+16/34 | 11+6/32 |
| Varmint rifle | No Dismember/Explode | 18 | 0+0/16 | 0+0/35 | 13+0/26 | 6+0/23 |


Standing (no sneak attack; criticals only by chance, 26 % of these kills). This Machine's
standing head session crashed the original four times at different points (its sneak torso
session with Bloody Mess once); its row counts the kills before each crash:

| Weapon | On Hit | Dmg | Head | Torso | Head, Bloody Mess | Torso, Bloody Mess |
|---|---|---|---|---|---|---|
| 9mm pistol | Normal | 16 | 4+3/9 | 0+0/5 | 11+4/15 | 9+0/11 |
| .357 revolver | Normal | 26 | 5+2/8 | 0+0/16 | 8+1/10 | 8+3/13 |
| Lucky | Normal | 30 | 8+6/16 | 0+0/16 | 8+3/13 | 15+0/19 |
| This Machine | Normal | 55 | 9+10/26 | 0+0/21 | 11+9/20 | 18+2/26 |
| Plasma rifle | Normal | 47 | 5+5/14 | 0+0/21 | 12+6/19 | 18+1/23 |
| Missile launcher | Normal | 125 | 1+1/2 | 1+0/1 | – | 1+1/2 |
| Hunting revolver | Explode Only | 58 | 7+0/11 | 0+0/16 | 13+0/13 | 18+0/24 |
| Hunting rifle | Explode Only | 52 | 3+0/8 | 0+0/21 | 16+0/16 | 23+0/28 |
| Sniper rifle | Explode Only | 45 | 10+0/11 | 0+0/21 | 8+0/8 | 20+0/24 |
| Anti-materiel rifle | Explode Only | 110 | 22+0/30 | 0+0/31 | 21+0/21 | 22+0/32 |
| Hunting shotgun | Explode Only | 70 | 4+0/4 | 0+0/28 | 6+0/6 | 25+0/27 |
| Laser rifle | Dismember Only | 22 | 4+3/10 | 0+0/17 | 5+7/12 | 2+2/7 |
| Varmint rifle | No Dismember/Explode | 18 | 0+0/4 | 0+0/15 | 3+0/6 | 7+0/12 |

What the counts say:

- **Overkill does not matter.** Head kills without Bloody Mess went 65–75 % of the time in every
  band of overkill ÷ the head's health share, from under 0.5 to over 4; so did kills that did
  not cripple the head (19 of 27). The owner's "overkill explodes a limb" (§1) is the high
  damage weapons being Explode Only (§2.1), not the damage.
- **Without Bloody Mess the torso never goes** (1 of 340 bullet kills sneaking, a plasma kill;
  0 of 175 standing), and the head goes about three times in four: sneaking, Normal weapons 87
  of 123 (71 %) and Explode Only 85 of 110 (77 %); standing, 47 of 59 (80 %) and 46 of 64 (72 %).
  Arms hit by the killing shot went 5 of 9. Sneak attacks and criticals change none of it.
- **The weapon's On Hit decides the way**, not its ammunition: the .308 This Machine (Normal)
  severed 7 of the 25 heads it took, the .308 hunting and sniper rifles (Explode Only) none.
  Normal weapons (9mm, .357, Lucky, This Machine) sever 91 of the 299 head parts they take
  (30 %), with or without the perk, sneaking or standing. One cell stands out: standing kills
  that were not criticals, 16 of 30 severed; no trend with overkill or damage explains it
  (30 %, 33 %, 18 %, 34 % across the overkill bands), so it is taken as chance. No
  Dismember/Explode (the varmint rifle) took nothing in 70 kills.
- **Bloody Mess** takes the head every time (sneaking, Normal 110 of 110, Explode Only 172 of
  174; standing 55 of 58 and 64 of 64) and the torso: sneaking 168 of 211 (80 %) when the hit
  crippled it, 16 of 75 (21 %) when it did not; standing 163 of 204 (80 %) all told. It overrides No Dismember/Explode at about half the rate: the varmint
  rifle exploded 13 of 26 heads and 6 of 23 torsos.
- **Energy weapons** kill with their critical effects: every plasma sneak kill was in the goo
  stage and every laser one disintegrated (IsInCriticalStage), so their "gone" counts are not
  dismemberment and are left out of the fit.
- **Explosions** (the missile launcher) take several parts at once: head and arms, both legs,
  without the perk never the torso; with Bloody Mess often every part (8 of 18 head kills).

The owner's two nvforever kills with Lucky from sneak both blew apart (2026-10-25). In the
original, base Lucky head kills from sneak take the head 76 % of the time (22 of 29; 18
exploded, 4 severed) and torso kills never (0 of 28). The old NVForever rule gave such a head
kill 100 % and a torso kill 100 %: the torso part was the error.

### 4.2 The rule (NVForever)

`fnv_combat::dismember`. Two hits can dismember:

- a hit that **kills** its target;
- a hit on a **corpse** ("KillActor can be called on dead actors to dismember limbs"
  [documented: GECK wiki KillActor]; shooting corpses dismembers them, an everyday sight in the
  original). A corpse hit uses the killing hit's odds, its part counted as crippled
  [hypothesis: not measured].
  [design] For a targeted corpse hit, NVForever uses the existing limb damage
  calculation and reports the remaining condition. Only the transition to zero
  sets `HitResult::crippled`. This skips live hit events, credit, disarm, HUD
  notices and flinch. God mode still prevents player damage.
  Selection and odds stay unchanged for intact and depleted parts, live killing
  blows and untargeted blasts. The original proposal to require depletion before
  selection remains unconfirmed [hypothesis]. Neither run below measured a loss,
  and the low-condition control started above zero.

  [observed: 2026-11-30, Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9,
  JIP LN NVSE 57.30, NVForeverCapture 12, `FalloutNV.esm` only]. Generate the full- and
  low-condition jobs with the [corpse limb probe](../../tools/capture/jobs/make_corpse_limb_wear.py)
  (add `--low-condition` for the second job). Start a fresh character with `coc TestDance`,
  equip the stock 9mm pistol, remove Bloody Mess, spawn a Wastelander, and kill it without
  a weapon hit. In the low-condition run, the job used `DamageAV` after death to set all
  six conditions to `5.0000` before firing. Use the player and weapon readbacks to identify
  the pistol hits. The right-leg hits reported `10.2400` limb damage, with condition
  `100.0000 → 89.7600` in the full-condition run and `5.0000 → 0.0000` with `cripple=1`
  in the low-condition run. The low-condition torso hit also reached zero with `cripple=1`.

  ```text
  T108_LIMB|corpse_before|target=FF001099|dead=1|head_av=100.0000|head_gone=0|hit_location=-1|hit_limb_damage=0.0000|hit_health_damage=0.0000|cripple=0|sever=0|explode=0|attacker=00000000|weapon=00000000|av_head_torso_larm_rarm_lleg_rleg=100.0000,100.0000,100.0000,100.0000,100.0000,100.0000|gone_head_torso_larm_rarm_lleg_rleg=0,0,0,0,0,0
  T108_LIMB|corpse_01|target=FF001099|dead=1|head_av=100.0000|head_gone=0|hit_location=10|hit_limb_damage=10.2400|hit_health_damage=9.6000|cripple=0|sever=0|explode=0|attacker=00000014|weapon=000E3778|av_head_torso_larm_rarm_lleg_rleg=100.0000,100.0000,100.0000,100.0000,100.0000,89.7600|gone_head_torso_larm_rarm_lleg_rleg=0,0,0,0,0,0
  T108_LIMB|corpse_before|target=FF001099|dead=1|head_av=5.0000|head_gone=0|hit_location=-1|hit_limb_damage=0.0000|hit_health_damage=0.0000|cripple=0|sever=0|explode=0|attacker=00000000|weapon=00000000|av_head_torso_larm_rarm_lleg_rleg=5.0000,5.0000,5.0000,5.0000,5.0000,5.0000|gone_head_torso_larm_rarm_lleg_rleg=0,0,0,0,0,0
  T108_LIMB|corpse_01|target=FF001099|dead=1|head_av=5.0000|head_gone=0|hit_location=0|hit_limb_damage=9.6000|hit_health_damage=21.6000|cripple=1|sever=0|explode=0|attacker=00000014|weapon=000E3778|av_head_torso_larm_rarm_lleg_rleg=5.0000,0.0000,5.0000,5.0000,5.0000,5.0000|gone_head_torso_larm_rarm_lleg_rleg=0,0,0,0,0,0
  T108_LIMB|corpse_03|target=FF001099|dead=1|head_av=5.0000|head_gone=0|hit_location=10|hit_limb_damage=10.2400|hit_health_damage=9.6000|cripple=1|sever=0|explode=0|attacker=00000014|weapon=000E3778|av_head_torso_larm_rarm_lleg_rleg=5.0000,0.0000,5.0000,5.0000,5.0000,0.0000|gone_head_torso_larm_rarm_lleg_rleg=0,0,0,0,0,0
  ```

  All gone-state readbacks in these controls stayed zero. The
  [observer check](../handoff/observer-checks/4800-corpse-limb-wear.md) tracks the
  dismemberment comparison. HUD feedback and weapon drops were outside this original-game run.

The hit must land on a body part: a projectile's or the player's blow's; since 2026-10-25 a
blast's, the part the line from the blast's centre to the actor first meets, and an NPC's
blow's, the part a short line along the blow meets at its landing point [design: as a
shot's part is the one its ray meets; `nvf_play::combat::facing_part`]. A blast is judged
by its weapon's On Hit (most grenades and every mine are No Dismember/Explode, §2.1). Until
#2346 a blast never reached a corpse whose ragdoll had been built (its hit volume was gone, and
blasts looked only at volumes); it now reaches it by its ragdoll's bodies and judges the part
facing it, and logs for each corpse it catches whether the part was checked or why not (no
source weapon, no part facing it) [design]. A blast with no source weapon rolls nothing: a
placed explosion, and a mine with no actor owner (`nvf_play::mines`). Both that gate and the
mines' No Dismember/Explode are open until observer check 136 (a frag mine and a frag grenade
beside a settled corpse in the original) says what the original does. Then
one roll decides, with these odds [observed, §4.1, unless tagged]:

1. **A severable part** (head, arm, leg): 75 % on a kill, 100 % with the attacker's Bloody
   Mess. Overkill and crippling do not change it.
2. **The torso** (explodable only): never without Bloody Mess, except for a single-part BPTD
   whose sole part is a non-severable Torso flagged `Explodable` + `To Hit Chance - Absolute`
   (BPND bit 6, §2.2 — matching crows `NVraven02` in #3435, and also covering `NVTumbleweed`
   `0x163CF3` which shares the same single-part `Torso` `Explodable` + `Absolute` structure
   [hypothesis: #3435 does not show `NVTumbleweed`]), which uses its
   `explodable_chance_percent` directly without Bloody Mess while still respecting the weapon's
   On Hit gate below [hypothesis: narrowed to single-part `Torso` `Explodable` + `Absolute`
   for #3435; the broader meaning of bit 6 on multi-part creatures such as Securitrons, ants,
   mantises, mirelurks, Rex, eyebots, turrets, bighorners and DLC Ghost People, on single-part
   non-torsos such as Mr. House, and on No Dismember/Explode weapons is left on the measured
   §4.1 odds pending original-game observation]. With Bloody Mess, an ordinary torso explodes
   80 % if the hit crippled it (its condition at or below 0 after the hit), 20 % if not; for a
   single-part `Explodable` + `Absolute` torso covered by the exception above, Bloody Mess uses
   `max(explodable_chance_percent, torso_odds)` (`max(explodable_chance_percent, 80 %)` when
   crippled or on a corpse, `max(explodable_chance_percent, 20 %)` when intact, halved for
   No Dismember/Explode weapons) [hypothesis / design: ensures Bloody Mess does not lower the
   explosion chance below `explodable_chance_percent`; not yet measured in the original game].
3. **No Dismember/Explode** weapons: nothing without Bloody Mess; with it half the odds above.
4. **Which way**: Explode Only explodes; Dismember Only severs [hypothesis for the rate: the
   laser's kills were disintegrations]; Normal severs 30 % of the parts it takes and explodes
   the rest; Bloody Mess explodes what the weapon could not take otherwise (No
   Dismember/Explode, the torso).
5. The part and every severable or explodable part sharing its actor value are gone (§2.2).
   Only the Explodable ones among them explode; the others are severed.
6. **An exploded torso takes the whole body** (#7231): with the torso, the original
   records Head 1 and the first segment of each arm and leg gone (locations 0, 1, 3, 5,
   7, 10), and never the brain, a second or third segment or the weapon (2, 4, 6, 8, 9,
   11 to 14). All 267 kills with the torso gone showed exactly that set: 261 exploded,
   and 6 with the Dismembered flag set [observed: batch o41, #7739,
   `dismember_tally.py --rows` over the dismember_odds campaign, 2,573 kills of
   Wastelanders, 2026-10-25; observer check 7231-torso-explosion-head-gone step 1]. Ours
   records, for every other actor value, the severable or explodable part with the
   lowest location, exploded (the brain and the later segments share an actor value with
   Head 1 and the first segment) [observed for people, as above; hypothesis: creatures
   alike, the samples are of people]. NVForever draws none of the body (§6) [design], so
   IsLimbGone agrees with the picture. The others throw no gore of their own: the torso's
   explosion is the one seen. Whether the original draws the head and limbs, as pieces or
   not at all, is not measured [hypothesis: observer check
   7231-torso-explosion-head-gone, step 3]. A torso recorded severed (`takes_whole_body`
   needs an explosion; people's torso is Explodable only, §2.2) takes nothing with it in
   ours, although the original's 6 flagged kills show the whole set [hypothesis: those may
   be explosions the flag marks, not severed torsos]. The report
   behind it: Cook-Cook killed by a torso explosion with Bloody Mess showed no head, but
   `IsLimbGone 1` read 0, so his OnDeath gave the intact head, and taking it ran
   `HeadCookCookScript`'s `KillActor player 1`, which exploded the undrawn head a second
   time (sound included) [observed: player log, #7231]. Now the head is gone with the
   torso, the bounty script gives the mangled head, and the later KillActor finds the head
   already gone and does nothing (§4.2, "a part that is already gone").

The masters' settings of §3 are not read: iCombatExplodePartChance 75 equals the measured
chance and iMess* names fit Bloody Mess, but no reading of them gives every measured rate
(the head's 75 % without the perk and 100 % with it, the torso's 0 % / 80 % / 20 %) [hypothesis].
Only fExplodeLimbRemovalDelay is read.

Rolls use their own generator (`nvf_play::dismember::Dismemberment`) so other rolls, and
smoke timings, keep their sequences.

Where it runs [design]: combat queues a check for each hit that may dismember: a projectile on
a part, the player's melee, the hit test aid with `limb=`, and KillActor's limb.
`nvf_play::dismember::resolve` rolls the checks, records the result in the game, logs
`dismember: <name> <id>: <part> exploded|severed (<why>)` and sends `Dismembered` to the
renderer.

A part that is already gone cannot be dismembered again. Hits on its stump do nothing more.

## 5. What a gone part does

State (`fnv-game`, saved): per reference, the gone locations (GetHitLocation numbering, 0–14)
and whether each was severed or exploded (`RefExtra::limbs_gone`).

- **IsLimbGone** `a [b]`: 1 when location `a` (or any of `a..=b`) is gone [documented: GECK
  wiki IsLimbGone].
- **KillActor** `killer limb cause`: a limb given and ≥ 0 is dismembered on the kill (and on an
  already dead actor). It explodes if the part is Explodable [observed: the save after
  `KillActor Player 1` records the head exploded, save-files.md; seen for the head only.
  GetLimbGoneType reads 2 after a KillActor with limb and cause 1, ext-itr.md; that 2 means
  exploded is a hypothesis], else it is severed [hypothesis: the
  wiki's "If a body part is not checked as Explodable, neither it nor any body parts that
  share its ActorValue will explode when dismembered"]. Severable or Explodable parts only.
- **Dressing a room** (#9164). A set-dressing script calls KillActor with a limb on the
  bodies linked to it from its own OnLoad block (`GenericBipedRandomMultiDismembermentSCRIPT`,
  SCPT 0x000C0B09) [observed: FalloutNV.esm, the script decompiled, #9164; `fnvtool script
  decompile` prints it]. OnLoad blocks run in the game's first frame in the place, one frame after
  the loading screen, so the player saw whole bodies blow apart. A limb asked for by a
  reference's OnLoad block as its cell loads (KillActor, DismemberLimb;
  `Game::dressing_place`) keeps its fate as above, so IsLimbGone
  and the save read the same, but is shown as gone before anyone looked: no explosion and no
  sound, the blood only as stains under it, and the gore laid down without a throw
  [design]. The loading screen's picture stays over the first 2 frames of the game in the
  place, and while such gore still drops, 1 s at most (`nvf_play::loading` `ArrivalPicture`;
  a door taken under the black fade has no picture to keep) [design]. The OnLoad block of a
  reference that a script enables or places during play runs in front of the player, and its
  limbs go with their blast as any other's; so do those of one that another's OnLoad block
  enables while the place loads, whose own runs a frame later [design]. In co-op the guest
  is not told that a limb dressed the place and still sees the blast. Whether the original
  shows the bodies in pieces from the first frame is not known (observer check
  9164-bodies-dismembered-as-a-room-loads).
- **GetKillingBlowLimb**: the location of the hit that killed the actor, −1 if no hit did
  [documented: GECK wiki]. The record is `RefExtra::killing_hit`, written only by a death
  through `Game::hit` (also when an OnHit script or the hit's Script effect took the last of
  the Health); KillActor, an effect's or a script's damage and a planted explosive leave none,
  whatever wounds came before, and GetHitLocation still reads the last hit
  (`RefExtra::last_hit`) [design: `crates/fnv-game/src/combat.rs`]. A save from before the
  record reads −1: what killed is unknown and is not taken from the last hit [design].
- **Dismembered Limbs** misc stat (36): +1 per part gone by the player's hit
  [hypothesis: counted per part, the player's kills only]; a torso explosion counts each
  part it takes with it (§4.2 step 6) [hypothesis].
- **OnDeath after the killing hit's roll** (#7230): in the game, where the engine rolls a
  hit's dismemberment later in the frame (`nvf-play` `dismember::resolve`), a death from a
  hit holds its OnDeath blocks and handlers until the frame's rolls are recorded
  (`Game::run_held_deaths`; the next frame's `Game::tick` runs any left), so `IsLimbGone`
  in OnDeath sees the part the killing hit took. The actor is dead (GetDead, death items)
  from the hit on. The three bounty Fiends' OnDeath blocks choose the mangled head by
  `IsLimbGone 1` [observed: FalloutNV.esm, CookCookScript 0x000F81BB, FiendVioletScript
  0x000F81B9, FiendDriverNephiScript 0x000F81BA]. In the original OnDeath came 2.0 s
  (fDyingTimer) after the death (npc-behaviour-compare.md §16.3) [hypothesis: that the
  roll is recorded before it]. The 2 s wait starts once the roll is recorded and
  OnDeath runs when it is over (npc-behaviour-compare.md §16.3, #7372), so a goo or ash
  death whose GooEnd or DisintegrateEnd the effect's script sets within those 2 s reads
  as such in OnDeath. Headless runs (no roll after the hit) start it with the hit.

The engine (`engine/nvforever/src/dismember.rs`) [design]:

- **Skins.** Each skinned shape with a `BSDismemberSkinInstance` keeps its partitions'
  body parts and triangles. When a part is gone, the body's shapes draw without that part's
  partitions **if it exploded** (its torso section, the stump, stays; §2.5), and draw its
  torso cap. A severed part keeps its partitions
  and section cap; they leave with the severed bones. Shapes without partitions whose bones all
  lie in an exploded part's bone tree (head, hair, eyes, hats, gloves) are hidden.
  (`headhuman.nif`'s skin has partitions 1 and 1000, so the head goes by them [observed:
  `fnvtool nif decode`].) The shapes are drawn again whenever another system gives a
  redrawn shape a mesh back: the moving face (`lips.rs`: blinks, glances, lip sync) gives
  the head, eyes and hair meshes of their own while it runs and hands their meshes back
  when it lets the face go, at death. That put an exploded head back on the body (the
  owner's playtest list 7 item 26, 2026-10-23) [observed in code]. Log: `dismember: <ref>'s
  shape was given its whole mesh back: drawn without its gone parts again`.
  A model with no cap for the part shows the open cut (owner: "some may not have meatcaps").
- **A redrawn shape stays drawn (#8177).** Every redraw gives a shape a mesh just made, on
  the shape's own entity. The renderer draws such a shape only if the new mesh reached the
  GPU before it chose the shape's pipeline again; otherwise it skips the shape and does not
  try again until its mesh or material changes [documented: Bevy's
  `specialize_material_meshes`, engine/vendor/bevy_pbr/src/material.rs: a mesh not yet on
  the GPU is passed over without going in the pending queue, unlike a material not ready].
  While playing, uploads are capped per frame (`world.rs` `UPLOAD_BYTES_PER_FRAME`), and a
  kill that dismembers also loads the gore's models, explosion and blood that frame, so the
  cut body's meshes can wait a frame or more: the whole corpse is then not drawn
  [hypothesis: the player report of #8177, "targets vanish upon death on a random basis,
  then reappear nearby on the ground", every kill in its log dismembered; the log has no
  line that shows it]. Rule: each redrawn shape is marked changed again over the next
  frames, at the ages a newly spawned entity is (`world.rs` `LateMeshes::replaced`,
  `LATE_MESH_FRAMES`, about 2 s), so it is drawn once its mesh is there. Log, while the
  cap is on: `dismember: <ref>: N shapes given new meshes under the GPU upload limit:
  watched until they are drawn`; the exit's streaming summary counts the shapes watched.
- **Cutting a severed part's skin apart.** Vertices near a joint are weighted to bones on both
  sides of the cut, so a triangle there stretched from the body to the flying piece (owner,
  2026-10-22: a severed head hung on a long strip of the neck and collar). A shape skinned to
  bones of both sides is now drawn in two: the piece's triangles (the part's partitions and its
  section cap) and the body's (the rest: its torso section, the stump, with the torso cap;
  §2.5). Each triangle has
  vertices of its own, weighted only to bones on its side (the weights scaled back up to 1); a
  vertex with no weight on its side is carried whole by the piece's bone nearest the cut, or for
  the body by the body's bone above the cut of the piece carrying most of it (the stump and the
  torso cap are weighted mostly to the gone part's bones [observed: `republican_02.nif`
  `MeatCapBody:0` cap 210: 83 of its 90 weight units on `Bip01 R Thigh`, 7 on the calf, 0.4 on
  the pelvis]). A body vertex keeps its weights on the gone part's bones, each moved to an
  *anchor*: an extra joint of the shape carried by the skeleton's first body node above that
  piece's top, holding the gone bone's pose relative to it at the cut (the skeleton's bind pose
  for a part severed before the run). Every shape of the actor takes the same anchors, so the
  stump and the torso cap stay together and where they were, whatever bones each shape is
  skinned to [design, #2677: the owner's creature playtest of 2026-11-15 found the radscorpion's
  torso cap 201 leaving with the tail (its shape `meatcapbody` has no bone above `Bip01 Tail`),
  and the deathclaw's and centaur's torso caps floating apart from their stumps, each shape
  having picked its own bone above the cut]. A shape without partitions (head, hair, hat) is
  split triangle by triangle, by the side most of its corners' weight lies on [design]. In a
  shape with partitions but none of a severed part (no part, torso section or cap partition
  of it) whose bones still carry some of it, the drawn triangles carried mostly by that piece
  are not drawn [design: the feral ghoul's `Pants`, all BP_TORSO over both thighs, left an
  empty trouser leg on the body; sent with the leg, the trouser leg hung off its cut or lay
  apart from it, skinned to the thigh alone (owner's playtests of 2026-11-15 and -16)].
  An exploded part is not cut: its ragdoll bodies stay jointed and undrawn (§6), and the stump
  and torso cap follow them together.
  Log: `dismember: <ref> cut apart for severed [<locations>]: <n> shapes, <m> triangles leave
  with the pieces`.
- **Severing.** The ragdoll joints between the part's bones and the rest are cut. The limb
  falls away with its own skin. The cut survives the ragdoll's rest and rouse rebuilds.
- **Exploding.** The part's skin goes. `fExplodeLimbRemovalDelay` (0.03 s) is not applied: the
  skin goes in the frame the explosion appears. At the gore bone (`NAM4` + the gore offset)
  appear:
  - the part's explosion (visual and sound; LimbExplosion's damage is 0);
  - `decal count` blood impacts of its impact data set, sprayed about the spot. Decals
    themselves are not drawn yet (shot_fx.rs);
  - each piece of the limb replacement model, at its scale. Each piece is a separate
    flying body;
  - `debris count` debris pieces, each model picked by its percentage.

  The pieces start at the gore bone with speeds outward and along the shot, spin, bounce
  and settle (§6).
- **Where the pieces start.** The explosion and the blood go at the gore bone plus its offset,
  in the bone's axes (the GECK's "blood spurt" positioning). The replacement model's origin
  goes at the gore bone itself. The model is drawn in the actor's axes as they stand in the
  bind pose, then turned as far as the bone has turned from its bind pose [design]. The models
  are built that way [observed]: GoreLegGore01's pieces hang 15, 41 and 59 units below their
  origin, and HeadBits01's lie within 12 units above it. So an upright actor's leg bits hang
  from the hip, and a lying corpse's lie along its leg.
  Checked in the `dismember-chet` smoke run (2026-10-20): the head bits started within 12 units
  of `Bip01 Neck1` as Chet died standing. The leg bits of his lying corpse started within 59
  units of `Bip01 L Thigh`, the lowest at z 549, just above the floor. An earlier version
  placed the model in the bone's axes plus the blood offset, and its leg bits started under
  the floor.
- **Severed blood**: a spurt of the severable impact data set at the cut.

## 6. Gore pieces [design]

- Each piece is a dynamic physics body (`fnv_phys::gore`): a box from its model's bounds, 0.5 kg.
  It starts at 150–350 units/s in a random direction biased along the hit and up, with a
  random spin up to 12 rad/s. Pieces collide with the world and each other. They do not collide
  with characters, living actors or corpses.
- **Lootable**: a piece belongs to its actor. Its collider is owned by the actor
  (`Owner::Actor`, layer of the corpse), so the crosshair names the dead actor and
  activating a piece opens its inventory (Search) [observed: owner].
- Pieces stay while their actor is loaded. At most 64 gore pieces exist at once
  [hypothesis: `iDebrisMaxCount` is not in the masters]; the oldest go first [documented:
  GECK wiki Debris, for debris].
- The pieces of a replacement model are the nodes right below its root, each with the shapes
  under it. Each box is the bounds of its shapes. Debris models are picked in proportion to
  their percentages [hypothesis].
- Exploding the **torso** draws none of the body. The invisible ragdoll stays, so the corpse is
  still searched where it lies. The head and limbs are gone with it (§4.2 step 6, #7231),
  and only the torso's gore is thrown.
- An exploded part's ragdoll bodies stay jointed and undrawn. The body's skin partly weighted to
  them keeps its shape, and the stump and its torso cap follow them.

## 7. Not built

- A blast takes several parts at once in the original (§4.1); NVForever judges one part per blast.
- Blasts on corpses (§4.2, #2346): whether a mine or grenade beside a settled corpse takes its
  parts in the original, how often and how many, is not known (observer check 136); the mine
  source-weapon gate and the weapon's On Hit for blasts stay as they are until then.
- Melee odds (blades, hammers) are not measured (§4.1; the owner set them aside, 2026-10-25).
  How to drive them: `player.PlayGroup AttackRight 1` / `AttackPower 1` play the swing but never
  hit, and FireWeapon with a machete does nothing; with the game window held in front (both game
  locks taken, no smoke run) `TapControl 4` swings land (a machete trial killed a target).

- Decals (blood on the ground and walls) of a severed or exploded part cast onto a surface; an
  ordinary shot's blood on the world is built (impact-decals.md §4a).
- Pins Limbs projectiles (two in the masters) pinning a severed part to a wall.
- Creature gore beyond the BPTD data: insect and robot bits come from their own BPTD records and
  need nothing more, but no creature has been checked by eye.
- VATS: "targeted limb" bonus (iMessTargetedLimbExplodeBonus is 0) and the VATS removal delay.
- Weapons dropping from an exploded hand.
- Living actors losing limbs: dismemberment here happens only on the killing hit or on a corpse.
  The original does not dismember living actors either [observed: no target in §4.1 lost a part
  to a hit that did not kill it].

### `IsLimbGone` reversed range (`first > last`) [observed]

- [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (strictly read-only `PrintToConsole` probe; zero DLL, PDB, or third-party source consulted), `w6d6_41_kill_actor_limb_gone_and_cause_of_death` (`tools/capture/nvse/catalogs/wave6d6_is_limb_gone_reversed.json`)]: With limb `3` dismembered, `IsLimbGone 1 5` returns `1` (`rng=1`) while reversed `IsLimbGone 5 1` returns `0` (`rev=0`); note also that `KillActor Player 1 2` and `KillActor Player 1 3` left `GetCauseofDeath == -1`:

```text
PROBE|w6d6_41_kill_actor_limb_gone_and_cause_of_death|a(lg1=0,lg13=0,lg3=0->1,rng=1,rev=0,kbl=-1,cod=-1,isk=1,kil=00000014)|b(lg0=0,kbl=-1,cod=-1)
```

### `GetCauseofDeath` returns `1` for ranged gun kills [observed]

- [observed: Fallout: New Vegas `1.4.0.525` (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room staging copy (strictly read-only `PrintToConsole` probes; zero DLL, PDB, or third-party source consulted), `w6d6_42_live_kill_dismember_no_dismember_and_bm`, `w6d6p2_44_cause_of_death_and_beanbag`, `w6d6p3_44b_cause_of_death_gun_expl_killactor`, and `w6d6p4_44c_cod_40mm_explosion` (`tools/capture/nvse/catalogs/wave6d6_getcauseofdeath_gun_code.json`)]: All 4 live ranged gun kills (10mm Pistol, Varmint Rifle, Sniper Rifle, Laser Rifle) returned `GetCauseofDeath == 1` (contrary to the wiki note claiming `2` for guns); a 40mm grenade explosion kill and `KillActor Player 1 3` both returned `-1`:

```text
PROBE|w6d6_42_live_kill_dismember_no_dismember_and_bm|varmintBM(dead=1,lg=0,kbl=0,cod=1)|sniperBM(dead=1,lg=1,kbl=10,cod=1)
PROBE|w6d6p2_44_cause_of_death_and_beanbag|bb(h=0.00,f=0.00,fat=190.0->190.0)|cod(10=0:-1,las=1:1,expl=0:-1)
PROBE|w6d6p3_44b_cause_of_death_gun_expl_killactor|gun10(1:1)|expl(0:-1)|ka3(1:-1)
PROBE|w6d6p4_44c_cod_40mm_explosion|dead=1|cod=-1
```

The runtime records blast damage on the killing hit and returns `-1` for it before
consulting the source weapon's animation type. The 40 mm result is observed.
Extending it to every fatal blast is [hypothesis]. Extending the four measured
direct gun results (`1`) to unmeasured gun animation types in `3..=8` is
[hypothesis]. For direct kills, `cause_code` keeps the existing [hypothesis]
mappings (weaponless or type 0 → 4, types 1–2 → 3, types 9–12 → 0, type 13 → 5).
Older snapshots without a blast flag default it to false [design].
