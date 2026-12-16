# The sharp interface (Menu Font = Sharp)

NVForever's own look, not the original's [design, #5220]. The settings page's Menu Font row
(`menu-font`, docs/settings-reference.md) picks between the game's raster fonts and pictures
(Original) and sharp letters with vector decorations (Sharp). This note says what Sharp
covers, the rules its shapes follow, and how Original is kept apart.

## 1. What it covers

- **Sharp letters** (Roboto Condensed, SIL Open Font License 1.1) through
  `vector_font::screen_face` on everything drawn over the view:
  - the HUD;
  - the dialogue and message boxes;
  - container and barter, with their "How many?" prompt;
  - crafting, repair, wait, lockpick;
  - character creation, level-up, the character creator, the tutorial;
  - the loading tips and the credits;
  - classic VATS (its menu file);
  - the weapon and companion wheels, photo mode, the co-op banner and name tags, the frame
    rate overlay;
  - the minigames.

  The main and pause menus and Quick Loot had the row before this; they keep their own
  rules.
- **Vector decorations** in place of the game's pictures:
  - the HUD's brackets, bar ticks, compass marks, crosshairs, meters and message brackets
    (`vector_hud.rs`, swapped by `Decor` while Sharp);
  - the menus' frames, brackets, cards, scroll bars, arrows and backings (`vector_menu.rs`);
  - the decorations of the two menu files drawn by default outside the Pip-Boy: QuantityMenu's
    and VATSMenu's (`tiles::draw`, `tiles::menus::sharp_prompt`).
- **Not covered:**
  - The Pip-Boy (every page) and terminals, including hacking: their letters are on a
    screen in the world.
  - The other menu files a player switches on (`[UI] TileMenus`).
  - Controller button pictures, item icons and Vault Boy illustrations.

## 2. Shape rules

These are measured in interface units (960 to the view's height). The numbers in brackets
are pixels at 3840x2160 with the UI scale at 50%.

- **Lines.** 3 units thick (3 px) with square ends. Double lines are set a line width apart.
  Every edge is on the pixel grid: a picture is baked to whole pixels, and its node is sized
  in pixels to match (`vector_menu::picture_node`, `vector_hud::follow_decor`), so a line is
  never a pixel thicker on one side.
- **One triangle.** Every arrow (scroll, transfer, heading, VATS, prompt) is the same
  90-degree triangle.
- **Glow.** Lines and letters have the dark glow and drop shadow the game's fonts have in
  their pictures. Dark letters on a lit bar have none.
- **Backings.** A box with lines round it gets a plain black backing at the Box Background
  row's darkness (70% by default), ending exactly on its lines' pixels. Text with no lines
  round it (the spoken line, hints) has none. There are no soft or blurred sheets.
- **Letters on their lines.** Headings (title and arrows) are centred on the line they
  interrupt, with even gaps. Button words, prompts and the crosshair's lines are centred by
  their ink (`reticle::Ink`, `chargen::draw::cap_base`). The weight's word is written
  "Weight".
- **Redraw.** Flipping the row redraws every screen live (`interface::Kept`,
  `interface::letters_changed`), the HUD's messages already on screen too. Menus also redraw
  when the view's pixels change (`vector_menu::DrawnFor`).

## 3. Original stays the game's

Every change for Sharp sits in an `if sharp { … } else { … }` beside the code Original runs,
and that code is unchanged. With the row at Original every screen draws as before this
feature: the same places, sizes, pictures, backings, colours and words.

The Box Background and Subtitle Position rows are greyed unless Menu Font is Sharp
(`settings_layout::NEEDS_CHOICE`).

Only scaling fixes act in both fonts:
- nodes are sized to the whole pixels of their pictures;
- menus redraw after a resolution change;
- the character creator's text is drawn at its size, not scaled by a transform;
- a scaled face carries its shift.

## 4. Checks

- **Unit tests** cover:
  - each layout's numbers in both fonts;
  - shapes at seven scales;
  - whole-pixel nodes in Bevy's own layout;
  - the gaps around the HUD's ticks;
  - the dialogue's padding;
  - the prompt's parts in both fonts.
- **Smoke.** `sharp-font-screens` flips the row both ways. `sharp-font-dialogue`,
  `sharp-font-container`, `sharp-font-barter` and `sharp-font-vats` set Sharp during a
  pause and take screenshots. The menus' and HUD's own scenarios run in Original.
