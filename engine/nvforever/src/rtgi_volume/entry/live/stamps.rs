//! Timestamps of GPU work read back without waiting, a slot a sample (8L's transient lane, a slot a
//! frame of its batches, and the whole-frame aid) [design]: one query set of two timestamps a slot,
//! each slot its own resolve and read buffers, so that one in flight never leaves the next frame
//! without. A sample that finds no slot free, or whose map fails, has none, and says so. 8a2's own
//! single [`super::render`] `Stamps` stays as it is with the lane off.

use nvf_rtgi_live::scoped;
use std::sync::{Arc, Mutex, PoisonError};

/// Slots of a ring: samples in flight at once at the most (a read back takes two or three frames).
pub(super) const SLOTS: u32 = 16;

enum State<T> {
    Free,
    /// Written and resolved into the slot's buffers in a submit of this frame.
    Copied(T),
    Mapping(T, Arc<Mutex<Option<bool>>>),
}

struct Slot<T> {
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    state: State<T>,
}

/// The ring; `T` says whose a sample is (a frame's id and what it did).
pub(super) struct StampRing<T> {
    set: wgpu::QuerySet,
    slots: Vec<Slot<T>>,
    /// Nanoseconds a tick.
    period: f32,
}

impl<T: Copy> StampRing<T> {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue, label: &'static str) -> Result<StampRing<T>, String> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return Err("the device gives no timestamps".into());
        }
        let usage = |u| wgpu::BufferDescriptor { label: Some(label), size: 16, usage: u, mapped_at_creation: false };
        scoped(device, label, || StampRing {
            set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some(label), ty: wgpu::QueryType::Timestamp, count: 2 * SLOTS }),
            slots: (0..SLOTS)
                .map(|_| Slot {
                    resolve: device.create_buffer(&usage(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC)),
                    read: device.create_buffer(&usage(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ)),
                    state: State::Free,
                })
                .collect(),
            period: queue.get_timestamp_period(),
        })
    }

    /// A free slot for a sample of this frame, if there is one.
    pub(super) fn take(&self) -> Option<u32> {
        self.slots.iter().position(|s| matches!(s.state, State::Free)).map(|i| i as u32)
    }

    /// The pass writes of slot `slot`: its beginning, its end, or both.
    pub(super) fn writes(&self, slot: u32, begin: bool, end: bool) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites { query_set: &self.set, beginning_of_pass_write_index: begin.then_some(2 * slot), end_of_pass_write_index: end.then_some(2 * slot + 1) }
    }

    /// After both of slot `slot`'s timestamps are written (in this encoder or one submitted before
    /// it): resolved and copied for reading, of `tag`.
    pub(super) fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder, slot: u32, tag: T) {
        let s = &mut self.slots[slot as usize];
        encoder.resolve_query_set(&self.set, 2 * slot..2 * slot + 2, &s.resolve, 0);
        encoder.copy_buffer_to_buffer(&s.resolve, 0, &s.read, 0, 16);
        s.state = State::Copied(tag);
    }

    /// Samples in flight, of those `of` says.
    pub(super) fn in_flight(&self, of: impl Fn(&T) -> bool) -> Vec<T> {
        self.slots
            .iter()
            .filter_map(|s| match &s.state {
                State::Free => None,
                State::Copied(t) | State::Mapping(t, _) => of(t).then_some(*t),
            })
            .collect()
    }

    /// A step on, once a frame (the copies of the frame before were submitted): the samples read
    /// back since, each with its milliseconds, or none where its map failed or its ticks make no
    /// interval.
    pub(super) fn poll(&mut self) -> Vec<(T, Option<f32>)> {
        let mut out = Vec::new();
        for s in &mut self.slots {
            match &s.state {
                State::Free => {}
                State::Copied(tag) => {
                    let done = Arc::new(Mutex::new(None));
                    let set = done.clone();
                    s.read.map_async(wgpu::MapMode::Read, .., move |r| *set.lock().unwrap_or_else(PoisonError::into_inner) = Some(r.is_ok()));
                    s.state = State::Mapping(*tag, done);
                }
                State::Mapping(tag, done) => {
                    let Some(ok) = *done.lock().unwrap_or_else(PoisonError::into_inner) else { continue };
                    let tag = *tag;
                    let mut ticks = None;
                    if ok {
                        ticks = s.read.get_mapped_range(..).ok().map(|b| [0, 8].map(|i| u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"))));
                        s.read.unmap();
                    }
                    s.state = State::Free;
                    out.push((tag, ticks.and_then(|t| span_ms(t, self.period))));
                }
            }
        }
        out
    }
}

/// Milliseconds between two ticks of `period` nanoseconds; none where the second is not after the
/// first or the result is no number.
pub(super) fn span_ms([a, b]: [u64; 2], period: f32) -> Option<f32> {
    let ms = (b.checked_sub(a)? as f64 * f64::from(period) * 1e-6) as f32;
    (b > a && ms.is_finite()).then_some(ms)
}
