//! HUD text counters for the span profile (#7561): the subtitles' text built before the
//! redraw check (`script_hud`), the needs' status words (`hud_needs`) and the dialogue
//! choice labels copied for the menu sounds (`ui_sounds`).
//!
//! Counted only after [`enable`] (the profile, `NVF_PLAY_TEST_PROFILE`); otherwise each
//! call site pays one relaxed load. [`take`] returns the sums since the last take.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

static ON: AtomicBool = AtomicBool::new(false);
pub const N: usize = 19;
static C: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

/// What a counter counts (index into the table).
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum K {
    /// Subtitle builds: all, those for the redraw check (`script_hud::draw`), those for the
    /// tile HUD (`hud_subtitles_shown`, `hud_subtitle_texts`).
    SubCalls,
    SubFromView,
    SubFromTiles,
    /// Speech lines looked at, lines heard (or shown anyway), strings made, their bytes,
    /// nanoseconds building.
    SubSpeech,
    SubHeard,
    SubStrings,
    SubBytes,
    SubNs,
    /// Redraw checks that found the subtitles changed.
    SubChanged,
    /// Needs passes, status explanations made, their bytes, nanoseconds, passes whose
    /// result changed (`NeedWords` written).
    NeedPasses,
    NeedWhyStrings,
    NeedWhyBytes,
    NeedNs,
    NeedChanged,
    /// Menu sound passes, dialogue choice labels copied, their bytes, nanoseconds
    /// (`seen_now`), passes whose result changed.
    SeenCalls,
    SeenLabels,
    SeenBytes,
    SeenNs,
    SeenChanged,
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

/// Nanoseconds since `t0`, when counting (`t0` is `None` otherwise).
#[inline]
pub fn time(k: K, t0: Option<std::time::Instant>) {
    if let Some(t0) = t0 {
        add(k, t0.elapsed().as_nanos() as u64);
    }
}

/// An `Instant` when counting, for [`time`].
#[inline]
pub fn start() -> Option<std::time::Instant> {
    on().then(std::time::Instant::now)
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
        // Other tests do not enable the probe; this one owns its counters.
        let _ = take();
        enable();
        add(K::SubStrings, 3);
        add(K::SubStrings, 2);
        let c = take();
        assert_eq!(c[K::SubStrings as usize], 5);
        assert_eq!(take()[K::SubStrings as usize], 0);
    }
}
