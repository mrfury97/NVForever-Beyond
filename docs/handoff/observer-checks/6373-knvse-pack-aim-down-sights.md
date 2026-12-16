# With a kNVSE first-person pack, where does the original hold the gun down the sights?

Priority: P3
Needs: the original with kNVSE and a first-person pack for the Single Shotgun or the
Caravan Shotgun (`Rock_SingleShotgun`, `Rock_CaravanShotgun`), a person at the keyboard,
screenshots at the hip and down the sights; the pack's `_1stPerson\2hrAimIS.kf` decoded
(`fnvtool nif decode`) for the second part.
Spec: #6373; docs/spec-notes/camera.md §4.1.

NVForever since #6373 [design; hypothesis: that such a pack's `2hraimis.kf` already holds
the sights on the eye's line]: while a kNVSE replacement of the down-the-sights clip is
in and its own pose has the barrel within 3° of the view
and the sighting node within 1.2 units of the eye's line, true iron sights keep the clip's
own distance of the sights from the eye instead of bringing the right hand to 3 units ahead
of it (`iron_sights::kept_relief`). The log then says `true iron sights: the clip holds the
sights on the eye's line (…); kept … units out`. Before, both reports' screenshots showed the
sleeve and hand filling the lower middle of the view (R-H5PF2BBV, R-M8GWGC6R).

1. In the original with the pack, aim the Single Shotgun down its sights, level, standing.
   Report a screenshot: is the hand or sleeve in view, and how large is the rear sight?
2. From the decoded clip: the `Camera1st`, `Bip01 Translate` and `Weapon` tracks, and
   where `scattergun.nif`'s `##SightingNode` lands against `Camera1st` in the clip's pose
   (on the eye's line or not, and how far out). If it is not on the line, the rule above
   does not apply to this pack and the cause is elsewhere.
3. With NVForever and the same pack: does the log line above appear, and does the view
   match step 1?
