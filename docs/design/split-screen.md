# Split screen: two players on one PC

Split screen puts a second player on the same PC. Player 2 is a co-op guest like any other
(`docs/design/coop-net-core.md`, world sync): in the host's world it is a stand-in actor, and
only its camera, controls, HUD and menus run in a game of its own. It is **off by default**,
needs the Co-op switch (Gameplay, Co-op), and a game that never turns it on is unchanged
[design].

## Two processes

- **Player 1's game** is the one the player started. Add Player 2 (the Co-op screen), the
  main menu's Split Screen entry (loads the newest save with split screen on) or `--split`
  turns it on. Once in the world it opens a lobby for this PC only, writes its session
  files and starts player 2's game.
- **Player 2's game** is this program again (`--split-p2 <session folder>`), started by
  player 1's, in a home of its own, joined to that lobby under the name Player 2. Its
  window is borderless on its half and never takes the focus. It plays the character its
  player picks on the Load Game page of its black main menu: one of four premades (Ranger,
  Bruiser, Talker, Scout), a copy of player 1's current character, or a save of its own.
- **When player 2's game cannot start** or stops with an error, split screen ends and
  player 1's corner says so; the reason is in player 1's log. When the reason is a write
  refused in NVForever's home (the session folder `split`, player 2's home and saves under
  it, its console file), the corner names the home folder (the player's own folder shown
  as `%USERPROFILE%`) and what may refuse it: Windows Security's Controlled folder access,
  the folder's permissions or OneDrive [hypothesis, #9225: a player's report, "Access is
  denied. (os error 5)" opening `split\p2-console.txt` while the same home was read]. It
  stays 8 seconds [design]. Nothing is written elsewhere instead: player 1's own saves and
  settings are in the same home, so the folder has to be allowed either way [design].

## Player 2's saves

Player 1's game writes five saves into player 2's home each time it starts split screen:
the four premades (the premade's defaults on top of player 1's newest save, starting
outside Doc Mitchell's house with the opening done) and `Premade - Current character`, a
copy of player 1's newest save as it is (joining takes only the character; the world is the
host's). They are fresh templates, so each session rewrites them. Their file names all start
with `Premade - `, which player 2's own saves (`Save <n>`, `quicksave`, `autosave`, or a name
its player typed) do not, so a generated save never overwrites one of theirs.

Player 2's own saves stay where they are, across sessions, and show on its Load Game page
next to the five. A save made from a premade is one of them: it keeps its progress, and the
next session does not touch it.

Why two processes: the world, its scripts and its memory are the host's. A second game
in the same process would need a second world; as a guest, player 2's game follows the
host's world as any guest's does and never runs it.

## The lobby

`nvf_coop::seam::loopback::Udp` is a UDP socket bound to 127.0.0.1 that refuses to send
anywhere else. The host's session runs on it with a random secret
(`nvf_coop::seam::SharedSecret`); the secret and the port go to player 2's game in
`p1.txt` (`join=127.0.0.1:<port>#<secret>`). Nothing is opened to the network: no router
port, no firewall prompt. Player 2's join, state and every later message go through the
host's checks (`nvf_coop::guard`, `crate::coop::checks`) like any guest's. When player 1's
game restarts for a load it opens the lobby again with the same secret; player 2's game
sees the new port in `p1.txt` and follows it (`Session::move_host`).
Player 2's game says Hello with one token for every run in the lobby, a mix of the secret
(`split::p2_token`), as a network guest keeps its key's token across runs. A pick or a load
hands player 2 over to a new process on a new loopback port with no goodbye, and the host
still holds the last run's slot then: with that token the new run takes the slot back. With
a new token each run it was given the next slot, and player 2's game said it joined as player
3 [observed: split screen with TTW, a pick from the Load page; design for the fix]. The host still
tells the new run from the last one by its new loopback port, a game started again
(`Event::Restarted`), and forgets the last run's trades and duels [design].

The lobby ends with split screen. It sits beside the network lobbies of
docs/design/coop-networking.md (`crate::coop::connect`, the encrypted `nvf_coop::stack::Stack`):
a join code of the form `127.0.0.1:<port>#<secret>` goes to the loopback lobby, any other code
to the network join. A game that is a guest in another player's lobby, or hosts a network
lobby, cannot start split screen (its entry is not offered): player 2 would join that lobby
through player 1's game, #3910's relay, which is not ported yet (coop-networking.md §17). A
load's restart hands a network lobby to the new run (`connect::hand_over`) but never split
screen's: `split.rs` opens it again itself with the secret it kept [design].
Player 2's game stays through the restart. The old run keeps the lobby open until it ends
and then goes without a goodbye (`coop.rs` `hand_over_on_load`), so player 2's game takes
the host for lost, not gone, and joins the new run's lobby when it opens; before, the
goodbye sent it to its main menu (#7090). It quits only once player 1's process has been
gone for 15 s. The run handing over names the new run's process in `p1.txt` (keeping the rest
of the file) as soon as it starts it, and the new run names itself there from its first
frames until it writes the whole file, so neither a load longer than that (20-37 s on some
machines, #2407) nor one long frame ends split screen (#7090). The new run then takes
player 2's game over.

### Opening it to online players [design]

Split screen's lobby is local and asks the matchmaking service for nothing: its Co-op page
(`Hosting::Local`) shows no code and no "asking for a code". Its own action, Open to online
players (`LobbyRequest::OpenOnline`, which carries the page's visibility, title and
password), asks for a code the normal online way (`connect::network_side`: an encrypted
`Stack` with `go_online`; join approval as the host's choices say) and
`Session::open_network` puts it beside player 2's loopback side (`seam::Together` and
`seam::TogetherAdmission`: a peer is answered on the side it was heard on, and the loopback
secret admits only a Hello from this PC). The page then shows the code (also written to
lobby-code.txt) and Close to online players (`LobbyRequest::CloseOnline`): online guests are
told, the code is given back, the file removed, and player 2 stays. If the service cannot be
reached the page says why and the lobby stays local; no address code is tried for split
screen. Online guests and player 2 share the lobby's six places. A load's restart still
keeps only the loopback lobby: it comes back closed to online players. The wire is
unchanged. Single player and an ordinary hosted lobby are unchanged.

## Input

- This PC's keyboard and mouse are player 1's. Player 2's game drops them before anything
  reads them (`bevy::winit::hardware_input`, the vendored bevy_winit; off unless asked).
- Controllers are given out when split screen starts. A player 1 who plays on a
  controller (the Input Device setting) keeps the one it last used, or takes the first;
  player 2 gets the next. A player 1 on the keyboard and mouse needs none, so player 2 is
  dealt first: any controller but the one player 1 last used, or that one when it is the
  only one (one controller plus the keyboard and mouse: the controller is player 2's,
  #6107); player 1 keeps its last-used one only when there is another for player 2.
- Only real controllers are dealt: a device gilrs found no mapping for (not a driver's
  gamepad, nothing in the controller database; a keyboard's or mouse's extra HID interface
  can call itself a game controller [hypothesis: #6303's vendor 0x3434 device]) is not
  given out unless it sent input. Pressing A on any controller while player 2 has none
  makes it player 2's, a keyboard and mouse player 1's own one too. A mapped controller
  plugged in while player 2 has none is player 2's. The dealing line in the log names each
  connected device's vendor, product and mapping.
- Player 1's game relays player 2's buttons and sticks over loopback UDP, and player
  2's game plays them as a controller of its own. What arrives is checked: finite values in
  range, the longest name, nothing left over, from player 1's port only, at a bounded rate
  (`PadState::decode`, `PadGuard`).

## Windows

Player 1's window takes the top half (the left half side by side; Display, Screen, Split
screen layout), player 2's the other, owned by player 1's so they move and minimise
together. A black backdrop under both covers the monitor while split screen is on. The
taskbar is lowered by marking player 1's window full screen for it.

On Linux the windows are X11 ones: Wayland lets no program place its own windows, so
split screen's games (`--split`, `--split-p2`, a load's restart of player 1's) ask the event
loop for X11, XWayland under a Wayland desktop (`split::window_system_at_start`, the
`window_system` patch of the vendored bevy_winit). Add Player 2 in a game already on a
Wayland window sends the player to the main menu's Split Screen entry, whose load restarts
the game with split screen on; a desktop with no X11 at all cannot run it, and says so
[design]. Whether the other game is still running is read from `/proc/<pid>/stat` (its state
and start time [documented: proc(5)]), so player 2's game quits once player 1's is gone. The
owning, stacking, focus hand-back and black backdrop are Windows' only for now: on Linux the
halves are two placed borderless windows.

## What is drawn

- The HUD and menus are scaled for the half (`nvf_play::interface::split_ui_factors`); the
  HUD pieces are made again when the scale changes (`HudRebuild`).
- The field of view of a wide half keeps the horizontal angle the setting has at 16:9
  (`split::view`).
- Sound: while player 2 is in player 1's place, player 1's game plays the world for both
  (`SecondListener`) and player 2's plays its interface and its own conversation; apart,
  each plays its own world. The other half is lowered during a conversation.
- Draw distances drop to 75% and the sun's shadows to 70%, with the shadow maps one size
  smaller, while split screen is on (`draw_distance::split_profile`); the settings keep the
  player's own values.

## Not in this part

- Player 2 joining a lobby of another player, or player 1's network lobby, through player 1's
  game (#3910's relay: `Msg::Relayed` and a guest that takes games behind it).
- The XP catch-up and the premades' progress kept with the host save.
- A cover over the windows while a load restarts: the backdrop's black shows meanwhile.
- A memory budget for player 2's game.
- On Linux: one X11 container window holding both halves (the black backdrop, over the
  panels, the keyboard kept with player 1's half).
