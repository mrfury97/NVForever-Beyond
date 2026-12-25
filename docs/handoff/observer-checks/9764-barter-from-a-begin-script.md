# When is a line said whose begin script opens the barter menu?

Priority: P3
Needs: any save that can `coc`; a person at the keyboard, or video with sound.
Spec: #9764; docs/spec-notes/barter-menu.md §5

Four lines of FalloutNV.esm call ShowBarterMenu from their begin script instead of their end script [observed: the records]: Cliff Briscoe's `CliffBriscoeOpenStore` (INFO 0x0008D08B), Torres's in Hidden Valley (INFO 0x0015FD06) and the White Glove vendor's (INFO 0x001584C6, 0x001584C7).

NVForever now: the line is said, then the menu opens, as with every other vendor; closing it brings the topics back [design] (`fnv_game::Game::open_held_barter`). Until #9764 the menu opened at once and the line was said after it was closed.

In the original, at Cliff's shop in Novac:

1. Ask what he sells until the trade topic is offered, and pick it. Does the menu open before his line, over it, or after it? Is the line heard while the menu is up?
2. Close the menu. Is anything said then (the line, or the rest of it), before the topics come back?
3. The same with Torres.

Report the order for each, with times from the video if there is one.
