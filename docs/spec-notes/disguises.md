# Spec notes: faction disguises

What makes faction armour a disguise, and who sees through it. Read from FalloutNV.esm
(records and the script source the masters carry, SCTX) on 2026-11-15 for #2611
(Arizona Killer: the NCR ranger armour Cato Hostilius gives the player). Code:
`crates/fnv-game/src/functions/actor.rs` (`player_enemy_of_factions`),
`crates/fnv-game/src/crime.rs` (`crime_enemy`), `crates/fnv-game/src/combat_group.rs`
(`raise_alarms`). The reputation side (reputations set to 0 while worn) is in
reputation.md.

## 1. The records [observed: FalloutNV.esm]

- **The armour.** The form list FactionGearNVNCR (0x000EE69A) holds the NCR pieces the
  scripts test with GetEquipped, among them ArmorNVNCRRangerCombat (0x00129254) and
  ArmorNVNCRRangerPatrol (0x000CE553); both carry NCRFactionOutfitWarningScript
  (0x0012B03C). HelmetNVNCRRangerCombat (0x00145EC5) carries no script. The other
  factions' outfits have scripts of the same shape (Legion, Brotherhood, Great Khans,
  Powder Gangers, White Glove Society).
- **The factions.** For the NCR:

  | faction | what its record says |
  |---|---|
  | NCRFactionNV 0x000A46E7 | Track Crime; Neutral to PlayerFaction; Enemy to the Legion and to the other outfits' `…Enemy` factions |
  | ArmorNCRFactionNV 0x00134B6C | Hidden, Track Crime; one reaction: Friend to itself |
  | ArmorNCRFactionNVEnemy 0x00134B47 | Hidden; Enemy to the Legion, Brotherhood, Great Khans, Powder Gangers, VBSOscarVelascoFaction |
  | VNCRSnifferFaction 0x0012676F | Hidden; Neutral to PlayerFaction, Ally to NCRFactionNV and itself |

  Every NCR soldier of Hoover Dam that the Arizona Killer assassination passes is in
  ArmorNCRFactionNV besides NCRFactionNV: Private Watson, Colonel Moore, Captain Graham,
  the K9 ranger (VHDKimballK9Trooper01REF), the MPs, the sharpshooter and Kimball's two
  ranger guards. All but Watson and Moore are in VNCRSnifferFaction as well (through the
  templates VHDKimballRangerTemplate and vHDRangerKimballGuardTEMPLATE, or their own
  lists) (`fnvtool actor factions`).
- **The pulse.** The spell DisguiseFactionPulseActorEffect (0x001413D1): one effect,
  DisguiseFactionPulseEffect (script effect, DisguiseFactionPulseScript 0x001411A4),
  magnitude 1, area 25, duration 5 s, range Touch; SPIT flags 0x60 (Area Effect Ignores
  LOS clear). The quest DisguiseFactionPulseQuest (0x001411A8) has a 1 s script delay.

## 2. What the scripts do [observed: the SCTX of the scripts named]

- **Putting the armour on** (NCRFactionOutfitWarningScript, OnEquip by the player):
  keeps the reputations and sets them to 0 (reputation.md), shows the tutorial and the
  NCR warning messages, starts DisguiseFactionPulseQuest, makes PlayerFaction and
  ArmorNCRFactionNV friends both ways (SetAlly with both flags 1) and puts the player in
  ArmorNCRFactionNVEnemy, so that the Legion, the Khans, the Brotherhood and the Powder
  Gangers take the player for NCR. When the player has sided the Brotherhood or the
  Khans with the NCR (VStoryEventBoS, VStoryEventKhans), their armour factions are made
  the player's friends too.
- **Taking it off** (OnUnequip, when no FactionGearNVNCR piece is left on): stops the
  quest, makes PlayerFaction and ArmorNCRFactionNV enemies both ways (SetEnemy with both
  flags 1, which is Neutral by its documented flags), takes the player out of
  ArmorNCRFactionNVEnemy and gives the reputations back.
- **The pulse** (DisguiseFactionQuestScript, every run of the quest's script): the player
  casts the pulse on itself (CastImmediateOnSelf); every 300 s a reminder message.
  The script's own notes say it filters the references within the radius, and a sniffer
  it finds is taken out of the disguise faction, "thus potentially turn[ing] them
  hostile to players with whom they have less than stellar relations".
- **The pulse's effect** (DisguiseFactionPulseScript): on start, on anyone but the
  player, a member of VNCRSnifferFaction leaves ArmorNCRFactionNV (the other factions'
  sniffers leave theirs); when the effect finishes the sniffer is put back.
- **A sniffer that starts fighting the player** (NCRSnifferScript, CrHDDogNCRBuddyScript,
  VHDKimballMPScript, VHDKimballMP01SCRIPT, VHDRangerKimballGuard01/02SCRIPT,
  VHDCaptainGrahamSCRIPT, HVRangerScript; OnStartCombat Player): when the pulse quest
  runs and the sniffer holds the pulse's effect (IsSpellTarget), SendAssaultAlarm on the
  player for NCRFactionNV and for VNCRSnifferFaction, and the sniffer's linked handler
  challenges the player when within 512 units. Each alarm turns the faction's members
  near the player: present, alive, in a loaded cell, within 1,900 units and not ignoring
  crime (crime-karma.md §3.5, #7055) [observed for Techatticup's faction, observer check
  241; hypothesis for these wide factions], not one member of NCRFactionNV picked across
  the whole map.
- **Kimball's speech** (VHDKimballSpeechSCRIPT): the guards are alarmed when the player
  has a weapon out (no camera or binoculars) within 3,072 units of
  VHDAssassinationSetupREF while carrying weapons is not allowed and the NCR fame is
  under the third threshold, unless a Stealth Boy runs. The disguise sets the fame to 0,
  so a disguised player must keep the weapon away there.

## 3. Who sees through the disguise

- **Only sniffers, only near** [observed: §1, §2]: a soldier stays in ArmorNCRFactionNV,
  the player's friend, unless it is a sniffer the pulse reached: within the effect's
  area, 25 feet (about 533 units, area-effects.md §2) of the player, and in sight (the
  spell does not ignore line of sight). Watson and Moore are no sniffers and are never
  taken out. The effect lasts 5 s and the pulse comes back every second, so a sniffer
  near the player stays out of the faction, and is back in it about 5 s after the
  player is away.
- **Seeing through is not attacking** [observed: §1]: out of ArmorNCRFactionNV a
  sniffer is left with NCRFactionNV and VNCRSnifferFaction, both Neutral to the player.
  It attacks only a player the NCR have something against: a low reputation (which ours
  does not yet turn into hostility, reputation.md §4), a faction enemy flag
  (SetPCEnemyOfFaction NCRFactionNV, a witnessed murder), or a grudge of its own.
- **A faction enemy flag against the friendship: the factions' order decides**
  [observed: the Mojave Outpost captures below, and the w6d8 probes at the end of this
  note]: GetFactionRelation with the player goes by an actor's factions in its record's
  order (the NPC_ SNAM list), the first one the player is flagged an enemy of (Enemy) or
  that is the player's friend (Friend) deciding; an Ally faction wins wherever it stands,
  unless it is flagged itself. The gate troopers list NCRFactionNV before
  ArmorNCRFactionNV: with NCRFactionNV flagged after a murder they went from Friend to
  Enemy and attacked a disguised player none of them had detected. Ranger Ghost lists
  ArmorNCRFactionNV first and stayed a friend, so a flag alone never turns a soldier
  whose record names the disguise faction first; only a sniffer the pulse took out of it
  is left with NCRFactionNV. Ours: `player_enemy_of_factions` (actor.rs), the factions
  in `factions_now`'s order, the run-time additions (AddToFaction) after the record's
  [hypothesis: where the original puts them]. The friendly faction flagged itself
  counts as flagged (w6d8: Ally and flag on one faction read Enemy), and an actor's own
  crime grudges (it was the victim or saw the crime)
  count whatever its factions say. A faction reaction of Enemy yields to a shared ally or
  friend faction (factions.md §4, #2560).
- **Blowing the cover** [observed: §2]: a sniffer near the player that detects the
  player and starts fighting sends the assault alarm for all NCR; that, not any
  sight of the disguise from afar, is how the whole dam turns on the player.

- **A seen crime ends it** [design: owner 2026-12-02, after a tester killed Vulpes Inculta
  at Nipton in Legion armour and no legionary turned]: a crime against a member of a
  faction that is the player's ally or friend (the disguise faction, ArmorNCRFactionNV,
  ArmorVCaesarsLegionFaction, …) that another member of that faction sees makes the
  player its enemy, as SetPCEnemyOfFaction would; the flag on the friendly faction
  itself comes before its friendship (above), so the disguise no longer shields its
  people. In the original a murder of an NCR soldier before the troopers flagged only
  NCRFactionNV, never ArmorNCRFactionNV (the Mojave Outpost captures below, the victim Sgt. Kilborn being in
  ArmorNCRFactionNVEnemy, not ArmorNCRFactionNV); the troopers still turned, by the
  order above.
  The crimes: a kill that is not self-defence (whatever the victim's alignment: a
  legionary's is Evil, so it is no murder), an assault (the victim counts as a witness,
  it saw who hit it), a seen theft or forced lock of their goods, and a caught
  pickpocket. Unseen, the disguise holds. `Game::crime_blows_disguise` (crime.rs). The
  original not probed.

### The Mojave Outpost captures (#6699, 2026-12-08)

[observed: nvf_capture observer campaigns `kilborn_plain`, `kilborn_disguise`,
`kilborn_disguise_unseen` and `kilborn_disguise_loud` (tools/capture/observe/), save
nvfairport, god mode, xNVSE 6.4.9, plugin version 10; outputs `obs_kilborn_*` in the
private capture folder.] The factions [observed: `fnvtool actor factions`]: Sgt. Kilborn
(vMojaveKilbornREF 0x001370C9) is in NCRFactionNV and ArmorNCRFactionNVEnemy, not in
ArmorNCRFactionNV; the gate troopers (0x00178A29/2A/2B/2C), Ranger Ghost (0x00140DAC, a
sniffer) and the HQ's Major Knight (0x00140DA7) and Ranger Jackson (0x00140DAD) are in
NCRFactionNV and ArmorNCRFactionNV. Each run sampled every loaded actor's combat target,
whether it detected the player, its faction relation with the player and both of its
player-enemy flags, and the player's enemy flags with the three NCR factions, at the gate,
at the gate again afterwards and in the HQ.

- **Staging.** Equipping the NCR Trooper Armor from the console put it on but did not
  run the armour's OnEquip script (NCRFactionOutfitWarningScript): the player was not in
  ArmorNCRFactionNVEnemy, the pulse quest did not run and the troopers read relation 0.
  The first run then applied that script's effects (§2, "Putting the armour on") by
  hand; with them every NCR soldier read Friend before the crime. The campaigns in the
  repository now equip the armour from a script instead [hypothesis: that runs the
  OnEquip], and their header columns show whether it did.
- **No disguise.** Kilborn killed by the player beside the gate: the player became a
  murderer, NCR infamy rose by 30, and NCRFactionNV (not ArmorNCRFactionNV) was flagged.
  Every NCR soldier outside read Enemy and the faction flag, none the crime grudge
  (only Kilborn); Ghost and three troopers started fighting the player within 0.02 game
  hours though **none of the troopers had detected the player**. The flag was gone 0.4
  game hours later; in the HQ Knight and Jackson stayed calm.
- **Disguised, seen.** The same flags (NCRFactionNV only, never ArmorNCRFactionNV, the
  same infamy). Four troopers went from Friend to Enemy and attacked one after another
  over 0.3 game hours, again without detecting the player: the flag outranked the
  disguise for them (the faction order, above). Ghost read the faction flag but stayed a
  friend and never fought (§5). Once the flag cleared (under 0.4 game hours after) the
  troopers read Friend again, their fights ended on the move to the HQ, and Knight and
  Jackson read Friend and stayed calm.
- **Disguised, unseen** (3,000 units east, nobody detecting the player). A silent kill
  made the player a murderer with no infamy, yet flagged NCRFactionNV for about 0.06
  game hours; the troopers read Enemy meanwhile but were 5,500 units off and never
  fought. A frag grenade did the same, the flag lasting about 0.03 game hours; no
  trooper detected the player at the blast or after. Ours: crime-karma.md §3.4.
- **Bystanders.** In no run did either outpost brahmin (0x00161441/42), the caravan's
  pack brahmin, merchant or mercenary, the prospector or the traveler enter combat or
  change relation.

## 4. Alarms and the disguise [design]

Ours passes an alarm to an actor's allies when it starts fighting and (NVForever's own
addition) when it only notices a hostile, so a camp wakes as one (combat-groups.md §1,
`combat_group.rs` `raise_alarms`). A hearer that would not attack the foe itself joins
with a grudge, but never against its own ally or friend (`comrades`). A soldier the
disguise fools counts the player as a friend (ArmorNCRFactionNV), so no alarm, from a
glimpse or a fight, turns it on the player; before #2611 the faction enemy flag made the
player its enemy, and one sniffer's notice (#2611: the K9 ranger at 3,519 units, value
-14.9) went round the dam. Only the sniffer scripts' SendAssaultAlarm (§2) speaks for the
whole faction when a sniffer near the player starts fighting.

## 5. Open

- Answered by the Mojave Outpost captures (§3, the faction order): whether the disguise friendship
  outranks a faction enemy flag (check 173, owner-review.md item 81).
- Ghost (a sniffer, ArmorNCRFactionNV first) read GetActorFactionPlayerEnemy 1 but
  relation 3 and never fought; Kilborn himself read 3 too (he shares
  ArmorNCRFactionNVEnemy with the disguised player). Ours gives a faction no reaction to
  itself, so Kilborn reads Neutral; whether sharing a faction makes the original's
  Friend is not modelled.
- The "unknown" shot of #2611 (a hit on the player for 54.2 with no attacker logged, the
  NCR measured 4,960-4,990 units off and hidden): not reproduced without the owner's
  log; the hit log names no attacker when the shot came from no actor the engine knows
  (a turret's or a scripted projectile, or a shooter not in the high process).
- Reputation's hostility (Vilified NCR attacking on sight) is not built (reputation.md §4);
  when it is, the disguise's reset of the reputations to 0 is what hides it.

## 6. Every faction disguise, and co-op

- **The five outfits** [observed: FalloutNV.esm, FLST and FACT records by Editor ID
  (`fnvtool esm inventory`) and the OnUnequip blocks of the outfit scripts (SCTX, read
  for the function names and arguments only), 2026-12-11]. Each script ends its disguise
  when no piece of its gear list is worn: SetEnemy between PlayerFaction and its armour
  faction (flags 1 1) and RemoveFromFaction of the armour faction's `…Enemy` faction:

  | outfit script | gear list | armour faction | `…Enemy` faction |
  |---|---|---|---|
  | CaesarsLegionFactionOutfitWarningScript 0x001264EB | FactionGearNVCaesar 0x000EE48D | ArmorVCaesarsLegionFaction 0x00134B6E | ArmorVCaesarsLegionFactionEnemy 0x00134B49 |
  | NCRFactionOutfitWarningScript 0x0012B03C | FactionGearNVNCR 0x000EE69A | ArmorNCRFactionNV 0x00134B6C | ArmorNCRFactionNVEnemy 0x00134B47 |
  | BrotherhoodFactionOutfitWarningScript 0x00134B6F | FactionGearNVBrotherhood 0x000EE9F9 | ArmorBrotherhoodSteelFaction 0x00134B6A | ArmorBrotherhoodSteelFactionEnemy 0x00134B4A |
  | KhanFactionOutfitWarningScript 0x00134B70 | FactionGearNVGreatKhans 0x000EE699 | ArmorGreatKhansFactionNV 0x00134B6B | ArmorGreatKhansFactionNVEnemy 0x00134B48 |
  | PowderGangOutfitWarningScript 0x00134B71 | FactionGearNVPowder 0x000EEA67 | ArmorPowderGangerFactionNV 0x00134B6D | ArmorPowderGangerFactionNVEnemy 0x00134B4B |

  The White Glove Society's (VMS18WhiteGloveSocietyFactionOutfitWarningScript
  0x00163116) tests two pieces together (VMS18WhiteGloveMask with OutfitFormalWear or
  ArmorWhiteGloveSociety), has an armour faction (ArmorVWhiteGloveSocietyFaction
  0x00163115) and no `…Enemy` faction. Its SetAlly and SetEnemy have the others' flags,
  1 1 on and 1 1 off [observed: the script read by `tests/coop_disguises_data.rs` run on
  the game data, 2026-12-24, #9809].
- **Co-op, shared faction standing** [design, owner 2026-12-11]: the outfit scripts run
  for the player only (`OnEquip Player`), so in the host's world only the host's player
  is disguised. With the host's lobby row "Shared faction standing" on, another player's
  actor is judged as the host's player with each disguise's two reactions and `…Enemy`
  faction as that player's own gear has them: a piece of the gear list worn, or for the
  White Glove Society the mask with either suit. The pulse that lets a sniffer see through
  a disguise (§3) is still cast by the host's player only
  (`crates/fnv-game/src/coop_standing.rs`).
- **Outfits of other plugins** [design, #9674]: `crates/fnv-game/src/coop_disguises.rs`
  reads them from the load order's item scripts: `OnEquip Player` makes PlayerFaction and a
  faction allies or friends (SetAlly), `OnUnequip Player` undoes it (SetEnemy). The flags
  give the two reactions, AddToFaction and RemoveFromFaction the `…Enemy` faction, and the
  `player.GetEquipped` tests on the way to those calls what must be worn. The six above are
  named in the code as well and counted whatever the rule finds. Over the base game and its
  four story add-ons it reads each of the six the same and finds no others [observed:
  `tests/coop_disguises_data.rs` run on the game data, 2026-12-24, #9809].

## Wave 6D-8 Live Observation (2026-11-25)

- **Multi-faction PC enemy flag interaction (`SetPCEnemyOfFaction` / `GetFactionRelation`)** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probes `w6d8_26_multifaction_precedence_and_disguise_override` (`PROBE|w6d8_26_multifaction_precedence_and_disguise_override|enAl=2 enFr=3 alFr=2 pcFlag=1 pcEnFr=1 pcEnAl=2 pcEnOnly=1 pcClr=0`) and `w6d8p2_26_multifaction_swap_order` (`PROBE|w6d8p2_26_multifaction_swap_order|frAl=2 frPcEn=3 alPcEn=2 sameAlPcEn=1`)]: across two distinct factions (`rF1`, `rF2`), `rF1` Neutral+PC-Enemy paired with `rF2` Friend returned `Enemy (1)` (`pcEnFr=1`), whereas swapping roles (`rF1` Friend, `rF2` Neutral+PC-Enemy) returned `Friend (3)` (`frPcEn=3`, faction-order-dependent); an `Ally (2)` pair on the other faction returned `Ally (2)` in both orders (`pcEnAl=2`, `alPcEn=2`), while setting `Ally` + PC-Enemy on the same faction `rF2` forced `Enemy (1)` (`sameAlPcEn=1`), and `ClearFactionPlayerEnemyFlag` cleared `GetPCEnemyOfFaction` back to `0` (`pcClr=0`).
