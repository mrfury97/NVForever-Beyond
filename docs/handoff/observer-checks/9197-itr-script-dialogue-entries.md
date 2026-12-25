# Where do ITR's script-added dialogue entries stand, and what does choosing one do to the list?

Priority: P3
Needs: Fallout: New Vegas with xNVSE and In-Game Topic Responses (itr-nvse); a test plugin
or console script with a UDF; a person at the keyboard; a screenshot of the dialogue menu
Spec: #9197, [ext-itr.md](../../spec-notes/ext-itr.md) §7 (AddDialogueTopicEntry)

A handler for ITR:OnDialogueMenuBuild calls `AddDialogueTopicEntry "Prompt" <id>`; the
entry is a row of the dialogue menu and choosing it fires ITR:OnDialogueTopicSelected
with the speaker and the id [documented: AddDialogueTopicEntry]. Ours: the entries stand
after the list's own choices, in the order the scripts added them; choosing one fires the
event and nothing else, so the conversation's list stays as it was, the entry's row
selected, until a handler does something (`engine/nvf-play/src/dialogue.rs`,
`chosen_entry`) [hypothesis: neither where the rows go nor what follows the choice is
written down].

In the original: set a handler for ITR:OnDialogueMenuBuild that adds two entries (ids 1
and 2), and one for ITR:OnDialogueTopicSelected that prints its arguments with PrintC.
Talk to any NPC with a topic list.

Report a screenshot of the list (are the entries after the topics, before them, or
among them by some order?), the console line after choosing an entry, and what the menu
does next: does the list stay, is it built again (ITR:OnDialogueMenuBuild a second time),
does the NPC say anything or does the conversation end?
