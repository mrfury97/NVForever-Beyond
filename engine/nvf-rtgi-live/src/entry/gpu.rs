//! The entry thread's room and submits. The device owner supplies already-warm pipelines.

use super::{Cause, EntryRoom, Kept, Rate, Refusal, Waves};
use crate::accel::{room_charge, Charge};
use crate::budget::{Budget, Reservation};
use crate::live::{probe_row, read_batch, Gated, SLOT, SPARE_CORNER};
use crate::tables::{MOST_NEAR, NEAR_WORDS, PLACE};
use crate::{reach_of, scoped, Config, Kernel, Live, PackedLight, Points, Poll, Room, Tables, Target, Until};
use nvf_rtgi::{directions, Failed, LightState, Moments, Place, ReachedBy, SolvedVolume, V3};
use std::cell::OnceCell;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

struct Packed {
    room: Arc<Room>,
    primitive: Vec<u32>,
    rays: u32,
    light: PackedLight,
    dark: PackedLight,
    held: Arc<[Reservation; 2]>,
}

/// Reuse this pair of pipelines across visits. The gate closure returns a read guard, or `()`
/// when the caller owns the device. The room is built once per call to `enter`.
pub struct WgpuWaves<F = fn()> {
    device: wgpu::Device,
    queue: wgpu::Queue,
    reach: Arc<Kernel>,
    solve: Arc<Kernel>,
    poll: Poll,
    gate: F,
    packed: Option<Packed>,
    submitted: Option<Box<dyn Fn(Target, u32) + Send + Sync>>,
    /// Whether a successful entry hands its room on ([`WgpuWaves::keeping`]), and the moments wave's points.
    hand_off: bool,
    points: Option<Result<(Points, Reservation), String>>,
    /// The moments wave's measured speed, handed on with the room.
    rate: Option<Rate>,
}

impl WgpuWaves {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, reach: Arc<Kernel>, solve: Arc<Kernel>, poll: Poll) -> Result<Self, Refusal> {
        if reach.target() != Target::Reach || solve.target() != Target::Moments {
            return Err(Refusal::device("prepare", "expected the reach and moments kernels".into()));
        }
        Ok(Self { device, queue, reach, solve, poll, gate: || (), packed: None, submitted: None, hand_off: false, points: None, rate: None })
    }
}

impl<F> WgpuWaves<F> {
    pub fn with_gate<G, H: Fn() -> G>(self, gate: H) -> WgpuWaves<H> {
        WgpuWaves { device: self.device, queue: self.queue, reach: self.reach, solve: self.solve, poll: self.poll, gate, packed: self.packed, submitted: self.submitted, hand_off: self.hand_off, points: self.points, rate: self.rate }
    }

    /// A successful entry hands its room and points on ([`Entered::kept`](super::Entered::kept)) instead of
    /// releasing them; their reservations ("kept points" too) stay taken until they are dropped. A refused entry
    /// still releases all.
    pub fn keeping(mut self) -> Self {
        self.hand_off = true;
        self
    }

    /// Observe the target and dispatch count after a wave's final copy is submitted and its map requested.
    /// Runs on the entry thread outside the gate, before it checks for cancellation again.
    pub fn on_readback_submitted(&mut self, observe: impl Fn(Target, u32) + Send + Sync + 'static) {
        self.submitted = Some(Box::new(observe));
    }
}

/// The moments wave's passes timed on the device (#3009, 8L's batch sizing) [design]: each pass its
/// own two timestamps, resolved in the wave's last submit and copied into the answer's own staging
/// after the answer, so that they come back with it, read under the same gate: nothing of them is
/// waited for or mapped apart. Their bytes are admitted first ([`Timer::bytes`]); refused, the wave
/// is not timed. Made and dropped under gate acquisitions the wave makes anyway (its first submit,
/// its driver objects' drop); a staging with room for them that cannot be made leaves the answer's
/// alone, untimed.
struct Timer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    /// Nanoseconds a tick.
    period: f32,
    passes: u32,
}

impl Timer {
    /// The bytes timing `passes` passes takes: the resolved ticks, and as much again in the staging.
    fn bytes(passes: u32) -> u64 {
        2 * 16 * u64::from(passes)
    }

    /// Under the gate. None without timestamps, or for more passes than a query set holds.
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, passes: u32) -> Option<Timer> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) || passes == 0 || passes > wgpu::QUERY_SET_MAX_QUERIES / 2 {
            return None;
        }
        scoped(device, "entry timestamps", || Timer {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("rtgi_entry_stamps"), ty: wgpu::QueryType::Timestamp, count: 2 * passes }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor { label: Some("rtgi_entry_stamps"), size: 16 * u64::from(passes), usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
            period: queue.get_timestamp_period(),
            passes,
        })
        .ok()
    }

    fn writes(&self, pass: u32) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites { query_set: &self.set, beginning_of_pass_write_index: Some(2 * pass), end_of_pass_write_index: Some(2 * pass + 1) }
    }

    /// In the last pass's encoder, after it (the staging's copy follows in it).
    fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.set, 0..2 * self.passes, &self.resolve, 0);
    }
}

/// Each pass's milliseconds from its two little-endian ticks of `period` nanoseconds (none of a pass
/// whose ticks make no interval).
fn spans_of(ticks: &[u8], period: f32) -> Vec<Option<f64>> {
    let ticks: Vec<u64> = ticks.as_chunks::<8>().0.iter().map(|b| u64::from_le_bytes(*b)).collect();
    let period = f64::from(period);
    ticks.as_chunks::<2>().0.iter().map(|[a, b]| (b > a).then(|| (b - a) as f64 * period * 1e-6).filter(|ms| ms.is_finite())).collect()
}

/// The wave's speed from its passes' milliseconds: pass `i` solved `batch` points (the last what
/// is left of `points`) of `rays` rays; the passes with an interval counted, the others left out;
/// none where no pass has one.
fn rate_of(spans: &[Option<f64>], batch: u32, points: u32, rays: u32, lamps: u32) -> Option<Rate> {
    let (mut primary, mut ms, mut passes) = (0u64, 0f64, 0u32);
    for (i, span) in spans.iter().enumerate() {
        let Some(span) = span.filter(|s| s.is_finite() && *s > 0.0) else { continue };
        let count = batch.min(points.saturating_sub(i as u32 * batch));
        if count == 0 {
            continue;
        }
        primary += u64::from(count) * u64::from(rays);
        ms += span;
        passes += 1;
    }
    (passes > 0 && primary > 0 && ms > 0.0).then_some(Rate { rays: primary, ms, passes, of: spans.len() as u32, lamps })
}

/// What the entry reserves before anything of the room is made on the device, in this order: the structures as
/// charged ([`room_charge`]: the driver's sizes where the renderer gave its query, else the allowance; with the top
/// level's instance buffer) and the tables, both kept with the room; then the build's scratch only checked beside
/// them (reserved after the tables' upload, `build`). Each part refuses under its own name: a room whose tables do
/// not fit beside its structures is refused at the tables, one whose scratch cannot follow at the scratch; nothing
/// stays reserved after a refusal.
fn prepare_charges(budget: &Budget, charge: Charge, tables: u64) -> Result<[Reservation; 2], Refusal> {
    let kept = budget.reserve("BLAS and TLAS", charge.kept)?;
    let tables = budget.reserve("tables", tables)?;
    budget.check("build scratch", charge.scratch)?;
    Ok([kept, tables])
}

/// Bytes a triangle, one decimal (the charge line's).
fn per(bytes: u64, triangles: u32) -> f64 {
    (bytes as f64 / f64::from(triangles.max(1)) * 10.0).round() / 10.0
}

/// The charge line: what the room's structures, scratch and tables are charged, in all and a triangle, and whence the
/// structures' sizes came, so that runs calibrate the allowance and the ceiling.
fn charge_line(triangles: u32, charge: Charge, tables: u64) -> String {
    format!(
        "rtgi entry: the room's structures charged by {}: {} bytes kept ({} a triangle), {} of build scratch ({} a triangle), {} of tables and as much again for their upload ({} a triangle) for {triangles} triangles; at the most {} held for them, the scratch beside the upload, or {} where it waits for the upload to be done",
        charge.measure.word(),
        charge.kept,
        per(charge.kept, triangles),
        charge.scratch,
        per(charge.scratch, triangles),
        tables,
        per(tables, triangles),
        charge.kept + 2 * tables + charge.scratch,
        prepare_peak(charge, tables),
    )
}

/// The line once the room's structures are built: how long the build's submission took to be done, as the entry's
/// thread saw it (behind whatever the renderer had on the queue before it), and whether its scratch had waited for the
/// tables' upload.
fn built_line(triangles: u32, took: Duration, waited: bool) -> String {
    let after = if waited { ", its scratch after the tables' upload" } else { "" };
    format!("rtgi entry: the room's structures built: {triangles} triangles, done {:.1} ms after their submission{after}; the waves follow", took.as_secs_f64() * 1e3)
}

/// What the entry's preparation holds at the most, beside what was held before it, where the scratch waits for the
/// upload (`build`): the structures and the tables throughout, then the tables' upload or the build's scratch.
fn prepare_peak(charge: Charge, tables: u64) -> u64 {
    charge.kept + tables + tables.max(charge.scratch)
}

impl<G, F: Fn() -> G> WgpuWaves<F> {
    /// Unmapping a freshly initialized buffer can queue an upload even if the first dispatch
    /// never submits. On that error path, let the queue retire those writes with their allowance.
    fn retire_on_error<T>(&self, result: Result<T, Refusal>, held: impl Send + 'static) -> Result<T, Refusal> {
        if result.is_err() {
            let _guard = (self.gate)();
            self.queue.on_submitted_work_done(move || drop(held));
        }
        result
    }

    /// Waits for `done`, the queue's word that the work submitted before it (`submission`) is done. The device is
    /// polled here only where no one else polls it ([`Poll::Wait`]); the gate is free between polls. After a poll the
    /// word is waited for a short slice too, never a hot loop: where the word comes with a later submission than
    /// `submission` (the poll then returns at once), each turn still waits.
    fn settle(&self, until: Until<'_>, submission: &wgpu::SubmissionIndex, done: &mpsc::Receiver<()>) -> Result<(), Refusal> {
        let stage = "prepare";
        loop {
            until.check(stage)?;
            let slice = until.deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(2));
            if let Poll::Wait = until.poll {
                let _guard = (self.gate)();
                match self.device.poll(wgpu::PollType::Wait { submission_index: Some(submission.clone()), timeout: Some(slice) }) {
                    Ok(_) | Err(wgpu::PollError::Timeout) => {}
                    Err(e) => return Err(Refusal::device(stage, e.to_string())),
                }
            }
            match done.recv_timeout(slice) {
                Ok(()) => return Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(e) => return Err(Refusal::device(stage, e.to_string())),
            }
        }
    }

    /// The room on the device in two submits, so that the tables' upload and the build's scratch need not be held
    /// together (#3009 S6) [design]. GPU lifetimes [documented: wgpu-core 30.0.1]: a table made with its contents
    /// (`create_buffer_init`: mapped at creation, not mappable) is filled from a staging buffer that `unmap` hands to
    /// the queue's pending writes (`device/resource.rs` `BufferMapState::Init`); any submit, an empty one too, flushes
    /// those writes first (`device/queue.rs` `pending_writes.pre_submit`), and the staging is freed once that
    /// submission is done. A build's scratch is made when its encoder is finished and freed once its submission is
    /// done (`command/ray_tracing.rs` `ScratchBuffer`, a temporary resource of the command buffer). So: the structures
    /// and tables reserved, the scratch checked; the tables made and their upload submitted alone, the upload's
    /// reservation let go by the queue once that submission is done; then the scratch reserved and the build
    /// submitted, its reservation let go by the queue once the build is done.
    ///
    /// The scratch is reserved beside the upload where both fit (no wait: a room that fits both keeps the timing it
    /// had). Only where they do not fit together does this thread wait for the upload to be done before reserving the
    /// scratch. In every room it then waits for the build to be done before the waves (#7974), so that the waves'
    /// reservations do not meet a scratch the device has already let go and no trace shares the queue with the
    /// build. Those waits stop on cancellation and
    /// the deadline like every other check of `prepare`; under [`Poll::External`] they rely on the renderer's poller,
    /// as a readback does. Each reservation is taken before its allocation, so a refusal still comes before anything
    /// that could lose the device; after the tables were made, their bytes go only once the queue is done with them.
    fn build(&self, job: &EntryRoom<'_>) -> Result<Packed, Refusal> {
        let until = job.until(self.poll);
        let api = |why| until.check("prepare").err().unwrap_or_else(|| Refusal::device("prepare", why));
        let triangles = u32::try_from(job.scene.stats().triangles).map_err(|_| api("too many triangles".into()))?;
        let tables = Tables::until(job.scene, &directions(job.config.gather.rays), job.stop).map_err(api)?;
        let primitive = tables.primitives(job.stop).map_err(api)?;
        let light = PackedLight::until(job.light, job.stop).map_err(api)?;
        let dark = PackedLight::until(&LightState::default(), job.stop).map_err(api)?;
        // An empty texel table still gets the 16-byte binding used by live::held; the corners a spare one.
        let bytes = tables.bytes() + if tables.texels().is_empty() { 16 } else { 0 } + SPARE_CORNER;
        let charge = {
            let _guard = (self.gate)();
            room_charge(&self.device, &tables)
        };
        tracing::info!("{}", charge_line(triangles, charge, bytes));
        // Refused here, before the upload, where the tables or the scratch would not fit.
        let held = Arc::new(prepare_charges(&job.budget, charge, bytes)?);
        let upload = job.budget.reserve("table upload", bytes)?;
        until.check("prepare")?;
        // The room's driver objects are let go under the gate on every exit.
        let gated_drop = |room: Room| {
            let _guard = (self.gate)();
            drop(room);
        };
        // The first submit: the tables' upload alone; its reservation let go by the queue once it is done. The word is
        // asked for under the same guard as the submit, at once after it (the renderer may still submit in between:
        // the word then comes with that submission, later, and `settle` waits for it in slices).
        let (sent, done) = mpsc::channel();
        let uploaded = (held.clone(), upload);
        let made = {
            let _guard = (self.gate)();
            let submitted = until.check("prepare").and_then(|()| {
                let room = Room::new(&self.device, &tables).map_err(api)?;
                match until.check("prepare").and_then(|()| scoped(&self.device, "entry upload", || self.queue.submit([])).map_err(api)) {
                    Ok(submission) => Ok((room, submission)),
                    Err(why) => {
                        drop(room);
                        Err(why)
                    }
                }
            });
            match submitted {
                Ok(made) => {
                    self.queue.on_submitted_work_done(move || {
                        drop(uploaded);
                        let _ = sent.send(());
                    });
                    Ok(made)
                }
                Err(why) => Err((why, uploaded)),
            }
        };
        let (room, submission) = match made {
            Ok(made) => made,
            Err((why, uploaded)) => return self.retire_on_error(Err(why), uploaded),
        };
        // The second: the build, its scratch beside the upload where both fit, else once the upload is done.
        let (scratch, waited) = match job.budget.reserve("build scratch", charge.scratch) {
            Ok(scratch) => (scratch, false),
            Err(_) => {
                let after = self.settle(until, &submission, &done).and_then(|()| job.budget.reserve("build scratch", charge.scratch));
                match after {
                    Ok(scratch) => (scratch, true),
                    Err(why) => {
                        gated_drop(room);
                        return Err(why);
                    }
                }
            }
        };
        let building = Arc::new((held.clone(), scratch));
        let (sent, built) = mpsc::channel();
        let build = || {
            let _guard = (self.gate)();
            until.check("prepare")?;
            let pending = building.clone();
            scoped(&self.device, "entry structures", || {
                let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_entry_build") });
                room.record_build(&mut encoder);
                encoder.on_submitted_work_done(move || {
                    drop(pending);
                    let _ = sent.send(());
                });
                self.queue.submit([encoder.finish()])
            })
            .map_err(api)
        };
        let submission = match self.retire_on_error(build(), building) {
            Ok(submission) => submission,
            Err(why) => {
                gated_drop(room);
                return Err(why);
            }
        };
        // The build done before the first wave is submitted, in every room (#7974) [design]: the waves' first traces
        // never share the queue with the build, its scratch is let go before the waves reserve theirs, and the line
        // below says the structures were built, so a device lost after it was lost in the waves, one lost before it in
        // the build. Waited here off the frame; the queue would have run the waves after it anyway.
        let started = Instant::now();
        if let Err(why) = self.settle(until, &submission, &built) {
            gated_drop(room);
            return Err(why);
        }
        tracing::info!("{}", built_line(triangles, started.elapsed(), waited));
        Ok(Packed { room: Arc::new(room), rays: tables.rays(), primitive, light, dark, held })
    }

    /// The answer, the points it was gathered at, and of the moments wave its measured speed.
    fn round(&self, job: &EntryRoom<'_>, kernel: &Arc<Kernel>, points: &[V3]) -> Result<(Vec<u8>, Points, Option<Rate>), Refusal> {
        let (stage, stride) = if kernel.target() == Target::Reach { ("reach", 8) } else { ("moments", 64) };
        let until = job.until(self.poll);
        until.check(stage)?;
        let api = |why| until.check(stage).err().unwrap_or_else(|| Refusal::device(stage, why));
        let packed = self.packed.as_ref().ok_or_else(|| Refusal::solver(stage, Failed::Internal))?;
        let light = if kernel.target() == Target::Reach { &packed.dark } else { &packed.light };
        let config = Config { emission: job.config.gather.emission, emission_gain: job.config.gather.emission_gain, ..Config::default() };
        let groups = { let _guard = (self.gate)(); self.device.limits().max_compute_workgroups_per_dimension };
        let batch = packed.room.batch(&config, kernel.target(), light.most_lamps(), groups);
        // The flood and the reached set both fit in POINTS. Refuse direct oversized calls too.
        if points.is_empty() || points.len() > super::POINTS {
            return Err(Refusal::solver(stage, Failed::Internal));
        }
        let n = points.len() as u64;
        let params = n.div_ceil(u64::from(batch)) * SLOT;
        let output = n * stride;
        let reserve = |what, bytes| job.budget.reserve(what, bytes);
        let near = reserve("near lists", n * (MOST_NEAR * NEAR_WORDS * 4) as u64)?;
        let buffers = reserve("wave buffers", n * ((PLACE + 1) * 4) as u64 + params + output)?;
        let lamps = reserve("lights", light.bytes())?;
        let positions = Points::with_primitives(points.to_vec(), job.scene, &packed.primitive, job.stop)
            .map_err(|why| until.check(stage).err().unwrap_or(Refusal { stage, reason: Cause::Input(why) }))?;
        let upload = reserve("wave upload", positions.bytes() + params + light.bytes())?;
        until.check(stage)?;
        let held = Arc::new((packed.held.clone(), near, buffers, lamps, upload));
        // These local owners outlive the GPU handles. A submit holds its own shares through retirement.
        let staging = Arc::new(reserve("staging", output)?);
        // The moments wave's passes timed (8L's batch sizing), their bytes admitted first: refused,
        // the wave goes untimed.
        let passes = u32::try_from(n.div_ceil(u64::from(batch))).unwrap_or(u32::MAX);
        let timing = (kernel.target() == Target::Moments).then(|| reserve("entry timestamps", Timer::bytes(passes)).ok()).flatten();
        let upload_and_read = || {
            let live = Live::packed_gated(&self.device, kernel.clone(), packed.room.clone(), &positions, light, &config, None, &self.gate).map_err(api)?;
            // The timer lives with the wave's own driver objects: made under the gate the first
            // submit takes anyway, dropped with them under the gate their drop takes; an untimed
            // wave (reach, or bytes refused) makes none.
            let wave = Gated::new((live, OnceCell::new()), &self.gate);
            let (live, timer) = (&wave.0, &wave.1);
            let timed = timing.is_some() && live.batches() == passes;
            // Under the gate.
            let made = || timed.then(|| Timer::new(&self.device, &self.queue, passes)).flatten();
            let timer = || timer.get_or_init(made).as_ref();
            // Keep each submit within Live's dispatch limits. Read the whole ordered answer only once.
            let last = live.batches() - 1;
            for batch in 0..last {
                let _guard = (self.gate)();
                until.check(stage)?;
                let pending = held.clone();
                let timer = timer();
                scoped(&self.device, "entry batch", || {
                    let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_entry_batch") });
                    live.encode(&mut encoder, batch, timer.map(|t| t.writes(batch)));
                    encoder.on_submitted_work_done(move || drop(pending));
                    self.queue.submit([encoder.finish()]);
                }).map_err(api)?;
            }
            let (bytes, ticks) = read_batch(&self.device, &self.queue, live.out(), || timer().map(|t| &t.resolve), until, &self.gate, |encoder| {
                let timer = timer();
                live.encode(encoder, last, timer.map(|t| t.writes(last)));
                if let Some(t) = timer {
                    t.resolve(encoder);
                }
                let pending = held.clone();
                let copy = staging.clone();
                encoder.on_submitted_work_done(move || drop((pending, copy)));
            }, || {
                if let Some(observe) = &self.submitted {
                    observe(kernel.target(), live.batches());
                }
            })?;
            // The ticks came back with the answer, in the same staging (none where its enlarged
            // staging could not be made: the answer alone).
            let period = wave.1.get().and_then(Option::as_ref).map(|t| t.period);
            let rate = ticks.zip(period).and_then(|(ticks, period)| rate_of(&spans_of(&ticks, period), live.batch_points(), live.points(), packed.rays, light.most_lamps()));
            Ok((bytes, rate))
        };
        let (bytes, rate) = self.retire_on_error(upload_and_read(), (held, timing))?;
        if bytes.len() as u64 != output {
            return Err(Refusal::solver(stage, Failed::Internal));
        }
        Ok((bytes, positions, rate))
    }
}

impl<F> WgpuWaves<F> {
    /// The room and the moments wave's points, if asked for; what is left is released after.
    fn hand_on(&mut self, reached: &ReachedBy, volume: &SolvedVolume) -> Result<Kept, String> {
        if !self.hand_off {
            return Err("not asked to keep the room".into());
        }
        let (mut points, points_held) = self.points.take().ok_or("no moments wave")??;
        points.place(reached.reached.iter(), volume)?;
        let Packed { room, primitive, light, held, .. } = self.packed.take().ok_or("no room")?;
        Ok(Kept { room, primitive: Arc::new(primitive), light, points, rate: self.rate.take(), held, points_held })
    }
}

impl<G, F: Fn() -> G> Waves for WgpuWaves<F> {
    fn prepare(&mut self, room: &EntryRoom<'_>) -> Result<(), Refusal> {
        self.packed = Some(self.build(room)?);
        Ok(())
    }

    fn release(&mut self) {
        let _guard = (self.gate)();
        self.packed = None;
        self.points = None;
        self.rate = None;
    }

    fn keep(&mut self, reached: &ReachedBy, volume: &SolvedVolume) -> Result<Kept, String> {
        let kept = self.hand_on(reached, volume);
        self.release();
        kept
    }

    fn forget(&mut self, kept: Kept) {
        kept.retire(&self.queue, &self.gate);
    }

    fn reach(&mut self, room: &mut EntryRoom<'_>, _: &[Place], points: &[V3]) -> Result<Vec<[u32; 2]>, Failed> {
        self.round(room, &self.reach, points).map(|(b, ..)| reach_of(&b)).map_err(|why| room.refuse(why))
    }

    fn moments(&mut self, room: &mut EntryRoom<'_>, points: &[V3]) -> Result<Vec<Moments>, Failed> {
        let (bytes, points, rate) = self.round(room, &self.solve, points).map_err(|why| room.refuse(why))?;
        self.rate = rate;
        let (out, invalid) = moment_rows(&bytes, room.config.gather.rays)?;
        room.invalid_moment_points += invalid;
        // A room that cannot be kept leaves the entry as it is.
        if self.hand_off {
            self.points = Some(room.budget.reserve("kept points", points.bytes()).map(|held| (points, held)).map_err(|why| why.to_string()));
        }
        Ok(out)
    }
}

fn moment_rows(bytes: &[u8], rays: usize) -> Result<(Vec<Moments>, usize), Failed> {
    let (rows, tail) = bytes.as_chunks::<64>();
    if !tail.is_empty() { return Err(Failed::Internal); }
    let mut out = Vec::with_capacity(rows.len());
    let mut invalid = 0;
    for row in rows {
        let (p, raw) = probe_row(row);
        // A float-to-integer cast alone would accept a NaN or a fractional counter.
        let counts = [p.hits, p.backs, p.lamps, p.shadow_rays];
        let whole = raw.into_iter().zip(counts).all(|(v, n)| f64::from(v) == f64::from(n));
        if !whole || p.backs > p.hits || p.hits as usize > rays || p.shadow_rays > p.lamps {
            return Err(Failed::Internal);
        }
        invalid += usize::from(!p.valid());
        out.push(p.moments);
    }
    Ok((out, invalid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moment_counts_are_checked_without_reclassifying_the_flood() {
        let row = |counts: [f32; 4]| {
            let mut bytes = [0; 64];
            bytes[..4].copy_from_slice(&0.75f32.to_le_bytes());
            for (i, n) in counts.into_iter().enumerate() {
                bytes[i * 16 + 12..(i + 1) * 16].copy_from_slice(&n.to_le_bytes());
            }
            bytes
        };
        let bytes = [row([4., 1., 0., 0.]), row([4., 2., 0., 0.]), row([0.; 4])].concat();
        let (lit, invalid) = moment_rows(&bytes, 4).unwrap();
        assert_eq!((lit.len(), invalid), (3, 2));
        assert!(lit.iter().all(|p| p.c[0][0] == 0.75));
        for counts in [
            [5., 0., 0., 0.], [1., 2., 0., 0.], [1., 0., 1., 2.], [f32::NAN, 0., 0., 0.],
            [1., 0.5, 0., 0.], [1., 0., f32::INFINITY, 0.], [1., 0., 0., -1.], [1., 0., u32::MAX as f32, 0.],
        ] {
            assert_eq!(moment_rows(&row(counts), 4), Err(Failed::Internal));
        }
        assert_eq!(moment_rows(&bytes[..63], 4), Err(Failed::Internal));
    }

    /// The moments wave's speed: the primary rays of the passes with an interval (the last partial
    /// batch counted at its own points) over their summed milliseconds; passes without one left out.
    #[test]
    fn the_moments_rate() {
        // 1,100 points in batches of 512 (512, 512, 76) of 512 rays.
        let r = rate_of(&[Some(1.0), Some(1.0), Some(0.25)], 512, 1100, 512, 2).unwrap();
        assert_eq!((r.rays, r.passes, r.of, r.lamps), (1100 * 512, 3, 3, 2));
        assert!((r.ms - 2.25).abs() < 1e-12);
        assert!((r.ns_a_ray() - 2.25e6 / (1100.0 * 512.0)).abs() < 1e-9);
        let r = rate_of(&[Some(1.0), None, Some(0.25)], 512, 1100, 512, 2).unwrap();
        assert_eq!((r.rays, r.passes, r.of), ((512 + 76) * 512, 2, 3), "a pass without an interval left out");
        let r = rate_of(&[Some(1.0), Some(0.0), Some(f64::NAN)], 512, 1100, 512, 0).unwrap();
        assert_eq!((r.rays, r.passes), (512 * 512, 1));
        assert_eq!(rate_of(&[None, None], 512, 1000, 512, 0), None, "no interval: no rate");
        assert_eq!(rate_of(&[], 512, 1000, 512, 0), None);
        assert_eq!(rate_of(&[Some(1.0), Some(1.0)], 512, 512, 512, 0).map(|r| r.passes), Some(1), "a pass past the points counts nothing");
    }

    /// The ticks as they come back after the answer: each pass's interval in milliseconds, none of
    /// a pass whose end is not after its beginning; and the bytes timing takes.
    #[test]
    fn the_moments_ticks() {
        let ticks: Vec<u8> = [100u64, 1_100, 2_000, 2_000, 5_000, 4_000, 7_000, 8_000].iter().flat_map(|t| t.to_le_bytes()).collect();
        let spans = spans_of(&ticks, 1000.0);
        assert_eq!(spans, vec![Some(1.0), None, None, Some(1.0)], "1,000 ticks of 1,000 ns: 1 ms");
        assert_eq!(spans_of(&[], 1.0), Vec::<Option<f64>>::new());
        assert_eq!(Timer::bytes(3), 96, "16 bytes a pass resolved, as many in the staging");
        let budget = Budget::new(64);
        assert!(budget.reserve("entry timestamps", Timer::bytes(3)).is_err(), "refused: the wave goes untimed");
    }

    /// The allowance's charge of a room of `triangles`, all opaque (what the entry charges without the driver's word).
    fn allowed(triangles: u32) -> Charge {
        use crate::accel::{geometries, sized, Asked};
        let d: Vec<_> = geometries(3 * triangles, 3 * triangles).into_iter().map(|g| g.1).collect();
        let (top, m) = sized(None, Asked::Top(1));
        Charge::of(&[sized(None, Asked::Bottom(&d))], &[(top, m, 1)])
    }

    /// Refused before the build where the structures and their scratch do not fit: a million triangles under the
    /// allowance (256 MB kept, 256 MB of scratch, here 1 MiB of tables) beside 32 MiB already held; nothing kept
    /// charged after.
    #[test]
    fn a_million_triangles_can_refuse_before_the_build() {
        let budget = Budget::default();
        let before = budget.reserve("tables", 32 << 20).unwrap();
        assert!(prepare_charges(&budget, allowed(1_000_000), 1 << 20).is_err());
        assert_eq!(budget.usage().held, 32 << 20);
        drop(before);
        assert_eq!(budget.usage().held, 0);
        let held = prepare_charges(&budget, allowed(1_000_000), 1 << 20).unwrap();
        assert_eq!(budget.usage().held, 1_000_000 * 256 + (64 << 10) + 64 + (1 << 20), "the scratch checked, not reserved");
        drop(held);
    }

    /// Each part refuses under its own name, before anything is made: with K kept, T of tables and S of scratch, a
    /// ceiling of K + T - 1 refuses the tables, K + T + S - 1 the scratch, K + T + S admits all three (the upload's
    /// bytes come after, and the scratch waits for them where both do not fit). The figures are those of
    /// rtgi-live-check's budget case (a 12-triangle room under the allowance: K = 12 x 256 + 64 KiB + 64 = 68,672,
    /// S = the top level's 64 KiB, the larger of the two scratch sums, T = 29,536), whose old ceiling K + S = 134,208
    /// assumed the scratch held beside the tables and now refuses the scratch.
    #[test]
    fn the_tables_and_the_scratch_refuse_under_their_own_names() {
        let c = allowed(12);
        let tables = 29_536;
        assert_eq!((c.kept, c.scratch), (68_672, 65_536));
        let refused = |ceiling: u64| {
            let budget = Budget::new(ceiling);
            let why = prepare_charges(&budget, c, tables).map(drop).unwrap_err();
            assert_eq!(budget.usage().held, 0, "nothing kept after the refusal at {ceiling}");
            match why.reason {
                Cause::Budget { what, .. } => what,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(refused(c.kept + tables - 1), "tables");
        assert_eq!(refused(c.kept + tables + c.scratch - 1), "build scratch");
        assert_eq!(refused(c.kept + c.scratch), "build scratch", "the old case's ceiling: the scratch, no longer the tables");
        assert_eq!(refused(c.kept - 1), "BLAS and TLAS");
        let budget = Budget::new(c.kept + tables + c.scratch);
        assert!(prepare_charges(&budget, c, tables).is_ok());
        // The whole preparation at K + T + S, as `build` reserves it: a cheap room (T below S) has its upload beside
        // K + T, its scratch not beside the upload; the scratch is reserved once the upload is done (`settle`), and
        // so the preparation is admitted at K + T + S, never refused for the scratch (rtgi-live-check says so on
        // the GPU, "prepare admitted at K + T + S").
        let budget = Budget::new(c.kept + tables + c.scratch);
        let held = prepare_charges(&budget, c, tables).unwrap();
        let upload = budget.reserve("table upload", tables).expect("the upload beside K + T: T is below S");
        assert!(budget.reserve("build scratch", c.scratch).is_err(), "not beside the upload: the build waits for it");
        drop(upload);
        let scratch = budget.reserve("build scratch", c.scratch).expect("admitted once the upload is done");
        assert_eq!(budget.usage().held, c.kept + tables + c.scratch);
        drop((held, scratch));
    }

    /// The Lucky 38's casino floor (0010D512, 773,974 triangles, 96,796,560 bytes of tables) [observed: overnight
    /// 2026-11-27, "refused, prepare: 493202320 bytes held plus 96796560 for table upload exceeds 536870912"]: the
    /// old order held the structures, the scratch, the tables and their upload together (590 MB); where they do not
    /// fit together the scratch now waits for the upload, and the peak is the structures, the tables and the larger of
    /// upload and scratch (493 MB under the allowance), within 512 MiB.
    #[test]
    fn the_scratch_waits_for_the_upload_where_both_do_not_fit() {
        let (triangles, tables) = (773_974, 96_796_560);
        let c = allowed(triangles);
        let old = 2 * (u64::from(triangles) * 256 + (64 << 10)) + 2 * tables;
        assert_eq!(old, 493_202_320 + 96_796_560, "the refused figures");
        assert_eq!(prepare_peak(c, tables), c.kept + tables + c.scratch);
        assert_eq!(prepare_peak(c, tables), 493_136_848);
        assert!(prepare_peak(c, tables) <= crate::budget::DEFAULT_CEILING);
        // The order itself, on a budget: structures, tables, (check) upload; the scratch refused beside the upload;
        // upload gone; scratch.
        let budget = Budget::default();
        let [kept, table] = prepare_charges(&budget, c, tables).unwrap();
        let upload = budget.reserve("table upload", tables).unwrap();
        assert!(budget.reserve("build scratch", c.scratch).is_err(), "not beside the upload: it waits");
        drop(upload);
        let scratch = budget.reserve("build scratch", c.scratch).unwrap();
        assert_eq!(budget.usage().peak, c.kept + tables + c.scratch, "never the upload and the scratch together");
        drop((kept, table, scratch));
        // A room that fits both: the scratch beside the upload, no wait.
        let budget = Budget::new(c.kept + 2 * tables + c.scratch);
        let held = (prepare_charges(&budget, c, tables).unwrap(), budget.reserve("table upload", tables).unwrap());
        assert!(budget.reserve("build scratch", c.scratch).is_ok(), "both fit: no wait");
        drop(held);
        // A larger table than scratch: the upload is the larger part of the peak.
        let small = Charge { kept: 10, scratch: 5, measure: crate::accel::Measure::Driver };
        assert_eq!(prepare_peak(small, 100), 10 + 100 + 100);
    }

    /// The moments wave's reservations in their order (K + T and the atlas held before it): its staging is the last
    /// that refuses, its timestamps come after and are refused quietly. So a ceiling of the visit's peak - 1 refuses
    /// only the timestamps; peak - timestamps - 1 refuses the staging (rtgi-live-check's budget case), and
    /// K + T + atlas + near - 1 the near lists. Illustrative figures: the checker's K + T (98,208) with a made-up
    /// atlas, its dense room's near lists (3,705 points x 1,792 bytes), eight timed passes.
    #[test]
    fn the_moments_wave_refuses_its_staging_below_the_peak_without_its_timestamps() {
        let (held, near, buffers, lamps, upload, staging, stamps) = (98_208 + 4_096, 6_639_360, 355_680, 512, 400_000, 237_120, Timer::bytes(8));
        let wave = |ceiling: u64| -> Result<bool, &'static str> {
            let budget = Budget::new(ceiling);
            let _before = budget.reserve("held", held).unwrap();
            let refused = |e: Refusal| match e.reason {
                Cause::Budget { what, .. } => what,
                _ => "other",
            };
            let _near = budget.reserve("near lists", near).map_err(refused)?;
            let _rest = [budget.reserve("wave buffers", buffers), budget.reserve("lights", lamps), budget.reserve("wave upload", upload)].into_iter().collect::<Result<Vec<_>, _>>().map_err(refused)?;
            let _staging = budget.reserve("staging", staging).map_err(refused)?;
            Ok(budget.reserve("entry timestamps", stamps).is_ok())
        };
        let peak = held + near + buffers + lamps + upload + staging + stamps;
        assert_eq!(wave(peak), Ok(true), "timed at the peak");
        assert_eq!(wave(peak - 1), Ok(false), "peak - 1: admitted, only untimed");
        assert_eq!(wave(peak - stamps - 1), Err("staging"));
        assert_eq!(wave(held + near - 1), Err("near lists"));
        assert_eq!(wave(held + near).err(), Some("wave buffers"), "the near lists' boundary is exact");
    }

    /// The line once the structures are built (#7974): the smoke's rtgi-entry-start waits for it before the waves.
    #[test]
    fn the_built_line_says_when_the_build_was_done() {
        assert_eq!(built_line(212_909, Duration::from_micros(12_345), false), "rtgi entry: the room's structures built: 212909 triangles, done 12.3 ms after their submission; the waves follow");
        assert!(built_line(3, Duration::ZERO, true).contains("done 0.0 ms after their submission, its scratch after the tables' upload;"));
    }

    #[test]
    fn the_charge_line_says_a_triangle() {
        let line = charge_line(1000, Charge { kept: 300_000, scratch: 150_000, measure: crate::accel::Measure::Driver }, 125_000);
        assert!(line.contains("charged by the driver's sizes: 300000 bytes kept (300 a triangle), 150000 of build scratch (150 a triangle), 125000 of tables"), "{line}");
        // 300,000 kept + 125,000 of tables + the upload (125,000) and the scratch (150,000); where the scratch waits,
        // the larger of the two.
        assert!(line.contains("at the most 700000 held for them, the scratch beside the upload, or 575000 where it waits for the upload to be done"), "{line}");
        assert_eq!(per(10, 0), 10.0, "no triangles: no division by zero");
    }
}
