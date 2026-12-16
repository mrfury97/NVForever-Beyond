# Make your own launcher look

The launcher comes with three looks and lets you make your own. Nothing here changes the game
itself: its menus keep their own colours.

## The built-in themes

[design: `docs/design/launcher-themes.md`, #6749] The theme dropdown sits under the **NVForever**
title at the top left of the launcher, beside **Launcher**. It offers:

- **Classic**: gold on dark blue, the default.
- **Mojave amber** and **Phosphor green**: square corners, capital headings, a soft glow and
  optional scanlines.

**Scanlines** in the same dropdown (**Off**, **Subtle**, **Strong**) draws lines across the window
like an old monitor. It works in themes that offer scanlines and is greyed in the others.

The built-in themes never change: your own themes are copies.

## Make a theme

[design: `docs/design/launcher-custom-themes.md`, #6949]

1. Open the theme dropdown and pick **Customise…**. The theme editor opens with a copy of the theme
   in use and a name you can change in **Name**. **Author** is optional.
2. Pick **Simple** or **Advanced**:
   - **Simple**: choose a **Background** and an **Accent**. The launcher works out every other
     colour from them so text stays readable. If text cannot be read well enough on your
     Background, the launcher uses a slightly lighter or darker one and the editor says
     "adjusted for readability".
   - **Advanced**: every colour has its own picker and hex box (`#RRGGBB`), plus **Corners**,
     **Headings in capitals**, **Glow around the open page** and **Offer scanlines**.
3. Turn on **Show** to see your colours across the whole launcher while you edit.
4. Press **Save & Apply** to keep the theme and use it.

Closing the editor without saving puts the launcher back as it was.

A theme's name can have up to 40 characters. It cannot use `; # = [ ]`, start with a dot, or be
the name of a built-in theme.

## Readable colours

[design: `docs/design/launcher-custom-themes.md` "Readability"]

- Simple mode keeps text readable, except colours you changed by hand in Advanced: those stay as
  you set them, and the editor names them if they have become hard to read.
- In Advanced you can pick anything. A colour pair that is hard to read is marked **Hard to read**
  (or **Dim** for a milder warning, such as a dim accent that could stand out more); hover over the mark to see which pair.
  **Save & Apply** on a hard-to-read theme asks "Text is hard to read. Save anyway?".
- The theme editor always draws in its built-in theme's colours, and the theme dropdown switches
  to them whenever the colours on screen are hard to read (also while **Show** previews them), so
  you can always get back.

## Add a background picture

[design: `docs/design/launcher-custom-themes.md` "Pictures", #7077]

1. In the theme editor pick **Advanced**: **Background picture** is the first section.
2. Give it a picture, one of these ways:
   - Windows: **Choose…**.
   - Anywhere: type or paste the picture's full path in the box and press **Use** (the way on
     Linux and the Steam Deck, which have no file picker here).
   - Drop the picture on the editor.
   - Put the file in the theme's folder (**Open this theme's folder**) and pick it under **In this
     theme's folder**; **Refresh** reads the folder again.
3. **Fit**: **Cover** fills the window and cuts what sticks out, **Contain** shows the whole picture
   with bars in the background colour, **Stretch** fills the window and changes the picture's shape.
4. **Panel opacity** sets how solid the backing behind the launcher's text is. The picture shows at
   full strength wherever the launcher draws nothing: the gaps between cards, the sidebar's empty
   space, round the text of the top and bottom bars. The line under the slider says how low it can
   go ("Lower than 80 % makes text hard to read."): the launcher works that out from your colours and
   from the picture's own darkest and brightest colours, so a dark or plain picture allows a lower
   opacity than a busy one.
5. **Save & Apply** copies the picture into the theme's folder (as `background.png`, `.jpg` or
   `.webp`) and keeps it with the theme. **Remove** takes it off; the launcher's own copy goes to the
   bin when you save.

- Pictures are PNG, JPEG or WebP, up to 20 MB, at most 16384 pixels a side and 64 megapixels. Bigger
  pictures are refused; large ones are shrunk to 3840 pixels on the long side. An animated picture
  shows its first frame. iPhone HEIC photos need converting first.
- Colours are taken as sRGB: a wide-gamut phone photo may look a little washed out.
- A picture that cannot be used says why in the editor, and the theme dropdown's tooltip says
  "Background picture not shown." with the reason. The theme's colours are drawn without it.
- If your colours need solid panels to stay readable, the picture is hidden and the editor says so.
- The copied file keeps its photo data (camera, date, place where it was taken). Check a picture
  before you share a theme folder.
- NVForever ships no theme pictures. Use your own: do not use or share art taken from the games
  (LEGAL.md).

## Change, rename or delete a theme

While your theme is in use, the dropdown has **Edit <name>…**. Close the editor before switching
themes: the dropdown's themes are greyed while it is open.

- **Rename**: change **Name**, then **Save & Apply**.
- **Revert to <built-in>** puts back the colours and look of the built-in theme yours was made
  from. Nothing is saved until **Save & Apply**.
- **Reset** beside a colour in Advanced (it works for colours you changed by hand) works that colour
  out again from the Background and Accent.
- **Delete** asks first, then moves the theme to the system's bin (the Recycle Bin on Windows).
  If the bin cannot take it, the launcher asks again before deleting it for good. Deleting the
  theme in use switches the launcher to its built-in theme first.

## Get back to a built-in theme

- Press **Reset** beside the theme dropdown (shown while your own theme is in use): it switches
  to the built-in theme yours was made from. Your theme is kept.
- Or pick any theme in the dropdown.
- By hand: with the launcher closed, set `Theme=classic` under `[Launcher]` in `NVForever.ini`
  (in `Documents\My Games\NVForever` on Windows, `~/.local/share/nvforever` on Linux, or
  under `NVFOREVER_HOME` when it is set).

## Where themes are kept

[design: `docs/design/launcher-custom-themes.md` "Where themes live"] Each theme is a folder in
the launcher's home: `Documents\My Games\NVForever\themes\<folder>` on Windows,
`~/.local/share/nvforever/themes/<folder>` on Linux. The folder is the theme's name, with any
character a folder name cannot hold replaced by `-`. **Open this theme's folder** in the editor
opens it (an unsaved theme is saved first, after asking).

Themes are kept when the launcher updates. If an update changes how your theme is drawn so that
it may not look right, a message shows once for that theme: **Switch to <built-in>**, **Open the
editor** or **Keep it**. It also shows for a theme file that is missing colours.

Sharing themes between computers is not supported yet.

## The theme file

Each folder holds `theme.json`. Editing it by hand is possible: start from a file the launcher
saved, keep colours as `#RRGGBB`, and open the theme dropdown afterwards (the launcher reads the
themes folder again then, and applies the theme in use). A file it cannot read is skipped (the launcher
says so when it starts). Abbreviated, not a complete file:

```
{
  "version": 1,
  "name": "Hot Pink",
  "based_on": "classic",
  "mode": "simple",
  "simple": { "background": "#FF69B4", "accent": "#7A1FA2" },
  "palette": { "bg": "#FF69B4", "text": "#010102", "gold": "#7A1FA2" },
  "look": { "corner": 4, "upper_headings": false, "glow": false, "scanlines": false },
  "picture": { "file": "background.png", "fit": "cover", "panel_opacity": 85, "copied": true }
}
```

Colours missing from the file come from the built-in theme in `based_on`. In `picture`, `file` is a
file in the theme's own folder, `fit` is `cover`, `contain` or `stretch`, and `panel_opacity` is the
opacity asked for in percent (the launcher never draws below the readable one). `copied` marks a file
the launcher copied there, the only kind it ever replaces or deletes.

## What themes do not change

- The game's own menus and HUD.
- The fonts and the NVForever logo.
- The Android launcher, which stays Classic.

Button pictures and your own window icon are planned but not built yet (#6949).
