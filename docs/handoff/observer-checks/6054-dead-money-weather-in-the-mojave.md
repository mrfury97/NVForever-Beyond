# How bright is the Mojave's ground under Dead Money's East Town weather?

Priority: P3
Needs: any save that reaches Goodsprings with Dead Money installed (no mods that change
weathers, climates or image spaces); unattended capture is enough (console `fw`, `set
GameHour`, screenshots); the owner's 8x MSAA setting as in the other frame comparisons
Spec: #6054, docs/spec-notes/world.md §6 "Dead Money's East Town weather in the Mojave"

A player's report (#6054) showed a red sky over a black ground by Ringo's gas station at
09:15, under a mod climate (`AADNClimate`) that brought `NVDLC01EastTownWeather`
(DeadMoney.esm 0x010124C5) to the Mojave; that mod also changed the weather's fog and the
grade, so the report's picture is not the masters' [observed: the report's `sky:` lines].
With the masters only, NVForever draws the weather there with its adapter
`NVDLC01EastTownIS` at every time of day: grade saturation 0.71, contrast 1.33 around 0.34,
brightness 0.85, tint (0.96, 0.44, 0.29) at 0.57; Target LUM 4.2 [observed: smoke
`dlc-weather-mojave-ground`, 2026-12-11]. At (-74588, 4647, 8770), 09:15, pitch 8 degrees
down, the mean colour of the rows 55-80 % down (the ground) is (15, 1, 4) facing north and
(12, 1, 3) facing south under the canopy; the top three tenths (the sky) about (100, 50,
52). Without the grade the ground is (38, 24, 42) and (33, 22, 37); at Salida del Sol
(`NVDLC01EastTownS`, (0, 0)) the same weather and hour give a graded ground of (32, 7, 12)
[observed]. Whether the original lifts this dim picture further (its HDR eye adaptation
with the adapter's Target LUM x3) or draws it as dark is not known [hypothesis].

In the original:

1. At Goodsprings, `player.setpos x -74588`, `player.setpos y 4647`, `player.setpos z 8770`
   (or stand at the north side of Ringo's gas station, under the canopy's edge), `set
   GameHour to 9.25`, `fw 010124C5` (the load order index of DeadMoney.esm in place of 01),
   wait 10 seconds for the weather and the eye adaptation to settle.
2. Screenshot facing north (heading 0) and facing south (heading 180), both 8 degrees below
   level, at 1280 x 720.
3. The same at Salida del Sol for scale: `cow NVDLC01EastTownS 0 0`, the same hour and
   weather, facing south.

Report the frames and, for each, the mean colour of the top three tenths and of the rows
55-80 % down (or say whether the ground is black, dark but readable, or as bright as Salida
del Sol's). NVForever's frames for comparison: smoke `dlc-weather-mojave-ground` saves
`dm_weather_mojave_north.png` and `dm_weather_mojave_south.png`.
