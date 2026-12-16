//! Why a run ended, when nothing in the run saw it end (#2755; docs/design/player-reports.md
//! §3.2). Thirteen 0.7.0 sessions stopped mid-play with no panic, no minidump and no line:
//! a stack overflow (native_crash.rs's filter returns at once for one), a fail-fast or an
//! abort (no handler runs for those), a filter some driver replaced, or the process ended
//! from outside. The process's **exit code** tells these apart, and only another process
//! can read it.
//!
//! So the game starts a second, tiny process at its start: this same executable with
//! [`ARG`], which does nothing but wait for the game's process to end, read its exit code
//! and, when the code is not 0, add one line to the end of that run's log:
//!
//! ```text
//! 20261116-101500  WARN nvforever::exit_watch: run log: the process ended with exit code 0xC00000FD (stack overflow)
//! ```
//!
//! The line travels with the run log (a player's hand-sent file, and the copy sent with a
//! crash report), and the next start repeats it beside its "previous run did not end
//! normally" warning (crash.rs). A clean exit (code 0) writes nothing: the log is not
//! opened again. Windows only: elsewhere a process cannot wait for one that is not its
//! child, and the Linux signal handler already names the signal (native_crash_unix.rs).
//!
//! The watcher opens the game's process by its id a moment after the game started it. Were
//! the game to end and its id be given to another process within that moment, the watcher
//! would report that process instead [our note: not guarded against].
//!
//! While it waits, it also writes a minidump of the game when the game asks for one: a
//! main loop that has drawn no frame for a while (stall_watch.rs) writes `<run log>.hang`
//! holding the dump's path, and the watcher writes the dump from outside the frozen process,
//! which a dump written inside it could deadlock. Its exit line then names the dump too.
//!
//! `NVF_EXIT_WATCH=0` starts no watcher (and no stall watch).

use std::path::Path;

/// The watcher's first argument; then the process id and the run log's path.
pub const ARG: &str = "--watch-exit";

/// What the watcher's line says before the code.
pub const LINE: &str = "run log: the process ended with exit code ";

/// What an exit code means, in a few words. The `0xC…` values are NTSTATUS codes
/// [documented: Microsoft, ntstatus.h / "NTSTATUS Values"]; a process that dies of an
/// unhandled exception exits with the exception's code.
pub fn words(code: u32) -> &'static str {
    match code {
        0 => "a normal exit",
        // [hypothesis] Task Manager's "End task" and most launchers end a process with 1;
        // so does a program's own error exit.
        1 => "an error exit, or the process was ended from outside (Task Manager ends with 1)",
        // [documented: Rust's std, a panic that unwinds out of `main` exits with 101]
        101 => "a Rust panic in the main thread",
        // [observed, 2026-11-27: Ctrl+Break in the game's console] Bevy's Ctrl+C handler
        // closes the game normally and it exits with 130.
        130 => "Ctrl+C or Ctrl+Break, and the game closed normally",
        // ERROR_PROCESS_ABORTED, "The process terminated unexpectedly." [documented:
        // Microsoft, "System Error Codes (1000-1299)"; the same value in windows-sys's
        // WIN32_ERROR constants, made from Microsoft's Win32 metadata]. Who ended it with
        // that code, and why our crash handler wrote nothing, is not known [hypothesis:
        // ended from outside, #5829].
        1067 => "process aborted (Windows 1067)",
        0xC000_0005 => "access violation",
        0xC000_0017 => "no memory",
        0xC000_001D => "illegal instruction",
        0xC000_0094 => "integer division by zero",
        0xC000_00FD => "stack overflow",
        0xC000_0135 => "a DLL was not found",
        0xC000_013A => "ended by Ctrl+C or its console was closed",
        0xC000_0142 => "a DLL failed to start",
        0xC000_0374 => "heap corruption",
        // STATUS_STACK_BUFFER_OVERRUN is what `__fastfail` ends a process with, whatever the
        // reason [documented: Microsoft, "__fastfail"]. Rust's `abort` is a fail-fast on
        // Windows, and Rust aborts when an allocation fails or a panic cannot unwind.
        0xC000_0409 => "fail-fast: an abort (out of memory, a panic that could not unwind) or a failed check in a library or driver",
        0xC000_041D => "an exception in a window callback",
        0xE06D_7363 => "an uncaught C++ exception",
        0x4001_0004 => "ended by a debugger",
        // [hypothesis: #5370; a run whose log stopped for 30 s, then this code. The code
        // Windows ends a program with when the player closes it from the "not responding"
        // prompt, by reports of other programs closed that way.]
        0xCFFF_FFFF => "closed while not responding, it seems (Windows' prompt to close a frozen program)",
        // An exit code is an unsigned 32-bit value: it is what the process passed to
        // ExitProcess or TerminateProcess, or returned from main [documented: Microsoft,
        // "GetExitCodeProcess", "ExitProcess", "TerminateProcess"], so -1 reads back as
        // 0xFFFFFFFF. Which program ended the game with -1 is not known [hypothesis, #5829].
        0xFFFF_FFFF => "exit code -1",
        _ => "not a code we name",
    }
}

/// The watcher's line, without the time stamp.
pub fn line(code: u32) -> String {
    if code < 0x1_0000 {
        format!("{LINE}{code} ({})", words(code))
    } else {
        format!("{LINE}0x{code:08X} ({})", words(code))
    }
}

/// What a run log says of its process's exit: the text after [`LINE`] (the code and its
/// words), `None` when the watcher wrote nothing.
pub fn said(log_text: &str) -> Option<&str> {
    log_text.lines().rev().find_map(|l| l.split_once(LINE)).map(|(_, rest)| rest.trim())
}

/// `main`'s first step: when this process was started as a watcher, watch and say `true`
/// (the caller ends at once: no game starts).
pub fn run_if_watcher() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    let pid = args.next().and_then(|p| p.to_str().and_then(|p| p.parse::<u32>().ok()));
    let log = args.next().map(std::path::PathBuf::from);
    if let (Some(pid), Some(log)) = (pid, log) {
        watch(pid, &log);
    }
    true
}

/// Whether `log` is a run log's name in a folder NVForever may write to (the game started
/// us with its own checked path; this is the watcher's own check of what it was handed).
fn may_write(log: &Path) -> bool {
    let named = log.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("nvforever-") && n.ends_with(".log"));
    named && log.is_file() && fnv_install::guard_write(log, None).is_ok()
}

fn watch(pid: u32, log: &Path) {
    if !may_write(log) {
        return;
    }
    #[cfg(windows)]
    {
        let request = crate::stall_watch::request_path(log);
        let mut dumped: Option<String> = None;
        let code = win::exit_code(pid, || {
            if dumped.is_some() {
                return;
            }
            let Some(dump) = std::fs::read_to_string(&request).ok().map(std::path::PathBuf::from) else { return };
            let _ = std::fs::remove_file(&request);
            if may_dump(log, &dump) && win::dump(pid, &dump) {
                dumped = dump.file_name().map(|n| n.to_string_lossy().into_owned());
            }
        });
        let _ = std::fs::remove_file(&request);
        if let Some(code) = code.filter(|c| *c != 0) {
            append(log, code, dumped.as_deref());
        }
    }
    #[cfg(not(windows))]
    let _ = pid;
}

/// Whether `dump` is a crash dump's name beside the run log (the game named it; this is the
/// watcher's own check of what it was handed, as [`may_write`] is).
#[cfg_attr(not(windows), allow(dead_code))]
fn may_dump(log: &Path, dump: &Path) -> bool {
    let named = dump.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("crash-") && n.ends_with(".dmp") && !n.contains(['/', '\\']));
    named && dump.parent() == log.parent() && !dump.exists()
}

/// Add the line to the end of the run log (its process is gone: nothing else writes there),
/// and the stall's dump when one was written.
#[cfg_attr(not(windows), allow(dead_code))]
fn append(log: &Path, code: u32, dump: Option<&str>) {
    use std::io::Write;
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(log) {
        // A run cut off mid-line: start on a line of our own.
        let _ = writeln!(f, "\n{}  WARN nvforever::exit_watch: {}", crate::crash::stamp(secs), line(code));
        if let Some(d) = dump {
            let _ = writeln!(f, "{}  WARN nvforever::exit_watch: run log: a dump of the game was written while its main loop drew no frames: {d}", crate::crash::stamp(secs));
        }
    }
}

/// Start the watcher for this process and its run log. Failing costs only the line.
pub fn start(log: &Path) {
    if std::env::var("NVF_EXIT_WATCH").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        /// CREATE_NO_WINDOW [documented: Microsoft, "Process Creation Flags"]: no console.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(exe) = std::env::current_exe() else { return };
        let _ = Command::new(exe)
            .arg(ARG)
            .arg(std::process::id().to_string())
            .arg(log)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    let _ = log;
}

#[cfg(windows)]
mod win {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Diagnostics::Debug::{MiniDumpNormal, MiniDumpWriteDump};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, WaitForSingleObject, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_VM_READ,
    };

    /// How often the wait looks for a dump request, in milliseconds.
    const LOOK_MS: u32 = 500;

    /// Wait for process `pid` to end, calling `look` every [`LOOK_MS`] meanwhile; its exit
    /// code. `None` when it cannot be opened.
    pub fn exit_code(pid: u32, mut look: impl FnMut()) -> Option<u32> {
        // SAFETY: plain Win32 calls on a handle opened and closed here.
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            while WaitForSingleObject(h, LOOK_MS) == WAIT_TIMEOUT {
                look();
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code) != 0;
            CloseHandle(h);
            ok.then_some(code)
        }
    }

    /// Write a minidump of process `pid` (thread stacks and modules, as a native crash's,
    /// native_crash.rs) to `path`, from this process. Whether it was written.
    pub fn dump(pid: u32, path: &std::path::Path) -> bool {
        let Ok(file) = std::fs::File::create_new(path) else { return false };
        // SAFETY: plain Win32 calls on a process handle opened and closed here, and a file
        // handle that lives across the call.
        let written = unsafe {
            let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
            if h.is_null() {
                false
            } else {
                let ok = MiniDumpWriteDump(h, pid, file.as_raw_handle(), MiniDumpNormal, std::ptr::null(), std::ptr::null(), std::ptr::null()) != 0;
                CloseHandle(h);
                ok
            }
        };
        if !written {
            drop(file);
            let _ = std::fs::remove_file(path);
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_the_code_and_reads_back() {
        assert_eq!(line(0xC000_00FD), "run log: the process ended with exit code 0xC00000FD (stack overflow)");
        assert!(line(1).starts_with("run log: the process ended with exit code 1 (an error exit"));
        let log = format!("20261116-101500  INFO nvforever: sky\n\n20261116-101501  WARN nvforever::exit_watch: {}\n", line(0xC000_0409));
        assert!(said(&log).is_some_and(|s| s.starts_with("0xC0000409 (fail-fast")));
        assert_eq!(said("20261116-101500  INFO nvforever: sky\n"), None);
        assert_eq!(words(0xDEAD_BEEF), "not a code we name");
        assert!(line(0xCFFF_FFFF).contains("0xCFFFFFFF (closed while not responding"), "#5370");
    }

    /// #5829: the two exits seen with no dump and no line of their own are named.
    #[test]
    fn process_aborted_and_minus_one_are_named() {
        assert_eq!(line(1067), "run log: the process ended with exit code 1067 (process aborted (Windows 1067))");
        assert_eq!(line(0xFFFF_FFFF), "run log: the process ended with exit code 0xFFFFFFFF (exit code -1)");
        assert_eq!(line(-1i32 as u32), line(0xFFFF_FFFF), "-1 as the u32 GetExitCodeProcess gives");
        let log = format!("20261201-182200  INFO nvforever: sky\n\n20261201-182201  WARN nvforever::exit_watch: {}\n", line(1067));
        assert_eq!(said(&log), Some("1067 (process aborted (Windows 1067))"));
    }

    #[test]
    fn a_dump_goes_only_beside_the_run_log_by_a_crash_dump_name() {
        let dir = std::env::temp_dir().join(format!("nvf-exit-watch-dump-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("nvforever-20261116-101500-7.log");
        assert!(may_dump(&log, &dir.join("crash-20261116-101500-7.dmp")));
        assert!(!may_dump(&log, &dir.join("settings.ini")), "not a dump's name");
        assert!(!may_dump(&log, &dir.join("sub").join("crash-1-7.dmp")), "not beside the log");
        std::fs::write(dir.join("crash-old.dmp"), "x").unwrap();
        assert!(!may_dump(&log, &dir.join("crash-old.dmp")), "never over a file that is there");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_run_log_is_written_to() {
        let dir = std::env::temp_dir().join(format!("nvf-exit-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (log, other) = (dir.join("nvforever-20261116-101500-7.log"), dir.join("settings.ini"));
        std::fs::write(&log, "first line, cut of").unwrap();
        std::fs::write(&other, "x").unwrap();
        assert!(may_write(&log) && !may_write(&other) && !may_write(&dir.join("nvforever-none.log")));
        append(&log, 0xC000_0005, Some("crash-1-7.dmp"));
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.starts_with("first line, cut of\n"), "{text}");
        assert!(said(&text).is_some_and(|s| s == "0xC0000005 (access violation)"), "the dump's line does not hide the exit line: {text}");
        assert!(text.trim_end().ends_with("main loop drew no frames: crash-1-7.dmp"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The watcher's wait reads another process's exit code.
    #[cfg(windows)]
    #[test]
    fn another_processs_exit_code_is_read() {
        let mut child = std::process::Command::new("cmd").args(["/c", "exit 7"]).spawn().unwrap();
        assert_eq!(win::exit_code(child.id(), || {}), Some(7));
        let _ = child.wait();
    }
}
