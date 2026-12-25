//! Watching the game the launcher started, off the window's thread (#6520).
//!
//! The launcher's window must answer whatever way the game ends: a clean exit, an error, a
//! crash, or a lost graphics device (the driver stopped responding or the card was reset,
//! the engine's `crash.rs` "A lost graphics device"). Two threads of the watch's own do the
//! waiting, so nothing the window draws ever waits on the game:
//!
//! - **the reader** reads the game's stderr to its end (EOF), in fixed-size pieces, so the
//!   game never blocks on a full pipe and a line without an end cannot grow without bound.
//!   It looks for the engine's own words for a lost device ([`DEVICE_LOST_MARKERS`]) and
//!   for a crash inside an overlay another program put into the game ([`OVERLAY_MARKER`]).
//! - **the waiter** waits for the process to end (`Child::wait`), then gives the reader up
//!   to the drain grace to reach the pipe's end: a program the game started may hold the
//!   pipe open after the game has gone, and the game's end is told without waiting for it.
//!   A crash report the game wrote since the start that names a lost device counts too
//!   ([`CRASH_REPORT_MARKER`]), for a game whose stderr was not seen. Then it sends the end
//!   to the window and calls `on_end` (the launcher asks for a repaint there, so the window
//!   need not wake every second while the game runs).
//!
//! The window only looks with [`Watch::poll`], which never waits.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// How long the waiter waits for the game's stderr to end after the game has: its last lines
/// are in the pipe by then unless a program it started still holds the pipe [our choice].
pub const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Lines the engine logs to its console (stderr) when the graphics device is lost: Bevy's
/// own line, which the engine's crash handling notes, and the engine's two lines that end
/// the run for it [our engine's words: `engine/nvforever/src/crash.rs` `LOST_LINE`,
/// `set_hook` and `render_error`].
pub const DEVICE_LOST_MARKERS: [&str; 3] = ["Caught DeviceLost error:", "render: the graphics device was lost", "render: DeviceLost GPU error"];

/// Bevy's line for a failed GPU allocation (`engine/nvforever/src/crash.rs` `OOM_LINE`). A
/// device lost after it was lost to the memory, not to the driver (#9620).
pub const OUT_OF_MEMORY_MARKER: &str = "Caught rendering error: Out of Memory";

/// The message line of the engine's crash report for a lost device [our engine's words:
/// `engine/nvforever/src/crash.rs` `lost_message`].
pub const CRASH_REPORT_MARKER: &str = "message: graphics device lost:";

/// The start of the engine's line for a native crash inside an overlay another program put
/// into the game (ReShade, RivaTuner); which one and what to do follow it [our engine's
/// words: `engine/nvforever/src/crash.rs` `OVERLAY_CRASH`, whose tests hold the two alike;
/// #9767].
pub const OVERLAY_MARKER: &str = "native crash inside an overlay another program puts into the game: ";

/// A line longer than this is not looked at past it: the overlay's line is a few hundred
/// bytes [our choice].
const LINE_AT_MOST: usize = 4096;

/// How the game ended.
#[derive(Debug)]
pub struct Ended {
    /// The process's exit status, or why it could not be had.
    pub status: Result<ExitStatus, String>,
    /// The game said the graphics device was lost (on stderr or in a crash report).
    pub device_lost: bool,
    /// The overlay the game said it crashed inside, and its advice ([`OVERLAY_MARKER`]).
    pub overlay: Option<String>,
    /// Before any loss, the game said a GPU allocation failed (on stderr).
    pub out_of_memory: bool,
    /// The game's stderr reached its end within the drain grace (else a program the game
    /// started still holds it; the reader goes on reading until it ends).
    pub output_ended: bool,
}

impl Ended {
    /// What the launcher says: nothing for a clean exit; a crash inside an overlay (before a
    /// lost device, which can be its consequence: #4958), the graphics memory running out and a
    /// lost device in their own words;
    /// else the exit code ([`crate::launch::exit_message`]). `logs` is where the game's
    /// logs are.
    pub fn message(&self, logs: Option<&Path>) -> Option<String> {
        if let Some(said) = &self.overlay {
            return Some(overlay_message(said, logs));
        }
        if self.out_of_memory {
            return Some(out_of_memory_message(logs));
        }
        if self.device_lost {
            return Some(device_lost_message(logs));
        }
        match &self.status {
            Ok(s) => crate::launch::exit_message(s.code(), s.success(), logs),
            Err(e) => Some(format!("The launcher lost track of the game ({e}).")),
        }
    }
}

/// What the launcher says after the game crashed inside an overlay; `said` is what the
/// engine's line says after [`OVERLAY_MARKER`].
pub fn overlay_message(said: &str, logs: Option<&Path>) -> String {
    let first = format!("The game crashed inside another program's overlay: {}.", said.trim_end_matches('.'));
    match logs {
        Some(l) => format!("{first} The game's logs are in {}.", l.display()),
        None => first,
    }
}

/// What the launcher says after the game closed because the graphics memory ran out.
pub fn out_of_memory_message(logs: Option<&Path>) -> String {
    let first = "The game closed because the graphics card ran out of memory. Lower the graphics settings (resolution, shadows, draw distances) and close other programs that use the graphics card.";
    match logs {
        Some(l) => format!("{first} The game's logs are in {}.", l.display()),
        None => first.to_string(),
    }
}

/// What the launcher says after the game closed for a lost graphics device.
pub fn device_lost_message(logs: Option<&Path>) -> String {
    let first = "The game closed after a graphics driver error: the driver stopped responding or the graphics card was reset. Update the graphics driver; if it happens again, lower the graphics settings and close other programs that use the graphics card.";
    match logs {
        Some(l) => format!("{first} The game's logs are in {}.", l.display()),
        None => first.to_string(),
    }
}

/// What [`Watch::poll`] finds.
#[derive(Debug)]
pub enum Poll {
    Running,
    Ended(Ended),
}

/// A game being watched (module notes).
pub struct Watch {
    rx: Receiver<Ended>,
}

impl Watch {
    /// Watch `child`: its stderr, when piped, is read to its end. `logs` is the game's logs
    /// folder, for a crash report written since now; `grace` the drain grace
    /// ([`DRAIN_GRACE`]); `on_end` is called on the waiter's thread once the end is sent.
    /// An error when a thread could not be started (the game goes on, unwatched).
    pub fn start(mut child: Child, logs: Option<PathBuf>, grace: Duration, on_end: impl FnOnce() + Send + 'static) -> std::io::Result<Watch> {
        let started = SystemTime::now();
        let lost = Arc::new(AtomicBool::new(false));
        let overlay = Arc::new(Mutex::new(None));
        let memory = Arc::new(AtomicBool::new(false));
        let (done_tx, done_rx) = channel::<()>();
        if let Some(err) = child.stderr.take() {
            let (lost, memory) = (lost.clone(), memory.clone());
            let err = OverlaySaid::new(err, overlay.clone());
            std::thread::Builder::new().name("nvf-launcher-game-stderr".into()).spawn(move || {
                read_to_end(err, &lost, &memory);
                let _ = done_tx.send(());
            })?;
        } else {
            drop(done_tx);
        }
        let (tx, rx) = channel();
        std::thread::Builder::new().name("nvf-launcher-game-watch".into()).spawn(move || {
            let status = child.wait().map_err(|e| e.to_string());
            // Ok: the reader reached the end; Disconnected: there was no pipe, or the reader
            // stopped; Timeout: something else still holds the pipe.
            let output_ended = !matches!(done_rx.recv_timeout(grace), Err(RecvTimeoutError::Timeout));
            let device_lost = lost.load(Ordering::SeqCst) || logs.as_deref().is_some_and(|l| crash_report_says_lost(l, started));
            // The window gone (the launcher closing): nobody to tell.
            let overlay = overlay.lock().unwrap_or_else(|e| e.into_inner()).take();
            let _ = tx.send(Ended { status, device_lost, overlay, out_of_memory: memory.load(Ordering::SeqCst), output_ended });
            on_end();
        })?;
        Ok(Watch { rx })
    }

    /// Whether the game still runs; never waits.
    pub fn poll(&self) -> Poll {
        match self.rx.try_recv() {
            Ok(ended) => Poll::Ended(ended),
            Err(TryRecvError::Empty) => Poll::Running,
            // The waiter stopped without a word (it panicked): the game is not watched any
            // more, so it counts as ended rather than holding the launcher's starts forever.
            Err(TryRecvError::Disconnected) => Poll::Ended(Ended { status: Err("the watch stopped".into()), device_lost: false, overlay: None, out_of_memory: false, output_ended: false }),
        }
    }
}

/// A reader that passes `from` through and notes what the first line with [`OVERLAY_MARKER`]
/// says after it.
struct OverlaySaid<R> {
    from: R,
    /// The line being read, up to [`LINE_AT_MOST`] bytes.
    line: Vec<u8>,
    said: Arc<Mutex<Option<String>>>,
}

impl<R: Read> OverlaySaid<R> {
    fn new(from: R, said: Arc<Mutex<Option<String>>>) -> Self {
        OverlaySaid { from, line: Vec::new(), said }
    }

    /// The line read so far has ended.
    fn end_line(&mut self) {
        let line = String::from_utf8_lossy(&self.line);
        if let Some((_, what)) = line.split_once(OVERLAY_MARKER) {
            self.said.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| what.trim().to_string());
        }
        self.line.clear();
    }
}

impl<R: Read> Read for OverlaySaid<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(buf)?;
        for piece in buf[..n].split_inclusive(|b| *b == b'\n') {
            let room = LINE_AT_MOST.saturating_sub(self.line.len());
            self.line.extend_from_slice(&piece[..piece.len().min(room)]);
            if piece.ends_with(b"\n") {
                self.end_line();
            }
        }
        if n == 0 {
            self.end_line();
        }
        Ok(n)
    }
}

/// Read `from` to its end in fixed-size pieces, setting `lost` once a lost device is said,
/// and `memory` when a failed GPU allocation was said before it.
/// Returns the bytes read. A read error ends the reading as the end would.
pub fn read_to_end(mut from: impl Read, lost: &AtomicBool, memory: &AtomicBool) -> u64 {
    let keep = DEVICE_LOST_MARKERS.iter().chain([&OUT_OF_MEMORY_MARKER]).map(|m| m.len()).max().unwrap_or(0).saturating_sub(1);
    let mut buf = [0u8; 8192];
    // The end of the last piece, for a marker split between two reads.
    let mut window: Vec<u8> = Vec::with_capacity(keep + buf.len());
    let mut total = 0u64;
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        total += n as u64;
        if !lost.load(Ordering::Relaxed) {
            window.extend_from_slice(&buf[..n]);
            let gone = device_lost_at(&window);
            if first_at(&window, OUT_OF_MEMORY_MARKER).is_some_and(|m| gone.is_none_or(|l| m < l)) {
                memory.store(true, Ordering::SeqCst);
            }
            if gone.is_some() {
                lost.store(true, Ordering::SeqCst);
            }
            let cut = window.len().saturating_sub(keep);
            window.drain(..cut);
        }
    }
    total
}

/// Whether `bytes` hold one of the engine's lost-device lines ([`DEVICE_LOST_MARKERS`]).
pub fn says_device_lost(bytes: &[u8]) -> bool {
    device_lost_at(bytes).is_some()
}

/// Where the first of the engine's lost-device lines starts in `bytes`.
fn device_lost_at(bytes: &[u8]) -> Option<usize> {
    DEVICE_LOST_MARKERS.iter().filter_map(|m| first_at(bytes, m)).min()
}

fn first_at(bytes: &[u8], marker: &str) -> Option<usize> {
    bytes.windows(marker.len()).position(|w| w == marker.as_bytes())
}

/// Whether a crash report in `logs` written since `since` is a lost device's
/// ([`CRASH_REPORT_MARKER`]). Only the engine's `crash-*.txt` files are read.
pub fn crash_report_says_lost(logs: &Path, since: SystemTime) -> bool {
    let Ok(dir) = std::fs::read_dir(logs) else { return false };
    dir.flatten().any(|e| {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let new = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t >= since);
        name.starts_with("crash-")
            && name.ends_with(".txt")
            && new
            // A report is small; one past a megabyte is not the engine's.
            && e.metadata().is_ok_and(|m| m.len() < 1 << 20)
            && std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains(CRASH_REPORT_MARKER))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    /// A shell running `script`, its stderr piped as the launcher pipes the game's.
    fn shell(unix: &str, windows: &str) -> Child {
        let mut c = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/d", "/c", windows]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", unix]);
            c
        };
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().expect("a shell")
    }

    /// Poll as the window does, never waiting in `poll`, until the end or `limit`.
    fn wait_for(watch: &Watch, limit: Duration) -> Ended {
        let start = Instant::now();
        loop {
            let asked = Instant::now();
            let p = watch.poll();
            assert!(asked.elapsed() < Duration::from_millis(100), "poll waited");
            if let Poll::Ended(e) = p {
                return e;
            }
            assert!(start.elapsed() < limit, "the game's end was not seen within {limit:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn watch(child: Child, grace: Duration) -> (Watch, Arc<AtomicBool>) {
        let called = Arc::new(AtomicBool::new(false));
        let c = called.clone();
        (Watch::start(child, None, grace, move || c.store(true, Ordering::SeqCst)).unwrap(), called)
    }

    /// #6520: the game logs a lost device and stops with an error in the middle of its
    /// output (a line without its end): the end is seen, as a lost device, and said so.
    #[test]
    fn a_lost_device_mid_output_is_seen_and_said() {
        let child = shell(
            "printf 'INFO starting\\nERROR bevy_render::error_handler: Caught DeviceLost error: Unknown driver at fault\\nERROR render: the graph' >&2; exit 1",
            "(echo INFO starting& echo ERROR bevy_render::error_handler: Caught DeviceLost error: Unknown driver at fault& <nul set /p =ERROR render: the graph) 1>&2 & exit 1",
        );
        let (w, called) = watch(child, DRAIN_GRACE);
        let e = wait_for(&w, Duration::from_secs(20));
        assert_eq!(e.status.as_ref().unwrap().code(), Some(1));
        assert!(e.device_lost);
        assert!(e.output_ended);
        assert!(called.load(Ordering::SeqCst), "on_end is called (the window's repaint)");
        let m = e.message(Some(Path::new("logs"))).unwrap();
        assert!(m.starts_with("The game closed after a graphics driver error") && m.ends_with("The game's logs are in logs."), "{m}");
    }

    /// An error exit in the middle of a lot of output (far past a pipe's buffer): the pipe is
    /// drained to its end, the exit code is kept and no lost device is made up.
    #[test]
    fn an_error_exit_mid_output_is_drained_and_reported() {
        let child = shell(
            "i=0; while [ $i -lt 4000 ]; do echo \"INFO line $i of the game's log, long enough to fill a pipe quickly\" >&2; i=$((i+1)); done; printf 'half a line' >&2; exit 3",
            "(for /l %i in (1,1,4000) do @echo INFO line %i of the game's log, long enough to fill a pipe quickly) 1>&2 & <nul set /p =half a line 1>&2 & exit 3",
        );
        let (w, called) = watch(child, DRAIN_GRACE);
        let e = wait_for(&w, Duration::from_secs(60));
        assert_eq!(e.status.as_ref().unwrap().code(), Some(3));
        assert!(!e.device_lost);
        assert!(e.output_ended);
        assert!(called.load(Ordering::SeqCst));
        assert_eq!(e.message(None).unwrap(), "The game stopped with an error (exit code 3).");
    }

    /// The game ends while a program it started keeps its stderr open: the end is told after
    /// the drain grace, not when that program ends.
    #[cfg(unix)]
    #[test]
    fn a_pipe_held_by_another_program_does_not_hold_the_end() {
        let child = shell("sleep 5 & echo 'INFO bye' >&2; exit 2", "");
        let (w, _) = watch(child, Duration::from_millis(300));
        let start = Instant::now();
        let e = wait_for(&w, Duration::from_secs(10));
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(e.status.as_ref().unwrap().code(), Some(2));
        assert!(!e.output_ended);
        assert!(!e.device_lost);
    }

    /// A game started without a pipe (stderr not piped) is still watched.
    #[test]
    fn no_pipe_still_watched() {
        let mut c = if cfg!(windows) { Command::new("cmd") } else { Command::new("sh") };
        if cfg!(windows) {
            c.args(["/d", "/c", "exit 0"]);
        } else {
            c.args(["-c", "exit 0"]);
        }
        let child = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let (w, _) = watch(child, DRAIN_GRACE);
        let e = wait_for(&w, Duration::from_secs(20));
        assert!(e.status.as_ref().unwrap().success());
        assert!(e.output_ended);
        assert_eq!(e.message(None), None);
    }

    /// A marker split between two reads is found; a line that only looks alike is not.
    #[test]
    fn markers_across_reads() {
        struct Pieces(Vec<&'static [u8]>);
        impl Read for Pieces {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                let p = self.0.remove(0);
                buf[..p.len()].copy_from_slice(p);
                Ok(p.len())
            }
        }
        let (lost, memory) = (AtomicBool::new(false), AtomicBool::new(false));
        assert_eq!(read_to_end(Pieces(vec![b"ERROR x: Caught Devi", b"ceLost error: Lost\n"]), &lost, &memory), 39);
        assert!(!memory.load(Ordering::SeqCst));
        assert!(lost.load(Ordering::SeqCst));
        let lost = AtomicBool::new(false);
        read_to_end(Pieces(vec![b"INFO the device was found\n", b"WARN DeviceLost? no\n"]), &lost, &memory);
        assert!(!lost.load(Ordering::SeqCst));
        // #9620: the memory ran out first, and the loss followed; the other way round the
        // failed allocation is the loss's consequence.
        read_to_end(Pieces(vec![b"ERROR x: Caught rendering error: Out of", b" Memory\nERROR x: Caught DeviceLost error: Unknown\n"]), &lost, &memory);
        assert!(memory.load(Ordering::SeqCst) && lost.load(Ordering::SeqCst));
        let (lost, memory) = (AtomicBool::new(false), AtomicBool::new(false));
        read_to_end(Pieces(vec![b"Caught DeviceLost error: Unknown\nCaught rendering error: Out of Memory\n"]), &lost, &memory);
        assert!(!memory.load(Ordering::SeqCst) && lost.load(Ordering::SeqCst));
        let e = Ended { status: Err("x".into()), device_lost: true, overlay: None, out_of_memory: true, output_ended: true };
        assert!(e.message(None).unwrap().contains("ran out of memory"));
        assert!(says_device_lost(b"ERROR render: DeviceLost GPU error, the game stops: x"));
    }

    /// #9767: a crash inside an overlay is told in the engine's words, also when the line comes
    /// in pieces and the device was lost after it; any other output names none.
    #[test]
    fn a_crash_inside_an_overlay_is_named() {
        struct Bytes(Vec<u8>);
        impl Read for Bytes {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.0.len().min(7).min(buf.len());
                buf[..n].copy_from_slice(&self.0[..n]);
                self.0.drain(..n);
                Ok(n)
            }
        }
        let read = |text: &str| {
            let (said, lost, memory) = (Arc::new(Mutex::new(None)), AtomicBool::new(false), AtomicBool::new(false));
            assert_eq!(read_to_end(OverlaySaid::new(Bytes(text.as_bytes().to_vec()), said.clone()), &lost, &memory), text.len() as u64);
            let overlay = said.lock().unwrap().take();
            Ended { status: Err("x".into()), device_lost: lost.load(Ordering::SeqCst), overlay, out_of_memory: memory.load(Ordering::SeqCst), output_ended: true }
        };
        let line = format!("{OVERLAY_MARKER}ReShade, in reshade64.dll. NVForever does not support ReShade");
        let e = read(&format!("INFO a\nnative crash, exception 0xC0000005\n{line}\r\nERROR x: Caught DeviceLost error: Unknown\n"));
        assert!(e.device_lost);
        assert_eq!(e.message(None).unwrap(), "The game crashed inside another program's overlay: ReShade, in reshade64.dll. NVForever does not support ReShade.");
        // The last line, without its end.
        assert!(read(&line).message(Some(Path::new("logs"))).unwrap().ends_with("ReShade. The game's logs are in logs."));
        assert_eq!(read("INFO overlay loaded in the game: ReShade, in reshade64.dll\n").overlay, None);
        assert_eq!(read(&format!("{}\n", "x".repeat(3 * LINE_AT_MOST))).overlay, None);
    }

    /// The crash report fallback: a lost device's report written since the start counts; an
    /// older one, another panic's, or a file that is not a crash report does not.
    #[test]
    fn crash_report_fallback() {
        let dir = std::env::temp_dir().join(format!("nvf-launcher-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let since = SystemTime::now() - Duration::from_secs(5);
        std::fs::write(dir.join("crash-1-1.txt"), "NVForever crashed (panic)\nmessage: index out of bounds\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "message: graphics device lost: x\n").unwrap();
        assert!(!crash_report_says_lost(&dir, since));
        std::fs::write(dir.join("crash-2-1.txt"), "NVForever crashed (panic)\nthread: the graphics driver\nmessage: graphics device lost: Unknown\n").unwrap();
        assert!(crash_report_says_lost(&dir, since));
        // Written before the start: an earlier run's.
        assert!(!crash_report_says_lost(&dir, SystemTime::now() + Duration::from_secs(60)));
        assert!(!crash_report_says_lost(&dir.join("missing"), since));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
