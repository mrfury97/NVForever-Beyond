# Spec note: camera field of view (Layer 3)

Tags as in `nif.md`. Measured against the owner's reference frames of the original game
(FNV 1.4.0.525, `tools/capture/README.md` §7); the frames and the per-camera renders are
private and not committed.

## 1. The setting

- The game's field of view is a single number in degrees, 75 by default: `fDefaultFOV=75`
  in the owner's `FalloutPrefs.ini` for every capture [observed], and the script function
  `SetCameraFOV` falls back to 75 when its argument is omitted or 0 [documented: GECK wiki
  via `script-functions-catalogue.md`].
- Which angle the number measures (horizontal or vertical, and at which aspect ratio) is
  not stated in any source the project has. §2 measures it.

## 2. Measurement (2026-10-09) [observed]

Reference frames: the four starter cameras of `tools/capture/frames/cameras.json`
(`goodsprings_noon`, `goodsprings_dusk`, `goodsprings_hill_lod`, `lake_shore_noon`),
captured in first person with the game windowed at 1280 × 720 (16:9), `fDefaultFOV=75`.

Method: `nvforever` renders each camera with the lab scenario's own arguments
(`L3.frame.*`: pose, `--eye-height=120`, hour, weather, `--size=1280x720`, no text
overlay) and only `--fov` changed. `--fov` was then the horizontal angle at the window's
aspect, so each value below is the horizontal angle at 16:9. Score: the lab's image SSIM
(`parity-lab/fnvlab/image.py`: luminance, 192-pixel working width). The remaining
differences after alignment are rendering (sky and clouds, grass, tone), so absolute SSIM
stays low; the peak position is what matters.

Candidate rules for "75":

| Rule | Horizontal at 16:9 | Vertical | noon | dusk | hill_lod | lake |
|---|---|---|---|---|---|---|
| 75 horizontal at the window's aspect (old `nvforever`) | 75.0° | 46.7° | 0.181 | 0.237 | 0.182 | 0.179 |
| 75 horizontal at 16:10, vertical kept | 80.9° | 51.2° | 0.222 | 0.267 | 0.239 | 0.201 |
| **75 horizontal at 4:3, vertical kept ("Hor+")** | **91.31°** | **59.8°** | **0.417** | **0.411** | **0.490** | **0.391** |
| 75 horizontal at 5:4, vertical kept | 95.0° | 63.1° | 0.306 | 0.326 | 0.405 | 0.322 |
| 75 vertical | 107.5° | 75.0° | 0.181 | 0.270 | 0.239 | 0.241 |

Fine sweep (horizontal at 16:9 in 0.5° steps from 89° to 93°, plus 87° and 95°): the best
value is 91.5° for noon (0.420), dusk (0.415) and lake (0.393) and 92.5° for hill_lod
(0.499, a flat top from 91.5° to 93° within 0.003; the view is mostly open road with few
vertical edges). Every camera scores within 0.01 of its best at 91.31°. The score falls
by 0.06–0.11 at 89° and by 0.03–0.07 at 93° (hill_lod's flat top aside), so the
measurement resolves the angle to about ±0.5°.

Visually (50/50 blends of the reference and the 91.31° render): the store signs, power
poles, crates and bushes at Goodsprings, the Prospector Saloon and road at the hill
camera, and the rocks and the tower across the lake overlap; at 75° the render is a 1.33×
zoom of the game's view.

## 3. Rule [hypothesis]

The FOV setting is the horizontal angle of a 4:3 view; at other aspect ratios the vertical
angle is kept and the horizontal angle grows with the width ("Hor+"):

- vertical = 2·atan(tan(setting / 2) · 3/4) (59.84° for 75);
- horizontal at aspect *a* = 2·atan(tan(vertical / 2) · *a*) (75° at 4:3, 85.3° at 16:10,
  91.3° at 16:9).

`nvforever` implements this (`vertical_fov` in `engine/nvforever/src/main.rs`; `--fov`
keeps meaning the game's setting). Bevy's perspective `fov` is the vertical angle, so a
resized window keeps the rule without further work.

Only 16:9 has been measured, so a rule that gives 91.3° at 16:9 by another route (for
example a fixed horizontal angle regardless of aspect) is not ruled out. Test: capture
one camera at 16:10 (e.g. 1280 × 800) or 4:3 (1024 × 768); the rule predicts 85.3° and
75° horizontal. The first-person weapon's separate FOV (`SetCameraFOV`'s second argument)
is not covered: the frames show no weapon.

## 4. Aiming down the sights

- While a gun is aimed down the sights the view zooms in to the weapon's Sight FOV
  (WEAP DNAM `sight_fov`, combat-data.md §1.1), the field of view down the sights; 0
  "essentially disables iron sights" [documented: GECK wiki Weapons]. The zoom is per
  weapon: the Varmint Rifle zooms in further than the Sturdy Caravan Shotgun [observed:
  the owner's playtest, 2026-10-16; reference shots private].
- The Sight FOV is read in the units of the FOV setting (§3: the horizontal angle at 4:3,
  the vertical angle kept) [hypothesis]. Test: a reference shot down a weapon's sights
  at 16:9, matched as in §2, should peak at the horizontal angle §3 gives for its Sight
  FOV.
- The zoom takes 0.25 s each way, eased at both ends [design: not captured]; both points
  of view zoom [hypothesis]. Scoped weapons (Has Scope) use the same angle for now; their
  scope overlay is not built.
- Built in `engine/nvf-play/src/aim_zoom.rs`; smoke scenario `aim-zoom`.
- A conversation narrows the view too, and lays that over this angle without becoming its
  base: docs/design/dialogue-play.md §8.8.

### 4.1 True iron sights

- Every weapon model surveyed has a node `##SightingNode` under its root, behind the gun
  at the height of the sights, turned as the barrel's `ProjectileNode` [observed:
  `Fallout - Meshes.bsa`, model space (forward along +X, up, side)]:

  | model | `##SightingNode` | `ProjectileNode` |
  |---|---|---|
  | varmintrifle.nif | (−12.55, 8.14, 0) | (46.46, 7.00, 0) |
  | 10mmpistol.nif | (−25.76, 7.69, 0.18) | (17.84, 4.05, 0) |
  | huntingshotgun.nif | (−3.83, 7.25, 0.23) | (62.11, 5.90, 0.23) |
  | cowboyrepeater.nif | (−6.09, 7.71, 0) | (53.10, 6.55, 0) |
  | trailcarbine.nif | (−8.07, 7.75, 0) | (49.04, 6.36, 0.01) |
  | 357revolver.nif | (−25.78, 7.67, 0) | (23.44, 6.51, −0.02) |

  [hypothesis] The node marks where the eye goes down the sights. 18 more guns name it
  `SightingNode` (once `SightingNOde`) without the `##` (nif-node-audit.md row 1). The
  laser rifle, laser pistol and minigun models have no such node; the plasma rifle has
  one at (−13.39, 11.7, 0.17) [observed].
- As the game ships, the aim-down-the-sights clips (`2hraimis.kf`, `1hpaimis.kf`) hold
  the gun centred but low: the rear sight sits about 60–85 px below the middle of a
  720-line frame [observed: the owner's screenshots, Varmint Rifle and Weathered 10mm,
  2026-10-20]. With "true iron sights" the front post is at the middle and the gun is
  higher and nearer the eye; the world is framed the same, so only the weapon moves
  [observed: the same screenshots].
- In first person a gun with WEAP DNAM flags 1 bit 6, "Don't Use 1st Person IS
  Animations", keeps the hip pose while aimed: the original plays no down-the-sights clip
  for it and only zooms the view [documented: GECK wiki Weapons, "When checked, the player
  will not use the weapon's iron sight animation in 1st person mode"; observed: the owner's
  screenshots, 2026-10-24, Laser Rifle at the hip and aimed, same pose, zoomed; the owner:
  "base game has no aim animation it literally just zooms the screen in"]. The
  third-person body still plays its `AimIS` clips [observed: the owner, "third person is
  still animated"]; its own flag, "Don't Use 3rd Person IS Animations", is not built.
  [hypothesis] The flag decides, not the model's sighting node (#8381; until then
  NVForever went by the node, checked only on the laser rifle, which has the flag and no
  node). The Plasma Pistol and the Pulse Gun (flag off, no node) play the aim clip; true
  iron sights have nothing to line up on them, so the clip's own pose shows; observer check
  `docs/handoff/observer-checks/8381-plasma-pistol-aim-pose.md`. [design] A flagged gun
  whose model has a sighting node (none in FalloutNV.esm: the flagged lasers, Minigun,
  launchers and Sniper Rifle have none, #8381) is aimed down its sights all the same, so a
  mod's or a script's added sights are used. NVForever does this whatever the
  true-iron-sights switch says (`player_body.rs`, `plays_sights_clips`).
- NVForever (on by default, settings page, `--no-true-iron-sights`): the arms rig's
  `Bip01 Translate` is turned about the sighting node so the barrel's axis lies along
  the view and moved so the node lands on the camera node, eased in with the zoom
  [design]. The barrel's axis is always taken from the weapon root (`+X` of the `Weapon`
  node, matching `Rig::weapon_aim_at`), not from `##SightingNode`'s immediate parent,
  while the sighting point itself is evaluated along the node's path under `Weapon`
  [design], so animated intermediate helper nodes above `##SightingNode` move the
  sighting point without tilting the barrel axis off the weapon root. A lever-action rifle's node is on the receiver, so with it on the eye the
  gripping hand came to the eye's depth (Trail Carbine 0.35 units ahead, Cowboy
  Repeater −1.6; Varmint Rifle 14.8) [observed: the motion trace, 2026-11-17] and the
  right forearm, reaching back past the camera, filled the bottom of the view (the
  owner's video). The node goes on along the line of sight until the right hand is 3
  units ahead of the eye (`iron_sights::eye_relief`, measured while the gun is only
  held, not while a lever is worked); the sights stay on the eye's line [design].
  (12 units until 2026-11-30.) Down the sights the arms rig zooms with the view: drawn
  as at the unzoomed view, the share of the way the sights are up, so the gun is
  magnified as the world is and the hand and forearm leave the frame [design: the owner,
  2026-11-30, a screenshot of the original's Cowboy Repeater down its sights, the rear
  sight ring about two fifths of the view's height with the front post inside, no hand;
  this section's "both points of view zoom" hypothesis]. Not with a 3D scope.
  Only weapons whose model has the node; the others keep the original aim
  [design: the owner, 2026-10-20, "check its nif for the sight node"]. The crosshair is
  hidden while the sights come up [design: the owner, 2026-10-20]. The switch is on the
  settings page's Gameplay tab.
- A kNVSE replacement of the down-the-sights clip (a pack's `2hraimis.kf`, made for the
  original, which has no true iron sights) whose own pose is already down the sights
  keeps its own distance of the sights
  from the eye when that is more than the eye relief: the barrel within 1.5° of the view
  and the sighting node within 0.6 units of the eye's line count in full, past 3° or
  1.2 units not at all, eased between (`iron_sights::authored_share`, `kept_relief`)
  [design: #6373; hypothesis: that the packs' clips hold the sights on the eye's line,
  not checked with their files]. Lined up as the stock clips, the right hand came to
  3 units ahead of the eye, and the sleeve and hand filled the lower middle of the view
  with `Rock_SingleShotgun` and `Rock_CaravanShotgun` [observed: player reports
  R-H5PF2BBV, R-M8GWGC6R]. The stock clips are lined up as before, whatever their pose. Observer check `6373-knvse-pack-aim-down-sights`.
- Built in `engine/nvforever/src/iron_sights.rs`; smoke scenarios `true-iron-sights`,
  `true-iron-sights-laser`.

## 5. VATS camera shots (CAMS)

**Flags.** The CAMS DATA flags are, by bit [documented: xEdit wbDefinitionsFNV.pas CAMS;
`fnv_game::camera_paths`]: 0x01 Position Follows Location, 0x02 Rotation Follows Target,
0x04 Don't Follow Bone, 0x08 First Person Camera, 0x10 No Tracer, 0x20 Start At Time Zero.
The CameraShot dialog describes each one [documented: GECK wiki CameraShot]:

- **Don't Follow Bone**: the camera stops following the attacker's weapon bone and uses
  the actor's centre (Bip01) instead. NVForever keeps the shot on the actor's centre and
  drops the rise to the hit part's bone, while Position Follows Location and Rotation
  Follows Target still apply [design: #6909; which point the original follows when the
  flag is clear is not observed].
- **First Person Camera**: the shot ignores the path's NIF and uses the first-person
  view.
- **No Tracer**: bullets seen through the shot have no tracers. NVForever hides the
  ballistic tracer while such a shot plays [design: #6909].
- **Start At Time Zero**: the camera animation starts at the beginning of its sequence.
  Without the flag, NVForever starts at the controller's start time [hypothesis: the
  page says only what the flag forces].

**Field of view of a shot's model.** A shot's model (`meshes\vatscameras\…`) carries an
`NiCamera` whose frustum gives a horizontal angle of 2·atan(right / near) [documented:
nif.xml NiCamera, its frustum fields (`schemas/nif/scene.json` NiCamera); observed:
`simplefronthitl03.nif` and `snipercamhit01.nif`, right 0.767 at near 1, 75°]
(`nvf_assets::camera_shot`). NVForever reads that angle like the FOV setting: the
horizontal angle of a 4:3 view, the vertical angle kept at other aspects ("Hor+", §3)
[hypothesis: the observed 75° equals the default FOV setting, which §3 measured as 4:3
horizontal]. It holds the angle to 15–120° [design: #6909].

## 6. Explosion shake: overlapping shakes

An explosion near the player shakes the view for a moment (`nvf-play` `shake`; its
strength and length are ours [design], the original's not measured). When several shakes
overlap, the view shakes as hard as the strongest of them is at that moment; they do not
add up [hypothesis: #9055; observer check 9055-overlapping-explosion-shakes]. Until
#9055 they added up, capped at twice one full shake. A script that places an explosion
on every frame then held the view at that cap: Mothership Zeta's ship battle
(`DLC05BridgeStarSpinSCRIPT`) places `DLC05FF01cartShake` on every frame for 60 s
[documented: Zeta.esm, the script's source text; observed: player report R-J3Q8V88R].
With the strongest-one rule the same explosion placed again and again holds one steady
shake of that explosion's strength.
