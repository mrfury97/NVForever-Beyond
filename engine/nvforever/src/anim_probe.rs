//! Actor pose, material and animation-request counters for the span profile (#7559):
//! driven materials (`actor_materials`), jump tracking (`actor_jumps`), animation path
//! overrides (`anim_paths`), animation state (`anim_state`), collision poses
//! (`object_anims::publish_poses`) and script group requests (`actor_groups`).
//!
//! Counted only after [`enable`] (the profile, `NVF_PLAY_TEST_PROFILE`); otherwise each
//! call site pays one relaxed load. [`take`] returns the sums since the last take.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

static ON: AtomicBool = AtomicBool::new(false);
pub const N: usize = 30;
static C: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

/// What a counter counts (index into the table).
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum K {
    /// Driven-material poses (an actor with material tracks, a frame), track names
    /// looked up, their bytes, hierarchy searches, nodes visited, searches that found
    /// nothing, poses that looked again at every name.
    MatPoses,
    MatNames,
    MatNameBytes,
    MatSearches,
    MatVisited,
    MatMisses,
    MatLookAgain,
    /// Jump tracking updates, actors put into the new map, take-off and landing messages.
    JumpUpdates,
    JumpTracked,
    JumpEvents,
    /// Animation path runs past the empty early return, actors asked, actors with an
    /// override, bytes of paths copied for the published map, publications that changed.
    PathRuns,
    PathActors,
    PathOverridden,
    PathCopiedBytes,
    PathChanged,
    /// Animation state: clip paths normalised (`strip_meshes` + lower-case), their bytes,
    /// those whose sequence was already told (a hit).
    StatePaths,
    StateBytes,
    StateHits,
    /// Collision pose publications, rigs published, clip-name bytes copied, nanoseconds.
    PosePublishes,
    PoseRigs,
    PoseNameBytes,
    PoseNs,
    /// Script group requests reaching the engine, named ones, their name bytes, repeats
    /// (the same group and flag as the actor's last request), cache keys made, their
    /// skeleton and prefix bytes, cache hits, requests for the loop already playing.
    GroupAsked,
    GroupNamed,
    GroupNameBytes,
    GroupRepeats,
    GroupKeys,
    GroupKeyBytes,
    GroupHits,
    GroupAlready,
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
    #[cfg(test)]
    HERE.with_borrow_mut(|c| c[k as usize] += n);
    if on() {
        C[k as usize].fetch_add(n, Relaxed);
    }
}

/// The sums since the last call, in [`K`] order, each reset to 0.
pub fn take() -> [u64; N] {
    std::array::from_fn(|i| C[i].swap(0, Relaxed))
}

#[cfg(test)]
thread_local! {
    /// What this thread counted: a test's own, whatever the tests beside it count.
    static HERE: std::cell::RefCell<[u64; N]> = const { std::cell::RefCell::new([0; N]) };
}

/// This thread's sums since its last call (tests), counted whether enabled or not.
#[cfg(test)]
pub(crate) fn take_here() -> [u64; N] {
    HERE.replace([0; N])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_once_enabled_and_take_resets() {
        // Off: nothing counted (the test binary never ran the profile).
        if !on() {
            add(K::GroupAsked, 3);
            assert_eq!(take()[K::GroupAsked as usize], 0);
        }
        enable();
        add(K::GroupAsked, 3);
        add(K::GroupAsked, 2);
        assert_eq!(take()[K::GroupAsked as usize], 5);
        assert_eq!(take()[K::GroupAsked as usize], 0);
    }
}
