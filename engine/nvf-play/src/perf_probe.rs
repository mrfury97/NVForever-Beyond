//! Streaming and planning counters for the span profile (#7556's sibling, #7557): the
//! terrain detail planner, the physics model cache, drawn-floor ground queries, the
//! physics cell plan, the draw-distance range pass and the terrain wireframe overlay.
//!
//! Counted only after [`enable`] (the engine's `NVF_PLAY_TEST_PROFILE`); otherwise each
//! call site pays one relaxed load. [`take`] returns the sums since the last take.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

static ON: AtomicBool = AtomicBool::new(false);

/// The counters, in [`Counts`] order.
static C: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
const N: usize = 22;

/// What a counter counts (index into the table).
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum K {
    /// Terrain detail plans made, plans with no job, the planner's nanoseconds, the
    /// quadrants it looked at, and the jobs it returned.
    TerrainPlans,
    TerrainEmpty,
    TerrainNs,
    TerrainQuadrants,
    TerrainJobs,
    /// Physics model cache lookups, the lower-case keys made for them (one each), lookups
    /// that made a new slot, and nanoseconds waiting for and holding the map's lock.
    ModelLookups,
    ModelKeys,
    ModelNew,
    ModelLockNs,
    /// Drawn-floor ground queries, triangles they tested, triangles in the height window,
    /// queries that found a floor.
    GroundQueries,
    GroundTris,
    GroundInWindow,
    GroundHits,
    /// Physics cell plans made, plans with something to load or unload.
    PhysPlans,
    PhysNonEmpty,
    /// Draw-distance range passes with something to visit, those that visited every mesh
    /// (a setting changed), the meshes visited, and the ranges inserted.
    DrawPasses,
    DrawAll,
    DrawMeshes,
    DrawInserts,
    /// Terrain wireframe syncs while on, the shown cells they looked at, and the cells
    /// outlined again.
    WireSyncs,
    WireShown,
    WireRedrawn,
}

/// Count from now on.
pub fn enable() {
    ON.store(true, Relaxed);
}

/// Whether counting is on (to skip work that only feeds a counter).
#[inline]
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// Add `n` to counter `k`.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_once_enabled_and_take_resets() {
        // Off: nothing counts. (The statics are shared: this test only adds to its own
        // counter, WireRedrawn, and reads it relative to before.)
        let before = C[K::WireRedrawn as usize].load(Relaxed);
        if !on() {
            add(K::WireRedrawn, 5);
            assert_eq!(C[K::WireRedrawn as usize].load(Relaxed), before);
        }
        enable();
        add(K::WireRedrawn, 3);
        let t = take();
        assert!(t[K::WireRedrawn as usize] >= 3);
        assert_eq!(C[K::WireRedrawn as usize].load(Relaxed), 0);
    }
}
