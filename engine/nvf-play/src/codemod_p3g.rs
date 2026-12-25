//! Code Mods 0.3 Pillar 7 (`3G`: `dev-tools`) engine bridge (`engine/nvf-play`).
//!
//! Coordinates:
//! - Lock-free `devtools_open` modal input isolation (matching `Phase3fBridge::has_modal_open`)
//! - `--codemod-dev` / `NVF_CODEMOD_DEV` live dev-mode flag
//! - Bounded 3D raycast debug ring buffer (`<= 64` entries, `2.0 s` TTL) for `Gizmos -> Raycasts`
//! - Shared bounded `DevLogBuffer` (`<= 256` entries) for hot-reload timings, diagnostics & faults

use bevy::prelude::*;
use fnv_codemod::phase3g::{DevLogBuffer, DevLogEntry, DevLogLevel};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

fn monotonic_secs() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Maximum raycast debug segments retained for `Gizmos -> Raycasts`.
pub const MAX_RAYCAST_DEBUG: usize = 64;

/// Time-to-live (seconds) for raycast debug segments.
pub const RAYCAST_TTL_SECS: f64 = 2.0;

/// One recorded codemod raycast segment for 3D wireframe debug gizmo rendering.
#[derive(Clone, Debug, PartialEq)]
pub struct RaycastDebugEntry {
    pub origin: [f32; 3],
    pub dir: [f32; 3],
    pub max_dist: f32,
    pub hit_pos: Option<[f32; 3]>,
    pub recorded_at_secs: f64,
}

#[derive(Default)]
struct Phase3gInner {
    raycasts: VecDeque<RaycastDebugEntry>,
    logs: DevLogBuffer,
    reloaded: std::collections::BTreeSet<String>,
}

/// Thread-safe bridge connecting `nvf-play` input isolation, hot-reload logging,
/// raycast debug capture, and `nvforever`'s `bevy_egui` Code Mod DevTools.
#[derive(Resource, Clone, Default)]
pub struct Phase3gBridge {
    devtools_open: Arc<AtomicBool>,
    dev_mode: Arc<AtomicBool>,
    inner: Arc<Mutex<Phase3gInner>>,
}

impl Phase3gBridge {
    /// Lock-free check for whether the Code Mod DevTools window is open.
    pub fn is_devtools_open(&self) -> bool {
        self.devtools_open.load(Ordering::Relaxed)
    }

    pub fn set_devtools_open(&self, open: bool) {
        self.devtools_open.store(open, Ordering::Relaxed);
    }

    pub fn is_dev_mode(&self) -> bool {
        self.dev_mode.load(Ordering::Relaxed)
    }

    pub fn set_dev_mode(&self, enabled: bool) {
        self.dev_mode.store(enabled, Ordering::Relaxed);
    }

    /// Record a codemod spatial raycast for `Gizmos -> Raycasts` visualization.
    pub fn record_raycast(
        &self,
        origin: [f32; 3],
        dir: [f32; 3],
        max_dist: f32,
        hit_pos: Option<[f32; 3]>,
        now_secs: f64,
    ) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.raycasts.len() >= MAX_RAYCAST_DEBUG {
            inner.raycasts.pop_front();
        }
        inner.raycasts.push_back(RaycastDebugEntry {
            origin,
            dir,
            max_dist,
            hit_pos,
            recorded_at_secs: now_secs,
        });
    }

    /// Record a codemod spatial raycast using the bridge's monotonic clock.
    pub fn record_raycast_now(
        &self,
        origin: [f32; 3],
        dir: [f32; 3],
        max_dist: f32,
        hit_pos: Option<[f32; 3]>,
    ) {
        self.record_raycast(origin, dir, max_dist, hit_pos, monotonic_secs());
    }

    /// Prune expired raycasts (`age > RAYCAST_TTL_SECS`) and return active entries.
    pub fn active_raycasts(&self, now_secs: f64) -> Vec<RaycastDebugEntry> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(front) = inner.raycasts.front() {
            if now_secs - front.recorded_at_secs > RAYCAST_TTL_SECS {
                inner.raycasts.pop_front();
            } else {
                break;
            }
        }
        inner.raycasts.iter().cloned().collect()
    }

    /// Return active raycasts using the bridge's monotonic clock.
    pub fn active_raycasts_now(&self) -> Vec<RaycastDebugEntry> {
        self.active_raycasts(monotonic_secs())
    }

    /// [design] Coalesce successful development reloads until the engine
    /// drops the corresponding asset handles. Log rotation cannot lose them.
    pub fn note_reload(&self, id: &str) {
        if self.is_dev_mode() && !id.is_empty() {
            self.inner.lock().unwrap_or_else(|e| e.into_inner()).reloaded.insert(id.to_owned());
        }
    }

    pub fn take_reloaded(&self) -> std::collections::BTreeSet<String> {
        std::mem::take(&mut self.inner.lock().unwrap_or_else(|e| e.into_inner()).reloaded)
    }

    pub fn push_log(&self, level: DevLogLevel, mod_id: impl Into<String>, message: impl Into<String>) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.logs.push(level, mod_id, message);
    }

    pub fn logs_snapshot(&self) -> Vec<DevLogEntry> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.logs.entries().iter().cloned().collect()
    }

    pub fn clear_logs(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.logs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raycast_ring_buffer_is_bounded_and_expires_after_ttl() {
        let bridge = Phase3gBridge::default();
        for i in 0..(MAX_RAYCAST_DEBUG + 12) {
            bridge.record_raycast(
                [i as f32, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                100.0,
                Some([i as f32 + 50.0, 0.0, 0.0]),
                10.0 + (i as f64) * 0.01,
            );
        }
        let active = bridge.active_raycasts(10.8);
        assert_eq!(active.len(), MAX_RAYCAST_DEBUG);
        assert_eq!(active[0].origin[0], 12.0);

        // After TTL passes, all entries expire cleanly.
        let expired = bridge.active_raycasts(15.0);
        assert!(expired.is_empty());
    }
}
