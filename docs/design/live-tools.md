# Live in-game tools and the tool kit

A live tool is a panel over the running game: the visual preset editor today
(`engine/nvforever/src/preset_editor/`, #5831), Photo Mode and the other panels later
(#6016). These are NVForever's additions, not the original game's [design].

## What a live tool is

- **The screen hold** (`engine/nvf-play/src/live_tool.rs`, `LiveTool`): while a tool is
  open it holds the play controls, frees the pointer and stops the look; Esc opens no
  pause menu; a text field of the tool keeps typed keys from the console and the radio
  [observed: the code; the `preset-editor` smoke scenario].
- **The tool panel** (`engine/nvforever/src/tool_panel.rs`): bevy_egui, registered only
  with `--play`. No camera carries an egui context until a tool opens, and the close frees
  what egui left behind (its view link and its textures) [observed: the code; the
  `tool-panel` smoke scenario].
- **The tool kit** (`engine/nvf-play/src/tool_kit/`, slice 1 of #6016): one egui toolkit
  and one look for every tool. A tool asks for a `ToolWindow` and fills it with rows; the
  kit draws them and egui does the interaction [design].

## The look

The kit shares one colour/font/scale language in two surfaces (`Surface::Soft` and
`Surface::Framed`), both drawn strictly in the player's HUD colour and Roboto Condensed
(`tool_kit/look.rs`, each token with where it comes from) [design]:

- **`Surface::Soft`** (Photo Mode's model [observed: `engine/nvf-play/src/photo_mode.rs`]):
  a borderless, wide-feathered dark sheet (`SHEET_RINGS = 4`, ~160-unit fade), roomy text
  (`ENTRY_EM = 31`), underlined tabs, and bare-text buttons.
- **`Surface::Framed`** (utilitarian tools such as the visual preset editor [design]): a
  crisp bounded dark panel (`FRAMED_BACKDROP = 0.94`, sharp corners) with a 1-unit
  HUD-colour hairline border, four New Vegas-style corner ticks, a subtly tinted header
  bar, tighter compact typography (`FRAMED_ENTRY_EM = 25`, `ROW_FRAMED = 34`), framed
  tabs, section headings with trailing rules, recessed dark channels/boxes for sliders,
  choices and numeric readouts, and 1-unit-bordered action buttons — leaving the 3D scene
  outside the panel rectangle un-vignetted for live exposure and colour judgment.

| What | Soft (`Photo Mode`) | Framed (`Visual Preset Editor`, utilitarian tools) |
|---|---|---|
| Sheet | four stepped blurred dark rectangles (`TOP_MENU_SHADE`), ~160-unit fade, no frame [design] | bounded dark rectangle (`0.94`), 1-unit HUD hairline border, 4 bright corner ticks, tinted header band [design] |
| Values and buttons | bare drag-or-type values (2–4 decimals) and frameless text buttons [design] | recessed dark value boxes (1-unit border, bright on hover/focus) and 1-unit-bordered buttons [design] |
| Brightness | 255 title, chosen tab, hovered/focused row; 170 rest; 120 dim; 70 disabled [observed: photo_mode.rs] | same HUD tones plus 225 emphasis (section headings, resting slider thumb) and 170 inactive tabs on the crisp dark surface [design] |
| Rows | `>` marker + faint bar; `< value >`; 2-unit rail / 4-unit fill / 6×18 tick [observed: photo_mode.rs] | 2-unit left accent bar + `>` + faint bar; bordered `<` / value / `>`; 6-unit recessed slider slot + 6×16 tick; section headings with trailing rule [design] |
| Tabs | spread with ≥16-unit gaps, chosen underlined, rule under strip [observed: photo_mode.rs] | bordered active tab cell with HUD tint + bottom accent bar across a 1-unit rule; widens for long translations [design] |
| Type | Roboto Condensed: 31 rows, 24 small, 36 bold title [documented: vector_font.rs] | Roboto Condensed: 25 compact rows, 21 small, 28 bold title [design] |

- **The HUD colour, always** [design]: every colour is the live HUD colour at a
  brightness or under an alpha, or black (`tool_kit/theme.rs`); egui's greys and blues are
  replaced, so tooltips and popups follow it too. A change of the HUD colour on the
  settings page shows at the next frame.
- **The menu scale** [design]: one egui point is one interface unit. The kit sets egui's
  pixels per point to the view's height over 960 times the menu scale, the scale Photo
  Mode draws at, so a tool takes the same share of the screen at every resolution as the
  interface does.
- **The desktop scale does not enlarge it** [design]: egui draws at a zoom over the
  operating system's scale, which bevy_egui hands it from the camera and which may arrive
  only after the panel's first pass or change with the monitor [documented: bevy_egui
  0.43.1 `input.rs`, egui 0.36.2 `Context::set_pixels_per_point`]. The kit asks for its
  pixels per point on every pass, so the zoom is worked out again whenever that scale
  changes, and a pass drawn at another scale is laid out again at the right one within the
  frame (egui's `request_discard`); the interface, laid out in parts of the view's height,
  ignores that scale too. The test `keep_applies_once_per_change` covers a 150 % scale
  arriving late and a move to a 100 % monitor, each drawn right in the frame it comes; whether it holds on a real high-DPI desktop is [hypothesis] until
  pictured.
- **The style on a change only** [design]: the style is set when the panel opens (before
  anything is drawn) and again only when the HUD colour changes; any change of the HUD
  colour, the menu scale or the view's height is logged as `tool kit: look for HUD colour
  <r>,<g>,<b> at <ppu> px per unit`.
- Whether egui's colours on an HDR picture match Bevy UI's exactly is [hypothesis]: to be
  checked in pictures with the HUD in frame.

## The shell and the rows

- **The window** (`tool_kit/window.rs`): anchored at the view's top right (70 units from
  the right on `Surface::Soft` as Photo Mode's panel, 28 on `Surface::Framed`; 210 from
  the top unless the tool asks for another), not movable; the title, an optional subtitle,
  tabs, bodies of rows, dividers (`rule`), notice lines and help lines. A body taller than
  the view scrolls, and the window keeps the height of its tallest body while open so
  switching tabs does not make it jump (forgotten when it opens again). Dialogs
  (`ToolModal`, or the `modal` shorthand for `Surface::Soft`) are centred, over a darkened
  screen, on the chosen surface with an optional title bar [design].
- **The rows** (`tool_kit/rows.rs`): heading, line, rule, choice, slider, toggle ("On"
  and "Off", already in the language files), button, a bar of buttons, a list and a text
  field, in two densities (Photo Mode's roomy rows, or compact rows with the label, track and value on
  one line). A slider is egui's slider for the input under the kit's drawing, and its
  value egui's drag-or-type box, so dragging, clicking the rail and typing a value work as
  before [design].
- **No text of its own** [design]: the kit draws the words the tool gives it, as written.

## The focus model

Every row registers in order with its kind, label, rectangle, click targets and whether
it can be used (`Nav`, `RowInfo`), kept in egui's memory under the window's id; a row is
drawn highlighted when the pointer is on it or the focus names it [design]. Slice 1 is
mouse only and never sets the focus. Slice 2 moves the focus with the keys and the pad
(up and down between focusable rows, left and right to step a choice or a slider, the
confirm key to press) and builds the help lines from the row kinds and the device; the
row methods already return what a press will return, so no tool is rewritten [design].

## Still to come

Slice 2: keys and pad, help lines. Slice 3: the tool panel (the bevy_egui plugin, the
camera) moves into the kit. Slice 4: Photo Mode on the kit. Slice 5: how to write a tool.

## Known limits for Photo Mode (slice 4)

Not built in slice 1 [design]: slider rows take egui's automatic number format and
egui's own steps, so Photo Mode's values (degrees, f-stops, named steps) need a custom
format and step per row, and its read-only value rows need a row kind of their own. A
window not drawn for one egui pass counts as opened again and forgets its kept sizes
(`Nav`), so hiding the panel for a single frame (a screenshot) would reset them; Photo
Mode will need a hide that keeps the window's state.
