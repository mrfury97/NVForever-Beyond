# What does the original show and allow when the crosshair is on a lake, a pool or a trough?

Priority: P3
Needs: a save by the Goodsprings troughs (placed water), one at a lake or creek with cell
water (Lake Mead's shore, or Zion Canyon with Honest Hearts); a person at the keyboard;
screenshots of the prompt
Spec: #8372, [activators.md](../../spec-notes/activators.md) §9.1

Ours (since #8372): when the view meets the water surface within activation reach before
anything solid, and the water type names an actor effect, the crosshair offers Drink with
the name "Water" [design: our own word; a water type's FULL is not shown because several
are leftover test names such as "TestGrantWater"]. Drinking applies the water type's
effect as at a sink. An item floating above the surface or standing in front of it keeps
the crosshair; one sunk under it yields to the water [hypothesis]. With the eye under the
surface no drink is offered; wading, or swimming with the head above water, it is
[hypothesis].

In the original:

- looking at a Goodsprings trough's water, and at a lake's: the prompt's name line and
  verb, word for word (screenshot);
- whether the drink is offered while standing in the water (wading), while swimming
  with the head above it, and looking up at it from under the surface;
- an item lying on the bottom of shallow water (a bottle dropped in a trough): whether
  the crosshair takes the item or the water;
- whether the water's effect (health, rads, H2O with Hardcore) applies once per press as
  at a sink.

If the name line differs, use what is seen (CLAUDE.md's string rule, `[observed: …]`);
if wading or swimming differs, change `fnv_phys::PhysWorld::water_on_ray`'s eye rule or
the target choice in `nvf_play::activate`.
