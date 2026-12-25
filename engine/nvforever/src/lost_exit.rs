//! The bounded end of a run whose graphics device was lost (#4926).
//!
//! [observed: #4926, Windows 11, RTX 5070 Ti, 2026-11-28] After a device loss with no panic,
//! `crash::render_error` wrote the crash report, posted `AppExit` and returned
//! `StopRendering`, and then the process stayed up until it was killed (288 s in one run):
//! its logging stopped, `main` waited in `WaitOnAddress`, and the render, `gpu poll` and
//! `nvf-run-end` threads were still alive. [hypothesis: #4926 ranks the waits; which one
//! held it is not known] A secondary panic parked by the panic hook, render-world teardown
//! waiting for the render thread, or a Vulkan call that waits for a lost device
//! (`vkDeviceWaitIdle` in a surface's teardown) can each hold `main` without a deadline.
//!
//! So once the report is written, a detached thread ("nvf-lost-exit") ends the process
//! with exit code 1 after a grace period, whatever the shutdown is waiting for. The normal
//! shutdown (`main`'s return and `crash::exit_now`) still runs and usually wins: it ends
//! with the same code, as `AppExit::error()` is 1. Either way the exit watcher
//! (exit_watch.rs) sees code 1 and writes its line.
//!
//! The order is fixed (and tested below): report first, watchdog armed second, the player's
//! message box third. A message box being read holds the end: the grace starts when the
//! player closes it, but a box nobody answers holds it for [`NOTICE_CAP`] at most, so an
//! unattended machine does not keep a dead game up. Unattended runs (a test aid drives
//! them) show no box (crash::tell_player_at_start), so they end within [`GRACE`].
//!
//! The end itself (`crash::end_process`, shared with every exit route, #8480) closes a
//! running frame capture with a bounded wait, writes its lines with the run log's lock
//! waited on for at most 200 ms (`crash::write_now`) and takes no other engine lock and
//! makes no GPU call: on Windows
//! `TerminateProcess` on itself, which runs no DLL's detach code (a driver's included)
//! [documented: Microsoft, "TerminateProcess": "the state of global data maintained by
//! dynamic-link libraries (DLLs) may be compromised"; it is what we want skipped here];
//! on Linux `_exit` as `crash::exit_now` does (#1825); elsewhere `std::process::exit`.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// How long the normal shutdown gets after the report (or after the player closed the
/// message box) before the process is ended [our choice: #4926 asks for "a few seconds";
/// a clean teardown of a lost device took well under 1 s in the `device-lost-report` smoke
/// runs].
pub const GRACE: Duration = Duration::from_secs(5);

/// The longest an unanswered message box holds the end [our choice].
pub const NOTICE_CAP: Duration = Duration::from_secs(120);

/// How often the watchdog looks at the clock.
const TICK: Duration = Duration::from_millis(100);

/// The player's message box, as far as the end is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// None was shown (an unattended run, or not on Windows).
    None,
    /// It is on the screen.
    Open,
    /// The player closed it this long after the watchdog was armed.
    Closed(Duration),
}

/// Whether the process is to be ended, `waited` after the watchdog was armed.
pub fn due(waited: Duration, notice: Notice) -> bool {
    let from = match notice {
        Notice::None => Duration::ZERO,
        Notice::Open => NOTICE_CAP,
        Notice::Closed(at) => at.min(NOTICE_CAP),
    };
    waited >= from + GRACE
}

/// The shared state between the thread that ends the run and the watchdog.
pub struct Watch {
    armed: Instant,
    /// 0 no box, 1 open, 2 closed.
    state: AtomicU8,
    /// When the box was closed, in milliseconds after `armed`.
    closed_ms: AtomicU64,
}

impl Watch {
    pub fn new() -> Self {
        Self { armed: Instant::now(), state: AtomicU8::new(0), closed_ms: AtomicU64::new(0) }
    }

    /// The message box is about to be shown.
    pub fn opened(&self) {
        self.state.store(1, Ordering::SeqCst);
    }

    /// The player closed the message box.
    pub fn closed(&self) {
        let ms = u64::try_from(self.armed.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.closed_ms.store(ms, Ordering::SeqCst);
        self.state.store(2, Ordering::SeqCst);
    }

    pub fn notice(&self) -> Notice {
        match self.state.load(Ordering::SeqCst) {
            1 => Notice::Open,
            2 => Notice::Closed(Duration::from_millis(self.closed_ms.load(Ordering::SeqCst))),
            _ => Notice::None,
        }
    }

    fn waited(&self) -> Duration {
        self.armed.elapsed()
    }
}

/// End a run for a lost device in the fixed order: `report` (the crash report, already
/// written by the caller or written here), then `arm` the watchdog, then `tell` the player
/// (the message box, marked open and closed on the watch), then `stop` (post `AppExit`).
/// When the watchdog cannot be started, `end_now` ends the process right after the player
/// was told, so the run cannot hang with no deadline.
pub fn end_run(
    report: impl FnOnce(),
    arm: impl FnOnce(&'static Watch) -> bool,
    shows_box: bool,
    tell: impl FnOnce(),
    stop: impl FnOnce(),
    end_now: impl FnOnce(),
) {
    report();
    let watch: &'static Watch = Box::leak(Box::new(Watch::new()));
    let armed = arm(watch);
    if shows_box {
        watch.opened();
    }
    tell();
    if shows_box {
        watch.closed();
    }
    if !armed {
        end_now();
    }
    stop();
}

/// Start the watchdog thread on `watch`; `false` when the thread could not be started.
pub fn arm(watch: &'static Watch) -> bool {
    std::thread::Builder::new()
        .name("nvf-lost-exit".into())
        .spawn(move || {
            while !due(watch.waited(), watch.notice()) {
                std::thread::sleep(TICK);
            }
            end_process(&format!(
                "render: the game had not closed {:.1} s after the lost device's crash report; the process is ended now (exit code 1)",
                watch.waited().as_secs_f32()
            ));
        })
        .is_ok()
}

/// The run log's line when the watchdog could not be started.
pub const NO_WATCHDOG: &str = "render: the lost device's exit watchdog could not be started; the process is ended now (exit code 1)";

/// End the process now with exit code 1, after `line` in the run log.
/// The end itself is `crash::end_process` (#8480), the one rule every exit route shares:
/// `TerminateProcess` on Windows, `_exit` on Linux, a running frame capture closed first.
pub fn end_process(line: &str) -> ! {
    crate::crash::write_now("ERROR", "nvforever::lost_exit", line);
    crate::crash::end_process(1, crate::crash::EndBy::Terminate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn without_a_message_box_the_end_comes_after_the_grace() {
        assert!(!due(Duration::ZERO, Notice::None));
        assert!(!due(GRACE - Duration::from_millis(1), Notice::None));
        assert!(due(GRACE, Notice::None));
        assert!(GRACE <= Duration::from_secs(10), "a few seconds (#4926)");
    }

    #[test]
    fn an_open_message_box_holds_the_end_up_to_its_cap() {
        assert!(!due(GRACE * 2, Notice::Open));
        assert!(!due(NOTICE_CAP, Notice::Open));
        assert!(due(NOTICE_CAP + GRACE, Notice::Open));
    }

    #[test]
    fn the_grace_starts_when_the_player_closes_the_box() {
        let at = Duration::from_secs(30);
        assert!(!due(at + GRACE - Duration::from_millis(1), Notice::Closed(at)));
        assert!(due(at + GRACE, Notice::Closed(at)));
        // Closed after the cap: no later than an unanswered box.
        assert!(due(NOTICE_CAP + GRACE, Notice::Closed(NOTICE_CAP * 2)));
    }

    #[test]
    fn the_watch_follows_the_message_box() {
        let w = Watch::new();
        assert_eq!(w.notice(), Notice::None);
        w.opened();
        assert_eq!(w.notice(), Notice::Open);
        w.closed();
        assert!(matches!(w.notice(), Notice::Closed(at) if at < Duration::from_secs(5)));
    }

    fn steps(arm_ok: bool, shows_box: bool) -> Vec<String> {
        let log = RefCell::new(Vec::new());
        let seen = RefCell::new(None::<&'static Watch>);
        end_run(
            || log.borrow_mut().push("report".to_string()),
            |w| {
                *seen.borrow_mut() = Some(w);
                log.borrow_mut().push(format!("arm {:?}", w.notice()));
                arm_ok
            },
            shows_box,
            || log.borrow_mut().push(format!("tell {:?}", seen.borrow().unwrap().notice())),
            || log.borrow_mut().push("stop".to_string()),
            || log.borrow_mut().push("end now".to_string()),
        );
        let after = seen.borrow().unwrap().notice();
        let mut log = log.into_inner();
        log.push(format!("after {}", if matches!(after, Notice::Closed(_)) { "Closed" } else { "None" }));
        log
    }

    #[test]
    fn the_report_comes_first_then_the_watchdog_then_the_message_box() {
        assert_eq!(steps(true, true), ["report", "arm None", "tell Open", "stop", "after Closed"]);
        assert_eq!(steps(true, false), ["report", "arm None", "tell None", "stop", "after None"]);
    }

    #[test]
    fn without_a_watchdog_the_process_ends_once_the_player_was_told() {
        assert_eq!(steps(false, true), ["report", "arm None", "tell Open", "end now", "stop", "after Closed"]);
    }
}
