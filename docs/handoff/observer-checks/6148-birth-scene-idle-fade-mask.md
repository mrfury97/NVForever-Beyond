# TTW birth scene: when does the wheel-out end, where does the fade land, how muffled is Dad?

Priority: P3
Needs: Tale of Two Wastelands installed, a new game to the Vault 101 birth scene (CG00); screenshots or a recording; Dad's lines heard.
Spec: #6148; `engine/nvforever/src/idles.rs` (`IdleSlot::stop_package`), `engine/nvf-play/src/voice_filter.rs`

NVForever now: when a script's `RemoveScriptPackage` takes off the package whose Loop Forever idle the actor plays, the idle stops and fades out at once; an idle that plays once still plays to its end, as the NV opening's stand-up does (docs/spec-notes/idles.md §5) [hypothesis]. Before, a looping idle played the rest of its clip, so TTW's stage 100 (`player.RemoveScriptPackage`, then the move to the playroom and the "One Year Later" film) left the 20 s wheel-out (`LooseCG00PlayerSection05`) driving the view for up to 13 s past the film [observed: player report R-Z8HNMN3X; NVForever run of 2026-12-07, stage 80 then 100 by console: view back 1.5 s after stage 100, 15 s before the fix]. The world keeps running under the trait menu here, and Dad's surgical mask (ARMO `CG00SurgicalMask`, DNAM "Modulates Voice") puts every CG00 line through the helmet radio filter [observed: the report's log].

In the original, with TTW:

1. After the birth, while being wheeled out, does the wheel-out animation stop as soon as the screen goes white (stage 100), or does it play on after "One Year Later"?
2. While the trait menu is open, does the scene (Dad, the wheel-out animation) wait, or play on under the menu?
3. Where in the wheel-out does the fade to white begin: right after Dad's last line, or later?
4. How muffled is Dad's voice with the surgical mask, next to a helmeted NPC (a Brotherhood paladin) and next to an unmasked NPC? A recording of one line of each.

Report for each: what is seen or heard (screenshots, or a short recording for 4).
