# GenericAddForm's index edges and a negative GenericDeleteForm, read in one run

Priority: P3
Needs: any save (GSDocMitchellHouse as the earlier probes); xNVSE 6.4.9; unattended (a
read-only `PrintToConsole` probe in the NVSE capture harness, tools/capture/nvse).
Spec: #7902 (register rule `generic-add-form-index`, [contested-rules.md](../contested-rules.md));
[ext-console-generic.md](../../spec-notes/ext-console-generic.md).

What NVForever does (`crates/fnv-extender/src/nvse_lists.rs`): `GenericAddForm` with `-2`
appends and returns `0` on an empty list, `len - 1` on a non-empty one; index `0` inserts on
an empty list; on a non-empty list `0..len` inserts and returns the index, while `len`, past
the end and negatives other than `-2` return `-1` and change nothing [observed:
core_13_generic_add_form_split, w4d_04_generic_form_neg_idx, w6t2p3_25_generic_form_real_flst].
A negative `GenericDeleteForm` on a non-empty list takes out the **first** entry
[hypothesis: w4d_04 counted entries, not which one went].

The rule flipped twice in one day (2026-11-24) as the probes were rewritten and re-read; the
three readings come from different runs and lists. Read them together:

1. On a form list (code 13) of 0, 1 and 3 entries (copies made in the probe, the record's
   own list noted first), call `GenericAddForm 13 <list> <form> i` for i in -3, -2, -1, 0,
   len - 1, len, len + 1, 999, each on a fresh copy; print the return and the count after.
2. On a 3-entry list of known forms A, B, C: `GenericDeleteForm 13 <list> -1`, then print
   `GenericGetForm` 0, 1, 2: which of A, B, C went? The same for -2 and -3 on fresh copies.
3. The same as 1 for code 7 (a base NPC's leveled spell list), to see whether list codes
   differ.

Report the probe's `PROBE|…` line and the commit of the catalog that holds it.
