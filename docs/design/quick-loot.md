# Quick Loot

A design feature, not a parity target: the original has no such list. It follows Fallout 4's
looting list (#2933), in the original's HUD look. Every figure here is a design choice
[design, #2933] unless tagged otherwise.

## 1. What it does

With the NVF Features › Quick Loot row **Enabled** on (off by default), a container, a body
or, while sneaking, a person under the crosshair shows what it holds in a framed list beside
the crosshair. The game does not stop for it.

| Key (the player's binding) | What it does |
|---|---|
| Activate (E) | takes the selected stack (a pocket: steals it, rolling its chance); on an empty list, opens the full menu as Wait does (#9163) |
| Ready Item (R) | takes everything; not from a pocket, where each item is its own roll |
| Wait (T) | opens the full container or pickpocket menu, as Activate would without Quick Loot |
| mouse wheel | moves the selection (up moves it up) |

Activate on an empty list opens the full container or pickpocket menu, as it does without
Quick Loot [design, #9163]: an empty, owned dresser in TTW's Andale took no key at all
before, and to a player it looked like one that could not be opened (player report
R-8W95B72J). The menu shows it holds nothing and lets the player put items in. Ready Item on
an empty list still does nothing.

While the list shows, those keys do nothing else: no reload or holster, no Wait menu, no
camera zoom, scope zoom or hotkey step, no grab (`quick_loot::holds_input`, read by
`control`, `wait`, `weapon_wheel`, `aim_zoom`, `grab`, `activate`). The crosshair's prompt
is not drawn while it shows: the list stands for it.

## 2. What shows it

The activation target (`activate::Target`) is:

- a container that opens (`Action::Open` on a CONT). A locked one keeps its lock prompt;
- a body or an ash pile to search (`Action::Search`); the ash pile lists its actor's items;
- a pocket the player may pick (`Action::Steal` with no refusal,
  `fnv_game::Game::pickpocket_refusal`). One that has caught the player keeps its prompt.

Not on a container or body whose script's OnActivate block replaces or may block the search,
one set off by its activate parents only, or one that cannot be activated: the game's own
activation decides those, so their prompt stays and E acts as it always did.

An OnActivate block that **passes the activation on** only adds to the search, so the list
shows (#9700, player report: Quick Loot never opened on the bodies of Primm's residents).
`PrimmResidentScript` (FalloutNV.esm SCPT 0x000E4490, on Johnson Nash, Ruby Nash and the
Primm Residents) notes the citizen for the sheriff petition on a condition and then calls a
bare `Activate`, the default action for whoever activated it [observed: `fnvtool script
decompile`; documented: GECK wiki Activate]. The rule is read from the compiled block, never
from a name (`fnv_game::data::Compiled::on_activate_passes_on`) [design, #9700: the narrow
rule]:

- the block reaches a bare `Activate` (no reference before it, no arguments) whatever its
  conditions come to: one in the block's own list of statements, or in every arm of an `If`
  that has an `Else`;
- a `Return` that may run before it, a `GoTo`, a loop as the only place it is called, or a
  statement the decoder could not explain make the answer no. So does `Activate` on a
  condition only (a trunk that opens once a quest allows it): that block may refuse the
  search, and what it shows in the search's place is its own.

Looking at the body runs nothing. The block runs at the **first take of each showing of the
list**, with everything it does, as E's activation runs it (the extender's OnActivate and
ShowOff:OnPreActivate first, whose veto stops the take); the block's own `Activate` opens no
menu, the list being what the player takes from (`script::Runtime::quick_loot_block`). Once
per showing and not per take: one search with E runs the block once however many items are
then taken, and a block that counts or shows a message would do so for every item otherwise
[design, #9700]. The list is shown anew when the crosshair comes back to the target or play
resumes, as the menu is opened anew. T's full menu is E's activation, block and all.

A pocket follows what E does while sneaking:
`activate::activate` opens the pickpocket menu for `Action::Steal` before any script runs,
asking only `pickpocket_refusal`, so a living actor whose script has an OnActivate block
(Fallout 3's Lucas Simms, `LucasSimmsScript`, as #6530 read `Fallout3.esm`) gets its list [design: matches our E;
whether the original runs OnActivate before pickpocketing is [hypothesis], observer check
6530-pickpocket-onactivate]. Nor on a container whose script calls `IsAnimPlaying` (#5795):
Fallout 3's `VendorMerchantContainerScript` fills a vendor trunk only once its lid has played,
so the full menu opens it, lid first. A perk's activate choices on a body (Cannibal and the like) are
not offered by E or R; T's full menu path offers them as before. Not under the weapon wheel, VATS, the character
creator, a kill camera, an idle that holds the camera, or a script's DisablePlayerControls
(movement or rollover text). Not while the HUD is hidden (its keys then do what they always do).
Not while a scripted HUD quick-loot mod is active (`quick_loot::mod_quick_loot_active` [design]):
for Just Assorted Mods' Just Loot Menu (`JustAssortedMods.esp` / `menus/prefabs/JLM/JLM.xml`,
injected into `HUDMainMenu/JLM`; no DLL or source consulted), NVForever suppresses its own list
when `HUDMainMenu/JLM/_JLMVisible > 0`, or when `Control::Rest`'s binding is script-blocked
(`DisableKey`) while `HUDMainMenu/JLM/_JLMExists > 0` ([hypothesis]: `JLMCrosshairEventHandler`
calls `DisableKey` one frame before `JLMMainLoopEventHandler` sets `_JLMVisible = 1`, so this
closes the first-frame window while keeping NVForever's list active when JLM is absent or
disabled in MCM). With `JustAssortedMods.esp` enabled and Quick Loot on, the launcher's Mods page,
the row's note on its Settings page and the game's log (`mod overlap (jlm-quick-loot)`) say
so and how to keep one (`nvf_settings_layout::mod_overlap`, #8682); a warning only.
The list stays on a reference only while it stays what it was: a pocket whose owner stands up,
dies or turns hostile, a knocked-out body that wakes, or a change of theft makes the list anew
(or none). The frame a list appears it takes no keys (the systems that read Ready Item and the
wheel before it saw no list).

## 3. The rules are the container menu's

The list is a `menu::model::MenuModel` opened on the target as the container menu opens it,
the pickpocket's `Steal` (rules, both Sneak skills, its seeded rolls) included. So:

- someone else's container: a take is theft (`crime::ItemsTaken`; karma and witnesses as
  in the menu); the list and its keys are in the crime colour, "Steal" and "Steal All";
- a pocket: each take rolls the stack's chance (`Steal::chance` for the whole stack, the
  figure the list shows); a failure is caught (`pickpocket::Pickpocketed`), the list closes
  and stays closed on that person;
- a body's dropped weapon is a row and is picked up from the ground when taken.

Only a take is sounded as one: while the list shows the game runs on, and a shot's spent
ammo or a hotkeyed Stimpak is not a take. A take raises no "X added" corner message, as the
Quick Loot mod shows none [design: the mod's behaviour per the player reports; #5498]; a
pick-up in the world and the full container menu keep theirs. Each take has its item's
pick-up sound (Take All its own sound), as in the menu. The rows are read again every half second and after each take.

## 4. Look

Design A of five mockups (#2933), with the changes after the first build: a dark backing (the **Background opacity** slider, 0% to 100%, 70% by default) between two HUD-coloured lines with short ticks at their
ends; the name and the selection's place ("3/8") over a rule; up to six rows, the selection
boxed and filled faintly; a short bar above or below where more rows are; the keys' lines under
the box, centred on it. The name and the rows' words start at one line; the box is at least as
wide as the keys' line with that room before it on both sides, wider for wider rows. The item
names and counts are in the figures' size (regular), the name over the rule in its own. Every line of words is one height, the rows' (40 units): the name's, the columns' heads', each
row's and the keys' line; the words' capitals are centred in it, whatever their face (the
game font's capitals measured by their ink: its glyph pictures carry room for the glow).
The box is centred on the crosshair's height whatever its rows, and starts 150 units right of
the crosshair; it is never wider than the room to the right bracket of the HUD's bottom right
pieces (`hud::RIGHT_EDGE_IN`): a name too long for that is cut with "...", before its count, which always shows; a list wider than that room even so (every column on a narrow screen, long keys) is drawn smaller until it fits. The container's own name widens the box as far as the room allows. The bars' edges are on whole screen pixels, so equal rooms look equal. In the HUD colour
(`interface::amber`, recoloured with it), the crime colour for theft, at its own scale
(the **Scale** row, 50% to 100% in steps of 10%, 100% by default; not the HUD
scale), in the Menu Font row's font (the game's font 7, or the sharp font,
`pause::MenuFont`), redrawn when either changes. Its own words (keys, heads, Empty) follow the Language row (`lang/*.toml`). The place and the columns' heads are in the
small face (font 3, or the sharp font's small size in bold); the columns' figures in the same
size, not bold.

Columns, each with its own row (all off by default, greyed while Quick Loot is off): **Show
weight**, **Show value**, **Show value per weight**; a pocket always shows each item's
**chance**. With no column the count stands right-aligned in a column of its own; with any,
it goes beside the name, "Stimpak (2)", and the heads' line has **ITEM** over the names, where they start; the heads at 50% opacity [design, #2933]. The columns are as wide as their
widest figure in the drawn font, 40 units apart, so they align in both fonts.

Each drawing checks itself (`quick_loot::overlaps`: texts that meet, a text outside the list
or off its row) and logs `quick loot: drawn "<name>" (… font Original|Sharp …): no overlaps`,
or what overlaps; the unit tests run it for every combination of columns in both fonts.

## 5. Not done

- A controller has no wheel: its D-pad still steps the hotkeys; the selection moves with the
  mouse only.
- MenuMode 1008 scripts (GetMenuTargetRef), the menu's open and close events and a
  container's open animation and sounds do not run for the list; T's full menu runs them.
  Each take from a container or a body (E or R) is the player's activation of it without
  the menu: the extender's OnActivate and ShowOff:OnPreActivate run first, as for E's full
  menu, and a veto from the latter stops that take (`Game::quick_loot_activation`) [design,
  #9036: so that loot-animation mods such as B42 Loot hear a take; which event B42 Loot uses
  is [hypothesis], observer check 9036-b42-loot-container-hook]. A pocket's take sends none,
  as E's pickpocket menu sends none. On a target whose OnActivate block passes the
  activation on (§2, #9700) the first take of a showing is the whole activation, block
  included; the later ones send the events only.
