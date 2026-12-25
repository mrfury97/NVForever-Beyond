//! Bounded waits for threads at the end of a run (#8480).
//!
//! Every wait for a thread at exit has a limit and says in the run log when it ran out:
//! a thread stuck in a driver call [hypothesis: #8480 names a poll stuck in the GPU driver
//! as possible, not seen] would otherwise hold the exit with no deadline, and the normal
//! route (`main` after `App::run`) has no watchdog (lost_exit.rs covers only a lost device).
//! A thread that has not ended in time is left running: the process ends through
//! `crash::exit_now` right after, which on Linux is `_exit` and does not wait for it.

use bevy::log::warn;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How often the wait looks at the thread.
const TICK: Duration = Duration::from_millis(1);

/// Wait at most `limit` for `thread` to end, then join it. `true` when it ended in time;
/// otherwise a warning names `what` and the limit, and the thread is left to the process end.
/// A thread that ended by panicking counts as ended, with its own warning.
pub fn join_within(thread: JoinHandle<()>, limit: Duration, what: &str) -> bool {
    let until = Instant::now() + limit;
    while !thread.is_finished() {
        if Instant::now() >= until {
            warn!("exit: {what} had not ended {} ms after it was asked to; the exit goes on without it", limit.as_millis());
            return false;
        }
        std::thread::sleep(TICK);
    }
    if thread.join().is_err() {
        warn!("exit: {what} panicked");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_thread_that_ends_in_time_is_joined() {
        let t = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(5)));
        assert!(join_within(t, Duration::from_secs(10), "test thread"));
    }

    #[test]
    fn a_stuck_thread_is_left_once_the_limit_runs_out() {
        let (release, held) = mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            let _ = held.recv();
        });
        let began = Instant::now();
        assert!(!join_within(t, Duration::from_millis(30), "test thread"));
        let took = began.elapsed();
        assert!(took >= Duration::from_millis(30) && took < Duration::from_secs(5), "{took:?}");
        drop(release);
    }

    #[test]
    fn a_panicked_thread_counts_as_ended() {
        let t = std::thread::spawn(|| panic!("synthetic"));
        assert!(join_within(t, Duration::from_secs(10), "test thread"));
    }
}
