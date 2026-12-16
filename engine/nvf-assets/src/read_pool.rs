//! The game's own task pool for reading files and turning them into something usable:
//! cell lists and terrain (`nvforever::world`), models with their textures
//! ([`crate::model`]), actor parts and animation clips ([`crate::actor`]) and the actor
//! read-ahead (`nvforever::readahead`).
//!
//! These used to run on Bevy's async compute pool, which is where render pipelines compile
//! [documented: bevy_render 0.20.1 `render_resource/pipeline_cache.rs`], and the first
//! render frame waits on such a compile [documented: bevy_core_pipeline upscaling, see
//! `nvforever::blit_warm`; that it queued behind the reads is a hypothesis from the pipeline
//! logs, #1732]. Forcing that pool's size changed the start's loading screen from 7.4 s at
//! 1 thread to 3.0 s at 4 [observed: #1732].
//!
//! Why not Bevy's I/O pool, which has the same size: the asset server loads the embedded
//! shaders on it [documented: bevy_asset 0.20.1 `server/mod.rs`], at the same moment the
//! start's reads begin, so compiles would wait behind the reads there instead; and sound
//! decodes went there to stay clear of these reads (`nvf_play::sfx`, `prefetch`) [design].
//!
//! The work is more parsing and decoding than waiting on a disk, so a thread here keeps a
//! core busy and the pool is no larger than the one the reads had: 25 % of the logical
//! threads, 1 to 4, Bevy's rule for the async compute pool [documented: bevy_app 0.20.1
//! `task_pool_plugin.rs`] [design]. Nothing limits how much is queued here beyond what its
//! callers ask for; the tasks are the same `Task`s as on any pool, polled and dropped the
//! same way.
//!
//! Test aid `NVF_PLAY_TEST_READ_THREADS=<n>` (more than 0) sets the size, next to
//! `NVF_PLAY_TEST_ASYNC_THREADS` for the async compute pool (`nvforever` `task_pools`), to
//! compare with a smaller machine's: set both, as a smaller machine would have both smaller.
//!
//! The streaming reads ([`spawn_measured`], [`spawn_at`]) take their turns in order of how
//! soon they are needed ([`ReadPriority`]) instead of first come, first served, and one
//! given up before its turn never runs ([`ReadTicket::cancel`], or dropping its task). Work
//! spawned on [`read_pool`] directly keeps the pool's own order.

use bevy::tasks::{available_parallelism, Task, TaskPool, TaskPoolBuilder};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

/// The pool, made on first use (a viewer or a test needs no plugin for it).
pub fn read_pool() -> &'static TaskPool {
    static POOL: OnceLock<TaskPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let aid = std::env::var("NVF_PLAY_TEST_READ_THREADS").ok();
        let threads = thread_count(aid.as_deref(), available_parallelism());
        bevy::log::info!("read pool threads: {threads}");
        TaskPoolBuilder::new().num_threads(threads).thread_name("NVF Read Pool".to_string()).build()
    })
}

/// The pool's size: the test aid's value if it is a number above 0, otherwise a quarter of
/// the `logical` threads, rounded as Bevy rounds, from 1 to 4.
fn thread_count(aid: Option<&str>, logical: usize) -> usize {
    aid.and_then(|v| v.trim().parse().ok()).filter(|&n| n > 0).unwrap_or(((logical + 2) / 4).clamp(1, 4))
}

// Counting how long work waits before a worker begins it [design: measurement only]: the
// pools that submit through [`spawn_measured`] report waiting separately from working, so a
// reader can tell a full queue from slow reads. Plain atomics, so they cost submit no lock
// and no allocation of their own (the turns below take a short lock at submit, begin and
// end).

/// Jobs submitted and not yet begun, counted up at submit and down when a worker starts one
/// or when it is given up before then.
static QUEUED_NOW: AtomicU32 = AtomicU32::new(0);
/// The most jobs ever queued at once since the last [`take_stats`].
static QUEUED_PEAK: AtomicU32 = AtomicU32::new(0);
/// The waits of every job that began since the last [`take_stats`], added up.
static WAIT_NS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// Jobs that began since the last [`take_stats`].
static STARTED: AtomicU64 = AtomicU64::new(0);
/// The longest wait of any job since the last [`take_stats`].
static WAIT_NS_WORST: AtomicU64 = AtomicU64::new(0);

// The order streaming reads take their turns in [design]. A measured job asks the queue
// below for a turn before it does anything; the queue hands out as many turns at once as
// the pool has threads, each to the most urgent job waiting, and takes one back when a
// job ends. A job waiting for its turn is parked (it holds no thread), so the pool's own
// first-come order only decides among jobs that already have a turn and the work spawned
// on the pool directly. Why not reorder the pool's own queue: it is Bevy's executor, which
// has no priorities [documented: bevy_tasks 0.20.1 `task_pool.rs` `spawn`, async-executor].

/// How soon a streaming read is needed, the most urgent first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReadClass {
    /// Needed now: the cell the player is in, or a cell the streamer is waiting to draw.
    Now,
    /// The ring of cells around the player, and every job whose caller does not say (the
    /// streaming reads before there were classes, which keep their order among themselves).
    #[default]
    Near,
    /// Far or background: the outer read-ahead ring and the cells beyond it.
    Far,
}

impl ReadClass {
    /// The classes, the most urgent first.
    pub const ALL: [ReadClass; 3] = [ReadClass::Now, ReadClass::Near, ReadClass::Far];

    /// Its place in [`Self::ALL`] (and in [`ReadPoolStats::by_class`]).
    pub fn index(self) -> usize {
        self as usize
    }

    /// Its name in the exit summary.
    pub fn name(self) -> &'static str {
        match self {
            ReadClass::Now => "now",
            ReadClass::Near => "near",
            ReadClass::Far => "far",
        }
    }

    /// The class `steps` places more urgent, at most [`ReadClass::Now`].
    fn lifted(self, steps: u32) -> Self {
        Self::ALL[self.index().saturating_sub(steps as usize)]
    }
}

/// A streaming read's place in the queue: its class first, then its `rank` within the class
/// (lower first, e.g. a cell's distance from the player), then the order it was asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadPriority {
    pub class: ReadClass,
    pub rank: u32,
}

impl ReadPriority {
    /// Needed now, before any other.
    pub const NOW: ReadPriority = ReadPriority::new(ReadClass::Now, 0);

    /// `rank` within `class`, lower first.
    pub const fn new(class: ReadClass, rank: u32) -> Self {
        Self { class, rank }
    }

    /// Whether it comes before `other` (asked for at the same moment).
    pub fn before(self, other: ReadPriority) -> bool {
        (self.class, self.rank) < (other.class, other.rank)
    }
}

/// [design] How a job is kept from waiting forever: each `AGE_STEP` it waits lifts it one
/// class, and once lifted at all its rank no longer counts, so it is ordered by age alone
/// among the jobs of its new class. A far job has its turn after at most two steps behind
/// only the jobs needed now that are older than it, whatever keeps being asked for after
/// it. One second: the measured mean wait on a heavy mod list was 0.6 s and the worst 1.9 s
/// [observed: `read pool:` exit line, entering a town from cold], so ageing only reorders
/// the long waits and leaves the order of ordinary ones to the classes.
const AGE_STEP: Duration = Duration::from_secs(1);

/// A job waiting for its turn.
struct Waiting {
    id: u64,
    priority: ReadPriority,
    submitted: Instant,
    /// Woken when the job is given its turn; `None` until its task was first polled.
    waker: Option<Waker>,
}

impl Waiting {
    /// Its place at `now`, lowest first: class (lifted by age), rank (none once lifted),
    /// then the order asked in.
    fn order(&self, now: Instant) -> (ReadClass, u32, u64) {
        let steps = (now.saturating_duration_since(self.submitted).as_secs_f32() / AGE_STEP.as_secs_f32()) as u32;
        if steps == 0 {
            (self.priority.class, self.priority.rank, self.id)
        } else {
            (self.priority.class.lifted(steps), 0, self.id)
        }
    }
}

/// The turns of the measured jobs (the notes above), with what they counted since the last
/// [`take_stats`]. Plain bookkeeping, no thread or clock of its own, so it is tested alone.
struct Queue {
    /// Turns out at once at most: the pool's threads.
    limit: usize,
    /// Turns out now: given and not yet begun, or begun and not yet ended.
    out: usize,
    waiting: Vec<Waiting>,
    /// Jobs given their turn whose task has not begun yet.
    granted: Vec<u64>,
    next_id: u64,
    /// Jobs begun, by the class they were asked with ([`ReadClass::index`]).
    ran: [u64; 3],
    /// Their waits added up, in nanoseconds.
    wait_ns: [u64; 3],
    /// Jobs given up before they began.
    cancelled: u64,
}

impl Queue {
    fn new(limit: usize) -> Self {
        Self { limit: limit.max(1), out: 0, waiting: Vec::new(), granted: Vec::new(), next_id: 0, ran: [0; 3], wait_ns: [0; 3], cancelled: 0 }
    }

    /// Puts a job asked for at `at` in the queue; its id.
    fn submit(&mut self, priority: ReadPriority, at: Instant) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.waiting.push(Waiting { id, priority, submitted: at, waker: None });
        id
    }

    /// Gives the most urgent waiting job its turn if a turn is free: its id and its waker.
    /// A linear look [design: a few hundred jobs at most were queued at once, and the order
    /// changes with age, which a heap would not follow].
    fn take_next(&mut self, now: Instant) -> Option<(u64, Option<Waker>)> {
        if self.out >= self.limit {
            return None;
        }
        let best = self.waiting.iter().enumerate().min_by_key(|(_, w)| w.order(now)).map(|(i, _)| i)?;
        let w = self.waiting.swap_remove(best);
        self.out += 1;
        self.granted.push(w.id);
        Some((w.id, w.waker))
    }

    /// Gives out every free turn; the wakers of the jobs given one, to wake once the lock is
    /// let go.
    fn grant(&mut self, now: Instant) -> Vec<Waker> {
        let mut wake = Vec::new();
        while let Some((_, waker)) = self.take_next(now) {
            wake.extend(waker);
        }
        wake
    }

    /// Whether job `id` has its turn and may begin; if not, `waker` is kept to wake it. With
    /// it, the waker it replaced, to drop once the lock is let go (dropping a waker can drop
    /// a task, whose [`Turn`] takes the lock again).
    fn begin(&mut self, id: u64, waker: &Waker) -> (bool, Option<Waker>) {
        if let Some(i) = self.granted.iter().position(|&g| g == id) {
            self.granted.swap_remove(i);
            return (true, None);
        }
        let mut old = None;
        if let Some(w) = self.waiting.iter_mut().find(|w| w.id == id) {
            if !w.waker.as_ref().is_some_and(|k| k.will_wake(waker)) {
                old = w.waker.replace(waker.clone());
            }
        }
        (false, old)
    }

    /// A begun job has ended: its turn is free.
    fn finish(&mut self) {
        self.out = self.out.saturating_sub(1);
    }

    /// Takes job `id` out before it began (its turn back if it had one) and counts it;
    /// `None` if it was not there any more, otherwise the waker it held, to drop once the
    /// lock is let go (it can be the last hold on a detached task, whose [`Turn`] takes the
    /// lock again as it drops).
    fn give_up(&mut self, id: u64) -> Option<Option<Waker>> {
        let waker = if let Some(i) = self.waiting.iter().position(|w| w.id == id) {
            self.waiting.swap_remove(i).waker
        } else {
            let i = self.granted.iter().position(|&g| g == id)?;
            self.granted.swap_remove(i);
            self.out = self.out.saturating_sub(1);
            None
        };
        self.cancelled += 1;
        Some(waker)
    }

    /// Moves waiting job `id` up to `priority` if that comes before its own; whether it did.
    /// Its age stays, so ageing still counts from when it was first asked for.
    fn raise(&mut self, id: u64, priority: ReadPriority) -> bool {
        match self.waiting.iter_mut().find(|w| w.id == id) {
            Some(w) if priority.before(w.priority) => {
                w.priority = priority;
                true
            }
            _ => false,
        }
    }

    /// Whether job `id` is queued and not begun.
    fn waits(&self, id: u64) -> bool {
        self.waiting.iter().any(|w| w.id == id) || self.granted.contains(&id)
    }

    /// The priority job `id` waits for its turn with (as asked or raised, before ageing);
    /// `None` once it has its turn or is gone.
    fn priority(&self, id: u64) -> Option<ReadPriority> {
        self.waiting.iter().find(|w| w.id == id).map(|w| w.priority)
    }

    /// Counts a job of `class` that began after waiting `wait_ns`.
    fn count_begun(&mut self, class: ReadClass, wait_ns: u64) {
        self.ran[class.index()] += 1;
        self.wait_ns[class.index()] += wait_ns;
    }

    /// The window's counts by class and the jobs given up; a new window opens.
    fn take_counts(&mut self) -> ([ClassWait; 3], u64) {
        let by_class = std::array::from_fn(|i| {
            let ran = std::mem::take(&mut self.ran[i]);
            let total = std::mem::take(&mut self.wait_ns[i]);
            let mean = if ran == 0 { 0.0 } else { total as f64 / ran as f64 / 1_000_000.0 };
            ClassWait { ran, wait_ms_mean: mean as f32 }
        });
        (by_class, std::mem::take(&mut self.cancelled))
    }
}

/// The queue of [`read_pool`]'s measured jobs, made with the pool.
fn queue() -> MutexGuard<'static, Queue> {
    static QUEUE: OnceLock<Mutex<Queue>> = OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(Queue::new(read_pool().thread_num()))).lock().unwrap_or_else(PoisonError::into_inner)
}

fn wake_all(wakers: Vec<Waker>) {
    for w in wakers {
        w.wake();
    }
}

/// Ready once the queue gives job `id` its turn ([`Queue::begin`]), with how long it waited
/// since `submitted` in nanoseconds, counted under `class` in the same lock.
struct WaitTurn {
    id: u64,
    class: ReadClass,
    submitted: Instant,
}

impl Future for WaitTurn {
    type Output = u64;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<u64> {
        let (waited, replaced) = {
            let mut q = queue();
            let (begun, replaced) = q.begin(self.id, cx.waker());
            let wait = begun.then(|| {
                let wait = self.submitted.elapsed().as_nanos() as u64;
                q.count_begun(self.class, wait);
                wait
            });
            (wait, replaced)
        };
        // Dropped with the lock let go (`Queue::begin`).
        drop(replaced);
        match waited {
            Some(wait) => Poll::Ready(wait),
            None => Poll::Pending,
        }
    }
}

/// A job's place in the queue and in [`QUEUED_NOW`], moved into the job: dropped before
/// the job began (its task dropped), it takes the job out of the queue and counts it given
/// up, so a cancelled job leaves no phantom in the queue; dropped after, it hands its turn
/// to the next job.
struct Turn {
    id: u64,
    class: ReadClass,
    submitted: Instant,
    begun: bool,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let (wake, held) = {
            let mut q = queue();
            let held = if self.begun {
                q.finish();
                None
            } else if let Some(held) = q.give_up(self.id) {
                QUEUED_NOW.fetch_sub(1, Ordering::Relaxed);
                held
            } else {
                // Given up already through its ticket.
                return;
            };
            (q.grant(Instant::now()), held)
        };
        // Dropped with the lock let go (`Queue::give_up`).
        drop(held);
        wake_all(wake);
    }
}

/// A queued job's handle for its owner: to move it up, or to give it up before it begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadTicket(u64);

impl ReadTicket {
    /// Moves the job up to `priority` if it is still waiting and that comes before its own
    /// (a model a far cell asked for that the cell being drawn now needs too); whether it
    /// did.
    pub fn raise(self, priority: ReadPriority) -> bool {
        queue().raise(self.0, priority)
    }

    /// Takes the job out of the queue if it has not begun, counted as given up; whether it
    /// was. A job begun runs to its end (a read is never interrupted). The owner drops the
    /// job's task with it: the task of a job given up never finishes.
    pub fn cancel(self) -> bool {
        let (held, wake) = {
            let mut q = queue();
            let held = q.give_up(self.0);
            let wake = if held.is_some() { q.grant(Instant::now()) } else { Vec::new() };
            (held, wake)
        };
        let gone = held.is_some();
        if gone {
            QUEUED_NOW.fetch_sub(1, Ordering::Relaxed);
        }
        // Dropped with the lock let go (`Queue::give_up`): with a detached task it can be
        // the task's last hold, whose `Turn` locks the queue as it drops.
        drop(held);
        wake_all(wake);
        gone
    }

    /// Whether the job is queued and not begun.
    pub fn waiting(self) -> bool {
        queue().waits(self.0)
    }

    /// The priority the job waits for its turn with (as asked for or raised; ageing is not
    /// counted); `None` once it has its turn or was given up.
    pub fn priority(self) -> Option<ReadPriority> {
        queue().priority(self.0)
    }
}

/// Submits `future` to [`read_pool`] in the default class ([`ReadClass::Near`], where the jobs
/// keep the order they were asked in) and records how long it waited before a worker began
/// it, with the same result the pool's own `spawn` returns.
pub fn spawn_measured<F, T>(future: F) -> Task<T>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    spawn_at(ReadPriority::default(), future).0
}

/// Submits `future` to [`read_pool`] to begin in `priority`'s turn (the notes above), and
/// records how long it waited [design: measurement]; its task and its ticket. Dropping the
/// task before the job began gives the job up without running it. A job here must not wait
/// for another job submitted here: it holds a turn while it waits.
pub fn spawn_at<F, T>(priority: ReadPriority, future: F) -> (Task<T>, ReadTicket)
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let submitted = Instant::now();
    let queued = QUEUED_NOW.fetch_add(1, Ordering::Relaxed) + 1;
    QUEUED_PEAK.fetch_max(queued, Ordering::Relaxed);
    let (id, wake) = {
        let mut q = queue();
        let id = q.submit(priority, submitted);
        (id, q.grant(submitted))
    };
    wake_all(wake);
    // Made here and moved into the job: dropped unbegun with a cancelled task.
    let turn = Turn { id, class: priority.class, submitted, begun: false };
    let task = read_pool().spawn(async move {
        // The whole guard moves in (naming only its fields would copy them and drop the
        // guard at submit).
        let mut turn = turn;
        // Counted by class as it begins, in the lock that gave it its turn.
        let wait = WaitTurn { id: turn.id, class: turn.class, submitted: turn.submitted }.await;
        turn.begun = true;
        WAIT_NS_TOTAL.fetch_add(wait, Ordering::Relaxed);
        STARTED.fetch_add(1, Ordering::Relaxed);
        WAIT_NS_WORST.fetch_max(wait, Ordering::Relaxed);
        QUEUED_NOW.fetch_sub(1, Ordering::Relaxed);
        future.await
    });
    (task, ReadTicket(id))
}

/// One class's jobs in a window of [`ReadPoolStats`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClassWait {
    /// Jobs of the class that began.
    pub ran: u64,
    /// Their mean wait before they began, in milliseconds (0 with none).
    pub wait_ms_mean: f32,
}

/// One window of [`read_pool`] timings, from one [`take_stats`] to the next.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReadPoolStats {
    /// Jobs submitted and not yet begun right now.
    pub queued_now: u32,
    /// The most jobs ever queued at once in the window.
    pub queued_peak: u32,
    /// Jobs that began in the window.
    pub started: u64,
    /// The mean wait before a job began in the window, in milliseconds.
    pub wait_ms_mean: f32,
    /// The longest wait before a job began in the window, in milliseconds.
    pub wait_ms_worst: f32,
    /// Jobs given up before they began in the window.
    pub cancelled: u64,
    /// The jobs that began by the class they were asked with, in the order of
    /// [`ReadClass::ALL`].
    pub by_class: [ClassWait; 3],
}

impl ReadPoolStats {
    /// The jobs given up and the classes' figures as the exit summary writes them.
    pub fn class_summary(&self) -> String {
        let classes: Vec<String> =
            ReadClass::ALL.iter().zip(&self.by_class).map(|(c, w)| format!("{} {} ({:.1} ms mean wait)", c.name(), w.ran, w.wait_ms_mean)).collect();
        format!("{} cancelled before running; ran by class {}", self.cancelled, classes.join(", "))
    }
}

/// Reads the window's counters and opens a new one [design: measurement only]: the peak, the
/// totals and the worst wait go back to zero, and the queue right now carries on untouched.
pub fn take_stats() -> ReadPoolStats {
    let queued_now = QUEUED_NOW.load(Ordering::Relaxed);
    let queued_peak = QUEUED_PEAK.swap(queued_now, Ordering::Relaxed);
    let started = STARTED.swap(0, Ordering::Relaxed);
    let total = WAIT_NS_TOTAL.swap(0, Ordering::Relaxed);
    let worst = WAIT_NS_WORST.swap(0, Ordering::Relaxed);
    let mean = if started == 0 { 0.0 } else { total as f64 / started as f64 / 1_000_000.0 };
    let (by_class, cancelled) = queue().take_counts();
    ReadPoolStats {
        queued_now,
        queued_peak: queued_peak.max(queued_now),
        started,
        wait_ms_mean: mean as f32,
        wait_ms_worst: worst as f32 / 1_000_000.0,
        cancelled,
        by_class,
    }
}

// How long a model takes from being asked for to being prepared [design: measurement only]:
// the wait above plus the read and the preparation, which is what a cell waiting for its
// models feels. The main thread takes the result in on its next frame, which is not counted.

/// The upper bounds of the buckets a model's time is counted in, in milliseconds, with one
/// more bucket after the last for anything longer [design: one frame at 60 Hz, then steps up
/// to the 1.5 s a cell waits for its read-ahead and beyond].
pub const READY_BOUNDS_MS: [f32; 7] = [16.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2000.0];

/// Models counted per bucket of [`READY_BOUNDS_MS`] since the last [`take_ready`].
static READY_BUCKETS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// Their times added up, in nanoseconds.
static READY_NS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// The longest of their times, in nanoseconds.
static READY_NS_WORST: AtomicU64 = AtomicU64::new(0);

/// The bucket of [`READY_BOUNDS_MS`] a time of `ms` belongs to: the first whose bound is not
/// below it, or the one past the last.
fn ready_bucket(ms: f32) -> usize {
    READY_BOUNDS_MS.iter().position(|&bound| ms <= bound).unwrap_or(READY_BOUNDS_MS.len())
}

/// Counts one model that was asked for at `asked` and is prepared now. Called on the worker
/// thread as it finishes: three atomic adds.
pub fn record_ready(asked: Instant) {
    let ns = asked.elapsed().as_nanos() as u64;
    READY_BUCKETS[ready_bucket(ns as f32 / 1_000_000.0)].fetch_add(1, Ordering::Relaxed);
    READY_NS_TOTAL.fetch_add(ns, Ordering::Relaxed);
    READY_NS_WORST.fetch_max(ns, Ordering::Relaxed);
}

/// One window of model times, from one [`take_ready`] to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReadyStats {
    /// Models per bucket of [`READY_BOUNDS_MS`], the last being those above every bound.
    pub buckets: [u64; 8],
    /// The mean time from asked to prepared, in milliseconds (0 with no model).
    pub ms_mean: f32,
    /// The longest such time, in milliseconds.
    pub ms_worst: f32,
}

impl ReadyStats {
    fn new(buckets: [u64; 8], total_ns: u64, worst_ns: u64) -> Self {
        let count: u64 = buckets.iter().sum();
        let mean = if count == 0 { 0.0 } else { total_ns as f64 / count as f64 / 1_000_000.0 };
        Self { buckets, ms_mean: mean as f32, ms_worst: worst_ns as f32 / 1_000_000.0 }
    }

    /// The figures as the exit summary writes them, the buckets in the order of
    /// [`READY_BOUNDS_MS`] with the overflow last.
    pub fn summary(&self) -> String {
        let buckets: Vec<String> = self.buckets.iter().map(u64::to_string).collect();
        format!("model ready ms mean {:.1} max {:.1}, buckets {}", self.ms_mean, self.ms_worst, buckets.join("/"))
    }
}

/// Reads the window's model times and opens a new one [design: measurement only].
pub fn take_ready() -> ReadyStats {
    let buckets = std::array::from_fn(|i| READY_BUCKETS[i].swap(0, Ordering::Relaxed));
    ReadyStats::new(buckets, READY_NS_TOTAL.swap(0, Ordering::Relaxed), READY_NS_WORST.swap(0, Ordering::Relaxed))
}
#[cfg(test)]
mod tests {
    use super::*;
    use bevy::tasks::block_on;

    #[test]
    fn a_quarter_of_the_threads_from_one_to_four() {
        for (logical, threads) in [(1, 1), (2, 1), (4, 1), (5, 1), (6, 2), (8, 2), (10, 3), (12, 3), (14, 4), (16, 4), (32, 4), (128, 4)] {
            assert_eq!(thread_count(None, logical), threads, "{logical} logical threads");
        }
    }

    #[test]
    fn the_test_aid_sets_the_size_unless_it_would_leave_no_thread() {
        assert_eq!(thread_count(Some("1"), 32), 1);
        assert_eq!(thread_count(Some("16"), 4), 16);
        assert_eq!(thread_count(Some("0"), 32), 4);
        assert_eq!(thread_count(Some("many"), 8), 2);
    }

    /// One test for the counters: they are the process's, so two tests would read each
    /// other's jobs.
    #[test]
    fn measured_jobs_are_counted_while_they_wait_and_when_they_begin() {
        let _ = take_stats();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Mutex::new(wait);
        // More jobs than the pool has threads at its largest (4): some must wait.
        let blocker = spawn_measured(async move { wait.lock().unwrap().recv().ok() });
        let rest: Vec<_> = (0..8).map(|_| spawn_measured(async { std::thread::sleep(std::time::Duration::from_millis(2)) })).collect();
        go.send(()).unwrap();
        block_on(blocker);
        for task in rest {
            block_on(task);
        }
        let stats = take_stats();
        assert_eq!(stats.started, 9);
        assert_eq!(stats.queued_now, 0);
        assert!(stats.queued_peak >= 1 && stats.queued_peak <= 9, "{stats:?}");
        assert!(stats.wait_ms_worst >= stats.wait_ms_mean, "{stats:?}");
        let again = take_stats();
        assert_eq!((again.started, again.queued_peak, again.wait_ms_worst), (0, 0, 0.0));
        // The default class: every job above was counted as near, none given up.
        assert_eq!(stats.by_class.map(|c| c.ran), [0, 9, 0], "{stats:?}");
        assert_eq!(stats.cancelled, 0);

        // Every turn taken by a blocked job: a job given up while it waits never runs and is
        // counted once; one asked for now runs once a turn is free.
        let threads = read_pool().thread_num();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
        let blockers: Vec<_> = (0..threads)
            .map(|_| {
                let wait = wait.clone();
                spawn_measured(async move { wait.lock().unwrap().recv().ok() })
            })
            .collect();
        let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = ran.clone();
        let (given_up, ticket) = spawn_at(ReadPriority::new(ReadClass::Far, 0), async move { flag.store(true, Ordering::SeqCst) });
        let (kept, _) = spawn_at(ReadPriority::NOW, async {});
        assert!(ticket.waiting(), "no turn free: it waits");
        assert_eq!(ticket.priority(), Some(ReadPriority::new(ReadClass::Far, 0)));
        assert!(ticket.raise(ReadPriority::new(ReadClass::Near, 2)) && ticket.priority() == Some(ReadPriority::new(ReadClass::Near, 2)), "moved up while it waits");
        assert!(ticket.cancel(), "given up before it began");
        assert_eq!(ticket.priority(), None);
        assert!(!ticket.cancel() && !ticket.waiting(), "given up once");
        drop(given_up);
        for _ in 0..threads {
            go.send(()).unwrap();
        }
        for task in blockers {
            block_on(task);
        }
        block_on(kept);
        let stats = take_stats();
        assert!(!ran.load(Ordering::SeqCst), "a job given up never runs");
        assert_eq!(stats.cancelled, 1, "{stats:?}");
        assert_eq!(stats.by_class.map(|c| c.ran), [1, threads as u64, 0], "{stats:?}");
        assert_eq!(stats.queued_now, 0, "{stats:?}");
    }

    /// A queue of one turn at a time from `at`, with the jobs `asked` submitted then; their
    /// indices in the order they get their turns, each ended before the next is taken.
    fn turns(asked: &[(ReadPriority, Duration)], at: Instant, taken: Duration) -> Vec<usize> {
        let mut q = Queue::new(1);
        let ids: Vec<u64> = asked.iter().map(|&(p, after)| q.submit(p, at + after)).collect();
        let mut order = Vec::new();
        while let Some((id, _)) = q.take_next(at + taken) {
            order.push(ids.iter().position(|&i| i == id).unwrap());
            assert!(q.take_next(at + taken).is_none(), "one turn at a time");
            q.finish();
        }
        order
    }

    #[test]
    fn turns_go_by_class_then_rank_then_the_order_asked_in() {
        let p = ReadPriority::new;
        let zero = Duration::ZERO;
        let asked = [
            (p(ReadClass::Far, 0), zero),
            (p(ReadClass::Near, 5), zero),
            (p(ReadClass::Now, 9), zero),
            (p(ReadClass::Near, 1), zero),
            (p(ReadClass::Near, 1), zero),
        ];
        assert_eq!(turns(&asked, Instant::now(), zero), [2, 3, 4, 1, 0]);
    }

    #[test]
    fn jobs_that_do_not_say_keep_the_order_they_were_asked_in() {
        assert_eq!(ReadPriority::default(), ReadPriority::new(ReadClass::Near, 0));
        let asked = [(ReadPriority::default(), Duration::ZERO); 4];
        assert_eq!(turns(&asked, Instant::now(), Duration::ZERO), [0, 1, 2, 3]);
    }

    #[test]
    fn ageing_lifts_a_long_waiting_far_job() {
        let ms = Duration::from_millis;
        let far = ReadPriority::new(ReadClass::Far, 7);
        // Asked for together: near first.
        let fresh = [(far, ms(0)), (ReadPriority::new(ReadClass::Near, 0), ms(0))];
        assert_eq!(turns(&fresh, Instant::now(), ms(0)), [1, 0]);
        // One step old: a near job now, older than a near job asked for since.
        let older = [(far, ms(0)), (ReadPriority::new(ReadClass::Near, 0), ms(1500))];
        assert_eq!(turns(&older, Instant::now(), ms(1500)), [0, 1]);
        // Not a step old yet: still behind a near job asked for since.
        let young = [(far, ms(600)), (ReadPriority::new(ReadClass::Near, 0), ms(900))];
        assert_eq!(turns(&young, Instant::now(), ms(1000)), [1, 0]);
        // Two steps old: ahead of a job needed now asked for since.
        let oldest = [(far, ms(0)), (ReadPriority::NOW, ms(2500))];
        assert_eq!(turns(&oldest, Instant::now(), ms(2500)), [0, 1]);
    }

    #[test]
    fn a_job_given_up_never_gets_a_turn_and_is_counted_once() {
        let now = Instant::now();
        let mut q = Queue::new(1);
        let a = q.submit(ReadPriority::default(), now);
        let b = q.submit(ReadPriority::NOW, now);
        let c = q.submit(ReadPriority::default(), now);
        assert!(q.give_up(b).is_some() && q.give_up(b).is_none());
        assert_eq!(q.take_next(now).map(|t| t.0), Some(a));
        // Given its turn and given up before it began: the turn goes to the next.
        assert!(q.give_up(a).is_some());
        assert_eq!(q.take_next(now).map(|t| t.0), Some(c));
        assert!(q.begin(c, Waker::noop()).0);
        assert!(q.give_up(c).is_none(), "begun: it runs to its end");
        q.finish();
        assert!(q.take_next(now).is_none() && !q.waits(b));
        assert_eq!(q.take_counts().1, 2);
        assert_eq!(q.take_counts().1, 0, "a new window");
    }

    #[test]
    fn a_waiting_job_can_be_moved_up_and_never_down() {
        let now = Instant::now();
        let mut q = Queue::new(1);
        let far = q.submit(ReadPriority::new(ReadClass::Far, 3), now);
        let near = q.submit(ReadPriority::new(ReadClass::Near, 0), now);
        assert!(!q.raise(far, ReadPriority::new(ReadClass::Far, 9)));
        assert!(q.raise(far, ReadPriority::NOW));
        assert!(!q.raise(near, ReadPriority::new(ReadClass::Far, 0)));
        assert_eq!(q.take_next(now).map(|t| t.0), Some(far));
        assert!(!q.raise(far, ReadPriority::NOW), "not waiting any more");
    }

    #[test]
    fn a_job_waits_for_its_turn_and_is_woken_when_given_one() {
        let now = Instant::now();
        let mut q = Queue::new(1);
        let a = q.submit(ReadPriority::default(), now);
        let b = q.submit(ReadPriority::default(), now);
        assert!(q.grant(now).is_empty(), "a was never polled: nothing to wake");
        assert!(q.begin(a, Waker::noop()).0);
        assert!(!q.begin(b, Waker::noop()).0, "no turn free");
        q.finish();
        assert_eq!(q.grant(now).len(), 1, "b's waker");
        assert!(q.begin(b, Waker::noop()).0);
    }

    /// The wakers the queue lets go of are handed back, to be dropped once its lock is let
    /// go: the one a poll with another waker replaces, and the one of a job given up.
    #[test]
    fn wakers_let_go_of_are_handed_back() {
        struct Nothing;
        // A waker that is not Waker::noop(), so the two can be told apart.
        #[allow(clippy::manual_noop_waker)]
        impl std::task::Wake for Nothing {
            fn wake(self: std::sync::Arc<Self>) {}
        }
        let now = Instant::now();
        let mut q = Queue::new(1);
        let _a = q.submit(ReadPriority::default(), now);
        let b = q.submit(ReadPriority::default(), now);
        assert!(q.grant(now).is_empty(), "a has the turn");
        let first = Waker::from(std::sync::Arc::new(Nothing));
        let (begun, replaced) = q.begin(b, &first);
        assert!(!begun && replaced.is_none(), "nothing kept before");
        let (_, replaced) = q.begin(b, &first);
        assert!(replaced.is_none(), "the same waker is kept");
        let (_, replaced) = q.begin(b, Waker::noop());
        assert!(replaced.is_some_and(|w| w.will_wake(&first)), "the first waker handed back");
        assert!(q.give_up(b).is_some_and(|w| w.is_some_and(|w| w.will_wake(Waker::noop()))), "the waker it held");
    }

    #[test]
    fn the_class_summary_gives_the_given_up_and_each_class() {
        let mut stats = ReadPoolStats { cancelled: 3, ..Default::default() };
        stats.by_class[ReadClass::Now.index()] = ClassWait { ran: 40, wait_ms_mean: 3.3 };
        stats.by_class[ReadClass::Far.index()] = ClassWait { ran: 2, wait_ms_mean: 900.0 };
        assert_eq!(
            stats.class_summary(),
            "3 cancelled before running; ran by class now 40 (3.3 ms mean wait), near 0 (0.0 ms mean wait), far 2 (900.0 ms mean wait)"
        );
    }

    #[test]
    fn a_time_goes_in_the_first_bucket_whose_bound_is_not_below_it() {
        assert_eq!(ready_bucket(0.0), 0);
        assert_eq!(ready_bucket(16.0), 0);
        assert_eq!(ready_bucket(16.1), 1);
        assert_eq!(ready_bucket(2000.0), 6);
        assert_eq!(ready_bucket(5000.0), 7);
    }

    #[test]
    fn the_ready_summary_gives_mean_worst_and_buckets_and_zeros_when_empty() {
        let none = ReadyStats::new([0; 8], 0, 0);
        assert_eq!(none.summary(), "model ready ms mean 0.0 max 0.0, buckets 0/0/0/0/0/0/0/0");
        let some = ReadyStats::new([1, 0, 1, 0, 0, 0, 0, 1], 3_090_000_000, 3_000_000_000);
        assert_eq!(some.summary(), "model ready ms mean 1030.0 max 3000.0, buckets 1/0/1/0/0/0/0/1");
    }

    #[test]
    fn tasks_run_on_the_pools_own_threads() {
        let name = block_on(read_pool().spawn(async { std::thread::current().name().map(str::to_string) }));
        assert!(name.is_some_and(|n| n.starts_with("NVF Read Pool")));
    }
}
