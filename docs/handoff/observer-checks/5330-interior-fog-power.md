# Does an interior's stored fog power shape its fog, and which way?

Priority: P3
Needs: a person at the keyboard with screenshots; Tale of Two Wastelands (Point Lookout) for
Calvert Mansion, or any interior whose XCLL fog power is not 1 (34 cells of the load order
store 0.5, 71 store 0.6 [observed: #5330]); the same views in NVForever
Spec: #5330, [world.md](../../spec-notes/world.md) §6 "Fog power", "Interior fog power";
contested rule `interior-fog-power` ([contested-rules.md](../contested-rules.md))

Ours since #5330: indoors the fog is a straight line from near to far, the stored power not
drawn (fog.rs `interior_power`) [hypothesis]. Outdoors the power curve
((d − near) / (far − near))^power stays [hypothesis, fitted to Dead Money's and the
Mojave's frames]. Before #5330 interiors took the outdoor curve too, and Calvert Mansion
(DLC04Mansion01: fog 0..3,000, power 0.5, colour (71, 60, 35), clip 0, no lighting
template) drew a third of its brown fog on things 300 units away, where a tester says the
original shows far less [observed: NVForever; the original by the tester's account].

1. In Calvert Mansion's entrance hall (`coc DLC04Mansion01`), stand by the door and take a
   screenshot looking at the stairs, then the same view with the fog toggled off at the
   console (`tfog`, if the console takes it [hypothesis]; otherwise say so and skip it). Note the console
   position (`player.getpos x/y/z`) and heading (`player.getangle z`).
2. Do the same in an interior with power 1 and a short fog range (for comparison), and in one
   with a power above 1 if the load order has one.
3. Report: the screenshots with and without fog, and the pixel colour of a wall about 300
   units away, of one about 1,500 units away and of the far end. The share of fog at each
   distance is (fogged − unfogged) / (fog colour − unfogged), per channel.

From the shares: about 0.1 at 300 units and 0.5 at 1,500 is a straight line (ours now); about
0.32 and 0.71 is the power curve as outdoors (ours before); far less than a straight line near
and catching up late means a power under 1 thins the near fog.
