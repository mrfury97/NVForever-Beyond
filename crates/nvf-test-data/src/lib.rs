//! The one way a test finds the game's `Data` folder (#7913).
//!
//! Game data is never in the repository, so a test that reads it (a "game-data test") has
//! to run without it too. Before this crate each such test read `FNVLAB_DATA_DIR` itself,
//! printed a skip reason that `cargo test` hides (libtest captures `eprintln!` of a
//! passing test) and passed: a green run did not say whether those checks ran.
//!
//! Through [`data_dir`] / [`data_dir_with`] a test without game data:
//!
//! - prints one line starting with [`SKIP_PREFIX`] straight to the process's stderr, past
//!   libtest's capture, so it shows in every run and `grep -c` counts it;
//! - fails instead of skipping when [`REQUIRE_VAR`] is `1`: the run on a machine with game
//!   data sets it so that a wrong path or a missing master cannot pass as "skipped".
//!
//! The list of game-data tests is `docs/game-data-tests.md`; `tests/list.rs` fails when it
//! and the tests that call this crate differ. How to run them: docs/development.md, "Tests
//! that need game data".

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The variables that name the game's `Data` folder, the first set one wins:
/// `FNVLAB_DATA_DIR` (the parity lab's), `NVFOREVER_DATA` (the game's and launcher's
/// development variable) and `NVF_DATA` (the smoke runner's).
pub const DATA_VARS: [&str; 3] = ["FNVLAB_DATA_DIR", "NVFOREVER_DATA", "NVF_DATA"];

/// `1`: a game-data test without its data fails instead of skipping.
pub const REQUIRE_VAR: &str = "NVF_REQUIRE_GAME_DATA";

/// The start of the skip line, the same in every game-data test, for `grep -c`.
pub const SKIP_PREFIX: &str = "game-data test skipped:";

/// The base game's master: what [`data_dir`] checks for.
pub const BASE_MASTER: &str = "FalloutNV.esm";

/// The game's `Data` folder with `FalloutNV.esm` in it, or `None` after the skip line
/// (a panic instead with `NVF_REQUIRE_GAME_DATA=1`).
#[track_caller]
pub fn data_dir() -> Option<PathBuf> {
    data_dir_with(&[BASE_MASTER])
}

/// The game's `Data` folder with every file of `needs` in it (paths relative to `Data`),
/// or `None` after the skip line (a panic instead with `NVF_REQUIRE_GAME_DATA=1`).
#[track_caller]
pub fn data_dir_with(needs: &[&str]) -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name);
    match find(env, needs) {
        Ok(dir) => Some(dir),
        Err(reason) => {
            skip(&reason);
            None
        }
    }
}

/// A game-data test that found its folder but not something else it needs (a file in an
/// archive, a record): the same skip line, or the same failure with `NVF_REQUIRE_GAME_DATA=1`.
#[track_caller]
pub fn skip(reason: &str) {
    let name = std::thread::current().name().unwrap_or("?").to_string();
    if required(|n| std::env::var_os(n)) {
        panic!("game-data test {name} has no data and {REQUIRE_VAR}=1: {reason}");
    }
    // Straight to the process's stderr: libtest captures `eprintln!` but not this.
    let _ = writeln!(std::io::stderr().lock(), "{}", skip_line(&name, reason));
}

/// The skip line for test `name` (libtest names a test's thread after the test).
pub fn skip_line(name: &str, reason: &str) -> String {
    format!("{SKIP_PREFIX} {name}: {reason}")
}

/// Whether [`REQUIRE_VAR`] asks for a failure instead of a skip.
pub fn required(env: impl Fn(&str) -> Option<OsString>) -> bool {
    env(REQUIRE_VAR).is_some_and(|v| v == "1")
}

/// The folder the variables name, with every file of `needs` in it, or why not. A folder
/// with `Data` inside (the game's own folder) is taken as that `Data`.
pub fn find(env: impl Fn(&str) -> Option<OsString>, needs: &[&str]) -> Result<PathBuf, String> {
    let Some((var, dir)) = DATA_VARS.iter().find_map(|v| env(v).filter(|d| !d.is_empty()).map(|d| (*v, PathBuf::from(d)))) else {
        return Err(format!("no game data ({} is not set)", DATA_VARS.join(", ")));
    };
    let dir = if !has_all(&dir, needs) && has_all(&dir.join("Data"), needs) { dir.join("Data") } else { dir };
    match needs.iter().find(|n| !dir.join(n).is_file()) {
        Some(missing) => Err(format!("{missing} is not in {} (from {var})", dir.display())),
        None => Ok(dir),
    }
}

fn has_all(dir: &Path, needs: &[&str]) -> bool {
    needs.iter().all(|n| dir.join(n).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |n| set.iter().find(|(k, _)| *k == n).map(|(_, v)| OsString::from(v))
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-test-data-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Data")).unwrap();
        d
    }

    #[test]
    fn without_a_variable_the_reason_names_them_all() {
        let e = find(vars(&[]), &[BASE_MASTER]).unwrap_err();
        assert_eq!(e, "no game data (FNVLAB_DATA_DIR, NVFOREVER_DATA, NVF_DATA is not set)");
        assert_eq!(find(vars(&[("FNVLAB_DATA_DIR", "")]), &[BASE_MASTER]).unwrap_err(), e, "an empty variable is unset");
    }

    #[test]
    fn the_first_variable_set_wins_and_a_missing_master_is_named() {
        let d = scratch("order");
        std::fs::write(d.join("Data").join(BASE_MASTER), b"").unwrap();
        let data = d.join("Data");
        let s = data.to_str().unwrap();
        assert_eq!(find(vars(&[("NVF_DATA", "/nowhere"), ("NVFOREVER_DATA", s)]), &[BASE_MASTER]).unwrap(), data);
        let e = find(vars(&[("NVF_DATA", s)]), &[BASE_MASTER, "DeadMoney.esm"]).unwrap_err();
        assert!(e.starts_with("DeadMoney.esm is not in ") && e.ends_with("(from NVF_DATA)"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_games_own_folder_is_taken_as_its_data() {
        let d = scratch("game");
        std::fs::write(d.join("Data").join(BASE_MASTER), b"").unwrap();
        assert_eq!(find(vars(&[("FNVLAB_DATA_DIR", d.to_str().unwrap())]), &[BASE_MASTER]).unwrap(), d.join("Data"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_one_requires() {
        assert!(required(vars(&[(REQUIRE_VAR, "1")])));
        assert!(!required(vars(&[(REQUIRE_VAR, "0")])));
        assert!(!required(vars(&[])));
    }

    #[test]
    fn the_skip_line_is_one_line_with_the_prefix() {
        assert_eq!(skip_line("radio_data::radio_programmes", "no game data"), "game-data test skipped: radio_data::radio_programmes: no game data");
    }
}
