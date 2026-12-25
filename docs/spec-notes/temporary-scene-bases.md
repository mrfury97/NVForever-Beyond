# Temporary non-actor scene bases — initial scope

[documented] [TempCloneForm](https://geckwiki.com/index.php/TempCloneForm) creates
temporary base forms; its documentation and [extender save notes](ext-save.md)
state that these bases are not saved. This does not specify every property of a
reference placed from such a base; original-game lifetime controls remain needed.

[observed: portable 19c0f08a source] TempCloneForm stores a Game alias while
World::place admits only authored FormStore signatures. Thus an owned static
clone can report IsClonedForm but fail PlaceAtMe with unknown base. Merely using
the original ID for placement would lose the clone's identity and model override.
Drawing and collision independently resolve immutable records, so admitting the
ID alone would still leave the created reference without its chosen model.

[hypothesis: initial portable policy] Admit direct temporary clones of supported
non-inventory, non-actor scene bases through an explicit session-base descriptor.
Preserve the alias as RefState.base; use its known original for immutable type
metadata and its current model override for the created drawing/collision model.
Ordinary authored placement stays on its existing path. Reject unsupported clone
shapes explicitly rather than silently placing the original.

[hypothesis: save contract unresolved] Base nonpersistence does not establish a
safe policy for references created from that base. Silently omitting those references
or their tombstones can leave saved variables, quests, ownership and other references
dangling. That proposed omission policy was rejected in independent review before
production changes. Audit actual save/roundtrip boundaries and reference closure.
An interim candidate must explicitly refuse unsupported saves before enqueue/write,
after SaveGame callbacks, or implement a reviewed reconstructible contract. Neither
choice establishes native save parity or full playable B42 support.

[design] Owned controls must exercise the public source call, preserve the clone
base identity, route drawing and physics to the same selected model, and check
ordinary-reference independence plus explicit safe save/restore boundaries.
Test unknown and unsupported bases explicitly. Required engine/native checks
remain pending; no rendered/native run or complete B42 operation is established.

[hypothesis: remaining work] Clone-of-clone edits, redrawing already placed references,
NPC/inventory cloning, all per-record traits, IDLE admission and complete save
parity are separate. They must not be implied by a nonzero placement return.

[hypothesis: historical interim guard] A checked Game snapshot inspects the retained
reference bases and deleted-created base tombstones against its clone table. Both
actual engine saving and the headless save/load boundary must use it. Engine
SaveGame callbacks run first; rejection then happens before serialization/enqueue,
leaving an existing file untouched. This deliberately refuses unsupported saves
instead of deleting reference closure. It is not a playable/native save solution.

[design: preview scope] Direct clones of STAT, MSTT and PROJ may use a session
descriptor, as inert model references only. Activator, talking-activator, door,
furniture, inventory and actor interactions are not admitted. PROJ admission does
not turn the created reference into a flying shot or establish complete B42 use.
The descriptor stores the authored original and the effective pre-placement MODL
override: clone-local first, then the original's session override. Explicit empty
is distinct from no override. Both created drawing and collision use that descriptor;
the selected path determines model kind, including an authored .spt replaced by NIF.
Post-placement script changes on both alias and its inherited original, model
changes on the original, and clone chains, are explicitly refused in this candidate
(a model change on the placed alias itself is admitted since #9132, below). Unrelated ordinary
placement and setters remain unchanged. The alias
itself stays the reference base. No screenshot, collision or consumer pass is yet
claimed; the implementation must remain a draft until the remaining validation
and persistence semantics are qualified.

[observed: source audit] ref_script/base_script do not inherit an alias's authored
original script. This preview therefore refuses originals or aliases with attached
scripts rather than create a reference that silently loses its script. General
script inheritance remains outside this initial admission; later script edits to
a placed alias or its original are also explicitly refused.

[hypothesis: historical practical save limit] A deleted clone reference keeps its base tombstone.
Consequently the guard still refuses saving after deletion, until an appropriate
load/reset replaces that state. This provisional safety policy is not a playable
persistence solution and must not be staged as a completed mod repair.

## Historical source port

[documented: qualification scope] This provisional source port is based on exact
3dccb3c1c633e7d5eb06501de98dc580d7cda8a2 and is Part of #2391, not a
complete implementation of that issue. Earlier 19c core and selector controls are
historical evidence only. Compilation, tests, rendering and native controls on
this port have not run. Whole-save refusal, including deleted-created reference
tombstones, remains intentional until a complete persistence contract exists.
This is not a playable persistence or complete B42 acceptance claim.


## Deleted inert references: bounded persistence proposal

Repository context: exact main1790ab94a5ae8a8a4ef56b84e3454c3363d78866 keeps
deleted created references in World snapshot deleted_created, mapping the original
reference to its base. The temporary scene descriptor and Game clone map are
session-only. The checked save boundary therefore rejects even a deleted
reference. This is an intentional existing guard, not evidence of native behavior.

[hypothesis: engineering persistence policy] Admit only deleted created references
whose direct STAT, MSTT or PROJ clone already has an admitted inert scene descriptor.
Retain the exact tombstone reference/base pair, authored original, supported kind
and optional effective model override. Preserve empty override separately from no
override. Do not replace the base with its original, remove the tombstone or revive
the temporary form. Restored provenance is private bookkeeping: it is not inserted
into the clone lookup, temporary World base table, renderer or script instances.
Saved variables can retain the old ID; the base remains invalid after load.

[hypothesis: version policy] Ordinary snapshots remain fnv.game.state/1. A snapshot
with retired provenance uses fnv.game.state/2-retired-scenes and a clone-sequence
reservation. The feature tag deliberately leaves the existing /2 unknown-version
test aid unsupported. Older readers reject the new format through their existing
format check instead of silently ignoring the extra metadata. New readers reject
provenance on /1, the feature format without provenance, invalid alias ranges or
sequence reservations, orphaned or live aliases, overlapping reference identities
and reference allocators that would reuse a retired ID.

[hypothesis: identity policy] The shared clone sequence advances beyond all clones
allocated before that save; only retired scene descriptors are retained. Allocation
skips loaded-record, existing-clone and reserved retired identities. It fails before
overflowing the local index-zero range or the existing compiled-unit namespace at
FE200000. This bounds the existing allocator; it does not declare an original-game
capacity or persist unrelated unused clones. Ordinary snapshots without retired
provenance retain their existing temporary-clone invalid-ID behavior.

[hypothesis: load scope] A save of this format loads with any load order (#7411).
With an identical or appended list it loads as it is. With a reordered list, or with
saved plugins missing, the loader takes the retired records and the tombstones naming
their aliases out of the body before the generic fnv-save FormID walker runs: an alias
is a runtime identity (index FE, or the local index-zero range), not a plugin record,
and the walker would drop or move it. Each record's original moves to its plugin's
current index by name; the aliases, tombstones and clone-sequence reservation come back
unchanged. A record whose original's plugin is no longer loaded is dropped with its
tombstones, as everything else of that plugin is; when none is left, the snapshot takes
the format without retired provenance. Restoration still checks the actual loaded
original kind and script admission, and refuses authored alias collisions. A loaded
retired alias stays unavailable to scene placement.

Live scene clones, clone chains, unsupported/scripted or inventory placement, and
unadmitted aliases keep their existing refusal boundaries. SaveGame callbacks
still run before checking; the engine refuses unsupported state before enqueueing
or replacing a file. No gameplay input, save-request scheduling, native version,
physics, rendering or clone combat-style policy changes.

The shared authored comparison uses the actual TempCloneForm, SetModelPath,
PlaceAtMe and MarkForDelete source calls, checked snapshots, World/Game restoration,
the engine SaveGame callback and fnv-save container writer/read-for-load. It
asserts exact IDs/provenance, no clone revival, independent originals, repeated
saves, allocator reservation, malformed/collision refusals, ordinary unused-ID
carriers and ordinary plugin remapping. The previous tombstone-refusal assertion
is explicitly replaced by the proposed successful headless save boundary on both
comparison sides; its original main body is retained in preparation evidence.
No passing count is implied by these source controls. Actual CPU, full-profile
save/load, rendered and native qualification belong to an exact executed revision.
An installed temporary-reference creator has not been attributed by this proposal;
it is not a complete B42 or #2391 implementation.


## Source-bound CPU qualification

[implementation evidence] The historical source-port and guard qualifications
above describe their original checkpoints. The bounded retired-scene candidate
has since completed two separate controlled Windows CPU comparisons on public
main `1790ab94a5ae8a8a4ef56b84e3454c3363d78866` plus the authored fixtures.
These are NVForever implementation results, not original-game observations.

The Rust 1.97.1 core comparison ran the same 19 integration controls on both
sides: baseline 12 passed and seven failed at their first temporary-base
snapshot/save refusal; candidate 19 passed, with zero ignored on either side.
Later assertions in each failing baseline case were not reached. Ordinary, live,
scripted, inventory, chain and unused-clone compatibility controls remain part
of that comparison. An earlier compile timeout ran zero cases and supplies no
regression outcome.

A separate normal Rust 1.99.0 engine-workspace comparison ran the same three
SaveNow/container controls on both sides: baseline one ordinary-remap control
passed and two failed at their first checked-snapshot refusal; candidate three
passed, zero ignored. It exercised SaveGame callbacks, enqueue admission, the
actual save-container writer/reader and World/Game restore. Later baseline
container/restore assertions were not reached after those refusals. These
engine results are not a combined 22-case executable or a reuse of the core
binary.

The public-source adoption retains the authored production and fixture bytes.
Documentation changes and a later current-main composition have not been
compiled or executed by this adoption. Broader suites, strict lint, installed
GAME scenarios, native parity, existing user-save recovery, rendered/collision
behavior and complete B42/profile acceptance remain unqualified.

### Wave 6D-5 observation: `IsClonedForm` on placed reference of cloned base & `PlaceAtMe` scene bases

- [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), fresh New Game, Fallout: New Vegas 1.4.0.525 (`040020D0`) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (`5730`) with the 10 official base masters, isolated clean-room staging copy, strictly read-only `PrintToConsole` probe `w6d5_28_tempcloneform_scene_bases_placeatme` (`tools/capture/nvse/catalogs/wave6d5_isclonedform_placed.json`); zero DLL, PDB, or third-party source consulted] Placing a `TempCloneForm` clone via `PlaceAtMe` preserves `GetBaseObject == clone`, retains pre-placement `SetModelPath`, succeeds on `STAT`/`MSTT`/`PROJ`/`ACTI`/`MISC` clones, and returns `IsClonedForm == 1` on both the placed reference (`icR=1`) and its cloned base (`icB=1`): `PROBE|w6d5_28_tempcloneform_scene_bases_placeatme|stat(ok=1,icR=1,icB=1,m=[w6d5_cl_stat.nif])|mstt=1|proj=1|acti=1|misc=1`.

### Wave 6D-5 observation: clone-of-clone `PlaceAtMe`, post-placement `SetModelPath`, and script inheritance

- [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), fresh New Game, Fallout: New Vegas 1.4.0.525 (`040020D0`) + xNVSE 6.4.9 with the 10 official base masters, isolated clean-room staging copy, strictly read-only `PrintToConsole` probe in `tools/capture/nvse/catalogs/wave6d5_promote_observed.json`; zero DLL, PDB, or third-party source consulted (JIP LN NVSE 57.30), `w6d5_29_tempcloneform_chain_and_post_place_edit`] In original FNV, `PlaceAtMe` succeeds on a clone-of-clone (`ic2=1, p2=1`), post-placement `SetModelPath` isolates clone vs original (`c1=[w6d5_post_c1.nif], orig=[w6d5_post_orig.nif], c1After=[w6d5_post_c1.nif]`), and `TempCloneForm` of a scripted `NPC_` (`DocMitchell`) inherits the original's script (`origValid=1, eq=1`); NVForever's current preview-admission limits remain `[design]` for follow-on work: `PROBE|w6d5_29_tempcloneform_chain_and_post_place_edit|chain(ic2=1,p2=1)|post(c1=[w6d5_post_c1.nif],orig=[w6d5_post_orig.nif],c1After=[w6d5_post_c1.nif])|scr(origValid=1,eq=1)`.

### MISC placement and pickup

[design, #5507] Admit direct, scriptless temporary MISC bases. Use the existing
scene descriptor for the authored model or its frozen override, including the
same model selection for rendering and collision. An unrendered marker model on
a MISC alias has no created collision. Placement uses the ordinary item stack
rule, and targeting and pickup use the original MISC metadata while giving the
item under the alias ID. The observed placement probe above did not test
pickup or count. `SetDestroyed` keeps the existing policy for miscellaneous items,
including the per-reference flag after moving to a published node.

[hypothesis, #5507] This admission lets the magazine placement continue during
B42 Dropmag's reload. The authored tests cover the scripted hand-off, pickup
and the engine's model selection. Visible magazine behavior during a full
reload with the mod still needs a live check.

[design, #5507] Ordinary saves, quicksaves and autosaves omit live placed
temporary MISC references and all inventory stacks of their temporary MISC
aliases from the snapshot. A placed clone leaves only a tombstone and its
retired provenance, as a picked-up clone does. The alias and item definition
are absent on reload. Saving leaves the current session's placed magazines
and inventory intact. Authored items and normal placed references save as
usual. Other live scene-clone kinds continue to use the existing save guard.

### Live scene clones in a save (#6808)

[observed: player reports store, builds 0.8.1 and 0.9.1, read 2026-12-08, #6808]
On three installs a mod placed a reference of a temporary scene clone early in the
session, and from then on every save failed with "saving reference ... of temporary
cloned base ... is not supported yet": no quicksave or autosave for the rest of the
session.

[design, #6808] The MISC policy above now covers every admitted scene-clone kind
(STAT, MSTT, PROJ, MISC). A save leaves out each live placed reference whose base
has an admitted scene descriptor: the save copy keeps a tombstone and the retired
provenance, exactly as for a placed temporary MISC. The running session keeps the
reference; after loading it is gone and the alias is not revived, consistent with
[documented: [ext-save.md](ext-save.md)] temporary clones not being saved. The log
says how many references a save left out and the first one's base and original.
References with a clone base that has no admitted scene descriptor keep the
refusal, whose message now names the clone's original base.

[hypothesis] The original may keep such references in its save; whether a mod's
script sees the reference again after loading in the original is not checked
(docs/handoff/observer-checks.md has no row for it yet).

### Model change on a placed clone (#9132)

[observed: player report R-P5SXZNHQ, #9132] B42 Loot/Interact places one
`TempCloneForm` clone again on every pickup after `SetModelPathEx` of the taken item's
model. With the change refused once the clone was placed, every later hand item drew the
first item's model (a skill book in place of frag grenades).

[observed: w6d5_29 above] In the original, `SetModelPath` on a clone after it was placed
succeeds and its getter reads the new path (`c1After`); the original's model is not
changed by it. That probe did not look at the reference already placed.

[hypothesis] References placed after the change draw the new model; references
already placed keep the model they were placed with (their 3D is not rebuilt), until
the original shows otherwise (observer check 9132-placed-clone-model-change). The
getter on either reference reads the base form's current path. `World` keeps each
placed reference's model (`World::temporary_scene_placement`); drawing and collision
read it (`nvf-play` `dropped::created_model_path`). The alias's descriptor holds the
latest model, which the next placement takes and a retired-scene save keeps. Another
original under the same alias stays refused. A model change on the original of a
placed clone stays refused, now with a warning in the log.
