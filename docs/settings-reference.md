# Settings reference

The settings page (the pause menu's Settings) shows each row with a short note: what it
does, in one or two sentences [design: #2377, docs/design/settings-page.md §10]. This page
keeps the rest: for each row, by its INI key (`[Settings]` of `NVForever.ini`), where the
page shows it (tab and heading), its label, the note the page shows, the longer explanation
the note had before #2377 where it said more, and the command-line switches whose state the
row replaces (a test run that gives one keeps the command line's state over the INI's,
docs/design/settings-page.md §1). Rows are listed in the page's order, tab by tab and
heading by heading, as the menu overhaul placed them
(`crates/nvf-settings-layout/src/lib.rs`, `SECTIONS`; a test in
`engine/nvf-play/src/settings_layout.rs` fails while a row is missing here or under another
tab or category). The launcher shows these labels and notes until the game has written its
own menu (docs/design/launcher.md). The words are NVForever's own; the
facts are the rows' (each row's module, named under its key).

The labels here are as the rows register them. The page shows them in Title Case in English
(also where another language's file has no line for one): it title-cases them itself
(`engine/nvf-play/src/pause.rs`, `shown`).

A row whose module is not part of a run (lip sync without lip data, the draw distances, the
quality presets without the install's preset files) is not on the page then. Some rows are
hidden while they cannot apply: the upscaler's own rows (Upscaling mode shows only with an
upscaler on, DLSS model only with DLSS, FSR library only with FSR, Anti-aliasing only with
the upscaler off or Bilinear) and Generated frames (only with DLSS frame generation). Others stay on the
page greyed out while the row they need is off, their value kept and the reason in the note
(`crates/nvf-settings-layout/src/lib.rs`, `NEEDS`; Shadow distance needs Sun shadows, for
one).

The Controls tab's own rows (Input Device, Automatic Input Switching, Rumble, Invert Y, the
sensitivities, the controls) stand under the Controls headings the page shows them in. The
Tweaks tab's rows (#1892) are listed in docs/design/settings-tweaks-layout.md (including
`tweak-keep-chosen-ammo` — Keep Chosen Ammo, under Tweaks › Combat › Weapons and Armour,
off by default, saved in `NVForever.ini` `[Settings]` [design: #3305]; and #6527's two
rows, both off by default and not in the original [design]: `tweak-breath-sights` — Held
breath: down the sights, under Tweaks › Gameplay › Weapons and Reloading right after Hold
Breath Through a Scope's Activate key row and greyed while Hold Breath Through a Scope is
off: holding the breath (Shift, or Activate with its option) down a gun's iron sights with
no scope steadies the aim's sway there (a crippled arm's sway of the view and the gun's own
drift) to Held Breath Sway's share, at Held Breath AP's cost, as through a scope; and
`tweak-hotkey-two` — Hotkey 2, under Tweaks › Quality of Life › Weapons and Aiming right
after Double-Tap Reload Changes Ammo: key 2 (the Ammo Swap control, D-pad right on a
controller) uses hotkey slot 2 like the other seven instead of swapping the ammo, and the
Pip-Boy's hotkey panel and the weapon wheel take an item in slot 2; the ammo is then changed
with Double-Tap Reload Changes Ammo or in the Pip-Boy); the flashlight's
own rows, on that tab too, are listed here (Tweaks › Flashlight).

The [Android settings supplement](settings-reference-android.md) covers the mobile performance presets, Android-specific rows and HUD compatibility.

## Gameplay › Game

### `difficulty`: Difficulty

- On the page: You deal / take / kill XP: Very Easy 200/50/100%, Easy 150/75/100%, Normal
  100/100/100%, Hard 75/150/100%, Very Hard 50/200/100%. (In a game the numbers are the load
  order's own: a plugin's `fDiffMult*` shows.)
- In full: How hard the fights are: from Very Easy (the player's hits do double damage and
  the player takes half) to Very Hard (half and double); Normal as they are. Custom lets
  the three sliders under the list, Player Damage, NPC Damage and Kill XP, set each part
  yourself; scripts' GetGameDifficulty sees Custom as Normal (2). (console:
  SetGameDifficulty 0-4; a script's SetGameDifficulty is kept as the chosen level)
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest of the five levels.
- Registered in `engine/nvf-play/src/difficulty.rs`

### `difficulty-player-damage`: Player damage

- On the page: Custom difficulty: how much damage your hits do, from 50% to 300%.
- In full: The damage the player's hits do to anyone, 50% to 300% in steps of 5% (100% until
  moved). Greyed unless Difficulty is Custom; kept as the slider's part
  (0.20 = 100%).
- Registered in `engine/nvf-play/src/difficulty.rs`

### `difficulty-npc-damage`: NPC damage

- On the page: Custom difficulty: how much damage you take from NPCs and creatures (and falls
  and blasts), from 50% to 300%.
- In full: The damage the player takes from every source (as the five levels scale it), 50%
  to 300% in steps of 5% (100% until moved). NPCs' hits on each other and on companions
  are not scaled, as at every level. Greyed unless Difficulty is Custom.
- Registered in `engine/nvf-play/src/difficulty.rs`

### `difficulty-kill-xp`: Kill XP

- On the page: Custom difficulty: how much XP a kill earns, from 50% to 300%.
- In full: The XP the player earns for a kill, 50% to 300% in steps of 5% (100% until
  moved); other XP (quests, locks, terminals) is not scaled. Greyed unless
  Difficulty is Custom.
- Registered in `engine/nvf-play/src/difficulty.rs`

### `hardcore`: Hardcore mode

- On the page: On: you need water, food and sleep, stimpaks heal over time, ammo has weight,
  crippled limbs need a doctor's bag or a doctor. Off: none of that.
- In full: On: you need water, food and sleep, stimpaks heal over time, ammunition has
  weight and crippled limbs heal only with a doctor's bag or a doctor. Off: none of that;
  turning it off clears your thirst, hunger and tiredness and their effects. (console:
  SetHardcore 1/0)
- Registered in `engine/nvf-play/src/hardcore.rs`

## Gameplay › Rules

### `reload-slows`: Slower while reloading

- On the page: On: you and the NPCs move at 75% of your speed while a reload runs. Off:
  reloading does not slow anyone, as in the original.
- Registered in `engine/nvf-play/src/combat.rs`

### `sound-cover`: Sounds of the world cover your noise

- On the page: On: while a louder sound plays near you (machines, voices, shots, creatures),
  the noise you make is not heard. Not in the original.
- In full: On: when the noise you make (footsteps, your shots) is less than the loudest
  sound of the world heard where you are (sound markers, machines' and creatures' loops,
  other people's footsteps, shots and voices, radios), no one hears you; your Sneak still
  counts against anyone who sees you. The sneak gauges' noise bar marks the cover with a
  bright square. Off: detection is the original's. Not in the original (#2688).
- Registered in `engine/nvf-play/src/sound_cover.rs`

### `npc-weapon-mods`: NPC weapon mods

- On the page: On: NPCs' main weapons can spawn with random mods, a level-scaled chance (10%-60%, +2%/level).
  Off: none, as in the original.
- In full: Off by default. When on, each non-player NPC (`NPC_`, including leveled `LVLN` picks) rolls once when its main weapon is outfitted for a `Min(60, Max(10, Level * 2))`% chance to attach 1-3 random weapon mods from the weapon's valid `WMI1`-`WMI3` slots, without overwriting already-modded weapons or re-rolling across ticks. Never reads `jip_nvse.ini` (`docs/design/extender-compat.md` §8.4). Follows JIP LN NVSE Plugin `57.30` (`https://www.nexusmods.com/newvegas/mods/58277`) `jip_nvse.ini` `[GamePatches]` `bNPCWeaponMods` (`uWMChancePerLevel=2`, `uWMChanceMin=10`, `uWMChanceMax=60`; no DLL or source consulted): "When enabled, all NPCs will have a chance for their main weapon to include weapon mods. The chance is based on each NPC's level - the higher the level, the greater the chance. The type of mod(s) is selected randomly from the ones available for the particular weapon. Weapons have a chance to include multiple mods, though 2 mods is rare, and a fully-modded weapon is uncommon." NVForever's deterministic per-NPC seed, multi-mod probability curve, and single-roll tracking are NVForever's own (`[design]`, `docs/spec-notes/npc-weapon-mods.md`, #3876).
- Registered in `engine/nvf-play/src/tweaks.rs`

### `localized-dt-dr`: Localized armor DT/DR

- On the page: On: head hits use only head armor DT/DR, body hits only body armor; explosions use all armor,
  innate DT/DR still applies. Off: full worn armor.
- In full: Default Off (vanilla sums all worn armor DT/DR across head and body slots on
  every hit). When On, head hits benefit only from worn head-slot armor DT/DR and body hits
  benefit only from worn body-slot armor DT/DR, while explosions still apply full worn armor
  and actor innate DT/DR (AV 76/18) still applies everywhere. Optional NVForever setting
  following the public `bLocalizedDTDR` behaviour in JIP LN NVSE Plugin v57.30
  (`docs/spec-notes/localized-dt-dr.md`, #3843).
- Registered in `engine/nvf-play/src/combat.rs`

### `sneak-bounding-box`: Crouch height collision

- On the page: On: crouching lowers your and human companions' collision to fit under low spaces, holding sneak if
  the head is blocked. Off: standing height.
- In full: Default Off (vanilla keeps the standing character collider height while sneaking).
  When On, crouching scales the collision capsule height for the player and crouching human
  companions so they can move under low clearances, and keeps sneak active if overhead
  geometry blocks standing back up. Optional NVForever setting following the public
  `bSneakBoundingBoxFix` behaviour in JIP LN NVSE Plugin v57.30
  (`docs/spec-notes/sneak-bounding-box.md`, #3845).
- Registered in `engine/nvf-play/src/player.rs`

### `bed-lie-down`: Lie down in beds

- On the page: On: using a bed lays you down on it before the Sleep menu opens. Off: the
  Sleep menu opens at once, as in the original.
- In full: Off by default (#7423). Off: a bed or bedroll opens the Sleep menu at once; the
  sleep still counts as in that bed (Well Rested, the owned-bed refusal). On: the player
  lies down as a sleeping NPC does first (`docs/spec-notes/furniture.md` §7).
- Registered in `engine/nvf-play/src/furniture.rs`

## Gameplay › V.A.T.S.

### `vats-style`: V.A.T.S. style

- On the page: What the V.A.T.S. key starts. Classic: the world stops while you pick body
  parts. Mark and Fire: time runs very slowly while you mark. Real Time: you move and your
  attacks auto-aim at the lit part.
- In full: What the V.A.T.S. key starts. Classic (the default): the world stops, you pick a
  target and its body parts from their chances to hit, then the queued attacks play. Mark and Fire:
  time runs very slowly while you mark targets under the crosshair. Real Time: the
  world runs on and you move; the limb nearest your crosshair is lit with its chance, and
  each shot or blow you make at it auto-aims on that chance and costs AP, which slowly drain
  while it is on and do not come back. B or the V.A.T.S. key leaves it, and it ends when the
  AP run out (docs/design/vats-mode.md §22).
- Registered in `engine/nvf-play/src/vats_classic.rs`

### `vats-slowdown`: V.A.T.S. time slowdown

- On the page: How far the world slows while you choose targets in Classic: 100% stops it, 50%
  runs at half speed, 0% not at all. Enemies attack at anything less than a stop.
- In full: How far the world slows while you choose targets in the Classic style: 100% stops
  it, 50% runs it at half speed. Enemies keep attacking at anything less than a full stop.
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest choice. Its choices: 0%, 25%, 50%, 75% and 100%; 0% leaves time running.
- Registered in `engine/nvf-play/src/vats_classic.rs`

### `kill-camera`: Kill camera

- On the page: When a VATS shot kills its last mark, a camera shows the kill. Last enemy:
  only when no other enemy still fights you. Every kill: always. Off: never.
- In full: When a VATS shot kills its last mark, a cinematic camera can show the kill. Last
  enemy: only when no other enemy is still fighting you. Every kill: whoever is left. Off:
  never.
- Registered in `engine/nvf-play/src/kill_cam.rs`

## Gameplay › Camera

### `detached-camera`: Detached third-person camera

- On the page: On: 360-degree movement in third person: the mouse turns the camera around you
  and you turn to run whichever way you push. Off: the camera stays behind you.
- In full: On: 360-degree movement in third person. The mouse turns the camera around you, not
  your character, and your character turns to whichever way you push, as the camera sees it,
  and goes straight ahead: every way plays the forward walk, run, sneak and crippled-leg
  clips, and a jump turns in the air too. Drawing your weapon or aiming turns you to face
  where the camera looks (the rows below say when and how quickly), and the camera is behind
  you again until you put it away. Off by default: the camera stays behind you, as in the
  original.
- Registered in `engine/nvf-play/src/control.rs`

### `detached-camera-sneak`: 360 while sneaking

- On the page: Full: sneaking, you turn to the way you go, the weapon out or away. Not with
  the weapon out: only with it away. Off: you face where the camera looks.
- In full: Which sneaking turns to the way you go. Full (the default): sneaking with the
  weapon away or out; with it out the weapon points the way you go until you aim. Not with
  the weapon out: only with it away; drawing it turns you to face where the camera looks.
  Off: crouching turns you to face the camera's way, and you sneak sideways and back as in
  the original. Greyed while Detached third-person camera is off.
- Registered in `engine/nvf-play/src/control.rs`

### `detached-camera-weapon-out`: 360 with the weapon out

- On the page: Experimental. On: with your weapon out you turn to run whichever way you push
  too, and face the camera's way to aim or fire. Off: you face where the camera looks.
- In full: Experimental, off by default. On: standing with your weapon out you also turn to
  walk or run whichever way you push, the weapon pointing the way you go; aiming turns you
  to face where the camera looks first, and letting go turns you back to the way you go.
  Firing turns you to face where the camera looks too, and you keep facing it for 2 seconds
  after the last shot (each shot starts the 2 seconds again) before you turn back to the
  way you go. The original's clips for a drawn weapon are made for facing the aim, so this
  can look odd. Off: with the weapon out you face where the camera looks and walk sideways
  and back as in the original. Greyed while Detached third-person camera is off.
- Registered in `engine/nvf-play/src/control.rs`

### `detached-camera-idles`: Pause 360 during special idles

- On the page: On: while an idle animation plays on you (drinking at a tap, a script's), you
  keep your facing and move as you push. Off: you turn to the way you move.
- In full: On by default: while an idle animation plays on you (whatever a script's
  IsIdlePlaying sees on the player: a script's PlayIdle, drinking at a tap, a fidget), you do
  not turn to the way you go; you keep facing as you are and the keys still move you the way
  the camera sees them, to the side or back as needed. Off: you turn to the way you go even
  then, so an idle that has its own movement turns with you. Greyed while Detached
  third-person camera is off.
- Registered in `engine/nvf-play/src/control.rs`

### `detached-camera-lean`: Lean into starts, stops and turns

- On the page: On: with 360-degree movement your body leans forward as you set off at a run,
  back as you stop, and into your turns, with your weapon away.
- In full: On by default: while the Detached camera turns you to the way you go and your
  weapon is away, your body leans about your feet with how your movement changes: forward as
  you set off at a run and back as you stop (by how quickly your speed changes, at most 25
  degrees forward and 17.5 back; a start shows about 12 and a stop about 8), and into a turn
  at any pace (by your speed and how quickly you turn, at most 12.5 degrees, a quick half
  turn at a run near that). With Third-person body motion on too, the two leans add up to
  at most 24 degrees. Walking leans only
  into turns. It works with Third-person body motion off too. Not in the original. Greyed
  while Detached third-person camera is off.
- Registered in `engine/nvforever/src/settings.rs`

### `detached-camera-turn`: Turn speed while moving

- On the page: How quickly you turn to the way you move: the share of the turn left made each
  60th of a second, at any frame rate. 100% turns at once.
- In full: How quickly you turn to the way you go: the share of the turn still to make that
  is made each 60th of a second, worked out from the time that has passed, so you turn the
  same at any frame rate. From standing the turn first speeds up for up to a tenth of a
  second, then slows into the way you go. 10% by default: a quarter turn comes within 3
  degrees in about 0.57 s, a half turn in 0.7 s. A slider, 2% to 100% in steps of 1%; 100%
  turns at once. Greyed while Detached third-person camera is off.
- Registered in `engine/nvf-play/src/control.rs`

### `detached-camera-face-turn`: Turn speed, weapon out or aiming

- On the page: How quickly you turn to face the camera's way as you draw your weapon, aim or
  use Auto Move: the share of the turn left made each 60th of a second.
- In full: How quickly you turn to face where the camera looks when you draw your weapon,
  aim (with 360 with the weapon out on), or crouch where 360 while sneaking leaves sneaking
  out, and to the camera's way on Auto Move: the same kind of share as Turn speed while
  moving. 20% by default: a half turn comes within 3 degrees in about 0.33 s. Once you face
  it the camera is behind you again. A slider, 2% to 100% in steps of 1%. Greyed while
  Detached third-person camera is off.
- Registered in `engine/nvf-play/src/control.rs`

### `holstered-camera`: Holstered camera spot

- On the page: On: in third person with your weapon away the camera sits at a spot of its
  own, set below, and moves back over your shoulder as you draw. Off: one spot.
- In full: On: in third person with your weapon away the camera sits at its own spot,
  straight behind you by default (sideways 0, height −10), and with the weapon drawn over
  your right shoulder as before (40 to the right, −10). Drawing or putting the weapon away
  moves it from one spot to the other, at most 25 units every sixtieth of a second, so the
  move takes as long at any frame rate. The crosshair stays on the camera's line, so what
  you activate or shoot is what it shows. Off: the camera keeps the drawn shoulder spot.
  Not in the original.
- Off by default (owner decision 2026-12-07, #6536).
- Registered in `engine/nvf-play/src/player.rs`

### `holstered-camera-x`: Holstered camera sideways

- On the page: How far right of you the camera sits with your weapon away, in game units: 0
  straight behind you, below 0 to your left (the drawn shoulder is 40).
- A slider: −60 to 60 in steps of 5; 0 by default. Greyed while Holstered camera spot is off.
- Registered in `engine/nvf-play/src/player.rs`

### `holstered-camera-z`: Holstered camera height

- On the page: How high the camera sits with your weapon away, in game units: -10 is the
  drawn shoulder's height; higher numbers raise it over your head.
- A slider: −40 to 40 in steps of 5; −10 by default. Greyed while Holstered camera spot is
  off.
- Registered in `engine/nvf-play/src/player.rs`

### `aim-shoulder-camera`: Closer camera while aiming

- On the page: On: in third person, aiming a gun brings the camera in close behind your right
  shoulder, set below; letting go takes it back. Off: it stays where it is.
- In full: On: in third person, holding Block (aim) with a gun drawn brings the camera in
  close behind your right shoulder, looking past it: 35 to the right, 5 up and 70 behind by
  default (not aiming: 40, −10 and the mouse wheel's distance, 170 at the start), never
  farther than the wheel has it. Letting go takes it back. It moves at most 25 units every
  sixtieth of a second, so as fast at any frame rate. The crosshair is the camera's line
  there too, so shots still go where it shows. Blocking with fists or a melee weapon leaves
  the camera where it is. Off: the camera stays put while you aim. Not in the original.
- Off by default until the owner settles it (owner decision 2026-12-08, #6536).
- Registered in `engine/nvf-play/src/player.rs`

### `aim-shoulder-camera-x`: Aiming camera sideways

- On the page: How far right of you the camera sits while you aim, in game units (the camera
  over your shoulder sits at 40 when you do not aim).
- A slider: −60 to 60 in steps of 5; 35 by default. Greyed while Closer camera while aiming
  is off.
- Registered in `engine/nvf-play/src/player.rs`

### `aim-shoulder-camera-z`: Aiming camera height

- On the page: How high the camera sits while you aim, in game units: -10 is the shoulder
  camera's height when you do not aim; higher numbers raise it.
- A slider: −40 to 40 in steps of 5; 5 by default. Greyed while Closer camera while aiming is
  off.
- Registered in `engine/nvf-play/src/player.rs`

### `aim-shoulder-camera-distance`: Aiming camera distance

- On the page: How far behind you the camera sits while you aim, in game units, never farther
  than the mouse wheel has it (170 at the start).
- A slider: 40 to 170 in steps of 5; 70 by default. Greyed while Closer camera while aiming is
  off.
- Registered in `engine/nvf-play/src/player.rs`

### `vanity-camera-key`: Vanity camera on a key

- On the page: On: in third person, double-tap the Vanity Camera key (Z, Grab's) to orbit the
  camera around you with the mouse; holding Z still grabs. Off: Z only grabs.
- In full: On: in third person, a double tap of the Vanity Camera key (Controls › Actions; Z by
  default, the same key as Grab) starts a free orbit around you: the mouse swings the camera
  around you and up and down without turning you, as far as the two sliders below say, and the
  camera stays within the distance below. Another double tap ends it, and so do moving,
  Toggle POV, a menu and another camera taking the view; the camera swings back behind you.
  While the key works (this on, in third person) a single tap of Z picks nothing up, and Grab
  picks up on a hold of Z, from 0.3 s on; in first person, or with this off, Z grabs at once,
  as in the original. Not in the original.
- Off by default (owner decision 2026-12-07, #6536).
- More: docs/design/player-body.md §1.4
- Registered in `engine/nvf-play/src/vanity.rs`

### `vanity-camera-swing-x`: Vanity camera turn speed

- On the page: How far the mouse swings the vanity camera around you, as a multiple of how far
  it turns the view.
- A slider: 0.5x to 10x in steps of 0.5; 5x by default. Greyed while Vanity camera on a key
  is off.
- Registered in `engine/nvf-play/src/vanity.rs`

### `vanity-camera-swing-y`: Vanity camera tilt speed

- On the page: How far the mouse swings the vanity camera up and down, as a multiple of how
  far it turns the view.
- A slider: 0.5x to 10x in steps of 0.5; 3x by default. Greyed while Vanity camera on a key
  is off.
- Registered in `engine/nvf-play/src/vanity.rs`

### `vanity-camera-distance`: Vanity camera distance

- On the page: The vanity camera stays within this many units of you, however far the mouse
  wheel zoomed out.
- A slider: 100 to 450 game units in steps of 25; 300 by default. The wheel's zoom is kept: past
  this distance it comes back when the vanity camera ends. Greyed while Vanity camera on a key
  is off.
- Registered in `engine/nvf-play/src/vanity.rs`

### `true-iron-sights`: True iron sights

- On the page: On: aiming a gun lines its sights up with your eye and hides the crosshair.
  Off: the gun is held low with the crosshair, as in the original.
- In full: On: aiming a gun lines its sights up with your eye. The crosshair is hidden while
  you aim down them. Off: the gun is held low with the crosshair, as in the original. Guns
  with no sights to look down (laser rifle, minigun) aim as the original either way.
- Command-line switches: `--no-true-iron-sights`
- Registered in `engine/nvforever/src/settings.rs`

### `first-person-body`: Body in first person

- On the page: On: in first person you see your own body and legs when you look down. Off:
  only the arms and the weapon are drawn, as in the original.
- Command-line switches: `--first-person-body`
- Registered in `engine/nvforever/src/settings.rs`

### `weapon-lower`: Lower weapon near walls

- On the page: On: in first person a drawn weapon lowers at a wall or a friend and comes
  back up when you aim or fire. Off: it stays up, as in the original.
- In full: On: in first person a drawn weapon is lowered when a wall or a friendly person is
  right in front of you, and comes straight back up when you aim or fire. Off: it stays up
  and can poke through them, as in the original. Lower Weapon (H) lowers or raises it by
  hand either way.
- Command-line switches: `--no-weapon-lower`
- Registered in `engine/nvforever/src/settings.rs`

### `gore-shake`: Gore shake

- On the page: On: a body part blown apart near you (a gory kill) shakes the view too. Off:
  only real explosions shake it.
- In full: A body part blown apart or severed sets off its own small blast, which shook the
  view like an explosion's whenever it went off within about 1,400 units, so many
  critical kills shook the screen. Off by default; real explosions shake the view either
  way (the Tweaks tab's Scale Explosion Shake sizes that shake).
- Registered in `engine/nvf-play/src/shake.rs`

## Gameplay › Dialogue

### `dialogue-zoom`: Close In on the Speaker

- On the page: On: in a conversation the view closes in on the speaker, the background out
  of focus; the mouse moves only the cursor. Off: you can look around.
- In full: On: in a conversation the view narrows onto the speaker, with what is behind them
  out of focus; from third person the camera comes to the eyes. The view stays on the
  speaker and the mouse moves only the cursor. Off: no close-up; you can look around.
- Command-line switches: `--no-dialogue-zoom`
- Registered in `engine/nvf-play/src/dialogue_look.rs`

### `dialogue-free-camera`: Free camera in conversations

- On the page: On: hold the right mouse button and move the mouse (or the right stick) to
  circle the speaker; the wheel then zooms out. Off: the view stays put.
- In full: On: while "Close In on the Speaker" holds the view in a conversation, the mouse
  moved with the right button held (or the right stick) circles the camera round the
  speaker, and the wheel with the right button held (or Page Up / Page Down, a
  controller's bumpers) pulls it back, up to 300 units, the view widening back to your
  field of view as it goes; the middle button or R3 puts it back on the close-up. Choosing
  a line and scrolling the choices work as before. When the conversation ends the camera
  comes back onto the close-up, which then eases out as usual. Off (the default): the
  close-up stays fixed, as in the original. Needs "Close In on the Speaker".
- Command-line switches: `--dialogue-free-camera`
- Registered in `engine/nvf-play/src/dialogue_orbit.rs`

### `dialogue-look`: Turn to Each Other

- On the page: On: in a conversation the actor faces the player and the view turns to the
  actor. Off: no turning; the close-up still aims at the speaker.
- In full: On: at the start of a conversation the actor turns its head (and, standing, its
  body) to the player, and the view turns to the actor's face. Off: the actor does not
  turn, and without "Close In on the Speaker" neither does the view. With the close-up on
  the view always turns onto the speaker's face and stays on it, whatever this setting
  says (since 2026-11-30; before, the view narrowed wherever you happened to look).
- Command-line switches: `--no-dialogue-look`
- Registered in `engine/nvf-play/src/dialogue_look.rs`

### `dialogue-recentre`: Bring the View Back on Choices

- On the page: On: when choices appear the view returns to the speaker (with the close-up
  off). Needs "Turn to Each Other".
- In full: On: with "Close In on the Speaker" off, after you look away the view
  returns to the speaker when choices appear. Needs "Turn to Each Other".
- Command-line switches: `--dialogue-recentre`
- Registered in `engine/nvf-play/src/dialogue_look.rs`

### `menu-pause`: Freeze the picture in dialogue and menus

- On the page: On: animations, wind, water and sky stand still in conversations, the
  inventory and other menus, as in the original. Off: only game logic waits.
- In full: On: while a conversation, the inventory, a container or a message box is open,
  animations, wind, water and sky stand still, as in the original. Off: only game logic
  waits and the world lives on. This menu always holds everything.
- Command-line switches: `--menu-pause`
- Registered in `engine/nvf-play/src/pause.rs`

## Gameplay › Saving

### `autosave-travel`: Autosave after travel

- On the page: On: the game saves to the autosave slot after each loading screen or
  seamless door (doors, coc, a script moving you); fast travel has its own row.
- In full: a load door taken with the NVF Features row Seamless doors on counts as a
  travel: the autosave waits until the door's fade has cleared.
- Registered in `engine/nvf-play/src/save.rs`

### `autosave-fast-travel`: Save on fast travel

- On the page: On: the game saves to the autosave slot when a fast travel arrives.
- Registered in `engine/nvf-play/src/save.rs`

### `autosave-wait`: Save on wait

- On the page: On: the game saves to the autosave slot when a wait ends with at least one
  hour passed.
- Registered in `engine/nvf-play/src/save.rs`

### `autosave-sleep`: Save on sleep

- On the page: On: the game saves to the autosave slot when the player wakes from a sleep of
  at least one hour.
- Registered in `engine/nvf-play/src/save.rs`

### `autosave-scripts`: Save when a script asks

- On the page: On: a script's Autosave saves to the autosave slot (quest milestones),
  SystemSave to the system slot, ForceSave as a new save.
- Registered in `engine/nvf-play/src/save.rs`

## Gameplay › Bug Reports

### `send-reports`: Send reports to help fix NVForever

- On the page: After each session: build, hardware, settings, mod list, how it ran and the
  log; no personal details, no saves. From the next start
- More: docs/design/player-reports.md
- Registered in `engine/nvforever/src/reports/mod.rs`

### `reports-delete`: Reports already sent

- On the page: Delete them now asks the server to delete every report this PC sent (within 7
  days) and drops unsent ones; later reports get a new ID. A report not sent yet that could not
  be deleted or read is counted, with the folder to remove it from by hand.
- In full: Delete them now asks the server to delete every report this PC sent (done within
  7 days) and drops the ones not sent yet; later reports, this session's too, get a new ID
- More: docs/design/player-reports.md
- Registered in `engine/nvforever/src/reports/delete.rs`

## Display › Screen

### `monitor`: Monitor

- On the page: The display the game opens on in full screen (the main display until you
  pick one).
- Command-line switches: `--window`
- Registered in `engine/nvforever/src/settings.rs`

### `gpu`: GPU

- On the page: The graphics card the game runs on. Auto: the game picks, as before. Takes
  effect at the next start.
- In full: Shown only with two or more graphics cards to choose between (#6636). Auto leaves
  the pick to the renderer, as before the row. A chosen card is kept by its vendor and device
  ID and name (`gpu=10de:2786:NVIDIA GeForce RTX 4070`); when it is gone at a start, the game
  logs it and starts on Auto, keeping the choice; on Windows the line asks for High
  performance for nvforever.exe in Windows' graphics setting or the NVIDIA Control Panel
  (#9135). `nvforever.exe` asks a laptop's switchable-graphics driver for the discrete GPU
  itself (`NvOptimusEnablement`, `AmdPowerXpressRequestHighPerformance`, #9135), so on such a
  laptop the dedicated card is listed. `WGPU_ADAPTER_NAME`, when set, wins.
- Registered in `engine/nvforever/src/gpu_choice.rs`

### `resolution`: Resolution

- On the page: The window's size, or in full screen the monitor's (its own size:
  borderless). A new one goes back after 20 seconds unless you keep it.
- In full: A size below the monitor's own switches the monitor to it on Windows and X11. On
  macOS, in a Wayland window and on AMD graphics in Windows (Vulkan; the switch can freeze the
  game there, #8608) full screen stays borderless at the monitor's size and the scene is drawn
  at the chosen size and stretched; an upscaler that is on decides the size it draws at
  instead. On AMD in Windows the row's note says so.
- Command-line switches: `--size`
- Registered in `engine/nvforever/src/settings.rs`

### `hdr-output`: HDR output

- On the page: On: the game is drawn for an HDR screen (Windows HDR on). Takes effect at once.
  Calibrate... sets the screen's peak and the brightness.
- In full: A choice list: Off, On, Calibrate.... On draws the game in HDR on a screen with Windows
  HDR on; with no HDR screen or no fp16 surface it stays SDR. It switches live, with no restart.
  Calibrate... opens the calibration pictures for the screen's peak and the brightness.
- More: docs/design/hdr-output.md
- Registered in `engine/nvforever/src/hdr.rs`

### `borderless`: Full screen

- On the page: On: the game fills its monitor without a frame, at the full screen resolution
  above. Off: a window of the window resolution.
- In full: On: the game fills the monitor it is on, without a frame, at the resolution
  chosen above for full screen. Off: a window of the resolution chosen for a window.
- Command-line switches: `--window`
- Registered in `engine/nvforever/src/settings.rs`

### `split-layout`: Split screen layout

- On the page: How the screen is shared with player 2. Top and bottom: player 1 above, player
  2 below. Side by side: player 1 left, player 2 right. Changes at once.
- A list of two, Top and bottom (the default) and Side by side; greyed while Co-op is off
  [design].
- Registered in `engine/nvf-play/src/split_screen.rs` (player 1's game: `engine/nvforever/src/split.rs`)

### `field-of-view`: Field of view

- On the page: The game's field of view in degrees across a 4:3 picture (75 as the
  original's default); wider screens see more at the sides.
- In full: Scripts read the angle set here (GetCameraFOV 0, GetPlayerCamFOV 0) from the start
  and after each change, as the original's scripts read its INI's; a console `fov` world
  angle wins until the slider is moved again.
- Command-line switches: `--fov`
- Registered in `engine/nvforever/src/settings.rs`

### `viewmodel-field-of-view`: Viewmodel field of view

- On the page: The angle the first-person arms and weapon are drawn with, in degrees (55 as
  the original's default): lower draws them bigger and closer.
- In full: The field of view the first-person arms and weapon are drawn with, from 30 to 90 in
  steps of 5, in degrees as the field of view counts them (across a 4:3 picture; 55 as the
  original's `fDefault1stPersonFOV`). Lower draws them bigger and closer, higher smaller and
  further off; it takes effect at once. The world's view, the Pip-Boy's own 47 and the
  console's `fov` first-person angle are left as they are. Scripts read it as the
  first-person field of view (GetCameraFOV 1, GetPlayerCamFOV 1, and GetPlayerCamFOV 2 in
  first person) from the start and after each change; a console `fov` first-person angle
  wins there too. Not on the original's settings page.
- Command-line switches: `--viewmodel-fov`
- Registered in `engine/nvforever/src/settings.rs`

## Display › Frame Rate

### `display-sync`: Display sync

- On the page: Vertical sync: frames wait for the display (no tearing). Variable refresh:
  for a G-Sync or FreeSync screen. Off: frames show at once (may tear).
- In full: Vertical sync: each frame waits for the display's refresh (no tearing). Variable
  refresh: for a G-Sync or FreeSync screen, vertical sync with the frame rate held a few
  frames under the screen's refresh rate, so frames are shown as soon as they are drawn
  without tearing; with DLSS frame generation, vertical sync is off and the limit is kept
  (NVIDIA's frame generation does not take the game's vsync on Vulkan; for no tearing set
  Vertical sync On for the game in the NVIDIA Control Panel).
  Off: frames are shown as soon as they are drawn (may tear).
- Registered in `engine/nvforever/src/settings.rs`

### `frame-cap`: Frame rate limit

- On the page: At most this many frames a second (Off: no limit of its own). A lower limit
  keeps the computer cooler and quieter.
- In full: At most this many frames a second (Off: as many as the computer draws, or the
  display's refresh with vertical sync; with variable refresh the lower of this and its own
  limit). It counts the frames shown: with frame generation the real frames are this divided
  by the frames shown for each. With vertical sync a limit at or above the display's refresh
  is left to vsync. A lower limit keeps the computer cooler and quieter.
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest choice.
- Registered in `engine/nvforever/src/settings.rs`

### `physics-rate`: Physics rate

- On the page: How many times a second the physics moves the world on. Higher answers the
  keys sooner and collides more finely, but costs the processor more.
- In full: How many times a second the physics moves the world on: the player, the people,
  what falls and what is pushed. A higher rate answers the keys sooner and meets collisions
  more finely; its cost to the processor grows with the rate. Match FPS: as many as the
  frames a second the game draws, from 60 up to what the display sync and the frame rate
  limit allow (at most 160); it follows the frame rate down when it stays low and back up
  when it recovers. When the physics takes over half of each frame, the rate goes down a
  step (never under 60) until there is room again. While `--physics-hz` sets the rate for a
  run, the row shows "Set by --physics-hz for this run".
- Command-line switches: `--physics-hz`
- Registered in `engine/nvf-play/src/phys_rate.rs`

### `adaptive-quality`: Adaptive quality

- On the page: Under the target frame rate, lowers sun shadows, clouds and upscaling,
  raising them when there is room. Aggressive lowers more. Saved choices stay.
- In full: [design] A list: Off (the default), Balanced,
  Aggressive. On, a governor watches the mean frame time over 2 s of play (less what the
  frame limiter waited) against a target: the frame cap, else the display's refresh rate
  with vertical sync, else 60 fps (held to 30-144). A reading needs at least 30 frames and
  one frame counts as at most three target frames, so a single long hitch is not a load.
  Loading screens, the pause menu, other menus, conversations, cells loading around you,
  the game's window not in front and the 3 s after any of those do not count, nor frames
  while DLSS frame generation runs. After 5 s at 10 % or more over the target it takes one
  step: sun shadows in Performance mode (with sun shadows off, nothing until they are turned
  on), volumetric clouds a level lower and the upscaling mode a step lower (never past
  Performance, never turning an upscaler on). With the Android thermal adjustment also
  lowering FSR, each lowers your chosen mode and the lower of the two wins; they do not add
  up. At 50 % over, Aggressive takes two steps at once (clouds and upscaling two lower);
  Balanced never takes the second, and switching to it from Aggressive's second step goes
  back to the first. Each minute of continuous room (15 % under the target, or
  on it while vertical sync holds the frames) gives one step back; a step back that has to
  be undone within 30 s holds the next one back by 2 minutes, doubling to 10 at most. The
  rows themselves, the page and NVForever.ini keep your choices: the steps are only in force
  while needed, and Off restores everything at once. Each step is one line in the log.
  The hysteresis is the Android thermal policy's (`mobile_performance_policy.rs`). A
  benchmark run does not read this row.
- Registered in `engine/nvforever/src/quality_governor.rs`

## Display › Upscaling and Anti-Aliasing

### `upscaler`: Upscaler

- On the page: SGSR 2, FSR 3.1 and DLSS rebuild the world at display resolution; Bilinear
  only stretches it, for weak GPUs. DLSS needs an RTX card.
- In full: Reconstruct the world at display resolution with SGSR 2, FSR 3.1 or NVIDIA DLSS.
  Off is the default. Upscaling replaces MSAA, FXAA, SMAA and TAA. Menus draw at display
  resolution. SGSR 2 uses built-in WGSL compute shaders. FSR and DLSS require Vulkan.
  Unsupported devices keep native rendering. DLSS needs an NVIDIA RTX
  graphics card and NVIDIA's DLSS files in the dlss folder beside nvforever.exe (NVForever
  ships none). With the files there when the game starts, every choice takes effect at once;
  files put there later are found at the next start, so DLSS chosen until then reads DLSS
  (restart) (loading a save starts the game again). Sharpening controls FSR and SGSR 2 sharpening.
  Frame generation works with FSR 3.1 and DLSS according to its own requirements. MetalFX, listed
  last, has Apple's MetalFX Temporal scaler rebuild the picture at FSR's render sizes; it needs
  macOS and the Metal renderer and is held out of reach with that reason elsewhere. Sharpening then
  runs as the separate pass it is without an upscaler. Bilinear, for GPUs too weak for the
  others (integrated graphics), draws the world at the Upscaling mode's size and stretches it
  to the window with a plain bilinear filter: no motion vectors, jitter or temporal pass, so it
  runs on every GPU and costs almost nothing itself, but the picture is softer than the
  others make it. Native AA draws at full size, nothing to stretch. Multisampling and TAA
  step aside under it; FXAA, SMAA and Sharpening stay. Off is still the default.
- Command-line switches: `--upscaler` (`off`, `fsr`, `dlss`, `sgsr2`, `bilinear`, `metalfx`), `--upscaler-quality`, `--fsr`
- More: docs/dlss.md, docs/design/fsr-upscaling.md, docs/design/dlss-upscaling.md, docs/design/sgsr2-upscaling.md
- Registered in `engine/nvforever/src/settings.rs`

### `upscaler-quality`: Upscaling mode

- On the page: The share of the screen the world is drawn at; the upscaler rebuilds the
  rest. Native AA: full size. Quality to Ultra Performance: ever faster.
- In full: The share of the screen's width and height the world is drawn at; the upscaler
  rebuilds the rest. Native AA: full resolution, anti-aliasing only (DLSS: DLAA). Quality:
  the sharpest upscaled look, for 1440p and 4K. Balanced: more speed with little visible
  loss. Performance: the highest frame rate, for 4K or heavy scenes. Ultra Performance: for
  very high resolutions only. Takes effect at once. With Upscaler Off there is nothing to
  set. With Bilinear the steps are FSR's sizes, stretched rather than rebuilt, and Native AA
  draws at full size.
- Command-line switches: `--upscaler-quality`, `--upscaler`, `--fsr`
- More: docs/design/fsr-upscaling.md, docs/design/dlss-upscaling.md, docs/design/sgsr2-upscaling.md
- Registered in `engine/nvforever/src/settings.rs`

### `dlss-model`: DLSS model

- On the page: Which DLSS model rebuilds the picture (NVIDIA calls them presets). Default,
  recommended: NVIDIA picks per mode. Only while DLSS draws.
- In full: Which of NVIDIA's DLSS models rebuilds the picture (NVIDIA calls them presets).
  Default (recommended): NVIDIA picks per mode: K for Native AA, Quality and Balanced, M for
  Performance, L for Ultra Performance. K: transformer model, best detail, costs more. L:
  sharper and steadier, less ghosting, costs the most. M: close to L in looks, closer to K
  in speed. J: like K with a little less ghosting and more flicker. Takes effect at once.
  Only while DLSS draws.
- Command-line switches: `--dlss-model`
- More: docs/dlss.md, docs/design/dlss-upscaling.md
- Registered in `engine/nvforever/src/settings.rs`

### `fsr-library`: FSR library

- On the page: What FSR upscales with: NVForever's built-in FSR 3.1, or a FidelityFX library
  in the game's folder (for tools that replace the upscaler).
- In full: What FSR upscales with: NVForever's built-in FSR 3.1, or a FidelityFX library in
  the game's folder (amd_fidelityfx_loader_vk.dll or amd_fidelityfx_vk.dll; not part of
  NVForever), which tools that replace the upscaler use. The choice names the library found;
  with none there the built-in FSR runs.
- More: docs/design/fsr-upscaling.md
- Registered in `engine/nvforever/src/settings.rs`

### `anti-aliasing`: Anti-aliasing

- On the page: Multisampling 2x, 4x or 8x (dearer each step; 2x, 8x where supported) or
  FXAA, SMAA or TAA after. Shown with Upscaler Off or Bilinear (FXAA, SMAA).
- In full: How edges are smoothed: multisampling Off, 2x, 4x or 8x (--msaa; the cut-out
  edges of plants too; 2x and 8x only where the device's adapter lists that sample count
  for the view's colour and depth formats — WebGPU guarantees only 1 and 4 — and a saved
  or --msaa count the device lacks is lowered to the nearest it supports, logged once),
  or the picture smoothed afterwards: FXAA (cheapest, softest), SMAA
  (sharper, a little dearer) or TAA (over the frames; plants too, soft while moving;
  --graphics-only fxaa, smaa or taa). Multisampling is the dearest, more at each step: at
  1920x1080 on an RTX 4070, 2x added about 0.8 ms a frame, 4x about 1.3 ms and 8x about 2.3
  ms (Goodsprings and Novac at noon); FXAA, SMAA and TAA cost less than 4x. Where the
  processor sets the pace (the Strip at night) the choice costs next to nothing. While an
  upscaler is active it handles anti-aliasing. The row is hidden while an upscaler is
  selected, except Bilinear, which only stretches the picture: under it FXAA and SMAA still
  apply, while multisampling and TAA step aside. Your saved choice comes back when Upscaler
  is Off.
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest choice.
- Command-line switches: `--msaa`, `--graphics-only`
- Registered in `engine/nvforever/src/settings.rs`

### `sharpen`: Sharpening

- On the page: On: the final picture is sharpened where it has little contrast
  (contrast-adaptive sharpening).
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `pipboy-native-res`: Sharp Pip-Boy screen

- On the page: On: with the Pip-Boy up, the world draws at display resolution so its text
  stays sharp; costs frame rate there only. Not in the original.
- In full: While the full Pip-Boy is raised or up on the arm, the world is drawn at display
  resolution instead of the upscaler's lower one: SGSR 2, FSR 3.1, MetalFX and DLSS run at
  their Native AA mode (DLAA for DLSS), and the macOS render scale stands aside. The menus'
  image is not what blurs (it is the same size at any render scale); the text softens because
  the world, with the screen in it, is drawn smaller and stretched back. The game stands still
  behind the full Pip-Boy, so the cost lands there only. The live glance and the screen menu
  are left alone (the screen menu is drawn at display resolution already). The upscaler starts
  its history again when the Pip-Boy goes up and down. Greyed with Upscaler Off. Off by
  default. Not in the original.
- Command-line switches: none
- More: issue #6619, `engine/nvforever/src/upscaler/pipboy_native.rs`
- Registered in `engine/nvforever/src/settings.rs`

## Display › Frame Generation and Latency

### `frame-generation`: Frame generation

- On the page: Frames made between the real ones: smoother motion, input a little later. FSR
  3.1 needs FSR 3.1 or DLSS upscaling; DLSS an RTX 40 or newer. Not in the original.
- In full: Frames made between the real ones, so motion looks smoother; what you do reaches
  the screen a little later. FSR 3.1: one frame between each two real frames; needs FSR 3.1 or
  DLSS upscaling (any mode) and vertical sync or variable refresh, and real frames
  are held to just under half the refresh rate. DLSS: NVIDIA DLSS Frame Generation, one to
  three frames for each real frame (Generated frames, below); needs an upscaler (FSR 3.1 or
  DLSS), Display sync Off or Variable refresh, an NVIDIA RTX 40 series or newer graphics
  card, Windows' hardware-accelerated GPU scheduling and NVIDIA's frame generation files in
  the dlss folder beside nvforever.exe; frames are generated only while the game's window is in front.
  Latency reduction turns on with either. The HUD and menus are not generated; menus and
  loading screens show real frames only. Best from 60 real frames a second. Not in the
  original.
- Command-line switches: `--frame-generation`
- More: docs/design/frame-generation.md, docs/design/dlss-frame-generation.md
- Registered in `engine/nvforever/src/settings.rs`

### `frame-generation-frames`: Generated frames

- On the page: How many frames DLSS frame generation makes per real frame: 2x one, 3x two,
  4x three (3x and 4x on RTX 50 series). Not in the original.
- In full: How many frames DLSS frame generation makes for each real frame: 2x one, 3x two,
  4x three. More looks smoother and costs a little more latency and graphics memory; 3x and
  4x only where the graphics card offers them (RTX 50 series). Takes effect at once. Only
  with DLSS frame generation. Not in the original.
- In its place on the page while the frame rate limit divided by the frames shown per real
  frame is under 60 (#2731), e.g.: 4x at a limit of 144: 36 real frames a second, which can
  feel choppy. Fewer generated frames, or a limit up to the display's refresh rate, give more.
- More: docs/design/dlss-frame-generation.md
- Registered in `engine/nvforever/src/settings.rs`

### `latency-reduction`: Latency reduction

- On the page: The graphics driver keeps the game from preparing frames ahead (AMD Anti-Lag,
  NVIDIA low latency), meant to show what you do sooner. Not in the original.
- In full: The graphics driver keeps the game from preparing frames ahead of the graphics
  card: AMD Anti-Lag on AMD cards (Windows: Adrenalin 24.9.1 or later; Linux: Mesa 26.3 or
  later), NVIDIA low latency on NVIDIA cards whose Vulkan driver has it. It is meant to make
  what you do reach the screen sooner; that has not been measured yet. The log says which of
  the two this graphics card uses, or why neither. Not in the original.
- Command-line switches: `--latency-reduction`
- Registered in `engine/nvforever/src/settings.rs`

## Display › Interface

### `language`: Language

- On the page: The language of NVForever's own words (menus, messages). The game's own text
  is the install's.
- Registered in `engine/nvf-play/src/language.rs`

### `menu-font`: Menu font

- On the page: Menus, HUD and minigames, not the Pip-Boy or terminals. Original: the game's font
  (Sharp for a language it lacks). Sharp: Roboto Condensed, vector lines.
- In full: Sharp draws the main menu's entries and the pause menu's text (the column, the
  settings page, the load page) with Roboto Condensed (SIL Open Font License 1.1, Fallout 4's
  own interface font), laid out by Bevy's text at the screen's resolution, without kerning or
  ligatures so it is as wide as the page measures it: the rows at an em of 31 interface units,
  the small print at 24, the titles (the column, the categories, the tab rail, Defaults and
  Back) bold (weight 700, measured from the font's `HVAR` table), each line over a dark glow
  and a drop shadow as the game's own fonts have in their pictures. Original keeps the game's
  raster font, whose letters are stretched at high resolutions. Default Original [design: the
  menu overhaul, #2803]. The game's font has only its code page's 256 letters: where the
  chosen language's are not among them (Russian on an English install, whose page is
  Windows-1252) the main and pause menus and Quick Loot draw sharp under Original too, else
  the words would read as `?`.
  Sharp also covers the rest of what is drawn over the view (`vector_font::screen_face`):
  the HUD, the dialogue, message boxes, container and barter (and their "How many?" prompt,
  drawn from the game's QuantityMenu file by default), crafting, repair, wait, lockpick,
  character creation, level-up, the character creator, the tutorial, the loading screens'
  tips, the credits, classic VATS, the weapon and companion wheels, photo mode, the co-op
  banner and name tags, the frame rate overlay and the minigames (blackjack, roulette, slots,
  Caravan, poker). Each game font is drawn at the em that gives its capitals font 7's size
  relation (31 units for font 7's 30-unit 'H'), Futura Caps (font 8) bold and in capitals,
  each line moved right by as much as the game font's letters start into their pictures
  (their glow's margin, read from the pictures: about 6 units in font 7, 8 in font 8) so it
  starts where the game's did [observed: the fonts' pictures in Fallout - Textures2.bsa].
  Their decorations are drawn in vector at the screen's pixels (`crate::vector_hud`,
  `crate::vector_menu`): lines 3 units thick (3 pixels at 4K and 50% scale), square ends,
  one 90-degree triangle for every arrow, edges on the pixel grid, the letters' dark glow,
  and backings that end on the lines' pixels; the game's pictures come back with Original
  [design, docs/design/sharp-interface.md]. Original draws every one of these screens as the
  game's font and pictures always have; only scaling fixes act in both. Left in the game's
  font: the Pip-Boy's pages and the terminals (their letters are on a screen in the world),
  the menus drawn from the game's menu files (`[UI] TileMenus`) but the quantity prompt and
  VATS, and the controller buttons' labels (pictures) [design: menus, HUD and minigames only].
- Registered in `engine/nvf-play/src/pause.rs` (`MenuFont`), the font in
  `engine/nvf-play/src/vector_font.rs`

### `box-background`: Box background

- On the page: With Menu Font Sharp: how dark the box behind message boxes, the dialogue and
  the menus is. Quick Loot has its own.
- A slider: 0% to 100% in steps of 5%; 70% by default, as Quick Loot's. With Menu Font Sharp
  the message boxes', the dialogue's and the menus' backing is plain black at this darkness
  with sharp edges, set over the frame only (the game's is a soft dark picture, wider than
  the box); the dialogue's spoken line and its Goodbye hint have none, only boxes with lines
  round them do [design, docs/design/sharp-interface.md].
- Greyed unless Menu Font is Sharp: with Original every box keeps the game's backing (its
  picture at its own darkness).
- Registered in `engine/nvf-play/src/interface.rs` (`box_rows`)

### `dialogue-subtitles`: Talk subtitles

- On the page: On: in a conversation the dialogue box shows what is said to you. Off: the
  line is only heard; your choices still show.
- In full: On by default. Off: the dialogue menu leaves out the response being said; its
  voice plays and the log's `subtitle:` line ends `(not drawn: talk subtitles off)`
  (#7519). The original keeps the same switch as `bDialogueSubtitles` under [Interface],
  on in its shipped default file
  [observed: Fallout_default.ini in the Steam install, [Interface] bGeneralSubtitles=0 / bDialogueSubtitles=1, batch o41, #7739].
- Command-line switches: `--no-dialogue-subtitles`
- Registered in `engine/nvf-play/src/voice.rs`

### `general-subtitles`: Overheard subtitles

- On the page: On: lines said near you outside your conversation show at the bottom of the
  screen. Off: they are only heard.
- In full: On by default [design: owner decision 2026-12-13, #7527], until observer check 7519-subtitle-defaults is
  answered whole; the original's shipped default file has it off
  [observed: Fallout_default.ini in the Steam install, [Interface] bGeneralSubtitles=0 / bDialogueSubtitles=1, batch o41, #7739].
  Off: a line said outside the player's conversation is heard but not drawn, and the log's
  `subtitle:` line ends `(not drawn: overheard subtitles off)`; a line a script forces
  (Say's ForceSubtitles, AlwaysShowActorSubtitles) still shows [hypothesis]. Stewie's
  Tweaks' subtitle rows are greyed while it is off. The original keeps the same switch as
  `bGeneralSubtitles` under [Interface] [observed: Fallout_default.ini in the Steam install, [Interface] bGeneralSubtitles=0 / bDialogueSubtitles=1, batch o41, #7739] (#7519).
- Command-line switches: `--no-general-subtitles`
- Registered in `engine/nvf-play/src/voice.rs`

### `subtitle-position`: Subtitle position

- On the page: With Menu Font Sharp: where the subtitles and the dialogue's words stand, 0%
  the bottom of the screen, 50% the middle, 100% the top.
- A slider: 0% to 100% in steps of 1%; 20% by default. With Menu Font Sharp the middle of
  the HUD's subtitles (their first line's capitals to their last line's foot) and of the
  dialogue menu's line or choices stands that part of the view's height up from its foot,
  the whole block, the speaker's name included, kept 15 units (the safe zone) inside the
  view; the name is bold, centred over the spoken line with an empty line under it, and
  over the choices box's left end [design, docs/design/sharp-interface.md]. The dialogue's
  spoken line is centred line by line, as the HUD's subtitles are.
- Greyed unless Menu Font is Sharp: with Original the subtitles and the dialogue menu keep
  the game's places.
- Registered in `engine/nvf-play/src/interface.rs` (`box_rows`)

### `dialogue-goodbye-hint`: Goodbye hint

- On the page: On: "[Tab] Goodbye" stands at the left of the dialogue box while a Goodbye
  choice is offered. Off: hidden; Tab still says goodbye.
- In full: On: while a conversation offers a Goodbye choice, "[Tab] Goodbye" stands at the
  left of the dialogue box. Off: the words are hidden; Tab still says goodbye.
- Registered in `engine/nvf-play/src/dialogue_menu.rs`

### `UsePipBoy`: Use Pip-Boy

- On the page: On: the Pip-Boy is worn and the menus come up on the arm. Off: it is taken
  off and the menus show full screen, as always without a Pip-Boy.
- In full: On: the Pip-Boy and its glove are worn and the menus come up on the arm. Off:
  both are taken off and the menus show full screen. Without a Pip-Boy worn the menus are
  always full screen.
- Registered in `engine/nvf-play/src/pipboy.rs`

### `quantity-select-short-keys`: Quantity select shortcuts

- On the page: In inventory, container and barter menus, Shift transfers or drops the whole stack, Ctrl one item, and
  weightless container stacks ask a quantity.
- In full: Off by default (unmodded menu behaviour unchanged). On: in Inventory, Container
  and Barter menus, holding Shift transfers or drops the entire stack and holding Ctrl
  transfers or drops a single item without opening the quantity prompt (Shift takes
  precedence if both are held); picking up a stack of more than one weightless item (such
  as ammo outside Hardcore mode) from a container opens the quantity prompt instead of
  taking without asking. Optional NVForever setting following the public `bQttSelectShortKeys`
  behaviour in JIP LN NVSE Plugin v57.30 (`docs/spec-notes/quantity-select-short-keys.md`,
  #3799).
- Registered in `engine/nvf-play/src/menu.rs`

### `settings-view`: Settings view

- On the page: Simple: one list beside the pause menu. Advanced: the rows in columns, the tabs
  in a row across the top. The View button or F2 switches.
- In full: which view the settings page opens in; both list every row and every tab. Simple
  (the default) is the single list beside the pause column, as the page was before #7674.
  Advanced lays the rows in columns (as many as the view's width allows, up to three) beside
  the pause column, which keeps its place, puts the rail (Search, Changed, the tabs) in
  a row of framed buttons across the top, and draws the page a little smaller to fit them, its rows spaced a little apart; a name too long for its
  row goes on two smaller lines rather than being cut (owner 2026-12-14). The page keeps the view it was left in for the rest of the run
  (owner 2026-12-13). The View button stands apart at the top right, in the same place in
  both views (owner 2026-12-14). The launcher shows every row as one list whatever this says.
- Registered in `engine/nvf-play/src/pause.rs`

### `restart-prompt`: Offer a restart after changes

- On the page: On leaving Settings after changing a row that takes effect at the next start,
  asks to restart NVForever now, in a game saving to a new slot first.
- In full: Off by default (as the original, which has no such question: it keeps its
  start-time options in its launcher). On: leaving the settings page after changing a row
  read at the start (texture size, the UI and menu scale and the renderer's start-time rows,
  those whose note says so) asks once whether to restart. In a game that can be saved,
  Save to a new slot and restart writes a new manual save (`Save <n>`, never over an
  existing one) and loads it in the restarted NVForever; Restart without saving (Restart
  now at the main menu) starts again at the main menu; Later (Esc) does nothing and the same
  changes do not ask again. The restart keeps the run's command line (`--data` and the
  rest), as loading a save does (docs/design/settings-page.md §11, #5091).
- Registered in `engine/nvf-play/src/pause/restart_prompt.rs`

### `sneak-gauges`: Light and noise gauges while sneaking

- On the page: On: two bars under the sneak word show how lit you are and how much noise you
  make, as detection counts them. Not in the original.
- Registered in `engine/nvf-play/src/sneak_gauges.rs`

### `caravan-tips`: Caravan tips

- On the page: On: the Caravan table explains the chosen card and why one can't be played; the menu has Tips.
  Off: the game's messages. Not in the original.
- Registered in `engine/nvf-play/src/caravan.rs`

### `location-load-screens`: Location-specific loading screens

- On the page: On: prefer loading screens that match the destination cell or worldspace. Off: mix them with
  generic screens, as in the original.
- In full: Default Off (vanilla mixes generic loading screens into the same pool as
  location-specific `LSCR` records). When On, destination-matching location-specific `LSCR`
  records are always preferred over generic loading screens, falling back to generic screens
  only when no location-specific screen matches. Optional NVForever setting following the
  public `bLoadScreenFix` behaviour in JIP LN NVSE Plugin v57.30
  (`docs/spec-notes/location-load-screens.md`, #3844).
- Registered in `engine/nvf-play/src/loading.rs`

### `ui-scale`: HUD scale

- On the page: Size of the in-game HUD, independent of menu scale. Takes effect at the next start.
- In full: The in-game HUD keeps each piece at its screen edge, from 50% to 100% in steps of 10% (150% before the menu overhaul).
  The existing `ui-scale` INI key is retained. Menu scale is independent. Loading a
  save starts the game again and applies the next-start settings.
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest choice. Its choices: 50% to 100% in 10% steps.
- Registered in `engine/nvf-play/src/interface.rs`

### `menu-scale`: Menu scale

- On the page: Size of the main, pause and other menus, independent of HUD scale. Takes effect at the next start.
- In full: Main, pause/settings and other menus stay centred, from 50% to 100%.
  This retains the existing fixed-layout cap; larger menus would need reflow.
  A missing key starts with the old effective menu size. Any settings edit saves
  that independent value, including when only HUD scale changed; it will not
  follow the HUD on restart. Explicit menu values win. See
  [HUD/menu scale](spec-notes/hud-menu-scale.md) for normalized INI slider units.
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest choice. Its choices: 50% to 100% in 10% steps.
- Registered in `engine/nvf-play/src/menu_scale.rs`

## Display › Crosshair

The crosshair's own category (#6663). While one of its rows is chosen, a preview beside the
note shows the crosshair as it is with a gun at the hip, at its size in play, opening and
closing as a shot's spread would (at the chosen scale, limit and speed) while it parts with
the spread. Rows that cannot apply are greyed: most need Dynamic crosshair on, and the drawn
crosshair's own rows the Cross, Dot or Cross and dot style.

### `dynamic-crosshair`: Dynamic crosshair

- On the page: On: with a gun or thrown weapon drawn the crosshair opens with how wide your
  shots spread now. Off: the arrows stay together.
- In full: On: with a gun or thrown weapon drawn the crosshair opens to show how wide your
  shots spread now (wider running, after shots, with crippled arms; narrower aimed or
  crouched); Crosshair style below picks how it looks. Off: the arrows stay together
  whatever is drawn.
- Registered in `engine/nvf-play/src/reticle.rs`

### `crosshair-style`: Crosshair style

- On the page: With a gun or thrown weapon drawn; otherwise the arrows show. Cross: four bars
  that part with the spread. Dot, Cross and dot, Circle. Arrows: the original's.
- In full: With Dynamic crosshair on and a gun or thrown weapon drawn; holstered, unarmed or
  with a melee weapon the arrows show whatever the style. Cross (the default): four thin bars
  that part with the spread. Dot: a round dot in the middle. Cross and dot: both. Circle: four
  arcs round the middle, gaps on the diagonals, that open with the spread. Arrows: the plain
  crosshair's two arrows part instead. The engine draws the Cross, the Dot and the Circle
  itself; Arrows is the game's picture.
- Registered in `engine/nvf-play/src/reticle.rs`

### `crosshair-size`: Size

- On the page: How long the cross's bars are, and how big the Dot style's dot is.
- In full: Small, Medium (the default) or Large: bars 8, 14 or 20 units long (960 units to
  the screen's height) and the Dot style's dot 2, 3 or 5 across. Greyed with the Arrows
  style.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-thickness`: Thickness

- On the page: How wide the cross's bars are; also the size of the Cross and dot style's dot.
- In full: Thin, Medium (the default) or Thick: 1, 2 or 3 units. Greyed unless the style is
  Cross or Cross and dot.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-gap`: Gap

- On the page: How far from the middle the cross's bars stand when your shots spread least.
- In full: Tight, Normal (the default) or Wide: 2, 4 or 8 units; a wider spread opens them
  further. Greyed unless the style is Cross or Cross and dot.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-colour`: Colour

- On the page: The crosshair's colour; HUD colour follows the HUD. It still turns red over an
  enemy.
- In full: HUD colour (the default, the HUD colour row's), White, Green, Cyan, Yellow or
  Pink, for every style, the arrows too. There is no red: red means a hostile is under the
  crosshair.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-own-opacity`: Own opacity

- On the page: On: the crosshair takes the Opacity row below. Off: it follows the HUD's opacity, as the rest of the HUD does.
- In full: Off by default. NVForever has no HUD opacity setting yet (docs/spec-notes/hud.md §7), so off draws the crosshair solid; when the HUD gets one, the crosshair follows it unless this is on.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-opacity`: Opacity

- On the page: How solid the crosshair is drawn, with Own opacity on.
- In full: 25%, 40%, 55%, 70%, 85% or 100% (the default), for every style and the red over an enemy. Greyed with Own opacity off.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-first-person`: In first person

- On the page: With a gun drawn in first person. Dynamic: the style opens with your spread. Fixed: it stays still. Arrows: the original's. Hidden: none.
- In full: Dynamic by default. Fixed keeps the style at its gap whatever the spread; Arrows shows the original's arrows standing still; Hidden draws no crosshair at the hip (the box over something to use still shows, and so do the prompts).
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-third-person`: In third person

- On the page: With a gun drawn in third person. Dynamic: the style opens with your spread. Fixed: it stays still. Arrows: the original's. Hidden: none.
- In full: As In first person, for the third-person view. Dynamic by default.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-aim-first-person`: Down the sights

- On the page: What shows while you aim down a gun's sights in first person. Hidden: the sights are the aim. Same as hip: the crosshair stays.
- In full: Hidden (the default, true iron sights as before), Same as hip, Dot or Big dot. Hidden also takes the prompts away while the sights are up, as before. Applies to guns with sights to line up; Guns without sights too extends it to the others. The Tweaks tab's Crosshair when aiming keeps the hip crosshair whatever this row says.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-aim-third-person`: Aiming in third person

- On the page: What shows while you aim a gun in third person. Same as hip: the crosshair as it is at the hip.
- In full: Same as hip (the default), Dot, Big dot or Hidden.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-scoped`: Through a scope

- On the page: Nothing: only the scope's own reticle. Dot or Big dot: a dot over it as well.
- In full: Nothing by default (the crosshair and prompts go while a scope is up, as before).
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-no-gun`: Without a gun

- On the page: Holstered, unarmed or with a melee weapon. Arrows: the original's. Style: the chosen style, standing still. Dot. Hidden: none.
- In full: Arrows by default. The box over something to use and the prompts still show whatever this row says.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-spread-shows`: Spread shows as

- On the page: Gap: the bars move apart as your shots spread. Size: the bars and the dot grow instead. Gap and size: both.
- In full: Gap by default. With Size the bars stay at their gap and grow by half the spread, the dot by a quarter; Gap and size moves them apart and grows them by half as much. Greyed with the Arrows style.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-spread-limit`: Widest spread

- On the page: How far from the middle the spread can take the crosshair.
- In full: Narrow (80 units), Medium (160), Wide (240, the default) or Unlimited (480), 960 units to the screen's height.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-spread-speed`: Spread speed

- On the page: How quickly the crosshair follows your spread as it widens and narrows. Normal is the original HUD's pace.
- In full: Slow, Normal (the default: an eighth of the way each 60th of a second, the HUD file's spread speed), Fast or Instant.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-spread-scale`: Spread scale

- On the page: How far the crosshair opens for a given spread. 100%: where your shots can land on the screen.
- In full: 50% to 300%; 100% (the default) puts the crosshair's edge where the cone your shots leave in meets the screen. Widest spread still holds it.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-shotguns`: Shotguns

- On the page: Pellets: a shotgun's crosshair opens to the pellets' spread. Aim: only to your own aim's, the middle of the shot.
- In full: Pellets by default. For a weapon that fires several projectiles a shot, Aim leaves the weapon's own spread out of the crosshair (`fnv_combat::spread::aim_cone_deg`).
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-shotgun-style`: Shotgun style

- On the page: The crosshair's style with a shotgun drawn; Same: Crosshair style's. Circle: four arcs that open with the spread.
- In full: Same (the default), Cross, Dot, Cross and dot, Circle or Arrows, for a weapon that
  fires several projectiles a shot; every other gun keeps Crosshair style's.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-outline`: Outline

- On the page: On: a thin dark edge round the drawn crosshair, to see it against bright
  ground.
- In full: Off by default. A one-unit dark edge round the Cross and Dot styles' pieces.
  Greyed with the Arrows style.
- Registered in `engine/nvf-play/src/reticle/look.rs`

### `crosshair-aim-no-sights`: Guns without sights too

- On the page: On: Down the sights also applies to guns with no sights to line up (laser rifle, minigun). Off: their crosshair stays.
- In full: Off by default: aiming a gun whose model has no sighting node zooms the view and keeps the crosshair, as the original.
- Registered in `engine/nvf-play/src/reticle/look.rs`

## Display › Colours

### `hud-colour`: HUD colour

- On the page: The colour of the HUD and the menus: Amber (the default) or another; the
  sliders below set it to any colour.
- Registered in `engine/nvf-play/src/ui_colour.rs`

### `hud-red`: HUD red

- On the page: One part of the colour above, 0 to 255; drag the meter or use Left and Right.
- Registered in `engine/nvf-play/src/ui_colour.rs`

### `hud-green`: HUD green

- On the page: One part of the colour above, 0 to 255; drag the meter or use Left and Right.
- Registered in `engine/nvf-play/src/ui_colour.rs`

### `hud-blue`: HUD blue

- On the page: One part of the colour above, 0 to 255; drag the meter or use Left and Right.
- Registered in `engine/nvf-play/src/ui_colour.rs`

### `pipboy-colour`: Pip-Boy colour

- On the page: The colour of the Pip-Boy's screens (items, stats, data): Amber (the default)
  or another; the sliders below set it to any colour.
- Registered in `engine/nvf-play/src/ui_colour.rs`

### `pipboy-red`: Pip-Boy red

- On the page: One part of the colour above, 0 to 255; drag the meter or use Left and Right.
- Registered in `engine/nvf-play/src/ui_colour.rs`

### `pipboy-green`: Pip-Boy green

- On the page: One part of the colour above, 0 to 255; drag the meter or use Left and Right.
- Registered in `engine/nvf-play/src/ui_colour.rs`

### `pipboy-blue`: Pip-Boy blue

- On the page: One part of the colour above, 0 to 255; drag the meter or use Left and Right.
- Registered in `engine/nvf-play/src/ui_colour.rs`

## Display › Performance Overlay

### `fps-counter`: Frame rate counter

- On the page: On: a panel of performance readings at the top right; the Counter rows below
  choose what it shows. Not in the original.
- In full: On: a small panel of performance readings at the top right of the screen, the
  Counter rows below choosing what it shows; with only its frame rate row on it is a frame
  rate counter. Not in the original.
- Command-line switches: `--fps`
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-fps`: Counter: frame rate

- On the page: Frames a second, the mean frame time and the 1% low or the slowest frame (the
  row below chooses), from the time between frames.
- In full: The frames a second and the mean frame time of the last half second, and the 1%
  low (the mean of the slowest hundredth of the frames of the last 10 seconds) or the
  slowest frame of the last 10 seconds, as the row below chooses. Measured from the time
  between frames. While frame generation shows generated frames, the frames shown a second
  come first and the rendered ones in brackets; the frame times are the rendered frames'.
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-graph`: Counter: frame graph

- On the page: The frame times of the last 5 seconds as a line under the frame rate, the
  newest at the right, a faint line at 60 Hz (16.7 ms).
- In full: The frame times of the last 5 seconds as a line under the frame rate, the newest
  at the right, with a faint line at a 60 Hz frame (16.7 ms); its top is the slowest frame
  drawn, or two 60 Hz frames when every frame was faster, so a spike reaches the top.
  Measured from the time between frames, drawn again twice a second.
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-split`: Counter: frame split

- On the page: What a frame took on the main thread, the render thread (its wait for the
  window in brackets) and the GPU. The GPU part needs this row on at the start.
- In full: What a frame took on the main thread (the game's own work and the handoff to the
  render thread, the wait marked extract in brackets), on the render thread
  (preparing the picture, including the wait for the window's next image, shown in brackets:
  with vertical sync that wait is the display's time, not work) and on the graphics card
  (the render passes it times, from GPU timestamps), each the mean over half a second. A
  frame held up by the processor has a long main time, or a long render time beside a short
  wait; the GPU time is what tells a frame held up by the graphics card. The GPU part needs
  this row and the counter on when the game starts (it takes effect at the next start), and
  a graphics card that offers timestamps; without them it is left out. Unless a measuring
  aid also uses them, the timestamps are taken only while the row shows.
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-cpu`: Counter: CPU use

- On the page: Machine and game CPU use, read once a second. Game use is cores kept busy:
  1.0 is one full core.
- In full: Machine and game CPU use, read once a second while shown. Windows uses
  performance counters; Linux and Android read machine use from /proc where available, and
  Android reads game use from its process CPU clock; macOS uses Mach host statistics and
  getrusage. Missing machine readings say Not available. Game use is cores kept busy: 1.0 is
  one full core.
- More: docs/design/settings-page.md (Performance usage availability)
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-gpu`: Counter: GPU use

- On the page: GPU use, once a second. Windows: busiest engine of all programs. Linux: whole
  device, or the game alone if the driver tells. macOS: whole GPU.
- In full: GPU use, read once a second while shown. Windows: busiest engine across programs.
  Linux: NVIDIA NVML, then amdgpu, then DRM client time. DRM reads game use and says game;
  the other Linux sources read whole-device use. macOS: the GPU driver's whole-GPU utilisation
  (IORegistry `PerformanceStatistics`). Android uses readable mobile GPU counters for
  whole-device use. Missing readings say Not available.
- More: docs/design/settings-page.md (Performance usage availability)
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-vram`: Counter: GPU memory

- On the page: The graphics memory the game holds against the driver's budget, read every 2
  seconds. Marked ! while near it the game keeps fewer unused assets.
- In full: The graphics memory the game holds against the budget the driver gives it
  (Vulkan's memory budget, read every 2 seconds). It is the driver's figure: it counts the
  blocks kept empty for reuse, so it is what the game holds, not the size of what is drawn.
  Desktop integrated GPUs leave out this row. Android includes unified device-local
  heaps and shows only their capacity if the driver exposes no process budget. On desktop,
  ! marks a budget that is keeping fewer unused models and textures.
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-ram`: Counter: RAM

- On the page: The game's RAM and the machine's RAM in use. Marked ! while under a tenth is
  free and the game keeps fewer unused assets. Windows, Linux, macOS and Android.
- In full: The game's memory in RAM (once a second while the counter shows: its working set
  on Windows, resident set on Linux and Android, memory footprint on macOS) and the share of
  the machine's RAM in use (read every 2 seconds; on macOS the kernel's available-memory
  level). Marked ! while the game keeps fewer unused models and textures because the machine
  has under a tenth of its RAM free.
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-loaded`: Counter: loaded

- On the page: What the game holds now: the cells in the physics world, placed objects with
  a model, actors with a skeleton and engine entities.
- In full: What the game holds now: the cells loaded in the physics world, the placed
  objects with a model, the actors with a skeleton and every entity of the engine, counted
  twice a second while the row shows (the stress tests' counts).
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-upscaling`: Counter: upscaling

- On the page: The upscaler drawing now: its name and mode, and the sizes the world is drawn
  at and rebuilt to. Off and the window's size while nothing upscales.
- In full: The upscaler that draws now: its name and mode, the size the world is drawn at
  and the size it is rebuilt to (with SGSR 2 or FSR 3.1 from its mode, with DLSS the size DLSS chose),
  and with DLSS the model asked for. Reads Off and the window's size while nothing upscales,
  also when the upscaler asked for cannot run on this computer. Follows a change within a
  frame or two, showing the upscaler without sizes until then.
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-version`: Counter: version

- On the page: The NVForever version and whether it is an official release or a local or
  fork build: last in the frame rate counter, first in the text overlay.
- In full: The build's version (with a nightly's build id) and who made it, on by default:
  official release or official nightly (the project's own release or nightly workflow made
  it), fork build (another repository's copy of those workflows, named in the text overlay),
  or local build (built anywhere else, so it may hold changes of its own). The counter's last
  row reads `NVF 0.9.2 official release`; the text overlay's first line `NVForever 0.9.2
  (official release)`, with the commit when the build knows it. It is the check the player
  reports and the benchmark results read (`nvf_build::provenance`, #5092). Not greyed while
  the counter is off: the text overlay follows it too. A benchmark's own overlay leaves it
  out. Self-reported by the build, so a label, never proof a build is genuine.
- Registered in `engine/nvforever/src/settings.rs`

### `fps-counter-low`: Counter: last figure

- On the page: The frame rate row's last figure, over 10 seconds: 1% low (the mean of the
  slowest hundredth of frames) or the slowest frame.
- In full: The frame rate row's last figure, over the last 10 seconds: 1% low, the mean of
  the slowest hundredth of the frames; Slowest frame, the single slowest.
- Registered in `engine/nvforever/src/settings.rs`

## Audio › Volume

### `volume-master`: Master

- On the page: How loud all sound is: each volume below is a part of this one.
- Registered in `engine/nvf-play/src/audio_out.rs`

### `volume-music`: Music

- On the page: The music of the place you are in and the main menu's theme.
- Registered in `engine/nvf-play/src/audio_out.rs`

### `volume-footstep`: Footstep

- On the page: Footsteps, jumps and landings, yours and everyone's.
- Registered in `engine/nvf-play/src/audio_out.rs`

### `volume-voice`: Voice

- On the page: Spoken lines: conversations and what people say around you.
- Registered in `engine/nvf-play/src/audio_out.rs`

### `volume-effects`: Effects

- On the page: Every other sound: weapons, impacts, menus, doors and the sounds of places.
- Registered in `engine/nvf-play/src/audio_out.rs`

### `volume-radio`: Radio

- On the page: Radio stations, from the Pip-Boy and from radios in the world.
- Registered in `engine/nvf-play/src/audio_out.rs`

## Audio › Sound

### `music`: Play Music

- On the page: On: the music of the place you are in and the radios' songs play. Off: they
  are silent and go on unheard; radio talk is still heard.
- Command-line switches: `--no-music`
- Registered in `engine/nvf-play/src/music.rs`

### `voice`: Dialogue voice

- On the page: On: lines are spoken. Off: they are silent from the next line on, and still
  last as long as their sound.
- Command-line switches: `--no-voice`
- Registered in `engine/nvf-play/src/voice.rs`

### `reverb`: Reverb

- On the page: World sounds echo as the place you are in does (a cave, a hall, a small
  room). Off: they do not.
- Command-line switches: `--no-reverb`
- Registered in `engine/nvf-play/src/audio_out.rs`

### `voice-reverb`: Voice reverb

- On the page: What people say around you echoes in the place you are in, as Reverb does for
  world sounds. Conversations stay dry.
- In full: What people say around you echoes in the place you are in, up to the end of each
  line, as Reverb does for world sounds. Conversations stay dry.
- Registered in `engine/nvf-play/src/audio_out.rs`

### `sound-occlusion`: Sound occlusion

- On the page: Sounds behind walls, floors and closed doors are quieter and duller, as if
  heard through them. Off: every sound is heard as if in plain view.
- Off by default.
- Command-line switches: `--sound-occlusion`
- Registered in `engine/nvf-play/src/audio_out.rs`

## Controls › Input

The Controls tab's own rows (Input Device, Automatic Input Switching and Rumble here; Invert
Y and the sensitivities under Look; the controls under Movement, Combat, Actions and
Hotkeys) have no key in `[Settings]`; each entry says where NVForever.ini keeps it. They are
in `engine/nvf-play/src/pause.rs` (`row_note`, `AUTOMATIC_INPUT_NOTE`) and
`engine/nvf-play/src/bindings.rs`; docs/design/controller.md, docs/design/settings-page.md
§4. None of these rows has a command-line switch.

### Input Device

- On the page: Enter or a click: work the controls with the keyboard and mouse or with a
  controller. Kept as "Input Device" in [Controls] of NVForever.ini.
- In full: with a controller the left stick moves, the right stick looks, Start opens the
  pause menu, and in menus the D-pad, A and B are the arrow keys, Enter and Esc.

### `button-style`: Button style

- On the page: The names and pictures of the controller's buttons in prompts and hints.
  Auto: a PlayStation's when the controller says it is one, else an Xbox's.
- In full: Which names and pictures the controller's buttons go by in prompts, menu hints
  and the Controls tab. Auto: a PlayStation controller's (Cross, Circle, Square, Triangle,
  L1, R2, Select…) when the controller in use says it is one, else an Xbox controller's.
  Xbox or PlayStation: always those. The INI keeps the Xbox names either way.
- Registered in `engine/nvf-play/src/pad.rs`

### Automatic Input Switching

- On the page: On: a controller button, stick or trigger selects Controller; a key or mouse
  click selects Keyboard and Mouse (mouse motion does not). Off: choose Input Device yourself.
- In full: a controller button, or a stick or trigger past its dead zone, selects Controller;
  a key or mouse click selects Keyboard and Mouse. First release the current device's buttons
  and centre its sticks and triggers, then press again to switch on a later frame. Only the
  switching press is ignored; later holds and repeats and all releases work. Mouse motion does
  not switch. Off: choose Input Device by hand. Kept in [Controls] of NVForever.ini.

### Rumble

- On the page: A or a click: the controller shakes when you fire, take damage, land a hard
  fall or an explosion goes off near you. Kept as "Rumble" in [Controller].
- In full: harder for a heavier weapon. Kept in [Controller] of NVForever.ini.

### Hold time

- On the page: Left/Right or A: how long a button is held before a Hold binding acts. Kept
  as "Hold Time" in [Controller].
- In full: 0.25, 0.3, 0.4 (the default), 0.5, 0.6 or 0.8 seconds, for every Hold binding
  the player makes ("Hold X"); the holds built into another control (holding Menu Mode for
  the light) keep their own times. With a controller only. docs/design/controller.md §2a.

### Double-tap window

- On the page: Left/Right or A: how soon the second press of a Double-tap binding must come.
  Kept as "Double Tap Window" in [Controller].
- In full: 0.2, 0.25, 0.3 (the default), 0.35, 0.4 or 0.5 seconds from the first press to
  the second. A press sharing its button with a double tap acts when the window ends. With
  a controller only.

### Combo window

- On the page: Left/Right or A: how far apart a combo's two buttons may go down, in either
  order; a button in a combo waits this long. Kept as "Combo Window" in [Controller].
- In full: 50, 75, 100 (the default), 125, 150 or 200 milliseconds. Two buttons of a combo
  that go down within it, in either order, act as the combo only; neither button's own
  binding acts. Any button that is part of a combo waits this long before its own binding
  acts (Sneak on LB with LB + RB bound), or acts late when let go sooner. With a controller
  only. docs/design/controller.md §2a.

### The controller's bindings and split holds

- A controller row binds a press, a hold, a double tap or a combo by the gesture made (A on
  the row, then the gesture; Start cancels), kept in [Controller] as `A`, `Hold X`,
  `Double Y` or `LB + A`. Overlapping bindings are kept and warned of in the row's note.
- With a controller, Toggle Light stands under Actions after Menu Mode, Holster Weapon
  under Combat after Ready Item, Grab (Hold) after Activate and Orbit Camera after Toggle
  POV (Actions), Weapon Wheel last under Hotkeys; each reads "Hold B (Menu Mode)" and the
  like until bound elsewhere. With the keyboard Toggle Light and Holster Weapon stay with
  the Tweaks keys and the other three have no row. docs/design/controller.md §2a.

## Controls › Look

### Invert Y

- On the page: Enter or a click: look up and down the other way round (the mouse and the
  right stick). Kept as "Invert Y" in [Controls].
- In full: kept in [Controls] of NVForever.ini.

### Mouse Sensitivity / Stick Sensitivity

- On the page: Left/Right or a click on the meter: how far the view turns as the mouse moves
  (how fast the right stick turns it), between the least and the most, as a part of the
  game's. Kept as "Mouse Sensitivity" in [Controls] ("Stick Sensitivity" in [Controller]).
- In full: a step is about a tenth. The mouse's value is kept as radians a mouse count.

### Vertical Sensitivity

- On the page: Left/Right or a click on the meter: how far (how fast, with the right stick)
  the view turns up and down, as a part of how it turns left and right.
- In full: 100% is the same as left and right, as the game has it. Kept as "Mouse Vertical
  Sensitivity" in [Controls] and "Stick Vertical Sensitivity" in [Controller] of
  NVForever.ini.

### Match Hip-Fire Speed

- On the page: Enter or a click: match dead-center pixel velocity while aiming using Monitor Distance 0% (scales with weapon and scope wheel zoom). Disables Aim Sensitivity.
- In full: each device's own On/Off switch above Aim Sensitivity. When on, angular look while aiming scales by `tan(current_vfov / 2) / tan(base_vfov / 2)` (tracking iron sights, scopes, and `Wheel Zooms Scopes` notches) and greys out the Aim Sensitivity slider while preserving its percentage. Kept as "Mouse Aim Pixel Velocity Match" in [Controls] and "Stick Aim Pixel Velocity Match" in [Controller] of NVForever.ini.

### Aim Sensitivity

- On the page: Left/Right or a click on the meter: how far the view turns as the mouse moves
  (how fast the right stick turns it) while you aim down the sights or through a scope,
  between the least and the most. 100%: as without aiming.
- In full: each device's own, on the same steps as the sensitivities (5% to 300%), disabled while Match Hip-Fire Speed is on. It
  follows the aim's zoom: the chosen speed once the view is zoomed in (down the sights, or a
  scope up), the unzoomed look with no zoom, in step while the view zooms in or out. Aiming
  with a gun that does not zoom (no Sight FOV), blocking with a melee weapon, and the hip look
  are left as they are. Kept as "Mouse Aim Sensitivity" in [Controls] and "Stick Aim Sensitivity" in
  [Controller] of NVForever.ini [design: owner 2026-11-15].

## Controls › Aim Assist

### `aim-assist`: Aim assist

- On the page: Controller only. On: the right stick turns slower over a nearby hostile, and
  aiming down the sights pulls the view onto one near the crosshair.
- In full: Controller only, never the mouse. On: the right stick turns slower while the
  crosshair is on a nearby hostile, and aiming down the sights turns the view onto one near
  the crosshair for a moment. Off: neither.
- Registered in `engine/nvf-play/src/aim_assist.rs`

### `aim-slowdown`: Aim slowdown

- On the page: How much slower the right stick turns while the crosshair is on a nearby
  hostile (0: not at all).
- Registered in `engine/nvf-play/src/aim_assist.rs`

### `aim-lock`: Aim lock-on

- On the page: How hard aiming down the sights turns the view onto a hostile near the
  crosshair (0: not at all). Push the right stick away to break it.
- Registered in `engine/nvf-play/src/aim_assist.rs`

## Controls › Movement, Combat, Actions and Hotkeys

Each control is one of the Controls tab's own rows (`controls:bind:` and its name in
`SECTIONS`), under Movement, Combat, Actions or Hotkeys, in that order. The two entries
below cover them all.

### A control (keyboard and mouse)

- On the page: Enter or a click: bind a new key or mouse button to the control (a control
  that had it gets the old one). Delete clears both.
- In full: a key replaces the control's key, a mouse button its mouse button. Kept under the
  control's name in [Controls] of NVForever.ini. Sprint (NVForever's own, at the end of
  Movement) is greyed and cannot be rebound while its NVF Features › Advanced Movement switch
  is off; its note says so. It has no key until the player binds one, and Run keeps Left
  Shift whether Sprint is on or off; a key bound to Sprint that another control has is
  swapped as for any two controls (`sprint` under NVF Features › Gameplay below; #3000, the
  maintainer's decision on #3002). Vanity Camera (NVForever's own, under Actions after Toggle
  POV) acts on a double tap of its key and is greyed the same way while Gameplay › Camera ›
  Vanity camera on a key is off. Its key is Grab's, Z, until it is bound elsewhere: binding
  Grab elsewhere takes it along, the two never swap with each other, and binding Vanity Camera
  away from Grab's key leaves the control that had the new key with none (`vanity-camera-key`
  above; #6536).

### A control (controller)

- On the page: A or a click: bind a new controller button to the control (a control that had
  it gets the old one). X or Delete clears it.
- In full: kept under the control's name in [Controller] of NVForever.ini.

## Controls › Movement

The movement controls are the tab's own rows (above); after Sprint's stands its mode.

### `sprint-mode`: Sprint mode

- On the page: Hold: sprint while the Sprint control is held. Toggle: a press sprints until
  you press it again, stop going forward, aim, attack, reload, sneak or run out of AP.
- In full: Hold (the default) sprints while the Sprint control (its key, or its controller
  button) is held, as before. Toggle: one press starts the sprint and it keeps going with
  the control let go, until the control is pressed again or anything that stops a sprint
  ends it (the keys not going ahead, aiming, attacking, reloading, sneaking, no AP left,
  a hotkey swap, over-encumbered, in water); then it waits for a new press and never comes
  back by itself. A press while one of those holds does nothing. Greyed while Sprint
  (`sprint`, NVF Features › Gameplay) or its Global Toggle is off (#6634).
- Registered in `engine/nvf-play/src/sprint.rs`

## Controls › Combat

The combat controls are the tab's own rows (above); after Block stands how aiming goes.

### `aim-down-sights`: Aim down sights

- On the page: Hold: aim while the Block control is held, as in the original. Toggle: with a
  gun out, a press aims and the next stops; blocking stays held.
- In full: Hold (the default): you aim down the sights while Block (right mouse button, left
  trigger) is held, as in the original. Toggle: with a gun drawn, a press of Block aims and
  the next press stops. The aim also stops by itself when the weapon is put away or swapped,
  when you sprint, open the weapon wheel or V.A.T.S., a menu, a conversation or the Pip-Boy,
  or a script takes your controls; a reload keeps it. Blocking with a melee weapon or your
  fists stays held either way. A controller's own Toggle row on the mobile port toggles its
  aim already, so this one leaves a controller's aim alone there.
- Registered in `engine/nvf-play/src/control.rs`

## Graphics › Quality

### `quality`: Quality preset

- On the page: Uses the game folder's low.ini to VeryHigh.ini, plus Smooth terrain (Off at
  Low, Medium, Deck). Steam Deck: High, no sun shadows. Custom: none match.
- In full: Sets the rows the original's quality presets cover to the values of the game
  folder's low.ini, medium.ini, high.ini or VeryHigh.ini: Sun shadows, Shadow filtering,
  Light glow, Mirrored reflections and the object, actor, item, shadow and grass
  distances. It also sets Smooth terrain, a row of NVForever's own that no preset file
  names [design, #2864]: Off at Low and Medium (on an integrated GPU 4 x 4 costs about 9 ms
  of a 73 ms frame), 4 x 4, the default, at High and Very High; like the row itself the
  change applies at the next start. Steam Deck [design, #3909], offered whenever high.ini
  is read: High's values with Sun shadows Off (the original casts none from the world) and
  Smooth terrain Off, the two that cost a Steam Deck's GPU most. A Steam Deck's first start
  (no NVForever.ini yet, or one marked FirstStart=1 by whatever made it) takes it, and
  Anti-aliasing SMAA (a Display row, which no preset sets); rows the command line names
  keep its values, and so do rows NVForever.ini already holds (set in the launcher before
  the first start): the preset is not taken when it holds Quality or a row the preset
  sets. Custom: those rows match none of
  them. A preset whose file is missing is not offered. Elsewhere a fresh install's default
  stays 4 x 4 whatever the Quality row reads. Every other Graphics row is in the Look by
  Quality table (`quality::TABLE`, #6473) or left out with its reason. In this first slice
  no tier lowers any of them (owner decision 2026-12-13): no tier sets a most in the
  Enhanced look, and in the Vanilla look every effect's most is Off, where the effects
  already are. The table's second slice sets the caps for Low, Medium and Steam Deck.
  Anti-aliasing and the upscaler keep their own rows (Display); the Enhanced effects row is
  gone since the menu overhaul.
- More: docs/spec-notes/quality-presets.md
- Registered in `engine/nvforever/src/quality.rs`

## Graphics › Shadows

### `sun-shadows`: Sun shadows

- On the page: The sun's shadows: Off, Performance (cheaper outdoors; moving shadows update
  at half the frame rate) or Quality. The original casts none from the world.
- In full: The sun's shadows, out to --shadow-distance: Off; Performance (the shadow maps
  drawn every other frame in three cascades, the farthest every fourth, trees casting
  shadows only near you, the first-person arms taking the world's shadows: saves frame time
  outdoors, shadows of moving things update at half the frame rate); or Quality (four
  cascades, the farther ones drawn less often). The original casts none from the world.
  Quality by default in the game.
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest choice.
- Command-line switches: `--shadow-distance`, `--sun-shadows`, `--no-sun-shadows`
- Registered in `engine/nvforever/src/settings.rs`

### `shadow-filter`: Shadow filtering

- On the page: How the sun's shadow edges are softened: Fast (harder, cheapest), Smooth (as
  vanilla) or Temporal (grainy unless Anti-aliasing is TAA).
- In full: How the edges of the sun's shadows are softened: Fast (hardware 2x2, harder
  edges, cheapest), Smooth (as vanilla) or Temporal (soft but grainy unless Anti-aliasing is
  TAA). Under Physical lighting, Fast also keeps the sun's shadows off the softer
  contact-hardening edges that lighting gives them otherwise.
- Android launcher play defaults to Smooth and respects saved choices. The Battery
  mobile preset selects Fast. Balanced and Quality select Smooth.
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest choice.
- Command-line switches: `--graphics-only` (`shadow-filter-hardware`, `shadow-filter-temporal`)
- Registered in `engine/nvforever/src/settings.rs`

### `shadow-resolution`: Shadow resolution

- On the page: Size of the sun's and the flashlight's shadow maps: 4096 draws sharper
  shadows than 2048. It takes more video memory and a little frame rate.
- In full: The side of the shadow maps of the directional lights and the shadowed spot
  lights, in texels: 2048 (the default on desktop) or 4096, changed while the game runs;
  on Android its choices are 1024 (the default) or 2048 (`[design, #7981]`). They share
  one texture: the sun's cascades, the first-person arms' shade light (on Quality) and the
  flashlight while it is on. On Sun shadows Quality the cascades are laid out for the size:
  with 4096 and Longer sun shadows they end at 1,500, 3,500 and 7,000 of the default 8,000
  units (blended over a wider band) and stay sharp near the player; with 4096 alone at
  1,500, 2,400 and 4,800; with 2048 nearer (700, 2,000 and 5,000). By arithmetic 4096
  takes about 240 MiB more video memory on Quality by day in first person (five layers of 64 MiB against 16 MiB),
  144 MiB more on Performance, and 48 MiB more again with the flashlight on. No quality
  preset sets this row.
- A list of its two choices, kept in the INI by name (2048 or 4096 on desktop; 1024 or
  2048 on Android); an older slider number in the INI still loads as the nearest choice,
  and an existing Android INI holding `4096` falls back to the first choice (`1024`).
- Registered in `engine/nvforever/src/settings.rs`

### `shadow-distance`: Shadow distance

- On the page: How far from you the sun casts shadows, as a part of the farthest shadow
  distance; 0%: none.
- Shown as a list since the menu overhaul; an older slider number in the INI still loads as
  the nearest choice. Its choices: 0% to 100% in 20% steps; 0% casts no sun shadows.
- Registered in `engine/nvforever/src/settings.rs`

### `fine-shadows`: Longer sun shadows

- On the page: On: the sun's shadows reach half as far again as the shadow distance. Costs a
  little frame rate.
- Command-line switches: `--shadow-distance`, `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `no-interior-sun-shadows`: No sun shadows indoors

- On the page: On: in a room with its own light the sun casts no shadows, which saves frame
  time. Off keeps them. Whether the original casts them indoors is not known yet.
- In full: In an interior with lighting of its own (XCLL or a lighting template) the sun's
  light is the cell's directional light. Off (the default) it casts the day's shadow cascades
  there, as before; On it casts no shadow maps indoors, which saves the cascades' culling and
  drawing in every interior (#5246's trace: 2.1% + 5.1% of the CPU on the Lucky 38's casino
  floor, 0.17 ms of GPU in Doc Mitchell's house). The cell's directional light then lights
  every surface facing it unshadowed; lamps keep their own shadows and contact shadows stay.
  Off by default until observer check #101 says whether the original shadows from that light
  [design: maintainer 2026-12-13]. Greyed while Sun shadows is off. No quality preset sets
  this row.
- Registered in `engine/nvforever/src/settings.rs`

### `cloud-shadows`: Cloud shadows (experimental)

- On the page: On: the weather's clouds cast soft shadows that drift over the land, only
  where the cover is heavier than around it. Still being tuned. Not in the original.
- In full: The weather's cloud layers, as the sky draws them (both weathers during a
  change), are composed into one transmittance image that darkens the sun's (and at night
  the moon's) direct light where it falls, projected along the light from a plane high
  above the ground and drifting with the wind. The image is relative to its own clearest
  part (its 90th percentile reads fully lit), so even cover, an overcast sky, casts nothing
  and only the patches heavier than the rest darken. Ambient light, lamps, fog and
  reflections are left alone. Experimental: off by default and in every preset; its
  strength, size, height and the relative rule's reference are not calibrated yet. Switching it rebuilds the world's material pipelines (Continue waits for
  them). Works with Sun shadows off too.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/sun-visibility.md
- Registered in `engine/nvforever/src/settings.rs`

### `terrain-shadows`: Terrain shadows (experimental)

- On the page: On: at a low sun, hills and mountains shade the land beyond the reach of the
  sun's shadows. Still being tuned. Not in the original.
- In full: A height map of the land around you (32 by 32 cells, 256 units a texel), and a
  coarser one of the whole vista (128 by 128 cells, about 3 km each way, raised by the distant
  object blocks: mesas, cliffs, large buildings), are
  marched towards the sun on the GPU into shadow-height maps, which darken the sun's (and
  at night the moon's) direct light on everything below a ridge's shadow, softened with the
  ridge's distance. Near you the sun shadows already show the land's own shadows, and the
  darker of the two counts; beyond their reach the terrain's shade alone, and object
  shadows end where the sun shadows end, as with the row off. Ambient light,
  lamps, fog and reflections are left alone. Experimental: off by default and in every
  preset; its softness and its bias against speckle on slopes are not tuned yet. Switching
  it rebuilds the world's material pipelines (Continue waits for them). Works with Sun
  shadows off too.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/terrain-shadows.md, docs/design/sun-visibility.md

### `screen-space-shadows`: Screen-space shadows (Bend)

- On the page: On: wave-parallel Bend screen-space shadows for the sun add crisp contact shadows on grass, rocks, clutter and distant detail.
- In full: Runs Bend Studio's wave-parallel screen-space shadow raymarch on the depth prepass (between the prepass and main pass, single-sampled or MSAA sample 0, ignoring squeezed first-person weapon depth) and multiplies the outdoor sun's direct shadow in both display-value and Physical PBR lighting. On in `--graphics enhanced`, off in `vanilla`.
- Command-line switches: `--graphics`, `--graphics-only`, `--screen-space-shadows`
- Registered in `engine/nvforever/src/settings.rs`

### `light-shadows`: ALCS (experimental)

- On the page: ALCS (All Lights Cast Shadows): lamps, fires and spot lights cast shadows
  in the shadow distance; Performance casts fewer. Costs frame rate. Not in the original.
- In full: ALCS stands for All Lights Cast Shadows; the row was called ALC shadows until
  2026-11-24 and Lamp shadows until 2026-11-19. The INI key `light-shadows`, the switch
  `--light-shadows` and the log lines starting `light shadows:` keep the old name, so saved
  settings, scripts and the smoke scenarios go on working. Off (the default), Performance
  or Quality, as Sun shadows. Every drawn placed light whose light reaches within the sun's
  shadow distance (the Shadow distance and Longer sun shadows rows) casts, nearest first,
  up to 32 lights on Quality and 16 on Performance; grass fires' lights and lights a script
  attached count among them. Muzzle flashes and explosions cast too, apart from them: the
  nearest whose light reaches within 3,000 units (about 43 m) and into view, 2 at once on
  Quality and 1 on Performance, each drawn in the frame it appears. A light's maps are
  drawn when it starts casting and then kept; a part of them is drawn again in the frame
  something there moved more than about 7 mm (a shape, or any joint of an actor), appeared
  or vanished, all of them once the light itself moved that far. Up to 8 lights redraw in
  a frame on Quality, 3 on Performance, those that waited longest first, so a moving
  thing's shadow moves with it. The world and your body cast, the first-person arms do
  not; what lies within 8 units of a light casts nothing from it, and lamp housings, shades
  and bulbs cast none from their own light. Quality also gives the point lights' shadows
  soft edges (sharp where a thing touches the surface, a little softer away from it, by the
  lamp's size: a candle's or a bare bulb's crisper than a shade's or a chandelier's; never
  so wide that a shadow loses its shape) and, while TAA,
  FSR or DLSS is on, small contact shadows where things touch; Performance smooths the
  edges by a fixed width. A point light's maps are in two sizes on Quality: the 8 lights
  nearest the camera take 1024², the rest 512²; a light changes size as you move, drawn anew
  in that frame. On Performance all are 512² (1024² with Shadow resolution 4096). The video
  memory is logged at the start (`light shadows: … cast`): about 0.25-0.3 GB on Performance
  and 0.6-0.9 GB on Quality, the static shadow cache included [observed: #8276, Novac and
  Lucky 38 at night]. The pools never grow past the mode's lights: lamps fading out give
  their maps up to those arriving. When the game's GPU memory nears its budget, no more
  lamps cast than the room left fits, and if it stays over the budget the row is lowered
  (Quality to Performance, then Off) before the anti-aliasing (#8276). Under a loading screen every casting
  light's maps are drawn before play, those in view first, within 3 seconds. The flashlight
  casts as before.
  A lamp's shadow weighs 1.1: where a lamp is blocked in full the place loses that lamp's
  light and a tenth of it more, off the cell's ambient light and the other lamps there
  (light_shadows.rs `SHADOW_STRENGTH`).
  The original's placed lights cast none [design].
- A list kept in the INI by name (`Off`, `Performance`, `Quality`).
- Command-line switches: `--light-shadows`
- More: docs/design/graphics-enhanced.md §3.17
- Registered in `engine/nvforever/src/settings.rs`

## Graphics › Lighting and Effects

### `ambient-occlusion`: Ambient occlusion

- On the page: Creases, corners and the ground under things darken by how enclosed they are:
  Off, Performance (cheaper, a little grainier) or Quality. Not in the original.
- In full: Screen-space ambient occlusion from the depth, on the ambient light, on the lamps
  that cast no shadow and by half on those that do (the flashlight, the ALC shadows row's
  lamps), and on the lamps' highlights (a shiny surface no longer glints in a crease as in the
  open): Off; Performance (one slice direction a pixel instead of two: half the horizon march,
  the same denoise); or Quality (ground-truth ambient occlusion, 2 slices x 4 steps a side at
  half resolution, depth-aware denoise). Under TAA, FSR or DLSS its sample pattern moves each
  frame, so what the denoise leaves on leaves and outlines is averaged away. Quality in the
  enhanced look.
- Shown as a list since 2026-11-19; an INI written while it was an on/off switch (`1`/`0`,
  true/false, on/off, yes/no) still loads as Quality or Off.
- Command-line switches: `--graphics`, `--ambient-occlusion`, `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `volumetric-clouds`: Volumetric clouds (experimental)

- On the page: The weather's clouds drawn with depth and lit by the sun: Off, or
  Performance, Normal or High. A prototype. Not in the original.
- In full: The weather's own cloud layers, as Cloud shadows composes them, become a
  layer of cloud with thickness above the world, worked out per pixel: lit by the weather's
  sunlight (by night its night light, from the moon), bright toward the sun, darker
  underneath, coloured by the weather's cloud colours, fading into the sky toward the
  horizon. Thick cloud hides the sun and the moon. The clouds follow the weather's cover,
  drift and transitions, and Cloud shadows on the ground, where that row is on, are theirs while they
  are drawn. High draws them into a buffer of two
  fifths of the render size, Normal a third, Performance a quarter; Normal and Performance
  also look for cloud along each ray at twice the spacing. A prototype. The water's
  reflection, the scope's lens and a mod's extra cameras keep the weather's flat clouds while
  it is drawn. With Cloud shadows on, switching it rebuilds the world's material pipelines.
  Off in every preset; not in the original. Outdoors only.
- Shown as a list since 2026-11-23; an INI written while it was an on/off switch (`1`/`0`,
  true/false, on/off, yes/no) still loads as Normal or Off.
- Command-line switches: `--graphics-only` (`volumetric-clouds` is Normal;
  `volumetric-clouds-performance`, `volumetric-clouds-high`)
- More: docs/design/graphics-enhanced.md §3.23, docs/design/volumetric-medium.md
- Registered in `engine/nvforever/src/settings.rs`

### `cloud-height`: Cloud height

- On the page: How high the volumetric clouds float: higher, they look smaller and more of
  them show. Physical lighting only. Not in the original.
- In full: Default, High, Higher or Highest: the base of the volumetric clouds drawn under
  Physical lighting stands 1, 1.5, 2.5 or 4 times as high over the land as before the row
  (Default is the picture as before). The clouds keep their size, so higher ones look smaller
  from the ground and more of them are in view; their shadows on the ground, their light,
  the lightning in them and their reflection in water move with them. A change eases in over
  a second and a half while the clouds are drawn. It does not move the clouds drawn without
  Physical lighting, so it is greyed while they are not drawn: "Needs Volumetric Clouds."
  while Volumetric clouds is Off. In the game Physical lighting counts as this run has it: a
  run started with it keeps the row free, even with the Physical lighting row turned off
  since. A run started without it: "Needs Physical Lighting." while that row is off,
  otherwise "After a restart (Physical Lighting)". A material pack is not needed. The
  launcher greys it while either row is off. The steps were chosen from
  stills at a plain and on a peak (14 Dec 2026) [design]. Not in the original.
- Kept in the INI by name (`cloud-height=Higher`); no command-line switch.
- More: docs/design/graphics-enhanced.md §3.23 ("Cloud height")
- Registered in `engine/nvforever/src/settings.rs` (engine/nvforever/src/cloud_height.rs)

### `light-shafts`: Sun shafts

- On the page: On: sunlight streams past what stands in front of the sun, stronger the
  hazier the weather's fog. Not in the original.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `heat-haze`: Heat haze (experimental)

- On the page: On: the far ground near the horizon shimmers slightly on hot, clear days, by
  the sun and the weather. A prototype. Not in the original.
- In full: On: beyond about 6,000 units, close to the horizon, the picture is moved a pixel
  or two up and down by a slowly rising pattern that drifts with the wind; as strong as the
  sun is high (a little stronger in the afternoon) and the weather's sunlight bright, its
  air calm and free of haze; none at night, indoors or in rain or snow. The base game's
  overcast is not told from clear yet. Near things, the weapon and the HUD stay sharp. Off
  in both presets; not in the original.
- Command-line switches: `--graphics-only`

### `desert-haze`: Desert haze (experimental)

- On the page: On: a thin dust haze thickens with distance and toward the ground, warmer
  toward the sun, as far as the weather's fog allows. Not in the original.
- In full: On: a dust haze is added to the weather's own distance fog, worked out per
  pixel in the fog itself: thicker with distance and toward the ground under the camera,
  warmer looking into the sun by day. A clear weather gets all of it, a short or dense fog
  (a hazy weather, a dust storm) none; a weather with a very far fog a thinner one. Off in
  every preset; not in the original. Outdoors only.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.16
- Registered in `engine/nvforever/src/settings.rs`

### `aerial-perspective`: Aerial perspective (experimental)

- On the page: On: far land takes on the sky's colours with distance, bluer at noon, warmer
  at dusk, brighter toward the sun, inside the weather's fog. Not in the original.
- In full: On: the weather's own distance fog fades far land toward the sky colour behind it
  (its horizon and lower-sky colours) instead of the one fog colour, each colour channel at
  its own pace set by the sky's hue (a blue sky fogs blue in first, a dusk sky warm), and
  toward the weather's sun colour looking into the sun by day. The amount of fog stays the
  weather's; a short or dense fog (a hazy weather, a dust storm) is left as it is. Off in
  every preset; not in the original. Outdoors only.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.18
- Registered in `engine/nvforever/src/settings.rs`

### `night-sky-detail`: Night sky detail (experimental)

- On the page: On: stars twinkle a little, more near the horizon; the moon gets a glow and
  lights the clouds facing it, wider in hazy weather. Not in the original.
- In full: On: each star's light rises and falls a little, smoothly, one to four times a
  second, hardly at all overhead and most near the horizon, a little more in hazier air; a
  soft glow surrounds the moon, in the weather's night light colour, wider and a little
  stronger the hazier the weather's fog, and the clouds near the moon take some of its light.
  The glow and the moonlit clouds follow the moon's phase (none at the new moon) and show only
  while the moon does; nothing by day or indoors. Built from the climate's own stars and
  moon and the weather's own colours and fog, so mods' skies work too. Off in every preset;
  not in the original.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.19
- Registered in `engine/nvforever/src/settings.rs`

### `volumetric-light`: Volumetric light (experimental)

- On the page: On: sunlight and moonlight show in the air as rays and a glow toward a low
  sun. An addition of NVForever's.
- While it is on at a strength above 0, Sun shafts are greyed on the game's page (they give way to it where
  it draws). A prototype. Outdoors only, by the sun by day and by
  the moon at night (nothing at night in a climate without one), in the main view only. Best
  with Cloud shadows and Terrain shadows on. Off in every preset; not in the original.
- Command-line switches: `--graphics-only`
- More: docs/design/volumetric-medium.md
- Registered in `engine/nvforever/src/settings.rs`

### `volumetric-light-strength`: Volumetric light strength

- On the page: How strongly the light in the air brightens lit air and darkens shaded air:
  100% is the look as tuned, 0% none.
- 0 % to 200 % in steps of 10 %, 100 % by default; greyed while Volumetric light is off.
- Registered in `engine/nvforever/src/settings.rs`

### `physical-pbr`: Physical lighting (experimental)

- On the page: On: light, sky, fog and exposure follow physical rules instead of the
  original's display values. Takes effect at the next start. Not in the original.
- In full: The world is lit with Oren-Nayar diffuse and Cook-Torrance GGX specular with
  Schlick Fresnel, lamps fall off with the square of the distance, the sky lights everything
  as image-based light, the game's fog fades into the physical sky's horizon, the picture
  tonemaps with Tony McMapface, and exposure and bloom are tuned for linear light. Read at the
  start: the row changes the next start's lighting. Off by default and in every preset;
  the original's display-value lighting stays the default look. The volumetric clouds and
  Volumetric light run with it, lit by the same sun and sky. With a material pack and
  Reflections on authored materials, every surface keeps the sky's light, the pack's
  materials keep their reflections, and every other surface reflects a blurred sky (the
  sky's diffuse light along the reflection) in place of the sky's sharp reflection; without
  a pack the sky's light, its reflection too, reaches every surface. Outfits and armour
  without a pack's materials are shaded as leather, cloth or metal by their texture's path
  and their normal map's specular mask (the game's own maps), buckles and metal plates
  metallic; their cloth sheen comes with Subsurface scattering. Works without a
  material pack: surfaces keep the game's own textures, and the sky, clouds, air and
  exposure are the same. The start line in the log says whether a pack (any file under
  `textures\pbr\`, loose or in an archive) is there:
  `physical PBR: on (material pack under textures\pbr\)` or
  `physical PBR: on (no material pack: the game's own textures)`.
- Command-line switches: `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.25

### `subsurface-scattering`: Subsurface scattering (experimental)

- On the page: On: skin lets light through; eyes look wet, hair and outfits sheen. Needs Physical lighting and
  a restart. Not in the original.
- In full: Skin takes pre-integrated scattering with per-vertex curvature and a warm shadow
  edge, and its diffuse light is blurred on the screen; eyes take a cornea clear coat, iris
  depth and lid occlusion; hair takes a strand BSDF along the texture's painted strands;
  outfits and armour (shaded as leather, cloth or metal by Physical lighting itself) take
  a cloth sheen (the game's own maps: no material pack needed).
  Greyed while Physical lighting is off.
  Read at the start. Off by default and in every preset.
- Command-line switches: `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.26

### `ssgi`: Screen-space bounce light (experimental)

- On the page: On: sunlit surfaces, signs and lamps bounce one hop of coloured light onto
  nearby walls, ceilings and ground seen on screen. Costs frame rate. Not in the original.
- In full: One bounce of indirect light is gathered on the screen from the lit picture and
  the depth, denoised, and added before bloom; weaker indoors. Only what is on the screen
  bounces. Switches at once. Off by default and in every preset.
- Command-line switches: `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.27

### `rt-bounce-light`: Ray-traced bounce light

- On the page: On: light bounces around rooms; outdoors only with its own row on (not with
  Physical lighting yet). Needs ray tracing. Takes effect at the next start.
- In full: Lamp and Pip-Boy light bounce around rooms. Indoors, each room's bounce light is
  solved on the GPU by ray tracing under its loading screen (the screen waits for it up to 1.5
  s, else the visit keeps the stock light), and a lamp switched, moved or recoloured, or the
  Pip-Boy light, lights the room again in play. Outdoors, with Bounce light outdoors on, a
  grid around the camera measures how much of the sky each spot sees and takes the sky's light
  away where it is hidden (alleys, porches, under roofs); not under Physical lighting yet.
  Needs a GPU and driver with ray queries (on one without them the four rows say so from the
  first start, #8342); short of a limit, the run
  keeps the stock light and the row says the reason for the rest of the run (nothing is saved
  of it): while on it can still be turned off, and once off it is greyed, so it cannot be
  turned on again on that GPU (the same for the other three rows). On AMD integrated graphics
  under Windows the four rows say `Off on this graphics driver (known crash)` from the first
  start (#8069); their note, in place of the row's own, names `rt-ignore-known-crash=1`, a
  `[Settings]` key of the file alone (no row), which admits that adapter anyway at the
  player's own risk (the game may crash). The launcher cannot tell an integrated AMD card from
  a discrete one, so on its settings page the four rows carry a line naming that rule and the
  key where it may apply: a Windows build not under Wine or Proton, the key not on, and the card
  the game will use AMD's (the one chosen on the GPU row, or under Auto every listed card AMD's);
  the rows are not greyed, and the line also shows for a discrete AMD card that is the only one
  (#8367, `nvf_settings_layout::known_crash`). Under Physical lighting it acts with Reflections on
  authored materials on or off, and leaves a pack's reflections as they are; with them on, in
  a view with the reflection cube a NIF surface that is not an authored material gets no
  indirect light under Physical lighting, hence no bounce either. Read at the start. Off by
  default and in every preset; the original has no bounce light.
- Command-line switches: `--graphics-only` (`rt-bounce-light`)
- More: docs/design/rtgi-entry.md, docs/design/rtgi-live.md, docs/design/rtgi-volume.md
- Registered in `engine/nvforever/src/rt_settings.rs`

### `rt-bounce-light-outdoors`: Bounce light outdoors

- On the page: On: alleys, porches and spots under roofs get less of the sky's light. Not
  with Physical lighting yet. Takes effect at the next start.
- In full: The exterior part of Ray-traced bounce light, opt-in: off by default and in every
  preset, and turning Ray-traced bounce light on leaves it off until it is turned on here
  (owner decision 2026-12-11 on #4992); off, the bounce light acts indoors only. Greyed while
  Ray-traced bounce light is off, while Physical lighting is on (its light loop keeps the sky's own light
  outdoors, so the grid is not run there), and with the reason when the device refused it, or
  refused Ray-traced bounce light, in this run (while off: an On row can still be turned off);
  on a device with no ray queries, from the first start. Read at the start.
- Command-line switches: `--graphics-only` (`rt-bounce-light-outdoors` turns it on, with
  `rt-bounce-light`; the older `no-rt-bounce-light-outdoors` is still taken and changes nothing)
- More: docs/design/rtgi-volume.md "The exterior window"
- Registered in `engine/nvforever/src/rt_settings.rs`

### `rt-bounce-look`: Bounce light look

- On the page: Softer and Pronounced deepen the shade under ledges; with Physical lighting
  they make the bounce stronger instead. Takes effect at the next start.
- In full: Faithful (the default) is the bounce light as first tuned and keeps each room's
  balance. Softer and Pronounced let sheltered surfaces lose more of the cell's ambient light,
  keep the bounced light's
  hue, and add short ray-traced contact shadows under overhangs (the counter's lip, shelves),
  traced at half resolution; Pronounced traces five rays where Softer traces three, and
  makes the Pip-Boy light's bounce 40% stronger. The contact rays use the same traced scene
  as Ray-traced lamp shadows, which they build without casting lamp shadows unless that row
  is on too. Under Physical lighting the look sets how strong the bounce light is and nothing
  else: Faithful adds the single bounce as solved, Softer twice it (about what further
  bounces would add in rooms of middling colour), Pronounced four times it; no contact
  shadows, and the Pip-Boy light's bounce scales with the rest. Greyed while Ray-traced
  bounce light is off. Read at the start.
- A list kept in the INI by name (`Faithful`, `Softer`, `Pronounced`).
- Command-line switches: `--graphics-only` (`rt-bounce-look-softer`,
  `rt-bounce-look-pronounced`)
- More: docs/design/rt-shadows.md
- Registered in `engine/nvforever/src/rt_settings.rs`

### `rt-lamp-shadows`: Ray-traced lamp shadows (experimental)

- On the page: On: up to four lamps in view cast sharp shadows indoors, traced on the GPU.
  Actors do not cast them yet. Takes effect at the next start. Not in the original.
- In full: The four lamps that light the view most each trace a hard shadow ray a pixel at
  half resolution, against the room with its doors and moved objects where they are now;
  ALCS draws no maps for those lamps. Actors cast none of these shadows yet. Needs
  Ray-traced bounce light (it traces the room the bounce light keeps); greyed while that is
  off, while Physical lighting is on (it does not act there yet), and with the reason when
  the device refused it, or refused Ray-traced bounce light, in this run (while off: an On row
  can still be turned off); on a device with no ray queries, from the first start. Read at
  the start. Off by default and in every preset.
- Command-line switches: `--graphics-only` (`rt-lamp-shadows`)
- More: docs/design/rt-shadows.md
- Registered in `engine/nvforever/src/rt_settings.rs`

### `tonemap-preset`: Tonemapping preset

- On the page: Visual look preset: tonemapping, grading, bloom, post, lighting and
  atmosphere. Default is the shipped look. Presets live in the Tonemapping folder. Not in
  the original.
- In full: Default, built-in opt-in looks (AgX Neutral, Mojave Filmic, Mojave Clarity,
  Desert Noir), and user TOML presets found in `<NVForever home>\Tonemapping\` at the start
  (docs/design/tonemapping-presets.md has the format). Applies tonemapping curve (under
  Physical lighting), colour grading, bloom/halation scaling, post effects (sharpening,
  warmth, vignette, film grain), time-of-day and interior/exterior lighting multipliers,
  eye-adaptation bias/speed, atmosphere scaling, and an optional `.cube` 3D LUT live
  without a restart. Editing an
  active preset file on disk reloads it live; Toggle Visual Preset (Controls > Additional
  Features) compares it against Default. Kept by name in `NVForever.ini`; a missing name
  falls back to Default. HDR calibration stays the display's own.
- Command-line switches: none
- More: docs/design/tonemapping-presets.md (#4690)

### `bloom`: Bloom

- On the page: On: light brighter than a sunlit white wall (the sun, lamps, windows) glows
  into its surroundings, on top of the game's own image space.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `grade`: Colour grade

- On the page: On: the picture is graded by the worldspace's, the weather's and the cell's
  image space. Off: the picture as lit, for comparisons.
- Command-line switches: `--no-grade`
- Registered in `engine/nvforever/src/settings.rs`

### `glow`: Light glow (HDR)

- On the page: On: neon, lamps, beams and fire glow softly, as the original's HDR glow does,
  as much as the place's image space asks. Bloom adds to it.
- In full: On: neon, lamps, glowing beams and fire glow softly into their surroundings, as
  the original's HDR glow does; how much follows the place's image space (the Strip's neon
  at night most). Bloom, when on, adds to it.
- Command-line switches: `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `eye-adaptation`: Eye adaptation

- On the page: On: dark views brighten after a moment, as the eye gets used to the dark, by
  the place's image space. Needs the light glow or Physical lighting.
- In full: [design, #5135] As on the page. It runs with Light glow on, or with Physical
  lighting as the game was started with (the view is HDR then); in the game the row is
  greyed only while neither holds. Known limit of the launcher: it greys the row whenever
  Light glow is off, Physical lighting or not (its shared rules cannot say "or"); the
  game's page is right.
- Command-line switches: `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `neon-glow`: Neon glow

- On the page: On: where the image space asks for a strong glow (the Strip at night) neon
  burns with a wide halo, as in the original. Needs the light glow.
- In full: On: where the place's image space asks for a strong glow (the Strip at night)
  neon tubes and signs burn with a wide halo, as in the original. Needs the light glow.
- Command-line switches: `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

## Graphics › Water

### `water-reflections`: Water reflections

- On the page: On: water the mirrored reflection does not reach (another height, interiors)
  reflects what is on the screen instead of only the sky.
- In full: The row was labelled Screen-space reflections until the reflections on authored
  materials (`screen-space-reflections`) took that name (#6151); its key and saved settings are
  unchanged.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `water-mirror`: Mirrored reflections

- On the page: On: water mirrors the world above it, as in the original, drawing the scene a
  second time. Off: it reflects the sky.
- In full: On: water mirrors the world above it, as in the original; the scene is drawn a
  second time for it while water is on screen. Off: water reflects the sky, and what is on
  the screen with screen-space reflections.
- Command-line switches: `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `water-effects`: Enhanced water effects

Sunlight shifts across shallow beds. Deeper water looks murkier from shore and
underwater, using each water type's own colours and fog distances. Selected river
stretches drift downstream, and patches of foam lap at the shore. Shots and
near-surface explosions send out waves from their points of contact. The default
graphics preset leaves the switch off. Enhanced turns it on.

- Command-line switches: `--graphics`, `--graphics-only water-effects`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

## Graphics › Detail and Distance

### `distant-lod`: Distant terrain and objects

- On the page: On: distant land, buildings and trees are drawn beyond the loaded cells
  (outdoors). Off: the world ends at the loaded cells.
- Command-line switches: `--no-lod`
- Registered in `engine/nvforever/src/settings.rs`

### `full-detail`: Full-detail scenery

- On the page: Draws buildings, rocks and cliffs out to 7 x 7 or 9 x 9 cells as full models,
  not distant forms. Costs GPU time. Not in the original.
- In full: [design, #2701] A list: Off, 7 x 7, 9 x 9; Off by default and in the vanilla
  preset, 7 x 7 in the enhanced preset (maintainer decision 2026-11-21, #3048).
  Outdoors, the full models of statics, static collections, moveable statics, doors and trees,
  and of every other reference flagged visible when distant, are drawn in the cells 3
  (7 x 7) or 4 (9 x 9) grid steps from yours, with their landscape at full resolution,
  where the distant LOD blocks stood. Draw-only: the game still loads the 5 x 5 cells it
  always does, so scripts, AI, physics, triggers and saves see no difference. Switches in
  play: cells out of the new reach fade out to the LOD, new ones stream in. Kept in the
  INI as `Off`, `7 x 7` or `9 x 9`.
- Command-line switches: `--graphics-only` (`--graphics-only full-detail-7x7`,
  `full-detail-9x9`)
- More: docs/design/graphics-enhanced.md §3.20
- Registered in `engine/nvforever/src/settings.rs`

### `distant-objects`: Distant objects

- On the page: Draws the rocks, shacks, pylons and signs the distant LOD leaves out, up to
  8 or 12 cells away. Costs GPU time. Not in the original.
- In full: [design, #3014] A list: Off, 8 cells, 12 cells; Off by default and in both
  presets. Outdoors, beyond the loaded cells and the full-detail scenery, statics and
  static collections the distant LOD blocks do not hold are drawn out to 8 or 12 grid
  steps from yours: from their own `_lod` model when the load order has one beside the
  full model (as LOD resource packs supply), else from the full model when it is large
  for its distance. References a block may hold (flagged visible when distant) are left
  to it. Draw-only: no collision, scripts or AI. Greyed while Distant terrain and objects
  is off. Switches in play. Kept in the INI as `Off`, `8 cells` or `12 cells`.
- Command-line switches: `--graphics-only` (`--graphics-only distant-objects-8`,
  `distant-objects-12`)
- More: docs/design/graphics-enhanced.md §3.21
- Registered in `engine/nvforever/src/settings.rs`

### `grass`: Grass

- On the page: On: grass grows on the landscape; the cells around you get theirs over the
  next frames. Off: it is hidden and none grows on new cells.
- Command-line switches: `--no-grass`
- Registered in `engine/nvforever/src/settings.rs`

### `texture-size`: Texture size

- On the page: Half or Quarter: world textures load smaller and use less video memory. Menus
  keep full size. Takes effect at the next start.
- In full: [design, #3780] A list: Full (the default on desktop; Android defaults to Half
  `[design, #7981]`), Half, Quarter. Half and Quarter leave
  the largest one or two mip levels of each world texture out as it loads, never below 64
  texels on the longer side nor fewer than 3 levels; a block-compressed texture keeps a
  largest level whose sides are multiples of 4. Interface pictures (those in an `interface`
  folder: the main menu, the base game's loading screens, the credits), fonts and cube maps
  keep every level; distant (LOD) textures read from files are cut like the others. Read once
  at the start, so a change applies at the next start. No quality preset sets it. Kept in the INI as `Full`, `Half` or `Quarter`. The test aid
  `NVF_TEXTURE_SIZE` (a choice's name, or 0, 1, 2) overrides the saved row for a run. The
  original's `iTexMipMapSkip` is not read.
- Registered in `engine/nvforever/src/texture_size.rs`

### `texture-streaming`: Texture streaming

- On the page: On: world textures load small and sharpen as you get close, which lowers
  video memory use. Textures may be seen sharpening. Takes effect at the next start.
- In full: [design] On: a texture a world model asks for first loads two mip levels
  blurrier than Texture size allows (keeping at least 3 levels), and is reloaded sharper,
  within about a second, once its object is seen big on screen; behind a loading screen (a
  start, a door, a fast travel, a save load) the textures in view are reloaded before it
  comes down, the screen waiting up to 3 s for them (#9020); while video memory is tight
  a texture not seen for 10 seconds steps back one level at a time. Landscape, interface,
  cube map, first-person and Pip-Boy textures load as before. On by default (the owner,
  2026-12-15, #8266; off by default from #7502 until then): a start with no saved row
  streams, and Defaults puts it back on. A saved `0` stays, even one written by an older
  build while off was the default (the page saves every row when any changes). No quality
  preset sets it; a benchmark does not read it and stays off (the test aid still works
  there). Read once at the start, so a change
  applies at the next start. Kept in the INI as `1` or `0`. The test aid
  `NVF_TEXTURE_STREAMING` (`1` on, `0` off) overrides the saved row for a run; it stays
  off while `NVF_PLAY_TEST_TEXTURE_SWAP` is set. On a GPU that draws the world's materials
  without bindless textures, streaming stays off whatever the row or the test aid asks, the
  log says why, and the row is greyed ("Needs a GPU with bindless textures."); with no
  render device it also stays off, with a warning. Not in the original.
- More: docs/design/streaming-hitches.md
- Registered in `engine/nvforever/src/texture_streaming.rs`

### `anisotropic`: Anisotropic filtering 16x

- On the page: On: textures seen at a slant stay sharp further (16x instead of 8x). For
  textures loaded from now on (the cells loaded next).
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md
- Registered in `engine/nvforever/src/settings.rs`

### `authored-materials`: Authored materials

- On the page: On: a material pack's maps (textures\pbr\) shade its surfaces. Off: the
  game's own values. Takes effect at the next start.
- In full: [design, #2981] A texture pack may give a game texture a set of material maps
  under `textures\pbr\` (occlusion, roughness and metallic in `_orm`, a normal map in `_n`,
  scalars in a `.toml`); the shapes drawn with that texture then take their roughness,
  highlight strength, occlusion and normal from the set (docs/spec-notes/pbr-materials.md).
  Lit NIF shapes with texture coordinates take a set; unlit, additive, multiplied and
  refracting shapes, particles, hair, skin and FaceGen heads, landscape LOD and the Pip-Boy's
  and interface textures never do. A set without `_n` (or a shape whose drawn mesh has no
  tangents) keeps the game's own normal map, its alpha no longer a highlight mask. On the
  experimental height branch (#2981 stage 4) a set's height map (`_p`, also alone: a
  height-only set) is drawn as parallax on opaque, single-sided, non-decal shapes, never on
  cut-outs, blended or double-sided shapes. On in both looks: without a pack nothing
  changes. Off: the material path reads no file under
  `textures\pbr\` and every material is the game's own. Read once at the start, so a change
  applies at the next start. Not in the original.
- Command-line switches: `--graphics-only` (`--graphics-only no-authored-materials`)
- More: docs/spec-notes/pbr-materials.md
- Registered in `engine/nvforever/src/settings.rs`

### `authored-reflections`: Reflections on authored materials

- On the page: Pack materials reflect: Off, Sky and room (the sky outside, lights inside) or
  Scene (the world around them, at a cost). Takes effect at the next start.
- In full: [design, #2981] Surfaces shaded from an authored set reflect a small cube of the
  world camera's surroundings, blurred by their roughness, and the `_orm`'s metallic channel
  takes effect. With Sky and room (the default in both looks) the cube is drawn from the
  weather and the cell: outdoors it reflects the sky, ground and a broad glow toward the sun
  or moon, and nearby lamps can light the ground in it at night; indoors it approximates the
  room with a box lit by the cell's ambient light and nearby lamps. That cube omits cloud
  shapes, the sun disc and nearby objects. With Scene [design, #6035] the cube is captured
  from the scene around the camera instead: a second camera draws the six sides of a small
  cube, one a frame, after a place is loaded, when the camera has moved some way, and when
  the hour, weather or room light changed the reflections; the cube is then blurred for
  rough surfaces. Water, the player, decals and sun shadows are left out of it, and
  everything in it reflects as if far away. Until the first capture is ready the Sky and
  room cube is shown; under Physical lighting the capture sits beside the sky's light (it
  replaces only the reflection, not the sky's fill). Scene costs frame rate and is chosen
  in no look. A metal's base colour is lifted by its set's metal gain (12 by default) so it reflects as a metal. Only authored materials
  reflect: the game's own materials, terrain, trees, grass and water are unchanged. Nothing
  changes without a pack, or with Authored materials off. Off: metallic stays held at 0 and
  no cube is made. Read once at the start, so a change applies at the next start. Not in the
  original.
- Shown as a list since #6035 (it was an on/off switch); an INI written while it was a
  switch (`1`/`0`, true/false, on/off, yes/no) still loads as Sky and room or Off.
- Command-line switches: `--graphics-only` (`no-authored-reflections` is Off,
  `authored-reflections` Sky and room, `authored-reflections-scene` Scene)
- More: docs/spec-notes/pbr-materials.md ("Reflections on authored materials", "The
  captured scene"), docs/design/graphics-enhanced.md §8.9
- Registered in `engine/nvforever/src/settings.rs`

### `screen-space-reflections`: Screen-space reflections (experimental)

- On the page: On: pack materials also reflect the screen, not only the sky and lamps. Costs
  frame rate and memory. Takes effect at the next start. Not in the original.
- In full: [design, #6151] Once the view's size is known the game's note gives the memory the
  row takes there ("Uses about 121.6 MB at 1920x1080 with 4x multisampling"). Where an authored
  material reflects the small cube of Reflections on authored materials and its roughness is
  under the Reflection reach (below), the reflected ray is followed across the depth of what is
  on the screen, and where it meets something the picture there takes the cube's place, blurred
  as much as the surface's roughness and the distance to what it reflects spread the
  reflection. Where it meets nothing, leaves the screen or faces the camera, the cube's
  reflection stays as it was. Only what is on the screen can be reflected: the sky, water,
  blended shapes and the first-person weapon are never reflected. Single-sample and
  multisampled views alike; the world view is kept HDR while it runs. Memory: the thin surface
  buffer (8 bytes a sample, plus a resolved copy with multisampling) and a copy of the picture
  with its blur levels (8 bytes a pixel, about a third more for the levels), and on a view
  without temporal anti-aliasing or an upscaler a texture for its smoothing filter (8 bytes a
  pixel): about 38.7 MB at 1920x1080 with temporal anti-aliasing, 55.3 MB without
  anti-aliasing, 121.6 MB with 4x multisampling. Greyed while Authored materials or
  Reflections on authored materials is off, and, while off, where the GPU cannot draw the
  buffer with the view's multisampling (8x is not guaranteed for every format). Off by default
  and in every preset. Read at the start.
- Command-line switches: `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.28
- Registered in `engine/nvforever/src/settings.rs` (its rules: `engine/nvforever/src/surface_buffer/reflect.rs`)

### `screen-space-reflections-reach`: Reflection reach

- On the page: How rough a surface may be and still show screen reflections. Higher reaches
  duller surfaces, at more cost and with softer reflections.
- In full: [design, #6151] The roughness (0 smooth, 1 fully rough) from which the screen-space
  reflections add nothing; they fade in from 0.15 below it. 0.30 to 0.90 in steps of 0.05, shown
  as the roughness; 0.60 by default [design: to be tuned by eye]. A higher reach traces more of
  the picture, so it costs more, and the duller surfaces it adds show blurred reflections.
  Applies at once. Greyed unless Screen-space reflections is on (and so also while Authored
  materials or Reflections on authored materials is off). The INI keeps the slider's part, 0 for
  0.30 to 1 for 0.90.
- Command-line switches: none
- More: docs/design/graphics-enhanced.md §3.28
- Registered in `engine/nvforever/src/surface_buffer/reflect.rs`

### `terrain-height-blend`: Terrain height blending

- On the page: On: where ground textures meet, the new one shows through its brighter stones
  and clumps first instead of an even fade. Fully painted ground is unchanged.
- In full: On: where landscape texture layers meet, the change follows each texture's own
  relief, judged by its brightness against the texture's mean, instead of an even fade
  along the triangle grid. Ground painted fully, or not at all, looks the same. Off in
  both presets; not in the original.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.12
- Registered in `engine/nvforever/src/settings.rs`

### `terrain-anti-tiling`: Terrain anti-tiling

- On the page: On: ground textures stop repeating as a visible grid, for some GPU time.
  Off: each repeats every 256 units, as in the original.
- In full: On: every landscape texture (diffuse and normal map) is read at two or three
  places offset by a hash of where the ground lies in the world and blended, so its
  256-unit repeat no longer lines up into a grid; nearby the ground looks like the same
  texture. Off in both presets; not in the original. Costs extra texture reads where the
  ground is drawn (layers that do not show here are not read).
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.13
- Registered in `engine/nvforever/src/settings.rs`

### `terrain-parallax`: Terrain parallax

- On the page: On: ground with height maps (textures\pbr\ sets or a ground pack's diffuse
  alpha) shows depth near you, for some GPU time, more with anti-tiling.
- In full: [design, #3322] On: where a texture pack gives a landscape layer's texture a
  height map (`_p` in its set under `textures\pbr\`, the format of
  docs/spec-notes/pbr-materials.md), the ground near the camera shows that relief: one
  march over the layers' heights, blended as the layers are, moves the texture coordinate
  every ground texture is read at, fading out by 2048 units; each layer moves as far as its
  own set's depth asks, and so does the base texture of a quadrant (#3846). A base or layer
  without a height map counts as flat. With Terrain anti-tiling on too (#7343; greyed under
  it before, #5135), the march runs over anti-tiling's turned and offset reads, so the relief
  follows the anti-tiled texture; that costs up to three times the march's height reads
  where three reads blend (the GPU time is to be measured). The shadows, the depth prepass, the
  collision, the mesh terrain blend and the distant landscape keep the plain surface, and
  so do layers drawn on their own (GPUs without bindless textures; a texture repeat that
  does not divide the cell). A layer or base whose texture has no set takes the height from its
  diffuse's alpha where that is a varying DXT5 alpha, as the ground packs for the original's
  terrain parallax shaders have it (depth 0.03; read only while the switch is on, with
  anti-tiling or without, over some frames when it is switched on in a game). Needs
  Authored materials: in the game, as this run has it
  (greyed until a restart when it was off at the start; still available after turning it
  off for the next start); in the launcher, as saved. The original draws no relief on its
  landscape [observed: the maintainer's run of observer check 268, 2026-11-22, by eye], so this
  is an enhancement that acts only with a ground pack. Off by
  default and in both presets until its cost is measured (the maintainer's call); switches
  at once, no restart.
- Command-line switches: `--graphics-only` (`--graphics-only terrain-parallax`)
- More: docs/spec-notes/pbr-materials.md "Terrain layers: parallax"
- Registered in `engine/nvforever/src/settings.rs`

### `terrain-parallax-depth`: Terrain parallax depth

- On the page: How deep ground relief looks: 100% is each height map's own depth, 0% flat.
  Above 100% costs more GPU time; Terrain parallax off costs none.
- In full: [design, #7342] 0 % to 200 % in steps of 10 %, 100 % by default; kept in the INI
  as the slider's part (the factor / 2: `0.5` is 100 %). It scales the depth of every
  landscape height map Terrain parallax draws: an authored set's `_p` at its `.toml` depth,
  a lone `_p` at the default 0.03, a ground pack's diffuse-alpha height at 0.03. At 100 %
  the picture is the one without the row; the self-shadow under Physical lighting reaches
  as far as the relief does. Applies at once, no restart. Above 100 % the march takes more
  steps (up to twice as many at 200 %); at 0 % the ground is flat but the parallax pipeline
  still draws, so Terrain parallax off is the free choice. Greyed while Terrain parallax is
  off or greyed (Authored materials), in the game and in the launcher; not by Terrain
  anti-tiling (#7343).
- More: docs/spec-notes/pbr-materials.md "Terrain layers: parallax" ("Depth control")
- Registered in `engine/nvforever/src/settings.rs`

### `terrain-parallax-contrast`: Terrain parallax contrast

- On the page: How sharp ground relief looks: higher keeps the tops at the surface and makes
  the cracks narrower and steeper. 0% is each height map as made.
- In full: [design, #7403] 0 % to 100 % in steps of 10 %, 0 % by default; kept in the INI as
  the slider's part (`0.5` is 50 %), taken to its nearest step when read. It reshapes every
  height the terrain march reads: a height h (1 the top, 0 the deepest) is drawn as
  1 - (1 - h)^(1 + 2 x the part), so the tops widen at the surface and the cracks keep their
  full depth over a narrower floor with steeper walls (at 100 % a place halfway down is drawn
  at an eighth of the depth). No place is drawn deeper than at 0 %: the deepest point keeps
  the depth Terrain parallax depth gives it, so the row does not reduce the floating of
  shapes standing on low ground, and a height map of only tops and floors looks the same. At
  0 % the picture is the one without the row. The self-shadow under Physical lighting reads
  the same reshaped heights; height blending is not changed. Applies at once, no restart; it
  costs a little arithmetic on heights already read, no texture read. Greyed while Terrain
  parallax is off or greyed (Authored materials), in the game and in the launcher; not by
  Terrain anti-tiling (#7343).
- More: docs/spec-notes/pbr-materials.md "Terrain layers: parallax" ("Contrast control")
- Registered in `engine/nvforever/src/settings.rs`

### `mesh-terrain-blend`: Blend meshes into ground

- On the page: On: softens where outdoor roads, rocks and cliffs meet the landscape, giving
  them the ground's colour and light there. Not in the original.
- In full: On: rigid outdoor statics and static collections (roads, rocks, cliffs) take the
  landscape's colour and shading over the lowest 8 units above the ground (fading out on
  faces steeper than 60 degrees, none on near-vertical ones), from a cache of the landscape
  around the camera. Off by default and in both presets; switches at once, no restart.
  The test aid `NVF_PLAY_TEST_MESH_BLEND` overrides it. On RDNA3 and RDNA4 cards (RX 7000 and
  9000 series, Radeon 740M to 780M) under Windows with AMD's driver 26.10.44 to 26.12.1 (LLPC)
  the game keeps it off for a known crash (#8607), whatever turns the row on, and the row says
  `Off on this graphics driver (known crash)`; its note names `rt-ignore-known-crash=1`, the
  `[Settings]` key of the ray-traced rows, which admits the adapter anyway from the next start at
  the player's own risk. The launcher shows a line under the row where the rule may apply.
- Command-line switches: `--graphics-only` (`--graphics-only mesh-terrain-blend`)
- More: docs/design/graphics-enhanced.md §3.14
- Registered in `engine/nvforever/src/settings.rs`

### `occlusion-culling`: Occlusion culling

- On the page: On: hidden objects are skipped before drawing. Helps when the GPU limits
  the frame rate; costs some CPU. Takes effect at the next start.
- In full: [design] Bevy's two-phase GPU occlusion culling on the main camera: meshes
  hidden behind nearer ones (by last frame's depth, then this frame's) are not drawn.
  First-person shapes are never culled. [observed 2026-11-24, 4K DLSS Quality, maxed
  settings, 9950X3D + RTX 5090] Novac's GPU time 4.96 → 4.31 ms, but its frame 6.96 → 7.18
  ms, as the second culling phase costs render-thread time: it helps where the GPU holds
  the frame rate and costs a little where the CPU does (docs/design/frame-rate-audit.md
  §13). Off by default. Read once at the start, so a change applies at the next start. The
  test aid `NVF_OCCLUSION_CULLING` (`1` on, `0` off) overrides the saved row for a run.
- Registered in `engine/nvforever/src/gpu_occlusion.rs`

### `smooth-terrain`: Smooth terrain

- On the page: Smooths height steps while keeping bumps and ridges: 2 x 2 or 4 x 4 per
  landscape square, or 4 x 4 near and 2 x 2 further. Applies at the next start.
- In full: [design, #2149, #2676] A list: Off, 2 x 2, 4 x 4 and 4 x 4 near; 4 x 4 by
  default on desktop and 2 x 2 by default on Android (`[design, #7981]`) (smoothing on by
  the maintainer's decision of 2026-11-13; 4 × 4 and the recipe,
  detail, bound 8 units and thresholds 2:6, are the contributor's pick from in-game
  comparisons of 2026-11-15, for the maintainer to confirm). Detail evens out height steps while keeping
  bumps and ridges; 4 × 4 gives rounder silhouettes, 2 × 2 a quarter of the geometry for
  weaker machines. 4 x 4 near collides on the 4 × 4 surface and draws each loaded quadrant
  4 × 4 within 2,048 units of the camera, 2 × 2 (the same surface, every other vertex)
  beyond 2,560, with no gaps where the two meet. The surface stays within one height step
  (8 units) of the stored triangles to keep placed objects in contact (the test aids below
  allow up to 16); actors and objects stand on what is drawn. Off: the landscape's
  triangles as stored. It takes effect at the next start (loading a save starts the game
  again), so drawn ground and collision always change together. The Quality preset row
  sets it too (Off at Low and Medium, 4 x 4 at High and Very High, #2864), from the next
  start as well. The INI's older `1`/`0`
  (#2149's on/off) reads as 4 x 4 and Off. Not in the original. Kept in the INI as `off`,
  `2x2`, `4x4` or `4x4-near`. For comparing recipes, the test aids
  `NVF_PLAY_TEST_SMOOTH_MODE` (`interpolate`, `fit`, `detail`: a fit that evens out the
  height steps but keeps bumps and ridges), `NVF_PLAY_TEST_SMOOTH_SUBDIV` (`2`, `4`, over
  the row's level), `NVF_PLAY_TEST_SMOOTH_BOUND` (0 to 16 units),
  `NVF_PLAY_TEST_SMOOTH_DETAIL` (detail's thresholds, `2:6` by default) and
  `NVF_PLAY_TEST_SMOOTH_NEAR` (4 x 4 near's distance, 2048 by default) override how it
  smooths for one run without changing this row or its saved default.
- Command-line switches: `--smooth-terrain <off|2x2|4x4|4x4-near>`, `--no-smooth-terrain`
- More: docs/spec-notes/world.md §3 "Smoothing"
- Registered in `engine/nvforever/src/settings.rs` (state in `engine/nvf-play/src/smooth_terrain.rs`)

### `decal-limit`: World decal limit

- On the page: Bullet holes, scorch marks and blood splatters kept on the world before the oldest fade out over
  10 seconds. Higher limits cost GPU time.
- In full: [design, #3776] A list: `100` (default, matching `uMaxDecals` = 100 observed in
  the original's `FalloutPrefs.ini`), `200`, `300`, `500`. World decals stay until more than
  this limit are alive (or their cell unloads), at which point the oldest count down
  `fDecalLifetime` (10 s) and fade out; a hard ceiling (`limit + max(limit / 4, 32)`) keeps
  bursts bounded. Decals on actors' bodies always count down from placement. Lowering the
  limit mid-game does not delete existing decals immediately.
- More: docs/spec-notes/impact-decals.md §3
- Registered in `engine/nvforever/src/decals.rs`

### `object-distance`: Object distance

- On the page: How far from you objects of the loaded cells (buildings, rocks, furniture,
  clutter) are drawn. Lower draws fewer and runs faster.
- In full: How far from you objects (buildings, rocks, furniture, clutter) of the loaded
  cells are drawn, as a part of the farthest those cells reach. Lower draws fewer and runs
  faster.
- Registered in `engine/nvforever/src/settings.rs`

### `actor-distance`: Actor distance

- On the page: How far from you people and creatures are drawn, as a part of the farthest
  the loaded cells reach.
- Registered in `engine/nvforever/src/settings.rs`

### `item-distance`: Item distance

- On the page: How far from you items lying in the world are drawn, as a part of the
  farthest the loaded cells reach.
- In full: How far from you items lying in the world (weapons, ammo, aid, notes, caps,
  clutter you can take) are drawn, as a part of the farthest the loaded cells reach.
- Registered in `engine/nvforever/src/settings.rs`

### `grass-distance`: Grass distance

- On the page: How far from you grass is drawn, as a part of the farthest grass distance and
  its fade range.
- Registered in `engine/nvforever/src/settings.rs`

### `tree-distance`: Tree distance

- On the page: How far from you trees beyond the loaded cells are drawn as flat pictures, at
  most as far as distant objects are drawn. Farther runs slower.
- In full: Shown as a distance in game units, in steps of 2,500 up to how far distant object
  blocks are drawn (125,000 units by default), so the billboards stop where the buildings and
  rocks around them stop; distant land reaches farther (250,000 units). It starts at 40,000
  units, as before the row.
- Command line: `--tree-distance` sets where the slider starts (40,000 units by default, at
  most `--lod-distance`; 0 draws no distant trees whatever the slider); `--lod-distance` sets
  the slider's end
- Registered in `engine/nvforever/src/settings.rs`

### `distant-lights`: Distant lights (experimental)

- On the page: On: at night, lamps in the places beyond the loaded area show as small
  glows, so towns can be seen from afar. They light nothing. Not in the original.
- In full: On: the placed lights of the cells up to 12 cells away that are not loaded, and
  the objects there that glow by themselves (lamps, glow cards, light beams, lit sign
  panels, neon), are drawn as small soft glows in their own colour, at most 400 of them,
  the nearest and brightest first, lights standing close together as one. They fade out
  toward the edge of that reach and into the weather's fog, give way to the real lights as their cells load,
  and fade away as the sun rises. A lamp that is switched off, or disabled by the game,
  shows none. Sprites only: nothing is lit and no shadow is cast. Off in both presets; not
  in the original. Outdoors only. Under Physical lighting (`physical-pbr`) the reach is
  24 cells and at most 1,400 glows are drawn, with a core peak of 4.8 in place of 1.0, added
  to the picture as linear light so bright cores feed the bloom: each glow a tight core
  with a glare skirt that widens in haze, towns under a wide soft dome, brighter models
  brighter, flickering lights crackling and far ones twinkling a little [design: look and
  budget choices of ours, `distant_lights.rs` `Limits::PHYSICAL`]. Twice the reach is about
  four times the cells read and drawn from.
- Command-line switches: `--graphics`, `--graphics-only`
- More: docs/design/graphics-enhanced.md §3.22
- Registered in `engine/nvforever/src/settings.rs`

## Co-op

### `coop`: Co-op

- On the page: On: the main menu shows Join Lobby and the pause menu a Co-op screen to open
  a lobby. It stays on while a lobby is open or joined.
- Off by default; kept in `NVForever.ini` `[Settings]` [design].
- Greyed while a lobby is open or this game is a guest in one.
- Registered in `engine/nvf-play/src/lobby.rs`
The name-tag rows are what only a co-op game uses; each is greyed while the
Co-op switch (the main menu's Co-op entry) is off, its value kept ("Needs Co-op.", the shared `NEEDS`
table in `crates/nvf-settings-layout/src/lib.rs`, which the launcher follows too).

Who can skip scenes (`coop-skip-scenes`, below) is the one host's choice on this page: the host's row decides
for its session. The host's other choices for a lobby (friendly fire, extra co-op games, players killing NPCs in conversation, asking before
players join, the difficulty lock, sharing quest progress) are not rows of this page or of the launcher: they are the Lobby menu's, on its
Gameplay, Progression and Social tabs (the pause menu's Lobby entry, between Co-op and Photo Mode, with Co-op on), and are kept in `coop-lobby.ini` beside
`NVForever.ini` (module notes of `engine/nvf-play/src/lobby_settings.rs`).

### `coop-connection`: Co-op connection

- On the page: Automatic: online codes, and through another player when needed. Direct only:
  never through another player. LAN only: players on this network only.
- In full: Automatic: online codes through the matchmaking service, the router asked for a
  port, and a relay through another player when no direct path is found. Direct only: the
  same, never through another player. LAN only: no matchmaking service, router port or relay.
- More: docs/design/coop-networking.md
- Registered in `engine/nvforever/src/coop/net_settings.rs`

### `coop-router-port`: Open router port automatically

- On the page: On: your router is asked to let co-op players in (UPnP, NAT-PMP or PCP), and
  the port closes when you leave. Applies to the next lobby or join.
- Greyed with LAN only.
- Registered in `engine/nvforever/src/coop/net_settings.rs`

### `coop-relay`: Relay for other players

- On the page: On: a player in your lobby who cannot reach the host may play through your
  game (at most 2, about 15 KB/s each). Their traffic stays encrypted.
- Greyed with LAN only.
- Registered in `engine/nvforever/src/coop/net_settings.rs`

### `name-tags`: Player name tags

- On the page: On: the other players' names are shown over their heads, through walls. Off:
  not shown.
- Registered in `engine/nvf-play/src/world_marks.rs`

### `name-tag-near`: Name tags fade from

- On the page: A player's name tag is in full up to this distance, then fades and shrinks.
- Its choices: 500, 1000, 1500 (the default), 2000, 3000, 4000 and 6000 units. Shown as a
  list; an older slider number in the INI still loads as the choice it stood for.
- Greyed while Player name tags is off.
- Registered in `engine/nvf-play/src/world_marks.rs`

### `name-tag-far`: Name tags gone at

- On the page: A player's name tag is gone at this distance (at least 500 units past where
  it starts to fade).
- Its choices: 2000, 3000, 4000 (the default), 6000, 8000, 12000 and 16000 units. Shown as a
  list; an older slider number in the INI still loads as the choice it stood for.
- Greyed while Player name tags is off.
- Registered in `engine/nvf-play/src/world_marks.rs`

### `coop-voice`: Voice chat

- On the page: Talk to the other players by microphone, heard from your character and fading with
  distance. Off until you choose.
- In full: Off by default, so nothing is added without your choice. On, in a co-op game: your
  microphone is opened and your voice sent as Opus frames on the co-op connection; the others'
  voices play from their characters through the world's sound and the room's reverb.
  docs/design/coop-voice.md
- Greyed while Co-op is off.
- Registered in `engine/nvf-play/src/coop_voice/settings.rs`

### `coop-voice-input`: Input device

- On the page: The microphone voice chat uses. The meter shows what it hears while voice chat is on
  in a co-op game.
- Its choices: the system's microphones, the first (the default) kept as "the default" so a new
  default follows.
- Greyed while Voice chat is off.
- Registered in `engine/nvf-play/src/coop_voice/settings.rs`

### `coop-voice-mode`: Talk mode

- On the page: Push to Talk sends while its control is held (B at first; rebind Voice: Push to Talk in Controls).
  Open Mic sends while you speak.
- Its choices: Push to Talk (the default), Open Mic. The Push to Talk control starts on B
  (V is the original's V.A.T.S. key and a control never shares its key).
- Greyed while Voice chat is off.
- Registered in `engine/nvf-play/src/coop_voice/settings.rs`

### `coop-voice-threshold`: Open mic threshold

- On the page: How loud you must be for Open Mic to send, on the level meter's scale. Sending carries on
  a moment after you stop.
- Shown only with Open Mic; greyed while Voice chat is off. Default 20%; 200 ms hang.
- Registered in `engine/nvf-play/src/coop_voice/settings.rs`

### `coop-voice-mic`: Mic volume

- On the page: How loud your voice is sent: half is the microphone as it is, full is twice that.
- A slider, default 50%. Greyed while Voice chat is off.
- Registered in `engine/nvf-play/src/coop_voice/settings.rs`

### `coop-voice-volume`: Voice volume

- On the page: How loud the other players' voices are, before their distance. Dialogue has its own Voice
  volume in Sound.
- A slider, default 100%. Greyed while Voice chat is off.
- Registered in `engine/nvf-play/src/coop_voice/settings.rs`

### `coop-skip-scenes`: Who can skip scenes

- On the page: In co-op, Jump skips a scene or film for everyone. Anyone: any player. Vote:
  most players. Host only: the host. The host's choice is the lobby's.
- Its choices: Anyone, Vote, Host only (the default). A list of three.
- In full: what can be skipped is the host's: a film (a script's PlayBink, or the intro) or a
  script scene that holds the host's movement (an add-on's opening slideshow, the endings'
  slides). Anyone: the first player's press skips it for the whole party. Vote: each press is
  a vote and it is skipped once more than half the players in the session have pressed; every
  player sees the count ("Skip: 1 of 2"), and a player who leaves takes its vote with it.
  Host only: only the host's press. The press is Jump while the scene holds the player (Esc
  too, on the host's own film). A film ends at once; a script scene is not cut but runs ten
  times as fast until it lets the players go, so the game ends up where the scene would have
  left it. The host's row decides for its session; a guest's row is kept for when it hosts.
- Greyed while Co-op is off.
- Registered in `engine/nvf-play/src/coop_skip.rs`

## NVF Features › Advanced Movement

### `advanced-movement`: Global Toggle

- On the page: On: the movement switches below act. Off: they don't, as in the original, and each keeps its own choice. Weapon Inertia and Advanced Recoil go by their own switches alone.
- Command-line switches: `--no-advanced-movement`
- On by default; with the parts' own defaults none of those under it acts.
- Until 2026-12-23 it switched Weapon Inertia and Advanced Recoil off too (#9744). An INI saved
  with it off before then reads as both off, until the settings are next saved.
- Registered in `engine/nvf-play/src/player.rs`

### `movement-weight`: Movement Weight

- On the page: How heavy it all feels: 100% as made; lower makes speeding up, stopping and crouching quicker and cuts the extra time drawing and aiming take.
- In full: a dropdown of 25%, 50%, 75% and 100% (saved as its name; 100% by default).
  Movement Inertia's times (speeding up, gliding to a stop, crouching, standing up after a
  landing, the speed a hard landing costs) are that share of the full ones, so 25% is four
  times as quick. Of Weapon Handling's draw, put-away, aim and hand-back after a reload only
  the time over the original's shrinks, so a weapon is never quicker than the original's.
- Registered in `engine/nvf-play/src/player.rs`

## NVF Features › Gameplay

### `movement-inertia`: Movement Inertia

- On the page: On: you speed up, glide to a stop and brake before turning; crouching eases and landings dip and slow you by the fall. Off: as in the original.
- Command-line switches: `--movement-inertia`, `--no-movement-inertia`
- Off by default (the owner, 2026-11-16: every Advanced Movement part off by default but Advanced Recoil).
- Registered in `engine/nvf-play/src/player.rs`

### `weapon-handling`: Weapon Handling

- On the page: On: drawing, putting away and aiming a weapon take a moment longer, and longer still for heavier weapons. Off: the original's timing.
- Command-line switches: `--weapon-handling`, `--no-weapon-handling`
- Off by default (the owner, 2026-11-16: every Advanced Movement part off by default but Advanced Recoil).
- Registered in `engine/nvf-play/src/player.rs`

### `advanced-recoil`: Advanced Recoil

- On the page: On: a shot's kick eases the view up and part of it settles back down, and the view nudges back. Off: the whole kick stays, as in the original.
- Command-line switches: `--no-advanced-recoil`
- On by default, the one Advanced Movement part that is.
- Registered in `engine/nvf-play/src/player.rs`

### `sprint`: Sprint

- On the page: On: hold the Sprint key (set it in Controls) to run faster, spending AP every second; stopping low on AP leaves you out of breath. Off: as in the original.
- In full: the Sprint control (Controls › Movement) has no key until the player binds one,
  and is greyed and does nothing while this is off or the Global Toggle is; Run keeps Left
  Shift whatever this is (#3000, the maintainer's decision on #3002). A full sprint is
  1.45 times the run speed, walking (Always Run off) too, and costs 10 AP a second (none
  come back meanwhile; it ends at 0 AP); forward only, half a sprint diagonally; aiming,
  attacking, reloading, sneaking, lying down,
  over-encumbered or in water stop it, eased out. Stopping under 20 % AP leaves you out of
  breath, and sprinting the view sways a little to the sides (both shown by Camera Motion).
  While sprinting and while the AP comes back after it, a quiet heartbeat beats: slower under
  40 % AP, faster under 20 % (the low-health heartbeat wins). The speed and AP perks apply to the sprint
  (docs/design/player-body.md §1.4a.4).
- Command-line switches: `--sprint`, `--no-sprint`
- Off by default.
- Registered in `engine/nvf-play/src/player.rs`

### `poker-tables`: Poker tables

- On the page: On: a few of the Strip casinos' blackjack tables become poker tables. Off:
  every table plays blackjack, as in the original.
- Registered in `engine/nvf-play/src/poker_tables.rs`

### `PipBoyGlance`: Pip-Boy glance

- On the page: On: the Pip-Boy Glance key (bind in Controls) raises the whole Pip-Boy as you keep moving, no pause. Q/E pages, Left/Right tabs, Tab the full Pip-Boy.
- In full: On: the Pip-Boy Glance key raises the whole Pip-Boy while you keep moving, with no
  pause: the world, the AI and the clock run, and scripts see no menu open. Every page, tab
  and action of the full Pip-Boy works as it does paused: STATS (Status, S.P.E.C.I.A.L.,
  Skills, Perks, General, the hints' items), ITEMS (equip, use, drop, repair, mod, the hotkey
  panel) and DATA (the maps with their drag, wheel zoom, markers and fast travel, Quests,
  Notes, Radio). The key is unbound until you bind it (Controls › Additional Features).
  While it is up the pointer is free and the view does not turn with the mouse; walking
  goes on (W, A, S, D, Space, Shift, Ctrl as bound are the walk's, not the pages'), and the
  game's other controls (attack, Activate, aim, Auto Move and the rest) are held until it
  is down again. The pointer, clicks, drags and the wheel are the pages'; the arrows, Enter,
  Backspace, F1 to F3, R and X are theirs too (Left and Right step the page's own tabs); Q and
  E change the page, STATS, ITEMS, DATA, round: the Controls tab's Glance Previous Page and Next Page, which act only while it is up, so they may share a key with
  a game control (Q is Auto Move and E Activate by default, idle meanwhile); two glance
  controls cannot share one. It opens on the page last shown. Esc or the glance key puts
  it down; Tab makes it the full Pip-Boy (the game pauses). Fast travelling puts
  it down so the travel plays as it does outside the Pip-Boy; using an aid item, equipping,
  taking off, notes and books keep it up. An animation a mod gives an aid item's use (Hit - B42
  Inject) waits for the glance to be put down, then plays as from the full Pip-Boy (one for any
  number of aid items used meanwhile); without such a mod nothing waits or plays. A conversation, a loading screen, the pause menu, a script's Pip-Boy lock
  and the No Pip-Boy In Combat tweak put it down too. Off by default, as every NVF Features
  part; once on, its key is still unbound until you bind it. Not in the original.
- Registered in `engine/nvf-play/src/pipboy/glance.rs`

### `pipboy-glance-size-first-person`: Pip-Boy glance size, first person

- On the page: How big the Pip-Boy glance's screen is drawn on the arm in first person. It keeps its place at any field of view.
- A list: 70%, 85%, 100%, 115%, 130%, 150%; 100% by default, the size the glance always had.
  Greyed while NVF Features › Pip-Boy glance is off.
- In full: the screen held on the arm while the Pip-Boy Glance is up in first person is drawn
  that much bigger or smaller. The glance's screen takes the same share of the window at any
  Field of view setting; its place in the lower left is also kept at any field of view
  (before this row it slid towards the middle of a wide view and off the edge of a narrow one).
  The full Pip-Boy (Tab) is not changed. Not in the original (#6621).
- Registered in `engine/nvf-play/src/pipboy/glance.rs`

### `pipboy-glance-size-third-person`: Pip-Boy glance size, third person

- On the page: How big the Pip-Boy glance's screen is drawn in the lower left in third person.
- A list: 70%, 85%, 100%, 115%, 130%, 150%; 100% by default, the size the glance always had.
  Greyed while NVF Features › Pip-Boy glance is off.
- In full: in third person (and the free camera) the Pip-Boy Glance shows its screen flat in
  the lower left of the window, over the world; this sizes it against the window's height,
  so it is the same size at any field of view and aspect. The pointer follows the resized
  screen. Not in the original (#6621).
- Registered in `engine/nvf-play/src/pipboy/glance.rs`

## NVF Features › Visual Only

### `weapon-inertia`: Weapon Inertia

- On the page: On: in first person the arms and weapon lag behind turns and steps, bob, dip, breathe and recoil, heavier weapons more. Off: they stay still.
- Command-line switches: `--weapon-sway`, `--no-weapon-sway` (a saved `weapon-sway` is read as this row)
- On by default (the owner, 2026-11-30, #4682 and #4940: the first-person clips stay as they are and this row bobs the arms where they leave them still; off by default from 2026-11-16).
- Registered in `engine/nvforever/src/settings.rs`

### `animation-smoothing`: Animation Smoothing

- On the page: On: in first person drawing, aiming, attacks, reloads and the Pip-Boy ease in and settle softly, taking no longer. Off: the original's clips.
- Command-line switches: `--animation-smoothing`, `--no-animation-smoothing`
- Off by default (the owner, 2026-11-16: every Advanced Movement part off by default but Advanced Recoil).
- Registered in `engine/nvf-play/src/player.rs`

### `camera-motion`: Camera Motion

- On the page: On: in first person the view bobs with each step, breathes, gets out of breath after running and jolts when you are hit. Off: it stays still.
- Command-line switches: `--head-bob`, `--no-head-bob` (a saved `head-bob` is read as this row)
- Off by default (the owner, 2026-11-16: every Advanced Movement part off by default but Advanced Recoil).
- Registered in `engine/nvforever/src/settings.rs`

### `third-person-motion`: Third-person body motion

- On the page: On: in third person your body leans into a run, trails its movement, turns
  into diagonals and sways on quick turns; the camera follows softly.
- In full: On: in third person your body tilts toward the way you run, trails a little behind
  as you start, stop and turn, turns its legs into a diagonal run while the upper body keeps
  facing your aim, and sways against a quick turn of the view; the camera trails a climb or a
  fall, bobs with your steps and comes down indoors, and the head turns to where the camera
  looks. The rows below set each part. It changes only how the body and the camera move;
  first person is not touched. Not in the original.
- Command-line switches: `--third-person-motion`, `--no-third-person-motion`
- Off by default (owner decision 2026-12-07, #6536: NVF Features › Visual Only, after Camera Motion,
  off by default).
- Registered in `engine/nvforever/src/settings.rs`

### `third-person-head-look`: Head follows the view

- On the page: Where your head turns while your weapon is away: Off, Always (to where the
  camera looks), or While moving (only as you move).
- In full: A list: Off, Always, While moving; Always by default. With your weapon away the
  head turns up and down to where the camera looks (Always), or only while you move (While
  moving), and left and right too when the camera looks off your body's heading (the
  Detached camera, Toggle POV circling), at most 60°; with the camera come round to your
  face the head goes back ahead (#7805). With the weapon out the upper body follows the
  view's quick tilts instead.
  Greyed while Third-person body motion is off.
- Registered in `engine/nvforever/src/settings.rs`

### `third-person-diagonal`: Diagonal body turn

- On the page: On: running forward at an angle turns your legs toward where you go while
  your upper body keeps facing your aim. Off: the body stays square to the view.
- On by default. Greyed while Third-person body motion is off.
- Registered in `engine/nvforever/src/settings.rs`

### `third-person-lean`: Body lean

- On the page: How far your body tilts into the way you run, forward and to the sides; at
  100% about 6 degrees at a full run.
- A slider: 0% to 200% in steps of 10%; 100% by default. Greyed while Third-person body
  motion is off.
- Registered in `engine/nvforever/src/settings.rs`

### `third-person-lag`: Movement lag

- On the page: How far your body trails behind as you start, stop and turn your run, and how
  far the camera trails a climb or a fall.
- A slider: 0% to 200% in steps of 10%; 100% by default. Greyed while Third-person body
  motion is off.
- Registered in `engine/nvforever/src/settings.rs`

### `third-person-turn-sway`: Turn sway

- On the page: How far your body sways against a quick turn of the view, less while aiming;
  your head keeps facing the view.
- A slider: 0% to 200% in steps of 10%; 100% by default. Greyed while Third-person body
  motion is off.
- Registered in `engine/nvforever/src/settings.rs`

### `third-person-head-bob`: Third-person head bob

- On the page: How far the third-person camera rises and falls with your steps as you move.
- A slider: 0% to 200% in steps of 10%; 100% by default. Greyed while Third-person body
  motion is off.
- Registered in `engine/nvforever/src/settings.rs`

### `third-person-interior-drop`: Lower camera indoors

- On the page: How far the third-person camera comes down indoors, so rooms are seen from
  nearer your shoulder.
- A slider: 0 to 16 units in steps of 1; 8 units by default. Greyed while Third-person body
  motion is off.
- Registered in `engine/nvforever/src/settings.rs`

### `npc-diagonal-movement`: NPC diagonal movement

- On the page: On: NPCs going at an angle while facing a target turn their legs toward where
  they go; the upper body stays on the target. Off: their feet slide.
- In full: An NPC plays one walk or run clip of four ways (ahead, back, left, right), the
  one within 45 degrees of where it goes, so a fighter moving at an angle while it faces its
  target stepped up to 45 degrees off its way and its feet slid. With this on, its hips and
  legs turn toward where it goes, at most 40 degrees, easing in and out over about a fifth
  of a second of game time (slower in VATS and slow motion), and its upper body turns back
  as far, so its chest, arms and weapon stay on the target. Only actors with a human-type
  skeleton: people (humans and ghouls), super mutants and feral ghouls; never the player.
  Not in the original.
- Command-line switches: `--npc-diagonal-movement`, `--no-npc-diagonal-movement`
- Off by default (owner decision 2026-12-08, #6536).
- More: docs/design/combat-ai.md §12.6.3
- Registered in `engine/nvforever/src/settings.rs`

## NVF Features › World Interaction

### `grass-fire`: Grass fires

- On the page: On: flamers, incendiary rounds and fire blasts set grass alight; the fire
  spreads and burns whoever stands in it. Off: fire stays where it hits.
- In full: On: flamers, incendiary rounds and fire blasts set grass alight; the fire spreads
  a short way, burns anyone standing in it and goes out, and the grass grows back once you
  leave the area. Off: fire stays where it hits, as in the original.
- Registered in `engine/nvf-play/src/grass_fire.rs`

### `light-campfires`: Light campfires

- On the page: On: at a campfire with no fire, Ready Item lights it; Activate still opens
  crafting. Off: campfires are the original's. Not in the original.
- In full: On: over a campfire with no fire burning at it, the prompt shows a second
  action, Ready Item's "Light fire", beside Activate's "Craft"; Ready Item then places a
  small fire and its light at the campfire instead of drawing or holstering the weapon.
  The fire is saved with the game and stays lit. Campfires that already burn are left as
  they are. Off: the prompt and Ready Item are the original's. Not in the original
  (docs/design/campfires.md).
- Registered in `engine/nvf-play/src/campfire.rs`

### `seamless-doors`: Seamless doors

- On the page: On: doors take you through with no loading screen, at once or after a short
  black. Off: the original's loading screens.
- In full: On: the far side of the load door you stand in front of (between the outdoors
  and an interior, or between two interiors) is loaded while you stand there; once it is
  in, and if you have been there before since the game started, the door takes you there
  at once, with no fade under Door transition's Instant (its default; its Fade choices
  fade every door to black, the third opening the door a little as it fades). Otherwise
  the screen turns black and stays black until the far
  side is in and drawn whole (the first time somewhere, its look is made for your graphics
  card), then the black clears; the world waits meanwhile, as behind a loading screen. A
  door a script sends you through goes the same way when its far side is loaded ahead. A
  gate to another worldspace, a door to elsewhere in the same worldspace and any other door
  a script sends you through travel behind plain black instead of the loading screen. A
  locked door you have no key for is not loaded ahead.
  Fast travel, a script moving you and loading a save keep their loading screens, and so
  does every door in a co-op session. Off: every load door shows its loading screen, as in
  the original. Not in the original (docs/design/seamless-doors.md).
- On NVF Features, off by default (the owner, 2026-12-04, #5771; confirmed [owner 2026-12-06, #6118]).
- Registered in `engine/nvf-play/src/seamless.rs`

### `seamless-door-transition`: Door transition

- On the page: Instant: a ready door cuts at once; an unready one fades to black. Fade:
  every door fades to black and back. Fade, door opens a little: the door opens a little
  as it fades.
- In full: How a seamless door crossing looks, in three choices. Instant (the default):
  as before the row — a door whose far side is loaded ahead and drawn before takes you
  there at once in the next frame, and any other door fades to black over 0.18 s, stays
  black until the far side is in and drawn, then clears over 0.25 s. Fade: every door
  fades to black and back, a cut too, and the fade lasts only as long as the loading
  needs: the screen is fully black 0.10 s after the far side is ready at the latest (a
  door loaded ahead: 0.10 s after you activate it), stays black until the place entered
  is drawn whole, then clears over the time that took, 0.10 s to 0.25 s. Fade, door
  opens a little: the door used opens a crack first, over 0.45 s with the screen still
  clear; it swings outward, toward you, about 4 degrees as one piece, whatever its
  model; the black starts at 0.35 s and is full 0.10 s after the far side is ready at
  the latest (a door loaded ahead: at 0.45 s, as the door is open its little way), and
  the swap goes out then at the earliest; the door is closed again from the swap on, and
  nothing else about it changes (not its open state, its body or the simulation). A door
  with no bounds simply gets the fade, with no door motion. Under Fade and Fade, door
  opens a little the world waits from E until the black starts to clear, as behind a
  loading screen, so nobody shoots you during the fade. Doors already in view when the
  choice is switched to Fade, door opens a little swing from the next time their place
  is loaded. Greyed while Seamless doors is off. Not in the original [design, #8227].
- On NVF Features, Instant by default [design: owner 2026-12-15, #8227].
- Registered in `engine/nvf-play/src/seamless.rs`

## NVF Features › Quick Loot

### `quick-loot`: Enabled

- On the page: On: a container, body or (sneaking) pocket under the crosshair lists its items
  without pausing. Activate takes, Ready Item takes all, Wait opens the menu.
- In full: a Fallout 4 style list beside the crosshair for whatever the crosshair is on that
  holds items. Activate (E by default) takes the selected stack, Ready Item (R) takes everything
  (not from a pocket), Wait (T) opens the usual container or pickpocket menu, the mouse wheel
  moves the selection; the game goes on meanwhile. A pocket lists each item's chance to steal it. Drawn in the HUD colour, at its own
  scale (Scale), in the Menu Font row's font. Off by default [design, #2933].
- Registered in `engine/nvf-play/src/quick_loot.rs`

### `quick-loot-scale`: Scale

- On the page: Size of the Quick Loot list, independent of HUD scale.
- A list: 50% to 100% in steps of 10%; 100% by default. Greyed while Quick Loot is off.
- Registered in `engine/nvf-play/src/quick_loot.rs`

### `quick-loot-background`: Background opacity

- On the page: How dark the box behind the Quick Loot list's words is.
- A slider: 0% to 100% in steps of 5%; 70% by default. Greyed while Quick Loot is off.
- Registered in `engine/nvf-play/src/quick_loot.rs`

### `quick-loot-weight`: Show weight

- On the page: Quick Loot lists each item's weight.
- Greyed while Quick Loot is off. Off by default.
- Registered in `engine/nvf-play/src/quick_loot.rs`

### `quick-loot-value`: Show value

- On the page: Quick Loot lists each item's value.
- Greyed while Quick Loot is off. Off by default.
- Registered in `engine/nvf-play/src/quick_loot.rs`

### `quick-loot-value-per-weight`: Show value per weight

- On the page: Quick Loot lists each item's value divided by its weight.
- Greyed while Quick Loot is off. Off by default.
- Registered in `engine/nvf-play/src/quick_loot.rs`

## Tweaks › Pip-Boy Items

### `menu-list-virtualization`: Virtualize long menu lists

- On the page: On: build only visible rows and nearby rows in long lists. Mods that read list rows may break. Off: keep every row available.
- Under the Menus category in Tweaks. Off by default.
- Registered in `engine/nvf-play/src/tweaks.rs`.

## Tweaks › Flashlight

The rows of the player's flashlight (`engine/nvforever/src/flashlight.rs`), in the Tweaks
tab's Quality of Life group. None is in the original, whose Pip-Boy light is no such light
[design]: the flashlight itself is NVForever's, and these rows are those flashlight mods of
other games commonly offer. They apply at once: the light is made again each time one of
them changes. At their defaults it is the light the flashlight had before them: warm white,
about 40 m of reach, a cone 60 degrees across that casts shadows.

In co-op each player's rows are their own: the other players see that player's light as
that player has set it (type, colour, with Pip-Boy their own Pip-Boy's colour, reach,
brightness, beam and shadows), on their body, and see it change as they change the rows
(#3279; `PlayerState::light`, engine/nvf-coop net.rs).

### `flashlight-shadows`: Shadows

- On the page: On: walls and objects stop the flashlight and cast shadows from it. Off: it
  costs less, but lights through walls. Not in the original.
- In full: A spot's shadows are one map of Shadow resolution's size; a point light's are a
  cube of six, which costs more frame time. The player casts none either way. On by
  default [design].
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-type`: Type

- On the page: Spot: a cone of light ahead of you, as a flashlight. Point: light all round
  you, as a lantern. Not in the original.
- In full: Which of Bevy's lights the flashlight is: `SpotLight` (Spot) or `PointLight`
  (Point). Both sit in front of the face and both can cast shadows. A list: Spot, Point;
  Spot by default [design].
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-colour`: Colour

- On the page: Warm white (the default), Pip-Boy (your Pip-Boy's colour, as the original's
  light) or another; the sliders below set any colour. Not in the original.
- In full: A list: Warm white (the default), Pip-Boy, Cool white, Amber, Red, Green and
  Blue; Custom is listed too while the sliders make none of the named colours. Taking a
  named colour sets the three sliders [design]. **Pip-Boy** makes the light the colour of
  Display › Colours › Pip-Boy colour, and follows it when that changes: the original's
  Pip-Boy light takes the Pip-Boy's colour [observed: buckallobill, in game, FNV 1.4.0.525,
  2026-11-21 (#3279): changed the Pip-Boy colour in the original's display settings,
  turned the Pip-Boy light on, and in third person saw the light's colour on the world
  change to match]. It leaves the
  sliders as they were and greys them ("Not while Colour is Pip-Boy."); taking Custom
  or a named colour gives the sliders' colour back. The INI keeps it as
  `flashlight-colour=Pip-Boy`.
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-red`: Red

- On the page: The red in the flashlight's colour, 0 to 255. Not in the original.
- Greyed while Colour is Pip-Boy ("Not while Colour is Pip-Boy.").
- A slider: 0 to 255 in ones; 255 by default.
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-green`: Green

- On the page: The green in the flashlight's colour, 0 to 255. Not in the original.
- Greyed while Colour is Pip-Boy ("Not while Colour is Pip-Boy.").
- A slider: 0 to 255 in ones; 242 by default.
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-blue`: Blue

- On the page: The blue in the flashlight's colour, 0 to 255. Not in the original.
- Greyed while Colour is Pip-Boy ("Not while Colour is Pip-Boy.").
- A slider: 0 to 255 in ones; 219 by default.
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-range`: Range

- On the page: How far the flashlight reaches, in metres (40 by default). Not in the
  original.
- A slider: 400 to 8000 game units in steps of 200 (about 6 to 114 m, 70 units a metre);
  2800 (40 m) by default [design].
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-brightness`: Brightness

- On the page: How bright the flashlight is, as a part of its default brightness (100%).
  Not in the original.
- A slider: 25% to 400% of the default brightness in steps of 25%; 100% by default
  [design].
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-beam-width`: Beam width

- On the page: How wide the spot's cone of light is, edge to edge, in degrees (60 by
  default). Not in the original.
- A slider: 10 to 160 degrees across in steps of 5; 60 by default. Greyed while the type
  is Point, which has no cone [design].
- Registered in `engine/nvforever/src/settings.rs`

### `flashlight-beam-softness`: Beam softness

- On the page: How much of the spot's cone fades out to its edge: low draws a hard rim,
  high a soft glow. Not in the original.
- A slider: 0% to 100% of the cone in thirtieths; 53% by default (the default light's
  bright middle, 28 of its 60 degrees). Greyed while the type is Point [design].
- Registered in `engine/nvforever/src/settings.rs`

## Debug

### `overlay`: Text overlay

- On the page: On: the position, loading counts and key help are written over the picture.
  Off by default in the game.
- Command-line switches: `--overlay`, `--no-overlay`
- Registered in `engine/nvforever/src/settings.rs`

### `hit-markers`: Shot markers

- On the page: On: a cross is drawn at each impact and a line from the muzzle along each
  hitscan shot.
- Command-line switches: `--hit-markers`
- Registered in `engine/nvforever/src/settings.rs`

### `god-mode`: God mode

- On the page: On: the player takes no damage from hits and cannot be killed by them.
- Command-line switches: `--god`
- Registered in `engine/nvforever/src/settings.rs`

### `navmesh`: Draw the navmesh

- On the page: On: the navmesh near the camera and the walking NPCs' paths are drawn.
- Command-line switches: `--show-navmesh`
- Registered in `engine/nvforever/src/settings.rs`

### `terrain-wireframe`: Terrain wireframe

- On the page: On: draw triangle edges over the loaded landscape to inspect its shape.
  Changes immediately. Distant terrain is not outlined.
- In full: Off by default. On: every triangle edge of the loaded landscape, as it is drawn
  and collided (smoothed or stored), is drawn as a thin magenta line over the ground, for
  looking at the shape smoothing gives it. Cells that load while it is on are outlined as
  they come; nothing is built or kept while it is off. Not in the original.
- Command-line switches: `--terrain-wireframe`
- More: docs/spec-notes/world.md §3 "Smoothing"
- Registered in `engine/nvforever/src/settings.rs` (drawn by `engine/nvforever/src/terrain_wireframe.rs`)

### `phys-step-off-chain`: Physics step off the frame (experimental)

- On the page: Experimental, for testing: the frame's last physics step runs on its own
  thread. Results stay the same; logs what waits for it. Changes immediately.
- In full: Off by default. On: the last fixed physics step of each frame starts on a thread
  of its own and the frame goes on; anything that reads or changes the physics world waits
  for it first, so the steps and their results are the same as with it off, and only when
  the step is waited for changes. Every 10 seconds of steps the log says how long the step
  took, how long the frame went on beside it, how long the wait was and which code waited
  first (`physics: step off the chain: …`). For checking parity and measuring #2081; it
  saves frame time only once the first readers run later. Not in the original.
- Registered in `engine/nvforever/src/settings.rs` (the step: `engine/nvf-play/src/phys/deferred.rs`)

### `lip-sync`: Lip sync

- On the page: On: a speaker's face moves with the line. Off: a face that is moving eases
  back to rest.
- Command-line switches: `--no-lip`
- Registered in `engine/nvforever/src/settings.rs`

### `head-tracking`: Head tracking

- On the page: On: actors turn their heads to the player and to others near them. Off: heads
  ease back to their animation.
- Command-line switches: `--no-head-tracking`
- Registered in `engine/nvforever/src/settings.rs`

### `foot-ik`: Feet follow the ground

- On the page: On: on slopes and steps actors bend their knees and set each foot on the
  ground under it. Off: the legs play the animation as it is.
- Command-line switches: `--no-foot-ik`
- Registered in `engine/nvforever/src/settings.rs`

### `sky-clock`: Sky follows the game clock

- On the page: On: the sky shows the game's time of day as it passes. Off: the sky keeps its
  hour while the game's clock runs on ([ and ] still set it).
- Command-line switches: `--still-sky`
- Registered in `engine/nvforever/src/settings.rs`

### `child-world-door-handoff`: Actors behind world doors

- On the page: Persistent actors behind a load door into a child worldspace start their
  routines before you enter. Not confirmed in the original game.
- In full: [design] A loaded exterior or interior cell with a load door into a
  child worldspace lets the AI take its persistent actors early. Offscreen actors
  start in Low, with their first updates spread over 18 seconds. The destination
  counts as buffered while the door is loaded. Root worlds are excluded.
  Turning this off stops new handovers and removes the extra buffering. Actors
  already admitted keep their normal AI lifecycle. See `docs/design/actor-behaviour.md` §5.9.
- Off by default (maintainer decision on #4286, 2026-12-13).
- Registered in `engine/nvf-play/src/door_handoff.rs`

### `deferred-present`: Deferred present (experimental)

- On the page: On: a thread of its own hands each finished frame to the window, so the renderer
  does not wait for a free image. Up to one frame of delay.
- In full: The window is drawn into a spare image of its own, and a thread of its own copies
  that image into the window and shows it, so the render thread no longer waits for a free
  window image between frames: 304 to 318 frames a second in the strip with the graphics
  card's work unchanged, and 152 to 264 in Goodsprings, on the reference machine at 1080p.
  The copy is bit for bit, so the picture is unchanged. It is off by default (experimental);
  when it is on, the trade is up to one frame more input delay. It is off while Frame
  generation or Latency reduction is on, and its rows grey then. Desktop only. Not in the
  original.
- Command-line switches: none (`NVF_TEST_DEFERRED_PRESENT` is a test aid)
- More: docs/spec-notes/deferred-present.md
- Registered in `engine/nvforever/src/settings.rs`, `engine/nvforever/src/deferred_present.rs`

## Code Mods › Asset budget

[design, #7445] Each new glTF import uses one set of limits. Standard, High and Total
Conversion allow, respectively, 16/64/256 MiB per file and for all buffers together,
64/256/512 buffers, 64/256/1024 MiB of decoded textures, 32/128/512 textures and images,
2048/4096/4096 pixels per side, 256/1024/4096 nodes and primitives, and
200,000/1,000,000/4,000,000 vertices. Indices are limited to three times the vertex count.
Custom allows 512 buffers. Set the preset and texture side by name in `[Settings]` of
`NVForever.ini`. The six sliders use the usual 0 to 1 scale, in 32 steps (40 for vertices).
Changing presets keeps the custom values. Larger imports may use more RAM and GPU memory.

### `codemod-asset-budget`: Preset

- On the page: Limits each new model import. Larger budgets can increase memory use and loading time. Changes do not reload existing models.
- Registered in `engine/nvforever/src/codemod_gltf/budget.rs`

### `codemod-legacy-gltf-import`: Legacy glTF import

[design] Off by default. Turn this on to load new Code Mod models with base colour only and no mipmaps. It does not reload existing models.

### `codemod-gltf-max-texture-dim`: Texture side

- On the page: Maximum width or height of a texture in pixels.
- Registered in `engine/nvforever/src/codemod_gltf/budget.rs`

### `codemod-gltf-max-file-mb`: File and buffer size

- On the page: Maximum size of each file and of all geometry buffers together, from 16 to 512 MiB.
- Registered in `engine/nvforever/src/codemod_gltf/budget.rs`

### `codemod-gltf-max-texture-mb`: Decoded textures

- On the page: Maximum total size of unique decoded images per model, from 64 to 2048 MiB.
- Registered in `engine/nvforever/src/codemod_gltf/budget.rs`

### `codemod-gltf-max-textures`: Texture count

- On the page: Maximum number of textures and images per model, from 32 to 1024 each.
- Registered in `engine/nvforever/src/codemod_gltf/budget.rs`

### `codemod-gltf-max-nodes`: Nodes and primitives

- On the page: Maximum nodes and maximum triangle primitives per model, from 256 to 8192 each.
- Registered in `engine/nvforever/src/codemod_gltf/budget.rs`

### `codemod-gltf-max-vertices`: Vertices

- On the page: Maximum vertices per model, from 200,000 to 8 million. The index limit is three times this value.
- Registered in `engine/nvforever/src/codemod_gltf/budget.rs`

### `codemod-gltf-max-keyframes`: Animation keyframes

- On the page: Maximum total keyframes across all clips and channels of a model, from 16,384 to 524,288.
- Standard allows 16,384, High 65,536 and Total Conversion 262,144. Custom steps by 16,384.
  Each channel counts its timestamps, not the extra tangents in a cubic spline.
- Registered in `engine/nvforever/src/codemod_gltf/budget.rs`

## Code Mods › Shader budget

[design, #7469] Limits for new post-process shader registrations, not permissions.
These controls apply only to shader registrations with separate `render.shader` consent.
Higher limits can reduce frame rates. Choose a number in
`[Settings]`; the middle choice is the default. Asset presets never change these limits.

### `codemod-shader-max-loops`: Loop iterations

- On the page: Maximum iterations of a proven bounded loop. Unbounded loops remain unavailable. Applies to new shaders. Higher limits can lower frame rates.
- Choices: 16, 32, 64, 128, 256.
- Registered in `engine/nvforever/src/settings/shader_budget.rs`

### `codemod-shader-max-textures`: Texture operations

- On the page: Maximum texture operations per fragment, including calls and repeated samples. Applies to new shaders. Higher limits can lower frame rates.
- Choices: 16, 32, 64, 128, 256.
- Registered in `engine/nvforever/src/settings/shader_budget.rs`

### `codemod-shader-max-statements`: Dynamic statements

- On the page: Maximum statements per fragment, including repeated work in loops and calls. Applies to new shaders. Higher limits can lower frame rates.
- Choices: 256, 512, 1024, 2048, 4096.
- Registered in `engine/nvforever/src/settings/shader_budget.rs`

### `codemod-shader-max-expressions`: Dynamic expressions

- On the page: Maximum expressions per fragment, including repeated work in loops and calls. Applies to new shaders. Higher limits can lower frame rates.
- Choices: 512, 1024, 2048, 4096, 8192.
- Registered in `engine/nvforever/src/settings/shader_budget.rs`

## Code Mods › Motion budget

[design, after #7468] Limits of the API 0.4 motion tier (docs/design/code-mods-0.4-animation.md),
not permissions. Choose a number in `[Settings]`. Asset presets never change these limits.

### `codemod-motion-frame-ms`: Frame time (ms)

- On the page: Most time per frame for all motion mods together. Past it, actors fall back to the game's own animation that frame. Higher can lower frame rates.
- Choices: 2, 3, 4, 6, 8; 4 by default.
- Registered in `engine/nvforever/src/settings/motion_budget.rs`

### `codemod-motion-instances`: Motion instances

- On the page: Most copies a motion mod that asks for them runs, to pose many actors at once on more cores. Applies to mods loaded after the change.
- Choices: 1, 2, 3, 4; 2 by default. A mod asks with `motion-workers` in its `codemod.toml`.
- Registered in `engine/nvforever/src/settings/motion_budget.rs`

### `codemod-motion-cache-mb`: Cache per mod (MiB)

- On the page: Most disk space each motion mod's cache folder may use for data it builds once and keeps. Applies to new cache writes.
- Choices: 128, 256, 512, 1024, 2048; 512 by default.
- Registered in `engine/nvforever/src/settings/motion_budget.rs`

## Code Mods

[design, M3b] The game adds package rows below the budget when it discovers code-mod packages. Each package
shows its ID, version, author, declared permissions and on/off setting. The first enable
asks for consent to the permission list. Load a game or start a new game to apply the
selection. Config rows for enabled packages come from their `config.toml`. Values are
saved to `codemods.ini` and delivered to running mods when changed. Only the asset, shader and motion budget
rows belong to the game-wide settings registry.

[design, #8110] An enabled API 0.4 code mod that requests `net.localhost` or `net.http`
(`external-bridge`, [code-mods-0.4.md](design/code-mods-0.4.md)) also shows a per-mod
**Network access** row, **Off** by default even after the mod is enabled. Its detail
lists the exact `host:port` entries declared in `[network].allow_hosts` inside
`codemod.toml`. Turning **Network access** on opens a confirmation prompt showing that
host list and writes a canonical signature of `allow_hosts` to `[CodeModNetworkApproved]`
in `codemods.ini`; if a mod update changes `allow_hosts`, the saved approval lapses
automatically and returns to **Off** until re-confirmed. Only cleartext `http://` and
`ws://` are supported (no automatic redirects). `net.localhost` permits loopback only
(`127.0.0.0/8`, `::1`, IPv4-mapped `::ffff:127.0.0.0/104`, and loopback UDP telemetry).
`net.http` permits public hosts only and blocks every non-public IP range after DNS
resolution: IPv4 `0.0.0.0/8`, `127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12`,
`192.168.0.0/16`, `169.254.0.0/16`, `100.64.0.0/10`, `192.0.0.0/24` (RFC 6890),
`198.18.0.0/15` (RFC 2544), `224.0.0.0/4`, `240.0.0.0/4` (RFC 1112), and
`255.255.255.255`; and IPv6 `::1`, `::`, `ff00::/8`, `fc00::/7`, `fe80::/10`,
`fec0::/10`, `2001:db8::/32`, IPv4-mapped `::ffff:0:0/96` and IPv4-compatible `::/96`
when the embedded IPv4 is non-public, IPv4-translated `::ffff:0:0:0/96`, 6to4
`2002::/16`, NAT64 well-known `64:ff9b::/96` and local-use `64:ff9b:1::/48`, and Teredo
`2001::/32`.

## [UI]

INI-only keys under `[UI]` in `NVForever.ini` have no row on the settings page and are not
part of the `KNOWN` registry.

- **`NativeMCM`**: `1` (or `true`, `yes`, `on`) turns on the opt-in native Bevy Mods page
  ([`docs/spec-notes/mcm.md`](spec-notes/mcm.md) §7), unifying legacy MCM mods, MCM Extender
  `Data/MCM/*.json` configs, and Code Mod settings in one pause-menu screen. Off by default
  (`0`): MCM's own XML files and scripts run as before. The environment variable
  `NVF_PLAY_NATIVE_MCM` overrides this key for a single run.
