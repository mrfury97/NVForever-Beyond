# Turret death: a killed turret blows up and is gone

Status: built 2026-12-14 (issue #8149, branch `claude/turret-death-8149`); reworked
2026-12-20 to follow the creature's destruction data (issue #9129, §3). Sources: the
owner's report of the original (#8149, quoted as **[observed: owner]**), the body part data
already read for dismemberment ([dismemberment.md](dismemberment.md) §2.2, §2.6,
`fnvtool esm decode` of FalloutNV.esm), the CREA layout (`schemas/fnv/gameplay.json`, xEdit)
and the earlier surveys of the masters' creatures ([actor-flags.md](actor-flags.md) §11,
[packages.md](packages.md) §7.1b). This session had no game data: nothing below was read from
the masters for this note; what is tagged [observed] was read before and is cited.

## 1. What the original does [observed: owner, 2026-12-14, #8149]

A killed turret, ceiling or floor (HELIOS One, the Fort's bunker Mark IV), explodes with an
explosion effect and robot debris and disappears. It does not fall or ragdoll as a body.
Before this note NVForever let it die as any actor: it fell, ragdolled and stayed as a corpse.

Not known: whether anything is left to search, whether the explosion depends on the weapon
(its On Hit) or the attacker's perks, and how many pieces of debris fly (observer check
8149-turret-death).

## 2. What the data says

- **Ceiling turrets.** Their body part data (`TurretCeilingBodyPartData`, 0xA6452) has a
  torso, the "Hull", flagged Explodable and Absolute with an explode chance of 100 %
  [observed: dismemberment.md §2.2], whose explosion is the robots' `LimbExplosionRobot`
  (0xBB636, `Effects\ExplosionRobotLimb01.NIF`) and whose debris is `RobotGoreBits01`
  (0xB8FF4) [observed: §2.6]. The record holds more than that one part
  [observed in code: `nvf_play::dismember` tests name the turret among the multi-part
  Absolute torsos], so the single-part rule that explodes a crow on any kill (§4.2, #3435)
  does not take it, and the ordinary rule explodes a torso only with Bloody Mess (§4.2). So
  the dismemberment rules alone explain the report: without Bloody Mess the ceiling turret
  never exploded here.
- **Floor turrets.** Their body part data has no part that can be severed or explode
  [observed: §2.6]: no explosion or debris is named for them anywhere this note could read.
- **The creature record.** The schema's CREA layout names no death-explosion field: besides
  the editor ID, name, model and script, it lists the actor effects, unarmed attack, ACBS,
  factions, death item (`INAM`), voice, template, AI data, packages, DATA, attack reach,
  combat style, body part data (`PNAM`), turning speed, base scale, foot weight, impact
  material (`NAM4`), sound level (`NAM5`), sounds, impact data set (`CNAM`), melee list
  (`LNAM`) and animations [documented: `schemas/fnv/gameplay.json` CREA, from xEdit]. No
  ACBS flag names a death explosion or "no ragdoll" (bit 21 is Allow PC Dialogue, bit 23
  Immobile, bit 26 No Knockdowns, bit 27 Not Pushable) [documented: same]. Whether the
  turrets' records carry destruction data (`DEST`, which the schema does not list for CREA)
  was not checked [hypothesis: observer check 8149-turret-death, the data step].
- **Destruction data on the creature (read 2026-12-19, batch o46).** The turrets' CREA
  records carry destruction data, the same `DEST`/`DSTD` subrecords destructible objects
  have ([destruction-stages.md](destruction-stages.md)) [observed: FalloutNV.esm, read with a
  plain record walk and `fnvtool esm decode --formid 0007B23B` / `000A84B8`; `fnvtool esm
  survey`: 55 CREA with `DEST`, 52 with `DSTD`]. Every turret has one stage at 0 % health,
  flagged Disable (stage flag 2), naming an explosion and a debris with a count; the `DEST`
  health equals the creature's DATA health:
  - ceiling turrets (`CrTurretCeiling01`-`03`, `RobcoTurretCeiling`, `L38TurretCeiling01`,
    `V34TurretCeiling01`): `EyebotExplosion` (0x7078A) and 3
    `RobotGoreBits01` (0xB8FF4);
  - floor turrets Mark II and IV (`CrTurret01`, `CrTurret02`, `RCTurret01`, Hoover Dam's
    `VHDNCRTurret01`-`03`): the same explosion, 3 pieces; Mark VI and up (`CrTurret03`,
    `SVFloorTurret`, `FFEnclaveCampTurret`, `CampSearchlightTurret` and the `DLC03…` Mark
    VI-VIII): the same explosion, 5 pieces; `NVCrTurret03Steel` (Hidden Valley):
    `HVTurretExplosion` (0xCDA77), 5 pieces;
  - three Brotherhood/Outcast/Enclave Mark IVs (`CrTurret02Steel`/`Outcast`/`Enclave`) have
    the `DEST` header and no stage.
  The other creatures with destruction data: eyebots (`CrEyebotEnclave`, `CrEyebotCombat`,
  `SSHQEyebot` and the Enclave patrol eyebots: the same explosion, 3 pieces, Disable), the
  penthouse computer (`NVCRPenthousemaincomputer`) and Festus (same), ravens and CRVoid
  (no explosion, 3 `GoreBits01`, Disable), the Vault 22 spore plant (`BloatFlyExplosion`, 5
  `InsectGoreBits01`, no Disable) and `DeadEyebotEnclave` (an explosion, no debris, no
  Disable). Old World Blues' and Lonesome Road's turrets carry it too [observed: their .esm
  files]; Dead Money, Honest Hearts and Gun Runners' Arsenal add no creature with it.
  None of the turret creatures has a script (no `SCRI`) [observed: the same decode], so the
  data's own way is the destruction stage, not a script.
- **Scripts.** None of the turret creatures has a script (above) [observed: batch o46].

So the data gives every turret its explosion, debris and removal: the destruction stage.
What sets the stage off is the open part (§3 rule 2).

## 3. The rule (NVForever)

1. **Which actors**: a creature (not the player) whose own record (the one its leveled list
   gave it, else its base) carries destruction data with at least one stage
   (`Game::death_stages`, `blows_up_on_death`) [observed: the turrets' records, §2]; a
   creature that takes its data from a template and has no `DEST` of its own takes the first
   one along its template chain (HELIOS One's `LvlTurretCeiling2048Robot`, whose traits come
   from a leveled list of `CrTurretCeiling01`-`03`) [hypothesis: which template flag supplies
   destruction data is not documented; observed: the masters test, 2026-12-20]. That
   takes the turrets and, as their data is the same, the eyebots, Festus, the penthouse
   computer, the ravens, CRVoid, the Vault 22 spore plant and `DeadEyebotEnclave`
   [hypothesis: only turrets were seen in the original; the rule follows the data, and it
   costs nothing more than the turrets' rule]. The three Mark IVs whose `DEST` has no stage
   (`CrTurret02Steel`/`Outcast`/`Enclave`) and Mr. House's screens and chamber (no `DEST`)
   die as bodies.
2. **When**: a death by a hit (weapon damage, a blast: the death has a killing hit) sets the
   stage off [hypothesis: the stage follows the creature's destruction health, which weapon
   damage lowers; a hit was not landed in the original, observer check 8149 steps 1-4]. A
   death of no hit (KillActor, `killall`, DamageActorValue Health, an effect's damage) does
   **not**: the creature stays where it is, dead and enabled, with no explosion or debris
   [observed: batch o46, capture o46d_turret_death_8149, §5]. At a hit death the game asks
   the engine at once (`CombatRequest::BlowUp`, `fnv_game::turret_death`); OnDeath, death
   items, kill counts and karma go on as for any death.
3. **The stage**: the engine calls `Game::blow_up`, which reaches every stage of the
   creature's destruction data as object damage does (`Game::damage_object`, combat-rules.md
   C7): each stage's explosion and debris with its count come back, a stage's Disable
   disables the creature (a turret's does), Destroy marks it destroyed, and
   OnDestructionStageChange runs. The explosions go off at the middle of its drawn body
   parts, else at its reference's spot [design: a ceiling turret hangs below its spot]; the
   blast's source is the creature, with no weapon, so it rolls no dismemberment on anyone
   (dismemberment.md §4.2).
4. **No dismemberment roll** for the dead creature's hits when its stage names an explosion
   (`Game::blast_replaces_dismemberment`), so a torso explosion is not thrown as well
   [design]. A stage with debris and no explosion (the ravens') leaves the roll to the
   dismemberment rules (the crow's single-part torso, dismemberment.md §4.2, #3435).
5. **Removed**: a stage's Disable removes it as a script's plain Disable would (no fade), so
   no ragdoll is built and nothing is left to search; what it carried goes with it
   [hypothesis: observer check 8149-turret-death step 3]. It stays dead (GetDead 1) and keeps
   its time of death, which a script's Disable clears [design]. A creature with a stage drops
   no weapon on death, shot dead or not (`death_drops` passes it over) [hypothesis: same].
6. **Debris stays**: the pieces belong to nobody (the crosshair names none and none opens an
   inventory) and stay after the creature is gone, until their cell unloads or the 64-piece
   limit takes them (dismemberment.md §6) [design; documented for debris: GECK wiki Debris].

Before 2026-12-20 (#8149) the rule took Immobile armed robots, blew them up on any death and
took the explosion from the ceiling turret's body part data (`LimbExplosionRobot`) or, for a
floor turret, from Editor IDs with 4 pieces of debris; the data (§2) replaced all of it.

Log: `turret death: <name> <id> blows up on death (killed by a hit; its destruction stage
goes off)` at the death, or `turret death: <name> <id> dies of no hit: its destruction stage
does not go off`; then `turret death: <name> <id> blew up: explosion <id>, <n> pieces of
debris <id> (its destruction stage); removed | left standing` and `turret death: <id> throws
<n> debris pieces of <id> …` as the pieces fly.

## 4. Checks

Unit tests: fnv-game `turret_death` (which actors, a script's kill, a hit's kill and the
stage, a stage without Disable) and `turret_death_data` (the masters, with the game data:
the turrets' stages, the stageless Mark IV, HELIOS One's ceiling turret). Smoke:
`turret-death-ceiling` (HELIOS One) and `turret-death-floor` (a `CrTurret01` placed in
Goodsprings), each shot dead with the hit test aid; `turret-death-scripted` (the same
`CrTurret01` killed by `killall`: no blast).

## 5. Open

- Answered in part 2026-12-19 (observer check 8149-turret-death, capture job
  o46d_turret_death_8149) [observed]: the explosion and the removal are the creature's own
  destruction stage (§2), not a script; a scripted death (`DamageAV Health`, `Kill`)
  does **not** set it off in the original: the turret stays standing, dead and enabled.
  Rule 2's "whatever killed it" differs for script deaths. The rule should give way to the
  data's stage (its explosion, debris count and Disable flag), set off by weapon damage
  [hypothesis: a weapon hit was not landed in the capture; observer check 8149 steps 1-4].
  Built 2026-12-20 (#9129, §3).
- Old World Blues' and Lonesome Road's turrets carry the same stage; Dead Money, Honest
  Hearts and Gun Runners' Arsenal add none (§2).
- A creature killed by a script stays standing in the original [observed: §5]; NVForever
  leaves its death to the ordinary rules, so an Immobile creature's body may still fall or
  ragdoll [not checked here].
- Whether the stage needs the weapon's damage to reach the creature's destruction health
  (a kill by a small hit after script damage), or the weapon's On Hit (step 4), is open.
