//! Lamp, room probe and ray-traced shadow setup counters for the span profile (#7558):
//! the lamp fixture search (`light_shadow_detail::soften`), the room probes' reach count
//! (`reflection_sky::room_probes`), the room split's merged runs (`rt_shadows::split`) and
//! the shadow slot list (`rt_shadows::slotted`).
//!
//! Counted only after [`enable`] (the profile, `NVF_PLAY_TEST_PROFILE`); otherwise each
//! call site pays one relaxed load. [`take`] returns the sums since the last take.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

static ON: AtomicBool = AtomicBool::new(false);
pub const N: usize = 21;
static C: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

/// What a counter counts (index into the table).
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum K {
    /// `soften` runs on Quality, runs that saw new fixtures, point lamps considered,
    /// fixture searches made (a lamp without a kept size), fixtures visited by them, searches
    /// that found a fixture in reach, fixtures present (summed per run), nanoseconds.
    SoftenRuns,
    SoftenNewFixtures,
    SoftenLamps,
    SoftenSearches,
    SoftenVisits,
    SoftenMatched,
    SoftenFixtures,
    SoftenNs,
    /// Room probe input passes, those that refilled (asked for a new cube), those discarded
    /// (inputs unchanged), lamps looked at for reach, nanoseconds counting reach, nanoseconds
    /// making the room's inputs.
    ProbePasses,
    ProbeRefills,
    ProbeDiscarded,
    ProbeLamps,
    ProbeReachNs,
    ProbeInputsNs,
    /// Room split classifications, runs merged (in), runs out, nanoseconds merging.
    SplitClasses,
    SplitRunsIn,
    SplitRunsOut,
    SplitMergeNs,
    /// Shadow slot list rebuilds, those that changed it, slots summed.
    SlotRebuilds,
    SlotChanges,
    SlotLamps,
}

/// Count from now on.
pub fn enable() {
    ON.store(true, Relaxed);
}

#[inline]
pub fn on() -> bool {
    ON.load(Relaxed)
}

#[inline]
pub fn add(k: K, n: u64) {
    if on() {
        C[k as usize].fetch_add(n, Relaxed);
    }
}

/// The sums since the last call, in [`K`] order, each reset to 0.
pub fn take() -> [u64; N] {
    std::array::from_fn(|i| C[i].swap(0, Relaxed))
}
