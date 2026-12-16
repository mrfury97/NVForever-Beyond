# Player-made launcher themes

Status: phase 1 (custom colours, the editor, the way back, the update popup) is built in #6950, on top
of the built-in themes (#6752); phase 2 (the background picture) is built in #7078; phase 3 (button
pictures, the window icon) is planned. The maintainer answered #6949's questions on 2026-12-09. Everything here is [design]: no value or
behaviour is read from the games. The built-in themes are `docs/design/launcher-themes.md`. Code:
`src/theme.rs` (the palette at run time), `src/readable.rs` (the readability table, Simple mode),
`src/custom_theme.rs` (files, names, theme.json), `src/app/themes.rs` (the dropdown, editor, popup).
The player page is `docs/launcher-themes.md`.

## Why

Players asked for a launcher they can make their own: their colours (a hot pink launcher if they
want one), a picture behind it and on its buttons, their own window icon. NVForever's built-in
themes (Classic, Mojave amber, Phosphor green) stay exactly as they are, and getting back to one is
always one click.

## Goals

- **Customise…** in the theme dropdown copies the theme in use into a new custom theme the player
  names, and opens an editor.
- **Simple** mode: two pickers, **Background** and **Accent**; everything else is worked out to stay
  readable. **Advanced** mode: every colour, the look switches and the pictures.
- **Show** previews edits across the launcher; **Save & Apply** keeps them.
- A revert that always works, even when a custom theme is unreadable.
- Any number of custom themes, kept across launcher updates.

## Non-goals

- Changing the built-in themes. A custom theme is a copy; the built-ins are never edited.
- Fonts; animated pictures; the Android launcher (stays Classic); the game's in-game UI colour.
- Sharing themes (zip import or export, a gallery). Copying a theme folder by hand may be documented
  later, after this is merged.
- Steam Deck Game Mode (no file manager or drag-and-drop there; Desktop Mode works).

## Anti-goals

- Shipping pictures. NVForever ships none; pictures players add are their own files, and the docs say
  not to use or share game art (LEGAL.md).
- An unreadable launcher by default: Simple mode can't make one, and the way back always stays readable.
- Writing anywhere but the launcher's home (`EngineHome`, the folder of `NVForever.ini`).

## Phases

Each phase is its own issue and pull request.

1. Custom colours, the editor, revert and the update popup.
2. A background picture behind the whole window.
3. Pictures on buttons and the window icon (after #6646, which touches the same buttons).

## Design

### Where themes live

- `<home>/themes/<folder>/theme.json` (+ its pictures from phase 2). `<home>` is the launcher's home.
- `NVForever.ini` `[Launcher] Theme=custom:<folder>`; the built-in ids stay `classic`, `mojave`,
  `phosphor`.
- The player names the theme. The folder is that name with characters a folder can't hold replaced by
  `-`. Refused, with a message: `; # = [ ]`, a leading `.`, a built-in theme's name (ignoring case),
  Windows reserved names (`CON`, `NUL`, `COM1`…), names over 40 characters, and a folder name already
  taken (compared after replacement, ignoring case). The Windows rules apply on every system.
- The shown name is theme.json's `name` when it maps to the folder name; otherwise (a folder renamed by
  hand) the folder name is the id and the shown name, and is written back on the next save. Two folders
  that collide ignoring case: the later in case-folded order is skipped with a message.
- At start only the theme.json files are read (each capped at 64 KB before parsing). The folder is
  rescanned the same way when the dropdown opens. Folders starting with `.` are skipped.
- Nothing is written before the first Save & Apply. Saving goes through `<home>/themes/.staging-<random>`
  (removed at start if left over) and a rename; re-saving an existing theme writes file by file,
  theme.json last. Deleting moves the folder to the system trash (`trash`), after a confirm; where the
  trash fails, a second confirm offers a permanent delete.
- The `themes` folder lives in the home beside `saves\` (listed in `install-layout.md`). Nothing
  NVForever ships deletes the home on desktop (the release is a folder; there is no uninstaller); on
  Android, uninstalling the app deletes the home, saves and themes alike (`android.md`).

### theme.json

```json
{
  "version": 1,
  "name": "Hot Pink",
  "author": "",
  "based_on": "classic",
  "mode": "simple",
  "simple": { "background": "#FF69B4", "accent": "#7A1FA2" },
  "hand_picked": ["text"],
  "palette": { "gold": "#7A1FA2", "bg": "#FF69B4", "...": "every Palette field, #RRGGBB" },
  "look": { "corner": 4, "upper_headings": false, "glow": false, "scanlines": false },
  "picture": { "file": "background.png", "fit": "cover", "panel_opacity": 85, "copied": true },
  "passed": true
}
```

- Colours are `#RRGGBB` (eframe has no `serde` feature, so `Color32` is written by hand). `corner` is
  clamped to 0-16. `author` is optional, one line, up to 60 characters.
- Fields the launcher doesn't know are kept when it saves the file again.
- `passed` records whether the theme passed the readability table when it was saved (the update popup
  compares against it).
- `picture` (phase 2): `file` is a bare name in the theme's folder (no separators, `..`, `:`, device
  names, trailing dot or space; extension png, jpg, jpeg or webp); `fit` is `cover`, `contain` or
  `stretch` (an unknown value is drawn as Cover and kept until the player picks one); `panel_opacity` is
  the requested percent, kept as asked while the floor is higher; `copied` marks a file the launcher
  copied in under its own name (`background.<ext>`, `background-<n>.<ext>`), the only kind it ever
  replaces or deletes. Unknown keys are kept.
- `version` is the launcher's theme-format number. An older file gets the colour slots it lacks from its
  built-in theme, in memory only; the file is rewritten on the player's next Save & Apply.

### The palette at run time

- The palette in use lives in a `thread_local!` `Cell<Palette>`; `theme::p()` returns a copy (`Palette`
  is `Copy`, so `theme::p().gold` call sites stay as they are).
- The App owns a theme registry (built-ins and custom themes, by id, case-insensitive). It resolves the
  INI's id at start, in `reload_ini` and on Save, then calls `theme::set_palette`. An id it can't resolve
  gives Classic and a lasting note in the dropdown tooltip; the INI is left as it is.
- **Show** is a preview layer above the saved palette that `reload_ini` never clears. It ends when the
  player turns it off, saves, or closes the editor.
- `theme_applied` becomes a revision number, so re-saving the theme in use applies it again.
- New palette fields: `accent_text` (accent-coloured text and links; equal to `gold` in the built-ins)
  and `on_bad` (text on red fills such as "Delete them", `app.rs:3275`; equal to `on_gold` in the
  built-ins). The 26 text uses of `gold` in `app.rs` (`.color(theme::p().gold)`) and egui's
  hyperlink colour (`theme.rs:372`) read `accent_text`. The built-ins
  look exactly as before.
- The frame (#6752's `own_frame`): every palette but Classic's draws egui's window and menu frame,
  hover and press fills and open widget in its own colours and corners (window and menu radius 0 when
  square, else the corner but at least 6). A custom theme whose colours or look differ from Classic gets
  it; an unedited copy of Classic looks exactly like Classic.
- `apply()` (through `style_for`) also sets egui's own widget colours from a custom theme's palette
  (widget text and marks, combo arrows, slider and scrollbar handles, the text cursor). The built-in
  themes keep egui's dark marks, so they draw pixel for pixel as #6752 does (compared by screenshot on
  the Settings and Game folder pages). A test lists every `Visuals` colour it sets. A theme with dark
  text uses egui's light base; one with light text the dark base. Glyph gamma stays 0.75: the light
  screenshots show no defect.

### Readability

All ratios are WCAG contrast ratios. One table, used by the tests, the editor's warnings, the
Save & Apply confirm and the update popup:

| Pair | Floor |
|---|---|
| `text`, `weak` on `bg`, `panel`, `card`, `button`, `button_hover`, `button_active`, `selected` | 4.5:1 |
| `text` on `selection` | 4.5:1 |
| `accent_text` on `bg`, `panel`, `card`, `button`, `selected` | 4.5:1 |
| `gold_text` on `bg`, `panel`, `card` | 4.5:1 |
| `on_gold` on `gold`, `gold_hover`; `on_bad` on `bad` | 4.5:1 |
| the big buttons' second line on their fill: drawn at 80% (`gamma_multiply(0.8)`) where that keeps 4.5:1, else at full strength (`readable::sub_line`; the built-ins keep 80%) | 4.5:1 |
| `bad`, `good`, `loser`, `separator` on `bg`, `panel`, `card` | 4.5:1 |
| text on the button-picture plate (phase 3) | 4.5:1 |
| `gold_dim` on `bg`, `panel`, `card`; egui's check and radio marks on button states | 3:1 (warning only) |
| `gold` (as a fill or stroke) on `bg`, `panel` | 3:1 (warning only) |
| `good`, `bad`, `gold` apart from each other | OKLab distance 0.10 or more |

- `line` has no floor, as on main. None of the built-ins reaches 3:1 on `bg` and `panel` (Classic
  1.35-1.45:1, Mojave amber 1.72-1.81:1, Phosphor green 1.88-1.97:1). Panel and window borders are
  decorative, but `line` is also the resting edge of controls (`widgets.inactive.bg_stroke`: an unchecked
  checkbox, a text box), where 3:1 is the usual floor for a control's edge. This work keeps the built-ins'
  look; raising `line` is left to the maintainer as a follow-up (#6949).
- `winner` equals `good` (as in every built-in).
- A theme **fails the table** when a 4.5:1 pair fails. Only that triggers the "Save anyway?" confirm,
  the dropdown's switch to the base colours and the update popup; 3:1 pairs and the distance show a
  warning in the editor.
- Named exceptions for the built-ins record the exact pair and colours: Classic `weak` on
  `button_active` (`#9AA3B2` on `#333B4D`, 4.41:1; dim text on a button only while it is held down, kept
  so Classic stays main's look). A custom theme keeps an exception while both colours of
  that pair are unchanged. (Checked against `theme.rs`'s values: Mojave amber and Phosphor green pass every
  4.5:1 pair; the smallest OKLab distance in any built-in is Mojave's `good`-`gold`, 0.125.)
- Scanlines: the darkened pairs are checked the same way (as `scanlines_keep_text_readable` does for the
  built-ins) when a custom theme offers scanlines.

### Simple mode's colours

Inputs: Background `B` and Accent `A`, and the base built-in theme the custom theme was made from. The
derivation is relative to that base: unchanged inputs give the base palette exactly (a property test).

1. **Text side.** Light text on a dark `B`, dark text on a light `B`: the side where white or black has the
   higher contrast on `B`. `text` and `weak` keep the base's lightness gap from that end, adjusted until
   both reach 4.5:1 on every surface in the table.
2. **Surfaces.** For `panel`, `card`, `button`, `button_hover`, `button_active` and `selected`, the base's
   OKLab lightness difference from its `bg` is applied to `B`, toward the text side (lighter on a dark
   theme, darker on a light one), with the base's hue offset kept. If the steps don't keep `text` and `weak`
   at 4.5:1 on `button_active`, they shrink.
3. **Accent.** `gold = A` exactly, never moved. `gold_hover` keeps the base's offset from `gold`.
   `accent_text` is `A` if it passes its row of the table, else `A` moved in lightness toward the text side
   until it does. `gold_text` the same, from the base's offset. `gold_dim` toward 3:1. `on_gold` and `on_bad`:
   the base's colour if it passes, else black or white, whichever reads better on every fill they are drawn
   on.
4. **Tints.** `button_hover`, `selected` and `selection` carry the base's accent tint, scaled down until
   the table holds.
5. **Status colours.** `bad`, `good` (= `winner`), `loser` and `separator` keep the base's hue and move in
   lightness until they reach 4.5:1 on their surfaces, then in hue until `good`, `bad` and `gold` are 0.10
   apart in OKLab.
6. **Nudge.** Only if `text` can't reach 7:1 on `B`, or the surface steps run out of the 0-1 lightness
   range, `B` itself moves in lightness, away from the text side, by the smallest amount that fixes it. The
   picker keeps the player's value; the editor shows the value used, with "adjusted for readability".

Colours the player picked by hand (`hand_picked`) are never derived again; a per-colour **Reset** clears the mark.
The look switches (corner, capital headings, glow, scanlines) are untouched by Simple mode.

### The editor

- An egui window inside the launcher, opened by **Customise…** (a new theme, made from the theme in use;
  from a custom theme it keeps the same built-in as base) or **Edit <name>…** (shown while a custom theme is
  in use). The suggested name is "<Built-in> custom", then "… 2".
- While it is open, the dropdown's theme entries, Customise…, Edit… and Reset are greyed (Scanlines stays
  live), and every file dropped on the launcher goes to the editor, never to the mod installer. In phase 1
  a dropped picture gets "Pictures come in a later version", anything else "Close the theme editor to
  install mods."
- Simple / Advanced switch. Going from Advanced to Simple keeps everything: hand-picked colours stay.
  In Simple, a line names hand-picked colours that have become hard to read.
- Advanced shows each colour with an opaque picker, a hex box, a Reset, and a warning where its pairs fail.
- **Show** (a toggle), **Save & Apply**, **Revert to <built-in>** (puts back the built-in's colours and
  look switches, clears the hand-picked marks, keeps pictures, unsaved until Save & Apply), **Delete**, **Open this theme's folder** (for an unsaved theme: "Save the theme to make its folder?").
- **Name** and **Author** boxes at the top; a changed Name renames the theme on Save & Apply.
- Save & Apply: rename the folder if the name changed, write the theme, then the INI key (no reload). If the INI write fails, the folder gets its old name back. A theme that
  fails the table asks "Text is hard to read. Save anyway?".
- Closing without saving goes back to the last saved look.
- A standing line: "Launcher updates can change how custom themes look."
- The editor draws in the base built-in's colours: a guard (`theme::scoped`) puts that palette in a layer
  of its own above the others and swaps egui's global style around its `show` call, and restores them,
  also on a panic; a theme switched inside it stays switched. The dropdown and its Reset use the colours
  on screen, and the base's whenever those fail the table (a saved theme or the Show preview).
- Opening the dropdown reads the themes folder again and applies the theme in use from it, so a
  theme.json edited by hand shows without a restart. Test: a theme with 1:1 text still
  draws the editor and the way back readably.

### Revert

- A small **Reset** button beside the theme dropdown while a custom theme is in use: "Back to <built-in>".
  (A word, not an arrow: the launcher's fonts have no arrow glyph on every system.) It switches the
  launcher and writes the INI, like picking the built-in in the dropdown.
- In the editor: Revert to <built-in>, and a Reset per colour.
- Deleting the theme in use switches to its built-in and writes the INI first, then frees its pictures
  and closes the editor.
- By hand: `Theme=classic` in `NVForever.ini` (on the player page).

### Launcher updates

When the theme in use (at start or on switching to it) had colour slots filled from its built-in theme,
or fails the table where it passed when last saved, a popup says: "This launcher update changed how
custom themes are drawn. <Theme> may not look right." Buttons: **Switch to <built-in>** (keeps the custom
theme), **Open the editor** (switches, then opens it), **Keep it**. It shows once per theme per format
number, recorded in `NVForever.ini` (`[Launcher] ThemeUpdateSeen=<folder>@<format>|…`), so dismissing it never rewrites the theme file.

### Pictures (phases 2 and 3)

- PNG, JPEG or WebP, checked by their first bytes; the first frame only. Up to 20 MB per file (bigger is
  refused). Long side up to 3840 px for the background, 1024 px for button pictures, 256 px for the icon;
  bigger ones are scaled down. Dimensions are read from the header and capped before decoding; decoding
  runs on a worker thread with `image` limits, every time a picture loads (the folder is the player's to
  change); EXIF orientation is applied. Own texture handles, not egui's URI loader.
- Unsaved pictures are held in memory for Show and written on Save & Apply. Pictures are decoded for the
  theme in use and the one being edited, and freed otherwise.
- Adding a picture: the Windows file picker on its slot, a typed path elsewhere, drag-and-drop where it
  works, or Open this theme's folder and pick from the pictures found there.
- **Background** (built, #7078): the whole window behind every panel; Cover, Contain or Stretch.
  - While a picture is drawn, the window's background and the top, side and bottom bars have clear
    fills, and each puts a backing of its own colour behind every shape it draws (`theme::backed`):
    shapes grown by 4 px that then touch share one backing. The picture shows untouched elsewhere: the
    gaps between cards, the sidebar's empty space, round the bars' text, below a short page. Cards,
    buttons and text boxes are opaque as before. A first version drew the whole window at the floor;
    over a busy picture that was 88-97 % opaque and the picture barely showed (user's call, 2026-12-09).
  - The backings are at the floor or the player's higher request. The floor is the least alpha at which
    every 4.5:1 pair of the table that sits on `bg` or `panel` (and their scanlined forms) still passes
    over the darkest and the brightest colour the picture can show: the decoder records each
    premultiplied channel's least and greatest value and alpha's (`theme_picture::Range`), and
    `Range::over` composites them over the opaque `bg` (Contain adds `bg` for its bars). Linear sampling
    and mipmaps only average pixels, and the blend and luminance rise with each channel, so every
    colour drawn lies between the two, as black and white bound any picture. The floor is never above
    the palette's own over black and white (classic 95 %, mojave 97 %, phosphor 88 %); measured on
    generated pictures: a dark gradient 82 / 89 / 61 %, a mid-grey plasma 94 / 96 / 86 %.
  - A palette whose floor is 255 hides the picture ("Picture hidden: these colours need solid panels to
    keep text readable."), one that fails the table hides it too ("Picture hidden: text is hard to
    read."). The table and `passed` never include the picture.
  - Loading: a coordinator thread, a reader per file (10 s without progress fails it), one decode worker
    in `catch_unwind` with a 60 s watchdog, at most four stuck threads. Before decoding, a
    `picture-loading` marker in `<home>` (pid, path, length, modified time) is written; a marker left by
    a dead launcher makes that file skipped once ("The last picture did not load, so it was not tried
    again."). Pictures are premultiplied once at decode (no fringe at see-through edges).
  - Memory: a picture whose estimated decode (output, file copy, progressive JPEG coefficients, the
    shrunk picture twice over as RGBA) is over 512 MB is refused before decoding. Measured with a
    counting allocator on 8000 x 8000 pictures (the ignored test `decode_peaks_against_the_estimate`):
    peaks of 225 MiB (PNG, baseline JPEG), 286 MiB (lossy WebP) and 427 MiB (lossless WebP), each
    under its estimate (0.47-0.89x); a 16-bit PNG, a progressive and a CMYK JPEG of that size are
    refused. Before the shrink buffers were counted the estimate fell short by up to 1.22x.
- **Buttons:** four kinds, through wrappers: `primary_button` (main buttons), `nav_button` (tabs and
  top-bar page buttons), `normal_button` (plain `ui.button`, `small_button`, `egui::Button`). Buttons with
  their own fill (red, gold) keep it; combo boxes, radio buttons, selectable labels and menus keep palette
  fills. Hover adds a light tint, press a darker one. Text sits on a plate of opposite brightness, coloured
  and at least as opaque as the same bound as panels requires; order: picture, tint, plate, label.
- **Window icon:** `main.rs` reads the INI and the theme's icon before the window is built (the one picture
  read at start, decoded inline with the same caps). The editor shows it as a thumbnail; it is set on the
  window on Save & Apply only, and a refusal is logged and shown. A theme without an icon puts NVForever's
  icon back. The NVForever logo in the top bar is not swappable.

### Tests

- Unit and property tests: the readability table on the built-ins (with their exceptions), Simple mode's
  derivation (unchanged inputs give the base; random inputs always pass the 4.5:1 pairs), name rules,
  theme.json round-trip with unknown and missing fields, INI round-trip for `custom:`, a missing or broken
  theme falls back to Classic, picture limits and rejections, the drop routing.
- Screenshots of custom themes (dark, light, hot pink, a 1:1 theme) through the screenshot aid
  (`NVF_LAUNCHER_SHOT`) on a test home. The ignored test `write_sample_themes` writes four sample themes
  (`NVF_THEME_SAMPLES=<home>/themes`), and `NVF_LAUNCHER_OPEN=theme-editor` or `theme-popup` opens the
  editor (with Show on) or the update popup for the shot. Phase 2's aid waits for the pictures to load (the shot fails with exit code 3 after 1200
  frames), and `NVF_LAUNCHER_OPEN=theme-editor-picture` opens the editor scrolled to its picture section.
  `NVF_PICTURE_SAMPLES=<folder>` with the ignored test `floors_over_sample_pictures` prints each
  built-in's floor over each picture there. Test pictures are made by the tests; none are committed.
- Android untouched: `android()` and its test stay; all new code is behind the `desktop` feature.

## Left to the builder

- The exact step-shrinking and lightness-search details of Simple mode within the rules above.
- Where in the editor each control sits.
