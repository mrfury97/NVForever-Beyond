# ResurrectActor: a dead actor alive again

Code: `crates/fnv-game/src/resurrect.rs` (the rules), `engine/nvforever/src/resurrect.rs`
(on screen), `fnv_sim::leveled::roll_seed` (the picks rolled again). Smoke test
`resurrect-actor`. Ranked fourth of the playthrough blockers
(docs/design/script-function-coverage.md §5): 515 calls in 76 quests, among them Yes
Man's resurrections (VMQYesManSupport), Ring-a-Ding-Ding! (VMQTops) and every
companion's dialogue quest.

## 1. Sources

- [documented: GECK wiki ResurrectActor, the owner's export `functions.xml`] "Resurrects
  an actor from the dead or unconscious state." One optional parameter, Anim (0 or 1):
  1, "the actor stands up after being resurrected"; 0, "he is standing up after being
  resurrected". Notes: with the flag 0 Fallout 3 could crash; with 1 the actor "will fall
  through the geometry unless it is called in the same frame as their death"; with 1
  "body data will not be updated" (dismembered limbs stay gone on the living actor).
- [observed: function probes fp5, 2026-10-17] after `KillActor player 0 1` then
  `ResurrectActor 0` on Ringo: GetDead 0, GetCauseofDeath −1, GetHealthPercentage 1.0.
- [observed: owner, 2026-10-17] "they respawn in their default standing position"; "we
  shouldnt need a getup animation for resurrect"; "resurrect rerolls any level list or
  random gen on the actor record so if it comes from a template with an item list or its
  a generic that can be male female all this will be re rolled on the resurrected
  actor".
- [observed: the shipped scripts, `fnvtool script decompile` over FalloutNV.esm,
  2026-10-17; 170 call sites] the corpse is moved first and raised after it: Yes Man
  (`MoveTo` a marker, then `ResurrectActor` in the same block; VMQYesManSupport), the
  robot squads (`bot01.MoveTo` in one frame, `bot01.ResurrectActor` the next, then
  `StartCombat player`), the NCR and Legion hit squads (four references raised in a row,
  then counted as spawns). One OnHit block calls `ResurrectActor` on its own actor when
  its Health is below 0, then `ResetHealth`, so it is called on actors that are not dead.
- [hypothesis: reported in #7395 from capture t4b_07_resurrect_semantics, which no
  probe committed to `tools/capture` holds yet; as reported: 2026-12-11, Fallout: New
  Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30] two spawned `GSSettlerAAM`
  (`0x00104F02`, no TPLT, no CNTO) given `SetAV Variable05` (1 and 2), `ModAV Strength 3`
  (5 to 8), `AddItem Caps 123`, `AddSpell JasonBrightGlowSpell` (an ability that is not
  dispelled at death) and a timed burn (`CastImmediateOnSelf FlamerBurnEffectSpell`),
  killed, raised after the burn ran out. `ResurrectActor 0`: Variable05 1 to 0,
  Strength 8 to 5, Caps 123 to 0, IsSpellTarget JasonBrightGlowSpell 1 to 0.
  `ResurrectActor 1`: Variable05 2, Strength 8, Caps 131, IsSpellTarget 1, all kept.
  The earlier w6d7_38 (end of this note, committed) agrees and is what backs these
  parts as [observed]: 0 cleared ModAV and the added items, 1 kept them, both kept
  faction ranks. The SetAV and spell parts rest on t4b_07 alone.
- [observed: o43, 2026-12-13, #7739, console reads through nvf_capture] `ResurrectActor 0` on a placed reference,
  Easy Pete (EasyPeteRef 0x00104C80): 3 caps and Variable05 0 at the start; 126 and 1
  after `AddItem Caps 123` and `SetAV Variable05 1`; the same while dead; after the
  raise **4 caps and Variable05 0**: the gift and the SetAV gone, his own list rolled
  again. The same on a `PlaceAtMe GSSettlerAAM`: 3 and 0, then 126 and 1, then **0 caps
  and Variable05 0** (its own 3 caps not given back this time: a new roll of 0, or the
  list not made up [hypothesis]). `AddSpell JasonBrightGlowSpell` read `IsSpellTarget` 0
  on Pete before and after, so the spell part is not settled by it. A leveled actor
  under both flags was tried and not read (the probe for its base form did not
  compile).
- [observed: capture rs1, 2026-10-17; request `resurrect-1.toml`, results in the probe
  session's notes `results/resurrect-1/`; save nvftest, GSGasStation] Ringo standing
  at (685, -5602, 7553), his start (529, -5650); given three Stimpaks (none of his own),
  killed: his reference at (728, -5608, 7565), after a shove (730, -5609, 7565): **the
  reference follows the ragdoll**. Two Stimpaks taken from the corpse (1 left).
  `ResurrectActor 0`: GetDead 0 and **standing in the first frame**, dressed, at (730,
  -5609, 7563); GetKnockedState 0 and GetSitting 0 then and after 30 and 180 frames,
  still in place after 180 frames (7559: settling); health 1.0, IsInCombat 0; **one
  Stimpak: the items left on the corpse are kept**, the looted ones do not come back.
  Killed and shoved again (769, -5573), `ResurrectActor 1`: GetKnockedState 0 at once and
  after 30, 120 and 300 frames; the screenshots at once and after 30 frames show a torn
  red body standing in the air above the counter, gone by 120 frames; after 300 frames
  he had walked to (801, -5846), IsInCombat 0. Chet killed and raised while the general
  store was not loaded: GetDead 1 then 0, his position unchanged, standing (GetDead 0,
  GetKnockedState 0) when the player arrived. GetCurrentAIPackage answered nothing
  (none) for Ringo before and after, so the package itself is not checked.

## 2. The rules (`fnv_game::resurrect`)

The two flags (#7395) [observed: w6d7_38, for ModAV, items and faction ranks; o43,
for SetAV and items on a placed and a created reference; hypothesis: reported in #7395
from t4b_07, for spells]: `ResurrectActor 0`
(`Game::resurrect_actor`) is a full reset, points 1 and 2 and point 2a; `ResurrectActor
1` stands the actor up as it was, point 1 only: no roll (`RefExtra::rolls` unchanged)
[hypothesis: both captures raised spawned actors with no TPLT, so neither shows what
flag 1 does to a leveled pick, and the owner's 2026-10-17 "rerolls any level list"
names no flag; observer check 7395-resurrect-actor-items-and-picks], no items made up or taken, no abilities swapped, actor values, items and spells as
scripts left them. The engine's own revivals (`Game::resurrect`: SetUnconscious on a
corpse, ResurrectActorEx, ResurrectAll, a co-op revive, the player's death recovery)
keep the rules as they were before #7395, points 1 and 2 without 2a [hypothesis: the
captures tried ResurrectActor only].

1. Not dead, not unconscious; killer and cause of death forgotten; every actor value's
   damage gone (the limbs' too) [observed: fp5 for health, cause and dead; hypothesis for
   the limbs, from the owner's "generated again"].
2. A **dead** actor is generated again from its record [observed: owner]:
   - its random choices are rolled again: `RefExtra::rolls` counts the resurrections and
     seeds its leveled picks (`roll_seed`: the reference itself at 0, so an actor never
     resurrected keeps the picks it always had; a different seed after each roll). A
     placed leveled list, or a template that is one, may stand for another entry (a man
     or a woman);
   - when the roll gives a pick with another record or race, the abilities the old
     pick's record and race gave it (SPLO, aid-items.md §13) leave its spell list and
     their effects end, and the new pick's join it (#7044) [hypothesis: abilities are not in what the owner saw; as the roll itself, observed: owner 2026-10-17,
     "generated again"]. A spell list does not keep where an entry came from: an ability
     a script added stays unless the old pick listed it too, as with a race change;
   - when its carried items come through such a pick (and with `ResurrectActor 0`
     always, point 2a) (a leveled list on the way of its
     Inventory template chain), the template they come from follows the new pick and the
     items are rolled again with their leveled lists and worn and drawn again
     (`fnv_sim::World::reset_inventory`); a source with no items leaves it with none.
     Otherwise, in the engine's own revivals (`Game::resurrect`), an actor with its own
     item list keeps what it carries: items taken from the corpse stay taken, items
     given stay [observed: rs1, one Stimpak of three left after two were looted; rs1
     used `ResurrectActor 0`, which o43 shows taking back given items (point 2a), so
     rs1's kept Stimpak is unexplained and the rule here is kept for the engine's
     revivals only, design]. The items of its own list are made up again
     (`fnv_sim::World::restock_inventory`, issue #2683): the list is rolled anew, its
     leveled lists with it, and of each item the roll gives as many are added as the
     actor has fewer; what it still carries is not doubled [hypothesis: the owner's
     "rerolls any level list" read for an actor's own list; rs1 does not say, Ringo was
     given the Stimpaks and lost none of his own items. Design: made up and not replaced,
     so rs1's given Stimpak stays; observer check 197]. The faction hit squads need it:
     four placed references that VFactionSquadListSCRIPT resurrects for every visit
     (`rActor01.Resurrect`) [observed: the script's text], their weapons in leveled lists
     of their own item lists [observed: `fnvtool esm decode`, VEFR02LegionThugLeaderCM's
     CNTO VFactionSquadLegionLeaderWeapons]. Without it a squad whose bodies were looted
     came back with fists [observed: owner playtest 2026-11-15]. A roll that gives other
     items than the last one adds them to what was left, so an unlooted body can come
     back with a little more than one roll's worth [design: accepted];
   - it leaves combat (`Game::stop_combat`), with either flag [hypothesis: a new actor
     starts calm; rs1 read IsInCombat 0 after, but Ringo was never fighting].
   - What scripts set otherwise stays: factions [observed: w6d7_38, ranks kept with
     both flags], packages, essential, AI off, dispositions [hypothesis: not in the
     captures]. Teammate state was cleared at the death already (SetPlayerTeammate's wiki
     note, `Game::kill`).
2a. **`ResurrectActor 0` only, not on the player**: what scripts gave it goes
   [observed: w6d7_38, ModAV and items;  o43, 2026-12-13, #7739, console reads through nvf_capture, SetAV and items;
   hypothesis: reported in #7395 from t4b_07, spells]:
   - actor values set (SetAV) or modified (ModAV), S.P.E.C.I.A.L. included
     (`RefExtra::actor_values`, `av_permanent`, `ability_mods` and the world's
     attribute values): back to the record's;
   - spells added (AddSpell, `RefExtra::spells` less what the record, the race and the
     engine give), their effects ended; a spell AddSpell put on the base
     (`FormChanges::base_spells`) is marked removed for this reference so it does not
     come back (`Game::drop_added_spells`) [hypothesis: the same for addictions and other
     spell types; the capture tried an ability];
   - items: placed or created at run time alike, it carries its record's items again,
     rolled anew, and what it was given is gone (`fnv_sim::World::reset_inventory`)
     [observed: o43, 2026-12-13, #7739, console reads through nvf_capture]: placed Easy Pete lost 123 given caps and came
     back with 4 of his own, a PlaceAtMe settler lost its gift too. rs1's Ringo, raised
     with 0, kept a given Stimpak: unexplained (observer check
     7395-resurrect-actor-items-and-picks, step 4, repeats rs1). The faction squads (`Resurrect`, 0) come
     back with their own lists rolled again, so they are armed again;
   - not settled, kept [hypothesis]: the temporary modifiers of effects still on it
     (`av_temporary`, they follow those effects), ResurrectActor on the player (resets
     nothing).
3. A **living** actor is only healed (point 1), with either flag: nothing is rolled again or reset [hypothesis:
   regenerating a living companion would strip its gear; the OnHit call above].
4. **Where**: where its body lies [observed: rs1, the reference follows the ragdoll and
   the actor stands up there], which is where it died or where a script moved the corpse
   [observed: the scripts move the corpse first]. The engine reads the ragdoll's pelvis
   when it takes the corpse away (`Game::stand_where_the_body_lies`, which also starts
   its walker again there). "Default standing position" is the pose: standing in the
   first frame [observed: rs1].
5. **Animate flag**: kept with the resurrection (`Resurrection::animate`); both values
   stand at once [design: the owner's "no getup animation"]. The original's torn body in
   the air with 1 (rs1) is not copied.
6. **Not loaded**: the same rules; it stays where it is [observed: rs1, Chet].
7. Each resurrection is kept for the engine (`Game::take_resurrections`), not saved.

## 3. On screen (`engine/nvforever/src/resurrect.rs`)

- The ragdoll leaves the physics world and its resting pose is forgotten.
- Before the ragdoll goes, the reference is put at its pelvis body (in the physics world,
  or the pose it rests in).
- A regenerated actor that is drawn gets a new body: the corpse entity is despawned and
  the actor spawned again in its standing pose from its record with the new seed
  (`ActorWorld::rolls`, applied to every appearance the engine resolves). A resident
  (`--npc-packages`, the default with `--play`) is spawned by `residents.rs` where its
  walker stands (`Residents::redraw`; the walker was started again at the body,
  `Game::teleported`) and its packages take it up, as they skip dead actors only
  (`fnv_ai`). An actor drawn by its cell without packages is spawned at its reference's
  new place.
- Not drawn: nothing to do; it is drawn alive with its new roll when its cell loads.
- The rolls of a loaded save are read once when the game state is there.
- Log: `resurrect: <ref> (<name>) alive again (animate N): its ragdoll taken away, …`,
  then `resurrect: <ref> drawn standing again N s after, package <package>`.

## 4. Not done

- GetPos of a corpse does not follow its ragdoll while it lies (only at the
  resurrection); rs1 shows the original's does.
- The game-side name, factions and Respawn flag of a re-rolled leveled actor are still
  read through its first pick (`GameData::template_source` with the reference's own
  seed); only its look and its carried items follow the new pick.
- A cell reset (`fnv_game::respawn`) does not roll the picks again or redraw the body
  (it keeps the drawn entity, `cell_resets.rs`).
- Dismembered limbs (`RefExtra::limbs_gone`): `ResurrectActor 0` clears them, so
  IsLimbGone answers 0 and the engine draws the actor whole again [hypothesis: the wiki
  says only that with 1 "body data will not be updated", which suggests 0 does update
  it]; `ResurrectActor 1` keeps them gone [documented, the same note]. Not yet checked
  with the observer.
- ResurrectActor on the player.

### Wave 6D-7 Live Observation (2026-11-25)
- **`Resurrect 0` vs `Resurrect 1` AVs, factions, and inventory** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging, catalog `tools/capture/nvse/catalogs/wave6d7_actors_avs_aid_slots_observed.json`, probe `w6d7_38_resurrect_0_vs_1_avs_limbs_factions_and_inv`]: both modes preserve faction rank; `Resurrect 1` keeps `ModAV` and added inventory, whereas in original FNV `Resurrect 0` cleared `ModAV` and regenerated inventory (`r0(d=0,s=6.0->6.0,lg=0->0,f=2,inv=0)|r1(d=0,s=9.0,lg=0->0,f=2,inv=2)`).
