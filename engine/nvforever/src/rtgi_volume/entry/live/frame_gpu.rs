//! The whole-frame GPU interval for 8L's cost comparison (`NVF_PLAY_DEBUG_RTGI_FRAME_GPU=1`, a test
//! aid) [design]: every real frame in a 30 s window, idle ones too, in both arms (lane on and lane
//! off), keyed to the real frame's id as `Update` read it ([`super::RealFrame`]), the window's
//! frames counted there (rendered or not). The interval opens with an empty pass submitted on its
//! own at the start of the render schedule, right after extraction (so the preparation's uploads and
//! every write and submit of the frame after it come after it), and closes with one submitted after
//! the render system (after the render graph's submits, the screenshot and GPU readback submit, and
//! the present). What it cannot hold is said once, in its first line; a frame whose bounce volume's
//! texture or uniform was written at extraction, before the opening, counts as one without a
//! timestamp. A frame's line ends in ` batch` where the live updates dispatched a batch in that
//! render frame (the lane's, or a round's), so a cost run can split its frames without the lines aid.
//!
//! Not asked of the known-crash rule (#8069, admit.rs `driver_rule`): a developer's aid alone, in a
//! build with the aids, that writes timestamps around the frame and traces no rays; on an adapter
//! the rule refuses the entry makes no room, so there is nothing of the bounce light's to time.

use super::super::super::{Did, RtgiCounts, FRAME_GPU_OUTSIDE};
use std::sync::atomic::Ordering;
use super::render::LaneFrame;
use super::stamps::StampRing;
use super::{GpuWindow, RealFrame};
use bevy::prelude::*;
use bevy::render::renderer::{render_system, RenderDevice, RenderQueue};
use bevy::render::{Extract, ExtractSchedule, Render, RenderSystems};

/// Frames the window's summary waits for its last read backs at the most.
const DRAIN_FRAMES: u32 = 60;

pub(super) fn add(app: &mut SubApp) {
    app.init_resource::<FrameGpu>();
    app.add_systems(ExtractSchedule, extract);
    app.add_systems(Render, (open.in_set(RenderSystems::ExtractCommands), close.in_set(RenderSystems::Render).after(render_system)));
}

/// The window's books, from plain values: its first and last frame, the intervals read back of
/// frames in it, and the frames counted without one.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct FrameWindow {
    pub(super) first: Option<u32>,
    pub(super) last: u32,
    pub(super) spans: Vec<(u32, f32)>,
    /// Frames counted without a timestamp at once (no slot, or a write before the opening).
    pub(super) without: Vec<u32>,
}

impl FrameWindow {
    /// A real frame in the window.
    pub(super) fn inside(&mut self, id: u32) {
        self.first.get_or_insert(id);
        self.last = id;
    }

    /// The window's bounds as `Update` met its frames.
    pub(super) fn bounds(&mut self, first: Option<u32>, last: u32) {
        if first.is_some() {
            (self.first, self.last) = (first, last);
        }
    }

    fn holds(&self, id: u32) -> bool {
        self.first.is_some_and(|f| id.wrapping_sub(f) <= self.last.wrapping_sub(f))
    }

    /// A frame's interval read back; one of a frame not in the window, or counted without one,
    /// is not kept.
    pub(super) fn record(&mut self, id: u32, ms: f32) {
        if self.holds(id) && !self.without.contains(&id) {
            self.spans.push((id, ms));
        }
    }

    /// A frame counted without a timestamp (work outside the markers touched it), its interval
    /// dropped if it was read back already.
    pub(super) fn taint(&mut self, id: u32) {
        if !self.without.contains(&id) {
            self.without.push(id);
        }
        self.spans.retain(|s| s.0 != id);
    }

    pub(super) fn expected(&self) -> u32 {
        self.first.map_or(0, |f| self.last.wrapping_sub(f) + 1)
    }

    /// The summary line's words.
    pub(super) fn text(&self) -> String {
        let mut ms: Vec<f64> = self.spans.iter().map(|s| f64::from(s.1)).collect();
        ms.sort_by(f64::total_cmp);
        let p = |share| super::check::percentile(&ms, share);
        let expected = self.expected();
        let with = self.spans.len() as u32;
        format!(
            "window frames {}..{}: {expected} frames expected, {with} with an interval, {} without a timestamp, p50 {:.3} ms, p95 {:.3} ms, max {:.3} ms",
            self.first.unwrap_or(0),
            self.last,
            expected.saturating_sub(with),
            p(0.5),
            p(0.95),
            p(1.0)
        )
    }
}

#[derive(Resource, Default)]
struct FrameGpu {
    /// Not asked yet, or none to be had. A sample's frame, and whether the live updates dispatched
    /// a batch in it.
    ring: Option<Option<StampRing<(u32, bool)>>>,
    now: RealFrame,
    /// The slot opened in this frame.
    open: Option<u32>,
    window: FrameWindow,
    /// The window's end was seen: frames waited for its read backs.
    drain: Option<u32>,
    done: bool,
    /// The work outside the markers counted at the last frame's close (the volume's uploads and
    /// [`FRAME_GPU_OUTSIDE`]), and that frame's id.
    uploads: u64,
    closed: Option<u32>,
    said: bool,
}

fn extract(mut fg: ResMut<FrameGpu>, real: Extract<Option<Res<RealFrame>>>) {
    fg.now = real.as_deref().copied().unwrap_or_default();
}

/// The work outside the markers so far: the bounce volume's uploads and the rest counted.
fn outside(rtgi: Option<&RtgiCounts>) -> u64 {
    rtgi.map_or(0, |c| c.all()[Did::Upload as usize]) + FRAME_GPU_OUTSIDE.load(Ordering::Relaxed)
}

fn open(mut fg: ResMut<FrameGpu>, device: Res<RenderDevice>, queue: Res<RenderQueue>, rtgi: Option<Res<RtgiCounts>>) {
    let fg = &mut *fg;
    if fg.done {
        return;
    }
    let (device, queue) = (device.wgpu_device(), &**queue);
    if fg.ring.is_none() {
        fg.ring = Some(StampRing::new(device, queue, "rtgi_frame_gpu").map_err(|why| warn!("rtgi frame gpu: no intervals ({why}); every frame of the window is one without a timestamp")).ok());
    }
    if let Some(ring) = fg.ring.as_mut().and_then(Option::as_mut) {
        for ((id, batch), ms) in ring.poll() {
            match ms {
                Some(ms) => {
                    info!("rtgi frame gpu: frame {id}: {ms:.3} ms{}", if batch { " batch" } else { "" });
                    fg.window.record(id, ms);
                }
                None => info!("rtgi frame gpu: frame {id}: no timestamp (its read back failed)"),
            }
        }
    }
    let (id, window) = (fg.now.id, fg.now.window);
    // Work outside the markers since the last close: after that frame's closing (the cleanup's) or
    // before this one's opening (extraction's): both frames count without a timestamp.
    let touched = outside(rtgi.as_deref()) != fg.uploads;
    if touched && window != GpuWindow::Before {
        if let Some(last) = fg.closed.filter(|l| fg.window.holds(*l)) {
            fg.window.taint(last);
            info!("rtgi frame gpu: frame {last}: without a timestamp (GPU work outside the markers after its close or before the next opening)");
        }
    }
    match window {
        GpuWindow::Before => {}
        GpuWindow::In => {
            if !std::mem::replace(&mut fg.said, true) {
                info!("rtgi frame gpu: each interval opens with a submit of its own at the start of the render schedule, right after extraction, and closes with one after the render system (its graph's submits, the screenshot and GPU readback submit, the present); not inside it: writes staged during extraction (alike in both arms) and work other code submits on queues of its own; inside it, where the GPU waits: the render thread's preparation and recording, and a present that blocks; a frame touched by GPU work outside the markers (the bounce volume's or the sun visibility's uploads at extraction, the terrain atlas's submit in the cleanup) counts as one without a timestamp, as does the frame before it");
            }
            fg.window.inside(id);
            fg.window.bounds(fg.now.first_in, fg.now.last_in);
            let slot = fg.ring.as_ref().and_then(Option::as_ref).and_then(StampRing::take);
            if touched {
                fg.window.taint(id);
                info!("rtgi frame gpu: frame {id}: without a timestamp (GPU work outside the markers before its opening or after the last close: the bounce volume's or the sun visibility's uploads, the terrain atlas's submit)");
            } else if let (Some(ring), Some(slot)) = (fg.ring.as_ref().and_then(Option::as_ref), slot) {
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_frame_gpu_open") });
                drop(encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("rtgi_frame_gpu_open"), timestamp_writes: Some(ring.writes(slot, true, false)) }));
                queue.submit([encoder.finish()]);
                fg.open = Some(slot);
            } else {
                fg.window.without.push(id);
                info!("rtgi frame gpu: frame {id}: without a timestamp (no slot free, or no timestamps)");
            }
        }
        GpuWindow::After => {
            // Every frame `Update` met in the window is expected, those never rendered too.
            fg.window.bounds(fg.now.first_in, fg.now.last_in);
            if fg.window.first.is_none() {
                fg.done = true;
                return;
            }
            let waited = fg.drain.map_or(0, |w| w + 1);
            fg.drain = Some(waited);
            let window = &fg.window;
            let pending = fg.ring.as_ref().and_then(Option::as_ref).map_or(0, |r| r.in_flight(|t| window.holds(t.0)).len());
            if pending == 0 || waited >= DRAIN_FRAMES {
                let incomplete = if fg.now.interrupted { "INCOMPLETE (the visit changed in the window): " } else { "" };
                info!("rtgi frame gpu: {incomplete}{}", fg.window.text());
                fg.done = true;
            }
        }
    }
}

fn close(mut fg: ResMut<FrameGpu>, device: Res<RenderDevice>, queue: Res<RenderQueue>, rtgi: Option<Res<RtgiCounts>>, lane: Option<Res<LaneFrame>>) {
    let fg = &mut *fg;
    fg.uploads = outside(rtgi.as_deref());
    fg.closed = Some(fg.now.id);
    let (Some(slot), Some(ring)) = (fg.open.take(), fg.ring.as_mut().and_then(Option::as_mut)) else { return };
    let (device, queue) = (device.wgpu_device(), &**queue);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rtgi_frame_gpu_close") });
    drop(encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("rtgi_frame_gpu_close"), timestamp_writes: Some(ring.writes(slot, false, true)) }));
    ring.resolve(&mut encoder, slot, (fg.now.id, lane.is_some_and(|l| l.batch)));
    queue.submit([encoder.finish()]);
}
