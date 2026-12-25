# How high a ledge does the player walk onto without jumping, from level ground and on a stair?

Priority: P2
Needs: a person at the keyboard (or a scripted walk); a save at Hoover Dam's observation
deck stairs (`HooverDamIntODeckStairs`) and anywhere with flat ground; `tcl` off;
screenshots or the debug position every few frames
Spec: #5797, [physics.md](../../spec-notes/physics.md) §6.9.6 (and §6.3, the step height)

NVForever climbs 24 (`step_height`) [hypothesis], and a stair's riser up to 34 only while
a stair climb is under way (a step up within the last 64 units walked) onto a top deep
enough to stand on [design, #5797]. From level ground how high a deep-topped ledge it gets
onto depends on the speed: 28 at a walk, up to 36 at a run [observed: synthetic runs,
§6.9.6]. The original is reported to walk up the neoclassical stairs' 32-unit top riser
[hypothesis: player reports].

1. Hoover Dam, `HooverDamIntODeckStairs`, the stairs at 0x001321AC: walk up them without
   jumping, then run up them. Report whether the player gets onto the landing, and the
   feet's height on the last tread and on the landing.
2. On level ground, place flat-topped statics with the console (`placeatme`, then
   `setscale` to the height) with tops 24, 28, 32 and 36 above the ground, each at least
   64 deep. Walk into each, then run into each,
   straight on. Report which ones the player gets onto, and how (smoothly, a hitch on the
   edge, not at all).
3. If 32 is climbed from level ground at a walk, the step height itself is higher than
   24 and NVForever's stair rule can go; give the highest box climbed walking and
   running.
