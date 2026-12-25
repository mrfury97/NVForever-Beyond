# Which values of the detection settings does the original play with?

Priority: P2
Needs: the original with the console and the vanilla load order (then the owner's load
order, if it differs); no particular save; the console's output written down
Spec: #9445, [detection.md](../../design/detection.md) §6 (captures to tune against)

Ours: `Settings::read` takes each of these from the load order's GMST when present and
falls back to our defaults otherwise [documented: `crates/fnv-game/src/detection.rs`
`Settings::default` and `Settings::read`]: `fSneakMaxDistance` 2500,
`fSneakExteriorDistanceMult` 2, `fSneakDistanceAttenuationExponent` 2,
`fSneakSoundsMult` 1.6, `fSneakSoundLosMult` 0.1, and `iSoundLevelLoud` / `Normal` /
`Silent`. Which of them the masters set and which only the game's built-in values hold
is not checked. Per the charter (AGENTS.md), nothing is read out of the binary and no
bulk dump of the built-in values is taken: only a value read one setting at a time in the
running game counts.

**In the original**: for each setting above, print its value in the console one at a time
(`GetGameSetting <name>`, as observer-checks.md already uses it) and write it down.
Report each value, and whether the load order sets it.

**In NVForever**: `fnvtool actor detect` prints the settings it measures with (its
`settings` field) for the same load order; compare them value for value.

## Answer, 2026-12-21 (capture job o49a_detection_settings_9445) [observed]

Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, the 10 official masters, save nvftest. Each
setting read on its own with `GetNumericGameSetting "<name>"`; which master sets it from
`fnvtool esm decode --edid` over FalloutNV.esm and the five story and arsenal DLC masters:

| Setting | In play | Set by | Ours |
|---|---|---|---|
| `fSneakMaxDistance` | 2500 | FalloutNV.esm | 2500 |
| `fSneakExteriorDistanceMult` | 2 | FalloutNV.esm | 2 |
| `fSneakDistanceAttenuationExponent` | 2 | no master: built in | 2 |
| `fSneakSoundsMult` | 1.6 | no master: built in | 1.6 |
| `fSneakSoundLosMult` | 0.1 | FalloutNV.esm | 0.1 |
| `iSoundLevelLoud` | 100 | no master: built in | 100 |
| `iSoundLevelNormal` | 50 | no master: built in | 50 |
| `iSoundLevelSilent` | 10 | FalloutNV.esm | 10 |

**All eight are the values NVForever uses** (`Settings::default`), so slow detection of a
shooter at range (#9445) does not come from any of these settings. The four courier's
stash pack masters do not name the built-in ones or fSneakMaxDistance either (a search of
the files for the names). The owner's modded load order was not read.
