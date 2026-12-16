//! The 0.4 motion tier driver (docs/design/code-mods-0.4-animation.md §4-5).
//!
//! The engine calls [`Host::motion_prepare`] before movement and
//! [`Host::pose_finalize`] after its own animation, once per mod that holds
//! claims, with that mod's claimed actors. Calls are budgeted by epoch
//! interruption like the visual tier. Bad output for one actor is refused for
//! that actor only (it falls back to vanilla this frame). A trap or an overrun
//! stops the motion instance, as on the visual tier: a component instance that
//! trapped cannot be entered again [observed: wasmtime "cannot enter component
//! instance" after an epoch trap, phase4a_tests.rs]. The next call starts a new
//! instance from the same component, at most [`MAX_MOTION_RESTARTS`] times per
//! generation; the engine resends skeletons and starts each actor's state anew.

use super::{
    contain_host_panic, motion_workers, v04, Host, RetireReason, Tier, VisualLog, EPOCH_PERIOD,
    MAX_MOTION_WORKERS,
};
use crate::motion_capture::{
    digest, Answer, CallInput, Capture, CapturedCall, ReplayReport, MAX_CAPTURED_CALLS,
};
use crate::phase4a::{
    validate_motion_outputs, validate_pose_outputs, ActorFrameIn, ActorPost, AnimKey, CallBuffer,
    DebugShape, MotionOut, OutputError, PoseOut, RigCommand,
};
use std::time::{Duration, Instant};

/// Times a stopped motion instance is started again before the mod's motion
/// tier stays off until it is reloaded.
pub const MAX_MOTION_RESTARTS: u32 = 3;

/// Why a motion-tier call produced nothing; the engine uses vanilla this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MotionCallError {
    /// The mod has no running motion instance (never had one, or it stopped).
    NoMotionTier,
    /// Less budget left than one epoch; the call was not made.
    NoBudget,
    /// The call trapped or overran and the instance was stopped.
    Stopped(String),
}

impl std::fmt::Display for MotionCallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoMotionTier => f.write_str("no motion instance"),
            Self::NoBudget => f.write_str("motion budget spent"),
            Self::Stopped(e) => write!(f, "motion instance stopped: {e}"),
        }
    }
}

impl std::error::Error for MotionCallError {}

/// Validated `on-motion-prepare` results for one mod.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct MotionPrepared {
    pub outputs: Vec<MotionOut>,
    pub refused: Vec<OutputError>,
    /// `anim-events.emit` keys from this call, in order.
    pub keys: Vec<(u32, AnimKey)>,
    /// `physical-rig` commands from this call, in order.
    pub rig: Vec<RigCommand>,
    /// `motion-debug` shapes from this call, for this frame's drawing.
    pub debug: Vec<DebugShape>,
}

/// Validated `on-pose-finalize` results for one mod.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PoseFinalized {
    pub poses: Vec<PoseOut>,
    pub refused: Vec<OutputError>,
    /// `anim-events.emit` keys from this call, in order.
    pub keys: Vec<(u32, AnimKey)>,
    /// `physical-rig` commands from this call, in order.
    pub rig: Vec<RigCommand>,
    /// `motion-debug` shapes from this call, for this frame's drawing.
    pub debug: Vec<DebugShape>,
}

impl Host {
    /// Mods with a running motion instance, in load order.
    pub fn motion_mods(&self) -> Vec<String> {
        self.mods
            .iter()
            .filter(|m| m.motion.is_some())
            .map(|m| m.id.clone())
            .collect()
    }

    /// Call `on-motion-prepare` on `mod_id`'s motion instance with its claimed
    /// actors' frames. Outputs for actors not in `frames`, duplicates and bad
    /// values are refused one by one (those actors fall back to vanilla).
    pub fn motion_prepare(
        &mut self,
        mod_id: &str,
        dt: f32,
        frames: Vec<ActorFrameIn>,
        budget: Duration,
    ) -> Result<MotionPrepared, MotionCallError> {
        let kept = self
            .capture_begin()
            .then(|| CallInput::Prepare(frames.clone()));
        let result = self.motion_prepare_call(mod_id, dt, frames, budget);
        self.capture_end(mod_id, dt, kept, &result);
        result
    }

    fn motion_prepare_call(
        &mut self,
        mod_id: &str,
        dt: f32,
        frames: Vec<ActorFrameIn>,
        budget: Duration,
    ) -> Result<MotionPrepared, MotionCallError> {
        let sent: Vec<u32> = frames.iter().map(|f| f.actor).collect();
        let frames: Vec<_> = frames.into_iter().map(v04::to_wit_frame).collect();
        let call = move |tier: &mut Tier, frames| {
            let func = tier
                .on_motion_prepare
                .ok_or_else(|| wasmtime::Error::msg("on-motion-prepare is not exported"))?;
            let (out,) =
                super::Bridge::without_game(func.call_async(&mut tier.store, (dt, frames)))?;
            Ok(out)
        };
        let (raw, buffer) = if self.splits(mod_id, frames.len()) {
            self.call_split(mod_id, budget, frames, |f| f.actor, call)?
        } else {
            self.call_motion(mod_id, budget, sent.clone(), move |tier| call(tier, frames))?
        };
        let raw = raw.into_iter().map(v04::from_wit_motion_out).collect();
        let (outputs, refused) = validate_motion_outputs(&sent, raw);
        Ok(MotionPrepared {
            outputs,
            refused,
            keys: buffer.keys,
            rig: buffer.rig,
            debug: buffer.debug,
        })
    }

    /// Call `on-pose-finalize` on `mod_id`'s motion instance with its claimed
    /// actors' post-movement state. Poses are checked against each actor's
    /// skeleton size.
    pub fn pose_finalize(
        &mut self,
        mod_id: &str,
        dt: f32,
        posts: Vec<ActorPost>,
        budget: Duration,
    ) -> Result<PoseFinalized, MotionCallError> {
        let kept = self
            .capture_begin()
            .then(|| CallInput::Finalize(posts.clone()));
        let result = self.pose_finalize_call(mod_id, dt, posts, budget);
        self.capture_end(mod_id, dt, kept, &result);
        result
    }

    fn pose_finalize_call(
        &mut self,
        mod_id: &str,
        dt: f32,
        posts: Vec<ActorPost>,
        budget: Duration,
    ) -> Result<PoseFinalized, MotionCallError> {
        let sent: Vec<(u32, usize)> = posts.iter().map(|p| (p.actor, p.bone_count)).collect();
        let posts: Vec<_> = posts.into_iter().map(v04::to_wit_post).collect();
        let actors = sent.iter().map(|&(a, _)| a).collect();
        let call = move |tier: &mut Tier, posts| {
            let func = tier
                .on_pose_finalize
                .ok_or_else(|| wasmtime::Error::msg("on-pose-finalize is not exported"))?;
            let (out,) =
                super::Bridge::without_game(func.call_async(&mut tier.store, (dt, posts)))?;
            Ok(out)
        };
        let (raw, buffer) = if self.splits(mod_id, posts.len()) {
            self.call_split(mod_id, budget, posts, |p| p.actor, call)?
        } else {
            self.call_motion(mod_id, budget, actors, move |tier| call(tier, posts))?
        };
        let raw = raw.into_iter().map(v04::from_wit_pose_out).collect();
        let (poses, refused) = validate_pose_outputs(&sent, raw);
        Ok(PoseFinalized {
            poses,
            refused,
            keys: buffer.keys,
            rig: buffer.rig,
            debug: buffer.debug,
        })
    }

    /// Start keeping every motion call (record and replay, `motion_capture`),
    /// dropping a capture under way. Needs the motion host.
    pub fn start_motion_capture(&mut self) -> bool {
        if self.tape.is_none() {
            return false;
        }
        self.capture = Some(Capture::new());
        true
    }

    pub fn motion_capturing(&self) -> bool {
        self.capture.is_some()
    }

    /// Stop keeping motion calls; the capture.
    pub fn finish_motion_capture(&mut self) -> Option<Capture> {
        self.capture.take()
    }

    /// Whether this call is kept; if so, the tape starts recording.
    fn capture_begin(&self) -> bool {
        let keep = self
            .capture
            .as_ref()
            .is_some_and(|c| c.calls.len() < MAX_CAPTURED_CALLS);
        if let (true, Some(tape)) = (keep, &self.tape) {
            tape.begin_recording();
        }
        keep
    }

    fn capture_end<T: std::fmt::Debug>(
        &mut self,
        mod_id: &str,
        dt: f32,
        input: Option<CallInput>,
        result: &Result<T, MotionCallError>,
    ) {
        let Some(input) = input else { return };
        let answers: Vec<Answer> = self
            .tape
            .as_ref()
            .map(|t| t.end_recording())
            .unwrap_or_default();
        if let Some(c) = self.capture.as_mut() {
            c.calls.push(CapturedCall {
                mod_id: mod_id.to_owned(),
                dt,
                input,
                answers,
                outcome: outcome_digest(result),
            });
        }
    }

    /// Feed `capture`'s calls to the loaded mods in order, each with its taped
    /// answers, and compare each result with the captured one. Calls for a
    /// mod without a motion instance are skipped.
    pub fn replay_motion(&mut self, capture: &Capture, budget: Duration) -> ReplayReport {
        let mut report = ReplayReport {
            calls: capture.calls.len(),
            ..Default::default()
        };
        let loaded = self.motion_mods();
        for (i, call) in capture.calls.iter().enumerate() {
            if !loaded.contains(&call.mod_id) {
                report.skipped += 1;
                continue;
            }
            if let Some(t) = &self.tape {
                t.begin_replay(call.answers.clone());
            }
            let started = Instant::now();
            let outcome = match &call.input {
                CallInput::Prepare(f) => outcome_digest(&self.motion_prepare_call(
                    &call.mod_id,
                    call.dt,
                    f.clone(),
                    budget,
                )),
                CallInput::Finalize(p) => outcome_digest(&self.pose_finalize_call(
                    &call.mod_id,
                    call.dt,
                    p.clone(),
                    budget,
                )),
            };
            report.micros += started.elapsed().as_micros();
            if let Some(t) = &self.tape {
                let (missed, left) = t.end_replay();
                report.missed_answers += missed;
                report.unused_answers += left;
            }
            if outcome == call.outcome {
                report.matched += 1;
            } else {
                report.differed_total += 1;
                if report.differed.len() < 32 {
                    report.differed.push(i);
                }
            }
        }
        report
    }

    /// Start `mod_id`'s motion instance again if it stopped and restarts are
    /// left. Its init runs as at load; a failing init uses up the restart.
    fn restart_motion(&mut self, mod_id: &str) {
        let Some(i) = self.mods.iter().position(|m| m.id == mod_id) else {
            return;
        };
        let m = &self.mods[i];
        if m.motion.is_some() || m.motion_restarts >= MAX_MOTION_RESTARTS {
            return;
        }
        let (Some(start), Some(gameplay)) = (m.motion_start.clone(), m.gameplay.as_ref()) else {
            return;
        };
        let extensions = gameplay.store.data().extensions.visual_config();
        self.mods[i].motion_restarts += 1;
        let attempt = self.mods[i].motion_restarts;
        let result = contain_host_panic(|| {
            self.instantiate(
                &start.pre,
                &start.manifest,
                super::Limits {
                    used: 0,
                    total: start.total.clone(),
                    reclaim: None,
                },
                None,
                extensions,
                super::script_host::GuestStart {
                    identity: super::InstanceIdentity {
                        index: start.index,
                        id: super::next_instance_id()?,
                    },
                    scripts: None,
                    check_only: false,
                    generation: start.generation,
                    tier: crate::modifiers::TierKind::Motion,
                    worker: 0,
                },
            )
        });
        match result {
            Ok(tier) => {
                tracing::info!(
                    "codemod[{mod_id}]: motion tier started again ({attempt} of {MAX_MOTION_RESTARTS})"
                );
                self.mods[i].motion = Some(tier);
            }
            Err(e) => {
                tracing::warn!("codemod[{mod_id}]: motion tier restart {attempt} failed: {e:?}")
            }
        }
    }

    fn call_motion<T>(
        &mut self,
        mod_id: &str,
        budget: Duration,
        actors: Vec<u32>,
        call: impl FnOnce(&mut Tier) -> wasmtime::Result<T>,
    ) -> Result<(T, CallBuffer), MotionCallError> {
        self.restart_motion(mod_id);
        let time = self.time;
        let Some(ticker) = &self.ticker else {
            return Err(MotionCallError::NoMotionTier);
        };
        let Some(module) = self.mods.iter_mut().find(|m| m.id == mod_id) else {
            return Err(MotionCallError::NoMotionTier);
        };
        let Some(tier) = module.motion.as_mut() else {
            return Err(MotionCallError::NoMotionTier);
        };
        let Some(epochs) = call_epochs(budget) else {
            return Err(MotionCallError::NoBudget);
        };
        let started = Instant::now();
        let (result, buffer) = {
            let _epoch = ticker.enter();
            run_on_tier(tier, time, epochs, actors, call)
        };
        match result {
            Ok(value) => {
                note_overrun(&module.id, &mut module.motion_overruns, started.elapsed(), budget);
                Ok((value, buffer))
            }
            Err(message) => {
                tracing::error!("codemod[{}]: motion tier stopped: {message}", module.id);
                module.motion = None;
                Err(MotionCallError::Stopped(message))
            }
        }
    }

    /// The most motion instances a mod runs (the player's Code Mods › Motion budget › Motion instances),
    /// 1 to [`MAX_MOTION_WORKERS`]. Applies to mods loaded after it.
    pub fn set_motion_workers(&mut self, workers: usize) {
        self.motion_workers = workers.clamp(1, MAX_MOTION_WORKERS);
    }

    /// Motion instances `mod_id` runs now (1 with no workers; 0 with none).
    pub fn motion_instances(&self, mod_id: &str) -> usize {
        self.mods.iter().find(|m| m.id == mod_id).map_or(0, |m| {
            usize::from(m.motion.is_some()) + m.motion_workers.len()
        })
    }

    /// Start mod `i`'s motion workers, as many as both it and the engine
    /// allow; one that fails to start is left out.
    pub(super) fn start_motion_workers(&mut self, i: usize) {
        let m = &self.mods[i];
        let (Some(start), Some(_), true) = (
            m.motion_start.clone(),
            m.gameplay.as_ref(),
            m.motion.is_some(),
        ) else {
            return;
        };
        let wanted = start
            .manifest
            .limits
            .motion_workers()
            .min(self.motion_workers);
        let id = m.id.clone();
        for worker in 1..wanted {
            let result = contain_host_panic(|| {
                self.instantiate(
                    &start.pre,
                    &start.manifest,
                    super::Limits {
                        used: 0,
                        total: start.total.clone(),
                        reclaim: None,
                    },
                    None,
                    self.mods[i]
                        .gameplay
                        .as_ref()
                        .map(|g| g.store.data().extensions.visual_config())
                        .unwrap_or_default(),
                    super::script_host::GuestStart {
                        identity: super::InstanceIdentity {
                            index: start.index,
                            id: super::next_instance_id()?,
                        },
                        scripts: None,
                        check_only: false,
                        generation: start.generation,
                        tier: crate::modifiers::TierKind::Motion,
                        worker: worker as u8,
                    },
                )
            });
            match result {
                Ok(tier) => self.mods[i].motion_workers.push(tier),
                Err(e) => {
                    tracing::warn!("codemod[{id}]: motion worker {worker} not started: {e:?}");
                    break;
                }
            }
        }
        let n = self.mods[i].motion_workers.len();
        if n > 0 {
            tracing::info!("codemod[{id}]: {} motion instances", n + 1);
        }
    }

    /// Whether a call with `n` actors for `mod_id` is split between its
    /// instances: it has workers, two actors or more, and no capture runs
    /// (a capture's tape keeps one call's answers in order).
    fn splits(&self, mod_id: &str, n: usize) -> bool {
        n >= 2
            && self.capture.is_none()
            && self
                .mods
                .iter()
                .find(|m| m.id == mod_id)
                .is_some_and(|m| m.motion.is_some() && !m.motion_workers.is_empty())
    }

    /// [`Host::call_motion`] split between the mod's instances, each on its
    /// own thread; results and the buffers' keys and rig commands in actor
    /// order. An instance that stops is dropped alone (the main one is
    /// started again as a stopped one is); its actors get no result.
    fn call_split<I: Send, O: Send>(
        &mut self,
        mod_id: &str,
        budget: Duration,
        mut items: Vec<I>,
        actor_of: impl Fn(&I) -> u32 + Sync,
        call: impl Fn(&mut Tier, Vec<I>) -> wasmtime::Result<Vec<O>> + Sync,
    ) -> Result<(Vec<O>, CallBuffer), MotionCallError> {
        let time = self.time;
        let (Some(ticker), Some(_)) = (&self.ticker, self.tape.as_ref()) else {
            return Err(MotionCallError::NoMotionTier);
        };
        let Some(module) = self.mods.iter_mut().find(|m| m.id == mod_id) else {
            return Err(MotionCallError::NoMotionTier);
        };
        let Some(epochs) = call_epochs(budget) else {
            return Err(MotionCallError::NoBudget);
        };
        let started = Instant::now();
        let Some(main) = module.motion.as_mut() else {
            return Err(MotionCallError::NoMotionTier);
        };
        let mut tiers: Vec<&mut Tier> = std::iter::once(main)
            .chain(module.motion_workers.iter_mut())
            .collect();
        let runs = motion_workers::split(items.len(), tiers.len());
        let mut chunks: Vec<Vec<I>> = Vec::with_capacity(runs.len());
        for &(start, _) in runs.iter().rev() {
            chunks.push(items.split_off(start));
        }
        chunks.reverse();
        tiers.truncate(chunks.len());
        let results: Vec<(Result<Vec<O>, String>, CallBuffer)> = {
            let _epoch = ticker.enter();
            std::thread::scope(|s| {
                let (call, actor_of) = (&call, &actor_of);
                let handles: Vec<_> = tiers
                    .into_iter()
                    .zip(chunks)
                    .map(|(tier, chunk)| {
                        s.spawn(move || {
                            let actors = chunk.iter().map(actor_of).collect();
                            run_on_tier(tier, time, epochs, actors, |t| call(t, chunk))
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join().unwrap_or_else(|_| {
                            (
                                Err("motion worker thread panicked".into()),
                                CallBuffer::default(),
                            )
                        })
                    })
                    .collect()
            })
        };
        let mut outputs = Vec::new();
        let mut buffer = CallBuffer::default();
        let mut stopped: Vec<(usize, String)> = Vec::new();
        for (i, (result, b)) in results.into_iter().enumerate() {
            match result {
                Ok(v) => {
                    outputs.extend(v);
                    buffer.keys.extend(b.keys);
                    buffer.rig.extend(b.rig);
                    buffer.debug.extend(b.debug);
                }
                Err(e) => stopped.push((i, e)),
            }
        }
        let all_stopped = stopped.len() == runs.len();
        if !all_stopped {
            note_overrun(&module.id, &mut module.motion_overruns, started.elapsed(), budget);
        }
        for (i, message) in stopped.iter().rev() {
            tracing::error!(
                "codemod[{}]: motion instance {i} stopped: {message}",
                module.id
            );
            if *i == 0 {
                module.motion = None;
            } else {
                module.motion_workers.remove(i - 1);
            }
        }
        if all_stopped {
            return Err(MotionCallError::Stopped(stopped.swap_remove(0).1));
        }
        Ok((outputs, buffer))
    }
}

/// One call on one motion instance, as a transaction of its owner: its value
/// (or why it stopped; its owner is then retired) and what it emitted.
fn run_on_tier<T>(
    tier: &mut Tier,
    time: super::GameTime,
    epochs: u64,
    actors: Vec<u32>,
    call: impl FnOnce(&mut Tier) -> wasmtime::Result<T>,
) -> (Result<T, String>, CallBuffer) {
    tier.set_time(time);
    if let Some(log) = &tier.store.data().visual_log {
        *log.lock().unwrap() = VisualLog::default();
    }
    tier.store.data().scope.begin();
    tier.store.data_mut().keys = Some(CallBuffer::for_call(actors));
    // An instance's first call loads what it needs: it may run past the frame's budget.
    let epochs = if tier.motion_calls == 0 {
        let first = crate::phase4a::FIRST_MOTION_CALL_BUDGET_MS * 1000;
        epochs.max(first / EPOCH_PERIOD.as_micros() as u64)
    } else {
        epochs
    };
    tier.motion_calls += 1;
    let result = contain_host_panic(|| {
        tier.store.set_fuel(u64::MAX)?;
        tier.store.set_epoch_deadline(epochs);
        Ok(call(tier)?)
    });
    let buffer = tier.store.data_mut().keys.take().unwrap_or_default();
    match result {
        Ok(value) => {
            tier.store.data().scope.commit();
            (Ok(value), buffer)
        }
        Err(e) => {
            // Rolls back the staged call, then retires this instance's owner only.
            tier.store.data().scope.retire(RetireReason::MotionFault);
            (Err(format!("{e:#}")), buffer)
        }
    }
}

/// Epochs a motion call may run (design §5.2): it stops at the hard limit
/// ([`crate::phase4a::MOTION_HARD_LIMIT_MS`], or the budget if longer), not at
/// the budget; none when less than an epoch of budget is left (no call).
pub(super) fn call_epochs(budget: Duration) -> Option<u64> {
    if budget < EPOCH_PERIOD {
        return None;
    }
    let hard = Duration::from_millis(crate::phase4a::MOTION_HARD_LIMIT_MS).max(budget);
    Some((hard.as_micros() / EPOCH_PERIOD.as_micros()) as u64)
}

/// Counts a finished call that ran past `budget`, logging the first and
/// every hundredth after. Returns whether it ran over.
pub(super) fn note_overrun(mod_id: &str, overruns: &mut u32, took: Duration, budget: Duration) -> bool {
    if took <= budget {
        return false;
    }
    *overruns += 1;
    if *overruns == 1 || overruns.is_multiple_of(100) {
        tracing::warn!(
            "codemod[{mod_id}]: a motion call ran {:.1} ms, past the frame's {:.1} ms; it finished within the hard limit of {} ms ({} such calls)",
            took.as_secs_f64() * 1000.0,
            budget.as_secs_f64() * 1000.0,
            crate::phase4a::MOTION_HARD_LIMIT_MS.max(budget.as_millis() as u64),
            overruns
        );
    }
    true
}

/// The digest a capture keeps of a call's result.
fn outcome_digest<T: std::fmt::Debug>(result: &Result<T, MotionCallError>) -> u64 {
    match result {
        Ok(v) => digest(v),
        // A stop's message names the instance; only its kind is compared.
        Err(MotionCallError::Stopped(_)) => digest(&"stopped"),
        Err(e) => digest(e),
    }
}
