# Script function catalogue

- `functions.json` (`fnv.script.functions/1`), **generated** by
  `tools/capture/script_functions.py`; do not edit by hand. Every script function known to
  the GECK wiki (base game and script extenders) with parameters, calling reference,
  return type, opcode (observed in shipped bytecode, or from xEdit's condition index) and
  usage counts from the shipped masters. Core xNVSE functions (strings, arrays, user
  functions, events, value types) carry `core_family`, naming the
  `docs/spec-notes/ext-<family>.md` note that covers them.
  JIP and Lutana functions carry `jip_family` (their wiki category) and `jip_probe`
  (`pure`, `form` or `none`: how a probe can call them; docs/handoff/jip-tasks.md J1).
- `notes.json` (`fnv.script.notes/1`), **hand-maintained**: our own paraphrased summary,
  behaviour notes and original-engine bugs for each base-game function, keyed by wiki
  page. Edit this file, then regenerate.

- `extender_signatures.tsv` (#7898), **written by** `tools/capture/extender_signatures.py
  --write`: the name, origin, opcodes and parameter list of every extender function the
  engine implements (`crates/fnv-game/data/extender_registry.tsv`), as `functions.json`
  and `command_opcodes.json` give them. Extender rows of `functions.json` have been edited
  by hand since it was last generated, so a regeneration (or another hand edit) can change
  the signature of a function that works today; tools/capture/tests fails until this file
  is written again, so the change shows in review.

Conventions, sources, tags and the bytecode observations are in
[`docs/spec-notes/script-functions.md`](../../docs/spec-notes/script-functions.md); the
readable base-game table is
[`docs/spec-notes/script-functions-catalogue.md`](../../docs/spec-notes/script-functions-catalogue.md).

xEdit: with `--xedit wbDefinitionsFNV.pas` the generator reads xEdit's definitions file
for each condition function's index and parameter types (`condition_index`,
`xedit_param_types`, opcode evidence `xedit_index`). Only those names, numbers and types
are taken; no xEdit code is copied or generated (LEGAL.md, owner decision #3006).

Rules: no wiki prose is copied (paraphrase, link the page); no opcode is guessed (only
`observed` or `xedit_index` evidence); no game content is written (names, opcodes and
counts only).
