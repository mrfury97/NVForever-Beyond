# When does xNVSE's OnMurder fire, and for which kills?

Priority: P3
Needs: the original with xNVSE; a save in Goodsprings; a person at the keyboard; the
console; a small script mod (or a console `SetEventHandler` through a tool that allows it)
whose OnMurder handler prints its two arguments, `GetSelfAlt`, `GetDead` on the first
argument and `IsPCAMurderer`
Spec: #9153, [ext-events.md](../../spec-notes/ext-events.md) §2.1,
[crime-karma.md](../../spec-notes/crime-karma.md) §3.4

OnMurder passes the murdered actor, then the murderer [documented: NVSE Event Handling].
The page does not say at which moment of the kill it runs or which kills count. Ours: it
runs where the engine judges the player's kill a murder (a non-Evil NPC that was not
fighting the player of its own accord), before the victim is dead and before
`IsPCAMurderer` turns 1, with the victim as the calling reference, as OnDeath
(`fnv_game::Game::player_kills_karma`) [hypothesis: that moment and that calling
reference]. Never for an Evil victim (a Powder Ganger convict at Karma −500 shot by the
player gave OnDeath and no OnMurder [observed: crime-karma.md, the `player_kills`
campaign]), a kill in self-defence, or one NPC killing another [hypothesis: the event
follows the game's own murder judgement].

In the original: kill a Neutral Goodsprings settler unseen (`kill` from the console with
the player as the killer, `<ref>.kill player`), then a Powder Ganger (Evil), then a
settler who attacked first (`<ref>.startcombat player`, then kill it). Then have one NPC
kill another (`<ref>.kill <other ref>`).

Report, for each kill: whether the handler ran and how often; its two arguments;
`GetSelfAlt`; whether the victim was already dead inside the handler; and `IsPCAMurderer`
inside the handler and after.
