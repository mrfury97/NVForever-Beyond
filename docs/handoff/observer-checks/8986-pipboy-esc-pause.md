# What does Esc do with the Pip-Boy open?

Priority: P3
Needs: any save, the PC version with keyboard and mouse, and a controller for item 3; no
screenshots.
Spec: #8986; docs/spec-notes/pipboy.md §6.

What NVForever does now (`engine/nvf-play/src/pipboy.rs` `esc_pauses` and `close_keys`,
`engine/nvf-play/src/pause.rs` `OverPipBoy`), an owner request [design, #8986]:

- Esc with the Pip-Boy up opens the pause menu over it; the Pip-Boy stays open under it.
  Continue goes back to the Pip-Boy on the same page, tab and selected row.
- Tab puts the Pip-Boy away. In the repair list and the item mod menu Esc goes back a step.
- On a controller Start does what Esc does; B puts the Pip-Boy away [design].

In the original, open the Pip-Boy on the STATS page, Skills tab, with a row other than the
first selected, then:

1. Press Esc. Does the Pip-Boy close, or does the pause menu open? If the pause menu opens,
   is the Pip-Boy still drawn under it?
2. If the pause menu opened: choose Resume (or press Esc again). Is the Pip-Boy back on
   STATS, Skills, with the same row selected, or is it closed?
3. With a controller: in the Pip-Boy press Start, then (in the Pip-Boy again) press B. What
   does each do?

Report what happens at each step. If the original differs, the difference goes to
docs/owner-review.md (the behaviour stays the owner's choice).
