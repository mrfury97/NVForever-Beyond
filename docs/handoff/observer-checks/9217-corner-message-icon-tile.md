# Does a script's change to the corner message's icon tile stay while that message shows?

Priority: P3
Needs: any save; unattended; JIP LN NVSE and ShowOff xNVSE installed (xNVSE 6.4.9);
ideally the Pop-Up Message Icons mod's files, to see how it picks its icons.
Spec: #9217, docs/spec-notes/hud.md §14.11 ("Messages"), docs/spec-notes/ext-showoff.md
(SetShowOffOnCornerMessageEventHandler).

NVForever writes `HUDMainMenu/Messages/*:2`'s `filename` when a corner message comes on and
leaves it alone while that message shows, so a script's SetUIString on it holds until the
next message; it sends every corner message the engine shows (critical hits, challenges,
items added, "is unconscious") to the corner-message handlers, on the frame after it is
queued [hypothesis; #9217, #9041].

In the original:

1. Register `SetShowOffOnCornerMessageEventHandler 1` with a handler that prints its
   arguments and the frame number, and in the same handler
   `SetUIString "HUDMainMenu/Messages/*:2/filename" "interface\icons\message icons\glow_message_vaultboy_happy.dds"`.
2. Score a critical hit, complete a challenge, pick up an item, `MessageEx "probe"`.
3. Report, for each: whether the handler ran and in which frame relative to the message;
   the arguments; whether the drawn icon is the handler's for the whole message or goes
   back to the message's own (and after how many frames); what `*:2/filename` reads one
   frame and one second after the handler set it.
4. If the mod's files are at hand: which functions it calls and on which event, so the
   engine can be checked against the way it actually works.

## Answer in part, 2026-12-21/22 (capture jobs o49b, o49d, o49e, o49f, o49g) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, JIP LN 57.30, ShowOff xNVSE 184, the 10 official
masters, save nvftest. The icon read with `GetUIString "HUDMainMenu/Messages/*:2/filename"`.

- **When the handler runs**: in the frame the message is queued (its count is already up in
  the same frame), not when the message shows. Its arguments: check
  9041-itr-corner-message-arguments.
- **The game writes the icon tile once, when the message comes on**, after the handler. A
  message queued behind another left the tile alone for about 85 frames, until its own text
  came up.
- **So a handler's write does not reach its own message** (o49g, the handler calling
  `SetUIStringAlt "…/*:2/filename"` with the gift box). With nothing showing, the tile read
  the message's own default Vault Boy in the same frame, 1 and 26 frames later. With message
  B1 showing and B2 queued, the write put the gift box on **B1** and it stayed there until
  B2 came on with its own icon.
- **A write made while the message shows holds** (o49d: made 20 frames in, still there 42
  frames later), until the next message writes its own.
- **Which function reaches the tile**: `SetUIString` on `*:1`, not on `*:2` (it counts from
  the first child); `SetUIStringAlt` on `*:2`. `SetUIStringEx` on `*:1`; on `*:2` it reached
  the icon in o49d, straight after `SetUIStringAlt` had written the same path, and not in
  o49f. Why is not known.
- `MessageEx` draws `Interface\Icons\Message Icons\glow_message_vaultboy_neutral.dds`,
  `player.AddItem f 7` the same folder's `glow_message_giftbox.dds`.
- Not covered: a critical hit, and the Pop-Up Message Icons mod itself. A handler that only
  writes the tile at once cannot change its own message's icon here, so the mod must do
  something else (write it later, or through another function).
