use super::{Engine, EPOCH_PERIOD};
use anyhow::{Context, Result};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

pub(super) static TICKERS: TickerPool = TickerPool(Mutex::new(None));

pub(super) struct TickerPool(Mutex<Option<SharedTicker>>);

struct SharedTicker {
    hosts: usize,
    state: Arc<(Mutex<Activity>, Condvar)>,
    worker: JoinHandle<()>,
}

#[derive(Default)]
struct Activity {
    ticks: usize,
    shutdown: bool,
}

impl TickerPool {
    pub(super) fn acquire(&self, engine: &Engine) -> Result<TickerLease<'_>> {
        let mut shared = self.0.lock().unwrap();
        if shared.is_none() {
            *shared = Some(SharedTicker::start(engine.clone())?);
        }
        let ticker = shared.as_mut().unwrap();
        ticker.hosts += 1;
        Ok(TickerLease {
            pool: self,
            state: Arc::clone(&ticker.state),
        })
    }
}

impl SharedTicker {
    fn start(engine: Engine) -> Result<Self> {
        // The Luau engine enables exceptions; its stores have a separate epoch counter.
        let script_engine = super::script_host_engine()?.clone();
        let state = Arc::new((Mutex::new(Activity::default()), Condvar::new()));
        let worker_state = Arc::clone(&state);
        let (ready, started) = std::sync::mpsc::sync_channel(0);
        let worker = std::thread::Builder::new()
            .name("codemod-epoch".into())
            .spawn(move || {
                let (activity, wake) = &*worker_state;
                if ready.send(()).is_err() {
                    return;
                }
                loop {
                    let ready = wake
                        .wait_while(activity.lock().unwrap(), |state| {
                            state.ticks == 0 && !state.shutdown
                        })
                        .unwrap();
                    if ready.shutdown {
                        break;
                    }
                    drop(ready);
                    let mut next = Instant::now() + EPOCH_PERIOD;
                    while activity.lock().unwrap().ticks != 0 {
                        let now = Instant::now();
                        if now >= next {
                            engine.increment_epoch();
                            script_engine.increment_epoch();
                            next = now + EPOCH_PERIOD;
                        } else {
                            std::hint::spin_loop();
                        }
                    }
                }
            })?;
        if let Err(error) = started.recv() {
            let _ = worker.join();
            return Err(error).context("start code-mod epoch ticker");
        }
        Ok(Self {
            hosts: 0,
            state,
            worker,
        })
    }
}

pub(super) struct TickerLease<'a> {
    pool: &'a TickerPool,
    state: Arc<(Mutex<Activity>, Condvar)>,
}

impl TickerLease<'_> {
    pub(super) fn enter(&self) -> EpochGuard<'_> {
        let (activity, wake) = &*self.state;
        activity.lock().unwrap().ticks += 1;
        wake.notify_one();
        EpochGuard(&self.state.0)
    }
}

impl Drop for TickerLease<'_> {
    fn drop(&mut self) {
        let mut shared = self.pool.0.lock().unwrap();
        let ticker = shared.as_mut().unwrap();
        ticker.hosts -= 1;
        if ticker.hosts == 0 {
            let ticker = shared.take().unwrap();
            ticker.state.0.lock().unwrap().shutdown = true;
            ticker.state.1.notify_one();
            // Keep the pool locked until the old worker exits. A concurrent host
            // can then start a new worker without overlapping epoch sources.
            if ticker.worker.join().is_err() {
                tracing::error!("code-mod epoch ticker panicked");
            }
        }
    }
}

pub(super) struct EpochGuard<'a>(&'a Mutex<Activity>);

impl Drop for EpochGuard<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().ticks -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_lease_joins_worker_and_next_lease_restarts_it() {
        let pool = TickerPool(Mutex::new(None));
        let engine = Engine::default();
        let first = pool.acquire(&engine).unwrap();
        let second = pool.acquire(&engine).unwrap();
        let worker = Arc::downgrade(&first.state);
        assert!(Arc::ptr_eq(&first.state, &second.state));
        drop(first);
        assert!(worker.upgrade().is_some());
        {
            let _tick = second.enter();
            assert_eq!(second.state.0.lock().unwrap().ticks, 1);
        }
        drop(second);
        assert!(
            worker.upgrade().is_none(),
            "the worker still holds the state"
        );
        assert!(pool.0.lock().unwrap().is_none());
        let again = pool.acquire(&engine).unwrap();
        assert_eq!(again.state.0.lock().unwrap().ticks, 0);
    }
}
