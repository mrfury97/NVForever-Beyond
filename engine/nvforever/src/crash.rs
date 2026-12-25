//! Crash reports and the run log (owner's playtest 2026-10-11: the game crashed outside
//! Crimson Caravan and nothing was kept to tell why).
//!
//! **The run log.** Everything the game logs (the console's lines, without colours) is
//! also written to `<home>\logs\nvforever-<UTC time>-<pid>.log`, NVForever's own home
//! (`fnv_install::EngineHome`: `Documents\My Games\NVForever` or `NVFOREVER_HOME`), never the
//! game's folder nor `Documents\My Games\FalloutNV` (docs/design/install-layout.md;
//! every path is checked by `fnv_install::guard_write`). Lines are written as they come,
//! so the log holds everything up to a crash. The last [`KEEP_LOGS`] run logs are kept.
//! A run that ends normally writes [`CLEAN_EXIT`] as it exits; at the start the
//! newest earlier log is checked, and one without that line and without a crash report
//! is named in the log: the process ended in a way no Rust code saw (an access violation
//! in a driver, a stack overflow, the process killed), and its log shows what it was
//! doing last.
//!
//! **Crash reports.** A panic on any thread writes `<home>\logs\crash-<UTC time>-<pid>.txt`:
//! the thread, the message and where it was raised, the backtrace, the command line,
//! where the camera was (worldspace or interior, cell, position; [`note_place`], kept
//! every frame) and the name of the run log; the panic is logged too, and the console gets
//! the words Rust's default hook prints, redacted (the default hook is not called: it would
//! print the home folder). If several panics share a second and process id, the first
//! report and its optional sidecars keep that name; later panics are still logged.
//!
//! **Structured events** (events_log.rs): the same events at `info` and up, as JSON lines
//! with where and when they happened, in `events-<UTC time>-<pid>.jsonl` beside the run log.
//!
//! **Native crashes** skip Rust's panic hook; on Windows they leave a minidump
//! (native_crash.rs) and a line in the run log, and the run log check above still names them.
//!
//! **A run that just stops** (no panic, no dump: a stack overflow, an abort, the process
//! ended from outside): a watcher process adds the process's exit code to the end of the run
//! log (exit_watch.rs, #2755), and an allocation that fails says so in the log first
//! ([`SaysWhenEmpty`]).
//!
//! **A lost graphics device** (#2934: the driver stopped answering, or the card was
//! reset). wgpu says so once, and Bevy asks the game what to do at the next frame
//! ([`render_error`]); but the frame in flight goes on drawing with the dead device and
//! usually panics first (a buffer made on it "is invalid"), so the run used to end as that
//! panic. Bevy logs the loss the moment wgpu reports it; the console writer notes that
//! line ([`note_device_lost`]), and from then on a panic is the loss's consequence: its
//! crash report says `graphics device lost` (with the panic under it), the player is told
//! the driver stopped ([`DEVICE_LOST_TEXT`]) and the run ends. Without a panic,
//! [`render_error`] writes the same report and says the same. A loss that comes after a GPU
//! allocation failed ([`OOM_LINE`]) is the memory's: the report says `graphics device out
//! of memory`, with the loss under it, and the player is told that instead (#9620).
//!
//! **Privacy.** Players send these files to us, so the player's home folder (which holds
//! their account name: `C:\Users\<name>`) is written as `%USERPROFILE%` (`~` off Windows)
//! in the run log, the console and crash reports ([`redact`]; owner's request 2026-11-06,
//! #1710).

use bevy::log::tracing_subscriber;
use bevy::log::BoxedLayer;
use bevy::prelude::*;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};

use crate::log_queue::Lines;

/// Run logs kept in the logs folder, the newest ones [our choice].
pub const KEEP_LOGS: usize = 10;

/// Logged when a run ends normally.
pub const CLEAN_EXIT: &str = "run log: the game exited normally";
/// Written when the game stops before it starts (a bad argument, data that cannot be read).
const ERROR_EXIT: &str = "run log: the game stopped at the start:";

/// The run log, once opened: its path and its lines, written off the logging thread
/// (log_queue.rs, #5398).
struct RunLog {
    path: PathBuf,
    lines: Lines<File>,
}

/// The console's lines, written off the logging thread as the run log's are.
static CONSOLE: LazyLock<Lines<std::io::Stderr>> = LazyLock::new(|| Lines::new(std::io::stderr(), "nvf-console-log"));

/// Everything logged so far written out to the run log and the console, here and now: before
/// the process ends (`main`'s end, a handoff's `exit`), whose threads end with it.
pub fn flush_logs() {
    if let Some(log) = RUN_LOG.get() {
        log.lines.drain();
    }
    CONSOLE.drain();
}

static RUN_LOG: OnceLock<RunLog> = OnceLock::new();
/// Where crash reports go.
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
/// The command line, for crash reports.
static COMMAND: OnceLock<String> = OnceLock::new();
/// Where the camera is (updated every frame by [`note_place`]).
static PLACE: Mutex<String> = Mutex::new(String::new());

/// The folders that carry the player's account name, from the home folder: the home
/// folder itself, and with `mounts` (off Windows) where the desktop mounts removable
/// drives under that name, `/run/media/<user>` and `/media/<user>` (a game on such a
/// drive names the player in every path). The one list behind [`redact`], the reports'
/// redaction and the signal handler's (`native_crash_unix`), so the three hide the same
/// (#3152). Empty for a home that is a root or a drive (`/`, `C:`): it would hide every
/// path. The user name is the home folder's last part.
pub(crate) fn name_folders(home: &str, mounts: bool) -> Vec<String> {
    let home = home.trim_end_matches(['\\', '/']);
    if home.len() <= 3 {
        return Vec::new();
    }
    let mut v = vec![home.to_string()];
    let user = home.rsplit('/').next().unwrap_or("");
    if mounts && !user.is_empty() {
        v.push(format!("/run/media/{user}"));
        v.push(format!("/media/{user}"));
    }
    v
}

/// [`name_folders`] of this run's home (`USERPROFILE` on Windows, `HOME` elsewhere) and
/// what they are written as in logs. Read once.
fn hidden_folders() -> &'static (Vec<String>, &'static str) {
    static HIDDEN: OnceLock<(Vec<String>, &'static str)> = OnceLock::new();
    HIDDEN.get_or_init(|| {
        let (var, shown) = if cfg!(windows) { ("USERPROFILE", "%USERPROFILE%") } else { ("HOME", "~") };
        (std::env::var(var).map(|home| name_folders(&home, !cfg!(windows))).unwrap_or_default(), shown)
    })
}

/// `text` with the player's home folder replaced (see the module's Privacy note), and off
/// Windows the removable-drive mounts under the player's name.
pub fn redact(text: &str) -> std::borrow::Cow<'_, str> {
    let (folders, shown) = hidden_folders();
    redact_folders(text, folders, shown)
}

fn redact_folders<'a>(text: &'a str, folders: &[String], shown: &str) -> std::borrow::Cow<'a, str> {
    let mut out = std::borrow::Cow::Borrowed(text);
    for folder in folders {
        if let std::borrow::Cow::Owned(changed) = redact_folder(&out, folder, shown) {
            out = std::borrow::Cow::Owned(changed);
        }
    }
    out
}

/// `text` with every `folder` in it written as `shown`: letters in any case (Windows paths
/// are not case sensitive) and `\` and `/` alike, a run of them counting as one separator
/// (a path printed with `{:?}` doubles its backslashes: `C:\\Users\\Alex`); only where the
/// folder name ends (at a separator or a non-name character), so `C:\Users\Al` leaves
/// `C:\Users\Alex` alone.
pub(crate) fn redact_folder<'a>(text: &'a str, folder: &str, shown: &str) -> std::borrow::Cow<'a, str> {
    let sep = |c: u8| matches!(c, b'\\' | b'/');
    let (t, f) = (text.as_bytes(), folder.as_bytes());
    if f.is_empty() || (f.iter().any(|&c| sep(c)) && !t.iter().any(|&c| sep(c))) {
        return std::borrow::Cow::Borrowed(text);
    }
    // Where a match of `folder` that starts at `i` ends in `text`, if there is one.
    let match_at = |i: usize| -> Option<usize> {
        let (mut ti, mut fi) = (i, 0);
        while fi < f.len() {
            if sep(f[fi]) {
                if !t.get(ti).is_some_and(|&c| sep(c)) {
                    return None;
                }
                while fi < f.len() && sep(f[fi]) {
                    fi += 1;
                }
                while ti < t.len() && sep(t[ti]) {
                    ti += 1;
                }
            } else {
                if !t.get(ti).is_some_and(|c| c.eq_ignore_ascii_case(&f[fi])) {
                    return None;
                }
                ti += 1;
                fi += 1;
            }
        }
        Some(ti)
    };
    let mut out: Option<String> = None;
    let (mut i, mut copied) = (0, 0);
    while i < t.len() {
        let found = match_at(i).filter(|&end| {
            let ends = t.get(end).is_none_or(|&c| !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-') || c >= 0x80));
            ends && text.is_char_boundary(i) && text.is_char_boundary(end)
        });
        match found {
            Some(end) => {
                let o = out.get_or_insert_with(|| String::with_capacity(text.len()));
                o.push_str(&text[copied..i]);
                o.push_str(shown);
                i = end;
                copied = i;
            }
            None => i += 1,
        }
    }
    match out {
        Some(mut o) => {
            o.push_str(&text[copied..]);
            std::borrow::Cow::Owned(o)
        }
        None => std::borrow::Cow::Borrowed(text),
    }
}

/// The logs folder in NVForever's home, created; `None` (with the reason) when there is
/// no home or it may not be written there.
pub(crate) fn logs_dir(data: &Path) -> Result<PathBuf, String> {
    let root = fnv_install::EngineHome::default_root().ok_or("no NVForever home folder (set NVFOREVER_HOME)")?;
    let dir = fnv_install::EngineHome::new(root).logs();
    let game = fnv_install::GameInstall::open(data).ok();
    fnv_install::guard_write(&dir, game.as_ref()).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian (H. Hinnant's
/// `civil_from_days`).
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// A UTC time stamp for file names, `YYYYMMDD-HHMMSS`.
pub(crate) fn stamp(unix_secs: u64) -> String {
    let (days, secs) = ((unix_secs / 86_400) as i64, unix_secs % 86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Crash reports kept in the logs folder, the newest ones [our choice].
pub const KEEP_REPORTS: usize = 20;

/// The files named `<prefix>…<ext>` to delete so that `keep` remain, given the names in
/// the folder: they sort by their time stamp, oldest first.
pub(crate) fn old_files(names: &[String], prefix: &str, ext: &str, keep: usize) -> Vec<String> {
    let mut logs: Vec<&String> = names.iter().filter(|n| n.starts_with(prefix) && n.ends_with(ext)).collect();
    logs.sort();
    let n = logs.len().saturating_sub(keep);
    logs.into_iter().take(n).cloned().collect()
}

/// Why the run with process id `pid` stopped at the start, from its run log beside this
/// run's (handoff.rs: a new run that ended before it was ready).
#[cfg(not(target_os = "android"))]
pub fn stopped_at_start(pid: u32) -> Option<String> {
    let dir = LOG_DIR.get()?;
    let tail = format!("-{pid}.log");
    let log = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("nvforever-") && n.ends_with(&tail))
    })?;
    stop_reason(&std::fs::read_to_string(log).ok()?)
}

#[cfg(any(not(target_os = "android"), test))]
fn stop_reason(text: &str) -> Option<String> {
    text.lines().find_map(|l| l.strip_prefix(ERROR_EXIT)).map(|r| r.trim().to_string())
}

/// Whether a run log's text shows a run that did not end normally.
fn ended_abnormally(text: &str) -> bool {
    !text.contains(CLEAN_EXIT) && !text.contains(ERROR_EXIT) && !text.contains("crash report written to")
}

/// Open the run log and set the panic hook. Call first thing in `main`; afterwards the
/// log plugin takes [`file_layer`]. Failing to open the log only costs the file.
/// `previous_running`: the run before this one is still going (it handed a load over to
/// this one, handoff.rs), so its unfinished log is no sign of a crash.
pub fn install(data: &Path, previous_running: bool) {
    let _ = COMMAND.set(std::env::args().collect::<Vec<_>>().join(" "));
    let dir = match logs_dir(data) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("run log: not written ({})", redact(&e));
            set_hook();
            return;
        }
    };
    let _ = LOG_DIR.set(dir.clone());
    // The newest earlier run log, before this one is opened and old ones go.
    let mut names: Vec<String> = std::fs::read_dir(&dir).map(|r| r.flatten().filter_map(|e| e.file_name().into_string().ok()).collect()).unwrap_or_default();
    names.sort();
    let previous = names.iter().rev().find(|n| n.starts_with("nvforever-") && n.ends_with(".log")).map(|n| dir.join(n));
    let run_stamp = stamp(now_secs());
    let path = dir.join(format!("nvforever-{run_stamp}-{}.log", std::process::id()));
    names.push(path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string());
    for old in old_files(&names, "nvforever-", ".log", KEEP_LOGS)
        .into_iter()
        .chain(old_files(&names, "crash-", ".txt", KEEP_REPORTS))
        .chain(old_files(&names, "recorder-", ".jsonl", KEEP_REPORTS))
        .chain(old_files(&names, "snapshot-", ".json", KEEP_REPORTS))
        // The events file of this run is made after this: one fewer old one kept.
        .chain(old_files(&names, "events-", ".jsonl", KEEP_LOGS - 1))
        .chain(old_files(&names, "crash-", ".dmp", crate::native_crash::KEEP_DUMPS))
    {
        let _ = std::fs::remove_file(dir.join(old));
    }
    match File::create(&path) {
        Ok(f) => {
            let _ = RUN_LOG.set(RunLog { path: path.clone(), lines: Lines::new(f, "nvf-run-log") });
            // How this process ends, when nothing in it sees that (exit_watch.rs), and
            // when something outside ends it (run_end.rs).
            crate::exit_watch::start(&path);
            crate::run_end::install();
        }
        Err(e) => eprintln!("run log: {}: {e}", redact(&path.display().to_string())),
    }
    // A native crash on Linux, where no dump can be written (#2167): a line in the same
    // log. The signal handler is armed from `.init_array` (native_crash_unix.rs, before
    // Rust's std takes SIGSEGV for its own stack-overflow check); this opens the log and
    // the buffers it writes into.
    #[cfg(target_os = "linux")]
    crate::native_crash_unix::install();
    set_hook();
    test_panic();
    crate::native_crash::install(&dir, &run_stamp);
    // A main loop that stops drawing frames (#5370): logged, and dumped by the exit watcher.
    if let Some(dump) = crate::native_crash::dump_path().filter(|_| path.is_file()) {
        crate::stall_watch::install(&path, dump);
    }
    crate::events_log::install(&dir, &run_stamp);
    // Said once the log plugin is up (`report_start`).
    let unclean = previous.filter(|_| !previous_running).and_then(|p| {
        let text = std::fs::read_to_string(&p).ok().filter(|t| ended_abnormally(t))?;
        let exit = crate::exit_watch::said(&text).map(str::to_string);
        let _ = OUTSIDE.set(crate::run_end::said(&text).map(str::to_string));
        let _ = OVERLAY.set(overlay_said(&text).map(str::to_string));
        Some((p, exit))
    });
    let _ = UNCLEAN.set(unclean);
}

/// The run before this one, when it did not end normally: its log, and what the log says
/// of its process's exit code (exit_watch.rs).
static UNCLEAN: OnceLock<Option<(PathBuf, Option<String>)>> = OnceLock::new();
/// What the run before this one says ended it from outside (run_end.rs), when it did not
/// end normally.
static OUTSIDE: OnceLock<Option<String>> = OnceLock::new();
/// The overlay the run before this one crashed inside ([`OVERLAY_CRASH`]), when it did.
static OVERLAY: OnceLock<Option<String>> = OnceLock::new();

/// What a run log's overlay line says (the overlay and the advice), when it has one.
fn overlay_said(text: &str) -> Option<&str> {
    text.lines().find_map(|l| l.split_once(OVERLAY_CRASH)).map(|(_, said)| said.trim())
}

/// Lines an allocation failure may write (a loop of failing allocations must not fill the log).
const ALLOC_FAIL_LINES: u32 = 4;
/// Allocations that failed in this run.
static ALLOC_FAILS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The allocator behind [`SaysWhenEmpty`]: the system's (`std::alloc::System`), unless the
/// build turns on the opt-in feature `mimalloc` (desktop only, #5244). The maintainer kept
/// the system allocator as the default (2026-12-06, #5286): mimalloc was faster but held
/// about 1 GB more committed memory for the whole run.
#[cfg(not(all(feature = "mimalloc", not(target_os = "android"))))]
static BACKING_ALLOCATOR: std::alloc::System = std::alloc::System;

#[cfg(all(feature = "mimalloc", not(target_os = "android")))]
static BACKING_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// With the feature `mimalloc`: mimalloc gives freed memory back to the system at once
/// instead of after its default delay (purge delay 0; mimalloc v3's default is 1000 ms, v2's
/// 10 ms, per the `mi_option_purge_delay` line of `c_src/mimalloc/v3/src/options.c` in
/// `libmimalloc-sys` 0.1.49). Call it first thing in `run`, before other threads start
/// (mimalloc's option setter is not thread safe).
///
/// Why, measured in NVForever (#5286, 2026-12-02; Windows 11, Goodsprings at noon,
/// 1920 × 1080, not the original game): with the delay at 0 the steady working set was about
/// 0.3 GB lower (3.48 GB against 3.73–3.78 GB), and the frame time kept mimalloc's gain
/// (10.46 ms against 10.67 ms at the default delay, 11.05 ms with the system allocator).
/// Committed memory did not drop (steady private bytes 5.61 GB against 5.50–5.60 GB).
/// The same as the environment variable `MIMALLOC_PURGE_DELAY=0` of those runs. mimalloc
/// reads that variable when the process loads, before `run`; the value set here replaces it.
#[cfg(all(feature = "mimalloc", not(target_os = "android")))]
pub fn tune_allocator() {
    // `mi_option_purge_delay` in `mi_option_e` of `c_src/mimalloc/v3/include/mimalloc.h`
    // (the 16th entry, so 15; v2's header has it at the same place). `libmimalloc-sys`
    // exposes `mi_option_set` only under its `extended` feature and this option as no
    // constant at all, so the one function is declared here; the library is linked anyway.
    const MI_OPTION_PURGE_DELAY: std::ffi::c_int = 15;
    extern "C" {
        fn mi_option_set(option: std::ffi::c_int, value: std::ffi::c_long);
    }
    // SAFETY: a plain setter of mimalloc's (`void mi_option_set(mi_option_t, long)`), called
    // before any other thread of ours runs.
    unsafe { mi_option_set(MI_OPTION_PURGE_DELAY, 0) };
}

/// Without the feature `mimalloc`: nothing to tune.
#[cfg(not(all(feature = "mimalloc", not(target_os = "android"))))]
pub fn tune_allocator() {}

/// Global allocator wrapper that logs to the run log when an allocation fails (#2755), backed
/// by [`BACKING_ALLOCATOR`] (the system's, or mimalloc under the feature `mimalloc`, #5244).
/// Rust aborts when an allocation fails and its caller cannot go on: on Windows that is a
/// fail-fast, which no exception filter sees (native_crash.rs), so the run log just stopped.
/// Rust's own "memory allocation of N bytes failed" goes to the console only.
pub struct SaysWhenEmpty;

// SAFETY: every call goes to `BACKING_ALLOCATOR` unchanged; a null answer is only noted.
unsafe impl std::alloc::GlobalAlloc for SaysWhenEmpty {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: the caller's contract is `BACKING_ALLOCATOR`'s.
        let p = unsafe { BACKING_ALLOCATOR.alloc(layout) };
        if p.is_null() {
            alloc_failed(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: the caller's contract is `BACKING_ALLOCATOR`'s.
        unsafe { BACKING_ALLOCATOR.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: the caller's contract is `BACKING_ALLOCATOR`'s.
        let p = unsafe { BACKING_ALLOCATOR.alloc_zeroed(layout) };
        if p.is_null() {
            alloc_failed(layout.size());
        }
        p
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller's contract is `BACKING_ALLOCATOR`'s.
        let p = unsafe { BACKING_ALLOCATOR.realloc(ptr, layout, new_size) };
        if p.is_null() {
            alloc_failed(new_size);
        }
        p
    }
}

/// An allocation of `size` bytes failed: a line in the run log, written straight to the
/// file. Nothing here allocates (there is no memory), and the log's lock is never waited on
/// (the failing allocation can be the log's own). Lines still queued for the writer thread
/// (log_queue.rs) are left to it: writing them would allocate, so they may follow this one.
fn alloc_failed(size: usize) {
    if ALLOC_FAILS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= ALLOC_FAIL_LINES {
        return;
    }
    let Some(log) = RUN_LOG.get() else { return };
    let _ = log.lines.try_out_only(|f| {
        let t = now_secs();
        let (y, m, d) = civil_from_days((t / 86_400) as i64);
        let s = t % 86_400;
        let _ = writeln!(
            f,
            "{y:04}{m:02}{d:02}-{:02}{:02}{:02} ERROR nvforever::crash: out of memory: an allocation of {size} bytes failed (the process aborts when its caller cannot go on without it); {}",
            s / 3600,
            s / 60 % 60,
            s % 60,
            // Read and written without allocating (#5687).
            nvf_play::mem_status::MemNow::read()
        );
        let _ = f.flush();
    });
}

/// A line in the run log at once, written straight to the file and flushed, from any
/// thread, and to the console: for a run that is about to be ended (run_end.rs, lost_exit.rs). The log's lock is waited on
/// for at most 200 ms (Windows gives a closing console about 5 s).
pub(crate) fn write_now(level: &str, target: &str, text: &str) {
    let line = format!("{}  {level} {target}: {text}", stamp(now_secs()));
    if let Some(log) = RUN_LOG.get() {
        for _ in 0..40 {
            let written = log.lines.try_with_out(|f| {
                let _ = writeln!(f, "{line}");
                let _ = f.flush();
            });
            if written.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    // And the console, as the log's other lines (a closed console only fails the write).
    if CONSOLE.try_with_out(|e| writeln!(e, "{line}")).is_none() {
        let _ = writeln!(std::io::stderr(), "{line}");
    }
}

/// The words Bevy logs when wgpu reports the device lost, before the reason and wgpu's
/// text [observed: bevy_render 0.19.1 `error_handler.rs`, `Caught DeviceLost error:
/// {reason:?} {str}`; the player report of #2934].
const LOST_LINE: &str = "Caught DeviceLost error:";

/// What Bevy logs when a GPU allocation fails [observed: bevy_render 0.19.1
/// `error_handler.rs`, `Caught rendering error: {e}`; wgpu 30 `api/device.rs` writes the
/// error as `Out of Memory`; the crash log of #9620].
const OOM_LINE: &str = "Caught rendering error: Out of Memory";

/// A crash report's message when the first GPU error was a failed allocation.
const OOM_MESSAGE: &str = "graphics device out of memory";

/// A GPU allocation failed before any loss of the device.
static OOM_FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the player is told when the graphics device is lost (#2934), as for running out
/// of GPU memory (#2754).
pub const DEVICE_LOST_TEXT: &str = "The graphics driver stopped responding, so NVForever has to close. Update the graphics driver; if it happens again, lower the graphics settings (resolution, shadows, draw distances) and close other programs that use the graphics card.";

/// The lost device's reason and text, once Bevy has logged it.
static DEVICE_LOST: Mutex<Option<String>> = Mutex::new(None);
/// One owner for the loss notification, including a racing panic or Android GPU OOM.
static LOST_ENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The reason and text of a lost device in a log line, when the line is Bevy's.
fn lost_in_line(line: &str) -> Option<&str> {
    line.split_once(LOST_LINE).map(|(_, rest)| rest.trim())
}

/// Note a lost device, or a GPU allocation that failed before it, from a log line (the
/// console writer sees every line).
fn note_device_lost(line: &str) {
    if line.contains(OOM_LINE) && DEVICE_LOST.try_lock().is_ok_and(|l| l.is_none()) {
        OOM_FIRST.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    if let Some(what) = lost_in_line(line) {
        // Never waits: a line logged while the lock is held is not the first.
        if let Ok(mut lost) = DEVICE_LOST.try_lock() {
            if lost.is_none() {
                // The bounce light's room with work on the queue is marked for the next start (#7974).
                crate::rtgi_volume::entry::lost::device_lost();
            }
            lost.get_or_insert_with(|| if what.is_empty() { "no reason given".to_string() } else { what.to_string() });
        }
    }
}

/// The lost device's reason and text, when the device is lost.
pub fn device_lost() -> Option<String> {
    DEVICE_LOST.try_lock().ok().and_then(|l| l.clone())
}

/// A crash report's message for a lost device: the same words whatever panic followed, so
/// the reports group under the loss. After a failed GPU allocation (`oom`) the loss is its
/// consequence, and the report is the memory's (#9620).
fn lost_message(what: &str, oom: bool) -> String {
    if oom { OOM_MESSAGE.to_string() } else { format!("graphics device lost: {what}") }
}

/// Whether the lost device's first error was a failed allocation ([`OOM_FIRST`]).
fn oom_first() -> bool {
    OOM_FIRST.load(std::sync::atomic::Ordering::SeqCst)
}

/// What the player is told of a lost device, by its first error.
fn lost_text(oom: bool) -> &'static str {
    if oom { GPU_MEMORY_TEXT } else { DEVICE_LOST_TEXT }
}

/// The part of a report's detail that keeps the loss under the memory's message.
fn lost_detail(what: &str, oom: bool, detail: &str) -> String {
    if oom { format!("a GPU allocation failed, then the device was lost: {what}\n{detail}") } else { detail.to_string() }
}

/// [`lost_message`] as the report gives it: with the words of a known crash that was possible as the
/// device was lost (mesh_blend_rule.rs, #8607), so that those losses are grouped apart from the rest
/// (the message is what a crash's signature is made of, player-reports.md §3.2).
fn lost_report_message(what: &str, oom: bool) -> String {
    with_known_crash(lost_message(what, oom), crate::mesh_blend_rule::loss_note())
}

fn with_known_crash(message: String, note: Option<&str>) -> String {
    match note {
        Some(note) => format!("{message}; {note}"),
        None => message,
    }
}

/// A crash report's backtrace part for a lost device: the panic that followed, then its
/// backtrace.
fn lost_backtrace(thread: &str, location: &str, message: &str, backtrace: &str) -> String {
    format!("the panic that followed the loss, on thread '{thread}' at {location}:\n{message}\n\n{backtrace}")
}

/// The flight recorder's last 60 s and the world snapshot beside a crash report, when
/// reports are on (reports/anomaly.rs, reports/snapshot.rs).
fn write_sidecars(dir: &Path, when: &str) {
    if crate::reports::active().is_some() {
        let rec = crate::reports::anomaly::dump_recorder(&dir.join(format!("recorder-{when}-{}.jsonl", std::process::id())));
        let snap = crate::reports::snapshot::dump(&dir.join(format!("snapshot-{when}-{}.json", std::process::id())));
        match (rec.is_ok(), snap.is_ok()) {
            (true, true) => info!("reports: the flight recorder and world snapshot written beside the crash report"),
            (true, false) => info!("reports: the flight recorder written beside the crash report (no world snapshot yet)"),
            (false, true) => info!("reports: the world snapshot written beside the crash report (no flight recorder)"),
            (false, false) => {}
        }
    }
}

/// Test aid `NVF_PLAY_TEST_DEVICE_LOST=<seconds>`: the graphics device is destroyed that
/// long after the start, so what the game does about a lost device can be checked. The
/// frames after it fail as they do after a real loss (the same panic as the player report
/// of #2934) [observed, this aid, GTX 1050]; wgpu 30 does not call the loss callback for a
/// device destroyed this way, so the aid logs the loss in Bevy's words itself.
pub fn test_device_lost(time: Res<Time>, device: Option<Res<bevy::render::renderer::RenderDevice>>, mut at: Local<Option<Option<f32>>>) {
    let wanted = *at.get_or_insert_with(|| std::env::var("NVF_PLAY_TEST_DEVICE_LOST").ok().and_then(|v| v.trim().parse::<f32>().ok()));
    let (Some(secs), Some(device)) = (wanted, device) else { return };
    if time.elapsed_secs() >= secs {
        *at = Some(None);
        warn!("test aid: destroying the graphics device (NVF_PLAY_TEST_DEVICE_LOST)");
        error!("{LOST_LINE} Destroyed by the test aid NVF_PLAY_TEST_DEVICE_LOST");
        device.wgpu_device().destroy();
    }
}

/// Test aid `NVF_PLAY_TEST_PANIC=<seconds>`: a thread of its own ("nvf-test-panic")
/// panics that long after the first frame (when the camera's place is known), so the
/// crash report can be checked; the game goes on (a panic on a thread of its own does
/// not stop it).
fn test_panic() {
    let Some(secs) = std::env::var("NVF_PLAY_TEST_PANIC").ok().and_then(|v| v.trim().parse::<f32>().ok()) else { return };
    let _ = std::thread::Builder::new().name("nvf-test-panic".into()).spawn(move || {
        while PLACE.lock().map(|p| p.is_empty()).unwrap_or(true) {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        std::thread::sleep(std::time::Duration::from_secs_f32(secs.max(0.0)));
        panic!("test panic (NVF_PLAY_TEST_PANIC)");
    });
}

/// The log plugin's extra layers: the same lines as the console, into the run log, and
/// the span profile when it is asked for (profile.rs, `NVF_PLAY_TEST_PROFILE`).
pub fn file_layer(_app: &mut App) -> Option<BoxedLayer> {
    let file = RUN_LOG.get().map(|log| {
        let writer = move || RunLogWriter(log);
        Box::new(tracing_subscriber::fmt::layer().with_ansi(false).with_writer(writer)) as BoxedLayer
    });
    let layers: Vec<BoxedLayer> = file.into_iter().chain(crate::events_log::layer()).chain(crate::profile::layer()).chain(crate::reports::warnings_layer()).collect();
    (!layers.is_empty()).then(|| Box::new(layers) as BoxedLayer)
}

/// The console's lines (the log plugin's own layer, the same but for the home folder,
/// [`redact`]).
pub fn console_layer(_app: &mut App) -> Option<bevy::log::BoxedFmtLayer> {
    Some(Box::new(tracing_subscriber::fmt::Layer::default().with_writer(|| ConsoleWriter)))
}

/// A line to the console, redacted (this crate's `eprintln!`, main.rs).
pub fn eprint_line(args: std::fmt::Arguments<'_>) {
    let text = redact(&args.to_string()).into_owned();
    let _ = CONSOLE.with_out(|e| writeln!(e, "{text}"));
}

/// One write to the console (the layer writes each line whole): queued, and redacted by the
/// console's writer thread (log_queue.rs). A lost device is noted here, at once.
struct ConsoleWriter;

impl Write for ConsoleWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        note_device_lost(&String::from_utf8_lossy(buf));
        CONSOLE.push(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        // The writer thread flushes each batch; waiting for it here would put the write
        // back on the logging thread.
        Ok(())
    }
}

/// One write to the run log (the layer makes one per line): folded, queued, and redacted by
/// the run log's writer thread (log_queue.rs).
struct RunLogWriter(&'static RunLog);

/// The run log's repeat folding (player-reports.md §4.1: a spammed line folded so it cannot
/// push the useful lines out).
static LAST_LINE: Mutex<Folding> = Mutex::new(Folding::new());

/// A log line's text without its leading time stamp (`2026-11-10T23:44:31.588916Z  INFO …`).
fn without_stamp(line: &str) -> &str {
    match line.split_once(' ') {
        Some((first, rest)) if first.len() > 10 && first.as_bytes()[0].is_ascii_digit() && first.contains('T') => rest.trim_start(),
        _ => line,
    }
}

/// The longest cycle of lines folded: a script or an AI package that logs a few lines
/// every frame in turn (three PlayGroup lines, two patrol points; #6055).
const FOLD_CYCLE: usize = 8;

/// The repeat folding's state: the last lines written (without their stamps) and, while a
/// cycle of them is coming again, its length, where in it the next line should be and how
/// many lines were held back.
struct Folding {
    recent: std::collections::VecDeque<String>,
    period: usize,
    pos: usize,
    held: u64,
}

impl Folding {
    const fn new() -> Self {
        Folding { recent: std::collections::VecDeque::new(), period: 0, pos: 0, held: 0 }
    }

    /// The cycle's line that comes `i` places into it (0 = its first).
    fn cycle_line(&self, i: usize) -> &str {
        &self.recent[self.recent.len() - self.period + i]
    }

    /// The note for the lines held back, ending the cycle; nothing when none were.
    fn note(&mut self) -> Option<String> {
        let (p, held) = (self.period as u64, self.held);
        self.period = 0;
        self.pos = 0;
        self.held = 0;
        if held == 0 {
            return None;
        }
        let times = |n: u64| if n == 1 { "" } else { "s" };
        Some(match (p, held / p.max(1), held % p.max(1)) {
            (1, n, _) => format!("… the line above repeated {n} more time{}", times(n)),
            (_, 0, rest) => format!("… the first {rest} of the {p} lines above came once more"),
            (_, n, 0) => format!("… the {p} lines above repeated {n} more time{}", times(n)),
            (_, n, rest) => format!("… the {p} lines above repeated {n} more time{}, then the first {rest} of them once more", times(n)),
        })
    }

    /// The shortest cycle that `body` would go on: one line again, or `p` lines that came
    /// twice running and whose first is `body`.
    fn cycle_of(&self, body: &str) -> Option<usize> {
        let n = self.recent.len();
        (1..=FOLD_CYCLE).find(|&p| {
            if p == 1 {
                return self.recent.back().is_some_and(|l| l == body);
            }
            n >= 2 * p && self.recent[n - p] == body && (0..p).all(|i| self.recent[n - 2 * p + i] == self.recent[n - p + i])
        })
    }

    /// What to write for `line`: nothing (a repeat, held back), or the line, after a note
    /// of what was held back before it.
    fn fold<'a>(&mut self, line: &'a str) -> Option<std::borrow::Cow<'a, str>> {
        let body = without_stamp(line);
        let blank = body.trim().is_empty();
        if !blank && self.period > 0 && self.cycle_line(self.pos) == body {
            self.pos = (self.pos + 1) % self.period;
            self.held += 1;
            return None;
        }
        let note = self.note();
        if !blank {
            if let Some(p) = self.cycle_of(body) {
                self.period = p;
                self.pos = 1 % p;
                self.held = 1;
                return note.map(|n| std::borrow::Cow::Owned(format!("{n}\n")));
            }
        }
        self.recent.push_back(body.to_string());
        if self.recent.len() > 2 * FOLD_CYCLE {
            self.recent.pop_front();
        }
        Some(match note {
            Some(n) => std::borrow::Cow::Owned(format!("{n}\n{line}")),
            None => std::borrow::Cow::Borrowed(line),
        })
    }
}

impl Write for RunLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        // Held while queueing, so lines are queued in the order they were folded. A panic
        // while the lock was held must not stop the log.
        let mut last = LAST_LINE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(out) = last.fold(&text) {
            self.0.lines.push(out.as_bytes());
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        // As the console's: the writer thread flushes each batch.
        Ok(())
    }
}

/// An overlay another program puts into the game's process: a DLL injected to draw over or
/// change the picture.
#[derive(Debug, PartialEq, Eq)]
pub struct Overlay {
    /// Its module's file name, lower case.
    pub module: &'static str,
    /// What the log calls it.
    pub name: &'static str,
    /// What the player can do about it, a sentence without its full stop.
    pub advice: &'static str,
}

/// The overlays known by their module (#4958). A crash inside one is that program's code; the
/// player is told which and what to do. The run log also names each once it is loaded
/// (foreign_modules.rs, #9767).
///
/// - `rtsshooks64.dll`: RivaTuner Statistics Server's hook [documented: the module is RTSS's
///   own, shipped with it and MSI Afterburner; observed in a player's crash, #4958].
/// - `reshade64.dll`: ReShade, which hooks the graphics API [observed in a player's crash,
///   #9767]. NVForever does not support it.
const KNOWN_OVERLAYS: &[Overlay] = &[
    Overlay {
        module: "rtsshooks64.dll",
        name: "RivaTuner Statistics Server (RTSS, which comes with MSI Afterburner)",
        advice: "If it happens again, turn that overlay off or exclude nvforever.exe from it",
    },
    Overlay {
        module: "reshade64.dll",
        name: "ReShade",
        advice: "NVForever does not support ReShade: remove it from nvforever.exe with ReShade's own setup program",
    },
];

/// The start of the line naming an overlay a native crash was in; the next run repeats it, and
/// the launcher tells the player what follows it (`crates/nvf-launcher/src/watch.rs`
/// `OVERLAY_MARKER`, #9767).
const OVERLAY_CRASH: &str = "native crash inside an overlay another program puts into the game: ";

/// The known overlay whose module is at `path` (a file name or a whole path).
pub fn overlay_of(path: &str) -> Option<&'static Overlay> {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    KNOWN_OVERLAYS.iter().find(|o| name.eq_ignore_ascii_case(o.module))
}

/// Where a native crash's code was: its address, the module's file name and the offset in it.
pub struct FaultAt<'a> {
    pub address: usize,
    pub module: &'a str,
    pub offset: usize,
}

/// The crashing thread's stack, as the crash handler unwound it (native_crash.rs, #6058):
/// whether any frame was in NVForever's own program, and the modules its frames were in,
/// file names only, in the order met from the fault outwards.
pub struct ThreadFrames<'a> {
    pub ours: bool,
    pub modules: &'a [String],
}

/// The start of the line saying the crashing thread ran no NVForever code (#6058).
pub const FOREIGN_THREAD: &str = "native crash on a thread that ran no NVForever code: ";

/// Modules named in that line at most [design].
const THREAD_MODULES_AT_MOST: usize = 8;

/// The graphics drivers' user-mode modules, lower case: a driver's worker thread runs no
/// NVForever code by design (#9503) [documented: `nvoglv64.dll` is NVIDIA's Vulkan driver
/// (#5441, #5855); hypothesis: `nvgpucomp64.dll` NVIDIA's shader compiler, `amdvlk64.dll`
/// AMD's and `igvk64.dll` Intel's Vulkan drivers].
const GPU_DRIVER_MODULES: &[&str] = &["nvoglv64.dll", "nvgpucomp64.dll", "amdvlk64.dll", "igvk64.dll"];

/// Windows' own modules that every thread's stack ends in, lower case [design].
const WINDOWS_MODULES: &[&str] = &["kernel32.dll", "kernelbase.dll", "ntdll.dll", "ucrtbase.dll"];

/// The end of the line for a crash on the graphics driver's own thread (#9503).
const DRIVER_THREAD: &str = "It crashed in the graphics driver: update the graphics driver; if it happens again, lower the graphics settings (resolution, shadows, draw distances)";

/// The run log's lines for a native crash: the exception, the dump and where the code was;
/// then, when that was in a known overlay, which and what the player can do; then, when
/// none of the crashing thread's frames were NVForever's, the modules they were in.
fn native_lines(code: u32, dump: Option<&str>, at: Option<&FaultAt<'_>>, thread: Option<&ThreadFrames<'_>>, foreign_said: bool) -> Vec<String> {
    let dump = dump.map_or_else(|| "no dump written".to_string(), |p| format!("dump written to {p}"));
    let mut line = format!("native crash, exception 0x{code:08X}; {dump}");
    if let Some(at) = at {
        line.push_str(&format!("; at 0x{:X} {}+0x{:X}", at.address, at.module, at.offset));
    }
    let mut lines = vec![line];
    if let Some((o, module)) = at.and_then(|at| overlay_of(at.module).map(|o| (o, at.module))) {
        lines.push(format!("{OVERLAY_CRASH}{}, in {module}. {}", o.name, o.advice));
    }
    if let Some(t) = thread.filter(|t| !t.ours && !t.modules.is_empty()) {
        let shown = t.modules.iter().take(THREAD_MODULES_AT_MOST).cloned().collect::<Vec<_>>().join(", ");
        let more = t.modules.len().saturating_sub(THREAD_MODULES_AT_MOST);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        let is = |list: &[&str], m: &String| list.iter().any(|l| m.eq_ignore_ascii_case(l));
        let driver = t.modules.iter().any(|m| is(GPU_DRIVER_MODULES, m)) && t.modules.iter().all(|m| is(GPU_DRIVER_MODULES, m) || is(WINDOWS_MODULES, m));
        let advice = if driver {
            DRIVER_THREAD.to_string()
        } else if foreign_said {
            "Code another program put into the game (see the \"foreign modules\" line) is the likely cause: test without it".to_string()
        } else {
            "Code another program put into the game is the likely cause: test without it".to_string()
        };
        lines.push(format!("{FOREIGN_THREAD}its frames were in {shown}{more}. {advice}"));
    }
    lines
}

/// A native crash (native_crash.rs): lines in the run log naming the exception, the dump and
/// where the code was ([`native_lines`]), written straight to the file (the log plugin may be
/// where it crashed). Never waits on the log's lock: a crash while it was held writes nothing
/// rather than hang.
// Called only by native_crash.rs's Windows filter.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn native_crash_line(code: u32, dump: Option<&Path>, at: Option<&FaultAt<'_>>, thread: Option<&ThreadFrames<'_>>) {
    let dump = dump.map(|p| redact(&p.display().to_string()).into_owned());
    let lines = native_lines(code, dump.as_deref(), at, thread, crate::foreign_modules::line_written());
    // The console too, after its queued lines when they can be had at once: the smoke runner
    // reads it.
    let to_console = |e: &mut dyn Write| {
        for line in &lines {
            let _ = writeln!(e, "{line}");
        }
    };
    if CONSOLE.try_with_out(|e| to_console(e)).is_none() {
        to_console(&mut std::io::stderr());
    }
    let Some(log) = RUN_LOG.get() else { return };
    // After the lines still queued for the writer thread (log_queue.rs).
    let _ = log.lines.try_with_out(|f| {
        // A line or cycle still being repeated when the crash came: its count, which `fold`
        // writes only when a different line arrives. (A run killed from outside still loses it.)
        if let Ok(mut last) = LAST_LINE.try_lock() {
            if let Some(note) = last.note() {
                let _ = writeln!(f, "{note}");
            }
        }
        for line in &lines {
            let _ = writeln!(f, "{} ERROR nvforever::crash: {line}", stamp(now_secs()));
        }
        crate::events_log::flush();
        let _ = f.flush();
    });
}

/// The game stops before the log plugin is up: the reason goes into the run log.
pub fn early_exit(why: &str) {
    let Some(log) = RUN_LOG.get() else { return };
    log.lines.with_out(|f| {
        let _ = writeln!(f, "{ERROR_EXIT} {}", redact(why));
        let _ = f.flush();
    });
}

/// A reason at the start that the player must see (a damaged archive, which stops it; a
/// home folder Windows refuses writes to, setup.rs, #9225): a message box, as there is no
/// window yet. None in unattended runs
/// (a test aid drives them; they would wait on it) or in a handoff's new run, whose old
/// run shows the reason it reads from this run's log (handoff.rs).
pub fn tell_player_at_start(text: &str, handoff: bool) {
    if !shows_player(handoff) {
        return;
    }
    // rfd is a Windows-only dependency; elsewhere the error line carries the reason.
    #[cfg(windows)]
    rfd::MessageDialog::new().set_title("NVForever").set_level(rfd::MessageLevel::Error).set_description(text).show();
    #[cfg(not(windows))]
    let _ = text;
}

/// Whether [`tell_player_at_start`] shows a message box (which waits for the player).
fn shows_player(handoff: bool) -> bool {
    cfg!(windows) && !handoff && !std::env::vars_os().any(|(k, _)| k.to_str().is_some_and(nvf_play::drives_run))
}

/// The run log's path, when there is one.
pub fn run_log_path() -> Option<&'static Path> {
    RUN_LOG.get().map(|l| l.path.as_path())
}

/// The text of a crash report.
fn report_text(thread: &str, message: &str, location: &str, place: &str, command: &str, run_log: Option<&Path>, backtrace: &str) -> String {
    format!(
        "NVForever {} crashed (panic)\ntime (UTC): {}\nthread: {thread}\nmessage: {message}\nat: {location}\nwhere: {}\ncommand line: {command}\nrun log: {}\n\nbacktrace:\n{backtrace}\n",
        nvf_build::describe(),
        stamp(now_secs()),
        if place.is_empty() { "not known yet (before the first frame)" } else { place },
        run_log.map_or_else(|| "none".to_string(), |p| p.display().to_string()),
    )
}

/// Write one panic report and its optional sidecars. `false` means an earlier report
/// already owns this name; its evidence must stay together.
fn write_panic_report(path: &Path, text: &str, sidecars: impl FnOnce()) -> std::io::Result<bool> {
    let result = match File::options().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(redact(text).as_bytes()),
        // Reserve the report name before collecting sidecars: concurrent or reentrant
        // panics must not replace the report or the context belonging to it.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && path.is_file() => return Ok(false),
        Err(e) => Err(e),
    };
    // As before, try the sidecars even if the text could not be written.
    sidecars();
    result?;
    Ok(true)
}

fn set_hook() {
    std::panic::set_hook(Box::new(move |info| {
        // A broken model, texture or animation: caught, and that file counts as failed
        // (nvf_assets::guard). Logged, not a crash.
        if nvf_assets::guard::in_guard() {
            let message = nvf_assets::guard::message(info.payload());
            let location = info.location().map_or_else(|| "unknown".to_string(), |l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
            warn!("a broken file panicked while loading at {location}: {message}; that file is skipped");
            return;
        }
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("unnamed").to_string();
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(not text)".to_string());
        let location = info.location().map_or_else(|| "unknown".to_string(), |l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        let place = PLACE.try_lock().map(|p| p.clone()).unwrap_or_default();
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        // After a lost graphics device a panic is its consequence (module notes): the
        // report is the loss's, with the panic under it.
        let lost = device_lost();
        if let Some(what) = &lost {
            // Another thread is already ending the run for it (the player may be reading
            // its message): this one waits for the process to end.
            if LOST_ENDING.load(std::sync::atomic::Ordering::SeqCst) {
                loop {
                    std::thread::park();
                }
            }
            error!("render: the graphics device was lost ({what}); the panic below is its consequence and the game stops");
        }
        let text = match &lost {
            Some(what) => {
                report_text("the graphics driver", &lost_report_message(what, oom_first()), "reported by wgpu", &place, COMMAND.get().map_or("", |s| s.as_str()), run_log_path(), &lost_detail(what, oom_first(), &lost_backtrace(&thread, &location, &message, &backtrace)))
            }
            None => report_text(&thread, &message, &location, &place, COMMAND.get().map_or("", |s| s.as_str()), run_log_path(), &backtrace),
        };
        let written = LOG_DIR.get().map(|dir| {
            let when = stamp(now_secs());
            let path = dir.join(format!("crash-{when}-{}.txt", std::process::id()));
            let result = write_panic_report(&path, &text, || write_sidecars(dir, &when));
            (result, path)
        });
        let place = if place.is_empty() { "not known yet" } else { place.as_str() };
        match &written {
            Some((Ok(true), p)) => error!("panic on thread '{thread}' at {location}: {message}; where: {place}; crash report written to {}", p.display()),
            Some((Ok(false), p)) => error!("panic on thread '{thread}' at {location}: {message}; where: {place}; earlier crash report preserved at {}", p.display()),
            Some((Err(e), p)) => error!("panic on thread '{thread}' at {location}: {message}; the crash report could not be written to {}: {e}", p.display()),
            None => error!("panic on thread '{thread}' at {location}: {message} (no logs folder for a crash report)"),
        }
        crate::events_log::flush();
        // The queued lines, this panic's among them, written before the console's panic
        // lines below and before a lost device ends the process.
        flush_logs();
        // What Rust's default hook prints to the console, redacted: the default hook itself
        // would print the message and backtrace with the home folder in them. Kept (rather
        // than only the `error!` line) because it says the panic before the log plugin is
        // up, and the smoke runner looks for "panicked" in the console.
        eprint_line(format_args!("thread '{thread}' panicked at {location}:\n{message}"));
        if std::env::var_os("RUST_BACKTRACE").is_some_and(|v| v != "0") {
            eprint_line(format_args!("stack backtrace:\n{backtrace}"));
        } else {
            eprint_line(format_args!("note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace"));
        }
        // A lost device: the player is told why the game closes, and it closes here (the
        // frame cannot be finished, and the threads still drawing would only panic too).
        if lost.is_some() && !LOST_ENDING.swap(true, std::sync::atomic::Ordering::SeqCst) {
            #[cfg(target_os = "android")]
            stop_android_gpu(lost_text(oom_first()));
            // The report is written above; the watchdog ends the process should the message
            // box go unanswered or the exit below not return (#4926, lost_exit.rs).
            #[cfg(not(target_os = "android"))]
            crate::lost_exit::end_run(|| {}, crate::lost_exit::arm, shows_player(false), || tell_player_at_start(lost_text(oom_first()), false), || {}, || crate::lost_exit::end_process(crate::lost_exit::NO_WATCHDOG));
            // On Linux the process ends without the C runtime's exit path (#5282): `exit` runs
            // the libraries' destructors with every other thread still going, and NVIDIA's
            // driver tore its state down under the `gpu poll` thread's poll [observed: smoke
            // `device-lost-report`, RTX 4060, driver 615.78.08, 2026-12-01: the poll thread
            // polled the lost device for 2 s without fault, then SIGSEGV at fault address
            // 0xa0 in `libnvidia-glcore`, `get_fence_value`, in the second the panic arrived
            // here]: the #1825 fault on this route, which `main`'s `gpu_poll::stop` never
            // reaches. The logs are flushed above and the console is unbuffered; the kernel
            // frees the rest. Elsewhere `exit` stays: Windows ends the other threads before
            // any DLL detaches (gpu_poll.rs), and macOS keeps its usual exit. A real
            // loss reaches here by the same gate (wgpu's loss callback logs Bevy's line before
            // any panic); the smoke scenario covers the test aid's route, which logs it itself.
            // Outside Android, a loss with no panic takes `render_error` below (#2934): it sends
            // `AppExit`, so `main` returns and stops the poll thread (`gpu_poll::stop`) first.
            // The one end of the process ([`end_process`], #8480) closes a running frame
            // capture first: the App's teardown, which otherwise writes its trailer, is skipped.
            #[cfg(not(target_os = "android"))]
            end_process(1, EndBy::Exit);
        }
    }));
}

/// A fatal GPU error with no preceding panic. Keep the loss grouped with the panic hook's reports.
fn write_gpu_report(message: &str, detail: &str) {
    let place = PLACE.try_lock().map(|p| p.clone()).unwrap_or_default();
    let text = report_text("the graphics driver", message, "reported by wgpu", &place, COMMAND.get().map_or("", |s| s.as_str()), run_log_path(), detail);
    let Some(dir) = LOG_DIR.get() else { return };
    let when = stamp(now_secs());
    let path = dir.join(format!("crash-{when}-{}.txt", std::process::id()));
    match write_panic_report(&path, &text, || write_sidecars(dir, &when)) {
        Ok(true) => error!("render: crash report written to {}", path.display()),
        Ok(false) => error!("render: earlier crash report preserved at {}", path.display()),
        Err(e) => error!("render: the crash report could not be written to {}: {e}", path.display()),
    }
}

/// Say where the run log is, and whether the run before this one ended abnormally.
pub fn report_start(mut commands: Commands) {
    // After Bevy's own console handler, so that it is called first (run_end.rs).
    crate::run_end::console_handler();
    match run_log_path() {
        Some(p) => info!("run log: {}", p.display()),
        None => info!("run log: none"),
    }
    if let Some(p) = crate::events_log::path() {
        info!("events log: {}", p.display());
    }
    if let Some(Some((p, exit))) = UNCLEAN.get() {
        warn!("run log: the previous run did not end normally and left no crash report (a native crash, or the process was ended): {}", p.display());
        match exit {
            Some(e) => warn!("run log: the previous run's process ended with exit code {e}"),
            None => warn!("run log: the previous run's exit code was not recorded"),
        }
        if let Some(Some(why)) = OUTSIDE.get() {
            warn!("run log: the previous run was ended from outside: {why}");
        }
        if let Some(Some(said)) = OVERLAY.get() {
            warn!("run log: the previous run crashed inside an overlay another program puts into the game: {said}");
        }
    }
    commands.insert_resource(bevy::render::error_handler::RenderErrorHandler(render_error));
}

/// GPU validation errors let through before the game stops after all.
const VALIDATION_ERRORS_LET_THROUGH: u32 = 20;

/// [design] Android must return to the launcher before Bevy drops the renderer (#8258).
/// Share the panic hook's gate. Only the winner calls engineStopped.
#[cfg(any(target_os = "android", test))]
fn android_gpu_reason(ty: &bevy::render::error_handler::ErrorType, ending: &std::sync::atomic::AtomicBool) -> Option<&'static str> {
    use bevy::render::error_handler::ErrorType;
    let reason = match ty {
        ErrorType::DeviceLost => DEVICE_LOST_TEXT,
        ErrorType::OutOfMemory => GPU_MEMORY_TEXT,
        _ => return None,
    };
    (!ending.swap(true, std::sync::atomic::Ordering::SeqCst)).then_some(reason)
}

#[cfg(target_os = "android")]
fn stop_android_gpu(reason: &str) -> ! {
    crate::events_log::flush();
    flush_logs();
    // GameActivity.engineStopped posts the launcher intent, finish and killProcess to
    // the UI thread. [design] Give it one second, then end only :game if JNI or the
    // UI thread stalled. Never return through the dead device's destructors.
    let fallback = || {
        std::thread::sleep(std::time::Duration::from_secs(1));
        // SAFETY: Android's _exit ends this process without running exit handlers.
        unsafe { libc::_exit(1) }
    };
    let _ = std::thread::Builder::new().spawn(fallback);
    crate::android::stopped(reason);
    fallback()
}

const GPU_MEMORY_TEXT: &str = "The graphics card ran out of memory, so NVForever has to close. Lower the graphics settings (resolution, shadows, draw distances) and close other programs that use the graphics card.";

fn report_device_loss(description: &str) {
    let what = device_lost().unwrap_or_else(|| description.to_owned());
    crate::rtgi_volume::entry::lost::device_lost();
    let oom = oom_first();
    write_gpu_report(&lost_report_message(&what, oom), &lost_detail(&what, oom, "none: no panic followed the loss"));
}

/// What the game does on a GPU error. Bevy's own choice is to close the game on any;
/// the images made from files are checked before they reach the GPU
/// (nvf_assets::texture::checked_image), so a validation error left is most likely one
/// broken file's: it is logged and the game goes on. One that keeps coming back stops
/// the game as before, rather than flash the screen frame after frame; so do running out
/// of GPU memory and a lost device.
fn render_error(error: &bevy::render::error_handler::RenderError, main: &mut World, _: &mut World) -> bevy::render::error_handler::RenderErrorPolicy {
    use bevy::render::error_handler::{ErrorType, RenderErrorPolicy};
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEEN: AtomicU32 = AtomicU32::new(0);
    if matches!(error.ty, ErrorType::Validation) {
        let n = SEEN.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= VALIDATION_ERRORS_LET_THROUGH {
            warn!("render: GPU validation error {n} of {VALIDATION_ERRORS_LET_THROUGH} let through (most likely a broken file): {}", error.description);
            return RenderErrorPolicy::Ignore;
        }
    }
    if matches!(error.ty, ErrorType::DeviceLost) && oom_first() {
        // Bevy asks about the loss first; the memory ran out before it (#9620).
        error!("render: OutOfMemory GPU error, the game stops: the device was lost after it: {}", error.description);
    } else {
        error!("render: {:?} GPU error, the game stops: {}", error.ty, error.description);
    }
    #[cfg(target_os = "android")]
    if let Some(reason) = android_gpu_reason(&error.ty, &LOST_ENDING) {
        if matches!(error.ty, ErrorType::DeviceLost) {
            report_device_loss(&error.description);
            stop_android_gpu(lost_text(oom_first()));
        } else {
            // Bevy supplies an empty description for OutOfMemory.
            write_gpu_report(OOM_MESSAGE, "none: GPU allocation failed");
        }
        stop_android_gpu(reason);
    }
    // A racing panic owns the handoff. Don't let run_android send a second stop.
    #[cfg(target_os = "android")]
    if LOST_ENDING.load(Ordering::SeqCst) {
        loop {
            std::thread::park();
        }
    }
    #[cfg(not(target_os = "android"))]
    if matches!(error.ty, ErrorType::OutOfMemory) {
        // The player must see why the game closes (#2754); none in unattended runs.
        tell_player_at_start(GPU_MEMORY_TEXT, false);
    } else if matches!(error.ty, ErrorType::DeviceLost) && !LOST_ENDING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        // No panic came first (#2934): the loss gets its crash report here, and the
        // player is told. Bevy asks again every frame until the game has stopped; once.
        // Then the run ends within a few seconds whatever the shutdown below waits for
        // (#4926): the watchdog is armed once the report is on disk and before the message
        // box, which holds the end only while the player reads it (lost_exit.rs).
        crate::lost_exit::end_run(
            || report_device_loss(&error.description),
            crate::lost_exit::arm,
            shows_player(false),
            || tell_player_at_start(lost_text(oom_first()), false),
            || {},
            || crate::lost_exit::end_process(crate::lost_exit::NO_WATCHDOG),
        );
    }
    main.write_message(AppExit::error());
    RenderErrorPolicy::StopRendering
}

/// Keep where the camera is for a crash report: worldspace or interior, cell, position.
pub fn note_place(cam: Query<&GlobalTransform, With<crate::fly::FlyCam>>, streamer: Res<crate::world::Streamer>, world: Res<crate::world::WorldData>, mut last: Local<String>) {
    let Ok(cam) = cam.single() else { return };
    let g = crate::world::bevy_to_game(cam.translation());
    let space = match streamer.interior {
        Some(c) => format!("interior {}", world.index.cells.get(&c).and_then(|c| c.edid.clone()).unwrap_or_else(|| format!("{c:08X}"))),
        None => {
            let (x, y) = fnv_world::cell_of(g.x, g.y);
            let name = world.grid_cell((x, y)).and_then(|c| c.edid.clone()).map(|n| format!(" {n}")).unwrap_or_default();
            format!("{} cell {x},{y}{name}", world.index.worldspaces.get(&world.world).and_then(|w| w.edid.clone()).unwrap_or_default())
        }
    };
    let text = format!("{space}, position {:.0}, {:.0}, {:.0}", g.x, g.y, g.z);
    if *last != text {
        if let Ok(mut p) = PLACE.try_lock() {
            p.clone_from(&text);
        }
        *last = text;
    }
}

/// Where the camera is, as a crash report would say (the stress tests' samples).
pub fn place_text() -> String {
    PLACE.try_lock().map(|p| p.clone()).unwrap_or_default()
}

/// `; where: <place>` for a log line, or nothing before the camera has a place.
pub fn place_text_suffix() -> String {
    let p = place_text();
    if p.is_empty() {
        p
    } else {
        format!("; where: {p}")
    }
}

/// Log [`CLEAN_EXIT`] when the run ends normally.
pub fn report_exit(mut exit: MessageReader<AppExit>) {
    if exit.read().next().is_some() {
        if let Some(n) = crate::events_log::flush() {
            info!("events log: {n} events written");
        }
        info!("{CLEAN_EXIT}");
        crate::events_log::flush();
    }
}

/// Ends the process without the C runtime's exit path on Linux (#1825): the NVIDIA driver's
/// own exit handlers fault at shutdown (SIGSEGV in `libnvidia-glcore`, after every summary
/// has been written), and on a handoff that is the old run's window left up, with its audio
/// stream, while the player sees two windows and the sound stops (#3065) [hypothesis: the
/// fault is in the driver's `atexit`/teardown, which `_exit(2)` skips; the module, fault
/// address and frame offsets in #3065's and #1825's logs are the same]. Nothing is lost by
/// skipping it: the kernel frees the process's memory, fds and GPU objects at once, and the
/// summaries are on disk before this runs. `_exit` also skips the C runtime's flush of
/// stdout and stderr: this crate writes no stdout, and its console lines and run log lines
/// are queued (`log_queue.rs`) rather than written on the logging thread, so they are drained
/// here by hand ([`flush_logs`], the events log through [`crate::events_log::flush`]) before
/// the process ends. Every other target keeps the normal exit:
/// Windows, where its driver, Streamline (dlss) and the exit watcher all tear down there,
/// and Android and macOS, where `libc` is not a dependency.
pub fn exit_now(exit: AppExit) -> ! {
    let code = match exit {
        AppExit::Success => 0,
        AppExit::Error(n) => i32::from(n.get()),
    };
    // The summaries have been written; the events log's count is already in the run log
    // when an `AppExit` went by (crash::report_exit), so this flush only closes it.
    let _ = crate::events_log::flush();
    // The run log and the console are queued `Lines` (log_queue.rs); their writer threads end
    // with the process, so drain them here: `_exit` runs no destructor.
    flush_logs();
    end_process(code, EndBy::Exit)
}

/// How [`end_process`] ends the process on Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndBy {
    /// `std::process::exit` (Windows' normal exit: its driver, Streamline and the exit
    /// watcher tear down there).
    Exit,
    /// `TerminateProcess` on itself, which runs no DLL's detach code (lost_exit.rs).
    Terminate,
}

/// The run log's last line on Linux, written just before `_exit` (#8480): the exit watcher
/// that logs the exit code is Windows only (exit_watch.rs), so without it a Linux log could
/// not show whether the work after "the game exited normally" finished.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn tail_line(code: i32) -> String {
    format!("exit: tail done, code {code}")
}

/// The one rule for ending the process (#8480): [`exit_now`], the panic hook's lost device and
/// the lost device's watchdog (`lost_exit::end_process`) all end here, so the three cannot
/// drift. First a frame capture still running is closed with a bounded wait (the App's
/// teardown, which closes it otherwise, is skipped on the last two routes); then, on Linux,
/// [`tail_line`]; then the process ends: `_exit` on Linux ([`exit_now`]'s comment, #1825),
/// `TerminateProcess` on Windows for [`EndBy::Terminate`], else `std::process::exit`. Its
/// lines are written at once ([`write_now`], the run log's lock waited on for at most 200 ms),
/// as the queued ones may not be drained again. Takes no other engine lock and makes no GPU
/// call.
pub(crate) fn end_process(code: i32, by: EndBy) -> ! {
    const TARGET: &str = "nvforever::crash";
    match crate::frame_telemetry::finish_at_process_end() {
        Some(true) => write_now("INFO", TARGET, "frame telemetry: capture closed at the process end"),
        Some(false) => write_now(
            "WARN",
            TARGET,
            &format!(
                "frame telemetry: the capture's writer had not ended {} ms after the process end began; its file may have no trailer",
                crate::frame_telemetry::PROCESS_END_WAIT.as_millis()
            ),
        ),
        None => {}
    }
    #[cfg(target_os = "linux")]
    write_now("INFO", TARGET, &tail_line(code));
    #[cfg(windows)]
    if by == EndBy::Terminate {
        // SAFETY: ends this process with `code`; nothing after it runs. When it fails,
        // `std::process::exit` below.
        unsafe {
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
            TerminateProcess(GetCurrentProcess(), code as u32);
        }
    }
    #[cfg(not(windows))]
    let _ = by;
    // `libc` is a Linux-only dependency (`engine/nvforever/Cargo.toml`), so this branch is
    // gated on Linux, not on `unix`: Android and macOS are unix too and would fail to build.
    #[cfg(target_os = "linux")]
    // SAFETY: libc's `_exit` ends the process at once with `code`; nothing after it runs.
    unsafe {
        libc::_exit(code)
    }
    #[cfg(not(target_os = "linux"))]
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #8480: the Linux log's last line names the exit code.
    #[test]
    fn the_tail_line_names_the_exit_code() {
        assert_eq!(tail_line(0), "exit: tail done, code 0");
        assert_eq!(tail_line(1), "exit: tail done, code 1");
    }

    #[test]
    fn android_gpu_exit_only_the_first_fatal_error_owns_the_handoff() {
        use bevy::render::error_handler::ErrorType::*;
        for (first, reason) in [(DeviceLost, DEVICE_LOST_TEXT), (OutOfMemory, GPU_MEMORY_TEXT)] {
            let ending = std::sync::atomic::AtomicBool::new(false);
            assert_eq!(android_gpu_reason(&Validation, &ending), None);
            assert_eq!(android_gpu_reason(&Internal, &ending), None);
            assert_eq!(android_gpu_reason(&first, &ending), Some(reason));
            assert_eq!(android_gpu_reason(&DeviceLost, &ending), None);
            assert_eq!(android_gpu_reason(&OutOfMemory, &ending), None);
        }
    }

    #[test]
    fn render_error_internal_still_requests_app_exit() {
        use bevy::render::error_handler::{ErrorType, RenderError, RenderErrorPolicy};
        let mut app = App::new();
        let error = RenderError { ty: ErrorType::Internal, description: String::new(), source: None };
        assert!(matches!(render_error(&error, app.world_mut(), &mut World::new()), RenderErrorPolicy::StopRendering));
        assert_eq!(app.should_exit(), Some(AppExit::error()));
    }

    #[test]
    fn a_native_crash_names_its_module_and_a_known_overlay() {
        let at = FaultAt { address: 0x7FFA_1234_271E, module: "RTSSHooks64.dll", offset: 0x7271E };
        let lines = native_lines(0xC000_0005, Some("<home>\\logs\\crash-1.dmp"), Some(&at), None, true);
        assert_eq!(lines[0], "native crash, exception 0xC0000005; dump written to <home>\\logs\\crash-1.dmp; at 0x7FFA1234271E RTSSHooks64.dll+0x7271E");
        assert!(lines[1].starts_with(OVERLAY_CRASH) && lines[1].contains("RivaTuner Statistics Server") && lines[1].contains("exclude nvforever.exe"), "{lines:?}");
        let log = format!("20261128-213823 ERROR nvforever::crash: {}\n", lines.join("\n20261128-213823 ERROR nvforever::crash: "));
        assert!(overlay_said(&log).is_some_and(|s| s.starts_with("RivaTuner Statistics Server")), "{log}");
        // Our own code, or no module found: no overlay line.
        let ours = FaultAt { address: 0x10, module: "nvforever.exe", offset: 0x10 };
        assert_eq!(native_lines(0xC000_0005, None, Some(&ours), None, true).len(), 1);
        assert_eq!(native_lines(0xC000_0005, None, None, None, true), ["native crash, exception 0xC0000005; no dump written"]);
        assert_eq!(overlay_of("C:\\Program Files (x86)\\RivaTuner Statistics Server\\RTSSHooks64.dll"), overlay_of("rtsshooks64.dll"));
        assert!(overlay_said("no such line\n").is_none());
    }

    #[test]
    fn a_crash_inside_reshade_says_it_is_not_supported() {
        // #9767: an access violation at reshade64.dll+0xEC600.
        let at = FaultAt { address: 0x7FFA_000E_C600, module: "ReShade64.dll", offset: 0xE_C600 };
        let lines = native_lines(0xC000_0005, None, Some(&at), None, false);
        assert_eq!(lines[1], format!("{OVERLAY_CRASH}ReShade, in ReShade64.dll. NVForever does not support ReShade: remove it from nvforever.exe with ReShade's own setup program"));
        assert!(overlay_said(&lines[1]).is_some_and(|s| s.starts_with("ReShade, in")));
        assert!(KNOWN_OVERLAYS.iter().all(|o| o.module == o.module.to_ascii_lowercase()));
        // The launcher looks for the same words on the game's console.
        assert!(include_str!("../../../crates/nvf-launcher/src/watch.rs").contains(&format!("\"{OVERLAY_CRASH}\"")));
    }

    #[test]
    fn a_crash_on_a_thread_of_foreign_code_says_so() {
        // #6058: an access violation in bcrypt.dll called from OptiScaler's runtime.
        let at = FaultAt { address: 0x7FFA_0000_6A5B, module: "bcrypt.dll", offset: 0x6A5B };
        let modules: Vec<String> = ["bcrypt.dll", "MochizukiNrRuntime.dll", "D3D12Core.dll", "D3D12.dll", "KERNEL32.DLL", "ntdll.dll"].map(String::from).to_vec();
        let lines = native_lines(0xC000_0005, None, Some(&at), Some(&ThreadFrames { ours: false, modules: &modules }), true);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].starts_with(FOREIGN_THREAD) && lines[1].contains("its frames were in bcrypt.dll, MochizukiNrRuntime.dll, D3D12Core.dll, D3D12.dll, KERNEL32.DLL, ntdll.dll."), "{lines:?}");
        // A frame of our own: nothing more said; nor with no frames found.
        assert_eq!(native_lines(0xC000_0005, None, Some(&at), Some(&ThreadFrames { ours: true, modules: &modules }), true).len(), 1);
        assert_eq!(native_lines(0xC000_0005, None, Some(&at), Some(&ThreadFrames { ours: false, modules: &[] }), true).len(), 1);
        // A long stack is cut and counted.
        let many: Vec<String> = (0..11).map(|i| format!("m{i}.dll")).collect();
        let lines = native_lines(0xC000_0005, None, None, Some(&ThreadFrames { ours: false, modules: &many }), true);
        assert!(lines[1].contains("m7.dll and 3 more."), "{lines:?}");
    }

    #[test]
    fn a_crash_on_the_graphics_drivers_thread_gives_driver_advice() {
        // #9503: NVIDIA's Vulkan driver's own thread, with no foreign module in the run.
        let at = FaultAt { address: 0x7FF9_0151_493C, module: "nvoglv64.dll", offset: 0x151_493C };
        let modules: Vec<String> = ["nvoglv64.dll", "KERNEL32.DLL", "ntdll.dll"].map(String::from).to_vec();
        let lines = native_lines(0xC000_0005, None, Some(&at), Some(&ThreadFrames { ours: false, modules: &modules }), false);
        assert!(lines[1].starts_with(FOREIGN_THREAD) && lines[1].ends_with(DRIVER_THREAD), "{lines:?}");
        assert!(!lines[1].contains("another program") && !lines[1].contains("foreign modules"), "{lines:?}");
        // A driver frame beside foreign code is still the other program's.
        let mixed: Vec<String> = ["nvoglv64.dll", "OptiScaler.dll", "ntdll.dll"].map(String::from).to_vec();
        let lines = native_lines(0xC000_0005, None, None, Some(&ThreadFrames { ours: false, modules: &mixed }), false);
        assert!(lines[1].contains("another program") && !lines[1].contains("foreign modules"), "{lines:?}");
        // Windows' modules alone are no driver.
        let windows: Vec<String> = ["KERNEL32.DLL", "ntdll.dll"].map(String::from).to_vec();
        let lines = native_lines(0xC000_0005, None, None, Some(&ThreadFrames { ours: false, modules: &windows }), true);
        assert!(lines[1].contains("see the \"foreign modules\" line"), "{lines:?}");
    }

    struct ReportDir(PathBuf);

    impl ReportDir {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!("nvf-panic-report-test-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for ReportDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// #2934: Bevy's line for a lost device is recognised, and its report names the loss
    /// whatever panic followed.
    #[test]
    fn a_lost_device_is_read_from_bevys_line_and_named_in_the_report() {
        let line = "2026-11-17T19:42:37.625Z ERROR bevy_render::error_handler: Caught DeviceLost error: Unknown Unexpected error variant (driver implementation is at fault)\n";
        assert_eq!(lost_in_line(line), Some("Unknown Unexpected error variant (driver implementation is at fault)"));
        assert_eq!(lost_in_line("ERROR bevy_render::error_handler: Caught rendering error: Validation Error"), None);
        assert_eq!(lost_in_line("ERROR bevy_render::view::window: Couldn't get swap chain texture: Validation"), None);
        let what = lost_in_line(line).unwrap();
        let panic_a = lost_backtrace("Compute Task Pool (7)", "device.rs:72:18", "Failed to get mapped range for buffer", "frames");
        let panic_b = lost_backtrace("main", "other.rs:1:1", "another consequence", "frames");
        let a = report_text("the graphics driver", &lost_message(what, false), "reported by wgpu", "cell", "command", None, &panic_a);
        let b = report_text("the graphics driver", &lost_message(what, false), "reported by wgpu", "cell", "command", None, &panic_b);
        // The lines a report is grouped by are the loss's, the same for both panics.
        let head = |t: &str| t.lines().filter(|l| l.starts_with("thread: ") || l.starts_with("message: ") || l.starts_with("at: ")).map(str::to_string).collect::<Vec<_>>();
        assert_eq!(head(&a), ["thread: the graphics driver", "message: graphics device lost: Unknown Unexpected error variant (driver implementation is at fault)", "at: reported by wgpu"]);
        assert_eq!(head(&a), head(&b));
        // The panic is kept under it.
        assert!(a.contains("the panic that followed the loss, on thread 'Compute Task Pool (7)' at device.rs:72:18:\nFailed to get mapped range for buffer\n\nframes"));
        assert!(DEVICE_LOST_TEXT.contains("graphics driver stopped responding") && DEVICE_LOST_TEXT.contains("Update the graphics driver"));
    }

    /// #9620: a loss after a failed GPU allocation is reported, and told, as the memory's.
    #[test]
    fn a_loss_after_a_failed_allocation_is_reported_as_out_of_memory() {
        assert!("2026-12-22T07:22:28.545Z ERROR bevy_render::error_handler: Caught rendering error: Out of Memory\n".contains(OOM_LINE));
        assert!(!"ERROR bevy_render::error_handler: Caught rendering error: Validation Error".contains(OOM_LINE));
        assert_eq!(lost_message("Unknown Device is lost", true), "graphics device out of memory");
        assert_eq!(lost_message("Unknown Device is lost", false), "graphics device lost: Unknown Device is lost");
        assert_eq!(lost_detail("Unknown Device is lost", true, "frames"), "a GPU allocation failed, then the device was lost: Unknown Device is lost\nframes");
        assert_eq!(lost_detail("Unknown Device is lost", false, "frames"), "frames");
        assert_eq!((lost_text(true), lost_text(false)), (GPU_MEMORY_TEXT, DEVICE_LOST_TEXT));
    }

    /// #8607: a loss with Blend meshes into ground on, on a card of its known-crash rule, has a
    /// message of its own; any other keeps the one it had, and both keep the start the launcher
    /// looks for.
    #[test]
    fn a_loss_with_the_mesh_blend_on_is_named_apart() {
        let plain = with_known_crash(lost_message("Unknown Device is lost", false), None);
        assert_eq!(plain, "graphics device lost: Unknown Device is lost");
        let note = crate::mesh_blend_rule::LOSS_NOTE;
        let blend = with_known_crash(lost_message("Unknown Device is lost", false), Some(note));
        assert_eq!(blend, format!("{plain}; {note}"));
        assert!(note.contains("#8607") && !note.contains('\n'), "one line, naming the issue");
    }

    #[test]
    fn same_second_panics_preserve_the_first_report_and_sidecars() {
        let dir = ReportDir::new();
        let path = dir.0.join("crash-20261116-120000-42.txt");
        let recorder = dir.0.join("recorder-20261116-120000-42.jsonl");
        let snapshot = dir.0.join("snapshot-20261116-120000-42.json");
        let first = report_text("render worker", "first panic", "first.rs:1:1", "cell", "command", None, "first backtrace");
        let later = report_text("readback worker", "later panic", "later.rs:2:2", "cell", "command", None, "later backtrace");
        let write_sidecars = |text: &str| {
            std::fs::write(&recorder, text).unwrap();
            std::fs::write(&snapshot, text).unwrap();
        };
        assert!(write_panic_report(&path, &first, || write_sidecars("first context")).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), redact(&first));
        assert!(!write_panic_report(&path, &later, || write_sidecars("later context")).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), redact(&first));
        assert_eq!(std::fs::read_to_string(&recorder).unwrap(), "first context");
        assert_eq!(std::fs::read_to_string(&snapshot).unwrap(), "first context");
        // A later second still gets its own report with the established name.
        let next = dir.0.join("crash-20261116-120001-42.txt");
        assert!(write_panic_report(&next, &later, || {}).unwrap());
        assert_eq!(std::fs::read_to_string(next).unwrap(), redact(&later));
    }

    #[test]
    fn concurrent_panics_keep_one_complete_report_with_its_sidecars() {
        let dir = ReportDir::new();
        let path = dir.0.join("crash-20261116-120000-42.txt");
        let sidecar = dir.0.join("snapshot-20261116-120000-42.json");
        let barrier = std::sync::Barrier::new(4);
        let winners = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4).map(|i| {
                let (path, sidecar, barrier) = (&path, &sidecar, &barrier);
                scope.spawn(move || {
                    let text = format!("panic {i}\n{}", "backtrace\n".repeat(1000));
                    barrier.wait();
                    write_panic_report(path, &text, || std::fs::write(sidecar, &text).unwrap()).unwrap()
                })
            }).collect();
            handles.into_iter().map(|h| usize::from(h.join().unwrap())).sum::<usize>()
        });
        assert_eq!(winners, 1);
        let report = std::fs::read_to_string(&path).unwrap();
        assert_eq!(report, std::fs::read_to_string(sidecar).unwrap());
        assert!((0..4).any(|i| report == format!("panic {i}\n{}", "backtrace\n".repeat(1000))));
    }

    #[test]
    fn a_reentrant_report_attempt_preserves_the_reserved_report() {
        let dir = ReportDir::new();
        let path = dir.0.join("crash-20261116-120000-42.txt");
        assert!(write_panic_report(&path, "first", || {
            assert!(!write_panic_report(&path, "nested", || panic!("a collision must not collect sidecars again")).unwrap());
        }).unwrap());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "first");
    }

    #[test]
    fn a_report_io_error_is_not_a_preserved_report() {
        let dir = ReportDir::new();
        let absent = dir.0.join("missing").join("crash-20261116-120000-42.txt");
        let mut collected = false;
        assert_eq!(write_panic_report(&absent, "panic", || collected = true).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        assert!(collected, "failure to write the text must still try to collect the sidecars");
        // A directory occupying the name is an error, not an earlier report.
        let sidecar = dir.0.join("snapshot-20261116-120000-42.json");
        assert!(write_panic_report(&dir.0, "panic", || std::fs::write(&sidecar, "context").unwrap()).is_err());
        assert_eq!(std::fs::read_to_string(sidecar).unwrap(), "context");
    }

    /// #2755: an allocation the system cannot give is noted (and, with a run log, written).
    #[test]
    fn a_failed_allocation_is_noted() {
        let before = ALLOC_FAILS.load(std::sync::atomic::Ordering::Relaxed);
        let layout = std::alloc::Layout::from_size_align(isize::MAX as usize - 4095, 4096).unwrap();
        // SAFETY: a non-zero size; the null answer is not used.
        let p = unsafe { std::alloc::GlobalAlloc::alloc(&SaysWhenEmpty, std::hint::black_box(layout)) };
        assert!(p.is_null(), "no system gives half the address space");
        assert!(ALLOC_FAILS.load(std::sync::atomic::Ordering::Relaxed) > before);
    }

    /// #2203: a system reading AppExit in Last after `ExitSystems` sees the exit Bevy writes
    /// when the last window closes (here: no window at all) in that same, final frame.
    #[test]
    fn exit_readers_see_the_window_closed_exit() {
        #[derive(Resource, Default)]
        struct Seen(bool);
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::window::WindowPlugin { primary_window: None, ..default() }))
            .init_resource::<Seen>()
            .add_systems(Last, (|mut exit: MessageReader<AppExit>, mut seen: ResMut<Seen>| seen.0 |= exit.read().next().is_some()).after(bevy::window::ExitSystems));
        app.update();
        assert!(app.world().resource::<Seen>().0, "the exit written by exit_on_all_closed was missed");
    }

    #[test]
    fn repeated_lines_are_folded() {
        let mut last = Folding::new();
        assert_eq!(last.fold("2026-11-10T23:44:31.1Z  WARN x: spam\n").as_deref(), Some("2026-11-10T23:44:31.1Z  WARN x: spam\n"));
        assert_eq!(last.fold("2026-11-10T23:44:31.2Z  WARN x: spam\n"), None);
        assert_eq!(last.fold("2026-11-10T23:44:31.3Z  WARN x: spam\n"), None);
        assert_eq!(
            last.fold("2026-11-10T23:44:32.0Z  INFO y: other\n").as_deref(),
            Some("… the line above repeated 2 more times\n2026-11-10T23:44:32.0Z  INFO y: other\n")
        );
    }

    /// What `fold` writes for `bodies`, each given a stamp of its own, the stamps taken off
    /// again: one line each.
    fn folded(last: &mut Folding, bodies: &[&str]) -> Vec<String> {
        let mut out = String::new();
        for (i, b) in bodies.iter().enumerate() {
            if let Some(o) = last.fold(&format!("2026-12-05T18:00:{:02}.{i:03}Z  INFO {b}\n", i % 60)) {
                out.push_str(&o);
            }
        }
        out.lines().map(|l| without_stamp(l).to_string()).collect()
    }

    #[test]
    fn a_cycle_of_lines_logged_every_frame_is_folded() {
        // #6055: a script plays three groups on the player every frame.
        let (aim, idle, aim_is) = ("o: plays Aim", "o: plays Idle", "o: plays AimIS");
        let mut last = Folding::new();
        let mut lines = vec!["a: before"];
        for _ in 0..600 {
            lines.extend([aim, idle, aim_is]);
        }
        lines.push("a: after");
        assert_eq!(
            folded(&mut last, &lines),
            [
                "INFO a: before",
                "INFO o: plays Aim",
                "INFO o: plays Idle",
                "INFO o: plays AimIS",
                "INFO o: plays Aim",
                "INFO o: plays Idle",
                "INFO o: plays AimIS",
                "… the 3 lines above repeated 598 more times",
                "INFO a: after",
            ]
        );
        // Two patrol points in turn, broken part way through a round.
        let mut last = Folding::new();
        let (a, b) = ("ai: walks to A", "ai: walks to B");
        let pair = ["INFO ai: walks to A", "INFO ai: walks to B", "INFO ai: walks to A", "INFO ai: walks to B"];
        assert_eq!(
            folded(&mut last, &[a, b, a, b, a, b, a, "ai: stops"]),
            [&pair[..], &["… the 2 lines above repeated 1 more time, then the first 1 of them once more", "INFO ai: stops"]].concat()
        );
        // A cycle that only begins again: nothing is lost.
        let mut last = Folding::new();
        assert_eq!(folded(&mut last, &[a, b, a, b, a, "ai: stops"]), [&pair[..], &["… the first 1 of the 2 lines above came once more", "INFO ai: stops"]].concat());
        // Lines that only share a neighbour are not a cycle.
        let mut last = Folding::new();
        let plain = [a, "x: one", a, "x: two", a, "x: three"];
        assert_eq!(folded(&mut last, &plain).len(), plain.len());
        // A cycle still running when the log ends: its count from the note.
        let mut last = Folding::new();
        folded(&mut last, &[a, b, a, b, a, b]);
        assert_eq!(last.note().as_deref(), Some("… the 2 lines above repeated 1 more time"));
        assert_eq!(last.note(), None);
    }

    #[test]
    fn stamps_are_utc_calendar_times() {
        assert_eq!(stamp(0), "19700101-000000");
        // 2026-10-12 08:30:05 UTC.
        assert_eq!(stamp(1_791_793_805), "20261012-083005");
        // A leap day.
        assert_eq!(stamp(951_782_400), "20000229-000000");
    }

    #[test]
    fn the_oldest_run_logs_go_and_nothing_else() {
        let names: Vec<String> =
            ["nvforever-20261012-080000-1.log", "crash-20261001-000000-5.txt", "nvforever-20261010-120000-9.log", "notes.txt", "nvforever-20261011-090000-3.log"].map(String::from).to_vec();
        assert_eq!(old_files(&names, "nvforever-", ".log", 2), vec!["nvforever-20261010-120000-9.log".to_string()]);
        assert!(old_files(&names, "nvforever-", ".log", 10).is_empty());
        assert_eq!(old_files(&names, "crash-", ".txt", 0), vec!["crash-20261001-000000-5.txt".to_string()]);
    }

    #[test]
    fn a_log_without_the_exit_line_or_a_crash_report_ended_abnormally() {
        assert!(!ended_abnormally(&format!("line\n{CLEAN_EXIT}\n")));
        assert!(!ended_abnormally("line\nERROR panic on thread 'main' at x: boom; crash report written to C:\\x\n"));
        assert!(ended_abnormally("line\nINFO streaming cell -2,26\n"));
        assert_eq!(stop_reason(&format!("a\n{ERROR_EXIT} --load: x was made with other plugins\n")).as_deref(), Some("--load: x was made with other plugins"));
        assert_eq!(stop_reason("a\nb\n"), None);
    }

    /// The removable-drive mounts under the player's name are hidden with the home
    /// folder, from one list (#3152).
    #[test]
    fn the_mounts_under_the_players_name_are_hidden() {
        let folders = name_folders("/home/alex/", true);
        assert_eq!(folders, ["/home/alex", "/run/media/alex", "/media/alex"]);
        let r = |t: &'static str| redact_folders(t, &folders, "~").into_owned();
        assert_eq!(r("panicked at /run/media/alex/USB/nvf/src/main.rs:3"), "panicked at ~/USB/nvf/src/main.rs:3");
        assert_eq!(r("data /media/alex/Games/Data and /home/alex/x"), "data ~/Games/Data and ~/x");
        // Another account, and a name that only starts the same, are left alone.
        assert_eq!(r("/media/bob/x /run/media/alexandra/x"), "/media/bob/x /run/media/alexandra/x");
        assert!(matches!(redact_folders("no paths here", &folders, "~"), std::borrow::Cow::Borrowed(_)));
        // On Windows only the home folder; a root or a drive hides nothing.
        assert_eq!(name_folders(r"C:\Users\Alex", false), [r"C:\Users\Alex"]);
        assert!(name_folders("/", true).is_empty() && name_folders("C:", false).is_empty());
    }

    #[test]
    fn the_home_folder_is_hidden_in_any_case_and_slash() {
        let r = |t: &'static str| redact_folder(t, r"C:\Users\Alex", "%USERPROFILE%").into_owned();
        assert_eq!(r(r"run log: C:\Users\Alex\Documents\My Games\NVForever\logs\a.log"), r"run log: %USERPROFILE%\Documents\My Games\NVForever\logs\a.log");
        assert_eq!(r("data c:/users/ALEX/Games and C:\\Users\\Alex"), r"data %USERPROFILE%/Games and %USERPROFILE%");
        // Another account whose name starts the same is left alone.
        assert_eq!(r(r"C:\Users\Alexandra\x"), r"C:\Users\Alexandra\x");
        assert!(matches!(redact_folder("no paths here", r"C:\Users\Alex", "~"), std::borrow::Cow::Borrowed(_)));
        // A path printed with `{:?}` (doubled backslashes), and one with a stray double slash.
        let debug = format!("{:?}", std::path::Path::new(r"C:\Users\Alex\Documents\a.ini"));
        assert_eq!(redact_folder(&debug, r"C:\Users\Alex", "%USERPROFILE%"), r#""%USERPROFILE%\\Documents\\a.ini""#);
        assert_eq!(r("C:\\\\Users\\\\Alexandra"), "C:\\\\Users\\\\Alexandra");
        assert_eq!(r("c://users//alex//x"), "%USERPROFILE%//x");
        // Not ASCII: matched byte for byte, and the text around it kept whole.
        assert_eq!(redact_folder("é /home/Zoë/x é", "/home/Zoë", "~"), "é ~/x é");
    }

    #[test]
    fn a_report_has_thread_message_place_and_backtrace() {
        let t = report_text("Compute Task Pool (3)", "index out of bounds", "src/x.rs:1:2", "WastelandNV cell -2,26 CrimsonCaravan, position 1, 2, 3", "nvforever --play", Some(Path::new("C:/h/logs/run.log")), "0: main");
        for want in ["thread: Compute Task Pool (3)", "message: index out of bounds", "at: src/x.rs:1:2", "where: WastelandNV cell -2,26 CrimsonCaravan", "run log: C:/h/logs/run.log", "backtrace:\n0: main"] {
            assert!(t.contains(want), "{want} in {t}");
        }
        assert!(report_text("main", "m", "l", "", "", None, "").contains("where: not known yet"));
    }
}
