//! Data models, 0.1 ms frame-time histogram, subsystem classifier, and plain-text report
//! formatters for the standalone Performance Probe (`deep_probe`).

use std::collections::HashMap;
use std::fmt::Write as _;

/// 0.1 ms histogram resolution up to 1,000.0 ms (+1 overflow bin).
pub const FRAME_BINS: usize = 10_000;
pub const FRAME_BIN_MS: f64 = 0.1;

/// Exact fixed-memory 0.1 ms histogram mirroring Vegas Shaders' DeepProbe statistics.
#[derive(Clone, Debug)]
pub struct FrameHistogram {
    bins: Vec<u32>,
    overflow: u32,
    count: u64,
    sum_ms: f64,
    min_ms: f64,
    max_ms: f64,
}

impl Default for FrameHistogram {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameHistogram {
    pub fn new() -> Self {
        Self {
            bins: vec![0u32; FRAME_BINS],
            overflow: 0,
            count: 0,
            sum_ms: 0.0,
            min_ms: f64::INFINITY,
            max_ms: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.bins.fill(0);
        self.overflow = 0;
        self.count = 0;
        self.sum_ms = 0.0;
        self.min_ms = f64::INFINITY;
        self.max_ms = 0.0;
    }

    pub fn push(&mut self, ms: f64) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        self.count += 1;
        self.sum_ms += ms;
        if ms < self.min_ms {
            self.min_ms = ms;
        }
        if ms > self.max_ms {
            self.max_ms = ms;
        }
        let idx = (ms / FRAME_BIN_MS).floor() as usize;
        if idx < FRAME_BINS {
            self.bins[idx] = self.bins[idx].saturating_add(1);
        } else {
            self.overflow = self.overflow.saturating_add(1);
        }
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn avg_ms(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.sum_ms / self.count as f64
        }
    }

    pub fn max_ms(&self) -> f64 {
        if self.count == 0 { 0.0 } else { self.max_ms }
    }

    /// Quantile in `[0.0, 1.0]` (e.g. `0.50`, `0.95`, `0.99`).
    pub fn percentile(&self, q: f64) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        let target = ((self.count as f64) * q.clamp(0.0, 1.0)).ceil().max(1.0) as u64;
        let mut acc = 0u64;
        for (i, &c) in self.bins.iter().enumerate() {
            if c == 0 {
                continue;
            }
            acc += c as u64;
            if acc >= target {
                return ((i as f64) + 0.5) * FRAME_BIN_MS;
            }
        }
        self.max_ms
    }

    /// Mean of the slowest `worst_frac` of frames (e.g. `0.01` = 1% low ms, `0.001` = 0.1% low ms).
    pub fn worst_mean(&self, worst_frac: f64) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        let mut need = ((self.count as f64) * worst_frac.clamp(0.0001, 1.0)).ceil().max(1.0) as u64;
        let mut sum = 0.0;
        let mut taken = 0u64;
        if self.overflow > 0 {
            let take = (self.overflow as u64).min(need);
            sum += take as f64 * self.max_ms.max(FRAME_BINS as f64 * FRAME_BIN_MS);
            taken += take;
            need -= take;
        }
        for (i, &c) in self.bins.iter().enumerate().rev() {
            if need == 0 {
                break;
            }
            if c == 0 {
                continue;
            }
            let take = (c as u64).min(need);
            sum += take as f64 * (((i as f64) + 0.5) * FRAME_BIN_MS);
            taken += take;
            need -= take;
        }
        if taken == 0 { 0.0 } else { sum / taken as f64 }
    }
}

/// Bounded per-pass sample accumulator for computing `avg / perFrame / p50 / p90 / max`.
#[derive(Clone, Debug, Default)]
pub struct SampleAcc {
    pub samples: Vec<f32>,
    pub sum: f64,
    pub count: u32,
    pub zero_samples: u32,
    pub max_ms: f32,
}

impl SampleAcc {
    const CAP: usize = 2048;

    pub fn push(&mut self, ms: f32) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        self.count += 1;
        self.sum += ms as f64;
        if ms <= 0.0001 {
            self.zero_samples += 1;
        }
        if ms > self.max_ms {
            self.max_ms = ms;
        }
        if self.samples.len() < Self::CAP {
            self.samples.push(ms);
        } else {
            let slot = (self.count as usize).wrapping_mul(2654435761) % Self::CAP;
            self.samples[slot] = ms;
        }
    }

    pub fn avg(&self) -> f64 {
        if self.count == 0 { 0.0 } else { self.sum / self.count as f64 }
    }

    pub fn quantiles(&self) -> (f64, f64, f64) {
        if self.samples.is_empty() {
            return (0.0, 0.0, 0.0);
        }
        let mut s = self.samples.clone();
        s.sort_by(|a, b| a.total_cmp(b));
        let at = |q: f64| -> f64 {
            let idx = ((s.len() as f64 - 1.0) * q).round().clamp(0.0, (s.len() - 1) as f64) as usize;
            s[idx] as f64
        };
        (at(0.50), at(0.90), at(0.95))
    }
}

/// Returns true if `span` was recorded on a detached off-frame background worker pool
/// (e.g. `sfx::decode [worker]` on `IoTaskPool` or `texture::read [worker]` on `NVF Read Pool`).
#[inline]
pub fn is_worker_span(span: &str) -> bool {
    span.ends_with(" [worker]")
}

/// Subsystem label used for detached background worker pools that do not block the frame.
pub const WORKER_SUBSYSTEM: &str = "Background Workers (off-frame)";

/// Classifies a Bevy / NVForever `tracing` span key into a high-level subsystem bucket
/// (native Rust replacement for VS's loaded-DLL stack sampler).
pub fn classify_subsystem(span: &str) -> &'static str {
    if is_worker_span(span) {
        return WORKER_SUBSYSTEM;
    }
    if span == "schedule::ExtractWait" {
        return "Render Sync / Extract Wait";
    }
    if span.starts_with("post::") {
        return "PostUpdate Sub-Stages";
    }
    if span.starts_with("upd::") {
        return "Update Sub-Stages";
    }
    if span.starts_with("rgraph::") {
        return "RenderGraph Sub-Stages";
    }
    if span.starts_with("schedule::") {
        return "Main Schedule (Release)";
    }
    if span.starts_with("render::") {
        return "Render Thread (Release)";
    }
    let lower = span.to_ascii_lowercase();
    if lower.starts_with("phys::")
        || lower.contains("rapier")
        || lower.contains("hitvol")
        || lower.contains("step_staged")
        || lower.contains("foot_ik")
        || lower.contains("fnv_phys")
    {
        "Physics (fnv-phys)"
    } else if lower.contains("script")
        || lower.contains("quest")
        || lower.contains("fnv_game")
        || lower.contains("dialogue")
        || lower.contains("codemod")
    {
        "Scripts & Quests (fnv-game)"
    } else if lower.contains("ai::")
        || lower.contains("navmesh")
        || lower.contains("locomotion")
        || lower.contains("lips::")
        || lower.contains("actor")
        || lower.contains("limbs")
        || lower.contains("anim")
    {
        "Actors, AI & Animation"
    } else if lower.contains("shadow")
        || lower.contains("light_shadow")
        || lower.contains("check_dir_light")
        || lower.contains("check_point_light")
    {
        "Shadows & Lights"
    } else if lower.contains("visibility")
        || lower.contains("frustum")
        || lower.contains("propagate_transform")
        || lower.contains("transform")
        || lower.contains("occlusion")
    {
        "Visibility & Transforms"
    } else if lower.contains("extract")
        || lower.contains("prepare_")
        || lower.contains("queue_")
        || lower.contains("sort_phase")
        || lower.contains("finish_command_buffer")
        || lower.contains("core3d")
        || lower.contains("render")
        || lower.contains("pipeline")
        || lower.contains("batch")
        || lower.contains("gpu_preprocess")
        || lower.contains("wgpu")
        || lower.contains("present")
    {
        "Render Thread & Vulkan"
    } else if lower.contains("grass")
        || lower.contains("tree")
        || lower.contains("terrain")
        || lower.contains("water")
        || lower.contains("full_detail")
        || lower.contains("distant_")
        || lower.contains("lod")
        || lower.contains("world::")
        || lower.contains("cell")
    {
        "World, Terrain & Foliage"
    } else if lower.contains("gi::")
        || lower.contains("rtgi")
        || lower.contains("bend_")
        || lower.contains("pbr_dof")
        || lower.contains("cloud")
        || lower.contains("ssao")
        || lower.contains("ssgi")
        || lower.contains("shader_overlay")
        || lower.contains("deep_probe")
    {
        "Shaders & Post-Process"
    } else if lower.contains("asset")
        || lower.contains("texture")
        || lower.contains("nif")
        || lower.contains("mesh_terrain_blend")
    {
        "Assets & Streaming"
    } else if lower.contains("particle") || lower.contains("effect_") || lower.contains("shot_fx") {
        "Particles & FX"
    } else {
        "Engine / Bevy Core"
    }
}

#[derive(Clone, Debug, Default)]
pub struct SubsystemRow {
    pub name: String,
    pub avg_ms: f64,
    pub max_ms: f64,
    pub pct: f64,
    pub span_count: u32,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct StageRow {
    pub name: String,
    pub subsystem: String,
    pub avg_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub pct: f64,
    pub calls_per_frame: f64,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct GpuPassRow {
    pub name: String,
    pub avg_run_ms: f64,
    pub per_frame_ms: f64,
    pub p50_ms: f64,
    pub p90_ms: f64,
    pub max_ms: f64,
    pub samples: u32,
    pub zero_samples: u32,
    pub is_subpass: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptModRow {
    pub mod_name: String,
    pub self_ms: f64,
    pub incl_ms: f64,
    pub calls_per_frame: f64,
    pub max_call_ms: f64,
    pub unique_scripts: u32,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct ScriptRow {
    pub label: String,
    pub mod_name: String,
    pub form_id: u32,
    pub self_ms: f64,
    pub incl_ms: f64,
    pub calls_per_frame: f64,
    pub max_call_ms: f64,
    pub calls: u64,
}

#[derive(Clone, Debug, Default)]
pub struct DrawModRow {
    pub mod_name: String,
    pub entities: u32,
    pub meshes: u32,
    pub skinned: u32,
    pub shadow_casters: u32,
}

#[derive(Clone, Debug, Default)]
pub struct DrawMeshRow {
    pub label: String,
    pub mod_name: String,
    pub instances: u32,
    pub skinned: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RecordTypeRow {
    pub kind: String,
    pub meshes: u32,
    pub cpu_shadows: u32,
    pub gpu_shadows: u32,
    pub in_ring: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SceneCensus {
    pub valid: bool,
    pub cell_desc: String,
    pub total_entities: usize,
    pub loaded_cells: usize,
    pub loaded_refs: usize,
    pub loaded_actors: usize,
    pub ring_refs: usize,
    pub mesh_entities: u32,
    pub skinned_meshes: u32,
    pub shadow_casters: u32,
    pub opaque_bins: u32,
    pub alpha_mask_bins: u32,
    pub transparent_items: u32,
    pub shadow_bins: u32,
    pub point_lights: u32,
    pub spot_lights: u32,
    pub dir_lights: u32,
    pub alcs_shadow_lights: u32,
    pub by_mod: Vec<DrawModRow>,
    pub top_meshes: Vec<DrawMeshRow>,
    pub by_record_type: Vec<RecordTypeRow>,
    pub static_rejections: crate::static_batch::RejectionSnapshot,
}

#[derive(Clone, Debug, Default)]
pub struct ForeverTelemetry {
    // Memory & VRAM
    pub vram_used_mb: Option<u64>,
    pub vram_budget_mb: Option<u64>,
    pub vram_pressed: bool,
    pub vram_domains: crate::memory_budget::VramDomainSnapshot,
    pub tex_stream: Option<crate::texture_streaming::TextureStreamingTelemetry>,
    pub ram_used_mb: Option<u64>,
    pub ram_share_pct: Option<f64>,
    pub loaded_mesh_assets: usize,
    pub loaded_image_assets: usize,
    pub est_grass_gpu_mb: f32,
    // GPU Grass Scatter
    pub grass_enabled: bool,
    pub grass_lod_enabled: bool,
    pub grass_lod_dist: f32,
    pub grass_shadows: bool,
    pub grass_active_cells: usize,
    pub grass_max_cells: usize,
    pub grass_max_plants: usize,
    pub grass_bucket_count: usize,
    pub grass_density_pct: f32,
    pub grass_spacing: f32,
    // Hardware RTGI (GI-1.0 + SHaRC)
    pub gi_supported: bool,
    pub gi_active: bool,
    pub gi_quality: u32,
    pub gi_blas_count: u32,
    pub gi_tlas_instances: u32,
    pub gi_max_tlas: u32,
    // Entity-less GPU Outer World & Static Shadows (Phases 2-3)
    pub outer_gpu_enabled: bool,
    pub outer_gpu_shadows: bool,
    pub outer_gpu: Option<crate::outer_world_gpu::OuterWorldStats>,
    // Upscaler & Frame Gen
    pub upscaler_desc: String,
    pub internal_res: Option<(u32, u32)>,
    pub output_res: Option<(u32, u32)>,
    pub frame_gen_active: bool,
    pub anti_aliasing_desc: String,
    // Physics & Actor LOD
    pub physics_rate_hz: u32,
    pub phys_active_bodies: usize,
    pub phys_colliders: usize,
    pub actor_count: usize,
    pub actor_lod_near: u32,
    pub actor_lod_mid: u32,
    pub actor_lod_far: u32,
    // Pipelines & Shaders
    pub pipelines_ready: u64,
    pub pipelines_waiting: u64,
    pub active_features_summary: String,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct SpikeRow {
    pub frame: u32,
    pub ago_sec: f64,
    pub ms: f32,
    pub main_ms: f32,
    pub render_ms: f32,
    pub gpu_ms: f32,
    pub script_ms: f32,
    pub top_stages: String,
    pub top_script: String,
    pub new_pipelines: u32,
    pub extra: String,
}

#[derive(Clone, Debug, Default)]
pub struct ProbeSummary {
    pub valid: bool,
    pub live: bool,
    pub final_report: bool,
    pub duration_sec: f64,
    pub frames: u64,
    pub avg_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub low_1pct_ms: f64,
    pub low_01pct_ms: f64,
    pub max_ms: f64,
    pub main_ms: f64,
    pub render_ms: f64,
    pub wait_ms: f64,
    pub gpu_ms: f64,
    pub script_ms: f64,
    pub probe_ms: f64,
    pub cores_busy: Option<f64>,
    pub bottleneck: String,
    pub location: String,
    pub runtime_desc: String,
    pub spike_count: u64,
    pub spike_threshold_ms: f64,
    pub dropped_csv_frames: u64,
    pub subsystems: Vec<SubsystemRow>,
    pub stages: Vec<StageRow>,
    pub gpu_passes: Vec<GpuPassRow>,
    pub script_mods: Vec<ScriptModRow>,
    pub scripts: Vec<ScriptRow>,
    pub census: SceneCensus,
    pub forever: ForeverTelemetry,
    pub spikes: Vec<SpikeRow>,
    pub report_path: String,
    pub report_text: String,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct SweepRow {
    pub name: String,
    pub category: String,
    pub off_avg_ms: f64,
    pub off_p50_ms: f64,
    pub off_gpu_ms: f64,
    pub off_main_ms: f64,
    pub off_render_ms: f64,
    pub delta_p50_ms: f64,
    pub delta_avg_ms: f64,
    pub delta_gpu_ms: f64,
    pub delta_main_ms: f64,
    pub delta_render_ms: f64,
    pub frames: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SweepSummary {
    pub valid: bool,
    pub location: String,
    pub runtime_desc: String,
    pub base_avg_ms: f64,
    pub base_p50_ms: f64,
    pub base_gpu_ms: f64,
    pub base_main_ms: f64,
    pub base_render_ms: f64,
    pub base_frames: u32,
    pub skipped_restart_only: Vec<String>,
    pub rows: Vec<SweepRow>,
    pub report_path: String,
    pub report_text: String,
}

/// Determines the primary bottleneck label from averaged split metrics.
pub fn diagnose_bottleneck(avg_ms: f64, main_ms: f64, render_ms: f64, wait_ms: f64, gpu_ms: f64) -> String {
    if avg_ms <= 0.01 {
        return "Collecting...".into();
    }
    let gpu_share = if gpu_ms > 0.0 { gpu_ms / avg_ms } else { 0.0 };
    let main_share = main_ms / avg_ms;
    let render_share = render_ms / avg_ms;
    if gpu_share >= 0.78 && gpu_ms >= main_ms && gpu_ms >= render_ms {
        format!("GPU-bound (GPU {:.1} ms / {:.0}%)", gpu_ms, gpu_share * 100.0)
    } else if main_ms >= render_ms && main_share >= 0.55 {
        format!("Main-CPU-bound (Main {:.1} ms vs GPU {:.1} ms)", main_ms, gpu_ms)
    } else if render_ms > main_ms && render_share >= 0.55 {
        format!("Render-Thread-bound (Render {:.1} ms vs GPU {:.1} ms)", render_ms, gpu_ms)
    } else if wait_ms >= avg_ms * 0.35 {
        format!("Present / VSync / Frame-Pacing wait ({:.1} ms)", wait_ms)
    } else {
        format!("Balanced (Main {:.1} | Render {:.1} | GPU {:.1} ms)", main_ms, render_ms, gpu_ms)
    }
}

/// Formats the complete Vegas-Shaders-style Performance Probe text report for disk & clipboard.
pub fn format_full_report(s: &ProbeSummary) -> String {
    let mut out = String::with_capacity(16 * 1024);
    let mode_tag = if s.live {
        if s.final_report { " (Live - Final)" } else { " (Live Snapshot)" }
    } else {
        " (Timed Capture)"
    };
    let _ = writeln!(out, "========================================================================================");
    let _ = writeln!(out, "NVForever - Deep Performance Probe Report{mode_tag}");
    let _ = writeln!(out, "========================================================================================");
    let _ = writeln!(out, "Runtime    : {}", s.runtime_desc);
    let _ = writeln!(out, "Location   : {}", s.location);
    let _ = writeln!(out, "Capture    : {:.2} s ({} frames) | Probe overhead: {:.3} ms/f | Bottleneck: {}",
        s.duration_sec, s.frames, s.probe_ms, s.bottleneck);
    if s.dropped_csv_frames > 0 {
        let _ = writeln!(out, "CSV Drops  : {} frames dropped (disk busy)", s.dropped_csv_frames);
    }

    // 1. Frame Time & Split
    let fps = if s.avg_ms > 0.001 { 1000.0 / s.avg_ms } else { 0.0 };
    let low1_fps = if s.low_1pct_ms > 0.001 { 1000.0 / s.low_1pct_ms } else { 0.0 };
    let _ = writeln!(out, "\n--- 1. FRAME TIME & CPU/GPU SPLIT ------------------------------------------------------");
    let _ = writeln!(
        out,
        "Avg: {:.2} ms ({:.1} FPS) | p50: {:.2} ms | p95: {:.2} ms | p99: {:.2} ms | Max: {:.2} ms",
        s.avg_ms, fps, s.p50_ms, s.p95_ms, s.p99_ms, s.max_ms
    );
    let _ = writeln!(
        out,
        "1% Low: {:.2} ms ({:.1} FPS) | 0.1% Low: {:.2} ms | Spikes (>{:.1} ms): {}",
        s.low_1pct_ms, low1_fps, s.low_01pct_ms, s.spike_threshold_ms, s.spike_count
    );
    let _ = writeln!(
        out,
        "Split: Main CPU {:.2} ms | Render CPU {:.2} ms | Wait {:.2} ms | GPU {:.2} ms | Scripts {:.3} ms | Cores Busy: {}",
        s.main_ms,
        s.render_ms,
        s.wait_ms,
        s.gpu_ms,
        s.script_ms,
        s.cores_busy.map_or_else(|| "--".into(), |c| format!("{c:.2}"))
    );

    // 2. Subsystems (Rust native replacement for DLL sampler)
    let _ = writeln!(out, "\n--- 2. ENGINE SUBSYSTEMS (Tracing Span Buckets) ----------------------------------------");
    if s.subsystems.is_empty() {
        let _ = writeln!(out, "  (no span samples recorded)");
    } else {
        let _ = writeln!(out, "{:<30} {:>9} {:>9} {:>7} {:>7}", "Subsystem", "Avg ms", "Max ms", "Share%", "Spans");
        for r in s.subsystems.iter().take(16) {
            let _ = writeln!(out, "{:<30} {:>9.3} {:>9.3} {:>6.1}% {:>7}", r.name, r.avg_ms, r.max_ms, r.pct, r.span_count);
        }
    }

    // 3. Top Engine Stages
    let _ = writeln!(out, "\n--- 3. TOP ENGINE STAGES / SYSTEMS (CPU) -----------------------------------------------");
    if s.stages.is_empty() {
        let _ = writeln!(out, "  (no CPU stage spans recorded)");
    } else {
        let _ = writeln!(out, "{:<38} {:<20} {:>8} {:>8} {:>8} {:>7}", "Stage / System", "Subsystem", "Avg ms", "p95 ms", "Max ms", "Calls/f");
        for r in s.stages.iter().take(30) {
            let _ = writeln!(
                out,
                "{:<38.38} {:<20.20} {:>8.3} {:>8.3} {:>8.3} {:>7.1}",
                r.name, r.subsystem, r.avg_ms, r.p95_ms, r.max_ms, r.calls_per_frame
            );
        }
    }

    // 4. Scripts & Mods
    let _ = writeln!(out, "\n--- 4. SCRIPTS BY ESP/ESM MOD (fnv-game::run_blocks) -----------------------------------");
    if s.script_mods.is_empty() {
        let _ = writeln!(out, "  (no scripts executed during capture)");
    } else {
        let _ = writeln!(out, "{:<32} {:>9} {:>9} {:>9} {:>9} {:>7}", "ESP / ESM Plugin", "Self ms", "Incl ms", "Calls/f", "Max ms", "Scripts");
        for r in s.script_mods.iter().take(25) {
            let _ = writeln!(
                out,
                "{:<32.32} {:>9.4} {:>9.4} {:>9.1} {:>9.3} {:>7}",
                r.mod_name, r.self_ms, r.incl_ms, r.calls_per_frame, r.max_call_ms, r.unique_scripts
            );
        }
        let _ = writeln!(out, "\n  Top Individual Scripts:");
        let _ = writeln!(out, "  {:<30} {:<22} {:>10} {:>8} {:>8} {:>8}", "Script", "Plugin", "FormID", "Self ms", "Calls/f", "Max ms");
        for r in s.scripts.iter().take(25) {
            let _ = writeln!(
                out,
                "  {:<30.30} {:<22.22} 0x{:08X} {:>8.4} {:>8.1} {:>8.3}",
                r.label, r.mod_name, r.form_id, r.self_ms, r.calls_per_frame, r.max_call_ms
            );
        }
    }

    // 5. Vulkan GPU Passes
    let _ = writeln!(out, "\n--- 5. VULKAN GPU PASSES & PIPELINES (Timestamp Queries) -------------------------------");
    let _ = writeln!(
        out,
        "Pipelines: {} ready | {} compiling",
        s.forever.pipelines_ready, s.forever.pipelines_waiting
    );
    if s.gpu_passes.is_empty() {
        let _ = writeln!(out, "  (no Vulkan GPU timestamps collected)");
    } else {
        let _ = writeln!(out, "{:<36} {:>9} {:>9} {:>8} {:>8} {:>8} {:>6}", "Pass", "PerF ms", "AvgRun", "p50 ms", "p90 ms", "Max ms", "N");
        for r in s.gpu_passes.iter().take(32) {
            let _ = writeln!(
                out,
                "{:<36.36} {:>9.3} {:>9.3} {:>8.3} {:>8.3} {:>8.3} {:>6}",
                r.name, r.per_frame_ms, r.avg_run_ms, r.p50_ms, r.p90_ms, r.max_ms, r.samples
            );
        }
    }

    // 6. Scene Census
    let c = &s.census;
    let _ = writeln!(out, "\n--- 6. 1-FRAME SCENE / DRAW / LIGHT / ACTOR CENSUS -------------------------------------");
    let _ = writeln!(
        out,
        "Loaded: {} cells | {} refs ({} ring) | {} actors | {} ECS entities",
        c.loaded_cells, c.loaded_refs, c.ring_refs, c.loaded_actors, c.total_entities
    );
    let _ = writeln!(
        out,
        "Meshes: {} total | {} skinned | {} shadow casters | Phase bins: opaque={} mask={} shadow={} trans={}",
        c.mesh_entities, c.skinned_meshes, c.shadow_casters, c.opaque_bins, c.alpha_mask_bins, c.shadow_bins, c.transparent_items
    );
    let _ = writeln!(
        out,
        "Lights: {} dir | {} point | {} spot | {} ALCS shadow-casting",
        c.dir_lights, c.point_lights, c.spot_lights, c.alcs_shadow_lights
    );
    let rej = c.static_rejections;
    if rej.transparent_subshape
        + rej.enable_parent
        + rej.persistent
        + rej.rig_or_anim
        + rej.dest_or_script
        + rej.fixture_or_hidden
        + rej.moved_or_scaled
        > 0
    {
        let _ = writeln!(
            out,
            "Static Offload Rejections (session): transparent={} | enable_parent={} | persistent={} | rig_anim={} | dest_script={} | fixture={} | moved={}",
            rej.transparent_subshape,
            rej.enable_parent,
            rej.persistent,
            rej.rig_or_anim,
            rej.dest_or_script,
            rej.fixture_or_hidden,
            rej.moved_or_scaled
        );
    }
    if !c.by_mod.is_empty() {
        let _ = writeln!(out, "  Top Plugins by Spawned Mesh Entities:");
        let _ = writeln!(out, "  {:<32} {:>9} {:>9} {:>9} {:>9}", "Plugin", "Entities", "Meshes", "Skinned", "Shadows");
        for m in c.by_mod.iter().take(15) {
            let _ = writeln!(out, "  {:<32.32} {:>9} {:>9} {:>9} {:>9}", m.mod_name, m.entities, m.meshes, m.skinned, m.shadow_casters);
        }
    }
    if !c.by_record_type.is_empty() {
        let _ = writeln!(out, "\n  Mesh & Shadow-Caster Breakdown by Record / Engine Type:");
        let _ = writeln!(
            out,
            "  {:<28} {:>9} {:>11} {:>11} {:>9}",
            "Type", "Meshes", "CPU Shadows", "GPU Shadows", "In Ring"
        );
        for r in c.by_record_type.iter().take(24) {
            let _ = writeln!(
                out,
                "  {:<28.28} {:>9} {:>11} {:>11} {:>9}",
                r.kind, r.meshes, r.cpu_shadows, r.gpu_shadows, r.in_ring
            );
        }
    }
    if !c.top_meshes.is_empty() {
        let _ = writeln!(out, "\n  Top Repeated Spawned Meshes:");
        let _ = writeln!(out, "  {:<32} {:<24} {:>9} {:>8}", "Mesh / Ref", "Plugin", "Count", "Skinned");
        for m in c.top_meshes.iter().take(15) {
            let _ = writeln!(
                out,
                "  {:<32.32} {:<24.24} {:>9} {:>8}",
                m.label, m.mod_name, m.instances, if m.skinned { "yes" } else { "no" }
            );
        }
    }

    // 7. Forever-Only Telemetry
    let f = &s.forever;
    let _ = writeln!(out, "\n--- 7. NVFOREVER ENGINE TELEMETRY (VRAM / GPU GRASS / RTGI / UPSCALER / LOD) -----------");
    let vram_str = match (f.vram_used_mb, f.vram_budget_mb) {
        (Some(u), Some(b)) => format!("{u} / {b} MB{}", if f.vram_pressed { " [PRESSED]" } else { "" }),
        (Some(u), None) => format!("{u} MB"),
        _ => "--".into(),
    };
    let ram_str = match (f.ram_used_mb, f.ram_share_pct) {
        (Some(m), Some(p)) => format!("{m} MB ({p:.0}% sys)"),
        (Some(m), None) => format!("{m} MB"),
        (None, Some(p)) => format!("{p:.0}% sys"),
        _ => "--".into(),
    };
    let _ = writeln!(
        out,
        "Memory     : VRAM {vram_str} | RAM {ram_str} | Mesh assets: {} | Image assets: {} | Grass GPU: {:.1} MB",
        f.loaded_mesh_assets, f.loaded_image_assets, f.est_grass_gpu_mb
    );
    if let Some(p) = f.vram_domains.pools {
        let mb = 1024.0 * 1024.0;
        let fmt_pool = |name: &str, s: wgpu::hal::vulkan::VramPoolSnapshot, extra: &str| {
            let alloc = s.allocated_bytes as f64 / mb;
            let res = s.reserved_bytes as f64 / mb;
            let slack_pct = if s.reserved_bytes > 0 {
                s.slack_bytes() as f64 * 100.0 / s.reserved_bytes as f64
            } else {
                0.0
            };
            format!(
                "  {name:<15}: {:>6.1} / {:>6.1} MB (slack {:>4.1}%) [{:>3} blks, {:>5} allocs, prio {:.2}]{extra}",
                alloc, res, slack_pct, s.block_count, s.allocation_count, s.priority
            )
        };
        let tq = p
            .transfer_queue_family
            .map_or_else(|| "none".to_string(), |f| format!("fam {f}"));
        let _ = writeln!(
            out,
            "VRAM Pools : Segregated={} | MemPriority={} | Pageable={} (tagged={} blks) | TransferQ={} | Total: {:.1}/{:.1} MB",
            if p.segregated { "ON" } else { "OFF" },
            if p.memory_priority_enabled { "ON" } else { "OFF" },
            if p.pageable_memory_enabled { "ON" } else { "OFF" },
            p.blocks_tagged_priority,
            tq,
            p.total_allocated_bytes() as f64 / mb,
            p.total_reserved_bytes() as f64 / mb,
        );
        let _ = writeln!(out, "{}", fmt_pool("RenderTargets", p.render_targets, ""));
        let _ = writeln!(out, "{}", fmt_pool("Buffers/Mega", p.buffers, ""));
        let tex_extra = f.vram_domains.budget.map_or_else(String::new, |b| {
            format!(
                " | Pool Budget: {} MB ({:.0}%)",
                b.texture_pool_budget_mb,
                b.texture_pool_share * 100.0
            )
        });
        let _ = writeln!(out, "{}", fmt_pool("SampledTextures", p.sampled_textures, &tex_extra));
        let _ = writeln!(out, "{}", fmt_pool("Staging", p.staging, ""));
    }
    if let Some(ta) = f.vram_domains.transient_alias {
        let mb = 1024.0 * 1024.0;
        let _ = writeln!(
            out,
            "TransientRT: Alias={} | Virtual: {:.1} MB -> Physical: {:.1} MB (Saved: {:.1} MB, {} imgs, {} slab)",
            if ta.enabled { "ON" } else { "OFF" },
            ta.virtual_bytes as f64 / mb,
            ta.physical_bytes as f64 / mb,
            ta.saved_bytes as f64 / mb,
            ta.aliased_images,
            ta.slab_count,
        );
    }
    if let Some(ts) = f.tex_stream {
        let _ = writeln!(
            out,
            "TexStream  : ON | Tracked: {} (Below: {}, InFlight: {}) | Promoted: {} | Demoted: {} | Failed: {} | Wait: {:.0} ms | GPU Feedback: {} slots ({} reads) | Tight={} | PromoteOK={}",
            ts.tracked,
            ts.below_target,
            ts.in_flight,
            ts.promoted,
            ts.demoted,
            ts.failed,
            ts.mean_wait_ms,
            ts.gpu_feedback_slots,
            ts.gpu_feedback_readbacks,
            if ts.budget_tight { "YES" } else { "no" },
            if ts.can_promote { "yes" } else { "CEILING" },
        );
    }
    let _ = writeln!(
        out,
        "GPU Grass  : {} | Cells: {}/{} | Pool cap: {} | Buckets: {} | Density: {:.0}% | Spacing: {:.0} | LOD: {} ({:.0}u) | Shadows: {}",
        if f.grass_enabled { "ON" } else { "OFF" },
        f.grass_active_cells,
        f.grass_max_cells,
        f.grass_max_plants,
        f.grass_bucket_count,
        f.grass_density_pct,
        f.grass_spacing,
        if f.grass_lod_enabled { "ON" } else { "OFF" },
        f.grass_lod_dist,
        if f.grass_shadows { "ON" } else { "OFF" },
    );
    let _ = writeln!(
        out,
        "HW RTGI    : {} (supported={}) | Quality: {} | BLAS: {} | TLAS: {}/{}",
        if f.gi_active { "ON" } else { "OFF" },
        if f.gi_supported { "yes" } else { "no" },
        f.gi_quality,
        f.gi_blas_count,
        f.gi_tlas_instances,
        f.gi_max_tlas,
    );
    if let Some(og) = f.outer_gpu {
        let _ = writeln!(
            out,
            "Outer GPU  : {} (shadows={}) | Cells: {}/{} | Inst: {}/{} | Geoms: {} | Verts: {:.2}/{:.2}M (grows={}) | Idx: {:.2}/{:.2}M (grows={}) | Mats: {}/{} | Tex: {}/{}",
            if f.outer_gpu_enabled { "ON" } else { "OFF" },
            if f.outer_gpu_shadows { "ON" } else { "OFF" },
            og.active_cells,
            og.max_cells,
            og.active_instances,
            og.max_instances,
            og.unique_geoms,
            og.mega_verts_used as f64 / 1_000_000.0,
            og.mega_verts_cap as f64 / 1_000_000.0,
            og.vert_grows,
            og.mega_indices_used as f64 / 1_000_000.0,
            og.mega_indices_cap as f64 / 1_000_000.0,
            og.idx_grows,
            og.unique_materials,
            og.max_materials,
            og.bindless_textures_used,
            og.bindless_texture_capacity,
        );
        let fb = og.fallbacks;
        if fb.total() > 0 {
            let _ = writeln!(
                out,
                "Outer GPU Fallbacks (session): arena_v={} arena_i={} inst={} mat={} tex={} cell={} | mat_env={} mat_depth={} mat_uv={} mat_decal={} mat_anti={} mat_cutout={} mat_other={}",
                fb.arena_vert_full,
                fb.arena_idx_full,
                fb.inst_full,
                fb.mat_full,
                fb.tex_full,
                fb.cell_full,
                fb.mat_env,
                fb.mat_depth,
                fb.mat_uv,
                fb.mat_decal,
                fb.mat_anti_tile,
                fb.mat_cutout,
                fb.mat_other,
            );
        }
    }
    let res_str = match (f.internal_res, f.output_res) {
        (Some((iw, ih)), Some((ow, oh))) => format!("{iw}x{ih} -> {ow}x{oh}"),
        (None, Some((ow, oh))) => format!("{ow}x{oh}"),
        _ => "--".into(),
    };
    let _ = writeln!(
        out,
        "Upscaler   : {} | Res: {} | AA: {} | Frame Gen: {}",
        f.upscaler_desc,
        res_str,
        f.anti_aliasing_desc,
        if f.frame_gen_active { "ON" } else { "OFF" }
    );
    let _ = writeln!(
        out,
        "Physics/AI : Rate {} Hz | Bodies: {} | Colliders: {} | Actors: {} (LOD near/mid/far = {}/{}/{})",
        f.physics_rate_hz, f.phys_active_bodies, f.phys_colliders, f.actor_count, f.actor_lod_near, f.actor_lod_mid, f.actor_lod_far
    );
    if !f.active_features_summary.is_empty() {
        let _ = writeln!(out, "Active GFX : {}", f.active_features_summary);
    }

    // 8. Spike Frames
    let _ = writeln!(
        out,
        "\n--- 8. SPIKE FRAMES (kept {} of {}, threshold >{:.1} ms) -------------------------------",
        s.spikes.len(),
        s.spike_count,
        s.spike_threshold_ms
    );
    if s.spikes.is_empty() {
        let _ = writeln!(out, "  (no spike frames recorded)");
    } else {
        let _ = writeln!(out, "{:>7} {:>7} {:>7} {:>7} {:>7} {:>5}  {:<32} Top Script / Note", "Frame", "Total", "Main", "GPU", "Script", "Pipe", "Top Stages");
        for sp in &s.spikes {
            let note = if sp.extra.is_empty() {
                sp.top_script.clone()
            } else if sp.top_script.is_empty() {
                sp.extra.clone()
            } else {
                format!("{} | {}", sp.top_script, sp.extra)
            };
            let _ = writeln!(
                out,
                "{:>7} {:>6.1}ms {:>6.1} {:>6.1} {:>6.2} {:>5}  {:<32.32} {}",
                sp.frame, sp.ms, sp.main_ms, sp.gpu_ms, sp.script_ms, sp.new_pipelines, sp.top_stages, note
            );
        }
    }

    out
}

/// Formats the Effect Impact Sweep report for disk & clipboard.
pub fn format_sweep_report(sw: &SweepSummary) -> String {
    let mut out = String::with_capacity(4096);
    let _ = writeln!(out, "========================================================================================");
    let _ = writeln!(out, "NVForever - Effect Impact Sweep Report (in-memory toggles, TOML/INI untouched)");
    let _ = writeln!(out, "========================================================================================");
    let _ = writeln!(out, "Runtime  : {}", sw.runtime_desc);
    let _ = writeln!(out, "Location : {}", sw.location);
    let base_fps = if sw.base_avg_ms > 0.001 { 1000.0 / sw.base_avg_ms } else { 0.0 };
    let _ = writeln!(
        out,
        "Baseline : avg {:.2} ms ({:.1} FPS) | p50 {:.2} ms | GPU {:.2} ms | Main {:.2} ms | Render {:.2} ms ({} frames)\n",
        sw.base_avg_ms, base_fps, sw.base_p50_ms, sw.base_gpu_ms, sw.base_main_ms, sw.base_render_ms, sw.base_frames
    );
    let _ = writeln!(
        out,
        "{:<30} {:>9} {:>9} {:>9} {:>9} {:>9}   {:>8} {:>8}",
        "Effect / Feature", "dP50 ms", "dAvg ms", "dGPU ms", "dMain ms", "dRend ms", "Off p50", "Off GPU"
    );
    for r in &sw.rows {
        let _ = writeln!(
            out,
            "{:<30.30} {:>+9.3} {:>+9.3} {:>+9.3} {:>+9.3} {:>+9.3}   {:>8.2} {:>8.2}",
            r.name, r.delta_p50_ms, r.delta_avg_ms, r.delta_gpu_ms, r.delta_main_ms, r.delta_render_ms, r.off_p50_ms, r.off_gpu_ms
        );
    }
    if !sw.skipped_restart_only.is_empty() {
        let _ = writeln!(
            out,
            "\nSkipped (restart-only settings): {}",
            sw.skipped_restart_only.join(", ")
        );
    }
    out
}

/// Computes `avg_ms` from a map of `(seconds, calls)` over `frames`.
pub fn stage_rows_from_totals(
    totals: &HashMap<String, (f64, u64)>,
    per_frame_peaks: &HashMap<String, SampleAcc>,
    frames: u64,
    total_frame_ms: f64,
) -> (Vec<StageRow>, Vec<SubsystemRow>) {
    let f = frames.max(1) as f64;
    let mut stages = Vec::with_capacity(totals.len());
    let mut sub_map: HashMap<&'static str, (f64, f64, u32)> = HashMap::new();

    for (name, &(secs, calls)) in totals {
        let avg_ms = (secs * 1000.0) / f;
        let (p95_ms, max_ms) = per_frame_peaks
            .get(name)
            .map(|acc| {
                let (_, _, p95) = acc.quantiles();
                (p95, acc.max_ms as f64)
            })
            .unwrap_or((avg_ms, avg_ms));
        let pct = if total_frame_ms > 0.001 {
            (avg_ms / total_frame_ms) * 100.0
        } else {
            0.0
        };
        let sub = classify_subsystem(name);
        let entry = sub_map.entry(sub).or_insert((0.0, 0.0, 0));
        entry.0 += avg_ms;
        if max_ms > entry.1 {
            entry.1 = max_ms;
        }
        entry.2 += 1;

        stages.push(StageRow {
            name: name.clone(),
            subsystem: sub.to_string(),
            avg_ms,
            p95_ms,
            max_ms,
            pct,
            calls_per_frame: calls as f64 / f,
        });
    }
    stages.sort_by(|a, b| b.avg_ms.total_cmp(&a.avg_ms));

    // Compute Share% over frame-blocking top-level work only so off-frame background pools
    // and sub-stage timers (`post::*`, `upd::*`, `rgraph::*`, already inside `schedule::PostUpdate`,
    // `schedule::Update`, or `render::Render`) never distort Share%.
    const POST_SUB: &str = "PostUpdate Sub-Stages";
    const UPD_SUB: &str = "Update Sub-Stages";
    const RGRAPH_SUB: &str = "RenderGraph Sub-Stages";
    let is_sub_stage = |name: &str| matches!(name, POST_SUB | UPD_SUB | RGRAPH_SUB);
    let sub_sum: f64 = sub_map
        .iter()
        .filter(|(&name, _)| name != WORKER_SUBSYSTEM && !is_sub_stage(name))
        .map(|(_, v)| v.0)
        .sum::<f64>()
        .max(0.0001);
    let mut subsystems: Vec<SubsystemRow> = sub_map
        .into_iter()
        .map(|(name, (avg_ms, max_ms, span_count))| SubsystemRow {
            name: name.to_string(),
            avg_ms,
            max_ms,
            pct: if name == WORKER_SUBSYSTEM || is_sub_stage(name) {
                0.0
            } else {
                (avg_ms / sub_sum) * 100.0
            },
            span_count,
        })
        .collect();
    subsystems.sort_by(|a, b| {
        let rank = |n: &str| {
            if n == WORKER_SUBSYSTEM {
                2
            } else if is_sub_stage(n) {
                1
            } else {
                0
            }
        };
        rank(&a.name)
            .cmp(&rank(&b.name))
            .then_with(|| b.avg_ms.total_cmp(&a.avg_ms))
    });
    (stages, subsystems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_quantiles_and_lows_are_accurate() {
        let mut h = FrameHistogram::new();
        for _ in 0..95 {
            h.push(10.0);
        }
        for _ in 0..4 {
            h.push(20.0);
        }
        h.push(50.0);
        assert_eq!(h.count(), 100);
        assert!((h.avg_ms() - 10.8).abs() < 0.05);
        assert!((h.percentile(0.50) - 10.05).abs() < 0.15);
        assert!((h.percentile(0.95) - 10.05).abs() < 0.15);
        assert!((h.percentile(0.99) - 20.05).abs() < 0.15);
        assert!((h.worst_mean(0.01) - 50.05).abs() < 0.2);
        assert_eq!(h.max_ms(), 50.0);
    }

    #[test]
    fn subsystem_classifier_routes_nvforever_spans() {
        assert_eq!(classify_subsystem("phys::step_staged"), "Physics (fnv-phys)");
        assert_eq!(classify_subsystem("script::run_scripts"), "Scripts & Quests (fnv-game)");
        assert_eq!(classify_subsystem("check_dir_light_mesh_visibility"), "Shadows & Lights");
        assert_eq!(classify_subsystem("grass_gpu::run_grass_scatter"), "World, Terrain & Foliage");
        assert_eq!(classify_subsystem("finish_command_buffer[extract]"), "Render Thread & Vulkan");
        assert_eq!(classify_subsystem("sfx::decode [worker]"), WORKER_SUBSYSTEM);
        assert_eq!(classify_subsystem("schedule::Update"), "Main Schedule (Release)");
        assert_eq!(classify_subsystem("schedule::ExtractWait"), "Render Sync / Extract Wait");
        assert_eq!(classify_subsystem("render::Prepare"), "Render Thread (Release)");
        assert_eq!(classify_subsystem("upd::locomotion_drive"), "Update Sub-Stages");
        assert_eq!(classify_subsystem("rgraph::Submit"), "RenderGraph Sub-Stages");
    }

    #[test]
    fn worker_spans_are_excluded_from_frame_blocking_share_pct() {
        let mut totals = HashMap::new();
        totals.insert("schedule::Update".to_string(), (0.040, 10));
        totals.insert("schedule::PostUpdate".to_string(), (0.060, 10));
        totals.insert("upd::locomotion_drive".to_string(), (0.025, 10));
        totals.insert("rgraph::Submit".to_string(), (0.030, 10));
        totals.insert("sfx::decode [worker]".to_string(), (0.500, 10));
        let peaks = HashMap::new();
        let (_stages, subs) = stage_rows_from_totals(&totals, &peaks, 10, 10.0);
        let main = subs.iter().find(|s| s.name == "Main Schedule (Release)").unwrap();
        let worker = subs.iter().find(|s| s.name == WORKER_SUBSYSTEM).unwrap();
        let upd_sub = subs.iter().find(|s| s.name == "Update Sub-Stages").unwrap();
        let rg_sub = subs.iter().find(|s| s.name == "RenderGraph Sub-Stages").unwrap();
        assert!((main.pct - 100.0).abs() < 0.01, "worker and sub-stages must not dilute frame-blocking share");
        assert_eq!(worker.pct, 0.0);
        assert_eq!(upd_sub.pct, 0.0);
        assert_eq!(rg_sub.pct, 0.0);
        assert_eq!(subs.last().unwrap().name, WORKER_SUBSYSTEM, "worker bucket sorts below frame-blocking work");
    }

    #[test]
    fn report_formatters_include_all_sections() {
        let sum = ProbeSummary {
            valid: true,
            duration_sec: 10.0,
            frames: 900,
            avg_ms: 11.1,
            p50_ms: 10.8,
            p95_ms: 14.2,
            p99_ms: 18.5,
            low_1pct_ms: 21.0,
            low_01pct_ms: 30.0,
            max_ms: 35.0,
            main_ms: 6.2,
            render_ms: 4.1,
            gpu_ms: 5.2,
            bottleneck: diagnose_bottleneck(11.1, 6.2, 4.1, 0.3, 5.2),
            location: "Goodsprings".into(),
            runtime_desc: "Vulkan".into(),
            ..Default::default()
        };
        let txt = format_full_report(&sum);
        assert!(txt.contains("1. FRAME TIME & CPU/GPU SPLIT"));
        assert!(txt.contains("2. ENGINE SUBSYSTEMS"));
        assert!(txt.contains("4. SCRIPTS BY ESP/ESM MOD"));
        assert!(txt.contains("7. NVFOREVER ENGINE TELEMETRY"));
        assert!(txt.contains("8. SPIKE FRAMES"));
    }
}
