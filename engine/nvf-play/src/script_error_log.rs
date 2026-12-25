//! What the log says of script errors that repeat (#9619).
//!
//! A script that stops at the same statement on every run fails once a frame, and each
//! failure was a log line. The original stops such a script on every run too, so the
//! error stands; only its repeats are said less often: the 1st, 10th, 100th, 1000th …
//! time, each line with how many went unsaid before it ([`UNSAID`]) [design]. After a
//! travel the counting starts again, so the log still names the places an error happens in
//! (the stress sweep files errors by cell, docs/design/stress-tests.md). The trace, the mod
//! log's counts and the script profiler get every error as before, and the reports' error
//! count (nvforever `reports/anomaly.rs`) reads the unsaid number from the line.

use std::collections::HashMap;

/// What a line that stands for more than one error ends with: `" (and N more since)"`.
pub const UNSAID: (&str, &str) = (" (and ", " more since)");

/// Different errors remembered; past this many a new one is said every time (an error's
/// text can hold a number that changes with every run) [design].
const KEPT: usize = 1024;

#[derive(Default)]
struct Repeats {
    /// How often since the start or the last travel.
    n: u64,
    /// How many of them no line has told of.
    unsaid: u64,
}

/// The errors met so far, by unit and text.
#[derive(Default)]
pub struct ScriptErrorLog(HashMap<(String, String), Repeats>);

impl ScriptErrorLog {
    /// One more `error` of `unit`: the line to log, `None` when it goes unsaid.
    pub fn line(&mut self, unit: &str, error: &str) -> Option<String> {
        let key = (unit.to_string(), error.to_string());
        let line = format!("script error in {unit}: {error}");
        if self.0.len() >= KEPT && !self.0.contains_key(&key) {
            return Some(line);
        }
        let r = self.0.entry(key).or_default();
        r.n += 1;
        if !power_of_ten(r.n) {
            r.unsaid += 1;
            return None;
        }
        Some(match std::mem::take(&mut r.unsaid) {
            0 => line,
            n => format!("{line}{}{n}{}", UNSAID.0, UNSAID.1),
        })
    }

    /// The player is somewhere else: each error's next time is said again.
    pub fn moved(&mut self) {
        self.0.values_mut().for_each(|r| r.n = 0);
    }
}

fn power_of_ten(mut n: u64) -> bool {
    while n > 0 && n.is_multiple_of(10) {
        n /= 10;
    }
    n == 1
}

/// An error's text without its [`UNSAID`] ending, and how many errors the line stands for.
pub fn read_unsaid(error: &str) -> (&str, u32) {
    let told = || {
        let (text, n) = error.strip_suffix(UNSAID.1)?.rsplit_once(UNSAID.0)?;
        Some((text, n.parse::<u32>().ok()?.saturating_add(1)))
    };
    told().unwrap_or((error, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: &str = "Mod.esm|SCPT 0x010025C2";
    const ERROR: &str = "malformed expression: 2 values left on the stack";

    #[test]
    fn a_repeated_error_is_said_at_powers_of_ten_and_no_error_is_lost_count_of() {
        let mut log = ScriptErrorLog::default();
        let lines: Vec<(u32, String)> = (1..=1000).filter_map(|i| log.line(UNIT, ERROR).map(|l| (i, l))).collect();
        assert_eq!(lines.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [1, 10, 100, 1000]);
        assert_eq!(lines[0].1, format!("script error in {UNIT}: {ERROR}"));
        assert_eq!(lines[1].1, format!("script error in {UNIT}: {ERROR} (and 8 more since)"));
        let mut told = 0;
        for (i, l) in &lines {
            let (text, n) = read_unsaid(l);
            assert_eq!(text, lines[0].1);
            told += n;
            assert_eq!(told, *i, "each line brings the count up to date");
        }
    }

    #[test]
    fn another_script_or_another_error_is_said_at_once() {
        let mut log = ScriptErrorLog::default();
        assert!(log.line(UNIT, ERROR).is_some());
        assert!(log.line(UNIT, ERROR).is_none());
        assert!(log.line(UNIT, "nesting deeper than 64").is_some());
        assert!(log.line("Other.esp|SCPT 0x02000001", ERROR).is_some());
    }

    #[test]
    fn after_a_travel_the_next_one_is_said_with_what_went_unsaid() {
        let mut log = ScriptErrorLog::default();
        for _ in 0..5 {
            log.line(UNIT, ERROR);
        }
        log.moved();
        assert_eq!(log.line(UNIT, ERROR), Some(format!("script error in {UNIT}: {ERROR} (and 4 more since)")));
        assert_eq!(log.line(UNIT, ERROR), None);
    }

    #[test]
    fn errors_past_the_ones_kept_are_all_said() {
        let mut log = ScriptErrorLog::default();
        for i in 0..KEPT {
            log.line(UNIT, &format!("error {i}"));
        }
        assert!(log.line(UNIT, "one more").is_some() && log.line(UNIT, "one more").is_some());
        assert_eq!(log.0.len(), KEPT);
        assert!(log.line(UNIT, "error 3").is_none(), "a kept one stays quiet");
    }

    #[test]
    fn other_endings_are_the_errors_own() {
        for e in ["", "GetFoo (and more since)", "x (and lots more since)", "(and 3 more since) x"] {
            assert_eq!(read_unsaid(e), (e, 1));
        }
    }
}
