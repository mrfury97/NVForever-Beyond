//! xNVSE's `RuntimeScriptError` event (docs/spec-notes/ext-events.md §2.2, #9156).
//!
//! [documented: NVSE Event Handling] the event fires when a script raises an extender
//! error and passes the error message and an integer. Every script error NVForever raises
//! is traced as `EventKind::ScriptError` through [`Game::emit`], so that is the one place
//! the event is dispatched from: a handler gets `{string_var sMessage, int iCode}`.
//!
//! [hypothesis] what the integer means is open; NVForever passes 0.
//!
//! [design] an error raised while the event's handlers run (a handler that itself
//! fails, or a script it calls) is traced as any error is, but not dispatched again:
//! a failing handler would otherwise call itself without end.

use crate::Game;
use fnv_script::vm::XVal;

/// The event's lower-case name, as handlers are registered under it.
const EVENT: &str = "runtimescripterror";

/// The integer the event passes after the message [hypothesis: its meaning is open].
const CODE: f64 = 0.0;

impl Game<'_> {
    /// Whether a script error now should reach `RuntimeScriptError` handlers: one waits
    /// for it, and no handler of it is running.
    pub(crate) fn runtime_error_wanted(&self) -> bool {
        !self.runtime_error_dispatching && self.handled(EVENT)
    }

    /// Dispatch `RuntimeScriptError` with `error`; errors raised by its handlers are not
    /// dispatched again.
    pub(crate) fn runtime_script_error(&mut self, error: String) {
        if !self.runtime_error_wanted() {
            return;
        }
        self.runtime_error_dispatching = true;
        self.dispatch_event("RuntimeScriptError", vec![XVal::Str(error), XVal::Num(CODE)], None);
        self.runtime_error_dispatching = false;
    }
}

#[cfg(test)]
#[path = "xnvse_runtime_error_tests.rs"]
mod tests;
