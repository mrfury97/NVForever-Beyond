# The ITR NVSE plugin's functions (2026-11-01, #1011)

ITR's (itr-nvse's) script functions as NVForever builds them: the pure ones in the
script VM (`crates/fnv-script/src/vm/itr.rs`), the ones on the game in
`crates/fnv-extender/src/nvse_itr1.rs` (batch 1) and `nvse_itr2.rs` (batch 2). Sources: the
GECK wiki export [documented: the page named], then the probe set `itr`
(`tools/capture/jip_probes.py`, run in the original with itr-nvse.dll installed, from the
owner's save; lab `L5.ext.itr`, §13) [observed]: where a probe confirmed a page the row
says `[observed]`, where it contradicted one NVForever follows the game and says so. What
neither a page nor a probe settles stays `[hypothesis]`. Four names have no page
(Duplicate, Sv_Join, Sv_Reverse, Sv_TrimStr): Sv_Join, Sv_Reverse and Sv_TrimStr are
observed now; Duplicate is chosen from the name and the catalogue's parameters
`[hypothesis]`.

ITR keeps most of its state in the plugin, not the save: a load clears it [documented:
the pages that say so; hypothesis for the others]. NVForever keeps it in
`Game::other.itr` (a load builds a new game state, so it goes). Three settings are kept
"in static memory" until the game is restarted [documented: SetFallDamageMult,
SetNoWeaponSearch, SetPreventWeaponSwitch]: they ride across a load with the event
handlers (`ItrKept` in `Game::take_session`).

## 1. Strings (the VM)

| Function | NVForever |
|---|---|
| Sv_Join `array [delimiter]` | the array's values in its order, each as ToString writes it, the delimiter between them; no delimiter joins them as they are [observed: itr probes, "a-b-c" and "abc"; no page] |
| Sv_Reverse `text` | the characters in reverse order [observed: "abc d" gives "d cba"; no page] |
| Sv_TrimStr `text` | white space taken off both ends [observed: "  ab c  " gives "ab c"; no page] |

## 2. Actors (batch 1)

| Function | NVForever |
|---|---|
| GetFallDamageMult `[actor]`, SetFallDamageMult `mult [actor]`, ClearFallDamageMult `[actor]` | the actor's override, else the global multiplier, 1 when unset; below 0 kept at 0; an actor's 1 clears its override; ClearFallDamageMult with no actor at all clears every override and the global one [documented; observed: itr probes, 2 global, 0.5 the player, -3 read back 0, all 1 after the clear]. The engine's falls (`nvf-play` `falls.rs`) multiply the damage by it. Kept across a load [documented] |
| DisableCrouching `disable`, ForceCrouch `crouch` | `Game::sneaks` (read by IsSneaking and the engine's NPC stance) answers ForceCrouch's word, else DisableCrouching's "no", before every other rule [documented: "regardless of what the combat AI, follower behaviour, or movement packages request"; ForceCrouch "bypasses DisableCrouching"]; a new DisableCrouching call drops a forced stance [hypothesis]. 0 on a non-actor [documented] |
| Set/GetNoWeaponSearch, Set/GetPreventWeaponSwitch `flag` | the switch, kept across a load [documented; observed: each setter returns 1 and the getter reads it back]. The combat AI reads them (#7379): NoWeaponSearch: no weapon or ammunition fetched (`fnv_ai::rearm`; a fetch under way is dropped) and no stimpak used (`npc_stimpaks`) [documented: SetNoWeaponSearch, as #7379 reads the page: the combat item search covers weapons and aid]. PreventWeaponSwitch: no swap of its own, by combat style (`style_weapon`), by distance or into an empty hand (`rearm`), nor a creature's body-weapon switch (`body_weapons.rs`: the drawn arm stays, a spent gun reloads; its first arm is still chosen) [documented: SetPreventWeaponSwitch, as #7379 reads it]; EquipItem and the outfitting still equip [documented]. The companion wheel's orders go through the style rule, so they are held too [hypothesis] |
| Set/GetOnContactWatch `flag` | the switch [documented; observed]; see Contact events below |
| SetAlertNS `toggle [seconds]`, GetAlertNS | alert for the seconds (at most 86400) or until cleared; 0 clears it and its timer; a timer that runs out while the actor fights holds until combat ends [documented]. GetIsAlerted reads it (`Game::is_alerted`). GetAlertNS: seconds left, -1 with no timer, 0 untracked [documented; observed: 10, -1, GetIsAlerted 1, 0 after clearing] |
| GetHairColorAlt `[channel] [npc]`, SetHairColorAlt `r g b [npc]` | the NPC base's HCLR: channel 1-3 red, green, blue, else red + green·256 + blue·65536 (GetHairColor's packing) [documented; the packing observed for GetHairColor]; the setter keeps each channel's low 8 bits [documented; observed: red 300 reads 44, Doc Mitchell's packed 12040127]; 0 for no NPC. The NPC given as an argument raised a script error in the game for both a base and a reference [observed]; the calling reference works. NVForever still reads the argument [decision: a superset that harms nothing] |
| SetCreatureCombatSkill `value [creature]` | the creature base's DATA combat skill, at most 255 (below 0: 0 [hypothesis]); GetCreatureCombatSkill reads it [documented] |

### ITR:OnFrenzy (#5770)

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] ITR dispatches this event when an actor becomes frenzied as
  their brain condition crosses to zero. The event passes the actor reference.
  [GECK Wiki](https://geckwiki.com/index.php?title=ITR:OnFrenzy)
- [documented] BrainCondition is actor value 31.
  [GECK actor-value table](https://geckwiki.com/index.php/Actor_Value_Codes)
- [design] The crate dispatches from the actor-value write path when effective
  BrainCondition falls from positive to zero or below. It uses the base,
  modifiers and damage together. Further damage at or below zero stays silent.
  Recovery to a positive value allows the next crossing to dispatch again.
  The applied delta of an effect modifier is recorded before dispatch so
  a callback can dispel the effect and remove its contribution.
- [design] A callback gets one explicit actor reference and no implicit receiver.
  A callback cannot recursively fire frenzy for the same actor. Crossing
  detection uses the effective value immediately before each write, so after a
  save reload it starts from the restored actor values. The in-flight dispatch
  guard belongs to the active game and is fresh on reload.

### Contact events

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] “0 for contacts against static geometry.”
  [GECK Wiki OnContactBegin](https://geckwiki.com/index.php?title=ITR:OnContactBegin)
- [documented] “0 = rigid body, 1 = character proxy, 2 = phantom, 3 = dead actor proximity.”
  [Nexus description](https://www.nexusmods.com/newvegas/mods/96922?tab=description)
- [documented] “Watch state does not persist across save/load.”
  [GECK Wiki SetOnContactWatch](https://geckwiki.com/index.php?title=SetOnContactWatch)
- [documented] The v1.0.8 changelog says SetOnContactWatch “can now watch a base form”.
  [Nexus changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
- [design] Watching matches reference IDs. The base-form fan-out from v1.0.8
  is pending. The watched reference is the calling reference and filter slot 0.
  Active pairs use the other reference or static collider identity, plus the
  channel. Static contacts pass zero only to the handler. Disabling the watch
  or the watched reference drops active pairs without an end callback.
- [design] Collection uses solver contacts, the controller skin plus 1/16 game
  unit, loaded scripted trigger overlaps, and corpse volumes within one
  extra capsule radius of the controller. These engine rules are unprobed.

### Jump initiation

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] ITR NVSE 2.3.0 lists ITR:OnJumpStart. The event dispatches the
  actor reference when a jump begins. Walking off a ledge does not trigger it.
  [ITR NVSE event list](https://www.nexusmods.com/newvegas/mods/96922)

  > Ref: the actor that started jumping.

  [GECK Wiki OnJumpStart](https://geckwiki.com/index.php?title=ITR%3AOnJumpStart)
- [design] Record an upward jump impulse accepted by the character controller,
  including a jump out of water. Report it after the physics steps, before the
  frame's scripted updates, with the actor as the calling reference. Player jumps
  and scripted jumps by simulated NPCs are covered. The event adds no NPC jump
  behavior. Check for listeners before queuing and building arguments. Reports are
  consumed in their frame and have no saved state.

## 3. Camera, keys, eyes (batch 1)

| Function | NVForever |
|---|---|
| Set/GetAimZoomFirstPersonOnly | the switch; SetAimZoom… returns the new setting [documented; observed]; the INI's start value is not read (no ITR INI in NVForever), so off [decision] |
| SetCameraAngle `enable x y z` | the override in degrees, 0 releases it [documented]; returns 0 (the page's type is None) [hypothesis]; an angle that is not a finite number changes nothing [decision] |
| SetDialogueCameraEnabled, …Mode `0-3`, …FixedAngle `0-11`, …Angle `-1/0-11`, …AngleEnabled `angle on`, …Dolly `speed max [once]`, …Shake `amplitude` | the settings (`DialogueCamera`): out-of-range values return 0 [observed: mode 9, fixed angle 12, angle 15], FixedAngle returns the angle, Angle the angle chosen (-1 picks one of the allowed angles at random), Shake -1 the default 3 [documented]; AngleEnabled returns 1 done / 0 out of range [hypothesis]; Dolly and Shake refuse a value that is not a finite number, 0 [decision] |
| DisableKeyEx `key [mask]`, EnableKeyEx `key [mask]` | DisableKey/EnableKey with mask groups: a key stays disabled while a group holds it; EnableKeyEx without a mask releases it outright [observed: itr probes, key 87 held by groups 1 and 2 stays disabled when 1 lets go, comes free when 2 does; the page says only that the mask "releases keys that were disabled under the matching group mask"]; each fires ITR:OnKeyDisabled / ITR:OnKeyEnabled with the key and mask [documented: the events; hypothesis: their parameters, no page]; any code 1-65535 is taken [observed: 300 returns 1]; vanilla EnableKey frees the key and drops its groups too [hypothesis: the groups sit on DisableKey's one switch] |
| AddRaceEye `race eyes`, RemoveRaceEye, ClearRaceEyes `race` | the race's eye list (GetRaceEyes and the race menu read it, the generic list 1): only playable eyes join [documented: AddRaceEye]; 1 when the list changed [observed: EyeRaider added then removed, 1 and 1] |
| SetEyeMesh `eyes left [right]`, ClearEyeMesh `eyes` | the meshes by eyes form, right = left when not given [documented]; both return 1 for an eyes form, ClearEyeMesh also when nothing was set [observed]; for the engine's head model on its next Update3D: follow-up |

### ITR input events

- [documented] ITR NVSE 1.0.0 introduced
  [ITR:OnDoubleTap](https://geckwiki.com/index.php?title=ITR:OnDoubleTap) and
  [ITR:OnKeyHeld](https://geckwiki.com/index.php?title=ITR:OnKeyHeld). Both
  report a DirectInput scan code. The Nexus #96922 ITR NVSE v2.3.0 description lists
  `iDoubleTapThresholdMs=300`, `iKeyHeldThresholdMs=500`, and `iKeyHeldRepeatMs=250` under Event Tuning. The
  public hold event reports the scan code and total elapsed hold seconds. See the Input Events and Event Tuning sections of
  the [Nexus Mods #96922 description](https://www.nexusmods.com/newvegas/mods/96922?tab=description).
- [observed, operator report] On 2026-12-04, SetEventHandler returned 1.0 for both OnDoubleTap and OnKeyHeld on Fallout: New Vegas 1.4.0.525 (0x040020D0), xNVSE 6.4.9 (0x06040090), and itr-nvse 20300 after a fresh coc GSProspectorSaloonInterior. Probe: tools/capture/jip-probes/itr230.steps.json (PR #5742).
- [design] Use fixed defaults of 0.30 seconds between two sampled presses of
  the same key, 0.50 seconds to begin a hold, and 0.25 seconds between repeats,
  measured by script input frame time. A double tap requires a sampled release
  and consumes the pair. Hold callbacks get (iKeyCode, fElapsedSeconds).
  Release stops repeats and re-arms the threshold. A late frame reports once
  with actual elapsed time and skips missed deadlines. Tracking drops its
  history when neither event is registered at a sample.

**Engine follow-ups**: the aim zoom switch, the camera angle override and the whole
dialogue camera (NVForever's dialogue view has no ITR camera yet), eye meshes, contact
events.

### VATS playback events

Sources: [Nexus Mods #96922](https://www.nexusmods.com/newvegas/mods/96922),
[ITR:OnVATSEnter](https://geckwiki.com/index.php?title=ITR:OnVATSEnter), and
[ITR:OnVATSLeave](https://geckwiki.com/index.php?title=ITR:OnVATSLeave).
No itr-nvse.dll or C++ source code was consulted for these events.

- [hypothesis] Emit Enter once on committed firing playback with the first queued
  target reference, or reference zero when unavailable. Opening targeting and
  cancelling before playback emit neither event.
- [documented] The [Nexus Mods #96922 v1.0.7 changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
  lists “Added ITR:OnVATSEnter (req. by Roy)” and “Added ITR:OnVATSLeave (req. by Roy)”.
  The [GECK Wiki](https://geckwiki.com/index.php?title=ITR:OnVATSLeave) documents the
  single integer kill-count argument, denoted `(iKillCount)` here. Its examples use `iKills`.
- [observed, operator report] `tools/capture/jip-probes/itr230.steps.json` (#5722), 2026-12-04, Fallout: New Vegas 1.4.0.525 (`0x040020D0`), xNVSE 6.4.9 (`0x06040090`), ITR NVSE 2.3.0 (`20300`):
  SetEventHandler returned 1.0 for both events. The registration check did not
  measure the payload.
- [design] Emit Leave once when firing playback ends, including interruptions.
  Send the player's kill count minus the baseline captured at firing start,
  as a nonnegative integer. A missing baseline yields zero.
- [hypothesis] Use NVForever's firing state as the transition boundary and
  dispatch these as global events without an implicit calling reference.

### Actor landings

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] [Into the Rough - NVSE 2.3.0](https://www.nexusmods.com/newvegas/mods/96922)
  (introduced in ITR NVSE 1.0.0) provides `ITR:OnActorLanded`. It covers both
  jumps and falls, including landings without damage, for actors actively
  simulated. The arguments are:

  > 1. Ref: the actor that landed.
  > 2. Float: the total time in seconds the actor was airborne before landing.

  [GECK Wiki OnActorLanded](https://geckwiki.com/index.php?title=ITR%3AOnActorLanded)
- [design] Use physics ground contact for the player and simulated NPCs. Measure
  completed airborne physics steps up to contact. Entering swimming or being
  placed on the ground does not count. A placement in the air starts a fresh
  interval when identified by the fall tracker. Loading clears the airtime,
  independently of restoring the fall damage height. ResetFallTime can reset
  damage height while the event still reports the measured interval.
- [design] Report once before fall damage, with the actor as the calling
  reference. Reuse existing fall tracking and check for listeners before
  building event arguments.

## 4. Records (batch 1)

| Function | NVForever |
|---|---|
| GetCasinoBan `casino`, SetCasinoBan `casino banned` | banned when the player's earnings there reached the casino's max winnings; SetCasinoBan 1 sets the earnings to the max (making the entry) and the winnings level 4, 0 drops them to max − 1 where there is an entry, level 3 [documented]; 0 for a non-casino [observed: 0 for the five casinos (the save has no ban) and for an NPC] |
| ModChallenge `challenge amount` | forwards in steps of what the threshold takes, so one call crosses a recurring challenge's threshold more than once [documented: "Handles overflow"]; backwards lowers the progress, not below 0 and not undoing a completion [hypothesis] |
| GetWorldspaceOffsetScale, …X, …Y `worldspace` | WRLD ONAM's world map scale, cell X and Y offsets [documented: the pages; the fields: xEdit wbWorldMapOffset; observed: WastelandNV 1, 0, 0]; 0 for no worldspace |
| GetDialogueInfoFlags `info`, SetDialogueInfoFlags `info flags` | INFO DATA's two flag bytes, the second from bit 8 [documented: the flag table]; the setter writes all 16 bits for the session, read back by the getter (`Game::info_flags`) [observed: 4 and 0 on two greetings, 258 set and read back]; since SUP batch 2 the write is a dialogue edit (`crate::dialogue_edits`, ext-sup2.md §1): the dialogue's Say Once, Goodbye and Random rules read it, and it rides across a load |

### Casino, theft and witness events (#5706)

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] The GECK handler examples specify the argument order and types.
  - `{ref rCasino}` for ITR:OnCasinoBan (introduced in 1.0.6).
    [GECK OnCasinoBan](https://geckwiki.com/index.php?title=ITR%3AOnCasinoBan)
  - `{ref rThief, ref rTarget, ref rItem, ref rOwner, int iQty}` for
    ITR:OnSteal (introduced in 1.0.0).
    [GECK OnSteal](https://geckwiki.com/index.php?title=ITR%3AOnSteal)
  - `{ref rWitness, ref rPerpetrator, int iCrimeType, ref rVictim, int iDetection}`
    for ITR:OnWitnessed (introduced in 1.0.3). The page identifies the
    witness as the calling reference.
    [GECK OnWitnessed](https://geckwiki.com/index.php?title=ITR%3AOnWitnessed)

- [observed] On 2026-12-04, after a fresh `coc GSProspectorSaloonInterior`
  in Fallout: New Vegas 1.4.0.525 (`0x040020D0`), xNVSE 6.4.9
  (`0x06040090`), and `itr-nvse` 20300 (2.3.0), `SetEventHandler`
  returned 1.0 for `ITR:OnCasinoBan`, `ITR:OnSteal` and `ITR:OnWitnessed`.
  PR #5742 contains the corresponding `itr230.register.ITR:*` steps in
  `tools/capture/jip-probes/itr230.steps.json`. Callback timing and argument
  values remain unprobed.

- [hypothesis] Queue the casino form when a round or one of the two winnings
  setters makes the level enter 4 at a positive limit. The ITR tick dispatches
  it while the ban still holds, with no calling reference. Crossings for the same
  casino coalesce before a tick. The No Casino Bans tweak, unbanning before
  dispatch, and restoring a saved ban suppress the event.
- [documented] “Fires for both player thefts and NPC thefts (including pickpocketing).”
  [GECK OnSteal](https://geckwiki.com/index.php?title=ITR%3AOnSteal)
- [design] Committed loose pickups, container transfers and successful
  pickpockets report with the player as calling reference. Direct and scripted
  activation pass the confirmed item and count to the reporter, even when
  Quick Use or a script consumes the last copy. Each confirmed scripted pickup
  reports in order, including repeated pickups of the same reference. A direct
  pickup reports once even when the same activation also appears in script events.
  Physics grabs keep their alarm path and do not emit OnSteal. Loose pickups
  and containers without a world reference use target zero. A resolved
  container or pickpocket victim supplies its reference. An unknown owner
  uses zero. Zero or negative quantities and unowned or player-owned pickups
  emit nothing. NPC inventory actions have no new theft reporting.
- [hypothesis] The player is the perpetrator. Type values are theft 0,
  pickpocket 1, trespass or owned lock 2, assault 3 and murder 4.
- [design] Capture each witness's cached detection value before callbacks,
  truncating to an integer and using zero for an absent pair. Grabs and
  SendStealingAlarm report crime and karma independently of the transfer event.
  A SendStealingAlarm call during witness dispatch skips repeat accounting.
- [documented] The Nexus v2.0.0 changelog states “Changed ITR:OnWitnessed trespass alarms to fire max once per witness per 3 seconds”.
  [Nexus #96922](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
- [hypothesis] Use the existing witnesses snapshot, including non-hostile
  witnesses. Theft and owned locks use the ownership form as victim. A caught
  pickpocket uses the victim actor. Qualifying trespass alarms use the ownership
  form and can notify a witness who is already hostile. Assault includes the attacked actor
  and murder excludes the killed actor. Cannibalism uses the assault type.
  Scripted alarms with no detection and theft with alarms disabled emit no
  witness event. No witness means no dispatch.
- [design] Each hook checks for a listener before building event arguments.

## 5. The radio (batch 1)

| Function | NVForever |
|---|---|
| IsRadioPlaying, GetPlayingRadioTrack, GetPlayingRadioTrackFileName, GetPlayingRadioText | what plays: a station's line from its start to its end (`Game::radio_line_begins`/`_ends`), or what the engine reports (`Game::set_radio_playing`); the track is the line's info (or a song's sound), the text the info's first response, "" for a song [documented]. The engine does not report songs and file names yet: follow-up |
| ChangeRadioTrack | a skip for the engine; 0 with nothing playing [documented] |
| PlayRadioFile `path`, QueueRadioTrack `path`, ClearRadioQueue, GetRadioQueueSize, SetRadioQueueLoop `on` | the injected queue: relative .wav/.ogg paths [documented] and .mp3 [observed: QueueRadioTrack "nvf\a.mp3" returns 1, against the page], an absolute path refused [observed], 8 tracks; PlayRadioFile puts its file first (the last dropped when full) and needs the Pip-Boy radio on a station; ClearRadioQueue returns how many it took off [documented; observed: 2]. Playing the queue is the engine's: follow-up |

### Kill camera events

Sources: [Nexus Mods #96922](https://www.nexusmods.com/newvegas/mods/96922),
[ITR:OnKillCamStart](https://geckwiki.com/index.php?title=ITR:OnKillCamStart),
and [ITR:OnKillCamEnd](https://geckwiki.com/index.php?title=ITR:OnKillCamEnd).
No itr-nvse.dll or C++ source code was consulted for these events.

- [documented] The [Nexus Mods #96922 v1.0.7 changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
  lists “Added ITR:OnKillCamStart (req. by Roy)” and “Added ITR:OnKillCamEnd (req. by Roy)”.
- [observed, operator report] `tools/capture/jip-probes/itr230.steps.json`, 2026-12-04, Fallout: New Vegas 1.4.0.525 (`0x040020D0`), xNVSE 6.4.9 (`0x06040090`), ITR NVSE 2.3.0 (`20300`):
  SetEventHandler returned 1.0 for each event. The registration check did not
  measure the payload.
- [documented] The Start page lists “the actor passed to StartKillcamForActor” and
  describes a start only when the kill camera actually begins.
- [hypothesis] In NVForever, begin at the first playing kill-camera shot and end
  when that sequence clears, including early exits after it has begun. Declined
  and disabled requests, unplayable sequences, and ordinary attack cameras emit
  neither event.
- [design] Start carries the playback target reference. End has an empty
  payload. Both events are global, without an implicit calling reference.

### Radio track changes

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] ITR NVSE 2.1.0 introduced `ITR:OnRadioTrackChange`. It dispatches
  `(string path, int injected)` for Pip-Boy and world radios.
  [GECK Wiki OnRadioTrackChange](https://geckwiki.com/index.php?title=ITR%3AOnRadioTrackChange)
  quotes the dispatched arguments as:

  > 1. String: the track's file path.
  > 2. Int: 1 if the track was injected by itr-nvse, otherwise 0.
- [design] Compare decoded audible tracks after tuning and audio selection.
  Prefer the Pip-Boy programme, then the table radio, then the audible
  receiver with the lowest reference ID. Muting the Radio category silences
  every receiver. A stable station, form, path and injected flag emits no
  repeat event. When the last active track stops, report an empty path and 0.
  Loading a save resets the comparison.
- [design] The game and audio bridge carries the injected flag. Playback of
  files queued by PlayRadioFile or QueueRadioTrack remains pending. The
  event requires a playback report.

## 6. UI and items (batch 1)

| Function | NVForever |
|---|---|
| WatchTileValue `tile trait`, UnwatchTileValue `id` | a positive id (the same for a trait already watched; 0 when 48 are watched) [documented]; a trait that is not there is watched too while its menu is [observed: HUDMainMenu `_nvfnone` returns an id, against the page's 0], 0 without the menu [hypothesis]; UnwatchTileValue 1, then 0 [observed]; each frame a changed value fires ITR:OnTileValueChange (numbers) or ITR:OnTileStrValueChange (text); a watch whose trait is gone (its menu closed) is dropped [documented]; the events' parameters (id, path, value) [hypothesis: no page] |
| SetUIAlphaMap `tile texture`, SetUITexOffset `tile x y` | kept by tile (its id: an unloaded or replaced tile drops them) for the tile renderer; the offsets wrapped into 0-1, image and radial tiles only [documented]; the mask's path relative to `Data\Textures\`, sampled at the base texture's coordinates, clamped, not moved by the offset, its alpha the mask [documented: SetUIAlphaMap]; 1 on success, 0 when the tile is not found or the texture fails to load [documented], a texture not in the data (loose or archived) being the failure the script side sees [hypothesis] (none while the host gives no archive answer [decision]); 0 for an offset that is not a finite number or an empty texture [decision]. Drawn by the engine's tile renderer since #1833 (menu-xml.md §9, `tiles/texmod.rs`) |
| GetItemModFlags, SetItemModFlags `[flags]` | on an inventory reference: the weapon's mod bits 1, 2, 4; the setter defaults to 1, 0 takes them off [documented]; as GetWeaponRefModFlags; the setter returns 1 when the item was changed, else 0 [hypothesis] |
| SetWeaponEmissiveColor `r g b mult`, ClearWeaponEmissiveColor | kept for the engine's first-person weapon materials (follow-up); 0 with no weapon in the player's hand [documented: "no first-person weapon node"; hypothesis: the weapon in hand stands for the node], or for a value that is not a finite number [decision]; Clear returns 0 when nothing was set [documented; observed] |

### Pre-pickup

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] ITR NVSE 1.0.11 introduced `ITR:OnPrePickUp`. It dispatches
  `(base_item, item_ref)` with the picking actor as the calling reference. Inventory
  stacks pass zero for `item_ref`. World pickups and container takes can be vetoed
  with `SetFunctionValue 0`.
  [GECK Wiki OnPrePickUp](https://geckwiki.com/index.php?title=ITR%3AOnPrePickUp)
  quotes the dispatched arguments as:

  > 1. Ref: the base item.
  > 2. Ref: the item reference, or 0 if no reference is available.
- [design] A later handler cannot undo the veto. Apply the guard to direct pickups,
  Quick Use, scripted world activation, and individual takes and Take All in both
  Quick Loot and the full container menu.
  A dropped weapon listed with a corpse keeps its world reference. Take All leaves
  vetoed stacks in place and continues with the other rows. After a callback runs,
  recheck dropped references before taking them from the menu. A pickup attempted
  inside a callback is refused.

### ITR weapon slot events

- [documented] The Nexus #96922 v2.1.0 changelog lists the event in “Added ITR:OnPreFastTravel, ITR:OnPreWeaponSwitch, …”.
  The GECK OnWeaponDrop example declares “begin Function {ref rActor, ref rWeapon}”.
  GECK places the callback before the equipped weapon is dropped. This review
  could not confirm a public OnPreWeaponSwitch parameter or return contract.
  [Nexus changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
  [GECK OnWeaponDrop](https://geckwiki.com/index.php?title=ITR:OnWeaponDrop)
  [GECK OnPreWeaponSwitch](https://geckwiki.com/index.php?title=ITR:OnPreWeaponSwitch)
- [observed, operator report] On 2026-12-04, SetEventHandler returned 1.0 for both OnPreWeaponSwitch and OnWeaponDrop on Fallout: New Vegas 1.4.0.525 (0x040020D0), xNVSE 6.4.9 (0x06040090), and itr-nvse 20300 after a fresh coc GSProspectorSaloonInterior. Probe: tools/capture/jip-probes/itr230.steps.json (PR #5742).
- [design] Report actor, old and new weapon base forms before an eligible
  equip or explicit unequip, using zero for an empty slot. Same-form selection,
  draw/holster, load/outfit reconstruction and refused equips stay silent.
  These are observer callbacks. Handler-driven changes still go through the
  normal item rules, and nested weapon callbacks are suppressed.
- [design] A drop of the held weapon is a drop callback. Dropping spare copies
  of the same base form does not emit. Combat drop attempts choose their
  physical path once, even when falling back to another inventory removal.

### ITR:OnCornerMessage (#9041)

itr-nvse.dll and plugin implementation source code were not consulted; the GECK Wiki and
Nexus pages could not be reached from the session that built this.

- [observed] ELMO 1.2.0 (Enhanced Loot Messages Objectives), `ln_ELMO.txt` as read from
  the Blue Moon test list (#9041): its only way to receive corner messages is
  `SetEventHandler "ITR:OnCornerMessage"`, whose handler takes
  `string text, int type, string icon, string sound, float seconds, int meta`; it moves
  the game's own `HUDMainMenu\Messages` off screen and shows the lines in its own boxes.
- [observed, operator report] The `itr230` capture set registers a counting handler,
  runs `MessageEx "ITR probe"`, waits one frame and reads the count
  (`itr230.counter.OnCornerMessage`), and `SetEventHandler "ITR:OnCornerMessage"`
  returned 1.0 in the 2026-12-04 run. The count's value is not recorded here.
- [design] Every corner message queued reaches the handlers once, in queue order: the
  ones `fnv-game` queues (MessageEx, ShowMessage of a message without buttons, the
  engine's own lines) and the ones `nvf-play`'s systems push straight into the corner (a
  challenge, a critical hit, a note, a co-op line), the same set ShowOff's
  `SetShowOffOnCornerMessageEventHandler` hears (ext-showoff.md). A line the corner
  leaves out (the same as the last, or more than 64 waiting) is not sent.
  MessageExAlt's is not sent, as for ShowOff [design]; the original sends it to both
  [observed: captures o48a and o49e, 2026-12-20/22].
- [observed: o48a, o49e] In the original the handlers run in the frame the message is
  queued. A quest's added and failed notices are not sent; a completion sends only the
  challenge line it brings. The arguments: type 0 and meta 0 every time, seconds 2
  (MessageExAlt: its own), `""` for no icon or sound, and an item's notice passes its icon
  path and a sound (15 characters). Observer check 9041-itr-corner-message-arguments.
- [hypothesis] The arguments: the text; the type 0; the icon path as the message gives it
  (`""` for none, not ShowOff's `"<void>"`); the sound path `""` (NVForever's corner
  messages carry none); the seconds it shows; the meta value 0. No page on hand gives
  what the type and the meta value mean (observer check
  9041-itr-corner-message-arguments).
- [hypothesis] Dispatched on the frame after the message is queued, as ShowOff's, with no
  calling reference; a load drops the messages not yet sent (ITR's state is the session's).

## 7. The dialogue menu, speech, gestures (batch 2)

| Function | NVForever |
|---|---|
| SetDialogueTopicHidden `topicOrInfo flag`, SetDialogueTopicOrder `topicOrInfo order`, ClearDialogueTopicOverrides | rules on the next list built (`Game::build_choices` → `Game::itr_menu`): hidden topics and lines dropped; ordered entries first by their order, the rest after, ties as they were; at most 32 of each; Clear returns how many it removed [documented; observed: 4, then 0]. Any form is taken, not only topics and lines [observed: a reference returns 1 and is counted] A rule on an info wins over one on its topic [hypothesis] |
| AddDialogueTopicEntry `prompt id`, SetDialogueTopicEntryAlpha `index alpha` | each list build drops the last list's entries and alphas and fires ITR:OnDialogueMenuBuild (the speaker [hypothesis: no event page]), where scripts add them: ids 0-16777215, 16 entries, only while the menu is open or being built [documented; observed: 0 with the menu closed]. The engine's menu shows them as rows after the list's own choices, in the order added (`Game::itr_topic_entries`), and calls `Game::itr_topic_selected(id)` when one is chosen: ITR:OnDialogueTopicSelected with the speaker and id [documented]; the list stays as it was, the row selected, until a handler acts [hypothesis: where the rows stand and what follows the choice; observer check 9197-itr-script-dialogue-entries, #9197] |
| GetDisplayedDialogueInfos | the lines of the entries shown; no array (0) with the menu closed [documented; observed] |
| ForceSay `topic [target]` | the topic's first line (`GameData::topics`' order), whatever its conditions, said as Say or SayTo; 0 for an actor not present [documented] |
| IsSaying `topicOrInfo` | the line the actor says (Say, SayTo, or its line in the conversation with the player) is of the topic or is the line [documented] |
| Gesture `type amplitude duration [speed]` | nod, shake or tilt in any case, speed 0.4 when 0 or left out, one per actor, 32 actors [documented; observed: "wave" 0, "Nod" 1]; kept for the engine's head bone (`Itr2State::gestures`): follow-up |

### GetCurrentDialogue (#5696)

The [Nexus Mods #96922](https://www.nexusmods.com/newvegas/mods/96922) changelog for version 2.2.2 says
“add GetCurrentDialogue command”. See the [GECK ITR function index](https://geckwiki.com/index.php?title=Category:Functions_(itr-nvse)).
Neither `itr-nvse.dll` nor any C++ source code was consulted for this change.

- [observed] The earlier array probe did not compile and did not establish
  a return type. See ext-unlisted-rest.md.
- [observed] On 2026-12-04, the run catalogued in
  [itr230.steps.json](../../tools/capture/jip-probes/itr230.steps.json)
  used FNV 1.4.0.525, xNVSE 6.4.9 and ITR NVSE 20300/2.3.0 after fresh
  coc to GSProspectorSaloonInterior and Goodsprings. GetCommandOpcode
  returned 16610 (0x40E2). A missing or null calling reference failed in
  xNVSE. PlayerREF and Trudy returned a String and empty text outside
  dialogue. A Goodsprings settler also returned empty text after Say HELLO.
- [design] Return the active response's text in the player conversation only
  for its speaking actor. The response is already set before the Run
  Immediately result scripts. Another actor, a choice list, and ambient
  speech return an empty string. Missing and null callers raise the
  required-calling-reference runtime error [observed].

### ITR:OnDialogueText

- [documented] The GECK Wiki example takes five arguments: speaker, topic,
  INFO, subtitle text, and voice path. The Nexus #96922 v1.1.0 changelog says
  “Added the spoken line's duration in seconds to the ITR:OnDialogueText event (consumed by Floating Subtitles)”.
  [GECK Wiki](https://geckwiki.com/index.php?title=ITR:OnDialogueText)
  [Nexus changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
- [observed, operator report] On 2026-12-04, `SetEventHandler` returned 1.0 for OnDialogueText on Fallout: New Vegas 1.4.0.525 (0x040020D0), xNVSE 6.4.9 (0x06040090), and itr-nvse 20300 after a fresh coc GSProspectorSaloonInterior. Probe: `tools/capture/jip-probes/itr230.steps.json` (PR #5742).
- [design] Keep the five arguments from the GECK Wiki example. The
  v1.1.0 duration field is unimplemented. Pass the resolved Data-relative voice
  path, or an empty string without a dialogue voice. Publish each active
  response before dispatch so callbacks can read its emotion.
- [hypothesis] Dispatch once for each response that starts, including greetings,
  chosen topics, and local world speech such as Say and SayTo. Skipped
  responses, co-op playback received from another peer, and radio playback
  do not dispatch. A talking activator using another actor's voice reports
  the speaking actor.

## 8. Combat (batch 2)

| Function | NVForever |
|---|---|
| FakeHit `[attacker] [damage] [weapon] [location] [flags] [skipOnHit]`, FakeHitEx `[attacker] [damage] [fatigue] [limb] [weapon] [location] [flags] [skipOnHit]` | the damage, else the weapon's base damage, else 1; dealt as a combat hit (`Game::hit`: difficulty, OnHit, OnHitWith, kill, challenges) or with skipOnHit the bare health damage (`Game::effect_health_damage`); FakeHitEx's fatigue damage and, on locations 1-6, limb damage [documented]. The location table (0 torso … 6 brain) maps to GetHitLocation's 0, 1, 3, 5, 7, 10, 13 and the limb conditions 26, 25, 27, 28, 29, 30, 31; limb damage is taken as condition points [hypothesis]. `flags` is not documented and not read; blood, decals and the crime alarm are the engine's (follow-up) |
| FakeImpact `weapon [material]` | kept for the engine's impact effects (follow-up); 1 for a weapon [hypothesis: the return] |
| ForceCombatTarget `[target]` | the actor starts combat with the target (`Game::start_combat`) and GetCombatTarget names it while the target lives (`Game::combat_target_of`); no target clears it [documented]. Kept for the session (a load clears it) [documented] |
| GetTargetDetectedLocation, …InitialLocation, …LastFullyVisibleLocation, …LastSeenLocation `target` | [x, y, z] of where the actor's awareness last measured the target; 0 with no data [documented: the arrays and the 0]. NVForever keeps one place per target, so the four read the same [hypothesis] |
| ForceReload | kept for the engine's reload (follow-up); 0 with no weapon in hand [hypothesis] |
| RefillAmmo `count` | that many rounds of the weapon's ammo (NAM0) added; the player's magazine topped up to the clip, not past the count; refused for the dead, no weapon, or a weapon with a regeneration rate [documented] |
| UseAidItem `item` | `Game::consume`: one removed, its effects applied; 0 without it or for a non-ALCH [documented; observed: 0 for a weapon] |
| ResurrectActorEx `[flags]`, ResurrectAll | ResurrectActor in place (not the animated stand-up [hypothesis]); bit 0 rolls the base's inventory again (`World::reset_inventory`) [documented]; ResurrectAll every dead actor in the loaded cells around the player (its "high process") and returns how many [documented] |
| Ragdoll `[limb] [x y z] [spin] [duration] [flags]`, RagdollLimb `limb [x y z]` | kept for the engine's physics (follow-up); 1 on an actor [hypothesis]. Ragdoll's page in the export is the ragdoll form's, so its arguments are the catalogue's |
| IsRigidBodyAtRest `[node] [recursive]` | 0 for an actor, which has a character controller and no rigid body [observed: the player; hypothesis for other actors]; 1 for another reference: the engine does not report its bodies to the game [hypothesis; follow-up] |
| CreateDetectionSoundAt `x y z level`, CreateAnonymousDetectionSoundAt `x y z level radius [flags] [topic]` | a detection event at the point (`Game::queue_detection_event`), the calling actor's or no one's, the level in place of the action sound as CreateDetectionEvent's [hypothesis: the scale]; radius, flags and topic are not read (a radius ≤ 0 refuses) |

### ITR:OnPreHitDamage (#5776)

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] ITR NVSE 2.2.0 updated the event to “report final damage only for applied hits”.
  [Nexus Mods changelog](https://www.nexusmods.com/newvegas/mods/96922)
- [documented] The GECK Wiki specifies the argument order
  (target, attacker, weapon, damage, hit_location). It describes scaling
  health, limb, and fatigue damage.
  [GECK Wiki](https://geckwiki.com/index.php?title=ITR%3AOnPreHitDamage)
- [design] Combat hits send the target, attacker, weapon, difficulty-scaled
  health damage at float precision, and integer hit location. An absent attacker
  or weapon is sent as a null reference. Damage is reported before the health
  floor limits subtraction. Each finite explicit numeric return multiplies health
  damage. Zero or a negative multiplier cancels that health subtraction.
  Omitted and non-finite values leave it unchanged. Limb and fatigue damage
  use their existing paths. The health-only scaling behavior awaits a runtime probe.
- [design] DamageActorValue, effect damage, and anonymous unlocated hazards
  such as falls and drowning stay silent. A nested hit during the callback
  applies ordinary damage without dispatching this event again.

### ITR:OnPreStartCombat (#5775)

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] The Nexus #96922 changelog adds `ITR:OnPreStartCombat` in v2.2.0
  with the other cancellable `ITR:OnPre*` events: `SetFunctionValue 0` vetoes the
  action; a nonzero value or no handler lets it proceed.
  [Nexus changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
- [hypothesis] No public parameter page was found. The arguments are (actor, target),
  the actor also the calling reference, as issue #5775 states; the event filters
  match them in that order.
- [hypothesis] A zero return is sticky, as the OnPreFastTravel page documents for its
  own veto: a later handler cannot allow the start again.
- [design] `Game::begin_combat` asks before it records the order, so every entry that
  goes through it is covered: the script's StartCombat (after its faction and space
  checks), ForceCombatTarget (a veto returns 0 and forces no target), AI packages'
  attack orders, ambushes and the engine's `Game::start_combat` callers. An actor that
  cannot fight is refused first and asks no one.
- [design] Not asked while the actor already fights that target (an AI package
  repeats its attack order every tick), nor for a start a handler itself causes,
  which goes ahead unasked. With no handler the check allocates nothing.
- [design] Combat that grows out of detection (an actor that sees a hostile settles
  into Combat on its own, `Game::settle_awareness`) is not asked yet: vetoing it
  needs the awareness state held back each round. Follow-up.

### ITR health loss and death

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] “A numeric value returned with SetFunctionValue multiplies the change.”
  [OnPreHealthDamage](https://geckwiki.com/index.php?title=ITR:OnPreHealthDamage)
- [documented] “Gibbing, dismemberment, explosions, and VATS finishing moves cannot be vetoed by this event.”
  [OnPreDeath](https://geckwiki.com/index.php?title=ITR:OnPreDeath)
- [documented] The v2.1.0 event list includes “ITR:OnPreDeath, ITR:OnPreHitDamage and ITR:OnPreHealthDamage events”.
  [Nexus changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
- Probe reference: `tools/capture/jip-probes/itr230.steps.json` (#5742).
- [design] Positive damage magnitude from combat, damaging effects or DamageAV
  is offered before the health write. All handlers see the original signed delta.
  Their finite nonnegative multipliers apply before the existing health floor.
  Recursive health damage applies without a nested ITR event.
- [design] Pre-death runs for a living nonessential actor before recording death.
  Nested attempts on that actor are ignored during delivery. A veto keeps an
  NPC alive and puts it in the essential-down state. In the engine, a vetoed
  scripted kill with a limb argument waits for the dismemberment pass. The
  pass can override the veto only by committing the requested limb loss from
  the actor's current posed BPTD. If the part is unavailable, the veto holds.
  Player death, fatal explosions, and VATS playback hits are observer-only.
  Other combat dismemberment and finisher exceptions remain unmodeled.

### Actor cover queries (#5724)

No plugin DLL or C++ source code was consulted.

- [observed] In GSProspectorSaloonInterior on 2026-12-04 (FNV 1.4.0.525,
  xNVSE 6.4.9, ITR NVSE 20300/2.3.0), GetCommandOpcode returned 0x40DC
  (16604) for GetActorCoverState and 0x40DD (16605) for GetActorCoverInfo.
  The session's `nvse.log` identified their registration calls as
  RegisterCommand and RegTypedCommand, respectively. #5722's
  [itr230.steps.json](../../tools/capture/jip-probes/itr230.steps.json)
  records both opcode queries and returns the full five-key StringMap
  for PlayerREF and Trudy via SetFunctionValue.
- [observed] Both reference-called getters reported state -1 for PlayerREF
  and Trudy (00104E85). GetActorCoverInfo returned a StringMap with numeric
  hasCover and hasProcedure (both 0), numeric state, a reference-valued
  navmesh (0010A1DA for both), and a numeric triangle (42 for the player,
  107 for Trudy).
- [design] Resolve position against winning enabled NAVM triangles in the
  actor's loaded cell. If the NAVM DATA cell is zero or cannot resolve to a
  CELL record, use the containing cell subgroup as the navigation loader does.
  Pick the containing triangle with the nearest surface
  within 64 game units vertically and use its zero-based record index.
  With no matching triangle, return a null navmesh and triangle -1.
- [design] NVForever does not keep an ITR-compatible cover procedure state.
  Report no cover and no procedure with state -1. A missing or non-actor
  caller returns state -1 and an empty StringMap.

## 9. Paths, navmeshes, ground, doors, references (batch 2)

The navmeshes live in the engine (`nvforever` `nav.rs`), so the game asks through a
lender (`crate::nav_ask`, built as `crate::ray`'s ray caster): the engine lends an answerer
for a script tick; without one (headless, and until the engine lends it: follow-up) there
is no path, no navmesh and no cover.

| Function | NVForever |
|---|---|
| CanPathToRef, GetPathDistanceToRef, GetPathNodeCount, GetPathToRef, GetNthPathNode `target [index]`; GetPathLength `target [source]` | the path from the calling reference (GetPathLength: the source actor, else the calling one) to the target: 1/0; its length along the points, -1 without one; its point count (0 without); its points as [x, y, z] arrays; the n-th point (0 without) [documented] |
| IsPointOnNavmesh `x y z [anchor]` | the anchor, the player when none [documented] |
| GetCoverPointsInRadius `x y z radius` | [x, y, z, flags] each, at most 128; 0 for a radius outside (0, 8192] [documented] |
| GetBestCoverFromThreat `threat search radius [max]` | the cover points near the search point that a cast from the threat to the point's chest (48 units up) cannot reach, nearest first, [x, y, z, flags, distance], max 8 by default, 1-32 [documented; hypothesis: the chest height] |
| GetDistanceToGround, GetDistanceToTerrain | posZ − the first hit of a cast down (`crate::ray`, World then Terrain; Terrain only for the terrain), signed; GetDistanceToTerrain 0 indoors [documented]. The cast starts 64 units above the reference [hypothesis: "an internal start value"] |
| MoveToGround, MoveToTerrain `[distance]` | onto it, or down by the distance but not through it, through SetPos Z; 0 when there is nothing below [documented] |
| GetRefExteriorDoor `[ref]` | the reference outdoors; else the fewest-doors way out through the load doors (enabled, teleporting), and the outside door of the last one [documented; observed: the player in GSGasStation gives GSGasStationDoorRef 00109040, Doc Mitchell in his house 00103E69] |
| GetRefNextTeleportDoor `[ref] [refresh]` | the first load door on the fewest-doors way from the player's cell to the reference's, a worldspace's cells one place (`Game::door_route` takes every load door of the worldspace outdoors); 0 when already there or no way [observed: from GSGasStation to Doc Mitchell gives the gas station's door 0010903F; hypothesis: the fewest doors stands for the shortest path] |
| GetRefsSortedByDistance `max [type] [depth] [taken] [heading] [count] [base]` | the references (the player left out) of the cells around the player's within `max` (3D), nearest first: type 0 any, 200 actors, 201 items, else a form type; depth -1 five cells, exteriors only; heading in degrees off the player's facing [hypothesis: the angle's measure]; count the most; base a base form [documented] |

### ITR weather changes

- [documented] The [Nexus Mods #96922 v2.0.0 changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
  says “Added ITR:OnWeatherChange event (FinalCatalyst)”. The public changelog
  confirms the event name. This review could not verify an upstream payload
  description on the [GECK Wiki event page](https://geckwiki.com/index.php?title=ITR:OnWeatherChange).
- [observed, operator report] On 2026-12-04, SetEventHandler returned 1.0
  after a fresh `coc GSProspectorSaloonInterior` in Fallout: New Vegas
  1.4.0.525 (0x040020D0), xNVSE 6.4.9 (0x06040090), and itr-nvse 20300.
  See `tools/capture/jip-probes/itr230.steps.json` (PR #5742).
- [design] Send the previous and new weather forms when the sky confirms a
  transition, whether from a script request or the world. The first sky report
  establishes the event baseline whether it matches or differs from the default weather.
  Absent forms, unchanged forms, and fade or rain flag updates alone do not
  emit. Queue observed transitions only with a
  listener and deliver them at the next game tick with the live world.

## 10. Perks (batch 2)

| Function | NVForever |
|---|---|
| GetPerkEligibility `perk [delta] [flags]` | the string map perk, name, ownedRank, nextRank, maxRank, eligible, status, blockers, indeterminate [documented]. Status: owned_max (every rank owned, without flag 8), blocked (a failed requirement, or a data gate: a trait, hidden, not playable or least level 0 without its flag 4, 1, 2, 16), unknown, takeable [documented: the names; observed: Toughness and Action Boy blocked by level, Wild Wasteland (a trait) blocked, its one blocker of kind Trait]. The page's "scripted" is never given: no probe showed when the plugin gives it [decision] |
| GetPerkBlockers `perk [delta] [flags]` | the blockers: kind, function, comparison, currentValue, requiredValue, missingValue (≥: required − current; >: one more), argForm, argValue, text [documented; hypothesis: the text "Guns >= 45, have 30" and the missing value of >] |
| GetEligiblePerks `[delta] [flags]` | the eligibility maps of the takeable perks, by least level then name [hypothesis: the order] |
| GetPerkConditions `perk [flags]` | the perk data gates (Level with GetLevel, or NonLevelUp; Trait, Hidden, NonPlayable), the top-level requirements and the entry points' filters, with source, perk, rank, entryPoint, entryFunction, tabIndex, rawFunctionId, commandOpcode, function, runOn (xEdit's order), comparison, comparisonValue (a global's value), isOr, usesGlobalComparison, kind, argForm, argValue [documented] |
| GetPerksForForm `form [delta] [flags]` | the perks, in FormID order, with an entry point (any) whose filter names the form: a condition tab made only of GetIsID, IsInList, IsWeaponInList, GetWeaponAnimType and IsWeaponSkillType, checked against the form ("filter"; with several tabs one such tab suffices, "contextual" with flag 32), unknown one-tab filters with flags 64 and 128 [documented]; entry points without conditions are not listed, nor tabs that mix in other functions; traits are listed [observed: itr probes, the 10mm pistol gives Gunslinger (GetWeaponAnimType 4), Fast Shot and Trigger Discipline (Guns, traits, blocked), Run 'n Gun, Hand Loader, The Professional (a weapon list on its second tab); not Toughness, Quick Draw or Robotics Expert; the page counts the broad ones]. Status owned_active, takeable, future (only what the player raises holds it back: the level and actor values), blocked, contextual, unknown [documented: the names; hypothesis: the rules, "future" fitted to Run 'n Gun, Hand Loader and The Professional, which have skill requirements and read "future"] |

The requirement functions ITR evaluates itself are GetActorValue, GetBaseActorValue,
GetPermanentActorValue, GetLevel, HasPerk and GetItemCount [documented]; with a delta array
another function is indeterminate, without one the game's own condition answers it
[documented]. Requirements are combined with their OR flags as conditions are
(`cond::combine`); when they fail, each failed condition is a blocker [hypothesis].

### GetEligiblePerksEx (#5697)

The [Nexus Mods #96922](https://www.nexusmods.com/newvegas/mods/96922) changelog for version 2.1.3 says “Added GetEligiblePerksEx for
runtime-compiled scripts and flag 256 to include requirement-blocked level-up
perks”. See the [GECK ITR function index](https://geckwiki.com/index.php?title=Category:Functions_(itr-nvse)).
Neither `itr-nvse.dll` nor any C++ source code was consulted for this change.

- [observed] The 2026-12-04 probe catalogued in
  [itr230.steps.json](../../tools/capture/jip-probes/itr230.steps.json)
  used FNV 1.4.0.525, xNVSE 6.4.9, and ITR NVSE 20300/2.3.0 after fresh
  coc to GSProspectorSaloonInterior and Goodsprings. The opcode is 16608
  (0x40E0). The typed command accepts flags:int and optional
  overrideLevel:int. Zero arguments and an actor argument failed to
  compile. Callerless, player and Trudy calls evaluated the player.
- [observed] The packed array's StringMap rows have perk, name, status,
  eligible, ownedRank, nextRank, maxRank, blockers and indeterminate.
  Blocker StringMaps have argForm, argValue, comparison, currentValue,
  function, kind, missingValue, requiredValue and text. For the sampled
  Level blocker, text was “Level 1/6, missing 5” and argForm was null.
- [observed] Flags 0 returned five takeable playable, non-trait level-up
  perks at level 2. Bit 4 adds traits, bit 8 exposes owned/maxed perks, bit
  16 adds hidden/challenge perks, and bit 256 exposes requirement-blocked
  rows. A positive overrideLevel overrides DATA.min_level. GetLevel CTDAs
  use the actual player level.
- [design] Flag 256 admits requirement-blocked rows that pass the metadata
  filters and still have a rank available. The raw FNV count was 117 for
  `GetEligiblePerksEx 256` and 120 for both `GetEligiblePerksEx 256 1` and
  `GetEligiblePerksEx 256 2`. The three extra FormIDs and their admission
  rule are undetermined. Reproducing that count delta with a positive
  override remains a follow-up.
- [design] Reuse level-up ordering and CTDA reporting, including non-Level
  blocker kinds and indeterminate conditions. Treat hidden or non-trait
  level-zero records as challenge candidates, and keep co-op perks
  restricted to co-op. Unprobed bits have no effect. Label maxed entries
  “maxed”, set eligible to 0, and clamp nextRank to maxRank. Missing or
  unreadable requirements follow the existing eligibility evaluator.

### ITR:OnEntryPoint (#5705)

Neither `itr-nvse.dll` nor any C++ source code was consulted for this change.

- [documented] The public description lists “ref perk, int entryPointID,
  ref actor, ref filterForm”. The GECK page says the filter can be
  “0 when the entry point has no filter” and dates the event to 1.0.0.
  [Nexus Mods #96922](https://www.nexusmods.com/newvegas/mods/96922?tab=description)
  · [GECK OnEntryPoint](https://geckwiki.com/index.php?title=ITR%3AOnEntryPoint)

- [observed] On 2026-12-04, after a fresh `coc GSProspectorSaloonInterior`
  in Fallout: New Vegas 1.4.0.525 (`0x040020D0`), xNVSE 6.4.9
  (`0x06040090`), and `itr-nvse` 20300 (2.3.0),
  `SetEventHandler "ITR:OnEntryPoint"` returned 1.0. PR #5742 contains
  the `itr230.register.ITR:OnEntryPoint` step in
  `tools/capture/jip-probes/itr230.steps.json`.
  Callback timing, arguments and Jury Rigging dispatch remain unprobed.

- [design] Dispatch once per matching, condition-passing entry in evaluation
  order, after selection and before the caller uses the result. Unowned ranks,
  failed conditions and ownership-only checks emit no notification. Activate
  choices report each eligible choice when evaluated.
- [design] Use the first supplied nonzero argument-tab form as the filter,
  with the activation target as the filter for activate choices. The actor is
  the calling reference and the owner-condition target is separate.
- [design] Leave the current selection intact if a callback edits perks. A
  nested entry-point evaluation while one of these callbacks is running
  evaluates normally and suppresses the nested notification. Build event
  arguments only when a handler is registered.

- [design] The shared Pip-Boy repair-list query reports its first matching
  owned Has Jury Rigging perk on the next game tick, with the item being
  repaired as the filter. It uses the same listener and recursion checks
  as other entry points, and the existing admission rule remains in effect.

## 11. Recipes, containers, references, menus (batch 2)

| Function | NVForever |
|---|---|
| GetAvailableRecipes `[category]` | the recipes whose conditions pass for the player and whose skill and ingredients the player has (`crafting::missing`); a recipe category filters, another form does not [documented] |
| GetVisibleContainerInventoryCount | how many kinds of item the container holds; NVForever rolls a container's leveled lists when it fills it, so what it holds is what it shows [hypothesis] |
| Duplicate `[count]` | no page: that many copies of the calling reference's base placed at it (PlaceAtMe), the last returned [hypothesis: the name and the catalogue's Ref result] |
| SetRaceAlt `race` | that NPC reference alone takes the race (`Game::actor_race` reads it first), its look rebuilt; not saved [documented]. NVForever keeps the race per reference instead of cloning the base [design: the same result for every reader] |
| ShowBarterMenuBlacklist, ShowBarterMenuWhitelist `list [flag]` | the barter menu with the merchant, the list's items barred from (or alone allowed for) sale in `Itr2State::barter_filter` for the engine's menu (follow-up); the flag as ShowBarterMenu's discount [hypothesis] |
| StartNewGame | `Itr2State::start_new_game` for the engine (follow-up) [documented] |
| CenterOnCellAlt `cell` (COCA) | CenterOnCell; 0 when the cell is not found [hypothesis]; the main menu's new session is the engine's |
| ToggleAllPrimitives (TAP) | the switch for the engine's markers (follow-up); returns 0 as the console toggles [hypothesis] |

### Pre-travel confirmation

itr-nvse.dll and plugin implementation source code were not consulted.

- [documented] The argument list names “the player”, “the destination marker”
  and “the destination worldspace, or 0 for an interior destination.” The
  veto is sticky: “later handlers cannot allow that travel.”
  [GECK Wiki OnPreFastTravel](https://geckwiki.com/index.php?title=ITR%3AOnPreFastTravel)
- [design] The live engine gates confirmed Pip-Boy world-map trips before
  emitting the approved travel request. The headless fast-travel entry point
  uses the same veto dispatch. Nested travel attempts are refused.
- [hypothesis] The wiki's handler example alone includes fDistance. It
  receives the horizontal distance in game units computed for the trip.

### Console lifecycle events

Sources: [Nexus Mods #96922](https://www.nexusmods.com/newvegas/mods/96922),
[ITR:OnConsoleOpen](https://geckwiki.com/index.php?title=ITR:OnConsoleOpen),
[ITR:OnConsoleClose](https://geckwiki.com/index.php?title=ITR:OnConsoleClose),
and [ITR:OnConsoleCommand](https://geckwiki.com/index.php?title=ITR:OnConsoleCommand).
No itr-nvse.dll or C++ source code was consulted for these events.

- [documented] The [Nexus Mods #96922 changelog, v1.1.0](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
  lists the command event as running “whenever a user enters a given console command.”
- [observed, operator report] `tools/capture/jip-probes/itr230.steps.json`, 2026-12-04, Fallout: New Vegas 1.4.0.525 (`0x040020D0`), xNVSE 6.4.9 (`0x06040090`), ITR NVSE 2.3.0 (`20300`), in GSProspectorSaloonInterior:
  registration returned 1.0 for Open, Close, and Command. Programmatic
  RunScriptLine/ConsoleStep executions produced zero Command callbacks.
  [PR #5742](https://github.com/LootJunkieAzza/NVForever/pull/5742/files) includes the [registration steps](https://github.com/LootJunkieAzza/NVForever/blob/a175c2456/tools/capture/jip-probes/itr230.steps.json#L711-L726) and [programmatic counter steps](https://github.com/LootJunkieAzza/NVForever/blob/a175c2456/tools/capture/jip-probes/itr230.steps.json#L649-L670).
- [hypothesis] Open and Close have no arguments and follow the overlay's
  actual visibility edges, including closure caused by a state change.
- [hypothesis] Deliver Command before each submitted console statement runs,
  including overlay commands, the batch invocation and the statements loaded
  from that batch. Preserve the submitted statement text after the existing
  console trimming and splitting. Empty statements emit nothing. A submitted
  command can still fail after dispatch.
- [design] Wait for each queued script-frame command and its reply before starting
  the next console statement. A mixed batch's overlay callbacks see script
  commands that ran on earlier lines.
- [design] Calling `set_console_open(false)` when a statement closes the console
  (for example `ConsoleRequest::CloseMenus` or opening lockpick) clears any
  remaining queued statements in `Console::runs` so trailing commands from that
  line do not keep executing after the console has closed.
- [hypothesis] Send the ASCII-lowercase command word with a calling-reference
  prefix removed, the full statement, and the explicit reference, selected
  reference when unprefixed, or reference zero when unavailable. A dotted
  overlay command name remains whole. All three events are global, without
  an implicit calling reference.

## 12. Follow-ups for the engine

The navmesh answerer (`nav_ask::with_nav` around the script tick, as `ray::with_caster`),
the radio's songs and file names (`Game::set_radio_playing`) and the injected queue,
the dialogue camera and camera angle, the custom dialogue entries and their alphas, the
barter filter, gestures, ragdolls, impacts, reloads, eye meshes, the weapon emissive
colour, the new-game request and the primitives switch: each is kept on `Game::other.itr` / `itr2` for the engine to read.
The UI alpha maps and texture offsets are drawn by the tile renderer (#1833). The combat
AI's weapon search and switch (`ItrKept`) waits on that system; the dialogue's
own rules read SetDialogueInfoFlags since SUP batch 2 (ext-sup2.md §1).

## 13. Probes and the lab (2026-11-01)

Set `itr` of `tools/capture/jip_probes.py`, 93 steps: read-only rows first, then writing
steps that each save and put back what they change in the same step (fall damage is
cleared, a setting ITR keeps "in static memory"), then one row per index of
GetPerkBlockers and GetPerksForForm (loops and if blocks did not compile in the game's
runtime compiler here, and a `while` join hung the game once). Run five times in the
original from the owner's save `nvftest` (`C:\fnv-private\scratch\locked_capture.py`);
the golden of the fifth run is private (`goldens/jip/itr.json`, 92 rows, 1 error row).
Lab `L5.ext.itr`: 91 of 92 rows match, one extra row. Its candidate starts in GSGasStation (0x00109038), where the save stands
[observed: GetRefExteriorDoor on the player].

The first run differed in 13 rows (two were the Sunny hair rows, whose NPC argument erred in
the game; the probe now calls on the reference). NVForever now follows the game in the
others (the rows above say how). What still differs, explained:

- `navmesh.player`: the game 1, NVForever 0. The lab's candidate is headless and has no
  navmesh answerer (`nav_ask`, §9); in a game run the engine's navmesh answers.
- `perkblockers.wildwasteland.kind.1`: an index past the end is a script error in the game
  (no row) and 0 in NVForever's VM (an extra row): the VM's array reads, not ITR.

## 14. Active magic effect events (#5698)

The [Nexus Mods #96922](https://www.nexusmods.com/newvegas/mods/96922) changelog for version 1.0.10 describes application as
commitment past the “resist/reflect/absorb gates” and identifies
“target, parent form, effect-item index, and caster”. See the [GECK ITR event index](https://geckwiki.com/index.php?title=Category:Event_Handlers_(itr-nvse)).
Neither `itr-nvse.dll` nor any C++ source code was consulted for this change.

- [observed] Original-game probe of 2026-12-04 in GSProspectorSaloonInterior
  (FNV 1.4.0.525, xNVSE 6.4.9, ITR NVSE 20300/2.3.0), catalogued in
  [itr230.steps.json](../../tools/capture/jip-probes/itr230.steps.json).
  Equipping Stimpak (00015169) fired OnEffectApplied four times with
  (00000014, 00015169, 0..3, 00000014). DispelAllSpells fired OnEffectRemoved
  twice with the same target, parent and caster, for timed slots 2 and 3.
- [design] Use the zero-based parent effect-list slot and the target as the
  calling reference. An unassigned caster is reference zero.
- [design] Application is queued at commitment and delivered after the
  initial value change, archetype action and start script. Duration extensions
  emit no new application. Ingestible slots report on initial application,
  including slots with failing conditions. Their listed timed slots report on
  expiry or dispel, including slots that were condition-inactive.
- [design] Condition rechecks on other magic items report transitions into
  and out of active state. Suspension dispatches after the finish script and
  modifier release. Removing an already inactive spell effect emits no
  duplicate removal.
- [design] Expiry, dispel, unequip and death use the normal removal path.
  Timed or persistent effects report removal after the finish script,
  teardown and wear-off handling. Instant effects report application only.
  Save restoration and missing-plugin cleanup emit neither event.
- [design] Deliver transitions in FIFO order. Finish every listener for an
  application before delivering a removal from a reentrant dispel. This also
  holds for conditional activation. Check the event name before allocating
  arguments, then apply listener filters during dispatch. Stop after 256
  combined application and removal events per synchronous drain
  and discard pending notifications if a handler cycle exhausts the budget.
- [design] The live hit-effect path applies its existing dead-target, immunity,
  effect condition and resistance checks. The regression exercises full
  resistance at that boundary. Reflection and absorption are outside this
  hit path's implemented gates.

## ITR limb state and velocity (#5725)

No plugin DLL or C++ source code was consulted.

- [observed] In GSProspectorSaloonInterior on 2026-12-04 (FNV 1.4.0.525,
  xNVSE 6.4.9, ITR NVSE 20300/2.3.0), GetCommandOpcode identified
  GetLimbGoneType as 0x40E6 (16614) and SetDismemberedLimbVelocity as
  0x40DB (16603). See [itr230.steps.json](../../tools/capture/jip-probes/itr230.steps.json).
- [documented] GECK names the third KillActor argument `CauseOfDeath`.
  [GECK KillActor](https://geckwiki.com/index.php?title=KillActor)
- [observed] GetLimbGoneType returned 0 for intact limbs 0, 1 and 2 and
  for invalid indices -1 and 99. The probe ran `rT.KillActor rP 1 1`
  on Trudy with limb `1` (head) and `CauseOfDeath = 1`.
  The subsequent `GetLimbGoneType 1` returned `2`.
  The remaining tested limbs 0, 2, 3 and 4 returned 0.
  SetDismemberedLimbVelocity returned 0 for an intact limb and 1 for a gone limb.
- [design] Use GetHitLocation indices 0 through 14 and the saved per-actor
  severed/exploded flags. Encode a severed limb as 1 [hypothesis] and an
  exploded limb as 2 (2 observed after `rT.KillActor rP 1 1` in the probe
  above; 2 = exploded [hypothesis]). Use the seeded actor pick
  for LVLN and LVLC placements. Missing callers and other forms return 0.
- [design] SetDismLimbVel is an alias. Keep the last finite three-axis velocity
  for each gone limb in session state and clear it when resurrection restores
  the limb. Accept the optional integer arguments and leave their effects
  undefined in NVForever. The session record is available to a physics
  consumer. This patch does not apply it to rendered debris.

## SpawnTempParticle (#5737)

- [observed, operator report] The 2026-12-04 opcode query registered
  SpawnTempParticle at 0x40DE (16606) in Fallout: New Vegas 1.4.0.525,
  xNVSE 6.4.9 and ITR NVSE 2.3.0 (20300).
  See `tools/capture/jip-probes/itr230.steps.json` (PR #5742).
- [documented] The ITR author describes placing “a temporary particle NIF
  at a world position aligned to a surface normal”.
  [Nexus Mods changelog](https://www.nexusmods.com/newvegas/mods/96922?tab=logs)
- [hypothesis] Pending a live call probe, the parameter list
  `nifPath x y z nx ny nz scale duration [opt]` is a hypothesis (only opcode
  `0x40DE` is observed in `tools/capture/jip-probes/itr230.steps.json` and the
  Nexus changelog states only “a temporary particle NIF at a world position
  aligned to a surface normal”). Specifically, `scale`, `duration`, and the
  optional 10th numeric argument (and parameter order) are our own guess
  (`[hypothesis]`) awaiting a live call probe. The calling-reference
  requirement, parameter order, unresolved-path result (`0`), optional
  argument's native type, and native operand encoding all await a live call
  probe.
- [design] Compile `ref.SpawnTempParticle nifPath x y z nx ny nz scale duration [opt]`
  by name. Accept an optional numeric argument with no rendering effect.
  Defer native opcode argument decoding pending capture evidence.
- [design] Validate the caller (reporting `"SpawnTempParticle: missing or null
  calling reference"` on missing/null/deleted callers), mesh path, and finite
  required numbers. Return 0 for an unresolved NIF path and 1 for an accepted
  request. Queue
  up to 64 requests, dropping the oldest when full. Pending requests carry
  over with the live session. The renderer spawns a temporary NIF and
  emitters at the game-space position and uniform scale. It rotates local
  +Z toward the normal by the shortest arc and keeps the effect upright for
  an unnormalizable normal. An absolute game-clock deadline caps the holder
  and emitters at 86,400 seconds. Zero or negative lifetimes end on the next
  update. Already emitted particles keep their authored lifetimes.
