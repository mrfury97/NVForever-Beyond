//! Code Mods presentation counters for the span profile (#7562): weather layers' folding
//! and the sky refreshes they cause (`codemod_weather`, `sky::update_sky`), animation and
//! prop rig resolution (`codemod_anim`), and HUD bar and text updates (`codemod_hud`).
//!
//! Counted only after [`enable`] (the profile, `NVF_PLAY_TEST_PROFILE`); otherwise each
//! call site pays one relaxed load. [`take`] returns the sums since the last take.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

static ON: AtomicBool = AtomicBool::new(false);
pub const N: usize = 29;
static C: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

/// What a counter counts (index into the table).
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum K {
    /// Weather folding passes, layers held, passes with an override, refreshes asked
    /// (the override differs from last frame's), of them those where only the cloud
    /// phase differs, nanoseconds.
    WxPasses,
    WxLayers,
    WxOverride,
    WxRefresh,
    WxPhaseOnly,
    WxNs,
    /// Sky updates, those that saw the sky changed, nanoseconds.
    SkyPasses,
    SkyChanged,
    SkyNs,
    /// Animation passes (with handles), animation handles, prop passes (with props),
    /// prop handles.
    AnimPasses,
    AnimHandles,
    PropPasses,
    PropHandles,
    /// Rig resolutions, rigs compared, live rigs at each resolution, misses, nanoseconds
    /// (the search and the rig's clone).
    Resolves,
    RigCompares,
    RigsLive,
    ResolveMisses,
    ResolveNs,
    /// Clips bound to a rig afresh, bindings reused, nanoseconds of the animation pass.
    AnimBinds,
    AnimReuse,
    AnimNs,
    /// HUD bar updates, label writes, writes of the same text, labels spawned, removed.
    BarUpdates,
    BarLabelWrites,
    BarLabelSame,
    BarLabelSpawns,
    BarLabelRemoves,
    /// HUD text updates, of them with the same text.
    TextUpdates,
    TextSame,
    /// UI text entities marked changed this frame (all of them, the game's too).
    TextChanged,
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

/// An `Instant` when counting, for [`time`].
#[inline]
pub fn start() -> Option<Instant> {
    on().then(Instant::now)
}

/// Nanoseconds since `t0`, when counting (`t0` is `None` otherwise).
#[inline]
pub fn time(k: K, t0: Option<Instant>) {
    if let Some(t0) = t0 {
        add(k, t0.elapsed().as_nanos() as u64);
    }
}

/// Adds the nanoseconds until it is dropped (for a function with many returns).
pub struct Timed(K, Option<Instant>);

impl Timed {
    pub fn new(k: K) -> Timed {
        Timed(k, start())
    }
}

impl Drop for Timed {
    fn drop(&mut self) {
        time(self.0, self.1);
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
    fn counts_once_enabled_and_take_resets() {
        let _ = take();
        enable();
        add(K::BarLabelSame, 2);
        {
            let _t = Timed::new(K::SkyNs);
        }
        let c = take();
        assert_eq!(c[K::BarLabelSame as usize], 2);
        assert_eq!(take()[K::BarLabelSame as usize], 0);
    }
}
