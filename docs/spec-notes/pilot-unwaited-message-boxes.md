# Quest Pilot unattended message boxes

- [observed in NVForever] Selecting the last Auto-Doc choice opened the
  implant menu. The last implant choice led to an insufficient-funds
  warning that returned to the same implant menu. See
  [issue #5234](https://github.com/LootJunkieAzza/NVForever/issues/5234).
- [design] On unattended multi-button boxes, prefer the visible button
  `EXIT_BUTTONS` (pilot.rs) names for the message's Editor ID by its
  index, else one whose label is a plain English exit word of our own
  list (`EXIT_WORDS`). Use the first visible button when there is no
  match, and leave hidden buttons alone. The game's own button words are
  not matched (#6546). [observed: FalloutNV.esm and the add-ons' MESG
  records, scanned 2026-12-09] listed are the Sink's Auto-Doc menus
  (their first button, #5234), the character revision box
  `VCG04Message` (its last) and the two New Vegas boxes whose way out is
  their second button; Fallout 3 leftovers in FalloutNV.esm are not.
  Keep the ordinary OK action for unattended single-button boxes and
  leave boxes awaited by the chain to their existing handlers.
- [design] Read the front box's labels from its queued showing for a
  form-less box and from the script HUD for a message form.
- [design] Validate and deliver a form-less box's button using that
  showing's button count and script owner. Close the same queue entry
  after the script frame, leaving later entries unanswered.
- [design] Keep unread replies from queued form-less boxes by showing
  serial and script owner. GetButtonPressed consumes that owner's oldest
  queued reply once, even when other boxes have closed in the meantime.
  Saves retain unread replies. A queued callback receives its own index
  through the callback path.
