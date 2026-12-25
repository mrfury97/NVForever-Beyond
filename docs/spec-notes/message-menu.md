# Spec note: the message box

Tags as in `nif.md`: `[documented]` cites a page or file, `[observed]` says what was
looked at, `[hypothesis]` is a reading that nothing has confirmed yet. `[design]` marks
what is NVForever's own. Implementation: `engine/nvf-play/src/message_menu.rs` (the
box), `script_hud.rs` (what it holds, its keys), `crates/fnv-font` (the fonts,
`fonts.md`).

## 1. Sources

- **Two pictures from the owner**, 2026-10-11 (kept privately): a screenshot of the
  original's box for the message "Vance's Gun" (806 x 694, a cut from a larger screen),
  with a title, thirteen lines of text and an OK button; and a small picture (180 pixels
  wide) of a box without title, with three buttons one under the other. Every
  "[observed: screenshot]" is measured on the first.
- **The game's interface files** in the base archive `Fallout - Misc.bsa`:
  `menus\message_menu.xml` and the shared pieces it includes (`menus\prefabs\line.xml`,
  `vertical_fade_line.xml`, `bottom_bracket.xml`, `list_box.xml`,
  `list_box_template.xml`, `box.xml`, `brightness.xml`, `menus\globals.xml`). Described
  here in plain words; nothing of them is shipped.
- **The textures those files name**, in `Fallout - Textures2.bsa` under
  `textures\interface\shared\`: `line\fade_to_bottom.dds`, `line\fade_to_top.dds`,
  `background\solid_black.dds`, `solid.dds`. (`textures\interface\hud\` holds the
  compass, the crosshair and the meters; the message box uses none of them.)
- **The GECK wiki's "Message" page**, from the owner's export
  (`MiscWithmessage.xml`).

## 2. What the files say

[documented: GECK wiki, Message] A message has a title, a text and up to ten buttons,
each with conditions for showing. With the "Message Box" flag it is a box that stops
the game and waits for an answer; otherwise it is shown briefly at the top left with an
icon. Texts over 1023 characters crash the original.

[documented: `menus\message_menu.xml` and its pieces] In the interface's units:

- The box is at least 200 and at most 700 wide; 40 are kept free at the sides and 20
  above and below. Its width is "set in code". It is centred on the screen.
- At the top: a short line fading downwards at each end (40 high), and a horizontal
  line with the title standing in it. The title is in font 6, 10 above the line,
  starting 60 from the left; the line runs from the left end to 10 before the title and
  from 10 after it to the right end. Without a title the line is whole.
- The text is in font 2, wrapped at 620 (700 less the free 40 on both sides), starting
  40 from the left, and 15 under the title's bottom (the title's height, plus 20, less
  5, counted from the title's top). The file also has a place for a 100 x 100 icon left
  of the text, off unless the code turns it on; then the text is 120 narrower.
- Under the text, 20 lower than its bottom, a list of the buttons one under the other.
  A button's row is as high as its text and 20 more, with the text at the bottom of the
  row, centred; button texts wrap at 560. The row of the chosen button has a box around
  it, one unit less high than the row: a line all round at brightness 200 of 255 and a
  fill at 40 of 255 opacity and half brightness. The list scrolls if it grows over 420.
  Its buttons play `UIMenuOK` when clicked and `UIMenuFocus` when the pointer comes on
  them.
- The bottom line is 20 under the list, with a line at each end fading upwards.
- Behind it all is a black picture with soft upper and lower edges, a tenth wider and
  three tenths taller than the box and a little up and left of it; how opaque is "set
  in code".
- Lines are 2 thick on a PC (times a factor for the screen that the file does not give).
- Every part is in the interface's colour; none sets its own.
- The fonts are named by number; `Fallout_default.ini` gives font 2 as
  `Monofonto_Large` and font 6 as `Glow_Monofonto_VL_dialogs` (`fonts.md` §4).

## 3. What the screenshot adds

The screenshot's box is 763 pixels wide for the 700 units of a box with full-width
text, so one unit is 1.09 pixels there (a screen 1050 high for the interface's 960)
[observed]. In units, measured down from the top line:

| What | Measured | Reading |
|---|---|---|
| Title's letters stand at | 11.5 | 21.5 under the title's top (10 above the line) |
| Top line resumes after the title at | 237.7 from the left | 60 + the title's width by the font file (168) + 10 |
| First text line stands at | 58.0 | see below |
| Text lines apart | 34.8 | 35: the font's 31 and 4 |
| Frame of the button, top to bottom | 513.7 to 563.1 | row 51 high (31 + 20), frame one less |
| "OK" stands at | 548.9 | 35.2 under its row's top: 20 and 15 |
| Frame's width | 70.4 between its lines' middles, 72 outside | the text "OK" is 29 wide: the text and about 42 |
| Frame's middle | 3.7 right of the box's | the file centres the list 10 left and leaves room for a scroll bar at its left; 2.5 right if that room is 30 |
| Bottom line | 585.5 | row's bottom and 20 (584.7) |
| Corner lines, top and bottom | fade out over about 40 | |
| Lines' thickness | 2 pixel rows | 2 units |

From these, all [hypothesis] fitted to this one screenshot:

- A text's first line stands 15 under the text's top in font 2. With that, the button
  and the text agree, and the text starts 43 under the top line, which makes the
  title's height 38 (the title font's file says 34; 38 is its tallest glyph).
- A text of n lines is 31 + 35 (n - 1) high: with thirteen lines that puts the button's
  row at 514, as measured. One line is the font's 31, as the button's row shows.
- The box's width is the text's widest line and the two free 40s, within 200 to 700
  (the screenshot only shows the full 700).
- The background is nearly opaque: the room behind the box can hardly be made out.
  NVForever uses the Wait menu's 0.93 (`wait-menu.md` §2).
- The text is left-aligned, the buttons centred, the title at the left.
- The colour is amber; the brightest letters are near (255, 182, 66).

The small picture agrees where it can be read: no title and a whole top line, the text
at the left, three buttons one under the other about 50 apart, centred.

## 4. What NVForever does

- [design] A script's modal message can cover the open Pip-Boy. The message
  gets the input, and both its menu and the covered Pip-Boy page match
  `MenuMode` queries and explicitly numbered blocks. Unqualified `Begin
  MenuMode` blocks run once per scheduled tick. Answering the last queued
  message returns input to the same page without firing a Pip-Boy close or
  open event. A tutorial requested during the message waits for the queue.

- Draws the box by §2 and §3 with the game's two fonts and three textures, read from
  the owner's archives at run time. Without them (no archives) the same layout is drawn
  with Bevy's font and plain lines.
- The title is the message's name (MESG `FULL`); a box without buttons gets one "OK"
  button [observed: screenshot]. The label is fixed, not yet the game setting's.
- The first button is the chosen one when the box opens [hypothesis: the screenshot's
  OK is framed]. The pointer chooses the button it comes onto [documented: the list's
  rows take the pointer]; a click picks it. Up and Down move the choice and Enter picks
  it; number keys pick a button by its place; Space presses the OK of a box without
  buttons [design: the keys; the original's are not known from these sources].
- The box is made wide enough for its title and for the widest button's frame
  [design].
- The menus scripts open for character creation, which are not built yet, are shown as
  a placeholder in the same box.

- [design: owner's request, #8267] A box with more than 5 buttons shows 5 at a time in
  a list that scrolls, so the box stays on the screen (a mod's picker of twenty
  choices ran off both edges). The list is as tall as the tallest run of 5 rows, so the
  box keeps its size as it scrolls. The mouse wheel scrolls it (the choice moves only as
  far as it must to stay shown); Up and Down past the shown rows scroll to keep the
  chosen one in view, as a pointer's or a script's choice of a row out of sight does. A
  bar in the room left of the list shows which part is shown. Clicks, Enter and the
  number keys still answer with the button's place in the whole list. Boxes of 5 or
  fewer buttons are set out as before. A row that the scrolling
  brings under a pointer standing still is not chosen. The box drawn from its tiles
  (§5a) scrolls the same way.

Not built: the icon beside the text, the two sounds, the blur of the world behind
(the Wait menu note has the same gap), the player's own font and colour settings.

## 5a. Drawn from its file (T15a)

With `[UI] TileMenus=MessageMenu` (NVForever.ini, or the test aid
`NVF_PLAY_TEST_TILE_MENUS`) a message box is drawn from the game's `MessageMenu` tiles,
not by §4's code (`engine/nvf-play/src/tiles/menus.rs`; ui-tile-tree.md §6.2). Off, the
default, §4 stands. The panels of the other script menus (§4's placeholder) stay §4's.

- What the code writes, the file leaving it "set in code" [documented: the file's
  comments]: the title's and the text's strings (the title's `visible` 0 without one, so
  the file draws the top line whole), the icon's file and `visible` for a box with a
  picture, one row of the file's button template per button (its string, its index, its
  height: the text's and the template's 20; its place under the last), the list's width
  and height, the chosen row's place and height for the highlight box, the scroll bar's
  counts, the box's width, the background's opacity (0.93, as §3). Every text tile gets its
  measured width and height. The file's own expressions place everything else: the box
  centred on the screen, the title, the text under it, the list under the text, the
  bottom line under the list.
- [hypothesis, fitted to §3's screenshot] The list is as wide as the widest button's text
  and the menu's two `_horbuf` (80): its highlight box, the list less 37 by
  `list_box.xml`, is then 72 outside around "OK" (29 wide), as measured. A row stands at
  W/2 less half the list's width plus 22, so the frame's middle is 3.5 right of the box's
  (3.7 measured; §4's code uses 2.5).
- Lines: 2 pixels thick, `globals()`'s `_line_thickness` with the converter 960 / the
  window's height (menu-xml.md §4.2) [observed: hud_menus capture 2026-10-31, three
  window sizes; §3 measured 2 pixel rows].
- [design] The box's width: the widest of the text's place, widest line and `_horbuf`,
  the title's room (its place, width, the line's gap of 10 and its place again) and the
  list's width with two `_horbuf`, within the file's 200 and 700. If the shown rows
  are higher than the file's 420, the whole box falls back to §4's hand-built drawing.
- [design: owner's request, #8267] More than 5 buttons scroll as §4's: the list is as high
  as the tallest run of 5 rows, the 5 from the first shown stand in it and the others are
  hidden (`visible` 0). The file's own scroll bar is the indicator: one item more than the
  rows out of sight, 1 visible, its value the first shown row's place. The file moves a row
  up by that value times `_scroll_delta` [observed: barter-menu.md, on lists of the same
  `list_box_template.xml`; that the message box's rows do so: hypothesis], which the rows'
  `_y` makes good. The bar's arrows scroll one row, the areas past its marker 5; the
  marker's drag is not built.
  [observed: NVForever run with game data, 2026-12-24, reported on #9829] The list
  scrolls, but no bar is seen on the screen. The list has one (`lb_scrollbar` is among the
  paths the tile drawing needs), so something hides it; what does is open.
- Input: the pointer over a row chooses it, a click (or a script's ClickMenuButton)
  answers the box with that button; the keys stay §4's (a file's own key binding the
  hand-built keys lack, and a script's MenuTapKey, still act). The rows are made again
  for every new showing of a box (a box replaced by one alike in every word included;
  `Game::front_box`'s serial), so a script's click queued on the last box's rows answers
  nothing; a click queued on the box still on screen answers it. A panel with no box
  queued (the perks' choice list) is known by its words alone. The tile drawing is
  chosen only once the tree has built every path the model writes and the
  `MM_ButtonTemplate` row and its `ListItemText`; a missing path or template keeps §4's
  box and warns once with the missing path. Drawing and tile input use the same
  eligibility check, including the measured list-height limit [design].
- **Read from the original** [observed: hud_menus capture 2026-10-31, `MessageBoxEx`
  boxes at 1280 x 720, 1280 x 1024 and 1920 x 1080] and followed since:
  - **No row is chosen when a box opens**: `_highlight_y` -1, `_selected_height` 0, the
    highlight hidden; the pointer onto a row, or a key, chooses one (a tapped Down chose
    row 0). The tile-drawn box opens so (`MessagePanel::chosen`); its first Up or Down
    chooses the first row [design: Up as Down]; Enter with none chosen answers the first
    button, as §4's box [design: not captured]. §4's box keeps its first row chosen.
  - **An empty title is 14 x 38** (`visible` 0), so the text stands at y 43 and the box
    keeps the title's room (167 high for one line and one button): every empty `<text>`
    tile in a tiled menu is measured one space wide and one line high (its font's
    tallest glyph) via `draw::measure_written` [observed: hud_menus capture 2026-10-31
    for `MM_Title` (font 6) `14 x 38`; Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 +
    JIP LN 57.30 + JohnnyGuitar 5.28, 2026-12-08, `GSDocMitchellHouse`, pure vanilla
    `FalloutNV.esm`, isolated staging copy prepared via `fnvtool bsa extract` and
    `tools/capture/text_metrics_probe.py`: `P6856_EmptyText` (font 3)
    `w=14.000000 h=31.000000`, matching `P6856_FullText` (`A`, font 3)
    `w=14.000000 h=31.000000`].
  - A box replaced by one alike in every word is a new box: it opens with no row chosen
    (`MessagePanel::showing`, the queued box's serial).
  - **Font 2's texts** (the message, the rows' "Ok") stand 16 under their tile's top, a
    line 35 below the last, one line 32 high, so a row is 52 high: the tile renderer's
    per-font lines and pitches (`draw::text_base`, `draw::line_pitch`, `draw::measure`;
    #979 and its follow-up, fonts.md §3.1).
- **Still different from the original** (the old drawing stays the default until a
  screenshot comparison): the highlight box's faint fill is not drawn (a hotrect draws
  nothing; the capture read hudmain at brightness 128, alpha 40); the title and text of
  a MessageBoxEx box without a title are centred in the original (`justify` 2) and left
  here; the background's alpha is 193.8 there (237 here); the scroll bar's counts read 1
  and 1 for one button (2 and 2 here); the corner lines are the shared atlas's pieces.

[design] The answer frame still belongs to the box, including when the scripts
finish the answer before the hand-built Items page reads its keys. A tutorial
opened immediately by a message-close handler keeps the restored page beneath
it. If more message boxes are pending, the tutorial waits for them to finish.
TogglePipBoy closes the covered Pip-Boy page without answering the box. The
page's close event lowers the rendered Pip-Boy while the box still holds play.
CloseAllMenus answers the front box as OK and also closes the Pip-Boy,
including when another box is waiting.

## 5. Looking at one

`NVF_PLAY_TEST_SCRIPT=<seconds>:message:<MESG Editor ID or FormID>` shows a message as
`ShowMessage` would, outside the script that shows it (no script reads its button).
With `NVF_PLAY_TEST_SCRIPT_MENUS=off` it stays until answered.

Checked this way on 2026-10-11: the "Vance's Gun" message drawn in a 1680 x 1050 window
has the screenshot's line breaks, and its box, title, top line, text lines, button frame
and bottom line are each within 2 pixels of the screenshot's when both are measured from
the box's top left corner [observed].

[design, #5265] A stack quantity prompt under a scripted box follows the
Pip-Boy input gate for keys and pointer input, including the wheel, through
the frame that finishes the box's answer. Wheel input during the gate is
discarded. Fresh input can act on the uncovered prompt.
