//! Code Mods 0.3 Pillar 7 (`dev-tools`) runtime telemetry, live inspector
//! snapshots, hot-reload outcomes, sandboxed REPL contracts, and bounded
//! developer log ring buffer.

use crate::owned_handles::{CleanupDomain, HandleKind};
use crate::{ApiVersion, Runtime};
use std::collections::VecDeque;

/// Maximum fuel granted to one sandboxed DevTools REPL evaluation.
/// Infinite loops trap cleanly in milliseconds without freezing the game.
pub const REPL_FUEL_BUDGET: u64 = 500_000;

/// Maximum byte length of a formatted REPL output string.
pub const REPL_MAX_OUTPUT_BYTES: usize = 4096;

/// Maximum byte length of a REPL input snippet.
pub const REPL_MAX_SOURCE_BYTES: usize = 16 * 1024;

/// Maximum entries retained in the DevTools live log ring buffer.
pub const MAX_DEV_LOGS: usize = 256;

/// Rolling window length (samples) for per-mod average CPU microsecond telemetry.
pub const TELEMETRY_WINDOW_SAMPLES: usize = 64;

/// Runtime lifecycle status of a loaded code mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModRuntimeStatus {
    Active,
    Faulted(String),
    Disabled(String),
}

impl ModRuntimeStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Faulted(_) => "FAULTED",
            Self::Disabled(_) => "DISABLED",
        }
    }
}

/// Real-time per-mod profiler telemetry exported to the `F9` Code Mod Inspector.
#[derive(Clone, Debug, PartialEq)]
pub struct PerModTelemetry {
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub api: ApiVersion,
    pub runtime: Runtime,
    pub status: ModRuntimeStatus,
    pub last_us: f64,
    pub avg_us: f64,
    pub peak_us: f64,
    pub last_fuel_used: u64,
    pub frame_fuel_used: u64,
    pub fuel_budget: u64,
    pub total_ticks: u64,
    pub total_events: u64,
    pub total_faults: u64,
    pub reloads: u64,
    pub last_reload_ms: Option<f64>,
    pub storage_keys: usize,
}

/// Rolling per-mod CPU timing, fuel, and fault tracker maintained inside `Host`.
#[derive(Clone, Debug)]
pub struct ModTelemetryTracker {
    samples_us: VecDeque<f64>,
    sum_us: f64,
    pub last_us: f64,
    pub peak_us: f64,
    pub last_fuel_used: u64,
    pub frame_fuel_used: u64,
    pub last_frame_fuel_used: u64,
    pub total_ticks: u64,
    pub total_events: u64,
    pub total_faults: u64,
    pub reloads: u64,
    pub last_reload_ms: Option<f64>,
    pub fault_reason: Option<String>,
}

impl Default for ModTelemetryTracker {
    fn default() -> Self {
        Self {
            samples_us: VecDeque::with_capacity(TELEMETRY_WINDOW_SAMPLES),
            sum_us: 0.0,
            last_us: 0.0,
            peak_us: 0.0,
            last_fuel_used: 0,
            frame_fuel_used: 0,
            last_frame_fuel_used: 0,
            total_ticks: 0,
            total_events: 0,
            total_faults: 0,
            reloads: 0,
            last_reload_ms: None,
            fault_reason: None,
        }
    }
}

impl ModTelemetryTracker {
    /// Record one guest invocation's wall-clock microseconds and fuel consumed.
    pub fn record_call(&mut self, elapsed_us: f64, fuel_used: u64, is_tick: bool, is_event: bool) {
        let elapsed_us = if elapsed_us.is_finite() && elapsed_us >= 0.0 {
            elapsed_us
        } else {
            0.0
        };
        if self.samples_us.len() >= TELEMETRY_WINDOW_SAMPLES {
            if let Some(old) = self.samples_us.pop_front() {
                self.sum_us = (self.sum_us - old).max(0.0);
            }
        }
        self.samples_us.push_back(elapsed_us);
        self.sum_us += elapsed_us;
        self.last_us = elapsed_us;
        if elapsed_us > self.peak_us {
            self.peak_us = elapsed_us;
        }
        self.last_fuel_used = fuel_used;
        self.frame_fuel_used = self.frame_fuel_used.saturating_add(fuel_used);
        if is_tick {
            self.total_ticks = self.total_ticks.saturating_add(1);
        }
        if is_event {
            self.total_events = self.total_events.saturating_add(1);
        }
    }

    pub fn record_fault(&mut self, reason: String) {
        self.total_faults = self.total_faults.saturating_add(1);
        self.fault_reason = Some(reason);
    }

    pub fn record_reload(&mut self, elapsed_ms: f64) {
        self.reloads = self.reloads.saturating_add(1);
        self.last_reload_ms = Some(elapsed_ms.max(0.0));
        self.fault_reason = None;
        self.samples_us.clear();
        self.sum_us = 0.0;
        self.last_us = 0.0;
        self.peak_us = 0.0;
        self.last_fuel_used = 0;
        self.frame_fuel_used = 0;
        self.last_frame_fuel_used = 0;
    }

    /// Roll per-frame fuel counter over at the start of a new gameplay frame.
    pub fn begin_frame(&mut self) {
        self.last_frame_fuel_used = self.frame_fuel_used;
        self.frame_fuel_used = 0;
    }

    pub fn avg_us(&self) -> f64 {
        if self.samples_us.is_empty() {
            0.0
        } else {
            self.sum_us / (self.samples_us.len() as f64)
        }
    }

    /// Active frame fuel (prefers current frame if non-zero, else previous frame).
    pub fn display_frame_fuel(&self) -> u64 {
        if self.frame_fuel_used > 0 {
            self.frame_fuel_used
        } else {
            self.last_frame_fuel_used
        }
    }
}

/// One active layer entry in `LayeredModifierRegistry` for live inspection.
#[derive(Clone, Debug, PartialEq)]
pub struct ModifierLayerSnapshot {
    pub mod_id: String,
    pub target: String,
    pub layer: String,
    pub priority: i32,
    pub weight: f32,
    pub mode: &'static str,
    pub value: f64,
}

/// Aggregated live handle count for `(mod_id, HandleKind)` in `OwnedHandleRegistry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedHandleSummary {
    pub mod_id: String,
    pub kind: HandleKind,
    pub domain: CleanupDomain,
    pub count: usize,
}

/// Read-only snapshot of `3D` `ModInterop` exports and topic subscriptions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InteropInspectorSnapshot {
    /// `(mod_id, fn_name, schema_hint)`
    pub exports: Vec<(String, String, String)>,
    /// `(subscriber_mod_id, publisher_mod_id, topic)`
    pub subscriptions: Vec<(String, String, String)>,
}

/// Complete read-only DevTools snapshot pulled from `Host`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DevToolsSnapshot {
    pub dev_mode: bool,
    pub mods: Vec<PerModTelemetry>,
    pub modifier_layers: Vec<ModifierLayerSnapshot>,
    pub handle_counts: Vec<OwnedHandleSummary>,
    pub total_handles: usize,
    pub interop: InteropInspectorSnapshot,
}

/// Script runtime selectable in the DevTools REPL console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplRuntime {
    Luau,
}

impl ReplRuntime {
    pub fn label(self) -> &'static str {
        match self {
            Self::Luau => "Luau",
        }
    }
}

/// Outcome of one sandboxed REPL evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplResult {
    pub ok: bool,
    pub output: String,
    pub elapsed_us: f64,
    pub fuel_used: u64,
}

/// Truncate a REPL output string cleanly to `REPL_MAX_OUTPUT_BYTES` on a UTF-8 char boundary.
pub fn truncate_repl_output(mut text: String) -> String {
    if text.len() <= REPL_MAX_OUTPUT_BYTES {
        return text;
    }
    let suffix = "... [truncated]";
    let limit = REPL_MAX_OUTPUT_BYTES.saturating_sub(suffix.len());
    let mut end = limit.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str(suffix);
    text
}

/// Severity / category of a DevTools log entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevLogLevel {
    Info,
    Warn,
    Error,
    Reload,
}

impl DevLogLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERR",
            Self::Reload => "RELOAD",
        }
    }
}

/// One entry in the bounded DevTools live log ring buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevLogEntry {
    pub seq: u64,
    pub level: DevLogLevel,
    pub mod_id: String,
    pub message: String,
}

/// Bounded ring buffer (`<= MAX_DEV_LOGS`) of DevTools logs, reload timings, and faults.
#[derive(Clone, Debug, Default)]
pub struct DevLogBuffer {
    next_seq: u64,
    entries: VecDeque<DevLogEntry>,
}

impl DevLogBuffer {
    pub fn push(&mut self, level: DevLogLevel, mod_id: impl Into<String>, message: impl Into<String>) {
        self.next_seq = self.next_seq.saturating_add(1);
        if self.entries.len() >= MAX_DEV_LOGS {
            self.entries.pop_front();
        }
        self.entries.push_back(DevLogEntry {
            seq: self.next_seq,
            level,
            mod_id: mod_id.into(),
            message: message.into(),
        });
    }

    pub fn entries(&self) -> &VecDeque<DevLogEntry> {
        &self.entries
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
