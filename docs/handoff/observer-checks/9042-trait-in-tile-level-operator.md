# What does the original do with a trait written inside an operator that stands in no trait?

Priority: P3
Needs: the vanilla game with UI Organizer and a synthetic prefab staged in an isolated copy
(no mod needed); unattended; a `PrintToConsole` probe of `GetUIFloat`/`GetUIString`.
Spec: #9042, docs/spec-notes/menu-xml.md §1.1.

A player's Kill Feed (ESPless) `itrkillfeed\combatlog.xml` (UIO into `HUDMainMenu`) gave
ten warnings, one per feed row, that a `<_KF_Attacker>` element sits inside an `<add>`
that stands directly in the row tile, in no trait [observed: player report R-WKRV6QE8, log
lines `ui: <add>: line 59: <_KF_Attacker> is no operator; ignored` … `line 310`]. The file
itself was not seen.

NVForever now keeps such an element on the enclosing tile as a trait (or tile) of its own,
with a warning, and leaves the operator as it was [hypothesis: an operator only means
something inside a trait, so what it holds that is no operator is the author's sibling
trait; `fnv_ui::xml::take_traits_out_of_tile_operator`]. Before, the element was dropped,
so the row had no `_KF_Attacker` for its texts to copy or for a script to set.

Steps: stage a prefab with
`<rect name="P9042_Row"><add><_P9042_A>7</_P9042_A></add><text name="P9042_T"><string><copy src="parent()" trait="_P9042_A"/></string></text></rect>`
and report `GetUIFloat "HUDMainMenu/.../P9042_Row/_P9042_A"` and the text's string. 7
both times confirms the rule; nothing (or the text empty) means the original drops it, and
then the cause of #9042 is elsewhere (its ITR NVSE events, #9040/#9041).
