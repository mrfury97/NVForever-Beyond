//! Ambient audio counters for the span profile (#7560): the ambient loops' retention
//! (`ambient`), the sound grid's queries (`sound_grid`), split screen's merge of two
//! listeners' markers, the sound cover's scans (`sound_cover`) and the game's sound
//! request queue as the engine drains it (`world_sounds`).
//!
//! Counted only after [`enable`] (the profile, `NVF_PLAY_TEST_PROFILE`); otherwise each
//! call site pays one relaxed load. [`take`] returns the sums since the last take.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

static ON: AtomicBool = AtomicBool::new(false);
pub const N: usize = 22;
static C: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

/// What a counter counts (index into the table).
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum K {
    /// Ambient retention passes, loops held before, keys sounding, membership comparisons
    /// (each loop's search of the sounding list, up to its match), nanoseconds, loops stopped.
    AmbPasses,
    AmbLoops,
    AmbSounding,
    AmbCompares,
    AmbNs,
    AmbStops,
    /// Sound grid queries, buckets passed, entries out, nanoseconds sorting.
    GridQueries,
    GridBuckets,
    GridOut,
    GridSortNs,
    /// Split screen merges, the second listener's entries, nanoseconds merging.
    SplitMerges,
    SplitTheirs,
    SplitNs,
    /// Sound cover scans, notes before the scan, notes let go, nanoseconds.
    CoverScans,
    CoverNotes,
    CoverExpired,
    CoverNs,
    /// Sound request drains, requests drained, drains that found the queue full, the
    /// most found at once (a maximum, not a sum).
    QueueDrains,
    QueueDrained,
    QueueFull,
    QueueMost,
    /// Cover notes made (`SoundCover::note`).
    CoverNoted,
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

/// Keep the largest `n` seen (for a maximum counter).
#[inline]
pub fn most(k: K, n: u64) {
    if on() {
        C[k as usize].fetch_max(n, Relaxed);
    }
}

/// The sums since the last call, in [`K`] order, each reset to 0.
pub fn take() -> [u64; N] {
    std::array::from_fn(|i| C[i].swap(0, Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_and_maxima_reset_on_take() {
        enable();
        add(K::GridQueries, 2);
        add(K::GridQueries, 3);
        most(K::QueueMost, 4);
        most(K::QueueMost, 9);
        most(K::QueueMost, 5);
        let t = take();
        assert_eq!(t[K::GridQueries as usize], 5);
        assert_eq!(t[K::QueueMost as usize], 9);
        assert_eq!(take()[K::GridQueries as usize], 0);
    }
}
