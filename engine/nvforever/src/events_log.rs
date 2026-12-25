//! Structured events (docs/design/player-reports.md §4.1): beside the run log,
//! `<home>\logs\events-<UTC time>-<pid>.jsonl` gets every log event at `info` and above as
//! one JSON line, so a tool (or the reports' server) can group and filter what the run log
//! says in prose:
//!
//! ```json
//! {"t":81234,"frame":4711,"level":"WARN","target":"nvf_play::doors","msg":"…","fields":{"form":"0001A2B3"},
//!  "where":"WastelandNV cell -3,-1 Goodsprings, position …","hour":13.2,"state":"playing"}
//! ```
//!
//! - `t`: milliseconds since the start; `frame`: frames since the start ([`note_context`]).
//! - `fields`: the event's own fields besides `message` (engine code that logs with fields,
//!   `warn!(form = %id, "…")`, gets them here as they are); absent when there are none.
//! - `where`, `hour`, `state`: where the camera is (crash.rs `place_text`), the game hour
//!   and the game state (menu, loading, playing, dialogue, vats, pipboy, paused, viewer);
//!   absent until known.
//! - A line that comes again at once (same level, target, message and fields) is counted,
//!   not written again: the next different line is preceded by `{"repeated":N}`.
//!
//! Local, opted in or not, as the run log (§4: useful in `<home>\logs` to anyone); not sent.
//! Text is redacted as the run log is (crash.rs `redact`). Bounded: [`MAX_BYTES`] a run, then
//! one line saying the rest was left out. The last [`crate::crash::KEEP_LOGS`] are kept.

use bevy::log::tracing_subscriber::{layer::Context, Layer};
use bevy::log::{tracing, BoxedLayer};
use bevy::prelude::*;
use serde_json::{Map, Value};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{fence, AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::Instant;

/// The most one run's events file grows to [our choice: a run log rarely passes a few MiB].
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;

struct EventsFile {
    out: BufWriter<std::fs::File>,
    bytes: u64,
    /// The last line written (without `t`, `frame` and context) and how often it came again.
    last: String,
    repeats: u64,
    /// Events written, a repeat counting once.
    events: u64,
    full: bool,
    /// The most this file grows to ([`MAX_BYTES`]; smaller in tests).
    cap: u64,
}

impl EventsFile {
    fn new(f: std::fs::File, cap: u64) -> Self {
        Self { out: BufWriter::new(f), bytes: 0, last: String::new(), repeats: 0, events: 0, full: false, cap }
    }
}

/// The events file and when it needs a flush.
///
/// A frame's end ([`note_context`]) used to lock the file and flush it every frame. Another
/// thread holds the lock while it writes a line, and that write can reach the disk (a full
/// buffer, a warning's flush). The main thread then waited behind that thread's disk I/O, or
/// did its own: `note_context` took 873 ms, 315 ms and 124 ms in three frames of a modded
/// scene whose logs folder was a redirected Documents path [observed: Tracy capture; which of
/// the two it was is what the spans below now show].
///
/// Now the frame never waits on the lock and does nothing when nothing is waiting:
///
/// - `dirty`: bytes are in the buffer, not yet handed to the OS. Set only with the file
///   locked, just before it is released (from the buffer itself, so a failed flush stays
///   dirty and is tried again).
/// - `wanted`: a flush is asked for. The frame sets it, then tries the lock once: when it
///   gets it, it flushes; when another thread holds it, that thread flushes before or after
///   it lets go ([`Held`]'s drop, [`Sink::after_release`]).
///
/// The one-frame bound ("a crash loses at most one frame's lines") holds: a line written
/// before a frame's end reaches the OS at that frame's end, or, when the file is held then,
/// as soon as the holdings going on at that moment end, by whichever thread ends them. Under
/// a disk stall that is the moment the stalled write finishes, the same moment the old code's
/// flush could start; the frame just no longer waits for it. The race (a holder checks
/// `wanted` just before the frame sets it, and lets go just after the frame's try fails) is
/// closed by the order of the steps, see [`Sink::after_release`].
struct Sink {
    file: Mutex<Option<EventsFile>>,
    dirty: AtomicBool,
    wanted: AtomicBool,
}

/// What a frame's end did with the file ([`Sink::frame_flush`]).
#[derive(Debug, PartialEq, Eq)]
enum FrameFlush {
    /// Nothing was waiting.
    Clean,
    /// This thread is already inside the file (a log line from within a write).
    Skipped,
    /// Flushed here.
    Flushed,
    /// Another thread holds the file; it flushes when it lets go.
    Handed,
}

/// The file, locked by this thread. Letting go of it settles a flush asked for meanwhile.
struct Held<'a> {
    sink: &'a Sink,
    guard: Option<MutexGuard<'a, Option<EventsFile>>>,
}

impl Held<'_> {
    fn file(&mut self) -> Option<&mut EventsFile> {
        self.guard.as_deref_mut()?.as_mut()
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Some(mut guard) = self.guard.take() {
            if let Some(file) = guard.as_mut() {
                self.sink.settle(file);
            }
            drop(guard);
        }
        self.sink.after_release();
        WRITING.with(|w| w.set(false));
    }
}

impl Sink {
    const fn new() -> Self {
        Self { file: Mutex::new(None), dirty: AtomicBool::new(false), wanted: AtomicBool::new(false) }
    }

    /// Locks the file for this thread: waiting its turn when `wait`, else only if it is free.
    /// `None` when this thread already holds it ([`WRITING`]), or it is busy and not `wait`.
    fn enter(&self, wait: bool) -> Option<Held<'_>> {
        if WRITING.with(std::cell::Cell::get) {
            return None;
        }
        WRITING.with(|w| w.set(true));
        let guard = match self.file.try_lock() {
            Ok(g) => g,
            // A panic while a lock was held must not stop the log.
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) if wait => {
                let _span = info_span!("events_log::file_lock_wait").entered();
                self.file.lock().unwrap_or_else(|e| e.into_inner())
            }
            Err(TryLockError::WouldBlock) => {
                WRITING.with(|w| w.set(false));
                return None;
            }
        };
        Some(Held { sink: self, guard: Some(guard) })
    }

    /// Runs `f` with the file locked, unless this thread already holds it (then `None`). Other
    /// threads wait their turn: the lock is held only for one line's write.
    fn with_file<R>(&self, f: impl FnOnce(&mut EventsFile) -> R) -> Option<R> {
        let mut held = self.enter(true)?;
        let r = held.file().map(f);
        drop(held);
        r
    }

    /// With the file locked, just before letting go: a flush asked for is done, and `dirty`
    /// says whether bytes are still waiting.
    fn settle(&self, file: &mut EventsFile) {
        if self.wanted.load(Ordering::SeqCst) {
            // Cleared before the flush, so a request that comes during it stays asked for
            // and is seen after the release ([`Sink::after_release`]).
            self.wanted.store(false, Ordering::SeqCst);
            let _ = flush_out(&mut file.out);
        }
        self.dirty.store(!file.out.buffer().is_empty(), Ordering::Release);
    }

    /// After letting go of the file: a flush asked for while it was held is done now, by
    /// this thread when the file is free, else left to the thread that has it.
    ///
    /// Both sides do a write, a SeqCst fence, then a read: the frame (and a thread passing a
    /// request on, below) sets `wanted`, then tries the lock; a holder unlocks, then reads
    /// `wanted`. With a fence between on both sides, at least one sees the other's write
    /// [documented: the C++/Rust memory model's rule for SeqCst fences, the store-buffering
    /// case; it assumes the mutex's lock state is an atomic in memory, as std's are]. So the
    /// frame either gets the lock, or the holder it found sees `wanted` after unlocking. That
    /// holder then asks in turn, the same way; the request is passed from holder to holder
    /// until one gets the file free, and none is lost in between.
    fn after_release(&self) {
        loop {
            fence(Ordering::SeqCst);
            if !self.wanted.load(Ordering::SeqCst) {
                return;
            }
            // Ask again in this thread's name, so the next holder sees it as the frame's
            // holder did (the order above).
            self.wanted.store(true, Ordering::SeqCst);
            fence(Ordering::SeqCst);
            let mut guard = match self.file.try_lock() {
                Ok(g) => g,
                Err(TryLockError::Poisoned(e)) => e.into_inner(),
                Err(TryLockError::WouldBlock) => return,
            };
            match guard.as_mut() {
                Some(file) => self.settle(file),
                None => self.wanted.store(false, Ordering::SeqCst),
            }
            drop(guard);
            // A request may have come while this thread held it: loop.
        }
    }

    /// A frame's end: hands the frame's lines to the OS, without waiting on the lock.
    fn frame_flush(&self) -> FrameFlush {
        if WRITING.with(std::cell::Cell::get) {
            return FrameFlush::Skipped;
        }
        // A line written before this frame's end set `dirty` before its writer let go, which
        // happened before this (the schedule orders the systems), so it is seen here.
        if !self.dirty.load(Ordering::Acquire) {
            return FrameFlush::Clean;
        }
        self.wanted.store(true, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        match self.enter(false) {
            // Its drop sees `wanted` and flushes (`settle`).
            Some(held) => {
                drop(held);
                FrameFlush::Flushed
            }
            None => {
                let _span = info_span!("events_log::flush_handed_off").entered();
                FrameFlush::Handed
            }
        }
    }

    /// At a panic and at exit: the pending `{"repeated":N}` line, then a flush, waiting for
    /// the lock. The events written so far, when the file could be reached.
    fn finish(&self) -> Option<u64> {
        self.with_file(|f| {
            if f.repeats > 0 {
                let _ = write_out(&mut f.out, format!("{{\"repeated\":{}}}\n", f.repeats).as_bytes());
                f.repeats = 0;
                f.last.clear();
            }
            let _ = flush_out(&mut f.out);
            f.events
        })
    }
}

/// Writes `bytes` into the buffer; a span when they reach the OS (the buffer is full).
fn write_out(out: &mut BufWriter<std::fs::File>, bytes: &[u8]) -> std::io::Result<()> {
    if out.buffer().len() + bytes.len() > out.capacity() {
        let _span = info_span!("events_log::write").entered();
        out.write_all(bytes)
    } else {
        out.write_all(bytes)
    }
}

/// Hands the buffer to the OS. An empty buffer is left alone: `File`'s own flush does
/// nothing [documented: std's `impl Write for File`].
fn flush_out(out: &mut BufWriter<std::fs::File>) -> std::io::Result<()> {
    if out.buffer().is_empty() {
        return Ok(());
    }
    let _span = info_span!("events_log::flush").entered();
    out.flush()
}

static SINK: Sink = Sink::new();
static PATH: OnceLock<PathBuf> = OnceLock::new();
static FRAME: AtomicU64 = AtomicU64::new(0);
/// The game hour (×100, `u64::MAX` unknown) and state of the last frame.
static HOUR: AtomicU64 = AtomicU64::new(u64::MAX);
/// The game states events name; [`STATE`] is an index into it (no lock for the threads that
/// log to read it).
const STATES: [&str; 9] = ["", "loading", "vats", "pipboy", "paused", "menu", "dialogue", "playing", "viewer"];
static STATE: AtomicU8 = AtomicU8::new(0);

thread_local! {
    /// This thread is writing to the file now: an event it logs meanwhile (a panic inside a
    /// write, the panic hook's own lines) is left out rather than wait on itself.
    static WRITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with the events file locked ([`Sink::with_file`]).
fn with_file<R>(f: impl FnOnce(&mut EventsFile) -> R) -> Option<R> {
    SINK.with_file(f)
}

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// Opens this run's events file in the logs folder `dir` (crash.rs `install`).
pub fn install(dir: &Path, stamp: &str) {
    start();
    let path = dir.join(format!("events-{stamp}-{}.jsonl", std::process::id()));
    if let Err(e) = fnv_install::guard_write(&path, None) {
        eprintln!("events log: not written ({e})");
        return;
    }
    match std::fs::File::create(&path) {
        Ok(f) => {
            *SINK.file.lock().unwrap_or_else(|e| e.into_inner()) = Some(EventsFile::new(f, MAX_BYTES));
            let _ = PATH.set(path);
        }
        Err(e) => eprintln!("events log: {}: {e}", crate::crash::redact(&path.display().to_string())),
    }
}

/// This run's events file, if one is written.
pub fn path() -> Option<&'static Path> {
    PATH.get().map(PathBuf::as_path)
}

/// The game state and hour of the last frame, as events say them (reports' anomaly events
/// use the same).
pub fn context() -> (Option<f32>, &'static str) {
    let h = HOUR.load(Ordering::Relaxed);
    let hour = (h != u64::MAX).then_some(h as f32 / 100.0);
    (hour, STATES.get(usize::from(STATE.load(Ordering::Relaxed))).copied().unwrap_or(""))
}

/// The Pip-Boy, VATS and the pause menu, for the game state.
type Menus<'w> = (Option<Res<'w, nvf_play::pipboy::PipBoy>>, Option<Res<'w, nvf_play::vats_mode::VatsMode>>, Option<Res<'w, nvf_play::pause::Paused>>);

/// Each frame: the frame count, the game hour and state for the events of the next frame;
/// the file is flushed so a crash loses at most one frame's lines. The flush never waits on
/// another thread's write and is skipped when nothing was written ([`Sink`]).
pub fn note_context(loading: Option<Res<nvf_play::loading::Loading>>, state: Option<Res<State<nvf_play::PlayState>>>, menus: Menus, sim: Option<Res<nvf_play::sim::SimState>>) {
    FRAME.fetch_add(1, Ordering::Relaxed);
    let (pip, vats, paused) = menus;
    let hour = {
        let _span = info_span!("events_log::game_hour").entered();
        sim.as_ref().map(|s| nvf_play::music::game_hour(s))
    };
    HOUR.store(hour.map_or(u64::MAX, |h| (h * 100.0).round() as u64), Ordering::Relaxed);
    let now = if loading.as_ref().is_some_and(|l| l.active()) {
        "loading"
    } else if vats.as_ref().is_some_and(|v| v.active()) {
        "vats"
    } else if pip.as_ref().is_some_and(|p| p.open()) {
        "pipboy"
    } else if paused.as_ref().is_some_and(|p| p.0) {
        "paused"
    } else {
        match state.as_ref().map(|s| *s.get()) {
            Some(nvf_play::PlayState::Menu) => "menu",
            Some(nvf_play::PlayState::Dialogue) => "dialogue",
            Some(nvf_play::PlayState::Loading) => "loading",
            Some(nvf_play::PlayState::Playing) => "playing",
            None => "viewer",
        }
    };
    let code = STATES.iter().position(|s| *s == now);
    debug_assert!(code.is_some(), "game state {now:?} missing from STATES");
    STATE.store(code.unwrap_or(0) as u8, Ordering::Relaxed);
    SINK.frame_flush();
}

/// The message and the other fields of an event.
#[derive(Default)]
struct Fields {
    msg: String,
    rest: Map<String, Value>,
}

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let text = format!("{value:?}");
        if field.name() == "message" {
            self.msg = text;
        } else {
            self.rest.insert(field.name().to_string(), Value::from(text));
        }
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.msg = value.to_string();
        } else {
            self.rest.insert(field.name().to_string(), Value::from(value));
        }
    }
    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.rest.insert(field.name().to_string(), Value::from(value));
    }
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.rest.insert(field.name().to_string(), Value::from(value));
    }
    fn record_f64(&mut self, field: &tracing::field::Field, value: f64) {
        self.rest.insert(field.name().to_string(), Value::from(value));
    }
    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.rest.insert(field.name().to_string(), Value::from(value));
    }
}

/// The part of a line that says what happened (compared to fold repeats).
fn body(level: &str, target: &str, f: &Fields) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("level".into(), Value::from(level));
    m.insert("target".into(), Value::from(target));
    m.insert("msg".into(), Value::from(crate::crash::redact(&f.msg).into_owned()));
    if !f.rest.is_empty() {
        let rest = f.rest.iter().map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.clone(), |s| Value::from(crate::crash::redact(s).into_owned())))).collect();
        m.insert("fields".into(), Value::Object(rest));
    }
    m
}

/// The line to write for an event: `t`, `frame`, then `body`, then the context.
fn line(t_ms: u64, frame: u64, body: Map<String, Value>, place: &str, hour: Option<f32>, state: &str) -> String {
    let mut m = Map::new();
    m.insert("t".into(), Value::from(t_ms));
    m.insert("frame".into(), Value::from(frame));
    m.extend(body);
    if !place.is_empty() {
        m.insert("where".into(), Value::from(place));
    }
    if let Some(h) = hour {
        m.insert("hour".into(), Value::from((f64::from(h) * 10.0).round() / 10.0));
    }
    if !state.is_empty() {
        m.insert("state".into(), Value::from(state));
    }
    Value::Object(m).to_string()
}

/// What to write for an event whose `body` text is `key`: nothing (a repeat, counted), or the
/// line after a `{"repeated":N}` line for the one before it.
fn fold(f: &mut EventsFile, key: String, line: impl FnOnce() -> String) -> Option<String> {
    if key == f.last {
        f.repeats += 1;
        return None;
    }
    let note = (f.repeats > 0).then(|| format!("{{\"repeated\":{}}}\n", f.repeats));
    f.last = key;
    f.repeats = 0;
    Some(note.unwrap_or_default() + &line() + "\n")
}

struct EventsLayer;

impl<S: tracing::Subscriber> Layer<S> for EventsLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        // info and up (§4.1); `[Log]`'s debug and trace stay in the run log.
        if *meta.level() > tracing::Level::INFO {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let body = body(meta.level().as_str(), meta.target(), &fields);
        let key = Value::Object(body.clone()).to_string();
        let t_ms = start().elapsed().as_millis() as u64;
        let frame = FRAME.load(Ordering::Relaxed);
        let (hour, state) = context();
        let place = crate::crash::place_text();
        let urgent = *meta.level() <= tracing::Level::WARN;
        with_file(|f| append(f, key, t_ms, frame, urgent, || line(t_ms, frame, body, &place, hour, state)));
    }
}

/// Writes an event whose `body` text is `key` into `f`: folded ([`fold`]), within the cap,
/// and flushed at once when `urgent` (a warning or an error).
fn append(f: &mut EventsFile, key: String, t_ms: u64, frame: u64, urgent: bool, line: impl FnOnce() -> String) {
    if f.full {
        return;
    }
    let Some(text) = fold(f, key, line) else { return };
    if f.bytes + text.len() as u64 > f.cap {
        f.full = true;
        let note = format!("{{\"t\":{t_ms},\"frame\":{frame},\"level\":\"WARN\",\"target\":\"nvforever::events_log\",\"msg\":\"events file full ({} MiB): the rest of this run is in the run log only\"}}\n", f.cap >> 20);
        let _ = write_out(&mut f.out, note.as_bytes());
        let _ = flush_out(&mut f.out);
        return;
    }
    f.bytes += text.len() as u64;
    f.events += 1;
    let _ = write_out(&mut f.out, text.as_bytes());
    if urgent {
        let _ = flush_out(&mut f.out);
    }
}

/// The layer, for the log plugin (crash.rs `file_layer`), when the file is open.
pub fn layer() -> Option<BoxedLayer> {
    PATH.get().is_some().then(|| Box::new(EventsLayer) as BoxedLayer)
}

/// Flushed at a panic and at exit (crash.rs). Returns the events written so far, when the
/// file could be reached.
pub fn flush() -> Option<u64> {
    SINK.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::time::Duration;

    fn file() -> EventsFile {
        EventsFile::new(tempfile_like(), MAX_BYTES)
    }

    /// A sink of its own (not the global one, so tests run side by side) on a file named
    /// after `name`.
    fn sink(name: &str, cap: u64) -> (Sink, PathBuf) {
        let p = std::env::temp_dir().join(format!("nvf-events-test-{name}-{}.jsonl", std::process::id()));
        let s = Sink::new();
        *s.file.lock().unwrap() = Some(EventsFile::new(std::fs::File::create(&p).unwrap(), cap));
        (s, p)
    }

    /// What is on disk (what reached the OS), not what waits in the buffer.
    fn on_disk(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    fn info(s: &Sink, key: &str, text: &str) {
        s.with_file(|f| append(f, key.into(), 0, 0, false, || text.into())).unwrap();
    }

    #[test]
    fn a_frame_flushes_only_what_was_written() {
        let (s, p) = sink("dirty", MAX_BYTES);
        assert_eq!(s.frame_flush(), FrameFlush::Clean);
        info(&s, "a", "A");
        assert_eq!(on_disk(&p), "", "an info line waits in the buffer");
        assert!(s.dirty.load(Ordering::Acquire));
        assert_eq!(s.frame_flush(), FrameFlush::Flushed);
        assert_eq!(on_disk(&p), "A\n");
        assert!(!s.dirty.load(Ordering::Acquire));
        assert_eq!(s.frame_flush(), FrameFlush::Clean);
        // A repeat writes nothing, so leaves nothing to flush.
        info(&s, "a", "A");
        assert_eq!(s.frame_flush(), FrameFlush::Clean);
        // A warning is flushed as it is written.
        s.with_file(|f| append(f, "w".into(), 0, 0, true, || "W".into())).unwrap();
        assert_eq!(on_disk(&p), "A\n{\"repeated\":1}\nW\n");
        assert_eq!(s.frame_flush(), FrameFlush::Clean);
        // Inside a write (a line logged from within it), the frame leaves the file alone.
        s.with_file(|_| assert_eq!(s.frame_flush(), FrameFlush::Skipped)).unwrap();
        drop(s);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_held_file_does_not_hold_up_the_frame() {
        let (s, p) = sink("held", MAX_BYTES);
        info(&s, "a", "A");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let s = &s;
            let holder = scope.spawn(move || {
                s.with_file(|f| {
                    append(f, "b".into(), 0, 0, false, || "B".into());
                    tx.send(()).unwrap();
                    // A slow disk under another thread's write.
                    std::thread::sleep(Duration::from_millis(500));
                })
            });
            rx.recv().unwrap();
            let at = Instant::now();
            assert_eq!(s.frame_flush(), FrameFlush::Handed);
            assert!(at.elapsed() < Duration::from_millis(250), "the frame waited {:?}", at.elapsed());
            assert_eq!(on_disk(&p), "", "nothing reached the OS while the holder has the file");
            holder.join().unwrap().unwrap();
        });
        // The holder flushed when it let go: the frame's line and its own.
        assert_eq!(on_disk(&p), "A\nB\n");
        assert!(!s.dirty.load(Ordering::Acquire) && !s.wanted.load(Ordering::SeqCst));
        assert_eq!(s.frame_flush(), FrameFlush::Clean);
        drop(s);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn finishing_writes_the_pending_repeat() {
        let (s, p) = sink("finish", MAX_BYTES);
        for _ in 0..3 {
            info(&s, "a", "A");
        }
        assert_eq!(s.finish(), Some(1));
        assert_eq!(on_disk(&p), "A\n{\"repeated\":2}\n");
        assert!(!s.dirty.load(Ordering::Acquire));
        drop(s);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn a_full_file_says_so_once_and_takes_no_more() {
        let (s, p) = sink("full", 6);
        info(&s, "a", "AAAA");
        info(&s, "a", "AAAA");
        // `{"repeated":1}` and `B` pass the cap of 6 bytes.
        info(&s, "b", "B");
        info(&s, "c", "C");
        assert_eq!(s.finish(), Some(1));
        let text = on_disk(&p);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(lines[0], "AAAA");
        let v: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(v["level"], "WARN");
        assert!(v["msg"].as_str().unwrap().starts_with("events file full"));
        drop(s);
        let _ = std::fs::remove_file(p);
    }

    fn tempfile_like() -> std::fs::File {
        let p = std::env::temp_dir().join(format!("nvf-events-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::File::create(p).unwrap()
    }

    #[test]
    fn a_line_has_its_fields_and_context() {
        let mut f = Fields { msg: "door locked".into(), ..Default::default() };
        f.rest.insert("form".into(), Value::from("0001A2B3"));
        let l = line(1500, 90, body("WARN", "nvf_play::doors", &f), "WastelandNV cell 0,0", Some(13.25), "playing");
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["t"], 1500);
        assert_eq!(v["frame"], 90);
        assert_eq!(v["level"], "WARN");
        assert_eq!(v["target"], "nvf_play::doors");
        assert_eq!(v["msg"], "door locked");
        assert_eq!(v["fields"]["form"], "0001A2B3");
        assert_eq!(v["where"], "WastelandNV cell 0,0");
        assert_eq!(v["hour"], 13.3);
        assert_eq!(v["state"], "playing");
        // Before the camera has a place: no context keys, no empty fields.
        let v: Value = serde_json::from_str(&line(0, 0, body("INFO", "x", &Fields { msg: "m".into(), ..Default::default() }), "", None, "")).unwrap();
        assert!(v.get("where").is_none() && v.get("hour").is_none() && v.get("state").is_none() && v.get("fields").is_none());
    }

    #[test]
    fn repeats_are_folded() {
        let mut f = file();
        assert_eq!(fold(&mut f, "a".into(), || "A".into()).as_deref(), Some("A\n"));
        assert_eq!(fold(&mut f, "a".into(), || "A".into()), None);
        assert_eq!(fold(&mut f, "a".into(), || "A".into()), None);
        assert_eq!(fold(&mut f, "b".into(), || "B".into()).as_deref(), Some("{\"repeated\":2}\nB\n"));
        assert_eq!(fold(&mut f, "a".into(), || "A".into()).as_deref(), Some("A\n"));
    }
}
