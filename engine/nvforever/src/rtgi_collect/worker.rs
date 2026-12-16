//! The one worker of a visit's room (docs/design/rtgi-collect.md "The worker") [design]: one
//! thread at a time with a cancel flag, keyed by the visit ([`Place`]: cell, travels, game),
//! looked at once a frame and never joined on one. Another visit cancels it; what it gives after
//! that is dropped, and only then is the current visit looked at again. No queue: the job of
//! slice 7 coalesces requests.

use crate::rtgi_volume::Place;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// What a look at the worker finds.
#[derive(Debug, PartialEq)]
pub(crate) enum Polled<T> {
    /// Nothing at work.
    Idle,
    Busy,
    /// The current visit's result; an error is a panic in the work.
    Done(Result<T, String>),
    /// A finished one of another visit, or one cancelled: dropped.
    Stale,
}

struct Job<T> {
    place: Place,
    cancel: Arc<AtomicBool>,
    handle: JoinHandle<()>,
    /// In a lock so that the worker may live in a resource.
    done: Mutex<Receiver<Result<T, String>>>,
}

/// Nobody waits for it any more: it is asked to stop, and runs out on its own.
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct Worker<T> {
    job: Option<Job<T>>,
}

impl<T> Default for Worker<T> {
    fn default() -> Self {
        Worker { job: None }
    }
}

impl<T: Send + 'static> Worker<T> {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// `work` for `place` on a thread of its own, given a check that says whether to stop. Not
    /// while one is at work, a cancelled one too; an error where no thread is to be had.
    pub(crate) fn start(&mut self, place: Place, work: impl FnOnce(&(dyn Fn() -> bool + Sync)) -> T + Send + 'static) -> Result<(), String> {
        if self.busy() {
            return Err("the worker is busy".into());
        }
        let (send, done) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let handle = std::thread::Builder::new()
            .name("rtgi collect".into())
            .spawn(move || {
                let stop = move || flag.load(Ordering::Relaxed);
                let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&stop)));
                let out = out.map_err(|p| p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "a panic".into()));
                // Nobody listens any more: the visit or the run is over.
                let _ = send.send(out);
            })
            .map_err(|e| format!("no thread: {e}"))?;
        self.job = Some(Job { place, cancel, handle, done: Mutex::new(done) });
        Ok(())
    }

    /// Ask the work at hand to stop: what it gives is dropped ([`Polled::Stale`]).
    pub(crate) fn cancel(&self) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Looked at with the visit of this frame: another one cancels the work; a finished one gives
    /// its result only to the visit it was for and that never cancelled it.
    pub(crate) fn poll(&mut self, current: Option<Place>) -> Polled<T> {
        let Some(job) = &self.job else { return Polled::Idle };
        if current != Some(job.place) {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if !job.handle.is_finished() {
            return Polled::Busy;
        }
        let job = self.job.take().expect("there is one");
        let out = job.done.lock().map(|r| r.try_recv());
        match out {
            Ok(Ok(out)) if !job.cancel.load(Ordering::Relaxed) => Polled::Done(out),
            _ => Polled::Stale,
        }
    }
}
