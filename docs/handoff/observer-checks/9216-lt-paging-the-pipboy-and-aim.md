# Does LT paging the Pip-Boy reach scripts as Aim, or as the left trigger?

Priority: P3
Needs: any save, a person with a controller, xNVSE and JIP LN, a one-line test script
(a quest script with a MenuMode block, or a JIP control/trigger handler); no screenshots.
Spec: #9216; docs/spec-notes/ext-input.md §3b.

What NVForever does now (`engine/nvf-play/src/script_input.rs` `script_input`,
`engine/nvf-play/src/pad.rs` `menu_taken_buttons`):

- While a menu is open on a controller, a button the menu takes for its keys holds no game
  control for the control events: LT paging the Pip-Boy fires no `OnControlDown` for Aim
  (control 6) [hypothesis].
- A button that is the menu's own (the Pip-Boy's LT and RT) reads as up to the controller
  functions too: `GetLeftTrigger` reads 0 and `SetOnTriggerDownEventHandler` does not fire
  while it pages the Pip-Boy [hypothesis]. NVForever's pause menu leaves the trigger reads
  alone (mods' menus on its Mods page read them).
- Closing the menu with LT still held: Aim and the trigger are down again from that frame.

In the original, with a controller in use, set a `SetOnControlDownEventHandler` for control
6 and a `SetOnTriggerDownEventHandler` for trigger 0, each printing a line, and a MenuMode
1002 block printing `IsControlPressed 6`, `IsButtonPressed` of each button and
`GetLeftTrigger` every frame. Then:

1. Playing, hold LT: which lines print (the baseline)?
2. Open the Pip-Boy, page with LT (hold it a second): does the Aim handler fire? Does the
   trigger handler fire? What do the MenuMode lines read while LT is held?
3. The same with RT, and with the D-pad (an in-menu button bound to no Pip-Boy page).
4. Hold LT and close the Pip-Boy: does the Aim handler fire on the close?

Report what printed for each.
