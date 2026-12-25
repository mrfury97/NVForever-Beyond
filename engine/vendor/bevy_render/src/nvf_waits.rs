//! NVForever (#9254): where the main and the render thread are, and which of the calls that
//! can hold a frame up are under way, for the stall watch (nvforever `stall_watch.rs`), which
//! reads them from a thread of its own when no frame has been drawn for a while; and how long
//! each took so far, for a long frame's parts (#3043, nvforever `frame_parts.rs`), which takes
//! the difference between two frames. Tested there: this crate's own tests are not run.
//!
//! A [`Stage`] is a store, a clock read and a lock nobody else waits for, a set of [`Sets`] two
//! atomic ors, a [`Spot`] a few atomic additions and two clock reads. The names are fixed
//! texts, so nothing of the player's is in them.

use alloc::{vec, vec::Vec};
use core::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering::Relaxed};
use core::time::Duration;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

/// A call that can take long: how many threads are in it now, how often it was entered and
/// the time in the calls that ended, of all threads together.
pub struct Spot {
    name: &'static str,
    inside: AtomicU32,
    entered: AtomicU32,
    ns: AtomicU64,
}

impl Spot {
    pub const fn new(name: &'static str) -> Self {
        Self { name, inside: AtomicU32::new(0), entered: AtomicU32::new(0), ns: AtomicU64::new(0) }
    }

    /// In it until the guard is dropped, by a panic too.
    #[must_use]
    pub fn enter(&'static self) -> Inside {
        self.inside.fetch_add(1, Relaxed);
        self.entered.fetch_add(1, Relaxed);
        Inside(self, Instant::now())
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn inside(&self) -> u32 {
        self.inside.load(Relaxed)
    }

    /// Entries since the start (it wraps).
    pub fn entered(&self) -> u32 {
        self.entered.load(Relaxed)
    }

    /// Time in the calls that ended, since the start.
    pub fn spent(&self) -> Duration {
        Duration::from_nanos(self.ns.load(Relaxed))
    }
}

/// See [`Spot::enter`].
pub struct Inside(&'static Spot, Instant);

impl Drop for Inside {
    fn drop(&mut self) {
        self.0.ns.fetch_add(self.1.elapsed().as_nanos() as u64, Relaxed);
        self.0.inside.fetch_sub(1, Relaxed);
    }
}

/// The part of its frame a thread entered last, one of `names` (at most [`STAGES`]), and the
/// time in each since the start. One thread at a time enters them.
pub struct Stage {
    names: &'static [&'static str],
    at: AtomicU8,
    spent: Mutex<Spent>,
}

pub const STAGES: usize = 11;

#[derive(Clone, Copy)]
struct Spent {
    at: usize,
    since: Option<Instant>,
    ended: [Duration; STAGES],
}

impl Stage {
    pub const fn new(names: &'static [&'static str]) -> Self {
        assert!(names.len() <= STAGES);
        Self { names, at: AtomicU8::new(0), spent: Mutex::new(Spent { at: 0, since: None, ended: [Duration::ZERO; STAGES] }) }
    }

    pub fn set(&self, at: u8) {
        self.at.store(at, Relaxed);
        let mut spent = self.spent.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if let Some(since) = spent.since.replace(now) {
            let was = spent.at;
            spent.ended[was] += now - since;
        }
        spent.at = usize::from(at).min(STAGES - 1);
    }

    /// The time in each stage up to now, the one it is in included; nothing before the first
    /// [`Stage::set`].
    pub fn spent(&self) -> [Duration; STAGES] {
        let spent = *self.spent.lock().unwrap_or_else(PoisonError::into_inner);
        let mut times = spent.ended;
        if let Some(since) = spent.since {
            times[spent.at] += since.elapsed();
        }
        times
    }

    pub fn names(&self) -> &'static [&'static str] {
        self.names
    }

    pub fn name(&self) -> &'static str {
        self.names.get(usize::from(self.at.load(Relaxed))).copied().unwrap_or("?")
    }
}

/// The main thread's stages, in a frame's order ([`MAIN`]).
pub mod main_stage {
    pub const START: u8 = 0;
    pub const FIRST: u8 = 1;
    pub const PRE_UPDATE: u8 = 2;
    pub const FIXED: u8 = 3;
    pub const UPDATE: u8 = 4;
    pub const SPAWN_SCENE: u8 = 5;
    pub const POST_UPDATE: u8 = 6;
    pub const LAST: u8 = 7;
    pub const RENDER_WAIT: u8 = 8;
    pub const EXTRACT: u8 = 9;
    pub const EVENTS: u8 = 10;
}

/// Which sets of the render thread's schedule are open: begun, and not seen to end. The sets
/// are ordered only where two systems touch the same data (`chain_weak`), so several are open
/// at once, and which of them holds the frame up is not known from this: a system of a later
/// set can run while an earlier set waits for it (an exclusive system waits for every running
/// one). An end is seen by a system after the set, which nothing waits for and which can come
/// late for the same reason.
pub struct Sets {
    names: &'static [&'static str],
    begun: AtomicU16,
    ended: AtomicU16,
}

/// The bit of `ended` that says no frame is being rendered.
const IDLE: u16 = 1 << 15;

impl Sets {
    /// At most 15 names, in the schedule's order.
    pub const fn new(names: &'static [&'static str]) -> Self {
        Self { names, begun: AtomicU16::new(0), ended: AtomicU16::new(IDLE) }
    }

    pub fn begin_frame(&self) {
        self.begun.store(0, Relaxed);
        self.ended.store(0, Relaxed);
    }

    pub fn end_frame(&self) {
        self.ended.store(IDLE, Relaxed);
    }

    pub fn begin(&self, set: u8) {
        self.begun.fetch_or(1 << set, Relaxed);
    }

    pub fn end(&self, set: u8) {
        self.ended.fetch_or(1 << set, Relaxed);
    }

    pub fn names(&self) -> &'static [&'static str] {
        self.names
    }

    /// The sets open now, or why there is none.
    pub fn open(&self) -> Vec<&'static str> {
        let (begun, ended) = (self.begun.load(Relaxed), self.ended.load(Relaxed));
        if ended & IDLE != 0 {
            return vec!["none, waiting for the main thread"];
        }
        let open: Vec<_> = self.names.iter().enumerate().filter(|(i, _)| begun & !ended & (1 << i) != 0).map(|(_, name)| *name).collect();
        if open.is_empty() { vec!["none"] } else { open }
    }
}

pub static MAIN: Stage = Stage::new(&[
    "the start",
    "First",
    "PreUpdate",
    "the fixed steps",
    "Update",
    "SpawnScene",
    "PostUpdate",
    "Last",
    "waiting for the render thread",
    "extract",
    "the window's events",
]);

/// The render thread's stages ([`RENDER_PART`]), with pipelined rendering.
pub mod render_stage {
    pub const IDLE: u8 = 0;
    pub const PREPARE: u8 = 1;
    pub const RECORD: u8 = 2;
    pub const CLEANUP: u8 = 3;
}

/// Where the render thread is: the render graph runs alone, so what comes before and after it
/// is told apart for certain, which the sets of [`RENDER`] are not.
pub static RENDER_PART: Stage = Stage::new(&["waiting for the main thread", "before the frame is recorded", "recording the frame", "after the frame is recorded"]);

/// The sets of `RenderSystems` that are marked, in order (nvforever `stall_watch.rs` adds the
/// marks): the names say what they do.
pub static RENDER: Sets = Sets::new(&["ExtractCommands", "PrepareAssets", "CreateViews", "Specialize", "PrepareViews", "Queue", "PhaseSort", "Prepare", "Render", "Cleanup"]);

/// The render graph recorded and submitted (`render_system`, which runs alone).
pub static DRAWING: Spot = Spot::new("recording the frame");
/// The render thread waits for a pipeline (`PipelineCache::block_on_render_pipeline`).
pub static PIPELINE_WAIT: Spot = Spot::new("a frame held for a pipeline");
/// Pipelines asked for and not ready, those being compiled among them.
pub static PIPELINES_ASKED: Spot = Spot::new("pipelines not ready");
pub static PIPELINES_COMPILING: Spot = Spot::new("pipelines compiling");
pub static ACQUIRE: Spot = Spot::new("taking the window's next image");
pub static PRESENT: Spot = Spot::new("presenting");
pub static SUBMIT: Spot = Spot::new("submitting to the GPU");
/// A screenshot's pixels on their way back from the GPU.
pub static SCREENSHOT: Spot = Spot::new("screenshot readback");

/// The spots of this crate.
pub static SPOTS: [&Spot; 8] = [&DRAWING, &PIPELINE_WAIT, &PIPELINES_ASKED, &PIPELINES_COMPILING, &ACQUIRE, &PRESENT, &SUBMIT, &SCREENSHOT];
