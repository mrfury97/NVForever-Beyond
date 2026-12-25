# Which event does B42 Loot play its container and body loot animation on?

Priority: P3
Needs: the owner's install with B42 Loot (and its requirements), a save near a container and a
body; a person at the keyboard; the mod's plugin scripts read in the GECK or xEdit (its
script text only, no DLL)
Spec: #9036, docs/design/quick-loot.md §5

NVForever now: a Quick Loot take from a container or a body sends the player's activation
events, the extender's OnActivate (target, player) and then ShowOff:OnPreActivate on the
target, once per take; a veto from the latter stops that take [design, #9036]. Picking up a
world item goes through ShowOff:OnAdd with the world reference as its calling reference
(#3920). The container menu's own events (MenuMode 1008, OnMenuOpen/OnMenuClose 1008,
GetMenuTargetRef) are not sent for the list [design].

Which hook B42 Loot uses for a container or a body is not known here [hypothesis: OnActivate
or ShowOff:OnPreActivate, the events the full menu sends first].

In the original (or from the mod's scripts):

1. Read B42 Loot's scripts: which `SetEventHandler`/`SetEventHandlerAlt` events, menu-open
   handlers or MenuMode blocks lead to its loot idle for a container or a body.
2. In game, open a container with E and take an item; note when the idle plays (on E, on
   the take, or when the menu closes).
3. In NVForever with Quick Loot on, take from the same container with E and note whether
   the idle plays (log: `the player plays ... on the first-person rig (Script)`).

Report the event and the moment. If it is a menu event, Quick Loot needs to send that one
instead (quick-loot.md §5).
