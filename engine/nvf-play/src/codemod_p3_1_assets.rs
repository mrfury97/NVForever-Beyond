//! Code Mods 0.3.1 background asset preparation bridge (`assets@0.3.1` / `C1`).
//!
//! Manages bounded asynchronous preparation tickets (`Queued -> Preparing ->
//! Uploading -> Ready | Cancelled | Failed`), per-owner and global CPU staging
//! and job caps, 30-second terminal ticket retention, deduplicated event
//! delivery (`ExtensionEvent::AssetFinished`), and F9 DevTools diagnostics.

use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
pub use fnv_codemod::phase3_1_world::{
    AssetBudgetSnapshot, AssetKind, AssetRequest, AssetState, ExtensionEvent, FailureReason,
    Phase3_1AssetsHost, MAX_PENDING_ASSET_JOBS_GLOBAL, MAX_PENDING_ASSET_JOBS_PER_OWNER,
};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Terminal asset tickets remain queryable for up to 30 seconds unless released earlier.
pub const ASSET_TERMINAL_RETENTION: Duration = Duration::from_secs(30);

/// Default per-mod and global caps synced from `CodeModAssetBudget`.
pub const DEFAULT_CPU_STAGING_CAP_BYTES: u64 = 128 * 1024 * 1024;
pub const DEFAULT_MOD_GPU_RESIDENT_CAP_BYTES: u64 = 256 * 1024 * 1024;
pub const DEFAULT_GPU_RESIDENT_CAP_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct AssetPrepJob {
    pub ticket: u64,
    pub mod_id: String,
    pub request: AssetRequest,
}

#[derive(Clone, Debug)]
struct AssetTicketRecord {
    owner: OwnerScope,
    request: AssetRequest,
    state: AssetState,
    cpu_bytes: u64,
    completed_at: Option<Instant>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssetDiagnosticsSnapshot {
    pub active_jobs: usize,
    pub queued_jobs: usize,
    pub preparing_jobs: usize,
    pub uploading_jobs: usize,
    pub ready_tickets: usize,
    pub cpu_staging_bytes: u64,
    pub cpu_staging_cap_bytes: u64,
    pub gpu_resident_bytes: u64,
    pub gpu_resident_cap_bytes: u64,
    pub cache_hits: u64,
    pub budget_denials: u64,
}

#[derive(Clone, Debug)]
struct PendingAssetEvent {
    owner: OwnerScope,
    event: ExtensionEvent,
}

struct AssetsState {
    next_ticket: u64,
    tickets: BTreeMap<u64, AssetTicketRecord>,
    queued_jobs: VecDeque<u64>,
    pending_events: VecDeque<PendingAssetEvent>,
    retired_mods: VecDeque<String>,

    cpu_staging_cap_bytes: u64,
    mod_gpu_resident_cap_bytes: u64,
    global_gpu_resident_cap_bytes: u64,
    max_jobs_per_owner: u32,
    max_jobs_global: u32,

    per_mod_gpu_resident: BTreeMap<String, u64>,
    per_mod_cache_hits: BTreeMap<String, u64>,
    per_mod_budget_denials: BTreeMap<String, u64>,
    total_gpu_resident: u64,
    total_cache_hits: u64,
    total_budget_denials: u64,
}

impl Default for AssetsState {
    fn default() -> Self {
        Self {
            next_ticket: 1,
            tickets: BTreeMap::new(),
            queued_jobs: VecDeque::new(),
            pending_events: VecDeque::new(),
            retired_mods: VecDeque::new(),
            cpu_staging_cap_bytes: DEFAULT_CPU_STAGING_CAP_BYTES,
            mod_gpu_resident_cap_bytes: DEFAULT_MOD_GPU_RESIDENT_CAP_BYTES,
            global_gpu_resident_cap_bytes: DEFAULT_GPU_RESIDENT_CAP_BYTES,
            max_jobs_per_owner: MAX_PENDING_ASSET_JOBS_PER_OWNER,
            max_jobs_global: MAX_PENDING_ASSET_JOBS_GLOBAL,
            per_mod_gpu_resident: BTreeMap::new(),
            per_mod_cache_hits: BTreeMap::new(),
            per_mod_budget_denials: BTreeMap::new(),
            total_gpu_resident: 0,
            total_cache_hits: 0,
            total_budget_denials: 0,
        }
    }
}

impl AssetsState {
    fn sweep_expired(&mut self, now: Instant) {
        self.tickets.retain(|_, rec| {
            let expired = rec
                .completed_at
                .is_some_and(|done| now.saturating_duration_since(done) >= ASSET_TERMINAL_RETENTION);
            !expired
        });
    }

    fn owner_ticket_count(&self, mod_id: &str) -> u32 {
        self.tickets
            .values()
            .filter(|r| r.owner.mod_id.as_ref() == mod_id)
            .count() as u32
    }

    fn total_cpu_staging_bytes(&self) -> u64 {
        self.tickets
            .values()
            .filter(|r| matches!(r.state, AssetState::Preparing | AssetState::Uploading))
            .map(|r| r.cpu_bytes)
            .sum()
    }

    fn owner_cpu_staging_bytes(&self, mod_id: &str) -> u64 {
        self.tickets
            .values()
            .filter(|r| {
                r.owner.mod_id.as_ref() == mod_id
                    && matches!(r.state, AssetState::Preparing | AssetState::Uploading)
            })
            .map(|r| r.cpu_bytes)
            .sum()
    }

    fn emit_terminal_event(&mut self, ticket: u64, now: Instant, state: AssetState, cpu_bytes: u64) {
        if let Some(rec) = self.tickets.get_mut(&ticket) {
            if matches!(
                rec.state,
                AssetState::Ready | AssetState::Cancelled | AssetState::Failed(_)
            ) {
                return;
            }
            rec.state = state;
            rec.cpu_bytes = cpu_bytes;
            rec.completed_at = Some(now);
            self.pending_events.push_back(PendingAssetEvent {
                owner: rec.owner.clone(),
                event: ExtensionEvent::AssetFinished {
                    owner_mod_id: rec.owner.mod_id.to_string(),
                    ticket,
                    state,
                },
            });
        }
    }
}

/// Shared Bevy resource + Wasm host bridge for `assets@0.3.1` (`C1`).
#[derive(Resource, Clone, Default)]
pub struct Phase3_1AssetsBridge {
    inner: Arc<Mutex<AssetsState>>,
}

impl Phase3_1AssetsBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, AssetsState> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Sync active memory caps from `CodeModAssetBudget` without overwriting ticket queue caps.
    pub fn sync_budget_caps(
        &self,
        cpu_staging_cap_bytes: u64,
        mod_gpu_resident_cap_bytes: u64,
        global_gpu_resident_cap_bytes: u64,
    ) {
        let mut s = self.lock();
        s.cpu_staging_cap_bytes = cpu_staging_cap_bytes.max(1024 * 1024);
        s.mod_gpu_resident_cap_bytes = mod_gpu_resident_cap_bytes.max(1024 * 1024);
        s.global_gpu_resident_cap_bytes = global_gpu_resident_cap_bytes.max(1024 * 1024);
    }

    #[cfg(test)]
    pub fn set_job_caps_for_test(&self, max_jobs_per_owner: u32, max_jobs_global: u32) {
        let mut s = self.lock();
        s.max_jobs_per_owner = max_jobs_per_owner.clamp(1, 256);
        s.max_jobs_global = max_jobs_global.clamp(1, 1024);
    }

    /// Sync live GPU resident cache stats from `CodemodAssetCache` for snapshots and F9 DevTools.
    pub fn sync_gpu_cache_stats(
        &self,
        per_mod_bytes: BTreeMap<String, u64>,
        total_gpu_resident: u64,
        total_cache_hits: u64,
    ) {
        let mut s = self.lock();
        s.per_mod_gpu_resident = per_mod_bytes;
        s.total_gpu_resident = total_gpu_resident;
        s.total_cache_hits = total_cache_hits;
    }

    /// Drain mod IDs retired since the last tick so the asset cache and prep pool can evict them.
    pub fn take_retired_mods(&self) -> Vec<String> {
        self.lock().retired_mods.drain(..).collect()
    }

    /// Scan queued jobs in FIFO order, popping and marking `Preparing` every job accepted by
    /// `accept` while keeping unaccepted jobs queued in order to avoid head-of-line blocking.
    pub fn take_queued_jobs_where<F>(&self, mut accept: F) -> Vec<AssetPrepJob>
    where
        F: FnMut(&AssetPrepJob) -> bool,
    {
        let mut s = self.lock();
        s.sweep_expired(Instant::now());
        let mut out = Vec::new();
        let mut deferred = VecDeque::with_capacity(s.queued_jobs.len());
        while let Some(ticket) = s.queued_jobs.pop_front() {
            let Some(rec) = s.tickets.get(&ticket) else {
                continue;
            };
            if rec.state != AssetState::Queued {
                continue;
            }
            let job = AssetPrepJob {
                ticket,
                mod_id: rec.owner.mod_id.to_string(),
                request: rec.request.clone(),
            };
            if accept(&job) {
                if let Some(rec_mut) = s.tickets.get_mut(&ticket) {
                    rec_mut.state = AssetState::Preparing;
                }
                out.push(job);
            } else {
                deferred.push_back(ticket);
            }
        }
        s.queued_jobs = deferred;
        out
    }

    /// Pop up to `max_jobs` newly queued jobs to run on background workers, marking them `Preparing`.
    pub fn take_queued_jobs(&self, max_jobs: usize) -> Vec<AssetPrepJob> {
        let mut remaining = max_jobs;
        self.take_queued_jobs_where(|_| {
            if remaining == 0 {
                return false;
            }
            remaining -= 1;
            true
        })
    }

    /// Check whether a ticket is still active (`Queued` or `Preparing`) before doing heavy work.
    pub fn is_ticket_active(&self, ticket: u64) -> bool {
        self.lock().tickets.get(&ticket).is_some_and(|r| {
            matches!(r.state, AssetState::Queued | AssetState::Preparing | AssetState::Uploading)
        })
    }

    /// Current CPU staging cap and active usage so worker pool checks budget before large allocations.
    pub fn staging_budget_available(&self, mod_id: &str, additional_bytes: u64) -> bool {
        let s = self.lock();
        let next_total = s.total_cpu_staging_bytes().saturating_add(additional_bytes);
        let _ = s.owner_cpu_staging_bytes(mod_id);
        next_total <= s.cpu_staging_cap_bytes
    }

    pub fn mark_uploading(&self, ticket: u64, cpu_bytes: u64) -> bool {
        let mut s = self.lock();
        if s.total_cpu_staging_bytes().saturating_add(cpu_bytes) > s.cpu_staging_cap_bytes {
            let now = Instant::now();
            let owner_mod = s.tickets.get(&ticket).map(|r| r.owner.mod_id.to_string());
            if let Some(m) = owner_mod {
                s.total_budget_denials = s.total_budget_denials.saturating_add(1);
                *s.per_mod_budget_denials.entry(m).or_insert(0) += 1;
            }
            s.emit_terminal_event(ticket, now, AssetState::Failed(FailureReason::Budget), 0);
            return false;
        }
        if let Some(rec) = s.tickets.get_mut(&ticket) {
            if rec.state == AssetState::Preparing {
                rec.state = AssetState::Uploading;
                rec.cpu_bytes = cpu_bytes;
                return true;
            }
        }
        false
    }

    pub fn mark_ready(&self, ticket: u64, cache_hit_for_mod: bool) {
        let mut s = self.lock();
        let now = Instant::now();
        if cache_hit_for_mod {
            if let Some(m) = s.tickets.get(&ticket).map(|r| r.owner.mod_id.to_string()) {
                *s.per_mod_cache_hits.entry(m).or_insert(0) += 1;
            }
        }
        s.emit_terminal_event(ticket, now, AssetState::Ready, 0);
    }

    pub fn mark_failed(&self, ticket: u64, reason: FailureReason) {
        let mut s = self.lock();
        let now = Instant::now();
        if reason == FailureReason::Budget {
            if let Some(m) = s.tickets.get(&ticket).map(|r| r.owner.mod_id.to_string()) {
                s.total_budget_denials = s.total_budget_denials.saturating_add(1);
                *s.per_mod_budget_denials.entry(m).or_insert(0) += 1;
            }
        }
        s.emit_terminal_event(ticket, now, AssetState::Failed(reason), 0);
    }

    /// Snapshot metrics for F9 DevTools.
    pub fn diagnostics_snapshot(&self) -> AssetDiagnosticsSnapshot {
        let mut s = self.lock();
        s.sweep_expired(Instant::now());
        let mut out = AssetDiagnosticsSnapshot {
            cpu_staging_bytes: s.total_cpu_staging_bytes(),
            cpu_staging_cap_bytes: s.cpu_staging_cap_bytes,
            gpu_resident_bytes: s.total_gpu_resident,
            gpu_resident_cap_bytes: s.global_gpu_resident_cap_bytes,
            cache_hits: s.total_cache_hits,
            budget_denials: s.total_budget_denials,
            ..Default::default()
        };
        for rec in s.tickets.values() {
            match rec.state {
                AssetState::Queued => {
                    out.queued_jobs += 1;
                    out.active_jobs += 1;
                }
                AssetState::Preparing => {
                    out.preparing_jobs += 1;
                    out.active_jobs += 1;
                }
                AssetState::Uploading => {
                    out.uploading_jobs += 1;
                    out.active_jobs += 1;
                }
                AssetState::Ready => {
                    out.ready_tickets += 1;
                }
                AssetState::Cancelled | AssetState::Failed(_) => {}
            }
        }
        out
    }
}

impl Phase3_1AssetsHost for Phase3_1AssetsBridge {
    fn preload(&self, owner: &OwnerScope, request: AssetRequest) -> Result<u64, String> {
        let mut s = self.lock();
        s.sweep_expired(Instant::now());
        let owner_count = s.owner_ticket_count(&owner.mod_id);
        let global_count = s.tickets.len() as u32;
        if owner_count >= s.max_jobs_per_owner || global_count >= s.max_jobs_global {
            s.total_budget_denials = s.total_budget_denials.saturating_add(1);
            *s.per_mod_budget_denials
                .entry(owner.mod_id.to_string())
                .or_insert(0) += 1;
            return Err("asset preload queue limit reached".into());
        }
        if s.total_cpu_staging_bytes() >= s.cpu_staging_cap_bytes {
            s.total_budget_denials = s.total_budget_denials.saturating_add(1);
            *s.per_mod_budget_denials
                .entry(owner.mod_id.to_string())
                .or_insert(0) += 1;
            return Err("asset CPU staging memory budget exhausted".into());
        }

        let ticket = s.next_ticket;
        s.next_ticket = s.next_ticket.wrapping_add(1).max(1);
        s.tickets.insert(
            ticket,
            AssetTicketRecord {
                owner: owner.clone(),
                request,
                state: AssetState::Queued,
                cpu_bytes: 0,
                completed_at: None,
            },
        );
        s.queued_jobs.push_back(ticket);
        Ok(ticket)
    }

    fn get_status(&self, owner: &OwnerScope, ticket: u64) -> Result<AssetState, String> {
        let mut s = self.lock();
        s.sweep_expired(Instant::now());
        let rec = s
            .tickets
            .get(&ticket)
            .ok_or_else(|| format!("unknown or expired asset ticket {ticket}"))?;
        if &rec.owner != owner {
            return Err(format!("asset ticket {ticket} belongs to another mod"));
        }
        Ok(rec.state)
    }

    fn cancel(&self, owner: &OwnerScope, ticket: u64) -> Result<bool, String> {
        let mut s = self.lock();
        let now = Instant::now();
        s.sweep_expired(now);
        let rec = s
            .tickets
            .get(&ticket)
            .ok_or_else(|| format!("unknown or expired asset ticket {ticket}"))?;
        if &rec.owner != owner {
            return Err(format!("asset ticket {ticket} belongs to another mod"));
        }
        if matches!(
            rec.state,
            AssetState::Queued | AssetState::Preparing | AssetState::Uploading
        ) {
            s.emit_terminal_event(ticket, now, AssetState::Cancelled, 0);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn release(&self, owner: &OwnerScope, ticket: u64) -> Result<(), String> {
        let mut s = self.lock();
        s.sweep_expired(Instant::now());
        let rec = s
            .tickets
            .get(&ticket)
            .ok_or_else(|| format!("unknown or expired asset ticket {ticket}"))?;
        if &rec.owner != owner {
            return Err(format!("asset ticket {ticket} belongs to another mod"));
        }
        if !matches!(
            rec.state,
            AssetState::Ready | AssetState::Cancelled | AssetState::Failed(_)
        ) {
            return Err("cannot release active asset ticket before cancellation or completion".into());
        }
        s.tickets.remove(&ticket);
        Ok(())
    }

    fn budget_snapshot(&self, owner: &OwnerScope) -> AssetBudgetSnapshot {
        let mut s = self.lock();
        s.sweep_expired(Instant::now());
        let mod_id = owner.mod_id.as_ref();
        AssetBudgetSnapshot {
            cpu_staging_bytes: s.owner_cpu_staging_bytes(mod_id),
            gpu_resident_bytes: s.per_mod_gpu_resident.get(mod_id).copied().unwrap_or(0),
            cpu_staging_cap_bytes: s.cpu_staging_cap_bytes,
            gpu_resident_cap_bytes: s.mod_gpu_resident_cap_bytes,
            pending_jobs: s
                .tickets
                .values()
                .filter(|r| {
                    r.owner.mod_id.as_ref() == mod_id
                        && matches!(
                            r.state,
                            AssetState::Queued | AssetState::Preparing | AssetState::Uploading
                        )
                })
                .count() as u32,
            pending_job_cap: s.max_jobs_per_owner,
            cache_hits: s.per_mod_cache_hits.get(mod_id).copied().unwrap_or(0),
            budget_denials: s.per_mod_budget_denials.get(mod_id).copied().unwrap_or(0),
        }
    }

    fn retire_owner(&self, owner: &OwnerScope) {
        let mut s = self.lock();
        let mod_id = owner.mod_id.as_ref();
        let mut retired = std::collections::BTreeSet::new();
        s.tickets.retain(|&t, rec| {
            if &rec.owner == owner {
                retired.insert(t);
                return false;
            }
            true
        });
        s.pending_events.retain(|ev| &ev.owner != owner);
        s.queued_jobs.retain(|tid| !retired.contains(tid));
        if s.tickets
            .values()
            .any(|rec| rec.owner.mod_id.as_ref() == mod_id)
        {
            return;
        }
        s.per_mod_gpu_resident.remove(mod_id);
        s.per_mod_cache_hits.remove(mod_id);
        s.per_mod_budget_denials.remove(mod_id);
        if !s.retired_mods.iter().any(|m| m == mod_id) {
            s.retired_mods.push_back(mod_id.to_owned());
        }
    }

    fn drain_events(&self) -> Vec<ExtensionEvent> {
        self.lock()
            .pending_events
            .drain(..)
            .map(|ev| ev.event)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};

    fn test_owner(mod_id: &str) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch(1),
            mod_id,
            InstanceGeneration(1),
            TierKind::Gameplay,
        )
    }

    #[test]
    fn reloaded_owner_cannot_take_over_upload_or_receive_stale_completion() {
        let bridge = Phase3_1AssetsBridge::new();
        let old = test_owner("a");
        let new = OwnerScope::new(
            SessionEpoch(1),
            "a",
            InstanceGeneration(2),
            TierKind::Gameplay,
        );
        let req = AssetRequest {
            path: "a.glb".into(),
            kind: AssetKind::StaticGltf,
        };
        let t = bridge.preload(&old, req.clone()).unwrap();
        bridge.take_queued_jobs(1);
        assert!(bridge.mark_uploading(t, 128));
        assert!(bridge.cancel(&new, t).is_err());
        assert!(bridge.cancel(&old, t).unwrap());
        assert_eq!(bridge.budget_snapshot(&old).cpu_staging_bytes, 0);
        bridge.mark_ready(t, false);
        assert_eq!(bridge.get_status(&old, t).unwrap(), AssetState::Cancelled);
        let fresh = bridge.preload(&new, req).unwrap();
        bridge.retire_owner(&old);
        assert_eq!(bridge.get_status(&new, fresh).unwrap(), AssetState::Queued);
        assert!(bridge.drain_events().is_empty());
    }

    #[test]
    fn ticket_lifecycle_ownership_cancel_and_budget_caps() {
        let bridge = Phase3_1AssetsBridge::new();
        bridge.sync_budget_caps(4096, 8192, 16384);
        bridge.set_job_caps_for_test(2, 4);
        let mod_a = test_owner("mod.alpha");
        let mod_b = test_owner("mod.beta");

        let t1 = bridge
            .preload(
                &mod_a,
                AssetRequest {
                    path: "assets/prop_a.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .expect("first preload");
        let t2 = bridge
            .preload(
                &mod_a,
                AssetRequest {
                    path: "assets/prop_b.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .expect("second preload");
        // Exceeds per-owner job cap (2).
        assert!(bridge
            .preload(
                &mod_a,
                AssetRequest {
                    path: "assets/prop_c.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .is_err());
        assert_eq!(bridge.budget_snapshot(&mod_a).budget_denials, 1);

        // Ownership enforced.
        assert!(bridge.get_status(&mod_b, t1).is_err());
        assert!(bridge.cancel(&mod_b, t1).is_err());

        // Cancel t2 while queued -> terminal event emitted once.
        assert!(bridge.cancel(&mod_a, t2).expect("cancel t2"));
        assert!(!bridge.cancel(&mod_a, t2).expect("cancel twice returns false"));
        assert_eq!(bridge.get_status(&mod_a, t2).unwrap(), AssetState::Cancelled);

        // Take t1, advance Preparing -> Uploading -> Ready.
        let jobs = bridge.take_queued_jobs(4);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].ticket, t1);
        assert_eq!(bridge.get_status(&mod_a, t1).unwrap(), AssetState::Preparing);
        // Active ticket cannot be released early.
        assert!(bridge.release(&mod_a, t1).is_err());

        assert!(bridge.mark_uploading(t1, 1024));
        assert_eq!(bridge.budget_snapshot(&mod_a).cpu_staging_bytes, 1024);
        bridge.mark_ready(t1, true);
        assert_eq!(bridge.get_status(&mod_a, t1).unwrap(), AssetState::Ready);
        assert_eq!(bridge.budget_snapshot(&mod_a).cpu_staging_bytes, 0);
        assert_eq!(bridge.budget_snapshot(&mod_a).cache_hits, 1);

        let events = bridge.drain_events();
        assert_eq!(events.len(), 2);
        assert!(bridge.release(&mod_a, t1).is_ok());
        assert!(bridge.release(&mod_a, t2).is_ok());

        // Retire clears mod_b state cleanly without disturbing global queue.
        let tb = bridge
            .preload(
                &mod_b,
                AssetRequest {
                    path: "assets/voice.wav".into(),
                    kind: AssetKind::PcmVoice,
                },
            )
            .unwrap();
        bridge.retire_owner(&mod_b);
        assert!(bridge.get_status(&mod_b, tb).is_err());
    }

    #[test]
    fn standard_budget_caps_preserve_preload_queue_and_separate_mod_global_gpu_caps() {
        let bridge = Phase3_1AssetsBridge::new();
        let mod_a = test_owner("mod.alpha");
        let mod_b = test_owner("mod.beta");

        bridge.sync_budget_caps(
            128 * 1024 * 1024,
            256 * 1024 * 1024,
            512 * 1024 * 1024,
        );
        // At least 2 (up to 32) queued preloads must succeed for a single mod under Standard limits.
        let mut tickets = Vec::new();
        for i in 0..4 {
            tickets.push(
                bridge
                    .preload(
                        &mod_a,
                        AssetRequest {
                            path: format!("assets/item_{i}.glb"),
                            kind: AssetKind::StaticGltf,
                        },
                    )
                    .expect("standard preload queue must hold >= 2 jobs"),
            );
        }
        let snap = bridge.budget_snapshot(&mod_a);
        assert_eq!(snap.pending_jobs, 4);
        assert_eq!(snap.pending_job_cap, MAX_PENDING_ASSET_JOBS_PER_OWNER);
        assert_eq!(snap.gpu_resident_cap_bytes, 256 * 1024 * 1024);
        assert_eq!(
            bridge.diagnostics_snapshot().gpu_resident_cap_bytes,
            512 * 1024 * 1024
        );

        // `take_queued_jobs_where` avoids head-of-line blocking when mod_a's worker cap is full.
        let tb = bridge
            .preload(
                &mod_b,
                AssetRequest {
                    path: "assets/beta.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .unwrap();
        let mut seen_mods: BTreeMap<String, usize> = BTreeMap::new();
        let dispatched = bridge.take_queued_jobs_where(|job| {
            let count = seen_mods.entry(job.mod_id.clone()).or_insert(0);
            if *count >= 1 {
                return false;
            }
            *count += 1;
            true
        });
        assert_eq!(dispatched.len(), 2);
        assert_eq!(dispatched[0].ticket, tickets[0]);
        assert_eq!(dispatched[1].ticket, tb);

        // `retire_owner` clears per-mod stats and queues eviction for the engine tick.
        bridge.sync_gpu_cache_stats(
            BTreeMap::from([("mod.alpha".into(), 65536), ("mod.beta".into(), 1024)]),
            66560,
            2,
        );
        bridge.retire_owner(&mod_a);
        assert_eq!(bridge.budget_snapshot(&mod_a).gpu_resident_bytes, 0);
        assert_eq!(bridge.budget_snapshot(&mod_a).cache_hits, 0);
        assert_eq!(bridge.budget_snapshot(&mod_a).budget_denials, 0);
        assert_eq!(bridge.take_retired_mods(), vec!["mod.alpha".to_owned()]);
    }

    #[test]
    fn cancel_release_and_same_id_reload_before_drain_drops_stale_event() {
        let bridge = Phase3_1AssetsBridge::new();
        let old = test_owner("mod.alpha");
        let new = OwnerScope::new(
            SessionEpoch(1),
            "mod.alpha",
            InstanceGeneration(2),
            TierKind::Gameplay,
        );
        let req = AssetRequest {
            path: "assets/prop.glb".into(),
            kind: AssetKind::StaticGltf,
        };

        let stale_ticket = bridge.preload(&old, req.clone()).unwrap();
        assert!(bridge.cancel(&old, stale_ticket).unwrap());
        bridge.release(&old, stale_ticket).unwrap();

        bridge.retire_owner(&old);
        let fresh_ticket = bridge.preload(&new, req).unwrap();
        assert_eq!(bridge.get_status(&new, fresh_ticket).unwrap(), AssetState::Queued);
        assert!(bridge.drain_events().is_empty());

        // Replacement owner's own completion still delivers cleanly.
        assert!(bridge.cancel(&new, fresh_ticket).unwrap());
        assert_eq!(
            bridge.drain_events(),
            vec![ExtensionEvent::AssetFinished {
                owner_mod_id: "mod.alpha".into(),
                ticket: fresh_ticket,
                state: AssetState::Cancelled,
            }]
        );
    }

    #[test]
    fn cancel_without_reload_delivers_cancelled_event_to_original_owner() {
        let bridge = Phase3_1AssetsBridge::new();
        let owner = test_owner("mod.alpha");
        let t_kept = bridge
            .preload(
                &owner,
                AssetRequest {
                    path: "assets/kept.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .unwrap();
        let t_released = bridge
            .preload(
                &owner,
                AssetRequest {
                    path: "assets/released.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .unwrap();

        assert!(bridge.cancel(&owner, t_kept).unwrap());
        assert!(bridge.cancel(&owner, t_released).unwrap());
        bridge.release(&owner, t_released).unwrap();

        assert_eq!(
            bridge.drain_events(),
            vec![
                ExtensionEvent::AssetFinished {
                    owner_mod_id: "mod.alpha".into(),
                    ticket: t_kept,
                    state: AssetState::Cancelled,
                },
                ExtensionEvent::AssetFinished {
                    owner_mod_id: "mod.alpha".into(),
                    ticket: t_released,
                    state: AssetState::Cancelled,
                },
            ]
        );
    }

    #[test]
    fn retiring_owner_leaves_unrelated_owner_queued_events_intact() {
        let bridge = Phase3_1AssetsBridge::new();
        let mod_a = test_owner("mod.alpha");
        let mod_b = test_owner("mod.beta");

        let ta = bridge
            .preload(
                &mod_a,
                AssetRequest {
                    path: "assets/a.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .unwrap();
        let tb = bridge
            .preload(
                &mod_b,
                AssetRequest {
                    path: "assets/b.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .unwrap();

        assert!(bridge.cancel(&mod_a, ta).unwrap());
        bridge.release(&mod_a, ta).unwrap();
        assert!(bridge.cancel(&mod_b, tb).unwrap());

        bridge.retire_owner(&mod_a);

        assert_eq!(
            bridge.drain_events(),
            vec![ExtensionEvent::AssetFinished {
                owner_mod_id: "mod.beta".into(),
                ticket: tb,
                state: AssetState::Cancelled,
            }]
        );
    }

    #[test]
    fn completed_and_failed_queued_events_are_purged_when_owner_retires_after_release() {
        let bridge = Phase3_1AssetsBridge::new();
        let old = test_owner("mod.alpha");
        let t_ready = bridge
            .preload(
                &old,
                AssetRequest {
                    path: "assets/ready.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .unwrap();
        let t_failed = bridge
            .preload(
                &old,
                AssetRequest {
                    path: "assets/failed.glb".into(),
                    kind: AssetKind::StaticGltf,
                },
            )
            .unwrap();

        let jobs = bridge.take_queued_jobs(2);
        assert_eq!(jobs.len(), 2);
        bridge.mark_ready(t_ready, false);
        bridge.mark_failed(t_failed, FailureReason::InvalidAsset);

        bridge.release(&old, t_ready).unwrap();
        bridge.release(&old, t_failed).unwrap();
        bridge.retire_owner(&old);

        assert!(bridge.drain_events().is_empty());
    }
}
