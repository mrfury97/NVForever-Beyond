//! Loading a theme's background picture off the UI thread (docs/design/launcher-custom-themes.md,
//! "Background"; #7077) [design].
//!
//! One long-lived coordinator thread owns the clocks and the bookkeeping. Each file read runs on
//! its own short-lived reader thread, so a file that never answers (a dropped network share)
//! stalls only that thread; the read times out when no bytes arrive for 10 s. One long-lived
//! decode worker decodes one picture at a time and never waits on a read; a decode running over
//! 60 s is given up and a fresh worker takes the next one. A thread that cannot be stopped is
//! "stuck" until it ends by itself: one per file, four in all, after which reads wait for a
//! restart. Two slots load at once, the theme in use and the editor's draft; a newer request in
//! a slot replaces an older one, whose late result is dropped by its generation.
//!
//! Before a file's picture is decoded the coordinator writes a marker in the launcher's home
//! naming the file; it is removed when the decode ends. A marker left by a launcher that is no
//! longer running means the decode took the process down (an allocation the system refused,
//! which no `catch_unwind` catches): that file is not tried again until it changes or the
//! player asks (Use, Refresh).

use crate::theme_picture::{self as pic, Decoded, Reason, Stamp};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The marker file in the launcher's home (docs/design/install-layout.md).
pub const MARKER: &str = "picture-loading";
/// The most threads left stuck before reads wait for a restart.
pub const MAX_STUCK: usize = 4;

/// Which picture a request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    /// The theme in use.
    InUse,
    /// The theme editor's draft.
    Draft,
}

/// Where a picture's bytes come from.
#[derive(Debug, Clone)]
pub enum Source {
    /// A file: in a theme's folder (`in_place`, where a link is refused) or one the player
    /// picked, which the launcher copies on Save.
    File { path: PathBuf, in_place: bool },
    /// Bytes already read (a picture picked but not saved yet, decoded again).
    Bytes(Arc<Vec<u8>>),
}

/// One picture to load.
#[derive(Debug, Clone)]
pub struct Request {
    pub slot: Slot,
    /// Goes up with every request in the slot; an older one's result is dropped.
    pub generation: u64,
    pub source: Source,
    /// The longest side drawn: the smaller of [`pic::TARGET`] and the graphics card's largest
    /// texture.
    pub max_side: u32,
    /// The player asked for it (Use, Refresh): a file the marker names is tried again.
    pub retry: bool,
}

/// What the loader tells the launcher.
#[derive(Debug)]
pub enum Event {
    /// A file's bytes were read (the editor keeps them for a picture not saved yet).
    Read { slot: Slot, generation: u64, bytes: Arc<Vec<u8>>, stamp: Stamp },
    /// The picture is ready, or why it is not.
    Done { slot: Slot, generation: u64, result: Result<Decoded, Reason> },
    /// A file's stamp now (`None`: gone or not a file), asked for by [`Loader::stat`].
    Stat { path: PathBuf, stamp: Option<Stamp> },
}

/// The clocks (short ones in the tests).
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// A read with no bytes for this long has not answered.
    pub stall: Duration,
    /// A decode running this long is given up.
    pub decode: Duration,
    /// How often the coordinator looks at its clocks.
    pub tick: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing { stall: Duration::from_secs(10), decode: Duration::from_secs(60), tick: Duration::from_millis(100) }
    }
}

type ReadFn = fn(&Path, bool, &mut dyn FnMut()) -> Result<(Vec<u8>, Stamp), Reason>;
type DecodeFn = fn(&[u8], u32) -> Result<Decoded, Reason>;

/// What the loader runs, swapped in the tests.
#[derive(Clone)]
pub struct Config {
    pub timing: Timing,
    /// The launcher's home, where the marker goes (`None`: no marker, as without a home).
    pub home: Option<PathBuf>,
    pub read: ReadFn,
    pub decode: DecodeFn,
}

impl Config {
    pub fn new(home: Option<PathBuf>) -> Config {
        Config { timing: Timing::default(), home, read: pic::read_file_with, decode: pic::decode }
    }
}

/// The marker's file, the picture it names and that picture's stamp, written as lines: the
/// process id, the path, the length, the change time (seconds and nanoseconds since 1970, or
/// `-`).
fn marker_text(path: &Path, stamp: &Stamp) -> String {
    let time = stamp
        .modified
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or("-".to_string(), |d| format!("{}.{:09}", d.as_secs(), d.subsec_nanos()));
    format!("{}\n{}\n{}\n{}\n", std::process::id(), path.display(), stamp.len, time)
}

fn parse_marker(text: &str) -> Option<(u32, PathBuf, Stamp)> {
    let mut lines = text.lines();
    let pid = lines.next()?.parse().ok()?;
    let path = PathBuf::from(lines.next()?);
    let len = lines.next()?.parse().ok()?;
    let modified = match lines.next()? {
        "-" => None,
        t => {
            let (s, n) = t.split_once('.')?;
            Some(std::time::UNIX_EPOCH + Duration::new(s.parse().ok()?, n.parse().ok()?))
        }
    };
    Some((pid, path, Stamp { len, modified }))
}

/// The picture a marker left at start names, when the launcher that wrote it no longer runs
/// (another launcher on the same home may be decoding it right now).
pub fn left_marker(home: &Path) -> Option<(PathBuf, Stamp)> {
    let (pid, path, stamp) = parse_marker(&std::fs::read_to_string(home.join(MARKER)).ok()?)?;
    (pid != std::process::id() && !crate::fomod::process_alive(pid)).then_some((path, stamp))
}

/// Removes this launcher's own marker (on exit and when the game starts); a marker another
/// running launcher wrote is left.
pub fn clear_marker(home: &Path) {
    let file = home.join(MARKER);
    if let Some((pid, ..)) = std::fs::read_to_string(&file).ok().as_deref().and_then(parse_marker) {
        if pid == std::process::id() {
            let _ = std::fs::remove_file(file);
        }
    }
}

enum Msg {
    Load(Request),
    Cancel(Slot, u64),
    Stat(PathBuf, bool),
    Progress(u64),
    Read(u64, Result<(Vec<u8>, Stamp), Reason>),
    Stated(u64, PathBuf, Option<Stamp>),
    Decoded(u64, Result<Decoded, Reason>),
    Stop,
}

/// The files open by the loader's threads, counted per path (Windows cannot rename or trash a
/// folder holding one).
type Open = Arc<Mutex<HashMap<PathBuf, usize>>>;

/// Marks `path` open while it lives.
struct OpenGuard(Open, PathBuf);

impl OpenGuard {
    fn new(open: &Open, path: &Path) -> OpenGuard {
        *open.lock().unwrap_or_else(|e| e.into_inner()).entry(path.to_path_buf()).or_default() += 1;
        OpenGuard(open.clone(), path.to_path_buf())
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = m.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.1);
            }
        }
    }
}

/// The launcher's handle on the loader threads.
pub struct Loader {
    tx: Sender<Msg>,
    events: Receiver<Event>,
    #[cfg_attr(not(any(windows, test)), expect(dead_code, reason = "only Windows refuses to rename or bin a folder with a file open"))]
    open: Open,
}

impl Loader {
    /// Starts the coordinator; `repaint` is called whenever an event waits (egui's
    /// `request_repaint`).
    pub fn start(config: Config, skip: Option<(PathBuf, Stamp)>, repaint: impl Fn() + Send + 'static) -> Loader {
        let (tx, rx) = channel();
        let (etx, events) = channel();
        let open: Open = Arc::default();
        let mut c = Coordinator {
            config,
            tx: tx.clone(),
            events: etx,
            repaint: Box::new(repaint),
            open: open.clone(),
            latest: HashMap::new(),
            reads: HashMap::new(),
            stuck_reads: HashMap::new(),
            stats: HashMap::new(),
            queue: VecDeque::new(),
            running: None,
            worker: None,
            stuck_decodes: HashSet::new(),
            next_id: 0,
            skip,
        };
        std::thread::Builder::new()
            .name("theme-pictures".into())
            .spawn(move || c.run(rx))
            .expect("the theme picture thread starts");
        Loader { tx, events, open }
    }

    /// Loads a picture into its slot, replacing what the slot was loading.
    pub fn load(&self, request: Request) {
        let _ = self.tx.send(Msg::Load(request));
    }

    /// Drops the slot's work older than `generation` (the editor closed, the theme switched).
    pub fn cancel(&self, slot: Slot, generation: u64) {
        let _ = self.tx.send(Msg::Cancel(slot, generation));
    }

    /// Asks for a file's stamp, answered by [`Event::Stat`] (on a thread of its own: a dropped
    /// drive cannot stall the window).
    pub fn stat(&self, path: PathBuf, in_place: bool) {
        let _ = self.tx.send(Msg::Stat(path, in_place));
    }

    /// What has happened since the last call.
    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Whether one of the loader's threads has a file under `folder` open.
    #[cfg(any(windows, test))]
    pub fn reading_under(&self, folder: &Path) -> bool {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).keys().any(|p| p.starts_with(folder))
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

struct Reading {
    slot: Slot,
    generation: u64,
    path: PathBuf,
    max_side: u32,
    retry: bool,
    last: Instant,
}

struct Job {
    slot: Slot,
    generation: u64,
    bytes: Arc<Vec<u8>>,
    max_side: u32,
    /// The file and stamp the marker names while it decodes.
    file: Option<(PathBuf, Stamp)>,
}

struct Running {
    id: u64,
    slot: Slot,
    generation: u64,
    started: Instant,
    marked: bool,
}

struct Coordinator {
    config: Config,
    tx: Sender<Msg>,
    events: Sender<Event>,
    repaint: Box<dyn Fn() + Send>,
    open: Open,
    /// The newest generation asked for in each slot.
    latest: HashMap<Slot, u64>,
    reads: HashMap<u64, Reading>,
    /// Reads that timed out and still run, by path.
    stuck_reads: HashMap<u64, PathBuf>,
    /// Stat threads, with when they started (one running past the stall time counts as stuck).
    stats: HashMap<u64, Instant>,
    /// Decodes waiting, at most one per slot.
    queue: VecDeque<Job>,
    running: Option<Running>,
    worker: Option<Sender<(u64, Job)>>,
    /// Decodes given up that still run.
    stuck_decodes: HashSet<u64>,
    next_id: u64,
    skip: Option<(PathBuf, Stamp)>,
}

impl Coordinator {
    fn run(&mut self, rx: Receiver<Msg>) {
        loop {
            match rx.recv_timeout(self.config.timing.tick) {
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(m) => self.handle(m),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.clocks();
            self.start_decode();
        }
        if self.running.as_ref().is_some_and(|r| r.marked) {
            self.unmark();
        }
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn current(&self, slot: Slot, generation: u64) -> bool {
        self.latest.get(&slot).is_none_or(|&g| generation >= g)
    }

    fn send(&self, e: Event) {
        let _ = self.events.send(e);
        (self.repaint)();
    }

    fn done(&self, slot: Slot, generation: u64, result: Result<Decoded, Reason>) {
        if self.current(slot, generation) {
            self.send(Event::Done { slot, generation, result });
        }
    }

    fn stuck(&self) -> usize {
        let late_stats = self.stats.values().filter(|t| t.elapsed() > self.config.timing.stall).count();
        self.stuck_reads.len() + self.stuck_decodes.len() + late_stats
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Load(r) => self.load(r),
            Msg::Cancel(slot, generation) => {
                self.latest.insert(slot, generation);
                self.queue.retain(|j| j.slot != slot || j.generation >= generation);
            }
            Msg::Stat(path, in_place) => {
                let id = self.id();
                self.stats.insert(id, Instant::now());
                let (tx, open) = (self.tx.clone(), self.open.clone());
                let spawned = std::thread::Builder::new().name("theme-picture-stat".into()).spawn(move || {
                    let _g = OpenGuard::new(&open, &path);
                    let stamp = pic::stamp(&path, in_place);
                    let _ = tx.send(Msg::Stated(id, path.clone(), stamp));
                });
                if spawned.is_err() {
                    self.stats.remove(&id);
                }
            }
            Msg::Progress(id) => {
                if let Some(r) = self.reads.get_mut(&id) {
                    r.last = Instant::now();
                }
            }
            Msg::Read(id, result) => {
                if self.stuck_reads.remove(&id).is_some() {
                    return;
                }
                let Some(r) = self.reads.remove(&id) else { return };
                if !self.current(r.slot, r.generation) {
                    return;
                }
                match result {
                    Err(e) => self.done(r.slot, r.generation, Err(e)),
                    Ok((bytes, stamp)) => {
                        let file = (r.path.clone(), stamp);
                        if !r.retry && self.skip.as_ref() == Some(&file) {
                            self.done(r.slot, r.generation, Err(Reason::NotTried));
                            return;
                        }
                        if r.retry && self.skip.as_ref().is_some_and(|s| s.0 == r.path) {
                            self.skip = None;
                        }
                        let bytes = Arc::new(bytes);
                        self.send(Event::Read { slot: r.slot, generation: r.generation, bytes: bytes.clone(), stamp });
                        self.queue_job(Job { slot: r.slot, generation: r.generation, bytes, max_side: r.max_side, file: Some(file) });
                    }
                }
            }
            Msg::Stated(id, path, stamp) => {
                self.stats.remove(&id);
                self.send(Event::Stat { path, stamp });
            }
            Msg::Decoded(id, result) => {
                if self.stuck_decodes.remove(&id) {
                    return;
                }
                let Some(r) = self.running.take_if(|r| r.id == id) else { return };
                if r.marked {
                    self.unmark();
                }
                self.done(r.slot, r.generation, result);
            }
            Msg::Stop => {}
        }
    }

    fn load(&mut self, r: Request) {
        self.latest.insert(r.slot, r.generation);
        self.queue.retain(|j| j.slot != r.slot);
        match r.source {
            Source::Bytes(bytes) => self.queue_job(Job { slot: r.slot, generation: r.generation, bytes, max_side: r.max_side, file: None }),
            Source::File { path, in_place } => {
                let path_stuck = self.stuck_reads.values().any(|p| *p == path);
                if path_stuck || self.stuck() >= MAX_STUCK {
                    let why = if r.retry || !path_stuck { Reason::StillReading } else { Reason::NoAnswer };
                    self.done(r.slot, r.generation, Err(why));
                    return;
                }
                let id = self.id();
                self.reads.insert(
                    id,
                    Reading { slot: r.slot, generation: r.generation, path: path.clone(), max_side: r.max_side, retry: r.retry, last: Instant::now() },
                );
                let (tx, open, read) = (self.tx.clone(), self.open.clone(), self.config.read);
                let spawned = std::thread::Builder::new().name("theme-picture-read".into()).spawn(move || {
                    let _g = OpenGuard::new(&open, &path);
                    let progress_tx = tx.clone();
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        read(&path, in_place, &mut || {
                            let _ = progress_tx.send(Msg::Progress(id));
                        })
                    }))
                    .unwrap_or(Err(Reason::Crashed));
                    let _ = tx.send(Msg::Read(id, result));
                });
                if spawned.is_err() {
                    self.reads.remove(&id);
                    self.done(r.slot, r.generation, Err(Reason::Crashed));
                }
            }
        }
    }

    fn queue_job(&mut self, job: Job) {
        self.queue.retain(|j| j.slot != job.slot);
        self.queue.push_back(job);
    }

    /// Times out reads that stopped answering and decodes that run too long.
    fn clocks(&mut self) {
        let stall = self.config.timing.stall;
        let late: Vec<u64> = self.reads.iter().filter(|(_, r)| r.last.elapsed() > stall).map(|(&id, _)| id).collect();
        for id in late {
            if let Some(r) = self.reads.remove(&id) {
                self.stuck_reads.insert(id, r.path);
                self.done(r.slot, r.generation, Err(Reason::NoAnswer));
            }
        }
        if self.running.as_ref().is_some_and(|r| r.started.elapsed() > self.config.timing.decode) {
            let r = self.running.take().expect("checked above");
            self.stuck_decodes.insert(r.id);
            // The hung worker ends by itself once its decode does: it gets no more work.
            self.worker = None;
            if r.marked {
                self.unmark();
            }
            self.done(r.slot, r.generation, Err(Reason::TooSlow));
        }
    }

    fn start_decode(&mut self) {
        if self.running.is_some() {
            return;
        }
        let Some(job) = self.queue.pop_front() else { return };
        if !self.current(job.slot, job.generation) {
            return;
        }
        if self.worker.is_none() {
            if self.stuck() >= MAX_STUCK {
                self.done(job.slot, job.generation, Err(Reason::StillReading));
                return;
            }
            self.worker = self.spawn_worker();
        }
        let Some(worker) = self.worker.clone() else {
            self.done(job.slot, job.generation, Err(Reason::Crashed));
            return;
        };
        let id = self.id();
        let marked = match (&self.config.home, &job.file) {
            (Some(home), Some((path, stamp))) => fnv_install::write_whole(&home.join(MARKER), marker_text(path, stamp).as_bytes()).is_ok(),
            _ => false,
        };
        self.running = Some(Running { id, slot: job.slot, generation: job.generation, started: Instant::now(), marked });
        if worker.send((id, job)).is_err() {
            // The worker is gone (it cannot panic: its decode is caught).
            self.worker = None;
            let r = self.running.take().expect("set above");
            if r.marked {
                self.unmark();
            }
            self.done(r.slot, r.generation, Err(Reason::Crashed));
        }
    }

    fn unmark(&self) {
        if let Some(home) = &self.config.home {
            clear_marker(home);
        }
    }

    fn spawn_worker(&self) -> Option<Sender<(u64, Job)>> {
        let (wtx, wrx) = channel::<(u64, Job)>();
        let (tx, decode) = (self.tx.clone(), self.config.decode);
        std::thread::Builder::new()
            .name("theme-picture-decode".into())
            .spawn(move || {
                for (id, job) in wrx {
                    let result = std::panic::catch_unwind(|| decode(&job.bytes, job.max_side)).unwrap_or(Err(Reason::Crashed));
                    drop(job);
                    if tx.send(Msg::Decoded(id, result)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(wtx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).unwrap();
        out
    }

    fn quick(home: Option<PathBuf>) -> Config {
        Config {
            timing: Timing { stall: Duration::from_millis(300), decode: Duration::from_millis(300), tick: Duration::from_millis(10) },
            ..Config::new(home)
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-picture-loader-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Waits for the next Done (and the events before it).
    fn until_done(l: &Loader) -> (Vec<Event>, Slot, u64, Result<Decoded, Reason>) {
        let start = Instant::now();
        let mut seen = Vec::new();
        while start.elapsed() < Duration::from_secs(10) {
            for e in l.poll() {
                if let Event::Done { slot, generation, result } = e {
                    return (seen, slot, generation, result);
                }
                seen.push(e);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no result in 10 s");
    }

    fn request(slot: Slot, generation: u64, source: Source) -> Request {
        Request { slot, generation, source, max_side: pic::TARGET, retry: false }
    }

    fn file(path: &Path) -> Source {
        Source::File { path: path.to_path_buf(), in_place: true }
    }

    #[test]
    fn a_file_is_read_then_decoded() {
        let d = dir("file");
        let f = d.join("a.png");
        std::fs::write(&f, png(4, 2)).unwrap();
        let l = Loader::start(quick(Some(d.clone())), None, || {});
        l.load(request(Slot::InUse, 1, file(&f)));
        let (seen, slot, generation, result) = until_done(&l);
        assert!(matches!(&seen[..], [Event::Read { slot: Slot::InUse, generation: 1, .. }]), "{seen:?}");
        assert_eq!((slot, generation), (Slot::InUse, 1));
        assert_eq!(result.map(|p| (p.width, p.height)), Ok((4, 2)));
        // The marker is gone once the decode ended.
        assert!(!d.join(MARKER).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn bytes_need_no_read_and_a_newer_request_wins() {
        let l = Loader::start(quick(None), None, || {});
        let bytes = Arc::new(png(3, 3));
        l.load(request(Slot::Draft, 1, Source::File { path: "/nowhere/x.png".into(), in_place: false }));
        l.load(request(Slot::Draft, 2, Source::Bytes(bytes)));
        let (_, slot, generation, result) = until_done(&l);
        assert_eq!((slot, generation), (Slot::Draft, 2));
        assert!(result.is_ok());
        // The older request's answer never comes.
        std::thread::sleep(Duration::from_millis(100));
        assert!(l.poll().is_empty());
    }

    #[test]
    fn a_cancelled_slot_answers_nothing() {
        // The decode waits until the cancel is sent. Without that, a busy machine could
        // pause this thread between the load and the cancel for as long as the whole decode
        // took, and an answer sent before the cancel was asked for is not taken back (CI
        // failed here that way, #7906). The cancel is in the coordinator's queue before the
        // decode can end, so it is always handled first.
        static CANCEL_SENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let mut c = quick(None);
        c.timing.decode = Duration::from_secs(60);
        c.decode = |b, side| {
            let start = Instant::now();
            while !CANCEL_SENT.load(std::sync::atomic::Ordering::SeqCst) && start.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(1));
            }
            pic::decode(b, side)
        };
        let l = Loader::start(c, None, || {});
        l.load(request(Slot::Draft, 1, Source::Bytes(Arc::new(png(2, 2)))));
        l.cancel(Slot::Draft, 2);
        CANCEL_SENT.store(true, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        assert!(l.poll().iter().all(|e| !matches!(e, Event::Done { .. })));
    }

    #[test]
    fn a_panicking_decode_is_a_message() {
        let mut c = quick(None);
        c.decode = |_, _| panic!("a decoder bug");
        let l = Loader::start(c, None, || {});
        l.load(request(Slot::InUse, 1, Source::Bytes(Arc::new(vec![1]))));
        assert_eq!(until_done(&l).3, Err(Reason::Crashed));
    }

    #[test]
    fn a_hung_decode_is_given_up_and_the_next_one_runs() {
        let mut c = quick(None);
        c.decode = |b, side| {
            if b.len() == 1 {
                std::thread::sleep(Duration::from_millis(1500));
            }
            pic::decode(b, side)
        };
        let l = Loader::start(c, None, || {});
        l.load(request(Slot::InUse, 1, Source::Bytes(Arc::new(vec![1]))));
        assert_eq!(until_done(&l).3, Err(Reason::TooSlow));
        l.load(request(Slot::Draft, 1, Source::Bytes(Arc::new(png(2, 2)))));
        let (_, slot, _, result) = until_done(&l);
        assert_eq!(slot, Slot::Draft);
        assert!(result.is_ok());
    }

    #[test]
    fn a_read_that_stops_answering_times_out_and_blocks_its_file() {
        let d = dir("stall");
        let f = d.join("slow.png");
        std::fs::write(&f, png(2, 2)).unwrap();
        let mut c = quick(None);
        c.read = |p, in_place, progress| {
            if p.ends_with("slow.png") {
                std::thread::sleep(Duration::from_millis(1200));
            }
            pic::read_file_with(p, in_place, progress)
        };
        let l = Loader::start(c, None, || {});
        l.load(request(Slot::InUse, 1, file(&f)));
        assert_eq!(until_done(&l).3, Err(Reason::NoAnswer));
        // While that read still runs the file is not read again; asked by the player, it says so.
        l.load(request(Slot::InUse, 2, file(&f)));
        assert_eq!(until_done(&l).3, Err(Reason::NoAnswer));
        l.load(Request { retry: true, ..request(Slot::InUse, 3, file(&f)) });
        assert_eq!(until_done(&l).3, Err(Reason::StillReading));
        assert!(l.reading_under(&d));
        // Once it ended by itself the file loads (the next read is slow too, but answers in
        // time once the stall clock is long enough: here it is not, so only check it frees).
        std::thread::sleep(Duration::from_millis(1300));
        assert!(!l.reading_under(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_left_marker_skips_its_picture_until_asked() {
        let d = dir("marker");
        let f = d.join("a.png");
        std::fs::write(&f, png(2, 2)).unwrap();
        let stamp = pic::stamp(&f, true).unwrap();
        // A marker from a launcher that is not running: Linux process ids stay under 2^22
        // (pid_max), and Windows refuses this one.
        std::fs::write(d.join(MARKER), format!("4194305\n{}\n{}\n-\n", f.display(), stamp.len)).unwrap();
        let text = std::fs::read_to_string(d.join(MARKER)).unwrap();
        assert_eq!(parse_marker(&text).map(|(p, path, s)| (p, path, s.len)), Some((4194305, f.clone(), stamp.len)));
        // Written with this file's real stamp, it names the file.
        std::fs::write(d.join(MARKER), marker_text(&f, &stamp).replacen(&std::process::id().to_string(), "4194305", 1)).unwrap();
        let left = left_marker(&d);
        assert_eq!(left, Some((f.clone(), stamp)));
        let l = Loader::start(quick(Some(d.clone())), left, || {});
        l.load(request(Slot::InUse, 1, file(&f)));
        assert_eq!(until_done(&l).3, Err(Reason::NotTried));
        l.load(Request { retry: true, ..request(Slot::InUse, 2, file(&f)) });
        assert!(until_done(&l).3.is_ok());
        // Tried again, it is no longer skipped.
        l.load(request(Slot::InUse, 3, file(&f)));
        assert!(until_done(&l).3.is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_this_launchers_marker_is_cleared() {
        let d = dir("clear");
        let f = d.join("a.png");
        let s = Stamp { len: 3, modified: None };
        std::fs::write(d.join(MARKER), marker_text(&f, &s)).unwrap();
        assert_eq!(left_marker(&d), None, "this launcher's own marker is not a left one");
        clear_marker(&d);
        assert!(!d.join(MARKER).exists());
        std::fs::write(d.join(MARKER), marker_text(&f, &s).replacen(&std::process::id().to_string(), "1", 1)).unwrap();
        clear_marker(&d);
        assert!(d.join(MARKER).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn stats_answer_off_the_ui_thread() {
        let d = dir("stat");
        let f = d.join("a.png");
        std::fs::write(&f, png(2, 2)).unwrap();
        let l = Loader::start(quick(None), None, || {});
        l.stat(f.clone(), true);
        l.stat(d.join("gone.png"), true);
        let start = Instant::now();
        let mut got = Vec::new();
        while got.len() < 2 && start.elapsed() < Duration::from_secs(5) {
            got.extend(l.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        let stamps: HashMap<PathBuf, Option<Stamp>> =
            got.into_iter().filter_map(|e| if let Event::Stat { path, stamp } = e { Some((path, stamp)) } else { None }).collect();
        assert_eq!(stamps[&f], pic::stamp(&f, true));
        assert_eq!(stamps[&d.join("gone.png")], None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_then_a_picture() {
        let d = dir("fifo");
        let fifo = d.join("fifo.png");
        if !std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success()) {
            return;
        }
        let f = d.join("a.png");
        std::fs::write(&f, png(2, 2)).unwrap();
        let l = Loader::start(quick(None), None, || {});
        l.load(request(Slot::InUse, 1, file(&fifo)));
        assert_eq!(until_done(&l).3, Err(Reason::LinkOrNotFile));
        l.load(request(Slot::InUse, 2, file(&f)));
        assert!(until_done(&l).3.is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }
}
