//! A load handoff from a launcher start (#8657): the launcher reads the game's stderr pipe
//! only until the game's first process ends, so the new run must not write into it.
//!
//! A stand-in launcher (this test) starts a first run with its stderr piped and the
//! launcher's mark; the first run starts its new run the way the handoff does and ends; the
//! stand-in closes the pipe; the new run then writes to stderr with `std::eprintln!` (which
//! panics on a failed write) and must keep going.

use super::not_the_launchers_pipe;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const ROOT: &str = "NVF_STDERR_PIPE_TEST_ROOT";
const LIMIT: Duration = Duration::from_secs(60);

fn test_run(name: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--ignored", "--exact", &format!("handoff::stderr_pipe_tests::{name}"), "--nocapture", "--test-threads=1"]);
    command
}

fn wait_for(file: &Path) -> bool {
    let start = Instant::now();
    while start.elapsed() < LIMIT {
        if file.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn a_new_run_after_a_launcher_start_survives_the_launcher_closing_its_pipe() {
    let root = tempfile::tempdir().unwrap();
    let mut first = test_run("first_run")
        .env(ROOT, root.path())
        .env(fnv_install::LAUNCHER_STDERR_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pipe = first.stderr.take().unwrap();
    let ended = first.wait().unwrap();
    assert!(ended.success(), "the first run: {ended}");
    // The launcher stops reading once the first run has ended, and closes its end.
    drop(pipe);
    std::fs::write(root.path().join("closed"), b"").unwrap();
    let done = root.path().join("done");
    assert!(wait_for(&done), "the new run did not get past its stderr writes");
    assert_eq!(std::fs::read_to_string(done).unwrap(), "kept going; mark passed on: false");
}

#[test]
#[ignore = "entered only by the stand-in launcher above"]
#[expect(clippy::zombie_processes, reason = "the new run outlives the first run, as after a real handoff")]
fn first_run() {
    assert!(std::env::var_os(ROOT).is_some(), "the stand-in launcher only");
    let mut next = test_run("new_run");
    next.stdin(Stdio::null()).stdout(Stdio::null());
    not_the_launchers_pipe(&mut next, std::env::var_os(fnv_install::LAUNCHER_STDERR_ENV).is_some());
    next.spawn().unwrap();
}

#[test]
#[ignore = "entered only by the first run above"]
fn new_run() {
    let root = PathBuf::from(std::env::var_os(ROOT).expect("the first run only"));
    assert!(wait_for(&root.join("closed")), "the stand-in launcher never closed its pipe");
    for n in 0..100 {
        std::eprintln!("a console line from the new run ({n})");
    }
    let marked = std::env::var_os(fnv_install::LAUNCHER_STDERR_ENV).is_some();
    std::fs::write(root.join("done"), format!("kept going; mark passed on: {marked}")).unwrap();
}

#[test]
fn only_the_launchers_pipe_is_withheld() {
    let mut kept = Command::new("not-spawned");
    kept.env(fnv_install::LAUNCHER_STDERR_ENV, "1");
    not_the_launchers_pipe(&mut kept, false);
    assert_eq!(kept.get_envs().collect::<Vec<_>>(), [(fnv_install::LAUNCHER_STDERR_ENV.as_ref(), Some("1".as_ref()))]);
    let mut withheld = Command::new("not-spawned");
    not_the_launchers_pipe(&mut withheld, true);
    assert_eq!(withheld.get_envs().collect::<Vec<_>>(), [(fnv_install::LAUNCHER_STDERR_ENV.as_ref(), None)]);
}
