# Tests that need game data

Some tests read the game's own files: the masters, the archives, the voice and head files.
Game data is never in the repository and CI has none (CLAUDE.md, the charter), so these
tests have to run without it too. They find the `Data` folder through one helper,
`crates/nvf-test-data` (#7913):

- **Without game data each prints one line** and passes:
  `game-data test skipped: <test>: <reason>`. The line goes straight to stderr, past
  `cargo test`'s output capture, so it shows in every run, and
  `grep -c 'game-data test skipped:'` counts them.
- **`NVF_REQUIRE_GAME_DATA=1` turns each skip into a failure.** A machine that has the game
  sets it, so a wrong path or a missing master cannot pass as "skipped".
- **The folder** is the first of `FNVLAB_DATA_DIR` (the parity lab's), `NVFOREVER_DATA`
  (the game's development variable) and `NVF_DATA` (the smoke runner's) that is set. The
  game's own folder works too: its `Data` is used.

How to run them: [below](#running-them); why nothing runs them on a schedule yet:
[development.md](development.md#tests-that-need-game-data-7913).

## Running them

On a machine with the game, all of them, a skip failing:

```bash
NVF_REQUIRE_GAME_DATA=1 FNVLAB_DATA_DIR="$D" cargo test --release --locked -p fnv-game -p fnv-actor -p fnv-voice
```

```powershell
$env:NVF_REQUIRE_GAME_DATA = "1"; $env:FNVLAB_DATA_DIR = "C:\path\to\Data"
cargo test --release --locked -p fnv-game -p fnv-actor -p fnv-voice
```

`NVFOREVER_DATA` or `NVF_DATA` work in place of `FNVLAB_DATA_DIR`. One file alone: the
command in the list, with the same variables. Without `NVF_REQUIRE_GAME_DATA`, count what
was skipped:

```bash
cargo test --release --locked -p fnv-game -p fnv-actor -p fnv-voice 2>&1 | grep -c 'game-data test skipped:'
```

## The list

A new game-data test calls `nvf_test_data::data_dir()` (or `data_dir_with(&MASTERS)`, or
`nvf_test_data::skip(reason)` for something else it lacks) and never reads the variables
itself. `crates/nvf-test-data/tests/list.rs` fails when this table and the files that call
the helper differ, or when a test file reads a data variable itself; on a difference it
prints the table to paste here. A file can hold tests that need no data as well: the
command runs those too.

<!-- game-data-tests:begin (crates/nvf-test-data/tests/list.rs checks this table) -->
| File | Runs with |
|---|---|
| `crates/fnv-actor/tests/real_data.rs` | `cargo test --release --locked -p fnv-actor --test real_data` |
| `crates/fnv-game/src/abilities.rs` | `cargo test --release --locked -p fnv-game --lib abilities:: -- --include-ignored` |
| `crates/fnv-game/tests/build_identity.rs` | `cargo test --release --locked -p fnv-game --test integration build_identity::` |
| `crates/fnv-game/tests/camera_paths.rs` | `cargo test --release --locked -p fnv-game --test integration camera_paths::` |
| `crates/fnv-game/tests/caravan_data.rs` | `cargo test --release --locked -p fnv-game --test integration caravan_data::` |
| `crates/fnv-game/tests/combat_lines_data.rs` | `cargo test --release --locked -p fnv-game --test integration combat_lines_data::` |
| `crates/fnv-game/tests/coop_companion_offers_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_companion_offers_data::` |
| `crates/fnv-game/tests/coop_disguises_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_disguises_data::` |
| `crates/fnv-game/tests/coop_guest_doctor_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_guest_doctor_data::` |
| `crates/fnv-game/tests/coop_guest_panel_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_guest_panel_data::` |
| `crates/fnv-game/tests/coop_guest_story_xp_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_guest_story_xp_data::` |
| `crates/fnv-game/tests/coop_guest_trade_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_guest_trade_data::` |
| `crates/fnv-game/tests/coop_lent_perks_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_lent_perks_data::` |
| `crates/fnv-game/tests/coop_prereqs_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_prereqs_data::` |
| `crates/fnv-game/tests/coop_quest_items_data.rs` | `cargo test --release --locked -p fnv-game --test integration coop_quest_items_data::` |
| `crates/fnv-game/tests/crippled_limbs_data.rs` | `cargo test --release --locked -p fnv-game --test integration crippled_limbs_data::` |
| `crates/fnv-game/tests/dialogue_data.rs` | `cargo test --release --locked -p fnv-game --test integration dialogue_data::` |
| `crates/fnv-game/tests/dialogue_hold_data.rs` | `cargo test --release --locked -p fnv-game --test integration dialogue_hold_data::` |
| `crates/fnv-game/tests/fixtures_data.rs` | `cargo test --release --locked -p fnv-game --test integration fixtures_data::` |
| `crates/fnv-game/tests/hit_effects_data.rs` | `cargo test --release --locked -p fnv-game --test integration hit_effects_data::` |
| `crates/fnv-game/tests/item_ref_health.rs` | `cargo test --release --locked -p fnv-game --test integration item_ref_health::` |
| `crates/fnv-game/tests/nellis_hangar_doors.rs` | `cargo test --release --locked -p fnv-game --test integration nellis_hangar_doors::` |
| `crates/fnv-game/tests/quest_marker_data.rs` | `cargo test --release --locked -p fnv-game --test integration quest_marker_data::` |
| `crates/fnv-game/tests/radio_data.rs` | `cargo test --release --locked -p fnv-game --test integration radio_data::` |
| `crates/fnv-game/tests/spawn_placeholders.rs` | `cargo test --release --locked -p fnv-game --test integration spawn_placeholders::` |
| `crates/fnv-game/tests/turret_death_data.rs` | `cargo test --release --locked -p fnv-game --test integration turret_death_data::` |
| `crates/fnv-voice/tests/real_data.rs` | `cargo test --release --locked -p fnv-voice --test real_data` |
<!-- game-data-tests:end -->
