//! Bounded background asset preparation pool and time-sliced GPU upload queue
//! (`A3` shell pre-prep + `C1` `assets@0.3.1` + `world-builder-ext@0.3.1`).
//!
//! Reads mod files off-thread via [`Phase2aBridge::read_mod_asset`], parses and
//! validates `.glb`/`.gltf` assets (including PBR textures and full mip chains),
//! pre-extracts Zero-ESP shell trimesh colliders before player travel commits,
//! validates/decodes audio/lip assets, and uploads GPU resources on the main
//! thread. One indivisible upload may exceed an otherwise empty frame’s pacing target.

use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::prelude::*;
use nvf_play::codemod_p2a::{decode_asset_bytes, Phase2aBridge, MAX_MOD_ASSET_BYTES};
use nvf_play::codemod_p3_1_assets::{
    AssetKind, AssetPrepJob, ExtensionEvent, FailureReason, Phase3_1AssetsBridge,
    Phase3_1AssetsHost,
};
use nvf_play::codemod_p3b::{
    Phase3bBridge, PreparedShellCollision, WorldShellPrepBackend,
};
use nvf_play::codemods::host_api::phase3b::Phase3bHost;
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use nvf_play::PlaySet;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

use crate::codemod_gltf::{
    insert_parsed_into_cache, parse_gltf_bytes_with_budget,
    CodeModAssetBudget, ParsedGltfAsset,
};
use crate::codemod_gltf_pbr::{AssetCacheKey, CodemodAssetCache, CodemodPbrMaterial};
use crate::codemod_world_builder::extract_collision_trimesh_from_asset;

enum ShellPrepStatus {
    Preparing,
    Ready {
        collision: PreparedShellCollision,
        parsed: Option<ParsedGltfAsset>,
        legacy_profile: bool,
    },
    Failed(String, CodeModAssetBudget),
}

enum CompletedPayload {
    Gltf {
        parsed: ParsedGltfAsset,
        legacy_profile: bool,
        est_bytes: usize,
    },
    BytesOnly,
}

struct CompletedAssetJob {
    ticket: u64,
    mod_id: String,
    path: String,
    result: Result<CompletedPayload, FailureReason>,
}

#[derive(Default)]
struct PrepPoolInner {
    shells: BTreeMap<(String, String), ShellPrepStatus>,
    completed: VecDeque<CompletedAssetJob>,
    active_workers_global: usize,
    active_workers_by_mod: BTreeMap<String, usize>,
}

/// Thread-safe background preparation backend shared between Bevy systems and `Phase3bBridge`.
#[derive(Resource, Clone, Default)]
pub struct CodemodAssetPrepPool {
    inner: Arc<(Mutex<PrepPoolInner>, Condvar)>,
}

impl CodemodAssetPrepPool {
    #[allow(dead_code)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn backend(&self, p2a: Phase2aBridge, limits: CodeModAssetBudget) -> Arc<dyn WorldShellPrepBackend> {
        Arc::new(ShellPrepAdapter {
            limits,
            pool: self.clone(),
            p2a,
        })
    }

    /// Take the pre-parsed `ParsedGltfAsset` for a ready Zero-ESP shell only when its import
    /// profile matches `expected_legacy` so visual spawning matches active glTF budget settings.
    pub fn take_ready_shell_parsed(
        &self,
        mod_id: &str,
        shell_asset: &str,
        expected_legacy: bool,
    ) -> Option<ParsedGltfAsset> {
        let mut guard = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
        let key = (mod_id.to_owned(), shell_asset.to_owned());
        if let Some(ShellPrepStatus::Ready {
            parsed,
            legacy_profile,
            ..
        }) = guard.shells.get_mut(&key)
        {
            if *legacy_profile == expected_legacy {
                return parsed.take();
            }
            // Drop stale profile's pre-parsed payload cleanly.
            *parsed = None;
        }
        None
    }

    /// Purge all cached shell preparation entries and pending uploads owned by a retired mod.
    pub fn evict_mod(&self, mod_id: &str) {
        let mut guard = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.shells.retain(|(m, _), _| m != mod_id);
        guard.completed.retain(|job| job.mod_id != mod_id);
        self.inner.1.notify_all();
    }

    fn classify_failure(err: &str) -> FailureReason {
        let low = err.to_ascii_lowercase();
        if low.contains("budget") || low.contains("exceeds") || low.contains("memory") {
            FailureReason::Budget
        } else if low.contains("unsupported") || low.contains("extension") {
            FailureReason::UnsupportedFormat
        } else {
            FailureReason::InvalidAsset
        }
    }

    fn prepare_gltf_sync(
        p2a: &Phase2aBridge,
        mod_id: &str,
        asset_path: &str,
        limits: &CodeModAssetBudget,
    ) -> Result<ParsedGltfAsset, String> {
        let bytes =
            p2a.read_mod_asset(mod_id, asset_path, &[".glb", ".gltf"], limits.max_file_bytes)?;
        let parent_dir = asset_path.rsplit_once('/').map_or("assets", |(dir, _)| dir);
        let is_glb = asset_path.to_ascii_lowercase().ends_with(".glb");
        parse_gltf_bytes_with_budget(bytes.as_slice(), is_glb, parent_dir, None, limits, &|rel, exts| {
            p2a.read_mod_asset(mod_id, rel, exts, limits.max_file_bytes)
        })
    }

    fn spawn_shell_worker(&self, p2a: Phase2aBridge, mod_id: String, shell_asset: String, limits: CodeModAssetBudget) {
        let pair = Arc::clone(&self.inner);
        {
            let mut guard = pair.0.lock().unwrap_or_else(|e| e.into_inner());
            let mod_active = guard.active_workers_by_mod.get(&mod_id).copied().unwrap_or(0);
            if guard.active_workers_global >= limits.max_global_prep_workers
                || mod_active >= limits.max_mod_prep_workers
            {
                // Leave un-prepared so next staging tick can retry cleanly within worker caps.
                guard.shells.remove(&(mod_id, shell_asset));
                return;
            }
            guard.active_workers_global += 1;
            *guard
                .active_workers_by_mod
                .entry(mod_id.clone())
                .or_insert(0) += 1;
        }
        let mod_id_spawn = mod_id.clone();
        let shell_spawn = shell_asset.clone();
        if let Err(spawn_err) = std::thread::Builder::new()
            .name(format!("nvf-shell-prep-{}", mod_id_spawn))
            .spawn(move || {
                let res =
                    Self::prepare_gltf_sync(&p2a, &mod_id_spawn, &shell_spawn, &limits);
                let mut guard = pair.0.lock().unwrap_or_else(|e| e.into_inner());
                guard.active_workers_global = guard.active_workers_global.saturating_sub(1);
                if let Some(cnt) = guard.active_workers_by_mod.get_mut(&mod_id_spawn) {
                    *cnt = cnt.saturating_sub(1);
                    if *cnt == 0 {
                        guard.active_workers_by_mod.remove(&mod_id_spawn);
                    }
                }
                match res {
                    Ok(parsed) => {
                        let (verts, indices) = extract_collision_trimesh_from_asset(&parsed);
                        guard.shells.insert(
                            (mod_id_spawn, shell_spawn),
                            ShellPrepStatus::Ready {
                                collision: PreparedShellCollision {
                                    verts: Arc::new(verts),
                                    indices: Arc::new(indices),
                                },
                                parsed: Some(parsed),
                                legacy_profile: limits.legacy_gltf_import,
                            },
                        );
                    }
                    Err(err) => {
                        guard
                            .shells
                            .insert((mod_id_spawn, shell_spawn), ShellPrepStatus::Failed(err, limits));
                    }
                }
                pair.1.notify_all();
            })
        {
            warn!("world-builder: failed to spawn shell prep worker for {mod_id}/{shell_asset}: {spawn_err}");
            let mut guard = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
            guard.active_workers_global = guard.active_workers_global.saturating_sub(1);
            if let Some(cnt) = guard.active_workers_by_mod.get_mut(&mod_id) {
                *cnt = cnt.saturating_sub(1);
                if *cnt == 0 {
                    guard.active_workers_by_mod.remove(&mod_id);
                }
            }
            guard.shells.insert(
                (mod_id, shell_asset),
                ShellPrepStatus::Failed(format!("failed to spawn shell prep worker: {spawn_err}"), limits),
            );
            self.inner.1.notify_all();
        }
    }

    fn spawn_asset_job(
        &self,
        p2a: Phase2aBridge,
        assets_bridge: Phase3_1AssetsBridge,
        job: AssetPrepJob,
        limits: CodeModAssetBudget,
    ) {
        let pair = Arc::clone(&self.inner);
        let mod_id_outer = job.mod_id.clone();
        let ticket_outer = job.ticket;
        {
            let mut guard = pair.0.lock().unwrap_or_else(|e| e.into_inner());
            guard.active_workers_global += 1;
            *guard
                .active_workers_by_mod
                .entry(job.mod_id.clone())
                .or_insert(0) += 1;
        }
        let bridge_for_spawn = assets_bridge.clone();
        if let Err(spawn_err) = std::thread::Builder::new()
            .name(format!("nvf-asset-prep-{}", ticket_outer))
            .spawn(move || {
                let payload_res: Result<CompletedPayload, FailureReason> =
                    if !bridge_for_spawn.is_ticket_active(job.ticket) {
                        Err(FailureReason::Retired)
                    } else {
                        match job.request.kind {
                            AssetKind::StaticGltf | AssetKind::SkinnedGltf => {
                                match Self::prepare_gltf_sync(
                                    &p2a,
                                    &job.mod_id,
                                    &job.request.path,
                                    &limits,
                                ) {
                                    Ok(parsed) => {
                                        let est = parsed.upload_bytes();
                                        if bridge_for_spawn.mark_uploading(job.ticket, est as u64)
                                        {
                                            Ok(CompletedPayload::Gltf {
                                                parsed,
                                                legacy_profile: limits.legacy_gltf_import,
                                                est_bytes: est,
                                            })
                                        } else {
                                            Err(FailureReason::Budget)
                                        }
                                    }
                                    Err(err) => Err(Self::classify_failure(&err)),
                                }
                            }
                            AssetKind::PcmVoice => {
                                match p2a.read_mod_asset(
                                    &job.mod_id,
                                    &job.request.path,
                                    &[".wav", ".ogg"],
                                    MAX_MOD_ASSET_BYTES.min(limits.max_file_bytes),
                                ) {
                                    Ok(bytes) => {
                                        let est = bytes.len().max(1024);
                                        if decode_asset_bytes(&job.request.path, bytes).is_ok() {
                                            if bridge_for_spawn
                                                .mark_uploading(job.ticket, est as u64)
                                            {
                                                Ok(CompletedPayload::BytesOnly)
                                            } else {
                                                Err(FailureReason::Budget)
                                            }
                                        } else {
                                            Err(FailureReason::UnsupportedFormat)
                                        }
                                    }
                                    Err(err) => Err(Self::classify_failure(&err)),
                                }
                            }
                            AssetKind::Lip => {
                                match p2a.read_mod_asset(
                                    &job.mod_id,
                                    &job.request.path,
                                    &[".lip"],
                                    MAX_MOD_ASSET_BYTES.min(limits.max_file_bytes),
                                ) {
                                    Ok(bytes) => {
                                        let est = bytes.len().max(256);
                                        if bridge_for_spawn
                                            .mark_uploading(job.ticket, est as u64)
                                        {
                                            Ok(CompletedPayload::BytesOnly)
                                        } else {
                                            Err(FailureReason::Budget)
                                        }
                                    }
                                    Err(err) => Err(Self::classify_failure(&err)),
                                }
                            }
                        }
                    };

                let mut guard = pair.0.lock().unwrap_or_else(|e| e.into_inner());
                guard.active_workers_global = guard.active_workers_global.saturating_sub(1);
                if let Some(cnt) = guard.active_workers_by_mod.get_mut(&job.mod_id) {
                    *cnt = cnt.saturating_sub(1);
                    if *cnt == 0 {
                        guard.active_workers_by_mod.remove(&job.mod_id);
                    }
                }
                guard.completed.push_back(CompletedAssetJob {
                    ticket: job.ticket,
                    mod_id: job.mod_id,
                    path: job.request.path,
                    result: payload_res,
                });
            })
        {
            warn!("assets: failed to spawn prep worker for ticket {ticket_outer}: {spawn_err}");
            let mut guard = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
            guard.active_workers_global = guard.active_workers_global.saturating_sub(1);
            if let Some(cnt) = guard.active_workers_by_mod.get_mut(&mod_id_outer) {
                *cnt = cnt.saturating_sub(1);
                if *cnt == 0 {
                    guard.active_workers_by_mod.remove(&mod_id_outer);
                }
            }
            assets_bridge.mark_failed(ticket_outer, FailureReason::Internal);
        }
    }
}

struct ShellPrepAdapter {
    limits: CodeModAssetBudget,
    pool: CodemodAssetPrepPool,
    p2a: Phase2aBridge,
}

impl WorldShellPrepBackend for ShellPrepAdapter {
    fn prepare_shell(
        &self,
        mod_id: &str,
        shell_asset: &str,
        blocking: bool,
    ) -> Result<Option<PreparedShellCollision>, String> {
        let key = (mod_id.to_owned(), shell_asset.to_owned());
        let mut guard = self.pool.inner.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match guard.shells.get(&key) {
                Some(ShellPrepStatus::Ready { collision, .. }) => {
                    return Ok(Some(collision.clone()));
                }
                Some(ShellPrepStatus::Failed(err, attempted)) => {
                    // A worker may finish after the player changed the import limits.
                    if *attempted == self.limits {
                        return Err(err.clone());
                    }
                    guard.shells.remove(&key);
                }
                Some(ShellPrepStatus::Preparing) => {
                    if !blocking {
                        return Ok(None);
                    }
                    guard = self
                        .pool
                        .inner
                        .1
                        .wait(guard)
                        .unwrap_or_else(|e| e.into_inner());
                }
                None => {
                    if !blocking {
                        guard.shells.insert(key.clone(), ShellPrepStatus::Preparing);
                        drop(guard);
                        self.pool.spawn_shell_worker(
                            self.p2a.clone(),
                            mod_id.to_owned(),
                            shell_asset.to_owned(),
                            self.limits,
                        );
                        return Ok(None);
                    }
                    // Synchronous fallback when direct Travel reaches `phys::travel` without pre-staging.
                    let limits = self.limits;
                    drop(guard);
                    match CodemodAssetPrepPool::prepare_gltf_sync(
                        &self.p2a,
                        mod_id,
                        shell_asset,
                        &limits,
                    ) {
                        Ok(parsed) => {
                            let (verts, indices) = extract_collision_trimesh_from_asset(&parsed);
                            let coll = PreparedShellCollision {
                                verts: Arc::new(verts),
                                indices: Arc::new(indices),
                            };
                            let mut g = self.pool.inner.0.lock().unwrap_or_else(|e| e.into_inner());
                            g.shells.insert(
                                key,
                                ShellPrepStatus::Ready {
                                    collision: coll.clone(),
                                    parsed: Some(parsed),
                                    legacy_profile: limits.legacy_gltf_import,
                                },
                            );
                            return Ok(Some(coll));
                        }
                        Err(err) => {
                            let mut g = self.pool.inner.0.lock().unwrap_or_else(|e| e.into_inner());
                            g.shells.insert(key, ShellPrepStatus::Failed(err.clone(), limits));
                            return Err(err);
                        }
                    }
                }
            }
        }
    }
}

/// Bevy plugin running background asset preparation (`C1`) and time-sliced GPU uploads.
pub struct CodemodAssetPrepPlugin;

impl Plugin for CodemodAssetPrepPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CodemodAssetPrepPool>().add_systems(
            Update,
            drive_asset_prep_pool
                .after(crate::codemod_devtools::CodemodHotReloadEvictSet)
                .after(PlaySet::Scripts)
                .before(crate::codemod_world_builder::WorldBuilderSystems),
        );
    }
}

type GpuUploadRes<'w> = (
    Option<ResMut<'w, Assets<Mesh>>>,
    Option<ResMut<'w, Assets<StandardMaterial>>>,
    Option<ResMut<'w, Assets<CodemodPbrMaterial>>>,
    Option<ResMut<'w, Assets<Image>>>,
    Option<ResMut<'w, Assets<SkinnedMeshInverseBindposes>>>,
);

#[allow(clippy::too_many_arguments)]
fn drive_asset_prep_pool(
    pool: Res<CodemodAssetPrepPool>,
    p2a: Option<Res<Phase2aBridge>>,
    assets_bridge: Option<Res<Phase3_1AssetsBridge>>,
    p3b: Option<Res<Phase3bBridge>>,
    budget_res: Option<Res<crate::codemod_gltf::budget::AssetBudget>>,
    mut asset_cache: Option<ResMut<CodemodAssetCache>>,
    mut gpu_res: GpuUploadRes,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: Option<ResMut<SimState>>,
    mut backend_wired: Local<bool>,
) {
    let limits = budget_res
        .as_deref()
        .map(|s| s.effective())
        .unwrap_or_default();

    if !*backend_wired || budget_res.as_ref().is_some_and(|s| s.is_changed()) {
        if let (Some(p2a), Some(p3b)) = (p2a.as_deref(), p3b.as_deref()) {
            p3b.set_shell_prep_backend(pool.backend(p2a.clone(), limits));
            *backend_wired = true;
        }
    }

    if let Some(ref bridge) = assets_bridge {
        // 0. Evict asset cache and shell prep entries belonging to any unloaded/retired mods.
        for mod_id in bridge.take_retired_mods() {
            if let Some(ref mut cache) = asset_cache {
                cache.evict_mod(&mod_id);
            }
            pool.evict_mod(&mod_id);
        }

        bridge.sync_budget_caps(
            limits.max_cpu_staging_bytes as u64,
            limits.max_mod_gpu_resident_bytes as u64,
            limits.max_global_gpu_resident_bytes as u64,
        );

        // 1. Dispatch newly queued `assets.preload` jobs up to per-mod & global worker caps.
        if let Some(ref p2a) = p2a {
            let (mut active_global, mut active_by_mod) = {
                let g = pool.inner.0.lock().unwrap_or_else(|e| e.into_inner());
                (g.active_workers_global, g.active_workers_by_mod.clone())
            };
            let mut cache_hit_tickets = Vec::new();
            let jobs = bridge.take_queued_jobs_where(|job| {
                if matches!(job.request.kind, AssetKind::StaticGltf | AssetKind::SkinnedGltf) {
                    if let Some(ref mut cache) = asset_cache {
                        let key = AssetCacheKey {
                            mod_id: job.mod_id.clone(),
                            asset_path: job.request.path.clone(),
                            legacy_profile: limits.legacy_gltf_import,
                        };
                        if cache.get_hit(&key).is_some() {
                            cache_hit_tickets.push(job.ticket);
                            return true;
                        }
                    }
                }
                let mod_active = active_by_mod.get(&job.mod_id).copied().unwrap_or(0);
                if active_global >= limits.max_global_prep_workers
                    || mod_active >= limits.max_mod_prep_workers
                {
                    return false;
                }
                active_global += 1;
                *active_by_mod.entry(job.mod_id.clone()).or_insert(0) += 1;
                true
            });
            for ticket in &cache_hit_tickets {
                bridge.mark_ready(*ticket, true);
            }
            for job in jobs {
                if cache_hit_tickets.contains(&job.ticket) {
                    continue;
                }
                pool.spawn_asset_job((*p2a).clone(), (*bridge).clone(), job, limits);
            }
        }

        // Pace batches, not individual assets. Admission enforces the hard residency limits.
        let mut uploaded_this_frame: usize = 0;
        loop {
            let next_job = {
                let mut g = pool.inner.0.lock().unwrap_or_else(|e| e.into_inner());
                if uploaded_this_frame > 0 {
                    if let Some(front) = g.completed.front() {
                        if let Ok(CompletedPayload::Gltf { est_bytes, .. }) = &front.result {
                            if uploaded_this_frame.saturating_add(*est_bytes)
                                > limits.max_upload_bytes_per_frame
                            {
                                break;
                            }
                        }
                    }
                }
                g.completed.pop_front()
            };
            let Some(done) = next_job else {
                break;
            };
            if !bridge.is_ticket_active(done.ticket) {
                continue;
            }
            match done.result {
                Ok(CompletedPayload::Gltf {
                    parsed,
                    legacy_profile,
                    est_bytes,
                }) => {
                    if let (
                        Some(ref mut cache),
                        Some(ref mut meshes),
                        Some(ref mut materials),
                        Some(ref mut pbr_mats),
                        Some(ref mut images),
                        Some(ref mut ibps),
                    ) = (
                        asset_cache.as_deref_mut(),
                        gpu_res.0.as_deref_mut(),
                        gpu_res.1.as_deref_mut(),
                        gpu_res.2.as_deref_mut(),
                        gpu_res.3.as_deref_mut(),
                        gpu_res.4.as_deref_mut(),
                    ) {
                        let key = AssetCacheKey { mod_id: done.mod_id, asset_path: done.path, legacy_profile };
                        if cache.get_hit(&key).is_some() {
                            bridge.mark_ready(done.ticket, true);
                            continue;
                        }
                        if let Err(reason) = insert_parsed_into_cache(
                            cache, key, est_bytes, parsed, meshes, materials, pbr_mats, images, ibps,
                        ) {
                            warn!("assets: {reason}");
                            bridge.mark_failed(done.ticket, FailureReason::Budget);
                            continue;
                        }
                        uploaded_this_frame = uploaded_this_frame.saturating_add(est_bytes);
                    } else {
                        bridge.mark_failed(done.ticket, FailureReason::Internal);
                        continue;
                    }
                    bridge.mark_ready(done.ticket, false);
                }
                Ok(CompletedPayload::BytesOnly) => {
                    bridge.mark_ready(done.ticket, false);
                }
                Err(reason) => {
                    bridge.mark_failed(done.ticket, reason);
                }
            }
        }

        // 3. Sync live GPU cache residency & hit metrics back to `Phase3_1AssetsBridge`.
        if let Some(ref cache) = asset_cache {
            let per_mod = cache
                .mod_resident_bytes
                .iter()
                .map(|(k, &v)| (k.clone(), v as u64))
                .collect();
            bridge.sync_gpu_cache_stats(
                per_mod,
                cache.total_resident_bytes as u64,
                cache.cache_hits,
            );
        }

        // 4. Drain `0.3.1` extension events (`AssetFinished` + `TravelFinished`) into `on-event-v031`.
        let mut events: Vec<ExtensionEvent> = bridge.drain_events();
        if let Some(ref p3b) = p3b {
            events.extend(p3b.drain_v031_events());
        }
        if !events.is_empty() {
            if let (Some(script), Some(sim)) = (script.as_deref_mut(), sim.as_deref_mut()) {
                if let Some(rt) = script.rt.as_mut() {
                    for ev in events {
                        nvf_play::codemods::dispatch_event_v031(rt, sim, ev);
                    }
                }
            }
        }
    } else if let Some(ref p3b) = p3b {
        let events = p3b.drain_v031_events();
        if !events.is_empty() {
            if let (Some(script), Some(sim)) = (script.as_deref_mut(), sim.as_deref_mut()) {
                if let Some(rt) = script.rt.as_mut() {
                    for ev in events {
                        nvf_play::codemods::dispatch_event_v031(rt, sim, ev);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_preload_uses_an_empty_frame_and_defers_the_next_upload() {
        use nvf_play::codemod_p3_1_assets::{AssetRequest, AssetState};
        use nvf_play::codemods::host_api::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};

        let owner = OwnerScope::new(SessionEpoch(1), "scene", InstanceGeneration(1), TierKind::Gameplay);
        let bridge = Phase3_1AssetsBridge::new();
        let pool = CodemodAssetPrepPool::default();
        let slice = CodeModAssetBudget::standard().max_upload_bytes_per_frame;
        // Inject worker estimates at the handoff rather than allocating large test textures.
        let queue = |path: &str, est_bytes: usize| {
            let ticket = bridge.preload(&owner, AssetRequest {
                kind: AssetKind::StaticGltf, path: path.into(),
            }).unwrap();
            assert_eq!(bridge.take_queued_jobs(1)[0].ticket, ticket);
            assert!(bridge.mark_uploading(ticket, est_bytes as u64));
            pool.inner.0.lock().unwrap().completed.push_back(CompletedAssetJob {
                ticket, mod_id: owner.mod_id.to_string(), path: path.into(),
                result: Ok(CompletedPayload::Gltf {
                    parsed: ParsedGltfAsset {
                        roots: Vec::new(), images: BTreeMap::new(), skins: Vec::new(), animations: Vec::new(),
                        total_vertices: 0, total_indices: 0, total_primitives: 0,
                    },
                    legacy_profile: false, est_bytes,
                }),
            });
            ticket
        };
        let small = queue("assets/first.glb", 1);
        let large = queue("assets/large.glb", slice + 1);
        let last = queue("assets/last.glb", 1);
        let mut app = App::new();
        app.insert_resource(pool)
            .insert_resource(bridge.clone())
            .init_resource::<CodemodAssetCache>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<CodemodPbrMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
            .add_systems(Update, drive_asset_prep_pool);
        let status = |id| bridge.get_status(&owner, id).unwrap();
        app.update();
        assert_eq!(status(small), AssetState::Ready);
        assert_eq!(status(large), AssetState::Uploading);
        app.update();
        assert_eq!(status(large), AssetState::Ready);
        assert_eq!(status(last), AssetState::Uploading);
        assert_eq!(app.world().resource::<CodemodAssetCache>().total_resident_bytes, slice + 2);
        app.update();
        assert_eq!(status(last), AssetState::Ready);
    }

    #[test]
    fn failed_shell_is_retried_only_after_limits_change() {
        let pool = CodemodAssetPrepPool::default();
        let small = CodeModAssetBudget::standard();
        let old = pool.backend(Phase2aBridge::default(), small);
        let new = pool.backend(Phase2aBridge::default(), CodeModAssetBudget::high());
        let key = ("mod".to_owned(), "assets/shell.glb".to_owned());
        // Simulate an old worker publishing its failure after the adapter changed.
        pool.inner.0.lock().unwrap().shells.insert(key.clone(), ShellPrepStatus::Failed("old cap".into(), small));
        assert!(matches!(old.prepare_shell(&key.0, &key.1, true), Err(e) if e == "old cap"));
        // No package is installed: a fresh read must replace the cached budget error.
        assert!(matches!(new.prepare_shell(&key.0, &key.1, true), Err(e) if e != "old cap"));
        assert!(matches!(pool.inner.0.lock().unwrap().shells.get(&key),
            Some(ShellPrepStatus::Failed(_, limits)) if *limits == CodeModAssetBudget::high()));
    }

    #[test]
    fn hot_reload_asset_plugin_schedule_builds_with_and_without_devtools() {
        use crate::codemod_devtools::CodemodDevToolsConfig;
        use bevy::ecs::schedule::Schedules;
        use nvf_play::sfx::SfxSet;

        for dev_mode in [false, true] {
            let mut app = App::new();
            app.configure_sets(Update, (PlaySet::Scripts, PlaySet::Ui, PlaySet::Sync, SfxSet).chain())
                .add_plugins((
                    crate::register_codemod_asset_consumers,
                    crate::codemod_world_builder::WorldBuilderPlugin,
                    CodemodAssetPrepPlugin,
                ))
                .add_systems(Update, crate::imagespace::update_grade.before(SfxSet));
            crate::register_codemod_devtools(&mut app, CodemodDevToolsConfig { dev_mode, ..default() });
            let mut update = app.world_mut().resource_mut::<Schedules>().remove(Update).unwrap();
            update
                .initialize(app.world_mut())
                .expect("asset Update schedule builds");
            if dev_mode {
                let names: Vec<_> = update.systems().unwrap().map(|(_, s)| s.name().to_string()).collect();
                let at = |name: &str| {
                    names
                        .iter()
                        .position(|n| n.ends_with(name))
                        .unwrap_or_else(|| panic!("missing {name}: {names:?}"))
                };
                let eviction = at("evict_reloaded_assets");
                assert!(at("poll_hot_reload_and_actions_system") < eviction);
                for consumer in [
                    "drive_vfx",
                    "drive_codemod_content",
                    "drive_codemod_projectiles",
                    "drive_vehicles",
                    "drive_asset_prep_pool",
                    "sync_world_builder_visuals",
                ] {
                    assert!(eviction < at(consumer), "{consumer} ran before eviction");
                }
            }
        }
    }

    #[test]
    fn hot_reload_ui_evicts_handles_and_shells_before_same_frame_consumer() {
        use crate::codemod_devtools::{evict_reloaded_assets, CodemodHotReloadEvictSet};
        use crate::codemod_gltf_pbr::CachedGltfEntry;
        use nvf_play::codemod_p3g::Phase3gBridge;

        let mut app = App::new();
        let bridge = Phase3gBridge::default();
        bridge.set_dev_mode(true);
        let pool = CodemodAssetPrepPool::default();
        let mut cache = CodemodAssetCache::default();
        for owner in ["reload", "keep"] {
            let key = AssetCacheKey {
                mod_id: owner.into(),
                asset_path: "shell.glb".into(),
                legacy_profile: false,
            };
            cache
                .admit(key, 1, |k| CachedGltfEntry {
                    key: k.clone(),
                    roots: vec![],
                    images: BTreeMap::new(),
                    skins: vec![],
                    animations: vec![],
                    inverse_bindposes: vec![],
                    gpu_bytes: 1,
                    last_used_seq: 0,
                })
                .unwrap();
            pool.inner.0.lock().unwrap().shells.insert(
                (owner.into(), "shell.glb".into()),
                ShellPrepStatus::Ready {
                    collision: PreparedShellCollision {
                        verts: Arc::new(vec![]),
                        indices: Arc::new(vec![]),
                    },
                    parsed: None,
                    legacy_profile: false,
                },
            );
        }
        #[derive(Resource, Default)]
        struct Checked(bool);
        let consume = |cache: Res<CodemodAssetCache>, pool: Res<CodemodAssetPrepPool>, mut checked: ResMut<Checked>| {
            assert_eq!(cache.entries.len(), 1);
            assert_eq!(cache.entries.keys().next().unwrap().mod_id, "keep");
            let guard = pool.inner.0.lock().unwrap();
            assert_eq!(guard.shells.len(), 1);
            assert!(guard.shells.contains_key(&("keep".into(), "shell.glb".into())));
            checked.0 = true;
        };
        app.insert_resource(cache)
            .insert_resource(pool)
            .insert_resource(bridge)
            .init_resource::<Checked>()
            .add_systems(Update, consume.after(CodemodHotReloadEvictSet))
            .add_systems(
                Update,
                evict_reloaded_assets
                    .in_set(CodemodHotReloadEvictSet)
                    .after(PlaySet::Ui),
            )
            .add_systems(
                Update,
                (|b: Res<Phase3gBridge>| b.note_reload("reload")).in_set(PlaySet::Ui),
            );
        app.update();
        assert!(app.world().resource::<Checked>().0);
    }

    #[test]
    fn prep_pool_evict_mod_purges_only_retired_mod_shells_and_completed_jobs() {
        let pool = CodemodAssetPrepPool::default();
        let empty_coll = PreparedShellCollision {
            verts: Arc::new(Vec::new()),
            indices: Arc::new(Vec::new()),
        };
        {
            let mut g = pool.inner.0.lock().unwrap();
            g.shells.insert(
                ("mod.alpha".into(), "assets/a.glb".into()),
                ShellPrepStatus::Ready {
                    collision: empty_coll.clone(),
                    parsed: None,
                    legacy_profile: false,
                },
            );
            g.shells.insert(
                ("mod.beta".into(), "assets/b.glb".into()),
                ShellPrepStatus::Ready {
                    collision: empty_coll,
                    parsed: None,
                    legacy_profile: false,
                },
            );
            g.completed.push_back(CompletedAssetJob {
                ticket: 1,
                mod_id: "mod.alpha".into(),
                path: "assets/a.glb".into(),
                result: Ok(CompletedPayload::BytesOnly),
            });
            g.completed.push_back(CompletedAssetJob {
                ticket: 2,
                mod_id: "mod.beta".into(),
                path: "assets/b.glb".into(),
                result: Ok(CompletedPayload::BytesOnly),
            });
        }

        pool.evict_mod("mod.alpha");

        let g = pool.inner.0.lock().unwrap();
        assert!(!g
            .shells
            .contains_key(&("mod.alpha".into(), "assets/a.glb".into())));
        assert!(g
            .shells
            .contains_key(&("mod.beta".into(), "assets/b.glb".into())));
        assert_eq!(g.completed.len(), 1);
        assert_eq!(g.completed[0].mod_id, "mod.beta");
    }
}
