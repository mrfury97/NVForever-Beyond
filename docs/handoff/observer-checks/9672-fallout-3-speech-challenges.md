# How does New Vegas show a percentage speech challenge, and can a failed one be tried again?

Priority: P3
Needs: Tale of Two Wastelands, or one of the three lines of FalloutNV.esm whose INFO carries the
Speech Challenge flag; a person at the keyboard; screenshots
Spec: #9672, #3406, [dialogue.md](../../spec-notes/dialogue.md) §3.3 and §7 item 19

The GECK wiki has the row show a percentage chance to succeed, for the Speech skill only
[documented: Category:Dialogue], and says nothing of a second try. NVForever shows "[Speech NN%]", rounded to the nearest whole percent, before the line. After a
failure it marks the line as said without running its result script, so a Say Once line does not
come back and any other is dimmed [hypothesis].

1. On a line with the flag, at Speech 10, 33, 50 and 100: the text of the choice row. Is there a
   percentage, is it rounded or cut, and is a low chance in another colour? What stands there
   when the chance is certain?
2. Fail it (save first; repeat until it fails). Is the row gone, dimmed or as before, in the same
   conversation and after leaving and coming back?
3. The same on a flagged line without Say Once.
4. Did the line's own result script run after the failure?

Report the row before and after with a screenshot, and the line's FormID.
