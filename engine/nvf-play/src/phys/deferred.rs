//! The frame's last physics step off the frame's chain (experimental, #2081; the design in
//! docs/design/frame-rate-audit.md, "Lead 3").
//!
//! - **What**: with the Debug row `phys-step-off-chain` on ([`PhysStepOffChain`]), the
//!   frame's last fixed step (`PhysWorld::step` at the end of `crate::player`'s `step`)
//!   starts on a thread of its own ([`DeferredWorld::step_off_chain`]) instead of in place,
//!   and the frame goes on. The earlier steps of a frame stay in place: each one's character
//!   moves read the world the step before left.
//! - **Results stay bit-identical** [design]: the same steps, in the same order, on the same
//!   world. Only *when* the last one is waited for changes. Every way to the world goes
//!   through [`DeferredWorld`]: reading (`Deref`), changing (`DerefMut`) and dropping it all
//!   wait for a step under way first, so nothing can see a world half stepped, and nothing
//!   reads it before the step ends. No system has to be ordered for this to hold.
//! - **What it buys** depends on the first reader. In today's schedule
//!   `crate::phys::settle_created`, the next system in `crate::player`'s chain, reads the
//!   world at once, so the step is waited for almost straight away. The step leaves the
//!   player system (its timer and its locks on the movement resources) and its wait shows
//!   in the first reader. A frame-time gain needs those readers to run later or read the
//!   last step's world (the design's point 2), which changes when they see the step: that
//!   is not done here.
//! - **Measured**: the wrapper records, for every step it hands off, how long the step took
//!   on its thread, how long the frame went on beside it before the first wait (`overlap`),
//!   how long that wait was, and *where* the first reader is (`#[track_caller]` through the
//!   deref). Every [`REPORT_EVERY`] seconds of steps it logs one line:
//!   `physics: step off the chain: …` with the most frequent first reader, the system to
//!   move next. Tracy shows `phys::step_off_chain` on the step thread and
//!   `phys::step_join` where a reader waits.
//! - **Off** (the default): the step runs in place as before. The wrapper's cost is one
//!   atomic load on each way into the world.
//!
//! A panic in the step on its thread is caught there and raised again by the first reader,
//! so it ends the game as a panic in place would; every later way in panics too, so no
//! reader gets the half-stepped world.

use bevy::prelude::*;
use fnv_phys::PhysWorld;
use std::any::Any;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::panic::Location;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

/// The settings row's key, INI key too.
pub const KEY: &str = "phys-step-off-chain";

/// The settings row's note, NVForever's own words [design].
pub const NOTE: &str = "Experimental, for testing: the frame's last physics step runs on its own thread. Results stay the same; logs what waits for it. Changes immediately.";

/// Seconds of handed-off steps between two report lines [design: the length of
/// `crate::phys_load`'s report window].
pub const REPORT_EVERY: f64 = 10.0;

/// Whether the frame's last physics step runs off the frame's chain (the Debug row
/// [`KEY`]). Off by default.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PhysStepOffChain(pub bool);

/// What the step thread and the readers share about one step under way.
#[derive(Default)]
struct State {
    /// The step thread holds the world.
    busy: bool,
    /// A panic in the step, for the first reader to raise again.
    panic: Option<Box<dyn Any + Send>>,
    /// The step panicked: the world may be half stepped, so it is never handed out again
    /// (every later way in panics too, `pending` stays set to send them here).
    poisoned: bool,
    /// When the step was handed off, and what it took on its thread.
    handed: Option<Instant>,
    step_secs: f64,
}

/// The step thread's and the readers' meeting point, one per [`DeferredWorld`].
#[derive(Default)]
struct Gate {
    /// A step was handed off and nobody has waited for it yet: the readers' fast path.
    /// Set before the step is handed over; cleared only once the step thread let go of the
    /// world (under `state`'s lock), so a reader that finds it clear sees the whole step.
    pending: AtomicBool,
    state: Mutex<State>,
    done: Condvar,
    stats: Mutex<Stats>,
    /// The last step waited for: its time on the step thread, until taken
    /// ([`DeferredWorld::take_step_secs`]).
    last_step: Mutex<Option<f64>>,
}

impl Gate {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Sums over one report window.
#[derive(Default)]
struct Stats {
    steps: u32,
    step_secs: f64,
    overlap_secs: f64,
    wait_secs: f64,
    /// Steps already over when first read (no wait at all).
    unwaited: u32,
    first_readers: HashMap<&'static Location<'static>, u32>,
}

impl Stats {
    /// The report line, once the window holds [`REPORT_EVERY`] seconds of steps.
    fn report(&mut self, dt: f32) -> Option<String> {
        if self.steps == 0 || f64::from(self.steps) * f64::from(dt) < REPORT_EVERY {
            return None;
        }
        let n = f64::from(self.steps);
        let (top, count) = self.first_readers.iter().max_by_key(|(at, n)| (**n, std::cmp::Reverse((at.file(), at.line())))).map(|(at, n)| (format!("{}:{}", at.file(), at.line()), *n)).unwrap_or_default();
        let line = format!(
            "physics: step off the chain: {} steps, {:.3} ms a step on its thread, the frame went on {:.3} ms beside it, then waited {:.3} ms ({} not waited for); first reader most often {top} ({count} of {}), {} places in all",
            self.steps,
            self.step_secs / n * 1e3,
            self.overlap_secs / n * 1e3,
            self.wait_secs / n * 1e3,
            self.unwaited,
            self.steps,
            self.first_readers.len(),
        );
        *self = Stats::default();
        Some(line)
    }
}

/// A step handed to the step thread: the world (owned by a [`DeferredWorld`], which waits
/// for the step before it lets anyone near the world or frees it) and its gate.
struct Job {
    world: WorldPtr,
    gate: Arc<Gate>,
}

struct WorldPtr(NonNull<PhysWorld>);

// SAFETY: the pointer is the `DeferredWorld`'s heap world; while the job runs nothing else
// touches it (every access waits on the gate) and `PhysWorld` is `Send`.
unsafe impl Send for WorldPtr {}

/// The step thread, started with the first handed-off step; `None` if it could not start
/// (the steps then run in place).
fn step_thread() -> Option<&'static Mutex<Sender<Job>>> {
    static THREAD: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();
    THREAD
        .get_or_init(|| {
            let (tx, rx) = channel::<Job>();
            let spawned = std::thread::Builder::new().name("nvf-phys-step".into()).spawn(move || {
                while let Ok(job) = rx.recv() {
                    let began = Instant::now();
                    let result = {
                        let _span = info_span!("phys::step_off_chain").entered();
                        // SAFETY: see `WorldPtr`; the world outlives the job because its owner
                        // waits for `busy` to clear before it frees it.
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { (*job.world.0.as_ptr()).step() }))
                    };
                    let mut s = job.gate.lock();
                    s.busy = false;
                    s.step_secs = began.elapsed().as_secs_f64();
                    if let Err(p) = result {
                        s.panic = Some(p);
                        s.poisoned = true;
                    }
                    drop(s);
                    job.gate.done.notify_all();
                }
            });
            match spawned {
                Ok(_) => Some(Mutex::new(tx)),
                Err(e) => {
                    warn!("physics: the step thread did not start ({e}): steps stay on the frame's chain");
                    None
                }
            }
        })
        .as_ref()
}

/// The physics world, which a step may be running on another thread
/// ([`DeferredWorld::step_off_chain`]): every way in waits for it first.
pub struct DeferredWorld {
    /// The world, on the heap so its address holds while the wrapper moves (`PhysState`s
    /// are swapped whole at a seamless crossing); owned (`Box::into_raw`), freed in `Drop`.
    world: NonNull<PhysWorld>,
    gate: Arc<Gate>,
}

// SAFETY: `PhysWorld` is `Send` and `Sync` (it lives in a Bevy resource); the gate keeps the
// step thread's use of the world apart from everyone else's.
unsafe impl Send for DeferredWorld {}
unsafe impl Sync for DeferredWorld {}

const _: () = {
    const fn send_sync<T: Send + Sync>() {}
    send_sync::<PhysWorld>();
};

impl DeferredWorld {
    pub fn new(world: PhysWorld) -> DeferredWorld {
        DeferredWorld { world: NonNull::from(Box::leak(Box::new(world))), gate: Arc::default() }
    }

    /// Whether a handed-off step has not been waited for yet.
    pub fn pending(&self) -> bool {
        self.gate.pending.load(Ordering::Acquire)
    }

    /// Wait for a step under way, if any. `at`: where the reader is, for the report.
    #[inline]
    fn settle(&self, at: &'static Location<'static>) {
        if self.gate.pending.load(Ordering::Acquire) {
            self.join(at);
        }
    }

    #[cold]
    #[inline(never)]
    fn join(&self, at: &'static Location<'static>) {
        let began = Instant::now();
        let mut s = self.gate.lock();
        let waited = s.busy;
        if waited {
            let _span = info_span!("phys::step_join").entered();
            while s.busy {
                s = self.gate.done.wait(s).unwrap_or_else(PoisonError::into_inner);
            }
        }
        if s.poisoned {
            // The step panicked: the first reader raises its panic, every later one panics
            // as well; `pending` stays set, so nobody gets the half-stepped world.
            let panic = s.panic.take();
            drop(s);
            match panic {
                Some(p) => std::panic::resume_unwind(p),
                None => panic!("physics: the step off the chain panicked; the world is not used after it"),
            }
        }
        // Another reader may have waited for this step while this one took the lock.
        if !self.gate.pending.load(Ordering::Acquire) {
            return;
        }
        let (handed, step_secs) = (s.handed.take(), s.step_secs);
        self.gate.pending.store(false, Ordering::Release);
        drop(s);
        *self.gate.last_step.lock().unwrap_or_else(PoisonError::into_inner) = Some(step_secs);
        let mut st = self.gate.stats.lock().unwrap_or_else(PoisonError::into_inner);
        st.steps += 1;
        st.step_secs += step_secs;
        st.overlap_secs += handed.map_or(0.0, |h| began.saturating_duration_since(h).as_secs_f64());
        st.wait_secs += began.elapsed().as_secs_f64();
        st.unwaited += u32::from(!waited);
        *st.first_readers.entry(at).or_default() += 1;
    }

    /// The time on the step thread of the last step off the chain, once (waiting for a step
    /// under way first). The player's step does not time that step, so the physics rate's
    /// guard (`crate::phys_rate::PhysRate::frame_secs`) gets it from here.
    #[track_caller]
    pub fn take_step_secs(&self) -> Option<f64> {
        self.settle(Location::caller());
        self.gate.last_step.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// Advance one fixed step on the step thread and return at once. The next way into the
    /// world waits for it. With no step thread, the step runs here.
    #[track_caller]
    pub fn step_off_chain(&mut self) {
        let at = Location::caller();
        self.settle(at);
        // The window's report, from the steps waited for so far.
        let dt = self.params.dt;
        if let Some(line) = self.gate.stats.lock().unwrap_or_else(PoisonError::into_inner).report(dt) {
            info!("{line}");
        }
        let Some(thread) = step_thread() else {
            self.step();
            return;
        };
        {
            let mut s = self.gate.lock();
            s.busy = true;
            s.panic = None;
            s.handed = Some(Instant::now());
        }
        self.gate.pending.store(true, Ordering::Release);
        let job = Job { world: WorldPtr(self.world), gate: self.gate.clone() };
        let sent = thread.lock().unwrap_or_else(PoisonError::into_inner).send(job);
        if sent.is_err() {
            // The step thread is gone: nothing holds the world; step it here.
            self.gate.lock().busy = false;
            self.gate.pending.store(false, Ordering::Release);
            warn!("physics: the step thread stopped: this step runs on the frame's chain");
            self.step();
        }
    }
}

impl From<PhysWorld> for DeferredWorld {
    fn from(world: PhysWorld) -> Self {
        DeferredWorld::new(world)
    }
}

impl Deref for DeferredWorld {
    type Target = PhysWorld;

    #[inline]
    #[track_caller]
    fn deref(&self) -> &PhysWorld {
        self.settle(Location::caller());
        // SAFETY: no step is under way (just waited for), and a new one needs `&mut self`.
        unsafe { self.world.as_ref() }
    }
}

impl DerefMut for DeferredWorld {
    #[inline]
    #[track_caller]
    fn deref_mut(&mut self) -> &mut PhysWorld {
        self.settle(Location::caller());
        // SAFETY: as in `deref`, and `&mut self` is exclusive.
        unsafe { self.world.as_mut() }
    }
}

impl Drop for DeferredWorld {
    fn drop(&mut self) {
        // Wait for a step under way: the step thread holds the world until then.
        let mut s = self.gate.lock();
        while s.busy {
            s = self.gate.done.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        let panic = s.panic.take();
        drop(s);
        // SAFETY: made by `Box::leak` in `new`, freed once, nobody else holds it now.
        drop(unsafe { Box::from_raw(self.world.as_ptr()) });
        if let Some(p) = panic.filter(|_| !std::thread::panicking()) {
            std::panic::resume_unwind(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_phys::PhysParams;

    fn world() -> PhysWorld {
        PhysWorld::new(PhysParams { dt: 1.0 / 60.0, ..Default::default() })
    }

    /// Steps off the chain count and time exactly as steps in place, whatever reads first.
    #[test]
    fn a_step_off_the_chain_is_the_step_in_place() {
        let mut here = world();
        let mut off = DeferredWorld::new(world());
        for _ in 0..5 {
            here.step();
            off.step_off_chain();
        }
        assert_eq!((off.steps(), off.stepped_secs()), (here.steps(), here.stepped_secs()));
        assert!(!off.pending(), "the read waited for the step");
    }

    /// The first reader is recorded where it reads, once per step.
    #[test]
    fn the_first_reader_is_recorded_once_per_step() {
        let mut off = DeferredWorld::new(world());
        off.step_off_chain();
        let _ = off.steps();
        let _ = off.steps();
        let st = off.gate.stats.lock().unwrap();
        assert_eq!(st.steps, 1);
        assert_eq!(st.first_readers.values().sum::<u32>(), 1);
        assert!(st.first_readers.keys().all(|at| at.file().ends_with("deferred.rs")));
    }

    /// Dropping (or moving) the wrapper with a step under way waits for it.
    #[test]
    fn a_world_moved_or_dropped_mid_step_waits_for_it() {
        let mut a = DeferredWorld::new(world());
        let mut b = DeferredWorld::new(world());
        a.step_off_chain();
        std::mem::swap(&mut a, &mut b);
        assert_eq!((a.steps(), b.steps()), (0, 1));
        b.step_off_chain();
        drop(b);
    }

    /// The report waits for its window and names the place read first most often.
    #[test]
    fn the_report_names_the_most_frequent_first_reader() {
        let mut st = Stats::default();
        assert_eq!(st.report(1.0 / 60.0), None);
        let here = Location::caller();
        st.steps = 600;
        st.first_readers.insert(here, 600);
        let line = st.report(1.0 / 60.0).expect("ten seconds of steps");
        assert!(line.contains(&format!("{}:{} (600 of 600)", here.file(), here.line())), "{line}");
        assert_eq!(st.steps, 0, "a new window");
    }
}
